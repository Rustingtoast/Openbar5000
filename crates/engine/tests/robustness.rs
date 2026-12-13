//! Damaged and hostile input: files cut short, bytes flipped, random
//! noise under a music file's name, seeks past the end, and storms of
//! commands no user could send that fast. None of it may panic, hang or
//! leave the engine unable to play on.

use engine::decoders::SymphoniaDecoder;
use engine::{
    compute_peaks, edit_tags, load_cover_art, load_metadata, probe_audio_info, read_details,
    read_library_tags, read_lyrics, read_pictures, read_tag_fields, write_lyrics, DecodeError, Decoder,
    EngineCommand, EngineEvent, EqualizerSettings, PlaybackEngine, PlaybackMode, PlaybackState, SpectrumConfig, TagEdit,
    TagField, EQ_BAND_COUNT,
};
use rand::rngs::StdRng;
use rand::{RngExt, SeedableRng};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

fn fixture() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/test_tone.wav")
}

/// A folder of its own for `test`, emptied.
fn scratch(test: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("openbar5000-robustness-{test}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Damaged copies of the fixture, and noise under every extension the
/// player reads: (path, what it is).
fn damaged_files(dir: &Path) -> Vec<(PathBuf, String)> {
    let good = std::fs::read(fixture()).unwrap();
    let mut rng = StdRng::seed_from_u64(5000);
    let mut files = Vec::new();
    let mut add = |name: String, bytes: Vec<u8>| {
        let path = dir.join(&name);
        std::fs::write(&path, bytes).unwrap();
        files.push((path, name));
    };
    // Cut short: nothing, inside the header, just after it, mid-audio.
    for len in [0, 3, 12, 43, 44, 45, 100, 1_000, good.len() / 2, good.len() - 1] {
        add(format!("cut-{len}.wav"), good[..len].to_vec());
    }
    // Bytes flipped: in the header (sizes, format, rate), then anywhere.
    for (i, region) in [(0, 64), (0, 64), (0, 64), (0, good.len()), (0, good.len()), (0, good.len())]
        .into_iter()
        .enumerate()
    {
        let mut bytes = good.clone();
        for _ in 0..8 {
            let at = rng.random_range(region.0..region.1);
            bytes[at] = rng.random();
        }
        add(format!("flipped-{i}.wav"), bytes);
    }
    // The header's sizes and format at their extremes.
    for (i, (at, value)) in [(4, 0xff), (22, 0), (24, 0), (34, 0), (40, 0xff), (20, 0xff)].into_iter().enumerate() {
        let mut bytes = good.clone();
        bytes[at..at + 4].fill(value);
        add(format!("header-{i}.wav"), bytes);
    }
    // Noise, named as every format.
    for extension in engine::AUDIO_EXTENSIONS {
        let mut noise = vec![0u8; rng.random_range(1..20_000)];
        rng.fill(&mut noise[..]);
        add(format!("noise.{extension}"), noise);
    }
    // A real header, then noise.
    let mut half = good[..44].to_vec();
    half.extend((0..50_000).map(|_| rng.random::<u8>()));
    add("header-then-noise.wav".into(), half);
    files
}

/// Everything a decoder can be asked, until the file ends or fails, with
/// a bound so a decoder going round in circles fails the test.
fn decode_all(decoder: &mut SymphoniaDecoder, what: &str) {
    let mut out = [0f32; 4096];
    for _ in 0..100_000 {
        match decoder.next_frame(&mut out) {
            Ok(0) | Err(_) => return,
            Ok(n) => assert!(n <= out.len(), "{what}: wrote {n} into {}", out.len()),
        }
    }
    panic!("{what}: never ended");
}

#[test]
fn damaged_files_are_errors_or_play_and_never_panic() {
    let dir = scratch("decode");
    for (path, what) in damaged_files(&dir) {
        let mut decoder = SymphoniaDecoder::new();
        if let Ok(info) = decoder.open(&path) {
            assert!(info.sample_rate > 0 && info.channels > 0, "{what}: {info:?}");
            decode_all(&mut decoder, &what);
            for seek in [Duration::ZERO, Duration::from_millis(700), Duration::from_secs(3_600), Duration::MAX] {
                let _ = decoder.seek(seek);
                decode_all(&mut decoder, &what);
            }
        }
        let _ = probe_audio_info(&path);
        let _ = compute_peaks(&path, 200);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn damaged_files_tags_are_read_as_far_as_they_go() {
    let dir = scratch("tags");
    for (path, what) in damaged_files(&dir) {
        let stem = path.file_stem().unwrap().to_string_lossy().into_owned();
        // A file whose tags can't be read is still listed, by its name.
        assert!(!load_metadata(&path).title.is_empty(), "{what}");
        let library = read_library_tags(&path);
        assert!(library.title == stem || !library.title.is_empty(), "{what}");
        let _ = read_lyrics(&path);
        let _ = load_cover_art(&path, 300);
        let _ = read_tag_fields(&path);
        let _ = read_pictures(&path);
        let _ = read_details(&path);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn writing_to_a_damaged_file_fails_cleanly_and_leaves_it_be() {
    let dir = scratch("write");
    for (path, what) in damaged_files(&dir) {
        let before = std::fs::read(&path).unwrap();
        let mut edit = TagEdit::default();
        edit.fields.push((TagField::Title, "Renamed".into()));
        let edited = edit_tags(&path, &edit);
        let lyrics = write_lyrics(&path, "la la la");
        if edited.is_err() && lyrics.is_err() {
            assert_eq!(std::fs::read(&path).unwrap(), before, "{what} changed though nothing was written");
        }
        // No temporary copy is left behind either way.
        let leftovers: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .filter(|entry| entry.file_name().to_string_lossy().contains("openbar5000-tmp"))
            .collect();
        assert!(leftovers.is_empty(), "{what} left {leftovers:?}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_file_that_isnt_there_is_an_io_error() {
    let missing = std::env::temp_dir().join("openbar5000-robustness-not-there.flac");
    assert!(matches!(SymphoniaDecoder::new().open(&missing), Err(DecodeError::IoError(_))));
    assert!(probe_audio_info(&missing).is_err());
    assert!(compute_peaks(&missing, 100).is_err());
    assert_eq!(load_metadata(&missing).title, "openbar5000-robustness-not-there");
    assert!(read_lyrics(&missing).is_none() && load_cover_art(&missing, 100).is_none());
    assert!(write_lyrics(&missing, "x").is_err());
}

#[test]
fn a_decoder_with_nothing_open_has_nothing_to_play() {
    let mut decoder = SymphoniaDecoder::new();
    assert_eq!(decoder.next_frame(&mut [0.0; 16]).unwrap(), 0);
    assert!(matches!(decoder.seek(Duration::from_secs(1)), Err(DecodeError::SeekUnsupported)));
    // Still so after a failed open.
    assert!(decoder.open(Path::new("/nowhere/at/all.wav")).is_err());
    assert_eq!(decoder.next_frame(&mut [0.0; 16]).unwrap(), 0);
}

#[test]
fn seeks_anywhere_land_in_the_song_or_at_its_end() {
    let mut decoder = SymphoniaDecoder::new();
    let info = decoder.open(&fixture()).unwrap();
    let mut out = [0f32; 1024];
    for seek in [
        Duration::MAX,
        Duration::from_secs(u64::MAX / 2),
        Duration::from_millis(info.duration_ms + 1),
        Duration::from_millis(info.duration_ms),
        Duration::from_nanos(1),
        Duration::ZERO,
        Duration::from_millis(info.duration_ms / 2),
    ] {
        match decoder.seek(seek) {
            Ok(()) => decode_all(&mut decoder, &format!("after seeking to {seek:?}")),
            Err(DecodeError::EndOfStream) => {}
            Err(e) => panic!("seeking to {seek:?}: {e}"),
        }
    }
    // It still plays from the start after all that.
    decoder.seek(Duration::ZERO).unwrap();
    assert!(decoder.next_frame(&mut out).unwrap() > 0);
}

// The engine, under fire.

/// The engine's next event, if there is one -- failing the test on the one
/// it sends after a panic it caught: the engine goes on after one, but
/// every one is a bug.
fn next_event(engine: &PlaybackEngine) -> Option<EngineEvent> {
    let event = engine.try_recv_event()?;
    if let EngineEvent::Error(message) = &event {
        assert!(!message.contains("internal error"), "the engine panicked (see above)");
    }
    Some(event)
}

/// Reads the engine's events up to now; how many songs started.
fn drain(engine: &PlaybackEngine) -> usize {
    let mut songs_started = 0;
    while let Some(event) = next_event(engine) {
        songs_started += matches!(event, EngineEvent::TrackChanged { .. }) as usize;
    }
    songs_started
}

fn wait_for(engine: &PlaybackEngine, what: &str, mut found: impl FnMut(&EngineEvent) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        match next_event(engine) {
            Some(event) if found(&event) => return,
            Some(_) => {}
            None => std::thread::sleep(Duration::from_millis(5)),
        }
    }
    panic!("waited 10 s for {what}: the engine stopped answering");
}

/// It still loads and plays a song: it's alive and well.
fn assert_still_plays(engine: &PlaybackEngine) {
    engine.send(EngineCommand::SetPlaybackMode(PlaybackMode::Normal));
    engine.send(EngineCommand::SetVolume(0.0));
    engine.send(EngineCommand::LoadPlaylist(vec![fixture()]));
    wait_for(engine, "the playlist", |e| matches!(e, EngineEvent::PlaylistUpdated { .. }));
    engine.send(EngineCommand::PlayIndex(0));
    wait_for(engine, "the song to start", |e| matches!(e, EngineEvent::TrackChanged { index: 0, .. }));
    engine.send(EngineCommand::Stop);
}

fn random_command(rng: &mut StdRng, files: &[PathBuf]) -> EngineCommand {
    let index = |rng: &mut StdRng| match rng.random_range(0..4) {
        0 => usize::MAX,
        1 => rng.random_range(0..100),
        _ => rng.random_range(0..files.len().max(1) + 2),
    };
    let some_files = |rng: &mut StdRng| -> Vec<PathBuf> {
        (0..rng.random_range(0..6)).map(|_| files[rng.random_range(0..files.len())].clone()).collect()
    };
    let float = |rng: &mut StdRng| -> f32 {
        *[f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -1.0, 0.0, 0.5, 1.0, 7.0, f32::MAX, f32::MIN_POSITIVE]
            .get(rng.random_range(0..12))
            .unwrap_or(&0.3)
    };
    match rng.random_range(0..32) {
        0 => EngineCommand::Play,
        1 => EngineCommand::Pause,
        2 => EngineCommand::Stop,
        3 => EngineCommand::Seek(match rng.random_range(0..3) {
            0 => Duration::MAX,
            1 => Duration::from_millis(rng.random_range(0..5_000)),
            _ => Duration::ZERO,
        }),
        4 => EngineCommand::Next,
        5 => EngineCommand::Previous,
        6 => EngineCommand::SetVolume(float(rng)),
        7 => EngineCommand::LoadPlaylist(some_files(rng)),
        8 => EngineCommand::PlayLibrary { paths: some_files(rng), start: index(rng) },
        9 => EngineCommand::AppendToPlaylist(some_files(rng)),
        10 => EngineCommand::PlayIndex(index(rng)),
        11 => EngineCommand::PlayRandom {
            among: match rng.random_range(0..3) {
                0 => None,
                1 => Some(Vec::new()),
                _ => Some((0..rng.random_range(1..5)).map(|_| index(rng)).collect()),
            },
        },
        12 => EngineCommand::RemoveIndex(index(rng)),
        13 => EngineCommand::RemoveIndices((0..rng.random_range(0..5)).map(|_| index(rng)).collect()),
        14 => EngineCommand::SwitchPlaylist { id: rng.random_range(-2..4), paths: some_files(rng) },
        15 => EngineCommand::ClearPlaylist,
        // Orders that are no permutation at all, as well as ones that are.
        16 => EngineCommand::ReorderPlaylist((0..rng.random_range(0..8)).map(|_| index(rng)).collect()),
        17 => EngineCommand::RefreshMetadata,
        18 => EngineCommand::EnqueueIndex(index(rng)),
        19 => EngineCommand::EnqueueNext(index(rng)),
        20 => EngineCommand::MoveQueued { from: index(rng), to: index(rng) },
        21 => EngineCommand::RemoveQueued(index(rng)),
        22 => EngineCommand::ClearQueue,
        23 => EngineCommand::PlayQueued(index(rng)),
        24 => EngineCommand::PlayUpcoming { position: index(rng), index: index(rng) },
        25 => EngineCommand::SetSpectrumEnabled(rng.random()),
        26 => EngineCommand::SetWaveformEnabled(rng.random()),
        27 => EngineCommand::SetSpectrumConfig(SpectrumConfig::default()),
        28 => EngineCommand::SetPlaybackMode(
            [PlaybackMode::Normal, PlaybackMode::RepeatAll, PlaybackMode::RepeatOne, PlaybackMode::Shuffle]
                [rng.random_range(0..4)],
        ),
        // Gains beyond the range the app offers too.
        29 => EngineCommand::SetEqualizer(EqualizerSettings {
            enabled: rng.random(),
            gains_db: std::array::from_fn::<i32, EQ_BAND_COUNT, _>(|_| match rng.random_range(0..4) {
                0 => i32::MAX,
                1 => i32::MIN,
                _ => rng.random_range(-30..30),
            }),
        }),
        30 => EngineCommand::LoadFolder(files[0].parent().unwrap().to_path_buf()),
        _ => EngineCommand::SetOutputDevice(if rng.random() { Some("no such device".into()) } else { None }),
    }
}

#[test]
fn a_storm_of_any_commands_leaves_the_engine_playing_on() {
    let dir = scratch("storm");
    // Good songs, damaged ones, and ones that aren't there.
    let mut files: Vec<PathBuf> = (0..3)
        .map(|i| {
            let path = dir.join(format!("good-{i}.wav"));
            std::fs::copy(fixture(), &path).unwrap();
            path
        })
        .collect();
    files.extend(damaged_files(&dir).into_iter().map(|(path, _)| path).step_by(5));
    files.push(dir.join("gone.mp3"));

    let engine = PlaybackEngine::spawn();
    engine.send(EngineCommand::SetVolume(0.0));
    let mut songs_started = 0;
    for seed in 0..8 {
        let mut rng = StdRng::seed_from_u64(seed);
        for _ in 0..400 {
            let command = random_command(&mut rng, &files);
            // Silent whatever the storm sets the volume to.
            let command = match command {
                EngineCommand::SetVolume(_) => EngineCommand::SetVolume(0.0),
                command => command,
            };
            engine.send(command);
            // Now and then a breath, for the commands to meet a song playing.
            if rng.random_range(0..40) == 0 {
                std::thread::sleep(Duration::from_millis(rng.random_range(1..30)));
            }
            songs_started += drain(&engine);
        }
        assert_still_plays(&engine);
    }
    // What the last commands did, and all of it without a panic.
    std::thread::sleep(Duration::from_millis(100));
    songs_started += drain(&engine);
    // The storm met songs playing, not only an idle engine.
    assert!(songs_started > 20, "only {songs_started} songs started");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn seeks_during_song_changes_dont_trip_the_engine() {
    let engine = PlaybackEngine::spawn();
    engine.send(EngineCommand::SetVolume(0.0));
    engine.send(EngineCommand::LoadPlaylist(vec![fixture(), fixture(), fixture()]));
    wait_for(&engine, "the playlist", |e| matches!(e, EngineEvent::PlaylistUpdated { .. }));
    engine.send(EngineCommand::Play);
    for i in 0..200u64 {
        engine.send(match i % 5 {
            0 => EngineCommand::Next,
            1 => EngineCommand::Seek(Duration::from_millis(i * 37 % 3_000)),
            2 => EngineCommand::Previous,
            3 => EngineCommand::Seek(Duration::MAX),
            _ => EngineCommand::PlayIndex((i % 3) as usize),
        });
        engine.send(EngineCommand::Seek(Duration::from_millis(i * 11 % 2_500)));
    }
    drain(&engine);
    assert_still_plays(&engine);
    std::thread::sleep(Duration::from_millis(100));
    drain(&engine);
}

#[test]
fn a_seek_past_the_end_moves_on_or_stops() {
    let engine = PlaybackEngine::spawn();
    engine.send(EngineCommand::SetVolume(0.0));
    engine.send(EngineCommand::LoadPlaylist(vec![fixture(), fixture()]));
    wait_for(&engine, "the playlist", |e| matches!(e, EngineEvent::PlaylistUpdated { .. }));
    engine.send(EngineCommand::PlayIndex(0));
    wait_for(&engine, "the first song", |e| matches!(e, EngineEvent::TrackChanged { index: 0, .. }));
    engine.send(EngineCommand::Seek(Duration::MAX));
    wait_for(&engine, "the next song", |e| matches!(e, EngineEvent::TrackChanged { index: 1, .. }));
    engine.send(EngineCommand::Seek(Duration::from_secs(10_000)));
    wait_for(&engine, "the end", |e| {
        matches!(e, EngineEvent::PlaybackStateChanged(engine::PlaybackState::Stopped))
    });
}

/// No sound output at start (none connected, the sound system not running):
/// the engine says so once, and works on -- the playlist, the queue -- and
/// takes up an output when there is one, here the moment Play is pressed.
#[test]
fn the_engine_works_on_without_a_sound_output_and_takes_one_up_when_it_can() {
    let engine = PlaybackEngine::spawn_without_output();
    let mut errors = Vec::new();
    let wait_for = |what: &str, errors: &mut Vec<String>, mut done: Box<dyn FnMut(&EngineEvent) -> bool>| {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            match engine.try_recv_event() {
                Some(EngineEvent::Error(e)) => {
                    assert!(!e.contains("internal error"), "{e}");
                    errors.push(e);
                }
                Some(event) if done(&event) => return,
                Some(_) => {}
                None if Instant::now() > deadline => panic!("waited 10 s for {what}; errors: {errors:?}"),
                None => std::thread::sleep(Duration::from_millis(2)),
            }
        }
    };
    engine.send(EngineCommand::LoadPlaylist(vec![fixture(), fixture()]));
    wait_for(
        "the playlist",
        &mut errors,
        Box::new(|event| matches!(event, EngineEvent::PlaylistUpdated { tracks, .. } if tracks.len() == 2)),
    );
    assert!(errors.iter().any(|e| e.contains("no default output device")), "the missing output is said: {errors:?}");
    engine.send(EngineCommand::EnqueueNext(1));
    wait_for(
        "the queue",
        &mut errors,
        Box::new(|event| matches!(event, EngineEvent::QueueUpdated { queued, .. } if queued == &[1])),
    );
    // This machine has an output: Play takes it up and plays.
    engine.send(EngineCommand::Play);
    wait_for(
        "playing",
        &mut errors,
        Box::new(|event| matches!(event, EngineEvent::PlaybackStateChanged(PlaybackState::Playing))),
    );
    let start = engine.clock().position();
    let deadline = Instant::now() + Duration::from_secs(5);
    while engine.clock().position() < start + Duration::from_millis(200) {
        assert!(Instant::now() < deadline, "playing, but nothing heard");
        while engine.try_recv_event().is_some() {}
        std::thread::sleep(Duration::from_millis(5));
    }
}
