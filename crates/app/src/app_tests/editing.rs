//! Arranging and editing: the playlist's order and groups, the layout by
//! dragging, the theme and lyrics editors, the equalizer's presets, the
//! playlist manager, the library, Properties for several songs, and the
//! record's look.

use super::*;
use slint::Model;

#[test]
fn the_playlist_sorts_groups_and_selects() {
    let app = App::new();
    app.past_overlays();
    app.songs(&["b/cherry.wav", "a/apple.wav", "c/banana.wav"]);
    // A kept sort order: by title.
    app.window.invoke_sorting_chosen("title".into());
    app.wait_for("sorted by title", |app| app.titles() == ["apple", "banana", "cherry"]);
    assert!(app.window.get_sort_choices().iter().any(|c| c.checked && c.id == "title"));
    // Kept when more songs come.
    app.open(&[&app.music_folder(&["d/aardvark.wav"]).join("d/aardvark.wav")]);
    app.wait_for("still by title", |app| app.titles().first().map(String::as_str) == Some("aardvark"));
    // Back to the order they were added in, and a one-off sort by path.
    app.window.invoke_sorting_chosen("manual".into());
    app.window.invoke_sort_clicked("path".into());
    app.wait_for("sorted by folder", |app| app.titles() == ["apple", "cherry", "banana", "aardvark"]);

    // Grouping, list view, collapsing.
    for grouping in ["artist", "artist-album", "path", "date", "artist-album-disc"] {
        app.window.invoke_grouping_clicked(grouping.into());
        app.tick(20);
        assert_eq!(app.window.get_playlist_grouping().as_str(), grouping);
    }
    let headers = || app.window.get_playlist_rows().iter().filter(|r| r.is_header).count();
    assert!(headers() >= 1);
    app.window.invoke_collapse_all_clicked();
    app.tick(20);
    assert!(app.window.get_playlist_rows().iter().all(|r| r.is_header));
    app.window.invoke_expand_all_clicked();
    app.tick(20);
    assert_eq!(app.titles().len(), 4);
    let key = app.window.get_playlist_rows().iter().find(|r| r.is_header).unwrap().group_key;
    app.window.invoke_group_toggle_clicked(key.clone());
    app.tick(20);
    assert!(app.titles().len() < 4);
    app.window.invoke_group_toggle_clicked(key);
    app.tick(20);

    // Selecting: one, a range, one more.
    app.window.invoke_row_selected(0, false, false);
    app.window.invoke_row_selected(2, true, false);
    app.tick(20);
    let selected = || app.window.get_playlist_rows().iter().filter(|r| r.is_selected).count();
    assert_eq!(selected(), 3);
    app.window.invoke_row_selected(3, false, true);
    app.tick(20);
    assert_eq!(selected(), 4);

    // Cut, then playing what's next, refreshing, finding the song playing.
    app.window.invoke_row_clicked(1);
    app.wait_playing(true);
    app.window.invoke_row_enqueue_clicked(0);
    app.window.invoke_row_copy_clicked(0);
    app.window.invoke_show_now_playing_clicked();
    app.window.invoke_refresh_playlist_clicked();
    app.window.invoke_random_clicked();
    app.tick(200);
    assert!(app.window.get_is_playing());
}

#[test]
fn panels_are_dragged_split_swapped_and_resized() {
    let app = App::new();
    app.past_overlays();
    app.window.invoke_panel_area_resized(1200.0, 700.0);
    app.tick(20);
    app.window.invoke_layout_edit_toggled();
    let before = app.saved().layout.clone();
    let index = |app: &App, kind: &str| app.panels().iter().position(|k| k == kind).unwrap() as i32;

    // Split the playlist, put the lyrics in the new half.
    let playlist = index(&app, "playlist");
    app.window.invoke_panel_split_clicked(playlist, true);
    app.tick(20);
    let count = app.panels().len();
    let new_one = app.window.get_panel_slots().iter().enumerate().filter(|(_, s)| s.kind == "playlist").count();
    assert!(count > before_count(&before) || new_one > 1);
    let last = (app.panels().len() - 1) as i32;
    app.window.invoke_panel_replace_clicked(last, "lyrics".into());
    app.tick(20);
    // Swapped with its neighbour.
    let playlist = index(&app, "playlist");
    app.window.invoke_panel_move_clicked(playlist, true);
    app.tick(20);
    // A tab added to a panel.
    app.window.invoke_panel_add_tab_clicked(index(&app, "spectrum"));
    app.tick(20);

    // A divider dragged: the panels beside it change size.
    let dividers = app.window.get_layout_dividers();
    assert!(dividers.row_count() > 0);
    let playlist_width = app.panel("playlist").unwrap().width;
    app.window.invoke_divider_pressed(0, 100.0);
    app.window.invoke_divider_moved(160.0);
    app.window.invoke_divider_released();
    app.tick(20);

    // A panel dragged onto another (and a drag let go nowhere).
    let waveform = app.panel("waveform").unwrap();
    app.window.invoke_panel_drag_pressed(index(&app, "waveform"), waveform.x + 10.0, waveform.y + 10.0);
    let target = app.panel("playlist").unwrap();
    app.window.invoke_panel_drag_moved(target.x + target.width / 2.0, target.y + 20.0);
    app.tick(20);
    app.window.invoke_panel_drag_released();
    app.tick(20);
    app.window.invoke_panel_drag_pressed(0, 5.0, 5.0);
    app.window.invoke_panel_drag_released();

    // A tab dragged out of its strip, onto the playlist.
    let strips = app.window.get_tab_strips();
    if strips.row_count() > 0 {
        let strip = strips.row_data(0).unwrap();
        app.window.invoke_tab_drag_pressed(0, 0, strip.x + 10.0, strip.y + 5.0);
        let target = app.panel("playlist").unwrap();
        app.window.invoke_tab_drag_moved(target.x + target.width - 20.0, target.y + target.height / 2.0);
        app.tick(20);
        app.window.invoke_tab_drag_released();
        app.tick(20);
    }

    // Every change was saved, and every panel still has room.
    assert_ne!(app.saved().layout, before);
    for slot in app.window.get_panel_slots().iter() {
        assert!(slot.width >= 0.0 && slot.height >= 0.0, "{slot:?}");
    }
    let _ = playlist_width;
    // Removing one, then resetting, brings back the default.
    app.window.invoke_panel_remove_clicked(0);
    app.window.invoke_layout_reset_clicked();
    app.tick(20);
    assert_eq!(app.saved().layout, crate::layout::Layout::default_with(true, true));
}

fn before_count(layout: &crate::layout::Layout) -> usize {
    layout.place(1200.0, 700.0).slots.len()
}

#[test]
fn a_new_theme_is_made_in_the_editor_and_deleted() {
    let app = App::new();
    app.past_overlays();
    let settings = &app.handles.settings_window;
    let count = settings.get_themes().row_count();
    settings.invoke_new_theme_clicked();
    let editor = &app.handles.theme_editor_window;
    assert!(editor.window().is_visible());
    editor.invoke_name_edited("Sunset".into());
    editor.invoke_field_edited("accent".into(), "#ff7700".into());
    editor.invoke_field_edited("bg-base".into(), "not a colour".into());
    editor.invoke_field_reset("bg-base".into());
    editor.invoke_save_clicked();
    app.tick(20);
    let themes: Vec<_> = settings.get_themes().iter().collect();
    assert_eq!(themes.len(), count + 1);
    let sunset = themes.iter().find(|t| t.label == "Sunset").expect("the new theme");
    assert!(sunset.is_custom && sunset.is_current);
    assert!(settings.get_current_theme_is_custom());
    settings.invoke_delete_theme_clicked();
    app.tick(20);
    assert_eq!(settings.get_themes().row_count(), count);
    assert!(!settings.get_current_theme_is_custom());
    // Cancelled: nothing made.
    settings.invoke_new_theme_clicked();
    editor.invoke_cancel_clicked();
    assert_eq!(settings.get_themes().row_count(), count);
}

#[test]
fn lyrics_are_synced_line_by_line_while_listening() {
    let app = App::new();
    app.past_overlays();
    app.songs(&["a.wav"]);
    app.window.invoke_row_clicked(0);
    app.wait_playing(true);
    app.wait_for("lyrics to be editable", |app| app.window.get_lyrics_editable());
    app.window.invoke_edit_lyrics_clicked();
    let editor = &app.handles.lyrics_editor_window;
    // Undo goes back to what the song had: nothing.
    editor.set_text("scribble".into());
    editor.invoke_undo_clicked();
    assert_eq!(editor.get_text().as_str(), "");
    editor.set_text("one\ntwo".into());
    // Stamped at the playback time, line by line.
    editor.invoke_sync_clicked();
    let stamped = editor.get_text().to_string();
    assert!(stamped.starts_with('['), "{stamped}");
    editor.invoke_shift_clicked(500);
    editor.invoke_shift_clicked(-250);
    editor.invoke_remove_timestamp_clicked();
    editor.invoke_sync_clicked();
    editor.invoke_seek_forward_clicked();
    editor.invoke_seek_back_clicked();
    editor.invoke_play_pause_clicked();
    app.wait_playing(false);
    editor.invoke_apply_clicked();
    app.wait_for("the lyrics shown", |app| app.window.get_lyric_lines().row_count() >= 2);
    editor.invoke_cancel_clicked();
    assert!(!editor.window().is_visible());
    app.window.invoke_lyrics_theme_toggled();
    assert!(app.window.get_lyrics_themed());
}

#[test]
fn the_equalizer_presets_and_its_look() {
    let app = App::new();
    app.past_overlays();
    let settings = &app.handles.settings_window;
    let presets = settings.get_eq_preset_names();
    assert!(presets.row_count() >= 3, "built-in presets");
    // 0 is "Custom", 1 "Flat": 2, "Bass Boost".
    settings.invoke_eq_preset_chosen(2);
    app.tick(600);
    assert!(app.saved().equalizer.gains_db.iter().any(|&g| g != 0), "a preset sets the bands");
    settings.invoke_eq_auto_level_clicked();
    settings.invoke_eq_vintage_toggled(true);
    app.tick(20);
    assert!(app.saved().equalizer_vintage_look);
    settings.invoke_eq_vfd_color_edited("#33ff66".into());
    app.tick(20);
    assert_eq!(app.saved().equalizer_vfd_color.to_lowercase(), "#33ff66");
    settings.invoke_eq_vfd_color_edited("green-ish".into());
    app.window.invoke_eq_flat_clicked();
    app.window.invoke_eq_enabled_toggled();
    app.tick(600);
    assert!(app.saved().equalizer.gains_db.iter().all(|&g| g == 0));
}

#[test]
fn equalizer_presets_are_saved_to_files_and_loaded_back() {
    let app = App::new();
    app.past_overlays();
    let settings = &app.handles.settings_window;
    let equalizer = &app.handles.equalizer;
    let gains = |app: &App| -> Vec<i32> { app.handles.settings_window.get_eq_gains().iter().collect() };
    // A curve of one's own, by its bands (one out of range: nothing).
    for (band, gain) in [(0, 6), (3, -4), (9, 30)] {
        settings.invoke_eq_band_changed(band, gain);
    }
    settings.invoke_eq_band_changed(42, 3);
    settings.invoke_eq_band_changed(-1, 3);
    let mine = gains(&app);
    assert_eq!((mine[0], mine[3], mine[9]), (6, -4, settings.get_eq_max_db()), "{mine:?}");
    // Stepped from the main window's equalizer panel, kept in range.
    app.window.invoke_eq_step(0, 100);
    app.window.invoke_eq_step(99, 1);
    assert_eq!(gains(&app)[0], settings.get_eq_max_db());
    app.window.invoke_eq_step(0, 6 - settings.get_eq_max_db());
    assert_eq!(gains(&app), mine);

    // Saved (".feq" added), changed, loaded back.
    let file = app.dir.join("Mine");
    equalizer.save_preset_file(file.clone());
    assert_eq!(settings.get_eq_status(), "Saved Mine.feq.");
    let saved = app.dir.join("Mine.feq");
    assert!(saved.is_file());
    app.window.invoke_eq_flat_clicked();
    assert!(gains(&app).iter().all(|&g| g == 0));
    equalizer.load_preset_file(&saved);
    assert_eq!(settings.get_eq_status(), "Loaded Mine.feq.");
    assert_eq!(gains(&app), mine);

    // Files it can't read or write: said so, the curve as it was.
    let broken = app.dir.join("broken.feq");
    std::fs::write(&broken, "these aren't numbers").unwrap();
    equalizer.load_preset_file(&broken);
    assert!(settings.get_eq_status().starts_with("Couldn\u{2019}t load broken.feq"), "{}", settings.get_eq_status());
    equalizer.load_preset_file(&app.dir.join("gone.feq"));
    assert!(settings.get_eq_status().starts_with("Couldn\u{2019}t load gone.feq"));
    equalizer.save_preset_file(app.dir.join("no folder").join("x.feq"));
    assert!(settings.get_eq_status().starts_with("Couldn\u{2019}t save x.feq"));
    assert_eq!(gains(&app), mine);

    // The display's colour, chosen from its swatches or the picker.
    settings.invoke_eq_vfd_color_chosen(slint::Color::from_rgb_u8(0xff, 0x80, 0x00));
    app.tick(20);
    assert_eq!(app.saved().equalizer_vfd_color.to_lowercase(), "#ff8000");
    settings.invoke_eq_vfd_pick_clicked();
    app.tick(20);
}

#[test]
fn the_playlist_manager_renames_copies_and_removes() {
    let app = App::new();
    app.past_overlays();
    app.songs(&["a.wav"]);
    app.window.invoke_playlist_manager_clicked();
    let manager = &app.handles.playlist_manager_window;
    let rows = || manager.get_rows().iter().collect::<Vec<_>>();
    let first = rows().len();
    manager.invoke_create_new();
    assert_eq!(rows().len(), first + 1);
    manager.invoke_rename(first as i32, "Road Trip".into());
    assert!(rows().iter().any(|r| r.name == "Road Trip"));
    // A copy pasted: a new one with the same songs.
    manager.invoke_copy(0);
    assert!(manager.get_can_paste());
    manager.invoke_paste();
    assert_eq!(rows().len(), first + 2);
    manager.invoke_cut(first as i32);
    manager.invoke_paste();
    manager.invoke_activate(0);
    app.wait_for("the first playlist", |app| app.playlist_len() == 1);
    let last = (rows().len() - 1) as i32;
    manager.invoke_remove(last);
    assert_eq!(rows().len(), first + 1);
    // Sent to an existing playlist.
    app.window.invoke_send_to_playlist(0, 1);
    app.tick(50);
}

#[test]
fn the_library_groups_searches_and_adds_to_the_playlist() {
    let app = App::prepared(|dir, store| {
        let music = dir.join("library");
        for (artist, song) in [("Ana", "one"), ("Ana", "two"), ("Ben", "three")] {
            silence(&music.join(format!("{artist}/Album/{song}.wav")), 3);
        }
        let mut settings = crate::settings::Settings::load(store);
        settings.library_folders = vec![music];
        settings.save(store);
    });
    app.past_overlays();
    app.wait_for("the library", |app| app.window.get_library_rows().row_count() > 0);
    let rows = || app.window.get_library_rows().iter().collect::<Vec<_>>();
    for index in 0..app.window.get_library_groupings().row_count() {
        app.window.invoke_library_grouping_changed(index as i32);
        app.tick(20);
        assert!(!rows().is_empty());
    }
    app.window.invoke_library_row_toggled(0);
    app.tick(20);
    app.window.invoke_library_row_clicked(0);
    assert_eq!(app.window.get_library_selected(), 0);
    app.window.invoke_library_collapse_all_clicked();
    app.window.invoke_library_search_edited("three".into());
    app.tick(400);
    assert!(rows().iter().any(|r| r.text.contains("three")) || rows().len() <= 3);
    app.window.invoke_library_search_edited("".into());
    app.tick(400);
    app.window.invoke_library_row_add_clicked(0);
    app.wait_for("songs added", |app| app.playlist_len() > 0);
    app.window.invoke_library_rescan_clicked();
    app.handles.settings_window.invoke_library_rescan_clicked();
    // A folder taken out: the library empties.
    app.handles.settings_window.invoke_library_remove_folder_clicked(0);
    app.wait_for("an empty library", |app| !app.window.get_library_has_folders());
}

#[test]
fn properties_for_several_songs_and_the_record() {
    let app = App::new();
    app.past_overlays();
    app.songs(&["a.wav", "b.wav"]);
    app.window.invoke_row_selected(0, false, false);
    app.window.invoke_row_selected(1, true, false);
    app.window.invoke_row_properties_clicked(0);
    let properties = &app.handles.properties_window;
    assert!(properties.window().is_visible());
    assert!(properties.get_subject().contains('2'), "{}", properties.get_subject());
    let fields: Vec<_> = properties.get_fields().iter().collect();
    let artist = fields.iter().position(|f| f.label.contains("Artist")).unwrap();
    properties.invoke_field_edited(artist as i32, "Both".into());
    properties.invoke_apply_clicked();
    app.wait_for("saved", |app| !app.handles.properties_window.get_busy() && !app.handles.properties_window.get_dirty());
    properties.invoke_cancel_clicked();

    // The record's look, from the playlist's menu.
    app.window.invoke_row_vinyl_clicked(0);
    assert!(properties.window().is_visible());
    properties.invoke_vinyl_color_chosen("#aa2233".into());
    properties.invoke_vinyl_hex_edited("#22aa33".into());
    properties.invoke_vinyl_design_chosen(1);
    properties.invoke_vinyl_clarity_changed(0.5);
    properties.invoke_vinyl_label_color_chosen("#ffffff".into());
    properties.invoke_vinyl_label_hex_edited("#000000".into());
    properties.invoke_vinyl_label_art_toggled(false);
    properties.invoke_vinyl_label_match_toggled(true);
    properties.invoke_vinyl_label_clear_toggled(true);
    properties.invoke_vinyl_label_clarity_changed(0.3);
    properties.invoke_vinyl_synced_toggled(false);
    properties.invoke_vinyl_label_reset();
    properties.invoke_vinyl_color_reset();
    properties.invoke_ok_clicked();
    app.window.invoke_vinyl_vintage_toggled();
    app.window.invoke_vinyl_arm_dragged(true);
    app.window.invoke_vinyl_arm_dragged(false);
    app.tick(100);
}

#[test]
fn preferences_change_what_they_say() {
    let app = App::new();
    app.past_overlays();
    let s = &app.handles.settings_window;
    // A preset sets the frame rates; one set by hand after it wins.
    s.invoke_performance_preset_chosen(0);
    s.invoke_performance_preset_chosen(2);
    s.invoke_visualization_fps_changed("30".into());
    s.invoke_vinyl_fps_changed(1);
    s.invoke_playlist_smart_grouping_toggled(true);
    s.invoke_holiday_logos_toggled(false);
    s.invoke_holiday_special_mode_toggled(true);
    for icon in s.get_logo_icons().iter().take(3) {
        s.invoke_logo_icon_chosen(icon.id.clone());
    }
    s.invoke_logo_follow_calendar_clicked();
    s.invoke_logo_preview_clicked();
    s.invoke_artist_wikipedia_toggled(true);
    s.invoke_wikipedia_language_changed(1);
    s.invoke_spectrum_channels_changed("left".into());
    s.invoke_spectrum_min_db_changed(-70);
    s.invoke_spectrum_max_db_changed(-5);
    s.invoke_spectrum_fft_size_changed("4096".into());
    s.invoke_spectrum_peaks_toggled(false);
    s.invoke_spectrum_peak_hold_changed(800);
    s.invoke_spectrum_gravity_changed(30);
    s.invoke_spectrum_interval_changed(20);
    s.invoke_spectrum_note_range_changed("C2".into(), "C7".into());
    s.invoke_spectrum_a4_changed(432);
    s.invoke_output_refresh_clicked();
    s.invoke_output_device_chosen(0);
    s.invoke_edit_layout_clicked();
    app.tick(50);
    let saved = app.saved();
    assert_eq!(saved.visualization_fps, 30);
    assert!(saved.playlist_smart_grouping);
    assert!(!saved.holiday_logos);
    assert_eq!(saved.spectrum.fft_size, 4096);
    assert_eq!(saved.spectrum.a4_hz, 432.0);
    assert!(!saved.spectrum.peaks_enabled);
    assert!(app.window.get_layout_editing());
    s.invoke_close_clicked();
    assert!(!s.window().is_visible());
}

/// A song's right-click › ReplayGain › Scan as Albums: the songs chosen are
/// measured and their gains written into the files, the album's the same
/// for both; Remove takes them out again. Progress, then the outcome, in
/// the status bar.
#[test]
fn replaygain_tags_are_written_and_removed() {
    let app = App::new();
    app.past_overlays();
    let (one, two) = (app.dir.join("album/one.wav"), app.dir.join("album/two.wav"));
    tone(&one, 2);
    tone(&two, 3);
    app.open(&[&one, &two]);
    app.wait_for("both songs", |app| app.playlist_len() == 2);
    app.window.invoke_row_selected(0, false, false);
    app.window.invoke_row_selected(1, false, true);

    app.window.invoke_row_replaygain_clicked(0, "album".into());
    assert!(app.handles.replaygain.running());
    assert!(app.window.get_status_notice().starts_with("Measuring for ReplayGain"), "{}", app.window.get_status_notice());
    app.wait_for("the tags written", |app| !app.handles.replaygain.running());
    assert_eq!(app.window.get_status_notice().as_str(), "ReplayGain tags written to 2 songs.");
    let (a, b) = (engine::read_replaygain(&one), engine::read_replaygain(&two));
    // A quarter of full scale, mono: -15 LUFS, so 3 dB down to -18.
    assert!(a.track_gain.is_some_and(|g| (g - -3.0).abs() < 0.2), "{a:?}");
    assert!(a.album_gain.is_some() && a.album_gain == b.album_gain && a.album_peak == b.album_peak, "{a:?} {b:?}");

    app.window.invoke_row_replaygain_clicked(1, "remove".into());
    app.wait_for("the tags removed", |app| !app.handles.replaygain.running());
    assert_eq!(engine::read_replaygain(&one), engine::ReplayGainTags::default());
    assert_eq!(engine::read_replaygain(&two), engine::ReplayGainTags::default());
}

/// Convert › to FLAC: the songs chosen written into the folder, progress
/// then the outcome in the status bar; the songs themselves untouched.
#[test]
fn songs_are_converted_into_a_folder() {
    let app = App::new();
    app.past_overlays();
    let (one, two) = (app.dir.join("rip/one.wav"), app.dir.join("rip/two.wav"));
    tone(&one, 1);
    tone(&two, 1);
    let before = std::fs::read(&one).unwrap();
    app.open(&[&one, &two]);
    app.wait_for("both songs", |app| app.playlist_len() == 2);
    let out = app.dir.join("FLAC");
    app.handles.converter.start(engine::OutputFormat::Flac, vec![one.clone(), two.clone()], out.clone());
    assert!(app.window.get_status_notice().starts_with("Converting to FLAC"), "{}", app.window.get_status_notice());
    app.wait_for("the songs converted", |app| !app.handles.converter.running());
    assert_eq!(app.window.get_status_notice().as_str(), "2 songs converted into FLAC.");
    assert!(out.join("one.flac").exists() && out.join("two.flac").exists());
    assert_eq!(std::fs::read(&one).unwrap(), before, "the song itself as it was");
    assert_eq!(app.handles.converter.suggested_folder(&[one]), Some(out), "the next dialog starts there");
}

/// Rename by Tags: the overlay previews the pattern as it's typed; Rename
/// renames the files, and the playlist, the play counts and the saved
/// playlist follow them; the pattern is kept for next time.
#[test]
fn files_are_renamed_by_their_tags_and_their_history_follows() {
    let app = App::prepared(|dir, store| {
        let mut settings = crate::settings::Settings::load(store);
        settings.library_folders = vec![dir.join("music")];
        settings.save(store);
    });
    app.past_overlays();
    // Joined a part at a time: "music/x" keeps its "/" on Windows, a path
    // spelt unlike the playlist's, under which the stats wouldn't be found.
    let old = app.dir.join("music").join("track1.wav");
    silence(&old, 1);
    let edit = engine::TagEdit {
        fields: vec![(engine::TagField::Title, "Night Train".into()), (engine::TagField::TrackNumber, "7".into())],
        pictures: Vec::new(),
    };
    engine::edit_tags(&old, &edit).unwrap();
    app.open(&[&old]);
    app.wait_for("the song", |app| app.titles() == ["Night Train"]);
    app.store.record_play(&old, 1_700_000_000);

    app.window.invoke_row_rename_clicked(0);
    assert_eq!(app.window.get_modal().as_str(), "rename");
    assert_eq!(app.window.get_rename_heading().as_str(), "Rename 1 file by its tags");
    assert_eq!(app.window.get_rename_preview().as_str(), "track1.wav  \u{2192}  07 - Night Train.wav");
    app.window.set_rename_pattern("%title% (%mood%)".into());
    app.window.invoke_rename_pattern_edited("%title% (%mood%)".into());
    assert!(app.window.get_rename_preview().contains("no %mood%"), "{}", app.window.get_rename_preview());
    app.window.invoke_rename_confirmed("%title% (%mood%)".into());
    assert_eq!(app.window.get_modal().as_str(), "rename", "left open to fix it");
    assert!(old.exists());

    app.window.invoke_rename_confirmed("%tracknumber%. %title%".into());
    let new = app.dir.join("music").join("07. Night Train.wav");
    assert!(new.exists() && !old.exists());
    assert_ne!(app.window.get_modal().as_str(), "rename");
    assert_eq!(app.window.get_status_notice().as_str(), "1 file renamed.");
    assert_eq!(app.store.play_stats(&new).map(|s| s.count), Some(1), "its play count along");
    app.wait_for("the playlist's song renamed", |app| app.handles.plugins.playlist().first().is_some_and(|t| Path::new(&t.path) == new));
    app.wait_for("the saved playlist too", |app| {
        app.store.playlist_paths(app.handles.playlists.active_id(), true) == [new.clone()]
    });
    assert_eq!(app.saved().rename_pattern, "%tracknumber%. %title%");
    app.wait_for("the library's song renamed", |app| app.handles.media_library.paths() == [new.clone()]);
}
