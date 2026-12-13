//! A format added by a plugin (see `engine::register_format`): found by
//! the library scan, read for its length, opened, played and seeked like
//! a built-in one -- and gone with its plugin.

use engine::{AudioInfo, DecodeError, Decoder, EngineCommand, EngineEvent, PlaybackEngine};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// `.tone` files: "440 2" is a 440 Hz sine for 2 seconds, mono, 8 kHz.
#[derive(Default)]
struct ToneDecoder {
    frequency: f32,
    frames: u64,
    at: u64,
}

const RATE: u32 = 8_000;

impl Decoder for ToneDecoder {
    fn open(&mut self, path: &Path) -> Result<AudioInfo, DecodeError> {
        let text = std::fs::read_to_string(path).map_err(|e| DecodeError::IoError(e.to_string()))?;
        let mut words = text.split_whitespace().map(str::parse::<f32>);
        let (Some(Ok(frequency)), Some(Ok(seconds))) = (words.next(), words.next()) else {
            return Err(DecodeError::UnsupportedFormat);
        };
        *self = Self { frequency, frames: (seconds * RATE as f32) as u64, at: 0 };
        Ok(self.info())
    }

    fn next_frame(&mut self, out: &mut [f32]) -> Result<usize, DecodeError> {
        let n = (out.len() as u64).min(self.frames - self.at) as usize;
        for (i, sample) in out[..n].iter_mut().enumerate() {
            let t = (self.at + i as u64) as f32 / RATE as f32;
            *sample = 0.25 * (std::f32::consts::TAU * self.frequency * t).sin();
        }
        self.at += n as u64;
        Ok(n)
    }

    fn seek(&mut self, pos: Duration) -> Result<(), DecodeError> {
        self.at = ((pos.as_secs_f64() * f64::from(RATE)) as u64).min(self.frames);
        Ok(())
    }

    fn info(&self) -> AudioInfo {
        AudioInfo { sample_rate: RATE, channels: 1, bits_per_sample: 16, duration_ms: self.frames * 1000 / u64::from(RATE) }
    }
}

fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("openbar5000-plugin-formats-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn a_plugins_format_is_scanned_read_and_played_until_the_plugin_goes() {
    let dir = folder("play");
    let song = dir.join("beep.tone");
    std::fs::write(&song, "440 2").unwrap();
    std::fs::write(dir.join("broken.tone"), "not a tone").unwrap();
    assert!(engine::scan_audio_files(&dir).is_empty(), "not a type before the plugin");

    engine::register_format("tone-test", &["tone".into()], Arc::new(|| Some(Box::new(ToneDecoder::default()))));
    assert!(engine::is_audio_file(&song));
    assert!(engine::openable_extensions().contains(&"tone".to_string()));
    assert_eq!(engine::scan_audio_files(&dir), [dir.join("beep.tone"), dir.join("broken.tone")]);
    let metadata = engine::load_metadata(&song);
    assert_eq!(metadata.duration, Duration::from_secs(2));
    assert_eq!((metadata.title.as_str(), metadata.format_label.as_str(), metadata.sample_rate), ("beep", "TONE", Some(RATE)));
    let library = engine::read_library_tags(&song);
    assert_eq!((library.title.as_str(), library.duration), ("beep", Duration::from_secs(2)), "the library's length too");

    // Played, and seeked, by the engine like any song.
    let engine = PlaybackEngine::spawn();
    engine.send(EngineCommand::SetVolume(0.0));
    engine.send(EngineCommand::LoadPlaylist(vec![song.clone(), dir.join("broken.tone")]));
    engine.send(EngineCommand::PlayIndex(0));
    engine.send(EngineCommand::Seek(Duration::from_secs(1)));
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut changed = false;
    let mut past_the_seek = false;
    while Instant::now() < deadline && !(changed && past_the_seek) {
        match engine.try_recv_event() {
            Some(EngineEvent::TrackChanged { index: 0, .. }) => changed = true,
            Some(EngineEvent::Error(e)) => panic!("{e}"),
            Some(_) => {}
            None => std::thread::sleep(Duration::from_millis(10)),
        }
        past_the_seek |= changed && engine.clock().position() >= Duration::from_secs(1);
    }
    assert!(changed && past_the_seek, "played: {changed}, seeked: {past_the_seek}");

    // A file of the type it can't open: the plugin's error, not a crash.
    let mut decoder = engine::TrackDecoder::new();
    assert!(decoder.open(&dir.join("broken.tone")).is_err());

    engine::unregister_formats("tone-test");
    assert!(!engine::is_audio_file(&song));
    assert!(engine::scan_audio_files(&dir).is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}
