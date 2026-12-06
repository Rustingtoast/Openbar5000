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
    // Timed by what's heard (the clock follows the output), not by the
    // Playing event: a virtual sound card on a CI machine can take a
    // second or two to start, and that's not what's measured.
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut heard = Duration::ZERO;
    let mut end_heard_at = None;
    let mut stopped_at = None;
    while Instant::now() < deadline && stopped_at.is_none() {
        let position = engine.clock().position();
        heard = heard.max(position);
        if end_heard_at.is_none() && position >= Duration::from_millis(740) {
            end_heard_at = Some(Instant::now());
        }
        match engine.try_recv_event() {
            Some(EngineEvent::PlaybackStateChanged(PlaybackState::Stopped)) if heard > Duration::ZERO => {
                stopped_at = Some(Instant::now());
            }
            Some(EngineEvent::Error(e)) => panic!("{e}"),
            _ => std::thread::sleep(Duration::from_millis(2)),
        }
    }
    let stopped_at = stopped_at.expect("didn't stop at the end");
    // Not cut short: the end was heard before the stop...
    assert!(heard >= Duration::from_millis(740), "stopped with {heard:?} of a 0.8 s song heard");
    // ...and the stop came with it, not after a long silence.
    let after = stopped_at - end_heard_at.expect("the end heard");
    assert!(after < Duration::from_secs(1), "stopped {after:?} after the end was heard");
    std::fs::remove_dir_all(&dir).unwrap();
}
