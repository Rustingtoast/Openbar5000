//! How busy the computer is: GPU and CPU use, and free memory, sampled
//! every couple of seconds on a thread of its own (with an NVIDIA card on
//! Linux, that means asking its tool), for `load_guard` to read at no cost.

use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

/// How often the system is sampled.
const EVERY: Duration = Duration::from_secs(2);
/// Stored for a figure that can't be told.
const UNKNOWN: u32 = u32::MAX;

/// The latest sample: percentages (0-100) of the GPU and CPU in use and of
/// memory free, each `None` where it can't be told.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Sample {
    pub gpu_busy: Option<f32>,
    pub cpu_busy: Option<f32>,
    pub memory_free: Option<f32>,
}

#[derive(Default)]
pub struct Usage {
    gpu: AtomicU32,
    cpu: AtomicU32,
    memory: AtomicU32,
    /// How many samples there have been, to tell a new one.
    count: AtomicU64,
}

fn store(slot: &AtomicU32, value: Option<f32>) {
    slot.store(value.map_or(UNKNOWN, |v| (v.clamp(0.0, 100.0) * 10.0) as u32), Ordering::Relaxed);
}

fn load(slot: &AtomicU32) -> Option<f32> {
    let value = slot.load(Ordering::Relaxed);
    (value != UNKNOWN).then(|| value as f32 / 10.0)
}

impl Usage {
    /// The latest sample and its number (0: none yet).
    pub fn latest(&self) -> (u64, Sample) {
        let count = self.count.load(Ordering::Acquire);
        let sample = Sample { gpu_busy: load(&self.gpu), cpu_busy: load(&self.cpu), memory_free: load(&self.memory) };
        (count, sample)
    }
}

/// Starts sampling; `None` if no thread could be started for it.
pub fn start() -> Option<Arc<Usage>> {
    let usage = Arc::new(Usage::default());
    let shared = usage.clone();
    let started = crate::platform::spawn("openbar5000-resources", move || {
        let mut cpu = CpuMeter::default();
        let mut gpu = GpuMeter::new();
        loop {
            store(&shared.cpu, cpu.busy());
            store(&shared.gpu, gpu.busy());
            store(&shared.memory, free_memory_share().map(|share| share as f32 * 100.0));
            shared.count.fetch_add(1, Ordering::Release);
            std::thread::sleep(EVERY);
        }
    });
    started.then_some(usage)
}

/// The share of the CPU in use since the last call, from the system's
/// counters of time spent busy and in all.
#[derive(Default)]
struct CpuMeter {
    last: Option<(u64, u64)>,
}

impl CpuMeter {
    fn busy(&mut self) -> Option<f32> {
        let now = cpu_times()?;
        let last = self.last.replace(now)?;
        let (busy, total) = (now.0.saturating_sub(last.0), now.1.saturating_sub(last.1));
        (total > 0).then(|| busy as f32 / total as f32 * 100.0)
    }
}

/// (time busy, time in all), in the system's units, counted since boot.
#[cfg(target_os = "linux")]
fn cpu_times() -> Option<(u64, u64)> {
    let stat = std::fs::read_to_string("/proc/stat").ok()?;
    let fields: Vec<u64> = stat.lines().next()?.split_whitespace().skip(1).filter_map(|f| f.parse().ok()).collect();
    // user nice system idle iowait irq softirq steal ...
    let total: u64 = fields.iter().take(8).sum();
    let idle = fields.get(3)? + fields.get(4).unwrap_or(&0);
    Some((total.saturating_sub(idle), total))
}

#[cfg(windows)]
fn cpu_times() -> Option<(u64, u64)> {
    use windows::Win32::Foundation::FILETIME;
    use windows::Win32::System::Threading::GetSystemTimes;
    let (mut idle, mut kernel, mut user) = (FILETIME::default(), FILETIME::default(), FILETIME::default());
    // SAFETY: plain call into three FILETIMEs.
    unsafe { GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user)) }.ok()?;
    let value = |t: FILETIME| (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime);
    // Kernel time includes the idle time.
    let total = value(kernel) + value(user);
    Some((total.saturating_sub(value(idle)), total))
}

#[cfg(target_os = "macos")]
fn cpu_times() -> Option<(u64, u64)> {
    // mach's processor load counters: user, system, idle, nice ticks.
    extern "C" {
        fn mach_host_self() -> u32;
        fn host_statistics(host: u32, flavor: i32, info: *mut i32, count: *mut u32) -> i32;
    }
    const HOST_CPU_LOAD_INFO: i32 = 3;
    let mut ticks = [0u32; 4];
    let mut count = 4u32;
    // SAFETY: a buffer of the size `count` says.
    let ok = unsafe { host_statistics(mach_host_self(), HOST_CPU_LOAD_INFO, ticks.as_mut_ptr().cast(), &mut count) } == 0;
    if !ok {
        return None;
    }
    let [user, system, idle, nice] = ticks.map(u64::from);
    let total = user + system + idle + nice;
    Some((total - idle, total))
}

#[cfg(not(any(target_os = "linux", windows, target_os = "macos")))]
fn cpu_times() -> Option<(u64, u64)> {
    None
}

/// The GPU's use, however the system tells it.
struct GpuMeter {
    #[cfg(windows)]
    counters: Option<windows_gpu::Counters>,
    /// Whether asking the NVIDIA tool is worth it (it's there).
    #[cfg(target_os = "linux")]
    nvidia: bool,
    #[cfg(target_os = "macos")]
    registry: Option<macos_gpu::Registry>,
}

impl GpuMeter {
    fn new() -> Self {
        Self {
            #[cfg(windows)]
            counters: windows_gpu::Counters::open(),
            #[cfg(target_os = "linux")]
            nvidia: true,
            #[cfg(target_os = "macos")]
            registry: macos_gpu::Registry::new(),
        }
    }

    /// The busiest GPU's use (0-100).
    #[cfg(target_os = "linux")]
    fn busy(&mut self) -> Option<f32> {
        // AMD: the driver's own figure, one file per card.
        let amd = std::fs::read_dir("/sys/class/drm")
            .ok()?
            .flatten()
            .filter_map(|card| std::fs::read_to_string(card.path().join("device/gpu_busy_percent")).ok())
            .filter_map(|text| text.trim().parse::<f32>().ok())
            .reduce(f32::max);
        if amd.is_some() {
            return amd;
        }
        // NVIDIA: its tool, if installed (once not, never asked again).
        if self.nvidia {
            let asked = std::process::Command::new("nvidia-smi")
                .args(["--query-gpu=utilization.gpu", "--format=csv,noheader,nounits"])
                .output();
            match asked {
                Ok(out) if out.status.success() => {
                    return String::from_utf8_lossy(&out.stdout)
                        .lines()
                        .filter_map(|line| line.trim().parse::<f32>().ok())
                        .reduce(f32::max);
                }
                _ => self.nvidia = false,
            }
        }
        None
    }

    #[cfg(windows)]
    fn busy(&mut self) -> Option<f32> {
        self.counters.as_mut()?.busy()
    }

    /// macOS: the accelerator's own "Device Utilization %", as `ioreg`
    /// shows it -- read from the I/O Registry here, in a few microseconds.
    /// (Running `ioreg` for it, every two seconds, cost about 190 million
    /// instructions each time: a quarter of all the app did while playing.)
    #[cfg(target_os = "macos")]
    fn busy(&mut self) -> Option<f32> {
        self.registry.as_ref()?.utilization()
    }

    #[cfg(not(any(target_os = "linux", windows, target_os = "macos")))]
    fn busy(&mut self) -> Option<f32> {
        None
    }
}

/// Windows' GPU performance counters: every process's use of the 3D engines,
/// added up.
#[cfg(windows)]
mod windows_gpu {
    use windows::core::w;
    use windows::Win32::System::Performance::{
        PdhAddEnglishCounterW, PdhCloseQuery, PdhCollectQueryData, PdhGetFormattedCounterArrayW, PdhOpenQueryW,
        PDH_FMT_COUNTERVALUE_ITEM_W, PDH_FMT_DOUBLE, PDH_HCOUNTER, PDH_HQUERY, PDH_MORE_DATA,
    };

    pub struct Counters {
        query: PDH_HQUERY,
        counter: PDH_HCOUNTER,
    }

    // The handles are only ever used on the sampling thread they're made on.
    unsafe impl Send for Counters {}

    impl Counters {
        pub fn open() -> Option<Self> {
            let mut query = PDH_HQUERY::default();
            let mut counter = PDH_HCOUNTER::default();
            // SAFETY: plain calls, given places for the handles.
            unsafe {
                if PdhOpenQueryW(None, 0, &mut query) != 0 {
                    return None;
                }
                if PdhAddEnglishCounterW(query, w!("\\GPU Engine(*engtype_3D)\\Utilization Percentage"), 0, &mut counter) != 0 {
                    PdhCloseQuery(query);
                    return None;
                }
                // The first collection only starts the measuring.
                PdhCollectQueryData(query);
            }
            Some(Self { query, counter })
        }

        pub fn busy(&mut self) -> Option<f32> {
            // SAFETY: the handles are open; the buffer is sized as asked.
            unsafe {
                if PdhCollectQueryData(self.query) != 0 {
                    return None;
                }
                let (mut size, mut count) = (0u32, 0u32);
                if PdhGetFormattedCounterArrayW(self.counter, PDH_FMT_DOUBLE, &mut size, &mut count, None) != PDH_MORE_DATA {
                    return None;
                }
                let items = (size as usize).div_ceil(std::mem::size_of::<PDH_FMT_COUNTERVALUE_ITEM_W>());
                let mut buffer = vec![PDH_FMT_COUNTERVALUE_ITEM_W::default(); items.max(1)];
                if PdhGetFormattedCounterArrayW(self.counter, PDH_FMT_DOUBLE, &mut size, &mut count, Some(buffer.as_mut_ptr())) != 0 {
                    return None;
                }
                // Only valid figures (status 0, or 1: new data): a process
                // that just ended can leave one that isn't.
                let items = buffer[..(count as usize).min(buffer.len())].iter().filter(|item| item.FmtValue.CStatus <= 1).map(|item| {
                    let name = item.szName.to_string().unwrap_or_default();
                    (name, item.FmtValue.Anonymous.doubleValue)
                });
                Some(busiest_engine(items))
            }
        }
    }

    /// The busiest engine's use, as Task Manager shows it: the counter has
    /// one instance per process per engine ("pid_123_luid_..._eng_4_
    /// engtype_3D"), so the processes' shares are added up per engine. Not
    /// all engines added together: a GPU can have many "3D" engines (this
    /// AMD one shows 17), and a game keeping two of them half busy isn't a
    /// GPU at its limit.
    pub fn busiest_engine(items: impl Iterator<Item = (String, f64)>) -> f32 {
        let mut engines: std::collections::HashMap<String, f64> = std::collections::HashMap::new();
        for (name, value) in items {
            let engine = name.find("luid_").map_or(name.as_str(), |at| &name[at..]);
            *engines.entry(engine.to_string()).or_default() += value;
        }
        engines.into_values().fold(0.0, f64::max).clamp(0.0, 100.0) as f32
    }

    impl Drop for Counters {
        fn drop(&mut self) {
            // SAFETY: closing the query this opened.
            unsafe {
                PdhCloseQuery(self.query);
            }
        }
    }
}

/// The GPUs' own figures, in the I/O Registry: each accelerator's
/// `PerformanceStatistics`, whose "Device Utilization %" is what `ioreg`
/// and Activity Monitor show.
#[cfg(target_os = "macos")]
mod macos_gpu {
    use core_foundation_sys::base::{kCFAllocatorDefault, CFAllocatorRef, CFGetTypeID, CFRelease, CFTypeRef};
    use core_foundation_sys::dictionary::{CFDictionaryGetTypeID, CFDictionaryGetValue, CFDictionaryRef, CFMutableDictionaryRef};
    use core_foundation_sys::number::{kCFNumberSInt64Type, CFNumberGetTypeID, CFNumberGetValue, CFNumberRef};
    use core_foundation_sys::string::{kCFStringEncodingUTF8, CFStringCreateWithCString, CFStringRef};
    use std::ffi::{c_char, CStr};

    type IoObject = u32;
    /// The default main port (`kIOMainPortDefault`).
    const MAIN_PORT: u32 = 0;

    #[link(name = "IOKit", kind = "framework")]
    extern "C" {
        fn IOServiceMatching(name: *const c_char) -> CFMutableDictionaryRef;
        fn IOServiceGetMatchingServices(main_port: u32, matching: CFDictionaryRef, existing: *mut IoObject) -> i32;
        fn IOIteratorNext(iterator: IoObject) -> IoObject;
        fn IORegistryEntryCreateCFProperty(
            entry: IoObject,
            key: CFStringRef,
            allocator: CFAllocatorRef,
            options: u32,
        ) -> CFTypeRef;
        fn IOObjectRelease(object: IoObject) -> i32;
    }

    /// A Core Foundation string, released when dropped.
    struct Key(CFStringRef);

    impl Key {
        fn new(text: &CStr) -> Option<Self> {
            // SAFETY: a valid C string; the result is checked.
            let key = unsafe { CFStringCreateWithCString(kCFAllocatorDefault, text.as_ptr(), kCFStringEncodingUTF8) };
            (!key.is_null()).then_some(Self(key))
        }
    }

    impl Drop for Key {
        fn drop(&mut self) {
            // SAFETY: created (so owned) in `new`.
            unsafe { CFRelease(self.0.cast()) }
        }
    }

    /// The keys looked up, made once. Kept on the sampling thread.
    pub struct Registry {
        statistics: Key,
        utilization: Key,
    }

    impl Registry {
        pub fn new() -> Option<Self> {
            Some(Self { statistics: Key::new(c"PerformanceStatistics")?, utilization: Key::new(c"Device Utilization %")? })
        }

        /// The busiest GPU's use (0-100).
        pub fn utilization(&self) -> Option<f32> {
            let mut iterator: IoObject = 0;
            // SAFETY: the matching dictionary is handed over (the call takes
            // its reference); every object and property got is released,
            // and the property is only read as the type it's checked to be.
            unsafe {
                let matching = IOServiceMatching(c"IOAccelerator".as_ptr());
                if matching.is_null() || IOServiceGetMatchingServices(MAIN_PORT, matching, &mut iterator) != 0 {
                    return None;
                }
                let mut busiest: Option<f32> = None;
                loop {
                    let service = IOIteratorNext(iterator);
                    if service == 0 {
                        break;
                    }
                    let statistics = IORegistryEntryCreateCFProperty(service, self.statistics.0, kCFAllocatorDefault, 0);
                    IOObjectRelease(service);
                    if statistics.is_null() {
                        continue;
                    }
                    if CFGetTypeID(statistics) == CFDictionaryGetTypeID() {
                        let value = CFDictionaryGetValue(statistics.cast(), self.utilization.0.cast());
                        let mut percent: i64 = 0;
                        if !value.is_null()
                            && CFGetTypeID(value) == CFNumberGetTypeID()
                            && CFNumberGetValue(value as CFNumberRef, kCFNumberSInt64Type, (&mut percent as *mut i64).cast())
                        {
                            let percent = percent as f32;
                            busiest = Some(busiest.map_or(percent, |b| b.max(percent)));
                        }
                    }
                    CFRelease(statistics);
                }
                IOObjectRelease(iterator);
                busiest
            }
        }
    }
}

/// The share of the system's memory that's free (0 to 1), if it can be told.
#[cfg(target_os = "linux")]
pub fn free_memory_share() -> Option<f64> {
    let info = std::fs::read_to_string("/proc/meminfo").ok()?;
    let field = |name: &str| {
        info.lines()
            .find_map(|line| line.strip_prefix(name))
            .and_then(|rest| rest.trim().trim_end_matches("kB").trim().parse::<f64>().ok())
    };
    let (total, available) = (field("MemTotal:")?, field("MemAvailable:")?);
    (total > 0.0).then(|| available / total)
}

#[cfg(windows)]
pub fn free_memory_share() -> Option<f64> {
    use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    let mut status = MEMORYSTATUSEX { dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    // SAFETY: a plain call, given a struct with its size set.
    unsafe { GlobalMemoryStatusEx(&mut status) }.ok()?;
    (status.ullTotalPhys > 0).then(|| status.ullAvailPhys as f64 / status.ullTotalPhys as f64)
}

/// macOS keeps its own measure of memory pressure: the share left, 0-100.
#[cfg(target_os = "macos")]
pub fn free_memory_share() -> Option<f64> {
    let mut level: libc::c_int = 0;
    let mut size = std::mem::size_of::<libc::c_int>();
    // SAFETY: a plain call, given a buffer of the size it's told.
    let ok = unsafe {
        libc::sysctlbyname(
            c"kern.memorystatus_level".as_ptr(),
            (&mut level as *mut libc::c_int).cast(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    } == 0;
    ok.then(|| f64::from(level) / 100.0)
}

#[cfg(not(any(target_os = "linux", windows, target_os = "macos")))]
pub fn free_memory_share() -> Option<f64> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn figures_read_where_they_can_and_stay_in_range() {
        let mut cpu = CpuMeter::default();
        assert_eq!(cpu.busy(), None, "the first reading only starts the meter");
        std::thread::sleep(Duration::from_millis(50));
        if let Some(busy) = cpu.busy() {
            assert!((0.0..=100.0).contains(&busy));
        }
        if let Some(busy) = GpuMeter::new().busy() {
            assert!((0.0..=100.0).contains(&busy));
        }
        if let Some(free) = free_memory_share() {
            assert!((0.0..=1.0).contains(&free));
        }
    }

    /// The I/O Registry read in-process says what `ioreg` says: the same
    /// figure where there is one -- and none where there isn't (a virtual
    /// machine's GPU, or a macOS that no longer keeps it), so the guard then
    /// just doesn't count the GPU.
    ///
    /// The figure moves from moment to moment (a game running alongside,
    /// say), so each `ioreg` reading is taken between two of the registry's
    /// and has to fall between them; tried a few times over, as a burst of
    /// GPU work can still land in between. Reading anything else (another
    /// key, a figure misread) disagrees every time.
    #[cfg(target_os = "macos")]
    #[test]
    fn the_gpu_figure_is_read_as_ioreg_shows_it() {
        let key = "\"Device Utilization %\"=";
        let ioreg = || {
            let out = std::process::Command::new("ioreg").args(["-r", "-d", "1", "-w", "0", "-c", "IOAccelerator"]).output().unwrap();
            let text = String::from_utf8_lossy(&out.stdout).into_owned();
            text.find(key).map(|at| {
                text[at + key.len()..].chars().take_while(char::is_ascii_digit).collect::<String>().parse::<f32>().unwrap()
            })
        };
        let mut meter = GpuMeter::new();
        let mut seen = Vec::new();
        for _ in 0..10 {
            let (before, shown, after) = (meter.busy(), ioreg(), meter.busy());
            match (before, shown, after) {
                (None, None, None) => return,
                (Some(before), Some(shown), Some(after)) => {
                    assert!((0.0..=100.0).contains(&before) && (0.0..=100.0).contains(&after));
                    if (before.min(after) - 5.0..=before.max(after) + 5.0).contains(&shown) {
                        return;
                    }
                }
                // There one moment and not the next: not the same figure.
                _ => {}
            }
            seen.push((before, shown, after));
        }
        panic!("the registry and ioreg never agreed (registry, ioreg, registry): {seen:?}");
    }

    #[cfg(windows)]
    #[test]
    fn the_gpu_figure_is_the_busiest_engine_not_all_added() {
        let item = |name: &str, value| (name.to_string(), value);
        let items = [
            item("pid_10_luid_0x0_0xFBE8_phys_0_eng_0_engtype_3D", 30.0),
            item("pid_20_luid_0x0_0xFBE8_phys_0_eng_0_engtype_3D", 25.0),
            item("pid_20_luid_0x0_0xFBE8_phys_0_eng_1_engtype_3D", 50.0),
            item("pid_30_luid_0x0_0xF2A5_phys_0_eng_0_engtype_3D", 10.0),
        ];
        assert_eq!(windows_gpu::busiest_engine(items.into_iter()), 55.0);
        assert_eq!(windows_gpu::busiest_engine(std::iter::empty()), 0.0);
    }

    #[test]
    fn unknown_figures_stay_unknown() {
        let usage = Usage::default();
        store(&usage.gpu, None);
        store(&usage.cpu, Some(42.5));
        store(&usage.memory, Some(150.0));
        let (_, sample) = usage.latest();
        assert_eq!(sample.gpu_busy, None);
        assert_eq!(sample.cpu_busy, Some(42.5));
        assert_eq!(sample.memory_free, Some(100.0));
    }
}
