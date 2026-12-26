//! What is asked of the index. **What somebody may see is a condition of every query** ([`Theirs`]), and nothing is taken out
//! afterwards: so no count and no page says anything of what they may not. **The store alone says it.** The index is a copy of files, and
//! can be older or newer than the store: a chat that the store doesn't know is only there for who sees everything. So nothing here asks
//! the table `reading` for a chat but by the view `chat`, or beside one that it has given.
//!
//! What is asked gives an order, and never a number of BM25's: how common a word is counts in all texts, hidden ones too, so such a number
//! would say something of those.

use super::{
    ChatRef, Error, File, Index, Owner, Tag,
    chats::{FILE, WORK, file, sign_in, work},
    number::Number,
};
use crate::{
    sqlite::query::{QueryLimits, Snapshot},
    transcript::{Harness, Work},
};
use rusqlite::{OptionalExtension, Row, params, params_from_iter, types::Value};
use std::collections::BTreeSet;

/// What somebody may see, worked out once: `memory::Sees` of the core, as a query takes it.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Sees {
    /// Whose notes.
    pub notes: Those<Owner>,
    pub skills: Those<Owner>,
    /// Whether of these also what nobody can say whose it is.
    pub nobodys: bool,
    /// In whose chats they see what was said, and in whose also the calls. It has to be with one of `sign_ins`, too.
    pub speech: Those<Owner>,
    pub calls: Those<Owner>,
    pub sign_ins: Those<SignIn>,
    /// The chat that they are in themselves. They see all of it as long as nobody can say whose it is. (That it is theirs is only their own
    /// word, and opens nothing of anybody else's.)
    pub own: Option<Own>,
    /// Only chats in which something was said since then are searched, in seconds since 1970: for so long the user keeps them. Older ones
    /// are on the lists.
    pub since: i64,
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
        Self { notes: Those::All, skills: Those::All, nobodys: true, speech: Those::All, calls: Those::All, sign_ins: Those::All, own: None, since: i64::MIN }
    }
    pub fn nothing() -> Self {
        let none = || Those::These(vec![]);
        Self { notes: none(), skills: none(), nobodys: false, speech: none(), calls: none(), sign_ins: Those::These(vec![]), own: None, since: i64::MAX }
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
/// (In the order of their numbers: [`Number`].)
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum What {
    Speech,
    Call,
    Note,
    Skill,
}
/// A chat, as a list has it.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Listing {
    /// Two accounts can have the same conversation, as far as each has gone on with it.
    pub sign_in: SignIn,
    pub conversation: String,
    /// `None`: the store doesn't know whose it is, so it is nobody's.
    pub owner: Option<Owner>,
    /// `None`: it has none.
    pub title: Option<String>,
    pub model: String,
    /// A helper's.
    pub role: String,
    /// The harness's name for the chat that started this helper, if that is there.
    pub parent: Option<String>,
    pub ended: i64,
    pub turns: u32,
    /// `None` for who doesn't see its calls.
    pub work: Option<Work>,
}

/// A chat, with its names in the store and in the index.
struct Known {
    tag: Tag,
    reading: i64,
    is: Listing,
}

/// A condition, and what is in it.
#[derive(Clone)]
struct Where {
    sql: String,
    values: Vec<Value>,
}
impl Where {
    fn new(sql: impl Into<String>, values: impl IntoIterator<Item = Value>) -> Self {
        Self { sql: sql.into(), values: values.into_iter().collect() }
    }
    fn and(&mut self, other: Self) {
        self.sql = format!("{} AND ({})", self.sql, other.sql);
        self.values.extend(other.values);
    }
    fn any(all: impl IntoIterator<Item = Self>) -> Self {
        let (sql, values): (Vec<_>, Vec<_>) = all.into_iter().map(|it| (format!("({})", it.sql), it.values)).unzip();
        Self::new(if sql.is_empty() { "0".into() } else { sql.join(" OR ") }, values.concat())
    }
}

/// Chats by their tags, as the store has just said which they are: a list in JSON. `None`: all there are, also those that it doesn't know.
struct Chats(Option<Value>);
impl Chats {
    fn has(&self, tag: &str) -> Where {
        self.0.as_ref().map_or_else(|| Where::new(format!("{tag} IS NOT NULL"), []), |tags| Where::new(format!("{tag} IN (SELECT unhex(value) FROM json_each(?))"), [tags.clone()]))
    }
}
/// What of the chats somebody sees: in which what was said, and in which of these also the calls. **Whatever is known of calls, like how
/// many failed, is of the second kind.**
struct Theirs {
    speech: Chats,
    calls: Chats,
}

/// Of a `chat`: all of its text is here, and it isn't older than what is searched. (A helper's is only on the lists.)
const HAS_TEXT: &str = "has_text AND parent IS NULL AND ended >= ?";
/// The pieces of these readings.
fn of(readings: Where) -> Where {
    Where::new(format!("words.rowid {} IN (SELECT id FROM {})", Number::READING, readings.sql), readings.values)
}

fn blob(tag: Tag) -> String {
    format!("x'{:016x}'", u64::from_be_bytes(tag))
}
/// Any of these words. Each is one as the index cuts them, whatever is in it, and an empty one is none.
fn any(words: &[&str]) -> String {
    words.iter().filter(|word| !word.is_empty()).map(|word| format!("\"{}\"", word.replace('"', "\"\"").replace('\0', " "))).collect::<Vec<_>>().join(" OR ")
}

impl Index {
    /// That this column has one of these owners. One whom the store doesn't know has nothing. `None`: whoever it is.
    fn owned(&self, column: &str, owners: &Those<Owner>) -> Result<Option<String>, Error> {
        let Those::These(owners) = owners else { return Ok(None) };
        let mut tag = self.store.prepare_cached("SELECT tag FROM owner WHERE kind = ?1 AND path IS ?2")?;
        let tags = owners.iter().map(|owner| tag.query_row(params![owner.parts().0, owner.parts().1], |row| row.get(0).map(blob)).optional());
        let tags: Vec<String> = tags.filter_map(Result::transpose).collect::<Result<_, _>>()?;
        Ok(Some(format!("{column} IN ({})", tags.join(", "))))
    }
    /// The chats that are all of these owners', with one of the accounts; and `own`, if it is nobody's.
    fn chats_of(&self, owners: &[&Those<Owner>], sign_ins: &Those<SignIn>, own: Option<&Own>) -> Result<Chats, Error> {
        let owners = owners.iter().filter_map(|owners| self.owned("owner.tag", owners).transpose()).collect::<Result<Vec<_>, _>>()?;
        let is = |it: &SignIn| Where::new("harness = ? AND account = ?", [it.harness.name().to_owned().into(), it.account().to_owned().into()]);
        if owners.is_empty() && *sign_ins == Those::All {
            return Ok(Chats(None));
        }
        let mut which = Where::new(owners.iter().map(|owned| format!("{owned} AND ")).collect::<String>() + "1", []);
        if let Those::These(sign_ins) = sign_ins {
            which.and(Where::any(sign_ins.iter().map(is)));
        }
        let own = own.map(|own| {
            let mut it = is(&own.sign_in);
            it.and(Where::new("conversation = ? AND owner.kind = 'unknown'", [own.conversation.clone().into()]));
            it
        });
        let Where { sql, values } = Where::any([which].into_iter().chain(own));
        let mut tags = self.store.prepare(&format!("SELECT json_group_array(hex(chat.tag)) FROM chat JOIN owner ON owner.id = chat.owner WHERE {sql}"))?;
        Ok(Chats(Some(tags.query_row(params_from_iter(values), |row| row.get(0))?)))
    }
    fn theirs(&self, sees: &Sees) -> Result<Theirs, Error> {
        let Sees { speech, calls, sign_ins, own, .. } = sees;
        Ok(Theirs { speech: self.chats_of(&[speech], sign_ins, own.as_ref())?, calls: self.chats_of(&[speech, calls], sign_ins, own.as_ref())? })
    }
    /// **What of all that has words they find:** every query for words has this condition.
    fn texts(&self, sees: &Sees, theirs: &Theirs) -> Result<Where, Error> {
        let kind = |what: What, mut which: Where| {
            which.and(Where::new(format!("words.rowid {} = {}", Number::WHAT, what as i64), []));
            which
        };
        let chats = |chats: &Chats| {
            let mut which = chats.has("tag");
            which.and(Where::new(HAS_TEXT, [sees.since.into()]));
            of(Where { sql: format!("chat WHERE {}", which.sql), ..which })
        };
        let known = if sees.nobodys { "1".into() } else { self.known("owner")? };
        let notes = |owners| {
            let mut which = self.notes_of(owners)?;
            which.and(Where::new(&*known, []));
            Ok::<_, Error>(of(which))
        };
        Ok(Where::any([kind(What::Speech, chats(&theirs.speech)), kind(What::Call, chats(&theirs.calls)), kind(What::Note, notes(&sees.notes)?), kind(What::Skill, notes(&sees.skills)?)]))
    }
    /// That somebody can say whose it is that has this owner.
    fn known(&self, column: &str) -> Result<String, Error> {
        let mut tags = self.store.prepare_cached("SELECT tag FROM owner WHERE kind <> 'unknown'")?;
        let tags: Vec<String> = tags.query_map([], |row| row.get(0).map(blob))?.collect::<Result<_, _>>()?;
        Ok(format!("{column} IN ({})", tags.join(", ")))
    }
    /// Their notes and skills. (Nothing else has an owner in the index.)
    fn notes_of(&self, owners: &Those<Owner>) -> Result<Where, Error> {
        let owned = self.owned("owner", owners)?.unwrap_or_else(|| "owner IS NOT NULL".into());
        Ok(Where::new(format!("reading WHERE root IS NULL AND {owned}"), []))
    }

    /// Which chats a filter leaves.
    fn filtered(&self, filter: &Filter, theirs: &Theirs) -> Result<Where, Error> {
        let Filter { owner, harness, model, since: _, errors } = filter;
        let mut which = Where::new("1", []);
        if let Some(owner) = owner {
            which.and(self.chats_of(&[&Those::These(vec![owner.clone()])], &Those::All, None)?.has("tag"));
        }
        harness.iter().for_each(|it| which.and(Where::new("harness = ?", [it.name().to_owned().into()])));
        model.iter().for_each(|it| which.and(Where::new("instr(lower(model), lower(?)) > 0", [it.clone().into()])));
        if *errors {
            which.and(Where::new("failed_calls > 0", []));
            which.and(theirs.calls.has("tag"));
        }
        Ok(which)
    }
    fn owner_of(&self, tag: Tag) -> Result<Option<Owner>, Error> {
        let mut owner = self.store.prepare_cached("SELECT kind, path FROM owner WHERE tag = ?1")?;
        let owner: Option<(String, Option<String>)> = owner.query_row([tag], |row| Ok((row.get(0)?, row.get(1)?))).optional()?;
        Ok(owner.and_then(|(kind, path)| Owner::of(&kind, path)))
    }

    /// The best pieces with any of these words, by plain BM25: one of each chat.
    pub fn search(&self, sees: &Sees, words: &[&str], filter: &Filter, skip: usize, most: usize) -> Result<Vec<Hit>, Error> {
        let words = any(words);
        if words.is_empty() {
            return Ok(vec![]);
        }
        let theirs = self.theirs(sees)?;
        let mut which = Where::new("words MATCH ?", [words.into()]);
        which.and(self.texts(sees, &theirs)?);
        if *filter != (Filter { since: filter.since, ..Filter::default() }) {
            let Where { sql, values } = self.filtered(filter, &theirs)?;
            let chats = of(Where::new(format!("chat WHERE {sql}"), values));
            // (a note has nothing that the others ask for)
            let owner = filter.owner.clone().filter(|owner| *filter == Filter { owner: Some(owner.clone()), since: filter.since, ..Filter::default() });
            let notes = owner.map(|owner| self.notes_of(&Those::These(vec![owner]))).transpose()?.map(of);
            which.and(Where::any([chats].into_iter().chain(notes)));
        }
        filter.since.iter().for_each(|since| which.and(Where::new("(SELECT at FROM piece WHERE id = words.rowid) >= ?", [(*since).into()])));
        let mut found = self.index.prepare(&format!("SELECT rowid FROM words WHERE {} ORDER BY bm25(words, 2.0, 1.0), rowid", which.sql))?;
        let mut found = found.query(params_from_iter(which.values))?;
        let (mut chats, mut best) = (BTreeSet::new(), vec![]);
        while best.len() < skip.saturating_add(most)
            && let Some(row) = found.next()?
        {
            let number = Number::of(row.get(0)?);
            if matches!(number.what, What::Note | What::Skill) || chats.insert(number.reading) {
                best.push(number);
            }
        }
        best.into_iter().skip(skip).map(|number| self.hit(number, &theirs)).collect()
    }
    fn hit(&self, number: Number, theirs: &Theirs) -> Result<Hit, Error> {
        let mut piece = self.index.prepare_cached("SELECT turn, at, title, body FROM piece WHERE id = ?1")?;
        let mut hit = piece.query_row([number.id()], |row| {
            let title = row.get::<_, Option<String>>(2)?.filter(|title| !title.is_empty());
            Ok(Hit { piece: number.id(), what: number.what, owner: None, chat: None, turn: row.get::<_, Option<u32>>(0)?.unwrap_or(0), at: row.get(1)?, title, text: row.get(3)? })
        })?;
        if let What::Speech | What::Call = number.what {
            hit.chat = self.listings(Where::new("id = ?", [number.reading.into()]), theirs)?.pop().map(|it| it.is);
            (hit.title, hit.owner) = hit.chat.as_ref().map(|chat| (chat.title.clone(), chat.owner.clone())).unwrap_or_default();
        } else {
            let owner = self.index.prepare_cached("SELECT owner FROM reading WHERE id = ?1")?.query_row([number.reading], |row| row.get(0))?;
            hit.owner = self.owner_of(owner)?;
        }
        Ok(hit)
    }

    /// Which of these words are in nothing that they may see.
    pub fn nowhere(&self, sees: &Sees, words: &[&str]) -> Result<Vec<String>, Error> {
        let theirs = self.texts(sees, &self.theirs(sees)?)?;
        let words = || words.iter().filter(|word| !word.is_empty());
        // (all in one query: then who may see what is worked out once)
        let sql = format!("SELECT value FROM json_each(?) AS word WHERE NOT EXISTS (SELECT 1 FROM words WHERE words MATCH word.value AND ({}))", theirs.sql);
        let asked = serde_json::Value::from_iter(words().map(|word| any(&[word]))).to_string();
        let mut nowhere = self.index.prepare(&sql)?;
        let nowhere = nowhere.query_map(params_from_iter([asked.into()].into_iter().chain(theirs.values)), |row| row.get(0))?.collect::<Result<BTreeSet<String>, _>>()?;
        Ok(words().filter(|word| nowhere.contains(&any(&[word]))).map(|word| (*word).to_owned()).collect())
    }

    /// The chats, the newest first, also those whose text isn't kept. Without helpers: those hang below the one that started them.
    pub fn chats(&self, sees: &Sees, filter: &Filter, skip: usize, most: usize) -> Result<Vec<Listing>, Error> {
        let theirs = self.theirs(sees)?;
        let mut which = theirs.speech.has("tag");
        which.and(self.filtered(filter, &theirs)?);
        which.and(Where::new("parent IS NULL", []));
        filter.since.iter().for_each(|since| which.and(Where::new("ended >= ?", [(*since).into()])));
        which.sql += " ORDER BY ended DESC, tag LIMIT ?, ?";
        which.values.extend([skip, most].map(|n| Value::from(i64::try_from(n).unwrap_or(i64::MAX))));
        Ok(self.listings(which, &theirs)?.into_iter().map(|it| it.is).collect())
    }
    /// The helpers that a chat started, the newest first.
    pub fn helpers(&self, sees: &Sees, harness: Harness, conversation: &str) -> Result<Vec<Listing>, Error> {
        let theirs = self.theirs(sees)?;
        let (mut which, its) = (theirs.speech.has("tag"), theirs.speech.has("its.tag"));
        let started = format!("EXISTS (SELECT 1 FROM reading AS its WHERE its.path = chat.parent AND its.root = chat.root AND its.conversation = ? AND {})", its.sql);
        which.and(Where::new(format!("harness = ? AND {started}"), [harness.name().to_owned().into(), conversation.to_owned().into()].into_iter().chain(its.values)));
        which.sql += " ORDER BY ended DESC, tag";
        Ok(self.listings(which, &theirs)?.into_iter().map(|it| it.is).collect())
    }
    /// **Every fact about a chat that leaves comes from here,** and those about its calls only to who sees these.
    fn listings(&self, which: Where, theirs: &Theirs) -> Result<Vec<Known>, Error> {
        let (calls, parents) = (theirs.calls.has("tag"), theirs.speech.has("its.tag"));
        let mut chats = self.index.prepare_cached(&format!(
            "SELECT tag, id, harness, account, conversation, title, model, role, ended, turns, {},
               (SELECT its.conversation FROM reading AS its WHERE its.path = chat.parent AND its.root = chat.root AND {}), {WORK}
             FROM chat WHERE {}",
            calls.sql, parents.sql, which.sql
        ))?;
        let listing = |row: &Row<'_>| {
            let is = Listing {
                sign_in: sign_in(row, 2)?,
                conversation: row.get(4)?,
                owner: None,
                title: row.get(5)?,
                model: row.get(6)?,
                role: row.get(7)?,
                parent: row.get(11)?,
                ended: row.get(8)?,
                turns: row.get(9)?,
                work: row.get::<_, bool>(10)?.then(|| work(row, 12)).transpose()?,
            };
            Ok(Known { tag: row.get(0)?, reading: row.get(1)?, is })
        };
        let values = calls.values.into_iter().chain(parents.values).chain(which.values);
        let mut all = chats.query_map(params_from_iter(values), listing)?.collect::<Result<Vec<Known>, _>>()?;
        let mut owner = self.store.prepare_cached("SELECT owner.tag FROM chat JOIN owner ON owner.id = chat.owner WHERE chat.tag = ?1")?;
        for it in &mut all {
            it.is.owner = owner.query_row([it.tag], |row| row.get(0)).optional()?.map(|owner| self.owner_of(owner)).transpose()?.flatten();
        }
        Ok(all)
    }

    /// In which files a chat is that they may see: first the one that is read, and of chats of one name first the newest. Also of one whose
    /// text isn't kept.
    pub fn files_of(&self, sees: &Sees, chat: &ChatRef) -> Result<Vec<File>, Error> {
        let mut which = self.theirs(sees)?.speech.has("lead.tag");
        which.and(match chat {
            ChatRef::Named { harness, conversation } => Where::new("lead.harness = ? AND lead.conversation = ?", [harness.name().to_owned().into(), conversation.clone().into()]),
            ChatRef::V1(name) => Where::new("lead.tag IN (SELECT it.tag FROM reading AS it JOIN root AS its ON its.id = it.root WHERE it.v1_name = ?)", [name.clone().into()]),
        });
        let sql = format!(
            "SELECT {FILE} FROM chat AS lead JOIN reading ON reading.tag = lead.tag JOIN root ON root.id = reading.root
             WHERE {} ORDER BY lead.ended DESC, lead.tag, reading.id <> lead.id, reading.path",
            which.sql
        );
        Ok(self.index.prepare(&sql)?.query_map(params_from_iter(which.values), file)?.collect::<Result<_, _>>()?)
    }

    /// A copy of what they may see, for SQL that somebody wrote: the newest chats, and whether there are more. `only`: those with this name.
    pub fn snapshot(&self, sees: &Sees, only: Option<(Harness, &str)>, most: usize, limits: QueryLimits) -> Result<(Snapshot, bool), Error> {
        let theirs = self.theirs(sees)?;
        let mut which = theirs.speech.has("tag");
        if let Some((harness, conversation)) = only {
            which.and(Where::new("harness = ? AND conversation = ?", [harness.name().to_owned().into(), conversation.to_owned().into()]));
        }
        which.sql += &format!(" ORDER BY ended DESC, tag LIMIT {}", most.saturating_add(1));
        let mut chats = self.listings(which, &theirs)?;
        let is_cut = chats.len() > most;
        chats.truncate(most);
        // (whoever sees a chat sees what was said in it, and its calls if they see facts about these)
        let (what, call) = (format!("id {}", Number::WHAT), What::Call as i64);
        let mut pieces_of = self.index.prepare(&format!(
            "SELECT turn, iif({what} = {call}, 'tool', author), at, body FROM piece
             WHERE id BETWEEN ?1 AND ?2 AND iif({what} = {call}, ?3, turn > 0) AND EXISTS (SELECT 1 FROM reading WHERE id = ?4 AND {HAS_TEXT}) ORDER BY id"
        ))?;
        let snapshot = Snapshot::new(TABLES, &["sessions", "events"], limits, |copy| {
            let mut session = copy.prepare("INSERT INTO sessions VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, datetime(?8, 'unixepoch'), ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17)")?;
            let mut event = copy.prepare("INSERT INTO events VALUES (?1, ?2, ?3, ?4, datetime(?5, 'unixepoch'), ?6)")?;
            let mut names = BTreeSet::new();
            for Known { tag, reading, is: chat } in &chats {
                // (the newest of a name has it, and another one with its tag)
                let name = if names.insert(&chat.conversation) { chat.conversation.clone() } else { format!("{}@{:016x}", chat.conversation, u64::from_be_bytes(*tag)) };
                let harness = chat.sign_in.harness.name();
                let project = chat.owner.as_ref().and_then(|owner| owner.parts().1);
                let Work { calls, failed_calls, failed_in_a_row, interrupted, tokens_in, tokens_out, tokens_from_cache, cost } = chat.work.unwrap_or_default();
                let number = |n: Option<u64>| n.map(|n| n as i64);
                let [calls, failed, in_a_row, interrupted] = [calls, failed_calls, failed_in_a_row, interrupted].map(number);
                let ([tokens_in, tokens_out, cached], cost) = ([tokens_in, tokens_out, tokens_from_cache].map(number), cost.map(|cost| cost as f64 / 1e6));
                session.execute(params![
                    name,
                    harness,
                    project,
                    chat.sign_in.account(),
                    chat.model,
                    chat.title,
                    chat.role,
                    chat.ended,
                    chat.turns,
                    calls,
                    failed,
                    in_a_row,
                    interrupted,
                    tokens_in,
                    tokens_out,
                    cached,
                    cost
                ])?;
                let [first, last] = Number::all_of(*reading);
                let mut rows = pieces_of.query(params![first, last, chat.work.is_some(), reading, sees.since])?;
                while let Some(row) = rows.next()? {
                    event.execute(params![name, harness, row.get::<_, i64>(0)?, row.get::<_, String>(1)?, row.get::<_, i64>(2)?, row.get::<_, String>(3)?])?;
                }
            }
            Ok(())
        })?;
        Ok((snapshot, is_cut))
    }
}

/// What a query can ask. The names are v1's, as far as there is the same. (NULL: the harness doesn't write that down, or whoever asks
/// doesn't see the calls of that chat.)
const TABLES: &str = "
CREATE TABLE sessions (
  session_id TEXT, harness TEXT, project TEXT, account TEXT, model TEXT, title TEXT, agent_role TEXT, date TEXT, turn_count INTEGER,
  tool_calls INTEGER, failed_calls INTEGER, max_err_streak INTEGER, interrupts INTEGER,
  input_tokens INTEGER, output_tokens INTEGER, cache_read_tokens INTEGER, cost_usd REAL
);
CREATE TABLE events (session_id TEXT, harness TEXT, seq INTEGER, role TEXT, date TEXT, body TEXT);
CREATE INDEX sessions_id ON sessions (session_id);
CREATE INDEX events_session ON events (session_id, seq);
";
