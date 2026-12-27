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
    How, Ledger, News, Piece, Row, Stands,
    change::{Start, again, begin, forget_kept, isnt_over},
    check::note,
    groups, hears_of,
    image::Image,
    work::{Moves, Ours, Route, Text, To, Todo, kept_at, left_at},
};
use crate::{
    engine::{Cx, Handle, On, Outcome, Step, UnitNo, on},
    model::{
        Model,
        place::{Place, Words},
    },
    views::See,
};

/// Which part of which change.
pub(super) type Part = (ChangeId, u32);

/// The parts that no later change lies over, so that what they left is what should be there now.
pub(super) fn in_effect(model: &Model) -> BTreeSet<Part> {
    model[Ledger].changes.iter().flat_map(|(id, row)| row.in_effect().map(|n| (*id, n))).collect()
}
/// In the unit in which a change is done: it lies over all that was in effect at its places. If it is an undo, then the other one isn't in
/// effect any more, and whatever that lay over shows again.
pub(super) fn takes_effect(cx: &mut Cx<'_>, id: ChangeId) {
    let changes = &mut cx.model[Ledger].changes;
    let Some(of) = changes.get(&id).expect("it is done").undoes else { return sets_right(cx) };
    // (what an undo of an undo left is what the first of the two had undone: whoever undoes that is back before it, however long the chain is.
    // If one of them is forgotten, nobody knows how far back that is, and it lies over all. So of a chain only every other one has it)
    let first = |undo: &Row| undo.undoes.map_or(Some(of), |it| changes.get(&it)?.as_before);
    let before = changes.get(&of).and_then(first);
    changes.change(&id).expect("just found").as_before = before;
    is_undone(cx, of, Some(id));
}
/// **What lies over what,** written anew wherever that isn't so any more: once something has taken effect, or was undone. Also at each start:
/// an older core can't read every row, and what it did meanwhile can lie over one of those, or have undone what did.
pub(super) fn sets_right(cx: &mut Cx<'_>) {
    let changes = &mut cx.model[Ledger].changes;
    let undone: BTreeSet<_> = changes.iter().filter(|(_, row)| matches!(row.stands, Stands::Undone { .. })).map(|(id, _)| *id).collect();
    let under: Vec<_> = changes.iter().filter(|(_, row)| row.over.values().any(|over| undone.contains(over))).map(|(id, _)| *id).collect();
    for id in under {
        changes.change(&id).expect("just found").over.retain(|_, over| !undone.contains(over));
    }
    for ((id, n), over) in covered(cx.model) {
        cx.model[Ledger].changes.change(&id).expect("it is in effect").over.insert(n, over);
    }
}
/// A change by its place among all, and since which of them it lies over whatever is there: `Row::as_before`.
type Reaches = (u32, u32);
/// Everything that changes are about, by the names on the way to it, and of the changes looked at so far the one that reaches farthest back:
/// about that itself, and about something in it.
struct Tree<'a> {
    /// By the number of what it is in, and its name. (With the beginning of that as a number, for most names differ there.)
    all: BTreeMap<(u32, u64, &'a [u8]), u32>,
    over: Vec<[Reaches; 2]>,
}
impl<'a> Tree<'a> {
    fn at(&mut self, outer: u32, name: &'a [u8]) -> (u32, &mut [Reaches; 2]) {
        let mut first = [0; 8];
        first.iter_mut().zip(name).for_each(|(to, byte)| *to = *byte);
        let new = self.over.len() as u32;
        let n = *self.all.entry((outer, u64::from_be_bytes(first), name)).or_insert(new);
        if n == new {
            self.over.push([(u32::MAX, 0); 2]);
        }
        (n, &mut self.over[n as usize])
    }
}
/// The parts in effect that some later change lies over all the same, each with the newest of these. There are none but while something
/// changes. By what they are about, and not each with each: there can be a thousand rows of 64 parts.
pub(super) fn covered(model: &Model) -> Vec<(Part, ChangeId)> {
    let rows: Vec<_> = model[Ledger].changes.iter().collect();
    let mut tree = Tree { all: BTreeMap::new(), over: Vec::with_capacity(rows.iter().map(|(_, row)| row.parts.len()).sum()) };
    // The names on the way to the last part, for most of a change are in one folder. With what lies over that or over one further out.
    let mut way: Vec<(&[u8], u32, Option<u32>)> = vec![];
    let mut covered = vec![];
    for (own, (id, row)) in rows.iter().enumerate().rev().filter(|(_, (_, row))| row.stands == Stands::Done) {
        let (own, row_since) = (own as u32, row.as_before.map_or(0, |before| rows.partition_point(|(id, _)| **id < before) as u32));
        // (what this one has just said itself doesn't count: no change lies over itself)
        let lies_over = |(since, by): Reaches| (since <= own && by != own).then_some(by);
        let mut last = None;
        way.clear();
        for (n, part) in (0..).zip(&row.parts) {
            let since = if matches!(part, Piece::Whole { how: How::Archived, .. }) { 0 } else { row_since };
            let says = |most: &mut Reaches| {
                if since < most.0 {
                    *most = (since, own);
                }
            };
            let mut over = None;
            for (outer, name) in part.subjects() {
                if last != Some(outer) {
                    last = Some(outer);
                    let names = || outer.split(|byte| *byte == b'/');
                    way.truncate(way.iter().zip(names()).take_while(|((known, ..), name)| known == name).count());
                    for name in names().skip(way.len()) {
                        let (outer, above) = way.last().map_or((u32::MAX, None), |(_, n, above)| (*n, *above));
                        let (n, [this, within]) = tree.at(outer, name);
                        says(within);
                        way.push((name, n, above.or(lies_over(*this))));
                    }
                }
                if since < row_since {
                    for &(_, n, _) in &way {
                        says(&mut tree.over[n as usize][1]);
                    }
                }
                let (_, outer, above) = *way.last().expect("a way has a beginning");
                let (_, [this, within]) = tree.at(outer, name);
                over = over.or(above).or(lies_over(*within)).or(lies_over(*this));
                says(this);
            }
            covered.extend(over.filter(|_| !row.over.contains_key(&n)).map(|over| ((**id, n), *rows[over as usize].0)));
        }
    }
    covered
}
/// The change that has to be undone before this one can be: the one on top of what lies over it. `None` also if that is forgotten by now.
fn covering(model: &Model, id: ChangeId) -> Option<ChangeId> {
    let over = |id: &ChangeId| Some(model[Ledger].changes.get(id)?.over.values().max().copied());
    let mut top = over(&id)??;
    while let Some(next) = over(&top)? {
        top = next;
    }
    Some(top)
}
/// Of all parts that lie over this one, the newest that is in effect: what it left is what is there now. `None`: nobody knows that any more.
/// (Found by what they are about, for one in the middle can be forgotten by now.)
pub(super) fn on_top(model: &Model, (id, n): Part) -> Option<Part> {
    let row = |id: &ChangeId| model[Ledger].changes.get(id).expect("it is in effect");
    let part = &row(&id).parts[n as usize];
    let lies_over = |(by, n): &Part| {
        let other = &row(by).parts[*n as usize];
        *by > id && (row(by).as_before.is_none_or(|before| before < id) || matches!(other, Piece::Whole { how: How::Archived, .. })) && other.covers(part)
    };
    in_effect(model).into_iter().rev().find(lies_over)
}
/// Why this change can't be undone. What is on the disk only a worker can tell.
pub(super) fn why_not(model: &Model, id: ChangeId) -> Option<Refusal> {
    let Some(row) = model[Ledger].changes.get(&id) else { return Some(unknown(id)) };
    let is_choice = matches!(row.parts[..], [Piece::Choice { back: Some(_), .. }]);
    let is_known_back = !matches!(row.parts[..], [Piece::Choice { back: None, .. }]);
    let is_known = row.kept.is_some() && !row.parts.iter().all(Piece::is_unknown_before);
    let (code, why) = match &row.stands {
        Stands::UnderWay { .. } => return None,
        Stands::Undone { .. } => (ErrorCode::AlreadyDone, "It is undone already.".into()),
        Stands::Done if !row.over.is_empty() => {
            let first = covering(model, id).map_or("How isn't known here any more.".into(), |by| format!("Undo {by} first."));
            (ErrorCode::Stale, format!("The same was changed again since. {first}"))
        }
        Stands::Done if !is_known_back => (ErrorCode::Gone, if row.kind == LedgerKind::Settings { "No single choice brings back what there was before." } else { "Nothing undoes this." }.into()),
        Stands::Done if !is_known && !is_choice => (ErrorCode::Gone, "What was there before isn't kept.".into()),
        Stands::Done => return None,
    };
    Some(Refusal::new(code, why))
}
/// What everybody hears of a change that isn't there, or that they hear nothing of.
pub fn unknown(id: ChangeId) -> Refusal {
    Refusal::new(ErrorCode::NotFound, format!("There is no change {id}, or not any more."))
}

/// What a part left in its place, as the ledger knows it. Of a change by somebody else: what was there before them, for that is what a look
/// expects. `None`: that says nothing about a disk, or is theirs who moved it.
pub(super) fn ours(folder: Option<&Place>, row: &Row, n: u32) -> Option<(Place, Ours)> {
    let part = &row.parts[n as usize];
    let text = || folder.map(|folder| if row.is_theirs() { kept_at(folder, n, part) } else { left_at(folder, n) });
    // (one that isn't kept any more is as good as one that never was)
    let has = |line| Ours::Has(line, text());
    Some(match part {
        Piece::Whole { at, was, is, .. } => {
            let image = if row.is_theirs() { *was } else { *is };
            (at.clone(), Ours::Whole(image, text().filter(|_| matches!(image, Image::File(_)))))
        }
        Piece::Line { at, was, is, .. } => {
            let (there, gone) = if row.is_theirs() { (was, is) } else { (is, was) };
            (at.clone(), there.map_or_else(|| Ours::HasNot(gone.expect("one of them")), has))
        }
        Piece::Moved { .. } | Piece::Choice { .. } => return None,
    })
}
/// Undoes a change of files: a change like any other. `C` is its number.
pub fn undo(cx: &mut Cx<'_>, id: ChangeId) -> Result<On<ChangeId>, Refusal> {
    begins(cx, id).map(|(_, on)| on)
}
fn begins(cx: &mut Cx<'_>, id: ChangeId) -> Result<(ChangeId, On<ChangeId>), Refusal> {
    if let Some(why) = why_not(cx.model, id) {
        return Err(why);
    }
    let row = cx.model[Ledger].changes.get(&id).expect("just looked").clone();
    if row.is_under_way() {
        return Err(isnt_over());
    }
    let folder = Ledger::folder(cx.model, row.kept.as_ref().ok_or_else(|| Refusal::new(ErrorCode::WrongKind, "This is undone by a command."))?);
    let back = |n: u32| {
        let part = &row.parts[n as usize];
        let (kept, undoes) = (kept_at(&folder, n, part), ours(Some(&folder), &row, n).map(|(_, ours)| ours));
        match part.clone() {
            Piece::Whole { at, was, is, how, .. } => {
                let (to, route) = if how == How::Archived {
                    (To::Stay(is), Route::Archive)
                } else {
                    let to = match was {
                        Image::Nothing => To::Nothing,
                        Image::File(hash) if how != How::Moved => To::Text(kept, hash),
                        was => To::Kept(kept, was),
                    };
                    (to, Route::Direct)
                };
                Todo::Whole { at, was: is, to, undoes, route }
            }
            Piece::Line { at, was, is, stood, .. } => Todo::Line { at, was: is, to: was.map(|was| Text::Kept(kept, was)), stood, undoes },
            Piece::Moved { from, to, id, kind, .. } => Todo::Move { from: to, is: Moves::Itself(id, kind), to: from },
            Piece::Choice { .. } => unreachable!("it has no folder"),
        }
    };
    // (the last one first: each finds what it left)
    let todo = (0..row.parts.len() as u32).rev().map(back).collect();
    let mut tidies: Vec<_> = row.parts.iter().filter(|part| !matches!(part, Piece::Whole { how: How::Archived, .. })).flat_map(Piece::folders).cloned().collect();
    tidies.sort();
    tidies.dedup();
    let undoing = Row { undoes: Some(id), summary: row.summary.clone(), ..Row::new(cx, row.kind, "undone") };
    begin(cx, Start { tidies, takes_from: vec![id], instead_of: row.is_theirs().then_some(id), ..Start::new(undoing, todo) })
}
/// In the unit in which the undo is done.
pub(super) fn is_undone(cx: &mut Cx<'_>, id: ChangeId, by: Option<ChangeId>) {
    let undone_for = undone_by_this(cx).map(|(_, undo)| undo);
    if let Some(row) = cx.model[Ledger].changes.change(&id) {
        (row.stands, row.undone_for) = (Stands::Undone { by }, undone_for);
        forget_kept(cx, id);
        cx.tell(News::Undone { change: id, by });
        groups::is_undone(cx, id);
    }
    sets_right(cx);
}

/// Everything since then that is in effect, the newest first. What was undone since then, too, is as it was.
fn since(model: &Model, since: Wall) -> Vec<ChangeId> {
    let changes = &model[Ledger].changes;
    let is_since = |id: &ChangeId| changes.get(id).is_some_and(|row| row.at >= since);
    // An undo of one of these takes that away, and an undo of the undo gives it back.
    let is_new = |id: &ChangeId| {
        let undone = std::iter::successors(Some(*id), |id| changes.get(id)?.undoes.filter(is_since));
        undone.count() % 2 == 1
    };
    changes.iter().rev().filter(|(id, row)| matches!(row.stands, Stands::Done) && is_since(id) && is_new(id)).map(|(id, _)| *id).collect()
}

/// The same words everywhere: nobody knows where whoever reads them is.
fn moment(at: Wall) -> String {
    let at = Timestamp::from_millisecond(at.ms()).unwrap_or(if at.ms() < 0 { Timestamp::MIN } else { Timestamp::MAX });
    format!("{} UTC", at.strftime("%Y-%m-%d %H:%M:%S"))
}

/// Settings of a harness can weaken what it asks the user, and those for agents say what they may. Whoever undoes a change of those says so of each one, at this machine. Nobody
/// but the user is even asked about it.
fn is_only_here(row: &Row) -> bool {
    row.kind == LedgerKind::Settings
}
impl Handle<Ledger> for LedgerUndo {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        // (while the command waited that is to undo a choice, somebody chose anew, or undid it. It would write over that. What this very
        // command has done by now is no reason to stop it)
        if let Some((id, undo)) = undone_by_this(cx)
            && cx.model[Ledger].changes.get(&id).is_none_or(|row| row.undone_for != Some(undo))
            && let Some(why) = why_not(cx.model, id)
        {
            return Err(why);
        }
        let wide = match &self.what {
            UndoWhat::Since(_) => true,
            UndoWhat::Change(UndoChange { change }) => match cx.model[Ledger].changes.get(change).filter(|row| hears_of(cx.model, cx.caller, row)) {
                Some(row) if is_only_here(row) && !cx.caller.is_user() => return Err(Refusal::new(ErrorCode::UserOnly, "Settings are the user's to undo.")),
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
            UndoWhat::Since(UndoSince { since }) => format!("Undo every change since {}, so that everything is as it was then.", moment(*since)),
        }
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<UndoReply> {
        match self.what {
            UndoWhat::Change(UndoChange { change }) => Undoes { now: change, by: None, rest: vec![], undone: vec![], skipped: vec![], of: Of::One }.unless(cx, None),
            UndoWhat::Since(UndoSince { since: at }) => {
                let changes = &cx.model[Ledger].changes;
                let (skipped, all): (Vec<_>, Vec<_>) =
                    since(cx.model, at).into_iter().filter(|id| hears_of(cx.model, cx.caller, changes.get(id).expect("it is in effect"))).partition(|id| changes.get(id).is_some_and(is_only_here));
                let skipped = skipped.into_iter().map(|id| (id, "Settings are undone one by one.".into())).collect();
                let Some((first, rest)) = all.split_first() else {
                    return Ok(reply(&cx.see(), vec![], skipped).into());
                };
                Undoes { now: *first, by: None, rest: rest.into(), undone: vec![], skipped, of: Of::Many }.goes_on(cx)
            }
        }
    }
}
/// One after the other. **Which ones is settled before the first:** what is changed meanwhile isn't among them, and stays with all that it
/// covers. One that can't begin is passed over. One that broke off ends it, for nobody knows what else would fail. What was undone before
/// that stays undone.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Undoes {
    now: ChangeId,
    /// The change of files that undoes it, if there is one.
    by: Option<ChangeId>,
    rest: Vec<ChangeId>,
    undone: Vec<ChangeId>,
    /// What stays as it is, and why.
    skipped: Vec<(ChangeId, String)>,
    of: Of,
}
/// What somebody wanted undone.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Of {
    One,
    Many,
    /// All of this group's, and each of them lies over the next. So the first that can't be ends it.
    Group(ChangeId),
}
#[derive(Debug, Clone, PartialEq)]
struct ByFiles(Undoes);
/// `.1`: since which unit. No other undo has the same.
#[derive(Debug, Clone, PartialEq)]
struct ByCommand(Undoes, UnitNo);
/// What all undos that aren't over still mean to undo.
pub(super) fn all_to_be_undone(cx: &Cx<'_>) -> Vec<ChangeId> {
    let all = cx.waiting::<ByFiles>().map(|it| &it.0).chain(cx.waiting::<ByCommand>().map(|it| &it.0));
    all.flat_map(|it| [it.now].into_iter().chain(it.rest.iter().copied())).collect()
}
/// The changes that these undos have begun, and whose end they wait for.
pub(super) fn begun_by_all(cx: &Cx<'_>) -> impl Iterator<Item = ChangeId> {
    cx.waiting::<ByFiles>().filter_map(|it| it.0.by)
}
/// The choice that is undone by the command that is done now, and which undo has that done.
pub(super) fn undone_by_this(cx: &Cx<'_>) -> Option<(ChangeId, UnitNo)> {
    cx.done_for::<ByCommand>().map(|it| (it.0.now, it.1))
}

/// Somebody else's change lies over the one that is to be undone. Whether that is still so, a worker has looked: `.1`.
#[derive(Debug, Clone, PartialEq)]
struct Unless(Undoes, ChangeId);
impl Step for Unless {
    type Came = ChangeId;
    type Reply = UndoReply;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<ChangeId, Refusal>) -> Outcome<UndoReply> {
        match came {
            // (whoever wanted it doesn't any more)
            Err(why) if why.code() == ErrorCode::Cancelled => Err(why),
            // (either way the changes say now what there is, as far as anybody could see)
            _ => self.0.unless(cx, Some(self.1)),
        }
    }
}

impl Undoes {
    /// These changes of a group, the newest first.
    pub fn group(group: ChangeId, all: &[ChangeId]) -> Self {
        let (now, rest) = all.split_first().expect("a group that isn't undone has some that aren't");
        Self { now: *now, by: None, rest: rest.into(), undone: vec![], skipped: vec![], of: Of::Group(group) }
    }
    /// Nothing is undone yet of the one thing that was wanted.
    fn is_one(&self) -> bool {
        match self.of {
            Of::One => true,
            Of::Many => false,
            Of::Group(_) => self.undone.is_empty(),
        }
    }
    /// The only one that is meant, unless something is over it. `looked`: at whether this one still is, and so are all that are newer.
    fn unless(self, cx: &mut Cx<'_>, looked: Option<ChangeId>) -> Outcome<UndoReply> {
        let id = self.now;
        let Some(why) = why_not(cx.model, id) else { return self.goes_on(cx) };
        let is_theirs = |by: &ChangeId| cx.model[Ledger].changes.get(by).is_some_and(Row::is_theirs);
        let Some(theirs) = covering(cx.model, id).filter(|by| why.code() == ErrorCode::Stale && is_theirs(by)) else { return Err(why) };
        if looked.is_none_or(|looked| theirs < looked)
            && let Ok((_, on)) = note(cx, (theirs, 0))
        {
            return cx.wait(on, Unless(self, theirs));
        }
        conflict(cx, id, theirs).map(|reply| reply.into()).ok_or(why)
    }
    /// Begins the next one that can be undone.
    pub fn goes_on(mut self, cx: &mut Cx<'_>) -> Outcome<UndoReply> {
        loop {
            let id = self.now;
            let row = cx.model[Ledger].changes.get(&id);
            let begun = match row {
                Some(row) if row.is_under_way() => again(cx, id).map(|on| (None, on)),
                Some(Row { stands: Stands::Done, parts, .. }) if matches!(parts[..], [Piece::Choice { .. }]) && why_not(cx.model, id).is_none() => {
                    let [Piece::Choice { back, .. }] = &parts[..] else { unreachable!("just looked") };
                    let back = (**back.as_ref().expect("`why_not` said so")).clone();
                    return cx.wait(on::command(back), ByCommand(Self { by: None, ..self }, cx.unit()));
                }
                _ => begins(cx, id).map(|(by, on)| (Some(by), on)),
            };
            match begun {
                Ok((by, on)) => return cx.wait(on, ByFiles(Self { by, ..self })),
                Err(why) if self.is_one() => return Err(why),
                Err(why) if self.of != Of::Many => {
                    self.stops(&why);
                    return self.ends(cx);
                }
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
        let suspended = if let Of::Group(group) = self.of { groups::suspended(cx.model, group) } else { None };
        Ok(UndoReply { suspended, ..reply(&cx.see(), self.undone, self.skipped) }.into())
    }
    fn stops(&mut self, why: &Refusal) {
        self.skipped.push((self.now, why.message().into()));
        self.skipped.extend(self.rest.drain(..).map(|id| (id, "It wasn't tried after that.".into())));
    }
    /// `is_begun`: something of it can have been done.
    fn came(mut self, cx: &mut Cx<'_>, came: Result<(), Refusal>, is_begun: bool) -> Outcome<UndoReply> {
        let id = self.now;
        let is_gone = |id: ChangeId| cx.model[Ledger].changes.get(&id).is_none();
        match came {
            Ok(()) => self.undone.push(id),
            // (it was somebody else's, and what was there before them is there again)
            Err(_) if !is_begun && is_gone(id) && self.by.is_some_and(is_gone) => {
                if self.is_one() {
                    return Err(Refusal::new(ErrorCode::AlreadyDone, "What was there before is there again."));
                }
            }
            Err(why) if self.is_one() => {
                let theirs = self.by.filter(|_| !is_begun);
                return theirs.and_then(|theirs| conflict(cx, id, theirs)).map(|reply| reply.into()).ok_or(why);
            }
            Err(why) if !is_begun && self.of == Of::Many => self.skipped.push((id, why.message().into())),
            Err(why) => {
                if self.undone.is_empty() && (self.skipped.is_empty() || why.code() == ErrorCode::Cancelled) {
                    return Err(why);
                }
                self.stops(&why);
            }
        }
        if self.next() { self.goes_on(cx) } else { self.ends(cx) }
    }
}
impl Step for ByFiles {
    type Came = ChangeId;
    type Reply = UndoReply;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<ChangeId, Refusal>) -> Outcome<UndoReply> {
        // (what had broken off isn't there any more once it has gone back)
        let is_back = self.0.by.is_none() && cx.model[Ledger].changes.get(&self.0.now).is_none();
        let is_begun = self.0.by.is_none_or(|by| cx.model[Ledger].unbegun.remove(&by).is_none());
        self.0.came(cx, if is_back { Ok(()) } else { came.map(drop) }, is_begun)
    }
}
impl Step for ByCommand {
    type Came = Typed;
    type Reply = UndoReply;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Typed, Refusal>) -> Outcome<UndoReply> {
        let id = self.0.now;
        // (that command said so itself, in its own unit, if it wrote a change: `chosen`)
        if came.is_ok() && cx.model[Ledger].changes.get(&id).is_some_and(|row| row.stands == Stands::Done) {
            is_undone(cx, id, None);
        }
        // (whoever did some of it says so, and after a cancel nothing more begins)
        let is_begun = came.as_ref().is_err_and(|why| matches!(why.code(), ErrorCode::Interrupted | ErrorCode::Cancelled));
        self.0.came(cx, came.map(drop), is_begun)
    }
}
fn reply(see: &See<'_>, undone: Vec<ChangeId>, skipped: Vec<(ChangeId, String)>) -> UndoReply {
    let skipped = skipped.into_iter().map(|(id, why)| see.line(&Words::new(&format!("{id}: {why}")))).collect();
    UndoReply { undone, skipped, conflict: None, suspended: None }
}
/// Somebody else has changed it since, so nothing was undone. That is a change, too: `theirs`.
fn conflict(cx: &Cx<'_>, id: ChangeId, theirs: ChangeId) -> Option<UndoReply> {
    let (see, changes) = (cx.see(), &cx.model[Ledger].changes);
    let row = changes.get(&theirs).filter(|row| row.is_theirs())?;
    let [part] = &row.parts[..] else { return None };
    // (nothing, if that was somebody else's, too: there is only one of those at a time)
    let before = changes.get(&id).and_then(|row| row.parts.iter().find(|its| part.covers(its))?.hashes().0);
    let at = part.places().next()?;
    let then = if why_not(cx.model, theirs).is_none() { format!("Undo that first, it is {theirs}") } else { "Put it back, or record it as right".into() };
    let conflict = UndoConflict {
        target: Line::cleaned(&see.named(at)),
        why: Line::cleaned(&format!("Somebody has changed {} since, and not here. {then}.", at.name())),
        before: before.and_then(|it| see.here(it)).unwrap_or(Image::Nothing.hash()),
        by_agent: part.hashes().0.unwrap_or(Image::Nothing.hash()),
        now: part.hashes().1,
    };
    Some(UndoReply { undone: vec![], skipped: vec![], conflict: Some(conflict), suspended: None })
}
