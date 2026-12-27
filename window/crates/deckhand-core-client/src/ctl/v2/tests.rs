use std::io::Read;
use std::os::unix::net::UnixListener;
use std::sync::mpsc::{Receiver, channel};
use std::thread;

use deckhand_os::places::Folders;
use deckhand_protocol::earlier::{Earlier, read_earlier};
use deckhand_protocol::environment::{SOCKET, TOKEN};
use deckhand_protocol::hello::{FirstMessage, read_hello};
use deckhand_protocol::message::read_client;
use serde_json::json;
use tempfile::TempDir;

use super::*;
use crate::gate::{Gate, Look, check};
use crate::program;
use crate::run::Variables;

/// What is still to come after this never comes.
const SOON: Duration = Duration::from_millis(500);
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
            let _ = socket.set_write_timeout(Some(SOON));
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
        let code = Ctl { own: self.at("core.sock"), dial: &mut |path| sock::connect(path), start, check, welcome: SOON, answer }.run(&args, &env, &mut out, &mut err);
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
        // (whoever has gone needn't hear it)
        let _ = self.is_heard(&message);
        message
    }
    fn is_heard(&mut self, message: &Value) -> bool {
        let (text, mut bytes) = (message.to_string(), vec![]);
        Frame::Message(text.as_bytes()).write(&mut bytes);
        self.socket.write_all(&bytes).is_ok()
    }
    /// Something happens all the time, as long as somebody hears it. (Far longer than a test waits, and not for ever.)
    fn never_stops(&mut self) {
        let begin = Instant::now();
        while begin.elapsed() < 2 * SOON && self.is_heard(&tick(1)) {}
    }
    fn welcomes(&mut self) -> Vec<u8> {
        self.welcomes_again(None)
    }
    fn welcomes_again(&mut self, up_to: Option<u64>) -> Vec<u8> {
        let hello = self.hears_bytes().unwrap();
        let FirstMessage::Hello { hello: said, .. } = read_hello(&hello) else { panic!("no hello") };
        assert!(matches!(said.client, Client::Program(ProgramHello { token }) if token.reveal() == "hunter2") && said.run.is_some());
        let core = json!({ "machine": "0123456789abcdef", "name": "x", "epoch": "1", "os": "x", "arch": "x", "managed": false });
        let mut msg = json!({ "type": "welcome", "protocol": 2, "core": core, "store_epoch": "0000000000000001", "caller": { "kind": "script" }, "commands": ["tab.close"] });
        if let Some(up_to) = up_to {
            msg["again"] = json!({ "after": 0, "up_to": up_to });
        }
        self.says(msg);
        hello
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
        self.says(tick(seq))
    }
    fn ends(&mut self) -> Value {
        self.says(json!({ "type": "refused", "protocol": { "speaks": 2, "accepts": 2 }, "refusal": refusal() }))
    }
}
fn tick(seq: u64) -> Value {
    json!({ "type": "event", "place": { "epoch": "1", "seq": seq }, "at": 0, "what": { "event": "core.tick" } })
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
    let did = place.ctl(&["--wait", "500", r#"{"type":"events.subscribe"}"#, CLOSE, CLOSE], None, &mut never);
    assert_eq!((did.code, did.err.as_str()), (0, ""));
    assert_eq!(did.out, core.recv_timeout(SOON).unwrap());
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
    assert_eq!((did.code, did.out.len(), core.recv_timeout(SOON)), (0, 1, Ok(true)));
    assert!(begin.elapsed() >= Duration::from_millis(100));
}

#[test]
fn a_core_that_never_stops_sending_holds_nobody_up() {
    for (args, code, answer) in [(&["--wait", "50"][..], 0, SOON), (&[CLOSE], 1, Duration::from_millis(50))] {
        let place = Place::new();
        let _core = place.core("core.sock", |core| (core.welcomes(), core.never_stops()));
        let begin = Instant::now();
        let did = place.within(answer, args, None, &mut never, |socket| Ok(peer_read(socket)));
        assert!(begin.elapsed() < SOON, "{args:?}: {:?}", begin.elapsed());
        assert_eq!(did.code, code, "{args:?}: {}", did.err);
    }
}

#[test]
fn a_whole_request_is_sent_as_it_is_by_the_run_that_its_id_names() {
    let whole = |id: &str| format!(r#"{{ "id": "{id}", "type": "command", "command": {CLOSE} }}"#);
    let ids = ["req_0000000000000001_00000000000000a1_7", "req_0000000000000001_00000000000000a1_8"];
    let place = Place::new();
    let core = place.core("core.sock", |core| {
        let hello: Value = serde_json::from_slice(&core.welcomes()).unwrap();
        let first = core.hears_bytes().unwrap();
        let to = serde_json::from_slice(&first).unwrap();
        core.answers(&to, json!({ "state": "final", "answer": done() }));
        let second = core.hears();
        core.answers(&second, json!({ "state": "final", "answer": refused() }));
        (hello["run"]["id"].clone(), String::from_utf8(first).unwrap())
    });
    let did = place.ctl(&[&whole(ids[0]), &whole(ids[1])], None, &mut never);
    assert_eq!((did.code, did.err.as_str()), (1, ""), "the second is refused");
    assert_eq!(did.out.iter().map(|it| it["id"].as_str().unwrap()).collect::<Vec<_>>(), ids);
    assert_eq!(core.recv_timeout(SOON).unwrap(), (json!("00000000000000a1"), whole(ids[0])));

    // nobody could be answered, or the core would end the link, or give the answer of an old one: nobody even connects
    let place = Place::new();
    let other = whole("req_0000000000000001_00000000000000a2_9");
    let none = format!(r#"{{"type":"command","command":{CLOSE}}}"#);
    for args in [&[none.as_str()][..], &[&whole("c1")], &[&whole(ids[0]), &other], &[&whole(ids[0]), CLOSE]] {
        let did = place.ctl(args, None, &mut never);
        assert!(did.code == 1 && did.err.lines().count() == 1 && did.out.is_empty(), "{args:?}: {}", did.err);
    }

    // a replayed answer up to `welcome.again.up_to` is printed but never mistaken for the new retry's reply
    let place = Place::new();
    let _core = place.core("core.sock", move |core| {
        core.welcomes_again(Some(1));
        let replayed = json!({ "id": ids[0] });
        core.answers(&replayed, json!({ "state": "final", "answer": refused() }));
        let retry = core.hears();
        core.answers(&retry, json!({ "state": "final", "answer": done() }));
    });
    let did = place.ctl(&[&whole(ids[0])], None, &mut never);
    assert_eq!((did.code, did.out.len(), did.err.as_str()), (0, 2, ""), "old replay refused, new retry succeeded");
    assert_eq!(did.out[0]["serial"], json!(1));
    assert_eq!(did.out[1]["serial"], json!(2));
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
        let did = place.ctl(&["--wait", "500", CLOSE], None, &mut never);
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
fn a_core_that_does_not_welcome_it_is_given_up() {
    let place = Place::new();
    let _core = place.core("core.sock", |core| (core.hears_bytes(), core.hears_bytes()));
    let (mut err, begin) = (vec![], Instant::now());
    let ctl = Ctl { own: place.at("core.sock"), dial: &mut |path| sock::connect(path), start: &mut never, check: |socket| Ok(peer_read(socket)), welcome: Duration::from_millis(50), answer: SOON };
    let code = ctl.run(&[CLOSE.into()], &Env::fixed(false, &[(TOKEN, "hunter2")]), &mut vec![], &mut err);
    assert_eq!((code, String::from_utf8(err).unwrap().as_str()), (1, "deckhand --ctl: no welcome from Deckhand in time\n"));
    assert!(begin.elapsed() < SOON);
}

#[test]
fn whoever_does_not_pass_the_check_is_sent_nothing() {
    let place = Place::new();
    for name in ["core.sock", "other.sock"] {
        let core = place.core(name, |core| core.socket.read(&mut [0]).unwrap());
        let did = place.within(SOON, &[CLOSE], Some(name), &mut never, |_| Err("a stranger".into()));
        assert_eq!((did.code, did.err.as_str(), core.recv_timeout(SOON)), (1, "deckhand --ctl: a stranger\n", Ok(0)));
    }
}

#[test]
fn only_its_own_core_is_started_and_only_if_there_is_none() {
    let place = Place::new();
    let did = place.ctl(&[CLOSE], Some("other.sock"), &mut never);
    assert!(did.code == 1 && did.err.contains("cannot connect to") && did.err.contains("other.sock"), "{}", did.err);
    let did = place.ctl(&[CLOSE], None, &mut || Err("it has no core".into()));
    assert_eq!((did.code, did.err.as_str()), (1, "deckhand --ctl: cannot start Deckhand's core: it has no core\n"));

    // it says that it started one, and nobody is there
    let mut starts = 0;
    let did = place.ctl(&[CLOSE], None, &mut || {
        starts += 1;
        Ok(())
    });
    assert!(did.code == 1 && starts == 1 && did.err.contains("Deckhand's core was started, and doesn't answer at "), "{}", did.err);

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
    let ctl = Ctl { own: place.at("core.sock"), dial: &mut |_| panic!("it connects"), start: &mut never, check: |_| Err("".into()), welcome: SOON, answer: SOON };
    assert_eq!(ctl.run(&[CLOSE.into()], &Env::fixed(false, &[]), &mut out, &mut err), 2);
    assert!(String::from_utf8(err).unwrap().contains("DECKHAND_TOKEN must be set"));
}

/// macOS says so of one that too many wait for: to start another then could change the version of the one that runs.
#[test]
fn a_core_that_is_only_busy_is_not_started_again() {
    for refuses in [1, REFUSED_TRIES] {
        let place = Place::new();
        let _core = place.core("core.sock", Core::welcomes);
        let (mut dials, mut err) = (0, vec![]);
        let mut dial = |path: &Path| {
            dials += 1;
            if dials <= refuses { Err(ErrorKind::ConnectionRefused.into()) } else { sock::connect(path) }
        };
        let ctl = Ctl { own: place.at("core.sock"), dial: &mut dial, start: &mut never, check: |socket| Ok(peer_read(socket)), welcome: SOON, answer: SOON };
        let code = ctl.run(&[], &Env::fixed(false, &[(TOKEN, "hunter2")]), &mut vec![], &mut err);
        assert_eq!((code, dials, String::from_utf8(err).unwrap().as_str()), (0, refuses + 1, ""));
    }
}

#[test]
fn what_an_install_says_is_told_though_the_launch_fails() {
    struct Nothing;
    impl Look for Nothing {
        fn look(&self, _: &Folders) -> Result<Earlier, String> {
            Ok(read_earlier(br#"{"nothing":{}}"#).unwrap())
        }
    }
    let place = Place::new();
    std::fs::write(place.at("deckhand-core"), "").unwrap();
    program::write(&place.at("deckhand-core-serve"), "#!/bin/sh\necho \"$1 says\" >&2\n[ \"$1\" = install ]\n");
    let programs = Programs::of(&place.at("deckhand"), &Variables::new()).unwrap();
    let Gate::Open(at) = check(&Folders { data: place.at("d"), run: place.at("r") }, &Nothing) else { panic!("it is shut") };
    let mut notes = vec![];
    let why = start(&programs, &at, &mut |note| notes.push(note.to_owned())).unwrap_err();
    assert!(notes == ["install says"] && why.contains("launch says"), "{notes:?}, {why}");
}
