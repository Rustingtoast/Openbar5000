//! The engine's thread: it takes the app's commands, keeps the playlist,
//! queue and playback mode, and keeps the output fed while playing.

use crate::clock::PlaybackClock;
use crate::cue::TrackDecoder;
use crate::events::PlaybackState;
use crate::library::scan_audio_files;
use crate::metadata::load_metadata_parallel;
use crate::output::CpalSink;
use crate::pipeline::{Pipeline, PipelineError};
use crate::playlist::{Playlist, Track};
use crate::shuffle::{random_track, ShuffleOrder};
use crate::{EngineCommand, EngineEvent, PlaybackMode, SongAction};
use crossbeam_channel::{Receiver, Sender};
use plugin_api::{DecodeError, OutputError, OutputSink};
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Most chunks decoded in one go before checking for commands again, so a
/// refill never delays a pause or skip noticeably.
const MAX_CHUNKS_PER_REFILL: usize = 32;

const LOAD_PROGRESS_INTERVAL: Duration = Duration::from_millis(100);
/// The longest the playback thread sleeps while playing.
const PLAYING_POLL_INTERVAL: Duration = Duration::from_millis(50);
/// The most samples `samples_played` counts: what [`publish_clock`] still
/// reads as an `i64`. Only a seek to a time no song lasts gets near it.
const MAX_SAMPLES_PLAYED: u64 = i64::MAX as u64;
/// Playing out the end: the shortest wait between looks at whether the
/// output is empty yet.
const DRAIN_POLL_MIN: Duration = Duration::from_millis(5);
/// Playing out the end: how much longer than it should take to wait for
/// the output to empty before stopping anyway.
const DRAIN_GRACE: Duration = Duration::from_secs(1);
/// How often to check whether the output should move to another device
/// (the system default changed, or a chosen device came back) where the
/// system doesn't say (see `output_checks`).
const OUTPUT_CHECK_INTERVAL: Duration = Duration::from_secs(2);
/// Points per channel in the waveform outline -- about one per pixel of a
/// full-width seekbar, so the outline stays smooth.
const WAVEFORM_BUCKET_COUNT: usize = 1000;
/// How long a track must stay current before its waveform is computed --
/// long enough that skipping through tracks never starts one.
const WAVEFORM_START_DELAY: Duration = Duration::from_millis(250);

/// Owns the dedicated playback thread. The UI never touches decoding, DSP,
/// or output directly -- it only sends [`EngineCommand`]s and drains
/// [`EngineEvent`]s, keeping the realtime audio path fully decoupled from the
/// Slint main thread.
pub struct PlaybackEngine {
    command_tx: Sender<EngineCommand>,
    event_rx: Receiver<EngineEvent>,
    clock: PlaybackClock,
    _thread: std::thread::JoinHandle<()>,
}

impl PlaybackEngine {
    /// Starts the engine's thread, with an empty playlist, stopped.
    pub fn spawn() -> Self {
        Self::spawn_with(CpalSink::default_device)
    }

    /// Starts the engine as if no sound output could be opened (none
    /// connected, or the sound system not running): for testing that it
    /// works without one.
    #[doc(hidden)]
    pub fn spawn_without_output() -> Self {
        Self::spawn_with(|| Err(OutputError::DeviceUnavailable("no default output device".into())))
    }

    fn spawn_with(open_output: fn() -> Result<CpalSink, OutputError>) -> Self {
        let (command_tx, command_rx) = crossbeam_channel::unbounded();
        let (event_tx, event_rx) = crossbeam_channel::unbounded();
        let clock = PlaybackClock::default();
        let engine_clock = clock.clone();
        let thread = std::thread::Builder::new()
            .name("openbar5000-playback".into())
            .spawn(move || run(command_rx, event_tx, engine_clock, open_output))
            .expect("failed to spawn playback thread");
        Self {
            command_tx,
            event_rx,
            clock,
            _thread: thread,
        }
    }

    /// Tells the engine to do `command`; it's done on its thread, in the
    /// order sent.
    pub fn send(&self, command: EngineCommand) {
        let _ = self.command_tx.send(command);
    }

    /// Non-blocking; call this from a UI timer to drain pending events.
    pub fn try_recv_event(&self) -> Option<EngineEvent> {
        self.event_rx.try_recv().ok()
    }

    /// The playback position, to read whenever it's drawn -- there are no
    /// position events, so the playback thread never wakes just for them.
    pub fn clock(&self) -> &PlaybackClock {
        &self.clock
    }
}

impl Drop for PlaybackEngine {
    fn drop(&mut self) {
        self.send(EngineCommand::Stop);
    }
}

struct EngineState {
    playlist: Playlist,
    pipeline: Pipeline,
    playback_state: PlaybackState,
    sample_rate: u32,
    channels: u16,
    samples_played: u64,
    volume: f32,
    waveform_enabled: bool,
    playback_mode: PlaybackMode,
    /// `Some` only while `playback_mode == Shuffle`; rebuilt whenever the
    /// playlist's contents or length change so its indices never go stale.
    shuffle: Option<ShuffleOrder>,
    /// Shuffle draws whole albums (see [`ShuffleOrder::by_album`]).
    shuffle_albums: bool,
    /// Playback stops when the song playing ends (then this turns off).
    stop_after_current: bool,
    /// Playlist indices queued via `EnqueueIndex`, consumed front-first by
    /// the next advance; kept pointing at the same tracks across
    /// removals/reorders.
    queue: VecDeque<usize>,
    /// The playlist track the playlist's own order goes on from: the last
    /// one played from the playlist rather than the queue. While queued
    /// tracks play it stays put, so once they're done the playlist carries
    /// on where it was, as in other players' "Up next". Kept pointing at
    /// the same track across removals/reorders, like `queue`. `None`: the
    /// playlist goes on from its start -- nothing has played yet, or the
    /// track it went on from was the first and has been removed. (Every
    /// track loaded sets it, so it's never stale while a playlist track
    /// plays.)
    context: Option<usize>,
    /// The `QueueUpdated` last sent, so it's only sent again on a change.
    queue_sent: Option<(Vec<usize>, Vec<usize>)>,
    /// Set to cancel the waveform being computed for the current track.
    waveform_cancel: Option<Arc<AtomicBool>>,
    /// The output device asked for (`None`: the system default).
    output_request: Option<String>,
    /// The app's id for the playlist being held (see `SwitchPlaylist`).
    playlist_id: i64,
    /// The device actually playing.
    output_device: Option<String>,
    /// No sound output could be opened: playing waits for one to appear.
    without_output: bool,
    /// The chosen device, when it's connected but wouldn't play -- macOS
    /// lists a monitor's speakers while the monitor is asleep or switched
    /// off, but they don't start -- and the devices connected then. Passed
    /// over for the system default, as an unplugged one is, until an output
    /// is chosen again or the devices connected change. (Not tried again
    /// on a timer: each try could hold playback up.)
    unstartable: Option<Unstartable>,
    /// The output's underrun count last reported (or passed over, while
    /// not playing: the end of a playlist playing out isn't one).
    underruns_seen: u64,
    /// Nothing more to play, but the output still holds the end of the
    /// last track: playback is still Playing until it has been heard (or
    /// this deadline passes, should a device stop taking audio), and only
    /// then Stopped -- so the end isn't cut short in the UI, nor the clock
    /// stopped before the music is.
    draining: Option<Instant>,
    /// The drain is "Stop After Current" stopping (its flag cleared when it
    /// began): a pause or seek that calls it off turns the flag back on, so
    /// the song stops when it ends again rather than going on to the next.
    draining_stops_after: bool,
    /// How songs are evened out in loudness.
    loudness_mode: crate::LoudnessMode,
    /// Songs' measured loudness, by file (see `KnownLoudness`).
    loudness_known: HashMap<std::path::PathBuf, crate::KnownLoudness>,
    /// The song being measured (one at a time, see `measure_ahead`).
    loudness_measuring: Option<std::path::PathBuf>,
    /// Songs that couldn't be measured (they don't decode), not tried
    /// again.
    loudness_unmeasurable: HashSet<std::path::PathBuf>,
    /// Where the measuring thread sends what it measured.
    measured_tx: Sender<Measured>,
    /// How songs crossfade.
    crossfade: crate::CrossfadeSettings,
    /// The song playing's length in frames, if its file says.
    track_frames: Option<u64>,
    /// The song playing has reached the point a crossfade would start
    /// from, and it was started or passed over: not looked at again until
    /// another song (or a seek).
    crossfade_decided: bool,
}

/// A song measured on the measuring thread: what it measured, if it could.
struct Measured {
    path: std::path::PathBuf,
    known: Option<crate::KnownLoudness>,
}

struct Unstartable {
    id: String,
    devices: Vec<String>,
}

/// The ids of the output devices connected now, in order.
fn connected_ids(devices: &[crate::output::OutputDeviceInfo]) -> Vec<String> {
    let mut ids: Vec<String> = devices.iter().map(|d| d.id.clone()).collect();
    ids.sort();
    ids
}

fn run(
    command_rx: Receiver<EngineCommand>,
    event_tx: Sender<EngineEvent>,
    clock: PlaybackClock,
    open_output: fn() -> Result<CpalSink, OutputError>,
) {
    crate::background::keep_feeding_on_time();
    // No sound output (none connected, the sound system not running): the
    // engine runs on all the same -- the playlist, the queue, the tags --
    // and takes one up when it appears (see `Wake::OutputCheck`).
    let (sink, output_device, without_output) = match open_output() {
        Ok(sink) => {
            let id = sink.device_id().map(str::to_string);
            (Box::new(sink) as Box<dyn OutputSink>, id, false)
        }
        Err(e) => {
            tracing::warn!("no sound output: {e}");
            let _ = event_tx.send(EngineEvent::Error(e.to_string()));
            (Box::new(crate::output::NoOutput) as Box<dyn OutputSink>, None, true)
        }
    };

    let (measured_tx, measured_rx) = crossbeam_channel::unbounded();
    let mut state = EngineState {
        playlist: Playlist::new(),
        pipeline: Pipeline::new(sink),
        playback_state: PlaybackState::Stopped,
        sample_rate: 44_100,
        channels: 2,
        samples_played: 0,
        volume: 1.0,
        waveform_enabled: false,
        playback_mode: PlaybackMode::Normal,
        shuffle: None,
        shuffle_albums: false,
        stop_after_current: false,
        queue: VecDeque::new(),
        context: None,
        queue_sent: None,
        waveform_cancel: None,
        output_request: None,
        playlist_id: 1,
        output_device,
        without_output,
        unstartable: None,
        underruns_seen: 0,
        draining: None,
        draining_stops_after: false,
        loudness_mode: crate::LoudnessMode::default(),
        loudness_known: HashMap::new(),
        loudness_measuring: None,
        loudness_unmeasurable: HashSet::new(),
        measured_tx,
        crossfade: crate::CrossfadeSettings::default(),
        track_frames: None,
        crossfade_decided: false,
    };
    let output_checks = OutputChecks::new();

    loop {
        // While playing, sleep (still answering commands) until the output
        // has drained to half full or a spectrum frame is due, then top the
        // output up in one go -- a few wakeups a second rather than one
        // per chunk. Otherwise there's nothing to do until a command comes
        // or the output devices are to be checked.
        let timeout = match state.playback_state {
            // Playing out the end: until the output should be empty.
            PlaybackState::Playing if state.draining.is_some() => {
                Some(state.pipeline.time_until_empty().clamp(DRAIN_POLL_MIN, PLAYING_POLL_INTERVAL))
            }
            PlaybackState::Playing => {
                let mut next = state.pipeline.time_until_refill();
                if let Some(spectrum_due) = state.pipeline.time_until_spectrum() {
                    next = next.min(spectrum_due);
                }
                Some(next.min(PLAYING_POLL_INTERVAL))
            }
            PlaybackState::Paused | PlaybackState::Stopped => None,
        };

        let wake = wait(&command_rx, &measured_rx, output_checks.due(), timeout);
        if matches!(wake, Wake::Closed) {
            break;
        }
        // Whatever goes wrong in a step -- a decoder tripping over a broken
        // file, a driver misbehaving while a game has the machine at its
        // limit -- stops playback rather than this thread: the app goes on,
        // and plays again when asked.
        let step = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            match wake {
                Wake::Command(command) => {
                    if !handle_command(&mut state, command, &event_tx) {
                        return false;
                    }
                }
                Wake::OutputCheck if state.without_output => {
                    // One may have appeared: tried quietly, as it was said
                    // once already that there's none.
                    if crate::output::default_output_device().is_some() {
                        switch_output(&mut state, &event_tx, Failure::Quiet);
                    }
                }
                Wake::OutputCheck => {
                    let devices = crate::output::output_devices();
                    // Devices came or went (the monitor back, say): the one
                    // passed over gets another chance.
                    if state.unstartable.as_ref().is_some_and(|u| u.devices != connected_ids(&devices)) {
                        state.unstartable = None;
                    }
                    if let Some(target) = output_target(&state, &devices) {
                        if target != state.output_device {
                            switch_output(&mut state, &event_tx, Failure::Said);
                        }
                    }
                }
                Wake::Measured(measured) => took_measurement(&mut state, measured, &event_tx),
                Wake::Timeout | Wake::Closed => {}
            }

            if state.playback_state == PlaybackState::Playing {
                // The spectrum first: it's due at a set moment, and a refill
                // (a batch of decoding) would otherwise make it late.
                if let Some((bars, peaks)) = state.pipeline.audible_spectrum() {
                    let _ = event_tx.send(EngineEvent::SpectrumUpdate { bars, peaks });
                }
                if state.draining.is_some() {
                    finish_draining(&mut state, &event_tx);
                } else {
                    refill_output(&mut state, &command_rx, &event_tx);
                    report_underruns(&mut state, &event_tx);
                }
            }
            true
        }));
        match step {
            Ok(true) => {}
            Ok(false) => break,
            Err(_) => recover_from_panic(&mut state, &event_tx),
        }
        publish_clock(&state, &clock);
        send_queue_update(&mut state, &event_tx);
    }
}

/// After a panic in the playback loop (logged by the panic hook): stops,
/// so the next command starts from a clean slate. Itself guarded -- if even
/// stopping panics, the state is set by hand.
fn recover_from_panic(state: &mut EngineState, event_tx: &Sender<EngineEvent>) {
    tracing::error!("playback stopped after an internal error");
    let stopped = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        drop_queued_audio(state, false, event_tx);
    }));
    if stopped.is_err() {
        tracing::error!("couldn't clear the output after the error");
    }
    state.samples_played = 0;
    set_playback_state(state, PlaybackState::Stopped, event_tx);
    let _ = event_tx.send(EngineEvent::Error(
        "Playback stopped after an internal error. Press Play to go on.".to_string(),
    ));
}

/// What woke the playback thread.
enum Wake {
    Command(EngineCommand),
    /// A song measured for evening out loudness.
    Measured(Measured),
    /// Time to check which output device to play on.
    OutputCheck,
    /// Only time passing: the output to top up, or a spectrum frame due.
    Timeout,
    /// The engine's handle is gone.
    Closed,
}

/// Sleeps until a command comes, a song has been measured, an output check
/// is due, or `timeout` (if any) has passed.
fn wait(
    command_rx: &Receiver<EngineCommand>,
    measured_rx: &Receiver<Measured>,
    output_checks: &Receiver<Instant>,
    timeout: Option<Duration>,
) -> Wake {
    use crossbeam_channel::select;
    // (`measured_rx` never closes: the state holds its sender.)
    match timeout {
        Some(timeout) => select! {
            recv(command_rx) -> command => command.map_or(Wake::Closed, Wake::Command),
            recv(measured_rx) -> measured => measured.map_or(Wake::Timeout, Wake::Measured),
            recv(output_checks) -> _ => Wake::OutputCheck,
            default(timeout) => Wake::Timeout,
        },
        None => select! {
            recv(command_rx) -> command => command.map_or(Wake::Closed, Wake::Command),
            recv(measured_rx) -> measured => measured.map_or(Wake::Timeout, Wake::Measured),
            recv(output_checks) -> _ => Wake::OutputCheck,
        },
    }
}

/// When to check which output device to play on: whenever the system
/// reports a change, where it does (Windows, see `DeviceWatch`), and every
/// `OUTPUT_CHECK_INTERVAL` elsewhere -- or if registering for the reports
/// fails.
struct OutputChecks {
    due: Receiver<Instant>,
    #[cfg(windows)]
    _watch: Option<crate::output::DeviceWatch>,
}

impl OutputChecks {
    fn new() -> Self {
        #[cfg(windows)]
        match crate::output::DeviceWatch::new() {
            Ok(watch) => {
                return Self {
                    due: watch.changes().clone(),
                    _watch: Some(watch),
                }
            }
            Err(e) => tracing::warn!("not told about output device changes, checking every {OUTPUT_CHECK_INTERVAL:?}: {e}"),
        }
        Self {
            due: crossbeam_channel::tick(OUTPUT_CHECK_INTERVAL),
            #[cfg(windows)]
            _watch: None,
        }
    }

    /// Gets a message whenever a check is due.
    fn due(&self) -> &Receiver<Instant> {
        &self.due
    }
}

/// Decodes until the output is full (or a command is waiting), going on
/// to the next track when one ends.
fn refill_output(state: &mut EngineState, command_rx: &Receiver<EngineCommand>, event_tx: &Sender<EngineEvent>) {
    for _ in 0..MAX_CHUNKS_PER_REFILL {
        // Playing out the end (nothing followed the track that just
        // finished): nothing more to decode -- going on would find the
        // finished track again, and try what follows it once per chunk.
        if state.playback_state != PlaybackState::Playing
            || state.draining.is_some()
            || !state.pipeline.has_room_for_chunk()
            || !command_rx.is_empty()
        {
            return;
        }
        maybe_start_crossfade(state, event_tx);
        match state.pipeline.process_chunk() {
            Ok(0) => on_track_finished(state, event_tx),
            Ok(written) => {
                state.samples_played = state.samples_played.saturating_add(written as u64).min(MAX_SAMPLES_PLAYED)
            }
            Err(e) => {
                let _ = event_tx.send(EngineEvent::Error(e.to_string()));
                set_playback_state(state, PlaybackState::Stopped, event_tx);
                return;
            }
        }
    }
}

/// Tells the [`PlaybackClock`] what is audible right now.
fn publish_clock(state: &EngineState, clock: &PlaybackClock) {
    let channels = state.channels.max(1) as i64;
    let decoded = state.samples_played as i64;
    // What's been heard, not just decoded: the sink still holds the
    // difference. Right after a track change that's audio from the
    // previous track, so this is negative until the new one is audible.
    let audible = decoded - state.pipeline.queued_samples() as i64;
    let duration = state
        .playlist
        .current()
        .map(|t| t.metadata.duration)
        .unwrap_or_default();
    clock.publish(
        audible.div_euclid(channels),
        decoded / channels,
        state.sample_rate,
        state.playback_state == PlaybackState::Playing,
        duration,
    );
}

/// Returns `false` when the thread should exit.
fn handle_command(
    state: &mut EngineState,
    command: EngineCommand,
    event_tx: &Sender<EngineEvent>,
) -> bool {
    match command {
        EngineCommand::TogglePlayPause => {
            let command = if state.playback_state == PlaybackState::Playing {
                EngineCommand::Pause
            } else {
                EngineCommand::Play
            };
            return handle_command(state, command, event_tx);
        }
        EngineCommand::Play => {
            if state.playlist.current().is_none() && !state.playlist.is_empty() {
                // Respect shuffle's own (already-randomized) starting pick
                // instead of always starting a cold play at track 0.
                let start_index = match state.playback_mode {
                    PlaybackMode::Shuffle => state
                        .shuffle
                        .as_ref()
                        .and_then(ShuffleOrder::current)
                        .unwrap_or(0),
                    PlaybackMode::Normal | PlaybackMode::RepeatAll | PlaybackMode::RepeatOne => 0,
                };
                match load_track(state, start_index, event_tx) {
                    Ok(()) => set_playback_state(state, PlaybackState::Playing, event_tx),
                    Err(e) => report(event_tx, e),
                }
            } else if state.playlist.current().is_some() {
                set_playback_state(state, PlaybackState::Playing, event_tx);
            }
        }
        EngineCommand::Pause => {
            if state.playback_state == PlaybackState::Playing {
                drop_queued_audio(state, true, event_tx);
            }
            set_playback_state(state, PlaybackState::Paused, event_tx);
        }
        EngineCommand::Stop => {
            drop_queued_audio(state, false, event_tx);
            set_playback_state(state, PlaybackState::Stopped, event_tx);
            state.samples_played = 0;
        }
        // Nothing loaded (e.g. clicking the empty waveform while stopped):
        // nothing to seek, and no error worth showing.
        EngineCommand::Seek(_) if state.playlist.current().is_none() => {}
        EngineCommand::Seek(pos) => {
            drop_queued_audio(state, false, event_tx);
            match state.pipeline.seek(pos) {
                Ok(()) => {
                    // Back before its point (or past it), a crossfade is
                    // looked at afresh.
                    state.crossfade_decided = false;
                    // (A float past u64's range becomes u64::MAX.)
                    state.samples_played = ((pos.as_secs_f64() * state.sample_rate as f64 * state.channels as f64)
                        as u64)
                        .min(MAX_SAMPLES_PLAYED);
                }
                // Past the end of the stream -- its length was only
                // estimated (from an MP3's bitrate, say), or a remote control
                // asked: the track is over, as if it had played to its end.
                Err(PipelineError::Decode(DecodeError::EndOfStream)) => on_track_finished(state, event_tx),
                Err(e) => {
                    let _ = event_tx.send(EngineEvent::Error(e.to_string()));
                }
            }
        }
        EngineCommand::Next => {
            drop_queued_audio(state, false, event_tx);
            advance_to_next_track(state, event_tx);
        }
        EngineCommand::Previous => {
            drop_queued_audio(state, true, event_tx);
            // Shuffle has its own notion of "previous" (back one step in
            // its randomized order); RepeatAll wraps to the last track;
            // Normal/RepeatOne just step the index down and stop at 0.
            // Either way, an explicit Previous always navigates for real --
            // unlike a track ending naturally, RepeatOne doesn't apply here.
            //
            // A queued track playing: back to the playlist track it was
            // played after, as the queue was a detour from there.
            // (The track it left from gone, and it was the first: the
            // first, as the playlist goes on from its start.)
            let from_queue = state.context != state.playlist.current_index();
            let index = match state.playback_mode {
                _ if from_queue => Some(state.context.unwrap_or(0)),
                PlaybackMode::Shuffle => state.shuffle.as_mut().and_then(ShuffleOrder::retreat),
                PlaybackMode::RepeatAll => {
                    let len = state.playlist.len();
                    (len > 0).then(|| match state.playlist.current_index() {
                        Some(0) | None => len - 1,
                        Some(i) => i - 1,
                    })
                }
                PlaybackMode::Normal | PlaybackMode::RepeatOne => Some(
                    state
                        .playlist
                        .current_index()
                        .and_then(|i| i.checked_sub(1))
                        .unwrap_or(0),
                ),
            };
            if let Some(Err(e)) = index.map(|index| load_track(state, index, event_tx)) {
                report(event_tx, e);
            }
        }
        // Not a number: no volume at all, so it stays as it was (`clamp`
        // keeps a NaN, which would make every sample one).
        EngineCommand::SetVolume(volume) if volume.is_nan() => {}
        EngineCommand::SetVolume(volume) => {
            state.volume = volume.clamp(0.0, 1.0);
            state.pipeline.set_volume(state.volume);
        }
        EngineCommand::LoadPlaylist(paths) => load_playlist(state, paths, event_tx),
        EngineCommand::PlayLibrary { paths, start } => play_library(state, paths, start, event_tx),
        EngineCommand::AppendToPlaylist(paths) => append_to_playlist(state, paths, event_tx),
        EngineCommand::LoadFolder(dir) => {
            let paths = scan_audio_files(&dir);
            if paths.is_empty() {
                let _ = event_tx.send(EngineEvent::Error(format!(
                    "No audio files found in {}",
                    dir.display()
                )));
            } else {
                load_playlist(state, paths, event_tx);
            }
        }
        EngineCommand::AppendFolder(dir) => {
            let known: std::collections::HashSet<&std::path::Path> =
                state.playlist.tracks().iter().map(|t| t.path.as_path()).collect();
            // Song by song: the scan gives a CUE album as its songs too.
            let new: Vec<_> = scan_audio_files(&dir).into_iter().filter(|p| !known.contains(p.as_path())).collect();
            append_to_playlist(state, new, event_tx);
        }
        EngineCommand::PlayIndex(index) => play_index(state, index, event_tx),
        EngineCommand::PlayRandom { among } => play_random(state, among, event_tx),
        EngineCommand::RemoveIndex(index) => {
            if remove_index(state, index) {
                set_playback_state(state, PlaybackState::Stopped, event_tx);
                state.samples_played = 0;
            }
            rebuild_shuffle_order(state, state.playlist.current_index());
            send_playlist_update(state, event_tx);
        }
        EngineCommand::RemoveIndices(mut indices) => {
            // Highest first, so the remaining indices stay valid.
            indices.sort_unstable_by(|a, b| b.cmp(a));
            indices.dedup();
            let mut removed_current = false;
            for index in indices {
                removed_current |= remove_index(state, index);
            }
            if removed_current {
                set_playback_state(state, PlaybackState::Stopped, event_tx);
                state.samples_played = 0;
            }
            rebuild_shuffle_order(state, state.playlist.current_index());
            send_playlist_update(state, event_tx);
        }
        EngineCommand::SwitchPlaylist { id, paths } => switch_playlist(state, id, paths, event_tx),
        EngineCommand::ClearPlaylist => {
            state.playlist.clear();
            set_playback_state(state, PlaybackState::Stopped, event_tx);
            state.samples_played = 0;
            state.shuffle = None;
            state.queue.clear();
            state.context = None;
            send_playlist_update(state, event_tx);
        }
        EngineCommand::ReorderPlaylist(order) => {
            if state.playlist.reorder(&order) {
                let moved = |old: usize| {
                    order
                        .iter()
                        .position(|&from| from == old)
                        .expect("reorder already validated the permutation")
                };
                for queued in state.queue.iter_mut() {
                    *queued = moved(*queued);
                }
                state.context = state.context.map(moved);
                rebuild_shuffle_order(state, state.playlist.current_index());
                send_playlist_update(state, event_tx);
            }
        }
        EngineCommand::RefreshMetadata => {
            let paths: Vec<_> = state
                .playlist
                .tracks()
                .iter()
                .map(|t| t.path.clone())
                .collect();
            let metadata = load_metadata_with_progress(&paths, event_tx);
            state.playlist.replace_metadata(metadata);
            send_playlist_update(state, event_tx);
            // Its ReplayGain tags may have changed.
            update_loudness(state);
        }
        EngineCommand::RenameFiles(moves) => {
            let moves: HashMap<_, _> = moves.into_iter().collect();
            if state.playlist.rename_files(&moves) {
                send_playlist_update(state, event_tx);
            }
            // A rename keeps a file's size and change time: what it
            // measured still holds.
            for (old, new) in moves {
                if let Some(mut known) = state.loudness_known.remove(&old) {
                    known.path = new.clone();
                    state.loudness_known.insert(new, known);
                }
            }
        }
        EngineCommand::ForSong { index, path, action } => {
            let tracks = state.playlist.tracks();
            let found = if tracks.get(index).is_some_and(|t| t.path == path) {
                Some(index)
            } else {
                tracks.iter().position(|t| t.path == path)
            };
            if let Some(index) = found {
                let command = match action {
                    SongAction::Play => EngineCommand::PlayIndex(index),
                    SongAction::Enqueue => EngineCommand::EnqueueIndex(index),
                    SongAction::PlayNext => EngineCommand::EnqueueNext(index),
                    SongAction::Remove => EngineCommand::RemoveIndices(vec![index]),
                };
                return handle_command(state, command, event_tx);
            }
        }
        EngineCommand::EnqueueIndex(index) => {
            if index < state.playlist.len() {
                state.queue.push_back(index);
            }
        }
        EngineCommand::EnqueueNext(index) => {
            if index < state.playlist.len() {
                state.queue.push_front(index);
            }
        }
        EngineCommand::MoveQueued { from, to } => {
            if from < state.queue.len() && to < state.queue.len() {
                if let Some(index) = state.queue.remove(from) {
                    state.queue.insert(to, index);
                }
            }
        }
        EngineCommand::RemoveQueued(position) => {
            state.queue.remove(position);
        }
        EngineCommand::ClearQueue => state.queue.clear(),
        EngineCommand::PlayQueued(position) => {
            if let Some(index) = state.queue.remove(position) {
                play_from_queue(state, index, event_tx);
            }
        }
        EngineCommand::PlayUpcoming { position, index } => {
            let upcoming = upcoming(state);
            let n = if upcoming.get(position) == Some(&index) {
                Some(position)
            } else {
                upcoming.iter().position(|&i| i == index)
            };
            if let Some(n) = n {
                play_upcoming(state, n, event_tx);
            }
        }
        EngineCommand::SetSpectrumEnabled(enabled) => {
            state.pipeline.set_spectrum_enabled(enabled);
        }
        EngineCommand::SetPluginEffects(effects) => {
            state.pipeline.set_plugin_effects(effects.take());
        }
        EngineCommand::SetWaveformEnabled(enabled) => {
            let turned_on = enabled && !state.waveform_enabled;
            state.waveform_enabled = enabled;
            // Shown again mid-song: the song playing gets its waveform now,
            // not only the next one.
            // Hidden: a computation under way is stopped, freeing the CPU
            // it was taking.
            if !enabled {
                if let Some(cancel) = state.waveform_cancel.take() {
                    cancel.store(true, Ordering::Relaxed);
                }
            }
            if turned_on {
                if let (Some(index), Some(path)) = (state.playlist.current_index(), state.playlist.current().map(|t| t.path.clone())) {
                    spawn_waveform_computation(state, path, index, event_tx.clone());
                }
            }
        }
        EngineCommand::SetSpectrumConfig(config) => {
            state.pipeline.set_spectrum_config(config);
        }
        EngineCommand::SetOutputDevice(id) => {
            state.output_request = id;
            // Chosen (again): tried at once.
            state.unstartable = None;
            switch_output(state, event_tx, Failure::Said);
        }
        EngineCommand::SetEqualizer(settings) => {
            state.pipeline.set_equalizer(settings);
        }
        EngineCommand::SetLoudnessMode(mode) => {
            state.loudness_mode = mode;
            update_loudness(state);
            measure_ahead(state);
        }
        EngineCommand::SetCrossfade(settings) => {
            state.crossfade = settings;
            // Longer now, its point may be still to come.
            state.crossfade_decided = state.pipeline.crossfading();
        }
        EngineCommand::KnownLoudness(known) => {
            state.loudness_known.extend(known.into_iter().map(|known| (known.path.clone(), known)));
            update_loudness(state);
            measure_ahead(state);
        }
        EngineCommand::SetPlaybackMode(mode) => {
            state.playback_mode = mode;
            if mode == PlaybackMode::Shuffle {
                rebuild_shuffle_order(state, state.playlist.current_index());
            } else {
                state.shuffle = None;
            }
        }
        EngineCommand::SetShuffleAlbums(albums) => {
            if state.shuffle_albums != albums {
                state.shuffle_albums = albums;
                rebuild_shuffle_order(state, state.playlist.current_index());
                send_queue_update(state, event_tx);
            }
        }
        EngineCommand::SetStopAfterCurrent(stop) => set_stop_after_current(state, stop, event_tx),
    }
    true
}

fn load_playlist(
    state: &mut EngineState,
    paths: Vec<std::path::PathBuf>,
    event_tx: &Sender<EngineEvent>,
) {
    replace_tracks(state, paths, event_tx);
    send_playlist_update(state, event_tx);
}

/// Loads `paths` as the media library's throwaway playlist (issue #37) and
/// plays from `start`: reported under [`crate::TEMP_PLAYLIST_ID`], so the
/// app shows it without saving it over a named playlist.
fn play_library(
    state: &mut EngineState,
    paths: Vec<std::path::PathBuf>,
    start: usize,
    event_tx: &Sender<EngineEvent>,
) {
    replace_tracks(state, paths, event_tx);
    state.playlist_id = crate::TEMP_PLAYLIST_ID;
    send_playlist_update(state, event_tx);
    play_index(state, start, event_tx);
}

/// The playlist becomes `paths` (their tags read), with nothing queued.
fn replace_tracks(state: &mut EngineState, paths: Vec<std::path::PathBuf>, event_tx: &Sender<EngineEvent>) {
    // A CUE sheet opened: its songs.
    let paths = crate::cue::expand_cue_sheets(paths);
    let metadata = load_metadata_with_progress(&paths, event_tx);
    let tracks: Vec<Track> = paths
        .into_iter()
        .zip(metadata)
        .map(|(path, metadata)| Track { path, metadata })
        .collect();
    state.playlist = Playlist::from_tracks(tracks);
    state.samples_played = 0;
    state.queue.clear();
    state.context = None;
    rebuild_shuffle_order(state, None);
}

fn play_index(state: &mut EngineState, index: usize, event_tx: &Sender<EngineEvent>) {
    // From the heard position: if the track can't be opened, the one
    // playing carries on from there.
    drop_queued_audio(state, true, event_tx);
    match load_track(state, index, event_tx) {
        Ok(()) => {
            set_playback_state(state, PlaybackState::Playing, event_tx);
            // Re-anchor the shuffle cycle on the track the user just picked
            // by hand, rather than leaving it mid-way through the old one.
            rebuild_shuffle_order(state, Some(index));
        }
        Err(e) => report(event_tx, e),
    }
}

/// See [`EngineCommand::PlayRandom`].
fn play_random(state: &mut EngineState, among: Option<Vec<usize>>, event_tx: &Sender<EngineEvent>) {
    let len = state.playlist.len();
    let mut allowed = vec![among.is_none(); len];
    for index in among.into_iter().flatten() {
        // Out of range: picked from a playlist that has since shrunk.
        if let Some(slot) = allowed.get_mut(index) {
            *slot = true;
        }
    }
    let allowed = |index: usize| allowed.get(index).copied().unwrap_or(false);

    // After a stop nothing is playing: the last track can come up.
    let playing = state
        .playlist
        .current_index()
        .filter(|_| state.playback_state != PlaybackState::Stopped);
    let index = match (state.playback_mode, state.shuffle.as_mut()) {
        // Anything loaded has been heard in this shuffle cycle, even if
        // stopped since -- the cycle plays everything else first. The
        // track playing can be another one, from the queue.
        (PlaybackMode::Shuffle, Some(shuffle)) => {
            shuffle.jump_to_random(allowed, state.playlist.current_index().is_some(), playing)
        }
        _ => {
            let candidates: Vec<usize> = (0..len).filter(|&i| allowed(i)).collect();
            random_track(&candidates, playing)
        }
    };
    let Some(index) = index else {
        return;
    };
    let play = state.playback_state != PlaybackState::Paused;
    drop_queued_audio(state, true, event_tx);
    match load_track(state, index, event_tx) {
        Ok(()) if play => set_playback_state(state, PlaybackState::Playing, event_tx),
        Ok(()) => {}
        Err(e) => report(event_tx, e),
    }
}

/// Takes `index` out of the playlist and the queue; `true` if it was the
/// track playing.
fn remove_index(state: &mut EngineState, index: usize) -> bool {
    let removed_current = state.playlist.current_index() == Some(index);
    state.playlist.remove(index);
    state.queue.retain(|&i| i != index);
    for queued in state.queue.iter_mut() {
        if *queued > index {
            *queued -= 1;
        }
    }
    // The playlist goes on from the track before the one taken out, so
    // what followed it still comes next.
    state.context = match state.context {
        Some(context) if context == index => index.checked_sub(1),
        Some(context) if context > index => Some(context - 1),
        context => context,
    };
    removed_current
}

fn switch_playlist(
    state: &mut EngineState,
    id: i64,
    paths: Vec<std::path::PathBuf>,
    event_tx: &Sender<EngineEvent>,
) {
    let paths = crate::cue::expand_cue_sheets(paths);
    let playing = state
        .playlist
        .current()
        .filter(|_| state.playback_state != PlaybackState::Stopped)
        .map(|track| track.path.clone());
    let metadata = load_metadata_with_progress(&paths, event_tx);
    let tracks: Vec<Track> = paths
        .into_iter()
        .zip(metadata)
        .map(|(path, metadata)| Track { path, metadata })
        .collect();
    // The decoder keeps playing what it has; if that song is in the new
    // playlist too, it's the current one there.
    let current = playing.and_then(|path| tracks.iter().position(|t| t.path == path));
    state.playlist = Playlist::from_tracks(tracks);
    if let Some(index) = current {
        state.playlist.set_current_index(index);
    }
    state.playlist_id = id;
    state.queue.clear();
    state.context = current;
    rebuild_shuffle_order(state, current);
    send_playlist_update(state, event_tx);
}

fn append_to_playlist(
    state: &mut EngineState,
    paths: Vec<std::path::PathBuf>,
    event_tx: &Sender<EngineEvent>,
) {
    let paths = crate::cue::expand_cue_sheets(paths);
    if paths.is_empty() {
        return;
    }
    let metadata = load_metadata_with_progress(&paths, event_tx);
    let current = state.playlist.current_index();
    let mut tracks = state.playlist.tracks().to_vec();
    tracks.extend(
        paths
            .into_iter()
            .zip(metadata)
            .map(|(path, metadata)| Track { path, metadata }),
    );
    state.playlist = Playlist::from_tracks(tracks);
    if let Some(index) = current {
        state.playlist.set_current_index(index);
    }
    rebuild_shuffle_order(state, current);
    send_playlist_update(state, event_tx);
}

/// `load_metadata_parallel`, reporting `LoadProgress` at most every
/// `LOAD_PROGRESS_INTERVAL` (plus once at the end) so a big load doesn't
/// flood the UI's event queue.
fn load_metadata_with_progress(
    paths: &[std::path::PathBuf],
    event_tx: &Sender<EngineEvent>,
) -> Vec<crate::TrackMetadata> {
    let mut last_sent = Instant::now();
    load_metadata_parallel(paths, |done, total| {
        if done == total || last_sent.elapsed() >= LOAD_PROGRESS_INTERVAL {
            let _ = event_tx.send(EngineEvent::LoadProgress { done, total });
            last_sent = Instant::now();
        }
    })
}

/// Rebuilds the shuffle cycle for the playlist's current length -- a no-op
/// unless shuffle is the active mode. `anchor`, if given, is kept as the
/// cycle's first entry so rebuilding doesn't interrupt what's playing.
fn rebuild_shuffle_order(state: &mut EngineState, anchor: Option<usize>) {
    if state.playback_mode == PlaybackMode::Shuffle && state.shuffle_albums {
        state.shuffle = Some(ShuffleOrder::by_album(albums_of(state.playlist.tracks()), anchor));
    } else if state.playback_mode == PlaybackMode::Shuffle {
        state.shuffle = Some(ShuffleOrder::new(state.playlist.len(), anchor));
    }
}

fn send_playlist_update(state: &EngineState, event_tx: &Sender<EngineEvent>) {
    let _ = event_tx.send(EngineEvent::PlaylistUpdated {
        tracks: state.playlist.tracks().to_vec(),
        current_index: state.playlist.current_index(),
        playlist_id: state.playlist_id,
    });
}

/// Opens track `index` and makes it the current one. If it can't be
/// opened, nothing changes -- the previous track stays current and loaded,
/// playing or not -- and what went wrong comes back, for the caller to
/// [`report`].
fn load_track(state: &mut EngineState, index: usize, event_tx: &Sender<EngineEvent>) -> Result<(), String> {
    load_track_crossfading(state, index, event_tx, None)
}

/// Loads the track at `index` as [`load_track`] does -- with `fade`, the
/// song playing fading out under it over that long.
fn load_track_crossfading(
    state: &mut EngineState,
    index: usize,
    event_tx: &Sender<EngineEvent>,
    fade: Option<Duration>,
) -> Result<(), String> {
    let Some(track) = state.playlist.tracks().get(index).cloned() else {
        // (Counted from 1, in a type usize::MAX + 1 fits.)
        return Err(format!("There's no track {} in the playlist", index as u128 + 1));
    };

    // No sound output so far: one plugged in since is taken up now, not
    // at the next check.
    if state.without_output {
        switch_output(state, event_tx, Failure::Quiet);
    }
    let mut opened = state.pipeline.open_track_crossfading(Box::new(TrackDecoder::new()), &track.path, fade);
    if let Err(PipelineError::Output(e @ (OutputError::StreamError(_) | OutputError::DeviceUnavailable(_)))) = &opened {
        // The chosen device wouldn't play: on the system default instead,
        // and the track tried again there. (Not for a format it won't
        // take: that's this track's, and the device plays others.)
        if pass_over_chosen_output(state, state.output_device.clone().as_deref(), e) {
            switch_output(state, event_tx, Failure::Said);
            opened = state.pipeline.open_track(Box::new(TrackDecoder::new()), &track.path);
        }
    }
    let info = opened.map_err(|e| {
        let name = track.path.file_name().unwrap_or(track.path.as_os_str());
        format!("Can't play {}: {e}", name.to_string_lossy())
    })?;
    state.playlist.set_current_index(index);
    state.context = Some(index);
    state.draining = None;
    state.draining_stops_after = false;
    state.sample_rate = info.sample_rate;
    state.channels = info.channels;
    state.samples_played = 0;
    state.track_frames = (info.duration_ms != u64::MAX && info.duration_ms > 0)
        .then(|| info.duration_ms.saturating_mul(u64::from(info.sample_rate)) / 1000);
    state.crossfade_decided = false;
    // Its level set before any of it is heard.
    state.pipeline.set_loudness(loudness_factor(state, index), false);
    measure_ahead(state);
    if state.waveform_enabled {
        spawn_waveform_computation(state, track.path.clone(), index, event_tx.clone());
    }
    let _ = event_tx.send(EngineEvent::TrackChanged {
        index,
        track: Box::new(track),
    });
    Ok(())
}

fn report(event_tx: &Sender<EngineEvent>, error: String) {
    let _ = event_tx.send(EngineEvent::Error(error));
}

/// Computes waveform peaks on a dedicated, short-lived thread with its own
/// decoder/file handle, so a multi-minute track doesn't stall playback (the
/// playback thread is busy decoding the *same* file for output at the same
/// time).
///
/// Skipping quickly through tracks would otherwise pile up one full-file
/// decode per track (each on several cores, see `compute_peaks`), so the
/// previous track's computation is cancelled, and a new one only starts
/// once its track has stayed current for `WAVEFORM_START_DELAY`.
fn spawn_waveform_computation(
    state: &mut EngineState,
    path: std::path::PathBuf,
    index: usize,
    event_tx: Sender<EngineEvent>,
) {
    if let Some(previous) = state.waveform_cancel.take() {
        previous.store(true, Ordering::Relaxed);
    }
    let cancel = Arc::new(AtomicBool::new(false));
    state.waveform_cancel = Some(cancel.clone());
    let spawned = std::thread::Builder::new()
        .name("openbar5000-waveform".into())
        .spawn(move || {
            crate::background::lower_thread_priority();
            std::thread::sleep(WAVEFORM_START_DELAY);
            if cancel.load(Ordering::Relaxed) {
                return;
            }
            if let Ok(Some(channels)) =
                crate::waveform::compute_peaks_cancellable(&path, WAVEFORM_BUCKET_COUNT, &cancel)
            {
                let _ = event_tx.send(EngineEvent::WaveformReady { index, channels });
            }
        });
    // Short of threads (as with a demanding game running): the track plays
    // without its waveform.
    if let Err(e) = spawned {
        tracing::warn!("no waveform for this track: couldn't start its thread: {e}");
    }
}

/// What the song at `index` is multiplied by to even out its loudness:
/// from its ReplayGain tags, else its measurement (if its file hasn't
/// changed since), else nothing.
fn loudness_factor(state: &EngineState, index: usize) -> f32 {
    let Some(track) = state.playlist.tracks().get(index) else {
        return 1.0;
    };
    crate::gain_factor(state.loudness_mode, &track.metadata.replaygain, valid_measurement(state, &track.path))
}

/// `path`'s measured loudness, unless its file has changed since.
fn valid_measurement<'a>(state: &'a EngineState, path: &std::path::Path) -> Option<&'a crate::MeasuredLoudness> {
    let known = state.loudness_known.get(path)?;
    (crate::FileStamp::of(path) == Some(known.stamp)).then_some(&known.loudness)
}

/// The song playing to its level now, gliding (the mode, its tags or its
/// measurement changed).
fn update_loudness(state: &mut EngineState) {
    if let Some(index) = state.playlist.current_index() {
        let factor = loudness_factor(state, index);
        state.pipeline.set_loudness(factor, true);
    }
}

/// Whether the song at `index` is to be measured: loudness is evened out,
/// and it has neither the tags the mode goes by nor a measurement.
fn wants_measuring(state: &EngineState, index: usize) -> bool {
    let Some(track) = state.playlist.tracks().get(index) else {
        return false;
    };
    let tags = &track.metadata.replaygain;
    let tagged = match state.loudness_mode {
        crate::LoudnessMode::Off => return false,
        crate::LoudnessMode::Track => tags.track_gain.is_some(),
        crate::LoudnessMode::Album => tags.track_gain.is_some() || tags.album_gain.is_some(),
    };
    !tagged
        && !state.loudness_unmeasurable.contains(&track.path)
        && valid_measurement(state, &track.path).is_none()
}

/// Measures, on a thread of its own, the song playing if it wants it, else
/// the one to play next -- one song at a time, so skipping through songs
/// doesn't start a pile of them; the next is started as each is done.
/// While a song plays the next is measured, so it's known before it starts.
fn measure_ahead(state: &mut EngineState) {
    if state.loudness_measuring.is_some() {
        return;
    }
    let next = state.queue.front().copied().or_else(|| upcoming(state).first().copied());
    let Some(index) = state.playlist.current_index().into_iter().chain(next).find(|&i| wants_measuring(state, i)) else {
        return;
    };
    let path = state.playlist.tracks()[index].path.clone();
    let measured_tx = state.measured_tx.clone();
    let thread_path = path.clone();
    let spawned = std::thread::Builder::new().name("openbar5000-loudness".into()).spawn(move || {
        crate::background::lower_thread_priority();
        // The file's stamp from before it's read: changed while it's being
        // measured, it's measured again next time.
        let stamp = crate::FileStamp::of(&thread_path);
        let measured = std::panic::catch_unwind(|| crate::measure_loudness(&thread_path, &AtomicBool::new(false)))
            .ok()
            .flatten();
        let known = stamp.zip(measured).map(|(stamp, loudness)| crate::KnownLoudness {
            path: thread_path.clone(),
            loudness,
            stamp,
        });
        let _ = measured_tx.send(Measured { path: thread_path, known });
    });
    match spawned {
        Ok(_) => state.loudness_measuring = Some(path),
        // Short of threads: played as it is.
        Err(e) => tracing::warn!("loudness not measured: couldn't start its thread: {e}"),
    }
}

/// A song measured: kept (and handed to the app to keep), the song playing
/// brought to its level if it's the one, and the next one measured.
fn took_measurement(state: &mut EngineState, measured: Measured, event_tx: &Sender<EngineEvent>) {
    state.loudness_measuring = None;
    match measured.known {
        Some(known) => {
            let _ = event_tx.send(EngineEvent::LoudnessMeasured(known.clone()));
            state.loudness_known.insert(measured.path, known);
            update_loudness(state);
        }
        None => {
            tracing::warn!("couldn't measure the loudness of {}", measured.path.display());
            state.loudness_unmeasurable.insert(measured.path);
        }
    }
    measure_ahead(state);
}

/// While playing out the end (see `EngineState::draining`): stops once the
/// output has played it all, or the deadline has passed.
fn finish_draining(state: &mut EngineState, event_tx: &Sender<EngineEvent>) {
    let Some(deadline) = state.draining else { return };
    if state.pipeline.queued_samples() == 0 || Instant::now() >= deadline {
        state.draining = None;
        state.draining_stops_after = false;
        set_playback_state(state, PlaybackState::Stopped, event_tx);
    }
}

/// Called when a track reaches its end on its own (not via an explicit
/// Next/Previous command) -- the one place RepeatOne applies, replaying the
/// same track instead of moving on.
fn on_track_finished(state: &mut EngineState, event_tx: &Sender<EngineEvent>) {
    // Asked to stop here: what the output holds plays out, then it stops.
    // Play then goes on with what follows.
    if state.stop_after_current {
        set_stop_after_current(state, false, event_tx);
        stop_once_played_out(state, event_tx);
        state.draining_stops_after = state.draining.is_some();
        return;
    }
    // A queued track always wins, even over RepeatOne -- the user asked for
    // it explicitly.
    if state.playback_mode == PlaybackMode::RepeatOne && state.queue.is_empty() {
        if let Some(index) = state.playlist.current_index() {
            // A queued track played again stays a detour.
            let context = state.context;
            match load_track(state, index, event_tx) {
                Ok(()) => {
                    state.context = context;
                    return;
                }
                // Gone since it started playing: go on to the next.
                Err(e) => report(event_tx, e),
            }
        }
    }
    advance_to_next_track(state, event_tx);
}

/// The shortest fade worth starting: with less of the song left, it just
/// ends, and the next follows.
const MIN_CROSSFADE: Duration = Duration::from_millis(250);

/// When crossfading is on and the song playing is within a fade of its end,
/// starts the next one fading in under it (see `crate::crossfade`). The fade
/// is never more than half the song (a short one isn't all fade), and ends
/// where the song does.
fn maybe_start_crossfade(state: &mut EngineState, event_tx: &Sender<EngineEvent>) {
    let Some(seconds) = state.crossfade.fade_seconds() else {
        return;
    };
    // Stopping after this song: nothing to fade into.
    if state.crossfade_decided || state.pipeline.crossfading() || state.stop_after_current {
        return;
    }
    let Some(total) = state.track_frames else {
        return;
    };
    let rate = u64::from(state.sample_rate.max(1));
    let played = state.samples_played / u64::from(state.channels.max(1));
    let fade = ((f64::from(seconds) * rate as f64) as u64).min(total / 2);
    if played.saturating_add(fade) < total {
        return;
    }
    state.crossfade_decided = true;
    let left = Duration::from_secs_f64(total.saturating_sub(played) as f64 / rate as f64);
    if left >= MIN_CROSSFADE {
        start_crossfade(state, event_tx, left);
    }
}

/// Starts the song that follows fading in over `fade`, as the one playing
/// fades out -- the same song [`on_track_finished`] would go on to. Not
/// into a song too short for the fade, nor (unless asked) another of the
/// same album. Should the song not open, nothing changes: it's tried again
/// when the one playing ends, and what's wrong said then.
fn start_crossfade(state: &mut EngineState, event_tx: &Sender<EngineEvent>, fade: Duration) {
    // Choosing it takes it out of the queue, or moves the shuffle on: put
    // back unless it's played.
    let saved = (state.queue.clone(), state.shuffle.clone(), state.context);
    let started = choose_next(state).is_some_and(|(next, detour_from)| {
        let tracks = state.playlist.tracks();
        let Some(following) = tracks.get(next) else {
            return false;
        };
        let long_enough = following.metadata.duration >= fade * 2;
        let same_album =
            state.playlist.current().is_some_and(|playing| same_album(&playing.metadata, &following.metadata));
        if !long_enough || (same_album && !state.crossfade.within_albums) {
            return false;
        }
        let opened = load_track_crossfading(state, next, event_tx, Some(fade)).is_ok();
        if let (true, Some(context)) = (opened, detour_from) {
            state.context = context;
        }
        opened
    });
    if !started {
        (state.queue, state.shuffle, state.context) = saved;
    }
}

/// What follows the song playing when it ends, as [`on_track_finished`]
/// goes on: the queue's first, the same song again in RepeatOne, else the
/// playback mode's next -- taken out of the queue (or the shuffle moved on)
/// as playing it does. With the context to put back once it's loaded, for
/// a detour from the playlist's order.
fn choose_next(state: &mut EngineState) -> Option<(usize, Option<Option<usize>>)> {
    let context = state.context;
    if state.playback_mode == PlaybackMode::RepeatOne && state.queue.is_empty() {
        return state.playlist.current_index().map(|index| (index, Some(context)));
    }
    if let Some(queued) = state.queue.pop_front() {
        return Some((queued, Some(context)));
    }
    mode_next_index(state, context).map(|index| (index, None))
}

/// Whether two songs are of the same album: the same album title (tagged),
/// by the same album artist -- or artist, where there's none.
fn same_album(a: &crate::TrackMetadata, b: &crate::TrackMetadata) -> bool {
    !a.album.trim().is_empty()
        && a.album.trim().eq_ignore_ascii_case(b.album.trim())
        && album_artist(a).trim().eq_ignore_ascii_case(album_artist(b).trim())
}

/// The album artist, or the artist where there's none.
fn album_artist(metadata: &crate::TrackMetadata) -> &str {
    if metadata.album_artist.is_empty() { &metadata.artist } else { &metadata.album_artist }
}

/// Goes on to the next track (the queue's, else the playback mode's),
/// skipping any that can't be opened, each tried once. Playing or paused
/// stays so; when the playlist runs out (or nothing in it opens),
/// playback stops.
fn advance_to_next_track(state: &mut EngineState, event_tx: &Sender<EngineEvent>) {
    // On from where the playlist was, not from a queued track playing.
    let context = state.context;
    let mut from = context;
    let mut tried = HashSet::new();
    let mut skipped = Vec::new();
    let opened = loop {
        let (next, queued) = match state.queue.pop_front() {
            Some(queued) => (Some(queued), true),
            None => (mode_next_index(state, from), false),
        };
        let Some(next) = next.filter(|&next| queued || tried.insert(next)) else {
            break false;
        };
        match load_track(state, next, event_tx) {
            Ok(()) => {
                if queued {
                    state.context = context;
                }
                break true;
            }
            Err(e) => {
                skipped.push(e);
                if !queued {
                    from = Some(next);
                }
            }
        }
    };
    if !opened {
        stop_once_played_out(state, event_tx);
    }
    // After the track change, so the status bar ends on what was skipped.
    for e in skipped {
        report(event_tx, e);
    }
}

/// Nothing follows: what the output still holds plays to its end, and
/// playback stops once it has (see `EngineState::draining`).
fn stop_once_played_out(state: &mut EngineState, event_tx: &Sender<EngineEvent>) {
    state.pipeline.finish_output();
    if state.playback_state == PlaybackState::Playing && state.pipeline.queued_samples() > 0 {
        state.draining = Some(Instant::now() + state.pipeline.time_until_empty() + DRAIN_GRACE);
    } else {
        set_playback_state(state, PlaybackState::Stopped, event_tx);
    }
}

/// Turns "stop after current" on or off, telling the app.
fn set_stop_after_current(state: &mut EngineState, stop: bool, event_tx: &Sender<EngineEvent>) {
    state.stop_after_current = stop;
    let _ = event_tx.send(EngineEvent::StopAfterCurrentChanged(stop));
}

/// The playlist's albums for shuffling by album, each its songs' indices
/// in the playlist's order: the songs of one album (see [`same_album`]),
/// or, untagged, of one folder.
fn albums_of(tracks: &[crate::Track]) -> Vec<Vec<usize>> {
    let mut keys: HashMap<(String, String), usize> = HashMap::new();
    let mut albums: Vec<Vec<usize>> = Vec::new();
    for (index, track) in tracks.iter().enumerate() {
        let metadata = &track.metadata;
        let key = if metadata.album.trim().is_empty() {
            (String::new(), crate::track_file(&track.path).parent().map(|dir| dir.to_string_lossy().into_owned()).unwrap_or_default())
        } else {
            (metadata.album.trim().to_lowercase(), album_artist(metadata).trim().to_lowercase())
        };
        let at = *keys.entry(key).or_insert_with(|| {
            albums.push(Vec::new());
            albums.len() - 1
        });
        albums[at].push(index);
    }
    albums
}

/// Plays `index`, taken out of the queue, now: a detour, so the playlist
/// still goes on from where it was afterwards.
fn play_from_queue(state: &mut EngineState, index: usize, event_tx: &Sender<EngineEvent>) {
    let context = state.context;
    drop_queued_audio(state, true, event_tx);
    match load_track(state, index, event_tx) {
        Ok(()) => {
            state.context = context;
            set_playback_state(state, PlaybackState::Playing, event_tx);
        }
        Err(e) => report(event_tx, e),
    }
}

/// See [`EngineCommand::PlayUpcoming`].
fn play_upcoming(state: &mut EngineState, n: usize, event_tx: &Sender<EngineEvent>) {
    // Skipping to it moves the shuffle on past the songs before it: put
    // back if it doesn't open.
    let saved = state.shuffle.clone();
    let index = if state.playback_mode == PlaybackMode::Shuffle {
        let fresh = shuffle_not_started(state);
        state.shuffle.as_mut().and_then(|shuffle| shuffle.skip_to(n, fresh))
    } else {
        upcoming(state).get(n).copied()
    };
    let Some(index) = index else {
        return;
    };
    drop_queued_audio(state, true, event_tx);
    match load_track(state, index, event_tx) {
        Ok(()) => set_playback_state(state, PlaybackState::Playing, event_tx),
        Err(e) => {
            state.shuffle = saved;
            report(event_tx, e);
        }
    }
}

/// In shuffle mode, nothing played yet: the shuffle's first track is still
/// to come.
fn shuffle_not_started(state: &EngineState) -> bool {
    state.context.is_none() && state.playlist.current_index().is_none()
}

/// Where the playlist goes on after the queue, in the playback mode's order
/// (see [`EngineEvent::QueueUpdated`]).
fn upcoming(state: &EngineState) -> Vec<usize> {
    let len = state.playlist.len();
    let from = state.context;
    // Never more than the limit is built: this runs on every wake of the
    // playback thread, and a library can hold tens of thousands of tracks.
    let limit = crate::UPCOMING_LIMIT;
    match state.playback_mode {
        PlaybackMode::Shuffle => state
            .shuffle
            .as_ref()
            .map(|shuffle| shuffle.upcoming(shuffle_not_started(state)).iter().take(limit).copied().collect())
            .unwrap_or_default(),
        PlaybackMode::Normal | PlaybackMode::RepeatOne => (from.map_or(0, |i| i + 1)..len).take(limit).collect(),
        // Round to the track before this one: every other track, once.
        PlaybackMode::RepeatAll => match from {
            Some(from) => (1..len).map(|step| (from + step) % len).take(limit).collect(),
            None => (0..len).take(limit).collect(),
        },
    }
}

/// Sends `QueueUpdated` when the queue or what follows it has changed since
/// it was last sent.
fn send_queue_update(state: &mut EngineState, event_tx: &Sender<EngineEvent>) {
    let now = (state.queue.iter().copied().collect::<Vec<_>>(), upcoming(state));
    if state.queue_sent.as_ref() != Some(&now) {
        let (queued, upcoming) = now.clone();
        state.queue_sent = Some(now);
        let _ = event_tx.send(EngineEvent::QueueUpdated { queued, upcoming });
        // What's next may be another song: measured before it starts.
        measure_ahead(state);
    }
}

/// Where the active playback mode goes after track `from`, ignoring the
/// queue.
fn mode_next_index(state: &mut EngineState, from: Option<usize>) -> Option<usize> {
    match state.playback_mode {
        PlaybackMode::Shuffle => state.shuffle.as_mut().and_then(ShuffleOrder::advance),
        PlaybackMode::Normal | PlaybackMode::RepeatOne => {
            let next = from.map(|i| i + 1).unwrap_or(0);
            (next < state.playlist.len()).then_some(next)
        }
        PlaybackMode::RepeatAll => {
            let len = state.playlist.len();
            let next = from.map(|i| i + 1).unwrap_or(0);
            // (`then`, not `then_some`: `next % len` mustn't be worked out
            // when there's nothing to divide by.)
            (len > 0).then(|| next % len)
        }
    }
}

fn set_playback_state(
    state: &mut EngineState,
    new_state: PlaybackState,
    event_tx: &Sender<EngineEvent>,
) {
    if state.playback_state != new_state {
        state.playback_state = new_state;
        let _ = event_tx.send(EngineEvent::PlaybackStateChanged(new_state));
    }
    if new_state == PlaybackState::Playing {
        // Counted from here: running dry while stopped or paused isn't one.
        state.underruns_seen = state.pipeline.underruns();
        // Resumed while playing out the end: the time a pause took doesn't
        // count against it.
        if state.draining.is_some() {
            state.draining = Some(Instant::now() + state.pipeline.time_until_empty() + DRAIN_GRACE);
        }
    }
}

/// Tells the UI when the output has run dry since it last did.
fn report_underruns(state: &mut EngineState, event_tx: &Sender<EngineEvent>) {
    let total = state.pipeline.underruns();
    if total > state.underruns_seen {
        state.underruns_seen = total;
        let _ = event_tx.send(EngineEvent::Underrun { total });
    }
}

/// Drops the audio queued in the output but not heard yet, so a pause,
/// seek or track change takes effect at once instead of after it. With
/// `resume_here` the decoder steps back to what was last heard, so playing
/// on continues from exactly there.
fn drop_queued_audio(state: &mut EngineState, resume_here: bool, event_tx: &Sender<EngineEvent>) {
    // Nothing left of the end being played out, either. The song plays on
    // from here (a pause, a seek) to its end again: if that end was to be
    // the stop, it still is.
    let stop_after = std::mem::take(&mut state.draining_stops_after);
    if state.draining.take().is_some() && stop_after && resume_here {
        set_stop_after_current(state, true, event_tx);
    }
    let queued = state.pipeline.queued_samples() as u64;
    if queued == 0 {
        return;
    }
    let channels = state.channels.max(1) as u64;
    let audible = state.samples_played.saturating_sub(queued) / channels * channels;
    state.pipeline.flush();
    if resume_here && state.playlist.current().is_some() {
        let frames = audible / channels;
        let position = Duration::from_secs_f64(frames as f64 / state.sample_rate.max(1) as f64);
        if state.pipeline.seek(position).is_ok() {
            state.samples_played = audible;
        }
    } else {
        state.samples_played = audible;
    }
}

/// The chosen device, unless it's being passed over for not playing (see
/// `EngineState::unstartable`).
fn usable_request(state: &EngineState) -> Option<&str> {
    let requested = state.output_request.as_deref()?;
    match &state.unstartable {
        Some(passed_over) if passed_over.id == requested => None,
        _ => Some(requested),
    }
}

/// After the output on `device` failed with `error`: if that was the
/// chosen device, it's passed over for a while (see
/// `EngineState::unstartable`) and `true` -- the system default is to be
/// used instead.
fn pass_over_chosen_output(state: &mut EngineState, device: Option<&str>, error: &OutputError) -> bool {
    let Some(chosen) = usable_request(state).filter(|&chosen| device == Some(chosen)).map(str::to_string) else {
        return false;
    };
    tracing::warn!("the chosen audio output won't play ({error}): on the system default for now");
    let devices = connected_ids(&crate::output::output_devices());
    state.unstartable = Some(Unstartable { id: chosen, devices });
    true
}

/// The device playback should be on right now: the chosen one if it's
/// connected (and plays), otherwise the system default. `None` when that
/// can't be told (no devices at all) -- leave things as they are.
fn output_target(state: &EngineState, devices: &[crate::output::OutputDeviceInfo]) -> Option<Option<String>> {
    if let Some(requested) = usable_request(state) {
        // Looked up even while playing on it, to notice it being unplugged.
        if devices.iter().any(|d| d.id == requested) {
            return Some(Some(requested.to_string()));
        }
    }
    crate::output::default_output_device().map(|device| Some(device.id))
}

/// What [`switch_output`] does when it can't open the device.
#[derive(Clone, Copy)]
enum Failure {
    /// Sends the error, for the app to show.
    Said,
    /// Only logs it: trying again for an output already said to be missing.
    Quiet,
}

/// Moves playback to the device `output_request` calls for (or the system
/// default, while it's passed over), carrying on from what was audible:
/// the old device's queued audio is dropped, so the decoder steps back to
/// the heard position.
fn switch_output(state: &mut EngineState, event_tx: &Sender<EngineEvent>, failure: Failure) {
    let sink = match CpalSink::open(usable_request(state)) {
        Ok(sink) => sink,
        Err(e) => {
            match failure {
                Failure::Said => {
                    let _ = event_tx.send(EngineEvent::Error(e.to_string()));
                }
                Failure::Quiet => tracing::debug!("still no sound output: {e}"),
            }
            return;
        }
    };
    let channels = state.channels.max(1) as u64;
    let audible = state
        .samples_played
        .saturating_sub(state.pipeline.queued_samples() as u64)
        / channels
        * channels;
    let id = sink.device_id().map(str::to_string);
    let name = sink.device_name().to_string();
    if let Err(e) = state.pipeline.replace_sink(Box::new(sink)) {
        if let PipelineError::Output(error @ (OutputError::StreamError(_) | OutputError::DeviceUnavailable(_))) = &e {
            if pass_over_chosen_output(state, id.as_deref(), error) {
                // The output playing now carries on -- unless it's another
                // than the system default, which it then goes to.
                let default = crate::output::default_output_device().map(|device| device.id);
                if state.output_device != default {
                    switch_output(state, event_tx, Failure::Said);
                }
                return;
            }
        }
        let _ = event_tx.send(EngineEvent::Error(e.to_string()));
        return;
    }
    // A new output, counted afresh.
    state.underruns_seen = state.pipeline.underruns();
    state.without_output = false;
    tracing::info!("audio output: {name}");
    let fallback = state.output_request.is_some() && state.output_request != id;
    state.output_device = id;
    if state.playlist.current().is_some() && audible > 0 {
        let frames = audible / channels;
        let position = Duration::from_secs_f64(frames as f64 / state.sample_rate.max(1) as f64);
        if state.pipeline.seek(position).is_ok() {
            state.samples_played = audible;
        }
    }
    let _ = event_tx.send(EngineEvent::OutputDeviceChanged { name, fallback });
}

