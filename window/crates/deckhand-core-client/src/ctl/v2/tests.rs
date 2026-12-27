use std::io::Read;
use std::os::unix::net::UnixListener;
use std::sync::mpsc::{Receiver, channel};
use std::thread;

use deckhand_protocol::environment::{SOCKET, TOKEN};
use deckhand_protocol::hello::{FirstMessage, read_hello};
use deckhand_protocol::message::read_client;
use serde_json::json;
use tempfile::TempDir;

use super::*;

/// What is still to come after this never comes.
const SOON: Duration = Duration::from_secs(20);
const CLOSE: &str = r#"{ "type": "tab.close", "tab": "tab_1" }"#;

/// The folder of a core, and what `--ctl` there said.
struct Place(TempDir);
struct Did {
    code: i32,
    out: Vec<Value>,
    err: String,
}
impl Place {
    fn new() -> Self {
        Self(tempfile::Builder::new().prefix("dh").tempdir_in("/tmp").unwrap())
    }
    fn at(&self, name: &str) -> PathBuf {
        self.0.path().join(name)
    }
    /// A core that plays this on its first link, and what it hands back at the end. It lets nobody wait longer than `SOON`.
    fn core<T: Send + 'static>(&self, name: &str, plays: impl FnOnce(&mut Core) -> T + Send + 'static) -> Receiver<T> {
        let listener = UnixListener::bind(self.at(name)).unwrap();
        let (says, told) = channel();
        thread::spawn(move || {
            let (socket, _) = listener.accept().unwrap();
            // (macOS sets nothing once the other end has gone, and then no read waits)
            let _ = socket.set_read_timeout(Some(SOON));
            let _ = says.send(plays(&mut Core { socket, came: vec![], serial: 0 }));
        });
        told
    }
    fn ctl(&self, args: &[&str], socket: Option<&str>, start: &mut dyn FnMut() -> Result<(), String>) -> Did {
        self.within(SOON, args, socket, start, |socket| Ok(peer_read(socket)))
    }
    fn within(&self, answer: Duration, args: &[&str], socket: Option<&str>, start: &mut dyn FnMut() -> Result<(), String>, check: fn(RawFd) -> Result<Peer, String>) -> Did {
        let socket = socket.map(|name| self.at(name).to_str().unwrap().to_owned());
        let env = Env::fixed(false, &[(TOKEN, "hunter2"), (SOCKET, socket.as_deref().unwrap_or_default())]);
        let args: Vec<_> = args.iter().map(|arg| arg.to_string()).collect();
        let (mut out, mut err) = (vec![], vec![]);
        let code = Ctl { own: self.at("core.sock"), start, check, answer }.run(&args, &env, &mut out, &mut err);
        let out = String::from_utf8(out).unwrap().lines().map(|line| serde_json::from_str(line).unwrap()).collect();
        Did { code, out, err: String::from_utf8(err).unwrap() }
    }
}
fn never() -> Result<(), String> {
    panic!("it is started")
}

struct Core {
    socket: UnixStream,
    came: Vec<u8>,
    serial: u64,
}
impl Core {
    /// `None`: it has hung up.
    fn hears_bytes(&mut self) -> Option<Vec<u8>> {
        loop {
            if let Some((Frame::Message(it), length)) = Frame::split(&self.came, FRAME_BYTES_MAX).unwrap() {
                let it = it.to_vec();
                self.came.drain(..length);
                return Some(it);
            }
            let mut piece = [0; 4096];
            let bytes = self.socket.read(&mut piece).unwrap();
            if bytes == 0 {
                return None;
            }
            self.came.extend_from_slice(&piece[..bytes]);
        }
    }
    /// The next message, which has to be one that the core reads, and nothing after it.
    fn hears(&mut self) -> Value {
        let it = self.hears_bytes().expect("it asks something");
        read_client(&it).unwrap();
        self.socket.set_nonblocking(true).unwrap();
        assert!(self.came.is_empty() && self.socket.read(&mut [0]).is_err(), "it didn't wait for the answer");
        self.socket.set_nonblocking(false).unwrap();
        serde_json::from_slice(&it).unwrap()
    }
    fn says(&mut self, message: Value) -> Value {
        let (text, mut bytes) = (message.to_string(), vec![]);
        Frame::Message(text.as_bytes()).write(&mut bytes);
        // (whoever has gone needn't hear it)
        let _ = self.socket.write_all(&bytes);
        message
    }
    fn welcomes(&mut self) {
        let hello = self.hears_bytes().unwrap();
        let FirstMessage::Hello { hello, .. } = read_hello(&hello) else { panic!("no hello") };
        assert!(matches!(hello.client, Client::Program(ProgramHello { token }) if token.reveal() == "hunter2") && hello.run.is_some());
        let core = json!({ "machine": "0123456789abcdef", "name": "x", "epoch": "1", "os": "x", "arch": "x", "managed": false });
        self.says(json!({ "type": "welcome", "protocol": 2, "core": core, "store_epoch": "0000000000000001", "caller": { "kind": "script" }, "commands": ["tab.close"] }));
    }
    fn answers(&mut self, to: &Value, result: Value) -> Value {
        self.serial += 1;
        self.says(json!({ "type": "result", "id": to["id"], "serial": self.serial, "needs": { "epoch": "1", "rev": 1 }, "result": result }))
    }
    fn finishes(&mut self, to: &Value, answer: Value) -> Value {
        self.serial += 1;
        self.says(json!({ "type": "finished", "id": to["id"], "serial": self.serial, "needs": { "epoch": "1", "rev": 1 }, "answer": answer }))
    }
    fn happens(&mut self, seq: u64) -> Value {
        self.says(json!({ "type": "event", "place": { "epoch": "1", "seq": seq }, "at": 0, "what": { "event": "core.tick" } }))
    }
    fn ends(&mut self) -> Value {
        self.says(json!({ "type": "refused", "protocol": { "speaks": 2, "accepts": 2 }, "refusal": refusal() }))
    }
}
fn refusal() -> Value {
    json!({ "code": "switched_off", "message": "It is so." })
}
fn done() -> Value {
    json!({ "end": "ok", "reply": {} })
}
fn refused() -> Value {
    json!({ "end": "refused", "refusal": refusal() })
}

#[test]
fn it_asks_one_after_the_other_and_prints_all_that_comes() {
    let place = Place::new();
    let core = place.core("core.sock", |core| {
        core.welcomes();
        // (this has no answer to wait for)
        assert_eq!(core.hears_bytes().unwrap(), br#"{"type":"events.subscribe"}"#);
        let first = core.hears();
        assert_eq!(first["command"], serde_json::from_str::<Value>(CLOSE).unwrap());
        let mut said = vec![core.happens(1), core.answers(&first, json!({ "state": "final", "answer": done() }))];
        let second = core.hears();
        assert_ne!(first["id"], second["id"]);
        said.extend([core.answers(&second, json!({ "state": "pending" })), core.happens(2)]);
        // (that of another request is none of this one's)
        said.extend([core.finishes(&first, refused()), core.finishes(&second, done())]);
        // it listens on, and that is over once the core hangs up
        said.push(core.happens(3));
        said
    });
    let did = place.ctl(&["--wait", "20000", r#"{"type":"events.subscribe"}"#, CLOSE, CLOSE], None, &mut never);
    assert_eq!((did.code, did.err.as_str()), (0, ""));
    assert_eq!(did.out, core.recv().unwrap());
}

/// (This is what a time is needed for: nothing ends the link.)
#[test]
fn after_the_last_answer_it_listens_only_as_long_as_it_was_told() {
    let place = Place::new();
    let core = place.core("core.sock", |core| {
        core.welcomes();
        core.happens(1);
        core.hears_bytes().is_none()
    });
    let begin = Instant::now();
    let did = place.ctl(&["--wait", "100"], None, &mut never);
    assert_eq!((did.code, did.out.len(), core.recv()), (0, 1, Ok(true)));
    assert!(begin.elapsed() >= Duration::from_millis(100));
}

#[test]
fn whatever_was_not_done_is_told_by_the_exit_code() {
    // refused, at once or later: what follows is asked all the same
    for later in [false, true] {
        let place = Place::new();
        let _core = place.core("core.sock", move |core| {
            core.welcomes();
            let first = core.hears();
            if later {
                core.answers(&first, json!({ "state": "pending" }));
                core.finishes(&first, refused());
            } else {
                core.answers(&first, json!({ "state": "final", "answer": refused() }));
            }
            let second = core.hears();
            core.answers(&second, json!({ "state": "final", "answer": done() }));
        });
        let did = place.ctl(&[CLOSE, CLOSE], None, &mut never);
        assert_eq!((did.code, did.out.len(), did.err.as_str()), (1, if later { 3 } else { 2 }, ""));
    }
    // the core ends the link: before the welcome, before anything is asked, in place of an answer, while it listens, or silently
    type Plays = fn(&mut Core);
    let ends: [(Plays, &str); 5] = [
        (|core| _ = (core.hears_bytes(), core.ends()), "It is so."),
        (|core| _ = (core.welcomes(), core.ends()), "It is so."),
        (|core| _ = (core.welcomes(), core.hears(), core.ends()), "It is so."),
        (
            |core| {
                core.welcomes();
                let first = core.hears();
                core.answers(&first, json!({ "state": "final", "answer": done() }));
                core.ends();
            },
            "It is so.",
        ),
        (|core| _ = (core.welcomes(), core.hears()), "Deckhand closed the connection"),
    ];
    for (n, (plays, why)) in ends.into_iter().enumerate() {
        let place = Place::new();
        let _core = place.core("core.sock", plays);
        let did = place.ctl(&["--wait", "20000", CLOSE], None, &mut never);
        assert_eq!((did.code, did.err), (1, format!("deckhand --ctl: {why}\n")), "{n}");
    }
    // it says nothing
    let place = Place::new();
    let _core = place.core("core.sock", |core| {
        core.welcomes();
        core.hears_bytes();
        core.hears_bytes()
    });
    let did = place.within(Duration::from_millis(50), &[CLOSE], None, &mut never, |socket| Ok(peer_read(socket)));
    assert_eq!((did.code, did.err.as_str()), (1, "deckhand --ctl: no answer to argument 1 in time\n"));
}

#[test]
fn whoever_does_not_pass_the_check_is_sent_nothing() {
    let place = Place::new();
    for name in ["core.sock", "other.sock"] {
        let core = place.core(name, |core| core.socket.read(&mut [0]).unwrap());
        let did = place.within(SOON, &[CLOSE], Some(name), &mut never, |_| Err("a stranger".into()));
        assert_eq!((did.code, did.err.as_str(), core.recv()), (1, "deckhand --ctl: a stranger\n", Ok(0)));
    }
}

#[test]
fn only_its_own_core_is_started_and_only_if_there_is_none() {
    let place = Place::new();
    let did = place.ctl(&[CLOSE], Some("other.sock"), &mut never);
    assert!(did.code == 1 && did.err.contains("cannot connect to") && did.err.contains("other.sock"), "{}", did.err);
    let did = place.ctl(&[CLOSE], None, &mut || Err("it has no core".into()));
    assert_eq!((did.code, did.err.as_str()), (1, "deckhand --ctl: cannot start Deckhand's core: it has no core\n"));

    // its own, also if a tab's environment names it, through a link too
    std::os::unix::fs::symlink(place.0.path(), place.at("link")).unwrap();
    for named in [None, Some("core.sock"), Some("link/core.sock")] {
        let (mut starts, _) = (0, std::fs::remove_file(place.at("core.sock")));
        let did = place.ctl(&[], named, &mut || {
            starts += 1;
            drop(place.core("core.sock", Core::welcomes));
            Ok(())
        });
        assert_eq!((did.code, starts, did.err.as_str()), (0, 1, ""), "{named:?}");
    }
}

#[test]
fn called_wrongly_it_does_nothing() {
    let place = Place::new();
    for args in [&[CLOSE, "x"][..], &["[]"], &["--wait"], &["--wait", "x", CLOSE], &["--fresh"]] {
        let did = place.ctl(args, None, &mut never);
        assert!(did.code == 2 && did.err.lines().count() == 1, "{args:?}: {}", did.err);
    }
    let (mut out, mut err) = (vec![], vec![]);
    let ctl = Ctl { own: place.at("core.sock"), start: &mut never, check: |_| panic!("it connects"), answer: SOON };
    assert_eq!(ctl.run(&[CLOSE.into()], &Env::fixed(false, &[]), &mut out, &mut err), 2);
    assert!(String::from_utf8(err).unwrap().contains("DECKHAND_TOKEN must be set"));
}
