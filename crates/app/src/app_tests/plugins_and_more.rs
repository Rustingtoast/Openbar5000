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
fn a_plugin_changes_the_playlist_and_the_queue() {
    let app = App::prepared(|dir, _| {
        plugin(
            dir,
            "dj",
            r#""tracks", "playlist", "menu""#,
            r#"
            openbar.menu.add("Queue the last", function() openbar.playlist.enqueue(#openbar.playlist()) end)
            openbar.menu.add("Play the second", function() openbar.playlist.play(2) end)
            openbar.menu.add("Drop the first", function() openbar.playlist.remove(1) end)
            openbar.menu.add("Clear the queue", function() openbar.playlist.clear_queue() end)
            openbar.menu.add("Drop one, play one", function() openbar.playlist.remove(1); openbar.playlist.play(2) end)
            "#,
        );
    });
    app.past_overlays();
    app.songs(&["a.wav", "b.wav", "c.wav"]);
    let queued = |app: &App| app.handles.queue.state().queued;
    app.window.invoke_plugin_menu_chosen(0);
    app.wait_for("c queued", |app| queued(app) == [2]);
    app.window.invoke_plugin_menu_chosen(1);
    app.wait_for("b playing", |app| app.window.get_queue_current().title == "b");
    // Just that song, even with others selected.
    app.window.invoke_row_selected(0, false, false);
    app.window.invoke_row_selected(2, true, false);
    app.window.invoke_plugin_menu_chosen(2);
    app.wait_for("a gone, the rest kept", |app| app.titles() == ["b", "c"]);
    app.window.invoke_plugin_menu_chosen(3);
    app.wait_for("the queue empty", |app| queued(app).is_empty());
    // Asked of the playlist as the script saw it: b out, then its second
    // song, c -- though by then c is first.
    app.window.invoke_plugin_menu_chosen(4);
    app.wait_for("b gone, c playing", |app| app.titles() == ["c"] && app.window.get_queue_current().title == "c");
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
fn library_folders_are_added_browsed_and_removed() {
    let app = App::new();
    app.past_overlays();
    let music = app.dir.join("library");
    silence(&music.join("Artist/Album/one.wav"), 30);
    silence(&music.join("Artist/Album/two.wav"), 30);
    silence(&music.join("Other/Single/three.wav"), 30);
    let library = &app.handles.media_library;
    let rows = |app: &App| app.window.get_library_rows().iter().collect::<Vec<_>>();
    assert!(!app.window.get_library_has_folders());

    // Added (as the dialog's choice would be): kept, scanned, and its songs
    // into the playlist so there's something to play.
    library.add_folder_path(music.clone());
    assert_eq!(app.saved().library_folders, std::slice::from_ref(&music));
    assert!(app.window.get_library_has_folders());
    app.wait_for("the library scanned", |app| app.window.get_library_rows().row_count() > 0);
    app.wait_for("its songs in the playlist", |app| app.playlist_len() == 3);
    // Added again: once.
    library.add_folder_path(music.clone());
    assert_eq!(app.saved().library_folders.len(), 1);

    // Browsed: every grouping, opened and closed, searched.
    for grouping in 0..app.window.get_library_groupings().row_count() as i32 {
        app.window.invoke_library_grouping_changed(grouping);
        assert!(!rows(&app).is_empty(), "grouping {grouping}");
    }
    app.window.invoke_library_grouping_changed(99);
    app.window.invoke_library_grouping_changed(0);
    let groups = rows(&app).iter().filter(|r| r.is_group).count();
    // Groups in groups: opened until none is left closed.
    for _ in 0..20 {
        let Some(closed) = rows(&app).iter().position(|r| r.is_group && !r.expanded) else { break };
        app.window.invoke_library_row_toggled(closed as i32);
    }
    assert_eq!(rows(&app).iter().filter(|r| !r.is_group).count(), 3, "every song shown");
    app.window.invoke_library_row_clicked(0);
    app.window.invoke_library_row_clicked(-1);
    app.window.invoke_library_row_clicked(999);
    app.window.invoke_library_collapse_all_clicked();
    assert_eq!(rows(&app).iter().filter(|r| r.is_group).count(), groups);
    assert!(rows(&app).iter().all(|r| r.is_group));
    app.window.invoke_library_search_edited("three".into());
    app.wait_for("the search", |app| app.window.get_library_rows().iter().any(|r| r.text.contains("three")));
    assert!(rows(&app).iter().all(|r| r.is_group || r.text.contains("three")), "{:?}", rows(&app).iter().map(|r| r.text.to_string()).collect::<Vec<_>>());
    app.window.invoke_library_search_edited("".into());

    // A song from it added to the playlist: just that one; a group: all of
    // it. Rows that aren't there: nothing.
    let before = app.playlist_len();
    let track = loop {
        if let Some(track) = rows(&app).iter().position(|r| !r.is_group) {
            break track;
        }
        app.window.invoke_library_row_toggled(rows(&app).iter().position(|r| r.is_group && !r.expanded).unwrap() as i32);
    };
    app.window.invoke_library_row_add_clicked(track as i32);
    app.wait_for("the song added", |app| app.playlist_len() == before + 1);
    app.window.invoke_library_row_add_clicked(0);
    app.wait_for("the group added", |app| app.playlist_len() > before + 1);
    app.window.invoke_library_row_add_clicked(999);
    app.window.invoke_library_row_activated(999);

    // Rescanned, from either window; its folders shown in Preferences.
    app.window.invoke_library_rescan_clicked();
    app.handles.settings_window.invoke_library_rescan_clicked();
    app.window.invoke_library_folders_clicked();
    assert!(app.handles.settings_window.window().is_visible());
    assert_eq!(app.handles.settings_window.get_library_folders().row_count(), 1);
    app.tick(300);

    // Removed: gone from the library (not a folder that isn't one).
    app.handles.settings_window.invoke_library_remove_folder_clicked(5);
    app.handles.settings_window.invoke_library_remove_folder_clicked(-1);
    assert_eq!(app.saved().library_folders.len(), 1);
    app.handles.settings_window.invoke_library_remove_folder_clicked(0);
    assert!(app.saved().library_folders.is_empty());
    assert!(!app.window.get_library_has_folders());
    app.wait_for("the library emptied", |app| app.window.get_library_rows().row_count() == 0);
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


#[test]
fn a_plugins_panel_and_layout_come_into_the_window() {
    let app = App::prepared(|dir, _| {
        plugin(
            dir,
            "counter",
            r#""panels""#,
            r#"
            local n = 0
            local p = openbar.panel.add("count", "Count", { tab = "CNT" })
            local function show()
              p.set({ { type = "text", text = "Pressed " .. n }, { type = "button", text = "Press", on_click = function() n = n + 1; show() end } })
            end
            show()
            "#,
        );
        let layout = r#"{"root": {"split": {"axis": "vertical", "children": [
            {"size": {"weight": 1.0}, "node": {"panel": "plugin:counter/count"}},
            {"size": {"fixed": 26.0}, "node": {"panel": "seek-bar"}}]}}, "version": 2}"#;
        let folder = dir.join("plugins").join("counter");
        std::fs::write(folder.join("count.json"), layout).unwrap();
        let manifest = std::fs::read_to_string(folder.join("plugin.toml")).unwrap();
        std::fs::write(folder.join("plugin.toml"), manifest + "[[layouts]]\nname = \"Counting\"\nfile = \"count.json\"\n").unwrap();
    });
    app.past_overlays();
    let presets: Vec<String> = app.window.get_layout_presets().iter().map(|t| t.to_string()).collect();
    assert_eq!(presets, ["Standard", "Compact", "Big Cover", "Counting (counter)"]);
    // Offered among the panels too.
    assert!(app.window.get_panel_choices().iter().any(|c| c.id == "plugin:counter/count" && c.label == "Count"));

    // A layout offered isn't kept as the user's own.
    app.window.invoke_layout_preset_chosen(1);
    assert!(!app.window.get_has_own_layout(), "a layout offered isn't kept");
    // Their own is: made by changing a layout offered, then kept while
    // they try others, changed or not.
    app.window.invoke_panel_split_clicked(0, true);
    app.window.invoke_layout_preset_chosen(2);
    assert!(app.window.get_has_own_layout());
    let theirs = app.saved().own_layout.unwrap();
    app.window.invoke_panel_split_clicked(0, false);
    app.window.invoke_layout_preset_chosen(3);
    assert_eq!(app.saved().own_layout.unwrap(), theirs, "a changed layout offered isn't kept either");
    let slot = || app.window.get_panel_slots().iter().find(|s| s.kind.starts_with("plugin:")).unwrap();
    assert_eq!(slot().plugin_index, 0);
    let text = || app.window.get_plugin_panels().row_data(0).unwrap().parts.row_data(0).unwrap().text.to_string();
    assert_eq!(text(), "Pressed 0");
    let parts = app.window.get_plugin_panels().row_data(0).unwrap().parts;
    app.window.invoke_plugin_panel_clicked(0, 0);
    assert_eq!(text(), "Pressed 1");
    // Changed in place: the same parts, so their buttons aren't made anew
    // (a click landing as a panel updates would be lost).
    assert!(app.window.get_plugin_panels().row_data(0).unwrap().parts == parts, "the panel's parts were replaced");
    // Out of range: nothing.
    app.window.invoke_plugin_panel_clicked(5, 0);
    app.window.invoke_plugin_panel_clicked(0, -1);

    // Its plugin off: the panel stays, saying so; the layout's gone from
    // the menu.
    app.handles.plugins.set_enabled("counter", false);
    assert_eq!(slot().plugin_index, -1);
    assert_eq!(slot().label.as_str(), "Count");
    assert_eq!(app.window.get_layout_presets().row_count(), 3);

    // My Layout: back, and kept across a restart.
    let app = app.restart();
    assert!(app.window.get_has_own_layout());
    app.window.invoke_own_layout_chosen();
    assert!(app.window.get_panel_slots().iter().all(|s| !s.kind.starts_with("plugin:")));
    assert_eq!(app.saved().layout, theirs);
}

#[test]
fn layout_files_open_and_say_whats_wrong() {
    let dir = std::env::temp_dir().join(format!("openbar5000-layout-files-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let good = dir.join("good.json");
    std::fs::write(&good, crate::layout::Layout::built_in()[2].1.to_pretty_json()).unwrap();
    assert_eq!(crate::wiring::open_layout_file(&good).unwrap(), crate::layout::Layout::built_in()[2].1);
    let bad = dir.join("bad.json");
    std::fs::write(&bad, "[1, 2]").unwrap();
    assert!(crate::wiring::open_layout_file(&bad).unwrap_err().contains("isn't a layout"));
    assert!(crate::wiring::open_layout_file(&dir.join("none.json")).unwrap_err().contains("Couldn't read"));
    std::fs::remove_dir_all(&dir).unwrap();
}

/// A panel plugin, its counter panel the whole window (but the seek bar).
fn counter_plugin(dir: &Path, id: &str, press: &str) {
    plugin(
        dir,
        id,
        r#""panels""#,
        &format!(
            r#"
            local n = 0
            local p = openbar.panel.add("count", "Count")
            local function show()
              p.set({{ {{ type = "text", text = "Pressed " .. n }}, {{ type = "button", text = "Press", on_click = function() {press} n = n + 1; show() end }} }})
            end
            show()
            "#
        ),
    );
}

fn place_panel(store: &Store, id: &str) {
    let mut settings = crate::settings::Settings::load(store);
    settings.layout = crate::layout::Layout::from_json(&format!(
        r#"{{"root": {{"split": {{"axis": "vertical", "children": [
            {{"size": {{"weight": 1.0}}, "node": {{"panel": "plugin:{id}/count"}}}},
            {{"size": {{"fixed": 26.0}}, "node": {{"panel": "seek-bar"}}}}]}}}}, "version": 2}}"#
    ))
    .unwrap();
    settings.save(store);
}

fn pressed(app: &App) -> String {
    app.window.get_plugin_panels().row_data(0).unwrap().parts.row_data(0).unwrap().text.to_string()
}

#[test]
fn a_panel_keeps_working_when_the_plugins_before_it_go() {
    let app = App::prepared(|dir, store| {
        plugin(dir, "a-first", "", "");
        counter_plugin(dir, "b-counter", "");
        place_panel(store, "b-counter");
    });
    app.past_overlays();
    app.window.invoke_plugin_panel_clicked(0, 0);
    assert_eq!(pressed(&app), "Pressed 1");
    // The plugin before it gone, it's the first plugin now: its button
    // still reaches it (started afresh by the reload).
    app.handles.plugins.set_enabled("a-first", false);
    assert_eq!(pressed(&app), "Pressed 0");
    app.window.invoke_plugin_panel_clicked(0, 0);
    assert_eq!(pressed(&app), "Pressed 1");
}

#[test]
fn a_panel_whose_script_stops_says_so() {
    let app = App::prepared(|dir, store| {
        counter_plugin(dir, "faulty", "error('broken')");
        place_panel(store, "faulty");
    });
    app.past_overlays();
    let slot = || app.window.get_panel_slots().iter().find(|s| s.kind.starts_with("plugin:")).unwrap();
    assert_eq!(slot().plugin_index, 0);
    for _ in 0..crate::mods::script::MAX_ERRORS {
        app.window.invoke_plugin_panel_clicked(0, 0);
    }
    app.tick(20);
    assert_eq!(slot().plugin_index, -1, "switched off for its errors: the panel says it isn't running");
    assert_eq!(app.window.get_plugin_panels().row_count(), 0);
}
