//! Finding the music in a folder.

use std::path::{Path, PathBuf};

/// File extensions recognized as playable audio, shared between the file
/// picker's filter and folder scanning so both stay in sync.
pub const AUDIO_EXTENSIONS: &[&str] = &[
    "flac", "mp3", "wav", "ogg", "oga", "opus", "m4a", "aac", "aif", "aiff", "aifc", "caf", "mka", "webm", "mp2",
];

/// Whether `path` is of a type that plays: built in, or added by a plugin
/// (see `crate::formats`).
pub(crate) fn has_audio_extension(path: &Path) -> bool {
    let built_in = path
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| AUDIO_EXTENSIONS.iter().any(|known| known.eq_ignore_ascii_case(ext)));
    built_in || crate::formats::plugin_plays(path)
}

/// Whether `path` is an audio file the player plays, by its type: the
/// built-in ones and those plugins add.
pub fn is_audio_file(path: &Path) -> bool {
    has_audio_extension(path)
}

/// What File › Open offers now: [`OPENABLE_EXTENSIONS`] and the types
/// plugins add.
pub fn openable_extensions() -> Vec<String> {
    let mut all: Vec<String> = OPENABLE_EXTENSIONS.iter().map(|e| e.to_string()).collect();
    for extension in crate::formats::plugin_extensions() {
        if !all.contains(&extension) {
            all.push(extension);
        }
    }
    all
}

/// What File > Open offers of the built-in types: audio files, and CUE
/// sheets (see `crate::cue`). With the plugins' too: [`openable_extensions`].
pub const OPENABLE_EXTENSIONS: &[&str] = &[
    "flac", "mp3", "wav", "ogg", "oga", "opus", "m4a", "aac", "aif", "aiff", "aifc", "caf", "mka", "webm", "mp2", "cue",
];

/// Recursively collects every audio file under `dir`, sorted so the
/// resulting playlist order is predictable (alphabetical, depth-first). An
/// album ripped as one file with a CUE sheet is there as the sheet's songs,
/// in the file's place (see `crate::cue::expand_cue_sheets`). Hidden files
/// and folders are left out: a copy the tag writer is filling in
/// (`.Song.openbar5000-tmp.flac`), macOS's `._Song.mp3` sidecars, a
/// `.Trash` folder.
pub fn scan_audio_files(dir: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let mut pending_dirs = vec![dir.to_path_buf()];

    while let Some(current) = pending_dirs.pop() {
        let Ok(entries) = std::fs::read_dir(&current) else {
            continue;
        };
        for entry in entries.flatten() {
            if entry.file_name().to_string_lossy().starts_with('.') {
                continue;
            }
            let path = entry.path();
            if path.is_dir() {
                pending_dirs.push(path);
            } else if has_audio_extension(&path) || crate::cue::is_cue_sheet(&path) {
                files.push(path);
            }
        }
    }

    files.sort();
    crate::cue::expand_cue_sheets(files)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_audio_files_recursively_and_ignores_others() {
        let root =
            std::env::temp_dir().join(format!("openbar5000-scan-test-{}", std::process::id()));
        let nested = root.join("Artist/Album");
        std::fs::create_dir_all(&nested).unwrap();

        std::fs::write(root.join("top.flac"), b"").unwrap();
        std::fs::write(root.join("notes.txt"), b"").unwrap();
        std::fs::write(nested.join("track.MP3"), b"").unwrap();
        std::fs::write(nested.join("cover.jpg"), b"").unwrap();
        std::fs::write(nested.join(".track.openbar5000-tmp.MP3"), b"").unwrap();
        std::fs::write(nested.join("._track.MP3"), b"").unwrap();
        std::fs::create_dir_all(root.join(".Trash")).unwrap();
        std::fs::write(root.join(".Trash/old.flac"), b"").unwrap();

        let found = scan_audio_files(&root);
        std::fs::remove_dir_all(&root).unwrap();

        assert_eq!(found, vec![nested.join("track.MP3"), root.join("top.flac")]);
    }
}
