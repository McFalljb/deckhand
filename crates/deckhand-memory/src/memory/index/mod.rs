//! The user's chats with their agents, found and read into the memory's index: in small steps, the newest first, so that a search works
//! while it is being built. **What others use** of it:
//! - [`chats_are_in`]: whoever knows the harnesses' accounts says where their chats are. Before that nothing is looked at.
//! - [`has_more`]: whoever hears that something was said in a chat says so, and it can be found half a minute later. Without that all
//!   folders are looked at every quarter of an hour.
//! - [`indexed`]: how much of everything can be found, while it is being built, and [`searched`] the same in words, for the answer to a
//!   search.
//! - [`finds`]: what the index is asked with. (Who asks is `memory::ask`, which also tells it what notes and entries there are.) How long chats are kept is in there, so that holds from the next question on.
//!
//! What is asked of the index is `deckhand_files::sqlite::memory::Index`, by work in `Pool::Index`. Only one such job runs at a time, and
//! each step of building is one of its own: so a search waits for one step at most.
//!
//! **What is to be done is found out and never noted.** A [`Round`] looks into all folders, reads what isn't read as far as it goes, and
//! makes room. It goes from one step to the next with the job itself; if one is lost, with a core that is killed or a full disk, the next
//! one finds the same out again. And whatever news there is, it only says: begin again. Only what nobody could find out is stored: [`Owed`].

pub(super) mod chat;
mod look;
#[cfg(test)]
pub(super) mod proofs;

use std::{
    cmp::Reverse,
    collections::{BTreeMap, VecDeque},
    sync::Arc,
    time::Duration,
};

use deckhand_files::{
    sqlite::memory::{self as db, Error, Keeps, Listed, Root},
    transcript::Harness,
};
use deckhand_holder_wire::Moment;
use deckhand_protocol::{
    command::{desk::Done, library::MemoryRebuild},
    error::{ErrorCode, Refusal},
};
use serde::{Deserialize, Serialize};

use super::{Chat, Owner, Sees, SignIn, Those};
use crate::{
    engine::{
        Cx, Handle, Now, Outcome, Step, Unasked,
        io::{Effect, Outside, Pool, Work},
        on,
    },
    memory::Memory,
    model::{Model, place::Place},
    workspace::{self, Mains},
};
pub use chat::LINE_MAX;
use chat::{Head, InFolder};
use look::{ChatsIn, Look};

/// After a sign that there is more, so that a few of them are one.
const SOON: Duration = Duration::from_secs(2);
/// From the end of a round to the next one, whatever there is.
const APART: Duration = Duration::from_secs(30);
/// Without any sign: somebody can have an agent outside of Deckhand. (As in v1.)
const REGULARLY: Duration = Duration::from_secs(15 * 60);
/// Pieces that can be searched in all: a file of about 800 MB, from some 6 GB of chats. Of more than that those of the oldest chats go, as
/// if they were too old. (v1 had 250,000, and cut each chat besides.)
const PIECES_MAX: u64 = 1_000_000;
/// After so many files a round looks again how far back that goes.
const FILES: usize = 100;
/// So many pieces a step deletes beside what else it does, and so many if it does nothing else.
const SWEEPS: [i64; 2] = [250, 1000];
/// So many are still to go at most as a step reads on, unless there were more as the round began to read: else it only deletes.
const TO_GO: i64 = if cfg!(test) { 20 } else { 10_000 };
const SECOND: i64 = 1_000_000_000;
const DAY: i64 = 86_400;

/// How it stands with the index. It is there once somebody has said where there are chats.
#[derive(Debug, Clone, PartialEq)]
pub struct Builds {
    folders: Arc<[ChatsIn]>,
    does: Does,
    /// The round that is on has begun with something else than what is so now.
    again: bool,
    /// Somebody has to look into all the folders once more.
    has_more: bool,
    progress: Progress,
    /// A round has been through all of it, since this core began or the index was thrown away.
    was_through: bool,
}
/// What the next round does before it looks at anything. It is stored with the answer to whoever asked for it, and goes once a worker has
/// done it: so whoever is told that it will be done can rely on it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Owed {
    /// Throw the index away.
    #[serde(default)]
    anew: bool,
    /// Projects went from one place to another, each time all at once. Their chats go along.
    #[serde(default)]
    went: Vec<Vec<(Place, Place)>>,
}
#[derive(Debug, Clone, Copy, PartialEq)]
enum Does {
    Rests {
        since: Moment,
        until: Moment,
    },
    /// A worker is at it, or it is in the queue for one. `was_broken`: since it last rested the index was found damaged, and thrown away.
    Works {
        was_broken: bool,
    },
}
/// In files.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
struct Progress {
    left: usize,
    all: usize,
    /// So much of the one that is being read, in thousandths.
    of_one: usize,
    /// All that are read are newer than any that isn't.
    are_newest: bool,
}

// ---- what others tell and ask

/// Where there are chats, each folder with the sign-in that they are by, in place of what was said before. The folder is
/// `Harness::chats_in` in that of an account; Atlas's own are Pi's, too. What was found in a folder that isn't among them goes.
pub fn chats_are_in(cx: &mut Cx<'_>, folders: impl IntoIterator<Item = (SignIn, Place)>) {
    let known = |(it, folder): (SignIn, Place)| Some(ChatsIn { harness: Harness::named(it.harness.as_str())?, account: it.folder, folder });
    let folders: Arc<[ChatsIn]> = folders.into_iter().filter_map(known).collect();
    let now = cx.now().mono;
    match cx.model[Memory].index.get(&()) {
        Some(builds) if builds.folders == folders => return,
        Some(_) => {}
        None => {
            let does = Does::Rests { since: now, until: now };
            let builds = Builds { folders: folders.clone(), does, again: false, has_more: false, progress: Progress::default(), was_through: false };
            drop(cx.model[Memory].index.insert((), builds));
        }
    }
    begins_again(cx, |builds| builds.folders = folders);
}
/// Something was said in a chat.
pub fn has_more(cx: &mut Cx<'_>) {
    let soon = cx.now().mono.after(SOON);
    let Some(builds) = cx.model[Memory].index.change(&()) else { return };
    builds.has_more = true;
    if let Does::Rests { since, until } = &mut builds.does {
        *until = (*until).min(soon.max(since.after(APART)));
    }
}
/// Chats are kept for another time than before: what isn't too old any more is read, and what is now goes.
pub fn keeps_otherwise(cx: &mut Cx<'_>) {
    begins_again(cx, |_| {});
}
/// These projects went from one place to another, all at once.
pub fn go_along(cx: &mut Cx<'_>, went: &[(Place, Place)]) {
    if !went.is_empty() {
        owes(cx, |owed| owed.went.push(went.into()));
        begins_again(cx, |_| {});
    }
}
/// What somebody sees, as the index takes it: of chats only those that aren't too old by now are searched.
pub fn finds(model: &Model, now: Now, sees: &Sees) -> db::Sees {
    let Sees { notes, skills, nobodys, speech, calls, sign_ins, own, changes: _, changes_locked: _, timelines, logs: _, naps: _, curates: _ } = sees;
    let owners = |those| all_of(those, |owner| Some(in_index(owner)));
    db::Sees {
        labels: Some(BTreeMap::new()),
        notes: owners(notes),
        skills: owners(skills),
        nobodys: *nobodys,
        speech: owners(speech),
        calls: owners(calls),
        sign_ins: all_of(sign_ins, account),
        own: own.as_ref().and_then(|Chat { sign_in, conversation }| Some(db::OwnChat { sign_in: account(sign_in)?, conversation: conversation.local.to_string() })),
        timelines: match timelines {
            Those::All => db::Those::All,
            these => db::Those::These(model[Memory].timelines.iter().filter(|(_, it)| these.has(&it.owner)).map(|(id, _)| id.to_string()).collect()),
        },
        since: since(model, now),
    }
}
fn all_of<T, U>(those: &Those<T>, of: impl Fn(&T) -> Option<U>) -> db::Those<U> {
    match those {
        Those::All => db::Those::All,
        Those::These(these) => db::Those::These(these.iter().filter_map(of).collect()),
    }
}
pub fn in_index(owner: &Owner) -> db::Owner {
    match owner {
        Owner::Everyone => db::Owner::Everyone,
        Owner::Folder(it) => db::Owner::Folder(it.clone().into()),
        Owner::Project(it) => db::Owner::Project(it.clone().into()),
        Owner::Unknown => db::Owner::Unknown,
    }
}
/// `None`: nobody reads that harness's chats.
fn account(it: &SignIn) -> Option<db::SignIn> {
    Some(db::SignIn { harness: Harness::named(it.harness.as_str())?, folder: it.folder.clone().map(String::from) })
}
/// Chats in which something was said since then are searched, in seconds since 1970. It moves with the clock.
fn since(model: &Model, now: Now) -> i64 {
    match model[Memory].days() {
        0 => i64::MIN,
        days => now.wall.ms() / 1000 - i64::from(days) * DAY,
    }
}
/// Whether a round of indexing is currently running or has unread files left.
pub fn is_indexing(model: &Model) -> bool {
    model[Memory].index.get(&()).is_some_and(|builds| matches!(builds.does, Does::Works { .. }) || builds.progress.left > 0)
}
/// In thousandths, while there is something left to read.
pub fn indexed(model: &Model) -> Option<u16> {
    let Progress { left, all, of_one, .. } = model[Memory].index.get(&())?.progress;
    (left > 0).then(|| (((all - left) * 1000 + of_one) / all) as u16)
}
/// The same for whoever has searched meanwhile.
pub fn searched(model: &Model) -> Option<String> {
    let builds = model[Memory].index.get(&())?;
    let Progress { left, all, are_newest, .. } = builds.progress;
    let so_far = || format!("Searched so far: {}{} of {all} chats.", if are_newest { "the newest " } else { "" }, all - left);
    if left > 0 { Some(so_far()) } else { (!builds.was_through).then(|| "Deckhand is still looking for chats.".into()) }
}

impl Handle<Memory> for MemoryRebuild {
    /// It is said at once, and `indexed` says how far it is.
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        if cx.model[Memory].index.get(&()).is_none() {
            return Err(Refusal::new(ErrorCode::Busy, "Deckhand is still finding out where the chats are."));
        }
        if self.from_scratch == Some(true) {
            owes(cx, |owed| owed.anew = true);
        }
        begins_again(cx, |_| {});
        Ok(Done {}.into())
    }
}

// ---- one round after the other, one step after the other

pub(super) fn next(model: &super::Memory) -> Option<Moment> {
    model.index.get(&()).and_then(|builds| if let Does::Rests { until, .. } = builds.does { Some(until) } else { None })
}
pub(super) fn due(cx: &mut Cx<'_>) {
    if next(&cx.model[Memory]).is_some_and(|until| until <= cx.now().mono) {
        begins_again(cx, |_| {});
    }
}
fn owes(cx: &mut Cx<'_>, change: impl FnOnce(&mut Owed)) {
    let kept = &mut cx.model[Memory].owed;
    let mut owed = kept.get(&()).cloned().unwrap_or_default();
    change(&mut owed);
    kept.let_go_of(|_| true);
    if owed == Owed::default() { drop(kept.remove(&())) } else { drop(kept.insert((), owed)) }
}
/// Whoever asked the index something found it damaged, and has thrown it away.
pub(super) fn is_empty_now(cx: &mut Cx<'_>) {
    begins_again(cx, |builds| builds.was_through = false);
}
/// Something is another way than before, so all is looked at from the beginning. Not before it is known where there are chats.
fn begins_again(cx: &mut Cx<'_>, what: impl FnOnce(&mut Builds)) {
    let Some(builds) = cx.model[Memory].index.change(&()) else { return };
    what(builds);
    builds.again = true;
    if let Does::Rests { .. } = builds.does {
        builds.does = Does::Works { was_broken: false };
        goes_on(cx, None);
    }
}
/// The next step of this round, or the first of a new one.
fn goes_on(cx: &mut Cx<'_>, round: Option<Box<Round>>) {
    let mains = workspace::mains_for_a_worker(cx.model);
    let owed = cx.model[Memory].owed.get(&()).cloned().unwrap_or_default();
    let keeps = Keeps { since: since(cx.model, cx.now()), pieces: PIECES_MAX };
    let builds = cx.model[Memory].index.change(&()).expect("somebody is at it");
    let does = match round.filter(|_| !builds.again) {
        Some(round) => Part::GoesOn(round),
        None => {
            (builds.again, builds.has_more) = (false, false);
            Part::Begins { owed, folders: builds.folders.clone(), keeps }
        }
    };
    let did = if let Part::Begins { owed, .. } = &does { owed.clone() } else { Owed::default() };
    if cx.begin(on::work(Build { does, mains }), Built { did }).is_err() {
        rests(cx, SOON);
    }
}
fn rests(cx: &mut Cx<'_>, so_long: Duration) {
    let since = cx.now().mono;
    let builds = cx.model[Memory].index.change(&()).expect("somebody was at it");
    builds.does = Does::Rests { since, until: since.after(so_long) };
}

/// `did`: what this step was to do of what is owed.
#[derive(Debug, Clone, PartialEq)]
struct Built {
    did: Owed,
}
impl Step for Built {
    type Came = Came;
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Came, Refusal>) -> Outcome<Done> {
        if matches!(came, Ok(Came::Goes(_))) && self.did != Owed::default() {
            // (all that the index has from now on is read after that: so whoever asked meanwhile has it, too)
            owes(cx, |owed| {
                owed.anew &= !self.did.anew;
                owed.went.drain(..self.did.went.len());
            });
        }
        let Some(builds) = cx.model[Memory].index.change(&()) else { return Ok(Done {}.into()) };
        match came {
            Ok(Came::Goes(round)) => {
                builds.progress = round.progress();
                goes_on(cx, Some(round));
            }
            Ok(Came::Rests(is_behind)) => {
                (builds.progress, builds.was_through) = (Progress::default(), true);
                let so_long = if builds.has_more || is_behind { APART } else { REGULARLY };
                if builds.again { goes_on(cx, None) } else { rests(cx, so_long) }
            }
            // (once: a disk that breaks it each time isn't helped by one more)
            Ok(Came::Broken) if builds.does == (Does::Works { was_broken: true }) => rests(cx, REGULARLY),
            Ok(Came::Broken) => {
                (builds.does, builds.was_through) = (Does::Works { was_broken: true }, false);
                owes(cx, |owed| owed.anew = true);
                goes_on(cx, None);
            }
            // The disk is full, for example.
            Err(_) => rests(cx, REGULARLY),
        }
        Ok(Done {}.into())
    }
}
impl Unasked for Built {
    fn still(&self, cx: &Cx<'_>) -> bool {
        cx.model[Memory].index.get(&()).is_some_and(|builds| matches!(builds.does, Does::Works { .. }))
    }
}

// ---- a worker's part

/// From one look at all folders to the last file that is read.
#[derive(Debug, PartialEq)]
struct Round {
    keeps: Keeps,
    /// What is older isn't kept: [`Index::since`](deckhand_files::sqlite::memory::Index).
    since: i64,
    looks: VecDeque<Look>,
    /// The folders that it has looked into, by their numbers in the index.
    folders: BTreeMap<i64, InFolder>,
    /// What is to be read, the newest first.
    reads: BTreeMap<(Reverse<i64>, i64, String), Listed>,
    /// Of the first of these.
    head: Head,
    of_one: usize,
    /// Somebody has written to one that this round is through with.
    is_behind: bool,
    /// No step reads on while more pieces than this are still to go. It only gets less.
    to_go: i64,
    all: usize,
    /// When somebody has last written to the oldest that needn't be read.
    oldest: i64,
}
#[derive(Debug, PartialEq)]
struct Build {
    does: Part,
    mains: Mains,
}
#[derive(Debug, PartialEq)]
enum Part {
    Begins { owed: Owed, folders: Arc<[ChatsIn]>, keeps: Keeps },
    GoesOn(Box<Round>),
}
#[derive(Debug)]
enum Came {
    Goes(Box<Round>),
    /// There is nothing left to do, or only what was written meanwhile.
    Rests(bool),
    /// The index is damaged.
    Broken,
}
impl Work for Build {
    type Made = Came;
    const POOL: Pool = Pool::Index;
    /// (nothing of the user's: it is all read again if it is lost)
    const EFFECT: Effect = Effect::Looks;
    const AT_MOST: Duration = Duration::from_secs(120);
    fn work(self, outside: &mut dyn Outside) -> Result<Came, Refusal> {
        let came = match self.does {
            Part::Begins { owed, folders, keeps } => Round::begins(outside, &folders, keeps, &owed),
            Part::GoesOn(round) => round.step(outside, &self.mains),
        };
        came.or_else(|why| match why {
            Failed::Broken => Ok(Came::Broken),
            Failed::Refused(why) => Err(why),
        })
    }
}
impl Round {
    fn begins(outside: &mut dyn Outside, folders: &[ChatsIn], keeps: Keeps, owed: &Owed) -> Result<Came, Failed> {
        let named: Vec<Root> = folders.iter().map(ChatsIn::root).collect();
        let index = outside.index()?;
        let since = index.begins(&named, &keeps, owed.anew)?;
        let project = |at: &Place| in_index(&Owner::Project(at.clone()));
        for went in &owed.went {
            index.go_along(&went.iter().map(|(from, to)| (project(from), project(to))).collect::<Vec<_>>())?;
        }
        let looks = folders.iter().map(Look::at).collect();
        let (folders, reads, head) = (BTreeMap::new(), BTreeMap::new(), Head::default());
        let round = Self { keeps, since, looks, folders, reads, head, of_one: 0, is_behind: false, to_go: i64::MAX, all: 0, oldest: i64::MAX };
        Ok(Came::Goes(Box::new(round)))
    }
    fn step(mut self: Box<Self>, outside: &mut dyn Outside, mains: &Mains) -> Result<Came, Failed> {
        if let Some(look) = self.looks.pop_front() {
            if let Some(left) = look.step(outside, &mut self, mains)? {
                self.looks.push_front(left);
            }
            return Ok(Came::Goes(self));
        }
        let index = outside.index()?;
        let to_go = index.to_go()?;
        let only_sweeps = to_go > self.to_go;
        self.to_go = to_go.clamp(TO_GO, self.to_go);
        let is_more = index.sweeps(self.since, SWEEPS[usize::from(only_sweeps)])?;
        if only_sweeps {
            return Ok(Came::Goes(self));
        }
        let is_through = self.reads.is_empty();
        // a part of the newest file
        if let Some(mut first) = self.reads.first_entry() {
            let root = first.key().1;
            let came = chat::step(outside, &self.folders[&root], (root, first.get_mut()), &mut self.head, self.since, mains)?;
            self.of_one = came.unwrap_or_default();
            if came.is_none() {
                first.remove();
                self.is_behind |= std::mem::take(&mut self.head).is_behind;
            }
        }
        // (what was read says how old it is, and how much)
        let is_due = if self.reads.is_empty() { !is_more } else { self.of_one == 0 && self.reads.len().is_multiple_of(FILES) };
        if is_due {
            let before = std::mem::replace(&mut self.since, outside.index()?.since(&self.keeps)?);
            if is_through && before == self.since {
                return Ok(Came::Rests(self.is_behind));
            }
        }
        Ok(Came::Goes(self))
    }
    fn progress(&self) -> Progress {
        let are_newest = self.reads.first_key_value().is_none_or(|((written, ..), _)| written.0 <= self.oldest);
        Progress { left: self.reads.len(), all: self.all, of_one: self.of_one, are_newest }
    }
}

/// Why a step did nothing.
pub(super) enum Failed {
    /// The index is damaged.
    Broken,
    Refused(Refusal),
}
impl From<Refusal> for Failed {
    fn from(why: Refusal) -> Self {
        Self::Refused(why)
    }
}
impl From<Error> for Failed {
    fn from(error: Error) -> Self {
        let code = match error {
            Error::Damaged => return Self::Broken,
            Error::Full => ErrorCode::DiskFull,
            Error::Sql(_) | Error::Open(_) => ErrorCode::NotReadable,
        };
        Self::Refused(Refusal::new(code, format!("The memory's index can't be used: {error}.")))
    }
}
pub(super) fn place(path: &str) -> Result<Place, Refusal> {
    Place::new(path).map_err(|_| Refusal::new(ErrorCode::NotReadable, "A chat is in a folder that nobody can name."))
}
