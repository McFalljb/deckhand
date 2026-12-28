//! Who is let in, and what a client meets at a core that serves: the real links and the real engine, over real sockets and
//! pipes, and with other processes at their other ends. The store is in memory, and everybody has a place of their own.
//!
//! This program is those other processes, too (`played`).
#![cfg(any(target_os = "macos", target_os = "linux"))]

use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File},
    io::{BufRead, BufReader, ErrorKind, Read, Write},
    os::{
        fd::AsFd,
        unix::fs::{PermissionsExt, symlink},
    },
    path::{Path, PathBuf},
    process::{Child, ChildStdin, Command, ExitCode, Stdio},
    sync::{
        Arc, LazyLock, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use deckhand_core::{
    engine::{
        HOLDER_NEEDS, Setup,
        io::{BeganWith, Chance, Clock, Event, Found, Guarded, Holder, Job, Lasts, LinkId, Log, MessageBus, Now, Peer, Process, ProcessId, Sent, Signed, Slot, Storage, Stored, Watch, Where},
        tokens::{self, Gets, Good, Token},
    },
    model::{place::Place, rows::Change},
};
use deckhand_files::sqlite::rows::FAR;
use deckhand_holder_wire::{
    ChildKey, Instance, Moment,
    frame::measure,
    limits::HEADER_BYTES,
    message::{Leave, Piece, ToCore, ToHolder},
    record::{After, HolderRecord},
};
use deckhand_os::{fd, lock, places, poll, process, pty, sock, wake::Waker};
use deckhand_protocol::{
    agent::{Confinement, Integration},
    caller::{AgentRole, Caller},
    command::desk::RequestOutcome,
    error::{ErrorCode, Refusal},
    frame::{Channel, Frame, split_line},
    hello::{BrowserHello, Client as Kind, ClientRun, Hello, IntegrationHello, MachineHello, PluginHello, ProgramHello, Welcome, WindowHello, write_hello},
    id::{ClientId, MachineId, RequestId},
    limits::FRAME_BYTES_MAX,
    message::{ClientMessage, CoreMessage, FromCore, Ping, Pong, Request, Said, read_core, write},
    number::Count,
    text::{Line, Secret, Sha256, Wall},
    version::{PROTOCOL, Release},
};
use deckhand_serve::{
    command::{Wish, obey},
    holder::{self, Looks, There},
    launch::system::{Manager, System, WAITS, Waits},
    link::{Around, ByteStream, Door, End, Links, Parts, serve, the_lock},
};
use serde_json::{Value, json};

/// What is still to come after this never comes. No test waits for less, or measures who is faster.
const SOON: Duration = Duration::from_secs(50);
const LAST_WORDS: Duration = Duration::from_millis(500);

// ---- a core

static BEGIN: LazyLock<Instant> = LazyLock::new(Instant::now);
/// So many ms more have passed for a core than for its test, and so many go by at each look at its clock. (Each test here is a process
/// of its own.)
static AHEAD: AtomicU64 = AtomicU64::new(0);
static A_LOOK: AtomicU64 = AtomicU64::new(0);
/// The drive never finishes what it reads back. From the first such job on workers have news without an end.
static HANGS: AtomicBool = AtomicBool::new(false);
static IS_AT_IT: AtomicBool = AtomicBool::new(false);
static NEWS: AtomicU64 = AtomicU64::new(0);
fn mono() -> Moment {
    Moment(BEGIN.elapsed().as_nanos() as u64).after(Duration::from_millis(AHEAD.fetch_add(A_LOOK.load(Ordering::SeqCst), Ordering::SeqCst)))
}

type Rows = BTreeMap<(String, String), String>;

/// All that a core has, in memory.
struct World {
    links: Links,
    holder: Option<holder::Link>,
    rows: Arc<Mutex<Rows>>,
    revision: u64,
    notes: Arc<Mutex<Vec<String>>>,
    /// What there is no drive for.
    refused: mpsc::Sender<Slot>,
}
impl Clock for World {
    fn now(&self) -> Now {
        Now { mono: mono(), wall: Wall::at(1_800_000_000_000) }
    }
}
impl Chance for World {
    fn random(&mut self) -> [u8; 32] {
        let mut bytes = [0; 32];
        File::open("/dev/urandom").unwrap().read_exact(&mut bytes).unwrap();
        bytes
    }
}
impl Storage for World {
    fn load(&mut self) -> Result<Found, String> {
        let rows =
            self.rows.lock().unwrap().iter().filter(|((table, _), _)| !table.starts_with(FAR)).map(|((table, key), row)| Stored { table: table.clone(), key: key.clone(), row: row.clone() }).collect();
        Ok(Found { rows, ..Found::default() })
    }
    fn row(&self, table: &str, key: &str) -> Result<Option<String>, Refusal> {
        Ok(self.rows.lock().unwrap().get(&(table.into(), key.into())).cloned())
    }
    fn commit(&mut self, changes: &[Change], _: Lasts) -> Result<u64, Refusal> {
        let mut rows = self.rows.lock().unwrap();
        for change in changes {
            let key = (change.table.to_string(), change.key.clone());
            match &change.row {
                Some(row) => drop(rows.insert(key, row.clone())),
                None => drop(rows.remove(&key)),
            }
        }
        self.revision += 1;
        Ok(self.revision)
    }
}
impl MessageBus for World {
    fn send(&mut self, to: LinkId, message: Vec<u8>) -> Sent {
        self.links.send(to, message)
    }
    fn call(&mut self, to: LinkId, message: Vec<u8>) -> Sent {
        self.links.call(to, message)
    }
    fn view(&mut self, to: LinkId, message: Vec<u8>, beside: Option<(Channel, Arc<[u8]>)>) -> Sent {
        self.links.view(to, message, beside)
    }
    fn stream(&mut self, to: LinkId, channel: Channel, bytes: Arc<[u8]>) -> Sent {
        self.links.stream(to, channel, bytes)
    }
    fn frame(&mut self, to: LinkId, frame: Vec<u8>) -> Sent {
        self.links.frame(to, frame)
    }
    fn flows(&self, to: LinkId, beside: usize) -> bool {
        self.links.flows(to, beside)
    }
    fn no_views(&mut self, to: LinkId) {
        self.links.no_views(to);
    }
    fn end_link(&mut self, link: LinkId, last: Vec<u8>) {
        self.links.end_link(link, last);
    }
}
/// Nothing here starts a program.
impl Holder for World {
    fn tell_holder(&mut self, frame: Vec<u8>) {
        self.holder.iter_mut().for_each(|holder| holder.tell_holder(frame.clone()));
    }
    fn has_room(&self) -> bool {
        self.holder.as_ref().is_some_and(Holder::has_room)
    }
}
impl Process for World {
    fn start(&mut self, slot: Slot, job: Box<dyn Job>) {
        if HANGS.load(Ordering::SeqCst) && format!("{job:?}").starts_with("AtDrive(ReadBack") {
            return IS_AT_IT.store(true, Ordering::SeqCst);
        }
        // (the screens that a core before this one has kept)
        if format!("{job:?}").starts_with("AtDrive(") {
            self.refused.send(slot).unwrap();
            return self.links.waker().wake();
        }
        // Startup scans for unsaved text, conversations and the Pi integration must not hold up a hello.
        let job = format!("{job:?}");
        assert!(job.starts_with("Scans(") || job.starts_with("Discover(") || job.starts_with("LoadPi {"), "nothing here has work to do: {job}");
    }
    fn cancel(&mut self, _: Slot) {}
    fn guards(&mut self, _: Vec<Guarded>) {}
    fn own_file(&self, _: &Place, _: usize) -> Result<Option<Vec<u8>>, Refusal> {
        Ok(None)
    }
    fn runs(&self, it: ProcessId) -> bool {
        rustix::process::Pid::from_raw(it.pid as i32).and_then(process::born) == Some(it.started)
    }
}
impl Watch for World {
    fn watches(&mut self, _: &BTreeSet<Place>) {}
}
impl Log for World {
    fn note(&mut self, line: &str) {
        self.notes.lock().unwrap().push(line.into());
    }
    fn happened(&mut self, line: &[u8]) {
        self.notes.lock().unwrap().push(String::from_utf8_lossy(line).into());
    }
}

/// Where a core is, and what it knows from before.
struct Home {
    root: tempfile::TempDir,
    run: PathBuf,
    data: PathBuf,
    rows: Arc<Mutex<Rows>>,
    notes: Arc<Mutex<Vec<String>>>,
    /// How long its core needs for its store.
    starts_in: Duration,
    /// How long its core gave to what was in the middle of something, at its end.
    lasts: Arc<Mutex<Vec<(Instant, Duration)>>>,
    /// How its core finds a session holder, if there is one.
    holder: Option<Looks>,
}
impl Home {
    /// The same place.
    fn copy(&self) -> Self {
        Self {
            root: tempfile::tempdir().unwrap(),
            run: self.run.clone(),
            data: self.data.clone(),
            rows: self.rows.clone(),
            notes: self.notes.clone(),
            starts_in: self.starts_in,
            lasts: self.lasts.clone(),
            holder: self.holder.clone(),
        }
    }
    fn new() -> Self {
        // SAFETY: a system call without conditions. Whatever breaks here, this program ends: no test takes so long.
        unsafe { libc::alarm(80) };
        // (a socket's path has to be short)
        let root = tempfile::Builder::new().prefix("dh").tempdir_in(fs::canonicalize("/tmp").unwrap()).unwrap();
        let [run, data] = ["run", "data"].map(|name| root.path().join(name));
        fs::create_dir(&data).unwrap();
        Self { root, run, data, rows: Arc::default(), notes: Arc::default(), starts_in: Duration::ZERO, lasts: Arc::default(), holder: None }
    }
    /// Before the core starts, a program was given this.
    fn gives(&self, caller: Caller, gets: Gets, good: Good) -> Secret {
        let mut rows = self.rows.lock().unwrap();
        let secret = Secret::new(format!("a token of a test, no. {}", rows.len()));
        let row = serde_json::to_string(&Token { caller: caller.clone(), gets, tab: None, session: None, good }).unwrap();
        rows.insert(("tokens".into(), serde_json::to_string(&tokens::hash(&secret)).unwrap()), row);
        // (what an agent may isn't in its token: it follows from who started it)
        if let Caller::Agent { agent, role } = &caller {
            let origin = json!({ "by": { "User": { "role": role } }, "confinement": Confinement::None, "shell": true });
            rows.insert(("agent_origins".into(), serde_json::to_string(agent).unwrap()), origin.to_string());
        }
        secret
    }
    fn script(&self) -> Secret {
        self.gives(Caller::Script {}, Gets::Nothing, Good::While(vec![this_process()]))
    }
    fn place(&self) -> PathBuf {
        places::run_v2(&self.run)
    }
    fn socket(&self) -> PathBuf {
        self.place().join(places::CORE_SOCKET)
    }
    fn token_file(&self) -> PathBuf {
        self.place().join(places::WINDOW_TOKEN)
    }
    fn window_token(&self) -> Secret {
        Secret::new(fs::read_to_string(self.token_file()).unwrap())
    }

    /// A life of a core, on this thread.
    fn lives(&self, begun: impl FnOnce(&Links), is_over: Box<dyn Fn() -> bool>) -> Result<End, String> {
        let Some(lock) = the_lock(&self.data, Duration::from_millis(200))? else { return Ok(End::ThereIsOne) };
        serve(&self.run, lock, |links| {
            links.set_last_words(LAST_WORDS);
            begun(links);
            thread::sleep(self.starts_in);
            let text = |text: &str| Line::new(text).unwrap();
            let (refused, slots) = mpsc::channel();
            let no = || Err(Refusal::new(ErrorCode::Internal, "There is no drive here."));
            let ended = Box::new(move || {
                if IS_AT_IT.load(Ordering::SeqCst) {
                    assert!(NEWS.fetch_add(1, Ordering::SeqCst) < 100_000, "it hears of them for ever");
                    return Some(Event::OnDisk(Where::Anywhere));
                }
                slots.try_recv().ok().map(|slot| Event::Done { slot, made: no() })
            });
            let lasts = self.lasts.clone();
            let holder = self.holder.clone().map(|looks| holder::Link::new(looks, links, None, Waits { goodbye: Duration::from_millis(500), ..WAITS }));
            Ok(Parts {
                io: Box::new(World { links: links.clone(), holder: holder.clone(), rows: self.rows.clone(), revision: 0, notes: self.notes.clone(), refused }),
                setup: Box::new(move |window| Setup {
                    home: Place::new("/home/ada").unwrap(),
                    data: Place::new("/home/ada/.local/share/deckhand").unwrap(),
                    home_said: None,
                    name: text("desk"),
                    os: text("linux"),
                    arch: text("x86_64"),
                    version: None,
                    installed: None,
                    integrations: None,
                    failed_version: None,
                    is_tried: false,
                    gives_way: false,
                    temporary: vec![],
                    socket: Place::new("/run/core.sock").unwrap(),
                    boot: "one".into(),
                    managed: false,
                    runs_without_login: true,
                    window,
                    large_view: FRAME_BYTES_MAX as usize,
                    holder_needs: HOLDER_NEEDS,
                    began_with: BeganWith::default(),
                }),
                around: Around { now: mono, ended, is_told_to_end: is_over, gives_way: None, holder, machines: None, edge: None },
                last: Box::new(move |within| {
                    lasts.lock().unwrap().push((Instant::now(), within));
                    true
                }),
            })
        })
    }
    /// A core on a thread of its own, once it listens. An error: how it ended instead.
    fn tries(&self) -> Result<Core, Result<End, String>> {
        let (to, began) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let (is_over, socket) = (stop.clone(), self.socket());
        let home = self.copy();
        let runs = thread::spawn(move || home.lives(|links| to.send((links.door(), links.waker())).unwrap(), Box::new(move || is_over.load(Ordering::SeqCst))));
        let Ok((door, waker)) = began.recv() else { return Err(runs.join().unwrap()) };
        let begin = Instant::now();
        while sock::connect(&socket).is_err() {
            if runs.is_finished() {
                return Err(runs.join().unwrap());
            }
            assert!(begin.elapsed() < SOON, "it never listens");
            thread::sleep(Duration::from_millis(1));
        }
        Ok(Core { stop, door, waker, runs: Some(runs) })
    }
    fn core(&self) -> Core {
        self.tries().unwrap_or_else(|how| panic!("it ended: {how:?}"))
    }
}

struct Core {
    stop: Arc<AtomicBool>,
    door: Door,
    waker: Waker,
    runs: Option<JoinHandle<Result<End, String>>>,
}
impl Core {
    fn ends(mut self) -> Result<End, String> {
        self.end()
    }
    /// It is told to end, and has not done so yet.
    fn is_told(&self) {
        self.stop.store(true, Ordering::SeqCst);
        self.waker.wake();
    }
    fn end(&mut self) -> Result<End, String> {
        self.is_told();
        self.runs.take().map_or(Ok(End::Over), |runs| runs.join().expect("the core's thread broke off"))
    }
}
impl Drop for Core {
    fn drop(&mut self) {
        let ended = self.end();
        assert!(thread::panicking() || ended.is_ok(), "{ended:?}");
    }
}

// ---- a client

/// How it is connected.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Over {
    CoreSock,
    /// A link that another part of Deckhand opened for it: the network edge a socket, whoever starts a plugin two pipes.
    Socket,
    Pipes,
}

struct Client {
    write: Option<File>,
    read: File,
    has_frames: bool,
    bytes: Vec<u8>,
    /// Skipped, or answered by itself.
    others: usize,
    seq: u64,
    run: u64,
    /// What it heard last.
    last: String,
}

/// Each client has one of its own.
static RUNS: AtomicU64 = AtomicU64::new(1);

impl Client {
    fn new(write: File, read: File, has_frames: bool) -> Self {
        for end in [&write, &read] {
            rustix::io::ioctl_fionbio(end, false).unwrap();
        }
        Self { write: Some(write), read, has_frames, bytes: vec![], others: 0, seq: 0, run: RUNS.fetch_add(1, Ordering::SeqCst), last: String::new() }
    }
    fn at(home: &Home, has_frames: bool) -> Self {
        let socket = sock::connect(&home.socket()).unwrap();
        Self::new(socket.try_clone().unwrap().into(), socket.into(), has_frames)
    }
    fn over(over: Over, home: &Home, core: &Core, peer: Peer, has_frames: bool) -> Self {
        let (stream, write, read) = match over {
            Over::CoreSock => return Self::at(home, has_frames),
            Over::Socket => {
                let (here, there) = sock::pair().unwrap();
                (ByteStream::socket(here).unwrap(), there.try_clone().unwrap().into(), there.into())
            }
            Over::Pipes => {
                let ((read, to), (from, write)) = (fd::pipe().unwrap(), fd::pipe().unwrap());
                (ByteStream::pipes(read, write).unwrap(), to.into(), from.into())
            }
        };
        assert!(core.door.open(stream, peer), "there is room at the door");
        Self::new(write, read, has_frames)
    }

    fn put(&self, message: &[u8], out: &mut Vec<u8>) {
        if self.has_frames { Frame::Message(message).write(out) } else { out.extend([message, b"\n"].concat()) }
    }
    fn write(&mut self, bytes: &[u8]) {
        // (an error: the core has ended the link, and its last word tells why)
        let _ = self.write.as_mut().expect("it can still say something").write_all(bytes);
    }
    fn say(&mut self, message: &[u8]) {
        let mut out = vec![];
        self.put(message, &mut out);
        self.write(&out);
    }
    fn says(&mut self, message: &ClientMessage) {
        self.say(&write(message));
    }
    fn say_no_more(&mut self) {
        let write = self.write.take().unwrap();
        let _ = rustix::net::shutdown(&write, rustix::net::Shutdown::Write);
    }

    /// The next message, unless it is one that this client doesn't know. `None`: see `next`.
    fn hears(&mut self) -> Option<CoreMessage> {
        loop {
            match read_core(&self.next()?) {
                Ok(FromCore::Message(message)) => {
                    self.last = format!("{message:?}");
                    return Some(message);
                }
                _ => self.others += 1,
            }
        }
    }
    /// The next message, as it came. `None`: the link has ended, and not in the middle of one.
    fn next(&mut self) -> Option<Vec<u8>> {
        loop {
            let next = if self.has_frames {
                Frame::split(&self.bytes, FRAME_BYTES_MAX).unwrap().map(|(frame, count)| (if let Frame::Message(message) = frame { message.to_vec() } else { panic!("{frame:?}") }, count))
            } else {
                split_line(&self.bytes, FRAME_BYTES_MAX).unwrap().map(|(line, count)| (line.to_vec(), count))
            };
            if let Some((message, count)) = next {
                self.bytes.drain(..count);
                return Some(message);
            }
            let want = [poll::Want { name: (), fd: self.read.as_fd(), read: true, write: false }];
            assert!(!poll::wait(&want, Some(SOON)).unwrap().is_empty(), "nothing comes after {:?}", self.last);
            let mut into = [0; 16 << 10];
            // (Linux says so if the core never read the last of what this one said)
            match self.read.read(&mut into).or_else(|e| if e.kind() == ErrorKind::ConnectionReset { Ok(0) } else { Err(e) }).unwrap() {
                0 => {
                    assert!(self.bytes.is_empty(), "it was cut off: {:?}", String::from_utf8_lossy(&self.bytes));
                    return None;
                }
                count => self.bytes.extend_from_slice(&into[..count]),
            }
        }
    }
    /// What the hello is answered with. Whoever isn't let in is told why, and then nothing more.
    fn is_welcome(&mut self) -> Result<Welcome, ErrorCode> {
        match self.hears() {
            Some(CoreMessage::Welcome(welcome)) => Ok(welcome),
            Some(CoreMessage::Refused(refused)) => {
                assert!(self.hears().is_none(), "nothing comes after that");
                Err(refused.refusal.code())
            }
            other => panic!("no answer to a hello: {other:?}"),
        }
    }
    fn hello(&mut self, kind: Kind) -> Result<Welcome, ErrorCode> {
        self.say(&hello_of(kind, Some(ClientRun { id: ClientId(self.run), received: Count::default() })));
        self.is_welcome()
    }
    fn is_there(&mut self, n: u32) {
        self.says(&ping(n));
        assert_eq!(self.hears(), Some(pong(n)));
    }
    fn asks(&mut self, welcome: &Welcome, command: impl Into<deckhand_protocol::command::Command>) -> RequestId {
        self.seq += 1;
        let id = RequestId { epoch: welcome.store_epoch, client: self.run, seq: self.seq.into() };
        self.says(&ClientMessage::Command(Request { id, command: command.into() }));
        id
    }
}

fn hello(client: Kind) -> Vec<u8> {
    hello_of(client, None)
}
fn hello_of(client: Kind, run: Option<ClientRun>) -> Vec<u8> {
    write_hello(&Hello { protocol: PROTOCOL, client, version: Some(Line::new("9.9.9").unwrap()), run })
}
fn window(token: &Secret) -> Kind {
    Kind::Window(WindowHello { token: token.clone() })
}
fn program(token: &Secret) -> Kind {
    Kind::Program(ProgramHello { token: token.clone() })
}
fn ping(n: u32) -> ClientMessage {
    ClientMessage::Ping(Ping { n: n.into() })
}
fn pong(n: u32) -> CoreMessage {
    CoreMessage::Pong(Pong { n: n.into() })
}
fn this_process() -> ProcessId {
    let me = rustix::process::getpid();
    ProcessId { pid: me.as_raw_nonzero().get() as u32, started: process::born(me).unwrap() }
}
fn agent() -> Caller {
    Caller::Agent { agent: "agt_1".parse().unwrap(), role: AgentRole::TabAgent }
}

// ---- other processes

/// Not a test: this program as another process, for the tests here. What it is comes on its stdin, one line of JSON, and it
/// ends when that is closed. Without one, as when all tests are run, it does nothing.
#[test]
fn played() {
    let mut line = String::new();
    std::io::stdin().read_line(&mut line).unwrap();
    let Ok(what) = serde_json::from_str::<Value>(&line) else { return };
    // SAFETY: a system call without conditions. Longer than any test takes.
    unsafe { libc::alarm(300) };
    let path = |name: &str| PathBuf::from(what[name].as_str().unwrap());
    let until_over = || while std::io::stdin().read_line(&mut String::new()).unwrap() > 0 {};
    match what["is"].as_str().unwrap() {
        // Says this, and passes on the first line that it hears.
        "client" => {
            let mut socket = BufReader::new(File::from(sock::connect(&path("socket")).unwrap()));
            rustix::io::ioctl_fionbio(socket.get_ref(), false).unwrap();
            socket.get_mut().write_all(format!("{}\n", what["says"].as_str().unwrap()).as_bytes()).unwrap();
            let mut heard = String::new();
            socket.read_line(&mut heard).unwrap();
            eprint!("{heard}");
            until_over();
        }
        // Has another one play that.
        "parent" => {
            let mut child = Played::new(&std::env::current_exe().unwrap());
            child.is(&what["of"]);
            eprintln!("{}", child.says());
            until_over();
        }
        "core" => {
            let home = Home {
                root: tempfile::tempdir().unwrap(),
                run: path("run"),
                data: path("data"),
                rows: Arc::default(),
                notes: Arc::default(),
                starts_in: Duration::ZERO,
                lasts: Arc::default(),
                holder: None,
            };
            let over = Arc::new(AtomicBool::new(false));
            let is_over = over.clone();
            let ended = home.lives(
                |links| {
                    let waker = links.waker();
                    thread::spawn(move || {
                        // Each line is a program, and what it is to be: this core starts it.
                        let mut line = String::new();
                        while std::io::stdin().read_line(&mut line).unwrap() > 0 {
                            let what: Value = serde_json::from_str(&line).unwrap();
                            let mut child = Played::new(Path::new(what["program"].as_str().unwrap()));
                            child.is(&what["of"]);
                            eprintln!("{}", child.says());
                            line.clear();
                        }
                        over.store(true, Ordering::SeqCst);
                        waker.wake();
                    });
                },
                Box::new(move || is_over.load(Ordering::SeqCst)),
            );
            assert_eq!(ended, Ok(End::Over));
        }
        // The program itself: `Program`.
        "program" => {
            let account = places::Account { home: path("home"), name: "ada".into(), shell: path("shell") };
            // (none of the system's own programs is asked for anything)
            let system = System { account: Some(account), manager: Manager::Launchd { launchctl: "/nowhere".into() }, ..System::here() };
            let end = obey(&Wish::Serve { goes_on: false, run: path("run"), data: path("data") }, &system);
            std::process::exit([0, 3].into_iter().find(|code| end == ExitCode::from(*code)).unwrap_or(1).into());
        }
        other => panic!("{other}"),
    }
}

/// One that plays something. It is ended with this, whatever becomes of the test.
struct Played {
    child: Child,
    stdin: Option<ChildStdin>,
    says: BufReader<std::process::ChildStderr>,
}
impl Played {
    fn new(program: &Path) -> Self {
        let mut child = Command::new(program).args(["--exact", "hello::played", "--nocapture"]).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::piped()).spawn().unwrap();
        let (stdin, says) = (child.stdin.take(), BufReader::new(child.stderr.take().unwrap()));
        Self { child, stdin, says }
    }
    fn id(&self) -> ProcessId {
        let pid = rustix::process::Pid::from_child(&self.child);
        ProcessId { pid: self.child.id(), started: process::born(pid).unwrap() }
    }
    fn is(&mut self, what: &Value) {
        writeln!(self.stdin.as_mut().unwrap(), "{what}").unwrap();
    }
    fn says(&mut self) -> String {
        let mut line = String::new();
        self.says.read_line(&mut line).unwrap();
        line.trim_end().into()
    }
    /// What a client's hello was answered with.
    fn is_let_in(&mut self) -> Result<Caller, ErrorCode> {
        answer(&self.says())
    }
}
fn answer(line: &str) -> Result<Caller, ErrorCode> {
    match read_core(line.as_bytes()) {
        Ok(FromCore::Message(CoreMessage::Welcome(welcome))) => Ok(welcome.caller),
        Ok(FromCore::Message(CoreMessage::Refused(refused))) => Err(refused.refusal.code()),
        other => panic!("{line:?} is no answer to a hello: {other:?}"),
    }
}
impl Drop for Played {
    fn drop(&mut self) {
        self.stdin = None;
        let begin = Instant::now();
        while !matches!(self.child.try_wait(), Ok(Some(_))) {
            // (it has had time to end what it started itself)
            if begin.elapsed() > Duration::from_secs(5) {
                let _ = self.child.kill();
            }
            thread::sleep(Duration::from_millis(1));
        }
    }
}

// ---- who is let in

/// The hello matrix (docs/plans/rust-core-rewrite.md, below Wave 2), but for the window's signature and an agent's own
/// processes, which have tests of their own. Over each stream that there is, in frames and in lines. (Of another user nobody
/// gets as far as this: `deckhand_trust`'s `peer_allowed_table`, and the socket's folder is private.)
#[test]
fn whoever_proves_who_they_are_is_let_in() {
    let home = Home::new();
    let package = Sha256([5; 32]);
    let plugin = Caller::Plugin { plugin: "notes".parse().unwrap() };
    let of_script = home.script();
    let of_agent = home.gives(agent(), Gets::Nothing, Good::While(vec![this_process()]));
    let of_plugin = home.gives(plugin.clone(), Gets::Plugin { package, may: vec![] }, Good::While(vec![this_process()]));
    let of_app = home.gives(Caller::App { tab: "tab_1".parse().unwrap() }, Gets::Nothing, Good::While(vec![this_process()]));
    let gone = home.gives(agent(), Gets::Nothing, Good::While(vec![ProcessId { pid: 1, started: 1 }]));
    let core = home.core();
    let of_window = home.window_token();

    let here = |is_window: bool| Peer::Program { line: vec![this_process()], ours: is_window.then_some(Signed { version: Release::parse("1.0.0") }) };
    let (device, machine) = ("dev_a1".parse().unwrap(), MachineId([7; 8]));
    let (browser, attic) = (Peer::Browser { device }, Peer::Machine { machine });
    let of_browser = || Kind::Browser(BrowserHello { key: Secret::new("k") });
    let of_machine = |machine| Kind::Machine(MachineHello { machine, name: Line::new("attic").unwrap() });
    let integration = |token: &Secret| {
        Kind::Integration(IntegrationHello {
            token: token.clone(),
            integration: Integration { harness: "pi".parse().unwrap(), version: Line::new("1").unwrap(), tools: vec![], abilities: vec![], failed: None },
        })
    };
    let guess = Secret::new("a guess");
    use ErrorCode::*;
    use Over::*;
    let all = [CoreSock, Socket, Pipes].as_slice();
    let edge = [Socket, Pipes].as_slice();
    for has_frames in [true, false] {
        for (overs, peer, kind, want) in [
            // The command line, an agent, a script
            (all, here(false), program(&of_script), Ok(Caller::Script {})),
            (all, here(false), program(&of_agent), Ok(agent())),
            (all, here(false), integration(&of_agent), Ok(agent())),
            (all, here(false), integration(&of_script), Err(UnknownToken)),
            (all, here(false), program(&guess), Err(UnknownToken)),
            (all, here(false), program(&gone), Err(UnknownToken)),
            // The window. `core.sock` never says of this program that it is one.
            (edge, here(true), window(&of_window), Ok(Caller::UserHere {})),
            (edge, here(true), window(&guess), Err(UnknownToken)),
            (all, here(false), window(&of_window), Err(NotDeckhand)),
            (all, here(false), window(&of_script), Err(UnknownToken)),
            (all, here(false), program(&of_window), Err(UnknownToken)),
            // A plugin token from an earlier core is revoked on startup (`Plugins::start`). Live `PluginHello` acceptance is proved in `deckhand-engine`.
            (all, here(false), Kind::Plugin(PluginHello { token: of_plugin.clone(), package }), Err(UnknownToken)),
            (all, here(false), Kind::Plugin(PluginHello { token: of_plugin.clone(), package: Sha256([6; 32]) }), Err(UnknownToken)),
            (all, here(false), program(&of_app), Err(UnknownToken)),
            // A browser and another machine, as the edge has proved them. Who is paired, their own domains say, and as yet nobody is.
            (edge, browser.clone(), of_browser(), Err(NotAccepting)),
            (edge, attic.clone(), of_machine(machine), Err(NotAccepting)),
            (edge, attic.clone(), of_machine(MachineId([8; 8])), Err(NotDeckhand)),
            (edge, browser.clone(), of_machine(machine), Err(NotDeckhand)),
            (edge, browser.clone(), window(&of_window), Err(NotDeckhand)),
            (edge, browser.clone(), program(&of_agent), Err(UnknownToken)),
            (edge, attic.clone(), program(&of_agent), Err(UnknownToken)),
            (all, here(false), of_browser(), Err(NotDeckhand)),
            (all, here(false), of_machine(machine), Err(NotDeckhand)),
        ] {
            for over in overs {
                let what = format!("{kind:?} over {over:?}");
                let mut client = Client::over(*over, &home, &core, peer.clone(), has_frames);
                let let_in = client.hello(kind.clone());
                assert_eq!(let_in.as_ref().map(|welcome| welcome.caller.clone()).map_err(|code| *code), want, "{what}");
                if let_in.is_ok() {
                    client.is_there(7);
                }
            }
        }
        // The program of an app tab is answered in its own protocol, and only by the token of one. (Whoever has that waits for the
        // window: `deckhand-core`'s `an_app_is_let_in_once_its_window_has_said_which_it_is_and_where_it_draws`.)
        for token in [&guess, &of_script] {
            for over in all {
                let mut client = Client::over(*over, &home, &core, here(false), has_frames);
                client.say(json!({ "id": "h", "v": 1, "type": "hello", "token": token }).to_string().as_bytes());
                let answer: serde_json::Value = serde_json::from_slice(&client.next().unwrap()).unwrap();
                assert_eq!((&answer["id"], &answer["type"], &answer["result"]["code"]), (&json!("h"), &json!("result"), &json!("unknown_token")), "{over:?}: {answer}");
                assert!(client.next().is_none(), "nothing comes after that");
            }
        }
        // What is no hello of this protocol: a sandbox, which isn't there yet, one without a version, and a command before any.
        let sandbox = br#"{"type":"hello","protocol":{"speaks":2,"accepts":2},"client":{"kind":"sandbox","token":"t"}}"#;
        for (said, want) in [(&sandbox[..], BadMessage), (br#"{"type":"hello","token":"t"}"#, BadMessage), (&write(&ping(1)), HelloFirst), (b"what?", HelloFirst)] {
            for over in all {
                let mut client = Client::over(*over, &home, &core, here(false), has_frames);
                client.say(said);
                assert_eq!(client.is_welcome().err(), Some(want), "{}", String::from_utf8_lossy(said));
            }
        }
    }
    drop(core);
    // Nobody finds a token in what the core writes down.
    let written = format!("{:?} {:?}", home.notes.lock().unwrap(), home.rows.lock().unwrap());
    for secret in [&of_script, &of_agent, &of_plugin, &of_app, &of_window, &gone, &guess] {
        assert!(!written.contains(secret.reveal()));
    }
}

/// A program that an agent starts is that agent, too. Anybody else who has read its token is nobody.
#[test]
fn an_agents_token_is_good_inside_its_own_program() {
    let home = Home::new();
    let mut its = Played::new(&std::env::current_exe().unwrap());
    let token = home.gives(agent(), Gets::Nothing, Good::Inside(vec![its.id()]));
    let _core = home.core();
    let client = json!({ "is": "client", "socket": home.socket(), "says": String::from_utf8(hello(program(&token))).unwrap() });
    let mut elsewhere = Played::new(&std::env::current_exe().unwrap());
    elsewhere.is(&client);
    assert_eq!(elsewhere.is_let_in(), Err(ErrorCode::UnknownToken));
    assert_eq!(Client::at(&home, true).hello(program(&token)).err(), Some(ErrorCode::UnknownToken));
    its.is(&json!({ "is": "parent", "of": json!({ "is": "parent", "of": client }) }));
    assert_eq!(its.is_let_in(), Ok(agent()));
}

/// It is one by its signature, which also says its version, and only if neither the core nor the holder started it.
#[cfg(target_os = "macos")]
#[test]
fn the_window_is_known_by_its_signature() {
    let home = Home::new();
    let app = |identifier: &str, version: &str| {
        let folder = home.root.path().join(format!("{identifier} {version}.app"));
        let program = folder.join("Contents/MacOS/window");
        fs::create_dir_all(program.parent().unwrap()).unwrap();
        fs::copy(std::env::current_exe().unwrap(), &program).unwrap();
        let entries = [("CFBundleIdentifier", identifier), ("CFBundleExecutable", "window"), ("CFBundleShortVersionString", version), ("CFBundlePackageType", "APPL")];
        let entries: String = entries.iter().map(|(key, value)| format!("<key>{key}</key><string>{value}</string>")).collect();
        fs::write(folder.join("Contents/Info.plist"), format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?><plist version=\"1.0\"><dict>{entries}</dict></plist>")).unwrap();
        let done = Command::new("/usr/bin/codesign").args(["--force", "--sign", "-"]).arg(&folder).output().unwrap();
        assert!(done.status.success(), "{done:?}");
        program
    };
    let (newer, older, another) = (app("dev.deckhand.app", "2.3.0"), app("dev.deckhand.app", "2.2.0"), app("dev.deckhand.other", "2.3.0"));
    // (this test has started everybody here, so the core has a process of its own)
    let mut core = Played::new(&std::env::current_exe().unwrap());
    core.is(&json!({ "is": "core", "run": home.run, "data": home.data }));
    let begin = Instant::now();
    while sock::connect(&home.socket()).is_err() {
        assert!(begin.elapsed() < SOON, "it never listens");
        thread::sleep(Duration::from_millis(5));
    }
    let client = |token: &Secret| json!({ "is": "client", "socket": home.socket(), "says": String::from_utf8(hello(window(token))).unwrap() });
    let (good, guess) = (client(&home.window_token()), client(&Secret::new("a guess")));
    use ErrorCode::*;
    for (what, program, hello, want) in [
        ("signed as another program", &another, &good, Err(NotDeckhand)),
        ("without the token", &newer, &guess, Err(UnknownToken)),
        ("the older one, which is the first", &older, &good, Ok(Caller::UserHere {})),
        ("the newer one", &newer, &good, Ok(Caller::UserHere {})),
        ("the older one, which says that it is 9.9.9", &older, &good, Err(WindowTooOld)),
    ] {
        let mut window = Played::new(program);
        window.is(hello);
        assert_eq!(window.is_let_in(), want, "{what}");
    }
    core.is(&json!({ "program": newer, "of": good }));
    assert_eq!(core.is_let_in(), Err(NotDeckhand), "a program in a tab isn't the window, whatever its signature");
}

// ---- what is said

/// Whatever came with the hello in one go is heard after it, and what is answered last comes before the end.
#[test]
fn nothing_is_lost_behind_a_hello_or_before_an_end() {
    let home = Home::new();
    let token = home.script();
    let core = home.core();
    let peer = Peer::Program { line: vec![this_process()], ours: None };
    for over in [Over::CoreSock, Over::Socket, Over::Pipes] {
        for has_frames in [true, false] {
            for at_once in [usize::MAX, 1, 50] {
                let mut client = Client::over(over, &home, &core, peer.clone(), has_frames);
                let mut all = vec![];
                client.put(&hello(program(&token)), &mut all);
                (0..20).for_each(|n| client.put(&write(&ping(n)), &mut all));
                all.chunks(at_once.min(all.len())).for_each(|some| client.write(some));
                client.say_no_more();
                assert!(client.is_welcome().is_ok());
                (0..20).for_each(|n| assert_eq!(client.hears(), Some(pong(n))));
                assert_eq!(client.hears(), None);

                // Nobody listens to what comes behind a hello that wasn't accepted.
                let mut stranger = Client::over(over, &home, &core, peer.clone(), has_frames);
                let mut all = vec![];
                stranger.put(&hello(program(&Secret::new("a guess"))), &mut all);
                stranger.put(&hello(program(&token)), &mut all);
                stranger.write(&all);
                assert_eq!(stranger.is_welcome().err(), Some(ErrorCode::UnknownToken));
            }
        }
    }
}

/// The core ends while somebody says things, who hasn't read for a while. All that it had answered is heard, in its order and
/// whole, and then the end.
#[test]
fn what_was_answered_is_heard_when_the_core_ends() {
    const ANSWERED: u32 = 1000;
    let home = Home::new();
    let token = home.script();
    for has_frames in [true, false] {
        let core = home.core();
        let (here, there) = sock::pair().unwrap();
        // (nearly all of it waits in the core, and not with the system)
        rustix::net::sockopt::set_socket_send_buffer_size(&here, 4096).unwrap();
        assert!(core.door.open(ByteStream::socket(here).unwrap(), Peer::Program { line: vec![this_process()], ours: None }));
        let mut client = Client::new(there.try_clone().unwrap().into(), there.into(), has_frames);
        client.hello(program(&token)).unwrap();
        let pings = |client: &mut Client, which: std::ops::Range<u32>| {
            let mut many = vec![];
            which.for_each(|n| client.put(&write(&ping(n)), &mut many));
            client.write(&many);
        };
        pings(&mut client, 0..ANSWERED);
        // Whenever the other one is answered, so was one of those.
        let mut other = Client::at(&home, true);
        other.hello(program(&token)).unwrap();
        (0..ANSWERED).for_each(|n| other.is_there(n));
        pings(&mut client, ANSWERED..4 * ANSWERED);
        core.is_told();
        let mut heard = 0;
        while let Some(said) = client.hears() {
            assert_eq!(said, pong(heard));
            heard += 1;
        }
        assert!(heard >= ANSWERED, "{heard} came");
        assert_eq!(core.ends(), Ok(End::Over));
    }
}

/// Nobody can hold a place without saying who they are, and it costs nobody else any time.
#[test]
fn whoever_says_nothing_is_told_to_go() {
    let home = Home::new();
    let token = home.script();
    let core = home.core();
    let begin = mono();
    let mut silent = Client::at(&home, false);
    let mut slow = Client::at(&home, true);
    slow.write(&[0]); // the first byte of a frame
    let mut other = Client::at(&home, true);
    other.hello(program(&token)).unwrap();
    // (the other one came last and was heard, so both are waited for by now: nearly all of that time passes at once)
    AHEAD.fetch_add((deckhand_core::limits::HELLO_WAIT - Duration::from_millis(300)).as_millis() as u64, Ordering::SeqCst);
    core.waker.wake();
    for client in [&mut silent, &mut slow] {
        // (whatever it is told, it is over)
        while client.hears().is_some() {}
    }
    let took = mono().since(begin);
    assert!((deckhand_core::limits::HELLO_WAIT..deckhand_core::limits::HELLO_WAIT * 4).contains(&took), "{took:?}");
    other.is_there(1);
}

/// With as many as there can be, the next one is told so, in whichever way it speaks. Whoever says nothing hears nothing: nobody
/// knows how to tell them.
#[test]
fn one_client_too_many_hears_that_in_its_own_way() {
    use rustix::process::{Resource, Rlimit, getrlimit, setrlimit};
    let limit = getrlimit(Resource::Nofile);
    setrlimit(Resource::Nofile, Rlimit { current: Some(limit.maximum.unwrap_or(u64::MAX).min(4096)), ..limit }).unwrap();
    let home = Home::new();
    let token = home.script();
    let _core = home.core();
    let mut all: Vec<_> = (0..deckhand_core::limits::LINKS_MAX)
        .map(|n| {
            let mut client = Client::at(&home, n % 2 == 0);
            client.hello(program(&token)).unwrap();
            client
        })
        .collect();
    let begin = Instant::now();
    let mut silent = Client::at(&home, true);
    for has_frames in [true, false] {
        let mut late = Client::at(&home, has_frames);
        assert_eq!(late.hello(program(&token)).err(), Some(ErrorCode::TooManyLinks), "in frames: {has_frames}");
        // (also if its hello comes in pieces)
        let mut slow = Client::at(&home, has_frames);
        let mut bytes = vec![];
        slow.put(&hello(program(&token)), &mut bytes);
        thread::sleep(Duration::from_millis(20));
        slow.write(&bytes[..1]);
        assert_eq!(slow.is_welcome().err(), Some(ErrorCode::TooManyLinks), "in frames: {has_frames}");
    }
    assert_eq!((silent.hears(), silent.bytes.len()), (None, 0));
    assert!(begin.elapsed() < Duration::from_secs(4), "it is let go soon: {:?}", begin.elapsed());
    all[100].is_there(1);
    all.pop();
    let begin = Instant::now();
    while Client::at(&home, true).hello(program(&token)).is_err() {
        assert!(begin.elapsed() < SOON, "there is a place again");
    }
}

/// On macOS nobody can say any more who it was. It is somebody, who isn't let in, and the core goes on.
#[test]
fn whoever_hangs_up_at_once_harms_nobody() {
    let home = Home::new();
    let token = home.script();
    let _core = home.core();
    let mut other = Client::at(&home, true);
    other.hello(program(&token)).unwrap();
    for n in 0..300 {
        let mut client = Client::at(&home, n % 2 == 0);
        if n % 3 == 0 {
            client.say(&hello(program(&token)));
        }
        drop(client);
        other.is_there(n);
    }
    let notes = home.notes.lock().unwrap();
    assert!(!notes.iter().any(|note| note.contains("nobody can be let in")), "{notes:?}");
}

/// *Prove first* 2 of the plan: with one client that reads nothing, two that say things as fast as they can, and the wake pipe
/// full, the command line and the window are answered in time all the same. (That a request which waits for the window's answer
/// goes on in the next round is proved at the links themselves, `link::tests`: as yet no domain asks the window for anything.)
#[test]
fn a_flood_and_a_stalled_client_cost_the_others_nothing() {
    const IN_TIME: Duration = Duration::from_secs(2);
    let home = Home::new();
    let token = home.script();
    let core = home.core();
    let stop = Arc::new(AtomicBool::new(false));
    let keeps_on = |reads: bool| {
        let mut client = Client::at(&home, true);
        client.hello(program(&token)).unwrap();
        let mut many = vec![];
        (0..1000).for_each(|n| client.put(&write(&ping(n)), &mut many));
        let stop = stop.clone();
        let (mut from, mut write) = (client.read, client.write.unwrap());
        for end in [&from, &write] {
            rustix::io::ioctl_fionbio(end, true).unwrap();
        }
        thread::spawn(move || {
            let (mut at, mut count, mut was_full, mut into) = (0, 0, 0, vec![0; 64 << 10]);
            while !stop.load(Ordering::SeqCst) {
                match write.write(&many[at..]) {
                    Ok(some) => (at, count) = ((at + some) % many.len(), count + some),
                    Err(e) => {
                        assert_eq!(e.kind(), ErrorKind::WouldBlock, "its link has ended");
                        was_full += 1;
                        thread::sleep(Duration::from_micros(50));
                    }
                }
                while reads && matches!(from.read(&mut into), Ok(1..)) {}
            }
            (count, was_full)
        })
    };
    let busy = [false, true, true].map(keeps_on);
    let wakes = {
        let (stop, waker) = (stop.clone(), core.waker.clone());
        thread::spawn(move || {
            while !stop.load(Ordering::SeqCst) {
                (0..70_000).for_each(|_| waker.wake());
                thread::sleep(Duration::from_millis(5));
            }
        })
    };

    let here = Peer::Program { line: vec![this_process()], ours: Some(Signed { version: None }) };
    let mut user = Client::over(Over::Socket, &home, &core, here, true);
    let user_welcome = user.hello(window(&home.window_token())).unwrap();
    let mut script = Client::at(&home, false);
    let script_welcome = script.hello(program(&token)).unwrap();
    let mut longest = Duration::ZERO;
    for _ in 0..100 {
        for (client, welcome) in [(&mut user, &user_welcome), (&mut script, &script_welcome)] {
            let begin = Instant::now();
            let of = RequestId { epoch: welcome.store_epoch, client: 1_000_000, seq: 1.into() };
            let id = client.asks(welcome, RequestOutcome { request: of });
            let Some(CoreMessage::Result(result)) = client.hears() else { panic!("no answer") };
            assert!(result.id == id && matches!(result.result, Said::Final(_)));
            longest = longest.max(begin.elapsed());
        }
    }
    stop.store(true, Ordering::SeqCst);
    let said = busy.map(|it| it.join().unwrap());
    wakes.join().unwrap();
    println!("the longest took {longest:?}, beside {said:?} (bytes, times without room)");
    assert!(longest < IN_TIME, "{longest:?}");
    // Each always had more to say than anybody took, and was heard often.
    let shortest = write(&ping(0)).len();
    assert!(said.iter().all(|(bytes, was_full)| *bytes > 200 * shortest && *was_full > 0), "{said:?}");
}

/// Ten minutes after the last one was here, on the clock of the core: here the test moves that on. The holder hears a goodbye, so
/// it starts none again, and what it has goes on.
#[test]
fn a_core_that_nobody_needs_ends_by_itself() {
    let (to, goodbye) = mpsc::channel();
    let mut home = Home::new();
    home.holder = Some(Arc::new(move |_, _| {
        let (here, there) = sock::pair().unwrap();
        let to = to.clone();
        thread::spawn(move || {
            rustix::io::ioctl_fionbio(&there, false).unwrap();
            let mut there = File::from(there);
            let says = |there: &mut File, words: ToCore<'_>| {
                let mut frame = vec![];
                words.put(&mut frame).unwrap();
                there.write_all(&frame).unwrap();
            };
            loop {
                let mut frame = vec![0; HEADER_BYTES];
                there.read_exact(&mut frame).unwrap();
                frame.resize(measure(&frame).unwrap(), 0);
                there.read_exact(&mut frame[HEADER_BYTES..]).unwrap();
                match ToHolder::read(&deckhand_holder_wire::frame::Frame::parse(&frame, false).unwrap()).unwrap() {
                    ToHolder::Hello { .. } => {
                        says(&mut there, ToCore::Welcome { wire: 1, instance: Instance([1; 16]), mark: b"" });
                        says(&mut there, ToCore::Holder(HolderRecord { pid: 1, revision: 1, after: After::Nothing, upgrade_failed: None, keeps_sessions: true }));
                        says(&mut there, ToCore::Listed);
                    }
                    ToHolder::Ping { ask } => says(&mut there, ToCore::Pong { ask }),
                    ToHolder::Goodbye(how) => {
                        says(&mut there, ToCore::Bye { secret: None });
                        return to.send(how).unwrap();
                    }
                    _ => {}
                }
            }
        });
        Ok(Some(There { link: here, who: ProcessId { pid: 1, started: 1 }, child: None }))
    }));
    let token = home.script();
    let mut core = home.core();
    let mut client = Client::at(&home, true);
    client.hello(program(&token)).unwrap();
    let later = |minutes: u64| {
        AHEAD.fetch_add(60_000 * minutes, Ordering::SeqCst);
        core.waker.wake();
        thread::sleep(Duration::from_millis(100));
    };
    later(30);
    client.is_there(1);
    drop(client);
    thread::sleep(Duration::from_millis(100));
    later(9);
    assert!(goodbye.try_recv().is_err() && !core.runs.as_ref().unwrap().is_finished(), "somebody may come back");
    later(2);
    assert_eq!(goodbye.recv_timeout(SOON), Ok(Leave::Stay));
    assert_eq!(core.runs.take().unwrap().join().unwrap(), Ok(End::Over));
    assert!(!home.socket().exists() && !home.token_file().exists());
    drop(home.core()); // (and the next one can begin)
}

/// The session holder says things as fast as they are taken, and a client too. Neither keeps the other waiting, nor anybody else.
#[test]
fn a_flood_from_the_holder_and_one_from_a_client_end_no_round() {
    let taken = Arc::new(AtomicU64::new(0));
    let mut home = Home::new();
    let token = home.script();
    let count = taken.clone();
    home.holder = Some(Arc::new(move |_, _| {
        let (here, there) = sock::pair().unwrap();
        let count = count.clone();
        // (it ends when the core lets go of its link)
        thread::spawn(move || {
            rustix::io::ioctl_fionbio(&there, false).unwrap();
            let mut there = File::from(there);
            let mut says = |words: &[ToCore<'_>]| {
                let mut frames = vec![];
                words.iter().for_each(|words| words.put(&mut frames).unwrap());
                there.write_all(&frames).is_ok()
            };
            let its = HolderRecord { pid: 1, revision: 1, after: After::Nothing, upgrade_failed: None, keeps_sessions: true };
            says(&[ToCore::Welcome { wire: 1, instance: Instance([1; 16]), mark: b"" }, ToCore::Holder(its), ToCore::Listed]);
            let (key, bytes) = (ChildKey::new(9).unwrap(), [b'x'; 16 << 10]);
            let some = [1, 100, bytes.len()].map(|size| ToCore::Output { key, piece: Piece { offset: 0, bytes: &bytes[..size] } });
            while says(&some) {
                count.fetch_add(3, Ordering::SeqCst);
            }
        });
        Ok(Some(There { link: here, who: ProcessId { pid: 1, started: 1 }, child: None }))
    }));
    let core = home.core();
    let taken = || taken.load(Ordering::SeqCst);
    let goes_on = |from: u64| {
        let begin = Instant::now();
        while taken() < from + 2000 {
            assert!(begin.elapsed() < SOON, "nobody listens to the holder");
            thread::sleep(Duration::from_millis(1));
        }
    };
    goes_on(0);

    let mut client = Client::at(&home, true);
    client.hello(program(&token)).unwrap();
    let mut beside = |what: &str| {
        let mut meanwhile: Vec<_> = (0..101)
            .map(|n| {
                let before = taken();
                client.is_there(n);
                taken() - before
            })
            .collect();
        meanwhile.sort_unstable();
        // Its question is heard in the next round, and that has 64 frames. The rest is what the sockets hold, and what the core does
        // until this thread has its turn.
        println!("{what}: of the holder's frames {} were taken until the client was answered, and at most {}", meanwhile[50], meanwhile[100]);
        assert!(meanwhile[50] < 2000, "{meanwhile:?}");
    };
    beside("a flood from the holder");

    let mut floods = Client::at(&home, true);
    floods.hello(program(&token)).unwrap();
    let (mut from, mut write_to) = (floods.read, floods.write.unwrap());
    let reads = thread::spawn(move || while matches!(from.read(&mut [0; 64 << 10]), Ok(1..)) {});
    let writes = thread::spawn(move || {
        let mut many = vec![];
        (0..1000).for_each(|n| Frame::Message(&write(&ping(n))).write(&mut many));
        while write_to.write_all(&many).is_ok() {}
    });
    goes_on(taken());
    beside("a client's flood too");
    goes_on(taken());
    core.ends().unwrap();
    reads.join().unwrap();
    writes.join().unwrap();
}

/// Sixteen programs print something at once, and each takes long to read. A round hears one of them, and then it is everybody else's
/// turn. Before all of that is heard nothing more is read, so whoever prints more waits. And nothing is lost: each is asked something
/// in its first and in its last bytes, and answers both, in that order.
#[test]
fn a_round_hears_the_holder_for_its_time_and_reads_on_when_that_is_done() {
    const ALL: u64 = 16;
    let mut home = Home::new();
    let key = |n| ChildKey::new(n).unwrap();
    let (here, there) = sock::pair().unwrap();
    // (a Mac's socket holds 8 KiB, and what the holder says at once here is more)
    rustix::net::sockopt::set_socket_recv_buffer_size(&here, 64 << 10).unwrap();
    rustix::net::sockopt::set_socket_send_buffer_size(&there, 64 << 10).unwrap();
    let (unread, here, mut there) = (here.try_clone().unwrap(), Mutex::new(Some(here)), File::from(there));
    home.holder = Some(Arc::new(move |_, _| Ok(here.lock().unwrap().take().map(|link| There { link, who: ProcessId { pid: 1, started: 1 }, child: None }))));
    let (list, mut out, mut more) = (a_list(&home, ALL), vec![], vec![]);
    for n in 1..=ALL {
        let bytes = format!("\x1b[?3001$p{}\x1b[?3002$p", "x".repeat(300));
        ToCore::Output { key: key(n), piece: Piece { offset: 0, bytes: bytes.as_bytes() } }.put(&mut out).unwrap();
        ToCore::Output { key: key(n), piece: Piece { offset: bytes.len() as u64, bytes: b"more" } }.put(&mut more).unwrap();
    }
    there.write_all(&list).unwrap();

    // Each round begins with this: the holder does what it can do just then. It says nothing before it was asked for all of them.
    let mut asked = 0;
    let (mut waiting, mut read, mut answers, mut rounds) = (0, vec![], BTreeMap::<_, Vec<u8>>::new(), 0);
    let round = move || {
        A_LOOK.store(4, Ordering::SeqCst);
        rounds += 1;
        assert!(rounds < 5000, "{answers:?}");
        let before = answers.len();
        _ = there.read_to_end(&mut read);
        while let Some(count) = read.get(..HEADER_BYTES).map(|header| measure(header).unwrap()).filter(|count| read.len() >= *count) {
            let frame: Vec<_> = read.drain(..count).collect();
            match ToHolder::read(&deckhand_holder_wire::frame::Frame::parse(&frame, false).unwrap()) {
                Ok(ToHolder::Input { key, piece }) => answers.entry(key).or_default().extend(piece.bytes),
                Ok(ToHolder::Confirm { offset: 0, .. }) => {
                    asked += 1;
                    if asked == ALL {
                        there.write_all(&out).unwrap();
                    }
                }
                _ => {}
            }
        }
        assert!(answers.len() - before <= 1, "{} were heard in one round", answers.len() - before);
        if waiting > 0 && answers.len() < ALL as usize {
            assert_eq!(rustix::io::ioctl_fionread(&unread).unwrap(), waiting as u64, "more is read, and {} were heard", answers.len());
        } else if waiting == 0 && !answers.is_empty() {
            waiting = more.len();
            there.write_all(&more).unwrap();
        }
        answers.values().filter(|its| **its == b"\x1b[?3001;0$y\x1b[?3002;0$y").count() as u64 == ALL
    };
    let round = std::cell::RefCell::new(round);
    assert_eq!(home.lives(|_| {}, Box::new(move || (round.borrow_mut())())), Ok(End::Over));
}

/// At its end a core waits 2 s for the pictures of its terminals. Whatever else goes on beside that makes it no longer.
#[test]
fn news_without_an_end_make_the_end_of_a_core_no_longer() {
    let mut home = Home::new();
    let (here, there) = sock::pair().unwrap();
    let (here, mut there) = (Mutex::new(Some(here)), File::from(there));
    home.holder = Some(Arc::new(move |_, _| Ok(here.lock().unwrap().take().map(|link| There { link, who: ProcessId { pid: 1, started: 1 }, child: None }))));
    let list = a_list(&home, 1);
    there.write_all(&list).unwrap();
    HANGS.store(true, Ordering::SeqCst);
    A_LOOK.store(1, Ordering::SeqCst);
    assert_eq!(home.lives(|_| {}, Box::new(|| IS_AT_IT.load(Ordering::SeqCst))), Ok(End::Over));
    let heard = NEWS.load(Ordering::SeqCst);
    assert!((100..=2_000 + 64).contains(&heard), "{heard} times 1 ms, and one round before that");
}
/// What a holder says first: it runs so many programs in terminals, and this core knows them.
fn a_list(home: &Home, count: u64) -> Vec<u8> {
    let mut list = vec![];
    ToCore::Welcome { wire: 1, instance: Instance([1; 16]), mark: b"" }.put(&mut list).unwrap();
    ToCore::Holder(HolderRecord { pid: 1, revision: 1, after: After::Nothing, upgrade_failed: None, keeps_sessions: true }).put(&mut list).unwrap();
    for n in 1..=count {
        let key = ChildKey::new(n).unwrap();
        let runs = json!({ "Runs": { "pid": 1000, "started": n } });
        let start = json!({ "owner": { "Tab": format!("tab_{n}") }, "how": runs, "holder": Instance([1; 16]), "boot": "one", "token": null });
        let child = ("probe".into(), format!("\"child.{n}\"")); // (who has it, in a build with that part)
        home.rows.lock().unwrap().extend([(("starts".into(), serde_json::to_string(&key).unwrap()), start.to_string()), (child, format!("\"{n}\""))]);
        let record = json!({ "label": "", "process": "running", "program": { "pid": 1000, "born": n }, "input": { "state": "open", "accepted": 0, "written": 0 },
            "output_base": 0, "age_ms": 0, "size": { "columns": 80, "rows": 24, "width": 0, "height": 0 } });
        ToCore::Child { key, kind: deckhand_holder_wire::launch::Kind::Terminal, record: serde_json::from_value(record).unwrap() }.put(&mut list).unwrap();
    }
    ToCore::Listed.put(&mut list).unwrap();
    list
}

// ---- its folder

#[test]
fn the_windows_token_is_there_for_as_long_as_its_core_and_is_new_each_time() {
    let home = Home::new();
    let victim = home.root.path().join("something of the user's");
    let mut before = vec![];
    for n in 0..4 {
        let core = home.core();
        let (token, about) = (home.window_token(), fs::symlink_metadata(home.token_file()).unwrap());
        assert!(about.is_file() && about.permissions().mode() & 0o777 == 0o600);
        assert!(token.reveal().len() == 64 && token.reveal().bytes().all(|b| b.is_ascii_hexdigit()) && !before.contains(&token));
        // (the socket came last, so whoever can connect finds the token)
        assert_eq!(fs::symlink_metadata(home.socket()).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(names(&home.place()), ["core.sock", "window.token"]);
        assert_eq!(core.ends(), Ok(End::Over));
        assert_eq!(names(&home.place()), Vec::<String>::new(), "nothing is left");
        before.push(token);
        // What stands in its place by then is replaced, and a link there leads its token nowhere.
        fs::write(&victim, "mine").unwrap();
        match n {
            0 => symlink(&victim, home.token_file()).unwrap(),
            1 => symlink(&victim, home.token_file().with_extension("new")).unwrap(),
            2 => fs::write(home.token_file(), "of a core that was killed").unwrap(),
            _ => {}
        }
    }
    assert_eq!(fs::read_to_string(&victim).unwrap(), "mine");

    // Somebody else's in its place is theirs.
    let core = home.core();
    for path in [home.token_file(), home.socket()] {
        fs::remove_file(&path).unwrap();
        fs::write(&path, "another's").unwrap();
    }
    assert_eq!(core.ends(), Ok(End::Over));
    assert_eq!(names(&home.place()), ["core.sock", "window.token"]);
}
fn names(folder: &Path) -> Vec<String> {
    let mut names: Vec<_> = fs::read_dir(folder).unwrap().map(|entry| entry.unwrap().file_name().into_string().unwrap()).collect();
    names.sort();
    names
}

/// The one that is there goes on as if nothing had been.
#[test]
fn a_second_core_touches_nothing_of_the_first() {
    let home = Home::new();
    let token = home.script();
    let core = home.core();
    let mut client = Client::at(&home, true);
    client.hello(program(&token)).unwrap();
    let state = |home: &Home| {
        (home.window_token(), home.rows.lock().unwrap().clone(), [home.token_file(), home.socket()].map(|path| std::os::unix::fs::MetadataExt::ino(&fs::symlink_metadata(path).unwrap())))
    };
    let before = state(&home);
    assert_eq!(home.tries().err(), Some(Ok(End::ThereIsOne)));
    // One with another data folder isn't kept out by the lock, but it finds somebody who listens.
    let another = Home { data: home.root.path().join("another"), run: home.run.clone(), ..Home::new() };
    fs::create_dir(&another.data).unwrap();
    let why = another.tries().err().unwrap().unwrap_err();
    assert!(why.contains("another core listens"), "{why}");
    assert!(state(&home) == before);
    client.is_there(1);
    drop(client);
    assert_eq!(core.ends(), Ok(End::Over));

    // Nobody listens on what a core leaves that is killed.
    drop(sock::listen(&home.socket()).unwrap());
    assert!(home.socket().exists());
    let core = home.core();
    Client::at(&home, true).hello(program(&token)).unwrap();
    drop(core);

    // Whoever can't find out whether somebody listens takes nobody for dead.
    let somebody = sock::listen(&home.socket()).unwrap();
    fs::set_permissions(home.socket(), fs::Permissions::from_mode(0o000)).unwrap();
    let why = home.tries().err().unwrap().unwrap_err();
    assert!(why.contains("nobody can tell"), "{why}");
    fs::set_permissions(home.socket(), fs::Permissions::from_mode(0o600)).unwrap();
    let _comes = sock::connect(&home.socket()).unwrap();
    sock::accept(&somebody).unwrap();
}

/// The next core waits for this one, but not for long. So whoever doesn't read, and what still writes a file, have the same two
/// seconds, and not one after the other.
#[test]
fn a_core_ends_in_time_for_the_next_one() {
    let home = Home::new();
    let token = home.script();
    let core = home.core();
    assert_eq!(core.ends(), Ok(End::Over));
    let lasts = std::mem::take(&mut *home.lasts.lock().unwrap());
    assert!(lasts.len() == 2 && lasts[0].1.is_zero() && !lasts[1].1.is_zero(), "nothing begins any more, and then there is time: {lasts:?}");

    let core = home.core();
    let (here, there) = sock::pair().unwrap();
    rustix::net::sockopt::set_socket_send_buffer_size(&here, 4096).unwrap();
    assert!(core.door.open(ByteStream::socket(here).unwrap(), Peer::Program { line: vec![this_process()], ours: None }));
    let mut silent = Client::new(there.try_clone().unwrap().into(), there.into(), true);
    silent.hello(program(&token)).unwrap();
    let mut pings = vec![];
    (0..4000).for_each(|n| silent.put(&write(&ping(n)), &mut pings));
    silent.write(&pings);
    let mut other = Client::at(&home, true);
    other.hello(program(&token)).unwrap();
    (0..4000).for_each(|n| other.is_there(n));
    let told = Instant::now();
    assert_eq!(core.ends(), Ok(End::Over));
    let lasts = home.lasts.lock().unwrap();
    let &[(first, stop), (last, left)] = lasts.as_slice() else { panic!("expected two shutdown calls: {lasts:?}") };
    assert!(stop.is_zero());
    // Links start their last words before the workers are stopped, while screens are being kept.
    // Only that head start can be left over, never a fresh worker budget after the link wait.
    assert!(last.duration_since(told) >= LAST_WORDS, "the silent link didn't get its time: {lasts:?}");
    assert!(left < LAST_WORDS && left <= first.duration_since(told), "the two waits didn't share their time: {lasts:?}");
}

/// Another one begins in the same runtime folder just when this one ends. Whose the names there are by then, nobody can say.
#[test]
fn whoever_ends_while_another_one_starts_takes_nothing_away() {
    let home = Home::new();
    let core = home.core();
    let of_window = home.window_token();
    let starts = lock::be_the_one(&home.run).unwrap().expect("a core that serves has it no more");
    let begin = Instant::now();
    drop(core);
    assert!(begin.elapsed() < lock::OTHER_ENDS, "it doesn't wait for that");
    assert!(home.socket().exists() && home.window_token() == of_window);
    drop(starts);
    // Whoever comes next replaces them, and takes its own away.
    let core = home.core();
    assert_ne!(home.window_token(), of_window);
    drop(core);
    assert!(!home.socket().exists() && !home.token_file().exists());
}

/// Two data folders with one runtime folder, and both start at once. One of them serves, with all that belongs to it. The other
/// finds it there, and touches nothing.
#[test]
fn of_two_that_start_at_once_one_serves_whole() {
    for n in 0..4 {
        let home = Home::new();
        let another = Home { data: home.root.path().join("another"), run: home.run.clone(), ..Home::new() };
        fs::create_dir(&another.data).unwrap();
        let token = home.script();
        another.rows.lock().unwrap().extend(home.rows.lock().unwrap().clone());
        // The first one takes its time with its store, and the other comes meanwhile.
        let slow = Home { starts_in: Duration::from_millis(400), ..home.copy() };
        let first = thread::spawn(move || slow.tries());
        thread::sleep(Duration::from_millis(100 * n));
        let second = another.tries();
        let (mut serving, mut ended) = (vec![], vec![]);
        for it in [first.join().unwrap(), second] {
            it.map_or_else(|how| ended.push(how), |core| serving.push(core));
        }
        // (whoever connected may have found the other one's socket)
        let begin = Instant::now();
        while ended.is_empty() {
            assert!(begin.elapsed() < Duration::from_secs(10), "after {n}: both go on");
            let at = serving.iter().position(|core| core.runs.as_ref().unwrap().is_finished());
            at.into_iter().for_each(|at| ended.push(serving.remove(at).ends()));
        }
        assert_eq!((serving.len(), ended.len()), (1, 1), "after {n}");
        let Some(Err(why)) = ended.pop() else { panic!("it is no failure") };
        assert!(why.contains("another core listens"), "{why}");
        Client::at(&home, true).hello(program(&token)).unwrap();
        // (whoever has its token is asked for a signature next, and nobody else gets as far)
        assert_eq!(Client::at(&home, true).hello(window(&home.window_token())).err(), Some(ErrorCode::NotDeckhand));
        drop(serving);
        assert_eq!(names(&home.place()), Vec::<String>::new());
    }
}

// ---- the program

/// The program as it is released, but for who its user is: the released one reads that from the system, and a core asks its user's login
/// shell for their environment. So it would run the shell of whoever runs this test, with all that is in their files. This user has a
/// folder of the test's, and a shell that says where it was asked and ends. (`played` is it, which ends by itself, too.)
struct Program(Child);
impl Program {
    fn with_log(home: &Home, log: Stdio) -> Self {
        let [its, shell] = ["home", "shell"].map(|name| home.root.path().join(name));
        if !shell.exists() {
            fs::create_dir(&its).unwrap();
            fs::write(&shell, "#!/bin/sh\npwd >> asked\n").unwrap();
            fs::set_permissions(&shell, fs::Permissions::from_mode(0o755)).unwrap();
        }
        let mut command = Command::new(std::env::current_exe().unwrap());
        let mut child = command.args(["--exact", "hello::played", "--nocapture"]).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(log).spawn().unwrap();
        writeln!(child.stdin.take().unwrap(), "{}", json!({ "is": "program", "run": home.run, "data": home.data, "home": its, "shell": shell })).unwrap();
        Self(child)
    }
    fn new(home: &Home) -> Self {
        Self::with_log(home, Stdio::piped())
    }
    fn serves(&mut self, home: &Home) {
        let begin = Instant::now();
        while sock::connect(&home.socket()).is_err() {
            assert!(begin.elapsed() < SOON, "it never listens");
            assert_eq!(self.0.try_wait().unwrap(), None);
            thread::sleep(Duration::from_millis(5));
        }
    }
}
impl Drop for Program {
    fn drop(&mut self) {
        let _ = self.0.kill();
        self.0.wait().unwrap();
    }
}

/// It ends with 3.
#[test]
#[ignore = "the same for long: it waits three seconds for the first one to end"]
fn a_second_program_ends_and_says_that_there_is_one() {
    let home = Home::new();
    let mut core = Program::new(&home);
    core.serves(&home);
    assert_eq!(Program::new(&home).0.wait().unwrap().code(), Some(3));
    assert!(core.0.try_wait().unwrap().is_none());
}

/// It keeps what it knows in its store, so whoever has a token and still runs comes back to the next one, also after it was killed.
#[test]
fn the_program_serves_and_goes_on_after_it_was_killed() {
    let home = Home::new();
    let token = Secret::new("a token of a test");
    // (nobody gives one as yet)
    fs::create_dir(places::data_v2(&home.data)).unwrap();
    let mut store = deckhand_serve::io::store::Store::of(&home.data);
    store.load().unwrap();
    let row = serde_json::to_string(&Token { caller: Caller::Script {}, gets: Gets::Nothing, tab: None, session: None, good: Good::While(vec![this_process()]) }).unwrap();
    store.commit(&[Change { table: "tokens", key: serde_json::to_string(&tokens::hash(&token)).unwrap(), row: Some(row) }], Lasts::Crash).unwrap();
    drop(store);

    let mut core = Program::new(&home);
    core.serves(&home);
    // (the shell of the user that it was given, in their own folder, and nobody else's)
    let (its, begin) = (home.root.path().join("home"), Instant::now());
    let asked = || fs::read_to_string(its.join("asked")).unwrap_or_default();
    while !asked().contains('\n') {
        assert!(begin.elapsed() < Duration::from_secs(5), "it never asks its user's shell");
        thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(asked().lines().next(), its.to_str());
    let of_window = home.window_token();
    let mut client = Client::at(&home, true);
    let first = client.hello(program(&token)).unwrap();
    client.is_there(1);
    assert_eq!((first.core.version.as_ref().map(Line::as_str), first.core.managed), (Some(env!("CARGO_PKG_VERSION")), false));
    assert_eq!(Client::at(&home, false).hello(window(&of_window)).err(), Some(ErrorCode::NotDeckhand), "this program isn't the window");

    drop(core);
    assert_eq!(client.hears(), None);
    assert!(home.socket().exists(), "nobody could take it away");
    let mut core = Program::new(&home);
    core.serves(&home);
    let next = Client::at(&home, true).hello(program(&token)).unwrap();
    assert_eq!((next.store_epoch, next.core.machine), (first.store_epoch, first.core.machine), "it is the same store");
    assert!(next.core.epoch > first.core.epoch && home.window_token() != of_window);
    assert_eq!(Client::at(&home, false).hello(window(&of_window)).err(), Some(ErrorCode::UnknownToken), "that was for the core before");
}

/// Whoever started it has stopped reading what it says of itself, and there is no room for another byte. It goes on, and says
/// later what is missing.
#[test]
fn a_log_that_nobody_reads_stops_nobody() {
    let terminal = pty::open(pty::Size { columns: 80, rows: 24, width: 0, height: 0 }).unwrap();
    for (name, (theirs, ours)) in [("a pipe", fd::pipe().unwrap()), ("a terminal", (terminal.ours, terminal.theirs))] {
        rustix::io::ioctl_fionbio(&ours, true).unwrap();
        // (Linux moves on what a terminal has, so there is room once more a little later)
        let (writes, mut is_full) = (|size: usize| rustix::io::write(&ours, &vec![b'.'; size]).is_ok(), 0);
        while is_full < 20 {
            if writes(4096) || writes(1) {
                is_full = 0;
            } else {
                is_full += 1;
                thread::sleep(Duration::from_millis(5));
            }
        }
        rustix::io::ioctl_fionbio(&ours, false).unwrap();

        let home = Home::new();
        let mut core = Program::with_log(&home, ours.into());
        core.serves(&home);
        let of_window = home.window_token();
        // Something that a core says of itself, and whoever comes next is answered.
        let is_refused = |sent: &[u8], why| {
            let begin = Instant::now();
            let mut bad = Client::at(&home, true);
            bad.write(sent);
            assert_eq!(bad.is_welcome().err(), Some(why), "{name}");
            assert_eq!(Client::at(&home, true).hello(window(&of_window)).err(), Some(ErrorCode::NotDeckhand), "{name}");
            assert!(begin.elapsed() < Duration::from_secs(2), "{name}: {:?}", begin.elapsed());
        };
        is_refused(&[0, 0, 0, 0, 7, 255, 255, 255, 255], ErrorCode::TooLarge);

        // Somebody reads again. The next thing to say is there, and before it how many are missing.
        let (mut theirs, mut text) = (fs::File::from(theirs), String::new());
        rustix::io::ioctl_fionbio(&theirs, true).unwrap();
        let mut reads = || {
            let mut into = [0; 4096];
            while let Ok(count) = theirs.read(&mut into) {
                text += str::from_utf8(&into[..count]).unwrap();
            }
            text.clone()
        };
        reads();
        is_refused(&[0, 0, 0, 0, 1, 8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0], ErrorCode::BadMessage);
        let begin = Instant::now();
        while !reads().lines().last().is_some_and(|line| line.contains("the link to process")) {
            assert!(begin.elapsed() < SOON, "{name}: {:?}", reads().trim_matches('.'));
            thread::sleep(Duration::from_millis(5));
        }
        // (the refused link, and that there is no session holder, which a slow machine hears more than once. That none is left out
        // of the count is proved in `io::logs`)
        let text = reads();
        let missing = text.lines().find_map(|line| line.strip_suffix(" lines are missing here, for nobody read them")?.rsplit(' ').next()?.parse().ok());
        assert!(missing.is_some_and(|count: u64| count >= 2), "{name}: {:?}", text.trim_matches('.'));
    }
}
