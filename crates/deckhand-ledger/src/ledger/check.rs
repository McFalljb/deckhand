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
    change::{Start, begin, broken_at, is_open},
    image, is_within,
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

/// Whether these places are as the changes left them.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Compare(pub Vec<(Place, Ours)>);
/// What is there instead, if something else is. An error: nobody can tell.
pub(super) type Differs = Result<Option<Image>, Refusal>;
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

impl Handle<Ledger> for LedgerCheck {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<LedgerCheckReply> {
        let only = self.path.as_ref().map(|path| cx.place(path, None)).transpose()?;
        let (parts, places) = all(cx.model, self.kind, only.as_ref()).into_iter().unzip();
        cx.wait(on::work(Compare(places)), Checks(parts))
    }
}
/// What the ledger knows to be ours in that place.
pub(super) fn expected(model: &Model, (id, n): Part) -> Option<(Place, Ours)> {
    let row = model[Ledger].changes.get(&id)?;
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
/// Every part that counts now, and what it says is there.
fn all(model: &Model, kind: Option<LedgerKind>, only: Option<&Place>) -> Vec<(Part, (Place, Ours))> {
    let its = |(id, n): Part| &model[Ledger].changes.get(&id).expect("it is in effect").parts[n as usize];
    let is_asked = |its: LedgerKind, at: &Place| kind.is_none_or(|kind| kind == its) && only.is_none_or(|only| is_within(only, at) || is_within(at, only));
    let mut last: Vec<Part> = vec![];
    for part in undo::in_effect(model).into_iter().rev() {
        if !last.iter().any(|later| is_same(its(*later), its(part))) {
            last.push(part);
        }
    }
    last.sort();
    let all = last.into_iter().filter_map(|part| Some((part, expected(model, part)?)));
    all.filter(|((id, _), (at, _))| is_asked(model[Ledger].changes.get(id).expect("it is in effect").kind, at)).collect()
}
/// Which of all places somebody has to look at more closely. **That look says nothing for sure:** it held no place, so it can have seen the
/// middle of a change, and they can have changed it again since. So nothing is written because of it.
#[derive(Debug, Clone, PartialEq)]
struct Checks(Vec<Part>);
impl Step for Checks {
    type Came = Vec<Differs>;
    type Reply = LedgerCheckReply;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Vec<Differs>, Refusal>) -> Outcome<LedgerCheckReply> {
        let mut notes = Notes { checked: 0, told: vec![], unreadable: vec![], rest: vec![], looks: None };
        let in_effect = undo::in_effect(cx.model);
        for (part, differs) in self.0.into_iter().zip(came?).filter(|(part, _)| in_effect.contains(part)) {
            let row = cx.model[Ledger].changes.get(&part.0).expect("it is in effect");
            let at = row.parts[part.1 as usize].places().next().expect("it is a place").clone();
            match differs {
                // (it is neither gone nor changed, as far as anybody knows)
                Err(why) => notes.cant(cx, &at, &why),
                Ok(None) if !row.is_theirs() && !is_open(cx.model, &at) => notes.checked += 1,
                Ok(_) => notes.rest.push((part, at)),
            }
        }
        notes.rest.reverse();
        notes.goes_on(cx)
    }
}
/// Each of the others is looked at by itself, while nobody else can be at it. What somebody else did there is a change of theirs then, and
/// what is said of it is what that change says.
#[derive(Debug, Clone, PartialEq)]
struct Notes {
    checked: u32,
    told: Vec<ChangedOutside>,
    unreadable: Vec<Line>,
    /// The last one is looked at now.
    rest: Vec<(Part, Place)>,
    /// By this change.
    looks: Option<ChangeId>,
}
/// The looks whose end somebody waits for.
pub(super) fn begun_by_all(cx: &Cx<'_>) -> impl Iterator<Item = ChangeId> {
    cx.waiting::<Notes>().filter_map(|it| it.looks)
}
impl Notes {
    fn cant(&mut self, cx: &Cx<'_>, at: &Place, why: &Refusal) {
        let see = cx.see();
        self.unreadable.push(see.line(&Words::new(&format!("{}: {}", see.named(at), why.message()))));
    }
    fn goes_on(mut self, cx: &mut Cx<'_>) -> Outcome<LedgerCheckReply> {
        while let Some((part, at)) = self.rest.last().cloned() {
            match note(cx, part) {
                Ok((looks, on)) => return cx.wait(on, Self { looks: Some(looks), ..self }),
                Err(why) => self.cant(cx, &at, &why),
            }
            self.rest.pop();
        }
        let unreadable = Some(self.unreadable).filter(|all| !all.is_empty());
        Ok(LedgerCheckReply { checked: self.checked.into(), changed_outside: self.told, unreadable }.into())
    }
}
/// What somebody else did there, and the change that says so, if it wasn't pushed out by newer ones in the meantime.
fn told(cx: &Cx<'_>, theirs: ChangeId, row: &Row) -> ChangedOutside {
    let change = cx.model[Ledger].changes.get(&theirs).map(|_| theirs);
    let (path, (before, is)) = (cx.see().named(row.parts[0].places().next().expect("it is a place")), row.parts[0].hashes());
    let nothing = Image::Nothing.hash();
    ChangedOutside { path: Line::cleaned(&path), kind: row.kind, expected: before.unwrap_or(nothing), now: (is != nothing).then_some(is), change }
}
/// A worker looks what is there now instead of what this change left, or instead of what was there before it if it is somebody else's. Nobody
/// else is at that place meanwhile. `C` is the change that says what somebody else did there. [`AlreadyDone`](ErrorCode::AlreadyDone): all is
/// as it was left.
pub(super) fn note(cx: &mut Cx<'_>, part: Part) -> Result<(ChangeId, On<ChangeId>), Refusal> {
    let expected = undo::in_effect(cx.model).contains(&part).then(|| expected(cx.model, part)).flatten();
    let Some((at, ours)) = expected else { return Err(Refusal::new(ErrorCode::Stale, "It was changed again in the meantime.")) };
    let row = cx.model[Ledger].changes.get(&part.0).expect("it is in effect");
    let (kind, theirs) = (row.kind, row.is_theirs().then_some(part.0));
    begin(cx, Start { takes_from: vec![part.0], instead_of: theirs, ..Start::new(Row::new(cx, kind, "changed"), vec![Todo::Look { at, ours }]) })
}
impl Step for Notes {
    type Came = ChangeId;
    type Reply = LedgerCheckReply;
    fn go_on(mut self, cx: &mut Cx<'_>, came: Result<ChangeId, Refusal>) -> Outcome<LedgerCheckReply> {
        let (_, at) = self.rest.pop().expect("it waited for this one");
        let seen = self.looks.take().and_then(|looks| cx.model[Ledger].unbegun.remove(&looks)).flatten();
        match came {
            Ok(theirs) => {
                self.checked += 1;
                self.told.push(told(cx, theirs, &seen.expect("it says that somebody was there")));
            }
            // (whoever wanted it doesn't any more)
            Err(why) if why.code() == ErrorCode::Cancelled => return Err(why),
            Err(why) if why.code() == ErrorCode::AlreadyDone => self.checked += 1,
            Err(why) => self.cant(cx, &at, &why),
        }
        self.goes_on(cx)
    }
}

/// The user says that something is right as it is now.
impl Handle<Ledger> for LedgerRecord {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<ChangeReply> {
        let place = cx.place(&self.path, None)?;
        cx.wait(on::work(Finds(place)), Records(self))
    }
}
/// Where this really is, and whether anything is there.
#[derive(Debug, Clone, PartialEq)]
struct Finds(Place);
impl Work for Finds {
    type Made = (Place, bool);
    const POOL: Pool = Pool::Files;
    const EFFECT: Effect = Effect::Looks;
    const AT_MOST: Duration = Duration::from_secs(30);
    fn work(self, outside: &mut dyn Outside) -> Result<Self::Made, Refusal> {
        image::at(outside.files(), &self.0, Last::Itself).map(|found| (found.real, found.is.is_some()))
    }
}
/// What is there a worker looks at once nobody else can be at that place, and with it at what broke off there ([`Start::settles`]).
#[derive(Debug, Clone, PartialEq)]
struct Records(LedgerRecord);
/// The last change that says what all of this place is.
pub(super) fn last_of(model: &Model, at: &Place) -> Option<Part> {
    let is_it = |(id, n): &Part| matches!(&model[Ledger].changes.get(id).expect("it is in effect").parts[*n as usize], Piece::Whole { at: its, .. } if its == at);
    undo::in_effect(model).into_iter().rev().find(is_it)
}
impl Step for Records {
    type Came = (Place, bool);
    type Reply = ChangeReply;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<(Place, bool), Refusal>) -> Outcome<ChangeReply> {
        let (at, is_there) = came?;
        let (settles, last) = (broken_at(cx.model, &at), last_of(cx.model, &at));
        if !is_there && last.is_none() && settles.is_none() {
            return Err(Refusal::new(ErrorCode::NotFound, format!("There is nothing at {}.", at.name())));
        }
        let words = |line: Option<Line>| line.map(|line| Words::new(line.as_str()));
        let row = Row { summary: words(self.0.summary), why: words(self.0.why), ..Row::new(cx, self.0.kind, "recorded") };
        let known = last.and_then(|part| expected(cx.model, part)).map(|(_, ours)| ours);
        let last = last.map(|(id, _)| id);
        let is_theirs = |id: &ChangeId| cx.model[Ledger].changes.get(id).is_some_and(Row::is_theirs);
        let start = Start { takes_from: last.into_iter().collect(), instead_of: last.filter(is_theirs), settles, ..Start::new(row, vec![Todo::Right { at, known }]) };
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
        Ok(ChangeReply { change: Some(came?), proposal: None }.into())
    }
}
