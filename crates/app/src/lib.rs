//! Openbar5000, the app: the engine wired to the UI. Two programs start
//! it: `openbar5000` itself (`main.rs`), and `demo` (`bin/demo.rs`), the
//! same app on a made-up library and listening history (see `demo`).

#[cfg(test)]
mod app_tests;
mod artist_info;
mod audio_output;
mod auto_playlist;
mod color_picker;
mod converter;
mod control;
mod crash_report;
mod discord_presence;
mod demo;
mod docs;
mod display_power;
mod global_hotkeys;
mod equalizer;
mod holiday;
mod logo_files;
mod logo_preview;
mod lastfm;
mod layout;
mod load_guard;
mod lyrics;
mod lyrics_look;
mod media_keys;
mod media_library;
mod mods;
mod now_playing_file;
mod platform;
mod playlist_rows;
mod playlists;
mod properties;
mod queue;
mod release_notes;
mod rename_files;
mod replaygain_tags;
#[cfg(test)]
mod review_screenshots;
mod resources;
mod settings;
mod share_card;
mod sleep_timer;
mod spectrum_bars;
mod stats;
mod skins;
mod ui_extensions;
mod stats_view;
mod store;
mod theme;
mod theme_css;
mod vinyl_style;
mod window_placement;
mod wiring;

use engine::PlaybackEngine;
use slint::ComponentHandle;
use std::rc::Rc;
use store::Store;
use ui::MainWindow;
use window_placement::WindowPlacement;

/// How the app is started.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Start {
    /// As people use it: their own settings, music and plugins.
    #[default]
    Normal,
    /// The demo (see `demo`): a made-up library and two years of listening,
    /// in a folder of its own, made fresh every time. Nothing of the
    /// user's own is read or changed.
    Demo,
}

/// Runs the app until its window closes.
pub fn run(start: Start) {
    if start == Start::Demo {
        // Before anything looks for a file: everything is the demo's.
        demo::use_profile();
    }
    // The crash watcher is this same program (see `crash_report`).
    if let Some(app_pid) = crash_report::watcher_args() {
        crash_report::watch(app_pid);
        return;
    }
    // First, while no other thread could be reading the environment.
    #[cfg(all(unix, not(target_os = "macos")))]
    let startup_token = take_startup_token();
    #[cfg(windows)]
    attach_parent_console();
    #[cfg(windows)]
    quiet_error_dialogs();
    let crash_reports = crash_report::wanted();
    init_logging(crash_reports);
    if crash_reports {
        crash_report::start();
    } else {
        tracing::info!("crash reports are off: OPENBAR5000_NO_CRASH_REPORTS is set");
    }

    if start == Start::Demo {
        demo::prepare();
    }
    let store = Rc::new(open_store());
    if start == Start::Demo {
        demo::fill(&store);
    }
    let placement = WindowPlacement::load(&store);
    select_backend(
        &placement,
        #[cfg(all(unix, not(target_os = "macos")))]
        startup_token,
    );

    let window = MainWindow::new().expect("failed to create main window");
    placement.attach(&window);
    let engine = Rc::new(PlaybackEngine::spawn());

    // Kept alive for the duration of `run()` below -- see wiring::wire.
    let ui_handles = Rc::new(wiring::wire(&window, engine, store.clone()));
    // For testing: off unless OPENBAR5000_CONTROL is set.
    control::start(ui_handles.clone());
    // For trying the layout at a given size: `OPENBAR5000_WINDOW_SIZE=760x500`.
    if let Some((width, height)) = std::env::var("OPENBAR5000_WINDOW_SIZE")
        .ok()
        .and_then(|size| size.split_once('x').map(|(w, h)| (w.parse::<f32>(), h.parse::<f32>())))
        .and_then(|(w, h)| Some((w.ok()?, h.ok()?)))
    {
        window.window().set_size(slint::LogicalSize::new(width, height));
    }

    // A skin's window is placed, and its place kept, as this one's is.
    {
        let (placement, skins) = (placement.clone(), Rc::downgrade(&ui_handles.skins));
        let follow = move || {
            if let Some(skins) = skins.upgrade() {
                placement.follow_skin(skins.window());
            }
        };
        ui_handles.skins.on_change(follow);
    }
    // The chosen skin's window, or this one (see `skins`).
    ui_handles.skins.show_at_start();
    slint::run_event_loop().expect("UI event loop failed");
    let _ = window.hide();
    control::stop();
    ui_handles.quit();
    placement.save();
}

/// The app's database. Should it not open (another program holding it, the
/// disk full), it's tried again a moment later; failing that, the app runs
/// on one in memory -- nothing saved this time, but running.
fn open_store() -> Store {
    match Store::open() {
        Ok(store) => return store,
        Err(e) => tracing::warn!("couldn't open the database, trying again: {e}"),
    }
    std::thread::sleep(std::time::Duration::from_secs(1));
    match Store::open() {
        Ok(store) => store,
        Err(e) => {
            tracing::error!("couldn't open the database, so nothing is saved this time: {e}");
            Store::open_in_memory().expect("an in-memory database always opens")
        }
    }
}

/// The token a launcher (the app menu, the task bar) started the app with,
/// if any: Wayland's activation token, or X11's startup notification id --
/// the one for the window system the app will run on, as winit picks it.
/// Taken out of the environment, so programs the app opens later (a
/// browser, the file manager) don't present it as their own.
#[cfg(all(unix, not(target_os = "macos")))]
fn take_startup_token() -> Option<String> {
    let wayland = std::env::var_os("WAYLAND_DISPLAY").is_some()
        || std::env::var_os("WAYLAND_SOCKET").is_some();
    let name = if wayland {
        "XDG_ACTIVATION_TOKEN"
    } else {
        "DESKTOP_STARTUP_ID"
    };
    let token = std::env::var(name).ok().filter(|token| !token.is_empty());
    std::env::remove_var("XDG_ACTIVATION_TOKEN");
    std::env::remove_var("DESKTOP_STARTUP_ID");
    token
}

/// Sets up Slint's winit backend, with the main window put back where it
/// was as the event loop starts (see `window_placement`).
///
/// On Linux, also names the windows after the desktop entry (see
/// `platform::desktop_id`), so the desktop shows them with its name and
/// icon, and hands the main window -- the first one made -- the launcher's
/// token. With it, the window takes focus as it opens, and the launcher's
/// "starting" feedback (a bouncing cursor, a spinner in the task bar) ends
/// right then instead of at a time-out. Neither Slint nor winit passes the
/// token on by itself.
fn select_backend(
    placement: &Rc<WindowPlacement>,
    #[cfg(all(unix, not(target_os = "macos")))] startup_token: Option<String>,
) {
    let selector =
        slint::BackendSelector::new().with_winit_custom_application_handler(placement.handler());
    #[cfg(all(unix, not(target_os = "macos")))]
    let selector = {
        use slint::winit_030::winit::platform::startup_notify::WindowAttributesExtStartupNotify;
        use slint::winit_030::winit::window::ActivationToken;

        let token = std::cell::Cell::new(startup_token.map(ActivationToken::from_raw));
        selector.with_winit_window_attributes_hook(move |attributes| match token.take() {
            Some(token) => attributes.with_activation_token(token),
            None => attributes,
        })
    };
    if let Err(e) = selector.select() {
        tracing::warn!("couldn't set up the window system backend: {e}");
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    if let Err(e) = slint::set_xdg_app_id(platform::desktop_id()) {
        tracing::warn!("couldn't set the app id: {e}");
    }
}

/// A Windows GUI program starts without a console, so the log would go
/// nowhere: started from a terminal (as by `cargo run`), it writes to that
/// one instead. Output redirected to a file or a pipe already has somewhere
/// to go, and is left there.
#[cfg(windows)]
fn attach_parent_console() {
    use windows::Win32::System::Console::{
        AttachConsole, GetStdHandle, ATTACH_PARENT_PROCESS, STD_OUTPUT_HANDLE,
    };
    // SAFETY: plain calls; without a parent console, attaching just fails.
    unsafe {
        if GetStdHandle(STD_OUTPUT_HANDLE).is_err() {
            let _ = AttachConsole(ATTACH_PARENT_PROCESS);
        }
    }
}

/// Keeps Windows' own error boxes away: "Openbar5000 has stopped working"
/// (the crash window says it instead -- see `crash_report`), and "There is
/// no disk in the drive" for a playlist on a removable drive. Either takes
/// focus, which knocks a full-screen game out of full screen.
#[cfg(windows)]
fn quiet_error_dialogs() {
    use windows::Win32::System::Diagnostics::Debug::{
        GetErrorMode, SetErrorMode, SEM_FAILCRITICALERRORS, SEM_NOGPFAULTERRORBOX,
        SEM_NOOPENFILEERRORBOX, THREAD_ERROR_MODE,
    };
    // SAFETY: plain calls.
    unsafe {
        let mode = THREAD_ERROR_MODE(GetErrorMode());
        SetErrorMode(
            mode | SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX | SEM_NOOPENFILEERRORBOX,
        );
    }
}

/// Logs at INFO, except libraries whose warnings aren't actionable for a
/// user: lofty notes it *couldn't write back* tags it read fine (e.g. an
/// ID3v2 block inside a FLAC, issue #20), symphonia's MP3 decoder reports
/// expected warm-up after seeks, and zbus reports Linux desktop portal
/// internals around the file dialogs. `RUST_LOG` (e.g.
/// `RUST_LOG=debug` or `RUST_LOG=lofty=warn,info`) overrides all of this.
///
/// With crash reports on, the log also goes to the crash watcher, for its
/// report.
fn init_logging(crash_reports: bool) {
    use tracing_subscriber::filter::Targets;
    use tracing_subscriber::prelude::*;

    let filter = std::env::var("RUST_LOG")
        .ok()
        .and_then(|spec| spec.parse::<Targets>().ok())
        .unwrap_or_else(|| {
            Targets::new()
                .with_default(tracing::Level::INFO)
                .with_target("lofty", tracing::Level::ERROR)
                // Symphonia's tag reader warns about tags it skips, like a
                // too-long MusicBrainz file ID ("ufid indentifier exceeds 64
                // bytes"): the rest of the tags, and the audio, read fine.
                .with_target("symphonia_metadata", tracing::Level::ERROR)
                // MP3 decoders note "using xing header" on every open and
                // "invalid main_data_begin" for the first frame or two after
                // starting mid-file (waveform slices, seeks): those frames
                // are decoder warm-up that's discarded anyway.
                .with_target("symphonia_bundle_mp3", tracing::Level::ERROR)
                .with_target("symphonia_core", tracing::Level::WARN)
                // The WAV reader notes every chunk it skips, such as the
                // JUNK padding many WAV files carry, at every open (and the
                // waveform opens the file again): the audio reads fine.
                .with_target("symphonia_format_riff", tracing::Level::WARN)
                .with_target("zbus", tracing::Level::ERROR)
                // Warns "could not find pipe" on every connection attempt
                // while Discord isn't running -- expected, and shown as the
                // status in Preferences instead (issue #29).
                .with_target("discord_rich_presence", tracing::Level::ERROR)
        });
    let watcher_log = crash_reports.then(|| {
        tracing_subscriber::fmt::layer()
            .with_ansi(false)
            .with_writer(crash_report::WatcherLog::default)
    });
    tracing_subscriber::registry()
        .with(tracing_subscriber::fmt::layer())
        .with(watcher_log)
        .with(filter)
        .init();
}
