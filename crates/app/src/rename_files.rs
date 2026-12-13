//! Renaming files by their tags (a song's right-click › Rename by Tags…),
//! with foobar2000's pattern syntax: `%artist% - %title%`, and `[...]`
//! for a part left out when a field in it is empty
//! (`[%discnumber%.]%tracknumber% %title%`).
//!
//! Files are renamed where they are, with their `.lrc`, and everything the
//! app keeps about them -- playlists, library, play statistics, loudness,
//! a record's look -- follows them (see `Store::rename_paths`).

use engine::{Track, TrackMetadata};
use std::path::{Path, PathBuf};

/// The pattern the dialog starts with.
pub const DEFAULT_PATTERN: &str = "[%discnumber%.]%tracknumber% - %title%";

/// The fields a pattern can use, for the dialog's hint.
pub const FIELDS: &str = "%title% %artist% %albumartist% %album% %tracknumber% %discnumber% %date% %year% %genre% %composer% %filename%";

/// `field`'s value for a song; `None` for a field there's no such thing as.
fn field(name: &str, metadata: &TrackMetadata, path: &Path) -> Option<String> {
    Some(match name {
        "title" => metadata.title.clone(),
        "artist" => metadata.artist.clone(),
        "albumartist" | "album artist" => {
            if metadata.album_artist.trim().is_empty() { metadata.artist.clone() } else { metadata.album_artist.clone() }
        }
        "album" => metadata.album.clone(),
        "tracknumber" => metadata.track_number.map(|n| format!("{n:02}")).unwrap_or_default(),
        "discnumber" => metadata.disc_number.map(|n| n.to_string()).unwrap_or_default(),
        "date" => metadata.date.clone(),
        "year" => metadata.date.trim().chars().take(4).filter(char::is_ascii_digit).collect(),
        "genre" => metadata.genre.clone(),
        "composer" => metadata.composer.clone(),
        "filename" => path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default(),
        _ => return None,
    })
}

/// What `pattern` says for a song: its fields filled in, `[...]` parts
/// with an empty field left out. An unknown field is an error.
pub fn format(pattern: &str, metadata: &TrackMetadata, path: &Path) -> Result<String, String> {
    /// Fills `text` in, and says whether every field in it had a value.
    fn fill(text: &str, metadata: &TrackMetadata, path: &Path) -> Result<(String, bool), String> {
        let (mut out, mut all_there) = (String::new(), true);
        let mut rest = text;
        while let Some(at) = rest.find(['%', '[']) {
            out.push_str(&rest[..at]);
            let after = &rest[at + 1..];
            if rest[at..].starts_with('%') {
                let end = after.find('%').ok_or("a % with no % to close it")?;
                let name = after[..end].trim().to_lowercase();
                let value = field(&name, metadata, path).ok_or_else(|| format!("there's no %{name}%; use {FIELDS}"))?;
                all_there &= !value.trim().is_empty();
                out.push_str(value.trim());
                rest = &after[end + 1..];
            } else {
                // The matching ], nested ones skipped.
                let mut depth = 1;
                let end = after
                    .char_indices()
                    .find(|&(_, c)| {
                        depth += match c {
                            '[' => 1,
                            ']' => -1,
                            _ => 0,
                        };
                        depth == 0
                    })
                    .map(|(i, _)| i)
                    .ok_or("a [ with no ] to close it")?;
                let (inner, complete) = fill(&after[..end], metadata, path)?;
                if complete {
                    out.push_str(&inner);
                }
                rest = &after[end + 1..];
            }
        }
        out.push_str(rest);
        Ok((out, all_there))
    }
    Ok(fill(pattern, metadata, path)?.0)
}

/// Where `track` goes under `pattern`: its folder, the new name, its own
/// extension. An error says why not (and nothing is to be done when the
/// name is already the one it has: `Ok(None)`).
pub fn target(pattern: &str, track: &Track) -> Result<Option<PathBuf>, String> {
    if engine::cue_track(&track.path).is_some() {
        return Err("is a song of a CUE album, not a file of its own".into());
    }
    let name = engine::safe_file_name(&format(pattern, &track.metadata, &track.path)?);
    if name.is_empty() {
        return Err("would have no name: its tags are empty".into());
    }
    let mut file = name;
    if let Some(extension) = track.path.extension() {
        file.push('.');
        file.push_str(&extension.to_string_lossy());
    }
    let target = track.path.with_file_name(file);
    Ok((target != track.path).then_some(target))
}

/// What a rename did.
#[derive(Debug, Default)]
pub struct Renamed {
    /// Each file's old and new path.
    pub moved: Vec<(PathBuf, PathBuf)>,
    /// The songs that weren't renamed, with why.
    pub failed: Vec<(PathBuf, String)>,
}

/// Renames `tracks` by `pattern`: each where it is, its `.lrc` with it.
/// A name that's taken -- by a file already there, or another of these --
/// is left alone and said.
pub fn rename(pattern: &str, tracks: &[Track]) -> Renamed {
    let mut done = Renamed::default();
    for track in tracks {
        let target = match target(pattern, track) {
            Ok(Some(target)) => target,
            Ok(None) => continue,
            Err(e) => {
                done.failed.push((track.path.clone(), e));
                continue;
            }
        };
        // A different file of that name: never written over. (The same
        // file, its name's case changed on a system that ignores case, is
        // fine.)
        let same_file = target.exists() && same_file(&track.path, &target);
        if target.exists() && !same_file {
            let name = target.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            done.failed.push((track.path.clone(), format!("would be named {name}, which is taken")));
            continue;
        }
        if let Err(e) = std::fs::rename(&track.path, &target) {
            done.failed.push((track.path.clone(), format!("couldn't be renamed: {e}")));
            continue;
        }
        // Its lyrics, kept next to it under its name.
        let (old_lyrics, new_lyrics) = (track.path.with_extension("lrc"), target.with_extension("lrc"));
        if old_lyrics.is_file() && !new_lyrics.exists() {
            let _ = std::fs::rename(&old_lyrics, &new_lyrics);
        }
        done.moved.push((track.path.clone(), target));
    }
    done
}

/// Whether `a` and `b` are one file (on a system that ignores case, two
/// spellings of one name).
fn same_file(a: &Path, b: &Path) -> bool {
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

/// A few songs' names before and after, for the dialog: "old → new", or
/// why not.
pub fn preview(pattern: &str, tracks: &[Track], lines: usize) -> String {
    let name = |path: &Path| path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let mut text: Vec<String> = tracks
        .iter()
        .take(lines)
        .map(|track| match target(pattern, track) {
            Ok(Some(target)) => format!("{}  \u{2192}  {}", name(&track.path), name(&target)),
            Ok(None) => format!("{}  (as it is)", name(&track.path)),
            Err(e) => format!("{}: {e}", name(&track.path)),
        })
        .collect();
    if tracks.len() > lines {
        text.push(format!("\u{2026} and {} more", tracks.len() - lines));
    }
    text.join("\n")
}

/// What a finished rename says.
pub fn summary(done: &Renamed) -> String {
    let files = |n: usize| if n == 1 { "1 file".to_string() } else { format!("{n} files") };
    match done.failed.first() {
        None if done.moved.is_empty() => "Nothing to rename: the names are already those.".to_string(),
        None => format!("{} renamed.", files(done.moved.len())),
        Some((path, e)) => {
            let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            format!("{} renamed; {} not ({name} {e}).", files(done.moved.len()), files(done.failed.len()))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn song(path: &str, title: &str, number: Option<u32>, disc: Option<u32>) -> Track {
        let mut track = Track { path: PathBuf::from(path), metadata: TrackMetadata::default() };
        track.metadata.title = title.into();
        track.metadata.artist = "Band".into();
        track.metadata.album = "Album".into();
        track.metadata.track_number = number;
        track.metadata.disc_number = disc;
        track.metadata.date = "1999-05-01".into();
        track
    }

    #[test]
    fn patterns_fill_in_and_leave_out() {
        let one = song("/m/x.flac", "One", Some(3), Some(2));
        let f = |pattern: &str, track: &Track| format(pattern, &track.metadata, &track.path).unwrap();
        assert_eq!(f(DEFAULT_PATTERN, &one), "2.03 - One");
        assert_eq!(f(DEFAULT_PATTERN, &song("/m/x.flac", "One", Some(3), None)), "03 - One", "no disc: [..] left out");
        assert_eq!(f("%artist% - %album% (%year%) - %TITLE%", &one), "Band - Album (1999) - One");
        assert_eq!(f("[%genre% - ]%filename%", &one), "x", "nested text left out with its empty field");
        assert_eq!(f("[[%discnumber%-]%tracknumber%. ]%title%", &one), "2-03. One");
        assert!(format("%mood%", &one.metadata, &one.path).unwrap_err().contains("no %mood%"));
        assert!(format("%title", &one.metadata, &one.path).is_err());
        assert!(format("[%title%", &one.metadata, &one.path).is_err());
    }

    #[test]
    fn names_are_cleaned_and_cue_songs_left_alone() {
        let odd = song("/m/x.mp3", "What? A/B: \"C\"...", Some(1), None);
        assert_eq!(target("%title%", &odd).unwrap(), Some(PathBuf::from("/m/What_ A_B_ _C_.mp3")));
        assert_eq!(target("%filename%", &odd).unwrap(), None, "the name it has");
        assert!(target("%genre%", &odd).unwrap_err().contains("no name"));
        let named = |title: &str| target("%title%", &song("/m/x.mp3", title, None, None)).unwrap().unwrap();
        assert_eq!(named(".38 Special"), PathBuf::from("/m/38 Special.mp3"), "not a hidden file");
        assert_eq!(named("nul"), PathBuf::from("/m/nul_.mp3"), "not a Windows device");
        assert_eq!(named("COM1"), PathBuf::from("/m/COM1_.mp3"));
        assert_eq!(named("Common"), PathBuf::from("/m/Common.mp3"));
    }

    #[test]
    fn files_are_renamed_with_their_lyrics_and_never_over_another() {
        let dir = std::env::temp_dir().join(format!("openbar5000-rename-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = |name: &str| dir.join(name).to_string_lossy().into_owned();
        for name in ["a.mp3", "a.lrc", "b.mp3", "c.mp3", "01 - Taken.mp3"] {
            std::fs::write(dir.join(name), name).unwrap();
        }
        let tracks = [
            song(&path("a.mp3"), "First", Some(2), None),
            song(&path("b.mp3"), "Taken", Some(1), None),
            song(&path("c.mp3"), "First", Some(2), None),
        ];
        let done = rename(DEFAULT_PATTERN, &tracks);
        assert_eq!(done.moved, [(dir.join("a.mp3"), dir.join("02 - First.mp3"))]);
        assert_eq!(std::fs::read_to_string(dir.join("02 - First.mp3")).unwrap(), "a.mp3");
        assert_eq!(std::fs::read_to_string(dir.join("02 - First.lrc")).unwrap(), "a.lrc", "its lyrics along");
        assert_eq!(std::fs::read_to_string(dir.join("01 - Taken.mp3")).unwrap(), "01 - Taken.mp3", "not written over");
        assert_eq!(done.failed.len(), 2, "{:?}", done.failed);
        assert!(done.failed.iter().all(|(_, e)| e.contains("taken")));
        assert_eq!(summary(&done), "1 file renamed; 2 files not (b.mp3 would be named 01 - Taken.mp3, which is taken).");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_preview_shows_a_few() {
        let tracks: Vec<Track> = (1..=7).map(|n| song(&format!("/m/{n}.flac"), &format!("Song {n}"), Some(n), None)).collect();
        let text = preview("%tracknumber% %title%", &tracks, 5);
        assert!(text.starts_with("1.flac  \u{2192}  01 Song 1.flac\n"), "{text}");
        assert!(text.ends_with("\u{2026} and 2 more"), "{text}");
    }
}
