//! A core for a test, and `deckhand` as a program beside it. Both end with the test, whatever becomes of that.

use std::{
    env, fs,
    io::{BufRead, BufReader, ErrorKind, Read, Write},
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Child, ChildStdin, Command, Stdio},
    sync::mpsc::{Receiver, channel},
    thread,
    time::{Duration, Instant},
};

use deckhand_protocol::catalogue::given;
use serde_json::{Value, json};
use tempfile::TempDir;

/// What is still to come after this never comes. No test waits for less, or measures who is faster.
pub const SOON: Duration = Duration::from_secs(20);
pub const TOKEN: &str = "hunter2";
/// A hook and a status line wait so many times less (`edge::patience`): for a test of what they do when nobody answers.
pub const HURRY: &str = "DECKHAND_TEST_HURRY";

/// A folder with the core's socket in it, and `work`, where lines are typed.
pub struct Desk {
    folder: TempDir,
    pub token: Option<&'static str>,
}
/// What a program said, and how it ended.
#[derive(Debug)]
pub struct Ran {
    pub code: Option<i32>,
    pub out: String,
    pub err: String,
}

impl Desk {
    pub fn new() -> Self {
        let folder = tempfile::Builder::new().prefix("dh").tempdir_in("/tmp").unwrap();
        fs::set_permissions(folder.path(), fs::Permissions::from_mode(0o700)).unwrap();
        fs::create_dir(folder.path().join("work")).unwrap();
        // (so that a line of an answer can be typed as it stands)
        std::os::unix::fs::symlink(cli(), folder.path().join("deckhand")).unwrap();
        Self { folder, token: Some(TOKEN) }
    }
    /// Without links in it, as the system says it.
    pub fn work(&self) -> PathBuf {
        self.folder.path().join("work").canonicalize().unwrap()
    }
    pub fn socket(&self) -> PathBuf {
        self.folder.path().join("core.sock")
    }
    /// A program in that folder, with nothing of this one's environment.
    pub fn program(&self, name: impl AsRef<std::ffi::OsStr>) -> Command {
        let mut program = Command::new(name);
        program.current_dir(self.work()).env_clear().env("HOME", self.folder.path()).env("PATH", format!("{}:/usr/bin:/bin", self.folder.path().display()));
        program.env("DECKHAND_SOCKET", self.socket()).envs(self.token.map(|token| ("DECKHAND_TOKEN", token)));
        program
    }
    /// A line, as a shell takes it apart.
    pub fn deckhand(&self, line: &str) -> Command {
        let mut program = self.program(cli());
        program.args(given::split(line).unwrap());
        program
    }
    pub fn run(&self, line: &str) -> Ran {
        Running::new(&mut self.deckhand(line)).ends()
    }
    pub fn shell(&self, line: &str) -> Ran {
        Running::new(self.program("/bin/sh").args(["-c", line])).ends()
    }
}

/// A program that runs. It has no input, unless `feed` gave it one.
pub struct Running {
    child: Child,
    began: Instant,
    out: Receiver<String>,
    err: Receiver<String>,
}
impl Running {
    pub fn new(program: &mut Command) -> Self {
        let mut child = program.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
        let (out, err) = (all_of(child.stdout.take().unwrap()), all_of(child.stderr.take().unwrap()));
        Self { child, began: Instant::now(), out, err }
    }
    pub fn feed(mut self, input: &str) -> Self {
        let fed = self.child.stdin.take().unwrap().write_all(input.as_bytes());
        // (one that takes no input may have ended by now. If it should have read it, that shows in what it asked for)
        assert!(fed.as_ref().map_or_else(|why| why.kind() == ErrorKind::BrokenPipe, |()| true), "{fed:?}");
        self
    }
    pub fn ends(mut self) -> Ran {
        drop(self.child.stdin.take());
        let out = self.out.recv_timeout(SOON);
        if out.is_err() {
            self.child.kill().unwrap();
            panic!("it never ended, and said {:?} {:?}", self.out.recv_timeout(SOON), self.err.recv_timeout(SOON));
        }
        Ran { code: self.child.wait().unwrap().code(), out: out.unwrap(), err: self.err.recv_timeout(SOON).unwrap() }
    }
}
impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
/// (the thread ends with the program that it reads from)
fn all_of(mut from: impl Read + Send + 'static) -> Receiver<String> {
    let (says, all) = channel();
    thread::spawn(move || {
        let mut text = vec![];
        from.read_to_end(&mut text).unwrap();
        let _ = says.send(String::from_utf8(text).expect("it prints text"));
    });
    all
}

pub struct Core {
    bridge: Child,
    to: ChildStdin,
    from: Receiver<Value>,
    /// All that the bridge ever said, and how many of the lines that it was told aren't done yet.
    said: Vec<Value>,
    owes: usize,
    pub desk: Desk,
}

impl Core {
    /// For the user's own scripts.
    pub fn new() -> Self {
        Self::of(json!({ "kind": "script", "token": TOKEN }))
    }
    pub fn of(peer: Value) -> Self {
        let desk = Desk::new();
        let mut bridge = Command::new(program("examples/deckhand-bridge", "deckhand-client --examples"))
            .arg(program("deckhand-sim", "deckhand-sim"))
            .arg(desk.socket())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let (to, lines) = (bridge.stdin.take().unwrap(), BufReader::new(bridge.stdout.take().unwrap()).lines());
        let (says, from) = channel();
        // (it ends with the bridge)
        thread::spawn(move || lines.map_while(Result::ok).try_for_each(|line| says.send(serde_json::from_str(&line).unwrap())));
        let mut core = Self { bridge, to, from, said: vec![], owes: 0, desk };
        core.does(json!({ "do": "begin" }));
        core.does(json!({ "do": "comes", "peer": peer }));
        core
    }

    /// Whether something more came.
    fn hears(&mut self, within: Duration) -> bool {
        let Ok(line) = self.from.recv_timeout(within) else { return false };
        assert!(line["is"] != "wrong", "{line}");
        self.owes -= usize::from(line["is"] == "done");
        self.said.push(line);
        true
    }
    fn hear(&mut self) {
        assert!(self.hears(SOON), "nothing more came after {:#?}", self.said.iter().rev().take(5).collect::<Vec<_>>());
    }
    /// Says a line, and waits until all of it is done.
    pub fn does(&mut self, line: Value) {
        self.owes += 1;
        writeln!(self.to, "{line}").unwrap();
        while self.owes > 0 {
            self.hear();
        }
    }
    /// To the command that no plan answers, and that waits. What the same client asks for next has no answer.
    pub fn answers_and_falls_silent(&mut self, reply: &Value) {
        self.owes += 1;
        writeln!(self.to, "{}", json!({ "do": "stops_before", "message": "command" })).unwrap();
        writeln!(self.to, "{}", json!({ "do": "does", "then": { "how": "done", "reply": reply } })).unwrap();
        self.next("stops");
    }
    /// The same for a line that the engine takes for a mistake, and why.
    pub fn is_wrong(&mut self, line: Value) -> String {
        writeln!(self.to, "{line}").unwrap();
        let mut why = None;
        loop {
            let said = self.from.recv_timeout(SOON).unwrap();
            match said["is"].as_str() {
                Some("wrong") => why = Some(said["why"].as_str().unwrap().into()),
                Some("done") => return why.expect("it was a mistake"),
                _ => self.said.push(said),
            }
        }
    }
    /// What each such command does from now on.
    pub fn plans(&mut self, command: &str, then: Value) {
        self.does(json!({ "do": "plans", "command": command, "does": { "then": then } }));
    }
    pub fn is_busy(&mut self, command: &str) {
        self.plans(command, json!({ "how": "refused", "refusal": { "code": "busy", "message": "Not now." } }));
    }
    pub fn replies(&mut self, command: &str, reply: &Value) {
        self.plans(command, json!({ "how": "done", "reply": reply }));
    }
    /// Waits for the next line of this kind, and forgets those before it.
    pub fn next(&mut self, is: &str) -> Value {
        loop {
            if let Some(at) = self.said.iter().position(|line| line["is"] == is) {
                return self.said.drain(..=at).next_back().unwrap();
            }
            self.said.clear();
            self.hear();
        }
    }
    /// The question that the engine asks the user before a command.
    pub fn question(&mut self) -> Value {
        loop {
            let message: Value = serde_json::from_str(self.next("message")["text"].as_str().unwrap()).unwrap();
            if message["result"]["state"] == "needs_confirmation" {
                return message["result"]["ask"].clone();
            }
        }
    }
    /// What a program asks for on its one link, if it opens one. The user says yes if the engine asks them first.
    pub fn sent_by(&mut self, mut runs: Running) -> (Vec<Value>, Ran) {
        self.said.clear();
        let (mut sent, mut is_open) = (vec![], false);
        loop {
            while self.said.is_empty() && !self.hears(Duration::from_millis(5)) {
                // (it can't end before the bridge has said that there is a link: its hello has to be answered)
                if runs.began.elapsed() > SOON || !is_open && runs.child.try_wait().unwrap().is_some() {
                    return (sent, runs.ends());
                }
            }
            let line = self.said.remove(0);
            is_open |= line["is"] == "opened";
            if line["is"] == "closed" {
                return (sent, runs.ends());
            }
            let message = line["text"].as_str().map_or(Value::Null, |text| serde_json::from_str(text).unwrap());
            if message["type"] == "command" {
                sent.push(message["command"].clone());
            }
            if message["result"]["state"] == "needs_confirmation" {
                self.does(json!({ "do": "decide", "ask": message["result"]["ask"], "yes": true }));
            }
        }
    }
    /// The next message of this type, or the next command.
    pub fn sent(&mut self, what: &str) -> Value {
        loop {
            let message: Value = serde_json::from_str(self.next("said")["text"].as_str().unwrap()).unwrap();
            if let Some(said) = [&message, &message["command"]].into_iter().find(|said| said["type"] == what) {
                return said.clone();
            }
        }
    }
    /// Whether the engine has let such a command be done since the last time.
    pub fn has_run(&mut self, command: &str) -> bool {
        self.does(json!({ "do": "read", "link": 0, "on": true }));
        self.said.drain(..).any(|it| it["is"] == "runs" && it["command"]["type"] == command)
    }
    /// The commands that came over the wire since the last time.
    pub fn asked(&mut self) -> Vec<Value> {
        self.does(json!({ "do": "read", "link": 0, "on": true }));
        let messages = self.said.drain(..).filter(|it| it["is"] == "said").map(|it| serde_json::from_str::<Value>(it["text"].as_str().unwrap()).unwrap());
        messages.filter(|it| it["type"] == "command").map(|it| it["command"].clone()).collect()
    }
}
impl Drop for Core {
    fn drop(&mut self) {
        let _ = self.bridge.kill();
        let _ = self.bridge.wait();
    }
}

pub fn cli() -> PathBuf {
    env::var_os("DECKHAND_CLI_BIN").map_or_else(|| env!("CARGO_BIN_EXE_deckhand-cli").into(), PathBuf::from)
}
/// Something that was built beside this program, by `cargo build -p PACKAGE`.
fn program(name: &str, package: &str) -> PathBuf {
    let this = env::current_exe().unwrap();
    let program = this.parent().and_then(Path::parent).unwrap().join(name);
    // (cargo writes down beside it what it was built from)
    let sources = fs::read_to_string(program.with_extension("d")).unwrap_or_default();
    let changed = |path: &Path| fs::metadata(path).and_then(|about| about.modified()).ok();
    let is_old = sources.split_whitespace().skip(1).any(|source| changed(Path::new(source)) > changed(&program));
    assert!(!sources.is_empty() && !is_old, "these tests need {}, and it is missing or older than its sources: run `cargo build -p {package}`", program.display());
    program
}
