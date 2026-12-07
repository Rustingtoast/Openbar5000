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
