//! Real holder + real PTY integration test over default-deny synthetic engine I/O:
//! single-threaded `Core` + in-memory store/files/outbox + real `holder::Link` + real
//! `deckhand-core hold` + self-limiting Python stand-in (no host login shell, no SQLite,
//! no worker threads, no ambient host env/account/trash/files).
#![cfg(any(target_os = "macos", target_os = "linux"))]

use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    fs,
    os::unix::fs::PermissionsExt,
    path::{Component, Path, PathBuf},
    process::{Child, Command, ExitStatus, Stdio},
    rc::Rc,
    sync::{Arc, mpsc},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use deckhand_core::{
    engine::{
        Core, HOLDER_NEEDS, Setup,
        ends::Ending,
        io::{
            BeganWith, Chance, Clock, Event, Found, Guarded, Holder, Job, Lasts, LinkId, Lives, Log, Look, Looked, Mark, Marked, MessageBus, Now, OnChannel, Outside, Peer, PluginHost, Pool, PortBusy,
            Process, ProcessId, Run, Sent, ServiceControl, ServiceProcess, ServiceReceipt, Signed, Slot, Storage, Stored, UsersGit, Watch,
            files::{self, Files},
            git::{Git, Ran},
        },
        outbox::{Next, Outbox, Sending},
        tokens,
    },
    model::{place::Place, rows::Change},
    sessions,
    workspace::OpenIn,
};
use deckhand_engine::engine::testing::disk;
use deckhand_files::sqlite::{memory::Index, rows::FAR};
use deckhand_holder_wire::{
    Moment,
    frame::Frame as HolderFrame,
    launch::{Launch, Role},
    message::{Leave, ToHolder},
};
use deckhand_os::{machine, places, process, sock};
use deckhand_protocol::{
    activity::Exit,
    command::{
        Command as WireCommand, CommandArgs,
        desk::{ConfirmCancel, Direction, Done, NewShell, PaneContent, PaneReply, PaneSplit, SessionClose, SetupRefreshShellEnv, ShellOpen, StartSize, TabClose, TabReply, TerminalSendText},
    },
    error::{ErrorCode, Refusal},
    frame::{Channel, Frame, Grid},
    hello::{Client as HelloKind, ClientRun, Hello, Welcome, WindowHello, write_hello},
    id::{ClientId, RequestId, SessionId, TabId},
    limits::FRAME_BYTES_MAX,
    message::{
        ClientMessage, CoreMessage, Final, Finished, FromCore, NeedsConfirmation, PaneRoom, PaneSize, Panes, PictureFormat, Request, ResultMessage, Said, TerminalAttach, ViewSubscribe, read_core,
        write,
    },
    number::Count,
    text::{Line, Secret, Text, Wall},
    version::{PROTOCOL, Release},
    view::{OneView, Replica, Selector, ShellState, TabShows, ViewName, ViewRev},
};
use deckhand_serve::{
    holder::{self, First, Looks, Not, There},
    io::HolderLink,
    launch::system::WAITS,
    link::Links,
};
use notify::{Config, EventKindMask, RecommendedWatcher, RecursiveMode, Watcher};
use rustix::{
    fs::{Access, access},
    process::Pid,
};
use serde_json::{Map, Value};

const SOON: Duration = Duration::from_secs(15);
const WINDOW_TOKEN: &str = "open-shell-test-window-token";
const PYTHON3: &str = "/usr/bin/python3";
/// Exact login env probe script constructed by `deckhand_harness::harness::login`.
const EXPECTED_LOGIN_PROBE: &str = r"printf '\000%s%s\000' __deckhand_asks _for_it__; /usr/bin/env -0; printf '\000%s%s\000' __deckhand_asks _for_it__";
/// Exact `command -v` probe shape constructed by `deckhand_harness::harness::find`.
const EXPECTED_FIND_PREFIX: &str = "if a=$(command -v ";
const EXPECTED_FIND_SUFFIX: &str = r#"); then b=there; else b=none; fi; printf '\000%s%s\000' __deckhand_asks _for_it__; printf '%s\000%s\000' $b "$a""#;
const LOGIN_MARK: &[u8] = b"\0__deckhand_asks_for_it__\0";
/// Kernel-enforced 25 s lifetime preserved across `execv` into `deckhand-core hold`.
const HOLDER_ALARM_WRAPPER: &str = "import os, signal, sys; os.environ.pop('__PYVENV_LAUNCHER__', None); signal.alarm(25); os.execv(sys.argv[1], sys.argv[1:])";
/// Single-process self-limiting PTY stand-in body (prepended with `#!<real_python> -I` so macOS
/// never invokes Apple's forking `xcrun` `/usr/bin/python3` stub): isolated mode (`-I`), hard
/// 20 s kernel alarm, zero child processes, zero file writes, zero shell execution, closed line protocol.
const STAND_IN_BODY: &str = r#"import os, signal, sys

signal.alarm(20)
initial = os.get_terminal_size(0)
assert sys.argv[1:] == ["-l"], f"expected ['-l'], got {sys.argv[1:]!r}"

# Exact 13-key For::User + DECKHAND_{SOCKET,TOKEN} allowlist, plus macOS runtime keys added
# by Apple's Python framework / libc after execve (pre-exec launch.env is checked strictly in assert_shell_spawn).
ALLOWED = {
    "COLORTERM", "DECKHAND_SOCKET", "DECKHAND_TOKEN", "HOME", "LANG",
    "LC_CTYPE", "LOGNAME", "PATH", "PI_HYPERLINKS", "SHELL", "TERM",
    "TERM_PROGRAM", "TMPDIR", "USER", "__CF_USER_TEXT_ENCODING", "__PYVENV_LAUNCHER__",
}

while True:
    try:
        raw = sys.stdin.readline()
    except OSError:
        break
    if not raw:
        break
    cmd = raw.strip()
    if cmd == "ENV":
        extra = sorted(k for k in os.environ if k not in ALLOWED)
        print(
            f"ENV_OK HOME={os.environ.get('HOME', '')}"
            f" SHELL={os.environ.get('SHELL', '')}"
            f" PATH={os.environ.get('PATH', '')}"
            f" TMPDIR={os.environ.get('TMPDIR', '')}"
            f" USER={os.environ.get('USER', '')}"
            f" LOGNAME={os.environ.get('LOGNAME', '')}"
            f" CWD={os.getcwd()}"
            f" EXTRA={','.join(extra)}",
            flush=True,
        )
    elif cmd == "PID_1":
        print(f"PID_1={os.getpid()}", flush=True)
    elif cmd == "PID_2":
        print(f"PID_2={os.getpid()}", flush=True)
    elif cmd == "SIZE_1":
        print(f"SIZE_1={initial.columns}x{initial.lines}", flush=True)
    elif cmd == "SIZE_2":
        sz = os.get_terminal_size(0)
        print(f"SIZE_2={sz.columns}x{sz.lines}", flush=True)
    elif cmd == "OSC_C":
        print("\x1b]133;C\x07RUN_MARK", flush=True)
    elif cmd == "OSC_A":
        print("\x1b]133;A\x07PROMPT_MARK", flush=True)
    elif cmd == "QUIT":
        break
"#;

// ---- Block 1: Sandbox, stand-in executable, and bounded holder Reap

fn real_python() -> &'static str {
    static REAL: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    REAL.get_or_init(|| {
        assert_exec_file(Path::new(PYTHON3));
        if cfg!(target_os = "macos") {
            let probe =
                "import ctypes, os; b = ctypes.create_string_buffer(4096); n = ctypes.CDLL('/usr/lib/libSystem.B.dylib').proc_pidpath(os.getpid(), b, 4096); assert n > 0; print(b.value.decode())";
            let out = Command::new(PYTHON3).args(["-I", "-c", probe]).output().expect("resolve macOS real python3");
            assert!(out.status.success(), "resolve macOS real python3 failed: {}", String::from_utf8_lossy(&out.stderr));
            let path = String::from_utf8(out.stdout).expect("utf8 python path").trim().to_owned();
            assert_exec_file(Path::new(&path));
            path
        } else {
            PYTHON3.to_owned()
        }
    })
}

fn assert_exec_file(path: &Path) {
    assert!(path.is_file(), "executable must exist as a regular file: {}", path.display());
    assert!(access(path, Access::EXEC_OK).is_ok(), "executable must be runnable: {}", path.display());
}

fn holder_bin() -> PathBuf {
    let holder = Path::new(env!("CARGO_BIN_EXE_deckhand-core-serve")).with_file_name("deckhand-core");
    assert!(holder.is_file(), "the session holder binary is missing beside deckhand-core-serve; run: cargo build -p deckhand-holder --bin deckhand-core");
    let canonical = fs::canonicalize(&holder).expect("canonicalize holder binary");
    assert_exec_file(&canonical);
    assert_eq!(canonical.file_name().and_then(|n| n.to_str()), Some("deckhand-core"), "unexpected holder executable name: {}", canonical.display());
    canonical
}

fn parse_strict_env(entries: &[String]) -> BTreeMap<&str, &str> {
    let mut vars = BTreeMap::new();
    for entry in entries {
        assert!(!entry.contains('\0'), "env entry must not contain NUL: {entry:?}");
        let (key, val) = entry.split_once('=').unwrap_or_else(|| panic!("malformed env entry without '=': {entry:?}"));
        let mut bytes = key.bytes();
        assert!(bytes.next().is_some_and(|b| b.is_ascii_alphabetic() || b == b'_') && bytes.all(|b| b.is_ascii_alphanumeric() || b == b'_'), "unsafe env key {key:?}");
        assert!(vars.insert(key, val).is_none(), "duplicate env key {key:?}");
    }
    vars
}

/// Throwaway filesystem sandbox, self-limiting stand-in, and exact 6-variable synthetic env.
/// Never reads `System::here()`, `places::account()`, `users_trash()`, or ambient `std::env::vars()`.
struct Sandbox {
    root: PathBuf,
    path_str: String,
    env: BTreeMap<String, String>,
}

impl Sandbox {
    fn new(root: &Path) -> Arc<Self> {
        let python = real_python();
        let root = fs::canonicalize(root).expect("canonicalize sandbox root");
        places::prepare_run(&root.join("r")).expect("prepare_run");
        for sub in ["d", "h", "p", "b", "w"] {
            fs::create_dir_all(root.join(sub)).unwrap();
        }
        // Keep holder `SIGTERM -> end_everything()` teardown crisp in debug builds.
        fs::write(root.join("d/holder-waits.json"), r#"{"end":200,"reap":200}"#).unwrap();
        let stand_in = root.join("b/stand-in");
        fs::write(&stand_in, format!("#!{python} -I\n{STAND_IN_BODY}")).unwrap();
        fs::set_permissions(&stand_in, fs::Permissions::from_mode(0o700)).unwrap();
        assert_exec_file(&stand_in);

        let text = |p: PathBuf| p.to_str().expect("utf8 path").to_owned();
        let path_str = format!("{}:/usr/bin:/bin", text(root.join("b")));
        let env = BTreeMap::from([
            ("HOME".into(), text(root.join("h"))),
            ("LOGNAME".into(), "deckhand-test".into()),
            ("PATH".into(), path_str.clone()),
            ("SHELL".into(), text(stand_in)),
            ("TMPDIR".into(), text(root.join("p"))),
            ("USER".into(), "deckhand-test".into()),
        ]);
        Arc::new(Self { root, path_str, env })
    }

    fn path(&self, sub: &str) -> PathBuf {
        self.root.join(sub)
    }

    fn text(&self, sub: &str) -> String {
        self.path(sub).to_str().expect("utf8 path").to_owned()
    }

    fn assert_contained_cwd(&self, raw_cwd: &str) -> PathBuf {
        assert!(!raw_cwd.is_empty() && !raw_cwd.contains('\0'), "cwd must be non-empty without NUL: {raw_cwd:?}");
        let path = Path::new(raw_cwd);
        assert!(path.is_absolute() && !path.components().any(|c| matches!(c, Component::ParentDir)), "unsafe cwd: {raw_cwd:?}");
        let canonical = fs::canonicalize(path).unwrap_or_else(|e| panic!("cwd must exist inside sandbox ({raw_cwd:?}): {e}"));
        assert!(canonical.is_dir() && canonical.starts_with(&self.root), "canonical cwd {} escapes {}", canonical.display(), self.root.display());
        canonical
    }

    fn assert_base_vars(&self, vars: &BTreeMap<&str, &str>) {
        for (k, expected) in &self.env {
            assert_eq!(vars.get(k.as_str()).copied(), Some(expected.as_str()), "env var {k} mismatch");
        }
        for forbidden in ["ENV", "BASH_ENV", "ZDOTDIR", "IFS", "LD_PRELOAD", "DYLD_INSERT_LIBRARIES"] {
            assert!(!vars.contains_key(forbidden), "forbidden env var {forbidden} must not be set");
        }
    }

    /// Validates the exact closed set of `deckhand_harness` worker probes (`login` env probe and
    /// `find` `command -v` probe) and synthesizes their NUL-delimited outputs without ever
    /// executing a login shell or `/bin/sh`. Any other probe panics fail-closed.
    fn synthetic_look(&self, launch: &Launch) -> Looked {
        const LOGIN_ENV: [&str; 6] = ["HOME", "LOGNAME", "PATH", "SHELL", "TMPDIR", "USER"];
        const USER_ENV: [&str; 11] = ["COLORTERM", "HOME", "LANG", "LOGNAME", "PATH", "PI_HYPERLINKS", "SHELL", "TERM", "TERM_PROGRAM", "TMPDIR", "USER"];
        assert_eq!(launch.role, Role::Stdio, "worker look must use Role::Stdio, got {:?}", launch.role);
        assert_eq!(self.assert_contained_cwd(&launch.cwd), self.path("h"), "worker look cwd must be throwaway HOME");
        let vars = parse_strict_env(&launch.env);
        self.assert_base_vars(&vars);
        let stand_in = self.text("b/stand-in");
        let argv: Vec<&str> = launch.argv.iter().map(String::as_str).collect();
        match argv.as_slice() {
            [exe, "-i", "-l", "-c", script] | [exe, "-l", "-c", script] if *exe == stand_in && *script == EXPECTED_LOGIN_PROBE => {
                assert!(vars.len() == LOGIN_ENV.len() && vars.keys().all(|k| LOGIN_ENV.contains(k)), "unexpected login probe env keys: {:?}", vars.keys().collect::<Vec<_>>());
                let mut out = Vec::from(LOGIN_MARK);
                for (k, v) in &self.env {
                    out.extend_from_slice(k.as_bytes());
                    out.push(b'=');
                    out.extend_from_slice(v.as_bytes());
                    out.push(0);
                }
                out.extend_from_slice(LOGIN_MARK);
                Looked { exit: Exit::Code(0), out, err: vec![], cut: false }
            }
            [exe, "-l", "-c", script]
                if *exe == stand_in
                    && script
                        .strip_prefix(EXPECTED_FIND_PREFIX)
                        .and_then(|s| s.strip_suffix(EXPECTED_FIND_SUFFIX))
                        .is_some_and(|name| !name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))) =>
            {
                assert!(vars.len() == USER_ENV.len() && vars.keys().all(|k| USER_ENV.contains(k)), "unexpected harness find env keys: {:?}", vars.keys().collect::<Vec<_>>());
                let mut out = Vec::from(LOGIN_MARK);
                out.extend_from_slice(b"none\0\0");
                Looked { exit: Exit::Code(0), out, err: vec![], cut: false }
            }
            other => panic!("unexpected worker look argv rejected (fail-closed): {other:?}"),
        }
    }

    fn assert_shell_spawn(&self, launch: &Launch) {
        const ALLOWED: [&str; 13] = ["COLORTERM", "DECKHAND_SOCKET", "DECKHAND_TOKEN", "HOME", "LANG", "LOGNAME", "PATH", "PI_HYPERLINKS", "SHELL", "TERM", "TERM_PROGRAM", "TMPDIR", "USER"];
        assert!(matches!(launch.role, Role::Terminal(_)), "shell spawn must use Role::Terminal, got {:?}", launch.role);
        assert_eq!(launch.argv, vec![self.text("b/stand-in"), "-l".into()], "shell spawn must pin stand-in with -l, got {:?}", launch.argv);
        let exe = fs::canonicalize(&launch.argv[0]).expect("canonicalize spawn executable");
        assert_eq!(exe, self.path("b/stand-in"), "spawn executable must be sandbox stand-in");
        assert_exec_file(&exe);
        assert_eq!(self.assert_contained_cwd(&launch.cwd), self.path("w"), "shell spawn cwd must be canonical sandbox work dir");

        let vars = parse_strict_env(&launch.env);
        self.assert_base_vars(&vars);
        assert!(vars.keys().all(|k| ALLOWED.contains(k)), "unexpected spawn env keys: {:?}", vars.keys().collect::<Vec<_>>());
        if let Some(socket) = vars.get("DECKHAND_SOCKET") {
            let p = Path::new(socket);
            assert!(p.is_absolute() && !p.components().any(|c| matches!(c, Component::ParentDir)), "invalid DECKHAND_SOCKET: {socket:?}");
            let parent = fs::canonicalize(p.parent().expect("socket parent")).expect("canonicalize socket parent");
            assert!(parent == places::run_v2(&self.path("r")) && parent.starts_with(&self.root), "DECKHAND_SOCKET parent escapes sandbox");
        }
        if let Some(token) = vars.get("DECKHAND_TOKEN") {
            assert!(!token.is_empty(), "DECKHAND_TOKEN must not be empty");
        }
    }
}

/// Exclusive owner for `deckhand-core hold` (launched with kernel `alarm(25)`).
/// Never passes its PID to `holder::Link::children`, checks `try_wait()` + `process::born()`
/// before signaling, and refuses to signal on any `Ok(Some(_))` or `Err(_)` (including `ECHILD`).
struct Reap {
    child: Option<Child>,
    started: Option<u64>,
}

impl Reap {
    fn spawn_holder(sandbox: &Sandbox) -> Self {
        let holder_exe = holder_bin();
        let run = sandbox.path("r");
        let run_v2 = places::run_v2(&run);
        // Watch `r/v2` BEFORE spawning the holder so socket creation cannot race ahead of watch setup.
        let (tx, rx) = mpsc::channel();
        let config = Config::default().with_event_kinds(EventKindMask::CORE).with_follow_symlinks(false);
        let mut watcher = RecommendedWatcher::new(move |ev| _ = tx.send(ev), config).expect("watch run_v2");
        watcher.watch(&run_v2, RecursiveMode::NonRecursive).expect("watch run_v2 dir");

        let mut cmd = Command::new(real_python());
        cmd.env_clear()
            .envs(&sandbox.env)
            .current_dir(sandbox.path("h"))
            .args(["-I", "-c", HOLDER_ALARM_WRAPPER])
            .arg(&holder_exe)
            .args(["hold", "--run"])
            .arg(&run)
            .arg("--data")
            .arg(sandbox.path("d"))
            .arg("--again")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::inherit());
        let child = cmd.spawn().expect("spawn deckhand-core via alarm wrapper");
        let mut reap = Self { child: Some(child), started: None };
        reap.started = reap.pid().and_then(process::born);

        let deadline = Instant::now() + SOON;
        loop {
            if reap.started.is_none() {
                reap.started = reap.pid().and_then(process::born);
            }
            if places::holder_sockets(&run).is_ok_and(|s| !s.is_empty()) {
                break;
            }
            if let Some(status) = reap.try_wait() {
                panic!("holder exited early with {status}");
            }
            let left = deadline.saturating_duration_since(Instant::now());
            assert!(!left.is_zero(), "timed out waiting for holder socket in {}", run.display());
            // Event-driven bounded wait: wakes immediately on r/v2 fs events and still catches early exit promptly.
            let _ = rx.recv_timeout(left.min(Duration::from_millis(100)));
        }
        drop(watcher);
        assert!(reap.started.is_some(), "holder birth time unreadable");
        reap
    }

    fn pid(&self) -> Option<Pid> {
        let raw = i32::try_from(self.child.as_ref()?.id()).ok()?;
        Pid::from_raw(raw)
    }

    fn try_wait(&mut self) -> Option<ExitStatus> {
        let child = self.child.as_mut()?;
        match child.try_wait() {
            Ok(Some(status)) => {
                // Clear immediately upon reaping so Drop never targets a reaped PID.
                self.child = None;
                Some(status)
            }
            Ok(None) => None,
            Err(e) => {
                // Unknown/unowned status (e.g. ECHILD): drop handle without signaling.
                self.child = None;
                panic!("try_wait holder failed unexpectedly: {e}");
            }
        }
    }
}

impl Drop for Reap {
    fn drop(&mut self) {
        let Some(mut child) = self.child.take() else { return };
        // Only signal/wait when try_wait positively proves our direct child is still running & unreaped.
        // On Ok(Some(_)) (reaped) or Err(_) (e.g. ECHILD / unknown status), never signal.
        if !matches!(child.try_wait(), Ok(None)) {
            return;
        }
        let Some(pid) = i32::try_from(child.id()).ok().and_then(Pid::from_raw) else { return };
        if !self.started.is_some_and(|born| process::born(pid) == Some(born)) {
            return;
        }
        let _ = process::signal(pid, libc::SIGTERM);
        // Exclusive unreaped ownership: wait synchronously for end_everything() to finish and reap cleanly.
        // Independently bounded by the holder's kernel-enforced alarm(25) preserved across execv and SIG_DFL.
        let _ = child.wait();
    }
}

// ---- Block 2: Default-deny synthetic engine I/O + real holder::Link

struct MemState {
    store: BTreeMap<(String, String), String>,
    revision: u64,
    marked: u64,
    marked_before: Marked,
    disk: disk::Disk,
    links: BTreeMap<LinkId, Outbox>,
    jobs: BTreeMap<Slot, Box<dyn Job>>,
    cancelled: BTreeSet<Slot>,
    refused_startup_index: bool,
    notes: Vec<String>,
    window_pid: ProcessId,
}

impl MemState {
    fn new(sandbox: &Sandbox) -> Rc<RefCell<Self>> {
        let disk = disk::Disk::default();
        disk.folder(sandbox.path("d"));
        disk.folder(sandbox.path("h"));
        disk.folder(sandbox.path("w"));
        disk.folder(places::run_v2(&sandbox.path("r")).join("screens"));
        Rc::new(RefCell::new(Self {
            store: BTreeMap::new(),
            revision: 0,
            marked: 0,
            marked_before: Marked::Nothing,
            disk,
            links: BTreeMap::new(),
            jobs: BTreeMap::new(),
            cancelled: BTreeSet::new(),
            refused_startup_index: false,
            notes: Vec::new(),
            window_pid: ProcessId { pid: 99_001, started: 1 },
        }))
    }
}

struct HybridIo {
    state: Rc<RefCell<MemState>>,
    holder: holder::Link,
    sandbox: Arc<Sandbox>,
}

impl Clock for HybridIo {
    fn now(&self) -> Now {
        let wall = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64);
        Now { mono: Moment(machine::awake()), wall: Wall::at(wall) }
    }
}
impl Chance for HybridIo {
    fn random(&mut self) -> [u8; 32] {
        let mut bytes = [0; 32];
        machine::random(&mut bytes);
        bytes
    }
}
impl Storage for HybridIo {
    fn load(&mut self) -> Result<Found, String> {
        let st = self.state.borrow();
        let rows = st.store.iter().filter(|((t, _), _)| !t.starts_with(FAR)).map(|((t, k), r)| Stored { table: t.clone(), key: k.clone(), row: r.clone() }).collect();
        Ok(Found { rows, revision: st.revision, may_lack: false, marked: st.marked_before })
    }
    fn row(&self, table: &str, key: &str) -> Result<Option<String>, Refusal> {
        Ok(self.state.borrow().store.get(&(table.into(), key.into())).cloned())
    }
    fn commit(&mut self, changes: &[Change], _lasts: Lasts) -> Result<u64, Refusal> {
        let mut st = self.state.borrow_mut();
        for change in changes {
            let key = (change.table.to_string(), change.key.clone());
            match &change.row {
                Some(row) => drop(st.store.insert(key, row.clone())),
                None => drop(st.store.remove(&key)),
            }
        }
        st.revision += 1;
        Ok(st.revision)
    }
}
impl MessageBus for HybridIo {
    fn send(&mut self, to: LinkId, message: Vec<u8>) -> Sent {
        self.state.borrow_mut().links.entry(to).or_default().send(Sending::Message(message))
    }
    fn call(&mut self, to: LinkId, message: Vec<u8>) -> Sent {
        self.state.borrow_mut().links.entry(to).or_default().call(message)
    }
    fn view(&mut self, to: LinkId, message: Vec<u8>, beside: Option<(Channel, Arc<[u8]>)>) -> Sent {
        self.state.borrow_mut().links.entry(to).or_default().view(message, beside.map(|(ch, b)| Sending::Stream(ch, b)))
    }
    fn stream(&mut self, to: LinkId, channel: Channel, bytes: Arc<[u8]>) -> Sent {
        self.state.borrow_mut().links.entry(to).or_default().send(Sending::Stream(channel, bytes))
    }
    fn frame(&mut self, to: LinkId, frame: Vec<u8>) -> Sent {
        self.state.borrow_mut().links.entry(to).or_default().frame(frame)
    }
    fn flows(&self, to: LinkId, beside: usize) -> bool {
        self.state.borrow().links.get(&to).is_none_or(|o| o.flows(beside))
    }
    fn no_views(&mut self, to: LinkId) {
        self.state.borrow_mut().links.entry(to).or_default().no_views();
    }
    fn end_link(&mut self, link: LinkId, last: Vec<u8>) {
        self.state.borrow_mut().links.entry(link).or_default().ends(last);
    }
}
impl Process for HybridIo {
    fn start(&mut self, slot: Slot, job: Box<dyn Job>) {
        assert!(self.state.borrow_mut().jobs.insert(slot, job).is_none(), "duplicate job slot {slot:?}");
    }
    fn cancel(&mut self, slot: Slot) {
        self.state.borrow_mut().cancelled.insert(slot);
    }
    fn guards(&mut self, _all: Vec<Guarded>) {}
    fn own_file(&self, file: &Place, most: usize) -> Result<Option<Vec<u8>>, Refusal> {
        let disk = self.state.borrow().disk.clone();
        match Files::read(&mut disk.files(), file, most, files::Over::Refuse) {
            Err(why) if why.code() == ErrorCode::NotFound => Ok(None),
            came => came.map(|read| Some(read.bytes)),
        }
    }
    fn runs(&self, pid: ProcessId) -> bool {
        pid == self.state.borrow().window_pid
    }
    fn stored(&mut self, mark: Mark) {
        self.state.borrow_mut().marked = mark.revision;
        self.holder.stored(mark);
    }
}
impl Holder for HybridIo {
    fn tell_holder(&mut self, frame: Vec<u8>) {
        {
            let st = self.state.borrow();
            assert_eq!(st.marked, st.revision, "holder told before store mark was recorded");
        }
        let wire = HolderFrame::parse(&frame, false).unwrap_or_else(|e| panic!("unparsed holder frame rejected (len={}): {e:?}", frame.len()));
        let msg = ToHolder::read(&wire).unwrap_or_else(|e| panic!("undecodable ToHolder frame rejected (type={}): {e:?}", wire.number_of_type));
        match msg {
            ToHolder::Spawn { launch, .. } => self.sandbox.assert_shell_spawn(&launch),
            ToHolder::Confirm { .. }
            | ToHolder::Input { .. }
            | ToHolder::CloseInput { .. }
            | ToHolder::InputIfIdle { .. }
            | ToHolder::Resize { .. }
            | ToHolder::Signal { .. }
            | ToHolder::Release { .. }
            | ToHolder::Front { .. }
            | ToHolder::Keep { .. } => {}
            other @ (ToHolder::Hello { .. } | ToHolder::Upgrade { .. } | ToHolder::Stored { .. } | ToHolder::Ping { .. } | ToHolder::Supervise(_) | ToHolder::Goodbye(_) | ToHolder::KeepLock) => {
                panic!("unexpected ToHolder frame from Core rejected (default-deny): {other:?}");
            }
        }
        self.holder.tell_holder(frame);
    }
    fn has_room(&self) -> bool {
        self.holder.has_room()
    }
}
impl Watch for HybridIo {
    fn watches(&mut self, _folders: &BTreeSet<Place>) {}
}
impl Log for HybridIo {
    fn note(&mut self, line: &str) {
        self.state.borrow_mut().notes.push(line.into());
    }
    fn happened(&mut self, _line: &[u8]) {}
}

/// Default-deny worker boundary: runs synchronously on the test thread with zero `catch_unwind`.
struct SyntheticOutside {
    disk: disk::Disk,
    files: Box<dyn Files>,
    sandbox: Arc<Sandbox>,
    cancelled: bool,
}

impl Outside for SyntheticOutside {
    fn files(&mut self) -> &mut dyn Files {
        &mut *self.files
    }
    fn puts_own(&mut self, at: &Place, bytes: &[u8]) -> Result<(), Refusal> {
        self.disk.puts_own(at.path(), bytes).map_err(|_| Refusal::new(ErrorCode::DiskFull, "in-memory disk error"))
    }
    fn look(&mut self, look: &Look) -> Result<Looked, Refusal> {
        Ok(self.sandbox.synthetic_look(look.launch()))
    }
    fn run(&mut self, run: &Run) -> Result<Ran, Refusal> {
        panic!("unexpected Outside::run rejected (default-deny): {run:?}")
    }
    fn git(&mut self, _git: &UsersGit, _within: Duration) -> Box<dyn Git> {
        panic!("unexpected Outside::git rejected (default-deny)")
    }
    fn accounts(&mut self, file: &Place, _change: &mut dyn FnMut(&mut Map<String, Value>) -> bool) -> Result<(), Refusal> {
        panic!("unexpected Outside::accounts({file:?}) rejected (default-deny)")
    }
    fn index(&mut self) -> Result<&mut Index, Refusal> {
        panic!("unexpected Outside::index rejected (default-deny)")
    }
    fn end(&mut self, program: ProcessId) -> Result<(), Refusal> {
        panic!("unexpected Outside::end({program:?}) rejected (default-deny)")
    }
    fn processes(&mut self) -> Result<Vec<Lives>, Refusal> {
        panic!("unexpected Outside::processes rejected (default-deny)")
    }
    fn capture(&mut self, _: &Run, _: &[u8], _: usize) -> Result<deckhand_files::program::Captured, Refusal> {
        panic!("shell fixture must not run external commands")
    }
    fn plugin_host(&mut self) -> Result<PluginHost, Refusal> {
        panic!("shell fixture must not start a plugin host")
    }
    fn tcp_probe(&mut self, _: u16, _: Duration) -> bool {
        panic!("shell fixture must not probe ports")
    }
    fn port_owner(&mut self, _: u16) -> PortBusy {
        panic!("shell fixture must not inspect ports")
    }
    fn service_port_held(&mut self, _: &Place, _: Option<ProcessId>, _: &ServiceReceipt, _: &[u16]) -> bool {
        panic!("shell fixture must not inspect service ports")
    }
    fn service_inspect(&mut self, _: &Place, _: Option<ProcessId>) -> Result<ServiceProcess, Refusal> {
        panic!("shell fixture must not inspect services")
    }
    fn service_attempt(&mut self, _: &Place, _: u64) -> Result<deckhand_holder_wire::launch::Attempt, Refusal> {
        panic!("shell fixture must not prepare service starts")
    }
    fn discard_service_attempt(&mut self, _: &deckhand_holder_wire::launch::Attempt) -> Result<(), Refusal> {
        panic!("shell fixture must not discard service starts")
    }
    fn service_control(&mut self, _: &Place, _: Option<ProcessId>, _: &ServiceReceipt, _: ServiceControl) -> Result<ServiceProcess, Refusal> {
        panic!("shell fixture must not control services")
    }
    fn midnight(&self, at: Wall) -> Wall {
        const DAY: i64 = 24 * 60 * 60 * 1000;
        Wall::at(at.ms().div_euclid(DAY) * DAY)
    }
    fn cancelled(&self) -> bool {
        self.cancelled
    }
}

// ---- Block 3: Single-threaded RealDesk + WireWindow

struct WireWindow {
    link: LinkId,
    run_id: u64,
    seq: u64,
    welcome: Welcome,
    views: Replica,
    messages: Vec<CoreMessage>,
    streams: BTreeMap<Channel, Vec<u8>>,
    snapshots: BTreeSet<Channel>,
    large_views: BTreeMap<Channel, ViewRev>,
}

/// Connects to the sandbox holder socket without handing `Reap`'s child PID to `holder::Link::children`:
/// `Pid::from_raw(0)` is `None`, so `holder::Link::reap()` never calls `waitpid` on any child.
fn holder_looks(run: PathBuf) -> Looks {
    Arc::new(move |_starts, _say| {
        let Some(path) = places::holder_sockets(&run).map_err(|e| Not::IsAway(e.to_string()))?.into_iter().next() else {
            return Ok(None);
        };
        let stream = sock::connect(&path).map_err(|e| Not::IsAway(e.to_string()))?;
        Ok(Some(There { link: stream, who: ProcessId { pid: 0, started: 0 }, child: None }))
    })
}

fn start_core(sandbox: &Arc<Sandbox>, state: Rc<RefCell<MemState>>, run_id: u64) -> (Links, holder::Link, Core, WireWindow) {
    let links = Links::new().expect("Links::new");
    let holder_link = holder::Link::new(holder_looks(sandbox.path("r")), &links, None, WAITS);
    let First::Goes(marked) = holder_link.first(WAITS.holder, || false, |most, want| links.wait(most, want)).expect("holder first") else {
        panic!("holder did not attach cleanly");
    };
    {
        let mut st = state.borrow_mut();
        st.marked_before = marked;
        st.links.clear();
        st.jobs.clear();
        st.cancelled.clear();
        st.refused_startup_index = false;
    }
    let io = HybridIo { state: Rc::clone(&state), holder: holder_link.clone(), sandbox: Arc::clone(sandbox) };
    let socket = places::run_v2(&sandbox.path("r")).join(places::CORE_SOCKET);
    let setup = Setup {
        home: Place::new(&sandbox.text("h")).expect("home"),
        data: Place::new(&sandbox.text("d")).expect("data"),
        home_said: None,
        name: Line::cleaned("test-desk"),
        os: Line::cleaned("linux"),
        arch: Line::cleaned(std::env::consts::ARCH),
        version: None,
        installed: None,
        integrations: None,
        failed_version: None,
        is_tried: false,
        gives_way: false,
        temporary: vec![Place::new(&sandbox.text("p")).expect("tmp")],
        socket: Place::new(socket.to_str().expect("utf8 socket")).expect("socket"),
        boot: "test".into(),
        managed: false,
        runs_without_login: true,
        window: tokens::hash(&Secret::new(WINDOW_TOKEN)),
        large_view: FRAME_BYTES_MAX as usize,
        holder_needs: HOLDER_NEEDS,
        began_with: BeganWith(sandbox.env.clone()),
    };
    let mut core = Core::start(Box::new(io), setup, &deckhand_core::ALL).expect("Core::start");
    while let Some(ev) = holder_link.next() {
        core.turn(Event::Holder(ev)).expect("initial Holder turn");
    }

    let link = LinkId(run_id);
    let window_pid = state.borrow().window_pid;
    core.turn(Event::Opened { link, peer: Peer::Program { line: vec![window_pid], ours: Some(Signed { version: Release::parse("9.9.9") }) } }).expect("Opened");
    let hello = write_hello(&Hello {
        protocol: PROTOCOL,
        client: HelloKind::Window(WindowHello { token: Secret::new(WINDOW_TOKEN) }),
        version: Some(Line::new("9.9.9").unwrap()),
        run: Some(ClientRun { id: ClientId(run_id), received: Count::default() }),
    });
    core.turn(Event::Said { link, bytes: hello }).expect("Hello");
    let Next::Send(Sending::Message(raw)) = state.borrow_mut().links.entry(link).or_default().take() else { panic!("missing Welcome") };
    let Ok(FromCore::Message(CoreMessage::Welcome(welcome))) = read_core(&raw) else { panic!("expected Welcome") };
    let window = WireWindow { link, run_id, seq: 0, welcome, views: Replica::default(), messages: Vec::new(), streams: BTreeMap::new(), snapshots: BTreeSet::new(), large_views: BTreeMap::new() };
    (links, holder_link, core, window)
}

struct LiveCore {
    // Drop order: Core closes its holder link before `holder_link` and `links` drop.
    core: Core,
    holder_link: holder::Link,
    links: Links,
    window: WireWindow,
}

struct RealDesk {
    // Drop order is field declaration order (top-to-bottom):
    // 1. Core and holder link close first while holder and temp root still exist.
    live: Option<LiveCore>,
    // 2. Real holder receives SIGTERM -> end_everything() and is reaped.
    _holder: Reap,
    // 3. In-memory state and sandbox metadata drop next.
    state: Rc<RefCell<MemState>>,
    sandbox: Arc<Sandbox>,
    next_run: u64,
    // 4. Temporary root directory is deleted LAST, strictly after core and holder are gone.
    _root: tempfile::TempDir,
}

impl RealDesk {
    fn start() -> Self {
        let root = tempfile::Builder::new().prefix("dhs").tempdir_in(fs::canonicalize("/tmp").unwrap()).unwrap();
        let sandbox = Sandbox::new(root.path());
        let holder = Reap::spawn_holder(&sandbox);
        let state = MemState::new(&sandbox);
        let (links, holder_link, core, window) = start_core(&sandbox, Rc::clone(&state), 1);
        let mut desk = Self { live: Some(LiveCore { core, holder_link, links, window }), _holder: holder, state, sandbox, next_run: 2, _root: root };
        desk.setup_window();
        desk
    }

    fn live(&self) -> &LiveCore {
        self.live.as_ref().expect("live core")
    }

    fn live_mut(&mut self) -> &mut LiveCore {
        self.live.as_mut().expect("live core")
    }

    fn setup_window(&mut self) {
        let views = [ViewName::Sessions, ViewName::Tabs, ViewName::Panes, ViewName::Confirmations].into_iter().map(|view| Selector::View(OneView { view })).collect();
        self.send(&ClientMessage::ViewSubscribe(ViewSubscribe { views }));
        self.send(&ClientMessage::Panes(Panes { panes: vec![], room: Some(PaneRoom { width: 1200, height: 800, cell_w: 8.0, cell_h: 16.0, around_w: 0.0, around_h: 0.0 }) }));
        self.wait_until(|d| d.live().window.views.views().sessions.is_some() && d.live().window.views.views().tabs.is_some());
        let _: Done = self.call(SetupRefreshShellEnv {});
    }

    fn seed_session(&mut self) -> SessionId {
        let folder = Place::new(&self.sandbox.text("w")).expect("work place");
        let session = self
            .live_mut()
            .core
            .try_unit(|cx| {
                let s = sessions::begin(cx, false);
                sessions::works_in(cx, s, OpenIn { folder, project: None, alone: true });
                Ok(s)
            })
            .expect("try_unit")
            .expect("seed session");
        self.wait_until(|d| d.live().window.views.views().sessions.as_ref().is_some_and(|s| s.0.contains_key(&session)));
        session
    }

    fn restart_core(&mut self) {
        {
            let live = self.live_mut();
            let keeps = live.core.keeps_sessions();
            assert!(keeps, "keep_sessions should default to true");
            live.core.end(Ending::Signal);
            live.holder_link.leave(Some(Leave::Stay), Some(keeps));
            let deadline = Instant::now() + SOON;
            while !live.holder_link.has_left() {
                let left = deadline.saturating_duration_since(Instant::now());
                assert!(!left.is_zero(), "timed out waiting for holder Leave::Stay");
                live.holder_link.wait(Some(left), |most, want| live.links.wait(most, want)).expect("holder leave wait");
                live.holder_link.hear(true);
            }
        }
        // Drop Core #1 cleanly before starting Core #2.
        drop(self.live.take());
        let run_id = self.next_run;
        self.next_run += 1;
        let (links, holder_link, core, window) = start_core(&self.sandbox, Rc::clone(&self.state), run_id);
        self.live = Some(LiveCore { core, holder_link, links, window });
        self.setup_window();
    }

    /// Simulates an abrupt core crash (SIGKILL): drops Core #1 and its holder socket FIRST
    /// without sending `Leave::Stay` so the holder sees abrupt EOF, then starts Core #2 against
    /// the same store and reattaches to the holder.
    fn crash_and_restart_core(&mut self) {
        drop(self.live.take());
        let run_id = self.next_run;
        self.next_run += 1;
        let (links, holder_link, core, window) = start_core(&self.sandbox, Rc::clone(&self.state), run_id);
        self.live = Some(LiveCore { core, holder_link, links, window });
        self.setup_window();
    }

    fn send(&mut self, msg: &ClientMessage) {
        let live = self.live_mut();
        live.core.turn(Event::Said { link: live.window.link, bytes: write(msg) }).expect("ClientMessage turn");
    }

    fn ask(&mut self, command: impl Into<WireCommand>) -> RequestId {
        let id = {
            let w = &mut self.live_mut().window;
            w.seq += 1;
            RequestId { epoch: w.welcome.store_epoch, client: w.run_id, seq: w.seq.into() }
        };
        self.send(&ClientMessage::Command(Request { id, command: command.into() }));
        id
    }

    fn drain_window(&mut self) -> bool {
        let mut any = false;
        let live = self.live.as_mut().expect("live core");
        loop {
            let (next, flows_again) = {
                let mut st = self.state.borrow_mut();
                let outbox = st.links.entry(live.window.link).or_default();
                (outbox.take(), outbox.flows_again())
            };
            if flows_again {
                any = true;
                live.core.turn(Event::Flows { link: live.window.link }).expect("Flows turn");
            }
            match next {
                Next::Nothing => return any,
                Next::AskForView => {
                    any = true;
                    live.core.turn(Event::Room { link: live.window.link }).expect("Room turn");
                }
                Next::Send(Sending::Message(raw)) => {
                    any = true;
                    let FromCore::Message(msg) = read_core(&raw).expect("valid CoreMessage") else { panic!("unexpected non-message FromCore frame") };
                    match msg {
                        CoreMessage::ViewFull(full) => live.window.views.full(full),
                        CoreMessage::ViewDelta(delta) => live.window.views.delta(delta).expect("in-step view delta"),
                        CoreMessage::ViewLarge(large) => drop(live.window.large_views.insert(large.views.channel, large.at)),
                        other => live.window.messages.push(other),
                    }
                }
                Next::Send(Sending::Stream(ch, bytes)) => {
                    any = true;
                    if let Some(at) = live.window.large_views.remove(&ch) {
                        live.window.views.large(at, &bytes).expect("valid large view");
                    }
                }
                Next::Send(Sending::Frame(raw)) => {
                    any = true;
                    let (frame, count) = Frame::split(&raw, FRAME_BYTES_MAX).expect("valid terminal frame").expect("whole terminal frame");
                    assert_eq!(count, raw.len(), "trailing bytes in Outbox terminal frame");
                    match frame {
                        Frame::Snapshot { channel, bytes, .. } => {
                            live.window.snapshots.insert(channel);
                            if !bytes.is_empty() {
                                live.core.turn(Event::OnChannel { link: live.window.link, channel, said: OnChannel::Took(bytes.len() as u32) }).expect("OnChannel::Took");
                            }
                        }
                        Frame::Data { channel, bytes, .. } => {
                            live.window.streams.entry(channel).or_default().extend_from_slice(bytes);
                            if !bytes.is_empty() {
                                live.core.turn(Event::OnChannel { link: live.window.link, channel, said: OnChannel::Took(bytes.len() as u32) }).expect("OnChannel::Took");
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
    }

    fn pump_once(&mut self, deadline: Instant) {
        let mut progressed = false;
        while let Some((slot, job)) = { self.state.borrow_mut().jobs.pop_first() } {
            progressed = true;
            let cancelled = self.state.borrow_mut().cancelled.remove(&slot);
            let disk = self.state.borrow().disk.clone();
            let files = Box::new(disk.files());
            let mut outside = SyntheticOutside { disk, files, sandbox: Arc::clone(&self.sandbox), cancelled };
            let made = if slot.pool == Pool::Index {
                // The first memory index build starts with the core. As with an unreadable index in
                // the engine tests, refuse that job before it can open any database.
                assert!(format!("{job:?}").starts_with("Build { does: Begins { owed: Owed {"), "unexpected index job");
                assert!(!self.state.borrow().refused_startup_index, "unexpected second index job");
                self.state.borrow_mut().refused_startup_index = true;
                Err(Refusal::new(ErrorCode::NotReadable, "The synthetic desk has no memory index."))
            } else {
                job.run(&mut outside)
            };
            self.live_mut().core.turn(Event::Done { slot, made }).expect("Done turn");
        }
        loop {
            let ev = self.live_mut().holder_link.next();
            let Some(ev) = ev else { break };
            progressed = true;
            self.live_mut().core.turn(Event::Holder(ev)).expect("Holder turn");
        }
        progressed |= self.drain_window();
        if self.live().core.next_deadline().is_some_and(|at| at <= Moment(machine::awake())) {
            progressed = true;
            self.live_mut().core.turn(Event::Deadline).expect("Deadline turn");
        }
        if progressed {
            return;
        }
        let left = deadline.saturating_duration_since(Instant::now());
        assert!(!left.is_zero(), "timed out waiting for core/holder progress");
        let live = self.live_mut();
        let wait_for = live.core.next_deadline().map_or(left, |at| at.since(Moment(machine::awake())).min(left));
        live.holder_link.wait(Some(wait_for), |most, want| live.links.wait(most, want)).expect("holder wait");
        live.holder_link.hear(true);
    }

    fn wait_until(&mut self, mut pred: impl FnMut(&Self) -> bool) {
        let deadline = Instant::now() + SOON;
        while !pred(self) {
            self.pump_once(deadline);
        }
    }

    fn wait_final(&mut self, id: RequestId) -> Final {
        let deadline = Instant::now() + SOON;
        loop {
            if let Some(pos) = self.live().window.messages.iter().position(|m| match m {
                CoreMessage::Result(ResultMessage { id: mid, result: Said::Final(_), .. }) | CoreMessage::Finished(Finished { id: mid, .. }) => *mid == id,
                _ => false,
            }) {
                return match self.live_mut().window.messages.remove(pos) {
                    CoreMessage::Result(ResultMessage { result: Said::Final(f), .. }) => f.answer,
                    CoreMessage::Finished(Finished { answer, .. }) => answer,
                    _ => unreachable!(),
                };
            }
            self.pump_once(deadline);
        }
    }

    fn call<C: CommandArgs + Into<WireCommand>>(&mut self, command: C) -> C::Reply {
        let id = self.ask(command);
        self.wait_final(id).read::<C>().unwrap_or_else(|e| panic!("command {} failed: {e:?}", C::NAME))
    }

    fn wait_confirmation(&mut self, id: RequestId) -> NeedsConfirmation {
        let deadline = Instant::now() + SOON;
        loop {
            if let Some(pos) = self.live().window.messages.iter().position(|m| matches!(m, CoreMessage::Result(ResultMessage { id: mid, result: Said::NeedsConfirmation(_), .. }) if *mid == id)) {
                let CoreMessage::Result(ResultMessage { result: Said::NeedsConfirmation(needs), .. }) = self.live_mut().window.messages.remove(pos) else { unreachable!() };
                return needs;
            }
            self.pump_once(deadline);
        }
    }

    fn wait_refusal(&mut self, id: RequestId) -> ErrorCode {
        match self.wait_final(id) {
            Final::Refused(r) => r.refusal.code(),
            other => panic!("expected refusal for {id:?}, got {other:?}"),
        }
    }

    fn attach_terminal(&mut self, tab: TabId, attach_no: u32) -> Channel {
        self.send(&ClientMessage::TerminalAttach(TerminalAttach { tab, attach: attach_no.into(), formats: vec![PictureFormat::Vt], have: None }));
        let deadline = Instant::now() + SOON;
        let channel = loop {
            if let Some(pos) = self.live().window.messages.iter().position(|m| matches!(m, CoreMessage::TerminalAttached(a) if a.tab == tab)) {
                let live = self.live_mut();
                let CoreMessage::TerminalAttached(attached) = live.window.messages.remove(pos) else { unreachable!() };
                live.window.streams.entry(attached.channel).or_default();
                live.core.turn(Event::OnChannel { link: live.window.link, channel: attached.channel, said: OnChannel::Took(256 * 1024) }).expect("initial credit");
                break attached.channel;
            }
            self.pump_once(deadline);
        };
        // Wait for the initial VT snapshot before returning so subsequent TerminalSendText output
        // always arrives as clean Frame::Data rather than being folded into the snapshot.
        self.wait_until(|d| d.live().window.snapshots.contains(&channel));
        channel
    }

    fn wait_line(&mut self, channel: Channel, prefix: &str) -> String {
        self.wait_until(|d| d.live().window.streams.get(&channel).is_some_and(|b| complete_line(&String::from_utf8_lossy(b), prefix).is_some()));
        complete_line(&String::from_utf8_lossy(&self.live().window.streams[&channel]), prefix).expect("complete line").to_owned()
    }

    fn wait_output(&mut self, channel: Channel, needle: &str) {
        self.wait_until(|d| d.live().window.streams.get(&channel).is_some_and(|b| String::from_utf8_lossy(b).contains(needle)));
    }

    fn shell_tab(&self, tab: TabId) -> Option<(ShellState, Option<&Line>)> {
        match &self.live().window.views.views().tabs.as_ref()?.0.get(&tab)?.shows {
            TabShows::Shell(s) => Some((s.state, s.program.as_ref())),
            _ => None,
        }
    }
}

fn complete_line<'a>(haystack: &'a str, prefix: &str) -> Option<&'a str> {
    haystack.split_inclusive('\n').filter_map(|s| s.strip_suffix('\n')).map(|l| l.trim_end_matches('\r')).find(|l| l.starts_with(prefix))
}

// ---- Block 4: Focused real-holder + real-PTY tests

#[test]
fn real_holder_opens_shell_streams_pty_and_closes_by_prompt() {
    let mut desk = RealDesk::start();
    let session = desk.seed_session();

    // 1. Open a shell tab in the real holder and attach to its PTY stream.
    let shell: TabReply = desk.call(ShellOpen { session, folder: None, pane: None, size: None });
    let ch = desk.attach_terminal(shell.tab, 1);

    // 2. Verify full post-execve environment, CWD, and zero unexpected env keys inside the live PTY process.
    let _: Done = desk.call(TerminalSendText { tab: shell.tab, text: Text::new("ENV").unwrap(), submit: Some(true), generated: None });
    let env_line = desk.wait_line(ch, "ENV_OK ");
    let expected = format!(
        "ENV_OK HOME={} SHELL={} PATH={} TMPDIR={} USER=deckhand-test LOGNAME=deckhand-test CWD={} EXTRA=",
        desk.sandbox.text("h"),
        desk.sandbox.text("b/stand-in"),
        desk.sandbox.path_str,
        desk.sandbox.text("p"),
        desk.sandbox.text("w"),
    );
    assert_eq!(env_line, expected, "live PTY process env/cwd mismatch");

    // 3. The submitted command is running without a foreground child; the stand-in also reports OSC 133;C.
    let _: Done = desk.call(TerminalSendText { tab: shell.tab, text: Text::new("OSC_C").unwrap(), submit: Some(true), generated: None });
    desk.wait_output(ch, "RUN_MARK");
    desk.wait_until(|d| d.shell_tab(shell.tab).is_some_and(|(state, _)| state == ShellState::Running));
    assert_eq!(desk.shell_tab(shell.tab).and_then(|(_, prog)| prog), None, "the stand-in has no foreground child");

    let close_running = desk.ask(TabClose { tab: shell.tab, comments: None, unsaved: None });
    let needs = desk.wait_confirmation(close_running);
    let _: Done = desk.call(ConfirmCancel { ask: needs.ask });
    assert_eq!(desk.wait_refusal(close_running), ErrorCode::Declined);
    assert!(desk.live().window.views.views().tabs.as_ref().unwrap().0.contains_key(&shell.tab), "cancelled TabClose must keep shell tab");

    // 4. Emit OSC 133;A -> AtPrompt: TabClose closes immediately without confirmation.
    let _: Done = desk.call(TerminalSendText { tab: shell.tab, text: Text::new("OSC_A").unwrap(), submit: Some(true), generated: None });
    desk.wait_output(ch, "PROMPT_MARK");
    desk.wait_until(|d| d.shell_tab(shell.tab).is_some_and(|(state, _)| state == ShellState::AtPrompt));

    let _: Done = desk.call(TabClose { tab: shell.tab, comments: None, unsaved: None });
    desk.wait_until(|d| !d.live().window.views.views().tabs.as_ref().unwrap().0.contains_key(&shell.tab));
}

#[test]
fn real_holder_survives_core_restart_with_live_shell() {
    let mut desk = RealDesk::start();
    let session = desk.seed_session();

    // 1. Open the PTY stand-in and record its live OS PID before core restart.
    let shell: TabReply = desk.call(ShellOpen { session, folder: None, pane: None, size: None });
    let ch1 = desk.attach_terminal(shell.tab, 1);
    let _: Done = desk.call(TerminalSendText { tab: shell.tab, text: Text::new("PID_1").unwrap(), submit: Some(true), generated: None });
    let pid_before = desk.wait_line(ch1, "PID_1=").strip_prefix("PID_1=").expect("pid_1").to_owned();
    assert!(!pid_before.is_empty() && pid_before.bytes().all(|b| b.is_ascii_digit()), "invalid pid_before: {pid_before:?}");

    // 2. Cleanly stop Core #1 (Leave::Stay) while the real holder & live PTY stand-in stay alive,
    //    then start Core #2 from the same in-memory store and reattach to the real holder.
    desk.restart_core();
    desk.wait_until(|d| d.live().window.views.views().tabs.as_ref().is_some_and(|t| t.0.contains_key(&shell.tab)));

    // 3. Reattach to the surviving terminal and confirm the exact same OS process answers post-restart
    //    (distinct PID_2 marker ensures it cannot false-match pre-restart snapshot replay).
    let ch2 = desk.attach_terminal(shell.tab, 1);
    let _: Done = desk.call(TerminalSendText { tab: shell.tab, text: Text::new("PID_2").unwrap(), submit: Some(true), generated: None });
    let pid_after = desk.wait_line(ch2, "PID_2=").strip_prefix("PID_2=").expect("pid_2").to_owned();
    assert_eq!(pid_before, pid_after, "PTY process must survive core restart intact");

    // 4. Emit OSC 133;A and close the entire session cleanly.
    let _: Done = desk.call(TerminalSendText { tab: shell.tab, text: Text::new("OSC_A").unwrap(), submit: Some(true), generated: None });
    desk.wait_output(ch2, "PROMPT_MARK");
    desk.wait_until(|d| d.shell_tab(shell.tab).is_some_and(|(state, _)| state == ShellState::AtPrompt));
    let _: Done = desk.call(SessionClose { session, comments: None, unsaved: None });
    desk.wait_until(|d| !d.live().window.views.views().sessions.as_ref().unwrap().0.contains_key(&session));
}

#[test]
fn real_holder_survives_abrupt_core_crash_and_tracks_split_and_resize() {
    let mut desk = RealDesk::start();
    let session = desk.seed_session();

    // 1. Open first shell, then split its pane with a second shell using StartSize::NotLaidOut.
    let first: TabReply = desk.call(ShellOpen { session, folder: None, pane: None, size: None });
    let first_pane = desk.live_mut().core.try_unit(|cx| Ok(cx.model[sessions::Sessions].layout(session)?.pane_of(first.tab).expect("first pane"))).expect("try_unit").expect("layout");

    let split_req = desk.ask(PaneSplit { direction: Direction::Right, content: PaneContent::Shell(NewShell { size: Some(StartSize::NotLaidOut) }), pane: Some(first_pane), focus: Some(true) });
    // Wait for the provisional split pane/tab to appear, then report its laid-out grid (70x30).
    desk.wait_until(|d| d.live().window.views.views().tabs.as_ref().is_some_and(|t| t.0.len() == 2));
    let split_tab = *desk.live().window.views.views().tabs.as_ref().unwrap().0.keys().find(|&&t| t != first.tab).expect("split tab");
    let split_pane = desk.live_mut().core.try_unit(|cx| Ok(cx.model[sessions::Sessions].layout(session)?.pane_of(split_tab).expect("split pane"))).expect("try_unit").expect("layout");
    desk.send(&ClientMessage::Panes(Panes {
        panes: vec![PaneSize { pane: split_pane, grid: Grid { cols: 70, rows: 30, width: 560, height: 480 } }],
        room: Some(PaneRoom { width: 1200, height: 800, cell_w: 8.0, cell_h: 16.0, around_w: 0.0, around_h: 0.0 }),
    }));
    let split_reply: PaneReply = desk.wait_final(split_req).read::<PaneSplit>().expect("PaneSplit reply");
    assert_eq!(split_reply.tab, Some(split_tab));

    // 2. Verify the real PTY started at the split leaf grid size (70x30) and record its OS PID.
    let ch = desk.attach_terminal(split_tab, 1);
    let _: Done = desk.call(TerminalSendText { tab: split_tab, text: Text::new("SIZE_1").unwrap(), submit: Some(true), generated: None });
    assert_eq!(desk.wait_line(ch, "SIZE_1="), "SIZE_1=70x30", "split shell must start at reported leaf grid size");
    let _: Done = desk.call(TerminalSendText { tab: split_tab, text: Text::new("PID_1").unwrap(), submit: Some(true), generated: None });
    let pid_before = desk.wait_line(ch, "PID_1=").strip_prefix("PID_1=").expect("pid_1").to_owned();

    // 3. Simulate a font/layout resize on the attached terminal channel (110x35) and verify the live PTY updates!
    {
        let live = desk.live_mut();
        live.core.turn(Event::OnChannel { link: live.window.link, channel: ch, said: OnChannel::Fits(Grid { cols: 110, rows: 35, width: 880, height: 560 }) }).expect("OnChannel::Fits");
    }
    // Send SIZE_2 after the resize frame has been flushed to the holder (ordered on the same holder socket).
    let _: Done = desk.call(TerminalSendText { tab: split_tab, text: Text::new("SIZE_2").unwrap(), submit: Some(true), generated: None });
    assert_eq!(desk.wait_line(ch, "SIZE_2="), "SIZE_2=110x35", "font/pane resize must propagate to real PTY");

    // With a new font the same pane has a different grid. Start another child there, not just a resize.
    desk.send(&ClientMessage::Panes(Panes {
        panes: vec![PaneSize { pane: split_pane, grid: Grid { cols: 88, rows: 28, width: 880, height: 560 } }],
        room: Some(PaneRoom { width: 1800, height: 900, cell_w: 10.0, cell_h: 20.0, around_w: 0.0, around_h: 0.0 }),
    }));
    let next: TabReply = desk.call(ShellOpen { session, folder: None, pane: Some(split_pane), size: Some(StartSize::NotLaidOut) });
    assert_ne!(next.tab, split_tab);
    let next_ch = desk.attach_terminal(next.tab, 2);
    let _: Done = desk.call(TerminalSendText { tab: next.tab, text: Text::new("SIZE_1").unwrap(), submit: Some(true), generated: None });
    assert_eq!(desk.wait_line(next_ch, "SIZE_1="), "SIZE_1=88x28");
    let _: Done = desk.call(TerminalSendText { tab: next.tab, text: Text::new("OSC_A").unwrap(), submit: Some(true), generated: None });
    desk.wait_output(next_ch, "PROMPT_MARK");
    desk.wait_until(|d| d.shell_tab(next.tab).is_some_and(|(state, _)| state == ShellState::AtPrompt));
    let _: Done = desk.call(TabClose { tab: next.tab, comments: None, unsaved: None });

    // 4. Crash Core #1 abruptly (NO Leave::Stay!) -> Core #2 reconnects and the exact same PTY survives!
    desk.crash_and_restart_core();
    desk.wait_until(|d| d.live().window.views.views().tabs.as_ref().is_some_and(|t| t.0.contains_key(&split_tab)));
    let ch2 = desk.attach_terminal(split_tab, 1);
    let _: Done = desk.call(TerminalSendText { tab: split_tab, text: Text::new("PID_2").unwrap(), submit: Some(true), generated: None });
    let pid_after = desk.wait_line(ch2, "PID_2=").strip_prefix("PID_2=").expect("pid_2").to_owned();
    assert_eq!(pid_before, pid_after, "PTY process must survive abrupt core crash without Leave::Stay");

    // 5. Mark both shells AtPrompt and close the session cleanly.
    let ch_first = desk.attach_terminal(first.tab, 2);
    let _: Done = desk.call(TerminalSendText { tab: first.tab, text: Text::new("OSC_A").unwrap(), submit: Some(true), generated: None });
    desk.wait_output(ch_first, "PROMPT_MARK");
    let _: Done = desk.call(TerminalSendText { tab: split_tab, text: Text::new("OSC_A").unwrap(), submit: Some(true), generated: None });
    desk.wait_output(ch2, "PROMPT_MARK");
    desk.wait_until(|d| d.shell_tab(first.tab).is_some_and(|(s, _)| s == ShellState::AtPrompt) && d.shell_tab(split_tab).is_some_and(|(s, _)| s == ShellState::AtPrompt));
    let _: Done = desk.call(SessionClose { session, comments: None, unsaved: None });
    desk.wait_until(|d| !d.live().window.views.views().sessions.as_ref().unwrap().0.contains_key(&session));
}
