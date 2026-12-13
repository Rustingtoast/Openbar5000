//! Loads native plugins: finds their libraries ([`plugin_search_dirs`],
//! [`PluginRegistry`]), checks they speak this build's ABI
//! ([`load_plugin`]), and wraps what they bring as the `plugin-api` traits,
//! so the engine uses a plugin's decoder, effect or output as it uses its
//! own.

#![warn(missing_docs)]

#[cfg(test)]
mod fake;
mod loader;
mod paths;
mod proxy;
mod registry;

pub use loader::{load_plugin, DecoderFactory, LoadError, LoadedPlugin};
pub use paths::plugin_search_dirs;
pub use registry::PluginRegistry;
