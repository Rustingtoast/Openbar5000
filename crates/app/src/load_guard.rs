//! Dynamic performance adjustment: the visualizations and the turning
//! record draw at a frame rate the computer can spare, so Openbar5000 never
//! competes with a game or a demanding program for the GPU and the CPU --
//! on a thin laptop with integrated graphics and a 60 Hz screen (the
//! weakest it's tuned on) as much as on a gaming PC.
//!
//! Two things bring the chosen frame rates down:
//!
//! - **The screen.** No rate goes above the screen's refresh rate (`top`):
//!   frames past it are never shown, only paid for. The record's "every
//!   frame" (120) stays that, as it follows the screen's own clock.
//! - **The load**, through a small state machine (`Tuner`) over how far
//!   below those rates it draws (`Hold`): a number of steps down a ladder of
//!   rates (`RUNGS`: 120, 90, 60, 45, 30, 20, 15), each about a quarter to a
//!   third slower than the one above, so a change is gentle rather than a
//!   halving. One step at a time, each way, a few seconds apart.
//!
//! Each new sample of the system's load (see `resources`, one every two
//! seconds) is read as one of three things (`Reading`):
//!
//! - **Strained**: the GPU at `GPU_BUSY` or more on average over the last
//!   `STRAIN_SAMPLES` samples (the one that matters most, as the GPU is
//!   what a game and the visualizations share), the CPU at `CPU_BUSY` or
//!   more, or less than `LOW_MEMORY` of memory free. It steps **down** one
//!   rung every `STEP_DOWN_AFTER` for as long as the strain lasts, so it
//!   gives back only as much as it takes, but no further than `BUSY_FLOOR`.
//!   Only **dire** strain -- the GPU at `GPU_DIRE`, the CPU at `CPU_DIRE`,
//!   or under `DIRE_MEMORY` free -- steps faster (`DIRE_STEP_DOWN_AFTER`)
//!   and on below that floor, down to the last rung.
//! - **Spare** (room to spare): every one of the last `HEADROOM_SAMPLES`
//!   samples well below the limits (`GPU_SPARE`, `CPU_SPARE`,
//!   `MEMORY_SPARE`). Once that has held for a while (`STEP_UP_AFTER` at
//!   first), it steps **up** one rung, and the next waits as long again. A
//!   step up that strain undoes within `UNDONE_WITHIN` doubles the wait for
//!   the next one, up to `MAX_STEP_UP_AFTER`, so it doesn't keep trying
//!   while a game runs.
//! - **Steady**: in between. It stays where it is, and a wait for a step
//!   up starts over.
//!
//! The gap between the two sets of limits is the hysteresis: a load that
//! sits near one limit doesn't make the frame rate go up and down.
//!
//! It **starts** held at `START_FPS` at most (`Hold::Starting`) and goes up
//! to the chosen frame rates, a rung at a time, once the computer has shown
//! it has room to spare: while starting up, when the library loads and
//! other programs may be starting too, it asks for little. A step that
//! wouldn't change the rates (with Normal's 60 and 45, 120 and 90 are the
//! same) is skipped, so going up never waits for nothing, and a hold that
//! changes nothing (starting at 60 on a 60 Hz screen) isn't one. Where the
//! load can't be measured at all (no sampling thread), it starts with no
//! hold, as it could never step up. A figure that can't be told (no GPU
//! reading, say) counts neither way.
//!
//! The adjustment to the load can be switched off (Preferences >
//! Visualizations > Dynamic performance adjustment): the chosen frame rates
//! then hold whatever the load (still no faster than the screen). Switched
//! back on, it starts over, as at start.

use crate::resources::{Sample, Usage};
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// The frame rates it steps down through, highest first. A rate between
/// two (75) steps to the one below it; the last is the floor.
const RUNGS: [u32; 7] = [120, 90, 60, 45, 30, 20, 15];
/// The most it draws while starting up: what a 60 Hz screen shows.
pub const START_FPS: u32 = 60;
/// Strain short of dire doesn't take a rate below this (or below its own
/// chosen rate, if that's lower).
const BUSY_FLOOR: u32 = 30;
/// The rate the record's "every frame the screen shows" is chosen as.
const DISPLAY_RATE: u32 = 120;
/// A refresh rate below this isn't believed (a screen reporting 1 Hz):
/// no cap from it.
const LEAST_REFRESH: u32 = 24;

/// GPU use (%) counting as strain.
const GPU_BUSY: f32 = 80.0;
/// CPU use (%) counting as strain.
const CPU_BUSY: f32 = 90.0;
/// Below this share of memory free (%), it's short of memory.
const LOW_MEMORY: f32 = 6.0;

/// GPU use (%) counting as dire: past the busy floor, and faster.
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

/// Least time between a change and a step down: two samples, so the one
/// after a step has seen the new rate before the next is weighed.
const STEP_DOWN_AFTER: Duration = Duration::from_secs(4);
/// The same, when the strain is dire: every sample.
const DIRE_STEP_DOWN_AFTER: Duration = Duration::from_secs(2);
/// How long there has to be room to spare for each step up, at first
/// (see `UNDONE_WITHIN`).
const STEP_UP_AFTER: Duration = Duration::from_secs(12);
/// The longest wait for a step up.
const MAX_STEP_UP_AFTER: Duration = Duration::from_secs(300);
/// A step down this soon after a step up undoes it: the next step up then
/// waits twice as long.
const UNDONE_WITHIN: Duration = Duration::from_secs(30);

/// `fps`, `steps` rungs down `RUNGS`.
fn stepped(fps: u32, steps: u8) -> u32 {
    (0..steps).fold(fps, |fps, _| RUNGS.iter().copied().find(|&rung| rung < fps).unwrap_or(fps))
}

/// How far below the chosen frame rates it draws.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hold {
    /// Starting up: at most `START_FPS`, until there's room to spare.
    Starting,
    /// This many rungs down `RUNGS` from the chosen rates.
    Steps(u8),
}

impl Hold {
    /// Not held at all: the chosen rates.
    const NONE: Self = Self::Steps(0);
    /// The furthest down it goes: enough for 120 to reach the last rung.
    const LOWEST: u8 = (RUNGS.len() - 1) as u8;

    /// What a chosen `fps` comes down to.
    pub fn apply(self, fps: u32) -> u32 {
        match self {
            Self::Starting => fps.min(START_FPS),
            Self::Steps(steps) => stepped(fps, steps),
        }
    }

    /// Whether `rates` come out the same under `self` and `other`.
    fn same_for(self, other: Self, rates: &[u32]) -> bool {
        rates.iter().all(|&fps| self.apply(fps) == other.apply(fps))
    }

    /// The nearest hold `direction` of this one for `rates`: every rate at
    /// least as high (going up) or as low (going down), one of them not
    /// the same. Going down, none takes a rate below `floor` (or its own
    /// chosen rate, if that's lower). `None`: there's none.
    fn next(self, direction: Direction, rates: &[u32], floor: u32) -> Option<Self> {
        let now: Vec<u32> = rates.iter().map(|&fps| self.apply(fps)).collect();
        let beyond = |hold: Self| {
            let then = rates.iter().map(|&fps| hold.apply(fps));
            let mut changed = false;
            for (then, &now) in then.zip(&now) {
                let ok = match direction {
                    Direction::Up => then >= now,
                    Direction::Down => then <= now,
                };
                if !ok {
                    return false;
                }
                changed |= then != now;
            }
            changed
        };
        let above_floor = |hold: Self| rates.iter().all(|&fps| hold.apply(fps) >= fps.min(floor));
        // Fewer steps is higher: the nearest above is found from the
        // bottom, the nearest below from the top.
        let mut candidates = (0..=Self::LOWEST).map(Self::Steps);
        match direction {
            Direction::Up => candidates.rev().find(|&hold| beyond(hold)),
            Direction::Down => candidates.find(|&hold| beyond(hold)).filter(|&hold| above_floor(hold)),
        }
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
    /// The computer was at its limit: down to `BUSY_FLOOR` at most.
    Busy,
    /// The computer was far past its limit: below that.
    VeryBusy,
}

/// The state machine itself: it takes in samples, with the time they were
/// taken and the frame rates to hold down, and says when the hold changes.
/// It has no clock and reads no system of its own, so the tests drive it
/// with made-up samples and times.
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

    /// Takes in `sample`, taken at `now`, with the frame `rates` to hold
    /// down; whether the rates they come to changed.
    fn take(&mut self, sample: Sample, now: Instant, rates: &[u32]) -> bool {
        if self.samples.len() == HEADROOM_SAMPLES {
            self.samples.pop_front();
        }
        self.samples.push_back(sample);
        // A hold that changes nothing for these rates (starting at 60 on a
        // 60 Hz screen) isn't one: it would only wait to step up to them.
        if self.hold != Hold::NONE && self.hold.same_for(Hold::NONE, rates) {
            self.hold = Hold::NONE;
        }
        let since_change = now.saturating_duration_since(self.last_change);
        match self.reading() {
            Reading::Strained { reasons, dire } => {
                self.spare_since = None;
                let (wait, floor) = if dire { (DIRE_STEP_DOWN_AFTER, 0) } else { (STEP_DOWN_AFTER, BUSY_FLOOR) };
                let down = self.hold.next(Direction::Down, rates, floor).filter(|_| since_change >= wait);
                if let Some(down) = down {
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
                if spare_for >= self.spare_needed {
                    if let Some(up) = self.hold.next(Direction::Up, rates, 0) {
                        // The next step up waits its own while.
                        self.spare_since = Some(now);
                        self.stepped_up = true;
                        self.set_hold(up, Direction::Up, now, rates);
                        return true;
                    }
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
        if hold.same_for(Hold::NONE, rates) {
            tracing::info!("the system has room to spare: drawing at the chosen frame rates");
        } else if direction == Direction::Up {
            // A step back up is no new strain: not a warning.
            tracing::info!("the system has room to spare: drawing at {shown} for now");
        } else {
            tracing::warn!("drawing at {shown} for now");
        }
    }

    /// Why `rates` are held down, if they are.
    fn cause(&self, rates: &[u32]) -> Option<Cause> {
        if self.hold.same_for(Hold::NONE, rates) {
            return None;
        }
        match self.hold {
            Hold::Starting => Some(Cause::Starting),
            Hold::Steps(_) if rates.iter().any(|&fps| self.hold.apply(fps) < fps.min(BUSY_FLOOR)) => Some(Cause::VeryBusy),
            Hold::Steps(_) => Some(Cause::Busy),
        }
    }
}

/// The screen's refresh rate in whole frames a second, from winit's
/// millihertz (59.94 Hz is 60); `None` for none, or one not to believe.
pub fn refresh_rate(millihertz: Option<u32>) -> Option<u32> {
    let hz = millihertz?.saturating_add(500) / 1000;
    (hz >= LEAST_REFRESH).then_some(hz)
}

/// The tuner, fed with the system's samples, for the event poll.
pub struct LoadGuard {
    usage: Option<Arc<Usage>>,
    /// Whether it adjusts to the load at all.
    enabled: Cell<bool>,
    /// The number of the last sample taken in.
    seen: Cell<u64>,
    /// The screen's refresh rate, where it's known: no rate goes above it.
    refresh: Cell<Option<u32>>,
    tuner: RefCell<Tuner>,
}

impl LoadGuard {
    /// Watching `usage` (sampled by `resources::start`), from `now`; with
    /// none, it never holds the frame rates down for the load.
    pub fn new(usage: Option<Arc<Usage>>, now: Instant) -> Self {
        let start = if usage.is_some() { Hold::Starting } else { Hold::NONE };
        Self {
            usage,
            enabled: Cell::new(true),
            seen: Cell::new(0),
            refresh: Cell::new(None),
            tuner: RefCell::new(Tuner::new(start, now)),
        }
    }

    /// A chosen `fps`, no faster than the screen.
    fn top(&self, fps: u32) -> u32 {
        self.refresh.get().map_or(fps, |hz| fps.min(hz))
    }

    /// The chosen `rates`, no faster than the screen.
    fn tops(&self, rates: &[u32]) -> Vec<u32> {
        rates.iter().map(|&fps| self.top(fps)).collect()
    }

    /// Sets the screen's refresh rate (see [`refresh_rate`]); whether it
    /// changed.
    pub fn set_refresh(&self, hz: Option<u32>) -> bool {
        self.refresh.replace(hz) != hz
    }

    /// Takes in a new sample if there is one, with the chosen frame `rates`,
    /// asking `refresh` for the screen's refresh rate when there is; whether
    /// what the rates come to changed.
    pub fn evaluate(&self, now: Instant, rates: &[u32], refresh: impl FnOnce() -> Option<u32>) -> bool {
        let Some(usage) = self.usage.as_ref() else { return false };
        let (count, sample) = usage.latest();
        if count == 0 || count == self.seen.replace(count) {
            return false;
        }
        // Read with each sample, not each frame: the window may have moved
        // to another screen.
        let moved = self.set_refresh(refresh());
        if !self.enabled.get() {
            return moved;
        }
        let rates = self.tops(rates);
        self.tuner.borrow_mut().take(sample, now, &rates) || moved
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

    /// Why the chosen `rates` are held down, if they are (not counting the
    /// screen's limit, which never changes what's seen).
    pub fn hold(&self, rates: &[u32]) -> Option<Cause> {
        self.tuner.borrow().cause(&self.tops(rates))
    }

    /// What a chosen `fps` comes down to, now.
    pub fn capped(&self, fps: u32) -> u32 {
        self.tuner.borrow().hold.apply(self.top(fps))
    }

    /// What the record's chosen `fps` comes down to, now: as `capped`, but
    /// "every frame" (`DISPLAY_RATE`) stays that while nothing holds it
    /// below the screen's rate, as it follows the screen's own clock.
    pub fn capped_vinyl(&self, fps: u32) -> u32 {
        let capped = self.capped(fps);
        if fps >= DISPLAY_RATE && capped == self.top(fps) {
            fps
        } else {
            capped
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(gpu: f32, cpu: f32) -> Sample {
        Sample { gpu_busy: Some(gpu), cpu_busy: Some(cpu), memory_free: Some(50.0) }
    }

    const CALM: Sample = Sample { gpu_busy: Some(20.0), cpu_busy: Some(15.0), memory_free: Some(50.0) };
    /// At its limit, not past it.
    const BUSY: Sample = Sample { gpu_busy: Some(85.0), cpu_busy: Some(15.0), memory_free: Some(50.0) };
    /// Almost all of the GPU.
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

    /// The rates at each change, for one rate per change.
    fn single(changes: Vec<Vec<u32>>) -> Vec<u32> {
        changes.into_iter().map(|rates| rates[0]).collect()
    }

    /// A tuner already at full speed (as after a calm start).
    fn at_full_speed(now: Instant) -> Tuner {
        Tuner::new(Hold::NONE, now)
    }

    #[test]
    fn the_ladder_comes_down_a_quarter_or_a_third_at_a_time() {
        assert_eq!(stepped(120, 1), 90);
        assert_eq!(stepped(120, 2), 60);
        assert_eq!(stepped(120, 4), 30);
        assert_eq!(stepped(60, 1), 45);
        assert_eq!(stepped(45, 1), 30);
        assert_eq!(stepped(30, 1), 20);
        // Between two rungs: the one below.
        assert_eq!(stepped(75, 1), 60);
        // Fifteen is the floor, and the lowest hold reaches it from 120.
        assert_eq!(stepped(15, 2), 15);
        assert_eq!(stepped(120, Hold::LOWEST), 15);
        assert_eq!(stepped(90, 0), 90);
        // No step is more than a third.
        for pair in RUNGS.windows(2) {
            assert!(pair[1] * 3 >= pair[0] * 2, "{pair:?}");
        }
    }

    #[test]
    fn it_starts_held_and_steps_up_a_rung_at_a_time_after_sustained_room_to_spare() {
        let mut now = Instant::now();
        let mut tuner = Tuner::new(Hold::Starting, now);
        assert_eq!(tuner.cause(HIGH), Some(Cause::Starting));
        assert_eq!(tuner.hold.apply(120), 60);
        // Room to spare from the third sample (six seconds in), but not
        // for twelve seconds yet.
        assert_eq!(feed(&mut tuner, &mut now, CALM, 8, HIGH), Vec::<Vec<u32>>::new());
        // Then up a rung: 60 to 90, not straight to 120.
        assert_eq!(feed(&mut tuner, &mut now, CALM, 1, HIGH), vec![vec![90, 90]]);
        assert_eq!(feed(&mut tuner, &mut now, CALM, 6, HIGH), vec![vec![120, 120]]);
        assert_eq!(tuner.cause(HIGH), None);
        assert_eq!(feed(&mut tuner, &mut now, CALM, 100, HIGH), Vec::<Vec<u32>>::new());
    }

    #[test]
    fn starting_on_a_sixty_hertz_screen_holds_nothing() {
        // On a 60 Hz screen the rates top out at 60: the start's hold
        // changes nothing, so it's neither noted nor waited on.
        let now = Instant::now();
        let mut tuner = Tuner::new(Hold::Starting, now);
        assert_eq!(tuner.cause(&[60, 60]), None);
        assert!(!tuner.take(MIDDLING, now, &[60, 60]));
        assert_eq!(tuner.hold, Hold::NONE);
    }

    #[test]
    fn a_step_up_that_changes_nothing_is_skipped() {
        // Normal's rates are already at or under the start's 60: nothing
        // to step up to.
        let mut now = Instant::now();
        let mut tuner = Tuner::new(Hold::Starting, now);
        assert_eq!(tuner.cause(NORMAL), None);
        assert_eq!(feed(&mut tuner, &mut now, CALM, 20, NORMAL), Vec::<Vec<u32>>::new());
        assert_eq!(tuner.hold, Hold::NONE);
        // Two steps down, 60 / 45 are 30 / 20; one up is 45 / 30, and none
        // is skipped where one rate still changes.
        let mut tuner = Tuner::new(Hold::Steps(2), now);
        assert_eq!(feed(&mut tuner, &mut now, CALM, 9, NORMAL), vec![vec![45, 30]]);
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
        assert_eq!(feed(&mut tuner, &mut now, CALM, 7, HIGH), Vec::<Vec<u32>>::new());
        assert_eq!(feed(&mut tuner, &mut now, MIDDLING, 1, HIGH), Vec::<Vec<u32>>::new());
        // The middling sample stays among the latest three for two more;
        // then the whole wait runs again.
        assert_eq!(feed(&mut tuner, &mut now, CALM, 8, HIGH), Vec::<Vec<u32>>::new());
        assert_eq!(feed(&mut tuner, &mut now, CALM, 1, HIGH), vec![vec![90, 90]]);
    }

    #[test]
    fn busy_comes_down_a_rung_every_four_seconds_to_thirty() {
        let mut now = Instant::now();
        let mut tuner = at_full_speed(now);
        // A moment's spike isn't strain.
        assert_eq!(feed(&mut tuner, &mut now, CALM, 3, HIGH), Vec::<Vec<u32>>::new());
        assert_eq!(feed(&mut tuner, &mut now, BUSY, 1, HIGH), Vec::<Vec<u32>>::new());
        // Two samples in a row are: 120 to 90, then a rung each four
        // seconds while it lasts -- never a halving at once.
        assert_eq!(feed(&mut tuner, &mut now, BUSY, 1, HIGH), vec![vec![90, 90]]);
        assert_eq!(tuner.cause(HIGH), Some(Cause::Busy));
        assert_eq!(feed(&mut tuner, &mut now, BUSY, 1, HIGH), Vec::<Vec<u32>>::new());
        assert_eq!(single(feed(&mut tuner, &mut now, BUSY, 6, HIGH)), vec![60, 45, 30]);
        // Busy, not dire: it stays at 30.
        assert_eq!(feed(&mut tuner, &mut now, BUSY, 30, HIGH), Vec::<Vec<u32>>::new());
        assert_eq!(tuner.cause(HIGH), Some(Cause::Busy));
    }

    #[test]
    fn strain_the_first_steps_relieve_stops_them() {
        let mut now = Instant::now();
        let mut tuner = at_full_speed(now);
        assert_eq!(feed(&mut tuner, &mut now, BUSY, 2, HIGH), vec![vec![90, 90]]);
        // Eased to middling: it holds at 90.
        assert_eq!(feed(&mut tuner, &mut now, MIDDLING, 50, HIGH), Vec::<Vec<u32>>::new());
        assert_eq!(tuner.hold.apply(120), 90);
    }

    #[test]
    fn dire_comes_down_every_two_seconds_to_fifteen() {
        let mut now = Instant::now();
        let mut tuner = at_full_speed(now);
        assert_eq!(single(feed(&mut tuner, &mut now, DIRE, 8, HIGH)), vec![90, 60, 45, 30, 20, 15]);
        assert_eq!(tuner.cause(HIGH), Some(Cause::VeryBusy));
        // That's as far as it goes.
        assert_eq!(feed(&mut tuner, &mut now, DIRE, 30, HIGH), Vec::<Vec<u32>>::new());
        assert_eq!(tuner.hold.apply(60), 15);
        assert_eq!(tuner.hold.apply(45), 15);
    }

    #[test]
    fn busy_stops_where_the_lowest_rate_reaches_thirty() {
        // Normal's 60 / 45: 45 / 30, and no further while merely busy.
        let mut now = Instant::now();
        let mut tuner = at_full_speed(now);
        assert_eq!(feed(&mut tuner, &mut now, BUSY, 30, NORMAL), vec![vec![45, 30]]);
        // A rate chosen under the floor isn't held down by it either.
        let mut tuner = at_full_speed(now);
        assert_eq!(feed(&mut tuner, &mut now, BUSY, 30, &[15, 15]), Vec::<Vec<u32>>::new());
    }

    #[test]
    fn calm_again_steps_back_up_a_rung_at_a_time() {
        let mut now = Instant::now();
        let mut tuner = at_full_speed(now);
        assert_eq!(single(feed(&mut tuner, &mut now, DIRE, 8, HIGH)), vec![90, 60, 45, 30, 20, 15]);
        // Twelve seconds of room to spare for each rung (the first also
        // waits for three calm samples).
        assert_eq!(single(feed(&mut tuner, &mut now, CALM, 9, HIGH)), vec![20]);
        assert_eq!(single(feed(&mut tuner, &mut now, CALM, 30, HIGH)), vec![30, 45, 60, 90, 120]);
    }

    #[test]
    fn strain_while_starting_steps_down_from_the_start() {
        let mut now = Instant::now();
        let mut tuner = Tuner::new(Hold::Starting, now);
        // Busy from the start: 60 to 45 to 30, and there it stays.
        assert_eq!(single(feed(&mut tuner, &mut now, BUSY, 30, HIGH)), vec![45, 30]);
        assert_eq!(single(feed(&mut tuner, &mut now, DIRE, 3, HIGH)), vec![20, 15]);
    }

    #[test]
    fn a_busy_cpu_counts_from_ninety_percent_and_is_dire_from_ninety_seven() {
        let mut now = Instant::now();
        let mut tuner = at_full_speed(now);
        assert_eq!(feed(&mut tuner, &mut now, sample(10.0, 85.0), 4, HIGH), Vec::<Vec<u32>>::new());
        // The average of the latest two (85, 95) is ninety.
        assert_eq!(feed(&mut tuner, &mut now, sample(10.0, 95.0), 1, HIGH), vec![vec![90, 90]]);
        assert_eq!(single(feed(&mut tuner, &mut now, sample(10.0, 95.0), 20, HIGH)), vec![60, 45, 30]);
        assert_eq!(single(feed(&mut tuner, &mut now, sample(10.0, 99.0), 3, HIGH)), vec![20, 15]);
    }

    #[test]
    fn short_of_memory_is_strain_and_almost_none_is_dire() {
        let mut now = Instant::now();
        let mut tuner = at_full_speed(now);
        let short = Sample { memory_free: Some(5.0), ..CALM };
        assert_eq!(single(feed(&mut tuner, &mut now, short, 20, HIGH)), vec![90, 60, 45, 30]);
        let shorter = Sample { memory_free: Some(2.0), ..CALM };
        assert_eq!(single(feed(&mut tuner, &mut now, shorter, 3, HIGH)), vec![20, 15]);
    }

    #[test]
    fn unknown_figures_count_neither_way() {
        let mut now = Instant::now();
        let unknown = Sample { gpu_busy: None, cpu_busy: None, memory_free: None };
        // Nothing to tell: never strained, so it doesn't stay held.
        let mut tuner = Tuner::new(Hold::Starting, now);
        assert_eq!(single(feed(&mut tuner, &mut now, unknown, 20, HIGH)), vec![90, 120]);
        // No GPU figure: the CPU still decides.
        let mut tuner = at_full_speed(now);
        let cpu_busy = Sample { gpu_busy: None, cpu_busy: Some(93.0), memory_free: Some(50.0) };
        assert_eq!(feed(&mut tuner, &mut now, cpu_busy, 3, HIGH), vec![vec![90, 90]]);
    }

    #[test]
    fn a_step_up_undone_at_once_makes_the_next_wait_longer() {
        let mut now = Instant::now();
        let mut tuner = at_full_speed(now);
        assert_eq!(feed(&mut tuner, &mut now, BUSY, 2, HIGH), vec![vec![90, 90]]);
        assert_eq!(feed(&mut tuner, &mut now, CALM, 9, HIGH), vec![vec![120, 120]]);
        // Busy again right away: back down, and now it waits twice as long.
        assert_eq!(feed(&mut tuner, &mut now, BUSY, 2, HIGH), vec![vec![90, 90]]);
        assert_eq!(feed(&mut tuner, &mut now, CALM, 9, HIGH), Vec::<Vec<u32>>::new());
        assert_eq!(feed(&mut tuner, &mut now, CALM, 6, HIGH), vec![vec![120, 120]]);
    }

    #[test]
    fn the_wait_grows_to_its_longest_and_long_calm_resets_it() {
        let mut now = Instant::now();
        let mut tuner = at_full_speed(now);
        for _ in 0..10 {
            assert_eq!(feed(&mut tuner, &mut now, BUSY, 2, HIGH), vec![vec![90, 90]]);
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
    fn the_refresh_rate_is_rounded_and_nonsense_ignored() {
        assert_eq!(refresh_rate(Some(59_940)), Some(60));
        assert_eq!(refresh_rate(Some(143_856)), Some(144));
        assert_eq!(refresh_rate(Some(1_000)), None);
        assert_eq!(refresh_rate(Some(u32::MAX)), Some(4_294_967));
        assert_eq!(refresh_rate(None), None);
    }

    #[test]
    fn nothing_draws_faster_than_the_screen() {
        let now = Instant::now();
        let guard = LoadGuard::new(None, now);
        assert!(guard.set_refresh(Some(60)));
        assert!(!guard.set_refresh(Some(60)));
        assert_eq!(guard.capped(120), 60);
        assert_eq!(guard.capped(45), 45);
        // The record's "every frame" follows the screen: still that.
        assert_eq!(guard.capped_vinyl(120), 120);
        assert_eq!(guard.capped_vinyl(45), 45);
        // The screen's limit is no hold.
        assert_eq!(guard.hold(HIGH), None);
        // Unknown: no limit.
        guard.set_refresh(None);
        assert_eq!(guard.capped(120), 120);
    }

    #[test]
    fn a_held_record_draws_by_the_tick() {
        let now = Instant::now();
        let guard = LoadGuard::new(Some(Arc::new(Usage::default())), now);
        guard.set_refresh(Some(144));
        // Held to 60 while starting: below the screen's rate, by the tick.
        assert_eq!(guard.capped_vinyl(120), 60);
        assert_eq!(guard.hold(HIGH), Some(Cause::Starting));
        // On a 60 Hz screen the same start holds nothing back.
        guard.set_refresh(Some(60));
        assert_eq!(guard.capped_vinyl(120), 120);
        assert_eq!(guard.hold(HIGH), None);
    }

    #[test]
    fn without_measurements_it_never_holds_anything_down() {
        let now = Instant::now();
        let guard = LoadGuard::new(None, now);
        assert_eq!(guard.hold(HIGH), None);
        assert!(!guard.evaluate(now + Duration::from_secs(60), HIGH, || Some(60)));
        // Switched off and on again: still nothing to measure, no hold.
        assert!(!guard.set_enabled(false, now));
        assert!(!guard.set_enabled(true, now));
        assert_eq!(guard.capped(120), 120);
    }

    #[test]
    fn switched_off_it_lifts_the_hold_and_switched_on_starts_over() {
        let now = Instant::now();
        let guard = LoadGuard::new(Some(Arc::new(Usage::default())), now);
        assert_eq!(guard.hold(HIGH), Some(Cause::Starting));
        assert_eq!(guard.capped(120), 60);
        assert_eq!(guard.capped(15), 15);
        // No sample yet: nothing changes, nor is the screen asked.
        assert!(!guard.evaluate(now, HIGH, || unreachable!()));
        // Off: the hold goes at once; off again changes nothing.
        assert!(guard.set_enabled(false, now));
        assert_eq!(guard.hold(HIGH), None);
        assert_eq!(guard.capped(120), 120);
        assert!(!guard.set_enabled(false, now));
        // On again: held as at start.
        assert!(guard.set_enabled(true, now));
        assert_eq!(guard.hold(HIGH), Some(Cause::Starting));
    }
}
