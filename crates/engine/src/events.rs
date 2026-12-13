//! What the engine tells the app.

use crate::playlist::Track;
use crate::waveform::WaveformChannel;

/// The most tracks `EngineEvent::QueueUpdated` lists as upcoming.
pub const UPCOMING_LIMIT: usize = 100;

/// Sent from the playback thread to the UI thread. The UI drains these via a
/// timer on the Slint event loop (see `crates/app`) and never talks to the
/// engine thread directly otherwise.
#[derive(Debug, Clone)]
pub enum EngineEvent {
    /// Another song is current (it may not be playing yet).
    TrackChanged {
        /// Where it is in the playlist.
        index: usize,
        /// Boxed: a track (with all its tags) is far larger than every
        /// other event, which are sent many times a second.
        track: Box<Track>,
    },
    /// Playing, paused or stopped now.
    PlaybackStateChanged(PlaybackState),
    /// Something went wrong, said for the user (a song that won't open, a
    /// device that failed).
    Error(String),
    /// The output ran dry while playing (see `OutputSink::underruns`):
    /// decoding didn't keep up, as when the machine is at its limit. Sent
    /// when it happens, with how often it has since the output was opened.
    Underrun {
        /// How many times, since the output was opened.
        total: u64,
    },
    /// Sent on a fresh load and again whenever the playlist's contents
    /// change (track removed, playlist cleared). `current_index` reflects
    /// what's still playing/loaded after the change, if anything.
    PlaylistUpdated {
        /// All its songs, in order.
        tracks: Vec<Track>,
        /// Where the current song is in `tracks`, if one is.
        current_index: Option<usize>,
        /// Which playlist this is (see `EngineCommand::SwitchPlaylist`), so
        /// an update still in flight after a switch is saved to the right
        /// one.
        playlist_id: i64,
    },
    /// Sent periodically while a `LoadPlaylist`/`LoadFolder`/
    /// `RefreshMetadata` reads tags, so the UI can show progress; the load
    /// finishes with `PlaylistUpdated`.
    LoadProgress {
        /// Songs read so far.
        done: usize,
        /// Songs to read in all.
        total: usize,
    },
    /// The whole track's waveform outline, one entry per channel, computed
    /// on a background thread after `TrackChanged`; drives the waveform
    /// seekbar.
    WaveformReady {
        /// The song's place in the playlist, to tell a late one apart.
        index: usize,
        /// One outline per channel.
        channels: Vec<WaveformChannel>,
    },
    /// A song with no ReplayGain tags measured for evening out loudness
    /// (see [`crate::LoudnessMode`]): for the app to keep and hand back
    /// with [`crate::EngineCommand::KnownLoudness`] next time, so each song
    /// is measured once.
    LoudnessMeasured(crate::KnownLoudness),
    /// Live spectrum bars (and, if enabled, their falling peak markers) for
    /// the audio currently being written to the output device, sent at the
    /// configured interval while enabled.
    SpectrumUpdate {
        /// Each bar's height, 0.0 to 1.0, lowest frequency first.
        bars: Vec<f32>,
        /// Each bar's peak marker, as `bars`; empty when they're off.
        peaks: Vec<f32>,
    },
    /// What plays next, sent whenever it changes: `queued`, the playlist
    /// indices the user queued (played first, in order), then `upcoming`,
    /// where the playlist goes on after them in the playback mode's order
    /// (at most [`UPCOMING_LIMIT`]; in shuffle mode, the rest of the
    /// current shuffle cycle). Indices are into the latest
    /// `PlaylistUpdated`'s tracks.
    QueueUpdated {
        /// Queued by the user, in the order they play.
        queued: Vec<usize>,
        /// Where the playlist goes on after them.
        upcoming: Vec<usize>,
    },
    /// Playback now goes to this device; `fallback` when it's the system
    /// default standing in for a chosen device that isn't connected.
    OutputDeviceChanged {
        /// The device's name, as the system gives it.
        name: String,
        /// The default device, standing in for the one chosen.
        fallback: bool,
    },
    /// "Stop after current" turned on or off: by
    /// [`crate::EngineCommand::SetStopAfterCurrent`], or off by the song
    /// ending and playback stopping.
    StopAfterCurrentChanged(bool),
}

/// Whether the engine is playing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaybackState {
    /// Nothing playing; playing starts the current song from its start.
    Stopped,
    /// Playing.
    Playing,
    /// Paused where it was; playing goes on from there.
    Paused,
}
