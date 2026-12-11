//! The [`OutputSink`] trait.

use crate::error::OutputError;

/// A sink that consumes the final interleaved `f32` PCM stream (e.g. the
/// cpal-backed default output, or a third-party sink like a network caster).
pub trait OutputSink: Send {
    /// (Re)configures the sink for a new sample rate/channel count. Called
    /// whenever the engine opens a track whose format differs from the
    /// currently configured one.
    fn configure(&mut self, sample_rate: u32, channels: u16) -> Result<(), OutputError>;

    /// Writes interleaved samples. Must not block for longer than real-time
    /// playback allows underruns to stay audible rather than stalling.
    fn write(&mut self, samples: &[f32]) -> Result<(), OutputError>;

    /// How many interleaved samples `write` could accept right now without
    /// waiting, if the sink knows. Lets the engine decode only when there's
    /// room, instead of blocking inside `write` (which would stall its
    /// visualizations and command handling). `None` (the default): unknown,
    /// so the engine just writes and accepts that `write` may wait.
    fn free_samples(&self) -> Option<usize> {
        None
    }

    /// Interleaved samples already written but not yet audible (the sink's
    /// output latency). The engine subtracts this so the seekbar and
    /// spectrum follow what's heard rather than what's been decoded.
    fn queued_samples(&self) -> usize {
        0
    }

    /// Drops whatever was written but not yet heard, so a pause, seek or
    /// track change is immediate rather than after the queued audio. The
    /// default does nothing (the queue then simply plays out).
    fn flush(&mut self) {}

    /// Applies `volume` (0.0 to 1.0) as the audio leaves the sink, so it
    /// changes immediately. Returns `false` (the default) if the sink can't,
    /// and the engine then scales samples before writing them instead.
    fn set_volume(&mut self, _volume: f32) -> bool {
        false
    }

    /// No more audio follows for now (the playlist has ended): anything the
    /// sink holds back -- to convert it in whole blocks, say -- is to be
    /// written out, to play to its end. The default does nothing.
    fn finish(&mut self) {}

    /// How many times the output has run dry mid-stream -- audio was due
    /// and none had been written, so a gap was heard -- since the sink was
    /// made. Pauses, seeks and flushes don't count. `0` (the default): the
    /// sink can't tell.
    fn underruns(&self) -> u64 {
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A sink with only what it must have.
    struct Bare(usize);

    impl OutputSink for Bare {
        fn configure(&mut self, _sample_rate: u32, _channels: u16) -> Result<(), OutputError> {
            Ok(())
        }

        fn write(&mut self, samples: &[f32]) -> Result<(), OutputError> {
            self.0 += samples.len();
            Ok(())
        }
    }

    #[test]
    fn a_sink_without_the_extras_is_written_to_and_asks_for_nothing_more() {
        let mut sink = Bare(0);
        sink.configure(44_100, 2).unwrap();
        sink.write(&[0.0; 10]).unwrap();
        assert_eq!(sink.0, 10);
        // Room unknown, nothing queued, volume left to the engine, no
        // underruns seen; flushing and finishing do nothing.
        assert_eq!(sink.free_samples(), None);
        assert_eq!(sink.queued_samples(), 0);
        assert!(!sink.set_volume(0.5));
        assert_eq!(sink.underruns(), 0);
        sink.flush();
        sink.finish();
        assert_eq!(sink.0, 10);
    }
}
