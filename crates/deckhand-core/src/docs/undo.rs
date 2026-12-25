//! What was done to a document, and the batch that takes it back. Nothing in here knows a document.
//!
//! To take a batch back, its inverse is moved over everything that came after it. On its way it would get lost: type `a`,
//! delete it, and take the deletion back. The inverse of the first is to delete that `a`, finds it deleted, and does nothing
//! from then on, though the `a` is there again. So **a batch and the one that took it back count as if neither had been**,
//! and what others wrote in between is moved to where it would be without them. That is done only where it comes to exactly
//! what was done then, and only as long as it takes no more than `STEPS_MAX`. Else both count like any other batch. So the
//! batches that are left always lead from the old text to the new one.
//!
//! What it can't do: several people type at the very same place, and the only letter that told the order of their texts is
//! taken back. Then a text that was deleted and brought back there can stay when the rest is undone. Nobody else's is touched.

use std::sync::Arc;

use deckhand_protocol::{caller::Caller, id::TabId, number::Serial};

use super::edit::{Edit, do_the_same, joined, transform, transform_both};

/// What made one revision of a text.
#[derive(Debug, Clone, PartialEq)]
pub struct Batch {
    pub by: Serial,
    /// Of the text before it.
    pub edits: Arc<[Edit]>,
    /// Its inverse, of the text after it: one edit for each.
    pub back: Arc<[Edit]>,
    /// The revisions that it took back.
    pub undoes: Option<Revs>,
}

impl Batch {
    /// What it takes, about.
    pub fn bytes(&self) -> usize {
        self.edits.iter().chain(&*self.back).map(|edit| size_of::<Edit>() + edit.insert.len()).sum()
    }
}

/// Some revisions of one document, as runs of them.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Revs(Vec<(u64, u64)>);
impl Revs {
    pub fn one(rev: u64) -> Self {
        Self(vec![(rev, rev)])
    }
    /// A later one than all that are there.
    pub fn add(&mut self, rev: u64) {
        match self.0.last_mut() {
            Some((_, last)) if *last + 1 == rev => *last = rev,
            _ => self.0.push((rev, rev)),
        }
    }
    pub fn first(&self) -> u64 {
        self.0[0].0
    }
    fn has(&self, rev: u64) -> bool {
        self.0.iter().any(|(first, last)| (*first..=*last).contains(&rev))
    }
    fn count(&self) -> u64 {
        self.0.iter().map(|(first, last)| last - first + 1).sum()
    }
}

/// Whose undo something is: somebody's in one tab, whatever link or run of a client they had. So a page that is loaded again
/// can still take back what it wrote.
#[derive(Debug, Clone, PartialEq)]
pub struct Whose {
    pub caller: Caller,
    pub tab: Option<TabId>,
}
/// What is taken back in one step.
#[derive(Debug, Clone, PartialEq)]
pub struct Group {
    pub whose: Whose,
    pub by: Serial,
    /// The client's own number for it: its next edits belong to it, too.
    pub group: Option<Serial>,
    pub revs: Revs,
}
/// The last is the next to be taken back. It belongs to the document, with the groups of everybody in it.
pub type Stack = Arc<Vec<Arc<Group>>>;
/// Groups that can be undone, and as many that can be redone. The oldest goes.
pub const GROUPS_MAX: usize = 1000;

pub fn push(stack: &mut Stack, group: Group) {
    let stack = Arc::make_mut(stack);
    if stack.len() == GROUPS_MAX {
        stack.remove(0);
    }
    stack.push(Arc::new(group));
}
/// Adds an edit to the last group, if that is this client's and has this number. Whether it did.
pub fn goes_on(stack: &mut Stack, whose: &Whose, by: Serial, group: Serial, rev: u64) -> bool {
    let is_it = |last: &Arc<Group>| last.group == Some(group) && last.by == by && last.whose == *whose;
    if !stack.last().is_some_and(is_it) {
        return false;
    }
    let last = Arc::make_mut(stack).last_mut().expect("just seen");
    Arc::make_mut(last).revs.add(rev);
    true
}

/// How many batches are moved in all to count others out, for one undo: some 20 ms. A hundred undos before it that each went back
/// over 500 batches of somebody else need as many.
const STEPS_MAX: usize = 50_000;

/// A batch on a way from an old text to a newer one.
#[derive(Clone)]
struct Way {
    rev: u64,
    by: Serial,
    edits: Arc<[Edit]>,
    back: Arc<[Edit]>,
}

/// The batch that takes `which` back, for the text after all of `history`. That begins with the first of `which`, and has every
/// revision since. `by`: whoever takes it back. Their text comes before that of a higher serial, as always.
pub fn taken_back(history: &[(u64, &Batch)], which: &Revs, by: Serial) -> Vec<Edit> {
    let mut way: Vec<Way> = vec![];
    let mut steps = 0;
    for (rev, batch) in history {
        let as_if_neither = batch.undoes.as_ref().and_then(|undoes| {
            let from = way.iter().position(|it| undoes.has(it.rev))?;
            // (what stood between two texts and told their order can be taken back by now. Then it is one of the other two)
            [batch.by, Serial::from(0), Serial::MAX].into_iter().find_map(|by| {
                steps += way.len() - from;
                let (others, back) = if steps > STEPS_MAX { None } else { without(&way[from..], undoes, by) }?;
                do_the_same(&back, &batch.edits).then_some((from, others))
            })
        });
        match as_if_neither {
            Some((from, others)) => {
                way.truncate(from);
                way.extend(others);
            }
            None => way.push(Way { rev: *rev, by: batch.by, edits: batch.edits.clone(), back: batch.back.clone() }),
        }
    }
    let (_, back) = without(&way, which, by).expect("whatever can be taken back wasn't yet, so it is on the way");
    back
}

/// The same way without `which`, and the batch that leads from the end of this one to the end of that. `None`: not all of
/// them are on it.
fn without(way: &[Way], which: &Revs, by: Serial) -> Option<(Vec<Way>, Vec<Edit>)> {
    let (mut others, mut out, mut found) = (vec![], vec![], 0);
    for it in way {
        if which.has(it.rev) {
            out = joined(&it.back, &out);
            found += 1;
        } else if out.is_empty() {
            others.push(it.clone());
        } else {
            let first = by < it.by;
            let (edits, back) = transform_both(&it.edits, &it.back, &out, !first);
            out = transform(&out, &it.edits, first);
            others.push(Way { edits: edits.into(), back: back.into(), ..*it });
        }
    }
    (found == which.count()).then_some((others, out))
}
