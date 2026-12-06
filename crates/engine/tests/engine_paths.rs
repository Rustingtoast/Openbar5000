//! The engine's less travelled roads: an effect that panics, a folder with
//! no music, songs gone from the disk while queued, and the playlist
//! reordered under the queue.

use engine::{Dsp, EngineCommand, EngineEvent, PlaybackEngine, PlaybackMode, PlaybackState, PluginEffects};
use std::path::PathBuf;
use std::time::{Duration, Instant};

fn fixture() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/test_tone.wav")
}

fn scratch(test: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("openbar5000-engine-paths-{test}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Waits for an event `found` accepts, and returns it.
fn wait_for(engine: &PlaybackEngine, what: &str, mut found: impl FnMut(&EngineEvent) -> bool) -> EngineEvent {
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        match engine.try_recv_event() {
            Some(event) if found(&event) => return event,
            Some(_) => {}
            None => std::thread::sleep(Duration::from_millis(5)),
        }
    }
    panic!("waited 10 s for {what}");
}

fn quiet_engine_with(paths: Vec<PathBuf>) -> PlaybackEngine {
    let engine = PlaybackEngine::spawn();
    engine.send(EngineCommand::SetVolume(0.0));
    engine.send(EngineCommand::LoadPlaylist(paths));
    wait_for(&engine, "the playlist", |e| matches!(e, EngineEvent::PlaylistUpdated { .. }));
    engine
}

fn started(index: usize) -> impl FnMut(&EngineEvent) -> bool {
    move |e| matches!(e, EngineEvent::TrackChanged { index: i, .. } if *i == index)
}

/// An effect whose code has a bug.
struct Exploding;

impl Dsp for Exploding {
    fn name(&self) -> &str {
        "Exploding"
    }
    fn process(&mut self, _samples: &mut [f32], _channels: u16) {
        panic!("an effect with a bug");
    }
    fn reset(&mut self) {}
}

/// A panic inside playback stops it and says so; the app goes on, and
/// plays again once the culprit is gone.
#[test]
fn an_effect_that_panics_stops_playback_not_the_engine() {
    let engine = quiet_engine_with(vec![fixture()]);
    engine.send(EngineCommand::SetPluginEffects(PluginEffects::new(vec![Box::new(Exploding)])));
    engine.send(EngineCommand::PlayIndex(0));
    wait_for(&engine, "the error", |e| matches!(e, EngineEvent::Error(m) if m.contains("internal error")));
    // The effect taken out, it plays.
    engine.send(EngineCommand::SetPluginEffects(PluginEffects::default()));
    engine.send(EngineCommand::PlayIndex(0));
    wait_for(&engine, "playing again", |e| matches!(e, EngineEvent::PlaybackStateChanged(PlaybackState::Playing)));
}

#[test]
fn a_folder_without_music_is_said_to_be_so() {
    let dir = scratch("empty");
    std::fs::write(dir.join("notes.txt"), b"no music here").unwrap();
    let engine = PlaybackEngine::spawn();
    engine.send(EngineCommand::LoadFolder(dir.clone()));
    let event = wait_for(&engine, "the error", |e| matches!(e, EngineEvent::Error(_)));
    assert!(matches!(event, EngineEvent::Error(m) if m.contains("No audio files")));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn previous_from_the_first_song_wraps_to_the_last_when_repeating_all() {
    let engine = quiet_engine_with(vec![fixture(), fixture(), fixture()]);
    engine.send(EngineCommand::SetPlaybackMode(PlaybackMode::RepeatAll));
    engine.send(EngineCommand::PlayIndex(0));
    wait_for(&engine, "the first song", started(0));
    engine.send(EngineCommand::Previous);
    wait_for(&engine, "the last song", started(2));
}

/// Reordered with songs queued: the queue keeps the same songs, wherever
/// they've moved to.
#[test]
fn a_reorder_keeps_the_queue_on_the_same_songs() {
    let dir = scratch("reorder");
    let paths: Vec<PathBuf> = (0..3)
        .map(|i| {
            let path = dir.join(format!("song-{i}.wav"));
            std::fs::copy(fixture(), &path).unwrap();
            path
        })
        .collect();
    let engine = quiet_engine_with(paths.clone());
    engine.send(EngineCommand::EnqueueIndex(2));
    wait_for(&engine, "the queue", |e| matches!(e, EngineEvent::QueueUpdated { queued, .. } if !queued.is_empty()));
    // Song 2 moves to the front.
    engine.send(EngineCommand::ReorderPlaylist(vec![2, 0, 1]));
    let event = wait_for(&engine, "the queue, after", |e| matches!(e, EngineEvent::QueueUpdated { .. }));
    let EngineEvent::QueueUpdated { queued, .. } = event else { unreachable!() };
    assert_eq!(queued, [0], "the queue lost song 2, now first");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A queued song deleted before its turn: said so, and the next one plays.
#[test]
fn a_queued_song_gone_from_the_disk_is_passed_over() {
    let dir = scratch("gone");
    let paths: Vec<PathBuf> = (0..3)
        .map(|i| {
            let path = dir.join(format!("song-{i}.wav"));
            std::fs::copy(fixture(), &path).unwrap();
            path
        })
        .collect();
    let engine = quiet_engine_with(paths.clone());
    engine.send(EngineCommand::PlayIndex(0));
    wait_for(&engine, "the first song", started(0));
    engine.send(EngineCommand::EnqueueIndex(2));
    wait_for(&engine, "the queue", |e| matches!(e, EngineEvent::QueueUpdated { queued, .. } if !queued.is_empty()));
    std::fs::remove_file(&paths[2]).unwrap();
    // Played from the queue: an error, and playback stays put.
    engine.send(EngineCommand::PlayQueued(0));
    wait_for(&engine, "the error", |e| matches!(e, EngineEvent::Error(_)));
    // Queued again, then reached by Next: passed over for the next song.
    engine.send(EngineCommand::EnqueueIndex(2));
    engine.send(EngineCommand::Next);
    wait_for(&engine, "the next song", started(1));
    // Song 1 plays to its end; song 2, next, is gone: said once, and
    // playback stops at the end of the playlist -- not an error for every
    // chunk of the end being played out.
    let mut errors = 0;
    wait_for(&engine, "the end", |e| {
        errors += matches!(e, EngineEvent::Error(_)) as usize;
        matches!(e, EngineEvent::PlaybackStateChanged(PlaybackState::Stopped))
    });
    std::thread::sleep(Duration::from_millis(200));
    while let Some(e) = engine.try_recv_event() {
        errors += matches!(e, EngineEvent::Error(_)) as usize;
    }
    // Once for the queued copy Next passed over, once at the end.
    assert_eq!(errors, 2, "the gone song was reported {errors} times");
    let _ = std::fs::remove_dir_all(&dir);
}
