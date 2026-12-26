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
        next_change_id: i64,
        entries: Vec<Thing>,
        changes: Vec<Change>,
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
    Held {
        from_a_browser: bool,
        at: i64,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Member {
    pub change_id: i64,
    /// The thing's id. Empty: nothing in the ledger says whose change it was.
    pub id: String,
    /// Names in `ledger-backups/`.
    pub before: String,
    pub after: String,
}

impl Undo {
    /// Some of its files can be old and some new.
    pub fn is_unfinished(&self) -> bool {
        self.is_blocked || !matches!(self.phase, Phase::Available | Phase::Denied)
    }
}

pub fn read(data: &Path) -> Found<Ledger> {
    here(|at| {
        let Saved { entries: mut things, mut changes, undo_v1, .. } = json_at(&data.join(FILE), KIND, at)?;
        let mut ids = BTreeSet::new();
        for (number, thing) in things.iter_mut().enumerate() {
            at.within(format_args!("entries<{number}>"), |at| {
                if thing.id.is_empty() || !ids.insert(thing.id.clone()) {
                    at.lose("it has no id, or another one's");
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

/// The register: a hash of all that follows, then the groups with `;` between them. Each is a hash of what its files were when it was made,
/// a letter for its phase, and its members.
fn undos(register: &str, things: &[Thing], changes: &[Change]) -> Option<Vec<Undo>> {
    let (sum, groups) = register.split_at_checked(64)?;
    let mut seen = BTreeSet::new();
    let mut undo = |group: &str| {
        let (head, rows) = group.split_once(',')?;
        let (identity, phase) = head.split_at_checked(64).filter(|(identity, _)| is_hash(identity))?;
        let phase = match phase.split_at_checked(1)? {
            ("A", "") => Phase::Available,
            ("D", "") => Phase::Denied,
            ("R", "") => Phase::Restoring,
            (by @ ("H" | "W"), at) => Phase::Held { from_a_browser: by == "W", at: at.parse().ok().filter(|at| *at > 0)? },
            _ => return None,
        };
        let (mut members, mut seal, mut fits) = (vec![], String::from("deckhand-undo-v1:"), true);
        for row in rows.split(',') {
            let [number, act, action, before, after] = row.split(':').collect::<Vec<_>>().try_into().ok()?;
            let (change_id, act, action) = (number.parse().ok().filter(|id| *id > 0)?, act.parse::<u8>().ok().filter(|act| *act < 6)?, action.parse::<u8>().ok().filter(|action| *action < 5)?);
            if !is_backup(before) || !is_backup(after) || !seen.insert(change_id) {
                return None;
            }
            let thing = things.iter().find(|thing| thing.change_id == change_id);
            // while it goes on, only the register has the names of the backups
            let named = if matches!(phase, Phase::Available | Phase::Denied) { (before, after) } else { ("", "") };
            fits &= thing.is_some_and(|thing| (&*thing.prev_snapshot_path, &*thing.snapshot_path) == named);
            if let Some(thing) = thing {
                seal += &format!("{act}:{action}:{}", as_v1_writes(&Thing { prev_snapshot_path: before.into(), snapshot_path: after.into(), ..thing.clone() }));
            }
            let id = thing.map(|thing| &thing.id).or_else(|| Some(&changes.iter().find(|change| change.change_id == change_id)?.entry_id));
            members.push(Member { change_id, id: id.cloned().unwrap_or_default(), before: before.into(), after: after.into() });
        }
        Some(Undo { phase, is_blocked: phase != Phase::Denied && !(fits && hash(&seal) == identity), members })
    };
    if hash(groups) == sum { groups.split(';').map(&mut undo).collect() } else { None }
}

/// Byte for byte: the hash of a group is one of these.
fn as_v1_writes(thing: &Thing) -> String {
    let mut text = String::from("{");
    let mut put = |key: &str, value: &str| {
        text += &format!("\"{key}\":\"");
        for letter in value.chars() {
            match letter {
                '"' | '\\' => text.extend(['\\', letter]),
                '\n' => text += "\\n",
                '\r' => text += "\\r",
                '\t' => text += "\\t",
                '\0'..' ' | '\u{7f}' | '\u{2028}' | '\u{2029}' => text += &format!("\\u{:04x}", u32::from(letter)),
                letter => text.push(letter),
            }
        }
        text += "\",";
    };
    for (key, value) in [("id", &thing.id), ("kind", &thing.kind), ("path", &thing.path), ("hash", &thing.hash), ("status", &thing.status), ("who", &thing.who), ("why", &thing.why)] {
        put(key, value);
    }
    put("diff_summary", &thing.diff_summary);
    put("prev_hash", &thing.prev_hash);
    put("prev_snapshot_path", &thing.prev_snapshot_path);
    let before = Some(&thing.pre_oob_status).filter(|before| thing.status == "out_of_band" && *before != "active");
    for (key, value) in [("snapshot_path", Some(&thing.snapshot_path)), ("last_oob", Some(&thing.last_oob)), ("pre_oob_status", before)] {
        if let Some(value) = value.filter(|value| !value.is_empty()) {
            put(key, value);
        }
    }
    format!("{text}\"ts\":{},\"change_id\":{}}}", thing.ts, thing.change_id)
}

pub fn hash(text: &str) -> String {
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
