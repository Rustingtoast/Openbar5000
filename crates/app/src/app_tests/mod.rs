//! The whole app in tests: the real windows, wired as in `main`, on Slint's
//! headless test backend, with a real playback engine. Time is simulated:
//! [`App::tick`] moves it on and runs the timers that are due, the way the
//! event loop would.
//!
//! Each test gets its own app, settings (an in-memory database) and files
//! (a temporary folder for [`crate::settings::config_dir`]); nothing touches
//! the real ones, and media keys stay off (`media_keys`).

use crate::store::Store;
use crate::wiring::{wire, UiHandles};
use engine::PlaybackEngine;
use slint::ComponentHandle;
use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};
use ui::MainWindow;

mod cue_sheets;
mod editing;
mod flows;
mod playlist_files;
mod plugins_and_more;
mod queue_and_focus;
mod records;
mod skins;
mod stability;
mod windows;

thread_local! {
    static BACKEND: Cell<bool> = const { Cell::new(false) };
}

/// Slint's headless test backend, on this thread (once): for a test that
/// makes a window of its own, without a whole [`App`].
pub fn test_backend() {
    BACKEND.with(|done| {
        if !done.replace(true) {
            i_slint_backend_testing::init_no_event_loop();
        }
    });
}

/// A test's app.
pub struct App {
    pub window: MainWindow,
    pub handles: Rc<UiHandles>,
    pub store: Rc<Store>,
    pub dir: PathBuf,
}

/// A silent WAV of `seconds` (8 kHz mono): plays like any song, and
/// nothing is heard while tests run.
pub fn silence(path: &Path, seconds: u32) {
    let rate = 8000u32;
    let data = rate * seconds * 2;
    let mut bytes = Vec::with_capacity(44 + data as usize);
    bytes.extend_from_slice(b"RIFF");
    bytes.extend_from_slice(&(36 + data).to_le_bytes());
    bytes.extend_from_slice(b"WAVEfmt ");
    bytes.extend_from_slice(&16u32.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes()); // PCM
    bytes.extend_from_slice(&1u16.to_le_bytes()); // mono
    bytes.extend_from_slice(&rate.to_le_bytes());
    bytes.extend_from_slice(&(rate * 2).to_le_bytes());
    bytes.extend_from_slice(&2u16.to_le_bytes());
    bytes.extend_from_slice(&16u16.to_le_bytes());
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&data.to_le_bytes());
    bytes.resize(44 + data as usize, 0);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, bytes).unwrap();
}

/// A mono 16-bit WAV of a 997 Hz tone at a quarter of full scale: unlike
/// silence, it has a loudness to measure.
pub fn tone(path: &Path, seconds: u32) {
    silence(path, seconds);
    let mut bytes = std::fs::read(path).unwrap();
    for (i, sample) in bytes[44..].as_chunks_mut::<2>().0.iter_mut().enumerate() {
        let s = 0.25 * (2.0 * std::f32::consts::PI * 997.0 * i as f32 / 8000.0).sin();
        sample.copy_from_slice(&((s * i16::MAX as f32) as i16).to_le_bytes());
    }
    std::fs::write(path, bytes).unwrap();
}

impl App {
    /// A new app, as on its first start: nothing played, no settings.
    pub fn new() -> Self {
        Self::start(None, false)
    }

    /// A new app whose settings are kept on disk, in its own folder, so
    /// [`App::restart`] finds them.
    pub fn on_disk() -> Self {
        Self::start(None, true)
    }

    /// A new app whose settings and files `prepare` sets up first (its
    /// config folder, and its database), as if left by an earlier run.
    pub fn prepared(prepare: impl FnOnce(&Path, &Store)) -> Self {
        let app = Self::on_disk();
        prepare(&app.dir, &app.store);
        app.restart()
    }

    /// Quits, and starts again on the same settings and files.
    pub fn restart(mut self) -> Self {
        let dir = std::mem::take(&mut self.dir);
        drop(self);
        Self::start(Some(dir), true)
    }

    fn start(dir: Option<PathBuf>, on_disk: bool) -> Self {
        test_backend();
        static COUNT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let dir = dir.unwrap_or_else(|| {
            let n = COUNT.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let dir = std::env::temp_dir().join(format!("openbar5000-app-test-{}-{n}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            dir
        });
        std::fs::create_dir_all(&dir).unwrap();
        crate::settings::use_test_config_dir(dir.clone());
        let store = Rc::new(if on_disk { Store::open().unwrap() } else { Store::open_in_memory().unwrap() });
        let window = MainWindow::new().unwrap();
        window.window().set_size(slint::LogicalSize::new(1200.0, 760.0));
        let engine = Rc::new(PlaybackEngine::spawn());
        let handles = Rc::new(wire(&window, engine, store.clone()));
        // As `main` does: the chosen skin's window, or this one.
        handles.skins.show_at_start();
        let app = Self { window, handles, store, dir };
        app.tick(50);
        app
    }

    /// Moves simulated time on by `ms`, running the timers due, in steps
    /// of a frame.
    pub fn tick(&self, ms: u64) {
        let mut left = ms;
        while left > 0 {
            let step = left.min(16);
            i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(step));
            slint::platform::update_timers_and_animations();
            left -= step;
        }
    }

    /// Runs the app until `done` holds (the engine works on its own thread,
    /// in real time), failing after 10 s.
    pub fn wait_for(&self, what: &str, mut done: impl FnMut(&Self) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !done(self) {
            assert!(Instant::now() < deadline, "waited 10 s for {what}");
            self.tick(16);
            std::thread::sleep(Duration::from_millis(4));
        }
    }

    /// Opens `paths` as File > Open would, and waits for them to show.
    pub fn open(&self, paths: &[&Path]) {
        let before = self.playlist_len();
        self.handles.engine.send(engine::EngineCommand::AppendToPlaylist(paths.iter().map(|p| p.to_path_buf()).collect()));
        self.wait_for("the songs to be added", |app| app.playlist_len() >= before + paths.len());
    }

    /// The songs in the playlist.
    pub fn playlist_len(&self) -> usize {
        self.handles.plugins.playlist().len()
    }

    /// The panels placed in the main window, by their ids.
    pub fn panels(&self) -> Vec<String> {
        use slint::Model;
        self.window.get_panel_slots().iter().map(|s| s.kind.to_string()).collect()
    }

    /// A placed panel's slot.
    pub fn panel(&self, kind: &str) -> Option<ui::PanelSlot> {
        use slint::Model;
        self.window.get_panel_slots().iter().find(|s| s.kind == kind)
    }

    /// A music folder in the test's files with `names` in it, each a
    /// 30 s silent song.
    pub fn music_folder(&self, names: &[&str]) -> PathBuf {
        let folder = self.dir.join("music");
        for name in names {
            silence(&folder.join(name), 30);
        }
        folder
    }

    /// Songs `names` (in the music folder), opened into the playlist.
    pub fn songs(&self, names: &[&str]) -> Vec<PathBuf> {
        let folder = self.music_folder(names);
        let paths: Vec<PathBuf> = names.iter().map(|n| folder.join(n)).collect();
        self.open(&paths.iter().map(|p| p.as_path()).collect::<Vec<_>>());
        paths
    }

    /// Lets the overlays shown at the start (welcome, What's New) come up
    /// and closes them, as the user would.
    pub fn past_overlays(&self) {
        self.tick(800);
        for _ in 0..4 {
            let modal = self.window.get_modal();
            if modal.is_empty() {
                break;
            }
            self.window.invoke_modal_closed(modal);
            self.tick(50);
        }
        assert_eq!(self.window.get_modal().as_str(), "");
    }

    /// The settings as saved.
    pub fn saved(&self) -> crate::settings::Settings {
        crate::settings::Settings::load(&self.store)
    }

    /// The playlist's song rows' titles, in order.
    pub fn titles(&self) -> Vec<String> {
        use slint::Model;
        self.window.get_playlist_rows().iter().filter(|r| !r.is_header).map(|r| r.title.to_string()).collect()
    }

    /// Waits until playing is `on`.
    pub fn wait_playing(&self, on: bool) {
        self.wait_for(if on { "playing" } else { "not playing" }, |app| app.window.get_is_playing() == on);
    }
}

impl Drop for App {
    fn drop(&mut self) {
        self.handles.quit();
        let _ = self.window.hide();
        // Taken by `restart`, to keep.
        if !self.dir.as_os_str().is_empty() {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }
}
