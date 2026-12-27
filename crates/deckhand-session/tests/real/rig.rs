//! A window for a test, a core that a test plays, and what both need.

use std::{
    collections::BTreeSet,
    fs,
    io::{ErrorKind, Read, Write},
    os::unix::{
        fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt},
        net::{UnixListener, UnixStream},
    },
    path::Path,
    sync::mpsc::{Receiver, Sender, channel},
    thread,
    time::{Duration, Instant},
};

use deckhand_protocol::{
    command::desk::TabClose,
    frame::Frame,
    id::{DocId, RequestId, TabId},
    limits::FRAME_BYTES_MAX,
};
use deckhand_session::{Door, End, LinkIs, News, Seen, Session, Waits};
use deckhand_shown::{CoreIs, Shown};
use deckhand_trust::kernel::peer_read;
use serde_json::{Value, json};
use tempfile::TempDir;

/// What is still to come after this never comes. No test waits for less, or measures who is faster.
pub const SOON: Duration = Duration::from_secs(20);

/// The folder with a core's socket and token.
pub struct Place(pub TempDir);
impl Place {
    pub fn new() -> Self {
        let folder = tempfile::Builder::new().prefix("dh").tempdir_in("/tmp").unwrap();
        fs::DirBuilder::new().mode(0o700).create(folder.path().join("v2")).unwrap();
        let it = Self(folder);
        it.has_token(&"0".repeat(64), 0o600);
        it
    }
    pub fn run(&self) -> std::path::PathBuf {
        self.0.path().canonicalize().unwrap().join("v2")
    }
    pub fn has_token(&self, token: &str, mode: u32) {
        let path = self.run().join("window.token");
        let _ = fs::remove_file(&path);
        // (nobody can read it until it is as it should be, whatever this process takes away from the mode of a new file)
        let mut file = fs::File::options().write(true).create_new(true).mode(0o0).open(path).unwrap();
        file.write_all(token.as_bytes()).unwrap();
        file.set_permissions(fs::Permissions::from_mode(mode)).unwrap();
    }
    pub fn door(&self) -> Door {
        let check = |socket| Ok(peer_read(socket));
        Door { run: self.run(), version: None, check, waits: Waits { again: Duration::from_millis(2), tries: 100_000, ..Waits::default() } }
    }
}

/// What a test waits for: its window has news, or a line came from the bridge.
pub enum Comes {
    Woken,
    Line(Value),
}
pub struct Window {
    pub session: Session,
    pub comes: Receiver<Comes>,
    /// All that it was told, but for the views.
    pub news: Vec<News>,
    pub screen: Screen,
}
/// What a window shows: it goes by the steps alone, and makes one for all that is there at once, but for each link its own
/// (window/src/app/link.rs).
#[derive(Default)]
pub struct Screen {
    shown: Shown,
    /// The documents that whoever only follows the steps knows to be there.
    docs: BTreeSet<DocId>,
    /// The views that came since the last step, and whether whole ones were among them.
    came: u32,
    whole: bool,
    /// How many cores it had, and the most that came between two steps.
    pub cores: u32,
    pub at_once: u32,
}
impl Screen {
    fn steps(&mut self, session: &Session) {
        let (Some(views), Some(welcome)) = (session.views(), session.welcome()) else { return };
        let core = CoreIs::from(welcome);
        let step = self.shown.step(core, views);
        // (a core that was only just welcomed has shown nothing yet)
        if self.shown.core() == Some(core) {
            self.shown.check(views).unwrap();
        } else {
            assert!(step.is_none());
            return;
        }
        if let Some(step) = step {
            assert!(!step.anew || self.whole, "what the core before had is no other core's");
            assert!(!step.anew || step.gone.docs == self.docs, "of another core nothing stays");
            self.docs.retain(|doc| !step.gone.docs.contains(doc));
            assert!(self.docs.is_disjoint(&step.came.docs), "nothing comes twice");
            self.docs.extend(&step.came.docs);
            assert_eq!(self.docs, self.shown.live().docs);
            self.cores += u32::from(step.anew);
        }
        (self.at_once, self.came, self.whole) = (self.at_once.max(self.came), 0, false);
    }
}
impl Window {
    pub fn new(door: Door) -> Self {
        let (sender, comes) = channel();
        Self::with(door, sender, comes)
    }
    pub fn with(door: Door, sender: Sender<Comes>, comes: Receiver<Comes>) -> Self {
        let mut session = Session::new(door, move || drop(sender.send(Comes::Woken)));
        session.start();
        Self { session, comes, news: vec![], screen: Screen::default() }
    }
    pub fn takes(&mut self) {
        while let Some(news) = self.session.news() {
            if let News::Views(seen) = news {
                self.screen.came += 1;
                self.screen.whole |= matches!(seen, Seen::All);
                let core = CoreIs::from(self.session.welcome().expect("whoever sent them was welcomed"));
                self.screen.shown.came(core, if let Seen::Moved(moved) = seen { Some(moved) } else { None });
            } else {
                if matches!(news, News::Link(_)) {
                    self.screen.steps(&self.session);
                }
                self.news.push(news);
            }
        }
        self.screen.steps(&self.session);
    }
    /// Takes its news until something is so.
    #[track_caller]
    pub fn until(&mut self, is_so: impl Fn(&Self) -> bool) {
        let until = Instant::now() + SOON;
        loop {
            self.takes();
            if is_so(self) {
                return;
            }
            let left = until.saturating_duration_since(Instant::now());
            assert!(self.comes.recv_timeout(left).is_ok(), "it never came: {:?}, {:#?}", self.session.link(), self.news);
        }
    }
    /// Takes its news while somebody else does something.
    pub fn while_it<T: Send>(&mut self, does: impl FnOnce() -> T + Send) -> T {
        thread::scope(|scope| {
            let does = scope.spawn(does);
            while !does.is_finished() {
                self.takes();
                let _ = self.comes.recv_timeout(Duration::from_millis(5));
            }
            self.takes();
            does.join().unwrap()
        })
    }
    #[track_caller]
    pub fn is_live(&mut self) {
        self.until(|it| *it.session.link() == LinkIs::Live);
    }
    pub fn end_of(&self, id: RequestId) -> Option<&End> {
        let mut all = self.news.iter().filter_map(|it| if let News::Ended { id: of, end } = it { (*of == id).then_some(end) } else { None });
        let end = all.next();
        assert!(all.next().is_none(), "it ended twice");
        end
    }
}

/// A core that a test plays.
pub struct Listens {
    listener: UnixListener,
    pub place: Place,
}
impl Listens {
    pub fn new() -> Self {
        let place = Place::new();
        Self { listener: UnixListener::bind(place.run().join("core.sock")).unwrap(), place }
    }
    pub fn window(&self) -> Window {
        Window::new(self.place.door())
    }
    pub fn peer(&self) -> Peer {
        // (whoever waits here for ever would hang)
        self.listener.set_nonblocking(true).unwrap();
        let until = Instant::now() + SOON;
        let link = loop {
            match self.listener.accept() {
                Ok((link, _)) => break link,
                Err(_) => assert!(Instant::now() < until, "nobody dialled"),
            }
            thread::sleep(Duration::from_millis(1));
        };
        link.set_nonblocking(false).unwrap();
        // (macOS refuses it if the window has hung up by now. Then a read ends at once anyway)
        let _ = link.set_read_timeout(Some(SOON));
        Peer { link, came: vec![], serial: 0 }
    }
    pub fn nobody_dials(&self) -> bool {
        self.listener.set_nonblocking(true).unwrap();
        self.listener.accept().is_err_and(|e| e.kind() == ErrorKind::WouldBlock)
    }
    /// The next link, as far as it is live. (Its owner has to take the news.)
    pub fn welcomes(&self) -> (Peer, Vec<Value>) {
        let mut peer = self.peer();
        let hello = peer.hears();
        assert_eq!(hello["type"], "hello");
        let mut said = vec![hello, peer.welcome(json!(null))];
        while said.last().unwrap()["type"] != "view.subscribe" {
            said.push(peer.hears());
        }
        peer.shows();
        (peer, said)
    }
}
/// One link, from its side.
pub struct Peer {
    pub link: UnixStream,
    came: Vec<u8>,
    pub serial: u32,
}
/// A frame from the window that isn't a message: its kind, its offset and its bytes.
pub enum Said {
    Message(Value),
    Typed { by_itself: bool, offset: u64, bytes: Vec<u8> },
    Other(String),
}
impl Peer {
    /// `None`: the window has closed the link.
    pub fn next(&mut self) -> Option<Said> {
        loop {
            if let Some((frame, length)) = Frame::split(&self.came, FRAME_BYTES_MAX).unwrap() {
                let said = match frame {
                    Frame::Message(message) => Said::Message(serde_json::from_slice(message).unwrap()),
                    Frame::Data { offset, bytes, .. } => Said::Typed { by_itself: false, offset, bytes: bytes.into() },
                    Frame::Report { offset, bytes, .. } => Said::Typed { by_itself: true, offset, bytes: bytes.into() },
                    other => Said::Other(format!("{other:?}")),
                };
                self.came.drain(..length);
                return Some(said);
            }
            let mut piece = [0; 4096];
            match self.link.read(&mut piece).unwrap_or(0) {
                0 => return None,
                bytes => self.came.extend_from_slice(&piece[..bytes]),
            }
        }
    }
    #[track_caller]
    pub fn hears(&mut self) -> Value {
        match self.next() {
            Some(Said::Message(it)) => it,
            Some(Said::Other(it)) => panic!("{it}"),
            _ => panic!("no message came"),
        }
    }
    /// The next message of this type.
    #[track_caller]
    pub fn hears_a(&mut self, kind: &str) -> Value {
        loop {
            let it = self.hears();
            if it["type"] == kind {
                return it;
            }
        }
    }
    pub fn sends(&mut self, frame: &Frame<'_>) {
        let mut bytes = vec![];
        frame.write(&mut bytes);
        let _ = self.link.write_all(&bytes);
    }
    pub fn says(&mut self, message: Value) {
        self.sends(&Frame::Message(message.to_string().as_bytes()));
    }
    /// `again`: from where the answers come again.
    pub fn welcome(&mut self, again: Value) -> Value {
        let core = json!({ "machine": "0123456789abcdef", "name": "x", "epoch": "1", "os": "x", "arch": "x", "managed": false });
        let mut welcome = json!({ "type": "welcome", "protocol": 2, "core": core, "store_epoch": "0000000000000001", "caller": { "kind": "user_here" }, "commands": ["tab.close"] });
        if !again.is_null() {
            welcome["again"] = again;
        }
        self.says(welcome.clone());
        welcome
    }
    /// All views there are, and they are empty.
    pub fn shows(&mut self) {
        self.says(json!({ "type": "view.full", "at": { "epoch": "1", "rev": 1 }, "views": { "docs": {} } }));
    }
    pub fn answers(&mut self, to: &Value, result: Value) {
        self.serial += 1;
        self.says(json!({ "type": "result", "id": to["id"], "serial": self.serial, "needs": { "epoch": "1", "rev": 1 }, "result": result }));
    }
    pub fn is_done(&mut self, to: &Value, reply: Value) {
        self.answers(to, json!({ "state": "final", "answer": { "end": "ok", "reply": reply } }));
    }
    pub fn refuses_the_link(&mut self, code: &str) {
        self.says(json!({ "type": "refused", "protocol": { "speaks": 2, "accepts": 2 }, "refusal": { "code": code, "message": "It is so." } }));
    }
    pub fn calls(&mut self, call: u32, what: Value) {
        self.says(json!({ "type": "call", "call": call, "what": what }));
    }
}

pub fn close(tab: u64) -> TabClose {
    TabClose { tab: TabId::here(tab), comments: None, unsaved: None }
}

/// Something that was built beside this program, by `cargo build -p PACKAGE`.
pub fn program(name: &str, package: &str) -> std::path::PathBuf {
    let this = std::env::current_exe().unwrap();
    let program = this.parent().and_then(Path::parent).unwrap().join(name);
    let sources = fs::read_to_string(program.with_extension("d")).unwrap_or_default();
    let changed = |path: &Path| fs::metadata(path).and_then(|about| about.modified()).ok();
    let is_old = sources.split_whitespace().skip(1).any(|source| changed(Path::new(source)) > changed(&program));
    assert!(!sources.is_empty() && !is_old, "these tests need {}, and it is missing or older than its sources: run `cargo build -p {package}`", program.display());
    program
}
