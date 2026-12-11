//! "Up next" and the focus view: queueing from the playlist, the queue's
//! own actions, the queue sheet, the focus view and its tabs, and the
//! remote control commands that drive them.

use super::*;
use serde_json::json;
use slint::Model;

/// The titles of the queue's rows as the views show them.
fn shown(model: slint::ModelRc<ui::QueueRow>) -> Vec<String> {
    model.iter().map(|row| row.title.to_string()).collect()
}

fn queued(app: &App) -> Vec<String> {
    shown(app.window.get_queue_queued())
}

fn upcoming(app: &App) -> Vec<String> {
    shown(app.window.get_queue_upcoming())
}

/// An app playing the first of songs a to e.
fn playing_five() -> App {
    let app = App::new();
    app.past_overlays();
    app.songs(&["a.wav", "b.wav", "c.wav", "d.wav", "e.wav"]);
    app.window.invoke_row_clicked(0);
    app.wait_playing(true);
    app.wait_for("the rest of the playlist up next", |app| upcoming(app) == ["b", "c", "d", "e"]);
    app
}

#[test]
fn queueing_from_the_playlist_shows_up_next() {
    let app = playing_five();
    assert!(app.window.get_queue_has_current());
    assert_eq!(app.window.get_queue_current().title.as_str(), "a");
    assert_eq!(app.window.get_track_title().as_str(), "a");
    assert!(!app.window.get_queue_playing_from().is_empty());

    app.window.invoke_row_enqueue_clicked(3);
    app.window.invoke_row_enqueue_clicked(2);
    app.window.invoke_row_play_next_clicked(4);
    app.wait_for("three queued", |app| queued(app) == ["e", "d", "c"]);
    // Said for a moment in the status bar, then the song's line is back.
    assert_eq!(app.window.get_status_notice().as_str(), "Plays next: e");
    app.tick(4100);
    assert_eq!(app.window.get_status_notice().as_str(), "");
    // Queued tracks still show where the playlist goes on afterwards.
    assert_eq!(upcoming(&app), ["b", "c", "d", "e"]);
    // A row out of range is ignored.
    app.window.invoke_row_play_next_clicked(99);
    app.tick(50);
    assert_eq!(queued(&app).len(), 3);

    // Next plays the queue first, then goes on after "a".
    app.window.invoke_next_clicked();
    app.wait_for("e from the queue", |app| app.window.get_queue_current().title == "e");
    app.wait_for("e out of the queue", |app| queued(app) == ["d", "c"]);
    assert_eq!(upcoming(&app), ["b", "c", "d", "e"]);
}

#[test]
fn queue_rows_out_of_step_with_the_engine_are_passed_over() {
    let app = playing_five();
    for row in [1, 2, 3] {
        app.window.invoke_row_enqueue_clicked(row);
    }
    app.wait_for("three queued", |app| queued(app) == ["b", "c", "d"]);
    // As between the engine's playlist and queue reports after a removal:
    // the queue holds an index the rows (built from the playlist) leave out.
    let state = app.handles.queue.state();
    app.handles.queue.set_state([state.queued.clone(), vec![99]].concat(), state.upcoming);

    // The last row dragged (once a crash: the rows are fewer than the
    // queue), a row removed or played: all passed over, nothing sent.
    app.window.invoke_queue_move(3, 0);
    app.window.invoke_queue_move(2, 0);
    app.window.invoke_queue_remove(1);
    app.window.invoke_queue_play_queued(0);
    app.tick(100);
    assert_eq!(queued(&app), ["b", "c", "d"]);
    assert_eq!(app.window.get_queue_current().title.as_str(), "a");
}

#[test]
fn the_queue_reorders_removes_plays_and_clears() {
    let app = playing_five();
    for row in [1, 2, 3] {
        app.window.invoke_row_enqueue_clicked(row);
    }
    app.wait_for("three queued", |app| queued(app) == ["b", "c", "d"]);

    // Dragged: shown moved at once, and the engine agrees.
    app.window.invoke_queue_move(0, 2);
    assert_eq!(queued(&app), ["c", "d", "b"]);
    app.tick(100);
    app.wait_for("the engine's order", |app| app.handles.queue.state().queued == [2, 3, 1]);
    // Out of range: nothing moves.
    app.window.invoke_queue_move(0, 9);
    app.window.invoke_queue_move(-1, 0);
    assert_eq!(queued(&app), ["c", "d", "b"]);

    app.window.invoke_queue_remove(1);
    assert_eq!(queued(&app), ["c", "b"]);
    app.window.invoke_queue_remove(7);
    app.wait_for("d removed", |app| app.handles.queue.state().queued == [2, 1]);

    app.window.invoke_queue_play_queued(1);
    app.wait_for("b playing", |app| app.window.get_queue_current().title == "b");
    app.wait_for("b out of the queue", |app| queued(app) == ["c"]);

    // "+" on an upcoming row queues it.
    app.window.invoke_queue_enqueue_upcoming(0);
    app.wait_for("queued from up next", |app| queued(app).len() == 2);
    app.window.invoke_queue_enqueue_upcoming(99);

    app.window.invoke_queue_clear();
    assert!(queued(&app).is_empty());
    app.wait_for("cleared", |app| app.handles.queue.state().queued.is_empty());

    // Up next's third: the two before it are passed over.
    let third = upcoming(&app)[2].clone();
    app.window.invoke_queue_play_upcoming(2);
    app.wait_for("the third up next playing", |app| app.window.get_queue_current().title == third.as_str());

    // The track playing, clicked: pauses, and again plays.
    app.window.invoke_queue_play_current();
    app.wait_playing(false);
    app.window.invoke_queue_play_current();
    app.wait_playing(true);
}

#[test]
fn stopping_leaves_nothing_playing_in_up_next() {
    let app = playing_five();
    app.window.invoke_stop_clicked();
    app.wait_for("nothing playing", |app| !app.window.get_queue_has_current());
    assert_eq!(app.window.get_track_title().as_str(), "");
}

#[test]
fn the_focus_view_opens_closes_and_remembers_its_tab() {
    let app = App::on_disk();
    app.past_overlays();
    app.songs(&["a.wav", "b.wav"]);
    app.window.invoke_row_clicked(0);
    app.wait_playing(true);

    // Opening it closes the queue sheet and the full-screen record.
    app.window.set_queue_open(true);
    app.window.set_vinyl_expanded(true);
    app.window.set_focus_open(true);
    app.tick(300);
    assert!(!app.window.get_queue_open());
    assert!(!app.window.get_vinyl_expanded());

    for tab in ["vinyl", "lyrics", "queue", "album"] {
        app.window.set_focus_tab(tab.into());
        app.tick(100);
    }
    app.window.set_focus_tab("vinyl".into());
    app.tick(100);
    assert_eq!(app.saved().focus_tab, "vinyl");
    // The record turns by the app's clock under 120 fps: ticking for the
    // focus view's record too, though no vinyl panel can be seen.
    let clock = app.window.get_vinyl_clock();
    app.tick(400);
    assert_ne!(app.window.get_vinyl_clock(), clock, "the record's clock stood still");

    app.window.set_focus_open(false);
    app.tick(100);
    let app = app.restart();
    assert_eq!(app.window.get_focus_tab().as_str(), "vinyl");
}

#[test]
fn a_saved_focus_tab_that_no_longer_exists_falls_back_to_the_cover() {
    assert_eq!(crate::queue::focus_tab("lyrics"), "lyrics");
    assert_eq!(crate::queue::focus_tab("spectrum"), "album");
    assert_eq!(crate::queue::focus_tab(""), "album");
}

#[test]
fn the_queue_panel_can_be_placed() {
    let app = App::new();
    app.past_overlays();
    // The registry offers it, so "Replace with" can put it anywhere.
    let choices: Vec<String> = app.window.get_panel_choices().iter().map(|c| c.id.to_string()).collect();
    assert!(choices.contains(&"queue".to_string()));
    assert_eq!(crate::layout::PanelKind::from_id("queue"), Some(crate::layout::PanelKind::Queue));
    let slot = app.panels().iter().position(|k| k == "playlist").unwrap();
    app.window.invoke_panel_replace_clicked(slot as i32, "queue".into());
    app.tick(50);
    assert!(app.panel("queue").is_some());
}

#[test]
fn the_remote_control_drives_the_queue_and_the_views() {
    let app = playing_five();
    let call = |request: serde_json::Value| crate::control::handle(&app.handles, &request);

    call(json!({"cmd": "queue_action", "action": "add", "index": 2})).unwrap();
    call(json!({"cmd": "queue_action", "action": "play_next", "index": 3})).unwrap();
    app.wait_for("two queued", |app| queued(app) == ["d", "c"]);
    let queue = call(json!({"cmd": "queue"})).unwrap();
    assert_eq!(queue["queued"][0]["title"], "d");
    assert_eq!(queue["current"], "a");
    assert_eq!(queue["rows_shown"]["queued"], 2);
    call(json!({"cmd": "queue_action", "action": "move", "from": 0, "to": 1})).unwrap();
    assert_eq!(queued(&app), ["c", "d"]);
    call(json!({"cmd": "queue_action", "action": "remove", "position": 0})).unwrap();
    call(json!({"cmd": "queue_action", "action": "play_queued", "position": 0})).unwrap();
    app.wait_for("d playing", |app| app.window.get_queue_current().title == "d");
    call(json!({"cmd": "queue_action", "action": "play_upcoming", "position": 0})).unwrap();
    call(json!({"cmd": "queue_action", "action": "clear"})).unwrap();

    let view = call(json!({"cmd": "view", "focus": true, "tab": "lyrics"})).unwrap();
    assert_eq!(view, json!({"focus": true, "tab": "lyrics", "queue": false}));
    let view = call(json!({"cmd": "view", "focus": false, "queue": true})).unwrap();
    assert_eq!(view["queue"], true);

    call(json!({"cmd": "drag", "from": {"x": 5, "y": 5}, "to": {"x": 50, "y": 50}, "steps": 3})).unwrap();
    call(json!({"cmd": "drag", "from": {"x": 5, "y": 5}, "to": {"x": 6, "y": 6}, "release": false})).unwrap();
    call(json!({"cmd": "release", "x": 6, "y": 6})).unwrap();

    for bad in [
        json!({"cmd": "queue_action"}),
        json!({"cmd": "queue_action", "action": "shuffle"}),
        json!({"cmd": "queue_action", "action": "add"}),
        json!({"cmd": "queue_action", "action": "remove", "position": -2}),
        json!({"cmd": "view", "tab": "spectrum"}),
        json!({"cmd": "drag", "to": {"x": 1, "y": 1}}),
        json!({"cmd": "drag", "from": {"x": 1}, "to": {"x": 1, "y": 1}}),
        json!({"cmd": "release"}),
    ] {
        assert!(call(bad.clone()).is_err(), "{bad}");
    }
}

#[test]
fn the_lyrics_looks_switch_choose_and_stay_chosen() {
    use crate::settings::PrefsTab;
    let app = App::on_disk();
    app.past_overlays();
    let prefs = &app.handles.settings_window;
    assert!(!app.window.get_lyrics_themed());
    assert_eq!(app.window.get_lyrics_theme().as_str(), "scroll");

    // The panel's button switches the look on; the one beside it opens
    // Preferences on the Lyrics tab.
    app.window.invoke_lyrics_theme_toggled();
    assert!(app.window.get_lyrics_themed());
    assert!(prefs.get_lyrics_themed());
    app.window.invoke_lyrics_settings_clicked();
    assert_eq!(prefs.get_current_tab(), PrefsTab::Lyrics.index());

    // Choosing a look there switches it on, wherever it's shown.
    prefs.invoke_lyrics_themed_toggled(false);
    assert!(!app.window.get_lyrics_themed());
    prefs.invoke_lyrics_theme_chosen(1);
    assert_eq!(app.window.get_lyrics_theme().as_str(), "prompter");
    assert!(app.window.get_lyrics_themed());
    prefs.invoke_lyrics_prompter_size_chosen(2);
    assert_eq!(app.window.get_lyrics_prompter_size(), 2);
    prefs.invoke_lyrics_theme_chosen(2);
    prefs.invoke_lyrics_lcd_chosen(1);
    assert_eq!(app.window.get_lyrics_lcd_color().as_str(), "amber");
    // The segment display: its colour, and the text folded into its cells
    // in both windows (each has its own copy of the global).
    prefs.invoke_lyrics_theme_chosen(3);
    assert_eq!(app.window.get_lyrics_theme().as_str(), "segment");
    prefs.invoke_lyrics_segment_chosen(1);
    assert_eq!(app.window.get_lyrics_segment_color().as_str(), "red");
    prefs.invoke_lyrics_segment_chosen(9);
    assert_eq!(prefs.get_lyrics_segment_index(), 1);
    for segments in [app.window.global::<ui::SegmentText>(), prefs.global::<ui::SegmentText>()] {
        assert_eq!(segments.invoke_fold("Café’s go".into()).as_str(), "CAFE'S!GO");
        assert_eq!(segments.invoke_window("ABCDEF".into(), 1, 2).as_str(), "BC");
    }
    prefs.invoke_lyrics_theme_chosen(2);
    // Out of range: nothing changes.
    prefs.invoke_lyrics_theme_chosen(7);
    prefs.invoke_lyrics_lcd_chosen(-1);
    prefs.invoke_lyrics_prompter_size_chosen(3);
    assert_eq!(app.window.get_lyrics_theme().as_str(), "lcd");
    assert_eq!(app.window.get_lyrics_lcd_color().as_str(), "amber");
    assert_eq!(app.window.get_lyrics_prompter_size(), 2);

    // Kept, and shown again in both places after a restart.
    let app = app.restart();
    assert_eq!(app.window.get_lyrics_theme().as_str(), "lcd");
    assert!(app.window.get_lyrics_themed());
    assert_eq!(app.handles.settings_window.get_lyrics_theme_index(), 2);
    assert_eq!(app.handles.settings_window.get_lyrics_lcd_index(), 1);
    assert_eq!(app.window.get_lyrics_segment_color().as_str(), "red");
}

#[test]
fn preferences_opens_on_a_tab_by_name_or_number() {
    use crate::settings::PrefsTab;
    let app = App::new();
    app.past_overlays();
    let call = |request: serde_json::Value| crate::control::handle(&app.handles, &request);
    call(json!({"cmd": "show", "what": "settings", "tab": "lyrics"})).unwrap();
    assert_eq!(app.handles.settings_window.get_current_tab(), PrefsTab::Lyrics.index());
    call(json!({"cmd": "show", "what": "settings", "tab": 8})).unwrap();
    assert_eq!(app.handles.settings_window.get_current_tab(), PrefsTab::Plugins.index());
    assert!(call(json!({"cmd": "show", "what": "settings", "tab": "karaoke"})).is_err());
    assert!(call(json!({"cmd": "show", "what": "settings", "tab": true})).is_err());
    // Every tab's title is the one the window shows, in its order.
    for tab in PrefsTab::ALL {
        assert_eq!(PrefsTab::ALL[tab.index() as usize], tab);
        assert!(!tab.title().is_empty());
    }
    // Plugins > Manage Plugins opens the Plugins tab.
    app.window.invoke_plugins_clicked();
    assert_eq!(app.handles.settings_window.get_current_tab(), PrefsTab::Plugins.index());
}

/// Playback > Shuffle by Album is kept across a restart; Stop After
/// Current stops at the end of the song and its check goes again.
#[test]
fn shuffle_by_album_is_kept_and_stop_after_current_unchecks_itself() {
    let app = App::on_disk();
    app.past_overlays();
    assert!(!app.window.get_shuffle_albums());
    app.window.invoke_shuffle_albums_toggled();
    assert!(app.window.get_shuffle_albums());
    assert!(app.saved().shuffle_albums);
    let app = app.restart();
    assert!(app.window.get_shuffle_albums(), "kept");
    app.window.invoke_shuffle_albums_toggled();
    assert!(!app.saved().shuffle_albums);

    let folder = app.dir.join("music");
    for name in ["a.wav", "b.wav"] {
        tone(&folder.join(name), 1);
    }
    app.open(&[&folder.join("a.wav"), &folder.join("b.wav")]);
    app.window.invoke_stop_after_current_toggled();
    assert!(app.window.get_stop_after_current());
    // Twice is off, and on again.
    app.window.invoke_stop_after_current_toggled();
    assert!(!app.window.get_stop_after_current());
    app.window.invoke_stop_after_current_toggled();
    app.window.invoke_row_clicked(0);
    app.wait_playing(true);
    app.wait_playing(false);
    app.wait_for("the check gone", |app| !app.window.get_stop_after_current());
    let current: Vec<String> =
        app.window.get_playlist_rows().iter().filter(|r| r.is_current && !r.is_header).map(|r| r.title.to_string()).collect();
    assert_eq!(current, ["a"], "still on the first song");
}
