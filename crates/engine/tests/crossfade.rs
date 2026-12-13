//! Crossfading through the real playback thread: when the next song starts
//! (a fade before the end, or at it when there's to be no fade), and that
//! the queue, the playback modes and songs that won't open go on as they do
//! without one.

use engine::{CrossfadeSettings, EngineCommand, EngineEvent, PlaybackEngine, PlaybackMode};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// A folder of its own for `test`, emptied.
fn scratch(test: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("openbar5000-crossfade-{test}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A 16-bit stereo 44.1 kHz WAV of a quiet tone, `seconds` long.
fn song(dir: &Path, name: &str, seconds: f32) -> PathBuf {
    song_at(dir, name, seconds, 44_100)
}

/// [`song`] at another sample rate.
fn song_at(dir: &Path, name: &str, seconds: f32, rate: u32) -> PathBuf {
    let frames = (rate as f32 * seconds) as u32;
    let mut data = Vec::with_capacity(frames as usize * 4);
    for i in 0..frames {
        let s = 0.1 * (2.0 * std::f32::consts::PI * 440.0 * i as f32 / rate as f32).sin();
        let v = ((s * i16::MAX as f32) as i16).to_le_bytes();
        data.extend_from_slice(&v);
        data.extend_from_slice(&v);
    }
    let mut bytes = b"RIFF".to_vec();
    bytes.extend_from_slice(&(36 + data.len() as u32).to_le_bytes());
    bytes.extend_from_slice(b"WAVEfmt ");
    for field in [16u32.to_le_bytes().to_vec(), 1u16.to_le_bytes().to_vec(), 2u16.to_le_bytes().to_vec()] {
        bytes.extend_from_slice(&field);
    }
    bytes.extend_from_slice(&rate.to_le_bytes());
    bytes.extend_from_slice(&(rate * 4).to_le_bytes());
    bytes.extend_from_slice(&4u16.to_le_bytes());
    bytes.extend_from_slice(&16u16.to_le_bytes());
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&(data.len() as u32).to_le_bytes());
    bytes.extend_from_slice(&data);
    let path = dir.join(name);
    std::fs::write(&path, bytes).unwrap();
    path
}

/// Tags `path` as a song of `album` by `artist`.
fn tag_album(path: &Path, album: &str, artist: &str) {
    use lofty::config::WriteOptions;
    use lofty::prelude::Accessor;
    use lofty::tag::{Tag, TagExt, TagType};
    let mut tag = Tag::new(TagType::Id3v2);
    tag.set_album(album.to_string());
    tag.set_artist(artist.to_string());
    tag.save_to_path(path, WriteOptions::default()).unwrap();
}

/// Starts `paths` playing with `setup` sent first; returns the engine once
/// the first song has started.
fn playing(paths: Vec<PathBuf>, setup: Vec<EngineCommand>) -> PlaybackEngine {
    let engine = PlaybackEngine::spawn();
    for command in setup {
        engine.send(command);
    }
    engine.send(EngineCommand::LoadPlaylist(paths));
    wait_for(&engine, Duration::from_secs(10), |event| matches!(event, EngineEvent::PlaylistUpdated { .. }));
    engine.send(EngineCommand::SetVolume(0.0));
    engine.send(EngineCommand::Play);
    engine
}

/// Waits for an event `matches` takes, failing after `timeout`. Errors are
/// collected on the way.
fn wait_for(engine: &PlaybackEngine, timeout: Duration, mut matches: impl FnMut(&EngineEvent) -> bool) -> EngineEvent {
    let deadline = Instant::now() + timeout;
    loop {
        match engine.try_recv_event() {
            Some(event) if matches(&event) => return event,
            Some(_) => {}
            None if Instant::now() > deadline => panic!("waited {timeout:?} for an event"),
            None => std::thread::sleep(Duration::from_millis(2)),
        }
    }
}

/// The songs started, in order -- `count` of them -- each with how far
/// the song before it had been heard when it started, and the errors said
/// on the way.
///
/// How far was heard, not how long it took: the engine's clock never runs
/// ahead of what has been decoded, so a song crossfaded out is heard no
/// further than where its fade began, however slowly a busy machine runs
/// the test. (Timed by the wall clock instead, a loaded CI runner made
/// songs take seconds longer than they last.)
fn songs_started(engine: &PlaybackEngine, count: usize) -> (Vec<(usize, Duration)>, Vec<String>) {
    let mut started = Vec::new();
    let mut errors = Vec::new();
    let mut heard = Duration::ZERO;
    let deadline = Instant::now() + Duration::from_secs(12 * count as u64);
    while started.len() < count {
        assert!(Instant::now() < deadline, "only {started:?} started; errors: {errors:?}");
        match engine.try_recv_event() {
            Some(EngineEvent::TrackChanged { index, .. }) => {
                started.push((index, heard));
                heard = Duration::ZERO;
            }
            Some(EngineEvent::Error(e)) => errors.push(e),
            Some(_) => {}
            None => {
                heard = heard.max(engine.clock().position());
                std::thread::sleep(Duration::from_millis(2));
            }
        }
    }
    (started, errors)
}

fn crossfade(seconds: f32, within_albums: bool) -> EngineCommand {
    EngineCommand::SetCrossfade(CrossfadeSettings { seconds, within_albums })
}

/// How far the first song was heard before the second started.
fn gap(started: &[(usize, Duration)]) -> Duration {
    started[1].1
}

/// 5 s songs: the second starts a 2 s fade before the first ends, when 3 s
/// of it are decoded -- heard no further than that. With no fade it starts
/// once all 5 s are decoded, the first heard to within the output's buffer
/// (well under a second) of its end.
const SONG: f32 = 5.0;
const FADE: f32 = 2.0;
/// Between the two: started early enough to be crossfading.
const FADED_BEFORE: Duration = Duration::from_millis(3600);

#[test]
fn the_next_song_starts_a_fade_before_the_end() {
    let dir = scratch("starts");
    let songs = vec![song(&dir, "a.wav", SONG), song(&dir, "b.wav", SONG)];
    let engine = playing(songs, vec![crossfade(FADE, false)]);
    let (started, errors) = songs_started(&engine, 2);
    assert_eq!(started.iter().map(|s| s.0).collect::<Vec<_>>(), [0, 1]);
    assert!(gap(&started) < FADED_BEFORE, "{:?}", gap(&started));
    assert!(gap(&started) > Duration::from_millis(1000), "not straight away: {:?}", gap(&started));
    assert!(errors.is_empty(), "{errors:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn with_no_fade_the_next_song_starts_at_the_end() {
    let dir = scratch("off");
    let songs = vec![song(&dir, "a.wav", SONG), song(&dir, "b.wav", SONG)];
    let engine = playing(songs, vec![crossfade(0.0, false)]);
    let (started, _) = songs_started(&engine, 2);
    assert!(gap(&started) > FADED_BEFORE, "{:?}", gap(&started));
    let _ = std::fs::remove_dir_all(&dir);
}

/// Songs of the same album don't crossfade, unless asked to.
#[test]
fn songs_of_the_same_album_crossfade_only_when_asked() {
    let dir = scratch("album");
    let songs = vec![song(&dir, "a.wav", SONG), song(&dir, "b.wav", SONG)];
    for path in &songs {
        tag_album(path, "Live at Home", "The Testers");
    }
    let engine = playing(songs.clone(), vec![crossfade(FADE, false)]);
    let (started, _) = songs_started(&engine, 2);
    assert!(gap(&started) > FADED_BEFORE, "same album, not asked: {:?}", gap(&started));

    let engine = playing(songs, vec![crossfade(FADE, true)]);
    let (started, _) = songs_started(&engine, 2);
    assert!(gap(&started) < FADED_BEFORE, "asked: {:?}", gap(&started));
    let _ = std::fs::remove_dir_all(&dir);
}

/// Another album (or one by another artist): crossfaded.
#[test]
fn songs_of_other_albums_crossfade() {
    let dir = scratch("other-album");
    let songs = vec![song(&dir, "a.wav", SONG), song(&dir, "b.wav", SONG)];
    tag_album(&songs[0], "Live at Home", "The Testers");
    tag_album(&songs[1], "Live at Home", "Someone Else");
    let engine = playing(songs, vec![crossfade(FADE, false)]);
    let (started, _) = songs_started(&engine, 2);
    assert!(gap(&started) < FADED_BEFORE, "{:?}", gap(&started));
    let _ = std::fs::remove_dir_all(&dir);
}

/// A next song shorter than twice the fade isn't crossfaded into (it would
/// be all fade): it starts at the end.
#[test]
fn a_song_too_short_for_the_fade_starts_at_the_end() {
    let dir = scratch("short");
    let songs = vec![song(&dir, "a.wav", SONG), song(&dir, "b.wav", 1.5)];
    let engine = playing(songs, vec![crossfade(FADE, false)]);
    let (started, _) = songs_started(&engine, 2);
    assert!(gap(&started) > FADED_BEFORE, "{:?}", gap(&started));
    let _ = std::fs::remove_dir_all(&dir);
}

/// A song queued plays next, crossfaded into; then the playlist goes on
/// from where it was, as without a fade.
#[test]
fn a_queued_song_is_crossfaded_into_and_the_playlist_goes_on_after_it() {
    let dir = scratch("queue");
    let songs = vec![song(&dir, "a.wav", SONG), song(&dir, "b.wav", SONG), song(&dir, "c.wav", SONG)];
    let engine = playing(songs, vec![crossfade(FADE, false)]);
    engine.send(EngineCommand::EnqueueIndex(2));
    let (started, errors) = songs_started(&engine, 3);
    assert_eq!(started.iter().map(|s| s.0).collect::<Vec<_>>(), [0, 2, 1]);
    assert!(gap(&started) < FADED_BEFORE, "{:?}", gap(&started));
    assert!(started[2].1 < FADED_BEFORE, "{:?}", started[2].1);
    assert!(errors.is_empty(), "{errors:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The next song won't open: no crossfade -- the song ends, the broken one
/// is said and passed over, and the one after it plays.
#[test]
fn a_next_song_that_wont_open_is_passed_over_at_the_end() {
    let dir = scratch("broken");
    let broken = dir.join("broken.wav");
    std::fs::write(&broken, b"not a song at all").unwrap();
    let songs = vec![song(&dir, "a.wav", SONG), broken, song(&dir, "c.wav", SONG)];
    let engine = playing(songs, vec![crossfade(FADE, false)]);
    let (started, mut errors) = songs_started(&engine, 2);
    // What was skipped is said just after the change.
    let deadline = Instant::now() + Duration::from_millis(500);
    while Instant::now() < deadline {
        match engine.try_recv_event() {
            Some(EngineEvent::Error(e)) => errors.push(e),
            Some(_) => {}
            None => std::thread::sleep(Duration::from_millis(2)),
        }
    }
    assert_eq!(started.iter().map(|s| s.0).collect::<Vec<_>>(), [0, 2]);
    assert!(gap(&started) > FADED_BEFORE, "{:?}", gap(&started));
    assert_eq!(errors.iter().filter(|e| e.contains("broken.wav")).count(), 1, "said once: {errors:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Shuffle with crossfading: every song once a cycle, each crossfaded into.
#[test]
fn shuffle_plays_every_song_once_a_cycle_crossfaded() {
    let dir = scratch("shuffle");
    let songs = vec![song(&dir, "a.wav", SONG), song(&dir, "b.wav", SONG), song(&dir, "c.wav", SONG)];
    let engine = playing(songs, vec![crossfade(FADE, false), EngineCommand::SetPlaybackMode(PlaybackMode::Shuffle)]);
    let (started, errors) = songs_started(&engine, 3);
    let mut order: Vec<usize> = started.iter().map(|s| s.0).collect();
    order.sort();
    assert_eq!(order, [0, 1, 2], "{started:?}");
    for (_, heard) in &started[1..] {
        assert!(*heard < FADED_BEFORE, "{heard:?}");
    }
    assert!(errors.is_empty(), "{errors:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// RepeatOne: the song crossfades into itself.
#[test]
fn repeat_one_crossfades_a_song_into_itself() {
    let dir = scratch("repeat-one");
    let songs = vec![song(&dir, "a.wav", SONG), song(&dir, "b.wav", SONG)];
    let engine = playing(songs, vec![crossfade(FADE, false), EngineCommand::SetPlaybackMode(PlaybackMode::RepeatOne)]);
    let (started, _) = songs_started(&engine, 2);
    assert_eq!(started.iter().map(|s| s.0).collect::<Vec<_>>(), [0, 0]);
    assert!(gap(&started) < FADED_BEFORE, "{:?}", gap(&started));
    let _ = std::fs::remove_dir_all(&dir);
}

/// The last song: nothing to crossfade into, so it plays to its end and
/// playback stops.
#[test]
fn the_last_song_plays_to_its_end_and_stops() {
    let dir = scratch("last");
    let engine = playing(vec![song(&dir, "a.wav", 2.0)], vec![crossfade(FADE, false)]);
    let started = Instant::now();
    wait_for(&engine, Duration::from_secs(8), |event| {
        matches!(event, EngineEvent::PlaybackStateChanged(engine::PlaybackState::Stopped))
    });
    assert!(started.elapsed() > Duration::from_millis(1500), "stopped early: {:?}", started.elapsed());
    let _ = std::fs::remove_dir_all(&dir);
}

/// A song followed by one of another sample rate (the output stream is
/// made anew for it): the first is heard to its end, not cut off by what
/// the old stream still held being thrown away -- the next starts no
/// sooner than the first lasts.
#[test]
fn a_song_is_heard_to_its_end_before_one_of_another_rate() {
    let dir = scratch("rates");
    let songs = vec![song_at(&dir, "a.wav", 2.0, 44_100), song_at(&dir, "b.wav", 1.0, 48_000)];
    let engine = playing(songs, vec![crossfade(0.0, false)]);
    wait_for(&engine, Duration::from_secs(10), |event| matches!(event, EngineEvent::TrackChanged { index: 0, .. }));
    let first = Instant::now();
    wait_for(&engine, Duration::from_secs(12), |event| matches!(event, EngineEvent::TrackChanged { index: 1, .. }));
    let heard = first.elapsed();
    // (The first song's start isn't heard before it's loaded, so this
    // only errs long.)
    assert!(heard >= Duration::from_millis(1900), "the next song came after {heard:?} of a 2 s song");
    let _ = std::fs::remove_dir_all(&dir);
}
