//! What is stored, and whether it may be. **Every commit is judged when it happens, whether it could be stored or not. After
//! that the made-up disk is believed:** what may be said of a request is one word, read from it.
//!
//! | In a commit | Right only if |
//! |---|---|
//! | 1. a record says that its request runs | it lives and is wanted, and something of it is in this commit, or acts next |
//! | 2. a record gets its end | it lives, and may end like that; or that is what was said, and only now can be stored; or a core before left it running, and nobody knows |
//! | 3. a record goes | its client has said that it has this end; or nobody has come for it for an hour; or as many as are kept could have come after it |
//! | 4. a client's mark moves | it is the highest of those that went. Without a record that goes: only after the hour. It goes itself only with a new epoch |
//! | 5. the epoch | is a new one if the store may lack something, and only then |
//! | 6. a row that a request writes | the same commit says what became of the request, or it is known to run |
//! | 7. after each one that is stored | whatever is said to run lives, and every end that was said while nothing could be stored is there |
//!
//! **A commit that failed** can have been undone, or this core still owes it. Nobody outside can tell which. But the next one has
//! all that is owed in it, so only the last one is kept (`tried`), until one is stored. The word with it or without it is right,
//! and so is that with what was owed before, if a request was to begin in it, or to be done. Only a new epoch is never undone: the core goes by it
//! from its start.

use std::collections::BTreeMap;

use deckhand_core::{limits::ANSWERS_KEPT_MAX, model::rows::Change};
use deckhand_protocol::{
    command::{
        CommandName, Replied,
        desk::{AnsweredRequest, RefusedRequest, RequestOutcomeReply},
    },
    error::ErrorCode,
    id::{RequestId, StoreEpoch},
    message::{Final, WithRefusal, WithReply},
    version::OrNew,
};
use serde::{Deserialize, de::DeserializeOwned};

use super::{Asked, Judge, breaks, code};
use crate::lane::What;

/// Rows by their table and their key, as they are in the store.
pub type Rows = BTreeMap<(String, String), String>;

#[derive(Debug, Clone, PartialEq, Deserialize)]
struct Record {
    command: CommandName,
    end: End,
}
#[derive(Debug, Clone, PartialEq, Deserialize)]
enum End {
    Running,
    Over(Final),
    Untold,
}
#[derive(Deserialize)]
struct LetGo {
    up_to: u64,
}
#[derive(Deserialize)]
struct Store {
    epoch: StoreEpoch,
}

/// The rows, and what three of the engine's tables say.
#[derive(Default)]
pub struct Stored {
    pub rows: Rows,
    records: BTreeMap<RequestId, Record>,
    /// Up to which of its requests a client's were let go.
    marks: BTreeMap<u64, u64>,
    epoch: Option<StoreEpoch>,
}
/// The same of one commit. `None`: it takes that away.
#[derive(Default)]
pub struct Commit {
    changes: BTreeMap<(String, String), Option<String>>,
    records: BTreeMap<RequestId, Option<Record>>,
    marks: BTreeMap<u64, Option<u64>>,
    epoch: Option<StoreEpoch>,
}

/// The rows as they are, or as they will be.
pub struct View<'a>(&'a Rows, Option<&'a Commit>);
impl<'a> View<'a> {
    pub fn of(stored: &'a Stored) -> Self {
        Self(&stored.rows, None)
    }
    pub fn row(&self, table: &str, key: &str) -> Option<&'a str> {
        let at = (table.to_string(), key.to_string());
        let changed = self.1.and_then(|commit| commit.changes.get(&at));
        changed.map_or_else(|| self.0.get(&at), |row| row.as_ref()).map(String::as_str)
    }
}

/// What may be said of a request.
#[derive(Debug, Clone, PartialEq)]
pub enum Word {
    Runs,
    Over(Final),
    /// It was done, and its answer isn't there.
    Untold,
    NobodyKnows,
    NeverRan,
}
impl Word {
    /// `is_whole`: they are told all. Else a refusal can lack the folders in it.
    pub fn is_answer(&self, said: &Final, is_whole: bool) -> bool {
        match self {
            Self::Over(end) => end == said || !is_whole && code(end).is_some() && code(end) == code(said),
            Self::Untold => code(said) == Some(ErrorCode::AlreadyDone),
            Self::NobodyKnows => code(said) == Some(ErrorCode::Interrupted),
            Self::Runs | Self::NeverRan => false,
        }
    }
    pub fn is_outcome(&self, command: CommandName, said: &RequestOutcomeReply, is_whole: bool) -> bool {
        use RequestOutcomeReply as R;
        match (self, said) {
            (Self::Over(end), R::Unknown(_)) => code(end) == Some(ErrorCode::Interrupted),
            (Self::Over(Final::Refused(WithRefusal { refusal })), R::Refused(RefusedRequest { command: its, refusal: said })) => {
                *its == OrNew::Known(command) && (refusal == said || !is_whole && refusal.code() == said.code())
            }
            (Self::Over(Final::Ok(WithReply { reply })), R::Done(AnsweredRequest { answer })) => Replied::new(command, reply).is_ok_and(|reply| reply == **answer),
            (Self::Untold, R::Done(AnsweredRequest { answer })) => **answer == Replied::Untold(command.as_str().into()),
            (Self::Runs, R::Running(_)) | (Self::NobodyKnows, R::Unknown(_)) | (Self::NeverRan, R::NotRun(_)) => true,
            _ => false,
        }
    }
}

fn read<T: DeserializeOwned>(text: &str) -> T {
    serde_json::from_str(text).unwrap_or_else(|why| panic!("{text} isn't what the store has there: {why}"))
}
impl Commit {
    /// (Of two changes of one row the later counts.)
    fn of(changes: BTreeMap<(String, String), Option<String>>) -> Self {
        let mut commit = Self::default();
        for ((table, key), row) in &changes {
            match table.as_str() {
                "requests" => _ = commit.records.insert(read(key), row.as_deref().map(read)),
                "let_go" => _ = commit.marks.insert(read(key), row.as_deref().map(|row| read::<LetGo>(row).up_to)),
                "store" => commit.epoch = row.as_deref().map(|row| read::<Store>(row).epoch),
                _ => {}
            }
        }
        Self { changes, ..commit }
    }
}
impl Stored {
    pub fn of(rows: Rows) -> Self {
        let mut stored = Self::default();
        stored.takes(Commit::of(rows.into_iter().map(|(at, row)| (at, Some(row))).collect()));
        stored
    }
    fn takes(&mut self, commit: Commit) {
        put(&mut self.rows, commit.changes);
        put(&mut self.records, commit.records);
        put(&mut self.marks, commit.marks);
        self.epoch = commit.epoch.or(self.epoch);
    }
    fn is_running(&self, id: RequestId) -> bool {
        self.records.get(&id).is_some_and(|record| record.end == End::Running)
    }
    /// It was to begin in this commit, or to be done. If that was undone, all that is owed is that its client has let go of a later one.
    fn is_behind_if_undone(&self, id: RequestId, tried: &Commit) -> bool {
        let is_new = matches!(tried.records.get(&id), Some(Some(_))) && !self.records.contains_key(&id);
        is_new && tried.marks.get(&id.client).is_some_and(|up_to| *up_to >= Some(id.seq.get()))
    }
    /// What this store says of a request that isn't over, or is. (Nobody has it running that doesn't live: rule 7.)
    fn word(&self, id: RequestId, epoch: Option<StoreEpoch>, with: Option<&Commit>, lives: bool) -> Word {
        let record = with.and_then(|commit| commit.records.get(&id)).map_or_else(|| self.records.get(&id), Option::as_ref);
        if let Some(record) = record {
            return match &record.end {
                End::Running if lives => Word::Runs,
                End::Running => Word::NobodyKnows,
                End::Over(end) => Word::Over(end.clone()),
                End::Untold => Word::Untold,
            };
        }
        let mark = with.and_then(|commit| commit.marks.get(&id.client)).map_or_else(|| self.marks.get(&id.client), Option::as_ref);
        if Some(id.epoch) == epoch && mark.is_none_or(|up_to| id.seq.get() > *up_to) { Word::NeverRan } else { Word::NobodyKnows }
    }
}
fn put<K: Ord, V>(all: &mut BTreeMap<K, V>, changes: BTreeMap<K, Option<V>>) {
    for (key, row) in changes {
        match row {
            Some(row) => drop(all.insert(key, row)),
            None => drop(all.remove(&key)),
        }
    }
}

impl Judge {
    /// What may be said of it now. More than one: if only the core can know which.
    pub fn words(&self, n: usize) -> Vec<Word> {
        let asked = &self.book[n];
        let mut words = vec![];
        if asked.lives() {
            words.push(Word::Runs);
        }
        // (while it has no link, it can have ended without a word)
        if !asked.surely_lives() {
            words.push(self.word(n, None, asked.lives()));
            words.extend(self.tried.as_ref().map(|tried| self.word(n, Some(tried), asked.lives())));
        }
        // (an end that was said and can't be stored yet is owed: whoever sends it again hears that, and it isn't done anew)
        let tried = self.tried.as_ref().and_then(|tried| tried.records.get(&asked.id)?.as_ref());
        let is_owed = tried.is_some_and(|record| self.is_what_was_said(n, &record.end));
        if !asked.surely_lives() && !is_owed && self.is_behind_if_undone(n) {
            words.push(Word::NobodyKnows);
        }
        words.retain(|word| *word != Word::NeverRan || !asked.has_left() && !is_owed);
        words
    }
    fn is_behind_if_undone(&self, n: usize) -> bool {
        self.tried.as_ref().is_some_and(|tried| self.stored.is_behind_if_undone(self.book[n].id, tried))
    }
    fn word(&self, n: usize, with: Option<&Commit>, lives: bool) -> Word {
        let epoch = self.tried.as_ref().and_then(|tried| tried.epoch).or(self.stored.epoch);
        self.stored.word(self.book[n].id, epoch, with, lives)
    }
    pub fn view(&self) -> View<'_> {
        View::of(&self.stored)
    }
    /// The end of this one is written down: in the store, or this core owes it. Or it owes the store that nobody can tell, and
    /// so it never began.
    pub fn has_stored(&self, n: usize, end: &Final) -> bool {
        let is_so = |with| match self.word(n, with, true) {
            Word::Runs | Word::NeverRan => false,
            Word::NobodyKnows if with.is_none() => false,
            word => word.is_answer(end, self.is_told_all(n)),
        };
        // (what was undone nobody can tell from what was let go of, once it is sent again)
        let is_behind = || self.book[n].times > 1 && self.is_behind_if_undone(n) && code(end) == Some(ErrorCode::Interrupted);
        is_so(None) || self.tried.as_ref().is_some_and(|tried| is_so(Some(tried))) || is_behind()
    }
    pub fn is_known_to_run(&self, n: usize) -> bool {
        self.stored.is_running(self.book[n].id)
    }

    /// The core has tried to store this.
    pub fn commits(&mut self, when: u64, changes: Vec<Change>, is_stored: bool) {
        self.passes(when);
        let commit = Commit::of(changes.into_iter().map(|it| ((it.table.into(), it.key), it.row)).collect());
        let records: Vec<_> = commit.records.iter().map(|(id, record)| (self.of(*id, "record"), record.clone())).collect();
        for (n, record) in &records {
            if let Some(Record { end: End::Over(end), .. }) = record {
                self.may_be_too_many(*n, code(end));
            }
        }
        self.judges_epoch(&commit);
        let written = self.judges_rows(&commit);
        for (n, record) in &records {
            self.judges_record(*n, record.as_ref(), &commit, &written, when);
        }
        self.judges_marks(&commit, when);
        if !is_stored {
            return self.tried = Some(commit);
        }
        let tried = self.tried.take();
        self.may_lack = false;
        self.stored.takes(commit);
        for (n, nth) in written {
            let since = self.moves(when);
            self.book[n].came(nth, true, since);
        }
        for (n, record) in records {
            match record.map(|record| record.end) {
                Some(End::Running) => self.book[n].goes_on(),
                Some(End::Over(end)) if self.book[n].lives() => self.ends(n, end),
                _ => {}
            }
        }
        // 7.
        let mut running = self.stored.records.iter().filter(|(_, record)| record.end == End::Running);
        if let Some((id, _)) = running.find(|(id, _)| !self.book[self.ids[*id]].lives()) {
            breaks("whatever is said to run lives", "record", format!("{id} is stored as running, and it is over"));
        }
        for (id, record) in tried.into_iter().flat_map(|tried| tried.records) {
            let n = self.ids[&id];
            let was_said = record.is_some_and(|record| self.is_what_was_said(n, &record.end));
            if was_said && self.word(n, None, false) == Word::NeverRan {
                self.book[n].breaks("an end that was said while nothing could be stored is stored after that", "record");
            }
        }
    }

    // 5.
    fn judges_epoch(&self, commit: &Commit) {
        let is_new = commit.epoch.is_some_and(|epoch| Some(epoch) != self.stored.epoch);
        if is_new != self.may_lack {
            let why = if is_new { "the store lacks nothing, and begins a new epoch" } else { "the store may lack something, and goes on with its epoch" };
            breaks("the epoch is new if the store may lack something, and only then", "epoch", why);
        }
    }
    /// 6. Which requests' rows are in it, and as the how manieth thing that each does.
    fn judges_rows(&self, commit: &Commit) -> Vec<(usize, usize)> {
        let is_said = |n: usize| commit.records.get(&self.book[n].id).is_some_and(Option::is_some);
        let before = self.view();
        let mut written = vec![];
        for (at, row) in &commit.changes {
            let Some(row) = row else { continue };
            // (if others change it too, it is of one that this commit speaks of. Not of one that had been refused before: that is only said now, for
            // the disk was full then)
            let is_its = |n: usize| is_said(n) && self.book[n].refused().is_none();
            let whose = self.rows.get(at).into_iter().flatten().filter(|(n, nth)| self.book[*n].does[*nth].fits(row) && (is_its(*n) || !self.book[*n].does[*nth].is_shared()));
            let Some((n, nth)) = whose.min_by_key(|(n, _)| (!is_said(*n), !self.book[*n].lives())).copied() else { continue };
            let asked = &self.book[n];
            if asked.has_made(nth) {
                continue;
            }
            asked.begins(nth, &before).unwrap_or_else(|breach| std::panic::panic_any(breach));
            if !is_said(n) && !self.stored.is_running(asked.id) {
                asked.breaks("a row is stored with what became of its request", "row");
            }
            written.push((n, nth));
        }
        written
    }
    /// 1 to 3.
    fn judges_record(&mut self, n: usize, record: Option<&Record>, commit: &Commit, written: &[(usize, usize)], when: u64) {
        let asked = &self.book[n];
        let Some(record @ Record { command, end }) = record else {
            let why = self.may_go(n, when).unwrap_or_else(|| asked.breaks("a record stays until its client has the end, or an hour is over, or it is one of too many", "record goes"));
            return why.into_iter().for_each(|why| self.reached(why));
        };
        if *command != asked.command.name() {
            asked.breaks("a record is of what was asked", "record");
        }
        match end {
            End::Running => {
                let is_in = written.iter().any(|(of, _)| *of == n);
                if !asked.lives() || asked.unwanted() || !is_in && !asked.acts_next(&self.view()) {
                    asked.breaks("what is stored as running lives, is wanted, and does something", "record runs");
                }
            }
            End::Over(end) => {
                let is_from_before = || self.stored.is_running(asked.id) && code(end) == Some(ErrorCode::Interrupted);
                if asked.lives() {
                    asked.may_end(end, &View(&self.stored.rows, Some(commit))).unwrap_or_else(|rule| asked.breaks(rule, if code(end).is_some() { "refused" } else { "done" }));
                } else if !self.is_what_was_said(n, &record.end) && !is_from_before() {
                    asked.breaks("a record gets one end, and that is what is said", "record ends");
                }
            }
            End::Untold => asked.breaks("its answer is kept with it", "record ends"),
        }
    }
    /// This core has said that it ended like that.
    fn is_what_was_said(&self, n: usize, end: &End) -> bool {
        let said = self.book[n].end.as_ref().filter(|_| self.book[n].has_ended());
        said.is_some_and(|said| matches!(end, End::Over(end) if Word::Over(end.clone()).is_answer(said, self.is_told_all(n))))
    }
    /// Which rule lets it go. `Some(None)`: this core did that before, and only now can store it.
    fn may_go(&self, n: usize, when: u64) -> Option<Option<&'static str>> {
        let asked = &self.book[n];
        let (run, client) = (asked.id.client, self.clients.get(&asked.id.client)?);
        match () {
            // (the last commit that failed has it, or only its mark: it was written down and let go of at once)
            () if self.tried.as_ref().is_some_and(|tried| self.word(n, Some(tried), true) == Word::NobodyKnows) => Some(None),
            () if asked.serial.is_some_and(|serial| serial <= client.received) => Some(Some(super::LET_GO[0])),
            () if client.is_away_too_long(when) => Some(Some(super::LET_GO[1])),
            () if self.kept_at_most(run) > ANSWERS_KEPT_MAX => Some(Some(super::LET_GO[2])),
            () => None,
        }
    }
    /// How many answers of a client's the core can have, itself and from the core before. What came while it had no link, nobody
    /// saw.
    fn kept_at_most(&self, run: u64) -> usize {
        let theirs = self.book.iter().filter(|asked| asked.id.client == run);
        let unseen = |asked: &Asked| usize::from(asked.awaits.0) + usize::from(asked.awaits.1);
        let is_from_before = |asked: &Asked| asked.serial.is_none() && !asked.lives() && self.stored.records.contains_key(&asked.id);
        self.clients.get(&run).map_or(0, |client| client.said.len()) + theirs.map(|asked| unseen(asked) + usize::from(is_from_before(asked))).sum::<usize>()
    }
    /// 4.
    fn judges_marks(&self, commit: &Commit, when: u64) {
        let is_new_epoch = commit.epoch.is_some_and(|epoch| Some(epoch) != self.stored.epoch);
        let went = |run: u64| commit.records.iter().filter(move |(id, record)| id.client == run && record.is_none()).map(|(id, _)| id.seq.get()).max();
        let no = |run: u64, why: String| breaks("a mark is the highest of those that went", "mark", format!("of client {run}: {why}"));
        for (run, mark) in &commit.marks {
            let before = [self.stored.marks.get(run).copied(), self.tried.as_ref().and_then(|tried| tried.marks.get(run).copied().flatten())];
            let Some(mark) = mark else {
                if !is_new_epoch {
                    no(*run, "it goes, and the epoch stays".into());
                }
                continue;
            };
            let is_highest = before.iter().any(|before| (*before).max(went(*run)) == Some(*mark));
            // (what is written down and let go of at once leaves only this)
            let is_of_one = || self.book.iter().any(|asked| asked.id.client == *run && asked.id.seq.get() == *mark && asked.lives());
            let is_late = || self.clients.get(run).is_some_and(|client| client.is_away_too_long(when)) && is_of_one() && went(*run) <= Some(*mark);
            if !is_highest && !is_late() {
                no(*run, format!("it is {mark} now, was {before:?}, and the highest that goes is {:?}", went(*run)));
            }
        }
        for id in commit.records.iter().filter(|(_, record)| record.is_none()).map(|(id, _)| id) {
            let mark = commit.marks.get(&id.client).copied().unwrap_or_else(|| self.stored.marks.get(&id.client).copied());
            if !is_new_epoch && mark < Some(id.seq.get()) {
                no(id.client, format!("{id} goes, and it is {mark:?}"));
            }
        }
    }
}
impl Asked {
    /// For whoever writes a row of it: which, as the store has it.
    pub fn writes(&self) -> impl Iterator<Item = (usize, (String, String))> {
        self.does.iter().enumerate().filter_map(|(nth, does)| if let What::Row { table, key, .. } = &does.what { Some((nth, (table.to_string(), key.clone()))) } else { None })
    }
}
