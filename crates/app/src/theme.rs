//! Themes: the colours every window draws with ([`ThemeColors`]), the
//! built-in themes and the user's, and putting one into all the windows
//! at once.

use crate::store::Store;
use slint::ComponentHandle;
use ui::{
    AboutWindow, ColorPickerWindow, DocsWindow, LogoPreviewWindow, StatsWindow, LyricsEditorWindow, PlaylistManagerWindow, MainWindow, PropertiesWindow,
    SettingsWindow, Theme, ThemeEditorWindow,
};

/// The semantic color tokens every window reads via the `Theme` Slint
/// global (see `crates/ui/ui/theme.slint`). Each top-level window is a
/// separate Slint component instance with its own copy of that global, so
/// `ThemedWindows::apply` below writes these into all of them.
#[derive(Debug, Clone, Copy)]
pub struct ThemeColors {
    pub bg_base: slint::Color,
    pub bg_raised: slint::Color,
    pub bg_sunken: slint::Color,
    pub text_primary: slint::Color,
    pub text_muted: slint::Color,
    pub accent: slint::Color,
    pub accent_text: slint::Color,
    pub waveform_unplayed: slint::Color,
    pub spectrum_bar: slint::Color,
}

impl ThemeColors {
    /// Looks up a field by the same key used in persistence/the editor UI.
    pub fn get(&self, key: &str) -> Option<slint::Color> {
        Some(match key {
            "bg_base" => self.bg_base,
            "bg_raised" => self.bg_raised,
            "bg_sunken" => self.bg_sunken,
            "text_primary" => self.text_primary,
            "text_muted" => self.text_muted,
            "accent" => self.accent,
            "accent_text" => self.accent_text,
            "waveform_unplayed" => self.waveform_unplayed,
            "spectrum_bar" => self.spectrum_bar,
            _ => return None,
        })
    }

    pub fn set(&mut self, key: &str, color: slint::Color) {
        match key {
            "bg_base" => self.bg_base = color,
            "bg_raised" => self.bg_raised = color,
            "bg_sunken" => self.bg_sunken = color,
            "text_primary" => self.text_primary = color,
            "text_muted" => self.text_muted = color,
            "accent" => self.accent = color,
            "accent_text" => self.accent_text = color,
            "waveform_unplayed" => self.waveform_unplayed = color,
            "spectrum_bar" => self.spectrum_bar = color,
            _ => {}
        }
    }

    /// All field keys in the order the theme editor displays them.
    pub const FIELDS: [(&'static str, &'static str); 9] = [
        ("bg_base", "Background"),
        ("bg_raised", "Panel background"),
        ("bg_sunken", "Sunken background"),
        ("text_primary", "Text"),
        ("text_muted", "Muted text"),
        ("accent", "Accent"),
        ("accent_text", "Accent text"),
        ("waveform_unplayed", "Waveform (unplayed)"),
        ("spectrum_bar", "Spectrum bar"),
    ];
}

fn rgb(r: u8, g: u8, b: u8) -> slint::Color {
    slint::Color::from_rgb_u8(r, g, b)
}

pub fn parse_hex_color(input: &str) -> Option<slint::Color> {
    let hex = input.trim().trim_start_matches('#');
    // Hex digits only: they're single bytes, so slicing by byte below can't
    // land inside a character ("a€bc" is six bytes too).
    if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
    let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
    let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
    Some(rgb(r, g, b))
}

pub fn color_to_hex(color: slint::Color) -> String {
    format!(
        "#{:02x}{:02x}{:02x}",
        color.red(),
        color.green(),
        color.blue()
    )
}

/// One selectable theme: a built-in (fixed id, not persisted) or a
/// user-created custom one (persisted to the `themes` table in [`Store`]).
#[derive(Debug, Clone)]
pub struct ThemeEntry {
    pub id: String,
    pub label: String,
    pub colors: ThemeColors,
    pub is_custom: bool,
}

fn builtin_entries() -> Vec<ThemeEntry> {
    vec![
        ThemeEntry {
            id: "dark".into(),
            label: "Dark".into(),
            is_custom: false,
            colors: ThemeColors {
                bg_base: rgb(0x1b, 0x1b, 0x1b),
                bg_raised: rgb(0x20, 0x20, 0x20),
                bg_sunken: rgb(0x14, 0x14, 0x14),
                text_primary: rgb(0xe8, 0xe8, 0xe8),
                text_muted: rgb(0x9a, 0x9a, 0x9a),
                accent: rgb(0xc9, 0x7a, 0x26),
                accent_text: rgb(0x1b, 0x1b, 0x1b),
                waveform_unplayed: rgb(0x4a, 0x4a, 0x4a),
                // Quiet bars stay grey and blend into the accent as they
                // get louder (see spectrum_view.slint), like the reference.
                spectrum_bar: rgb(0x3a, 0x3a, 0x3a),
            },
        },
        ThemeEntry {
            id: "light".into(),
            label: "Light".into(),
            is_custom: false,
            colors: ThemeColors {
                bg_base: rgb(0xf4, 0xf4, 0xf4),
                bg_raised: rgb(0xe8, 0xe8, 0xe8),
                bg_sunken: rgb(0xde, 0xde, 0xde),
                text_primary: rgb(0x1b, 0x1b, 0x1b),
                text_muted: rgb(0x6a, 0x6a, 0x6a),
                accent: rgb(0x1a, 0x73, 0xe8),
                accent_text: rgb(0xff, 0xff, 0xff),
                waveform_unplayed: rgb(0xc7, 0xc7, 0xc7),
                spectrum_bar: rgb(0x0d, 0x94, 0x88),
            },
        },
        ThemeEntry {
            id: "one_dark".into(),
            label: "One Dark".into(),
            is_custom: false,
            colors: ThemeColors {
                bg_base: rgb(0x28, 0x2c, 0x34),
                bg_raised: rgb(0x2c, 0x31, 0x3a),
                bg_sunken: rgb(0x21, 0x25, 0x2b),
                text_primary: rgb(0xab, 0xb2, 0xbf),
                text_muted: rgb(0x5c, 0x63, 0x70),
                accent: rgb(0x61, 0xaf, 0xef),
                accent_text: rgb(0x28, 0x2c, 0x34),
                waveform_unplayed: rgb(0x3e, 0x44, 0x51),
                spectrum_bar: rgb(0xc6, 0x78, 0xdd),
            },
        },
        ThemeEntry {
            id: "dracula".into(),
            label: "Dracula".into(),
            is_custom: false,
            colors: ThemeColors {
                bg_base: rgb(0x28, 0x2a, 0x36),
                bg_raised: rgb(0x34, 0x37, 0x46),
                bg_sunken: rgb(0x21, 0x22, 0x2c),
                text_primary: rgb(0xf8, 0xf8, 0xf2),
                text_muted: rgb(0x62, 0x72, 0xa4),
                accent: rgb(0xbd, 0x93, 0xf9),
                accent_text: rgb(0x28, 0x2a, 0x36),
                waveform_unplayed: rgb(0x44, 0x47, 0x5a),
                spectrum_bar: rgb(0x50, 0xfa, 0x7b),
            },
        },
        // Sci-Fi: dark teal-green panels, off-white text, and a mint-teal
        // for bars, arrows and selections -- quiet spectrum bars dim teal,
        // loud ones mint.
        ThemeEntry {
            id: "stellaris".into(),
            label: "Sci-Fi".into(),
            is_custom: false,
            colors: ThemeColors {
                bg_base: rgb(0x0f, 0x1c, 0x19),
                bg_raised: rgb(0x17, 0x29, 0x25),
                bg_sunken: rgb(0x0a, 0x13, 0x11),
                text_primary: rgb(0xe3, 0xec, 0xe8),
                text_muted: rgb(0x8a, 0xa6, 0x9c),
                accent: rgb(0x3f, 0xbf, 0x9a),
                accent_text: rgb(0x0a, 0x13, 0x11),
                waveform_unplayed: rgb(0x28, 0x4a, 0x42),
                spectrum_bar: rgb(0x1e, 0x5a, 0x4c),
            },
        },
        ThemeEntry {
            id: "nord".into(),
            label: "Nord".into(),
            is_custom: false,
            colors: ThemeColors {
                bg_base: rgb(0x2e, 0x34, 0x40),
                bg_raised: rgb(0x3b, 0x42, 0x52),
                bg_sunken: rgb(0x27, 0x2c, 0x36),
                text_primary: rgb(0xec, 0xef, 0xf4),
                text_muted: rgb(0x7b, 0x88, 0xa1),
                accent: rgb(0x88, 0xc0, 0xd0),
                accent_text: rgb(0x2e, 0x34, 0x40),
                waveform_unplayed: rgb(0x43, 0x4c, 0x5e),
                spectrum_bar: rgb(0x81, 0xa1, 0xc1),
            },
        },
        ThemeEntry {
            id: "solarized_dark".into(),
            label: "Solarized Dark".into(),
            is_custom: false,
            colors: ThemeColors {
                bg_base: rgb(0x00, 0x2b, 0x36),
                bg_raised: rgb(0x07, 0x36, 0x42),
                bg_sunken: rgb(0x00, 0x21, 0x2b),
                text_primary: rgb(0x93, 0xa1, 0xa1),
                text_muted: rgb(0x58, 0x6e, 0x75),
                accent: rgb(0x26, 0x8b, 0xd2),
                accent_text: rgb(0xfd, 0xf6, 0xe3),
                waveform_unplayed: rgb(0x1d, 0x4a, 0x55),
                spectrum_bar: rgb(0x2a, 0xa1, 0x98),
            },
        },
        ThemeEntry {
            id: "solarized_light".into(),
            label: "Solarized Light".into(),
            is_custom: false,
            colors: ThemeColors {
                bg_base: rgb(0xfd, 0xf6, 0xe3),
                bg_raised: rgb(0xee, 0xe8, 0xd5),
                bg_sunken: rgb(0xe4, 0xdd, 0xc8),
                text_primary: rgb(0x07, 0x36, 0x42),
                text_muted: rgb(0x93, 0xa1, 0xa1),
                accent: rgb(0x26, 0x8b, 0xd2),
                accent_text: rgb(0xfd, 0xf6, 0xe3),
                waveform_unplayed: rgb(0xd3, 0xcb, 0xb7),
                spectrum_bar: rgb(0x2a, 0xa1, 0x98),
            },
        },
        ThemeEntry {
            id: "gruvbox_dark".into(),
            label: "Gruvbox Dark".into(),
            is_custom: false,
            colors: ThemeColors {
                bg_base: rgb(0x28, 0x28, 0x28),
                bg_raised: rgb(0x32, 0x30, 0x2f),
                bg_sunken: rgb(0x1d, 0x20, 0x21),
                text_primary: rgb(0xeb, 0xdb, 0xb2),
                text_muted: rgb(0xa8, 0x99, 0x84),
                accent: rgb(0xfe, 0x80, 0x19),
                accent_text: rgb(0x28, 0x28, 0x28),
                waveform_unplayed: rgb(0x50, 0x49, 0x45),
                spectrum_bar: rgb(0xb8, 0xbb, 0x26),
            },
        },
        ThemeEntry {
            id: "monokai".into(),
            label: "Monokai".into(),
            is_custom: false,
            colors: ThemeColors {
                bg_base: rgb(0x27, 0x28, 0x22),
                bg_raised: rgb(0x2f, 0x30, 0x2a),
                bg_sunken: rgb(0x1e, 0x1f, 0x1c),
                text_primary: rgb(0xf8, 0xf8, 0xf2),
                text_muted: rgb(0x75, 0x71, 0x5e),
                accent: rgb(0xa6, 0xe2, 0x2e),
                accent_text: rgb(0x27, 0x28, 0x22),
                waveform_unplayed: rgb(0x49, 0x48, 0x3e),
                spectrum_bar: rgb(0xf9, 0x26, 0x72),
            },
        },
        ThemeEntry {
            id: "catppuccin_mocha".into(),
            label: "Catppuccin Mocha".into(),
            is_custom: false,
            colors: ThemeColors {
                bg_base: rgb(0x1e, 0x1e, 0x2e),
                bg_raised: rgb(0x26, 0x26, 0x37),
                bg_sunken: rgb(0x18, 0x18, 0x25),
                text_primary: rgb(0xcd, 0xd6, 0xf4),
                text_muted: rgb(0x7f, 0x84, 0x9c),
                accent: rgb(0xcb, 0xa6, 0xf7),
                accent_text: rgb(0x1e, 0x1e, 0x2e),
                waveform_unplayed: rgb(0x45, 0x47, 0x5a),
                spectrum_bar: rgb(0x89, 0xb4, 0xfa),
            },
        },
        ThemeEntry {
            id: "tokyo_night".into(),
            label: "Tokyo Night".into(),
            is_custom: false,
            colors: ThemeColors {
                bg_base: rgb(0x1a, 0x1b, 0x26),
                bg_raised: rgb(0x1f, 0x23, 0x35),
                bg_sunken: rgb(0x16, 0x16, 0x1e),
                text_primary: rgb(0xc0, 0xca, 0xf5),
                text_muted: rgb(0x56, 0x5f, 0x89),
                accent: rgb(0x7a, 0xa2, 0xf7),
                accent_text: rgb(0x1a, 0x1b, 0x26),
                waveform_unplayed: rgb(0x29, 0x2e, 0x42),
                spectrum_bar: rgb(0xbb, 0x9a, 0xf7),
            },
        },
        ThemeEntry {
            id: "github_dark".into(),
            label: "GitHub Dark".into(),
            is_custom: false,
            colors: ThemeColors {
                bg_base: rgb(0x0d, 0x11, 0x17),
                bg_raised: rgb(0x16, 0x1b, 0x22),
                bg_sunken: rgb(0x01, 0x04, 0x09),
                text_primary: rgb(0xe6, 0xed, 0xf3),
                text_muted: rgb(0x7d, 0x85, 0x90),
                accent: rgb(0x2f, 0x81, 0xf7),
                accent_text: rgb(0xff, 0xff, 0xff),
                waveform_unplayed: rgb(0x30, 0x36, 0x3d),
                spectrum_bar: rgb(0x3f, 0xb9, 0x50),
            },
        },
        // Fantasy: Belle Époque/Art Deco -- warm near-black, ivory text,
        // gold ornament, and a crimson spectrum flaring into gold as it
        // gets loud. (Its id is from its earlier name, kept so a saved
        // choice still finds it.)
        ThemeEntry {
            id: "clair_obscur".into(),
            label: "Fantasy".into(),
            is_custom: false,
            colors: ThemeColors {
                bg_base: rgb(0x0d, 0x0b, 0x0a),
                bg_raised: rgb(0x17, 0x13, 0x11),
                bg_sunken: rgb(0x08, 0x07, 0x06),
                text_primary: rgb(0xec, 0xe3, 0xd0),
                text_muted: rgb(0x8c, 0x82, 0x73),
                accent: rgb(0xc9, 0xa4, 0x5c),
                accent_text: rgb(0x0d, 0x0b, 0x0a),
                waveform_unplayed: rgb(0x3a, 0x30, 0x2a),
                spectrum_bar: rgb(0x8e, 0x1f, 0x26),
            },
        },
        // Terminal: everything in one green phosphor on a dark CRT,
        // brighter where it matters.
        ThemeEntry {
            id: "pip_boy".into(),
            label: "Terminal".into(),
            is_custom: false,
            colors: ThemeColors {
                bg_base: rgb(0x07, 0x12, 0x0a),
                bg_raised: rgb(0x0b, 0x1b, 0x0f),
                bg_sunken: rgb(0x04, 0x0b, 0x06),
                text_primary: rgb(0x3c, 0xff, 0x7a),
                text_muted: rgb(0x2a, 0x9a, 0x4c),
                accent: rgb(0x3c, 0xff, 0x7a),
                accent_text: rgb(0x04, 0x10, 0x0a),
                waveform_unplayed: rgb(0x14, 0x38, 0x1f),
                spectrum_bar: rgb(0x1b, 0x5c, 0x30),
            },
        },
        // Cyberpunk: an electric blue/indigo night, neon pink, and
        // lavender-white text. The spectrum glows blue and flares into pink
        // when loud.
        ThemeEntry {
            id: "cyberpunk".into(),
            label: "Cyberpunk".into(),
            is_custom: false,
            colors: ThemeColors {
                bg_base: rgb(0x0a, 0x0a, 0x33),
                bg_raised: rgb(0x14, 0x12, 0x4a),
                bg_sunken: rgb(0x06, 0x06, 0x1f),
                text_primary: rgb(0xe7, 0xd9, 0xf7),
                text_muted: rgb(0x8f, 0x86, 0xc9),
                accent: rgb(0xf2, 0x6c, 0xfc),
                accent_text: rgb(0x0a, 0x0a, 0x33),
                waveform_unplayed: rgb(0x2a, 0x24, 0x70),
                spectrum_bar: rgb(0x03, 0x27, 0xd2),
            },
        },
        // High contrast, for low vision and bright rooms: white on black,
        // a bright yellow accent with black text on it, and muted text and
        // the waveform still well apart from the background.
        ThemeEntry {
            id: "high_contrast".into(),
            label: "High Contrast".into(),
            is_custom: false,
            colors: ThemeColors {
                bg_base: rgb(0x00, 0x00, 0x00),
                bg_raised: rgb(0x00, 0x00, 0x00),
                bg_sunken: rgb(0x1a, 0x1a, 0x1a),
                text_primary: rgb(0xff, 0xff, 0xff),
                text_muted: rgb(0xd0, 0xd0, 0xd0),
                accent: rgb(0xff, 0xd4, 0x00),
                accent_text: rgb(0x00, 0x00, 0x00),
                waveform_unplayed: rgb(0x9a, 0x9a, 0x9a),
                spectrum_bar: rgb(0x00, 0xe5, 0xff),
            },
        },
    ]
}

/// A theme counts as visually dark when its base background is dark --
/// used to decide whether std-widgets (Button/CheckBox/LineEdit/...) should
/// render in Slint's dark or light built-in style.
fn is_dark_background(color: slint::Color) -> bool {
    let luma =
        0.299 * color.red() as f32 + 0.587 * color.green() as f32 + 0.114 * color.blue() as f32;
    luma < 128.0
}

/// The start of a plugin theme's id (see [`ThemeRegistry::set_plugin_themes`]).
pub const PLUGIN_THEME: &str = "plugin:";

pub struct ThemeRegistry {
    pub entries: Vec<ThemeEntry>,
    /// The themes folder's file for each custom theme from it, by id.
    files: std::collections::HashMap<String, std::path::PathBuf>,
}

impl ThemeRegistry {
    pub fn load(store: &Store) -> Self {
        let mut entries = builtin_entries();
        entries.extend(store.load_custom_themes());
        // Themes dropped into the themes folder as CSS, besides those saved.
        let base = entries[0].colors;
        let mut registry = Self { entries, files: std::collections::HashMap::new() };
        for (name, colors, path) in crate::theme_css::load_folder(&crate::theme_css::themes_dir(), &base) {
            let id = format!("custom:{}", slugify(&name));
            // Its own copy of a saved theme (an import keeps one): its file.
            if registry.find(&id).is_some_and(|e| e.is_custom) {
                registry.files.insert(id, path);
                continue;
            }
            // One theme to a name: a file named like another is left out.
            if registry.name_taken(&name) {
                tracing::warn!("skipping theme {}: a theme called {name:?} is there already", path.display());
                continue;
            }
            registry.entries.push(ThemeEntry { id: id.clone(), label: name, colors, is_custom: true });
            registry.files.insert(id, path);
        }
        registry
    }

    /// Replaces the plugins' themes with `themes` (each plugin's id and CSS
    /// file). Not custom: they belong to their plugin, which is where to
    /// change them. A file that won't read, or is named like a theme already
    /// there, is left out.
    pub fn set_plugin_themes(&mut self, themes: &[(String, std::path::PathBuf)]) {
        self.entries.retain(|e| !e.id.starts_with(PLUGIN_THEME));
        let base = self.entries[0].colors;
        for (plugin, path) in themes {
            let imported = std::fs::read_to_string(path)
                .map_err(|e| e.to_string())
                .and_then(|text| crate::theme_css::from_css(&text, &base));
            let imported = match imported {
                Ok(imported) => imported,
                Err(e) => {
                    tracing::warn!("plugin {plugin}: theme {}: {e}", path.display());
                    continue;
                }
            };
            let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("theme");
            let name = imported.name.unwrap_or_else(|| stem.to_string());
            if self.name_taken(&name) {
                tracing::warn!("plugin {plugin}: theme {name:?} is there already, skipped");
                continue;
            }
            self.entries.push(ThemeEntry {
                id: format!("{PLUGIN_THEME}{}:{}", slugify(plugin), slugify(&name)),
                label: name,
                colors: imported.colors,
                is_custom: false,
            });
        }
    }

    pub fn find(&self, id: &str) -> Option<&ThemeEntry> {
        self.entries.iter().find(|e| e.id == id)
    }

    /// Adds (or replaces, if the name slugifies to an existing custom id) a
    /// custom theme and persists every custom theme to `store`.
    pub fn add_custom(&mut self, store: &Store, name: &str, colors: ThemeColors) -> String {
        let id = self.upsert_custom(name, colors);
        self.save_custom(store);
        id
    }

    /// The in-memory half of `add_custom`, without the store write -- split
    /// out so it's testable without touching a real database.
    fn upsert_custom(&mut self, name: &str, colors: ThemeColors) -> String {
        let id = format!("custom:{}", slugify(name));
        if let Some(existing) = self.entries.iter_mut().find(|e| e.id == id) {
            existing.label = name.to_string();
            existing.colors = colors;
        } else {
            self.entries.push(ThemeEntry {
                id: id.clone(),
                label: name.to_string(),
                colors,
                is_custom: true,
            });
        }
        id
    }

    /// Whether a theme -- built in or custom -- already goes by `name`
    /// (ignoring case and spacing), or would be saved under the same id.
    pub fn name_taken(&self, name: &str) -> bool {
        let wanted = name.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase();
        let id = format!("custom:{}", slugify(name));
        self.entries.iter().any(|entry| {
            entry.id == id || entry.label.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase() == wanted
        })
    }

    pub fn remove_custom(&mut self, store: &Store, id: &str) {
        let label = self.find(id).map(|e| e.label.clone());
        self.entries.retain(|e| e.id != id);
        self.save_custom(store);
        // Its file in the themes folder too, or it would come back: the one
        // it was read from, and the one an import would have written.
        if let Some(path) = self.files.remove(id) {
            let _ = std::fs::remove_file(path);
        }
        if let Some(label) = label {
            let _ = std::fs::remove_file(crate::theme_css::themes_dir().join(crate::theme_css::file_name(&label)));
        }
    }

    fn save_custom(&self, store: &Store) {
        let custom: Vec<ThemeEntry> = self
            .entries
            .iter()
            .filter(|e| e.is_custom)
            .cloned()
            .collect();
        store.save_custom_themes(&custom);
    }
}

fn slugify(name: &str) -> String {
    name.to_lowercase()
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { '-' })
        .collect()
}

fn set_theme_global(theme: Theme<'_>, colors: &ThemeColors) {
    theme.set_bg_base(colors.bg_base);
    theme.set_bg_raised(colors.bg_raised);
    theme.set_bg_sunken(colors.bg_sunken);
    theme.set_text_primary(colors.text_primary);
    theme.set_text_muted(colors.text_muted);
    theme.set_accent(colors.accent);
    theme.set_accent_text(colors.accent_text);
    theme.set_waveform_unplayed(colors.waveform_unplayed);
    theme.set_spectrum_bar(colors.spectrum_bar);
}

/// Writes `colors` into every top-level window's own `Theme` global
/// instance (each is a separate Slint component instantiation, so each has
/// independent global state) and syncs `theme-is-dark`, which each window's
/// own `.slint` file uses to keep std-widgets (Button/CheckBox/LineEdit/
/// MenuBar/...) in the matching built-in dark/light style.
/// Every top-level window, so a theme can be applied to all of them at
/// once (each has its own copy of the `Theme` global). Holds weak handles:
/// a window that's gone is simply skipped.
#[derive(Clone)]
pub struct ThemedWindows {
    main: slint::Weak<MainWindow>,
    properties: slint::Weak<PropertiesWindow>,
    about: slint::Weak<AboutWindow>,
    settings: slint::Weak<SettingsWindow>,
    theme_editor: slint::Weak<ThemeEditorWindow>,
    lyrics_editor: slint::Weak<LyricsEditorWindow>,
    playlist_manager: slint::Weak<PlaylistManagerWindow>,
    color_picker: slint::Weak<ColorPickerWindow>,
    logo_preview: slint::Weak<LogoPreviewWindow>,
    stats: slint::Weak<StatsWindow>,
    docs: slint::Weak<DocsWindow>,
}

impl ThemedWindows {
    // One per window the app has.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        main: &MainWindow,
        properties: &PropertiesWindow,
        about: &AboutWindow,
        settings: &SettingsWindow,
        theme_editor: &ThemeEditorWindow,
        lyrics_editor: &LyricsEditorWindow,
        playlist_manager: &PlaylistManagerWindow,
        color_picker: &ColorPickerWindow,
        logo_preview: &LogoPreviewWindow,
        stats: &StatsWindow,
        docs: &DocsWindow,
    ) -> Self {
        Self {
            main: main.as_weak(),
            properties: properties.as_weak(),
            about: about.as_weak(),
            settings: settings.as_weak(),
            theme_editor: theme_editor.as_weak(),
            lyrics_editor: lyrics_editor.as_weak(),
            playlist_manager: playlist_manager.as_weak(),
            color_picker: color_picker.as_weak(),
            logo_preview: logo_preview.as_weak(),
            stats: stats.as_weak(),
            docs: docs.as_weak(),
        }
    }

    pub fn apply(&self, colors: &ThemeColors) {
        let is_dark = is_dark_background(colors.bg_base);
        macro_rules! apply_to {
            ($($window:ident),*) => {$(
                if let Some(window) = self.$window.upgrade() {
                    set_theme_global(window.global::<Theme>(), colors);
                    window.set_theme_is_dark(is_dark);
                }
            )*};
        }
        apply_to!(main, properties, about, settings, theme_editor, lyrics_editor, playlist_manager, color_picker, logo_preview, stats, docs);
    }

    /// Shows `logo` in every window (title bar, now-playing bar, About).
    pub fn set_logo(&self, logo: &slint::Image) {
        macro_rules! apply_to {
            ($($window:ident),*) => {$(
                if let Some(window) = self.$window.upgrade() {
                    window.global::<Theme>().set_logo(logo.clone());
                }
            )*};
        }
        apply_to!(main, properties, about, settings, theme_editor, lyrics_editor, playlist_manager, color_picker, logo_preview, stats, docs);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_colors_parse_and_anything_else_is_refused() {
        assert_eq!(parse_hex_color("#b3202a"), Some(rgb(0xb3, 0x20, 0x2a)));
        assert_eq!(parse_hex_color(" B3202A "), Some(rgb(0xb3, 0x20, 0x2a)));
        for bad in ["#a\u{20ac}bc", "#\u{e9}\u{e9}\u{e9}", "#12345", "#1234567", "#12345g", "+12345", ""] {
            assert_eq!(parse_hex_color(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn builtin_themes_have_unique_ids_and_readable_text() {
        let entries = builtin_entries();
        let ids: std::collections::HashSet<_> = entries.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(ids.len(), entries.len(), "duplicate built-in theme id");
        let luma = |c: slint::Color| {
            0.299 * c.red() as f32 + 0.587 * c.green() as f32 + 0.114 * c.blue() as f32
        };
        for entry in &entries {
            let colors = entry.colors;
            for (what, fg, bg) in [
                ("text", colors.text_primary, colors.bg_base),
                ("accent text", colors.accent_text, colors.accent),
            ] {
                assert!(
                    (luma(fg) - luma(bg)).abs() > 80.0,
                    "{}: {what} too close to its background",
                    entry.label
                );
            }
        }
    }

    #[test]
    fn hex_color_round_trips_through_parse_and_format() {
        let color = parse_hex_color("#c97a26").unwrap();
        assert_eq!(color.red(), 0xc9);
        assert_eq!(color.green(), 0x7a);
        assert_eq!(color.blue(), 0x26);
        assert_eq!(color_to_hex(color), "#c97a26");
    }

    #[test]
    fn parse_hex_color_accepts_missing_hash_and_rejects_garbage() {
        assert!(parse_hex_color("1b1b1b").is_some());
        assert!(parse_hex_color("#zzzzzz").is_none());
        assert!(parse_hex_color("#abc").is_none());
    }

    #[test]
    fn names_already_in_use_are_taken_whatever_their_case() {
        let mut registry = ThemeRegistry { entries: builtin_entries(), files: Default::default() };
        assert!(registry.name_taken("dark"));
        assert!(registry.name_taken("  High   Contrast "));
        assert!(!registry.name_taken("Midnight"));
        registry.upsert_custom("Midnight", builtin_entries()[0].colors);
        assert!(registry.name_taken("MIDNIGHT"));
        // A name that would be saved under the same id is taken too.
        registry.upsert_custom("My Theme", builtin_entries()[0].colors);
        assert!(registry.name_taken("my-theme"));
    }

    #[test]
    fn upsert_custom_replaces_an_existing_theme_with_the_same_name_instead_of_duplicating() {
        // Exercises the in-memory half of `add_custom` only, so this test
        // never touches a real database.
        let mut registry = ThemeRegistry {
            entries: builtin_entries(),
            files: Default::default(),
        };
        let builtin_count = registry.entries.len();

        let first_id = registry.upsert_custom("My Theme", builtin_entries()[0].colors);
        assert_eq!(registry.entries.len(), builtin_count + 1);

        let mut second_colors = builtin_entries()[1].colors;
        second_colors.accent = rgb(0xaa, 0xbb, 0xcc);
        let second_id = registry.upsert_custom("My Theme", second_colors);

        assert_eq!(first_id, second_id);
        assert_eq!(registry.entries.len(), builtin_count + 1);
        assert_eq!(
            registry.find(&second_id).unwrap().colors.accent,
            second_colors.accent
        );
    }
}
