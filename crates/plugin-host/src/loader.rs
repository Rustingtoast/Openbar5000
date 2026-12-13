//! Loading one plugin library.

use crate::proxy::{DecoderProxy, DspProxy, OutputProxy};
use crate::proxy::SharedLibrary;
use libloading::Library;
use std::sync::Arc;
use plugin_api::abi::{self, PluginEntryFn, PluginManifest, ServiceHandle};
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
    /// Its manifest, or a service it made, is missing (a null vtable) or
    /// smaller than this app's ABI needs: built against an older ABI with
    /// fewer fields, or broken. Nothing in it is called.
    Incomplete {
        /// What: `"manifest"`, `"decoder"`, `"effect"` or `"output"`.
        what: &'static str,
    },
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
            Self::Incomplete { what } => {
                write!(f, "plugin's {what} is missing or built for an older ABI")
            }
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
    /// Makes more of its decoder, one for each song opened: see
    /// [`DecoderFactory`].
    pub decoders: Option<DecoderFactory>,
    /// Its audio effect, if it brings one.
    pub dsp: Option<DspProxy>,
    /// Its output, if it brings one.
    pub output: Option<OutputProxy>,
    // Each proxy holds the library too, so taking one away (an effect to
    // the playback thread) keeps it loaded for as long as that one lives.
    // `None` for a plugin compiled in (the tests').
    _library: Option<SharedLibrary>,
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

    let entry: PluginEntryFn = *library
        .get::<PluginEntryFn>(abi::PLUGIN_ENTRY_SYMBOL.as_bytes())
        .map_err(|_| LoadError::MissingEntrySymbol)?;

    from_entry(entry, Some(library))
}

/// The plugin `entry` describes, its services made. `library`, which
/// `entry` and everything it returns live in, is kept loaded for as long as
/// the plugin and each of its services is (`None` for one compiled in, as
/// in the tests).
///
/// # Safety
/// As [`load_plugin`]: `entry` must keep to the plugin ABI. What a plugin
/// can get wrong and still be told apart is turned down before it's
/// called: a null manifest, versions this app isn't in, and a manifest or
/// a vtable missing or smaller than this ABI's.
unsafe fn from_entry(entry: PluginEntryFn, library: Option<SharedLibrary>) -> Result<LoadedPlugin, LoadError> {
    let manifest_ptr = entry(abi::ABI_VERSION);
    if manifest_ptr.is_null() {
        return Err(LoadError::NullManifest);
    }
    // The header first: what follows it is only there if it says so.
    let header = (*manifest_ptr).header;
    if !header.has_field(std::mem::size_of::<PluginManifest>()) {
        return Err(LoadError::Incomplete { what: "manifest" });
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

    // A service turned down is dropped by its proxy, freed by its plugin;
    // one with no usable vtable can't be (there's no `destroy` to call),
    // and is left to the plugin.
    let decoder = match manifest.create_decoder {
        Some(create) => {
            let handle = checked(create(), "decoder")?;
            Some(DecoderProxy::new(handle, library.clone()))
        }
        None => None,
    };
    let decoders = manifest.create_decoder.map(|create| DecoderFactory { create, library: library.clone() });
    let dsp = match manifest.create_dsp {
        Some(create) => Some(DspProxy::new(checked(create(), "effect")?, library.clone())),
        None => None,
    };
    let output = match manifest.create_output {
        Some(create) => Some(OutputProxy::new(checked(create(), "output")?, library.clone())),
        None => None,
    };

    Ok(LoadedPlugin {
        name,
        version,
        decoder,
        decoders,
        dsp,
        output,
        _library: library,
    })
}

/// Makes a plugin's decoders: the player opens many songs at once (the one
/// playing, the next crossfading in, waveforms, loudness), each with a
/// decoder of its own. Each holds the library, which stays loaded while any
/// of them lives.
#[derive(Clone)]
pub struct DecoderFactory {
    create: unsafe extern "C" fn() -> ServiceHandle<abi::DecoderVtable>,
    library: Option<SharedLibrary>,
}

impl DecoderFactory {
    /// A new decoder, or `None` if the plugin gave one this ABI can't call.
    pub fn make(&self) -> Option<DecoderProxy> {
        // SAFETY: `create` is the plugin's, checked at load as `from_entry`
        // checks it; the handle is checked as there before it's used.
        unsafe { checked((self.create)(), "decoder").ok().map(|handle| DecoderProxy::new(handle, self.library.clone())) }
    }
}

impl fmt::Debug for DecoderFactory {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("DecoderFactory")
    }
}

/// `handle`, if its vtable is there and has every field this ABI calls.
/// Every vtable starts with its [`abi::AbiHeader`].
unsafe fn checked<V>(handle: ServiceHandle<V>, what: &'static str) -> Result<ServiceHandle<V>, LoadError> {
    if handle.vtable.is_null() {
        return Err(LoadError::Incomplete { what });
    }
    let header = *(handle.vtable as *const abi::AbiHeader);
    if !header.has_field(std::mem::size_of::<V>()) {
        return Err(LoadError::Incomplete { what });
    }
    Ok(handle)
}

unsafe fn read_manifest_str(ptr: *const u8, len: usize) -> String {
    if ptr.is_null() || len == 0 {
        return String::new();
    }
    let slice = std::slice::from_raw_parts(ptr, len);
    String::from_utf8_lossy(slice).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake;
    use plugin_api::{Decoder, Dsp, OutputSink};

    fn load(entry: PluginEntryFn) -> Result<LoadedPlugin, LoadError> {
        unsafe { from_entry(entry, None) }
    }

    #[test]
    fn a_plugin_brings_its_name_version_and_services() {
        let mut plugin = load(fake::entry_all).unwrap();
        assert_eq!((plugin.name.as_str(), plugin.version.as_str()), ("fake", "1.2.3"));
        assert_eq!(plugin.decoder.as_mut().unwrap().open(Path::new("a.x")).unwrap().sample_rate, 44_100);
        assert_eq!(plugin.dsp.as_ref().unwrap().name(), "Fake");
        assert!(plugin.output.as_mut().unwrap().configure(48_000, 2).is_ok());
        // A service taken out works on after the plugin is gone.
        let mut dsp = plugin.dsp.take().unwrap();
        drop(plugin);
        let mut samples = [0.25f32; 4];
        dsp.process(&mut samples, 2);
        assert_eq!(samples, [0.5; 4]);
    }

    #[test]
    fn a_plugins_decoders_are_made_one_for_each_song_and_outlive_it() {
        let plugin = load(fake::entry_all).unwrap();
        let factory = plugin.decoders.clone().unwrap();
        drop(plugin);
        let (mut one, mut two) = (factory.make().unwrap(), factory.make().unwrap());
        assert_eq!(one.open(Path::new("a.x")).unwrap().sample_rate, 44_100);
        assert_eq!(two.open(Path::new("b.x")).unwrap().sample_rate, 44_100);
        assert!(load(fake::entry_nothing).unwrap().decoders.is_none());
    }

    #[test]
    fn a_plugin_may_bring_nothing_and_no_name() {
        let plugin = load(fake::entry_nothing).unwrap();
        assert!(plugin.decoder.is_none() && plugin.decoders.is_none() && plugin.dsp.is_none() && plugin.output.is_none());
        assert_eq!(plugin.name, "");
        // A version that isn't UTF-8 is shown as best it can be.
        assert_eq!(plugin.version, "\u{fffd}\u{fffd}");
    }

    #[test]
    fn a_plugin_that_turns_the_host_down_isnt_loaded() {
        assert!(matches!(load(fake::entry_null), Err(LoadError::NullManifest)));
    }

    #[test]
    fn a_plugin_for_other_abi_versions_isnt_loaded() {
        for entry in [fake::entry_too_new as PluginEntryFn, fake::entry_too_old] {
            match load(entry) {
                Err(LoadError::AbiRejected { host, .. }) => assert_eq!(host, abi::ABI_VERSION),
                other => panic!("loaded: {:?}", other.err()),
            }
        }
    }

    #[test]
    fn a_plugin_with_missing_parts_isnt_called_into() {
        for (entry, part) in [
            (fake::entry_short_manifest as PluginEntryFn, "manifest"),
            (fake::entry_dsp_without_vtable, "effect"),
            (fake::entry_short_dsp, "effect"),
        ] {
            match load(entry) {
                Err(LoadError::Incomplete { what }) => assert_eq!(what, part),
                other => panic!("loaded: {:?}", other.err()),
            }
        }
    }

    #[test]
    fn a_file_that_isnt_a_plugin_isnt_loaded() {
        let dir = std::env::temp_dir().join(format!("plugin-host-loader-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(format!("junk.{}", std::env::consts::DLL_EXTENSION));
        std::fs::write(&path, b"not a library").unwrap();
        assert!(matches!(unsafe { load_plugin(&path) }, Err(LoadError::Io(_))));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_library_that_isnt_a_plugin_isnt_loaded() {
        // A system library every machine has, without the entry point.
        #[cfg(target_os = "linux")]
        let system = "libc.so.6";
        #[cfg(target_os = "macos")]
        let system = "/usr/lib/libSystem.B.dylib";
        #[cfg(windows)]
        let system = "kernel32.dll";
        assert!(matches!(unsafe { load_plugin(Path::new(system)) }, Err(LoadError::MissingEntrySymbol)));
    }

    #[test]
    fn every_load_error_says_what_went_wrong() {
        let errors = [
            (LoadError::Io("gone".into()), "gone"),
            (LoadError::MissingEntrySymbol, abi::PLUGIN_ENTRY_SYMBOL),
            (LoadError::AbiRejected { plugin_min: 2, plugin_max: 3, host: 1 }, "2..=3, host is 1"),
            (LoadError::NullManifest, "null manifest"),
            (LoadError::Incomplete { what: "output" }, "output"),
        ];
        for (error, says) in errors {
            assert!(error.to_string().contains(says), "{error}");
            let _: &dyn std::error::Error = &error;
        }
    }
}
