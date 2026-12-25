//! The engine as a program of its own, against a core that this test plays: a real socket, and the answers that the core
//! gives an app. Where it has to draw, it draws on [`Paper`], so nothing here needs a screen.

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

use deckhand_fake_app::{Open, Screen, Size, Stats, Thing, Welcome, run, say};
use deckhand_protocol::{
    bridge::{self, AppHello},
    error::{ErrorCode, Refusal},
    hello::{FirstMessage, read_hello},
    limits::APP_LINE_BYTES_MAX,
    message::AppDoor,
    text::{Line, Secret},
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
    /// When its window goes.
    goes: Option<Duration>,
}

const PAPER: Size = Size { width: 800, height: 600, scale: 2.0 };

fn paper(welcome: &Welcome, key: [u8; 32]) -> Result<Box<dyn Screen>, String> {
    if welcome.service == "gone" {
        return Err("nobody has that name".into());
    }
    say(format_args!("paper: at {} for tab {} with key {}", welcome.service, welcome.tab, key.iter().map(|byte| format!("{byte:02x}")).collect::<String>()));
    let goes = env::var("GOES_AFTER_MS").ok().map(|ms| Duration::from_millis(ms.parse().unwrap()));
    Ok(Box::new(Paper { began: Instant::now(), asked: 0, has: false, goes }))
}

impl Screen for Paper {
    fn acquire(&mut self) -> Option<Size> {
        assert!(!self.has, "it draws on one before it asks for the next");
        self.asked += 1;
        self.has = self.asked.is_multiple_of(2);
        self.has.then_some(PAPER)
    }
    fn draw(&mut self, picture: &[Thing], seq: u64, tick: u64, slow: Duration) {
        assert!(std::mem::take(&mut self.has), "it draws on nothing");
        assert!(!self.gone(), "it draws for a window that has gone");
        let Thing { x, y, .. } = picture.last().unwrap();
        say(format_args!("paper: {}", json!({ "seq": seq, "tick": tick, "us": self.began.elapsed().as_micros() as u64, "square": [x, y] })));
        thread::sleep(slow);
    }
    fn stats(&self) -> Stats {
        Stats::default()
    }
    fn gone(&self) -> bool {
        self.goes.is_some_and(|after| self.began.elapsed() >= after)
    }
    fn hang(&mut self) {
        say("paper: hangs, too");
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

    fn start(&self, program: Command) -> Engine {
        self.start_as_it_is(self.of_a_tab(program))
    }
    fn of_a_tab(&self, mut program: Command) -> Command {
        program.env("DECKHAND_SOCKET", self.dir.path().join("s")).env("DECKHAND_TOKEN", TOKEN);
        program
    }
    fn start_as_it_is(&self, program: Command) -> Engine {
        let mut engine = self.start_unread(program);
        let outputs: [Box<dyn Read + Send>; 2] = [Box::new(engine.child.stdout.take().unwrap()), Box::new(engine.child.stderr.take().unwrap())];
        engine.outputs.extend(outputs.map(|output| {
            let said = engine.said.clone();
            thread::spawn(move || BufReader::new(output).lines().map_while(Result::ok).for_each(|line| said.lock().unwrap().push(line)))
        }));
        engine
    }
    /// Nobody reads what it says.
    fn start_unread(&self, mut program: Command) -> Engine {
        let child = program.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
        Engine { child, said: Arc::default(), outputs: vec![] }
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
        let hello = hello.trim_ascii_end();
        let said = AppHello { token: Secret::new(TOKEN), app: Some(Line::new("fake").unwrap()) };
        assert!(matches!(read_hello(hello), FirstMessage::App { id, hello: Ok(it) } if id == "1" && it == said), "{}", String::from_utf8_lossy(hello));
        let hello = serde_json::from_slice(hello).unwrap();
        Link { hello, lines: BufReader::new(socket.try_clone().unwrap()), socket, calls: 0, events: vec![], end: Instant::now() + LONGEST }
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

fn door() -> AppDoor {
    AppDoor { service: Line::new("dev.deckhand.frames.812").unwrap(), key: Secret::new(KEY), device: 77.into(), fps: 120, scale: 2.0 }
}

fn welcome() -> String {
    String::from_utf8(bridge::welcome("1", TAB, &Secret::new(TOKEN), &door())).unwrap()
}
/// The same with something else in its `data`.
fn welcome_but(change: impl FnOnce(&mut Value)) -> String {
    let mut welcome: Value = serde_json::from_str(&welcome()).unwrap();
    change(&mut welcome["result"]["data"]);
    welcome.to_string()
}

struct Link {
    hello: Value,
    socket: UnixStream,
    lines: BufReader<UnixStream>,
    calls: u32,
    /// Those that came while an answer was awaited, too.
    events: Vec<Value>,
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
            assert_eq!((line["type"].as_str(), line["v"].as_u64(), line.get("id")), (Some("event"), Some(1), None));
            self.events.push(line);
        }
    }
    fn call(&mut self, method: &str, params: &str) -> Value {
        let id = self.ask(method, params);
        self.answer(&id)
    }
    fn tick(&mut self) -> u64 {
        self.call("game.get", r#","path":"tick""#)["data"]["value"].as_u64().unwrap()
    }
    /// Until it has turned so many times more. Whatever began before is over then.
    fn turns(&mut self, turns: u64) {
        let tick = self.tick();
        while self.tick() < tick + turns {}
    }
}

/// How many bytes a socket takes, without a line's end among them, until nobody has read any for a while.
fn takes(mut socket: &UnixStream) -> usize {
    socket.set_nonblocking(true).unwrap();
    let (mut taken, mut last) = (0, Instant::now());
    while last.elapsed() < Duration::from_millis(300) {
        match socket.write(&[b'x'; 1024]) {
            Ok(bytes) => (taken, last) = (taken + bytes, Instant::now()),
            Err(error) => assert_eq!(error.kind(), ErrorKind::WouldBlock),
        }
        assert!(taken < 64 << 20, "it reads all that comes");
    }
    socket.set_nonblocking(false).unwrap();
    taken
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
    /// What it has drawn, each picture under its own number, and no two in one turn.
    fn drawn(&self) -> Vec<Value> {
        let drawn: Vec<Value> = self.said().iter().filter_map(|line| line.strip_prefix("paper: {")).map(|rest| serde_json::from_str(&format!("{{{rest}")).unwrap()).collect();
        assert!(drawn.iter().zip(1..).all(|(picture, n)| picture["seq"] == n), "{drawn:?}");
        assert!(drawn.windows(2).all(|two| two[0]["tick"].as_u64() < two[1]["tick"].as_u64()), "{drawn:?}");
        drawn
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
        // (as an engine's document has it: this very line has let it in at v1's core)
        assert_eq!(link.hello, json!({ "id": "1", "v": 1, "type": "hello", "token": TOKEN, "app": "fake", "pid": engine.child.id() }));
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
    let refused = String::from_utf8(bridge::refused("1", &Refusal::new(ErrorCode::UnknownToken, "This token was used already."))).unwrap();
    let early = "a line before the hello reply";
    let too_long = "x".repeat(APP_LINE_BYTES_MAX as usize + 1);
    let cases = [
        (r#"{"id":"1","v":1,"type":"tab.visible","visible":true}"#, early),
        (r#"{"v":1,"type":"input","event":"focus","focused":true}"#, early),
        (r#"{"id":"2","v":1,"type":"result","result":{"ok":true,"data":{"tab_id":9}}}"#, early),
        (r#"{"id":"1","v":2,"type":"result","result":{"ok":true,"data":{"tab_id":9}}}"#, "unsupported protocol version 2"),
        (r#"{"type":"refused","protocol":{"speaks":2,"accepts":2}}"#, "a reply that can't be read"),
        ("", early),
        (r#"{"id":"1","v":1,"type":"result","result":{"ok":true}}"#, "the hello reply says nothing"),
        (&welcome_but(|data| data["tab_id"] = Value::Null), "names no tab"),
        (&refused, "hello refused: This token was used already. (unknown_token)"),
        // (v1's core)
        (r#"{"id":"1","v":1,"type":"result","result":{"ok":false,"error":"unknown token"}}"#, "hello refused: unknown token (no code)"),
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
        ("--hang-after 1.5", "--hang-after N"),
        ("--freeze-after three", "--freeze-after N"),
        ("--exit x", "--exit N"),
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
    // whatever comes without an id waits for no answer
    let input = r#"{"v":1,"type":"input","source":"agent", "event":"key","action":"down","key":"w","x":1e-20}"#;
    for line in [input, r#"{"v":1,"type":"tab.visible","visible":true}"#, r#"{"v":1,"type":"later"}"#] {
        link.send(line);
    }
    link.call("tab.ping", "");
    engine.quits(&mut link);
    assert!(engine.said().contains(&format!("input: {input}")), "as it came");
}

/// What a line has to have is never guessed. Everything else in it is for the method, and one that doesn't know it says so.
#[test]
fn it_answers_what_is_of_the_protocol_and_only_that() {
    let core = Core::new();
    let mut engine = core.start(program("--no-frames"));
    let mut link = core.greeted();
    link.send(&welcome());
    let broken = [
        r#"{"id":"a","type":"tab.ping"}"#,
        r#"{"id":"a","v":3,"type":"tab.ping"}"#,
        r#"{"id":"a","v":"1","type":"tab.ping"}"#,
        r#"{"id":"a","v":2,"type":"tab.quit"}"#,
        r#"{"id":17,"v":1,"type":"tab.ping"}"#,
        r#"{"id":null,"v":1,"type":"tab.ping"}"#,
        r#"{"id":"a","v":1}"#,
        r#"{"id":"a","v":1,"type":"tab.ping","type":"tab.quit"}"#,
        r#"{"id":"a","id":"a","v":1,"type":"tab.ping"}"#,
        r#"["a",1,"tab.ping"]"#,
        "{",
    ];
    broken.iter().for_each(|line| link.send(line));
    // (answers come in order, so none of those had one)
    link.call("tab.ping", r#","n":1e400,"big":123456789012345678901234567890"#);
    let not_here = json!({ "ok": false, "error": "not supported by the fake app", "code": "not_supported", "method": "not.here" });
    assert_eq!(link.call("not.here", r#","n":1e400,"deep":{"n":[-1e999]}"#), not_here);
    link.send(r#"{ "type": "tab.ping", "v": 1.0, "id": "\"\u00e9\\ \t" }"#);
    link.answer("\"é\\ \t");
    engine.quits(&mut link);
    assert_eq!(engine.said().iter().filter(|line| line.contains("a line that isn't of the protocol")).count(), broken.len());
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
        let around = r#"{"id":"c1","v":1,"type":"tab.ping","x":""}"#.len();
        format!(r#"{{"id":"c1","v":1,"type":"tab.ping","x":"{}"}}"#, "x".repeat(bytes as usize - around))
    };
    link.send(&line(APP_LINE_BYTES_MAX));
    assert_eq!(link.answer("c1")["ok"], true);
    assert!(engine.runs());
    let _ = link.socket.write_all(line(APP_LINE_BYTES_MAX + 1).as_bytes());
    engine.ended(1, "a line of more than");
    assert_eq!(link.next(), None, "it answers nothing more");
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

/// Whoever has its boxes has them as they were drawn: each change once, and in its order. That includes what is told while an
/// answer is awaited.
#[test]
fn its_boxes_are_what_it_draws() {
    let core = Core::new();
    let (engine, mut link) = core.plays("--fps 200");
    engine.draws(3);
    for value in [r#"{"x":100,"y":60}"#, r#"{"x":100,"y":60}"#, r#"{"x":-5,"y":61}"#, "null", r#"{"x":100,"y":60}"#] {
        link.call("game.set", &format!(r#","path":"square","value":{value}"#));
        engine.draws(engine.drawn().len() + 5);
    }
    link.call("tab.visible", r#","visible":false"#);
    link.turns(2);
    let mut drawn: Vec<Value> = engine.drawn().iter().map(|picture| picture["square"].clone()).collect();
    assert!(drawn.windows(4).any(|four| four.iter().all(|place| *place == json!([100, 60]))));
    // (800 px at scale 2 are 400 wide: it goes from 20 up to 360 and begins again)
    let first = &engine.drawn()[0];
    assert_eq!(first["square"], json!([20 + (first["tick"].as_i64().unwrap() * 2) % 340, 40]));
    drawn.dedup();
    let rect = |x: i64, y: i64, w: i64, h: i64| json!({ "x": x, "y": y, "w": w, "h": h });
    let as_told = |square: &Value| {
        json!({ "v": 1, "type": "event", "event": "tab.boxes", "boxes": [
            { "id": "e:2:1", "label": "wall", "rect": rect(20, 120, 200, 20) },
            { "id": "e:3:1", "label": "coin", "rect": rect(300, 200, 16, 16) },
            { "id": "e:1:1", "label": "square", "rect": rect(square[0].as_i64().unwrap(), square[1].as_i64().unwrap(), 40, 40) },
        ] })
    };
    let told: Vec<_> = link.events.iter().filter(|event| event["event"] == "tab.boxes").cloned().collect();
    assert_eq!(told, drawn.iter().map(as_told).collect::<Vec<_>>());
    engine.says("no slot");
    // (it says so first, and tells the core after that)
    let log = loop {
        if let Some(log) = link.events.iter().find(|event| event["event"] == "tab.log") {
            break log.clone();
        }
        link.call("tab.ping", "");
    };
    assert_eq!((log["level"].as_str(), log["text"].as_str().map(|text| text.starts_with("tick "))), (Some("info"), Some(true)));
}

#[test]
fn a_hidden_one_draws_nothing_and_goes_on_ticking() {
    let core = Core::new();
    let (engine, mut link) = core.plays("--fps 500");
    engine.draws(2);
    link.call("tab.visible", r#","visible":false"#);
    link.turns(50);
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
    for (flags, at_first, later) in [("", 60, 60), ("--fps 25", 25, 25), ("--fps display", 120, 20)] {
        let (engine, mut link) = core.plays(flags);
        assert_eq!(pace(&mut link), at_first, "{flags}");
        engine.draws(2);
        link.call("tab.display", r#","fps":20,"scale":2"#);
        assert_eq!(pace(&mut link), later, "{flags}");
        // (the one that it is at already may still be early)
        let before = engine.drawn().len() + 1;
        let drawn = engine.draws(before + 5);
        // a turn can be late, and none is early
        let of = |field: &str| drawn[before + 4][field].as_u64().unwrap() - drawn[before][field].as_u64().unwrap();
        assert!(of("us") + 1000 >= (of("tick") - 1) * 1_000_000 / later, "{flags}: {drawn:?}");
    }
}

#[test]
fn it_draws_for_its_tab_with_its_key_or_not_at_all() {
    let core = Core::new();
    let (engine, _link) = core.plays("");
    engine.says(&format!("paper: at dev.deckhand.frames.812 for tab 9 with key {KEY}"));
    let (engine, _link) = core.plays("--bad-key");
    engine.says(&format!("for tab 9 with key f0{}", &KEY[2..]));

    let let_in = |welcome: String| {
        let engine = core.start(on_paper(""));
        let mut link = core.greeted();
        link.send(&welcome);
        (engine, link)
    };
    // (v1's core leaves them out when its window has none)
    let (mut engine, mut link) = let_in(welcome_but(|data| _ = data.as_object_mut().unwrap().remove("frames")));
    link.call("tab.ping", "");
    engine.quits(&mut link);
    assert!(engine.has_said("hello ok: tab 9, service , device 0, display fps 120 scale 2.00") && !engine.has_said("paper:"));
    let (mut engine, _link) = let_in(welcome_but(|data| data["frames"]["service"] = "gone".into()));
    engine.ended(1, "fake-app: frames: nobody has that name");
    for wrong in ["", "0f", &KEY[1..], &format!("{KEY}00"), &KEY.replace('0', "g")] {
        let (mut engine, _link) = let_in(welcome_but(|data| data["frames"]["key"] = wrong.into()));
        engine.ended(1, "bad key in the hello reply");
    }
}

/// It draws first and waits then, as v1's did: so once the window has gone, whatever it waited for, it begins nothing.
#[test]
fn nothing_is_drawn_for_a_window_that_has_gone() {
    let core = Core::new();
    for flags in ["--fps 60", "--slow-ms 2000"] {
        let mut start = on_paper(flags);
        start.env("GOES_AFTER_MS", "1000");
        let mut engine = core.start(start);
        let mut link = core.greeted();
        link.send(&welcome());
        engine.ended(0, "Deckhand is gone: exiting");
        assert!(!engine.drawn().is_empty(), "{:#?}", engine.said());
    }
}

/// It has no pictures to count and no time that goes by, so nothing of all that happens.
#[test]
fn without_frames_it_only_answers() {
    let core = Core::new();
    let file = core.dir.path().join("once");
    let (mut engine, mut link) = core.plays(&format!("--no-frames --hang-after 1 --crash-after 1 --once {}", file.display()));
    link.call("tab.ping", "");
    // (longer than it would take to tell of itself)
    thread::sleep(Duration::from_millis(1200));
    assert_eq!((link.tick(), link.events.len()), (0, 0));
    engine.quits(&mut link);
    assert!(!engine.has_said("paper:") && !engine.has_said("stats:") && !file.exists(), "{:#?}", engine.said());
}

// ---- how it fails

#[test]
fn frozen_it_draws_no_more_and_still_answers() {
    let core = Core::new();
    let (mut engine, mut link) = core.plays("--fps 500 --freeze-after 3");
    engine.draws(3);
    link.turns(50);
    engine.quits(&mut link);
    let drawn = engine.drawn();
    assert_eq!(drawn.len(), 3);
    assert!(drawn[2]["tick"].as_u64().unwrap() >= 6, "pictures are counted, not turns: {drawn:?}");
}

/// What each means when it is left out, 0, 1 and large. They are v1's, and 0 switches a fault off.
#[test]
fn a_flag_means_what_it_meant_in_v1() {
    #[derive(Debug, Clone, Copy, PartialEq)]
    enum Then {
        /// It draws and answers for as long as anyone looks.
        GoesOn,
        Exits(i32),
        Crashes,
        Hangs,
        /// So many pictures and no more, and it answers.
        Draws(usize),
        NoFlag,
    }
    use Then::*;
    let large = i64::MAX;
    let core = Core::new();
    let table = [
        ("--crash-after", [GoesOn, Crashes, GoesOn]),
        ("--hang-after", [GoesOn, Hangs, GoesOn]),
        ("--freeze-after", [GoesOn, Draws(1), GoesOn]),
        ("--slow-ms", [GoesOn, GoesOn, Draws(1)]),
        // (of a code the system keeps 8 bits)
        ("--exit", [GoesOn, Exits(1), Exits(255)]),
        ("--fps", [NoFlag, GoesOn, NoFlag]),
    ];
    let cases = table.iter().flat_map(|(flag, then)| [0, 1, large].into_iter().zip(then).map(move |(n, then)| (format!("{flag} {n}"), *then)));
    for (flags, then) in cases.chain([(String::new(), GoesOn)]) {
        let mut engine = core.start(on_paper(&format!("{flags}{}", if flags.contains("--fps") { "" } else { " --fps 500" })));
        if then == NoFlag {
            engine.ended(2, "--fps N (1-1000) or --fps display");
            continue;
        }
        let mut link = core.greeted();
        link.send(&welcome());
        match then {
            Exits(code) => engine.ended(code, "exiting with"),
            Crashes => assert_eq!(engine.ends().signal(), Some(libc::SIGABRT), "{flags}"),
            Hangs => engine.says("hanging after 1 frames"),
            // (at one a second)
            GoesOn => drop(engine.draws(if flags == "--fps 1" { 1 } else { 5 })),
            Draws(pictures) => {
                engine.draws(pictures);
                thread::sleep(Duration::from_millis(100));
                assert_eq!(engine.drawn().len(), pictures, "{flags}");
            }
            NoFlag => unreachable!(),
        }
        if matches!(then, GoesOn | Draws(_)) {
            link.call("tab.ping", "");
            assert!(engine.runs(), "{flags}: {:#?}", engine.said());
        }
    }
}

/// Not a byte more is read, whether it is the end of a line or not: whoever sends soon can't, as with anyone who reads nothing.
/// It doesn't answer what it had read already, or see that the core has gone: only its own time ends it.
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
    let (nobody, _reads) = UnixStream::pair().unwrap();
    for line in [r#"{"id":"c1","v":1,"type":"tab.ping"}"#, r#"{"id":"c2","v":1,"type":"tab.quit"}"#] {
        (&nobody).write_all(format!("{line}\n").as_bytes()).unwrap();
    }
    assert_eq!(takes(&link.socket), takes(&nobody));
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
        assert!(!engine.has_said("paper: {"));
    }
}

// ---- its end

/// Nobody reads its output, and there is more of it than a pipe holds. It goes on, and each way out is one all the same.
#[test]
fn output_that_nobody_reads_holds_nothing_up() {
    #[derive(Debug, PartialEq)]
    enum Way {
        TheCoreGoes,
        ItsTimeIsOver,
        ItQuits,
        ItCrashes,
    }
    use Way::*;
    let core = Core::new();
    for way in [TheCoreGoes, ItsTimeIsOver, ItQuits, ItCrashes] {
        let mut start = core.of_a_tab(on_paper(if way == ItCrashes { "--fps 500 --crash-after 100" } else { "--fps 500" }));
        if way == ItsTimeIsOver {
            start.env("AT_MOST_MS", "2000");
        }
        let mut engine = core.start_unread(start);
        let mut link = core.greeted();
        link.send(&welcome());
        link.send(&format!(r#"{{"v":1,"type":"input","event":"char","text":"{}"}}"#, "x".repeat(200_000)));
        link.call("tab.ping", "");
        let mut link = Some(link);
        match way {
            TheCoreGoes => link = None,
            ItQuits => _ = link.as_mut().unwrap().call("tab.quit", ""),
            // (the core reads: that it doesn't is another end)
            ItCrashes => while link.as_mut().unwrap().next().is_some() {},
            ItsTimeIsOver => {}
        }
        let status = soon(&format!("its end: {way:?}"), || engine.child.try_wait().unwrap());
        assert_eq!((status.code(), status.signal()), if way == ItCrashes { (None, Some(libc::SIGABRT)) } else { (Some(i32::from(way == ItsTimeIsOver)), None) }, "{way:?}");
        let mut said = vec![];
        engine.child.stdout.take().unwrap().read_to_end(&mut said).unwrap();
        assert!(said.len() < 200_000, "somebody has read it");
        drop(link);
    }
}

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
