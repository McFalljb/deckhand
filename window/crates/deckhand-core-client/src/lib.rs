//! What the window needs before it has a link: whether it may begin, and that a core runs.
//!
//! - [`args`]: the command line (`--ctl`, `--fresh`, `--claude DIR`, `DIR`, `shot`, `check`).
//! - [`env`]: the environment and the test hooks it reads.
//! - [`paths`]: where this user's Deckhand is, and the core that this app brings along.
//! - [`gate`]: whether the window may begin at all; [`programs`]: the check, `install`, `launch` and `use-previous` of that core.
//! - [`login_env`]: the login shell's environment for a window opened from the Dock; [`run`]: one run of a program that answers.
//! - [`ctl`]: `deckhand --ctl`, a small client for scripts and tests. (The window's own link is `deckhand-session`.)

pub mod args;
pub mod env;

// The core's socket and the login shell are Unix's: elsewhere only the arguments and the
// environment build (the window's callers of the rest are cfg(unix) too).
#[cfg(unix)]
pub mod ctl;
#[cfg(unix)]
pub mod gate;
#[cfg(unix)]
pub mod login_env;
#[cfg(unix)]
pub mod paths;
#[cfg(all(test, unix))]
#[path = "../../tests/program.rs"]
mod program;
#[cfg(unix)]
pub mod programs;
#[cfg(unix)]
pub mod run;

/// Gives this process the user's environment, if it was opened from the Dock or the like.
///
/// # Safety
/// No other thread runs yet: it sets the environment of the process.
#[cfg(unix)]
pub unsafe fn login_env_startup(test_hooks: bool) -> login_env::LoginEnv {
    let now = login_env::of_this_process();
    let parent = std::os::unix::process::parent_id() as i32;
    let login = login_env::startup(&env::Env::process(test_hooks), &now, parent, &|shell, with| login_env::ask(shell, with, login_env::WITHIN));
    // SAFETY: as the caller says, and asking has begun no thread.
    unsafe { login_env::apply(&login.env) };
    login
}
