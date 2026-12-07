//! Dynamic performance adjustment: the visualizations and the turning
//! record draw at a frame rate the computer can spare, so Openbar5000 never
//! competes with a game or a demanding program for the GPU and the CPU --
//! on an 8th-generation laptop i5 with its integrated graphics as much as
//! on a gaming PC.
//!
//! It's a small state machine (`Tuner`) over how far below the chosen frame
//! rates it draws (`Hold`): not at all, one step down the ladder of rates
//! (`RUNGS`: 120, 60, 30, 15 -- so 120 fps becomes 60), or two (120 becomes
//! 30). One step at a time, each way, so a change never looks like a fault.
//! Each new sample of the system's load (see `resources`, one every two
//! seconds) is read as one of three things (`Reading`):
//!
//! - **Strained**: the GPU at `GPU_BUSY` or more on average over the last
//!   `STRAIN_SAMPLES` samples (the one that matters most, as the GPU is
//!   what a game and the visualizations share), the CPU at `CPU_BUSY` or
//!   more, or less than `LOW_MEMORY` of memory free. It steps **down** one
//!   step, a few seconds after the strain starts. Only **dire** strain --
//!   the GPU at `GPU_DIRE`, the CPU at `CPU_DIRE`, or under `DIRE_MEMORY`
//!   free -- takes it the second step down, at least `STEP_DOWN_AFTER`
//!   after the first: strain the first step relieves enough holds there.
//! - **Spare** (room to spare): every one of the last `HEADROOM_SAMPLES`
//!   samples well below the limits (`GPU_SPARE`, `CPU_SPARE`,
//!   `MEMORY_SPARE`). Once that has held for a while (`STEP_UP_AFTER` at
//!   first), it steps **up** one step. A step up that strain undoes within
//!   `UNDONE_WITHIN` doubles the wait for the next one, up to
//!   `MAX_STEP_UP_AFTER`, so it doesn't keep trying while a game runs.
//! - **Steady**: in between. It stays where it is, and a wait for a step
//!   up starts over.
//!
//! The gap between the two sets of limits is the hysteresis: a load that
//! sits near one limit doesn't make the frame rate go up and down.
//!
//! It **starts** held at `START_FPS` at most (`Hold::Starting`) and goes up
//! to the chosen frame rates, a step at a time, once the computer has shown
//! it has room to spare: while starting up, when the library loads and
//! other programs may be starting too, it asks for little. A step that
//! wouldn't change the chosen rates (60 fps is already one step above 30)
//! is skipped, so going up never waits for nothing. Where the load can't be
//! measured at all (no sampling thread), it starts with no limit, as it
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

/// The frame rates it steps down through, highest first. A rate between
/// two (45) steps to the one below it; the last is the floor.
const RUNGS: [u32; 4] = [120, 60, 30, 15];
/// The most it draws while starting up.
pub const START_FPS: u32 = 30;

/// GPU use (%) counting as strain: one step down.
const GPU_BUSY: f32 = 80.0;
/// CPU use (%) counting as strain.
const CPU_BUSY: f32 = 90.0;
/// Below this share of memory free (%), it's short of memory.
const LOW_MEMORY: f32 = 6.0;

/// GPU use (%) counting as dire: the second step down.
const GPU_DIRE: f32 = 95.0;
/// CPU use (%) counting as dire.
const CPU_DIRE: f32 = 97.0;
/// Below this share of memory free (%), it's dire.
const DIRE_MEMORY: f32 = 3.0;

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

/// `fps`, `steps` steps down `RUNGS`.
fn stepped(fps: u32, steps: u8) -> u32 {
    (0..steps).fold(fps, |fps, _| RUNGS.iter().copied().find(|&rung| rung < fps).unwrap_or(fps))
}

/// How far below the chosen frame rates it draws.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hold {
    /// Starting up: at most `START_FPS`, until there's room to spare.
    Starting,
    /// This many steps down `RUNGS` from the chosen rates: 0, 1 or 2.
    Steps(u8),
}

impl Hold {
    /// Not held at all: the chosen rates.
    const NONE: Self = Self::Steps(0);
    /// The furthest down it goes.
    const LOWEST: u8 = 2;

    /// What a chosen `fps` comes down to.
    pub fn apply(self, fps: u32) -> u32 {
        match self {
            Self::Starting => fps.min(START_FPS),
            Self::Steps(steps) => stepped(fps, steps),
        }
    }

    /// One step up, towards the chosen rates.
    fn up(self) -> Self {
        match self {
            Self::Starting => Self::Steps(Self::LOWEST - 1),
            Self::Steps(steps) => Self::Steps(steps.saturating_sub(1)),
        }
    }

    /// Whether `rates` come out the same under `self` and `other`.
    fn same_for(self, other: Self, rates: &[u32]) -> bool {
        rates.iter().all(|&fps| self.apply(fps) == other.apply(fps))
    }
}

/// Which way a change of [`Hold`] goes.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Direction {
    /// Towards the chosen rates: there's room to spare.
    Up,
    /// Further from them: the system is strained.
    Down,
}

/// What the latest samples say about the computer's load.
#[derive(Debug, Clone, PartialEq)]
enum Reading {
    /// At its limit, for these reasons (for the log); `dire` when far
    /// past it.
    Strained { reasons: Vec<String>, dire: bool },
    /// In between: neither strained nor with room to spare.
    Steady,
    /// Well below its limits, in every one of the latest samples.
    Spare,
}

/// Why the frame rates are held down.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cause {
    /// Starting up, until the computer shows it has room to spare.
    Starting,
    /// The computer was at its limit: one step down.
    Busy,
    /// The computer was far past its limit: two steps down.
    VeryBusy,
}

/// The state machine itself: it takes in samples, with the time they were
/// taken and the chosen frame rates, and says when the hold changes. It
/// has no clock and reads no system of its own, so the tests drive it with
/// made-up samples and times.
#[derive(Debug)]
struct Tuner {
    /// The latest samples, newest last.
    samples: VecDeque<Sample>,
    hold: Hold,
    /// When the hold last changed (or it started).
    last_change: Instant,
    /// Whether that change was a step up.
    stepped_up: bool,
    /// Since when there has been room to spare, without a break.
    spare_since: Option<Instant>,
    /// How long there now has to be room to spare to step up.
    spare_needed: Duration,
}

impl Tuner {
    /// Starting with `hold`, at `now`.
    fn new(hold: Hold, now: Instant) -> Self {
        Self {
            samples: VecDeque::with_capacity(HEADROOM_SAMPLES),
            hold,
            last_change: now,
            stepped_up: false,
            spare_since: None,
            spare_needed: STEP_UP_AFTER,
        }
    }

    /// Takes in `sample`, taken at `now`, with the chosen frame `rates`;
    /// whether the hold changed.
    fn take(&mut self, sample: Sample, now: Instant, rates: &[u32]) -> bool {
        if self.samples.len() == HEADROOM_SAMPLES {
            self.samples.pop_front();
        }
        self.samples.push_back(sample);
        let since_change = now.saturating_duration_since(self.last_change);
        match self.reading() {
            Reading::Strained { reasons, dire } => {
                self.spare_since = None;
                // One step down for strain; the second only when it's dire.
                let down = match self.hold {
                    Hold::Steps(0) => Some(Hold::Steps(1)),
                    Hold::Starting | Hold::Steps(1) if dire => Some(Hold::Steps(Hold::LOWEST)),
                    _ => None,
                };
                if let Some(down) = down.filter(|_| since_change >= STEP_DOWN_AFTER) {
                    if self.stepped_up && since_change < UNDONE_WITHIN {
                        self.spare_needed = (self.spare_needed * 2).min(MAX_STEP_UP_AFTER);
                    }
                    self.stepped_up = false;
                    tracing::warn!("the system is {}: {}", if dire { "very busy" } else { "busy" }, reasons.join(", "));
                    self.set_hold(down, Direction::Down, now, rates);
                    return true;
                }
            }
            Reading::Steady => self.spare_since = None,
            Reading::Spare => {
                let spare_for = now.saturating_duration_since(*self.spare_since.get_or_insert(now));
                if self.hold != Hold::NONE && spare_for >= self.spare_needed {
                    // A step that changes nothing for these rates isn't one.
                    let mut up = self.hold.up();
                    while up != Hold::NONE && up.same_for(self.hold, rates) {
                        up = up.up();
                    }
                    // The next step up waits its own while.
                    self.spare_since = Some(now);
                    self.stepped_up = true;
                    self.set_hold(up, Direction::Up, now, rates);
                    return true;
                }
                if self.hold == Hold::NONE && spare_for >= MAX_STEP_UP_AFTER {
                    // Long calm at full speed: the patience needed starts over.
                    self.spare_needed = STEP_UP_AFTER;
                }
            }
        }
        false
    }

    /// What the latest samples say.
    fn reading(&self) -> Reading {
        if let Some((reasons, dire)) = self.strain() {
            return Reading::Strained { reasons, dire };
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
    /// samples, and whether any of it is dire (`None`: nothing). A figure
    /// missing from any of them isn't weighed.
    fn strain(&self) -> Option<(Vec<String>, bool)> {
        if self.samples.len() < STRAIN_SAMPLES {
            return None;
        }
        let latest = || self.samples.iter().skip(self.samples.len() - STRAIN_SAMPLES);
        let average = |figure: fn(&Sample) -> Option<f32>| {
            let known: Vec<f32> = latest().filter_map(figure).collect();
            (known.len() == STRAIN_SAMPLES).then(|| known.iter().sum::<f32>() / known.len() as f32)
        };
        let mut reasons = Vec::new();
        let mut dire = false;
        if let Some(gpu) = average(|s| s.gpu_busy).filter(|&gpu| gpu >= GPU_BUSY) {
            reasons.push(format!("GPU {gpu:.0}% busy"));
            dire |= gpu >= GPU_DIRE;
        }
        if let Some(cpu) = average(|s| s.cpu_busy).filter(|&cpu| cpu >= CPU_BUSY) {
            reasons.push(format!("CPU {cpu:.0}% busy"));
            dire |= cpu >= CPU_DIRE;
        }
        if let Some(free) = average(|s| s.memory_free).filter(|&free| free < LOW_MEMORY) {
            reasons.push(format!("only {free:.0}% of memory free"));
            dire |= free < DIRE_MEMORY;
        }
        (!reasons.is_empty()).then_some((reasons, dire))
    }

    /// Holds the frame rates at `hold`: a step `direction` (from the caller,
    /// which knows: a step down from the start can still draw at the
    /// start's rate, so the holds alone can't tell).
    fn set_hold(&mut self, hold: Hold, direction: Direction, now: Instant, rates: &[u32]) {
        self.hold = hold;
        self.last_change = now;
        let shown = rates.iter().map(|&fps| format!("{} fps", hold.apply(fps))).collect::<Vec<_>>().join(" / ");
        match hold {
            Hold::NONE => tracing::info!("the system has room to spare: drawing at the chosen frame rates"),
            // A step back up is no new strain: not a warning.
            _ if direction == Direction::Up => tracing::info!("the system has room to spare: drawing at {shown} for now"),
            _ => tracing::warn!("drawing at {shown} for now"),
        }
    }

    /// Why the frame rates are held down, if they are.
    fn cause(&self) -> Option<Cause> {
        match self.hold {
            Hold::Starting => Some(Cause::Starting),
            Hold::Steps(0) => None,
            Hold::Steps(1) => Some(Cause::Busy),
            Hold::Steps(_) => Some(Cause::VeryBusy),
        }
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
    /// none, it never holds the frame rates down.
    pub fn new(usage: Option<Arc<Usage>>, now: Instant) -> Self {
        let start = if usage.is_some() { Hold::Starting } else { Hold::NONE };
        Self { usage, enabled: Cell::new(true), seen: Cell::new(0), tuner: RefCell::new(Tuner::new(start, now)) }
    }

    /// Takes in a new sample if there is one, with the chosen frame `rates`;
    /// whether the hold changed.
    pub fn evaluate(&self, now: Instant, rates: &[u32]) -> bool {
        if !self.enabled.get() {
            return false;
        }
        let Some(usage) = self.usage.as_ref() else { return false };
        let (count, sample) = usage.latest();
        if count == 0 || count == self.seen.replace(count) {
            return false;
        }
        self.tuner.borrow_mut().take(sample, now, rates)
    }

    /// Switches the adjustment on or off, at `now`: off, any hold is lifted
    /// at once; on, it starts over as at start. Whether the hold changed.
    pub fn set_enabled(&self, enabled: bool, now: Instant) -> bool {
        if self.enabled.replace(enabled) == enabled {
            return false;
        }
        let before = self.tuner.borrow().hold;
        let hold = if enabled && self.usage.is_some() { Hold::Starting } else { Hold::NONE };
        *self.tuner.borrow_mut() = Tuner::new(hold, now);
        if !enabled {
            tracing::info!("dynamic performance adjustment off: drawing at the chosen frame rates");
        }
        hold != before
    }

    /// Why the frame rates are held down, if they are.
    pub fn hold(&self) -> Option<Cause> {
        self.tuner.borrow().cause()
    }

    /// What a chosen `fps` comes down to under the hold in force.
    pub fn capped(&self, fps: u32) -> u32 {
        self.tuner.borrow().hold.apply(fps)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(gpu: f32, cpu: f32) -> Sample {
        Sample { gpu_busy: Some(gpu), cpu_busy: Some(cpu), memory_free: Some(50.0) }
    }

    const CALM: Sample = Sample { gpu_busy: Some(20.0), cpu_busy: Some(15.0), memory_free: Some(50.0) };
    /// At its limit, not past it: one step down.
    const BUSY: Sample = Sample { gpu_busy: Some(85.0), cpu_busy: Some(15.0), memory_free: Some(50.0) };
    /// Almost all of the GPU: two steps down.
    const DIRE: Sample = Sample { gpu_busy: Some(99.0), cpu_busy: Some(15.0), memory_free: Some(50.0) };
    /// Between the two sets of limits: neither strain nor room to spare.
    const MIDDLING: Sample = Sample { gpu_busy: Some(65.0), cpu_busy: Some(15.0), memory_free: Some(50.0) };

    /// High Quality's rates: the spectrum and the vinyl at 120 fps.
    const HIGH: &[u32] = &[120, 120];
    /// Normal's: the spectrum at 60, the vinyl at 45.
    const NORMAL: &[u32] = &[60, 45];

    /// Feeds `count` of `s`, two seconds apart, from `now`, with the chosen
    /// `rates`; what the rates come to at each change.
    fn feed(tuner: &mut Tuner, now: &mut Instant, s: Sample, count: usize, rates: &[u32]) -> Vec<Vec<u32>> {
        (0..count)
            .filter_map(|_| {
                *now += Duration::from_secs(2);
                tuner.take(s, *now, rates).then(|| rates.iter().map(|&fps| tuner.hold.apply(fps)).collect())
            })
            .collect()
    }

    /// A tuner already at full speed (as after a calm start).
    fn at_full_speed(now: Instant) -> Tuner {
        Tuner::new(Hold::NONE, now)
    }

    #[test]
    fn the_ladder_halves_down_to_fifteen() {
        assert_eq!(stepped(120, 1), 60);
        assert_eq!(stepped(120, 2), 30);
        assert_eq!(stepped(60, 1), 30);
        assert_eq!(stepped(60, 2), 15);
        // Between two rungs: the one below.
        assert_eq!(stepped(45, 1), 30);
        assert_eq!(stepped(30, 1), 15);
        // Fifteen is the floor.
        assert_eq!(stepped(15, 2), 15);
        assert_eq!(stepped(90, 0), 90);
    }

    #[test]
    fn it_starts_held_and_steps_up_a_step_at_a_time_after_sustained_room_to_spare() {
        let mut now = Instant::now();
        let mut tuner = Tuner::new(Hold::Starting, now);
        assert_eq!(tuner.cause(), Some(Cause::Starting));
        assert_eq!(tuner.hold.apply(120), 30);
        // Room to spare from the third sample (six seconds in), but not
        // for twenty seconds yet.
        assert_eq!(feed(&mut tuner, &mut now, CALM, 12, HIGH), Vec::<Vec<u32>>::new());
        // Then up a step: 30 to 60, not straight to 120.
        assert_eq!(feed(&mut tuner, &mut now, CALM, 1, HIGH), vec![vec![60, 60]]);
        assert_eq!(feed(&mut tuner, &mut now, CALM, 10, HIGH), vec![vec![120, 120]]);
        assert_eq!(tuner.cause(), None);
        assert_eq!(feed(&mut tuner, &mut now, CALM, 100, HIGH), Vec::<Vec<u32>>::new());
    }

    #[test]
    fn a_step_up_that_changes_nothing_is_skipped() {
        // Normal's rates are already one step above the start's 30: from
        // there, the first step up is straight to them.
        let mut now = Instant::now();
        let mut tuner = Tuner::new(Hold::Starting, now);
        assert_eq!(feed(&mut tuner, &mut now, CALM, 13, NORMAL), vec![vec![60, 45]]);
        assert_eq!(tuner.hold, Hold::NONE);
    }

    #[test]
    fn a_middling_load_holds_the_start() {
        let mut now = Instant::now();
        let mut tuner = Tuner::new(Hold::Starting, now);
        assert_eq!(feed(&mut tuner, &mut now, MIDDLING, 200, HIGH), Vec::<Vec<u32>>::new());
        assert_eq!(tuner.hold, Hold::Starting);
    }

    #[test]
    fn a_break_in_the_room_to_spare_starts_the_wait_over() {
        let mut now = Instant::now();
        let mut tuner = Tuner::new(Hold::Starting, now);
        assert_eq!(feed(&mut tuner, &mut now, CALM, 10, HIGH), Vec::<Vec<u32>>::new());
        assert_eq!(feed(&mut tuner, &mut now, MIDDLING, 1, HIGH), Vec::<Vec<u32>>::new());
        // The middling sample stays among the latest three for two more;
        // then the whole wait runs again.
        assert_eq!(feed(&mut tuner, &mut now, CALM, 12, HIGH), Vec::<Vec<u32>>::new());
        assert_eq!(feed(&mut tuner, &mut now, CALM, 1, HIGH), vec![vec![60, 60]]);
    }

    #[test]
    fn busy_steps_down_once_and_holds_there() {
        let mut now = Instant::now();
        let mut tuner = at_full_speed(now);
        // A moment's spike isn't strain.
        assert_eq!(feed(&mut tuner, &mut now, CALM, 3, HIGH), Vec::<Vec<u32>>::new());
        assert_eq!(feed(&mut tuner, &mut now, BUSY, 1, HIGH), Vec::<Vec<u32>>::new());
        // Two samples in a row are: 120 down to 60.
        assert_eq!(feed(&mut tuner, &mut now, BUSY, 1, HIGH), vec![vec![60, 60]]);
        assert_eq!(tuner.cause(), Some(Cause::Busy));
        // Busy, not dire: it stays at 60.
        assert_eq!(feed(&mut tuner, &mut now, BUSY, 30, HIGH), Vec::<Vec<u32>>::new());
    }

    #[test]
    fn dire_takes_the_second_step_a_few_seconds_after_the_first() {
        let mut now = Instant::now();
        let mut tuner = at_full_speed(now);
        // Even dire from the start: first one step...
        assert_eq!(feed(&mut tuner, &mut now, DIRE, 2, HIGH), vec![vec![60, 60]]);
        // ...then, four seconds on, the second: 30.
        assert_eq!(feed(&mut tuner, &mut now, DIRE, 2, HIGH), vec![vec![30, 30]]);
        assert_eq!(tuner.cause(), Some(Cause::VeryBusy));
        // That's as far as it goes.
        assert_eq!(feed(&mut tuner, &mut now, DIRE, 30, HIGH), Vec::<Vec<u32>>::new());
        // Normal's rates, two steps down: 15 for both.
        assert_eq!(tuner.hold.apply(60), 15);
        assert_eq!(tuner.hold.apply(45), 15);
    }

    #[test]
    fn calm_again_steps_back_up_a_step_at_a_time() {
        let mut now = Instant::now();
        let mut tuner = at_full_speed(now);
        assert_eq!(feed(&mut tuner, &mut now, DIRE, 4, HIGH), vec![vec![60, 60], vec![30, 30]]);
        assert_eq!(feed(&mut tuner, &mut now, CALM, 13, HIGH), vec![vec![60, 60]]);
        assert_eq!(feed(&mut tuner, &mut now, CALM, 11, HIGH), vec![vec![120, 120]]);
    }

    #[test]
    fn dire_while_starting_goes_to_the_lowest_step() {
        let mut now = Instant::now();
        let mut tuner = Tuner::new(Hold::Starting, now);
        // Merely busy: the start's hold is already low enough.
        assert_eq!(feed(&mut tuner, &mut now, BUSY, 10, NORMAL), Vec::<Vec<u32>>::new());
        assert_eq!(feed(&mut tuner, &mut now, DIRE, 2, NORMAL), vec![vec![15, 15]]);
    }

    #[test]
    fn a_busy_cpu_counts_from_ninety_percent_and_is_dire_from_ninety_seven() {
        let mut now = Instant::now();
        let mut tuner = at_full_speed(now);
        assert_eq!(feed(&mut tuner, &mut now, sample(10.0, 85.0), 4, HIGH), Vec::<Vec<u32>>::new());
        // The average of the latest two (85, 95) is ninety.
        assert_eq!(feed(&mut tuner, &mut now, sample(10.0, 95.0), 1, HIGH), vec![vec![60, 60]]);
        assert_eq!(feed(&mut tuner, &mut now, sample(10.0, 95.0), 10, HIGH), Vec::<Vec<u32>>::new());
        assert_eq!(feed(&mut tuner, &mut now, sample(10.0, 99.0), 2, HIGH), vec![vec![30, 30]]);
    }

    #[test]
    fn short_of_memory_is_strain_and_almost_none_is_dire() {
        let mut now = Instant::now();
        let mut tuner = at_full_speed(now);
        let short = Sample { memory_free: Some(5.0), ..CALM };
        assert_eq!(feed(&mut tuner, &mut now, short, 10, HIGH), vec![vec![60, 60]]);
        let shorter = Sample { memory_free: Some(2.0), ..CALM };
        assert_eq!(feed(&mut tuner, &mut now, shorter, 2, HIGH), vec![vec![30, 30]]);
    }

    #[test]
    fn unknown_figures_count_neither_way() {
        let mut now = Instant::now();
        let unknown = Sample { gpu_busy: None, cpu_busy: None, memory_free: None };
        // Nothing to tell: never strained, so it doesn't stay held.
        let mut tuner = Tuner::new(Hold::Starting, now);
        assert_eq!(feed(&mut tuner, &mut now, unknown, 13, NORMAL), vec![vec![60, 45]]);
        // No GPU figure: the CPU still decides.
        let mut tuner = at_full_speed(now);
        let cpu_busy = Sample { gpu_busy: None, cpu_busy: Some(93.0), memory_free: Some(50.0) };
        assert_eq!(feed(&mut tuner, &mut now, cpu_busy, 3, HIGH), vec![vec![60, 60]]);
    }

    #[test]
    fn a_step_up_undone_at_once_makes_the_next_wait_longer() {
        let mut now = Instant::now();
        let mut tuner = at_full_speed(now);
        assert_eq!(feed(&mut tuner, &mut now, BUSY, 2, HIGH), vec![vec![60, 60]]);
        assert_eq!(feed(&mut tuner, &mut now, CALM, 13, HIGH), vec![vec![120, 120]]);
        // Busy again right away: back down, and now it waits twice as long.
        assert_eq!(feed(&mut tuner, &mut now, BUSY, 2, HIGH), vec![vec![60, 60]]);
        assert_eq!(feed(&mut tuner, &mut now, CALM, 13, HIGH), Vec::<Vec<u32>>::new());
        assert_eq!(feed(&mut tuner, &mut now, CALM, 10, HIGH), vec![vec![120, 120]]);
    }

    #[test]
    fn the_wait_grows_to_its_longest_and_long_calm_resets_it() {
        let mut now = Instant::now();
        let mut tuner = at_full_speed(now);
        for _ in 0..10 {
            assert_eq!(feed(&mut tuner, &mut now, BUSY, 2, HIGH), vec![vec![60, 60]]);
            let mut waited = 0;
            while feed(&mut tuner, &mut now, CALM, 1, HIGH).is_empty() {
                waited += 1;
                assert!(waited < 1000, "never stepped up");
            }
        }
        assert_eq!(tuner.spare_needed, MAX_STEP_UP_AFTER);
        // Five minutes of calm at full speed: back to the first wait.
        assert_eq!(feed(&mut tuner, &mut now, CALM, 160, HIGH), Vec::<Vec<u32>>::new());
        assert_eq!(tuner.spare_needed, STEP_UP_AFTER);
    }

    #[test]
    fn without_measurements_it_never_holds_anything_down() {
        let now = Instant::now();
        let guard = LoadGuard::new(None, now);
        assert_eq!(guard.hold(), None);
        assert!(!guard.evaluate(now + Duration::from_secs(60), HIGH));
        // Switched off and on again: still nothing to measure, no hold.
        assert!(!guard.set_enabled(false, now));
        assert!(!guard.set_enabled(true, now));
        assert_eq!(guard.capped(120), 120);
    }

    #[test]
    fn switched_off_it_lifts_the_hold_and_switched_on_starts_over() {
        let now = Instant::now();
        let guard = LoadGuard::new(Some(Arc::new(Usage::default())), now);
        assert_eq!(guard.hold(), Some(Cause::Starting));
        assert_eq!(guard.capped(60), 30);
        assert_eq!(guard.capped(15), 15);
        // No sample yet: nothing changes.
        assert!(!guard.evaluate(now, HIGH));
        // Off: the hold goes at once; off again changes nothing.
        assert!(guard.set_enabled(false, now));
        assert_eq!(guard.hold(), None);
        assert_eq!(guard.capped(120), 120);
        assert!(!guard.set_enabled(false, now));
        // On again: held as at start.
        assert!(guard.set_enabled(true, now));
        assert_eq!(guard.hold(), Some(Cause::Starting));
    }
}
