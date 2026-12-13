//! One chunk of a song at a time from the decoder, through the effects, to
//! the output -- and on the way, the samples the spectrum analyzes.

use crate::dsp::{EqualizerDsp, EqualizerSettings, GainDsp};
use crate::spectrum::{SpectrumAnalyzer, SpectrumConfig};
use plugin_api::{AudioInfo, DecodeError, Decoder, Dsp, OutputError, OutputSink};
use std::fmt;

pub(crate) const CHUNK_SAMPLES: usize = 4096;

/// Largest FFT the spectrum settings offer, in frames -- sizes the sample
/// history so any configured window fits.
const MAX_FFT_FRAMES: usize = 16384;

/// The most recent samples written to the sink, oldest first, so the
/// spectrum can analyze exactly what's coming out of the speakers -- the
/// sink still holds up to ~0.5s of audio that was decoded earlier than
/// it's heard.
struct SampleHistory {
    samples: Vec<f32>,
    /// Index the next sample is written to (the oldest once full).
    head: usize,
    filled: usize,
}

impl SampleHistory {
    fn new(capacity: usize) -> Self {
        Self {
            samples: vec![0.0; capacity.max(1)],
            head: 0,
            filled: 0,
        }
    }

    fn clear(&mut self) {
        self.head = 0;
        self.filled = 0;
    }

    fn push(&mut self, chunk: &[f32]) {
        let capacity = self.samples.len();
        // A chunk longer than the history only needs its tail.
        let chunk = &chunk[chunk.len().saturating_sub(capacity)..];
        let first = chunk.len().min(capacity - self.head);
        self.samples[self.head..self.head + first].copy_from_slice(&chunk[..first]);
        self.samples[..chunk.len() - first].copy_from_slice(&chunk[first..]);
        self.head = (self.head + chunk.len()) % capacity;
        self.filled = (self.filled + chunk.len()).min(capacity);
    }

    /// Copies the `len` samples that end `skip_newest` samples before the
    /// newest one into `out` (fewer if the history doesn't reach back that
    /// far).
    fn copy_window(&self, skip_newest: usize, len: usize, out: &mut Vec<f32>) {
        out.clear();
        let capacity = self.samples.len();
        let available = self.filled.saturating_sub(skip_newest);
        let len = len.min(available);
        let end = (self.head + capacity - skip_newest.min(self.filled)) % capacity;
        let start = (end + capacity - len) % capacity;
        if start + len <= capacity {
            out.extend_from_slice(&self.samples[start..start + len]);
        } else {
            out.extend_from_slice(&self.samples[start..]);
            out.extend_from_slice(&self.samples[..len - (capacity - start)]);
        }
    }
}

#[derive(Debug)]
pub enum PipelineError {
    Decode(DecodeError),
    Output(OutputError),
}

impl fmt::Display for PipelineError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Decode(e) => write!(f, "{e}"),
            Self::Output(e) => write!(f, "{e}"),
        }
    }
}

impl From<DecodeError> for PipelineError {
    fn from(e: DecodeError) -> Self {
        Self::Decode(e)
    }
}

impl From<OutputError> for PipelineError {
    fn from(e: OutputError) -> Self {
        Self::Output(e)
    }
}

/// Bundles the active track's decoder with the DSP chain and output sink.
///
/// Volume is a fixed, always-present final stage rather than a plugin
/// extension point (per the milestone-1 scope); `plugin_dsp_chain` is where
/// third-party `Dsp` plugins loaded by `plugin-host` will be inserted ahead
/// of it.
pub struct Pipeline {
    decoder: Option<Box<dyn Decoder>>,
    plugin_dsp_chain: Vec<Box<dyn Dsp>>,
    /// Evens out loudness across songs (see `LoudnessMode`): first, so the
    /// effects and the equalizer hear every song about as loud.
    loudness: crate::loudness::LoudnessStage,
    /// The song before, fading out under this one (see `crate::crossfade`).
    crossfade: Option<crate::crossfade::Crossfade>,
    equalizer: EqualizerDsp,
    gain: GainDsp,
    /// Kept to hand to a replacement sink (see `replace_sink`).
    volume: f32,
    sink: Box<dyn OutputSink>,
    channels: u16,
    sample_rate: u32,
    buffer: Vec<f32>,
    spectrum: SpectrumAnalyzer,
    spectrum_enabled: bool,
    history: SampleHistory,
    /// Reused buffer for the window handed to the analyzer.
    spectrum_window: Vec<f32>,
}

impl Pipeline {
    pub fn new(sink: Box<dyn OutputSink>) -> Self {
        Self {
            decoder: None,
            plugin_dsp_chain: Vec::new(),
            loudness: crate::loudness::LoudnessStage::new(),
            crossfade: None,
            equalizer: EqualizerDsp::new(),
            gain: GainDsp::new(1.0),
            volume: 1.0,
            sink,
            channels: 2,
            sample_rate: 44_100,
            buffer: vec![0.0; CHUNK_SAMPLES],
            spectrum: SpectrumAnalyzer::new(SpectrumConfig::default()),
            spectrum_enabled: false,
            history: SampleHistory::new(1),
            spectrum_window: Vec::new(),
        }
    }

    /// In the sink when it can (heard at once), else on the samples.
    pub fn set_volume(&mut self, volume: f32) {
        // Not a number: it stays as it was.
        if volume.is_nan() {
            return;
        }
        self.volume = volume;
        if self.sink.set_volume(volume) {
            self.gain.set_volume(1.0);
        } else {
            self.gain.set_volume(volume);
        }
    }

    /// Whether a crossfade is under way.
    pub fn crossfading(&self) -> bool {
        self.crossfade.is_some()
    }

    /// How much the song is turned up or down to even out loudness (see
    /// [`crate::gain_factor`]): at once, or gliding to it mid-song.
    pub fn set_loudness(&mut self, factor: f32, glide: bool) {
        self.loudness.set(factor, glide);
    }

    /// Drops the audio queued in the sink but not yet heard -- and ends a
    /// crossfade under way: what comes next (a resume, a seek, another
    /// song) starts on its own, at full level.
    pub fn flush(&mut self) {
        self.crossfade = None;
        self.sink.flush();
        self.history.clear();
    }

    pub fn set_equalizer(&mut self, settings: EqualizerSettings) {
        self.equalizer.set_settings(settings);
    }

    pub fn set_spectrum_enabled(&mut self, enabled: bool) {
        self.spectrum_enabled = enabled;
        if !enabled {
            self.history.clear();
        }
    }

    pub fn set_spectrum_config(&mut self, config: SpectrumConfig) {
        self.spectrum.set_config(config);
    }

    /// Analyzes the audio currently audible (the newest `fft_size` frames
    /// the sink has actually played, not just been handed) and returns
    /// `(bars, peaks)` -- `None` when disabled, or when the configured
    /// interval hasn't elapsed since the last analysis. Independent of
    /// decoding, so it can run as often as the interval asks.
    pub fn audible_spectrum(&mut self) -> Option<(Vec<f32>, Vec<f32>)> {
        if !self.spectrum_enabled || !self.spectrum.due() {
            return None;
        }
        let channels = self.channels.max(1) as usize;
        let window = self.spectrum.fft_size() * channels;
        self.history
            .copy_window(self.sink.queued_samples(), window, &mut self.spectrum_window);
        Some(
            self.spectrum
                .analyze(&self.spectrum_window, channels, self.sample_rate),
        )
    }

    /// Whether the sink can take a whole chunk without `process_chunk`
    /// blocking in `write`. Sinks that can't tell always report room.
    pub fn has_room_for_chunk(&self) -> bool {
        self.sink
            .free_samples()
            .is_none_or(|free| free >= CHUNK_SAMPLES)
    }

    /// How long until the sink has drained to half full, when it's worth
    /// waking to top it up again -- zero if it already has (or can't
    /// tell). Refilling in batches like this, rather than a chunk at a
    /// time as room appears, lets the playback thread sleep for most of
    /// the buffer's length instead of waking every few milliseconds.
    pub fn time_until_refill(&self) -> std::time::Duration {
        let Some(free) = self.sink.free_samples() else {
            return std::time::Duration::ZERO;
        };
        let queued = self.sink.queued_samples();
        let low_water = ((free + queued) / 2).max(CHUNK_SAMPLES);
        let samples_per_sec = self.sample_rate.max(1) as f64 * self.channels.max(1) as f64;
        std::time::Duration::from_secs_f64(queued.saturating_sub(low_water) as f64 / samples_per_sec)
    }

    /// How long until the next spectrum analysis is due, or `None` when the
    /// spectrum is off.
    pub fn time_until_spectrum(&self) -> Option<std::time::Duration> {
        self.spectrum_enabled.then(|| self.spectrum.time_until_due())
    }

    /// Swaps in another output (a different device), set up for the
    /// current track's format if one is open. Whatever the old sink still
    /// had queued is dropped.
    pub fn replace_sink(&mut self, mut sink: Box<dyn OutputSink>) -> Result<(), PipelineError> {
        if self.decoder.is_some() {
            sink.configure(self.sample_rate, self.channels)?;
        }
        self.sink = sink;
        self.history.clear();
        self.set_volume(self.volume);
        Ok(())
    }

    /// How long until what the sink holds has all been heard.
    pub fn time_until_empty(&self) -> std::time::Duration {
        let samples_per_sec = self.sample_rate.max(1) as f64 * self.channels.max(1) as f64;
        std::time::Duration::from_secs_f64(self.sink.queued_samples() as f64 / samples_per_sec)
    }

    /// Samples written to the sink that haven't been heard yet.
    pub fn queued_samples(&self) -> usize {
        self.sink.queued_samples()
    }

    /// See `OutputSink::finish`.
    pub fn finish_output(&mut self) {
        self.sink.finish();
    }

    /// See `OutputSink::underruns`.
    pub fn underruns(&self) -> u64 {
        self.sink.underruns()
    }

    /// Replaces the plugin effects (see `EngineCommand::SetPluginEffects`),
    /// each starting afresh. A plugin proxy keeps its library loaded itself,
    /// so the old ones can simply be dropped here.
    pub fn set_plugin_effects(&mut self, mut effects: Vec<Box<dyn Dsp>>) {
        for effect in effects.iter_mut() {
            effect.reset();
        }
        self.plugin_dsp_chain = effects;
    }

    /// Switches to a new track's decoder, (re)configuring the output sink if
    /// its format differs from the previous track's.
    pub fn open_track(
        &mut self,
        decoder: Box<dyn Decoder>,
        path: &std::path::Path,
    ) -> Result<AudioInfo, PipelineError> {
        self.open_track_crossfading(decoder, path, None)
    }

    /// Switches to a new track's decoder as [`open_track`](Self::open_track)
    /// does -- with `fade`, the song playing fading out under it over that
    /// long (see `crate::crossfade`), rather than stopping. Should the song
    /// not open, the one playing plays on.
    pub fn open_track_crossfading(
        &mut self,
        mut decoder: Box<dyn Decoder>,
        path: &std::path::Path,
        fade: Option<std::time::Duration>,
    ) -> Result<AudioInfo, PipelineError> {
        let info = decoder.open(path)?;
        self.sink.configure(info.sample_rate, info.channels)?;
        let previous = self.decoder.take();
        let previous_loudness = std::mem::replace(&mut self.loudness, crate::loudness::LoudnessStage::new());
        self.crossfade = match (fade, previous) {
            (Some(fade), Some(previous)) => {
                let from = crate::output::Format { rate: self.sample_rate, channels: self.channels };
                let to = crate::output::Format { rate: info.sample_rate, channels: info.channels };
                let frames = (fade.as_secs_f64() * f64::from(info.sample_rate)) as u64;
                crate::crossfade::Crossfade::new(previous, previous_loudness, from, to, frames, CHUNK_SAMPLES)
                    .inspect_err(|e| tracing::warn!("no crossfade: {e}"))
                    .ok()
            }
            _ => None,
        };
        if info.channels != self.channels || self.history.samples.len() <= 1 {
            // Room for the largest FFT window plus a full second of
            // output latency; the cpal sink buffers half a second.
            self.history = SampleHistory::new(
                (MAX_FFT_FRAMES + info.sample_rate as usize) * info.channels as usize,
            );
        }
        self.channels = info.channels;
        self.sample_rate = info.sample_rate;
        for dsp in self.plugin_dsp_chain.iter_mut() {
            dsp.reset();
        }
        self.loudness.set_rate(info.sample_rate);
        self.equalizer.set_format(info.sample_rate, info.channels);
        self.equalizer.reset();
        self.gain.reset();
        self.decoder = Some(decoder);
        Ok(info)
    }

    /// Seeks the song playing; a crossfade under way ends (the song before
    /// isn't heard again from another place in this one).
    pub fn seek(&mut self, pos: std::time::Duration) -> Result<(), PipelineError> {
        self.crossfade = None;
        self.decoder
            .as_mut()
            .ok_or(PipelineError::Decode(DecodeError::EndOfStream))?
            .seek(pos)?;
        Ok(())
    }

    /// Decodes, processes, and plays one chunk. Returns the number of
    /// interleaved samples processed; `0` means the track has ended.
    pub fn process_chunk(&mut self) -> Result<usize, PipelineError> {
        let decoder = self
            .decoder
            .as_mut()
            .ok_or(PipelineError::Decode(DecodeError::EndOfStream))?;

        let written = decoder.next_frame(&mut self.buffer)?;
        if written == 0 {
            self.crossfade = None;
            return Ok(0);
        }

        let chunk = &mut self.buffer[..written];
        self.loudness.process(chunk, self.channels);
        if let Some(crossfade) = &mut self.crossfade {
            if !crossfade.mix_into(chunk, self.channels) {
                self.crossfade = None;
            }
        }
        for dsp in self.plugin_dsp_chain.iter_mut() {
            dsp.process(chunk, self.channels);
        }
        self.equalizer.process(chunk, self.channels);
        self.gain.process(chunk, self.channels);

        if self.spectrum_enabled {
            self.history.push(chunk);
        }

        self.sink.write(chunk)?;
        Ok(written)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    /// Records what reaches it; "plays" nothing, so writes just queue.
    #[derive(Default)]
    struct RecordingSink {
        queued: Arc<Mutex<Vec<f32>>>,
        volume: Arc<Mutex<Option<f32>>>,
    }

    impl OutputSink for RecordingSink {
        fn configure(&mut self, _: u32, _: u16) -> Result<(), OutputError> {
            Ok(())
        }
        fn write(&mut self, samples: &[f32]) -> Result<(), OutputError> {
            self.queued.lock().unwrap().extend_from_slice(samples);
            Ok(())
        }
        fn queued_samples(&self) -> usize {
            self.queued.lock().unwrap().len()
        }
        fn flush(&mut self) {
            self.queued.lock().unwrap().clear();
        }
        fn set_volume(&mut self, volume: f32) -> bool {
            *self.volume.lock().unwrap() = Some(volume);
            true
        }
    }

    #[test]
    fn flushing_drops_unheard_audio_and_volume_is_applied_on_the_way_out() {
        let fixture = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/test_tone.wav");
        let first_chunk = |volume_setting: f32| {
            let sink = RecordingSink::default();
            let (queued, volume) = (sink.queued.clone(), sink.volume.clone());
            let mut pipeline = Pipeline::new(Box::new(sink));
            pipeline
                .open_track(Box::new(crate::decoders::SymphoniaDecoder::new()), &fixture)
                .unwrap();
            pipeline.set_volume(volume_setting);
            assert_eq!(*volume.lock().unwrap(), Some(volume_setting));
            pipeline.process_chunk().unwrap();
            let samples = queued.lock().unwrap().clone();
            (pipeline, samples)
        };
        // The sink takes the volume, so samples are written unscaled.
        let (_, full) = first_chunk(1.0);
        let (mut pipeline, quiet) = first_chunk(0.25);
        assert_eq!(full, quiet, "samples were scaled before reaching the sink");

        assert!(pipeline.queued_samples() > 0);
        pipeline.flush();
        assert_eq!(pipeline.queued_samples(), 0);
    }

    /// The loudness factor is on the samples themselves (the sink's volume
    /// is the listener's, apart from it), set for a song before any of it
    /// is written.
    #[test]
    fn the_loudness_factor_scales_the_samples_written() {
        let fixture = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/test_tone.wav");
        let first_chunk = |factor: Option<f32>| {
            let sink = RecordingSink::default();
            let queued = sink.queued.clone();
            let mut pipeline = Pipeline::new(Box::new(sink));
            pipeline.open_track(Box::new(crate::decoders::SymphoniaDecoder::new()), &fixture).unwrap();
            if let Some(factor) = factor {
                pipeline.set_loudness(factor, false);
            }
            pipeline.process_chunk().unwrap();
            let samples = queued.lock().unwrap().clone();
            samples
        };
        let as_is = first_chunk(None);
        let halved = first_chunk(Some(0.5));
        assert!(as_is.iter().any(|&s| s != 0.0));
        assert_eq!(as_is.len(), halved.len());
        assert!(as_is.iter().zip(&halved).all(|(a, h)| (a * 0.5 - h).abs() < 1e-6));
    }

    /// A sink that can't set the volume, so the pipeline scales instead.
    struct ScaledSink(Arc<Mutex<Vec<f32>>>);

    impl OutputSink for ScaledSink {
        fn configure(&mut self, _: u32, _: u16) -> Result<(), OutputError> {
            Ok(())
        }
        fn write(&mut self, samples: &[f32]) -> Result<(), OutputError> {
            self.0.lock().unwrap().extend_from_slice(samples);
            Ok(())
        }
    }

    #[test]
    fn a_volume_that_isnt_a_number_leaves_the_volume_as_it_was() {
        let fixture = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/test_tone.wav");
        // A sink that takes the volume isn't given one that isn't a number.
        let sink = RecordingSink::default();
        let volume = sink.volume.clone();
        let mut pipeline = Pipeline::new(Box::new(sink));
        pipeline.set_volume(0.5);
        pipeline.set_volume(f32::NAN);
        assert_eq!(*volume.lock().unwrap(), Some(0.5));

        // One that can't: the samples are scaled by the last real volume,
        // never turned into NaN.
        let written = Arc::new(Mutex::new(Vec::new()));
        let mut pipeline = Pipeline::new(Box::new(ScaledSink(written.clone())));
        pipeline.open_track(Box::new(crate::decoders::SymphoniaDecoder::new()), &fixture).unwrap();
        pipeline.set_volume(0.5);
        pipeline.set_volume(f32::NAN);
        pipeline.process_chunk().unwrap();
        let samples = written.lock().unwrap().clone();
        assert!(!samples.is_empty() && samples.iter().all(|s| s.is_finite()));
        assert!(samples.iter().any(|&s| s != 0.0));
    }

    /// An effect that does `op` to every sample, and counts its resets.
    struct Effect {
        op: fn(f32) -> f32,
        resets: Arc<Mutex<u32>>,
    }

    impl Dsp for Effect {
        fn name(&self) -> &str {
            "test"
        }
        fn process(&mut self, samples: &mut [f32], _: u16) {
            for s in samples {
                *s = (self.op)(*s);
            }
        }
        fn reset(&mut self) {
            *self.resets.lock().unwrap() += 1;
        }
    }

    #[test]
    fn plugin_effects_run_in_order_are_reset_and_can_be_replaced() {
        let fixture = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/test_tone.wav");
        let chunk = |effects: Vec<Box<dyn Dsp>>| {
            let sink = RecordingSink::default();
            let queued = sink.queued.clone();
            let mut pipeline = Pipeline::new(Box::new(sink));
            pipeline.set_plugin_effects(effects);
            pipeline.open_track(Box::new(crate::decoders::SymphoniaDecoder::new()), &fixture).unwrap();
            pipeline.process_chunk().unwrap();
            let samples = queued.lock().unwrap().clone();
            (pipeline, samples)
        };
        let (_, plain) = chunk(Vec::new());
        let resets = Arc::new(Mutex::new(0));
        let effect = |op: fn(f32) -> f32| -> Box<dyn Dsp> { Box::new(Effect { op, resets: resets.clone() }) };
        // Halved, then 0.25 added: order matters, and is kept.
        let (mut pipeline, processed) = chunk(vec![effect(|s| s * 0.5), effect(|s| s + 0.25)]);
        assert_eq!(processed.len(), plain.len());
        for (p, s) in processed.iter().zip(&plain) {
            assert!((p - (s * 0.5 + 0.25)).abs() < 1e-6);
        }
        // Reset when put in the chain and when a track opens.
        assert_eq!(*resets.lock().unwrap(), 4);
        // Taken out again: the sound is as it was.
        pipeline.set_plugin_effects(Vec::new());
        pipeline.flush();
        pipeline.open_track(Box::new(crate::decoders::SymphoniaDecoder::new()), &fixture).unwrap();
        pipeline.process_chunk().unwrap();
        let (_, again) = chunk(Vec::new());
        assert_eq!(again, plain);
    }

    fn window(history: &SampleHistory, skip: usize, len: usize) -> Vec<f32> {
        let mut out = Vec::new();
        history.copy_window(skip, len, &mut out);
        out
    }

    #[test]
    fn history_windows_skip_the_not_yet_audible_tail_and_wrap() {
        let mut history = SampleHistory::new(5);
        history.push(&[1.0, 2.0, 3.0]);
        assert_eq!(window(&history, 0, 2), [2.0, 3.0]);
        assert_eq!(window(&history, 1, 5), [1.0, 2.0]);

        history.push(&[4.0, 5.0, 6.0, 7.0]); // wraps; holds 3..=7
        assert_eq!(window(&history, 0, 5), [3.0, 4.0, 5.0, 6.0, 7.0]);
        assert_eq!(window(&history, 2, 2), [4.0, 5.0]);
        assert_eq!(window(&history, 9, 2), Vec::<f32>::new());

        history.push(&[10.0, 11.0, 12.0, 13.0, 14.0, 15.0, 16.0]); // longer than capacity
        assert_eq!(window(&history, 0, 5), [12.0, 13.0, 14.0, 15.0, 16.0]);
    }

    /// A pipeline writing to a `RecordingSink`, and what it has written.
    fn recording() -> (Pipeline, Arc<Mutex<Vec<f32>>>) {
        let sink = RecordingSink::default();
        let queued = sink.queued.clone();
        (Pipeline::new(Box::new(sink)), queued)
    }

    /// A WAV that holds `value` (in every channel) for `seconds`.
    fn level(name: &str, rate: u32, channels: u16, seconds: f32, value: f32) -> std::path::PathBuf {
        crate::test_files::temp_file(name, &crate::test_files::wav(rate, channels, (rate as f32 * seconds) as u32, |_, _| value))
    }

    fn decoder() -> Box<dyn Decoder> {
        Box::new(crate::decoders::SymphoniaDecoder::new())
    }

    /// Processes chunks until `samples` have been written in all (or the
    /// song ends), returning how many were.
    fn play_until(pipeline: &mut Pipeline, written: &Arc<Mutex<Vec<f32>>>, samples: usize) -> usize {
        while written.lock().unwrap().len() < samples {
            if pipeline.process_chunk().unwrap() == 0 {
                break;
            }
        }
        written.lock().unwrap().len()
    }

    /// Two songs crossfaded through the real decoder: the first (0.5)
    /// fades out under the second (-0.25) along the equal-power curves,
    /// then the second plays on alone, at its own level.
    #[test]
    fn a_crossfade_mixes_the_ending_song_under_the_next() {
        let rate = 8000;
        let first = level("crossfade-first.wav", rate, 1, 1.0, 0.5);
        let second = level("crossfade-second.wav", rate, 1, 1.0, -0.25);
        let (mut pipeline, written) = recording();
        pipeline.open_track(decoder(), &first).unwrap();
        // Half of it played: the other half is the fade.
        let before = play_until(&mut pipeline, &written, rate as usize / 2);
        assert!(!pipeline.crossfading());
        let left = rate as usize - before;
        pipeline
            .open_track_crossfading(decoder(), &second, Some(std::time::Duration::from_secs_f64(left as f64 / rate as f64)))
            .unwrap();
        assert!(pipeline.crossfading());
        play_until(&mut pipeline, &written, before + rate as usize);
        assert!(!pipeline.crossfading(), "over once the fade is done");
        let samples = written.lock().unwrap().clone();
        assert!(samples[..before].iter().all(|&s| (s - 0.5).abs() < 1e-3));
        for (i, &s) in samples[before..before + left].iter().enumerate() {
            let (fade_in, fade_out) = crate::crossfade::fade_gains(i as f32 / left as f32);
            let expected = 0.5 * fade_out - 0.25 * fade_in;
            assert!((s - expected).abs() < 2e-3, "{i} into the fade: {s} vs {expected}");
        }
        assert!(samples[before + left..].iter().all(|&s| (s + 0.25).abs() < 1e-3));
        let _ = std::fs::remove_dir_all(first.parent().unwrap());
        let _ = std::fs::remove_dir_all(second.parent().unwrap());
    }

    /// The next song in another format (mono 8 kHz to stereo 16 kHz): the
    /// output is in the next song's format at once, the ending song
    /// converted into it and heard in both channels as it fades.
    #[test]
    fn a_crossfade_converts_a_song_in_another_format() {
        let first = level("crossfade-mono.wav", 8000, 1, 1.0, 0.5);
        let second = level("crossfade-stereo.wav", 16_000, 2, 1.0, 0.0);
        let (mut pipeline, written) = recording();
        pipeline.open_track(decoder(), &first).unwrap();
        let before = play_until(&mut pipeline, &written, 4000);
        pipeline.open_track_crossfading(decoder(), &second, Some(std::time::Duration::from_millis(400))).unwrap();
        play_until(&mut pipeline, &written, before + 2 * 16_000);
        let samples = written.lock().unwrap().clone();
        let fade = &samples[before..before + 2 * 6400];
        // Stereo, both channels alike, and not silent while fading.
        assert!(fade.chunks(2).all(|frame| (frame[0] - frame[1]).abs() < 1e-6));
        let loudest = fade.iter().fold(0.0f32, |m, s| m.max(s.abs()));
        assert!(loudest > 0.3, "the ending song is heard: {loudest}");
        // Past the fade, only the (silent) next song.
        assert!(samples[before + 2 * 6400..].iter().all(|&s| s.abs() < 1e-3));
        let _ = std::fs::remove_dir_all(first.parent().unwrap());
        let _ = std::fs::remove_dir_all(second.parent().unwrap());
    }

    /// A pause (the queued audio flushed), a seek, or another song started
    /// outright ends a crossfade: what follows is the new song alone.
    #[test]
    fn flushing_seeking_or_a_plain_change_ends_a_crossfade() {
        let first = level("crossfade-ends-first.wav", 8000, 1, 1.0, 0.5);
        let second = level("crossfade-ends-second.wav", 8000, 1, 1.0, 0.25);
        let fade = Some(std::time::Duration::from_millis(500));
        type End<'a> = &'a dyn Fn(&mut Pipeline);
        let ends: [(&str, End); 3] = [
            ("flush", &|p: &mut Pipeline| p.flush()),
            ("seek", &|p: &mut Pipeline| p.seek(std::time::Duration::from_millis(100)).unwrap()),
            ("open", &|p: &mut Pipeline| {
                p.open_track(decoder(), &second).unwrap();
            }),
        ];
        for (what, end) in ends {
            let (mut pipeline, written) = recording();
            pipeline.open_track(decoder(), &first).unwrap();
            play_until(&mut pipeline, &written, 2000);
            pipeline.open_track_crossfading(decoder(), &second, fade).unwrap();
            pipeline.process_chunk().unwrap();
            assert!(pipeline.crossfading());
            end(&mut pipeline);
            assert!(!pipeline.crossfading(), "{what}");
            written.lock().unwrap().clear();
            pipeline.process_chunk().unwrap();
            assert!(written.lock().unwrap().iter().all(|&s| (s - 0.25).abs() < 1e-3), "{what}: the new song alone");
        }
        let _ = std::fs::remove_dir_all(first.parent().unwrap());
        let _ = std::fs::remove_dir_all(second.parent().unwrap());
    }

    /// A song that won't open: the one playing plays on, as it was, with no
    /// crossfade.
    #[test]
    fn a_song_that_wont_open_leaves_the_one_playing_as_it_was() {
        let first = level("crossfade-stays.wav", 8000, 1, 1.0, 0.5);
        let broken = crate::test_files::temp_file("crossfade-broken.wav", b"not a song");
        let (mut pipeline, written) = recording();
        pipeline.open_track(decoder(), &first).unwrap();
        play_until(&mut pipeline, &written, 2000);
        assert!(pipeline.open_track_crossfading(decoder(), &broken, Some(std::time::Duration::from_millis(500))).is_err());
        assert!(!pipeline.crossfading());
        written.lock().unwrap().clear();
        assert!(pipeline.process_chunk().unwrap() > 0, "still playing");
        assert!(written.lock().unwrap().iter().all(|&s| (s - 0.5).abs() < 1e-3));
        let _ = std::fs::remove_dir_all(first.parent().unwrap());
        let _ = std::fs::remove_dir_all(broken.parent().unwrap());
    }

    /// Without a fade (or with nothing playing before) a song just starts.
    #[test]
    fn without_a_fade_or_a_song_before_theres_no_crossfade() {
        let first = level("crossfade-none.wav", 8000, 1, 1.0, 0.5);
        let (mut pipeline, written) = recording();
        pipeline.open_track_crossfading(decoder(), &first, Some(std::time::Duration::from_millis(500))).unwrap();
        assert!(!pipeline.crossfading(), "nothing to fade out");
        play_until(&mut pipeline, &written, 100);
        pipeline.open_track_crossfading(decoder(), &first, None).unwrap();
        assert!(!pipeline.crossfading());
        let _ = std::fs::remove_dir_all(first.parent().unwrap());
    }
}
