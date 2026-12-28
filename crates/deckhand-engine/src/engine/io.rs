//! What the core needs of the world. `deckhand-serve` is the real one; `testing` and the simulator are others.

pub mod files;
pub mod git;
mod programs;
pub mod service;

use std::{any::Any, collections::BTreeSet, fmt::Debug, sync::Arc, time::Duration};

use deckhand_files::{save::Saved, sqlite::memory::Index};
use deckhand_holder_wire::{Moment, attach::Attached};
use deckhand_protocol::{
    command::files::OnDisk,
    error::Refusal,
    frame::{Channel, Frame, Grid},
    id::{DeviceId, MachineId, RequestId, StoreEpoch},
    text::{HarnessId, Wall},
    version::Release,
};
use serde_json::{Map, Value};

pub use self::programs::{BeganWith, Look, Looked, Run, UsersGit, UsersOwn};
pub use self::service::{LockOccupancy, ObservedProc, PortBusy, RUN_LOCK_FD, ServiceControl, ServiceProcess, ServiceReceipt, ServiceSignal, eligible_for_signal, owns_service_port};
use self::{
    files::Files,
    git::{Git, Ran},
};
use crate::model::{place::Place, rows::Change};

/// Which link. One that was opened later has a higher number, and none is used again. The core can hear of them in another order,
/// since the edge finds out first who somebody is, and for some that takes a while.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct LinkId(pub u64);

/// A program that runs, and not a later one with the same number.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
pub struct ProcessId {
    pub pid: u32,
    /// As the system tells it.
    pub started: u64,
}

/// One that lives, as `Outside::processes` finds it.
#[derive(Debug, Clone, PartialEq)]
pub struct Lives {
    /// (`started` is 0 if that can't be told.)
    pub id: ProcessId,
    pub parent: u32,
    pub group: u32,
    /// The computing time that it has used. `None`: that can't be told.
    pub cpu: Option<Duration>,
}

/// A folder with a harness's sign-in, chats and settings in it, beside the one that it has by itself.
#[derive(Debug, Clone, PartialEq)]
pub struct Guarded {
    pub harness: HarnessId,
    pub folder: Place,
    /// It is no account any more. It is still guarded while it holds the harness's files.
    pub removed: bool,
}

/// What a program's signature says of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Signed {
    /// A development build has none.
    pub version: Option<Release>,
}

/// Who is at the other end of a link, as far as the edge has proved it. Nothing here is what they say themselves.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Peer {
    /// A program of this user. `line`: it, the one that started it, and so on. `ours`: it is signed as Deckhand's window, and
    /// neither the core nor the holder started it.
    Program { line: Vec<ProcessId>, ours: Option<Signed> },
    /// Its cookie was good.
    Browser { device: DeviceId },
    /// The connection was made with the key of this paired machine.
    Machine { machine: MachineId },
}

/// A place for a job, and which job is in it: a result of an earlier one isn't this one's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Slot {
    pub pool: Pool,
    pub at: usize,
    pub generation: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Now {
    pub mono: Moment,
    pub wall: Wall,
}

/// What a client says on a terminal's channel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OnChannel {
    /// This was typed there, `by_user` or by the terminal itself: `Frame::Report`. `offset`: how much was before it on this
    /// client, in all that it typed for this program.
    Typed { by_user: bool, offset: u64, bytes: Vec<u8> },
    /// It took so many bytes more of the output.
    Took(u32),
    /// So large a terminal has room there.
    Fits(Grid),
    /// The terminal got the keyboard there, or lost it.
    Focus(bool),
}
impl OnChannel {
    /// `None`: that isn't a client's to say. It is skipped, as whatever a later one may say.
    pub fn of(frame: &Frame<'_>) -> Option<(Channel, Self)> {
        match *frame {
            Frame::Data { channel, offset, bytes } => Some((channel, Self::Typed { by_user: true, offset, bytes: bytes.into() })),
            Frame::Report { channel, offset, bytes } => Some((channel, Self::Typed { by_user: false, offset, bytes: bytes.into() })),
            Frame::Credit { channel, bytes } => Some((channel, Self::Took(bytes))),
            // (whatever it had before that is of no use: the size is for now)
            Frame::Resize { channel, grid, .. } => Some((channel, Self::Fits(grid))),
            Frame::Focus { channel, gained } => Some((channel, Self::Focus(gained))),
            Frame::Message(_) | Frame::Snapshot { .. } | Frame::Scroll { .. } | Frame::Close { .. } | Frame::Unknown { .. } => None,
        }
    }
}

/// What the core is told. Each is one turn.
#[derive(Debug)]
pub enum Event {
    Opened {
        link: LinkId,
        peer: Peer,
    },
    /// One message of a client: its hello first.
    Said {
        link: LinkId,
        bytes: Vec<u8>,
    },
    /// Something on a terminal's channel, in its place among the messages of this link.
    OnChannel {
        link: LinkId,
        channel: Channel,
        said: OnChannel,
    },
    /// It is gone. `by_them`: the other end closed it, or its program ended. Not after an `end_link`, nor when the edge gave it
    /// up, over a broken frame for example: then whoever it was may still live, and come back.
    Closed {
        link: LinkId,
        by_them: bool,
    },
    /// The link has room for the views that `MessageBus::view` had none for.
    Room {
        link: LinkId,
    },
    /// The link has room for more of its terminals, and `MessageBus::flows` was no.
    Flows {
        link: LinkId,
    },
    /// The end of a job. It always comes, after a `cancel` too.
    Done {
        slot: Slot,
        made: Result<Box<dyn Any + Send>, Refusal>,
    },
    /// From the session holder.
    Holder(FromHolder),
    /// Something may have changed in folders that are watched (`Watch`).
    OnDisk(Where),
    /// It is `next_deadline`.
    Deadline,
}

/// Where something may have changed. It is a hint and never a fact, so it says no more than where to look again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Where {
    /// Right in these folders, as they were named to [`Watch::watches`].
    In(BTreeSet<Place>),
    /// So much happened that nobody can say where.
    Anywhere,
}

/// What the session holder says. Whoever has the link to it says `HELLO`, keeps its times and finds the end of each frame
/// (`deckhand_holder_wire::attach`); what a frame means is the core's.
#[derive(Debug)]
pub enum FromHolder {
    /// A new link, and all that the holder has. What was told it over an earlier link has been done by now, or never will be:
    /// so only this list says what became of that. Until it is whole, nothing is said.
    Attached(Attached),
    /// One frame, whole, that came after the list.
    Said(Vec<u8>),
    /// `Holder::has_room` was no, and is yes again.
    Room,
    /// The link is gone, and the holder may live on. Of what was told it last, some may have arrived.
    Gone,
    /// A session holder from another build answered and awaits `holder.replace`.
    FromAnotherBuild { pid: i32, sessions: u32 },
    /// A requested holder recovery or replacement attempt did not succeed.
    RecoverFailed,
}

/// Lifecycle control action requested by `terminal` (`holder.recover` / `holder.replace`) for the runtime holder link.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HolderControl {
    /// Immediately attempt to reconnect to the lost holder, or stop `pid` and start a new one when `stop` is true.
    Recover { pid: i32, stop: bool },
    /// Answer a holder from another build: stop `pid` and start a new one (`stop: true`), or continue without one (`stop: false`).
    Replace { pid: i32, stop: bool },
}

/// How long something has to last.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lasts {
    /// Until the core dies, and after.
    Crash,
    /// Through a power cut, too: it waits for the drive, and so does every other program.
    PowerCut,
}

/// Whether a message is on its way.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub enum Sent {
    Yes,
    /// There is no room.
    No,
}

/// A row, as it is in a store.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stored {
    pub table: String,
    pub key: String,
    pub row: String,
}
/// What a store holds, and how it was found.
#[derive(Debug, Default)]
pub struct Found {
    /// Every row, as `commit` was given it, but for those of a [`crate::model::rows::Far`].
    pub rows: Vec<Stored>,
    /// Of the last commit that is in it.
    pub revision: u64,
    /// Commits can be missing at its end, as the store itself knows: the machine was started anew since the last one, or it is a
    /// copy.
    pub may_lack: bool,
    /// The same as the session holder knows. **Ask it first,** and only then begin: after the first commit nobody can tell any
    /// more.
    pub marked: Marked,
}
/// What the session holder was told of a store (`Process::stored`).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum Marked {
    /// There is no holder, or no core has told it anything.
    #[default]
    Nothing,
    Last(Mark),
    /// One is there, and doesn't answer, or nobody here can read what it says. That isn't nothing.
    Unknown,
}
impl Marked {
    /// `mark`: as `Mark::text` made it, or nothing.
    pub fn read(mark: &[u8]) -> Self {
        let read = |mark: &str| {
            let (epoch, revision) = mark.split_once(' ')?;
            Some(Mark { epoch: epoch.parse().ok()?, revision: revision.parse().ok()? })
        };
        if mark.is_empty() { Self::Nothing } else { str::from_utf8(mark).ok().and_then(read).map_or(Self::Unknown, Self::Last) }
    }
    /// Whether there was more in the store than now, or it was another one. `now`: `None` for a new store.
    pub fn knows_of_more(self, now: Option<Mark>) -> bool {
        match (self, now) {
            (Self::Nothing, _) => false,
            (Self::Last(last), Some(now)) => last.epoch != now.epoch || last.revision > now.revision,
            (Self::Last(_), None) | (Self::Unknown, _) => true,
        }
    }
}

/// Which state of the store something is about. It goes up with every commit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Mark {
    pub epoch: StoreEpoch,
    pub revision: u64,
}
impl Mark {
    /// For the session holder, which keeps it for the next core and doesn't read it: `Marked::read`.
    pub fn text(self) -> String {
        format!("{} {}", self.epoch, self.revision)
    }
}

pub trait Clock {
    fn now(&self) -> Now;
}
pub trait Chance {
    /// Nobody can guess it.
    fn random(&mut self) -> [u8; 32];
}
pub trait Storage {
    /// An error if there is a store and it can't be read. Never as if there were none.
    fn load(&mut self) -> Result<Found, String>;
    /// The text of one row, as the last commit has it: of a table that `load` leaves out. `None`: there is none. An error: nobody can tell.
    fn row(&self, table: &str, key: &str) -> Result<Option<String>, Refusal>;
    /// All of it or nothing. The store's new revision. `PowerCut` is for this and for every commit before it, and can come
    /// without a change: then the drive only has to have the others.
    fn commit(&mut self, changes: &[Change], lasts: Lasts) -> Result<u64, Refusal>;
}
/// What goes to clients. None of it waits, and a link's messages arrive in the order of these calls.
pub trait MessageBus {
    fn send(&mut self, to: LinkId, message: Vec<u8>) -> Sent;
    /// The same for something that the core asks of the client. No view that comes after it takes the place of one before.
    fn call(&mut self, to: LinkId, message: Vec<u8>) -> Sent;
    /// The same for a change of the views. Without room, every one that still waits behind the last call goes too, and the
    /// place of the first is kept: `Event::Room` comes when it is the next to be sent, and the next `view` takes it.
    /// `beside`: what is too large to be in it, on the channel that it names.
    fn view(&mut self, to: LinkId, message: Vec<u8>, beside: Option<(Channel, Arc<[u8]>)>) -> Sent;
    /// What is too large for a message, on a channel that one has named.
    fn stream(&mut self, to: LinkId, channel: Channel, bytes: Arc<[u8]>) -> Sent;
    /// A frame of a terminal, whole. It is always taken: whoever has one asks `flows` before it is made.
    fn frame(&mut self, to: LinkId, frame: Vec<u8>) -> Sent;
    /// Whether little enough of terminals waits on this link for more, with `beside` that is about to go there. If not,
    /// `Event::Flows` comes once it is so. What has left the core can't be taken back, so little does: the rest waits where
    /// something newer can take its place.
    fn flows(&self, to: LinkId, beside: usize) -> bool;
    /// They have no views any more. One that `view` had no room for doesn't come: `Outbox::no_views`.
    fn no_views(&mut self, to: LinkId);
    /// `last` says why: the last message on this link, whether there is room or not, and nothing is sent after it
    /// (`Outbox::ends`). The link ends once what waits is sent, or right away if it doesn't move. Its `Closed` comes as an event.
    fn end_link(&mut self, link: LinkId, last: Vec<u8>);
}
pub trait Process {
    fn start(&mut self, slot: Slot, job: Box<dyn Job>);
    /// Its end still comes, and says what became of it.
    fn cancel(&mut self, slot: Slot);
    /// These accounts' folders, and no others: no job that starts from now on reads a sign-in or a chat in one as a file. What is said
    /// while a core starts comes before its first job.
    fn guards(&mut self, all: Vec<Guarded>);
    /// A small file of Deckhand's own, for what a part has to know before the first job. It waits for the drive, so this is only for a
    /// core that starts. `None`: there is none. An error: it is longer than `most`, or can't be read.
    fn own_file(&self, file: &Place, most: usize) -> Result<Option<Vec<u8>>, Refusal>;
    /// Whether it still runs, and is the same one. When in doubt, no.
    fn runs(&self, process: ProcessId) -> bool;
    /// For the session holder, after each commit and before anything that follows from it leaves.
    fn stored(&mut self, _: Mark) {}
}
/// The session holder: it starts every program that does something, and keeps it when the core ends. With sessions that aren't
/// kept, something in the core's own program is one, by the same rules: it has a new `Instance` each time.
pub trait Holder {
    /// One frame of `deckhand_holder_wire` for it. They arrive in the order of these calls, each after the marks that
    /// `Process::stored` was given before. It is always taken, and never waits: without a link it is lost, and it can be lost
    /// with one. What a frame says can be a secret: it is in no log.
    fn tell_holder(&mut self, frame: Vec<u8>);
    /// Whether there is a link, and little enough waits on it for something large: a start, or input. If not, it is told
    /// later: `FromHolder::Attached` or `Room` comes.
    fn has_room(&self) -> bool;
    /// Whether this runtime edge can execute holder lifecycle control actions (`holder.recover`, `holder.replace`).
    fn has_control(&self) -> bool {
        false
    }
    /// Ask the runtime holder link to execute a lifecycle control action. Returns `true` when accepted.
    fn control_holder(&mut self, _action: HolderControl) -> bool {
        false
    }
}
/// Eyes on the user's folders.
pub trait Watch {
    /// These folders, and no others: what comes, goes or changes right in them is an [`Event::OnDisk`], which comes soon and not for each
    /// change. So does one for each folder that wasn't watched before, once it is: whoever has looked there before that looks again. A folder
    /// that can't be watched is no error; nothing is heard of it. It never waits.
    fn watches(&mut self, folders: &BTreeSet<Place>);
}
pub trait Log {
    /// One line for the core's log. No secrets, no texts of the user's.
    fn note(&mut self, line: &str);
    /// One line for `commands.log`: an event, as whoever is here hears of it.
    fn happened(&mut self, line: &[u8]);
    /// Something that does more than look is about to leave: from a unit of this request, or of nobody's. The store knows of
    /// the request by then, though it can be over: what began beside it is nobody's. Whoever makes up a world for the core can
    /// look.
    fn leaves(&mut self, _: Effect, _: Option<RequestId>) {}
}
pub trait Io: Clock + Chance + Storage + MessageBus + Process + Holder + Watch + Log {}
impl<T: Clock + Chance + Storage + MessageBus + Process + Holder + Watch + Log> Io for T {}

/// How much something does, and so what the store has to know before it starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Effect {
    /// Nothing.
    Looks,
    /// It does something, and doing it twice harms nobody: a file is written. The store knows before it starts, so that
    /// nobody is told that nothing was done. Its file waits for the drive by itself.
    Writes,
    /// It must not be done twice: a prompt, a click in a page, a program. The store has it *on the drive* before it starts,
    /// so that not even a power cut makes the core forget.
    Acts,
}

/// Workers of one kind. Each kind has places of its own, so that slow ones never stand in the way of the others.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[repr(u8)]
pub enum Pool {
    /// Files and folders, and what is read from them.
    Files,
    Git,
    Network,
    /// Programs that run for the user, a job or a plugin.
    Programs,
    /// Searching and indexing.
    Index,
    /// The copies of unsaved text. Nothing slow may stand in their way, and nothing that isn't about them is done here.
    Copies,
}
impl Pool {
    pub const ALL: [Self; 6] = [Self::Files, Self::Git, Self::Network, Self::Programs, Self::Index, Self::Copies];
}

/// Slow work, done on a thread of its own: it has the files and programs, and never the model.
pub trait Work: Debug + PartialEq + Send + 'static {
    type Made: Send + 'static;
    const POOL: Pool;
    const EFFECT: Effect;
    /// How long it may run before it is cancelled.
    const AT_MOST: Duration;
    fn work(self, outside: &mut dyn Outside) -> Result<Self::Made, Refusal>;
}
/// A plugin host belongs to this core, not the holder. Its only writer is dropped with the last handle.
/// The worker sends settings only after the core has bound its credential to this exact process.
#[derive(Clone)]
pub struct PluginHost {
    pub process: ProcessId,
    input: Arc<std::sync::Mutex<dyn std::io::Write + Send>>,
}
impl PluginHost {
    pub fn new(process: ProcessId, input: Arc<std::sync::Mutex<dyn std::io::Write + Send>>) -> Self {
        Self { process, input }
    }
    pub fn configure(&self, bytes: &[u8]) -> Result<(), Refusal> {
        self.input.lock().expect("one writer").write_all(bytes).map_err(|_| Refusal::new(deckhand_protocol::error::ErrorCode::ProgramFailed, "The plugin host did not take its settings."))
    }
}
impl PartialEq for PluginHost {
    fn eq(&self, other: &Self) -> bool {
        self.process == other.process
    }
}
impl Debug for PluginHost {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.process.fmt(f)
    }
}

/// What a worker may use. A lane that needs something else of the world adds it here, so that the simulator can be it.
pub trait Outside {
    /// The user's files and folders.
    fn files(&mut self) -> &mut dyn Files;
    /// Puts a file of our own there, in place of the one before: that one stays if this fails. Nobody but the user can read it, and the folder
    /// is made. It doesn't wait for the drive: only for what is worth nothing after a power cut.
    fn puts_own(&mut self, at: &Place, bytes: &[u8]) -> Result<(), Refusal>;
    /// Changes the list of the user's Antigravity accounts, which Pi's extension changes, too: under the lock that both take, so `change`
    /// is given what is there by then, and nothing that somebody else wrote is lost. It says whether there is anything to write. An error:
    /// nothing was. `busy`: the other one is at it, and `change` wasn't asked.
    fn accounts(&mut self, file: &Place, change: &mut dyn FnMut(&mut Map<String, Value>) -> bool) -> Result<(), Refusal>;
    /// The memory's databases. An error if they can't be opened. Only work in `Pool::Index`, which does one thing at a time, may ask for
    /// them: any other is a mistake of ours, and ends here.
    fn index(&mut self) -> Result<&mut Index, Refusal>;
    /// Runs a program that only looks, to its end. It leads a session of its own, without a terminal, and all of its process group is
    /// killed when it has ended, or when the job should end before that: nothing of it stays. Of each of its outputs the first 4 MiB
    /// count, and the rest is read and thrown away: `Looked::cut` says so.
    fn look(&mut self, look: &Look) -> Result<Looked, Refusal>;
    /// Runs a program that changes something and then ends, like a skill's own check: where, with what and for how long at most it was
    /// told. In a group of its own, as with `look`, which is ended at its end, however that comes. An error: it never began. All else
    /// is what became of it, and what it said last.
    fn run(&mut self, run: &Run) -> Result<Ran, Refusal>;
    /// Like `run`, with stdin and independent limits on stdout and stderr.
    fn capture(&mut self, run: &Run, input: &[u8], most: usize) -> Result<deckhand_files::program::Captured, Refusal>;
    /// Starts only Deckhand's own worker host, with no settings yet.
    fn plugin_host(&mut self) -> Result<PluginHost, Refusal>;
    /// The user's git, for so long from now on, in all.
    fn git(&mut self, git: &UsersGit, within: Duration) -> Box<dyn Git>;
    /// Ends this program and all of its process group: it is asked first, and what is there after 5 s is killed. Is this very
    /// one not there any more, nothing is done: its number, and its group's, may be anybody's. `Ok`: it is surely gone, whoever
    /// ended it. An error: something is left of it, **or nobody can tell**. The core doesn't look itself, and asks again later.
    fn end(&mut self, program: ProcessId) -> Result<(), Refusal>;
    /// Every process that lives, in one look. An error: one of them can't be looked at at all, so nobody knows whose it is.
    fn processes(&mut self) -> Result<Vec<Lives>, Refusal>;
    /// Probes `127.0.0.1:port` (falling back to `[::1]:port`) for TCP reachability within `timeout`.
    fn tcp_probe(&mut self, port: u16, timeout: Duration) -> bool;
    /// Checks whether a local TCP `port` is currently held by a listening process (reported, never reclaimed).
    fn port_owner(&mut self, port: u16) -> PortBusy;
    /// Checks whether any declared `port` is currently listened on by a process belonging to this service
    /// (its own process group or a proven inheritor of both locks), never an unrelated program.
    fn service_port_held(&mut self, lock: &Place, leader: Option<ProcessId>, receipt: &ServiceReceipt, ports: &[u16]) -> bool;
    /// Inspects a service's `run.lock` and recorded leader without sending any signal.
    fn service_inspect(&mut self, lock: &Place, leader: Option<ProcessId>) -> Result<ServiceProcess, Refusal>;
    /// Creates a fresh, private launch gate. Never reopens an existing attempt for another start.
    fn service_attempt(&mut self, directory: &Place, attempt: u64) -> Result<deckhand_holder_wire::launch::Attempt, Refusal>;
    /// Removes a pristine preflight only when its start was never submitted.
    fn discard_service_attempt(&mut self, attempt: &deckhand_holder_wire::launch::Attempt) -> Result<(), Refusal>;
    /// Verifies the committed launch gate before any generation-bound inspection, signal or retirement.
    fn service_control(&mut self, lock: &Place, leader: Option<ProcessId>, receipt: &ServiceReceipt, action: ServiceControl) -> Result<ServiceProcess, Refusal>;
    /// When the day began that this moment is in, where the user is. (Their time zone can change, and a day can have 23 hours or 25.)
    fn midnight(&self, at: Wall) -> Wall;
    /// Whether it should end: ask often.
    fn cancelled(&self) -> bool;
}
/// Any `Work`.
pub trait Job: Debug + Send {
    fn run(self: Box<Self>, outside: &mut dyn Outside) -> Result<Box<dyn Any + Send>, Refusal>;
    fn as_any(&self) -> &dyn Any;
    /// Whether it is the same work.
    fn is(&self, other: &dyn Job) -> bool;
}
impl<W: Work> Job for W {
    fn run(self: Box<Self>, outside: &mut dyn Outside) -> Result<Box<dyn Any + Send>, Refusal> {
        (*self).work(outside).map(|made| Box::new(made) as Box<dyn Any + Send>)
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn is(&self, other: &dyn Job) -> bool {
        other.as_any().downcast_ref() == Some(self)
    }
}

/// Puts a text into a file of the user's, which other programs write, too. It replaces only what it names, so that
/// nothing they wrote is lost. What became of it comes back, and whoever has the text decides what that means.
#[derive(Clone, PartialEq)]
pub struct Save {
    pub to: Place,
    pub text: Arc<[u8]>,
    /// What the text began from. That nothing was there has to be said, too.
    pub instead_of: OnDisk,
    /// Only in this very folder: whoever has looked at a file says in which one that was (`Files::at` of its folder). One on the way can have
    /// become a link since, and then the place leads to somebody else's file. `None`: wherever it leads.
    pub within: Option<files::Id>,
}
impl Work for Save {
    type Made = Saved;
    const POOL: Pool = Pool::Files;
    const EFFECT: Effect = Effect::Writes;
    const AT_MOST: Duration = Duration::from_secs(30);
    fn work(self, outside: &mut dyn Outside) -> Result<Saved, Refusal> {
        Ok(outside.files().save(&self))
    }
}
/// (Without the text: this ends in logs.)
impl Debug for Save {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Save({:?})", self.to)
    }
}
