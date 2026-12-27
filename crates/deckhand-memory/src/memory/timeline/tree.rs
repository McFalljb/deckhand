//! Numbers only: which blocks a timeline has, which of them wait for a summary, and in which lines it is read. Each two entries from an even
//! number on are a block, each two of those blocks are one of twice the width, and so on: as soon as it is full.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// An entry, which is one wide, or a block. In order it goes by the width, and then by the place.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Span {
    pub width: u32,
    pub first: u32,
}
impl Span {
    pub fn entry(number: u32) -> Self {
        Self { width: 1, first: number }
    }
    pub fn last(self) -> u32 {
        self.first + (self.width - 1)
    }
    pub fn halves(self) -> [Self; 2] {
        let width = self.width / 2;
        [Self { width, ..self }, Self { width, first: self.first + width }]
    }
    pub fn is_in(self, length: u32) -> bool {
        self.width <= length && self.first <= length - self.width
    }
    /// All full blocks that it is in, the narrowest first.
    pub fn above(self, length: u32) -> impl Iterator<Item = Self> {
        let next = move |it: &Self| (it.width <= length / 2).then(|| Self { width: it.width * 2, first: it.first / 2 / it.width * 2 * it.width });
        std::iter::successors(next(&self), next).take_while(move |it| it.is_in(length))
    }
}

/// In which lines a timeline is read, the newest first: entry by entry, and what is older in wider and wider blocks. As in v1.
pub fn cover(length: u32) -> impl Iterator<Item = Span> {
    let (mut left, mut most) = (length, 1);
    std::iter::from_fn(move || {
        while left > 0 && most <= (length - left) / 4 {
            most *= 2;
        }
        let width = most.min(left.isolate_lowest_one());
        left -= width;
        (width > 0).then_some(Span { width, first: left })
    })
}

/// The blocks that have no summary: for each width from which one to before which, counted in blocks of that width. So there is one run for each
/// width as long as nobody sums anything up.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Waits(BTreeMap<u32, Vec<(u32, u32)>>);
impl Waits {
    /// The run that this place is in, or else where one would stand.
    fn find(runs: &[(u32, u32)], at: u32) -> Result<usize, usize> {
        let n = runs.partition_point(|(_, to)| *to <= at);
        if runs.get(n).is_some_and(|(from, _)| *from <= at) { Ok(n) } else { Err(n) }
    }
    pub fn has(&self, it: Span) -> bool {
        self.0.get(&it.width).is_some_and(|runs| Self::find(runs, it.first / it.width).is_ok())
    }
    /// The one that is summed up next, as in v1. Both its halves are ready: one that isn't would come before it.
    pub fn first(&self) -> Option<Span> {
        self.0.first_key_value().map(|(width, runs)| Span { width: *width, first: runs[0].0 * width })
    }
    pub fn count(&self) -> u32 {
        self.0.values().flatten().map(|(from, to)| to - from).sum()
    }
    pub fn add(&mut self, it: Span) {
        let (runs, at) = (self.0.entry(it.width).or_default(), it.first / it.width);
        let Err(n) = Self::find(runs, at) else { return };
        runs.insert(n, (at, at + 1));
        for n in [n + 1, n] {
            if n > 0 && runs.get(n).is_some_and(|(from, _)| *from == runs[n - 1].1) {
                runs[n - 1].1 = runs.remove(n).1;
            }
        }
    }
    pub fn take(&mut self, it: Span) {
        let Some(runs) = self.0.get_mut(&it.width) else { return };
        let at = it.first / it.width;
        let Ok(n) = Self::find(runs, at) else { return };
        let (from, to) = runs[n];
        runs.splice(n..=n, [(from, at), (at + 1, to)].into_iter().filter(|(from, to)| from < to));
        if runs.is_empty() {
            self.0.remove(&it.width);
        }
    }
    /// Each run is of blocks that are there, apart from the next one; and whatever a block that waits is in waits, too.
    pub fn check(&self, length: u32) {
        for (width, runs) in &self.0 {
            assert!(*width >= 2 && width.is_power_of_two() && !runs.is_empty(), "blocks {width} wide wait");
            assert!(runs.iter().all(|(from, to)| from < to && *to <= length / width) && runs.is_sorted_by(|one, next| one.1 < next.0), "{runs:?} of {length}, {width} wide");
            let full = if *width <= length / 2 { length / width / 2 } else { 0 };
            for (from, to) in runs.iter().map(|(from, to)| (from / 2, to.div_ceil(2).min(full))).filter(|(from, to)| from < to) {
                let above = self.0.get(&(width * 2)).map_or(&[][..], Vec::as_slice);
                assert!(Self::find(above, from).is_ok_and(|n| above[n].1 >= to), "a summary is made of a half that waits: {from} to {to}, {} wide", width * 2);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{collections::BTreeSet, ops::Range};

    use proptest::prelude::*;

    use super::*;

    /// What v1's own code reads and does next (`memory_tree_read_cover`, `memory_tree_next_nap`), by `tests/timelines/make.sh`: a length, the blocks
    /// that have a summary, the lines, and the first that waits.
    const V1: &str = include_str!("../../../tests/timelines/v1.txt");

    fn blocks(length: u32) -> BTreeSet<Span> {
        (0..length).flat_map(|n| Span::entry(n).above(length)).collect()
    }
    fn told(it: Span) -> String {
        format!("{}+{}", it.first, it.width)
    }

    #[test]
    fn the_tree_is_v1s() {
        let mut lengths = BTreeSet::new();
        for line in V1.lines() {
            let [length, ready, cover_is, next] = line.split('|').map(str::trim).collect::<Vec<_>>()[..] else { panic!("{line}") };
            let (length, ready) = (length.parse().unwrap(), ready.split_whitespace().collect::<BTreeSet<_>>());
            let mut waits = Waits::default();
            blocks(length).into_iter().filter(|it| !ready.contains(told(*it).as_str())).for_each(|it| waits.add(it));
            waits.check(length);
            let mut lines: Vec<_> = cover(length).map(told).collect();
            lines.reverse();
            assert_eq!(lines.join(" "), cover_is, "{length}");
            assert_eq!(waits.first().map_or("-".into(), told), next, "{length}, and {ready:?} are ready");
            lengths.insert(length);
        }
        assert!((0..=40).all(|length| lengths.contains(&length)) && lengths.len() > 55, "{}", lengths.len());
    }

    #[test]
    fn a_timeline_of_any_length_is_read_in_few_lines() {
        for length in (0..70).chain([146_000, 999_999, 1_000_000, u32::MAX]) {
            let lines: Vec<_> = cover(length).collect();
            assert!(lines.len() <= 100 && (length != 146_000 || lines.len() == 40), "{length}: {}", lines.len());
            let ends = lines.iter().fold(length, |before, it| {
                assert!(u64::from(it.first) + u64::from(it.width) == u64::from(before) && it.first.is_multiple_of(it.width) && it.width.is_power_of_two(), "{length}: {it:?}");
                it.first
            });
            assert_eq!(ends, 0);
        }
    }

    #[test]
    fn the_waiting_ranges_are_the_blocks_without_a_summary() {
        in_ranges_of(32, 0..34, 0..24);
    }
    #[test]
    #[ignore = "the same for long: more cases, of longer timelines and with more steps"]
    fn the_waiting_ranges_for_long() {
        in_ranges_of(256, 0..70, 0..80);
    }
    /// Against a plain set. One is taken only if it could be summed up, and what is opened opens all above.
    fn in_ranges_of(cases: u32, lengths: Range<u32>, steps: Range<usize>) {
        let steps = prop::collection::vec((any::<bool>(), any::<prop::sample::Index>()), steps);
        proptest!(ProptestConfig { failure_persistence: None, ..ProptestConfig::with_cases(cases) }, |(length in lengths, steps in steps)| {
            let all: Vec<_> = blocks(length).into_iter().collect();
            let (mut waits, mut set) = (Waits::default(), BTreeSet::new());
            for n in 0..length {
                // (as they fill up)
                for it in Span::entry(n).above(n + 1) {
                    prop_assert_eq!(it.last(), n);
                    waits.add(it);
                    set.insert(it);
                }
            }
            prop_assert!(waits.0.values().all(|runs| runs.len() == 1) && set == blocks(length));
            for (opens, at) in steps.into_iter().filter(|_| !all.is_empty()) {
                let it = *at.get(&all);
                if opens {
                    [it].into_iter().chain(it.above(length)).for_each(|it| { waits.add(it); set.insert(it); });
                } else if it.halves().iter().all(|half| !set.contains(half)) {
                    waits.take(it);
                    set.remove(&it);
                }
                waits.check(length);
                prop_assert!(all.iter().all(|it| waits.has(*it) == set.contains(it)));
                prop_assert_eq!((waits.first(), waits.count() as usize), (set.first().copied(), set.len()));
            }
        });
    }
}
