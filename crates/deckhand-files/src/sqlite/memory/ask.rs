//! What is asked of the index. **What somebody may see is a condition of every query** ([`Where`]), and nothing is taken out
//! afterwards: so no count, no rank and no page says anything of what they may not.

use super::{Error, Index, Owner, Tag, chats::harness};
use crate::{
    sqlite::query::{QueryLimits, Snapshot},
    transcript::Harness,
};
use rusqlite::{OptionalExtension, params, params_from_iter, types::Value};
use std::collections::BTreeSet;

/// What somebody may see, worked out once: `memory::Sees` of the core, as a query takes it.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Sees {
    /// Whose notes.
    pub notes: Those<Owner>,
    pub skills: Those<Owner>,
    /// In whose chats they see what was said, and in whose also the calls. It has to be with one of `sign_ins`, too.
    pub speech: Those<Owner>,
    pub calls: Those<Owner>,
    pub sign_ins: Those<SignIn>,
    /// The chat that they are in themselves. They see all of it, whosever it is.
    pub own: Option<Own>,
}
/// All there are, or these.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Those<T> {
    All,
    These(Vec<T>),
}
/// An account of a harness, by the real folder of its sign-in. `None`: the harness's own.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub struct SignIn {
    pub harness: Harness,
    pub folder: Option<String>,
}
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Own {
    pub sign_in: SignIn,
    pub conversation: String,
}
impl SignIn {
    /// As the tables have it: an empty one for the harness's own.
    pub(super) fn account(&self) -> &str {
        self.folder.as_deref().unwrap_or_default()
    }
}
impl Sees {
    pub fn everything() -> Self {
        Self { notes: Those::All, skills: Those::All, speech: Those::All, calls: Those::All, sign_ins: Those::All, own: None }
    }
    pub fn nothing() -> Self {
        let none = || Those::These(vec![]);
        Self { notes: none(), skills: none(), speech: none(), calls: none(), sign_ins: Those::These(vec![]), own: None }
    }
}

/// What is looked for. Each of these only takes something away.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Filter {
    /// Of nobody else.
    pub owner: Option<Owner>,
    pub harness: Option<Harness>,
    /// A part of its name, in any case.
    pub model: Option<String>,
    /// Seconds since 1970.
    pub since: Option<i64>,
    /// Only chats with calls that failed.
    pub errors: bool,
}

/// Something that has one of the words.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Hit {
    /// Its number in the index, until that is built anew.
    pub piece: i64,
    pub what: What,
    pub owner: Option<Owner>,
    /// What it is from, unless it is a note or a skill.
    pub chat: Option<Listing>,
    pub turn: u32,
    /// In seconds since 1970.
    pub at: i64,
    /// The chat's, or the note's.
    pub title: Option<String>,
    /// All of it: at most `PIECE` bytes for a chat.
    pub text: String,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum What {
    Note,
    Skill,
    Speech,
    Call,
}
/// A chat, as a list has it.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Listing {
    pub harness: Harness,
    pub conversation: String,
    /// `None`: the store doesn't know whose it is, so it is nobody's.
    pub owner: Option<Owner>,
    /// `None`: it has none.
    pub title: Option<String>,
    pub model: String,
    /// A helper's.
    pub role: String,
    /// The harness's name for the chat that started this helper.
    pub parent: Option<String>,
    pub ended: i64,
    /// 0: nobody has counted them, since it is an old one.
    pub turns: u32,
    pub failed_calls: u32,
}

/// A condition, and what is in it.
pub(super) struct Where {
    pub sql: String,
    pub values: Vec<Value>,
}
impl Where {
    pub fn and(&mut self, sql: &str, values: impl IntoIterator<Item = Value>) {
        self.sql = format!("{} AND ({sql})", self.sql);
        self.values.extend(values);
    }
    /// Which chats they see.
    pub fn chats(index: &Index, sees: &Sees) -> Result<Self, Error> {
        let mut it = Self { sql: index.owned("chat.owner", &sees.speech)?, values: vec![] };
        it.under(&sees.sign_ins, "chat.tag");
        it.or_own(index, sees, "chat.tag")?;
        Ok(it)
    }
    /// Which pieces they see.
    pub fn pieces(index: &Index, sees: &Sees) -> Result<Self, Error> {
        let owned = |owners| index.owned("piece.owner", owners);
        let sql = format!("(piece.kind = 'speech' AND {}) OR (piece.kind = 'tool' AND {} AND {})", owned(&sees.speech)?, owned(&sees.speech)?, owned(&sees.calls)?);
        let mut it = Self { sql: format!("({sql})"), values: vec![] };
        it.under(&sees.sign_ins, "piece.chat");
        it.or_own(index, sees, "piece.chat")?;
        it.sql = format!("({} OR (piece.kind = 'note' AND {}) OR (piece.kind = 'skill' AND {}))", it.sql, owned(&sees.notes)?, owned(&sees.skills)?);
        Ok(it)
    }
    fn under(&mut self, sign_ins: &Those<SignIn>, tag: &str) {
        if let Those::These(sign_ins) = sign_ins {
            let each = vec!["(harness = ? AND account = ?)"; sign_ins.len()].join(" OR ");
            let each = if each.is_empty() { "0" } else { &each };
            self.and(
                &format!("{tag} IN (SELECT chat FROM source WHERE chat IS NOT NULL AND ({each}))"),
                sign_ins.iter().flat_map(|it| [it.harness.name().to_owned().into(), it.account().to_owned().into()]),
            );
        }
    }
    fn or_own(&mut self, index: &Index, sees: &Sees, tag: &str) -> Result<(), Error> {
        let Some(Own { sign_in, conversation }) = &sees.own else { return Ok(()) };
        let sql = "SELECT chat FROM source JOIN chat ON chat.tag = source.chat WHERE source.harness = ?1 AND source.account = ?2 AND chat.conversation = ?3 LIMIT 1";
        let own: Option<Tag> = index.index.prepare_cached(sql)?.query_row(params![sign_in.harness.name(), sign_in.account(), conversation], |row| row.get(0)).optional()?;
        if let Some(own) = own {
            self.sql = format!("({} OR {tag} = {})", self.sql, blob(own));
        }
        Ok(())
    }
    /// The same of a filter, for a table that has a chat's `tag`.
    fn only(&mut self, index: &Index, filter: &Filter, tag: &str) -> Result<(), Error> {
        let Filter { owner, harness, model, since: _, errors } = filter;
        let table = tag.split('.').next().unwrap_or_default();
        if let Some(owner) = owner {
            self.and(&index.owned(&format!("{table}.owner"), &Those::These(vec![owner.clone()]))?, []);
        }
        let mut chat = Self { sql: "1".into(), values: vec![] };
        harness.iter().for_each(|it| chat.and("harness = ?", [it.name().to_owned().into()]));
        model.iter().for_each(|it| chat.and("instr(lower(model), lower(?)) > 0", [it.clone().into()]));
        if *errors {
            chat.and("failed_calls > 0", []);
        }
        if chat.sql != "1" {
            self.and(&format!("{tag} IN (SELECT tag FROM chat WHERE {})", chat.sql), chat.values);
        }
        Ok(())
    }
}
fn blob(tag: Tag) -> String {
    format!("x'{:016x}'", u64::from_be_bytes(tag))
}
/// Any of these words. Each is one as the index cuts them, whatever is in it.
fn any(words: &[&str]) -> String {
    words.iter().map(|word| format!("\"{}\"", word.replace('"', "\"\"").replace('\0', " "))).collect::<Vec<_>>().join(" OR ")
}

impl Index {
    /// That this column is one of theirs. An owner whom the store doesn't know has nothing.
    fn owned(&self, column: &str, owners: &Those<Owner>) -> Result<String, Error> {
        let Those::These(owners) = owners else { return Ok("1".into()) };
        let mut tag = self.store.prepare_cached("SELECT tag FROM owner WHERE kind = ?1 AND path IS ?2")?;
        let tags = owners.iter().map(|owner| tag.query_row(params![owner.parts().0, owner.parts().1], |row| row.get(0).map(blob)).optional());
        let tags: Vec<String> = tags.filter_map(Result::transpose).collect::<Result<_, _>>()?;
        Ok(format!("{column} IN ({})", tags.join(", ")))
    }
    fn owner_of(&self, tag: Tag) -> Result<Option<Owner>, Error> {
        let mut owner = self.store.prepare_cached("SELECT kind, path FROM owner WHERE tag = ?1")?;
        let owner: Option<(String, Option<String>)> = owner.query_row([tag], |row| Ok((row.get(0)?, row.get(1)?))).optional()?;
        Ok(owner.and_then(|(kind, path)| Owner::of(&kind, path)))
    }

    /// The best pieces with any of these words, by plain BM25: one of each chat.
    pub fn search(&self, sees: &Sees, words: &[&str], filter: &Filter, skip: usize, most: usize) -> Result<Vec<Hit>, Error> {
        if words.is_empty() {
            return Ok(vec![]);
        }
        let mut which = Where { sql: "words MATCH ?".into(), values: vec![any(words).into()] };
        let theirs = Where::pieces(self, sees)?;
        which.and(&theirs.sql, theirs.values);
        which.only(self, filter, "piece.chat")?;
        filter.since.iter().for_each(|since| which.and("piece.at >= ?", [(*since).into()]));
        let sql = format!("SELECT piece.id, piece.chat FROM words JOIN piece ON piece.id = words.rowid WHERE {} ORDER BY bm25(words, 2.0, 1.0), piece.id", which.sql);
        let mut found = self.index.prepare(&sql)?;
        let mut found = found.query(params_from_iter(which.values))?;
        let (mut chats, mut best) = (BTreeSet::<Tag>::new(), vec![]);
        while best.len() < skip.saturating_add(most)
            && let Some(row) = found.next()?
        {
            if row.get::<_, Option<Tag>>(1)?.is_none_or(|chat| chats.insert(chat)) {
                best.push(row.get::<_, i64>(0)?);
            }
        }
        best.into_iter().skip(skip).map(|id| self.hit(id)).collect()
    }
    fn hit(&self, id: i64) -> Result<Hit, Error> {
        let mut piece = self.index.prepare_cached("SELECT kind, owner, chat, turn, at, title, body FROM piece WHERE id = ?1")?;
        let (mut hit, owner, chat) = piece.query_row([id], |row| {
            let what = match row.get_ref(0)?.as_str()? {
                "note" => What::Note,
                "skill" => What::Skill,
                "speech" => What::Speech,
                _ => What::Call,
            };
            let hit = Hit {
                piece: id,
                what,
                owner: None,
                chat: None,
                turn: row.get::<_, Option<u32>>(3)?.unwrap_or(0),
                at: row.get(4)?,
                title: row.get::<_, Option<String>>(5)?.filter(|title| !title.is_empty()),
                text: row.get(6)?,
            };
            Ok((hit, row.get::<_, Tag>(1)?, row.get::<_, Option<Tag>>(2)?))
        })?;
        hit.owner = self.owner_of(owner)?;
        if let Some(tag) = chat {
            hit.chat = self.listings(&format!("tag = {}", blob(tag)), vec![])?.pop();
            hit.title = hit.chat.as_ref().and_then(|chat| chat.title.clone());
        }
        Ok(hit)
    }

    /// Which of these words are in nothing that they may see.
    pub fn nowhere(&self, sees: &Sees, words: &[&str]) -> Result<Vec<String>, Error> {
        let theirs = Where::pieces(self, sees)?;
        let mut is_there = self.index.prepare(&format!("SELECT 1 FROM words JOIN piece ON piece.id = words.rowid WHERE words MATCH ? AND {}", theirs.sql))?;
        let mut nowhere = vec![];
        for word in words {
            let values = [Value::from(any(&[word]))].into_iter().chain(theirs.values.iter().cloned());
            if !is_there.exists(params_from_iter(values))? {
                nowhere.push((*word).to_owned());
            }
        }
        Ok(nowhere)
    }

    /// The chats, the newest first, also those whose text isn't kept. Without helpers: those hang below the one that started them.
    pub fn chats(&self, sees: &Sees, filter: &Filter, skip: usize, most: usize) -> Result<Vec<Listing>, Error> {
        let mut which = Where::chats(self, sees)?;
        which.only(self, filter, "chat.tag")?;
        which.and("chat.parent IS NULL", []);
        filter.since.iter().for_each(|since| which.and("chat.ended >= ?", [(*since).into()]));
        let page = [skip, most].map(|n| Value::from(i64::try_from(n).unwrap_or(i64::MAX)));
        self.listings(&format!("{} ORDER BY ended DESC, tag LIMIT ?, ?", which.sql), which.values.into_iter().chain(page).collect())
    }
    /// The helpers that a chat started, the newest first.
    pub fn helpers(&self, sees: &Sees, harness: Harness, conversation: &str) -> Result<Vec<Listing>, Error> {
        let mut which = Where::chats(self, sees)?;
        which.and("chat.parent = ? AND chat.harness = ?", [conversation.to_owned().into(), harness.name().to_owned().into()]);
        self.listings(&format!("{} ORDER BY ended DESC, tag", which.sql), which.values)
    }
    fn listings(&self, which: &str, values: Vec<Value>) -> Result<Vec<Listing>, Error> {
        let mut chats = self.index.prepare_cached(&format!("SELECT harness, conversation, owner, title, model, role, parent, ended, turns, failed_calls FROM chat WHERE {which}"))?;
        let mut rows = chats.query(params_from_iter(values))?;
        let mut all = vec![];
        while let Some(row) = rows.next()? {
            let owner = self.owner_of(row.get(2)?)?;
            all.push(Listing {
                harness: harness(row, 0)?,
                conversation: row.get(1)?,
                owner,
                title: row.get(3)?,
                model: row.get(4)?,
                role: row.get(5)?,
                parent: row.get(6)?,
                ended: row.get(7)?,
                turns: row.get(8)?,
                failed_calls: row.get(9)?,
            });
        }
        Ok(all)
    }

    /// A copy of what they may see, for SQL that somebody wrote: the newest chats, and whether there are more. `only`: of this chat.
    pub fn snapshot(&self, sees: &Sees, only: Option<(Harness, &str)>, most: usize, limits: QueryLimits) -> Result<(Snapshot, bool), Error> {
        let mut which = Where::chats(self, sees)?;
        only.iter().for_each(|(harness, conversation)| which.and("chat.harness = ? AND chat.conversation = ?", [harness.name().to_owned().into(), (*conversation).to_owned().into()]));
        let sql = format!("SELECT tag, harness, conversation, owner, title, model, ended, turns, failed_calls FROM chat WHERE {} ORDER BY ended DESC, tag LIMIT {}", which.sql, most.saturating_add(1));
        let mut chats = self.index.prepare(&sql)?;
        type Its = (Tag, [Value; 8]);
        let chats =
            chats.query_map(params_from_iter(which.values), |row| Ok((row.get(0)?, [row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?, row.get(5)?, row.get(6)?, row.get(7)?, row.get(8)?])))?;
        let mut chats = chats.collect::<Result<Vec<Its>, _>>()?;
        let is_cut = chats.len() > most;
        chats.truncate(most);
        for (_, its) in &mut chats {
            let owner = if let Value::Blob(tag) = &its[2] { self.owner_of(tag.as_slice().try_into().unwrap_or_default())? } else { None };
            its[2] = owner.and_then(|owner| owner.parts().1.map(str::to_owned)).into();
        }
        let theirs = Where::pieces(self, sees)?;
        let mut pieces = self.index.prepare(&format!("SELECT turn, iif(kind = 'tool', 'tool', author), at, body FROM piece WHERE chat = ? AND turn > 0 AND {} ORDER BY id", theirs.sql))?;
        let snapshot = Snapshot::new(TABLES, &["sessions", "events"], limits, |copy| {
            let mut session = copy.prepare("INSERT INTO sessions VALUES (?1, ?2, ?3, ?4, ?5, datetime(?6, 'unixepoch'), ?7, ?8)")?;
            let mut event = copy.prepare("INSERT INTO events VALUES (?1, ?2, ?3, ?4, datetime(?5, 'unixepoch'), ?6)")?;
            for (tag, [harness, conversation, rest @ ..]) in &chats {
                session.execute(params_from_iter([conversation, harness].into_iter().chain(rest)))?;
                let mut rows = pieces.query(params_from_iter([Value::Blob(tag.to_vec())].into_iter().chain(theirs.values.iter().cloned())))?;
                while let Some(row) = rows.next()? {
                    let its: [Value; 4] = [row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?];
                    event.execute(params_from_iter([conversation, harness].into_iter().chain(&its)))?;
                }
            }
            Ok(())
        })?;
        Ok((snapshot, is_cut))
    }
}

/// What a query can ask. The names are v1's, as far as there is the same.
const TABLES: &str = "
CREATE TABLE sessions (session_id TEXT, harness TEXT, project TEXT, title TEXT, model TEXT, date TEXT, turn_count INTEGER, failed_calls INTEGER);
CREATE TABLE events (session_id TEXT, harness TEXT, seq INTEGER, role TEXT, date TEXT, body TEXT);
CREATE INDEX sessions_id ON sessions (session_id);
CREATE INDEX events_session ON events (session_id, seq);
";
