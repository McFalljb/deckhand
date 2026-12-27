//! The terminals of a core before this one, read back: first the picture that it left (`checkpoint`), and then what the holder has of
//! the output since.
//!
//! **One after the other, beside the loop:** first those that somebody has in front of them, and then as they last printed. Until its turn
//! has come one stands in `returns` and not in `children`: nobody asks for its output. Also after that whoever looks at its tab waits until
//! all is read that a core before this one was sent, and [`Terminals::is_coming_back`] says why. It isn't empty.
//!
//! **Without a link to the holder** only those come back whose picture has all of that. One that lacks some goes back to the others that wait,
//! its file gets its own name again, and it begins anew with the next link: nothing of it is read meanwhile, so no core can die over it.
//!
//! **No core dies twice over the same bytes.** Before a terminal is read back its file gets the name `<key>.tried`, or an empty one is
//! made, and it gets its own name again once all is read that a core before this one was sent. So whoever finds a `.tried` knows that a core
//! died over it. Where neither can be done (a full disk, a folder that can't be written to) a core that dies would leave no word, so there
//! nothing is read again either. Such a terminal begins empty behind all of that, with the line that says how much is missing, and its next
//! picture takes the place of both. The next one is begun only after that, so a core that dies of something else costs one terminal its old
//! screen, and no other.

use std::{cell::RefCell, cmp::Reverse, collections::BTreeMap, rc::Rc};

use deckhand_holder_wire::{ChildKey, Instance, record::ChildRecord};

use super::{
    Terminals,
    checkpoint::{self, Back, Does, Kept, Made},
    child::{self, Child},
    look::Look,
    vt::{Read, Vt},
};
use crate::engine::Cx;

/// A terminal that waits for its turn.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Returns {
    /// As the holder said it last.
    pub record: ChildRecord,
    holder: Instance,
    /// The latest that is known of its output, in nanoseconds since 1970: its picture was written then, or it was only started. (The holder
    /// doesn't say when one last printed. So one that is old, has printed little since its picture, and did that just now, comes too late.)
    last: i64,
    /// Its picture lacks some of what a core was sent, or there is none, and only the holder has that.
    needs_link: bool,
}
struct Job {
    settles: Option<(ChildKey, bool)>,
    /// This one is read back, if nothing is swept.
    next: Option<ChildKey>,
    sweeps: bool,
}
/// What a worker has read back. Only news puts a screen in its place, and a job's end is none: so it lies here until `places`.
#[derive(Debug, Clone)]
pub(super) struct Arrived(ChildKey, Rc<RefCell<Option<Made>>>);
impl PartialEq for Arrived {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.1, &other.1)
    }
}
impl std::fmt::Debug for Made {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("what came of it")
    }
}

impl Terminals {
    pub(super) fn is_reading_back(&self) -> bool {
        !self.returns.is_empty() || !self.tried.is_empty() || !self.arrived.is_empty()
    }
    /// What a worker has to do for all this now. `None`: nothing, or one is at it.
    fn next_job(&self) -> Option<Job> {
        if !self.at_drive.is_empty() || !self.arrived.is_empty() {
            return None;
        }
        let leaves = !self.leaves_by.is_empty();
        let has_read_all = |child| self.children.get(&child).is_none_or(|it| self.read(child) >= it.told());
        let settles = self.tried.get(&()).copied();
        if settles.is_some_and(|(child, _)| !leaves && !has_read_all(child)) {
            return None;
        }
        let is_linked = self.holder().is_some();
        let sweeps = !leaves && is_linked && !self.sweeps.is_empty();
        let first = |(key, it): &(&ChildKey, &Returns)| (!self.is_looked_at(**key), Reverse(it.last), **key);
        let next = self.returns.iter().filter(|(_, it)| !leaves && !sweeps && (is_linked || !it.needs_link)).min_by_key(first).map(|(key, _)| *key);
        (settles.is_some() || next.is_some() || sweeps || !self.litter.is_empty()).then_some(Job { settles, next, sweeps })
    }
    /// Whether the next turn has something to do for this.
    pub(super) fn brings_back(&self) -> bool {
        !self.arrived.is_empty() || self.next_job().is_some()
    }
    pub(super) fn check_returns(&self) {
        assert!(self.returns.iter().all(|(key, _)| self.children.get(key).is_none() && self.starts.get(key).is_none()), "one is there, or comes back");
        assert!(self.arrived.is_empty() || self.at_drive.is_empty(), "one after the other");
        let is_told_of = |key: &ChildKey| self.tried.get(&()).is_some_and(|(tried, _)| tried == key);
        assert!(!self.leaves_by.is_empty() || self.children.iter().all(|(key, _)| !self.is_coming_back(*key) || is_told_of(key)), "it is read again, and the drive doesn't say so");
    }
}

/// A core before this one had its terminal, and this one hasn't.
pub(super) fn listed(cx: &mut Cx<'_>, key: ChildKey, record: &ChildRecord) {
    let holder = cx.model[Terminals].holder().expect("it is on its list");
    let started = cx.now().wall.ms().saturating_sub_unsigned(record.age_ms).saturating_mul(1_000_000);
    let last = cx.model[Terminals].returns.get(&key).map_or(started, |it| it.last.max(started));
    cx.model[Terminals].returns.insert(key, Returns { record: record.clone(), holder, last, needs_link: false });
}
/// The link to the holder goes. One that still lacks what only the holder has begins anew with the next one.
pub(super) fn loses_its_link(cx: &mut Cx<'_>) {
    let its = &mut cx.model[Terminals];
    let (Some(holder), Some((key, _))) = (its.holder(), its.tried.get(&()).copied()) else { return };
    // (what has come and waits is still read)
    let Some(record) = its.children.get(&key).filter(|it| its.has(key) < it.told()).map(|it| it.record.clone()) else { return };
    its.children.remove(&key);
    its.typed.remove(&key);
    its.screens.remove(&key);
    its.waits.remove(&key);
    its.returns.insert(key, Returns { record, holder, last: i64::MIN, needs_link: true });
}
/// Its file goes, if it can have one.
pub(super) fn is_let_go(terminals: &mut Terminals, key: ChildKey) {
    if terminals.returns.remove(&key).is_some() || terminals.children.get(&key).is_some_and(|child| child.kept.has_file) {
        terminals.litter.insert(key, ());
    }
}
pub(super) fn swept(cx: &mut Cx<'_>, left: BTreeMap<ChildKey, i64>) {
    for (key, written) in left {
        if let Some(it) = cx.model[Terminals].returns.change(&key) {
            it.last = it.last.max(written);
        }
    }
}
/// The next job begins, if there is one and nobody is at the drive.
pub(super) fn begins_next(cx: &mut Cx<'_>) {
    let Some(Job { settles, next, sweeps }) = cx.model[Terminals].next_job() else { return };
    let look = Look::now(cx.model);
    let its = &mut cx.model[Terminals];
    let does = match next.and_then(|key| Some((key, its.returns.get(&key)?))) {
        _ if sweeps => Does::Sweeps(its.children.iter().map(|(key, _)| *key).chain(its.returns.iter().map(|(key, _)| *key)).collect()),
        Some((child, it)) => Does::ReadBack { child, holder: it.holder, told: it.record.told, look: Box::new(look) },
        None => Does::Nothing,
    };
    let litter: Vec<_> = its.litter.iter().map(|(key, ())| *key).collect();
    if checkpoint::begin(cx, litter, settles, does) {
        let its = &mut cx.model[Terminals];
        its.litter.remove_each(|_, ()| true);
        its.tried.remove(&());
        if sweeps {
            its.sweeps.remove(&());
        }
    }
}
pub(super) fn comes(cx: &mut Cx<'_>, child: ChildKey, made: Made) {
    cx.model[Terminals].arrived.insert((), Arrived(child, Rc::new(RefCell::new(Some(made)))));
}
/// This core ends in order, so it has died over nothing: a file that is set aside gets its name again, and the next core reads it anew.
pub(super) fn ends(cx: &mut Cx<'_>) {
    if let Some(Arrived(child, made)) = cx.model[Terminals].arrived.remove(&()) {
        is_set_aside(cx, child, made.borrow().as_ref().expect("only `places` takes it"));
    }
    begins_next(cx);
}
fn is_set_aside(cx: &mut Cx<'_>, child: ChildKey, made: &Made) {
    // (one that a core has died over stays so until there is another picture)
    if let Made::Back(back) = made {
        cx.model[Terminals].tried.insert((), (child, back.is_some()));
    }
}
/// What a worker has read back gets its place, and what the holder has since then is asked for.
pub(super) fn places(cx: &mut Cx<'_>) {
    let Some(Arrived(key, made)) = cx.model[Terminals].arrived.remove(&()) else { return };
    let made = made.take().expect("only this takes it");
    is_set_aside(cx, key, &made);
    let not_again = matches!(made, Made::NotAgain);
    let back = if let Made::Back(back) = made { back } else { None };
    let is_linked = cx.model[Terminals].holder().is_some();
    // (else its tab was closed meanwhile)
    let Some(it) = cx.model[Terminals].returns.change(&key) else { return };
    // (what a core has died over isn't read again)
    let rest = if not_again { it.record.output_base.max(it.record.told) } else { it.record.output_base };
    if !is_linked && back.as_ref().map_or(0, |back| back.offset).max(rest) < it.record.told {
        it.needs_link = true;
        return;
    }
    let Returns { record, .. } = cx.model[Terminals].returns.remove(&key).expect("just there");
    let (size, look) = (record.size.expect("a terminal has one"), Look::now(cx.model));
    let new = || Back { vt: Vt::new(size, &look).expect("there is memory for an empty terminal"), offset: 0, has_last_line: false };
    let Back { mut vt, offset, has_last_line } = back.map_or_else(new, |back| *back);
    let kept = Kept { offset, has_file: true, is_due: not_again, ..Kept::nothing(vt.size()) };
    if vt.size() != size {
        // (its program was told of it. For want of memory it stays as it was, and the program is told that: `size::stands`)
        let _ = vt.resize(size, Read::Again);
    }
    let says = vt.wear(&look);
    super::begins(cx, key, vt, offset, &record, None);
    cx.model[Terminals].children.insert(key, Child::back(&record, rest, has_last_line, kept));
    cx.model[Terminals].screen_mut(key).expect("just there").answers(says);
    child::asks_for_the_rest(cx, key);
    if is_linked {
        super::size::stands(cx, key, record.size);
        super::input_stands(cx, key, &record);
    } else {
        super::stops_listening(cx, key);
    }
    super::tell_end(cx, key, &record);
}

#[cfg(test)]
mod tests;
