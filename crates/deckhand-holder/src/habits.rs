//! The holder's own limits and times, each with what happens at it. What both ends of a link must agree on is in
//! `deckhand_holder_wire::limits`.

use std::time::Duration;

use deckhand_holder_wire::Versions;
use deckhand_holder_wire::limits::{ERRORS_HELD_MAX, INPUT_HELD_MAX, OUTPUT_HELD_MAX, WIRE};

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
}

impl Default for Bounds {
    fn default() -> Self {
        Self { wire: WIRE, output: OUTPUT_HELD_MAX, errors: ERRORS_HELD_MAX, input: INPUT_HELD_MAX, queue: 256 << 10 }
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
/// A program that doesn't run by then is killed, and its start has failed.
pub(crate) const START_WAIT: Duration = Duration::from_secs(10);
/// A released terminal that still runs so long after it was hung up is killed. After an upgrade the next holder waits for
/// all of it once more.
pub(crate) const HANG_UP_WAIT: Duration = Duration::from_secs(5);

// ---- the end

/// Nobody is connected, nothing is kept and no core is awaited for so long: the holder ends.
pub(crate) const IDLE_WAIT: Duration = Duration::from_secs(10);
/// When everything is to end: how long the children have to end by themselves. Then they are killed. This and the next one
/// count from when each begins, so a holder that is turned late ends that much later.
pub(crate) const END_WAIT: Duration = Duration::from_secs(1);
/// And how long it then waits for the system to say that they are gone. One that is stuck in the system is left.
pub(crate) const REAP_WAIT: Duration = Duration::from_secs(1);

// ---- the watch over the core

/// A core that stayed attached so long is well, and the count of failures starts over.
pub(crate) const HEALTHY: Duration = Duration::from_secs(60);
/// A core that was started, or a successor that was named, has failed if it isn't attached by then.
pub(crate) const CORE_WAIT: Duration = Duration::from_secs(20);
/// So many failures in a row, and no more are started. The waits before the others are 1, 2, 4, 8 and 16 seconds.
pub(crate) const FAILURES_MAX: u32 = 6;
