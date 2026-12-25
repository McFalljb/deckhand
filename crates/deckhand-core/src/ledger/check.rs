//! Whether everything is still as the changes left it, and what the user says is right as it is.

use std::time::Duration;

use deckhand_protocol::{
    command::library::{ChangeReply, ChangedOutside, LedgerCheck, LedgerCheckReply, LedgerKind, LedgerRecord},
    error::{ErrorCode, Refusal},
    text::{Line, Sha256},
};

use super::{
    Image, Ledger, News, Piece, Row, Stands,
    change::{is_open, settle},
    image::{hash, look, read},
    is_within,
    undo::{self, Part},
};
use crate::{
    engine::{
        Cx, Handle, Outcome, Step,
        io::{
            Effect, Outside, Pool, Work,
            files::{Files, Last},
        },
        on,
    },
    limits::HASHED_FILE_BYTES_MAX,
    model::place::Place,
};

/// So often is it looked at again, if changes were under way in the meantime.
const CHECK_TRIES: u32 = 3;

/// What is at these places. Of a line: whether it is in the file, and else what the file is.
#[derive(Debug, Clone, PartialEq)]
struct Compare(Vec<(Place, Is)>);
#[derive(Debug, Clone, Copy, PartialEq)]
enum Is {
    Whole(Image),
    Has(Sha256),
    HasNot(Sha256),
}
/// `None`: it is as it should be.
type Differs = Result<Option<Image>, Refusal>;
impl Work for Compare {
    type Made = Vec<Differs>;
    const POOL: Pool = Pool::Files;
    const EFFECT: Effect = Effect::Looks;
    const AT_MOST: Duration = Duration::from_secs(60);
    fn work(self, outside: &mut dyn Outside) -> Result<Self::Made, Refusal> {
        let mut made = vec![];
        for (at, is) in &self.0 {
            if outside.cancelled() {
                return Err(Refusal::new(ErrorCode::Timeout, "There is too much to look at."));
            }
            made.push(compare(outside.files(), at, *is));
        }
        Ok(made)
    }
}
fn compare(files: &mut dyn Files, at: &Place, is: Is) -> Differs {
    let (line, has) = match is {
        Is::Whole(image) => return Ok(Some(look(files, at, Last::Itself)?.image).filter(|now| *now != image)),
        Is::Has(line) => (line, true),
        Is::HasNot(line) => (line, false),
    };
    let text = match files.at(at, Last::Itself)?.is {
        Some(_) => Some(read(files, at, HASHED_FILE_BYTES_MAX)?),
        None => None,
    };
    let stands = text.as_ref().is_some_and(|text| text.split(|byte| *byte == b'\n').any(|its| hash(its) == line));
    Ok((stands != has).then(|| text.map_or(Image::Nothing, |text| Image::of_text(&text))))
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
fn expected(row: &Row, part: u32) -> Option<(Place, Is)> {
    match row.parts.get(part as usize)? {
        Piece::Whole { at, is, .. } => Some((at.clone(), Is::Whole(*is))),
        Piece::Line { at, was, is, .. } => Some((at.clone(), is.map_or_else(|| Is::HasNot(was.expect("one of them")), Is::Has))),
        // (what somebody does with it there is theirs, and an undo takes it as it is)
        Piece::Moved { .. } | Piece::Choice { .. } => None,
    }
}
/// How often a worker has begun or ended a change of files in this core.
fn worked(cx: &Cx<'_>) -> u64 {
    cx.model.ledger.worked.get(&()).copied().unwrap_or(0)
}
impl Checks {
    /// Every part that counts now, and isn't about to change.
    fn all(&self, cx: &Cx<'_>) -> Vec<(Part, (Place, Is))> {
        let changes = &cx.model.ledger.changes;
        let is_asked = |row: &Row, at: &Place| self.kind.is_none_or(|kind| kind == row.kind) && self.only.as_ref().is_none_or(|only| is_within(only, at) || is_within(at, only));
        let mut all: Vec<(Part, (Place, Is))> = vec![];
        for (id, part) in undo::in_effect(cx.model).into_iter().rev() {
            let row = changes.get(&id).expect("it is in effect");
            let Some((at, is)) = expected(row, part) else { continue };
            // (an undo and what shows under it again say the same)
            if is_asked(row, &at) && !is_open(cx.model, &at) && !all.iter().any(|(_, other)| *other == (at.clone(), is)) {
                all.push(((id, part), (at, is)));
            }
        }
        all.sort_by_key(|(part, _)| *part);
        all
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
        let (mut checked, mut changed_outside) = (0u32, vec![]);
        for ((id, part), differs) in self.parts.into_iter().zip(came) {
            // (what can't be read isn't gone)
            let (true, Ok(now)) = (in_effect.contains(&(id, part)), differs) else { continue };
            checked += 1;
            let row = cx.model.ledger.changes.get(&id).expect("it is in effect");
            let mut outside: Vec<_> = row.outside.iter().filter(|(n, _)| *n != part).copied().collect();
            outside.extend(now.map(|now| (part, now)));
            outside.sort_by_key(|(n, _)| *n);
            if let Some(now) = now {
                let its = &row.parts[part as usize];
                let path = Line::cleaned(&cx.see().named(its.places().next().expect("it is a place")));
                changed_outside.push(ChangedOutside { path, kind: row.kind, expected: its.hashes().1, now: (now != Image::Nothing).then(|| now.hash()) });
            }
            if row.outside != outside {
                cx.model.ledger.changes.change(&id).expect("just looked").outside = outside;
            }
        }
        Ok(LedgerCheckReply { checked: checked.into(), changed_outside }.into())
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
impl Step for Records {
    type Came = (Place, Image);
    type Reply = ChangeReply;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<(Place, Image), Refusal>) -> Outcome<ChangeReply> {
        let (at, is) = came?;
        if self.begun != worked(cx) {
            return Err(Refusal::new(ErrorCode::Busy, "Something was changed here in the same moment. Look at it again."));
        }
        // What a broken change has left there isn't open any more.
        let closed = settle(cx, &at);
        if is_open(cx.model, &at) {
            return Err(Refusal::new(ErrorCode::Busy, format!("Another change of {} isn't over yet.", at.name())));
        }
        // (nobody asks what it was before any more)
        let is_its = |row: &Row, n: u32| row.parts[n as usize].places().any(|its| *its == at);
        let asks: Vec<_> = cx.model.ledger.changes.iter().filter(|(_, row)| row.outside.iter().any(|(n, _)| is_its(row, *n))).map(|(id, _)| *id).collect();
        for id in asks {
            let row = cx.model.ledger.changes.change(&id).expect("just looked");
            let outside = std::mem::take(&mut row.outside);
            row.outside = outside.into_iter().filter(|(n, _)| !is_its(row, *n)).collect();
        }
        let last = undo::in_effect(cx.model).into_iter().rev().find_map(|(id, n)| match &cx.model.ledger.changes.get(&id)?.parts[n as usize] {
            Piece::Whole { at: its, is, .. } if *its == at => Some((id, *is)),
            _ => None,
        });
        if let Some((change, was)) = last
            && was == is
            && !closed
        {
            // (it is as the last change left it, so there is nothing to write down)
            return Ok(ChangeReply { change }.into());
        }
        let was = last.map_or(Image::Nothing, |(_, was)| was);
        if was == is && is == Image::Nothing && !closed {
            return Err(Refusal::new(ErrorCode::NotFound, format!("There is nothing at {}.", at.name())));
        }
        let change = cx.new_id();
        let words = |line: Option<Line>| line.map(|line| crate::model::place::Words::new(line.as_str()));
        let row = Row {
            kind: self.what.kind,
            action: Line::new("recorded").expect("a word"),
            summary: words(self.what.summary),
            why: words(self.what.why),
            by: cx.caller.clone(),
            at: cx.now().wall,
            stands: Stands::Done,
            parts: vec![Piece::Whole { at, was, is, from: None, folders: vec![] }],
            kept: None,
            undoes: None,
            outside: vec![],
        };
        Ledger::add(cx, change, row);
        cx.tell(News::Changed(change));
        Ok(ChangeReply { change }.into())
    }
}
