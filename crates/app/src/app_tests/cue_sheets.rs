//! Albums ripped as one file with a CUE sheet, in the app: opened as their
//! songs, kept in the playlist across a restart, and shown -- not edited --
//! in Properties.

use super::*;
use slint::Model;

/// An album in the music folder: one WAV of three songs, a second each,
/// and its sheet. Returns the sheet.
fn album(app: &App) -> PathBuf {
    let folder = app.dir.join("music").join("Live Album");
    let audio = folder.join("live.wav");
    tone(&audio, 3);
    let sheet = folder.join("live.cue");
    std::fs::write(
        &sheet,
        "PERFORMER \"The Band\"\nTITLE \"Live Album\"\nREM DATE 1999\nFILE \"live.wav\" WAVE\n\
         TRACK 01 AUDIO\n  TITLE \"Intro\"\n  INDEX 01 00:00:00\n\
         TRACK 02 AUDIO\n  TITLE \"The Hit\"\n  INDEX 01 00:01:00\n\
         TRACK 03 AUDIO\n  TITLE \"Encore\"\n  INDEX 01 00:02:00\n",
    )
    .unwrap();
    sheet
}

#[test]
fn a_sheet_opens_as_its_songs_and_is_kept_across_a_restart() {
    let app = App::on_disk();
    app.past_overlays();
    let sheet = album(&app);
    app.open(&[&sheet]);
    assert_eq!(app.titles(), ["Intro", "The Hit", "Encore"]);
    let paths: Vec<PathBuf> = app.handles.plugins.playlist().iter().map(|t| PathBuf::from(&t.path)).collect();
    assert_eq!(paths, (1..=3).map(|n| engine::cue_track_path(&sheet, n)).collect::<Vec<_>>());
    // The album's header, from the sheet.
    let header = app.window.get_playlist_rows().iter().find(|r| r.is_header).expect("an album header");
    assert_eq!(header.group_title.as_str(), "The Band");
    assert!(header.group_subtitle.contains("Live Album"), "{}", header.group_subtitle);

    // Lyrics can't be added to it: they'd go in the album's one file.
    app.window.invoke_row_clicked(1);
    app.wait_for("the song to play", |app| app.window.get_track_title().as_str() == "The Hit");
    assert!(!app.window.get_lyrics_editable());

    app.tick(500);
    let app = app.restart();
    app.wait_for("the playlist back", |app| app.playlist_len() == 3);
    assert_eq!(app.titles(), ["Intro", "The Hit", "Encore"]);
}

#[test]
fn a_cue_songs_properties_are_shown_but_not_edited() {
    let app = App::new();
    app.past_overlays();
    let sheet = album(&app);
    app.open(&[&sheet]);
    app.window.invoke_row_properties_clicked(1);
    let properties = &app.handles.properties_window;
    assert!(properties.window().is_visible());
    assert!(properties.get_tags_locked().contains("CUE sheet"), "{}", properties.get_tags_locked());
    let fields: Vec<_> = properties.get_fields().iter().collect();
    let value = |label: &str| fields.iter().find(|f| f.label == label).map(|f| f.value.to_string()).unwrap_or_default();
    assert_eq!(value("Track Title"), "The Hit");
    assert_eq!(value("Album Title"), "Live Album");
    assert_eq!(value("Album Artist"), "The Band");

    // Edits are refused: nothing to save.
    properties.invoke_field_edited(1, "Changed".into());
    assert!(!properties.get_dirty());
    properties.invoke_artwork_remove(0);
    assert!(!properties.get_dirty());

    // Details: the audio file it's in, and the sheet.
    let details: Vec<_> = properties.get_details().iter().collect();
    let detail = |label: &str| details.iter().find(|d| d.label == label).map(|d| d.value.to_string()).unwrap_or_default();
    assert_eq!(detail("File name"), "live.wav");
    assert_eq!(detail("CUE sheet"), sheet.display().to_string());
    assert_eq!(detail("Track"), "2");

    // A plain song after it: editable again.
    let plain = app.dir.join("music").join("plain.wav");
    tone(&plain, 2);
    app.open(&[&plain]);
    app.window.invoke_row_properties_clicked(3);
    assert_eq!(properties.get_tags_locked().as_str(), "");
}
