//! The window's core lifecycle (docs/plans/gpui-frontend-rewrite.md, W0-B), ported from
//! src/client_core.odin, src/core/{platform,socket_posix,holder_install,core_versions,
//! login_env}.odin and main.odin:
//!
//! - [`args`]: the command line (`--ctl`, `--fresh`, `--claude DIR`, `DIR`, `shot`, `check`).
//! - [`ctl`]: `deckhand --ctl`, a control socket's client; [`ctl::run_v2`] is v2's.
//! - [`env`]: the environment and the test hooks it reads.
//! - [`paths`]: the data and runtime dirs, core.sock, the window token, the installed cores.
//! - [`gate`]: whether the window may begin at all; [`programs`]: the check, `install`, `launch` and `use-previous` of the core
//!   that the app brings along. What follows up to `successor` starts v1's core, until the window's link is v2's.
//! - [`launch`]: core install and launch (launchd, systemd, or directly).
//! - [`client`]: the dial, the framed hello, the skew handover and the reconnect policy.
//! - [`supervise`]: the question to the holder's supervisor when no core comes up.
//! - [`login`]: a core from an ended GUI login (#202); [`successor`]: an update's successor secret.
//! - [`login_env`]: the login shell's environment for a window opened from the Dock; [`run`]: one run of a program that answers.

pub mod args;
pub mod env;

// core.sock, launchd/systemd and the login shell are Unix's: elsewhere only the arguments and the
// environment build (the window's callers of the rest are cfg(unix) too).
#[cfg(unix)]
pub mod client;
#[cfg(unix)]
pub mod ctl;
#[cfg(unix)]
pub mod gate;
#[cfg(unix)]
pub mod launch;
#[cfg(unix)]
pub mod login;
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
#[cfg(unix)]
pub mod successor;
#[cfg(unix)]
pub mod supervise;

#[cfg(unix)]
pub use client::{Dial, DialError, Link, Reconnect, Turn};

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
