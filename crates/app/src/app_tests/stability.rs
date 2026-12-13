//! The app holding up whatever happens: garbage in its database, a remote
//! control client sending nonsense, buttons pressed faster than anyone
//! would. Nothing here may panic, and the app has to work afterwards.

use super::*;
use serde_json::{json, Value};

/// Every key `Settings::load` reads, and the others the app keeps in the
/// settings table.
const SETTING_KEYS: &[&str] = &[
    "active_playlist", "artist_wikipedia", "crossfade", "crossfade_seconds", "shuffle_albums", "rename_pattern", "global_hotkeys", "crossfade_within_albums", "artist_wikipedia_language", "discord_client_id",
    "lastfm_api_key", "lastfm_api_secret", "lastfm_session", "lastfm_user",
    "discord_presence_enabled", "dynamic_performance", "eq_enabled", "eq_gains", "eq_vfd_color",
    "eq_vintage_look", "focus_tab", "holiday_logos", "holiday_special_mode", "last_seen_version", "layout",
    "layout_chosen", "layout_own", "library_folders", "loudness", "library_grouping", "logo_icon", "logo_pinned",
    "now_playing_file_enabled", "now_playing_file_path", "output_device", "output_device_name",
    "performance_preset", "playback_mode", "playlist_grouping", "playlist_smart_grouping", "playlist_sort",
    "playlist_view", "review_announced", "show_spectrum", "show_visualizations", "show_waveform", "skin",
    "spectrum_a4_hz", "spectrum_channels", "spectrum_fft_size", "spectrum_first_note", "spectrum_gravity",
    "spectrum_interval_ms", "spectrum_last_note", "spectrum_max_db", "spectrum_min_db",
    "spectrum_peak_hold_ms", "spectrum_peaks_enabled", "theme_id", "vinyl_fps", "vinyl_vintage",
    "visualization_fps", "volume", "welcome_seen", "plugins_disabled", "plugins_native_allowed",
    "plugins_order", "window_placement",
];

/// Values no release ever saved: empty, the wrong type, zero, negative, not
/// a number, past any type's range, half a JSON document, the wrong JSON,
/// bytes that aren't text.
const GARBAGE: &[&str] = &[
    "", "garbage", "0", "-1", "NaN", "-inf", "99999999999999999999", "0.0000001", "[1,2", "{}",
    "\u{0}\u{7f}\u{fffd}",
];

/// Starts on a database with `value` in every setting, then plays, seeks
/// and opens every window: as a user would on a damaged installation.
fn survives_settings(value: &str) {
    let app = App::prepared(|_, store| {
        let pairs: Vec<(&str, String)> = SETTING_KEYS.iter().map(|key| (*key, value.to_string())).collect();
        store.set_settings(&pairs);
    });
    // Shown if it fails: how long each part took, and with what saved.
    let started = Instant::now();
    eprintln!("{value:?}: started");
    app.past_overlays();
    app.songs(&["a.wav", "b.wav"]);
    eprintln!("{value:?}: songs added after {:?}", started.elapsed());
    app.window.invoke_row_clicked(0);
    app.wait_playing(true);
    eprintln!("{value:?}: playing after {:?}", started.elapsed());
    app.window.invoke_seek_requested(12.0);
    app.window.invoke_next_clicked();
    app.tick(300);
    for show in ["settings", "statistics", "docs", "about", "plugins", "welcome", "whats-new"] {
        crate::control::handle(&app.handles, &json!({"cmd": "show", "what": show}))
            .unwrap_or_else(|e| panic!("show {show} with {value:?} saved: {e}"));
        app.tick(100);
    }
    // Every Preferences tab drawn, with what was loaded.
    for tab in 0..crate::settings::PrefsTab::ALL.len() {
        app.handles.settings_window.set_current_tab(tab as i32);
        app.tick(50);
    }
    // Saving over the garbage works, and loads back.
    app.window.invoke_volume_changed(0.5);
    // Saved once it's settled (half a second).
    app.tick(600);
    let saved = app.saved();
    assert!(saved.volume.is_finite() && (0.0..=1.0).contains(&saved.volume), "{value:?}: volume {}", saved.volume);
}

/// One after the other: each start opens the sound output, and a dozen
/// opened at once by tests side by side can keep the engine waiting on it.
#[test]
fn garbage_in_every_setting_is_survived() {
    for value in GARBAGE {
        survives_settings(value);
    }
}

/// The commands' arguments, every one given what it doesn't take.
fn bad_requests() -> Vec<Value> {
    let commands = [
        "status", "playlist", "play", "pause", "toggle", "stop", "next", "previous", "seek", "volume", "open",
        "play_index", "show", "close", "screenshot", "click", "hover", "scroll", "key", "resize", "themes",
        "theme", "plugins", "plugins_reload", "plugin_enable", "plugin_move", "plugin_menu", "drag", "release",
        "queue", "queue_action", "view", "skin", "layout", "commands", "nonsense", "",
    ];
    let bad_values = [
        json!(null), json!(-1), json!(-1e300), json!(1e300), json!(f64::MAX), json!("x"), json!(""),
        json!([1, 2]), json!({"x": "y"}), json!(true), json!(i64::MIN), json!(u64::MAX),
    ];
    let keys = [
        "seconds", "value", "paths", "files", "index", "what", "tab", "year", "window", "x", "y", "dx", "dy",
        "text", "width", "height", "id", "on", "by", "from", "to", "steps", "release", "action", "position",
        "focus", "queue", "choose", "path", "region", "zoom",
    ];
    let mut requests = vec![json!({}), json!({"cmd": null}), json!({"cmd": 5}), json!([]), json!("status")];
    for cmd in commands {
        requests.push(json!({"cmd": cmd}));
        for value in &bad_values {
            let mut request = json!({"cmd": cmd});
            for key in keys {
                request[key] = value.clone();
            }
            requests.push(request);
        }
    }
    requests
}

#[test]
fn a_control_client_sending_nonsense_gets_errors_not_a_crash() {
    let app = App::new();
    app.past_overlays();
    app.songs(&["a.wav", "b.wav"]);
    for request in bad_requests() {
        // A screenshot of nothing in particular is fine, but not saved
        // where it would litter: only ever a PNG, and here none is asked.
        let _ = crate::control::handle(&app.handles, &request);
        app.tick(16);
    }
    // Still answering, and still playing songs.
    let status = crate::control::handle(&app.handles, &json!({"cmd": "status"})).unwrap();
    assert!(status["volume"].as_f64().is_some_and(|v| (0.0..=1.0).contains(&v)), "{status}");
    for request in [json!({"cmd": "close", "window": "settings"}), json!({"cmd": "close", "window": "overlay"})] {
        let _ = crate::control::handle(&app.handles, &request);
    }
    app.window.invoke_row_clicked(1);
    app.wait_playing(true);
}

#[test]
fn every_control_command_does_what_it_says() {
    let app = App::new();
    app.past_overlays();
    app.songs(&["a.wav", "b.wav", "c.wav"]);
    let call = |request: Value| crate::control::handle(&app.handles, &request);

    let commands = call(json!({"cmd": "commands"})).unwrap();
    assert_eq!(commands.as_array().unwrap().len(), crate::control::COMMANDS.len());
    assert_eq!(call(json!({"cmd": "playlist"})).unwrap().as_array().unwrap().len(), 3);

    call(json!({"cmd": "play_index", "index": 1})).unwrap();
    app.wait_playing(true);
    assert!(call(json!({"cmd": "play_index", "index": 3})).unwrap_err().contains("no row 3"));
    call(json!({"cmd": "seek", "seconds": 10})).unwrap();
    call(json!({"cmd": "seek", "seconds": 1e9})).unwrap();
    call(json!({"cmd": "pause"})).unwrap();
    app.wait_playing(false);
    call(json!({"cmd": "play"})).unwrap();
    app.wait_playing(true);
    call(json!({"cmd": "toggle"})).unwrap();
    app.wait_playing(false);
    call(json!({"cmd": "next"})).unwrap();
    call(json!({"cmd": "previous"})).unwrap();
    call(json!({"cmd": "stop"})).unwrap();
    app.wait_playing(false);

    call(json!({"cmd": "volume", "value": 3})).unwrap();
    app.tick(50);
    assert_eq!(call(json!({"cmd": "status"})).unwrap()["volume"], 1.0);
    call(json!({"cmd": "volume", "value": 0.25})).unwrap();
    app.tick(50);
    assert_eq!(call(json!({"cmd": "status"})).unwrap()["volume"], 0.25);

    // Windows: shown, used, closed.
    call(json!({"cmd": "show", "what": "settings", "tab": "plugins"})).unwrap();
    assert_eq!(call(json!({"cmd": "status"})).unwrap()["settings_open"], true);
    call(json!({"cmd": "show", "what": "settings", "tab": 0})).unwrap();
    assert!(call(json!({"cmd": "show", "what": "settings", "tab": 99})).unwrap_err().contains("no tab 99"));
    assert!(call(json!({"cmd": "show", "what": "settings", "tab": "Nope"})).unwrap_err().contains("no tab"));
    for what in ["statistics", "docs", "about"] {
        call(json!({"cmd": "show", "what": what})).unwrap();
        app.tick(50);
        call(json!({"cmd": "click", "window": what, "x": 10, "y": 10})).unwrap();
        call(json!({"cmd": "hover", "window": what, "x": 20, "y": 20})).unwrap();
        call(json!({"cmd": "scroll", "window": what, "x": 20, "y": 20, "dy": -100})).unwrap();
        call(json!({"cmd": "key", "window": what, "text": "a\u{1b}"})).unwrap();
        call(json!({"cmd": "close", "window": what})).unwrap();
    }
    call(json!({"cmd": "close", "window": "settings"})).unwrap();
    assert_eq!(call(json!({"cmd": "status"})).unwrap()["settings_open"], false);
    assert!(call(json!({"cmd": "close", "window": "skin"})).unwrap_err().contains("no skin"));
    assert!(call(json!({"cmd": "show", "what": "year-review", "year": 3})).unwrap_err().contains("no year"));
    call(json!({"cmd": "show", "what": "year-review", "year": 2026})).unwrap();
    call(json!({"cmd": "close", "window": "overlay"})).unwrap();
    assert!(call(json!({"cmd": "show", "what": "nothing"})).unwrap_err().contains("can't show"));
    assert!(call(json!({"cmd": "key", "text": "a".repeat(1001)})).unwrap_err().contains("1000"));

    // The main window: driven, resized.
    call(json!({"cmd": "drag", "from": {"x": 100, "y": 100}, "to": {"x": 200, "y": 120}, "steps": 3})).unwrap();
    call(json!({"cmd": "drag", "from": {"x": 100, "y": 100}, "to": {"x": 150, "y": 100}, "release": false})).unwrap();
    call(json!({"cmd": "release", "x": 150, "y": 100})).unwrap();
    assert!(call(json!({"cmd": "drag", "from": {"x": 1, "y": 1}})).unwrap_err().contains("needs to"));
    assert!(call(json!({"cmd": "resize", "width": 50, "height": 50})).unwrap_err().contains("200 to 8000"));
    call(json!({"cmd": "resize", "width": 900, "height": 600})).unwrap();
    app.tick(50);
    assert_eq!(call(json!({"cmd": "status"})).unwrap()["window"]["width"], 900.0);

    // A screenshot is a PNG, or nothing at all.
    let not_a_picture = app.dir.join("x.txt");
    assert!(call(json!({"cmd": "screenshot", "path": not_a_picture})).is_err());
    assert!(!not_a_picture.exists());
    assert!(call(json!({"cmd": "screenshot", "window": "about"})).unwrap_err().contains("isn't open"));
    let picture = app.dir.join("x.png");
    let region = json!({"x": 0, "y": 0, "width": 50, "height": 40});
    match call(json!({"cmd": "screenshot", "path": picture, "region": region, "zoom": 2})) {
        Ok(shot) => {
            assert!(picture.exists());
            assert_eq!((shot["width"].as_u64(), shot["zoom"].as_u64()), (Some(100), Some(2)), "{shot}");
        }
        // The test backend draws nothing to take.
        Err(e) => assert!(e.contains("couldn't take it"), "{e}"),
    }

    // Themes.
    let themes = call(json!({"cmd": "themes"})).unwrap();
    let other = themes.as_array().unwrap().iter().find(|t| t["chosen"] == false).unwrap()["id"].as_str().unwrap().to_string();
    call(json!({"cmd": "theme", "id": other})).unwrap();
    app.tick(50);
    assert_eq!(app.saved().theme_id, other);
    assert!(call(json!({"cmd": "theme", "id": "no such"})).unwrap_err().contains("no theme"));

    // Plugins.
    call(json!({"cmd": "plugins"})).unwrap();
    call(json!({"cmd": "plugins_reload"})).unwrap();
    call(json!({"cmd": "plugin_enable", "id": "nobody", "on": true})).unwrap();
    assert!(call(json!({"cmd": "plugin_enable", "id": "nobody"})).unwrap_err().contains("on"));
    call(json!({"cmd": "plugin_move", "id": "nobody", "by": 1e12})).unwrap();
    assert!(call(json!({"cmd": "plugin_menu", "index": 0})).unwrap_err().contains("no Plugins menu item"));

    // The queue.
    call(json!({"cmd": "queue_action", "action": "add", "index": 2})).unwrap();
    call(json!({"cmd": "queue_action", "action": "play_next", "index": 0})).unwrap();
    // The engine answers in its own time: waited for, not a fixed tick.
    app.wait_for("both songs queued", |_| {
        call(json!({"cmd": "queue"})).unwrap()["queued"].as_array().is_some_and(|q| q.len() == 2)
    });
    call(json!({"cmd": "queue_action", "action": "move", "from": 0, "to": 1})).unwrap();
    call(json!({"cmd": "queue_action", "action": "play_queued", "position": 0})).unwrap();
    call(json!({"cmd": "queue_action", "action": "play_upcoming", "position": 0})).unwrap();
    call(json!({"cmd": "queue_action", "action": "remove", "position": 0})).unwrap();
    call(json!({"cmd": "queue_action", "action": "clear"})).unwrap();
    assert!(call(json!({"cmd": "queue_action", "action": "shuffle"})).unwrap_err().contains("no queue action"));
    assert!(call(json!({"cmd": "queue_action", "action": "add", "index": -1})).unwrap_err().contains("out of range"));

    // The focus view, the skins, the layouts.
    let view = call(json!({"cmd": "view", "focus": true, "tab": "lyrics", "queue": true})).unwrap();
    assert_eq!(view, json!({"focus": true, "tab": "lyrics", "queue": true}));
    assert!(call(json!({"cmd": "view", "tab": "nope"})).unwrap_err().contains("no focus view tab"));
    call(json!({"cmd": "view", "focus": false, "queue": false})).unwrap();
    let skins = call(json!({"cmd": "skin"})).unwrap();
    assert_eq!(skins["showing"], Value::Null);
    assert!(call(json!({"cmd": "skin", "choose": "nope"})).unwrap_err().contains("no skin"));
    call(json!({"cmd": "skin", "choose": ""})).unwrap();
    let layout = call(json!({"cmd": "layout"})).unwrap();
    let preset = layout["presets"][1].as_str().unwrap().to_string();
    call(json!({"cmd": "layout", "choose": preset})).unwrap();
    assert!(call(json!({"cmd": "layout", "choose": "nope"})).unwrap_err().contains("no layout"));
    let _ = call(json!({"cmd": "layout", "choose": "mine"}));

    assert!(call(json!({"cmd": "nonsense"})).unwrap_err().contains("no command"));
    app.tick(100);
}

#[test]
fn buttons_pressed_faster_than_anyone_would_leave_the_player_working() {
    let app = App::new();
    app.past_overlays();
    app.songs(&["a.wav", "b.wav", "c.wav", "d.wav"]);
    let window = &app.window;
    for round in 0..200 {
        match round % 9 {
            0 => window.invoke_row_clicked(round % 4),
            1 => window.invoke_next_clicked(),
            2 => window.invoke_seek_requested((round % 31) as f32),
            3 => window.invoke_previous_clicked(),
            4 => window.invoke_play_pause_clicked(),
            5 => window.invoke_random_clicked(),
            6 => window.invoke_volume_changed((round % 11) as f32 / 10.0),
            7 => window.invoke_stop_clicked(),
            _ => window.invoke_menu_play_clicked(),
        }
        // Some presses land in the same frame, some a frame apart.
        if round % 3 == 0 {
            app.tick(16);
        }
    }
    app.tick(500);
    // Whatever state that left, the player still does what it's told.
    window.invoke_stop_clicked();
    app.wait_playing(false);
    window.invoke_row_clicked(2);
    app.wait_playing(true);
    app.wait_for("c", |app| app.window.get_now_playing_text().contains('c'));
    window.invoke_seek_requested(20.0);
    app.wait_for("the seek", |app| app.window.get_position_seconds() >= 19.0);
}

#[test]
fn windows_opened_and_closed_over_and_over_stay_usable() {
    let app = App::new();
    app.past_overlays();
    for _ in 0..30 {
        for what in ["settings", "statistics", "docs", "about"] {
            crate::control::handle(&app.handles, &json!({"cmd": "show", "what": what})).unwrap();
        }
        app.tick(16);
        for what in ["settings", "statistics", "docs", "about"] {
            crate::control::handle(&app.handles, &json!({"cmd": "close", "window": what})).unwrap();
        }
    }
    crate::control::handle(&app.handles, &json!({"cmd": "show", "what": "docs"})).unwrap();
    app.tick(50);
    assert!(app.handles.docs_window.window().is_visible());
}

#[test]
fn a_broken_plugin_folder_doesnt_stop_the_app() {
    let app = App::prepared(|dir, _| {
        let plugins = dir.join("plugins");
        // A plugin with a manifest that isn't one, one whose script doesn't
        // compile, one that's a file where a folder goes, one that loops.
        for (name, manifest, script) in [
            ("bad-manifest", "this isn't toml [[[", ""),
            ("bad-script", "id = \"bad-script\"\nname = \"Bad\"\nversion = \"1.0\"\napi = 1\nscript = \"main.lua\"\n", "function ("),
            ("loops", "id = \"loops\"\nname = \"Loops\"\nversion = \"1.0\"\napi = 1\nscript = \"main.lua\"\n", "while true do end"),
            ("future", "id = \"future\"\nname = \"Future\"\nversion = \"1.0\"\napi = 999\nscript = \"main.lua\"\n", ""),
            (
                "bad-skin",
                "id = \"bad-skin\"\nname = \"Bad skin\"\nversion = \"1.0\"\napi = 1\n[[skins]]\nname = \"Bad\"\nfile = \"skin.slint\"\n",
                "",
            ),
        ] {
            let folder = plugins.join(name);
            std::fs::create_dir_all(&folder).unwrap();
            std::fs::write(folder.join("plugin.toml"), manifest).unwrap();
            std::fs::write(folder.join("main.lua"), script).unwrap();
            std::fs::write(folder.join("skin.slint"), "export component Broken {").unwrap();
        }
        std::fs::write(plugins.join("not-a-folder"), b"\xff\xfe").unwrap();
    });
    app.past_overlays();
    app.tick(500);
    let call = |request: Value| crate::control::handle(&app.handles, &request).unwrap();
    // The skin that doesn't compile: chosen, it says why, and the classic
    // window stays.
    let skin = call(json!({"cmd": "skin", "choose": "bad-skin/Bad"}));
    app.tick(200);
    assert_eq!(skin["showing"], Value::Null, "{skin}");
    assert!(!call(json!({"cmd": "skin"}))["error"].as_str().unwrap().is_empty());
    assert!(app.window.window().is_visible());
    call(json!({"cmd": "plugins_reload"}));
    app.tick(200);
    // Each of the others is marked failed, saying why.
    let plugins = call(json!({"cmd": "plugins"}));
    let status = |id: &str| {
        let plugin = plugins.as_array().unwrap().iter().find(|p| p["id"] == id).unwrap_or_else(|| panic!("{id}: {plugins}"));
        assert_eq!(plugin["failed"], true, "{plugin}");
        plugin["status"].as_str().unwrap().to_string()
    };
    assert!(status("bad-manifest").contains('='));
    assert!(status("bad-script").contains("main.lua:1"));
    assert!(status("future").contains("API 999"));
    assert!(status("loops").contains("too long"));
    // The classic window still plays.
    app.songs(&["a.wav"]);
    app.window.invoke_row_clicked(0);
    app.wait_playing(true);
}

#[test]
fn a_missing_config_folder_is_made_again() {
    let app = App::on_disk();
    app.past_overlays();
    app.window.invoke_volume_changed(0.4);
    app.tick(600);
    let dir = app.dir.clone();
    let app = app.restart();
    assert!((app.saved().volume - 0.4).abs() < 0.01);
    drop(app);
    // Gone altogether (cleaned up by a tool, say): a first start again.
    let _ = std::fs::remove_dir_all(&dir);
    let app = App::new();
    app.past_overlays();
    app.songs(&["a.wav"]);
    app.window.invoke_row_clicked(0);
    app.wait_playing(true);
}

/// The volume is saved a moment after it's set (the slider moves it many
/// times a second): quitting in that moment still keeps it.
#[test]
fn a_volume_set_just_before_quitting_is_kept() {
    let app = App::on_disk();
    app.window.invoke_volume_changed(0.37);
    // No time passes: the delayed save hasn't run.
    let app = app.restart();
    assert!((app.saved().volume - 0.37).abs() < 1e-6, "saved {}", app.saved().volume);
    assert!((app.window.get_volume() - 0.37).abs() < 1e-6);
}
