//! Playlist files other players read and write: M3U (and its UTF-8 form,
//! M3U8) and PLS. [`read_playlist_file`] gives the songs one lists;
//! [`write_playlist_file`] saves songs as one.
//!
//! Paths in a file are taken as other players write them: relative to the
//! file's folder or absolute, with `\` or `/` between folders, or as
//! `file://` links. Web streams (`http://…`) are counted and left out: this
//! player plays files.
//!
//! Songs of a CUE sheet are written as this player names them
//! (`Album.cue/3`, see `cue`): read back here they're those songs again;
//! other players don't know the form, and pass over them.

use std::path::{Path, PathBuf};

/// The playlist files read and written, by extension.
pub const PLAYLIST_FILE_EXTENSIONS: &[&str] = &["m3u", "m3u8", "pls"];

/// Bigger than any playlist file: tens of thousands of songs fit in a few
/// MiB.
const MAX_PLAYLIST_BYTES: u64 = 16 * 1024 * 1024;

/// Whether `path` is named as a playlist file.
pub fn is_playlist_file(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| PLAYLIST_FILE_EXTENSIONS.iter().any(|known| known.eq_ignore_ascii_case(e)))
}

/// What a playlist file lists.
#[derive(Debug, Default, PartialEq)]
pub struct PlaylistFile {
    /// The songs, in order, as paths -- whether or not they're there.
    pub paths: Vec<PathBuf>,
    /// Web streams and other links that aren't files, left out.
    pub streams: usize,
}

/// One song to write: where it is, and what to call it and how long it is
/// (both written for players that show them before reading the file).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PlaylistFileEntry {
    /// The song's file (or a CUE sheet's song, `Album.cue/3`).
    pub path: PathBuf,
    /// "Artist - Title", or "" for none.
    pub title: String,
    /// Its length, if known.
    pub seconds: Option<u64>,
}

/// The songs the playlist file at `path` lists.
pub fn read_playlist_file(path: &Path) -> Result<PlaylistFile, String> {
    use std::io::Read;
    let file = std::fs::File::open(path).map_err(|e| format!("Couldn't open {}: {e}", path.display()))?;
    let mut bytes = Vec::new();
    file.take(MAX_PLAYLIST_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("Couldn't read {}: {e}", path.display()))?;
    if bytes.len() as u64 > MAX_PLAYLIST_BYTES {
        return Err(format!("{} is too big to be a playlist", path.display()));
    }
    let text = crate::cue::decode_text(&bytes);
    let dir = path.parent().unwrap_or(Path::new(""));
    if text.contains('\0') {
        return Err(format!("{} isn't a playlist file", path.display()));
    }
    // A PLS file says so on its first line, whatever it's called.
    let is_pls = text.lines().map(str::trim).find(|l| !l.is_empty()).is_some_and(|l| l.eq_ignore_ascii_case("[playlist]"));
    let entries = if is_pls { pls_entries(&text) } else { m3u_entries(&text) };
    let mut playlist = PlaylistFile::default();
    for entry in entries {
        match entry_path(entry, dir) {
            Some(path) => playlist.paths.push(path),
            None => playlist.streams += 1,
        }
    }
    Ok(playlist)
}

/// An M3U's entries: every line that isn't blank or a `#` comment
/// (`#EXTM3U`, `#EXTINF:` and the like).
fn m3u_entries(text: &str) -> Vec<&str> {
    text.lines().map(str::trim).filter(|line| !line.is_empty() && !line.starts_with('#')).collect()
}

/// A PLS's entries: its `FileN=` lines, in N's order (files list them in
/// any order).
fn pls_entries(text: &str) -> Vec<&str> {
    let mut entries: Vec<(u64, &str)> = text
        .lines()
        .filter_map(|line| {
            let (key, value) = line.trim().split_once('=')?;
            let number = key.trim().strip_prefix("File").or_else(|| key.trim().strip_prefix("file"))?;
            Some((number.parse().ok()?, value.trim()))
        })
        .filter(|(_, value)| !value.is_empty())
        .collect();
    // Stable: a number given twice keeps the file's order.
    entries.sort_by_key(|(number, _)| *number);
    entries.into_iter().map(|(_, value)| value).collect()
}

/// The file an entry names, relative to the playlist's folder `dir` -- or
/// `None` for a link that isn't to a file (a web stream).
fn entry_path(entry: &str, dir: &Path) -> Option<PathBuf> {
    if let Some(rest) = strip_prefix_ignore_case(entry, "file://") {
        // file:///music/a.flac, file://localhost/music/a.flac,
        // file:///C:/Music/a.flac
        let rest = rest.strip_prefix("localhost").unwrap_or(rest);
        let decoded = percent_decode(rest);
        let decoded = if cfg!(windows) { windows_link_path(&decoded) } else { decoded };
        return Some(PathBuf::from(decoded));
    }
    if is_link(entry) {
        return None;
    }
    // Written on Windows, read elsewhere: `\` between folders.
    let entry = if cfg!(windows) { entry.to_string() } else { entry.replace('\\', "/") };
    // "./x" is "x", spelt as the library has it ("./#1 Hit.mp3" is how a
    // name starting with "#" is written).
    let entry = entry.strip_prefix("./").or_else(|| entry.strip_prefix(".\\")).unwrap_or(&entry);
    let path = Path::new(entry);
    Some(if path.is_absolute() || is_windows_absolute(entry) { path.to_path_buf() } else { dir.join(path) })
}

/// `scheme://…` (or `scheme:` with a known web scheme), but not a Windows
/// drive (`C:\…`, `C:/…`).
fn is_link(entry: &str) -> bool {
    let Some((scheme, _)) = entry.split_once(':') else { return false };
    scheme.len() > 1
        && scheme.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
        && (entry[scheme.len()..].starts_with("://") || ["mms", "rtsp", "rtmp"].iter().any(|s| s.eq_ignore_ascii_case(scheme)))
}

/// `C:\…` or `C:/…`.
fn is_windows_absolute(entry: &str) -> bool {
    let bytes = entry.as_bytes();
    bytes.len() > 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' && matches!(bytes[2], b'\\' | b'/')
}

/// `/C:/Music/a.flac` from a `file:///C:/Music/a.flac` link, as Windows
/// names it.
fn windows_link_path(path: &str) -> String {
    let trimmed = path.strip_prefix('/').unwrap_or(path);
    if is_windows_absolute(trimmed) {
        trimmed.replace('/', "\\")
    } else {
        path.to_string()
    }
}

fn strip_prefix_ignore_case<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
    let head = text.get(..prefix.len())?;
    head.eq_ignore_ascii_case(prefix).then(|| &text[prefix.len()..])
}

/// `%20` and the like as the bytes they stand for (UTF-8); a `%` not
/// followed by two hex digits is kept as it is.
fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = |b: u8| (b as char).to_digit(16);
        match (bytes[i], bytes.get(i + 1).copied().and_then(hex), bytes.get(i + 2).copied().and_then(hex)) {
            (b'%', Some(high), Some(low)) => {
                out.push((high * 16 + low) as u8);
                i += 3;
            }
            (byte, _, _) => {
                out.push(byte);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Saves `entries` as a playlist file at `path`: PLS for a `.pls` name,
/// else M3U, in UTF-8 with `#EXTINF` lines. Paths under the file's folder
/// are written relative to it, so the folder can be moved or shared as a
/// whole; others in full. Written whole or not at all.
pub fn write_playlist_file(path: &Path, entries: &[PlaylistFileEntry]) -> Result<(), String> {
    let dir = path.parent().unwrap_or(Path::new(""));
    let pls = path.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("pls"));
    let text = if pls { pls_text(entries, dir) } else { m3u_text(entries, dir) };
    // Through a file beside it, renamed over it once it's all written: a
    // full disk or a crash never leaves half a playlist.
    let name = path.file_name().ok_or_else(|| format!("{} isn't a file name", path.display()))?;
    let temporary = dir.join(format!(".{}.partial", name.to_string_lossy()));
    let written = std::fs::write(&temporary, text).and_then(|()| std::fs::rename(&temporary, path));
    written.map_err(|e| {
        let _ = std::fs::remove_file(&temporary);
        format!("Couldn't save {}: {e}", path.display())
    })
}

/// How `path` is written in a playlist file in `dir`.
fn written_path(path: &Path, dir: &Path) -> String {
    let relative = if dir.as_os_str().is_empty() { None } else { path.strip_prefix(dir).ok() };
    let text = relative.unwrap_or(path).to_string_lossy().into_owned();
    // "#1 Hit.mp3" would be read as an M3U comment.
    if text.starts_with('#') { format!(".{}{text}", std::path::MAIN_SEPARATOR) } else { text }
}

/// A title on one line: a line break would end the entry early.
fn one_line(text: &str) -> String {
    text.split(['\r', '\n']).map(str::trim).filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" ")
}

fn m3u_text(entries: &[PlaylistFileEntry], dir: &Path) -> String {
    let mut text = String::from("#EXTM3U\n");
    for entry in entries {
        let seconds = entry.seconds.map_or(-1, |s| i64::try_from(s).unwrap_or(i64::MAX));
        text.push_str(&format!("#EXTINF:{seconds},{}\n{}\n", one_line(&entry.title), written_path(&entry.path, dir)));
    }
    text
}

fn pls_text(entries: &[PlaylistFileEntry], dir: &Path) -> String {
    let mut text = String::from("[playlist]\n");
    for (number, entry) in (1..).zip(entries) {
        text.push_str(&format!("File{number}={}\n", written_path(&entry.path, dir)));
        let title = one_line(&entry.title);
        if !title.is_empty() {
            text.push_str(&format!("Title{number}={title}\n"));
        }
        let seconds = entry.seconds.map_or(-1, |s| i64::try_from(s).unwrap_or(i64::MAX));
        text.push_str(&format!("Length{number}={seconds}\n"));
    }
    text.push_str(&format!("NumberOfEntries={}\nVersion=2\n", entries.len()));
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(test: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("openbar5000-playlist-file-{test}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn read(dir: &Path, name: &str, text: &[u8]) -> PlaylistFile {
        let path = dir.join(name);
        std::fs::write(&path, text).unwrap();
        read_playlist_file(&path).unwrap()
    }

    #[test]
    fn an_m3u_lists_its_songs_relative_to_itself() {
        let dir = scratch("m3u");
        let list = read(
            &dir,
            "mix.m3u",
            b"#EXTM3U\n#EXTINF:215,Band - Song\nalbum/01 Song.flac\n\n# a comment\r\n/music/abs.mp3\r\n  spaced.ogg  \n",
        );
        // "/music/abs.mp3" is from the root: on Windows, the playlist's
        // drive's -- what joining it to the folder gives, as the reader does.
        #[allow(clippy::join_absolute_paths)]
        let from_root = dir.join("/music/abs.mp3");
        assert_eq!(list.paths, [dir.join("album/01 Song.flac"), from_root, dir.join("spaced.ogg")]);
        assert_eq!(list.streams, 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn web_streams_are_counted_and_left_out() {
        let dir = scratch("streams");
        let list = read(&dir, "radio.m3u8", b"http://radio.example/stream\nhttps://x.example/a.mp3\nmms://old\nsong.flac\n");
        assert_eq!(list.paths, [dir.join("song.flac")]);
        assert_eq!(list.streams, 3);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn file_links_and_windows_paths_are_files() {
        let dir = scratch("links");
        let list = read(
            &dir,
            "links.m3u",
            b"file:///music/My%20Song%20%C3%A9.flac\nFILE://localhost/music/b.flac\nsub\\inner.wav\nnot%20encoded.wav\n100%.wav\n",
        );
        assert_eq!(list.paths[0], PathBuf::from("/music/My Song \u{e9}.flac"));
        assert_eq!(list.paths[1], PathBuf::from("/music/b.flac"));
        #[cfg(not(windows))]
        assert_eq!(list.paths[2], dir.join("sub/inner.wav"), "\\ between folders");
        assert_eq!(list.paths[3], dir.join("not%20encoded.wav"), "plain paths aren't links");
        assert_eq!(list.paths[4], dir.join("100%.wav"));
        assert!(!is_link("C:\\Music\\a.flac") && !is_link("C:/Music/a.flac"));
        assert!(is_windows_absolute("C:\\Music\\a.flac"));
        assert_eq!(windows_link_path("/C:/Music/a.flac"), "C:\\Music\\a.flac");
        assert_eq!(percent_decode("a%2"), "a%2", "cut short: kept");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_pls_lists_its_files_in_number_order() {
        let dir = scratch("pls");
        let list = read(
            &dir,
            "list.pls",
            b"[playlist]\nFile2=b.mp3\nTitle2=B\nFile1=a.mp3\nLength1=10\nFile10=j.mp3\nFile3=http://stream\nNumberOfEntries=4\nVersion=2\n",
        );
        assert_eq!(list.paths, [dir.join("a.mp3"), dir.join("b.mp3"), dir.join("j.mp3")]);
        assert_eq!(list.streams, 1);
        // Named otherwise, known by its first line.
        let list = read(&dir, "list.m3u", b"\n[Playlist]\nFile1=a.mp3\n");
        assert_eq!(list.paths, [dir.join("a.mp3")]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn old_windows_files_and_byte_order_marks_are_read() {
        let dir = scratch("encodings");
        // "Caf\xe9.mp3" in Windows-1252.
        assert_eq!(read(&dir, "old.m3u", b"Caf\xe9.mp3\n").paths, [dir.join("Caf\u{e9}.mp3")]);
        assert_eq!(read(&dir, "bom.m3u8", b"\xEF\xBB\xBF#EXTM3U\nx.mp3\n").paths, [dir.join("x.mp3")]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn what_isnt_a_playlist_is_refused() {
        let dir = scratch("refused");
        assert!(read_playlist_file(&dir.join("missing.m3u")).is_err());
        std::fs::write(dir.join("binary.m3u"), b"ID3\0\0\0binary").unwrap();
        assert!(read_playlist_file(&dir.join("binary.m3u")).is_err());
        assert_eq!(read(&dir, "empty.m3u", b"").paths, Vec::<PathBuf>::new());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A song somewhere else, by a full path of this system's kind.
    fn elsewhere() -> PathBuf {
        PathBuf::from(if cfg!(windows) { r"D:\elsewhere\two.mp3" } else { "/elsewhere/two.mp3" })
    }

    /// Songs as the player has them: joined a part at a time, so with this
    /// system's separator ("album/one.flac" would keep its "/" on Windows).
    fn entries(dir: &Path) -> Vec<PlaylistFileEntry> {
        vec![
            PlaylistFileEntry { path: dir.join("album").join("one.flac"), title: "Band - One".into(), seconds: Some(200) },
            PlaylistFileEntry { path: elsewhere(), title: "Two\nlines".into(), seconds: None },
            PlaylistFileEntry { path: dir.join("Live.cue").join("3"), title: String::new(), seconds: Some(61) },
        ]
    }

    #[test]
    fn an_m3u_is_written_with_titles_and_read_back() {
        let dir = scratch("write-m3u");
        let path = dir.join("out.m3u8");
        write_playlist_file(&path, &entries(&dir)).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        let sep = std::path::MAIN_SEPARATOR;
        assert_eq!(
            text,
            format!("#EXTM3U\n#EXTINF:200,Band - One\nalbum{sep}one.flac\n#EXTINF:-1,Two lines\n{}\n#EXTINF:61,\nLive.cue{sep}3\n", elsewhere().display())
        );
        let back = read_playlist_file(&path).unwrap();
        assert_eq!(back.paths, entries(&dir).into_iter().map(|e| e.path).collect::<Vec<_>>());
        assert!(!dir.join(".out.m3u8.partial").exists(), "nothing left beside it");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_song_named_like_a_comment_is_kept() {
        let dir = scratch("hash");
        let path = dir.join("mix.m3u");
        let song = dir.join("#1 Hit.mp3");
        let entry = PlaylistFileEntry { path: song.clone(), title: String::new(), seconds: None };
        write_playlist_file(&path, &[entry]).unwrap();
        assert!(std::fs::read_to_string(&path).unwrap().contains(&format!(".{}#1 Hit.mp3", std::path::MAIN_SEPARATOR)));
        let back = read_playlist_file(&path).unwrap().paths;
        assert_eq!(back, std::slice::from_ref(&song));
        assert_eq!(back[0].to_string_lossy(), song.to_string_lossy(), "spelt as the library has it, no \"./\"");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_pls_is_written_and_read_back() {
        let dir = scratch("write-pls");
        let path = dir.join("out.PLS");
        write_playlist_file(&path, &entries(&dir)).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.starts_with("[playlist]\nFile1="), "{text}");
        assert!(text.contains("Title1=Band - One\nLength1=200\n"), "{text}");
        assert!(text.contains("Length2=-1\n") && !text.contains("Title3="), "{text}");
        assert!(text.ends_with("NumberOfEntries=3\nVersion=2\n"), "{text}");
        let back = read_playlist_file(&path).unwrap();
        assert_eq!(back.paths, entries(&dir).into_iter().map(|e| e.path).collect::<Vec<_>>());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_file_that_cant_be_written_says_so_and_leaves_nothing() {
        let dir = scratch("unwritable");
        let error = write_playlist_file(&dir.join("no-such-folder/out.m3u"), &entries(&dir)).unwrap_err();
        assert!(error.contains("Couldn't save"), "{error}");
        assert!(is_playlist_file(Path::new("a.M3U8")) && !is_playlist_file(Path::new("a.mp3")));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
