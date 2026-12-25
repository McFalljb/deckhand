//! Taking in the chats, a step at a time: what a list found, what is to be read next, and what was read.
//!
//! Whoever reads decides which files are one chat ([`Behind::others`]). Here is only what follows from it.

use super::{Error, Index, Owner, Sees, SignIn, Tag, ask::Where};
use crate::transcript::{Harness, Piece, Said};
use rusqlite::{Connection, OptionalExtension, Row, params};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write,
};

/// A folder with chats of one harness, under one account.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub struct Root {
    pub sign_in: SignIn,
    /// The real one.
    pub folder: String,
}
impl Root {
    fn of(harness: Harness, folder: String, account: String) -> Self {
        Self { sign_in: SignIn { harness, folder: Some(account).filter(|it| !it.is_empty()) }, folder }
    }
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

/// A file with a chat, as a list has it.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Listed {
    /// Its real path.
    pub path: String,
    pub stamp: Stamp,
    /// By its name. The chat itself can say another one.
    pub conversation: String,
    /// The chat that started this one, a helper's.
    pub parent: Option<String>,
}

/// A file that isn't read as far as it goes.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Behind {
    pub id: i64,
    pub root: Root,
    pub is: Listed,
    /// Whether what is said in it is kept. If not, it is older than what is searched, and only what the chat is counts.
    pub whole: bool,
    /// `None`: from its start.
    pub so_far: Option<SoFar>,
    /// Other files with a chat of this name, but for those of which somebody knows that there is none in them.
    pub others: Vec<Other>,
}
/// How far a file was read, and what the reader knew by then.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct SoFar {
    /// As the file was then.
    pub size: u64,
    pub written: i64,
    /// Bytes of its text.
    pub at: u64,
    /// Hashes of all that stands before that. Whoever reads knows how they are made.
    pub before: Vec<u8>,
    /// Whoever reads knows what is in here.
    pub reader: String,
}
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Other {
    pub id: i64,
    pub root: Root,
    pub is: Listed,
}

/// What a step read. All of it goes in, with how far it came, or nothing.
#[derive(Clone, PartialEq, Debug)]
pub struct Step {
    pub id: i64,
    /// `None`: nothing more is read of it, although there is more. It is an old one.
    pub so_far: Option<SoFar>,
    /// It was read as far as it goes, or as far as anybody wants.
    pub is_end: bool,
    /// It is the first of this file: whatever the chat had from there, or from another file, goes.
    pub begins: bool,
    /// The other files that are the same chat. They aren't read. Each has it once somebody has looked at it, too: [`Index::pass_over`].
    pub same: Vec<i64>,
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
    pub title: Option<String>,
    pub model: String,
    pub role: String,
    /// It is a helper of this one.
    pub parent: Option<String>,
    pub started: i64,
    pub ended: i64,
    pub turns: u32,
    pub failed_calls: u32,
}
/// How much is read of what is to be read, in bytes of files.
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub struct Progress {
    pub read: u64,
    pub all: u64,
}

impl Index {
    /// What there is in a folder with chats. `whole`: what isn't on the list is gone.
    ///
    /// If anything became of one file of a chat, somebody has to look at all of them: which of them is read, and whether they are one
    /// chat, can be another matter now.
    pub fn listed(&mut self, root: &Root, files: &[Listed], whole: bool) -> Result<(), Error> {
        let change = self.index.transaction()?;
        let (harness, account) = (root.sign_in.harness.name(), root.sign_in.account());
        {
            let mut known = change.prepare_cached(&format!("SELECT {FILE} FROM source WHERE root = ?1 AND account = ?2 AND harness = ?3"))?;
            let known = known.query_map([&*root.folder, account, harness], file)?.map(|it| it.map(|it| (it.is.path.clone(), it)));
            let mut known = known.collect::<Result<BTreeMap<_, _>, _>>()?;
            let mut put = change.prepare_cached(
                "INSERT INTO source (path, account, disk, file, size, modified, root, harness, conversation, parent, v1_name) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
                 ON CONFLICT (path, account) DO UPDATE SET (disk, file, size, modified, root, is_nobodys) = (?3, ?4, ?5, ?6, ?7, 0) RETURNING conversation",
            )?;
            let mut look = change.prepare_cached("UPDATE source SET is_behind = 1 WHERE conversation = ?1 AND harness = ?2 AND NOT is_nobodys")?;
            for it in files {
                let Stamp { disk, file, size, written } = it.stamp;
                if known.remove(&it.path).is_some_and(|before| before.is.stamp == it.stamp) {
                    continue;
                }
                let its = params![it.path, account, disk as i64, file as i64, size as i64, written, root.folder, harness, it.conversation, it.parent, v1_name(&it.path)];
                let conversation: String = put.query_row(its, |row| row.get(0))?;
                look.execute([&conversation, harness])?;
            }
            for gone in known.values().filter(|_| whole) {
                change.prepare_cached("DELETE FROM source WHERE id = ?1")?.execute([gone.id])?;
                look.execute([&gone.is.conversation, harness])?;
            }
        }
        Ok(change.commit()?)
    }

    /// These are all the folders with chats that there are: what was found in any other goes.
    pub fn roots(&mut self, roots: &[Root]) -> Result<(), Error> {
        let known: Vec<Root> = {
            let mut known = self.index.prepare_cached("SELECT DISTINCT harness, root, account FROM source WHERE root IS NOT NULL")?;
            known.query_map([], |row| Ok(Root::of(harness(row, 0)?, row.get(1)?, row.get(2)?)))?.collect::<Result<_, _>>()?
        };
        known.iter().filter(|root| !roots.contains(root)).try_for_each(|root| self.listed(root, &[], true))
    }

    /// What was said in a chat before `since` goes, one chat at a time, and what was said after it is to be read if it isn't kept. Whether
    /// there may be more to do. (In seconds since 1970, by when the file was written last.)
    ///
    /// Each file knows whether its text is here. So nobody has to remember for how long the index was built: whatever the user has set
    /// meanwhile, also right before a core was killed, holds with the next call.
    pub fn keep_since(&mut self, since: i64) -> Result<bool, Error> {
        let since = since.saturating_mul(NANOS);
        let change = self.index.transaction()?;
        change.execute("UPDATE source SET is_behind = 1, read_to = 0 WHERE has_text = 0 AND is_behind = 0 AND modified >= ?1 AND id IN (SELECT source FROM chat WHERE parent IS NULL)", [since])?;
        let old: Option<i64> = change.prepare_cached("SELECT id FROM source WHERE has_text = 1 AND modified < ?1 LIMIT 1")?.query_row([since], |row| row.get(0)).optional()?;
        if let Some(old) = old {
            change.execute("DELETE FROM piece WHERE source = ?1 AND turn > 0", [old])?;
            change.execute("UPDATE source SET has_text = 0, read_to = 0 WHERE id = ?1", [old])?;
        }
        change.commit()?;
        Ok(old.is_some())
    }

    /// The newest file that somebody has to look at. `since`: what was said in older ones isn't kept.
    pub fn next(&self, since: i64) -> Result<Option<Behind>, Error> {
        let sql = format!("SELECT {FILE}, read_to, read_size, read_modified, before, reader FROM source WHERE is_behind ORDER BY modified DESC, id LIMIT 1");
        let behind = self.index.prepare_cached(&sql)?.query_row([], |row| {
            let Other { id, root, is } = file(row)?;
            let at: i64 = row.get(FILE_LEN)?;
            let so_far = || {
                Ok::<_, rusqlite::Error>(SoFar {
                    at: at as u64,
                    size: row.get::<_, i64>(FILE_LEN + 1)? as u64,
                    written: row.get(FILE_LEN + 2)?,
                    before: row.get(FILE_LEN + 3)?,
                    reader: row.get(FILE_LEN + 4)?,
                })
            };
            let whole = is.stamp.written >= since.saturating_mul(NANOS);
            Ok(Behind { id, root, is, whole, so_far: (at > 0).then(so_far).transpose()?, others: vec![] })
        });
        let Some(mut behind) = behind.optional()? else { return Ok(None) };
        let mut others = self.index.prepare_cached(&format!("SELECT {FILE} FROM source WHERE conversation = ?1 AND harness = ?2 AND id <> ?3 AND NOT is_nobodys ORDER BY id"))?;
        behind.others = others.query_map(params![behind.is.conversation, behind.root.sign_in.harness.name(), behind.id], file)?.collect::<Result<_, _>>()?;
        Ok(Some(behind))
    }

    /// The file says another name for its chat than its own name does. It is to be looked at once more, with all that have either name.
    pub fn is_named(&mut self, id: i64, conversation: &str) -> Result<(), Error> {
        let change = self.index.transaction()?;
        look_at_all_of(&change, id)?;
        change.execute("UPDATE source SET conversation = ?2 WHERE id = ?1", params![id, conversation])?;
        look_at_all_of(&change, id)?;
        Ok(change.commit()?)
    }

    /// It can't be read now. What was read of it before stays, and it is looked at again after the next list with it.
    pub fn leave(&mut self, id: i64) -> Result<(), Error> {
        self.index.execute("UPDATE source SET is_behind = 0, size = 0, modified = 0 WHERE id = ?1", [id])?;
        Ok(())
    }

    /// It is no chat of a person's, or the same chat as another file, `leads`, which is the one that is read. Nobody
    /// looks at it again before something becomes of one of them.
    pub fn pass_over(&mut self, id: i64, leads: Option<i64>) -> Result<(), Error> {
        let chat = "SELECT chat.harness, chat.conversation, source.account, chat.owner FROM chat, source WHERE chat.source = ?1 AND source.id = ?2";
        let chat = self.index.query_row(chat, params![leads, id], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?, row.get::<_, String>(2)?, row.get::<_, Tag>(3)?)));
        if let Some((harness, conversation, account, owner)) = chat.optional()? {
            let owner = self.store.query_row("SELECT id FROM owner WHERE tag = ?1", [owner], |row| row.get(0)).optional()?;
            owner.map_or(Ok(()), |owner| belongs_to(&self.store, (&harness, &conversation, &account), owner))?;
        }
        let change = self.index.transaction()?;
        change.execute("DELETE FROM chat WHERE source = ?1", [id])?;
        if leads.is_none() {
            // (another one may have followed it)
            change.execute("UPDATE source SET is_nobodys = 1 WHERE id = ?1", [id])?;
            look_at_all_of(&change, id)?;
        }
        change.execute("UPDATE source SET is_behind = 0, chat = (SELECT tag FROM chat WHERE source = ?2) WHERE id = ?1", params![id, leads])?;
        Ok(change.commit()?)
    }

    pub fn take_in(&mut self, step: &Step) -> Result<(), Error> {
        let Step { id, chat, .. } = step;
        let (name, accounts) = {
            let mut its = self.index.prepare_cached("SELECT harness, account FROM source WHERE id = ?1")?;
            let (name, own) = its.query_row([id], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)))?;
            let mut accounts = vec![own];
            for id in &step.same {
                let was_seen = "SELECT account FROM source WHERE id = ?1 AND NOT is_behind";
                accounts.extend(self.index.prepare_cached(was_seen)?.query_row([id], |row| row.get(0)).optional()?);
            }
            (name, accounts)
        };
        // (first the store: a chat that it knows and the index doesn't harms nothing)
        let (tag, owner) = tag_of(&mut self.store, &name, &accounts, chat)?;
        let change = self.index.transaction()?;
        let same = step.same.iter().map(|id| id.to_string()).collect::<Vec<_>>().join(", ");
        change.execute(&format!("DELETE FROM chat WHERE source IN ({same})"), [])?;
        if step.begins {
            change.execute("DELETE FROM chat WHERE tag = ?1 OR source = ?2", params![tag, id])?;
        }
        // The store is another one than it was, or knows more by now. (Not below: whatever sets these two has SQLite look at every piece.)
        change.execute("UPDATE chat SET (tag, owner) = (?1, ?3) WHERE source = ?2 AND (tag <> ?1 OR owner <> ?3)", params![tag, id, owner])?;
        change.execute(
            "INSERT INTO chat (tag, source, harness, conversation, owner, parent, model, role, title, started, ended, turns, failed_calls) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)
             ON CONFLICT (tag) DO UPDATE SET (parent, model, role, title, started, ended, turns, failed_calls) = (?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
            params![tag, id, name, chat.conversation, owner, chat.parent, chat.model, chat.role, chat.title, chat.started, chat.ended, chat.turns, chat.failed_calls],
        )?;
        change.execute(&format!("UPDATE source SET chat = ?1 WHERE id IN ({same}) AND NOT is_behind"), [tag])?;
        let so_far = step.so_far.as_ref();
        change.execute(
            "UPDATE source SET chat = ?2, is_behind = ?3, has_text = ?4, read_to = ?5, read_size = ?6, read_modified = ?7, before = ?8, reader = ?9 WHERE id = ?1",
            params![
                id,
                tag,
                !step.is_end,
                so_far.is_some(),
                so_far.map_or(0, |it| it.at as i64),
                so_far.map(|it| it.size as i64),
                so_far.map(|it| it.written),
                so_far.map(|it| &it.before),
                so_far.map(|it| &it.reader)
            ],
        )?;
        put_pieces(&change, *id, tag, owner, step)?;
        Ok(change.commit()?)
    }

    pub fn progress(&self) -> Result<Progress, Error> {
        let mut sums = self.index.prepare_cached("SELECT ifnull(sum(iif(is_behind, min(read_to, size), size)), 0), ifnull(sum(size), 0) FROM source WHERE root IS NOT NULL")?;
        Ok(sums.query_row([], |row| Ok(Progress { read: row.get::<_, i64>(0)? as u64, all: row.get::<_, i64>(1)? as u64 }))?)
    }

    /// After a power cut, or if an older copy of it was put back, the store can lack what the index has. That is nobody's, until it is read
    /// anew.
    pub(super) fn read_what_the_store_lacks(&mut self) -> rusqlite::Result<()> {
        let known = |sql: &str| self.store.prepare(sql)?.query_map([], |row| row.get(0))?.collect::<rusqlite::Result<BTreeSet<Tag>>>();
        let (chats, owners) = (known("SELECT tag FROM chat")?, known("SELECT tag FROM owner")?);
        let lost: Vec<i64> = {
            let mut all = self.index.prepare("SELECT source, tag, owner FROM chat")?;
            let all = all.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?.collect::<rusqlite::Result<Vec<(i64, Tag, Tag)>>>()?;
            all.into_iter().filter(|(_, tag, owner)| !chats.contains(tag) || !owners.contains(owner)).map(|(source, ..)| source).collect()
        };
        let change = self.index.transaction()?;
        for source in lost {
            change.execute("UPDATE source SET is_behind = 1, read_to = 0 WHERE id = ?1", [source])?;
        }
        change.commit()
    }

    /// In which files a chat is that they may see: first the one that is read. Also of one whose text isn't kept.
    pub fn files_of(&self, sees: &Sees, chat: &ChatRef) -> Result<Vec<(Root, Listed)>, Error> {
        let mut which = Where::chats(self, sees)?;
        match chat {
            ChatRef::Named { harness, conversation } => which.and("chat.harness = ? AND chat.conversation = ?", [harness.name().to_owned().into(), conversation.clone().into()]),
            ChatRef::V1(name) => which.and("chat.tag IN (SELECT chat FROM source WHERE v1_name = ?)", [name.clone().into()]),
        }
        let sql = format!("SELECT {FILE} FROM chat JOIN source ON source.chat = chat.tag WHERE {} ORDER BY chat.source <> source.id, source.path", which.sql);
        let mut files = self.index.prepare(&sql)?;
        let found = files.query_map(rusqlite::params_from_iter(which.values), |row| file(row).map(|it| (it.root, it.is)))?;
        Ok(found.collect::<Result<_, _>>()?)
    }
}

impl Index {
    /// What always holds, for tests: they ask after every change.
    pub fn check(&self) -> Result<(), Error> {
        for (what, sql) in [
            ("a chat isn't its file's", "SELECT 1 FROM chat JOIN source ON source.id = chat.source WHERE source.chat IS NOT chat.tag OR source.harness <> chat.harness"),
            ("a file is read for no chat", "SELECT 1 FROM source WHERE (read_to > 0 OR has_text) AND root IS NOT NULL AND id NOT IN (SELECT source FROM chat)"),
            ("the text of a chat is there and nobody knows", "SELECT 1 FROM piece JOIN source ON source.id = piece.source WHERE turn > 0 AND NOT has_text"),
            ("a piece is in another file than its chat", "SELECT 1 FROM piece JOIN chat ON chat.tag = piece.chat WHERE piece.source <> chat.source"),
            ("a helper is searched", "SELECT 1 FROM piece JOIN chat ON chat.tag = piece.chat WHERE parent IS NOT NULL"),
            ("somebody is to look again at a file that has no chat", "SELECT 1 FROM source WHERE is_nobodys AND (is_behind OR chat IS NOT NULL)"),
            ("a chat has two titles", "SELECT 1 FROM piece WHERE turn = 0 AND kind = 'speech' GROUP BY chat HAVING count(*) > 1"),
        ] {
            assert!(!self.index.prepare(sql)?.exists([])?, "{what}");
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

const NANOS: i64 = 1_000_000_000;

/// The columns that [`file`] reads.
const FILE: &str = "source.id, source.harness, source.root, source.account, source.path, source.disk, source.file, source.size, source.modified, source.conversation, source.parent";
const FILE_LEN: usize = 11;
fn file(row: &Row<'_>) -> rusqlite::Result<Other> {
    let number = |at| row.get::<_, i64>(at).map(|n| n as u64);
    let stamp = Stamp { disk: number(5)?, file: number(6)?, size: number(7)?, written: row.get(8)? };
    let root = Root::of(harness(row, 1)?, row.get(2)?, row.get(3)?);
    Ok(Other { id: row.get(0)?, root, is: Listed { path: row.get(4)?, stamp, conversation: row.get(9)?, parent: row.get(10)? } })
}
pub(super) fn harness(row: &Row<'_>, at: usize) -> rusqlite::Result<Harness> {
    Harness::named(row.get_ref(at)?.as_str()?).ok_or(rusqlite::Error::InvalidQuery)
}

/// What v1 called a chat, by its file: Codex packs an old one, and that changed nothing.
fn v1_name(path: &str) -> String {
    let digest = Sha256::digest(path.strip_suffix(".zst").unwrap_or(path));
    digest[..8].iter().fold(String::new(), |mut name, byte| {
        let _ = write!(name, "{byte:02x}");
        name
    })
}

/// The chat's names in the index: its own, by the first of these accounts, and that of whose it is. The store knows them, or does from
/// now on, for all of the accounts: whichever copy is left then, it is known whose it is.
fn tag_of(store: &mut Connection, harness: &str, accounts: &[String], chat: &Chat) -> Result<(Tag, Tag), Error> {
    let change = store.transaction()?;
    let known = {
        let mut known =
            change.prepare_cached("SELECT owner.id, owner.tag FROM chat JOIN owner ON owner.id = chat.owner WHERE harness = ?1 AND conversation = ?2 AND account = ?3 AND owner.kind <> 'unknown'")?;
        let known = accounts.iter().map(|account| known.query_row(params![harness, chat.conversation, account], |row| Ok((row.get(0)?, row.get(1)?))).optional());
        known.filter_map(Result::transpose).next().transpose()?
    };
    let (id, owner) = known.map_or_else(|| owner(&change, chat.owner.as_ref().unwrap_or(&Owner::Unknown)), Ok)?;
    for account in accounts {
        belongs_to(&change, (harness, &chat.conversation, account), id)?;
    }
    let tag = change.query_row("SELECT tag FROM chat WHERE harness = ?1 AND conversation = ?2 AND account = ?3", params![harness, chat.conversation, accounts[0]], |row| row.get(0))?;
    change.commit()?;
    Ok((tag, owner))
}
/// Whose an account's chat is, by the number of the owner. What is known of it stays.
fn belongs_to(store: &Connection, (harness, conversation, account): (&str, &str, &str), owner: i64) -> Result<(), Error> {
    let sql = "INSERT INTO chat (harness, conversation, account, owner, first_seen) VALUES (?1, ?2, ?3, ?4, unixepoch())
        ON CONFLICT (harness, conversation, account) DO UPDATE SET owner = ?4 WHERE owner <> ?4 AND owner IN (SELECT id FROM owner WHERE kind = 'unknown')";
    store.prepare_cached(sql)?.execute(params![harness, conversation, account, owner])?;
    Ok(())
}
/// All files under the name that this one has are to be looked at: which of them is read can be another matter now. But for those that are
/// known to have no chat: that follows from their text alone, and they would take the lead from others once more.
fn look_at_all_of(change: &Connection, id: i64) -> Result<(), Error> {
    change.execute("UPDATE source SET is_behind = 1 WHERE (conversation, harness) = (SELECT conversation, harness FROM source WHERE id = ?1) AND NOT is_nobodys", [id])?;
    Ok(())
}
/// Its number in the store and its name in the index. It is made if it isn't there.
fn owner(store: &Connection, owner: &Owner) -> Result<(i64, Tag), Error> {
    let (kind, path) = owner.parts();
    let its = params![kind, path];
    let found = store.prepare_cached("SELECT id, tag FROM owner WHERE kind = ?1 AND path IS ?2")?.query_row(its, |row| Ok((row.get(0)?, row.get(1)?))).optional()?;
    Ok(match found {
        Some(found) => found,
        None => store.query_row("INSERT INTO owner (kind, path) VALUES (?1, ?2) RETURNING id, tag", its, |row| Ok((row.get(0)?, row.get(1)?)))?,
    })
}

fn put_pieces(change: &Connection, id: i64, tag: Tag, owner: Tag, step: &Step) -> Result<(), Error> {
    assert!(step.pieces.is_empty() || step.so_far.is_some() && step.chat.parent.is_none(), "a text that nobody keeps");
    // (its title is found by its words, too)
    change.prepare_cached("DELETE FROM piece WHERE chat = ?1 AND turn = 0 AND kind = 'speech'")?.execute([tag])?;
    if let (Some(title), None) = (&step.chat.title, &step.chat.parent) {
        let mut put = change.prepare_cached("INSERT INTO piece (source, kind, owner, chat, turn, at, title, body) VALUES (?1, 'speech', ?2, ?3, 0, ?4, ?5, '')")?;
        put.execute(params![id, owner, tag, step.chat.ended, title])?;
    }
    let mut put = change.prepare_cached("INSERT INTO piece (source, kind, owner, chat, turn, author, at, body) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)")?;
    for it in &step.pieces {
        let (kind, author) = match it.what {
            Said::ByUser => ("speech", "user"),
            Said::ByAgent => ("speech", "agent"),
            Said::Call => ("tool", ""),
        };
        put.execute(params![id, kind, owner, tag, it.turn, author, it.at, &*it.text])?;
    }
    Ok(())
}
