//! A window's client opens a shell in a real holder: real `deckhand-core` holder +
//! real core (`deckhand_serve::io::World` with SQLite, workers, watcher, and `holder::Link`)
//! over real Unix sockets and PTYs.
#![cfg(any(target_os = "macos", target_os = "linux"))]

use std::{
    collections::BTreeMap,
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
        io::{BeganWith, Found, Peer, ProcessId, Signed, Storage},
    },
    model::place::Place,
};
use deckhand_files::credentials::Places;
use deckhand_holder_wire::{Moment, message::Leave};
use deckhand_os::{machine, places, poll, process, sock, wake::Waker};
use deckhand_protocol::{
    command::{
        Command as WireCommand, CommandArgs,
        desk::{ConfirmCancel, Done, SessionClose, ShellOpen, TabClose, TabReply, TerminalSendText},
        files::{DockCreate, DockMethod, DockReply, DockResource},
    },
    error::ErrorCode,
    frame::{Channel, Frame},
    hello::{Client as HelloKind, ClientRun, Hello, Welcome, WindowHello, write_hello},
    id::{ClientId, RequestId, TabId},
    limits::FRAME_BYTES_MAX,
    message::{
        ClientMessage, CoreMessage, Final, Finished, FromCore, NeedsConfirmation, PaneRoom, Panes, PictureFormat, Request, ResultMessage, Said, TerminalAttach, ViewSubscribe, read_core, write,
    },
    number::Count,
    text::{FileArg, Line, Secret, Text},
    version::{PROTOCOL, Release},
    view::{OneView, Replica, Selector, ShellState, TabShows, ViewName},
};
use deckhand_serve::{
    holder::{self, First, Looks, Not, There},
    io::{World, files::users_trash, logs::Logs, store::Store, watch::Eyes, workers::Workers},
    launch::system::System,
    link::{Around, ByteStream, Door, End, Instead, Parts, serve, the_lock},
};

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

struct RunningCore {
    door: Door,
    waker: Waker,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<Result<End, String>>>,
}

impl RunningCore {
    fn spawn(run: PathBuf, data: PathBuf, holder_who: ProcessId) -> Self {
        let (tx, rx) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_flag = stop.clone();
        let sock_path = places::run_v2(&run).join(places::CORE_SOCKET);
        let handle = thread::spawn(move || run_real_core(&run, &data, holder_who, stop_flag, tx));
        let Ok((door, waker)) = rx.recv() else {
            panic!("core exited before listening: {:?}", handle.join());
        };
        let deadline = Instant::now() + SOON;
        while sock::connect(&sock_path).is_err() {
            if handle.is_finished() {
                panic!("core exited early: {:?}", handle.join());
            }
            assert!(Instant::now() < deadline, "timed out waiting for core.sock");
            thread::sleep(Duration::from_millis(10));
        }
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

fn run_real_core(run: &Path, data: &Path, holder_who: ProcessId, stop: Arc<AtomicBool>, ready: mpsc::Sender<(Door, Waker)>) -> Result<End, String> {
    let system = System::here();
    let lock = the_lock(data, system.waits.other)?.ok_or_else(|| "another core holds the lock".to_owned())?;
    let is_over = move || stop.load(Ordering::SeqCst);
    let stop_for_first = is_over.clone();

    serve(run, lock, |links| {
        let _ = ready.send((links.door(), links.waker()));
        let mut store = Store::of(data);
        let found = store.load()?;
        let holder = holder::Link::new(holder_looks(run.into(), holder_who), links, None, system.waits);
        let marked = match holder.first(system.waits.holder, &stop_for_first, |most, want| links.wait(most, want)).map_err(|e| format!("wait failed: {e}"))? {
            First::Goes(marked) => marked,
            First::Reserved => return Err(Instead::Leaves(holder)),
            First::ToldToEnd => {
                holder.leave(Some(Leave::Stay), None);
                return Err(Instead::Leaves(holder));
            }
        };
        let account = system.account.as_ref().ok_or_else(|| "no system account".to_owned())?;
        let home_real = account.home.canonicalize().unwrap_or_else(|_| account.home.clone());
        let home_place = Place::new(home_real.to_str().ok_or_else(|| "non-utf8 home".to_owned())?).map_err(|e| e.to_string())?;
        let data_place = Place::new(data.to_str().ok_or_else(|| "non-utf8 data".to_owned())?).map_err(|e| e.to_string())?;
        let socket_path = places::run_v2(run).join(places::CORE_SOCKET);
        let socket_place = Place::new(socket_path.to_str().ok_or_else(|| "non-utf8 socket".to_owned())?).map_err(|e| e.to_string())?;
        let shell_bin = if account.shell.as_os_str().is_empty() { "/bin/sh".into() } else { account.shell.clone() };
        let mut env_map = std::env::vars().collect::<BTreeMap<_, _>>();
        env_map.insert("HOME".into(), home_real.to_string_lossy().into_owned());
        env_map.insert("SHELL".into(), shell_bin.to_string_lossy().into_owned());

        let trash = users_trash(Some(&account.home));
        let workers = Workers::new(Places { home: Some(account.home.clone()), data: data.into(), run: Some(run.into()), ..Places::default() }, trash, links.waker());
        let eyes = Eyes::new(links.waker(), |_| {});
        let found = Some(Found { marked, ..found });
        let world = World { store, found, workers: workers.clone(), logs: Logs::new(data, run), eyes: eyes.clone(), bus: links.clone(), holder: holder.clone() };
        let (ends, closes) = (workers.clone(), eyes.clone());
        let ended = move || workers.take().or_else(|| eyes.take());
        Ok(Parts {
            io: Box::new(world),
            setup: Box::new(move |window| Setup {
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
                temporary: vec![],
                socket: socket_place,
                boot: "test".into(),
                managed: false,
                runs_without_login: true,
                window,
                large_view: FRAME_BYTES_MAX as usize,
                holder_needs: HOLDER_NEEDS,
                began_with: BeganWith(env_map),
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
    run: PathBuf,
    data: PathBuf,
    work: PathBuf,
    holder_who: ProcessId,
    _holder: GroupChild,
    core: Option<RunningCore>,
}

impl RealDesk {
    fn start() -> Self {
        // SAFETY: bounded per-process alarm so a stuck PTY or socket can never hang CI.
        unsafe { libc::alarm(60) };
        // Keep socket paths short (macOS sun_path is 104 bytes).
        let root = tempfile::Builder::new().prefix("dhs").tempdir_in(fs::canonicalize("/tmp").unwrap()).unwrap();
        let run = root.path().join("r");
        let data = root.path().join("d");
        let work = root.path().join("w");
        places::prepare_run(&run).expect("prepare_run");
        fs::create_dir_all(&data).unwrap();
        fs::create_dir_all(&work).unwrap();
        fs::write(work.join("note.txt"), "hello real holder\n").unwrap();

        let mut hcmd = Command::new(holder_bin());
        hcmd.args(["hold", "--run"]).arg(&run).arg("--data").arg(&data).arg("--again");
        let mut holder = GroupChild::spawn(hcmd);
        wait_for_holder(&run, &mut holder);
        let pid = rustix::process::Pid::from_raw(holder.pgid).expect("holder pid");
        let holder_who = ProcessId { pid: holder.pgid as u32, started: process::born(pid).expect("holder born") };

        let core = RunningCore::spawn(run.clone(), data.clone(), holder_who);
        Self { _root: root, run, data, work, holder_who, _holder: holder, core: Some(core) }
    }

    fn restart_core(&mut self) -> WindowClient {
        if let Some(mut core) = self.core.take() {
            core.stop_and_wait();
        }
        self.core = Some(RunningCore::spawn(self.run.clone(), self.data.clone(), self.holder_who));
        self.connect_window()
    }

    fn connect_window(&self) -> WindowClient {
        let core = self.core.as_ref().expect("core running");
        let token = fs::read_to_string(places::run_v2(&self.run).join(places::WINDOW_TOKEN)).expect("window.token");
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

fn wait_for_holder(run: &Path, holder: &mut GroupChild) {
    let deadline = Instant::now() + SOON;
    loop {
        if let Ok(sockets) = places::holder_sockets(run)
            && !sockets.is_empty()
        {
            return;
        }
        if let Some(child) = holder.child.as_mut()
            && let Some(status) = child.try_wait().expect("try_wait holder")
        {
            panic!("holder exited early with {status}");
        }
        assert!(Instant::now() < deadline, "timed out waiting for holder socket in {}", run.display());
        thread::sleep(Duration::from_millis(25));
    }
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

    fn open_shell_ready(&mut self, session: deckhand_protocol::id::SessionId) -> TabReply {
        let deadline = Instant::now() + SOON;
        loop {
            match self.try_call(ShellOpen { session, folder: None, pane: None, size: None }) {
                Ok(reply) => return reply,
                Err(ErrorCode::Busy) if Instant::now() < deadline => thread::sleep(Duration::from_millis(50)),
                Err(code) => panic!("shell.open failed with {code:?}"),
            }
        }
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
    let session = open_session(&mut client, &desk.work);

    // 1. Open a real shell in the real holder and attach to its PTY stream.
    let shell: TabReply = client.open_shell_ready(session);
    let ch = client.attach_terminal(shell.tab, 1);

    // 2. Send a real command via terminal.send_text and observe real PTY output.
    // Split marker across format args so PTY echo of the command line never false-matches.
    let _: Done = client.call(TerminalSendText { tab: shell.tab, text: Text::new("printf 'DECKHAND_%s_123\\n' 'SHELL_OK'").unwrap(), submit: Some(true), generated: None });
    let out = client.wait_output(ch, "DECKHAND_SHELL_OK_123");
    assert!(out.contains("DECKHAND_SHELL_OK_123"), "missing shell output: {out:?}");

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
    let session = open_session(&mut client, &desk.work);

    // 1. Open a real shell and record its real shell PID before core restart.
    let shell: TabReply = client.open_shell_ready(session);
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
