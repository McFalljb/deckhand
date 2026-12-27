//! What the ledger promises.
//!
//! - [`whole`]: every short run of changes, undos and somebody else's edits, with everything that can break in the middle of each: at the
//!   end each place has the text that whole changes give it, or the change says which part hasn't.
//! - [`meddles`]: somebody else at the places of a change that broke off, in every moment until it is back.
//! - [`trace`]: an undo of several that is killed again and again.
//! - [`single`]: what those don't show.
//! - [`grants`]: what the user lets agents change without being asked: whom, what, for how long, and how all of it goes back.
//! - [`proposals`]: an agent's ask about a library item that lasts until the user approves or dismisses it.
//! - [`history`]: what the user chose for agents is a change like any other.
//! - [`effect`]: what is in effect, worked out in another way, for each of them.

pub(super) mod effect;
mod grants;
mod history;
mod meddles;
mod proposals;
mod single;
mod trace;
mod whole;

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
        library::{LedgerCheck, LedgerCheckReply, LedgerKind, LedgerList, LedgerRecord, LedgerReply, LedgerRow, LedgerState, LedgerUndo, UndoWhat},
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

use super::{
    Change, Image, Ledger, Part, Row, change, chosen, is_open,
    testing::{answered, is_well, one, rests, since, undoes},
};
use crate::{
    engine::{
        Cx,
        io::files::{New, NewFile, NewFolder},
        testing::{Desk, Ends, HOME, Heard, Someone, is_on},
    },
    limits::BACK_AGAIN,
    model::place::{Place, Way},
    probe::{self, Rest},
};

/// Where the ledger keeps what it needs.
const KEEPING: &str = ".local/share/deckhand/v2/ledger";

/// Workers do one part after the other, until all are done, or one can't be, or the core is killed.
fn acts(desk: &mut Desk) {
    let cores = desk.cores();
    while desk.cores() == cores && desk.is_at_work("Act(") {
        desk.works("Act(");
    }
}
/// A change of files that a script can't say. `then`: the rest of a script.
fn begin_to_change(cx: &mut Cx<'_>, what: Change, then: &str) -> Result<(), Refusal> {
    let on = change(cx, what)?;
    cx.begin(on, Rest::new(then))
}
/// Has a script run to its end.
fn runs(desk: &mut Desk, who: &mut Someone, script: &str) -> Result<(), ErrorCode> {
    desk.runs(who, script);
    rests(desk);
    answered(desk, who).expect("it is answered").map(drop)
}
fn list(desk: &mut Desk, who: &mut Someone) -> LedgerReply {
    desk.asks(who, LedgerList { kind: None, limit: None, after: None });
    answered(desk, who).unwrap().unwrap().read::<LedgerList>().unwrap()
}
fn row(desk: &mut Desk, who: &mut Someone, id: ChangeId) -> LedgerRow {
    list(desk, who).changes.into_iter().find(|row| row.change == id).expect("it is listed")
}
fn ledger(desk: &Desk) -> &Ledger {
    &desk.model()[Ledger]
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

/// Whoever adds a limit names the test that shows what happens when it is full, each package its own.
/// (`scripts/check-rust-domains.py` wants every one of them named.)
const _: fn(crate::limits::Which) -> fn() = |of| {
    use crate::limits::Which as W;
    match of {
        W::CHANGES_KEPT_MAX | W::LAST_CHANGES_MAX => single::of_too_many_changes_the_oldest_goes_with_what_was_kept,
        W::PARTS_MAX | W::KEPT_TEXT_BYTES_MAX | W::HASHED_FILE_BYTES_MAX | W::FOLDER_BYTES_MAX | W::FOLDER_ENTRIES_MAX | W::FOLDER_DEPTH_MAX => single::what_is_too_large_to_be_kept_isnt_changed,
        W::CHANGE_WAIT => single::whoever_waits_too_long_doesnt_have_it,
        W::GRANTS_MAX => grants::of_too_many_grants_the_oldest_that_is_over_goes,
        W::GRANT_TARGETS_MAX => grants::a_grant_says_whom_and_what_it_is_for,
        W::GROUPS_MAX => grants::of_too_many_groups_the_oldest_goes,
        W::GROUP_IDLE => grants::a_run_of_changes_is_one_group,
        W::PAIRED_LATELY => grants::a_browser_gives_only_just_after_it_was_paired,
        W::PROPOSAL_COMMAND_BYTES_MAX | W::PROPOSALS_MAX | W::PROPOSALS_BYTES_MAX | W::REJECTIONS_MAX | W::REJECTIONS_BYTES_MAX => proposals::proposal_and_rejection_limits_are_enforced,
        W::BACK_AGAIN => single::what_cant_go_back_is_tried_again,
    }
};
