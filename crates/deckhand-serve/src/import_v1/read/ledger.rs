//! `ledger.json`: what Deckhand, its agents and the user changed in skills, instructions, plugins and notes, and the register of what
//! can be undone. The backups that it names stay in `ledger-backups/`.

use std::collections::BTreeSet;
use std::path::Path;

use deckhand_files::read::Links;
use sha2::{Digest, Sha256};

use super::fields::stored;
use super::{Found, Kind, Lost, MIB, Not, Unread, here, json_at};

pub const FILE: &str = "ledger.json";
const KIND: Kind = Kind { links: Links::Refuse, most: 8 * MIB, version: ("v", Some(1)) };

#[derive(Clone, Debug, PartialEq)]
pub struct Ledger {
    /// What there is, each as it was changed last.
    pub things: Vec<Thing>,
    pub changes: Vec<Change>,
    /// Missing: v1 never wrote one. **If it can't be read, nobody knows whether files are half old and half new.**
    pub undos: Found<Vec<Undo>>,
}

stored! {
    struct Saved {
        next_change_id: Option<i64>,
        entries: Option<Vec<Thing>>,
        changes: Option<Vec<Change>>,
        undo_v1: Option<String>,
    }
    struct Thing {
        /// Like `skill:release-notes`.
        id: String,
        kind: String,
        path: String,
        /// SHA-256, by v1's own rule for a file or a folder.
        hash: String,
        status: String,
        who: String,
        why: String,
        diff_summary: String,
        prev_hash: String,
        /// Names in `ledger-backups/`, of what it was before and is now.
        prev_snapshot_path: String,
        snapshot_path: String,
        last_oob: String,
        pre_oob_status: String,
        ts: i64,
        change_id: i64,
    }
    struct Change {
        change_id: i64,
        entry_id: String,
        kind: String,
        action: String,
        who: String,
        why: String,
        diff_summary: String,
        ts: i64,
        undoable: bool,
        linked_change_id: i64,
        group_id: i64,
    }
}

/// Files that were changed together, and are undone together.
#[derive(Clone, Debug, PartialEq)]
pub struct Undo {
    pub phase: Phase,
    /// What it says doesn't fit the rest of the ledger, or isn't there. v1 doesn't touch those files then.
    pub is_blocked: bool,
    pub members: Vec<Member>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Available,
    /// It can't be undone.
    Denied,
    /// It was begun, and nobody knows how far it came.
    Restoring,
    /// It was done, and the files are kept from every other change until somebody has looked at them.
    Held,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Member {
    pub change_id: i64,
    /// The thing's id. Empty: nothing in the ledger says whose change it was.
    pub id: String,
}

impl Undo {
    /// Some of its files can be old and some new.
    pub fn is_unfinished(&self) -> bool {
        self.is_blocked || !matches!(self.phase, Phase::Available | Phase::Denied)
    }
}

pub fn read(data: &Path) -> Found<Ledger> {
    here(|at| {
        let Saved { next_change_id, entries, changes, undo_v1 } = json_at(&data.join(FILE), KIND, at)?;
        at.needed("next_change_id", next_change_id);
        let (mut things, mut changes) = (at.needed("entries", entries), at.needed("changes", changes));
        let (mut ids, mut numbers) = (BTreeSet::new(), BTreeSet::new());
        for (number, thing) in things.iter_mut().enumerate() {
            at.within(format_args!("entries<{number}>"), |at| {
                if thing.id.is_empty() || !ids.insert(thing.id.clone()) {
                    at.lose("it has no id, or another one's");
                }
                if !numbers.insert(thing.change_id) && thing.change_id != 0 {
                    at.lose("another one says that it was changed last by the same change");
                }
                if !is_hash(&thing.hash) {
                    at.lose("its hash is none");
                }
                for name in [&mut thing.prev_snapshot_path, &mut thing.snapshot_path] {
                    if !is_backup(name) {
                        name.clear(); // (whoever opens it would go anywhere)
                        at.lose("the name of its backup is none");
                    }
                }
            });
        }
        at.retain("changes", &mut changes, "it doesn't say what was changed", |change| !change.entry_id.is_empty());
        let undos = match undo_v1 {
            // (it can be something else than a text)
            None if !at.lost.iter().any(|lost| lost.what == "undo_v1") => Err(Not::Missing),
            register => here(|_| {
                let undos = register.and_then(|register| undos(&register, &things, &changes));
                undos.ok_or_else(|| Not::Readable("the register of what can be undone is damaged".into()))
            }),
        };
        Ok(Ledger { things, changes, undos })
    })
}

/// The register: a hash of all that follows, then the groups with `;` between them. Each is a hash, a letter for its phase, and its
/// members. (Whether that hash is right, v1 asks before it undoes something. v2 doesn't undo anything of v1's.)
fn undos(register: &str, things: &[Thing], changes: &[Change]) -> Option<Vec<Undo>> {
    let (sum, groups) = register.split_at_checked(64)?;
    let mut seen = BTreeSet::new();
    let mut undo = |group: &str| {
        let (head, rows) = group.split_once(',')?;
        let (_, phase) = head.split_at_checked(64).filter(|(identity, _)| is_hash(identity))?;
        let phase = match phase.split_at_checked(1)? {
            ("A", "") => Phase::Available,
            ("D", "") => Phase::Denied,
            ("R", "") => Phase::Restoring,
            ("H" | "W", at) if at.parse().is_ok_and(|at: i64| at > 0) => Phase::Held,
            _ => return None,
        };
        let (mut members, mut fits) = (vec![], true);
        for row in rows.split(',') {
            let [number, act, action, before, after] = row.split(':').collect::<Vec<_>>().try_into().ok()?;
            let change_id = number.parse().ok().filter(|id| *id > 0)?;
            let is_below = |number: &str, end: u8| number.parse::<u8>().is_ok_and(|number| number < end);
            if !is_below(act, 6) || !is_below(action, 5) || !is_backup(before) || !is_backup(after) || !seen.insert(change_id) {
                return None;
            }
            let thing = things.iter().find(|thing| thing.change_id == change_id);
            // while it goes on, only the register has the names of the backups
            let named = if matches!(phase, Phase::Available | Phase::Denied) { (before, after) } else { ("", "") };
            fits &= thing.is_some_and(|thing| (&*thing.prev_snapshot_path, &*thing.snapshot_path) == named);
            let id = thing.map(|thing| &thing.id).or_else(|| Some(&changes.iter().find(|change| change.change_id == change_id)?.entry_id));
            members.push(Member { change_id, id: id.cloned().unwrap_or_default() });
        }
        Some(Undo { phase, is_blocked: phase != Phase::Denied && !fits, members })
    };
    if hash(groups) == sum { groups.split(';').map(&mut undo).collect() } else { None }
}

pub fn hash(text: impl AsRef<[u8]>) -> String {
    Sha256::digest(text).iter().map(|byte| format!("{byte:02x}")).collect()
}
fn is_hex(byte: u8) -> bool {
    matches!(byte, b'0'..=b'9' | b'a'..=b'f')
}
fn is_hash(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(is_hex)
}
/// (or none)
fn is_backup(name: &str) -> bool {
    name.is_empty() || name.len() <= 64 && name.strip_suffix(".bak").is_some_and(|name| !name.is_empty() && name.bytes().all(|byte| byte == b'-' || is_hex(byte)))
}

impl Unread for Vec<Undo> {
    fn unread(&self, name: &str, to: &mut Vec<Lost>) {
        for member in self.iter().filter(|undo| undo.is_unfinished()).flat_map(|undo| &undo.members) {
            let why = "an Undo that it was part of didn't come to its end, so some files can be old and some new";
            to.push(Lost { what: format!("{name}: {} (change {})", member.id, member.change_id), why: why.into() });
        }
    }
}
impl Unread for Ledger {
    fn unread(&self, name: &str, to: &mut Vec<Lost>) {
        self.undos.unread(name, to);
    }
}
