//! Playlist files (File > Import Playlist / Export Playlist): another
//! player's M3U or PLS made a playlist, and a playlist saved as one -- read
//! back as the same songs.

use super::*;
use slint::Model;
use crate::playlists::{export, export_entries, export_file_name};

fn track(path: &Path) -> engine::Track {
    engine::Track { path: path.to_path_buf(), metadata: engine::load_metadata(path) }
}

/// The playlist menu's names.
fn playlist_names(app: &App) -> Vec<String> {
    app.store.playlists().into_iter().map(|p| p.name).collect()
}

#[test]
fn an_imported_file_becomes_a_playlist_named_after_it() {
    let app = App::new();
    app.past_overlays();
    let folder = app.music_folder(&["a.wav", "b.wav"]);
    // A CUE album beside them, listed by its sheet.
    tone(&folder.join("live.wav"), 3);
    std::fs::write(
        folder.join("live.cue"),
        "FILE \"live.wav\" WAVE\nTRACK 01 AUDIO\n  TITLE \"Intro\"\n  INDEX 01 00:00:00\nTRACK 02 AUDIO\n  TITLE \"Outro\"\n  INDEX 01 00:01:00\n",
    )
    .unwrap();
    std::fs::write(folder.join("notes.txt"), "not a song").unwrap();
    let file = folder.join("Road Trip.m3u");
    std::fs::write(
        &file,
        "#EXTM3U\n#EXTINF:30,Someone - B\nb.wav\ngone.wav\nhttp://radio.example/live\nlive.cue\nnotes.txt\na.wav\n",
    )
    .unwrap();

    let said = app.handles.playlists.import(&file).unwrap();
    assert_eq!(said, "Imported \u{201c}Road Trip\u{201d}: 4 songs (2 not found, 1 web stream left out)");
    app.wait_for("the imported songs", |app| app.playlist_len() == 4);
    assert_eq!(app.titles(), ["b", "Intro", "Outro", "a"]);
    assert_eq!(app.window.get_playlist_name().as_str(), "Road Trip");

    // Again: a second playlist beside the first.
    app.handles.playlists.import(&file).unwrap();
    assert_eq!(playlist_names(&app).iter().filter(|n| n.starts_with("Road Trip")).count(), 2);
    assert!(playlist_names(&app).contains(&"Road Trip 2".to_string()));
}

#[test]
fn a_file_with_nothing_found_makes_no_playlist() {
    let app = App::new();
    app.past_overlays();
    let before = playlist_names(&app);
    let empty = app.dir.join("empty.m3u8");
    std::fs::write(&empty, "#EXTM3U\n").unwrap();
    assert_eq!(app.handles.playlists.import(&empty).unwrap_err(), "\u{201c}empty\u{201d} lists no songs.");
    let gone = app.dir.join("gone.pls");
    std::fs::write(&gone, "[playlist]\nFile1=/nowhere/a.flac\nNumberOfEntries=1\n").unwrap();
    assert_eq!(app.handles.playlists.import(&gone).unwrap_err(), "None of the songs \u{201c}gone\u{201d} lists were found.");
    assert!(app.handles.playlists.import(&app.dir.join("missing.m3u")).unwrap_err().contains("Couldn't open"));
    assert_eq!(playlist_names(&app), before);
}

#[test]
fn an_exported_playlist_is_read_back_as_the_same_songs() {
    let app = App::new();
    let folder = app.music_folder(&["one.wav", "two.wav"]);
    let tracks: Vec<_> = ["one.wav", "two.wav"].iter().map(|n| track(&folder.join(n))).collect();

    // No extension given: an M3U8.
    let said = export(&folder.join("Mix"), &tracks).unwrap();
    assert_eq!(said, "Saved \u{201c}Mix.m3u8\u{201d}: 2 songs");
    let text = std::fs::read_to_string(folder.join("Mix.m3u8")).unwrap();
    assert_eq!(text, "#EXTM3U\n#EXTINF:30,one\none.wav\n#EXTINF:30,two\ntwo.wav\n", "beside the songs: relative");
    export(&folder.join("Mix.pls"), &tracks).unwrap();
    for name in ["Mix.m3u8", "Mix.pls"] {
        let back = engine::read_playlist_file(&folder.join(name)).unwrap();
        assert_eq!(back.paths, tracks.iter().map(|t| t.path.clone()).collect::<Vec<_>>(), "{name}");
    }

    // And imported again: the same songs, as a playlist.
    app.past_overlays();
    app.handles.playlists.import(&folder.join("Mix.m3u8")).unwrap();
    app.wait_for("the songs back", |app| app.playlist_len() == 2);
    assert_eq!(app.titles(), ["one", "two"]);

    assert_eq!(export(&folder.join("x.m3u"), &[]).unwrap_err(), "Nothing to export: the playlist is empty.");
}

#[test]
fn exported_songs_carry_artist_title_and_length() {
    let mut song = engine::Track { path: PathBuf::from("/m/a.flac"), metadata: Default::default() };
    song.metadata.title = "Night Train".into();
    song.metadata.album_artist = "Mira Vale".into();
    song.metadata.duration = std::time::Duration::from_millis(125_600);
    let mut untitled = engine::Track { path: PathBuf::from("/m/b.flac"), metadata: Default::default() };
    untitled.metadata.artist = "Someone".into();
    let entries = export_entries(&[song, untitled]);
    assert_eq!(entries[0].title, "Mira Vale - Night Train", "the album artist when there's no artist");
    assert_eq!(entries[0].seconds, Some(126));
    assert_eq!(entries[1].title, "", "no title: nothing made up");
    assert_eq!(entries[1].seconds, None);

    assert_eq!(export_file_name("Road Trip"), "Road Trip.m3u8");
    assert_eq!(export_file_name("AC/DC: Best?"), "AC-DC- Best-.m3u8");
    assert_eq!(export_file_name(" .. "), "Playlist.m3u8");
}

/// File > New Auto-Playlist: a playlist that's a search of the media
/// library, changed in the Playlist Manager; one that can't be understood
/// is said and changes nothing.
#[test]
fn an_auto_playlist_is_a_search_of_the_library() {
    let app = App::new();
    app.past_overlays();
    let folder = app.dir.join("music");
    let song = |name: &str, genre: &str, year: &str| {
        let path = folder.join(name);
        silence(&path, 1);
        crate::media_library::LibraryTrack {
            path,
            modified: 0,
            size: 0,
            tags: engine::LibraryTags {
                title: name.into(),
                artist: "Someone".into(),
                album_artist: String::new(),
                album: genre.into(),
                track_number: Some(1),
                disc_number: None,
                date: year.into(),
                genre: genre.into(),
                duration: std::time::Duration::from_secs(1),
            },
        }
    };
    let songs = [song("a.wav", "Jazz", "1959"), song("b.wav", "Jazz", "2004"), song("c.wav", "Rock", "1971")];
    app.store.update_library(&songs, &[]);

    app.window.invoke_new_auto_playlist_clicked();
    let manager = &app.handles.playlist_manager_window;
    assert!(manager.window().is_visible(), "opened to change its search");
    let selected = manager.get_selected();
    let row = manager.get_rows().row_data(selected as usize).unwrap();
    assert!(row.auto && row.query == crate::auto_playlist::DEFAULT_QUERY, "{row:?}");
    assert_eq!(app.window.get_playlist_name().as_str(), "Most Played");
    // Nothing played yet: the most played are none.
    assert!(manager.get_query_status().contains("no songs"), "{}", manager.get_query_status());

    manager.invoke_query_edited(selected, "genre:jazz year<2000".into());
    assert_eq!(manager.get_query_status().as_str(), "Finds 1 song.");
    app.wait_for("the song found", |app| app.titles() == ["a"]);
    manager.invoke_query_edited(selected, "-rock sort:-year".into());
    app.wait_for("both jazz songs, newest first", |app| app.titles() == ["b", "a"]);

    // Not understood: said, and the search stays as it was.
    manager.invoke_query_edited(selected, "yeer>2000".into());
    assert!(manager.get_query_status().contains("yeer"), "{}", manager.get_query_status());
    assert_eq!(manager.get_rows().row_data(selected as usize).unwrap().query.as_str(), "-rock sort:-year");

    // Found anew when shown again, with the library's songs then.
    app.store.update_library(&[song("d.wav", "Jazz", "2020")], &[]);
    app.window.invoke_new_playlist_clicked();
    app.handles.playlists.activate(app.store.playlists().iter().find(|p| p.query.is_some()).unwrap().id);
    app.wait_for("the new song too", |app| app.titles() == ["d", "b", "a"]);

    // A library change that finds the same songs (tags written, a song it
    // leaves out) leaves the playlist and the queue be; one that finds
    // another song makes it anew.
    manager.invoke_query_edited(selected, "-rock sort:random".into());
    app.wait_for("the jazz songs in some order", |app| app.titles().len() == 3);
    app.window.invoke_row_enqueue_clicked(2);
    app.wait_for("a queued", |app| app.window.get_queue_queued().row_count() == 1);
    app.store.update_library(&[song("e.wav", "Rock", "1980")], &[]);
    app.handles.playlists.library_changed();
    app.tick(500);
    assert_eq!(app.window.get_queue_queued().row_count(), 1, "the queue kept");
    app.store.update_library(&[song("f.wav", "Jazz", "2021")], &[]);
    app.handles.playlists.library_changed();
    app.wait_for("the new jazz song", |app| app.titles().len() == 4 && app.titles().contains(&"f".to_string()));
}
