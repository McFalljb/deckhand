//! Pi's bridge over real Unix sockets with a stand-in client: hello, readiness (`Fact::Now`),
//! first-prompt dispatch, `CallWhat::{Prompt, Reload}`, older-link refusal, and restart persistence.
#![cfg(any(target_os = "macos", target_os = "linux"))]

use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    fs::{self, File},
    io::{ErrorKind, Read, Write},
    os::fd::AsFd,
    path::PathBuf,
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
        io::{BeganWith, Chance, Clock, Found, Guarded, Holder, Job, Lasts, LinkId, Log, MessageBus, Now, Peer, Process, ProcessId, Sent, Signed, Slot, Storage, Stored, Watch},
        tokens::{self, Gets, Good, Token},
    },
    model::{place::Place, rows::Change},
};
use deckhand_files::{credentials::Places, sqlite::rows::FAR, system::Trash};
use deckhand_holder_wire::Moment;
use deckhand_os::{places, poll, process, sock, wake::Waker};
use deckhand_protocol::{
    activity::ActivityState,
    agent::{AgentRef, Confinement, Fact, Integration, IntegrationAbility, NowFact, TurnBeganFact, TurnEnd, TurnEndedFact},
    caller::{AgentRole, Caller},
    command::{
        Command,
        agents::{AgentExtension, AgentReload, AgentReport, AgentSet, AgentStatus, AgentStatusReply, OneAgent},
        desk::Done,
    },
    error::{ErrorCode, Refusal},
    frame::{Channel, Frame},
    hello::{Client as Kind, ClientRun, Hello, IntegrationHello, Welcome, WindowHello, write_hello},
    id::{AgentId, ClientId, RequestId},
    limits::FRAME_BYTES_MAX,
    message::{Answer, Call, CallWhat, ClientMessage, CoreMessage, Final, FromCore, GivePrompt, Ping, Request, Said, ViewSubscribe, read_core, write},
    number::Count,
    text::{HarnessId, Line, Secret, Wall},
    version::PROTOCOL,
    view::{OneView, Replica, Selector, ViewName},
};
use deckhand_serve::{
    io::workers::Workers,
    link::{Around, ByteStream, Door, End, Links, Parts, serve, the_lock},
};
use serde_json::json;

/// Bounded timeout for synchronous wire handshakes and responses.
const SOON: Duration = Duration::from_secs(1);
static BEGIN: LazyLock<Instant> = LazyLock::new(Instant::now);
static RUNS: AtomicU64 = AtomicU64::new(100);

fn mono() -> Moment {
    Moment(BEGIN.elapsed().as_nanos() as u64)
}

type Rows = BTreeMap<(String, String), String>;

struct World {
    links: Links,
    workers: Workers,
    rows: Arc<Mutex<Rows>>,
    revision: u64,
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
impl Holder for World {
    fn tell_holder(&mut self, _: Vec<u8>) {}
    fn has_room(&self) -> bool {
        false
    }
}
impl Process for World {
    fn start(&mut self, slot: Slot, job: Box<dyn Job>) {
        self.workers.start(slot, job);
    }
    fn cancel(&mut self, slot: Slot) {
        self.workers.cancel(slot);
    }
    fn guards(&mut self, all: Vec<Guarded>) {
        self.workers.guards(all);
    }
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
    fn note(&mut self, _: &str) {}
    fn happened(&mut self, _: &[u8]) {}
}

struct Home {
    _root: tempfile::TempDir,
    home: PathBuf,
    run: PathBuf,
    data: PathBuf,
    rows: Arc<Mutex<Rows>>,
}

impl Home {
    fn new() -> Self {
        let root = tempfile::Builder::new().prefix("dhpi").tempdir().unwrap();
        let [home, run, data] = ["home", "run", "data"].map(|name| root.path().join(name));
        fs::create_dir(&home).unwrap();
        fs::create_dir(&data).unwrap();

        // Seed bundled Pi integration so production boot loads & validates against the real manifest.
        let integ = data.join("v2/integrations/pi");
        fs::create_dir_all(integ.join("extensions/deckhand")).unwrap();
        fs::create_dir_all(integ.join("extensions/voice-input")).unwrap();
        fs::write(
            integ.join("extensions.json"),
            r#"{"extensions":[{"name":"deckhand","required":true,"default":true,"does":"Core bridge"},{"name":"voice-input","required":false,"default":false,"does":"Voice input"}]}"#,
        )
        .unwrap();
        fs::write(integ.join("extensions/deckhand/index.ts"), "export default 1;").unwrap();
        fs::write(integ.join("extensions/voice-input/index.ts"), "export default 2;").unwrap();

        Self { _root: root, home, run, data, rows: Arc::default() }
    }

    fn place(&self) -> PathBuf {
        places::run_v2(&self.run)
    }
    fn socket(&self) -> PathBuf {
        self.place().join(places::CORE_SOCKET)
    }
    fn window_token(&self) -> Secret {
        Secret::new(fs::read_to_string(self.place().join(places::WINDOW_TOKEN)).unwrap())
    }

    fn seed_pi_agent(&self, agent: AgentId, first_prompt: Option<&str>) -> Secret {
        let mut rows = self.rows.lock().unwrap();
        let key = serde_json::to_string(&agent).unwrap();
        let origin = json!({ "by": { "User": { "role": "tab_agent" } }, "confinement": Confinement::None, "shell": true });
        rows.insert(("agent_origins".into(), key.clone()), origin.to_string());

        let agent_row = json!({
            "kept": {
                "who": { "agent": agent, "role": "tab_agent", "harness": "pi", "reporter": "link", "answers": false },
                "run": "now",
                "stretch": {},
                "turn": { "is": { "over": null }, "at": 0 },
                "quota": { "is": null, "at": 0 },
                "tasks": {}
            },
            "known": {
                "tab": "tab_1",
                "session": "ses_1",
                "placement": "host",
                "account": null,
                "folder": "/fake/work",
                "title": { "text": "Pi Tab", "by_user": false }
            },
            "program": { "runs": 1 },
            "muted": false,
            "taken_over": false,
            "whose": "the_users",
            "owes": false
        });
        rows.insert(("agents".into(), key.clone()), agent_row.to_string());

        let started_row = json!({
            "runs": {
                "child": 1,
                "harness": "pi",
                "began": 1000,
                "terminal": true,
                "program": {
                    "at": "/fake/bin/pi",
                    "is": { "dev": 1, "ino": 1, "born": 0 },
                    "version": { "major": 1, "minor": 4, "patch": 0 }
                },
                "folder": "/fake/work",
                "reported": false,
                "epoch": "dbc1b4c900ffe48d",
                "confinement": "none"
            }
        });
        rows.insert(("started".into(), key.clone()), started_row.to_string());

        let start_row = json!({
            "owner": { "Tab": "tab_1" },
            "how": { "Runs": { "pid": 1, "started": 1 } },
            "holder": [1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1],
            "epoch": "dbc1b4c900ffe48d",
            "boot": "pi-wire",
            "speaker": { "Agent": agent },
            "token": null
        });
        rows.insert(("starts".into(), "1".into()), start_row.to_string());

        let session_row = json!({
            "atlas": false,
            "works_in": { "folder": "/fake/work", "project": null, "alone": true },
            "layout": {
                "tabs": [{ "tab": "tab_1", "pane": "pane_1", "preview": false }],
                "main": [{ "pane": { "id": "pane_1" } }]
            },
            "shown": [{ "pane": "pane_1", "tab": "tab_1" }]
        });
        rows.insert(("sessions".into(), "\"ses_1\"".into()), session_row.to_string());

        let tab_row = json!({
            "session": "ses_1",
            "title": "Pi Tab",
            "child": 1,
            "kind": "agent",
            "agent": { "agent": agent }
        });
        rows.insert(("tabs".into(), "\"tab_1\"".into()), tab_row.to_string());

        if let Some(prompt) = first_prompt {
            rows.insert(("agents_first".into(), key), serde_json::to_string(prompt).unwrap());
        }

        let secret = Secret::new(format!("pi-wire-token-{}", rows.len()));
        let token = Token {
            caller: Caller::Agent { agent, role: AgentRole::TabAgent },
            gets: Gets::Nothing,
            tab: Some("tab_1".parse().unwrap()),
            session: Some("ses_1".parse().unwrap()),
            good: Good::While(vec![this_process()]),
        };
        rows.insert(("tokens".into(), serde_json::to_string(&tokens::hash(&secret)).unwrap()), serde_json::to_string(&token).unwrap());
        secret
    }

    fn start(&self) -> RunningCore {
        let (to, began) = mpsc::channel();
        let (ready_tx, ready_rx) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let is_over = stop.clone();
        let home_dir = self.home.clone();
        let run = self.run.clone();
        let data = self.data.clone();
        let rows = self.rows.clone();
        let socket_path = self.socket();

        let deadline = Instant::now() + SOON;
        let thread = thread::spawn(move || {
            let lock = the_lock(&data, Duration::from_millis(500))?.expect("lock free");
            serve(&run, lock, |links| {
                links.set_last_words(Duration::from_millis(500));
                to.send((links.door(), links.waker())).unwrap();
                let workers = Workers::new(Places { home: Some(home_dir.clone()), data: data.clone(), run: Some(run.clone()), ..Places::default() }, Trash::Folder(data.join("Trash")), links.waker());
                let ends = workers.clone();
                let mut ready = Some(ready_tx);
                let text = |s: &str| Line::new(s).unwrap();
                let home_place = Place::new(home_dir.to_str().unwrap()).unwrap();
                let data_place = Place::new(data.to_str().unwrap()).unwrap();
                let sock_place = Place::new(socket_path.to_str().unwrap()).unwrap();
                Ok(Parts {
                    io: Box::new(World { links: links.clone(), workers: workers.clone(), rows, revision: 0 }),
                    setup: Box::new(move |window| Setup {
                        home: home_place,
                        data: data_place,
                        home_said: None,
                        name: text("pi-wire"),
                        os: text("linux"),
                        arch: text("x86_64"),
                        version: None,
                        installed: None,
                        integrations: None,
                        failed_version: None,
                        is_tried: false,
                        gives_way: false,
                        temporary: vec![],
                        socket: sock_place,
                        boot: "pi-wire".into(),
                        managed: false,
                        runs_without_login: true,
                        window,
                        large_view: FRAME_BYTES_MAX as usize,
                        holder_needs: HOLDER_NEEDS,
                        began_with: BeganWith::default(),
                    }),
                    around: Around {
                        now: mono,
                        ended: Box::new(move || {
                            // `ended` is first called inside `live()`, AFTER `links.listen` and `window.token` publish.
                            if let Some(tx) = ready.take() {
                                let _ = tx.send(());
                            }
                            workers.take()
                        }),
                        is_told_to_end: Box::new(move || is_over.load(Ordering::SeqCst)),
                        gives_way: None,
                        holder: None,
                        machines: None,
                        edge: None,
                    },
                    last: Box::new(move |within| ends.end(within)),
                })
            })
        });

        let (door, waker) = began.recv_timeout(deadline.saturating_duration_since(Instant::now())).expect("core starts");
        // Deterministic event-driven readiness: unblocks the instant `live()` begins listening.
        ready_rx.recv_timeout(deadline.saturating_duration_since(Instant::now())).expect("core began listening");
        RunningCore { stop, door, waker, thread: Some(thread) }
    }
}

struct RunningCore {
    stop: Arc<AtomicBool>,
    door: Door,
    waker: Waker,
    thread: Option<JoinHandle<Result<End, String>>>,
}
impl RunningCore {
    fn stop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        self.waker.wake();
        if let Some(t) = self.thread.take() {
            let res = t.join().expect("core thread did not panic");
            assert!(res.is_ok(), "core ended with error: {res:?}");
        }
    }
}
impl Drop for RunningCore {
    fn drop(&mut self) {
        if !thread::panicking() {
            self.stop();
        } else {
            self.stop.store(true, Ordering::SeqCst);
            self.waker.wake();
            let _ = self.thread.take().map(JoinHandle::join);
        }
    }
}

struct WireClient {
    write: File,
    read: File,
    bytes: Vec<u8>,
    calls: VecDeque<Call>,
    seq: u64,
    ping_seq: u64,
    run: u64,
}
impl WireClient {
    fn connect(home: &Home) -> Self {
        let socket = sock::connect(&home.socket()).unwrap();
        let write: File = socket.try_clone().unwrap().into();
        let read: File = socket.into();
        for end in [&write, &read] {
            rustix::io::ioctl_fionbio(end, false).unwrap();
        }
        Self { write, read, bytes: vec![], calls: VecDeque::new(), seq: 0, ping_seq: 0, run: RUNS.fetch_add(1, Ordering::SeqCst) }
    }

    fn connect_window(core: &RunningCore) -> Self {
        let (here, there) = sock::pair().unwrap();
        let peer = Peer::Program { line: vec![this_process()], ours: Some(Signed { version: None }) };
        assert!(core.door.open(ByteStream::socket(here).unwrap(), peer), "door accepts window socket");
        let write: File = there.try_clone().unwrap().into();
        let read: File = there.into();
        for end in [&write, &read] {
            rustix::io::ioctl_fionbio(end, false).unwrap();
        }
        Self { write, read, bytes: vec![], calls: VecDeque::new(), seq: 0, ping_seq: 0, run: RUNS.fetch_add(1, Ordering::SeqCst) }
    }

    fn send_raw(&mut self, message: &[u8]) {
        let mut out = vec![];
        Frame::Message(message).write(&mut out);
        self.write.write_all(&out).unwrap();
    }

    fn say(&mut self, msg: &ClientMessage) {
        self.send_raw(&write(msg));
    }

    fn hello(&mut self, client: Kind) -> Welcome {
        let hello = Hello { protocol: PROTOCOL, client, version: Some(Line::new("1.4.0").unwrap()), run: Some(ClientRun { id: ClientId(self.run), received: Count::default() }) };
        self.send_raw(&write_hello(&hello));
        match self.recv_until(Instant::now() + SOON).expect("welcome message") {
            CoreMessage::Welcome(w) => w,
            other => panic!("expected Welcome, got {other:?}"),
        }
    }

    fn recv_until(&mut self, deadline: Instant) -> Option<CoreMessage> {
        loop {
            if Instant::now() >= deadline {
                return None;
            }
            if let Some((frame, count)) = Frame::split(&self.bytes, FRAME_BYTES_MAX).unwrap() {
                let bytes = match frame {
                    Frame::Message(m) => m.to_vec(),
                    other => panic!("unexpected frame: {other:?}"),
                };
                self.bytes.drain(..count);
                if let Ok(FromCore::Message(msg)) = read_core(&bytes) {
                    return Some(msg);
                }
                continue;
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return None;
            }
            let want = [poll::Want { name: (), fd: self.read.as_fd(), read: true, write: false }];
            if poll::wait(&want, Some(left)).unwrap().is_empty() {
                return None;
            }
            let mut buf = [0; 16 << 10];
            match self.read.read(&mut buf) {
                Ok(0) => return None,
                Ok(n) => self.bytes.extend_from_slice(&buf[..n]),
                Err(e) if e.kind() == ErrorKind::ConnectionReset => return None,
                Err(e) => panic!("read failed: {e}"),
            }
        }
    }

    /// Deterministic FIFO round-trip barrier: sends `Ping` and waits for `Pong`, asserting that
    /// ZERO `CoreMessage::Call` frames arrived ahead of `Pong`.
    fn assert_no_call_before_pong(&mut self) {
        assert!(self.calls.is_empty(), "unexpected buffered call before Ping: {:?}", self.calls);
        self.ping_seq += 1;
        let n = Count::new(self.ping_seq).unwrap();
        self.say(&ClientMessage::Ping(Ping { n }));
        let deadline = Instant::now() + SOON;
        loop {
            match self.recv_until(deadline).expect("pong response") {
                CoreMessage::Pong(p) if p.n == n => return,
                CoreMessage::Call(call) => panic!("unexpected Call arrived before readiness: {call:?}"),
                _ => {}
            }
        }
    }

    /// Subscribes to `ViewName::Settings` and blocks until Pi's bundled extension appears in the view
    /// (deterministic event-driven wait for `LoadPi` completion, zero sleeps).
    fn wait_for_pi_extension_loaded(&mut self, ext_name: &str) {
        self.say(&ClientMessage::ViewSubscribe(ViewSubscribe { views: vec![Selector::View(OneView { view: ViewName::Settings })] }));
        let mut replica = Replica::default();
        let deadline = Instant::now() + SOON;
        loop {
            let msg = self.recv_until(deadline).expect("Settings view update with loaded Pi extension");
            match msg {
                CoreMessage::ViewFull(full) => replica.full(full),
                CoreMessage::ViewDelta(delta) => replica.delta(delta).unwrap(),
                _ => continue,
            }
            if replica.views().settings.as_ref().is_some_and(|s| s.extensions.iter().any(|e| e.extension.as_str() == ext_name)) {
                return;
            }
        }
    }

    fn ask(&mut self, welcome: &Welcome, command: impl Into<Command>) -> RequestId {
        self.seq += 1;
        let id = RequestId { epoch: welcome.store_epoch, client: self.run, seq: self.seq.into() };
        self.say(&ClientMessage::Command(Request { id, command: command.into() }));
        id
    }

    fn wait_final(&mut self, id: RequestId) -> Final {
        let deadline = Instant::now() + SOON;
        loop {
            match self.recv_until(deadline).expect("response for request") {
                CoreMessage::Result(r) if r.id == id => match r.result {
                    Said::Final(f) => return f.answer,
                    Said::Pending(_) => {}
                    other => panic!("unexpected said: {other:?}"),
                },
                CoreMessage::Finished(f) if f.id == id => return f.answer,
                CoreMessage::Call(call) => self.calls.push_back(call),
                _ => {}
            }
        }
    }

    fn recv_call(&mut self) -> Call {
        if let Some(call) = self.calls.pop_front() {
            return call;
        }
        let deadline = Instant::now() + SOON;
        loop {
            if let CoreMessage::Call(call) = self.recv_until(deadline).expect("expected CoreMessage::Call") {
                return call;
            }
        }
    }

    fn answer_call(&mut self, call: Count, answer: Final) {
        self.say(&ClientMessage::Answer(Answer { call, answer }));
    }
}

fn this_process() -> ProcessId {
    let me = rustix::process::getpid();
    ProcessId { pid: me.as_raw_nonzero().get() as u32, started: process::born(me).unwrap() }
}

fn pi_integration(abilities: Vec<IntegrationAbility>) -> Integration {
    Integration { harness: HarnessId::new("pi").unwrap(), version: Line::new("1.4.0").unwrap(), tools: vec![], abilities, failed: None }
}

#[test]
fn pi_wire_readiness_first_prompt_and_turn_lifecycle() {
    let home = Home::new();
    let agent: AgentId = "agt_1".parse().unwrap();
    let token = home.seed_pi_agent(agent, Some("Build the site."));
    let core = home.start();

    let mut window = WireClient::connect_window(&core);
    let pong = CoreMessage::Pong(deckhand_protocol::message::Pong { n: Count::default() });
    Frame::Message(&write(&pong)).write(&mut window.bytes);
    assert!(window.recv_until(Instant::now()).is_none(), "even buffered frames respect the deadline");
    assert_eq!(window.recv_until(Instant::now() + SOON), Some(pong));
    let win_welcome = window.hello(Kind::Window(WindowHello { token: home.window_token() }));

    let mut bridge = WireClient::connect(&home);
    let bridge_welcome = bridge.hello(Kind::Integration(IntegrationHello {
        token,
        integration: pi_integration(vec![IntegrationAbility::Prompt, IntegrationAbility::Interrupt, IntegrationAbility::Reload, IntegrationAbility::Rename]),
    }));

    // Link alone is NOT readiness: deterministic FIFO barrier proves no prompt leaves before `Fact::Now`.
    let st_pre = window.ask(&win_welcome, AgentStatus { agent: AgentRef::Agent(agent), tail: None });
    assert!(matches!(window.wait_final(st_pre), Final::Ok(_)));
    bridge.assert_no_call_before_pong();

    // Report `Fact::Now(turn: false)` -> core immediately dispatches the held first prompt over the real socket.
    let report_id = bridge.ask(
        &bridge_welcome,
        AgentReport { facts: vec![Fact::Now(NowFact { turn: false, running: vec![], dialogs: vec![] })], conversation: None, began: None, delivery_digest: None, takes_news: None },
    );
    assert!(matches!(bridge.wait_final(report_id), Final::Ok(_)));

    let call = bridge.recv_call();
    match call.what {
        CallWhat::Prompt(GivePrompt { delivery, ref text, .. }) => {
            assert_eq!(delivery.get(), 1);
            assert_eq!(text.as_str(), "Build the site.");
        }
        other => panic!("expected Prompt call, got {other:?}"),
    }
    bridge.answer_call(call.call, Final::ok::<AgentExtension>(&Done {}));

    // Report `TurnBegan` -> window observes `Working`; report `TurnEnded` -> window observes `Idle`.
    let began_id = bridge.ask(&bridge_welcome, AgentReport { facts: vec![Fact::TurnBegan(TurnBeganFact { prompt: None })], conversation: None, began: None, delivery_digest: None, takes_news: None });
    assert!(matches!(bridge.wait_final(began_id), Final::Ok(_)));

    let st_id = window.ask(&win_welcome, AgentStatus { agent: AgentRef::Agent(agent), tail: None });
    let reply: AgentStatusReply = window.wait_final(st_id).read::<AgentStatus>().unwrap();
    assert!(matches!(reply.agent.activity, ActivityState::Working(_)));

    let end_id = bridge.ask(
        &bridge_welcome,
        AgentReport {
            facts: vec![Fact::TurnEnded(TurnEndedFact { how: Some(TurnEnd::Finished), message: None, result: None })],
            conversation: None,
            began: None,
            delivery_digest: None,
            takes_news: None,
        },
    );
    assert!(matches!(bridge.wait_final(end_id), Final::Ok(_)));

    let st_id2 = window.ask(&win_welcome, AgentStatus { agent: AgentRef::Agent(agent), tail: None });
    let reply2: AgentStatusReply = window.wait_final(st_id2).read::<AgentStatus>().unwrap();
    assert!(matches!(reply2.agent.activity, ActivityState::Idle(_)));
}

#[test]
fn pi_wire_reload_call_and_older_link_refused() {
    let home = Home::new();
    let agent: AgentId = "agt_1".parse().unwrap();
    let token = home.seed_pi_agent(agent, None);
    let core = home.start();

    let mut window = WireClient::connect_window(&core);
    let win_welcome = window.hello(Kind::Window(WindowHello { token: home.window_token() }));

    let mut bridge1 = WireClient::connect(&home);
    let b1_welcome = bridge1.hello(Kind::Integration(IntegrationHello { token: token.clone(), integration: pi_integration(vec![IntegrationAbility::Prompt, IntegrationAbility::Reload]) }));
    let r1 = bridge1
        .ask(&b1_welcome, AgentReport { facts: vec![Fact::Now(NowFact { turn: false, running: vec![], dialogs: vec![] })], conversation: None, began: None, delivery_digest: None, takes_news: None });
    assert!(matches!(bridge1.wait_final(r1), Final::Ok(_)));

    // Window asks for `AgentReload` -> bridge1 receives `CallWhat::Reload` over the socket and answers Ok.
    let reload_id = window.ask(&win_welcome, AgentReload { which: AgentSet::One(OneAgent { agent: AgentRef::Agent(agent) }) });
    match window.wait_final(reload_id) {
        Final::Ok(_) => {}
        other => panic!("expected AgentReload Ok, got {other:?}"),
    }
    let call = bridge1.recv_call();
    assert!(matches!(call.what, CallWhat::Reload(_)));
    bridge1.answer_call(call.call, Final::ok::<AgentExtension>(&Done {}));

    // Newer bridge connects and sends `Fact::Now` -> older bridge1 reporting is refused with `not_now`.
    let mut bridge2 = WireClient::connect(&home);
    let b2_welcome = bridge2.hello(Kind::Integration(IntegrationHello { token, integration: pi_integration(vec![IntegrationAbility::Prompt, IntegrationAbility::Reload]) }));
    let r2 = bridge2
        .ask(&b2_welcome, AgentReport { facts: vec![Fact::Now(NowFact { turn: false, running: vec![], dialogs: vec![] })], conversation: None, began: None, delivery_digest: None, takes_news: None });
    assert!(matches!(bridge2.wait_final(r2), Final::Ok(_)));

    let stale = bridge1.ask(&b1_welcome, AgentReport { facts: vec![Fact::TurnBegan(TurnBeganFact { prompt: None })], conversation: None, began: None, delivery_digest: None, takes_news: None });
    match bridge1.wait_final(stale) {
        Final::Refused(r) => assert_eq!(r.refusal.code(), ErrorCode::NotNow),
        other => panic!("expected NotNow for older link, got {other:?}"),
    }
}

#[test]
fn pi_wire_extension_choice_persists_across_core_restart() {
    let home = Home::new();
    let agent: AgentId = "agt_1".parse().unwrap();
    let token = home.seed_pi_agent(agent, None);

    {
        let mut core = home.start();
        let mut window = WireClient::connect_window(&core);
        let win_welcome = window.hello(Kind::Window(WindowHello { token: home.window_token() }));
        window.wait_for_pi_extension_loaded("voice-input");

        let req = window.ask(&win_welcome, AgentExtension { harness: HarnessId::new("pi").unwrap(), extension: Line::new("voice-input").unwrap(), on: true });
        assert!(matches!(window.wait_final(req), Final::Ok(_)));

        // Unknown extension is refused against the real loaded manifest.
        let bad = window.ask(&win_welcome, AgentExtension { harness: HarnessId::new("pi").unwrap(), extension: Line::new("not-in-manifest").unwrap(), on: true });
        match window.wait_final(bad) {
            Final::Refused(r) => assert_eq!(r.refusal.code(), ErrorCode::BadArguments),
            other => panic!("expected BadArguments for unknown extension, got {other:?}"),
        }

        // Non-user agent caller is refused with `UserOnly`.
        let mut bridge = WireClient::connect(&home);
        let b_welcome = bridge.hello(Kind::Integration(IntegrationHello { token, integration: pi_integration(vec![IntegrationAbility::Prompt]) }));
        let denied = bridge.ask(&b_welcome, AgentExtension { harness: HarnessId::new("pi").unwrap(), extension: Line::new("voice-input").unwrap(), on: false });
        match bridge.wait_final(denied) {
            Final::Refused(r) => assert_eq!(r.refusal.code(), ErrorCode::UserOnly),
            other => panic!("expected UserOnly for agent caller, got {other:?}"),
        }
        core.stop();
    }

    // Core restarts from persisted `Home::rows` and retains `pi_extensions`.
    {
        let _core = home.start();
        let rows = home.rows.lock().unwrap();
        assert_eq!(rows.get(&("pi_extensions".into(), "\"voice-input\"".into())).map(String::as_str), Some("true"));
    }
}
