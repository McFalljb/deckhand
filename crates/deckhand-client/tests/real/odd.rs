//! What no core does: a few lines of a server that says whatever a test wants.

use std::{
    io::{Read, Write},
    net::Shutdown,
    os::unix::net::{UnixListener, UnixStream},
    sync::mpsc::channel,
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use deckhand_client::{Answer, Client, Fate, Heard, LongText, Place, Unanswered, Who, Why};
use deckhand_protocol::{
    command::files::DocCompareReply,
    frame::{Channel, Frame, Grid},
    limits::{DOC_BYTES_MAX, FRAME_BYTES_MAX},
    stream::Streamed,
    text::{Secret, Sha256},
};
use serde_json::{Value, json};
use tempfile::TempDir;

use crate::rig::{SOON, close, compare, in_ms, soon};

/// One link, from the core's side.
struct Peer {
    link: UnixStream,
    came: Vec<u8>,
    serial: u32,
    machine: &'static str,
    protocol: u16,
}
impl Peer {
    /// The next message. `None`: the client has closed the link.
    fn hears(&mut self) -> Option<Value> {
        loop {
            if let Some((Frame::Message(message), length)) = Frame::split(&self.came, FRAME_BYTES_MAX).unwrap() {
                let message = serde_json::from_slice(message).unwrap();
                self.came.drain(..length);
                return Some(message);
            }
            let mut piece = [0; 4096];
            let bytes = self.link.read(&mut piece).unwrap_or(0);
            if bytes == 0 {
                return None;
            }
            self.came.extend_from_slice(&piece[..bytes]);
        }
    }
    fn sends(&mut self, frame: &Frame<'_>) {
        let mut bytes = vec![];
        frame.write(&mut bytes);
        let _ = self.link.write_all(&bytes);
    }
    fn says(&mut self, message: Value) {
        self.sends(&Frame::Message(message.to_string().as_bytes()));
    }
    /// The client comes in as `caller`. Its hello.
    fn welcomes(&mut self, caller: Value) -> Value {
        let hello = self.hears().unwrap();
        let core = json!({ "machine": self.machine, "name": "x", "epoch": "1", "os": "x", "arch": "x", "managed": false });
        self.says(json!({ "type": "welcome", "protocol": self.protocol, "core": core, "store_epoch": "0000000000000001", "caller": caller, "commands": ["tab.close"] }));
        hello
    }
    fn answers(&mut self, to: &Value, result: Value) {
        self.serial += 1;
        self.says(json!({ "type": "result", "id": to["id"], "serial": self.serial, "needs": { "epoch": "1", "rev": 1 }, "result": result }));
    }
    fn is_done(&mut self, to: &Value, reply: Value) {
        self.answers(to, json!({ "state": "final", "answer": { "end": "ok", "reply": reply } }));
    }
    fn finishes(&mut self, what: &Value, reply: Value) {
        self.serial += 1;
        self.says(json!({ "type": "finished", "id": what["id"], "serial": self.serial, "needs": { "epoch": "1", "rev": 1 }, "answer": { "end": "ok", "reply": reply } }));
    }
    fn tells(&mut self, seq: u32) {
        self.says(json!({ "type": "event", "place": { "epoch": "1", "seq": seq }, "at": 0, "what": { "event": "plugin.action", "plugin": "notes", "action": "x" } }));
    }
    fn asks(&mut self, before: &Value) {
        self.answers(before, json!({ "state": "needs_confirmation", "ask": "ask_1", "summary": "Close it?", "may_cancel": true, "token": "accept-me" }));
    }
    fn refuses_the_link(&mut self, code: &str) {
        self.says(json!({ "type": "refused", "protocol": { "speaks": 2, "accepts": 2 }, "refusal": { "code": code, "message": "It is so." } }));
    }
    /// The answer to `doc.compare`, and the beginning of its text.
    fn begins_a_text(&mut self, to: &Value) {
        self.is_done(to, json!({ "with": "disk", "rev": 1, "text": Streamed::new(Channel::MIN, b"abc") }));
        self.sends(&Frame::Data { channel: Channel::MIN, offset: 0, bytes: b"ab" });
    }
}

/// A server that has links one after the other. It ends with the test's program at the latest.
struct Server<T> {
    folder: TempDir,
    who: Who,
    serves: JoinHandle<T>,
}
fn server<T: Send + 'static>(serves: impl FnOnce(&mut dyn FnMut() -> Peer) -> T + Send + 'static) -> Server<T> {
    let folder = tempfile::Builder::new().prefix("dh").tempdir_in("/tmp").unwrap();
    let listener = UnixListener::bind(folder.path().join("core.sock")).unwrap();
    let serves = thread::spawn(move || {
        serves(&mut || {
            let (link, _) = listener.accept().unwrap();
            link.set_read_timeout(Some(SOON)).unwrap();
            Peer { link, came: vec![], serial: 0, machine: "0123456789abcdef", protocol: 2 }
        })
    });
    Server { folder, who: Who::Program { token: Secret::new("hunter2") }, serves }
}
impl<T> Server<T> {
    fn place(&self) -> Place {
        Place { socket: self.folder.path().join("core.sock"), who: self.who.clone(), version: None }
    }
    fn client(&self) -> Client {
        Client::connect(self.place(), soon()).unwrap()
    }
}
fn script() -> Value {
    json!({ "kind": "script" })
}

type Says = fn(&mut Peer, &Value);
type Ends = Result<Answer<DocCompareReply>, Unanswered>;
fn has_lost_its_text(it: &Ends) -> bool {
    matches!(it, Ok(Answer::Done(it)) if it.text == LongText::Lost)
}

/// The call ends at once, and says so. The core would tell the same run the same again, so the next call is of another.
#[test]
fn what_isnt_of_the_protocol_ends_the_call_at_once() {
    let cases: [(&str, Says); 14] = [
        ("not valid JSON", |peer, _| peer.sends(&Frame::Message(b"{\"type\":\"resu"))),
        ("a key twice in one object, at byte 29", |peer, _| peer.sends(&Frame::Message(br#"{"type":"result","hunter2":1,"\u0068unter2":2}"#))),
        ("none of its messages", |peer, _| peer.says(json!({ "type": "result", "id": "hunter2" }))),
        ("none of its messages", |peer, _| peer.says(json!(7))),
        ("bytes that aren't a message", |peer, _| drop(peer.link.write_all(b"\x01\0\0\0\x07\0\0\0\0"))),
        ("larger than any may be", |peer, _| drop(peer.link.write_all(b"\0\0\0\0\x07\xff\xff\xff\xff"))),
        ("never asked", |peer, asked| peer.is_done(&json!({ "id": asked["id"].as_str().unwrap().replace("_1", "_9") }), json!({}))),
        ("never asked", |peer, _| peer.is_done(&json!({ "id": "req_0000000000000001_00000000000000a1_1" }), json!({}))),
        ("never asked", |peer, asked| peer.is_done(&json!({ "id": asked["id"].as_str().unwrap().replace("req_0000000000000001", "req_0000000000000002") }), json!({}))),
        ("the one before it is missing", |peer, asked| {
            peer.serial += 1;
            peer.is_done(asked, json!({}));
        }),
        ("a second welcome", |peer, _| {
            let core = json!({ "machine": "0123456789abcdef", "name": "x", "epoch": "1", "os": "x", "arch": "x", "managed": false });
            peer.says(json!({ "type": "welcome", "protocol": 2, "core": core, "store_epoch": "0000000000000001", "caller": { "kind": "script" }, "commands": [] }));
        }),
        ("a text that nobody asked for", |peer, _| peer.sends(&Frame::Data { channel: Channel::MIN, offset: 0, bytes: b"x" })),
        ("a text that nobody asked for", |peer, _| peer.sends(&Frame::Close { channel: Channel::MIN })),
        ("a terminal that nobody asked for", |peer, _| peer.sends(&Frame::Resize { channel: Channel::MIN, offset: 0, grid: Grid { cols: 1, rows: 1, width: 1, height: 1 } })),
    ];
    for (says, does) in cases {
        let server = server(move |next| {
            let mut peer = next();
            let first = peer.welcomes(script());
            let asked = peer.hears().unwrap();
            does(&mut peer, &asked);
            assert_eq!(peer.hears(), None, "the link is closed, and nothing more is said on it");
            let mut peer = next();
            let second = peer.welcomes(script());
            assert_ne!(first["run"], second["run"]);
            let asked = peer.hears().unwrap();
            peer.is_done(&asked, json!({}));
        });
        let mut client = server.client();
        let before = Instant::now();
        let ended = client.call(compare(), soon()).unwrap_err();
        assert!(matches!(&ended.why, Why::Nonsense(why) if why.contains(says)), "{says}: {ended}");
        assert!(ended.fate == Fate::Unknown && !format!("{ended:?}").contains("hunter2") && before.elapsed() < SOON / 2, "{ended:?}");
        assert!(matches!(client.call(close(1), soon()), Ok(Answer::Done(_))), "{says}");
        server.serves.join().unwrap();
    }
}

/// What was said with the end is wrong, or never came. The command was done all the same.
#[test]
fn a_command_whose_text_is_wrong_or_cut_off_was_done() {
    let cases: [(&str, Says); 5] = [
        ("a text larger than any may be", |peer, asked| {
            let mut text = json!(Streamed::new(Channel::MIN, b""));
            text["bytes"] = (DOC_BYTES_MAX + 1).into();
            peer.is_done(asked, json!({ "with": "disk", "rev": 1, "text": text }));
        }),
        ("a piece too many", |peer, asked| {
            peer.is_done(asked, json!({ "with": "disk", "rev": 1, "text": Streamed::new(Channel::MIN, b"abc") }));
            peer.sends(&Frame::Data { channel: Channel::MIN, offset: 0, bytes: b"abc" });
            peer.sends(&Frame::Data { channel: Channel::MIN, offset: 3, bytes: b"d" });
        }),
        ("another text than the one that was announced", |peer, asked| {
            peer.is_done(asked, json!({ "with": "disk", "rev": 1, "text": Streamed::new(Channel::MIN, b"abc") }));
            peer.sends(&Frame::Data { channel: Channel::MIN, offset: 0, bytes: b"abx" });
            peer.sends(&Frame::Close { channel: Channel::MIN });
        }),
        ("the link is lost", |peer, asked| {
            peer.begins_a_text(asked);
            let _ = peer.link.shutdown(Shutdown::Both);
        }),
        ("the rest never comes", |peer, asked| peer.begins_a_text(asked)),
    ];
    for (what, does) in cases {
        let server = server(move |next| {
            let mut peer = next();
            peer.welcomes(script());
            let asked = peer.hears().unwrap();
            does(&mut peer, &asked);
            // Nobody reads the rest of it, and there is nothing left to cancel. So that link ends.
            assert_eq!(peer.hears(), None, "{what}");
            let mut peer = next();
            peer.welcomes(script());
            let asked = peer.hears().unwrap();
            peer.is_done(&asked, json!({}));
        });
        let mut client = server.client();
        let (before, until) = (Instant::now(), if what == "the rest never comes" { in_ms(200) } else { soon() });
        let ended = client.call(compare(), until);
        assert!(has_lost_its_text(&ended) && before.elapsed() < SOON / 2, "{what}: {ended:?}");
        assert!(matches!(client.call(close(1), soon()), Ok(Answer::Done(_))), "{what}");
        server.serves.join().unwrap();
    }
}

/// Whatever becomes of the link and of the run: an end that has come is told to whoever takes the question up, at once.
#[test]
fn an_end_that_is_here_is_told_though_its_link_is_gone() {
    type Goes = fn(&mut Peer);
    let cases: [(&str, Goes); 4] = [
        ("the link is lost", |_| {}),
        ("the run is somebody else's now", |peer| peer.refuses_the_link("already_exists")),
        ("something that isn't of the protocol", |peer| peer.says(json!(7))),
        ("nobody is let in any more", |peer| peer.refuses_the_link("unknown_token")),
    ];
    for (what, ends) in cases {
        for is_known in [false, true] {
            let (may_go, goes) = channel();
            let server = server(move |next| {
                let mut peer = next();
                peer.welcomes(script());
                let asked = peer.hears().unwrap();
                peer.asks(&asked);
                peer.finishes(&asked, json!({}));
                goes.recv_timeout(SOON).unwrap();
                ends(&mut peer);
            });
            let mut client = server.client();
            let Ok(Answer::Asks(question)) = client.call(close(1), soon()) else { panic!("{what}") };
            may_go.send(()).unwrap();
            server.serves.join().unwrap();
            if is_known {
                // (another call finds out first)
                assert!(client.call(close(2), in_ms(50)).is_err(), "{what}");
            }
            let before = Instant::now();
            let ended = client.wait_on(question, if is_known { in_ms(0) } else { soon() });
            assert!(matches!(ended, Ok(Answer::Done(_))) && before.elapsed() < SOON / 2, "{what}: {ended:?}");
        }
    }
}

/// Why the core lets this program in no more says more than that it took too long.
#[test]
fn a_refusal_that_comes_instead_of_the_cancelled_end_is_told() {
    let server = server(|next| {
        let mut peer = next();
        peer.welcomes(script());
        let (_asked, _cancel) = (peer.hears(), peer.hears());
        peer.refuses_the_link("unknown_token");
        peer.hears()
    });
    let ended = server.client().call(close(1), in_ms(100)).unwrap_err();
    assert!(ended.fate == Fate::Unknown && matches!(&ended.why, Why::Refused(why) if why.message() == "It is so."), "{ended:?}");
}

/// A reply that this program can't read is a mistake, but the command was done.
#[test]
fn a_reply_of_another_shape_was_an_answer_all_the_same() {
    let server = server(|next| {
        for reply in [json!([]), json!({ "with": "disk", "rev": 1 })] {
            let mut peer = next();
            peer.welcomes(script());
            let asked = peer.hears().unwrap();
            peer.is_done(&asked, reply);
            peer.hears();
        }
    });
    let first = server.client().call(close(1), soon()).unwrap_err();
    let second = server.client().call(compare(), soon()).unwrap_err();
    for ended in [first, second] {
        assert!(ended.fate == Fate::Done && matches!(ended.why, Why::Nonsense(_)), "{ended:?}");
    }
}

#[test]
fn somebody_else_than_was_expected_is_asked_nothing() {
    for caller in [json!({ "kind": "user_here" }), json!({ "kind": "plugin", "plugin": "notes" }), json!({ "kind": "core" })] {
        let server = server(|next| {
            let mut peer = next();
            peer.welcomes(caller);
            peer.hears()
        });
        assert!(matches!(Client::connect(server.place(), soon()).err(), Some(Why::Stranger(_))));
        assert_eq!(server.serves.join().unwrap(), None);
    }
}

/// A core that knows nothing of the run any more is asked what became of it. (What `not_run`, `running` and `unknown` come to,
/// the real one shows: `losses`.)
#[test]
fn what_was_done_is_said_to_be_done_as_far_as_the_core_can_say() {
    type Is = fn(&Ends) -> bool;
    let is_nonsense: Is = |it| matches!(it, Err(Unanswered { fate: Fate::Unknown, why: Why::Nonsense(_) }));
    let text = json!(Streamed::new(Channel::MIN, b"abc"));
    let cases: [(Value, Is); 6] = [
        (json!({ "state": "done", "answer": { "command": "doc.compare" } }), |it| matches!(it, Err(Unanswered { fate: Fate::Done, why: Why::Lost }))),
        (json!({ "state": "done", "answer": { "command": "doc.compare", "reply": { "with": "disk", "rev": 1, "text": text } } }), has_lost_its_text),
        (json!({ "state": "refused", "command": "doc.compare", "refusal": { "code": "busy", "message": "No." } }), |it| matches!(it, Ok(Answer::Refused(why)) if why.message() == "No.")),
        (json!({ "state": "of a later build" }), is_nonsense),
        // Of another command than the one that was asked about.
        (json!({ "state": "done", "answer": { "command": "tab.focus" } }), is_nonsense),
        (json!({ "state": "refused", "command": "tab.focus", "refusal": { "code": "busy", "message": "No." } }), is_nonsense),
    ];
    for (says, is) in cases {
        let its = says.clone();
        let server = server(move |next| {
            let mut peer = next();
            peer.welcomes(script());
            let asked = peer.hears().unwrap();
            drop(peer);
            let mut peer = next();
            peer.welcomes(script());
            let asks = peer.hears().unwrap();
            assert_eq!((&asks["command"]["type"], &asks["command"]["request"]), (&json!("request.outcome"), &asked["id"]));
            peer.is_done(&asks, its);
            peer.hears()
        });
        let ended = server.client().call(compare(), soon());
        assert!(is(&ended), "{says}: {ended:?}");
    }
}

/// The core was stopped while it did it, or can't tell for another reason: that is no refusal, which would mean that nothing
/// was done.
#[test]
fn what_nobody_can_tell_is_not_taken_for_a_refusal() {
    let server = server(|next| {
        let mut peer = next();
        peer.welcomes(script());
        let asked = peer.hears().unwrap();
        peer.answers(&asked, json!({ "state": "final", "answer": { "end": "refused", "refusal": { "code": "interrupted", "message": "Half of it." } } }));
        peer.hears()
    });
    let ended = server.client().call(close(1), soon()).unwrap_err();
    assert!(ended.fate == Fate::Unknown && ended.to_string().starts_with("Half of it: "), "{ended}");
}

#[test]
fn whoever_is_somebody_else_on_the_next_link_asks_nothing_there() {
    let (is_gone, was_lost) = channel();
    let server = server(move |next| {
        next().welcomes(script());
        is_gone.send(()).unwrap();
        let mut peer = next();
        peer.welcomes(json!({ "kind": "agent", "agent": "agt_1", "role": "tab_agent" }));
        peer.hears()
    });
    let mut client = server.client();
    was_lost.recv_timeout(SOON).unwrap();
    let ended = client.call(close(1), soon()).unwrap_err();
    assert!(ended.fate == Fate::NotRun && matches!(ended.why, Why::Stranger(_)), "{ended:?}");
    assert_eq!(server.serves.join().unwrap(), None);
}

/// It would say of everything that it never ran.
#[test]
fn another_core_in_the_same_place_is_asked_nothing() {
    let server = server(|next| {
        let mut peer = next();
        peer.welcomes(script());
        peer.hears();
        drop(peer);
        [(); 2].map(|()| {
            let mut peer = next();
            peer.machine = "fedcba9876543210";
            peer.welcomes(script());
            peer.hears()
        })
    });
    let mut client = server.client();
    let [open, next] = [1, 2].map(|tab| client.call(close(tab), soon()).unwrap_err());
    assert_eq!(open, Unanswered { fate: Fate::Unknown, why: Why::AnotherCore });
    assert_eq!(next, Unanswered { fate: Fate::NotRun, why: Why::AnotherCore });
    assert_eq!(server.serves.join().unwrap(), [None, None]);
}

#[test]
fn a_core_of_another_protocol_is_asked_nothing() {
    for protocol in [1, 3] {
        let server = server(move |next| {
            let mut peer = next();
            peer.protocol = protocol;
            peer.welcomes(script());
            peer.hears()
        });
        assert!(matches!(Client::connect(server.place(), soon()).err(), Some(Why::Nonsense(why)) if why.contains("protocol")));
        assert_eq!(server.serves.join().unwrap(), None);
    }
}

/// A plugin is told of its own things on a new link before it has said from where on.
#[test]
fn a_plugin_misses_nothing_of_its_own_on_a_new_link() {
    let plugin = || json!({ "kind": "plugin", "plugin": "notes" });
    let mut server = server(move |next| {
        let mut peer = next();
        peer.welcomes(plugin());
        peer.tells(1);
        drop(peer);
        let mut peer = next();
        peer.welcomes(plugin());
        peer.tells(4);
        for _ in 0..2 {
            let asks = peer.hears().unwrap();
            if asks["type"] == "ping" {
                peer.says(json!({ "type": "pong", "n": asks["n"] }));
            } else {
                assert_eq!((&asks["type"], &asks["since"]), (&json!("events.subscribe"), &json!({ "epoch": "1", "seq": 1 })));
                (2..=4).for_each(|seq| peer.tells(seq));
            }
        }
        peer.tells(5);
        peer.hears()
    });
    server.who = Who::Plugin { token: Secret::new("hunter2"), plugin: "notes".parse().unwrap(), package: Sha256([5; 32]) };
    let mut client = server.client();
    let seqs = [(); 5].map(|()| match client.next_event(in_ms(2000)) {
        Ok(Some(Heard::Event(event))) => event.place.seq.get(),
        other => panic!("{other:?}"),
    });
    assert_eq!(seqs, [1, 2, 3, 4, 5]);
}

/// Its own time is the client's, whatever it waits for.
#[test]
fn silence_ends_when_it_was_said_to() {
    let connects = server(|next| {
        let mut peer = next();
        (peer.hears(), peer.hears())
    });
    let before = Instant::now();
    assert_eq!(Client::connect(connects.place(), in_ms(100)).err(), Some(Why::Late));
    assert!(before.elapsed() < Duration::from_secs(4), "it doesn't wait as long as a hello may take");

    // Half an answer is none. That the rest never comes isn't known before the time is up, nor after the cancel.
    let waits = server(|next| {
        let mut peer = next();
        peer.welcomes(script());
        peer.hears();
        let _ = peer.link.write_all(b"\0\0\0\0\x07\x09\0\0\0{");
        (peer.hears(), peer.hears())
    });
    let mut client = waits.client();
    client.cancels_within(Duration::from_millis(200));
    assert_eq!(client.call(close(1), in_ms(300)).unwrap_err(), Unanswered { fate: Fate::Unknown, why: Why::Late });
    drop(client);
    let (cancel, end) = waits.serves.join().unwrap();
    assert_eq!((cancel.unwrap()["command"]["type"].clone(), end), (json!("request.cancel"), None));
}

/// Whatever a client waits for, and also when it only looks at what is there.
#[test]
fn a_core_that_never_stops_talking_holds_nobody_up() {
    const LONG: Duration = Duration::from_secs(30);
    /// Until the client hangs up.
    fn floods(peer: &mut Peer, message: &Value) {
        let mut bytes = vec![];
        Frame::Message(message.to_string().as_bytes()).write(&mut bytes);
        let (bytes, before) = (bytes.repeat(100), Instant::now());
        while before.elapsed() < LONG && peer.link.write_all(&bytes).is_ok() {}
    }
    let toast = || json!({ "type": "toast", "text": "x".repeat(300), "tone": "info" });
    let is_soon = |before: Instant| assert!(before.elapsed() < LONG / 2, "{:?}", before.elapsed());

    let connects = server(|next| floods(&mut next(), &json!({ "type": "from.the.future" })));
    let before = Instant::now();
    assert_eq!(Client::connect(connects.place(), in_ms(50)).err(), Some(Why::Late));
    is_soon(before);

    let calls = server(move |next| {
        let mut peer = next();
        peer.welcomes(script());
        peer.hears();
        floods(&mut peer, &toast());
    });
    let mut client = calls.client();
    client.cancels_within(Duration::from_millis(200));
    let before = Instant::now();
    assert_eq!(client.call(close(1), in_ms(50)).unwrap_err(), Unanswered { fate: Fate::Unknown, why: Why::Late });
    assert_eq!(client.next_event(in_ms(50)), Ok(None));
    // (this one looks first whether there still is a link)
    assert!(client.call(close(2), in_ms(50)).is_err());
    is_soon(before);

    // One that hears nothing any more, and may have said why.
    let (is_deaf, was_told) = channel();
    let sends = server(move |next| {
        let mut peer = next();
        peer.welcomes(script());
        peer.link.shutdown(Shutdown::Read).unwrap();
        is_deaf.send(()).unwrap();
        floods(&mut peer, &toast());
    });
    let mut client = sends.client();
    was_told.recv_timeout(SOON).unwrap();
    let before = Instant::now();
    // (macOS lets one send, and throws it away. So there this is one more wait that has to end)
    let (until, fate, why) = if cfg!(target_os = "macos") { (in_ms(50), Fate::Unknown, Why::Late) } else { (soon(), Fate::NotRun, Why::Lost) };
    assert_eq!(client.call(close(1), until).unwrap_err(), Unanswered { fate, why });
    is_soon(before);
}

/// Nothing may follow half a command, so that link is closed. The core never had it whole.
#[test]
fn a_core_that_doesnt_read_has_not_been_asked() {
    let (reads, may_read) = channel();
    let server = server(move |next| {
        let mut peer = next();
        peer.welcomes(script());
        may_read.recv_timeout(SOON).unwrap();
        let mut all = vec![];
        let bytes = peer.link.read_to_end(&mut all).unwrap();
        // (what it reads now is the beginning of one message)
        (bytes, Frame::split(&all, FRAME_BYTES_MAX).unwrap().is_none())
    });
    let mut client = server.client();
    let send = json!({ "type": "agent.send", "to": "agt_1", "text": "x", "images": [{ "mime": "image/png", "data": "A".repeat(2 << 20) }] });
    let ended = client.call_any(serde_json::from_value(send).unwrap(), in_ms(200)).unwrap_err();
    assert_eq!(ended, Unanswered { fate: Fate::NotRun, why: Why::Late });
    reads.send(()).unwrap();
    let (bytes, is_half) = server.serves.join().unwrap();
    assert!(bytes > 0 && is_half);
}

/// What it was asked with is nobody's business who can't agree.
#[test]
fn a_question_comes_without_its_token() {
    let server = server(|next| {
        let mut peer = next();
        peer.welcomes(script());
        let asked = peer.hears().unwrap();
        peer.asks(&asked);
        peer.hears()
    });
    let Ok(Answer::Asks(question)) = server.client().call(close(1), soon()) else { panic!() };
    assert!(question.summary.as_str() == "Close it?" && !format!("{question:?}").contains("accept-me"));
}

#[test]
fn an_end_that_was_faster_than_the_cancel_counts() {
    let server = server(|next| {
        let mut peer = next();
        peer.welcomes(script());
        let asked = peer.hears().unwrap();
        peer.answers(&asked, json!({ "state": "pending" }));
        let cancel = peer.hears().unwrap();
        peer.is_done(&asked, json!({}));
        peer.answers(&cancel, json!({ "state": "final", "answer": { "end": "refused", "refusal": { "code": "not_found", "message": "x" } } }));
        peer.hears()
    });
    assert!(matches!(server.client().call(close(1), in_ms(300)), Ok(Answer::Done(_))));
}

/// On a machine with too much to do a hello can take its time. How long, whoever calls says, and nobody else.
#[test]
fn a_core_that_is_slow_to_welcome_is_waited_for() {
    is_slow_to_welcome(600);
}
#[test]
#[ignore = "the same for long: as slow as one that has much to do"]
fn a_core_that_is_very_slow_to_welcome_is_waited_for() {
    is_slow_to_welcome(5200);
}
fn is_slow_to_welcome(ms: u64) {
    let server = server(move |next| {
        let mut peer = next();
        thread::sleep(Duration::from_millis(ms));
        peer.welcomes(script());
    });
    assert!(Client::connect(server.place(), soon()).is_ok());
    server.serves.join().unwrap();
}
/// Whoever is impatient stops the same wait twice, and not the next one, too.
#[test]
fn a_second_stop_is_for_the_same_wait() {
    let (is_asked, was_asked) = channel();
    let (may_end, ends) = channel();
    let server = server(move |next| {
        let mut peer = next();
        peer.welcomes(script());
        let asked = peer.hears().unwrap();
        is_asked.send(()).unwrap();
        let _cancel = peer.hears().unwrap();
        is_asked.send(()).unwrap();
        ends.recv_timeout(SOON).unwrap();
        peer.answers(&asked, json!({ "state": "final", "answer": { "end": "refused", "refusal": { "code": "cancelled", "message": "x" } } }));
        let next = [peer.hears().unwrap(), peer.hears().unwrap()].into_iter().find(|it| it["type"] == "command").unwrap();
        peer.is_done(&next, json!({}));
        peer.hears()
    });
    let mut client = server.client();
    let stopper = client.stopper();
    thread::scope(|scope| {
        let waits = scope.spawn(|| client.call(close(1), soon()));
        for _ in 0..2 {
            was_asked.recv_timeout(SOON).unwrap();
            stopper.stop();
        }
        // (so that it is heard while the end of the cancelled one is waited for)
        thread::sleep(Duration::from_millis(50));
        may_end.send(()).unwrap();
        assert_eq!(waits.join().unwrap().unwrap_err(), Unanswered { fate: Fate::Stopped, why: Why::Stopped });
    });
    assert!(matches!(client.call(close(2), soon()), Ok(Answer::Done(_))));
}

/// Whoever listens late, or is asked for something, or hears what it knows already.
#[test]
fn what_isnt_for_this_program_does_no_harm() {
    let server = server(|next| {
        let mut peer = next();
        peer.welcomes(script());
        let first = peer.hears().unwrap();
        peer.is_done(&first, json!({}));
        let _received = peer.hears().unwrap();
        let second = peer.hears().unwrap();
        // The answer before, once more; something of a later build; an unknown kind of frame; and a call.
        peer.serial -= 1;
        peer.is_done(&first, json!({}));
        peer.says(json!({ "type": "from.the.future", "x": 1 }));
        let _ = peer.link.write_all(b"\x09\0\0\0\xc8\x01\0\0\0x");
        peer.says(json!({ "type": "toast", "text": "x", "tone": "info" }));
        peer.says(json!({ "type": "call", "call": 5, "what": { "do": "set_title", "title": "x" } }));
        let answer = peer.hears().unwrap();
        peer.is_done(&second, json!({}));
        answer
    });
    let mut client = server.client();
    assert!([1, 2].map(|tab| client.call(close(tab), soon())).iter().all(|it| matches!(it, Ok(Answer::Done(_)))));
    let answer = server.serves.join().unwrap();
    assert_eq!((&answer["type"], &answer["call"], &answer["answer"]["refusal"]["code"]), (&json!("answer"), &json!(5), &json!("unsupported")));
}

/// Fifteen megabytes in pieces of a few kilobytes. A reader that looked at all of it again with each piece would take minutes.
#[test]
fn a_reply_of_many_megabytes_is_looked_at_once() {
    let long = "x".repeat(15 << 20);
    let its = long.clone();
    let server = server(move |next| {
        let mut peer = next();
        peer.welcomes(script());
        let asked = peer.hears().unwrap();
        let result = json!({ "state": "final", "answer": { "end": "ok", "reply": { "x": its } } });
        let message = json!({ "type": "result", "id": asked["id"], "serial": 1, "needs": { "epoch": "1", "rev": 1 }, "result": result }).to_string();
        let mut bytes = vec![];
        Frame::Message(message.as_bytes()).write(&mut bytes);
        bytes.chunks(4 << 10).for_each(|piece| peer.link.write_all(piece).unwrap());
        // And a text, whose pieces come between two halves of nothing.
        let asked = [peer.hears().unwrap(), peer.hears().unwrap()].into_iter().find(|it| it["type"] == "command").unwrap();
        peer.serial = 1;
        peer.is_done(&asked, json!({ "with": "disk", "rev": 1, "text": Streamed::new(Channel::MIN, its.as_bytes()) }));
        deckhand_protocol::stream::pieces(its.as_bytes()).for_each(|(offset, bytes)| peer.sends(&Frame::Data { channel: Channel::MIN, offset, bytes }));
        peer.sends(&Frame::Close { channel: Channel::MIN });
        peer.hears()
    });
    let mut client = server.client();
    let Ok(Answer::Done(it)) = client.call_any(close(1).into(), soon()) else { panic!() };
    assert!(it.reply.text().len() > long.len());
    assert!(matches!(client.call(compare(), soon()), Ok(Answer::Done(it)) if it.text == LongText::Here(long)));
}
