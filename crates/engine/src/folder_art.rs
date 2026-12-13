//! Cover art kept next to the music, for songs without their own: the
//! `cover.jpg` (or `folder.jpg`, `front.png`...) in an album's folder, as
//! rippers and other players save it -- most of all for albums ripped as
//! one WAV or APE file with a CUE sheet, which can't carry art inside.
//!
//! An album split into disc folders (`CD1`, `Disc 2`) has its art in the
//! folder above them, and that's looked in too. Each folder's listing is
//! looked at once, and again only once the folder changes.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::SystemTime;

/// The names a folder's cover goes by, the first found winning.
const NAMES: [&str; 5] = ["cover", "folder", "front", "album", "albumart"];
/// The images read, in order of preference.
const EXTENSIONS: [&str; 3] = ["jpg", "jpeg", "png"];
/// A bigger "cover" isn't one (a scan of a whole booklet, say).
const MAX_IMAGE_BYTES: u64 = 32 * 1024 * 1024;
/// Folders remembered before the memory starts over.
const CACHE_LIMIT: usize = 4096;

/// Each folder looked in: when it last changed then, and its cover.
type Seen = HashMap<PathBuf, (Option<SystemTime>, Option<PathBuf>)>;
static SEEN: Mutex<Option<Seen>> = Mutex::new(None);

/// The cover image in the folder of the song file at `path` (or the
/// folder above, for a disc folder), if there is one. A CUE song's
/// (`album.cue/3`) is in its sheet's folder.
pub fn folder_cover(path: &Path) -> Option<PathBuf> {
    let file = crate::cue::track_file(path);
    let dir = file.parent()?;
    cover_in(dir).or_else(|| {
        let name = dir.file_name()?.to_str()?;
        if is_disc_folder(name) {
            cover_in(dir.parent()?)
        } else {
            None
        }
    })
}

/// `CD1`, `CD 2`, `Disc 3`, `disk4`: a folder for one disc of an album.
pub(crate) fn is_disc_folder(name: &str) -> bool {
    let name = name.to_lowercase();
    ["cd", "disc", "disk"].iter().any(|prefix| {
        name.strip_prefix(prefix)
            .map(str::trim)
            .is_some_and(|rest| !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit()))
    })
}

fn cover_in(dir: &Path) -> Option<PathBuf> {
    let changed = std::fs::metadata(dir).and_then(|m| m.modified()).ok();
    {
        let seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((when, cover)) = seen.as_ref().and_then(|seen| seen.get(dir)) {
            if *when == changed && changed.is_some() {
                return cover.clone();
            }
        }
    }
    let cover = look_in(dir);
    let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    let seen = seen.get_or_insert_with(HashMap::new);
    if seen.len() >= CACHE_LIMIT {
        seen.clear();
    }
    seen.insert(dir.to_path_buf(), (changed, cover.clone()));
    cover
}

/// The best-named image in `dir`: by [`NAMES`], then [`EXTENSIONS`], any
/// case.
fn look_in(dir: &Path) -> Option<PathBuf> {
    let rank = |path: &Path| -> Option<(usize, usize)> {
        let stem = path.file_stem()?.to_str()?.to_lowercase();
        let extension = path.extension()?.to_str()?.to_lowercase();
        Some((NAMES.iter().position(|n| *n == stem)?, EXTENSIONS.iter().position(|e| *e == extension)?))
    };
    std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            let rank = rank(&path)?;
            let metadata = entry.metadata().ok()?;
            (metadata.is_file() && metadata.len() <= MAX_IMAGE_BYTES).then_some((rank, path))
        })
        .min_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)))
        .map(|(_, path)| path)
}

/// `path`'s image, and a key telling it apart from another or a changed
/// one (for caching what's decoded from it).
pub(crate) fn read_image(path: &Path) -> Option<(u64, Vec<u8>)> {
    use std::hash::{Hash, Hasher};
    let metadata = std::fs::metadata(path).ok()?;
    if metadata.len() > MAX_IMAGE_BYTES {
        return None;
    }
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    ("folder cover", path, metadata.len(), metadata.modified().ok()).hash(&mut hasher);
    Some((hasher.finish(), std::fs::read(path).ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("openbar5000-folder-art-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn the_best_named_image_is_the_cover() {
        let dir = scratch("names");
        for name in ["back.jpg", "Front.PNG", "notes.txt", "folder.jpeg", "song.flac"] {
            std::fs::write(dir.join(name), b"x").unwrap();
        }
        assert_eq!(folder_cover(&dir.join("song.flac")), Some(dir.join("folder.jpeg")), "folder before front");
        let _ = std::fs::remove_dir_all(&dir);

        let dir = scratch("names-2");
        std::fs::write(dir.join("Cover.png"), b"x").unwrap();
        std::fs::write(dir.join("cover.jpg"), b"x").unwrap();
        assert_eq!(folder_cover(&dir.join("a.flac")), Some(dir.join("cover.jpg")), "jpg before png");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_disc_folders_cover_is_the_albums() {
        let dir = scratch("discs");
        std::fs::create_dir_all(dir.join("CD 2")).unwrap();
        std::fs::write(dir.join("cover.jpg"), b"x").unwrap();
        assert_eq!(folder_cover(&dir.join("CD 2/01.flac")), Some(dir.join("cover.jpg")));
        std::fs::create_dir_all(dir.join("Bonus")).unwrap();
        assert_eq!(folder_cover(&dir.join("Bonus/01.flac")), None, "not a disc folder");
        assert_eq!(folder_cover(&dir.join("CD 2/album.cue/3")), Some(dir.join("cover.jpg")), "a CUE song's");
        assert!(is_disc_folder("Disc1") && is_disc_folder("disk 12") && !is_disc_folder("CD") && !is_disc_folder("Discography"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_cover_added_later_is_found_and_none_is_none() {
        let dir = scratch("later");
        std::fs::write(dir.join("a.flac"), b"x").unwrap();
        assert_eq!(folder_cover(&dir.join("a.flac")), None);
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(dir.join("cover.jpg"), b"x").unwrap();
        assert_eq!(folder_cover(&dir.join("a.flac")), Some(dir.join("cover.jpg")));
        assert_eq!(folder_cover(Path::new("/no/such/folder/a.flac")), None);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
