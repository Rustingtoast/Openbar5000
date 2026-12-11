//! A playlist and its songs, as the engine plays them.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

/// What's known about a song: its tags, and its file's format. Tags it
/// doesn't have are empty (or `None`).
#[derive(Debug, Clone, Default)]
pub struct TrackMetadata {
    /// The title tag; the file's name when it has none.
    pub title: String,
    /// The artist tag.
    pub artist: String,
    /// The album's artist when tagged (often unset); "" otherwise.
    pub album_artist: String,
    /// The album tag.
    pub album: String,
    /// Its number on the album.
    pub track_number: Option<u32>,
    /// Which disc of the album it's on.
    pub disc_number: Option<u32>,
    /// Release/recording date exactly as tagged (often just a year, e.g.
    /// "2025", sometimes a full "2019-11-15") -- empty if untagged.
    pub date: String,
    /// The genre tag.
    pub genre: String,
    /// The composer tag.
    pub composer: String,
    /// Beats a minute, if tagged.
    pub bpm: Option<u32>,
    /// Size of the file on disk, in bytes.
    pub file_size: u64,
    /// How long it plays (zero if the file doesn't say).
    pub duration: Duration,
    /// Embedded cover art, already decoded and shrunk to playlist-thumbnail
    /// size at load time (off the UI thread). Full-size art is deliberately
    /// not kept: a 3000px cover is ~36 MB of pixels, and a large playlist
    /// holds hundreds of them. `Arc` so the playlist clones sent to the UI
    /// stay cheap.
    pub cover_thumbnail: Option<Arc<CoverThumbnail>>,
    /// Short codec label for display, e.g. "FLAC", "MP3".
    pub format_label: String,
    /// The average bitrate, in kilobits a second.
    pub bitrate_kbps: Option<u32>,
    /// Frames a second, in Hz.
    pub sample_rate: Option<u32>,
    /// Bits a sample, for formats that have a fixed depth (not MP3).
    pub bit_depth: Option<u8>,
    /// Its ReplayGain tags, for evening out loudness (see `LoudnessMode`).
    pub replaygain: crate::ReplayGainTags,
}

/// Straight (non-premultiplied) RGBA8 pixels, row-major.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoverThumbnail {
    /// In pixels.
    pub width: u32,
    /// In pixels.
    pub height: u32,
    /// `width * height * 4` bytes.
    pub rgba: Vec<u8>,
}

/// A song in a playlist.
#[derive(Debug, Clone)]
pub struct Track {
    /// Its file.
    pub path: PathBuf,
    /// Its tags and format, as read when it was loaded.
    pub metadata: TrackMetadata,
}

/// The songs the engine plays, in order, and which one is current.
#[derive(Debug, Clone, Default)]
pub struct Playlist {
    tracks: Vec<Track>,
    current_index: Option<usize>,
}

impl Playlist {
    /// An empty playlist.
    pub fn new() -> Self {
        Self::default()
    }

    /// `tracks`, none of them current yet.
    pub fn from_tracks(tracks: Vec<Track>) -> Self {
        Self {
            tracks,
            current_index: None,
        }
    }

    /// Its songs, in order.
    pub fn tracks(&self) -> &[Track] {
        &self.tracks
    }

    /// How many songs it has.
    pub fn len(&self) -> usize {
        self.tracks.len()
    }

    /// Whether it has none.
    pub fn is_empty(&self) -> bool {
        self.tracks.is_empty()
    }

    /// Where the current song is, if one is.
    pub fn current_index(&self) -> Option<usize> {
        self.current_index
    }

    /// The current song, if one is.
    pub fn current(&self) -> Option<&Track> {
        self.current_index.and_then(|i| self.tracks.get(i))
    }

    /// Makes the song at `index` current, and returns it; `None`, changing
    /// nothing, if there's no song there.
    pub fn set_current_index(&mut self, index: usize) -> Option<&Track> {
        if index < self.tracks.len() {
            self.current_index = Some(index);
            self.tracks.get(index)
        } else {
            None
        }
    }

    /// Advances to the next track, returning it, or `None` at end of playlist.
    pub fn advance(&mut self) -> Option<&Track> {
        let next = match self.current_index {
            Some(i) => i + 1,
            None => 0,
        };
        self.set_current_index(next)
    }

    /// Moves to the previous track, returning it, or `None` if already at the start.
    pub fn retreat(&mut self) -> Option<&Track> {
        match self.current_index {
            Some(i) if i > 0 => self.set_current_index(i - 1),
            _ => None,
        }
    }

    /// Removes the track at `index`, if any, adjusting `current_index` so it
    /// still points at the same track (or `None` if that track was the one
    /// removed -- the caller is responsible for stopping playback in that
    /// case).
    pub fn remove(&mut self, index: usize) {
        if index >= self.tracks.len() {
            return;
        }
        self.tracks.remove(index);
        self.current_index = match self.current_index {
            Some(current) if current == index => None,
            Some(current) if current > index => Some(current - 1),
            other => other,
        };
    }

    /// Reorders the playlist so position `k` holds the track previously at
    /// `order[k]`, keeping `current_index` on the same track. Returns
    /// `false` (and changes nothing) unless `order` is a permutation of
    /// `0..len()` -- e.g. one computed against a playlist that has since
    /// changed length.
    pub fn reorder(&mut self, order: &[usize]) -> bool {
        if !is_permutation(order, self.tracks.len()) {
            return false;
        }
        let mut old: Vec<Option<Track>> = self.tracks.drain(..).map(Some).collect();
        self.tracks = order
            .iter()
            .map(|&i| old[i].take().expect("permutation visits each index once"))
            .collect();
        self.current_index = self
            .current_index
            .and_then(|current| order.iter().position(|&i| i == current));
        true
    }

    /// Replaces every track's metadata (one entry per track, in order),
    /// keeping order and `current_index` untouched. Ignored on a length
    /// mismatch.
    pub fn replace_metadata(&mut self, metadata: Vec<TrackMetadata>) {
        if metadata.len() != self.tracks.len() {
            return;
        }
        for (track, metadata) in self.tracks.iter_mut().zip(metadata) {
            track.metadata = metadata;
        }
    }

    /// Songs whose files were renamed get their new paths (`moves`: old to
    /// new); `true` if any did.
    pub fn rename_files(&mut self, moves: &std::collections::HashMap<PathBuf, PathBuf>) -> bool {
        let mut renamed = false;
        for track in &mut self.tracks {
            if let Some(new) = moves.get(&track.path) {
                track.path = new.clone();
                renamed = true;
            }
        }
        renamed
    }

    /// Takes every song out.
    pub fn clear(&mut self) {
        self.tracks.clear();
        self.current_index = None;
    }
}

/// `true` if `order` contains every index in `0..len` exactly once.
pub(crate) fn is_permutation(order: &[usize], len: usize) -> bool {
    if order.len() != len {
        return false;
    }
    let mut seen = vec![false; len];
    order
        .iter()
        .all(|&i| i < len && !std::mem::replace(&mut seen[i], true))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(name: &str) -> Track {
        Track {
            path: PathBuf::from(name),
            metadata: TrackMetadata::default(),
        }
    }

    fn names(playlist: &Playlist) -> Vec<String> {
        playlist
            .tracks()
            .iter()
            .map(|t| t.path.display().to_string())
            .collect()
    }

    #[test]
    fn reorder_moves_tracks_and_follows_the_current_one() {
        let mut playlist = Playlist::from_tracks(vec![track("a"), track("b"), track("c")]);
        playlist.set_current_index(0);
        assert!(playlist.reorder(&[2, 0, 1]));
        assert_eq!(names(&playlist), ["c", "a", "b"]);
        assert_eq!(playlist.current_index(), Some(1));
    }

    #[test]
    fn reorder_rejects_non_permutations() {
        let mut playlist = Playlist::from_tracks(vec![track("a"), track("b")]);
        assert!(!playlist.reorder(&[0, 0]));
        assert!(!playlist.reorder(&[0]));
        assert!(!playlist.reorder(&[0, 2]));
        assert_eq!(names(&playlist), ["a", "b"]);
    }

    /// Thousands of random edits, each checked against a plain list of
    /// names and which one is current: the playlist never loses, doubles or
    /// misplaces a song, and its current song is always the one it was.
    #[test]
    fn any_edits_keep_the_songs_and_the_current_one_straight() {
        use rand::rngs::StdRng;
        use rand::seq::SliceRandom;
        use rand::{RngExt, SeedableRng};

        let mut rng = StdRng::seed_from_u64(42);
        let mut playlist = Playlist::new();
        let (mut model, mut current): (Vec<String>, Option<String>) = (Vec::new(), None);
        let mut next_name = 0;
        for step in 0..20_000 {
            let len = model.len();
            // Indices in range, just past it, and far past it.
            let index = match rng.random_range(0..5) {
                0 => usize::MAX,
                1 => len,
                _ => rng.random_range(0..len.max(1)),
            };
            match rng.random_range(0..9) {
                0 | 1 => {
                    let names: Vec<String> = (0..rng.random_range(1..4))
                        .map(|_| {
                            next_name += 1;
                            format!("song-{next_name}")
                        })
                        .collect();
                    let mut tracks = playlist.tracks().to_vec();
                    tracks.extend(names.iter().map(|name| track(name)));
                    let keep = playlist.current_index();
                    playlist = Playlist::from_tracks(tracks);
                    if let Some(keep) = keep {
                        playlist.set_current_index(keep);
                    }
                    model.extend(names);
                }
                2 => {
                    let found = playlist.set_current_index(index).map(|t| t.path.display().to_string());
                    if index < len {
                        current = Some(model[index].clone());
                        assert_eq!(found, current);
                    } else {
                        assert!(found.is_none());
                    }
                }
                3 => {
                    let found = playlist.advance().map(|t| t.path.display().to_string());
                    let at = current.as_ref().map_or(0, |c| model.iter().position(|m| m == c).unwrap() + 1);
                    let expected = model.get(at).cloned();
                    assert_eq!(found, expected);
                    if expected.is_some() {
                        current = expected;
                    }
                }
                4 => {
                    let found = playlist.retreat().map(|t| t.path.display().to_string());
                    let at = current.as_ref().and_then(|c| model.iter().position(|m| m == c));
                    let expected = at.filter(|&at| at > 0).map(|at| model[at - 1].clone());
                    assert_eq!(found, expected);
                    if expected.is_some() {
                        current = expected;
                    }
                }
                5 => {
                    playlist.remove(index);
                    if index < len {
                        let removed = model.remove(index);
                        if current.as_ref() == Some(&removed) {
                            current = None;
                        }
                    }
                }
                6 => {
                    let mut order: Vec<usize> = (0..len).collect();
                    order.shuffle(&mut rng);
                    // Now and then not a permutation: turned down.
                    let valid = rng.random_range(0..4) != 0 || len == 0;
                    if !valid {
                        match rng.random_range(0..3) {
                            0 => order.push(0),
                            1 => order[0] = len,
                            _ => {
                                order.pop();
                            }
                        }
                    }
                    assert_eq!(playlist.reorder(&order), valid, "step {step}");
                    if valid {
                        model = order.iter().map(|&i| model[i].clone()).collect();
                    }
                }
                7 => {
                    // The wrong number of entries is ignored.
                    let count = if rng.random() { len } else { len + 1 };
                    playlist.replace_metadata(vec![TrackMetadata { title: "t".into(), ..Default::default() }; count]);
                    if count == len {
                        assert!(playlist.tracks().iter().all(|t| t.metadata.title == "t"));
                    }
                }
                _ => {
                    if rng.random_range(0..20) == 0 {
                        playlist.clear();
                        model.clear();
                        current = None;
                    }
                }
            }
            assert_eq!(names(&playlist), model, "step {step}");
            assert_eq!(playlist.len(), model.len());
            assert_eq!(playlist.is_empty(), model.is_empty());
            let now = playlist.current().map(|t| t.path.display().to_string());
            assert_eq!(now, current, "step {step}");
            assert!(playlist.current_index().is_none_or(|i| i < playlist.len()));
        }
    }
}
