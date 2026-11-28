//! Bulk background work -- decoding a whole track for its waveform, reading
//! the tags of a folder full of files -- runs on every spare core in short
//! bursts. Its threads mark themselves as background work, so a burst
//! yields the CPU to the UI, the audio and the user's other programs
//! instead of competing with them as equals.

/// How much nicer than the rest of the app background threads are.
#[cfg(target_os = "linux")]
const BACKGROUND_NICENESS: libc::c_int = 10;

/// Lowers the calling thread's CPU priority, for the rest of its life. Call
/// it only from threads doing bulk background work. Linux sets niceness
/// per thread. Windows has a mode made for this: it lowers the thread's
/// disk and memory priority too, so reading a folder's tags or a whole
/// track for its waveform also stays out of the way of the file being
/// played. macOS gives the thread the "utility" quality of service: the
/// scheduler runs it behind the UI and the audio, and behind a game's
/// threads (which run at the default or above), and keeps its disk reads
/// out of their way too. Not "background", which would leave a waveform
/// waiting minutes while anything else is busy. Elsewhere this does
/// nothing.
pub fn lower_thread_priority() {
    #[cfg(target_os = "linux")]
    // SAFETY: plain syscalls on the calling thread's own id. Raising
    // niceness needs no privileges; a failure just leaves it as it was.
    unsafe {
        let tid = libc::gettid() as libc::id_t;
        let current = libc::getpriority(libc::PRIO_PROCESS as _, tid);
        libc::setpriority(libc::PRIO_PROCESS as _, tid, (current + BACKGROUND_NICENESS).min(19));
    }
    #[cfg(windows)]
    // SAFETY: on the calling thread's own pseudo handle. A failure (it's
    // already in background mode) leaves it as it was.
    unsafe {
        use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_MODE_BACKGROUND_BEGIN};
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_BEGIN);
    }
    #[cfg(target_os = "macos")]
    // SAFETY: a plain call on the calling thread. A failure (it can only
    // lower a thread's class, never raise it) leaves it as it was.
    unsafe {
        libc::pthread_set_qos_class_self_np(libc::qos_class_t::QOS_CLASS_UTILITY, 0);
    }
}

/// As `lower_thread_priority`, for bulk work the user is waiting on --
/// reading a playlist's tags, which playback waits for too. Linux and
/// macOS lower it the same way, as such threads still get a share there.
/// Windows schedules strictly by priority, so a thread below normal gets
/// next to nothing while a game keeps every core busy: a playlist of 40
/// tracks took minutes. There it stays at normal priority, sharing the
/// CPU evenly with the game's threads for the few seconds it takes.
pub fn lower_thread_priority_awaited() {
    #[cfg(not(windows))]
    lower_thread_priority();
}

/// For the playback thread, which decodes and keeps the audio callback's
/// short queue (~0.3s) filled. Windows: a notch above normal priority, so
/// a game's threads busy on every core don't keep it waiting past that;
/// and out of power throttling (EcoQoS), which Windows 11 may otherwise
/// put it under while the window is minimized or hidden behind the game,
/// running it slowly on an efficiency core. Its own work is light, so
/// neither takes anything noticeable from the game. (The callback itself
/// already runs in MMCSS's audio class, see cpal's `realtime`.) Elsewhere
/// this does nothing: Linux and macOS give the callback realtime
/// scheduling, and don't throttle a normal thread this way.
pub fn keep_feeding_on_time() {
    #[cfg(windows)]
    // SAFETY: on the calling thread's own pseudo handle, with a struct of
    // the size given. A failure (an older Windows without power
    // throttling) just leaves it as it was.
    unsafe {
        use windows::Win32::System::Threading::{
            GetCurrentThread, SetThreadInformation, SetThreadPriority, ThreadPowerThrottling,
            THREAD_POWER_THROTTLING_CURRENT_VERSION, THREAD_POWER_THROTTLING_EXECUTION_SPEED,
            THREAD_POWER_THROTTLING_STATE, THREAD_PRIORITY_ABOVE_NORMAL,
        };
        let thread = GetCurrentThread();
        if let Err(e) = SetThreadPriority(thread, THREAD_PRIORITY_ABOVE_NORMAL) {
            tracing::debug!("playback thread priority left as it was: {e}");
        }
        let state = THREAD_POWER_THROTTLING_STATE {
            Version: THREAD_POWER_THROTTLING_CURRENT_VERSION,
            ControlMask: THREAD_POWER_THROTTLING_EXECUTION_SPEED,
            StateMask: 0,
        };
        if let Err(e) = SetThreadInformation(
            thread,
            ThreadPowerThrottling,
            (&state as *const THREAD_POWER_THROTTLING_STATE).cast(),
            std::mem::size_of::<THREAD_POWER_THROTTLING_STATE>() as u32,
        ) {
            tracing::debug!("playback thread power throttling left as it was: {e}");
        }
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[test]
    fn makes_only_the_calling_thread_nicer() {
        let niceness = || unsafe { libc::getpriority(libc::PRIO_PROCESS as _, libc::gettid() as libc::id_t) };
        let before = niceness();
        let lowered = std::thread::spawn(move || {
            lower_thread_priority();
            niceness()
        })
        .join()
        .unwrap();
        assert_eq!(lowered, (before + BACKGROUND_NICENESS).min(19));
        assert_eq!(niceness(), before);
    }
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;

    fn qos_class() -> libc::qos_class_t {
        let mut class = libc::qos_class_t::QOS_CLASS_UNSPECIFIED;
        let mut relative = 0;
        // SAFETY: the calling thread's own handle, and places for the answer.
        unsafe { libc::pthread_get_qos_class_np(libc::pthread_self(), &mut class, &mut relative) };
        class
    }

    #[test]
    fn lowers_only_the_calling_thread() {
        let before = qos_class();
        let lowered = std::thread::spawn(move || {
            lower_thread_priority();
            qos_class()
        })
        .join()
        .unwrap();
        assert_eq!(lowered as u32, libc::qos_class_t::QOS_CLASS_UTILITY as u32);
        assert_eq!(qos_class() as u32, before as u32);
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use windows::Win32::System::Threading::{GetCurrentThread, GetThreadPriority};

    #[test]
    fn lowers_only_the_calling_thread() {
        let priority = || unsafe { GetThreadPriority(GetCurrentThread()) };
        let before = priority();
        let lowered = std::thread::spawn(move || {
            lower_thread_priority();
            priority()
        })
        .join()
        .unwrap();
        assert!(lowered < before, "{lowered} isn't below {before}");
        assert_eq!(priority(), before);
    }

    #[test]
    fn the_playback_thread_runs_above_normal_and_alone() {
        use windows::Win32::System::Threading::{THREAD_PRIORITY_ABOVE_NORMAL, THREAD_PRIORITY_NORMAL};
        let priority = || unsafe { GetThreadPriority(GetCurrentThread()) };
        let raised = std::thread::spawn(move || {
            keep_feeding_on_time();
            priority()
        })
        .join()
        .unwrap();
        assert_eq!(raised, THREAD_PRIORITY_ABOVE_NORMAL.0);
        assert_eq!(priority(), THREAD_PRIORITY_NORMAL.0);
    }
}
