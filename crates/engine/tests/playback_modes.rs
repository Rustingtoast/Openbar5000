//! Exercises RepeatOne, RepeatAll, and Shuffle end-to-end through the real
//! playback thread (real decode + real cpal output), not just the pure
//! `ShuffleOrder` unit tests -- this is what actually proves
//! `SetPlaybackMode` and the natural-end-of-track path wire together
//! correctly.

use engine::{EngineCommand, EngineEvent, PlaybackEngine, PlaybackMode};
use std::collections::HashSet;
use std::path::PathBuf;
use std::time::{Duration, Instant};

fn fixture() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/test_tone.wav")
}

/// Polls for the next `TrackChanged` event (its `index`), failing the test
/// if none arrives within `timeout`.
fn next_track_changed(engine: &PlaybackEngine, timeout: Duration) -> usize {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if let Some(EngineEvent::TrackChanged { index, .. }) = engine.try_recv_event() {
            return index;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("timed out waiting for TrackChanged");
}

fn drain_until_playlist_updated(engine: &PlaybackEngine) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        if let Some(EngineEvent::PlaylistUpdated { .. }) = engine.try_recv_event() {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("timed out waiting for PlaylistUpdated");
}

/// The fixture is ~2.1s long -- natural-end tests need a deadline longer
/// than that, but short enough not to make the suite painfully slow.
const TRACK_END_TIMEOUT: Duration = Duration::from_secs(6);

#[test]
fn repeat_one_replays_the_same_track_when_it_ends_naturally() {
    let engine = PlaybackEngine::spawn();

    engine.send(EngineCommand::LoadPlaylist(vec![fixture()]));
    drain_until_playlist_updated(&engine);

    engine.send(EngineCommand::SetPlaybackMode(PlaybackMode::RepeatOne));
    engine.send(EngineCommand::Play);

    assert_eq!(next_track_changed(&engine, Duration::from_secs(2)), 0);
    // The track finishes on its own (~2.1s in) and, under RepeatOne,
    // restarts itself in place rather than stopping or advancing -- there's
    // only one track, so a *second* `TrackChanged` for index 0 only
    // happens if the repeat actually fired.
    assert_eq!(next_track_changed(&engine, TRACK_END_TIMEOUT), 0);
}

#[test]
fn repeat_all_wraps_back_to_the_first_track_after_the_last_one_ends() {
    let engine = PlaybackEngine::spawn();

    engine.send(EngineCommand::LoadPlaylist(vec![fixture(), fixture()]));
    drain_until_playlist_updated(&engine);

    engine.send(EngineCommand::SetPlaybackMode(PlaybackMode::RepeatAll));
    engine.send(EngineCommand::Play);

    assert_eq!(next_track_changed(&engine, Duration::from_secs(2)), 0);
    // Track 0 ends naturally -> advances to track 1 (normal behavior).
    assert_eq!(next_track_changed(&engine, TRACK_END_TIMEOUT), 1);
    // Track 1 (the last one) ends naturally -> RepeatAll wraps to track 0
    // instead of stopping.
    assert_eq!(next_track_changed(&engine, TRACK_END_TIMEOUT), 0);
}

#[test]
fn shuffle_mode_visits_every_track_once_before_repeating() {
    let engine = PlaybackEngine::spawn();

    const TRACK_COUNT: usize = 4;
    engine.send(EngineCommand::LoadPlaylist(vec![fixture(); TRACK_COUNT]));
    drain_until_playlist_updated(&engine);

    engine.send(EngineCommand::SetPlaybackMode(PlaybackMode::Shuffle));
    engine.send(EngineCommand::Play);

    let mut visited = HashSet::new();
    visited.insert(next_track_changed(&engine, Duration::from_secs(2)));
    for _ in 0..(TRACK_COUNT - 1) {
        engine.send(EngineCommand::Next);
        visited.insert(next_track_changed(&engine, Duration::from_secs(2)));
    }

    assert_eq!(visited, (0..TRACK_COUNT).collect());
}

/// A seek past the end of the stream -- a length only estimated from an
/// MP3's bitrate can be longer than the audio, and a remote control can ask
/// for any position -- ends the track as playing to its end would: on to
/// the next, with no error.
#[test]
fn a_seek_past_the_end_goes_on_to_the_next_track() {
    let engine = PlaybackEngine::spawn();
    engine.send(EngineCommand::SetVolume(0.0));
    engine.send(EngineCommand::LoadPlaylist(vec![fixture(), fixture()]));
    drain_until_playlist_updated(&engine);
    engine.send(EngineCommand::Play);
    assert_eq!(next_track_changed(&engine, Duration::from_secs(2)), 0);

    // The fixture is ~2.1 s long.
    engine.send(EngineCommand::Seek(Duration::from_secs(60)));
    let deadline = Instant::now() + Duration::from_secs(1);
    let mut next = None;
    while Instant::now() < deadline && next.is_none() {
        match engine.try_recv_event() {
            Some(EngineEvent::TrackChanged { index, .. }) => next = Some(index),
            Some(EngineEvent::Error(message)) => panic!("the seek was reported as an error: {message}"),
            Some(_) => {}
            None => std::thread::sleep(Duration::from_millis(10)),
        }
    }
    // Within a second: far sooner than the ~2 s left had it played on.
    assert_eq!(next, Some(1));
}

/// Copies of the fixture in folders of their own (untagged, a folder is an
/// album), the playlist interleaving them: `a/1, b/1, c/1, a/2, ...`.
fn albums_in_folders(test: &str, albums: &[&str], songs: usize) -> (PathBuf, Vec<PathBuf>) {
    let dir = std::env::temp_dir().join(format!("openbar5000-modes-{test}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mut paths = Vec::new();
    for song in 1..=songs {
        for album in albums {
            let folder = dir.join(album);
            std::fs::create_dir_all(&folder).unwrap();
            let path = folder.join(format!("{song}.wav"));
            std::fs::copy(fixture(), &path).unwrap();
            paths.push(path);
        }
    }
    (dir, paths)
}

/// Shuffle by album: whole albums in a random order, each song of one in
/// the playlist's order, however the playlist mixes them.
#[test]
fn shuffle_by_album_plays_whole_albums_in_turn() {
    let (dir, paths) = albums_in_folders("albums", &["a", "b", "c"], 2);
    let engine = PlaybackEngine::spawn();
    engine.send(EngineCommand::LoadPlaylist(paths.clone()));
    drain_until_playlist_updated(&engine);
    engine.send(EngineCommand::SetPlaybackMode(PlaybackMode::Shuffle));
    engine.send(EngineCommand::SetShuffleAlbums(true));
    // The last word on what comes next, once the engine has settled.
    let mut upcoming = Vec::new();
    let mut quiet_since = Instant::now();
    while quiet_since.elapsed() < Duration::from_millis(500) {
        match engine.try_recv_event() {
            Some(EngineEvent::QueueUpdated { upcoming: next, .. }) => {
                upcoming = next;
                quiet_since = Instant::now();
            }
            Some(_) => quiet_since = Instant::now(),
            None => std::thread::sleep(Duration::from_millis(5)),
        }
    }
    assert_eq!(upcoming.len(), 6, "{upcoming:?}");
    // Each album's two songs, together and in order.
    let folder = |i: usize| paths[i].parent().unwrap().to_path_buf();
    for pair in upcoming.chunks(2) {
        assert_eq!(folder(pair[0]), folder(pair[1]), "{upcoming:?}");
        assert!(pair[0] < pair[1], "in the playlist's order: {upcoming:?}");
    }
    let albums: HashSet<PathBuf> = upcoming.chunks(2).map(|pair| folder(pair[0])).collect();
    assert_eq!(albums.len(), 3, "{upcoming:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Stop after current: the song plays to its end and playback stops, the
/// option turning itself off; Play then goes on with the next song.
#[test]
fn stop_after_current_stops_at_the_end_of_the_song_then_turns_off() {
    let engine = PlaybackEngine::spawn();
    engine.send(EngineCommand::LoadPlaylist(vec![fixture(), fixture()]));
    drain_until_playlist_updated(&engine);
    // With a crossfade too: there's nothing to fade into.
    engine.send(EngineCommand::SetCrossfade(engine::CrossfadeSettings { seconds: 1.0, within_albums: true }));
    engine.send(EngineCommand::SetStopAfterCurrent(true));
    engine.send(EngineCommand::SetVolume(0.0));
    engine.send(EngineCommand::Play);
    let deadline = Instant::now() + TRACK_END_TIMEOUT;
    let (mut turned_off, mut stopped, mut changes) = (false, false, Vec::new());
    while !(turned_off && stopped) {
        assert!(Instant::now() < deadline, "off: {turned_off}, stopped: {stopped}, changes: {changes:?}");
        match engine.try_recv_event() {
            Some(EngineEvent::TrackChanged { index, .. }) => changes.push(index),
            Some(EngineEvent::StopAfterCurrentChanged(false)) => turned_off = true,
            Some(EngineEvent::PlaybackStateChanged(engine::PlaybackState::Stopped)) => stopped = true,
            Some(_) => {}
            None => std::thread::sleep(Duration::from_millis(5)),
        }
    }
    assert_eq!(changes, [0], "the second song never started");
    // Nothing more comes on its own.
    std::thread::sleep(Duration::from_millis(300));
    while let Some(event) = engine.try_recv_event() {
        assert!(!matches!(event, EngineEvent::TrackChanged { .. }), "{event:?}");
    }
    engine.send(EngineCommand::Play);
    assert_eq!(next_track_changed(&engine, Duration::from_secs(3)), 1);
}

/// Paused and played again while the end of the song is playing out, with
/// "stop after current" on: the song still stops at its end, rather than
/// the option being lost and the next song starting.
#[test]
fn stop_after_current_survives_a_pause_as_the_song_ends() {
    let engine = PlaybackEngine::spawn();
    engine.send(EngineCommand::LoadPlaylist(vec![fixture(), fixture()]));
    drain_until_playlist_updated(&engine);
    engine.send(EngineCommand::SetStopAfterCurrent(true));
    engine.send(EngineCommand::SetVolume(0.0));
    engine.send(EngineCommand::Play);
    let deadline = Instant::now() + TRACK_END_TIMEOUT;
    let (mut paused, mut back_on, mut stopped, mut changes) = (false, false, false, Vec::new());
    while !stopped {
        assert!(Instant::now() < deadline, "paused: {paused}, back on: {back_on}, changes: {changes:?}");
        match engine.try_recv_event() {
            Some(EngineEvent::TrackChanged { index, .. }) => changes.push(index),
            // The end is playing out: pause and play again, there.
            Some(EngineEvent::StopAfterCurrentChanged(false)) if !paused => {
                paused = true;
                engine.send(EngineCommand::Pause);
                engine.send(EngineCommand::Play);
            }
            Some(EngineEvent::StopAfterCurrentChanged(true)) if paused => back_on = true,
            Some(EngineEvent::PlaybackStateChanged(engine::PlaybackState::Stopped)) => {
                assert!(paused, "stopped before the pause got there");
                stopped = back_on;
            }
            Some(_) => {}
            None => std::thread::sleep(Duration::from_millis(1)),
        }
    }
    std::thread::sleep(Duration::from_millis(300));
    while let Some(event) = engine.try_recv_event() {
        if let EngineEvent::TrackChanged { index, .. } = event {
            changes.push(index);
        }
    }
    assert_eq!(changes, [0], "the second song never started");
}
