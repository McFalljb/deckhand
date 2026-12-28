//! A window's client opens a shell in a real holder: real `deckhand-core` holder +
//! real core (`deckhand_serve::io::World` with SQLite, workers, watcher, and `holder::Link`)
//! over real Unix sockets and PTYs.
#![cfg(any(target_os = "macos", target_os = "linux"))]

use std::{
    any::Any,
    collections::{BTreeMap, BTreeSet},
    fs::{self, File},
    io::{ErrorKind, Read, Write},
    os::{fd::AsFd, unix::process::CommandExt},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use deckhand_core::{
    engine::{
        HOLDER_NEEDS, Setup,
        io::{
            BeganWith, Chance, Clock, Effect, Found, Guarded, Holder, Job, Lasts, LinkId, Lives, Log, Look, Looked, Mark, MessageBus, Now, Outside, Peer, Process, ProcessId, Run, Sent, Signed, Slot,
            Storage, UsersGit, Watch,
            files::Files,
            git::{Git, Ran},
        },
    },
    model::{place::Place, rows::Change},
};
use deckhand_files::{credentials::Places, sqlite::memory::Index, system::Trash};
use deckhand_holder_wire::{
    Moment,
    frame::{Frame as HolderFrame, Type as HolderType},
    launch::Launch,
    message::{Leave, ToHolder},
};
use deckhand_os::{machine, places, poll, process, sock, wake::Waker};
use deckhand_protocol::{
    command::{
        Command as WireCommand, CommandArgs,
        desk::{ConfirmCancel, Done, SessionClose, SetupRefreshShellEnv, ShellOpen, TabClose, TabReply, TerminalSendText},
        files::{DockCreate, DockMethod, DockReply, DockResource},
    },
    error::{ErrorCode, Refusal},
    frame::{Channel, Frame},
    hello::{Client as HelloKind, ClientRun, Hello, Welcome, WindowHello, write_hello},
    id::{ClientId, RequestId, TabId},
    limits::FRAME_BYTES_MAX,
    message::{
        ClientMessage, CoreMessage, Final, Finished, FromCore, NeedsConfirmation, PaneRoom, Panes, PictureFormat, Request, ResultMessage, Said, TerminalAttach, ViewSubscribe, read_core, write,
    },
    number::Count,
    text::{FileArg, Line, Secret, Text, Wall},
    version::{PROTOCOL, Release},
    view::{OneView, Replica, Selector, ShellState, TabShows, ViewName},
};
use deckhand_serve::{
    holder::{self, First, Looks, Not, There},
    io::{HolderLink, World, logs::Logs, programs, store::Store, watch::Eyes, workers::Workers},
    launch::system::WAITS,
    link::{Around, ByteStream, Door, End, Instead, Parts, serve, the_lock},
};
use notify::{Config, EventKindMask, RecommendedWatcher, RecursiveMode, Watcher};
use serde_json::{Map, Value};

const SOON: Duration = Duration::from_secs(30);
const CREDIT_CHUNK: u32 = 256 * 1024;

/// A child process in its own process group. Dropping it sends `SIGKILL` to the whole group
/// and reaps the child so no holder or shell process ever outlives a test.
struct GroupChild {
    child: Option<Child>,
    pgid: libc::pid_t,
}

impl GroupChild {
    fn spawn(mut command: Command) -> Self {
        command.process_group(0).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::inherit());
        let child = command.spawn().expect("spawn child binary");
        let pgid = child.id() as libc::pid_t;
        Self { child: Some(child), pgid }
    }
}

impl Drop for GroupChild {
    fn drop(&mut self) {
        if let Some(mut child) = self.child.take() {
            // SAFETY: killing the process group we spawned with process_group(0).
            unsafe { libc::kill(-self.pgid, libc::SIGKILL) };
            let _ = child.wait();
        }
    }
}

fn holder_bin() -> PathBuf {
    let holder = Path::new(env!("CARGO_BIN_EXE_deckhand-core-serve")).with_file_name("deckhand-core");
    assert!(holder.exists(), "the session holder binary is missing beside deckhand-core-serve; run: cargo build -p deckhand-holder --bin deckhand-core");
    holder
}

fn this_process() -> ProcessId {
    let pid = rustix::process::getpid();
    ProcessId { pid: pid.as_raw_nonzero().get() as u32, started: process::born(pid).unwrap() }
}

/// Fresh throwaway filesystem and minimal environment for one test.
/// Never reads `System::here()`, `places::account()`, `users_trash()`, or ambient `std::env::vars()`.
#[derive(Debug)]
struct Sandbox {
    root_str: String,
    run: PathBuf,
    data: PathBuf,
    data_str: String,
    home: PathBuf,
    home_str: String,
    tmp_str: String,
    trash: PathBuf,
    path_str: String,
    work: PathBuf,
    env: BTreeMap<String, String>,
}

impl Sandbox {
    fn new(root: &Path) -> Arc<Self> {
        let root_str = root.to_str().expect("utf8 root").to_owned();
        let run = root.join("r");
        let data = root.join("d");
        let home = root.join("h");
        let tmp = root.join("p");
        let trash = root.join("t");
        let bin = root.join("b");
        let work = root.join("w");
        places::prepare_run(&run).expect("prepare_run");
        for dir in [&data, &home, &tmp, &trash, &bin, &work] {
            fs::create_dir_all(dir).unwrap();
        }
        fs::write(work.join("note.txt"), "hello real holder\n").unwrap();

        let data_str = data.to_str().expect("utf8 data").to_owned();
        let home_str = home.to_str().expect("utf8 home").to_owned();
        let tmp_str = tmp.to_str().expect("utf8 tmp").to_owned();
        let bin_str = bin.to_str().expect("utf8 bin").to_owned();
        // Including the empty throwaway `bin` dir keeps `PATH` non-bare so `harness::login`
        // skips probing host `node::USUAL` directories (`/opt/homebrew/bin`, `/nix/...`, etc.).
        let path_str = format!("{bin_str}:/usr/bin:/bin");
        let env = BTreeMap::from([
            ("HOME".into(), home_str.clone()),
            ("LOGNAME".into(), "deckhand-test".into()),
            ("PATH".into(), path_str.clone()),
            ("SHELL".into(), "/bin/sh".into()),
            ("TMPDIR".into(), tmp_str.clone()),
            ("USER".into(), "deckhand-test".into()),
        ]);
        Arc::new(Self { root_str, run, data, data_str, home, home_str, tmp_str, trash, path_str, work, env })
    }

    fn assert_minimal_vars(&self, entries: &[String]) {
        let vars: BTreeMap<&str, &str> = entries.iter().filter_map(|e| e.split_once('=')).collect();
        assert_eq!(vars.get("HOME").copied(), Some(self.home_str.as_str()), "HOME must be throwaway home");
        assert_eq!(vars.get("SHELL").copied(), Some("/bin/sh"), "SHELL must be pinned /bin/sh");
        assert_eq!(vars.get("PATH").copied(), Some(self.path_str.as_str()), "PATH must stay strictly minimal");
        assert_eq!(vars.get("TMPDIR").copied(), Some(self.tmp_str.as_str()), "TMPDIR must be throwaway tmp");
        assert_eq!(vars.get("USER").copied(), Some("deckhand-test"));
        assert_eq!(vars.get("LOGNAME").copied(), Some("deckhand-test"));
        for forbidden in ["ENV", "BASH_ENV", "ZDOTDIR"] {
            assert!(!vars.contains_key(forbidden), "shell startup var {forbidden} must not be set");
        }
    }

    fn assert_look_launch(&self, launch: &Launch) {
        assert_eq!(launch.argv.first().map(String::as_str), Some("/bin/sh"), "env probe must use pinned /bin/sh, got {:?}", launch.argv);
        assert_eq!(launch.cwd, self.home_str, "env probe must run inside throwaway HOME");
        self.assert_minimal_vars(&launch.env);
    }

    fn assert_shell_spawn(&self, launch: &Launch) {
        assert_eq!(launch.argv, vec!["/bin/sh".to_owned()], "shell spawn must pin non-login /bin/sh without -l/-i, got {:?}", launch.argv);
        assert!(launch.cwd.starts_with(&self.root_str), "shell cwd must stay inside throwaway root, got {}", launch.cwd);
        self.assert_minimal_vars(&launch.env);
    }
}

/// Wraps the real `World` to enforce fixture isolation at both the worker `Outside::look` boundary
/// (stripping `-i`/`-l` so `/bin/sh -c` never sources `/etc/profile` or any login file) and the
/// holder `ToHolder::Spawn` wire boundary (proving every shell spawn uses pinned `/bin/sh` and
/// throwaway `HOME`/`PATH`/`TMPDIR`, regardless of the parent process's `HOME` or login shell).
struct IsolatedWorld<B, H> {
    inner: World<B, H>,
    sandbox: Arc<Sandbox>,
}

impl<B, H> Clock for IsolatedWorld<B, H> {
    fn now(&self) -> Now {
        self.inner.now()
    }
}

impl<B, H> Chance for IsolatedWorld<B, H> {
    fn random(&mut self) -> [u8; 32] {
        self.inner.random()
    }
}

impl<B, H> Storage for IsolatedWorld<B, H> {
    fn load(&mut self) -> Result<Found, String> {
        self.inner.load()
    }
    fn row(&self, table: &str, key: &str) -> Result<Option<String>, Refusal> {
        self.inner.row(table, key)
    }
    fn commit(&mut self, changes: &[Change], lasts: Lasts) -> Result<u64, Refusal> {
        self.inner.commit(changes, lasts)
    }
}

impl<B: MessageBus, H> MessageBus for IsolatedWorld<B, H> {
    fn send(&mut self, to: LinkId, message: Vec<u8>) -> Sent {
        self.inner.send(to, message)
    }
    fn call(&mut self, to: LinkId, message: Vec<u8>) -> Sent {
        self.inner.call(to, message)
    }
    fn view(&mut self, to: LinkId, message: Vec<u8>, beside: Option<(Channel, Arc<[u8]>)>) -> Sent {
        self.inner.view(to, message, beside)
    }
    fn stream(&mut self, to: LinkId, channel: Channel, bytes: Arc<[u8]>) -> Sent {
        self.inner.stream(to, channel, bytes)
    }
    fn frame(&mut self, to: LinkId, frame: Vec<u8>) -> Sent {
        self.inner.frame(to, frame)
    }
    fn flows(&self, to: LinkId, beside: usize) -> bool {
        self.inner.flows(to, beside)
    }
    fn no_views(&mut self, to: LinkId) {
        self.inner.no_views(to);
    }
    fn end_link(&mut self, link: LinkId, last: Vec<u8>) {
        self.inner.end_link(link, last);
    }
}

impl<B, H: HolderLink> Process for IsolatedWorld<B, H> {
    fn start(&mut self, slot: Slot, job: Box<dyn Job>) {
        self.inner.start(slot, Box::new(CleanJob { inner: job, sandbox: self.sandbox.clone() }));
    }
    fn cancel(&mut self, slot: Slot) {
        self.inner.cancel(slot);
    }
    fn guards(&mut self, all: Vec<Guarded>) {
        self.inner.guards(all);
    }
    fn own_file(&self, file: &Place, most: usize) -> Result<Option<Vec<u8>>, Refusal> {
        self.inner.own_file(file, most)
    }
    fn runs(&self, process: ProcessId) -> bool {
        self.inner.runs(process)
    }
    fn stored(&mut self, mark: Mark) {
        self.inner.stored(mark);
    }
}

impl<B, H: HolderLink> Holder for IsolatedWorld<B, H> {
    fn tell_holder(&mut self, frame: Vec<u8>) {
        if let Ok(wire) = HolderFrame::parse(&frame, false)
            && wire.number_of_type == HolderType::Spawn as u8
        {
            let ToHolder::Spawn { launch, .. } = ToHolder::read(&wire).expect("valid Spawn frame") else { unreachable!() };
            self.sandbox.assert_shell_spawn(&launch);
        }
        self.inner.tell_holder(frame);
    }
    fn has_room(&self) -> bool {
        self.inner.has_room()
    }
}

impl<B, H> Watch for IsolatedWorld<B, H> {
    fn watches(&mut self, folders: &BTreeSet<Place>) {
        self.inner.watches(folders);
    }
}

impl<B, H> Log for IsolatedWorld<B, H> {
    fn note(&mut self, line: &str) {
        self.inner.note(line);
    }
    fn happened(&mut self, line: &[u8]) {
        self.inner.happened(line);
    }
    fn leaves(&mut self, effect: Effect, request: Option<RequestId>) {
        self.inner.leaves(effect, request);
    }
}

#[derive(Debug)]
struct CleanJob {
    inner: Box<dyn Job>,
    sandbox: Arc<Sandbox>,
}

impl Job for CleanJob {
    fn run(self: Box<Self>, outside: &mut dyn Outside) -> Result<Box<dyn Any + Send>, Refusal> {
        self.inner.run(&mut CleanOutside { inner: outside, sandbox: self.sandbox })
    }
    fn as_any(&self) -> &dyn Any {
        self.inner.as_any()
    }
    fn is(&self, other: &dyn Job) -> bool {
        self.inner.is(other)
    }
}

struct CleanOutside<'a> {
    inner: &'a mut dyn Outside,
    sandbox: Arc<Sandbox>,
}

impl Outside for CleanOutside<'_> {
    fn files(&mut self) -> &mut dyn Files {
        self.inner.files()
    }
    fn puts_own(&mut self, at: &Place, bytes: &[u8]) -> Result<(), Refusal> {
        self.inner.puts_own(at, bytes)
    }
    fn accounts(&mut self, file: &Place, change: &mut dyn FnMut(&mut Map<String, Value>) -> bool) -> Result<(), Refusal> {
        self.inner.accounts(file, change)
    }
    fn index(&mut self) -> Result<&mut Index, Refusal> {
        self.inner.index()
    }
    fn look(&mut self, look: &Look) -> Result<Looked, Refusal> {
        let mut launch = look.launch().clone();
        self.sandbox.assert_look_launch(&launch);
        // Strip `-i`/`-l` from the `/bin/sh` probe so it never sources `/etc/profile`,
        // `/etc/bashrc`, `/etc/profile.d/*`, or any user/system login file.
        if launch.argv.len() >= 3 && launch.argv[0] == "/bin/sh" {
            let script = launch.argv.last().cloned().expect("script arg");
            if launch.argv[1..launch.argv.len() - 1].iter().any(|arg| arg == "-c") {
                launch.argv = vec!["/bin/sh".into(), "-c".into(), script];
            }
        }
        let stop = AtomicBool::new(self.inner.cancelled());
        programs::look(&launch, &stop)
    }
    fn run(&mut self, run: &Run) -> Result<Ran, Refusal> {
        self.inner.run(run)
    }
    fn git(&mut self, git: &UsersGit, within: Duration) -> Box<dyn Git> {
        self.inner.git(git, within)
    }
    fn end(&mut self, program: ProcessId) -> Result<(), Refusal> {
        self.inner.end(program)
    }
    fn processes(&mut self) -> Result<Vec<Lives>, Refusal> {
        self.inner.processes()
    }
    fn midnight(&self, at: Wall) -> Wall {
        self.inner.midnight(at)
    }
    fn cancelled(&self) -> bool {
        self.inner.cancelled()
    }
}

struct RunningCore {
    door: Door,
    waker: Waker,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<Result<End, String>>>,
}

impl RunningCore {
    fn spawn(sandbox: Arc<Sandbox>, holder_who: ProcessId) -> Self {
        let (tx, rx) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_flag = stop.clone();
        let handle = thread::spawn(move || run_real_core(sandbox, holder_who, stop_flag, tx));
        // `run_real_core` sends `(door, waker)` on the first turn of `live()`, after `window.token`
        // is published and `core.sock` is listening — event-driven with zero sleep.
        let (door, waker) = match rx.recv_timeout(SOON) {
            Ok(pair) => pair,
            Err(err) => {
                stop.store(true, Ordering::SeqCst);
                let joined = if handle.is_finished() { Some(handle.join()) } else { None };
                panic!("core did not become ready ({err:?}): {joined:?}");
            }
        };
        Self { door, waker, stop, handle: Some(handle) }
    }

    fn stop_and_wait(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        self.waker.wake();
        if let Some(handle) = self.handle.take() {
            let res = handle.join().expect("core thread panicked");
            assert_eq!(res, Ok(End::Over), "core did not stop cleanly: {res:?}");
        }
    }
}

impl Drop for RunningCore {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        self.waker.wake();
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn holder_looks(run: PathBuf, holder_who: ProcessId) -> Looks {
    Arc::new(move |_starts, _say| {
        let sockets = places::holder_sockets(&run).map_err(|e| Not::IsAway(e.to_string()))?;
        let Some(path) = sockets.into_iter().next() else {
            return Ok(None);
        };
        let stream = sock::connect(&path).map_err(|e| Not::IsAway(e.to_string()))?;
        Ok(Some(There { link: stream, who: holder_who, child: None }))
    })
}

fn run_real_core(sandbox: Arc<Sandbox>, holder_who: ProcessId, stop: Arc<AtomicBool>, ready: mpsc::Sender<(Door, Waker)>) -> Result<End, String> {
    let lock = the_lock(&sandbox.data, WAITS.other)?.ok_or_else(|| "another core holds the lock".to_owned())?;
    let is_over = move || stop.load(Ordering::SeqCst);
    let stop_for_first = is_over.clone();

    serve(&sandbox.run, lock, |links| {
        let mut store = Store::of(&sandbox.data);
        let found = store.load()?;
        let holder = holder::Link::new(holder_looks(sandbox.run.clone(), holder_who), links, None, WAITS);
        let marked = match holder.first(WAITS.holder, &stop_for_first, |most, want| links.wait(most, want)).map_err(|e| format!("wait failed: {e}"))? {
            First::Goes(marked) => marked,
            First::Reserved => return Err(Instead::Leaves(holder)),
            First::ToldToEnd => {
                holder.leave(Some(Leave::Stay), None);
                return Err(Instead::Leaves(holder));
            }
        };
        let home_place = Place::new(&sandbox.home_str).map_err(|e| e.to_string())?;
        let data_place = Place::new(&sandbox.data_str).map_err(|e| e.to_string())?;
        let tmp_place = Place::new(&sandbox.tmp_str).map_err(|e| e.to_string())?;
        let socket_path = places::run_v2(&sandbox.run).join(places::CORE_SOCKET);
        let socket_place = Place::new(socket_path.to_str().ok_or_else(|| "non-utf8 socket".to_owned())?).map_err(|e| e.to_string())?;

        let workers = Workers::new(
            Places { home: Some(sandbox.home.clone()), data: sandbox.data.clone(), run: Some(sandbox.run.clone()), ..Places::default() },
            Trash::Folder(sandbox.trash.clone()),
            links.waker(),
        );
        let eyes = Eyes::new(links.waker(), |_| {});
        let found = Some(Found { marked, ..found });
        let world = World { store, found, workers: workers.clone(), logs: Logs::new(&sandbox.data, &sandbox.run), eyes: eyes.clone(), bus: links.clone(), holder: holder.clone() };
        let isolated = IsolatedWorld { inner: world, sandbox: sandbox.clone() };
        let (ends, closes) = (workers.clone(), eyes.clone());
        let (door, waker) = (links.door(), links.waker());
        let wake_on_start = waker.clone();
        let mut ready = Some(ready);
        let ended = move || {
            if let Some(tx) = ready.take() {
                let _ = tx.send((door.clone(), waker.clone()));
            }
            workers.take().or_else(|| eyes.take())
        };
        let env_map = sandbox.env.clone();
        Ok(Parts {
            io: Box::new(isolated),
            setup: Box::new(move |window| {
                // Wake `live()`'s first poll so `ended` fires immediately once `window.token` and `core.sock` are published.
                wake_on_start.wake();
                Setup {
                    home: home_place,
                    data: data_place,
                    home_said: None,
                    name: Line::cleaned("test-desk"),
                    os: Line::cleaned(std::env::consts::OS),
                    arch: Line::cleaned(std::env::consts::ARCH),
                    version: None,
                    installed: None,
                    failed_version: None,
                    is_tried: false,
                    gives_way: false,
                    temporary: vec![tmp_place],
                    socket: socket_place,
                    boot: "test".into(),
                    managed: false,
                    runs_without_login: true,
                    window,
                    large_view: FRAME_BYTES_MAX as usize,
                    holder_needs: HOLDER_NEEDS,
                    began_with: BeganWith(env_map),
                }
            }),
            around: Around { now: || Moment(machine::awake()), ended: Box::new(ended), is_told_to_end: Box::new(is_over), gives_way: None, holder: Some(holder) },
            last: Box::new(move |within| {
                let (until, is_through) = (Instant::now() + within, ends.end(within));
                closes.end(until.saturating_duration_since(Instant::now())) && is_through
            }),
        })
    })
}

struct RealDesk {
    _root: tempfile::TempDir,
    sandbox: Arc<Sandbox>,
    holder_who: ProcessId,
    _holder: GroupChild,
    core: Option<RunningCore>,
}

impl RealDesk {
    fn start() -> Self {
        // Keep socket paths short (macOS sun_path is 104 bytes).
        let root = tempfile::Builder::new().prefix("dhs").tempdir_in(fs::canonicalize("/tmp").unwrap()).unwrap();
        let sandbox = Sandbox::new(root.path());
        let (holder, holder_who) = start_holder(&sandbox);
        let core = RunningCore::spawn(sandbox.clone(), holder_who);
        Self { _root: root, sandbox, holder_who, _holder: holder, core: Some(core) }
    }

    fn restart_core(&mut self) -> WindowClient {
        if let Some(mut core) = self.core.take() {
            core.stop_and_wait();
        }
        self.core = Some(RunningCore::spawn(self.sandbox.clone(), self.holder_who));
        self.connect_window()
    }

    fn connect_window(&self) -> WindowClient {
        let core = self.core.as_ref().expect("core running");
        let token = fs::read_to_string(places::run_v2(&self.sandbox.run).join(places::WINDOW_TOKEN)).expect("window.token");
        let (here, there) = sock::pair().expect("sock::pair");
        let peer = Peer::Program { line: vec![this_process()], ours: Some(Signed { version: Release::parse("9.9.9") }) };
        assert!(core.door.open(ByteStream::socket(here).expect("ByteStream"), peer), "door open");
        let write: File = there.try_clone().unwrap().into();
        let read: File = there.into();
        rustix::io::ioctl_fionbio(&write, false).unwrap();
        rustix::io::ioctl_fionbio(&read, false).unwrap();
        WindowClient::connect(read, write, token)
    }
}

fn start_holder(sandbox: &Sandbox) -> (GroupChild, ProcessId) {
    let run_v2 = places::run_v2(&sandbox.run);
    let (tx, rx) = mpsc::channel();
    let config = Config::default().with_event_kinds(EventKindMask::CORE).with_follow_symlinks(false);
    let mut watcher = RecommendedWatcher::new(
        move |_event: notify::Result<notify::Event>| {
            let _ = tx.send(());
        },
        config,
    )
    .expect("watch holder run dir");
    watcher.watch(&run_v2, RecursiveMode::NonRecursive).expect("watch run_v2");

    let mut hcmd = Command::new(holder_bin());
    hcmd.env_clear().envs(&sandbox.env).current_dir(&sandbox.home).args(["hold", "--run"]).arg(&sandbox.run).arg("--data").arg(&sandbox.data).arg("--again");
    let mut holder = GroupChild::spawn(hcmd);

    let deadline = Instant::now() + SOON;
    loop {
        if let Ok(sockets) = places::holder_sockets(&sandbox.run)
            && !sockets.is_empty()
        {
            break;
        }
        if let Some(child) = holder.child.as_mut()
            && let Some(status) = child.try_wait().expect("try_wait holder")
        {
            panic!("holder exited early with {status}");
        }
        let left = deadline.saturating_duration_since(Instant::now());
        assert!(!left.is_zero(), "timed out waiting for holder socket in {}", sandbox.run.display());
        let _ = rx.recv_timeout(left.min(Duration::from_millis(200)));
    }
    drop(watcher);

    let pid = rustix::process::Pid::from_raw(holder.pgid).expect("holder pid");
    let holder_who = ProcessId { pid: holder.pgid as u32, started: process::born(pid).expect("holder born") };
    (holder, holder_who)
}

struct WindowClient {
    read: File,
    write: File,
    bytes: Vec<u8>,
    run_id: u64,
    seq: u64,
    welcome: Option<Welcome>,
    views: Replica,
    messages: Vec<CoreMessage>,
    streams: BTreeMap<Channel, Vec<u8>>,
    large_views: BTreeMap<Channel, (deckhand_protocol::view::ViewRev, Vec<u8>)>,
}

static NEXT_CLIENT: AtomicU64 = AtomicU64::new(1);

impl WindowClient {
    fn connect(read: File, write: File, token: String) -> Self {
        let mut client = Self {
            read,
            write,
            bytes: Vec::new(),
            run_id: NEXT_CLIENT.fetch_add(1, Ordering::SeqCst),
            seq: 0,
            welcome: None,
            views: Replica::default(),
            messages: Vec::new(),
            streams: BTreeMap::new(),
            large_views: BTreeMap::new(),
        };
        let hello = write_hello(&Hello {
            protocol: PROTOCOL,
            client: HelloKind::Window(WindowHello { token: Secret::new(token) }),
            version: Some(Line::new("9.9.9").unwrap()),
            run: Some(ClientRun { id: ClientId(client.run_id), received: Count::default() }),
        });
        client.send_message_bytes(&hello);
        match client.next_message(Instant::now() + SOON) {
            CoreMessage::Welcome(w) => client.welcome = Some(w),
            other => panic!("expected Welcome, got {other:?}"),
        }
        client.subscribe(&[ViewName::Sessions, ViewName::Tabs, ViewName::Panes, ViewName::Confirmations]);
        client.send(&ClientMessage::Panes(Panes { panes: vec![], room: Some(PaneRoom { width: 1200, height: 800, cell_w: 8.0, cell_h: 16.0, around_w: 0.0, around_h: 0.0 }) }));
        client.wait_until(SOON, |c| c.views.views().sessions.is_some() && c.views.views().tabs.is_some());
        // Wait over the wire (zero sleep) for the `/bin/sh` env probe to populate `Launches::users`.
        let _: Done = client.call(SetupRefreshShellEnv {});
        client
    }

    fn send_frame(&mut self, frame: Frame<'_>) {
        let mut out = Vec::new();
        frame.write(&mut out);
        self.write.write_all(&out).expect("write frame");
    }

    fn send_message_bytes(&mut self, bytes: &[u8]) {
        self.send_frame(Frame::Message(bytes));
    }

    fn send(&mut self, msg: &ClientMessage) {
        self.send_message_bytes(&write(msg));
    }

    fn subscribe(&mut self, views: &[ViewName]) {
        let views = views.iter().map(|view| Selector::View(OneView { view: *view })).collect();
        self.send(&ClientMessage::ViewSubscribe(ViewSubscribe { views }));
    }

    fn ask(&mut self, command: impl Into<WireCommand>) -> RequestId {
        self.seq += 1;
        let epoch = self.welcome.as_ref().expect("welcomed").store_epoch;
        let id = RequestId { epoch, client: self.run_id, seq: self.seq.into() };
        self.send(&ClientMessage::Command(Request { id, command: command.into() }));
        id
    }

    fn step(&mut self, deadline: Instant) {
        loop {
            if let Some((frame, count)) = Frame::split(&self.bytes, FRAME_BYTES_MAX).expect("valid frame") {
                enum Action {
                    Message(Vec<u8>),
                    Data(Channel, Vec<u8>),
                    Snapshot(Channel, Vec<u8>),
                    Close(Channel),
                    Other,
                }
                let action = match frame {
                    Frame::Message(b) => Action::Message(b.to_vec()),
                    Frame::Data { channel, bytes, .. } => Action::Data(channel, bytes.to_vec()),
                    Frame::Snapshot { channel, bytes, .. } => Action::Snapshot(channel, bytes.to_vec()),
                    Frame::Close { channel } => Action::Close(channel),
                    _ => Action::Other,
                };
                self.bytes.drain(..count);
                match action {
                    Action::Message(raw) => {
                        if let Ok(FromCore::Message(msg)) = read_core(&raw) {
                            match msg {
                                CoreMessage::ViewFull(full) => self.views.full(full),
                                CoreMessage::ViewDelta(delta) => self.views.delta(delta).expect("in-step view delta"),
                                CoreMessage::ViewLarge(large) => {
                                    self.large_views.insert(large.views.channel, (large.at, Vec::new()));
                                    self.send_frame(Frame::Credit { channel: large.views.channel, bytes: CREDIT_CHUNK });
                                }
                                other => self.messages.push(other),
                            }
                        }
                        return;
                    }
                    Action::Data(ch, data) => {
                        let len = data.len() as u32;
                        if let Some((_, buf)) = self.large_views.get_mut(&ch) {
                            buf.extend_from_slice(&data);
                        } else {
                            self.streams.entry(ch).or_default().extend_from_slice(&data);
                        }
                        if len > 0 {
                            self.send_frame(Frame::Credit { channel: ch, bytes: len });
                        }
                        return;
                    }
                    Action::Snapshot(ch, data) => {
                        let len = data.len() as u32;
                        self.streams.entry(ch).or_default().extend_from_slice(&data);
                        if len > 0 {
                            self.send_frame(Frame::Credit { channel: ch, bytes: len });
                        }
                        return;
                    }
                    Action::Close(ch) => {
                        if let Some((at, buf)) = self.large_views.remove(&ch) {
                            self.views.large(at, &buf).expect("valid large view");
                        }
                        return;
                    }
                    Action::Other => return,
                }
            }
            let left = deadline.saturating_duration_since(Instant::now());
            assert!(!left.is_zero(), "timed out waiting for frame from core");
            let want = [poll::Want { name: (), fd: self.read.as_fd(), read: true, write: false }];
            assert!(!poll::wait(&want, Some(left)).unwrap().is_empty(), "poll timed out waiting for core");
            let mut buf = [0u8; 16 << 10];
            match self.read.read(&mut buf) {
                Ok(0) => panic!("core closed window socket unexpectedly"),
                Ok(n) => self.bytes.extend_from_slice(&buf[..n]),
                Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                Err(e) => panic!("read from core failed: {e}"),
            }
        }
    }

    fn next_message(&mut self, deadline: Instant) -> CoreMessage {
        loop {
            if !self.messages.is_empty() {
                return self.messages.remove(0);
            }
            self.step(deadline);
        }
    }

    fn wait_until(&mut self, limit: Duration, mut pred: impl FnMut(&Self) -> bool) {
        let deadline = Instant::now() + limit;
        while !pred(self) {
            self.step(deadline);
        }
    }

    fn try_call<C: CommandArgs + Into<WireCommand>>(&mut self, command: C) -> Result<C::Reply, ErrorCode> {
        let id = self.ask(command);
        let deadline = Instant::now() + SOON;
        loop {
            if let Some(pos) = self.messages.iter().position(|m| match m {
                CoreMessage::Result(ResultMessage { id: mid, result: Said::Final(_), .. }) | CoreMessage::Finished(Finished { id: mid, .. }) => *mid == id,
                _ => false,
            }) {
                let msg = self.messages.remove(pos);
                let answer = match msg {
                    CoreMessage::Result(ResultMessage { result: Said::Final(f), .. }) => f.answer,
                    CoreMessage::Finished(Finished { answer, .. }) => answer,
                    _ => unreachable!(),
                };
                return match answer {
                    Final::Refused(r) => Err(r.refusal.code()),
                    other => Ok(other.read::<C>().unwrap_or_else(|e| panic!("command {} failed: {e:?}", C::NAME))),
                };
            }
            self.step(deadline);
        }
    }

    fn call<C: CommandArgs + Into<WireCommand>>(&mut self, command: C) -> C::Reply {
        self.try_call(command).unwrap_or_else(|code| panic!("command {} refused: {code:?}", C::NAME))
    }

    fn wait_confirmation(&mut self, id: RequestId) -> NeedsConfirmation {
        let deadline = Instant::now() + SOON;
        loop {
            if let Some(pos) = self.messages.iter().position(|m| matches!(m, CoreMessage::Result(ResultMessage { id: mid, result: Said::NeedsConfirmation(_), .. }) if *mid == id)) {
                let CoreMessage::Result(ResultMessage { result: Said::NeedsConfirmation(needs), .. }) = self.messages.remove(pos) else { unreachable!() };
                return needs;
            }
            self.step(deadline);
        }
    }

    fn wait_refusal(&mut self, id: RequestId) -> ErrorCode {
        let deadline = Instant::now() + SOON;
        loop {
            if let Some(pos) = self.messages.iter().position(|m| match m {
                CoreMessage::Result(ResultMessage { id: mid, result: Said::Final(_), .. }) | CoreMessage::Finished(Finished { id: mid, .. }) => *mid == id,
                _ => false,
            }) {
                let msg = self.messages.remove(pos);
                let answer = match msg {
                    CoreMessage::Result(ResultMessage { result: Said::Final(f), .. }) => f.answer,
                    CoreMessage::Finished(Finished { answer, .. }) => answer,
                    _ => unreachable!(),
                };
                match answer {
                    Final::Refused(r) => return r.refusal.code(),
                    other => panic!("expected refusal for {id:?}, got {other:?}"),
                }
            }
            self.step(deadline);
        }
    }

    fn attach_terminal(&mut self, tab: TabId, attach_no: u32) -> Channel {
        self.send(&ClientMessage::TerminalAttach(TerminalAttach { tab, attach: attach_no.into(), formats: vec![PictureFormat::Vt], have: None }));
        let deadline = Instant::now() + SOON;
        loop {
            if let Some(pos) = self.messages.iter().position(|m| matches!(m, CoreMessage::TerminalAttached(a) if a.tab == tab)) {
                let CoreMessage::TerminalAttached(attached) = self.messages.remove(pos) else { unreachable!() };
                self.streams.entry(attached.channel).or_default();
                self.send_frame(Frame::Credit { channel: attached.channel, bytes: CREDIT_CHUNK });
                return attached.channel;
            }
            self.step(deadline);
        }
    }

    fn wait_output(&mut self, channel: Channel, needle: &str) -> String {
        self.wait_until(SOON, |c| c.streams.get(&channel).is_some_and(|b| String::from_utf8_lossy(b).contains(needle)));
        String::from_utf8_lossy(&self.streams[&channel]).into_owned()
    }

    fn shell_state(&self, tab: TabId) -> Option<ShellState> {
        let tabs = self.views.views().tabs.as_ref()?;
        match &tabs.0.get(&tab)?.shows {
            TabShows::Shell(s) => Some(s.state),
            _ => None,
        }
    }
}

fn open_session(client: &mut WindowClient, work: &Path) -> deckhand_protocol::id::SessionId {
    let reply: DockReply = client.call(DockCreate {
        name: Some(Line::cleaned("RealShell")),
        resources: Some(vec![DockResource { alias: Line::cleaned("work"), method: DockMethod::Copy, source: FileArg::new(work.to_str().unwrap()).unwrap(), branch: None }]),
        recipe: None,
        open: Some(true),
    });
    reply.session.expect("dock.create open=true returned a session")
}

#[test]
fn real_holder_opens_shell_streams_pty_and_closes_by_prompt() {
    let desk = RealDesk::start();
    let mut client = desk.connect_window();
    let session = open_session(&mut client, &desk.sandbox.work);

    // 1. Open a real shell in the real holder and attach to its PTY stream.
    let shell: TabReply = client.call(ShellOpen { session, folder: None, pane: None, size: None });
    let ch = client.attach_terminal(shell.tab, 1);

    // 2. Send a real command via terminal.send_text and observe real PTY output, proving
    //    the live shell sees the throwaway HOME and pinned /bin/sh rather than the parent's.
    // Split marker across format args so PTY echo of the command line never false-matches.
    let _: Done = client.call(TerminalSendText {
        tab: shell.tab,
        text: Text::new("printf 'DECKHAND_%s_123 HOME=%s SHELL=%s\\n' 'SHELL_OK' \"$HOME\" \"$SHELL\"").unwrap(),
        submit: Some(true),
        generated: None,
    });
    let expected = format!("DECKHAND_SHELL_OK_123 HOME={} SHELL=/bin/sh", desk.sandbox.home_str);
    let out = client.wait_output(ch, &expected);
    assert!(out.contains(&expected), "missing isolated shell output {expected:?}: {out:?}");

    // 3. Start a real blocking child emitting OSC 133;C (Running): TabClose must ask confirmation!
    let _: Done = client.call(TerminalSendText {
        tab: shell.tab,
        text: Text::new("sh -c 'printf \"\\033]133;C\\007RUN_%s\\n\" MARK; read dummy; printf \"\\033]133;A\\007PROMPT_%s\\n\" MARK'").unwrap(),
        submit: Some(true),
        generated: None,
    });
    client.wait_output(ch, "RUN_MARK");
    client.wait_until(SOON, |c| c.shell_state(shell.tab) == Some(ShellState::Running));

    let close_running = client.ask(TabClose { tab: shell.tab, comments: None, unsaved: None });
    let needs = client.wait_confirmation(close_running);
    let _: Done = client.call(ConfirmCancel { ask: needs.ask });
    assert_eq!(client.wait_refusal(close_running), ErrorCode::Declined);
    assert!(client.views.views().tabs.as_ref().unwrap().0.contains_key(&shell.tab), "cancelled TabClose must keep shell tab");

    // 4. Release the child so it emits OSC 133;A (AtPrompt): TabClose now closes immediately with no confirmation!
    let _: Done = client.call(TerminalSendText { tab: shell.tab, text: Text::new("go").unwrap(), submit: Some(true), generated: None });
    client.wait_output(ch, "PROMPT_MARK");
    client.wait_until(SOON, |c| c.shell_state(shell.tab) == Some(ShellState::AtPrompt));

    let _: Done = client.call(TabClose { tab: shell.tab, comments: None, unsaved: None });
    client.wait_until(SOON, |c| !c.views.views().tabs.as_ref().unwrap().0.contains_key(&shell.tab));
}

#[test]
fn real_holder_survives_core_restart_with_live_shell() {
    let mut desk = RealDesk::start();
    let mut client = desk.connect_window();
    let session = open_session(&mut client, &desk.sandbox.work);

    // 1. Open a real shell and record its real shell PID before core restart.
    let shell: TabReply = client.call(ShellOpen { session, folder: None, pane: None, size: None });
    let ch1 = client.attach_terminal(shell.tab, 1);
    let _: Done = client.call(TerminalSendText { tab: shell.tab, text: Text::new("printf 'BEFORE_PID=%d_END\\n' \"$$\"").unwrap(), submit: Some(true), generated: None });
    client.wait_until(SOON, |c| c.streams.get(&ch1).is_some_and(|b| extract_between(&String::from_utf8_lossy(b), "BEFORE_PID=", "_END").is_some()));
    let pid_before = extract_between(&String::from_utf8_lossy(&client.streams[&ch1]), "BEFORE_PID=", "_END").expect("shell pid before restart").to_owned();
    drop(client);

    // 2. Stop the core cleanly (Leave::Stay) while the real holder & shell stay alive,
    //    then start a fresh core reading the same SQLite store and reattaching to the holder.
    let mut client2 = desk.restart_core();
    client2.wait_until(SOON, |c| c.views.views().tabs.as_ref().is_some_and(|t| t.0.contains_key(&shell.tab)));

    // 3. Reattach to the surviving shell and confirm it is the EXACT SAME running shell process!
    let ch2 = client2.attach_terminal(shell.tab, 1);
    let _: Done = client2.call(TerminalSendText { tab: shell.tab, text: Text::new("printf 'AFTER_PID=%d_DONE\\n' \"$$\"").unwrap(), submit: Some(true), generated: None });
    client2.wait_until(SOON, |c| c.streams.get(&ch2).is_some_and(|b| extract_between(&String::from_utf8_lossy(b), "AFTER_PID=", "_DONE").is_some()));
    let pid_after = extract_between(&String::from_utf8_lossy(&client2.streams[&ch2]), "AFTER_PID=", "_DONE").expect("shell pid after restart").to_owned();
    assert_eq!(pid_before, pid_after, "shell process must survive core restart intact");

    // 4. Emit OSC 133;A and close the entire session cleanly.
    let _: Done = client2.call(TerminalSendText { tab: shell.tab, text: Text::new("printf '\\033]133;A\\007READY_%s\\n' CLOSE").unwrap(), submit: Some(true), generated: None });
    client2.wait_output(ch2, "READY_CLOSE");
    client2.wait_until(SOON, |c| c.shell_state(shell.tab) == Some(ShellState::AtPrompt));
    let _: Done = client2.call(SessionClose { session, comments: None, unsaved: None });
    client2.wait_until(SOON, |c| !c.views.views().sessions.as_ref().unwrap().0.contains_key(&session));
}

fn extract_between<'a>(haystack: &'a str, start: &str, end: &str) -> Option<&'a str> {
    for (idx, _) in haystack.match_indices(start) {
        let after = &haystack[idx + start.len()..];
        if let Some(end_idx) = after.find(end) {
            let candidate = &after[..end_idx];
            if !candidate.is_empty() && candidate.bytes().all(|b| b.is_ascii_digit()) {
                return Some(candidate);
            }
        }
    }
    None
}
