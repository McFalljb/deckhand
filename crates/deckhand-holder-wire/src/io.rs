//! What the holder's logic needs of the world. The holder is written against these traits only, so the same logic
//! runs on a real system and in a simulator that is the world: one thread, no sleeping, every order of events.
//!
//! **Nothing here waits.** The holder is turned from outside:
//!
//! ```text
//! loop {
//!     holder.interest(&mut wants);                  // what it wants to hear of now, each turn anew
//!     ready = wait(&wants, holder.next_deadline())  // poll(2), or the simulator's choice
//!     holder.turn(&mut io, &ready);
//! }
//! ```
//!
//! **The world owns every descriptor and process,** under the names the holder gave it. The holder never sees one,
//! so it can't leak one. All it ever holds is a descriptor that came over a link, as a value of the world's own
//! ([`Links::Descriptor`]) that is good for one thing, and closed when it is dropped. A name that isn't there (any more) reads as [`Read::End`] and
//! writes as [`Write::Gone`].

use crate::launch::{Launch, Size};
use crate::message::{Fault, Whom};
use crate::record::{Front, Program, Step};
use crate::secret::Secret;
use crate::state::State;
use crate::{ChildKey, Moment, Versions};

/// All of the world a holder needs.
pub trait HolderIo: Clock + Links + Children + Machine {}
impl<T: Clock + Links + Children + Machine> HolderIo for T {}

/// A connection. Numbers rise, and are never used again.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct LinkId(pub u64);

/// Something that can become ready.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Source {
    Listener,
    Link(LinkId),
    /// [`Children::started`] has something to say.
    Start(ChildKey),
    Input(ChildKey),
    Output(ChildKey),
    Errors(ChildKey),
    /// Some child may have ended: [`Children::ended`] says which. Always of interest, and ready again as long as
    /// `ended` has one to name.
    Ends,
}

/// What is wanted of a source, or what it is ready for. A hint: the call may still find [`Read::Nothing`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Readiness {
    pub source: Source,
    pub read: bool,
    pub write: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Read {
    /// At least one.
    Bytes(usize),
    /// Not now.
    Nothing,
    /// Nothing will come any more: closed, or broken.
    End,
    /// The bytes came from another process than the one that was let in. They are thrown away.
    Stranger,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Write {
    /// So many were taken; 0: not now.
    Took(usize),
    /// Nobody reads there any more.
    Gone,
}

pub trait Clock {
    fn now(&self) -> Moment;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Accept {
    Link(LinkId),
    /// Nobody waits any more.
    Nobody,
    /// Somebody who may not talk to this holder (another user, or gone already), with the reason. Closed.
    TurnedAway(&'static str),
    /// No descriptor is left. The listener stays ready, so it is left alone for a moment.
    NoRoom,
}

/// The connections. Who is at the other end is checked in here: at the start, and with every read.
pub trait Links {
    /// Came over a link, and is closed when dropped. It is sent with the first byte of a frame. No read goes past the end
    /// of the frame it is in, so it belongs to that frame (`deckhand_os::framed::Incoming`).
    type Descriptor;
    fn accept(&mut self) -> Accept;
    /// Never more than `into`, and what came with it is added to `along`. What a process sent before it died still counts as its words.
    fn read_link(&mut self, link: LinkId, into: &mut [u8], along: &mut Vec<Self::Descriptor>) -> Read;
    fn write_link(&mut self, link: LinkId, bytes: &[u8]) -> Write;
    fn close_link(&mut self, link: LinkId);
    /// Whether the other end is Deckhand's window, by its code. Asked before a window's wish is heard.
    fn is_window(&mut self, link: LinkId) -> bool;
    /// Holds on to what came with a `KEEP_LOCK`, instead of any other.
    fn keep_lock(&mut self, lock: Self::Descriptor);
    fn has_lock(&self) -> bool;
    /// Writes bytes with a copy of the lock at the first one. The caller begins a frame there.
    fn write_link_with_lock(&mut self, link: LinkId, bytes: &[u8]) -> Write;
    /// Nobody can connect any more, and the socket's file is gone.
    fn stop_listening(&mut self);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Started {
    /// The program doesn't run yet.
    Waiting,
    Running(Program),
    /// It never ran, and nothing of it is left: it was reaped, all of its descriptors are closed and its name is
    /// forgotten. Nothing more is asked about it.
    Failed {
        step: Step,
        errno: i32,
    },
}

/// How a process ended. Neither: it can't be known.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Exit {
    pub code: Option<i32>,
    pub signal: Option<i32>,
}

/// The children, by the key the core gave them.
pub trait Children {
    /// Begins to start it. Never waits for it: a folder on a dead network could take for ever.
    fn start(&mut self, key: ChildKey, launch: &Launch);
    /// How the start went. One that ran and has ended meanwhile is still `Running` here, and `ended` names it.
    fn started(&mut self, key: ChildKey) -> Started;

    fn write_input(&mut self, key: ChildKey, bytes: &[u8]) -> Write;
    /// The child reads the end. Asked once: after the last byte, or when nobody reads there any more. Never asked of a
    /// terminal, whose input has no such end.
    fn close_input(&mut self, key: ChildKey);
    fn read_output(&mut self, key: ChildKey, into: &mut [u8]) -> Read;
    fn read_errors(&mut self, key: ChildKey, into: &mut [u8]) -> Read;
    /// How many bytes of output wait to be read. Asked once, right after `ended` named it: up to there the output is its
    /// own, and nothing after it is read.
    fn output_waiting(&mut self, key: ChildKey) -> usize;

    fn resize(&mut self, key: ChildKey, size: Size);
    /// `started`: what it was started as, which the holder keeps, through upgrades too. It is compared with what runs now.
    fn front(&mut self, key: ChildKey, started: Program) -> Front;
    /// Reaches only a process that is still this child's, never one that got its number since. `false`: this system has
    /// no such signal.
    fn signal(&mut self, key: ChildKey, signal: u8, whom: Whom) -> bool;
    /// The next child whose first process has ended, and how; it is reaped by that. Each is named once, and only when all
    /// that it wrote itself can be read (`output_waiting`): a terminal may pass that on a moment late. `None`: no more
    /// just now. In doubt it still runs.
    fn ended(&mut self) -> Option<(ChildKey, Exit)>;
    /// Closes its input, output and errors. A terminal's programs are hung up by that.
    fn close(&mut self, key: ChildKey);
    /// Forgets it, after it was closed and has ended.
    fn forget(&mut self, key: ChildKey);
}

/// What came of an upgrade.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Upgraded {
    /// The next holder goes on with the state, in this process and with all it had but the links. This one is over and
    /// touches nothing any more. Only a simulator can say so, and goes on with the next one: on a real system this
    /// program is gone by then.
    Replaced,
    /// It didn't happen, and nothing changed.
    Refused(Fault),
}

/// The rest.
pub trait Machine {
    /// Fills it with bytes nobody can guess.
    fn random(&mut self, out: &mut [u8]);
    fn new_secret(&mut self) -> Secret {
        let mut bytes = [0; 32];
        self.random(&mut bytes);
        Secret::take(&mut bytes)
    }
    /// Whether the core before this one is installed.
    fn has_previous_core(&self) -> bool;
    /// Starts a core, checked first: the one that is installed, or the previous one if the user asked for that, or
    /// this program. Not as a child. `Err`: it wasn't started, and why.
    fn start_core(&mut self, program: &str) -> Result<(), String>;
    /// Replaces this holder with another program, which goes on with `state`. `core`: what the core speaks.
    fn upgrade(&mut self, program: &str, core: Versions, state: &State) -> Upgraded;
    /// One line for the holder's log.
    fn log(&mut self, line: std::fmt::Arguments<'_>);
}
