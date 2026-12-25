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
//! The index itself knows which file isn't read as far as it goes. So nothing is stored here: a round begins by looking into the folders,
//! and then takes one step after the other until there is nothing left.

mod chat;
mod joins;
#[cfg(test)]
mod proofs;

use std::{sync::Arc, time::Duration};

use deckhand_files::{
    sqlite::memory::{Error, Listed, Progress, Root, SignIn as Account, Stamp},
    transcript::{Harness, antigravity},
};
use deckhand_holder_wire::Moment;
use deckhand_protocol::{
    command::{desk::Done, library::MemoryRebuild},
    error::{ErrorCode, Refusal},
};

use crate::{
    engine::{
        Cx, Handle, Outcome, Step, Unasked,
        io::{
            Effect, Outside, Pool, Work,
            files::{Entry, Files, Inside, Kind, Last, Reach},
        },
        on,
    },
    model::{
        Model,
        place::{Place, Way},
    },
};
use chat::Homes;
pub use joins::SignIn;

/// After a sign that there is more, so that a few of them are one.
const SOON: Duration = Duration::from_secs(2);
/// From the end of a round to the next one, whatever there is.
const APART: Duration = Duration::from_secs(30);
/// Without any sign: somebody can have an agent outside of Deckhand. (As in v1.)
const REGULARLY: Duration = Duration::from_secs(15 * 60);
/// Things in one folder with chats, with all below it. v1 had 80,000.
const ENTRIES_MAX: usize = 200_000;
const SECOND: i64 = 1_000_000_000;
const DAY: i64 = 86_400;

/// How it stands with the index. It is there once somebody has said where there are chats.
#[derive(Debug, Clone, PartialEq)]
pub struct Builds {
    folders: Arc<[ChatsIn]>,
    /// The rounds so far. A step of an earlier one counts for nothing any more.
    round: u64,
    does: Does,
    /// Something was said in a chat since the round began.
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
    /// A worker is at it, or it is in the queue for one. `anew`: this round began by throwing away what there was.
    Round {
        anew: bool,
    },
}
/// A folder with chats, and by which sign-in they are.
#[derive(Debug, Clone, PartialEq)]
struct ChatsIn {
    harness: Harness,
    account: Option<Place>,
    folder: Place,
}

// ---- what others tell and ask

/// Where there are chats, each folder with the sign-in that they are by, in place of what was said before. The folder is
/// `Harness::chats_in` in that of an account; Atlas's own are Pi's, too. What was found in a folder that isn't among them goes.
pub fn chats_are_in(cx: &mut Cx<'_>, folders: impl IntoIterator<Item = (SignIn, Place)>) {
    let known = |(it, folder): (SignIn, Place)| Some(ChatsIn { harness: Harness::named(it.harness.as_str())?, account: it.folder, folder });
    let folders: Arc<[ChatsIn]> = folders.into_iter().filter_map(known).collect();
    let now = cx.now().mono;
    match cx.model.memory.index.change(&()) {
        Some(builds) if builds.folders == folders => return,
        Some(builds) => builds.folders = folders,
        None => {
            let builds = Builds { folders, round: 0, does: Does::Rests { since: now, until: now }, has_more: false, progress: Progress::default(), told: joins::Told::default() };
            cx.model.memory.index.insert((), builds);
        }
    }
    begin_round(cx, Do::Look(0));
}
/// Something was said in a chat.
pub fn has_more(cx: &mut Cx<'_>) {
    let soon = cx.now().mono.after(SOON);
    let Some(builds) = cx.model.memory.index.change(&()) else { return };
    match &mut builds.does {
        Does::Rests { since, until } => *until = (*until).min(soon.max(since.after(APART))),
        Does::Round { .. } => builds.has_more = true,
    }
}
/// Chats are kept for another time than before: what is too old goes now, and what isn't any more is read. If the core is killed before
/// that, the next one does it, since the index knows of each file whether its text is there.
pub fn keeps_otherwise(cx: &mut Cx<'_>) {
    if cx.model.memory.index.get(&()).is_some() {
        begin_round(cx, Do::LetGo);
    }
}
/// In thousandths, while there is something left to read.
pub fn indexed(model: &Model) -> Option<u16> {
    let Progress { read, all } = model.memory.index.get(&())?.progress;
    (read < all).then(|| (read.saturating_mul(1000) / all) as u16)
}

impl Handle for MemoryRebuild {
    /// It is said at once, and `indexed` says how far it is.
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        if cx.model.memory.index.get(&()).is_none() {
            return Err(Refusal::new(ErrorCode::Busy, "Deckhand is still finding out where the chats are."));
        }
        begin_round(cx, if self.from_scratch == Some(true) { Do::Empty } else { Do::Look(0) });
        Ok(Done {}.into())
    }
}

// ---- rounds

pub(super) fn next(model: &super::Memory) -> Option<Moment> {
    model.index.get(&()).and_then(|builds| if let Does::Rests { until, .. } = builds.does { Some(until) } else { None })
}
pub(super) fn due(cx: &mut Cx<'_>) {
    if next(&cx.model.memory).is_some_and(|until| until <= cx.now().mono) {
        begin_round(cx, Do::Look(0));
    }
}
fn begin_round(cx: &mut Cx<'_>, with: Do) {
    let builds = cx.model.memory.index.change(&()).expect("whoever begins one has it");
    builds.round += 1;
    builds.has_more = false;
    builds.does = Does::Round { anew: with == Do::Empty };
    goes_on(cx, with);
}
fn goes_on(cx: &mut Cx<'_>, with: Do) {
    let joins::Told { days, homes } = joins::told(cx.model);
    let since = if days == 0 { 0 } else { cx.now().wall.ms() / 1000 - i64::from(days) * DAY };
    let builds = cx.model.memory.index.get(&()).expect("a round is under way");
    let (step, folders) = (Built { round: builds.round }, builds.folders.clone());
    if cx.begin(on::work(Build { with, folders, homes, since }), step).is_err() {
        rests(cx, SOON);
    }
}
fn rests(cx: &mut Cx<'_>, so_long: Duration) {
    let since = cx.now().mono;
    let builds = cx.model.memory.index.change(&()).expect("a round is under way");
    builds.does = Does::Rests { since, until: since.after(so_long) };
}

#[derive(Debug, Clone, PartialEq)]
struct Built {
    round: u64,
}
impl Step for Built {
    type Came = Came;
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Came, Refusal>) -> Outcome<Done> {
        if !self.still(cx) {
            return Ok(Done {}.into());
        }
        let builds = cx.model.memory.index.change(&()).expect("it is still wanted");
        let anew = builds.does == Does::Round { anew: true };
        match came {
            Ok(Came::More { with, progress }) => {
                builds.progress = progress;
                goes_on(cx, with);
            }
            Ok(Came::All(progress)) => {
                builds.progress = progress;
                let so_long = if builds.has_more { APART } else { REGULARLY };
                rests(cx, so_long);
            }
            // (once: a disk that breaks it each time isn't helped by one more)
            Ok(Came::Broken) if !anew => begin_round(cx, Do::Empty),
            // The disk is full, for example.
            Ok(Came::Broken) | Err(_) => rests(cx, REGULARLY),
        }
        Ok(Done {}.into())
    }
}
impl Unasked for Built {
    fn still(&self, cx: &Cx<'_>) -> bool {
        cx.model.memory.index.get(&()).is_some_and(|builds| builds.round == self.round && matches!(builds.does, Does::Round { .. }))
    }
}

// ---- a worker's part

#[derive(Debug, Clone, Copy, PartialEq)]
enum Do {
    /// Begin with an empty index.
    Empty,
    /// See what is in this one of the folders.
    Look(usize),
    /// Let go of what is too old.
    LetGo,
    /// A step with one chat.
    Read,
}
#[derive(Debug, PartialEq)]
struct Build {
    with: Do,
    folders: Arc<[ChatsIn]>,
    homes: Arc<Homes>,
    /// What was said in older chats isn't kept. In seconds since 1970.
    since: i64,
}
#[derive(Debug)]
enum Came {
    More {
        with: Do,
        progress: Progress,
    },
    All(Progress),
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
        let came = self.does(outside).and_then(|next| {
            let progress = outside.index()?.progress()?;
            Ok(next.map_or(Came::All(progress), |with| Came::More { with, progress }))
        });
        came.or_else(|why| match why {
            Failed::Broken => Ok(Came::Broken),
            Failed::Refused(why) => Err(why),
        })
    }
}
impl Build {
    /// What comes next, if anything does.
    fn does(&self, outside: &mut dyn Outside) -> Result<Option<Do>, Failed> {
        Ok(match self.with {
            Do::Empty => {
                outside.index()?.begin_again().map_err(|why| Refusal::new(ErrorCode::NotReadable, format!("The memory's index can't be made anew: {why}.")))?;
                Some(Do::Look(0))
            }
            Do::Look(n) => {
                if n == 0 {
                    self.lets_go_of_folders(outside)?;
                }
                if let Some(at) = self.folders.get(n) {
                    look_into(outside, at)?;
                }
                Some(if n + 1 < self.folders.len() { Do::Look(n + 1) } else { Do::LetGo })
            }
            Do::LetGo => Some(if outside.index()?.keep_since(self.since)? { Do::LetGo } else { Do::Read }),
            Do::Read => chat::step(outside, self.since, &self.homes)?.then_some(Do::Read),
        })
    }
    /// What was found where nobody has chats any more goes: only if it can be told of each folder which it is.
    fn lets_go_of_folders(&self, outside: &mut dyn Outside) -> Result<(), Failed> {
        let files = outside.files();
        let roots: Result<Vec<Root>, Refusal> = self.folders.iter().map(|it| Ok(it.root(&files.at(&it.folder, Last::Followed)?.real))).collect();
        if let Ok(roots) = roots {
            outside.index()?.roots(&roots)?;
        }
        Ok(())
    }
}
impl ChatsIn {
    fn root(&self, real: &Place) -> Root {
        Root { sign_in: Account { harness: self.harness, folder: self.account.clone().map(String::from) }, folder: real.clone().into() }
    }
}

/// What is in one of the folders, as far as it can be told. Nothing is gone because somebody couldn't look.
fn look_into(outside: &mut dyn Outside, at: &ChatsIn) -> Result<(), Failed> {
    let files = outside.files();
    let Ok(found) = files.at(&at.folder, Last::Followed) else { return Ok(()) };
    let root = at.root(&found.real);
    let (listed, is_whole) = match found.is {
        // Its harness has no chats, if the folder for them is all that is missing. Else a disk is, or the account.
        None => (vec![], found.real.folder().is_some_and(|above| files.at(&above, Last::Followed).is_ok_and(|it| it.is.is_some()))),
        Some(_) if at.harness == Harness::Antigravity => on_a_list(files, &root),
        Some(_) => in_folders(files, &root, &found.real),
    };
    if outside.cancelled() {
        return Err(Refusal::new(ErrorCode::Cancelled, "Looking for chats was stopped.").into());
    }
    Ok(outside.index()?.listed(&root, &listed, is_whole)?)
}
/// The chats in it, and whether these are all.
fn in_folders(files: &mut dyn Files, root: &Root, folder: &Place) -> (Vec<Listed>, bool) {
    let harness = root.sign_in.harness;
    let enters = |way: &Way| way.text().is_some_and(|way| harness.enters(way));
    let Ok(list) = files.list(folder, &Reach { entries: ENTRIES_MAX, depth: harness.depth(), enters: &enters }) else { return (vec![], false) };
    let is_cut = |inside: Inside| matches!(inside, Inside::More | Inside::Unreadable);
    let is_whole = !is_cut(list.inside) && !list.entries.iter().any(|entry| entry.inside.is_some_and(is_cut));
    let chat = |entry: &Entry| {
        let named = harness.chat_at(entry.way.text()?).filter(|_| entry.is.kind == Kind::File)?;
        let stamp = Stamp { disk: entry.is.id.dev, file: entry.is.id.ino, size: entry.is.size, written: entry.is.written };
        // (as the name of its file has it, which is not always what that file says)
        let parent = named.helper.and_then(|helper| harness.chat_at(&helper.of)).map(|starter| starter.conversation);
        Some(Listed { path: entry.way.from(folder)?.into(), stamp, conversation: named.conversation, parent })
    };
    (list.entries.iter().filter_map(chat).collect(), is_whole)
}
/// The same of Antigravity, which has them all in one file.
fn on_a_list(files: &mut dyn Files, root: &Root) -> (Vec<Listed>, bool) {
    let path = format!("{}/{}", root.folder, antigravity::LIST);
    match chat::summaries(files, root, &path) {
        Ok((list, is)) => {
            let listed = |it: antigravity::Summary| Listed {
                path: format!("{path}/{}", it.conversation),
                stamp: Stamp { disk: is.id.dev, file: is.id.ino, size: 0, written: it.written },
                conversation: it.conversation,
                parent: it.parent,
            };
            (list.into_iter().map(listed).collect(), true)
        }
        Err(why) => (vec![], why.code() == ErrorCode::NotFound),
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
