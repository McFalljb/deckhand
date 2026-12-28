//! What the core, the holder and the CLI need of the system. Each part takes what it works on and keeps nothing for the
//! whole process: no globals and no threads.
//!
//! - [`poll`] - waits for many descriptors at once.
//! - [`wake`] - ends that wait from another thread.
//! - [`sock`] - Unix sockets, and descriptors sent over them.
//! - [`framed`] - whole messages from a socket's bytes, and a bounded queue the other way.
//! - [`pty`] - terminals.
//! - [`process`] - forking safely, noticing ends, and who a process is.
//! - [`start`] - a program that goes on by itself.
//! - [`fd`] - which descriptors a started program gets.
//! - [`lock`] - that there is only one of something.
//! - [`places`] - where Deckhand's folders are, and which installed core is meant.
//! - [`log`] - lines at the end of a file, which never grows too long.
//! - [`machine`] - the time that all programs share, which start of the machine this is, and chance.
//!
//! **Nothing but [`poll::wait`] waits** (and [`sock::is_answered`] on macOS, for a moment). Sockets and terminals made here don't block, and an operation that can't go on
//! now says `WouldBlock`.
//!
//! **Every descriptor made or received here is closed when another program is started,** so no child gets one by
//! accident. Linux does it in the same step. macOS can't for most, so there a second thread that starts a program at
//! that very moment could hand one on: a program with threads makes and receives its descriptors first.

#[cfg(unix)]
pub mod fd;
#[cfg(unix)]
pub mod framed;
#[cfg(unix)]
pub mod lock;
#[cfg(unix)]
pub mod log;
#[cfg(unix)]
pub mod machine;
#[cfg(unix)]
pub mod places;
#[cfg(unix)]
pub mod poll;
#[cfg(unix)]
pub mod process;
#[cfg(unix)]
pub mod pty;
#[cfg(unix)]
pub mod receipt;
#[cfg(unix)]
pub mod sock;
#[cfg(unix)]
pub mod start;
#[cfg(unix)]
pub mod wake;
