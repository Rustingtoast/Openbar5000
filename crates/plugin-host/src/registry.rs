//! Every native plugin there is, loaded.

use crate::loader::{load_plugin, LoadedPlugin};
use crate::paths::plugin_search_dirs;

#[cfg(target_os = "windows")]
const PLUGIN_EXTENSION: &str = "dll";
#[cfg(target_os = "macos")]
const PLUGIN_EXTENSION: &str = "dylib";
#[cfg(all(unix, not(target_os = "macos")))]
const PLUGIN_EXTENSION: &str = "so";

/// Discovers and loads every plugin `cdylib` found in the platform plugin
/// directories (see [`plugin_search_dirs`]). A plugin that fails to load
/// (bad ABI, missing entry point, etc.) is logged and skipped rather than
/// failing the whole scan.
pub struct PluginRegistry {
    plugins: Vec<LoadedPlugin>,
}

impl PluginRegistry {
    /// Loads the plugins in [`plugin_search_dirs`].
    pub fn scan() -> Self {
        Self::scan_dirs(plugin_search_dirs())
    }

    /// Loads the plugins in `dirs`: every library in them, not in their
    /// folders. A folder that isn't there is passed over.
    pub fn scan_dirs(dirs: impl IntoIterator<Item = std::path::PathBuf>) -> Self {
        let mut plugins = Vec::new();

        for dir in dirs {
            let Ok(entries) = std::fs::read_dir(&dir) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if path.extension().and_then(|e| e.to_str()) != Some(PLUGIN_EXTENSION) {
                    continue;
                }
                // Safety: we only load files with the platform's native
                // library extension from our own plugin directories; the ABI
                // negotiation inside `load_plugin` rejects anything that
                // doesn't speak our entry-point protocol.
                match unsafe { load_plugin(&path) } {
                    Ok(plugin) => {
                        tracing::info!(
                            "loaded plugin: {} {} ({})",
                            plugin.name,
                            plugin.version,
                            path.display()
                        );
                        plugins.push(plugin);
                    }
                    Err(e) => tracing::warn!("skipping plugin {}: {e}", path.display()),
                }
            }
        }

        Self { plugins }
    }

    /// The plugins loaded.
    pub fn loaded(&self) -> &[LoadedPlugin] {
        &self.plugins
    }

    /// The plugins, to take their services out of.
    pub fn into_loaded(self) -> Vec<LoadedPlugin> {
        self.plugins
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use plugin_api::Dsp;
    use std::path::PathBuf;

    /// The example effect (`plugins/gain-dsp`), built beside the test
    /// binary's folder: by `cargo test --workspace`, or here if not.
    fn built_gain_dsp() -> PathBuf {
        let exe = std::env::current_exe().unwrap();
        let target = exe.parent().unwrap().parent().unwrap();
        let name = format!("{}gain_dsp.{}", std::env::consts::DLL_PREFIX, std::env::consts::DLL_EXTENSION);
        let find = || [target.join(&name), target.join("deps").join(&name)].into_iter().find(|p| p.is_file());
        if let Some(found) = find() {
            return found;
        }
        let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
        let built = std::process::Command::new(cargo)
            .args(["build", "-p", "gain-dsp", "--target-dir"])
            .arg(target.parent().unwrap())
            .current_dir(env!("CARGO_MANIFEST_DIR"))
            .status()
            .is_ok_and(|status| status.success());
        assert!(built, "couldn't build the example effect (cargo build -p gain-dsp)");
        find().expect("built the example effect, but it isn't where it should be")
    }

    #[test]
    fn a_scan_loads_the_plugins_and_passes_over_the_rest() {
        let dir = std::env::temp_dir().join(format!("plugin-host-registry-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join(format!("folder.{PLUGIN_EXTENSION}"))).unwrap();
        std::fs::copy(built_gain_dsp(), dir.join(format!("gain.{PLUGIN_EXTENSION}"))).unwrap();
        std::fs::write(dir.join(format!("broken.{PLUGIN_EXTENSION}")), b"not a library").unwrap();
        std::fs::write(dir.join("notes.txt"), b"not a plugin").unwrap();

        let registry = PluginRegistry::scan_dirs([dir.join("missing"), dir.clone()]);
        let names: Vec<_> = registry.loaded().iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["gain-dsp"]);

        // Its effect works once taken out of the registry.
        let mut plugins = registry.into_loaded();
        let mut dsp = plugins[0].dsp.take().unwrap();
        drop(plugins);
        let mut samples = [1.0f32, -0.5];
        dsp.process(&mut samples, 2);
        assert_eq!(samples, [0.8, -0.4]);
        drop(dsp);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
