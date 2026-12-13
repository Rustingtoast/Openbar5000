//! "Up next": the queue panel, the queue sheet and the focus view's queue.
//!
//! The engine owns the queue and reports it with
//! [`EngineEvent::QueueUpdated`](engine::EngineEvent::QueueUpdated): the
//! playlist indices the user queued, then where the playlist goes on after
//! them. This module keeps the latest report, turns it into rows for the
//! views (titles, covers from the playlist's [`CoverCache`]) and sends the
//! views' requests -- play, remove, reorder, clear -- back as engine
//! commands. A reorder is shown at once, before the engine confirms it,
//! so a dropped row doesn't jump back for a frame.

use crate::playlist_rows::CoverCache;
use engine::{EngineCommand, PlaybackEngine, Track};
use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};
use std::cell::RefCell;
use std::rc::Rc;
use ui::{format_duration, MainWindow, QueueRow};

/// The focus view's tabs, as saved in the settings.
pub const FOCUS_TABS: [&str; 4] = ["album", "vinyl", "lyrics", "queue"];

/// A saved focus view tab, or the cover's for anything else.
pub fn focus_tab(saved: &str) -> &'static str {
    FOCUS_TABS.into_iter().find(|tab| *tab == saved).unwrap_or("album")
}

/// What the engine last said plays next (indices into the playlist).
#[derive(Debug, Default, Clone, PartialEq)]
pub struct QueueState {
    pub queued: Vec<usize>,
    pub upcoming: Vec<usize>,
}

impl QueueState {
    /// Moves the queued entry at `from` to `to`, as
    /// [`EngineCommand::MoveQueued`] will: `false`, changing nothing, when
    /// either is out of range.
    pub fn move_queued(&mut self, from: usize, to: usize) -> bool {
        if from >= self.queued.len() || to >= self.queued.len() {
            return false;
        }
        let index = self.queued.remove(from);
        self.queued.insert(to, index);
        true
    }

    /// Takes the queued entry at `position` out, as
    /// [`EngineCommand::RemoveQueued`] will.
    pub fn remove_queued(&mut self, position: usize) -> bool {
        if position >= self.queued.len() {
            return false;
        }
        self.queued.remove(position);
        true
    }
}

/// A track's row. Its cover comes from `covers`, shared with the playlist.
pub fn row(track: &Track, covers: &mut CoverCache) -> QueueRow {
    let m = &track.metadata;
    let title = if m.title.is_empty() {
        track
            .path
            .file_stem()
            .map(|stem| stem.to_string_lossy().into_owned())
            .unwrap_or_default()
    } else {
        m.title.clone()
    };
    QueueRow {
        title: title.into(),
        artist: m.artist.clone().into(),
        duration: format_duration(m.duration).into(),
        cover: covers.cover(track),
        has_cover: m.cover_thumbnail.is_some(),
    }
}

/// Rows for `indices` that are still in `tracks` (an index from before the
/// playlist shrank is left out rather than shown wrong).
pub fn rows(tracks: &[Track], indices: &[usize], covers: &mut CoverCache) -> Vec<QueueRow> {
    indices
        .iter()
        .filter_map(|&index| tracks.get(index))
        .map(|track| row(track, covers))
        .collect()
}

/// The queue's state and the models the views show.
pub struct Queue {
    engine: Rc<PlaybackEngine>,
    state: RefCell<QueueState>,
    queued: Rc<VecModel<QueueRow>>,
    upcoming: Rc<VecModel<QueueRow>>,
}

impl Queue {
    /// Gives the window its queue models and answers its queue callbacks.
    pub fn wire(window: &MainWindow, engine: Rc<PlaybackEngine>) -> Rc<Self> {
        let queue = Rc::new(Self {
            engine,
            state: RefCell::default(),
            queued: Rc::new(VecModel::default()),
            upcoming: Rc::new(VecModel::default()),
        });
        window.set_queue_queued(ModelRc::from(queue.queued.clone()));
        window.set_queue_upcoming(ModelRc::from(queue.upcoming.clone()));

        {
            let queue = Rc::downgrade(&queue);
            window.on_queue_play_queued(move |position| {
                let Some(queue) = queue.upgrade() else { return };
                if let (true, Ok(position)) = (queue.in_step(), usize::try_from(position)) {
                    queue.engine.send(EngineCommand::PlayQueued(position));
                }
            });
        }
        {
            // Sent with the song the row shows: the engine plays that one
            // even if a song ended and the list moved on meanwhile.
            let queue = Rc::downgrade(&queue);
            window.on_queue_play_upcoming(move |position| {
                let Some(queue) = queue.upgrade() else { return };
                let Ok(position) = usize::try_from(position) else { return };
                let index = queue.state.borrow().upcoming.get(position).copied();
                if let Some(index) = index {
                    queue.engine.send(EngineCommand::PlayUpcoming { position, index });
                }
            });
        }
        {
            let queue = Rc::downgrade(&queue);
            window.on_queue_enqueue_upcoming(move |position| {
                let Some(queue) = queue.upgrade() else { return };
                let index = usize::try_from(position)
                    .ok()
                    .and_then(|position| queue.state.borrow().upcoming.get(position).copied());
                if let Some(index) = index {
                    queue.engine.send(EngineCommand::EnqueueIndex(index));
                }
            });
        }
        {
            let queue = Rc::downgrade(&queue);
            window.on_queue_remove(move |position| {
                let Some(queue) = queue.upgrade() else { return };
                let Ok(position) = usize::try_from(position) else { return };
                if queue.in_step() && queue.state.borrow_mut().remove_queued(position) {
                    queue.queued.remove(position);
                    queue.engine.send(EngineCommand::RemoveQueued(position));
                }
            });
        }
        {
            let queue = Rc::downgrade(&queue);
            window.on_queue_move(move |from, to| {
                let Some(queue) = queue.upgrade() else { return };
                let (Ok(from), Ok(to)) = (usize::try_from(from), usize::try_from(to)) else { return };
                if queue.in_step() && queue.state.borrow_mut().move_queued(from, to) {
                    // Shown moved now; the engine's report says the same.
                    let row = queue.queued.remove(from);
                    queue.queued.insert(to, row);
                    queue.engine.send(EngineCommand::MoveQueued { from, to });
                }
            });
        }
        {
            let queue = Rc::downgrade(&queue);
            window.on_queue_clear(move || {
                let Some(queue) = queue.upgrade() else { return };
                queue.state.borrow_mut().queued.clear();
                queue.queued.set_vec(Vec::new());
                queue.engine.send(EngineCommand::ClearQueue);
            });
        }
        {
            // The track playing, clicked: play or pause it, as its button.
            let window_weak = window.as_weak();
            window.on_queue_play_current(move || {
                if let Some(window) = window_weak.upgrade() {
                    window.invoke_play_pause_clicked();
                }
            });
        }
        queue
    }

    /// The views show a row for every queued entry, so a row's position is
    /// the queue's. Not so for the moment between the engine's playlist and
    /// queue reports after songs are removed ([`rows`] leaves out what's
    /// gone): a click or drag on the queue then is passed over, rather than
    /// acting on the wrong song (or on a row that isn't there).
    fn in_step(&self) -> bool {
        self.queued.row_count() == self.state.borrow().queued.len()
    }

    /// The engine's latest report; shown with [`refresh`](Self::refresh).
    pub fn set_state(&self, queued: Vec<usize>, upcoming: Vec<usize>) {
        *self.state.borrow_mut() = QueueState { queued, upcoming };
    }

    pub fn state(&self) -> QueueState {
        self.state.borrow().clone()
    }

    /// Shows the queue for `tracks` (the playlist as the engine last
    /// reported it), `current` being the track playing.
    pub fn refresh(
        &self,
        window: &MainWindow,
        tracks: &[Track],
        current: Option<&Track>,
        covers: &mut CoverCache,
        playing_from: &str,
    ) {
        let state = self.state.borrow();
        sync(&self.queued, rows(tracks, &state.queued, covers));
        sync(&self.upcoming, rows(tracks, &state.upcoming, covers));
        window.set_queue_has_current(current.is_some());
        let current_row = current.map(|track| row(track, covers)).unwrap_or_default();
        window.set_track_title(current_row.title.clone());
        window.set_track_artist(current_row.artist.clone());
        window.set_track_album(current.map(|t| SharedString::from(t.metadata.album.as_str())).unwrap_or_default());
        window.set_queue_current(current_row);
        window.set_queue_playing_from(playing_from.into());
    }
}

/// Puts `rows` in `model`, changing only the rows that differ, so the
/// views keep their scroll position and hover.
fn sync(model: &VecModel<QueueRow>, rows: Vec<QueueRow>) {
    if model.row_count() != rows.len() {
        model.set_vec(rows);
        return;
    }
    for (index, row) in rows.into_iter().enumerate() {
        if model.row_data(index).as_ref() != Some(&row) {
            model.set_row_data(index, row);
        }
    }
}
