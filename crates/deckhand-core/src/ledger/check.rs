//! Whether everything is still as the changes left it, and what the user says is right as it is.

use std::time::Duration;

use deckhand_protocol::{
    command::library::{ChangeReply, ChangedOutside, LedgerCheck, LedgerCheckReply, LedgerKind, LedgerRecord},
    error::{ErrorCode, Refusal},
    id::ChangeId,
    text::Line,
};

use super::{
    Image, Ledger, Piece, Row,
    change::{Start, begin, broken_at, is_open, retire, settle},
    image::look,
    is_within,
    undo::{self, Part},
    work::{Ours, Todo, instead},
};
use crate::{
    engine::{
        Cx, Handle, On, Outcome, Step,
        io::{Effect, Outside, Pool, Work, files::Last},
        on,
    },
    model::{
        Model,
        place::{Place, Words},
    },
};

/// So often is it looked at again, if changes were under way in the meantime.
const CHECK_TRIES: u32 = 3;

/// Whether these places are as the changes left them.
#[derive(Debug, Clone, PartialEq)]
struct Compare(Vec<(Place, Ours)>);
/// What is there instead, if something else is. An error: nobody can tell.
type Differs = Result<Option<Image>, Refusal>;
impl Work for Compare {
    type Made = Vec<Differs>;
    const POOL: Pool = Pool::Files;
    const EFFECT: Effect = Effect::Looks;
    const AT_MOST: Duration = Duration::from_secs(60);
    fn work(self, outside: &mut dyn Outside) -> Result<Self::Made, Refusal> {
        let mut made = vec![];
        for (at, ours) in &self.0 {
            if outside.cancelled() {
                return Err(Refusal::new(ErrorCode::Timeout, "There is too much to look at."));
            }
            made.push(instead(outside.files(), at, ours));
        }
        Ok(made)
    }
}

impl Handle for LedgerCheck {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<LedgerCheckReply> {
        let only = self.path.as_ref().map(|path| cx.place(path, None)).transpose()?;
        Checks { kind: self.kind, only, parts: vec![], worked: 0, tries: 0 }.goes_on(cx)
    }
}
#[derive(Debug, Clone, PartialEq)]
struct Checks {
    kind: Option<LedgerKind>,
    only: Option<Place>,
    /// Which say what is to be there. If that changes meanwhile, whatever a worker saw says nothing of it.
    parts: Vec<Part>,
    /// `Ledger::worked` when it began.
    worked: u64,
    tries: u32,
}
/// What the ledger knows to be ours in that place.
fn expected(model: &Model, (id, n): Part) -> Option<(Place, Ours)> {
    let row = model.ledger.changes.get(&id)?;
    let folder = row.kept.as_ref().map(|kept| Ledger::folder(model, kept));
    undo::ours(folder.as_ref(), row, n)
}
/// Whether both say what is in the same place. (What an undo put back can be something else than an earlier change left there, and that one
/// is in effect again, too: so the later one counts.)
fn is_same(one: &Piece, other: &Piece) -> bool {
    match (one, other) {
        (Piece::Whole { at, .. }, Piece::Whole { at: there, .. }) => at == there,
        (Piece::Line { .. }, Piece::Line { .. }) => one.covers(other),
        _ => false,
    }
}
/// How often a worker has begun or ended a change of files in this core.
fn worked(cx: &Cx<'_>) -> u64 {
    cx.model.ledger.worked.get(&()).copied().unwrap_or(0)
}
impl Checks {
    /// Every part that counts now, and isn't about to change.
    fn all(&self, cx: &Cx<'_>) -> Vec<(Part, (Place, Ours))> {
        let its = |(id, n): Part| &cx.model.ledger.changes.get(&id).expect("it is in effect").parts[n as usize];
        let is_asked = |kind: LedgerKind, at: &Place| self.kind.is_none_or(|it| it == kind) && self.only.as_ref().is_none_or(|only| is_within(only, at) || is_within(at, only));
        let mut last: Vec<Part> = vec![];
        for part in undo::in_effect(cx.model).into_iter().rev() {
            if !last.iter().any(|later| is_same(its(*later), its(part))) {
                last.push(part);
            }
        }
        last.sort();
        let all = last.into_iter().filter_map(|part| Some((part, expected(cx.model, part)?)));
        all.filter(|((id, _), (at, _))| is_asked(cx.model.ledger.changes.get(id).expect("it is in effect").kind, at) && !is_open(cx.model, at)).collect()
    }
    fn goes_on(mut self, cx: &mut Cx<'_>) -> Outcome<LedgerCheckReply> {
        let (parts, places): (Vec<_>, Vec<_>) = self.all(cx).into_iter().unzip();
        (self.parts, self.worked, self.tries) = (parts, worked(cx), self.tries + 1);
        cx.wait(on::work(Compare(places)), self)
    }
}
impl Step for Checks {
    type Came = Vec<Differs>;
    type Reply = LedgerCheckReply;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Vec<Differs>, Refusal>) -> Outcome<LedgerCheckReply> {
        let came = came?;
        // A worker was at some of them meanwhile: what this one saw can be the middle of a change, or of one that went back.
        if self.worked != worked(cx) && came.iter().any(|it| matches!(it, Ok(Some(_)))) {
            return if self.tries < CHECK_TRIES { self.goes_on(cx) } else { Err(Refusal::new(ErrorCode::Busy, "Changes are being made all the time. Check again later.")) };
        }
        let in_effect = undo::in_effect(cx.model);
        let mut notes = Notes { checked: 0, told: vec![], unreadable: vec![], now: None, rest: vec![] };
        for (part, differs) in self.parts.into_iter().zip(came).filter(|(part, _)| in_effect.contains(part)) {
            let row = cx.model.ledger.changes.get(&part.0).expect("it is in effect");
            let its = &row.parts[part.1 as usize];
            let path = cx.see().named(its.places().next().expect("it is a place"));
            let now = match differs {
                // (it is neither gone nor changed, as far as anybody knows)
                Err(why) => {
                    notes.unreadable.push(cx.see().line(&Words::new(&format!("{path}: {}", why.message()))));
                    continue;
                }
                Ok(now) => now,
            };
            notes.checked += 1;
            let Some(now) = now else {
                // (it was somebody else's, and ours is there again)
                retire(cx, part.0);
                continue;
            };
            let is_known = row.is_theirs() && !matches!(its, Piece::Whole { is, .. } if *is != now);
            let (before, is) = its.hashes();
            let expected = if row.is_theirs() { before.unwrap_or(Image::Nothing.hash()) } else { is };
            let told = ChangedOutside { path: Line::cleaned(&path), kind: row.kind, expected, now: (now != Image::Nothing).then(|| now.hash()), change: is_known.then_some(part.0) };
            notes.rest.push((part, told));
        }
        notes.rest.reverse();
        notes.goes_on(cx)
    }
}
/// What somebody else did becomes a change of theirs, one after the other.
#[derive(Debug, Clone, PartialEq)]
struct Notes {
    checked: u32,
    told: Vec<ChangedOutside>,
    unreadable: Vec<Line>,
    now: Option<(ChangeId, ChangedOutside)>,
    /// The next one is the last.
    rest: Vec<(Part, ChangedOutside)>,
}
impl Notes {
    fn goes_on(mut self, cx: &mut Cx<'_>) -> Outcome<LedgerCheckReply> {
        while let Some((part, told)) = self.rest.pop() {
            // (if it can't be noted now, it is only told)
            if told.change.is_none()
                && let Some((id, on)) = note(cx, part)
            {
                self.now = Some((id, told));
                return cx.wait(on, self);
            }
            self.told.push(told);
        }
        let unreadable = Some(self.unreadable).filter(|all| !all.is_empty());
        Ok(LedgerCheckReply { checked: self.checked.into(), changed_outside: self.told, unreadable }.into())
    }
}
/// A worker looks what is there now instead of what this change left, or instead of what was there before it if it is somebody else's.
pub(super) fn note(cx: &mut Cx<'_>, part: Part) -> Option<(ChangeId, On<ChangeId>)> {
    let (at, ours) = undo::in_effect(cx.model).contains(&part).then(|| expected(cx.model, part))??;
    let row = cx.model.ledger.changes.get(&part.0)?;
    let (kind, theirs) = (row.kind, row.is_theirs().then_some(part.0));
    let start = Start { takes_from: vec![part.0], instead_of: theirs, ..Start::new(Row::new(cx, kind, "changed"), vec![Todo::Look { at, ours }]) };
    begin(cx, start).ok()
}
/// A look is never done: it ends with what it found. An error: whoever wanted it doesn't any more.
pub(super) fn looked(came: Result<ChangeId, Refusal>) -> Result<(), Refusal> {
    came.map(drop).or_else(|why| if why.code() == ErrorCode::Cancelled { Err(why) } else { Ok(()) })
}
impl Step for Notes {
    type Came = ChangeId;
    type Reply = LedgerCheckReply;
    fn go_on(mut self, cx: &mut Cx<'_>, came: Result<ChangeId, Refusal>) -> Outcome<LedgerCheckReply> {
        looked(came)?;
        let (id, told) = self.now.take().expect("it waited for this one");
        self.told.push(ChangedOutside { change: Some(id).filter(|id| cx.model.ledger.changes.get(id).is_some()), ..told });
        self.goes_on(cx)
    }
}

/// The user says that something is right as it is now.
impl Handle for LedgerRecord {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<ChangeReply> {
        let place = cx.place(&self.path, None)?;
        let begun = worked(cx);
        cx.wait(on::work(LookAt(place)), Records { what: self, begun })
    }
}
#[derive(Debug, Clone, PartialEq)]
struct LookAt(Place);
impl Work for LookAt {
    type Made = (Place, Image);
    const POOL: Pool = Pool::Files;
    const EFFECT: Effect = Effect::Looks;
    const AT_MOST: Duration = Duration::from_secs(30);
    fn work(self, outside: &mut dyn Outside) -> Result<Self::Made, Refusal> {
        look(outside.files(), &self.0, Last::Itself).map(|seen| (seen.at, seen.image))
    }
}
#[derive(Debug, Clone, PartialEq)]
struct Records {
    what: LedgerRecord,
    begun: u64,
}
/// The last change that says what all of this place is.
fn last_of(model: &Model, at: &Place) -> Option<(Part, bool)> {
    undo::in_effect(model).into_iter().rev().find_map(|(id, n)| {
        let row = model.ledger.changes.get(&id)?;
        matches!(&row.parts[n as usize], Piece::Whole { at: its, .. } if its == at).then_some(((id, n), row.is_theirs()))
    })
}
impl Step for Records {
    type Came = (Place, Image);
    type Reply = ChangeReply;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<(Place, Image), Refusal>) -> Outcome<ChangeReply> {
        let (at, is) = came?;
        if self.begun != worked(cx) {
            return Err(Refusal::new(ErrorCode::Busy, "Something was changed here in the same moment. Look at it again."));
        }
        let known = |cx: &Cx<'_>, part| expected(cx.model, part).map(|(_, ours)| ours);
        let is_ours = |ours: &Option<Ours>| matches!(ours, Some(Ours::Whole(image, _)) if *image == is);
        let mut last = last_of(cx.model, &at);
        if let Some(((theirs, _), true)) = last.filter(|(part, _)| is_ours(&known(cx, *part))) {
            retire(cx, theirs);
            last = last_of(cx.model, &at);
        }
        let (broken, ours) = (broken_at(cx.model, &at), last.and_then(|(part, _)| known(cx, part)));
        if let Some(((change, _), false)) = last.filter(|_| is_ours(&ours)) {
            // (it is as the last change left it, so there is nothing to write down)
            if let Some(broken) = broken {
                settle(cx, broken, &at);
            }
            return Ok(ChangeReply { change }.into());
        }
        if last.is_none() && is == Image::Nothing && broken.is_none() {
            return Err(Refusal::new(ErrorCode::NotFound, format!("There is nothing at {}.", at.name())));
        }
        let words = |line: Option<Line>| line.map(|line| Words::new(line.as_str()));
        let row = Row { summary: words(self.what.summary), why: words(self.what.why), ..Row::new(cx, self.what.kind, "recorded") };
        let start = Start {
            takes_from: last.map(|((id, _), _)| id).into_iter().collect(),
            instead_of: last.filter(|(_, is_theirs)| *is_theirs).map(|((id, _), _)| id),
            settles: broken,
            ..Start::new(row, vec![Todo::Right { at, known: ours }])
        };
        let (_, on) = begin(cx, start)?;
        cx.wait(on, Recorded)
    }
}
#[derive(Debug, Clone, PartialEq)]
struct Recorded;
impl Step for Recorded {
    type Came = ChangeId;
    type Reply = ChangeReply;
    fn go_on(self, _: &mut Cx<'_>, came: Result<ChangeId, Refusal>) -> Outcome<ChangeReply> {
        Ok(ChangeReply { change: came? }.into())
    }
}
