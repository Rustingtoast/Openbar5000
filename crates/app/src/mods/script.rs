//! A plugin's Lua script: its own Lua 5.4 state, sandboxed, with the
//! `openbar` API installed.
//!
//! # The sandbox
//!
//! A script gets Lua's `table`, `string`, `math` and `utf8` libraries and
//! the safe parts of the base library -- no `io`, `os`, `package`, `debug`
//! or `coroutine`, and no `dofile`, `loadfile`, `load` or `string.dump`, so
//! it can't read or write files, run programs, load native code or
//! precompiled chunks. What it may do to the player is what its manifest's
//! permissions allow (see [`Permissions`]).
//!
//! Every call into a script has a time limit ([`CALL_LIMIT`]; [`LOAD_LIMIT`]
//! to run it first) and the whole state a memory limit ([`MEMORY_LIMIT`]),
//! so a script stuck in a loop or swallowing memory gets an error instead of
//! freezing the player. After [`MAX_ERRORS`] errors it's switched off for
//! the session.
//!
//! # Talking to the player
//!
//! Scripts never call into the rest of the app directly. What they read
//! comes from [`Shared::state`], kept up to date by the app, and what they
//! ask for (play, seek, a message...) is queued as an [`Action`], which the
//! app carries out after the script has returned. So a script can't catch
//! the app in the middle of something.

use mlua::{Function, HookTriggers, Lua, LuaOptions, RegistryKey, StdLib, Table, Value, VmState};
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

/// How long one call into a script may run.
pub const CALL_LIMIT: Duration = Duration::from_millis(250);
/// How long a script may take to run first (its set-up).
pub const LOAD_LIMIT: Duration = Duration::from_secs(1);
/// How much memory a script's Lua state may use.
pub const MEMORY_LIMIT: usize = 32 * 1024 * 1024;
/// Errors before a script is switched off for the session.
pub const MAX_ERRORS: u32 = 10;
/// Menu items one script may add.
const MAX_MENU_ITEMS: usize = 20;
/// Timers one script may have waiting.
const MAX_TIMERS: usize = 64;
/// The most panels a script may add.
const MAX_PANELS: usize = 4;
/// The most parts a panel may show.
const MAX_PARTS: usize = 200;
/// The most characters a part's text keeps.
const MAX_PART_TEXT: usize = 1000;
/// The shortest repeating timer, in seconds.
const MIN_INTERVAL: f64 = 0.1;
/// Storage one script may keep, in bytes (keys and values).
const MAX_STORAGE: usize = 256 * 1024;

/// The events a script can listen for (`openbar.on`).
pub const EVENTS: [&str; 5] = ["start", "track", "state", "second", "quit"];

/// What a plugin may do, from its manifest's `permissions`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Permissions {
    /// Control playback: play, pause, skip, seek, volume.
    pub playback: bool,
    /// Read what's playing and the playlist.
    pub tracks: bool,
    /// Add items to the Plugins menu.
    pub menu: bool,
    /// Add panels to the window's layout.
    pub panels: bool,
    /// Change the playlist and the queue: play a song, queue it, remove it.
    pub playlist: bool,
}

impl Permissions {
    /// Every permission's name and what it allows, for the manifest and the
    /// plugin manager.
    pub const ALL: [(&'static str, &'static str); 5] = [
        ("playback", "control playback"),
        ("tracks", "see what's playing and the playlist"),
        ("menu", "add items to the Plugins menu"),
        ("panels", "add panels to the window"),
        ("playlist", "change the playlist and the queue"),
    ];

    /// From the manifest's list; an error for a name it doesn't know (a
    /// typo shouldn't leave a plugin quietly without what it needs).
    pub fn parse(names: &[String]) -> Result<Self, String> {
        let mut permissions = Self::default();
        for name in names {
            match name.as_str() {
                "playback" => permissions.playback = true,
                "tracks" => permissions.tracks = true,
                "menu" => permissions.menu = true,
                "panels" => permissions.panels = true,
                "playlist" => permissions.playlist = true,
                other => return Err(format!("unknown permission \u{201c}{other}\u{201d}")),
            }
        }
        Ok(permissions)
    }

    /// "control playback, see what's playing and the playlist" -- or "none".
    pub fn describe(self) -> String {
        let granted: Vec<&str> = Self::ALL
            .iter()
            .filter(|(name, _)| match *name {
                "playback" => self.playback,
                "tracks" => self.tracks,
                "menu" => self.menu,
                "playlist" => self.playlist,
                _ => self.panels,
            })
            .map(|(_, text)| *text)
            .collect();
        if granted.is_empty() { "none".to_string() } else { granted.join(", ") }
    }
}

/// A track, as scripts see it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TrackInfo {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub album_artist: String,
    pub genre: String,
    pub date: String,
    pub path: String,
    pub track_number: Option<u32>,
    /// Seconds.
    pub duration: f64,
}

/// What a script asks the player to do (see the module's comment).
#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    Play,
    Pause,
    Toggle,
    Stop,
    Next,
    Previous,
    /// To this many seconds into the track.
    Seek(f64),
    /// 0 to 1.
    Volume(f32),
    /// A short message shown over the player.
    Notify(String),
    /// Plays, queues or removes the playlist's song at `index` (from 0),
    /// which was `path` when the script asked: if the playlist has moved on
    /// by the time it's done, the song is found by its path, or left alone
    /// if it's gone (see `EngineCommand::ForSong`).
    Song {
        index: usize,
        path: PathBuf,
        action: engine::SongAction,
    },
    /// Empties the queue.
    ClearQueue,
}

/// What scripts can read, kept up to date by the app.
#[derive(Debug, Clone, PartialEq)]
pub struct PlayerState {
    pub track: Option<TrackInfo>,
    /// "playing", "paused" or "stopped".
    pub state: &'static str,
    /// Seconds into the track.
    pub position: f64,
    /// 0 to 1.
    pub volume: f32,
}

impl Default for PlayerState {
    fn default() -> Self {
        Self { track: None, state: "stopped", position: 0.0, volume: 1.0 }
    }
}

/// Gives the playlist's tracks (see [`Shared::playlist`]).
pub type PlaylistSource = Box<dyn Fn() -> Vec<TrackInfo>>;

/// Shared by the app and every script: the player's state, the playlist
/// (asked for when a script wants it), and the actions waiting.
#[derive(Default)]
pub struct Shared {
    pub state: RefCell<PlayerState>,
    /// The playlist's tracks, worked out when a script asks.
    pub playlist: RefCell<Option<PlaylistSource>>,
    /// (plugin id, action), oldest first.
    actions: RefCell<Vec<(String, Action)>>,
}

impl Shared {
    /// The actions waiting, leaving none.
    pub fn take_actions(&self) -> Vec<(String, Action)> {
        std::mem::take(&mut self.actions.borrow_mut())
    }

    fn playlist(&self) -> Vec<TrackInfo> {
        self.playlist.borrow().as_ref().map(|source| source()).unwrap_or_default()
    }
}

/// A menu item a script added.
#[derive(Debug, Clone, PartialEq)]
pub struct MenuItem {
    pub title: String,
}

/// What a panel part is (`type` in Lua).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PartKind {
    /// A bold line.
    Heading,
    /// A line of text, wrapped (`style`: normal, "big" or "muted").
    Text,
    /// A bar filled `value` (0 to 1) of the way.
    Progress,
    /// A button that calls its `on_click`.
    Button,
    /// A thin line between parts.
    Separator,
}

impl PartKind {
    const ALL: [(&'static str, PartKind); 5] = [
        ("heading", Self::Heading),
        ("text", Self::Text),
        ("progress", Self::Progress),
        ("button", Self::Button),
        ("separator", Self::Separator),
    ];

    /// Its name in Lua, and Slint.
    pub fn name(self) -> &'static str {
        Self::ALL.iter().find(|(_, kind)| *kind == self).map_or("text", |(name, _)| name)
    }
}

/// One part of a panel, as the app draws it.
#[derive(Debug, Clone, PartialEq)]
pub struct PanelPart {
    pub kind: PartKind,
    pub text: String,
    /// "", "big" or "muted" (text only).
    pub style: &'static str,
    /// How full a progress bar is, 0 to 1.
    pub value: f32,
    /// A button's function: its index among the panel's.
    pub action: Option<usize>,
}

/// A panel a script added, and what it shows.
#[derive(Debug, Clone, PartialEq)]
pub struct PanelContent {
    /// Its id, unique within the plugin.
    pub id: String,
    pub title: String,
    /// Up to three letters for a tab strip ("" to make them from the title).
    pub tab: String,
    pub parts: Vec<PanelPart>,
}

struct Timer {
    id: u32,
    /// When it's due, in the manager's seconds (see [`Script::run_timers`]).
    due: f64,
    /// Seconds between runs, if it repeats.
    every: Option<f64>,
    function: RegistryKey,
}

/// Where a script's storage is kept: a JSON file, or (for tests) nowhere.
pub type StoragePath = Option<PathBuf>;

/// The parts of a script its API functions share.
struct Inner {
    id: String,
    shared: Rc<Shared>,
    permissions: Permissions,
    handlers: RefCell<BTreeMap<&'static str, Vec<RegistryKey>>>,
    menu: RefCell<Vec<(MenuItem, RegistryKey)>>,
    /// Its panels, each with its buttons' functions.
    panels: RefCell<Vec<(PanelContent, Vec<RegistryKey>)>>,
    /// Counts changes to the panels, so the app redraws them only then.
    panels_changed: Cell<u64>,
    timers: RefCell<Vec<Timer>>,
    next_timer: Cell<u32>,
    /// The manager's clock, as of the last call (see `run_timers`).
    now: Cell<f64>,
    storage: RefCell<serde_json::Map<String, serde_json::Value>>,
    storage_path: StoragePath,
    /// Log lines (`openbar.log`, `print`), newest last, a few kept for the
    /// plugin manager.
    log: RefCell<Vec<String>>,
}

/// A running plugin script.
pub struct Script {
    lua: Lua,
    inner: Rc<Inner>,
    /// When the call running must stop by.
    deadline: Rc<Cell<Option<Instant>>>,
    errors: Cell<u32>,
    last_error: RefCell<Option<String>>,
}

impl Script {
    /// Runs `source` (named `chunk_name` in errors) as plugin `id`'s script.
    /// An error if it fails to run -- then there's no script.
    pub fn load(
        id: &str,
        chunk_name: &str,
        source: &str,
        permissions: Permissions,
        shared: Rc<Shared>,
        storage_path: StoragePath,
    ) -> Result<Self, String> {
        let lua = Lua::new_with(StdLib::TABLE | StdLib::STRING | StdLib::MATH | StdLib::UTF8, LuaOptions::default())
            .map_err(|e| e.to_string())?;
        lua.set_memory_limit(MEMORY_LIMIT).map_err(|e| e.to_string())?;
        let deadline: Rc<Cell<Option<Instant>>> = Rc::default();
        {
            let deadline = deadline.clone();
            lua.set_global_hook(HookTriggers::new().every_nth_instruction(1000), move |_, _| {
                match deadline.get() {
                    Some(by) if Instant::now() > by => Err(mlua::Error::runtime("took too long, and was stopped")),
                    _ => Ok(VmState::Continue),
                }
            })
            .map_err(|e| e.to_string())?;
        }
        let storage = storage_path
            .as_ref()
            .and_then(|path| std::fs::read_to_string(path).ok())
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default();
        let inner = Rc::new(Inner {
            id: id.to_string(),
            shared,
            permissions,
            handlers: RefCell::default(),
            menu: RefCell::default(),
            panels: RefCell::default(),
            panels_changed: Cell::new(0),
            timers: RefCell::default(),
            next_timer: Cell::new(1),
            now: Cell::new(0.0),
            storage: RefCell::new(storage),
            storage_path,
            log: RefCell::default(),
        });
        install_api(&lua, &inner).map_err(|e| e.to_string())?;
        let script = Self { lua, inner, deadline, errors: Cell::new(0), last_error: RefCell::default() };
        script.deadline.set(Some(Instant::now() + LOAD_LIMIT));
        let ran = script.lua.load(source).set_name(chunk_name).set_mode(mlua::ChunkMode::Text).exec();
        script.deadline.set(None);
        ran.map_err(|e| error_text(&e))?;
        Ok(script)
    }

    /// Whether it has been switched off for too many errors.
    pub fn is_stopped(&self) -> bool {
        self.errors.get() >= MAX_ERRORS
    }

    /// Its last error, if any.
    pub fn last_error(&self) -> Option<String> {
        self.last_error.borrow().clone()
    }

    /// Its last few log lines.
    pub fn log(&self) -> Vec<String> {
        self.inner.log.borrow().clone()
    }

    /// The menu items it added.
    pub fn menu(&self) -> Vec<MenuItem> {
        self.inner.menu.borrow().iter().map(|(item, _)| item.clone()).collect()
    }

    /// The panels it added, with what they show now.
    pub fn panels(&self) -> Vec<PanelContent> {
        self.inner.panels.borrow().iter().map(|(panel, _)| panel.clone()).collect()
    }

    /// Goes up each time its panels change (one is added, or set).
    pub fn panels_changed(&self) -> u64 {
        self.inner.panels_changed.get()
    }

    /// Runs button `action` of its panel `panel`.
    pub fn activate_panel(&self, panel: usize, action: usize) {
        let function = {
            let panels = self.inner.panels.borrow();
            panels
                .get(panel)
                .and_then(|(_, actions)| actions.get(action))
                .and_then(|key| self.lua.registry_value::<Function>(key).ok())
        };
        if let Some(function) = function {
            self.call(&function, ());
        }
    }

    /// Whether it listens for `event`.
    pub fn listens(&self, event: &str) -> bool {
        self.inner.handlers.borrow().get(event).is_some_and(|handlers| !handlers.is_empty())
    }

    /// Calls `function` with `args`, in time; an error counted against it.
    fn call(&self, function: &Function, args: impl mlua::IntoLuaMulti) {
        if self.is_stopped() {
            return;
        }
        let by = Instant::now() + CALL_LIMIT;
        self.deadline.set(Some(by));
        let result = function.call::<()>(args);
        self.deadline.set(None);
        if let Err(e) = result {
            let text = error_text(&e);
            tracing::warn!("plugin {}: {text}", self.inner.id);
            *self.last_error.borrow_mut() = Some(text);
            // Taking too long held the whole app up: once is enough, rather
            // than a stutter each time until the error limit.
            let timed_out = Instant::now() >= by;
            self.errors.set(if timed_out { MAX_ERRORS } else { self.errors.get() + 1 });
            if self.is_stopped() {
                tracing::warn!("plugin {}: switched off", self.inner.id);
            }
        }
    }

    /// Tells the script `event` happened: each of its handlers is called,
    /// in the order they were added, with the event's value.
    pub fn emit(&self, event: &str, value: EventValue) {
        let functions: Vec<Function> = {
            let handlers = self.inner.handlers.borrow();
            let Some(keys) = handlers.get(event) else { return };
            keys.iter().filter_map(|key| self.lua.registry_value(key).ok()).collect()
        };
        for function in functions {
            let value = match &value {
                EventValue::None => Value::Nil,
                EventValue::Text(text) => self.lua.create_string(text).map_or(Value::Nil, Value::String),
                EventValue::Number(n) => Value::Number(*n),
                EventValue::Track(track) => match track {
                    Some(track) if self.inner.permissions.tracks => track_table(&self.lua, track).map_or(Value::Nil, Value::Table),
                    _ => Value::Nil,
                },
            };
            self.call(&function, value);
        }
    }

    /// Runs its menu item `index`.
    pub fn activate_menu(&self, index: usize) {
        let function = {
            let menu = self.inner.menu.borrow();
            menu.get(index).and_then(|(_, key)| self.lua.registry_value::<Function>(key).ok())
        };
        if let Some(function) = function {
            self.call(&function, ());
        }
    }

    /// Runs the timers due at `now` (seconds on the manager's clock).
    pub fn run_timers(&self, now: f64) {
        self.inner.now.set(now);
        let due: Vec<(u32, Function)> = {
            let mut timers = self.inner.timers.borrow_mut();
            let mut due = Vec::new();
            timers.retain_mut(|timer| {
                if timer.due > now {
                    return true;
                }
                if let Ok(function) = self.lua.registry_value::<Function>(&timer.function) {
                    due.push((timer.id, function));
                }
                match timer.every {
                    // Next from now, not from when it was due: a late tick
                    // doesn't make it run several times to catch up.
                    Some(every) => {
                        timer.due = now + every;
                        true
                    }
                    None => false,
                }
            });
            due
        };
        for (_, function) in due {
            self.call(&function, ());
        }
    }

    /// Writes its storage, if it has a file.
    fn save_storage(inner: &Inner) {
        let Some(path) = &inner.storage_path else { return };
        let text = serde_json::to_string(&*inner.storage.borrow()).unwrap_or_default();
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Err(e) = std::fs::write(path, text) {
            tracing::warn!("plugin {}: couldn't save its storage: {e}", inner.id);
        }
    }
}

/// An event's value (see [`Script::emit`]).
#[derive(Debug, Clone)]
pub enum EventValue {
    None,
    Text(String),
    Number(f64),
    /// Given only to scripts with the `tracks` permission.
    Track(Option<TrackInfo>),
}

/// A Lua error as one line, without the Rust-side wrapping.
fn error_text(error: &mlua::Error) -> String {
    let text = match error {
        mlua::Error::CallbackError { cause, .. } => return error_text(cause),
        mlua::Error::RuntimeError(text) | mlua::Error::SyntaxError { message: text, .. } => text.clone(),
        mlua::Error::MemoryError(_) => "ran out of memory (the limit is 32 MB)".to_string(),
        other => other.to_string(),
    };
    // The first line: the rest is a traceback.
    text.lines().next().unwrap_or_default().to_string()
}

fn track_table(lua: &Lua, track: &TrackInfo) -> mlua::Result<Table> {
    let table = lua.create_table()?;
    table.set("title", track.title.as_str())?;
    table.set("artist", track.artist.as_str())?;
    table.set("album", track.album.as_str())?;
    table.set("album_artist", track.album_artist.as_str())?;
    table.set("genre", track.genre.as_str())?;
    table.set("date", track.date.as_str())?;
    table.set("path", track.path.as_str())?;
    table.set("track_number", track.track_number)?;
    table.set("duration", track.duration)?;
    Ok(table)
}

/// `openbar.panel.add`: checks the panel's names, and gives a handle with
/// `id` and `set(parts)`.
fn add_panel(lua: &Lua, inner: &Rc<Inner>, id: &str, title: &str, options: Option<Table>) -> mlua::Result<Table> {
    let id = id.trim();
    if id.is_empty() || id.len() > 40 || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
        return Err(mlua::Error::runtime("a panel's id: up to 40 letters, digits, - and _"));
    }
    let title = title.trim().chars().take(40).collect::<String>();
    if title.is_empty() {
        return Err(mlua::Error::runtime("a panel needs a title"));
    }
    let tab = match &options {
        Some(options) => options.get::<Option<String>>("tab")?.unwrap_or_default(),
        None => String::new(),
    };
    let index = {
        let mut panels = inner.panels.borrow_mut();
        if panels.iter().any(|(panel, _)| panel.id == id) {
            return Err(mlua::Error::runtime(format!("there's a panel \u{201c}{id}\u{201d} already")));
        }
        if panels.len() >= MAX_PANELS {
            return Err(mlua::Error::runtime(format!("at most {MAX_PANELS} panels")));
        }
        let tab = tab.trim().chars().take(3).collect::<String>().to_uppercase();
        panels.push((PanelContent { id: id.to_string(), title, tab, parts: Vec::new() }, Vec::new()));
        panels.len() - 1
    };
    inner.panels_changed.set(inner.panels_changed.get() + 1);

    let handle = lua.create_table()?;
    handle.set("id", id)?;
    let inner = inner.clone();
    handle.set(
        "set",
        lua.create_function(move |lua, parts: Table| {
            let (parts, actions) = panel_parts(lua, &parts)?;
            let mut panels = inner.panels.borrow_mut();
            let Some((panel, keys)) = panels.get_mut(index) else { return Ok(()) };
            // Unchanged, nothing to redraw: a script can set its panel on
            // every tick without costing a redraw each time.
            if panel.parts != parts {
                panel.parts = parts;
                inner.panels_changed.set(inner.panels_changed.get() + 1);
            }
            // The functions are new values each time, though: kept, the old
            // ones let go.
            for key in std::mem::replace(keys, actions) {
                lua.remove_registry_value(key)?;
            }
            Ok(())
        })?,
    )?;
    Ok(handle)
}

/// A panel's parts from Lua: a list of tables, each with a `type` (see
/// [`PartKind`]).
fn panel_parts(lua: &Lua, list: &Table) -> mlua::Result<(Vec<PanelPart>, Vec<RegistryKey>)> {
    let mut parts = Vec::new();
    let mut actions = Vec::new();
    for (n, part) in list.sequence_values::<Table>().enumerate() {
        let part = part.map_err(|_| mlua::Error::runtime(format!("part {}: a table, like {{ type = \"text\", text = \"Hi\" }}", n + 1)))?;
        if n >= MAX_PARTS {
            return Err(mlua::Error::runtime(format!("at most {MAX_PARTS} parts in a panel")));
        }
        let name: String = part.get::<Option<String>>("type")?.unwrap_or_default();
        let kind = PartKind::ALL
            .iter()
            .find(|(known, _)| *known == name)
            .map(|(_, kind)| *kind)
            .ok_or_else(|| mlua::Error::runtime(format!("part {}: no type \u{201c}{name}\u{201d} (heading, text, progress, button, separator)", n + 1)))?;
        let text = part.get::<Option<String>>("text")?.unwrap_or_default().chars().take(MAX_PART_TEXT).collect();
        let style = match part.get::<Option<String>>("style")?.as_deref() {
            None | Some("") => "",
            Some("big") => "big",
            Some("muted") => "muted",
            Some(other) => return Err(mlua::Error::runtime(format!("part {}: no style \u{201c}{other}\u{201d} (big, muted)", n + 1))),
        };
        let value = part.get::<Option<f64>>("value")?.unwrap_or(0.0);
        let action = match kind {
            PartKind::Button => {
                let function: Function = part
                    .get::<Option<Function>>("on_click")?
                    .ok_or_else(|| mlua::Error::runtime(format!("part {}: a button needs on_click", n + 1)))?;
                actions.push(lua.create_registry_value(function)?);
                Some(actions.len() - 1)
            }
            _ => None,
        };
        let value = if value.is_finite() { value.clamp(0.0, 1.0) as f32 } else { 0.0 };
        parts.push(PanelPart { kind, text, style, value, action });
    }
    Ok((parts, actions))
}

/// An error for an API function used without the permission it needs.
fn needs(granted: bool, permission: &str) -> mlua::Result<()> {
    if granted {
        Ok(())
    } else {
        Err(mlua::Error::runtime(format!(
            "this needs the \u{201c}{permission}\u{201d} permission: add it to permissions in plugin.toml"
        )))
    }
}

/// A value scripts may store: text, numbers, true/false.
fn storable(value: Value) -> mlua::Result<serde_json::Value> {
    Ok(match value {
        Value::Nil => serde_json::Value::Null,
        Value::Boolean(b) => serde_json::Value::Bool(b),
        Value::Integer(n) => serde_json::Value::from(n),
        Value::Number(n) => serde_json::Number::from_f64(n).map_or(serde_json::Value::Null, serde_json::Value::Number),
        Value::String(s) => serde_json::Value::String(s.to_str()?.to_string()),
        other => return Err(mlua::Error::runtime(format!("can only store text, numbers and true/false, not a {}", other.type_name()))),
    })
}

/// The most steps a pattern match may be estimated to take (see
/// [`match_cost`]): a few tenths of a second at worst.
const MATCH_BUDGET: f64 = 1e8;

/// A worst-case estimate of the steps Lua takes to match `pattern` in a text
/// of `len` bytes. Each repeat (`*`, `+`, `-`, or a `%b` balance) can try
/// every length, multiplying the work by the text's length; `?` doubles it;
/// and unless anchored with `^`, every starting position is tried. A match
/// is one call into Lua's C library, which the time limit can't interrupt,
/// so what could run too long is refused before it starts.
pub fn match_cost(len: usize, pattern: &[u8]) -> f64 {
    let n = len.max(1) as f64;
    let mut cost = if pattern.first() == Some(&b'^') { 1.0 } else { n };
    let mut i = 0;
    let mut in_set = false;
    while i < pattern.len() {
        match (pattern[i], in_set) {
            (b'%', _) => {
                if !in_set && pattern.get(i + 1) == Some(&b'b') {
                    cost *= n;
                    i += 2; // and its two characters, below
                }
                i += 1;
            }
            (b'[', false) => in_set = true,
            (b']', true) => in_set = false,
            (b'*' | b'+' | b'-', false) if i > 0 => cost *= n,
            (b'?', false) => cost *= 2.0,
            _ => {}
        }
        i += 1;
        if cost > f64::MAX / n {
            return f64::MAX;
        }
    }
    cost
}

/// Wraps `string.find`, `match`, `gmatch` and `gsub` (methods on strings
/// too: they're the same functions) so a pattern too costly for its text
/// is an error rather than a frozen player (see [`match_cost`]).
fn guard_patterns(lua: &Lua, string: &Table) -> mlua::Result<()> {
    for name in ["find", "match", "gmatch", "gsub"] {
        let original: Function = string.get(name)?;
        let guarded = lua.create_function(move |_, args: mlua::MultiValue| {
            let text = args.front().and_then(|v| v.as_string().map(|s| s.as_bytes().len()));
            let pattern = args.get(1).and_then(|v| v.as_string().map(|s| s.as_bytes().to_vec()));
            // `find`'s fourth argument: a plain search, no pattern.
            let plain = name == "find" && args.get(3).is_some_and(|v| v.as_boolean() == Some(true));
            if let (Some(len), Some(pattern), false) = (text, pattern, plain) {
                if match_cost(len, &pattern) > MATCH_BUDGET {
                    return Err(mlua::Error::runtime(format!(
                        "string.{name}: this pattern could take too long on {len} characters of text (and freeze the player); use a simpler pattern, ^ to anchor it, or a shorter text"
                    )));
                }
            }
            original.call::<mlua::MultiValue>(args)
        })?;
        string.set(name, guarded)?;
    }
    Ok(())
}

/// Sets up the `openbar` table (and `print`) for a script.
fn install_api(lua: &Lua, inner: &Rc<Inner>) -> mlua::Result<()> {
    let globals = lua.globals();
    // Out of the base library: what reads files or loads code.
    for name in ["dofile", "loadfile", "load", "require"] {
        globals.set(name, Value::Nil)?;
    }
    let string: Table = globals.get("string")?;
    string.set("dump", Value::Nil)?;
    guard_patterns(lua, &string)?;

    let api = lua.create_table()?;
    api.set("api_version", super::API_VERSION)?;
    let plugin = lua.create_table()?;
    plugin.set("id", inner.id.as_str())?;
    api.set("plugin", plugin)?;

    // openbar.log(...) and print(...): to the app's log and the manager.
    let log = {
        let inner = inner.clone();
        lua.create_function(move |_, values: mlua::Variadic<Value>| {
            let line: Vec<String> = values.iter().map(|v| v.to_string().unwrap_or_else(|_| v.type_name().to_string())).collect();
            let line = line.join(" ");
            tracing::info!("plugin {}: {line}", inner.id);
            let mut log = inner.log.borrow_mut();
            log.push(line);
            let excess = log.len().saturating_sub(20);
            log.drain(..excess);
            Ok(())
        })?
    };
    api.set("log", log.clone())?;
    globals.set("print", log)?;

    // openbar.on(event, function)
    {
        let inner = inner.clone();
        api.set(
            "on",
            lua.create_function(move |lua, (event, function): (String, Function)| {
                let Some(&event) = EVENTS.iter().find(|e| **e == event) else {
                    return Err(mlua::Error::runtime(format!(
                        "no event \u{201c}{event}\u{201d}: there are {}",
                        EVENTS.join(", ")
                    )));
                };
                let key = lua.create_registry_value(function)?;
                inner.handlers.borrow_mut().entry(event).or_default().push(key);
                Ok(())
            })?,
        )?;
    }

    // openbar.notify(text)
    {
        let inner = inner.clone();
        api.set(
            "notify",
            lua.create_function(move |_, text: String| {
                let text: String = text.chars().take(200).collect();
                inner.shared.actions.borrow_mut().push((inner.id.clone(), Action::Notify(text)));
                Ok(())
            })?,
        )?;
    }

    // openbar.state(), openbar.position(), openbar.volume()
    {
        let inner = inner.clone();
        api.set("state", lua.create_function(move |_, ()| Ok(inner.shared.state.borrow().state))?)?;
    }
    {
        let inner = inner.clone();
        api.set("position", lua.create_function(move |_, ()| Ok(inner.shared.state.borrow().position))?)?;
    }
    {
        let inner = inner.clone();
        api.set("volume", lua.create_function(move |_, ()| Ok(inner.shared.state.borrow().volume))?)?;
    }

    // openbar.track(): needs `tracks`.
    {
        let inner = inner.clone();
        api.set(
            "track",
            lua.create_function(move |lua, ()| {
                needs(inner.permissions.tracks, "tracks")?;
                let track = inner.shared.state.borrow().track.clone();
                track.map(|track| track_table(lua, &track)).transpose()
            })?,
        )?;
    }
    // openbar.playlist(): its songs (needs `tracks`). The same table has
    // what changes it -- openbar.playlist.play(n) and the like, `n` counted
    // from 1 as Lua lists are (needs `playlist`).
    {
        let playlist = lua.create_table()?;
        let meta = lua.create_table()?;
        let read = inner.clone();
        meta.set(
            "__call",
            lua.create_function(move |lua, _: Table| {
                needs(read.permissions.tracks, "tracks")?;
                let tracks = read.shared.playlist();
                let list = lua.create_table_with_capacity(tracks.len(), 0)?;
                for track in &tracks {
                    list.push(track_table(lua, track)?)?;
                }
                Ok(list)
            })?,
        )?;
        playlist.set_metatable(Some(meta))?;
        let songs = [
            ("play", engine::SongAction::Play),
            ("enqueue", engine::SongAction::Enqueue),
            ("play_next", engine::SongAction::PlayNext),
            ("remove", engine::SongAction::Remove),
        ];
        for (name, action) in songs {
            let inner = inner.clone();
            playlist.set(
                name,
                lua.create_function(move |_, n: i64| {
                    needs(inner.permissions.playlist, "playlist")?;
                    let tracks = inner.shared.playlist();
                    let len = tracks.len();
                    let index = usize::try_from(n).ok().filter(|n| (1..=len).contains(n)).ok_or_else(|| {
                        mlua::Error::runtime(format!("there's no song {n}: the playlist has {len}, counted from 1"))
                    })? - 1;
                    let path = PathBuf::from(&tracks[index].path);
                    inner.shared.actions.borrow_mut().push((inner.id.clone(), Action::Song { index, path, action }));
                    Ok(())
                })?,
            )?;
        }
        let inner = inner.clone();
        playlist.set(
            "clear_queue",
            lua.create_function(move |_, ()| {
                needs(inner.permissions.playlist, "playlist")?;
                inner.shared.actions.borrow_mut().push((inner.id.clone(), Action::ClearQueue));
                Ok(())
            })?,
        )?;
        api.set("playlist", playlist)?;
    }

    // openbar.playback.*: needs `playback`.
    let playback = lua.create_table()?;
    for (name, action) in [
        ("play", Action::Play),
        ("pause", Action::Pause),
        ("toggle", Action::Toggle),
        ("stop", Action::Stop),
        ("next", Action::Next),
        ("previous", Action::Previous),
    ] {
        let inner = inner.clone();
        playback.set(
            name,
            lua.create_function(move |_, ()| {
                needs(inner.permissions.playback, "playback")?;
                inner.shared.actions.borrow_mut().push((inner.id.clone(), action.clone()));
                Ok(())
            })?,
        )?;
    }
    {
        let inner = inner.clone();
        playback.set(
            "seek",
            lua.create_function(move |_, seconds: f64| {
                needs(inner.permissions.playback, "playback")?;
                if !seconds.is_finite() {
                    return Err(mlua::Error::runtime("seek needs a number of seconds"));
                }
                inner.shared.actions.borrow_mut().push((inner.id.clone(), Action::Seek(seconds.max(0.0))));
                Ok(())
            })?,
        )?;
    }
    {
        let inner = inner.clone();
        playback.set(
            "set_volume",
            lua.create_function(move |_, volume: f64| {
                needs(inner.permissions.playback, "playback")?;
                if !volume.is_finite() {
                    return Err(mlua::Error::runtime("set_volume needs a number from 0 to 1"));
                }
                inner.shared.actions.borrow_mut().push((inner.id.clone(), Action::Volume(volume.clamp(0.0, 1.0) as f32)));
                Ok(())
            })?,
        )?;
    }
    api.set("playback", playback)?;

    // openbar.menu.add(title, function): needs `menu`.
    let menu = lua.create_table()?;
    {
        let inner = inner.clone();
        menu.set(
            "add",
            lua.create_function(move |lua, (title, function): (String, Function)| {
                needs(inner.permissions.menu, "menu")?;
                let title = title.trim().chars().take(60).collect::<String>();
                if title.is_empty() {
                    return Err(mlua::Error::runtime("a menu item needs a title"));
                }
                let mut items = inner.menu.borrow_mut();
                if items.len() >= MAX_MENU_ITEMS {
                    return Err(mlua::Error::runtime(format!("at most {MAX_MENU_ITEMS} menu items")));
                }
                items.push((MenuItem { title }, lua.create_registry_value(function)?));
                Ok(())
            })?,
        )?;
    }
    api.set("menu", menu)?;

    // openbar.panel.add(id, title, options): needs `panels`. Gives the
    // panel, whose set(parts) says what it shows.
    let panel_api = lua.create_table()?;
    {
        let inner = inner.clone();
        panel_api.set(
            "add",
            lua.create_function(move |lua, (id, title, options): (String, String, Option<Table>)| {
                needs(inner.permissions.panels, "panels")?;
                add_panel(lua, &inner, &id, &title, options)
            })?,
        )?;
    }
    api.set("panel", panel_api)?;

    // openbar.after(seconds, function), openbar.every(seconds, function),
    // openbar.cancel(id)
    for repeating in [false, true] {
        let inner = inner.clone();
        api.set(
            if repeating { "every" } else { "after" },
            lua.create_function(move |lua, (seconds, function): (f64, Function)| {
                if !seconds.is_finite() || seconds < 0.0 {
                    return Err(mlua::Error::runtime("a timer needs a number of seconds, 0 or more"));
                }
                let seconds = if repeating { seconds.max(MIN_INTERVAL) } else { seconds };
                let mut timers = inner.timers.borrow_mut();
                if timers.len() >= MAX_TIMERS {
                    return Err(mlua::Error::runtime(format!("at most {MAX_TIMERS} timers at once")));
                }
                let id = inner.next_timer.get();
                inner.next_timer.set(id.wrapping_add(1));
                timers.push(Timer {
                    id,
                    due: inner.now.get() + seconds,
                    every: repeating.then_some(seconds),
                    function: lua.create_registry_value(function)?,
                });
                Ok(id)
            })?,
        )?;
    }
    {
        let inner = inner.clone();
        api.set(
            "cancel",
            lua.create_function(move |_, id: u32| {
                inner.timers.borrow_mut().retain(|timer| timer.id != id);
                Ok(())
            })?,
        )?;
    }

    // openbar.storage.get(key), openbar.storage.set(key, value): kept
    // between runs, the plugin's own.
    let storage = lua.create_table()?;
    {
        let inner = inner.clone();
        storage.set(
            "get",
            lua.create_function(move |lua, key: String| {
                let value = inner.storage.borrow().get(&key).cloned();
                Ok(match value {
                    Some(serde_json::Value::Bool(b)) => Value::Boolean(b),
                    Some(serde_json::Value::Number(n)) => match n.as_i64() {
                        Some(i) => Value::Integer(i),
                        None => Value::Number(n.as_f64().unwrap_or_default()),
                    },
                    Some(serde_json::Value::String(s)) => Value::String(lua.create_string(&s)?),
                    _ => Value::Nil,
                })
            })?,
        )?;
    }
    {
        let inner = inner.clone();
        storage.set(
            "set",
            lua.create_function(move |_, (key, value): (String, Value)| {
                let value = storable(value)?;
                {
                    let mut stored = inner.storage.borrow_mut();
                    if value.is_null() {
                        stored.remove(&key);
                    } else {
                        stored.insert(key, value);
                    }
                    let size: usize = stored.iter().map(|(k, v)| k.len() + v.to_string().len()).sum();
                    if size > MAX_STORAGE {
                        return Err(mlua::Error::runtime("storage is full (256 KB)"));
                    }
                }
                Script::save_storage(&inner);
                Ok(())
            })?,
        )?;
    }
    api.set("storage", storage)?;

    globals.set("openbar", api)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all() -> Permissions {
        Permissions { playback: true, tracks: true, menu: true, panels: true, playlist: true }
    }

    fn load(source: &str, permissions: Permissions) -> (Script, Rc<Shared>) {
        let shared = Rc::new(Shared::default());
        let script = Script::load("test", "=test", source, permissions, shared.clone(), None).unwrap();
        (script, shared)
    }

    fn track(title: &str) -> TrackInfo {
        TrackInfo { title: title.into(), artist: "Ana".into(), duration: 200.0, ..TrackInfo::default() }
    }

    #[test]
    fn permissions_parse_and_reject_typos() {
        let parsed = Permissions::parse(&["playback".into(), "menu".into()]).unwrap();
        assert_eq!(parsed, Permissions { playback: true, tracks: false, menu: true, panels: false, playlist: false });
        assert!(Permissions::parse(&["playbak".into()]).unwrap_err().contains("playbak"));
        assert_eq!(Permissions::default().describe(), "none");
        assert_eq!(parsed.describe(), "control playback, add items to the Plugins menu");
    }

    #[test]
    fn the_sandbox_has_no_files_programs_or_code_loading() {
        for code in [
            "io.open('/etc/passwd')",
            "os.execute('true')",
            "require('x')",
            "dofile('x')",
            "loadfile('x')",
            "load('return 1')",
            "string.dump(print)",
            "package.loadlib('x', 'y')",
            "debug.getinfo(1)",
            "coroutine.create(print)",
        ] {
            let shared = Rc::new(Shared::default());
            let result = Script::load("t", "=t", code, Permissions::default(), shared, None);
            assert!(result.is_err(), "{code} should fail");
        }
        // What's there works.
        let (_, _) = load("local t = {3, 1, 2}; table.sort(t); assert(t[1] == 1); assert(string.upper('a') == 'A'); assert(math.floor(1.5) == 1)", Permissions::default());
    }

    #[test]
    fn a_costly_pattern_is_refused_not_frozen() {
        // Everyday patterns on everyday text work, as functions and methods.
        let (_, _) = load(
            r#"
            local artist, title = ("Ana - Morning"):match("^(.-) %- (.*)$")
            assert(artist == "Ana" and title == "Morning")
            assert(string.find("a.b", ".", 1, true) == 2)
            assert(select(2, string.gsub("one two", "%w+", "x")) == 2)
            local words = 0
            for _ in string.gmatch(string.rep("word ", 2000), "%a+") do words = words + 1 end
            assert(words == 2000)
            "#,
            Permissions::default(),
        );
        // One that would run for ages: an error, at once.
        let started = Instant::now();
        let shared = Rc::new(Shared::default());
        let err = Script::load("t", "=t", "string.rep('a', 100000):find('.-.-.-.-.-b')", Permissions::default(), shared.clone(), None).err().unwrap();
        assert!(err.contains("too long"), "{err}");
        let err = Script::load("t", "=t", "local s = string.rep('a', 100000); s:gsub('(a*)*b', '')", Permissions::default(), shared, None).err().unwrap();
        assert!(err.contains("too long"), "{err}");
        assert!(started.elapsed() < Duration::from_secs(1));
    }

    #[test]
    fn match_costs_grow_with_repeats_and_text() {
        assert_eq!(match_cost(100, b"^abc"), 1.0);
        assert_eq!(match_cost(100, b"abc"), 100.0);
        assert_eq!(match_cost(100, b"^a.*"), 100.0);
        assert_eq!(match_cost(100, b"a.-b.*"), 1e6);
        assert_eq!(match_cost(100, b"%-%*"), 100.0, "escaped: not repeats");
        assert_eq!(match_cost(100, b"[*+-]"), 100.0, "in a set: not repeats");
        assert_eq!(match_cost(100, b"%b()"), 1e4);
        assert_eq!(match_cost(100, b"-a"), 100.0, "a leading - is a character");
        assert!(match_cost(100_000, b".-.-.-.-.-b") > MATCH_BUDGET);
    }

    #[test]
    fn a_broken_script_fails_to_load_with_its_error() {
        let shared = Rc::new(Shared::default());
        let syntax = Script::load("t", "=t", "this is not lua", Permissions::default(), shared.clone(), None);
        assert!(syntax.is_err());
        let runtime = Script::load("t", "=t", "error('nope')", Permissions::default(), shared, None).err().unwrap();
        assert!(runtime.contains("nope"), "{runtime}");
    }

    #[test]
    fn an_endless_loop_is_stopped_not_frozen() {
        let started = Instant::now();
        let shared = Rc::new(Shared::default());
        let err = Script::load("t", "=t", "while true do end", Permissions::default(), shared, None).err().unwrap();
        assert!(err.contains("too long"), "{err}");
        assert!(started.elapsed() < LOAD_LIMIT + Duration::from_secs(1));
        // In a handler too, which then counts as an error.
        let (script, _) = load("openbar.on('start', function() while true do end end)", Permissions::default());
        let started = Instant::now();
        script.emit("start", EventValue::None);
        assert!(started.elapsed() < CALL_LIMIT + Duration::from_secs(1));
        assert!(script.last_error().unwrap().contains("too long"));
        // Switched off at once: it doesn't hold the app up again.
        assert!(script.is_stopped());
        let started = Instant::now();
        script.emit("start", EventValue::None);
        assert!(started.elapsed() < Duration::from_millis(50));
    }

    #[test]
    fn running_out_of_memory_is_an_error_not_a_crash() {
        let shared = Rc::new(Shared::default());
        let err = Script::load("t", "=t", "local t = {} for i = 1, 1e9 do t[i] = string.rep('x', 1000) .. i end", Permissions::default(), shared, None)
            .err()
            .unwrap();
        assert!(err.contains("memory"), "{err}");
    }

    #[test]
    fn events_reach_handlers_in_order_with_their_values() {
        let (script, shared) = load(
            r#"
            seen = {}
            openbar.on('state', function(s) table.insert(seen, 'a:' .. s) end)
            openbar.on('state', function(s) table.insert(seen, 'b:' .. s) end)
            openbar.on('track', function(t) table.insert(seen, t.title .. '/' .. t.artist .. '/' .. t.duration) end)
            openbar.on('second', function(p) table.insert(seen, 'at ' .. p) end)
            openbar.on('quit', function() openbar.notify(table.concat(seen, ',')) end)
            "#,
            all(),
        );
        assert!(script.listens("state") && !script.listens("start"));
        script.emit("state", EventValue::Text("playing".into()));
        script.emit("track", EventValue::Track(Some(track("Song"))));
        script.emit("second", EventValue::Number(3.0));
        script.emit("quit", EventValue::None);
        assert_eq!(
            shared.take_actions(),
            [("test".to_string(), Action::Notify("a:playing,b:playing,Song/Ana/200.0,at 3.0".into()))]
        );
        assert!(script.last_error().is_none());
    }

    #[test]
    fn unknown_events_are_an_error_at_once() {
        let shared = Rc::new(Shared::default());
        let err = Script::load("t", "=t", "openbar.on('trak', print)", Permissions::default(), shared, None).err().unwrap();
        assert!(err.contains("trak") && err.contains("track"), "{err}");
    }

    #[test]
    fn tracks_are_only_seen_with_the_permission() {
        let (script, shared) = load(
            "openbar.on('track', function(t) openbar.notify(tostring(t)) end)",
            Permissions::default(),
        );
        script.emit("track", EventValue::Track(Some(track("Secret"))));
        assert_eq!(shared.take_actions(), [("test".to_string(), Action::Notify("nil".into()))]);
        let (script, _) = load("openbar.on('start', function() openbar.track() end)", Permissions::default());
        script.emit("start", EventValue::None);
        assert!(script.last_error().unwrap().contains("tracks"));
    }

    #[test]
    fn playback_actions_queue_and_need_the_permission() {
        let (script, shared) = load(
            "openbar.on('start', function() openbar.playback.next(); openbar.playback.seek(-4); openbar.playback.set_volume(3) end)",
            all(),
        );
        script.emit("start", EventValue::None);
        let actions: Vec<Action> = shared.take_actions().into_iter().map(|(_, a)| a).collect();
        assert_eq!(actions, [Action::Next, Action::Seek(0.0), Action::Volume(1.0)]);
        // Without it: an error, and nothing queued.
        let (script, shared) = load("openbar.on('start', function() openbar.playback.play() end)", Permissions::default());
        script.emit("start", EventValue::None);
        assert!(shared.take_actions().is_empty());
        assert!(script.last_error().unwrap().contains("playback"));
        // Nonsense numbers are refused.
        let (script, shared) = load("openbar.on('start', function() openbar.playback.seek(0/0) end)", all());
        script.emit("start", EventValue::None);
        assert!(shared.take_actions().is_empty());
        assert!(script.last_error().is_some());
    }

    #[test]
    fn the_player_state_and_playlist_are_readable() {
        let shared = Rc::new(Shared::default());
        *shared.state.borrow_mut() = PlayerState { track: Some(track("Now")), state: "playing", position: 12.5, volume: 0.5 };
        *shared.playlist.borrow_mut() = Some(Box::new(|| vec![track("One"), track("Two")]));
        let script = Script::load(
            "t",
            "=t",
            "openbar.on('start', function() local p = openbar.playlist(); openbar.notify(openbar.state() .. ' ' .. openbar.position() .. ' ' .. openbar.volume() .. ' ' .. openbar.track().title .. ' ' .. #p .. ' ' .. p[2].title) end)",
            all(),
            shared.clone(),
            None,
        )
        .unwrap();
        script.emit("start", EventValue::None);
        assert_eq!(shared.take_actions()[0].1, Action::Notify("playing 12.5 0.5 Now 2 Two".into()));
    }

    #[test]
    fn the_playlist_is_changed_with_its_permission_counting_from_one() {
        let shared = Rc::new(Shared::default());
        let at = |title: &str| TrackInfo { path: format!("/music/{title}.flac"), ..track(title) };
        *shared.playlist.borrow_mut() = Some(Box::new(move || vec![at("One"), at("Two"), at("Three")]));
        let source = "openbar.on('start', function() \
            openbar.playlist.play(1); openbar.playlist.enqueue(3); openbar.playlist.play_next(2); \
            openbar.playlist.remove(3); openbar.playlist.clear_queue() end)";
        let script = Script::load("t", "=t", source, all(), shared.clone(), None).unwrap();
        script.emit("start", EventValue::None);
        let actions: Vec<Action> = shared.take_actions().into_iter().map(|(_, a)| a).collect();
        let song = |index: usize, title: &str, action| Action::Song { index, path: PathBuf::from(format!("/music/{title}.flac")), action };
        use engine::SongAction::*;
        assert_eq!(
            actions,
            [song(0, "One", Play), song(2, "Three", Enqueue), song(1, "Two", PlayNext), song(2, "Three", Remove), Action::ClearQueue]
        );

        // A song that isn't there: an error saying so, nothing done.
        for n in ["0", "4", "-1"] {
            let source = format!("openbar.on('start', function() openbar.playlist.play({n}) end)");
            let script = Script::load("t", "=t", &source, all(), shared.clone(), None).unwrap();
            script.emit("start", EventValue::None);
            assert!(shared.take_actions().is_empty());
            assert!(script.last_error().unwrap().contains("there's no song"), "{n}: {:?}", script.last_error());
        }

        // Without `playlist`: refused, though reading it (`tracks`) works.
        let reading = Permissions { tracks: true, ..Permissions::default() };
        let script = Script::load(
            "t",
            "=t",
            "openbar.on('start', function() openbar.notify(#openbar.playlist() .. ''); openbar.playlist.remove(1) end)",
            reading,
            shared.clone(),
            None,
        )
        .unwrap();
        script.emit("start", EventValue::None);
        assert_eq!(shared.take_actions().into_iter().map(|(_, a)| a).collect::<Vec<_>>(), [Action::Notify("3".into())]);
        assert!(script.last_error().unwrap().contains("\u{201c}playlist\u{201d}"), "{:?}", script.last_error());
    }

    #[test]
    fn menu_items_run_their_function() {
        let (script, shared) = load("openbar.menu.add('Say hi', function() openbar.notify('hi') end)", all());
        assert_eq!(script.menu(), [MenuItem { title: "Say hi".into() }]);
        script.activate_menu(0);
        script.activate_menu(5);
        assert_eq!(shared.take_actions(), [("test".to_string(), Action::Notify("hi".into()))]);
        // Without the permission, it can't add one.
        let shared = Rc::new(Shared::default());
        assert!(Script::load("t", "=t", "openbar.menu.add('x', print)", Permissions::default(), shared, None).is_err());
    }

    #[test]
    fn timers_run_when_due_repeat_and_cancel() {
        let (script, shared) = load(
            r#"
            n = 0
            openbar.after(1, function() openbar.notify('once') end)
            local id = openbar.every(0.5, function() n = n + 1; openbar.notify('tick ' .. n) end)
            openbar.after(2.2, function() openbar.cancel(id) end)
            "#,
            Permissions::default(),
        );
        let texts = |shared: &Shared| -> Vec<String> {
            shared.take_actions().into_iter().map(|(_, a)| if let Action::Notify(t) = a { t } else { String::new() }).collect()
        };
        script.run_timers(0.4);
        assert!(texts(&shared).is_empty());
        script.run_timers(0.5);
        assert_eq!(texts(&shared), ["tick 1"]);
        script.run_timers(1.0);
        assert_eq!(texts(&shared), ["once", "tick 2"]);
        // Long late: once, not to catch up.
        script.run_timers(2.0);
        assert_eq!(texts(&shared), ["tick 3"]);
        script.run_timers(2.3);
        script.run_timers(9.0);
        assert!(texts(&shared).is_empty());
    }

    #[test]
    fn storage_keeps_values_between_runs() {
        let dir = std::env::temp_dir().join(format!("openbar5000-storage-test-{}", std::process::id()));
        let path = dir.join("t.json");
        let _ = std::fs::remove_file(&path);
        let shared = Rc::new(Shared::default());
        Script::load(
            "t",
            "=t",
            "openbar.storage.set('count', 3); openbar.storage.set('name', 'x'); openbar.storage.set('on', true); openbar.storage.set('gone', 1); openbar.storage.set('gone', nil)",
            Permissions::default(),
            shared.clone(),
            Some(path.clone()),
        )
        .unwrap();
        let again = Script::load(
            "t",
            "=t",
            "local s = openbar.storage; openbar.notify(s.get('count') + 1 .. s.get('name') .. tostring(s.get('on')) .. tostring(s.get('gone')))",
            Permissions::default(),
            shared.clone(),
            Some(path.clone()),
        );
        assert!(again.is_ok());
        assert_eq!(shared.take_actions()[0].1, Action::Notify("4xtruenil".into()));
        // Tables can't be stored.
        assert!(Script::load("t", "=t", "openbar.storage.set('t', {})", Permissions::default(), shared, Some(path)).is_err());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn too_many_errors_switch_a_script_off() {
        let (script, shared) = load("openbar.on('second', function(p) openbar.notify('x'); error('bad') end)", Permissions::default());
        for second in 0..MAX_ERRORS + 5 {
            script.emit("second", EventValue::Number(f64::from(second)));
        }
        assert!(script.is_stopped());
        assert_eq!(shared.take_actions().len(), MAX_ERRORS as usize);
        assert!(script.last_error().unwrap().contains("bad"));
    }

    #[test]
    fn print_goes_to_the_plugin_log() {
        let (script, _) = load("print('hello', 42, nil, true)", Permissions::default());
        assert_eq!(script.log(), ["hello 42 nil true"]);
    }
}
