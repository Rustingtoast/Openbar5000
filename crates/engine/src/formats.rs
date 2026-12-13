//! Formats added by plugins: a plugin names the file types it plays (by
//! extension) and gives a way to make a decoder for them. A song of such a
//! type is opened by the plugin's decoder; the library scan and File › Open
//! take its type in like a built-in one.
//!
//! A plugin later in the load order wins a type two of them claim, and one
//! can take over a built-in type too ("mp3"): what can't be opened by the
//! plugin's decoder is still tried with the built-in one, so a plugin that
//! fails never leaves a song unplayable that played before.

use std::path::Path;
use std::sync::{Arc, RwLock};

use crate::Decoder;

/// Makes a new decoder for a plugin's format: one for each song opened
/// (playing, the next song crossfading in, its waveform, its loudness...).
/// `None` if the plugin couldn't make one.
pub type DecoderMaker = Arc<dyn Fn() -> Option<Box<dyn Decoder>> + Send + Sync>;

struct Format {
    /// The plugin's id, to take its formats away again.
    owner: String,
    /// Lowercase, without the dot.
    extensions: Vec<String>,
    make: DecoderMaker,
}

/// In load order: later ones win.
static FORMATS: RwLock<Vec<Format>> = RwLock::new(Vec::new());

fn formats() -> std::sync::RwLockReadGuard<'static, Vec<Format>> {
    // A panic elsewhere while it was held leaves the list as it was.
    FORMATS.read().unwrap_or_else(|e| e.into_inner())
}

/// Adds plugin `owner`'s format: files ending in `extensions` ("tone",
/// ".tone" or "TONE" alike) are opened with what `make` makes.
pub fn register_format(owner: &str, extensions: &[String], make: DecoderMaker) {
    let extensions: Vec<String> = extensions
        .iter()
        .map(|e| e.trim().trim_start_matches('.').to_ascii_lowercase())
        .filter(|e| !e.is_empty())
        .collect();
    if extensions.is_empty() {
        return;
    }
    let mut list = FORMATS.write().unwrap_or_else(|e| e.into_inner());
    list.push(Format { owner: owner.to_string(), extensions, make });
}

/// Takes away every format plugin `owner` added.
pub fn unregister_formats(owner: &str) {
    FORMATS.write().unwrap_or_else(|e| e.into_inner()).retain(|f| f.owner != owner);
}

/// Every type plugins add, lowercase and once each, in load order.
pub fn plugin_extensions() -> Vec<String> {
    let mut all: Vec<String> = Vec::new();
    for format in formats().iter() {
        for extension in &format.extensions {
            if !all.contains(extension) {
                all.push(extension.clone());
            }
        }
    }
    all
}

/// Whether a plugin plays files like `path`.
pub(crate) fn plugin_plays(path: &Path) -> bool {
    extension(path).is_some_and(|ext| formats().iter().any(|f| f.extensions.contains(&ext)))
}

/// A plugin's decoder for `path`, if a plugin plays its type (the last
/// to claim it).
pub(crate) fn plugin_decoder(path: &Path) -> Option<Box<dyn Decoder>> {
    let ext = extension(path)?;
    let make = formats().iter().rev().find(|f| f.extensions.contains(&ext)).map(|f| f.make.clone())?;
    // Made outside the lock: a plugin taking its time holds no one up.
    make()
}

fn extension(path: &Path) -> Option<String> {
    path.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{AudioInfo, DecodeError};
    use std::time::Duration;

    struct Named(&'static str);
    impl Decoder for Named {
        fn open(&mut self, _: &Path) -> Result<AudioInfo, DecodeError> {
            Err(DecodeError::IoError(self.0.into()))
        }
        fn next_frame(&mut self, _: &mut [f32]) -> Result<usize, DecodeError> {
            Ok(0)
        }
        fn seek(&mut self, _: Duration) -> Result<(), DecodeError> {
            Ok(())
        }
        fn info(&self) -> AudioInfo {
            AudioInfo { sample_rate: 1, channels: 1, bits_per_sample: 16, duration_ms: 0 }
        }
    }

    fn which(path: &str) -> Option<String> {
        let mut decoder = plugin_decoder(Path::new(path))?;
        Some(match decoder.open(Path::new(path)) {
            Err(DecodeError::IoError(name)) => name,
            _ => unreachable!(),
        })
    }

    #[test]
    fn a_plugins_format_is_its_until_it_goes_and_the_later_one_wins() {
        register_format("formats-test-a", &[".ZZA".into(), "zzb".into(), " ".into()], Arc::new(|| Some(Box::new(Named("a")))));
        register_format("formats-test-b", &["zzb".into()], Arc::new(|| Some(Box::new(Named("b")))));
        assert_eq!(which("/m/x.zza").as_deref(), Some("a"));
        assert_eq!(which("/m/x.ZZB").as_deref(), Some("b"), "the later plugin");
        assert!(plugin_plays(Path::new("x.Zza")) && !plugin_plays(Path::new("x.zzc")));
        let extensions = plugin_extensions();
        assert!(extensions.contains(&"zza".to_string()) && !extensions.contains(&String::new()));

        unregister_formats("formats-test-b");
        assert_eq!(which("/m/x.zzb").as_deref(), Some("a"), "back to the one before");
        unregister_formats("formats-test-a");
        assert!(which("/m/x.zza").is_none());
        assert!(!plugin_extensions().iter().any(|e| e.starts_with("zz")));
    }
}
