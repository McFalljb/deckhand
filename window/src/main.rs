//! `deckhand`: the Rust + GPUI window (docs/plans/gpui-frontend-rewrite.md, W0-C).
//!
//! Before any of them [`deckhand_core_client::gate`] says whether it may begin. Entrypoints parsed via [`deckhand_core_client::args`]:
//! - `deckhand --ctl [--wait MS] JSON...`: control-socket client ([`deckhand_core_client::ctl::run_v2`]).
//! - `deckhand check`: reads the window's UI files, the bundled and the user's, and says what is wrong.
//! - `deckhand shot [--attach | --panel NAME] [--theme T] [--mode dark|light] [--size WxH] [OUT.png]`: GPU offscreen screenshot via GPUI `render_to_image` (no screen-recording permission required); never takes a running window's link unless `--attach` says so.
//! - `deckhand [--fresh] [--claude] [DIR]`: native GPUI window attached to `deckhand-core-serve`.

mod app;
#[cfg(feature = "test-hooks")]
mod autotest;
#[allow(dead_code, reason = "no tab is closed on the core's views yet (W2-I T4)")]
mod closed_tabs;
mod commands;
mod editor_file;
mod git;
mod host;
#[allow(dead_code, reason = "its sessions and comments aren't on the core's views yet")]
mod inspect;
mod look;
mod menubar;
#[cfg(all(test, target_os = "macos"))]
mod metal_tests;
#[allow(dead_code, reason = "what the core has this machine do isn't on its calls yet (W2-I T5)")]
mod os;
#[cfg(all(test, unix))]
#[path = "../crates/tests/program.rs"]
mod program;
#[allow(dead_code, reason = "most questions aren't on the core's views yet (W2-I T2)")]
mod protected;
mod recent_tabs;
mod rename;
mod replace;
#[cfg(all(feature = "test-hooks", unix))]
mod script_host;
#[allow(dead_code, reason = "the tabs' screens aren't on the core's views yet (W2-I T3, T4)")]
mod surfaces;
mod term_find;
mod travel;
mod watch;

use deckhand_core_client::args::{self, Invocation};
#[cfg(unix)]
use deckhand_core_client::{
    env::Env,
    gate::{self, Checked, Gate},
    login_env,
    paths::{self, CORE_SERVE_BIN},
    programs::Programs,
};

/// Compile-time gate matching `DECKHAND_TEST_HOOKS` in the Odin core (`--no-default-features`
/// compiles test hooks out in release builds).
pub const TEST_HOOKS: bool = cfg!(feature = "test-hooks");

/// macOS starts an app with 256 files at most: terminals, watchers, sockets and pages need more. The
/// soft limit goes up to the hard one, 65536 at most, else to OPEN_MAX, which macOS always takes.
#[cfg(unix)]
fn raise_fd_limit() {
    const WANTED: [libc::rlim_t; 2] = [65_536, 10_240];
    let mut limit = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
    // SAFETY: getrlimit writes the struct, setrlimit reads it.
    let raised = unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &raw mut limit) } == 0
        && WANTED.map(|most| most.min(limit.rlim_max)).into_iter().any(|cur| {
            // SAFETY: as above.
            cur <= limit.rlim_cur || unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &libc::rlimit { rlim_cur: cur, ..limit }) } == 0
        });
    if !raised {
        eprintln!("Deckhand: cannot raise the open-file limit: {}", std::io::Error::last_os_error());
    }
}

/// The user's folders, that this window may work in, and the core that it brings along.
#[cfg(unix)]
pub struct Desk {
    pub at: Checked,
    pub programs: Programs,
}

/// Whether this program may begin, however it was started. An error is for the user, and nothing was made, changed or started.
#[cfg(unix)]
fn may_begin() -> Result<Desk, String> {
    let at = paths::folders(&Env::process(TEST_HOOKS))?;
    let programs = programs()?;
    match gate::check(&at, &programs) {
        Gate::Open(at) => Ok(Desk { at, programs }),
        Gate::Asks(shows) => {
            let shows: String = shows.iter().map(|line| format!("\n  {}", line.as_str())).collect();
            Err(format!("An earlier version's data is here, and nobody has said yet that this one may take it over. Nothing was changed.{shows}"))
        }
        Gate::Shut(why) => Err(why),
    }
}

/// With the environment of this process, as it is now.
#[cfg(unix)]
fn programs() -> Result<Programs, String> {
    let exe = std::env::current_exe().map_err(|e| format!("Deckhand can't tell where it is installed: {e}"))?;
    Programs::of(&exe, &login_env::of_this_process()).ok_or_else(|| {
        let from = exe.parent().unwrap_or(&exe).display();
        format!(
            "This copy of Deckhand has no core with it, so it can't begin: {CORE_SERVE_BIN} isn't in {from}, nor in the app. Build all of it (./build.sh), or install it again. Nothing was changed."
        )
    })
}

fn main() {
    #[cfg(unix)]
    {
        // First of all: whoever started this with it ignored would keep it from ever hearing how a program ended.
        // SAFETY: the default needs no code of ours, and no other thread runs yet.
        unsafe { libc::signal(libc::SIGCHLD, libc::SIG_DFL) };
        raise_fd_limit();
    }
    let raw_args: Vec<String> = std::env::args().skip(1).collect();
    let Some(invocation) = args::parse(&raw_args, TEST_HOOKS) else {
        eprintln!("{}", args::usage(TEST_HOOKS));
        std::process::exit(2);
    };

    #[cfg(unix)]
    let desk = may_begin().unwrap_or_else(|why| {
        eprintln!("Deckhand: {why}");
        std::process::exit(1);
    });
    #[cfg(unix)]
    app::know_data_dir(desk.at.data());

    match invocation {
        Invocation::Ctl(ctl_args) => {
            #[cfg(unix)]
            {
                std::process::exit(deckhand_core_client::ctl::run_v2(&ctl_args, &Env::process(TEST_HOOKS), &desk.at, Some(&desk.programs)));
            }
            #[cfg(not(unix))]
            {
                let _ = ctl_args;
                eprintln!("deckhand --ctl is not supported on this platform yet");
                std::process::exit(1);
            }
        }
        Invocation::Check => {
            std::process::exit(app::run_check());
        }
        Invocation::Shot(shot) => {
            startup_login_env();
            #[cfg(unix)]
            std::process::exit(app::run_shot(&shot, with_login_env(desk)));
            #[cfg(not(unix))]
            std::process::exit(app::run_shot(&shot));
        }
        Invocation::App(app_args) => {
            startup_login_env();
            #[cfg(all(target_os = "macos", feature = "test-hooks"))]
            if deckhand_core_client::env::Env::process(TEST_HOOKS).autotest() {
                os::leave_the_clipboard();
            }
            #[cfg(unix)]
            app::run_window(app_args, with_login_env(desk));
            #[cfg(not(unix))]
            app::run_window(app_args);
        }
    }
}

/// Applies the login shell's environment for GUI launches BEFORE any threads spawn.
fn startup_login_env() {
    // SAFETY: Called on the main thread before GPUI or any worker threads are spawned.
    #[cfg(unix)]
    unsafe {
        deckhand_core_client::login_env_startup(TEST_HOOKS)
    };
}

/// Its core is started with the environment that this process has by now.
#[cfg(unix)]
fn with_login_env(desk: Desk) -> Desk {
    Desk { programs: programs().unwrap_or(desk.programs), ..desk }
}

#[cfg(test)]
mod tests {
    #[cfg(unix)]
    #[test]
    fn the_open_file_limit_goes_up_and_never_down() {
        let limit = || {
            let mut limit = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
            // SAFETY: getrlimit writes the struct.
            assert_eq!(unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &raw mut limit) }, 0);
            limit
        };
        let before = limit();
        super::raise_fd_limit();
        let raised = limit();
        assert!(raised.rlim_cur >= before.rlim_cur.max(before.rlim_max.min(10_240)), "{} of {}", raised.rlim_cur, raised.rlim_max);
        assert_eq!(raised.rlim_max, before.rlim_max);
        super::raise_fd_limit();
        assert_eq!(limit().rlim_cur, raised.rlim_cur, "again: as it is");
    }

    // The scene driver plays through the bridge, which only Unix has: so no other build may name it, or
    // what the app keeps for it. (No Windows toolchain is here to say so.)
    #[test]
    fn the_script_host_is_built_on_unix_alone() {
        let (main, app) = (include_str!("main.rs"), include_str!("app.rs"));
        assert!(main.contains("#[cfg(all(feature = \"test-hooks\", unix))]\nmod script_host;"));
        let hooks = app.lines().filter(|line| line.trim().starts_with("#[cfg(") && line.contains("test-hooks"));
        assert!(hooks.clone().count() > 0 && hooks.clone().all(|line| line.contains("unix")), "{:?}", hooks.collect::<Vec<_>>());
    }
}
