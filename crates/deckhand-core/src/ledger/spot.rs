//! Whether two places are one, or one is in the other: the one answer for whoever wants to be alone there.
//!
//! What is there goes by which thing it is, so a second name of a file is the same place. What isn't there yet goes by the folder that it
//! is to come into, and by its name as that disk compares names. **Where names beyond ASCII can't be told apart for sure they count as
//! one.** So this only ever says that somebody has to wait. What an undo covers, and what is forgotten, goes by the names that the disk
//! gave, exactly.

use std::{collections::BTreeMap, iter::successors};

use deckhand_protocol::error::Refusal;
use serde::{Deserialize, Serialize};

use crate::{
    engine::io::files::{Files, Id, Kind, Last},
    model::place::Place,
};

/// Which things a worker saw at some places, and at all folders above them. A place that isn't in it wasn't there, or nobody has looked.
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub(super) struct Known(BTreeMap<Place, Its>);
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Its {
    id: Id,
    /// Two names in it that differ only in their case are one.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    ignores_case: bool,
}
/// Nobody has looked.
pub(super) static UNSEEN: Known = Known(BTreeMap::new());

impl Known {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    /// `at` is a real place.
    pub fn look(&mut self, files: &mut dyn Files, at: &Place) -> Result<(), Refusal> {
        let mut next = Some(at.clone());
        while let Some(at) = next.filter(|at| !self.0.contains_key(at)) {
            if let Some(is) = files.at(&at, Last::Itself)?.is {
                let ignores_case = is.kind == Kind::Folder && files.ignores_case(&at)?;
                self.0.insert(at.clone(), Its { id: is.id, ignores_case });
            }
            next = at.folder();
        }
        Ok(())
    }
}

/// A place, and what is known of it: from the root on.
pub(super) struct Spot<'a>(Vec<Step<'a>>);
struct Step<'a> {
    name: &'a str,
    its: Option<&'a Its>,
}
impl<'a> Spot<'a> {
    pub fn new(at: &'a Place, known: &'a Known) -> Self {
        let names = at.path().iter().map(|name| name.to_str().expect("a place is text"));
        let above: Vec<_> = successors(Some(at.clone()), Place::folder).collect();
        Self(above.iter().rev().zip(names).map(|(at, name)| Step { name, its: known.0.get(at) }).collect())
    }
    pub fn overlaps(&self, other: &Self) -> bool {
        self.holds(other) || other.holds(self)
    }
    /// Whether the other is this, or in it.
    fn holds(&self, other: &Self) -> bool {
        (1..=other.0.len()).any(|steps| is_one(&self.0, &other.0[..steps]))
    }
}
fn is_one(one: &[Step<'_>], other: &[Step<'_>]) -> bool {
    let (Some((it, folder)), Some((its, there))) = (one.split_last(), other.split_last()) else { return one.is_empty() && other.is_empty() };
    if it.its.zip(its.its).is_some_and(|(it, its)| it.id == its.id) {
        return true;
    }
    // (a folder that isn't there yet will be as the nearest one above it that is)
    let ignores_case = || [folder, there].into_iter().filter_map(|folder| folder.iter().rev().find_map(|above| above.its)).any(|its| its.ignores_case);
    (it.name == its.name || can_be_one(it.name, its.name) && ignores_case()) && is_one(folder, there)
}
/// On a disk that ignores case. (Which letters beyond ASCII it takes for one, each kind of disk has its own tables for.)
fn can_be_one(name: &str, other: &str) -> bool {
    name.eq_ignore_ascii_case(other) || !name.is_ascii() && !other.is_ascii()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::testing::disk::Disk;

    /// Both ways round, and the same each time.
    fn is_one(disk: &Disk, one: &str, other: &str) -> bool {
        let seen = |path: &str| {
            let (at, mut known) = (Place::new(path).unwrap(), Known::default());
            known.look(&mut disk.files(), &at).unwrap();
            (at, known)
        };
        let (one, other) = (seen(one), seen(other));
        let (one, other) = (Spot::new(&one.0, &one.1), Spot::new(&other.0, &other.1));
        assert_eq!(one.overlaps(&other), other.overlaps(&one));
        one.overlaps(&other)
    }

    #[test]
    fn two_places_are_one_by_the_thing_or_by_the_name() {
        let disk = Disk::default();
        disk.put("/w/s/a", "a");
        disk.put("/w/t/b", "a");
        disk.name("/w/s/a", "/w/t/also");
        for ignores_case in [false, true] {
            if ignores_case {
                disk.ignores_case(true);
            }
            let is_one = |one: &str, other: &str| is_one(&disk, one, other);
            for (one, other) in [("/w/s", "/w/s/a"), ("/w/s/a", "/w/t/also"), ("/w/new", "/w/new"), ("/w/new", "/w/new/er/a"), ("/", "/w/t")] {
                assert!(is_one(one, other), "{one} {other}");
            }
            for (one, other) in [("/w/s", "/w/t"), ("/w/s/a", "/w/t/b"), ("/w/s/a", "/w/s/ab"), ("/w/new", "/w/new2"), ("/w/s/new", "/w/t/new"), ("/w/n\u{f6}", "/w/no")] {
                assert!(!is_one(one, other), "{one} {other}");
            }
            // By their case, there or not. What can't be told apart for sure is one, in the same folder.
            for (one, other) in [("/w/S/A", "/w/s/a"), ("/w/NEW", "/w/new"), ("/w/NEW/x", "/w/new"), ("/w/\u{d6}", "/w/\u{f6}"), ("/w/\u{e9}", "/w/e\u{301}")] {
                assert_eq!(is_one(one, other), ignores_case, "{one} {other}");
            }
            assert!(!is_one("/w/s/\u{d6}", "/w/t/\u{f6}"));
        }
    }

    /// Before anybody has looked, only the same words are the same place.
    #[test]
    fn unseen_a_place_is_its_path() {
        let place = |path: &str| Place::new(path).unwrap();
        let overlap = |one: &str, other: &str| Spot::new(&place(one), &UNSEEN).overlaps(&Spot::new(&place(other), &UNSEEN));
        assert!(overlap("/w/a", "/w/a/b") && overlap("/w", "/w") && overlap("/w/a", "/"));
        assert!(!overlap("/w/a", "/w/ab") && !overlap("/w/a", "/w/A") && !overlap("/w/a/x", "/w/b/x"));
    }
}
