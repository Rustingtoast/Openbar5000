//! CUE sheets: an album ripped as one audio file, with a `.cue` text file
//! saying where each song starts in it and what it's called.
//!
//! Each song of a sheet is a track of its own in the playlist, addressed by
//! a path *under* the sheet -- `Album.cue/3` for its third track (see
//! [`cue_track_path`]). A sheet is a file, so nothing real can be at such a
//! path: it can't be taken for another file, and everything that keeps
//! tracks by path (playlists, the queue, statistics, loudness) keeps CUE
//! songs apart with no change. What reads the audio resolves it: the
//! [`TrackDecoder`] plays just the song's part of the file, and the tags
//! come from the sheet (see `metadata::load_metadata`).

use std::path::{Path, PathBuf};
use std::time::Duration;

use plugin_api::{AudioInfo, DecodeError, Decoder};

use crate::decoders::SymphoniaDecoder;

/// A CUE sheet, read.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CueSheet {
    /// The album's title (`TITLE` before the first track).
    pub title: String,
    /// The album's artist (`PERFORMER` before the first track).
    pub performer: String,
    /// `SONGWRITER` before the first track.
    pub songwriter: String,
    /// `REM DATE`.
    pub date: String,
    /// `REM GENRE`.
    pub genre: String,
    /// `REM COMPOSER` before the first track.
    pub composer: String,
    /// `REM COMMENT`.
    pub comment: String,
    /// `REM DISCNUMBER` and `REM TOTALDISCS`: which disc of an album
    /// ripped one sheet a disc this is.
    pub disc_number: Option<u32>,
    /// `REM TOTALDISCS`.
    pub total_discs: Option<u32>,
    /// `CATALOG`: the disc's barcode (UPC/EAN).
    pub catalog: String,
    /// `REM REPLAYGAIN_ALBUM_GAIN`, in dB.
    pub album_gain: Option<f32>,
    /// `REM REPLAYGAIN_ALBUM_PEAK`.
    pub album_peak: Option<f32>,
    /// Its audio tracks, in order (data tracks left out).
    pub tracks: Vec<CueTrack>,
}

/// A song of a CUE sheet.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CueTrack {
    /// Its number on the sheet (`TRACK 03`).
    pub number: u32,
    /// The audio file it's in, found next to the sheet.
    pub file: PathBuf,
    /// `TITLE`.
    pub title: String,
    /// `PERFORMER`.
    pub performer: String,
    /// `SONGWRITER`.
    pub songwriter: String,
    /// `REM COMPOSER` within the track.
    pub composer: String,
    /// `ISRC`: the recording's international code.
    pub isrc: String,
    /// Where it starts in the file: its `INDEX 01`.
    pub start: Duration,
    /// Where it ends: the next song's `INDEX 01` in the same file (its
    /// pregap, before that, is heard at the end of this one, as on the
    /// disc); `None` for the file's last, which plays to the file's end.
    pub end: Option<Duration>,
    /// `REM REPLAYGAIN_TRACK_GAIN`, in dB.
    pub track_gain: Option<f32>,
    /// `REM REPLAYGAIN_TRACK_PEAK`.
    pub track_peak: Option<f32>,
}

/// The largest sheet read: real ones are a few kilobytes.
const MAX_SHEET_BYTES: u64 = 1 << 20;

/// Whether `path` names a CUE sheet (by its extension).
pub fn is_cue_sheet(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("cue"))
}

/// The path a sheet's track `number` is addressed by: under the sheet.
pub fn cue_track_path(sheet: &Path, number: u32) -> PathBuf {
    sheet.join(number.to_string())
}

/// The sheet and track number `path` addresses, if it's a CUE song's (see
/// [`cue_track_path`]). Only the path is looked at, not the disk.
pub fn cue_track(path: &Path) -> Option<(PathBuf, u32)> {
    let number = path.file_name()?.to_str()?;
    if number.is_empty() || !number.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let sheet = path.parent()?;
    if !is_cue_sheet(sheet) && !can_hold_sheet(sheet) {
        return None;
    }
    Some((sheet.to_path_buf(), number.parse().ok()?))
}

/// The file a track is from, as the user sees it: its sheet for a CUE
/// song, else the track's own file. (For a folder to show, a file to
/// reveal.)
pub fn track_file(path: &Path) -> PathBuf {
    cue_track(path).map_or_else(|| path.to_path_buf(), |(sheet, _)| sheet)
}

/// Whether the track at `path` is there to play: its file, or for a CUE
/// song, its sheet with that song in it and the audio file it's in.
pub fn track_exists(path: &Path) -> bool {
    match cue_track(path) {
        Some((sheet, number)) => {
            read_cue_sheet(&sheet).is_ok_and(|sheet| sheet.tracks.iter().any(|t| t.number == number && t.file.is_file()))
        }
        None => path.exists(),
    }
}

/// Why the tags of a song of a sheet inside a FLAC can't be written: the
/// sheet is in the album's one file.
pub const CUE_TAGS_NOTE: &str = "This song's CUE sheet is inside its audio file: its tags are shown, not changed.";

/// Why a CUE song's pictures can't be changed: its songs share one audio
/// file (and their folder's cover).
pub const CUE_ARTWORK_NOTE: &str =
    "This song is part of a CUE sheet: its artwork is the album file's or its folder's, so change it there.";

/// The first of `values` that isn't empty (trimmed), else "".
pub(crate) fn first_given<'a>(values: impl IntoIterator<Item = &'a str>) -> String {
    values.into_iter().map(str::trim).find(|v| !v.is_empty()).unwrap_or_default().to_string()
}

/// The CUE song at `path`, with its sheet.
pub fn find_cue_track(path: &Path) -> Option<(CueSheet, CueTrack)> {
    let (sheet_path, number) = cue_track(path)?;
    let sheet = read_cue_sheet(&sheet_path).ok()?;
    let track = sheet.tracks.iter().find(|t| t.number == number)?.clone();
    Some((sheet, track))
}

/// Reads and parses the sheet at `path`, its audio files looked for next to
/// it.
pub fn read_cue_sheet(path: &Path) -> Result<CueSheet, String> {
    use std::io::Read;
    if !is_cue_sheet(path) && can_hold_sheet(path) {
        return read_embedded_sheet(path);
    }
    let file = std::fs::File::open(path).map_err(|e| format!("couldn't open {}: {e}", path.display()))?;
    let mut bytes = Vec::new();
    file.take(MAX_SHEET_BYTES + 1).read_to_end(&mut bytes).map_err(|e| format!("couldn't read {}: {e}", path.display()))?;
    if bytes.len() as u64 > MAX_SHEET_BYTES {
        return Err(format!("{} is too big to be a CUE sheet", path.display()));
    }
    parse_cue(&decode_text(&bytes), path.parent().unwrap_or(Path::new("")))
}

/// The sheet's text: UTF-8 (with or without its byte-order mark), else --
/// as sheets made by older Windows rippers are -- Windows-1252, whose
/// accented letters are Latin-1's.
pub(crate) fn decode_text(bytes: &[u8]) -> String {
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    match std::str::from_utf8(bytes) {
        Ok(text) => text.to_string(),
        Err(_) => bytes.iter().map(|&b| windows_1252(b)).collect(),
    }
}

/// A Windows-1252 byte as the character it stands for.
fn windows_1252(byte: u8) -> char {
    const HIGH: [char; 32] = [
        '€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8d}', 'Ž', '\u{8f}', '\u{90}', '‘', '’',
        '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '\u{9d}', 'ž', 'Ÿ',
    ];
    match byte {
        0x80..=0x9f => HIGH[usize::from(byte - 0x80)],
        _ => char::from(byte),
    }
}

/// A line's words: whitespace-separated, a quoted word taken whole (quotes
/// left out), an unclosed quote running to the line's end.
fn words(line: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut chars = line.trim().chars().peekable();
    while let Some(&c) = chars.peek() {
        if c.is_whitespace() {
            chars.next();
        } else if c == '"' {
            chars.next();
            words.push(chars.by_ref().take_while(|&c| c != '"').collect());
        } else {
            let mut word = String::new();
            while let Some(&c) = chars.peek().filter(|c| !c.is_whitespace()) {
                word.push(c);
                chars.next();
            }
            words.push(word);
        }
    }
    words
}

/// `mm:ss:ff` (minutes, which can pass 99; seconds; frames, 75 a second)
/// as a time.
fn cue_time(text: &str) -> Option<Duration> {
    let mut parts = text.split(':').map(|part| part.trim().parse::<u64>().ok());
    let (minutes, seconds, frames) = (parts.next()??, parts.next()??, parts.next()??);
    if parts.next().is_some() || seconds >= 60 || frames >= 75 {
        return None;
    }
    let frames = minutes.checked_mul(60)?.checked_add(seconds)?.checked_mul(75)?.checked_add(frames)?;
    Some(Duration::from_nanos(frames.checked_mul(1_000_000_000)? / 75))
}

/// "-6.52 dB" or "0.988" as a number.
fn number(text: &str) -> Option<f32> {
    let text = text.trim();
    let text = text.strip_suffix("dB").or_else(|| text.strip_suffix("db")).unwrap_or(text).trim();
    text.parse::<f32>().ok().filter(|n| n.is_finite())
}

/// The audio file a sheet's `FILE` names, in `dir`: as named; else named
/// alike but for the case of its letters; else the same name with another
/// audio extension -- a sheet ripped with a WAV that was then converted to
/// FLAC still names the WAV.
fn resolve_file(dir: &Path, name: &str) -> PathBuf {
    // Written on Windows: `\\` between folders.
    let name = name.replace('\\', "/");
    let named = dir.join(&name);
    if named.is_file() {
        return named;
    }
    let (Some(folder), Some(wanted)) = (named.parent(), named.file_name().and_then(|n| n.to_str())) else {
        return named;
    };
    let wanted_stem = Path::new(wanted).file_stem().and_then(|s| s.to_str()).unwrap_or(wanted).to_lowercase();
    let mut candidates: Vec<PathBuf> = std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.is_file())
        .collect();
    candidates.sort();
    if let Some(same) = candidates
        .iter()
        .find(|path| path.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.eq_ignore_ascii_case(wanted)))
    {
        return same.clone();
    }
    candidates
        .into_iter()
        .find(|path| {
            crate::library::has_audio_extension(path)
                && path.file_stem().and_then(|s| s.to_str()).is_some_and(|stem| stem.to_lowercase() == wanted_stem)
        })
        .unwrap_or(named)
}

/// Parses a sheet's text, its files looked for in `dir`.
fn parse_cue(text: &str, dir: &Path) -> Result<CueSheet, String> {
    parse_cue_with(text, &|name| resolve_file(dir, name))
}

/// Parses a sheet's text, `file` giving the audio file each `FILE` line
/// names.
fn parse_cue_with(text: &str, file_named: &dyn Fn(&str) -> PathBuf) -> Result<CueSheet, String> {
    let mut sheet = CueSheet::default();
    let mut file: Option<PathBuf> = None;
    // The track being read, and whether it's an audio one.
    let mut current: Option<(CueTrack, bool)> = None;
    // Each track, with the file it's in.
    let mut tracks: Vec<CueTrack> = Vec::new();
    let finish = |current: &mut Option<(CueTrack, bool)>, tracks: &mut Vec<CueTrack>| {
        if let Some((track, true)) = current.take() {
            tracks.push(track);
        }
    };
    for line in text.lines() {
        let words = words(line);
        let Some(command) = words.first().map(|w| w.to_ascii_uppercase()) else {
            continue;
        };
        let arg = |i: usize| words.get(i).cloned().unwrap_or_default();
        match command.as_str() {
            "FILE" => {
                let named = file_named(&arg(1));
                match current.as_mut() {
                    // EAC's "gaps appended": a track's INDEX 00 (its gap)
                    // at the end of one file, its INDEX 01 in the next.
                    // It plays from the file its INDEX 01 is in.
                    Some((track, _)) if track.start == Duration::MAX => track.file = named.clone(),
                    _ => finish(&mut current, &mut tracks),
                }
                file = Some(named);
            }
            "TRACK" => {
                finish(&mut current, &mut tracks);
                let Some(file) = file.clone() else {
                    return Err("a TRACK comes before any FILE".into());
                };
                let number = arg(1).parse::<u32>().map_err(|_| format!("a TRACK numbered \"{}\"", arg(1)))?;
                let audio = arg(2).eq_ignore_ascii_case("AUDIO");
                current = Some((CueTrack { number, file, start: Duration::MAX, ..Default::default() }, audio));
            }
            "INDEX" => {
                if let (Some((track, _)), Ok(1)) = (current.as_mut(), arg(1).parse::<u32>()) {
                    track.start = cue_time(&arg(2)).ok_or_else(|| format!("an INDEX at \"{}\"", arg(2)))?;
                }
            }
            "TITLE" | "PERFORMER" | "SONGWRITER" => {
                let value = arg(1);
                let (track_field, sheet_field) = match (command.as_str(), current.as_mut()) {
                    ("TITLE", Some((t, _))) => (Some(&mut t.title), None),
                    ("PERFORMER", Some((t, _))) => (Some(&mut t.performer), None),
                    ("SONGWRITER", Some((t, _))) => (Some(&mut t.songwriter), None),
                    ("TITLE", None) => (None, Some(&mut sheet.title)),
                    ("PERFORMER", None) => (None, Some(&mut sheet.performer)),
                    _ => (None, Some(&mut sheet.songwriter)),
                };
                if let Some(field) = track_field.or(sheet_field) {
                    *field = value;
                }
            }
            "REM" => {
                let key = arg(1).to_ascii_uppercase();
                let value = words.get(2..).map(|rest| rest.join(" ")).unwrap_or_default();
                match (key.as_str(), current.as_mut()) {
                    ("DATE", None) => sheet.date = value,
                    ("GENRE", None) => sheet.genre = value,
                    ("COMMENT", None) => sheet.comment = value,
                    ("COMPOSER", None) => sheet.composer = value,
                    ("COMPOSER", Some((t, _))) => t.composer = value,
                    ("DISCNUMBER", _) => sheet.disc_number = value.trim().parse().ok().filter(|n| *n > 0),
                    ("TOTALDISCS", _) => sheet.total_discs = value.trim().parse().ok().filter(|n| *n > 0),
                    ("REPLAYGAIN_ALBUM_GAIN", _) => sheet.album_gain = number(&value),
                    ("REPLAYGAIN_ALBUM_PEAK", _) => sheet.album_peak = number(&value),
                    ("REPLAYGAIN_TRACK_GAIN", Some((t, _))) => t.track_gain = number(&value),
                    ("REPLAYGAIN_TRACK_PEAK", Some((t, _))) => t.track_peak = number(&value),
                    _ => {}
                }
            }
            "ISRC" => {
                if let Some((track, _)) = current.as_mut() {
                    track.isrc = arg(1);
                }
            }
            "CATALOG" => sheet.catalog = arg(1),
            // FLAGS, PREGAP, POSTGAP, CDTEXTFILE: nothing to play by.
            _ => {}
        }
    }
    finish(&mut current, &mut tracks);

    // A track with no INDEX 01 has nowhere to start.
    if let Some(track) = tracks.iter().find(|t| t.start == Duration::MAX) {
        return Err(format!("track {} has no INDEX 01", track.number));
    }
    sheet.tracks = tracks;
    link_tracks(&mut sheet.tracks)?;
    Ok(sheet)
}

/// Ends each track where the next in its file starts, and checks they're
/// in order, numbered once each, and that there are any.
fn link_tracks(tracks: &mut [CueTrack]) -> Result<(), String> {
    for i in 0..tracks.len() {
        let next = tracks.get(i + 1).filter(|next| next.file == tracks[i].file).map(|next| next.start);
        if next.is_some_and(|next| next < tracks[i].start) {
            return Err(format!("track {} starts before track {}", tracks[i + 1].number, tracks[i].number));
        }
        tracks[i].end = next;
    }
    if tracks.is_empty() {
        return Err("no audio tracks".into());
    }
    let mut numbers: Vec<u32> = tracks.iter().map(|t| t.number).collect();
    numbers.sort_unstable();
    if numbers.windows(2).any(|pair| pair[0] == pair[1]) {
        return Err("two tracks have the same number".into());
    }
    Ok(())
}

// --- sheets inside FLAC files ---------------------------------------------------
//
// An album ripped as one FLAC often carries its sheet inside: as a
// `CUESHEET` Vorbis comment (the sheet's text, as foobar2000 and EAC write
// it), or as FLAC's own CUESHEET block (track starts only, as `flac
// --cuesheet` writes it). Its songs are addressed under the FLAC file
// (`Album.flac/3`), as a `.cue` sheet's are under the sheet.

/// Whether `path` names a file that can hold a sheet inside (by its
/// extension): a FLAC.
pub fn can_hold_sheet(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("flac"))
}

/// What a FLAC file's metadata says about a sheet: the text one, the
/// block one, and the sample rate the block's positions count in.
#[derive(Default)]
struct FlacSheets {
    text: Option<String>,
    block: Option<Vec<u8>>,
    sample_rate: u32,
}

/// The largest metadata block read whole; bigger ones (pictures) are
/// skipped over.
const MAX_BLOCK_BYTES: u32 = 1 << 20;

/// Reads a FLAC file's metadata blocks -- its first few kilobytes, the
/// pictures skipped -- for a sheet. Never its audio.
fn read_flac_sheets(path: &Path) -> Result<FlacSheets, String> {
    use std::io::{Read, Seek, SeekFrom};
    let mut file = std::fs::File::open(path).map_err(|e| format!("couldn't open {}: {e}", path.display()))?;
    let mut magic = [0u8; 4];
    file.read_exact(&mut magic).map_err(|_| "not a FLAC file".to_string())?;
    if &magic != b"fLaC" {
        return Err("not a FLAC file".into());
    }
    let mut found = FlacSheets::default();
    // A real file has a handful of blocks; a damaged one isn't read for ever.
    for _ in 0..256 {
        let mut header = [0u8; 4];
        file.read_exact(&mut header).map_err(|_| "its metadata ends early".to_string())?;
        let last = header[0] & 0x80 != 0;
        let kind = header[0] & 0x7f;
        let len = u32::from_be_bytes([0, header[1], header[2], header[3]]);
        let wanted = matches!(kind, 0 | 4 | 5) && len <= MAX_BLOCK_BYTES;
        if wanted {
            let mut block = vec![0u8; len as usize];
            file.read_exact(&mut block).map_err(|_| "its metadata ends early".to_string())?;
            match kind {
                // STREAMINFO: the sample rate, 20 bits from byte 10.
                0 if block.len() >= 13 => {
                    found.sample_rate = (u32::from(block[10]) << 12) | (u32::from(block[11]) << 4) | (u32::from(block[12]) >> 4);
                }
                4 => found.text = vorbis_comment(&block, "CUESHEET"),
                5 => found.block = Some(block),
                _ => {}
            }
        } else {
            file.seek(SeekFrom::Current(i64::from(len))).map_err(|e| e.to_string())?;
        }
        if last {
            break;
        }
    }
    Ok(found)
}

/// The value of Vorbis comment `name` (any case) in a VORBIS_COMMENT
/// block, if it has one.
fn vorbis_comment(block: &[u8], name: &str) -> Option<String> {
    let u32_at = |at: usize| block.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize);
    let mut at = 4 + u32_at(0)?;
    let count = u32_at(at)?;
    at += 4;
    for _ in 0..count {
        let len = u32_at(at)?;
        let comment = block.get(at + 4..at + 4 + len)?;
        at += 4 + len;
        let text = String::from_utf8_lossy(comment);
        if let Some((key, value)) = text.split_once('=') {
            if key.eq_ignore_ascii_case(name) && !value.trim().is_empty() {
                return Some(value.to_string());
            }
        }
    }
    None
}

/// The tracks of FLAC's own CUESHEET block, in `file`: each starts at its
/// INDEX 01 (counted in samples at `sample_rate`). Data tracks and the
/// lead-out are left out; the catalog number is the sheet's.
fn parse_flac_block(block: &[u8], sample_rate: u32, file: &Path) -> Result<CueSheet, String> {
    let short = || "its CUESHEET block is cut short".to_string();
    if sample_rate == 0 {
        return Err("its sample rate isn't known".into());
    }
    let catalog = block.get(..128).ok_or_else(short)?;
    let catalog: String = catalog.iter().take_while(|&&b| b != 0).map(|&b| char::from(b)).collect();
    let count = *block.get(395).ok_or_else(short)?;
    let mut at = 396;
    let mut tracks = Vec::new();
    for _ in 0..count {
        let head = block.get(at..at + 36).ok_or_else(short)?;
        let offset = u64::from_be_bytes(head[..8].try_into().expect("8 bytes"));
        let number = head[8];
        let isrc: String = head[9..21].iter().take_while(|&&b| b != 0).map(|&b| char::from(b)).collect();
        let audio = head[21] & 0x80 == 0;
        let indices = usize::from(head[35]);
        at += 36;
        let mut start = None;
        for _ in 0..indices {
            let index = block.get(at..at + 12).ok_or_else(short)?;
            if index[8] == 1 {
                // A damaged block's numbers can be anything: too big is an
                // error, never an overflow.
                let index_offset = u64::from_be_bytes(index[..8].try_into().expect("8 bytes"));
                start = Some(offset.checked_add(index_offset).ok_or_else(|| format!("track {number} starts past any end"))?);
            }
            at += 12;
        }
        // 170 (CDs) and 255: the lead-out, where the last track ends.
        if !audio || number == 170 || number == 255 {
            continue;
        }
        let start = start.ok_or_else(|| format!("track {number} has no INDEX 01"))?;
        tracks.push(CueTrack {
            number: u32::from(number),
            file: file.to_path_buf(),
            isrc,
            start: Duration::try_from_secs_f64(start as f64 / f64::from(sample_rate))
                .map_err(|_| format!("track {number} starts past any end"))?,
            ..CueTrack::default()
        });
    }
    let mut sheet = CueSheet { catalog, tracks, ..CueSheet::default() };
    link_tracks(&mut sheet.tracks)?;
    Ok(sheet)
}

/// The sheet inside the FLAC file at `path`: its text one if it has one,
/// else FLAC's own block -- either only with two songs or more (a single
/// song's FLAC may carry a one-track sheet from its CD). Every song is in
/// the FLAC itself, whatever file the sheet names.
pub fn read_embedded_sheet(path: &Path) -> Result<CueSheet, String> {
    let found = read_flac_sheets(path)?;
    let sheet = match (found.text, found.block) {
        (Some(text), _) => {
            // Embedded sheets may leave out the FILE line: it's this file.
            let has_file = text.lines().any(|l| words(l).first().is_some_and(|w| w.eq_ignore_ascii_case("FILE")));
            let text = if has_file { text } else { format!("FILE \"embedded\" WAVE\n{text}") };
            parse_cue_with(&text, &|_| path.to_path_buf())?
        }
        (None, Some(block)) => parse_flac_block(&block, found.sample_rate, path)?,
        (None, None) => return Err("no sheet inside".into()),
    };
    if sheet.tracks.len() < 2 {
        return Err("a sheet of one song".into());
    }
    Ok(sheet)
}

/// `paths` with each CUE sheet among them in its songs' place (one that
/// can't be read, left out with a warning), and the audio files a sheet in
/// the list plays left out -- a folder's album opened whole, `.cue` and
/// `.flac` both, plays as its songs, once.
pub fn expand_cue_sheets(paths: Vec<PathBuf>) -> Vec<PathBuf> {
    let paths = if paths.iter().any(|path| is_cue_sheet(path)) { expand_sheet_files(paths) } else { paths };
    expand_embedded_sheets(paths)
}

/// Each FLAC in `paths` with a sheet inside, its songs in its place (see
/// [`read_embedded_sheet`]). Only the FLAC's metadata is read.
fn expand_embedded_sheets(paths: Vec<PathBuf>) -> Vec<PathBuf> {
    if !paths.iter().any(|path| can_hold_sheet(path)) {
        return paths;
    }
    let mut expanded = Vec::with_capacity(paths.len());
    for path in paths {
        match can_hold_sheet(&path).then(|| read_embedded_sheet(&path).ok()).flatten() {
            Some(sheet) => expanded.extend(sheet.tracks.iter().map(|track| cue_track_path(&path, track.number))),
            None => expanded.push(path),
        }
    }
    expanded
}

fn expand_sheet_files(paths: Vec<PathBuf>) -> Vec<PathBuf> {
    let mut played_by_sheets = std::collections::HashSet::new();
    let mut expanded = Vec::with_capacity(paths.len());
    for path in paths {
        if !is_cue_sheet(&path) {
            expanded.push(path);
            continue;
        }
        match read_cue_sheet(&path) {
            Ok(sheet) => {
                for track in &sheet.tracks {
                    played_by_sheets.insert(track.file.clone());
                    // Its audio file gone (or never there): nothing to play.
                    if track.file.is_file() {
                        expanded.push(cue_track_path(&path, track.number));
                    } else {
                        tracing::warn!("CUE sheet {}: track {} left out, {} isn't there", path.display(), track.number, track.file.display());
                    }
                }
            }
            Err(e) => tracing::warn!("CUE sheet {} left out: {e}", path.display()),
        }
    }
    expanded.retain(|path| !played_by_sheets.contains(path));
    expanded
}

/// The decoder for a playlist track: a file, played whole -- or a CUE
/// song, played from its start in its sheet's audio file to its end, as if
/// it were a file of its own (positions, seeks and the length all its own).
pub struct TrackDecoder {
    /// The file's decoder: a plugin's for a type it plays (see
    /// `crate::formats`), else the built-in one.
    inner: Box<dyn Decoder>,
    /// For a CUE song: where it starts, how long it is in frames (if
    /// known), and how many of them are still to come.
    part: Option<Part>,
    info: AudioInfo,
}

struct Part {
    start: Duration,
    frames: Option<u64>,
    frames_left: Option<u64>,
}

impl TrackDecoder {
    /// Opens nothing yet (see [`Decoder::open`]).
    pub fn new() -> Self {
        Self {
            inner: Box::new(SymphoniaDecoder::new()),
            part: None,
            info: AudioInfo { sample_rate: 44_100, channels: 2, bits_per_sample: 16, duration_ms: u64::MAX },
        }
    }
}

impl Default for TrackDecoder {
    fn default() -> Self {
        Self::new()
    }
}

impl TrackDecoder {
    /// Opens the audio file `file` with the decoder for its type: a
    /// plugin's, if one plays it, else -- or if the plugin's can't open it --
    /// the built-in one. Should neither, the plugin's error is the one told.
    fn open_file(&mut self, file: &Path) -> Result<AudioInfo, DecodeError> {
        let mut plugin_error = None;
        if let Some(mut plugin) = crate::formats::plugin_decoder(file) {
            match plugin.open(file) {
                Ok(info) => {
                    self.inner = plugin;
                    return Ok(info);
                }
                Err(e) => plugin_error = Some(e),
            }
        }
        let mut built_in: Box<dyn Decoder> = Box::new(SymphoniaDecoder::new());
        match built_in.open(file) {
            Ok(info) => {
                self.inner = built_in;
                Ok(info)
            }
            Err(e) => Err(plugin_error.unwrap_or(e)),
        }
    }
}

/// A time as a whole number of frames at `rate`.
fn frames_at(time: Duration, rate: u32) -> u64 {
    (time.as_secs_f64() * f64::from(rate)).round() as u64
}

impl Decoder for TrackDecoder {
    fn open(&mut self, path: &Path) -> Result<AudioInfo, DecodeError> {
        let Some((sheet, number)) = cue_track(path) else {
            self.part = None;
            self.info = self.open_file(path)?;
            return Ok(self.info);
        };
        let sheet = read_cue_sheet(&sheet).map_err(DecodeError::IoError)?;
        let track = sheet
            .tracks
            .into_iter()
            .find(|t| t.number == number)
            .ok_or_else(|| DecodeError::IoError(format!("the CUE sheet has no track {number}")))?;
        let mut info = self.open_file(&track.file)?;
        let rate = info.sample_rate.max(1);
        let file_frames = (info.duration_ms != u64::MAX).then(|| info.duration_ms.saturating_mul(u64::from(rate)) / 1000);
        let start_frames = frames_at(track.start, rate);
        let frames = match track.end {
            Some(end) => Some(frames_at(end, rate).saturating_sub(start_frames)),
            None => file_frames.map(|total| total.saturating_sub(start_frames)),
        };
        if !track.start.is_zero() {
            self.inner.seek(track.start)?;
        }
        info.duration_ms = frames.map_or(u64::MAX, |frames| frames.saturating_mul(1000) / u64::from(rate));
        // The file's last song: to wherever the file really ends, should
        // its stated length be a little short.
        let frames_left = track.end.and(frames);
        self.part = Some(Part { start: track.start, frames, frames_left });
        self.info = info;
        Ok(info)
    }

    fn next_frame(&mut self, out: &mut [f32]) -> Result<usize, DecodeError> {
        let Some(left) = self.part.as_ref().and_then(|part| part.frames_left) else {
            return self.inner.next_frame(out);
        };
        let channels = usize::from(self.info.channels.max(1));
        let room = (out.len() / channels).min(usize::try_from(left).unwrap_or(usize::MAX)) * channels;
        if room == 0 {
            return Ok(0);
        }
        let written = self.inner.next_frame(&mut out[..room])?;
        if let Some(part) = self.part.as_mut() {
            part.frames_left = Some(left.saturating_sub((written / channels) as u64));
        }
        Ok(written)
    }

    fn seek(&mut self, pos: Duration) -> Result<(), DecodeError> {
        let Some(part) = self.part.as_mut() else {
            return self.inner.seek(pos);
        };
        let at = frames_at(pos, self.info.sample_rate.max(1));
        // A song that ends where the next begins: at or past that, there's
        // nothing more of it. (The file's last song ends where the file
        // does, which the file's decoder says.)
        let bounded = part.frames.filter(|_| part.frames_left.is_some());
        if bounded.is_some_and(|frames| at >= frames) {
            part.frames_left = Some(0);
            return Err(DecodeError::EndOfStream);
        }
        self.inner.seek(part.start + pos)?;
        if let Some(frames) = bounded {
            part.frames_left = Some(frames - at);
        }
        Ok(())
    }

    fn info(&self) -> AudioInfo {
        self.info
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn secs(s: f64) -> Duration {
        Duration::from_secs_f64(s)
    }

    /// A folder of its own, emptied.
    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("openbar5000-cue-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    const SHEET: &str = r#"REM GENRE "Jazz"
REM DATE 1959
REM REPLAYGAIN_ALBUM_GAIN -5.20 dB
REM REPLAYGAIN_ALBUM_PEAK 0.950000
PERFORMER "The Quartet"
TITLE "Live at the Club"
SONGWRITER "Someone"
FILE "album.flac" WAVE
  TRACK 01 AUDIO
    TITLE "Opening"
    PERFORMER "The Quartet"
    REM REPLAYGAIN_TRACK_GAIN -4.10 dB
    REM REPLAYGAIN_TRACK_PEAK 0.900000
    INDEX 01 00:00:00
  TRACK 02 AUDIO
    TITLE "Second Song"
    PERFORMER "Guest Singer"
    SONGWRITER "Writer Two"
    FLAGS DCP
    ISRC USXXX0000001
    INDEX 00 03:58:50
    INDEX 01 04:00:00
  TRACK 03 AUDIO
    TITLE "Closing"
    INDEX 01 07:30:37
"#;

    #[test]
    fn a_sheet_is_read_with_its_album_and_songs() {
        let sheet = parse_cue(SHEET, Path::new("/music")).unwrap();
        assert_eq!(sheet.title, "Live at the Club");
        assert_eq!(sheet.performer, "The Quartet");
        assert_eq!(sheet.songwriter, "Someone");
        assert_eq!(sheet.genre, "Jazz");
        assert_eq!(sheet.date, "1959");
        assert_eq!(sheet.album_gain, Some(-5.2));
        assert_eq!(sheet.album_peak, Some(0.95));
        assert_eq!(sheet.tracks.len(), 3);

        let [first, second, third] = &sheet.tracks[..] else { panic!() };
        assert_eq!((first.number, first.title.as_str()), (1, "Opening"));
        assert_eq!(first.file, PathBuf::from("/music/album.flac"));
        assert_eq!(first.track_gain, Some(-4.1));
        assert_eq!(first.track_peak, Some(0.9));
        // The pregap (INDEX 00) is the first song's end, as on the disc.
        assert_eq!(first.start, Duration::ZERO);
        assert_eq!(first.end, Some(secs(240.0)));
        assert_eq!(second.performer, "Guest Singer");
        assert_eq!(second.songwriter, "Writer Two");
        assert_eq!(second.start, secs(240.0));
        assert_eq!(second.end, Some(third.start));
        // 37 frames of 75.
        assert!((third.start.as_secs_f64() - (450.0 + 37.0 / 75.0)).abs() < 1e-6);
        assert_eq!(third.end, None, "plays to the file's end");
        assert_eq!(third.performer, "", "not given: the album's, where it's used");
    }

    /// The rest of what sheets say: the disc of a set, the composer, the
    /// barcode and each recording's code.
    #[test]
    fn discs_composers_and_codes_are_read() {
        let text = "REM DISCNUMBER 2\nREM TOTALDISCS 3\nREM COMPOSER \"J. S. Bach\"\nREM COMMENT \"ExactAudioCopy v1.6\"\n\
                    CATALOG 0602537000000\nFILE \"cd2.flac\" WAVE\n\
                    TRACK 01 AUDIO\n  ISRC DEA123456789\n  REM COMPOSER \"Someone Else\"\n  INDEX 01 00:00:00\n\
                    TRACK 02 AUDIO\n  INDEX 01 01:00:00\n";
        let sheet = parse_cue(text, Path::new("/m")).unwrap();
        assert_eq!((sheet.disc_number, sheet.total_discs), (Some(2), Some(3)));
        assert_eq!(sheet.composer, "J. S. Bach");
        assert_eq!(sheet.comment, "ExactAudioCopy v1.6");
        assert_eq!(sheet.catalog, "0602537000000");
        assert_eq!(sheet.tracks[0].isrc, "DEA123456789");
        assert_eq!(sheet.tracks[0].composer, "Someone Else");
        assert_eq!(sheet.tracks[1].composer, "", "the album's, where it's used");
        // Nonsense numbers: none.
        let odd = parse_cue("REM DISCNUMBER zero\nREM TOTALDISCS 0\nFILE a.wav WAVE\nTRACK 1 AUDIO\nINDEX 01 00:00:00\n", Path::new("/m"));
        let odd = odd.unwrap();
        assert_eq!((odd.disc_number, odd.total_discs), (None, None));
    }

    /// Two files: each song ends at the next in its own file; the last of
    /// a file plays to that file's end.
    #[test]
    fn songs_end_within_their_own_file() {
        let text = "FILE \"one.wav\" WAVE\nTRACK 1 AUDIO\nINDEX 01 00:00:00\nTRACK 2 AUDIO\nINDEX 01 01:00:00\n\
                    FILE \"two.wav\" WAVE\nTRACK 3 AUDIO\nINDEX 01 00:00:00\nTRACK 4 AUDIO\nINDEX 01 02:00:00\n";
        let sheet = parse_cue(text, Path::new("/m")).unwrap();
        let ends: Vec<_> = sheet.tracks.iter().map(|t| (t.file.file_name().unwrap().to_owned(), t.end)).collect();
        assert_eq!(ends[0].1, Some(secs(60.0)));
        assert_eq!(ends[1].1, None, "the end of one.wav");
        assert_eq!(ends[2].1, Some(secs(120.0)));
        assert_eq!(ends[3].1, None);
        assert_eq!(ends[2].0, "two.wav");
    }

    /// EAC's default "gaps appended": a track's gap (INDEX 00) ends the file
    /// before, its INDEX 01 begins its own; it plays from its own file, the
    /// gap staying with the song before.
    #[test]
    fn a_track_begun_in_one_file_plays_from_the_next() {
        let text = "FILE \"01.wav\" WAVE\nTRACK 01 AUDIO\nTITLE \"One\"\nINDEX 01 00:00:00\n\
                    TRACK 02 AUDIO\nTITLE \"Two\"\nINDEX 00 03:58:12\n\
                    FILE \"02.wav\" WAVE\nINDEX 01 00:00:00\nTRACK 03 AUDIO\nINDEX 01 04:00:00\n";
        let sheet = parse_cue(text, Path::new("/m")).unwrap();
        let files: Vec<_> = sheet.tracks.iter().map(|t| (t.number, t.file.file_name().unwrap().to_owned(), t.start, t.end)).collect();
        assert_eq!(files[0], (1, "01.wav".into(), secs(0.0), None), "to 01.wav's end, gap and all");
        assert_eq!(files[1], (2, "02.wav".into(), secs(0.0), Some(secs(240.0))));
        assert_eq!(sheet.tracks[1].title, "Two");
        assert_eq!(files[2], (3, "02.wav".into(), secs(240.0), None));
    }

    #[test]
    fn data_tracks_are_left_out_and_odd_lines_passed_over() {
        let text = "\u{feff}CATALOG 0000000000000\r\nFILE album.bin BINARY\r\n  TRACK 01 MODE1/2352\r\n    INDEX 01 00:00:00\r\n  \
                    TRACK 02 AUDIO\r\n    TITLE Unquoted\r\n    PREGAP 00:02:00\r\n    INDEX 01 10:00:00\r\n\r\n  GARBAGE LINE\r\n";
        let sheet = parse_cue(text, Path::new("/m")).unwrap();
        assert_eq!(sheet.tracks.len(), 1);
        assert_eq!(sheet.tracks[0].number, 2);
        assert_eq!(sheet.tracks[0].title, "Unquoted");
        assert_eq!(sheet.tracks[0].start, secs(600.0));
    }

    #[test]
    fn broken_sheets_are_refused_with_what_is_wrong() {
        let cases = [
            ("TRACK 01 AUDIO\nINDEX 01 00:00:00\n", "before any FILE"),
            ("FILE a.wav WAVE\nTRACK one AUDIO\nINDEX 01 00:00:00\n", "numbered"),
            ("FILE a.wav WAVE\nTRACK 01 AUDIO\nINDEX 00 00:00:00\n", "no INDEX 01"),
            ("FILE a.wav WAVE\nTRACK 01 AUDIO\nINDEX 01 00:61:00\n", "an INDEX"),
            ("FILE a.wav WAVE\nTRACK 01 AUDIO\nINDEX 01 00:00:75\n", "an INDEX"),
            ("FILE a.wav WAVE\nTRACK 01 AUDIO\nINDEX 01 02:00:00\nTRACK 02 AUDIO\nINDEX 01 01:00:00\n", "starts before"),
            ("FILE a.wav WAVE\nTRACK 01 AUDIO\nINDEX 01 00:00:00\nTRACK 01 AUDIO\nINDEX 01 01:00:00\n", "same number"),
            ("REM just a comment\n", "no audio tracks"),
            ("", "no audio tracks"),
        ];
        for (text, expected) in cases {
            let error = parse_cue(text, Path::new("/m")).unwrap_err();
            assert!(error.contains(expected), "{text:?}: {error}");
        }
    }

    #[test]
    fn times_are_minutes_seconds_and_seventy_fifths() {
        assert_eq!(cue_time("00:00:00"), Some(Duration::ZERO));
        assert_eq!(cue_time("01:02:00"), Some(secs(62.0)));
        assert_eq!(cue_time("120:00:00"), Some(secs(7200.0)), "past 99 minutes");
        assert_eq!(cue_time("00:00:74").map(|d| d.as_nanos()), Some(74 * 1_000_000_000 / 75));
        for bad in ["", "1:2", "1:2:3:4", "a:b:c", "00:60:00", "00:00:75", "-1:00:00"] {
            assert_eq!(cue_time(bad), None, "{bad}");
        }
    }

    #[test]
    fn words_are_split_with_quotes_kept_whole() {
        assert_eq!(words(r#"  TITLE "Two Words"  "#), ["TITLE", "Two Words"]);
        assert_eq!(words(r#"FILE "a b.flac" WAVE"#), ["FILE", "a b.flac", "WAVE"]);
        assert_eq!(words(r#"TITLE "unclosed quote"#), ["TITLE", "unclosed quote"]);
        assert_eq!(words(r#"TITLE """#), ["TITLE", ""]);
        assert!(words("   ").is_empty());
    }

    #[test]
    fn text_is_utf8_or_else_windows_1252() {
        assert_eq!(decode_text("TITLE \"Café\"".as_bytes()), "TITLE \"Café\"");
        assert_eq!(decode_text(b"\xEF\xBB\xBFTITLE x"), "TITLE x");
        assert_eq!(decode_text(b"TITLE \"Caf\xe9 \x93quoted\x94 \x80\""), "TITLE \"Café “quoted” €\"");
    }

    #[test]
    fn cue_songs_are_addressed_under_their_sheet() {
        let sheet = Path::new("/music/Album.cue");
        let path = cue_track_path(sheet, 7);
        assert_eq!(path, Path::new("/music/Album.cue/7"));
        assert_eq!(cue_track(&path), Some((sheet.to_path_buf(), 7)));
        assert_eq!(cue_track(Path::new("/music/ALBUM.CUE/12")), Some((PathBuf::from("/music/ALBUM.CUE"), 12)));
        // Not a CUE song.
        for other in ["/music/song.flac", "/music/Album.cue", "/music/folder/3", "/music/Album.cue/x", "/music/Album.cue/", "7"] {
            assert_eq!(cue_track(Path::new(other)), None, "{other}");
        }
        assert_eq!(track_file(&path), sheet);
        assert_eq!(track_file(Path::new("/music/song.flac")), Path::new("/music/song.flac"));
        assert!(is_cue_sheet(Path::new("a.Cue")));
        assert!(!is_cue_sheet(Path::new("a.cue.flac")));
    }

    /// The file a sheet names: as named, else in another case, else with
    /// another audio extension (converted since); else as named (missing).
    #[test]
    fn the_audio_file_is_found_even_renamed_or_converted() {
        let dir = scratch("resolve");
        std::fs::write(dir.join("Exact.wav"), b"").unwrap();
        std::fs::write(dir.join("other case.FLAC"), b"").unwrap();
        std::fs::write(dir.join("converted.flac"), b"").unwrap();
        std::fs::write(dir.join("converted.txt"), b"").unwrap();
        assert_eq!(resolve_file(&dir, "Exact.wav"), dir.join("Exact.wav"));
        // (On Windows and macOS the name as written opens it already: their
        // file names ignore case.)
        let other_case = resolve_file(&dir, "Other Case.flac");
        assert!(other_case.is_file(), "{other_case:?}");
        assert!(other_case.ends_with("other case.FLAC") || other_case.ends_with("Other Case.flac"), "{other_case:?}");
        assert_eq!(resolve_file(&dir, "converted.wav"), dir.join("converted.flac"));
        assert_eq!(resolve_file(&dir, "missing.wav"), dir.join("missing.wav"));
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        std::fs::write(dir.join("sub/inner.wav"), b"").unwrap();
        assert_eq!(resolve_file(&dir, "sub\\inner.wav"), dir.join("sub/inner.wav"), "a Windows path");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A WAV of three songs, a second each, each its own level; and its
    /// sheet.
    fn album(dir: &Path) -> (PathBuf, PathBuf) {
        let rate = 8000;
        let bytes = crate::test_files::wav(rate, 1, rate * 3, |i, _| [0.1, 0.2, 0.3][(i / rate) as usize]);
        let audio = dir.join("album.wav");
        std::fs::write(&audio, bytes).unwrap();
        let sheet = dir.join("album.cue");
        std::fs::write(
            &sheet,
            "PERFORMER \"Band\"\nTITLE \"Album\"\nFILE \"album.wav\" WAVE\n\
             TRACK 01 AUDIO\nTITLE \"One\"\nINDEX 01 00:00:00\n\
             TRACK 02 AUDIO\nTITLE \"Two\"\nINDEX 01 00:01:00\n\
             TRACK 03 AUDIO\nTITLE \"Three\"\nINDEX 01 00:02:00\n",
        )
        .unwrap();
        (sheet, audio)
    }

    fn decode_all(decoder: &mut TrackDecoder) -> Vec<f32> {
        let mut all = Vec::new();
        let mut buffer = vec![0.0f32; 1000];
        loop {
            let written = decoder.next_frame(&mut buffer).unwrap();
            if written == 0 {
                return all;
            }
            all.extend_from_slice(&buffer[..written]);
        }
    }

    /// Each song plays its own second of the file, exactly, with its own
    /// length; a seek is within the song.
    #[test]
    fn a_cue_song_plays_just_its_part_of_the_file() {
        let dir = scratch("decode");
        let (sheet, audio) = album(&dir);
        for (number, level) in [(1, 0.1), (2, 0.2), (3, 0.3)] {
            let mut decoder = TrackDecoder::new();
            let info = decoder.open(&cue_track_path(&sheet, number)).unwrap();
            assert_eq!(info.duration_ms, 1000, "song {number}");
            let samples = decode_all(&mut decoder);
            assert_eq!(samples.len(), 8000, "song {number}");
            assert!(samples.iter().all(|s| (s - level).abs() < 1e-3), "song {number}");
        }
        // Seeking: within the song, and past its end, nothing more.
        let mut decoder = TrackDecoder::new();
        decoder.open(&cue_track_path(&sheet, 2)).unwrap();
        decoder.seek(secs(0.75)).unwrap();
        let rest = decode_all(&mut decoder);
        assert_eq!(rest.len(), 2000);
        assert!(rest.iter().all(|s| (s - 0.2).abs() < 1e-3));
        assert!(matches!(decoder.seek(secs(1.5)), Err(DecodeError::EndOfStream)));
        assert_eq!(decode_all(&mut decoder).len(), 0);
        // Back from the end.
        decoder.seek(Duration::ZERO).unwrap();
        assert_eq!(decode_all(&mut decoder).len(), 8000);

        // A plain file plays whole.
        let mut decoder = TrackDecoder::new();
        assert_eq!(decoder.open(&audio).unwrap().duration_ms, 3000);
        assert_eq!(decode_all(&mut decoder).len(), 24_000);

        // A song the sheet hasn't, or a sheet that's gone: refused.
        assert!(TrackDecoder::new().open(&cue_track_path(&sheet, 9)).is_err());
        assert!(TrackDecoder::new().open(&cue_track_path(&dir.join("gone.cue"), 1)).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn sheets_are_opened_as_their_songs_and_their_audio_files_left_out() {
        let dir = scratch("expand");
        let (sheet, audio) = album(&dir);
        let broken = dir.join("broken.cue");
        std::fs::write(&broken, "not a sheet").unwrap();
        let other = dir.join("other.flac");
        let expanded = expand_cue_sheets(vec![audio.clone(), other.clone(), sheet.clone(), broken]);
        assert_eq!(
            expanded,
            vec![other.clone(), cue_track_path(&sheet, 1), cue_track_path(&sheet, 2), cue_track_path(&sheet, 3)]
        );
        // No sheet: as they were; and CUE songs already addressed stay so.
        assert_eq!(expand_cue_sheets(vec![audio.clone(), other.clone()]), vec![audio.clone(), other]);
        assert_eq!(expand_cue_sheets(vec![cue_track_path(&sheet, 2)]), vec![cue_track_path(&sheet, 2)]);

        assert!(track_exists(&cue_track_path(&sheet, 3)));
        assert!(!track_exists(&cue_track_path(&sheet, 4)), "no such song");
        assert!(track_exists(&audio));
        std::fs::remove_file(&audio).unwrap();
        assert!(!track_exists(&cue_track_path(&sheet, 1)), "its audio file is gone");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_sheet_too_big_to_be_one_is_refused() {
        let dir = scratch("big");
        let path = dir.join("big.cue");
        std::fs::write(&path, vec![b' '; MAX_SHEET_BYTES as usize + 1]).unwrap();
        assert!(read_cue_sheet(&path).unwrap_err().contains("too big"));
        assert!(read_cue_sheet(&dir.join("missing.cue")).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// `flac` (a FLAC's bytes, its last block a VORBIS_COMMENT) with a
    /// picture and FLAC's own CUESHEET block after it: the tracks `(number,
    /// start sample, audio)`, then the lead-out.
    fn with_block(mut flac: Vec<u8>, tracks: &[(u8, u64, bool)], lead_out: u64) -> Vec<u8> {
        // The comment block (after "fLaC" and STREAMINFO) is last no more.
        flac[4 + 4 + 34] &= 0x7f;
        // A picture, skipped over unread.
        let picture = vec![0xAB; 5000];
        flac.extend_from_slice(&[0x06, 0x00, (picture.len() >> 8) as u8, picture.len() as u8]);
        flac.extend_from_slice(&picture);
        let mut block = b"0602537000000".to_vec();
        block.resize(128, 0);
        block.extend_from_slice(&(88_200u64).to_be_bytes()); // lead-in
        block.push(0x80); // a CD
        block.extend_from_slice(&[0; 258]);
        block.push(tracks.len() as u8 + 1);
        for &(number, start, audio) in tracks.iter().chain(&[(170u8, lead_out, true)]) {
            block.extend_from_slice(&start.to_be_bytes());
            block.push(number);
            let mut isrc = if number == 2 { b"DEA123456789".to_vec() } else { vec![0; 12] };
            isrc.resize(12, 0);
            block.extend_from_slice(&isrc);
            block.push(if audio { 0 } else { 0x80 });
            block.extend_from_slice(&[0; 13]);
            if number == 170 {
                block.push(0);
            } else {
                // One index: INDEX 01, at the track's start.
                block.push(1);
                block.extend_from_slice(&0u64.to_be_bytes());
                block.push(1);
                block.extend_from_slice(&[0; 3]);
            }
        }
        flac.extend_from_slice(&[0x85, (block.len() >> 16) as u8, (block.len() >> 8) as u8, block.len() as u8]);
        flac.extend_from_slice(&block);
        flac
    }

    #[test]
    fn a_sheet_inside_a_flac_is_read_from_its_cuesheet_comment() {
        let dir = scratch("embedded-text");
        let path = dir.join("Album.flac");
        let comment = "CUESHEET=PERFORMER \"Band\"\nTITLE \"Inside\"\nFILE \"CDImage.wav\" WAVE\n\
                       TRACK 01 AUDIO\n  TITLE \"One\"\n  INDEX 01 00:00:00\nTRACK 02 AUDIO\n  TITLE \"Two\"\n  INDEX 01 01:00:00\n";
        std::fs::write(&path, crate::test_files::flac_with_comments(&["TITLE=Whole album", comment])).unwrap();
        let sheet = read_cue_sheet(&path).unwrap();
        assert_eq!(sheet.title, "Inside");
        assert_eq!(sheet.tracks.len(), 2);
        assert!(sheet.tracks.iter().all(|t| t.file == path), "the FLAC itself, not CDImage.wav");
        assert_eq!(sheet.tracks[0].end, Some(secs(60.0)));
        // Its songs: under the FLAC, as a .cue's are under the sheet.
        let song = cue_track_path(&path, 2);
        assert_eq!(cue_track(&song), Some((path.clone(), 2)));
        assert!(track_exists(&song));
        assert!(!track_exists(&cue_track_path(&path, 3)));
        assert_eq!(track_file(&song), path);
        assert_eq!(find_cue_track(&song).unwrap().1.title, "Two");
        assert_eq!(expand_cue_sheets(vec![path.clone()]), [cue_track_path(&path, 1), song]);

        // No FILE line: still this file.
        let bare = dir.join("Bare.flac");
        let comment = "CUESHEET=TRACK 01 AUDIO\nINDEX 01 00:00:00\nTRACK 02 AUDIO\nINDEX 01 00:30:00\n";
        std::fs::write(&bare, crate::test_files::flac_with_comments(&[comment])).unwrap();
        assert_eq!(read_cue_sheet(&bare).unwrap().tracks[1].file, bare);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A damaged CUESHEET block's numbers too big for a start are an error,
    /// not an overflow or a panic.
    #[test]
    fn a_damaged_cuesheet_block_is_an_error_not_a_panic() {
        let block = |track_offset: u64, index_offset: u64| {
            let mut block = vec![0; 395];
            block.push(1);
            block.extend_from_slice(&track_offset.to_be_bytes());
            block.push(1);
            block.extend_from_slice(&[0; 26]);
            block.push(1);
            block.extend_from_slice(&index_offset.to_be_bytes());
            block.extend_from_slice(&[1, 0, 0, 0]);
            block
        };
        let file = Path::new("Album.flac");
        assert!(parse_flac_block(&block(u64::MAX, 10), 44_100, file).unwrap_err().contains("past any end"));
        assert!(parse_flac_block(&block(u64::MAX - 1, 0), 1, file).unwrap_err().contains("past any end"));
        assert_eq!(parse_flac_block(&block(0, 0), 44_100, file).unwrap().tracks.len(), 1, "a sound one reads");
    }

    #[test]
    fn a_sheet_inside_a_flac_is_read_from_its_cuesheet_block() {
        let dir = scratch("embedded-block");
        let path = dir.join("Album.flac");
        // 44.1 kHz: track 2 at 60 s, a data track after it, the lead-out.
        let flac = with_block(
            crate::test_files::flac_with_comments(&["ARTIST=Band"]),
            &[(1, 0, true), (2, 2_646_000, true), (3, 5_000_000, false)],
            6_000_000,
        );
        std::fs::write(&path, flac).unwrap();
        let sheet = read_cue_sheet(&path).unwrap();
        assert_eq!(sheet.catalog, "0602537000000");
        assert_eq!(sheet.tracks.iter().map(|t| t.number).collect::<Vec<_>>(), [1, 2], "no data track or lead-out");
        assert_eq!(sheet.tracks[1].start, secs(60.0));
        assert_eq!(sheet.tracks[0].end, Some(secs(60.0)));
        assert_eq!(sheet.tracks[1].end, None, "to the file's end");
        assert_eq!(sheet.tracks[1].isrc, "DEA123456789");
        // Titled by number (the block has no titles); the rest from the file.
        let song = load_metadata_for_test(&cue_track_path(&path, 2));
        assert_eq!((song.title.as_str(), song.artist.as_str()), ("Track 2", "Band"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn load_metadata_for_test(path: &Path) -> crate::TrackMetadata {
        crate::load_metadata(path)
    }

    /// A FLAC that's one song stays one: no sheet, a sheet of one song, or
    /// a file that isn't a FLAC at all.
    #[test]
    fn a_flac_of_one_song_stays_as_it_is() {
        let dir = scratch("embedded-none");
        let plain = dir.join("plain.flac");
        std::fs::write(&plain, crate::test_files::flac_with_comments(&["TITLE=Song"])).unwrap();
        let single = dir.join("single.flac");
        std::fs::write(&single, with_block(crate::test_files::minimal_flac(), &[(1, 0, true)], 1_000_000)).unwrap();
        let fake = dir.join("fake.flac");
        std::fs::write(&fake, b"ID3 not a flac").unwrap();
        let cut = dir.join("cut.flac");
        let mut bytes = with_block(crate::test_files::minimal_flac(), &[(1, 0, true), (2, 10, true)], 100);
        bytes.truncate(bytes.len() - 20);
        std::fs::write(&cut, bytes).unwrap();
        let paths = vec![plain.clone(), single.clone(), fake.clone(), cut.clone()];
        assert_eq!(expand_cue_sheets(paths.clone()), paths);
        assert!(read_embedded_sheet(&plain).unwrap_err().contains("no sheet"));
        assert!(read_embedded_sheet(&single).unwrap_err().contains("one song"));
        assert!(read_embedded_sheet(&cut).unwrap_err().contains("ends early"), "{:?}", read_embedded_sheet(&cut).err());
        assert!(!track_exists(&cue_track_path(&plain, 1)));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A FLAC an external sheet plays isn't also opened by its own sheet.
    #[test]
    fn an_external_sheet_wins_over_the_one_inside() {
        let dir = scratch("embedded-both");
        let flac = dir.join("album.flac");
        let comment = "CUESHEET=FILE x WAVE\nTRACK 01 AUDIO\nINDEX 01 00:00:00\nTRACK 02 AUDIO\nINDEX 01 00:10:00\n";
        std::fs::write(&flac, crate::test_files::flac_with_comments(&[comment])).unwrap();
        let sheet = dir.join("album.cue");
        std::fs::write(&sheet, "FILE \"album.flac\" WAVE\nTRACK 01 AUDIO\nINDEX 01 00:00:00\nTRACK 02 AUDIO\nINDEX 01 00:05:00\nTRACK 03 AUDIO\nINDEX 01 00:20:00\n").unwrap();
        let expanded = expand_cue_sheets(vec![sheet.clone(), flac]);
        assert_eq!(expanded, (1..=3).map(|n| cue_track_path(&sheet, n)).collect::<Vec<_>>());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
