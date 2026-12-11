//! Writing ReplayGain tags (a song's right-click › ReplayGain): the songs
//! chosen are measured (as the engine measures loudness, BS.1770) and
//! their gains written into their files, for any player to use -- as
//! foobar2000's ReplayGain scanner does. Off the window's thread: a big
//! album takes a while to decode.

use crate::wiring::StatusNotice;
use engine::{EngineCommand, PlaybackEngine, ReplayGainTags, Track};
use slint::{Timer, TimerMode};
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::sync::Arc;
use std::time::Duration;

/// What a scan writes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Scan {
    /// Each song's gain, and its album's (the songs chosen grouped by
    /// album).
    Albums,
    /// Each song's gain only; album gains already there are kept.
    Tracks,
    /// Takes the tags out.
    Remove,
}

impl Scan {
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "album" => Some(Self::Albums),
            "track" => Some(Self::Tracks),
            "remove" => Some(Self::Remove),
            _ => None,
        }
    }
}

enum Message {
    /// Songs measured so far.
    Measured(usize),
    /// Finished: how many songs were written, and the ones that couldn't
    /// be, with why.
    Done { written: usize, failed: Vec<(PathBuf, String)> },
}

/// The songs `tracks` grouped as albums: by album artist (else artist) and
/// album, an untitled album by its folder; in the order first met.
pub fn albums(tracks: &[Track]) -> Vec<Vec<PathBuf>> {
    let mut groups: Vec<((String, String), Vec<PathBuf>)> = Vec::new();
    for track in tracks {
        let m = &track.metadata;
        let key = if m.album.trim().is_empty() {
            (String::new(), engine::track_file(&track.path).parent().map(|p| p.display().to_string()).unwrap_or_default())
        } else {
            let artist = if m.album_artist.trim().is_empty() { &m.artist } else { &m.album_artist };
            (artist.trim().to_lowercase(), m.album.trim().to_lowercase())
        };
        match groups.iter_mut().find(|(k, _)| *k == key) {
            Some((_, paths)) => paths.push(track.path.clone()),
            None => groups.push((key, vec![track.path.clone()])),
        }
    }
    groups.into_iter().map(|(_, paths)| paths).collect()
}

/// The tags `scan` writes for `album`'s songs, as `on_measured` hears of
/// each; a song that couldn't be measured gets the reason.
fn tags_for(scan: Scan, album: &[PathBuf], cancel: &AtomicBool, on_measured: impl FnMut()) -> Vec<Result<ReplayGainTags, String>> {
    let unmeasured = || "couldn't be decoded, or is silent".to_string();
    match scan {
        Scan::Remove => album.iter().map(|_| Ok(ReplayGainTags::default())).collect(),
        Scan::Albums => engine::replaygain_for(album, true, cancel, on_measured).into_iter().map(|t| t.ok_or_else(unmeasured)).collect(),
        Scan::Tracks => engine::replaygain_for(album, false, cancel, on_measured)
            .into_iter()
            .zip(album)
            .map(|(tags, path)| {
                let tags = tags.ok_or_else(unmeasured)?;
                let kept = engine::read_replaygain(path);
                Ok(ReplayGainTags { album_gain: kept.album_gain, album_peak: kept.album_peak, ..tags })
            })
            .collect(),
    }
}

/// One scan at a time, its progress shown in the status bar.
pub struct ReplayGainWriter {
    notice: Rc<StatusNotice>,
    engine: Rc<PlaybackEngine>,
    running: Cell<bool>,
    cancel: RefCell<Option<Arc<AtomicBool>>>,
    timer: Timer,
}

impl ReplayGainWriter {
    pub fn new(notice: Rc<StatusNotice>, engine: Rc<PlaybackEngine>) -> Rc<Self> {
        Rc::new(Self { notice, engine, running: Cell::new(false), cancel: RefCell::new(None), timer: Timer::default() })
    }

    /// Whether a scan is under way.
    #[cfg(test)]
    pub fn running(&self) -> bool {
        self.running.get()
    }

    /// Scans `tracks` (`scan`) on a thread of its own and writes their
    /// tags. Said, and nothing done, while another scan is running.
    pub fn start(self: &Rc<Self>, scan: Scan, tracks: &[Track]) {
        if tracks.is_empty() {
            return;
        }
        if self.running.get() {
            self.notice.show("ReplayGain tags are being written already.");
            return;
        }
        let groups = match scan {
            Scan::Albums => albums(tracks),
            _ => vec![tracks.iter().map(|t| t.path.clone()).collect()],
        };
        let total = tracks.len();
        let cancel = Arc::new(AtomicBool::new(false));
        let (tx, rx) = std::sync::mpsc::channel();
        let thread_cancel = cancel.clone();
        let spawned = std::thread::Builder::new().name("replaygain".into()).spawn(move || {
            let (mut measured, mut written, mut failed) = (0, 0, Vec::new());
            for album in groups {
                let tags = tags_for(scan, &album, &thread_cancel, || {
                    measured += 1;
                    let _ = tx.send(Message::Measured(measured));
                });
                if thread_cancel.load(std::sync::atomic::Ordering::Relaxed) {
                    return;
                }
                for (path, tags) in album.into_iter().zip(tags) {
                    match tags.and_then(|tags| engine::write_replaygain(&path, &tags)) {
                        Ok(()) => written += 1,
                        Err(e) => failed.push((path, e)),
                    }
                }
            }
            let _ = tx.send(Message::Done { written, failed });
        });
        if spawned.is_err() {
            self.notice.show("Couldn't start writing ReplayGain tags.");
            return;
        }
        self.running.set(true);
        *self.cancel.borrow_mut() = Some(cancel);
        let what = if scan == Scan::Remove { "Removing ReplayGain tags" } else { "Measuring for ReplayGain" };
        self.notice.hold(format!("{what}\u{2026} 0 of {total}"));
        let weak = Rc::downgrade(self);
        self.timer.start(TimerMode::Repeated, Duration::from_millis(100), move || {
            if let Some(this) = weak.upgrade() {
                this.poll(&rx, what, total);
            }
        });
    }

    fn poll(&self, rx: &Receiver<Message>, what: &str, total: usize) {
        loop {
            match rx.try_recv() {
                Ok(Message::Measured(n)) => self.notice.hold(format!("{what}\u{2026} {n} of {total}")),
                Ok(Message::Done { written, failed }) => {
                    self.finish();
                    // Players read the tags anew: the gains in use now.
                    self.engine.send(EngineCommand::RefreshMetadata);
                    self.notice.show(summary(written, &failed));
                    for (path, e) in &failed {
                        tracing::warn!("ReplayGain tags not written to {}: {e}", path.display());
                    }
                    return;
                }
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => {
                    self.finish();
                    return;
                }
            }
        }
    }

    fn finish(&self) {
        self.timer.stop();
        self.running.set(false);
        *self.cancel.borrow_mut() = None;
        self.notice.release();
    }
}

impl Drop for ReplayGainWriter {
    /// Quitting stops a scan between songs: none is left half written (each
    /// is written whole, then put in place).
    fn drop(&mut self) {
        if let Some(cancel) = self.cancel.borrow().as_ref() {
            cancel.store(true, std::sync::atomic::Ordering::Relaxed);
        }
    }
}

/// What a finished scan says.
fn summary(written: usize, failed: &[(PathBuf, String)]) -> String {
    let songs = |n: usize| if n == 1 { "1 song".to_string() } else { format!("{n} songs") };
    match (written, failed.first()) {
        (_, None) => format!("ReplayGain tags written to {}.", songs(written)),
        (0, Some((path, e))) if failed.len() == 1 => {
            let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            format!("No ReplayGain tags written to {name}: {e}.")
        }
        (_, Some((_, e))) => format!("ReplayGain tags written to {}; {} not ({e}).", songs(written), songs(failed.len())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(path: &str, artist: &str, album_artist: &str, album: &str) -> Track {
        let mut track = Track { path: PathBuf::from(path), metadata: Default::default() };
        track.metadata.artist = artist.into();
        track.metadata.album_artist = album_artist.into();
        track.metadata.album = album.into();
        track
    }

    #[test]
    fn songs_are_grouped_by_album() {
        let tracks = [
            track("/m/a/1.flac", "Band", "", "First"),
            track("/m/b/1.flac", "Guest", "Various", "Mix"),
            track("/m/a/2.flac", "BAND", "", "first "),
            track("/m/b/2.flac", "Other", "Various", "Mix"),
            track("/m/loose/x.mp3", "Someone", "", ""),
            track("/m/loose/y.mp3", "Else", "", ""),
            track("/m/c/1.flac", "Else", "", "First"),
        ];
        let albums = albums(&tracks);
        let groups: Vec<Vec<&str>> = albums.iter().map(|g| g.iter().map(|p| p.to_str().unwrap()).collect()).collect();
        assert_eq!(
            groups,
            [
                vec!["/m/a/1.flac", "/m/a/2.flac"],
                vec!["/m/b/1.flac", "/m/b/2.flac"],
                vec!["/m/loose/x.mp3", "/m/loose/y.mp3"],
                vec!["/m/c/1.flac"],
            ]
        );
    }

    #[test]
    fn the_summary_says_what_was_done() {
        let failed = |n: usize| (0..n).map(|i| (PathBuf::from(format!("/m/{i}.ogg")), "can't be written".to_string())).collect::<Vec<_>>();
        assert_eq!(summary(1, &[]), "ReplayGain tags written to 1 song.");
        assert_eq!(summary(12, &[]), "ReplayGain tags written to 12 songs.");
        assert_eq!(summary(0, &failed(1)), "No ReplayGain tags written to 0.ogg: can't be written.");
        assert_eq!(summary(3, &failed(2)), "ReplayGain tags written to 3 songs; 2 songs not (can't be written).");
    }
}
