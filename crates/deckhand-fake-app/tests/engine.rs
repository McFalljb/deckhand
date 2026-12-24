//! The engine as a program of its own, against a core that this test plays: a real socket, and the protocol's own hello
//! and welcome. Where it has to draw, it draws on [`Paper`], so nothing here needs a screen.

use std::{
    env, fs,
    io::{BufRead, BufReader, ErrorKind, Read, Write},
    os::unix::{
        net::{UnixListener, UnixStream},
        process::ExitStatusExt,
    },
    process::{Child, Command, ExitStatus, Stdio},
    sync::{Arc, Mutex},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use deckhand_fake_app::{LINE_BYTES_MAX, Open, Screen, Size, Stats, Thing, run};
use deckhand_protocol::{
    caller::{AgentRole, Caller},
    error::{ErrorCode, Refusal},
    hello::{Client, CoreInfo, FirstMessage, Refused, Welcome, read_hello},
    id::{AgentId, MachineId, StoreEpoch, TabId},
    message::{AppDoor, CoreMessage, write},
    text::{Line, Secret},
    version::PROTOCOL,
};
use serde_json::{Value, json};

const TOKEN: &str = "the token of this start";
const KEY: &str = "0f1e2d3c4b5a69788796a5b4c3d2e1f00f1e2d3c4b5a69788796a5b4c3d2e1f0";
const TAB: u64 = 9;
const SOON: Duration = Duration::from_secs(20);
/// No link of a test is used for longer. An engine that never answers still sends its events, so that waiting for the next line
/// would never end.
const LONGEST: Duration = Duration::from_secs(60);

// ---- a screen of paper

/// It writes down what is drawn on it, and has a surface only every other time.
struct Paper {
    began: Instant,
    asked: u32,
    has: bool,
}

const PAPER: Size = Size { width: 800, height: 600, scale: 2.0 };

fn paper(door: &AppDoor, tab: u64, key: [u8; 32]) -> Result<Box<dyn Screen>, String> {
    if door.service.as_str() == "gone" {
        return Err("nobody has that name".into());
    }
    println!("paper: for tab {tab} with key {}", key.iter().map(|byte| format!("{byte:02x}")).collect::<String>());
    Ok(Box::new(Paper { began: Instant::now(), asked: 0, has: false }))
}

impl Screen for Paper {
    fn acquire(&mut self) -> Option<Size> {
        assert!(!self.has, "it draws on one before it asks for the next");
        self.asked += 1;
        self.has = self.asked.is_multiple_of(2);
        self.has.then_some(PAPER)
    }
    fn draw(&mut self, picture: &[Thing], seq: u64, tick: u64) {
        assert!(std::mem::take(&mut self.has), "it draws on nothing");
        let Thing { x, y, .. } = picture.last().unwrap();
        println!("paper: {}", json!({ "seq": seq, "tick": tick, "us": self.began.elapsed().as_micros() as u64, "square": [x, y] }));
    }
    fn stats(&self) -> Stats {
        Stats::default()
    }
    fn gone(&self) -> bool {
        false
    }
    fn hang(&mut self) {
        println!("paper: hangs, too");
    }
}

/// Not a test, but the program that others here start: this one again, as an engine that draws on paper.
#[test]
fn the_engine_on_paper() {
    let Ok(flags) = env::var("ON_PAPER") else { return };
    let flags: Vec<String> = flags.split_whitespace().map(String::from).collect();
    let at_most = env::var("AT_MOST_MS").unwrap().parse().unwrap();
    run(&flags, Some(paper as Open), Duration::from_millis(at_most))
}

// ---- the core

struct Core {
    dir: tempfile::TempDir,
    door: UnixListener,
}

/// A program that runs. Dropped, it is ended. (If the test is killed, its socket closes, and that ends it.)
struct Engine {
    child: Child,
    said: Arc<Mutex<Vec<String>>>,
    outputs: Vec<JoinHandle<()>>,
}

impl Drop for Engine {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Core {
    fn new() -> Self {
        // (a socket's path has to be short)
        let dir = tempfile::Builder::new().prefix("dhf").tempdir_in("/tmp").unwrap();
        let door = UnixListener::bind(dir.path().join("s")).unwrap();
        door.set_nonblocking(true).unwrap();
        Self { dir, door }
    }

    fn start(&self, mut program: Command) -> Engine {
        program.env("DECKHAND_SOCKET", self.dir.path().join("s")).env("DECKHAND_TOKEN", TOKEN);
        self.start_as_it_is(program)
    }
    fn start_as_it_is(&self, mut program: Command) -> Engine {
        let mut child = program.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
        let said = Arc::new(Mutex::new(vec![]));
        let outputs: [Box<dyn Read + Send>; 2] = [Box::new(child.stdout.take().unwrap()), Box::new(child.stderr.take().unwrap())];
        let outputs = outputs.map(|output| {
            let said = said.clone();
            thread::spawn(move || BufReader::new(output).lines().map_while(Result::ok).for_each(|line| said.lock().unwrap().push(line)))
        });
        Engine { child, said, outputs: outputs.into() }
    }

    /// The next one that connects, and has said hello as it should.
    fn greeted(&self) -> Link {
        let mut socket = soon("it connects", || match self.door.accept() {
            Ok((socket, _)) => Some(socket),
            Err(error) if error.kind() == ErrorKind::WouldBlock => None,
            Err(error) => panic!("{error}"),
        });
        socket.set_nonblocking(false).unwrap();
        socket.set_read_timeout(Some(SOON)).unwrap();
        // (a byte at a time: what comes behind the hello would be lost in another reader's buffer)
        let mut hello = vec![];
        while hello.last() != Some(&b'\n') {
            let mut byte = [0];
            socket.read_exact(&mut byte).unwrap();
            hello.extend(byte);
        }
        let FirstMessage::Hello { hello, .. } = read_hello(hello.trim_ascii_end()) else { panic!("{}", String::from_utf8_lossy(&hello)) };
        let Client::App(app) = hello.client else { panic!("{:?}", hello.client) };
        assert_eq!((app.token.reveal(), hello.protocol), (TOKEN, PROTOCOL));
        Link { lines: BufReader::new(socket.try_clone().unwrap()), socket, calls: 0, end: Instant::now() + LONGEST }
    }

    /// An engine that draws on paper, let in.
    fn plays(&self, flags: &str) -> (Engine, Link) {
        let engine = self.start(on_paper(flags));
        let mut link = self.greeted();
        link.send(&welcome());
        (engine, link)
    }
}

/// The program itself.
fn program(flags: &str) -> Command {
    let mut program = Command::new(env!("CARGO_BIN_EXE_deckhand-fake-app"));
    program.args(flags.split_whitespace()).env_clear();
    program
}

fn on_paper(flags: &str) -> Command {
    let mut program = Command::new(env::current_exe().unwrap());
    program.args(["--exact", "the_engine_on_paper", "--nocapture"]).env_clear().env("ON_PAPER", flags).env("AT_MOST_MS", "60000");
    program
}

fn soon<T>(what: &str, mut ask: impl FnMut() -> Option<T>) -> T {
    let end = Instant::now() + SOON;
    loop {
        if let Some(it) = ask() {
            return it;
        }
        assert!(Instant::now() < end, "never: {what}");
        thread::sleep(Duration::from_millis(2));
    }
}

fn message(message: CoreMessage) -> String {
    String::from_utf8(write(&message)).unwrap()
}

fn door() -> AppDoor {
    AppDoor { service: Line::new("dev.deckhand.frames.812").unwrap(), key: Secret::new(KEY), device: 77.into(), fps: 120, scale: 2.0 }
}

fn welcome_for(caller: Caller, door: Option<AppDoor>) -> String {
    let machine = MachineId([1; 8]);
    let core = CoreInfo {
        machine,
        name: Line::new("desk").unwrap(),
        epoch: "1".parse().unwrap(),
        os: Line::new("linux").unwrap(),
        arch: Line::new("x86_64").unwrap(),
        managed: true,
        version: None,
        runs_without_login: None,
    };
    message(CoreMessage::Welcome(Welcome { protocol: PROTOCOL.speaks, core, store_epoch: StoreEpoch(3), caller, commands: vec![], answers_from: None, door }))
}

fn welcome() -> String {
    welcome_for(Caller::App { tab: TabId::here(TAB) }, Some(door()))
}

struct Link {
    socket: UnixStream,
    lines: BufReader<UnixStream>,
    calls: u32,
    end: Instant,
}

impl Link {
    fn write(&mut self, bytes: &[u8]) {
        self.socket.write_all(bytes).unwrap();
    }
    fn send(&mut self, line: &str) {
        self.write(format!("{line}\n").as_bytes());
    }

    /// The next line, which has to be whole and JSON. None: the engine has closed.
    fn next(&mut self) -> Option<Value> {
        assert!(Instant::now() < self.end, "what the test waits for never comes");
        let mut line = String::new();
        match self.lines.read_line(&mut line) {
            Ok(0) => None,
            Err(error) if error.kind() == ErrorKind::ConnectionReset => None,
            Err(error) => panic!("{error}"),
            Ok(_) => Some(serde_json::from_str(line.strip_suffix('\n').expect("a whole line")).unwrap_or_else(|why| panic!("{why}: {line}"))),
        }
    }
    fn event(&mut self, name: &str) -> Value {
        loop {
            let line = self.next().expect("an event");
            if line["event"] == name {
                return line;
            }
        }
    }

    fn ask(&mut self, method: &str, params: &str) -> String {
        self.calls += 1;
        let id = format!("c{}", self.calls);
        self.send(&format!(r#"{{"id":"{id}","v":1,"type":"{method}"{params}}}"#));
        id
    }
    /// The answer to `id`, whatever events come before it.
    fn answer(&mut self, id: &str) -> Value {
        loop {
            let line = self.next().expect("an answer");
            if line["type"] == "result" {
                assert_eq!((line["id"].as_str(), line["v"].as_u64()), (Some(id), Some(1)), "answers come in order");
                return line["result"].clone();
            }
            assert_eq!((line["type"].as_str(), line.get("id")), (Some("event"), None));
        }
    }
    fn call(&mut self, method: &str, params: &str) -> Value {
        let id = self.ask(method, params);
        self.answer(&id)
    }
    fn tick(&mut self) -> u64 {
        self.call("game.get", r#","path":"tick""#)["data"]["value"].as_u64().unwrap()
    }
}

impl Engine {
    fn said(&self) -> Vec<String> {
        self.said.lock().unwrap().clone()
    }
    fn has_said(&self, what: &str) -> bool {
        self.said().iter().any(|line| line.contains(what))
    }
    fn says(&self, what: &str) {
        soon(&format!("it says {what:?}; it said {:#?}", self.said()), || self.has_said(what).then_some(()));
    }
    /// What it has drawn.
    fn drawn(&self) -> Vec<Value> {
        self.said().iter().filter_map(|line| line.strip_prefix("paper: {")).map(|rest| serde_json::from_str(&format!("{{{rest}")).unwrap()).collect()
    }
    fn draws(&self, pictures: usize) -> Vec<Value> {
        soon(&format!("{pictures} pictures; it said {:#?}", self.said()), || Some(self.drawn()).filter(|drawn| drawn.len() >= pictures))
    }
    /// How it ended. All that it said is there then.
    fn ends(&mut self) -> ExitStatus {
        let status = soon("its end", || self.child.try_wait().unwrap());
        self.outputs.drain(..).for_each(|output| output.join().unwrap());
        status
    }
    /// It has ended with this code, and said why.
    fn ended(&mut self, code: i32, why: &str) {
        assert_eq!(self.ends().code(), Some(code), "{:#?}", self.said());
        assert!(self.has_said(why), "{why}: {:#?}", self.said());
    }
    fn quits(&mut self, link: &mut Link) {
        assert_eq!(link.call("tab.quit", ""), json!({ "ok": true, "data": {} }));
        self.ended(0, "quit requested");
    }
    fn runs(&mut self) -> bool {
        self.child.try_wait().unwrap().is_none()
    }
}

// ---- the hello

#[test]
fn it_says_who_it_is_and_keeps_its_secrets() {
    let core = Core::new();
    for start in [program("--no-frames"), on_paper("")] {
        let mut engine = core.start(start);
        let mut link = core.greeted();
        link.send(&welcome());
        engine.says("hello ok: tab 9, service dev.deckhand.frames.812, device 77, display fps 120 scale 2.00");
        engine.quits(&mut link);
        let paper = |line: &&String| !line.starts_with("paper: ");
        assert!(!engine.said().iter().filter(paper).any(|line| line.contains(TOKEN) || line.contains(&KEY[..8])), "{:#?}", engine.said());
    }
}

#[test]
fn a_call_in_the_same_piece_as_the_welcome_is_answered() {
    let core = Core::new();
    let calls = |ids: [&str; 3]| ids.map(|id| format!("{{\"id\":\"{id}\",\"v\":1,\"type\":\"tab.ping\"}}\n"));
    // all at once, and cut within the third call
    for cut in [None, Some(7)] {
        let _engine = core.start(program("--no-frames"));
        let mut link = core.greeted();
        let [first, second, third] = calls(["a", "b", "c"]);
        let (now, later) = third.split_at(cut.unwrap_or(third.len()));
        link.write(format!("{}\n{first}{second}{now}", welcome()).as_bytes());
        assert_eq!((link.answer("a"), link.answer("b")), (json!({ "ok": true, "data": {} }), json!({ "ok": true, "data": {} })));
        link.write(later.as_bytes());
        link.answer("c");
    }
}

#[test]
fn a_line_in_pieces_is_one_line() {
    let core = Core::new();
    let engine = core.start(program("--no-frames"));
    let mut link = core.greeted();
    for piece in welcome().as_bytes().chunks(50) {
        link.write(piece);
        thread::sleep(Duration::from_millis(1));
    }
    link.write(b"\n");
    let input = r#"{"v":1,"type":"input","event":"char","text":"é"}"#;
    for byte in format!("{input}\n{{\"id\":\"c1\",\"v\":1,\"type\":\"tab.ping\"}}\n").as_bytes().chunks(1) {
        link.write(byte);
    }
    link.answer("c1");
    engine.says(&format!("input: {input}"));
}

#[test]
fn nothing_comes_before_the_welcome() {
    let core = Core::new();
    let refused = message(CoreMessage::Refused(Refused { protocol: PROTOCOL, refusal: Refusal::new(ErrorCode::UnknownToken, "This token was used already.") }));
    let agent = Caller::Agent { agent: AgentId::here(4), role: AgentRole::TabAgent };
    let early = "a line before the hello reply";
    let too_long = "x".repeat(LINE_BYTES_MAX as usize + 1);
    let cases = [
        (r#"{"id":"1","v":1,"type":"tab.visible","visible":true}"#, early),
        (r#"{"v":1,"type":"input","event":"focus","focused":true}"#, early),
        (r#"{"type":"pong","n":1}"#, early),
        // v1's
        (r#"{"id":"1","v":1,"type":"result","result":{"ok":true,"data":{"tab_id":9}}}"#, early),
        ("", early),
        (&refused, "hello refused: This token was used already. (unknown_token)"),
        (&welcome_for(agent, Some(door())), "somebody else than the program of a tab"),
        (&too_long, "the hello reply is too long"),
    ];
    for (line, why) in cases {
        let mut engine = core.start(program("--no-frames"));
        let mut link = core.greeted();
        // (it may be gone before all of it is written)
        let _ = link.socket.write_all(format!("{line}\n{}\n{{\"id\":\"c1\",\"v\":1,\"type\":\"tab.ping\"}}\n", welcome()).as_bytes());
        engine.ended(1, why);
        assert_eq!(link.next(), None, "{line:.80}: it answers nothing");
        assert!(!engine.has_said("hello ok"));
    }
    let mut engine = core.start(program("--no-frames"));
    drop(core.greeted());
    engine.ended(1, "no hello reply");
}

#[test]
fn what_it_needs_to_start() {
    let core = Core::new();
    for (name, value) in [("DECKHAND_SOCKET", core.dir.path().join("s")), ("DECKHAND_TOKEN", TOKEN.into())] {
        let mut only = program("--no-frames");
        only.env(name, value);
        core.start_as_it_is(only).ended(2, "needs DECKHAND_SOCKET and DECKHAND_TOKEN");
    }
    let wrong = [
        ("--fps", "--fps N (1-1000) or --fps display"),
        ("--fps 0", "--fps N"),
        ("--fps 1001", "--fps N"),
        ("--crash-after", "--crash-after N"),
        ("--hang-after 0", "--hang-after N"),
        ("--freeze-after -1", "--freeze-after N"),
        ("--exit 256", "--exit N"),
        ("--slow-ms x", "--slow-ms N"),
        ("--once", "--once FILE"),
        ("--no-frame", "unknown flag --no-frame"),
    ];
    for (flags, why) in wrong {
        core.start(program(flags)).ended(2, why);
    }
    #[cfg(not(target_os = "macos"))]
    core.start(program("")).ended(2, "it draws on surfaces of macOS, and this one can't: start it with --no-frames");
    assert_eq!(core.door.accept().unwrap_err().kind(), ErrorKind::WouldBlock, "none of them has connected");
}

// ---- what it answers

#[test]
fn it_answers_as_an_engine_does() {
    let core = Core::new();
    let mut engine = core.start(program("--no-frames"));
    let mut link = core.greeted();
    link.send(&welcome());
    let ok = |data: Value| json!({ "ok": true, "data": data });
    let described = json!({
        "name": "fake",
        "methods": [{ "name": "game.get", "params": { "path": "square|tick" } }, { "name": "game.set", "params": { "path": "square", "value": "{x, y} or null" } }],
        "events": ["tab.log", "tab.boxes"],
    });
    let square = |x: i64, y: i64, moving: bool| ok(json!({ "value": { "x": x, "y": y, "w": 40, "h": 40, "moving": moving } }));
    let no_path = |path: &str| json!({ "ok": false, "error": "no such path", "code": "no_path", "path": path, "at": "game" });
    let cases = [
        ("tab.describe", "", ok(described)),
        ("tab.ping", "", ok(json!({}))),
        ("game.get", r#","path":"display""#, ok(json!({ "value": { "fps": 120, "scale": 2.0, "pace": 60 } }))),
        ("tab.display", r#","fps":50.0,"scale":1.5"#, ok(json!({}))),
        ("game.get", r#","path":"display""#, ok(json!({ "value": { "fps": 50, "scale": 1.5, "pace": 60 } }))),
        ("tab.visible", r#","visible":false"#, ok(json!({}))),
        ("game.set", r#","path":"square","value":{"x":100,"y":60.9}"#, square(100, 60, false)),
        ("game.get", r#","path":"square""#, square(100, 60, false)),
        ("game.set", r#","path":"square","value":null"#, square(100, 60, true)),
        ("game.set", r#","path":"nope","value":1"#, json!({ "ok": false, "error": "no such path", "code": "no_path", "path": "nope" })),
        ("game.get", r#","path":"a \"b\"\u0001""#, no_path("a \"b\"\u{1}")),
        ("game.get", "", no_path("")),
        ("no.such.method", "", json!({ "ok": false, "error": "not supported by the fake app", "code": "not_supported", "method": "no.such.method" })),
    ];
    for (method, params, want) in cases {
        assert_eq!(link.call(method, params), want, "{method} {params}");
    }
    for said in ["display: fps 50, scale 1.50", "visible: false", r#"game.set square: {"x":100,"y":60,"w":40,"h":40,"moving":false}"#] {
        engine.says(said);
    }
    // whatever comes without an id waits for no answer; what is no JSON is noted, and the next line is read
    let input = r#"{"v":1,"type":"input","source":"agent", "event":"key","action":"down","key":"w","x":1e-20}"#;
    for line in [input, r#"{"v":1,"type":"tab.visible","visible":true}"#, r#"{"v":1,"type":"later"}"#, "{", r#"{"id":"twice","id":"twice","type":"tab.ping"}"#] {
        link.send(line);
    }
    link.call("tab.ping", "");
    // ids come back as they were
    link.send(r#"{"id":17,"v":1,"type":"tab.ping"}"#);
    while link.next().unwrap()["id"] != 17 {}
    engine.quits(&mut link);
    assert!(engine.said().contains(&format!("input: {input}")), "as it came");
    assert_eq!(engine.said().iter().filter(|line| line.contains("a line that isn't JSON")).count(), 2);
}

#[test]
fn it_quits_when_it_is_asked_to_and_says_yes_first() {
    let core = Core::new();
    for start in [program("--no-frames"), on_paper("--fps 1000")] {
        let mut engine = core.start(start);
        let mut link = core.greeted();
        link.send(&welcome());
        engine.quits(&mut link);
    }
}

/// The longest line that the core can send, and one byte more.
#[test]
fn a_line_too_long_ends_it() {
    let core = Core::new();
    let mut engine = core.start(program("--no-frames"));
    let mut link = core.greeted();
    link.send(&welcome());
    let line = |bytes: u32| {
        let around = r#"{"id":"c1","v":1,"type":"game.get","path":""}"#.len();
        format!(r#"{{"id":"c1","v":1,"type":"game.get","path":"{}"}}"#, "x".repeat(bytes as usize - around))
    };
    link.send(&line(LINE_BYTES_MAX));
    assert_eq!(link.answer("c1")["code"], "no_path");
    assert!(engine.runs());
    let _ = link.socket.write_all(line(LINE_BYTES_MAX + 1).as_bytes());
    engine.ended(1, "a line of more than");
    while let Some(line) = link.next() {
        assert_eq!(line["event"], "tab.log", "it answers nothing more");
    }
}

/// Events come from one thread and answers from another, as fast as they can.
#[test]
fn no_line_is_within_another() {
    let core = Core::new();
    let (_engine, mut link) = core.plays("--fps 1000");
    let long = format!(r#","path":"{}""#, "p".repeat(50_000));
    let mut boxes = 0;
    for _ in 0..200 {
        let id = link.ask("game.get", &long);
        loop {
            let line = link.next().expect("a line");
            if line["type"] == "result" {
                assert_eq!((line["id"].as_str(), line["result"]["path"].as_str().map(str::len)), (Some(&*id), Some(50_000)));
                break;
            }
            boxes += u32::from(line["event"] == "tab.boxes");
        }
    }
    assert!(boxes > 0);
}

// ---- what it draws

#[test]
fn its_boxes_are_what_it_draws() {
    let core = Core::new();
    let (engine, mut link) = core.plays("--fps 200");
    let drawn = engine.draws(3);
    let rect = |x: i64, y: i64, w: i64, h: i64| json!({ "x": x, "y": y, "w": w, "h": h });
    // (800 px at scale 2 are 400 wide: it goes from 20 up to 360 and begins again)
    let place = |tick: u64| 20 + (tick as i64 * 2) % 340;
    for picture in &drawn {
        let x = place(picture["tick"].as_u64().unwrap());
        assert_eq!(picture["square"], json!([x, 40]));
        let want = json!({ "v": 1, "type": "event", "event": "tab.boxes", "boxes": [
            { "id": "e:2:1", "label": "wall", "rect": rect(20, 120, 200, 20) },
            { "id": "e:3:1", "label": "coin", "rect": rect(300, 200, 16, 16) },
            { "id": "e:1:1", "label": "square", "rect": rect(x, 40, 40, 40) },
        ] });
        assert_eq!(link.event("tab.boxes"), want);
    }
    // where it was put it stays, and what doesn't change isn't told again
    link.call("game.set", r#","path":"square","value":{"x":100,"y":60}"#);
    let before = engine.drawn().len();
    let last = |drawn: Vec<Value>| drawn.last().unwrap()["square"].clone();
    assert_eq!(last(engine.draws(before + 10)), json!([100, 60]));
    let mut told = 0;
    loop {
        let line = link.next().unwrap();
        match line["event"].as_str().unwrap() {
            "tab.log" => break assert_eq!((line["level"].as_str(), line["text"].as_str().map(|text| text.starts_with("tick "))), (Some("info"), Some(true))),
            "tab.boxes" if line["boxes"][2]["rect"] == rect(100, 60, 40, 40) => told += 1,
            _ => {}
        }
    }
    assert!(told <= 1, "{told} times");
    engine.says("no slot");
}

#[test]
fn a_hidden_one_draws_nothing_and_goes_on_ticking() {
    let core = Core::new();
    let (engine, mut link) = core.plays("--fps 500");
    engine.draws(2);
    link.call("tab.visible", r#","visible":false"#);
    let tick = link.tick();
    while link.tick() < tick + 50 {}
    link.call("tab.visible", r#","visible":true"#);
    engine.says("visible: true");
    let said = engine.said();
    let hidden = said.iter().skip_while(|line| *line != "visible: false").take_while(|line| *line != "visible: true");
    // (the one that it was at already, and the first one after)
    assert!(hidden.filter(|line| line.starts_with("paper: ")).count() <= 2, "{said:#?}");
    engine.draws(engine.drawn().len() + 2);
}

#[test]
fn its_pace_is_its_own_or_the_displays() {
    let core = Core::new();
    let pace = |link: &mut Link| link.call("game.get", r#","path":"display""#)["data"]["value"]["pace"].clone();
    for (flags, at_first, later) in [("", 60, 60), ("--fps 25", 25, 25), ("--fps display", 120, 50)] {
        let (engine, mut link) = core.plays(flags);
        assert_eq!(pace(&mut link), at_first, "{flags}");
        link.call("tab.display", r#","fps":50,"scale":2"#);
        assert_eq!(pace(&mut link), later, "{flags}");
        // a turn can be late, and none is early
        let drawn = engine.draws(5);
        let of = |field: &str| drawn[4][field].as_u64().unwrap() - drawn[0][field].as_u64().unwrap();
        assert!(of("us") + 1000 >= (of("tick") - 1) * 1_000_000 / at_first, "{flags}: {drawn:?}");
    }
    let (engine, _link) = core.plays("--fps 1000 --slow-ms 40");
    let drawn = engine.draws(4);
    assert!(drawn[3]["us"].as_u64().unwrap() - drawn[0]["us"].as_u64().unwrap() >= 3 * 40_000, "{drawn:?}");
}

#[test]
fn it_draws_for_its_tab_with_its_key_or_not_at_all() {
    let core = Core::new();
    let (engine, _link) = core.plays("");
    engine.says(&format!("paper: for tab 9 with key {KEY}"));
    let (engine, _link) = core.plays("--bad-key");
    engine.says(&format!("paper: for tab 9 with key f0{}", &KEY[2..]));

    let (mut engine, mut link) = core.plays("--no-frames --hang-after 1 --crash-after 1");
    let tick = link.tick();
    while link.tick() < tick + 5 {}
    engine.quits(&mut link);
    assert!(!engine.has_said("paper:"), "it answers and ticks, and has no pictures to count");

    let let_in = |door: Option<AppDoor>| {
        let engine = core.start(on_paper(""));
        let mut link = core.greeted();
        link.send(&welcome_for(Caller::App { tab: TabId::here(TAB) }, door));
        (engine, link)
    };
    let (engine, mut link) = let_in(None);
    link.call("tab.ping", "");
    engine.says("hello ok: tab 9, no door: it can't draw");
    let (mut engine, _link) = let_in(Some(AppDoor { service: Line::new("gone").unwrap(), ..door() }));
    engine.ended(1, "fake-app: frames: nobody has that name");
    for wrong in ["", "0f", &KEY[1..], &format!("{KEY}00"), &KEY.replace('0', "g")] {
        let (mut engine, _link) = let_in(Some(AppDoor { key: Secret::new(wrong), ..door() }));
        engine.ended(1, "bad key in the hello reply");
    }
}

// ---- how it fails

#[test]
fn frozen_it_draws_no_more_and_still_answers() {
    let core = Core::new();
    let (mut engine, mut link) = core.plays("--fps 500 --freeze-after 3");
    engine.draws(3);
    let tick = link.tick();
    while link.tick() < tick + 50 {}
    engine.quits(&mut link);
    let drawn = engine.drawn();
    assert_eq!(drawn.len(), 3);
    assert!(drawn[2]["tick"].as_u64().unwrap() >= 6, "pictures are counted, not turns: {drawn:?}");
}

/// It reads nothing, not even what it waits for already, or that the core has gone: only its own time ends it.
#[test]
fn hung_it_reads_nothing_until_its_time_is_over() {
    let core = Core::new();
    let mut start = on_paper("--fps 500 --hang-after 3");
    start.env("AT_MOST_MS", "5000");
    let mut engine = core.start(start);
    let mut link = core.greeted();
    link.send(&welcome());
    engine.says("hanging after 3 frames");
    assert!(engine.has_said("paper: hangs, too") && engine.drawn().len() == 3);
    link.ask("tab.ping", "");
    link.ask("tab.quit", "");
    link.socket.set_read_timeout(Some(Duration::from_millis(300))).unwrap();
    let mut rest = String::new();
    let waited = link.lines.read_to_string(&mut rest).map_err(|error| error.kind());
    assert!(matches!(waited, Err(ErrorKind::WouldBlock | ErrorKind::TimedOut)) && !rest.contains("result"), "{waited:?} {rest}");
    drop(link);
    thread::sleep(Duration::from_millis(200));
    assert!(engine.runs() && !engine.has_said("socket closed"));
    engine.ended(1, "it has run for as long as it may");
}

#[test]
fn it_crashes_after_so_many_pictures() {
    let core = Core::new();
    let (mut engine, _link) = core.plays("--fps 500 --crash-after 3");
    assert_eq!(engine.ends().signal(), Some(libc::SIGABRT));
    assert!(engine.has_said("crashing after 3 frames"));
    assert_eq!(engine.drawn().len(), 3);
    assert!(engine.drawn()[2]["tick"].as_u64().unwrap() >= 6, "not turns");
}

#[test]
fn it_exits_after_the_hello_and_before_it_draws() {
    let core = Core::new();
    let mut engine = core.start(on_paper("--exit 75"));
    let mut link = core.greeted();
    thread::sleep(Duration::from_millis(50));
    assert!(engine.runs(), "it isn't let in yet");
    link.send(&welcome());
    engine.ended(75, "exiting with 75");
    let said = engine.said();
    let at = |what: &str| said.iter().position(|line| line.contains(what));
    assert!(at("hello ok") < at("exiting with 75") && at("paper:").is_none(), "{said:#?}");
}

#[test]
fn once_is_once_however_many_try() {
    let core = Core::new();
    let file = core.dir.path().join("once");
    let flags = format!("--exit 75 --once {}", file.display());
    let mut all: Vec<Engine> = (0..6).map(|_| core.start(on_paper(&flags))).collect();
    let mut links: Vec<Link> = all.iter().map(|_| core.greeted()).collect();
    links.iter_mut().for_each(|link| link.send(&welcome()));
    all.iter().for_each(|engine| engine.says("hello ok"));
    let exited = soon("one exits and the others draw", || {
        let exited = all.iter_mut().filter_map(|engine| engine.child.try_wait().unwrap()).collect::<Vec<_>>();
        (exited.len() + all.iter().filter(|engine| engine.has_said("paper: {")).count() == all.len()).then_some(exited)
    });
    assert_eq!(exited.iter().map(|status| status.code()).collect::<Vec<_>>(), [Some(75)]);

    // (whoever looks first and makes the file then sees nothing at the end of such a link, and makes one)
    fs::remove_file(&file).unwrap();
    std::os::unix::fs::symlink("nowhere", &file).unwrap();
    let (engine, mut link) = core.plays(&flags);
    engine.draws(1);
    link.call("tab.ping", "");

    // for each of the three, and with the file there from the start none of them happens
    for fault in ["--crash-after 1", "--hang-after 1", "--exit 1"] {
        let (engine, mut link) = core.plays(&format!("--fps 500 {fault} --once {}", file.display()));
        engine.draws(3);
        link.call("tab.ping", "");
        // and the first time it does
        fs::remove_file(&file).unwrap();
        let (engine, _link) = core.plays(&format!("--fps 500 {fault} --once {}", file.display()));
        engine.says(match fault {
            "--crash-after 1" => "crashing after",
            "--hang-after 1" => "hanging after",
            _ => "exiting with",
        });
        assert!(file.exists());
    }
    // a freeze isn't one of them, and without one there is nothing to make a file for
    fs::remove_file(&file).unwrap();
    let (engine, mut link) = core.plays(&format!("--fps 500 --freeze-after 1 --once {}", file.display()));
    engine.draws(1);
    link.call("tab.ping", "");
    assert!(!file.exists());
    // where the file can't be made nobody could tell the second time from the first
    for fault in ["--crash-after 1", "--hang-after 1", "--exit 75"] {
        let (mut engine, _link) = core.plays(&format!("{fault} --once {}/no/such/folder", core.dir.path().display()));
        engine.ended(1, "/no/such/folder can't be made");
        assert!(!engine.has_said("paper:"));
    }
}

// ---- its end

#[test]
fn it_ends_when_the_core_is_gone() {
    let core = Core::new();
    for start in [program("--no-frames"), on_paper("--fps 1000"), on_paper("--freeze-after 1")] {
        let mut engine = core.start(start);
        let mut link = core.greeted();
        link.send(&welcome());
        link.call("tab.ping", "");
        // (a line without its end is none)
        link.write(br#"{"v":1,"type":"input""#);
        drop(link);
        engine.ended(0, "socket closed: exiting");
        assert!(!engine.has_said("input"));
    }
}

/// A core that reads nothing any more: a line that waits too long ends it, and it doesn't wait for ever.
#[test]
fn it_doesnt_wait_for_a_core_that_doesnt_read() {
    let core = Core::new();
    let (mut engine, mut link) = core.plays("--fps 1000");
    link.socket.set_write_timeout(Some(Duration::from_millis(100))).unwrap();
    let call = format!("{{\"id\":\"c1\",\"v\":1,\"type\":\"game.get\",\"path\":\"{}\"}}\n", "p".repeat(100_000));
    while link.socket.write_all(call.as_bytes()).is_ok() {}
    engine.ended(1, "the core reads nothing: exiting");
}
