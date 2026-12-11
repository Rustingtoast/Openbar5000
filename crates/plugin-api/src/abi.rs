//! The stable C-ABI boundary that dynamically loaded plugins compile against.
//!
//! This exists because Rust gives no ABI stability across compiler versions —
//! a plugin and the host app could be built with different rustc releases and
//! must still interoperate. So every service crossing a `cdylib` boundary is
//! described here as a plain `#[repr(C)]` vtable of `extern "C" fn` pointers
//! plus an opaque instance pointer, the same shape as a COM/Win32 interface.
//!
//! Compatibility rule: vtable and manifest structs only ever grow by appending
//! fields after the `header`. Never reorder or remove a field. The `header`'s
//! `struct_size` lets a newer host detect an older (smaller) struct and simply
//! not touch the fields it doesn't have, and lets an older host reject a
//! struct that is missing a field it unconditionally needs — see
//! [`AbiHeader::has_field`].

use crate::types::AudioInfo;
use std::ffi::c_void;

/// Binary-compatibility version of this ABI, independent of the crate's own
/// source-level semver. Packed as `major << 16 | minor`.
///
/// Bump `ABI_VERSION_MAJOR` for a breaking change (field reordered/removed,
/// semantics changed) — hosts must reject plugins built against a different
/// major version. Bump `ABI_VERSION_MINOR` for additive-only changes (new
/// trailing fields) — old and new major-compatible versions may mix, gated by
/// [`AbiHeader::struct_size`].
pub const ABI_VERSION_MAJOR: u16 = 0;
/// See [`ABI_VERSION_MAJOR`].
pub const ABI_VERSION_MINOR: u16 = 1;
/// [`ABI_VERSION_MAJOR`] and [`ABI_VERSION_MINOR`] packed into one number,
/// as it crosses the boundary.
pub const ABI_VERSION: u32 = ((ABI_VERSION_MAJOR as u32) << 16) | (ABI_VERSION_MINOR as u32);

/// The major version packed in `version` (see [`ABI_VERSION`]).
pub const fn abi_major(version: u32) -> u16 {
    (version >> 16) as u16
}

/// Prefixes every ABI struct so a host can tell which fields are actually
/// present before reading them.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct AbiHeader {
    /// The [`ABI_VERSION`] the struct was built against.
    pub abi_version: u32,
    /// `size_of` the struct as its builder knew it: smaller from an older
    /// build, which lacks the fields added since.
    pub struct_size: usize,
}

impl AbiHeader {
    /// A header for a struct of `struct_size` bytes, of this build's ABI
    /// version: `AbiHeader::new(size_of::<DspVtable>())`.
    pub const fn new(struct_size: usize) -> Self {
        Self {
            abi_version: ABI_VERSION,
            struct_size,
        }
    }

    /// Whether a struct of this reported `struct_size` is large enough to
    /// contain the field whose byte offset + size is `field_end`.
    pub const fn has_field(&self, field_end: usize) -> bool {
        self.struct_size >= field_end
    }
}

/// Status codes returned by vtable functions in place of Rust's `Result`,
/// which has no stable ABI. Mirrors [`crate::error::DecodeError`] /
/// [`crate::error::OutputError`]; `plugin-host` maps these back to the real
/// error enums when proxying a loaded plugin as a Rust trait object.
#[repr(i32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AbiStatus {
    /// It worked.
    Ok = 0,
    /// [`crate::DecodeError::EndOfStream`].
    EndOfStream = 1,
    /// [`crate::DecodeError::UnsupportedFormat`].
    UnsupportedFormat = -1,
    /// [`crate::DecodeError::IoError`].
    IoError = -2,
    /// [`crate::DecodeError::CorruptStream`].
    CorruptStream = -3,
    /// [`crate::DecodeError::SeekUnsupported`].
    SeekUnsupported = -4,
    /// [`crate::OutputError::DeviceUnavailable`].
    DeviceUnavailable = -5,
    /// [`crate::OutputError::UnsupportedConfig`].
    UnsupportedConfig = -6,
    /// [`crate::OutputError::StreamError`].
    StreamError = -7,
}

/// A loaded service instance: an opaque pointer owned by the plugin, paired
/// with the vtable describing how to call into it. `instance` is passed as
/// the first argument to every function in `vtable`.
#[repr(C)]
pub struct ServiceHandle<V> {
    /// The plugin's own object; only its vtable's functions touch it.
    pub instance: *mut c_void,
    /// How to call it: a `'static` vtable in the plugin.
    pub vtable: *const V,
}

/// [`crate::Decoder`] across the boundary.
#[repr(C)]
pub struct DecoderVtable {
    /// The ABI version and this struct's size, as the plugin was built.
    pub header: AbiHeader,
    /// `path_utf8`/`path_len` is the track path as UTF-8 bytes (not a C
    /// string — paths may legitimately contain embedded structure we don't
    /// want to rely on NUL-termination for). Writes the opened format info
    /// through `out_info`.
    pub open: unsafe extern "C" fn(
        instance: *mut c_void,
        path_utf8: *const u8,
        path_len: usize,
        out_info: *mut AudioInfo,
    ) -> AbiStatus,
    /// Decodes into `out_samples` (capacity `out_capacity` f32s), writing the
    /// number of samples actually produced through `out_written`.
    pub next_frame: unsafe extern "C" fn(
        instance: *mut c_void,
        out_samples: *mut f32,
        out_capacity: usize,
        out_written: *mut usize,
    ) -> AbiStatus,
    /// Seeks to `pos_ms` milliseconds in.
    pub seek: unsafe extern "C" fn(instance: *mut c_void, pos_ms: u64) -> AbiStatus,
    /// Writes the format of the stream open through `out_info`.
    pub info: unsafe extern "C" fn(instance: *mut c_void, out_info: *mut AudioInfo),
    /// Frees `instance`, by the plugin's own allocator; nothing touches it
    /// after.
    pub destroy: unsafe extern "C" fn(instance: *mut c_void),
}

/// [`crate::Dsp`] across the boundary.
#[repr(C)]
pub struct DspVtable {
    /// The ABI version and this struct's size, as the plugin was built.
    pub header: AbiHeader,
    /// Writes the effect's display name as UTF-8 into `out_buf` (capacity
    /// `out_capacity`), returning the number of bytes written (truncated if
    /// the buffer is too small).
    pub name:
        unsafe extern "C" fn(instance: *mut c_void, out_buf: *mut u8, out_capacity: usize) -> usize,
    /// Processes `sample_count` interleaved samples of `channels` channels
    /// at `samples`, in place. Called on the audio thread: it mustn't block,
    /// allocate or take locks.
    pub process: unsafe extern "C" fn(
        instance: *mut c_void,
        samples: *mut f32,
        sample_count: usize,
        channels: u16,
    ),
    /// Forgets what came before (a seek, a new song).
    pub reset: unsafe extern "C" fn(instance: *mut c_void),
    /// Frees `instance`, by the plugin's own allocator; nothing touches it
    /// after.
    pub destroy: unsafe extern "C" fn(instance: *mut c_void),
}

/// [`crate::OutputSink`] across the boundary (its required part).
#[repr(C)]
pub struct OutputVtable {
    /// The ABI version and this struct's size, as the plugin was built.
    pub header: AbiHeader,
    /// See [`crate::OutputSink::configure`].
    pub configure:
        unsafe extern "C" fn(instance: *mut c_void, sample_rate: u32, channels: u16) -> AbiStatus,
    /// See [`crate::OutputSink::write`]: `sample_count` interleaved samples
    /// at `samples`.
    pub write: unsafe extern "C" fn(
        instance: *mut c_void,
        samples: *const f32,
        sample_count: usize,
    ) -> AbiStatus,
    /// Frees `instance`, by the plugin's own allocator; nothing touches it
    /// after.
    pub destroy: unsafe extern "C" fn(instance: *mut c_void),
}

/// A plugin's self-description, returned by its [`PluginEntryFn`]. Each
/// `create_*` field is `None` if the plugin doesn't implement that service.
#[repr(C)]
pub struct PluginManifest {
    /// The ABI version and this struct's size, as the plugin was built.
    pub header: AbiHeader,
    /// The plugin's name, as `name_len` UTF-8 bytes (no NUL needed).
    pub name_utf8: *const u8,
    /// See `name_utf8`.
    pub name_len: usize,
    /// The plugin's version ("1.2.0"), as `version_len` UTF-8 bytes.
    pub version_utf8: *const u8,
    /// See `version_utf8`.
    pub version_len: usize,
    /// Inclusive range of host [`ABI_VERSION`]s this plugin supports.
    pub min_host_abi: u32,
    /// See `min_host_abi`.
    pub max_host_abi: u32,
    /// Makes a decoder, if the plugin brings one.
    pub create_decoder: Option<unsafe extern "C" fn() -> ServiceHandle<DecoderVtable>>,
    /// Makes an audio effect, if the plugin brings one.
    pub create_dsp: Option<unsafe extern "C" fn() -> ServiceHandle<DspVtable>>,
    /// Makes an output, if the plugin brings one.
    pub create_output: Option<unsafe extern "C" fn() -> ServiceHandle<OutputVtable>>,
}

// A plugin's `PluginManifest` is declared as a `'static` so this is always
// read-only, immutable, process-lifetime data -- the raw pointer fields
// (`name_utf8`/`version_utf8`) are never mutated, so sharing the manifest
// across threads is sound despite raw pointers not being `Sync` by default.
unsafe impl Sync for PluginManifest {}

/// Every plugin `cdylib` exports exactly one symbol with this signature, named
/// [`PLUGIN_ENTRY_SYMBOL`]. The host passes its own [`ABI_VERSION`] in; the
/// plugin returns `null` if it can't support that version, otherwise a
/// pointer to a `'static` [`PluginManifest`].
pub type PluginEntryFn = unsafe extern "C" fn(host_abi_version: u32) -> *const PluginManifest;

/// The name of the one symbol a plugin library exports (see [`PluginEntryFn`]).
pub const PLUGIN_ENTRY_SYMBOL: &str = "openbar5000_plugin_entry";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_version_packs_major_over_minor() {
        assert_eq!(abi_major(ABI_VERSION), ABI_VERSION_MAJOR);
        assert_eq!(ABI_VERSION & 0xffff, ABI_VERSION_MINOR as u32);
        assert_eq!(abi_major((3 << 16) | 7), 3);
    }

    #[test]
    fn a_header_says_which_fields_its_struct_has() {
        let header = AbiHeader::new(std::mem::size_of::<DspVtable>());
        assert_eq!(header.abi_version, ABI_VERSION);
        assert!(header.has_field(std::mem::size_of::<DspVtable>()));
        assert!(header.has_field(std::mem::size_of::<AbiHeader>()));
        // A field past the end of what the builder knew isn't there.
        assert!(!header.has_field(std::mem::size_of::<DspVtable>() + 1));
    }
}
