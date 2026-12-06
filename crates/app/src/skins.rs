//! Skins: a whole new main window from a plugin, made in Slint.
//!
//! A skin is a `.slint` file a plugin names in its manifest (`[[skins]]`).
//! It exports a component `Skin` and draws whatever it likes with what the
//! skin API gives it: `openbar.slint` (`skin-api/` in this crate, written
//! out where skins import it from as `@openbar`). That's a `Player` global
//! -- the song playing, the position, the playlist, the queue, the lyrics,
//! and callbacks to play, seek, queue and so on -- and a `Colors` global
//! with the user's theme.
//!
//! When the user chooses a skin (Preferences > Appearance), it's compiled
//! with Slint's interpreter and shown in a window of its own, in the
//! classic window's place. The classic window keeps running unseen: it's
//! where everything is still wired (`wiring`), and the skin is a view of
//! it -- [`Bridge`] copies what the contract names across as it changes,
//! shares its lists (mapped, not copied), and passes the skin's callbacks
//! back as the classic window's own. So a skin can't break the player, and
//! the API only ever grows.
//!
//! Whatever a skin does, the way back is always there: Ctrl+Shift+K (the
//! host window around the skin catches it before the skin sees it), the
//! Plugins menu's (classic window's) Preferences, switching the plugin off,
//! or a skin that fails to compile -- the classic window comes back and
//! says why.
//!
//! For skin makers, the skin's files are watched: saved, it's compiled
//! again and swapped in, or the error shown and the last good one kept.

use crate::settings::Settings;
use crate::store::Store;
use slint::{ComponentHandle, ModelExt, ModelRc, SharedString, Timer, TimerMode};
use slint_interpreter::{ComponentDefinition, ComponentInstance, Struct, Value};
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, SystemTime};
use ui::{MainWindow, Theme};

/// The skin API, as skins import it (`@openbar`).
pub const API: &str = include_str!("../skin-api/openbar.slint");

/// What a skin's own file must export.
pub const SKIN_COMPONENT: &str = "Skin";

/// How often the skin is brought up to date with the classic window: as
/// often as the classic window's own position display.
const SYNC_EVERY: Duration = Duration::from_millis(33);
/// As [`SYNC_EVERY`], while the skin's window can't be seen.
const SYNC_UNSEEN_EVERY: Duration = Duration::from_millis(500);

/// How often a skin's files are looked at for changes.
const WATCH_EVERY: Duration = Duration::from_secs(1);

/// A skin a running plugin brings.
#[derive(Debug, Clone, PartialEq)]
pub struct SkinFile {
    pub plugin_id: String,
    pub plugin_name: String,
    /// As its manifest names it.
    pub name: String,
    /// Its `.slint` file.
    pub path: PathBuf,
}

impl SkinFile {
    /// How settings remember it: "plugin-id/Name".
    pub fn id(&self) -> String {
        format!("{}/{}", self.plugin_id, self.name)
    }

    /// As Preferences shows it: "Night (Neon Pack)", or "Shelf" alone for
    /// a skin named as its plugin is.
    pub fn title(&self) -> String {
        if self.name == self.plugin_name { self.name.clone() } else { format!("{} ({})", self.name, self.plugin_name) }
    }
}

/// Writes the skin API into `dir` (if it isn't there as this build has it)
/// and says where: what `@openbar` is, and a file skin makers can read.
pub fn write_api(dir: &Path) -> std::io::Result<PathBuf> {
    let path = dir.join("openbar.slint");
    if std::fs::read_to_string(&path).ok().as_deref() != Some(API) {
        std::fs::create_dir_all(dir)?;
        std::fs::write(&path, API)?;
    }
    Ok(path)
}

/// The window around a skin: the skin filling it, and Ctrl+Shift+K caught
/// before the skin can take it. The API's globals are exported from here,
/// so the app can reach them.
fn host_source(skin: &Path) -> String {
    let skin = skin.to_string_lossy().replace('\\', "/").replace('"', "\\\"");
    format!(
        r#"import {{ {SKIN_COMPONENT} }} from "{skin}";
import {{ Player, Colors }} from "@openbar";
export {{ Player, Colors }}

export component SkinHost inherits Window {{
    in property <image> app-icon;
    in property <string> window-title: "Openbar5000";
    /// The Plugins menu's items, the skins (Classic first) and the one
    /// showing, for the menu bar.
    in property <[string]> plugin-menu;
    in property <[string]> skins;
    in property <int> skin-index;
    /// Why the skin's newest version didn't compile ("" when all's well):
    /// shown over it, as the version that worked goes on showing.
    in-out property <string> error;
    /// A menu item chosen: "open-files", "preferences", ... (see
    /// `app::skins::MENU`).
    callback menu(string);
    callback plugin-menu-chosen(int);
    callback skin-chosen(int);
    title: root.window-title;
    icon: root.app-icon;
    background: Colors.background;
    min-width: 360px;
    min-height: 240px;
    preferred-width: 1100px;
    preferred-height: 700px;
    keys := FocusScope {{
        capture-key-pressed(event) => {{
            if (event.modifiers.control || event.modifiers.meta) && event.modifiers.shift
                && (event.text == "k" || event.text == "K") {{
                Player.classic();
                return accept;
            }}
            reject
        }}
        {SKIN_COMPONENT} {{
            width: 100%;
            height: 100%;
        }}
    }}
    init => {{ keys.focus(); }}

    // A skin maker's mistake, said where they're looking. Its own colours:
    // readable whatever the skin and theme.
    if root.error != "": Rectangle {{
        x: 12px;
        y: parent.height - self.height - 12px;
        width: parent.width - 24px;
        height: banner.preferred-height;
        border-radius: 6px;
        background: #4a1c1c;
        border-width: 1px;
        border-color: #b04040;
        drop-shadow-blur: 8px;
        drop-shadow-color: #00000080;
        banner := HorizontalLayout {{
            padding: 10px;
            spacing: 10px;
            Text {{
                text: root.error;
                color: #ffffff;
                font-size: 13px;
                wrap: word-wrap;
                horizontal-stretch: 1;
                vertical-alignment: center;
            }}
            Rectangle {{
                width: 24px;
                height: 24px;
                border-radius: 4px;
                background: close.has-hover ? #ffffff30 : transparent;
                accessible-role: button;
                accessible-label: "Dismiss";
                Text {{ text: "\u{{2715}}"; color: #ffffff; font-size: 13px; }}
                close := TouchArea {{ clicked => {{ root.error = ""; }} }}
            }}
        }}
    }}

    // Always there, whatever the skin: the way to everything else.
    MenuBar {{
        Menu {{
            title: "File";
            MenuItem {{ title: "Open Files..."; activated => {{ root.menu("open-files"); }} }}
            MenuItem {{ title: "Open Folder..."; activated => {{ root.menu("open-folder"); }} }}
            MenuItem {{ title: "Playlist Manager..."; activated => {{ root.menu("playlists"); }} }}
            MenuItem {{ title: "Preferences..."; activated => {{ root.menu("preferences"); }} }}
            MenuSeparator {{}}
            MenuItem {{ title: "Exit"; activated => {{ root.menu("exit"); }} }}
        }}
        Menu {{
            title: "Playback";
            MenuItem {{ title: Player.playing ? "Pause" : "Play"; activated => {{ Player.play-pause(); }} }}
            MenuItem {{ title: "Stop"; activated => {{ Player.stop(); }} }}
            MenuItem {{ title: "Previous"; activated => {{ Player.previous(); }} }}
            MenuItem {{ title: "Next"; activated => {{ Player.next(); }} }}
            MenuSeparator {{}}
            MenuItem {{ title: "Equalizer..."; activated => {{ root.menu("equalizer"); }} }}
        }}
        Menu {{
            title: "View";
            Menu {{
                title: "Skin";
                for title[i] in root.skins: MenuItem {{
                    title: title + (i == 0 ? "   (Ctrl+Shift+K)" : "");
                    checkable: true;
                    checked: i == root.skin-index;
                    activated => {{ root.skin-chosen(i); }}
                }}
            }}
            MenuItem {{ title: "Statistics..."; activated => {{ root.menu("statistics"); }} }}
        }}
        Menu {{
            title: "Plugins";
            for title[i] in root.plugin-menu: MenuItem {{
                title: title;
                activated => {{ root.plugin-menu-chosen(i); }}
            }}
            if root.plugin-menu.length > 0: MenuSeparator {{}}
            MenuItem {{ title: "Manage Plugins..."; activated => {{ root.menu("plugins"); }} }}
        }}
        Menu {{
            title: "Help";
            MenuItem {{ title: "Documentation..."; activated => {{ root.menu("docs"); }} }}
            MenuItem {{ title: "About Openbar5000..."; activated => {{ root.menu("about"); }} }}
        }}
    }}
}}
"#
    )
}

/// Compiles the skin at `skin` against the API at `api`: its window, or
/// the errors, as a skin maker would want them (file:line: message).
pub fn compile(skin: &Path, api: &Path) -> Result<ComponentDefinition, String> {
    if !skin.is_file() {
        return Err(format!("{} isn't there", skin.display()));
    }
    let mut compiler = slint_interpreter::Compiler::default();
    compiler.set_library_paths(HashMap::from([("openbar".to_string(), api.to_path_buf())]));
    let host = skin.with_file_name(".openbar5000-skin-host.slint");
    let result = spin_on::spin_on(compiler.build_from_source(host_source(skin), host));
    let errors: Vec<String> = result
        .diagnostics()
        .filter(|d| d.level() == slint_interpreter::DiagnosticLevel::Error)
        .map(|d| {
            let file = d.source_file().map(|f| f.file_name().unwrap_or_default().to_string_lossy().into_owned());
            let (line, column) = d.line_column();
            match file.as_deref() {
                Some(".openbar5000-skin-host.slint") | None => d.message().to_string(),
                Some(file) => format!("{file}:{line}:{column}: {}", d.message()),
            }
        })
        .collect();
    if !errors.is_empty() {
        // A skin without `Skin` gets a plainer word than Slint's.
        if errors.iter().any(|e| e.contains(&format!("No exported type called '{SKIN_COMPONENT}'"))) {
            return Err(format!("{} doesn't export a component called {SKIN_COMPONENT}", skin.display()));
        }
        return Err(errors.join("\n"));
    }
    result.component("SkinHost").ok_or_else(|| "the skin's window didn't compile".to_string())
}

// --- The bridge: the classic window's state into the skin's `Player` ----

fn string(text: impl Into<SharedString>) -> Value {
    Value::String(text.into())
}

fn record(fields: impl IntoIterator<Item = (&'static str, Value)>) -> Value {
    Value::Struct(fields.into_iter().map(|(name, value)| (name.to_string(), value)).collect::<Struct>())
}

fn row(row: ui::PlaylistRow) -> Value {
    record([
        ("is-header", Value::Bool(row.is_header)),
        ("track-index", Value::Number(row.track_index.into())),
        ("track-number", string(row.track_number)),
        ("title", string(row.title)),
        ("artist", string(row.artist)),
        ("album", string(row.album)),
        ("duration", string(row.duration)),
        ("is-current", Value::Bool(row.is_current)),
        ("group-title", string(row.group_title)),
        ("group-subtitle", string(row.group_subtitle)),
        ("group-info", string(row.group_info)),
        ("group-date", string(row.group_date)),
        ("cover", Value::Image(row.cover_image)),
        ("has-cover", Value::Bool(row.has_cover)),
    ])
}

fn track(row: ui::QueueRow) -> Value {
    record([
        ("title", string(row.title)),
        ("artist", string(row.artist)),
        ("duration", string(row.duration)),
        ("cover", Value::Image(row.cover)),
        ("has-cover", Value::Bool(row.has_cover)),
    ])
}

fn playlist(choice: ui::PlaylistChoice) -> Value {
    record([("title", string(choice.title)), ("current", Value::Bool(choice.checked))])
}

fn lyric(line: ui::LyricLine) -> Value {
    record([("text", string(line.text))])
}

/// One of the classic window's lists, shown in the skin: mapped as it's
/// read, so the skin sees every change to it, and remapped only when the
/// classic window is given another list altogether.
struct SharedList<T: 'static> {
    source: Option<ModelRc<T>>,
}

impl<T: Clone + 'static> SharedList<T> {
    fn new() -> Self {
        Self { source: None }
    }

    /// The mapped list if `now` isn't the one already mapped.
    fn update(&mut self, now: ModelRc<T>, map: fn(T) -> Value) -> Option<Value> {
        if self.source.as_ref() == Some(&now) {
            return None;
        }
        self.source = Some(now.clone());
        Some(Value::Model(ModelRc::new(now.map(map))))
    }
}

/// Where a skin's errors go ([`Skins::on_error`]).
type ErrorReport = Box<dyn Fn(String)>;

/// See the module's comment.
struct Bridge {
    playlist: SharedList<ui::PlaylistRow>,
    playlists: SharedList<ui::PlaylistChoice>,
    queued: SharedList<ui::QueueRow>,
    upcoming: SharedList<ui::QueueRow>,
    lyrics: SharedList<ui::LyricLine>,
    plugin_menu: SharedList<SharedString>,
    /// The values last given, so only changes are passed on (a change is
    /// a redraw).
    last: HashMap<&'static str, Value>,
}

impl Bridge {
    fn new() -> Self {
        Self {
            playlist: SharedList::new(),
            playlists: SharedList::new(),
            queued: SharedList::new(),
            upcoming: SharedList::new(),
            lyrics: SharedList::new(),
            plugin_menu: SharedList::new(),
            last: HashMap::new(),
        }
    }

    /// The `Player` and `Colors` values the classic window has now.
    fn values(main: &MainWindow) -> Vec<(&'static str, &'static str, Value)> {
        let theme = main.global::<Theme>();
        let repeat = if main.get_repeat_one_active() {
            "one"
        } else if main.get_loop_active() {
            "all"
        } else {
            "off"
        };
        vec![
            ("Player", "title", string(main.get_track_title())),
            ("Player", "artist", string(main.get_track_artist())),
            ("Player", "album", string(main.get_track_album())),
            ("Player", "cover", Value::Image(main.get_album_art())),
            ("Player", "has-cover", Value::Bool(main.get_has_album_art())),
            ("Player", "playing", Value::Bool(main.get_is_playing())),
            ("Player", "position", Value::Number(main.get_position_seconds().into())),
            ("Player", "duration", Value::Number(main.get_duration_seconds().into())),
            ("Player", "position-text", string(main.get_position_text())),
            ("Player", "duration-text", string(main.get_duration_text())),
            ("Player", "volume", Value::Number(main.get_volume().into())),
            ("Player", "muted", Value::Bool(main.get_volume_muted())),
            ("Player", "shuffle", Value::Bool(main.get_shuffle_active())),
            ("Player", "repeat", string(repeat)),
            ("Player", "playlist-name", string(main.get_playlist_name())),
            ("Player", "playlist-summary", string(main.get_playlist_summary())),
            ("Player", "has-now", Value::Bool(main.get_queue_has_current())),
            ("Player", "now", track(main.get_queue_current())),
            ("Player", "playing-from", string(main.get_queue_playing_from())),
            ("Player", "lyric-line", Value::Number(main.get_lyric_active_line().into())),
            ("Player", "lyrics-synced", Value::Bool(main.get_lyrics_synced())),
            ("Player", "lyrics-status", string(main.get_lyric_status())),
            ("Colors", "background", Value::Brush(theme.get_bg_base().into())),
            ("Colors", "surface", Value::Brush(theme.get_bg_raised().into())),
            ("Colors", "sunken", Value::Brush(theme.get_bg_sunken().into())),
            ("Colors", "text", Value::Brush(theme.get_text_primary().into())),
            ("Colors", "text-muted", Value::Brush(theme.get_text_muted().into())),
            ("Colors", "accent", Value::Brush(theme.get_accent().into())),
            ("Colors", "accent-text", Value::Brush(theme.get_accent_text().into())),
        ]
    }

    /// Brings `skin` up to date with `main`: only what changed.
    fn sync(&mut self, main: &MainWindow, skin: &ComponentInstance) {
        let set = |global: &str, name: &str, value: Value| {
            if let Err(e) = skin.set_global_property(global, name, value) {
                tracing::warn!("skin: {global}.{name}: {e}");
            }
        };
        for (global, name, value) in Self::values(main) {
            if self.last.get(name) != Some(&value) {
                self.last.insert(name, value.clone());
                set(global, name, value);
            }
        }
        if let Some(list) = self.playlist.update(main.get_playlist_rows(), row) {
            set("Player", "playlist", list);
        }
        if let Some(list) = self.playlists.update(main.get_playlist_choices(), playlist) {
            set("Player", "playlists", list);
        }
        if let Some(list) = self.queued.update(main.get_queue_queued(), track) {
            set("Player", "queued", list);
        }
        if let Some(list) = self.upcoming.update(main.get_queue_upcoming(), track) {
            set("Player", "upcoming", list);
        }
        if let Some(list) = self.lyrics.update(main.get_lyric_lines(), lyric) {
            set("Player", "lyrics", list);
        }
        // The window's own: its menu bar.
        if let Some(list) = self.plugin_menu.update(main.get_plugin_menu(), Value::String) {
            if let Err(e) = skin.set_property("plugin-menu", list) {
                tracing::warn!("skin: plugin-menu: {e}");
            }
        }
    }
}

/// A menu item: its id in `host_source`, and what it does.
type MenuItem = (&'static str, fn(&MainWindow));

/// The skin window's menu items (see `host_source`): each the classic
/// window's own.
const MENU: [MenuItem; 10] = [
    ("open-files", |m| m.invoke_open_files_clicked()),
    ("open-folder", |m| m.invoke_open_folder_clicked()),
    ("playlists", |m| m.invoke_playlist_manager_clicked()),
    ("preferences", |m| m.invoke_settings_clicked()),
    ("exit", |m| m.invoke_exit_clicked()),
    ("equalizer", |m| m.invoke_eq_settings_clicked()),
    ("statistics", |m| m.invoke_statistics_clicked()),
    ("plugins", |m| m.invoke_plugins_clicked()),
    ("docs", |m| m.invoke_docs_clicked()),
    ("about", |m| m.invoke_about_clicked()),
];

/// The first argument of a callback, as a number (0 if it isn't one).
fn number(args: &[Value]) -> f64 {
    match args.first() {
        Some(Value::Number(n)) => *n,
        _ => 0.0,
    }
}

/// The skin's callbacks: the classic window's own, so they do exactly what
/// its buttons do. `classic` goes back to it.
fn wire_callbacks(skin: &ComponentInstance, main: slint::Weak<MainWindow>, classic: Rc<dyn Fn()>) {
    type Action = fn(&MainWindow, f64);
    let actions: [(&str, Action); 18] = [
        ("play-pause", |m, _| m.invoke_play_pause_clicked()),
        ("stop", |m, _| m.invoke_stop_clicked()),
        ("next", |m, _| m.invoke_next_clicked()),
        ("previous", |m, _| m.invoke_previous_clicked()),
        ("seek", |m, at| m.invoke_seek_requested(at.clamp(0.0, m.get_duration_seconds().into()) as f32)),
        ("set-volume", |m, v| m.invoke_volume_changed(v.clamp(0.0, 1.0) as f32)),
        ("toggle-mute", |m, _| m.invoke_volume_mute_clicked()),
        ("toggle-shuffle", |m, _| m.invoke_shuffle_clicked()),
        ("cycle-repeat", |m, _| m.invoke_loop_clicked()),
        ("play-row", |m, i| m.invoke_row_clicked(i as i32)),
        ("add-to-queue", |m, i| m.invoke_row_enqueue_clicked(i as i32)),
        ("play-next", |m, i| m.invoke_row_play_next_clicked(i as i32)),
        ("choose-playlist", |m, i| m.invoke_playlist_chosen(i as i32)),
        ("play-queued", |m, i| m.invoke_queue_play_queued(i as i32)),
        ("play-upcoming", |m, i| m.invoke_queue_play_upcoming(i as i32)),
        ("remove-queued", |m, i| m.invoke_queue_remove(i as i32)),
        ("open-files", |m, _| m.invoke_open_files_clicked()),
        ("open-preferences", |m, _| m.invoke_settings_clicked()),
    ];
    for (name, action) in actions {
        let main = main.clone();
        let wired = skin.set_global_callback("Player", name, move |args| {
            // A number out of range (a skin's mistake) goes no further than
            // the classic window's own checks; one that isn't a number at
            // all (0/0, 1/0) no further than here.
            let value = number(args);
            if !value.is_finite() {
                tracing::warn!("skin: Player.{name}({value}): not a number it can use");
                return Value::Void;
            }
            if let Some(main) = main.upgrade() {
                action(&main, value);
            }
            Value::Void
        });
        if let Err(e) = wired {
            tracing::warn!("skin: Player.{name}: {e}");
        }
    }
    let wired = skin.set_global_callback("Player", "classic", move |_| {
        // After this callback: the skin's window goes away in it.
        let classic = classic.clone();
        Timer::single_shot(Duration::ZERO, move || classic());
        Value::Void
    });
    if let Err(e) = wired {
        tracing::warn!("skin: Player.classic: {e}");
    }
}

/// Puts `window` where `of` is, at its size, maximized if it is.
fn take_place(window: &slint::Window, of: &slint::Window) {
    window.set_position(of.position());
    window.set_size(of.size());
    window.set_maximized(of.is_maximized());
}

/// How deep in a skin's folder its files are looked for changes.
const WATCH_DEPTH: usize = 4;

/// The newest change to any file in `dir` (a skin's folder), to watch it:
/// not following links (one to a folder above would never end), and
/// passing over what can't be read (a file going as it's looked at).
fn last_change(dir: &Path) -> Option<SystemTime> {
    fn newest(dir: &Path, depth: usize) -> Option<SystemTime> {
        let mut newest_seen = None;
        for entry in std::fs::read_dir(dir).ok()?.flatten() {
            let Ok(kind) = entry.file_type() else { continue };
            let changed = if kind.is_dir() {
                if depth == 0 {
                    continue;
                }
                newest(&entry.path(), depth - 1)
            } else {
                entry.metadata().ok().and_then(|m| m.modified().ok())
            };
            newest_seen = newest_seen.max(changed);
        }
        newest_seen
    }
    newest(dir, WATCH_DEPTH)
}

/// A skin showing.
struct Showing {
    file: SkinFile,
    window: ComponentInstance,
    /// Brings it up to date ([`Bridge`]): runs as long as it's kept.
    sync: Timer,
    /// Looks for changes to its files: as long as it's kept.
    _watch: Timer,
}

/// The skins there are, the one chosen, and the window showing it (see the
/// module's comment).
pub struct Skins {
    main: slint::Weak<MainWindow>,
    settings: Rc<RefCell<Settings>>,
    store: Rc<Store>,
    /// Where the skin API is written (see [`write_api`]).
    api_dir: PathBuf,
    available: RefCell<Vec<SkinFile>>,
    showing: RefCell<Option<Showing>>,
    /// The watch on a chosen skin that didn't compile, while the classic
    /// window shows: fixed, it's shown.
    waiting: RefCell<Option<Timer>>,
    /// Why the chosen skin isn't showing, if it isn't ("" when all's well).
    error: RefCell<String>,
    /// Whether the skin's window can be seen (see [`Self::set_in_sight`]).
    in_sight: std::cell::Cell<bool>,
    /// Whether the app's first window is up ([`Self::show_at_start`]):
    /// before that, the skins there are are only noted.
    started: std::cell::Cell<bool>,
    /// Called with a message when a skin can't be shown ("Shelf: …").
    on_error: RefCell<Option<ErrorReport>>,
    /// Called when the skins there are, or the one showing, change.
    on_change: RefCell<Vec<Rc<dyn Fn()>>>,
    /// Called with each skin window made, before it's shown.
    on_window: RefCell<Vec<WindowListener>>,
}

/// See [`Skins::on_window`].
type WindowListener = Rc<dyn Fn(&ComponentInstance)>;

impl Skins {
    pub fn new(main: &MainWindow, settings: Rc<RefCell<Settings>>, store: Rc<Store>, api_dir: PathBuf) -> Rc<Self> {
        Rc::new(Self {
            main: main.as_weak(),
            settings,
            store,
            api_dir,
            available: RefCell::default(),
            showing: RefCell::default(),
            waiting: RefCell::default(),
            error: RefCell::default(),
            in_sight: std::cell::Cell::new(true),
            started: std::cell::Cell::new(false),
            on_error: RefCell::default(),
            on_change: RefCell::default(),
            on_window: RefCell::default(),
        })
    }

    /// Where a skin that can't be shown says why.
    pub fn on_error(&self, report: impl Fn(String) + 'static) {
        *self.on_error.borrow_mut() = Some(Box::new(report));
    }

    pub fn on_change(&self, listener: impl Fn() + 'static) {
        self.on_change.borrow_mut().push(Rc::new(listener));
    }

    /// Called with each skin window made, before it's shown: to watch it
    /// as the classic window is watched.
    pub fn on_window(&self, listener: impl Fn(&ComponentInstance) + 'static) {
        self.on_window.borrow_mut().push(Rc::new(listener));
    }

    fn changed(&self) {
        self.show_skin_menu();
        let listeners: Vec<_> = self.on_change.borrow().clone();
        for listener in listeners {
            listener();
        }
    }

    fn report(&self, message: String) {
        tracing::warn!("skin: {message}");
        *self.error.borrow_mut() = message.clone();
        self.changed();
        if let Some(report) = self.on_error.borrow().as_ref() {
            report(message);
        }
    }

    /// Why the chosen skin isn't showing ("" if it is, or none is chosen).
    pub fn error(&self) -> String {
        self.error.borrow().clone()
    }

    /// The skins the running plugins bring.
    pub fn available(&self) -> Vec<SkinFile> {
        self.available.borrow().clone()
    }

    /// The chosen skin's id ("" for the classic window).
    pub fn chosen(&self) -> String {
        self.settings.borrow().skin.clone()
    }

    /// The skin showing, if one is.
    pub fn showing(&self) -> Option<SkinFile> {
        self.showing.borrow().as_ref().map(|s| s.file.clone())
    }

    /// Whether the skin's window can be seen, as the app's poll finds out:
    /// while it can't (minimized, covered, the screen off), it's brought up
    /// to date only now and then, not 30 times a second.
    pub fn set_in_sight(&self, in_sight: bool) {
        if self.in_sight.replace(in_sight) == in_sight {
            return;
        }
        if let Some(showing) = self.showing.borrow().as_ref() {
            showing.sync.set_interval(if in_sight { SYNC_EVERY } else { SYNC_UNSEEN_EVERY });
        }
    }

    /// The skin's window, when one is showing (for screenshots).
    pub fn window(&self) -> Option<slint::Weak<ComponentInstance>> {
        self.showing.borrow().as_ref().map(|s| s.window.as_weak())
    }

    /// The skins there are now, after the plugins have loaded (or any of
    /// the plugins' extensions changed). Only a change to the chosen skin
    /// matters: it's shown when it comes (as at start, once its plugin is
    /// loaded) or moves to another file, and goes when its plugin does. A
    /// chosen skin that doesn't compile is left to its watcher.
    pub fn set_available(self: &Rc<Self>, skins: Vec<SkinFile>) {
        let chosen = self.chosen();
        let find = |list: &[SkinFile]| list.iter().find(|s| !chosen.is_empty() && s.id() == chosen).cloned();
        let before = find(&self.available.borrow());
        let now = find(&skins);
        let same = *self.available.borrow() == skins;
        *self.available.borrow_mut() = skins;
        if !self.started.get() {
            return;
        }
        match (now, self.showing()) {
            (None, Some(_)) => {
                self.show_classic();
                if !chosen.is_empty() {
                    self.report(format!("{chosen}: its plugin isn't running, so the classic window is back"));
                }
            }
            (Some(file), None) if before.as_ref() != Some(&file) => self.show(file),
            (Some(file), Some(shown)) if shown != file => self.show(file),
            // Gone while it didn't compile: no longer watched, so a fix to
            // it can't bring up a skin whose plugin isn't running.
            (None, None) => {
                self.waiting.borrow_mut().take();
            }
            _ => {}
        }
        if !same {
            self.changed();
        }
    }

    /// Chooses a skin by id ("" for the classic window), remembered.
    pub fn choose(self: &Rc<Self>, id: &str) {
        {
            let mut settings = self.settings.borrow_mut();
            settings.skin = id.to_string();
            settings.save(&self.store);
        }
        self.error.borrow_mut().clear();
        if id.is_empty() {
            self.show_classic();
        } else if let Some(file) = self.available().into_iter().find(|s| s.id() == id) {
            self.show(file);
        } else {
            self.report(format!("{id}: no such skin"));
        }
        self.changed();
    }

    /// Back to the classic window, and remembered: the way out of any skin.
    pub fn back_to_classic(self: &Rc<Self>) {
        self.choose("");
    }

    /// Compiles `file` and shows it in the classic window's place (or the
    /// skin showing's). If it doesn't compile, says why: a new version of
    /// the skin showing leaves it showing; any other skin is chosen all the
    /// same, and watched from the classic window, so fixing it brings it.
    fn show(self: &Rc<Self>, file: SkinFile) {
        let Some(main) = self.main.upgrade() else { return };
        // Only a skin a running plugin brings.
        if !self.available.borrow().contains(&file) {
            return;
        }
        let window = match self.instantiate(&file) {
            Ok(window) => window,
            Err(e) => {
                let showing = self.showing();
                if showing.as_ref() == Some(&file) {
                    // Said over the skin, where its maker is looking: the
                    // classic window's status bar is hidden.
                    if let Some(showing) = self.showing.borrow().as_ref() {
                        let said = format!("{}'s newest version didn't compile, so the last one that did is showing.\n{e}", file.title());
                        let _ = showing.window.set_property("error", Value::String(said.into()));
                    }
                } else {
                    if showing.is_some() {
                        self.show_classic();
                    }
                    self.watch_broken(file.clone());
                }
                self.report(format!("{}: {e}", file.title()));
                return;
            }
        };
        // Where the window that's showing is: there, at its size. Not the
        // classic window before it's first shown (at start-up), which is
        // nowhere yet: the saved placement puts the skin, or the system.
        match self.showing.borrow().as_ref() {
            Some(old) => take_place(window.window(), old.window.window()),
            None if main.window().is_visible() => take_place(window.window(), main.window()),
            None => {}
        }
        // Shown before the other goes: the app ends with its last window.
        if let Err(e) = window.show() {
            self.report(format!("{}: couldn't open its window: {e}", file.title()));
            return;
        }
        let _ = main.hide();
        if let Some(old) = self.showing.borrow_mut().take() {
            let _ = old.window.hide();
        }
        let sync = Timer::default();
        {
            let (main, skin) = (self.main.clone(), window.as_weak());
            let mut bridge = Bridge::new();
            if let (Some(main), Some(skin)) = (main.upgrade(), skin.upgrade()) {
                bridge.sync(&main, &skin);
            }
            sync.start(TimerMode::Repeated, SYNC_EVERY, move || {
                if let (Some(main), Some(skin)) = (main.upgrade(), skin.upgrade()) {
                    bridge.sync(&main, &skin);
                }
            });
        }
        self.in_sight.set(true);
        let watch = self.watcher(&file);
        self.waiting.borrow_mut().take();
        self.error.borrow_mut().clear();
        *self.showing.borrow_mut() = Some(Showing { file, window, sync, _watch: watch });
        self.changed();
    }

    /// `file` compiled into a window, wired to the classic one.
    fn instantiate(self: &Rc<Self>, file: &SkinFile) -> Result<ComponentInstance, String> {
        let api = write_api(&self.api_dir).map_err(|e| format!("couldn't write the skin API: {e}"))?;
        let definition = compile(&file.path, &api)?;
        let window = definition.create().map_err(|e| format!("couldn't make its window: {e}"))?;
        let listeners: Vec<_> = self.on_window.borrow().clone();
        for listener in listeners {
            listener(&window);
        }
        if let Some(main) = self.main.upgrade() {
            let _ = window.set_property("app-icon", Value::Image(main.global::<Theme>().get_logo()));
        }
        let back: Rc<dyn Fn()> = {
            let skins = Rc::downgrade(self);
            Rc::new(move || {
                if let Some(skins) = skins.upgrade() {
                    skins.back_to_classic();
                }
            })
        };
        wire_callbacks(&window, self.main.clone(), back);
        self.wire_menu(&window);
        // Closing it closes the app, as closing the classic window does.
        window.window().on_close_requested(|| {
            let _ = slint::quit_event_loop();
            slint::CloseRequestResponse::HideWindow
        });
        Ok(window)
    }

    /// The skin window's menu bar (see `host_source`).
    fn wire_menu(self: &Rc<Self>, window: &ComponentInstance) {
        let main = self.main.clone();
        let wired = window.set_callback("menu", move |args| {
            let chosen = match args.first() {
                Some(Value::String(id)) => id.to_string(),
                _ => String::new(),
            };
            match (MENU.iter().find(|(id, _)| *id == chosen), main.upgrade()) {
                (Some((_, action)), Some(main)) => action(&main),
                (None, _) => tracing::warn!("skin: no menu item {chosen:?}"),
                (_, None) => {}
            }
            Value::Void
        });
        let main = self.main.clone();
        let wired = wired.and(window.set_callback("plugin-menu-chosen", move |args| {
            if let Some(main) = main.upgrade() {
                main.invoke_plugin_menu_chosen(number(args) as i32);
            }
            Value::Void
        }));
        let skins = Rc::downgrade(self);
        let wired = wired.and(window.set_callback("skin-chosen", move |args| {
            let index = number(args) as usize;
            if let Some(skins) = skins.upgrade() {
                let id = index.checked_sub(1).and_then(|i| skins.available().get(i).map(SkinFile::id)).unwrap_or_default();
                // After the menu's closed: the window it's in may go.
                Timer::single_shot(Duration::ZERO, move || skins.choose(&id));
            }
            Value::Void
        }));
        if let Err(e) = wired {
            tracing::warn!("skin: its menu: {e}");
        }
    }

    /// The skins in the showing skin's View > Skin menu, and which it is.
    fn show_skin_menu(&self) {
        let Some(showing) = self.showing.borrow().as_ref().map(|s| (s.window.clone_strong(), s.file.id())) else { return };
        let (window, id) = showing;
        let available = self.available();
        let titles: Vec<Value> =
            std::iter::once("Classic".to_string()).chain(available.iter().map(SkinFile::title)).map(|t| Value::String(t.into())).collect();
        let index = available.iter().position(|s| s.id() == id).map_or(0, |i| i + 1);
        let _ = window.set_property("skins", Value::Model(ModelRc::new(slint::VecModel::from(titles))));
        let _ = window.set_property("skin-index", Value::Number(index as f64));
    }

    /// Watches `file`'s folder, to compile it again when it changes.
    fn watcher(self: &Rc<Self>, file: &SkinFile) -> Timer {
        let timer = Timer::default();
        let dir = file.path.parent().map(Path::to_path_buf).unwrap_or_default();
        let mut seen = last_change(&dir);
        let skins = Rc::downgrade(self);
        let file = file.clone();
        timer.start(TimerMode::Repeated, WATCH_EVERY, move || {
            let now = last_change(&dir);
            if now == seen {
                return;
            }
            seen = now;
            if let Some(skins) = skins.upgrade() {
                tracing::info!("skin {}: changed, compiling it again", file.title());
                skins.show(file.clone());
            }
        });
        timer
    }

    /// A chosen skin that didn't compile: watched until it does (a skin
    /// maker fixing it), while the classic window shows.
    fn watch_broken(self: &Rc<Self>, file: SkinFile) {
        let watch = self.watcher(&file);
        *self.waiting.borrow_mut() = Some(watch);
    }

    /// The classic window, in the skin's place.
    fn show_classic(&self) {
        self.waiting.borrow_mut().take();
        let Some(main) = self.main.upgrade() else { return };
        let Some(old) = self.showing.borrow_mut().take() else {
            let _ = main.show();
            return;
        };
        take_place(main.window(), old.window.window());
        let _ = main.show();
        let _ = old.window.hide();
    }

    /// Shows the window the app starts with: the chosen skin's, if it's
    /// there and compiles, else the classic one.
    pub fn show_at_start(self: &Rc<Self>) {
        self.started.set(true);
        let chosen = self.chosen();
        if let Some(file) = self.available().into_iter().find(|s| !chosen.is_empty() && s.id() == chosen) {
            self.show(file);
        }
        if self.showing.borrow().is_none() {
            if let Some(main) = self.main.upgrade() {
                let _ = main.show();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn api() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("openbar5000-skin-api-c-{}", std::process::id()));
        write_api(&dir).unwrap()
    }

    fn example() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../plugins/examples/shelf-skin/shelf.slint")
    }

    #[test]
    fn the_example_skin_compiles() {
        let definition = compile(&example(), &api()).unwrap_or_else(|e| panic!("{e}"));
        assert!(definition.globals().any(|g| g == "Player"));
    }

    #[test]
    fn a_broken_skin_says_where() {
        let dir = std::env::temp_dir().join(format!("openbar5000-skin-broken-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let skin = dir.join("broken.slint");
        std::fs::write(&skin, "import { Player } from \"@openbar\";\nexport component Skin inherits Rectangle {\n    Text { text: Player.nonsense; }\n}\n").unwrap();
        let error = compile(&skin, &api()).err().unwrap();
        assert!(error.starts_with("broken.slint:3:"), "{error}");
        std::fs::write(&skin, "export component Other inherits Rectangle {}\n").unwrap();
        assert!(compile(&skin, &api()).err().unwrap().contains("doesn't export a component called Skin"));
        assert!(compile(&dir.join("none.slint"), &api()).err().unwrap().contains("isn't there"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_skins_folder_is_watched_without_following_links() {
        let dir = std::env::temp_dir().join(format!("openbar5000-skin-watch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("parts")).unwrap();
        std::fs::write(dir.join("skin.slint"), "").unwrap();
        std::os::unix::fs::symlink("..", dir.join("parts/up")).unwrap();
        std::os::unix::fs::symlink(&dir, dir.join("loop")).unwrap();
        let before = last_change(&dir);
        assert!(before.is_some());
        std::thread::sleep(Duration::from_millis(20));
        std::fs::write(dir.join("parts/card.slint"), "").unwrap();
        assert!(last_change(&dir) > before, "a change in a subfolder counts");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_api_is_written_once_and_kept_as_this_build_has_it() {
        let dir = std::env::temp_dir().join(format!("openbar5000-skin-api-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = write_api(&dir).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), API);
        std::fs::write(&path, "old").unwrap();
        write_api(&dir).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), API);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
