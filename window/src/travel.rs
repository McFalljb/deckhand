//! Where the user was in the files, for Go back (⌃-) and Go forward (⌃⇧-): in this window's memory
//! only. A caret that moves a few lines is in the same spot; one that jumps, or another file, is a new
//! one. The files come in the order they were last looked at, for ⌘P.

use std::time::{Duration, Instant};

const SPOTS_MAX: usize = 100;
const RECENT_MAX: usize = 50;
/// Lines nearer than this are one spot.
const NEAR: usize = 10;
/// A file that does not open in this time never comes: from then on what the user does counts again.
const ARRIVES: Duration = Duration::from_secs(3);

#[derive(Clone, Debug, PartialEq)]
pub struct Spot {
    pub tab_id: u64,
    pub session: u64,
    pub path: String,
    /// It is in a Markdown tab, not an editor's.
    pub markdown: bool,
    /// From 1, as the column; 0: a preview, which has no caret.
    pub line: usize,
    pub column: usize,
}

impl Spot {
    fn is_near(&self, other: &Spot) -> bool {
        self.path == other.path && (self.line == 0 || other.line == 0 || self.line.abs_diff(other.line) < NEAR)
    }
}

#[derive(Default)]
pub struct Travel {
    spots: Vec<Spot>,
    /// where the user is, in `spots`
    at: usize,
    /// on the way there since: what is seen until then is only passed
    going: Option<Instant>,
    /// paths, the last first
    recent: Vec<String>,
}

impl Travel {
    /// The caret is here.
    pub fn note(&mut self, spot: Spot, now: Instant) {
        if let Some(since) = self.going {
            let arrived = self.spots.get(self.at).is_some_and(|to| to.is_near(&spot));
            if !arrived && now.duration_since(since) < ARRIVES {
                return;
            }
            self.going = None;
        }
        self.recent.retain(|path| *path != spot.path);
        self.recent.insert(0, spot.path.clone());
        self.recent.truncate(RECENT_MAX);
        match self.spots.get_mut(self.at) {
            Some(here) if here.is_near(&spot) => *here = spot,
            _ => {
                self.spots.truncate(self.at + 1);
                self.spots.push(spot);
                let old = self.spots.len().saturating_sub(SPOTS_MAX);
                self.spots.drain(..old);
                self.at = self.spots.len() - 1;
            }
        }
        debug_assert!(self.at < self.spots.len());
    }

    fn next(&self, back: bool) -> Option<usize> {
        if back { self.at.checked_sub(1) } else { Some(self.at + 1).filter(|at| *at < self.spots.len()) }
    }

    pub fn can_go(&self, back: bool) -> bool {
        self.next(back).is_some()
    }

    /// Goes one back, or forward: to there.
    pub fn go(&mut self, back: bool, now: Instant) -> Option<Spot> {
        self.at = self.next(back)?;
        self.going = Some(now);
        Some(self.spots[self.at].clone())
    }

    pub fn recent(&self) -> &[String] {
        &self.recent
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spot(path: &str, line: usize) -> Spot {
        Spot { tab_id: 1, session: 1, path: path.into(), markdown: false, line, column: 1 }
    }

    fn lines(travel: &mut Travel, back: bool, now: Instant) -> Vec<(String, usize)> {
        std::iter::from_fn(|| travel.go(back, now)).map(|s| (s.path, s.line)).collect()
    }

    #[test]
    fn a_jump_is_a_spot_and_a_step_is_none() {
        let (mut travel, now) = (Travel::default(), Instant::now());
        assert!(!travel.can_go(true) && !travel.can_go(false));
        for (path, line) in [("a", 1), ("a", 5), ("a", 100), ("b", 3), ("b", 4)] {
            travel.note(spot(path, line), now);
        }
        assert_eq!(lines(&mut travel, true, now), [("a".into(), 100), ("a".into(), 5)]);
        assert_eq!(lines(&mut travel, false, now), [("a".into(), 100), ("b".into(), 4)]);
        assert_eq!(travel.recent(), ["b", "a"]);
    }

    #[test]
    fn what_is_passed_on_the_way_is_no_spot() {
        let (mut travel, now) = (Travel::default(), Instant::now());
        for (path, line) in [("a", 100), ("b", 3)] {
            travel.note(spot(path, line), now);
        }
        assert_eq!(travel.go(true, now), Some(spot("a", 100)));
        travel.note(spot("b", 3), now); // the tab it leaves
        travel.note(spot("a", 1), now); // it opens at its top
        travel.note(spot("a", 100), now);
        assert!(travel.can_go(false) && !travel.can_go(true));
        // from here somewhere else: what was ahead is gone
        travel.note(spot("c", 1), now);
        assert!(!travel.can_go(false));
        // a file that is gone never opens
        travel.go(true, now);
        let later = now + ARRIVES;
        travel.note(spot("c", 1), later);
        assert_eq!(lines(&mut travel, true, later), [("a".into(), 100)]);
    }

    #[test]
    fn it_keeps_so_many() {
        let (mut travel, now) = (Travel::default(), Instant::now());
        for i in 0..300 {
            travel.note(spot(&format!("{i}"), 1), now);
        }
        assert_eq!((lines(&mut travel, true, now).len(), travel.recent().len()), (SPOTS_MAX - 1, RECENT_MAX));
    }
}
