//! The core's end of a window's link, for tests: the test plays it, message by message.

use std::io::{ErrorKind, Read as _, Write as _};
use std::os::unix::fs::OpenOptionsExt as _;
use std::os::unix::net::{UnixListener, UnixStream};

use deckhand_core_client::gate::{Gate, check};
use deckhand_core_client::paths::folders;
use deckhand_core_client::programs::Programs;
use deckhand_os::places;
use deckhand_protocol::frame::Frame;
use deckhand_protocol::limits::FRAME_BYTES_MAX;
use deckhand_session::{Door, LinkIs, Waits};
use deckhand_trust::kernel::peer_read;

use super::link::door;
use super::tests::{draw, open_app_from};
use super::*;
use crate::{Desk, program};

/// What is still to come after this never comes.
pub const SOON: Duration = Duration::from_secs(20);

/// A window whose core's program is a script that writes down what it is asked, and whose core the test plays.
pub struct Window {
    pub cx: HeadlessAppContext,
    pub handle: AnyWindowHandle,
    pub view: Entity<DeckhandApp>,
    pub listener: UnixListener,
    pub place: tempfile::TempDir,
}
pub struct Peer {
    pub link: UnixStream,
    pub came: Vec<u8>,
}

impl Window {
    /// `does`: what that program does when it is asked to start a core, or to go back to the one before.
    pub fn new(does: &str, defaults: &Path) -> Self {
        let (window, desk) = Self::of(does, defaults);
        window.begins(desk)
    }
    pub fn of(does: &str, defaults: &Path) -> (Self, Desk) {
        Self::with(open_app_from(defaults, Launch::None, None, WINDOW_MIN), does)
    }
    pub fn with(app: (HeadlessAppContext, AnyWindowHandle, Entity<DeckhandApp>), does: &str) -> (Self, Desk) {
        let place = tempfile::Builder::new().prefix("dh").tempdir_in("/tmp").unwrap();
        let at = |name: &str| place.path().join(name);
        std::fs::create_dir(at("app")).unwrap();
        std::fs::create_dir(at("home")).unwrap();
        std::fs::write(at("app/deckhand-core"), "").unwrap();
        let script = format!("#!/bin/sh\ncd '{}'\n[ $1 = import-v1 ] && echo '{{\"nothing\":{{}}}}' && exit\necho $1 >> asked\n{does}\n", place.path().display());
        program::write(&at("app/deckhand-core-serve"), &script);
        let programs = Programs::of(&at("app/deckhand"), &[("PATH".to_owned(), "/usr/bin:/bin".into())].into()).unwrap();
        let folders = folders(&Env::fixed(true, &[("HOME", at("home").to_str().unwrap())])).unwrap();
        let Gate::Open(checked) = check(&folders, &programs) else { panic!("it is shut") };
        let run = places::run_v2(checked.run());
        std::fs::create_dir_all(&run).unwrap();
        std::fs::File::options().write(true).create_new(true).mode(0o600).open(run.join("window.token")).unwrap().write_all("a".repeat(64).as_bytes()).unwrap();
        let listener = UnixListener::bind(run.join("core.sock")).unwrap();
        listener.set_nonblocking(true).unwrap();
        let (cx, handle, view) = app;
        (Self { cx, handle, view, listener, place }, Desk { at: checked, programs })
    }
    pub fn begins(mut self, desk: Desk) -> Self {
        let door = Self::door(&desk);
        self.cx.update(|cx| self.view.update(cx, |v, cx| v.has_core(desk, door, cx)));
        self
    }
    pub fn door(desk: &Desk) -> Door {
        // (a test's own process isn't signed as the core is: tests/scripts/window-signed-attach.sh)
        Door { check: |socket| Ok(peer_read(socket)), waits: Waits { again: Duration::from_millis(2), ..Waits::default() }, ..door(desk) }
    }
    pub fn asked(&self) -> Vec<String> {
        std::fs::read_to_string(self.place.path().join("asked")).unwrap_or_default().lines().map(str::to_owned).collect()
    }
    #[track_caller]
    pub fn until<T>(&mut self, mut is_so: impl FnMut(&mut Self) -> Option<T>) -> T {
        let until = Instant::now() + SOON;
        loop {
            self.cx.run_until_parked();
            if let Some(it) = is_so(self) {
                return it;
            }
            assert!(Instant::now() < until, "it never came: {:?}", self.cx.read_entity(&self.view, |v, _| v.connection.clone()));
            std::thread::yield_now();
        }
    }
    #[track_caller]
    pub fn is(&mut self, state: &str) -> String {
        self.until(|w| {
            w.cx.read_entity(&w.view, |v, _| {
                let (now, why) = v.connection.said();
                (now == state).then(|| why.to_owned())
            })
        })
    }
    #[track_caller]
    pub fn peer(&mut self) -> Peer {
        let link = self.until(|w| w.listener.accept().ok()).0;
        link.set_nonblocking(true).unwrap();
        Peer { link, came: vec![] }
    }
    pub fn nobody_dials(&mut self) -> bool {
        self.cx.run_until_parked();
        let ended = self.cx.read_entity(&self.view, |v, _| v.core.as_ref().is_some_and(|c| matches!(c.session.link(), LinkIs::Ended(_))));
        ended && self.listener.accept().is_err_and(|e| e.kind() == ErrorKind::WouldBlock)
    }
    /// The next message. `None`: the window has hung up.
    #[track_caller]
    pub fn hears(&mut self, peer: &mut Peer) -> Option<Value> {
        self.until(|_| {
            if let Some((frame, length)) = Frame::split(&peer.came, FRAME_BYTES_MAX).unwrap() {
                let Frame::Message(message) = frame else { panic!("{frame:?}") };
                let message = serde_json::from_slice(message).unwrap();
                peer.came.drain(..length);
                return Some(Some(message));
            }
            let mut piece = [0; 4096];
            match peer.link.read(&mut piece) {
                Err(e) if e.kind() == ErrorKind::WouldBlock => return None,
                Ok(0) | Err(_) => return Some(None),
                Ok(bytes) => peer.came.extend_from_slice(&piece[..bytes]),
            }
            None
        })
    }
    /// A link, once it is live, and what the window had said by then.
    #[track_caller]
    pub fn welcomes(&mut self) -> (Peer, Vec<Value>) {
        let mut peer = self.peer();
        let mut said = vec![self.hears(&mut peer).unwrap()];
        assert_eq!((&said[0]["type"], &said[0]["client"]["token"]), (&json!("hello"), &json!("a".repeat(64))), "{said:?}");
        let core = json!({ "machine": "0123456789abcdef", "name": "x", "epoch": "1", "os": "x", "arch": "x", "managed": false, "version": "2.0.0" });
        peer.says(json!({ "type": "welcome", "protocol": 2, "core": core, "store_epoch": "0000000000000001", "caller": { "kind": "user_here" }, "commands": [] }));
        while said.last().unwrap()["type"] != "view.subscribe" {
            said.push(self.hears(&mut peer).unwrap());
        }
        peer.says(json!({ "type": "view.full", "at": { "epoch": "1", "rev": 1 }, "views": { "projects": {}, "sessions": {}, "panes": {} } }));
        assert_eq!(self.is("connected"), "2.0.0");
        (peer, said)
    }
    pub fn runs(&mut self, action: &str) {
        self.cx.update(|cx| self.view.update(cx, |v, cx| v.run_action(deckhand_kit::action(action).unwrap(), None, cx)));
        draw(&mut self.cx, self.handle);
    }
    pub fn toasts(&mut self) -> usize {
        self.cx.update_window(self.handle, |_, window, cx| gpui_kit::component::WindowExt::notifications(window, cx).len()).unwrap()
    }
}
impl Peer {
    pub fn says(&mut self, message: Value) {
        let mut bytes = vec![];
        Frame::Message(message.to_string().as_bytes()).write(&mut bytes);
        self.link.write_all(&bytes).unwrap();
    }
    pub fn refuses(&mut self, code: &str) {
        self.says(json!({ "type": "refused", "protocol": { "speaks": 2, "accepts": 2 }, "refusal": { "code": code, "message": "It is so." } }));
    }
}

/// The same end once the window is somebody else's.
pub struct Core {
    peer: Peer,
    rev: u64,
    serial: u64,
    calls: u64,
    _listener: UnixListener,
    _place: tempfile::TempDir,
}
impl Core {
    pub fn new(peer: Peer, listener: UnixListener, place: tempfile::TempDir) -> Self {
        Self { peer, rev: 1, serial: 0, calls: 0, _listener: listener, _place: place }
    }
    /// It shows these views, and no others.
    pub fn shows(&mut self, views: &Value) {
        drop(serde_json::from_value::<Views>(views.clone()).expect("the protocol has such views"));
        self.rev += 1;
        self.peer.says(json!({ "type": "view.full", "at": { "epoch": "1", "rev": self.rev }, "views": views }));
    }
    /// The end of this request.
    pub fn ends(&mut self, asked: &Value, answer: Value) {
        self.answers(asked, json!({ "state": "final", "answer": answer }));
    }
    pub fn answers(&mut self, asked: &Value, result: Value) {
        self.serial += 1;
        self.peer.says(json!({ "type": "result", "id": asked["id"], "serial": self.serial, "needs": { "epoch": "1", "rev": self.rev }, "result": result }));
    }
    pub fn says(&mut self, message: Value) {
        self.peer.says(message);
    }
    /// Everything that the window has said by now, and it has heard everything from here.
    pub fn hears(&mut self, cx: &mut HeadlessAppContext) -> Vec<Value> {
        self.calls += 1;
        self.peer.says(json!({ "type": "call", "call": self.calls, "what": { "do": "copy_text", "text": "x" } }));
        let mut said = vec![];
        let until = Instant::now() + SOON;
        loop {
            cx.run_until_parked();
            while let Some(message) = self.peer.has() {
                if message["type"] == "answer" && message["call"] == self.calls {
                    return said;
                }
                if message["type"] != "received" {
                    said.push(message);
                }
            }
            assert!(Instant::now() < until, "it never answered");
            std::thread::yield_now();
        }
    }
}
impl Peer {
    /// The next message, if all of it is here.
    fn has(&mut self) -> Option<Value> {
        let mut piece = [0; 4096];
        while let Ok(bytes @ 1..) = self.link.read(&mut piece) {
            self.came.extend_from_slice(&piece[..bytes]);
        }
        let (frame, length) = Frame::split(&self.came, FRAME_BYTES_MAX).unwrap()?;
        let Frame::Message(message) = frame else { panic!("{frame:?}") };
        let message = serde_json::from_slice(message).unwrap();
        self.came.drain(..length);
        Some(message)
    }
}
