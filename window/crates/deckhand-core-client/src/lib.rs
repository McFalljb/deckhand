//! The window's core lifecycle (docs/plans/gpui-frontend-rewrite.md, W0-B), ported from
//! src/client_core.odin, src/core/{platform,socket_posix,holder_install,core_versions,
//! login_env}.odin and main.odin:
//!
//! - [`args`]: the command line (`--ctl`, `--fresh`, `--claude DIR`, `DIR`, `shot`, `check`).
//! - [`ctl`]: `deckhand --ctl`, a control socket's client.
//! - [`env`]: the environment and the test hooks it reads.
//! - [`paths`]: the data and runtime dirs, core.sock, the window token, the installed cores.
//! - [`launch`]: core install and launch (launchd, systemd, or directly).
//! - [`client`]: the dial, the framed hello, the skew handover and the reconnect policy.
//! - [`supervise`]: the question to the holder's supervisor when no core comes up.
//! - [`login`]: a core from an ended GUI login (#202); [`successor`]: an update's successor secret.
//! - [`login_env`]: the login shell's environment for a GUI launch.

pub mod args;
pub mod env;

// core.sock, launchd/systemd and the login shell are Unix's: elsewhere only the arguments and the
// environment build (the window's callers of the rest are cfg(unix) too).
#[cfg(unix)]
pub mod client;
#[cfg(unix)]
pub mod ctl;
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
pub mod successor;
#[cfg(unix)]
pub mod supervise;

#[cfg(unix)]
pub use client::{Dial, DialError, Link, Reconnect, Turn};

/// login_env_startup (main.odin, after the arguments): a GUI launch takes the login shell's
/// environment. Returns what it decided (the env itself is applied to this process).
///
/// # Safety
/// Call before any other thread starts: it sets the process environment.
#[cfg(unix)]
pub unsafe fn login_env_startup(test_hooks: bool) -> login_env::LoginEnv {
    let env = env::Env::process(test_hooks);
    let inherited = env.all();
    // SAFETY: getppid has no preconditions.
    let ppid = unsafe { libc::getppid() };
    let l = login_env::startup(&env, &inherited, ppid, &login_env::ask);
    // SAFETY: the caller guarantees no other thread runs.
    unsafe { login_env::apply(&l.env) };
    l
}
