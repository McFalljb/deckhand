//! What the core needs of the world. `deckhand-serve` is the real one; `testing` and the simulator are others.

use std::{any::Any, fmt::Debug, sync::Arc};

use deckhand_holder_wire::Moment;
use deckhand_protocol::{
    error::Refusal,
    frame::Channel,
    id::{DeviceId, MachineId, RequestId, StoreEpoch},
    text::Wall,
};

use crate::model::{place::Place, rows::Change};

/// Which link. Never used again.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct LinkId(pub u64);

/// A program that runs, and not a later one with the same number.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
pub struct ProcessId {
    pub pid: u32,
    /// As the system tells it.
    pub started: u64,
}

/// Who is at the other end of a link, as far as the edge has proved it. Nothing here is what they say themselves.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Peer {
    /// A program of this user. `line`: it, the one that started it, and so on. `ours`: signed as Deckhand, and started by
    /// neither the core nor the holder.
    Program { line: Vec<ProcessId>, ours: bool },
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
    /// It is gone, whoever ended it.
    Closed {
        link: LinkId,
    },
    /// The link has room for the views that `MessageBus::view` had none for.
    Room {
        link: LinkId,
    },
    /// The end of a job. It always comes, after a `cancel` too.
    Done {
        slot: Slot,
        made: Result<Box<dyn Any + Send>, Refusal>,
    },
    /// It is `next_deadline`.
    Deadline,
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
    /// Every row, as `commit` was given it.
    pub rows: Vec<Stored>,
    /// Commits can be missing at its end: the machine was started anew since the last one, or the store was put back.
    pub may_lack: bool,
}

/// Which state of the store something is about. It goes up with every commit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Mark {
    pub epoch: StoreEpoch,
    pub revision: u64,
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
    /// All of it or nothing. The store's new revision. `PowerCut` is for this and for every commit before it, and can come
    /// without a change: then the drive only has to have the others.
    fn commit(&mut self, changes: &[Change], lasts: Lasts) -> Result<u64, Refusal>;
    /// Writes a file of the user's whole, and has it survive a power cut.
    fn save(&mut self, to: &Place, text: &[u8]) -> Result<(), Refusal>;
}
/// What goes to clients. None of it waits, and a link's messages arrive in the order of these calls.
pub trait MessageBus {
    fn send(&mut self, to: LinkId, message: Vec<u8>) -> Sent;
    /// The same for a change of the views. Without room, every one that still waits goes too, and the place of the first
    /// is kept: `Event::Room` comes when it is the next to be sent, and the next `view` takes it.
    /// `beside`: what is too large to be in it, on the channel that it names.
    fn view(&mut self, to: LinkId, message: Vec<u8>, beside: Option<(Channel, Arc<[u8]>)>) -> Sent;
    /// What is too large for a message, on a channel that one has named.
    fn stream(&mut self, to: LinkId, channel: Channel, bytes: Arc<[u8]>) -> Sent;
    /// Once what waits is sent, or right away if it doesn't move. Its `Closed` comes as an event.
    fn drop_link(&mut self, link: LinkId);
}
pub trait Process {
    fn start(&mut self, slot: Slot, job: Box<dyn Job>);
    /// Its end still comes, and says what became of it.
    fn cancel(&mut self, slot: Slot);
    /// Whether it still runs, and is the same one. When in doubt, no.
    fn runs(&self, process: ProcessId) -> bool;
    /// For the session holder, after each commit and before anything that follows from it leaves.
    fn stored(&mut self, _: Mark) {}
}
pub trait Log {
    /// One line for the core's log. No secrets, no texts of the user's.
    fn note(&mut self, line: &str);
    /// Something that does more than look is about to leave, for this request or for nobody's. The store knows of it already:
    /// whoever makes up a world for the core can look.
    fn leaves(&mut self, _: Effect, _: Option<RequestId>) {}
}
pub trait Io: Clock + Chance + Storage + MessageBus + Process + Log {}
impl<T: Clock + Chance + Storage + MessageBus + Process + Log> Io for T {}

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
}
impl Pool {
    pub const ALL: [Self; 5] = [Self::Files, Self::Git, Self::Network, Self::Programs, Self::Index];
}

/// Slow work, done on a thread of its own: it has the files and programs, and never the model.
pub trait Work: Debug + Send + 'static {
    type Made: Send + 'static;
    const POOL: Pool;
    const EFFECT: Effect;
    /// How long it may run before it is cancelled.
    const AT_MOST: std::time::Duration;
    fn work(self, outside: &mut dyn Outside) -> Result<Self::Made, Refusal>;
}
/// What a worker may use. A lane that needs something else of the world adds it here, so that the simulator can be it.
pub trait Outside {
    fn read(&mut self, from: &Place, most: usize) -> Result<Vec<u8>, Refusal>;
    /// Whether it should end: ask often.
    fn cancelled(&self) -> bool;
}
/// Any `Work`.
pub trait Job: Debug + Send {
    fn run(self: Box<Self>, outside: &mut dyn Outside) -> Result<Box<dyn Any + Send>, Refusal>;
}
impl<W: Work> Job for W {
    fn run(self: Box<Self>, outside: &mut dyn Outside) -> Result<Box<dyn Any + Send>, Refusal> {
        (*self).work(outside).map(|made| Box::new(made) as Box<dyn Any + Send>)
    }
}
