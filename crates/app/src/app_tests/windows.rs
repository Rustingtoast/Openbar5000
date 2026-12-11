//! The other windows and panels, through their own callbacks.

use super::*;
use slint::Model;

#[test]
fn preferences_open_on_the_asked_tab_and_show_saved_values() {
    let app = App::on_disk();
    app.past_overlays();
    let settings = &app.handles.settings_window;
    app.window.invoke_settings_clicked();
    assert!(settings.window().is_visible());
    // Opened from elsewhere while open: on that tab (and to the front).
    use crate::settings::PrefsTab;
    app.window.invoke_eq_settings_clicked();
    assert_eq!(settings.get_current_tab(), PrefsTab::Equalizer.index());
    app.window.invoke_plugins_clicked();
    assert_eq!(settings.get_current_tab(), PrefsTab::Plugins.index());
    app.window.invoke_library_folders_clicked();
    assert_eq!(settings.get_current_tab(), PrefsTab::MediaLibrary.index());
    assert!(settings.window().is_visible());

    // Issue #28: dropdowns show what was saved, not the defaults.
    settings.invoke_playlist_view_changed(1);
    settings.invoke_dynamic_performance_toggled(false);
    app.tick(20);
    let app = app.restart();
    let settings = &app.handles.settings_window;
    assert_eq!(settings.get_playlist_view_index(), 1);
    assert!(app.window.get_playlist_list_view());
    assert!(!settings.get_dynamic_performance());
}

#[test]
fn choosing_a_theme_applies_and_keeps_it() {
    let app = App::on_disk();
    app.past_overlays();
    let settings = &app.handles.settings_window;
    let themes: Vec<_> = settings.get_themes().iter().collect();
    assert!(themes.len() >= 4, "the built-in themes");
    assert_eq!(themes.iter().filter(|t| t.is_current).count(), 1);
    let light = themes.iter().find(|t| t.id.contains("light")).expect("a light theme").id.clone();
    settings.invoke_theme_row_clicked(light.clone());
    app.tick(20);
    assert!(!app.window.get_theme_is_dark());
    assert_eq!(app.saved().theme_id, light.as_str());
    let app = app.restart();
    assert!(!app.window.get_theme_is_dark());
    assert!(app.handles.settings_window.get_themes().iter().any(|t| t.is_current && t.id == light));
}

#[test]
fn visualizations_off_make_one_slim_bar_and_on_bring_them_back() {
    let app = App::new();
    app.past_overlays();
    app.window.invoke_panel_area_resized(1200.0, 700.0);
    app.tick(20);
    let all = app.panels();
    for kind in ["spectrum", "waveform", "seek-slider", "playback-options", "album-art", "playlist"] {
        assert!(all.iter().any(|k| k == kind), "{kind} in {all:?}");
    }
    let playlist_before = app.panel("playlist").unwrap().height;

    app.handles.settings_window.invoke_show_visualizations_toggled(false);
    app.tick(20);
    let panels = app.panels();
    assert!(!panels.iter().any(|k| k == "spectrum" || k == "waveform"), "{panels:?}");
    let seek = app.panel("seek-slider").unwrap();
    let options = app.panel("playback-options").unwrap();
    assert_eq!((seek.y, seek.height), (options.y, options.height), "one slim bar");
    assert!(app.panel("playlist").unwrap().height > playlist_before + 150.0);
    assert!(!app.saved().show_visualizations);

    app.handles.settings_window.invoke_show_visualizations_toggled(true);
    app.tick(20);
    assert_eq!(app.panels(), all);
    assert_eq!(app.panel("playlist").unwrap().height, playlist_before);
}

#[test]
fn the_equalizer_is_set_saved_and_flattened() {
    let app = App::new();
    app.past_overlays();
    let settings = &app.handles.settings_window;
    settings.invoke_eq_enabled_toggled(true);
    settings.invoke_eq_band_changed(0, 6);
    settings.invoke_eq_band_changed(9, -4);
    app.tick(600);
    assert!(app.window.get_eq_enabled());
    let eq = app.saved().equalizer;
    assert!(eq.enabled);
    assert_eq!((eq.gains_db[0], eq.gains_db[9]), (6, -4));
    // The main window's little equalizer steps a band, too.
    app.window.invoke_eq_step(0, -1);
    app.tick(600);
    assert_eq!(app.saved().equalizer.gains_db[0], 5);
    settings.invoke_eq_zero_all_clicked();
    app.tick(600);
    assert!(app.saved().equalizer.gains_db.iter().all(|&g| g == 0));
}

#[test]
fn playlists_are_made_switched_and_keep_their_songs() {
    let app = App::new();
    app.past_overlays();
    app.songs(&["a.wav", "b.wav"]);
    let names = |app: &App| app.window.get_playlist_choices().iter().map(|c| c.title.to_string()).collect::<Vec<_>>();
    let first = names(&app);
    app.window.invoke_new_playlist_clicked();
    app.wait_for("the new playlist", |app| names(app).len() == first.len() + 1 && app.playlist_len() == 0);
    // Back to the first: its songs are there.
    app.window.invoke_playlist_chosen(0);
    app.wait_for("the first playlist's songs", |app| app.playlist_len() == 2);
    // A song sent to a new playlist.
    app.window.invoke_send_to_new_playlist(0);
    app.wait_for("a third playlist", |app| names(app).len() == first.len() + 2);
    // The manager lists them all.
    app.window.invoke_playlist_manager_clicked();
    assert!(app.handles.playlist_manager_window.window().is_visible());
    assert_eq!(app.handles.playlist_manager_window.get_rows().row_count(), names(&app).len());
}

#[test]
fn properties_change_a_songs_title() {
    let app = App::new();
    app.past_overlays();
    app.songs(&["a.wav"]);
    app.window.invoke_row_properties_clicked(0);
    let properties = &app.handles.properties_window;
    assert!(properties.window().is_visible());
    let fields: Vec<_> = properties.get_fields().iter().collect();
    let title = fields.iter().position(|f| f.label == "Track Title").expect("a Track Title field");
    properties.invoke_field_edited(title as i32, "Morning".into());
    assert!(properties.get_dirty());
    properties.invoke_ok_clicked();
    app.wait_for("the new title in the playlist", |app| app.titles() == ["Morning"]);
    app.wait_for("the window to close", |app| !app.handles.properties_window.window().is_visible());
}

#[test]
fn lyrics_are_written_and_shown_in_time() {
    let app = App::new();
    app.past_overlays();
    let song = app.songs(&["a.wav"]).remove(0);
    let size = std::fs::metadata(&song).unwrap().len();
    app.window.invoke_row_clicked(0);
    app.wait_playing(true);
    app.wait_for("lyrics to be editable", |app| app.window.get_lyrics_editable());
    app.window.invoke_edit_lyrics_clicked();
    let editor = &app.handles.lyrics_editor_window;
    assert!(editor.window().is_visible());
    editor.set_text("[00:00.00]first line\n[00:20.00]second line".into());
    editor.invoke_ok_clicked();
    app.wait_for("the lyrics", |app| app.window.get_lyric_lines().row_count() == 2);
    assert!(app.window.get_lyrics_synced());
    // Kept in the song's own tags.
    app.wait_for("the tags written", |_| std::fs::metadata(&song).unwrap().len() > size);
}

#[test]
fn the_other_windows_open() {
    let app = App::new();
    app.past_overlays();
    app.window.invoke_statistics_clicked();
    assert!(app.handles.stats_window.window().is_visible());
    app.window.invoke_docs_clicked();
    assert!(app.handles.docs_window.window().is_visible());
    app.window.invoke_about_clicked();
    assert!(app.handles.about_window.window().is_visible());
    app.window.invoke_whats_new_clicked();
    assert_eq!(app.window.get_modal().as_str(), "whats-new");
    app.window.invoke_modal_closed("whats-new".into());
    app.window.invoke_welcome_clicked();
    assert_eq!(app.window.get_modal().as_str(), "welcome");
    app.window.invoke_modal_closed("welcome".into());
    app.window.invoke_review_year_chosen(2026);
    assert_eq!(app.window.get_modal().as_str(), "year-review");
}

#[test]
fn sharing_the_review_card_says_how_it_went() {
    let app = App::new();
    app.past_overlays();
    app.window.invoke_review_year_chosen(2026);
    assert_eq!(app.window.get_review_share_status().as_str(), "");
    // The tests' windows draw nothing, so there's no picture to take: it
    // says so, and the clipboard is never reached.
    app.window.invoke_review_shared("copy".into(), 10.0, 10.0, 300.0, 400.0);
    assert!(app.window.get_review_share_status().starts_with("Couldn't take the picture"));
    assert_eq!(app.window.get_modal().as_str(), "year-review");
    // The review shown again: from a clean slate.
    app.window.invoke_review_year_chosen(2026);
    assert_eq!(app.window.get_review_share_status().as_str(), "");
}

#[test]
fn the_review_card_goes_in_the_title_bar_when_there_is_one() {
    let app = App::new();
    app.past_overlays();
    app.window.invoke_panel_area_resized(1200.0, 700.0);
    app.tick(20);
    // The default layout has the title bar: the card goes there, and the
    // playback buttons keep their strip to themselves.
    assert!(app.panels().iter().any(|k| k == "now-playing"));
    assert!(app.window.get_now_playing_shown());
    // Taken out: the buttons' strip may hold it (when it has room).
    let title = app.panels().iter().position(|k| k == "now-playing").unwrap();
    app.window.invoke_layout_edit_toggled();
    app.window.invoke_panel_remove_clicked(title as i32);
    app.tick(20);
    assert!(!app.window.get_now_playing_shown());
    app.window.invoke_layout_reset_clicked();
    app.tick(20);
    assert!(app.window.get_now_playing_shown());
}

#[test]
fn the_layout_is_edited_and_reset() {
    let app = App::new();
    app.past_overlays();
    app.window.invoke_panel_area_resized(1200.0, 700.0);
    app.tick(20);
    let before = app.panels();
    app.window.invoke_layout_edit_toggled();
    assert!(app.window.get_layout_editing());
    let spectrum = before.iter().position(|k| k == "spectrum").unwrap();
    app.window.invoke_panel_remove_clicked(spectrum as i32);
    app.tick(20);
    assert!(!app.panels().iter().any(|k| k == "spectrum"));
    assert!(!app.saved().layout.contains(crate::layout::PanelKind::Spectrum));
    app.window.invoke_layout_reset_clicked();
    app.tick(20);
    assert_eq!(app.panels(), before);
    app.window.invoke_layout_edit_toggled();
    assert!(!app.window.get_layout_editing());
    assert_eq!(app.window.get_status_notice().as_str(), "Layout saved.");
    app.tick(4100);
    assert_eq!(app.window.get_status_notice().as_str(), "");
}

#[test]
fn short_notices_pass_over_a_held_one() {
    let app = App::new();
    app.past_overlays();
    let notice = crate::wiring::StatusNotice::new(&app.window);
    let shown = || app.window.get_status_notice().to_string();
    notice.hold("Editing");
    notice.show("Moved Playlist.");
    assert_eq!(shown(), "Moved Playlist.");
    app.tick(4100);
    assert_eq!(shown(), "Editing", "the held one comes back");
    // Another short one starts the time again.
    notice.show("One");
    app.tick(3000);
    notice.show("Two");
    app.tick(3000);
    assert_eq!(shown(), "Two");
    app.tick(1200);
    assert_eq!(shown(), "Editing");
    notice.release();
    assert_eq!(shown(), "");
}

#[test]
fn pretend_its_another_day_to_see_its_logo() {
    let app = App::new();
    app.past_overlays();
    let settings = &app.handles.settings_window;
    // Shown in debug builds (and the demo), as the tests are.
    assert!(settings.get_debug_tools());
    let days: Vec<String> = settings.get_pretend_days().iter().map(|d| d.to_string()).collect();
    assert_eq!(days[0], "Today");
    let christmas = days.iter().position(|d| d.ends_with("Christmas")).unwrap() as i32;
    settings.invoke_pretend_day_chosen(christmas);
    assert_eq!(settings.get_logo_occasion().as_str(), "Christmas");
    let ordinary = days.iter().position(|d| d.contains("ordinary")).unwrap() as i32;
    settings.invoke_pretend_day_chosen(ordinary);
    assert_eq!(settings.get_logo_occasion().as_str(), "");
    // Back to today: whatever today is.
    settings.invoke_pretend_day_chosen(0);
    let (month, day) = crate::holiday::today();
    let expected = crate::holiday::Occasion::on(month, day).map_or("", |o| o.label());
    assert_eq!(settings.get_logo_occasion().as_str(), expected);
}

/// Even loudness: per song unless chosen otherwise, kept across restarts;
/// a song without ReplayGain tags is measured before it plays, and the
/// measurement kept, so it's measured once.
#[test]
fn even_loudness_is_a_preference_and_measurements_are_kept() {
    let app = App::on_disk();
    app.past_overlays();
    let settings = &app.handles.settings_window;
    assert_eq!(settings.get_loudness_index(), 1, "per song by default");

    let song = app.dir.join("music").join("tone.wav");
    tone(&song, 3);
    app.open(&[&song]);
    app.wait_for("its loudness to be kept", |app| app.store.known_loudness().iter().any(|k| k.path == song));

    settings.invoke_loudness_chosen(0);
    // Not one of the choices: ignored.
    settings.invoke_loudness_chosen(7);
    settings.invoke_loudness_chosen(-1);
    app.tick(20);
    let app = app.restart();
    assert_eq!(app.handles.settings_window.get_loudness_index(), 0);
    assert_eq!(app.saved().loudness, engine::LoudnessMode::Off);
    assert!(app.store.known_loudness().iter().any(|k| k.path == song), "still kept");
}

/// Crossfade: on unless turned off, its switch, length and same-album box
/// kept across restarts, a length typed past the ends kept within them, and
/// the length kept while it's off.
#[test]
fn crossfade_is_a_preference_kept_across_restarts() {
    let app = App::on_disk();
    app.past_overlays();
    let settings = &app.handles.settings_window;
    assert!(settings.get_crossfade(), "on by default");
    assert_eq!(settings.get_crossfade_seconds(), 5);
    assert!(!settings.get_crossfade_within_albums());
    assert_eq!(settings.get_crossfade_max_seconds(), 12);

    // Turned off, and on again.
    settings.invoke_crossfade_toggled(false);
    assert!(!settings.get_crossfade());
    app.tick(20);
    assert!(!app.saved().crossfade);
    settings.invoke_crossfade_toggled(true);
    assert!(settings.get_crossfade());
    settings.invoke_crossfade_seconds_changed(40);
    assert_eq!(settings.get_crossfade_seconds(), 12, "the most offered");
    settings.invoke_crossfade_seconds_changed(-3);
    assert_eq!(settings.get_crossfade_seconds(), 1, "the least");
    settings.invoke_crossfade_seconds_changed(7);
    settings.invoke_crossfade_within_albums_toggled(true);
    app.tick(20);
    let app = app.restart();
    let settings = &app.handles.settings_window;
    assert!(settings.get_crossfade());
    assert_eq!(settings.get_crossfade_seconds(), 7);
    assert!(settings.get_crossfade_within_albums());

    // Off: the length is kept for next time.
    settings.invoke_crossfade_toggled(false);
    app.tick(20);
    let saved = app.saved();
    assert!(!saved.crossfade);
    assert_eq!(saved.crossfade_seconds, 7);
}

#[test]
fn the_engine_is_told_no_fade_while_crossfading_is_off() {
    let mut settings = crate::settings::Settings { crossfade: false, crossfade_seconds: 8, ..Default::default() };
    assert_eq!(crate::audio_output::crossfade_settings(&settings).fade_seconds(), None);
    settings.crossfade = true;
    assert_eq!(crate::audio_output::crossfade_settings(&settings).fade_seconds(), Some(8.0));
}

/// Last.fm in Preferences > Integrations: with no API account built in (as
/// in tests) it asks for one, keeps what's entered, says why connecting
/// failed (tests have no network), and an account connected before shows
/// as connected -- and Disconnect forgets it, not the app's own counts.
#[test]
fn lastfm_is_connected_from_preferences() {
    let app = App::new();
    let settings = &app.handles.settings_window;
    if crate::lastfm::has_built_in_account() {
        return;
    }
    assert!(!settings.get_lastfm_built_in_account());
    assert!(settings.get_lastfm_status().contains("without a Last.fm API account"), "{}", settings.get_lastfm_status());
    settings.invoke_lastfm_api_key_edited(" KEY ".into());
    settings.invoke_lastfm_api_secret_edited("SECRET".into());
    assert_eq!((app.saved().lastfm_api_key.as_str(), app.saved().lastfm_api_secret.as_str()), ("KEY", "SECRET"));
    assert_eq!(settings.get_lastfm_status().as_str(), "Not connected.");

    settings.invoke_lastfm_connect_clicked();
    assert!(settings.get_lastfm_connecting());
    app.wait_for("Last.fm's answer", |app| !app.handles.settings_window.get_lastfm_connecting());
    assert_eq!(settings.get_lastfm_status().as_str(), "Couldn't connect to Last.fm: no network in tests");
    assert!(!settings.get_lastfm_connected());

    let app = App::prepared(|_, store| {
        store.set_settings(&[
            ("lastfm_user", "listener".to_string()),
            ("lastfm_session", "SESSION".to_string()),
            ("lastfm_api_key", "KEY".to_string()),
            ("lastfm_api_secret", "SECRET".to_string()),
        ]);
    });
    let settings = &app.handles.settings_window;
    assert!(settings.get_lastfm_connected());
    assert_eq!(settings.get_lastfm_status().as_str(), "Connected as listener.");
    settings.invoke_lastfm_disconnect_clicked();
    assert!(!settings.get_lastfm_connected());
    assert!(app.saved().lastfm_session.is_empty() && app.saved().lastfm_user.is_empty());
    assert_eq!(app.saved().lastfm_api_key, "KEY", "the API account is kept");
}

/// Preferences > Integrations > Global hotkeys: a combination pressed in an
/// action's field is recorded, shown and kept; a letter on its own is
/// refused (it would be taken from every program); Backspace clears it.
#[test]
fn global_hotkeys_are_recorded_and_kept() {
    let app = App::new();
    let preferences = &app.handles.settings_window;
    let combo_of = |row: usize| preferences.get_hotkeys().row_data(row).unwrap().combo.to_string();
    assert_eq!(preferences.get_hotkeys().row_count(), crate::global_hotkeys::ACTIONS.len());
    assert_eq!(combo_of(0), "", "none at first");

    // Ctrl down first: still listening.
    assert!(!preferences.invoke_hotkey_pressed(0, "\u{0011}".into(), true, false, false, false));
    assert!(preferences.invoke_hotkey_pressed(0, "p".into(), true, true, false, false));
    assert_eq!(combo_of(0), "Ctrl+Alt+P");
    assert!(preferences.invoke_hotkey_pressed(2, "\u{F703}".into(), true, true, false, false));
    assert_eq!(app.saved().global_hotkeys, "play_pause=Ctrl+Alt+P;next=Ctrl+Alt+Right");

    assert!(!preferences.invoke_hotkey_pressed(1, "s".into(), false, false, false, false));
    assert!(preferences.get_hotkeys_note().contains("on its own"), "{}", preferences.get_hotkeys_note());
    assert_eq!(combo_of(1), "", "not taken");

    preferences.invoke_hotkey_cleared(0);
    assert_eq!(combo_of(0), "");
    assert_eq!(app.saved().global_hotkeys, "next=Ctrl+Alt+Right");
    assert_eq!(preferences.get_hotkeys_note().as_str(), "", "the refusal said once");
}
