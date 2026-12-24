//! A stand-in for a game engine in an app tab (`docs/ENGINE-BRIDGE.md`), for tests only. It says hello to the core as the
//! tab's program, answers what an engine is asked, and draws a small world in which a square moves. Its flags make it
//! fail the way an engine can. What it is sent and what happens to it goes to its output, where tests look for it.
//!
//! It speaks v2's hello only. Whatever it draws on is a [`Screen`], so its own tests need none.

mod engine;
mod flags;
#[cfg(target_os = "macos")]
mod frames;
mod game;
mod link;

pub use engine::{Open, Screen, Size, Stats, run};
pub use game::Thing;
pub use link::LINE_BYTES_MAX;

/// The window's surfaces, on a system that has them.
#[cfg(target_os = "macos")]
pub const SURFACES: Option<Open> = Some(frames::open);
#[cfg(not(target_os = "macos"))]
pub const SURFACES: Option<Open> = None;

use std::fmt::Display;
use std::io::Write;

/// One line of its output. Whoever read it may be gone: that is no reason to end.
fn say(line: impl Display) {
    let _ = writeln!(std::io::stdout().lock(), "{line}");
}

/// Says why, and ends all of it, from whichever thread.
fn end(code: i32, why: impl Display) -> ! {
    say(why);
    // SAFETY: it ends the process and nothing else. Not `exit`, which first takes down what the system's libraries have
    // built, and another thread may be drawing with them.
    unsafe { libc::_exit(code) }
}
