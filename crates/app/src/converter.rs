//! The converter (a song's right-click › Convert): the songs chosen are
//! written anew as FLAC or WAV files into a folder, their tags with them
//! (see `engine::convert`) -- a CUE album split into its songs, a WAV rip
//! made FLAC. Off the window's thread, one song after another.

use crate::wiring::StatusNotice;
use engine::OutputFormat;
use slint::{Timer, TimerMode};
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::sync::Arc;
use std::time::Duration;

enum Message {
    /// Songs done so far.
    Converted(usize),
    /// Finished: the files written, and the songs that couldn't be, with why.
    Done { written: Vec<PathBuf>, failed: Vec<(PathBuf, String)> },
}

/// One conversion at a time, its progress shown in the status bar.
pub struct Converter {
    notice: Rc<StatusNotice>,
    running: Cell<bool>,
    cancel: RefCell<Option<Arc<AtomicBool>>>,
    timer: Timer,
    /// The folder the last conversion wrote to, for the next one's dialog
    /// (and the tests).
    last_folder: RefCell<Option<PathBuf>>,
}

impl Converter {
    pub fn new(notice: Rc<StatusNotice>) -> Rc<Self> {
        Rc::new(Self {
            notice,
            running: Cell::new(false),
            cancel: RefCell::new(None),
            timer: Timer::default(),
            last_folder: RefCell::new(None),
        })
    }

    /// Whether a conversion is under way.
    #[cfg(test)]
    pub fn running(&self) -> bool {
        self.running.get()
    }

    /// Where the folder dialog starts: the last folder written to, else
    /// the first song's.
    pub fn suggested_folder(&self, songs: &[PathBuf]) -> Option<PathBuf> {
        self.last_folder
            .borrow()
            .clone()
            .or_else(|| songs.first().and_then(|song| engine::track_file(song).parent().map(Path::to_path_buf)))
    }

    /// Converts `songs` to `format` into `folder`, on a thread of its own.
    /// Said, and nothing done, while another conversion is running.
    pub fn start(self: &Rc<Self>, format: OutputFormat, songs: Vec<PathBuf>, folder: PathBuf) {
        if songs.is_empty() {
            return;
        }
        if self.running.get() {
            self.notice.show("Songs are being converted already.");
            return;
        }
        let total = songs.len();
        let cancel = Arc::new(AtomicBool::new(false));
        let (tx, rx) = std::sync::mpsc::channel();
        let (thread_cancel, thread_folder) = (cancel.clone(), folder.clone());
        let spawned = std::thread::Builder::new().name("converter".into()).spawn(move || {
            let (mut written, mut failed) = (Vec::new(), Vec::new());
            for (done, song) in songs.into_iter().enumerate() {
                match engine::convert(&song, &thread_folder, format, &thread_cancel) {
                    Ok(file) => written.push(file),
                    Err(_) if thread_cancel.load(Ordering::Relaxed) => return,
                    Err(e) => failed.push((song, e)),
                }
                let _ = tx.send(Message::Converted(done + 1));
            }
            let _ = tx.send(Message::Done { written, failed });
        });
        if spawned.is_err() {
            self.notice.show("Couldn't start converting.");
            return;
        }
        self.running.set(true);
        *self.cancel.borrow_mut() = Some(cancel);
        *self.last_folder.borrow_mut() = Some(folder);
        let what = format!("Converting to {}", format.label());
        self.notice.hold(format!("{what}\u{2026} 0 of {total}"));
        let weak = Rc::downgrade(self);
        self.timer.start(TimerMode::Repeated, Duration::from_millis(100), move || {
            if let Some(this) = weak.upgrade() {
                this.poll(&rx, &what, total);
            }
        });
    }

    fn poll(&self, rx: &Receiver<Message>, what: &str, total: usize) {
        loop {
            match rx.try_recv() {
                Ok(Message::Converted(n)) => self.notice.hold(format!("{what}\u{2026} {n} of {total}")),
                Ok(Message::Done { written, failed }) => {
                    self.finish();
                    self.notice.show(summary(&written, &failed));
                    for (path, e) in &failed {
                        tracing::warn!("{} not converted: {e}", path.display());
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

impl Drop for Converter {
    /// Quitting stops a conversion: the song being written is left out
    /// (it's written to a hidden file first), the ones done are kept.
    fn drop(&mut self) {
        if let Some(cancel) = self.cancel.borrow().as_ref() {
            cancel.store(true, Ordering::Relaxed);
        }
    }
}

/// What a finished conversion says.
fn summary(written: &[PathBuf], failed: &[(PathBuf, String)]) -> String {
    let songs = |n: usize| if n == 1 { "1 song".to_string() } else { format!("{n} songs") };
    let folder = written
        .first()
        .and_then(|file| file.parent())
        .and_then(|dir| dir.file_name())
        .map(|name| format!(" into {}", name.to_string_lossy()))
        .unwrap_or_default();
    match failed.first() {
        None => format!("{} converted{folder}.", songs(written.len())),
        Some((path, e)) if written.is_empty() && failed.len() == 1 => {
            let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            format!("{name} wasn't converted: it {e}.")
        }
        Some((_, e)) => format!("{} converted{folder}; {} not (one {e}).", songs(written.len()), songs(failed.len())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_summary_says_what_was_done() {
        let written = |n: usize| (0..n).map(|i| PathBuf::from(format!("/out/FLAC/{i}.flac"))).collect::<Vec<_>>();
        let failed = |n: usize| (0..n).map(|i| (PathBuf::from(format!("/m/{i}.mp3")), "couldn't be decoded".to_string())).collect::<Vec<_>>();
        assert_eq!(summary(&written(1), &[]), "1 song converted into FLAC.");
        assert_eq!(summary(&written(3), &failed(1)), "3 songs converted into FLAC; 1 song not (one couldn't be decoded).");
        assert_eq!(summary(&[], &failed(1)), "0.mp3 wasn't converted: it couldn't be decoded.");
    }
}
