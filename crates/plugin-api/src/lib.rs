//! What native Openbar5000 plugins are made of: the traits a decoder, an
//! audio effect and an output implement ([`Decoder`], [`Dsp`],
//! [`OutputSink`]), the format their audio comes in ([`AudioInfo`]), their
//! errors, and the C ABI a plugin library exports them through
//! ([`abi`]).
//!
//! The app's built-in decoder and output implement the same traits, so the
//! engine handles its own and a plugin's alike. A plugin is a `cdylib`
//! exporting [`abi::PLUGIN_ENTRY_SYMBOL`]; `plugin-host` loads it and wraps
//! its vtables back into these traits. `plugins/gain-dsp` is a complete
//! example, and docs/plugins.md ("Native audio effects") the guide.

#![warn(missing_docs)]

pub mod abi;
mod decoder;
mod dsp;
mod error;
mod output;
mod types;

pub use decoder::Decoder;
pub use dsp::Dsp;
pub use error::{DecodeError, OutputError};
pub use output::OutputSink;
pub use types::AudioInfo;
