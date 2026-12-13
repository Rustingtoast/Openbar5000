//! The sleep timer (Playback > Sleep Timer...): after a while, the music
//! fades out and pauses. Any time up to `MAX`.
//!
//! `SleepTimer` is the state alone -- waiting, then fading -- told the time
//! and whether music is playing; `wiring` ticks it and does what it says.
//! It has no clock of its own, so the tests drive it with made-up times.

use std::time::{Duration, Instant};

/// The longest it can be set for.
pub const MAX: Duration = Duration::from_secs(12 * 60 * 60);
/// How long the music takes to fade out: the last of the time set.
pub const FADE: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, Copy, PartialEq, Default)]
enum State {
    #[default]
    Off,
    /// Until the fade starts.
    Waiting { until: Instant },
    /// Fading out since then.
    Fading { since: Instant },
}

/// What to do now.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Tick {
    /// Nothing set.
    Off,
    /// Still this long to go before the fade.
    Waiting(Duration),
    /// Fading: play at this share of the volume (1 to 0).
    Fade(f32),
    /// The time is up: pause, and put the volume back for next time.
    Done,
}

#[derive(Debug, Default)]
pub struct SleepTimer {
    state: State,
}

impl SleepTimer {
    /// Sets the music to have paused `after` from `now` (at most `MAX`),
    /// the fade its last `FADE`, replacing any time set before; nothing
    /// (zero) turns it off.
    pub fn set(&mut self, after: Duration, now: Instant) {
        self.state = if after.is_zero() {
            State::Off
        } else {
            State::Waiting { until: now + after.min(MAX).saturating_sub(FADE) }
        };
    }

    /// Turns it off; whether it was fading (the volume to put back).
    pub fn cancel(&mut self) -> bool {
        matches!(std::mem::take(&mut self.state), State::Fading { .. })
    }

    /// How long until the music pauses, if it's set.
    pub fn remaining(&self, now: Instant) -> Option<Duration> {
        match self.state {
            State::Off => None,
            State::Waiting { until } => Some(until.saturating_duration_since(now) + FADE),
            State::Fading { since } => Some(FADE.saturating_sub(now.saturating_duration_since(since))),
        }
    }

    /// Moves it on to `now`, `playing` or not; what to do.
    pub fn tick(&mut self, now: Instant, playing: bool) -> Tick {
        match self.state {
            State::Off => Tick::Off,
            State::Waiting { until } if now < until => Tick::Waiting(until - now),
            // Up with nothing playing: nothing to fade, it's just done.
            State::Waiting { .. } if !playing => {
                self.state = State::Off;
                Tick::Done
            }
            State::Waiting { .. } => {
                self.state = State::Fading { since: now };
                Tick::Fade(1.0)
            }
            State::Fading { since } => {
                let faded = now.saturating_duration_since(since).as_secs_f32() / FADE.as_secs_f32();
                // Paused by hand meanwhile: done as well.
                if faded >= 1.0 || !playing {
                    self.state = State::Off;
                    return Tick::Done;
                }
                // Squared: loudness falls evenly to the ear, not all at the end.
                Tick::Fade((1.0 - faded).powi(2))
            }
        }
    }
}

/// "1 h 42 min", "42 min", "under a minute": how long is left, to the
/// minute above.
pub fn describe(left: Duration) -> String {
    let minutes = left.as_secs().div_ceil(60);
    match (minutes / 60, minutes % 60) {
        (0, 0) | (0, 1) if left < Duration::from_secs(60) => "under a minute".into(),
        (0, m) => format!("{m} min"),
        (h, 0) => format!("{h} h"),
        (h, m) => format!("{h} h {m} min"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MINUTE: Duration = Duration::from_secs(60);

    #[test]
    fn it_waits_then_fades_smoothly_then_is_done() {
        let start = Instant::now();
        let mut timer = SleepTimer::default();
        assert_eq!(timer.tick(start, true), Tick::Off);
        timer.set(30 * MINUTE, start);
        assert!(timer.remaining(start).is_some());
        // Paused at the time set: the fade is its last seconds.
        assert_eq!(timer.remaining(start), Some(30 * MINUTE));
        assert_eq!(timer.tick(start + 10 * MINUTE, true), Tick::Waiting(20 * MINUTE - FADE));
        // The fade starts at full volume...
        let fade_start = start + 30 * MINUTE - FADE;
        assert_eq!(timer.tick(fade_start, true), Tick::Fade(1.0));
        // ...and falls a little at every tick, never jumping.
        let mut last = 1.0;
        for tenth in 1..100 {
            let Tick::Fade(gain) = timer.tick(fade_start + FADE * tenth / 100, true) else {
                panic!("still fading at {tenth}%");
            };
            assert!(gain < last && last - gain < 0.03, "{last} to {gain}");
            last = gain;
        }
        assert_eq!(timer.tick(start + 30 * MINUTE, true), Tick::Done);
        assert!(timer.remaining(start).is_none());
        assert_eq!(timer.tick(fade_start + FADE * 2, true), Tick::Off);
    }

    #[test]
    fn it_is_done_at_once_when_nothing_plays() {
        let start = Instant::now();
        let mut timer = SleepTimer::default();
        timer.set(MINUTE, start);
        assert_eq!(timer.tick(start + MINUTE, false), Tick::Done);
        // Paused by hand mid-fade: done too.
        timer.set(MINUTE, start);
        assert_eq!(timer.tick(start + MINUTE - FADE, true), Tick::Fade(1.0));
        assert_eq!(timer.tick(start + MINUTE - FADE / 2, false), Tick::Done);
    }

    #[test]
    fn it_goes_to_twelve_hours_at_most_and_zero_is_off() {
        let start = Instant::now();
        let mut timer = SleepTimer::default();
        timer.set(20 * 60 * MINUTE, start);
        assert_eq!(timer.remaining(start), Some(MAX));
        timer.set(Duration::ZERO, start);
        assert!(timer.remaining(start).is_none());
    }

    #[test]
    fn cancelling_says_whether_the_volume_needs_putting_back() {
        let start = Instant::now();
        let mut timer = SleepTimer::default();
        timer.set(MINUTE, start);
        assert!(!timer.cancel());
        assert_eq!(timer.tick(start + MINUTE, true), Tick::Off);
        timer.set(MINUTE, start);
        timer.tick(start + MINUTE - FADE, true);
        assert!(timer.cancel());
        assert!(timer.remaining(start).is_none());
    }

    #[test]
    fn setting_it_again_replaces_the_time() {
        let start = Instant::now();
        let mut timer = SleepTimer::default();
        timer.set(MINUTE, start);
        timer.set(2 * 60 * MINUTE, start);
        assert_eq!(timer.tick(start + MINUTE, true), Tick::Waiting(119 * MINUTE - FADE));
    }

    #[test]
    fn time_left_reads_to_the_minute_above() {
        assert_eq!(describe(Duration::from_secs(20)), "under a minute");
        assert_eq!(describe(MINUTE), "1 min");
        assert_eq!(describe(MINUTE + Duration::from_secs(1)), "2 min");
        assert_eq!(describe(41 * MINUTE + Duration::from_secs(30)), "42 min");
        assert_eq!(describe(60 * MINUTE), "1 h");
        assert_eq!(describe(102 * MINUTE), "1 h 42 min");
        assert_eq!(describe(MAX), "12 h");
    }
}
