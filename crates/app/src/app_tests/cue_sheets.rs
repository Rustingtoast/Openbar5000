//! Albums ripped as one file with a CUE sheet, in the app: opened as their
//! songs, kept in the playlist across a restart, their lyrics in `.lrc`
//! files, and their tags edited into their sheets from Properties.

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

    // Its lyrics: written in a file of its own, `live.02.lrc`.
    app.window.invoke_row_clicked(1);
    app.wait_for("the song to play", |app| app.window.get_track_title().as_str() == "The Hit");
    app.wait_for("lyrics to be editable", |app| app.window.get_lyrics_editable());
    app.window.invoke_edit_lyrics_clicked();
    let editor = &app.handles.lyrics_editor_window;
    editor.set_text("[00:00.10]la la\n[00:00.50]la".into());
    editor.invoke_apply_clicked();
    let lrc = sheet.with_file_name("live.02.lrc");
    app.wait_for("the .lrc saved", |_| std::fs::read_to_string(&lrc).is_ok_and(|text| text.contains("la la")));
    app.wait_for("the lyrics shown", |app| app.window.get_lyric_lines().row_count() == 2);
    editor.invoke_cancel_clicked();

    app.tick(500);
    let app = app.restart();
    app.wait_for("the playlist back", |app| app.playlist_len() == 3);
    assert_eq!(app.titles(), ["Intro", "The Hit", "Encore"]);
}

#[test]
fn a_cue_songs_tags_are_edited_into_its_sheet() {
    let app = App::new();
    app.past_overlays();
    let sheet = album(&app);
    app.open(&[&sheet]);
    app.window.invoke_row_properties_clicked(1);
    let properties = &app.handles.properties_window;
    assert!(properties.window().is_visible());
    assert_eq!(properties.get_tags_locked().as_str(), "");
    assert!(properties.get_artwork_locked().contains("CUE sheet"), "{}", properties.get_artwork_locked());
    let fields: Vec<_> = properties.get_fields().iter().collect();
    let index = |label: &str| fields.iter().position(|f| f.label == label).unwrap() as i32;
    let value = |label: &str| fields.iter().find(|f| f.label == label).map(|f| f.value.to_string()).unwrap_or_default();
    assert_eq!(value("Track Title"), "The Hit");
    assert_eq!(value("Album Title"), "Live Album");
    assert_eq!(value("Album Artist"), "The Band");

    // Its artwork is the album file's: not changed here.
    properties.invoke_artwork_remove(0);
    assert!(!properties.get_dirty());
    // Its title and genre: saved into the sheet, shown in the playlist.
    properties.invoke_field_edited(index("Track Title"), "The Big Hit".into());
    properties.invoke_field_edited(index("Genre"), "Live".into());
    properties.invoke_apply_clicked();
    app.wait_for("saved", |app| !app.handles.properties_window.get_busy() && !app.handles.properties_window.get_dirty());
    let text = std::fs::read_to_string(&sheet).unwrap();
    assert!(text.contains("TITLE \"The Big Hit\"") && text.contains("REM GENRE \"Live\""), "{text}");
    app.wait_for("the new title", |app| app.titles().get(1).map(String::as_str) == Some("The Big Hit"));
    assert_eq!(app.titles()[2], "Encore", "the other songs untouched");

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
