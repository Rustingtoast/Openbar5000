//! The user's preferences ([`Settings`]), saved in the database's
//! `settings` table, and where the app keeps its files ([`config_dir`]).

use crate::artist_info::{LookupOptions, WIKIPEDIA_LANGUAGES};
use crate::layout::Layout;
use crate::playlist_rows::{PlaylistGrouping, SortMode};
use crate::store::Store;
use engine::{EqualizerSettings, LoudnessMode, PlaybackMode, SpectrumChannelMode, SpectrumConfig, EQ_MAX_DB};
use std::path::PathBuf;

/// Persisted, user-facing toggles and preferences. Backed by the `settings`
/// table in [`Store`] -- a flat key/value table, so adding a new field here
/// never needs a schema migration.
#[derive(Debug, Clone)]
pub struct Settings {
    /// Pre-panels visibility toggles: now only seed the default `layout`
    /// for settings saved before layouts existed.
    pub show_waveform: bool,
    pub show_spectrum: bool,
    /// The main window's panel arrangement (issue #22).
    pub layout: Layout,
    /// The user's own arrangement, kept when they chose one of View >
    /// Layouts to go back to ("My Layout").
    pub own_layout: Option<Layout>,
    /// Whether `layout` came from View > Layouts (a layout offered, or a
    /// file opened), changed since or not: not the user's own, so choosing
    /// another doesn't put it in `own_layout`'s place.
    pub layout_chosen: bool,
    /// The skin shown instead of the classic window (`crate::skins`): its
    /// id, "" for none.
    pub skin: String,
    pub theme_id: String,
    pub spectrum: SpectrumConfig,
    pub playback_mode: PlaybackMode,
    /// Shuffle draws whole albums (Playback > Shuffle by Album).
    pub shuffle_albums: bool,
    /// The last pattern files were renamed by (see `rename_files`).
    pub rename_pattern: String,
    /// Global hotkeys: `id=combo;...` (see `global_hotkeys`); "" for none.
    pub global_hotkeys: String,
    /// Even loudness across songs (Preferences > Output; per song by
    /// default).
    pub loudness: LoudnessMode,
    /// Crossfading songs (Preferences > Output; on by default, a switch
    /// there turns it off).
    pub crossfade: bool,
    /// The fade's length in seconds, 1 to `engine::MAX_CROSSFADE_SECONDS`
    /// (5 by default); kept while crossfading is off.
    pub crossfade_seconds: u32,
    /// Whether songs of the same album crossfade too (off by default).
    pub crossfade_within_albums: bool,
    pub playlist_grouping: PlaylistGrouping,
    /// Smart grouping (Preferences > Appearance; off by default): albums
    /// matched loosely and their tracks gathered together (see
    /// `playlist_rows::smart_order`).
    pub playlist_smart_grouping: bool,
    /// Holiday logos (issue #23); Pride Month shows regardless.
    pub holiday_logos: bool,
    /// Dynamic performance adjustment (Preferences > Visualizations; on by
    /// default): the frame rates start held at 30 fps, rise once the system
    /// shows it has room to spare, and back off while it's at its limit
    /// (see `load_guard`).
    pub dynamic_performance: bool,
    /// The waveform and spectrum (Preferences > Visualizations; on by
    /// default): off, neither is computed or drawn, and the bottom row is
    /// one slim bar, its room given to the panels above.
    pub show_visualizations: bool,
    /// Pride flags mode: a different pride flag behind the logo each
    /// month.
    pub holiday_special_mode: bool,
    /// The icon chosen in Preferences > Appearance (`logo_files::ICONS`).
    pub logo_icon: String,
    /// A version of it to show always ("christmas", "flag-02"), whatever
    /// the date; empty to follow the calendar.
    pub logo_pinned: String,
    /// The playlist shown (issue #33; see `playlists`).
    pub active_playlist: i64,
    /// The Sorting menu's kept sort order.
    pub playlist_sort: SortMode,
    /// Plain song list instead of album groups (Preferences > Appearance).
    pub playlist_list_view: bool,
    /// How often the spectrum/seekbar redraw while playing: one of
    /// `FPS_CHOICES` (caps the redraw rate; see `wiring::poll_interval`).
    pub visualization_fps: u32,
    /// Off by default: it does nothing until the user supplies their own
    /// Discord Application client ID (see `discord_client_id`), which only
    /// they can create -- see README for the one-time setup steps.
    pub discord_presence_enabled: bool,
    pub discord_client_id: String,
    /// Last.fm (see `lastfm`): the account connected ("" for none) and the
    /// session key Last.fm gave for it, which stands for the user's
    /// permission -- not their password, which the app never sees.
    pub lastfm_user: String,
    pub lastfm_session: String,
    /// An API account of the user's own, for a build made without one
    /// (see `lastfm::credentials`).
    pub lastfm_api_key: String,
    pub lastfm_api_secret: String,
    /// The now-playing file for stream overlays (issue #2, see
    /// `now_playing_file`): written while on and given a path.
    pub now_playing_file_enabled: bool,
    pub now_playing_file_path: String,
    /// Whether an artist lookup also fetches a biography and photo from
    /// Wikipedia (MusicBrainz is always used to identify the artist).
    pub artist_wikipedia: bool,
    /// Wikipedia edition to read (falls back to English).
    pub artist_wikipedia_language: String,
    /// The VNL panel's record on a 1980s deck, like the Vintage Equalizer
    /// (issue #40); toggled on the panel.
    pub vinyl_vintage: bool,
    /// The lyrics' look (Preferences > Lyrics).
    pub lyrics: crate::lyrics_look::LyricsLook,
    /// The focus view's tab last chosen (see `crate::queue::FOCUS_TABS`).
    pub focus_tab: String,
    /// The cover, blown up and faded, behind the focus view (Preferences >
    /// Visualizations). Off by default.
    pub focus_backdrop: bool,
    /// How much of that cover shows, in percent: `FOCUS_BACKDROP_OPACITY`'s
    /// range.
    pub focus_backdrop_opacity: u32,
    /// The welcome has been shown (once, on the first start; someone who
    /// used the app before this version has had theirs).
    pub welcome_seen: bool,
    /// The version whose "what's new" was last shown ("" before any).
    pub last_seen_version: String,
    /// The last year whose year in review was announced (0: none).
    pub review_announced: i32,
    /// How often the VNL panel's record is drawn while it turns, apart
    /// from the visualizations' rate: one of `VINYL_FPS_CHOICES`.
    pub vinyl_fps: u32,
    /// The frame rates' preset (Preferences > Visualizations), and the one
    /// Custom pair (visualizations, vinyl) last set by hand.
    pub performance_preset: PerformancePreset,
    pub custom_fps: Option<(u32, u32)>,
    /// Playback volume, 0.0 to 1.0.
    pub volume: f32,
    /// The chosen output device's id; `None` follows the system default.
    pub output_device: Option<String>,
    /// Its name, to show while it isn't connected.
    pub output_device_name: String,
    /// The graphic equalizer (issue #7).
    pub equalizer: EqualizerSettings,
    /// Shows the Equalizer tab in Preferences as a hardware faceplate.
    pub equalizer_vintage_look: bool,
    /// The vintage display's colour, as hex (issue #35).
    pub equalizer_vfd_color: String,
    /// The media library's music folders (see `media_library`).
    pub library_folders: Vec<PathBuf>,
    /// How the LIB panel groups the library (`media_library::Grouping` id).
    pub library_grouping: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            show_waveform: true,
            show_spectrum: true,
            layout: Layout::default_with(true, true),
            own_layout: None,
            layout_chosen: false,
            skin: String::new(),
            theme_id: "dark".to_string(),
            spectrum: SpectrumConfig::default(),
            playback_mode: PlaybackMode::Normal,
            shuffle_albums: false,
            rename_pattern: crate::rename_files::DEFAULT_PATTERN.to_string(),
            global_hotkeys: String::new(),
            loudness: LoudnessMode::default(),
            crossfade: true,
            crossfade_seconds: 5,
            crossfade_within_albums: false,
            playlist_grouping: PlaylistGrouping::default(),
            playlist_list_view: false,
            playlist_sort: SortMode::Manual,
            active_playlist: crate::store::DEFAULT_PLAYLIST_ID,
            holiday_logos: true,
            dynamic_performance: true,
            show_visualizations: true,
            holiday_special_mode: false,
            logo_icon: crate::logo_files::ICONS[0].id.to_string(),
            logo_pinned: String::new(),
            playlist_smart_grouping: false,
            visualization_fps: 60,
            discord_presence_enabled: false,
            discord_client_id: String::new(),
            lastfm_user: String::new(),
            lastfm_session: String::new(),
            lastfm_api_key: String::new(),
            lastfm_api_secret: String::new(),
            now_playing_file_enabled: false,
            now_playing_file_path: String::new(),
            artist_wikipedia: true,
            artist_wikipedia_language: "en".to_string(),
            vinyl_vintage: false,
            lyrics: crate::lyrics_look::LyricsLook::default(),
            focus_tab: "album".to_string(),
            focus_backdrop: false,
            focus_backdrop_opacity: 22,
            welcome_seen: false,
            last_seen_version: String::new(),
            review_announced: 0,
            vinyl_fps: 45,
            performance_preset: PerformancePreset::Normal,
            custom_fps: None,
            volume: 1.0,
            output_device: None,
            output_device_name: String::new(),
            equalizer: EqualizerSettings::default(),
            equalizer_vintage_look: false,
            equalizer_vfd_color: DEFAULT_VFD_COLOR.to_string(),
            library_folders: Vec::new(),
            library_grouping: "artist-album".to_string(),
        }
    }
}

fn playback_mode_to_str(mode: PlaybackMode) -> &'static str {
    match mode {
        PlaybackMode::Normal => "normal",
        PlaybackMode::RepeatAll => "repeat_all",
        PlaybackMode::RepeatOne => "repeat_one",
        PlaybackMode::Shuffle => "shuffle",
    }
}

fn playback_mode_from_str(value: &str) -> PlaybackMode {
    match value {
        "repeat_all" => PlaybackMode::RepeatAll,
        // "loop" is the pre-3-state-cycle value this field used to store;
        // kept so settings saved by an older build still load sensibly
        // instead of silently resetting to Normal.
        "repeat_one" | "loop" => PlaybackMode::RepeatOne,
        "shuffle" => PlaybackMode::Shuffle,
        _ => PlaybackMode::Normal,
    }
}

/// The vintage equalizer display's original blue-cyan.
pub const DEFAULT_VFD_COLOR: &str = "#6fd6ff";

/// Notes the spectrum's range can be set to: C0 (MIDI 12) to G9 (127).
pub const LOWEST_NOTE: u8 = 12;
pub const HIGHEST_NOTE: u8 = 127;
/// Reference pitches offered for A4.
pub const A4_MIN_HZ: f32 = 400.0;
pub const A4_MAX_HZ: f32 = 480.0;

/// At least two notes, within what the settings offer.
pub fn valid_note_range(first: u8, last: u8) -> bool {
    LOWEST_NOTE <= first && first < last && last <= HIGHEST_NOTE
}

/// "C4", "F#0", ... for MIDI note `note`.
pub fn note_name(note: u8) -> String {
    const NAMES: [&str; 12] = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"];
    format!("{}{}", NAMES[note as usize % 12], note as i32 / 12 - 1)
}

/// The inverse of [`note_name`].
pub fn note_from_name(name: &str) -> Option<u8> {
    (LOWEST_NOTE..=HIGHEST_NOTE).find(|&note| note_name(note) == name)
}

/// Preferences' tabs, in order: the one place their positions are known,
/// for everything that opens Preferences on a tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrefsTab {
    Appearance,
    Visualizations,
    Lyrics,
    SpectrumAnalyzer,
    Equalizer,
    MediaLibrary,
    Output,
    Integrations,
    Plugins,
}

impl PrefsTab {
    pub const ALL: [PrefsTab; 9] = [
        Self::Appearance,
        Self::Visualizations,
        Self::Lyrics,
        Self::SpectrumAnalyzer,
        Self::Equalizer,
        Self::MediaLibrary,
        Self::Output,
        Self::Integrations,
        Self::Plugins,
    ];

    /// Its position, as the window's `current-tab`.
    pub fn index(self) -> i32 {
        Self::ALL.iter().position(|&tab| tab == self).unwrap_or(0) as i32
    }

    /// Its title, as the window shows it.
    pub fn title(self) -> &'static str {
        match self {
            Self::Appearance => "Appearance",
            Self::Visualizations => "Visualizations",
            Self::Lyrics => "Lyrics",
            Self::SpectrumAnalyzer => "Spectrum Analyzer",
            Self::Equalizer => "Equalizer",
            Self::MediaLibrary => "Media Library",
            Self::Output => "Output",
            Self::Integrations => "Integrations",
            Self::Plugins => "Plugins",
        }
    }
}

/// The visualization frame rates Preferences offers, in its dropdown's
/// order.
pub const FPS_CHOICES: [u32; 4] = [120, 60, 30, 15];

/// The vinyl's frame rates, in Preferences' order. 120 draws it at the
/// display's own rate.
pub const VINYL_FPS_CHOICES: [u32; 5] = [120, 60, 45, 30, 15];

/// The focus view's cover behind it: how much may show, in percent.
pub const FOCUS_BACKDROP_OPACITY: std::ops::RangeInclusive<u32> = 5..=100;

pub fn normalize_vinyl_fps(fps: u32) -> u32 {
    if VINYL_FPS_CHOICES.contains(&fps) {
        fps
    } else {
        45
    }
}

/// Preferences > Visualizations > Performance: the frame rates of the
/// visualizations (waveform, seekbar, spectrum) and of the vinyl together,
/// or Custom -- the last pair set by hand under Advanced.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PerformancePreset {
    Potato,
    Performance,
    Normal,
    Quality,
    HighQuality,
    Custom,
}

impl PerformancePreset {
    /// In the Preferences list's order.
    pub const ALL: [Self; 6] =
        [Self::Potato, Self::Performance, Self::Normal, Self::Quality, Self::HighQuality, Self::Custom];

    pub fn id(self) -> &'static str {
        match self {
            Self::Potato => "potato",
            Self::Performance => "performance",
            Self::Normal => "normal",
            Self::Quality => "quality",
            Self::HighQuality => "high-quality",
            Self::Custom => "custom",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|preset| preset.id() == id)
    }

    /// (visualizations, vinyl) frames per second; `None` for Custom.
    pub fn rates(self) -> Option<(u32, u32)> {
        match self {
            Self::Potato => Some((15, 30)),
            Self::Performance => Some((30, 30)),
            Self::Normal => Some((60, 45)),
            Self::Quality => Some((120, 60)),
            Self::HighQuality => Some((120, 120)),
            Self::Custom => None,
        }
    }

    /// The preset a frame rate saved before presets stands for.
    fn for_visualization_fps(fps: u32) -> Self {
        match normalize_fps(fps) {
            15 => Self::Potato,
            30 => Self::Performance,
            120 => Self::Quality,
            _ => Self::Normal,
        }
    }
}

/// Anything not offered (hand-edited, or from another build) falls back to
/// 60.
pub fn normalize_fps(fps: u32) -> u32 {
    if FPS_CHOICES.contains(&fps) {
        fps
    } else {
        60
    }
}

fn channel_mode_to_str(mode: SpectrumChannelMode) -> &'static str {
    match mode {
        SpectrumChannelMode::All => "all",
        SpectrumChannelMode::Left => "left",
        SpectrumChannelMode::Right => "right",
    }
}

fn channel_mode_from_str(value: &str) -> SpectrumChannelMode {
    match value {
        "left" => SpectrumChannelMode::Left,
        "right" => SpectrumChannelMode::Right,
        _ => SpectrumChannelMode::All,
    }
}

impl Settings {
    /// The artist lookup options chosen in Preferences.
    pub fn artist_lookup(&self) -> LookupOptions {
        LookupOptions {
            wikipedia_language: self
                .artist_wikipedia
                .then(|| self.artist_wikipedia_language.clone()),
        }
    }

    pub fn load(store: &Store) -> Self {
        let mut settings = Self::default();
        let get = |key: &str| store.get_setting(key);
        // Saved settings from before mean the app was used before: no
        // first-start welcome, then.
        settings.welcome_seen = get("welcome_seen").map_or_else(|| store.has_settings(), |v| v == "true");
        if let Some(v) = get("last_seen_version") {
            settings.last_seen_version = v;
        }
        if let Some(v) = get("review_announced").and_then(|v| v.parse().ok()) {
            settings.review_announced = v;
        }

        if let Some(v) = get("show_waveform") {
            settings.show_waveform = v == "true";
        }
        if let Some(v) = get("show_spectrum") {
            settings.show_spectrum = v == "true";
        }
        if let Some(v) = get("theme_id") {
            settings.theme_id = v;
        }
        if let Some(v) = get("spectrum_channels") {
            settings.spectrum.channel_mode = channel_mode_from_str(&v);
        }
        if let Some(v) = get("spectrum_min_db").and_then(|v| v.parse().ok()) {
            settings.spectrum.min_db = v;
        }
        if let Some(v) = get("spectrum_max_db").and_then(|v| v.parse().ok()) {
            settings.spectrum.max_db = v;
        }
        if let Some(v) = get("spectrum_fft_size").and_then(|v| v.parse().ok()) {
            settings.spectrum.fft_size = v;
        }
        if let Some(v) = get("spectrum_peaks_enabled") {
            settings.spectrum.peaks_enabled = v == "true";
        }
        if let Some(v) = get("spectrum_peak_hold_ms").and_then(|v| v.parse().ok()) {
            settings.spectrum.peak_hold_ms = v;
        }
        if let Some(v) = get("spectrum_gravity").and_then(|v| v.parse().ok()) {
            settings.spectrum.gravity_db_per_s2 = v;
        }
        if let Some(v) = get("spectrum_interval_ms").and_then(|v| v.parse().ok()) {
            settings.spectrum.interval_ms = v;
        }
        let first = get("spectrum_first_note").and_then(|v| v.parse().ok());
        let last = get("spectrum_last_note").and_then(|v| v.parse().ok());
        if let (Some(first), Some(last)) = (first, last) {
            if valid_note_range(first, last) {
                settings.spectrum.first_note = first;
                settings.spectrum.last_note = last;
            }
        }
        if let Some(v) = get("spectrum_a4_hz").and_then(|v| v.parse::<f32>().ok()) {
            if (A4_MIN_HZ..=A4_MAX_HZ).contains(&v) {
                settings.spectrum.a4_hz = v;
            }
        }
        if let Some(v) = get("playback_mode") {
            settings.playback_mode = playback_mode_from_str(&v);
        }
        if let Some(v) = get("active_playlist").and_then(|v| v.parse().ok()) {
            settings.active_playlist = v;
        }
        if let Some(v) = get("holiday_logos") {
            settings.holiday_logos = v == "true";
        }
        if let Some(v) = get("loudness").and_then(|v| LoudnessMode::from_name(&v)) {
            settings.loudness = v;
        }
        if let Some(v) = get("crossfade") {
            settings.crossfade = v == "true";
        }
        if let Some(v) = get("shuffle_albums") {
            settings.shuffle_albums = v == "true";
        }
        if let Some(v) = get("rename_pattern").filter(|v| !v.trim().is_empty()) {
            settings.rename_pattern = v;
        }
        if let Some(v) = get("global_hotkeys") {
            settings.global_hotkeys = v;
        }
        if let Some(v) = get("crossfade_seconds").and_then(|v| v.parse::<u32>().ok()) {
            settings.crossfade_seconds = v.clamp(1, engine::MAX_CROSSFADE_SECONDS as u32);
        }
        if let Some(v) = get("crossfade_within_albums") {
            settings.crossfade_within_albums = v == "true";
        }
        if let Some(v) = get("dynamic_performance") {
            settings.dynamic_performance = v != "false";
        }
        if let Some(v) = get("show_visualizations") {
            settings.show_visualizations = v != "false";
        }
        if let Some(v) = get("holiday_special_mode") {
            settings.holiday_special_mode = v == "true";
        }
        if let Some(v) = get("logo_icon") {
            settings.logo_icon = v;
        }
        if let Some(v) = get("logo_pinned") {
            settings.logo_pinned = v;
        }
        if let Some(v) = get("playlist_smart_grouping") {
            settings.playlist_smart_grouping = v == "true";
        }
        if let Some(v) = get("playlist_sort") {
            settings.playlist_sort = SortMode::from_str(&v);
        }
        if let Some(v) = get("playlist_view") {
            settings.playlist_list_view = v == "list";
        }
        if let Some(v) = get("playlist_grouping") {
            settings.playlist_grouping = PlaylistGrouping::from_str(&v);
        }
        if let Some(v) = get("visualization_fps").and_then(|v| v.parse().ok()) {
            settings.visualization_fps = normalize_fps(v);
        }
        if let Some(v) = get("discord_presence_enabled") {
            settings.discord_presence_enabled = v == "true";
        }
        for (key, field) in [
            ("lastfm_user", &mut settings.lastfm_user),
            ("lastfm_session", &mut settings.lastfm_session),
            ("lastfm_api_key", &mut settings.lastfm_api_key),
            ("lastfm_api_secret", &mut settings.lastfm_api_secret),
        ] {
            if let Some(v) = get(key) {
                *field = v.trim().to_string();
            }
        }
        if let Some(v) = get("discord_client_id") {
            settings.discord_client_id = v;
        }
        if let Some(v) = get("now_playing_file_enabled") {
            settings.now_playing_file_enabled = v == "true";
        }
        if let Some(v) = get("now_playing_file_path") {
            settings.now_playing_file_path = v;
        }
        if let Some(v) = get("artist_wikipedia") {
            settings.artist_wikipedia = v == "true";
        }
        settings.lyrics = crate::lyrics_look::LyricsLook::load(get);
        if let Some(v) = get("focus_tab") {
            settings.focus_tab = crate::queue::focus_tab(&v).to_string();
        }
        if let Some(v) = get("vinyl_vintage") {
            settings.vinyl_vintage = v == "true";
        }
        if let Some(v) = get("focus_backdrop") {
            settings.focus_backdrop = v == "true";
        }
        if let Some(v) = get("focus_backdrop_opacity").and_then(|v| v.parse::<u32>().ok()) {
            settings.focus_backdrop_opacity = v.clamp(*FOCUS_BACKDROP_OPACITY.start(), *FOCUS_BACKDROP_OPACITY.end());
        }
        match get("performance_preset").and_then(|id| PerformancePreset::from_id(&id)) {
            Some(preset) => {
                settings.performance_preset = preset;
                if let Some(v) = get("vinyl_fps").and_then(|v| v.parse().ok()) {
                    settings.vinyl_fps = normalize_vinyl_fps(v);
                }
            }
            // Saved before there were presets: the one for its frame rate.
            None => {
                let preset = PerformancePreset::for_visualization_fps(settings.visualization_fps);
                settings.performance_preset = preset;
                if let Some((_, vinyl)) = preset.rates() {
                    settings.vinyl_fps = vinyl;
                }
            }
        }
        let custom = |key: &str| get(key).and_then(|v| v.parse::<u32>().ok());
        if let (Some(visualizations), Some(vinyl)) = (custom("custom_visualization_fps"), custom("custom_vinyl_fps")) {
            settings.custom_fps = Some((normalize_fps(visualizations), normalize_vinyl_fps(vinyl)));
        }
        if let Some(v) = get("artist_wikipedia_language") {
            if WIKIPEDIA_LANGUAGES.iter().any(|(code, _)| *code == v) {
                settings.artist_wikipedia_language = v;
            }
        }
        if let Some(v) = get("volume").and_then(|v| v.parse::<f32>().ok()) {
            if v.is_finite() {
                settings.volume = v.clamp(0.0, 1.0);
            }
        }
        settings.output_device = get("output_device").filter(|id| !id.is_empty());
        if let Some(v) = get("output_device_name") {
            settings.output_device_name = v;
        }
        if let Some(v) = get("eq_enabled") {
            settings.equalizer.enabled = v == "true";
        }
        if let Some(folders) = get("library_folders")
            .and_then(|json| serde_json::from_str::<Vec<PathBuf>>(&json).ok())
        {
            settings.library_folders = folders;
        }
        if let Some(v) = get("library_grouping") {
            settings.library_grouping = v;
        }
        if let Some(v) = get("eq_vfd_color").filter(|v| crate::theme::parse_hex_color(v).is_some()) {
            settings.equalizer_vfd_color = v;
        }
        if let Some(v) = get("eq_vintage_look") {
            settings.equalizer_vintage_look = v == "true";
        }
        if let Some(gains) = get("eq_gains").and_then(|v| parse_eq_gains(&v)) {
            settings.equalizer.gains_db = gains;
        }
        settings.layout = get("layout")
            .and_then(|json| Layout::from_json(&json))
            .unwrap_or_else(|| Layout::default_with(settings.show_waveform, settings.show_spectrum));
        settings.own_layout = get("layout_own").and_then(|json| Layout::from_json(&json));
        settings.layout_chosen = get("layout_chosen").is_some_and(|v| v == "true");
        settings.skin = get("skin").unwrap_or_default();
        settings
    }

    pub fn save(&self, store: &Store) {
        let lyrics = self.lyrics.entries();
        let mut pairs = vec![
            ("show_waveform", self.show_waveform.to_string()),
            ("show_spectrum", self.show_spectrum.to_string()),
            ("theme_id", self.theme_id.clone()),
            (
                "spectrum_channels",
                channel_mode_to_str(self.spectrum.channel_mode).to_string(),
            ),
            ("spectrum_min_db", self.spectrum.min_db.to_string()),
            ("spectrum_first_note", self.spectrum.first_note.to_string()),
            ("spectrum_last_note", self.spectrum.last_note.to_string()),
            ("spectrum_a4_hz", self.spectrum.a4_hz.to_string()),
            ("spectrum_max_db", self.spectrum.max_db.to_string()),
            ("spectrum_fft_size", self.spectrum.fft_size.to_string()),
            (
                "spectrum_peaks_enabled",
                self.spectrum.peaks_enabled.to_string(),
            ),
            (
                "spectrum_peak_hold_ms",
                self.spectrum.peak_hold_ms.to_string(),
            ),
            (
                "spectrum_gravity",
                self.spectrum.gravity_db_per_s2.to_string(),
            ),
            (
                "spectrum_interval_ms",
                self.spectrum.interval_ms.to_string(),
            ),
            (
                "playback_mode",
                playback_mode_to_str(self.playback_mode).to_string(),
            ),
            ("playlist_sort", self.playlist_sort.as_str().to_string()),
            ("playlist_smart_grouping", self.playlist_smart_grouping.to_string()),
            ("holiday_logos", self.holiday_logos.to_string()),
            ("dynamic_performance", self.dynamic_performance.to_string()),
            ("loudness", self.loudness.as_str().to_string()),
            ("crossfade", self.crossfade.to_string()),
            ("shuffle_albums", self.shuffle_albums.to_string()),
            ("rename_pattern", self.rename_pattern.clone()),
            ("global_hotkeys", self.global_hotkeys.clone()),
            ("crossfade_seconds", self.crossfade_seconds.to_string()),
            ("crossfade_within_albums", self.crossfade_within_albums.to_string()),
            ("show_visualizations", self.show_visualizations.to_string()),
            ("active_playlist", self.active_playlist.to_string()),
            ("holiday_special_mode", self.holiday_special_mode.to_string()),
            ("logo_icon", self.logo_icon.clone()),
            ("logo_pinned", self.logo_pinned.clone()),
            (
                "playlist_view",
                if self.playlist_list_view { "list" } else { "album" }.to_string(),
            ),
            (
                "playlist_grouping",
                self.playlist_grouping.as_str().to_string(),
            ),
            ("visualization_fps", self.visualization_fps.to_string()),
            (
                "discord_presence_enabled",
                self.discord_presence_enabled.to_string(),
            ),
            ("discord_client_id", self.discord_client_id.clone()),
            ("lastfm_user", self.lastfm_user.clone()),
            ("lastfm_session", self.lastfm_session.clone()),
            ("lastfm_api_key", self.lastfm_api_key.clone()),
            ("lastfm_api_secret", self.lastfm_api_secret.clone()),
            ("now_playing_file_enabled", self.now_playing_file_enabled.to_string()),
            ("now_playing_file_path", self.now_playing_file_path.clone()),
            ("artist_wikipedia", self.artist_wikipedia.to_string()),
            ("artist_wikipedia_language", self.artist_wikipedia_language.clone()),
            ("vinyl_vintage", self.vinyl_vintage.to_string()),
            ("focus_tab", self.focus_tab.clone()),
            ("focus_backdrop", self.focus_backdrop.to_string()),
            ("focus_backdrop_opacity", self.focus_backdrop_opacity.to_string()),
            ("welcome_seen", self.welcome_seen.to_string()),
            ("last_seen_version", self.last_seen_version.clone()),
            ("review_announced", self.review_announced.to_string()),
            ("vinyl_fps", self.vinyl_fps.to_string()),
            ("performance_preset", self.performance_preset.id().to_string()),
            ("custom_visualization_fps", self.custom_fps.map_or(String::new(), |(v, _)| v.to_string())),
            ("custom_vinyl_fps", self.custom_fps.map_or(String::new(), |(_, v)| v.to_string())),
            ("volume", self.volume.to_string()),
            ("output_device", self.output_device.clone().unwrap_or_default()),
            ("output_device_name", self.output_device_name.clone()),
            ("eq_enabled", self.equalizer.enabled.to_string()),
            ("eq_vintage_look", self.equalizer_vintage_look.to_string()),
            ("eq_vfd_color", self.equalizer_vfd_color.clone()),
            (
                "library_folders",
                serde_json::to_string(&self.library_folders).unwrap_or_else(|_| "[]".into()),
            ),
            ("library_grouping", self.library_grouping.clone()),
            (
                "eq_gains",
                self.equalizer.gains_db.map(|gain| gain.to_string()).join(","),
            ),
            ("layout", self.layout.to_json()),
            ("layout_own", self.own_layout.as_ref().map_or(String::new(), Layout::to_json)),
            ("layout_chosen", self.layout_chosen.to_string()),
            ("skin", self.skin.clone()),
        ];
        pairs.extend(lyrics.iter().map(|(key, value)| (*key, value.clone())));
        store.set_settings(&pairs);
    }
}

/// `eq_gains` as saved: comma-separated whole dB, lowest band first.
fn parse_eq_gains(value: &str) -> Option<[i32; engine::EQ_BAND_COUNT]> {
    value
        .split(',')
        .map(|gain| gain.trim().parse::<i32>().ok().map(|g| g.clamp(-EQ_MAX_DB, EQ_MAX_DB)))
        .collect::<Option<Vec<_>>>()?
        .try_into()
        .ok()
}

/// Where the app keeps its files: [`system_config_dir`], or the folder
/// given to [`use_config_dir`] (the demo's). In tests, a temporary folder
/// instead (each test thread's own, see `use_test_config_dir`), so no test
/// ever touches the real one.
pub fn config_dir() -> PathBuf {
    #[cfg(test)]
    {
        TEST_CONFIG_DIR.with(|dir| dir.borrow().clone()).unwrap_or_else(|| {
            std::env::temp_dir().join(format!("openbar5000-tests-{}", std::process::id()))
        })
    }
    #[cfg(not(test))]
    CONFIG_DIR.get().cloned().unwrap_or_else(system_config_dir)
}

/// See [`use_config_dir`].
static CONFIG_DIR: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

/// Makes `dir` the app's [`config_dir`] for as long as it runs: set at
/// start, before anything is read (the demo's own folder, see `demo`).
pub fn use_config_dir(dir: PathBuf) {
    if CONFIG_DIR.set(dir).is_err() {
        tracing::warn!("the settings folder was already chosen");
    }
}

#[cfg(test)]
thread_local! {
    static TEST_CONFIG_DIR: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
}

/// Tests: `dir` as this thread's [`config_dir`].
#[cfg(test)]
pub fn use_test_config_dir(dir: PathBuf) {
    TEST_CONFIG_DIR.with(|d| *d.borrow_mut() = Some(dir));
}

#[cfg(target_os = "macos")]
#[cfg_attr(test, allow(dead_code))]
fn system_config_dir() -> PathBuf {
    home_dir().join("Library/Application Support/Openbar5000")
}

#[cfg(target_os = "windows")]
#[cfg_attr(test, allow(dead_code))]
fn system_config_dir() -> PathBuf {
    std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_default()
        .join("Openbar5000")
}

/// `$XDG_CONFIG_HOME/openbar5000`, normally `~/.config/openbar5000`. Inside
/// a Flatpak, XDG_CONFIG_HOME is the app's own private config folder, the
/// only place there it may write.
#[cfg(all(unix, not(target_os = "macos")))]
#[cfg_attr(test, allow(dead_code))]
fn system_config_dir() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|dir| dir.is_absolute())
        .unwrap_or_else(|| home_dir().join(".config"))
        .join("openbar5000")
}

#[cfg(any(target_os = "macos", all(unix, not(target_os = "macos"))))]
#[cfg_attr(test, allow(dead_code))]
pub(crate) fn home_dir() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_default()
}

#[cfg(test)]
mod fps_tests {
    use super::*;

    #[test]
    fn visualization_fps_round_trips_and_rejects_unknown_values() {
        let store = Store::open_in_memory().unwrap();
        let mut settings = Settings::load(&store);
        assert_eq!(settings.visualization_fps, 60);

        settings.visualization_fps = 30;
        settings.save(&store);
        assert_eq!(Settings::load(&store).visualization_fps, 30);

        for fps in [15, 120] {
            store.set_settings(&[("visualization_fps", fps.to_string())]);
            assert_eq!(Settings::load(&store).visualization_fps, fps);
        }
        store.set_settings(&[("visualization_fps", "144".to_string())]);
        assert_eq!(Settings::load(&store).visualization_fps, 60);
    }

    #[test]
    fn performance_presets_custom_rates_and_older_settings() {
        let store = Store::open_in_memory().unwrap();
        let settings = Settings::load(&store);
        assert_eq!(settings.performance_preset, PerformancePreset::Normal);
        assert_eq!((settings.visualization_fps, settings.vinyl_fps), (60, 45));

        // A custom pair is its own and remembered, with the preset.
        let mut settings = settings;
        settings.performance_preset = PerformancePreset::Custom;
        settings.custom_fps = Some((120, 30));
        settings.visualization_fps = 120;
        settings.vinyl_fps = 30;
        settings.save(&store);
        let loaded = Settings::load(&store);
        assert_eq!(loaded.performance_preset, PerformancePreset::Custom);
        assert_eq!(loaded.custom_fps, Some((120, 30)));
        assert_eq!((loaded.visualization_fps, loaded.vinyl_fps), (120, 30));
        store.set_settings(&[("vinyl_fps", "144".to_string())]);
        assert_eq!(Settings::load(&store).vinyl_fps, 45);

        // Saved before presets, at 30 fps: Performance.
        let older = Store::open_in_memory().unwrap();
        older.set_settings(&[("visualization_fps", "30".to_string())]);
        let loaded = Settings::load(&older);
        assert_eq!(loaded.performance_preset, PerformancePreset::Performance);
        assert_eq!((loaded.visualization_fps, loaded.vinyl_fps), (30, 30));
        for preset in PerformancePreset::ALL {
            assert_eq!(PerformancePreset::from_id(preset.id()), Some(preset));
        }
    }

    #[test]
    fn the_vintage_vinyl_deck_is_remembered() {
        let store = Store::open_in_memory().unwrap();
        let mut settings = Settings::load(&store);
        assert!(!settings.vinyl_vintage);
        settings.vinyl_vintage = true;
        settings.save(&store);
        assert!(Settings::load(&store).vinyl_vintage);
    }

    #[test]
    fn the_focus_views_cover_is_off_at_first_and_its_opacity_kept_in_range() {
        let store = Store::open_in_memory().unwrap();
        let mut settings = Settings::load(&store);
        assert!(!settings.focus_backdrop);
        assert_eq!(settings.focus_backdrop_opacity, 22);
        settings.focus_backdrop = true;
        settings.focus_backdrop_opacity = 60;
        settings.save(&store);
        let loaded = Settings::load(&store);
        assert!(loaded.focus_backdrop);
        assert_eq!(loaded.focus_backdrop_opacity, 60);
        // Edited by hand past either end: kept in range; nonsense: the
        // default.
        for (written, read) in [("0", 5), ("250", 100), ("-3", 22), ("half", 22)] {
            store.set_settings(&[("focus_backdrop_opacity", written.to_string())]);
            assert_eq!(Settings::load(&store).focus_backdrop_opacity, read, "{written}");
            settings.save(&store);
        }
    }

    #[test]
    fn layout_migrates_old_visibility_toggles_then_round_trips() {
        use crate::layout::PanelKind;
        let store = Store::open_in_memory().unwrap();
        // Saved by a build from before panels: waveform hidden.
        store.set_settings(&[("show_waveform", "false".to_string())]);
        let mut settings = Settings::load(&store);
        assert!(!settings.layout.contains(PanelKind::Waveform));
        assert!(settings.layout.contains(PanelKind::Spectrum));

        settings.layout.replace(&[0], PanelKind::Spectrum);
        settings.save(&store);
        assert_eq!(Settings::load(&store).layout, settings.layout);

        // A corrupt saved layout falls back to the default.
        store.set_settings(&[("layout", "not json".to_string())]);
        assert!(Settings::load(&store).layout.contains(PanelKind::Playlist));
    }
}

#[cfg(test)]
mod spectrum_range_tests {
    use super::*;

    #[test]
    fn note_names_round_trip_and_ranges_are_validated() {
        assert_eq!(note_name(18), "F#0");
        assert_eq!(note_name(69), "A4");
        assert_eq!(note_name(117), "A8");
        assert_eq!(note_from_name("C4"), Some(60));
        assert_eq!(note_from_name("H4"), None);
        assert!(valid_note_range(18, 117));
        assert!(!valid_note_range(60, 60));
        assert!(!valid_note_range(5, 60));
    }

    #[test]
    fn note_range_and_a4_pitch_persist() {
        let store = Store::open_in_memory().unwrap();
        let mut settings = Settings::load(&store);
        settings.spectrum.first_note = 36;
        settings.spectrum.last_note = 96;
        settings.spectrum.a4_hz = 432.0;
        settings.save(&store);
        let loaded = Settings::load(&store).spectrum;
        assert_eq!((loaded.first_note, loaded.last_note, loaded.a4_hz), (36, 96, 432.0));

        // Nonsense from a hand-edited database falls back to the defaults.
        store.set_settings(&[
            ("spectrum_first_note", "90".to_string()),
            ("spectrum_last_note", "10".to_string()),
            ("spectrum_a4_hz", "9000".to_string()),
        ]);
        let loaded = Settings::load(&store).spectrum;
        let defaults = engine::SpectrumConfig::default();
        assert_eq!(
            (loaded.first_note, loaded.last_note, loaded.a4_hz),
            (defaults.first_note, defaults.last_note, defaults.a4_hz)
        );
    }

    #[test]
    fn dynamic_performance_and_visualizations_default_on_and_round_trip() {
        let store = Store::open_in_memory().unwrap();
        let mut settings = Settings::load(&store);
        assert!(settings.dynamic_performance);
        assert!(settings.show_visualizations);
        settings.dynamic_performance = false;
        settings.show_visualizations = false;
        settings.save(&store);
        let loaded = Settings::load(&store);
        assert!(!loaded.dynamic_performance);
        assert!(!loaded.show_visualizations);
    }

    #[test]
    fn even_loudness_defaults_per_song_and_round_trips() {
        let store = Store::open_in_memory().unwrap();
        assert_eq!(Settings::load(&store).loudness, LoudnessMode::Track);
        for mode in [LoudnessMode::Off, LoudnessMode::Album, LoudnessMode::Track] {
            let mut settings = Settings::load(&store);
            settings.loudness = mode;
            settings.save(&store);
            assert_eq!(Settings::load(&store).loudness, mode);
        }
        // A value no release saved: the default.
        store.set_settings(&[("loudness", "loud".to_string())]);
        assert_eq!(Settings::load(&store).loudness, LoudnessMode::Track);
    }

    #[test]
    fn crossfade_defaults_on_round_trips_and_is_kept_in_range() {
        let store = Store::open_in_memory().unwrap();
        let settings = Settings::load(&store);
        assert!(settings.crossfade, "on by default");
        assert_eq!(settings.crossfade_seconds, 5);
        assert!(!settings.crossfade_within_albums);
        let mut settings = settings;
        settings.crossfade = false;
        settings.crossfade_seconds = 6;
        settings.crossfade_within_albums = true;
        settings.save(&store);
        let loaded = Settings::load(&store);
        assert!(!loaded.crossfade, "turned off: kept off");
        assert_eq!(loaded.crossfade_seconds, 6);
        assert!(loaded.crossfade_within_albums);
        // Saved past the ends of what's offered: kept within them.
        store.set_settings(&[("crossfade_seconds", "600".to_string())]);
        assert_eq!(Settings::load(&store).crossfade_seconds, 12);
        store.set_settings(&[("crossfade_seconds", "0".to_string())]);
        assert_eq!(Settings::load(&store).crossfade_seconds, 1);
        store.set_settings(&[("crossfade_seconds", "-1".to_string())]);
        assert_eq!(Settings::load(&store).crossfade_seconds, 5, "not a value: the default");
    }
}

#[cfg(test)]
mod prefs_tab_tests {
    use super::PrefsTab;

    /// `PrefsTab` is the window's tabs in order: read from the window's
    /// source, so a tab added there and not here (or moved) fails.
    #[test]
    fn prefs_tabs_match_the_window() {
        let source = include_str!("../../ui/ui/settings_window.slint");
        let titles: Vec<&str> = source
            .split("Tab {")
            .skip(1)
            .filter_map(|tab| tab.trim_start().strip_prefix("title: \""))
            .filter_map(|rest| rest.split('"').next())
            .collect();
        let expected: Vec<&str> = PrefsTab::ALL.iter().map(|tab| tab.title()).collect();
        assert_eq!(titles, expected);
    }
}
