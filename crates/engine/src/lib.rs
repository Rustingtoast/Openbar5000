//! Openbar5000's audio engine: everything that plays, with no UI.
//!
//! [`PlaybackEngine`] runs on threads of its own: the app sends it
//! [`EngineCommand`]s (load a playlist, play, seek, ...) and reads back
//! [`EngineEvent`]s (the song changed, a spectrum frame, an error), and a
//! [`PlaybackClock`] says where in the song what's heard is, at any moment,
//! without a round trip. Under it: decoding ([`decoders`], with Symphonia),
//! effects ([`dsp`], the equalizer and the plugins'), and output
//! ([`output`], with cpal), around the [`plugin_api`] traits, so a native
//! plugin's decoder, effect or output takes a built-in's place unchanged.
//!
//! Besides playback: reading and writing tags, covers and lyrics
//! ([`load_metadata`], [`edit_tags`], [`read_lyrics`]), scanning folders
//! for music ([`scan_audio_files`]) and the waveform ([`compute_peaks`]).

#![warn(missing_docs)]

pub mod decoders;
pub mod dsp;
pub mod output;

mod background;
mod clock;
mod commands;
mod convert;
mod crossfade;
mod cue;
mod cue_edit;
mod events;
mod folder_art;
mod formats;
mod library;
mod loudness;
mod metadata;
mod pipeline;
mod playback_engine;
mod playlist;
mod playlist_file;
mod shuffle;
mod spectrum;
mod tag_editor;
#[cfg(test)]
mod test_files;
mod waveform;

pub use background::lower_thread_priority;
pub use clock::PlaybackClock;
pub use crossfade::{CrossfadeSettings, MAX_CROSSFADE_SECONDS};
pub use cue::{
    cue_track, cue_track_path, expand_cue_sheets, find_cue_track, is_cue_sheet, read_cue_sheet, track_exists, track_file, CueSheet,
    CueTrack, TrackDecoder, CUE_ARTWORK_NOTE, CUE_TAGS_NOTE,
};
pub use convert::{convert, safe_file_name, OutputFormat};
pub use commands::{EngineCommand, PlaybackMode, PluginEffects, SongAction, TEMP_PLAYLIST_ID};
pub use dsp::{EqualizerSettings, EQ_BANDS_HZ, EQ_BAND_COUNT, EQ_MAX_DB};
pub use output::{default_output_device, output_devices, OutputDeviceInfo};
pub use events::{EngineEvent, PlaybackState, UPCOMING_LIMIT};
pub use formats::{plugin_extensions, register_format, unregister_formats, DecoderMaker};
pub use library::{is_audio_file, openable_extensions, scan_audio_files, AUDIO_EXTENSIONS, OPENABLE_EXTENSIONS};
pub use loudness::{
    gain_factor, measure as measure_loudness, read_replaygain, replaygain_for, FileStamp, KnownLoudness, LoudnessMode, MeasuredLoudness,
    ReplayGainTags, REFERENCE_LUFS,
};
pub use metadata::{
    load_cover_art, load_metadata, read_library_tags, read_lyrics, write_lyrics, LibraryTags,
    COVER_THUMBNAIL_SIZE,
};
pub use playback_engine::PlaybackEngine;
pub use playlist::{CoverThumbnail, Playlist, Track, TrackMetadata};
pub use playlist_file::{
    is_playlist_file, read_playlist_file, write_playlist_file, PlaylistFile, PlaylistFileEntry, PLAYLIST_FILE_EXTENSIONS,
};
pub use spectrum::{SpectrumChannelMode, SpectrumConfig};
pub use tag_editor::{
    edit_tags, write_replaygain, read_details, read_pictures, read_tag_fields, FileDetails, PictureInfo, PictureKind, TagEdit,
    TagField,
};
pub use waveform::{compute_peaks, WaveformChannel};

pub use plugin_api::{AudioInfo, DecodeError, Decoder, Dsp, OutputError, OutputSink};

/// Probes `path` for its technical audio format (sample rate, channels, bit
/// depth, duration) without starting playback. Used by the UI's properties
/// view, which needs this for an arbitrary playlist entry, not just the
/// currently loaded track.
pub fn probe_audio_info(path: &std::path::Path) -> Result<AudioInfo, DecodeError> {
    // (A CUE song: its own length, in its sheet's audio file.)
    cue::TrackDecoder::new().open(path)
}
