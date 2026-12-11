//! The built-in output, with cpal: the system's sound devices.

use super::convert::{self, Converter, Format, Supported};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{Stream, StreamConfig};
use plugin_api::{OutputError, OutputSink};
use ringbuf::traits::{Consumer, Observer, Producer, Split};
use ringbuf::HeapRb;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::Arc;

/// The built-in [`OutputSink`], backed by `cpal`. Decoding/DSP happen on the
/// engine's control thread; this only ever *produces* into a lock-free ring
/// buffer -- the realtime audio callback (spawned by `configure`) is the sole
/// consumer and never locks, allocates, or blocks.
pub struct CpalSink {
    device: cpal::Device,
    /// The device's stable id (see [`OutputDeviceInfo::id`]), if it has one.
    device_id: Option<String>,
    device_name: String,
    stream: Option<Stream>,
    producer: Option<ringbuf::HeapProd<f32>>,
    /// Set to have the audio callback drop everything queued; it clears
    /// the flag once it has.
    flush_requested: Arc<AtomicBool>,
    /// Applied in the audio callback (f32 bits), so changes are heard at
    /// once instead of after the queued audio.
    volume: Arc<AtomicU32>,
    /// The track's format, as `configure` was last asked for.
    configured_rate: u32,
    configured_channels: u16,
    /// Set when the device doesn't take the track's format: what turns it
    /// into the one the stream runs in.
    converter: Option<Converter>,
    /// Counted by the audio callback (see `OutputSink::underruns`).
    underruns: Arc<AtomicU64>,
}

/// An audio output the user can pick (Preferences > Output).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutputDeviceInfo {
    /// Stable across runs and reconnects where the OS allows: what the
    /// choice is saved as.
    pub id: String,
    /// Human-readable, e.g. "MacBook Pro Speakers".
    pub name: String,
}

fn device_id(device: &cpal::Device) -> Option<String> {
    device.id().ok().map(|id| id.to_string())
}

fn device_name(device: &cpal::Device) -> String {
    device
        .description()
        .map(|description| description.name().to_string())
        .unwrap_or_else(|_| "Unknown device".to_string())
}

/// Every output device the system currently offers.
pub fn output_devices() -> Vec<OutputDeviceInfo> {
    let host = cpal::default_host();
    let Ok(devices) = host.output_devices() else {
        return Vec::new();
    };
    devices
        .filter_map(|device| {
            Some(OutputDeviceInfo {
                id: device_id(&device)?,
                name: device_name(&device),
            })
        })
        .collect()
}

/// The system's current default output.
pub fn default_output_device() -> Option<OutputDeviceInfo> {
    let device = cpal::default_host().default_output_device()?;
    Some(OutputDeviceInfo {
        id: device_id(&device)?,
        name: device_name(&device),
    })
}

/// The device with this id, if it's connected.
fn find_device(id: &str) -> Option<cpal::Device> {
    let id: cpal::DeviceId = id.parse().ok()?;
    cpal::default_host().device_by_id(&id)
}

impl CpalSink {
    /// Opens the system's default output.
    pub fn default_device() -> Result<Self, OutputError> {
        Self::open(None)
    }

    /// Opens the device with `id`, or the system default for `None` -- or
    /// when that device isn't connected (see [`CpalSink::device_id`] to
    /// tell which one was opened).
    pub fn open(id: Option<&str>) -> Result<Self, OutputError> {
        let device = match id.and_then(find_device) {
            Some(device) => device,
            None => cpal::default_host()
                .default_output_device()
                .ok_or_else(|| OutputError::DeviceUnavailable("no default output device".into()))?,
        };
        Ok(Self {
            device_id: device_id(&device),
            device_name: device_name(&device),
            device,
            stream: None,
            producer: None,
            flush_requested: Arc::new(AtomicBool::new(false)),
            volume: Arc::new(AtomicU32::new(1.0f32.to_bits())),
            configured_rate: 0,
            configured_channels: 0,
            converter: None,
            underruns: Arc::new(AtomicU64::new(0)),
        })
    }

    /// The id of the device opened, if the system gives one.
    pub fn device_id(&self) -> Option<&str> {
        self.device_id.as_deref()
    }

    /// The device's name, as the system gives it.
    pub fn device_name(&self) -> &str {
        &self.device_name
    }
}

impl OutputSink for CpalSink {
    fn configure(&mut self, sample_rate: u32, channels: u16) -> Result<(), OutputError> {
        if self.configured_rate == sample_rate
            && self.configured_channels == channels
            && self.stream.is_some()
        {
            return Ok(());
        }
        // The song before still playing out (a song of another format
        // follows it): heard to its end first, not cut off with the stream.
        if self.stream.is_some() {
            let rate = f64::from(self.configured_rate.max(1)) * f64::from(self.configured_channels.max(1));
            wait_until_played_out(|| self.queued_samples(), rate, std::thread::sleep);
        }
        self.flush_requested.store(false, Ordering::Release);
        // The old stream is only replaced once a new one plays: should the
        // track's format fail, the track playing carries on.
        let track = Format { rate: sample_rate, channels };
        // What the device says it takes decides, not whether opening a
        // stream works: a system can accept a format the device doesn't
        // take and convert it itself, out of sight -- macOS resamples, and
        // plays mono on the left speaker only. Formats the device takes go
        // to it untouched; any other is converted here (see `convert`), the
        // same on every system.
        let supported = self.supported_formats();
        let takes_it = supported.iter().any(|s| s.channels == channels && s.rates.contains(&sample_rate));
        let (stream, producer, converter) = if takes_it || supported.is_empty() {
            match self.start_stream(track, track) {
                Ok((stream, producer)) => (stream, producer, None),
                // Refused after all (or the device didn't say what it
                // takes): the best format it does take. Not for other
                // failures (the device not running, say): another format
                // wouldn't help, and the error says what's wrong.
                Err(direct @ OutputError::UnsupportedConfig { .. }) => self.start_converted(track, &supported, direct)?,
                Err(e) => return Err(e),
            }
        } else {
            let refused = OutputError::UnsupportedConfig { sample_rate, channels };
            self.start_converted(track, &supported, refused)?
        };
        self.converter = converter;
        self.stream = Some(stream);
        self.producer = Some(producer);
        self.configured_rate = sample_rate;
        self.configured_channels = channels;
        Ok(())
    }

    fn write(&mut self, samples: &[f32]) -> Result<(), OutputError> {
        let producer = self
            .producer
            .as_mut()
            .ok_or_else(|| OutputError::StreamError("sink not configured".into()))?;
        match self.converter.as_mut() {
            Some(converter) => converter.convert(samples, &mut |converted| push_all(producer, converted)),
            None => push_all(producer, samples),
        }
        Ok(())
    }

    /// In the track's samples, converted or not.
    fn free_samples(&self) -> Option<usize> {
        let vacant = self.producer.as_ref()?.vacant_len();
        Some(match &self.converter {
            Some(converter) => converter.as_input_samples(vacant).saturating_sub(converter.held_input_samples()),
            None => vacant,
        })
    }

    /// In the track's samples, converted or not.
    fn queued_samples(&self) -> usize {
        let occupied = self.producer.as_ref().map_or(0, |p| p.occupied_len());
        match &self.converter {
            Some(converter) => converter.queued_input_samples(occupied),
            None => occupied,
        }
    }

    fn flush(&mut self) {
        if let Some(converter) = self.converter.as_mut() {
            converter.reset();
        }
        if self.stream.is_none() {
            return;
        }
        self.flush_requested.store(true, Ordering::Release);
        // The callback runs every few milliseconds; wait for it so the
        // queue is really empty (and `queued_samples` says so) on return.
        let deadline = std::time::Instant::now() + std::time::Duration::from_millis(100);
        while self.flush_requested.load(Ordering::Acquire) && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }

    fn set_volume(&mut self, volume: f32) -> bool {
        // Not a number: it stays as it was (`clamp` keeps a NaN).
        if !volume.is_nan() {
            self.volume.store(volume.clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
        }
        true
    }

    fn finish(&mut self) {
        if let (Some(converter), Some(producer)) = (self.converter.as_mut(), self.producer.as_mut()) {
            converter.finish(&mut |converted| push_all(producer, converted));
        }
    }

    fn underruns(&self) -> u64 {
        self.underruns.load(Ordering::Relaxed)
    }
}

/// Writes all of `samples`, waiting while the ring is full.
fn push_all(producer: &mut ringbuf::HeapProd<f32>, samples: &[f32]) {
    let mut remaining = samples;
    while !remaining.is_empty() {
        let pushed = producer.push_slice(remaining);
        remaining = &remaining[pushed..];
        if pushed == 0 {
            // Ring buffer is full; back off briefly rather than busy-spinning.
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }
}

impl CpalSink {
    /// The formats the device says it takes (none: it didn't say) -- as
    /// 32-bit float, the one streams are opened in.
    fn supported_formats(&self) -> Vec<Supported> {
        self.device
            .supported_output_configs()
            .map(|ranges| {
                ranges
                    .filter(|range| range.sample_format() == cpal::SampleFormat::F32)
                    .map(|range| Supported {
                        channels: range.channels(),
                        rates: range.min_sample_rate()..=range.max_sample_rate(),
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Opens a stream in the best format the device takes for `track` (see
    /// `convert::best_output_format`) -- or, should it refuse that one too,
    /// in the one it runs in now -- with what converts the track to it.
    /// `refused` (the track's own format refused) if neither will do.
    fn start_converted(
        &self,
        track: Format,
        supported: &[Supported],
        refused: OutputError,
    ) -> Result<(Stream, ringbuf::HeapProd<f32>, Option<Converter>), OutputError> {
        let current = self
            .device
            .default_output_config()
            .ok()
            .map(|current| Format { rate: current.sample_rate(), channels: current.channels() });
        let best = current.map(|current| convert::best_output_format(track, supported, current));
        let mut candidates = vec![];
        for format in [best, current].into_iter().flatten() {
            if format != track && !candidates.contains(&format) {
                candidates.push(format);
            }
        }
        let mut error = refused;
        for output in candidates {
            let converter = match Converter::new(track, output) {
                Ok(converter) => converter,
                Err(e) => {
                    tracing::warn!("{e}");
                    continue;
                }
            };
            match self.start_stream(output, track) {
                Ok((stream, producer)) => {
                    self.log_converted(track, output);
                    return Ok((stream, producer, Some(converter)));
                }
                // Listed but refused all the same: the next.
                Err(e @ OutputError::UnsupportedConfig { .. }) => error = e,
                Err(e) => return Err(e),
            }
        }
        Err(error)
    }

    fn log_converted(&self, track: Format, output: Format) {
        tracing::info!(
            "{} doesn't take {} Hz, {} channel(s): playing at {} Hz, {} channel(s), converted",
            self.device_name,
            track.rate,
            track.channels,
            output.rate,
            output.channels
        );
    }

    /// Opens a stream on the device in `format`, and the ring it plays from,
    /// for a track in format `track`.
    fn start_stream(&self, format: Format, track: Format) -> Result<(Stream, ringbuf::HeapProd<f32>), OutputError> {
        let Format { rate: sample_rate, channels } = format;
        let ring = HeapRb::<f32>::new(ring_capacity(format, track));
        let (producer, mut consumer) = ring.split();

        let config = StreamConfig {
            channels,
            sample_rate,
            buffer_size: cpal::BufferSize::Default,
        };

        let err_fn = |err| tracing::error!("cpal output stream error: {err}");
        let flush_requested = self.flush_requested.clone();
        let volume = self.volume.clone();
        let underruns = self.underruns.clone();
        // Whether the last callback was filled: running short after one
        // that was is running dry (counted once, however long it lasts).
        // Not after a flush, nor at the start, before audio first comes.
        let mut flowing = false;
        // Realtime scheduling for the callback's thread, asked for once
        // it has run (see `realtime`).
        #[cfg(target_os = "linux")]
        let mut callback_thread = super::realtime::request_for_callback();

        let stream = self
            .device
            .build_output_stream(
                config,
                move |data: &mut [f32], _info| {
                    #[cfg(target_os = "linux")]
                    callback_thread.report();
                    if flush_requested.load(Ordering::Acquire) {
                        consumer.clear();
                        flush_requested.store(false, Ordering::Release);
                        flowing = false;
                    }
                    let written = consumer.pop_slice(data);
                    if written == data.len() {
                        flowing = true;
                    } else if flowing {
                        flowing = false;
                        underruns.fetch_add(1, Ordering::Relaxed);
                    }
                    let gain = f32::from_bits(volume.load(Ordering::Relaxed));
                    if gain != 1.0 {
                        for sample in &mut data[..written] {
                            *sample *= gain;
                        }
                    }
                    for sample in &mut data[written..] {
                        *sample = 0.0;
                    }
                },
                err_fn,
                None,
            )
            .map_err(|_| OutputError::UnsupportedConfig {
                sample_rate,
                channels,
            })?;

        stream
            .play()
            .map_err(|e| OutputError::StreamError(e.to_string()))?;
        Ok((stream, producer))
    }
}

/// The ring's size, in the output's samples: ~0.3 s, enough to absorb
/// decode-thread jitter (pause, seek and track changes flush it, and volume
/// is applied on the way out, so only effects like the EQ wait for it).
/// And never less than [`super::WRITE_ROOM`] of the track's own samples, as
/// they come out converted: the decoder waits for that much room, and a
/// track far smaller than the output (8 kHz mono, upsampled and doubled to
/// 48 kHz stereo) would otherwise never get it, and never play.
fn ring_capacity(output: Format, track: Format) -> usize {
    let usual = output.rate as usize * output.channels as usize * 3 / 10;
    let track_frames = super::WRITE_ROOM.div_ceil(usize::from(track.channels.max(1)));
    let output_frames = (track_frames as u64 * u64::from(output.rate)).div_ceil(u64::from(track.rate.max(1))) as usize;
    usual.max(output_frames * usize::from(output.channels)).max(1024)
}

/// Waits until `queued` (samples, played at `samples_per_sec`) reaches
/// nothing, never longer than they take to play and a little more: a
/// stream that has stopped taking them isn't waited on for ever.
fn wait_until_played_out(queued: impl Fn() -> usize, samples_per_sec: f64, sleep: impl Fn(std::time::Duration)) {
    const STEP: std::time::Duration = std::time::Duration::from_millis(5);
    const MARGIN: std::time::Duration = std::time::Duration::from_millis(200);
    let left = queued();
    if left == 0 {
        return;
    }
    let mut budget = std::time::Duration::from_secs_f64(left as f64 / samples_per_sec.max(1.0)) + MARGIN;
    while queued() > 0 && !budget.is_zero() {
        sleep(STEP);
        budget = budget.saturating_sub(STEP);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A stream playing what it holds: waited on until it's empty. One that
    /// stopped taking samples: only as long as they'd take, and a little.
    /// None queued: no wait.
    #[test]
    fn a_stream_is_waited_on_until_it_has_played_out() {
        use std::cell::Cell;
        use std::time::Duration;
        // 4800 samples at 48000 a second: 0.1 s, played 240 per 5 ms.
        let queued = Cell::new(4800usize);
        let slept = Cell::new(Duration::ZERO);
        wait_until_played_out(
            || queued.get(),
            48_000.0,
            |step| {
                slept.set(slept.get() + step);
                queued.set(queued.get().saturating_sub(240));
            },
        );
        assert_eq!(queued.get(), 0);
        assert_eq!(slept.get(), Duration::from_millis(100));

        let slept = Cell::new(Duration::ZERO);
        wait_until_played_out(|| 4800, 48_000.0, |step| slept.set(slept.get() + step));
        assert_eq!(slept.get(), Duration::from_millis(300), "0.1 s of samples and the 0.2 s margin");

        let slept = Cell::new(Duration::ZERO);
        wait_until_played_out(|| 0, 48_000.0, |step| slept.set(slept.get() + step));
        assert_eq!(slept.get(), Duration::ZERO);
    }

    fn room_for_the_track(output: Format, track: Format) -> usize {
        let frames = ring_capacity(output, track) / usize::from(output.channels);
        frames * track.rate as usize / output.rate as usize * usize::from(track.channels)
    }

    #[test]
    fn the_ring_always_has_room_for_the_tracks_writes() {
        let f = |rate, channels| Format { rate, channels };
        // The usual: 0.3 s of the output.
        assert_eq!(ring_capacity(f(48_000, 2), f(48_000, 2)), 28_800);
        for track in [f(8_000, 1), f(8_000, 2), f(11_025, 1), f(22_050, 1), f(44_100, 1), f(96_000, 6)] {
            for output in [f(48_000, 2), f(44_100, 2), f(8_000, 1), f(192_000, 8)] {
                assert!(
                    room_for_the_track(output, track) >= super::super::WRITE_ROOM - usize::from(track.channels),
                    "{track:?} on {output:?}"
                );
            }
        }
    }
}
