//! Taking in the chats, a step at a time: what a list found, what is to be read next, and what was read. **A chat is one account's:** all
//! files with it in the folders of one sign-in are that chat, and a copy under another is another.
//!
//! Each step here is a small one, and says itself how much it did at most. What goes is seen by nobody from the first of them on.

use super::{Error, Index, Owner, SignIn, Tag};
use crate::{
    secrets::hidden,
    transcript::{Before, Clean, Harness, Piece, Said, Work},
};
use rusqlite::{Connection, OptionalExtension, Row, params};
use sha2::{Digest, Sha256};
use std::{collections::BTreeSet, fmt::Write};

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
        (self.disk, self.file) == (before.disk, before.file) && self.size >= before.size
    }
}

/// A file with a chat, as a list has it.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Listed {
    /// Its real path.
    pub path: String,
    pub stamp: Stamp,
    /// By its name. The chat itself can say another one.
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

/// A file that isn't read as far as it goes.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Behind {
    pub id: i64,
    pub file: File,
    /// `None`: from its start.
    pub so_far: Option<SoFar>,
    /// Somebody has read on in this text, and it is a chat with that name. Nothing of it is kept yet.
    pub is_found: bool,
}
/// How far a file was read, and what the reader knew by then.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct SoFar {
    /// As the file was before the first byte of it was read that this speaks of.
    pub stamp: Stamp,
    /// Bytes of the file.
    pub at: u64,
    /// Hashes of all that stands before that. Whoever reads knows how they are made.
    pub before: Vec<u8>,
    /// Whoever reads knows what is in here.
    pub reader: String,
}
/// What the one worker is in the middle of with a file, and would have to begin anew without this.
pub struct Within {
    pub id: i64,
    /// As the file was when that began.
    pub stamp: Stamp,
    pub is: Midst,
}
pub enum Midst {
    /// It looks whether what it has read is still there. So far it is the same up to here.
    Checks(Before),
    /// It looks whether a packed one is whole.
    #[cfg(feature = "zstd")]
    Proves(super::Unpacks),
    /// It is, and is being read.
    #[cfg(feature = "zstd")]
    Unpacks(super::Unpacks),
}

/// What a step read. All of it goes in, with how far it came, or nothing.
#[derive(Clone, PartialEq, Debug)]
pub struct Step {
    pub id: i64,
    pub so_far: Option<SoFar>,
    /// It was read as far as it goes.
    pub is_end: bool,
    /// It is the first of this file: whatever the chat had from there, or from another file, goes.
    pub begins: bool,
    /// Whether there is a chat of a person's in it, or of a helper's, as far as anybody can tell by now.
    pub is_chat: bool,
    pub chat: Chat,
    pub pieces: Vec<Piece>,
}
/// What is known of a chat by now. Times are seconds since 1970.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Chat {
    pub conversation: String,
    /// `None`: it doesn't say so far. It counts only as long as the store doesn't know it: what is there stays, also if the folder is
    /// gone.
    pub owner: Option<Owner>,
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
/// How much there still is to be read, and how much there is, in bytes of files.
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub struct Progress {
    pub left: u64,
    pub all: u64,
}

/// What a step writes or deletes at most, in rows of ours: files of a list, chats whose text goes, and pieces.
const FILES: usize = 500;
const CHATS: i64 = 200;
const PIECES: usize = 500;
/// And pages of the words' lists that it writes anew. (It reads as many more as have gone in between, so these are few.)
const PAGES: i64 = 50;

// ---- what there is

impl Index {
    /// Somebody begins to look into a folder with chats. It is there, and really at `real`.
    pub fn looks_into(&mut self, root: &Root, real: &str) -> Result<(), Error> {
        let its = params![root.sign_in.harness.name(), root.sign_in.account(), root.folder, real];
        self.index.execute("INSERT INTO root (harness, account, folder, real) VALUES (?1, ?2, ?3, ?4) ON CONFLICT DO UPDATE SET real = ?4 WHERE real <> ?4", its)?;
        let id = self.root(root)?.expect("just now");
        self.look = Some((id, BTreeSet::new()));
        Ok(())
    }
    fn root(&self, root: &Root) -> Result<Option<i64>, Error> {
        let sql = "SELECT id FROM root WHERE harness = ?1 AND account = ?2 AND folder = ?3";
        Ok(self.index.prepare_cached(sql)?.query_row(params![root.sign_in.harness.name(), root.sign_in.account(), root.folder], |row| row.get(0)).optional()?)
    }

    /// Some of the files with chats that are there. Which of them have to be read: by their places in `files`, and their numbers from now
    /// on. `None`: nobody looks into this folder any more, as the index was opened anew meanwhile. Then that has to begin anew.
    pub fn listed(&mut self, root: &Root, files: &[Listed]) -> Result<Option<Vec<(usize, i64)>>, Error> {
        let id = self.root(root)?;
        let Some((_, seen)) = self.look.as_mut().filter(|(of, _)| Some(*of) == id) else { return Ok(None) };
        let change = self.index.transaction()?;
        let mut behind = vec![];
        {
            let mut known = change.prepare_cached("SELECT id, state, disk, file, size, modified FROM source WHERE path = ?1 AND ifnull(root, 0) = ?2")?;
            for (n, it) in files.iter().enumerate().filter(|(_, it)| is_key(&it.path) && it.parent.as_deref().is_none_or(is_key)) {
                let before = known.query_row(params![it.path, id], |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?, stamp(row, 2)?))).optional()?;
                let (file, is_to_be_read) = match before {
                    Some((file, state, stamp)) if stamp == it.stamp && state != "unread" => (file, state == "behind"),
                    Some((file, _, stamp)) => {
                        is_behind(&change, file, it, it.stamp.may_go_on_from(&stamp))?;
                        (file, true)
                    }
                    None => (is_new(&change, id.expect("somebody looks into it"), it)?, true),
                };
                seen.insert(file);
                behind.extend(is_to_be_read.then_some((n, file)));
            }
        }
        change.commit()?;
        Ok(Some(behind))
    }
    /// Nobody looks into it any more. `whole`: all that is there was listed, so whatever else was known is gone.
    pub fn has_looked(&mut self, root: &Root, whole: bool) -> Result<(), Error> {
        let id = self.root(root)?;
        if let Some((_, seen)) = self.look.take_if(|(of, _)| Some(*of) == id).filter(|_| whole) {
            let known: BTreeSet<i64> = self.index.prepare_cached("SELECT id FROM source WHERE root = ?1")?.query_map([id], |row| row.get(0))?.collect::<Result<_, _>>()?;
            self.gone.extend(known.difference(&seen));
        }
        Ok(())
    }

    /// Lets go of what isn't to be there: of what somebody looked for and didn't find, of all in folders that aren't `named` any more, and
    /// of what is said in chats that aren't kept; and has read what is to be kept and isn't there. A small part of it at a time.
    /// `None`: there is more. Else it says how much there is to read.
    ///
    /// Each file knows whether its text is here. So nobody has to remember for how long the index was built: whatever the user has set
    /// meanwhile, also right before a core was killed, holds with the next call.
    pub fn let_go(&mut self, named: &[Root], keeps: &Keeps) -> Result<Option<Progress>, Error> {
        if self.drops_files(named)? || self.keeps(keeps)? || self.drops_pieces()? || self.purges()? {
            self.has_let_go = true;
            return Ok(None);
        }
        if std::mem::take(&mut self.has_let_go) {
            self.index.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))?;
            return Ok(None);
        }
        let mut sums = self.index.prepare_cached("SELECT ifnull(sum(iif(state = 'behind', max(size - read_to, 0), 0)), 0), ifnull(sum(size), 0) FROM source WHERE root IS NOT NULL")?;
        Ok(Some(sums.query_row([], |row| Ok(Progress { left: row.get::<_, i64>(0)? as u64, all: row.get::<_, i64>(1)? as u64 }))?))
    }
    fn drops_files(&mut self, named: &[Root]) -> Result<bool, Error> {
        let roots: Vec<(i64, Root)> = {
            let mut roots = self.index.prepare_cached("SELECT id, harness, account, folder FROM root")?;
            let root = |row: &Row<'_>| Ok((row.get(0)?, Root { sign_in: sign_in(row, 1)?, folder: row.get(3)? }));
            roots.query_map([], root)?.collect::<Result<_, _>>()?
        };
        let mut gone = self.gone.split_off(self.gone.len().saturating_sub(FILES));
        let mut dropped = 0;
        let change = self.index.transaction()?;
        for (id, _) in roots.iter().filter(|(_, root)| !named.contains(root)) {
            let mut its = change.prepare_cached("SELECT id FROM source WHERE root = ?1 LIMIT ?2")?;
            gone.extend(its.query_map(params![id, FILES.saturating_sub(gone.len()) as i64], |row| row.get::<_, i64>(0))?.collect::<Result<Vec<_>, _>>()?);
            if gone.len() < FILES {
                gone.iter().try_for_each(|id| drop_file(&change, *id))?;
                dropped += change.execute("DELETE FROM root WHERE id = ?1", [id])?;
            }
        }
        gone.iter().try_for_each(|id| drop_file(&change, *id))?;
        change.commit()?;
        Ok(!gone.is_empty() || dropped > 0)
    }
    /// The text of a chat is there if it is to be kept, and only then. What was read whole says how old it is, and how much.
    fn keeps(&mut self, keeps: &Keeps) -> Result<bool, Error> {
        let sql = "
            SELECT source, tag, title, ended, is_kept, harness = 'antigravity' FROM (
              SELECT chat.*, state, has_text, harness,
                ended >= ?1 AND sum(pieces + (title IS NOT NULL)) OVER (ORDER BY ended DESC, tag) <= ?2 AS is_kept
              FROM chat JOIN source ON source.id = chat.source JOIN root ON root.id = source.root WHERE source.parent IS NULL)
            WHERE has_text <> is_kept AND (state = 'done' OR (state = 'unread' AND NOT is_kept)) LIMIT ?3";
        type Its = (i64, Tag, Option<String>, i64, bool, bool);
        let most = i64::try_from(keeps.pieces).unwrap_or(i64::MAX);
        let others: Vec<Its> = {
            let its = |row: &Row<'_>| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?, row.get(5)?));
            self.index.prepare_cached(sql)?.query_map(params![keeps.since, most, CHATS], its)?.collect::<Result<_, _>>()?
        };
        let change = self.index.transaction()?;
        for (id, tag, title, ended, is_kept, is_only_listed) in &others {
            change.prepare_cached("UPDATE text SET chat = NULL WHERE chat = ?1")?.execute([tag])?;
            if *is_kept && *is_only_listed {
                // (nothing of it is read but its title)
                put_title(&change, new_text(&change, *tag)?, title.as_deref(), *ended)?;
            }
            let state = if *is_kept && !is_only_listed { "behind" } else { "done" };
            change
                .prepare_cached("UPDATE source SET has_text = ?2, state = iif(state = 'unread', state, ?3), read_to = 0, reader = NULL, before = NULL WHERE id = ?1")?
                .execute(params![id, is_kept, state])?;
        }
        change.commit()?;
        Ok(!others.is_empty())
    }
    fn drops_pieces(&mut self) -> Result<bool, Error> {
        let change = self.index.transaction()?;
        let nobodys = "FROM text WHERE chat IS NULL AND source IS NULL";
        let pieces = change.prepare_cached(&format!("DELETE FROM piece WHERE id IN (SELECT piece.id FROM piece WHERE text IN (SELECT id {nobodys}) LIMIT ?1)"))?.execute([PIECES as i64])?;
        let texts = if pieces < PIECES { change.prepare_cached(&format!("DELETE {nobodys}"))?.execute([])? } else { 0 };
        if pieces > 0 {
            change.execute("UPDATE purge SET is_owed = 1", [])?;
        }
        change.commit()?;
        Ok(pieces + texts > 0)
    }
    /// Writes the lists of the words anew, a part at a time: then no word of what went is in them.
    fn purges(&mut self) -> Result<bool, Error> {
        if !self.index.query_row("SELECT is_owed FROM purge", [], |row| row.get(0))? {
            return Ok(false);
        }
        // (a number below 0 begins that, as SQLite's manual has it, and once it changes no more than its own row it is done)
        let (pages, before) = (if self.purges { PAGES } else { -PAGES }, self.index.total_changes());
        self.index.prepare_cached("INSERT INTO words (words, rank) VALUES ('merge', ?1)")?.execute([pages])?;
        self.purges = self.index.total_changes() - before >= 2;
        if !self.purges {
            self.index.execute("UPDATE purge SET is_owed = 0", [])?;
        }
        Ok(true)
    }

    /// An older copy of the store can have been put back, and a power cut can have taken its end. What it doesn't know is nobody's from the
    /// first question on ([`super::ask`]). It is read anew, since only its file says whose it is.
    pub(super) fn read_what_the_store_lacks(&mut self) -> rusqlite::Result<()> {
        let known = self.store.prepare("SELECT tag FROM chat")?.query_map([], |row| row.get(0))?.collect::<rusqlite::Result<BTreeSet<Tag>>>()?;
        let all = self.index.prepare("SELECT tag, source FROM chat")?.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?.collect::<rusqlite::Result<Vec<(Tag, i64)>>>()?;
        let change = self.index.transaction()?;
        for (_, source) in all.iter().filter(|(tag, _)| !known.contains(tag)) {
            change.execute("UPDATE source SET state = 'behind', read_to = 0, reader = NULL, before = NULL WHERE id = ?1", [source])?;
        }
        change.commit()
    }
}

// ---- one file after the other

impl Index {
    /// The newest file that is to be read. If there is none: one that follows another which hasn't more of their chat any longer.
    pub fn next(&self) -> Result<Option<Behind>, Error> {
        // (Antigravity's are read with their list)
        let sql = format!(
            "SELECT {FILE}, source.id, read_disk, read_file, read_size, read_modified, read_to, before, reader, {IS_FOUND} FROM source JOIN root ON root.id = source.root
             WHERE state = ?1 AND harness <> 'antigravity' AND (state = 'behind' OR NOT {THERE_IS_MORE}) ORDER BY modified DESC, source.id LIMIT 1"
        );
        let behind = |row: &Row<'_>| {
            let reader: Option<String> = row.get(FILE_LEN + 7)?;
            let so_far = |reader| Ok::<_, rusqlite::Error>(SoFar { stamp: stamp(row, FILE_LEN + 1)?, at: row.get::<_, i64>(FILE_LEN + 5)? as u64, before: row.get(FILE_LEN + 6)?, reader });
            Ok(Behind { id: row.get(FILE_LEN)?, file: file(row)?, so_far: reader.map(so_far).transpose()?, is_found: row.get(FILE_LEN + 8)? })
        };
        for state in ["behind", "follows"] {
            if let Some(next) = self.index.prepare_cached(&sql)?.query_row([state], behind).optional()? {
                return Ok(Some(next));
            }
        }
        Ok(None)
    }

    /// It can't be read now. What was read of it before stays, and it is tried again when it is on the next list.
    pub fn leave(&mut self, id: i64) -> Result<(), Error> {
        self.index.execute("UPDATE source SET state = 'unread' WHERE id = ?1", [id])?;
        Ok(())
    }
    /// What was read of it isn't there any more: it is another text, and is read from its start.
    pub fn is_another(&mut self, id: i64) -> Result<(), Error> {
        self.index.execute(&format!("UPDATE source SET is_chat = iif({HAS_CHAT}, 1, NULL), read_to = 0, reader = NULL, before = NULL WHERE id = ?1"), [id])?;
        Ok(())
    }

    /// `since`: what is said in a file that nobody has written to since then is only kept once it has said itself how old it is
    /// ([`Index::let_go`]).
    pub fn take_in(&mut self, steps: &[Step], since: i64) -> Result<(), Error> {
        let Self { store, index, .. } = self;
        let change = index.transaction()?;
        steps.iter().try_for_each(|step| take(store, &change, step, since))?;
        Ok(change.commit()?)
    }
}

/// What the tables have of a file that somebody has read.
struct Its {
    sign_in: SignIn,
    conversation: String,
    is_chat: Option<bool>,
    /// Something of a chat that was read there is kept.
    has_chat: bool,
    is_helper: bool,
    has_text: bool,
    modified: i64,
}

/// **Which file has which chat is decided here,** from what each says of itself.
fn take(store: &mut Connection, change: &Connection, step: &Step, since: i64) -> Result<(), Error> {
    let Step { id, chat, begins, is_end, .. } = step;
    let its = change
        .prepare_cached(&format!(
            "SELECT harness, account, conversation, is_chat, parent IS NOT NULL, has_text, modified, {HAS_CHAT} FROM source JOIN root ON root.id = source.root WHERE source.id = ?1"
        ))?
        .query_row([id], |row| {
            Ok(Its { sign_in: sign_in(row, 0)?, conversation: row.get(2)?, is_chat: row.get(3)?, is_helper: row.get(4)?, has_text: row.get(5)?, modified: row.get(6)?, has_chat: row.get(7)? })
        })?;
    // (what is known of the text that was read before says nothing of one that begins)
    let is_known = its.is_chat == Some(true) && !(*begins && its.has_chat);
    let is_nobodys = !step.is_chat && (*is_end || !is_known);
    if is_nobodys || !is_key(&chat.conversation) {
        change.prepare_cached("DELETE FROM chat WHERE source = ?1")?.execute([id])?;
        change.prepare_cached("UPDATE source SET is_chat = 0 WHERE id = ?1")?.execute([id])?;
        // (somebody can go on with it, and then it is read once more)
        return has_read(change, step, step.so_far.as_ref().filter(|_| is_nobodys), is_nobodys && !is_end);
    }
    change.prepare_cached("UPDATE source SET (conversation, is_chat) = (?2, 1) WHERE id = ?1")?.execute(params![id, chat.conversation])?;
    if !begins && (its.is_chat != Some(true) || its.conversation != chat.conversation) {
        // so far nobody kept anything of it, or kept it for another chat
        change.prepare_cached("DELETE FROM chat WHERE source = ?1")?.execute([id])?;
        return has_read(change, step, None, true);
    }
    let sql = format!("SELECT {THERE_IS_MORE} FROM source JOIN root ON root.id = source.root WHERE source.id = ?1");
    if change.prepare_cached(&sql)?.query_row([id], |row| row.get(0))? {
        change.prepare_cached("DELETE FROM chat WHERE source = ?1")?.execute([id])?;
        change.prepare_cached("UPDATE source SET state = 'follows', read_to = 0, reader = NULL, before = NULL WHERE id = ?1")?.execute([id])?;
        return Ok(());
    }

    // (first the store: a chat that it knows and the index doesn't harms nothing)
    let tag = tag_of(store, &its.sign_in, chat)?;
    let has_text = !its.is_helper && (its.has_text || *begins && its.modified >= since.saturating_mul(NANOS));
    if *begins {
        change.prepare_cached("UPDATE source SET state = 'follows' WHERE id IN (SELECT source FROM chat WHERE tag = ?1) AND id <> ?2 AND state <> 'behind'")?.execute(params![tag, id])?;
        change.prepare_cached("DELETE FROM chat WHERE tag = ?1 OR source = ?2")?.execute(params![tag, id])?;
        change.prepare_cached("INSERT INTO chat (tag, source, started, ended) VALUES (?1, ?2, ?3, ?4)")?.execute(params![tag, id, chat.started, chat.ended])?;
        change.prepare_cached("UPDATE source SET has_text = ?2 WHERE id = ?1")?.execute(params![id, has_text])?;
        if has_text {
            new_text(change, tag)?;
        }
    }
    // (those of an open end are counted once they stay)
    let pieces = step.pieces.iter().filter(|it| !it.is_open).count() as i64;
    let changed = change
        .prepare_cached("UPDATE chat SET (model, role, title, started, ended, turns, pieces) = (?3, ?4, ?5, ?6, ?7, ?8, pieces + ?9) WHERE tag = ?1 AND source = ?2")?
        .execute(params![tag, id, &*chat.model, &*chat.role, chat.title.as_deref(), chat.started, chat.ended, chat.turns, pieces])?;
    assert_eq!(changed, 1, "a chat goes on that hasn't begun");
    change.prepare_cached(&format!("UPDATE chat SET ({WORK}) = (?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9) WHERE tag = ?1"))?.execute(work_with(&chat.work, tag))?;
    if has_text {
        let text = change.prepare_cached("SELECT id FROM text WHERE chat = ?1")?.query_row([tag], |row| row.get(0))?;
        put_title(change, text, chat.title.as_deref(), chat.ended)?;
        put_pieces(change, text, &step.pieces)?;
    }
    has_read(change, step, step.so_far.as_ref().filter(|_| has_text || !is_end), !is_end)
}
/// So far it was read, and whether there is more to do.
fn has_read(change: &Connection, step: &Step, so_far: Option<&SoFar>, is_behind: bool) -> Result<(), Error> {
    let stamp = so_far.map(|it| it.stamp);
    let number = |of: fn(Stamp) -> u64| stamp.map(|it| of(it) as i64);
    let state = if is_behind { "behind" } else { "done" };
    change.prepare_cached("UPDATE source SET (state, read_disk, read_file, read_size, read_modified, read_to, before, reader) = (?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9) WHERE id = ?1")?.execute(params![
        step.id,
        state,
        number(|it| it.disk),
        number(|it| it.file),
        number(|it| it.size),
        stamp.map(|it| it.written),
        so_far.map_or(0, |it| it.at as i64),
        so_far.map(|it| &it.before),
        so_far.map(|it| &it.reader)
    ])?;
    Ok(())
}
fn drop_file(change: &Connection, id: i64) -> Result<(), Error> {
    change.prepare_cached("DELETE FROM source WHERE id = ?1")?.execute([id])?;
    Ok(())
}
fn is_new(change: &Connection, root: i64, it: &Listed) -> Result<i64, Error> {
    let Stamp { disk, file, size, written } = it.stamp;
    let sql = "INSERT INTO source (root, path, disk, file, size, modified, conversation, parent, v1_name) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9) RETURNING id";
    let its = params![root, it.path, disk as i64, file as i64, size as i64, written, it.conversation, it.parent, v1_name(&it.path)];
    Ok(change.prepare_cached(sql)?.query_row(its, |row| row.get(0))?)
}
/// `goes_on`: it can be the same with more at its end. Else nothing is known of it any more, but for the chat that was read there: that stays
/// what it is until somebody has read what is there now.
fn is_behind(change: &Connection, id: i64, it: &Listed, goes_on: bool) -> Result<(), Error> {
    let Stamp { disk, file, size, written } = it.stamp;
    let sql = format!(
        "UPDATE source SET (state, disk, file, size, modified, is_chat, conversation) = ('behind', ?2, ?3, ?4, ?5, iif(?6 OR {HAS_CHAT}, is_chat, NULL), iif(?6 OR {HAS_CHAT}, conversation, ?7)) WHERE id = ?1"
    );
    change.prepare_cached(&sql)?.execute(params![id, disk as i64, file as i64, size as i64, written, goes_on, it.conversation])?;
    Ok(())
}

// ---- texts

fn new_text(change: &Connection, chat: Tag) -> Result<i64, Error> {
    Ok(change.prepare_cached("INSERT INTO text (chat) VALUES (?1) RETURNING id")?.query_row([chat], |row| row.get(0))?)
}
/// (Its title is found by its words, too.)
fn put_title(change: &Connection, text: i64, title: Option<&str>, at: i64) -> Result<(), Error> {
    let is_there = change.prepare_cached("UPDATE piece SET at = ?3 WHERE text = ?1 AND turn = 0 AND kind = 'speech' AND title = ?2")?.execute(params![text, title, at])?;
    if is_there == 0 {
        change.prepare_cached("DELETE FROM piece WHERE text = ?1 AND turn = 0 AND kind = 'speech'")?.execute([text])?;
        if let Some(title) = title {
            change.prepare_cached("INSERT INTO piece (text, kind, turn, at, title, body) VALUES (?1, 'speech', 0, ?2, ?3, '')")?.execute(params![text, at, title])?;
        }
    }
    Ok(())
}
/// What was of an open end until now comes once more with them, as far as it is still there.
fn put_pieces(change: &Connection, text: i64, pieces: &[Piece]) -> Result<(), Error> {
    change.prepare_cached("DELETE FROM piece WHERE text = ?1 AND is_open")?.execute([text])?;
    let mut put = change.prepare_cached("INSERT INTO piece (text, kind, turn, author, at, body, is_open) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)")?;
    for it in pieces {
        let (kind, author) = match it.what {
            Said::ByUser => ("speech", "user"),
            Said::ByAgent => ("speech", "agent"),
            Said::Call => ("tool", ""),
        };
        put.execute(params![text, kind, it.turn, author, it.at, &*it.text, it.is_open])?;
    }
    Ok(())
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
    let (kind, path) = owner.unwrap_or(&Owner::Unknown).parts();
    change.prepare_cached("INSERT INTO owner (kind, path) SELECT ?1, ?2 WHERE NOT EXISTS (SELECT 1 FROM owner WHERE kind = ?1 AND path IS ?2)")?.execute(params![kind, path])?;
    let sql = "INSERT INTO chat (harness, conversation, account, owner, first_seen) SELECT ?1, ?2, ?3, id, unixepoch() FROM owner WHERE kind = ?4 AND path IS ?5
        ON CONFLICT (harness, conversation, account) DO UPDATE SET owner = excluded.owner RETURNING tag";
    let tag = change.prepare_cached(sql)?.query_row(params![sign_in.harness.name(), chat.conversation, sign_in.account(), kind, path], |row| row.get(0))?;
    change.commit()?;
    Ok(tag)
}

/// What v1 called a chat, by its file: Codex packs an old one, and that changed nothing.
fn v1_name(path: &str) -> String {
    let digest = Sha256::digest(path.strip_suffix(".zst").unwrap_or(path));
    digest[..8].iter().fold(String::new(), |mut name, byte| {
        let _ = write!(name, "{byte:02x}");
        name
    })
}

// ---- rows

const NANOS: i64 = 1_000_000_000;

/// Of a `source`: a chat that was read there is kept.
const HAS_CHAT: &str = "source.id IN (SELECT source FROM chat)";
/// The same: somebody has read on in it until it was clear that it is a chat, and which. Now it is read from its start.
const IS_FOUND: &str = "ifnull(is_chat, 0) AND source.id NOT IN (SELECT source FROM chat)";
/// Of a `source` with its `root`: another file of the same account has more of the same chat. One that nobody has read yet counts, too, but
/// not one that nobody can, unless the chat is from there. The last two make it the same one each time.
const THERE_IS_MORE: &str = "EXISTS (SELECT 1 FROM source AS other JOIN root AS its ON its.id = other.root
    WHERE other.conversation = source.conversation AND its.harness = root.harness AND its.account = root.account AND other.id <> source.id
      AND other.is_chat IS NOT 0 AND (other.state <> 'unread' OR other.id IN (SELECT source FROM chat))
      AND (other.path NOT LIKE '%.zst', other.size, other.modified, other.path, other.id) > (source.path NOT LIKE '%.zst', source.size, source.modified, source.path, source.id))";

/// The columns of a `chat` with its [`Work`]. **Only who sees its calls may have any of them.**
pub(super) const WORK: &str = "calls, failed_calls, failed_in_a_row, interrupted, tokens_in, tokens_out, tokens_from_cache, cost";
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
    })
}
fn work_with(work: &Work, tag: Tag) -> impl rusqlite::Params {
    let Work { calls, failed_calls, failed_in_a_row, interrupted, tokens_in, tokens_out, tokens_from_cache, cost } = *work;
    let number = |n: Option<u64>| n.map(|n| i64::try_from(n).unwrap_or(i64::MAX));
    let [a, b, c, d, e, f, g, h] = [calls, failed_calls, failed_in_a_row, interrupted, tokens_in, tokens_out, tokens_from_cache, cost].map(number);
    (tag, a, b, c, d, e, f, g, h)
}

/// The columns that [`file`] reads, of a `source` with its `root`.
pub(super) const FILE: &str = "root.harness, root.account, root.real, source.path, source.disk, source.file, source.size, source.modified, source.conversation, source.parent";
const FILE_LEN: usize = 10;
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
        let all = "FROM chat JOIN source ON source.id = chat.source LEFT JOIN text ON text.chat = chat.tag";
        for (what, sql) in [
            ("a chat is in a file that has none", format!("SELECT 1 {all} WHERE is_chat IS NOT 1 OR state = 'follows' OR root IS NULL")),
            ("two chats are one", "SELECT 1 FROM chat JOIN source ON source.id = chat.source JOIN root ON root.id = source.root GROUP BY harness, account, conversation HAVING count(*) > 1".into()),
            ("a file is read for no chat", "SELECT 1 FROM source WHERE is_chat = 1 AND reader IS NOT NULL AND id NOT IN (SELECT source FROM chat)".into()),
            ("nobody is to keep this text", format!("SELECT 1 {all} WHERE text.id IS NOT NULL AND (NOT has_text OR parent IS NOT NULL)")),
            ("the text of a chat isn't there", format!("SELECT 1 {all} WHERE text.id IS NULL AND has_text AND state = 'done'")),
            ("somebody remembers what was said in a chat that isn't kept", format!("SELECT 1 {all} WHERE NOT has_text AND state = 'done' AND (reader IS NOT NULL OR before IS NOT NULL)")),
            ("a piece is in another kind of text", "SELECT 1 FROM piece JOIN text ON text.id = piece.text WHERE iif(turn IS NULL, chat IS NOT NULL, source IS NOT NULL)".into()),
            ("a chat has two titles", "SELECT 1 FROM piece WHERE turn = 0 AND kind = 'speech' GROUP BY text HAVING count(*) > 1".into()),
        ] {
            assert!(!self.index.prepare(&sql)?.exists([])?, "{what}");
        }
        // what the store calls a chat is that chat
        let mut key = self.store.prepare("SELECT harness, account, conversation FROM chat WHERE tag = ?1")?;
        let mut chats = self.index.prepare("SELECT tag, harness, account, conversation FROM chat JOIN source ON source.id = chat.source JOIN root ON root.id = source.root")?;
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

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum ChatRef {
    Named {
        harness: Harness,
        conversation: String,
    },
    /// The 16 digits after `sess_`.
    V1(String),
}
