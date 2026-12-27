//! A core for a test: the bridge, what it said, and a client's place. It ends with the test, whatever becomes of that.

use std::{
    fs,
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Child, ChildStdin, Command, Stdio},
    sync::mpsc::{Receiver, channel},
    thread,
    time::{Duration, Instant},
};

use base64::{Engine as _, prelude::BASE64_STANDARD};
use deckhand_client::{Client, Place, Who};
use deckhand_protocol::{
    command::{
        desk::TabClose,
        files::{CompareWith, DocCompare},
    },
    id::{DocId, TabId},
    text::Secret,
};
use serde_json::{Value, json};
use tempfile::TempDir;

/// What is still to come after this never comes. No test waits for less, or measures who is faster.
pub const SOON: Duration = Duration::from_secs(20);
pub fn soon() -> Instant {
    Instant::now() + SOON
}
pub fn in_ms(ms: u64) -> Instant {
    Instant::now() + Duration::from_millis(ms)
}

pub struct Core {
    bridge: Child,
    to: ChildStdin,
    from: Receiver<Value>,
    /// All that the bridge ever said, and how much of it was looked at.
    pub said: Vec<Value>,
    seen: usize,
    /// Lines that it hasn't dealt with yet.
    owes: usize,
    /// How many it was told in all.
    pub told: usize,
    /// Some of them may be about what isn't there any more.
    pub is_wild: bool,
    folder: TempDir,
}

pub const TOKEN: &str = "hunter2";

impl Core {
    /// For the user's own scripts.
    pub fn new() -> Self {
        Self::of(json!({ "kind": "script", "token": TOKEN }))
    }
    pub fn of(peer: Value) -> Self {
        let folder = tempfile::Builder::new().prefix("dh").tempdir_in("/tmp").unwrap();
        let bridge = Command::new(program("examples/deckhand-bridge", "deckhand-client --examples"))
            .arg(program("deckhand-sim", "deckhand-sim"))
            .arg(folder.path().join("core.sock"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn();
        let mut bridge = bridge.expect("it is built");
        let (to, lines) = (bridge.stdin.take().unwrap(), BufReader::new(bridge.stdout.take().unwrap()).lines());
        let (says, from) = channel();
        // (it ends with the bridge)
        thread::spawn(move || lines.map_while(Result::ok).try_for_each(|line| says.send(serde_json::from_str(&line).unwrap())));
        let mut core = Self { bridge, to, from, said: vec![], seen: 0, owes: 0, told: 0, is_wild: false, folder };
        core.does(json!({ "do": "begin" }));
        core.does(json!({ "do": "comes", "peer": peer }));
        core
    }

    pub fn place(&self) -> Place {
        self.place_of(Who::Program { token: Secret::new(TOKEN) })
    }
    pub fn place_of(&self, who: Who) -> Place {
        Place { socket: self.folder.path().join("core.sock"), who, version: None }
    }
    pub fn client(&self) -> Client {
        Client::connect(self.place(), soon()).unwrap()
    }

    fn hear(&mut self) {
        let line = self.hears_within(SOON).unwrap_or_else(|| panic!("nothing more came after {:#?}", self.said.iter().rev().take(5).collect::<Vec<_>>()));
        assert!(self.is_wild || line["is"] != "wrong", "{line}");
    }
    pub fn hears_within(&mut self, time: Duration) -> Option<Value> {
        let line = self.from.recv_timeout(time).ok()?;
        self.owes -= usize::from(line["is"] == "done");
        self.said.push(line.clone());
        Some(line)
    }
    pub fn says(&mut self, line: &Value) {
        (self.owes, self.told) = (self.owes + 1, self.told + 1);
        writeln!(self.to, "{line}").unwrap();
    }
    /// Says a line, and waits until all of it is done.
    pub fn does(&mut self, line: Value) {
        self.says(&line);
        while self.owes > 0 {
            self.hear();
        }
    }
    /// What each such command does from now on.
    pub fn plans(&mut self, command: &str, then: Value) {
        self.does(json!({ "do": "plans", "command": command, "does": { "then": then } }));
    }
    /// The next line of this kind that nobody has looked at.
    pub fn next(&mut self, is: &str) -> Value {
        loop {
            if self.seen == self.said.len() {
                self.hear();
            }
            self.seen += 1;
            if self.said[self.seen - 1]["is"] == is {
                return self.said[self.seen - 1].clone();
            }
        }
    }
    /// All that was said until now.
    pub fn all(&mut self) -> &[Value] {
        self.does(json!({ "do": "comes", "peer": { "kind": "script", "token": TOKEN } }));
        &self.said
    }
    /// Whether it did what it was told in this line (`told` before it).
    pub fn did(&self, line: usize) -> bool {
        let mut done = 0;
        !self.said.iter().any(|it| {
            done += usize::from(it["is"] == "done");
            it["is"] == "wrong" && done == line
        })
    }
    /// Which requests were done, each as often as it was.
    pub fn ran(&mut self) -> Vec<String> {
        self.all().iter().filter(|it| it["is"] == "runs").map(|it| it["request"].as_str().unwrap().into()).collect()
    }
    /// The commands that came over the wire, as (id, name).
    pub fn asked(&mut self) -> Vec<(String, String)> {
        let messages = self.all().iter().filter(|it| it["is"] == "said").map(|it| serde_json::from_str::<Value>(it["text"].as_str().unwrap()).unwrap());
        let text = |it: &Value| it.as_str().unwrap().to_owned();
        messages.filter(|it| it["type"] == "command").map(|it| (text(&it["id"]), text(&it["command"]["type"]))).collect()
    }
}
impl Drop for Core {
    fn drop(&mut self) {
        let _ = self.bridge.kill();
        let _ = self.bridge.wait();
    }
}

/// Something that was built beside this program, by `cargo build -p PACKAGE`.
fn program(name: &str, package: &str) -> PathBuf {
    let this = std::env::current_exe().unwrap();
    let program = this.parent().and_then(Path::parent).unwrap().join(name);
    // (cargo writes down beside it what it was built from. Nothing builds the stand-in anew for these tests alone)
    let sources = fs::read_to_string(program.with_extension("d")).unwrap_or_default();
    let changed = |path: &Path| fs::metadata(path).and_then(|about| about.modified()).ok();
    let is_old = sources.split_whitespace().skip(1).any(|source| changed(Path::new(source)) > changed(&program));
    assert!(!sources.is_empty() && !is_old, "these tests need {}, and it is missing or older than its sources: run `cargo build -p {package}`", program.display());
    program
}

// ---- commands and what they do

/// One that a script may send, and that changes something. Which one it was, its tab says.
pub fn close(tab: u64) -> TabClose {
    TabClose { tab: TabId::here(tab), comments: None, unsaved: None }
}
pub const CLOSE: &str = "tab.close";
/// One whose reply names a text.
pub fn compare() -> DocCompare {
    DocCompare { doc: DocId::here(1), with: CompareWith::Disk }
}
pub const COMPARE: &str = "doc.compare";
pub fn text(text: &str) -> Value {
    json!({ "how": "done", "reply": { "with": "disk", "rev": 1 }, "large": { "/text": BASE64_STANDARD.encode(text) } })
}
pub fn done() -> Value {
    json!({ "how": "done", "reply": {} })
}
pub fn later() -> Value {
    json!({ "how": "later" })
}
