//! Taking in the chats, a step at a time: what a round finds out about the files that there are, and what it read of one. **A chat is one
//! account's:** all files with it in the folders of one sign-in are that chat, and a copy under another is another.
//!
//! Each step here is a small one. What is to go is found by nobody before any of it is deleted.

use super::{Error, Index, Owner, SignIn, Tag, What, number::Number};
use crate::{
    secrets::hidden,
    transcript::{Clean, Harness, Piece, Said, Work},
};
use rusqlite::{Connection, OptionalExtension, Row, params, params_from_iter, types::Value};
use std::collections::BTreeSet;

/// A folder with chats of one harness, under one account, as somebody has configured it.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub struct Root {
    pub sign_in: SignIn,
    pub folder: String,
}

/// Which state of which file: if none of it differs, nobody has written to it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Stamp {
    pub disk: u64,
    pub file: u64,
    pub size: u64,
    /// In nanoseconds since 1970.
    pub written: i64,
}
impl Stamp {
    /// Whether this one can have come from the other by writing at its end. It is no more than that: what stands before can have changed.
    pub fn may_go_on_from(&self, before: &Self) -> bool {
        (self.disk, self.file) == (before.disk, before.file) && self.size > before.size
    }
}

/// A file with a chat, as a list has it.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Listed {
    /// Its real path.
    pub path: String,
    pub stamp: Stamp,
    /// By its name, which is a guess. The chat itself can say another one.
    pub conversation: String,
    /// A helper's: the path of the file with the chat that started it.
    pub parent: Option<String>,
}
/// The same with whose it is.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct File {
    pub sign_in: SignIn,
    /// The real folder with chats that it is in. It is read only as long as it is there.
    pub folder: String,
    pub is: Listed,
}

/// How far a file was read, and what the reader knew by then.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct SoFar {
    /// As the file was before the first byte of it was read that this speaks of.
    pub stamp: Stamp,
    /// Bytes of its text.
    pub at: u64,
    /// Hashes of what stands before that. Whoever reads knows how they are made, and what is in the next one.
    pub ends: Vec<u8>,
    pub reader: String,
}

/// What a step read. All of it goes in, with how far it came, or nothing.
#[derive(Clone, PartialEq, Debug)]
pub struct Step {
    /// The folder that the file is in ([`Index::root`]).
    pub root: i64,
    pub file: Listed,
    /// It is the first of this state of the file: what was read of another one goes.
    pub begins: bool,
    /// It was read as far as it goes.
    pub is_end: bool,
    pub so_far: SoFar,
    /// `None`: so far nobody has proved that there is a chat of a person's in it, or of a helper's, and which.
    pub chat: Option<Chat>,
    pub pieces: Vec<Piece>,
}
/// What is known of a chat by now. Times are seconds since 1970.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Chat {
    pub conversation: String,
    /// `None`: it doesn't say so far. It counts only as long as the store doesn't know it: what is there stays, also if the folder is
    /// gone.
    pub owner: Option<Owner>,
    /// The real folder that it was begun in.
    pub folder: Option<String>,
    pub title: Option<Clean>,
    pub model: Clean,
    pub role: Clean,
    pub started: i64,
    pub ended: i64,
    pub turns: u32,
    pub work: Work,
}
/// What can be searched. Whatever else there is only stays on the lists.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Keeps {
    /// Chats in which something was said since then. In seconds since 1970.
    pub since: i64,
    /// So many pieces in all, those of the newest chats.
    pub pieces: u64,
}

/// So many readings a step deletes at most, and of so many it says that their texts may go.
const READINGS: usize = 250;
const OLD: i64 = 25;
/// If more pieces go than this, and more than stay, it is faster to begin with a new file.
const GO: i64 = 50_000;

/// Of a `reading`: its text is to be here, if what is searched begins then.
const IS_WANTED: &str = "tag IS NOT NULL AND parent IS NULL AND ended >= ?";
/// Its folder is one that nobody has any more. (Notes and skills are in none.)
const IS_NOBODYS: &str = "root IS NOT NULL AND root NOT IN (SELECT id FROM root)";

// ---- what there is

impl Index {
    /// Somebody begins a round. The folders that aren't `named` any more are nobody's from now on, and so is what is in them. `anew`: the user
    /// wants a new file. It says [`Index::since`].
    pub fn begins(&mut self, named: &[Root], keeps: &Keeps, anew: bool) -> Result<i64, Error> {
        // (first: what is there can be damaged)
        if anew {
            self.begin_again()?;
        }
        let named = named.iter().map(|it| vec![it.sign_in.harness.name(), it.sign_in.account(), &it.folder]).collect::<Vec<_>>();
        let sql = "DELETE FROM root WHERE NOT EXISTS (SELECT 1 FROM json_each(?1) AS it WHERE (value ->> 0, value ->> 1, value ->> 2) = (harness, account, folder))";
        self.index.execute(sql, [serde_json::Value::from(named).to_string()])?;
        // (the looks of this round say again which these are)
        self.index.execute("DELETE FROM unread", [])?;
        let since = self.since(keeps)?;
        if self.is_mostly_to_go(since)? {
            self.begin_again()?;
            return Ok(keeps.since);
        }
        Ok(since)
    }
    /// The chats of these owners are those of others from now on, all at once: a folder that a project has stood for went elsewhere. It is
    /// said to the store, so a new index knows it, too.
    pub fn go_along(&mut self, went: &[(Owner, Owner)]) -> Result<(), Error> {
        let change = self.store.transaction()?;
        let went = went.iter().map(|(from, to)| Ok([owner_in(&change, from)?, owner_in(&change, to)?])).collect::<Result<Vec<_>, Error>>()?;
        let went = serde_json::Value::from(went.iter().map(|it| it.to_vec()).collect::<Vec<_>>()).to_string();
        change.execute("UPDATE chat SET owner = went.value ->> 1 FROM json_each(?1) AS went WHERE went.value ->> 0 = chat.owner", [went])?;
        Ok(change.commit()?)
    }
    fn is_mostly_to_go(&self, since: i64) -> Result<bool, Error> {
        let goes = format!("tag IS NOT NULL AND is_end AND ended < ?1 OR {IS_NOBODYS}");
        let sql = format!("SELECT ifnull(sum(iif({goes}, pieces, 0)), 0) + (SELECT ifnull(sum(pieces), 0) FROM gone), ifnull(sum(iif({goes}, 0, pieces)), 0) FROM reading WHERE has_text");
        let (go, stay): (i64, i64) = self.index.query_row(&sql, [since], |row| Ok((row.get(0)?, row.get(1)?)))?;
        Ok(go > GO && go > stay)
    }

    /// The number of a folder with chats. It is there, and really at `real`. `None`: there is a secret in one of its names, so nothing of
    /// it is kept.
    pub fn root(&mut self, root: &Root, real: &str) -> Result<Option<i64>, Error> {
        if ![root.sign_in.account(), &root.folder, real].into_iter().all(is_key) {
            return Ok(None);
        }
        let sql = "INSERT INTO root (harness, account, folder, real) VALUES (?1, ?2, ?3, ?4) ON CONFLICT DO UPDATE SET real = ?4 RETURNING id";
        Ok(Some(self.index.prepare_cached(sql)?.query_row(params![root.sign_in.harness.name(), root.sign_in.account(), root.folder, real], |row| row.get(0))?))
    }
    /// A file with a chat that is there: its reading, and whether there is something to read. That is so as well if its text is to be here
    /// and isn't, and if the store doesn't know the chat: an older copy of it can have been put back, a power cut can have taken its end, and
    /// only the file says whose the chat is.
    pub fn listed(&self, root: i64, file: &Listed, since: i64) -> Result<(Option<i64>, bool), Error> {
        if !is_key(&file.path) || !file.parent.as_deref().is_none_or(is_key) {
            return Ok((None, false));
        }
        let sql = format!("SELECT id, disk, file, size, modified, NOT is_end OR (NOT has_text AND {IS_WANTED}), tag FROM reading WHERE path = ? AND ifnull(root, 0) = ?");
        let known = self.index.prepare_cached(&sql)?.query_row(params![since, file.path, root], |row| Ok((row.get(0)?, stamp(row, 1)?, row.get(5)?, row.get(6)?))).optional()?;
        let Some((id, stamp, is_behind, tag)) = known else {
            // (a helper isn't on the list by itself)
            if file.parent.is_none() {
                let sql = "INSERT OR REPLACE INTO unread VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)";
                let Stamp { disk, file: inode, size, written } = file.stamp;
                self.index.prepare_cached(sql)?.execute(params![root, file.path, file.conversation, disk as i64, inode as i64, size as i64, written])?;
            }
            return Ok((None, true));
        };
        Ok((Some(id), stamp != file.stamp || is_behind || !self.is_known(tag)?))
    }
    fn is_known(&self, tag: Option<Tag>) -> Result<bool, Error> {
        let Some(tag) = tag else { return Ok(true) };
        Ok(self.store.prepare_cached("SELECT 1 FROM chat WHERE tag = ?1")?.exists([tag])?)
    }
    /// Somebody has seen all of a folder: what they haven't `seen` in it isn't there. A part of that goes. Whether there is more.
    pub fn lets_go(&mut self, root: i64, seen: &BTreeSet<i64>) -> Result<bool, Error> {
        let gone = "SELECT id FROM reading WHERE root = ?1 AND id NOT IN (SELECT value FROM json_each(?2)) LIMIT ?3";
        let seen = serde_json::Value::from_iter(seen.iter().copied()).to_string();
        Ok(self.index.execute(&format!("DELETE FROM reading WHERE id IN ({gone})"), params![root, seen, READINGS as i64])? == READINGS)
    }

    /// Since when somebody has to have said something in a chat, for it to be searched: that is what the user has set, or as far back as so
    /// many pieces go.
    pub fn since(&self, keeps: &Keeps) -> Result<i64, Error> {
        let sql = "SELECT ended + 1 FROM (SELECT ended, sum(pieces) OVER (ORDER BY ended DESC, id) AS so_many FROM reading
            WHERE tag IS NOT NULL AND parent IS NULL AND root IN (SELECT id FROM root)) WHERE so_many > ?1 ORDER BY ended DESC LIMIT 1";
        let end: Option<i64> = self.index.prepare_cached(sql)?.query_row([i64::try_from(keeps.pieces).unwrap_or(i64::MAX)], |row| row.get(0)).optional()?;
        Ok(end.unwrap_or(keeps.since).max(keeps.since))
    }
    /// About so many pieces are still to be deleted.
    pub fn to_go(&self) -> Result<i64, Error> {
        Ok(self.index.prepare_cached("SELECT ifnull(sum(pieces), 0) FROM gone")?.query_row([], |row| row.get(0))?)
    }
    /// Makes room: so many pieces that nobody finds any more go, at most. Whether there may be more. What is in nobody's folder, or has become
    /// too old, waits in its place until all else is gone.
    pub fn sweeps(&mut self, since: i64, most: i64) -> Result<bool, Error> {
        let change = self.index.transaction()?;
        let next = "NOT EXISTS (SELECT 1 FROM gone) LIMIT ?1";
        let nobodys = change.prepare_cached(&format!("DELETE FROM reading WHERE id IN (SELECT id FROM reading WHERE {IS_NOBODYS} AND {next})"))?.execute([OLD])?;
        let old = format!("SELECT id FROM reading WHERE has_text AND tag IS NOT NULL AND is_end AND ended < ?2 AND {next}");
        let old = change.prepare_cached(&format!("UPDATE reading SET has_text = 0 WHERE id IN ({old})"))?.execute([OLD, since])?;
        let (mut room, mut is_more) = (most, nobodys + old > 0);
        for _ in 0..READINGS {
            let next: Option<i64> = change.prepare_cached("SELECT min(reading) FROM gone")?.query_row([], |row| row.get(0))?;
            is_more |= next.is_some();
            let Some(reading) = next.filter(|_| room > 0) else { break };
            let [first, last] = Number::all_of(reading);
            let most = room;
            room -= change.prepare_cached("DELETE FROM piece WHERE id IN (SELECT id FROM piece WHERE id BETWEEN ?1 AND ?2 LIMIT ?3)")?.execute([first, last, most])? as i64;
            if room > 0 {
                change.prepare_cached("DELETE FROM gone WHERE reading = ?1")?.execute([reading])?;
            } else {
                change.prepare_cached("UPDATE gone SET pieces = max(pieces - ?2, 0) WHERE reading = ?1")?.execute([reading, most])?;
            }
        }
        change.commit()?;
        Ok(is_more)
    }
}

// ---- one file after the other

impl Index {
    /// How far this file was read. `None`: it is to be read from its start. So is a chat without its text that has changed since: nobody knows
    /// any more how much of it was of its open end.
    pub fn so_far(&self, root: i64, file: &Listed) -> Result<Option<SoFar>, Error> {
        let sql = "SELECT disk, file, size, modified, at, ends, reader, tag, has_text OR tag IS NULL OR parent IS NOT NULL FROM reading WHERE path = ?1 AND ifnull(root, 0) = ?2";
        let so_far = |row: &Row<'_>| Ok((SoFar { stamp: stamp(row, 0)?, at: row.get::<_, i64>(4)? as u64, ends: row.get(5)?, reader: row.get(6)? }, row.get(7)?, row.get(8)?));
        let Some((so_far, tag, may_go_on)) = self.index.prepare_cached(sql)?.query_row(params![file.path, root], so_far).optional()? else { return Ok(None) };
        let is_known = self.is_known(tag)?;
        Ok(Some(so_far).filter(|it| may_go_on || it.stamp == file.stamp).filter(|_| is_known))
    }
    /// `false`: nothing went in. The text of a file is to be here that went before, as it was too old, so it is to be read from its start.
    pub fn takes(&mut self, steps: &[Step], since: i64) -> Result<bool, Error> {
        let Self { store, index, .. } = self;
        let change = index.transaction()?;
        for step in steps {
            if !take(store, &change, step, since)? {
                return Ok(false);
            }
        }
        change.commit()?;
        Ok(true)
    }
}

fn take(store: &mut Connection, change: &Connection, step: &Step, since: i64) -> Result<bool, Error> {
    let Step { root, file, begins, is_end, chat, pieces, .. } = step;
    let chat = chat.as_ref().filter(|it| is_key(&it.conversation));
    change.prepare_cached("DELETE FROM unread WHERE root = ?1 AND path = ?2")?.execute(params![root, file.path])?;
    let is_wanted = file.parent.is_none() && chat.is_some_and(|it| it.ended >= since);
    if *begins {
        change.prepare_cached("DELETE FROM reading WHERE path = ?1 AND ifnull(root, 0) = ?2")?.execute(params![file.path, root])?;
        let has_text = file.parent.is_none() && (is_wanted || !is_end);
        let sql = "INSERT INTO reading (root, path, parent, disk, file, size, modified, at, ends, is_end, has_text, pieces, reader) VALUES (?1, ?2, ?3, 0, 0, 0, 0, 0, x'', 0, ?4, 1, '')";
        change.prepare_cached(sql)?.execute(params![root, file.path, file.parent, has_text])?;
    }
    let mut its = change.prepare_cached("SELECT id, has_text, pieces FROM reading WHERE path = ?1 AND ifnull(root, 0) = ?2")?;
    let (id, had_text, before): (i64, bool, i64) = its.query_row(params![file.path, root], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?;
    if is_wanted && !had_text {
        return Ok(false);
    }
    // (that of a chat that turns out to be too old, or none, goes at its end. How many it had only counts for the ceiling)
    let has_text = had_text && (is_wanted || !is_end);
    let so_many = if has_text { puts(change, id, before, chat, pieces)? } else { (before + pieces.len() as i64).min(Number::PLACES) };
    let sign_in = change.prepare_cached("SELECT harness, account FROM root WHERE id = ?1")?.query_row([root], |row| sign_in(row, 0))?;
    let tag = chat.map(|chat| tag_of(store, &sign_in, chat)).transpose()?;
    writes(change, id, step, chat.zip(tag), (has_text, so_many))?;
    Ok(true)
}
/// All that is known of a reading after a step.
fn writes(change: &Connection, id: i64, step: &Step, chat: Option<(&Chat, Tag)>, (has_text, pieces): (bool, i64)) -> Result<(), Error> {
    let SoFar { stamp, at, ends, reader } = &step.so_far;
    let text = |text: &str| Value::from(text.to_owned());
    let mut its: Vec<Value> = [stamp.disk, stamp.file, stamp.size].map(|it| (it as i64).into()).into();
    its.extend([stamp.written.into(), (*at as i64).into(), ends.clone().into(), step.is_end.into(), has_text.into(), pieces.into(), text(reader)]);
    if let Some((chat, tag)) = chat {
        its.extend([Value::Blob(tag.into()), text(&chat.conversation), chat.title.as_deref().map(text).into(), text(&chat.model), text(&chat.role)]);
        its.extend([chat.started.into(), chat.ended.into(), i64::from(chat.turns).into()]);
        its.extend(values(&chat.work));
        its.push(chat.folder.as_deref().filter(|folder| is_key(folder)).map(text).into());
    } else {
        its.resize(its.len() + 25, Value::Null);
    }
    its.push(id.into());
    let sql = format!(
        "UPDATE reading SET (disk, file, size, modified, at, ends, is_end, has_text, pieces, reader, tag, conversation, title, model, role, started, ended, turns, {WORK}, folder) =
         ({}?) WHERE id = ?",
        "?, ".repeat(its.len() - 2)
    );
    change.prepare_cached(&sql)?.execute(params_from_iter(its))?;
    Ok(())
}

// ---- texts

/// Puts in the title and the pieces, behind the `before` places that there are. So many are there then. What was of an open end until now
/// comes once more with these, as far as it is still there.
fn puts(change: &Connection, reading: i64, before: i64, chat: Option<&Chat>, pieces: &[Piece]) -> Result<i64, Error> {
    let [first, last] = Number::all_of(reading);
    // (its title is found by its words, too)
    match chat.and_then(|it| Some((it.title.as_deref()?, it.ended))) {
        None => change.prepare_cached("DELETE FROM piece WHERE id = ?1")?.execute([first])?,
        Some((title, at)) => {
            let sql = "INSERT INTO piece (id, turn, at, title, body) VALUES (?1, 0, ?2, ?3, '') ON CONFLICT DO UPDATE SET at = ?2, title = ?3 WHERE title <> ?3 OR at <> ?2";
            change.prepare_cached(sql)?.execute(params![first, at, title])?
        }
    };
    let open = change.prepare_cached("DELETE FROM piece WHERE id BETWEEN ?1 AND ?2 AND is_open")?.execute([first, last])?;
    let mut put = change.prepare_cached("INSERT INTO piece (id, turn, author, at, body, is_open) VALUES (?1, ?2, ?3, ?4, ?5, ?6)")?;
    let mut place = before - open as i64;
    for it in pieces.iter().take((Number::PLACES - place) as usize) {
        let (what, author) = match it.what {
            Said::ByUser => (What::Speech, "user"),
            Said::ByAgent => (What::Speech, "agent"),
            Said::Call => (What::Call, ""),
        };
        put.execute(params![Number { reading, place, what }.id(), it.turn, author, it.at, &*it.text, it.is_open])?;
        place += 1;
    }
    Ok(place)
}

// ---- names

/// Whether this can be kept to know something by: an id or a folder that has a secret in it is never replaced by a sign, as two of them would
/// be the same then. So whatever has such a one isn't kept.
fn is_key(text: &str) -> bool {
    hidden(text) == text
}

/// The chat's name in the index. The store knows it, or does from now on, and whose it is. What is known of that stays.
fn tag_of(store: &mut Connection, sign_in: &SignIn, chat: &Chat) -> Result<Tag, Error> {
    let its = params![sign_in.harness.name(), chat.conversation, sign_in.account()];
    let known = "SELECT chat.tag, owner.kind = 'unknown' FROM chat JOIN owner ON owner.id = chat.owner WHERE harness = ?1 AND conversation = ?2 AND account = ?3";
    let known: Option<(Tag, bool)> = store.prepare_cached(known)?.query_row(its, |row| Ok((row.get(0)?, row.get(1)?))).optional()?;
    let owner = chat.owner.as_ref().filter(|owner| owner.parts().1.is_none_or(is_key));
    if let Some((tag, _)) = known.filter(|(_, is_unknown)| !is_unknown || owner.is_none()) {
        return Ok(tag);
    }
    let change = store.transaction()?;
    let owner = owner_in(&change, owner.unwrap_or(&Owner::Unknown))?;
    let sql = "INSERT INTO chat (harness, conversation, account, owner, first_seen) VALUES (?1, ?2, ?3, ?4, unixepoch())
        ON CONFLICT (harness, conversation, account) DO UPDATE SET owner = excluded.owner RETURNING tag";
    let tag = change.prepare_cached(sql)?.query_row(params![sign_in.harness.name(), chat.conversation, sign_in.account(), owner], |row| row.get(0))?;
    change.commit()?;
    Ok(tag)
}
/// An owner's number in the store, which knows them from now on.
pub(super) fn owner_in(store: &Connection, owner: &Owner) -> Result<i64, Error> {
    let its = owner.parts();
    store.prepare_cached("INSERT INTO owner (kind, path) SELECT ?1, ?2 WHERE NOT EXISTS (SELECT 1 FROM owner WHERE kind = ?1 AND path IS ?2)")?.execute(its)?;
    Ok(store.prepare_cached("SELECT id FROM owner WHERE kind = ?1 AND path IS ?2")?.query_row(its, |row| row.get(0))?)
}

// ---- rows

/// The columns of a `chat` with its [`Work`]. **Only who sees its calls may have any of them.**
pub(super) const WORK: &str = "calls, failed_calls, failed_in_a_row, interrupted, tokens_in, tokens_out, tokens_from_cache, cost,
  same_in_a_row, worked_later, asked_again, compacted, waits, waited, outcome, end_error";
pub(super) fn work(row: &Row<'_>, at: usize) -> rusqlite::Result<Work> {
    let number = |n| row.get::<_, Option<i64>>(at + n).map(|n| n.map(|n| n as u64));
    Ok(Work {
        calls: number(0)?,
        failed_calls: number(1)?,
        failed_in_a_row: number(2)?,
        interrupted: number(3)?,
        tokens_in: number(4)?,
        tokens_out: number(5)?,
        tokens_from_cache: number(6)?,
        cost: number(7)?,
        same_in_a_row: number(8)?,
        worked_later: number(9)?,
        asked_again: number(10)?,
        compacted: number(11)?,
        waits: number(12)?,
        waited: number(13)?,
        outcome: row.get::<_, Option<String>>(at + 14)?.map(Clean::from),
        end_error: row.get::<_, Option<String>>(at + 15)?.map(Clean::from),
    })
}
/// As [`work`] reads it.
pub(super) fn values(work: &Work) -> [Value; 16] {
    let Work {
        calls,
        failed_calls,
        failed_in_a_row,
        interrupted,
        tokens_in,
        tokens_out,
        tokens_from_cache,
        cost,
        same_in_a_row,
        worked_later,
        asked_again,
        compacted,
        waits,
        waited,
        outcome,
        end_error,
    } = work;
    let number = |n: &Option<u64>| Value::from(n.map(|n| i64::try_from(n).unwrap_or(i64::MAX)));
    let [a, b, c, d, e, f, g, h] = [calls, failed_calls, failed_in_a_row, interrupted, tokens_in, tokens_out, tokens_from_cache, cost].map(number);
    let [i, j, k, l, m, n] = [same_in_a_row, worked_later, asked_again, compacted, waits, waited].map(number);
    let [o, p] = [outcome, end_error].map(|text| Value::from(text.as_ref().map(ToString::to_string)));
    [a, b, c, d, e, f, g, h, i, j, k, l, m, n, o, p]
}

/// The columns that [`file`] reads, of a `reading` with its `root`.
pub(super) const FILE: &str = "root.harness, root.account, root.real, reading.path, reading.disk, reading.file, reading.size, reading.modified, reading.conversation, reading.parent";
pub(super) fn file(row: &Row<'_>) -> rusqlite::Result<File> {
    let is = Listed { path: row.get(3)?, stamp: stamp(row, 4)?, conversation: row.get(8)?, parent: row.get(9)? };
    Ok(File { sign_in: sign_in(row, 0)?, folder: row.get(2)?, is })
}
fn stamp(row: &Row<'_>, at: usize) -> rusqlite::Result<Stamp> {
    let number = |at| row.get::<_, i64>(at).map(|n| n as u64);
    Ok(Stamp { disk: number(at)?, file: number(at + 1)?, size: number(at + 2)?, written: row.get(at + 3)? })
}
pub(super) fn sign_in(row: &Row<'_>, at: usize) -> rusqlite::Result<SignIn> {
    let harness = Harness::named(row.get_ref(at)?.as_str()?).ok_or(rusqlite::Error::InvalidQuery)?;
    Ok(SignIn { harness, folder: row.get(at + 1).map(|account: String| Some(account).filter(|it| !it.is_empty()))? })
}

impl Index {
    /// What always holds, for tests: they ask after every change.
    pub fn check(&self) -> Result<(), Error> {
        let (reading, what) = (format!("piece.id {}", Number::READING), format!("piece.id {}", Number::WHAT));
        for (is_wrong, sql) in [
            (
                "two chats have one name",
                "SELECT 1 FROM reading JOIN root ON root.id = reading.root WHERE tag IS NOT NULL GROUP BY tag HAVING count(DISTINCT harness || account || '/' || conversation) > 1".into(),
            ),
            ("parts of one timeline disagree", "SELECT 1 FROM reading WHERE timeline IS NOT NULL GROUP BY timeline HAVING min(reader) <> max(reader) OR min(at) <> max(at)".into()),
            ("a chat is there twice", "SELECT 1 FROM chat GROUP BY tag HAVING count(*) > 1".into()),
            ("a piece is of no reading", format!("SELECT 1 FROM piece WHERE {reading} NOT IN (SELECT id FROM reading WHERE has_text UNION ALL SELECT reading FROM gone)")),
            ("a text is there and goes", "SELECT 1 FROM gone JOIN reading ON reading.id = gone.reading WHERE has_text".into()),
            (
                "a piece is of another kind than its reading",
                format!(
                    "SELECT 1 FROM piece JOIN reading ON reading.id = {reading} WHERE ({what} < 2) <> (root IS NOT NULL) OR ({what} < 2) <> (turn IS NOT NULL) OR ({what} = 4) <> (timeline IS NOT NULL)"
                ),
            ),
            (
                "a piece is missing",
                format!("SELECT 1 FROM reading LEFT JOIN piece ON {reading} = reading.id WHERE has_text GROUP BY reading.id HAVING count(piece.id) <> reading.pieces - (reading.title IS NULL)"),
            ),
        ] {
            assert!(!self.index.prepare(&sql)?.exists([])?, "{is_wrong}");
        }
        // what the store calls a chat is that chat
        let mut key = self.store.prepare("SELECT harness, account, conversation FROM chat WHERE tag = ?1")?;
        let mut chats = self.index.prepare("SELECT tag, harness, account, conversation FROM chat")?;
        let mut chats = chats.query([])?;
        while let Some(row) = chats.next()? {
            let its = |row: &Row<'_>, at| Ok::<[String; 3], rusqlite::Error>([row.get(at)?, row.get(at + 1)?, row.get(at + 2)?]);
            let known = key.query_row([row.get::<_, Tag>(0)?], |row| its(row, 0)).optional()?;
            assert!(known.is_none_or(|known| Ok(known) == its(row, 1)), "a chat has the name of another");
        }
        // (it compares the words with the pieces)
        self.index.execute("INSERT INTO words (words, rank) VALUES ('integrity-check', 1)", [])?;
        Ok(())
    }
}
