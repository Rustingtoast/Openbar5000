//! Exercises `RemoveIndex`/`ClearPlaylist` end-to-end through the real
//! playback thread, confirming the emitted `PlaylistUpdated` events reflect
//! the mutation (added alongside the "Open Folder"/"Properties" UI refinement,
//! which depends on this event always describing the playlist accurately).

use engine::{EngineCommand, EngineEvent, PlaybackEngine, PlaybackMode, PlaybackState};
use std::path::PathBuf;
use std::time::{Duration, Instant};

fn fixture() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/test_tone.wav")
}

/// Polls for the next `PlaylistUpdated` event, failing the test if none
/// arrives within a few seconds.
fn next_playlist_update(engine: &PlaybackEngine) -> (usize, Option<usize>) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        if let Some(EngineEvent::PlaylistUpdated {
            tracks,
            current_index,
            ..
        }) = engine.try_recv_event()
        {
            return (tracks.len(), current_index);
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("timed out waiting for PlaylistUpdated");
}

#[test]
fn remove_and_clear_update_the_playlist() {
    let engine = PlaybackEngine::spawn();

    engine.send(EngineCommand::LoadPlaylist(vec![fixture(), fixture()]));
    let (count, current) = next_playlist_update(&engine);
    assert_eq!(count, 2);
    assert_eq!(current, None);

    engine.send(EngineCommand::RemoveIndex(0));
    let (count, current) = next_playlist_update(&engine);
    assert_eq!(count, 1);
    assert_eq!(current, None);

    engine.send(EngineCommand::ClearPlaylist);
    let (count, current) = next_playlist_update(&engine);
    assert_eq!(count, 0);
    assert_eq!(current, None);
}

/// Polls for the next `TrackChanged` event (its `index`).
fn next_track_changed(engine: &PlaybackEngine) -> usize {
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        if let Some(EngineEvent::TrackChanged { index, .. }) = engine.try_recv_event() {
            return index;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("timed out waiting for TrackChanged");
}

#[test]
fn reorder_keeps_the_current_track_and_rejects_stale_orders() {
    let engine = PlaybackEngine::spawn();

    engine.send(EngineCommand::LoadPlaylist(vec![
        fixture(),
        fixture(),
        fixture(),
    ]));
    next_playlist_update(&engine);
    engine.send(EngineCommand::PlayIndex(0));
    assert_eq!(next_track_changed(&engine), 0);

    engine.send(EngineCommand::ReorderPlaylist(vec![2, 0, 1]));
    let (count, current) = next_playlist_update(&engine);
    assert_eq!(count, 3);
    assert_eq!(current, Some(1));

    // Wrong length (computed against an older playlist): ignored, so the
    // next update seen is the one from the clear below.
    engine.send(EngineCommand::ReorderPlaylist(vec![1, 0]));
    engine.send(EngineCommand::ClearPlaylist);
    assert_eq!(next_playlist_update(&engine), (0, None));
}

#[test]
fn queued_tracks_play_before_the_normal_order() {
    let engine = PlaybackEngine::spawn();

    engine.send(EngineCommand::LoadPlaylist(vec![
        fixture(),
        fixture(),
        fixture(),
    ]));
    next_playlist_update(&engine);
    engine.send(EngineCommand::EnqueueIndex(2));
    engine.send(EngineCommand::PlayIndex(0));
    assert_eq!(next_track_changed(&engine), 0);

    engine.send(EngineCommand::Next);
    assert_eq!(next_track_changed(&engine), 2);
    // The queue was a detour: Previous goes back to where the playlist
    // was, and Next carries on from there.
    engine.send(EngineCommand::Previous);
    assert_eq!(next_track_changed(&engine), 0);
    engine.send(EngineCommand::Next);
    assert_eq!(next_track_changed(&engine), 1);
}

/// The next `QueueUpdated`: what's queued and what follows it.
fn next_queue_update(engine: &PlaybackEngine) -> (Vec<usize>, Vec<usize>) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        if let Some(EngineEvent::QueueUpdated { queued, upcoming }) = engine.try_recv_event() {
            return (queued, upcoming);
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("timed out waiting for QueueUpdated");
}

/// Waits until the engine reports this queue (earlier updates passed over).
fn wait_for_queue(engine: &PlaybackEngine, queued: &[usize], upcoming: &[usize]) {
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut last = None;
    while Instant::now() < deadline {
        let update = next_queue_update(engine);
        if update.0 == queued && update.1 == upcoming {
            return;
        }
        last = Some(update);
    }
    panic!("queue never became {queued:?} then {upcoming:?}; last {last:?}");
}

#[test]
fn after_the_queue_the_playlist_goes_on_from_where_it_was() {
    let engine = PlaybackEngine::spawn();
    engine.send(EngineCommand::LoadPlaylist(vec![fixture(); 5]));
    next_playlist_update(&engine);
    engine.send(EngineCommand::PlayIndex(1));
    assert_eq!(next_track_changed(&engine), 1);

    engine.send(EngineCommand::EnqueueIndex(4));
    wait_for_queue(&engine, &[4], &[2, 3, 4]);
    engine.send(EngineCommand::Next);
    assert_eq!(next_track_changed(&engine), 4);
    // Track 4 came from the queue: the playlist still goes on after 1.
    wait_for_queue(&engine, &[], &[2, 3, 4]);
    engine.send(EngineCommand::Next);
    assert_eq!(next_track_changed(&engine), 2);
}

#[test]
fn the_playlist_goes_on_from_its_start_when_the_track_the_queue_left_from_was_the_first_and_is_removed() {
    let engine = PlaybackEngine::spawn();
    engine.send(EngineCommand::LoadPlaylist(vec![fixture(); 5]));
    next_playlist_update(&engine);
    engine.send(EngineCommand::PlayIndex(0));
    assert_eq!(next_track_changed(&engine), 0);
    engine.send(EngineCommand::EnqueueIndex(3));
    engine.send(EngineCommand::Next);
    assert_eq!(next_track_changed(&engine), 3);

    // The track the queue left from goes: the queued one playing is now 2,
    // and the playlist goes on from the old track 1, now the first.
    engine.send(EngineCommand::RemoveIndex(0));
    wait_for_queue(&engine, &[], &[0, 1, 2, 3]);
    engine.send(EngineCommand::Next);
    assert_eq!(next_track_changed(&engine), 0);
}

#[test]
fn previous_from_the_queue_goes_to_the_first_track_when_the_one_it_left_from_is_gone() {
    let engine = PlaybackEngine::spawn();
    engine.send(EngineCommand::LoadPlaylist(vec![fixture(); 5]));
    next_playlist_update(&engine);
    engine.send(EngineCommand::PlayIndex(0));
    assert_eq!(next_track_changed(&engine), 0);
    engine.send(EngineCommand::EnqueueIndex(3));
    engine.send(EngineCommand::Next);
    assert_eq!(next_track_changed(&engine), 3);

    engine.send(EngineCommand::RemoveIndex(0));
    engine.send(EngineCommand::Previous);
    assert_eq!(next_track_changed(&engine), 0);
}

#[test]
fn the_queue_reorders_plays_and_clears() {
    let engine = PlaybackEngine::spawn();
    engine.send(EngineCommand::LoadPlaylist(vec![fixture(); 5]));
    next_playlist_update(&engine);
    engine.send(EngineCommand::PlayIndex(0));
    assert_eq!(next_track_changed(&engine), 0);
    engine.send(EngineCommand::Pause);

    engine.send(EngineCommand::EnqueueIndex(2));
    engine.send(EngineCommand::EnqueueIndex(3));
    engine.send(EngineCommand::EnqueueNext(4));
    wait_for_queue(&engine, &[4, 2, 3], &[1, 2, 3, 4]);

    engine.send(EngineCommand::MoveQueued { from: 0, to: 2 });
    wait_for_queue(&engine, &[2, 3, 4], &[1, 2, 3, 4]);
    // Out of range: nothing changes, so the next update is the removal's.
    engine.send(EngineCommand::MoveQueued { from: 0, to: 9 });
    engine.send(EngineCommand::RemoveQueued(1));
    assert_eq!(next_queue_update(&engine), (vec![2, 4], vec![1, 2, 3, 4]));

    engine.send(EngineCommand::PlayQueued(1));
    assert_eq!(next_track_changed(&engine), 4);
    wait_for_queue(&engine, &[2], &[1, 2, 3, 4]);

    engine.send(EngineCommand::ClearQueue);
    wait_for_queue(&engine, &[], &[1, 2, 3, 4]);
    // The third along: 1 and 2 are passed over.
    engine.send(EngineCommand::PlayUpcoming { position: 2, index: 3 });
    assert_eq!(next_track_changed(&engine), 3);
    wait_for_queue(&engine, &[], &[4]);
}

#[test]
fn repeat_all_lists_every_other_track_round_to_this_one() {
    let engine = PlaybackEngine::spawn();
    engine.send(EngineCommand::LoadPlaylist(vec![fixture(); 4]));
    next_playlist_update(&engine);
    engine.send(EngineCommand::SetPlaybackMode(PlaybackMode::RepeatAll));
    engine.send(EngineCommand::PlayIndex(2));
    assert_eq!(next_track_changed(&engine), 2);
    wait_for_queue(&engine, &[], &[3, 0, 1]);
}

/// The next `PlaylistUpdated`'s track count, current index and playlist id.
fn next_update_with_id(engine: &PlaybackEngine) -> (usize, Option<usize>, i64) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        if let Some(EngineEvent::PlaylistUpdated { tracks, current_index, playlist_id }) =
            engine.try_recv_event()
        {
            return (tracks.len(), current_index, playlist_id);
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("timed out waiting for PlaylistUpdated");
}

#[test]
fn several_tracks_go_in_one_removal() {
    let engine = PlaybackEngine::spawn();
    engine.send(EngineCommand::LoadPlaylist(vec![fixture(), fixture(), fixture(), fixture()]));
    next_playlist_update(&engine);
    engine.send(EngineCommand::RemoveIndices(vec![0, 2, 2, 3]));
    let (count, _) = next_playlist_update(&engine);
    assert_eq!(count, 1);
}

#[test]
fn switching_playlists_keeps_the_song_playing_and_names_the_playlist() {
    // A second file, so one playlist can lack the song that's playing.
    let other = std::env::temp_dir().join(format!("openbar5000-switch-{}.wav", std::process::id()));
    std::fs::copy(fixture(), &other).unwrap();

    let engine = PlaybackEngine::spawn();
    engine.send(EngineCommand::SwitchPlaylist { id: 7, paths: vec![fixture(), other.clone()] });
    assert_eq!(next_update_with_id(&engine), (2, None, 7));
    engine.send(EngineCommand::PlayIndex(0));
    assert_eq!(next_track_changed(&engine), 0);

    // The playing song is in the new playlist too: it's the current one.
    engine.send(EngineCommand::SwitchPlaylist { id: 8, paths: vec![other.clone(), fixture()] });
    assert_eq!(next_update_with_id(&engine), (2, Some(1), 8));

    // It isn't: nothing is current, but playback isn't stopped.
    engine.send(EngineCommand::SwitchPlaylist { id: 9, paths: vec![other.clone()] });
    assert_eq!(next_update_with_id(&engine), (1, None, 9));
    let stopped = std::iter::from_fn(|| engine.try_recv_event())
        .any(|event| matches!(event, EngineEvent::PlaybackStateChanged(engine::PlaybackState::Stopped)));
    assert!(!stopped, "switching playlists must not stop playback");

    std::fs::remove_file(&other).unwrap();
}

#[test]
fn play_library_reports_the_throwaway_playlist_id_and_plays_the_picked_track() {
    let engine = PlaybackEngine::spawn();

    // The media library plays a whole album (here three copies of the
    // fixture) starting at the double-clicked track, and must report
    // `TEMP_PLAYLIST_ID` so the app knows not to save it over a named
    // playlist (issue #37).
    engine.send(EngineCommand::PlayLibrary {
        paths: vec![fixture(), fixture(), fixture()],
        start: 1,
    });
    let (count, current, id) = next_update_with_id(&engine);
    assert_eq!(count, 3);
    assert_eq!(current, None);
    assert_eq!(id, engine::TEMP_PLAYLIST_ID);

    assert_eq!(next_track_changed(&engine), 1);
}

/// Every event until one matches `done` (included), failing the test if
/// none does within a few seconds.
fn events_until(engine: &PlaybackEngine, done: impl Fn(&EngineEvent) -> bool) -> Vec<EngineEvent> {
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut events = Vec::new();
    while Instant::now() < deadline {
        match engine.try_recv_event() {
            // What plays next is reported apart from playback itself.
            Some(EngineEvent::QueueUpdated { .. }) => {}
            Some(event) => {
                let finished = done(&event);
                events.push(event);
                if finished {
                    return events;
                }
            }
            None => std::thread::sleep(Duration::from_millis(10)),
        }
    }
    panic!("timed out; got {events:?}");
}

/// Every event arriving within `wait`.
fn events_for(engine: &PlaybackEngine, wait: Duration) -> Vec<EngineEvent> {
    std::thread::sleep(wait);
    std::iter::from_fn(|| engine.try_recv_event())
        .filter(|event| !matches!(event, EngineEvent::QueueUpdated { .. }))
        .collect()
}

fn is_state(event: &EngineEvent, state: PlaybackState) -> bool {
    matches!(event, EngineEvent::PlaybackStateChanged(s) if *s == state)
}

/// A muted engine holding `count` copies of the fixture.
fn engine_with_tracks(count: usize) -> PlaybackEngine {
    let engine = PlaybackEngine::spawn();
    engine.send(EngineCommand::SetVolume(0.0));
    engine.send(EngineCommand::LoadPlaylist(vec![fixture(); count]));
    next_playlist_update(&engine);
    engine
}

const RANDOM: EngineCommand = EngineCommand::PlayRandom { among: None };

#[test]
fn play_random_starts_another_track_from_the_playlist() {
    let engine = PlaybackEngine::spawn();
    engine.send(EngineCommand::SetVolume(0.0));

    // Nothing to pick from: nothing happens.
    engine.send(RANDOM);
    let reacted = events_for(&engine, Duration::from_millis(200)).iter().any(|event| {
        matches!(event, EngineEvent::TrackChanged { .. } | EngineEvent::PlaybackStateChanged(_))
    });
    assert!(!reacted, "Random on an empty playlist must do nothing");

    engine.send(EngineCommand::LoadPlaylist(vec![fixture(); 3]));
    next_playlist_update(&engine);

    // From a stop, it plays.
    engine.send(RANDOM);
    let events = events_until(&engine, |e| is_state(e, PlaybackState::Playing));
    let mut current = events
        .iter()
        .find_map(|e| match e {
            EngineEvent::TrackChanged { index, .. } => Some(*index),
            _ => None,
        })
        .expect("Random from a stop loads a track");
    assert!(current < 3);

    // Once one plays, Random always moves to a different one.
    for _ in 0..10 {
        engine.send(RANDOM);
        let next = next_track_changed(&engine);
        assert!(next < 3);
        assert_ne!(next, current, "Random replayed the track that was playing");
        current = next;
    }
}

#[test]
fn play_random_only_picks_among_the_tracks_given() {
    let engine = engine_with_tracks(5);
    engine.send(EngineCommand::PlayIndex(0));
    assert_eq!(next_track_changed(&engine), 0);

    // Track 0 plays but isn't among them (a search hides it): any of them.
    // Then, never the one playing: they alternate. 9 is stale, ignored.
    let among = || EngineCommand::PlayRandom { among: Some(vec![1, 3, 9]) };
    engine.send(among());
    let mut current = next_track_changed(&engine);
    assert!(current == 1 || current == 3);
    for _ in 0..6 {
        engine.send(among());
        let next = next_track_changed(&engine);
        assert_eq!(next, 4 - current);
        current = next;
    }

    // Nothing to pick from: nothing happens.
    engine.send(EngineCommand::PlayRandom { among: Some(vec![]) });
    let reacted = events_for(&engine, Duration::from_millis(200))
        .iter()
        .any(|e| matches!(e, EngineEvent::TrackChanged { .. }));
    assert!(!reacted, "Random with nothing showing must do nothing");
}

#[test]
fn play_random_while_paused_changes_the_track_but_stays_paused() {
    let engine = engine_with_tracks(3);
    engine.send(EngineCommand::PlayIndex(0));
    assert_eq!(next_track_changed(&engine), 0);
    engine.send(EngineCommand::Pause);
    events_until(&engine, |e| is_state(e, PlaybackState::Paused));

    engine.send(RANDOM);
    assert_ne!(next_track_changed(&engine), 0);
    let started = events_for(&engine, Duration::from_millis(300))
        .iter()
        .any(|e| is_state(e, PlaybackState::Playing));
    assert!(!started, "Random started a paused player, unlike Next");
}

/// The states the engine reports over `wait`, in order.
fn states_for(engine: &PlaybackEngine, wait: Duration) -> Vec<PlaybackState> {
    events_for(engine, wait)
        .into_iter()
        .filter_map(|e| match e {
            EngineEvent::PlaybackStateChanged(state) => Some(state),
            _ => None,
        })
        .collect()
}

#[test]
fn toggles_close_together_each_count() {
    let engine = engine_with_tracks(3);
    engine.send(EngineCommand::PlayIndex(0));
    assert_eq!(next_track_changed(&engine), 0);
    events_until(&engine, |e| is_state(e, PlaybackState::Playing));

    // Twice at once (a double click): paused, then playing again.
    engine.send(EngineCommand::TogglePlayPause);
    engine.send(EngineCommand::TogglePlayPause);
    assert_eq!(states_for(&engine, Duration::from_millis(300)), [PlaybackState::Paused, PlaybackState::Playing]);
    // Three times: paused at the end.
    for _ in 0..3 {
        engine.send(EngineCommand::TogglePlayPause);
    }
    assert_eq!(
        states_for(&engine, Duration::from_millis(300)).last(),
        Some(&PlaybackState::Paused)
    );
    // From a stop: plays.
    engine.send(EngineCommand::Stop);
    engine.send(EngineCommand::TogglePlayPause);
    assert_eq!(states_for(&engine, Duration::from_millis(300)), [PlaybackState::Stopped, PlaybackState::Playing]);
}

#[test]
fn play_random_after_a_stop_can_pick_the_last_track() {
    let engine = engine_with_tracks(2);
    let mut last = None;
    let mut picked_last = false;
    // Two tracks: from a stop each comes up half the time, so the last
    // one turns up within 30 tries but for a 1 in 2^30 chance.
    for _ in 0..30 {
        engine.send(EngineCommand::Stop);
        engine.send(RANDOM);
        let pick = next_track_changed(&engine);
        picked_last |= Some(pick) == last;
        last = Some(pick);
    }
    assert!(picked_last, "after a stop, Random never picked the track stopped on");
}

#[test]
fn play_random_in_shuffle_mode_carries_the_shuffle_on() {
    let engine = engine_with_tracks(4);
    engine.send(EngineCommand::SetPlaybackMode(PlaybackMode::Shuffle));
    engine.send(EngineCommand::PlayIndex(2));
    assert_eq!(next_track_changed(&engine), 2);

    // Random never brings back a track this cycle already played: the
    // starting track and three Randoms are all four.
    let mut heard = vec![2];
    for _ in 0..3 {
        engine.send(RANDOM);
        heard.push(next_track_changed(&engine));
    }
    let mut sorted = heard.clone();
    sorted.sort_unstable();
    assert_eq!(sorted, vec![0, 1, 2, 3], "a track came back within the cycle: {heard:?}");

    // And Previous still goes back through them.
    engine.send(EngineCommand::Previous);
    assert_eq!(next_track_changed(&engine), heard[2]);
}

/// A muted engine playing track 0 of [fixture, missing file, fixture].
fn engine_with_a_missing_track(name: &str) -> PlaybackEngine {
    let missing = std::env::temp_dir().join(format!("openbar5000-{name}-{}.wav", std::process::id()));
    let engine = PlaybackEngine::spawn();
    engine.send(EngineCommand::SetVolume(0.0));
    engine.send(EngineCommand::LoadPlaylist(vec![fixture(), missing, fixture()]));
    next_playlist_update(&engine);
    engine.send(EngineCommand::PlayIndex(0));
    assert_eq!(next_track_changed(&engine), 0);
    events_until(&engine, |e| is_state(e, PlaybackState::Playing));
    engine
}

#[test]
fn a_track_that_cant_be_opened_leaves_the_one_playing_alone() {
    let engine = engine_with_a_missing_track("missing-pick");
    engine.send(EngineCommand::PlayIndex(1));
    let events = events_until(&engine, |e| matches!(e, EngineEvent::Error(_)));
    let later = events_for(&engine, Duration::from_millis(300));
    let changed = events.iter().chain(&later).any(|e| {
        matches!(e, EngineEvent::TrackChanged { .. } | EngineEvent::PlaybackStateChanged(_))
    });
    assert!(!changed, "a failed pick changed playback: {events:?} {later:?}");
}

/// `events` but a song's loudness, measured in the background: it comes
/// whenever the measuring is done (late, on a slow machine).
fn without_measurements(events: Vec<EngineEvent>) -> Vec<EngineEvent> {
    events.into_iter().filter(|e| !matches!(e, EngineEvent::LoudnessMeasured(_))).collect()
}

#[test]
fn next_skips_a_track_that_cant_be_opened() {
    let engine = engine_with_a_missing_track("missing-next");
    engine.send(EngineCommand::Next);
    // The track change, then the error for the skipped file (so the
    // status bar ends on it), and no stop in between.
    let events = without_measurements(events_until(&engine, |e| matches!(e, EngineEvent::Error(_))));
    assert!(
        matches!(events.as_slice(), [EngineEvent::TrackChanged { index: 2, .. }, EngineEvent::Error(_)]),
        "{events:?}"
    );
}

#[test]
fn next_skipping_a_track_while_paused_stays_paused() {
    let engine = engine_with_a_missing_track("missing-paused");
    engine.send(EngineCommand::Pause);
    events_until(&engine, |e| is_state(e, PlaybackState::Paused));
    engine.send(EngineCommand::Next);
    let events = without_measurements(events_until(&engine, |e| matches!(e, EngineEvent::Error(_))));
    assert!(matches!(events.first(), Some(EngineEvent::TrackChanged { index: 2, .. })), "{events:?}");
    let later = events_for(&engine, Duration::from_millis(300));
    assert!(
        !events.iter().chain(&later).any(|e| matches!(e, EngineEvent::PlaybackStateChanged(_))),
        "skipping while paused changed the state: {events:?} {later:?}"
    );
}

/// A music folder added to the library comes into the playlist: its songs
/// not there yet, after what's there, the song playing kept. Added again,
/// nothing doubles.
#[test]
fn append_folder_adds_only_whats_new_and_keeps_the_song_playing() {
    let dir = std::env::temp_dir().join(format!("openbar5000-append-folder-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("disc 2")).unwrap();
    let a = dir.join("a.wav");
    let b = dir.join("disc 2/b.wav");
    std::fs::copy(fixture(), &a).unwrap();
    std::fs::copy(fixture(), &b).unwrap();
    std::fs::write(dir.join("cover.jpg"), b"").unwrap();
    // A CUE album of two songs, in the playlist as its songs.
    std::fs::create_dir_all(dir.join("album")).unwrap();
    std::fs::copy(fixture(), dir.join("album/album.wav")).unwrap();
    let sheet = "FILE \"album.wav\" WAVE\n  TRACK 01 AUDIO\n    INDEX 01 00:00:00\n  TRACK 02 AUDIO\n    INDEX 01 00:00:10\n";
    std::fs::write(dir.join("album/album.cue"), sheet).unwrap();

    let engine = PlaybackEngine::spawn();
    // Already in the playlist: another song, and one from the folder.
    engine.send(EngineCommand::LoadPlaylist(vec![fixture(), a.clone()]));
    assert_eq!(next_playlist_update(&engine), (2, None));
    engine.send(EngineCommand::PlayIndex(0));
    assert_eq!(next_track_changed(&engine), 0);

    engine.send(EngineCommand::AppendFolder(dir.clone()));
    // b and the album's two songs are new; the first song still plays.
    assert_eq!(next_playlist_update(&engine), (5, Some(0)));

    // Again: nothing new -- the album included -- so the playlist is left
    // alone.
    engine.send(EngineCommand::AppendFolder(dir.clone()));
    engine.send(EngineCommand::RemoveIndex(4));
    assert_eq!(next_playlist_update(&engine), (4, Some(0)));

    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_shuffled_pick_that_cant_be_opened_leaves_the_shuffle_as_it_was() {
    let missing = std::env::temp_dir().join(format!("openbar5000-missing-shuffle-{}.wav", std::process::id()));
    let engine = PlaybackEngine::spawn();
    engine.send(EngineCommand::SetVolume(0.0));
    engine.send(EngineCommand::LoadPlaylist(vec![fixture(), fixture(), fixture(), fixture(), fixture(), missing]));
    next_playlist_update(&engine);
    engine.send(EngineCommand::PlayIndex(0));
    assert_eq!(next_track_changed(&engine), 0);
    events_for(&engine, Duration::from_millis(300));
    engine.send(EngineCommand::SetPlaybackMode(PlaybackMode::Shuffle));
    let (_, upcoming) = next_queue_update(&engine);
    let at = upcoming.iter().position(|&i| i == 5).unwrap();
    engine.send(EngineCommand::PlayUpcoming { position: at, index: 5 });
    events_until(&engine, |e| matches!(e, EngineEvent::Error(_)));
    // The songs before it are still to come: Next plays the first of them
    // (or, the missing one first, skips it to the one after).
    engine.send(EngineCommand::Next);
    let expected = if at == 0 { upcoming[1] } else { upcoming[0] };
    assert_eq!(next_track_changed(&engine), expected, "upcoming {upcoming:?}, picked the missing one at {at}");
}

#[test]
fn an_upcoming_pick_plays_the_song_shown_even_if_the_list_moved_on() {
    let engine = PlaybackEngine::spawn();
    engine.send(EngineCommand::SetVolume(0.0));
    engine.send(EngineCommand::LoadPlaylist(vec![fixture(); 5]));
    next_playlist_update(&engine);
    engine.send(EngineCommand::PlayIndex(0));
    assert_eq!(next_track_changed(&engine), 0);
    engine.send(EngineCommand::Pause);
    wait_for_queue(&engine, &[], &[1, 2, 3, 4]);
    // Shown when 3 was second along (a song since ended): 3 still plays.
    engine.send(EngineCommand::PlayUpcoming { position: 1, index: 3 });
    assert_eq!(next_track_changed(&engine), 3);
    wait_for_queue(&engine, &[], &[4]);
    // A song no longer to come: nothing.
    engine.send(EngineCommand::PlayUpcoming { position: 0, index: 1 });
    let events = events_for(&engine, Duration::from_millis(300));
    assert!(!events.iter().any(|e| matches!(e, EngineEvent::TrackChanged { .. })), "{events:?}");
}
