//! Editing a CUE song's tags: written into its sheet, the lines that hold
//! them changed in place, and every other line -- the indexes, the other
//! songs, commands this player doesn't know -- left as it was.
//!
//! Album fields (album, album artist, date, genre, comment, disc) are the
//! sheet's own, before its first `TRACK`; a song's (title, artist,
//! composer) are under its `TRACK`. A sheet inside a FLAC isn't edited.

use std::path::Path;

use crate::cue::{cue_track, is_cue_sheet, read_cue_sheet};
use crate::TagField;

/// How a value is written.
#[derive(Clone, Copy, PartialEq)]
enum Quoting {
    /// `"value"`.
    Quoted,
    /// Without quotes when it's one word (a number).
    BareIfOneWord,
    /// Without quotes, as EAC and foobar2000 write a gain (`-6.52 dB`).
    Bare,
}

/// Where a field is written in a sheet: on the album or the song, as
/// `COMMAND "value"` or `REM NAME value`.
#[derive(Clone, Copy)]
struct Place {
    on_song: bool,
    command: &'static str,
    /// For `REM` lines: the name after it.
    rem: Option<&'static str>,
    quoting: Quoting,
}

const fn place(on_song: bool, command: &'static str, rem: Option<&'static str>, bare: bool) -> Place {
    Place { on_song, command, rem, quoting: if bare { Quoting::BareIfOneWord } else { Quoting::Quoted } }
}

/// Where `field` goes, or why it can't be changed.
fn place_of(field: TagField) -> Result<Place, &'static str> {
    Ok(match field {
        TagField::Title => place(true, "TITLE", None, false),
        TagField::Artist | TagField::Performer => place(true, "PERFORMER", None, false),
        TagField::Composer => place(true, "SONGWRITER", None, false),
        TagField::Album => place(false, "TITLE", None, false),
        TagField::AlbumArtist => place(false, "PERFORMER", None, false),
        TagField::Date => place(false, "REM", Some("DATE"), true),
        TagField::Genre => place(false, "REM", Some("GENRE"), false),
        TagField::Comment => place(false, "REM", Some("COMMENT"), false),
        TagField::DiscNumber => place(false, "REM", Some("DISCNUMBER"), true),
        TagField::DiscTotal => place(false, "REM", Some("TOTALDISCS"), true),
        TagField::TrackNumber | TagField::TrackTotal => {
            return Err("A CUE sheet's songs are numbered by the sheet: their track numbers can't be changed here.")
        }
        TagField::Year => return Err("A CUE sheet keeps a date, not a year: change the Date instead."),
    })
}

/// The lines `place`'s field is also read from, removed when it's written
/// (a song's `REM COMPOSER`, which wins over its `SONGWRITER`).
fn also_read_from(place: Place) -> Option<(&'static str, Option<&'static str>)> {
    (place.on_song && place.command == "SONGWRITER").then_some(("REM", Some("COMPOSER")))
}

/// Writes `fields` into the sheet of the CUE song at `path` (an empty
/// value removes the field). The sheet is replaced in one rename.
pub fn edit_cue_song(path: &Path, fields: &[(TagField, String)]) -> Result<(), String> {
    let places = fields
        .iter()
        .map(|(field, value)| place_of(*field).map(|place| (place, value.clone())))
        .collect::<Result<Vec<_>, _>>()?;
    for (field, value) in fields {
        if matches!(field, TagField::DiscNumber | TagField::DiscTotal)
            && !value.trim().is_empty()
            && value.trim().parse::<u32>().ok().filter(|n| *n > 0).is_none()
        {
            return Err(format!("“{}” isn't a disc number.", value.trim()));
        }
    }
    rewrite(path, &places)
}

/// Writes ReplayGain `tags` into the sheet of the CUE song at `path`: its
/// own gain and peak under its `TRACK`, the album's at the top (`None`
/// removes one), as `REM REPLAYGAIN_TRACK_GAIN -6.52 dB`.
pub fn write_cue_replaygain(path: &Path, tags: &crate::ReplayGainTags) -> Result<(), String> {
    let rem = |on_song, name| Place { on_song, command: "REM", rem: Some(name), quoting: Quoting::Bare };
    let gain = |value: Option<f32>| value.map(crate::loudness::gain_text).unwrap_or_default();
    let peak = |value: Option<f32>| value.map(crate::loudness::peak_text).unwrap_or_default();
    rewrite(
        path,
        &[
            (rem(true, "REPLAYGAIN_TRACK_GAIN"), gain(tags.track_gain)),
            (rem(true, "REPLAYGAIN_TRACK_PEAK"), peak(tags.track_peak)),
            (rem(false, "REPLAYGAIN_ALBUM_GAIN"), gain(tags.album_gain)),
            (rem(false, "REPLAYGAIN_ALBUM_PEAK"), peak(tags.album_peak)),
        ],
    )
}

/// Sets each place's line to its value ("" removes it) in the sheet of the
/// CUE song at `path`, replacing the sheet in one rename.
fn rewrite(path: &Path, places: &[(Place, String)]) -> Result<(), String> {
    let (sheet_path, number) = cue_track(path).ok_or("not a CUE song")?;
    if !is_cue_sheet(&sheet_path) {
        return Err("This song's CUE sheet is inside its audio file, so its tags can't be changed here.".into());
    }
    // Checked first: a sheet that doesn't read isn't written.
    let sheet = read_cue_sheet(&sheet_path)?;
    if !sheet.tracks.iter().any(|t| t.number == number) {
        return Err(format!("the CUE sheet has no song {number}"));
    }
    let bytes = std::fs::read(&sheet_path).map_err(|e| format!("couldn't read {}: {e}", sheet_path.display()))?;
    let text = crate::cue::decode_text(&bytes);
    let (bom, text) = match text.strip_prefix('\u{feff}') {
        Some(rest) => ("\u{feff}", rest),
        None => ("", text.as_str()),
    };
    let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
    for &(place, ref value) in places {
        if let Some((command, rem)) = also_read_from(place) {
            set_line(&mut lines, number, Place { command, rem, ..place }, "")?;
        }
        set_line(&mut lines, number, place, value)?;
    }
    let mut out = String::from(bom);
    for line in &lines {
        out.push_str(line);
        out.push_str(newline);
    }

    let name = sheet_path.file_name().ok_or("not a file")?.to_string_lossy().into_owned();
    let partial = sheet_path.with_file_name(format!(".{name}.partial"));
    std::fs::write(&partial, out).and_then(|()| std::fs::rename(&partial, &sheet_path)).map_err(|e| {
        let _ = std::fs::remove_file(&partial);
        format!("couldn't save {}: {e}", sheet_path.display())
    })
}

/// The first word of a line, upper-cased, and its second.
fn command_of(line: &str) -> (String, String) {
    let mut words = line.split_whitespace();
    let first = words.next().unwrap_or_default().to_ascii_uppercase();
    let second = words.next().unwrap_or_default().to_ascii_uppercase();
    (first, second)
}

/// Sets (or, `value` empty, removes) `place`'s line in the album's part
/// of the sheet or song `number`'s.
fn set_line(lines: &mut Vec<String>, number: u32, place: Place, value: &str) -> Result<(), String> {
    // The part's lines: from its start up to the next TRACK.
    let first_track = lines.iter().position(|l| command_of(l).0 == "TRACK");
    let (start, end) = if place.on_song {
        let start = lines
            .iter()
            .position(|l| {
                let (command, n) = command_of(l);
                command == "TRACK" && n.parse::<u32>().ok() == Some(number)
            })
            .ok_or_else(|| format!("the CUE sheet has no song {number}"))?;
        let end = lines[start + 1..].iter().position(|l| command_of(l).0 == "TRACK").map_or(lines.len(), |i| start + 1 + i);
        (start + 1, end)
    } else {
        (0, first_track.unwrap_or(lines.len()))
    };
    let matches = |line: &str| {
        let (command, second) = command_of(line);
        command == place.command && place.rem.is_none_or(|rem| second == rem)
    };
    let found: Vec<usize> = (start..end).filter(|&i| matches(&lines[i])).collect();
    let value = value.trim();
    if value.is_empty() {
        for &i in found.iter().rev() {
            lines.remove(i);
        }
        return Ok(());
    }
    // A CUE value can't hold a double quote or a line break.
    let clean: String = value.chars().map(|c| if c == '"' { '\'' } else if c.is_control() { ' ' } else { c }).collect();
    let bare = match place.quoting {
        Quoting::Quoted => false,
        Quoting::BareIfOneWord => !clean.contains(char::is_whitespace),
        Quoting::Bare => true,
    };
    let value = if bare { clean } else { format!("\"{clean}\"") };
    let body = match place.rem {
        Some(rem) => format!("REM {rem} {value}"),
        None => format!("{} {value}", place.command),
    };
    if let Some(&at) = found.first() {
        let indent: String = lines[at].chars().take_while(|c| c.is_whitespace()).collect();
        lines[at] = format!("{indent}{body}");
        // Any repeats of it go: the first one was the one read.
        for &i in found[1..].iter().rev() {
            lines.remove(i);
        }
        return Ok(());
    }
    if place.on_song {
        // Before its first INDEX (or at its end), indented as its lines are.
        let at = (start..end).find(|&i| command_of(&lines[i]).0 == "INDEX").unwrap_or(end);
        let indent_of = |line: &str| line.chars().take_while(|c| c.is_whitespace()).collect::<String>();
        let indent = match (start..end).next() {
            Some(first) => indent_of(&lines[first]),
            None => format!("{}  ", indent_of(&lines[start - 1])),
        };
        lines.insert(at, format!("{indent}{body}"));
    } else {
        // Before the first FILE, where an album's lines go.
        let at = (0..end).find(|&i| command_of(&lines[i]).0 == "FILE").unwrap_or(end);
        lines.insert(at, body);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cue::cue_track_path;
    use std::path::PathBuf;

    fn album(name: &str, text: &str) -> (PathBuf, PathBuf) {
        let dir = std::env::temp_dir().join(format!("openbar5000-cue-edit-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("album.wav"), b"").unwrap();
        let sheet = dir.join("album.cue");
        std::fs::write(&sheet, text).unwrap();
        (dir, sheet)
    }

    const SHEET: &str = "REM GENRE Rock\r\nREM COMMENT \"ExactAudioCopy v1.6\"\r\nPERFORMER \"Band\"\r\nTITLE \"Album\"\r\n\
FILE \"album.wav\" WAVE\r\n  TRACK 01 AUDIO\r\n    TITLE \"One\"\r\n    REM COMPOSER \"Old\"\r\n    INDEX 01 00:00:00\r\n\
  TRACK 02 AUDIO\r\n    INDEX 00 00:09:00\r\n    INDEX 01 00:10:00\r\n    FLAGS DCP\r\n";

    #[test]
    fn a_songs_and_its_albums_fields_are_changed_in_place() {
        let (dir, sheet) = album("in-place", SHEET);
        let edit = |n: u32, fields: &[(TagField, &str)]| {
            let fields: Vec<_> = fields.iter().map(|(f, v)| (*f, v.to_string())).collect();
            edit_cue_song(&cue_track_path(&sheet, n), &fields)
        };
        edit(1, &[(TagField::Title, "First \"Song\""), (TagField::Composer, "New"), (TagField::Genre, "")]).unwrap();
        edit(2, &[(TagField::Title, "Second"), (TagField::Artist, "Guest"), (TagField::Date, "1999"), (TagField::Album, "Renamed")])
            .unwrap();
        edit(2, &[(TagField::DiscNumber, "2"), (TagField::DiscTotal, "2"), (TagField::Comment, "")]).unwrap();
        let text = std::fs::read_to_string(&sheet).unwrap();
        assert_eq!(
            text,
            "PERFORMER \"Band\"\r\nTITLE \"Renamed\"\r\nREM DATE 1999\r\nREM DISCNUMBER 2\r\nREM TOTALDISCS 2\r\n\
FILE \"album.wav\" WAVE\r\n  TRACK 01 AUDIO\r\n    TITLE \"First 'Song'\"\r\n    SONGWRITER \"New\"\r\n    INDEX 01 00:00:00\r\n\
  TRACK 02 AUDIO\r\n    TITLE \"Second\"\r\n    PERFORMER \"Guest\"\r\n    INDEX 00 00:09:00\r\n    INDEX 01 00:10:00\r\n    FLAGS DCP\r\n"
        );
        // And it reads back as written.
        let read = read_cue_sheet(&sheet).unwrap();
        assert_eq!((read.title.as_str(), read.date.as_str(), read.disc_number), ("Renamed", "1999", Some(2)));
        assert_eq!((read.tracks[0].songwriter.as_str(), read.tracks[0].composer.as_str()), ("New", ""));
        assert_eq!((read.tracks[1].title.as_str(), read.tracks[1].performer.as_str()), ("Second", "Guest"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn what_a_sheet_cant_hold_is_refused_and_the_sheet_left_alone() {
        let (dir, sheet) = album("refused", SHEET);
        let song = cue_track_path(&sheet, 1);
        for (field, value) in [(TagField::TrackNumber, "4"), (TagField::Year, "2000"), (TagField::DiscNumber, "two")] {
            assert!(edit_cue_song(&song, &[(field, value.into())]).is_err(), "{field:?}");
        }
        assert!(edit_cue_song(&cue_track_path(&sheet, 9), &[(TagField::Title, "x".into())]).is_err());
        assert_eq!(std::fs::read_to_string(&sheet).unwrap(), SHEET);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A Windows-1252 sheet with a BOM-less header is read as such, and
    /// written back in UTF-8, which every reader takes.
    #[test]
    fn a_windows_1252_sheet_is_written_back_readable() {
        let (dir, sheet) = album("1252", "");
        std::fs::write(&sheet, b"TITLE \"Caf\xe9\"\nFILE \"album.wav\" WAVE\nTRACK 01 AUDIO\nINDEX 01 00:00:00\n").unwrap();
        edit_cue_song(&cue_track_path(&sheet, 1), &[(TagField::Title, "Été".into())]).unwrap();
        let read = read_cue_sheet(&sheet).unwrap();
        assert_eq!((read.title.as_str(), read.tracks[0].title.as_str()), ("Café", "Été"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
