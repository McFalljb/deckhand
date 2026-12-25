//! What the ledger promises.
//!
//! - [`whole`]: every short run of changes, undos and somebody else's edits, with everything that can break in the middle of each: at the
//!   end each place has the text that whole changes give it, or the change says which part hasn't.
//! - [`single`]: what that doesn't show.

mod single;
mod whole;

pub use single::*;

use std::collections::BTreeSet;

use deckhand_protocol::{
    command::library::{LedgerList, LedgerReply, LedgerRow, LedgerUndo, UndoChange, UndoReply, UndoSince, UndoWhat},
    error::ErrorCode,
    id::ChangeId,
    message::{CoreMessage, Final, Finished, ResultMessage, Said},
    text::Wall,
};

use super::{Ledger, Row, Stands};
use crate::engine::{
    io::Slot,
    testing::{Desk, HOME, Heard, Someone},
};

/// Where the ledger keeps what it needs.
const KEEPING: &str = ".local/share/deckhand/v2/ledger";

/// Every worker ends, and what is due now is done, until nothing is left to do.
fn rests(desk: &mut Desk) {
    for _ in 0..200 {
        let next: Option<Slot> = desk.there.0.borrow().jobs.keys().next().copied();
        match next {
            Some(slot) if !desk.there.0.borrow().is_dead => {
                let cores = desk.cores();
                desk.works_in(slot, false);
                // (it is killed once, and the next core finds a disk that works)
                if desk.cores() > cores {
                    let files = desk.there.0.borrow().files.clone();
                    files.is_well();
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
/// What somebody was told in the end, if they were.
fn answered(desk: &mut Desk, who: &mut Someone) -> Option<Result<Final, ErrorCode>> {
    let answers = desk.hears(who).into_iter().filter_map(|message| match message {
        CoreMessage::Result(ResultMessage { result: Said::Final(it), .. }) => Some(it.answer),
        CoreMessage::Finished(Finished { answer, .. }) => Some(answer),
        _ => None,
    });
    answers.last().map(|answer| match answer {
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
fn undoes(desk: &mut Desk, who: &mut Someone, what: UndoWhat) -> Result<UndoReply, ErrorCode> {
    desk.asks(who, LedgerUndo { what });
    rests(desk);
    answered(desk, who).expect("it is answered").map(|answer| answer.read::<LedgerUndo>().unwrap())
}
fn one(change: ChangeId) -> UndoWhat {
    UndoWhat::Change(UndoChange { change })
}
fn since(at: i64) -> UndoWhat {
    UndoWhat::Since(UndoSince { since: Wall::at(at) })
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
fn puts(desk: &Desk, path: &str, text: &str) {
    desk.there.0.borrow().files.put(path, text);
}
/// The text of a file, or `-`.
fn text(desk: &Desk, path: &str) -> String {
    desk.there.0.borrow().files.get(path).map_or("-".into(), |text| String::from_utf8(text).unwrap())
}
fn tree(desk: &Desk) -> Vec<String> {
    desk.there.0.borrow().files.tree("/w")
}
/// The folders that the ledger has on the disk.
fn kept(desk: &Desk) -> BTreeSet<String> {
    let files = &desk.there.0.borrow().files;
    let folder = format!("{HOME}/{KEEPING}");
    if files.real(&folder).is_none() {
        return BTreeSet::new();
    }
    let all = files.tree(&folder);
    let folders: BTreeSet<_> = all.iter().filter_map(|line| line.split_once("/ ")).map(|(way, _)| way).filter(|way| !way.contains('/')).map(String::from).collect();
    // (a core that is killed in the very moment in which it makes one leaves an empty one without a name)
    let is_nothing = |way: &String| way.starts_with(".tmp-") && !all.iter().any(|line| line.starts_with(&format!("{way}/")) && !line.starts_with(&format!("{way}/ ")));
    folders.into_iter().filter(|way| !is_nothing(way)).collect()
}
/// What holds once nothing is left to do: the ledger has a folder for each change that needs one, and no other.
fn is_at_rest(desk: &Desk) {
    let ledger = ledger(desk);
    assert!(ledger.begun.is_empty() && ledger.unneeded.is_empty(), "something is still begun: {:?} {:?}", ledger.begun.iter().collect::<Vec<_>>(), ledger.unneeded.iter().collect::<Vec<_>>());
    let needed: BTreeSet<_> = ledger.changes.iter().filter_map(|(_, row)| row.kept.clone()).collect();
    assert_eq!(kept(desk), needed);
}
fn is_open(row: &Row) -> bool {
    matches!(row.stands, Stands::UnderWay { .. })
}
const _: fn() -> Heard = || Heard::Done;
