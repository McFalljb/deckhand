//! A stand-in for a game engine in an app tab (`docs/ENGINE-BRIDGE.md`), for tests only. It says hello to the core as the
//! tab's program, answers what an engine is asked, and draws a small world in which a square moves. Its flags make it
//! fail the way an engine can. What it is sent and what happens to it goes to its output, where tests look for it.
//!
//! It speaks the protocol that every app does, whichever core it runs under. Whatever it draws on is a [`Screen`], so its
//! own tests need none.

mod engine;
mod flags;
#[cfg(target_os = "macos")]
mod frames;
mod game;
mod link;

pub use engine::{Open, Screen, Size, Stats, run};
pub use game::Thing;
pub use link::Welcome;

/// The window's surfaces, on a system that has them.
#[cfg(target_os = "macos")]
pub const SURFACES: Option<Open> = Some(frames::open);
#[cfg(not(target_os = "macos"))]
pub const SURFACES: Option<Open> = None;

use std::{
    fmt::Display,
    io::Write,
    sync::{
        LazyLock,
        atomic::{AtomicUsize, Ordering::SeqCst},
        mpsc::{self, Sender},
    },
    thread,
    time::{Duration, Instant},
};

/// What waits for whoever reads its output. What is said while more than this does is left out.
const UNREAD_BYTES_MAX: usize = 4 << 20;
/// How long its last words may take.
const LAST_WORDS: Duration = Duration::from_secs(1);

static UNREAD: AtomicUsize = AtomicUsize::new(0);
/// Its output has a thread of its own. It alone waits when nobody reads, so nothing else in here ever does.
static OUTPUT: LazyLock<Sender<String>> = LazyLock::new(|| {
    let (output, lines) = mpsc::channel::<String>();
    thread::spawn(move || {
        for line in lines {
            // (whoever read it may be gone: that is no reason to end)
            let _ = std::io::stdout().write_all(line.as_bytes());
            UNREAD.fetch_sub(line.len(), SeqCst);
        }
    });
    output
});

/// One line of its output.
pub fn say(line: impl Display) {
    let line = format!("{line}\n");
    if UNREAD.load(SeqCst) <= UNREAD_BYTES_MAX {
        UNREAD.fetch_add(line.len(), SeqCst);
        let _ = OUTPUT.send(line);
    }
}

/// Says it, and waits until it is out, but not for long.
fn say_at_last(why: impl Display) {
    let end = Instant::now() + LAST_WORDS;
    say(why);
    while UNREAD.load(SeqCst) > 0 && Instant::now() < end {
        thread::sleep(Duration::from_millis(1));
    }
}

/// Says why, and ends all of it, from whichever thread.
fn end(code: i32, why: impl Display) -> ! {
    say_at_last(why);
    // SAFETY: it ends the process and nothing else. Not `exit`, which first takes down what the system's libraries have
    // built, and another thread may be drawing with them.
    unsafe { libc::_exit(code) }
}
