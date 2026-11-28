//! A track's audio in a format the output device takes, when the device
//! can't play the track's own: resampled to the device's rate, and its
//! channels mapped onto the device's. A USB or Bluetooth headset that only
//! runs at 48 kHz, or a monitor's HDMI audio, can't open a stream at 44.1
//! kHz -- without this, such a track couldn't be played on it at all.
//!
//! Only used when it has to be: a format the device takes goes straight
//! through, untouched.

use rubato::audioadapter_buffers::direct::InterleavedSlice;
use rubato::{Fft, FixedSync, Resampler};

/// Frames handed to the resampler at a time: about 20 ms.
const CHUNK_FRAMES: usize = 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Format {
    pub rate: u32,
    pub channels: u16,
}

pub struct Converter {
    input: Format,
    output: Format,
    /// `None` when the rates match (only the channels differ).
    resampler: Option<Fft<f32>>,
    /// Input frames, already in the output's channels, not resampled yet.
    pending: Vec<f32>,
    /// The resampler's output, reused.
    resampled: Vec<f32>,
    /// Leading output frames still to drop: the resampler's delay, so the
    /// output starts with the input's first frame rather than silence --
    /// and the position shown stays with what's heard.
    skip: usize,
    /// Input frames the resampler has taken and output frames handed out
    /// since the start or a reset: the difference is what it holds -- its
    /// delay, and the input it keeps until it has enough for its next
    /// block.
    consumed: u64,
    emitted: u64,
}

impl Converter {
    pub fn new(input: Format, output: Format) -> Result<Self, String> {
        if input.rate == 0 || input.channels == 0 || output.rate == 0 || output.channels == 0 {
            return Err(format!("can't convert {input:?} to {output:?}"));
        }
        let resampler = (input.rate != output.rate)
            .then(|| {
                Fft::<f32>::new(
                    input.rate as usize,
                    output.rate as usize,
                    CHUNK_FRAMES,
                    usize::from(output.channels),
                    FixedSync::Input,
                )
                .map_err(|e| format!("can't resample {} Hz to {} Hz: {e}", input.rate, output.rate))
            })
            .transpose()?;
        let resampled = vec![0.0; resampler.as_ref().map_or(0, |r| r.output_frames_max()) * usize::from(output.channels)];
        let skip = resampler.as_ref().map_or(0, |r| r.output_delay());
        Ok(Self { input, output, resampler, pending: Vec::new(), resampled, skip, consumed: 0, emitted: 0 })
    }

    /// Converts `samples` (interleaved, in the input's format), handing
    /// what's ready to `emit` (interleaved, in the output's). Some may be
    /// held back until there's a whole chunk to resample.
    pub fn convert(&mut self, samples: &[f32], emit: &mut dyn FnMut(&[f32])) {
        self.map_channels(samples);
        let channels = usize::from(self.output.channels);
        let Some(resampler) = self.resampler.as_mut() else {
            emit(&self.pending);
            self.pending.clear();
            return;
        };
        let mut used = 0;
        while (self.pending.len() - used) / channels >= resampler.input_frames_next() {
            let frames_in = resampler.input_frames_next();
            let frames_out = self.resampled.len() / channels;
            let input = &self.pending[used..used + frames_in * channels];
            let (Ok(input), Ok(mut output)) = (
                InterleavedSlice::new(input, channels, frames_in),
                InterleavedSlice::new_mut(&mut self.resampled, channels, frames_out),
            ) else {
                break;
            };
            let (consumed, produced) = match resampler.process_into_buffer(&input, &mut output, None) {
                Ok(counts) => counts,
                Err(e) => {
                    // The sizes are the resampler's own: never expected. The
                    // chunk is dropped rather than playback stalling.
                    tracing::warn!("resampling failed: {e}");
                    (frames_in, 0)
                }
            };
            used += consumed * channels;
            self.consumed += consumed as u64;
            let dropped = produced.min(self.skip);
            self.skip -= dropped;
            self.emitted += (produced - dropped) as u64;
            if produced > dropped {
                emit(&self.resampled[dropped * channels..produced * channels]);
            }
        }
        self.pending.drain(..used);
    }

    /// Appends `samples` to `pending`, in the output's channels.
    fn map_channels(&mut self, samples: &[f32]) {
        let (from, to) = (usize::from(self.input.channels), usize::from(self.output.channels));
        if from == to {
            self.pending.extend_from_slice(samples);
            return;
        }
        self.pending.reserve(samples.len() / from * to);
        for frame in samples.chunks_exact(from) {
            for channel in 0..to {
                let sample = if from == 1 {
                    // Mono: on every speaker.
                    frame[0]
                } else if from < to {
                    // More speakers than channels: the rest stay silent.
                    frame.get(channel).copied().unwrap_or(0.0)
                } else {
                    // Fewer: each speaker the average of the channels
                    // folded onto it (all of them, for one speaker).
                    let folded = frame.iter().skip(channel).step_by(to);
                    let count = folded.clone().count().max(1);
                    folded.sum::<f32>() / count as f32
                };
                self.pending.push(sample);
            }
        }
    }

    /// Drops what's held, as for a seek: the next input starts afresh.
    pub fn reset(&mut self) {
        self.pending.clear();
        if let Some(resampler) = self.resampler.as_mut() {
            resampler.reset();
            self.skip = resampler.output_delay();
            self.consumed = 0;
            self.emitted = 0;
        }
    }

    /// Input samples taken in but not handed out yet: those waiting for a
    /// whole chunk, and those inside the resampler.
    pub fn held_input_samples(&self) -> usize {
        let pending = (self.pending.len() / usize::from(self.output.channels)) as u64;
        let out_as_input = self.emitted * u64::from(self.input.rate) / u64::from(self.output.rate);
        let inside = self.consumed.saturating_sub(out_as_input);
        (pending + inside) as usize * usize::from(self.input.channels)
    }

    /// `output_samples` in the output's format, as samples of the input's:
    /// the same stretch of time.
    pub fn as_input_samples(&self, output_samples: usize) -> usize {
        let frames = output_samples / usize::from(self.output.channels);
        let frames = (frames as u64 * u64::from(self.input.rate) / u64::from(self.output.rate)) as usize;
        frames * usize::from(self.input.channels)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn format(rate: u32, channels: u16) -> Format {
        Format { rate, channels }
    }

    /// `seconds` of a `hz` sine, the same on each of `channels`.
    fn sine(rate: u32, channels: u16, hz: f32, seconds: f32) -> Vec<f32> {
        let frames = (rate as f32 * seconds) as usize;
        (0..frames)
            .flat_map(|i| {
                let v = (2.0 * std::f32::consts::PI * hz * i as f32 / rate as f32).sin() * 0.5;
                std::iter::repeat_n(v, usize::from(channels))
            })
            .collect()
    }

    /// All the output for `input`, fed in pieces of `piece` samples.
    fn run(converter: &mut Converter, input: &[f32], piece: usize) -> Vec<f32> {
        let mut out = Vec::new();
        for chunk in input.chunks(piece) {
            converter.convert(chunk, &mut |samples| out.extend_from_slice(samples));
        }
        out
    }

    /// The sine's frequency, from how often channel 0 crosses zero upwards.
    fn frequency(samples: &[f32], channels: usize, rate: u32) -> f32 {
        let left: Vec<f32> = samples.iter().step_by(channels).copied().collect();
        let crossings = left.windows(2).filter(|w| w[0] < 0.0 && w[1] >= 0.0).count();
        crossings as f32 * rate as f32 / left.len() as f32
    }

    #[test]
    fn resamples_44_1_khz_to_48_khz_keeping_pitch_and_length() {
        let mut converter = Converter::new(format(44_100, 2), format(48_000, 2)).unwrap();
        let input = sine(44_100, 2, 1000.0, 2.0);
        // Pieces of the engine's own chunk size, not the resampler's.
        let out = run(&mut converter, &input, 4096);
        let held = converter.held_input_samples();
        let heard = converter.as_input_samples(out.len());
        // Every input sample is out or still held (to within a chunk's
        // rounding), and the pitch is the same.
        // (The resampler's own delay counts as held.)
        assert!((heard + held).abs_diff(input.len()) <= 8, "{heard} + {held} vs {}", input.len());
        assert_eq!(out.len() % 2, 0);
        let hz = frequency(&out[48_000..], 2, 48_000);
        assert!((hz - 1000.0).abs() < 5.0, "{hz} Hz");
        // No leading silence: the resampler's delay is trimmed.
        let first_loud = out.iter().position(|s| s.abs() > 0.05).unwrap();
        assert!(first_loud < 40, "silent for {first_loud} samples");
    }

    #[test]
    fn a_matching_rate_only_maps_channels() {
        let mut mono_to_stereo = Converter::new(format(48_000, 1), format(48_000, 2)).unwrap();
        assert_eq!(run(&mut mono_to_stereo, &[0.1, 0.2], 2), vec![0.1, 0.1, 0.2, 0.2]);
        assert_eq!(mono_to_stereo.held_input_samples(), 0);

        let mut stereo_to_mono = Converter::new(format(48_000, 2), format(48_000, 1)).unwrap();
        assert_eq!(run(&mut stereo_to_mono, &[0.2, 0.4, -1.0, 1.0], 4), vec![0.3, 0.0]);

        // Four channels on two speakers: 0 and 2 on the left, 1 and 3 on the right.
        let mut quad_to_stereo = Converter::new(format(48_000, 4), format(48_000, 2)).unwrap();
        assert_eq!(run(&mut quad_to_stereo, &[0.2, 0.4, 0.6, 0.8], 4), vec![0.4, 0.6]);

        let mut stereo_to_quad = Converter::new(format(48_000, 2), format(48_000, 4)).unwrap();
        assert_eq!(run(&mut stereo_to_quad, &[0.2, 0.4], 2), vec![0.2, 0.4, 0.0, 0.0]);
        assert_eq!(stereo_to_quad.as_input_samples(8), 4);
    }

    #[test]
    fn a_reset_starts_afresh() {
        let mut converter = Converter::new(format(44_100, 1), format(48_000, 2)).unwrap();
        let input = sine(44_100, 1, 440.0, 0.5);
        let first = run(&mut converter, &input, 1000);
        assert!(converter.held_input_samples() > 0);
        converter.reset();
        assert_eq!(converter.held_input_samples(), 0);
        let again = run(&mut converter, &input, 1000);
        assert_eq!(first.len(), again.len());
        assert!(first.iter().zip(&again).all(|(a, b)| (a - b).abs() < 1e-5));
    }

    #[test]
    fn nonsense_formats_are_refused() {
        assert!(Converter::new(format(0, 2), format(48_000, 2)).is_err());
        assert!(Converter::new(format(44_100, 0), format(48_000, 2)).is_err());
    }
}
