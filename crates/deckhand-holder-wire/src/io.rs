//! What the holder's logic needs of the world. The holder is written against these traits only, so the same logic
//! runs on a real system and in a simulator that is the world: one thread, no sleeping, every order of events.
//!
//! **Nothing here waits,** but for three calls that have a program checked first, each with a limit:
//! [`Machine::upgrade`] (`limits::DRY_RUN_WAIT`), [`Machine::start_core`] and [`Links::is_window`] (`limits::CHECK_WAIT`).
//! Meanwhile nobody is heard or answered, and a child waits only if its buffer or its pipe is full. The holder looks at
//! everything once more before it holds a time that ran out against anybody.
//!
//! **A call that has had an effect returns.** What was written, started or signalled can't be taken back, so a call never
//! panics after it: whoever caught that would do it again.
//!
//! The holder is turned from outside:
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
    /// There is something, but it can't be laid to the process that was let in. It is thrown away, and the link has ended.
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
    /// Never more than `into`, and what came with it is added to `along`.
    ///
    /// Only what the process that was let in has surely written is heard; anything else is [`Read::Stranger`]. On Linux the
    /// system names the writer of every byte, also of one that is gone. On macOS it names nobody once that process is
    /// gone, so **what a process left unread when it ended doesn't count there.** Nothing is lost by that: the next core
    /// says again what the offsets and records show to be missing. But a core has to wait for `BYE` before it ends, or
    /// its goodbye may be taken for a crash.
    fn read_link(&mut self, link: LinkId, into: &mut [u8], along: &mut Vec<Self::Descriptor>) -> Read;
    fn write_link(&mut self, link: LinkId, bytes: &[u8]) -> Write;
    fn close_link(&mut self, link: LinkId);
    /// Whether the other end is Deckhand's window, by its code. Asked before a window's wish is heard. It may wait, for
    /// `limits::CHECK_WAIT`; in doubt it isn't.
    fn is_window(&mut self, link: LinkId) -> bool;
    /// Holds on to what came with a `KEEP_LOCK`, instead of any other. `false`: it is no regular file, so it can't be a lock.
    /// It is closed, and the one that was held stays.
    fn keep_lock(&mut self, lock: Self::Descriptor) -> bool;
    fn has_lock(&self) -> bool;
    /// Writes bytes with a copy of the lock at the first one. The caller begins a frame there.
    fn write_link_with_lock(&mut self, link: LinkId, bytes: &[u8]) -> Write;
    /// Nobody can connect any more, and the socket's file is gone.
    fn stop_listening(&mut self);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Started {
    /// Nobody knows yet. Also after it was killed for taking too long, as long as nothing has come of that.
    Waiting,
    /// The program runs, or did. Said in doubt too, when it can't be proved that it never ran: then `ended` tells how
    /// that went.
    Running(Program),
    /// **It is certain that the program never ran,** and nothing of it is left: it was reaped, all of its descriptors are
    /// closed and its name is forgotten. Nothing more is asked about it. If the holder had killed it for taking too long,
    /// it says that this was the reason, whatever `step` is.
    Failed { step: Step, errno: i32 },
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
    /// How the start went. One that ran and has ended meanwhile is still `Running` here, and `ended` names it. Asked once
    /// more before one that takes too long is killed, so what is known by then counts.
    fn started(&mut self, key: ChildKey) -> Started;

    fn write_input(&mut self, key: ChildKey, bytes: &[u8]) -> Write;
    /// The child reads the end. Asked once: after the last byte, or when nobody reads there any more. Never asked of a
    /// terminal, whose input has no such end.
    fn close_input(&mut self, key: ChildKey);
    /// When `ended` has named a terminal's child, the holder reads on at once until it finds `Nothing` or `End`, and takes
    /// that for the end of its output: a read that finds nothing has seen everything that the child wrote. Somebody else
    /// who writes there without an end is cut off after `limits::TERMINAL_LAST_MAX`. Nothing is read after that.
    fn read_output(&mut self, key: ChildKey, into: &mut [u8]) -> Read;
    fn read_errors(&mut self, key: ChildKey, into: &mut [u8]) -> Read;
    /// How many bytes wait in a stdio child's output pipe. Asked once, right after it was reaped: up to there the output
    /// is its own, and nothing after it is read. Never asked of a terminal: of 12,288 bytes in one, Linux counts 4,095.
    fn output_waiting(&mut self, key: ChildKey) -> usize;

    fn resize(&mut self, key: ChildKey, size: Size);
    /// `started`: what it was started as, which the holder keeps, through upgrades too. It is compared with what runs now.
    fn front(&mut self, key: ChildKey, started: Program) -> Front;
    /// Reaches only a process that is still this child's, never one that got its number since. Its parent is sure of that
    /// until `reap`. For an adopted one, Linux has the pidfd; on macOS its start time is compared just before, and no more is
    /// possible. When `ended` has named it, `Whom::Group` is what it left in its group. An adopted one is reaped by somebody
    /// else, maybe before that: but the system gives the number of a group to no process as long as somebody is in it, so
    /// nothing is sent if another process has it. `false`: this system has no such signal.
    fn signal(&mut self, key: ChildKey, signal: u8, whom: Whom) -> bool;
    /// The next child whose first process has ended. Only one that `started` calls `Running`, and `reap` follows at once.
    /// `None`: no more just now. In doubt it still runs.
    fn ended(&mut self) -> Option<ChildKey>;
    /// How it ended. All that it wrote can be read by then, and its number may be anybody's from now on: no signal is for it
    /// any more.
    fn reap(&mut self, key: ChildKey) -> Exit;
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
    /// Whether there is another core that the user can go back to.
    fn has_previous_core(&self) -> bool;
    /// Starts a core, checked first: the current one, or this program if none is installed. Not as a child. `Err`: it wasn't started, and why. It may wait, for `limits::CHECK_WAIT`.
    fn start_core(&mut self, program: &str) -> Result<(), String>;
    /// Replaces this holder with another program, which goes on with `state`. `core`: what the core speaks. It may wait: the
    /// check of the file and the dry run have `limits::DRY_RUN_WAIT` together.
    fn upgrade(&mut self, program: &str, core: Versions, state: &State) -> Upgraded;
    /// One line for the holder's log.
    fn log(&mut self, line: std::fmt::Arguments<'_>);
}
