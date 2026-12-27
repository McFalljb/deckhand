//! The holder's own limits and times, each with what happens at it. What both ends of a link must agree on is in
//! `deckhand_holder_wire::limits`.

use std::collections::BTreeMap;
use std::time::Duration;

use deckhand_holder_wire::Versions;
use deckhand_holder_wire::limits::{DRY_RUN_WAIT, ERRORS_HELD_MAX, HANDOFF_WAIT, INPUT_HELD_MAX, OUTPUT_HELD_MAX, SILENCE_MAX, WIRE};
use deckhand_os::lock::OTHER_ENDS;

/// What a holder can be given smaller, or a version of its own: a simulator reaches a full buffer in a few steps then,
/// and has holders of different ages. A real one has the [`Default`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Bounds {
    pub wire: Versions,
    /// See `limits::OUTPUT_HELD_MAX`, and the same for the next two.
    pub output: usize,
    pub errors: usize,
    pub input: usize,
    /// Bytes that wait to be written to a link. From here on it gets no more of its children's news, and what it says is
    /// not read. One piece of a child's streams and one answer may still go over it, and so may the list of the children.
    pub queue: usize,
    pub waits: Waits,
}

impl Default for Bounds {
    fn default() -> Self {
        Self { wire: WIRE, output: OUTPUT_HELD_MAX, errors: ERRORS_HELD_MAX, input: INPUT_HELD_MAX, queue: 256 << 10, waits: Waits::default() }
    }
}

/// How long it waits, for what. A test that runs the real program has less time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Waits {
    /// A program that doesn't run by then is killed, and its start has failed.
    pub start: Duration,
    /// A released terminal that still runs so long after it was hung up is killed.
    pub hang_up: Duration,
    /// Nobody is connected, nothing is kept and no core is awaited for so long: the holder ends.
    pub idle: Duration,
    /// When everything is to end: how long the children have to end by themselves. Then they are killed. This and the next one
    /// count from when each begins, so a holder that is turned late ends that much later.
    pub end: Duration,
    /// And how long it then waits for the system to say that they are gone. One that is stuck in the system is left.
    pub reap: Duration,
    /// After the first failure of a core the next one is started so much later. After each further one it is twice as long.
    pub again: Duration,
    /// A core that was started, or a successor that was named, has failed if it isn't attached by then.
    pub core: Duration,
    /// An attached core that says nothing for so long is dropped, as if it had died.
    pub silence: Duration,
    /// To check the program that is to take this one's place, and to try it, both together.
    pub dry_run: Duration,
    /// For each step in which one program hands everything to the next one.
    pub handoff: Duration,
    /// At its beginning, for the lock of another one that may just be ending.
    pub other: Duration,
}

impl Default for Waits {
    fn default() -> Self {
        let seconds = Duration::from_secs;
        Self {
            start: seconds(10),
            hang_up: seconds(5),
            idle: seconds(10),
            end: seconds(1),
            reap: seconds(1),
            again: seconds(1),
            core: seconds(20),
            silence: SILENCE_MAX,
            dry_run: DRY_RUN_WAIT,
            handoff: HANDOFF_WAIT,
            other: OTHER_ENDS,
        }
    }
}
impl Waits {
    /// The same, but for those that have these names, in milliseconds.
    pub fn but(mut self, others: &BTreeMap<String, u64>) -> Self {
        for (name, ms) in others {
            let wait = match name.as_str() {
                "start" => &mut self.start,
                "hang_up" => &mut self.hang_up,
                "idle" => &mut self.idle,
                "end" => &mut self.end,
                "reap" => &mut self.reap,
                "again" => &mut self.again,
                "core" => &mut self.core,
                "silence" => &mut self.silence,
                "dry_run" => &mut self.dry_run,
                "other" => &mut self.other,
                "handoff" => &mut self.handoff,
                _ => panic!("nothing is waited for by the name {name}"),
            };
            *wait = Duration::from_millis(*ms);
        }
        self
    }
}

// ---- links

/// Links that aren't a core's: those that haven't said who they are, and those that are over and wait to be closed. Who
/// comes then waits at the door until one of them is gone, and nobody is refused for it.
pub(crate) const OTHER_LINKS_MAX: usize = 8;
/// How many are looked at in one turn who come to the door.
pub(crate) const KNOCKS_PER_TURN: usize = 32;
/// No descriptor is left for a new link: the door is left alone for so long.
pub(crate) const DOOR_PAUSE: Duration = Duration::from_millis(100);
/// How much of one link is heard in a turn. Then the children have theirs, and the other links.
pub(crate) const HEARD_PER_TURN: usize = 256 << 10;
pub(crate) const FRAMES_PER_TURN: usize = 64;
/// After the last word on a link, how long the other end has to read it and close. On macOS nobody can check any more who
/// wrote something once the writer has closed, so the holder doesn't close first.
pub(crate) const LEAVE_WAIT: Duration = Duration::from_secs(5);

// ---- children

/// The most that is read of one stream at a time, and written to one.
pub(crate) const READ_MAX: usize = 64 << 10;
pub(crate) const WRITE_MAX: usize = 64 << 10;
/// The most of each of its streams that a child's turn on the link sends. So 200 children that print without an end put
/// about 3 MiB before what another one has to say, and not 13.
pub(crate) const TURN_MAX: usize = 16 << 10;
/// Memory a stream keeps for its next bytes when it is empty.
pub(crate) const KEPT_EMPTY: usize = 64 << 10;

// ---- the watch over the core

/// A core that stayed attached so long is well, and the count of failures starts over.
pub(crate) const HEALTHY: Duration = Duration::from_secs(60);
/// So many failures in a row, and no more are started. The waits before the others are 1, 2, 4, 8 and 16 seconds ([`Waits::again`]).
pub(crate) const FAILURES_MAX: u32 = 6;
