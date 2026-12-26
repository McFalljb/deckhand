//! `memory-timelines.db`: a diary for each project, for Atlas and for Chats. Every two entries have a block with their summary, every
//! two of those blocks one of twice the width, and so on. A block without a summary still waits for one.

use std::collections::BTreeMap;
use std::path::Path;

use super::database::Database;
use super::fields::At;
use super::{Found, Unread, here};

pub const FILE: &str = "memory-timelines.db";

/// By whose it is: `atlas`, or the real path of a folder, which may not be a project any more.
pub type Timelines = BTreeMap<String, Timeline>;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Timeline {
    /// By number, from 0 on without a gap.
    pub entries: BTreeMap<i64, Written>,
    /// By the number of the first entry and how many there are.
    pub blocks: BTreeMap<(i64, i64), Block>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Written {
    /// In seconds since 1970.
    pub at: i64,
    /// `user`, `atlas`, `job:<id>` or an agent.
    pub actor: String,
    pub source: String,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Block {
    /// How often it was written anew.
    pub revision: i64,
    /// `None`: it waits for one.
    pub summary: Option<String>,
}

pub fn read(data: &Path, scratch: &Path) -> Found<Timelines> {
    here(|at| {
        let database = Database::of(&data.join(FILE), scratch)?;
        let mut found = Timelines::new();
        for (scope, number, seconds, actor, source, text) in database.rows::<(String, _, _, _, _, _)>("entries", "scope, seq, at, actor, source, text", at) {
            found.entry(scope).or_default().entries.insert(number, Written { at: seconds, actor, source, text });
        }
        for (scope, first, width, revision, summary) in database.rows::<(String, _, _, _, _)>("blocks", "scope, lo, width, rev, summary", at) {
            found.entry(scope).or_default().blocks.insert((first, width), Block { revision, summary });
        }
        database.check(at);
        for (scope, timeline) in &found {
            at.within(scope, |at| timeline.check(at));
        }
        Ok(found)
    })
}

impl Timeline {
    /// v1 can tell that a timeline is whole (`memory_tree_check`). This says what it lacks.
    fn check(&self, at: &mut At) {
        let all = self.entries.last_key_value().map_or(0, |(last, _)| last.saturating_add(1).max(0));
        if self.entries.keys().any(|number| *number < 0) || self.blocks.values().any(|block| block.revision < 0) {
            at.lose("there is a number below 0 in it");
        }
        let widths = (0..63).map(|power| 1_i64 << power).take_while(|width| *width <= all);
        let places = widths.flat_map(|width| (0..=all - width).step_by(width as usize).map(move |first| (first, width)));
        let is_there = |(first, width): &(i64, i64)| if *width == 1 { self.entries.contains_key(first) } else { self.blocks.contains_key(&(*first, *width)) };
        // (a last number that is damaged can be any)
        const NAMED: usize = 100;
        for (count, (first, width)) in places.filter(|place| !is_there(place)).take(NAMED + 1).enumerate() {
            match width {
                _ if count == NAMED => at.lose("more than that is missing"),
                1 => at.lose(format_args!("entry {first} is missing")),
                _ => at.lose(format_args!("the block {first}+{width} is missing")),
            }
        }
        for ((first, width), block) in &self.blocks {
            let half = width / 2;
            let waits = |first: i64| self.blocks.get(&(first, half)).is_some_and(|half| half.summary.is_none());
            if *width < 2 || width.count_ones() != 1 || first % width != 0 || *first < 0 || *first > all - width {
                at.lose(format_args!("the block {first}+{width} is of entries that aren't there"));
            } else if block.summary.is_some() && (waits(*first) || waits(first + half)) {
                at.lose(format_args!("the block {first}+{width} has a summary, and a half of it still waits for one"));
            }
        }
    }
}

impl Unread for Timelines {}
