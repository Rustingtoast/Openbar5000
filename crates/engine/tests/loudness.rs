//! Evening out loudness across songs, through the engine: which songs it
//! measures -- untagged ones, once, and again only when their file has
//! changed -- and which it leaves be.

use engine::{EngineCommand, EngineEvent, FileStamp, KnownLoudness, LoudnessMode, PlaybackEngine};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// A folder of its own for `test`, emptied.
fn scratch(test: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("openbar5000-loudness-{test}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A 16-bit stereo WAV of a 997 Hz tone at `amplitude` (1.0 full scale),
/// `seconds` long.
fn tone(path: &Path, amplitude: f32, seconds: u32) {
    let rate = 44_100u32;
    let frames = rate * seconds;
    let mut data = Vec::with_capacity(frames as usize * 4);
    for i in 0..frames {
        let s = amplitude * (2.0 * std::f32::consts::PI * 997.0 * i as f32 / rate as f32).sin();
        let v = (s * i16::MAX as f32) as i16;
        data.extend_from_slice(&v.to_le_bytes());
        data.extend_from_slice(&v.to_le_bytes());
    }
    let mut bytes = Vec::new();
    bytes.extend_from_slice(b"RIFF");
    bytes.extend_from_slice(&(36 + data.len() as u32).to_le_bytes());
    bytes.extend_from_slice(b"WAVEfmt ");
    bytes.extend_from_slice(&16u32.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&2u16.to_le_bytes());
    bytes.extend_from_slice(&rate.to_le_bytes());
    bytes.extend_from_slice(&(rate * 4).to_le_bytes());
    bytes.extend_from_slice(&4u16.to_le_bytes());
    bytes.extend_from_slice(&16u16.to_le_bytes());
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&(data.len() as u32).to_le_bytes());
    bytes.extend_from_slice(&data);
    std::fs::write(path, bytes).unwrap();
}

/// The songs the engine measures within `within` of loading `paths` (the
/// first to play next, so it's measured ahead), after `setup`.
fn measured_after(setup: Vec<EngineCommand>, paths: Vec<PathBuf>, within: Duration) -> Vec<KnownLoudness> {
    let engine = PlaybackEngine::spawn_without_output();
    for command in setup {
        engine.send(command);
    }
    engine.send(EngineCommand::LoadPlaylist(paths));
    let deadline = Instant::now() + within;
    let mut measured = Vec::new();
    while Instant::now() < deadline {
        match engine.try_recv_event() {
            Some(EngineEvent::LoudnessMeasured(known)) => measured.push(known),
            Some(_) => {}
            None => std::thread::sleep(Duration::from_millis(5)),
        }
    }
    measured
}

/// Long enough for a debug build to measure a few seconds of audio.
const MEASURING: Duration = Duration::from_secs(6);
/// Long enough that a measurement started would have been reported.
const QUIET: Duration = Duration::from_secs(3);

#[test]
fn an_untagged_song_is_measured_once_and_again_when_its_file_changes() {
    let dir = scratch("untagged");
    let song = dir.join("quiet.wav");
    tone(&song, 0.25, 3);

    // Ahead of playing, the song that's next is measured: both channels at
    // a quarter of full scale read -12 LUFS.
    let measured = measured_after(vec![], vec![song.clone()], MEASURING);
    assert_eq!(measured.len(), 1, "{measured:?}");
    let known = &measured[0];
    assert_eq!(known.path, song);
    assert!((known.loudness.lufs - -12.04).abs() < 0.1, "{:?}", known.loudness);
    assert!((known.loudness.peak - 0.25).abs() < 1e-3);
    assert_eq!(Some(known.stamp), FileStamp::of(&song));

    // Known from before: not measured again.
    let again = measured_after(vec![EngineCommand::KnownLoudness(measured.clone())], vec![song.clone()], QUIET);
    assert!(again.is_empty(), "{again:?}");

    // Its file changed since: measured again.
    tone(&song, 0.5, 4);
    let changed = measured_after(vec![EngineCommand::KnownLoudness(measured)], vec![song.clone()], MEASURING);
    assert_eq!(changed.len(), 1, "{changed:?}");
    assert!((changed[0].loudness.lufs - -6.02).abs() < 0.1, "{:?}", changed[0].loudness);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn off_nothing_is_measured_and_a_tagged_song_never_is() {
    let dir = scratch("left-be");
    let song = dir.join("song.wav");
    tone(&song, 0.25, 3);
    let off = measured_after(vec![EngineCommand::SetLoudnessMode(LoudnessMode::Off)], vec![song.clone()], QUIET);
    assert!(off.is_empty(), "{off:?}");

    // Tagged with its track gain: by its tags, in either mode.
    {
        use lofty::config::WriteOptions;
        use lofty::tag::{ItemKey, Tag, TagExt, TagType};
        let mut tag = Tag::new(TagType::Id3v2);
        tag.insert_text(ItemKey::ReplayGainTrackGain, "-6.00 dB".into());
        tag.save_to_path(&song, WriteOptions::default()).unwrap();
    }
    for mode in [LoudnessMode::Track, LoudnessMode::Album] {
        let tagged = measured_after(vec![EngineCommand::SetLoudnessMode(mode)], vec![song.clone()], QUIET);
        assert!(tagged.is_empty(), "{mode:?}: {tagged:?}");
    }

    // A file that isn't audio: tried once, and the engine goes on.
    let noise = dir.join("noise.wav");
    std::fs::write(&noise, b"not audio at all").unwrap();
    let broken = measured_after(vec![], vec![noise], QUIET);
    assert!(broken.is_empty(), "{broken:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A 16-bit stereo WAV of 997 Hz tones one after another, each
/// `(amplitude, seconds)`.
fn tones(path: &Path, parts: &[(f32, u32)]) {
    let dir = path.parent().unwrap();
    let mut data = Vec::new();
    for (i, &(amplitude, seconds)) in parts.iter().enumerate() {
        let part = dir.join(format!(".part{i}.wav"));
        tone(&part, amplitude, seconds);
        data.extend_from_slice(&std::fs::read(&part).unwrap()[44..]);
        std::fs::remove_file(part).unwrap();
    }
    // The header of an empty one, its sizes then set.
    tone(path, 0.0, 0);
    let mut bytes = std::fs::read(path).unwrap();
    bytes[4..8].copy_from_slice(&(36 + data.len() as u32).to_le_bytes());
    bytes[40..44].copy_from_slice(&(data.len() as u32).to_le_bytes());
    bytes.extend_from_slice(&data);
    std::fs::write(path, bytes).unwrap();
}

fn near(value: Option<f32>, wanted: f32, what: &str) {
    let value = value.unwrap_or_else(|| panic!("{what}: none"));
    assert!((value - wanted).abs() < 0.1, "{what}: {value}, not {wanted}");
}

/// ReplayGain tags worked out for an album: each song brought to -18 LUFS
/// on its own, and the album as one -- its songs' loudness taken together,
/// not averaged -- with its highest peak. A song that doesn't decode gets
/// none and doesn't count.
#[test]
fn an_albums_gain_takes_its_songs_together() {
    let dir = scratch("replaygain-album");
    let (quiet, loud, broken) = (dir.join("quiet.wav"), dir.join("loud.wav"), dir.join("broken.wav"));
    tone(&quiet, 0.25, 3);
    tone(&loud, 0.5, 3);
    std::fs::write(&broken, b"not audio").unwrap();
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let mut done = 0;
    let found = engine::replaygain_for(&[quiet.clone(), loud.clone(), broken.clone()], true, &cancel, || done += 1);
    assert_eq!(done, 3);
    let (q, l) = (found[0].unwrap(), found[1].unwrap());
    assert!(found[2].is_none());
    // -12 and -6 LUFS.
    near(q.track_gain, -6.0, "quiet's gain");
    near(l.track_gain, -12.0, "loud's gain");
    near(q.track_peak, 0.25, "quiet's peak");
    // Together: 10 log10((1 + 4) / 2) = 3.98 dB over the quiet one.
    near(q.album_gain, -18.0 + 12.0 - 3.98, "the album's gain");
    assert_eq!((q.album_gain, q.album_peak), (l.album_gain, l.album_peak));
    near(q.album_peak, 0.5, "the album's peak");

    let songs = engine::replaygain_for(std::slice::from_ref(&quiet), false, &cancel, || {});
    assert_eq!((songs[0].unwrap().album_gain, songs[0].unwrap().album_peak), (None, None), "songs only");

    // Written, they're what the engine evens loudness out by.
    engine::write_replaygain(&quiet, &q).unwrap();
    assert_eq!(engine::read_replaygain(&quiet).album_gain.map(|g| (g * 100.0).round()), Some((q.album_gain.unwrap() * 100.0).round()));

    cancel.store(true, std::sync::atomic::Ordering::Relaxed);
    assert!(engine::replaygain_for(&[loud], true, &cancel, || {}).iter().all(Option::is_none), "stopped");
    std::fs::remove_dir_all(&dir).unwrap();
}

/// A CUE album's ReplayGain tags go into its sheet: each song's under its
/// TRACK, the album's at the top, as EAC writes them; the rest of the sheet
/// as it was.
#[test]
fn a_cue_albums_replaygain_goes_into_its_sheet() {
    let dir = scratch("replaygain-cue");
    tones(&dir.join("album.wav"), &[(0.25, 3), (0.5, 3)]);
    let sheet = dir.join("album.cue");
    std::fs::write(
        &sheet,
        "PERFORMER \"Band\"\nTITLE \"Album\"\nFILE \"album.wav\" WAVE\n  TRACK 01 AUDIO\n    TITLE \"One\"\n    INDEX 01 00:00:00\n  TRACK 02 AUDIO\n    TITLE \"Two\"\n    INDEX 01 00:03:00\n",
    )
    .unwrap();
    let songs = [engine::cue_track_path(&sheet, 1), engine::cue_track_path(&sheet, 2)];
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let found = engine::replaygain_for(&songs, true, &cancel, || {});
    near(found[0].unwrap().track_gain, -6.0, "one's gain");
    near(found[1].unwrap().track_gain, -12.0, "two's gain");
    for (song, tags) in songs.iter().zip(&found) {
        engine::write_replaygain(song, tags.as_ref().unwrap()).unwrap();
    }
    let text = std::fs::read_to_string(&sheet).unwrap();
    let album_gain = found[0].unwrap().album_gain.unwrap();
    assert!(text.starts_with(&format!("PERFORMER \"Band\"\nTITLE \"Album\"\nREM REPLAYGAIN_ALBUM_GAIN {album_gain:.2} dB\nREM REPLAYGAIN_ALBUM_PEAK {:.6}\nFILE", found[0].unwrap().album_peak.unwrap())), "{text}");
    assert!(text.contains("    TITLE \"Two\"\n    REM REPLAYGAIN_TRACK_GAIN -1"), "{text}");
    for (song, tags) in songs.iter().zip(&found) {
        let read = engine::load_metadata(song).replaygain;
        near(read.track_gain, tags.unwrap().track_gain.unwrap(), "read back");
        near(read.album_gain, album_gain, "the album's, read back");
    }
    // Removed again: the sheet as it was.
    for song in &songs {
        engine::write_replaygain(song, &engine::ReplayGainTags::default()).unwrap();
    }
    assert!(!std::fs::read_to_string(&sheet).unwrap().contains("REPLAYGAIN"));
    std::fs::remove_dir_all(&dir).unwrap();
}
