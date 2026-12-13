//! The lyrics' looks: plain, or one of the themed looks -- the scroll, the
//! prompter, the big LCD -- chosen in Preferences > Lyrics and switched on
//! and off by the button on the lyrics panel (see `LyricsView`).
//!
//! [`LyricsLook`] is the choice as saved with the settings; [`wire`]
//! keeps the main window's lyrics, Preferences' Lyrics tab and the settings
//! in step. [`segment_text`] folds a line into what the segment display
//! can show.

use crate::settings::{PrefsTab, Settings};
use crate::store::Store;
use slint::ComponentHandle;
use std::cell::RefCell;
use std::rc::Rc;
use ui::{MainWindow, SegmentText, SettingsWindow};

/// A themed look, in the order Preferences lists them (`LyricsLooks.ids`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LyricsTheme {
    /// Ink on parchment between two wooden rods.
    #[default]
    Scroll,
    /// Big white text on black, read at a cue arrow.
    Prompter,
    /// A backlit two-line display.
    Lcd,
    /// A 14-segment display.
    Segment,
}

impl LyricsTheme {
    pub const ALL: [LyricsTheme; 4] = [Self::Scroll, Self::Prompter, Self::Lcd, Self::Segment];

    /// Its id, shared with Slint and the settings.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Scroll => "scroll",
            Self::Prompter => "prompter",
            Self::Lcd => "lcd",
            Self::Segment => "segment",
        }
    }

    /// An id read back: the scroll for anything unknown.
    pub fn parse(id: &str) -> Self {
        Self::ALL.into_iter().find(|t| t.as_str() == id).unwrap_or_default()
    }

    pub fn index(self) -> usize {
        Self::ALL.iter().position(|&t| t == self).unwrap_or(0)
    }
}

/// The LCD's backlight colour, in Preferences' order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LcdBacklight {
    #[default]
    Green,
    Amber,
    Blue,
}

impl LcdBacklight {
    pub const ALL: [LcdBacklight; 3] = [Self::Green, Self::Amber, Self::Blue];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Green => "green",
            Self::Amber => "amber",
            Self::Blue => "blue",
        }
    }

    pub fn parse(id: &str) -> Self {
        Self::ALL.into_iter().find(|c| c.as_str() == id).unwrap_or_default()
    }
}

/// The segment display's colour, in Preferences' order: a vacuum-
/// fluorescent display's cyan, or a red or green LED's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SegmentColor {
    #[default]
    Cyan,
    Red,
    Green,
}

impl SegmentColor {
    pub const ALL: [SegmentColor; 3] = [Self::Cyan, Self::Red, Self::Green];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Cyan => "cyan",
            Self::Red => "red",
            Self::Green => "green",
        }
    }

    pub fn parse(id: &str) -> Self {
        Self::ALL.into_iter().find(|c| c.as_str() == id).unwrap_or_default()
    }
}

/// The prompter's text size: small, medium (the default) or large.
pub const PROMPTER_SIZES: usize = 3;

/// The lyrics' look as saved.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LyricsLook {
    /// The themed look is on (else the plain one).
    pub themed: bool,
    pub theme: LyricsTheme,
    /// 0 small, 1 medium, 2 large.
    pub prompter_size: u8,
    pub lcd: LcdBacklight,
    pub segment: SegmentColor,
}

impl Default for LyricsLook {
    fn default() -> Self {
        Self { themed: false, theme: LyricsTheme::Scroll, prompter_size: 1, lcd: LcdBacklight::Green, segment: SegmentColor::Cyan }
    }
}

impl LyricsLook {
    /// Read from the saved settings' `get`. Before there were looks, the
    /// scroll was switched on with `lyrics_vintage`: that becomes the
    /// scroll, switched on.
    pub fn load(get: impl Fn(&str) -> Option<String>) -> Self {
        let mut look = Self::default();
        if get("lyrics_vintage").as_deref() == Some("true") {
            look.themed = true;
        }
        if let Some(v) = get("lyrics_themed") {
            look.themed = v == "true";
        }
        if let Some(v) = get("lyrics_theme") {
            look.theme = LyricsTheme::parse(&v);
        }
        if let Some(v) = get("lyrics_prompter_size").and_then(|v| v.parse::<u8>().ok()) {
            look.prompter_size = v.min(PROMPTER_SIZES as u8 - 1);
        }
        if let Some(v) = get("lyrics_lcd") {
            look.lcd = LcdBacklight::parse(&v);
        }
        if let Some(v) = get("lyrics_segment") {
            look.segment = SegmentColor::parse(&v);
        }
        look
    }

    /// The saved settings' entries.
    pub fn entries(&self) -> [(&'static str, String); 5] {
        [
            ("lyrics_themed", self.themed.to_string()),
            ("lyrics_theme", self.theme.as_str().to_string()),
            ("lyrics_prompter_size", self.prompter_size.to_string()),
            ("lyrics_lcd", self.lcd.as_str().to_string()),
            ("lyrics_segment", self.segment.as_str().to_string()),
        ]
    }

    /// Shows it in the main window's lyrics and in Preferences.
    pub fn show(&self, window: &MainWindow, preferences: &SettingsWindow) {
        window.set_lyrics_themed(self.themed);
        window.set_lyrics_theme(self.theme.as_str().into());
        window.set_lyrics_prompter_size(i32::from(self.prompter_size));
        window.set_lyrics_lcd_color(self.lcd.as_str().into());
        window.set_lyrics_segment_color(self.segment.as_str().into());
        preferences.set_lyrics_themed(self.themed);
        preferences.set_lyrics_theme_index(self.theme.index() as i32);
        preferences.set_lyrics_prompter_size(i32::from(self.prompter_size));
        preferences.set_lyrics_lcd_index(LcdBacklight::ALL.iter().position(|&c| c == self.lcd).unwrap_or(0) as i32);
        preferences
            .set_lyrics_segment_index(SegmentColor::ALL.iter().position(|&c| c == self.segment).unwrap_or(0) as i32);
    }
}

/// Keeps the lyrics panel's buttons, Preferences > Lyrics and the saved
/// settings in step.
pub fn wire(window: &MainWindow, preferences: &SettingsWindow, settings: Rc<RefCell<Settings>>, store: Rc<Store>) {
    settings.borrow().lyrics.show(window, preferences);
    preferences.set_lyrics_tab(PrefsTab::Lyrics.index());
    // Each window has its own copy of Slint's globals.
    for segments in [window.global::<SegmentText>(), preferences.global::<SegmentText>()] {
        segments.on_fold(|line| segment_text(&line).into());
        segments.on_window(|text, first, count| segment_window(&text, first, count).into());
    }

    // Every change goes through here: saved, then shown everywhere.
    let change = {
        let window = window.as_weak();
        let preferences = preferences.as_weak();
        Rc::new(move |edit: &dyn Fn(&mut LyricsLook)| {
            let look = {
                let mut settings = settings.borrow_mut();
                edit(&mut settings.lyrics);
                settings.save(&store);
                settings.lyrics
            };
            if let (Some(window), Some(preferences)) = (window.upgrade(), preferences.upgrade()) {
                look.show(&window, &preferences);
            }
        })
    };

    {
        let change = change.clone();
        window.on_lyrics_theme_toggled(move || change(&|look| look.themed = !look.themed));
    }
    {
        let preferences = preferences.as_weak();
        window.on_lyrics_settings_clicked(move || {
            if let Some(preferences) = preferences.upgrade() {
                preferences.set_current_tab(PrefsTab::Lyrics.index());
                crate::platform::show_in_front(preferences.window());
            }
        });
    }
    {
        let change = change.clone();
        preferences.on_lyrics_themed_toggled(move |on| change(&|look| look.themed = on));
    }
    {
        let change = change.clone();
        preferences.on_lyrics_theme_chosen(move |index| {
            let theme = usize::try_from(index).ok().and_then(|i| LyricsTheme::ALL.get(i).copied());
            if let Some(theme) = theme {
                // Choosing a look means wanting to see it.
                change(&|look| {
                    look.theme = theme;
                    look.themed = true;
                });
            }
        });
    }
    {
        let change = change.clone();
        preferences.on_lyrics_prompter_size_chosen(move |size| {
            if let Ok(size) = u8::try_from(size) {
                if usize::from(size) < PROMPTER_SIZES {
                    change(&|look| look.prompter_size = size);
                }
            }
        });
    }
    {
        let change = change.clone();
        preferences.on_lyrics_lcd_chosen(move |index| {
            let backlight = usize::try_from(index).ok().and_then(|i| LcdBacklight::ALL.get(i).copied());
            if let Some(backlight) = backlight {
                change(&|look| look.lcd = backlight);
            }
        });
    }
    preferences.on_lyrics_segment_chosen(move |index| {
        let color = usize::try_from(index).ok().and_then(|i| SegmentColor::ALL.get(i).copied());
        if let Some(color) = color {
            change(&|look| look.segment = color);
        }
    });
}

/// The capital letter (or sign) each of U+00C0 to U+017F folds to:
/// Latin-1 and Latin Extended-A, accents dropped ("É" to "E"), the rest by
/// likeness ("Ø" to "O", "Ł" to "L"). `?` marks the ones that become two
/// letters, in [`fold_char`].
const LATIN_FOLDS: &str = "AAAAAA?CEEEEIIIIDNOOOOOXOUUUUYP?AAAAAA?CEEEEIIIIDNOOOOO/OUUUUYPYAAAAAACCCCCCCCDDDDEEEEEEEEEEGGGGGGGGHHHHIIIIIIIIII??JJKKKLLLLLLLLLLNNNNNN?NNOOOOOO??RRRRRRSSSSSSSSTTTTTTUUUUUUUUUUUUWWYYYZZZZZZS";

/// A line as the segment display shows it: in capitals, each character one
/// of the font's, one cell wide -- accents dropped, typographic quotes and
/// dashes made plain, anything it has no shape for left as a blank cell.
/// A blank cell is the font's "all segments off" (`!`), not a space: text
/// layout gives spaces a width of its own, which would put the cells after
/// one out of line.
/// The font's full stop takes no cell (it lights the cell before's dot)
/// and its colon a narrow one, so neither is kept: they'd put the cells
/// out of line with the unlit ones behind.
pub fn segment_text(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    for c in line.chars() {
        fold_char(c, &mut out);
    }
    out
}

/// `count` characters of `text` from the `first` on (see
/// `SegmentText.window`): fewer at its end, none for a negative count.
pub fn segment_window(text: &str, first: i32, count: i32) -> String {
    let first = usize::try_from(first).unwrap_or(0);
    let count = usize::try_from(count).unwrap_or(0);
    text.chars().skip(first).take(count).collect()
}

/// The font's blank cell: every segment off.
const BLANK: char = '!';

fn fold_char(c: char, out: &mut String) {
    let plain = match c {
        // The font's own, each one cell.
        'A'..='Z' | '0'..='9' => c,
        ' ' => BLANK,
        'a'..='z' => c.to_ascii_uppercase(),
        '"' | '$' | '%' | '&' | '\'' | '(' | ')' | '*' | '+' | ',' | '-' | '/' | '<' | '=' | '>' | '?' | '@'
        | '\\' | '^' | '_' | '`' | '|' => c,
        // Shapes it lacks, made like ones it has.
        '[' | '{' => '(',
        ']' | '}' => ')',
        ';' => ',',
        '.' | ':' => return,
        '\u{2018}' | '\u{2019}' | '\u{201a}' | '\u{2032}' | '\u{b4}' => '\'',
        '\u{201c}' | '\u{201d}' | '\u{201e}' | '\u{ab}' | '\u{bb}' | '\u{2033}' => '"',
        '\u{2010}'..='\u{2015}' | '\u{2212}' => '-',
        '\u{2026}' => return,
        // The font's "!" is its blank cell: it has no exclamation mark.
        '!' | '\u{a1}' | '#' => BLANK,
        '\u{bf}' => '?',
        '\u{c6}' | '\u{e6}' => return out.push_str("AE"),
        '\u{df}' => return out.push_str("SS"),
        '\u{132}' | '\u{133}' => return out.push_str("IJ"),
        '\u{149}' => return out.push_str("'N"),
        '\u{152}' | '\u{153}' => return out.push_str("OE"),
        '\u{c0}'..='\u{17f}' => LATIN_FOLDS.as_bytes()[c as usize - 0xc0] as char,
        // Whitespace of any kind, and everything else (a blank cell keeps
        // the line's length: "♪ la ♪" stays "  LA  ").
        _ if c.is_control() => return,
        _ => BLANK,
    };
    out.push(plain);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn load(pairs: &[(&str, &str)]) -> LyricsLook {
        let map: HashMap<String, String> = pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        LyricsLook::load(|key| map.get(key).cloned())
    }

    #[test]
    fn looks_round_trip_and_unknown_values_fall_back() {
        let look = LyricsLook {
            themed: true,
            theme: LyricsTheme::Segment,
            prompter_size: 2,
            lcd: LcdBacklight::Amber,
            segment: SegmentColor::Red,
        };
        let entries = look.entries();
        let pairs: Vec<(&str, &str)> = entries.iter().map(|(k, v)| (*k, v.as_str())).collect();
        assert_eq!(load(&pairs), look);

        let odd = load(&[("lyrics_theme", "hologram"), ("lyrics_lcd", "pink"), ("lyrics_prompter_size", "9")]);
        assert_eq!(odd.theme, LyricsTheme::Scroll);
        assert_eq!(odd.lcd, LcdBacklight::Green);
        assert_eq!(load(&[("lyrics_segment", "plaid")]).segment, SegmentColor::Cyan);
        assert_eq!(odd.prompter_size, 2);
        assert_eq!(load(&[("lyrics_prompter_size", "big")]).prompter_size, 1);
        for theme in LyricsTheme::ALL {
            assert_eq!(LyricsTheme::parse(theme.as_str()), theme);
            assert_eq!(LyricsTheme::ALL[theme.index()], theme);
        }
    }

    /// Preferences lists the looks by `LyricsLooks.ids`, and answers with
    /// their positions: the same order as `LyricsTheme::ALL`.
    #[test]
    fn the_window_lists_the_looks_in_the_same_order() {
        let source = include_str!("../../ui/ui/lyrics_view.slint");
        let ids = source.split("ids: [").nth(1).and_then(|rest| rest.split(']').next()).unwrap();
        let ids: Vec<&str> = ids.split(',').map(|id| id.trim().trim_matches('"')).collect();
        let expected: Vec<&str> = LyricsTheme::ALL.iter().map(|t| t.as_str()).collect();
        assert_eq!(ids, expected);
    }

    #[test]
    fn lines_fold_into_the_segment_fonts_cells() {
        assert_eq!(segment_text("Don’t stop — “believin’”…"), "DON'T!STOP!-!\"BELIEVIN'\"");
        assert_eq!(segment_text("Mr. Brown: 9:30!"), "MR!BROWN!930!");
        assert_eq!(segment_text("Ça va, Łódź? Æsir straße ﬁ"), "CA!VA,!LODZ?!AESIR!STRASSE!!");
        assert_eq!(segment_text("[x] {y}; #1\t♪"), "(X)!(Y),!!1!");
        assert_eq!(segment_window("ABCDEF", 2, 3), "CDE");
        assert_eq!(segment_window("ABCDEF", 4, 9), "EF");
        assert_eq!(segment_window("ABC", -1, 2), "AB");
        assert_eq!(segment_window("ABC", 1, -2), "");
        // Every letter of the table folds to one of the font's characters.
        for c in (0xc0u32..0x180).filter_map(char::from_u32) {
            let folded = segment_text(&c.to_string());
            assert!(!folded.is_empty() && folded.chars().all(|f| f.is_ascii_uppercase() || "'/X".contains(f)), "{c:?} -> {folded:?}");
        }
    }

    #[test]
    fn the_old_scroll_switch_becomes_the_scroll_look() {
        assert_eq!(load(&[]), LyricsLook::default());
        let old = load(&[("lyrics_vintage", "true")]);
        assert!(old.themed);
        assert_eq!(old.theme, LyricsTheme::Scroll);
        // Saved since: the new key wins.
        assert!(!load(&[("lyrics_vintage", "true"), ("lyrics_themed", "false")]).themed);
    }
}
