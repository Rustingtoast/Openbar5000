//! Confirms the waveform-peak background computation and the live spectrum
//! FFT both actually fire during real playback through the real output
//! device -- the riskiest new logic added alongside the "as close as
//! possible to the reference UI" pass (background thread + per-chunk FFT).

use engine::{EngineCommand, EngineEvent, PlaybackEngine, SpectrumConfig};
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// How many times a second a thread asking to sleep `interval` really
/// wakes on this machine: shared CI machines (macOS's especially) round
/// sleeps up to tens of milliseconds, and nothing that runs on timers can
/// beat that.
fn wakes_per_second(interval: Duration) -> f64 {
    let start = Instant::now();
    let mut wakes = 0u32;
    while start.elapsed() < Duration::from_millis(500) {
        std::thread::sleep(interval);
        wakes += 1;
    }
    f64::from(wakes) / start.elapsed().as_secs_f64()
}

fn fixture() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/test_tone.wav")
}

#[test]
fn waveform_and_spectrum_events_fire_during_playback() {
    let engine = PlaybackEngine::spawn();
    engine.send(EngineCommand::SetWaveformEnabled(true));
    engine.send(EngineCommand::SetSpectrumEnabled(true));
    engine.send(EngineCommand::LoadPlaylist(vec![fixture()]));
    engine.send(EngineCommand::Play);

    let mut got_waveform = false;
    let mut got_spectrum = false;
    let deadline = Instant::now() + Duration::from_secs(10);

    while Instant::now() < deadline && !(got_waveform && got_spectrum) {
        match engine.try_recv_event() {
            Some(EngineEvent::WaveformReady { channels, .. }) => {
                assert!(!channels.is_empty());
                assert!(!channels[0].max.is_empty());
                got_waveform = true;
            }
            Some(EngineEvent::SpectrumUpdate { bars, peaks }) => {
                assert!(!bars.is_empty());
                assert!(!peaks.is_empty(), "peaks default to enabled");
                got_spectrum = true;
            }
            Some(EngineEvent::Error(e)) => panic!("engine error: {e}"),
            _ => std::thread::sleep(Duration::from_millis(10)),
        }
    }

    assert!(got_waveform, "expected at least one WaveformReady event");
    assert!(got_spectrum, "expected at least one SpectrumUpdate event");
}

/// Issue #16: with a 10ms interval the spectrum used to update only once
/// per decoded chunk (~10 fps). Measured over the first second of
/// playback (the fixture is ~2.1s long). The position has no events: the
/// clock is read whenever it's drawn, and must move smoothly between reads.
#[test]
fn spectrum_updates_at_its_configured_rate_and_the_clock_runs_smoothly() {
    let engine = PlaybackEngine::spawn();
    engine.send(EngineCommand::SetSpectrumEnabled(true));
    // A small FFT: what's measured is how often the spectrum is worked out,
    // not how fast an unoptimized build on a shared CI machine does it.
    engine.send(EngineCommand::SetSpectrumConfig(SpectrumConfig {
        interval_ms: 10,
        fft_size: 2048,
        ..SpectrumConfig::default()
    }));
    engine.send(EngineCommand::LoadPlaylist(vec![fixture()]));
    engine.send(EngineCommand::Play);

    // Count from the first frame, not from a fixed moment: opening the
    // audio device can take a while (the first run of a new build, a busy
    // machine), and that's not what's measured here.
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        match engine.try_recv_event() {
            Some(EngineEvent::SpectrumUpdate { .. }) => break,
            Some(EngineEvent::Error(e)) => panic!("engine error: {e}"),
            Some(_) => {}
            None if Instant::now() > deadline => panic!("playback didn't start"),
            None => std::thread::sleep(Duration::from_millis(1)),
        }
    }
    // And from when the output is really under way: a virtual one (CI's
    // PulseAudio null sink) can take its first tenth of a second, then
    // stand still for most of a second before it goes on. The clock rightly
    // holds still then, and that's not what's measured here either.
    let deadline = Instant::now() + Duration::from_secs(5);
    while engine.clock().position() < Duration::from_millis(250) {
        assert!(Instant::now() < deadline, "playback didn't get under way: at {:?}", engine.clock().position());
        while engine.try_recv_event().is_some() {}
        std::thread::sleep(Duration::from_millis(5));
    }
    // One second, inside the ~2.1s fixture.
    let start = Instant::now();
    let mut spectrum = 0u32;
    let mut positions = Vec::new();
    let mut last_read = start;
    while start.elapsed() < Duration::from_secs(1) {
        match engine.try_recv_event() {
            Some(EngineEvent::SpectrumUpdate { .. }) => spectrum += 1,
            Some(EngineEvent::Error(e)) => panic!("engine error: {e}"),
            Some(_) => {}
            None => std::thread::sleep(Duration::from_millis(1)),
        }
        // Like a 60 fps UI.
        if last_read.elapsed() >= Duration::from_millis(16) {
            last_read = Instant::now();
            positions.push(engine.clock().position());
        }
    }
    // Nominally 100 a second; as many as this machine's timers allow, at
    // least half (a loaded CI machine).
    let possible = wakes_per_second(Duration::from_millis(10)).min(100.0);
    println!("per second: {spectrum} spectrum updates (timers allow {possible:.0}), {} clock reads", positions.len());
    assert!(f64::from(spectrum) >= possible / 2.0, "only {spectrum} spectrum updates/s, where timers allow {possible:.0}");
    assert!(positions.windows(2).all(|w| w[1] >= w[0]), "the clock went backwards: {positions:?}");
    let distinct = positions.windows(2).filter(|w| w[1] > w[0]).count();
    assert!(
        distinct * 10 >= positions.len() * 8,
        "the clock moved on only {distinct} of {} reads (ms: {:?})",
        positions.len(),
        positions.iter().map(Duration::as_millis).collect::<Vec<_>>()
    );
    let advanced = *positions.last().unwrap() - positions[0];
    assert!(
        advanced >= Duration::from_millis(800) && advanced <= Duration::from_millis(1100),
        "about a second of playback should be heard in a second, got {advanced:?}"
    );
}

/// The waveform switched on while a song plays (visualizations turned back
/// on in Preferences): that song gets its waveform, not just the next.
#[test]
fn the_waveform_comes_for_the_song_playing_when_switched_on() {
    let engine = PlaybackEngine::spawn();
    engine.send(EngineCommand::LoadPlaylist(vec![fixture()]));
    engine.send(EngineCommand::Play);
    // Playing, with the waveform off: none comes.
    let started = Instant::now();
    while started.elapsed() < Duration::from_millis(400) {
        match engine.try_recv_event() {
            Some(EngineEvent::WaveformReady { .. }) => panic!("a waveform while switched off"),
            Some(EngineEvent::Error(e)) => panic!("engine error: {e}"),
            _ => std::thread::sleep(Duration::from_millis(10)),
        }
    }
    engine.send(EngineCommand::SetWaveformEnabled(true));
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut got = false;
    while Instant::now() < deadline && !got {
        match engine.try_recv_event() {
            Some(EngineEvent::WaveformReady { channels, .. }) => got = !channels.is_empty(),
            Some(EngineEvent::Error(e)) => panic!("engine error: {e}"),
            _ => std::thread::sleep(Duration::from_millis(10)),
        }
    }
    assert!(got, "no waveform for the song playing");
}
