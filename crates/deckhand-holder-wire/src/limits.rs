//! Every bound of the holder's wire and of the state it hands over, with what happens at the bound.
//! The holder's own habits, such as when it ends by itself, are its own (`deckhand-holder`).

use std::time::Duration;

use crate::Versions;

/// The wire this build speaks. Both ends speak the lower of their newest versions.
pub const WIRE: Versions = Versions { oldest: 1, newest: 1 };

// ---- one frame. Longer: the link ends, because nothing after it can be found

/// `length u32, type u8, key u64, number u64`, little-endian.
pub const HEADER_BYTES: usize = 21;
/// The most bytes any message has after its header.
pub const DATA_MAX: usize = 1 << 20;
/// The same for the four frozen messages, so a stranger's first frame costs next to nothing.
pub const GREETING_MAX: usize = 4 << 10;
/// One piece of a child's input or output. Small, so that children take turns on a link.
pub const PIECE_MAX: usize = 64 << 10;

// ---- one message. Beyond: that message is refused, and the link goes on

/// The core's mark of its store.
pub const MARK_MAX: usize = 64;
/// Why something was refused, and other sentences for people. Longer ones are cut.
pub const TEXT_MAX: usize = 1 << 10;
/// A path to a program or a folder.
pub const PATH_BYTES_MAX: usize = 4 << 10;
/// What the core calls a child, for its own use.
pub const LABEL_MAX: usize = 256;
/// Everything the holder says about one child, or about itself.
pub const RECORD_MAX: usize = 16 << 10;
/// No stream is longer, so no sum of an offset and a length overflows.
pub const OFFSET_MAX: u64 = 1 << 62;
/// Where `length` bytes from `offset` on end. `None`: no stream reaches that far.
pub fn end_of(offset: u64, length: usize) -> Option<u64> {
    offset.checked_add(length as u64).filter(|end| *end <= OFFSET_MAX)
}
/// A signal's number on either system. The holder refuses one its own system lacks.
pub const SIGNAL_MAX: u64 = 64;
/// A terminal's size.
pub const COLUMNS_MAX: u16 = 2000;
pub const ROWS_MAX: u16 = 1000;

// ---- children. No room: the start is refused. The reason is descriptors: macOS gives a process 10,240 at most

pub const TERMINALS_MAX: usize = 4096;
pub const SERVICES_MAX: usize = 1024;
pub const STDIO_MAX: usize = 1024;
/// Every descriptor a handoff can carry: the listener, the lock, one for a terminal, three for a stdio child.
pub const DESCRIPTORS_MAX: usize = 2 + TERMINALS_MAX + 3 * STDIO_MAX;
const _: () = assert!(DESCRIPTORS_MAX < 10_240 - 1024, "the holder needs some for links and starts");

// ---- one child's buffers

/// Output that is kept: for a stdio child until the core confirms it (then its pipe fills, and it waits), for a
/// terminal the last bytes it wrote.
pub const OUTPUT_HELD_MAX: usize = 1 << 20;
/// A stdio child's error output that is kept. More pushes the oldest out.
pub const ERRORS_HELD_MAX: usize = 64 << 10;
/// Input that was accepted and isn't written yet. More is refused; the core sends it again later.
pub const INPUT_HELD_MAX: usize = 8 << 20;

/// How much is still read of a terminal whose program has ended. No system holds so much in one (Linux 12 KiB), so more is
/// somebody else's. Of the last output, this much may be kept beyond [`OUTPUT_HELD_MAX`].
pub const TERMINAL_LAST_MAX: usize = 64 << 10;

// ---- the handoff state. Larger: the upgrade is refused, and the old holder goes on

pub const STATE_HEAD_MAX: usize = 16 << 20;
pub const STATE_MAX: usize = 4 << 30;

// ---- time. What both ends must agree on

/// A link that hasn't said `HELLO` by then is closed.
pub const HELLO_WAIT: Duration = Duration::from_secs(5);
/// How much, and how long, `HELLO` still reads from the older link that was attached. Others are closed unread. A dead core left no more than a socket
/// holds, far less than this. What is cut off was never accepted, so the next core sends it again.
pub const DRAIN_BYTES_MAX: usize = 4 << 20;
pub const DRAIN_WAIT: Duration = Duration::from_secs(1);
/// How long a core waits for `WELCOME`, and after it for the end of the list. Then the holder counts as away.
pub const WELCOME_WAIT: Duration = Duration::from_secs(12);
pub const LIST_WAIT: Duration = Duration::from_secs(10);
/// The holder's limit for checking the new program's file and trying it, both together, before it replaces itself.
pub const DRY_RUN_WAIT: Duration = Duration::from_secs(5);
/// The same for checking who a window is, or a core before it is started. The holder hears and answers nobody meanwhile, in
/// a dry run neither, so the waits of a core are longer than these together.
pub const CHECK_WAIT: Duration = Duration::from_secs(2);
/// Before that, how long it goes on sending what is queued for the core. If some of it still waits then, the upgrade is
/// refused.
pub const FLUSH_WAIT: Duration = Duration::from_secs(3);
/// How long a core that asked for an upgrade waits, before it attaches again.
pub const UPGRADE_WAIT: Duration = Duration::from_secs(12);
const _: () = assert!(UPGRADE_WAIT.as_secs() > CHECK_WAIT.as_secs() + FLUSH_WAIT.as_secs() + DRY_RUN_WAIT.as_secs());
const _: () = assert!(WELCOME_WAIT.as_secs() > CHECK_WAIT.as_secs() + DRAIN_WAIT.as_secs() + FLUSH_WAIT.as_secs() + DRY_RUN_WAIT.as_secs());
/// The core says `PING` this often. A core that is silent for `SILENCE_MAX` is dropped, as if it had died.
pub const PING_EVERY: Duration = Duration::from_secs(5);
pub const SILENCE_MAX: Duration = Duration::from_secs(30);
/// How long the holder is kept for a successor that was named.
pub const SUCCESSOR_WAIT: Duration = Duration::from_secs(60);
/// Each step of a handoff to the next image.
pub const HANDOFF_WAIT: Duration = Duration::from_secs(10);
