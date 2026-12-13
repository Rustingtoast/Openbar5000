//! The plugins, in the app: the [`Manager`] connected to the windows and the
//! playback engine.
//!
//! - What scripts ask for is done as if the user had done it -- through the
//!   main window's own callbacks -- so a plugin pressing Next is exactly
//!   pressing Next.
//! - Events reach them from the event poll ([`Plugins::engine_event`]) and
//!   a timer here, which also sends `second` and runs their timers.
//! - Preferences > Plugins switches them on and off and orders them, and
//!   every change reloads the lot: scripts, effects (sent to the playback
//!   thread afresh), themes and the Plugins menu.
//! - Their layouts and their scripts' panels go to the window through
//!   [`UiExtensions`]; a panel is redrawn when its script sets something
//!   new in it.

use super::script::{Action, EventValue, PlaylistSource, TrackInfo};
use super::{Manager, MenuEntry, Row};
use engine::{EngineCommand, EngineEvent, PlaybackEngine, PlaybackState, PluginEffects, Track};
use slint::{ComponentHandle, ModelRc, SharedString, Timer, TimerMode, VecModel};
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};
use crate::ui_extensions::UiExtensions;
use ui::{DocsWindow, MainWindow, PluginPanelData, PluginPart, PluginRow, SettingsWindow};

/// Told each plugin's themes (its name, the file) after every load.
pub type ThemesChanged = Box<dyn Fn(Vec<(String, PathBuf)>)>;

/// How often timers are checked.
const TICK: Duration = Duration::from_millis(100);
/// How long a plugin's message shows.
const TOAST_FOR: Duration = Duration::from_secs(4);

/// A track, as scripts see it.
pub fn track_info(track: &Track) -> TrackInfo {
    let m = &track.metadata;
    TrackInfo {
        title: m.title.clone(),
        artist: m.artist.clone(),
        album: m.album.clone(),
        album_artist: m.album_artist.clone(),
        genre: m.genre.clone(),
        date: m.date.clone(),
        path: track.path.display().to_string(),
        track_number: m.track_number,
        duration: m.duration.as_secs_f64(),
    }
}

/// A playback state, as scripts see it.
pub fn state_name(state: PlaybackState) -> &'static str {
    match state {
        PlaybackState::Playing => "playing",
        PlaybackState::Paused => "paused",
        PlaybackState::Stopped => "stopped",
    }
}

/// A row as Preferences shows it, with `staged`, the user's choice not yet
/// applied, if any.
fn plugin_row(row: Row, staged: Option<bool>) -> PluginRow {
    let changed = staged.is_some_and(|on| on != row.enabled);
    let state = if changed {
        if staged == Some(true) { "On after Apply" } else { "Off after Apply" }
    } else if row.failed {
        "Not working"
    } else if row.status.starts_with("Running") {
        "Running"
    } else {
        "Off"
    };
    PluginRow {
        changed,
        state: state.into(),
        id: row.id.into(),
        name: row.name.into(),
        version: row.version.into(),
        author: row.author.into(),
        description: row.description.into(),
        provides: row.provides.into(),
        permissions: row.permissions.into(),
        enabled: staged.unwrap_or(row.enabled),
        status: row.status.into(),
        failed: row.failed,
        native: row.native,
        log: row.log.into(),
    }
}

/// The plugins, wired up (see the module's comment).
pub struct Plugins {
    manager: RefCell<Manager>,
    menu: RefCell<Vec<MenuEntry>>,
    window: slint::Weak<MainWindow>,
    settings_window: slint::Weak<SettingsWindow>,
    engine: Rc<PlaybackEngine>,
    /// Told the plugins' themes after each load.
    on_themes: ThemesChanged,
    started: Instant,
    /// The last whole second `second` was sent for.
    last_second: Cell<i64>,
    tick: Timer,
    toast: Timer,
    /// The rows Preferences shows, to update them only when they change.
    rows: RefCell<Vec<PluginRow>>,
    /// Plugins ticked on or off in Preferences, not applied yet (by id):
    /// Apply Changes restarts the plugins with them, Reset forgets them.
    staged: RefCell<std::collections::BTreeMap<String, bool>>,
    /// Where their layouts and panels go.
    extensions: Rc<UiExtensions>,
    /// `Manager::panels_changed` as of the panels last shown.
    panels_shown: RefCell<Option<crate::mods::PanelsVersion>>,
    /// The panels the window shows, and each one's parts: kept, and changed
    /// in place, so that a panel updating (once a second, say) keeps its
    /// buttons, and a click on one isn't lost to it being made anew.
    panel_model: Rc<VecModel<PluginPanelData>>,
    part_models: RefCell<Vec<Rc<VecModel<PluginPart>>>>,
}

impl Plugins {
    /// Loads the plugins from `manager` and wires them to the windows.
    /// `playlist` gives the playlist's tracks when a script asks.
    #[allow(clippy::too_many_arguments)]
    pub fn wire(
        manager: Manager,
        window: &MainWindow,
        settings_window: &SettingsWindow,
        docs_window: &DocsWindow,
        docs: Rc<crate::docs::Docs>,
        engine: Rc<PlaybackEngine>,
        playlist: PlaylistSource,
        on_themes: ThemesChanged,
        extensions: Rc<UiExtensions>,
    ) -> Rc<Self> {
        *manager.shared().playlist.borrow_mut() = Some(playlist);
        let folder = manager.folder().map(|f| f.display().to_string()).unwrap_or_default();
        settings_window.set_plugins_folder(folder.into());
        let plugins = Rc::new(Self {
            manager: RefCell::new(manager),
            menu: RefCell::default(),
            window: window.as_weak(),
            settings_window: settings_window.as_weak(),
            engine,
            on_themes,
            started: Instant::now(),
            last_second: Cell::new(-1),
            tick: Timer::default(),
            toast: Timer::default(),
            rows: RefCell::default(),
            staged: RefCell::default(),
            extensions,
            panels_shown: RefCell::new(None),
            panel_model: Rc::new(VecModel::default()),
            part_models: RefCell::default(),
        });
        window.set_plugin_panels(ModelRc::from(plugins.panel_model.clone()));
        plugins.reload();

        {
            let weak = Rc::downgrade(&plugins);
            window.on_plugin_menu_chosen(move |index| {
                let Some(plugins) = weak.upgrade() else { return };
                let entry = plugins.menu.borrow().get(index as usize).cloned();
                if let Some(entry) = entry {
                    plugins.manager.borrow().activate(&entry);
                    plugins.after_scripts();
                }
            });
        }
        {
            let weak = Rc::downgrade(&plugins);
            window.on_plugin_panel_clicked(move |panel, action| {
                let Some(plugins) = weak.upgrade() else { return };
                let (Ok(panel), Ok(action)) = (usize::try_from(panel), usize::try_from(action)) else { return };
                if let Some(panel) = plugins.extensions.panel(panel) {
                    plugins.manager.borrow().activate_panel(&panel, action);
                    plugins.after_scripts();
                }
            });
        }
        {
            let settings_weak = settings_window.as_weak();
            window.on_plugins_clicked(move || {
                let Some(settings) = settings_weak.upgrade() else { return };
                settings.set_current_tab(crate::settings::PrefsTab::Plugins.index());
                crate::platform::show_in_front(settings.window());
            });
        }
        {
            let weak = Rc::downgrade(&plugins);
            settings_window.on_plugin_toggled(move |id, on| {
                if let Some(plugins) = weak.upgrade() {
                    plugins.stage(&id, on);
                }
            });
        }
        {
            let weak = Rc::downgrade(&plugins);
            settings_window.on_plugins_apply_clicked(move || {
                if let Some(plugins) = weak.upgrade() {
                    plugins.apply_staged();
                }
            });
        }
        {
            let weak = Rc::downgrade(&plugins);
            settings_window.on_plugins_reset_clicked(move || {
                if let Some(plugins) = weak.upgrade() {
                    plugins.discard_staged();
                }
            });
        }
        {
            let weak = Rc::downgrade(&plugins);
            settings_window.on_plugin_moved(move |id, by| {
                let Some(plugins) = weak.upgrade() else { return };
                plugins.manager.borrow().move_by(&id, by as isize);
                plugins.reload();
            });
        }
        {
            let weak = Rc::downgrade(&plugins);
            settings_window.on_plugins_reload_clicked(move || {
                if let Some(plugins) = weak.upgrade() {
                    plugins.reload();
                }
            });
        }
        {
            let weak = Rc::downgrade(&plugins);
            settings_window.on_plugins_folder_clicked(move || {
                let Some(plugins) = weak.upgrade() else { return };
                let folder = plugins.manager.borrow().folder().map(PathBuf::from);
                if let Some(folder) = folder {
                    let _ = std::fs::create_dir_all(&folder);
                    crate::platform::open_folder(&folder);
                }
            });
        }
        {
            let docs_weak = docs_window.as_weak();
            settings_window.on_plugins_docs_clicked(move || {
                if let Some(window) = docs_weak.upgrade() {
                    docs.show_file(&window, "plugins.md");
                }
            });
        }
        {
            let weak = Rc::downgrade(&plugins);
            plugins.tick.start(TimerMode::Repeated, TICK, move || {
                if let Some(plugins) = weak.upgrade() {
                    plugins.on_tick();
                }
            });
        }
        plugins
    }

    /// Reloads every plugin and everything they bring.
    pub fn reload(&self) {
        let types_before = engine::plugin_extensions();
        let (effects, themes, menu, rows, layouts, skins) = {
            let mut manager = self.manager.borrow_mut();
            manager.load();
            (manager.take_effects(), manager.themes(), manager.menu(), manager.rows(), manager.layouts(), manager.skins())
        };
        self.extensions.set_plugin_layouts(layouts);
        self.extensions.set_skins(skins);
        self.engine.send(EngineCommand::SetPluginEffects(PluginEffects::new(effects)));
        (self.on_themes)(themes);
        if let Some(window) = self.window.upgrade() {
            let titles: Vec<SharedString> = menu.iter().map(|m| m.title.as_str().into()).collect();
            window.set_plugin_menu(ModelRc::from(Rc::new(VecModel::from(titles))));
        }
        *self.menu.borrow_mut() = menu;
        self.show_rows(rows);
        self.after_scripts();
        // File types come or go with a format plugin: the library looks
        // through its folders again for (or without) them.
        if engine::plugin_extensions() != types_before {
            if let Some(window) = self.window.upgrade() {
                window.invoke_library_rescan_clicked();
            }
        }
    }

    fn show_rows(&self, rows: Vec<Row>) {
        let rows: Vec<PluginRow> = {
            let mut staged = self.staged.borrow_mut();
            // Gone plugins, and choices that match what is, aren't changes.
            staged.retain(|id, on| rows.iter().any(|r| r.id == *id && r.enabled != *on));
            rows.into_iter().map(|row| {
                let choice = staged.get(&row.id).copied();
                plugin_row(row, choice)
            }).collect()
        };
        let changes = self.staged.borrow().len() as i32;
        if let Some(settings) = self.settings_window.upgrade() {
            settings.set_plugin_changes(changes);
        }
        if *self.rows.borrow() == rows {
            return;
        }
        *self.rows.borrow_mut() = rows.clone();
        if let Some(settings) = self.settings_window.upgrade() {
            settings.set_plugins(ModelRc::from(Rc::new(VecModel::from(rows))));
        }
    }

    /// Ticks a plugin on or off in Preferences: held until Apply Changes.
    pub fn stage(&self, id: &str, on: bool) {
        self.staged.borrow_mut().insert(id.to_string(), on);
        let rows = self.manager.borrow().rows();
        self.show_rows(rows);
    }

    /// Restarts the plugins with the choices ticked in Preferences.
    pub fn apply_staged(&self) {
        let staged = std::mem::take(&mut *self.staged.borrow_mut());
        if staged.is_empty() {
            return;
        }
        for (id, on) in &staged {
            self.manager.borrow().set_enabled(id, *on);
        }
        self.reload();
    }

    /// Forgets the choices ticked in Preferences.
    pub fn discard_staged(&self) {
        self.staged.borrow_mut().clear();
        let rows = self.manager.borrow().rows();
        self.show_rows(rows);
    }

    /// Tells the scripts about an event from the engine.
    pub fn engine_event(&self, event: &EngineEvent) {
        let manager = self.manager.borrow();
        let shared = manager.shared().clone();
        match event {
            EngineEvent::TrackChanged { track, .. } => {
                let info = track_info(track);
                shared.state.borrow_mut().track = Some(info.clone());
                shared.state.borrow_mut().position = 0.0;
                manager.emit("track", EventValue::Track(Some(info)));
            }
            EngineEvent::PlaybackStateChanged(state) => {
                let name = state_name(*state);
                if shared.state.borrow().state == name {
                    return;
                }
                shared.state.borrow_mut().state = name;
                if *state == PlaybackState::Stopped {
                    shared.state.borrow_mut().position = 0.0;
                }
                manager.emit("state", EventValue::Text(name.into()));
            }
            _ => {}
        }
        // What they ask for waits for the next tick (`on_tick`): this runs
        // in the middle of the app handling the event, and a seek must go
        // by the new song's length, not the last one's.
    }

    fn on_tick(&self) {
        let Some(window) = self.window.upgrade() else { return };
        {
            let manager = self.manager.borrow();
            let shared = manager.shared().clone();
            let position = f64::from(window.get_position_seconds());
            {
                // (One borrow: reading it inside the assignment would be a
                // second, and panic.)
                let mut state = shared.state.borrow_mut();
                state.position = position;
                state.volume = window.get_volume();
            }
            manager.tick(self.started.elapsed().as_secs_f64());
            // `second` once a second of the track, while playing.
            let second = position.floor() as i64;
            if window.get_is_playing() && second != self.last_second.get() {
                self.last_second.set(second);
                if manager.listens("second") {
                    manager.emit("second", EventValue::Number(position));
                }
            }
        }
        self.after_scripts();
        // A script's log and errors, as they come, while it's being looked at.
        if self.settings_window.upgrade().is_some_and(|s| s.window().is_visible()) {
            let rows = self.manager.borrow().rows();
            self.show_rows(rows);
        }
    }

    /// Shows the scripts' panels again if any has changed since last time.
    fn show_panels(&self) {
        let (changed, panels) = {
            let manager = self.manager.borrow();
            let changed = manager.panels_changed();
            if self.panels_shown.borrow().as_ref() == Some(&changed) {
                return;
            }
            (changed, manager.panels())
        };
        *self.panels_shown.borrow_mut() = Some(changed);
        let mut part_models = self.part_models.borrow_mut();
        part_models.truncate(panels.len());
        while part_models.len() < panels.len() {
            part_models.push(Rc::new(VecModel::default()));
        }
        let data: Vec<PluginPanelData> = panels
            .iter()
            .zip(part_models.iter())
            .map(|(panel, parts)| {
                let rows = panel
                    .content
                    .parts
                    .iter()
                    .map(|part| PluginPart {
                        kind: part.kind.name().into(),
                        text: part.text.as_str().into(),
                        style: part.style.into(),
                        value: part.value,
                        action: part.action.map_or(-1, |a| a as i32),
                    })
                    .collect();
                crate::wiring::sync_model(parts, rows);
                PluginPanelData {
                    id: panel.kind.id().into(),
                    title: panel.content.title.as_str().into(),
                    parts: ModelRc::from(parts.clone()),
                }
            })
            .collect();
        drop(part_models);
        crate::wiring::sync_model(&self.panel_model, data);
        // After the window has them: a listener redrawing the layout finds
        // each panel's content there.
        self.extensions.set_panels(panels);
    }

    /// Does what the scripts asked for, and shows how they're doing (one
    /// may have been switched off for its errors).
    fn after_scripts(&self) {
        self.show_panels();
        let shared = self.manager.borrow().shared().clone();
        let actions = shared.take_actions();
        if actions.is_empty() {
            return;
        }
        let Some(window) = self.window.upgrade() else { return };
        for (plugin, action) in actions {
            tracing::debug!("plugin {plugin}: {action:?}");
            match action {
                Action::Play => window.invoke_menu_play_clicked(),
                Action::Pause => window.invoke_menu_pause_clicked(),
                Action::Toggle => window.invoke_play_pause_clicked(),
                Action::Stop => window.invoke_stop_clicked(),
                Action::Next => window.invoke_next_clicked(),
                Action::Previous => window.invoke_previous_clicked(),
                Action::Seek(seconds) => {
                    let duration = f64::from(window.get_duration_seconds());
                    let seconds = if duration > 0.0 { seconds.min(duration) } else { seconds };
                    window.invoke_seek_requested(seconds as f32);
                }
                Action::Volume(volume) => window.invoke_volume_changed(volume),
                // As the playlist's own menu does it; checked against the
                // playlist when the script asked.
                Action::PlayIndex(index) => window.invoke_row_clicked(index as i32),
                Action::Enqueue(index) => window.invoke_row_enqueue_clicked(index as i32),
                Action::PlayNext(index) => window.invoke_row_play_next_clicked(index as i32),
                // That one song, not whatever the user has selected.
                Action::Remove(index) => self.engine.send(EngineCommand::RemoveIndices(vec![index])),
                Action::ClearQueue => window.invoke_queue_clear(),
                Action::Notify(text) => {
                    window.set_toast(text.into());
                    let weak = window.as_weak();
                    self.toast.start(TimerMode::SingleShot, TOAST_FOR, move || {
                        if let Some(window) = weak.upgrade() {
                            window.set_toast("".into());
                        }
                    });
                }
            }
        }
        let rows = self.manager.borrow().rows();
        self.show_rows(rows);
    }

    /// The plugin manager's rows.
    pub fn rows(&self) -> Vec<Row> {
        self.manager.borrow().rows()
    }

    /// The playlist, as scripts see it.
    pub fn playlist(&self) -> Vec<TrackInfo> {
        let shared = self.manager.borrow().shared().clone();
        let tracks = shared.playlist.borrow().as_ref().map(|source| source()).unwrap_or_default();
        tracks
    }

    /// Switches a plugin on or off, and reloads (at once: for the remote
    /// control; Preferences holds its choices until Apply Changes).
    pub fn set_enabled(&self, id: &str, on: bool) {
        self.staged.borrow_mut().remove(id);
        self.manager.borrow().set_enabled(id, on);
        self.reload();
    }

    /// Moves a plugin in the order, and reloads.
    pub fn move_by(&self, id: &str, by: isize) {
        self.manager.borrow().move_by(id, by);
        self.reload();
    }

    /// The Plugins menu's titles.
    pub fn menu_titles(&self) -> Vec<String> {
        self.menu.borrow().iter().map(|m| m.title.clone()).collect()
    }

    /// The app is quitting: scripts hear `quit` and the plugins unload.
    pub fn quit(&self) {
        self.tick.stop();
        self.manager.borrow_mut().unload();
    }
}
