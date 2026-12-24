//! What the core needs of the world. `deckhand-serve` is the real one, the simulator and the tests are others.

use std::{any::Any, fmt::Debug, path::Path};

use deckhand_holder_wire::Moment;
use deckhand_protocol::{error::Refusal, text::Wall};

use crate::model::rows::Change;

/// Which link. Never used again.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct LinkId(pub u64);

/// A worker's place, and which job is in it: a result of an earlier one isn't this one's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Slot {
    pub at: usize,
    pub generation: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Now {
    pub mono: Moment,
    pub wall: Wall,
}

/// What the core is told. Each is one turn.
pub enum Event {
    /// Bytes of a client: its hello first, then its messages.
    Said {
        link: LinkId,
        bytes: Vec<u8>,
    },
    Closed {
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
    /// Through a power cut, too: it waits for the drive.
    PowerCut,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Sent {
    Yes,
    /// There is no room, or it is closed.
    No,
}

pub trait Clock {
    fn now(&self) -> Now;
}
pub trait Storage {
    /// All of it or nothing.
    fn commit(&mut self, changes: &[Change], lasts: Lasts) -> Result<(), Refusal>;
    fn save(&mut self, path: &Path, text: &[u8]) -> Result<(), Refusal>;
}
/// None of these waits.
pub trait MessageBus {
    fn send(&mut self, to: LinkId, message: Vec<u8>) -> Sent;
    fn send_view(&mut self, to: LinkId, delta: Vec<u8>) -> Sent;
    /// `full` takes the place of the first view that still waits, and the others go.
    fn replace_views(&mut self, to: LinkId, full: Vec<u8>) -> Sent;
    /// Its `Closed` comes as an event.
    fn drop_link(&mut self, link: LinkId);
}
pub trait Process {
    fn start(&mut self, slot: Slot, job: Box<dyn Job>);
    fn cancel(&mut self, slot: Slot);
}
pub trait Io: Clock + Storage + MessageBus + Process {}
impl<T: Clock + Storage + MessageBus + Process> Io for T {}

/// Slow work, done on a thread of its own: it has the files and programs, and never the model.
pub trait Work: Debug + Send + 'static {
    type Made: Send + 'static;
    fn work(self, outside: &mut dyn Outside) -> Result<Self::Made, Refusal>;
}
/// What a worker may use.
pub trait Outside {
    fn read(&mut self, path: &Path, most: usize) -> Result<Vec<u8>, Refusal>;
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
