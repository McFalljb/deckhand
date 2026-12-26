//! What the ledger promises.
//!
//! - [`whole`]: every short run of changes, undos and somebody else's edits, with everything that can break in the middle of each: at the
//!   end each place has the text that whole changes give it, or the change says which part hasn't.
//! - [`meddles`]: somebody else at the places of a change that broke off, in every moment until it is back.
//! - [`trace`]: an undo of several that is killed again and again.
//! - [`single`]: what those don't show.
//! - [`effect`]: what is in effect, worked out in another way, for each of them.

pub(super) mod effect;
mod meddles;
mod single;
mod trace;
mod whole;

pub use single::*;

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};

use deckhand_protocol::{
    caller::AgentRole,
    command::{
        Command,
        desk::{ConfirmAccept, RequestCancel},
        library::{LedgerCheck, LedgerCheckReply, LedgerKind, LedgerList, LedgerRecord, LedgerReply, LedgerRow, LedgerState, LedgerUndo, UndoChange, UndoReply, UndoSince, UndoWhat},
    },
    error::{ErrorCode, Refusal},
    id::{AgentId, ChangeId, ProjectId, RequestId},
    limits::LINE_CHARS_MAX,
    message::{CoreMessage, Final, Finally, Finished, ResultMessage, Said},
    number::Positive,
    policy::{Control, Level, PolicyChange, PolicyControl, PolicyReach, Reach},
    text::{FileArg, Line, Wall},
    view::{Asked, ViewName},
};

use super::{Change, Image, Ledger, Part, Row, UndoneBy, chosen, is_open};
use crate::{
    engine::{
        io::{
            Slot,
            files::{New, NewFile, NewFolder},
        },
        testing::{Desk, Ends, HOME, Heard, Someone, is_on},
    },
    limits::BACK_AGAIN,
    model::place::{Place, Way},
    probe,
};

/// Where the ledger keeps what it needs.
const KEEPING: &str = ".local/share/deckhand/v2/ledger";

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
                desk.later(std::time::Duration::ZERO);
                if desk.there.0.borrow().jobs.is_empty() || desk.there.0.borrow().is_dead {
                    return;
                }
            }
        }
    }
    panic!("it never rests: {:?}", desk.there.0.borrow().jobs);
}
/// Workers do one part after the other, until all are done, or one can't be, or the core is killed.
fn acts(desk: &mut Desk) {
    let cores = desk.cores();
    while desk.cores() == cores && desk.is_at_work("Act(") {
        desk.works("Act(");
    }
}
/// What somebody was told in the end, if they were.
fn answered(desk: &mut Desk, who: &mut Someone) -> Option<Result<Final, ErrorCode>> {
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
/// Has a script run to its end.
fn runs(desk: &mut Desk, who: &mut Someone, script: &str) -> Result<(), ErrorCode> {
    desk.runs(who, script);
    rests(desk);
    answered(desk, who).expect("it is answered").map(drop)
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
fn list(desk: &mut Desk, who: &mut Someone) -> LedgerReply {
    desk.asks(who, LedgerList { kind: None, limit: None, after: None });
    answered(desk, who).unwrap().unwrap().read::<LedgerList>().unwrap()
}
fn row(desk: &mut Desk, who: &mut Someone, id: ChangeId) -> LedgerRow {
    list(desk, who).changes.into_iter().find(|row| row.change == id).expect("it is listed")
}
fn ledger(desk: &Desk) -> &Ledger {
    &desk.model().ledger
}
fn changes(desk: &Desk) -> Vec<(ChangeId, Row)> {
    ledger(desk).changes.iter().map(|(id, row)| (*id, row.clone())).collect()
}
fn last(desk: &Desk) -> ChangeId {
    changes(desk).pop().expect("there is one").0
}
/// The folder for the files, if they are this machine's.
fn machine(desk: &Desk) -> Option<PathBuf> {
    desk.there.0.borrow().machine.as_ref().map(|(root, _)| root.clone())
}
/// Nothing goes wrong any more. Whether all went well.
fn is_well(desk: &Desk) -> bool {
    let world = desk.there.0.borrow();
    world.machine.iter().for_each(|(_, steps)| steps.forget());
    world.files.is_well()
}
fn puts(desk: &Desk, path: &str, text: &str) {
    let Some(root) = machine(desk) else { return desk.there.0.borrow().files.put(path, text) };
    let at = root.join(&path[1..]);
    fs::create_dir_all(at.parent().unwrap()).unwrap();
    fs::write(at, text).unwrap();
}
/// The text of a file, or `-`.
fn text(desk: &Desk, path: &str) -> String {
    desk.there.0.borrow().files.get(path).map_or("-".into(), |text| String::from_utf8(text).unwrap())
}
fn tree(desk: &Desk) -> Vec<String> {
    lines(desk, "/w")
}
/// As `Disk::tree` has it.
fn lines(desk: &Desk, path: &str) -> Vec<String> {
    fn all_in(root: &Path, folder: &Path, into: &mut Vec<String>) {
        for entry in fs::read_dir(folder).unwrap() {
            let (at, is) = entry.map(|entry| (entry.path(), entry.metadata().unwrap())).unwrap();
            // (what others may is the mask's of whoever runs this)
            let (way, owner) = (at.strip_prefix(root).unwrap().display(), is.permissions().mode() & 0o700);
            let mode = owner | (owner >> 3 | owner >> 6) & 0o055;
            if is.is_dir() {
                into.push(format!("{way}/ {mode:o}"));
                all_in(root, &at, into);
            } else {
                into.push(format!("{way} {mode:o}: {}", fs::read_to_string(&at).unwrap()));
            }
        }
    }
    let Some(root) = machine(desk).map(|root| root.join(&path[1..])) else { return desk.there.0.borrow().files.tree(path) };
    let mut all = vec![];
    all_in(&root, &root, &mut all);
    all.sort();
    all
}
/// The folders that the ledger has on the disk.
fn kept(desk: &Desk) -> BTreeSet<String> {
    let folder = format!("{HOME}/{KEEPING}");
    let is_there = machine(desk).map_or_else(|| desk.there.0.borrow().files.real(&folder).is_some(), |root| root.join(&folder[1..]).exists());
    if !is_there {
        return BTreeSet::new();
    }
    let all = lines(desk, &folder);
    let folders: BTreeSet<_> = all.iter().filter_map(|line| line.split_once("/ ")).map(|(way, _)| way).filter(|way| !way.contains('/')).map(String::from).collect();
    // (a core that is killed in the very moment in which it makes one leaves an empty one without a name)
    let is_nothing = |way: &String| way.starts_with(".tmp-") && !all.iter().any(|line| line.starts_with(&format!("{way}/")) && !line.starts_with(&format!("{way}/ ")));
    folders.into_iter().filter(|way| !is_nothing(way)).collect()
}
/// What holds once nothing is left to do: the ledger has a folder for each change that needs one, and no other.
pub fn is_at_rest(desk: &Desk) {
    let ledger = ledger(desk);
    assert!(ledger.begun.is_empty() && ledger.unneeded.is_empty(), "something is still begun: {:?} {:?}", ledger.begun.iter().collect::<Vec<_>>(), ledger.unneeded.iter().collect::<Vec<_>>());
    let needed: BTreeSet<_> = ledger.changes.iter().filter_map(|(_, row)| row.kept.clone()).collect();
    assert_eq!(kept(desk), needed);
}
