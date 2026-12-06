use crate::playlist::Track;
use crate::waveform::WaveformChannel;

/// The most tracks `EngineEvent::QueueUpdated` lists as upcoming.
pub const UPCOMING_LIMIT: usize = 100;

/// Sent from the playback thread to the UI thread. The UI drains these via a
/// timer on the Slint event loop (see `crates/app`) and never talks to the
/// engine thread directly otherwise.
#[derive(Debug, Clone)]
pub enum EngineEvent {
    TrackChanged {
        index: usize,
        /// Boxed: a track (with all its tags) is far larger than every
        /// other event, which are sent many times a second.
        track: Box<Track>,
    },
    PlaybackStateChanged(PlaybackState),
    Error(String),
    /// The output ran dry while playing (see `OutputSink::underruns`):
    /// decoding didn't keep up, as when the machine is at its limit. Sent
    /// when it happens, with how often it has since the output was opened.
    Underrun { total: u64 },
    /// Sent on a fresh load and again whenever the playlist's contents
    /// change (track removed, playlist cleared). `current_index` reflects
    /// what's still playing/loaded after the change, if anything.
    PlaylistUpdated {
        tracks: Vec<Track>,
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
        done: usize,
        total: usize,
    },
    /// The whole track's waveform outline, one entry per channel, computed
    /// on a background thread after `TrackChanged`; drives the waveform
    /// seekbar.
    WaveformReady {
        index: usize,
        channels: Vec<WaveformChannel>,
    },
    /// Live spectrum bars (and, if enabled, their falling peak markers) for
    /// the audio currently being written to the output device, sent at the
    /// configured interval while enabled.
    SpectrumUpdate {
        bars: Vec<f32>,
        peaks: Vec<f32>,
    },
    /// What plays next, sent whenever it changes: `queued`, the playlist
    /// indices the user queued (played first, in order), then `upcoming`,
    /// where the playlist goes on after them in the playback mode's order
    /// (at most [`UPCOMING_LIMIT`]; in shuffle mode, the rest of the
    /// current shuffle cycle). Indices are into the latest
    /// `PlaylistUpdated`'s tracks.
    QueueUpdated { queued: Vec<usize>, upcoming: Vec<usize> },
    /// Playback now goes to this device; `fallback` when it's the system
    /// default standing in for a chosen device that isn't connected.
    OutputDeviceChanged { name: String, fallback: bool },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaybackState {
    Stopped,
    Playing,
    Paused,
}
