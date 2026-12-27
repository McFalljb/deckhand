//! Changes in a script of the tests, and whoever waits until they are done. For the tests of this domain and of those above it.

use std::time::Duration;

use deckhand_engine::engine::testing::{Desk, Someone};
use deckhand_protocol::{
    command::{
        desk::Done,
        library::{LedgerKind, LedgerUndo, UndoChange, UndoReply, UndoSince, UndoWhat},
    },
    error::{ErrorCode, Refusal},
    id::ChangeId,
    message::{CoreMessage, Final, Finished, ResultMessage, Said},
    text::{Line, Wall},
};

use super::{Change, Image, Part, change, chosen};
use crate::{
    engine::{
        Cx, Outcome, Step,
        io::{
            Effect, Outside, Pool, Slot, Work,
            files::{Found, Item, Last, New, NewFile, NewFolder},
        },
        on,
        testing::probe::{Probe, Word, a_script, go_on},
    },
    model::place::{Place, Way, Words},
};

// ---- what a script says

/// The words of a script that are about this domain.
pub fn says(cx: &mut Cx<'_>, what: &str, with: &str, rest: &str) -> Word {
    let two = || with.split_once(' ').unwrap_or((with, ""));
    match what {
        // (something that is only in the store, and that an undo sets back)
        "choose" => {
            let before = cx.model[Probe].row(two().0).unwrap_or("-").to_string();
            cx.model[Probe].set(two().0, two().1);
            let what = Line::new(two().0).unwrap();
            chosen(cx, LedgerKind::Prompt, Line::new("chosen").unwrap(), what, None, |_| a_script(&format!("choose {} {before}", two().0)));
        }
        // (`change /w/a:x>y & /w/n~old>new`: see `parts`. With `purge` nothing of it is kept)
        "change" | "purge" if with.contains("=>") => return Word::Ends(cx.wait(on::work(Sees(with.into())), Changes { what: format!("{what} {with}"), rest: rest.into() })),
        "change" | "purge" => return Word::Ends(changes(cx, what == "change", with, vec![], rest)),
        _ => return Word::Unknown,
    }
    Word::Said
}
/// What a script wants changed, in parts with ` & ` between them. `/w/a:x>y`: a file that says x is to say y, where `-` is nothing and
/// `{a=x,b/c=y}` a folder with these files. `/w/n~x>y`: one line of a file. `/w/a=>/w/b`: it moves, as somebody `saw` it.
fn parts(text: &str, saw: Vec<Item>) -> Vec<Part> {
    let place = |path: &str| Place::new(path).unwrap();
    let line = |text: &str| (text != "-").then(|| text.as_bytes().into());
    let mut saw = saw.into_iter();
    let part = |part: &str| {
        if let Some((_, to)) = part.split_once("=>") {
            return Part::Move { item: saw.next().expect("it was looked at"), to: place(to) };
        }
        let (what, to) = part.split_once('>').expect("what it is to be");
        if let Some((at, was)) = what.split_once(':') {
            let was = new(was).map_or(Image::Nothing, |new| Image::of_new(&new));
            return Part::Whole { at: place(at), was, to: new(to) };
        }
        let (at, was) = what.split_once('~').expect("a kind of part");
        Part::Line { at: place(at), was: line(was), to: line(to) }
    };
    text.split(" & ").map(part).collect()
}
fn new(text: &str) -> Option<New> {
    let file = |text: &str| NewFile { text: text.as_bytes().into(), mode: 0o644 };
    let all = text.strip_prefix('{').and_then(|all| all.strip_suffix('}'));
    let files = |all: &str| all.split(',').filter_map(|one| one.split_once('=')).map(|(way, text)| (Way::new(way).unwrap(), file(text))).collect();
    match (text, all) {
        ("-", _) => None,
        (_, Some(all)) => Some(New::Folder(NewFolder { mode: 0o755, files: files(all) })),
        _ => Some(New::File(file(text))),
    }
}
/// The rest of a script that changes files. The row `kind` says what they are.
fn changes(cx: &mut Cx<'_>, is_kept: bool, text: &str, saw: Vec<Item>, rest: &str) -> Outcome<Done> {
    let kind = if cx.model[Probe].row("kind") == Some("settings") { LedgerKind::Settings } else { LedgerKind::Skill };
    let (action, summary) = (Line::new("saved").unwrap(), Some(Words::new(text)));
    let on = change(cx, Change { kind, action, summary, why: None, parts: parts(text, saw), is_kept })?;
    go_on(cx, on, rest)
}
#[derive(Debug, Clone, PartialEq)]
struct Changes {
    what: String,
    rest: String,
}
impl Step for Changes {
    type Came = Vec<Item>;
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Vec<Item>, Refusal>) -> Outcome<Done> {
        let (how, text) = self.what.split_once(' ').expect("it has parts");
        changes(cx, how == "change", text, came?, &self.rest)
    }
}
/// What is to move, as it is now.
#[derive(Debug, PartialEq)]
struct Sees(String);
impl Work for Sees {
    type Made = Vec<Item>;
    const POOL: Pool = Pool::Files;
    const EFFECT: Effect = Effect::Looks;
    const AT_MOST: Duration = Duration::from_secs(20);
    fn work(self, outside: &mut dyn Outside) -> Result<Vec<Item>, Refusal> {
        let mut seen = vec![];
        for (from, _) in self.0.split(" & ").filter_map(|part| part.split_once("=>")) {
            let Found { real, is } = outside.files().at(&Place::new(from).unwrap(), Last::Itself)?;
            seen.push(Item { at: real, is: is.ok_or_else(|| Refusal::new(ErrorCode::NotFound, "Nothing is there to be moved."))? });
        }
        Ok(seen)
    }
}

// ---- whoever asks

/// Every worker ends, and what is due now is done, until nothing is left to do.
pub fn rests(desk: &mut Desk) {
    for _ in 0..200 {
        let next: Option<Slot> = desk.there.0.borrow().jobs.keys().next().copied();
        match next {
            Some(slot) if !desk.there.0.borrow().is_dead => {
                let cores = desk.cores();
                desk.works_in(slot, false);
                // (it is killed once, and the next core finds a disk that works)
                if desk.cores() > cores {
                    is_well(desk);
                }
            }
            _ => {
                desk.later(Duration::ZERO);
                if desk.there.0.borrow().jobs.is_empty() || desk.there.0.borrow().is_dead {
                    return;
                }
            }
        }
    }
    panic!("it never rests: {:?}", desk.there.0.borrow().jobs);
}
/// Nothing goes wrong any more. Whether all went well.
pub(super) fn is_well(desk: &Desk) -> bool {
    let world = desk.there.0.borrow();
    world.machine.iter().for_each(|(_, steps)| steps.forget());
    world.files.is_well()
}
/// What somebody was told in the end, if they were.
pub(super) fn answered(desk: &mut Desk, who: &mut Someone) -> Option<Result<Final, ErrorCode>> {
    let mut answers = desk.hears(who).into_iter().filter_map(|message| match message {
        CoreMessage::Result(ResultMessage { result: Said::Final(it), .. }) => Some(it.answer),
        CoreMessage::Finished(Finished { answer, .. }) => Some(answer),
        _ => None,
    });
    answers.next_back().map(|answer| match answer {
        Final::Refused(refused) => Err(refused.refusal.code()),
        ok => Ok(ok),
    })
}
pub fn undoes(desk: &mut Desk, who: &mut Someone, what: UndoWhat) -> Result<UndoReply, ErrorCode> {
    desk.asks(who, LedgerUndo { what });
    rests(desk);
    answered(desk, who).expect("it is answered").map(|answer| answer.read::<LedgerUndo>().unwrap())
}
pub fn one(change: ChangeId) -> UndoWhat {
    UndoWhat::Change(UndoChange { change })
}
pub fn since(since: Wall) -> UndoWhat {
    UndoWhat::Since(UndoSince { since })
}
