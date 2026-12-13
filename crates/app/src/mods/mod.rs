//! Plugins: what people add to the player without a new release.
//!
//! A plugin is a folder in one of the plugin folders (see
//! [`plugin_host::plugin_search_dirs`]) with a `plugin.toml` in it, which
//! says what the plugin is and what it brings:
//!
//! ```toml
//! id = "now-playing-toast"
//! name = "Now Playing Toast"
//! version = "1.0.0"
//! author = "Someone"
//! description = "Says what's playing when a song starts."
//! api = 1
//! permissions = ["tracks"]
//! script = "main.lua"          # a Lua script (see `script`)
//! themes = ["neon.css"]        # themes, like Preferences' CSS themes
//! library = "my_effect"        # a native library: an audio effect
//!
//! [[layouts]]                  # window layouts, in View > Layouts
//! name = "Big cover"
//! file = "big-cover.json"
//!
//! [[skins]]                    # whole new windows (see `crate::skins`)
//! name = "Shelf"
//! file = "shelf.slint"
//! ```
//!
//! Every part is optional, so a plugin can be just a theme pack, just a
//! script or just an effect. A bare native library dropped into a plugin
//! folder, as before there were manifests, is a plugin too.
//!
//! The [`Manager`] finds them, loads the switched-on ones in the user's
//! order, and is what the rest of the app goes through: events to scripts,
//! their menu items and timers, their effects for the playback chain and
//! their themes for the theme list. Plugin manager rows for Preferences come
//! from [`Manager::rows`]; a change there reloads the lot, so nothing needs
//! a restart.

pub mod app;
pub mod script;

use crate::layout::{Layout, PanelKind, PluginPanel};
use script::{EventValue, MenuItem, PanelContent, Permissions, Script, Shared};
use serde::Deserialize;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;

/// The folders plugins are looked for in (see `plugin_host`), or those
/// given to [`use_search_dirs`] (the demo's); in tests, just the test's
/// own `plugins` folder.
pub fn search_dirs() -> Vec<PathBuf> {
    #[cfg(test)]
    return vec![crate::settings::config_dir().join("plugins")];
    #[cfg(not(test))]
    SEARCH_DIRS.get().cloned().unwrap_or_else(plugin_host::plugin_search_dirs)
}

/// See [`use_search_dirs`].
static SEARCH_DIRS: std::sync::OnceLock<Vec<PathBuf>> = std::sync::OnceLock::new();

/// Makes `dirs` where plugins are looked for, for as long as the app runs:
/// set at start (the demo's, see `demo`).
pub fn use_search_dirs(dirs: Vec<PathBuf>) {
    if SEARCH_DIRS.set(dirs).is_err() {
        tracing::warn!("the plugin folders were already chosen");
    }
}

/// The plugin API's version: `api` in `plugin.toml`, `openbar.api_version`
/// in scripts. Raised when something a plugin relies on changes.
pub const API_VERSION: u32 = 1;

/// The manifest's file name.
pub const MANIFEST: &str = "plugin.toml";

/// What `plugin.toml` says.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Manifest {
    pub id: String,
    pub name: String,
    pub version: String,
    pub author: String,
    pub description: String,
    pub permissions: Permissions,
    pub script: Option<String>,
    pub themes: Vec<String>,
    pub library: Option<String>,
    pub layouts: Vec<LayoutFile>,
    pub skins: Vec<LayoutFile>,
    /// File types its library's decoder plays ("tone", no dot): see
    /// `engine::register_format`.
    pub formats: Vec<String>,
}

/// A layout (or skin: the same two keys) a plugin brings: its name in View > Layouts, and its file (a
/// layout as the app saves it: View > Layouts > Save Layout to File).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LayoutFile {
    pub name: String,
    pub file: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawManifest {
    id: String,
    name: String,
    #[serde(default)]
    version: String,
    #[serde(default)]
    author: String,
    #[serde(default)]
    description: String,
    api: u32,
    #[serde(default)]
    permissions: Vec<String>,
    script: Option<String>,
    #[serde(default)]
    themes: Vec<String>,
    library: Option<String>,
    #[serde(default)]
    layouts: Vec<LayoutFile>,
    #[serde(default)]
    skins: Vec<LayoutFile>,
    #[serde(default)]
    formats: Vec<String>,
}

/// A path inside the plugin's folder: relative, and not climbing out.
fn inside(file: &str) -> Result<(), String> {
    let path = Path::new(file);
    let ok = !file.trim().is_empty()
        && path.components().all(|c| matches!(c, std::path::Component::Normal(_) | std::path::Component::CurDir));
    if ok { Ok(()) } else { Err(format!("\u{201c}{file}\u{201d} must be a file in the plugin's folder")) }
}

/// Reads a `plugin.toml`; an error says what's wrong, for the plugin manager.
pub fn parse_manifest(text: &str) -> Result<Manifest, String> {
    let raw: RawManifest = toml::from_str(text).map_err(|e| e.message().to_string())?;
    let id = raw.id.trim().to_string();
    if id.is_empty() || !id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_') {
        return Err(format!("id \u{201c}{id}\u{201d}: use small letters, digits, - and _ only"));
    }
    if raw.name.trim().is_empty() {
        return Err("name is empty".into());
    }
    if raw.api != API_VERSION {
        return Err(format!("made for plugin API {}, this player has API {API_VERSION}", raw.api));
    }
    for file in raw.script.iter().chain(&raw.themes).chain(&raw.library).chain(raw.layouts.iter().chain(&raw.skins).map(|l| &l.file)) {
        inside(file)?;
    }
    if raw.layouts.iter().any(|layout| layout.name.trim().is_empty()) {
        return Err("a layout has no name".into());
    }
    if raw.skins.iter().any(|skin| skin.name.trim().is_empty()) {
        return Err("a skin has no name".into());
    }
    let formats: Vec<String> =
        raw.formats.iter().map(|f| f.trim().trim_start_matches('.').to_ascii_lowercase()).collect();
    if !formats.is_empty() && raw.library.is_none() {
        return Err("formats are played by a decoder: add the library that has it".into());
    }
    for format in &formats {
        if format.is_empty() || !format.chars().all(|c| c.is_ascii_alphanumeric()) {
            return Err(format!("format \u{201c}{format}\u{201d}: a file type is letters and digits, like \"tone\""));
        }
        // A CUE sheet isn't audio: it lists the songs of another file.
        if format == "cue" {
            return Err("format \u{201c}cue\u{201d}: CUE sheets are read by the player itself".into());
        }
    }
    // Chosen by name: two of the same name couldn't be told apart.
    for (what, names) in [("layouts", &raw.layouts), ("skins", &raw.skins)] {
        let mut seen = std::collections::HashSet::new();
        if let Some(twice) = names.iter().map(|file| file.name.trim()).find(|name| !seen.insert(*name)) {
            return Err(format!("two {what} are called \"{twice}\""));
        }
    }
    Ok(Manifest {
        id,
        name: raw.name.trim().to_string(),
        version: raw.version,
        author: raw.author,
        description: raw.description,
        permissions: Permissions::parse(&raw.permissions)?,
        script: raw.script,
        themes: raw.themes,
        library: raw.library,
        layouts: raw.layouts,
        skins: raw.skins,
        formats,
    })
}

/// A plugin found in a plugin folder: its manifest, or why it has none.
#[derive(Debug, Clone)]
pub struct Found {
    pub dir: PathBuf,
    /// Its id: the manifest's, else the folder's (or file's) name.
    pub id: String,
    pub manifest: Result<Manifest, String>,
}

/// A native library's file names on this system, for a manifest's
/// `library = "name"`: the name itself, then `libname.so` / `name.dll` /
/// `libname.dylib` as the system names them.
fn library_candidates(dir: &Path, name: &str) -> Vec<PathBuf> {
    let ext = std::env::consts::DLL_EXTENSION;
    let mut names = vec![name.to_string(), format!("{name}.{ext}")];
    if !std::env::consts::DLL_PREFIX.is_empty() {
        names.push(format!("{}{name}.{ext}", std::env::consts::DLL_PREFIX));
    }
    names.into_iter().map(|n| dir.join(n)).collect()
}

fn is_library(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()) == Some(std::env::consts::DLL_EXTENSION)
}

/// The plugins in `dirs`, each id once (an earlier folder wins), sorted by
/// id. A folder without a manifest, and an unreadable manifest, are listed
/// with their error, so the plugin manager can say why one isn't working.
pub fn discover(dirs: &[PathBuf]) -> Vec<Found> {
    let mut found: Vec<Found> = Vec::new();
    let mut seen = HashSet::new();
    for dir in dirs {
        let Ok(entries) = std::fs::read_dir(dir) else { continue };
        let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
        paths.sort();
        for path in paths {
            let file_name = path.file_name().and_then(|n| n.to_str()).unwrap_or_default().to_string();
            if file_name.starts_with('.') {
                continue;
            }
            let item = if path.is_dir() {
                let manifest_path = path.join(MANIFEST);
                let manifest = match std::fs::read_to_string(&manifest_path) {
                    Ok(text) => parse_manifest(&text),
                    Err(_) => Err(format!("no {MANIFEST} in the folder")),
                };
                let id = manifest.as_ref().map_or(file_name.clone(), |m| m.id.clone());
                Found { dir: path, id, manifest }
            } else if is_library(&path) {
                // A bare library: a plugin with just an effect.
                let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or_default();
                let id = stem.strip_prefix(std::env::consts::DLL_PREFIX).filter(|_| !std::env::consts::DLL_PREFIX.is_empty()).unwrap_or(stem).to_string();
                let manifest = Manifest {
                    id: id.clone(),
                    name: id.clone(),
                    library: Some(file_name.clone()),
                    ..Manifest::default()
                };
                Found { dir: dir.clone(), id, manifest: Ok(manifest) }
            } else {
                continue;
            };
            if seen.insert(item.id.clone()) {
                found.push(item);
            } else {
                tracing::warn!("plugin {} at {}: another plugin has this id, skipped", item.id, item.dir.display());
            }
        }
    }
    found.sort_by(|a, b| a.id.cmp(&b.id));
    found
}

/// `found` in the user's order: the ids in `order` first, as listed, then
/// the rest as they were.
pub fn in_order(mut found: Vec<Found>, order: &[String]) -> Vec<Found> {
    let rank = |id: &str| order.iter().position(|o| o == id).unwrap_or(usize::MAX);
    found.sort_by_key(|f| rank(&f.id));
    found
}

/// A comma list setting, as ids.
fn id_list(text: Option<String>) -> Vec<String> {
    text.unwrap_or_default().split(',').map(str::trim).filter(|s| !s.is_empty()).map(String::from).collect()
}

/// How a plugin is doing.
#[derive(Debug, Clone, PartialEq)]
pub enum Status {
    Running,
    Off,
    /// It didn't load, or its script was switched off for its errors.
    Failed(String),
}

/// A plugin, loaded or not.
pub struct Plugin {
    pub found: Found,
    pub enabled: bool,
    pub status: Status,
    pub script: Option<Script>,
    /// The library, for as long as the plugin is loaded (its effect, sent to
    /// the playback thread, keeps it loaded itself).
    native: Option<plugin_host::LoadedPlugin>,
    /// Its effect, until the app takes it for the playback chain.
    effect: Option<Box<dyn engine::Dsp>>,
    /// Its effect's name, kept for the plugin manager.
    effect_name: Option<String>,
    pub themes: Vec<PathBuf>,
    /// Its layouts, read and checked: (name, layout).
    pub layouts: Vec<(String, Layout)>,
    /// Its skins: (name, file). Compiled only when chosen.
    pub skins: Vec<(String, PathBuf)>,
}

impl Plugin {
    /// Whether it runs native code (see [`Manager::load`]).
    pub fn native(&self) -> bool {
        is_native(&self.found)
    }

    pub fn name(&self) -> &str {
        self.found.manifest.as_ref().map_or(&self.found.id, |m| &m.name)
    }

    /// Its status now: a script switched off for errors has failed.
    pub fn status(&self) -> Status {
        match (&self.status, &self.script) {
            (Status::Running, Some(script)) if script.is_stopped() => {
                Status::Failed(format!("Switched off: {}", script.last_error().unwrap_or_default()))
            }
            (status, _) => status.clone(),
        }
    }
}

/// A panel a plugin's script added (see [`Manager::panels`]).
#[derive(Debug, Clone, PartialEq)]
pub struct LoadedPanel {
    pub kind: PanelKind,
    pub plugin: usize,
    pub panel: usize,
    pub content: PanelContent,
}

/// A Plugins menu entry: the plugin, its item, and the item's title.
#[derive(Debug, Clone, PartialEq)]
pub struct MenuEntry {
    pub plugin: usize,
    pub item: usize,
    pub title: String,
}

/// A row in Preferences' plugin manager.
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub id: String,
    pub name: String,
    pub version: String,
    pub author: String,
    pub description: String,
    /// What it brings: "script, 2 themes, audio effect".
    pub provides: String,
    pub permissions: String,
    pub enabled: bool,
    /// "Running", "Off" or what went wrong.
    pub status: String,
    pub failed: bool,
    /// Runs native code, which nothing limits.
    pub native: bool,
    pub log: String,
}

/// See [`Manager::panels_changed`]: the load, and each plugin's script's
/// panel counter and whether it has stopped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PanelsVersion {
    load: u64,
    scripts: Vec<Option<(u64, bool)>>,
}

/// Finds, loads and runs the plugins (see the module's comment).
pub struct Manager {
    store: Rc<crate::store::Store>,
    dirs: Vec<PathBuf>,
    data_dir: Option<PathBuf>,
    shared: Rc<Shared>,
    pub plugins: Vec<Plugin>,
    /// How many times the plugins have been loaded (see `panels_changed`).
    loads: u64,
}

/// The setting keys: switched-off ids, the order, and the plugins with
/// native code the user switched on (those start off: see [`Manager::load`]).
const DISABLED_KEY: &str = "plugins_disabled";
const ORDER_KEY: &str = "plugins_order";
const NATIVE_ALLOWED_KEY: &str = "plugins_native_allowed";

/// Whether `found` runs native code: a library, outside the script sandbox.
fn is_native(found: &Found) -> bool {
    found.manifest.as_ref().is_ok_and(|m| m.library.is_some())
}

impl Manager {
    /// Plugins from `dirs`, storage in `data_dir` (none: kept in memory).
    /// Nothing is loaded until [`Manager::load`].
    pub fn new(store: Rc<crate::store::Store>, dirs: Vec<PathBuf>, data_dir: Option<PathBuf>) -> Self {
        Self { store, dirs, data_dir, shared: Rc::new(Shared::default()), plugins: Vec::new(), loads: 0 }
    }

    /// The player's state and the actions scripts ask for.
    pub fn shared(&self) -> &Rc<Shared> {
        &self.shared
    }

    /// The first plugin folder: where to put new ones.
    pub fn folder(&self) -> Option<&Path> {
        self.dirs.first().map(PathBuf::as_path)
    }

    /// (Re)loads every plugin: the old ones are told `quit` and unloaded,
    /// then each switched-on one is loaded, in order, and told `start`.
    ///
    /// Scripts and themes are on until switched off: a script runs in a
    /// sandbox. A plugin with native code runs with the user's own rights,
    /// so one is off until the user switches it on: a library dropped in a
    /// plugin folder by something else never runs by itself.
    pub fn load(&mut self) {
        self.unload();
        self.loads += 1;
        let disabled: HashSet<String> = id_list(self.store.get_setting(DISABLED_KEY)).into_iter().collect();
        let allowed: HashSet<String> = id_list(self.store.get_setting(NATIVE_ALLOWED_KEY)).into_iter().collect();
        let order = id_list(self.store.get_setting(ORDER_KEY));
        for found in in_order(discover(&self.dirs), &order) {
            let enabled = !disabled.contains(&found.id) && (!is_native(&found) || allowed.contains(&found.id));
            let plugin = self.load_one(found, enabled);
            if plugin.status == Status::Running {
                tracing::info!("plugin {} loaded", plugin.found.id);
            }
            self.plugins.push(plugin);
        }
        self.emit("start", EventValue::None);
    }

    fn load_one(&self, found: Found, enabled: bool) -> Plugin {
        let mut plugin = Plugin {
            found,
            enabled,
            status: Status::Off,
            script: None,
            native: None,
            effect: None,
            effect_name: None,
            themes: Vec::new(),
            layouts: Vec::new(),
            skins: Vec::new(),
        };
        let manifest = match &plugin.found.manifest {
            Ok(manifest) => manifest.clone(),
            Err(e) => {
                plugin.status = Status::Failed(e.clone());
                return plugin;
            }
        };
        if !enabled {
            return plugin;
        }
        let dir = plugin.found.dir.clone();
        match self.load_parts(&manifest, &dir, &mut plugin) {
            Ok(()) => plugin.status = Status::Running,
            Err(e) => {
                tracing::warn!("plugin {}: {e}", manifest.id);
                plugin.status = Status::Failed(e);
                // A part that failed after its formats were added: they go.
                engine::unregister_formats(&manifest.id);
                plugin.script = None;
                plugin.effect = None;
                plugin.native = None;
                plugin.themes.clear();
                plugin.layouts.clear();
                plugin.skins.clear();
            }
        }
        plugin
    }

    fn load_parts(&self, manifest: &Manifest, dir: &Path, plugin: &mut Plugin) -> Result<(), String> {
        for theme in &manifest.themes {
            let path = dir.join(theme);
            if !path.is_file() {
                return Err(format!("theme {theme} isn't there"));
            }
            plugin.themes.push(path);
        }
        for LayoutFile { name, file } in &manifest.layouts {
            let text = std::fs::read_to_string(dir.join(file)).map_err(|e| format!("couldn't read layout {file}: {e}"))?;
            let layout = Layout::from_file_json(&text).ok_or_else(|| format!("layout {file} isn't a layout this player can read"))?;
            plugin.layouts.push((name.trim().to_string(), layout));
        }
        for LayoutFile { name, file } in &manifest.skins {
            let path = dir.join(file);
            if !path.is_file() {
                return Err(format!("skin {file} isn't there"));
            }
            plugin.skins.push((name.trim().to_string(), path));
        }
        if let Some(name) = &manifest.library {
            let path = library_candidates(dir, name)
                .into_iter()
                .find(|p| p.is_file())
                .ok_or_else(|| format!("library {name} isn't there (for this system: {name}.{})", std::env::consts::DLL_EXTENSION))?;
            // SAFETY: loading native code runs it; that's what a native
            // plugin is, and the plugin manager says so.
            let mut loaded = unsafe { plugin_host::load_plugin(&path) }.map_err(|e| e.to_string())?;
            if let Some(effect) = loaded.dsp.take() {
                plugin.effect_name = Some(engine::Dsp::name(&effect).to_string());
                plugin.effect = Some(Box::new(effect));
            }
            if !manifest.formats.is_empty() {
                let Some(decoders) = loaded.decoders.clone() else {
                    return Err(format!("{name} has no decoder for its formats"));
                };
                engine::register_format(
                    &manifest.id,
                    &manifest.formats,
                    std::sync::Arc::new(move || decoders.make().map(|d| Box::new(d) as Box<dyn engine::Decoder>)),
                );
            }
            plugin.native = Some(loaded);
        }
        if let Some(file) = &manifest.script {
            let path = dir.join(file);
            let source = std::fs::read_to_string(&path).map_err(|e| format!("couldn't read {file}: {e}"))?;
            let storage = self.data_dir.as_ref().map(|d| d.join(format!("{}.json", manifest.id)));
            let chunk = format!("@{}/{file}", manifest.id);
            let script = Script::load(&manifest.id, &chunk, &source, manifest.permissions, self.shared.clone(), storage)?;
            plugin.script = Some(script);
        }
        Ok(())
    }

    /// Tells every script `quit`, and lets the plugins go.
    pub fn unload(&mut self) {
        self.emit("quit", EventValue::None);
        // Scripts first: nothing of theirs refers to the libraries. Songs
        // already open with a plugin's decoder keep it (and its library)
        // until they're done; new ones are opened without it.
        for plugin in &mut self.plugins {
            plugin.script = None;
            engine::unregister_formats(&plugin.found.id);
        }
        self.plugins.clear();
    }

    /// The scripts running, in order.
    fn scripts(&self) -> impl Iterator<Item = &Script> {
        self.plugins
            .iter()
            .filter(|p| p.status == Status::Running)
            .filter_map(|p| p.script.as_ref())
            .filter(|s| !s.is_stopped())
    }

    /// Tells every running script `event`.
    pub fn emit(&self, event: &str, value: EventValue) {
        for script in self.scripts() {
            script.emit(event, value.clone());
        }
    }

    /// Whether any script listens for `event` (to skip working one out).
    pub fn listens(&self, event: &str) -> bool {
        self.scripts().any(|s| s.listens(event))
    }

    /// Runs the timers due by `now` (seconds since the app started).
    pub fn tick(&self, now: f64) {
        for script in self.scripts() {
            script.run_timers(now);
        }
    }

    /// The Plugins menu: every running script's items.
    pub fn menu(&self) -> Vec<MenuEntry> {
        let mut entries = Vec::new();
        for (plugin_index, plugin) in self.plugins.iter().enumerate() {
            let Some(script) = plugin.script.as_ref().filter(|s| plugin.status == Status::Running && !s.is_stopped()) else { continue };
            for (item, MenuItem { title }) in script.menu().into_iter().enumerate() {
                entries.push(MenuEntry { plugin: plugin_index, item, title });
            }
        }
        entries
    }

    /// The running scripts' panels, in the plugins' order: each with its
    /// panel kind (for the layout), the plugin and panel it is, and what it
    /// shows. Naming each kind as its plugin does, for menus and tabs.
    pub fn panels(&self) -> Vec<LoadedPanel> {
        let mut panels = Vec::new();
        for (plugin_index, plugin) in self.plugins.iter().enumerate() {
            let Some(script) = plugin.script.as_ref().filter(|s| plugin.status == Status::Running && !s.is_stopped()) else { continue };
            for (panel_index, content) in script.panels().into_iter().enumerate() {
                let handle = PluginPanel::new(&plugin.found.id, &content.id);
                handle.describe(&content.title, &content.tab);
                panels.push(LoadedPanel { kind: PanelKind::Plugin(handle), plugin: plugin_index, panel: panel_index, content });
            }
        }
        panels
    }

    /// Where the panels are at: different whenever any script's panels
    /// change, a script stops (its panels go), or the plugins are loaded
    /// again. The app redraws the panels when it's no longer what it drew.
    pub fn panels_changed(&self) -> PanelsVersion {
        PanelsVersion {
            load: self.loads,
            scripts: self
                .plugins
                .iter()
                .map(|p| p.script.as_ref().map(|s| (s.panels_changed(), s.is_stopped())))
                .collect(),
        }
    }

    /// Runs button `action` of a loaded panel.
    pub fn activate_panel(&self, panel: &LoadedPanel, action: usize) {
        if let Some(script) = self.plugins.get(panel.plugin).filter(|p| p.status == Status::Running).and_then(|p| p.script.as_ref()) {
            script.activate_panel(panel.panel, action);
        }
    }

    /// The running plugins' skins, in the plugins' order.
    pub fn skins(&self) -> Vec<crate::skins::SkinFile> {
        self.plugins
            .iter()
            .filter(|p| p.status == Status::Running)
            .flat_map(|p| {
                p.skins.iter().map(move |(name, path)| crate::skins::SkinFile {
                    plugin_id: p.found.id.clone(),
                    plugin_name: p.name().to_string(),
                    name: name.clone(),
                    path: path.clone(),
                })
            })
            .collect()
    }

    /// The running plugins' layouts: (the plugin's name, the layout's name,
    /// the layout).
    pub fn layouts(&self) -> Vec<(String, String, Layout)> {
        self.plugins
            .iter()
            .filter(|p| p.status == Status::Running)
            .flat_map(|p| p.layouts.iter().map(move |(name, layout)| (p.name().to_string(), name.clone(), layout.clone())))
            .collect()
    }

    /// Runs a menu entry's function.
    pub fn activate(&self, entry: &MenuEntry) {
        if let Some(script) = self.plugins.get(entry.plugin).filter(|p| p.status == Status::Running).and_then(|p| p.script.as_ref()) {
            script.activate_menu(entry.item);
        }
    }

    /// The effects for the playback chain, in order (each once: they're
    /// taken).
    pub fn take_effects(&mut self) -> Vec<Box<dyn engine::Dsp>> {
        self.plugins.iter_mut().filter_map(|p| p.effect.take()).collect()
    }

    /// Each running plugin's theme files, with the plugin's id (part of
    /// each theme's id, so it stays chosen whatever the plugin is renamed).
    pub fn themes(&self) -> Vec<(String, PathBuf)> {
        self.plugins
            .iter()
            .filter(|p| p.status == Status::Running)
            .flat_map(|p| p.themes.iter().map(move |t| (p.found.id.clone(), t.clone())))
            .collect()
    }

    /// Switches a plugin on or off (saved; [`Manager::load`] to apply).
    /// Switched on, one with native code is allowed to run from then on.
    pub fn set_enabled(&self, id: &str, enabled: bool) {
        let mut disabled = id_list(self.store.get_setting(DISABLED_KEY));
        let mut allowed = id_list(self.store.get_setting(NATIVE_ALLOWED_KEY));
        disabled.retain(|d| d != id);
        allowed.retain(|a| a != id);
        if enabled {
            allowed.push(id.to_string());
        } else {
            disabled.push(id.to_string());
        }
        self.store.set_settings(&[(DISABLED_KEY, disabled.join(",")), (NATIVE_ALLOWED_KEY, allowed.join(","))]);
    }

    /// Moves a plugin `by` places in the order (saved; load to apply).
    /// Earlier plugins' effects come first in the chain, and their scripts
    /// hear each event first.
    ///
    /// It moves past the plugins found now; one whose folder is away for
    /// the moment (an unplugged drive) keeps its place in the saved order.
    pub fn move_by(&self, id: &str, by: isize) {
        let shown: Vec<&str> = self.plugins.iter().map(|p| p.found.id.as_str()).collect();
        let Some(from) = shown.iter().position(|i| *i == id) else { return };
        let to = (from as isize).saturating_add(by).clamp(0, shown.len() as isize - 1) as usize;
        if to == from {
            return;
        }
        // The saved order, with any plugin found since added at the end
        // (as `in_order` places them).
        let mut ids = id_list(self.store.get_setting(ORDER_KEY));
        for found in &shown {
            if !ids.iter().any(|i| i == found) {
                ids.push(found.to_string());
            }
        }
        // Put just before (moving up) or after (down) the one it passes.
        ids.retain(|i| i != id);
        let Some(at) = ids.iter().position(|i| i == shown[to]) else { return };
        ids.insert(if to < from { at } else { at + 1 }, id.to_string());
        self.store.set_settings(&[(ORDER_KEY, ids.join(","))]);
    }

    fn native_allowed(&self, id: &str) -> bool {
        id_list(self.store.get_setting(NATIVE_ALLOWED_KEY)).iter().any(|a| a == id)
    }

    /// The plugin manager's rows.
    pub fn rows(&self) -> Vec<Row> {
        self.plugins
            .iter()
            .map(|plugin| {
                let manifest = plugin.found.manifest.as_ref().ok();
                let mut provides = Vec::new();
                if manifest.is_some_and(|m| m.script.is_some()) {
                    provides.push("script".to_string());
                }
                match manifest.map_or(0, |m| m.themes.len()) {
                    0 => {}
                    1 => provides.push("a theme".into()),
                    n => provides.push(format!("{n} themes")),
                }
                match manifest.map_or(0, |m| m.layouts.len()) {
                    0 => {}
                    1 => provides.push("a layout".into()),
                    n => provides.push(format!("{n} layouts")),
                }
                match manifest.map_or(0, |m| m.skins.len()) {
                    0 => {}
                    1 => provides.push("a skin".into()),
                    n => provides.push(format!("{n} skins")),
                }
                match plugin.script.as_ref().map_or(0, |s| s.panels().len()) {
                    0 => {}
                    1 => provides.push("a panel".into()),
                    n => provides.push(format!("{n} panels")),
                }
                let formats = manifest.map(|m| m.formats.as_slice()).unwrap_or_default();
                if !formats.is_empty() {
                    let types: Vec<String> = formats.iter().map(|f| format!(".{f}")).collect();
                    provides.push(format!("plays {}", types.join(" ")));
                }
                if manifest.is_some_and(|m| m.library.is_some()) {
                    match &plugin.effect_name {
                        Some(name) => provides.push(format!("audio effect \u{201c}{name}\u{201d}")),
                        None if formats.is_empty() => provides.push("native code".into()),
                        None => {}
                    }
                }
                let status = plugin.status();
                let log = plugin.script.as_ref().map(|s| s.log().join("\n")).unwrap_or_default();
                Row {
                    id: plugin.found.id.clone(),
                    name: plugin.name().to_string(),
                    version: manifest.map(|m| m.version.clone()).unwrap_or_default(),
                    author: manifest.map(|m| m.author.clone()).unwrap_or_default(),
                    description: manifest.map(|m| m.description.clone()).unwrap_or_default(),
                    provides: provides.join(", "),
                    permissions: manifest.map_or_else(|| "none".into(), |m| m.permissions.describe()),
                    enabled: plugin.enabled,
                    status: match &status {
                        Status::Running => match plugin.script.as_ref().and_then(Script::last_error) {
                            Some(error) => format!("Running. Last error: {error}"),
                            None => "Running".into(),
                        },
                        Status::Off if !plugin.enabled && plugin.native() && !self.native_allowed(&plugin.found.id) => {
                            "Off: it runs native code, with your rights. Switch it on if you trust where it came from.".into()
                        }
                        Status::Off => "Off".into(),
                        Status::Failed(e) => e.clone(),
                    },
                    failed: matches!(status, Status::Failed(_)),
                    native: manifest.is_some_and(|m| m.library.is_some()),
                    log,
                }
            })
            .collect()
    }
}

impl Drop for Manager {
    fn drop(&mut self) {
        self.unload();
    }
}

#[cfg(test)]
mod tests;
