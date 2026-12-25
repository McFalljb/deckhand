//! The user's chats with their agents, found and read into the memory's index: in small steps, the newest first, so that a search works
//! while it is being built. **What others use** of it:
//! - [`chats_are_in`]: whoever knows the harnesses' accounts says where their chats are. Before that nothing is looked at.
//! - [`has_more`]: whoever hears that something was said in a chat says so, and it can be found half a minute later. Without that all
//!   folders are looked at every quarter of an hour.
//! - [`keeps_otherwise`]: `MemorySetRetention` calls it, once it has set for how long chats are kept.
//! - [`indexed`]: how much of everything can be found, while it is being built.
//!
//! What is asked of the index is `deckhand_files::sqlite::memory::Index`, by work in `Pool::Index`. Only one such job runs at a time, and
//! each step of building is one of its own: so a search waits for one step at most.
//!
//! The index itself knows which file isn't read as far as it goes. So nothing is stored here: the next core begins by looking into the
//! folders, and then takes one step after the other until there is nothing left.

mod chat;
mod joins;
mod look;
#[cfg(test)]
mod proofs;

use std::{collections::VecDeque, sync::Arc, time::Duration};

use deckhand_files::{
    sqlite::memory::{Error, Keeps, Progress, Root},
    transcript::Harness,
};
use deckhand_holder_wire::Moment;
use deckhand_protocol::{
    command::{desk::Done, library::MemoryRebuild},
    error::{ErrorCode, Refusal},
};

use crate::{
    engine::{
        Cx, Handle, Outcome, Step, Unasked,
        io::{Effect, Outside, Pool, Work},
        on,
    },
    model::{Model, place::Place},
};
use chat::Homes;
pub use joins::SignIn;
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
const SECOND: i64 = 1_000_000_000;
const DAY: i64 = 86_400;

/// How it stands with the index. It is there once somebody has said where there are chats.
#[derive(Debug, Clone, PartialEq)]
pub struct Builds {
    folders: Arc<[ChatsIn]>,
    owed: Owed,
    does: Does,
    /// Somebody has to look into all the folders once more.
    has_more: bool,
    progress: Progress,
    told: joins::Told,
}
#[derive(Debug, Clone, Copy, PartialEq)]
enum Does {
    Rests {
        since: Moment,
        until: Moment,
    },
    /// A worker is at it, or it is in the queue for one. `anew`: since it last rested the index was found damaged, and thrown away.
    Works {
        anew: bool,
    },
}
/// What is still to be done, in this order. **News only adds to it, and a part goes when it is done:** so whatever comes in between, and
/// however often, nothing is left out.
#[derive(Debug, Clone, PartialEq, Default)]
struct Owed {
    /// Throw the index away.
    empties: bool,
    looks: VecDeque<Look>,
    /// Let go of what isn't to be there.
    lets_go: bool,
    reads: bool,
    /// Something was read since the last time that it let go. (Only then somebody knows how old that is.)
    has_read: bool,
}
/// Some of it, for one step of a worker.
#[derive(Debug, Clone, PartialEq)]
enum Part {
    Empty,
    Look(Box<Look>),
    LetGo,
    Read,
}
impl Owed {
    fn looks_into(&mut self, folders: &[ChatsIn]) {
        (self.looks, self.lets_go) = (folders.iter().map(Look::at).collect(), true);
    }
    /// The next one, which isn't owed from here on.
    fn next(&mut self) -> Option<Part> {
        use std::mem::take;
        if take(&mut self.empties) {
            return Some(Part::Empty);
        }
        if let Some(look) = self.looks.pop_front() {
            return Some(Part::Look(Box::new(look)));
        }
        if take(&mut self.lets_go) {
            return Some(Part::LetGo);
        }
        take(&mut self.reads).then_some(Part::Read)
    }
    /// It isn't done yet, or what is left of it isn't.
    fn again(&mut self, part: Part, folders: &[ChatsIn]) {
        match part {
            Part::Empty => self.empties = true,
            // (unless it is to be looked into from its start by now, or not at all)
            Part::Look(look) if folders.contains(&look.of) && !self.looks.iter().any(|it| it.of == look.of) => self.looks.push_front(*look),
            Part::Look(_) => {}
            Part::LetGo => self.lets_go = true,
            Part::Read => self.reads = true,
        }
    }
}

// ---- what others tell and ask

/// Where there are chats, each folder with the sign-in that they are by, in place of what was said before. The folder is
/// `Harness::chats_in` in that of an account; Atlas's own are Pi's, too. What was found in a folder that isn't among them goes.
pub fn chats_are_in(cx: &mut Cx<'_>, folders: impl IntoIterator<Item = (SignIn, Place)>) {
    let known = |(it, folder): (SignIn, Place)| Some(ChatsIn { harness: Harness::named(it.harness.as_str())?, account: it.folder, folder });
    let folders: Arc<[ChatsIn]> = folders.into_iter().filter_map(known).collect();
    let now = cx.now().mono;
    let builds = Builds { folders: folders.clone(), owed: Owed::default(), does: Does::Rests { since: now, until: now }, has_more: false, progress: Progress::default(), told: joins::Told::default() };
    match cx.model.memory.index.get(&()) {
        Some(builds) if builds.folders == folders => return,
        Some(_) => {}
        None => drop(cx.model.memory.index.insert((), builds)),
    }
    owes(cx, |builds| {
        builds.folders = folders;
        builds.owed.looks_into(&builds.folders);
    });
}
/// Something was said in a chat.
pub fn has_more(cx: &mut Cx<'_>) {
    let soon = cx.now().mono.after(SOON);
    let Some(builds) = cx.model.memory.index.change(&()) else { return };
    builds.has_more = true;
    if let Does::Rests { since, until } = &mut builds.does {
        *until = (*until).min(soon.max(since.after(APART)));
    }
}
/// Chats are kept for another time than before: what is too old goes now, and what isn't any more is read. If the core is killed before
/// that, the next one does it, since the index knows of each file whether its text is there.
pub fn keeps_otherwise(cx: &mut Cx<'_>) {
    owes(cx, |builds| builds.owed.lets_go = true);
}
/// In thousandths, while there is something left to read.
pub fn indexed(model: &Model) -> Option<u16> {
    let Progress { left, all } = model.memory.index.get(&())?.progress;
    (left > 0).then(|| (all.saturating_sub(left).saturating_mul(1000) / all.max(1)) as u16)
}

impl Handle for MemoryRebuild {
    /// It is said at once, and `indexed` says how far it is.
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        if cx.model.memory.index.get(&()).is_none() {
            return Err(Refusal::new(ErrorCode::Busy, "Deckhand is still finding out where the chats are."));
        }
        owes(cx, |builds| {
            builds.owed.empties |= self.from_scratch == Some(true);
            builds.owed.looks_into(&builds.folders);
        });
        Ok(Done {}.into())
    }
}

// ---- one step after the other

pub(super) fn next(model: &super::Memory) -> Option<Moment> {
    model.index.get(&()).and_then(|builds| if let Does::Rests { until, .. } = builds.does { Some(until) } else { None })
}
pub(super) fn due(cx: &mut Cx<'_>) {
    if next(&cx.model.memory).is_some_and(|until| until <= cx.now().mono) {
        owes(cx, |builds| {
            // (else it goes on with what it couldn't do)
            if builds.has_more || builds.owed == Owed::default() {
                builds.has_more = false;
                builds.owed.looks_into(&builds.folders);
            }
        });
    }
}
/// There is more to do, and somebody does it from now on. Not before it is known where there are chats.
fn owes(cx: &mut Cx<'_>, what: impl FnOnce(&mut Builds)) {
    let Some(builds) = cx.model.memory.index.change(&()) else { return };
    what(builds);
    if let Does::Rests { .. } = builds.does {
        builds.does = Does::Works { anew: false };
        goes_on(cx);
    }
}
fn goes_on(cx: &mut Cx<'_>) {
    let joins::Told { days, homes } = joins::told(cx.model);
    let since = if days == 0 { 0 } else { cx.now().wall.ms() / 1000 - i64::from(days) * DAY };
    let builds = cx.model.memory.index.change(&()).expect("somebody is at it");
    let Some(part) = builds.owed.next() else {
        let so_long = if builds.has_more { APART } else { REGULARLY };
        return rests(cx, so_long);
    };
    let folders = builds.folders.clone();
    let work = Build { part: part.clone(), folders: folders.clone(), homes, keeps: Keeps { since, pieces: PIECES_MAX } };
    if cx.begin(on::work(work), Built { part: part.clone() }).is_err() {
        cx.model.memory.index.change(&()).expect("as before").owed.again(part, &folders);
        rests(cx, SOON);
    }
}
fn rests(cx: &mut Cx<'_>, so_long: Duration) {
    let since = cx.now().mono;
    let builds = cx.model.memory.index.change(&()).expect("somebody was at it");
    builds.does = Does::Rests { since, until: since.after(so_long) };
}

#[derive(Debug, Clone, PartialEq)]
struct Built {
    part: Part,
}
impl Step for Built {
    type Came = Came;
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Came, Refusal>) -> Outcome<Done> {
        let Some(builds) = cx.model.memory.index.change(&()) else { return Ok(Done {}.into()) };
        let Builds { folders, owed, does, progress, .. } = builds;
        match came {
            Ok(Came::Done) => {}
            Ok(Came::Left(part)) => owed.again(part, folders),
            Ok(Came::ToRead(now)) => (*progress, owed.reads) = (now, true),
            Ok(Came::Read(bytes)) => {
                (owed.reads, owed.has_read) = (true, true);
                progress.left = progress.left.saturating_sub(bytes);
            }
            Ok(Came::AllRead) => {
                progress.left = 0;
                owed.lets_go |= std::mem::take(&mut owed.has_read);
            }
            Ok(Came::Broken) => {
                owed.empties = true;
                owed.looks_into(folders);
                // (once: a disk that breaks it each time isn't helped by one more)
                if std::mem::replace(does, Does::Works { anew: true }) == (Does::Works { anew: true }) {
                    rests(cx, REGULARLY);
                    return Ok(Done {}.into());
                }
            }
            // The disk is full, for example.
            Err(_) => {
                owed.again(self.part, folders);
                builds.has_more = true;
                rests(cx, REGULARLY);
                return Ok(Done {}.into());
            }
        }
        goes_on(cx);
        Ok(Done {}.into())
    }
}
impl Unasked for Built {
    fn still(&self, cx: &Cx<'_>) -> bool {
        cx.model.memory.index.get(&()).is_some_and(|builds| matches!(builds.does, Does::Works { .. }))
    }
}

// ---- a worker's part

#[derive(Debug, PartialEq)]
struct Build {
    part: Part,
    folders: Arc<[ChatsIn]>,
    homes: Arc<Homes>,
    keeps: Keeps,
}
#[derive(Debug)]
enum Came {
    Done,
    Left(Part),
    /// Nothing is there that isn't to be. So much isn't read.
    ToRead(Progress),
    /// So many bytes more are.
    Read(u64),
    AllRead,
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
        self.does(outside).or_else(|why| match why {
            Failed::Broken => Ok(Came::Broken),
            Failed::Refused(why) => Err(why),
        })
    }
}
impl Build {
    fn does(self, outside: &mut dyn Outside) -> Result<Came, Failed> {
        let Self { part, folders, homes, keeps } = self;
        Ok(match part {
            Part::Empty => {
                outside.index()?.begin_again().map_err(|why| Refusal::new(ErrorCode::NotReadable, format!("The memory's index can't be made anew: {why}.")))?;
                Came::Done
            }
            Part::Look(look) => look.step(outside, keeps.since, &homes)?.map_or(Came::Done, |left| Came::Left(Part::Look(Box::new(left)))),
            Part::LetGo => {
                let named: Vec<Root> = folders.iter().map(ChatsIn::root).collect();
                outside.index()?.let_go(&named, &keeps)?.map_or(Came::Left(Part::LetGo), Came::ToRead)
            }
            Part::Read => chat::step(outside, keeps.since, &homes)?.map_or(Came::AllRead, Came::Read),
        })
    }
}

/// Why a step did nothing.
enum Failed {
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
            Error::Sql(_) => ErrorCode::NotReadable,
        };
        Self::Refused(Refusal::new(code, format!("The memory's index can't be used: {error}.")))
    }
}
fn place(path: &str) -> Result<Place, Refusal> {
    Place::new(path).map_err(|_| Refusal::new(ErrorCode::NotReadable, "A chat is in a folder that nobody can name."))
}
