//! The built-in decoder, with Symphonia: FLAC, MP3, WAV, Ogg Vorbis, AAC
//! and ALAC.

use plugin_api::{AudioInfo, DecodeError, Decoder};
use std::fs::File;
use std::path::Path;
use std::time::Duration;
use symphonia::core::codecs::audio::{AudioDecoder, AudioDecoderOptions};
use symphonia::core::codecs::CodecParameters;
use symphonia::core::errors::{Error as SymError, SeekErrorKind};
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, FormatReader, SeekMode, SeekTo, TrackType};
use symphonia::core::io::{MediaSourceStream, MediaSourceStreamOptions};
use symphonia::core::meta::MetadataOptions;
use symphonia::core::units::{Time, TimeBase};

/// How far before a seek target decoding resumes (see `seek`).
const SEEK_PREROLL: Duration = Duration::from_millis(100);

/// The built-in [`Decoder`] implementation, backed by `symphonia`. Treated by
/// `engine::pipeline` exactly like a decoder loaded from a plugin -- it's
/// just the one that's always available.
pub struct SymphoniaDecoder {
    format: Option<Box<dyn FormatReader>>,
    decoder: Option<Box<dyn AudioDecoder>>,
    track_id: u32,
    info: AudioInfo,
    /// Leftover interleaved samples from the last decoded packet that didn't
    /// fit in the caller's `out` buffer yet.
    pending: Vec<f32>,
    pending_pos: usize,
    time_base: Option<TimeBase>,
    /// Frames still to discard after a seek: symphonia's accurate seek can
    /// land before the requested time (MP3 backs up for decoder pre-roll)
    /// and leaves dropping the difference to the caller.
    skip_frames: u64,
}

impl Default for SymphoniaDecoder {
    fn default() -> Self {
        Self {
            format: None,
            decoder: None,
            track_id: 0,
            info: AudioInfo {
                sample_rate: 0,
                channels: 0,
                bits_per_sample: 32,
                duration_ms: u64::MAX,
            },
            pending: Vec::new(),
            pending_pos: 0,
            time_base: None,
            skip_frames: 0,
        }
    }
}

impl SymphoniaDecoder {
    /// A decoder with nothing open yet (see [`Decoder::open`]).
    pub fn new() -> Self {
        Self::default()
    }

    /// Decodes the next packet of the track into `pending`: `false` at the
    /// end -- and with nothing open, which has nothing to play either.
    fn decode_next_packet(&mut self) -> Result<bool, DecodeError> {
        let (Some(format), Some(decoder)) = (self.format.as_mut(), self.decoder.as_mut()) else {
            return Ok(false);
        };

        loop {
            let packet = match format.next_packet() {
                Ok(Some(packet)) => packet,
                Ok(None) => return Ok(false),
                Err(SymError::ResetRequired) => return Ok(false),
                Err(e) => return Err(DecodeError::CorruptStream(e.to_string())),
            };

            if packet.track_id != self.track_id {
                continue;
            }

            match decoder.decode(&packet) {
                Ok(decoded) => {
                    let channels = decoded.spec().channels().count();
                    let frames = decoded.frames();
                    self.pending.resize(frames * channels, 0.0);
                    decoded.copy_to_slice_interleaved::<f32, _>(self.pending.as_mut_slice());
                    self.pending_pos = 0;
                    return Ok(true);
                }
                Err(SymError::DecodeError(_)) => continue,
                Err(e) => return Err(DecodeError::CorruptStream(e.to_string())),
            }
        }
    }
}

impl Decoder for SymphoniaDecoder {
    fn open(&mut self, path: &Path) -> Result<AudioInfo, DecodeError> {
        let file = File::open(path).map_err(|e| DecodeError::IoError(e.to_string()))?;
        let mss = MediaSourceStream::new(Box::new(file), MediaSourceStreamOptions::default());

        let mut hint = Hint::new();
        if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
            hint.with_extension(ext);
        }

        let format = symphonia::default::get_probe()
            .probe(
                &hint,
                mss,
                FormatOptions::default(),
                MetadataOptions::default(),
            )
            .map_err(|_| DecodeError::UnsupportedFormat)?;

        let track = format
            .default_track(TrackType::Audio)
            .ok_or(DecodeError::UnsupportedFormat)?
            .clone();
        let track_id = track.id;

        let Some(CodecParameters::Audio(audio_params)) = track.codec_params.clone() else {
            return Err(DecodeError::UnsupportedFormat);
        };

        let decoder = symphonia::default::get_codecs()
            .make_audio_decoder(&audio_params, &AudioDecoderOptions::default())
            .map_err(|_| DecodeError::UnsupportedFormat)?;

        // A damaged header can say 0 Hz or no channels: everything after
        // divides by these, so 0 is never passed on.
        let sample_rate = audio_params.sample_rate.filter(|&rate| rate > 0).unwrap_or(44_100);
        let channels = audio_params
            .channels
            .as_ref()
            .map(|c| (c.count() as u16).max(1))
            .unwrap_or(2);
        let bits_per_sample = audio_params.bits_per_sample.unwrap_or(16) as u16;
        // (In 128 bits: a frame count that big is damage too, not an
        // overflow.)
        let duration_ms = track
            .num_frames
            .map(|frames| u64::try_from(u128::from(frames) * 1000 / u128::from(sample_rate)).unwrap_or(u64::MAX))
            .unwrap_or(u64::MAX);

        self.info = AudioInfo {
            sample_rate,
            channels,
            bits_per_sample,
            duration_ms,
        };
        self.track_id = track_id;
        self.time_base = track.time_base;
        self.skip_frames = 0;
        self.format = Some(format);
        self.decoder = Some(decoder);
        self.pending.clear();
        self.pending_pos = 0;

        Ok(self.info)
    }

    fn next_frame(&mut self, out: &mut [f32]) -> Result<usize, DecodeError> {
        loop {
            if self.pending_pos >= self.pending.len() && !self.decode_next_packet()? {
                return Ok(0);
            }
            if self.skip_frames == 0 {
                break;
            }
            let channels = self.info.channels.max(1) as usize;
            let available_frames = (self.pending.len() - self.pending_pos) / channels;
            let skip = (self.skip_frames as usize).min(available_frames);
            self.pending_pos += skip * channels;
            self.skip_frames -= skip as u64;
        }

        let available = self.pending.len() - self.pending_pos;
        let to_copy = available.min(out.len());
        out[..to_copy].copy_from_slice(&self.pending[self.pending_pos..self.pending_pos + to_copy]);
        self.pending_pos += to_copy;
        Ok(to_copy)
    }

    fn seek(&mut self, pos: Duration) -> Result<(), DecodeError> {
        let format = self.format.as_mut().ok_or(DecodeError::SeekUnsupported)?;
        // Land a little early and decode through it: the first packet after
        // a seek can come out wrong (e.g. MP3's bit reservoir is empty), so
        // it's decoded only to warm the decoder up, then discarded.
        let landing = pos.saturating_sub(SEEK_PREROLL);
        // A time too far for symphonia to hold is past any song's end.
        let time = Time::try_from_secs_f64(landing.as_secs_f64()).ok_or(DecodeError::EndOfStream)?;
        let seeked = format
            .seek(
                SeekMode::Accurate,
                SeekTo::Time {
                    time,
                    track_id: Some(self.track_id),
                },
            )
            .map_err(|e| match e {
                // Past the stream's end: there's nothing more to play.
                SymError::SeekError(SeekErrorKind::OutOfRange) => DecodeError::EndOfStream,
                e => DecodeError::CorruptStream(e.to_string()),
            })?;
        let behind = (seeked.required_ts.get() - seeked.actual_ts.get()).max(0) as i128;
        self.skip_frames = match self.time_base {
            // Convert timebase units to frames at the output sample rate.
            Some(tb) => {
                (behind * tb.numer.get() as i128 * self.info.sample_rate as i128
                    / tb.denom.get() as i128) as u64
            }
            None => behind as u64,
        } + ((pos - landing).as_secs_f64() * self.info.sample_rate as f64).round() as u64;
        if let Some(decoder) = self.decoder.as_mut() {
            decoder.reset();
        }
        self.pending.clear();
        self.pending_pos = 0;
        Ok(())
    }

    fn info(&self) -> AudioInfo {
        self.info
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decode_from(decoder: &mut SymphoniaDecoder, frames: usize, channels: usize) -> Vec<f32> {
        let mut out = vec![0f32; frames * channels];
        let mut got = 0;
        while got < out.len() {
            let n = decoder.next_frame(&mut out[got..]).unwrap();
            assert!(n > 0, "stream ended early");
            got += n;
        }
        out
    }

    /// Seeking lands on exactly the requested sample with correct audio --
    /// for formats like MP3 where symphonia's seek lands early and the
    /// first packet afterwards decodes wrong. Needs a real track:
    /// `OPENBAR_TEST_TRACK=song.mp3 cargo test -p engine seek -- --ignored`.
    #[test]
    #[ignore]
    fn seeks_are_sample_exact() {
        let Some(path) = std::env::var_os("OPENBAR_TEST_TRACK") else {
            return;
        };
        assert_seeks_are_sample_exact(std::path::Path::new(&path));
    }

    /// The same, on a WAV made here: every run, without a real track.
    #[test]
    fn seeks_in_a_wav_are_sample_exact() {
        // 2 min 6 s of a tone whose pitch drifts, so no two moments match.
        let rate = 8_000;
        let bytes = crate::test_files::wav(rate, 2, rate * 126, |i, channel| {
            let t = i as f32 / rate as f32;
            (t * (300.0 + t) * std::f32::consts::TAU).sin() * if channel == 0 { 0.8 } else { 0.4 }
        });
        let path = crate::test_files::temp_file("decoder-seeks.wav", &bytes);
        assert_seeks_are_sample_exact(&path);
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    fn assert_seeks_are_sample_exact(path: &Path) {
        let mut straight = SymphoniaDecoder::new();
        let info = straight.open(path).unwrap();
        let channels = info.channels as usize;
        let rate = info.sample_rate as f64;
        let reference = decode_from(&mut straight, (rate * 125.0) as usize, channels);

        for secs in [30.0, 66.75, 120.0] {
            let mut seeked = SymphoniaDecoder::new();
            seeked.open(path).unwrap();
            seeked.seek(Duration::from_secs_f64(secs)).unwrap();
            let got = decode_from(&mut seeked, 4096, channels);
            let start = (secs * rate) as usize * channels;
            let max_err = got
                .iter()
                .zip(&reference[start..start + got.len()])
                .map(|(a, b)| (a - b).abs())
                .fold(0f32, f32::max);
            assert!(max_err < 1e-6, "seek to {secs}s is off by up to {max_err}");
        }
    }
}
