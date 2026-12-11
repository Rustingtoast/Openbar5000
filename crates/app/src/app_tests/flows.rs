//! What a user does, start to finish, through the real windows.

use super::*;
use engine::PlaybackMode;

#[test]
fn the_first_start_shows_the_welcome_then_whats_new_then_nothing() {
    let app = App::new();
    assert_eq!(app.window.get_modal().as_str(), "", "not before the window is up");
    app.tick(800);
    assert_eq!(app.window.get_modal().as_str(), "welcome");
    app.window.invoke_modal_closed("welcome".into());
    app.tick(50);
    assert_eq!(app.window.get_modal().as_str(), "whats-new");
    app.window.invoke_modal_closed("whats-new".into());
    app.tick(50);
    assert_eq!(app.window.get_modal().as_str(), "");
    // Seen: not shown at the next start.
    let saved = app.saved();
    assert!(saved.welcome_seen);
    drop(app);
}

#[test]
fn an_empty_playlist_is_where_it_all_starts() {
    let app = App::new();
    app.past_overlays();
    assert_eq!(app.playlist_len(), 0);
    assert!(!app.window.get_library_has_folders());
    assert!(app.panels().contains(&"playlist".to_string()), "{:?}", app.panels());
    // Play with nothing to play: nothing happens, nothing breaks.
    app.window.invoke_play_pause_clicked();
    app.window.invoke_next_clicked();
    app.window.invoke_previous_clicked();
    app.window.invoke_random_clicked();
    app.window.invoke_seek_requested(10.0);
    app.tick(200);
    assert!(!app.window.get_is_playing());
}

#[test]
fn songs_play_pause_skip_and_stop() {
    let app = App::new();
    app.past_overlays();
    app.songs(&["a.wav", "b.wav", "c.wav"]);
    assert_eq!(app.titles(), ["a", "b", "c"]);

    app.window.invoke_row_clicked(0);
    app.wait_playing(true);
    assert!(app.window.get_now_playing_text().contains('a'), "{}", app.window.get_now_playing_text());
    assert!(app.window.get_duration_seconds() > 29.0);

    // Pause and go on, from where it was.
    app.window.invoke_play_pause_clicked();
    app.wait_playing(false);
    app.window.invoke_play_pause_clicked();
    app.wait_playing(true);

    app.window.invoke_next_clicked();
    app.wait_for("b", |app| app.window.get_now_playing_text().contains('b'));
    app.window.invoke_previous_clicked();
    app.wait_for("a again", |app| app.window.get_now_playing_text().contains('a'));

    // Seeking moves the clock there at once.
    app.window.invoke_seek_requested(12.0);
    app.wait_for("the seek", |app| (app.window.get_position_seconds() - 12.0).abs() < 1.0);
    // Not a time: no seek (once it went back to the start).
    app.window.invoke_seek_requested(f32::NAN);
    app.window.invoke_seek_requested(f32::INFINITY);
    std::thread::sleep(std::time::Duration::from_millis(300));
    app.tick(50);
    assert!(app.window.get_position_seconds() > 11.0, "{}", app.window.get_position_seconds());

    app.window.invoke_stop_clicked();
    app.wait_playing(false);
    app.wait_for("the clock back at 0", |app| app.window.get_position_seconds() < 0.5);
}

#[test]
fn the_volume_stays_where_its_put_and_mute_remembers_it() {
    let app = App::new();
    app.past_overlays();
    app.window.invoke_volume_changed(0.4);
    assert!((app.window.get_volume() - 0.4).abs() < 1e-6);
    // Saved a moment later (not on every step of a drag).
    app.tick(600);
    assert!((app.saved().volume - 0.4).abs() < 1e-6);
    app.window.invoke_volume_mute_clicked();
    assert!(app.window.get_volume_muted());
    app.window.invoke_volume_mute_clicked();
    assert!(!app.window.get_volume_muted());
    assert!((app.window.get_volume() - 0.4).abs() < 1e-6, "issue #27: no snapping back");
    // Out of range: kept in it.
    app.window.invoke_volume_changed(7.0);
    assert_eq!(app.window.get_volume(), 1.0);
}

#[test]
fn repeat_cycles_and_shuffle_turns_it_off() {
    let app = App::new();
    app.past_overlays();
    let state = |app: &App| (app.window.get_loop_active(), app.window.get_repeat_one_active(), app.window.get_shuffle_active());
    assert_eq!(state(&app), (false, false, false));
    app.window.invoke_loop_clicked();
    assert_eq!(state(&app), (true, false, false));
    assert_eq!(app.saved().playback_mode, PlaybackMode::RepeatAll);
    app.window.invoke_loop_clicked();
    // Repeat one: the repeat button stays lit, with its "1".
    assert_eq!(state(&app), (true, true, false));
    app.window.invoke_shuffle_clicked();
    assert_eq!(state(&app), (false, false, true), "shuffle and repeat exclude each other");
    app.window.invoke_shuffle_clicked();
    assert!(!state(&app).2);
    app.window.invoke_loop_clicked();
    app.window.invoke_loop_clicked();
    app.window.invoke_loop_clicked();
    assert_eq!(state(&app), (false, false, false));
    assert_eq!(app.saved().playback_mode, PlaybackMode::Normal);
}

#[test]
fn the_playlist_searches_sorts_and_removes() {
    let app = App::new();
    app.past_overlays();
    app.songs(&["cherry.wav", "apple.wav", "banana.wav"]);
    app.window.invoke_search_edited("an".into());
    app.tick(20);
    assert_eq!(app.titles(), ["banana"]);
    app.window.invoke_search_edited("".into());
    app.tick(20);
    assert_eq!(app.titles().len(), 3);

    app.window.invoke_row_remove_clicked(0);
    app.wait_for("the removal", |app| app.playlist_len() == 2);
    app.window.invoke_clear_playlist_clicked();
    app.wait_for("an empty playlist", |app| app.playlist_len() == 0);
}

#[test]
fn the_focus_views_cover_is_chosen_in_preferences() {
    let app = App::new();
    app.past_overlays();
    // Off at first.
    assert!(!app.window.get_focus_backdrop());
    assert!(!app.handles.settings_window.get_focus_backdrop());
    app.handles.settings_window.invoke_focus_backdrop_toggled(true);
    assert!(app.window.get_focus_backdrop());
    // Its opacity can be set now.
    assert!(app.handles.settings_window.get_focus_backdrop());
    assert!(app.saved().focus_backdrop);
    app.handles.settings_window.invoke_focus_backdrop_opacity_changed(45);
    assert!((app.window.get_focus_backdrop_opacity() - 0.45).abs() < 1e-6);
    assert_eq!(app.saved().focus_backdrop_opacity, 45);
    // Typed past the end: kept at it, and shown so.
    app.handles.settings_window.invoke_focus_backdrop_opacity_changed(400);
    assert_eq!(app.saved().focus_backdrop_opacity, 100);
    assert_eq!(app.handles.settings_window.get_focus_backdrop_opacity(), 100);
    assert!((app.window.get_focus_backdrop_opacity() - 1.0).abs() < 1e-6);
    // The focus view opens with it either way.
    app.window.set_focus_open(true);
    app.tick(300);
    app.handles.settings_window.invoke_focus_backdrop_toggled(false);
    app.tick(20);
    assert!(!app.saved().focus_backdrop);
}

#[test]
fn the_sleep_timer_is_set_shown_and_turned_off() {
    let app = App::new();
    app.past_overlays();
    assert_eq!(app.window.get_sleep_timer_left(), "");
    // Playback > Sleep Timer...: its dialog, starting at half an hour.
    app.window.invoke_sleep_timer_clicked();
    assert_eq!(app.window.get_modal(), "sleep-timer");
    assert_eq!(app.window.get_sleep_timer_minutes(), 30);
    app.window.invoke_modal_closed("sleep-timer".into());
    // Set: the time left shows (in the menu, and the dialog).
    app.window.invoke_sleep_timer_started(95);
    assert_eq!(app.window.get_sleep_timer_left(), "1 h 35 min");
    app.tick(1100);
    assert_eq!(app.window.get_sleep_timer_left(), "1 h 35 min");
    // The dialog starts at the time last set.
    app.window.invoke_sleep_timer_clicked();
    assert_eq!(app.window.get_sleep_timer_minutes(), 95);
    app.window.invoke_modal_closed("sleep-timer".into());
    // Twelve hours at most.
    app.window.invoke_sleep_timer_started(10_000);
    assert_eq!(app.window.get_sleep_timer_left(), "12 h");
    // Off: nothing left, and nothing happens.
    app.window.invoke_sleep_timer_turned_off();
    assert_eq!(app.window.get_sleep_timer_left(), "");
    app.tick(1100);
    assert_eq!(app.window.get_sleep_timer_left(), "");
}

#[test]
fn settings_and_the_playlist_are_back_at_the_next_start() {
    let app = App::on_disk();
    app.past_overlays();
    app.songs(&["a.wav", "b.wav"]);
    app.window.invoke_loop_clicked();
    app.window.invoke_volume_changed(0.3);
    app.tick(600);
    app.handles.settings_window.invoke_show_visualizations_toggled(false);
    app.tick(20);

    let app = app.restart();
    // No welcome the second time.
    app.tick(800);
    assert_ne!(app.window.get_modal().as_str(), "welcome");
    app.wait_for("the playlist", |app| app.playlist_len() == 2);
    assert_eq!(app.titles(), ["a", "b"]);
    assert!(app.window.get_loop_active());
    assert!((app.window.get_volume() - 0.3).abs() < 1e-6);
    assert!(!app.window.get_show_visualizations());
    assert!(!app.panels().contains(&"spectrum".to_string()));
}

/// The app's own slider (`ThinSlider`, in `transport_bar.slint`), alone in
/// a 200 px window: `max` its range, `live` as it's set, every `changed`
/// counted and the last kept.
fn slider(live: bool) -> slint_interpreter::ComponentInstance {
    test_backend();
    let ui = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../ui/ui");
    let source = r#"
        import { ThinSlider } from "transport_bar.slint";
        export component Test inherits Window {
            width: 200px;
            height: 20px;
            in property <float> max: 100;
            in property <bool> live;
            out property <int> changes;
            out property <float> last;
            ThinSlider {
                x: 0;
                y: 2px;
                width: 200px;
                maximum: root.max;
                value: 0;
                live: root.live;
                changed(v) => { root.changes += 1; root.last = v; }
            }
        }
    "#;
    let compiler = slint_interpreter::Compiler::default();
    let result = spin_on::spin_on(compiler.build_from_source(source.into(), ui.join("test.slint")));
    let definition = result.component("Test").unwrap_or_else(|| panic!("{:?}", result.diagnostics().collect::<Vec<_>>()));
    let instance = definition.create().unwrap();
    instance.set_property("live", live.into()).unwrap();
    instance.show().unwrap();
    instance
}

fn pointer(instance: &slint_interpreter::ComponentInstance, event: &str, x: f32) {
    use slint::platform::{PointerEventButton, WindowEvent};
    let position = slint::LogicalPosition::new(x, 10.0);
    let button = PointerEventButton::Left;
    instance.window().dispatch_event(match event {
        "press" => WindowEvent::PointerPressed { position, button },
        "release" => WindowEvent::PointerReleased { position, button },
        _ => WindowEvent::PointerMoved { position },
    });
}

fn number(instance: &slint_interpreter::ComponentInstance, name: &str) -> f64 {
    f64::try_from(instance.get_property(name).unwrap()).unwrap()
}

/// Dragged to its end and held there, the seek bar used to seek to the end
/// at every move: the song ended, the next one started under the pointer,
/// was sought to its end in turn, and so on through the playlist. A seek
/// bar (not live) seeks once now, where it's let go.
#[test]
fn a_seek_bar_seeks_once_where_its_let_go() {
    let bar = slider(false);
    pointer(&bar, "press", 100.0);
    for x in [150.0, 199.0, 200.0, 230.0, 260.0] {
        pointer(&bar, "move", x);
    }
    assert_eq!(number(&bar, "changes"), 0.0, "nothing while dragging");
    pointer(&bar, "release", 260.0);
    assert_eq!(number(&bar, "changes"), 1.0);
    assert_eq!(number(&bar, "last"), 100.0, "the end");
    // A click is a press and a release: one seek there.
    pointer(&bar, "press", 50.0);
    pointer(&bar, "release", 50.0);
    assert_eq!(number(&bar, "changes"), 2.0);
    assert_eq!(number(&bar, "last"), 25.0);
}

/// Another song starting mid-drag (another range) drops the drag: where it
/// was let go meant the song before.
#[test]
fn a_seek_bar_drag_ends_when_the_song_changes() {
    let bar = slider(false);
    pointer(&bar, "press", 40.0);
    pointer(&bar, "move", 120.0);
    bar.set_property("max", slint_interpreter::Value::Number(240.0)).unwrap();
    pointer(&bar, "move", 130.0);
    pointer(&bar, "release", 130.0);
    assert_eq!(number(&bar, "changes"), 0.0);
}

/// The volume slider (live) follows the drag as it goes.
#[test]
fn a_live_slider_changes_as_its_dragged() {
    let volume = slider(true);
    pointer(&volume, "press", 20.0);
    pointer(&volume, "move", 60.0);
    pointer(&volume, "move", 100.0);
    pointer(&volume, "release", 100.0);
    assert_eq!(number(&volume, "changes"), 3.0);
    assert_eq!(number(&volume, "last"), 50.0);
}
