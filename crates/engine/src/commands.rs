//! What the app tells the engine to do.

use crate::dsp::EqualizerSettings;
use crate::spectrum::SpectrumConfig;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Plugin effects for the playback chain (see
/// [`EngineCommand::SetPluginEffects`]): taken out once, on the playback
/// thread. Shared only so the command can be `Clone`.
#[derive(Clone, Default)]
pub struct PluginEffects(Arc<Mutex<Vec<Box<dyn plugin_api::Dsp>>>>);

impl PluginEffects {
    /// `effects`, to send in [`EngineCommand::SetPluginEffects`].
    pub fn new(effects: Vec<Box<dyn plugin_api::Dsp>>) -> Self {
        Self(Arc::new(Mutex::new(effects)))
    }

    /// The effects, leaving none behind.
    pub fn take(&self) -> Vec<Box<dyn plugin_api::Dsp>> {
        std::mem::take(&mut *self.0.lock().unwrap_or_else(|e| e.into_inner()))
    }
}

impl std::fmt::Debug for PluginEffects {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let count = self.0.lock().map_or(0, |effects| effects.len());
        write!(f, "PluginEffects({count})")
    }
}

/// How the playlist advances once a track ends (naturally, or via
/// Next/Previous) -- toggled by the shuffle/repeat buttons in the
/// transport bar, and mutually exclusive by construction (there's exactly
/// one active mode, not two independent flags).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PlaybackMode {
    /// Through the playlist in order, stopping after the last song.
    #[default]
    Normal,
    /// Wraps back to the first track once the last one ends (naturally, or
    /// via Next), and symmetrically wraps to the last track if Previous is
    /// pressed on the first one -- the queue repeats as a whole.
    RepeatAll,
    /// Replays the current track in place when it reaches its end.
    /// Explicit Next/Previous still navigate normally (no wraparound) --
    /// this only governs what happens when a track finishes on its own.
    RepeatOne,
    /// Advances through a randomized order that visits every playlist
    /// track once before any repeat.
    Shuffle,
}

/// The id the engine reports in `PlaylistUpdated` for the throwaway
/// playlist the media library plays into (see [`EngineCommand::PlayLibrary`]).
/// Real stored playlists have ids of 1 or more, so `0` can never collide
/// with one -- and the app knows not to persist it.
pub const TEMP_PLAYLIST_ID: i64 = 0;

/// What [`EngineCommand::ForSong`] does to its song.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SongAction {
    /// Plays it now (as `PlayIndex`).
    Play,
    /// Adds it to the end of the queue (as `EnqueueIndex`).
    Enqueue,
    /// Puts it first in the queue (as `EnqueueNext`).
    PlayNext,
    /// Takes it out of the playlist (as `RemoveIndices`).
    Remove,
}

/// Sent from the UI thread to the playback thread. See
/// [`crate::PlaybackEngine`] for how these are consumed.
#[derive(Debug, Clone)]
pub enum EngineCommand {
    /// Plays the current song: from where it was paused, or its start.
    Play,
    /// Pauses where it is.
    Pause,
    /// Pauses when playing, plays otherwise: decided here, by what the
    /// engine is doing when it gets to it, so presses close together (a
    /// double click, a media key) each count, whatever the window has
    /// heard back yet.
    TogglePlayPause,
    /// Stops; playing again starts the song over.
    Stop,
    /// Seek within the current track.
    Seek(Duration),
    /// The next song (the queue's, or the playback mode's).
    Next,
    /// The song before: back one in the shuffle, wrapping to the last in
    /// repeat-all, or back to where a queued song was played from.
    Previous,
    /// 0.0 (silent) to 1.0 (unity gain).
    SetVolume(f32),
    /// Replaces the playlist with these files (tags read on the engine's
    /// thread, with `LoadProgress`), and stops.
    LoadPlaylist(Vec<std::path::PathBuf>),
    /// Loads `paths` as a throwaway "Library" playlist and starts playing at
    /// `start` (the media library's double-click, issue #37). Unlike
    /// `LoadPlaylist`, the tracks are *not* saved to the active named
    /// playlist: the engine reports [`TEMP_PLAYLIST_ID`] in `PlaylistUpdated`,
    /// and they're discarded the moment a named playlist is chosen again.
    PlayLibrary {
        /// The songs, in order.
        paths: Vec<std::path::PathBuf>,
        /// Which of them plays first.
        start: usize,
    },
    /// Adds tracks to the end of the playlist, keeping what's playing.
    AppendToPlaylist(Vec<std::path::PathBuf>),
    /// Recursively scans a folder for audio files and loads them as the
    /// playlist (done on the engine thread so a big or slow folder never
    /// blocks the UI). Sends `EngineEvent::Error` instead, leaving the
    /// playlist untouched, if nothing playable is found.
    LoadFolder(std::path::PathBuf),
    /// Recursively scans a folder for audio files and adds those not in the
    /// playlist yet to its end, keeping what's playing (a music folder
    /// added to the library). Scanned on the engine thread, like
    /// `LoadFolder`; a folder with nothing new changes nothing.
    AppendFolder(std::path::PathBuf),
    /// Jump to a specific index in the current playlist and play it.
    PlayIndex(usize),
    /// Jumps to a random track (the Random button, issue #38), picked from
    /// `among` -- the playlist indices the playlist view shows, since its
    /// search can hide some -- or from the whole playlist when `None`.
    ///
    /// Never the track playing or paused, unless it's the only choice, so
    /// the song always changes; after a stop, any track can come up. In
    /// shuffle mode the pick comes from the tracks the shuffle hasn't
    /// played yet, and the shuffle carries on from it. Like Next, a paused
    /// track change stays paused; from a stop it starts playing, since
    /// playing a song is what the button is for. Does nothing when there's
    /// nothing to pick.
    PlayRandom {
        /// The indices to pick from; `None` for all.
        among: Option<Vec<usize>>,
    },
    /// Removes a single track from the playlist by index.
    RemoveIndex(usize),
    /// Does `action` to the song at `index` -- if that's still the song at
    /// `path`. If the playlist changed since `index` was read (a song
    /// removed before it, another playlist shown), the song is found by its
    /// path; if it's gone, nothing is done. For plugins, whose requests
    /// wait their turn and may find the playlist moved on.
    ForSong {
        /// Where the song was when asked.
        index: usize,
        /// The song.
        path: std::path::PathBuf,
        /// What to do with it.
        action: SongAction,
    },
    /// Removes several tracks at once (indices into the current playlist).
    RemoveIndices(Vec<usize>),
    /// Shows another playlist (`id` is the app's, echoed back in
    /// `PlaylistUpdated`). Unlike `LoadPlaylist`, playback isn't
    /// interrupted: the song playing carries on, and the next one comes
    /// from the new playlist.
    SwitchPlaylist {
        /// The app's id for the playlist.
        id: i64,
        /// Its songs, in order.
        paths: Vec<std::path::PathBuf>,
    },
    /// Takes every song out of the playlist, and stops.
    ClearPlaylist,
    /// Reorders the playlist so position `k` holds the track currently at
    /// `order[k]` (the playlist's Sort submenu). Ignored unless `order` is a
    /// permutation of the playlist's current indices.
    ReorderPlaylist(Vec<usize>),
    /// Re-reads tag metadata for every playlist entry from disk, keeping
    /// order and what's playing.
    RefreshMetadata,
    /// Files renamed on disk (old path, new path): the playlist's songs
    /// follow, where they are, playing on.
    RenameFiles(Vec<(std::path::PathBuf, std::path::PathBuf)>),
    /// Appends a track to the playback queue: queued tracks play next, in
    /// order, ahead of whatever the playback mode would otherwise pick.
    EnqueueIndex(usize),
    /// Puts a track at the front of the queue ("Play Next"): it plays as
    /// soon as the current track ends, ahead of what's queued already.
    EnqueueNext(usize),
    /// Moves the queue's entry at `from` so it ends up at `to` (both
    /// positions in the queue, as `QueueUpdated` lists it). Out of range:
    /// ignored.
    MoveQueued {
        /// Where the entry is.
        from: usize,
        /// Where it goes.
        to: usize,
    },
    /// Takes the queue's entry at this position out of the queue.
    RemoveQueued(usize),
    /// Empties the queue; the playlist carries on in its own order.
    ClearQueue,
    /// Plays the queue's entry at this position now, taking it out of the
    /// queue; the rest of the queue stays.
    PlayQueued(usize),
    /// Plays the track at `position` in `QueueUpdated`'s `upcoming` list
    /// now -- the ones before it are passed over, and in shuffle mode the
    /// shuffle carries on from it rather than being drawn again.
    /// `index` is the playlist track that was shown there: if a song ended
    /// since and the list moved on, it's played where it is now (and
    /// nothing is if it's no longer to come), not whatever took its place.
    PlayUpcoming {
        /// Its place in the `upcoming` list, as shown.
        position: usize,
        /// Its index in the playlist.
        index: usize,
    },
    /// Gates the (otherwise per-chunk) live FFT work in the pipeline --
    /// disabled by default so playback never pays for it unless the
    /// spectrum view is actually visible.
    SetSpectrumEnabled(bool),
    /// Replaces the plugin effects run on every chunk, in order, ahead of
    /// the equalizer (none: an empty list).
    SetPluginEffects(PluginEffects),
    /// Gates whether loading a track spawns a background waveform-peak
    /// computation.
    SetWaveformEnabled(bool),
    /// Channels/amplitude-range/FFT-size/peak-physics settings for the
    /// spectrum analyzer.
    SetSpectrumConfig(SpectrumConfig),
    /// How the playlist goes on when a song ends.
    SetPlaybackMode(PlaybackMode),
    /// The graphic equalizer's bands and on/off switch (issue #7); takes
    /// effect from the next decoded chunk.
    SetEqualizer(EqualizerSettings),
    /// Plays through the output device with this id (see
    /// [`crate::output_devices`]), or `None` to follow the system default
    /// -- including when it changes, e.g. headphones plugged in. A chosen
    /// device that's unplugged falls back to the default until it returns.
    SetOutputDevice(Option<String>),
    /// How songs are evened out in loudness (see [`crate::LoudnessMode`]):
    /// the song playing follows at once, gliding to its new level.
    SetLoudnessMode(crate::LoudnessMode),
    /// Songs' loudness as measured before (the app keeps them, see
    /// [`crate::EngineEvent::LoudnessMeasured`]), so they aren't measured
    /// again.
    KnownLoudness(Vec<crate::KnownLoudness>),
    /// How songs crossfade (see [`crate::CrossfadeSettings`]): from the
    /// next song's start on.
    SetCrossfade(crate::CrossfadeSettings),
    /// Whether shuffle draws whole albums (each played through in the
    /// playlist's order) rather than single songs.
    SetShuffleAlbums(bool),
    /// Whether playback stops when the song playing ends, rather than going
    /// on: once it has, this turns itself off (see
    /// [`crate::EngineEvent::StopAfterCurrentChanged`]).
    SetStopAfterCurrent(bool),
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dsp::{GainDsp, PassthroughDsp};

    #[test]
    fn plugin_effects_are_handed_over_once() {
        let effects = PluginEffects::new(vec![Box::new(GainDsp::new(0.5)), Box::new(PassthroughDsp)]);
        let sent = effects.clone();
        assert_eq!(format!("{effects:?}"), "PluginEffects(2)");
        // Whoever takes them first has them; the clone shares them.
        let taken = sent.take();
        assert_eq!(taken.iter().map(|e| e.name()).collect::<Vec<_>>(), ["Volume", "Passthrough"]);
        assert!(effects.take().is_empty());
        assert_eq!(format!("{effects:?}"), "PluginEffects(0)");
        assert_eq!(format!("{:?}", PluginEffects::default()), "PluginEffects(0)");
    }

    #[test]
    fn playback_starts_in_order() {
        assert_eq!(PlaybackMode::default(), PlaybackMode::Normal);
    }
}
