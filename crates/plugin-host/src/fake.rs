//! A plugin made in the tests, without a library: services whose every
//! answer is set by the test, and manifests to load them from, well made
//! or not. The proxies and the loader are checked against it.

use plugin_api::abi::{
    AbiHeader, AbiStatus, DecoderVtable, DspVtable, OutputVtable, PluginManifest, ServiceHandle,
    ABI_VERSION,
};
use plugin_api::AudioInfo;
use std::ffi::c_void;
use std::sync::{Arc, Mutex};

/// What a fake service was asked, in order, and whether it was freed.
#[derive(Default)]
pub struct Log {
    pub calls: Vec<String>,
    pub destroyed: bool,
}

pub type SharedLog = Arc<Mutex<Log>>;

/// One fake service; the same one serves as a decoder, an effect or an
/// output.
pub struct Fake {
    pub log: SharedLog,
    /// What every call returns.
    pub status: AbiStatus,
    /// How many samples `next_frame` says it wrote (it writes no more than
    /// fit, whatever it says).
    pub written: usize,
    pub info: AudioInfo,
    /// The effect's name. `name` says it wrote all of it, even when it
    /// didn't fit.
    pub name: &'static [u8],
}

impl Fake {
    pub fn new(status: AbiStatus) -> (Self, SharedLog) {
        let log = SharedLog::default();
        let fake = Self {
            log: log.clone(),
            status,
            written: 0,
            info: AudioInfo { sample_rate: 44_100, channels: 2, bits_per_sample: 16, duration_ms: 1_000 },
            name: b"Fake",
        };
        (fake, log)
    }

    fn handle<V>(self, vtable: &'static V) -> ServiceHandle<V> {
        ServiceHandle { instance: Box::into_raw(Box::new(self)) as *mut c_void, vtable }
    }

    pub fn decoder(self) -> ServiceHandle<DecoderVtable> {
        self.handle(&DECODER)
    }

    pub fn dsp(self) -> ServiceHandle<DspVtable> {
        self.handle(&DSP)
    }

    pub fn output(self) -> ServiceHandle<OutputVtable> {
        self.handle(&OUTPUT)
    }
}

unsafe fn fake<'a>(instance: *mut c_void) -> &'a mut Fake {
    unsafe { &mut *(instance as *mut Fake) }
}

fn note(instance: *mut c_void, call: String) {
    unsafe { fake(instance) }.log.lock().unwrap().calls.push(call);
}

unsafe extern "C" fn destroy(instance: *mut c_void) {
    let fake = unsafe { Box::from_raw(instance as *mut Fake) };
    fake.log.lock().unwrap().destroyed = true;
}

unsafe extern "C" fn open(instance: *mut c_void, path: *const u8, len: usize, out: *mut AudioInfo) -> AbiStatus {
    let path = String::from_utf8_lossy(unsafe { std::slice::from_raw_parts(path, len) }).into_owned();
    note(instance, format!("open {path}"));
    let fake = unsafe { fake(instance) };
    if fake.status == AbiStatus::Ok {
        unsafe { *out = fake.info };
    }
    fake.status
}

unsafe extern "C" fn next_frame(instance: *mut c_void, out: *mut f32, capacity: usize, written: *mut usize) -> AbiStatus {
    note(instance, format!("next_frame {capacity}"));
    let fake = unsafe { fake(instance) };
    let samples = unsafe { std::slice::from_raw_parts_mut(out, capacity) };
    for sample in samples.iter_mut().take(fake.written) {
        *sample = 0.5;
    }
    unsafe { *written = fake.written };
    fake.status
}

unsafe extern "C" fn seek(instance: *mut c_void, pos_ms: u64) -> AbiStatus {
    note(instance, format!("seek {pos_ms}"));
    unsafe { fake(instance) }.status
}

unsafe extern "C" fn info(instance: *mut c_void, out: *mut AudioInfo) {
    unsafe { *out = fake(instance).info };
}

static DECODER: DecoderVtable = DecoderVtable {
    header: AbiHeader::new(std::mem::size_of::<DecoderVtable>()),
    open,
    next_frame,
    seek,
    info,
    destroy,
};

unsafe extern "C" fn name(instance: *mut c_void, out: *mut u8, capacity: usize) -> usize {
    let name = unsafe { fake(instance) }.name;
    unsafe { std::ptr::copy_nonoverlapping(name.as_ptr(), out, name.len().min(capacity)) };
    name.len()
}

unsafe extern "C" fn process(instance: *mut c_void, samples: *mut f32, count: usize, channels: u16) {
    note(instance, format!("process {count} {channels}"));
    for sample in unsafe { std::slice::from_raw_parts_mut(samples, count) } {
        *sample *= 2.0;
    }
}

unsafe extern "C" fn reset(instance: *mut c_void) {
    note(instance, "reset".into());
}

static DSP: DspVtable = DspVtable {
    header: AbiHeader::new(std::mem::size_of::<DspVtable>()),
    name,
    process,
    reset,
    destroy,
};

unsafe extern "C" fn configure(instance: *mut c_void, sample_rate: u32, channels: u16) -> AbiStatus {
    note(instance, format!("configure {sample_rate} {channels}"));
    unsafe { fake(instance) }.status
}

unsafe extern "C" fn write(instance: *mut c_void, _samples: *const f32, count: usize) -> AbiStatus {
    note(instance, format!("write {count}"));
    unsafe { fake(instance) }.status
}

static OUTPUT: OutputVtable = OutputVtable {
    header: AbiHeader::new(std::mem::size_of::<OutputVtable>()),
    configure,
    write,
    destroy,
};

// Manifests, for the loader.

unsafe extern "C" fn create_decoder() -> ServiceHandle<DecoderVtable> {
    Fake::new(AbiStatus::Ok).0.decoder()
}

unsafe extern "C" fn create_dsp() -> ServiceHandle<DspVtable> {
    Fake::new(AbiStatus::Ok).0.dsp()
}

unsafe extern "C" fn create_output() -> ServiceHandle<OutputVtable> {
    Fake::new(AbiStatus::Ok).0.output()
}

/// An effect whose vtable is missing.
unsafe extern "C" fn create_dsp_without_vtable() -> ServiceHandle<DspVtable> {
    ServiceHandle { instance: std::ptr::null_mut(), vtable: std::ptr::null() }
}

/// An effect built against an older ABI, whose vtable lacks fields.
unsafe extern "C" fn create_short_dsp() -> ServiceHandle<DspVtable> {
    static SHORT: DspVtable = DspVtable {
        header: AbiHeader::new(std::mem::size_of::<AbiHeader>()),
        name,
        process,
        reset,
        destroy,
    };
    Fake::new(AbiStatus::Ok).0.handle(&SHORT)
}

const fn manifest(min: u32, max: u32) -> PluginManifest {
    PluginManifest {
        header: AbiHeader::new(std::mem::size_of::<PluginManifest>()),
        name_utf8: b"fake".as_ptr(),
        name_len: 4,
        version_utf8: b"1.2.3".as_ptr(),
        version_len: 5,
        min_host_abi: min,
        max_host_abi: max,
        create_decoder: Some(create_decoder),
        create_dsp: Some(create_dsp),
        create_output: Some(create_output),
    }
}

/// Brings all three services.
pub unsafe extern "C" fn entry_all(_host: u32) -> *const PluginManifest {
    static MANIFEST: PluginManifest = manifest(ABI_VERSION, ABI_VERSION);
    &MANIFEST
}

/// Brings none, and gives no name or version.
pub unsafe extern "C" fn entry_nothing(_host: u32) -> *const PluginManifest {
    static MANIFEST: PluginManifest = PluginManifest {
        name_utf8: std::ptr::null(),
        name_len: 0,
        version_utf8: b"\xff\xfe".as_ptr(),
        version_len: 2,
        create_decoder: None,
        create_dsp: None,
        create_output: None,
        ..manifest(ABI_VERSION, ABI_VERSION)
    };
    &MANIFEST
}

/// Turns the host down.
pub unsafe extern "C" fn entry_null(_host: u32) -> *const PluginManifest {
    std::ptr::null()
}

/// Needs a newer host.
pub unsafe extern "C" fn entry_too_new(_host: u32) -> *const PluginManifest {
    static MANIFEST: PluginManifest = manifest(ABI_VERSION + 1, ABI_VERSION + 5);
    &MANIFEST
}

/// Needs an older host.
pub unsafe extern "C" fn entry_too_old(_host: u32) -> *const PluginManifest {
    static MANIFEST: PluginManifest = manifest(0, 0);
    &MANIFEST
}

/// Its manifest is smaller than this host's: built against an ABI without
/// all of its fields.
pub unsafe extern "C" fn entry_short_manifest(_host: u32) -> *const PluginManifest {
    static MANIFEST: PluginManifest = PluginManifest {
        header: AbiHeader::new(std::mem::size_of::<AbiHeader>()),
        ..manifest(ABI_VERSION, ABI_VERSION)
    };
    &MANIFEST
}

/// Its effect has no vtable.
pub unsafe extern "C" fn entry_dsp_without_vtable(_host: u32) -> *const PluginManifest {
    static MANIFEST: PluginManifest =
        PluginManifest { create_dsp: Some(create_dsp_without_vtable), ..manifest(ABI_VERSION, ABI_VERSION) };
    &MANIFEST
}

/// Its effect's vtable is short.
pub unsafe extern "C" fn entry_short_dsp(_host: u32) -> *const PluginManifest {
    static MANIFEST: PluginManifest =
        PluginManifest { create_dsp: Some(create_short_dsp), ..manifest(ABI_VERSION, ABI_VERSION) };
    &MANIFEST
}
