//! The demo (`cargo run --bin demo`, [`crate::Start::Demo`]): the app on a
//! made-up library, with two years of listening behind it, for showing it
//! off and trying it out.
//!
//! Everything is the demo's own, in a folder of the user's cache (see
//! [`root`]): its settings and database (`profile`, made fresh at every
//! start, so the demo always starts the same) and its music (`music`, made
//! once). Nothing of the user's own is read or changed.
//!
//! The music is three albums of generated songs, with covers drawn here
//! and synced lyrics. The listening history is two years of plays of
//! them, and of two older albums no longer in the library, with tastes
//! that change over time: so both years have a year in review worth
//! seeing. The plugins are the examples from the source tree, Shelf (the
//! skin) among them. Preferences > Appearance > Logo has "Pretend it's",
//! to see each holiday's logo.

use crate::stats::Play;
use crate::store::Store;
use chrono::{Datelike, Local, TimeZone};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

/// Whether this is the demo.
pub fn active() -> bool {
    ACTIVE.load(Ordering::Relaxed)
}

static ACTIVE: AtomicBool = AtomicBool::new(false);

/// The demo's folder: in the user's own cache, which only they can write
/// to -- not the system's temporary folder, where another user could make
/// it first and have the demo load their plugins and database. Its songs
/// can be made again, so a cache is where they belong.
fn root() -> PathBuf {
    cache_dir().join("openbar5000-demo")
}

/// `~/Library/Caches`.
#[cfg(target_os = "macos")]
fn cache_dir() -> PathBuf {
    crate::settings::home_dir().join("Library/Caches")
}

/// `%LOCALAPPDATA%`, normally `C:\Users\<name>\AppData\Local`.
#[cfg(target_os = "windows")]
fn cache_dir() -> PathBuf {
    std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir)
}

/// `$XDG_CACHE_HOME`, normally `~/.cache`.
#[cfg(all(unix, not(target_os = "macos")))]
fn cache_dir() -> PathBuf {
    std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .filter(|dir| dir.is_absolute())
        .unwrap_or_else(|| crate::settings::home_dir().join(".cache"))
}

fn profile() -> PathBuf {
    root().join("profile")
}

fn music() -> PathBuf {
    root().join("music")
}

/// Makes the demo's folders the app's: before anything reads a file.
pub fn use_profile() {
    ACTIVE.store(true, Ordering::Relaxed);
    crate::settings::use_config_dir(profile());
    let mut plugins = vec![profile().join("plugins")];
    // Run from the source tree (`cargo run`): its example plugins.
    let examples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugins/examples");
    if examples.is_dir() {
        plugins.push(examples);
    }
    crate::mods::use_search_dirs(plugins);
}

/// A fresh profile, and the music, made if it isn't there yet.
pub fn prepare() {
    prepare_in(&profile(), &music());
}

/// [`prepare`], in these folders.
fn prepare_in(profile: &Path, music: &Path) {
    let _ = std::fs::remove_dir_all(profile);
    if let Err(e) = std::fs::create_dir_all(profile) {
        tracing::error!("demo: couldn't make its folder {}: {e}", profile.display());
    }
    if let Err(e) = make_music(music) {
        tracing::error!("demo: couldn't make its songs: {e}");
    }
}

/// Fills the fresh database: the songs in playlists and the library, the
/// welcome seen, and the two years of listening.
pub fn fill(store: &Store) {
    fill_from(store, &music());
}

/// [`fill`], with the songs in `music`.
fn fill_from(store: &Store, music: &Path) {
    let songs = songs(music);
    let paths = |album: &str| -> Vec<PathBuf> { songs.iter().filter(|s| album.is_empty() || s.album == album).map(|s| s.path.clone()).collect() };
    store.save_playlist(crate::store::DEFAULT_PLAYLIST_ID, &paths(""));
    store.create_playlist("Quiet Hours", &paths("Quiet Hours"));
    store.create_playlist("Night Drive", &paths("Night Drive"));

    let mut settings = crate::settings::Settings::load(store);
    settings.welcome_seen = true;
    settings.last_seen_version = crate::release_notes::VERSION.to_string();
    settings.library_folders = vec![music.to_path_buf()];
    settings.volume = 0.5;
    settings.save(store);

    let plays = history(&songs, Local::now().timestamp(), &Local);
    if let Err(e) = store.import_plays(&plays) {
        tracing::error!("demo: couldn't write its listening history: {e}");
    }
    tracing::info!("demo: {} songs, {} plays over two years, in {}", songs.len(), plays.len(), music.display());
}

// --- The music -----------------------------------------------------------

/// The demo's albums: in the library, with music, covers and lyrics.
const ALBUMS: [Album; 3] = [
    Album {
        artist: "Openbar Ensemble",
        title: "Demo Session",
        genre: "Indie",
        cover: planet_cover,
        songs: &["Morning Light", "Paper Planets", "Slow Orbit", "Golden Hour", "Night Train", "Ink and Petals", "Velvet Static", "Last Encore"],
    },
    Album { artist: "Mira Vale", title: "Quiet Hours", genre: "Folk", cover: record_cover, songs: &["Lantern", "Harbour Song", "Small Rain", "Home by Noon"] },
    Album { artist: "Neon Static", title: "Night Drive", genre: "Synthwave", cover: grid_cover, songs: &["Overpass", "Chrome Hearts", "Sodium Lights", "Exit 9"] },
];

/// Albums once listened to, no longer in the library: they're only in
/// the listening history (as a deleted file would be).
const GONE: [Album; 2] = [
    Album { artist: "Copper Coast", title: "Low Tide", genre: "Rock", cover: planet_cover, songs: &["Saltwater", "Breakwall", "Gulls", "Ferry Lights"] },
    Album { artist: "The Late Bloomers", title: "Sundays", genre: "Jazz", cover: record_cover, songs: &["Brunch", "Slow Waltz", "Rainy Window"] },
];

struct Album {
    artist: &'static str,
    title: &'static str,
    genre: &'static str,
    /// Its cover, as SVG.
    cover: fn() -> String,
    songs: &'static [&'static str],
}

/// A song of the demo's, in the library or gone.
#[derive(Debug, Clone, PartialEq)]
struct Song {
    path: PathBuf,
    title: String,
    artist: String,
    album: String,
    genre: String,
    seconds: u32,
}

/// The songs' lines, sung in turn.
const LYRICS: [&str; 12] = [
    "Morning light across the floor",
    "Dust is dancing by the door",
    "Put the needle, let it play",
    "Spin the quiet hours away",
    "Paper planets, golden thread",
    "Every song a word unsaid",
    "Turn it up and let it ring",
    "Hear the little records sing",
    "Coffee cooling on the sill",
    "All the world is standing still",
    "One more side before we go",
    "Let the morning take it slow",
];

/// Samples a second: plenty for these songs, and a quarter of a CD's size.
const RATE: u32 = 22_050;

/// Changed when the songs change: those made before are made again.
const MUSIC_VERSION: &str = "1";

/// The library's songs, in album order, and how long each is.
fn songs(dir: &Path) -> Vec<Song> {
    let mut seed = 0;
    let mut songs = Vec::new();
    for album in &ALBUMS {
        let folder = dir.join(format!("{} - {}", album.artist, album.title));
        for (number, title) in album.songs.iter().enumerate() {
            seed += 1;
            songs.push(Song {
                path: folder.join(format!("{:02} {title}.wav", number + 1)),
                title: title.to_string(),
                artist: album.artist.into(),
                album: album.title.into(),
                genre: album.genre.into(),
                seconds: 95 + (seed * 7) % 40,
            });
        }
    }
    songs
}

/// The songs no longer in the library.
fn gone_songs() -> Vec<Song> {
    let mut songs = Vec::new();
    for (a, album) in GONE.iter().enumerate() {
        for (number, title) in album.songs.iter().enumerate() {
            songs.push(Song {
                path: root().join("gone").join(album.artist).join(format!("{:02} {title}.flac", number + 1)),
                title: title.to_string(),
                artist: album.artist.into(),
                album: album.title.into(),
                genre: album.genre.into(),
                seconds: 190 + ((a * 5 + number) as u32 * 23) % 80,
            });
        }
    }
    songs
}

/// Makes the songs in `dir`, unless they're there as this version makes
/// them. Each song on a thread of its own: it's a few seconds' work.
fn make_music(dir: &Path) -> Result<(), String> {
    let marker = dir.join(".made");
    if std::fs::read_to_string(&marker).ok().as_deref() == Some(MUSIC_VERSION) {
        return Ok(());
    }
    eprintln!("Making the demo's songs in {} (only the first time)...", dir.display());
    let _ = std::fs::remove_dir_all(dir);
    let songs = songs(dir);
    let covers: Vec<Vec<u8>> = ALBUMS.iter().map(|album| cover_jpeg(&(album.cover)())).collect::<Result<_, _>>()?;
    let results: Vec<Result<(), String>> = std::thread::scope(|scope| {
        let covers = &covers;
        let jobs: Vec<_> = songs
            .iter()
            .enumerate()
            .map(|(seed, song)| {
                scope.spawn(move || {
                    let album = ALBUMS.iter().position(|a| a.title == song.album).unwrap_or(0);
                    let total = ALBUMS[album].songs.len();
                    make_song(song, seed as u64 + 1, total, &covers[album])
                })
            })
            .collect();
        jobs.into_iter().map(|job| job.join().unwrap_or_else(|_| Err("a song's thread failed".into()))).collect()
    });
    results.into_iter().collect::<Result<(), String>>()?;
    std::fs::write(&marker, MUSIC_VERSION).map_err(|e| e.to_string())
}

/// One song: its sound, tags, cover and lyrics.
fn make_song(song: &Song, seed: u64, total: usize, cover: &[u8]) -> Result<(), String> {
    let folder = song.path.parent().ok_or("no folder")?;
    std::fs::create_dir_all(folder).map_err(|e| e.to_string())?;
    write_wav(&song.path, &synth(seed, song.seconds)).map_err(|e| format!("{}: {e}", song.path.display()))?;
    let number = song.path.file_name().and_then(|n| n.to_str()).and_then(|n| n.get(..2)).and_then(|n| n.parse::<u32>().ok()).unwrap_or(1);
    use engine::{PictureKind, TagEdit, TagField};
    let edit = TagEdit {
        fields: vec![
            (TagField::Title, song.title.clone()),
            (TagField::Artist, song.artist.clone()),
            (TagField::Album, song.album.clone()),
            (TagField::TrackNumber, number.to_string()),
            (TagField::TrackTotal, total.to_string()),
            (TagField::Year, "2026".into()),
            (TagField::Genre, song.genre.clone()),
        ],
        pictures: vec![(PictureKind::Front, Some(cover.to_vec()))],
    };
    engine::edit_tags(&song.path, &edit)?;
    engine::write_lyrics(&song.path, &lrc(song.seconds))
}

/// Lyrics with times: a line every four and a half seconds.
fn lrc(seconds: u32) -> String {
    let mut lines = Vec::new();
    let mut at = 4.0f64;
    let mut line = 0;
    while at < f64::from(seconds) - 4.0 {
        lines.push(format!("[{:02}:{:05.2}]{}", (at / 60.0) as u32, at % 60.0, LYRICS[line % LYRICS.len()]));
        at += 4.5;
        line += 1;
    }
    lines.join("\n")
}

/// A mono 16-bit WAV file.
fn write_wav(path: &Path, samples: &[i16]) -> std::io::Result<()> {
    let data = (samples.len() * 2) as u32;
    let mut bytes = Vec::with_capacity(44 + data as usize);
    bytes.extend_from_slice(b"RIFF");
    bytes.extend_from_slice(&(36 + data).to_le_bytes());
    bytes.extend_from_slice(b"WAVEfmt ");
    bytes.extend_from_slice(&16u32.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes()); // PCM
    bytes.extend_from_slice(&1u16.to_le_bytes()); // mono
    bytes.extend_from_slice(&RATE.to_le_bytes());
    bytes.extend_from_slice(&(RATE * 2).to_le_bytes());
    bytes.extend_from_slice(&2u16.to_le_bytes());
    bytes.extend_from_slice(&16u16.to_le_bytes());
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&data.to_le_bytes());
    for sample in samples {
        bytes.extend_from_slice(&sample.to_le_bytes());
    }
    std::fs::write(path, bytes)
}

/// A song: four chords from a key, a bass on each beat, a bell on top
/// and a brush on the off-beats, faded in and out. `seed` picks the key,
/// the tempo and the chords.
fn synth(seed: u64, seconds: u32) -> Vec<i16> {
    const CHORDS: [[f64; 4]; 4] = [[0.0, 4.0, 7.0, 11.0], [0.0, 3.0, 7.0, 10.0], [0.0, 5.0, 9.0, 12.0], [0.0, 4.0, 7.0, 9.0]];
    let mut random = Random::new(seed);
    let root = 110.0 * 2f64.powf(random.below(12) as f64 / 12.0);
    let beat = 60.0 / [84.0, 96.0, 108.0, 120.0][random.below(4)];
    let chords: Vec<[f64; 4]> = (0..4).map(|_| CHORDS[random.below(4)]).collect();
    let bar = beat * 4.0;
    let length = f64::from(seconds);
    let tau = std::f64::consts::TAU;
    (0..seconds * RATE)
        .map(|i| {
            let t = f64::from(i) / f64::from(RATE);
            let chord = &chords[(t / bar) as usize % 4];
            let pos = (t % beat) / beat;
            let envelope = (-3.0 * pos).exp();
            let mut s = 0.0;
            for (k, semitones) in chord.iter().enumerate() {
                let f = root * 2f64.powf(semitones / 12.0);
                s += (tau * f * t).sin() * (0.18 / (k + 1) as f64) * (0.5 + 0.5 * envelope);
                s += (tau * f * 4.0 * t).sin() * 0.03 * envelope;
            }
            s += (tau * root / 2.0 * t).sin() * 0.25 * envelope;
            if pos < 0.04 && (t / beat) as u64 % 2 == 1 {
                s += (random.unit() - 0.5) * 0.5 * (1.0 - pos / 0.04);
            }
            let fade = (t / 2.0).min((length - t) / 3.0).min(1.0);
            ((s * fade).clamp(-1.0, 1.0) * 26_000.0) as i16
        })
        .collect()
}

/// A small, fixed sequence of random numbers (xorshift): the same demo
/// every time.
struct Random(u64);

impl Random {
    fn new(seed: u64) -> Self {
        Self(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }

    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    /// From 0 up to (not including) 1.
    fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }

    /// From 0 up to (not including) `n`.
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

// --- The covers ----------------------------------------------------------

/// `svg` drawn at 600 pixels, as a JPEG.
fn cover_jpeg(svg: &str) -> Result<Vec<u8>, String> {
    const SIZE: u32 = 600;
    let tree = resvg::usvg::Tree::from_data(svg.as_bytes(), &resvg::usvg::Options::default()).map_err(|e| e.to_string())?;
    let mut pixmap = resvg::tiny_skia::Pixmap::new(SIZE, SIZE).ok_or("no room for a cover")?;
    resvg::render(&tree, resvg::tiny_skia::Transform::identity(), &mut pixmap.as_mut());
    // Opaque all over: premultiplied is plain.
    let rgb: Vec<u8> = pixmap.data().as_chunks::<4>().0.iter().flat_map(|&[r, g, b, _]| [r, g, b]).collect();
    let image = image::RgbImage::from_raw(SIZE, SIZE, rgb).ok_or("a cover of the wrong size")?;
    let mut jpeg = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 88).encode_image(&image).map_err(|e| e.to_string())?;
    Ok(jpeg)
}

/// A gradient from `top` to `bottom`, filling the cover.
fn backdrop(top: &str, bottom: &str) -> String {
    format!(
        r#"<defs><linearGradient id="sky" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="{top}"/><stop offset="1" stop-color="{bottom}"/></linearGradient></defs><rect width="600" height="600" fill="url(#sky)"/>"#
    )
}

/// A ringed planet glowing in an evening sky.
fn planet_cover() -> String {
    let mut random = Random::new(3);
    let stars: String = (0..90)
        .map(|_| {
            let (x, y) = (random.below(600), random.below(330));
            let r = [1, 1, 2][random.below(3)];
            format!(r##"<circle cx="{x}" cy="{y}" r="{r}" fill="#fff0dc"/>"##)
        })
        .collect();
    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="600" height="600">{}{stars}
<defs><radialGradient id="glow"><stop offset="0" stop-color="#ffc88c" stop-opacity="0.55"/><stop offset="1" stop-color="#ffc88c" stop-opacity="0"/></radialGradient></defs>
<circle cx="300" cy="300" r="200" fill="url(#glow)"/>
<path d="M90 300 A210 45 0 0 1 510 300" fill="none" stroke="#ffd778" stroke-width="10"/>
<circle cx="300" cy="300" r="100" fill="#f5e1c8"/>
<ellipse cx="280" cy="270" rx="50" ry="20" fill="#e1bea0"/>
<ellipse cx="320" cy="335" rx="60" ry="15" fill="#e1bea0"/>
<path d="M90 300 A210 45 0 0 0 510 300" fill="none" stroke="#ffd778" stroke-width="10"/>
<circle cx="300" cy="300" r="10" fill="#b41e28"/></svg>"##,
        backdrop("#281a46", "#f08c50")
    )
}

/// A record on a blue sky.
fn record_cover() -> String {
    let grooves: String =
        (60..205).step_by(9).map(|r| format!(r##"<circle cx="300" cy="300" r="{r}" fill="none" stroke="#2a2a32" stroke-width="2"/>"##)).collect();
    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="600" height="600">{}
<circle cx="300" cy="300" r="210" fill="#121216"/>{grooves}
<path d="M300 300 L102.7 228.2 A210 210 0 0 1 179.6 127.9 Z" fill="#50505f"/>
<circle cx="300" cy="300" r="65" fill="#f0783c"/>
<circle cx="300" cy="300" r="7" fill="#121216"/></svg>"##,
        backdrop("#184682", "#14a0be")
    )
}

/// A striped sun setting over a neon grid.
fn grid_cover() -> String {
    let sun: String = (0..13)
        .map(|i| {
            let r = 150 - i * 12;
            format!(r#"<circle cx="300" cy="230" r="{r}" fill="rgb(255,{},{})"/>"#, 90 + i * 12, 120 - i * 6)
        })
        .collect();
    let stripes: String = (0..4).map(|i| format!(r##"<rect x="140" y="{}" width="320" height="3" fill="#140628"/>"##, 240 + i * 6)).collect();
    let rays: String = (0..13)
        .map(|i| {
            let x = f64::from(i * 50);
            format!(r##"<line x1="{}" y1="330" x2="{}" y2="600" stroke="#ff3cc8" stroke-width="2"/>"##, 300.0 + (x - 300.0) * 0.15, x * 2.0 - 300.0)
        })
        .collect();
    let mut lines = String::new();
    let (mut y, mut step) = (330.0f64, 8.0f64);
    while y < 600.0 {
        lines += &format!(r##"<line x1="0" y1="{y:.0}" x2="600" y2="{y:.0}" stroke="#ff3cc8" stroke-width="2"/>"##);
        step *= 1.35;
        y += step;
    }
    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="600" height="600">{}{sun}{stripes}
<rect y="330" width="600" height="270" fill="#19052d"/>{rays}{lines}</svg>"##,
        backdrop("#140628", "#5a145a")
    )
}

// --- Two years of listening ----------------------------------------------

/// Plays over the two years up to `now`, as someone would listen: more in
/// the evenings and at weekends, an album a sitting, and tastes that
/// change. Copper Coast and The Late Bloomers fade out; Mira Vale is
/// found in June 2025 and Neon Static in March 2026 (new artists, for the
/// year in review).
fn history<Tz: TimeZone>(songs: &[Song], now: i64, tz: &Tz) -> Vec<Play> {
    const DAY: i64 = 24 * 3600;
    let gone = gone_songs();
    let start = now - 730 * DAY;
    let found = |year: i32, month: u32| tz.with_ymd_and_hms(year, month, 1, 0, 0, 0).single().map_or(i64::MAX, |t| t.timestamp());
    let (mira_vale, neon_static) = (found(2025, 6), found(2026, 3));
    let mut albums: Vec<(&str, Vec<&Song>)> = Vec::new();
    for song in songs.iter().chain(&gone) {
        match albums.iter_mut().find(|(title, _)| *title == song.album) {
            Some((_, list)) => list.push(song),
            None => albums.push((&song.album, vec![song])),
        }
    }
    // How much each album is liked at `t`.
    let liking = |album: &str, t: i64| -> f64 {
        let f = (t - start) as f64 / (now - start) as f64;
        match album {
            "Demo Session" => 5.0 - 2.0 * f,
            "Low Tide" => 4.0 * (1.0 - f).powi(2),
            "Sundays" => if f < 0.4 { 2.0 } else { 0.3 },
            "Quiet Hours" if t >= mira_vale => 3.0,
            "Night Drive" if t >= neon_static => 4.0,
            _ => 0.0,
        }
    };
    let mut random = Random::new(2026);
    let mut plays = Vec::new();
    let mut day = start - start.rem_euclid(DAY);
    while day < now {
        let Some(date) = tz.timestamp_opt(day + DAY / 2, 0).single() else { break };
        let weekend = date.weekday().number_from_monday() >= 6;
        // Now and then a day without music.
        if random.unit() < 0.08 {
            day += DAY;
            continue;
        }
        let sittings = if weekend { 2 + random.below(3) } else { 1 + random.below(3) };
        for _ in 0..sittings {
            // When: mostly evenings, then mornings and lunch, now and then late.
            let hour = [8, 8, 12, 13, 18, 19, 20, 20, 21, 21, 22, 23, 0][random.below(13)];
            let Some(from) = tz.with_ymd_and_hms(date.year(), date.month(), date.day(), hour, 0, 0).single() else { continue };
            let mut t = from.timestamp() + random.below(50 * 60) as i64;
            let weights: Vec<f64> = albums.iter().map(|(album, _)| liking(album, t)).collect();
            let total: f64 = weights.iter().sum();
            if total <= 0.0 {
                continue;
            }
            let mut pick = random.unit() * total;
            let album = weights.iter().position(|w| {
                pick -= w;
                pick < 0.0
            });
            let Some((_, list)) = album.map(|a| &albums[a]) else { continue };
            let first = random.below(list.len());
            for song in list.iter().cycle().skip(first).take(2 + random.below(5)) {
                if t >= now {
                    break;
                }
                // Mostly to the end; sometimes on to the next before it.
                let seconds = if random.unit() < 0.85 {
                    song.seconds
                } else {
                    (f64::from(song.seconds) * (0.5 + random.unit() * 0.45)) as u32
                };
                plays.push(Play {
                    played_at: t,
                    path: song.path.to_string_lossy().into_owned(),
                    title: song.title.clone(),
                    artist: song.artist.clone(),
                    album: song.album.clone(),
                    genre: song.genre.clone(),
                    seconds: seconds.into(),
                });
                t += i64::from(seconds) + 2;
            }
        }
        day += DAY;
    }
    // Late sittings run past midnight, into the next day's: in order.
    plays.sort_by_key(|p| p.played_at);
    plays
}

#[cfg(test)]
mod tests {
    use super::*;

    fn now() -> i64 {
        // 6 December 2026, noon UTC.
        chrono::Utc.with_ymd_and_hms(2026, 12, 6, 12, 0, 0).unwrap().timestamp()
    }

    #[test]
    fn two_years_of_listening_with_tastes_that_change() {
        let songs = songs(Path::new("/music"));
        let plays = history(&songs, now(), &chrono::Utc);
        assert!(plays.len() > 3000, "{} plays", plays.len());
        assert!(plays.windows(2).all(|w| w[0].played_at <= w[1].played_at));
        let first = plays.first().unwrap().played_at;
        assert!(now() - first > 720 * 24 * 3600, "from two years ago");
        assert!(plays.last().unwrap().played_at < now());
        let year = |y: i32| {
            let (from, to) = crate::stats::year_range(y, &chrono::Utc);
            plays.iter().filter(|p| p.played_at >= from && p.played_at < to).cloned().collect::<Vec<_>>()
        };
        let top = |plays: &[Play]| crate::stats::summarize(plays, &chrono::Utc).top_artists.first().map(|a| a.name.clone());
        // Each year has its own favourite, and Neon Static is new in 2026.
        let (last_year, this_year) = (year(2025), year(2026));
        assert_eq!(top(&last_year).as_deref(), Some("Openbar Ensemble"));
        assert!(last_year.iter().all(|p| p.artist != "Neon Static"));
        assert!(this_year.iter().any(|p| p.artist == "Neon Static"));
        assert!(last_year.iter().any(|p| p.artist == "Mira Vale"));
        // The same every time.
        assert_eq!(history(&songs, now(), &chrono::Utc), plays);
    }

    #[test]
    fn lyrics_follow_the_song() {
        let lyrics = lrc(20);
        assert_eq!(lyrics.lines().collect::<Vec<_>>(), ["[00:04.00]Morning light across the floor", "[00:08.50]Dust is dancing by the door", "[00:13.00]Put the needle, let it play"]);
    }

    #[test]
    fn every_cover_draws() {
        for cover in [planet_cover, record_cover, grid_cover] {
            let jpeg = cover_jpeg(&cover()).unwrap();
            let image = image::load_from_memory(&jpeg).unwrap();
            assert_eq!((image.width(), image.height()), (600, 600));
        }
    }

    #[test]
    fn a_song_is_a_tagged_wav_with_its_cover_and_lyrics() {
        let dir = std::env::temp_dir().join(format!("openbar5000-demo-song-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let song = Song {
            path: dir.join("01 Test.wav"),
            title: "Test".into(),
            artist: "Openbar Ensemble".into(),
            album: "Demo Session".into(),
            genre: "Indie".into(),
            seconds: 12,
        };
        make_song(&song, 1, 8, &cover_jpeg(&planet_cover()).unwrap()).unwrap();
        let tags = engine::load_metadata(&song.path);
        assert_eq!(tags.title, "Test");
        assert_eq!(tags.artist, "Openbar Ensemble");
        assert!(engine::load_cover_art(&song.path, 64).is_some());
        assert!(engine::read_lyrics(&song.path).unwrap().starts_with("[00:04.00]"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_whole_demo_is_made_once_and_filled_in() {
        let root = std::env::temp_dir().join(format!("openbar5000-demo-whole-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (profile, music) = (root.join("profile"), root.join("music"));
        // Something left in the profile from last time: gone.
        std::fs::create_dir_all(&profile).unwrap();
        std::fs::write(profile.join("openbar5000.db"), "old").unwrap();
        prepare_in(&profile, &music);
        assert!(!profile.join("openbar5000.db").exists());
        let made = songs(&music);
        assert!(made.iter().all(|song| song.path.is_file()), "every song made");
        assert_eq!(std::fs::read_to_string(music.join(".made")).unwrap(), MUSIC_VERSION);
        // Made already: not made again.
        let stamp = std::fs::metadata(&made[0].path).unwrap().modified().unwrap();
        prepare_in(&profile, &music);
        assert_eq!(std::fs::metadata(&made[0].path).unwrap().modified().unwrap(), stamp);

        let store = Store::open_in_memory().unwrap();
        fill_from(&store, &music);
        let lists: Vec<String> = store.playlists().into_iter().map(|p| p.name).collect();
        assert!(lists.contains(&"Quiet Hours".to_string()) && lists.contains(&"Night Drive".to_string()), "{lists:?}");
        assert_eq!(store.playlist_paths(crate::store::DEFAULT_PLAYLIST_ID, false).len(), made.len());
        let settings = crate::settings::Settings::load(&store);
        assert!(settings.welcome_seen);
        assert_eq!(settings.library_folders, std::slice::from_ref(&music));
        assert!(store.play_years().len() >= 2, "two years of listening: {:?}", store.play_years());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn its_folders_are_in_the_users_own_cache() {
        assert!(root().ends_with("openbar5000-demo"));
        assert!(root().is_absolute());
        assert_eq!(profile(), root().join("profile"));
        assert_eq!(music(), root().join("music"));
    }
}
