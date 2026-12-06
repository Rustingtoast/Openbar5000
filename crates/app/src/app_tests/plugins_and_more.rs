//! Plugins in the running app, the media library, the integrations and
//! the remote control.

use super::*;
use serde_json::json;
use slint::Model;

/// Writes a script plugin `id` into the plugins folder under `dir`.
fn plugin(dir: &Path, id: &str, permissions: &str, script: &str) {
    let folder = dir.join("plugins").join(id);
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(
        folder.join("plugin.toml"),
        format!("id = \"{id}\"\nname = \"{id}\"\nversion = \"1.0.0\"\napi = 1\npermissions = [{permissions}]\nscript = \"main.lua\"\n"),
    )
    .unwrap();
    std::fs::write(folder.join("main.lua"), script).unwrap();
}

#[test]
fn a_plugin_hears_the_songs_and_drives_the_player() {
    let app = App::prepared(|dir, _| {
        plugin(
            dir,
            "helper",
            r#""tracks", "playback", "menu""#,
            r#"
            openbar.on("track", function(track) openbar.notify("Now: " .. track.title) end)
            openbar.menu.add("Pause it", function() openbar.playback.pause() end)
            openbar.menu.add("Skip ahead", function() openbar.playback.seek(20) end)
            "#,
        );
    });
    app.past_overlays();
    assert_eq!(app.window.get_plugin_menu().iter().map(|t| t.to_string()).collect::<Vec<_>>(), ["Pause it", "Skip ahead"]);
    let rows = app.handles.settings_window.get_plugins();
    assert_eq!(rows.row_count(), 1);
    assert!(!rows.row_data(0).unwrap().failed);

    app.songs(&["a.wav"]);
    app.window.invoke_row_clicked(0);
    app.wait_for("the plugin's message", |app| app.window.get_toast() == "Now: a");
    // Its menu items act as the buttons would.
    app.window.invoke_plugin_menu_chosen(1);
    app.wait_for("the seek", |app| app.window.get_position_seconds() > 19.0);
    app.window.invoke_plugin_menu_chosen(0);
    app.wait_playing(false);
    // The message goes after a few seconds.
    app.tick(4500);
    assert_eq!(app.window.get_toast().as_str(), "");

    // Unticked in Preferences: held until applied, and Reset forgets it.
    let settings = &app.handles.settings_window;
    let row = || settings.get_plugins().row_data(0).unwrap();
    settings.invoke_plugin_toggled("helper".into(), false);
    app.tick(20);
    assert_eq!(settings.get_plugin_changes(), 1);
    assert!(!row().enabled && row().changed);
    assert_eq!(row().state.as_str(), "Off after Apply");
    assert_eq!(app.window.get_plugin_menu().row_count(), 2, "still running");
    settings.invoke_plugins_reset_clicked();
    assert_eq!(settings.get_plugin_changes(), 0);
    assert!(row().enabled && !row().changed);
    // Ticked back to how it is: no change to apply.
    settings.invoke_plugin_toggled("helper".into(), false);
    settings.invoke_plugin_toggled("helper".into(), true);
    assert_eq!(settings.get_plugin_changes(), 0);
    // Applied: its menu goes at once, and it stays off.
    settings.invoke_plugin_toggled("helper".into(), false);
    settings.invoke_plugins_apply_clicked();
    app.tick(20);
    assert_eq!(settings.get_plugin_changes(), 0);
    assert_eq!(app.window.get_plugin_menu().row_count(), 0);
    assert!(!row().enabled && !row().changed);
    assert_eq!(row().state.as_str(), "Off");
}

#[test]
fn a_broken_or_endless_plugin_never_takes_the_app_down() {
    let app = App::prepared(|dir, _| {
        plugin(dir, "broken", "", "this is not lua (");
        plugin(dir, "endless", "", r#"openbar.on("track", function() while true do end end)"#);
        plugin(dir, "fine", r#""menu""#, r#"openbar.menu.add("Still here", function() end)"#);
    });
    app.past_overlays();
    let rows: Vec<_> = app.handles.settings_window.get_plugins().iter().collect();
    let row = |id: &str| rows.iter().find(|r| r.id == id).unwrap().clone();
    assert!(row("broken").failed);
    assert!(!row("fine").failed);
    app.songs(&["a.wav"]);
    app.window.invoke_settings_clicked();
    app.window.invoke_row_clicked(0);
    app.wait_playing(true);
    // The endless one is stopped, and Preferences says so; the app plays on.
    app.wait_for("the endless plugin stopped", |app| {
        app.handles.settings_window.get_plugins().iter().any(|r| r.id == "endless" && r.failed)
    });
    app.tick(500);
    assert!(app.window.get_is_playing());
    assert_eq!(app.window.get_plugin_menu().iter().map(|t| t.to_string()).collect::<Vec<_>>(), ["Still here"]);
    // Reloaded, all start again.
    app.handles.settings_window.invoke_plugins_reload_clicked();
    app.tick(20);
    assert_eq!(app.handles.settings_window.get_plugins().row_count(), 3);
}

#[test]
fn a_plugin_theme_shows_among_the_themes() {
    let app = App::prepared(|dir, _| {
        let folder = dir.join("plugins/glow");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("plugin.toml"), "id = \"glow\"\nname = \"Glow\"\napi = 1\nthemes = [\"glow.css\"]\n").unwrap();
        std::fs::write(
            folder.join("glow.css"),
            ":root { --theme-name: \"Glow\"; --bg-base: #101010; --bg-raised: #181818; --bg-sunken: #080808; --text-primary: #ffffff; --text-muted: #999999; --accent: #ff00aa; --accent-text: #000000; --waveform-unplayed: #444444; --spectrum-bar: #ff00aa; }",
        )
        .unwrap();
    });
    app.past_overlays();
    let themes = app.handles.settings_window.get_themes();
    let glow = themes.iter().find(|t| t.label.contains("Glow")).unwrap_or_else(|| panic!("{:?}", themes.iter().map(|t| t.label.to_string()).collect::<Vec<_>>()));
    app.handles.settings_window.invoke_theme_row_clicked(glow.id.clone());
    app.tick(20);
    assert_eq!(app.saved().theme_id, glow.id.as_str());
}

#[test]
fn the_library_plays_into_its_own_playlist() {
    let app = App::prepared(|dir, store| {
        let music = dir.join("library");
        silence(&music.join("Artist/Album/one.wav"), 30);
        silence(&music.join("Artist/Album/two.wav"), 30);
        let mut settings = crate::settings::Settings::load(store);
        settings.library_folders = vec![music];
        settings.save(store);
    });
    app.past_overlays();
    app.songs(&["mine.wav"]);
    assert!(app.window.get_library_has_folders());
    app.wait_for("the library scanned", |app| app.window.get_library_rows().iter().any(|r| !r.is_group) || app.window.get_library_rows().row_count() > 0);
    // Played from the LIB tab: into a temporary Library playlist (issue
    // #37), the user's own left as it was.
    let rows = app.window.get_library_rows();
    let first = (0..rows.row_count()).next().unwrap();
    app.window.invoke_library_row_activated(first as i32);
    app.wait_playing(true);
    app.wait_for("the library's songs", |app| app.playlist_len() == 2);
    // A music folder added meanwhile goes to the user's playlist, searched
    // off the UI thread.
    let more = app.music_folder(&["extra/new.wav"]).join("extra");
    app.handles.playlists.add_folder_to_active(more);
    app.tick(20);
    assert_eq!(app.playlist_len(), 2, "the library's songs still showing");
    app.wait_for("the folder searched", |app| app.store.playlist_paths(app.saved().active_playlist, true).len() == 2);
    app.window.invoke_playlist_chosen(0);
    app.wait_for("the user's playlist back", |app| app.titles() == ["mine", "new"]);
}

#[test]
fn a_music_folder_added_comes_into_the_playlist_once() {
    let app = App::new();
    app.past_overlays();
    let folder = app.music_folder(&["x.wav", "y/z.wav"]);
    app.handles.playlists.add_folder_to_active(folder.clone());
    app.wait_for("the folder's songs", |app| app.playlist_len() == 2);
    app.handles.playlists.add_folder_to_active(folder);
    app.tick(300);
    assert_eq!(app.playlist_len(), 2, "nothing twice");
}

#[test]
fn the_now_playing_file_follows_the_song() {
    let app = App::prepared(|dir, store| {
        let mut settings = crate::settings::Settings::load(store);
        settings.now_playing_file_enabled = true;
        settings.now_playing_file_path = dir.join("nowplaying.json").to_string_lossy().into_owned();
        settings.save(store);
    });
    app.past_overlays();
    app.songs(&["a.wav"]);
    app.window.invoke_row_clicked(0);
    let file = app.dir.join("nowplaying.json");
    app.wait_for("the file", |_| std::fs::read_to_string(&file).is_ok_and(|text| text.contains("\"a\"")));
    // UTF-8 with a byte order mark, as OBS wants it.
    let text = std::fs::read_to_string(&file).unwrap();
    let json: serde_json::Value = serde_json::from_str(text.trim_start_matches('\u{feff}')).unwrap();
    assert_eq!(json["nowplaying"]["title"], "a");
    assert_eq!(json["nowplaying"]["playing"], 1);
}

#[test]
fn listening_shows_up_in_the_statistics() {
    let app = App::on_disk();
    app.past_overlays();
    // A short song, heard through: counted once half of it was heard.
    silence(&app.dir.join("music/a.wav"), 4);
    app.open(&[&app.dir.join("music/a.wav")]);
    app.window.invoke_row_clicked(0);
    app.wait_playing(true);
    app.wait_for("the song heard", |app| !app.window.get_is_playing());
    let app = app.restart();
    app.window.invoke_statistics_clicked();
    assert!(app.handles.stats_window.window().is_visible());
    let plays = app.store.plays_between(0, i64::MAX);
    assert_eq!(plays.len(), 1, "one play logged");
    assert_eq!(plays[0].title, "a");
    assert!(app.store.listening_since().is_some());
}

#[test]
fn the_remote_control_does_what_it_says() {
    let app = App::new();
    app.past_overlays();
    let call = |request: serde_json::Value| crate::control::handle(&app.handles, &request);
    let status = call(json!({"cmd": "status"})).unwrap();
    assert_eq!(status["playing"], false);
    assert!(call(json!({"cmd": "commands"})).unwrap().as_array().unwrap().len() > 20);
    let folder = app.music_folder(&["a.wav", "b.wav"]);
    app.open(&[&folder.join("a.wav"), &folder.join("b.wav")]);
    assert_eq!(call(json!({"cmd": "playlist"})).unwrap().as_array().unwrap().len(), 2);
    call(json!({"cmd": "play_index", "index": 1})).unwrap();
    app.wait_playing(true);
    call(json!({"cmd": "volume", "value": 0.5})).unwrap();
    assert_eq!(app.window.get_volume(), 0.5);
    call(json!({"cmd": "pause"})).unwrap();
    app.wait_playing(false);
    call(json!({"cmd": "show", "what": "settings", "tab": 2})).unwrap();
    assert_eq!(app.handles.settings_window.get_current_tab(), 2);
    call(json!({"cmd": "close", "window": "settings"})).unwrap();
    assert!(!app.handles.settings_window.window().is_visible());
    call(json!({"cmd": "themes"})).unwrap();
    call(json!({"cmd": "click", "x": 10, "y": 10})).unwrap();
    call(json!({"cmd": "hover", "x": 10, "y": 10})).unwrap();
    call(json!({"cmd": "scroll", "x": 10, "y": 10, "dy": -50})).unwrap();
    call(json!({"cmd": "key", "text": "x"})).unwrap();
    call(json!({"cmd": "resize", "width": 900, "height": 600})).unwrap();
    call(json!({"cmd": "plugins"})).unwrap();
    // Every bad request is an error, never a crash.
    for bad in [
        json!({}),
        json!({"cmd": "nope"}),
        json!({"cmd": "seek"}),
        json!({"cmd": "seek", "seconds": "far"}),
        json!({"cmd": "play_index", "index": -1}),
        json!({"cmd": "play_index", "index": 99}),
        json!({"cmd": "show", "what": "settings", "tab": 99}),
        json!({"cmd": "show", "what": "year-review", "year": 2147483647}),
        json!({"cmd": "show", "what": "nothing"}),
        json!({"cmd": "close", "window": "nowhere"}),
        json!({"cmd": "resize", "width": 0, "height": 0}),
        json!({"cmd": "screenshot", "path": "/tmp/x.txt"}),
        json!({"cmd": "theme", "id": "no-such-theme"}),
        json!({"cmd": "plugin_menu", "index": 3}),
        json!({"cmd": "key", "text": "x".repeat(1001)}),
        json!({"cmd": "open", "paths": ["/no/such/song.wav"]}),
    ] {
        assert!(call(bad.clone()).is_err(), "{bad}");
    }
    // Seeking far past the end stays in the song.
    call(json!({"cmd": "seek", "seconds": 1e300})).unwrap();
}

