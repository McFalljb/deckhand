//! The terminals of a core before this one, read back: first the picture that it left (`checkpoint`), and then what the holder has of
//! the output since.
//!
//! **One after the other, beside the loop:** first those that somebody has in front of them, and then as they last printed. Until its turn
//! has come one stands in `returns` and not in `children`: nobody asks for its output, whoever looks at its tab waits, and
//! [`Terminals::is_coming_back`] says why. It isn't empty.
//!
//! **No core dies twice over the same bytes.** Before a terminal is read back its file gets the name `<key>.tried`, or an empty one is
//! made, and it gets its own name again once all is read that a core before this one was sent. So whoever finds a `.tried` knows that a core
//! died over it: that terminal begins empty behind all of that, with the line that says how much is missing, and its next picture takes the
//! place of both. The next one is begun only after that, so a core that dies of something else costs one terminal its old screen, and no
//! other.

use std::{cell::RefCell, cmp::Reverse, collections::BTreeMap, rc::Rc};

use deckhand_holder_wire::{ChildKey, Instance, record::ChildRecord};

use super::{
    Terminals,
    checkpoint::{self, Back, Does, Kept, Made},
    child::{self, Child},
    look::Look,
    typing,
    vt::{Read, Vt},
};
use crate::engine::Cx;

/// A terminal that waits for its turn.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Returns {
    /// As the holder said it last.
    pub record: ChildRecord,
    holder: Instance,
    /// When its picture was written, in nanoseconds since 1970: about when it last printed much.
    last: i64,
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
        let sweeps = !leaves && self.holder().is_some_and(|holder| self.swept.get(&()) != Some(&holder));
        let first = |(key, it): &(&ChildKey, &Returns)| (!self.is_looked_at(**key), Reverse(it.last), it.record.age_ms, **key);
        let next = self.returns.iter().filter(|_| !leaves && !sweeps).min_by_key(first).map(|(key, _)| *key);
        (settles.is_some() || next.is_some() || sweeps || !self.litter.is_empty()).then_some(Job { settles, next, sweeps })
    }
    /// Whether the next turn has something to do for this.
    pub(super) fn brings_back(&self) -> bool {
        !self.arrived.is_empty() || self.next_job().is_some()
    }
    pub(super) fn check_returns(&self) {
        assert!(self.returns.iter().all(|(key, _)| self.children.get(key).is_none() && self.starts.get(key).is_none()), "one is there, or comes back");
        assert!(self.arrived.is_empty() || self.at_drive.is_empty(), "one after the other");
    }
}

/// A core before this one had its terminal, and this one hasn't.
pub(super) fn listed(cx: &mut Cx<'_>, key: ChildKey, record: &ChildRecord) {
    let holder = cx.model[Terminals].holder().expect("it is on its list");
    let last = cx.model[Terminals].returns.get(&key).map_or(i64::MIN, |it| it.last);
    cx.model[Terminals].returns.insert(key, Returns { record: record.clone(), holder, last });
}
/// Its file goes, if it can have one.
pub(super) fn is_let_go(terminals: &mut Terminals, key: ChildKey) {
    if terminals.returns.remove(&key).is_some() || terminals.children.get(&key).is_some_and(|child| child.kept.has_file) {
        terminals.litter.insert(key, ());
    }
}
pub(super) fn swept(cx: &mut Cx<'_>, left: BTreeMap<ChildKey, i64>) {
    if let Some(holder) = cx.model[Terminals].holder() {
        cx.model[Terminals].swept.insert((), holder);
    }
    for (key, written) in left {
        if let Some(it) = cx.model[Terminals].returns.change(&key) {
            it.last = written;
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
    its.litter.remove_each(|_, ()| true);
    its.tried.remove(&());
    checkpoint::begin(cx, litter, settles, does);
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
    let is_tried = matches!(made, Made::Tried);
    let back = if let Made::Back(back) = made { back } else { None };
    // (else its tab was closed meanwhile)
    let Some(Returns { record, .. }) = cx.model[Terminals].returns.remove(&key) else { return };
    let (size, look) = (record.size.expect("a terminal has one"), Look::now(cx.model));
    let new = || Back { vt: Vt::new(size, &look).expect("there is memory for an empty terminal"), offset: 0, has_last_line: false };
    let Back { mut vt, offset, has_last_line } = back.map_or_else(new, |back| *back);
    let kept = Kept { offset, has_file: true, is_due: is_tried, ..Kept::nothing(vt.size()) };
    if vt.size() != size {
        // (its program was told of it. For want of memory it stays as it was, and the program is told that: `size::stands`)
        let _ = vt.resize(size, Read::Again);
    }
    let says = vt.wear(&look);
    super::begins(cx, key, vt, offset, &record, None);
    // (what a core has died over isn't read again)
    let rest = if is_tried { record.output_base.max(record.told) } else { record.output_base };
    cx.model[Terminals].children.insert(key, Child::back(&record, rest, has_last_line, kept));
    cx.model[Terminals].screen_mut(key).expect("just there").answers(says);
    if cx.model[Terminals].holder().is_none() {
        super::stops_listening(cx, key);
    }
    typing::send(cx, key);
    child::asks_for_the_rest(cx, key);
    super::size::stands(cx, key, record.size);
    super::input_stands(cx, key, &record);
    super::tell_end(cx, key, &record);
}

#[cfg(test)]
mod tests;
