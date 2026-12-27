//! The core's own rows in the index: its notes, and the entries of its timelines. **The store of the core is all the truth there is,** and
//! this only follows it: whoever asks says first what there is now ([`Index::follows`]), by the change that made each note what it is and
//! by what was forgotten in each timeline, and hears what the index lacks of that. So nothing has to be told to it as it happens, and one
//! that is built anew, or of an older copy of the store, comes to the same.

use super::{Error, Index, Owner, What, chats::owner_in, number::Number};
use crate::{secrets::hidden_with_addresses, transcript::PIECE};
use rusqlite::{Connection, OptionalExtension, params};
use std::collections::{BTreeMap, BTreeSet};

/// A note, or a skill.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Own {
    pub id: String,
    /// Which state of it this is: another one has another.
    pub version: String,
    pub owner: Owner,
    /// Found by its words like the text, and more so: a skill's name, or the error that a note answers.
    pub title: String,
    pub text: String,
    /// In seconds since 1970.
    pub at: i64,
    /// `None`: it is a skill.
    pub note: Option<NoteFacts>,
}
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct NoteFacts {
    pub revision: [u8; 4],
    pub is_pinned: bool,
    pub is_locked: bool,
}
/// What there is of a timeline. An entry never changes, so there is no more to know than how many there are, and which are gone.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Timeline {
    pub length: u32,
    /// By which changes something was forgotten in it. If one of these goes, entries came back.
    pub gone_by: BTreeSet<String>,
}
/// What the index doesn't have of what there is.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Lacks {
    pub notes: Vec<String>,
    /// Of these timelines, from this entry on.
    pub entries: Vec<(String, u32)>,
    /// These changes have forgotten something since: what says it is to go ([`Index::entries_go`]), and until then nothing may be asked.
    pub gone_by: Vec<(String, BTreeSet<String>)>,
}

/// In which part of its timeline an entry is that has this path.
pub(super) fn part(timeline: &str, path: &str) -> u32 {
    path.strip_prefix(timeline).and_then(|rest| rest.strip_prefix('/')?.parse().ok()).expect("a path of ours")
}

impl Index {
    /// All notes that there are, each with its version, and all timelines. What the index has of others goes. `of`: which store that is, and
    /// another one's numbers mean something else.
    pub fn follows(&mut self, of: &str, notes: &BTreeMap<String, String>, timelines: &BTreeMap<String, Timeline>) -> Result<Lacks, Error> {
        let change = self.index.transaction()?;
        let mut lacks = Lacks::default();
        let mut had = BTreeSet::new();
        {
            // (a skill has no such row)
            let its = Number { reading: 0, place: 1, what: What::Note }.id();
            let sql = format!("SELECT id, path, reader FROM reading WHERE owner IS NOT NULL AND EXISTS (SELECT 1 FROM note WHERE piece = (reading.id {}) + {its})", Number::BEGINS);
            let mut own = change.prepare_cached(&sql)?;
            let own = own.query_map([], |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?, row.get::<_, String>(2)?)))?.collect::<Result<Vec<_>, _>>()?;
            for (reading, id, version) in own {
                if notes.get(&id).is_some_and(|now| version == format!("{of} {now}")) { _ = had.insert(id) } else { goes(&change, reading)? }
            }
        }
        lacks.notes = notes.keys().filter(|id| !had.contains(*id)).cloned().collect();

        let known = {
            let mut own =
                change.prepare_cached("SELECT timeline, max(at), iif(min(at) = max(at) AND min(reader) = max(reader), min(reader), '') FROM reading WHERE timeline IS NOT NULL GROUP BY timeline")?;
            own.query_map([], |row| Ok((row.get::<_, String>(0)?, (row.get::<_, u32>(1)?, row.get::<_, String>(2)?))))?.collect::<Result<BTreeMap<_, _>, _>>()?
        };
        for (id, (at, reader)) in &known {
            let before = gone_by(of, reader);
            let is_so = timelines.get(id).zip(before.as_ref()).is_some_and(|(now, before)| *at <= now.length && before.is_subset(&now.gone_by));
            if !is_so {
                // (some of these can be large: they are found by nobody from now on, and a round makes the room)
                change.prepare_cached("DELETE FROM reading WHERE timeline = ?1")?.execute([id])?;
            }
            let from = if is_so { *at } else { 0 };
            if let Some(now) = timelines.get(id) {
                lacks.entries.extend((from < now.length).then(|| (id.clone(), from)));
                let since: BTreeSet<_> = now.gone_by.difference(&before.unwrap_or_default()).cloned().collect();
                lacks.gone_by.extend((is_so && !since.is_empty()).then(|| (id.clone(), since)));
            }
        }
        lacks.entries.extend(timelines.iter().filter(|(id, now)| !known.contains_key(*id) && now.length > 0).map(|(id, _)| (id.clone(), 0)));
        change.commit()?;
        Ok(lacks)
    }

    /// These are so now, each in place of what there was of it.
    pub fn takes_own(&mut self, of: &str, all: &[Own]) -> Result<(), Error> {
        let Self { store, index, .. } = self;
        let change = index.transaction()?;
        for it in all {
            let before = change.prepare_cached("SELECT id FROM reading WHERE path = ?1 AND root IS NULL")?.query_row([&it.id], |row| row.get(0)).optional()?;
            before.map_or(Ok(()), |reading| goes(&change, reading))?;
            let owner = owner_in(store, &it.owner)?;
            let owner: [u8; 8] = store.prepare_cached("SELECT tag FROM owner WHERE id = ?1")?.query_row([owner], |row| row.get(0))?;
            let what = if it.note.is_some() { What::Note } else { What::Skill };
            let text = hidden_with_addresses(&it.text);
            let title = hidden_with_addresses(&it.title);
            // (a note is one piece, however long it is)
            let parts: Vec<_> = if it.note.is_some() { vec![text.into_owned()] } else { crate::transcript::Clean::of(&text).in_parts(PIECE).map(|part| part.to_string()).collect() };
            let sql = "INSERT INTO reading (owner, path, disk, file, size, modified, at, ends, is_end, has_text, pieces, reader) VALUES (?1, ?2, 0, 0, 0, 0, 0, x'', 1, 1, ?3, ?4) RETURNING id";
            let reading = change.prepare_cached(sql)?.query_row(params![owner, it.id, parts.len() as i64 + 1, format!("{of} {}", it.version)], |row| row.get(0))?;
            for (part, place) in parts.iter().zip(1..Number::PLACES) {
                let piece = Number { reading, place, what }.id();
                let sql = "INSERT INTO piece (id, at, title, body) VALUES (?1, ?2, ?3, ?4)";
                change.prepare_cached(sql)?.execute(params![piece, it.at, title, part])?;
                if let Some(NoteFacts { revision, is_pinned, is_locked }) = &it.note {
                    let sql = "INSERT INTO note (piece, id, revision, is_pinned, is_locked, error) VALUES (?1, ?2, ?3, ?4, ?5, nullif(?6, ''))";
                    change.prepare_cached(sql)?.execute(params![piece, it.id, revision, is_pinned, is_locked, title])?;
                }
            }
        }
        Ok(change.commit()?)
    }

    /// The entries of a timeline that the index lacks, `from` one up to another, without those that were forgotten: each with its number, its
    /// time and its text. `now`: as [`Index::follows`] was told. If the index is another one by now, nothing goes in.
    pub fn takes_entries(&mut self, of: &str, timeline: &str, now: &Timeline, all: &[(u32, i64, String)], (from, upto): (u32, u32)) -> Result<(), Error> {
        let change = self.index.transaction()?;
        let reader = serde_json::Value::from_iter([of].into_iter().chain(now.gone_by.iter().map(String::as_str))).to_string();
        // All parts must have reached exactly this point in this store, including any forgets applied since the request.
        let sql = "SELECT coalesce(min(at = ?2 AND reader = ?3), ?2 = 0) FROM reading WHERE timeline = ?1";
        if !change.prepare_cached(sql)?.query_row(params![timeline, from, reader], |row| row.get::<_, bool>(0))? {
            return Ok(());
        }
        let mut readings = BTreeMap::new();
        // (also if there is none left in it: then it is known up to there)
        for part in all.iter().map(|it| it.0).chain(upto.checked_sub(1)).map(|number| Number::of_entry(number).0) {
            if readings.contains_key(&part) {
                continue;
            }
            let sql = "INSERT INTO reading (timeline, path, disk, file, size, modified, at, ends, is_end, has_text, pieces, reader) VALUES (?1, ?2, 0, 0, 0, 0, 0, x'', 1, 1, 1, ?3)
                 ON CONFLICT DO UPDATE SET reader = reader RETURNING id";
            let reading: i64 = change.prepare_cached(sql)?.query_row(params![timeline, format!("{timeline}/{part}"), reader], |row| row.get(0))?;
            readings.insert(part, reading);
        }
        for (number, at, text) in all {
            let (part, place) = Number::of_entry(*number);
            let reading = readings[&part];
            change.prepare_cached("INSERT INTO piece (id, at, body) VALUES (?1, ?2, ?3)")?.execute(params![Number { reading, place, what: What::Entry }.id(), at, hidden_with_addresses(text)])?;
            change.prepare_cached("UPDATE reading SET pieces = pieces + 1 WHERE id = ?1")?.execute([reading])?;
        }
        change.prepare_cached("UPDATE reading SET at = ?2 WHERE timeline = ?1")?.execute(params![timeline, upto])?;
        Ok(change.commit()?)
    }
    /// The entries of a timeline that say something that was forgotten go. Only the changes actually compared are marked as applied.
    pub fn entries_go(&mut self, of: &str, timeline: &str, changes: &BTreeSet<String>, says: impl Fn(u32, &str) -> bool) -> Result<(), Error> {
        let change = self.index.transaction()?;
        let reader: Option<String> =
            change.prepare_cached("SELECT min(reader) FROM reading WHERE timeline = ?1 HAVING min(reader) = max(reader)")?.query_row([timeline], |row| row.get(0)).optional()?;
        let Some(mut applied) = reader.and_then(|reader| gone_by(of, &reader)) else { return Ok(()) };
        applied.extend(changes.iter().cloned());
        let sql = format!("SELECT piece.id, reading.path, body FROM reading JOIN piece ON piece.id BETWEEN reading.id {0} AND (reading.id {0}) + ?2 WHERE timeline = ?1", Number::BEGINS);
        let mut gone = vec![];
        let mut must_read = false;
        {
            let mut all = change.prepare_cached(&sql)?;
            let mut all = all.query(params![timeline, Number::all_of(0)[1]])?;
            while let Some(row) = all.next()? {
                let number = Number::of(row.get(0)?);
                let text = row.get_ref(2)?.as_str().map_err(rusqlite::Error::from)?;
                // A print is of the original text. If the index has only a redaction, read the timeline anew from the store.
                if text.contains("[REDACTED") {
                    must_read = true;
                    break;
                }
                if says(number.entry(part(timeline, row.get_ref(1)?.as_str().map_err(rusqlite::Error::from)?)), text) {
                    gone.push(number);
                }
            }
        }
        if must_read {
            change.prepare_cached("DELETE FROM reading WHERE timeline = ?1")?.execute([timeline])?;
            return Ok(change.commit()?);
        }
        for number in gone {
            change.prepare_cached("DELETE FROM piece WHERE id = ?1")?.execute([number.id()])?;
            change.prepare_cached("UPDATE reading SET pieces = pieces - 1 WHERE id = ?1")?.execute([number.reading])?;
        }
        let reader = serde_json::Value::from_iter([of].into_iter().chain(applied.iter().map(String::as_str))).to_string();
        change.prepare_cached("UPDATE reading SET reader = ?2 WHERE timeline = ?1")?.execute(params![timeline, reader])?;
        Ok(change.commit()?)
    }
}
/// What was forgotten by then, if it is of this store.
fn gone_by(of: &str, reader: &str) -> Option<BTreeSet<String>> {
    let all: Vec<String> = serde_json::from_str(reader).ok()?;
    let (first, rest) = all.split_first()?;
    (first == of).then(|| rest.iter().cloned().collect())
}
/// Takes a small one away with all its words, at once.
fn goes(change: &Connection, reading: i64) -> Result<(), Error> {
    let [first, last] = Number::all_of(reading);
    change.prepare_cached("DELETE FROM reading WHERE id = ?1")?.execute([reading])?;
    change.prepare_cached("DELETE FROM piece WHERE id BETWEEN ?1 AND ?2")?.execute([first, last])?;
    change.prepare_cached("DELETE FROM gone WHERE reading = ?1")?.execute([reading])?;
    Ok(())
}
