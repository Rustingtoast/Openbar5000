//! Where in the song what's heard is ([`PlaybackClock`]), for any thread.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Where playback is, readable from any thread at any moment without
/// waking the playback thread. The engine publishes a snapshot whenever it
/// runs anyway (a decode, a command); between snapshots the position is
/// extrapolated from the wall clock, which is exactly how audio is
/// consumed, and never past what has been decoded. It never runs backwards
/// within a run of playback either: extrapolating can get a little ahead
/// of the output (it starts playing a moment after it's told to), and the
/// next snapshot would pull it back -- it holds still until playback
/// catches up instead.
///
/// Some outputs take audio in bursts (PulseAudio and PipeWire with large
/// buffers: an eighth of a second at a time), so what they report heard
/// stands still, then leaps. Within a run, a snapshot therefore carries on
/// from the wall clock's reckoning, eased a little towards the output's
/// report each time, rather than starting again from the report: the
/// position moves smoothly on any output and keeps to what's heard. A
/// report further off than `MAX_DRIFT` (a seek ahead, a stalled output)
/// is taken as it is.
#[derive(Clone, Default)]
pub struct PlaybackClock(Arc<Mutex<Snapshot>>);

/// How far the wall clock's reckoning may be from what the output reports
/// heard before the report is taken as it is (see [`PlaybackClock`]).
pub const MAX_DRIFT: Duration = Duration::from_millis(250);

/// How much of the way to the output's report each snapshot eases the
/// reckoning: one part in this many.
const EASING: i64 = 8;

#[derive(Clone, Copy, Default)]
struct Snapshot {
    /// Frames heard when `at` was taken, as reckoned (see [`PlaybackClock`]).
    /// Negative right after a track change: the previous track's tail is
    /// still queued ahead of this one.
    audible_frames: i64,
    /// What the output itself reported heard then: a report behind the last
    /// one starts a new run.
    reported_frames: i64,
    /// Frames of the current track handed to the output so far -- what
    /// playback can't get ahead of.
    decoded_frames: i64,
    frame_rate: u32,
    running: bool,
    at: Option<Instant>,
    duration: Duration,
    /// The furthest position read in this run of playback. A run ends when
    /// fewer frames have been heard than before: a seek back, another
    /// track, a restart.
    floor: Duration,
}

impl Snapshot {
    /// The frames heard at `now`: the snapshot's, carried on by the wall
    /// clock while running, never past what was decoded.
    fn frames_at(&self, now: Instant) -> i64 {
        let mut frames = self.audible_frames;
        if self.running {
            if let Some(at) = self.at {
                let elapsed = now.saturating_duration_since(at).as_secs_f64();
                frames += (elapsed * f64::from(self.frame_rate)) as i64;
                frames = frames.min(self.decoded_frames);
            }
        }
        frames
    }
}

impl PlaybackClock {
    /// What is being heard right now.
    pub fn position(&self) -> Duration {
        self.position_at(Instant::now())
    }

    /// The current track's length (zero if unknown or nothing is loaded).
    pub fn duration(&self) -> Duration {
        self.lock().duration
    }

    fn position_at(&self, now: Instant) -> Duration {
        let mut snapshot = self.lock();
        if snapshot.frame_rate == 0 {
            return Duration::ZERO;
        }
        let frames = snapshot.frames_at(now);
        let position = Duration::from_secs_f64(frames.max(0) as f64 / f64::from(snapshot.frame_rate)).max(snapshot.floor);
        snapshot.floor = position;
        position
    }

    /// Called by the playback thread with its current numbers.
    pub(crate) fn publish(&self, audible_frames: i64, decoded_frames: i64, frame_rate: u32, running: bool, duration: Duration) {
        self.publish_at(audible_frames, decoded_frames, frame_rate, running, duration, Instant::now());
    }

    fn publish_at(
        &self,
        audible_frames: i64,
        decoded_frames: i64,
        frame_rate: u32,
        running: bool,
        duration: Duration,
        now: Instant,
    ) {
        let mut snapshot = self.lock();
        let same_run = audible_frames >= snapshot.reported_frames && frame_rate == snapshot.frame_rate;
        // Playing on in the same run: from where the wall clock has it,
        // eased towards the report, unless that's too far off (see the
        // type's comment).
        let drift = (MAX_DRIFT.as_secs_f64() * f64::from(frame_rate)) as i64;
        let reckoned = snapshot.frames_at(now);
        let anchor = if same_run && running && snapshot.running && (audible_frames - reckoned).abs() <= drift {
            reckoned + (audible_frames - reckoned) / EASING
        } else {
            audible_frames
        };
        *snapshot = Snapshot {
            audible_frames: anchor,
            reported_frames: audible_frames,
            decoded_frames,
            frame_rate,
            running,
            at: Some(now),
            duration,
            floor: if same_run { snapshot.floor } else { Duration::ZERO },
        };
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Snapshot> {
        // A snapshot is always whole: a panic elsewhere can't leave it torn.
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extrapolates_while_running_but_not_past_what_was_decoded() {
        let clock = PlaybackClock::default();
        clock.publish(44_100, 44_100 + 22_050, 44_100, true, Duration::from_secs(60));
        let at = clock.lock().at.unwrap();
        assert_eq!(clock.position_at(at), Duration::from_secs(1));
        assert_eq!(clock.position_at(at + Duration::from_millis(250)), Duration::from_millis(1250));
        // Only half a second was decoded past the snapshot.
        assert_eq!(clock.position_at(at + Duration::from_secs(5)), Duration::from_millis(1500));
        assert_eq!(clock.duration(), Duration::from_secs(60));
    }

    #[test]
    fn holds_still_when_paused_and_stays_at_zero_until_a_new_track_is_heard() {
        let clock = PlaybackClock::default();
        clock.publish(44_100, 88_200, 44_100, false, Duration::ZERO);
        let at = clock.lock().at.unwrap();
        assert_eq!(clock.position_at(at + Duration::from_secs(3)), Duration::from_secs(1));

        // 0.2s of the previous track still queued ahead of this one.
        clock.publish(-8_820, 4_410, 44_100, true, Duration::ZERO);
        let at = clock.lock().at.unwrap();
        assert_eq!(clock.position_at(at + Duration::from_millis(100)), Duration::ZERO);
        assert_eq!(clock.position_at(at + Duration::from_millis(250)), Duration::from_millis(50));
    }

    #[test]
    fn holds_still_rather_than_running_back_while_the_output_starts() {
        let clock = PlaybackClock::default();
        // Times given, not read: a publish working out "now" itself would
        // make the numbers depend on how fast the test runs.
        let start = Instant::now();
        let ms = |n: u64| start + Duration::from_millis(n);
        // 1000 frames a second: a frame is a millisecond. Playing, but the
        // output hasn't taken anything yet.
        clock.publish_at(0, 1_000, 1_000, true, Duration::ZERO, ms(0));
        assert_eq!(clock.position_at(ms(8)), Duration::from_millis(8));
        // A report anchored back at the start (still nothing heard): the
        // reading holds instead of going back.
        clock.publish_at(0, 1_000, 1_000, true, Duration::ZERO, ms(0));
        assert_eq!(clock.position_at(ms(1)), Duration::from_millis(8));
        // Playback catches up and goes on from there.
        assert_eq!(clock.position_at(ms(20)), Duration::from_millis(20));

        // Seeking back starts a new run, free to go back.
        clock.publish_at(10, 1_000, 1_000, true, Duration::ZERO, ms(30));
        clock.publish_at(0, 100, 1_000, false, Duration::ZERO, ms(30));
        assert_eq!(clock.position_at(ms(30)), Duration::ZERO);
    }

    /// An output taking audio in bursts: what it reports heard stands
    /// still, then leaps. Read like a UI does, the clock runs on smoothly.
    #[test]
    fn runs_smoothly_on_an_output_that_takes_audio_in_bursts() {
        let clock = PlaybackClock::default();
        // 1000 frames a second; the output takes 125 at a time.
        let start = Instant::now();
        clock.publish_at(0, 10_000, 1_000, true, Duration::ZERO, start);
        let mut readings = Vec::new();
        for ms in (0..1000u64).step_by(16) {
            let now = start + Duration::from_millis(ms);
            // The playback thread wakes every 50 ms and reports the bursts.
            if ms % 48 == 0 {
                let heard = (ms / 125 * 125) as i64;
                clock.publish_at(heard, 10_000, 1_000, true, Duration::ZERO, now);
            }
            readings.push(clock.position_at(now));
        }
        let moved = readings.windows(2).filter(|w| w[1] > w[0]).count();
        assert!(moved * 10 >= (readings.len() - 1) * 9, "moved on only {moved} of {} readings", readings.len());
        // Never far from the truth.
        let last = readings.last().unwrap().as_millis() as i64;
        assert!((last - 992).abs() <= 250, "{last} ms after 992 ms");
    }

    #[test]
    fn a_stalled_output_pulls_the_clock_back_within_the_drift() {
        let clock = PlaybackClock::default();
        let start = Instant::now();
        clock.publish_at(0, 100_000, 1_000, true, Duration::ZERO, start);
        // The output takes nothing more: the reckoning stops 250 ms ahead.
        for ms in (50..3000u64).step_by(50) {
            clock.publish_at(0, 100_000, 1_000, true, Duration::ZERO, start + Duration::from_millis(ms));
        }
        let at = start + Duration::from_millis(3000);
        assert!(clock.position_at(at) <= MAX_DRIFT + Duration::from_millis(50), "{:?}", clock.position_at(at));
    }

    #[test]
    fn a_seek_ahead_is_followed_at_once_and_exactly() {
        let clock = PlaybackClock::default();
        let start = Instant::now();
        clock.publish_at(10_000, 100_000, 1_000, true, Duration::ZERO, start);
        let at = start + Duration::from_millis(50);
        clock.publish_at(60_000, 100_000, 1_000, true, Duration::ZERO, at);
        assert_eq!(clock.position_at(at), Duration::from_secs(60));
    }

    #[test]
    fn the_reckoning_keeps_to_the_output_over_time() {
        // An output a little slow against the wall clock (0.5%): the reading
        // stays near what's heard rather than running ever further ahead.
        let clock = PlaybackClock::default();
        let start = Instant::now();
        let mut furthest_off = 0i64;
        for ms in (0..120_000u64).step_by(50) {
            let now = start + Duration::from_millis(ms);
            let heard = (ms as f64 * 0.995) as i64;
            clock.publish_at(heard, 1_000_000, 1_000, true, Duration::ZERO, now);
            let read = clock.position_at(now).as_millis() as i64;
            furthest_off = furthest_off.max((read - heard).abs());
        }
        assert!(furthest_off < 50, "{furthest_off} ms off");
    }

    #[test]
    fn nothing_loaded_is_zero() {
        assert_eq!(PlaybackClock::default().position(), Duration::ZERO);
    }
}
