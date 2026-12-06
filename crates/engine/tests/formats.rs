//! Songs in every common sample rate and channel count play through to
//! their end, whatever the output device runs at (an 8 kHz mono song once
//! sat at 0:00 forever: see `cpal_sink::ring_capacity`).

use engine::{EngineCommand, EngineEvent, PlaybackEngine, PlaybackState};
use std::time::{Duration, Instant};

/// A silent 16-bit WAV.
fn wav(path: &std::path::Path, rate: u32, channels: u16, seconds: f32) {
    let frames = (rate as f32 * seconds) as u32;
    let data = frames * 2 * u32::from(channels);
    let mut b = Vec::new();
    b.extend_from_slice(b"RIFF");
    b.extend_from_slice(&(36 + data).to_le_bytes());
    b.extend_from_slice(b"WAVEfmt ");
    b.extend_from_slice(&16u32.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&channels.to_le_bytes());
    b.extend_from_slice(&rate.to_le_bytes());
    b.extend_from_slice(&(rate * 2 * u32::from(channels)).to_le_bytes());
    b.extend_from_slice(&(2 * channels).to_le_bytes());
    b.extend_from_slice(&16u16.to_le_bytes());
    b.extend_from_slice(b"data");
    b.extend_from_slice(&data.to_le_bytes());
    b.resize(44 + data as usize, 0);
    std::fs::write(path, b).unwrap();
}

#[test]
fn every_common_format_plays_to_its_end() {
    let dir = std::env::temp_dir().join(format!("openbar5000-formats-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for (rate, channels) in [(8_000, 1), (8_000, 2), (11_025, 1), (16_000, 1), (22_050, 1), (44_100, 1), (44_100, 2), (48_000, 2), (96_000, 2)] {
        let path = dir.join(format!("{rate}-{channels}.wav"));
        wav(&path, rate, channels, 0.8);
        let engine = PlaybackEngine::spawn();
        engine.send(EngineCommand::LoadPlaylist(vec![path]));
        engine.send(EngineCommand::Play);
        let deadline = Instant::now() + Duration::from_secs(8);
        let mut started = false;
        let mut ended = false;
        while Instant::now() < deadline && !ended {
            match engine.try_recv_event() {
                Some(EngineEvent::PlaybackStateChanged(PlaybackState::Playing)) => started = true,
                Some(EngineEvent::PlaybackStateChanged(PlaybackState::Stopped)) if started => ended = true,
                Some(EngineEvent::Error(e)) => panic!("{rate} Hz, {channels} ch: {e}"),
                _ => std::thread::sleep(Duration::from_millis(5)),
            }
        }
        assert!(ended, "{rate} Hz, {channels} ch: didn't play to its end (clock at {:?})", engine.clock().position());
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

/// The end of the playlist is heard before playback stops: the output
/// still holds its last moments when decoding ends, and Stopped waits for
/// them (it once came up to 0.3 s early, the end cut short in the UI).
#[test]
fn the_last_song_is_heard_to_its_end_before_stopping() {
    let dir = std::env::temp_dir().join(format!("openbar5000-drain-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("end.wav");
    wav(&path, 44_100, 2, 0.8);
    let engine = PlaybackEngine::spawn();
    engine.send(EngineCommand::LoadPlaylist(vec![path]));
    engine.send(EngineCommand::Play);
    let deadline = Instant::now() + Duration::from_secs(8);
    let mut started = None;
    let mut played = None;
    while Instant::now() < deadline && played.is_none() {
        match engine.try_recv_event() {
            Some(EngineEvent::PlaybackStateChanged(PlaybackState::Playing)) => started = Some(Instant::now()),
            Some(EngineEvent::PlaybackStateChanged(PlaybackState::Stopped)) if started.is_some() => {
                played = started.map(|s| s.elapsed());
            }
            Some(EngineEvent::Error(e)) => panic!("{e}"),
            _ => std::thread::sleep(Duration::from_millis(2)),
        }
    }
    let played = played.expect("didn't stop at the end");
    assert!(played >= Duration::from_millis(740), "stopped after {played:?} of a 0.8 s song");
    assert!(played < Duration::from_millis(2_500), "kept playing for {played:?}");
    std::fs::remove_dir_all(&dir).unwrap();
}
