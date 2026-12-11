//! CUE sheets through the engine's public API: found in folders, opened as
//! their songs, read (tags, details, the waveform, loudness) and played --
//! each song just its part of the album's one audio file.

use engine::{
    compute_peaks, cue_track_path, edit_tags, load_metadata, measure_loudness, probe_audio_info, read_details,
    read_library_tags, read_lyrics, read_tag_fields, scan_audio_files, track_exists, write_lyrics, EngineCommand,
    EngineEvent, FileStamp, PlaybackEngine, TagEdit, TagField,
};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

/// A folder of its own for `test`, emptied.
fn scratch(test: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("openbar5000-cue-it-{test}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

const RATE: u32 = 8000;
/// Each song's length, in seconds, and level (full scale 1.0). A sheet's
/// times are in 75ths of a second: 1.52 s is 1 s and 39/75.
const SONGS: [(f32, f32); 3] = [(1.52, 0.1), (1.48, 0.2), (2.0, 0.4)];

/// A mono 16-bit WAV holding the songs one after another.
fn album_audio(path: &Path) {
    let mut data = Vec::new();
    for (seconds, level) in SONGS {
        for _ in 0..(RATE as f32 * seconds) as u32 {
            data.extend_from_slice(&((level * i16::MAX as f32) as i16).to_le_bytes());
        }
    }
    let mut bytes = b"RIFF".to_vec();
    bytes.extend_from_slice(&(36 + data.len() as u32).to_le_bytes());
    bytes.extend_from_slice(b"WAVEfmt ");
    bytes.extend_from_slice(&16u32.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&RATE.to_le_bytes());
    bytes.extend_from_slice(&(RATE * 2).to_le_bytes());
    bytes.extend_from_slice(&2u16.to_le_bytes());
    bytes.extend_from_slice(&16u16.to_le_bytes());
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&(data.len() as u32).to_le_bytes());
    bytes.extend_from_slice(&data);
    std::fs::write(path, bytes).unwrap();
}

const SHEET: &str = "REM GENRE \"Ambient\"\nREM DATE 2001\nPERFORMER \"The Band\"\nTITLE \"One File\"\n\
    FILE \"album.wav\" WAVE\n\
    TRACK 01 AUDIO\n  TITLE \"Quiet\"\n  REM REPLAYGAIN_TRACK_GAIN +6.00 dB\n  INDEX 01 00:00:00\n\
    TRACK 02 AUDIO\n  TITLE \"Middle\"\n  PERFORMER \"A Guest\"\n  INDEX 01 00:01:39\n\
    TRACK 03 AUDIO\n  TITLE \"Loud\"\n  INDEX 01 00:03:00\n";

/// An album: its audio file and sheet in `dir`.
fn album(dir: &Path) -> (PathBuf, PathBuf) {
    let audio = dir.join("album.wav");
    album_audio(&audio);
    let sheet = dir.join("album.cue");
    std::fs::write(&sheet, SHEET).unwrap();
    (sheet, audio)
}

/// INDEX 01 00:01:39: 1 s and 39/75.
fn second_start() -> f32 {
    1.0 + 39.0 / 75.0
}

#[test]
fn a_folder_holds_an_albums_songs_not_its_one_file() {
    let dir = scratch("scan");
    let (sheet, _audio) = album(&dir);
    std::fs::create_dir_all(dir.join("other")).unwrap();
    album_audio(&dir.join("other/single.wav"));
    let found = scan_audio_files(&dir);
    assert_eq!(
        found,
        vec![cue_track_path(&sheet, 1), cue_track_path(&sheet, 2), cue_track_path(&sheet, 3), dir.join("other/single.wav")]
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_cue_songs_tags_come_from_its_sheet() {
    let dir = scratch("tags");
    let (sheet, _) = album(&dir);
    let songs: Vec<_> = (1..=3).map(|n| load_metadata(&cue_track_path(&sheet, n))).collect();
    assert_eq!(songs.iter().map(|m| m.title.as_str()).collect::<Vec<_>>(), ["Quiet", "Middle", "Loud"]);
    assert_eq!(songs.iter().map(|m| m.track_number).collect::<Vec<_>>(), [Some(1), Some(2), Some(3)]);
    assert_eq!(songs[0].artist, "The Band");
    assert_eq!(songs[1].artist, "A Guest", "a song's own performer");
    assert!(songs.iter().all(|m| m.album == "One File" && m.album_artist == "The Band"));
    assert!(songs.iter().all(|m| m.genre == "Ambient" && m.date == "2001"));
    assert!(songs.iter().all(|m| m.format_label == "WAV" && m.sample_rate == Some(RATE)));
    // Each its own length.
    let lengths: Vec<f32> = songs.iter().map(|m| m.duration.as_secs_f32()).collect();
    assert!((lengths[0] - second_start()).abs() < 0.01, "{lengths:?}");
    assert!((lengths[1] - (3.0 - second_start())).abs() < 0.01, "{lengths:?}");
    assert!((lengths[2] - 2.0).abs() < 0.01, "{lengths:?}");
    assert_eq!(songs[0].replaygain.track_gain, Some(6.0));
    assert_eq!(songs[1].replaygain.track_gain, None);

    // Two discs, a sheet each: told apart by their disc numbers, with the
    // composer from the sheet.
    let disc2 = dir.join("disc2.cue");
    std::fs::write(&disc2, format!("REM DISCNUMBER 2\nREM TOTALDISCS 2\nREM COMPOSER \"Composer\"\n{SHEET}")).unwrap();
    let second_disc = load_metadata(&cue_track_path(&disc2, 1));
    assert_eq!((second_disc.disc_number, second_disc.track_number), (Some(2), Some(1)));
    assert_eq!(second_disc.composer, "Composer");
    assert_eq!(songs[0].disc_number, None, "a sheet without: the file's (none)");
    let fields = read_tag_fields(&cue_track_path(&disc2, 2)).unwrap();
    let field = |f: TagField| fields.iter().find(|(k, _)| *k == f).unwrap().1.clone();
    assert_eq!((field(TagField::DiscNumber).as_str(), field(TagField::DiscTotal).as_str()), ("2", "2"));
    assert_eq!(field(TagField::Performer), "A Guest");

    // The library's and the Properties window's view agree.
    let library = read_library_tags(&cue_track_path(&sheet, 2));
    assert_eq!((library.title.as_str(), library.album.as_str(), library.track_number), ("Middle", "One File", Some(2)));
    let fields = read_tag_fields(&cue_track_path(&sheet, 3)).unwrap();
    let field = |f: TagField| fields.iter().find(|(k, _)| *k == f).unwrap().1.clone();
    assert_eq!(field(TagField::Title), "Loud");
    assert_eq!(field(TagField::TrackNumber), "3");
    assert_eq!(field(TagField::TrackTotal), "3");
    assert_eq!(field(TagField::AlbumArtist), "The Band");
    let details = read_details(&cue_track_path(&sheet, 3));
    assert!((details.duration.as_secs_f32() - 2.0).abs() < 0.01);
    assert_eq!(details.sample_rate, Some(RATE));
    let info = probe_audio_info(&cue_track_path(&sheet, 1)).unwrap();
    assert_eq!(info.duration_ms, (second_start() * 1000.0) as u64);

    // A song the sheet hasn't: titled by its number, and not there.
    let missing = cue_track_path(&sheet, 9);
    assert_eq!(load_metadata(&missing).title, "Track 9");
    assert!(!track_exists(&missing));
    let _ = std::fs::remove_dir_all(&dir);
}

/// Its tags go into the sheet and its lyrics into an `.lrc` of its own:
/// never into the album's one audio file, whose pictures it can't change.
#[test]
fn a_cue_songs_tags_and_lyrics_go_to_the_sheet_and_an_lrc_not_the_audio() {
    let dir = scratch("readonly");
    let (sheet, audio) = album(&dir);
    let song = cue_track_path(&sheet, 2);
    let before = std::fs::read(&audio).unwrap();
    let edit = TagEdit { fields: vec![(TagField::Title, "Changed".into())], pictures: Vec::new() };
    edit_tags(&song, &edit).unwrap();
    assert_eq!(load_metadata(&song).title, "Changed");
    write_lyrics(&song, "words").unwrap();
    assert_eq!(read_lyrics(&song).as_deref(), Some("words\n"));
    assert!(sheet.with_file_name("album.02.lrc").is_file());
    let picture = TagEdit { fields: Vec::new(), pictures: vec![(engine::PictureKind::Front, None)] };
    assert!(edit_tags(&song, &picture).unwrap_err().contains("CUE sheet"));
    assert_eq!(std::fs::read(&audio).unwrap(), before, "the audio file untouched");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The waveform and the loudness are each song's own part's.
#[test]
fn a_cue_songs_waveform_and_loudness_are_its_own() {
    let dir = scratch("analysis");
    let (sheet, _) = album(&dir);
    for (number, (_, level)) in (1..=3).zip(SONGS) {
        let song = cue_track_path(&sheet, number);
        let peaks = compute_peaks(&song, 50).unwrap();
        let highest = peaks[0].max.iter().fold(f32::MIN, |a, &b| a.max(b));
        assert!((highest - level).abs() < 0.01, "song {number}: {highest}");
        let loudness = measure_loudness(&song, &AtomicBool::new(false)).unwrap();
        assert!((loudness.peak - level).abs() < 0.01, "song {number}: {loudness:?}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A CUE song's file stamp follows its sheet as well as its audio file:
/// the sheet edited (a song's start moved), its loudness is measured again.
#[test]
fn a_cue_songs_stamp_changes_with_its_sheet() {
    let dir = scratch("stamp");
    let (sheet, _) = album(&dir);
    let song = cue_track_path(&sheet, 1);
    let before = FileStamp::of(&song).unwrap();
    std::thread::sleep(Duration::from_millis(20));
    std::fs::write(&sheet, SHEET.replace("00:01:39", "00:01:30")).unwrap();
    assert_ne!(FileStamp::of(&song), Some(before));
    assert_eq!(FileStamp::of(&cue_track_path(&sheet, 7)), None);
    let _ = std::fs::remove_dir_all(&dir);
}

fn wait_for(engine: &PlaybackEngine, timeout: Duration, mut matches: impl FnMut(&EngineEvent) -> bool) -> EngineEvent {
    let deadline = Instant::now() + timeout;
    loop {
        match engine.try_recv_event() {
            Some(event) if matches(&event) => return event,
            Some(EngineEvent::Error(e)) => panic!("{e}"),
            Some(_) => {}
            None if Instant::now() > deadline => panic!("waited {timeout:?}"),
            None => std::thread::sleep(Duration::from_millis(2)),
        }
    }
}

/// Opening the sheet (and its audio file with it, as selecting a whole
/// folder's files does) gives the album's songs, which play one after the
/// other through the file.
#[test]
fn an_opened_sheet_plays_its_songs_in_turn() {
    let dir = scratch("engine");
    let (sheet, audio) = album(&dir);
    let engine = PlaybackEngine::spawn();
    engine.send(EngineCommand::LoadPlaylist(vec![audio, sheet.clone()]));
    let EngineEvent::PlaylistUpdated { tracks, .. } =
        wait_for(&engine, Duration::from_secs(10), |e| matches!(e, EngineEvent::PlaylistUpdated { .. }))
    else {
        unreachable!()
    };
    assert_eq!(tracks.iter().map(|t| t.path.clone()).collect::<Vec<_>>(), (1..=3).map(|n| cue_track_path(&sheet, n)).collect::<Vec<_>>());
    assert_eq!(tracks.iter().map(|t| t.metadata.title.as_str()).collect::<Vec<_>>(), ["Quiet", "Middle", "Loud"]);

    engine.send(EngineCommand::SetVolume(0.0));
    let play = Instant::now();
    engine.send(EngineCommand::Play);
    let mut started = Vec::new();
    for _ in 0..3 {
        if let EngineEvent::TrackChanged { index, .. } =
            wait_for(&engine, Duration::from_secs(6), |e| matches!(e, EngineEvent::TrackChanged { .. }))
        {
            started.push(index);
        }
    }
    assert_eq!(started, [0, 1, 2]);
    // The album played through once, 5 s -- each song its own part, not
    // the whole file each (15 s). (Loose above: a busy machine runs late.)
    wait_for(&engine, Duration::from_secs(20), |e| matches!(e, EngineEvent::PlaybackStateChanged(engine::PlaybackState::Stopped)));
    let played = play.elapsed();
    assert!(played > Duration::from_millis(4500) && played < Duration::from_secs(12), "{played:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

// --- a sheet inside a FLAC ----------------------------------------------------

/// CRC-8 (polynomial 0x07) of a FLAC frame header.
fn crc8(bytes: &[u8]) -> u8 {
    bytes.iter().fold(0u8, |crc, &byte| {
        (0..8).fold(crc ^ byte, |crc, _| if crc & 0x80 != 0 { (crc << 1) ^ 0x07 } else { crc << 1 })
    })
}

/// CRC-16 (polynomial 0x8005) of a FLAC frame.
fn crc16(bytes: &[u8]) -> u16 {
    bytes.iter().fold(0u16, |crc, &byte| {
        (0..8).fold(crc ^ (u16::from(byte) << 8), |crc, _| if crc & 0x8000 != 0 { (crc << 1) ^ 0x8005 } else { crc << 1 })
    })
}

/// A mono 16-bit FLAC of `samples` at [`RATE`], uncompressed ("verbatim"
/// frames, which every decoder reads), with these Vorbis comments.
fn flac(samples: &[i16], comments: &[&str]) -> Vec<u8> {
    const BLOCK: usize = 4096;
    let mut bytes = b"fLaC".to_vec();
    // STREAMINFO.
    bytes.extend_from_slice(&[0x00, 0x00, 0x00, 34]);
    bytes.extend_from_slice(&(BLOCK as u16).to_be_bytes());
    bytes.extend_from_slice(&(BLOCK as u16).to_be_bytes());
    bytes.extend_from_slice(&[0; 6]);
    let packed: u64 = (u64::from(RATE) << 44) | (15 << 36) | samples.len() as u64;
    bytes.extend_from_slice(&packed.to_be_bytes());
    bytes.extend_from_slice(&[0; 16]);
    // VORBIS_COMMENT, the last metadata block.
    let mut block = 4u32.to_le_bytes().to_vec();
    block.extend_from_slice(b"test");
    block.extend_from_slice(&(comments.len() as u32).to_le_bytes());
    for comment in comments {
        block.extend_from_slice(&(comment.len() as u32).to_le_bytes());
        block.extend_from_slice(comment.as_bytes());
    }
    let len = block.len() as u32;
    bytes.extend_from_slice(&[0x84, (len >> 16) as u8, (len >> 8) as u8, len as u8]);
    bytes.extend_from_slice(&block);
    // The frames.
    for (number, chunk) in samples.chunks(BLOCK).enumerate() {
        // Fixed block size, its size after the header; the rate from
        // STREAMINFO; mono, 16 bits.
        let mut frame = vec![0xFF, 0xF8, 0x70, 0x08];
        // The frame number, UTF-8 style.
        match number {
            0..0x80 => frame.push(number as u8),
            _ => frame.extend_from_slice(&[0xC0 | (number >> 6) as u8, 0x80 | (number & 0x3F) as u8]),
        }
        frame.extend_from_slice(&(chunk.len() as u16 - 1).to_be_bytes());
        frame.push(crc8(&frame));
        frame.push(0x02); // a verbatim subframe
        for sample in chunk {
            frame.extend_from_slice(&sample.to_be_bytes());
        }
        frame.extend_from_slice(&crc16(&frame).to_be_bytes());
        bytes.extend_from_slice(&frame);
    }
    bytes
}

/// [`SONGS`] as a FLAC with [`SHEET`] inside (its FILE line naming the
/// rip's original image, as embedded sheets do).
fn flac_album(dir: &Path) -> PathBuf {
    let mut samples = Vec::new();
    for (seconds, level) in SONGS {
        samples.extend(std::iter::repeat_n((level * i16::MAX as f32) as i16, (RATE as f32 * seconds) as usize));
    }
    let sheet = SHEET.replace("album.wav", "CDImage.wav");
    let path = dir.join("Album.flac");
    std::fs::write(&path, flac(&samples, &["ALBUM=From the file", "DATE=1990", &format!("CUESHEET={sheet}")])).unwrap();
    path
}

/// An album ripped as one FLAC, its sheet inside: found in its folder as
/// its songs, each its own part (tags, length, waveform), played in turn.
#[test]
fn a_flac_with_its_sheet_inside_plays_as_its_songs() {
    let dir = scratch("embedded");
    let path = flac_album(&dir);
    let songs: Vec<PathBuf> = (1..=3).map(|n| cue_track_path(&path, n)).collect();
    assert_eq!(scan_audio_files(&dir), songs);

    let tags: Vec<_> = songs.iter().map(|song| load_metadata(song)).collect();
    assert_eq!(tags.iter().map(|m| m.title.as_str()).collect::<Vec<_>>(), ["Quiet", "Middle", "Loud"]);
    assert!(tags.iter().all(|m| m.album == "One File" && m.date == "2001" && m.format_label == "FLAC"), "the sheet's, over the file's");
    assert!((tags[0].duration.as_secs_f32() - second_start()).abs() < 0.01, "{:?}", tags[0].duration);
    assert!((tags[2].duration.as_secs_f32() - 2.0).abs() < 0.01, "{:?}", tags[2].duration);
    for (song, (_, level)) in songs.iter().zip(SONGS) {
        let peaks = compute_peaks(song, 50).unwrap();
        let highest = peaks[0].max.iter().fold(f32::MIN, |a, &b| a.max(b));
        assert!((highest - level).abs() < 0.01, "{song:?}: {highest}");
    }
    assert!(edit_tags(&songs[0], &TagEdit { fields: vec![(TagField::Title, "x".into())], pictures: Vec::new() }).is_err());

    let engine = PlaybackEngine::spawn();
    engine.send(EngineCommand::LoadPlaylist(vec![path]));
    let EngineEvent::PlaylistUpdated { tracks, .. } =
        wait_for(&engine, Duration::from_secs(10), |e| matches!(e, EngineEvent::PlaylistUpdated { .. }))
    else {
        unreachable!()
    };
    assert_eq!(tracks.iter().map(|t| t.path.clone()).collect::<Vec<_>>(), songs);
    engine.send(EngineCommand::SetVolume(0.0));
    let play = Instant::now();
    engine.send(EngineCommand::Play);
    let mut started = Vec::new();
    for _ in 0..3 {
        if let EngineEvent::TrackChanged { index, .. } =
            wait_for(&engine, Duration::from_secs(6), |e| matches!(e, EngineEvent::TrackChanged { .. }))
        {
            started.push(index);
        }
    }
    assert_eq!(started, [0, 1, 2]);
    wait_for(&engine, Duration::from_secs(20), |e| matches!(e, EngineEvent::PlaybackStateChanged(engine::PlaybackState::Stopped)));
    let played = play.elapsed();
    assert!(played > Duration::from_millis(4500) && played < Duration::from_secs(12), "{played:?}");
    let _ = std::fs::remove_dir_all(&dir);
}
