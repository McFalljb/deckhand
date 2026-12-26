//! Starting and installing a separate core (holder_install.odin's core_install,
//! launchd_darwin.odin / launch_linux.odin's core_launch). The window does not re-implement the
//! core's own installer or its launchd and systemd launchers: it asks the core's binary, which
//! has them (src/coremain/main.odin):
//!
//!   deckhand-core-serve install --data DIR        this Core.app into DIR/core/<v>/, made current;
//!                                                 prints the installed serve binary
//!   deckhand-core-serve launch --run DIR --data DIR   starts that binary's core through launchd
//!                                                 (macOS) or the systemd user unit (Linux), then exits
//!
//! Test mode, DECKHAND_HOLDER_DIRECT=1 and a handover's successor secret spawn it directly
//! instead (holder_launch_direct): `serve --run DIR --data DIR [--secret-stdin]` in a session of
//! its own, its output in <run>/core.log, the secret on a pipe (never argv, the environment or a
//! file).

use std::fs::OpenOptions;
use std::io::{self, Write};
use std::os::fd::AsFd;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use deckhand_os::process;
use deckhand_os::start::Start;
use deckhand_protocol::environment::is_claudes;

use crate::env::{Env, Hook};
use crate::paths::{CORE_LOG, HOLDER_BIN};
use crate::run::{Variables, here, run};

/// How long `install` and `launch` may take (the launchd launch waits for the core's ready socket).
pub const CORE_TOOL_WAIT: Duration = Duration::from_secs(20);

pub use crate::env::env_tab_dropped;

/// A separate core's environment (core_launch_env): ours without what Deckhand sets for its tabs,
/// jobs and control callers; from a tab (`--ctl`), Claude Code's settings go too. gui: this window
/// asked the login shell at its launch, so its core's refresh asks it too.
pub fn core_launch_env(env: &Env, from_tab: bool, gui: bool) -> Variables {
    let goes = |name: &str| is_claudes(name) || env_tab_dropped(name) || from_tab && name.starts_with("CLAUDE_");
    let mut out: Variables = env.all().into_iter().filter(|(name, _)| !goes(name)).map(|(name, value)| (name, value.into())).collect();
    if gui && !from_tab {
        out.insert("DECKHAND_GUI_LAUNCH".into(), "1".into());
    }
    out
}

/// The .app bundle a binary is the executable of (…/X.app/Contents/MacOS/bin), if any.
pub fn bundle_of(bin: &Path) -> Option<PathBuf> {
    let macos = bin.parent()?;
    let contents = macos.parent()?;
    let app = contents.parent()?;
    (macos.file_name()? == "MacOS" && contents.file_name()? == "Contents" && app.extension()? == "app").then(|| app.to_path_buf())
}

/// Runs a core tool to its end: its stdout, or why it failed.
fn run_tool(bin: &Path, arguments: &[&Path], environment: &Variables) -> Result<String, String> {
    let arguments: Vec<_> = arguments.iter().map(|argument| argument.as_os_str()).collect();
    let said = run(bin, &arguments, environment, true, CORE_TOOL_WAIT)?;
    if said.exit.code == Some(0) {
        return Ok(String::from_utf8_lossy(&said.out).into_owned());
    }
    let errors = String::from_utf8_lossy(&said.errors);
    Err(errors.lines().last().map(str::trim).filter(|why| !why.is_empty()).map_or_else(|| format!("{} failed", bin.display()), str::to_owned))
}

/// What to run for a separate core (core_install): bin itself in test mode, or for a bare
/// development build (no Core.app around its holder); else the serve binary of bin's Core.app,
/// installed as current in <data>/core/ (a running core keeps its files when the app updates).
pub fn core_install(bin: &Path, data: &Path, env: &Env) -> Result<PathBuf, String> {
    if env.autotest() {
        return Ok(bin.to_path_buf());
    }
    let holder = bin.with_file_name(HOLDER_BIN);
    if bundle_of(&holder).is_none() {
        return Ok(bin.to_path_buf()); // a bare development build: run in place
    }
    let out = run_tool(bin, &["install".as_ref(), "--data".as_ref(), data], &core_launch_env(env, false, false))?;
    let path = out.lines().map(str::trim).rfind(|l| !l.is_empty()).ok_or("deckhand-core-serve install printed no path")?;
    let p = PathBuf::from(path);
    if !p.is_absolute() || !p.is_file() {
        return Err(format!("deckhand-core-serve install printed {path:?}, not an installed binary"));
    }
    Ok(p)
}

#[derive(Clone, Debug, Default)]
pub struct LaunchSpec<'a> {
    /// a handover's successor secret (64 hex digits)
    pub secret: Option<&'a str>,
    /// `deckhand --ctl` run in a tab launches one too: Claude Code's settings stay out
    pub from_tab: bool,
    /// this window asked the login shell at its launch
    pub gui: bool,
}

/// How a core gets started.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LaunchWay {
    /// `<bin> launch --run --data`: launchd or systemd, as the core itself does it
    Launcher,
    /// `<bin> serve --run --data`, spawned here
    Direct,
}

pub fn launch_way(env: &Env, spec: &LaunchSpec<'_>) -> LaunchWay {
    if env.autotest() || env.hook(Hook::HolderDirect) == "1" || spec.secret.is_some() { LaunchWay::Direct } else { LaunchWay::Launcher }
}

/// Starts a separate core for run and data. Direct: the pid.
pub fn core_launch(bin: &Path, run: &Path, data: &Path, env: &Env, spec: &LaunchSpec<'_>) -> Result<Option<u32>, String> {
    let child_env = core_launch_env(env, spec.from_tab, spec.gui);
    match launch_way(env, spec) {
        LaunchWay::Launcher => run_tool(bin, &["launch".as_ref(), "--run".as_ref(), run, "--data".as_ref(), data], &child_env).map(|_| None),
        LaunchWay::Direct => launch_direct(bin, run, data, &child_env, spec.secret).map(Some),
    }
}

/// Launches a core for this data dir (client_core_launch): the bundled serve binary beside exe,
/// installed as current, or the previous one while the user's Use previous core holds. After an
/// update the relaunch helper's successor secret (successor.sock) goes to that core, so its first
/// HELLO is the holder's successor.
pub fn client_core_launch(exe: &Path, run: &Path, data: &Path, env: &Env, spec: &LaunchSpec<'_>) -> Result<(), String> {
    use crate::successor::{SUCCESSOR_TAKE_WAIT, helper_check, successor_secret_take};
    client_core_launch_with(exe, run, data, env, spec, &|run| successor_secret_take(run, helper_check, SUCCESSOR_TAKE_WAIT))
}

/// client_core_launch with its successor-secret take given (tests: a stand-in helper's check).
pub fn client_core_launch_with(exe: &Path, run: &Path, data: &Path, env: &Env, spec: &LaunchSpec<'_>, take: &dyn Fn(&Path) -> Option<String>) -> Result<(), String> {
    let bin = crate::paths::core_serve_bin_find(exe).ok_or("Deckhand Core.app (its deckhand-core-serve) is missing from this copy of Deckhand")?;
    let mut serve = core_install(&bin, data, env)?;
    if let Some(prev) = crate::paths::core_use_previous_serve(data) {
        serve = prev;
    }
    let mut taken = if spec.secret.is_none() { take(run) } else { None };
    let r = core_launch(&serve, run, data, env, &LaunchSpec { secret: spec.secret.or(taken.as_deref()), ..spec.clone() }).map(|_| ());
    if let Some(t) = taken.as_mut() {
        // SAFETY: zero bytes are valid UTF-8.
        unsafe { t.as_bytes_mut().fill(0) };
    }
    r
}

/// holder_launch_direct for `serve`: a session of its own, signals at their defaults, stdin the
/// secret's pipe (or /dev/null), stdout and stderr appended to <run>/core.log (0600).
pub fn launch_direct(bin: &Path, run: &Path, data: &Path, env: &Variables, secret: Option<&str>) -> Result<u32, String> {
    let failed = |e: io::Error| format!("cannot start {}: {e}", bin.display());
    let log = OpenOptions::new().create(true).append(true).mode(0o600).open(run.join(CORE_LOG)).map_err(|e| format!("cannot open {}: {e}", run.join(CORE_LOG).display()))?;
    let (input, mut tells) = io::pipe().map_err(failed)?;
    let arguments = ["serve".as_ref(), "--run".as_ref(), run.as_os_str(), "--data".as_ref(), data.as_os_str(), "--secret-stdin".as_ref()];
    let environment: Vec<_> = env.iter().map(|(name, value)| (name.as_str(), value.as_os_str())).collect();
    let here = here();
    let start = Start {
        program: bin,
        arguments: if secret.is_some() { &arguments } else { &arguments[..5] },
        environment: &environment,
        folder: &here,
        input: input.as_fd(), // (without a secret nobody writes to it: its end)
        output: log.as_fd(),
        errors: log.as_fd(),
    };
    let pid = start.alone().map_err(failed)?;
    drop(input); // (so that writing to a core that has ended already fails)
    let told = secret.is_none_or(|secret| {
        let mut line = format!("{secret}\n").into_bytes();
        let wrote = tells.write_all(&line);
        line.fill(0); // the secret's copy goes
        wrote.is_ok()
    });
    if !told {
        let _ = process::signal_group(pid, libc::SIGKILL);
    }
    // reaped when it exits (it outlives this window as a rule: its own session)
    std::thread::spawn(move || rustix::process::waitpid(Some(pid), rustix::process::WaitOptions::empty()));
    if !told {
        return Err("cannot hand the core its secret".into());
    }
    Ok(pid.as_raw_nonzero().get() as u32)
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::*;

    // An update's relaunch helper waits on successor.sock: the core this window launches gets
    // its secret on stdin (`serve --secret-stdin`), taken over a real Unix socket.
    #[test]
    fn an_update_relaunch_hands_the_successor_secret_to_the_core() {
        use std::io::{BufRead, BufReader};
        let t = tempfile::Builder::new().prefix("dh").tempdir_in("/tmp").unwrap();
        let macos = t.path().join("Deckhand.app/Contents/MacOS");
        let helpers = t.path().join("Deckhand.app/Contents/Helpers/Deckhand Core.app/Contents/MacOS");
        std::fs::create_dir_all(&macos).unwrap();
        std::fs::create_dir_all(&helpers).unwrap();
        std::fs::write(helpers.join(HOLDER_BIN), "").unwrap();
        let rec = t.path().join("rec");
        script(&helpers, "deckhand-core-serve", &format!("read s; echo \"$* secret=$s\" > '{}'", rec.display()));
        let run = t.path().join("run");
        let data = t.path().join("data");
        std::fs::create_dir_all(&run).unwrap();
        let secret = "5a".repeat(32);
        let l = std::os::unix::net::UnixListener::bind(run.join(crate::successor::SUCCESSOR_SOCK)).unwrap();
        let sent = secret.clone();
        let helper = std::thread::spawn(move || {
            let (s, _) = l.accept().unwrap();
            let mut r = BufReader::new(s.try_clone().unwrap());
            let mut pid = String::new();
            r.read_line(&mut pid).unwrap();
            (&s).write_all(format!("{sent}\n").as_bytes()).unwrap();
            let mut ack = String::new();
            r.read_line(&mut ack).unwrap();
            ack
        });
        let env = Env::fixed(true, &[("DECKHAND_SCRIPT", "s")]); // test mode: spawned directly, in place
        let take = |run: &Path| crate::successor::successor_secret_take(run, |_| Ok(()), Duration::from_secs(60));
        client_core_launch_with(&macos.join("deckhand"), &run, &data, &env, &LaunchSpec::default(), &take).unwrap();
        assert_eq!(helper.join().unwrap(), "ok\n");
        let want = format!("serve --run {} --data {} --secret-stdin secret={secret}", run.display(), data.display());
        let deadline = Instant::now() + Duration::from_secs(60);
        while Instant::now() < deadline && std::fs::read_to_string(&rec).unwrap_or_default().trim() != want {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(std::fs::read_to_string(&rec).unwrap().trim(), want);
        // no helper waiting: an ordinary launch, no secret
        std::fs::remove_file(run.join(crate::successor::SUCCESSOR_SOCK)).unwrap();
        std::fs::remove_file(&rec).unwrap();
        let env = Env::fixed(true, &[("DECKHAND_SCRIPT", "s")]);
        client_core_launch_with(&macos.join("deckhand"), &run, &data, &env, &LaunchSpec::default(), &take).unwrap();
        let want = format!("serve --run {} --data {} secret=", run.display(), data.display());
        let deadline = Instant::now() + Duration::from_secs(60);
        while Instant::now() < deadline && std::fs::read_to_string(&rec).unwrap_or_default().trim() != want {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(std::fs::read_to_string(&rec).unwrap().trim(), want);
    }

    #[test]
    fn launch_env_scrubs_what_a_tab_sets() {
        let env = Env::fixed(
            false,
            &[
                ("HOME", "/h"),
                ("DECKHAND_TOKEN", "t"),
                ("PI_DESK_SOCKET", "s"),
                ("DECKHAND_CEF_SHARED_TEXTURE", "0"),
                ("DECKHAND_SIGN_IDENTITY", "me"),
                ("CLAUDECODE", "1"),
                ("CLAUDE_CONFIG_DIR", "/c"),
            ],
        );
        let names = |from_tab| core_launch_env(&env, from_tab, true).into_keys().collect::<Vec<_>>();
        assert_eq!(names(false), ["CLAUDE_CONFIG_DIR", "DECKHAND_CEF_SHARED_TEXTURE", "DECKHAND_GUI_LAUNCH", "DECKHAND_SIGN_IDENTITY", "HOME"]);
        assert_eq!(names(true), ["DECKHAND_CEF_SHARED_TEXTURE", "DECKHAND_SIGN_IDENTITY", "HOME"]);
        // a test's hooks reach the core it starts (its data and runtime dirs)
        assert!(!env_tab_dropped("DECKHAND_DATA_DIR") && !env_tab_dropped("DECKHAND_SCRIPT"));
    }

    #[test]
    fn bundles_and_ways() {
        assert_eq!(bundle_of(Path::new("/A/Deckhand Core.app/Contents/MacOS/deckhand-core")), Some(PathBuf::from("/A/Deckhand Core.app")));
        assert_eq!(bundle_of(Path::new("/repo/build/deckhand-core")), None);
        let spec = LaunchSpec::default();
        assert_eq!(launch_way(&Env::fixed(false, &[]), &spec), LaunchWay::Launcher);
        assert_eq!(launch_way(&Env::fixed(false, &[("DECKHAND_HOLDER_DIRECT", "1")]), &spec), LaunchWay::Launcher, "a release build has no hooks");
        assert_eq!(launch_way(&Env::fixed(true, &[("DECKHAND_HOLDER_DIRECT", "1")]), &spec), LaunchWay::Direct);
        assert_eq!(launch_way(&Env::fixed(true, &[("DECKHAND_SCRIPT", "x")]), &spec), LaunchWay::Direct);
        let secret = "ab".repeat(32);
        assert_eq!(launch_way(&Env::fixed(false, &[]), &LaunchSpec { secret: Some(&secret), ..Default::default() }), LaunchWay::Direct);
    }

    fn script(dir: &Path, name: &str, body: &str) -> PathBuf {
        let p = dir.join(name);
        crate::program::write(&p, &format!("#!/bin/sh\n{body}\n"));
        p
    }

    // A stand-in core binary (a shell script): install prints its installed path, launch and
    // serve record how they were called. Nothing real is started.
    #[test]
    fn install_and_launch_through_the_cores_own_binary() {
        let t = tempfile::Builder::new().prefix("dh").tempdir_in("/tmp").unwrap();
        let app = t.path().join("Deckhand Core.app/Contents/MacOS");
        std::fs::create_dir_all(&app).unwrap();
        std::fs::write(app.join(HOLDER_BIN), "").unwrap();
        let installed = t.path().join("installed-serve");
        std::fs::write(&installed, "").unwrap();
        let rec = t.path().join("rec");
        let bin = script(
            &app,
            "deckhand-core-serve",
            &format!(
                "case $1 in\n install) echo noise; echo '{}' ;;\n launch) echo \"launch $*\" > '{}' ;;\n serve) read s; echo \"serve $* secret=$s gui=$DECKHAND_GUI_LAUNCH tok=$DECKHAND_TOKEN in=$(pwd -P)\" > '{}' ;;\n *) echo 'deckhand-core-serve: no' >&2; exit 2 ;;\nesac",
                installed.display(),
                rec.display(),
                rec.display()
            ),
        );
        let data = t.path().join("data");
        let run = t.path().join("run");
        std::fs::create_dir_all(&run).unwrap();
        let env = Env::fixed(false, &[("HOME", "/h"), ("DECKHAND_TOKEN", "tab-token")]);
        assert_eq!(core_install(&bin, &data, &env).unwrap(), installed);
        assert_eq!(core_install(&bin, &data, &Env::fixed(true, &[("DECKHAND_SCRIPT", "s")])).unwrap(), bin, "test mode runs it in place");
        // the launcher way
        assert_eq!(core_launch(&bin, &run, &data, &env, &LaunchSpec::default()).unwrap(), None);
        assert_eq!(std::fs::read_to_string(&rec).unwrap().trim(), format!("launch launch --run {} --data {}", run.display(), data.display()));
        // directly, with the secret on stdin, the tab's token scrubbed
        let secret = "cd".repeat(32);
        let pid = core_launch(&bin, &run, &data, &env, &LaunchSpec { secret: Some(&secret), gui: true, ..Default::default() }).unwrap();
        assert!(pid.is_some());
        let deadline = Instant::now() + Duration::from_secs(60);
        let want = format!(
            "serve serve --run {} --data {} --secret-stdin secret={secret} gui=1 tok= in={}",
            run.display(),
            data.display(),
            std::env::current_dir().unwrap().canonicalize().unwrap().display()
        );
        while Instant::now() < deadline && std::fs::read_to_string(&rec).unwrap_or_default().trim() != want {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(std::fs::read_to_string(&rec).unwrap().trim(), want);
        assert!(run.join(CORE_LOG).exists());
        // a failing tool says why (its stderr's last line)
        let bad = script(&app, "bad-serve", "echo 'deckhand-core-serve install: not inside a Deckhand Core.app' >&2; exit 2");
        assert_eq!(core_install(&bad, &data, &env).unwrap_err(), "deckhand-core-serve install: not inside a Deckhand Core.app");
    }
}
