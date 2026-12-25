//! What is still in effect, and how it goes back.

use std::collections::{BTreeMap, BTreeSet};

use deckhand_protocol::{
    authority::{Is, Target},
    command::library::{LedgerKind, LedgerUndo, UndoChange, UndoConflict, UndoReply, UndoSince, UndoWhat},
    error::{ErrorCode, Refusal},
    id::ChangeId,
    json::Typed,
    policy::Reach,
    text::{Line, Wall},
};
use jiff::Timestamp;

use super::{
    Ledger, News, Piece, Row, Stands,
    change::{again, begin, forget_kept, isnt_over},
    image::Image,
    work::{Moves, Text, To, Todo, kept_at, left_at},
};
use crate::{
    engine::{Cx, Handle, On, Outcome, Step, on},
    model::{Model, place::Words},
    views::See,
};

/// Which part of which change.
pub(super) type Part = (ChangeId, u32);
/// The parts that nothing later covers, so that what they left is what should be there now. An undo takes away what it undid, and whatever
/// that had covered shows again.
pub(super) fn in_effect(model: &Model) -> BTreeSet<Part> {
    let changes = &model.ledger.changes;
    let (mut top, mut covered) = (BTreeSet::new(), BTreeMap::<_, Vec<_>>::new());
    for (id, row) in changes.iter().filter(|(_, row)| !row.is_under_way()) {
        let is_covered = |(id, n): &Part| changes.get(id).is_some_and(|other| row.parts.iter().any(|part| part.covers(&other.parts[*n as usize])));
        let under: Vec<_> = top.extract_if(.., |other: &Part| row.puts_back != Some(other.0) && is_covered(other)).collect();
        if let Some(of) = &row.undoes {
            top.extend(covered.remove(of).unwrap_or_default());
        }
        covered.insert(*id, under);
        top.extend((0..row.parts.len() as u32).map(|n| (*id, n)));
    }
    top.retain(|(id, _)| matches!(changes.get(id), Some(Row { stands: Stands::Done, .. })));
    top
}
/// Why this change can't be undone. What is on the disk only a worker can tell.
pub(super) fn why_not(model: &Model, id: ChangeId, in_effect: &BTreeSet<Part>) -> Option<Refusal> {
    let Some(row) = model.ledger.changes.get(&id) else { return Some(unknown(id)) };
    let is_covered = || (0..row.parts.len() as u32).any(|n| !in_effect.contains(&(id, n)));
    let is_choice = matches!(row.parts[..], [Piece::Choice { .. }]);
    let is_known = row.kept.is_some() && !row.parts.iter().all(|part| matches!(part, Piece::Whole { was, is, .. } if was == is));
    let (code, why) = match &row.stands {
        Stands::UnderWay { .. } => return None,
        Stands::Undone { .. } => (ErrorCode::AlreadyDone, "It is undone already."),
        Stands::Done if is_covered() => (ErrorCode::Stale, "The same was changed again since. Undo that first."),
        Stands::Done if !is_known && !is_choice && others(row).is_empty() => (ErrorCode::Gone, "What was there before isn't kept."),
        Stands::Done => return None,
    };
    Some(Refusal::new(code, why))
}
fn unknown(id: ChangeId) -> Refusal {
    Refusal::new(ErrorCode::NotFound, format!("There is no change {id}, or not any more."))
}

/// Undoes a change of files: a change like any other. `C` is its number.
pub fn undo(cx: &mut Cx<'_>, id: ChangeId) -> Result<On<ChangeId>, Refusal> {
    if let Some(why) = why_not(cx.model, id, &in_effect(cx.model)) {
        return Err(why);
    }
    let row = cx.model.ledger.changes.get(&id).expect("just looked").clone();
    if row.is_under_way() {
        return Err(isnt_over());
    }
    let folder = Ledger::folder(cx.model, row.kept.as_ref().ok_or_else(|| Refusal::new(ErrorCode::WrongKind, "This is undone by a command."))?);
    let kept = |n| kept_at(&folder, n, &row.parts[n as usize]);
    let back = |(n, part): (u32, &Piece)| match part.clone() {
        Piece::Whole { at, was, is, .. } => Todo::Whole { at, was: is, to: if was == Image::Nothing { To::Nothing } else { To::Kept(kept(n), was) } },
        Piece::Line { at, was, is, stood, .. } => Todo::Line { at, was: is, to: was.map(|was| Text::Kept(kept(n), was)), stood },
        Piece::Moved { from, to, id, kind, .. } => Todo::Move { from: to, is: Moves::Itself(id, kind), to: from },
        Piece::Choice { .. } => unreachable!("it has no folder"),
    };
    // (the last one first: each finds what it left)
    let todo = (0..).zip(&row.parts).map(back).collect::<Vec<_>>().into_iter().rev().collect();
    let mut tidies: Vec<_> = row.parts.iter().flat_map(Piece::folders).cloned().collect();
    tidies.sort();
    tidies.dedup();
    let undoing = Row {
        action: Line::new("undone").expect("a word"),
        why: None,
        by: cx.caller.clone(),
        at: cx.now().wall,
        stands: Stands::Done,
        parts: vec![],
        kept: None,
        undoes: Some(id),
        puts_back: None,
        outside: vec![],
        ..row
    };
    begin(cx, undoing, todo, tidies, true).map(|(_, on)| on)
}
/// What somebody else did to a file that this change had left there, as the last look saw it, if what it said then is kept.
pub(super) fn others(row: &Row) -> Vec<(u32, Image)> {
    let is_ours = |n: u32| row.kept.is_some() && matches!(row.parts[n as usize], Piece::Whole { is: Image::File(_), .. });
    row.outside.iter().filter(|(n, _)| is_ours(*n)).copied().collect()
}
/// Takes that back, and the change stays as it is.
fn put_back(cx: &mut Cx<'_>, id: ChangeId, row: Row) -> Result<On<ChangeId>, Refusal> {
    let folder = Ledger::folder(cx.model, row.kept.as_ref().expect("it is kept"));
    let back = |(n, now): (u32, Image)| {
        let Piece::Whole { at, is, .. } = row.parts[n as usize].clone() else { unreachable!("it left a file") };
        Todo::Whole { at, was: now, to: To::Text(left_at(&folder, n), is.hash()) }
    };
    let todo = others(&row).into_iter().map(back).collect();
    let putting = Row {
        action: Line::new("put back").expect("two words"),
        why: None,
        by: cx.caller.clone(),
        at: cx.now().wall,
        stands: Stands::Done,
        parts: vec![],
        kept: None,
        undoes: None,
        puts_back: Some(id),
        outside: vec![],
        ..row
    };
    begin(cx, putting, todo, vec![], true).map(|(_, on)| on)
}
/// In the unit in which a change is done: what others had done in its places is a thing of the past.
pub(super) fn is_seen_to(model: &mut Model, by: ChangeId, row: &Row) {
    let changes = &mut model.ledger.changes;
    let ids: Vec<_> = changes.iter().filter(|(id, other)| **id != by && !other.outside.is_empty()).map(|(id, _)| *id).collect();
    for id in ids {
        let Some(mut other) = changes.get(&id).cloned() else { continue };
        let before = other.outside.len();
        other.outside.retain(|(n, _)| !row.parts.iter().any(|part| part.covers(&other.parts[*n as usize])));
        if other.outside.len() != before {
            changes.insert(id, other);
        }
    }
}
/// In the unit in which the undo is done.
pub(super) fn is_undone(cx: &mut Cx<'_>, id: ChangeId, by: Option<ChangeId>) {
    if let Some(row) = cx.model.ledger.changes.change(&id) {
        (row.stands, row.outside) = (Stands::Undone { by }, vec![]);
        forget_kept(cx, id);
        cx.tell(News::Undone { change: id, by });
    }
}
/// Something else is in the place of this part than an undo was to find there: they changed it, or once more, or it is as it should be again.
pub(super) fn differs(model: &mut Model, by: &Row, nth: u32, now: Image) {
    let Some(row) = by.undoes.or(by.puts_back).and_then(|of| model.ledger.changes.change(&of)) else { return };
    let n = if by.undoes.is_some() { Some(row.parts.len() as u32 - 1 - nth) } else { others(row).get(nth as usize).map(|(n, _)| *n) };
    let Some(n) = n else { return };
    row.outside.retain(|(its, _)| *its != n);
    if !matches!(row.parts[n as usize], Piece::Whole { is, .. } if is == now) {
        row.outside.push((n, now));
        row.outside.sort_by_key(|(n, _)| *n);
    }
}

/// Everything since then that is in effect, the newest first. What was undone since then, too, is as it was.
fn since(model: &Model, since: Wall) -> Vec<ChangeId> {
    let changes = &model.ledger.changes;
    let is_since = |id: &ChangeId| changes.get(id).is_some_and(|row| row.at >= since);
    // An undo of one of these takes that away, and an undo of the undo gives it back.
    let is_new = |id: &ChangeId| {
        let undone = std::iter::successors(Some(*id), |id| changes.get(id)?.undoes.filter(is_since));
        undone.count() % 2 == 1
    };
    // What only put back one of these goes with that one.
    let is_more = |row: &Row| !row.puts_back.is_some_and(|id| is_since(&id));
    changes.iter().rev().filter(|(id, row)| matches!(row.stands, Stands::Done) && is_since(id) && is_new(id) && is_more(row)).map(|(id, _)| *id).collect()
}

/// The same words everywhere: nobody knows where whoever reads them is.
fn moment(at: Wall) -> String {
    let at = Timestamp::from_millisecond(at.ms()).unwrap_or(if at.ms() < 0 { Timestamp::MIN } else { Timestamp::MAX });
    format!("{} UTC", at.strftime("%Y-%m-%d %H:%M:%S"))
}

/// Settings of a harness can weaken what it asks the user. Whoever undoes a change of those says so of each one, at this machine.
fn is_only_here(row: &Row) -> bool {
    row.kind == LedgerKind::Settings
}
impl Handle for LedgerUndo {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        let wide = match &self.what {
            UndoWhat::Since(_) => true,
            UndoWhat::Change(UndoChange { change }) => match cx.model.ledger.changes.get(change) {
                Some(row) => is_only_here(row),
                // (it has gone back, or it was the oldest: nothing more is done with it but to say so)
                None if cx.has_begun() => false,
                None => return Err(unknown(*change)),
            },
        };
        Ok(Target::new(Reach::AllLocal, Is::Extent { wide }))
    }
    /// The user's yes is to these words, at each step anew. So they hold only what the command says itself: the undo changes how many are
    /// left and how each of them stands, and the row with the files' names can be gone before the end.
    fn asks(&self, _: &Cx<'_>) -> String {
        match &self.what {
            UndoWhat::Change(UndoChange { change }) => format!("Undo change {change}."),
            UndoWhat::Since(UndoSince { since }) => format!("Undo every change since {}.", moment(*since)),
        }
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<UndoReply> {
        match self.what {
            UndoWhat::Change(UndoChange { change }) => {
                if let Some(why) = why_not(cx.model, change, &in_effect(cx.model)) {
                    return Err(why);
                }
                Undoes { now: change, rest: vec![], undone: vec![], skipped: vec![], is_one: true }.goes_on(cx)
            }
            UndoWhat::Since(UndoSince { since: at }) => {
                let (skipped, all): (Vec<_>, Vec<_>) = since(cx.model, at).into_iter().partition(|id| cx.model.ledger.changes.get(id).is_some_and(is_only_here));
                let skipped = skipped.into_iter().map(|id| (id, "Settings of a harness are undone one by one.".into())).collect();
                let Some((first, rest)) = all.split_first() else {
                    return Ok(reply(&cx.see(), vec![], skipped).into());
                };
                Undoes { now: *first, rest: rest.into(), undone: vec![], skipped, is_one: false }.goes_on(cx)
            }
        }
    }
}
/// One after the other. The first that breaks off ends it, and what was undone before that stays undone.
#[derive(Debug, Clone, PartialEq)]
struct Undoes {
    now: ChangeId,
    rest: Vec<ChangeId>,
    undone: Vec<ChangeId>,
    /// What stays as it is, and why.
    skipped: Vec<(ChangeId, String)>,
    is_one: bool,
}
#[derive(Debug, Clone, PartialEq)]
struct ByFiles(Undoes);
#[derive(Debug, Clone, PartialEq)]
struct ByCommand(Undoes);

impl Undoes {
    /// Begins the next one that can be undone.
    fn goes_on(mut self, cx: &mut Cx<'_>) -> Outcome<UndoReply> {
        loop {
            let id = self.now;
            let why = why_not(cx.model, id, &in_effect(cx.model));
            let row = cx.model.ledger.changes.get(&id);
            let begun = match (why, row) {
                (Some(why), _) => Err(why),
                (None, Some(row)) if row.is_under_way() => again(cx, id),
                (None, Some(row)) => match &row.parts[..] {
                    [Piece::Choice { back, .. }] => {
                        let back = (**back).clone();
                        return cx.wait(on::command(back), ByCommand(self));
                    }
                    // (the newest goes first. Many at once pass over what others did)
                    _ if self.is_one && !others(row).is_empty() => {
                        let row = row.clone();
                        put_back(cx, id, row)
                    }
                    _ => undo(cx, id),
                },
                (None, None) => unreachable!("that is a reason"),
            };
            match begun {
                Ok(on) => return cx.wait(on, ByFiles(self)),
                Err(why) if self.is_one => return Err(why),
                Err(why) => self.skipped.push((id, why.message().into())),
            }
            if !self.next() {
                return self.ends(cx);
            }
        }
    }
    fn next(&mut self) -> bool {
        let is_more = !self.rest.is_empty();
        if is_more {
            self.now = self.rest.remove(0);
        }
        is_more
    }
    fn ends(self, cx: &Cx<'_>) -> Outcome<UndoReply> {
        Ok(reply(&cx.see(), self.undone, self.skipped).into())
    }
    fn came(mut self, cx: &mut Cx<'_>, came: Result<(), Refusal>) -> Outcome<UndoReply> {
        let id = self.now;
        // (what had broken off isn't there any more once it has gone back)
        let is_undone = came.is_ok() || cx.model.ledger.changes.get(&id).is_none();
        match came {
            _ if is_undone => self.undone.push(id),
            Err(why) if why.code() != ErrorCode::Stale => {
                if self.undone.is_empty() && self.skipped.is_empty() {
                    return Err(why);
                }
                // A late failure: nobody knows what else would fail.
                self.skipped.push((id, why.message().into()));
                self.skipped.extend(self.rest.drain(..).map(|id| (id, "It wasn't tried after that.".into())));
            }
            Err(why) if self.is_one => return conflict(cx, id, why),
            Err(why) => self.skipped.push((id, why.message().into())),
            Ok(()) => unreachable!("it is undone"),
        }
        if self.next() { self.goes_on(cx) } else { self.ends(cx) }
    }
}
impl Step for ByFiles {
    type Came = ChangeId;
    type Reply = UndoReply;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<ChangeId, Refusal>) -> Outcome<UndoReply> {
        self.0.came(cx, came.map(drop))
    }
}
impl Step for ByCommand {
    type Came = Typed;
    type Reply = UndoReply;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Typed, Refusal>) -> Outcome<UndoReply> {
        if came.is_ok() {
            // (that command wrote a change of its own, right before this)
            let same = cx.model.ledger.changes.get(&self.0.now).map(|row| row.parts.clone()).unwrap_or_default();
            let by = cx.model.ledger.changes.iter().rev().take_while(|(id, _)| **id > self.0.now).find(|(_, row)| row.parts.iter().zip(&same).any(|(one, other)| one.covers(other)));
            let by = by.map(|(id, _)| *id);
            if let Some(row) = by.and_then(|by| cx.model.ledger.changes.change(&by)) {
                row.undoes = Some(self.0.now);
            }
            is_undone(cx, self.0.now, by);
        }
        self.0.came(cx, came.map(drop))
    }
}
fn reply(see: &See<'_>, undone: Vec<ChangeId>, skipped: Vec<(ChangeId, String)>) -> UndoReply {
    let skipped = skipped.into_iter().map(|(id, why)| see.line(&Words::new(&format!("{id}: {why}")))).collect();
    UndoReply { undone, skipped, conflict: None, suspended: None }
}
/// Somebody changed it since, so nothing was undone, and the row knows what is there.
fn conflict(cx: &Cx<'_>, id: ChangeId, why: Refusal) -> Outcome<UndoReply> {
    let see = cx.see();
    let row = cx.model.ledger.changes.get(&id);
    let part = row.and_then(|row| row.outside.first().and_then(|(n, now)| Some((row.parts.get(*n as usize)?, now))));
    let Some((part, now)) = part else { return Err(why) };
    let (before, by_agent) = part.hashes();
    let target = part.places().next().map_or(Line::cleaned(""), |place| Line::cleaned(&see.named(place)));
    let why = Line::cleaned(why.message());
    let conflict = UndoConflict { target, why, before: before.and_then(|it| see.here(it)).unwrap_or(Image::Nothing.hash()), by_agent, now: now.hash() };
    Ok(UndoReply { undone: vec![], skipped: vec![], conflict: Some(conflict), suspended: None }.into())
}
