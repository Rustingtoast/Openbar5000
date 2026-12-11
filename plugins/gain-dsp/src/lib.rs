//! Proof-of-concept Openbar5000 plugin: a fixed-attenuation gain effect.
//!
//! This crate's only purpose is to exercise the `plugin-api` C-ABI boundary
//! end-to-end (build order step 5) before any UI exists -- it proves a real
//! `cdylib`, loaded with `libloading`, can be called through the hand-rolled
//! vtables and round-trip correctly.

use plugin_api::abi::{AbiHeader, DspVtable, PluginManifest, ServiceHandle, ABI_VERSION};
use std::ffi::c_void;

/// Attenuation applied by this plugin; fixed for the proof-of-concept rather
/// than exposed as a setting.
const FIXED_GAIN: f32 = 0.8;

struct GainState {
    gain: f32,
}

unsafe extern "C" fn dsp_name(
    _instance: *mut c_void,
    out_buf: *mut u8,
    out_capacity: usize,
) -> usize {
    let name = b"Gain (plugin)";
    let len = name.len().min(out_capacity);
    std::ptr::copy_nonoverlapping(name.as_ptr(), out_buf, len);
    len
}

unsafe extern "C" fn dsp_process(
    instance: *mut c_void,
    samples: *mut f32,
    sample_count: usize,
    _channels: u16,
) {
    let state = &*(instance as *const GainState);
    let slice = std::slice::from_raw_parts_mut(samples, sample_count);
    for sample in slice.iter_mut() {
        *sample *= state.gain;
    }
}

unsafe extern "C" fn dsp_reset(_instance: *mut c_void) {}

unsafe extern "C" fn dsp_destroy(instance: *mut c_void) {
    drop(Box::from_raw(instance as *mut GainState));
}

static DSP_VTABLE: DspVtable = DspVtable {
    header: AbiHeader::new(std::mem::size_of::<DspVtable>()),
    name: dsp_name,
    process: dsp_process,
    reset: dsp_reset,
    destroy: dsp_destroy,
};

unsafe extern "C" fn create_dsp() -> ServiceHandle<DspVtable> {
    let state = Box::new(GainState { gain: FIXED_GAIN });
    ServiceHandle {
        instance: Box::into_raw(state) as *mut c_void,
        vtable: &DSP_VTABLE,
    }
}

const PLUGIN_NAME: &[u8] = b"gain-dsp";
const PLUGIN_VERSION: &[u8] = b"0.1.0";

static MANIFEST: PluginManifest = PluginManifest {
    header: AbiHeader::new(std::mem::size_of::<PluginManifest>()),
    name_utf8: PLUGIN_NAME.as_ptr(),
    name_len: PLUGIN_NAME.len(),
    version_utf8: PLUGIN_VERSION.as_ptr(),
    version_len: PLUGIN_VERSION.len(),
    min_host_abi: ABI_VERSION,
    max_host_abi: ABI_VERSION,
    create_decoder: None,
    create_dsp: Some(create_dsp),
    create_output: None,
};

#[no_mangle]
pub extern "C" fn openbar5000_plugin_entry(host_abi_version: u32) -> *const PluginManifest {
    if plugin_api::abi::abi_major(host_abi_version) != plugin_api::abi::abi_major(ABI_VERSION) {
        return std::ptr::null();
    }
    &MANIFEST
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_speaks_this_abi_only() {
        let manifest = unsafe { &*openbar5000_plugin_entry(ABI_VERSION) };
        assert!((manifest.min_host_abi..=manifest.max_host_abi).contains(&ABI_VERSION));
        assert_eq!(manifest.header.struct_size, std::mem::size_of::<PluginManifest>());
        let name = unsafe { std::slice::from_raw_parts(manifest.name_utf8, manifest.name_len) };
        assert_eq!(name, b"gain-dsp");
        assert!(manifest.create_decoder.is_none() && manifest.create_output.is_none());
        // A host of another major version is turned down.
        assert!(openbar5000_plugin_entry(ABI_VERSION + (1 << 16)).is_null());
    }

    #[test]
    fn its_effect_turns_the_sound_down_and_is_freed() {
        let handle = unsafe { create_dsp() };
        let vtable = unsafe { &*handle.vtable };
        let mut buf = [0u8; 64];
        let len = unsafe { (vtable.name)(handle.instance, buf.as_mut_ptr(), buf.len()) };
        assert_eq!(&buf[..len], b"Gain (plugin)");
        // A name buffer too small for it gets what fits.
        let mut short = [0u8; 4];
        assert_eq!(unsafe { (vtable.name)(handle.instance, short.as_mut_ptr(), short.len()) }, 4);
        assert_eq!(&short, b"Gain");

        let mut samples = [1.0f32, -1.0, 0.5, 0.0];
        unsafe { (vtable.process)(handle.instance, samples.as_mut_ptr(), samples.len(), 2) };
        assert_eq!(samples, [0.8, -0.8, 0.4, 0.0]);
        // Nothing to forget; it plays on the same after.
        unsafe { (vtable.reset)(handle.instance) };
        unsafe { (vtable.process)(handle.instance, samples.as_mut_ptr(), 0, 2) };
        assert_eq!(samples[0], 0.8);
        unsafe { (vtable.destroy)(handle.instance) };
    }
}
