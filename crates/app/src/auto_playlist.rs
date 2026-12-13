//! Auto-playlists: playlists that are a search of the media library, made
//! anew each time they're shown -- "the most played", "never played", "jazz
//! from the sixties". The search is a line of words and conditions:
//!
//! - `word` -- in the title, artist, album artist, album or genre;
//!   `"two words"` together.
//! - `artist:`, `album:`, `albumartist:`, `title:`, `genre:`, `path:` --
//!   in that field only (`path:` the file's path, e.g. a folder's name).
//! - `year`, `plays`, `length`, `played`, `track`, `disc` compared with
//!   `:` (equal), `<`, `<=`, `>`, `>=`: `year>=1990`, `plays:0`,
//!   `length<4:00` (or seconds), `played<30d` (within the last 30 days;
//!   `h`, `d`, `w`, `m`, `y`), `played>1y` (not for a year, or never).
//! - `-` before any of them leaves out what it matches.
//! - `sort:` `plays`, `played`, `year`, `length`, `title`, `artist`,
//!   `album`, `random` (`-` before it for the other way round); the
//!   library's order (album artist, album, disc, track) otherwise.
//! - `limit:` the number of songs at most.

use crate::media_library::LibraryTrack;
use crate::store::PlayStats;
use std::cmp::Ordering;
use std::collections::HashMap;
use std::path::PathBuf;

/// The ready-made search a new auto-playlist starts with.
pub const DEFAULT_QUERY: &str = "plays>0 sort:-plays limit:50";

/// A song's text fields a word or `field:` looks in.
#[derive(Clone, Copy, Debug, PartialEq)]
enum TextField {
    Any,
    Title,
    Artist,
    AlbumArtist,
    Album,
    Genre,
    Path,
}

/// A song's numbers a comparison looks at.
#[derive(Clone, Copy, Debug, PartialEq)]
enum NumberField {
    Year,
    Plays,
    /// Seconds.
    Length,
    /// Seconds since it was last played (none: never played).
    SincePlayed,
    Track,
    Disc,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Compare {
    Equal,
    Less,
    LessOrEqual,
    Greater,
    GreaterOrEqual,
}

#[derive(Clone, Debug, PartialEq)]
enum Condition {
    Text(TextField, String),
    Number(NumberField, Compare, f64),
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum SortKey {
    Plays,
    Played,
    Year,
    Length,
    Title,
    Artist,
    Album,
    Random,
}

/// A search, understood.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Query {
    /// Each with whether it's left out (`-`).
    conditions: Vec<(bool, Condition)>,
    sort: Option<(SortKey, bool)>,
    limit: Option<usize>,
}

/// A song as a search sees it.
pub struct Song<'a> {
    pub track: &'a LibraryTrack,
    pub stats: Option<&'a PlayStats>,
}

/// The search's words: split at spaces, `"..."` kept together (quotes
/// removed), a field's value too (`artist:"Miles Davis"`).
fn words(text: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut word = String::new();
    let mut quoted = false;
    for c in text.chars() {
        match c {
            '"' => quoted = !quoted,
            c if c.is_whitespace() && !quoted => {
                if !word.is_empty() {
                    words.push(std::mem::take(&mut word));
                }
            }
            c => word.push(c),
        }
    }
    if !word.is_empty() {
        words.push(word);
    }
    words
}

/// `4:00`, `240`, `1:02:03` as seconds.
fn seconds(text: &str) -> Option<f64> {
    text.split(':').try_fold(0.0, |total, part| part.trim().parse::<f64>().ok().filter(|n| *n >= 0.0).map(|n| total * 60.0 + n))
}

/// `30d`, `12h`, `2w`, `6m`, `1y` (or bare days) as seconds.
fn age(text: &str) -> Option<f64> {
    let text = text.trim();
    let (number, unit) = match text.char_indices().last() {
        Some((at, unit)) if unit.is_ascii_alphabetic() => (&text[..at], unit.to_ascii_lowercase()),
        _ => (text, 'd'),
    };
    let number: f64 = number.parse().ok().filter(|n: &f64| *n >= 0.0)?;
    let unit = match unit {
        'h' => 3600.0,
        'd' => 86_400.0,
        'w' => 7.0 * 86_400.0,
        'm' => 30.0 * 86_400.0,
        'y' => 365.0 * 86_400.0,
        _ => return None,
    };
    Some(number * unit)
}

impl Query {
    /// Reads a search; what it can't understand, said in plain words.
    pub fn parse(text: &str) -> Result<Self, String> {
        let mut query = Query::default();
        for word in words(text) {
            let (excluded, word) = match word.strip_prefix('-') {
                Some(rest) if !rest.is_empty() => (true, rest.to_string()),
                _ => (false, word),
            };
            // The comparison's sign: the first of these in the word.
            let split = ["<=", ">=", "<", ">", ":"]
                .iter()
                .filter_map(|sign| word.find(sign).map(|at| (at, *sign)))
                .min_by_key(|(at, sign)| (*at, std::cmp::Reverse(sign.len())));
            let Some((at, sign)) = split else {
                query.conditions.push((excluded, Condition::Text(TextField::Any, word.to_lowercase())));
                continue;
            };
            let (name, value) = (word[..at].to_lowercase(), word[at + sign.len()..].to_string());
            let compare = match sign {
                "<=" => Compare::LessOrEqual,
                ">=" => Compare::GreaterOrEqual,
                "<" => Compare::Less,
                ">" => Compare::Greater,
                _ => Compare::Equal,
            };
            let text_field = match name.as_str() {
                "title" => Some(TextField::Title),
                "artist" => Some(TextField::Artist),
                "albumartist" => Some(TextField::AlbumArtist),
                "album" => Some(TextField::Album),
                "genre" => Some(TextField::Genre),
                "path" => Some(TextField::Path),
                _ => None,
            };
            if let Some(field) = text_field {
                if compare != Compare::Equal {
                    return Err(format!("“{word}”: {name} is text, so use {name}:"));
                }
                if value.is_empty() {
                    return Err(format!("“{word}”: what should the {name} have in it?"));
                }
                query.conditions.push((excluded, Condition::Text(field, value.to_lowercase())));
                continue;
            }
            match name.as_str() {
                "sort" => {
                    let (descending, key) = match value.strip_prefix('-') {
                        Some(key) => (true, key),
                        None => (false, value.as_str()),
                    };
                    let key = match key.to_lowercase().as_str() {
                        "plays" => SortKey::Plays,
                        "played" => SortKey::Played,
                        "year" => SortKey::Year,
                        "length" => SortKey::Length,
                        "title" => SortKey::Title,
                        "artist" => SortKey::Artist,
                        "album" => SortKey::Album,
                        "random" => SortKey::Random,
                        _ => return Err(format!("“{word}”: sort by plays, played, year, length, title, artist, album or random")),
                    };
                    query.sort = Some((key, descending));
                }
                "limit" => {
                    let limit = value.parse::<usize>().ok().filter(|n| *n > 0);
                    query.limit = Some(limit.ok_or_else(|| format!("“{word}”: limit to how many songs?"))?);
                }
                _ => {
                    let field = match name.as_str() {
                        "year" => NumberField::Year,
                        "plays" => NumberField::Plays,
                        "length" => NumberField::Length,
                        "played" => NumberField::SincePlayed,
                        "track" => NumberField::Track,
                        "disc" => NumberField::Disc,
                        _ => {
                            return Err(format!(
                                "“{word}”: there's no “{name}” to search (artist, album, albumartist, title, genre, path, year, plays, length, played, track, disc, sort, limit)"
                            ))
                        }
                    };
                    let number = match field {
                        NumberField::Length => seconds(&value),
                        NumberField::SincePlayed => age(&value),
                        _ => value.parse::<f64>().ok(),
                    };
                    let number = number.ok_or_else(|| match field {
                        NumberField::Length => format!("“{word}”: a length is like 4:00 or 240"),
                        NumberField::SincePlayed => format!("“{word}”: a time is like 30d, 12h, 2w, 6m or 1y"),
                        _ => format!("“{word}”: “{value}” isn't a number"),
                    })?;
                    query.conditions.push((excluded, Condition::Number(field, compare, number)));
                }
            }
        }
        Ok(query)
    }

    /// Whether `song` is one the search finds, `now` being the time (Unix
    /// seconds).
    fn matches(&self, song: &Song, now: i64) -> bool {
        self.conditions.iter().all(|(excluded, condition)| condition.holds(song, now) != *excluded)
    }

    /// The paths of the songs among `songs` the search finds, in its order
    /// and up to its limit.
    pub fn run(&self, songs: &[Song], now: i64) -> Vec<PathBuf> {
        let mut found: Vec<&Song> = songs.iter().filter(|song| self.matches(song, now)).collect();
        match self.sort {
            Some((SortKey::Random, _)) => {
                use rand::seq::SliceRandom;
                found.shuffle(&mut rand::rng());
            }
            Some((key, descending)) => {
                // Stable: what ties stays in the library's order.
                found.sort_by(|a, b| library_order(a, b));
                found.sort_by(|a, b| {
                    let order = compare_by(key, a, b, now);
                    if descending { order.reverse() } else { order }
                });
            }
            None => found.sort_by(|a, b| library_order(a, b)),
        }
        found.into_iter().take(self.limit.unwrap_or(usize::MAX)).map(|song| song.track.path.clone()).collect()
    }
}

impl Condition {
    fn holds(&self, song: &Song, now: i64) -> bool {
        let tags = &song.track.tags;
        match self {
            Condition::Text(field, wanted) => {
                let has = |text: &str| text.to_lowercase().contains(wanted.as_str());
                match field {
                    TextField::Any => [&tags.title, &tags.artist, &tags.album_artist, &tags.album, &tags.genre]
                        .iter()
                        .any(|text| has(text)),
                    TextField::Title => has(&tags.title),
                    TextField::Artist => has(&tags.artist),
                    TextField::AlbumArtist => has(if tags.album_artist.is_empty() { &tags.artist } else { &tags.album_artist }),
                    TextField::Album => has(&tags.album),
                    TextField::Genre => has(&tags.genre),
                    TextField::Path => has(&song.track.path.to_string_lossy()),
                }
            }
            Condition::Number(field, compare, wanted) => {
                let value = match field {
                    NumberField::Year => year(&tags.date).map(f64::from),
                    NumberField::Plays => Some(song.stats.map_or(0, |s| s.count) as f64),
                    NumberField::Length => Some(tags.duration.as_secs_f64()),
                    NumberField::SincePlayed => song.stats.map(|s| (now - s.last_played).max(0) as f64),
                    NumberField::Track => tags.track_number.map(f64::from),
                    NumberField::Disc => tags.disc_number.map(f64::from),
                };
                let Some(value) = value else {
                    // Never played: as long ago as can be -- found by
                    // "not for a while" (`played>`), not by "lately".
                    return *field == NumberField::SincePlayed && matches!(compare, Compare::Greater | Compare::GreaterOrEqual);
                };
                match compare {
                    // A length or a time to the second; the rest exact.
                    Compare::Equal => match field {
                        NumberField::Length => (value - wanted).abs() < 1.0,
                        _ => value == *wanted,
                    },
                    Compare::Less => value < *wanted,
                    Compare::LessOrEqual => value <= *wanted,
                    Compare::Greater => value > *wanted,
                    Compare::GreaterOrEqual => value >= *wanted,
                }
            }
        }
    }
}

/// The year a date starts with ("1959", "1959-08-17").
fn year(date: &str) -> Option<u32> {
    let digits: String = date.trim().chars().take_while(char::is_ascii_digit).collect();
    (digits.len() == 4).then(|| digits.parse().ok()).flatten()
}

/// The media library's order: album artist, album, disc, track, title.
fn library_order(a: &Song, b: &Song) -> Ordering {
    let key = |song: &Song| {
        let tags = &song.track.tags;
        let artist = if tags.album_artist.is_empty() { &tags.artist } else { &tags.album_artist };
        (artist.to_lowercase(), tags.album.to_lowercase(), tags.disc_number, tags.track_number, tags.title.to_lowercase())
    };
    key(a).cmp(&key(b))
}

fn compare_by(key: SortKey, a: &Song, b: &Song, now: i64) -> Ordering {
    let plays = |song: &Song| song.stats.map_or(0, |s| s.count);
    // Never played: longer ago than anything played.
    let since = |song: &Song| song.stats.map_or(i64::MAX, |s| now - s.last_played);
    let (ta, tb) = (&a.track.tags, &b.track.tags);
    match key {
        SortKey::Plays => plays(a).cmp(&plays(b)),
        // Most recently played first, as "sort by played" means.
        SortKey::Played => since(a).cmp(&since(b)),
        SortKey::Year => year(&ta.date).cmp(&year(&tb.date)),
        SortKey::Length => ta.duration.cmp(&tb.duration),
        SortKey::Title => ta.title.to_lowercase().cmp(&tb.title.to_lowercase()),
        SortKey::Artist => ta.artist.to_lowercase().cmp(&tb.artist.to_lowercase()),
        SortKey::Album => ta.album.to_lowercase().cmp(&tb.album.to_lowercase()),
        SortKey::Random => Ordering::Equal,
    }
}

/// What `query` finds among the library's `tracks` (their play statistics
/// in `stats`), at `now`.
pub fn run(query: &Query, tracks: &[LibraryTrack], stats: &HashMap<PathBuf, PlayStats>, now: i64) -> Vec<PathBuf> {
    let songs: Vec<Song> = tracks.iter().map(|track| Song { track, stats: stats.get(&track.path) }).collect();
    query.run(&songs, now)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    const NOW: i64 = 1_800_000_000;
    const DAY: i64 = 86_400;

    /// A song at `path`: its artist, album, title, date and genre, its
    /// number and length.
    fn track(path: &str, [artist, album, title, date, genre]: [&str; 5], number: u32, seconds: u64) -> LibraryTrack {
        LibraryTrack {
            path: PathBuf::from(path),
            modified: 0,
            size: 0,
            tags: engine::LibraryTags {
                title: title.into(),
                artist: artist.into(),
                album_artist: String::new(),
                album: album.into(),
                track_number: Some(number),
                disc_number: None,
                date: date.into(),
                genre: genre.into(),
                duration: Duration::from_secs(seconds),
            },
        }
    }

    fn library() -> (Vec<LibraryTrack>, HashMap<PathBuf, PlayStats>) {
        let tracks = vec![
            track("/m/Miles Davis/Kind of Blue/1.flac", ["Miles Davis", "Kind of Blue", "So What", "1959", "Jazz"], 1, 562),
            track("/m/Miles Davis/Kind of Blue/2.flac", ["Miles Davis", "Kind of Blue", "Freddie Freeloader", "1959-08-17", "Jazz"], 2, 586),
            track("/m/Daft Punk/Discovery/1.mp3", ["Daft Punk", "Discovery", "One More Time", "2001", "Electronic"], 1, 320),
            track("/m/Daft Punk/Discovery/2.mp3", ["Daft Punk", "Discovery", "Aerodynamic", "2001", "Electronic"], 2, 207),
            track("/m/Misc/song.ogg", ["Nobody", "", "Untitled", "", ""], 1, 95),
        ];
        let stats = HashMap::from([
            (PathBuf::from("/m/Daft Punk/Discovery/1.mp3"), PlayStats { count: 12, first_played: NOW - 400 * DAY, last_played: NOW - 2 * DAY }),
            (PathBuf::from("/m/Miles Davis/Kind of Blue/1.flac"), PlayStats { count: 3, first_played: NOW - 900 * DAY, last_played: NOW - 500 * DAY }),
            (PathBuf::from("/m/Daft Punk/Discovery/2.mp3"), PlayStats { count: 5, first_played: NOW - 20 * DAY, last_played: NOW - 10 * DAY }),
        ]);
        (tracks, stats)
    }

    /// The titles `text` finds.
    fn find(text: &str) -> Vec<String> {
        let (tracks, stats) = library();
        let query = Query::parse(text).unwrap_or_else(|e| panic!("{text}: {e}"));
        run(&query, &tracks, &stats, NOW)
            .iter()
            .map(|path| tracks.iter().find(|t| &t.path == path).unwrap().tags.title.clone())
            .collect()
    }

    #[test]
    fn words_and_fields_find_songs() {
        assert_eq!(find("miles"), ["So What", "Freddie Freeloader"]);
        assert_eq!(find("jazz what"), ["So What"], "every word");
        assert_eq!(find("artist:daft"), ["One More Time", "Aerodynamic"]);
        assert_eq!(find("album:\"kind of\""), ["So What", "Freddie Freeloader"]);
        assert_eq!(find("\"one more\""), ["One More Time"]);
        assert_eq!(find("path:misc"), ["Untitled"]);
        assert_eq!(find("-genre:jazz -electronic"), ["Untitled"]);
        assert_eq!(find("").len(), 5, "nothing asked: everything, in the library's order");
        assert_eq!(find("")[0], "One More Time", "Daft Punk before Miles Davis before Nobody");
    }

    #[test]
    fn numbers_compare() {
        assert_eq!(find("year<1990"), ["So What", "Freddie Freeloader"], "a full date's year");
        assert_eq!(find("year:2001 track:2"), ["Aerodynamic"]);
        assert_eq!(find("plays:0"), ["Freddie Freeloader", "Untitled"]);
        assert_eq!(find("plays>=5"), ["One More Time", "Aerodynamic"]);
        assert_eq!(find("length<4:00"), ["Aerodynamic", "Untitled"]);
        assert_eq!(find("length>=562 length<=562"), ["So What"]);
        assert_eq!(find("played<1w"), ["One More Time"], "within the week");
        assert_eq!(find("played<30d"), ["One More Time", "Aerodynamic"]);
        // Not played for a year: long ago, or never.
        assert_eq!(find("played>1y"), ["So What", "Freddie Freeloader", "Untitled"]);
        assert_eq!(find("-year>0"), ["Untitled"], "no year: not more than 0");
    }

    #[test]
    fn sort_and_limit() {
        assert_eq!(find("sort:-plays limit:2"), ["One More Time", "Aerodynamic"]);
        assert_eq!(find("plays>0 sort:plays"), ["So What", "Aerodynamic", "One More Time"]);
        assert_eq!(find("sort:played limit:3"), ["One More Time", "Aerodynamic", "So What"], "most recent first");
        assert_eq!(find("sort:-length limit:1"), ["Freddie Freeloader"]);
        assert_eq!(find("sort:title limit:2"), ["Aerodynamic", "Freddie Freeloader"]);
        assert_eq!(find(DEFAULT_QUERY), ["One More Time", "Aerodynamic", "So What"]);
        let mut random = find("sort:random");
        random.sort();
        assert_eq!(random.len(), 5);
    }

    #[test]
    fn what_isnt_understood_is_said() {
        for (text, says) in [
            ("yeer>2000", "there's no “yeer”"),
            ("year>soon", "isn't a number"),
            ("length<long", "4:00"),
            ("played<ages", "30d"),
            ("sort:mood", "sort by"),
            ("limit:0", "how many"),
            ("artist>x", "artist:"),
            ("genre:", "what should"),
        ] {
            let error = Query::parse(text).unwrap_err();
            assert!(error.contains(says), "{text}: {error}");
        }
        assert!(Query::parse("-").is_ok(), "a lone dash is a word");
    }
}
