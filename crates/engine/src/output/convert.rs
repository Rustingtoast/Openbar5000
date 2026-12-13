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

/// A format range an output device takes: a channel count, at any rate in
/// `rates`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Supported {
    pub channels: u16,
    pub rates: std::ops::RangeInclusive<u32>,
}

/// The format to play `track` in on a device that won't take it as it is,
/// from those it does (`supported`; the one it runs in now, `current`, when
/// it doesn't say). Each format the device takes is weighed, at the rate
/// nearest the track's it allows, by -- in this order:
/// 1. not lowering the rate (that loses the track's highest frequencies);
/// 2. not dropping channels (that folds them together);
/// 3. the rate nearest the track's (the lowest above it, else the highest
///    below);
/// 4. the track's own channel count, else stereo.
///
/// So only what has to change does: a mono track on a stereo device keeps
/// its rate, and a 192 kHz one on a device that goes up to 96 kHz plays at
/// 96, not at whatever the device happens to run at.
pub fn best_output_format(track: Format, supported: &[Supported], current: Format) -> Format {
    let weigh = |s: &Supported| {
        let rate = if s.rates.contains(&track.rate) {
            track.rate
        } else if *s.rates.start() > track.rate {
            *s.rates.start()
        } else {
            *s.rates.end()
        };
        let channel_rank = if s.channels == track.channels {
            0
        } else if s.channels == 2 {
            1
        } else {
            2
        };
        let key = (rate < track.rate, s.channels < track.channels, rate.abs_diff(track.rate), channel_rank);
        (key, Format { rate, channels: s.channels })
    };
    supported.iter().map(weigh).min_by_key(|(key, _)| *key).map_or(current, |(_, format)| format)
}

/// How much of each input channel goes to each output channel: `to` rows
/// of `from` weights. `None` when they're the same (copied as they are).
///
/// Channels are taken to be in the standard order for their count (WAVE,
/// FLAC, and Symphonia's own: FL FR FC LFE BL BR SL SR); the decoder only
/// says how many there are.
fn channel_mix(from: usize, to: usize) -> Option<Vec<f32>> {
    if from == to {
        return None;
    }
    let mut mix = vec![0.0; from * to];
    let mut row = |out: usize, weights: &[f32]| mix[out * from..(out + 1) * from].copy_from_slice(weights);
    if from == 1 {
        // Mono: on the front left and right (the one speaker, if that's all).
        for out in 0..to.min(2) {
            row(out, &[1.0]);
        }
    } else if let (Some([left, right]), true) = (stereo_downmix(from), to <= 2) {
        if to == 2 {
            row(0, &left);
            row(1, &right);
        } else {
            let both: Vec<f32> = left.iter().zip(&right).map(|(l, r)| (l + r) / 2.0).collect();
            row(0, &both);
        }
    } else if from < to {
        // More speakers than channels: each channel on its own, the rest
        // silent.
        for channel in 0..from {
            mix[channel * from + channel] = 1.0;
        }
    } else if to <= 2 {
        // A layout not known: each speaker the average of every `to`-th
        // channel.
        for out in 0..to {
            let folded: Vec<usize> = (out..from).step_by(to).collect();
            for &channel in &folded {
                mix[out * from + channel] = 1.0 / folded.len() as f32;
            }
        }
    } else {
        // Fewer speakers, but several: the first channels in the standard
        // order (the front ones).
        for channel in 0..to {
            mix[channel * from + channel] = 1.0;
        }
    }
    Some(mix)
}

/// The left and right weights folding the standard layout of `channels`
/// channels into stereo, after ITU-R BS.775: the centre and the surrounds
/// at -3 dB on their side (a back centre on both), the LFE left out. Each
/// side's weights are scaled to add up to 1, so a mix loud in every channel
/// can't clip.
fn stereo_downmix(channels: usize) -> Option<[Vec<f32>; 2]> {
    const H: f32 = std::f32::consts::FRAC_1_SQRT_2;
    let (left, right): (&[f32], &[f32]) = match channels {
        2 => (&[1.0, 0.0], &[0.0, 1.0]),
        // FL FR FC
        3 => (&[1.0, 0.0, H], &[0.0, 1.0, H]),
        // FL FR BL BR
        4 => (&[1.0, 0.0, H, 0.0], &[0.0, 1.0, 0.0, H]),
        // FL FR FC BL BR
        5 => (&[1.0, 0.0, H, H, 0.0], &[0.0, 1.0, H, 0.0, H]),
        // FL FR FC LFE BL BR
        6 => (&[1.0, 0.0, H, 0.0, H, 0.0], &[0.0, 1.0, H, 0.0, 0.0, H]),
        // FL FR FC LFE BC SL SR
        7 => (&[1.0, 0.0, H, 0.0, 0.5, H, 0.0], &[0.0, 1.0, H, 0.0, 0.5, 0.0, H]),
        // FL FR FC LFE BL BR SL SR
        8 => (&[1.0, 0.0, H, 0.0, H, 0.0, H, 0.0], &[0.0, 1.0, H, 0.0, 0.0, H, 0.0, H]),
        _ => return None,
    };
    let scaled = |weights: &[f32]| {
        let sum: f32 = weights.iter().sum();
        weights.iter().map(|w| w / sum).collect::<Vec<f32>>()
    };
    Some([scaled(left), scaled(right)])
}

pub struct Converter {
    input: Format,
    output: Format,
    /// See `channel_mix`.
    mix: Option<Vec<f32>>,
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
    /// Input frames taken in and output frames handed out since the start
    /// or a reset: what's been heard (see `queued_input_samples`) is worked
    /// out from both in one go, so it never goes back by a rounding.
    taken: u64,
    emitted: u64,
    /// `finish` was called: the resampler holds the silence it was padded
    /// with, so new input starts afresh.
    finished: bool,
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
        let mix = channel_mix(usize::from(input.channels), usize::from(output.channels));
        Ok(Self {
            input,
            output,
            mix,
            resampler,
            pending: Vec::new(),
            resampled,
            skip,
            taken: 0,
            emitted: 0,
            finished: false,
        })
    }

    /// Converts `samples` (interleaved, in the input's format), handing
    /// what's ready to `emit` (interleaved, in the output's). Some may be
    /// held back until there's a whole chunk to resample (see `finish`).
    pub fn convert(&mut self, samples: &[f32], emit: &mut dyn FnMut(&[f32])) {
        if self.finished {
            self.reset();
        }
        self.map_channels(samples);
        let channels = usize::from(self.output.channels);
        if self.resampler.is_none() {
            self.emitted += (self.pending.len() / channels) as u64;
            emit(&self.pending);
            self.pending.clear();
            return;
        }
        let mut used = 0;
        while let Some(frames_in) = self.resampler.as_ref().map(|r| r.input_frames_next()) {
            if (self.pending.len() - used) / channels < frames_in {
                break;
            }
            let chunk = self.pending[used..used + frames_in * channels].to_vec();
            used += self.resample_chunk(&chunk, frames_in, u64::MAX, emit) * channels;
        }
        self.pending.drain(..used);
    }

    /// Hands out everything held back, as if silence followed -- for when
    /// no more audio comes (the playlist's end). Just the input's own length
    /// comes out: none of the silence after it. New input after this starts
    /// afresh.
    pub fn finish(&mut self, emit: &mut dyn FnMut(&[f32])) {
        if self.resampler.is_some() {
            let channels = usize::from(self.output.channels);
            let due = self.taken * u64::from(self.output.rate) / u64::from(self.input.rate);
            // Each chunk takes in a block of input; the delay is at most a
            // few blocks, so this always ends -- bounded all the same.
            for _ in 0..16 {
                if self.emitted >= due {
                    break;
                }
                let Some(frames_in) = self.resampler.as_ref().map(|r| r.input_frames_next()) else {
                    break;
                };
                let mut chunk = vec![0.0; frames_in * channels];
                let real = self.pending.len().min(chunk.len());
                chunk[..real].copy_from_slice(&self.pending[..real]);
                self.pending.drain(..real);
                self.resample_chunk(&chunk, frames_in, due, emit);
            }
            self.pending.clear();
            self.finished = true;
        }
    }

    /// Resamples one chunk of `frames_in` frames, handing out at most up to
    /// output frame `limit` (counted from the start); the frames taken in.
    fn resample_chunk(&mut self, chunk: &[f32], frames_in: usize, limit: u64, emit: &mut dyn FnMut(&[f32])) -> usize {
        let channels = usize::from(self.output.channels);
        let Some(resampler) = self.resampler.as_mut() else {
            return frames_in;
        };
        let frames_out = self.resampled.len() / channels;
        let (Ok(input), Ok(mut output)) = (
            InterleavedSlice::new(chunk, channels, frames_in),
            InterleavedSlice::new_mut(&mut self.resampled, channels, frames_out),
        ) else {
            return frames_in;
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
        let dropped = produced.min(self.skip);
        self.skip -= dropped;
        let wanted = (limit.saturating_sub(self.emitted)).min((produced - dropped) as u64) as usize;
        self.emitted += wanted as u64;
        if wanted > 0 {
            emit(&self.resampled[dropped * channels..(dropped + wanted) * channels]);
        }
        consumed
    }

    /// Appends `samples` to `pending`, in the output's channels.
    fn map_channels(&mut self, samples: &[f32]) {
        let Some(mix) = &self.mix else {
            self.taken += (samples.len() / usize::from(self.input.channels)) as u64;
            self.pending.extend_from_slice(samples);
            return;
        };
        let (from, to) = (usize::from(self.input.channels), usize::from(self.output.channels));
        self.taken += (samples.len() / from) as u64;
        self.pending.reserve(samples.len() / from * to);
        for frame in samples.chunks_exact(from) {
            for weights in mix.chunks_exact(from) {
                self.pending.push(frame.iter().zip(weights).map(|(sample, weight)| sample * weight).sum());
            }
        }
    }

    /// Drops what's held, as for a seek: the next input starts afresh.
    pub fn reset(&mut self) {
        self.pending.clear();
        if let Some(resampler) = self.resampler.as_mut() {
            resampler.reset();
            self.skip = resampler.output_delay();
        }
        self.taken = 0;
        self.emitted = 0;
        self.finished = false;
    }

    /// Output frames' worth of input frames (rounded down).
    fn as_input_frames(&self, output_frames: u64) -> u64 {
        output_frames * u64::from(self.input.rate) / u64::from(self.output.rate)
    }

    /// Input samples taken in but not handed out yet: those waiting for a
    /// whole chunk, and those inside the resampler.
    pub fn held_input_samples(&self) -> usize {
        let held = self.taken.saturating_sub(self.as_input_frames(self.emitted));
        held as usize * usize::from(self.input.channels)
    }

    /// Input samples taken in but not heard yet, with `queued_output`
    /// samples handed out but still to play: what's been heard is worked
    /// out at once, from what was handed out less what's still to play --
    /// so it only grows, and with it the position shown.
    pub fn queued_input_samples(&self, queued_output: usize) -> usize {
        let played = self.emitted.saturating_sub((queued_output / usize::from(self.output.channels)) as u64);
        let queued = self.taken.saturating_sub(self.as_input_frames(played));
        queued as usize * usize::from(self.input.channels)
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

        // Quad (FL FR BL BR) on two speakers: each back channel at -3 dB on
        // its side, scaled so the side's weights add up to 1.
        let mut quad_to_stereo = Converter::new(format(48_000, 4), format(48_000, 2)).unwrap();
        let out = run(&mut quad_to_stereo, &[0.2, 0.4, 0.6, 0.8], 4);
        let h = std::f32::consts::FRAC_1_SQRT_2;
        assert!((out[0] - (0.2 + h * 0.6) / (1.0 + h)).abs() < 1e-6, "{out:?}");
        assert!((out[1] - (0.4 + h * 0.8) / (1.0 + h)).abs() < 1e-6, "{out:?}");

        let mut stereo_to_quad = Converter::new(format(48_000, 2), format(48_000, 4)).unwrap();
        assert_eq!(run(&mut stereo_to_quad, &[0.2, 0.4], 2), vec![0.2, 0.4, 0.0, 0.0]);
        assert_eq!(stereo_to_quad.as_input_samples(8), 4);
    }

    /// 5.1 (FL FR FC LFE BL BR) on stereo speakers: the centre -- usually
    /// the vocals -- in the middle, the fronts and backs on their own side,
    /// the LFE left out, and nothing louder than it came in.
    #[test]
    fn surround_folds_down_as_the_standard_says() {
        let mut converter = Converter::new(format(48_000, 6), format(48_000, 2)).unwrap();
        let only = |channel: usize| {
            let mut frame = [0.0; 6];
            frame[channel] = 1.0;
            frame
        };
        let centre = run(&mut converter, &only(2), 6);
        assert!(centre[0] > 0.2 && (centre[0] - centre[1]).abs() < 1e-6, "{centre:?}");
        assert_eq!(run(&mut converter, &only(3), 6), vec![0.0, 0.0]);
        let front_left = run(&mut converter, &only(0), 6);
        assert!(front_left[0] > 0.0 && front_left[1] == 0.0, "{front_left:?}");
        let back_right = run(&mut converter, &only(5), 6);
        assert!(back_right[0] == 0.0 && back_right[1] > 0.0, "{back_right:?}");
        let everything = run(&mut converter, &[1.0; 6], 6);
        assert!(everything.iter().all(|&s| s <= 1.0 + 1e-6), "{everything:?}");
    }

    /// At the end of the playlist, what the converter holds back comes out:
    /// all of the input, to its last frame, and nothing more.
    #[test]
    fn finishing_plays_the_held_back_end() {
        let mut converter = Converter::new(format(44_100, 2), format(48_000, 2)).unwrap();
        let input = sine(44_100, 2, 440.0, 0.5);
        let mut out = run(&mut converter, &input, 4096);
        assert!(converter.held_input_samples() > 0);
        converter.finish(&mut |samples| out.extend_from_slice(samples));
        // (To within a frame's rounding.)
        assert!(converter.held_input_samples() <= 2, "{}", converter.held_input_samples());
        let expected = input.len() / 2 * 48_000 / 44_100 * 2;
        assert!(out.len().abs_diff(expected) <= 4, "{} vs {expected}", out.len());
        // The very end is the tone's, not silence.
        assert!(out[out.len() - 400..].iter().any(|s| s.abs() > 0.1));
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

    fn stereo(rates: &[u32]) -> Vec<Supported> {
        rates.iter().map(|&r| Supported { channels: 2, rates: r..=r }).collect()
    }

    #[test]
    fn the_best_format_changes_only_what_it_must() {
        // A headset that only runs at 48 kHz, in stereo.
        let headset = stereo(&[48_000]);
        assert_eq!(best_output_format(format(44_100, 2), &headset, format(48_000, 2)), format(48_000, 2));
        // MacBook speakers: stereo at 44.1-96 kHz, running at 48 kHz now.
        let speakers = stereo(&[44_100, 48_000, 88_200, 96_000]);
        let now = format(48_000, 2);
        // Mono: only the channels change -- not resampled to the rate it
        // happens to run at.
        assert_eq!(best_output_format(format(44_100, 1), &speakers, now), format(44_100, 2));
        // Above what it takes: as high as it goes.
        assert_eq!(best_output_format(format(192_000, 2), &speakers, now), format(96_000, 2));
        // Between: the lowest above, losing nothing.
        assert_eq!(best_output_format(format(64_000, 2), &speakers, now), format(88_200, 2));
        // Below everything: the lowest above.
        assert_eq!(best_output_format(format(22_050, 2), &speakers, now), format(44_100, 2));
        // A device that takes a range of rates.
        let ranged = vec![Supported { channels: 2, rates: 8_000..=192_000 }];
        assert_eq!(best_output_format(format(176_400, 1), &ranged, now), format(176_400, 2));
        // Surround on a stereo device: stereo, at the track's rate.
        assert_eq!(best_output_format(format(48_000, 6), &speakers, now), format(48_000, 2));
        // Channels it does take are kept.
        let surround = vec![Supported { channels: 6, rates: 48_000..=48_000 }, Supported { channels: 2, rates: 44_100..=48_000 }];
        assert_eq!(best_output_format(format(44_100, 6), &surround, now), format(48_000, 6));
        // Losing the rate is worse than gaining a channel: mono at 44.1 kHz
        // plays as stereo at 44.1, not as mono at 16.
        let low_mono = vec![Supported { channels: 1, rates: 16_000..=16_000 }, Supported { channels: 2, rates: 44_100..=48_000 }];
        assert_eq!(best_output_format(format(44_100, 1), &low_mono, now), format(44_100, 2));
        // Nothing said about the device: as it runs now, stereo kept if it can't tell.
        assert_eq!(best_output_format(format(44_100, 2), &[], format(48_000, 2)), format(48_000, 2));
    }

    #[test]
    fn nonsense_formats_are_refused() {
        assert!(Converter::new(format(0, 2), format(48_000, 2)).is_err());
        assert!(Converter::new(format(44_100, 0), format(48_000, 2)).is_err());
    }

    /// Every known layout folds into stereo without getting louder: each
    /// side's weights add up to 1, and the left is the right mirrored.
    #[test]
    fn every_known_layout_folds_to_stereo_at_the_same_loudness() {
        for channels in 2..=8 {
            let [left, right] = stereo_downmix(channels).unwrap();
            assert_eq!((left.len(), right.len()), (channels, channels));
            for side in [&left, &right] {
                assert!((side.iter().sum::<f32>() - 1.0).abs() < 1e-6, "{channels}: {side:?}");
                assert!(side.iter().all(|&w| (0.0..=1.0).contains(&w)));
            }
            assert_eq!((left[0], right[1]), (left.iter().cloned().fold(0.0, f32::max), right.iter().cloned().fold(0.0, f32::max)));
        }
        assert!(stereo_downmix(1).is_none() && stereo_downmix(9).is_none());
    }

    #[test]
    fn layouts_it_doesnt_know_are_still_mapped_sensibly() {
        // 10 channels on two speakers: each the average of every other one.
        let mix = channel_mix(10, 2).unwrap();
        assert!(mix[..10].iter().step_by(2).all(|&w| (w - 0.2).abs() < 1e-6));
        assert!(mix[..10].iter().skip(1).step_by(2).all(|&w| w == 0.0));
        // ...and on one: all of them.
        let mono = channel_mix(10, 1).unwrap();
        assert!(mono.iter().all(|&w| (w - 0.1).abs() < 1e-6));
        // 8 channels on 4 speakers: the first four, as they are.
        let mut converter = Converter::new(format(48_000, 8), format(48_000, 4)).unwrap();
        let frame: Vec<f32> = (1..=8).map(|c| c as f32 / 10.0).collect();
        assert_eq!(run(&mut converter, &frame, 8), vec![0.1, 0.2, 0.3, 0.4]);
        // Mono on a 6-speaker device: front left and right.
        let mut converter = Converter::new(format(48_000, 1), format(48_000, 6)).unwrap();
        assert_eq!(run(&mut converter, &[0.5], 1), vec![0.5, 0.5, 0.0, 0.0, 0.0, 0.0]);
    }

    #[test]
    fn a_device_without_stereo_gets_the_nearest_layout_at_the_tracks_rate() {
        let only_surround = [Supported { channels: 6, rates: 44_100..=96_000 }];
        assert_eq!(best_output_format(format(44_100, 2), &only_surround, format(48_000, 6)), format(44_100, 6));
        // Stereo offered too: stereo, before a layout of more channels.
        let both = [Supported { channels: 6, rates: 44_100..=96_000 }, Supported { channels: 2, rates: 44_100..=96_000 }];
        assert_eq!(best_output_format(format(44_100, 1), &both, format(48_000, 6)), format(44_100, 2));
        // Nothing offered: as it runs now.
        assert_eq!(best_output_format(format(44_100, 2), &[], format(48_000, 2)), format(48_000, 2));
    }

    /// After the end was played out, new input starts afresh: from its own
    /// first frame, not after the silence the end was padded with.
    #[test]
    fn input_after_the_end_starts_afresh() {
        let mut converter = Converter::new(format(44_100, 2), format(48_000, 2)).unwrap();
        let input = sine(44_100, 2, 440.0, 0.3);
        let mut first = run(&mut converter, &input, 4096);
        converter.finish(&mut |samples| first.extend_from_slice(samples));
        let again = run(&mut converter, &input, 4096);
        let mut fresh = Converter::new(format(44_100, 2), format(48_000, 2)).unwrap();
        assert_eq!(again, run(&mut fresh, &input, 4096));
        // Finishing with nothing to resample does nothing.
        let mut same_rate = Converter::new(format(48_000, 2), format(48_000, 2)).unwrap();
        let mut out = Vec::new();
        same_rate.finish(&mut |samples| out.extend_from_slice(samples));
        assert!(out.is_empty());
    }
}
