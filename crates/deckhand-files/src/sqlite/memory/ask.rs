//! What is asked of the index. **What somebody may see is a condition of every query** ([`Theirs`]), and nothing is taken out
//! afterwards: so no count and no page says anything of what they may not. **The store alone says it.** The index is a copy of files, and
//! can be older or newer than the store: a chat that the store doesn't know is only there for who sees everything. So nothing here asks
//! the table `reading` for a chat but by the view `chat`, or beside one that it has given.
//!
//! What is asked gives an order, and never a number of BM25's: how common a word is counts in all texts, hidden ones too, so such a number
//! would say something of those.

use super::{
    Error, File, Index, Owner, Tag,
    chats::{FILE, WORK, file, sign_in, values, work},
    number::Number,
    own,
};
use crate::{
    secrets::hidden_with_addresses,
    sqlite::query::{QueryLimits, Snapshot},
    transcript::{Harness, Work},
};
use rusqlite::{Connection, OptionalExtension, Row, params, params_from_iter, types::Value};
use std::{
    cmp::Reverse,
    collections::{BTreeMap, BTreeSet},
};

/// What somebody may see, worked out once: `memory::Sees` of the core, as a query takes it.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Sees {
    /// For a remote SQL snapshot, the only folder labels it may contain. No sign-in directory goes into such a copy.
    pub labels: Option<BTreeMap<String, String>>,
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
    pub own: Option<OwnChat>,
    /// Whose entries, by the names of their timelines.
    pub timelines: Those<String>,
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
pub struct OwnChat {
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
        Self { labels: None, notes: Those::All, skills: Those::All, nobodys: true, speech: Those::All, calls: Those::All, sign_ins: Those::All, own: None, timelines: Those::All, since: i64::MIN }
    }
    pub fn nothing() -> Self {
        let none = || Those::These(vec![]);
        Self {
            labels: Some(BTreeMap::new()),
            notes: none(),
            skills: none(),
            nobodys: false,
            speech: none(),
            calls: none(),
            sign_ins: Those::These(vec![]),
            own: None,
            timelines: Those::These(vec![]),
            since: i64::MAX,
        }
    }
}

/// What is looked for. Each of these only takes something away.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Filter {
    /// Only these kinds: [`What::Speech`] is chats, with their calls.
    pub only: Option<What>,
    /// Of nobody else. `timelines`: which are theirs.
    pub owner: Option<Owner>,
    pub timelines: Vec<String>,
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
    /// What it is from, unless it is a note, a skill or an entry.
    pub chat: Option<Listing>,
    /// Of these: the id of the note, the skill or the timeline.
    pub id: Option<String>,
    /// Or the number of the entry.
    pub turn: u32,
    /// In seconds since 1970.
    pub at: i64,
    /// The chat's, or the note's.
    pub title: Option<String>,
    /// All of it: at most `PIECE` bytes for a chat.
    pub text: String,
    /// Some of it around the words that were looked for.
    pub excerpt: String,
}
/// (In the order of their numbers: [`Number`].)
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum What {
    Speech,
    Call,
    Note,
    Skill,
    Entry,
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
    pub started: i64,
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
        Self::new(if sql.is_empty() { "0".into() } else { format!("({})", sql.join(" OR ")) }, values.concat())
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
/// The entries of these timelines.
fn entries_of(timelines: &Those<String>) -> Where {
    match timelines {
        Those::All => Where::new("reading WHERE timeline IS NOT NULL", []),
        Those::These(ids) => Where::new("reading WHERE timeline IN (SELECT value FROM json_each(?))", [serde_json::Value::from(ids.clone()).to_string().into()]),
    }
}
/// The pieces of these readings.
fn of(readings: Where) -> Where {
    Where::new(format!("words.rowid {} IN (SELECT id FROM {})", Number::READING, readings.sql), readings.values)
}

/// All that is known of a chat that nobody has read.
fn unread(sign_in: SignIn, conversation: String, ended: i64) -> Listing {
    let (title, model, role) = (None, String::new(), String::new());
    Listing { sign_in, conversation, owner: None, title, model, role, parent: None, started: ended, ended, turns: 0, work: None }
}
fn blob(tag: Tag) -> String {
    format!("x'{:016x}'", u64::from_be_bytes(tag))
}
/// Any of these words, or every one. Each is one as the index cuts them, whatever is in it, and an empty one is none.
fn any(words: &[&str]) -> String {
    quoted(words).collect::<Vec<_>>().join(" OR ")
}
fn every(words: &[&str]) -> String {
    quoted(words).collect::<Vec<_>>().join(" ")
}
fn quoted(words: &[&str]) -> impl Iterator<Item = String> {
    words.iter().filter(|word| !word.is_empty()).map(|word| format!("\"{}\"", word.replace('"', "\"\"").replace('\0', " ")))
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
    fn chats_of(&self, owners: &[&Those<Owner>], sign_ins: &Those<SignIn>, own: Option<&OwnChat>) -> Result<Chats, Error> {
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
        let entries = of(entries_of(&sees.timelines));
        Ok(Where::any([
            kind(What::Speech, chats(&theirs.speech)),
            kind(What::Call, chats(&theirs.calls)),
            kind(What::Note, notes(&sees.notes)?),
            kind(What::Skill, notes(&sees.skills)?),
            kind(What::Entry, entries),
        ]))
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
        let Filter { only: _, timelines: _, owner, harness, model, since: _, errors } = filter;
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

    /// What a filter leaves of all that has words.
    fn leaves(&self, filter: &Filter, theirs: &Theirs) -> Result<Where, Error> {
        let mut which = Where::new("1", []);
        if let Some(only) = filter.only {
            let is_one = if only == What::Speech { "< 2".into() } else { format!("= {}", only as i64) };
            which.and(Where::new(format!("words.rowid {} {is_one}", Number::WHAT), []));
        }
        let narrows = Filter { only: None, since: None, ..filter.clone() };
        if narrows != Filter::default() {
            let Where { sql, values } = self.filtered(filter, theirs)?;
            let chats = of(Where::new(format!("chat WHERE {sql}"), values));
            // (nothing else has what the others ask for)
            let is_owners = narrows == Filter { owner: narrows.owner.clone(), timelines: narrows.timelines.clone(), ..Filter::default() };
            let owner = filter.owner.clone().filter(|_| is_owners);
            let own = owner.map(|owner| Ok::<_, Error>([of(self.notes_of(&Those::These(vec![owner]))?), of(entries_of(&Those::These(filter.timelines.clone())))])).transpose()?;
            which.and(Where::any([chats].into_iter().chain(own.into_iter().flatten())));
        }
        filter.since.iter().for_each(|since| which.and(Where::new("(SELECT at FROM piece WHERE id = words.rowid) >= ?", [(*since).into()])));
        Ok(which)
    }
    /// The best pieces with any of these words, by plain BM25: one of each chat and skill.
    pub fn search(&self, sees: &Sees, words: &[&str], filter: &Filter, skip: usize, most: usize) -> Result<Vec<Hit>, Error> {
        let words = any(words);
        if words.is_empty() {
            return Ok(vec![]);
        }
        let theirs = self.theirs(sees)?;
        let mut which = Where::new("words MATCH ?", [words.clone().into()]);
        which.and(self.texts(sees, &theirs)?);
        which.and(self.leaves(filter, &theirs)?);
        let sql = format!("SELECT rowid FROM words WHERE {} ORDER BY bm25(words, 2.0, 1.0), rowid", which.sql);
        self.found(&sql, which.values, (skip, most), &theirs, Some(&words))
    }
    /// The newest notes, skills or entries. (Of chats [`Index::chats`] says it.)
    pub fn newest(&self, sees: &Sees, filter: &Filter, skip: usize, most: usize) -> Result<Vec<Hit>, Error> {
        let theirs = self.theirs(sees)?;
        let mut which = self.texts(sees, &theirs)?;
        which.and(self.leaves(filter, &theirs)?);
        let own = format!("SELECT id {0} AS first, (id {0}) + {1} AS last FROM reading WHERE root IS NULL", Number::BEGINS, Number::all_of(0)[1]);
        let sql = format!("SELECT words.id FROM ({own}) JOIN piece AS words ON words.id BETWEEN first AND last WHERE {} ORDER BY at DESC, words.id DESC", which.sql);
        self.found(&sql, which.values, (skip, most), &theirs, None)
    }
    fn found(&self, sql: &str, values: Vec<Value>, (skip, most): (usize, usize), theirs: &Theirs, words: Option<&str>) -> Result<Vec<Hit>, Error> {
        let mut found = self.index.prepare(sql)?;
        let mut found = found.query(params_from_iter(values))?;
        let (mut readings, mut best) = (BTreeSet::new(), vec![]);
        while best.len() < skip.saturating_add(most)
            && let Some(row) = found.next()?
        {
            let number = Number::of(row.get(0)?);
            if number.what == What::Entry || readings.insert(number.reading) {
                best.push(number);
            }
        }
        best.into_iter().skip(skip).map(|number| self.hit(number, theirs, words)).collect()
    }
    fn hit(&self, number: Number, theirs: &Theirs, words: Option<&str>) -> Result<Hit, Error> {
        let mut piece = self.index.prepare_cached("SELECT turn, at, title, body FROM piece WHERE id = ?1")?;
        let mut hit = piece.query_row([number.id()], |row| {
            let title = row.get::<_, Option<String>>(2)?.filter(|title| !title.is_empty());
            let (turn, text): (Option<u32>, String) = (row.get(0)?, row.get(3)?);
            Ok(Hit { piece: number.id(), what: number.what, owner: None, chat: None, id: None, turn: turn.unwrap_or(0), at: row.get(1)?, title, text, excerpt: String::new() })
        })?;
        hit.excerpt = match words {
            Some(words) => {
                let mut excerpt = self.index.prepare_cached("SELECT snippet(words, -1, '', '', '…', 40) FROM words WHERE words MATCH ?1 AND rowid = ?2")?;
                excerpt.query_row(params![words, number.id()], |row| row.get(0))?
            }
            None => hit.text.clone(),
        };
        if let What::Speech | What::Call = number.what {
            hit.chat = self.listings(Where::new("id = ?", [number.reading.into()]), theirs)?.pop().map(|it| it.is);
            (hit.title, hit.owner) = hit.chat.as_ref().map(|chat| (chat.title.clone(), chat.owner.clone())).unwrap_or_default();
            return Ok(hit);
        }
        let mut reading = self.index.prepare_cached("SELECT owner, path, timeline FROM reading WHERE id = ?1")?;
        let (owner, path, timeline): (Option<Tag>, String, Option<String>) = reading.query_row([number.reading], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?;
        hit.owner = owner.map(|owner| self.owner_of(owner)).transpose()?.flatten();
        if let Some(timeline) = timeline {
            hit.turn = number.entry(own::part(&timeline, &path));
            hit.id = Some(timeline);
        } else {
            hit.id = Some(path);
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

    /// The chats, the newest first, also those whose text isn't kept. Without helpers: those hang below the one that started them. Who sees
    /// everything has also those that nobody has read yet, by the names and dates of their files. (Whose they are nobody knows so far.)
    pub fn chats(&self, sees: &Sees, filter: &Filter, skip: usize, most: usize) -> Result<Vec<Listing>, Error> {
        let theirs = self.theirs(sees)?;
        let mut which = theirs.speech.has("tag");
        which.and(self.filtered(filter, &theirs)?);
        which.and(Where::new("parent IS NULL", []));
        filter.since.iter().for_each(|since| which.and(Where::new("ended >= ?", [(*since).into()])));
        which.sql += " ORDER BY ended DESC, tag LIMIT ?";
        let upto = skip.saturating_add(most);
        which.values.push(i64::try_from(upto).unwrap_or(i64::MAX).into());
        let mut all: Vec<_> = self.listings(which, &theirs)?.into_iter().map(|it| it.is).collect();
        if theirs.speech.0.is_none() && (&filter.owner, &filter.model, filter.errors) == (&None, &None, false) {
            all.extend(self.unread(filter, upto)?);
            all.sort_by_key(|it| Reverse(it.ended));
        }
        Ok(all.into_iter().skip(skip).take(most).collect())
    }
    fn unread(&self, filter: &Filter, most: usize) -> Result<Vec<Listing>, Error> {
        // (two files can have one chat, and one of them can be read)
        let sql = "SELECT harness, account, conversation, max(modified) / 1000000000 AS ended FROM unread JOIN root ON root.id = unread.root
             WHERE (?1 IS NULL OR harness = ?1) AND NOT EXISTS (SELECT 1 FROM chat WHERE chat.harness = root.harness AND chat.account = root.account AND chat.conversation = unread.conversation)
             GROUP BY harness, account, conversation HAVING ended >= ?2 ORDER BY ended DESC, conversation LIMIT ?3";
        let its = params![filter.harness.map(Harness::name), filter.since.unwrap_or(i64::MIN), i64::try_from(most).unwrap_or(i64::MAX)];
        let listing = |row: &Row<'_>| Ok(unread(sign_in(row, 0)?, row.get(2)?, row.get(3)?));
        Ok(self.index.prepare_cached(sql)?.query_map(its, listing)?.collect::<Result<_, _>>()?)
    }
    /// What is typed into the search of old chats: those begun in this very folder in which **all** of these words were said together, the
    /// newest first. Not of a helper, and never what a tool was given or answered.
    pub fn typed(&self, sees: &Sees, folder: &str, words: &[&str], most: usize) -> Result<Vec<Listing>, Error> {
        let words = every(words);
        if words.is_empty() {
            return Ok(vec![]);
        }
        let theirs = self.theirs(sees)?;
        let mut which = theirs.speech.has("tag");
        which.and(Where::new(format!("folder = ? AND {HAS_TEXT}"), [folder.to_owned().into(), sees.since.into()]));
        let said = format!("id IN (SELECT rowid {} FROM words WHERE words MATCH ? AND rowid {} = {})", Number::READING, Number::WHAT, What::Speech as i64);
        which.and(Where::new(said, [words.into()]));
        // One conversation may be in several accounts. Select its newest matching copy before limiting the list.
        which.sql += " GROUP BY conversation ORDER BY max(ended) DESC, conversation LIMIT ?";
        which.values.push(i64::try_from(most).unwrap_or(i64::MAX).into());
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
            "SELECT tag, id, harness, account, conversation, title, model, role, ended, turns, {}, started,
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
                parent: row.get(12)?,
                ended: row.get(8)?,
                turns: row.get(9)?,
                started: row.get(11)?,
                work: row.get::<_, bool>(10)?.then(|| work(row, 13)).transpose()?,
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
    /// text isn't kept, and for who sees everything of one that nobody has read yet.
    pub fn files_of(&self, sees: &Sees, conversation: &str) -> Result<Vec<File>, Error> {
        let mut which = self.theirs(sees)?.speech.has("lead.tag");
        which.and(Where::new("lead.conversation = ?", [conversation.to_owned().into()]));
        let sql = format!(
            "SELECT {FILE} FROM chat AS lead JOIN reading ON reading.tag = lead.tag JOIN root ON root.id = reading.root
             WHERE {} ORDER BY lead.ended DESC, lead.tag, reading.id <> lead.id, reading.path",
            which.sql
        );
        let mut files: Vec<File> = self.index.prepare(&sql)?.query_map(params_from_iter(which.values), file)?.collect::<Result<_, _>>()?;
        if files.is_empty() && self.theirs(sees)?.speech.0.is_none() {
            let sql = "SELECT harness, account, real, path, disk, file, size, modified, conversation, NULL FROM unread JOIN root ON root.id = unread.root
                 WHERE conversation = ?1 ORDER BY modified DESC, path";
            files = self.index.prepare(sql)?.query_map([conversation], file)?.collect::<Result<_, _>>()?;
        }
        Ok(files)
    }

    /// The newest chat of this name that they may see, and its file. Whether they see its calls, its work says.
    pub fn chat(&self, sees: &Sees, conversation: &str) -> Result<Option<(Listing, File)>, Error> {
        let Some(file) = self.files_of(sees, conversation)?.into_iter().next() else { return Ok(None) };
        let theirs = self.theirs(sees)?;
        let mut which = theirs.speech.has("tag");
        let SignIn { harness, .. } = file.sign_in;
        let its = [harness.name().to_owned(), file.sign_in.account().to_owned(), conversation.to_owned()].map(Value::from);
        which.and(Where::new("harness = ? AND account = ? AND conversation = ?", its));
        let known = self.listings(which, &theirs)?.pop().map(|it| it.is);
        // (nobody has read it yet, and whoever hears of it sees everything)
        let listing = known.unwrap_or_else(|| Listing { work: Some(Work::default()), ..unread(file.sign_in.clone(), conversation.into(), file.is.stamp.written / 1_000_000_000) });
        Ok(Some((listing, file)))
    }
    /// All of a skill, if they may see it: its name, its text and since when it is so.
    pub fn skill(&self, sees: &Sees, id: &str) -> Result<Option<(String, String, i64)>, Error> {
        let mut which = self.notes_of(&sees.skills)?;
        if !sees.nobodys {
            which.and(Where::new(self.known("owner")?, []));
        }
        let sql = format!(
            "SELECT max(piece.title), group_concat(body, '' ORDER BY piece.id), max(piece.at) FROM (SELECT * FROM {}) AS reading
             JOIN piece ON piece.id BETWEEN reading.id {begins} AND (reading.id {begins}) + ? WHERE path = ? AND piece.id {} = {} GROUP BY reading.id",
            which.sql,
            Number::WHAT,
            What::Skill as i64,
            begins = Number::BEGINS
        );
        which.values.extend([Number::all_of(0)[1].into(), id.to_owned().into()]);
        Ok(self.index.prepare(&sql)?.query_row(params_from_iter(which.values), |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?))).optional()?)
    }
    /// All entries that they may see, the newest first: whose, with their numbers, times and texts.
    pub fn entries(&self, sees: &Sees) -> Result<Vec<(String, u32, i64, String)>, Error> {
        Ok(self.own_texts(sees, What::Entry, usize::MAX)?.into_iter().map(|it| (it.id, it.number, it.at, it.text)).collect())
    }

    /// The tables that a query can ask, with their columns.
    pub fn tables(&self) -> Result<BTreeMap<String, Vec<String>>, Error> {
        let empty = Connection::open_in_memory()?;
        empty.execute_batch(TABLES)?;
        let mut all =
            empty.prepare("SELECT its.name, json_group_array(col.name ORDER BY col.cid) FROM sqlite_schema AS its, pragma_table_xinfo(its.name) AS col WHERE its.type = 'table' GROUP BY its.name")?;
        let all = all.query_map([], |row| Ok((row.get(0)?, serde_json::from_str(&row.get::<_, String>(1)?).expect("a list of names"))))?;
        Ok(all.collect::<Result<_, _>>()?)
    }

    /// A copy of what they may see, for SQL that somebody wrote: the newest chats, notes and entries, and whether there are more chats or
    /// entries. `only`: that chat alone, with the helpers that it started. Else no helper is in it. `blocks`: what the core says of those.
    pub fn snapshot(&self, sees: &Sees, only: Option<&str>, most: Most, blocks: &[Block], limits: QueryLimits) -> Result<(Snapshot, bool), Error> {
        let theirs = self.theirs(sees)?;
        let mut which = theirs.speech.has("tag");
        which.and(match only {
            Some(conversation) => {
                let its = theirs.speech.has("its.tag");
                let started = format!("EXISTS (SELECT 1 FROM reading AS its WHERE its.path = chat.parent AND its.root = chat.root AND its.conversation = ? AND {})", its.sql);
                Where::new(format!("conversation = ? OR {started}"), [conversation; 2].map(|it| Value::from(it.to_owned())).into_iter().chain(its.values))
            }
            None => Where::new("parent IS NULL", []),
        });
        which.sql += &format!(" ORDER BY ended DESC, tag LIMIT {}", most.chats.saturating_add(1));
        let mut chats = self.listings(which, &theirs)?;
        let mut is_cut = chats.len() > most.chats;
        chats.truncate(most.chats);
        let (notes, entries) = (self.own_texts(sees, What::Note, usize::MAX)?, self.own_texts(sees, What::Entry, most.entries.saturating_add(1))?);
        is_cut |= entries.len() > most.entries;
        // (whoever sees a chat sees what was said in it, and its calls if they see facts about these)
        let (what, call) = (format!("id {}", Number::WHAT), What::Call as i64);
        let mut pieces_of = self.index.prepare(&format!(
            "SELECT turn, iif({what} = {call}, 'tool', author), at, body FROM piece
             WHERE id BETWEEN ?1 AND ?2 AND iif({what} = {call}, ?3, turn > 0) AND EXISTS (SELECT 1 FROM reading WHERE id = ?4 AND {HAS_TEXT}) ORDER BY id"
        ))?;
        let snapshot = Snapshot::new(TABLES, &["sessions", "events", "notes", "timeline_entries", "timeline_blocks"], limits, |copy| {
            let mut session = copy.prepare(
                "INSERT INTO sessions (session_id, harness, project, account, model, title, agent_role, parent_session_id, date, duration_ms, turn_count, tool_calls, failed_calls, max_err_streak, interrupts,
                   input_tokens, output_tokens, cache_read_tokens, cost_usd, max_identical_call_streak, failed_then_succeeded, repeated_prompts, compaction_count, user_wait_gaps, user_wait_ms, outcome, end_error, end_error_sig)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, datetime(?9, 'unixepoch'), ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19 / 1e6, ?20, ?21, ?22, ?23, ?24, ?25 * 1000, ?26, ?27, ?28)",
            )?;
            let mut event = copy.prepare("INSERT INTO events VALUES (?1, ?2, ?3, ?4, datetime(?5, 'unixepoch'), ?6)")?;
            // SQL can inspect every byte inserted. Never fall back to the path if a remote label is missing.
            let folder = |path: &str| {
                let label = match &sees.labels {
                    Some(labels) => labels.get(path)?,
                    None => path,
                };
                Some(hidden_with_addresses(label).into_owned())
            };
            let mut names = BTreeSet::new();
            for Known { tag, reading, is: chat } in &chats {
                // (the newest of a name has it, and another one with its tag)
                // (as `memory.open` takes it)
                let mut name = hidden_with_addresses(&format!("conv_{}", chat.conversation)).into_owned();
                if !names.insert(&chat.conversation) {
                    name += &format!("~{:016x}", u64::from_be_bytes(*tag));
                }
                let harness = chat.sign_in.harness.name();
                let project = chat.owner.as_ref().and_then(|owner| owner.parts().1);
                let text = |text: &str| Value::from(hidden_with_addresses(text).into_owned());
                let account = sees.labels.is_none().then(|| text(chat.sign_in.account()));
                let mut its = vec![text(&name), text(harness), project.and_then(folder).into(), account.into(), text(&bare_model(&chat.model)), chat.title.as_deref().map(text).into()];
                its.extend([text(&chat.role), chat.parent.as_ref().map(|it| text(&format!("conv_{it}"))).into(), chat.ended.into(), ((chat.ended - chat.started) * 1000).into(), chat.turns.into()]);
                its.extend(values(chat.work.as_ref().unwrap_or(&Work::default())));
                its.push(chat.work.as_ref().and_then(Work::end_error_sig).into());
                session.execute(params_from_iter(its))?;
                let [first, last] = Number::all_of(*reading);
                let mut rows = pieces_of.query(params![first, last, chat.work.is_some(), reading, sees.since])?;
                while let Some(row) = rows.next()? {
                    event.execute(params![name, harness, row.get::<_, i64>(0)?, row.get::<_, String>(1)?, row.get::<_, i64>(2)?, row.get::<_, String>(3)?])?;
                }
            }
            let mut note = copy.prepare("INSERT INTO notes VALUES (?1, ?2, ?3, datetime(?4, 'unixepoch'), ?5, ?6, ?7, ?8)")?;
            for it in &notes {
                let (kind, path) = it.owner.as_ref().unwrap_or(&Owner::Unknown).parts();
                note.execute(params![it.id, kind, path.and_then(folder), it.at, it.text, it.error, it.is_pinned, it.is_locked])?;
            }
            let mut entry = copy.prepare("INSERT INTO timeline_entries VALUES (?1, ?2, datetime(?3, 'unixepoch'), ?4)")?;
            for it in entries.iter().take(most.entries) {
                entry.execute(params![it.id, it.number, it.at, it.text])?;
            }
            let mut block = copy.prepare("INSERT INTO timeline_blocks VALUES (?1, ?2, ?3, ?4)")?;
            for Block { timeline, first, last, summary } in blocks {
                block.execute(params![timeline, first, last, summary])?;
            }
            Ok(())
        })?;
        Ok((snapshot, is_cut))
    }
    /// The newest notes or entries that they may see, without keys and addresses: a query can take a text apart, and then nobody finds them.
    fn own_texts(&self, sees: &Sees, what: What, most: usize) -> Result<Vec<OwnText>, Error> {
        let mut which = if what == What::Note { self.notes_of(&sees.notes)? } else { entries_of(&sees.timelines) };
        if what == What::Note && !sees.nobodys {
            which.and(Where::new(self.known("owner")?, []));
        }
        let sql = format!(
            "SELECT path, timeline, owner, piece.id, piece.at, body, error, is_pinned, is_locked FROM (SELECT * FROM {}) AS reading
             JOIN piece ON piece.id BETWEEN reading.id {begins} AND (reading.id {begins}) + ? LEFT JOIN note ON note.piece = piece.id
             WHERE piece.id {} = {} ORDER BY piece.at DESC, piece.id DESC LIMIT ?",
            which.sql,
            Number::WHAT,
            what as i64,
            begins = Number::BEGINS
        );
        which.values.extend([Number::all_of(0)[1].into(), i64::try_from(most).unwrap_or(i64::MAX).into()]);
        let mut all = self.index.prepare(&sql)?;
        let mut all = all.query(params_from_iter(which.values))?;
        let mut texts = vec![];
        while let Some(row) = all.next()? {
            let (path, timeline): (String, Option<String>) = (row.get(0)?, row.get(1)?);
            let number = timeline.as_ref().map_or(Ok::<_, Error>(0), |id| Ok(Number::of(row.get(3)?).entry(own::part(id, &path))))?;
            let owner = row.get::<_, Option<Tag>>(2)?.map(|owner| self.owner_of(owner)).transpose()?.flatten();
            let is = |at| row.get::<_, Option<bool>>(at).map(Option::unwrap_or_default);
            let text = |at| Ok::<_, Error>(row.get::<_, Option<String>>(at)?.map(|text| hidden_with_addresses(&text).into_owned()));
            texts.push(OwnText { id: timeline.unwrap_or(path), number, owner, at: row.get(4)?, text: text(5)?.unwrap_or_default(), error: text(6)?, is_pinned: is(7)?, is_locked: is(8)? });
        }
        Ok(texts)
    }
}
struct OwnText {
    id: String,
    number: u32,
    owner: Option<Owner>,
    at: i64,
    text: String,
    error: Option<String>,
    is_pinned: bool,
    is_locked: bool,
}
/// So many chats and entries are copied for one query. (There are at most some thousand notes.)
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Most {
    pub chats: usize,
    pub entries: usize,
}
/// Of a timeline, some entries that are summed up in one line. `None`: nobody has yet.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Block {
    pub timeline: String,
    pub first: u32,
    pub last: u32,
    pub summary: Option<String>,
}

/// A model without what stands around its name: who offers it, where, and how long it thinks. So one that is reached in two ways is one.
fn bare_model(model: &str) -> String {
    let model = model.trim().to_lowercase();
    let mut bare = model.rsplit('/').next().unwrap_or_default();
    let is_a_place = |it: &str| !it.is_empty() && it.bytes().all(|b| b.is_ascii_lowercase() || b == b'-' || b == b'_');
    while let Some((_, rest)) = bare.split_once('.').filter(|(before, rest)| is_a_place(before) && !rest.is_empty()) {
        bare = rest;
    }
    let thinks = ["off", "none", "minimal", "low", "medium", "high", "xhigh", "max", "0"];
    bare.rsplit_once(':').filter(|(name, how)| !name.is_empty() && thinks.contains(how)).map_or(bare, |(name, _)| name).trim().into()
}

/// What a query can ask. The names of the first two are v1's, as far as there is the same. (NULL: the harness doesn't write that down, or
/// whoever asks doesn't see the calls of that chat.)
const TABLES: &str = "
CREATE TABLE sessions (
  session_id TEXT, harness TEXT, project TEXT, account TEXT, model TEXT, title TEXT, agent_role TEXT, parent_session_id TEXT,
  is_subagent INTEGER AS (parent_session_id IS NOT NULL) STORED, date TEXT, duration_ms INTEGER, turn_count INTEGER,
  tool_calls INTEGER, failed_calls INTEGER, max_err_streak INTEGER, max_identical_call_streak INTEGER, failed_then_succeeded INTEGER,
  interrupts INTEGER, repeated_prompts INTEGER, compaction_count INTEGER, user_wait_gaps INTEGER, user_wait_ms INTEGER,
  outcome TEXT, ended_in_error INTEGER AS (CASE WHEN tool_calls IS NULL THEN NULL ELSE outcome IS 'error' END) STORED, end_error TEXT, end_error_sig TEXT,
  input_tokens INTEGER, output_tokens INTEGER, cache_read_tokens INTEGER, cost_usd REAL
);
CREATE TABLE events (session_id TEXT, harness TEXT, seq INTEGER, role TEXT, date TEXT, body TEXT);
CREATE TABLE notes (note_id TEXT, owner TEXT, folder TEXT, date TEXT, text TEXT, error TEXT, pinned INTEGER, locked INTEGER);
CREATE TABLE timeline_entries (timeline_id TEXT, number INTEGER, date TEXT, text TEXT);
CREATE TABLE timeline_blocks (timeline_id TEXT, first INTEGER, last INTEGER, summary TEXT);
CREATE INDEX sessions_id ON sessions (session_id);
CREATE INDEX events_session ON events (session_id, seq);
CREATE INDEX timeline_entries_number ON timeline_entries (timeline_id, number);
";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_model_is_one_however_it_is_reached() {
        for (model, bare) in [
            ("anthropic/Claude-Opus-5", "claude-opus-5"),
            ("us.anthropic.claude-opus-5:high", "claude-opus-5"),
            ("openrouter/qwen/qwen3.5-35b-a3b", "qwen3.5-35b-a3b"),
            ("gpt-5.4", "gpt-5.4"),
            ("llama:70b", "llama:70b"),
            (" x:0 ", "x"),
            ("", ""),
        ] {
            assert_eq!(bare_model(model), bare);
        }
    }
}
