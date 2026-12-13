//! Crossfading: as a song ends, the next one starts under it, one fading
//! out as the other fades in.
//!
//! The engine decides when and into what (see `playback_engine`); here is
//! the fade itself. The song ending keeps playing from its own decoder and
//! at its own loudness, converted to the next song's format if that's
//! another (so songs at other sample rates or channel counts overlap too),
//! and mixed under it with equal-power curves: two different songs keep
//! about the same loudness all the way through, with no dip in the middle.

use std::collections::VecDeque;

use crate::loudness::LoudnessStage;
use crate::output::{Converter, Format};
use crate::Decoder;

/// The longest crossfade offered, in seconds.
pub const MAX_CROSSFADE_SECONDS: f32 = 12.0;

/// How songs crossfade.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CrossfadeSettings {
    /// How long each fade is, in seconds; 0 for none (songs follow one
    /// another as they are). Up to [`MAX_CROSSFADE_SECONDS`].
    pub seconds: f32,
    /// Whether songs of the same album crossfade too. Off by default: an
    /// album's songs often run into one another (a live album, a DJ mix,
    /// a concept album), and a fade would break that up.
    pub within_albums: bool,
}

impl Default for CrossfadeSettings {
    fn default() -> Self {
        Self { seconds: 0.0, within_albums: false }
    }
}

impl CrossfadeSettings {
    /// The fade's length, if there is one: 0, negative or not a number is
    /// none, and more than the most offered is the most.
    pub fn fade_seconds(&self) -> Option<f32> {
        (self.seconds > 0.0).then(|| self.seconds.min(MAX_CROSSFADE_SECONDS))
    }
}

/// The volumes of the song fading in and the song fading out `t` of the way
/// (0 to 1) through the fade: a quarter of a sine and a cosine, whose
/// squares add up to one -- the same power all through, for two songs that
/// aren't alike.
pub(crate) fn fade_gains(t: f32) -> (f32, f32) {
    let angle = t.clamp(0.0, 1.0) * std::f32::consts::FRAC_PI_2;
    (angle.sin(), angle.cos())
}

/// A crossfade under way: the song ending, still playing out, and how far
/// through the fade it is.
pub(crate) struct Crossfade {
    decoder: Box<dyn Decoder>,
    loudness: LoudnessStage,
    /// From the ending song's format to the next song's, when they differ.
    converter: Option<Converter>,
    input_channels: u16,
    /// Reused for decoding.
    decoded: Vec<f32>,
    /// The ending song's samples, in the next song's format, still to mix.
    ready: VecDeque<f32>,
    /// The ending song has run out (or failed): silence from here.
    ended: bool,
    /// The fade's length, and how much of it is done, in frames of the next
    /// song.
    frames: u64,
    done: u64,
}

impl Crossfade {
    /// The song played by `decoder` (in format `from`, at the loudness of
    /// `loudness`) fading out over `frames` frames of the song in format
    /// `to` fading in.
    pub(crate) fn new(
        decoder: Box<dyn Decoder>,
        loudness: LoudnessStage,
        from: Format,
        to: Format,
        frames: u64,
        chunk_samples: usize,
    ) -> Result<Self, String> {
        let converter = if from == to { None } else { Some(Converter::new(from, to)?) };
        Ok(Self {
            decoder,
            loudness,
            converter,
            input_channels: from.channels.max(1),
            decoded: vec![0.0; chunk_samples.max(usize::from(from.channels.max(1)))],
            ready: VecDeque::new(),
            ended: false,
            frames: frames.max(1),
            done: 0,
        })
    }

    /// Mixes the ending song into `chunk` of the next one (`channels`
    /// interleaved), each faded to where the fade is. Returns whether the
    /// fade goes on after this chunk.
    pub(crate) fn mix_into(&mut self, chunk: &mut [f32], channels: u16) -> bool {
        let channels = usize::from(channels.max(1));
        self.fill(chunk.len());
        for (i, frame) in chunk.chunks_mut(channels).enumerate() {
            let t = (self.done + i as u64) as f32 / self.frames as f32;
            let (fade_in, fade_out) = fade_gains(t);
            for sample in frame {
                let ending = self.ready.pop_front().unwrap_or(0.0);
                *sample = *sample * fade_in + ending * fade_out;
            }
        }
        self.done += (chunk.len() / channels) as u64;
        self.done < self.frames
    }

    /// Decodes the ending song until `samples` of it are ready to mix, or
    /// it has run out.
    fn fill(&mut self, samples: usize) {
        while self.ready.len() < samples && !self.ended {
            match self.decoder.next_frame(&mut self.decoded) {
                // A song that breaks off while fading out just ends there.
                Ok(0) | Err(_) => self.ended = true,
                Ok(written) => {
                    let part = &mut self.decoded[..written];
                    self.loudness.process(part, self.input_channels);
                    let ready = &mut self.ready;
                    match &mut self.converter {
                        Some(converter) => converter.convert(part, &mut |out| ready.extend(out.iter().copied())),
                        None => ready.extend(part.iter().copied()),
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use plugin_api::{AudioInfo, DecodeError};
    use std::path::Path;
    use std::time::Duration;

    /// A decoder that plays `frames` frames of `value` in every channel.
    struct Constant {
        value: f32,
        channels: u16,
        rate: u32,
        frames_left: usize,
    }

    impl Decoder for Constant {
        fn open(&mut self, _: &Path) -> Result<AudioInfo, DecodeError> {
            Ok(self.info())
        }
        fn next_frame(&mut self, out: &mut [f32]) -> Result<usize, DecodeError> {
            let channels = usize::from(self.channels);
            let frames = (out.len() / channels).min(self.frames_left);
            out[..frames * channels].fill(self.value);
            self.frames_left -= frames;
            Ok(frames * channels)
        }
        fn seek(&mut self, _: Duration) -> Result<(), DecodeError> {
            Ok(())
        }
        fn info(&self) -> AudioInfo {
            AudioInfo { sample_rate: self.rate, channels: self.channels, bits_per_sample: 16, duration_ms: 0 }
        }
    }

    fn constant(value: f32, channels: u16, rate: u32, frames: usize) -> Box<dyn Decoder> {
        Box::new(Constant { value, channels, rate, frames_left: frames })
    }

    fn format(rate: u32, channels: u16) -> Format {
        Format { rate, channels }
    }

    #[test]
    fn the_curves_keep_the_power_and_go_from_one_song_to_the_other() {
        assert_eq!(fade_gains(0.0), (0.0, 1.0));
        let (fade_in, fade_out) = fade_gains(1.0);
        assert!((fade_in - 1.0).abs() < 1e-6 && fade_out.abs() < 1e-6);
        for i in 0..=100 {
            let (fade_in, fade_out) = fade_gains(i as f32 / 100.0);
            assert!((fade_in * fade_in + fade_out * fade_out - 1.0).abs() < 1e-5);
        }
        // Halfway, each at -3 dB.
        let (fade_in, fade_out) = fade_gains(0.5);
        assert!((fade_in - std::f32::consts::FRAC_1_SQRT_2).abs() < 1e-6);
        assert!((fade_out - std::f32::consts::FRAC_1_SQRT_2).abs() < 1e-6);
        // Outside the fade: at its ends.
        assert_eq!(fade_gains(-1.0), fade_gains(0.0));
        assert_eq!(fade_gains(2.0), fade_gains(1.0));
    }

    #[test]
    fn settings_say_how_long_the_fade_is() {
        assert_eq!(CrossfadeSettings::default().fade_seconds(), None);
        let with = |seconds| CrossfadeSettings { seconds, within_albums: false }.fade_seconds();
        assert_eq!(with(5.0), Some(5.0));
        assert_eq!(with(-3.0), None);
        assert_eq!(with(f32::NAN), None);
        assert_eq!(with(60.0), Some(MAX_CROSSFADE_SECONDS));
        assert!(!CrossfadeSettings::default().within_albums);
    }

    /// The ending song (all 1.0) fades out as the next (all 0.5) fades in:
    /// the mix starts as the ending song, ends as the next, and in between
    /// is each at its curve, in every channel alike.
    #[test]
    fn the_ending_song_fades_out_under_the_next() {
        let mut fade =
            Crossfade::new(constant(1.0, 2, 1000, 10_000), LoudnessStage::new(), format(1000, 2), format(1000, 2), 100, 64)
                .unwrap();
        let mut mixed = Vec::new();
        let mut going_on = true;
        while going_on {
            let mut chunk = vec![0.5f32; 2 * 30];
            going_on = fade.mix_into(&mut chunk, 2);
            mixed.extend(chunk);
        }
        // 4 chunks of 30 frames cover 100.
        assert_eq!(mixed.len(), 2 * 120);
        assert!((mixed[0] - 1.0).abs() < 1e-6, "starts as the ending song");
        for (i, frame) in mixed.chunks(2).enumerate() {
            assert_eq!(frame[0], frame[1]);
            let (fade_in, fade_out) = fade_gains(i as f32 / 100.0);
            assert!((frame[0] - (0.5 * fade_in + fade_out)).abs() < 1e-5, "frame {i}: {}", frame[0]);
        }
        assert!((mixed[2 * 110] - 0.5).abs() < 1e-6, "ends as the next");
    }

    /// The ending song runs out partway: silence from there, while the next
    /// goes on fading in.
    #[test]
    fn an_ending_song_that_runs_out_early_leaves_the_next_fading_in() {
        let mut fade =
            Crossfade::new(constant(1.0, 1, 1000, 40), LoudnessStage::new(), format(1000, 1), format(1000, 1), 100, 64)
                .unwrap();
        let mut chunk = vec![0.0f32; 80];
        assert!(fade.mix_into(&mut chunk, 1));
        assert!(chunk[..40].iter().all(|&s| s > 0.0));
        assert!(chunk[40..].iter().all(|&s| s == 0.0));
        let mut chunk = vec![1.0f32; 30];
        assert!(!fade.mix_into(&mut chunk, 1), "the fade is over");
        let (fade_in, _) = fade_gains(80.0 / 100.0);
        assert!((chunk[0] - fade_in).abs() < 1e-6);
    }

    /// The ending song keeps its own loudness: turned down for evening out,
    /// it's mixed in turned down, whatever the next song's level.
    #[test]
    fn the_ending_song_keeps_its_own_loudness() {
        let mut loudness = LoudnessStage::new();
        loudness.set(0.5, false);
        let mut fade = Crossfade::new(constant(1.0, 1, 1000, 1000), loudness, format(1000, 1), format(1000, 1), 1000, 64).unwrap();
        let mut chunk = vec![0.0f32; 10];
        fade.mix_into(&mut chunk, 1);
        assert!((chunk[0] - 0.5).abs() < 1e-6, "{}", chunk[0]);
    }

    /// Another format: the ending song is converted to the next song's,
    /// mono at 22050 Hz into stereo at 44100 Hz, and still heard, in both
    /// channels, at about its level.
    #[test]
    fn a_song_in_another_format_is_converted_to_the_next_ones() {
        let mut fade = Crossfade::new(
            constant(0.8, 1, 22_050, 22_050),
            LoudnessStage::new(),
            format(22_050, 1),
            format(44_100, 2),
            44_100,
            4096,
        )
        .unwrap();
        let mut mixed = Vec::new();
        for _ in 0..10 {
            let mut chunk = vec![0.0f32; 2 * 2048];
            fade.mix_into(&mut chunk, 2);
            mixed.extend(chunk);
        }
        // Past the resampler's first block, the next song is silent, so
        // what's heard is the ending song, faded: both channels alike, and
        // at 0.8 times the fade-out (allowing for the resampler's ripple).
        for (i, frame) in mixed.chunks(2).enumerate().skip(4096).take(8192) {
            assert!((frame[0] - frame[1]).abs() < 1e-6);
            let (_, fade_out) = fade_gains(i as f32 / 44_100.0);
            assert!((frame[0] - 0.8 * fade_out).abs() < 0.02, "frame {i}: {} vs {}", frame[0], 0.8 * fade_out);
        }
    }

    #[test]
    fn a_format_that_cant_be_converted_is_refused() {
        assert!(Crossfade::new(constant(1.0, 1, 1000, 10), LoudnessStage::new(), format(0, 1), format(1000, 1), 10, 64).is_err());
    }
}
