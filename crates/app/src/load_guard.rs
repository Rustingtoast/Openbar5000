//! Dynamic performance adjustment: the visualizations and the turning
//! record draw at a frame rate the computer can spare, so Openbar5000 never
//! competes with a game or a demanding program for the GPU and the CPU --
//! on an 8th-generation laptop i5 with its integrated graphics as much as
//! on a gaming PC.
//!
//! It's a small state machine (`Tuner`) over three levels: no limit, 30 fps
//! and 15 fps (`LEVELS`). Each new sample of the system's load (see
//! `resources`, one every two seconds) is read as one of three things
//! (`Reading`):
//!
//! - **Strained**: the GPU at `GPU_BUSY` or more on average over the last
//!   `STRAIN_SAMPLES` samples (the one that matters most, as the GPU is
//!   what a game and the visualizations share), the CPU at `CPU_BUSY` or
//!   more, or less than `LOW_MEMORY` of memory free. It steps **down** a
//!   level, at most every `STEP_DOWN_AFTER`: quickly, a few seconds after
//!   the strain starts.
//! - **Spare** (room to spare): every one of the last `HEADROOM_SAMPLES`
//!   samples well below those limits (`GPU_SPARE`, `CPU_SPARE`,
//!   `MEMORY_SPARE`). Once that has held for a while (`STEP_UP_AFTER` at
//!   first), it steps **up** a level. A step up that strain undoes within
//!   `UNDONE_WITHIN` doubles the wait for the next one, up to
//!   `MAX_STEP_UP_AFTER`, so it doesn't keep trying while a game runs.
//! - **Steady**: in between. It stays where it is, and a wait for a step
//!   up starts over.
//!
//! The gap between the two sets of limits is the hysteresis: a load that
//! sits near one limit doesn't make the frame rate go up and down.
//!
//! It **starts** held at `LEVELS[START_LEVEL]` (30 fps, `Cause::Starting`)
//! and goes to the chosen frame rates only once the computer has shown it
//! has room to spare: while starting up, when the library loads and other
//! programs may be starting too, it asks for little. Where the load can't
//! be measured at all (no sampling thread), it starts with no limit, as it
//! could never step up. A figure that can't be told (no GPU reading, say)
//! counts neither way.
//!
//! It can be switched off (Preferences > Visualizations > Dynamic
//! performance adjustment): the chosen frame rates then hold whatever the
//! load. Switched back on, it starts over, as at start.

use crate::resources::{Sample, Usage};
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// The frame rate limit at each level: none, then lower and lower.
const LEVELS: [Option<u32>; 3] = [None, Some(30), Some(15)];
/// The level it starts at, until the computer shows it has room to spare.
const START_LEVEL: usize = 1;

/// GPU use (%) counting as strain.
const GPU_BUSY: f32 = 80.0;
/// CPU use (%) counting as strain.
const CPU_BUSY: f32 = 90.0;
/// Below this share of memory free (%), it's short of memory.
const LOW_MEMORY: f32 = 6.0;

/// GPU use (%) under which there's room to spare.
const GPU_SPARE: f32 = 50.0;
/// CPU use (%) under which there's room to spare.
const CPU_SPARE: f32 = 60.0;
/// Memory free (%) from which there's room to spare.
const MEMORY_SPARE: f32 = 10.0;

/// How many of the latest samples are averaged to tell strain: two, so a
/// moment's spike isn't strain, but real strain is seen within seconds.
const STRAIN_SAMPLES: usize = 2;
/// How many of the latest samples must all show room to spare.
const HEADROOM_SAMPLES: usize = 3;

/// Least time between a change and a step down.
const STEP_DOWN_AFTER: Duration = Duration::from_secs(4);
/// How long there has to be room to spare to step up, at first (see
/// `UNDONE_WITHIN`).
const STEP_UP_AFTER: Duration = Duration::from_secs(20);
/// The longest wait for a step up.
const MAX_STEP_UP_AFTER: Duration = Duration::from_secs(300);
/// A step down this soon after a step up undoes it: the next step up then
/// waits twice as long.
const UNDONE_WITHIN: Duration = Duration::from_secs(30);

/// What the latest samples say about the computer's load.
#[derive(Debug, Clone, PartialEq)]
enum Reading {
    /// At its limit, for these reasons (for the log).
    Strained(Vec<String>),
    /// In between: neither strained nor with room to spare.
    Steady,
    /// Well below its limits, in every one of the latest samples.
    Spare,
}

/// Why a frame rate limit is in force.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cause {
    /// Starting up, until the computer shows it has room to spare.
    Starting,
    /// The computer was at its limit.
    Busy,
}

/// The state machine itself: it takes in samples, with the time they were
/// taken, and says when the limit changes. It has no clock and reads no
/// system of its own, so the tests drive it with made-up samples and times.
#[derive(Debug)]
struct Tuner {
    /// The latest samples, newest last.
    samples: VecDeque<Sample>,
    /// An index into `LEVELS`.
    level: usize,
    /// Why the limit in force is (meaningless at level 0).
    cause: Cause,
    /// When the level last changed (or it started).
    last_change: Instant,
    /// Whether that change was a step up.
    stepped_up: bool,
    /// Since when there has been room to spare, without a break.
    spare_since: Option<Instant>,
    /// How long there now has to be room to spare to step up.
    spare_needed: Duration,
}

impl Tuner {
    /// Starting at `level`, at `now`.
    fn new(level: usize, now: Instant) -> Self {
        Self {
            samples: VecDeque::with_capacity(HEADROOM_SAMPLES),
            level,
            cause: Cause::Starting,
            last_change: now,
            stepped_up: false,
            spare_since: None,
            spare_needed: STEP_UP_AFTER,
        }
    }

    /// Takes in `sample`, taken at `now`; `Some(new limit)` when the frame
    /// rate limit changes (`None` inside: no limit any more).
    fn take(&mut self, sample: Sample, now: Instant) -> Option<Option<u32>> {
        if self.samples.len() == HEADROOM_SAMPLES {
            self.samples.pop_front();
        }
        self.samples.push_back(sample);
        let since_change = now.saturating_duration_since(self.last_change);
        match self.reading() {
            Reading::Strained(reasons) => {
                self.spare_since = None;
                if self.level + 1 < LEVELS.len() && since_change >= STEP_DOWN_AFTER {
                    if self.stepped_up && since_change < UNDONE_WITHIN {
                        self.spare_needed = (self.spare_needed * 2).min(MAX_STEP_UP_AFTER);
                    }
                    self.stepped_up = false;
                    self.cause = Cause::Busy;
                    tracing::warn!("the system is busy: {}", reasons.join(", "));
                    return Some(self.set_level(self.level + 1, now));
                }
            }
            Reading::Steady => self.spare_since = None,
            Reading::Spare => {
                let spare_for = now.saturating_duration_since(*self.spare_since.get_or_insert(now));
                if self.level > 0 && spare_for >= self.spare_needed {
                    // The next step up waits its own while.
                    self.spare_since = Some(now);
                    self.stepped_up = true;
                    return Some(self.set_level(self.level - 1, now));
                }
                if self.level == 0 && spare_for >= MAX_STEP_UP_AFTER {
                    // Long calm at full speed: the patience needed starts over.
                    self.spare_needed = STEP_UP_AFTER;
                }
            }
        }
        None
    }

    /// What the latest samples say.
    fn reading(&self) -> Reading {
        let strained = self.strain();
        if !strained.is_empty() {
            return Reading::Strained(strained);
        }
        let spare = |figure: Option<f32>, ok: fn(f32) -> bool| figure.is_none_or(ok);
        let all_spare = self.samples.len() == HEADROOM_SAMPLES
            && self.samples.iter().all(|s| {
                spare(s.gpu_busy, |gpu| gpu < GPU_SPARE)
                    && spare(s.cpu_busy, |cpu| cpu < CPU_SPARE)
                    && spare(s.memory_free, |free| free >= MEMORY_SPARE)
            });
        if all_spare {
            Reading::Spare
        } else {
            Reading::Steady
        }
    }

    /// What's at its limit, on average over the latest `STRAIN_SAMPLES`
    /// samples (none: nothing). A figure missing from any of them isn't
    /// weighed.
    fn strain(&self) -> Vec<String> {
        if self.samples.len() < STRAIN_SAMPLES {
            return Vec::new();
        }
        let latest = || self.samples.iter().skip(self.samples.len() - STRAIN_SAMPLES);
        let average = |figure: fn(&Sample) -> Option<f32>| {
            let known: Vec<f32> = latest().filter_map(figure).collect();
            (known.len() == STRAIN_SAMPLES).then(|| known.iter().sum::<f32>() / known.len() as f32)
        };
        let mut reasons = Vec::new();
        if let Some(gpu) = average(|s| s.gpu_busy).filter(|&gpu| gpu >= GPU_BUSY) {
            reasons.push(format!("GPU {gpu:.0}% busy"));
        }
        if let Some(cpu) = average(|s| s.cpu_busy).filter(|&cpu| cpu >= CPU_BUSY) {
            reasons.push(format!("CPU {cpu:.0}% busy"));
        }
        if let Some(free) = average(|s| s.memory_free).filter(|&free| free < LOW_MEMORY) {
            reasons.push(format!("only {free:.0}% of memory free"));
        }
        reasons
    }

    fn set_level(&mut self, level: usize, now: Instant) -> Option<u32> {
        let calmer = level < self.level;
        self.level = level;
        self.last_change = now;
        let limit = self.limit();
        match limit {
            // A step back up is no new strain: not a warning.
            Some(fps) if calmer => tracing::info!("the system has room to spare: drawing at {fps} fps for now"),
            Some(fps) => tracing::warn!("drawing at {fps} fps for now"),
            None => tracing::info!("the system has room to spare: drawing at the chosen frame rate"),
        }
        limit
    }

    /// The frame rate limit in force, if any.
    fn limit(&self) -> Option<u32> {
        LEVELS[self.level]
    }
}

/// The tuner, fed with the system's samples, for the event poll.
pub struct LoadGuard {
    usage: Option<Arc<Usage>>,
    /// Whether it adjusts at all.
    enabled: Cell<bool>,
    /// The number of the last sample taken in.
    seen: Cell<u64>,
    tuner: RefCell<Tuner>,
}

impl LoadGuard {
    /// Watching `usage` (sampled by `resources::start`), from `now`; with
    /// none, it never limits the frame rate.
    pub fn new(usage: Option<Arc<Usage>>, now: Instant) -> Self {
        let start = if usage.is_some() { START_LEVEL } else { 0 };
        Self { usage, enabled: Cell::new(true), seen: Cell::new(0), tuner: RefCell::new(Tuner::new(start, now)) }
    }

    /// Takes in a new sample if there is one; `Some(new limit)` when the
    /// frame rate limit changes (`None` inside: no limit any more).
    pub fn evaluate(&self, now: Instant) -> Option<Option<u32>> {
        if !self.enabled.get() {
            return None;
        }
        let usage = self.usage.as_ref()?;
        let (count, sample) = usage.latest();
        if count == 0 || count == self.seen.replace(count) {
            return None;
        }
        self.tuner.borrow_mut().take(sample, now)
    }

    /// Switches the adjustment on or off, at `now`: off, any limit in force
    /// is lifted at once; on, it starts over as at start. Whether the limit
    /// changed.
    pub fn set_enabled(&self, enabled: bool, now: Instant) -> bool {
        if self.enabled.replace(enabled) == enabled {
            return false;
        }
        let before = self.limit();
        let level = if enabled && self.usage.is_some() { START_LEVEL } else { 0 };
        *self.tuner.borrow_mut() = Tuner::new(level, now);
        if !enabled {
            tracing::info!("dynamic performance adjustment off: drawing at the chosen frame rate");
        }
        self.limit() != before
    }

    /// The frame rate limit in force, if any.
    pub fn limit(&self) -> Option<u32> {
        self.tuner.borrow().limit()
    }

    /// The frame rate limit in force and why, if any.
    pub fn hold(&self) -> Option<(u32, Cause)> {
        let tuner = self.tuner.borrow();
        tuner.limit().map(|fps| (fps, tuner.cause))
    }

    /// `fps` within the limit in force.
    pub fn capped(&self, fps: u32) -> u32 {
        self.limit().map_or(fps, |limit| fps.min(limit))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(gpu: f32, cpu: f32) -> Sample {
        Sample { gpu_busy: Some(gpu), cpu_busy: Some(cpu), memory_free: Some(50.0) }
    }

    const CALM: Sample = Sample { gpu_busy: Some(20.0), cpu_busy: Some(15.0), memory_free: Some(50.0) };
    const BUSY: Sample = Sample { gpu_busy: Some(95.0), cpu_busy: Some(15.0), memory_free: Some(50.0) };
    /// Between the two sets of limits: neither strain nor room to spare.
    const MIDDLING: Sample = Sample { gpu_busy: Some(65.0), cpu_busy: Some(15.0), memory_free: Some(50.0) };

    /// Feeds `count` of `s`, two seconds apart, from `now`; every change.
    fn feed(tuner: &mut Tuner, now: &mut Instant, s: Sample, count: usize) -> Vec<Option<u32>> {
        (0..count)
            .filter_map(|_| {
                *now += Duration::from_secs(2);
                tuner.take(s, *now)
            })
            .collect()
    }

    /// A tuner already at full speed (as after a calm start).
    fn at_full_speed(now: Instant) -> Tuner {
        Tuner::new(0, now)
    }

    #[test]
    fn it_starts_held_and_steps_up_only_after_sustained_room_to_spare() {
        let mut now = Instant::now();
        let mut tuner = Tuner::new(START_LEVEL, now);
        assert_eq!(tuner.limit(), Some(30));
        assert_eq!(tuner.cause, Cause::Starting);
        // Room to spare from the third sample (six seconds in), but not
        // for twenty seconds yet.
        assert_eq!(feed(&mut tuner, &mut now, CALM, 12), vec![]);
        // Then it steps up, once.
        assert_eq!(feed(&mut tuner, &mut now, CALM, 1), vec![None]);
        assert_eq!(feed(&mut tuner, &mut now, CALM, 100), vec![]);
    }

    #[test]
    fn a_middling_load_holds_the_start_level() {
        let mut now = Instant::now();
        let mut tuner = Tuner::new(START_LEVEL, now);
        assert_eq!(feed(&mut tuner, &mut now, MIDDLING, 200), vec![]);
        assert_eq!(tuner.limit(), Some(30));
    }

    #[test]
    fn a_break_in_the_room_to_spare_starts_the_wait_over() {
        let mut now = Instant::now();
        let mut tuner = Tuner::new(START_LEVEL, now);
        assert_eq!(feed(&mut tuner, &mut now, CALM, 10), vec![]);
        assert_eq!(feed(&mut tuner, &mut now, MIDDLING, 1), vec![]);
        // The middling sample stays among the latest three for two more;
        // then the whole wait runs again.
        assert_eq!(feed(&mut tuner, &mut now, CALM, 12), vec![]);
        assert_eq!(feed(&mut tuner, &mut now, CALM, 1), vec![None]);
    }

    #[test]
    fn strain_steps_down_within_seconds_a_level_at_a_time() {
        let mut now = Instant::now();
        let mut tuner = at_full_speed(now);
        // A moment's spike isn't strain.
        assert_eq!(feed(&mut tuner, &mut now, CALM, 3), vec![]);
        assert_eq!(feed(&mut tuner, &mut now, BUSY, 1), vec![]);
        // Two samples in a row are: down to 30, then to 15 four seconds later.
        assert_eq!(feed(&mut tuner, &mut now, BUSY, 1), vec![Some(30)]);
        assert_eq!(tuner.cause, Cause::Busy);
        assert_eq!(feed(&mut tuner, &mut now, BUSY, 2), vec![Some(15)]);
        // The lowest level holds.
        assert_eq!(feed(&mut tuner, &mut now, BUSY, 20), vec![]);
    }

    #[test]
    fn calm_again_steps_back_up_a_level_at_a_time() {
        let mut now = Instant::now();
        let mut tuner = at_full_speed(now);
        assert_eq!(feed(&mut tuner, &mut now, BUSY, 4), vec![Some(30), Some(15)]);
        assert_eq!(feed(&mut tuner, &mut now, CALM, 13), vec![Some(30)]);
        assert_eq!(feed(&mut tuner, &mut now, CALM, 11), vec![None]);
    }

    #[test]
    fn a_busy_cpu_counts_from_ninety_percent() {
        let mut now = Instant::now();
        let mut tuner = at_full_speed(now);
        assert_eq!(feed(&mut tuner, &mut now, sample(10.0, 85.0), 4), vec![]);
        // The average of the latest two (85, 95) is ninety.
        assert_eq!(feed(&mut tuner, &mut now, sample(10.0, 95.0), 1), vec![Some(30)]);
    }

    #[test]
    fn short_of_memory_is_strain() {
        let mut now = Instant::now();
        let mut tuner = at_full_speed(now);
        let short = Sample { memory_free: Some(3.0), ..CALM };
        assert_eq!(feed(&mut tuner, &mut now, short, 3), vec![Some(30)]);
    }

    #[test]
    fn unknown_figures_count_neither_way() {
        let mut now = Instant::now();
        let unknown = Sample { gpu_busy: None, cpu_busy: None, memory_free: None };
        // Nothing to tell: never strained, so it doesn't stay held.
        let mut tuner = Tuner::new(START_LEVEL, now);
        assert_eq!(feed(&mut tuner, &mut now, unknown, 13), vec![None]);
        // No GPU figure: the CPU still decides.
        let mut tuner = at_full_speed(now);
        let cpu_busy = Sample { gpu_busy: None, cpu_busy: Some(99.0), memory_free: Some(50.0) };
        assert_eq!(feed(&mut tuner, &mut now, cpu_busy, 3), vec![Some(30)]);
    }

    #[test]
    fn a_step_up_undone_at_once_makes_the_next_wait_longer() {
        let mut now = Instant::now();
        let mut tuner = at_full_speed(now);
        assert_eq!(feed(&mut tuner, &mut now, BUSY, 2), vec![Some(30)]);
        assert_eq!(feed(&mut tuner, &mut now, CALM, 13), vec![None]);
        // Busy again right away: back down, and now it waits twice as long.
        assert_eq!(feed(&mut tuner, &mut now, BUSY, 2), vec![Some(30)]);
        assert_eq!(feed(&mut tuner, &mut now, CALM, 13), vec![]);
        assert_eq!(feed(&mut tuner, &mut now, CALM, 10), vec![None]);
    }

    #[test]
    fn the_wait_grows_to_its_longest_and_long_calm_resets_it() {
        let mut now = Instant::now();
        let mut tuner = at_full_speed(now);
        for _ in 0..10 {
            assert_eq!(feed(&mut tuner, &mut now, BUSY, 2), vec![Some(30)]);
            let mut waited = 0;
            while feed(&mut tuner, &mut now, CALM, 1).is_empty() {
                waited += 1;
                assert!(waited < 1000, "never stepped up");
            }
        }
        assert_eq!(tuner.spare_needed, MAX_STEP_UP_AFTER);
        // Five minutes of calm at full speed: back to the first wait.
        assert_eq!(feed(&mut tuner, &mut now, CALM, 160), vec![]);
        assert_eq!(tuner.spare_needed, STEP_UP_AFTER);
    }

    #[test]
    fn without_measurements_it_never_limits() {
        let now = Instant::now();
        let guard = LoadGuard::new(None, now);
        assert_eq!(guard.limit(), None);
        assert_eq!(guard.evaluate(now + Duration::from_secs(60)), None);
        // Switched off and on again: still nothing to measure, no limit.
        assert!(!guard.set_enabled(false, now));
        assert!(!guard.set_enabled(true, now));
        assert_eq!(guard.capped(60), 60);
    }

    #[test]
    fn switched_off_it_lifts_the_limit_and_switched_on_starts_over() {
        let now = Instant::now();
        let guard = LoadGuard::new(Some(Arc::new(Usage::default())), now);
        assert_eq!(guard.hold(), Some((30, Cause::Starting)));
        assert_eq!(guard.capped(60), 30);
        assert_eq!(guard.capped(15), 15);
        // No sample yet: nothing changes.
        assert_eq!(guard.evaluate(now), None);
        // Off: the limit goes at once; off again changes nothing.
        assert!(guard.set_enabled(false, now));
        assert_eq!(guard.limit(), None);
        assert!(!guard.set_enabled(false, now));
        // On again: held at the start level, as at start.
        assert!(guard.set_enabled(true, now));
        assert_eq!(guard.hold(), Some((30, Cause::Starting)));
    }
}
