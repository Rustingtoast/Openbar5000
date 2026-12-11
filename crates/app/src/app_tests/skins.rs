//! Skins: a plugin's own window in the classic one's place.

use super::*;
use slint::platform::{Key, WindowEvent};
use slint::Model;
use slint_interpreter::{ComponentInstance, Value};

/// A skin that shows the song playing.
const TINY: &str = r#"import { Player } from "@openbar";
export component Skin inherits Rectangle {
    Text { text: Player.title; }
}
"#;

const BROKEN: &str = "export component Skin inherits Rectangle { oops }\n";

/// Writes a plugin "tiny" whose skin "Tiny" is `source`; its file.
fn skin_plugin(dir: &Path, source: &str) -> PathBuf {
    named_skin_plugin(dir, "tiny", "Tiny", source)
}

/// Writes a plugin `id` whose skin `name` is `source`; its file.
fn named_skin_plugin(dir: &Path, id: &str, name: &str, source: &str) -> PathBuf {
    let folder = dir.join("plugins").join(id);
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(
        folder.join("plugin.toml"),
        format!("id = \"{id}\"\nname = \"{name}\"\nversion = \"1.0.0\"\napi = 1\n\n[[skins]]\nname = \"{name}\"\nfile = \"{id}.slint\"\n"),
    )
    .unwrap();
    let file = folder.join(format!("{id}.slint"));
    std::fs::write(&file, source).unwrap();
    file
}

fn choose_before_start(store: &Store, id: &str) {
    let mut settings = crate::settings::Settings::load(store);
    settings.skin = id.to_string();
    settings.save(store);
}

impl App {
    /// The skin's window, if one is showing.
    fn skin(&self) -> Option<ComponentInstance> {
        self.handles.skins.window().and_then(|w| w.upgrade())
    }

    fn classic_showing(&self) -> bool {
        self.window.window().is_visible() && self.skin().is_none()
    }
}

fn player(skin: &ComponentInstance, name: &str) -> Value {
    skin.get_global_property("Player", name).unwrap()
}

fn text(value: Value) -> String {
    match value {
        Value::String(s) => s.to_string(),
        other => panic!("not a string: {other:?}"),
    }
}

#[test]
fn a_chosen_skin_takes_the_windows_place_and_drives_the_player() {
    let app = App::prepared(|dir, store| {
        skin_plugin(dir, TINY);
        choose_before_start(store, "tiny/Tiny");
    });
    app.past_overlays();
    let skin = app.skin().expect("the skin showing");
    assert!(skin.window().is_visible());
    assert!(!app.window.window().is_visible(), "the classic window hidden");

    // What it shows follows the player.
    app.songs(&["a.wav", "b.wav"]);
    app.window.invoke_row_clicked(0);
    app.wait_playing(true);
    app.tick(40);
    assert_eq!(text(player(&skin, "title")), "a");
    assert_eq!(player(&skin, "playing"), Value::Bool(true));
    match player(&skin, "playlist") {
        Value::Model(rows) => assert!(rows.row_count() >= 2, "{} rows", rows.row_count()),
        other => panic!("{other:?}"),
    }

    // What it does is what the classic window's buttons do.
    skin.invoke_global("Player", "seek", &[Value::Number(20.0)]).unwrap();
    app.wait_for("the seek", |app| app.window.get_position_seconds() > 19.0);
    skin.invoke_global("Player", "next", &[]).unwrap();
    app.wait_for("the next song", |app| app.window.get_track_title() == "b");
    app.tick(40);
    assert_eq!(text(player(&skin, "title")), "b");
    skin.invoke_global("Player", "play-pause", &[]).unwrap();
    app.wait_playing(false);
    // A skin's mistake goes no further than the classic window's checks.
    skin.invoke_global("Player", "play-row", &[Value::Number(99.0)]).unwrap();
    skin.invoke_global("Player", "set-volume", &[Value::Number(7.0)]).unwrap();
    app.tick(20);
    assert!(app.window.get_volume() <= 1.0);
    // And what isn't a number at all (a skin's 0/0, 1/0) goes nowhere.
    let volume = app.window.get_volume();
    skin.invoke_global("Player", "set-volume", &[Value::Number(f64::NAN)]).unwrap();
    skin.invoke_global("Player", "seek", &[Value::Number(f64::INFINITY)]).unwrap();
    skin.invoke_global("Player", "seek", &[Value::Number(1e40)]).unwrap();
    app.tick(20);
    assert_eq!(app.window.get_volume(), volume);
    assert!(!app.saved().volume.is_nan());

    // Its menu bar reaches everything else.
    skin.invoke("menu", &[Value::String("preferences".into())]).unwrap();
    app.tick(20);
    assert!(app.handles.settings_window.window().is_visible());
    match skin.get_property("skins").unwrap() {
        Value::Model(titles) => assert_eq!(titles.row_count(), 2, "Classic and Tiny"),
        other => panic!("{other:?}"),
    }
    assert_eq!(skin.get_property("skin-index").unwrap(), Value::Number(1.0));

    // Ctrl+Shift+K, whatever the skin, goes back, and that's remembered.
    for key in [Key::Control, Key::Shift] {
        skin.window().dispatch_event(WindowEvent::KeyPressed { text: key.into() });
    }
    skin.window().dispatch_event(WindowEvent::KeyPressed { text: "K".into() });
    app.tick(20);
    assert!(app.classic_showing());
    assert_eq!(app.saved().skin, "");
    drop(skin);
}

#[test]
fn a_skin_is_chosen_in_preferences_and_left_from_its_menu() {
    let app = App::prepared(|dir, _| {
        skin_plugin(dir, TINY);
    });
    app.past_overlays();
    let settings = &app.handles.settings_window;
    assert!(app.classic_showing());
    assert_eq!(settings.get_skin_choices().iter().map(|t| t.to_string()).collect::<Vec<_>>(), ["Classic", "Tiny"]);
    assert_eq!(settings.get_skin_index(), 0);

    settings.invoke_skin_chosen(1);
    app.tick(20);
    let skin = app.skin().expect("the skin showing");
    assert_eq!(settings.get_skin_index(), 1);
    assert_eq!(app.saved().skin, "tiny/Tiny");

    // View > Skin > Classic.
    skin.invoke("skin-chosen", &[Value::Number(0.0)]).unwrap();
    drop(skin);
    app.tick(20);
    assert!(app.classic_showing());
    assert_eq!(settings.get_skin_index(), 0);
    // Restarted: as it was left.
    let app = app.restart();
    assert!(app.classic_showing());
}

#[test]
fn a_broken_skin_says_where_and_shows_once_fixed() {
    let mut file = PathBuf::new();
    let app = App::prepared(|dir, store| {
        file = skin_plugin(dir, BROKEN);
        choose_before_start(store, "tiny/Tiny");
    });
    app.past_overlays();
    // The classic window, and why.
    assert!(app.classic_showing());
    let error = app.handles.settings_window.get_skin_error().to_string();
    assert!(error.contains("tiny.slint:1:"), "{error}");
    assert_eq!(app.saved().skin, "tiny/Tiny", "still chosen");

    // Fixed: it shows.
    std::fs::write(&file, TINY).unwrap();
    app.tick(1100);
    assert!(app.skin().is_some(), "{}", app.handles.skins.error());
    assert_eq!(app.handles.settings_window.get_skin_error().as_str(), "");

    // Broken while showing: it stays as it was, and says why.
    std::fs::write(&file, BROKEN).unwrap();
    app.tick(1100);
    assert!(app.skin().is_some());
    assert!(app.handles.settings_window.get_skin_error().contains("tiny.slint:1:"));
    // Said over the skin too: the classic window's status bar is hidden.
    let error = text(app.skin().unwrap().get_property("error").unwrap());
    assert!(error.contains("tiny.slint:1:"), "{error}");
    // And fixed again: all's well.
    std::fs::write(&file, TINY.replace("Rectangle {", "Rectangle { background: red;")).unwrap();
    app.tick(1100);
    assert_eq!(app.handles.settings_window.get_skin_error().as_str(), "");
}

#[test]
fn another_skin_that_doesnt_compile_is_chosen_and_watched_from_the_classic_window() {
    let mut broken = PathBuf::new();
    let app = App::prepared(|dir, store| {
        skin_plugin(dir, TINY);
        broken = named_skin_plugin(dir, "other", "Other", BROKEN);
        choose_before_start(store, "tiny/Tiny");
    });
    app.past_overlays();
    assert!(app.skin().is_some());
    // Choosing it: not Tiny still showing, as if it were Other's last
    // version, but the classic window, saying why.
    app.handles.skins.choose("other/Other");
    app.tick(20);
    assert!(app.classic_showing(), "the classic window, not Tiny");
    assert!(app.handles.skins.error().contains("other.slint:1:"), "{}", app.handles.skins.error());
    assert_eq!(app.saved().skin, "other/Other");
    // Fixed: it shows.
    std::fs::write(&broken, TINY).unwrap();
    app.tick(1100);
    let showing = app.handles.skins.showing().expect("Other showing");
    assert_eq!(showing.id(), "other/Other");
}

#[test]
fn a_broken_skin_whose_plugin_stops_isnt_shown_once_fixed() {
    let mut file = PathBuf::new();
    let app = App::prepared(|dir, store| {
        file = skin_plugin(dir, BROKEN);
        choose_before_start(store, "tiny/Tiny");
    });
    app.past_overlays();
    assert!(app.classic_showing());
    let settings = &app.handles.settings_window;
    settings.invoke_plugin_toggled("tiny".into(), false);
    settings.invoke_plugins_apply_clicked();
    app.tick(20);
    // Fixed while its plugin is off: it stays away.
    std::fs::write(&file, TINY).unwrap();
    app.tick(1100);
    assert!(app.classic_showing(), "a skin whose plugin is off came up");
}

#[test]
fn a_skin_whose_plugin_stops_gives_the_classic_window_back() {
    let app = App::prepared(|dir, store| {
        skin_plugin(dir, TINY);
        choose_before_start(store, "tiny/Tiny");
    });
    app.past_overlays();
    assert!(app.skin().is_some());
    let settings = &app.handles.settings_window;
    settings.invoke_plugin_toggled("tiny".into(), false);
    settings.invoke_plugins_apply_clicked();
    app.tick(20);
    assert!(app.classic_showing());
    assert!(settings.get_skin_error().contains("isn't running"), "{}", settings.get_skin_error());
    assert_eq!(settings.get_skin_choices().row_count(), 1);
    // Back on: the skin, still chosen, comes back.
    settings.invoke_plugin_toggled("tiny".into(), true);
    settings.invoke_plugins_apply_clicked();
    app.tick(20);
    assert!(app.skin().is_some());
    assert_eq!(settings.get_skin_error().as_str(), "");
}

#[test]
fn another_plugins_skin_coming_leaves_the_one_showing_be() {
    let app = App::prepared(|dir, store| {
        skin_plugin(dir, TINY);
        named_skin_plugin(dir, "other", "Other", TINY);
        choose_before_start(store, "tiny/Tiny");
    });
    app.past_overlays();
    let settings = &app.handles.settings_window;
    settings.invoke_plugin_toggled("other".into(), false);
    settings.invoke_plugins_apply_clicked();
    app.tick(20);
    let shown = app.skin().expect("the skin showing");
    assert_eq!(settings.get_skin_choices().row_count(), 2);
    settings.invoke_plugin_toggled("other".into(), true);
    settings.invoke_plugins_apply_clicked();
    app.tick(20);
    assert_eq!(settings.get_skin_choices().row_count(), 3);
    // The same window, not one made again.
    assert!(std::ptr::eq(shown.window(), app.skin().unwrap().window()));
    // Still the one ticked: Tiny, after Other.
    let index = settings.get_skin_index() as usize;
    assert_eq!(settings.get_skin_choices().row_data(index).unwrap().as_str(), "Tiny");
}

#[test]
fn the_classic_window_never_shows_beside_a_skin() {
    let app = App::prepared(|dir, store| {
        skin_plugin(dir, TINY);
        choose_before_start(store, "tiny/Tiny");
    });
    app.past_overlays();
    // The skin takes the classic window's place as it is: maximized too.
    app.handles.skins.back_to_classic();
    app.window.window().set_maximized(true);
    app.handles.skins.choose("tiny/Tiny");
    app.tick(20);
    let skin = app.skin().unwrap();
    assert!(skin.window().is_maximized());
    assert!(!app.window.window().is_visible());
    drop(skin);
    // Editing the layout is the classic window's: it comes back for it,
    // in the skin's place, and the skin goes.
    app.handles.settings_window.invoke_edit_layout_clicked();
    app.tick(20);
    assert!(app.classic_showing());
    assert!(app.window.get_layout_editing());
    assert!(app.window.window().is_maximized());
    assert_eq!(app.saved().skin, "");
}

#[test]
fn a_skin_gets_the_playlist_and_its_menu_opens_the_classic_windows_own() {
    let app = App::prepared(|dir, store| {
        skin_plugin(dir, TINY);
        choose_before_start(store, "tiny/Tiny");
    });
    app.past_overlays();
    app.songs(&["a.wav", "b.wav"]);
    app.tick(300);
    let skin = app.skin().expect("the skin showing");
    let Value::Model(rows) = player(&skin, "playlist") else { panic!("not a list") };
    assert!(rows.row_count() >= 2, "the songs, headers and all");
    let Value::Model(playlists) = player(&skin, "playlists") else { panic!("not a list") };
    assert!(playlists.row_count() >= 1);
    // Menu items that open a window (the file dialogs and Exit aside).
    for item in ["playlists", "preferences", "equalizer", "statistics", "plugins", "docs", "about"] {
        skin.invoke("menu", &[Value::String(item.into())]).unwrap();
        app.tick(20);
    }
    assert!(app.handles.settings_window.window().is_visible());
    assert!(app.handles.docs_window.window().is_visible());
    // Nonsense: nothing, and the skin still showing.
    skin.invoke("menu", &[Value::String("no-such-item".into())]).unwrap();
    skin.invoke("menu", &[Value::Number(3.0)]).unwrap();
    skin.invoke("plugin-menu-chosen", &[Value::Number(99.0)]).unwrap();
    app.tick(20);
    assert!(app.skin().is_some());
    // A skin past the list's end: none, so the classic window.
    skin.invoke("skin-chosen", &[Value::Number(42.0)]).unwrap();
    drop(skin);
    app.tick(20);
    assert!(app.classic_showing());
}
