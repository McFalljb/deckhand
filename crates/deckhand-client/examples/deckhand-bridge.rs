//! For tests only: `deckhand-sim stand-in`, which is the core's real engine, behind a real Unix socket. So a client is tested
//! as it is, whatever it is written in, against the core that it will meet.
//!
//!   deckhand-bridge STAND_IN SOCKET     STAND_IN: the program `deckhand-sim`. SOCKET: a path that isn't there yet
//!   cargo build -p deckhand-sim && cargo build -p deckhand-client --examples     target/debug/examples/deckhand-bridge
//!
//! It opens, feeds and closes the links of the stand-in: a client that connects to the socket gets one, and speaks frames. All
//! else is as with the stand-in itself: the test says one line of JSON on stdin and reads lines on stdout until `done`, and
//! `crates/deckhand-sim/src/stand_in/lines.rs` says which there are. These come beside them:
//!
//! ```text
//! > {"do":"comes","peer":{"kind":"script","token":…}}          who connects from now on
//! > {"do":"plans","command":"tab.close","does":{"then":…}}      what each such command does from now on: the test isn't asked
//! > {"do":"cuts"}                                              the link is lost now, and no side is told
//! > {"do":"cuts","to_client":9}                                the same once so many more bytes went that way. Or `from_client`
//! > {"do":"cuts","to_client":9,"then":{"to_client":0}}         and the next link after so many
//! > {"do":"stops_before","message":"events.subscribe"}          the next such message, and what that client says after it, waits
//! > {"do":"goes_on"}                                           no more
//! < {"is":"opened","link":1}
//! < {"is":"said","link":1,"text":"{\"type\":\"command\",…}"}    a message of the client's, as it goes to the stand-in
//! < {"is":"lost","link":1,"way":"to_client"}                   it was cut, as `cuts` said. `null`: at once
//! < {"is":"closed","link":1}                                   the client hung up
//! < {"is":"stops","link":1}                                    it has said what `stops_before` names
//! ```
//!
//! A `runs` that no plan answers waits for the test's `does`, and everything else waits with it. The program ends when its stdin
//! does, or with the first thing that goes wrong.

use std::{
    collections::{BTreeMap, VecDeque},
    env,
    io::{BufRead, BufReader, Read, Write, stdin},
    net::Shutdown,
    os::unix::net::{UnixListener, UnixStream},
    process::{Child, ChildStdin, ChildStdout, Command, Stdio, exit},
    sync::{
        Arc, Mutex,
        mpsc::{Receiver, Sender, channel},
    },
    thread,
};

use base64::{Engine as _, prelude::BASE64_STANDARD};
use deckhand_protocol::{
    frame::{Channel, Frame},
    limits::FRAME_BYTES_MAX,
    stream::pieces,
};
use serde_json::{Value, json};

/// How many more bytes go each way before a link is cut.
#[derive(Default)]
struct Cuts {
    to_client: Option<usize>,
    from_client: Option<usize>,
    /// Those of the link after it. They are in place before its client can know that it lost this one.
    then: Option<Box<Cuts>>,
}
impl Cuts {
    fn read(line: &Value) -> Self {
        let after = |way: &str| line[way].as_u64().map(|bytes| bytes as usize);
        Self { to_client: after("to_client"), from_client: after("from_client"), then: line["then"].is_object().then(|| Box::new(Self::read(&line["then"]))) }
    }
    /// One was made.
    fn next(&mut self) {
        *self = self.then.take().map_or_else(Self::default, |then| *then);
    }
}
/// Of so many bytes, those that still go. Whether the link is cut then.
fn passes(left: &mut Option<usize>, bytes: usize) -> (usize, bool) {
    let Some(most) = *left else { return (bytes, false) };
    let is_cut = bytes > most;
    *left = (!is_cut).then(|| most - bytes);
    (bytes.min(most), is_cut)
}

enum Came {
    Line(String),
    Client(UnixStream),
    Said(u64, Vec<u8>),
    HungUp(u64),
    Cut(u64),
}

struct Bridge {
    core: Child,
    to_core: ChildStdin,
    from_core: BufReader<ChildStdout>,
    came: Receiver<Came>,
    waits: VecDeque<Came>,
    sender: Sender<Came>,
    peer: Value,
    plans: BTreeMap<String, Value>,
    /// `None`: it is cut, and what still goes there goes nowhere.
    links: BTreeMap<u64, Option<UnixStream>>,
    last: u64,
    cuts: Arc<Mutex<Cuts>>,
    /// Before which message somebody is stopped, and who was, with what they have said since.
    stops: Option<Value>,
    stopped: Option<(u64, Vec<Came>)>,
}

fn main() {
    let args: Vec<_> = env::args().skip(1).collect();
    let [stand_in, socket] = &args[..] else { panic!("deckhand-bridge STAND_IN SOCKET") };
    // (one thread that fails ends all of it: whoever waits for a line would wait for ever)
    let hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |why| {
        hook(why);
        exit(1);
    }));
    let mut core = Command::new(stand_in).arg("stand-in").stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().expect("the stand-in starts");
    let listener = UnixListener::bind(socket).expect("nothing is there yet");
    let (sender, came) = channel();
    let (lines, clients) = (sender.clone(), sender.clone());
    thread::spawn(move || {
        stdin().lines().map_while(Result::ok).for_each(|line| lines.send(Came::Line(line)).expect("the bridge runs"));
        exit(0); // (and the stand-in with it: its stdin closes)
    });
    thread::spawn(move || listener.incoming().for_each(|client| clients.send(Came::Client(client.expect("a client"))).expect("the bridge runs")));
    let mut bridge = Bridge {
        to_core: core.stdin.take().expect("piped"),
        from_core: BufReader::new(core.stdout.take().expect("piped")),
        core,
        came,
        waits: VecDeque::new(),
        sender,
        peer: Value::Null,
        plans: BTreeMap::new(),
        links: BTreeMap::new(),
        last: 0,
        cuts: Arc::default(),
        stops: None,
        stopped: None,
    };
    loop {
        let came = bridge.waits.pop_front().unwrap_or_else(|| bridge.came.recv().expect("it has a sender itself"));
        bridge.does(came);
    }
}

fn says(line: &Value) {
    println!("{line}");
}

impl Bridge {
    fn does(&mut self, came: Came) {
        match came {
            Came::Line(line) => {
                if let Err(line) = self.own(&line) {
                    self.tells(&line, true);
                } else {
                    says(&json!({ "is": "done" }));
                }
            }
            Came::Client(client) => {
                self.last += 1;
                let (link, sender, cuts) = (self.last, self.sender.clone(), self.cuts.clone());
                self.links.insert(link, Some(client.try_clone().expect("a second handle")));
                says(&json!({ "is": "opened", "link": link }));
                self.tells(&json!({ "do": "open", "link": link, "peer": self.peer }).to_string(), false);
                thread::spawn(move || {
                    let last = if hears(client, |message| sender.send(Came::Said(link, message)).expect("the bridge runs"), &cuts) { Came::Cut(link) } else { Came::HungUp(link) };
                    sender.send(last).expect("the bridge runs");
                });
            }
            Came::Said(link, _) if self.stopped.as_ref().is_some_and(|(of, _)| *of == link) => self.stopped.as_mut().expect("just seen").1.push(came),
            Came::Said(link, message) if self.links.contains_key(&link) => {
                let mut text = String::from_utf8(message).expect("a client sends text");
                if self.peer["kind"] == "window" && text.starts_with(r#"{"type":"hello""#) {
                    text = text.replace(&"0".repeat(64), "window"); // (a real token has 64 digits, and the stand-in's is this)
                }
                if self.stops.is_some() && self.stops == serde_json::from_str::<Value>(&text).ok().map(|it| it["type"].clone()) {
                    self.stops = None;
                    self.stopped = Some((link, vec![Came::Said(link, text.into())]));
                    return says(&json!({ "is": "stops", "link": link }));
                }
                says(&json!({ "is": "said", "link": link, "text": text }));
                self.tells(&json!({ "do": "say", "link": link, "text": text }).to_string(), false);
            }
            Came::HungUp(link) if self.links.remove(&link).is_some() => {
                says(&json!({ "is": "closed", "link": link }));
                self.tells(&json!({ "do": "close", "link": link, "by_them": true }).to_string(), false);
            }
            Came::Cut(link) => self.cut(link, Some("from_client")),
            Came::Said(..) | Came::HungUp(_) => {}
        }
    }
    /// A line of the bridge's own. Otherwise it is the stand-in's.
    fn own(&mut self, text: &str) -> Result<(), String> {
        let line: Value = serde_json::from_str(text).unwrap_or_default();
        match line["do"].as_str() {
            Some("comes") => self.peer = line["peer"].clone(),
            Some("plans") => drop(self.plans.insert(line["command"].as_str().expect("a command").into(), line["does"].clone())),
            Some("cuts") => {
                let cuts = Cuts::read(&line);
                if cuts.to_client.or(cuts.from_client).is_none() {
                    self.links.keys().copied().collect::<Vec<_>>().into_iter().for_each(|link| self.cut(link, None));
                }
                *self.cuts.lock().expect("nobody failed") = cuts;
            }
            Some("stops_before") => self.stops = Some(line["message"].clone()),
            Some("goes_on") => self.stopped.take().expect("somebody was stopped").1.into_iter().for_each(|came| self.does(came)),
            _ => return Err(text.into()),
        }
        Ok(())
    }
    fn cut(&mut self, link: u64, way: Option<&str>) {
        if let Some(client) = self.links.remove(&link) {
            if way == Some("from_client") {
                self.cuts.lock().expect("nobody failed").next();
            }
            if let Some(client) = client {
                let _ = client.shutdown(Shutdown::Both);
            }
            says(&json!({ "is": "lost", "link": link, "way": way }));
            self.tells(&json!({ "do": "close", "link": link }).to_string(), false);
        }
    }

    /// Says a line to the stand-in, and passes on what it says to that. `for_test`: the test waits for its `done`.
    fn tells(&mut self, line: &str, for_test: bool) {
        writeln!(self.to_core, "{line}").expect("the stand-in runs");
        let mut cut = vec![];
        loop {
            let mut text = String::new();
            if self.from_core.read_line(&mut text).expect("the stand-in runs") == 0 {
                panic!("the stand-in ended: {:?}", self.core.wait());
            }
            let said: Value = serde_json::from_str(&text).expect("a line of JSON");
            let link = said["link"].as_u64().unwrap_or_default();
            if for_test || said["is"] != "done" {
                print!("{text}");
            }
            match said["is"].as_str().expect("what it is") {
                "done" => break,
                "message" => cut.extend(self.sends(link, |out| Frame::Message(said["text"].as_str().expect("a text").as_bytes()).write(out))),
                "stream" => {
                    let bytes = BASE64_STANDARD.decode(said["bytes"].as_str().expect("bytes")).expect("Base64");
                    let channel = said["channel"].as_u64().and_then(|channel| Channel::new(channel as u32)).expect("a channel");
                    for (offset, bytes) in pieces(&bytes) {
                        cut.extend(self.sends(link, |out| Frame::Data { channel, offset, bytes }.write(out)));
                    }
                    cut.extend(self.sends(link, |out| Frame::Close { channel }.write(out)));
                }
                "ended" => {
                    if let Some(Some(client)) = self.links.remove(&link) {
                        let _ = client.shutdown(Shutdown::Both);
                    }
                }
                "runs" => {
                    let plan = self.plans.get(said["command"]["type"].as_str().expect("a command")).cloned();
                    let mut does = plan.unwrap_or_else(|| self.asks_the_test());
                    does["do"] = "does".into();
                    writeln!(self.to_core, "{does}").expect("the stand-in runs");
                }
                _ => {}
            }
        }
        cut.into_iter().for_each(|link| self.cut(link, Some("to_client")));
    }
    fn asks_the_test(&mut self) -> Value {
        loop {
            let came = self.came.recv().expect("it has a sender itself");
            if let Came::Line(line) = &came
                && let Some(does) = serde_json::from_str(line).ok().filter(|line: &Value| line["do"] == "does")
            {
                return does;
            }
            self.waits.push_back(came);
        }
    }
    /// The link, if it is cut by this.
    fn sends(&mut self, link: u64, frame: impl FnOnce(&mut Vec<u8>)) -> Option<u64> {
        let client = self.links.get_mut(&link)?.as_mut()?;
        let mut bytes = vec![];
        frame(&mut bytes);
        let mut cuts = self.cuts.lock().expect("nobody failed");
        let (most, is_cut) = passes(&mut cuts.to_client, bytes.len());
        let _ = client.write_all(&bytes[..most]); // (if it hung up, that is told by itself)
        if is_cut {
            cuts.next();
            let _ = client.shutdown(Shutdown::Both);
            self.links.insert(link, None);
        }
        is_cut.then_some(link)
    }
}

/// Reads whole messages until the end. Whether that was a cut.
fn hears(mut client: UnixStream, mut said: impl FnMut(Vec<u8>), cuts: &Mutex<Cuts>) -> bool {
    let (mut came, mut piece) = (vec![], vec![0; 64 << 10]);
    loop {
        let Ok(bytes @ 1..) = client.read(&mut piece) else { return false };
        let (most, is_cut) = passes(&mut cuts.lock().expect("nobody failed").from_client, bytes);
        came.extend_from_slice(&piece[..most]);
        while let Some((frame, length)) = Frame::split(&came, FRAME_BYTES_MAX).expect("a client speaks frames") {
            let Frame::Message(message) = frame else { panic!("{frame:?} from a client") };
            said(message.to_vec());
            came.drain(..length);
        }
        if is_cut {
            return true;
        }
    }
}
