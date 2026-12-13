//! Wiring the engine to the UI: [`wire`] connects every callback of the
//! main window (and the windows it opens) to what it does, and runs the
//! poll that brings the engine's events, the position and the
//! visualizations into the window. The app's largest module; the parts
//! that stand alone live in their own modules (`playlist_rows`, `layout`,
//! `skins`, ...).

use crate::discord_presence::{
    NowPlaying, PresenceClient, PresenceCommand, PresenceEvent, DEFAULT_CLIENT_ID,
};
use crate::display_power::DisplayPower;
use crate::layout::{drop_at, drop_preview, Axis, DragStart, Drop, Layout, PanelKind, Placement, Side};
use crate::artist_info::{self, ArtistInfo, Candidate, Outcome, WIKIPEDIA_LANGUAGES};
use crate::audio_output::AudioOutput;
use crate::equalizer::Equalizer;
use crate::media_library::MediaLibrary;
use crate::now_playing_file::{self, NowPlayingFile};
use crate::playlists::Playlists;
use crate::properties::{PropertiesEditor, PropertiesTrack};
use crate::lyrics::Lyrics;
use crate::media_keys::{MediaAction, MediaKeys};
use crate::platform;
use crate::playlist_rows::{
    all_group_keys, build_grouped_rows, build_list_rows, current_rows, group_key_of, search_results, smart_order,
    sort_order, sorted_order, vinyl_record, vinyl_style_key, CoverCache, RecordAlbums, PlaylistGrouping, PlaylistSort, SortMode, VinylRecord,
};
use crate::settings::{
    note_from_name, note_name, normalize_fps, PerformancePreset, FPS_CHOICES, VINYL_FPS_CHOICES, valid_note_range, Settings, A4_MAX_HZ, A4_MIN_HZ,
    HIGHEST_NOTE, LOWEST_NOTE,
};
use crate::spectrum_bars;
use crate::store::Store;
use crate::theme::{self, ThemeColors, ThemeRegistry};
use engine::{
    EngineCommand, EngineEvent, PlaybackClock, PlaybackEngine, PlaybackMode, PlaybackState, Track,
    TEMP_PLAYLIST_ID,
};
use slint::{ComponentHandle, Model, ModelRc, Rgba8Pixel, SharedPixelBuffer, Timer, TimerMode, VecModel};
use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;
use ui::{
    cover_image_from_rgba, format_duration, AboutWindow, ArtistCandidate, DropPreview, ExpandArea, InfoRow, LayoutDivider, LyricLine, SpectrumNote, TabStripSlot, MainWindow, PanelChoice, PanelSlot, PlaylistRow, PropertiesWindow, SettingsWindow,
    LyricsEditorWindow, PlaylistManagerWindow, SortChoice, ThemeEditorWindow, ThemeListEntry,
};

/// The workspace version from `Cargo.toml` -- the one number the build
/// scripts also stamp into the macOS/Windows/Linux packages.
const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

/// `version` as the title bar and About show it: a pre-release named the
/// way it's said, so "0.7.1-alpha" reads "0.7.1 Alpha".
pub(crate) fn display_version(version: &str) -> String {
    match version.split_once('-') {
        Some((release, stage)) => {
            let mut stage = stage.chars();
            let first = stage.next().map(|c| c.to_uppercase().collect::<String>()).unwrap_or_default();
            format!("{release} {first}{}", stage.as_str())
        }
        None => version.to_string(),
    }
}

/// How often engine events are drained -- which, since the spectrum and
/// seekbar only change when they are, is also their redraw rate.
fn poll_interval(fps: u32) -> Duration {
    Duration::from_millis(1000 / normalize_fps(fps) as u64)
}

/// The event poll's interval at `fps` ticks a second, any rate (the vinyl's
/// 45 included).
fn tick_interval(fps: u32) -> Duration {
    Duration::from_micros(1_000_000 / u64::from(fps.max(1)))
}

/// The event poll's interval while the window can't be seen.
const HIDDEN_POLL_INTERVAL: Duration = Duration::from_millis(250);

/// The FFT sizes Preferences offers, in its ComboBox's order.
const FFT_SIZES: [usize; 5] = [1024, 2048, 4096, 8192, 16384];

/// The panels hidden with the visualizations off (or none, with them on).
fn hidden_panels(layout: &Layout, show_visualizations: bool) -> Vec<PanelKind> {
    if show_visualizations {
        return Vec::new();
    }
    let mut hidden = vec![PanelKind::Spectrum];
    if layout.contains(PanelKind::SeekSlider) {
        hidden.push(PanelKind::Waveform);
    }
    // Only the cover beside them, and only if the ART tab has it too: one
    // the user put elsewhere stays.
    if layout.in_tabs(PanelKind::AlbumArt) && layout.covers_only_beside_visualizations() {
        hidden.push(PanelKind::AlbumArt);
    }
    hidden
}

/// Resources the caller must keep alive for as long as the window's event
/// loop runs: the timer that drains [`EngineEvent`]s, and the (initially
/// hidden) secondary dialogs it may show on request. None of these fields
/// are read again after `wire()` returns -- they only need to not be dropped.
#[allow(dead_code)]
pub struct UiHandles {
    /// The main window and the engine, for the remote control (`crate::control`).
    pub main_window: slint::Weak<MainWindow>,
    pub engine: Rc<PlaybackEngine>,
    pub event_poll_timer: Rc<Timer>,
    pub properties_window: PropertiesWindow,
    pub about_window: AboutWindow,
    pub settings_window: SettingsWindow,
    pub theme_editor_window: ThemeEditorWindow,
    pub lyrics_editor_window: LyricsEditorWindow,
    pub equalizer: Rc<Equalizer>,
    pub media_library: Rc<MediaLibrary>,
    pub audio_output: Rc<AudioOutput>,
    /// Re-checks the date for the holiday logo.
    pub logo_timer: Timer,
    /// Preferences > Appearance > Icon > Preview.
    pub logo_preview_window: ui::LogoPreviewWindow,
    /// View > Statistics.
    pub stats_window: ui::StatsWindow,
    /// Help > Documentation, and its state.
    pub docs_window: ui::DocsWindow,
    pub _docs: Rc<crate::docs::Docs>,
    /// The plugins: unloaded at quitting.
    pub plugins: Rc<crate::mods::app::Plugins>,
    /// The skin showing instead of this window, if one is (`crate::skins`).
    pub skins: Rc<crate::skins::Skins>,
    /// "Up next" (see `crate::queue`).
    pub queue: Rc<crate::queue::Queue>,
    /// Scrobbling (see `crate::lastfm`), and the timer handling its replies.
    pub lastfm: Rc<crate::lastfm::LastFm>,
    pub lastfm_timer: Rc<Timer>,
    pub playlist_manager_window: PlaylistManagerWindow,
    pub playlists: Rc<Playlists>,
    pub media_keys_timer: Rc<Timer>,
    pub properties_editor: Rc<PropertiesEditor>,
    /// Writes ReplayGain tags (a song's right-click › ReplayGain).
    pub replaygain: Rc<crate::replaygain_tags::ReplayGainWriter>,
    /// Converts songs (a song's right-click › Convert).
    pub converter: Rc<crate::converter::Converter>,
    /// Kept for as long as the app runs: dropped, its hotkeys go.
    pub global_hotkeys: Rc<crate::global_hotkeys::GlobalHotkeys>,
    /// The track being listened to (shared with the event poll), and where
    /// its time goes: saved at quitting (see `quit`).
    listening: Rc<RefCell<Option<Listening>>>,
    store: Rc<Store>,
    /// For the volume, saved a moment after it's set (see `quit`).
    settings: Rc<RefCell<Settings>>,
}

impl UiHandles {
    /// The app is quitting: the time listened to the track playing is
    /// saved, as when it ends -- the event poll only saves it every
    /// `Listening::SAVE_EVERY` seconds. So is the volume, saved a moment
    /// after it's set (the slider sets it many times a second): quitting in
    /// that moment mustn't lose it. Only the volume -- the rest is saved as
    /// it's changed, some of it straight to the database, which settings
    /// saved whole here would undo.
    pub fn quit(&self) {
        let volume = self.settings.borrow().volume;
        self.store.set_settings(&[("volume", volume.to_string())]);
        self.plugins.quit();
        if let Some(listening) = self.listening.borrow_mut().take() {
            listening.finish(&self.store);
        }
    }
}

/// Shared UI-thread state kept in sync with the engine's playlist, so any
/// row-targeted action (play/properties/remove/open-folder/search) or
/// re-render (after a search edit) can work from the full, current track
/// list without round-tripping through the engine.
struct PlaylistViewState {
    tracks: Vec<Track>,
    current_index: Option<usize>,
    /// The playing track's record (the VNL panel's) needs working out
    /// again: smart grouping was switched, which may not reorder anything.
    record_stale: bool,
    search_query: String,
    grouping: PlaylistGrouping,
    /// Group keys (see `PlaylistGrouping`) the user collapsed; reset when
    /// the grouping changes, since the keys mean something else then.
    collapsed: HashSet<String>,
    covers: CoverCache,
    /// Plain song list instead of album groups.
    list_view: bool,
    /// Albums matched loosely and gathered (see `playlist_rows::smart_order`).
    smart_grouping: bool,
    /// Selected tracks (playlist indices), and where a Shift+click range
    /// starts.
    selected: HashSet<usize>,
    anchor: Option<usize>,
    /// For each track, the row that shows it playing (see
    /// `playlist_rows::current_rows`), as of the last time they were built.
    current_rows: Vec<Option<usize>>,
}

impl PlaylistViewState {
    /// What a row action applies to: the selection if `index` is in it
    /// (highest first), else just `index`.
    fn targets(&self, index: usize) -> Vec<usize> {
        let mut targets: Vec<usize> = if self.selected.contains(&index) {
            self.selected.iter().copied().collect()
        } else {
            vec![index]
        };
        targets.sort_unstable();
        targets
    }
}

/// Wires every UI callback to an [`EngineCommand`] and starts the timer that
/// drains [`EngineEvent`]s back into window properties. The UI thread never
/// touches the engine's internals directly -- only this channel boundary.
pub fn wire(window: &MainWindow, engine: Rc<PlaybackEngine>, store: Rc<Store>) -> UiHandles {
    let playlist_model = Rc::new(VecModel::<PlaylistRow>::default());
    window.set_playlist_rows(ModelRc::from(playlist_model.clone()));

    let playlist_view_state = Rc::new(RefCell::new(PlaylistViewState {
        tracks: Vec::new(),
        current_index: None,
        search_query: String::new(),
        grouping: PlaylistGrouping::default(),
        list_view: false,
        smart_grouping: false,
        record_stale: false,
        collapsed: HashSet::new(),
        covers: CoverCache::default(),
        selected: HashSet::new(),
        anchor: None,
        current_rows: Vec::new(),
    }));
    // The currently loaded track, if any -- used by the top-menu
    // "Properties" item, which (unlike the playlist's right-click one) isn't
    // tied to a specific row.
    let current_track: Rc<RefCell<Option<Track>>> = Rc::new(RefCell::new(None));
    let queue = crate::queue::Queue::wire(window, engine.clone());


    let properties_window = PropertiesWindow::new().expect("failed to create properties window");
    let color_picker = crate::color_picker::ColorPicker::new();
    let logo_preview_window = ui::LogoPreviewWindow::new().expect("failed to create the icon preview window");
    let stats_window = ui::StatsWindow::new().expect("failed to create the statistics window");
    let docs_window = ui::DocsWindow::new().expect("failed to create the documentation window");
    let docs = crate::docs::Docs::wire(&docs_window);
    {
        let docs = docs.clone();
        let docs_weak = docs_window.as_weak();
        window.on_docs_clicked(move || {
            if let Some(docs_window) = docs_weak.upgrade() {
                docs.show(&docs_window);
            }
        });
    }
    let properties_editor =
        PropertiesEditor::wire(&properties_window, engine.clone(), store.clone(), color_picker.clone());

    window.set_app_version(display_version(APP_VERSION).into());
    let about_window = AboutWindow::new().expect("failed to create about window");
    about_window.set_app_version(display_version(APP_VERSION).into());
    {
        let about_window_weak = about_window.as_weak();
        about_window.on_close_clicked(move || {
            if let Some(window) = about_window_weak.upgrade() {
                if let Err(e) = window.hide() {
                    tracing::warn!("couldn't hide the about window: {e}");
                }
            }
        });
    }
    {
        let about_window_weak = about_window.as_weak();
        window.on_about_clicked(move || {
            if let Some(window) = about_window_weak.upgrade() {
                crate::platform::show_in_front(window.window());
            }
        });
    }

    let settings_window = SettingsWindow::new().expect("failed to create settings window");
    let theme_editor_window =
        ThemeEditorWindow::new().expect("failed to create theme editor window");
    let lyrics_editor_window =
        LyricsEditorWindow::new().expect("failed to create lyrics editor window");
    let playlist_manager_window =
        PlaylistManagerWindow::new().expect("failed to create playlist manager window");

    // --- Theme setup -----------------------------------------------------
    let settings = Rc::new(RefCell::new(Settings::load(&store)));
    let theme_registry = Rc::new(RefCell::new(ThemeRegistry::load(&store)));
    // The theme being built in the (initially hidden) editor window, reset
    // each time "New Theme..." is clicked.
    // The colours it started from: what each colour's Reset goes back to.
    let draft_start: Rc<Cell<Option<ThemeColors>>> = Rc::new(Cell::new(None));
    let draft_colors: Rc<RefCell<ThemeColors>> = Rc::new(RefCell::new(
        theme_registry
            .borrow()
            .find("dark")
            .expect("dark builtin theme must exist")
            .colors,
    ));
    let draft_name: Rc<RefCell<String>> = Rc::new(RefCell::new(String::new()));

    let initial_theme_id = settings.borrow().theme_id.clone();
    let initial_colors = {
        let registry = theme_registry.borrow();
        registry
            .find(&initial_theme_id)
            .or_else(|| registry.find("dark"))
            .map(|entry| entry.colors)
            .expect("dark builtin theme must exist")
    };
    let themed_windows = theme::ThemedWindows::new(
        window,
        &properties_window,
        &about_window,
        &settings_window,
        &theme_editor_window,
        &lyrics_editor_window,
        &playlist_manager_window,
        color_picker.window(),
        &logo_preview_window,
        &stats_window,
        &docs_window,
    );
    themed_windows.apply(&initial_colors);

    // --- Holiday logos (issue #23) --------------------------------------
    let logo_windows = Rc::new(theme::ThemedWindows::new(
        window,
        &properties_window,
        &about_window,
        &settings_window,
        &theme_editor_window,
        &lyrics_editor_window,
        &playlist_manager_window,
        color_picker.window(),
        &logo_preview_window,
        &stats_window,
        &docs_window,
    ));
    // "Pretend it's" (Preferences > Appearance > Logo, in the demo and
    // debug builds): another day than today, for the logo.
    let pretend_day: Rc<Cell<Option<(u32, u32)>>> = Rc::new(Cell::new(None));
    let show_logo = {
        let settings = settings.clone();
        let logo_windows = logo_windows.clone();
        let settings_window_weak = settings_window.as_weak();
        // The icon and version shown, so an hourly check that changes
        // nothing redraws nothing.
        let shown = RefCell::new(None::<(&'static str, String)>);
        let pretend = pretend_day.clone();
        Rc::new(move || {
            let (month, day) = pretend.get().unwrap_or_else(crate::holiday::today);
            let (icon, version, describe) = {
                let settings = settings.borrow();
                let icon = crate::holiday::icon(&settings.logo_icon);
                if crate::holiday::is_version(&settings.logo_pinned) {
                    let label = crate::holiday::version_label(&settings.logo_pinned);
                    (icon, settings.logo_pinned.clone(), format!("{label} (always)"))
                } else {
                    let choice = crate::holiday::LogoChoice::for_date(
                        month,
                        day,
                        settings.holiday_logos,
                        settings.holiday_special_mode,
                    );
                    (icon, choice.version(), choice.describe())
                }
            };
            if let Some(settings_window) = settings_window_weak.upgrade() {
                settings_window.set_logo_occasion(describe.into());
            }
            let key = (icon.id, version);
            if shown.borrow().as_ref() == Some(&key) {
                return;
            }
            // Drawn once into a bitmap: see `logo_preview::raster`.
            let logo = crate::logo_preview::raster(crate::holiday::logo_svg(icon, &key.1), crate::logo_preview::LOGO_SIZE);
            logo_windows.set_logo(&logo);
            *shown.borrow_mut() = Some(key);
        })
    };
    show_logo();
    settings_window.set_debug_tools(cfg!(debug_assertions) || crate::demo::active());
    {
        let days: Vec<slint::SharedString> =
            std::iter::once("Today").chain(crate::holiday::PRETEND_DAYS.iter().map(|(label, ..)| *label)).map(Into::into).collect();
        settings_window.set_pretend_days(ModelRc::from(Rc::new(VecModel::from(days))));
        let (pretend_day, show_logo) = (pretend_day.clone(), show_logo.clone());
        settings_window.on_pretend_day_chosen(move |index| {
            let day = usize::try_from(index - 1).ok().and_then(|i| crate::holiday::PRETEND_DAYS.get(i));
            pretend_day.set(day.map(|&(_, month, day)| (month, day)));
            show_logo();
        });
    }

    // --- Statistics and the year in review (see `stats`) ----------------
    {
        let store = store.clone();
        let stats_weak = stats_window.as_weak();
        window.on_statistics_clicked(move || {
            if let Some(stats) = stats_weak.upgrade() {
                crate::stats_view::show(&stats, &store);
            }
        });
    }
    {
        let store = store.clone();
        let stats_weak = stats_window.as_weak();
        stats_window.on_period_changed(move |index| {
            let period = crate::stats::Period::ALL.get(index.max(0) as usize).copied().unwrap_or(crate::stats::Period::AllTime);
            if let Some(stats) = stats_weak.upgrade() {
                crate::stats_view::fill(&stats, &store, period);
            }
        });
    }
    {
        let stats_weak = stats_window.as_weak();
        stats_window.on_close_clicked(move || {
            if let Some(stats) = stats_weak.upgrade() {
                let _ = stats.hide();
            }
        });
    }
    // The card by the playback buttons: in the review's season, with enough
    // listened; and View > Year in Review's years (checked again hourly,
    // below).
    let show_review_card = {
        let store = store.clone();
        let window_weak = window.as_weak();
        Rc::new(move || {
            if let Some(window) = window_weak.upgrade() {
                window.set_review_card_visible(crate::stats_view::review_offered(&store).is_some());
                window.set_review_years(ModelRc::from(Rc::new(VecModel::from(crate::stats_view::review_years(&store)))));
            }
        })
    };
    show_review_card();

    // --- Overlays: welcome, what's new, the year in review --------------
    // One at a time, in this order; each shown once (see `Settings`).
    let overlays: Rc<RefCell<std::collections::VecDeque<&'static str>>> = Rc::default();
    {
        let settings = settings.borrow();
        let mut queue = overlays.borrow_mut();
        if !settings.welcome_seen {
            queue.push_back("welcome");
        }
        if settings.last_seen_version != crate::release_notes::VERSION {
            queue.push_back("whats-new");
        }
        if let Some(year) = crate::stats_view::review_offered(&store) {
            if settings.review_announced != year {
                window.set_year_review(ui::YearReview { year, ..Default::default() });
                queue.push_back("review-announce");
            }
        }
    }
    window.set_whats_new_version(crate::release_notes::VERSION.into());
    window.set_whats_new_items(ModelRc::from(Rc::new(VecModel::from(
        crate::release_notes::NOTES
            .iter()
            .map(|note| ui::WhatsNewItem {
                title: note.title.into(),
                summary: note.summary.into(),
                points: ModelRc::from(Rc::new(VecModel::from(note.points.iter().map(|p| slint::SharedString::from(*p)).collect::<Vec<_>>()))),
                find: note.find.into(),
                picture: note.picture.into(),
            })
            .collect::<Vec<_>>(),
    ))));
    let next_overlay = {
        let overlays = overlays.clone();
        let window_weak = window.as_weak();
        Rc::new(move || {
            if let Some(window) = window_weak.upgrade() {
                window.set_modal(overlays.borrow_mut().pop_front().unwrap_or("").into());
            }
        })
    };
    {
        let settings = settings.clone();
        let store = store.clone();
        let next_overlay = next_overlay.clone();
        window.on_modal_closed(move |name| {
            {
                let mut settings = settings.borrow_mut();
                match name.as_str() {
                    "welcome" => settings.welcome_seen = true,
                    "whats-new" => settings.last_seen_version = crate::release_notes::VERSION.to_string(),
                    "review-announce" => {
                        if let Some(year) = crate::stats_view::review_offered(&store) {
                            settings.review_announced = year;
                        }
                    }
                    _ => {}
                }
                settings.save(&store);
            }
            next_overlay();
        });
    }
    // An overlay asked for (a menu, the card): shown at once, and whatever
    // was showing comes back after.
    let show_overlay = {
        let overlays = overlays.clone();
        let window_weak = window.as_weak();
        Rc::new(move |name: &'static str| {
            let Some(window) = window_weak.upgrade() else { return };
            let showing = window.get_modal();
            if showing != name {
                if let Some(was) = ["welcome", "whats-new", "review-announce"].into_iter().find(|n| *n == showing.as_str()) {
                    overlays.borrow_mut().retain(|queued| *queued != was);
                    overlays.borrow_mut().push_front(was);
                }
            }
            // Asked for: not shown again from the queue.
            overlays.borrow_mut().retain(|queued| *queued != name);
            window.set_modal(name.into());
        })
    };
    let show_review = {
        let store = store.clone();
        let window_weak = window.as_weak();
        let show_overlay = show_overlay.clone();
        Rc::new(move |year: i32| {
            let Some(window) = window_weak.upgrade() else { return };
            window.set_year_review(crate::stats_view::year_review(&store, year));
            window.set_review_share_status("".into());
            show_overlay("year-review");
        })
    };
    {
        let store = store.clone();
        let show_review = show_review.clone();
        window.on_review_card_clicked(move || {
            if let Some(year) = crate::stats_view::review_offered(&store) {
                show_review(year);
            }
        });
    }
    {
        let show_review = show_review.clone();
        window.on_review_year_chosen(move |year| show_review(year));
    }
    // The summary card, shared as a picture: saved or copied.
    {
        let window_weak = window.as_weak();
        window.on_review_shared(move |how, x, y, width, height| {
            let Some(window) = window_weak.upgrade() else { return };
            let status = share_review(&window, how.as_str(), crate::share_card::Area { x, y, width, height });
            window.set_review_share_status(status.into());
        });
    }
    {
        let show_overlay = show_overlay.clone();
        window.on_welcome_clicked(move || show_overlay("welcome"));
    }
    {
        let show_overlay = show_overlay.clone();
        window.on_whats_new_clicked(move || show_overlay("whats-new"));
    }
    // Once the window is up.
    {
        let next_overlay = next_overlay.clone();
        Timer::single_shot(Duration::from_millis(700), move || next_overlay());
    }

    // Hourly is plenty to switch on the right day.
    let logo_timer = Timer::default();
    {
        let show_logo = show_logo.clone();
        logo_timer.start(TimerMode::Repeated, Duration::from_secs(3600), move || {
            show_logo();
            show_review_card();
        });
    }
    settings_window.set_holiday_logos(settings.borrow().holiday_logos);
    settings_window.set_holiday_special_mode(settings.borrow().holiday_special_mode);

    // --- The icon (Preferences > Appearance > Icon) ---------------------
    settings_window.set_logo_icons(slint::ModelRc::from(Rc::new(slint::VecModel::from(
        crate::logo_files::ICONS
            .iter()
            .map(|icon| ui::LogoOption {
                id: icon.id.into(),
                name: icon.name.into(),
                image: crate::logo_preview::image(icon.versions[0]),
            })
            .collect::<Vec<_>>(),
    ))));
    let show_logo_choice = {
        let settings = settings.clone();
        let settings_window_weak = settings_window.as_weak();
        let preview_weak = logo_preview_window.as_weak();
        Rc::new(move || {
            let settings = settings.borrow();
            let icon = crate::holiday::icon(&settings.logo_icon);
            let pinned = if crate::holiday::is_version(&settings.logo_pinned) { settings.logo_pinned.as_str() } else { "" };
            if let Some(window) = settings_window_weak.upgrade() {
                window.set_logo_icon(icon.id.into());
                window.set_logo_icon_name(icon.name.into());
                window.set_logo_pinned(
                    if pinned.is_empty() { String::new() } else { crate::holiday::version_label(pinned) }.into(),
                );
            }
            if let Some(preview) = preview_weak.upgrade() {
                crate::logo_preview::set_pinned(&preview, pinned);
            }
        })
    };
    show_logo_choice();
    {
        let settings = settings.clone();
        let store = store.clone();
        let show_logo = show_logo.clone();
        let show_logo_choice = show_logo_choice.clone();
        let preview_weak = logo_preview_window.as_weak();
        settings_window.on_logo_icon_chosen(move |id| {
            {
                let mut settings = settings.borrow_mut();
                // A version pinned was the old icon's choice: another icon
                // starts out following the calendar.
                if settings.logo_icon != id.as_str() {
                    settings.logo_pinned.clear();
                }
                settings.logo_icon = id.to_string();
            }
            settings.borrow().save(&store);
            show_logo();
            show_logo_choice();
            // An open preview follows the choice (where it is).
            if let Some(preview) = preview_weak.upgrade().filter(|p| p.window().is_visible()) {
                let settings = settings.borrow();
                crate::logo_preview::fill(&preview, crate::holiday::icon(&settings.logo_icon), &settings.logo_pinned);
            }
        });
    }
    {
        let settings = settings.clone();
        let preview_weak = logo_preview_window.as_weak();
        settings_window.on_logo_preview_clicked(move || {
            let Some(preview) = preview_weak.upgrade() else { return };
            let settings = settings.borrow();
            let pinned = if crate::holiday::is_version(&settings.logo_pinned) { settings.logo_pinned.as_str() } else { "" };
            crate::logo_preview::show(&preview, crate::holiday::icon(&settings.logo_icon), pinned);
        });
    }
    // Pinning a version, or going back to the calendar.
    let pin_logo = {
        let settings = settings.clone();
        let store = store.clone();
        let show_logo = show_logo.clone();
        let show_logo_choice = show_logo_choice.clone();
        Rc::new(move |version: &str| {
            settings.borrow_mut().logo_pinned = version.to_string();
            settings.borrow().save(&store);
            show_logo();
            show_logo_choice();
        })
    };
    {
        let pin_logo = pin_logo.clone();
        logo_preview_window.on_use_version(move |version| pin_logo(&version));
    }
    {
        let pin_logo = pin_logo.clone();
        logo_preview_window.on_follow_calendar(move || pin_logo(""));
    }
    {
        let pin_logo = pin_logo.clone();
        settings_window.on_logo_follow_calendar_clicked(move || pin_logo(""));
    }
    {
        let preview_weak = logo_preview_window.as_weak();
        logo_preview_window.on_close_clicked(move || {
            if let Some(preview) = preview_weak.upgrade() {
                let _ = preview.hide();
            }
        });
    }
    {
        let settings = settings.clone();
        let store = store.clone();
        let show_logo = show_logo.clone();
        settings_window.on_holiday_logos_toggled(move |on| {
            settings.borrow_mut().holiday_logos = on;
            settings.borrow().save(&store);
            show_logo();
        });
    }
    {
        let settings = settings.clone();
        let store = store.clone();
        let show_logo = show_logo.clone();
        settings_window.on_holiday_special_mode_toggled(move |on| {
            settings.borrow_mut().holiday_special_mode = on;
            settings.borrow().save(&store);
            show_logo();
        });
    }
    refresh_theme_list(
        &settings_window,
        &theme_registry.borrow(),
        &initial_theme_id,
    );

    let notice = StatusNotice::new(window);
    let show_overlay_dyn: Rc<dyn Fn(&'static str)> = show_overlay.clone();
    wire_sleep_timer(window, &engine, &show_overlay_dyn, &notice);
    wire_rename(window, &engine, &store, &settings, &playlist_view_state, &show_overlay_dyn, &notice);

    // --- Plugins (see `crate::mods`) -------------------------------------
    // What plugins add to the window: their layouts and panels.
    let ui_extensions = crate::ui_extensions::UiExtensions::new();
    let plugins = {
        let manager = crate::mods::Manager::new(
            store.clone(),
            crate::mods::search_dirs(),
            Some(crate::settings::config_dir().join("plugin-data")),
        );
        let playlist = {
            let playlist_view_state = playlist_view_state.clone();
            Box::new(move || {
                playlist_view_state
                    .try_borrow()
                    .map(|state| state.tracks.iter().map(crate::mods::app::track_info).collect())
                    .unwrap_or_default()
            })
        };
        let on_themes = {
            let theme_registry = theme_registry.clone();
            let settings = settings.clone();
            let themed_windows = themed_windows.clone();
            let settings_window_weak = settings_window.as_weak();
            Box::new(move |themes: Vec<(String, std::path::PathBuf)>| {
                theme_registry.borrow_mut().set_plugin_themes(&themes);
                let id = settings.borrow().theme_id.clone();
                let registry = theme_registry.borrow();
                // A plugin's theme chosen: shown once its plugin has loaded
                // (after the theme was first applied, at start), and the
                // default one if its plugin is gone.
                if id.starts_with(theme::PLUGIN_THEME) {
                    if let Some(entry) = registry.find(&id).or_else(|| registry.find("dark")) {
                        themed_windows.apply(&entry.colors);
                    }
                }
                if let Some(settings_window) = settings_window_weak.upgrade() {
                    // Its plugin gone: the default theme is what's shown.
                    let shown = if registry.find(&id).is_some() { id.as_str() } else { "dark" };
                    refresh_theme_list(&settings_window, &registry, shown);
                }
            })
        };
        crate::mods::app::Plugins::wire(
            manager,
            window,
            &settings_window,
            &docs_window,
            docs.clone(),
            engine.clone(),
            playlist,
            on_themes,
            ui_extensions.clone(),
        )
    };
    let skins = wire_skins(window, &settings_window, &settings, &store, &ui_extensions, &notice);
    // Every other window opens over the one showing: on its screen.
    {
        let (main, skins) = (window.as_weak(), Rc::downgrade(&skins));
        crate::platform::open_windows_over(Box::new(move || {
            if let Some(skin) = skins.upgrade().and_then(|skins| skins.window()).and_then(|skin| skin.upgrade()) {
                return crate::platform::frame_of(skin.window());
            }
            main.upgrade().and_then(|main| crate::platform::frame_of(main.window()))
        }));
    }

    playlist_view_state.borrow_mut().grouping = settings.borrow().playlist_grouping;
    playlist_view_state.borrow_mut().list_view = settings.borrow().playlist_list_view;
    playlist_view_state.borrow_mut().smart_grouping = settings.borrow().playlist_smart_grouping;
    settings_window.set_playlist_smart_grouping(settings.borrow().playlist_smart_grouping);
    {
        let settings = settings.clone();
        let store = store.clone();
        let engine = engine.clone();
        let playlist_model = playlist_model.clone();
        let playlist_view_state = playlist_view_state.clone();
        settings_window.on_playlist_smart_grouping_toggled(move |on| {
            settings.borrow_mut().playlist_smart_grouping = on;
            settings.borrow().save(&store);
            {
                let mut state = playlist_view_state.borrow_mut();
                state.smart_grouping = on;
                // Group keys mean something else now.
                state.collapsed.clear();
                state.record_stale = true;
            }
            refresh_playlist_rows(&playlist_model, &playlist_view_state);
            let state = playlist_view_state.borrow();
            if on && settings.borrow().playlist_sort == SortMode::Manual {
                if let Some(order) = smart_order(&state.tracks, state.grouping) {
                    engine.send(EngineCommand::ReorderPlaylist(order));
                }
            }
        });
    }
    window.set_playlist_list_view(settings.borrow().playlist_list_view);
    settings_window.set_playlist_view_index(settings.borrow().playlist_list_view as i32);
    {
        let settings = settings.clone();
        let store = store.clone();
        let window_weak = window.as_weak();
        let playlist_model = playlist_model.clone();
        let playlist_view_state = playlist_view_state.clone();
        settings_window.on_playlist_view_changed(move |index| {
            let list_view = index == 1;
            if settings.borrow().playlist_list_view == list_view {
                return;
            }
            settings.borrow_mut().playlist_list_view = list_view;
            settings.borrow().save(&store);
            playlist_view_state.borrow_mut().list_view = list_view;
            if let Some(window) = window_weak.upgrade() {
                window.set_playlist_list_view(list_view);
            }
            refresh_playlist_rows(&playlist_model, &playlist_view_state);
        });
    }
    window.set_playlist_grouping(settings.borrow().playlist_grouping.as_str().into());

    let equalizer = Equalizer::wire(
        window,
        &settings_window,
        engine.clone(),
        store.clone(),
        settings.clone(),
        color_picker.clone(),
    );

    let audio_output = AudioOutput::wire(&settings_window, engine.clone(), store.clone(), settings.clone());

    // Playlists (issue #33): shows -- and so restores -- the active one.
    let (playlists, restored) = Playlists::wire(
        window,
        &playlist_manager_window,
        engine.clone(),
        store.clone(),
        settings.clone(),
    );
    {
        let playlists = playlists.clone();
        let playlist_view_state = playlist_view_state.clone();
        window.on_send_to_playlist(move |track, playlist| {
            let paths = selected_track_paths(&playlist_view_state.borrow(), track as usize);
            playlists.send_to(playlist, paths);
        });
    }
    {
        let playlists = playlists.clone();
        let playlist_view_state = playlist_view_state.clone();
        window.on_send_to_new_playlist(move |track| {
            let paths = selected_track_paths(&playlist_view_state.borrow(), track as usize);
            playlists.send_to_new(paths);
        });
    }
    if restored > 0 {
        window.set_status_text("Restoring playlist\u{2026}".into());
        show_loading(window, "Restoring playlist\u{2026}", 0, restored);
    }

    let media_library = MediaLibrary::wire(
        window,
        &settings_window,
        playlists.clone(),
        store.clone(),
        settings.clone(),
    );

    let track_panels = Rc::new(TrackPanels::new(window, store.clone(), settings.clone()));
    {
        // A record look changed in Properties: shown at once.
        let track_panels = track_panels.clone();
        let window_weak = window.as_weak();
        properties_editor.on_vinyl_saved(move || {
            if let Some(window) = window_weak.upgrade() {
                track_panels.show_vinyl_style(&window);
            }
        });
    }
    {
        let track_panels = track_panels.clone();
        let window_weak = window.as_weak();
        window.on_artist_lookup_clicked(move || {
            if let Some(window) = window_weak.upgrade() {
                track_panels.look_up_artist(&window, false);
            }
        });
    }
    {
        let track_panels = track_panels.clone();
        let window_weak = window.as_weak();
        window.on_artist_candidate_clicked(move |index| {
            if let Some(window) = window_weak.upgrade() {
                track_panels.choose_artist(&window, index as usize);
            }
        });
    }
    {
        let track_panels = track_panels.clone();
        let window_weak = window.as_weak();
        window.on_artist_none_of_these_clicked(move || {
            if let Some(window) = window_weak.upgrade() {
                track_panels.reject_candidates(&window);
            }
        });
    }
    {
        let track_panels = track_panels.clone();
        window.on_artist_link_clicked(move || {
            if let Some(link) = track_panels.artist_link.borrow().as_deref() {
                platform::open_url(link);
            }
        });
    }
    let lyrics_editor = Rc::new(LyricsEditor {
        window: lyrics_editor_window.clone_strong(),
        path: RefCell::new(None),
        original: RefCell::new(String::new()),
        close_after_save: Cell::new(false),
        saves: crossbeam_channel::unbounded(),
    });
    {
        let lyrics_editor = lyrics_editor.clone();
        let track_panels = track_panels.clone();
        let current_track = current_track.clone();
        window.on_edit_lyrics_clicked(move || {
            let (Some(path), Some(track)) = (
                track_panels.track_path.borrow().clone(),
                current_track.borrow().clone(),
            ) else {
                return;
            };
            let text = track_panels.lyrics_text.borrow().clone().unwrap_or_default();
            lyrics_editor.open(path, &track.metadata.title, &text);
        });
    }
    {
        let editor = lyrics_editor_window.as_weak();
        let clock = engine.clock().clone();
        lyrics_editor_window.on_sync_clicked(move || {
            let Some(editor) = editor.upgrade() else {
                return;
            };
            let position = clock.position();
            let (text, cursor) =
                crate::lyrics::sync_line(&editor.get_text(), editor.get_cursor().max(0) as usize, position);
            editor.set_text(text.into());
            editor.invoke_place_cursor(cursor as i32);
        });
    }
    {
        let editor = lyrics_editor_window.as_weak();
        lyrics_editor_window.on_shift_clicked(move |delta_ms| {
            let Some(editor) = editor.upgrade() else {
                return;
            };
            let old = editor.get_text();
            // The cursor stays at the start of its line (its byte offset
            // within the line may change with the timestamps).
            let cursor = (editor.get_cursor().max(0) as usize).min(old.len());
            let line = old.as_bytes()[..cursor].iter().filter(|&&b| b == b'\n').count();
            let text = crate::lyrics::shift_timestamps(&old, i64::from(delta_ms));
            let line_start = text.split('\n').take(line).map(|l| l.len() + 1).sum::<usize>().min(text.len());
            editor.set_text(text.into());
            editor.invoke_place_cursor(line_start as i32);
            editor.set_status(
                format!("Every timestamp moved {} 0.1 s.", if delta_ms < 0 { "earlier by" } else { "later by" }).into(),
            );
        });
    }
    {
        let editor = lyrics_editor_window.as_weak();
        lyrics_editor_window.on_remove_timestamp_clicked(move || {
            let Some(editor) = editor.upgrade() else {
                return;
            };
            let (text, cursor) =
                crate::lyrics::remove_timestamp(&editor.get_text(), editor.get_cursor().max(0) as usize);
            editor.set_text(text.into());
            editor.invoke_place_cursor(cursor as i32);
        });
    }
    for (forward, step) in [(false, -5.0f32), (true, 5.0)] {
        let window_weak = window.as_weak();
        let clock = engine.clock().clone();
        let seek = move || {
            if let Some(window) = window_weak.upgrade() {
                let target = (clock.position().as_secs_f32() + step).clamp(0.0, clock.duration().as_secs_f32());
                window.invoke_seek_requested(target);
            }
        };
        if forward {
            lyrics_editor_window.on_seek_forward_clicked(seek);
        } else {
            lyrics_editor_window.on_seek_back_clicked(seek);
        }
    }
    {
        let window_weak = window.as_weak();
        lyrics_editor_window.on_play_pause_clicked(move || {
            if let Some(window) = window_weak.upgrade() {
                window.invoke_play_pause_clicked();
            }
        });
    }
    {
        let lyrics_editor = lyrics_editor.clone();
        lyrics_editor_window.on_undo_clicked(move || {
            let original = lyrics_editor.original.borrow().clone();
            lyrics_editor.window.set_text(original.into());
            lyrics_editor.window.set_status("Changes undone.".into());
        });
    }
    {
        let lyrics_editor = lyrics_editor.clone();
        lyrics_editor_window.on_apply_clicked(move || lyrics_editor.save(false));
    }
    {
        let lyrics_editor = lyrics_editor.clone();
        lyrics_editor_window.on_ok_clicked(move || lyrics_editor.save(true));
    }
    {
        let editor = lyrics_editor_window.as_weak();
        lyrics_editor_window.on_cancel_clicked(move || {
            if let Some(editor) = editor.upgrade() {
                let _ = editor.hide();
            }
        });
    }

    settings_window.set_artist_wikipedia(settings.borrow().artist_wikipedia);
    settings_window.set_wikipedia_languages(ModelRc::from(Rc::new(VecModel::from(
        WIKIPEDIA_LANGUAGES
            .iter()
            .map(|(_, label)| slint::SharedString::from(*label))
            .collect::<Vec<_>>(),
    ))));
    settings_window.set_wikipedia_language_index(
        WIKIPEDIA_LANGUAGES
            .iter()
            .position(|(code, _)| *code == settings.borrow().artist_wikipedia_language)
            .unwrap_or(0) as i32,
    );
    {
        let settings = settings.clone();
        let store = store.clone();
        let track_panels = track_panels.clone();
        let window_weak = window.as_weak();
        settings_window.on_artist_wikipedia_toggled(move |enabled| {
            settings.borrow_mut().artist_wikipedia = enabled;
            settings.borrow().save(&store);
            if let Some(window) = window_weak.upgrade() {
                track_panels.show_artist(&window);
            }
        });
    }
    {
        let settings = settings.clone();
        let store = store.clone();
        let track_panels = track_panels.clone();
        let window_weak = window.as_weak();
        settings_window.on_wikipedia_language_changed(move |index| {
            let Some((code, _)) = WIKIPEDIA_LANGUAGES.get(index as usize) else {
                return;
            };
            settings.borrow_mut().artist_wikipedia_language = code.to_string();
            settings.borrow().save(&store);
            if let Some(window) = window_weak.upgrade() {
                track_panels.show_artist(&window);
            }
        });
    }
    wire_layout(window, &settings_window, &engine, &settings, &store, &track_panels, &ui_extensions, &notice);

    let initial_playback_mode = settings.borrow().playback_mode;
    sync_playback_mode_window(window, initial_playback_mode);
    // (Before the mode: shuffling starts by album straight away.)
    window.set_shuffle_albums(settings.borrow().shuffle_albums);
    engine.send(EngineCommand::SetShuffleAlbums(settings.borrow().shuffle_albums));
    engine.send(EngineCommand::SetPlaybackMode(initial_playback_mode));

    engine.send(EngineCommand::SetSpectrumConfig(settings.borrow().spectrum));
    {
        let spectrum = settings.borrow().spectrum;
        window.set_spectrum_notes(ModelRc::from(Rc::new(VecModel::from(spectrum_notes(
            spectrum.first_note,
            spectrum.last_note,
        )))));
        settings_window.set_note_names(ModelRc::from(Rc::new(VecModel::from(
            (LOWEST_NOTE..=HIGHEST_NOTE)
                .map(|note| slint::SharedString::from(note_name(note)))
                .collect::<Vec<_>>(),
        ))));
        settings_window.set_spectrum_first_note_index((spectrum.first_note - LOWEST_NOTE) as i32);
        settings_window.set_spectrum_last_note_index((spectrum.last_note - LOWEST_NOTE) as i32);
        settings_window.set_spectrum_a4_hz(spectrum.a4_hz.round() as i32);
    }
    window.set_spectrum_min_db(settings.borrow().spectrum.min_db as i32);
    window.set_spectrum_max_db(settings.borrow().spectrum.max_db as i32);
    {
        let spectrum = settings.borrow().spectrum;
        settings_window.set_spectrum_channels_index(match spectrum.channel_mode {
            engine::SpectrumChannelMode::All => 0,
            engine::SpectrumChannelMode::Left => 1,
            engine::SpectrumChannelMode::Right => 2,
        });
        settings_window.set_spectrum_min_db(spectrum.min_db as i32);
        settings_window.set_spectrum_max_db(spectrum.max_db as i32);
        settings_window.set_spectrum_fft_size_index(
            FFT_SIZES.iter().position(|&size| size == spectrum.fft_size).unwrap_or(1) as i32,
        );
        settings_window.set_spectrum_peaks_enabled(spectrum.peaks_enabled);
        settings_window.set_spectrum_peak_hold_ms(spectrum.peak_hold_ms as i32);
        settings_window.set_spectrum_gravity(spectrum.gravity_db_per_s2 as i32);
        settings_window.set_spectrum_interval_ms(spectrum.interval_ms as i32);
    }

    // The now-playing file for stream overlays (issue #2), kept up to date
    // by the poll tick below.
    let now_playing_file = NowPlayingFile::wire(&settings_window, store.clone(), settings.clone());

    let (lastfm, lastfm_timer) = wire_lastfm(&settings_window, store.clone(), settings.clone());

    // --- Discord Rich Presence setup --------------------------------------
    let presence = Rc::new(PresenceClient::spawn(&settings.borrow()));
    settings_window.set_discord_presence_enabled(settings.borrow().discord_presence_enabled);
    settings_window.set_discord_client_id(settings.borrow().discord_client_id.clone().into());
    settings_window.set_discord_status_text(
        presence_status_label(settings.borrow().discord_presence_enabled, false).into(),
    );

    {
        let settings = settings.clone();
        let store = store.clone();
        let presence = presence.clone();
        let settings_window_weak = settings_window.as_weak();
        settings_window.on_discord_presence_toggled(move |enabled| {
            // First time this is turned on with no Client ID set yet, fall
            // back to Openbar5000's own shared application so it works with
            // zero setup -- still a plain editable field afterward.
            if enabled
                && settings.borrow().discord_client_id.is_empty()
                && !DEFAULT_CLIENT_ID.is_empty()
            {
                settings.borrow_mut().discord_client_id = DEFAULT_CLIENT_ID.to_string();
                if let Some(window) = settings_window_weak.upgrade() {
                    window.set_discord_client_id(DEFAULT_CLIENT_ID.into());
                }
            }

            settings.borrow_mut().discord_presence_enabled = enabled;
            settings.borrow().save(&store);
            presence.send(PresenceCommand::Configure {
                enabled,
                client_id: settings.borrow().discord_client_id.clone(),
            });
            if let Some(window) = settings_window_weak.upgrade() {
                window.set_discord_status_text(presence_status_label(enabled, false).into());
            }
        });
    }
    {
        let settings = settings.clone();
        let store = store.clone();
        let presence = presence.clone();
        settings_window.on_discord_client_id_edited(move |client_id| {
            let client_id = client_id.to_string();
            settings.borrow_mut().discord_client_id = client_id.clone();
            settings.borrow().save(&store);
            presence.send(PresenceCommand::Configure {
                enabled: settings.borrow().discord_presence_enabled,
                client_id,
            });
        });
    }

    {
        let settings_window_weak = settings_window.as_weak();
        // What Preferences opened goes with it: the theme editor, the icon
        // preview, a colour being picked.
        let close_children = {
            let theme_editor = theme_editor_window.as_weak();
            let preview = logo_preview_window.as_weak();
            let color_picker = color_picker.clone();
            Rc::new(move || {
                if let Some(editor) = theme_editor.upgrade() {
                    let _ = editor.hide();
                }
                if let Some(preview) = preview.upgrade() {
                    let _ = preview.hide();
                }
                color_picker.close();
            })
        };
        {
            let close_children = close_children.clone();
            settings_window.window().on_close_requested(move || {
                close_children();
                slint::CloseRequestResponse::HideWindow
            });
        }
        settings_window.on_close_clicked(move || {
            close_children();
            if let Some(window) = settings_window_weak.upgrade() {
                if let Err(e) = window.hide() {
                    tracing::warn!("couldn't hide the settings window: {e}");
                }
            }
        });
    }
    {
        let settings_window_weak = settings_window.as_weak();
        let audio_output = audio_output.clone();
        window.on_settings_clicked(move || {
            // Devices may have come and gone since it was last open.
            audio_output.refresh();
            if let Some(window) = settings_window_weak.upgrade() {
                // Advanced frame rates: seen only when opened on purpose.
                window.set_performance_advanced_open(false);
                // Open already, maybe behind the player: to the front.
                crate::platform::show_in_front(window.window());
            }
        });
    }
    // Created here (started at the end of `wire`) so the frame-rate setting
    // can retune it.
    let event_poll_timer = Rc::new(Timer::default());
    settings_window.set_visualization_fps_index(
        FPS_CHOICES
            .iter()
            .position(|&fps| fps == normalize_fps(settings.borrow().visualization_fps))
            .unwrap_or(1) as i32,
    );
    window.set_vinyl_vintage(settings.borrow().vinyl_vintage);
    window.set_focus_tab(crate::queue::focus_tab(&settings.borrow().focus_tab).into());
    {
        let settings = settings.clone();
        let store = store.clone();
        window.on_focus_tab_changed(move |tab| {
            let tab = crate::queue::focus_tab(&tab);
            if settings.borrow().focus_tab != tab {
                settings.borrow_mut().focus_tab = tab.to_string();
                settings.borrow().save(&store);
            }
        });
    }
    crate::lyrics_look::wire(window, &settings_window, settings.clone(), store.clone());
    {
        let settings = settings.clone();
        let store = store.clone();
        let window_weak = window.as_weak();
        window.on_vinyl_vintage_toggled(move || {
            let vintage = !settings.borrow().vinyl_vintage;
            settings.borrow_mut().vinyl_vintage = vintage;
            settings.borrow().save(&store);
            if let Some(window) = window_weak.upgrade() {
                window.set_vinyl_vintage(vintage);
            }
        });
    }
    // Holds the frame rates down while starting and while the system is at
    // its limit (a game running): see `load_guard`.
    let load_guard = Rc::new(crate::load_guard::LoadGuard::new(crate::resources::start(), std::time::Instant::now()));
    load_guard.set_enabled(settings.borrow().dynamic_performance, std::time::Instant::now());
    settings_window.set_dynamic_performance(settings.borrow().dynamic_performance);
    // The frame rates: a preset, or set by hand under Advanced (Custom).
    let apply_rates = {
        let settings = settings.clone();
        let load_guard = load_guard.clone();
        let track_panels = track_panels.clone();
        let window_weak = window.as_weak();
        let settings_window_weak = settings_window.as_weak();
        Rc::new(move || {
            let settings = settings.borrow();
            // (The event poll picks its rate from these at its next tick.)
            if let Some(window) = window_weak.upgrade() {
                let vinyl_fps = load_guard.capped_vinyl(settings.vinyl_fps) as i32;
                if vinyl_fps != window.get_vinyl_fps() {
                    // The record turns by the display's clock at 120 fps,
                    // by `vinyl_clock` below that -- not ticked meanwhile.
                    // Read now, so the record takes over from where it is,
                    // not from a stale reading (a jump to another angle).
                    track_panels.vinyl_clock.tick();
                }
                window.set_vinyl_fps(vinyl_fps);
            }
            if let Some(settings_window) = settings_window_weak.upgrade() {
                show_performance(&settings_window, &settings);
                // What each rate is held at, for now.
                let held = format!(
                    "spectrum & waveform {} fps \u{00b7} vinyl {} fps",
                    load_guard.capped(settings.visualization_fps),
                    load_guard.capped(settings.vinyl_fps)
                );
                settings_window.set_performance_note(
                    match load_guard.hold(&[settings.visualization_fps, settings.vinyl_fps]) {
                        Some(crate::load_guard::Cause::Starting) => format!(
                            "Drawing at {} fps at most while starting up, until the computer shows it has room to spare.",
                            crate::load_guard::START_FPS
                        ),
                        Some(crate::load_guard::Cause::Busy) => format!("The system is busy, so drawing slower for now: {held}."),
                        Some(crate::load_guard::Cause::VeryBusy) => {
                            format!("The system is very busy, so drawing slower still for now: {held}.")
                        }
                        None => String::new(),
                    }
                    .into(),
                );
            }
        })
    };
    apply_rates();
    {
        let settings = settings.clone();
        let store = store.clone();
        let load_guard = load_guard.clone();
        let apply_rates = apply_rates.clone();
        settings_window.on_dynamic_performance_toggled(move |on| {
            settings.borrow_mut().dynamic_performance = on;
            settings.borrow().save(&store);
            load_guard.set_enabled(on, std::time::Instant::now());
            // The note about a limit goes too, if one was in force.
            apply_rates();
        });
    }
    {
        let settings = settings.clone();
        let store = store.clone();
        let apply_rates = apply_rates.clone();
        settings_window.on_performance_preset_chosen(move |index| {
            let Some(&preset) = usize::try_from(index).ok().and_then(|i| PerformancePreset::ALL.get(i)) else {
                return;
            };
            {
                let mut settings = settings.borrow_mut();
                // Custom: the pair last set by hand (none yet: as it is).
                let rates = preset.rates().or(settings.custom_fps);
                if let Some((visualizations, vinyl)) = rates {
                    settings.visualization_fps = visualizations;
                    settings.vinyl_fps = vinyl;
                }
                settings.performance_preset = preset;
                settings.save(&store);
            }
            apply_rates();
        });
    }
    // Set by hand: Custom, remembered -- the one Custom, replaced each time.
    let set_by_hand = {
        let settings = settings.clone();
        let store = store.clone();
        let apply_rates = apply_rates.clone();
        Rc::new(move |change: &dyn Fn(&mut Settings)| {
            {
                let mut settings = settings.borrow_mut();
                let before = (settings.visualization_fps, settings.vinyl_fps);
                change(&mut settings);
                // Picking the rate already set (a drop-down opened and
                // closed) changes nothing: the preset stays as it is.
                if (settings.visualization_fps, settings.vinyl_fps) == before {
                    return;
                }
                settings.performance_preset = PerformancePreset::Custom;
                settings.custom_fps = Some((settings.visualization_fps, settings.vinyl_fps));
                settings.save(&store);
            }
            apply_rates();
        })
    };
    {
        let set_by_hand = set_by_hand.clone();
        settings_window.on_visualization_fps_changed(move |label| {
            let fps = normalize_fps(label.trim_end_matches(" fps").parse().unwrap_or(60));
            set_by_hand(&|settings| settings.visualization_fps = fps);
        });
    }
    {
        settings_window.on_vinyl_fps_changed(move |index| {
            let fps = usize::try_from(index).ok().and_then(|i| VINYL_FPS_CHOICES.get(i)).copied().unwrap_or(45);
            set_by_hand(&|settings| settings.vinyl_fps = fps);
        });
    }

    {
        let settings = settings.clone();
        let store = store.clone();
        let engine = engine.clone();
        settings_window.on_spectrum_channels_changed(move |value| {
            settings.borrow_mut().spectrum.channel_mode = spectrum_channel_from_label(&value);
            settings.borrow().save(&store);
            engine.send(EngineCommand::SetSpectrumConfig(settings.borrow().spectrum));
        });
    }
    {
        let settings = settings.clone();
        let store = store.clone();
        let engine = engine.clone();
        let window_weak = window.as_weak();
        settings_window.on_spectrum_min_db_changed(move |v| {
            if let Some(window) = window_weak.upgrade() {
                window.set_spectrum_min_db(v);
            }
            settings.borrow_mut().spectrum.min_db = v as f32;
            settings.borrow().save(&store);
            engine.send(EngineCommand::SetSpectrumConfig(settings.borrow().spectrum));
        });
    }
    {
        let settings = settings.clone();
        let store = store.clone();
        let engine = engine.clone();
        let window_weak = window.as_weak();
        settings_window.on_spectrum_max_db_changed(move |v| {
            if let Some(window) = window_weak.upgrade() {
                window.set_spectrum_max_db(v);
            }
            settings.borrow_mut().spectrum.max_db = v as f32;
            settings.borrow().save(&store);
            engine.send(EngineCommand::SetSpectrumConfig(settings.borrow().spectrum));
        });
    }
    {
        let settings = settings.clone();
        let store = store.clone();
        let engine = engine.clone();
        let window_weak = window.as_weak();
        let settings_window_weak = settings_window.as_weak();
        settings_window.on_spectrum_note_range_changed(move |first, last| {
            let (Some(mut first), Some(mut last)) = (note_from_name(&first), note_from_name(&last))
            else {
                return;
            };
            // Keep at least two notes, nudging whichever end can move.
            if first >= last {
                if first < HIGHEST_NOTE {
                    last = first + 1;
                } else {
                    first = last - 1;
                }
            }
            if !valid_note_range(first, last) {
                return;
            }
            settings.borrow_mut().spectrum.first_note = first;
            settings.borrow_mut().spectrum.last_note = last;
            settings.borrow().save(&store);
            engine.send(EngineCommand::SetSpectrumConfig(settings.borrow().spectrum));
            if let Some(window) = window_weak.upgrade() {
                window.set_spectrum_notes(ModelRc::from(Rc::new(VecModel::from(spectrum_notes(first, last)))));
            }
            if let Some(settings_window) = settings_window_weak.upgrade() {
                settings_window.set_spectrum_first_note_index((first - LOWEST_NOTE) as i32);
                settings_window.set_spectrum_last_note_index((last - LOWEST_NOTE) as i32);
            }
        });
    }
    {
        let settings = settings.clone();
        let store = store.clone();
        let engine = engine.clone();
        settings_window.on_spectrum_a4_changed(move |hz| {
            settings.borrow_mut().spectrum.a4_hz = (hz as f32).clamp(A4_MIN_HZ, A4_MAX_HZ);
            settings.borrow().save(&store);
            engine.send(EngineCommand::SetSpectrumConfig(settings.borrow().spectrum));
        });
    }
    {
        let settings = settings.clone();
        let store = store.clone();
        let engine = engine.clone();
        settings_window.on_spectrum_fft_size_changed(move |value| {
            let Ok(size) = value.parse::<usize>() else {
                return;
            };
            settings.borrow_mut().spectrum.fft_size = size;
            settings.borrow().save(&store);
            engine.send(EngineCommand::SetSpectrumConfig(settings.borrow().spectrum));
        });
    }
    {
        let settings = settings.clone();
        let store = store.clone();
        let settings_window_weak = settings_window.as_weak();
        let engine = engine.clone();
        settings_window.on_spectrum_peaks_toggled(move |enabled| {
            settings.borrow_mut().spectrum.peaks_enabled = enabled;
            settings.borrow().save(&store);
            if let Some(window) = settings_window_weak.upgrade() {
                window.set_spectrum_peaks_enabled(enabled);
            }
            engine.send(EngineCommand::SetSpectrumConfig(settings.borrow().spectrum));
        });
    }
    {
        let settings = settings.clone();
        let store = store.clone();
        let engine = engine.clone();
        settings_window.on_spectrum_peak_hold_changed(move |v| {
            settings.borrow_mut().spectrum.peak_hold_ms = v as f32;
            settings.borrow().save(&store);
            engine.send(EngineCommand::SetSpectrumConfig(settings.borrow().spectrum));
        });
    }
    {
        let settings = settings.clone();
        let store = store.clone();
        let engine = engine.clone();
        settings_window.on_spectrum_gravity_changed(move |v| {
            settings.borrow_mut().spectrum.gravity_db_per_s2 = v as f32;
            settings.borrow().save(&store);
            engine.send(EngineCommand::SetSpectrumConfig(settings.borrow().spectrum));
        });
    }
    {
        let settings = settings.clone();
        let store = store.clone();
        let engine = engine.clone();
        settings_window.on_spectrum_interval_changed(move |v| {
            settings.borrow_mut().spectrum.interval_ms = v as u32;
            settings.borrow().save(&store);
            engine.send(EngineCommand::SetSpectrumConfig(settings.borrow().spectrum));
        });
    }

    {
        let theme_registry = theme_registry.clone();
        let settings = settings.clone();
        let store = store.clone();
        let themed_windows = themed_windows.clone();
        let settings_window_weak = settings_window.as_weak();
        settings_window.on_theme_row_clicked(move |id| {
            let id = id.to_string();
            let Some(colors) = theme_registry.borrow().find(&id).map(|e| e.colors) else {
                return;
            };
            settings.borrow_mut().theme_id = id.clone();
            settings.borrow().save(&store);

            themed_windows.apply(&colors);
            let Some(settings_window) = settings_window_weak.upgrade()
            else {
                return;
            };
            refresh_theme_list(&settings_window, &theme_registry.borrow(), &id);
        });
    }
    {
        let theme_registry = theme_registry.clone();
        let settings = settings.clone();
        let draft_colors = draft_colors.clone();
        let draft_start = draft_start.clone();
        let draft_name = draft_name.clone();
        let theme_editor_window_weak = theme_editor_window.as_weak();
        settings_window.on_new_theme_clicked(move || {
            let current_id = settings.borrow().theme_id.clone();
            let colors = {
                let registry = theme_registry.borrow();
                registry
                    .find(&current_id)
                    .or_else(|| registry.find("dark"))
                    .map(|entry| entry.colors)
                    .expect("dark builtin theme must exist")
            };
            *draft_colors.borrow_mut() = colors;
            draft_start.set(Some(colors));
            *draft_name.borrow_mut() = String::new();

            let Some(editor) = theme_editor_window_weak.upgrade() else {
                return;
            };
            editor.set_theme_name("".into());
            set_editor_fields(&editor, &colors);
            crate::platform::show_in_front(editor.window());
        });
    }
    {
        let draft_name = draft_name.clone();
        theme_editor_window.on_name_edited(move |value| {
            *draft_name.borrow_mut() = value.to_string();
        });
    }
    {
        let draft_colors = draft_colors.clone();
        let theme_editor_window_weak = theme_editor_window.as_weak();
        theme_editor_window.on_field_edited(move |key, value| {
            let Some(color) = theme::parse_hex_color(&value) else {
                return;
            };
            draft_colors.borrow_mut().set(&key, color);
            if let Some(editor) = theme_editor_window_weak.upgrade() {
                set_editor_swatch(&editor, &key, color);
            }
        });
    }
    {
        // A swatch clicked: the colour picker, which then does what typing
        // the colour's code would.
        let draft_colors = draft_colors.clone();
        let color_picker = color_picker.clone();
        let theme_editor_window_weak = theme_editor_window.as_weak();
        theme_editor_window.on_field_pick(move |key| {
            let Some(color) = draft_colors.borrow().get(&key) else { return };
            let draft_colors = draft_colors.clone();
            let editor_weak = theme_editor_window_weak.clone();
            let picked_key = key.to_string();
            color_picker.open(&format!("{} color", theme_field_label(&key)), color, move |color| {
                draft_colors.borrow_mut().set(&picked_key, color);
                if let Some(editor) = editor_weak.upgrade() {
                    set_editor_swatch(&editor, &picked_key, color);
                    set_editor_value(&editor, &picked_key, theme::color_to_hex(color));
                }
            });
        });
    }
    {
        let draft_colors = draft_colors.clone();
        let theme_editor_window_weak = theme_editor_window.as_weak();
        theme_editor_window.on_field_reset(move |key| {
            let Some(color) = draft_start.get().and_then(|start| start.get(&key)) else {
                return;
            };
            draft_colors.borrow_mut().set(&key, color);
            if let Some(editor) = theme_editor_window_weak.upgrade() {
                set_editor_swatch(&editor, &key, color);
                set_editor_value(&editor, &key, theme::color_to_hex(color));
            }
        });
    }
    {
        // A colour being picked for it goes when it does.
        let color_picker = color_picker.clone();
        theme_editor_window.window().on_close_requested(move || {
            color_picker.close();
            slint::CloseRequestResponse::HideWindow
        });
    }
    {
        let color_picker = color_picker.clone();
        let theme_editor_window_weak = theme_editor_window.as_weak();
        theme_editor_window.on_cancel_clicked(move || {
            color_picker.close();
            if let Some(editor) = theme_editor_window_weak.upgrade() {
                if let Err(e) = editor.hide() {
                    tracing::warn!("couldn't hide the theme editor window: {e}");
                }
            }
        });
    }
    {
        let theme_registry = theme_registry.clone();
        let settings = settings.clone();
        let store = store.clone();
        let draft_colors = draft_colors.clone();
        let draft_name = draft_name.clone();
        let themed_windows = themed_windows.clone();
        let settings_window_weak = settings_window.as_weak();
        let theme_editor_window_weak = theme_editor_window.as_weak();
        theme_editor_window.on_save_clicked(move || {
            let name = draft_name.borrow().trim().to_string();
            if name.is_empty() {
                return;
            }
            let colors = *draft_colors.borrow();
            let new_id = theme_registry
                .borrow_mut()
                .add_custom(&store, &name, colors);
            settings.borrow_mut().theme_id = new_id.clone();
            settings.borrow().save(&store);

            themed_windows.apply(&colors);
            let (Some(settings_window), Some(editor)) =
                (settings_window_weak.upgrade(), theme_editor_window_weak.upgrade())
            else {
                return;
            };
            refresh_theme_list(&settings_window, &theme_registry.borrow(), &new_id);
            if let Err(e) = editor.hide() {
                tracing::warn!("couldn't hide the theme editor window: {e}");
            }
        });
    }
    {
        let theme_registry = theme_registry.clone();
        let settings = settings.clone();
        let store = store.clone();
        let themed_windows = themed_windows.clone();
        let settings_window_weak = settings_window.as_weak();
        settings_window.on_delete_theme_clicked(move || {
            let current_id = settings.borrow().theme_id.clone();
            let is_custom = theme_registry
                .borrow()
                .find(&current_id)
                .map(|e| e.is_custom)
                .unwrap_or(false);
            if !is_custom {
                return;
            }
            theme_registry
                .borrow_mut()
                .remove_custom(&store, &current_id);

            let fallback_id = "dark".to_string();
            let colors = theme_registry
                .borrow()
                .find(&fallback_id)
                .map(|entry| entry.colors)
                .expect("dark builtin theme must exist");
            settings.borrow_mut().theme_id = fallback_id.clone();
            settings.borrow().save(&store);

            themed_windows.apply(&colors);
            let Some(settings_window) = settings_window_weak.upgrade()
            else {
                return;
            };
            refresh_theme_list(&settings_window, &theme_registry.borrow(), &fallback_id);
        });
    }

    // Themes as CSS files (see `theme_css`).
    {
        let theme_registry = theme_registry.clone();
        let settings = settings.clone();
        let store = store.clone();
        let themed_windows = themed_windows.clone();
        let settings_window_weak = settings_window.as_weak();
        settings_window.on_import_theme_clicked(move || {
            let Some(settings_window) = settings_window_weak.upgrade() else { return };
            let Some(path) = platform::file_dialog_over(settings_window.window())
                .set_title("Import a theme")
                .add_filter("CSS theme", &["css"])
                .pick_file()
            else {
                return;
            };
            let status = |text: String| settings_window.set_theme_status(text.into());
            let too_big = std::fs::metadata(&path).map_or(true, |m| m.len() > crate::theme_css::MAX_FILE_BYTES);
            if too_big {
                status("That file is too big to be a theme.".to_string());
                return;
            }
            let text = match std::fs::read_to_string(&path) {
                Ok(text) => text,
                Err(e) => return status(format!("Couldn\u{2019}t read it: {e}")),
            };
            let current = settings.borrow().theme_id.clone();
            // Colours the file doesn't set stay as the theme in use has them.
            let base = {
                let registry = theme_registry.borrow();
                registry.find(&current).unwrap_or(&registry.entries[0]).colors
            };
            let imported = match crate::theme_css::from_css(&text, &base) {
                Ok(imported) => imported,
                Err(e) => return status(format!("Not imported: {e}.")),
            };
            let name = imported
                .name
                .clone()
                .or_else(|| path.file_stem().map(|s| crate::theme_css::clean_name(&s.to_string_lossy())))
                .filter(|name| !name.is_empty())
                .unwrap_or_else(|| "Imported theme".to_string());
            // One theme to a name: an import never replaces one.
            if theme_registry.borrow().name_taken(&name) {
                status(format!(
                    "Not imported: there's already a theme called \u{201c}{name}\u{201d}. Give it another name in the file (--theme-name), or delete the one there is first."
                ));
                return;
            }
            let id = theme_registry.borrow_mut().add_custom(&store, &name, imported.colors);
            // Kept in the themes folder, written anew from what was read.
            let dir = crate::theme_css::themes_dir();
            let file = dir.join(crate::theme_css::file_name(&name));
            let kept = std::fs::create_dir_all(&dir)
                .and_then(|()| std::fs::write(&file, crate::theme_css::to_css(&name, &imported.colors)));
            if let Err(e) = kept {
                tracing::warn!("couldn't keep the theme in {}: {e}", dir.display());
            }
            settings.borrow_mut().theme_id = id.clone();
            settings.borrow().save(&store);
            themed_windows.apply(&imported.colors);
            refresh_theme_list(&settings_window, &theme_registry.borrow(), &id);
            status(if imported.missing.is_empty() {
                format!("Imported \u{201c}{name}\u{201d}.")
            } else {
                format!(
                    "Imported \u{201c}{name}\u{201d}; it doesn\u{2019}t set {}, so those are from the theme before.",
                    imported.missing.join(", ").to_lowercase()
                )
            });
        });
    }
    {
        let theme_registry = theme_registry.clone();
        let settings = settings.clone();
        let settings_window_weak = settings_window.as_weak();
        settings_window.on_export_theme_clicked(move || {
            let Some(settings_window) = settings_window_weak.upgrade() else { return };
            let current = settings.borrow().theme_id.clone();
            let Some(entry) = theme_registry.borrow().find(&current).cloned() else { return };
            let Some(path) = platform::file_dialog_over(settings_window.window())
                .set_title("Export the theme")
                .add_filter("CSS theme", &["css"])
                .set_file_name(crate::theme_css::file_name(&entry.label))
                .save_file()
            else {
                return;
            };
            let path = if path.extension().is_none() { path.with_extension("css") } else { path };
            let text = match std::fs::write(&path, crate::theme_css::to_css(&entry.label, &entry.colors)) {
                Ok(()) => format!("Exported \u{201c}{}\u{201d}.", entry.label),
                Err(e) => format!("Couldn\u{2019}t export it: {e}"),
            };
            settings_window.set_theme_status(text.into());
        });
    }
    {
        let theme_registry = theme_registry.clone();
        let settings = settings.clone();
        let settings_window_weak = settings_window.as_weak();
        settings_window.on_example_theme_clicked(move || {
            let Some(settings_window) = settings_window_weak.upgrade() else { return };
            // The theme in use, as the colours to start from (the default
            // one, as shown, if the chosen one's plugin is gone).
            let current = settings.borrow().theme_id.clone();
            let entry = {
                let registry = theme_registry.borrow();
                registry.find(&current).or_else(|| registry.find("dark")).cloned()
            };
            let Some(entry) = entry else { return };
            let Some(path) = platform::file_dialog_over(settings_window.window())
                .set_title("Save the example theme")
                .add_filter("CSS theme", &["css"])
                .set_file_name("example.css")
                .save_file()
            else {
                return;
            };
            let path = if path.extension().is_none() { path.with_extension("css") } else { path };
            let text = match std::fs::write(&path, crate::theme_css::example_css("My Theme", &entry.colors)) {
                Ok(()) => "Saved the example: open it in a text editor, change the colours, then Import CSS.".to_string(),
                Err(e) => format!("Couldn\u{2019}t save it: {e}"),
            };
            settings_window.set_theme_status(text.into());
        });
    }
    settings_window.on_themes_folder_clicked(|| platform::open_folder(&crate::theme_css::themes_dir()));

    {
        let window_weak = window.as_weak();
        let settings_window_weak = settings_window.as_weak();
        let skins = Rc::downgrade(&skins);
        settings_window.on_edit_layout_clicked(move || {
            // Closed as by its Close button (what it opened goes too).
            if let Some(settings_window) = settings_window_weak.upgrade() {
                settings_window.invoke_close_clicked();
            }
            // The layout is the classic window's: from a skin, back to it.
            if let Some(skins) = skins.upgrade().filter(|skins| skins.showing().is_some()) {
                skins.back_to_classic();
            }
            if let Some(window) = window_weak.upgrade() {
                if !window.get_layout_editing() {
                    window.invoke_layout_edit_toggled();
                }
                raise(window.window());
            }
        });
    }

    window.on_exit_clicked(|| {
        let _ = slint::quit_event_loop();
    });
    // Closing the main window ends the app, as Exit does, and takes every
    // other window with it: Slint only stops once the last window is
    // closed, so a dialog left open (Preferences, Properties, ...) would
    // otherwise keep the app running -- and playing -- without its window.
    window.window().on_close_requested(|| {
        let _ = slint::quit_event_loop();
        slint::CloseRequestResponse::HideWindow
    });

    {
        let window_weak = window.as_weak();
        let engine = engine.clone();
        let playlists = playlists.clone();
        window.on_open_files_clicked(move || {
            let Some(paths) = rfd::FileDialog::new()
                .add_filter("Audio", &engine::openable_extensions())
                .pick_files()
            else {
                return;
            };
            let count = paths.len();
            // Into a named playlist, where they're kept (issue #37).
            playlists.leave_library();
            engine.send(EngineCommand::LoadPlaylist(paths));
            if let Some(window) = window_weak.upgrade() {
                window.set_status_text("Loading playlist\u{2026}".into());
                show_loading(&window, "Loading playlist\u{2026}", 0, count);
            }
        });
    }

    {
        let window_weak = window.as_weak();
        let playlists = playlists.clone();
        let notice = notice.clone();
        window.on_import_playlist_clicked(move || {
            let Some(window) = window_weak.upgrade() else { return };
            let Some(path) = platform::file_dialog_over(window.window())
                .set_title("Import a playlist")
                .add_filter("Playlists", engine::PLAYLIST_FILE_EXTENSIONS)
                .pick_file()
            else {
                return;
            };
            match playlists.import(&path) {
                Ok(said) | Err(said) => notice.show(said),
            }
        });
    }

    {
        let window_weak = window.as_weak();
        let playlist_view_state = playlist_view_state.clone();
        let notice = notice.clone();
        window.on_export_playlist_clicked(move || {
            let Some(window) = window_weak.upgrade() else { return };
            // What's shown: a named playlist, or the library's songs.
            let tracks = playlist_view_state.borrow().tracks.clone();
            if tracks.is_empty() {
                notice.show("Nothing to export: the playlist is empty.");
                return;
            }
            let Some(path) = platform::file_dialog_over(window.window())
                .set_title("Export the playlist")
                .set_file_name(crate::playlists::export_file_name(&window.get_playlist_name()))
                .add_filter("M3U playlist", &["m3u8", "m3u"])
                .add_filter("PLS playlist", &["pls"])
                .save_file()
            else {
                return;
            };
            match crate::playlists::export(&path, &tracks) {
                Ok(said) | Err(said) => notice.show(said),
            }
        });
    }

    {
        let window_weak = window.as_weak();
        let engine = engine.clone();
        let playlists = playlists.clone();
        window.on_open_folder_clicked(move || {
            let Some(dir) = rfd::FileDialog::new().pick_folder() else {
                return;
            };
            playlists.leave_library();
            // Scanned on the engine thread: a big (or network) folder would
            // otherwise freeze the window while it's walked.
            engine.send(EngineCommand::LoadFolder(dir));
            if let Some(window) = window_weak.upgrade() {
                window.set_status_text("Loading playlist\u{2026}".into());
                // No total until the folder has been searched.
                show_loading(&window, "Scanning folder\u{2026}", 0, 0);
            }
        });
    }

    {
        let engine = engine.clone();
        window.on_clear_playlist_clicked(move || engine.send(EngineCommand::ClearPlaylist));
    }

    {
        let current_track = current_track.clone();
        let properties_editor = properties_editor.clone();
        let playlist_view_state = playlist_view_state.clone();
        window.on_properties_clicked(move || {
            let Some(track) = current_track.borrow().clone() else {
                return;
            };
            let state = playlist_view_state.borrow();
            let index = state.current_index.filter(|&i| state.tracks.get(i).is_some_and(|t| t.path == track.path));
            let record_albums = record_for(&state, index, &track).style_keys;
            drop(state);
            properties_editor.open(vec![properties_track(&track, record_albums)]);
        });
    }
    {
        // "Customize Vinyl…" on the vinyl panel: the playing track's.
        let current_track = current_track.clone();
        let properties_editor = properties_editor.clone();
        let playlist_view_state = playlist_view_state.clone();
        window.on_vinyl_customize_clicked(move || {
            let Some(track) = current_track.borrow().clone() else {
                return;
            };
            let state = playlist_view_state.borrow();
            let record_albums = record_for(&state, state.current_index, &track).style_keys;
            drop(state);
            properties_editor.open_vinyl(vec![properties_track(&track, record_albums)]);
        });
    }
    {
        // "Customize Vinyl…" on a playlist row: that track's (or the
        // selection's, if it's in it).
        let playlist_view_state = playlist_view_state.clone();
        let properties_editor = properties_editor.clone();
        window.on_row_vinyl_clicked(move |index| {
            let tracks = properties_tracks(&playlist_view_state.borrow(), index as usize);
            properties_editor.open_vinyl(tracks);
        });
    }

    let replaygain = crate::replaygain_tags::ReplayGainWriter::new(notice.clone(), engine.clone());
    let converter = crate::converter::Converter::new(notice.clone());
    {
        // The selection, if the clicked track is in it; into a folder
        // asked for.
        let playlist_view_state = playlist_view_state.clone();
        let converter = converter.clone();
        let window_weak = window.as_weak();
        window.on_row_convert_clicked(move |index, format| {
            let (Some(format), Some(window)) = (engine::OutputFormat::from_name(&format), window_weak.upgrade()) else { return };
            let songs = selected_track_paths(&playlist_view_state.borrow(), index as usize);
            let mut dialog = platform::file_dialog_over(window.window()).set_title(format!("Convert to {} into", format.label()));
            if let Some(folder) = converter.suggested_folder(&songs) {
                dialog = dialog.set_directory(folder);
            }
            if let Some(folder) = dialog.pick_folder() {
                converter.start(format, songs, folder);
            }
        });
    }
    {
        // The selection, if the clicked track is in it.
        let playlist_view_state = playlist_view_state.clone();
        let replaygain = replaygain.clone();
        window.on_row_replaygain_clicked(move |index, scan| {
            let Some(scan) = crate::replaygain_tags::Scan::from_name(&scan) else { return };
            let tracks = {
                let state = playlist_view_state.borrow();
                state.targets(index as usize).iter().filter_map(|&i| state.tracks.get(i).cloned()).collect::<Vec<_>>()
            };
            replaygain.start(scan, &tracks);
        });
    }
    {
        // The selection, if the clicked track is in it (issue #34).
        let playlist_view_state = playlist_view_state.clone();
        let properties_editor = properties_editor.clone();
        window.on_row_properties_clicked(move |index| {
            let tracks = properties_tracks(&playlist_view_state.borrow(), index as usize);
            properties_editor.open(tracks);
        });
    }

    {
        let playlist_view_state = playlist_view_state.clone();
        window.on_row_open_folder_clicked(move |index| {
            if let Some(track) = playlist_view_state.borrow().tracks.get(index as usize) {
                // A CUE sheet's song: the sheet.
                platform::reveal_in_file_manager(&engine::track_file(&track.path));
            }
        });
    }

    {
        let engine = engine.clone();
        let playlist_view_state = playlist_view_state.clone();
        window.on_row_remove_clicked(move |index| {
            let targets = playlist_view_state.borrow().targets(index as usize);
            engine.send(EngineCommand::RemoveIndices(targets));
        });
    }

    {
        let playlist_view_state = playlist_view_state.clone();
        let window_weak = window.as_weak();
        window.on_row_copy_clicked(move |index| {
            let paths = selected_paths(&playlist_view_state.borrow(), index as usize);
            if let (false, Some(window)) = (paths.is_empty(), window_weak.upgrade()) {
                window.invoke_copy_to_clipboard(paths.into());
            }
        });
    }
    {
        let notice = notice.clone();
        let playlist_view_state = playlist_view_state.clone();
        let window_weak = window.as_weak();
        window.on_row_share_album_clicked(move |index| {
            let Some(window) = window_weak.upgrade() else { return };
            let text = {
                let state = playlist_view_state.borrow();
                crate::playlist_rows::album_share_text(&state.tracks, index as usize, state.smart_grouping)
            };
            if let Some(text) = text {
                window.invoke_copy_to_clipboard(text.into());
                notice.show("Album copied to the clipboard.");
            }
        });
    }
    {
        let playlist_view_state = playlist_view_state.clone();
        let engine = engine.clone();
        let window_weak = window.as_weak();
        window.on_row_cut_clicked(move |index| {
            let Some(window) = window_weak.upgrade() else { return };
            let (paths, targets) = {
                let state = playlist_view_state.borrow();
                (selected_paths(&state, index as usize), state.targets(index as usize))
            };
            if !paths.is_empty() {
                window.invoke_copy_to_clipboard(paths.into());
                engine.send(EngineCommand::RemoveIndices(targets));
            }
        });
    }
    {
        let playlist_view_state = playlist_view_state.clone();
        let playlist_model = playlist_model.clone();
        window.on_row_selected(move |index, range, toggle| {
            let index = index as usize;
            {
                let mut state = playlist_view_state.borrow_mut();
                match (range, toggle, state.anchor) {
                    // Shift: everything from the anchor to here (added to
                    // the selection with Ctrl/Cmd too).
                    (true, _, Some(anchor)) => {
                        if !toggle {
                            state.selected.clear();
                        }
                        state.selected.extend(anchor.min(index)..=anchor.max(index));
                    }
                    // Ctrl/Cmd: in or out.
                    (_, true, _) => {
                        if !state.selected.remove(&index) {
                            state.selected.insert(index);
                        }
                        state.anchor = Some(index);
                    }
                    _ => {
                        state.selected.clear();
                        state.selected.insert(index);
                        state.anchor = Some(index);
                    }
                }
            }
            refresh_playlist_rows(&playlist_model, &playlist_view_state);
        });
    }
    {
        let notice = notice.clone();
        let playlist_view_state = playlist_view_state.clone();
        let engine = engine.clone();
        window.on_row_enqueue_clicked(move |index| {
            let Some(title) = playlist_view_state
                .borrow()
                .tracks
                .get(index as usize)
                .map(|t| t.metadata.title.clone())
            else {
                return;
            };
            engine.send(EngineCommand::EnqueueIndex(index as usize));
            notice.show(format!("Queued: {title}"));
        });
    }
    {
        let notice = notice.clone();
        let playlist_view_state = playlist_view_state.clone();
        let engine = engine.clone();
        window.on_row_play_next_clicked(move |index| {
            let Some(title) = playlist_view_state
                .borrow()
                .tracks
                .get(index as usize)
                .map(|t| t.metadata.title.clone())
            else {
                return;
            };
            engine.send(EngineCommand::EnqueueNext(index as usize));
            notice.show(format!("Plays next: {title}"));
        });
    }
    {
        let playlist_model = playlist_model.clone();
        let playlist_view_state = playlist_view_state.clone();
        window.on_group_toggle_clicked(move |key| {
            {
                let mut state = playlist_view_state.borrow_mut();
                let key = key.to_string();
                if !state.collapsed.remove(&key) {
                    state.collapsed.insert(key);
                }
            }
            refresh_playlist_rows(&playlist_model, &playlist_view_state);
        });
    }
    {
        let playlist_model = playlist_model.clone();
        let playlist_view_state = playlist_view_state.clone();
        window.on_collapse_all_clicked(move || {
            {
                let mut state = playlist_view_state.borrow_mut();
                state.collapsed = all_group_keys(&state.tracks, state.grouping, state.smart_grouping);
            }
            refresh_playlist_rows(&playlist_model, &playlist_view_state);
        });
    }
    {
        let playlist_model = playlist_model.clone();
        let playlist_view_state = playlist_view_state.clone();
        window.on_expand_all_clicked(move || {
            playlist_view_state.borrow_mut().collapsed.clear();
            refresh_playlist_rows(&playlist_model, &playlist_view_state);
        });
    }
    {
        let playlist_model = playlist_model.clone();
        let playlist_view_state = playlist_view_state.clone();
        let settings = settings.clone();
        let store = store.clone();
        let window_weak = window.as_weak();
        let engine = engine.clone();
        window.on_grouping_clicked(move |id| {
            let grouping = PlaylistGrouping::from_str(&id);
            {
                let mut state = playlist_view_state.borrow_mut();
                state.grouping = grouping;
                state.collapsed.clear();
            }
            settings.borrow_mut().playlist_grouping = grouping;
            settings.borrow().save(&store);
            if let Some(window) = window_weak.upgrade() {
                window.set_playlist_grouping(grouping.as_str().into());
            }
            refresh_playlist_rows(&playlist_model, &playlist_view_state);
            // Smart grouping gathers by the new grouping's groups.
            let state = playlist_view_state.borrow();
            if state.smart_grouping && settings.borrow().playlist_sort == SortMode::Manual {
                if let Some(order) = smart_order(&state.tracks, grouping) {
                    engine.send(EngineCommand::ReorderPlaylist(order));
                }
            }
        });
    }
    // The Sorting menu's mode, kept applied (see the event poll below).
    let sort_mode = Rc::new(Cell::new(settings.borrow().playlist_sort));
    show_sort_choices(window, sort_mode.get());
    let set_sort_mode = {
        let sort_mode = sort_mode.clone();
        let settings = settings.clone();
        let store = store.clone();
        let window_weak = window.as_weak();
        Rc::new(move |mode: SortMode| {
            sort_mode.set(mode);
            settings.borrow_mut().playlist_sort = mode;
            settings.borrow().save(&store);
            if let Some(window) = window_weak.upgrade() {
                show_sort_choices(&window, mode);
            }
        })
    };
    {
        let playlist_view_state = playlist_view_state.clone();
        let engine = engine.clone();
        let set_sort_mode = set_sort_mode.clone();
        window.on_sort_clicked(move |id| {
            let Some(sort) = PlaylistSort::from_str(&id) else {
                return;
            };
            // A one-off reorder: a kept sort would undo it.
            set_sort_mode(SortMode::Manual);
            let order = sort_order(&playlist_view_state.borrow().tracks, sort);
            engine.send(EngineCommand::ReorderPlaylist(order));
        });
    }
    {
        let playlist_view_state = playlist_view_state.clone();
        let engine = engine.clone();
        window.on_sorting_chosen(move |id| {
            let mode = SortMode::from_str(&id);
            set_sort_mode(mode);
            if let Some(order) = sorted_order(&playlist_view_state.borrow().tracks, mode) {
                engine.send(EngineCommand::ReorderPlaylist(order));
            }
        });
    }
    {
        let playlist_model = playlist_model.clone();
        let playlist_view_state = playlist_view_state.clone();
        let window_weak = window.as_weak();
        window.on_show_now_playing_clicked(move || {
            let Some(window) = window_weak.upgrade() else {
                return;
            };
            {
                let mut state = playlist_view_state.borrow_mut();
                let Some(current) = state.current_index else {
                    return;
                };
                if let Some(key) = group_key_of(&state.tracks, current, state.grouping, state.smart_grouping) {
                    state.collapsed.remove(&key);
                }
            }
            refresh_playlist_rows(&playlist_model, &playlist_view_state);
            if let Some(y) = current_row_offset(&playlist_model) {
                window.invoke_scroll_playlist_to(y);
            }
        });
    }
    {
        let engine = engine.clone();
        window.on_refresh_playlist_clicked(move || engine.send(EngineCommand::RefreshMetadata));
    }

    {
        let playlist_model = playlist_model.clone();
        let playlist_view_state = playlist_view_state.clone();
        window.on_search_edited(move |query| {
            playlist_view_state.borrow_mut().search_query = query.to_string();
            refresh_playlist_rows(&playlist_model, &playlist_view_state);
        });
    }

    {
        // The engine decides, by what it's doing then: the window's
        // `is-playing` is behind it for a moment after each change.
        let engine = engine.clone();
        window.on_play_pause_clicked(move || engine.send(EngineCommand::TogglePlayPause));
    }

    {
        let engine = engine.clone();
        window.on_menu_play_clicked(move || engine.send(EngineCommand::Play));
    }
    {
        let engine = engine.clone();
        window.on_menu_pause_clicked(move || engine.send(EngineCommand::Pause));
    }
    {
        let engine = engine.clone();
        window.on_stop_clicked(move || engine.send(EngineCommand::Stop));
    }
    {
        let engine = engine.clone();
        window.on_next_clicked(move || engine.send(EngineCommand::Next));
    }
    {
        let engine = engine.clone();
        window.on_previous_clicked(move || engine.send(EngineCommand::Previous));
    }
    // The VNL panel's tonearm dragged outwards (right): back to the song's
    // start, or from there to the song before it on the record. Dragged
    // inwards (left): the next song on the record, or with shuffle on, any
    // other one. Never off the record, into another album.
    {
        let engine = engine.clone();
        let track_panels = track_panels.clone();
        let playlist_view_state = playlist_view_state.clone();
        let window_weak = window.as_weak();
        window.on_vinyl_arm_dragged(move |forward| {
            let Some(window) = window_weak.upgrade() else {
                return;
            };
            let shuffle = window.get_shuffle_active();
            let back_to_previous = window.get_position_seconds() < VINYL_BACK_TO_PREVIOUS_WITHIN;
            let song = {
                let record = track_panels.vinyl_record.borrow();
                record.as_ref().and_then(|record| {
                    let place = match (forward, shuffle) {
                        (true, true) => record.random_other(),
                        (true, false) => record.next(),
                        (false, _) if back_to_previous => record.previous(),
                        (false, _) => None,
                    }?;
                    record.playlist_index(place, &playlist_view_state.borrow().tracks)
                })
            };
            match song {
                Some(index) => engine.send(EngineCommand::PlayIndex(index)),
                // Back, at the record's first song or mid-song: its start.
                None if !forward => window.invoke_seek_requested(0.0),
                // On, past the record's last song: it stays where it is.
                None => {}
            }
        });
    }
    {
        let engine = engine.clone();
        let playlist_view_state = playlist_view_state.clone();
        window.on_random_clicked(move || {
            // Only what the playlist shows: a search can hide tracks.
            let among = {
                let state = playlist_view_state.borrow();
                search_results(&state.tracks, &state.search_query)
            };
            engine.send(EngineCommand::PlayRandom { among });
        });
    }
    // OS media keys (registered below), told about seeks here.
    let media_keys: Rc<RefCell<Option<MediaKeys>>> = Rc::new(RefCell::new(None));
    {
        let engine = engine.clone();
        let presence = presence.clone();
        let current_track = current_track.clone();
        let media_keys = media_keys.clone();
        let window_weak = window.as_weak();
        window.on_seek_requested(move |position_seconds| {
            // Not a time at all (from a plugin or a skin, say): no seek.
            // (Checked first: `max` would turn a NaN into 0, the start.)
            let finite = Some(position_seconds).filter(|s| s.is_finite());
            let Some(Ok(position)) = finite.map(|s| Duration::try_from_secs_f32(s.max(0.0))) else {
                tracing::warn!("seek to {position_seconds} s: not a time");
                return;
            };
            engine.send(EngineCommand::Seek(position));
            if let Some(media) = media_keys.borrow_mut().as_mut() {
                media.seeked(position);
            }
            if let (Some(track), Some(window)) =
                (current_track.borrow().clone(), window_weak.upgrade())
            {
                send_presence_for_track(&presence, &track, position, window.get_is_playing());
            }
        });
    }
    {
        // The slider only shows `volume` while it isn't being dragged, so
        // it must be written back here -- otherwise it snaps back to the
        // old value on release (issue #27). Saved once the slider settles.
        let initial = settings.borrow().volume;
        window.set_volume(initial);
        engine.send(EngineCommand::SetVolume(initial));
        let engine = engine.clone();
        let window_weak = window.as_weak();
        let settings = settings.clone();
        let store = store.clone();
        let save_timer = Rc::new(Timer::default());
        // Muted with the speaker icon: the volume to go back to. Not saved,
        // so the next start isn't muted.
        let muted_from: Rc<Cell<Option<f32>>> = Rc::new(Cell::new(None));
        {
            let engine = engine.clone();
            let window_weak = window.as_weak();
            let muted_from = muted_from.clone();
            window.on_volume_mute_clicked(move || {
                let Some(window) = window_weak.upgrade() else { return };
                if let Some(volume) = muted_from.take() {
                    window.invoke_volume_changed(volume);
                } else if window.get_volume() <= 0.0 {
                    // Turned all the way down already: unmuting is turning
                    // it up.
                    window.invoke_volume_changed(0.5);
                } else {
                    muted_from.set(Some(window.get_volume()));
                    window.set_volume_muted(true);
                    window.set_volume(0.0);
                    engine.send(EngineCommand::SetVolume(0.0));
                }
            });
        }
        window.on_volume_changed(move |volume| {
            if volume.is_nan() {
                tracing::warn!("volume set to NaN: ignored");
                return;
            }
            let volume = volume.clamp(0.0, 1.0);
            // Any volume set -- the slider, the media keys -- unmutes.
            muted_from.set(None);
            if let Some(window) = window_weak.upgrade() {
                window.set_volume_muted(false);
                window.set_volume(volume);
            }
            engine.send(EngineCommand::SetVolume(volume));
            settings.borrow_mut().volume = volume;
            let settings = settings.clone();
            let store = store.clone();
            save_timer.start(TimerMode::SingleShot, Duration::from_millis(500), move || {
                settings.borrow().save(&store);
            });
        });
    }
    {
        let engine = engine.clone();
        window.on_row_clicked(move |index| engine.send(EngineCommand::PlayIndex(index as usize)));
    }
    {
        let settings = settings.clone();
        let store = store.clone();
        let engine = engine.clone();
        let window_weak = window.as_weak();
        window.on_shuffle_clicked(move || {
            let Some(window) = window_weak.upgrade() else {
                return;
            };
            // Mutually exclusive with Repeat: turning Shuffle on always
            // turns Repeat off, and clicking it again just goes back to
            // Normal.
            let new_mode = if settings.borrow().playback_mode == PlaybackMode::Shuffle {
                PlaybackMode::Normal
            } else {
                PlaybackMode::Shuffle
            };
            settings.borrow_mut().playback_mode = new_mode;
            settings.borrow().save(&store);
            sync_playback_mode_window(&window, new_mode);
            engine.send(EngineCommand::SetPlaybackMode(new_mode));
        });
    }
    {
        let settings = settings.clone();
        let store = store.clone();
        let engine = engine.clone();
        let window_weak = window.as_weak();
        window.on_loop_clicked(move || {
            let Some(window) = window_weak.upgrade() else {
                return;
            };
            // Three-state cycle, same as Spotify/fb2k/etc.: off -> repeat
            // the whole queue -> repeat just this one track -> off. Any
            // other mode (Normal or Shuffle) starts the cycle over at
            // RepeatAll.
            let new_mode = match settings.borrow().playback_mode {
                PlaybackMode::RepeatAll => PlaybackMode::RepeatOne,
                PlaybackMode::RepeatOne => PlaybackMode::Normal,
                PlaybackMode::Normal | PlaybackMode::Shuffle => PlaybackMode::RepeatAll,
            };
            settings.borrow_mut().playback_mode = new_mode;
            settings.borrow().save(&store);
            sync_playback_mode_window(&window, new_mode);
            engine.send(EngineCommand::SetPlaybackMode(new_mode));
        });
    }

    {
        let settings = settings.clone();
        let store = store.clone();
        let engine = engine.clone();
        let window_weak = window.as_weak();
        window.on_shuffle_albums_toggled(move || {
            let Some(window) = window_weak.upgrade() else {
                return;
            };
            let albums = !settings.borrow().shuffle_albums;
            settings.borrow_mut().shuffle_albums = albums;
            settings.borrow().save(&store);
            window.set_shuffle_albums(albums);
            engine.send(EngineCommand::SetShuffleAlbums(albums));
        });
    }
    // Whether "stop after current" is on: the app's, not the menu item's
    // check (which flips itself, maybe before or after this hears of it).
    // The engine turns it off once playback has stopped.
    let stop_after_current = Rc::new(Cell::new(false));
    {
        let engine = engine.clone();
        let window_weak = window.as_weak();
        let stop_after_current = stop_after_current.clone();
        window.on_stop_after_current_toggled(move || {
            let stop = !stop_after_current.get();
            stop_after_current.set(stop);
            if let Some(window) = window_weak.upgrade() {
                window.set_stop_after_current(stop);
            }
            engine.send(EngineCommand::SetStopAfterCurrent(stop));
        });
    }

    let spectrum = Rc::new(SpectrumDisplay::new(window));
    {
        let spectrum = spectrum.clone();
        window.on_spectrum_plot_changed(move |plot| spectrum.plot_changed(plot));
    }

    // OS media keys (issue #17). Registered once the event loop runs: on
    // Windows it needs the native window, which only exists once shown.
    // On Windows the native window can appear a little after the event loop
    // starts (issue #31): wait for it rather than register without one.
    let media_keys_timer = Rc::new(Timer::default());
    {
        let media_keys = media_keys.clone();
        let window_weak = window.as_weak();
        let attempts = Cell::new(0u32);
        let timer = Rc::downgrade(&media_keys_timer);
        media_keys_timer.start(TimerMode::Repeated, Duration::from_millis(250), move || {
            let Some(window) = window_weak.upgrade() else { return };
            let handle = native_window_handle(window.window());
            attempts.set(attempts.get() + 1);
            let ready = handle.is_some() || !cfg!(windows);
            if ready {
                *media_keys.borrow_mut() = MediaKeys::new(handle);
            } else if attempts.get() < 40 {
                return; // try again in a moment
            } else {
                tracing::warn!("media keys unavailable: the window has no native handle");
            }
            if let Some(timer) = timer.upgrade() {
                timer.stop();
            }
        });
    }

    // Whether frames still reach the screen (see `FrameWatch`).
    let frames = Rc::new(FrameWatch::default());
    report_renderer(window, &settings_window, &properties_editor, frames.clone());
    // Playback statistics (issue #34): a play counts once the song reaches
    // half its length or four minutes, whichever is first -- the usual
    // scrobbling rule -- once per time it's started.
    // The track being listened to, for the play counts and the statistics.
    let listening: Rc<RefCell<Option<Listening>>> = Rc::new(RefCell::new(None));
    let lastfm_for_poll = lastfm.clone();
    let listening_at_quit = (listening.clone(), store.clone(), settings.clone());
    let play_count_store = store.clone();
    let playlists_for_poll = playlists.clone();
    // Which files are in the playlist, to tell additions from reorders.
    let playlist_fingerprint = Cell::new(0u64);
    let audio_output_events = audio_output.clone();
    let stop_after_current_for_poll = stop_after_current.clone();
    let window_weak_for_stop = window.as_weak();
    // Global hotkeys (Preferences > Integrations). Tests never take keys
    // from the desktop they run on.
    #[cfg(not(test))]
    let global_hotkeys = Rc::new(crate::global_hotkeys::GlobalHotkeys::new());
    #[cfg(test)]
    let global_hotkeys = Rc::new(crate::global_hotkeys::GlobalHotkeys::without_system());
    crate::global_hotkeys::wire(&settings_window, &settings, &store, global_hotkeys.clone());
    let hotkeys_for_poll = global_hotkeys.clone();

    // Minimized, entirely covered or on displays that are off, nothing is
    // seen: stop the spectrum's FFT, don't push visualization frames (some
    // Linux window managers still redraw a minimized window's contents,
    // issue #21) or move the position (Windows draws every change even
    // then), and tick only a few times a second -- enough for play counts
    // and media keys. X11, macOS and Windows say so; on Wayland, which
    // doesn't, it shows as frames no longer being drawn (see `FrameWatch`).
    let occluded = Rc::new(Cell::new(false));
    {
        use slint::winit_030::{winit::event::WindowEvent, EventResult, WinitWindowAccessor};
        let occluded = occluded.clone();
        window.window().on_winit_window_event(move |_, event| {
            if let WindowEvent::Occluded(now) = event {
                occluded.set(*now);
            }
            EventResult::Propagate
        });
    }
    let out_of_sight = OutOfSightCheck::default();
    // A skin's window is watched as this one is: its frames, and whether
    // the system says it's covered (each window's own say: one going away
    // may still send it).
    let skin_occluded = Rc::new(RefCell::new(Rc::new(Cell::new(false))));
    {
        let (frames, skin_occluded) = (frames.clone(), skin_occluded.clone());
        skins.on_window(move |skin| {
            let occluded = Rc::new(Cell::new(false));
            *skin_occluded.borrow_mut() = occluded.clone();
            watch_skin_window(skin.window(), frames.clone(), occluded);
        });
    }
    let skins_for_poll = skins.clone();
    let display_power = DisplayPower::watch();
    // What the engine was last told, so it's only told about changes.
    let spectrum_requested = Cell::new(None);
    let poll_timer = event_poll_timer.clone();
    let plugins_for_poll = plugins.clone();
    let queue_for_poll = queue.clone();

    let clock = engine.clock().clone();
    let shown_position = Cell::new(Duration::ZERO);
    // When the visualizations are next due: the poll may tick faster, for
    // the vinyl (see the poll below).
    let next_visualization_tick: Cell<Option<std::time::Instant>> = Cell::new(None);
    let playback_state = Cell::new(PlaybackState::Stopped);

    let window_weak = window.as_weak();
    let settings_window_weak = settings_window.as_weak();
    let initial_poll_interval = poll_interval(settings.borrow().visualization_fps);
    let apply_rates = apply_rates.clone();
    let engine_for_control = engine.clone();
    event_poll_timer.start(TimerMode::Repeated, initial_poll_interval, move || {
        let Some(window) = window_weak.upgrade() else {
            return;
        };
        let chosen_rates = {
            let settings = settings.borrow();
            [settings.visualization_fps, settings.vinyl_fps]
        };
        // The screen's refresh rate, read with each load sample: no rate
        // goes above it (frames past it are never shown).
        let refresh = || {
            use slint::winit_030::WinitWindowAccessor;
            let millihertz = window.window().with_winit_window(|winit| winit.current_monitor()?.refresh_rate_millihertz());
            crate::load_guard::refresh_rate(millihertz.flatten())
        };
        if load_guard.evaluate(std::time::Instant::now(), &chosen_rates, refresh) {
            apply_rates();
        }
        // Spectrum updates can arrive several per tick; only the newest is
        // worth drawing.
        let mut latest_spectrum = None;
        let mut playlist_changed = false;
        // The queue's rows are built once, after every event is in.
        let mut queue_changed = false;
        while let Some(event) = engine.try_recv_event() {
            match event {
                EngineEvent::SpectrumUpdate { bars, peaks } => latest_spectrum = Some((bars, peaks)),
                EngineEvent::QueueUpdated { queued, upcoming } => {
                    queue_for_poll.set_state(queued, upcoming);
                    queue_changed = true;
                }
                EngineEvent::OutputDeviceChanged { name, fallback } => {
                    audio_output_events.device_changed(&name, fallback);
                }
                EngineEvent::StopAfterCurrentChanged(stop) => {
                    stop_after_current_for_poll.set(stop);
                    if let Some(window) = window_weak_for_stop.upgrade() {
                        window.set_stop_after_current(stop);
                    }
                }
                event => {
                    playlist_changed |= matches!(event, EngineEvent::PlaylistUpdated { .. });
                    queue_changed |= matches!(
                        event,
                        EngineEvent::PlaylistUpdated { .. } | EngineEvent::TrackChanged { .. } | EngineEvent::PlaybackStateChanged(_)
                    );
                    if let EngineEvent::PlaybackStateChanged(state) = event {
                        playback_state.set(state);
                    }
                    plugins_for_poll.engine_event(&event);
                    if let EngineEvent::TrackChanged { track, .. } = &event {
                        if let Some(previous) = listening.borrow_mut().take() {
                            previous.finish(&play_count_store);
                        }
                        let now = Listening::new(track);
                        lastfm_for_poll.now_playing(now.scrobble.clone());
                        *listening.borrow_mut() = Some(now);
                    }
                    if let Some(media) = media_keys.borrow_mut().as_mut() {
                        match &event {
                            EngineEvent::TrackChanged { track, .. } => media.set_track(track),
                            EngineEvent::PlaybackStateChanged(state) => media.set_state(*state, clock.position()),
                            _ => {}
                        }
                    }
                    apply_event(
                        &window,
                        &playlist_model,
                        &playlist_view_state,
                        &current_track,
                        &store,
                        &presence,
                        &track_panels,
                        &clock,
                        &playlists_for_poll,
                        event,
                    );
                }
            }
        }
        // The playing track's record follows the playlist: the rest of its
        // album added or removed, tags refreshed, smart grouping switched.
        let record_stale = std::mem::take(&mut playlist_view_state.borrow_mut().record_stale);
        if playlist_changed || record_stale {
            if let Some(track) = current_track.borrow().as_ref() {
                let state = playlist_view_state.borrow();
                let index = state.current_index.filter(|&i| state.tracks.get(i).is_some_and(|t| t.path == track.path));
                let record = record_for(&state, index, track);
                // Its tags as the playlist has them now (refreshed after
                // Properties saved them, say): the album may be renamed.
                let album = index.and_then(|i| state.tracks.get(i)).map(vinyl_style_key);
                drop(state);
                track_panels.refresh_record(&window, record);
                if let Some(album) = album {
                    track_panels.refresh_style_album(&window, album);
                }
            }
        }
        if queue_changed {
            let mut state = playlist_view_state.borrow_mut();
            let state = &mut *state;
            // Stopped: nothing is playing, though the track stays loaded.
            let current = current_track.borrow();
            let current = current.as_ref().filter(|_| playback_state.get() != PlaybackState::Stopped);
            queue_for_poll.refresh(&window, &state.tracks, current, &mut state.covers, &window.get_playlist_name());
        }
        // Tracks added or loaded: put them where the kept sort says. The
        // reorder comes back as one more update, already in order.
        if playlist_changed {
            // Item counts in the playlist menu and manager.
            playlists_for_poll.refresh();
            let state = playlist_view_state.borrow();
            // Smart grouping gathers albums when tracks come or go -- not
            // after a reorder the user asked for (e.g. Randomize).
            let mut paths: Vec<&std::path::Path> = state.tracks.iter().map(|t| t.path.as_path()).collect();
            paths.sort_unstable();
            let fingerprint = {
                use std::hash::{Hash, Hasher};
                let mut hasher = std::collections::hash_map::DefaultHasher::new();
                paths.hash(&mut hasher);
                hasher.finish()
            };
            let tracks_changed = playlist_fingerprint.replace(fingerprint) != fingerprint;
            let order = if sort_mode.get() != SortMode::Manual {
                sorted_order(&state.tracks, sort_mode.get())
            } else if state.smart_grouping && !state.list_view && tracks_changed {
                smart_order(&state.tracks, state.grouping)
            } else {
                None
            };
            if let Some(order) = order {
                engine.send(EngineCommand::ReorderPlaylist(order));
            }
        }
        // Read when it's drawn: the playback thread doesn't wake for it.
        let position = clock.position();
        now_playing_file.update(&now_playing_file::NowPlaying {
            track: current_track.borrow().as_ref(),
            state: playback_state.get(),
            elapsed: position,
        });
        if let Some(listening) = listening.borrow_mut().as_mut() {
            if listening.tick(position, playback_state.get() == PlaybackState::Playing, &play_count_store) {
                // Counted here: sent to Last.fm too, if connected.
                lastfm_for_poll.played(listening.scrobble.clone());
            }
        }
        // Not shown while the system says it can't be seen, and shown as
        // soon as it can. (A window starved of frames still is: that keeps a
        // frame asked for, which a Wayland compositor answers once the
        // window is in sight again.)
        //
        // With a skin showing, the classic window is hidden: what counts is
        // the skin's window, which shows the position and lyric line (set
        // here, and passed on to it) but none of the classic panels.
        let skin = skins_for_poll.window().and_then(|skin| skin.upgrade());
        let unseen = match &skin {
            Some(skin) => skin_occluded.borrow().get() || out_of_sight.get(skin.window()),
            None => occluded.get() || out_of_sight.get(window.window()),
        } || display_power.is_off();
        if skin.is_some() {
            skins_for_poll.set_in_sight(!unseen);
        }
        // The VNL panel's record, below the display's own rate, turns by
        // this tick too (see `VinylClock`): it then comes at the higher of
        // the two rates, and the visualizations update only at theirs --
        // one rhythm, so their frames and the record's are the same frames.
        let (visualization_fps, vinyl_fps) = {
            let settings = settings.borrow();
            (load_guard.capped(settings.visualization_fps), load_guard.capped_vinyl(settings.vinyl_fps))
        };
        // The focus view covers the panels (they aren't drawn under it):
        // only what it shows itself counts as on screen.
        let focus_open = window.get_focus_open();
        let classic = skin.is_none();
        let panel_shown = |kind: &str| classic && !focus_open && window.get_panel_slots().iter().any(|slot| slot.kind == kind);
        let vinyl_shown = panel_shown("vinyl") || (classic && focus_open && window.get_focus_tab() == "vinyl");
        let vinyl_ticks = vinyl_fps < 120 && playback_state.get() == PlaybackState::Playing && vinyl_shown;
        let tick_fps = if vinyl_ticks { visualization_fps.max(vinyl_fps) } else { visualization_fps };
        let now = std::time::Instant::now();
        // Half a tick early still counts: the tick after would be later.
        let visualizations_due = next_visualization_tick.get().is_none_or(|due| now + tick_interval(tick_fps) / 2 >= due);
        if visualizations_due {
            // Due again an interval after it was due, not after now: on
            // average at their rate, even where the ticks don't divide into
            // it (30 fps on 45 fps ticks: two of every three). Not from
            // further back than an interval ago, after a stall.
            let interval = poll_interval(visualization_fps);
            let floor = now.checked_sub(interval).unwrap_or(now);
            let from = next_visualization_tick.get().map_or(now, |due| due.max(floor));
            next_visualization_tick.set(Some(from + interval));
        }
        if vinyl_ticks && !unseen {
            track_panels.vinyl_clock.tick();
        }
        if visualizations_due && !unseen && position != shown_position.replace(position) {
            apply_position(&window, &track_panels, position, clock.duration());
            frames.changed();
        }
        if frames.take_probe() {
            match &skin {
                Some(skin) => skin.window().request_redraw(),
                None => window.window().request_redraw(),
            }
        }
        let hidden = unseen || frames.starved();
        let spectrum_shown = settings.borrow().show_visualizations && panel_shown("spectrum");
        let want_spectrum = spectrum_shown && !hidden;
        if spectrum_requested.replace(Some(want_spectrum)) != Some(want_spectrum) {
            engine.send(EngineCommand::SetSpectrumEnabled(want_spectrum));
        }
        let interval = if hidden { HIDDEN_POLL_INTERVAL } else { tick_interval(tick_fps) };
        if poll_timer.interval() != interval {
            poll_timer.set_interval(interval);
        }
        if let Some((bars, peaks)) = latest_spectrum.filter(|_| !hidden && visualizations_due) {
            spectrum.show(bars, peaks);
        }
        track_panels.poll(&window);
        lyrics_editor.poll(&window, &track_panels, position);
        let mut actions: Vec<MediaAction> = media_keys
            .borrow()
            .as_ref()
            .map(|media| std::iter::from_fn(|| media.try_recv()).collect())
            .unwrap_or_default();
        actions.extend(std::iter::from_fn(|| hotkeys_for_poll.try_recv()));
        for action in actions {
            let shown = skin.as_ref().map_or(window.window(), |skin| skin.window());
            apply_media_action(&window, shown, &clock, action);
        }
        while let Some(event) = presence.try_recv_event() {
            if let Some(settings_window) = settings_window_weak.upgrade() {
                let enabled = settings.borrow().discord_presence_enabled;
                let connected = event == PresenceEvent::Connected;
                settings_window
                    .set_discord_status_text(presence_status_label(enabled, connected).into());
            }
        }
    });

    // Right-click menus drawn by Slint instead of the OS: a native context
    // menu on macOS/Windows runs its own modal loop, freezing the spectrum,
    // seekbar and every other timer while it's open. Slint reads this switch
    // when a menu opens, but decides native-or-not for the top menu bar
    // once, when it's first built -- so setting it after the window is up
    // keeps the native menu bar (and macOS's app menu) as it is.
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    Timer::single_shot(Duration::from_secs(1), || {
        if std::env::var_os("SLINT_NO_MUDA").is_none() {
            std::env::set_var("SLINT_NO_MUDA", "1");
        }
    });

    UiHandles {
        skins,
        queue: queue.clone(),
        lastfm,
        lastfm_timer,
        event_poll_timer,
        properties_window,
        about_window,
        settings_window,
        theme_editor_window,
        lyrics_editor_window,
        equalizer,
        media_library,
        audio_output,
        logo_timer,
        logo_preview_window,
        stats_window,
        docs_window,
        _docs: docs,
        main_window: window.as_weak(),
        engine: engine_for_control,
        plugins,
        playlist_manager_window,
        playlists,
        media_keys_timer,
        properties_editor,
        replaygain,
        converter,
        global_hotkeys,
        listening: listening_at_quit.0,
        store: listening_at_quit.1,
        settings: listening_at_quit.2,
    }
}

/// The sleep timer (Playback > Sleep Timer...; see `crate::sleep_timer`):
/// its dialog, and the timer that fades the music out and pauses it.
/// Rename by Tags: a song's right-click opens the "rename" overlay for the
/// songs chosen; its pattern previewed as it's typed, then the files
/// renamed and everything kept about them following (see `rename_files`).
fn wire_rename(
    window: &MainWindow,
    engine: &Rc<PlaybackEngine>,
    store: &Rc<Store>,
    settings: &Rc<RefCell<Settings>>,
    playlist_view_state: &Rc<RefCell<PlaylistViewState>>,
    show_overlay: &Rc<dyn Fn(&'static str)>,
    notice: &Rc<StatusNotice>,
) {
    use crate::rename_files;
    /// Lines of the preview.
    const PREVIEW: usize = 6;
    let chosen: Rc<RefCell<Vec<engine::Track>>> = Rc::default();
    window.set_rename_fields(rename_files::FIELDS.into());
    {
        let (chosen, settings, state, show_overlay) =
            (chosen.clone(), settings.clone(), playlist_view_state.clone(), show_overlay.clone());
        let window_weak = window.as_weak();
        window.on_row_rename_clicked(move |index| {
            let Some(window) = window_weak.upgrade() else { return };
            let tracks: Vec<engine::Track> = {
                let state = state.borrow();
                state.targets(index as usize).iter().filter_map(|&i| state.tracks.get(i).cloned()).collect()
            };
            if tracks.is_empty() {
                return;
            }
            let pattern = settings.borrow().rename_pattern.clone();
            window.set_rename_heading(
                if tracks.len() == 1 { "Rename 1 file by its tags".to_string() } else { format!("Rename {} files by their tags", tracks.len()) }
                    .into(),
            );
            window.set_rename_preview(rename_files::preview(&pattern, &tracks, PREVIEW).into());
            window.set_rename_pattern(pattern.into());
            *chosen.borrow_mut() = tracks;
            show_overlay("rename");
        });
    }
    {
        let chosen = chosen.clone();
        let window_weak = window.as_weak();
        window.on_rename_pattern_edited(move |pattern| {
            if let Some(window) = window_weak.upgrade() {
                window.set_rename_preview(rename_files::preview(&pattern, &chosen.borrow(), PREVIEW).into());
            }
        });
    }
    {
        let (engine, store, settings, notice) = (engine.clone(), store.clone(), settings.clone(), notice.clone());
        let window_weak = window.as_weak();
        window.on_rename_confirmed(move |pattern| {
            let Some(window) = window_weak.upgrade() else { return };
            // A pattern that doesn't read: said in the preview, the overlay
            // left open to fix it.
            if let Some(track) = chosen.borrow().first() {
                if let Err(e) = rename_files::format(&pattern, &track.metadata, &track.path) {
                    window.set_rename_preview(format!("The pattern doesn't read: {e}.").into());
                    return;
                }
            }
            let done = rename_files::rename(&pattern, &chosen.take());
            if !done.moved.is_empty() {
                store.rename_paths(&done.moved);
                engine.send(EngineCommand::RenameFiles(done.moved.clone()));
                // The library's songs under their new names now, not once
                // the folder watcher notices (or ever, where it can't watch).
                window.invoke_library_rescan_clicked();
            }
            for (path, e) in &done.failed {
                tracing::warn!("{} not renamed: {e}", path.display());
            }
            settings.borrow_mut().rename_pattern = pattern.to_string();
            settings.borrow().save(&store);
            notice.show(rename_files::summary(&done));
            window.invoke_modal_closed("rename".into());
        });
    }
}

fn wire_sleep_timer(window: &MainWindow, engine: &Rc<PlaybackEngine>, show_overlay: &Rc<dyn Fn(&'static str)>, notice: &Rc<StatusNotice>) {
    use crate::sleep_timer::{describe, SleepTimer, Tick};
    /// How often it's ticked while it waits: for the time left shown.
    const WAITING_TICK: Duration = Duration::from_secs(1);
    /// How often while it fades: often enough to sound smooth.
    const FADING_TICK: Duration = Duration::from_millis(50);

    let sleep = Rc::new(RefCell::new(SleepTimer::default()));
    let ticker = Rc::new(Timer::default());
    // The minutes last set, for the dialog to start at next time.
    let last_minutes = Rc::new(Cell::new(30));
    // The volume to play at: the window's, which the fade never changes
    // (it scales what the engine plays), so it's there to go back to.
    let restore_volume = {
        let engine = engine.clone();
        let window_weak = window.as_weak();
        move || {
            if let Some(window) = window_weak.upgrade() {
                engine.send(EngineCommand::SetVolume(window.get_volume()));
            }
        }
    };
    let tick: Rc<dyn Fn()> = {
        let sleep = sleep.clone();
        let engine = engine.clone();
        let notice = notice.clone();
        let window_weak = window.as_weak();
        let ticker = Rc::downgrade(&ticker);
        let restore_volume = restore_volume.clone();
        Rc::new(move || {
            let Some(window) = window_weak.upgrade() else { return };
            let now = std::time::Instant::now();
            match sleep.borrow_mut().tick(now, window.get_is_playing()) {
                Tick::Off => {
                    if let Some(ticker) = ticker.upgrade() {
                        ticker.stop();
                    }
                }
                Tick::Waiting(_) => {}
                Tick::Fade(gain) => {
                    engine.send(EngineCommand::SetVolume(window.get_volume() * gain));
                    if let Some(ticker) = ticker.upgrade() {
                        if ticker.interval() != FADING_TICK {
                            ticker.set_interval(FADING_TICK);
                        }
                    }
                }
                Tick::Done => {
                    // (Paused by hand meanwhile: nothing to pause, and the
                    // notice doesn't claim it did.)
                    let paused = window.get_is_playing();
                    if paused {
                        window.invoke_menu_pause_clicked();
                    }
                    // After the pause: the next song starts at the volume set.
                    restore_volume();
                    if let Some(ticker) = ticker.upgrade() {
                        ticker.stop();
                    }
                    if paused {
                        tracing::info!("sleep timer: paused");
                        notice.show("Sleep timer: paused. Good night.");
                    } else {
                        tracing::info!("sleep timer: ended, nothing playing");
                        notice.show("Sleep timer ended.");
                    }
                }
            }
            window.set_sleep_timer_left(sleep.borrow().remaining(now).map(describe).unwrap_or_default().into());
        })
    };
    {
        let window_weak = window.as_weak();
        let show_overlay = show_overlay.clone();
        let last_minutes = last_minutes.clone();
        window.on_sleep_timer_clicked(move || {
            if let Some(window) = window_weak.upgrade() {
                window.set_sleep_timer_minutes(last_minutes.get());
            }
            show_overlay("sleep-timer");
        });
    }
    {
        let sleep = sleep.clone();
        let ticker = ticker.clone();
        let notice = notice.clone();
        let restore_volume = restore_volume.clone();
        window.on_sleep_timer_started(move |minutes| {
            let max_minutes = (crate::sleep_timer::MAX.as_secs() / 60) as i32;
            let minutes = minutes.clamp(1, max_minutes);
            last_minutes.set(minutes);
            let now = std::time::Instant::now();
            // Set again mid-fade: back to the volume set, then the new wait.
            if sleep.borrow_mut().cancel() {
                restore_volume();
            }
            sleep.borrow_mut().set(Duration::from_secs(minutes as u64 * 60), now);
            let tick_now = tick.clone();
            ticker.start(TimerMode::Repeated, WAITING_TICK, move || tick_now());
            tick();
            let left = sleep.borrow().remaining(now).map(describe).unwrap_or_default();
            tracing::info!("sleep timer: pausing in {left}");
            notice.show(format!("Sleep timer: pausing in {left}."));
        });
    }
    {
        let window_weak = window.as_weak();
        let notice = notice.clone();
        window.on_sleep_timer_turned_off(move || {
            if sleep.borrow_mut().cancel() {
                restore_volume();
            }
            ticker.stop();
            if let Some(window) = window_weak.upgrade() {
                window.set_sleep_timer_left("".into());
            }
            notice.show("Sleep timer off.");
        });
    }
}

/// Shares the year in review's summary card, at `area` in the window, as
/// `how` says: "save" (asks where) or "copy". Says how it went, for under
/// the card ("" when the save was called off).
fn share_review(window: &MainWindow, how: &str, area: crate::share_card::Area) -> String {
    let card = window
        .window()
        .take_snapshot()
        .map_err(|e| e.to_string())
        .and_then(|shot| {
            image::RgbaImage::from_raw(shot.width(), shot.height(), shot.as_bytes().to_vec()).ok_or_else(|| "an odd snapshot".to_string())
        })
        .and_then(|shot| {
            crate::share_card::cut_out(&shot, area, window.window().scale_factor()).ok_or_else(|| "the card isn't in view".to_string())
        });
    let card = match card {
        Ok(card) => card,
        Err(e) => {
            tracing::warn!("couldn't take the year in review's card: {e}");
            return format!("Couldn't take the picture: {e}");
        }
    };
    match how {
        "copy" => match crate::share_card::copy(&card) {
            Ok(()) => "Copied: paste it anywhere.".into(),
            Err(e) => {
                tracing::warn!("couldn't copy the year in review's card: {e}");
                format!("Couldn't copy it: {e}")
            }
        },
        "save" => {
            let mut dialog = platform::file_dialog_over(window.window())
                .set_title("Save the card")
                .add_filter("PNG image", &["png"])
                .set_file_name(crate::share_card::file_name(window.get_year_review().year));
            if let Some(dir) = crate::share_card::downloads_dir() {
                dialog = dialog.set_directory(dir);
            }
            let Some(path) = dialog.save_file() else { return String::new() };
            match crate::share_card::save(&card, &path) {
                Ok(path) => format!("Saved to {}", path.display()),
                Err(e) => {
                    tracing::warn!("couldn't save the year in review's card to {}: {e}", path.display());
                    format!("Couldn't save it: {e}")
                }
            }
        }
        _ => String::new(),
    }
}

/// Shows the playback position (and the length, which a refresh of the
/// track's tags may have changed).
fn apply_position(window: &MainWindow, track_panels: &TrackPanels, position: Duration, duration: Duration) {
    track_panels.position_changed(window, position, duration);
    window.set_position_seconds(position.as_secs_f32());
    window.set_position_text(format_duration(position).into());
    if duration > Duration::ZERO {
        window.set_duration_seconds(duration.as_secs_f32());
        window.set_duration_text(format_duration(duration).into());
    }
    show_remaining(window);
}

/// "-m:ss" left in the track, from the position and length shown. Set from
/// here rather than worked out in Slint from `position-seconds`: that
/// changes every frame, and the text (and the layout around it) would be
/// redone on each one, when it only changes once a second.
fn show_remaining(window: &MainWindow) {
    let left = (window.get_duration_seconds() - window.get_position_seconds()).floor().max(0.0) as u64;
    window.set_remaining_text(format!("-{}:{:02}", left / 60, left % 60).into());
}

/// Plays the VNL panel's record swap: the record on the turntable now (if
/// `had_record`) taken off with its cover and look, then whatever
/// `vinyl-has-record` says put on -- the next record, or none.
fn swap_records(window: &MainWindow, had_record: bool) {
    window.set_vinyl_outgoing_art(if had_record { window.get_album_art() } else { slint::Image::default() });
    window.set_vinyl_outgoing_has_art(had_record && window.get_has_album_art());
    window.set_vinyl_outgoing_marks(window.get_vinyl_track_marks());
    window.set_vinyl_outgoing_color(window.get_vinyl_color());
    window.set_vinyl_outgoing_contrast(window.get_vinyl_contrast());
    window.set_vinyl_outgoing_design(window.get_vinyl_design());
    window.set_vinyl_outgoing_label_kind(window.get_vinyl_label_kind());
    window.set_vinyl_outgoing_label_color(window.get_vinyl_label_color());
    window.set_vinyl_outgoing_label_art(window.get_vinyl_label_art());
    window.set_vinyl_outgoing_clarity(window.get_vinyl_clarity());
    window.set_vinyl_outgoing_label_clarity(window.get_vinyl_label_clarity());
    window.set_vinyl_outgoing_texture(window.get_vinyl_texture());
    window.set_vinyl_swap_has_outgoing(had_record);
    window.set_vinyl_swap_serial(window.get_vinyl_swap_serial().wrapping_add(1));
}

/// The tracks a playlist row's Properties (or "Customize Vinyl…") is for:
/// the selection, if the row is in it, else the row's track.
fn properties_tracks(state: &PlaylistViewState, index: usize) -> Vec<PropertiesTrack> {
    let mut record_albums = None;
    state
        .targets(index)
        .iter()
        .filter_map(|&i| {
            let track = state.tracks.get(i)?;
            // Once for the whole selection, not again for each.
            let albums = record_albums.get_or_insert_with(|| RecordAlbums::new(&state.tracks, state.smart_grouping));
            Some(properties_track(track, albums.of(i, track)))
        })
        .collect()
}

/// `track` for the Properties window, with the albums on its record as
/// the VNL panel has it -- by smart grouping when that's on.
fn properties_track(track: &Track, record_albums: Vec<String>) -> PropertiesTrack {
    PropertiesTrack {
        path: track.path.clone(),
        title: track.metadata.title.clone(),
        vinyl_album: vinyl_style_key(track),
        vinyl_record_albums: record_albums,
    }
}

/// The record `track` is on (the VNL panel's), from the playlist as the UI
/// has it: by its index there -- or, when the engine's index and the UI's
/// playlist are out of step (just reordered), by its file.
fn record_for(state: &PlaylistViewState, index: Option<usize>, track: &Track) -> VinylRecord {
    index
        .filter(|&i| state.tracks.get(i).is_some_and(|t| t.path == track.path))
        .or_else(|| state.tracks.iter().position(|t| t.path == track.path))
        .and_then(|i| vinyl_record(&state.tracks, i, state.smart_grouping))
        .unwrap_or_else(|| VinylRecord::single(track))
}

/// Shows the frame rates in Preferences: the preset, what it sets, and the
/// Advanced choices.
fn show_performance(settings_window: &SettingsWindow, settings: &Settings) {
    let index_of = |choices: &[u32], fps: u32| choices.iter().position(|&c| c == fps).unwrap_or(0) as i32;
    settings_window.set_performance_preset_index(
        PerformancePreset::ALL.iter().position(|&p| p == settings.performance_preset).unwrap_or(2) as i32,
    );
    settings_window.set_visualization_fps_index(index_of(&FPS_CHOICES, settings.visualization_fps));
    settings_window.set_vinyl_fps_index(index_of(&VINYL_FPS_CHOICES, settings.vinyl_fps));
    settings_window.set_performance_summary(
        format!(
            "Spectrum & waveform {} fps \u{00b7} Vinyl {} fps",
            settings.visualization_fps, settings.vinyl_fps
        )
        .into(),
    );
}

/// Turns the VNL panel's record below the display's own frame rate (see
/// `VinylView.clock`): ticked by the event poll at the vinyl's rate while
/// playing, with the real time gone by, as seconds wrapping every whole
/// turn (1.8 s at 33⅓ RPM). At 120 fps and over, the record follows the
/// display's clock itself.
struct VinylClock {
    window: slint::Weak<MainWindow>,
    origin: std::time::Instant,
}

impl VinylClock {
    /// One turn at 33⅓ RPM.
    const TURN: f64 = 1.8;

    fn new(window: &MainWindow) -> Self {
        Self { window: window.as_weak(), origin: std::time::Instant::now() }
    }

    fn tick(&self) {
        if let Some(window) = self.window.upgrade() {
            window.set_vinyl_clock((self.origin.elapsed().as_secs_f64() % Self::TURN) as f32);
        }
    }
}

/// Seconds into a song within which dragging the VNL panel's tonearm back
/// goes to the song before, rather than to this one's start.
const VINYL_BACK_TO_PREVIOUS_WITHIN: f32 = 3.0;

/// UI-thread state for the panel layout (see `crate::layout`).
struct LayoutState {
    /// Size of the panel area, as last reported by Slint.
    area: (f32, f32),
    /// The current layout placed into `area` -- slot/divider indices from
    /// Slint index into this.
    placement: Placement,
    /// Active divider drag and the pointer position it started at.
    drag: Option<(DragStart, f32)>,
    editing: bool,
    panel_drag: Option<PanelDrag>,
    tab_drag: Option<TabDrag>,
    /// What the engine was last told, so it's only told about changes.
    waveform_enabled: Option<bool>,
}

/// How long a track must stay current before the open BIO panel looks its
/// artist up on its own.
const AUTO_LOOKUP_DELAY: Duration = Duration::from_millis(700);

/// Lyrics read from a track's file: (path, lyrics).
type LyricsResult = (PathBuf, Option<String>);

/// A finished artist lookup: (cache key, artist, result).
type ArtistResult = (String, String, Result<Outcome, String>);

/// State behind the panels that describe the current track: album art,
/// the Info table, lyrics and artist information.
struct TrackPanels {
    album_art: AlbumArtLoader,
    /// The record on the VNL panel's turntable and the track's place on
    /// it (see `VinylRecord`); `None` after a stop, when the next record
    /// goes on an empty platter.
    vinyl_record: RefCell<Option<VinylRecord>>,
    /// The playing track's album as its record's look is kept for (see
    /// `vinyl_style`).
    vinyl_style_album: RefCell<String>,
    /// What turns the record below the display's own frame rate.
    vinyl_clock: VinylClock,
    lyrics: RefCell<Option<Lyrics>>,
    lyric_line: Cell<i32>,
    /// The playing track's file, and its lyrics exactly as stored (what
    /// the editor opens).
    track_path: RefCell<Option<PathBuf>>,
    lyrics_text: RefCell<Option<String>>,
    lyrics_results: (crossbeam_channel::Sender<LyricsResult>, crossbeam_channel::Receiver<LyricsResult>),
    store: Rc<Store>,
    settings: Rc<RefCell<Settings>>,
    /// The playing track's artist, if it has one, and its title (which
    /// tells namesakes apart in a lookup).
    artist: RefCell<Option<String>>,
    title: RefCell<String>,
    /// Namesakes offered in the BIO panel for the current artist.
    candidates: RefCell<Vec<Candidate>>,
    /// A namesake list waiting for the user's choice, by cache key -- so
    /// re-opening the tab shows it again without searching again.
    pending_choice: RefCell<Option<(String, Vec<Candidate>)>>,
    /// Whether the BIO panel is on screen: artists are only looked up
    /// online while it is.
    biography_visible: Cell<bool>,
    /// Cache key of the lookup in flight, so it isn't started twice.
    lookup_in_flight: RefCell<Option<String>>,
    /// Bumped when the artist changes; an automatic lookup still waiting
    /// out `AUTO_LOOKUP_DELAY` for an older artist then gives up.
    artist_generation: Arc<AtomicU64>,
    /// Where the BIO panel's "Read more" link goes.
    artist_link: RefCell<Option<String>>,
    artist_results: (crossbeam_channel::Sender<ArtistResult>, crossbeam_channel::Receiver<ArtistResult>),
}

impl TrackPanels {
    fn new(window: &MainWindow, store: Rc<Store>, settings: Rc<RefCell<Settings>>) -> Self {
        Self {
            album_art: AlbumArtLoader::new(window),
            vinyl_record: RefCell::new(None),
            vinyl_style_album: RefCell::new(String::new()),
            vinyl_clock: VinylClock::new(window),
            lyrics: RefCell::new(None),
            lyric_line: Cell::new(-1),
            track_path: RefCell::new(None),
            lyrics_text: RefCell::new(None),
            lyrics_results: crossbeam_channel::unbounded(),
            store,
            settings,
            artist: RefCell::new(None),
            title: RefCell::new(String::new()),
            candidates: RefCell::new(Vec::new()),
            pending_choice: RefCell::new(None),
            biography_visible: Cell::new(false),
            lookup_in_flight: RefCell::new(None),
            artist_generation: Arc::new(AtomicU64::new(0)),
            artist_link: RefCell::new(None),
            artist_results: crossbeam_channel::unbounded(),
        }
    }

    fn track_changed(&self, window: &MainWindow, track: &Track, record: VinylRecord) {
        window.set_now_playing_text(now_playing_text(track).into());
        window.set_track_info(ModelRc::from(Rc::new(VecModel::from(track_info_rows(track)))));
        // Before the new cover is asked for: the old one is still shown.
        self.show_record(window, record);
        *self.vinyl_style_album.borrow_mut() = vinyl_style_key(track);
        *self.track_path.borrow_mut() = Some(track.path.clone());
        self.show_vinyl_style(window);
        self.album_art.show_track(Some(track.path.clone()));
        let artist = track.metadata.artist.trim();
        let artist = (!artist.is_empty()).then(|| artist.to_string());
        self.artist_changed(artist.as_deref());
        *self.artist.borrow_mut() = artist;
        *self.title.borrow_mut() = track.metadata.title.clone();
        self.show_artist(window);
        // Read the file's own lyrics in the background (its tags include
        // the cover art, which can be large); `poll` shows them.
        *self.lyrics_text.borrow_mut() = None;
        self.set_lyrics(window, None, "");
        // Every song's lyrics can be edited: a CUE sheet's song keeps them
        // in its own `.lrc` file (see `engine::write_lyrics`).
        window.set_lyrics_editable(true);
        let path = track.path.clone();
        let results = self.lyrics_results.0.clone();
        // Without a thread to read them on, the panel just shows none.
        platform::spawn("openbar5000-lyrics", move || {
            let lyrics = std::panic::catch_unwind(|| engine::read_lyrics(&path)).unwrap_or_default();
            let _ = results.send((path, lyrics));
        });
    }

    /// Puts the track's record on the VNL panel's turntable. A new album
    /// swaps records, the record taken off keeping the cover shown until
    /// now; another song of the same album only moves the tonearm to it,
    /// lifting it unless the record just plays on into it.
    fn show_record(&self, window: &MainWindow, record: VinylRecord) {
        let previous = self.vinyl_record.replace(Some(record.clone()));
        match previous {
            Some(previous) if previous.key == record.key => {
                if record.position != previous.position + 1 {
                    window.set_vinyl_cue_serial(window.get_vinyl_cue_serial().wrapping_add(1));
                }
            }
            previous => swap_records(window, previous.is_some()),
        }
        window.set_vinyl_has_record(true);
        window.set_vinyl_track_marks(ModelRc::from(Rc::new(VecModel::from(record.track_marks()))));
        window.set_vinyl_album_offset_seconds(record.offset().as_secs_f32());
        window.set_vinyl_album_total_seconds(record.total().as_secs_f32());
    }

    /// The playing track's record worked out again after the playlist
    /// changed: its tracks, gaps and the needle's place, with no swap --
    /// it's the same record. Nothing while the turntable is empty.
    fn refresh_record(&self, window: &MainWindow, record: VinylRecord) {
        let mut current = self.vinyl_record.borrow_mut();
        if current.is_none() || current.as_ref() == Some(&record) {
            return;
        }
        window.set_vinyl_track_marks(ModelRc::from(Rc::new(VecModel::from(record.track_marks()))));
        window.set_vinyl_album_offset_seconds(record.offset().as_secs_f32());
        window.set_vinyl_album_total_seconds(record.total().as_secs_f32());
        *current = Some(record);
    }

    /// The playing track's album renamed: its record shown in the look
    /// kept for the new name.
    fn refresh_style_album(&self, window: &MainWindow, album: String) {
        if self.vinyl_record.borrow().is_none() || *self.vinyl_style_album.borrow() == album {
            return;
        }
        *self.vinyl_style_album.borrow_mut() = album;
        self.show_vinyl_style(window);
    }

    /// The playing track's record in its look: its album's, or its own
    /// (see `vinyl_style`). Again after Properties changes it.
    fn show_vinyl_style(&self, window: &MainWindow) {
        let Some(path) = self.track_path.borrow().clone() else {
            return;
        };
        let (style, _) = crate::vinyl_style::style_for(&self.store, &path, &self.vinyl_style_album.borrow());
        window.set_vinyl_color(style.color);
        window.set_vinyl_contrast(style.contrast());
        window.set_vinyl_design(style.design.id().into());
        window.set_vinyl_label_kind(style.label.kind().into());
        window.set_vinyl_label_color(style.label.color().unwrap_or_default());
        window.set_vinyl_label_art(style.label_art);
        window.set_vinyl_clarity(style.clarity);
        window.set_vinyl_label_clarity(style.label_clarity());
        window.set_vinyl_texture(style.texture_image());
    }

    /// Whether a stop cleared the track's panels (and nothing has shown a
    /// track since).
    fn cleared_by_stop(&self) -> bool {
        self.track_path.borrow().is_none()
    }

    fn stopped(&self, window: &MainWindow) {
        // The record comes off (while its cover is still there to show),
        // leaving the platter empty until the next song.
        if self.vinyl_record.take().is_some() {
            window.set_vinyl_has_record(false);
            swap_records(window, true);
        }
        window.set_now_playing_text("".into());
        window.set_track_info(ModelRc::default());
        self.album_art.show_track(None);
        *self.track_path.borrow_mut() = None;
        *self.lyrics_text.borrow_mut() = None;
        window.set_lyrics_editable(false);
        self.artist_changed(None);
        *self.artist.borrow_mut() = None;
        self.show_artist(window);
        self.set_lyrics(window, None, "Nothing playing");
    }

    /// Shows `lyrics` in the Lyrics panel, or `status` when there are none.
    /// The entry point for lyric sources.
    fn set_lyrics(&self, window: &MainWindow, lyrics: Option<Lyrics>, status: &str) {
        let lines: Vec<LyricLine> = lyrics
            .iter()
            .flat_map(|lyrics| &lyrics.lines)
            .map(|line| LyricLine {
                text: line.text.clone().into(),
            })
            .collect();
        window.set_lyrics_synced(lyrics.as_ref().is_some_and(Lyrics::is_synced));
        window.set_lyric_lines(ModelRc::from(Rc::new(VecModel::from(lines))));
        window.set_lyric_status(status.into());
        window.set_lyric_active_line(-1);
        self.lyric_line.set(-1);
        *self.lyrics.borrow_mut() = lyrics;
    }

    /// A new track's artist: unless it's the same one (next song of an
    /// album), lookups still pending for the previous artist are dropped.
    fn artist_changed(&self, artist: Option<&str>) {
        let options = self.settings.borrow().artist_lookup();
        let key = artist.map(|artist| options.cache_key(artist));
        if self.lookup_in_flight.borrow().as_ref() != key.as_ref() {
            *self.lookup_in_flight.borrow_mut() = None;
            self.artist_generation.fetch_add(1, Ordering::SeqCst);
        }
    }

    /// Called whenever the layout is placed: opening the BIO panel (e.g.
    /// its tab) looks up the playing artist if that hasn't happened yet.
    fn set_biography_visible(&self, window: &MainWindow, visible: bool) {
        if self.biography_visible.replace(visible) != visible && visible {
            self.show_artist(window);
        }
    }

    /// Shows the current artist in the BIO panel: from the cache if it was
    /// looked up before (with the current Preferences); otherwise, if the
    /// panel is on screen, looks it up online -- and not while it isn't.
    fn show_artist(&self, window: &MainWindow) {
        *self.artist_link.borrow_mut() = None;
        self.candidates.borrow_mut().clear();
        let Some(artist) = self.artist.borrow().clone() else {
            window.set_artist_state("nothing".into());
            return;
        };
        window.set_artist_name(artist.clone().into());
        let options = self.settings.borrow().artist_lookup();
        let key = options.cache_key(&artist);
        let pending = self
            .pending_choice
            .borrow()
            .as_ref()
            .filter(|(pending_key, _)| *pending_key == key)
            .map(|(_, candidates)| candidates.clone());
        if let Some(candidates) = pending {
            self.show_candidates(window, candidates);
            return;
        }
        match self.store.artist_info(&key) {
            Some((Some(json), photo)) => match serde_json::from_str::<ArtistInfo>(&json) {
                Ok(info) => self.show_artist_info(window, &info, photo.as_deref()),
                Err(_) => self.show_artist_idle(window, &artist),
            },
            Some((None, _)) => {
                window.set_artist_message(
                    format!("No information found on {}.", options.services()).into(),
                );
                window.set_artist_state("not-found".into());
            }
            None if self.biography_visible.get() => self.look_up_artist(window, true),
            None => self.show_artist_idle(window, &artist),
        }
    }

    fn show_artist_idle(&self, window: &MainWindow, artist: &str) {
        let services = self.settings.borrow().artist_lookup().services();
        window.set_artist_message(
            format!("\u{201c}{artist}\u{201d} is looked up on {services} while this panel is open.")
                .into(),
        );
        window.set_artist_state("idle".into());
    }

    fn show_artist_info(&self, window: &MainWindow, info: &ArtistInfo, photo: Option<&[u8]>) {
        // The credit as written in the tags, unless MusicBrainz knows the
        // artist's own spelling.
        if !info.name.is_empty() {
            window.set_artist_name(info.name.clone().into());
        }
        window.set_artist_meta(info.meta_line().into());
        window.set_artist_genres(info.genres.join(", ").into());
        window.set_artist_summary(info.summary.clone().into());
        let image = photo.and_then(decode_photo);
        window.set_artist_has_photo(image.is_some());
        let (label, credit) = match (info.from_wikipedia, image.is_some()) {
            (true, true) => (
                "Read more on Wikipedia",
                "Biography and photo from Wikipedia (CC BY-SA 4.0 and the photo's own license). Artist data from MusicBrainz.",
            ),
            (true, false) => (
                "Read more on Wikipedia",
                "Biography from Wikipedia, under CC BY-SA 4.0. Artist data from MusicBrainz.",
            ),
            (false, _) => ("Open on MusicBrainz", "Artist data from MusicBrainz."),
        };
        window.set_artist_link_label(label.into());
        window.set_artist_credit(credit.into());
        window.set_artist_photo(image.unwrap_or_default());
        *self.artist_link.borrow_mut() = Some(info.link.clone());
        window.set_artist_state("found".into());
    }

    /// The BIO panel's button: looks the current artist up in the
    /// background; the result arrives through `poll`.
    /// `automatic` (the panel opened, or the track changed with it open)
    /// waits `AUTO_LOOKUP_DELAY` first and gives up if the artist changed
    /// meanwhile -- so skipping through tracks with the BIO tab open
    /// doesn't fire a lookup per track. A click starts right away.
    fn look_up_artist(&self, window: &MainWindow, automatic: bool) {
        let Some(artist) = self.artist.borrow().clone() else {
            return;
        };
        let options = self.settings.borrow().artist_lookup();
        let key = options.cache_key(&artist);
        window.set_artist_state("loading".into());
        if self.lookup_in_flight.borrow().as_deref() == Some(key.as_str()) {
            return;
        }
        *self.lookup_in_flight.borrow_mut() = Some(key.clone());
        let title = self.title.borrow().clone();
        let results = self.artist_results.0.clone();
        let generation = self.artist_generation.clone();
        let started_for = generation.load(Ordering::SeqCst);
        let started = platform::spawn("openbar5000-artist-info", move || {
            if automatic {
                std::thread::sleep(AUTO_LOOKUP_DELAY);
                if generation.load(Ordering::SeqCst) != started_for {
                    return;
                }
            }
            // A panic still answers, so the panel doesn't wait forever.
            let result = std::panic::catch_unwind(|| artist_info::look_up(&artist, &title, &options))
                .unwrap_or_else(|_| Err("the lookup failed".to_string()));
            let _ = results.send((key, artist, result));
        });
        if !started {
            *self.lookup_in_flight.borrow_mut() = None;
            window.set_artist_state("error".into());
        }
    }

    /// The user picked namesake `index` from the BIO panel's list.
    fn choose_artist(&self, window: &MainWindow, index: usize) {
        let (Some(artist), Some(candidate)) = (
            self.artist.borrow().clone(),
            self.candidates.borrow().get(index).cloned(),
        ) else {
            return;
        };
        let options = self.settings.borrow().artist_lookup();
        let key = options.cache_key(&artist);
        window.set_artist_state("loading".into());
        *self.pending_choice.borrow_mut() = None;
        *self.lookup_in_flight.borrow_mut() = Some(key.clone());
        let results = self.artist_results.0.clone();
        let started = platform::spawn("openbar5000-artist-info", move || {
            let result = std::panic::catch_unwind(|| artist_info::look_up_id(&candidate.id, &options))
                .unwrap_or_else(|_| Err("the lookup failed".to_string()));
            let _ = results.send((key, artist, result));
        });
        if !started {
            *self.lookup_in_flight.borrow_mut() = None;
            window.set_artist_state("error".into());
        }
    }

    /// "None of these": remember that this name has no known artist.
    fn reject_candidates(&self, window: &MainWindow) {
        let Some(artist) = self.artist.borrow().clone() else {
            return;
        };
        let key = self.settings.borrow().artist_lookup().cache_key(&artist);
        self.store.save_artist_info(&key, None, None);
        *self.pending_choice.borrow_mut() = None;
        self.show_artist(window);
    }

    fn show_candidates(&self, window: &MainWindow, candidates: Vec<Candidate>) {
        window.set_artist_candidates(ModelRc::from(Rc::new(VecModel::from(
            candidates
                .iter()
                .map(|c| ArtistCandidate {
                    name: c.name.clone().into(),
                    detail: c.detail.clone().into(),
                })
                .collect::<Vec<_>>(),
        ))));
        *self.candidates.borrow_mut() = candidates;
        window.set_artist_state("choose".into());
    }

    /// Shows `text` as the playing track's lyrics if `path` is still that
    /// track -- after reading them, or after the editor saved new ones.
    fn lyrics_loaded(&self, window: &MainWindow, path: &std::path::Path, text: Option<String>) {
        if self.track_path.borrow().as_deref() != Some(path) {
            return;
        }
        let lyrics = text.as_deref().map(Lyrics::parse).filter(|l| !l.lines.is_empty());
        self.set_lyrics(window, lyrics, "No Lyrics");
        *self.lyrics_text.borrow_mut() = text;
    }

    /// Takes finished lookups: caches them, and shows them if that artist
    /// is still the one playing.
    fn poll(&self, window: &MainWindow) {
        while let Ok((path, text)) = self.lyrics_results.1.try_recv() {
            self.lyrics_loaded(window, &path, text);
        }
        while let Ok((key, artist, result)) = self.artist_results.1.try_recv() {
            if self.lookup_in_flight.borrow().as_deref() == Some(key.as_str()) {
                *self.lookup_in_flight.borrow_mut() = None;
            }
            if let Ok(Outcome::Ambiguous(candidates)) = &result {
                *self.pending_choice.borrow_mut() = Some((key.clone(), candidates.clone()));
            }
            match &result {
                Ok(Outcome::Found(info, photo)) => {
                    let json = serde_json::to_string(info).expect("artist info serializes");
                    self.store.save_artist_info(&key, Some(&json), photo.as_deref());
                }
                Ok(Outcome::NotFound) => self.store.save_artist_info(&key, None, None),
                // Not cached: the user's choice is (once made), and an error
                // is tried again on the next click.
                Ok(Outcome::Ambiguous(_)) | Err(_) => {}
            }
            let current = self.artist.borrow().clone();
            if current.as_deref() != Some(artist.as_str()) {
                continue;
            }
            match result {
                Err(e) => {
                    window.set_artist_message(format!("Couldn't look up the artist: {e}").into());
                    window.set_artist_state("error".into());
                }
                Ok(Outcome::Ambiguous(candidates)) => self.show_candidates(window, candidates),
                Ok(_) => self.show_artist(window),
            }
        }
    }

    /// Moves the lyrics highlight to the line being sung.
    /// Also how far through the song and the sung line it is, for the
    /// panel's scrolling and underline.
    fn position_changed(&self, window: &MainWindow, position: Duration, duration: Duration) {
        let lyrics = self.lyrics.borrow();
        let Some(lyrics) = lyrics.as_ref() else { return };
        let active = lyrics.active_line(position);
        let line = active.map_or(-1, |i| i as i32);
        if self.lyric_line.replace(line) != line {
            window.set_lyric_active_line(line);
        }
        if let Some(index) = active {
            window.set_lyric_line_progress(lyrics.line_progress(index, position, duration));
        } else if !duration.is_zero() {
            window.set_lyric_progress((position.as_secs_f32() / duration.as_secs_f32()).clamp(0.0, 1.0));
        }
    }
}

/// Decodes an artist photo (JPEG/PNG bytes) for display.
fn decode_photo(bytes: &[u8]) -> Option<slint::Image> {
    let rgba = image::load_from_memory(bytes).ok()?.into_rgba8();
    let (width, height) = rgba.dimensions();
    Some(cover_image_from_rgba(width, height, rgba.as_raw()))
}

/// The Info panel's rows for `track`, leaving out what isn't known.
fn track_info_rows(track: &Track) -> Vec<InfoRow> {
    let m = &track.metadata;
    let quality = match (m.sample_rate, m.bit_depth) {
        (Some(rate), Some(bits)) => format!("{:.1} kHz, {bits} bit", rate as f64 / 1000.0),
        (Some(rate), None) => format!("{:.1} kHz", rate as f64 / 1000.0),
        _ => String::new(),
    };
    let size = if m.file_size > 0 {
        format!("{:.1} MB", m.file_size as f64 / 1_000_000.0)
    } else {
        String::new()
    };
    // The order issue #6 lists them in, then technical extras.
    [
        ("Title", m.title.clone()),
        ("Album", m.album.clone()),
        ("Track", m.track_number.map(|n| n.to_string()).unwrap_or_default()),
        ("Disc", m.disc_number.map(|n| n.to_string()).unwrap_or_default()),
        ("Artist", m.artist.clone()),
        ("Composer", m.composer.clone()),
        ("Year", m.date.clone()),
        ("Format", m.format_label.clone()),
        ("Length", format_duration(m.duration)),
        ("Size", size),
        ("BPM", m.bpm.map(|bpm| bpm.to_string()).unwrap_or_default()),
        ("Genre", m.genre.clone()),
        ("Bitrate", m.bitrate_kbps.map(|k| format!("{k} kbps")).unwrap_or_default()),
        ("Sample rate", quality),
        ("File", track.path.display().to_string()),
    ]
    .into_iter()
    .filter(|(_, value)| !value.is_empty())
    .map(|(label, value)| InfoRow {
        label: label.into(),
        value: value.into(),
    })
    .collect()
}

/// Runs an OS media-key action through the same callbacks as the
/// on-screen controls, so both behave identically. Seeks go from the
/// `clock`, not the window: media keys work while it's minimized, when
/// the position isn't shown.
/// `shown` is the window showing: the classic one, or a skin's.
fn apply_media_action(window: &MainWindow, shown: &slint::Window, clock: &PlaybackClock, action: MediaAction) {
    match action {
        MediaAction::Play => window.invoke_menu_play_clicked(),
        MediaAction::Pause => window.invoke_menu_pause_clicked(),
        MediaAction::TogglePlayPause => window.invoke_play_pause_clicked(),
        MediaAction::Stop => window.invoke_stop_clicked(),
        MediaAction::Next => window.invoke_next_clicked(),
        MediaAction::Previous => window.invoke_previous_clicked(),
        MediaAction::SeekBy(seconds) => {
            let target = (clock.position().as_secs_f64() + seconds).clamp(0.0, clock.duration().as_secs_f64());
            window.invoke_seek_requested(target as f32);
        }
        MediaAction::SeekTo(position) => window.invoke_seek_requested(position.as_secs_f32()),
        MediaAction::SetVolume(volume) => {
            window.set_volume(volume);
            window.invoke_volume_changed(volume);
        }
        MediaAction::ChangeVolume(by) => {
            let volume = (window.get_volume() + by).clamp(0.0, 1.0);
            window.set_volume(volume);
            window.invoke_volume_changed(volume);
        }
        MediaAction::Raise => raise(shown),
        MediaAction::Quit => window.invoke_exit_clicked(),
    }
}

/// Brings the main window (a skin's, when one shows) to the front, minimized or not. Slint's `show`
/// only maps a hidden window; un-minimizing and focusing it is up to
/// winit. On Wayland, an app can neither tell it's minimized nor raise
/// itself outright: it asks the compositor to activate the window, which
/// restores it -- or, if the compositor won't hand focus over, flags it in
/// the task bar instead. winit only makes that request when asked for the
/// user's attention (its `focus_window` does nothing there).
fn raise(window: &slint::Window) {
    use slint::winit_030::WinitWindowAccessor;
    let _ = window.show();
    window.with_winit_window(|winit| {
        // `None` on Wayland, which would only warn that it can't.
        if winit.is_minimized() == Some(true) {
            winit.set_minimized(false);
        }
        winit.focus_window();
        #[cfg(all(unix, not(target_os = "macos")))]
        {
            use slint::winit_030::winit::platform::wayland::WindowExtWayland;
            use slint::winit_030::winit::window::UserAttentionType;
            if winit.xdg_toplevel().is_some() {
                winit.request_user_attention(Some(UserAttentionType::Informational));
            }
        }
    });
}

/// The main window's native handle where the OS media controls need one
/// (Windows' SMTC) or it's asked about (`is_cloaked`); `None` elsewhere.
#[cfg(windows)]
fn native_window_handle(window: &slint::Window) -> Option<*mut std::ffi::c_void> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    match window.window_handle().window_handle().ok()?.as_raw() {
        RawWindowHandle::Win32(handle) => Some(handle.hwnd.get() as *mut std::ffi::c_void),
        _ => None,
    }
}

#[cfg(not(windows))]
fn native_window_handle(_window: &slint::Window) -> Option<*mut std::ffi::c_void> {
    None
}

/// A finished lyrics save: (file, the text saved, result).
type SaveResult = (PathBuf, String, Result<(), String>);

/// The lyrics editor window's state (issue #6): which file it edits --
/// fixed when it opens, even if playback moves on -- and the text it
/// opened with, for "Undo changes".
struct LyricsEditor {
    window: LyricsEditorWindow,
    path: RefCell<Option<PathBuf>>,
    original: RefCell<String>,
    close_after_save: Cell<bool>,
    saves: (
        crossbeam_channel::Sender<SaveResult>,
        crossbeam_channel::Receiver<SaveResult>,
    ),
}

impl LyricsEditor {
    fn open(&self, path: PathBuf, title: &str, text: &str) {
        *self.path.borrow_mut() = Some(path);
        *self.original.borrow_mut() = text.to_string();
        self.window.set_original(text.into());
        self.window.set_track_title(title.into());
        self.window.set_text(text.into());
        self.window.set_status("".into());
        self.window.set_busy(false);
        crate::platform::show_in_front(self.window.window());
        self.window.invoke_place_cursor(0);
    }

    /// Saves the text into the file on a background thread (it may copy a
    /// large file); the result arrives in `poll`.
    fn save(&self, close_after: bool) {
        let Some(path) = self.path.borrow().clone() else {
            return;
        };
        let text = self.window.get_text().to_string();
        self.close_after_save.set(close_after);
        self.window.set_busy(true);
        self.window.set_status("Saving\u{2026}".into());
        let saves = self.saves.0.clone();
        let started = platform::spawn("openbar5000-lyrics-save", move || {
            let result = engine::write_lyrics(&path, &text);
            let _ = saves.send((path, text, result));
        });
        if !started {
            self.close_after_save.set(false);
            self.window.set_busy(false);
            self.window.set_status("Couldn\u{2019}t save just now: the system is short of resources. Try again.".into());
        }
    }

    /// Finished saves, plus the live playback time (`position`) while it's
    /// open -- also while the main window, where it's otherwise shown, is
    /// out of sight.
    fn poll(&self, main: &MainWindow, track_panels: &TrackPanels, position: Duration) {
        if self.window.window().is_visible() {
            self.window.set_playback_time(format_duration(position).into());
            self.window.set_is_playing(main.get_is_playing());
            // The line of the text being edited that's sung now: checks a
            // sync as it's made.
            let text = self.window.get_text();
            let lyrics = Lyrics::parse(&text);
            let now = lyrics
                .active_line(position)
                .and_then(|i| lyrics.lines.get(i))
                .map(|line| line.text.trim().to_string())
                .unwrap_or_default();
            if self.window.get_singing_now() != now.as_str() {
                self.window.set_singing_now(now.into());
            }
        }
        while let Ok((path, text, result)) = self.saves.1.try_recv() {
            self.window.set_busy(false);
            match result {
                Ok(()) => {
                    *self.original.borrow_mut() = text.clone();
                    self.window.set_original(text.clone().into());
                    self.window.set_status("Saved to the file.".into());
                    let saved = (!text.trim().is_empty()).then_some(text);
                    track_panels.lyrics_loaded(main, &path, saved);
                    if self.close_after_save.get() {
                        let _ = self.window.hide();
                    }
                }
                Err(e) => self.window.set_status(format!("Couldn't save: {e}").into()),
            }
        }
    }
}

/// Longest edge (px) the album-art panel's cover is decoded at -- sharp at
/// any sensible panel size without holding a full-resolution scan.
const ALBUM_ART_MAX_SIZE: u32 = 600;

/// Loads the current track's cover for the album-art panel (issue #10) on
/// a background thread, and only while that panel is in the layout.
struct AlbumArtLoader {
    window: slint::Weak<MainWindow>,
    /// Bumped on every request; a load that finishes after a newer request
    /// (the track changed again meanwhile) is dropped.
    generation: Arc<AtomicU64>,
    enabled: Cell<bool>,
    current: RefCell<Option<PathBuf>>,
}

impl AlbumArtLoader {
    fn new(window: &MainWindow) -> Self {
        Self {
            window: window.as_weak(),
            generation: Arc::new(AtomicU64::new(0)),
            enabled: Cell::new(false),
            current: RefCell::new(None),
        }
    }

    /// The track now playing (`None` once stopped).
    fn show_track(&self, path: Option<PathBuf>) {
        *self.current.borrow_mut() = path;
        self.reload();
    }

    /// Whether the album-art panel exists; adding it mid-track loads the
    /// cover right away.
    fn set_enabled(&self, enabled: bool) {
        if self.enabled.replace(enabled) != enabled {
            self.reload();
        }
    }

    fn reload(&self) {
        let generation = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        let path = self.current.borrow().clone();
        let Some(path) = path.filter(|_| self.enabled.get()) else {
            if let Some(window) = self.window.upgrade() {
                window.set_has_album_art(false);
                window.set_album_art(slint::Image::default());
                window.set_album_art_loading(false);
            }
            return;
        };
        if let Some(window) = self.window.upgrade() {
            window.set_album_art_loading(true);
        }
        let window = self.window.clone();
        let latest = self.generation.clone();
        let started = platform::spawn("openbar5000-album-art", move || {
                // Already outdated (skipping through tracks): don't decode.
                if latest.load(Ordering::SeqCst) != generation {
                    return;
                }
                // A broken picture that trips the decoder shows as none.
                let art = std::panic::catch_unwind(|| engine::load_cover_art(&path, ALBUM_ART_MAX_SIZE)).ok().flatten();
                let _ = window.upgrade_in_event_loop(move |window| {
                    if latest.load(Ordering::SeqCst) != generation {
                        return;
                    }
                    window.set_album_art_loading(false);
                    match art {
                        Some(art) => {
                            window.set_album_art(cover_image_from_rgba(art.width, art.height, &art.rgba));
                            window.set_has_album_art(true);
                        }
                        None => window.set_has_album_art(false),
                    }
                });
            });
        // No thread for it: no art, rather than a spinner forever.
        if !started {
            if let Some(window) = self.window.upgrade() {
                window.set_album_art_loading(false);
                window.set_has_album_art(false);
            }
        }
    }
}

/// Shows (or updates) the loading card over the window; `total` 0 while
/// the number of tracks isn't known yet.
fn show_loading(window: &MainWindow, title: &str, done: usize, total: usize) {
    window.set_loading_title(title.into());
    window.set_loading_done(done as i32);
    window.set_loading_total(total as i32);
    window.set_loading_active(true);
}

/// Fills the Sorting menu with `selected` checked -- always as a new model,
/// so the menu items are rebuilt rather than keeping a check mark their
/// own activation toggled.
fn show_sort_choices(window: &MainWindow, selected: SortMode) {
    let choices: Vec<SortChoice> = SortMode::ALL
        .iter()
        .map(|&(mode, title)| SortChoice {
            id: mode.as_str().into(),
            title: title.into(),
            checked: mode == selected,
        })
        .collect();
    window.set_sort_choices(ModelRc::from(Rc::new(VecModel::from(choices))));
}

/// Logs which renderer draws the window, and shows it in Preferences >
/// Visualizations. Skia draws through the system's GPU interface (through
/// wgpu, which only reports it with Slint's `unstable-wgpu-30`), but falls
/// back to drawing on the CPU when none can be set up (e.g. a missing or
/// broken graphics driver on Linux), which makes every frame far more
/// expensive (issue #21). That fallback never reports a graphics setup, so
/// a window that has been on screen for a while without one is drawn on
/// the CPU -- and should a setup still come, it corrects the report.
///
/// The same notifier tells `frames` about every frame drawn.
fn report_renderer(
    window: &MainWindow,
    settings_window: &SettingsWindow,
    properties: &Rc<PropertiesEditor>,
    frames: Rc<FrameWatch>,
) {
    let gpu_reported = Rc::new(Cell::new(false));
    let settings_window_weak = settings_window.as_weak();
    let reported = gpu_reported.clone();
    let drawn = frames.clone();
    let result = window.window().set_rendering_notifier(move |state, api| {
        if matches!(state, slint::RenderingState::AfterRendering) {
            drawn.drawn();
        }
        if !matches!(state, slint::RenderingState::RenderingSetup) {
            return;
        }
        // At every setup: one after a lost device may come with a new one.
        if let slint::GraphicsAPI::WGPU30 { device, .. } = api {
            survive_gpu_errors(device);
        }
        if reported.replace(true) {
            // Only after drawing failed, as when the GPU device is lost (see
            // `patches/README.md`).
            tracing::info!("renderer: set up again");
            return;
        }
        let label = match api {
            slint::GraphicsAPI::NativeOpenGL { .. } => "Skia on OpenGL (GPU accelerated)".to_string(),
            // Whichever interface wgpu settled on, and on which GPU.
            slint::GraphicsAPI::WGPU30 { device, .. } => {
                use slint::wgpu_30::wgpu::Backend;
                let info = device.adapter_info();
                let interface = match info.backend {
                    Backend::Metal => "Metal",
                    Backend::Dx12 => "Direct3D 12",
                    Backend::Vulkan => "Vulkan",
                    Backend::Gl => "OpenGL",
                    _ => "the GPU",
                };
                // A driver that emulates a GPU on the CPU (Mesa's llvmpipe/
                // lavapipe) is what's left when the real one can't be used --
                // e.g. NVIDIA's driver in a Flatpak without its matching
                // GL.nvidia extension. Every frame then costs CPU as with
                // the software renderer.
                if info.device_type == slint::wgpu_30::wgpu::DeviceType::Cpu {
                    format!(
                        "Skia on {interface}, {} \u{2014} a CPU emulation of a GPU, so drawing uses \
                         much more CPU (check the graphics driver). The 30 fps frame rate halves it.",
                        info.name
                    )
                } else {
                    format!("Skia on {interface}, {} (GPU accelerated)", info.name)
                }
            }
            _ => "Skia (GPU accelerated)".to_string(),
        };
        tracing::info!("renderer: {label}");
        if let Some(settings_window) = settings_window_weak.upgrade() {
            settings_window.set_renderer_info(label.into());
        }
    });
    let software_label = if std::env::var_os("SLINT_BACKEND").is_some() {
        "Software (CPU only), chosen by SLINT_BACKEND"
    } else {
        "Software (CPU only) \u{2014} no GPU drawing could be set up, so drawing uses much \
         more CPU. The 30 fps frame rate halves it."
    };
    if result.is_err() {
        // Slint's own software renderer, which takes no notifier at all.
        tracing::warn!("renderer: {software_label}");
        settings_window.set_renderer_info(software_label.into());
        // It can't turn things: the VNL panel's record stands still, and
        // the Properties preview's.
        window.set_vinyl_can_turn(false);
        properties.set_vinyl_can_turn(false);
        return;
    }
    let window_weak = window.as_weak();
    let settings_window_weak = settings_window.as_weak();
    let properties = properties.clone();
    Timer::single_shot(Duration::from_secs(5), move || {
        let (Some(window), Some(settings_window)) = (window_weak.upgrade(), settings_window_weak.upgrade())
        else {
            return;
        };
        let shown = window.window().is_visible() && !window.window().is_minimized();
        if shown && !gpu_reported.get() {
            tracing::warn!("renderer: {software_label}");
            settings_window.set_renderer_info(software_label.into());
            window.set_vinyl_can_turn(false);
            properties.set_vinyl_can_turn(false);
        }
    });
}

/// wgpu's answer to an error nothing asked to catch is a panic: running out
/// of video memory -- which a game can take all of -- ended the app. Logged
/// instead, with the next frame trying again; repeats only at the 1st, 2nd,
/// 4th, 8th, ... so a frame failing at 60 fps doesn't flood the log. (A lost
/// device is the renderer's to handle, and log: see `patches/README.md`.)
fn survive_gpu_errors(device: &slint::wgpu_30::wgpu::Device) {
    let errors = Arc::new(AtomicU64::new(0));
    device.on_uncaptured_error(Arc::new(move |error| {
        let count = errors.fetch_add(1, Ordering::Relaxed) + 1;
        if count.is_power_of_two() {
            tracing::error!("GPU error (#{count}): {error}");
        }
    }));
}

/// The closed outline of one channel's waveform as SVG path commands, in a
/// `bucket count` x [-1, 1] space (y down, so peaks are negated): along the
/// top edge (maxima) left to right, then back along the bottom (minima) --
/// the stroked shape the reference UI draws per channel.
fn waveform_outline_path(channel: &engine::WaveformChannel) -> String {
    use std::fmt::Write;
    let mut path = String::with_capacity(channel.max.len() * 24);
    for (i, max) in channel.max.iter().enumerate() {
        let _ = write!(path, "{} {} {:.3} ", if i == 0 { "M" } else { "L" }, i, -max);
    }
    for (i, min) in channel.min.iter().enumerate().rev() {
        let _ = write!(path, "L {} {:.3} ", i, -min);
    }
    if !path.is_empty() {
        path.push('Z');
    }
    path
}

/// Labels for the spectrum's bars, one per note from `first` to `last`
/// ("F#0" ... "A8" by default).
fn spectrum_notes(first: u8, last: u8) -> Vec<SpectrumNote> {
    (first..=last)
        .map(|note| {
            let name = note_name(note);
            SpectrumNote {
                sharp: name.contains('#'),
                octave_start: note % 12 == 0,
                name: name.into(),
            }
        })
        .collect()
}

/// The playlist panel's summary line: "23 tracks, Length: 1:21:07".
fn playlist_summary(tracks: &[Track]) -> String {
    let total: Duration = tracks.iter().map(|t| t.metadata.duration).sum();
    let noun = if tracks.len() == 1 { "track" } else { "tracks" };
    format!("{} {noun}, Length: {}", tracks.len(), format_duration(total))
}

/// The now-playing line (issue #10): "01. Title (6:43) • Artist • Album",
/// leaving out whatever the tags don't have.
fn now_playing_text(track: &Track) -> String {
    let m = &track.metadata;
    let mut text = match m.track_number {
        Some(n) => format!("{n:02}. {}", m.title),
        None => m.title.clone(),
    };
    if !m.duration.is_zero() {
        text.push_str(&format!(" ({})", format_duration(m.duration)));
    }
    for part in [&m.artist, &m.album] {
        if !part.is_empty() {
            text.push_str(" \u{2022} ");
            text.push_str(part);
        }
    }
    text
}

/// A panel being dragged in edit mode.
struct PanelDrag {
    /// Slot index (into `LayoutState::placement`) of the dragged panel.
    from: usize,
    pressed_at: (f32, f32),
    /// Past the small threshold that tells a drag from a click.
    active: bool,
    /// Slot index and drop under the pointer right now.
    target: Option<(usize, Drop)>,
}

/// A tab being pressed or dragged.
struct TabDrag {
    /// Index into `LayoutState::placement.tab_strips`.
    strip: usize,
    tab: usize,
    pressed_at: (f32, f32),
    active: bool,
    target: Option<TabDropTarget>,
}

enum TabDropTarget {
    /// Within its own strip: move the tab so it lands before tab `to`.
    Reorder(usize),
    /// Out onto a panel (edit mode only), like dragging a panel.
    Panel(usize, Drop),
}

/// Side-by-side dividers between panels at least this tall get a visible,
/// draggable separator outside edit mode (e.g. tabs | playlist), while slim
/// strips like the now-playing line stay clean.
const SEPARATOR_MIN_HEIGHT: f32 = 60.0;

/// The panel under (`x`, `y`) to drop onto, ignoring slot `exclude` (the
/// one being dragged), with the drop and its on-screen preview.
fn panel_drop_target(
    placement: &Placement,
    x: f32,
    y: f32,
    exclude: Option<usize>,
) -> Option<(usize, Drop, DropPreview)> {
    let (index, slot) = placement.slots.iter().enumerate().find(|(_, slot)| {
        let r = &slot.rect;
        x >= r.x && x < r.x + r.width && y >= r.y && y < r.y + r.height
    })?;
    if Some(index) == exclude {
        return None;
    }
    let drop = drop_at(&slot.rect, x, y);
    let rect = drop_preview(&slot.rect, drop);
    Some((
        index,
        drop,
        DropPreview {
            visible: true,
            label: drop_label(drop, slot.kind).into(),
            x: rect.x,
            y: rect.y,
            width: rect.width,
            height: rect.height,
        },
    ))
}

/// How far (px) the pointer must move before a press becomes a drag.
const PANEL_DRAG_THRESHOLD: f32 = 6.0;

fn drop_label(drop: Drop, target: PanelKind) -> String {
    let target = target.label();
    match drop {
        Drop::Swap => format!("Swap with {target}"),
        Drop::Beside(Side::Left) => format!("Place left of {target}"),
        Drop::Beside(Side::Right) => format!("Place right of {target}"),
        Drop::Beside(Side::Top) => format!("Place above {target}"),
        Drop::Beside(Side::Bottom) => format!("Place below {target}"),
    }
}

/// View > Layouts: the built-in layouts and the plugins', as menu titles.
fn show_layout_presets(window: &MainWindow, extensions: &crate::ui_extensions::UiExtensions) {
    let titles: Vec<slint::SharedString> = extensions.presets().into_iter().map(|preset| preset.title.into()).collect();
    window.set_layout_presets(ModelRc::from(Rc::new(VecModel::from(titles))));
}

/// Puts `layout` in the window, keeping what's there now first as the
/// user's own if it's theirs: View > Layouts > My Layout brings it back.
/// One of the layouts offered never is. One chosen from View > Layouts and
/// changed since is only while nothing else is kept: trying the layouts
/// offered, changed or not, never loses the one the user made.
pub(crate) fn choose_layout(
    settings: &RefCell<Settings>,
    store: &Store,
    extensions: &crate::ui_extensions::UiExtensions,
    layout: Layout,
) {
    let mut settings = settings.borrow_mut();
    let offered = extensions.presets().iter().any(|preset| preset.layout == settings.layout);
    if !offered && (!settings.layout_chosen || settings.own_layout.is_none()) {
        settings.own_layout = Some(settings.layout.clone());
    }
    settings.layout = layout;
    settings.layout_chosen = true;
    settings.save(store);
}

/// View > Layouts (see `show_layout_presets` and `choose_layout`), and
/// saving the layout to a file or opening one: how a plugin's layout is
/// made, and tried.
fn wire_layout_presets(
    window: &MainWindow,
    settings: &Rc<RefCell<Settings>>,
    store: &Rc<Store>,
    extensions: &Rc<crate::ui_extensions::UiExtensions>,
    relayout: &Rc<dyn Fn()>,
    notice: &Rc<StatusNotice>,
) {
    show_layout_presets(window, extensions);
    window.set_has_own_layout(settings.borrow().own_layout.is_some());
    {
        let (settings, store, extensions, relayout) = (settings.clone(), store.clone(), extensions.clone(), relayout.clone());
        let window_weak = window.as_weak();
        window.on_layout_preset_chosen(move |index| {
            let preset = usize::try_from(index).ok().and_then(|i| extensions.presets().into_iter().nth(i));
            let Some(preset) = preset else { return };
            choose_layout(&settings, &store, &extensions, preset.layout);
            if let Some(window) = window_weak.upgrade() {
                window.set_has_own_layout(settings.borrow().own_layout.is_some());
            }
            relayout();
        });
    }
    {
        let (settings, store, relayout) = (settings.clone(), store.clone(), relayout.clone());
        window.on_own_layout_chosen(move || {
            let own = settings.borrow().own_layout.clone();
            if let Some(own) = own {
                let mut chosen = settings.borrow_mut();
                chosen.layout = own;
                chosen.layout_chosen = false;
                drop(chosen);
                settings.borrow().save(&store);
                relayout();
            }
        });
    }
    {
        let notice = notice.clone();
        let settings = settings.clone();
        let window_weak = window.as_weak();
        window.on_layout_save_clicked(move || {
            let Some(window) = window_weak.upgrade() else { return };
            let chosen = platform::file_dialog_over(window.window())
                .set_title("Save the layout")
                .set_file_name("layout.json")
                .add_filter("Layout", &["json"])
                .save_file();
            if let Some(path) = chosen {
                let json = settings.borrow().layout.to_pretty_json();
                match std::fs::write(&path, json) {
                    Ok(()) => notice.show(format!("Layout saved to {}", path.display())),
                    Err(e) => notice.show(format!("Couldn't save the layout: {e}")),
                }
            }
        });
    }
    {
        let notice = notice.clone();
        let (settings, store, extensions, relayout) = (settings.clone(), store.clone(), extensions.clone(), relayout.clone());
        let window_weak = window.as_weak();
        window.on_layout_open_clicked(move || {
            let Some(window) = window_weak.upgrade() else { return };
            let chosen = platform::file_dialog_over(window.window())
                .set_title("Open a layout")
                .add_filter("Layout", &["json"])
                .pick_file();
            let Some(path) = chosen else { return };
            match open_layout_file(&path) {
                Ok(layout) => {
                    choose_layout(&settings, &store, &extensions, layout);
                    window.set_has_own_layout(settings.borrow().own_layout.is_some());
                    relayout();
                }
                Err(e) => notice.show(e),
            }
        });
    }
}

/// Skins (`crate::skins`): the plugins' skins offered in Preferences >
/// Appearance, the one chosen shown once the app starts
/// ([`crate::skins::Skins::show_at_start`]), and why one isn't, if it isn't.
fn wire_skins(
    window: &MainWindow,
    settings_window: &SettingsWindow,
    settings: &Rc<RefCell<Settings>>,
    store: &Rc<Store>,
    extensions: &Rc<crate::ui_extensions::UiExtensions>,
    notice: &Rc<StatusNotice>,
) -> Rc<crate::skins::Skins> {
    let skins = crate::skins::Skins::new(window, settings.clone(), store.clone(), crate::settings::config_dir().join("skin-api"));
    skins.set_available(extensions.skins());
    let show_choices = {
        let (skins, settings_window) = (Rc::downgrade(&skins), settings_window.as_weak());
        move || {
            let (Some(skins), Some(settings_window)) = (skins.upgrade(), settings_window.upgrade()) else { return };
            let available = skins.available();
            let chosen = skins.chosen();
            let titles: Vec<slint::SharedString> =
                std::iter::once("Classic".to_string()).chain(available.iter().map(|s| s.title())).map(Into::into).collect();
            settings_window.set_skin_choices(ModelRc::from(Rc::new(VecModel::from(titles))));
            let index = available.iter().position(|s| s.id() == chosen).map_or(0, |i| i + 1);
            settings_window.set_skin_index(index as i32);
            settings_window.set_skin_error(skins.error().into());
        }
    };
    show_choices();
    skins.on_change(show_choices);
    {
        let notice = notice.clone();
        skins.on_error(move |message| {
            // The first line in the status bar; all of it in Preferences.
            notice.show(message.lines().next().unwrap_or_default().to_string());
        });
    }
    {
        let skins = Rc::downgrade(&skins);
        settings_window.on_skin_chosen(move |index| {
            let Some(skins) = skins.upgrade() else { return };
            let id = match usize::try_from(index - 1) {
                Ok(i) => skins.available().get(i).map(crate::skins::SkinFile::id).unwrap_or_default(),
                Err(_) => String::new(),
            };
            skins.choose(&id);
        });
    }
    {
        let (skins, extensions_weak) = (Rc::downgrade(&skins), Rc::downgrade(extensions));
        extensions.on_change(move || {
            if let (Some(skins), Some(extensions)) = (skins.upgrade(), extensions_weak.upgrade()) {
                skins.set_available(extensions.skins());
            }
        });
    }
    skins
}

/// Connects Preferences > Integrations > Last.fm to `crate::lastfm`, and
/// starts the timer handling its replies (resting while there are none).
fn wire_lastfm(
    settings_window: &SettingsWindow,
    store: Rc<Store>,
    settings: Rc<RefCell<Settings>>,
) -> (Rc<crate::lastfm::LastFm>, Rc<Timer>) {
    use crate::lastfm::{LastFm, Status};
    // Tests never reach the real Last.fm.
    #[cfg(not(test))]
    let transport: Box<dyn crate::lastfm::Transport> = Box::new(crate::lastfm::Http::default());
    #[cfg(test)]
    let transport: Box<dyn crate::lastfm::Transport> = Box::new(NoNetwork);
    let lastfm = LastFm::new(store, settings.clone(), transport, Box::new(platform::open_url));
    settings_window.set_lastfm_built_in_account(crate::lastfm::has_built_in_account());
    settings_window.set_lastfm_api_key(settings.borrow().lastfm_api_key.clone().into());
    settings_window.set_lastfm_api_secret(settings.borrow().lastfm_api_secret.clone().into());
    let timer = Rc::new(Timer::default());
    {
        let weak = settings_window.as_weak();
        let lastfm_weak = Rc::downgrade(&lastfm);
        let timer_weak = Rc::downgrade(&timer);
        lastfm.on_status(move |status: &Status| {
            if let Some(window) = weak.upgrade() {
                window.set_lastfm_connected(status.connected);
                window.set_lastfm_connecting(status.connecting);
                window.set_lastfm_status(status.text.clone().into());
            }
            // Something to wait for: the timer runs until there isn't.
            if let (Some(timer), Some(lastfm)) = (timer_weak.upgrade(), lastfm_weak.upgrade()) {
                start_lastfm_timer(&timer, &lastfm);
            }
        });
    }
    let on = |f: fn(&LastFm)| {
        let weak = Rc::downgrade(&lastfm);
        move || {
            if let Some(lastfm) = weak.upgrade() {
                f(&lastfm);
            }
        }
    };
    settings_window.on_lastfm_connect_clicked(on(LastFm::connect));
    settings_window.on_lastfm_cancel_clicked(on(LastFm::cancel));
    settings_window.on_lastfm_disconnect_clicked(on(LastFm::disconnect));
    for secret in [false, true] {
        let settings = settings.clone();
        let lastfm = Rc::downgrade(&lastfm);
        let edited = move |text: slint::SharedString| {
            {
                let mut settings = settings.borrow_mut();
                let field = if secret { &mut settings.lastfm_api_secret } else { &mut settings.lastfm_api_key };
                *field = text.trim().to_string();
            }
            if let Some(lastfm) = lastfm.upgrade() {
                settings.borrow().save(&lastfm.store());
                lastfm.account_changed();
            }
        };
        if secret {
            settings_window.on_lastfm_api_secret_edited(edited);
        } else {
            settings_window.on_lastfm_api_key_edited(edited);
        }
    }
    // Plays left waiting from before: sent now.
    lastfm.poll();
    start_lastfm_timer(&timer, &lastfm);
    (lastfm, timer)
}

/// Polls Last.fm's replies once a second while it has any to wait for.
fn start_lastfm_timer(timer: &Rc<Timer>, lastfm: &Rc<crate::lastfm::LastFm>) {
    if timer.running() || !lastfm.wants_poll() {
        return;
    }
    let lastfm = Rc::downgrade(lastfm);
    let stop = Rc::downgrade(timer);
    timer.start(TimerMode::Repeated, Duration::from_secs(1), move || {
        let Some(lastfm) = lastfm.upgrade() else { return };
        lastfm.poll();
        if !lastfm.wants_poll() {
            if let Some(timer) = stop.upgrade() {
                timer.stop();
            }
        }
    });
}

/// Last.fm in tests: never reached.
#[cfg(test)]
struct NoNetwork;

#[cfg(test)]
impl crate::lastfm::Transport for NoNetwork {
    fn post(&self, _: &[(String, String)]) -> Result<String, String> {
        Err("no network in tests".into())
    }
}

/// A short notice in the status bar ("Queued: Night Train"), over the
/// now-playing line for [`StatusNotice::SHOWN_FOR`], then gone: a new one
/// takes its place and starts the time again. A held one ("Editing
/// layout: …") stays until released, short notices passing over it.
pub struct StatusNotice {
    window: slint::Weak<MainWindow>,
    timer: Timer,
    held: Rc<RefCell<slint::SharedString>>,
}

impl StatusNotice {
    pub const SHOWN_FOR: Duration = Duration::from_secs(4);

    pub fn new(window: &MainWindow) -> Rc<Self> {
        Rc::new(Self { window: window.as_weak(), timer: Timer::default(), held: Rc::default() })
    }

    /// Shows `text` until [`Self::release`], however long that is.
    pub fn hold(&self, text: impl Into<slint::SharedString>) {
        *self.held.borrow_mut() = text.into();
        self.timer.stop();
        if let Some(window) = self.window.upgrade() {
            window.set_status_notice(self.held.borrow().clone());
        }
    }

    /// Lets go of a held notice: the now-playing line is back.
    pub fn release(&self) {
        self.hold(slint::SharedString::default());
    }

    pub fn show(&self, text: impl Into<slint::SharedString>) {
        let Some(window) = self.window.upgrade() else { return };
        window.set_status_notice(text.into());
        let (window, held) = (self.window.clone(), self.held.clone());
        self.timer.start(TimerMode::SingleShot, Self::SHOWN_FOR, move || {
            if let Some(window) = window.upgrade() {
                window.set_status_notice(held.borrow().clone());
            }
        });
    }
}

/// A layout file (View > Layouts > Open Layout File), or what's wrong.
pub(crate) fn open_layout_file(path: &std::path::Path) -> Result<Layout, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("Couldn't read {}: {e}", path.display()))?;
    Layout::from_file_json(&text).ok_or_else(|| format!("{} isn't a layout this player can read", path.display()))
}

/// Connects the layout menus, panel-area resizes and divider drags. The
/// layout itself lives in `settings` (it's saved with them).
#[allow(clippy::too_many_arguments)]
fn wire_layout(
    window: &MainWindow,
    settings_window: &SettingsWindow,
    engine: &Rc<PlaybackEngine>,
    settings: &Rc<RefCell<Settings>>,
    store: &Rc<Store>,
    track_panels: &Rc<TrackPanels>,
    extensions: &Rc<crate::ui_extensions::UiExtensions>,
    notice: &Rc<StatusNotice>,
) {
    let slots = Rc::new(VecModel::<PanelSlot>::default());
    let dividers = Rc::new(VecModel::<LayoutDivider>::default());
    window.set_panel_slots(ModelRc::from(slots.clone()));
    window.set_layout_dividers(ModelRc::from(dividers.clone()));
    // "Replace with…": the built-in panels, then the plugins' (which come
    // and go with their plugins: see `show_extensions` below).
    let panel_choices = |extensions: &crate::ui_extensions::UiExtensions| {
        let kinds = PanelKind::ALL.into_iter().chain(extensions.panels().into_iter().map(|panel| panel.kind));
        let choices: Vec<PanelChoice> = kinds.map(|kind| PanelChoice { id: kind.id().into(), label: kind.label().into() }).collect();
        ModelRc::from(Rc::new(VecModel::from(choices)))
    };
    window.set_panel_choices(panel_choices(extensions));
    let state = Rc::new(RefCell::new(LayoutState {
        area: (window.get_panel_area_width(), window.get_panel_area_height()),
        placement: Placement::default(),
        drag: None,
        editing: false,
        panel_drag: None,
        tab_drag: None,
        waveform_enabled: None,
    }));

    // Re-places the layout and pushes it to Slint (in place, so panels
    // aren't rebuilt on every resize), and switches the engine's waveform /
    // spectrum work on or off to match which panels exist.
    let relayout = {
        let state = state.clone();
        let settings = settings.clone();
        let engine = engine.clone();
        let track_panels = track_panels.clone();
        let extensions = extensions.clone();
        let window_weak = window.as_weak();
        Rc::new(move || {
            let (layout, show_visualizations) = {
                let settings = settings.borrow();
                (settings.layout.clone(), settings.show_visualizations)
            };
            let mut state = state.borrow_mut();
            let (width, height) = state.area;
            // Visualizations off, the bottom becomes one slim bar: no
            // spectrum; no waveform where there's a seek slider already
            // (without one, its place stays, as a plain seek bar); and no
            // cover beside them when the ART tab has it. Their room goes to
            // the panels above (see `layout::place_hiding`).
            let hidden = hidden_panels(&layout, show_visualizations);
            let hidden = hidden.as_slice();
            state.placement = layout.place_hiding(width, height, hidden);
            sync_model(
                &slots,
                state
                    .placement
                    .slots
                    .iter()
                    .map(|slot| {
                        let moves = layout.sibling_moves(&slot.path);
                        PanelSlot {
                            kind: slot.kind.id().into(),
                            label: slot.kind.label().into(),
                            x: slot.rect.x,
                            y: slot.rect.y,
                            width: slot.rect.width,
                            height: slot.rect.height,
                            move_side_by_side: moves.axis == Some(Axis::Horizontal),
                            can_move_back: moves.can_move_back,
                            can_move_forward: moves.can_move_forward,
                            plugin_index: extensions.panel_index(slot.kind).map_or(-1, |i| i as i32),
                        }
                    })
                    .collect(),
            );
            sync_model(
                &dividers,
                state
                    .placement
                    .dividers
                    .iter()
                    .map(|divider| LayoutDivider {
                        side_by_side: divider.axis == Axis::Horizontal,
                        separator: divider.axis == Axis::Horizontal
                            && divider.rect.height >= SEPARATOR_MIN_HEIGHT,
                        x: divider.rect.x,
                        y: divider.rect.y,
                        width: divider.rect.width,
                        height: divider.rect.height,
                    })
                    .collect(),
            );
            if let Some(window) = window_weak.upgrade() {
                // The year in review's card goes in the title bar, when the
                // layout has one showing (see `PlaybackButtons`).
                window.set_now_playing_shown(state.placement.slots.iter().any(|slot| {
                    slot.kind == PanelKind::NowPlaying && slot.rect.width > 0.0 && slot.rect.height > 0.0
                }));
                window.set_tab_strips(ModelRc::from(Rc::new(VecModel::from(
                    state
                        .placement
                        .tab_strips
                        .iter()
                        .map(|strip| TabStripSlot {
                            labels: ModelRc::from(Rc::new(VecModel::from(
                                strip
                                    .labels
                                    .iter()
                                    .map(|label| slint::SharedString::from(*label))
                                    .collect::<Vec<_>>(),
                            ))),
                            active: strip.active as i32,
                            x: strip.rect.x,
                            y: strip.rect.y,
                            width: strip.rect.width,
                            height: strip.rect.height,
                        })
                        .collect::<Vec<_>>(),
                ))));
            }
            // Only panels actually on screen do work -- a panel in a hidden
            // tab costs nothing until its tab is shown.
            let visible = |kind| state.placement.slots.iter().any(|slot| slot.kind == kind);
            // (The spectrum is switched by the event poll, which also knows
            // whether the window can be seen at all.)
            let (waveform, album_art, biography) = (
                // Shown as a plain seek slider when visualizations are off.
                visible(PanelKind::Waveform) && show_visualizations,
                // The vinyl's label is the cover too.
                visible(PanelKind::AlbumArt) || visible(PanelKind::Vinyl),
                visible(PanelKind::Biography),
            );
            if state.waveform_enabled != Some(waveform) {
                state.waveform_enabled = Some(waveform);
                engine.send(EngineCommand::SetWaveformEnabled(waveform));
            }
            track_panels.album_art.set_enabled(album_art);
            if let Some(window) = window_weak.upgrade() {
                track_panels.set_biography_visible(&window, biography);
                let vinyl_area = state
                    .placement
                    .slots
                    .iter()
                    .find(|slot| slot.kind == PanelKind::Vinyl)
                    .and_then(|slot| layout.expanded_rect(&state.placement, &slot.path));
                window.set_vinyl_area(vinyl_area.map_or_else(ExpandArea::default, |rect| ExpandArea {
                    visible: true,
                    x: rect.x,
                    y: rect.y,
                    width: rect.width,
                    height: rect.height,
                }));
            }
        })
    };
    relayout();
    {
        let relayout: Rc<dyn Fn()> = relayout.clone();
        wire_layout_presets(window, settings, store, extensions, &relayout, notice);
    }
    {
        // Plugins' panels came or went: the menus offer them, and a slot
        // with one finds it (or says its plugin isn't running).
        let window_weak = window.as_weak();
        let relayout = relayout.clone();
        let extensions_weak = Rc::downgrade(extensions);
        extensions.on_change(move || {
            let (Some(window), Some(extensions)) = (window_weak.upgrade(), extensions_weak.upgrade()) else { return };
            window.set_panel_choices(panel_choices(&extensions));
            show_layout_presets(&window, &extensions);
            relayout();
        });
    }

    // Preferences > Visualizations > Show the waveform and spectrum: off, the
    // waveform panel is a plain seek slider and the spectrum panel empty,
    // and neither is worked out (the spectrum's switch is the event poll's).
    window.set_show_visualizations(settings.borrow().show_visualizations);
    settings_window.set_show_visualizations(settings.borrow().show_visualizations);
    {
        let settings = settings.clone();
        let store = store.clone();
        let relayout = relayout.clone();
        let window_weak = window.as_weak();
        settings_window.on_show_visualizations_toggled(move |on| {
            settings.borrow_mut().show_visualizations = on;
            settings.borrow().save(&store);
            if let Some(window) = window_weak.upgrade() {
                window.set_show_visualizations(on);
            }
            relayout();
        });
    }

    // The cover behind the focus view: whether, and how much shows.
    {
        let settings = settings.borrow();
        window.set_focus_backdrop(settings.focus_backdrop);
        window.set_focus_backdrop_opacity(settings.focus_backdrop_opacity as f32 / 100.0);
        settings_window.set_focus_backdrop(settings.focus_backdrop);
        settings_window.set_focus_backdrop_opacity(settings.focus_backdrop_opacity as i32);
    }
    {
        let settings = settings.clone();
        let store = store.clone();
        let window_weak = window.as_weak();
        let settings_window_weak = settings_window.as_weak();
        settings_window.on_focus_backdrop_toggled(move |on| {
            settings.borrow_mut().focus_backdrop = on;
            settings.borrow().save(&store);
            if let Some(window) = window_weak.upgrade() {
                window.set_focus_backdrop(on);
            }
            // For the opacity's box, which only takes input while it's on.
            if let Some(settings_window) = settings_window_weak.upgrade() {
                settings_window.set_focus_backdrop(on);
            }
        });
    }
    {
        let settings = settings.clone();
        let store = store.clone();
        let window_weak = window.as_weak();
        let settings_window_weak = settings_window.as_weak();
        settings_window.on_focus_backdrop_opacity_changed(move |percent| {
            let range = crate::settings::FOCUS_BACKDROP_OPACITY;
            let percent = (percent.max(0) as u32).clamp(*range.start(), *range.end());
            settings.borrow_mut().focus_backdrop_opacity = percent;
            settings.borrow().save(&store);
            if let Some(window) = window_weak.upgrade() {
                window.set_focus_backdrop_opacity(percent as f32 / 100.0);
            }
            // Typed past the ends: shown as kept.
            if let Some(settings_window) = settings_window_weak.upgrade() {
                settings_window.set_focus_backdrop_opacity(percent as i32);
            }
        });
    }

    // Applies a structural edit to the panel at `slot_index`, then saves.
    let edit_slot = {
        let state = state.clone();
        let settings = settings.clone();
        let store = store.clone();
        let relayout = relayout.clone();
        Rc::new(move |slot_index: i32, edit: &dyn Fn(&mut Layout, &[usize])| {
            let Some(path) = state
                .borrow()
                .placement
                .slots
                .get(slot_index as usize)
                .map(|slot| slot.path.clone())
            else {
                return;
            };
            edit(&mut settings.borrow_mut().layout, &path);
            settings.borrow().save(&store);
            relayout();
        })
    };

    {
        let state = state.clone();
        let relayout = relayout.clone();
        window.on_panel_area_resized(move |width, height| {
            state.borrow_mut().area = (width, height);
            relayout();
        });
    }
    {
        let notice = notice.clone();
        let state = state.clone();
        let window_weak = window.as_weak();
        window.on_layout_edit_toggled(move || {
            let editing = {
                let mut state = state.borrow_mut();
                state.editing = !state.editing;
                state.drag = None;
                state.panel_drag = None;
                state.editing
            };
            if let Some(window) = window_weak.upgrade() {
                window.set_drop_preview(DropPreview::default());
                window.set_layout_editing(editing);
                if editing {
                    notice.hold("Editing layout: drag the dividers to resize, right-click a panel to change it.");
                } else {
                    notice.release();
                    notice.show("Layout saved.");
                }
            }
        });
    }
    {
        let settings = settings.clone();
        let store = store.clone();
        let relayout = relayout.clone();
        window.on_layout_reset_clicked(move || {
            settings.borrow_mut().layout = Layout::default_with(true, true);
            settings.borrow().save(&store);
            relayout();
        });
    }
    {
        let edit_slot = edit_slot.clone();
        window.on_panel_replace_clicked(move |slot_index, kind_id| {
            if let Some(kind) = PanelKind::from_id(&kind_id) {
                edit_slot(slot_index, &|layout, path| layout.replace(path, kind));
            }
        });
    }
    {
        let edit_slot = edit_slot.clone();
        window.on_panel_split_clicked(move |slot_index, side_by_side| {
            let axis = if side_by_side { Axis::Horizontal } else { Axis::Vertical };
            edit_slot(slot_index, &|layout, path| layout.split(path, axis));
        });
    }
    {
        let edit_slot = edit_slot.clone();
        window.on_panel_add_tab_clicked(move |slot_index| {
            edit_slot(slot_index, &|layout, path| layout.add_tab(path));
        });
    }
    {
        let state = state.clone();
        let settings = settings.clone();
        let store = store.clone();
        let relayout = relayout.clone();
        let window_weak = window.as_weak();
        window.on_tab_drag_released(move || {
            let Some(drag) = state.borrow_mut().tab_drag.take() else {
                return;
            };
            if let Some(window) = window_weak.upgrade() {
                window.set_drop_preview(DropPreview::default());
            }
            let (strip_path, target_path) = {
                let state = state.borrow();
                let Some(strip) = state.placement.tab_strips.get(drag.strip) else {
                    return;
                };
                let target_path = match &drag.target {
                    Some(TabDropTarget::Panel(slot, _)) => {
                        state.placement.slots.get(*slot).map(|slot| slot.path.clone())
                    }
                    _ => None,
                };
                (strip.path.clone(), target_path)
            };
            {
                let layout = &mut settings.borrow_mut().layout;
                match (drag.active, &drag.target) {
                    // A press without a drag is a click: show that tab.
                    (false, _) => layout.set_active_tab(&strip_path, drag.tab),
                    (true, Some(TabDropTarget::Reorder(to))) => {
                        layout.move_tab(&strip_path, drag.tab, *to)
                    }
                    (true, Some(TabDropTarget::Panel(_, drop))) => {
                        let Some(onto) = target_path else {
                            return;
                        };
                        let mut from = strip_path.clone();
                        from.push(drag.tab);
                        layout.drop_panel(&from, &onto, *drop);
                    }
                    (true, None) => return,
                }
            }
            settings.borrow().save(&store);
            relayout();
        });
    }
    {
        let state = state.clone();
        window.on_tab_drag_pressed(move |strip, tab, x, y| {
            state.borrow_mut().tab_drag = Some(TabDrag {
                strip: strip as usize,
                tab: tab as usize,
                pressed_at: (x, y),
                active: false,
                target: None,
            });
        });
    }
    {
        let state = state.clone();
        let window_weak = window.as_weak();
        window.on_tab_drag_moved(move |x, y| {
            let preview = {
                let mut state = state.borrow_mut();
                let state = &mut *state;
                let Some(drag) = state.tab_drag.as_mut() else {
                    return;
                };
                let (px, py) = drag.pressed_at;
                if !drag.active && (x - px).hypot(y - py) < PANEL_DRAG_THRESHOLD {
                    return;
                }
                drag.active = true;
                let Some(strip) = state.placement.tab_strips.get(drag.strip) else {
                    return;
                };
                let r = &strip.rect;
                let in_strip = x >= r.x && x < r.x + r.width && y >= r.y && y < r.y + r.height;
                if in_strip {
                    // Reorder: insert at the tab boundary nearest the pointer.
                    let count = strip.labels.len().max(1);
                    let tab_width = r.width / count as f32;
                    let to = (((x - r.x) / tab_width + 0.5).floor() as usize).min(count);
                    if to == drag.tab || to == drag.tab + 1 {
                        drag.target = None;
                        DropPreview::default()
                    } else {
                        drag.target = Some(TabDropTarget::Reorder(to));
                        DropPreview {
                            visible: true,
                            label: "".into(),
                            x: r.x + to as f32 * tab_width - 1.5,
                            y: r.y,
                            width: 3.0,
                            height: r.height,
                        }
                    }
                } else if state.editing {
                    // Out of the strip onto a panel, like a panel drag. The
                    // tab's own panel (if showing) isn't a target.
                    let mut own = strip.path.clone();
                    own.push(drag.tab);
                    let exclude = state.placement.slots.iter().position(|slot| slot.path == own);
                    match panel_drop_target(&state.placement, x, y, exclude) {
                        Some((index, drop, preview)) => {
                            drag.target = Some(TabDropTarget::Panel(index, drop));
                            preview
                        }
                        None => {
                            drag.target = None;
                            DropPreview::default()
                        }
                    }
                } else {
                    drag.target = None;
                    DropPreview::default()
                }
            };
            if let Some(window) = window_weak.upgrade() {
                window.set_drop_preview(preview);
            }
        });
    }
    {
        let edit_slot = edit_slot.clone();
        window.on_panel_move_clicked(move |slot_index, forward| {
            edit_slot(slot_index, &|layout, path| layout.shift(path, forward));
        });
    }
    {
        let state = state.clone();
        window.on_panel_drag_pressed(move |slot_index, x, y| {
            state.borrow_mut().panel_drag = Some(PanelDrag {
                from: slot_index as usize,
                pressed_at: (x, y),
                active: false,
                target: None,
            });
        });
    }
    {
        let state = state.clone();
        let window_weak = window.as_weak();
        window.on_panel_drag_moved(move |x, y| {
            let preview = {
                let mut state = state.borrow_mut();
                let state = &mut *state;
                let Some(drag) = state.panel_drag.as_mut() else {
                    return;
                };
                let (px, py) = drag.pressed_at;
                if !drag.active && (x - px).hypot(y - py) < PANEL_DRAG_THRESHOLD {
                    return;
                }
                drag.active = true;
                match panel_drop_target(&state.placement, x, y, Some(drag.from)) {
                    Some((index, drop, preview)) => {
                        drag.target = Some((index, drop));
                        preview
                    }
                    // Over itself or outside every panel: nothing to drop on.
                    None => {
                        drag.target = None;
                        DropPreview::default()
                    }
                }
            };
            if let Some(window) = window_weak.upgrade() {
                window.set_drop_preview(preview);
            }
        });
    }
    {
        let notice = notice.clone();
        let state = state.clone();
        let settings = settings.clone();
        let store = store.clone();
        let relayout = relayout.clone();
        let window_weak = window.as_weak();
        window.on_panel_drag_released(move || {
            let Some(drag) = state.borrow_mut().panel_drag.take() else {
                return;
            };
            if let Some(window) = window_weak.upgrade() {
                window.set_drop_preview(DropPreview::default());
            }
            let Some((target, drop)) = drag.target.filter(|_| drag.active) else {
                return;
            };
            let (from, onto, moved) = {
                let state = state.borrow();
                let (Some(from), Some(onto)) =
                    (state.placement.slots.get(drag.from), state.placement.slots.get(target))
                else {
                    return;
                };
                (from.path.clone(), onto.path.clone(), from.kind)
            };
            settings.borrow_mut().layout.drop_panel(&from, &onto, drop);
            settings.borrow().save(&store);
            relayout();
            notice.show(format!("Moved {}.", moved.label()));
        });
    }
    {
        let edit_slot = edit_slot.clone();
        window.on_panel_remove_clicked(move |slot_index| {
            edit_slot(slot_index, &|layout, path| layout.remove(path));
        });
    }
    {
        let state = state.clone();
        window.on_divider_pressed(move |divider_index, pointer| {
            let mut state = state.borrow_mut();
            let start = state
                .placement
                .dividers
                .get(divider_index as usize)
                .and_then(|divider| DragStart::new(divider, &state.placement));
            state.drag = start.map(|start| (start, pointer));
        });
    }
    {
        let state = state.clone();
        let settings = settings.clone();
        let relayout = relayout.clone();
        window.on_divider_moved(move |pointer| {
            let Some((start, pressed_at)) = state.borrow().drag.clone() else {
                return;
            };
            settings.borrow_mut().layout.drag(&start, pointer - pressed_at);
            relayout();
        });
    }
    {
        let state = state.clone();
        let settings = settings.clone();
        let store = store.clone();
        window.on_divider_released(move || {
            if state.borrow_mut().drag.take().is_some() {
                settings.borrow().save(&store);
            }
        });
    }
}

/// How often to ask the windowing system whether the window is out of
/// sight.
const OUT_OF_SIGHT_CHECK_INTERVAL: Duration = Duration::from_millis(250);

/// Whether the windowing system has the main window out of sight, asked of
/// it directly: minimized -- Slint's own flag only follows resizes and
/// occlusion events, and minimizing on X11 brings neither -- or, on
/// Windows, cloaked, as on another virtual desktop, which no event says.
/// Asking X11 is a round trip to the server, so the answer is kept for a
/// moment -- for the window it was asked of: the classic window and a
/// skin's take turns.
#[derive(Default)]
struct OutOfSightCheck {
    /// When it was asked, of which window (its address), and the answer.
    last: Cell<Option<(std::time::Instant, usize, bool)>>,
}

impl OutOfSightCheck {
    fn get(&self, window: &slint::Window) -> bool {
        use slint::winit_030::WinitWindowAccessor;
        let which = std::ptr::from_ref(window) as usize;
        if let Some((at, of, out_of_sight)) = self.last.get() {
            if of == which && at.elapsed() < OUT_OF_SIGHT_CHECK_INTERVAL {
                return out_of_sight;
            }
        }
        let out_of_sight = window.is_minimized()
            || window
                .with_winit_window(|winit| winit.is_minimized())
                .flatten()
                .unwrap_or(false)
            || is_cloaked(window);
        self.last.set(Some((std::time::Instant::now(), which, out_of_sight)));
        out_of_sight
    }
}

/// Watches a skin's window as the classic one is watched: every frame
/// drawn told to `frames`, the GPU's errors survived (see
/// `report_renderer`), and whether it's covered kept in `occluded`.
fn watch_skin_window(window: &slint::Window, frames: Rc<FrameWatch>, occluded: Rc<Cell<bool>>) {
    use slint::winit_030::{winit::event::WindowEvent, EventResult, WinitWindowAccessor};
    let result = window.set_rendering_notifier(move |state, api| match state {
        slint::RenderingState::AfterRendering => frames.drawn(),
        slint::RenderingState::RenderingSetup => {
            if let slint::GraphicsAPI::WGPU30 { device, .. } = api {
                survive_gpu_errors(device);
            }
        }
        _ => {}
    });
    if let Err(e) = result {
        tracing::debug!("skin window: no rendering notifier: {e}");
    }
    window.on_winit_window_event(move |_, event| {
        if let WindowEvent::Occluded(now) = event {
            occluded.set(*now);
        }
        EventResult::Propagate
    });
}

/// Whether Windows keeps the window from being shown though it's open --
/// on another virtual desktop, say.
#[cfg(windows)]
fn is_cloaked(window: &slint::Window) -> bool {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
    let Some(hwnd) = native_window_handle(window) else {
        return false;
    };
    let mut cloaked = 0u32;
    // SAFETY: a live window's handle, and a buffer of the size given.
    let result = unsafe {
        DwmGetWindowAttribute(
            HWND(hwnd),
            DWMWA_CLOAKED,
            (&mut cloaked as *mut u32).cast(),
            size_of::<u32>() as u32,
        )
    };
    result.is_ok() && cloaked != 0
}

#[cfg(not(windows))]
fn is_cloaked(_window: &slint::Window) -> bool {
    false
}

/// How long a change may go without a frame before one is asked for
/// outright: what changed may not be on screen (no seekbar in the layout,
/// a silent spectrum), and then nothing else asks.
const PROBE_AFTER: Duration = Duration::from_millis(250);

/// How long a change may wait for a frame before the window is taken to
/// be out of sight -- a visible one draws the frame asked for at once.
const STARVED_AFTER: Duration = Duration::from_secs(1);

/// The track being listened to: how long it has really been listened to
/// (not where it was skipped to), counted as a play once that's half the
/// track (at most four minutes), and logged for the statistics -- its time
/// kept up to date as it goes on.
struct Listening {
    play: crate::stats::Play,
    path: PathBuf,
    threshold: Duration,
    listened: Duration,
    last_position: Option<Duration>,
    /// The play's row in the log, once counted.
    log_id: Option<i64>,
    saved_seconds: i64,
    /// The play as Last.fm takes it (started now), or `None` for a song it
    /// wouldn't (see `lastfm::Scrobble::of`).
    scrobble: Option<crate::lastfm::Scrobble>,
}

impl Listening {
    /// Saving the time listened every this many seconds of it.
    const SAVE_EVERY: i64 = 15;

    fn new(track: &engine::Track) -> Self {
        let m = &track.metadata;
        let started = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
        Self {
            scrobble: crate::lastfm::Scrobble::of(track, started),
            play: crate::stats::Play {
                played_at: 0,
                path: track.path.to_string_lossy().into_owned(),
                title: m.title.clone(),
                artist: m.artist.clone(),
                album: m.album.clone(),
                genre: m.genre.clone(),
                seconds: 0,
            },
            path: track.path.clone(),
            threshold: (m.duration / 2).min(Duration::from_secs(240)).max(Duration::from_secs(1)),
            listened: Duration::ZERO,
            last_position: None,
            log_id: None,
            saved_seconds: 0,
        }
    }

    /// The playback position now, and whether it's playing. `true` the
    /// moment it counts as a play.
    fn tick(&mut self, position: Duration, playing: bool, store: &Store) -> bool {
        // Only time that passed while playing: not a seek, not a pause.
        if let Some(last) = self.last_position.replace(position) {
            let step = position.saturating_sub(last);
            if playing && position > last && step <= Duration::from_secs(3) {
                self.listened += step;
            }
        }
        let seconds = self.listened.as_secs() as i64;
        match self.log_id {
            None if self.listened >= self.threshold => {
                let now = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0, |d| d.as_secs() as i64);
                store.record_play(&self.path, now);
                self.play.played_at = now;
                self.play.seconds = seconds;
                self.log_id = store.log_play(&self.play);
                self.saved_seconds = seconds;
                return true;
            }
            Some(id) if seconds - self.saved_seconds >= Self::SAVE_EVERY => {
                store.set_play_seconds(id, seconds);
                self.saved_seconds = seconds;
            }
            _ => {}
        }
        false
    }

    /// The track is over: its last listened time saved.
    fn finish(self, store: &Store) {
        if let Some(id) = self.log_id {
            let seconds = self.listened.as_secs() as i64;
            if seconds != self.saved_seconds {
                store.set_play_seconds(id, seconds);
            }
        }
    }
}

/// Notices a window that isn't being drawn although its contents changed:
/// a Wayland compositor stops asking a minimized or covered window for
/// frames, and doesn't otherwise say it's out of sight.
#[derive(Default)]
struct FrameWatch {
    /// Only once a frame has been reported at all: drawing on the CPU,
    /// they may never be.
    watching: Cell<bool>,
    /// The oldest change no frame has shown yet.
    waiting_since: Cell<Option<std::time::Instant>>,
    /// Whether a frame has been asked for during this wait.
    probed: Cell<bool>,
}

impl FrameWatch {
    /// Something on screen may have changed.
    fn changed(&self) {
        if self.waiting_since.get().is_none() {
            self.waiting_since.set(Some(std::time::Instant::now()));
            self.probed.set(false);
        }
    }

    fn drawn(&self) {
        self.watching.set(true);
        self.waiting_since.set(None);
    }

    /// Whether to ask for a frame now: once per wait, when nothing has
    /// drawn one for a while. A window that can be seen draws it, which
    /// ends the wait; one that can't, doesn't.
    fn take_probe(&self) -> bool {
        self.take_probe_at(std::time::Instant::now())
    }

    fn take_probe_at(&self, now: std::time::Instant) -> bool {
        let due = self.watching.get()
            && !self.probed.get()
            && self
                .waiting_since
                .get()
                .is_some_and(|since| now.saturating_duration_since(since) >= PROBE_AFTER);
        if due {
            self.probed.set(true);
        }
        due
    }

    /// Whether a change has gone undrawn for long.
    fn starved(&self) -> bool {
        self.starved_at(std::time::Instant::now())
    }

    fn starved_at(&self, now: std::time::Instant) -> bool {
        self.watching.get()
            && self
                .waiting_since
                .get()
                .is_some_and(|since| now.saturating_duration_since(since) >= STARVED_AFTER)
    }
}

/// What the spectrum panel draws: its last frame, drawn into an image for
/// the plot it's shown in (see `spectrum_bars`).
struct SpectrumDisplay {
    window: slint::Weak<MainWindow>,
    plot: Cell<Option<spectrum_bars::Plot>>,
    /// The last (bars, peaks), drawn again when the plot changes.
    frame: RefCell<(Vec<f32>, Vec<f32>)>,
    /// Drawn into in turn: while one is on screen (shared with Slint, so
    /// drawing into it would copy it), the other one -- let go of by Slint
    /// once it was replaced -- takes the next frame without allocating.
    buffers: RefCell<[SharedPixelBuffer<Rgba8Pixel>; 2]>,
    next: Cell<usize>,
}

impl SpectrumDisplay {
    fn new(window: &MainWindow) -> Self {
        Self {
            window: window.as_weak(),
            plot: Cell::new(None),
            frame: RefCell::new((Vec::new(), Vec::new())),
            buffers: RefCell::new([SharedPixelBuffer::new(0, 0), SharedPixelBuffer::new(0, 0)]),
            next: Cell::new(0),
        }
    }

    fn show(&self, bars: Vec<f32>, peaks: Vec<f32>) {
        *self.frame.borrow_mut() = (bars, peaks);
        self.draw();
    }

    fn plot_changed(&self, plot: ui::SpectrumPlot) {
        let plot = spectrum_bars::Plot {
            height: plot.height.max(0) as usize,
            scale: plot.scale,
            bar: plot.bar,
            accent: plot.accent,
        };
        if self.plot.replace(Some(plot)) != Some(plot) {
            self.draw();
        }
    }

    fn draw(&self) {
        let (Some(window), Some(plot)) = (self.window.upgrade(), self.plot.get()) else {
            return;
        };
        let frame = self.frame.borrow();
        let (width, height) = (frame.0.len(), plot.height);
        if width == 0 || height == 0 {
            window.set_spectrum_bars(slint::Image::default());
            return;
        }
        let mut buffers = self.buffers.borrow_mut();
        let buffer = &mut buffers[self.next.get()];
        if (buffer.width() as usize, buffer.height() as usize) != (width, height) {
            *buffer = SharedPixelBuffer::new(width as u32, height as u32);
        }
        spectrum_bars::draw(buffer.make_mut_slice(), &plot, &frame.0, &frame.1);
        window.set_spectrum_bars(slint::Image::from_rgba8_premultiplied(buffer.clone()));
        self.next.set(1 - self.next.get());
    }
}

/// Makes `model` hold `rows`, updating changed rows in place when the
/// length is unchanged so a repeater bound to it keeps its elements (and
/// their state, like the playlist's scroll position).
pub(crate) fn sync_model<T: Clone + PartialEq + 'static>(model: &VecModel<T>, rows: Vec<T>) {
    if model.row_count() != rows.len() {
        model.set_vec(rows);
        return;
    }
    for (i, row) in rows.into_iter().enumerate() {
        if model.row_data(i).as_ref() != Some(&row) {
            model.set_row_data(i, row);
        }
    }
}

fn refresh_playlist_rows(
    playlist_model: &Rc<VecModel<PlaylistRow>>,
    playlist_view_state: &Rc<RefCell<PlaylistViewState>>,
) {
    let started = std::time::Instant::now();
    let mut state = playlist_view_state.borrow_mut();
    let state = &mut *state;
    let rows = if state.list_view {
        build_list_rows(&state.tracks, state.current_index, &state.search_query, &mut state.covers)
    } else {
        build_grouped_rows(
            &state.tracks,
            state.current_index,
            &state.search_query,
            state.grouping,
            state.smart_grouping,
            &state.collapsed,
            &mut state.covers,
        )
    };
    let rows: Vec<PlaylistRow> = rows
        .into_iter()
        .map(|mut row| {
            row.is_selected = !row.is_header && state.selected.contains(&(row.track_index as usize));
            row
        })
        .collect();
    let count = rows.len();
    state.current_rows = current_rows(&rows, state.tracks.len());
    // Row by row: what didn't change keeps its elements instead of every
    // row the list shows being replaced.
    sync_model(playlist_model, rows);
    tracing::debug!("playlist rows refreshed: {count} in {:.2?}", started.elapsed());
}

/// Moves the "playing" mark to track `index`, on just the rows that show
/// it (see `PlaylistViewState::current_rows`): building every row again
/// for it took ~7ms per 500 tracks, on every skip.
fn show_current_track(
    playlist_model: &VecModel<PlaylistRow>,
    playlist_view_state: &RefCell<PlaylistViewState>,
    index: usize,
) {
    let mut state = playlist_view_state.borrow_mut();
    let previous = state.current_index.replace(index);
    let row_of = |track: Option<usize>| track.and_then(|track| state.current_rows.get(track).copied().flatten());
    let (old_row, new_row) = (row_of(previous), row_of(Some(index)));
    let mark = |row: Option<usize>, current: bool| {
        let Some(row) = row else {
            return;
        };
        if let Some(mut data) = playlist_model.row_data(row).filter(|data| data.is_current != current) {
            data.is_current = current;
            playlist_model.set_row_data(row, data);
        }
    };
    if old_row != new_row {
        mark(old_row, false);
    }
    mark(new_row, true);
}

/// Pixel offset of the now-playing track row from the top of the playlist.
/// Row heights must match `playlist_view.slint` (64px headers, 22px tracks).
fn current_row_offset(playlist_model: &VecModel<PlaylistRow>) -> Option<f32> {
    let mut y = 0.0;
    for row in playlist_model.iter() {
        if row.is_current && !row.is_header {
            return Some(y);
        }
        y += if row.is_header { 64.0 } else { 22.0 };
    }
    None
}

/// The files a row action on `index` applies to (see `targets`).
fn selected_track_paths(state: &PlaylistViewState, index: usize) -> Vec<PathBuf> {
    state.targets(index).iter().filter_map(|&i| state.tracks.get(i)).map(|t| t.path.clone()).collect()
}

/// The paths a Copy/Cut on `index` takes, one per line.
fn selected_paths(state: &PlaylistViewState, index: usize) -> String {
    state
        .targets(index)
        .iter()
        .filter_map(|&i| state.tracks.get(i))
        .map(|t| t.path.display().to_string())
        .collect::<Vec<_>>()
        .join("\n")
}

fn refresh_theme_list(
    settings_window: &SettingsWindow,
    registry: &ThemeRegistry,
    current_id: &str,
) {
    let entries: Vec<ThemeListEntry> = registry
        .entries
        .iter()
        .map(|entry| ThemeListEntry {
            id: entry.id.clone().into(),
            label: entry.label.clone().into(),
            swatch: entry.colors.accent,
            is_current: entry.id == current_id,
            is_custom: entry.is_custom,
        })
        .collect();
    settings_window.set_themes(ModelRc::from(Rc::new(VecModel::from(entries))));
    settings_window.set_current_theme_is_custom(
        registry
            .find(current_id)
            .map(|e| e.is_custom)
            .unwrap_or(false),
    );
}

fn set_editor_fields(editor: &ThemeEditorWindow, colors: &ThemeColors) {
    for (key, _) in ThemeColors::FIELDS {
        let color = colors.get(key).expect("field key must be valid");
        set_editor_swatch(editor, key, color);
        set_editor_value(editor, key, theme::color_to_hex(color));
    }
}

/// A theme colour's name, as the editor labels it, for the colour
/// picker's title.
fn theme_field_label(key: &str) -> &'static str {
    match key {
        "bg_base" => "Background",
        "bg_raised" => "Panel background",
        "bg_sunken" => "Sunken background",
        "text_primary" => "Text",
        "text_muted" => "Muted text",
        "accent" => "Accent",
        "accent_text" => "Accent text",
        "waveform_unplayed" => "Waveform",
        "spectrum_bar" => "Spectrum bar",
        _ => "Theme",
    }
}

fn set_editor_swatch(editor: &ThemeEditorWindow, key: &str, color: slint::Color) {
    match key {
        "bg_base" => editor.set_swatch_bg_base(color),
        "bg_raised" => editor.set_swatch_bg_raised(color),
        "bg_sunken" => editor.set_swatch_bg_sunken(color),
        "text_primary" => editor.set_swatch_text_primary(color),
        "text_muted" => editor.set_swatch_text_muted(color),
        "accent" => editor.set_swatch_accent(color),
        "accent_text" => editor.set_swatch_accent_text(color),
        "waveform_unplayed" => editor.set_swatch_waveform_unplayed(color),
        "spectrum_bar" => editor.set_swatch_spectrum_bar(color),
        _ => {}
    }
}

fn set_editor_value(editor: &ThemeEditorWindow, key: &str, value: String) {
    match key {
        "bg_base" => editor.set_value_bg_base(value.into()),
        "bg_raised" => editor.set_value_bg_raised(value.into()),
        "bg_sunken" => editor.set_value_bg_sunken(value.into()),
        "text_primary" => editor.set_value_text_primary(value.into()),
        "text_muted" => editor.set_value_text_muted(value.into()),
        "accent" => editor.set_value_accent(value.into()),
        "accent_text" => editor.set_value_accent_text(value.into()),
        "waveform_unplayed" => editor.set_value_waveform_unplayed(value.into()),
        "spectrum_bar" => editor.set_value_spectrum_bar(value.into()),
        _ => {}
    }
}

#[allow(clippy::too_many_arguments)]
fn apply_event(
    window: &MainWindow,
    playlist_model: &Rc<VecModel<PlaylistRow>>,
    playlist_view_state: &Rc<RefCell<PlaylistViewState>>,
    current_track: &Rc<RefCell<Option<Track>>>,
    store: &Store,
    presence: &PresenceClient,
    track_panels: &TrackPanels,
    clock: &PlaybackClock,
    playlists: &Playlists,
    event: EngineEvent,
) {
    match event {
        EngineEvent::TrackChanged { index, track } => {
            let record = record_for(&playlist_view_state.borrow(), Some(index), &track);
            track_panels.track_changed(window, &track, record);
            window.set_duration_seconds(track.metadata.duration.as_secs_f32());
            window.set_duration_text(format_duration(track.metadata.duration).into());
            // "Artist - Title - Album", as in the reference status bar.
            window.set_status_text(
                [&track.metadata.artist, &track.metadata.title, &track.metadata.album]
                    .into_iter()
                    .filter(|part| !part.is_empty())
                    .map(String::as_str)
                    .collect::<Vec<_>>()
                    .join(" - ")
                    .into(),
            );
            // Reset right away rather than waiting for the clock to catch
            // up -- otherwise a RepeatOne/RepeatAll loop back onto the same
            // track briefly keeps showing the old end position.
            window.set_position_seconds(0.0);
            window.set_position_text(format_duration(Duration::ZERO).into());
            show_remaining(window);
            window.set_waveform_paths(ModelRc::default());
            // Not just `PlaybackStateChanged`: advancing to the next track
            // while already playing doesn't re-fire that event (the state
            // didn't change), so this is the only reliable place to update
            // presence for a plain track-to-track advance.
            send_presence_for_track(presence, &track, Duration::ZERO, window.get_is_playing());
            *current_track.borrow_mut() = Some(*track);
            show_current_track(playlist_model, playlist_view_state, index);
        }
        EngineEvent::PlaybackStateChanged(state) => {
            window.set_is_playing(state == PlaybackState::Playing);
            // Now, before the record starts turning from it.
            if state == PlaybackState::Playing {
                track_panels.vinyl_clock.tick();
            }
            match state {
                PlaybackState::Stopped => {
                    presence.send(PresenceCommand::Cleared);
                    track_panels.stopped(window);
                }
                PlaybackState::Playing | PlaybackState::Paused => {
                    // Played again after a stop: the same track, so no
                    // track change comes -- show it again (its record put
                    // back on, its title, info, lyrics and cover).
                    if track_panels.cleared_by_stop() {
                        if let Some(track) = current_track.borrow().clone() {
                            let record = {
                                let state = playlist_view_state.borrow();
                                record_for(&state, state.current_index, &track)
                            };
                            track_panels.track_changed(window, &track, record);
                        }
                    }
                    if let Some(track) = current_track.borrow().clone() {
                        send_presence_for_track(
                            presence,
                            &track,
                            clock.position(),
                            state == PlaybackState::Playing,
                        );
                    }
                }
            }
        }
        EngineEvent::Error(message) => {
            window.set_loading_active(false);
            window.set_status_text(format!("Error: {message}").into());
        }
        EngineEvent::Underrun { total } => {
            // The 1st, 2nd, 4th, 8th, ...: a machine that stays too busy
            // doesn't flood the log.
            if total.is_power_of_two() {
                tracing::warn!("audio output ran dry ({total} times so far): the system was too busy to keep up");
            }
        }
        EngineEvent::PlaylistUpdated {
            tracks,
            current_index,
            playlist_id,
        } => {
            window.set_loading_active(false);
            playlists.engine_reported(playlist_id);
            let track_count = tracks.len();
            // Only when the playlist's contents or order changed.
            let same_paths = {
                let state = playlist_view_state.borrow();
                state.tracks.len() == tracks.len()
                    && state.tracks.iter().zip(&tracks).all(|(a, b)| a.path == b.path)
            };
            if !same_paths && playlist_id != TEMP_PLAYLIST_ID {
                // To the playlist the engine says this is -- an update
                // still in flight after a switch belongs to the old one.
                // The media library's throwaway playlist (issue #37) is
                // never saved.
                store.save_playlist(playlist_id, &tracks.iter().map(|t| t.path.clone()).collect::<Vec<_>>());
            }
            *current_track.borrow_mut() = current_index.and_then(|i| tracks.get(i).cloned());
            {
                let mut state = playlist_view_state.borrow_mut();
                state.tracks = tracks;
                state.current_index = current_index;
                // Indices mean other tracks now.
                state.selected.clear();
                state.anchor = None;
                // Keep the images of covers still in use; drop the rest.
                let state = &mut *state;
                state.covers.retain_used(&state.tracks);
            }
            refresh_playlist_rows(playlist_model, playlist_view_state);
            window.set_status_text(format!("{track_count} track(s) loaded").into());
            window.set_playlist_summary(playlist_summary(&playlist_view_state.borrow().tracks).into());
        }
        EngineEvent::LoadProgress { done, total } => {
            window.set_status_text(format!("Loading playlist\u{2026} {done}/{total}").into());
            // Also covers loads started elsewhere (the media library).
            let title = if window.get_loading_active() && window.get_loading_title() != "Scanning folder\u{2026}" {
                window.get_loading_title().to_string()
            } else {
                "Loading playlist\u{2026}".to_string()
            };
            show_loading(window, &title, done, total);
        }
        // Kept, so it's measured once (see `wire_loudness`).
        EngineEvent::LoudnessMeasured(known) => store.save_loudness(&known),
        EngineEvent::WaveformReady { index, channels } => {
            if playlist_view_state.borrow().current_index == Some(index) {
                let paths: Vec<slint::SharedString> =
                    channels.iter().map(|c| waveform_outline_path(c).into()).collect();
                let bucket_count = channels.first().map_or(1, |c| c.max.len().max(1));
                window.set_waveform_bucket_count(bucket_count as i32);
                window.set_waveform_paths(ModelRc::from(Rc::new(VecModel::from(paths))));
            }
        }
        // Coalesced and applied by the poll timer instead (see `wire`).
        EngineEvent::SpectrumUpdate { .. }
        | EngineEvent::StopAfterCurrentChanged(_)
        | EngineEvent::OutputDeviceChanged { .. }
        | EngineEvent::QueueUpdated { .. } => {}
    }
}



fn send_presence_for_track(
    presence: &PresenceClient,
    track: &Track,
    elapsed: Duration,
    is_playing: bool,
) {
    presence.send(PresenceCommand::NowPlaying(NowPlaying {
        title: track.metadata.title.clone(),
        artist: track.metadata.artist.clone(),
        album: track.metadata.album.clone(),
        elapsed,
        is_playing,
    }));
}

/// Syncs the transport bar's Shuffle/Repeat button state to `mode` --
/// `loop-active` lights up the button for either repeat sub-state,
/// `repeat-one-active` additionally selects the "1"-badged icon.
fn sync_playback_mode_window(window: &MainWindow, mode: PlaybackMode) {
    window.set_shuffle_active(mode == PlaybackMode::Shuffle);
    window.set_loop_active(matches!(
        mode,
        PlaybackMode::RepeatAll | PlaybackMode::RepeatOne
    ));
    window.set_repeat_one_active(mode == PlaybackMode::RepeatOne);
}

fn presence_status_label(enabled: bool, connected: bool) -> &'static str {
    if !enabled {
        "Disabled"
    } else if connected {
        "Connected"
    } else {
        "Not connected"
    }
}

fn spectrum_channel_from_label(label: &str) -> engine::SpectrumChannelMode {
    match label {
        "Left" => engine::SpectrumChannelMode::Left,
        "Right" => engine::SpectrumChannelMode::Right,
        _ => engine::SpectrumChannelMode::All,
    }
}


#[cfg(test)]
mod tests {
    use super::*;

    /// Quitting part-way through a track (`UiHandles::quit` finishing it)
    /// keeps every second listened -- the poll only saves every
    /// `Listening::SAVE_EVERY` seconds, so the last few were lost.
    #[test]
    fn finishing_a_track_keeps_its_last_seconds() {
        let store = Store::open_in_memory().unwrap();
        let mut track = Track { path: PathBuf::from("/m/song.flac"), metadata: Default::default() };
        track.metadata.duration = Duration::from_secs(60);
        let mut listening = Listening::new(&track);
        // A second at a time: counted as a play at half the track (30 s),
        // then saved again at 45 s; quit at 50 s.
        let counted: Vec<u64> = (0..=50).filter(|&second| listening.tick(Duration::from_secs(second), true, &store)).collect();
        assert_eq!(counted, [30], "counted once, at half the track");
        let seconds = || store.plays_between(0, i64::MAX).iter().map(|play| play.seconds).collect::<Vec<_>>();
        assert_eq!(seconds(), vec![45]);
        listening.finish(&store);
        assert_eq!(seconds(), vec![50]);
    }

    #[test]
    fn a_change_left_undrawn_for_a_second_means_out_of_sight() {
        let frames = FrameWatch::default();
        frames.changed();
        let since = frames.waiting_since.get().unwrap();
        // No frame reported yet at all: can't tell, so never starved.
        assert!(!frames.starved_at(since + STARVED_AFTER));

        frames.drawn();
        frames.changed();
        let since = frames.waiting_since.get().unwrap();
        // Later changes keep the oldest undrawn one.
        frames.changed();
        assert_eq!(frames.waiting_since.get(), Some(since));
        // A frame is asked for once, after a while without one.
        assert!(!frames.take_probe_at(since + PROBE_AFTER / 2));
        assert!(frames.take_probe_at(since + PROBE_AFTER));
        assert!(!frames.take_probe_at(since + PROBE_AFTER * 2));
        assert!(!frames.starved_at(since + STARVED_AFTER / 2));
        assert!(frames.starved_at(since + STARVED_AFTER));

        // A frame shows it all; the next wait may ask again.
        frames.drawn();
        assert!(!frames.starved_at(since + STARVED_AFTER * 2));
        frames.changed();
        let since = frames.waiting_since.get().unwrap();
        assert!(frames.take_probe_at(since + PROBE_AFTER));
    }
    use engine::TrackMetadata;

    #[test]
    fn versions_show_their_pre_release_by_name() {
        assert_eq!(display_version("0.7.1-alpha"), "0.7.1 Alpha");
        assert_eq!(display_version("1.0.0-beta.2"), "1.0.0 Beta.2");
        assert_eq!(display_version("0.7.1"), "0.7.1");
    }

    #[test]
    fn now_playing_text_matches_issue_10_and_skips_missing_tags() {
        let track = |number, artist: &str, album: &str| Track {
            path: PathBuf::from("/m/x.flac"),
            metadata: TrackMetadata {
                title: "Helpless [Mix Cut]".into(),
                artist: artist.into(),
                album: album.into(),
                track_number: number,
                duration: Duration::from_secs(403),
                ..Default::default()
            },
        };
        assert_eq!(
            now_playing_text(&track(Some(1), "Alexander Popov & Myon", "Trance World, Vol. 16")),
            "01. Helpless [Mix Cut] (6:43) \u{2022} Alexander Popov & Myon \u{2022} Trance World, Vol. 16"
        );
        assert_eq!(now_playing_text(&track(None, "", "")), "Helpless [Mix Cut] (6:43)");
    }

    #[test]
    fn spectrum_notes_span_f_sharp_0_to_a8() {
        let notes = spectrum_notes(18, 117);
        assert_eq!(notes.first().unwrap().name, "F#0");
        assert_eq!(notes.last().unwrap().name, "A8");
        let c4 = notes.iter().find(|n| n.name == "C4").unwrap();
        assert!(c4.octave_start && !c4.sharp);
        assert!(notes.iter().find(|n| n.name == "A#3").unwrap().sharp);
    }

    #[test]
    fn waveform_outline_goes_along_the_top_then_back_along_the_bottom() {
        let channel = engine::WaveformChannel {
            max: vec![0.5, 1.0],
            min: vec![-0.25, -1.0],
        };
        assert_eq!(
            waveform_outline_path(&channel),
            "M 0 -0.500 L 1 -1.000 L 1 1.000 L 0 0.250 Z"
        );
    }

    /// Visualizations off in the default layout: the bottom is one slim
    /// bar -- the seek slider and the playback options -- with no cover
    /// beside it (the ART tab still has it), and the panels above get the
    /// rest. On again, everything is back where it was.
    #[test]
    fn visualizations_off_leave_one_slim_bar_at_the_bottom() {
        let layout = Layout::default_with(true, true);
        let (width, height) = (1384.0, 724.0);
        let kinds = |p: &Placement| p.slots.iter().map(|s| s.kind).collect::<Vec<_>>();
        let slot = |p: &Placement, kind: PanelKind| p.slots.iter().find(|s| s.kind == kind).map(|s| s.rect);

        let off = layout.place_hiding(width, height, &hidden_panels(&layout, false));
        for gone in [PanelKind::Spectrum, PanelKind::Waveform] {
            assert!(!kinds(&off).contains(&gone), "{gone:?} still shown");
        }
        // The cover is only in the ART tab now, not at the bottom.
        let covers: Vec<_> = off.slots.iter().filter(|s| s.kind == PanelKind::AlbumArt).collect();
        assert!(covers.iter().all(|s| s.rect.y < height / 2.0), "a cover still at the bottom");
        // The seek bar and the playback options share one slim row, both
        // their usual height, at the very bottom above the status bar.
        let seek = slot(&off, PanelKind::SeekSlider).unwrap();
        let options = slot(&off, PanelKind::PlaybackOptions).unwrap();
        let status = slot(&off, PanelKind::StatusBar).unwrap();
        assert_eq!(seek.height, 22.0);
        assert_eq!((options.y, options.height), (seek.y, seek.height));
        assert!(options.width > 100.0, "the options squeezed: {}", options.width);
        assert_eq!(seek.y + seek.height, status.y);
        assert_eq!(status.y + status.height, height);
        // The playlist above takes everything else.
        let playlist = slot(&off, PanelKind::Playlist).unwrap();
        assert_eq!(playlist.y + playlist.height, seek.y);

        let on = layout.place_hiding(width, height, &hidden_panels(&layout, true));
        assert_eq!(on.slots, layout.place(width, height).slots);
        assert!(slot(&on, PanelKind::Playlist).unwrap().height + 200.0 < playlist.height);
    }

    /// A cover that's nowhere else stays when the visualizations go off;
    /// so does the waveform (as a plain seek bar) without a seek slider.
    #[test]
    fn visualizations_off_keep_what_has_nowhere_else_to_be() {
        let layout = Layout {
            root: crate::layout::Node::Split {
                axis: Axis::Vertical,
                children: [(PanelKind::AlbumArt, 1.0), (PanelKind::Waveform, 0.0), (PanelKind::Spectrum, 0.0)]
                    .into_iter()
                    .map(|(kind, weight)| crate::layout::Child {
                        size: if weight > 0.0 { crate::layout::Size::Weight(weight) } else { crate::layout::Size::Fixed(80.0) },
                        node: crate::layout::Node::Panel(kind),
                    })
                    .collect(),
            },
            version: crate::layout::LAYOUT_VERSION,
        };
        assert_eq!(hidden_panels(&layout, false), [PanelKind::Spectrum]);
        assert!(hidden_panels(&layout, true).is_empty());

        // A cover of its own beside the playlist, with an ART tab too: it
        // stays.
        use crate::layout::{Child, Node, Size};
        let layout = Layout {
            root: Node::Split {
                axis: Axis::Vertical,
                children: vec![
                    Child {
                        size: Size::Weight(1.0),
                        node: Node::Split {
                            axis: Axis::Horizontal,
                            children: vec![
                                Child { size: Size::Weight(1.0), node: Node::Tabs { tabs: vec![Node::Panel(PanelKind::AlbumArt)], active: 0 } },
                                Child { size: Size::Weight(1.0), node: Node::Panel(PanelKind::Playlist) },
                                Child { size: Size::Weight(1.0), node: Node::Panel(PanelKind::AlbumArt) },
                            ],
                        },
                    },
                    Child { size: Size::Fixed(80.0), node: Node::Panel(PanelKind::Spectrum) },
                ],
            },
            version: crate::layout::LAYOUT_VERSION,
        };
        assert_eq!(hidden_panels(&layout, false), [PanelKind::Spectrum]);
    }
}
