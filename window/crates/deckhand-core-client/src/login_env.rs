//! The login shell's environment for a GUI launch (src/core/login_env.odin). Started from the
//! Dock, Finder or `open`, the window gets launchd's environment: PATH is the bare system one and
//! everything the user's shell setup adds is missing. So at startup, before any thread, a GUI
//! launch asks an interactive login shell for its environment (`$SHELL -i -l -c`, stdin
//! /dev/null, a session of its own, 4 s at most) and MERGES it in: the shell's values win; PATH
//! is the shell's order, then the inherited folders it lacks; the shell's session variables and
//! Deckhand's own switches never come from it. Claude Code's session markers always leave the
//! environment. With no answer, PATH gains the usual install folders that exist. The values are
//! never printed or logged.

use std::io::Read;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::env::{Env, Hook};

pub const LOGIN_ENV_MARK: &str = "__deckhand_env_7f3a9c__";
pub const LOGIN_ENV_TIMEOUT: Duration = Duration::from_secs(4);
const LOGIN_ENV_CAP: usize = 4 << 20;
const LAUNCHD_PATH: [&str; 4] = ["/usr/bin", "/bin", "/usr/sbin", "/sbin"];
const LOGIN_ENV_SKIP: [&str; 4] = ["PWD", "OLDPWD", "SHLVL", "_"];

const CLAUDE_SESSION_MARKERS: [&str; 9] = [
    "CLAUDECODE",
    "CLAUDE_CODE_CHILD_SESSION",
    "CLAUDE_CODE_ENTRYPOINT",
    "CLAUDE_CODE_EXECPATH",
    "CLAUDE_PID",
    "CLAUDE_CODE_SSE_PORT",
    "CLAUDE_CODE_BRIDGE_SESSION_ID",
    "CLAUDE_CODE_REMOTE_SESSION_ID",
    "CLAUDE_JOB_DIR",
];
const CLAUDE_SESSION_MARKER_PREFIXES: [&str; 2] = ["CLAUDE_CODE_SESSION_", "CLAUDE_CODE_MESSAGING_"];
const CLAUDE_SESSION_PROOF: [&str; 3] = ["CLAUDE_CODE_CHILD_SESSION", "CLAUDE_CODE_SESSION_ID", "CLAUDE_PID"];

pub type Vars = Vec<(String, String)>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoginEnvResult {
    /// not a GUI launch: kept as it was (the markers still go)
    Kept,
    /// the login shell's environment
    Shell,
    /// the shell gave none (or a bare PATH): the install folders
    Fallback,
}

/// PATH as launchd gives a GUI app: only the system folders (or none).
pub fn path_is_bare(path: &str) -> bool {
    path.split(':').all(|d| d.is_empty() || LAUNCHD_PATH.contains(&d))
}

pub fn claude_session_marker(k: &str) -> bool {
    CLAUDE_SESSION_MARKERS.contains(&k) || CLAUDE_SESSION_MARKER_PREFIXES.iter().any(|p| k.starts_with(p))
}

/// A Claude Code setting (CLAUDE_CONFIG_DIR, CLAUDE_EFFORT…), not a session marker.
pub fn claude_config_var(k: &str) -> bool {
    !claude_session_marker(k) && k.starts_with("CLAUDE_")
}

fn lookup<'a>(env: &'a [(String, String)], k: &str) -> Option<&'a str> {
    env.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str())
}

/// The environment is a Claude Code session's child's.
pub fn from_claude(env: &[(String, String)]) -> bool {
    CLAUDE_SESSION_PROOF.iter().any(|k| lookup(env, k).is_some())
}

/// env without Claude Code's session markers, and with config also without its other settings.
pub fn strip_claude(env: &[(String, String)], config: bool) -> Vars {
    env.iter().filter(|(k, _)| !claude_session_marker(k) && !(config && claude_config_var(k))).cloned().collect()
}

/// Deckhand's own names, never taken from the shell (env::env_desk_owned): any PI_DESK_ name, the
/// DECKHAND_ ones Deckhand sets, every registered test hook. The user's own DECKHAND_SIGN_IDENTITY
/// and the like do come.
pub fn desk_owned(k: &str) -> bool {
    crate::env::env_desk_owned(k)
}

fn skipped(k: &str) -> bool {
    LOGIN_ENV_SKIP.contains(&k) || desk_owned(k)
}

/// The "K=V" entries between the markers of the shell's output. ok: a PATH among them.
pub fn parse(out: &[u8]) -> Option<Vars> {
    let mark = LOGIN_ENV_MARK.as_bytes();
    let i = find(out, mark)? + mark.len();
    let j = find(&out[i..], mark)? + i;
    let mut vars = Vec::new();
    let mut has_path = false;
    for e in out[i..j].split(|b| *b == 0) {
        let e = String::from_utf8_lossy(e);
        let Some((k, v)) = e.split_once('=') else { continue };
        if k.is_empty() || skipped(k) {
            continue;
        }
        has_path |= k == "PATH";
        vars.push((k.to_string(), v.to_string()));
    }
    has_path.then_some(vars)
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

fn complete(out: &[u8]) -> bool {
    let mark = LOGIN_ENV_MARK.as_bytes();
    find(out, mark).is_some_and(|i| find(&out[i + mark.len()..], mark).is_some())
}

/// path with those of dirs that exist and are not on it yet, in order.
pub fn with_dirs(path: &str, dirs: &[String], is_dir: impl Fn(&str) -> bool) -> String {
    let mut parts: Vec<String> = path.split(':').filter(|d| !d.is_empty()).map(String::from).collect();
    for d in dirs {
        if !d.is_empty() && !parts.contains(d) && is_dir(d) {
            parts.push(d.clone());
        }
    }
    parts.join(":")
}

/// PATH from the shell's (its order) and the inherited one (its folders the shell lacks, after).
pub fn merge_path(shell_path: &str, inherited_path: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for d in shell_path.split(':').chain(inherited_path.split(':')) {
        if !d.is_empty() && !parts.contains(&d) {
            parts.push(d);
        }
    }
    parts.join(":")
}

/// Where pi and its runtimes usually are; DECKHAND_PATH_DIRS replaces the list (test hooks).
pub fn login_env_dirs(env: &Env) -> Vec<String> {
    if let Some(v) = env.hook_lookup(Hook::PathDirs) {
        return v.split(':').map(String::from).collect();
    }
    let mut dirs = Vec::new();
    if let Some(d) = env.get("PI_CODING_AGENT_DIR").filter(|d| d.starts_with('/')) {
        dirs.push(format!("{}/bin", d.trim_end_matches('/')));
    }
    dirs.push("/opt/homebrew/bin".into());
    dirs.push("/usr/local/bin".into());
    if let Some(home) = env.get("HOME").filter(|h| !h.is_empty()) {
        for d in [".pi/agent/bin", ".local/bin", ".npm-global/bin", ".volta/bin", ".bun/bin"] {
            dirs.push(format!("{}/{d}", home.trim_end_matches('/')));
        }
    }
    dirs
}

/// The environment a GUI launch gives its children: the inherited one merged with the shell's,
/// or with no answer (or a bare PATH in it) the inherited one with the install folders on PATH.
pub fn compose(inherited: &[(String, String)], shell: Option<&[(String, String)]>, dirs: &[String], is_dir: impl Fn(&str) -> bool) -> (Vars, LoginEnvResult) {
    let mut out: Vars = Vec::new();
    let mut path = lookup(inherited, "PATH").unwrap_or("").to_string();
    let mut result = LoginEnvResult::Fallback;
    for (k, v) in inherited {
        if k == "PATH" || claude_session_marker(k) {
            continue;
        }
        match shell.filter(|_| !skipped(k)).and_then(|s| lookup(s, k)) {
            Some(sv) => out.push((k.clone(), sv.to_string())), // the shell's wins, as in a terminal
            None => out.push((k.clone(), v.clone())),
        }
    }
    if let Some(shell) = shell {
        for (k, v) in shell {
            if k == "PATH" || skipped(k) || claude_session_marker(k) || lookup(inherited, k).is_some() || lookup(&out, k).is_some() {
                continue;
            }
            out.push((k.clone(), v.clone()));
        }
        let sp = lookup(shell, "PATH").unwrap_or("");
        if !path_is_bare(sp) {
            result = LoginEnvResult::Shell;
        }
        path = merge_path(sp, &path);
    }
    if result == LoginEnvResult::Fallback {
        path = with_dirs(&path, dirs, is_dir);
    }
    out.push(("PATH".into(), path));
    (out, result)
}

/// A GUI launch: DECKHAND_GUI_LAUNCH=1 or 0 says; else the parent is launchd, PATH is the bare
/// one, or Deckhand was started from inside a Claude Code session. Test mode never is without
/// DECKHAND_GUI_LAUNCH=1: scenes never ask the real shell.
pub fn gui_launch(ppid: i32, path: &str, override_: Option<&str>, test_mode: bool, from_claude: bool) -> bool {
    match override_ {
        Some("1") => return true,
        Some("0") => return false,
        _ => {}
    }
    if test_mode {
        return false;
    }
    ppid == 1 || path_is_bare(path) || from_claude
}

/// What asks the shell (tests: a stub): its "K=V" entries, or None.
pub type Probe<'a> = &'a dyn Fn(&str, Duration, &[(String, String)]) -> Option<Vars>;

/// Runs argv in a session of its own (no controlling terminal), stdin and stderr /dev/null, its
/// output captured. Done when it exited and its output is complete; at the timeout (or too much
/// output) it fails. Either way the pipe is closed and the session's whole group gets SIGKILL
/// (whatever its rc files left running) before the child is reaped. Everything happens on the
/// calling thread: no thread outlives run(), so the caller may set the environment after it.
/// None: timed out, never started, or killed by a signal without an answer.
pub fn run(argv: &[&str], timeout: Duration, env: &[(String, String)]) -> Option<Vec<u8>> {
    use std::os::fd::AsRawFd;
    let mut cmd = Command::new(argv[0]);
    cmd.args(&argv[1..]).env_clear().envs(env.iter().map(|(k, v)| (k, v))).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
    // SAFETY: setsid is async-signal-safe and touches no memory of the parent.
    unsafe {
        cmd.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
    let mut child = cmd.spawn().ok()?;
    let pid = child.id() as i32;
    let mut stdout = child.stdout.take().expect("piped");
    let fd = stdout.as_raw_fd();
    // SAFETY: fd is our pipe's read end, open for the call.
    unsafe { libc::fcntl(fd, libc::F_SETFL, libc::fcntl(fd, libc::F_GETFL) | libc::O_NONBLOCK) };
    let deadline = Instant::now() + timeout;
    let mut out = Vec::new();
    let mut open = true;
    let mut answer = None;
    let mut buf = [0u8; 16 << 10];
    'run: loop {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            break; // timed out
        }
        if open {
            let mut pfd = libc::pollfd { fd, events: libc::POLLIN, revents: 0 };
            let ms = left.min(Duration::from_millis(20)).as_millis().max(1) as libc::c_int;
            // SAFETY: one valid pollfd.
            unsafe { libc::poll(&mut pfd, 1, ms) };
            loop {
                match stdout.read(&mut buf) {
                    Ok(0) => {
                        open = false;
                        break;
                    }
                    Ok(n) => {
                        if out.len() + n > LOGIN_ENV_CAP {
                            break 'run; // too much: no answer
                        }
                        out.extend_from_slice(&buf[..n]);
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                    Err(_) => break, // WouldBlock: nothing more now
                }
            }
        } else {
            std::thread::sleep(Duration::from_millis(10));
        }
        if let Some(signaled) = exited_unreaped(pid)
            && (!open || complete(&out))
        {
            answer = (!signaled || complete(&out)).then_some(std::mem::take(&mut out));
            break;
        }
    }
    drop(stdout);
    // Only stop the process group when the probe failed or timed out (matching
    // src/core/login_env.odin:202-205): a successful login rc may start a credential helper or
    // agent that must survive the probe.
    if answer.is_none() {
        // SAFETY: pid is our child's, which leads its own session and group (setsid above), and is
        // still unreaped so its pgid cannot have been reused yet.
        unsafe { libc::killpg(pid, libc::SIGKILL) };
    }
    let _ = child.wait();
    answer
}

/// Whether our child pid has exited (Some: by a signal or not), without reaping it.
fn exited_unreaped(pid: i32) -> Option<bool> {
    // SAFETY: a zeroed siginfo_t is a valid out value; pid is our child.
    let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
    let r = unsafe { libc::waitid(libc::P_PID, pid as libc::id_t, &mut info, libc::WEXITED | libc::WNOHANG | libc::WNOWAIT) };
    // SAFETY: waitid filled info (si_pid 0: it has not exited).
    if r != 0 || unsafe { info.si_pid() } == 0 {
        return None;
    }
    Some(info.si_code == libc::CLD_KILLED || info.si_code == libc::CLD_DUMPED)
}

/// The environment of `shell -i -l -c`, as `env -0` prints it between markers; asked again as
/// `shell -l -c` when the first exits without printing them (an rc file that execs another shell).
pub fn ask(shell: &str, timeout: Duration, env: &[(String, String)]) -> Option<Vars> {
    let cmd = format!("printf '%s' '{LOGIN_ENV_MARK}'; /usr/bin/env -0; printf '%s' '{LOGIN_ENV_MARK}'");
    let out = run(&[shell, "-i", "-l", "-c", &cmd], timeout, env)?; // timed out: no second try
    if complete(&out) {
        return parse(&out);
    }
    let out = run(&[shell, "-l", "-c", &cmd], timeout, env)?;
    if complete(&out) { parse(&out) } else { None }
}

/// What the startup decided: the environment this process should have, and how it was made.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LoginEnv {
    pub gui: bool,
    pub from_claude: bool,
    pub result: LoginEnvResult,
    pub env: Vars,
}

/// login_env_startup, without touching the process: inherited is the environment as started.
pub fn startup(env: &Env, inherited: &[(String, String)], ppid: i32, probe: Probe<'_>) -> LoginEnv {
    let path = lookup(inherited, "PATH").unwrap_or("").to_string();
    let fc = from_claude(inherited);
    let override_ = env.get("DECKHAND_GUI_LAUNCH").or_else(|| env.get("PI_DESK_GUI_LAUNCH"));
    let gui = gui_launch(ppid, &path, override_.as_deref(), env.autotest(), fc);
    let stripped = strip_claude(inherited, false);
    if !gui {
        return LoginEnv { gui, from_claude: fc, result: LoginEnvResult::Kept, env: stripped };
    }
    let shell = env.get("SHELL").filter(|s| !s.is_empty()).unwrap_or_else(|| "/bin/zsh".into());
    let ask_env = strip_claude(&stripped, fc); // from inside a Claude session: its settings are not the user's
    let dirs = login_env_dirs(env);
    let is_dir = |d: &str| Path::new(d).is_dir();
    let (out, result) = match probe(&shell, LOGIN_ENV_TIMEOUT, &ask_env) {
        Some(vars) => compose(&ask_env, Some(&vars), &dirs, is_dir),
        None => compose(&stripped, None, &dirs, is_dir),
    };
    LoginEnv { gui, from_claude: fc, result, env: out }
}

/// Makes the process's environment `want`.
///
/// # Safety
/// Call before any other thread starts (setenv is not thread-safe): first thing in main.
pub unsafe fn apply(want: &[(String, String)]) {
    let now: Vars = std::env::vars().collect();
    for (k, _) in &now {
        if lookup(want, k).is_none() {
            // SAFETY: the caller guarantees no other thread runs.
            unsafe { std::env::remove_var(k) };
        }
    }
    for (k, v) in want {
        if lookup(&now, k) != Some(v.as_str()) {
            // SAFETY: as above.
            unsafe { std::env::set_var(k, v) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vars(pairs: &[(&str, &str)]) -> Vars {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    #[test]
    fn bare_paths_and_markers() {
        assert!(path_is_bare("/usr/bin:/bin:/usr/sbin:/sbin"));
        assert!(path_is_bare(""));
        assert!(!path_is_bare("/opt/homebrew/bin:/usr/bin"));
        assert!(claude_session_marker("CLAUDECODE") && claude_session_marker("CLAUDE_CODE_SESSION_ID"));
        assert!(!claude_session_marker("CLAUDE_CONFIG_DIR") && claude_config_var("CLAUDE_CONFIG_DIR"));
        assert!(!claude_config_var("ANTHROPIC_API_KEY"));
        assert!(from_claude(&vars(&[("CLAUDE_PID", "1")])) && !from_claude(&vars(&[("CLAUDECODE", "1")])));
        assert_eq!(strip_claude(&vars(&[("CLAUDECODE", "1"), ("CLAUDE_EFFORT", "x"), ("A", "b")]), true), vars(&[("A", "b")]));
        assert!(desk_owned("DECKHAND_TOKEN") && desk_owned("PI_DESK_ANYTHING") && desk_owned("DECKHAND_GUI_LAUNCH"));
        assert!(!desk_owned("DECKHAND_SIGN_IDENTITY"), "the user's own switch comes from the shell");
    }

    #[test]
    fn gui_launches() {
        assert!(gui_launch(1, "/opt/x", None, false, false));
        assert!(gui_launch(500, "/usr/bin:/bin", None, false, false));
        assert!(gui_launch(500, "/opt/x", None, false, true));
        assert!(!gui_launch(500, "/opt/x", None, false, false));
        assert!(!gui_launch(1, "", None, true, false), "test mode never asks the real shell");
        assert!(gui_launch(500, "/opt/x", Some("1"), true, false));
        assert!(!gui_launch(1, "", Some("0"), false, false));
    }

    #[test]
    fn parse_takes_what_is_between_the_markers() {
        let out = format!("rc noise\n{LOGIN_ENV_MARK}PATH=/opt/homebrew/bin:/usr/bin\0PWD=/x\0DECKHAND_TOKEN=t\0A=1=2\0bad\0{LOGIN_ENV_MARK}trailing");
        assert_eq!(parse(out.as_bytes()), Some(vars(&[("PATH", "/opt/homebrew/bin:/usr/bin"), ("A", "1=2")])));
        assert_eq!(parse(format!("{LOGIN_ENV_MARK}A=1\0{LOGIN_ENV_MARK}").as_bytes()), None, "no PATH: no answer");
        assert_eq!(parse(format!("{LOGIN_ENV_MARK}PATH=/x").as_bytes()), None, "incomplete");
    }

    #[test]
    fn compose_merges_as_a_terminal_would() {
        let inherited = vars(&[("PATH", "/usr/bin:/bin:/nix/bin"), ("SSH_AUTH_SOCK", "launchd"), ("KEEP", "k"), ("CLAUDECODE", "1"), ("DECKHAND_TOKEN", "mine")]);
        let shell = vars(&[("PATH", "/opt/homebrew/bin:/usr/bin"), ("SSH_AUTH_SOCK", "1password"), ("NEW", "n"), ("DECKHAND_TOKEN", "shells")]);
        let (env, r) = compose(&inherited, Some(&shell), &[], |_| true);
        assert_eq!(r, LoginEnvResult::Shell);
        assert_eq!(lookup(&env, "PATH"), Some("/opt/homebrew/bin:/usr/bin:/bin:/nix/bin"));
        assert_eq!(lookup(&env, "SSH_AUTH_SOCK"), Some("1password"));
        assert_eq!(lookup(&env, "KEEP"), Some("k"));
        assert_eq!(lookup(&env, "NEW"), Some("n"));
        assert_eq!(lookup(&env, "CLAUDECODE"), None);
        assert_eq!(lookup(&env, "DECKHAND_TOKEN"), Some("mine"), "never Deckhand's own from the shell");
        // no answer: the install folders that exist
        let (env, r) = compose(&inherited, None, &["/opt/homebrew/bin".into(), "/missing".into()], |d| d != "/missing");
        assert_eq!(r, LoginEnvResult::Fallback);
        assert_eq!(lookup(&env, "PATH"), Some("/usr/bin:/bin:/nix/bin:/opt/homebrew/bin"));
        // a bare PATH from the shell counts as no answer for PATH
        let (_, r) = compose(&inherited, Some(&vars(&[("PATH", "/usr/bin")])), &[], |_| true);
        assert_eq!(r, LoginEnvResult::Fallback);
    }

    #[test]
    fn startup_asks_only_for_a_gui_launch() {
        let asked = std::cell::Cell::new(0);
        let probe = |_: &str, _: Duration, e: &[(String, String)]| {
            asked.set(asked.get() + 1);
            assert!(lookup(e, "CLAUDE_EFFORT").is_none(), "from inside Claude: its settings are not the user's");
            Some(vars(&[("PATH", "/opt/homebrew/bin:/usr/bin")]))
        };
        let inherited = vars(&[("PATH", "/usr/bin:/bin"), ("CLAUDE_PID", "9"), ("CLAUDE_EFFORT", "high")]);
        let env = Env::fixed(false, &[("SHELL", "/bin/zsh")]);
        let l = startup(&env, &inherited, 1, &probe);
        assert!(l.gui && l.from_claude);
        assert_eq!(l.result, LoginEnvResult::Shell);
        assert_eq!(lookup(&l.env, "CLAUDE_PID"), None);
        assert_eq!(asked.get(), 1);
        let terminal = vars(&[("PATH", "/opt/x:/usr/bin"), ("CLAUDECODE", "1")]);
        let l = startup(&env, &terminal, 4242, &probe);
        assert_eq!((l.gui, l.result), (false, LoginEnvResult::Kept));
        assert_eq!(l.env, vars(&[("PATH", "/opt/x:/usr/bin")]), "the markers go, every launch");
        assert_eq!(asked.get(), 1);
    }

    // The real runner, with a stand-in "shell" (never the user's rc files).
    #[test]
    fn ask_runs_a_shell_and_reads_its_answer() {
        let dir = tempfile::tempdir().unwrap();
        let fake = dir.path().join("fakesh");
        // takes `-i -l -c CMD` or `-l -c CMD`: runs CMD with /bin/sh
        std::fs::write(&fake, "#!/bin/sh\nfor a; do last=$a; done\nexec /bin/sh -c \"$last\"\n").unwrap();
        std::fs::set_permissions(&fake, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        let env = vars(&[("PATH", "/usr/bin:/bin"), ("FROM_SHELL", "yes")]);
        let got = ask(fake.to_str().unwrap(), Duration::from_secs(5), &env).unwrap();
        assert_eq!(lookup(&got, "FROM_SHELL"), Some("yes"));
        // one that hangs: killed at the timeout, no answer
        let hang = dir.path().join("hangsh");
        std::fs::write(&hang, "#!/bin/sh\nsleep 30\n").unwrap();
        std::fs::set_permissions(&hang, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        let start = Instant::now();
        assert_eq!(ask(hang.to_str().unwrap(), Duration::from_millis(300), &env), None);
        assert!(start.elapsed() < Duration::from_secs(5));
    }

    // Every registered hook stays out of what the shell gives, whichever this window reads.
    #[test]
    fn no_registered_hook_comes_from_the_shell() {
        let mut out = format!("{LOGIN_ENV_MARK}PATH=/opt/homebrew/bin:/usr/bin\0");
        for h in crate::env::HOOK_ENV.iter().chain(crate::env::DEV_KNOBS) {
            out.push_str(&format!("{h}=from-rc\0"));
        }
        out.push_str(&format!("DECKHAND_SIGN_IDENTITY=me\0{LOGIN_ENV_MARK}"));
        let got = parse(out.as_bytes()).unwrap();
        assert_eq!(got, vars(&[("PATH", "/opt/homebrew/bin:/usr/bin"), ("DECKHAND_SIGN_IDENTITY", "me")]));
    }

    fn fake_shell(dir: &Path, name: &str, body: &str) -> String {
        let p = dir.join(name);
        std::fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&p, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        p.to_str().unwrap().to_string()
    }

    fn gone(pid: i32) -> bool {
        // SAFETY: signal 0 only checks
        unsafe { libc::kill(pid, 0) != 0 }
    }

    // A shell whose rc left a background helper running with stdout open: on success run() answers
    // promptly without waiting on the pipe AND leaves the helper alive (matching login_env.odin).
    #[test]
    fn run_preserves_rc_background_job_on_success() {
        let dir = tempfile::tempdir().unwrap();
        let pidfile = dir.path().join("bg.pid");
        let sh = fake_shell(dir.path(), "leaksh", &format!("sleep 30 &\necho $! > '{}'\nprintf '%s' '{LOGIN_ENV_MARK}PATH=/x\0{LOGIN_ENV_MARK}'", pidfile.display()));
        let start = Instant::now();
        let out = run(&[&sh], Duration::from_secs(5), &[]).unwrap();
        assert!(complete(&out));
        assert!(start.elapsed() < Duration::from_secs(4), "it does not wait for the job's end of the pipe");
        let bg: i32 = std::fs::read_to_string(&pidfile).unwrap().trim().parse().unwrap();
        assert!(!gone(bg), "a successful probe keeps rc-started helpers alive");
        // SAFETY: clean up the test's own sleep process.
        unsafe { libc::kill(bg, libc::SIGKILL) };
    }

    // On timeout, run() kills the entire process group so neither the shell nor its children hang.
    #[test]
    fn run_kills_process_group_on_timeout() {
        let dir = tempfile::tempdir().unwrap();
        let pidfile = dir.path().join("bg.pid");
        let sh = fake_shell(dir.path(), "hangsh", &format!("sleep 30 &\necho $! > '{}'\nwait", pidfile.display()));
        assert!(run(&[&sh], Duration::from_millis(250), &[]).is_none());
        let bg: i32 = std::fs::read_to_string(&pidfile).unwrap().trim().parse().unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while !gone(bg) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(gone(bg), "a timed-out probe stops its process group");
    }

    fn own_threads() -> usize {
        #[cfg(target_os = "macos")]
        {
            // SAFETY: a zeroed proc_taskinfo is a valid out value of the size given.
            let mut ti: libc::proc_taskinfo = unsafe { std::mem::zeroed() };
            let n = unsafe { libc::proc_pidinfo(libc::getpid(), libc::PROC_PIDTASKINFO, 0, (&mut ti as *mut libc::proc_taskinfo).cast(), size_of::<libc::proc_taskinfo>() as libc::c_int) };
            assert_eq!(n as usize, size_of::<libc::proc_taskinfo>());
            ti.pti_threadnum as usize
        }
        #[cfg(not(target_os = "macos"))]
        {
            let s = std::fs::read_to_string("/proc/self/status").unwrap();
            s.lines().find_map(|l| l.strip_prefix("Threads:")).unwrap().trim().parse().unwrap()
        }
    }

    // No thread outlives run() (the caller sets the environment next, which needs a single
    // thread). Counted in a process of its own: this test binary re-run on this one test alone.
    #[test]
    fn run_leaves_no_thread_behind() {
        const PROBE: &str = "DECKHAND_RS_THREAD_PROBE";
        if std::env::var_os(PROBE).is_some() {
            let dir = tempfile::tempdir().unwrap();
            let hang = fake_shell(dir.path(), "hangsh", "sleep 30 &\nsleep 30");
            let answer = fake_shell(dir.path(), "oksh", &format!("printf '%s' '{LOGIN_ENV_MARK}PATH=/x\0{LOGIN_ENV_MARK}'"));
            let before = own_threads();
            assert_eq!(run(&[&hang], Duration::from_millis(200), &[]), None);
            assert!(run(&[&answer], Duration::from_secs(5), &[]).is_some());
            assert_eq!(own_threads(), before, "threads before and after run()");
            return;
        }
        let me = std::env::current_exe().unwrap();
        let st = Command::new(me).args(["--exact", "login_env::tests::run_leaves_no_thread_behind", "--test-threads=1"]).env(PROBE, "1").output().unwrap();
        assert!(st.status.success(), "{}", String::from_utf8_lossy(&st.stdout));
        assert!(String::from_utf8_lossy(&st.stdout).contains("1 passed"));
    }
}
