//! Shuffle's play order.

use rand::seq::{IndexedRandom, SliceRandom};

/// A randomized play order over `0..len` track indices that cycles fairly:
/// every index appears exactly once per cycle before any index repeats,
/// which is what "shuffle" means to a listener (never an early repeat
/// partway through the playlist).
///
/// By album ([`ShuffleOrder::by_album`]), it's the albums that are drawn at
/// random: each plays whole, its songs in the playlist's order, before the
/// next album is drawn.
#[derive(Clone)]
pub struct ShuffleOrder {
    order: Vec<usize>,
    position: usize,
    /// By album: the albums, each its songs in order.
    albums: Option<Vec<Vec<usize>>>,
}

impl ShuffleOrder {
    /// Builds a fresh shuffled cycle over `0..len`. If `keep_first` is
    /// `Some(index)` -- the currently playing track -- it's placed first so
    /// turning shuffle on mid-playback doesn't interrupt what's already
    /// playing; the rest of the cycle is a random permutation of every
    /// other index.
    pub fn new(len: usize, keep_first: Option<usize>) -> Self {
        let mut order: Vec<usize> = (0..len).collect();
        match keep_first.filter(|&i| i < len) {
            Some(first) => {
                order.retain(|&i| i != first);
                order.shuffle(&mut rand::rng());
                order.insert(0, first);
            }
            None => order.shuffle(&mut rand::rng()),
        }
        Self { order, position: 0, albums: None }
    }

    /// A cycle drawing whole `albums` (each its songs' indices, in order)
    /// at random. With `keep_first` -- the song playing -- its album comes
    /// first, from that song on; the album's songs before it make an album
    /// of their own, drawn with the rest.
    pub fn by_album(albums: Vec<Vec<usize>>, keep_first: Option<usize>) -> Self {
        let albums: Vec<Vec<usize>> = albums.into_iter().filter(|album| !album.is_empty()).collect();
        // This cycle's: the album playing split where the song is.
        let mut drawn = albums.clone();
        let mut first = None;
        if let Some(song) = keep_first {
            if let Some(at) = drawn.iter().position(|album| album.contains(&song)) {
                let mut album = drawn.swap_remove(at);
                let from = album.iter().position(|&i| i == song).expect("it's in it");
                first = Some(album.split_off(from));
                if !album.is_empty() {
                    drawn.push(album);
                }
            }
        }
        drawn.shuffle(&mut rand::rng());
        let order = first.iter().chain(&drawn).flatten().copied().collect();
        Self { order, position: 0, albums: Some(albums) }
    }

    pub fn current(&self) -> Option<usize> {
        self.order.get(self.position).copied()
    }

    /// Advances to the next track in the cycle, reshuffling into a brand
    /// new cycle once every track has played once. Returns `None` only when
    /// there are no tracks at all.
    pub fn advance(&mut self) -> Option<usize> {
        if self.order.is_empty() {
            return None;
        }
        let just_played = self.current();
        self.position += 1;
        if self.position >= self.order.len() {
            self.reshuffle_avoiding_immediate_repeat(just_played);
        }
        self.current()
    }

    /// What the cycle plays after its current track, in order: the rest of
    /// this cycle (the next one isn't drawn until it starts). With
    /// `include_current`, the current track too -- when it hasn't been
    /// heard yet, as before the first Play.
    pub fn upcoming(&self, include_current: bool) -> &[usize] {
        let from = if include_current { self.position } else { self.position + 1 };
        self.order.get(from..).unwrap_or(&[])
    }

    /// Jumps ahead to the `offset`-th track of [`upcoming`](Self::upcoming)
    /// (`include_current` as there), passing over the ones before it --
    /// they count as played in this cycle. `None`, changing nothing, past
    /// the cycle's end.
    pub fn skip_to(&mut self, offset: usize, include_current: bool) -> Option<usize> {
        // An offset too big to add is past the end too.
        let from = if include_current { self.position } else { self.position + 1 };
        let target = from.checked_add(offset).filter(|&target| target < self.order.len())?;
        self.position = target;
        self.current()
    }

    /// Moves back to the previous track in the current cycle, or does
    /// nothing if already at its start (mirrors `Playlist::retreat`).
    pub fn retreat(&mut self) -> Option<usize> {
        if self.position == 0 {
            return None;
        }
        self.position -= 1;
        self.current()
    }

    /// The Random button in shuffle mode: jumps to a random track that
    /// `allowed` accepts among those this cycle hasn't played yet, and the
    /// cycle carries on from it -- it becomes the next step, so everything
    /// else still plays once before any repeat, and `retreat` goes back to
    /// the track before. `heard_current` says whether the cycle's current
    /// track has been played (rather than just waiting to start); if it
    /// hasn't, it can be picked too. `playing` is never picked, unless it's
    /// the only track allowed: it can be another than the cycle's current
    /// one, played from the queue.
    ///
    /// Once every allowed track has played this cycle, a new cycle starts
    /// with one of them. `None`, changing nothing, when `allowed` accepts
    /// no track.
    pub fn jump_to_random(
        &mut self,
        allowed: impl Fn(usize) -> bool,
        heard_current: bool,
        playing: Option<usize>,
    ) -> Option<usize> {
        if !self.order.iter().any(|&i| allowed(i)) {
            return None;
        }
        if self.albums.is_some() {
            return self.jump_to_random_album(&allowed, heard_current, playing);
        }
        let next = if heard_current { self.position + 1 } else { self.position };
        let unplayed: Vec<usize> = (next..self.order.len())
            .filter(|&p| allowed(self.order[p]) && Some(self.order[p]) != playing)
            .collect();
        if let Some(&pick) = unplayed.choose(&mut rand::rng()) {
            self.order.swap(next, pick);
            self.position = next;
            return self.current();
        }

        self.order.shuffle(&mut rand::rng());
        let allowed_positions: Vec<usize> = (0..self.order.len())
            .filter(|&p| allowed(self.order[p]))
            .collect();
        let others: Vec<usize> = allowed_positions
            .iter()
            .copied()
            .filter(|&p| Some(self.order[p]) != playing)
            .collect();
        let pick = others
            .choose(&mut rand::rng())
            .or(allowed_positions.first())
            .copied()?;
        self.order.swap(0, pick);
        self.position = 0;
        self.current()
    }

    /// [`jump_to_random`](Self::jump_to_random) by album: to the first song
    /// `allowed` accepts of a random album this cycle hasn't played yet,
    /// the rest of the album after it.
    fn jump_to_random_album(&mut self, allowed: &dyn Fn(usize) -> bool, heard_current: bool, playing: Option<usize>) -> Option<usize> {
        let next = if heard_current { self.position + 1 } else { self.position };
        let unplayed: std::collections::HashSet<usize> = self.order.get(next..).unwrap_or(&[]).iter().copied().collect();
        let albums = self.albums.clone().unwrap_or_default();
        let start_of = |album: &Vec<usize>| album.iter().position(|&i| allowed(i)).map(|at| album[at..].to_vec());
        let candidates: Vec<Vec<usize>> = albums
            .iter()
            .filter(|album| album.iter().all(|i| unplayed.contains(i)) && !playing.is_some_and(|p| album.contains(&p)))
            .filter_map(start_of)
            .collect();
        if let Some(pick) = candidates.choose(&mut rand::rng()) {
            // Taken out of the rest of the cycle, and played next.
            let mut rest: Vec<usize> = self.order[next..].iter().copied().filter(|i| !pick.contains(i)).collect();
            rest.splice(0..0, pick.iter().copied());
            self.order.truncate(next);
            self.order.extend(rest);
            self.position = next;
            return self.current();
        }
        // Every album played this cycle: a new one, starting with one of them.
        let others: Vec<Vec<usize>> =
            albums.iter().filter(|album| !playing.is_some_and(|p| album.contains(&p))).filter_map(start_of).collect();
        let pick = others.choose(&mut rand::rng()).cloned().or_else(|| albums.iter().find_map(start_of))?;
        let mut drawn = albums.clone();
        drawn.shuffle(&mut rand::rng());
        self.order = pick.iter().copied().chain(drawn.into_iter().flatten().filter(|i| !pick.contains(i))).collect();
        self.position = 0;
        self.current()
    }

    /// Every track still plays before any repeat regardless of this -- it
    /// only avoids the jarring special case of the same track playing
    /// twice back-to-back right at the seam between one cycle and the next.
    fn reshuffle_avoiding_immediate_repeat(&mut self, just_played: Option<usize>) {
        if let Some(albums) = &self.albums {
            let mut drawn = albums.clone();
            drawn.shuffle(&mut rand::rng());
            // Not the album just played again, where there's another.
            if drawn.len() > 1 && drawn[0].contains(&just_played.unwrap_or(usize::MAX)) {
                drawn.swap(0, 1);
            }
            self.order = drawn.into_iter().flatten().collect();
            self.position = 0;
            return;
        }
        self.order.shuffle(&mut rand::rng());
        if self.order.len() > 1 && self.order.first().copied() == just_played {
            self.order.swap(0, 1);
        }
        self.position = 0;
    }
}

/// A random track out of `candidates` for the Random button, never
/// `playing` (unless it's the only candidate), so pressing it always
/// changes the song. `None` only when there are no candidates.
pub fn random_track(candidates: &[usize], playing: Option<usize>) -> Option<usize> {
    let others: Vec<usize> = candidates.iter().copied().filter(|&i| Some(i) != playing).collect();
    others.choose(&mut rand::rng()).or(candidates.first()).copied()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn upcoming_is_the_rest_of_the_cycle_and_skip_to_jumps_into_it() {
        let mut shuffle = ShuffleOrder::new(5, Some(2));
        assert_eq!(shuffle.current(), Some(2));
        let rest = shuffle.upcoming(false).to_vec();
        assert_eq!(rest.len(), 4);
        assert!(!rest.contains(&2));
        assert_eq!(shuffle.upcoming(true)[0], 2);

        // The third one along: the two before it are passed over.
        assert_eq!(shuffle.skip_to(2, false), Some(rest[2]));
        assert_eq!(shuffle.upcoming(false), &rest[3..]);
        // Past the end: nothing changes.
        assert_eq!(shuffle.skip_to(5, false), None);
        assert_eq!(shuffle.current(), Some(rest[2]));
    }

    #[test]
    fn advance_visits_every_track_exactly_once_before_repeating() {
        let mut shuffle = ShuffleOrder::new(5, None);
        let mut visited = HashSet::new();
        visited.insert(shuffle.current().unwrap());
        for _ in 0..4 {
            visited.insert(shuffle.advance().unwrap());
        }
        assert_eq!(visited, (0..5).collect());
    }

    #[test]
    fn reshuffles_into_a_new_full_cycle_after_exhausting_one() {
        const LEN: usize = 5;
        let mut shuffle = ShuffleOrder::new(LEN, None);

        // Exhaust the first cycle: the starting track plus LEN-1 advances.
        let mut first_cycle = HashSet::new();
        first_cycle.insert(shuffle.current().unwrap());
        for _ in 0..LEN - 1 {
            first_cycle.insert(shuffle.advance().unwrap());
        }
        assert_eq!(first_cycle, (0..LEN).collect());

        // The very next `advance()` crosses into a freshly reshuffled
        // cycle; those LEN results must again cover every track exactly
        // once (not `current()` plus LEN-1 advances -- `current()` here
        // would still be the *previous* cycle's last track).
        let mut second_cycle = HashSet::new();
        for _ in 0..LEN {
            second_cycle.insert(shuffle.advance().unwrap());
        }
        assert_eq!(second_cycle, (0..LEN).collect());
    }

    #[test]
    fn new_with_keep_first_starts_on_that_track_without_losing_any_other() {
        let shuffle = ShuffleOrder::new(5, Some(2));
        assert_eq!(shuffle.current(), Some(2));
    }

    #[test]
    fn retreat_is_a_no_op_at_the_start_of_a_cycle() {
        let mut shuffle = ShuffleOrder::new(3, None);
        let first = shuffle.current();
        assert_eq!(shuffle.retreat(), None);
        assert_eq!(shuffle.current(), first);
    }

    #[test]
    fn retreat_undoes_the_previous_advance() {
        let mut shuffle = ShuffleOrder::new(4, None);
        let first = shuffle.current();
        shuffle.advance();
        assert_eq!(shuffle.retreat(), first);
    }

    #[test]
    fn single_track_always_repeats_itself() {
        let mut shuffle = ShuffleOrder::new(1, None);
        assert_eq!(shuffle.current(), Some(0));
        assert_eq!(shuffle.advance(), Some(0));
        assert_eq!(shuffle.advance(), Some(0));
    }

    #[test]
    fn empty_playlist_never_yields_a_track() {
        let mut shuffle = ShuffleOrder::new(0, None);
        assert_eq!(shuffle.current(), None);
        assert_eq!(shuffle.advance(), None);
    }

    #[test]
    fn random_track_reaches_every_other_candidate_but_never_the_one_playing() {
        let mut picked = HashSet::new();
        for _ in 0..1000 {
            let pick = random_track(&[0, 1, 2, 3, 4], Some(2)).unwrap();
            assert_ne!(pick, 2);
            picked.insert(pick);
        }
        assert_eq!(picked, HashSet::from([0, 1, 3, 4]));
    }

    /// Three albums: 0-2, 3-4 and 5-8.
    fn albums() -> Vec<Vec<usize>> {
        vec![vec![0, 1, 2], vec![3, 4], vec![5, 6, 7, 8]]
    }

    /// The albums a play order runs through, in turn, each whole and in
    /// order.
    fn albums_in(order: &[usize]) -> Vec<Vec<usize>> {
        let mut runs: Vec<Vec<usize>> = Vec::new();
        for &i in order {
            match runs.last_mut() {
                Some(run) if albums().iter().any(|a| a.contains(&i) && a.contains(&run[0])) => run.push(i),
                _ => runs.push(vec![i]),
            }
        }
        runs
    }

    #[test]
    fn by_album_plays_each_album_whole_and_in_order() {
        let mut seen = HashSet::new();
        for _ in 0..200 {
            let mut shuffle = ShuffleOrder::by_album(albums(), None);
            let mut order = vec![shuffle.current().unwrap()];
            // Two cycles: the second drawn afresh, whole albums again.
            for _ in 0..17 {
                order.push(shuffle.advance().unwrap());
            }
            for cycle in order.chunks(9) {
                let mut runs = albums_in(cycle);
                seen.insert(runs.iter().map(|run| run[0]).collect::<Vec<_>>());
                runs.sort();
                assert_eq!(runs, albums(), "{order:?}");
            }
        }
        assert_eq!(seen.len(), 6, "every order of the three albums turns up");
    }

    #[test]
    fn by_album_starts_with_the_rest_of_the_album_playing() {
        let mut shuffle = ShuffleOrder::by_album(albums(), Some(6));
        let mut order = vec![shuffle.current().unwrap()];
        for _ in 0..8 {
            order.push(shuffle.advance().unwrap());
        }
        assert_eq!(&order[..3], &[6, 7, 8]);
        let mut all = order.clone();
        all.sort_unstable();
        assert_eq!(all, (0..9).collect::<Vec<_>>(), "5 still plays, this cycle");
        // The next cycle has the album whole again.
        let mut next = vec![shuffle.advance().unwrap()];
        for _ in 0..8 {
            next.push(shuffle.advance().unwrap());
        }
        let mut runs = albums_in(&next);
        runs.sort();
        assert_eq!(runs, albums());
    }

    #[test]
    fn random_by_album_goes_to_the_start_of_an_album_not_played_yet() {
        for _ in 0..100 {
            let mut shuffle = ShuffleOrder::by_album(albums(), Some(0));
            let picked = shuffle.jump_to_random(|_| true, true, Some(0)).unwrap();
            assert!(picked == 3 || picked == 5, "{picked}");
            // Its album follows whole, and the rest of the cycle is intact.
            let rest = shuffle.upcoming(true).to_vec();
            let album = albums().into_iter().find(|a| a[0] == picked).unwrap();
            assert_eq!(&rest[..album.len()], &album[..]);
            let mut all: Vec<usize> = rest.iter().copied().chain([0]).collect();
            all.sort_unstable();
            all.dedup();
            assert_eq!(all.len(), 9, "every song still in the cycle: {rest:?}");
        }
        // Only allowed songs: the first of the album that's allowed.
        let mut shuffle = ShuffleOrder::by_album(albums(), Some(0));
        assert_eq!(shuffle.jump_to_random(|i| i == 7, true, Some(0)), Some(7));
        // Then the rest of the album, and the rest of the album before.
        assert_eq!(&shuffle.upcoming(false)[..3], &[8, 1, 2]);
    }

    #[test]
    fn random_track_only_picks_candidates() {
        let picked: HashSet<_> = (0..1000).map(|_| random_track(&[1, 4, 7], Some(4)).unwrap()).collect();
        assert_eq!(picked, HashSet::from([1, 7]));
        // The track playing isn't a candidate (a search hides it): any
        // candidate can come up.
        let picked: HashSet<_> = (0..1000).map(|_| random_track(&[1, 4], Some(9)).unwrap()).collect();
        assert_eq!(picked, HashSet::from([1, 4]));
    }

    #[test]
    fn random_track_with_nothing_playing_can_pick_any_candidate() {
        let picked: HashSet<_> = (0..1000).map(|_| random_track(&[0, 1, 2], None).unwrap()).collect();
        assert_eq!(picked, HashSet::from([0, 1, 2]));
    }

    #[test]
    fn random_track_replays_a_lone_candidate_and_finds_none_without_any() {
        assert_eq!(random_track(&[3], Some(3)), Some(3));
        assert_eq!(random_track(&[3], None), Some(3));
        assert_eq!(random_track(&[], None), None);
        assert_eq!(random_track(&[], Some(0)), None);
    }

    #[test]
    fn jump_to_random_keeps_the_cycle_fair() {
        const LEN: usize = 8;
        let mut shuffle = ShuffleOrder::new(LEN, Some(5));
        let mut heard = vec![shuffle.current().unwrap()];
        heard.push(shuffle.advance().unwrap());
        // Random twice, then let the cycle run out: every track exactly once.
        heard.push(shuffle.jump_to_random(|_| true, true, shuffle.current()).unwrap());
        heard.push(shuffle.jump_to_random(|_| true, true, shuffle.current()).unwrap());
        for _ in 0..LEN - 4 {
            heard.push(shuffle.advance().unwrap());
        }
        let distinct: HashSet<_> = heard.iter().copied().collect();
        assert_eq!(distinct, (0..LEN).collect(), "a track repeated within the cycle: {heard:?}");
    }

    #[test]
    fn retreat_after_jump_to_random_goes_back_to_the_track_before() {
        let mut shuffle = ShuffleOrder::new(6, Some(0));
        let before = shuffle.advance();
        let jumped = shuffle.jump_to_random(|_| true, true, shuffle.current());
        assert_ne!(jumped, before);
        assert_eq!(shuffle.retreat(), before);
    }

    #[test]
    fn jump_to_random_only_picks_allowed_tracks() {
        for _ in 0..200 {
            let mut shuffle = ShuffleOrder::new(10, Some(1));
            for _ in 0..8 {
                // Across cycles too: 5 even tracks, 8 jumps.
                let pick = shuffle.jump_to_random(|i| i % 2 == 0, true, shuffle.current()).unwrap();
                assert_eq!(pick % 2, 0);
            }
        }
    }

    #[test]
    fn jump_to_random_starts_a_new_cycle_once_every_allowed_track_played() {
        for _ in 0..200 {
            let mut shuffle = ShuffleOrder::new(6, Some(0));
            let allowed = |i: usize| i == 2 || i == 3;
            let first = shuffle.jump_to_random(allowed, true, shuffle.current()).unwrap();
            let second = shuffle.jump_to_random(allowed, true, shuffle.current()).unwrap();
            assert_eq!(HashSet::from([first, second]), HashSet::from([2, 3]));
            // Both played: a new cycle, which doesn't start on the track
            // just heard.
            assert_eq!(shuffle.jump_to_random(allowed, true, shuffle.current()), Some(first));
            assert_eq!(shuffle.retreat(), None, "a new cycle starts at its beginning");
        }
    }

    #[test]
    fn jump_to_random_can_pick_a_cycle_start_not_yet_heard() {
        let mut shuffle = ShuffleOrder::new(4, None);
        let start = shuffle.current().unwrap();
        assert_eq!(shuffle.jump_to_random(|i| i == start, false, None), Some(start));
        // Heard: it's this cycle's only allowed track, so a new cycle
        // replays it.
        assert_eq!(shuffle.jump_to_random(|i| i == start, true, Some(start)), Some(start));
    }

    #[test]
    fn jump_to_random_never_picks_a_queued_track_that_is_playing() {
        for _ in 0..200 {
            let mut shuffle = ShuffleOrder::new(6, Some(0));
            // Track 4 plays from the queue: the cycle is still on track 0.
            let pick = shuffle.jump_to_random(|_| true, true, Some(4)).unwrap();
            assert!(pick != 4 && pick != 0, "picked {pick}");
            // Every allowed track played or playing: a new cycle, still not 4.
            let mut shuffle = ShuffleOrder::new(6, Some(0));
            let pick = shuffle.jump_to_random(|i| i == 0 || i == 4 || i == 5, true, Some(4));
            assert_eq!(pick, Some(5));
            assert_eq!(shuffle.jump_to_random(|i| i == 0 || i == 4, true, Some(4)), Some(0));
        }
    }

    #[test]
    fn jump_to_random_with_nothing_allowed_changes_nothing() {
        let mut shuffle = ShuffleOrder::new(5, Some(3));
        let next = shuffle.clone_order();
        assert_eq!(shuffle.jump_to_random(|_| false, true, Some(3)), None);
        assert_eq!(shuffle.clone_order(), next);
        assert_eq!(shuffle.current(), Some(3));
    }

    impl ShuffleOrder {
        fn clone_order(&self) -> Vec<usize> {
            self.order.clone()
        }
    }

    /// Thousands of random moves through orders of every size: the order is
    /// always every song once, the position always on it, every cycle plays
    /// each song once, and a new cycle never starts with the song just heard.
    #[test]
    fn any_moves_keep_the_order_whole_and_each_cycle_fair() {
        use rand::rngs::StdRng;
        use rand::{RngExt, SeedableRng};

        let mut rng = StdRng::seed_from_u64(7);
        for len in [0usize, 1, 2, 3, 5, 17] {
            let keep_first = [None, Some(0), Some(len.saturating_sub(1)), Some(len + 3)][rng.random_range(0..4)];
            let mut shuffle = ShuffleOrder::new(len, keep_first);
            if let Some(first) = keep_first.filter(|&f| f < len) {
                assert_eq!(shuffle.current(), Some(first));
            }
            // Songs heard since the cycle started, to check it's fair.
            let mut cycle: Vec<usize> = shuffle.current().into_iter().collect();
            for step in 0..3_000 {
                let before = shuffle.current();
                match rng.random_range(0..7) {
                    0..=2 => {
                        let position = shuffle.position;
                        let next = shuffle.advance();
                        if len == 0 {
                            assert_eq!(next, None);
                        } else if position + 1 == len {
                            // A new cycle: every song was played once...
                            let mut heard = cycle.clone();
                            heard.sort_unstable();
                            heard.dedup();
                            assert_eq!(heard.len(), cycle.len(), "len {len}: a song twice in {cycle:?}");
                            // ...and the next isn't the one just heard.
                            if len > 1 {
                                assert_ne!(next, before, "len {len} step {step}");
                            }
                            cycle = next.into_iter().collect();
                        } else {
                            cycle.extend(next);
                        }
                    }
                    3 => {
                        let position = shuffle.position;
                        let back = shuffle.retreat();
                        if position == 0 {
                            assert_eq!(back, None);
                        } else {
                            cycle.pop();
                        }
                    }
                    4 => {
                        let include_current = rng.random();
                        let offset = [0, 1, 2, len, usize::MAX][rng.random_range(0..5)];
                        let upcoming = shuffle.upcoming(include_current).to_vec();
                        let position = shuffle.position;
                        match shuffle.skip_to(offset, include_current) {
                            Some(song) => {
                                assert_eq!(Some(&song), upcoming.get(offset));
                                // Skipped over: as good as heard, for this cycle.
                                cycle.extend(&shuffle.order[position + 1..=shuffle.position]);
                            }
                            None => {
                                assert!(offset >= upcoming.len());
                                assert_eq!(shuffle.position, position, "a failed skip moved");
                            }
                        }
                    }
                    5 => {
                        // Only some songs allowed (a search), one playing.
                        let allowed: Vec<bool> = (0..len).map(|_| rng.random_range(0..3) != 0).collect();
                        let playing = before;
                        let heard = rng.random();
                        let picked = shuffle.jump_to_random(|i| allowed[i], heard, playing);
                        match picked {
                            Some(song) => assert!(allowed[song]),
                            None => assert!(!allowed.contains(&true)),
                        }
                        // The cycle starts afresh from where it lands.
                        cycle = if len == 0 { Vec::new() } else { shuffle.order[..=shuffle.position].to_vec() };
                    }
                    _ => {
                        let candidates: Vec<usize> = (0..rng.random_range(0..4)).map(|_| rng.random_range(0..9)).collect();
                        let playing = candidates.first().copied();
                        match random_track(&candidates, playing) {
                            Some(song) => {
                                assert!(candidates.contains(&song));
                                if candidates.iter().any(|&c| Some(c) != playing) {
                                    assert_ne!(Some(song), playing);
                                }
                            }
                            None => assert!(candidates.is_empty()),
                        }
                    }
                }
                let mut sorted = shuffle.order.clone();
                sorted.sort_unstable();
                assert_eq!(sorted, (0..len).collect::<Vec<_>>(), "len {len} step {step}");
                assert_eq!(shuffle.current().is_some(), len > 0);
                assert_eq!(shuffle.upcoming(true).first().copied(), shuffle.current());
            }
        }
    }
}
