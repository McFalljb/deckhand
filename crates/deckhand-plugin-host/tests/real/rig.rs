//! A core and a plugin host for a test. Both end with it, whatever becomes of that.

use std::{
    fs,
    io::{self, BufRead, BufReader, Read, Write},
    os::unix::net::UnixStream,
    path::{Path, PathBuf},
    process::{Child, ChildStdin, Command, ExitStatus, Stdio},
    sync::mpsc::{Receiver, channel},
    thread,
    time::{Duration, Instant},
};

use deckhand_protocol::plugin::HostSettings;
use serde_json::{Value, json};
use tempfile::TempDir;

/// What is still to come after this never comes. No test waits for less, or measures who is faster.
pub const SOON: Duration = Duration::from_secs(50);
pub const TOKEN: &str = "hunter2-of-notes";
const PACKAGE: &str = "0505050505050505050505050505050505050505050505050505050505050505";

/// It is killed and reaped, also when the test fails.
pub struct Ends(pub Child);
impl Drop for Ends {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// The lines that a program says, as they come.
pub fn lines(of: impl Read + Send + 'static) -> Receiver<String> {
    let (says, said) = channel();
    thread::spawn(move || BufReader::new(of).lines().map_while(Result::ok).try_for_each(|line| says.send(line)));
    said
}

/// The core, as the bridge plays it (`deckhand-bridge`), and who may connect to it: a plugin, `notes`, or whoever calls `do`.
pub struct Core {
    _bridge: Ends,
    to: ChildStdin,
    from: Receiver<String>,
    said: Vec<Value>,
    seen: usize,
    peer: Value,
    folder: TempDir,
}
impl Core {
    /// `may`: the capabilities that the user agreed to.
    pub fn new(may: &[&str]) -> Self {
        let mut core = Self::with(json!({ "kind": "plugin", "plugin": "notes", "package": PACKAGE, "may": may, "token": TOKEN }));
        core.plans("plugin.report", done(json!({})));
        core
    }
    /// `peer`: who can connect, by `TOKEN`.
    pub fn with(peer: Value) -> Self {
        let folder = tempfile::Builder::new().prefix("dh").tempdir_in("/tmp").unwrap();
        let mut bridge = Command::new(built("examples/deckhand-bridge", "deckhand-client --examples"));
        bridge.arg(built("deckhand-sim", "deckhand-sim")).arg(folder.path().join("core.sock"));
        let mut bridge = Ends(bridge.stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap());
        let (to, from) = (bridge.0.stdin.take().unwrap(), lines(bridge.0.stdout.take().unwrap()));
        let mut core = Self { _bridge: bridge, to, from, said: vec![], seen: 0, peer, folder };
        core.does(json!({ "do": "begin" }));
        core.all();
        core
    }
    pub fn socket(&self) -> PathBuf {
        self.folder.path().join("core.sock")
    }
    /// What `notes` may from now on, also on the links that there are. (The engine is told of that when somebody comes)
    pub fn may(&mut self, may: &[&str]) {
        self.peer["may"] = json!(may);
        self.all();
        let _somebody = UnixStream::connect(self.socket()).unwrap();
        let before = self.said.len();
        while !self.said[before..].iter().any(|line| line["is"] == "opened") {
            self.hear();
        }
        self.all();
    }
    /// All that was said until now.
    fn all(&mut self) -> &[Value] {
        self.does(json!({ "do": "comes", "peer": self.peer }));
        &self.said
    }
    fn hear(&mut self) {
        let line = self.from.recv_timeout(SOON).unwrap_or_else(|_| panic!("nothing more came after {:#?}", self.said.iter().rev().take(8).collect::<Vec<_>>()));
        let line: Value = serde_json::from_str(&line).unwrap();
        assert!(line["is"] != "wrong", "{line}");
        self.said.push(line);
    }
    /// Says a line, and waits until all of it is done.
    pub fn does(&mut self, line: Value) {
        let done = |it: &Self| it.said.iter().filter(|line| line["is"] == "done").count();
        let before = done(self);
        writeln!(self.to, "{line}").unwrap();
        while done(self) == before {
            self.hear();
        }
    }
    /// What each such command does from now on.
    pub fn plans(&mut self, command: &str, then: Value) {
        self.does(json!({ "do": "plans", "command": command, "does": { "then": then } }));
    }
    pub fn happens(&mut self, what: Value) {
        self.does(json!({ "do": "happens", "what": what }));
    }
    pub fn action(&mut self, action: &str) {
        self.happens(json!({ "event": "plugin.action", "plugin": "notes", "action": action }));
    }
    /// The next such command that is done, among those that nobody has looked at: `request` and `command`.
    pub fn runs(&mut self, command: &str) -> Value {
        self.next(|line| line["is"] == "runs" && line["command"]["type"] == command)
    }
    /// What was told `later` is over.
    pub fn finishes(&mut self, ran: &Value, then: Value) {
        self.does(json!({ "do": "finish", "request": ran["request"], "does": { "then": then } }));
    }
    pub fn next(&mut self, is: impl Fn(&Value) -> bool) -> Value {
        loop {
            if self.seen == self.said.len() {
                self.hear();
            }
            self.seen += 1;
            if is(&self.said[self.seen - 1]) {
                return self.said[self.seen - 1].clone();
            }
        }
    }
    /// The next message of this kind that a worker said, looked for from the beginning.
    pub fn next_message(&self, kind: &str) -> Value {
        let messages = self.said.iter().filter(|line| line["is"] == "said").map(|line| serde_json::from_str::<Value>(line["text"].as_str().unwrap()).unwrap());
        messages.into_iter().find(|it| it["type"] == kind).expect("it was said")
    }
    pub fn said(&mut self, is: impl Fn(&Value) -> bool) -> Vec<Value> {
        self.all().iter().filter(|line| is(line)).cloned().collect()
    }
    /// A worker's hello was good. What happens before that it doesn't hear.
    pub fn lets_in(&mut self) {
        self.next(|line| line["is"] == "message" && line["text"].as_str().is_some_and(|text| text.contains(r#""type":"welcome""#)));
    }
    /// The next report of how a run ended.
    pub fn report(&mut self) -> Value {
        self.runs("plugin.report")["command"]["ended"].clone()
    }
    /// Every such command until now, done or not, each as it came.
    pub fn asked(&mut self, command: &str) -> Vec<Value> {
        let said = self.all().iter().filter(|line| line["is"] == "said").map(|line| serde_json::from_str::<Value>(line["text"].as_str().unwrap()).unwrap());
        said.filter(|it| it["command"]["type"] == command).map(|it| it["command"].clone()).collect()
    }
}
pub fn done(reply: Value) -> Value {
    json!({ "how": "done", "reply": reply })
}
pub fn later() -> Value {
    json!({ "how": "later" })
}

/// `{"plugin": "notes", "source": …}`, and what is left out as an ordinary one has it.
pub fn worker(source: &str, more: Value) -> Value {
    let mut worker = json!({
        "plugin": "notes", "package": PACKAGE, "token": TOKEN, "source": source, "actions": [],
        "budget": { "memory_bytes": 16 << 20, "steps": 100_000_000, "time_ms": 5000 },
    });
    worker.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
    worker
}
pub fn settings(socket: &Path, workers: &[Value]) -> Vec<u8> {
    let settings: HostSettings = serde_json::from_value(json!({ "socket": socket, "workers": workers })).unwrap();
    settings.write().unwrap()
}

/// The plugin host, as the core starts it.
pub struct Host {
    program: Ends,
    /// The core's end of the one pipe.
    pub stdin: Option<ChildStdin>,
    log: Receiver<String>,
    logged: Vec<String>,
}
pub fn program() -> Command {
    let mut program = Command::new(env!("CARGO_BIN_EXE_deckhand-plugin-host"));
    program.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    program
}
impl Host {
    pub fn start(core: &Core, workers: &[Value]) -> Self {
        Self::given(&settings(&core.socket(), workers))
    }
    pub fn given(bytes: &[u8]) -> Self {
        let mut host = Self::that_nobody_reads(bytes);
        host.log = lines(host.program.0.stderr.take().unwrap());
        host
    }
    pub fn that_nobody_reads(bytes: &[u8]) -> Self {
        let mut program = Ends(program().stdout(Stdio::null()).spawn().unwrap());
        let mut stdin = program.0.stdin.take().unwrap();
        stdin.write_all(bytes).unwrap();
        Self { program, stdin: Some(stdin), log: lines(io::empty()), logged: vec![] }
    }
    pub fn id(&self) -> u32 {
        self.program.0.id()
    }
    /// The next line of its log.
    pub fn logs(&mut self) -> String {
        let line = self.log.recv_timeout(SOON).unwrap_or_else(|_| panic!("it logs nothing more after {:#?}", self.logged));
        self.logged.push(line.clone());
        line
    }
    /// The next line that a script of `notes` logs.
    #[track_caller]
    pub fn says(&mut self, wanted: &str) {
        assert_eq!(self.logs(), format!("[notes] {wanted}"));
    }
    /// How it ended by itself, and what it logged that nobody has looked at.
    pub fn ended(mut self) -> (ExitStatus, Vec<String>) {
        let status = ends_within(&mut self.program, SOON).expect("it ends");
        (status, self.log.iter().collect())
    }
    pub fn ends_within(&mut self, time: Duration) -> Option<ExitStatus> {
        ends_within(&mut self.program, time)
    }
}
pub fn ends_within(program: &mut Ends, time: Duration) -> Option<ExitStatus> {
    let until = Instant::now() + time;
    loop {
        match program.0.try_wait().unwrap() {
            None if Instant::now() < until => thread::sleep(Duration::from_millis(5)),
            ended => return ended,
        }
    }
}

/// Something that was built beside this program, by `cargo build -p PACKAGE`.
fn built(name: &str, package: &str) -> PathBuf {
    let this = std::env::current_exe().unwrap();
    let program = this.parent().and_then(Path::parent).unwrap().join(name);
    // (cargo writes down beside it what it was built from. Nothing builds it anew for these tests alone)
    let sources = fs::read_to_string(program.with_extension("d")).unwrap_or_default();
    let changed = |path: &Path| fs::metadata(path).and_then(|about| about.modified()).ok();
    let is_old = sources.split_whitespace().skip(1).any(|source| changed(Path::new(source)) > changed(&program));
    assert!(!sources.is_empty() && !is_old, "these tests need {}, and it is missing or older than its sources: run `cargo build -p {package}`", program.display());
    program
}
