//! Loading one plugin library.

use crate::proxy::{DecoderProxy, DspProxy, OutputProxy};
use crate::proxy::SharedLibrary;
use libloading::{Library, Symbol};
use std::sync::Arc;
use plugin_api::abi::{self, PluginEntryFn, PluginManifest};
use std::fmt;
use std::path::Path;

/// Why a plugin library couldn't be loaded.
#[derive(Debug)]
pub enum LoadError {
    /// The system couldn't load the library (not a library, built for
    /// another system, a library it needs missing).
    Io(String),
    /// It doesn't export [`abi::PLUGIN_ENTRY_SYMBOL`]: not an Openbar5000
    /// plugin.
    MissingEntrySymbol,
    /// It was built for other versions of the ABI than this app's.
    AbiRejected {
        /// The oldest host ABI it supports.
        plugin_min: u32,
        /// The newest host ABI it supports.
        plugin_max: u32,
        /// This app's ABI ([`abi::ABI_VERSION`]).
        host: u32,
    },
    /// Its entry point turned this app's ABI version down.
    NullManifest,
}

impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(msg) => write!(f, "failed to load plugin library: {msg}"),
            Self::MissingEntrySymbol => {
                write!(
                    f,
                    "plugin is missing the `{}` entry symbol",
                    abi::PLUGIN_ENTRY_SYMBOL
                )
            }
            Self::AbiRejected {
                plugin_min,
                plugin_max,
                host,
            } => write!(
                f,
                "plugin supports host ABI {plugin_min}..={plugin_max}, host is {host}"
            ),
            Self::NullManifest => write!(f, "plugin entry point returned a null manifest"),
        }
    }
}

impl std::error::Error for LoadError {}

/// A loaded plugin `cdylib` and the services it offers. Each proxy shares
/// the library, so one may be taken out and outlive this (an effect sent to
/// the playback thread): the library unloads once the last of them goes.
pub struct LoadedPlugin {
    /// Its name, as its manifest gives it.
    pub name: String,
    /// Its version, as its manifest gives it.
    pub version: String,
    /// Its decoder, if it brings one.
    pub decoder: Option<DecoderProxy>,
    /// Its audio effect, if it brings one.
    pub dsp: Option<DspProxy>,
    /// Its output, if it brings one.
    pub output: Option<OutputProxy>,
    // Each proxy holds the library too, so taking one away (an effect to
    // the playback thread) keeps it loaded for as long as that one lives.
    _library: SharedLibrary,
}

/// Loads a single plugin `cdylib` from `path`, negotiating the ABI version
/// and instantiating whichever services it exposes.
///
/// # Safety
/// `path` must point to a library that correctly implements the Openbar5000
/// plugin ABI (see [`plugin_api::abi`]) -- loading an arbitrary shared
/// library is inherently unsafe, since we're trusting it to honor the vtable
/// contract.
pub unsafe fn load_plugin(path: &Path) -> Result<LoadedPlugin, LoadError> {
    let library = Arc::new(Library::new(path).map_err(|e| LoadError::Io(e.to_string()))?);

    let entry: Symbol<PluginEntryFn> = library
        .get(abi::PLUGIN_ENTRY_SYMBOL.as_bytes())
        .map_err(|_| LoadError::MissingEntrySymbol)?;

    let manifest_ptr = entry(abi::ABI_VERSION);
    if manifest_ptr.is_null() {
        return Err(LoadError::NullManifest);
    }
    let manifest: &PluginManifest = &*manifest_ptr;

    if abi::ABI_VERSION < manifest.min_host_abi || abi::ABI_VERSION > manifest.max_host_abi {
        return Err(LoadError::AbiRejected {
            plugin_min: manifest.min_host_abi,
            plugin_max: manifest.max_host_abi,
            host: abi::ABI_VERSION,
        });
    }

    let name = read_manifest_str(manifest.name_utf8, manifest.name_len);
    let version = read_manifest_str(manifest.version_utf8, manifest.version_len);

    let decoder = manifest
        .create_decoder
        .map(|create| DecoderProxy::new(create(), Some(library.clone())));
    let dsp = manifest.create_dsp.map(|create| DspProxy::new(create(), Some(library.clone())));
    let output = manifest
        .create_output
        .map(|create| OutputProxy::new(create(), Some(library.clone())));

    Ok(LoadedPlugin {
        name,
        version,
        decoder,
        dsp,
        output,
        _library: library,
    })
}

unsafe fn read_manifest_str(ptr: *const u8, len: usize) -> String {
    if ptr.is_null() || len == 0 {
        return String::new();
    }
    let slice = std::slice::from_raw_parts(ptr, len);
    String::from_utf8_lossy(slice).into_owned()
}
