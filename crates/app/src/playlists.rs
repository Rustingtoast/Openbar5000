//! Several named playlists (issue #33): the one shown is the "active" one,
//! and every change to it is saved under its id (see `wiring`, which saves
//! each `PlaylistUpdated` to the playlist it names). Switching never
//! interrupts playback -- the song playing carries on, and the next one
//! comes from the new playlist. File > New Playlist, the summary bar's
//! menu and the Playlist Manager window all drive this.
//!
//! Playing from the media library shows its tracks in a throwaway "Library"
//! playlist instead (issue #37), which is never saved and goes away when a
//! named playlist is chosen again. Meanwhile, adding tracks goes to the
//! active named playlist, and opening files returns to it first.

use crate::settings::Settings;
use crate::store::{PlaylistInfo, Store};
use engine::{EngineCommand, PlaybackEngine, TEMP_PLAYLIST_ID};
use slint::{ComponentHandle, ModelRc, VecModel};
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use ui::{MainWindow, PlaylistChoice, PlaylistManagerRow, PlaylistManagerWindow};

/// `base`, or `base 2`, `base 3`... -- the first not in `taken`.
pub fn unique_name(base: &str, taken: &[String]) -> String {
    if !taken.iter().any(|name| name == base) {
        return base.to_string();
    }
    (2..)
        .map(|n| format!("{base} {n}"))
        .find(|name| !taken.contains(name))
        .expect("an unused number exists")
}

pub struct Playlists {
    main: slint::Weak<MainWindow>,
    manager: PlaylistManagerWindow,
    engine: Rc<PlaybackEngine>,
    store: Rc<Store>,
    settings: Rc<RefCell<Settings>>,
    list: RefCell<Vec<PlaylistInfo>>,
    active: Cell<i64>,
    /// The playlist the engine holds: the one it was last told to show,
    /// or last reported (see `engine_reported`). [`TEMP_PLAYLIST_ID`] while
    /// it's the media library's throwaway one.
    held: Cell<i64>,
    /// A cut or copied playlist: name and paths, for Paste.
    clipboard: RefCell<Option<(String, Vec<PathBuf>)>>,
}

impl Playlists {
    /// Shows the saved active playlist (restoring it at startup); returns
    /// how many tracks it has, for the loading indicator.
    pub fn wire(
        main: &MainWindow,
        manager: &PlaylistManagerWindow,
        engine: Rc<PlaybackEngine>,
        store: Rc<Store>,
        settings: Rc<RefCell<Settings>>,
    ) -> (Rc<Self>, usize) {
        let list = store.playlists();
        let saved = settings.borrow().active_playlist;
        let active = list.iter().find(|p| p.id == saved).unwrap_or(&list[0]).id;
        let playlists = Rc::new(Self {
            main: main.as_weak(),
            manager: manager.clone_strong(),
            engine,
            store,
            settings,
            list: RefCell::new(list),
            active: Cell::new(active),
            held: Cell::new(active),
            clipboard: RefCell::new(None),
        });
        let paths = playlists.store.playlist_paths(active, false);
        let count = paths.len();
        playlists.engine.send(EngineCommand::SwitchPlaylist { id: active, paths });
        playlists.refresh();

        macro_rules! on {
            ($window:ident . $callback:ident, |$p:ident $(, $arg:ident)*| $body:expr) => {{
                let weak = Rc::downgrade(&playlists);
                $window.$callback(move |$($arg),*| {
                    if let Some($p) = weak.upgrade() {
                        $body;
                    }
                });
            }};
        }
        on!(main.on_playlist_chosen, |p, index| p.activate_index(index));
        on!(main.on_new_playlist_clicked, |p| p.new_playlist());
        on!(main.on_playlist_manager_clicked, |p| p.open_manager());
        on!(manager.on_activate, |p, index| p.activate_index(index));
        on!(manager.on_rename, |p, index, name| p.rename(index, &name));
        on!(manager.on_remove, |p, index| p.remove(index));
        on!(manager.on_create_new, |p| p.new_playlist());
        on!(manager.on_cut, |p, index| {
            if p.copy(index) {
                p.remove(index);
            }
        });
        on!(manager.on_copy, |p, index| {
            p.copy(index);
        });
        on!(manager.on_paste, |p| p.paste());
        (playlists, count)
    }

    /// Re-reads the list (names, counts) into the menu and the manager.
    pub fn refresh(&self) {
        let list = self.store.playlists();
        let active = self.active.get();
        // While the library's tracks are shown, no named playlist is.
        let library = self.showing_library();
        if let Some(main) = self.main.upgrade() {
            // A fresh model each time: activating a checkable menu item
            // toggles its own check mark (see `show_sort_choices`).
            main.set_playlist_choices(ModelRc::from(Rc::new(VecModel::from(
                list.iter()
                    .map(|p| PlaylistChoice { title: p.name.as_str().into(), checked: !library && p.id == active })
                    .collect::<Vec<_>>(),
            ))));
            let name = if library {
                "Library".to_string()
            } else {
                list.iter().find(|p| p.id == active).map(|p| p.name.clone()).unwrap_or_default()
            };
            main.set_playlist_name(name.into());
        }
        self.manager.set_rows(ModelRc::from(Rc::new(VecModel::from(
            list.iter()
                .map(|p| PlaylistManagerRow {
                    name: p.name.as_str().into(),
                    count: p.count.to_string().into(),
                    active: !library && p.id == active,
                })
                .collect::<Vec<_>>(),
        ))));
        self.manager.set_can_paste(self.clipboard.borrow().is_some());
        if self.manager.get_selected() >= list.len() as i32 {
            self.manager.set_selected(list.len() as i32 - 1);
        }
        *self.list.borrow_mut() = list;
    }

    fn id_at(&self, index: i32) -> Option<i64> {
        usize::try_from(index).ok().and_then(|i| self.list.borrow().get(i).map(|p| p.id))
    }

    fn activate_index(&self, index: i32) {
        if let Some(id) = self.id_at(index) {
            self.activate(id);
        }
    }

    /// Shows playlist `id`. Choosing the active one again leaves the
    /// library's tracks for it.
    pub fn activate(&self, id: i64) {
        if id == self.active.get() && id == self.held.get() {
            return;
        }
        self.active.set(id);
        self.settings.borrow_mut().active_playlist = id;
        self.settings.borrow().save(&self.store);
        let paths = self.store.playlist_paths(id, false);
        self.engine.send(EngineCommand::SwitchPlaylist { id, paths });
        // Commands are handled in order: whatever is sent from now on
        // applies to this playlist.
        self.held.set(id);
        self.refresh();
    }

    /// Plays `paths` from `start` in the throwaway "Library" playlist,
    /// leaving the named ones as they are.
    pub fn play_library(&self, paths: Vec<PathBuf>, start: usize) {
        self.engine.send(EngineCommand::PlayLibrary { paths, start });
        self.held.set(TEMP_PLAYLIST_ID);
    }

    /// Before something replaces what's shown (Open Files...): back from
    /// the library's tracks to the active named playlist, so the result is
    /// saved there like any other change to it.
    pub fn leave_library(&self) {
        if self.showing_library() {
            self.activate(self.active.get());
        }
    }

    /// The engine says it holds playlist `id` (`PlaylistUpdated`).
    pub fn engine_reported(&self, id: i64) {
        self.held.set(id);
    }

    fn showing_library(&self) -> bool {
        self.held.get() == TEMP_PLAYLIST_ID
    }

    fn names(&self) -> Vec<String> {
        self.list.borrow().iter().map(|p| p.name.clone()).collect()
    }

    /// An empty playlist, shown at once -- Open Files/Folder then fill it.
    pub fn new_playlist(&self) {
        let name = unique_name("New Playlist", &self.names());
        let id = self.store.create_playlist(&name, &[]);
        self.refresh();
        self.activate(id);
        let index = self.list.borrow().iter().position(|p| p.id == id);
        if let Some(index) = index {
            self.manager.set_selected(index as i32);
        }
    }

    fn rename(&self, index: i32, name: &str) {
        let name = name.trim();
        if let (Some(id), false) = (self.id_at(index), name.is_empty()) {
            self.store.rename_playlist(id, name);
            self.refresh();
        }
    }

    /// Deletes a playlist -- never the last one. Removing the active one
    /// shows its neighbour first.
    fn remove(&self, index: i32) {
        let Some(id) = self.id_at(index) else { return };
        let neighbour = {
            let list = self.list.borrow();
            if list.len() < 2 {
                return;
            }
            let i = index as usize;
            list.get(i + 1).or_else(|| list.get(i.wrapping_sub(1))).map(|p| p.id)
        };
        if id == self.active.get() {
            if let Some(neighbour) = neighbour {
                self.activate(neighbour);
            }
        }
        self.store.delete_playlist(id);
        self.refresh();
    }

    /// Puts the playlist on the internal clipboard; `false` if there's none.
    fn copy(&self, index: i32) -> bool {
        let Some(info) = usize::try_from(index).ok().and_then(|i| self.list.borrow().get(i).cloned()) else {
            return false;
        };
        let paths = self.store.playlist_paths(info.id, true);
        *self.clipboard.borrow_mut() = Some((info.name, paths));
        self.manager.set_can_paste(true);
        true
    }

    fn paste(&self) {
        let Some((name, paths)) = self.clipboard.borrow().clone() else { return };
        let name = unique_name(&name, &self.names());
        self.store.create_playlist(&name, &paths);
        self.refresh();
    }

    /// Adds `paths` to the end of the playlist at `index`.
    pub fn send_to(&self, index: i32, paths: Vec<PathBuf>) {
        if let Some(id) = self.id_at(index) {
            self.append(id, paths);
        }
    }

    /// Adds `paths` to the end of the active named playlist -- even while
    /// the library's tracks are shown, which would lose them.
    pub fn add_to_active(&self, paths: Vec<PathBuf>) {
        self.append(self.active.get(), paths);
    }

    /// Adds the songs in folder `dir` not in the active playlist yet to its
    /// end (a music folder just added to the library).
    pub fn add_folder_to_active(self: &Rc<Self>, dir: PathBuf) {
        let id = self.active.get();
        if id == self.held.get() {
            // Shown: the engine searches the folder, off this thread.
            self.engine.send(EngineCommand::AppendFolder(dir));
            return;
        }
        // Not shown (the library's songs are): searched on a thread of its
        // own, since a big folder takes a while, and added once it's done.
        let (tx, rx) = std::sync::mpsc::channel();
        let spawned = std::thread::Builder::new()
            .name("folder search".into())
            .spawn(move || {
                let _ = tx.send(engine::scan_audio_files(&dir));
            });
        if spawned.is_err() {
            return;
        }
        fn wait(playlists: std::rc::Weak<Playlists>, id: i64, rx: std::sync::mpsc::Receiver<Vec<PathBuf>>) {
            slint::Timer::single_shot(std::time::Duration::from_millis(50), move || {
                let Some(this) = playlists.upgrade() else { return };
                match rx.try_recv() {
                    Ok(found) => {
                        let known: std::collections::HashSet<PathBuf> = this.store.playlist_paths(id, true).into_iter().collect();
                        this.append(id, found.into_iter().filter(|p| !known.contains(p)).collect());
                    }
                    Err(std::sync::mpsc::TryRecvError::Empty) => wait(playlists, id, rx),
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {}
                }
            });
        }
        wait(Rc::downgrade(self), id, rx);
    }

    fn append(&self, id: i64, paths: Vec<PathBuf>) {
        if paths.is_empty() {
            return;
        }
        if id == self.held.get() {
            // Shown: through the engine, which saves it as usual.
            self.engine.send(EngineCommand::AppendToPlaylist(paths));
        } else {
            let mut all = self.store.playlist_paths(id, true);
            all.extend(paths);
            self.store.save_playlist(id, &all);
            self.refresh();
        }
    }

    /// A new playlist holding `paths`, shown at once.
    pub fn send_to_new(&self, paths: Vec<PathBuf>) {
        if paths.is_empty() {
            return;
        }
        let name = unique_name("New Playlist", &self.names());
        let id = self.store.create_playlist(&name, &paths);
        self.refresh();
        self.activate(id);
    }

    /// A new playlist from the playlist file at `path` (M3U, M3U8, PLS),
    /// named after it and shown at once. Its songs that aren't there (moved,
    /// deleted, on a drive not plugged in) and web streams are left out.
    /// Returns what to say: what was added and what was left out.
    pub fn import(&self, path: &Path) -> Result<String, String> {
        let file = engine::read_playlist_file(path)?;
        let listed = file.paths.len();
        let missing = file
            .paths
            .iter()
            .filter(|p| !(engine::is_cue_sheet(p) && p.is_file()) && !(engine::track_exists(p) && is_song(p)))
            .count();
        // A CUE sheet listed: its songs.
        let songs: Vec<PathBuf> = engine::expand_cue_sheets(file.paths)
            .into_iter()
            .filter(|song| engine::track_exists(song) && is_song(song))
            .collect();
        let name = path.file_stem().map(|s| s.to_string_lossy().trim().to_string()).filter(|s| !s.is_empty());
        let name = name.unwrap_or_else(|| "Imported Playlist".into());
        if songs.is_empty() {
            return Err(if listed == 0 && file.streams == 0 {
                format!("\u{201c}{name}\u{201d} lists no songs.")
            } else {
                format!("None of the songs \u{201c}{name}\u{201d} lists were found.")
            });
        }
        let name = unique_name(&name, &self.names());
        let count = songs.len();
        let id = self.store.create_playlist(&name, &songs);
        self.refresh();
        self.activate(id);
        let mut left_out = Vec::new();
        if missing > 0 {
            left_out.push(format!("{missing} not found"));
        }
        if file.streams > 0 {
            left_out.push(format!("{} web stream{} left out", file.streams, plural(file.streams)));
        }
        let songs = format!("{count} song{}", plural(count));
        Ok(if left_out.is_empty() {
            format!("Imported \u{201c}{name}\u{201d}: {songs}")
        } else {
            format!("Imported \u{201c}{name}\u{201d}: {songs} ({})", left_out.join(", "))
        })
    }

    fn open_manager(&self) {
        self.refresh();
        let active = self.list.borrow().iter().position(|p| p.id == self.active.get());
        self.manager.set_selected(active.map_or(-1, |i| i as i32));
        self.manager.set_renaming(-1);
        crate::platform::show_in_front(self.manager.window());
    }
}

fn plural(count: usize) -> &'static str {
    if count == 1 { "" } else { "s" }
}

/// A file this player plays, or a CUE sheet's song (a playlist file may
/// list anything: pictures, text, other playlists).
fn is_song(path: &Path) -> bool {
    engine::cue_track(path).is_some()
        || path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| engine::AUDIO_EXTENSIONS.iter().any(|known| known.eq_ignore_ascii_case(e)))
}

/// The playlist file name offered for a playlist called `name`: what a
/// file name can't hold made a `-`.
pub fn export_file_name(name: &str) -> String {
    let name: String = name
        .trim()
        .chars()
        .map(|c| if matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || c.is_control() { '-' } else { c })
        .collect();
    let name = name.trim_matches(['.', ' ']);
    format!("{}.m3u8", if name.is_empty() { "Playlist" } else { name })
}

/// Saves `tracks` as the playlist file `path` -- an M3U8 unless it's named
/// `.m3u` or `.pls` (".m3u8" added to a name without one of those).
/// Returns what to say.
pub fn export(path: &Path, tracks: &[engine::Track]) -> Result<String, String> {
    if tracks.is_empty() {
        return Err("Nothing to export: the playlist is empty.".into());
    }
    let path = if engine::is_playlist_file(path) {
        path.to_path_buf()
    } else {
        let mut name = path.as_os_str().to_owned();
        name.push(".m3u8");
        PathBuf::from(name)
    };
    engine::write_playlist_file(&path, &export_entries(tracks))?;
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    Ok(format!("Saved \u{201c}{name}\u{201d}: {} song{}", tracks.len(), plural(tracks.len())))
}

/// The songs `tracks` as a playlist file lists them: each with its artist
/// and title, and length.
pub fn export_entries(tracks: &[engine::Track]) -> Vec<engine::PlaylistFileEntry> {
    tracks
        .iter()
        .map(|track| {
            let m = &track.metadata;
            let artist = if m.artist.trim().is_empty() { m.album_artist.trim() } else { m.artist.trim() };
            let title = match (artist.is_empty(), m.title.trim()) {
                (_, "") => String::new(),
                (true, title) => title.to_string(),
                (false, title) => format!("{artist} - {title}"),
            };
            let seconds = (!m.duration.is_zero()).then(|| m.duration.as_secs_f64().round() as u64);
            engine::PlaylistFileEntry { path: track.path.clone(), title, seconds }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_names_count_up_past_taken_ones() {
        let taken = vec!["New Playlist".to_string(), "New Playlist 2".to_string(), "Chill".to_string()];
        assert_eq!(unique_name("New Playlist", &taken), "New Playlist 3");
        assert_eq!(unique_name("Trance", &taken), "Trance");
        assert_eq!(unique_name("Chill", &taken), "Chill 2");
    }
}
