//! The app's SQLite database ([`Store`]): settings, playlists, themes,
//! vinyl styles and the listening history, with the migrations that grow
//! its schema from one release to the next.

use crate::media_library::LibraryTrack;
use crate::theme::{ThemeColors, ThemeEntry};
use rusqlite::{params, Connection, OptionalExtension};
use std::path::{Path, PathBuf};

/// Ordered, numbered migrations applied against `PRAGMA user_version`. Each
/// entry is run exactly once, in order, the first time a database is opened
/// at a lower version -- the standard way to let the schema grow across
/// releases without losing existing users' data. Append new migrations
/// here; never edit an already-shipped one.
const MIGRATIONS: &[&str] = &[
    // v1: settings (flat key/value), themes (one row per custom theme), and
    // a single implicit "Default" playlist -- `playlist_id` is already a
    // real foreign key so supporting multiple named playlists later is a
    // UI-layer change, not a schema change.
    r#"
    CREATE TABLE settings (
        key   TEXT PRIMARY KEY,
        value TEXT NOT NULL
    );

    CREATE TABLE themes (
        id                 TEXT PRIMARY KEY,
        label              TEXT NOT NULL,
        bg_base            TEXT NOT NULL,
        bg_raised          TEXT NOT NULL,
        bg_sunken          TEXT NOT NULL,
        text_primary       TEXT NOT NULL,
        text_muted         TEXT NOT NULL,
        accent             TEXT NOT NULL,
        accent_text        TEXT NOT NULL,
        waveform_unplayed  TEXT NOT NULL,
        spectrum_bar       TEXT NOT NULL
    );

    CREATE TABLE playlists (
        id   INTEGER PRIMARY KEY AUTOINCREMENT,
        name TEXT NOT NULL
    );

    CREATE TABLE playlist_tracks (
        playlist_id INTEGER NOT NULL REFERENCES playlists(id) ON DELETE CASCADE,
        position    INTEGER NOT NULL,
        path        TEXT NOT NULL,
        PRIMARY KEY (playlist_id, position)
    );

    INSERT INTO playlists (id, name) VALUES (1, 'Default');
    "#,
    // v2: cached artist lookups for the BIO panel (see `artist_info`). `data`
    // is the JSON `ArtistInfo`, or NULL when the lookup found nothing --
    // cached too, so a miss isn't retried on every track.
    r#"
    CREATE TABLE artist_info (
        key        TEXT PRIMARY KEY,
        data       TEXT,
        photo      BLOB,
        fetched_at INTEGER NOT NULL
    );
    "#,
    // v3: the media library index (see `media_library`): one row per audio
    // file under the music folders, with the tags the LIB panel groups by.
    // `modified`/`size` tell a rescan which files need reading again.
    r#"
    CREATE TABLE library_tracks (
        path         TEXT PRIMARY KEY,
        modified     INTEGER NOT NULL,
        size         INTEGER NOT NULL,
        title        TEXT NOT NULL,
        artist       TEXT NOT NULL,
        album_artist TEXT NOT NULL,
        album        TEXT NOT NULL,
        track        INTEGER,
        disc         INTEGER,
        date         TEXT NOT NULL,
        genre        TEXT NOT NULL,
        duration_ms  INTEGER NOT NULL
    );
    "#,
    // v4: playback statistics for the Properties window (issue #34).
    // Times are Unix seconds.
    r#"
    CREATE TABLE play_stats (
        path         TEXT PRIMARY KEY,
        count        INTEGER NOT NULL,
        first_played INTEGER NOT NULL,
        last_played  INTEGER NOT NULL
    );
    "#,
    // v5: how records look on the VNL panel (issue #40, see
    // `vinyl_style`): one row per album, or per song that has its own.
    // `color` is "#rrggbb", `design` a `vinyl_style::Design` id.
    r#"
    CREATE TABLE vinyl_styles (
        key    TEXT PRIMARY KEY,
        color  TEXT NOT NULL,
        design TEXT NOT NULL
    );
    "#,
    // v6: the record's label (issue #40): its colour ("#rrggbb", or NULL
    // for the theme's accent) and whether the cover art is printed on it.
    r#"
    ALTER TABLE vinyl_styles ADD COLUMN label TEXT;
    ALTER TABLE vinyl_styles ADD COLUMN label_art INTEGER NOT NULL DEFAULT 1;
    "#,
    // v7: how see-through the record is (issue #40): `clarity`, 0 to 1, of
    // the translucent and texture designs (NULL: the default), and
    // `label_clarity` of the label (NULL: opaque); and the texture design's
    // image, a file in `vinyl_style::texture_dir`. The "clear" label becomes
    // the accent, fully clear -- as it looked.
    r#"
    ALTER TABLE vinyl_styles ADD COLUMN clarity REAL;
    ALTER TABLE vinyl_styles ADD COLUMN texture TEXT;
    ALTER TABLE vinyl_styles ADD COLUMN label_clarity REAL;
    UPDATE vinyl_styles SET label = NULL, label_clarity = 1.0 WHERE label = 'clear';
    "#,
    // v8: every counted play, for the statistics and the year in review
    // (see `stats`): when (Unix seconds), what -- its tags as they were then,
    // so a later edit or a deleted file doesn't change the past -- and how
    // long it was listened to.
    r#"
    CREATE TABLE play_log (
        id        INTEGER PRIMARY KEY,
        played_at INTEGER NOT NULL,
        path      TEXT NOT NULL,
        title     TEXT NOT NULL,
        artist    TEXT NOT NULL,
        album     TEXT NOT NULL,
        genre     TEXT NOT NULL,
        seconds   INTEGER NOT NULL DEFAULT 0
    );
    CREATE INDEX play_log_played_at ON play_log (played_at);
    "#,
    // v9: songs' measured loudness, for evening it out (see
    // `engine::LoudnessMode`): integrated LUFS and peak, with the file's
    // size and change time (nanoseconds since 1970) when it was measured.
    r#"
    CREATE TABLE loudness (
        path     TEXT PRIMARY KEY,
        lufs     REAL NOT NULL,
        peak     REAL NOT NULL,
        size     INTEGER NOT NULL,
        modified INTEGER NOT NULL
    );
    "#,
    // v10: plays waiting to be sent to Last.fm (see `lastfm`): kept until
    // Last.fm has them, so none are lost offline or when the app quits.
    // `played_at` is when the song started (Unix seconds), as Last.fm
    // wants it.
    r#"
    CREATE TABLE lastfm_queue (
        id           INTEGER PRIMARY KEY AUTOINCREMENT,
        artist       TEXT NOT NULL,
        title        TEXT NOT NULL,
        album        TEXT NOT NULL,
        album_artist TEXT NOT NULL,
        track_number INTEGER,
        seconds      INTEGER,
        played_at    INTEGER NOT NULL
    );
    "#,
    // v11: auto-playlists (see `auto_playlist`): a playlist with a search
    // is made anew from the media library each time it's shown. NULL for
    // the others.
    r#"
    ALTER TABLE playlists ADD COLUMN query TEXT;
    "#,
];

/// The playlist every database starts with (migration v1).
pub const DEFAULT_PLAYLIST_ID: i64 = 1;

pub struct Store {
    conn: Connection,
}

impl Store {
    pub fn open() -> rusqlite::Result<Self> {
        Self::open_at(&db_path())
    }

    /// The database at `path`, made if there's none. One that's damaged --
    /// not a database at all, or one whose contents are broken -- is moved
    /// aside, next to it as [`DAMAGED_SUFFIX`] (see [`aside_name`]), and a
    /// new one started: otherwise nothing would ever be saved again, start
    /// after start. Kept rather than deleted, for whoever wants to try to
    /// get it back -- every one, should it happen again.
    fn open_at(path: &Path) -> rusqlite::Result<Self> {
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        match Connection::open(path).and_then(Self::from_connection) {
            Err(e) if is_damaged(&e) => {
                let aside = aside_name(path);
                tracing::error!("the database is damaged ({e}): starting a new one, the old one kept as {}", PathBuf::from(&aside).display());
                if let Err(rename) = move_aside(path, &aside) {
                    tracing::error!("couldn't move the damaged database aside: {rename}");
                    return Err(e);
                }
                Self::from_connection(Connection::open(path)?)
            }
            opened => opened,
        }
    }

    /// A database that lives only as long as the app: for tests, and to run
    /// at all when the real one can't be opened.
    pub(crate) fn open_in_memory() -> rusqlite::Result<Self> {
        Self::from_connection(Connection::open_in_memory()?)
    }

    fn from_connection(conn: Connection) -> rusqlite::Result<Self> {
        // Another instance (or a backup program) holding it a moment: wait
        // for it rather than fail the write.
        conn.busy_timeout(std::time::Duration::from_secs(3))?;
        conn.pragma_update(None, "foreign_keys", true)?;
        // Reads the schema, which a damaged file fails at here rather than
        // at every query later (see `open_at`). Its version, in the header,
        // reads fine even then.
        conn.query_row("SELECT count(*) FROM sqlite_master", [], |row| row.get::<_, i64>(0))?;
        run_migrations(&conn)?;
        Ok(Self { conn })
    }

    // --- artist info cache ------------------------------------------------

    /// A cached lookup: `Some((data, photo))` if `key` was looked up before
    /// (`data` is `None` when nothing was found), `None` if never.
    pub fn artist_info(&self, key: &str) -> Option<(Option<String>, Option<Vec<u8>>)> {
        self.conn
            .query_row(
                "SELECT data, photo FROM artist_info WHERE key = ?1",
                params![key],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()
            .unwrap_or(None)
    }

    pub fn save_artist_info(&self, key: &str, data: Option<&str>, photo: Option<&[u8]>) {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs() as i64);
        if let Err(e) = self.conn.execute(
            "INSERT OR REPLACE INTO artist_info (key, data, photo, fetched_at) VALUES (?1, ?2, ?3, ?4)",
            params![key, data, photo, now],
        ) {
            tracing::warn!("failed to cache artist info: {e}");
        }
    }

    // --- media library ---------------------------------------------------

    pub fn library_tracks(&self) -> Vec<LibraryTrack> {
        let result = (|| -> rusqlite::Result<Vec<LibraryTrack>> {
            let mut stmt = self.conn.prepare(
                "SELECT path, modified, size, title, artist, album_artist, album, track, disc,
                        date, genre, duration_ms
                 FROM library_tracks",
            )?;
            let rows = stmt.query_map([], |row| {
                Ok(LibraryTrack {
                    path: PathBuf::from(row.get::<_, String>(0)?),
                    modified: row.get(1)?,
                    size: row.get::<_, i64>(2)? as u64,
                    tags: engine::LibraryTags {
                        title: row.get(3)?,
                        artist: row.get(4)?,
                        album_artist: row.get(5)?,
                        album: row.get(6)?,
                        track_number: row.get(7)?,
                        disc_number: row.get(8)?,
                        date: row.get(9)?,
                        genre: row.get(10)?,
                        duration: std::time::Duration::from_millis(row.get::<_, i64>(11)?.max(0) as u64),
                    },
                })
            })?;
            rows.collect()
        })();
        result.unwrap_or_else(|e| {
            tracing::warn!("failed to load the media library: {e}");
            Vec::new()
        })
    }

    /// Adds or updates `upserts` and drops `removed`, in one transaction.
    /// Files renamed (old path, new path): everything kept about them
    /// follows -- their places in playlists, the library, play statistics
    /// and history, measured loudness, a record's look of their own. All
    /// or nothing.
    pub fn rename_paths(&self, moves: &[(PathBuf, PathBuf)]) {
        let result = (|| -> rusqlite::Result<()> {
            let tx = self.conn.unchecked_transaction()?;
            for (old_path, new_path) in moves {
                let (old, new) = (old_path.to_string_lossy(), new_path.to_string_lossy());
                tx.execute("UPDATE playlist_tracks SET path = ?2 WHERE path = ?1", params![old, new])?;
                tx.execute("UPDATE play_log SET path = ?2 WHERE path = ?1", params![old, new])?;
                // Keyed by path: whatever a file of the new name left
                // behind gives way.
                for table in ["library_tracks", "play_stats", "loudness"] {
                    tx.execute(&format!("UPDATE OR REPLACE {table} SET path = ?2 WHERE path = ?1"), params![old, new])?;
                }
                tx.execute(
                    "UPDATE OR REPLACE vinyl_styles SET key = ?2 WHERE key = ?1",
                    params![crate::vinyl_style::track_key(old_path), crate::vinyl_style::track_key(new_path)],
                )?;
            }
            tx.commit()
        })();
        if let Err(e) = result {
            tracing::warn!("couldn't follow renamed files: {e}");
        }
    }

    pub fn update_library(&self, upserts: &[LibraryTrack], removed: &[PathBuf]) {
        let result = (|| -> rusqlite::Result<()> {
            let tx = self.conn.unchecked_transaction()?;
            {
                let mut insert = tx.prepare(
                    "INSERT OR REPLACE INTO library_tracks (path, modified, size, title, artist,
                        album_artist, album, track, disc, date, genre, duration_ms)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
                )?;
                for track in upserts {
                    let tags = &track.tags;
                    insert.execute(params![
                        track.path.to_string_lossy(),
                        track.modified,
                        track.size as i64,
                        tags.title,
                        tags.artist,
                        tags.album_artist,
                        tags.album,
                        tags.track_number,
                        tags.disc_number,
                        tags.date,
                        tags.genre,
                        tags.duration.as_millis() as i64,
                    ])?;
                }
                let mut delete = tx.prepare("DELETE FROM library_tracks WHERE path = ?1")?;
                for path in removed {
                    delete.execute(params![path.to_string_lossy()])?;
                }
            }
            tx.commit()
        })();
        if let Err(e) = result {
            tracing::warn!("failed to update the media library: {e}");
        }
    }

    // --- settings: flat key/value --------------------------------------

    pub fn get_setting(&self, key: &str) -> Option<String> {
        self.conn
            .query_row(
                "SELECT value FROM settings WHERE key = ?1",
                params![key],
                |row| row.get(0),
            )
            .optional()
            .unwrap_or(None)
    }

    /// Whether anything was ever saved: a database from an earlier start.
    pub fn has_settings(&self) -> bool {
        self.conn
            .query_row("SELECT EXISTS (SELECT 1 FROM settings)", [], |row| row.get(0))
            .unwrap_or(false)
    }

    /// Upserts every pair in one transaction.
    pub fn set_settings(&self, pairs: &[(&str, String)]) {
        let result = (|| -> rusqlite::Result<()> {
            let tx = self.conn.unchecked_transaction()?;
            for (key, value) in pairs {
                tx.execute(
                    "INSERT INTO settings (key, value) VALUES (?1, ?2)
                     ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                    params![key, value],
                )?;
            }
            tx.commit()
        })();
        if let Err(e) = result {
            tracing::warn!("failed to save settings: {e}");
        }
    }

    // --- themes: one row per custom theme -------------------------------

    pub fn load_custom_themes(&self) -> Vec<ThemeEntry> {
        let result = (|| -> rusqlite::Result<Vec<ThemeEntry>> {
            let mut stmt = self.conn.prepare(
                "SELECT id, label, bg_base, bg_raised, bg_sunken, text_primary, text_muted, \
                        accent, accent_text, waveform_unplayed, spectrum_bar \
                 FROM themes ORDER BY rowid",
            )?;
            let rows = stmt.query_map([], |row| {
                let hex = |i: usize| -> rusqlite::Result<String> { row.get(i) };
                Ok(ThemeEntry {
                    id: row.get(0)?,
                    label: row.get(1)?,
                    colors: ThemeColors {
                        bg_base: parse_or_black(&hex(2)?),
                        bg_raised: parse_or_black(&hex(3)?),
                        bg_sunken: parse_or_black(&hex(4)?),
                        text_primary: parse_or_black(&hex(5)?),
                        text_muted: parse_or_black(&hex(6)?),
                        accent: parse_or_black(&hex(7)?),
                        accent_text: parse_or_black(&hex(8)?),
                        waveform_unplayed: parse_or_black(&hex(9)?),
                        spectrum_bar: parse_or_black(&hex(10)?),
                    },
                    is_custom: true,
                })
            })?;
            rows.collect()
        })();
        result.unwrap_or_else(|e| {
            tracing::warn!("failed to load custom themes: {e}");
            Vec::new()
        })
    }

    /// Replaces every custom theme row with `entries` (builtins are never
    /// passed in -- see [`crate::theme::ThemeRegistry`]).
    pub fn save_custom_themes(&self, entries: &[ThemeEntry]) {
        use crate::theme::color_to_hex;
        let result = (|| -> rusqlite::Result<()> {
            let tx = self.conn.unchecked_transaction()?;
            tx.execute("DELETE FROM themes", [])?;
            for entry in entries {
                let c = &entry.colors;
                tx.execute(
                    "INSERT INTO themes (id, label, bg_base, bg_raised, bg_sunken, text_primary, \
                                          text_muted, accent, accent_text, waveform_unplayed, spectrum_bar) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
                    params![
                        entry.id,
                        entry.label,
                        color_to_hex(c.bg_base),
                        color_to_hex(c.bg_raised),
                        color_to_hex(c.bg_sunken),
                        color_to_hex(c.text_primary),
                        color_to_hex(c.text_muted),
                        color_to_hex(c.accent),
                        color_to_hex(c.accent_text),
                        color_to_hex(c.waveform_unplayed),
                        color_to_hex(c.spectrum_bar),
                    ],
                )?;
            }
            tx.commit()
        })();
        if let Err(e) = result {
            tracing::warn!("failed to save custom themes: {e}");
        }
    }

    // --- playback statistics (issue #34) --------------------------------

    /// Counts a play of `path` at `when` (Unix seconds).
    pub fn record_play(&self, path: &Path, when: i64) {
        if let Err(e) = self.conn.execute(
            "INSERT INTO play_stats (path, count, first_played, last_played) VALUES (?1, 1, ?2, ?2)
             ON CONFLICT(path) DO UPDATE SET count = count + 1, last_played = excluded.last_played",
            params![path.to_string_lossy(), when],
        ) {
            tracing::warn!("failed to record a play: {e}");
        }
    }

    /// Logs a play (see `stats`); its id, to add the time listened to it.
    pub fn log_play(&self, play: &crate::stats::Play) -> Option<i64> {
        let logged = self.conn.execute(
            "INSERT INTO play_log (played_at, path, title, artist, album, genre, seconds)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![play.played_at, play.path, play.title, play.artist, play.album, play.genre, play.seconds],
        );
        match logged {
            Ok(_) => Some(self.conn.last_insert_rowid()),
            Err(e) => {
                tracing::warn!("failed to log a play: {e}");
                None
            }
        }
    }

    /// Logs many plays at once, each counted too, as [`Self::record_play`]
    /// and [`Self::log_play`] would: a listening history brought in whole
    /// (the demo's, see `demo`). One transaction: all or none.
    pub fn import_plays(&self, plays: &[crate::stats::Play]) -> rusqlite::Result<()> {
        let transaction = self.conn.unchecked_transaction()?;
        {
            let mut log = transaction.prepare(
                "INSERT INTO play_log (played_at, path, title, artist, album, genre, seconds)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            )?;
            let mut count = transaction.prepare(
                "INSERT INTO play_stats (path, count, first_played, last_played) VALUES (?1, 1, ?2, ?2)
                 ON CONFLICT(path) DO UPDATE SET count = count + 1,
                     first_played = min(first_played, excluded.first_played),
                     last_played = max(last_played, excluded.last_played)",
            )?;
            for play in plays {
                log.execute(params![play.played_at, play.path, play.title, play.artist, play.album, play.genre, play.seconds])?;
                count.execute(params![play.path, play.played_at])?;
            }
        }
        transaction.commit()
    }

    /// How long play `id` has been listened to so far.
    pub fn set_play_seconds(&self, id: i64, seconds: i64) {
        if let Err(e) = self.conn.execute("UPDATE play_log SET seconds = ?2 WHERE id = ?1", params![id, seconds]) {
            tracing::warn!("failed to update a play: {e}");
        }
    }

    /// The plays logged from `from` up to (not including) `to`, Unix
    /// seconds, oldest first.
    pub fn plays_between(&self, from: i64, to: i64) -> Vec<crate::stats::Play> {
        let read = || -> rusqlite::Result<Vec<crate::stats::Play>> {
            let mut statement = self.conn.prepare(
                "SELECT played_at, path, title, artist, album, genre, seconds FROM play_log
                 WHERE played_at >= ?1 AND played_at < ?2 ORDER BY played_at",
            )?;
            let rows = statement.query_map(params![from, to], |row| {
                Ok(crate::stats::Play {
                    played_at: row.get(0)?,
                    path: row.get(1)?,
                    title: row.get(2)?,
                    artist: row.get(3)?,
                    album: row.get(4)?,
                    genre: row.get(5)?,
                    seconds: row.get(6)?,
                })
            })?;
            rows.collect()
        };
        read().unwrap_or_else(|e| {
            tracing::warn!("failed to read the play log: {e}");
            Vec::new()
        })
    }

    /// Every artist (as tagged, each spelling once) played before `to`:
    /// only the names are read, however long the history.
    pub fn artists_before(&self, to: i64) -> Vec<String> {
        let read = || -> rusqlite::Result<Vec<String>> {
            let mut statement = self.conn.prepare("SELECT DISTINCT artist FROM play_log WHERE played_at < ?1")?;
            let rows = statement.query_map(params![to], |row| row.get(0))?;
            rows.collect()
        };
        read().unwrap_or_else(|e| {
            tracing::warn!("failed to read the play log: {e}");
            Vec::new()
        })
    }

    /// The years (local time) with plays logged in them, oldest first.
    pub fn play_years(&self) -> Vec<i32> {
        let read = || -> rusqlite::Result<Vec<i32>> {
            let mut statement = self.conn.prepare(
                "SELECT DISTINCT CAST(strftime('%Y', played_at, 'unixepoch', 'localtime') AS INTEGER) AS year
                 FROM play_log ORDER BY year",
            )?;
            let rows = statement.query_map([], |row| row.get::<_, i32>(0))?;
            rows.collect()
        };
        read().unwrap_or_else(|e| {
            tracing::warn!("failed to read the play log's years: {e}");
            Vec::new()
        })
    }

    /// When listening was first recorded at all (Unix seconds): the play
    /// log's first, or the per-song counts' first from before it.
    pub fn listening_since(&self) -> Option<i64> {
        self.conn
            .query_row(
                "SELECT MIN(t) FROM (SELECT MIN(played_at) AS t FROM play_log
                                     UNION ALL SELECT MIN(first_played) FROM play_stats)",
                [],
                |row| row.get::<_, Option<i64>>(0),
            )
            .ok()
            .flatten()
    }

    pub fn play_stats(&self, path: &Path) -> Option<PlayStats> {
        self.conn
            .query_row(
                "SELECT count, first_played, last_played FROM play_stats WHERE path = ?1",
                params![path.to_string_lossy()],
                |row| Ok(PlayStats { count: row.get::<_, i64>(0)? as u64, first_played: row.get(1)?, last_played: row.get(2)? }),
            )
            .optional()
            .unwrap_or(None)
    }

    // --- measured loudness (see `engine::LoudnessMode`) -------------------

    /// Every song's measured loudness, for the engine (see
    /// `engine::EngineCommand::KnownLoudness`).
    pub fn known_loudness(&self) -> Vec<engine::KnownLoudness> {
        let Ok(mut statement) = self.conn.prepare("SELECT path, lufs, peak, size, modified FROM loudness") else {
            return Vec::new();
        };
        let rows = statement.query_map([], |row| {
            Ok(engine::KnownLoudness {
                path: PathBuf::from(row.get::<_, String>(0)?),
                loudness: engine::MeasuredLoudness { lufs: row.get::<_, f64>(1)? as f32, peak: row.get::<_, f64>(2)? as f32 },
                stamp: engine::FileStamp { size: row.get::<_, i64>(3)? as u64, modified: row.get(4)? },
            })
        });
        // A row that doesn't read (damaged): left out, measured again.
        rows.map(|rows| rows.filter_map(Result::ok).collect()).unwrap_or_default()
    }

    /// Keeps a song's measured loudness, in place of any from before.
    pub fn save_loudness(&self, known: &engine::KnownLoudness) {
        if let Err(e) = self.conn.execute(
            "INSERT OR REPLACE INTO loudness (path, lufs, peak, size, modified) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                known.path.to_string_lossy(),
                f64::from(known.loudness.lufs),
                f64::from(known.loudness.peak),
                known.stamp.size as i64,
                known.stamp.modified
            ],
        ) {
            tracing::warn!("couldn't keep a song's loudness: {e}");
        }
    }

    // --- plays waiting for Last.fm (see `lastfm`) ------------------------

    /// Keeps a play to send to Last.fm.
    pub fn queue_scrobble(&self, scrobble: &crate::lastfm::Scrobble) {
        if let Err(e) = self.conn.execute(
            "INSERT INTO lastfm_queue (artist, title, album, album_artist, track_number, seconds, played_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                scrobble.artist,
                scrobble.title,
                scrobble.album,
                scrobble.album_artist,
                scrobble.track_number,
                scrobble.seconds,
                scrobble.played_at
            ],
        ) {
            tracing::warn!("couldn't keep a play for Last.fm: {e}");
        }
    }

    /// The oldest `limit` plays waiting for Last.fm, with their ids.
    pub fn queued_scrobbles(&self, limit: usize) -> Vec<(i64, crate::lastfm::Scrobble)> {
        let Ok(mut statement) = self.conn.prepare(
            "SELECT id, artist, title, album, album_artist, track_number, seconds, played_at \
             FROM lastfm_queue ORDER BY played_at, id LIMIT ?1",
        ) else {
            return Vec::new();
        };
        let rows = statement.query_map(params![limit as i64], |row| {
            Ok((
                row.get(0)?,
                crate::lastfm::Scrobble {
                    artist: row.get(1)?,
                    title: row.get(2)?,
                    album: row.get(3)?,
                    album_artist: row.get(4)?,
                    track_number: row.get(5)?,
                    seconds: row.get(6)?,
                    played_at: row.get(7)?,
                },
            ))
        });
        rows.map(|rows| rows.flatten().collect()).unwrap_or_default()
    }

    /// Forgets plays Last.fm has (or turned down).
    pub fn remove_scrobbles(&self, ids: &[i64]) {
        for id in ids {
            if let Err(e) = self.conn.execute("DELETE FROM lastfm_queue WHERE id = ?1", params![id]) {
                tracing::warn!("couldn't forget a play sent to Last.fm: {e}");
            }
        }
    }

    /// How many plays are waiting for Last.fm.
    pub fn queued_scrobble_count(&self) -> usize {
        self.conn
            .query_row("SELECT COUNT(*) FROM lastfm_queue", [], |row| row.get::<_, i64>(0))
            .map_or(0, |n| n as usize)
    }

    /// Forgets every play waiting (disconnected from Last.fm).
    pub fn clear_scrobbles(&self) {
        if let Err(e) = self.conn.execute("DELETE FROM lastfm_queue", []) {
            tracing::warn!("couldn't forget the plays waiting for Last.fm: {e}");
        }
    }

    // --- record looks for the VNL panel (issue #40) ---------------------

    /// The look stored under `key` (see `vinyl_style`).
    pub fn vinyl_style(&self, key: &str) -> Option<StoredVinylStyle> {
        self.conn
            .query_row(
                "SELECT color, design, label, label_art, clarity, label_clarity, texture FROM vinyl_styles WHERE key = ?1",
                params![key],
                |row| {
                    Ok(StoredVinylStyle {
                        color: row.get(0)?,
                        design: row.get(1)?,
                        label: row.get(2)?,
                        label_art: row.get(3)?,
                        clarity: row.get(4)?,
                        label_clarity: row.get(5)?,
                        texture: row.get(6)?,
                    })
                },
            )
            .optional()
            .unwrap_or(None)
    }

    pub fn set_vinyl_style(&self, key: &str, style: &StoredVinylStyle) {
        if let Err(e) = self.conn.execute(
            "INSERT INTO vinyl_styles (key, color, design, label, label_art, clarity, label_clarity, texture)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
             ON CONFLICT(key) DO UPDATE SET color = excluded.color, design = excluded.design,
                 label = excluded.label, label_art = excluded.label_art,
                 clarity = excluded.clarity, label_clarity = excluded.label_clarity,
                 texture = excluded.texture",
            params![
                key,
                style.color,
                style.design,
                style.label,
                style.label_art,
                style.clarity,
                style.label_clarity,
                style.texture
            ],
        ) {
            tracing::warn!("failed to save a vinyl style: {e}");
        }
    }

    pub fn remove_vinyl_style(&self, key: &str) {
        if let Err(e) = self.conn.execute("DELETE FROM vinyl_styles WHERE key = ?1", params![key]) {
            tracing::warn!("failed to remove a vinyl style: {e}");
        }
    }

    // --- playlists: named, ordered lists of paths (issue #33) ----------

    /// Every playlist, oldest first, with how many tracks it holds.
    pub fn playlists(&self) -> Vec<PlaylistInfo> {
        let result = (|| -> rusqlite::Result<Vec<PlaylistInfo>> {
            let mut stmt = self.conn.prepare(
                "SELECT p.id, p.name, COUNT(t.path), p.query FROM playlists p
                 LEFT JOIN playlist_tracks t ON t.playlist_id = p.id
                 GROUP BY p.id ORDER BY p.id",
            )?;
            let rows = stmt.query_map([], |row| {
                Ok(PlaylistInfo {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    count: row.get::<_, i64>(2)? as usize,
                    query: row.get(3)?,
                })
            })?;
            rows.collect()
        })();
        let mut playlists = result.unwrap_or_else(|e| {
            tracing::warn!("failed to list playlists: {e}");
            Vec::new()
        });
        // There's always at least one.
        if playlists.is_empty() {
            let id = self.create_playlist("Default", &[]);
            playlists.push(PlaylistInfo { id, name: "Default".into(), count: 0, query: None });
        }
        playlists
    }

    /// A new playlist holding `paths`; returns its id.
    pub fn create_playlist(&self, name: &str, paths: &[PathBuf]) -> i64 {
        if let Err(e) = self.conn.execute("INSERT INTO playlists (name) VALUES (?1)", params![name]) {
            tracing::warn!("failed to create playlist: {e}");
            return DEFAULT_PLAYLIST_ID;
        }
        let id = self.conn.last_insert_rowid();
        self.save_playlist(id, paths);
        id
    }

    /// Makes playlist `id` an auto-playlist searching for `query` (see
    /// `auto_playlist`), or an ordinary one with `None`.
    pub fn set_playlist_query(&self, id: i64, query: Option<&str>) {
        if let Err(e) = self.conn.execute("UPDATE playlists SET query = ?1 WHERE id = ?2", params![query, id]) {
            tracing::warn!("failed to save a playlist's search: {e}");
        }
    }

    /// Every song's play statistics, by path.
    pub fn all_play_stats(&self) -> std::collections::HashMap<PathBuf, PlayStats> {
        let result = (|| -> rusqlite::Result<std::collections::HashMap<PathBuf, PlayStats>> {
            let mut stmt = self.conn.prepare("SELECT path, count, first_played, last_played FROM play_stats")?;
            let rows = stmt.query_map([], |row| {
                Ok((
                    PathBuf::from(row.get::<_, String>(0)?),
                    PlayStats { count: row.get::<_, i64>(1)? as u64, first_played: row.get(2)?, last_played: row.get(3)? },
                ))
            })?;
            rows.collect()
        })();
        result.unwrap_or_else(|e| {
            tracing::warn!("failed to read play statistics: {e}");
            Default::default()
        })
    }

    pub fn rename_playlist(&self, id: i64, name: &str) {
        if let Err(e) = self.conn.execute("UPDATE playlists SET name = ?1 WHERE id = ?2", params![name, id]) {
            tracing::warn!("failed to rename playlist: {e}");
        }
    }

    /// Deletes the playlist and its tracks (`ON DELETE CASCADE`).
    pub fn delete_playlist(&self, id: i64) {
        if let Err(e) = self.conn.execute("DELETE FROM playlists WHERE id = ?1", params![id]) {
            tracing::warn!("failed to delete playlist: {e}");
        }
    }

    /// The playlist's paths, in order -- missing files included only when
    /// `keep_missing` (dropping them is right for playback, not for
    /// copying a playlist).
    pub fn playlist_paths(&self, id: i64, keep_missing: bool) -> Vec<PathBuf> {
        let result = (|| -> rusqlite::Result<Vec<PathBuf>> {
            let mut stmt = self.conn.prepare(
                "SELECT path FROM playlist_tracks WHERE playlist_id = ?1 ORDER BY position",
            )?;
            let rows = stmt.query_map(params![id], |row| row.get::<_, String>(0))?;
            rows.map(|r| r.map(PathBuf::from)).collect()
        })();
        let paths = result.unwrap_or_else(|e| {
            tracing::warn!("failed to load playlist: {e}");
            Vec::new()
        });
        // Drop entries for files that have since moved or been deleted
        // rather than handing the engine paths it can't open.
        if keep_missing {
            paths
        } else {
            // (A CUE sheet's song: the sheet, the song in it, and its
            // audio file.)
            paths.into_iter().filter(|p| engine::track_exists(p)).collect()
        }
    }

    pub fn save_playlist(&self, id: i64, paths: &[PathBuf]) {
        let result = (|| -> rusqlite::Result<()> {
            let tx = self.conn.unchecked_transaction()?;
            tx.execute("DELETE FROM playlist_tracks WHERE playlist_id = ?1", params![id])?;
            {
                let mut insert = tx.prepare(
                    "INSERT INTO playlist_tracks (playlist_id, position, path) VALUES (?1, ?2, ?3)",
                )?;
                for (position, path) in paths.iter().enumerate() {
                    insert.execute(params![id, position as i64, path.to_string_lossy()])?;
                }
            }
            tx.commit()
        })();
        if let Err(e) = result {
            tracing::warn!("failed to save playlist: {e}");
        }
    }
}

/// How often and when a file was played (times are Unix seconds).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlayStats {
    pub count: u64,
    pub first_played: i64,
    pub last_played: i64,
}

/// A row of `vinyl_styles`, as stored (see `vinyl_style::VinylStyle`).
#[derive(Debug, Clone, PartialEq)]
pub struct StoredVinylStyle {
    pub color: String,
    pub design: String,
    /// `None`: the theme's accent.
    pub label: Option<String>,
    pub label_art: bool,
    /// How see-through a translucent record is, 0 to 1; `None`: the
    /// default.
    pub clarity: Option<f64>,
    /// How see-through the label is, 0 to 1; `None`: not at all.
    pub label_clarity: Option<f64>,
    /// The texture design's image file, in `vinyl_style::texture_dir`.
    pub texture: Option<String>,
}

/// A playlist as the Playlist Manager lists it.
#[derive(Debug, Clone, PartialEq)]
pub struct PlaylistInfo {
    pub id: i64,
    pub name: String,
    pub count: usize,
    /// An auto-playlist's search (see `auto_playlist`).
    pub query: Option<String>,
}

fn parse_or_black(hex: &str) -> slint::Color {
    crate::theme::parse_hex_color(hex).unwrap_or(slint::Color::from_rgb_u8(0, 0, 0))
}

fn run_migrations(conn: &Connection) -> rusqlite::Result<()> {
    migrate(conn, MIGRATIONS)
}

/// Runs the `migrations` a database hasn't had yet. Each one, with the
/// version it brings the database to, is a transaction: one cut short (the
/// app killed, the disk full) leaves the database as it was before it, to
/// be tried again at the next start -- not half done, and then failing at
/// every start on the tables it had made already. A database from a newer
/// release (past the last version here) is left as it is.
fn migrate(conn: &Connection, migrations: &[&str]) -> rusqlite::Result<()> {
    let current_version: i32 = conn.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    for (i, migration) in migrations.iter().enumerate() {
        let version = i as i32 + 1;
        if version <= current_version {
            continue;
        }
        let tx = conn.unchecked_transaction()?;
        tx.execute_batch(migration)?;
        tx.pragma_update(None, "user_version", version)?;
        tx.commit()?;
    }
    Ok(())
}

/// What a damaged database is renamed with (see [`Store::open`]).
pub const DAMAGED_SUFFIX: &str = ".damaged";

/// The journal files SQLite keeps beside a database.
const JOURNALS: [&str; 3] = ["-journal", "-wal", "-shm"];

/// Where a damaged database at `path` goes: `<db>.damaged`, or with a
/// number after it (`.damaged.2`, ...) when one was put aside before. Free
/// of journals too: a damaged copy found with another's journal would have
/// that played back into it when opened.
fn aside_name(path: &Path) -> std::ffi::OsString {
    let taken = |name: &std::ffi::OsStr| {
        std::iter::once("").chain(JOURNALS).any(|journal| {
            let mut file = name.to_owned();
            file.push(journal);
            Path::new(&file).exists()
        })
    };
    (1..)
        .map(|n: u32| {
            let mut name = path.as_os_str().to_owned();
            name.push(DAMAGED_SUFFIX);
            if n > 1 {
                name.push(format!(".{n}"));
            }
            name
        })
        .find(|name| !taken(name))
        .expect("a free name, among four billion")
}

/// Moves the database at `path` to `aside`, with its journal files: left
/// there, SQLite would take a journal for the new database's and play it
/// back into it. The journals go first, so that one that can't be moved
/// leaves the database where it was.
fn move_aside(path: &Path, aside: &std::ffi::OsStr) -> std::io::Result<()> {
    for journal in JOURNALS {
        let (mut from, mut to) = (path.as_os_str().to_owned(), aside.to_owned());
        from.push(journal);
        to.push(journal);
        if Path::new(&from).exists() {
            std::fs::rename(&from, &to)?;
        }
    }
    std::fs::rename(path, aside)
}

/// Whether `error` says the database file itself is broken -- not that it's
/// busy, locked or can't be reached, which may pass.
fn is_damaged(error: &rusqlite::Error) -> bool {
    matches!(
        error.sqlite_error_code(),
        Some(rusqlite::ErrorCode::NotADatabase | rusqlite::ErrorCode::DatabaseCorrupt)
    )
}

fn db_path() -> PathBuf {
    db_path_in(&crate::settings::config_dir())
}

fn db_path_in(dir: &Path) -> PathBuf {
    dir.join("openbar5000.db")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::parse_hex_color;

    #[test]
    fn settings_round_trip() {
        let store = Store::open_in_memory().unwrap();
        assert_eq!(store.get_setting("theme_id"), None);

        store.set_settings(&[
            ("theme_id", "dark".to_string()),
            ("show_waveform", "true".to_string()),
        ]);
        assert_eq!(store.get_setting("theme_id"), Some("dark".to_string()));
        assert_eq!(store.get_setting("show_waveform"), Some("true".to_string()));

        // Re-saving the same key updates it in place rather than erroring
        // or duplicating a row.
        store.set_settings(&[("theme_id", "light".to_string())]);
        assert_eq!(store.get_setting("theme_id"), Some("light".to_string()));
    }

    #[test]
    fn measured_loudness_round_trips_and_is_replaced() {
        let store = Store::open_in_memory().unwrap();
        assert!(store.known_loudness().is_empty());
        let known = |lufs: f32, size: u64| engine::KnownLoudness {
            path: PathBuf::from("/music/song.flac"),
            loudness: engine::MeasuredLoudness { lufs, peak: 0.75 },
            stamp: engine::FileStamp { size, modified: -1_234_567_890_123 },
        };
        store.save_loudness(&known(-14.5, 1000));
        assert_eq!(store.known_loudness(), vec![known(-14.5, 1000)]);
        // Measured again (the file changed): in its place.
        store.save_loudness(&known(-9.25, 2000));
        assert_eq!(store.known_loudness(), vec![known(-9.25, 2000)]);
    }

    #[test]
    fn custom_themes_round_trip_and_full_replace() {
        let store = Store::open_in_memory().unwrap();
        assert!(store.load_custom_themes().is_empty());

        let colors = ThemeColors {
            bg_base: parse_hex_color("#111111").unwrap(),
            bg_raised: parse_hex_color("#222222").unwrap(),
            bg_sunken: parse_hex_color("#000000").unwrap(),
            text_primary: parse_hex_color("#eeeeee").unwrap(),
            text_muted: parse_hex_color("#999999").unwrap(),
            accent: parse_hex_color("#c97a26").unwrap(),
            accent_text: parse_hex_color("#111111").unwrap(),
            waveform_unplayed: parse_hex_color("#4a4a4a").unwrap(),
            spectrum_bar: parse_hex_color("#3fb8e8").unwrap(),
        };
        let entry = ThemeEntry {
            id: "custom:ocean-deep".into(),
            label: "Ocean Deep".into(),
            colors,
            is_custom: true,
        };
        store.save_custom_themes(std::slice::from_ref(&entry));

        let loaded = store.load_custom_themes();
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].id, "custom:ocean-deep");
        assert_eq!(loaded[0].label, "Ocean Deep");
        assert_eq!(loaded[0].colors.accent, colors.accent);

        // Saving again with a shorter list fully replaces the table rather
        // than merging -- mirrors "every custom theme currently in memory"
        // semantics the registry relies on.
        store.save_custom_themes(&[]);
        assert!(store.load_custom_themes().is_empty());
    }

    #[test]
    fn playlist_round_trip_preserves_order_and_drops_missing_files() {
        let store = Store::open_in_memory().unwrap();
        let dir = std::env::temp_dir().join(format!("openbar5000-store-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let a = dir.join("a.wav");
        let b = dir.join("b.wav");
        std::fs::write(&a, b"").unwrap();
        std::fs::write(&b, b"").unwrap();
        let missing = dir.join("missing.wav");

        store.save_playlist(DEFAULT_PLAYLIST_ID, &[b.clone(), missing.clone(), a.clone()]);
        let loaded = store.playlist_paths(DEFAULT_PLAYLIST_ID, false);
        let all = store.playlist_paths(DEFAULT_PLAYLIST_ID, true);

        std::fs::remove_dir_all(&dir).unwrap();

        assert_eq!(loaded, vec![b.clone(), a.clone()]);
        assert_eq!(all, vec![b, missing, a]);
    }

    #[test]
    fn plays_are_counted_with_first_and_last_times() {
        let store = Store::open_in_memory().unwrap();
        let song = Path::new("/m/song.flac");
        assert_eq!(store.play_stats(song), None);
        store.record_play(song, 100);
        store.record_play(song, 250);
        assert_eq!(store.play_stats(song), Some(PlayStats { count: 2, first_played: 100, last_played: 250 }));
    }

    #[test]
    fn playlists_can_be_created_renamed_and_deleted() {
        let store = Store::open_in_memory().unwrap();
        // Every database starts with the Default playlist.
        assert_eq!(store.playlists(), vec![PlaylistInfo { id: DEFAULT_PLAYLIST_ID, name: "Default".into(), count: 0, query: None }]);

        let chill = store.create_playlist("Chill", &[PathBuf::from("/m/a.flac"), PathBuf::from("/m/b.flac")]);
        store.rename_playlist(chill, "Chill Evening");
        let listed = store.playlists();
        assert_eq!(listed.len(), 2);
        assert_eq!((listed[1].name.as_str(), listed[1].count), ("Chill Evening", 2));

        // Deleting takes its tracks with it; deleting the last one leaves a
        // fresh Default behind.
        store.delete_playlist(chill);
        store.delete_playlist(DEFAULT_PLAYLIST_ID);
        assert!(store.playlist_paths(chill, true).is_empty());
        let listed = store.playlists();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].name, "Default");
    }

    #[test]
    fn migrations_are_idempotent_across_reopen() {
        let dir = std::env::temp_dir().join(format!(
            "openbar5000-store-migrate-test-{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = db_path_in(&dir);

        {
            let conn = Connection::open(&path).unwrap();
            Store::from_connection(conn).unwrap();
        }
        // Reopening an already-migrated database must not re-run (and fail
        // on, e.g. duplicate `CREATE TABLE`) any migration.
        let conn = Connection::open(&path).unwrap();
        let store = Store::from_connection(conn).unwrap();
        store.set_settings(&[("theme_id", "dark".to_string())]);
        assert_eq!(store.get_setting("theme_id"), Some("dark".to_string()));

        // Closed first: Windows won't delete a file that's open.
        drop(store);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn v7_makes_a_clear_label_the_accent_fully_clear() {
        let conn = Connection::open_in_memory().unwrap();
        for migration in &MIGRATIONS[..6] {
            conn.execute_batch(migration).unwrap();
        }
        conn.pragma_update(None, "user_version", 6).unwrap();
        conn.execute(
            "INSERT INTO vinyl_styles (key, color, design, label, label_art) VALUES
             ('a', '#161616', 'classic', 'clear', 1), ('b', '#161616', 'classic', 'match', 1)",
            [],
        )
        .unwrap();
        let store = Store::from_connection(conn).unwrap();
        let clear = store.vinyl_style("a").unwrap();
        assert_eq!(
            (
                clear.label,
                clear.label_clarity,
                clear.clarity,
                clear.texture
            ),
            (None, Some(1.0), None, None)
        );
        let matched = store.vinyl_style("b").unwrap();
        assert_eq!(
            (matched.label.as_deref(), matched.label_clarity),
            (Some("match"), None)
        );
    }

    #[test]
    fn artist_info_cache_round_trips_hits_and_misses() {
        let store = Store::open_in_memory().unwrap();
        assert_eq!(store.artist_info("armin|en"), None);
        store.save_artist_info("armin|en", Some("{\"name\":\"Armin\"}"), Some(&[1, 2, 3]));
        store.save_artist_info("nobody|en", None, None);
        assert_eq!(
            store.artist_info("armin|en"),
            Some((Some("{\"name\":\"Armin\"}".to_string()), Some(vec![1, 2, 3])))
        );
        assert_eq!(store.artist_info("nobody|en"), Some((None, None)));
    }

    #[test]
    fn play_years_lists_each_year_once() {
        use chrono::TimeZone;
        let store = Store::open_in_memory().unwrap();
        assert!(store.play_years().is_empty());
        for (year, month) in [(2026, 3), (2024, 7), (2026, 11)] {
            let at = chrono::Local.with_ymd_and_hms(year, month, 10, 12, 0, 0).unwrap().timestamp();
            store.log_play(&crate::stats::Play {
                played_at: at,
                path: "/m/a.flac".into(),
                title: "A".into(),
                artist: "Ana".into(),
                album: String::new(),
                genre: String::new(),
                seconds: 60,
            });
        }
        assert_eq!(store.play_years(), [2024, 2026]);
    }

    #[test]
    fn imported_plays_are_logged_and_counted_whatever_their_order() {
        let store = Store::open_in_memory().unwrap();
        let play = |at: i64, path: &str| crate::stats::Play {
            played_at: at,
            path: path.into(),
            title: path.into(),
            artist: "A".into(),
            album: "B".into(),
            genre: "".into(),
            seconds: 100,
        };
        store.import_plays(&[play(300, "/x.wav"), play(100, "/x.wav"), play(200, "/y.wav")]).unwrap();
        let stats = store.play_stats(Path::new("/x.wav")).unwrap();
        assert_eq!((stats.count, stats.first_played, stats.last_played), (2, 100, 300));
        assert_eq!(store.plays_between(0, 1000).iter().map(|p| p.played_at).collect::<Vec<_>>(), [100, 200, 300]);
    }

    /// Everything the app keeps, written and read back.
    fn use_every_table(store: &Store) {
        store.set_settings(&[("volume", "0.5".into())]);
        assert_eq!(store.get_setting("volume").as_deref(), Some("0.5"));
        assert!(store.has_settings());
        store.save_artist_info("a", Some("{}"), Some(b"png"));
        assert_eq!(store.artist_info("a"), Some((Some("{}".into()), Some(b"png".to_vec()))));
        let track = LibraryTrack {
            path: "/m/a.flac".into(),
            modified: 1,
            size: 2,
            tags: engine::LibraryTags { title: "A".into(), track_number: Some(1), ..Default::default() },
        };
        store.update_library(std::slice::from_ref(&track), &[]);
        assert_eq!(store.library_tracks(), std::slice::from_ref(&track));
        store.update_library(&[], std::slice::from_ref(&track.path));
        assert!(store.library_tracks().is_empty());
        let style = StoredVinylStyle {
            color: "#101010".into(),
            design: "classic".into(),
            label: None,
            label_art: true,
            clarity: Some(0.5),
            label_clarity: None,
            texture: None,
        };
        store.set_vinyl_style("k", &style);
        assert_eq!(store.vinyl_style("k"), Some(style));
        store.remove_vinyl_style("k");
        assert_eq!(store.vinyl_style("k"), None);
        let id = store.create_playlist("Mine", &[PathBuf::from("/m/a.flac")]);
        assert_eq!(store.playlist_paths(id, true), [PathBuf::from("/m/a.flac")]);
        store.record_play(Path::new("/m/a.flac"), 10);
        assert_eq!(store.play_stats(Path::new("/m/a.flac")).map(|s| s.count), Some(1));
        store.delete_playlist(id);
    }

    #[test]
    fn a_database_from_every_earlier_release_is_brought_up_to_date() {
        for version in 0..=MIGRATIONS.len() {
            let conn = Connection::open_in_memory().unwrap();
            for migration in &MIGRATIONS[..version] {
                conn.execute_batch(migration).unwrap();
            }
            conn.pragma_update(None, "user_version", version as i32).unwrap();
            conn.execute_batch("PRAGMA foreign_keys = ON").unwrap();
            if version >= 1 {
                conn.execute("INSERT INTO settings (key, value) VALUES ('theme_id', 'mine')", []).unwrap();
            }
            let store = Store::from_connection(conn).unwrap_or_else(|e| panic!("from version {version}: {e}"));
            let now: i32 = store.conn.query_row("PRAGMA user_version", [], |row| row.get(0)).unwrap();
            assert_eq!(now as usize, MIGRATIONS.len());
            if version >= 1 {
                assert_eq!(store.get_setting("theme_id").as_deref(), Some("mine"), "kept from version {version}");
            }
            use_every_table(&store);
        }
    }

    #[test]
    fn a_migration_cut_short_leaves_the_database_as_it_was() {
        let conn = Connection::open_in_memory().unwrap();
        let migrations = ["CREATE TABLE one (x)", "CREATE TABLE two (x); INSERT INTO nowhere VALUES (1);"];
        assert!(migrate(&conn, &migrations).is_err());
        let version: i32 = conn.query_row("PRAGMA user_version", [], |row| row.get(0)).unwrap();
        assert_eq!(version, 1, "the first one done");
        let two: bool = conn
            .query_row("SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE name = 'two')", [], |row| row.get(0))
            .unwrap();
        assert!(!two, "none of the second one kept");
        // Fixed (a later release), it goes through next time.
        let fixed = ["CREATE TABLE one (x)", "CREATE TABLE two (x)"];
        migrate(&conn, &fixed).unwrap();
        let version: i32 = conn.query_row("PRAGMA user_version", [], |row| row.get(0)).unwrap();
        assert_eq!(version, 2);
    }

    #[test]
    fn a_database_from_a_newer_release_is_opened_as_it_is() {
        let conn = Connection::open_in_memory().unwrap();
        for migration in MIGRATIONS {
            conn.execute_batch(migration).unwrap();
        }
        let future = MIGRATIONS.len() as i32 + 5;
        conn.pragma_update(None, "user_version", future).unwrap();
        let store = Store::from_connection(conn).unwrap();
        let version: i32 = store.conn.query_row("PRAGMA user_version", [], |row| row.get(0)).unwrap();
        assert_eq!(version, future);
        use_every_table(&store);
    }

    #[test]
    fn a_damaged_database_goes_aside_with_its_journals() {
        let dir = scratch_dir("aside");
        let path = db_path_in(&dir);
        let with = |suffix: &str| {
            let mut name = path.as_os_str().to_owned();
            name.push(suffix);
            PathBuf::from(name)
        };
        for suffix in ["", "-journal", "-wal"] {
            std::fs::write(with(suffix), suffix).unwrap();
        }
        let aside = with(DAMAGED_SUFFIX);
        move_aside(&path, aside.as_os_str()).unwrap();
        for suffix in ["", "-journal", "-wal"] {
            assert!(!with(suffix).exists(), "{suffix} moved");
            let moved = with(&format!("{DAMAGED_SUFFIX}{suffix}"));
            assert_eq!(std::fs::read_to_string(moved).unwrap(), suffix);
        }
        assert!(!with("-shm").exists() && !with(&format!("{DAMAGED_SUFFIX}-shm")).exists());

        // A journal that can't be moved (here: one already taken by a
        // folder) leaves the database where it was.
        std::fs::write(&path, "db").unwrap();
        std::fs::write(with("-journal"), "j").unwrap();
        let _ = std::fs::remove_file(with(&format!("{DAMAGED_SUFFIX}-journal")));
        std::fs::create_dir_all(with(&format!("{DAMAGED_SUFFIX}-journal")).join("full")).unwrap();
        assert!(move_aside(&path, aside.as_os_str()).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "db");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_second_damaged_database_is_kept_beside_the_first_not_over_it() {
        let dir = scratch_dir("aside-twice");
        let path = db_path_in(&dir);
        let named = |suffix: &str| {
            let mut name = path.as_os_str().to_owned();
            name.push(suffix);
            PathBuf::from(name)
        };
        assert_eq!(PathBuf::from(aside_name(&path)), named(".damaged"));
        // The first one aside, its journal with it.
        std::fs::write(named(".damaged"), "first").unwrap();
        std::fs::write(named(".damaged-journal"), "first's journal").unwrap();
        assert_eq!(PathBuf::from(aside_name(&path)), named(".damaged.2"));
        // A journal left alone takes its name too.
        std::fs::write(named(".damaged.2-wal"), "stray").unwrap();
        assert_eq!(PathBuf::from(aside_name(&path)), named(".damaged.3"));

        std::fs::write(&path, "second").unwrap();
        move_aside(&path, &aside_name(&path)).unwrap();
        assert_eq!(std::fs::read_to_string(named(".damaged")).unwrap(), "first");
        assert_eq!(std::fs::read_to_string(named(".damaged.3")).unwrap(), "second");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    fn scratch_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("openbar5000-store-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_damaged_database_is_kept_aside_and_a_new_one_started() {
        let dir = scratch_dir("damaged");
        let path = db_path_in(&dir);
        // Not a database at all: a file of the same name, garbage in it.
        let garbage = vec![0x5a; 8192];
        std::fs::write(&path, &garbage).unwrap();
        let store = Store::open_at(&path).unwrap();
        use_every_table(&store);
        drop(store);
        let mut aside = path.as_os_str().to_owned();
        aside.push(DAMAGED_SUFFIX);
        assert_eq!(std::fs::read(&aside).unwrap(), garbage, "kept as it was");
        // The new one is saved to, and opens again.
        let store = Store::open_at(&path).unwrap();
        assert_eq!(store.get_setting("volume").as_deref(), Some("0.5"));
        drop(store);

        // A real database, its contents damaged past its header.
        std::fs::remove_file(&aside).unwrap();
        let mut bytes = std::fs::read(&path).unwrap();
        for byte in bytes.iter_mut().skip(100) {
            *byte = 0xff;
        }
        std::fs::write(&path, &bytes).unwrap();
        let store = Store::open_at(&path).unwrap();
        use_every_table(&store);
        drop(store);
        assert!(std::path::Path::new(&aside).exists());

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn an_empty_or_new_database_file_just_opens() {
        let dir = scratch_dir("empty");
        let path = db_path_in(&dir.join("not").join("made").join("yet"));
        use_every_table(&Store::open_at(&path).unwrap());
        // Empty: what a crash right after making it leaves.
        std::fs::write(&path, b"").unwrap();
        use_every_table(&Store::open_at(&path).unwrap());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Updating from 0.10.0, the last release: a database its own code
    /// wrote (`tests/fixtures/v0.10.0.db`: settings changed from their
    /// defaults, a playlist, plays and their history, library songs) opens
    /// with everything in it kept.
    #[test]
    fn a_database_from_0_10_0_keeps_everything() {
        use crate::settings::Settings;
        let dir = scratch_dir("from-0-10-0");
        let path = dir.join("openbar5000.db");
        std::fs::copy(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/v0.10.0.db"), &path).unwrap();
        let before: Vec<(String, String)> = {
            let conn = Connection::open(&path).unwrap();
            let mut rows = conn.prepare("SELECT key, value FROM settings ORDER BY key").unwrap();
            rows.query_map([], |row| Ok((row.get(0)?, row.get(1)?))).unwrap().map(Result::unwrap).collect()
        };
        let store = Store::open_at(&path).unwrap();
        let version: i32 = store.conn.query_row("PRAGMA user_version", [], |row| row.get(0)).unwrap();
        assert_eq!(version as usize, MIGRATIONS.len(), "brought up to date");

        // Settings.
        let settings = Settings::load(&store);
        assert_eq!(settings.theme_id, "dracula");
        assert_eq!(settings.playback_mode, engine::PlaybackMode::RepeatAll);
        assert!((settings.volume - 0.42).abs() < 1e-6);
        assert!(!settings.show_spectrum && settings.welcome_seen && settings.discord_presence_enabled);
        assert_eq!(settings.visualization_fps, 30);
        assert_eq!(settings.artist_wikipedia_language, "de");
        assert_eq!(settings.now_playing_file_path, "/home/someone/np.txt");
        assert_eq!(settings.library_folders, [PathBuf::from("/music/a"), PathBuf::from("/music/b")]);
        assert_eq!(settings.library_grouping, "genre");
        assert!(settings.equalizer.enabled);
        assert_eq!((settings.equalizer.gains_db[0], settings.equalizer.gains_db[3], settings.equalizer.gains_db[9]), (6, -4, 2));
        // What's New shows once: it was last seen in 0.10.0.
        assert_eq!(settings.last_seen_version, "0.10.0");

        // The playlist, shown as it was.
        let road = store.playlists().into_iter().find(|p| p.name == "Road trip").expect("the playlist");
        assert_eq!(settings.active_playlist, road.id);
        assert_eq!((road.count, road.query), (3, None));
        assert_eq!(store.playlist_paths(road.id, true)[0], PathBuf::from("/music/a/road1.flac"));

        // How often songs were played, and the listening history.
        let road1 = store.play_stats(Path::new("/music/a/road1.flac")).unwrap();
        assert_eq!((road1.count, road1.first_played, road1.last_played), (3, 1_760_000_000, 1_760_200_000));
        assert_eq!(store.play_stats(Path::new("/music/b/old.mp3")).map(|s| s.count), Some(2));
        assert_eq!(store.all_play_stats().len(), 3);
        let history = store.plays_between(0, i64::MAX);
        assert_eq!(history.len(), 6);
        assert!(history.iter().all(|play| play.seconds == 180 && play.genre == "Jazz"));
        assert_eq!(store.play_years(), [2023, 2025]);

        // The media library.
        let library = store.library_tracks();
        assert_eq!(library.len(), 2);
        assert!(library.iter().any(|t| t.tags.title == "Road One" && t.tags.duration == std::time::Duration::from_secs(200)));

        // Saved again by this version, every setting 0.10.0 wrote reads the
        // same.
        settings.save(&store);
        for (key, value) in before {
            assert_eq!(store.get_setting(&key).as_deref(), Some(value.as_str()), "setting {key} changed on updating");
        }
        drop(store);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
