//! Global hotkeys (Preferences › Integrations): key combinations that
//! control the player while another program has the focus -- a game, a
//! browser. None are set at first; each is recorded by pressing it in its
//! field. Through `global-hotkey`: Windows, macOS and X11 (Wayland gives
//! apps no such keys; there the section says so).
//!
//! A hotkey pressed arrives as a [`MediaAction`], run like a media key's
//! (see `wiring::apply_media_action`).

use crate::media_keys::MediaAction;
use std::cell::RefCell;

/// What a hotkey can do: its id in the settings, its label, its action.
pub const ACTIONS: [(&str, &str, MediaAction); 9] = [
    ("play_pause", "Play / Pause", MediaAction::TogglePlayPause),
    ("stop", "Stop", MediaAction::Stop),
    ("next", "Next", MediaAction::Next),
    ("previous", "Previous", MediaAction::Previous),
    ("seek_forward", "Forward 10 s", MediaAction::SeekBy(10.0)),
    ("seek_back", "Back 10 s", MediaAction::SeekBy(-10.0)),
    ("volume_up", "Volume up", MediaAction::ChangeVolume(0.05)),
    ("volume_down", "Volume down", MediaAction::ChangeVolume(-0.05)),
    ("show", "Show the window", MediaAction::Raise),
];

/// The combination a key pressed in a hotkey's field makes ("Ctrl+Alt+P"):
/// `Ok(None)` while only modifiers are down, an error for a key that would
/// take over typing everywhere (a letter on its own).
pub fn combo(text: &str, ctrl: bool, alt: bool, shift: bool, meta: bool) -> Result<Option<String>, String> {
    let key = match text {
        "\u{0010}" | "\u{0011}" | "\u{0012}" | "\u{0013}" | "\u{0014}" | "\u{0015}" | "\u{0016}" | "\u{0017}"
        | "\u{0018}" => return Ok(None),
        "\u{0008}" => "Backspace".to_string(),
        "\u{0009}" => "Tab".to_string(),
        "\u{000a}" => "Enter".to_string(),
        "\u{001b}" => "Escape".to_string(),
        "\u{007f}" => "Delete".to_string(),
        " " => "Space".to_string(),
        "\u{F700}" => "Up".to_string(),
        "\u{F701}" => "Down".to_string(),
        "\u{F702}" => "Left".to_string(),
        "\u{F703}" => "Right".to_string(),
        "\u{F727}" => "Insert".to_string(),
        "\u{F729}" => "Home".to_string(),
        "\u{F72B}" => "End".to_string(),
        "\u{F72C}" => "PageUp".to_string(),
        "\u{F72D}" => "PageDown".to_string(),
        "\u{F730}" => "Pause".to_string(),
        text => {
            let mut chars = text.chars();
            match (chars.next(), chars.next()) {
                (Some(c @ '\u{F704}'..='\u{F71B}'), None) => format!("F{}", u32::from(c) - 0xF704 + 1),
                (Some(c), None) if c.is_ascii_alphanumeric() => c.to_ascii_uppercase().to_string(),
                // By name: ";" is what separates the saved hotkeys.
                (Some(';'), None) => "Semicolon".to_string(),
                (Some(c @ ('`' | '-' | '=' | '[' | ']' | '\\' | '\'' | ',' | '.' | '/')), None) => c.to_string(),
                _ => return Err("That key can't be a hotkey: try a letter, a number or F1 to F24, with Ctrl or Alt.".into()),
            }
        }
    };
    // A function key past F12 or Pause is free to use alone; anything
    // else alone would stop it reaching every other program.
    let alone_is_fine = key == "Pause" || key.strip_prefix('F').and_then(|n| n.parse::<u32>().ok()).is_some_and(|n| n > 12);
    if !(ctrl || alt || meta || alone_is_fine) {
        return Err(format!("{key} on its own would be taken from every program: add Ctrl, Alt or {}.", meta_name()));
    }
    let mut parts = Vec::new();
    if ctrl {
        parts.push("Ctrl".to_string());
    }
    if alt {
        parts.push("Alt".to_string());
    }
    if shift {
        parts.push("Shift".to_string());
    }
    if meta {
        parts.push(meta_name().to_string());
    }
    parts.push(key);
    Ok(Some(parts.join("+")))
}

/// The Windows/Command key's name here.
fn meta_name() -> &'static str {
    if cfg!(target_os = "macos") { "Cmd" } else { "Super" }
}

/// The hotkeys as saved: `id=combo` pairs, `;` between.
pub fn parse_saved(text: &str) -> Vec<(String, String)> {
    text.split(';')
        .filter_map(|pair| pair.split_once('='))
        .filter(|(id, combo)| ACTIONS.iter().any(|(known, ..)| known == id) && !combo.trim().is_empty())
        .map(|(id, combo)| (id.to_string(), combo.trim().to_string()))
        .collect()
}

/// The other way: `id=combo;id=combo`.
pub fn to_saved(hotkeys: &[(String, String)]) -> String {
    hotkeys.iter().map(|(id, combo)| format!("{id}={combo}")).collect::<Vec<_>>().join(";")
}

/// The system's hotkeys, as registered now.
pub struct GlobalHotkeys {
    manager: Option<global_hotkey::GlobalHotKeyManager>,
    /// Each hotkey registered, with its action.
    registered: RefCell<Vec<(global_hotkey::hotkey::HotKey, MediaAction)>>,
}

impl GlobalHotkeys {
    /// Connected to the system's hotkeys (on the window's thread, as
    /// Windows and macOS want). Not available: no hotkeys, said in
    /// Preferences.
    #[cfg_attr(test, allow(dead_code))]
    pub fn new() -> Self {
        let manager = if wayland_only() {
            None
        } else {
            global_hotkey::GlobalHotKeyManager::new()
                .map_err(|e| tracing::warn!("global hotkeys aren't available: {e}"))
                .ok()
        };
        Self { manager, registered: RefCell::new(Vec::new()) }
    }

    /// One that never reaches the system: for the tests, which mustn't
    /// take keys from the desktop they run on.
    #[cfg(test)]
    pub fn without_system() -> Self {
        Self { manager: None, registered: RefCell::new(Vec::new()) }
    }

    pub fn available(&self) -> bool {
        self.manager.is_some()
    }

    /// Registers `hotkeys` (action id, combination) in place of those
    /// before. Returns, for each one that couldn't be, why: another
    /// program has it, or it doesn't read.
    pub fn set(&self, hotkeys: &[(String, String)]) -> Vec<(String, String)> {
        let mut problems = Vec::new();
        let Some(manager) = &self.manager else { return problems };
        let old: Vec<_> = self.registered.borrow_mut().drain(..).map(|(hotkey, _)| hotkey).collect();
        if let Err(e) = manager.unregister_all(&old) {
            tracing::warn!("global hotkeys not let go of: {e}");
        }
        for (id, text) in hotkeys {
            let Some((.., action)) = ACTIONS.iter().find(|(known, ..)| known == id) else { continue };
            let hotkey = match text.parse::<global_hotkey::hotkey::HotKey>() {
                Ok(hotkey) => hotkey,
                Err(e) => {
                    problems.push((id.clone(), format!("{text} doesn't read as keys ({e})")));
                    continue;
                }
            };
            if self.registered.borrow().iter().any(|(taken, _)| *taken == hotkey) {
                problems.push((id.clone(), format!("{text} is set for another action too")));
                continue;
            }
            match manager.register(hotkey) {
                Ok(()) => self.registered.borrow_mut().push((hotkey, action.clone())),
                Err(e) => problems.push((id.clone(), format!("{text} is taken by another program ({e})"))),
            }
        }
        problems
    }

    /// The next hotkey pressed, as what it does.
    pub fn try_recv(&self) -> Option<MediaAction> {
        self.manager.as_ref()?;
        while let Ok(event) = global_hotkey::GlobalHotKeyEvent::receiver().try_recv() {
            if event.state() != global_hotkey::HotKeyState::Pressed {
                continue;
            }
            let action = self.registered.borrow().iter().find(|(hotkey, _)| hotkey.id() == event.id()).map(|(_, a)| a.clone());
            if action.is_some() {
                return action;
            }
        }
        None
    }
}

/// Connects Preferences' Global hotkeys section: the hotkeys saved are
/// registered and shown; one pressed in its field is recorded, registered
/// and saved, one cleared is let go.
pub fn wire(
    preferences: &ui::SettingsWindow,
    settings: &std::rc::Rc<RefCell<crate::settings::Settings>>,
    store: &std::rc::Rc<crate::store::Store>,
    hotkeys: std::rc::Rc<GlobalHotkeys>,
) {
    use slint::{ComponentHandle, ModelRc, VecModel};
    use std::rc::Rc;
    fn show(preferences: &ui::SettingsWindow, saved: &[(String, String)], problems: &[(String, String)]) {
        let of = |list: &[(String, String)], id: &str| list.iter().find(|(known, _)| known == id).map(|(_, text)| text.clone());
        let rows: Vec<ui::HotkeyRow> = ACTIONS
            .iter()
            .map(|(id, label, _)| ui::HotkeyRow {
                label: (*label).into(),
                combo: of(saved, id).unwrap_or_default().into(),
                problem: of(problems, id).unwrap_or_default().into(),
            })
            .collect();
        preferences.set_hotkeys(ModelRc::from(Rc::new(VecModel::from(rows))));
    }
    /// The hotkeys become `saved`: kept, registered, shown.
    fn change(
        preferences: &ui::SettingsWindow,
        settings: &RefCell<crate::settings::Settings>,
        store: &crate::store::Store,
        hotkeys: &GlobalHotkeys,
        saved: &[(String, String)],
    ) {
        settings.borrow_mut().global_hotkeys = to_saved(saved);
        settings.borrow().save(store);
        let problems = hotkeys.set(saved);
        show(preferences, saved, &problems);
    }
    preferences.set_hotkeys_available(hotkeys.available() || cfg!(test));
    let saved = parse_saved(&settings.borrow().global_hotkeys);
    let problems = hotkeys.set(&saved);
    show(preferences, &saved, &problems);
    {
        let (settings, store, hotkeys) = (settings.clone(), store.clone(), hotkeys.clone());
        let weak = preferences.as_weak();
        preferences.on_hotkey_pressed(move |index, text, ctrl, alt, shift, meta| {
            let (Some(preferences), Some((id, ..))) = (weak.upgrade(), usize::try_from(index).ok().and_then(|i| ACTIONS.get(i))) else {
                return true;
            };
            match combo(&text, ctrl, alt, shift, meta) {
                // Only modifiers so far: still listening.
                Ok(None) => false,
                Err(e) => {
                    preferences.set_hotkeys_note(e.into());
                    false
                }
                Ok(Some(combo)) => {
                    preferences.set_hotkeys_note("".into());
                    let mut saved = parse_saved(&settings.borrow().global_hotkeys);
                    saved.retain(|(known, _)| known != id);
                    saved.push((id.to_string(), combo));
                    change(&preferences, &settings, &store, &hotkeys, &saved);
                    true
                }
            }
        });
    }
    {
        let (settings, store) = (settings.clone(), store.clone());
        let weak = preferences.as_weak();
        preferences.on_hotkey_cleared(move |index| {
            let (Some(preferences), Some((id, ..))) = (weak.upgrade(), usize::try_from(index).ok().and_then(|i| ACTIONS.get(i))) else {
                return;
            };
            preferences.set_hotkeys_note("".into());
            let mut saved = parse_saved(&settings.borrow().global_hotkeys);
            saved.retain(|(known, _)| known != id);
            change(&preferences, &settings, &store, &hotkeys, &saved);
        });
    }
}

/// A Wayland session without X11 for the app: no global keys to be had
/// (X11's, through XWayland, would only work over X11 windows).
#[cfg_attr(test, allow(dead_code))]
fn wayland_only() -> bool {
    cfg!(all(unix, not(target_os = "macos")))
        && std::env::var_os("WAYLAND_DISPLAY").is_some()
        && std::env::var("XDG_SESSION_TYPE").is_ok_and(|t| t == "wayland")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_pressed_make_combinations() {
        assert_eq!(combo("p", true, true, false, false), Ok(Some("Ctrl+Alt+P".into())));
        assert_eq!(combo("\u{F703}", true, false, true, false), Ok(Some("Ctrl+Shift+Right".into())));
        assert_eq!(combo("\u{F70B}", false, true, false, false), Ok(Some("Alt+F8".into())));
        assert_eq!(combo("\u{F710}", false, false, false, false), Ok(Some("F13".into())), "past F12: alone is fine");
        assert_eq!(combo(" ", false, false, false, true), Ok(Some(format!("{}+Space", meta_name()))));
        assert_eq!(combo("\u{0011}", true, false, false, false), Ok(None), "only a modifier yet");
        assert!(combo("p", false, false, true, false).unwrap_err().contains("on its own"));
        assert!(combo("é", true, false, false, false).is_err());
        // What's made is what global-hotkey reads.
        assert_eq!(combo(";", true, false, false, false), Ok(Some("Ctrl+Semicolon".into())), "not the saved list's \";\"");
        for made in ["Ctrl+Alt+P", "Ctrl+Shift+Right", "Alt+F8", "F13", "Ctrl+Alt+PageUp", "Ctrl+/", "Super+Space", "Ctrl+Semicolon", "Ctrl+="] {
            assert!(made.parse::<global_hotkey::hotkey::HotKey>().is_ok(), "{made}");
        }
    }

    #[test]
    fn hotkeys_are_saved_and_read_back() {
        let hotkeys = vec![
            ("play_pause".to_string(), "Ctrl+Alt+P".to_string()),
            ("next".to_string(), "Ctrl+Alt+Right".to_string()),
            ("stop".to_string(), "Ctrl+Semicolon".to_string()),
            ("previous".to_string(), "Ctrl+=".to_string()),
        ];
        assert_eq!(parse_saved(&to_saved(&hotkeys)), hotkeys);
        assert_eq!(parse_saved("unknown=Ctrl+X;stop=;next=Alt+N"), [("next".to_string(), "Alt+N".to_string())]);
    }

    #[test]
    fn without_the_system_nothing_is_registered() {
        let hotkeys = GlobalHotkeys::without_system();
        assert!(!hotkeys.available());
        assert!(hotkeys.set(&[("stop".into(), "Ctrl+Alt+S".into())]).is_empty());
        assert_eq!(hotkeys.try_recv(), None);
    }
}
