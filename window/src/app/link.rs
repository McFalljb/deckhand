//! The window's one link with the core. First the core that this app brings along is installed and running, which its own program
//! does ([`crate::Desk`]); then the [`Session`] dials, and comes back by itself after a loss.
//!
//! What the core says goes to whoever shows it. The screens that aren't moved to it yet have no link at all: they show nothing
//! of the core's, and what the user asks of them is refused with [`NOT_YET`].

use deckhand_os::places::{self, Choice as ChosenCores};
use deckhand_protocol::command::agents::Tone as Said;
use deckhand_protocol::error::{ErrorCode, Refusal};
use deckhand_protocol::message::{CallWhat, CoreMessage, PaneRoom};
use deckhand_protocol::text::Line;
use deckhand_protocol::view::Views;
use deckhand_session::{Door, LinkIs, News, Over, Seen, Session, Waits};
use deckhand_trust::core_peer_check;

use super::*;
use crate::Desk;
use crate::surfaces::pane_sizes::PaneSizes;

pub(super) const NOT_YET: &str = "This part of Deckhand can't talk to the new background core yet";
/// So much news is taken before the window is drawn again.
const NEWS_AT_ONCE: usize = 256;
/// The tabs above a pane's terminal, in points (STRIP in window/defaults/panels/work/main.js; `Shell::room_of_one`).
const STRIP: f64 = 36.0;

pub(super) struct Core {
    desk: Arc<Desk>,
    session: Session,
    sizes: PaneSizes,
    /// What was chosen when the user was asked whether to go back to the core before it.
    shown: Option<ChosenCores>,
    /// Has the news looked at soon.
    wake: async_channel::Sender<()>,
    _follows: Task<()>,
    /// A core is installed and started now.
    _starts: Option<Task<()>>,
}

pub(super) fn door(desk: &Desk) -> Door {
    Door { run: places::run_v2(desk.at.run()), version: Line::new(os::app_version()).ok().filter(|it| !it.as_str().is_empty()), check: core_peer_check, waits: Waits::default() }
}

impl Desk {
    /// Has a core run: this app's, or, if the user turns away from what was `shown`, the one before that. What the programs said
    /// of it is for the user.
    fn starts(&self, shown: Option<&ChosenCores>) -> Result<Vec<String>, String> {
        let chosen = match shown {
            Some(shown) => Ok(self.programs.use_previous(&self.at, shown)?),
            None => self.programs.install(&self.at),
        };
        // (one that can't be installed, as on a full disk, leaves the one that was chosen before)
        let (told, why) = chosen.map_or_else(|why| (why.clone(), why), |told| (told.notes, String::new()));
        let launched = self.programs.launch(&self.at).map_err(|launch| [why, launch].into_iter().filter(|why| !why.is_empty()).collect::<Vec<_>>().join("\n"))?;
        Ok([told, launched.notes].into_iter().filter(|notes| !notes.is_empty()).collect())
    }
}

impl CoreSnapshot {
    fn of(views: &Views, fulls: u64) -> Self {
        let projects = views.projects.iter().flat_map(|projects| projects.0.values());
        let sessions = views.sessions.as_ref().map_or(0, |sessions| sessions.0.len());
        Self {
            fulls,
            selector_count: views.there().len(),
            workspace_count: projects.clone().count(),
            workspace_names: projects.take(5).map(|project| project.name.to_string()).collect(),
            session_count: sessions as u64,
            open_session_count: sessions,
            left_open: views.navigation.as_ref().is_none_or(|it| it.left_open),
            ..Default::default()
        }
    }
}

impl DeckhandApp {
    /// From now on this window has a link. `door`: [`door`], or a test's.
    pub(super) fn has_core(&mut self, desk: Desk, door: Door, cx: &mut Context<Self>) {
        let (wake, woken) = async_channel::bounded(1);
        let wakes = wake.clone();
        let session = Session::new(door, move || _ = wakes.try_send(()));
        let follows = cx.spawn(async move |this, cx| while woken.recv().await.is_ok() && this.update(cx, |app, cx| app.takes_news(cx)).is_ok() {});
        self.core = Some(Core { desk: desk.into(), session, sizes: PaneSizes::default(), shown: None, wake, _follows: follows, _starts: None });
        self.starts_core(None, cx);
    }

    /// Dials once more, because the user said so: this window never does by itself once it gave up, or another one took its place.
    /// `shown`: with the core before this one.
    pub(super) fn dial_again(&mut self, shown: Option<ChosenCores>, cx: &mut Context<Self>) {
        let over = matches!(self.connection, ConnectionState::Disconnected(_) | ConnectionState::ViewedElsewhere(_));
        if over && self.core.is_some() {
            self.set_connection(ConnectionState::Connecting("Connecting to Deckhand's background core…".into()), cx);
            self.starts_core(shown, cx);
        }
    }
    /// What the user was asked when no core came up, with a yes to it.
    pub(super) fn goes_back(&mut self, cx: &mut Context<Self>) {
        if let Some(shown) = self.core.as_mut().and_then(|core| core.shown.take()) {
            self.dial_again(Some(shown), cx);
        }
    }

    fn starts_core(&mut self, shown: Option<ChosenCores>, cx: &mut Context<Self>) {
        let Some(core) = &mut self.core else { return };
        let desk = core.desk.clone();
        let started = cx.background_spawn(async move { desk.starts(shown.as_ref()) });
        core._starts = Some(cx.spawn(async move |this, cx| {
            let started = started.await;
            let _ = this.update(cx, |app, cx| match started {
                Ok(told) => {
                    told.into_iter().for_each(|told| app.toast(Tone::Info, told, cx));
                    app.dials(cx);
                }
                Err(why) => {
                    app.on_disconnected(why, cx);
                    app.offers_the_one_before(cx);
                }
            });
        }));
    }
    fn dials(&mut self, cx: &mut Context<Self>) {
        self.tell_panes(cx);
        let Some(core) = &mut self.core else { return };
        // (it tells each later link the last ones by itself)
        core.sizes.link_began();
        core.tells_sizes();
        core.session.start();
    }

    /// Once for each time that no core comes up, whatever came of it.
    fn offers_the_one_before(&mut self, cx: &mut Context<Self>) {
        let Some(core) = self.core.as_mut().filter(|_| !self.offered_previous) else { return };
        core.shown = core.desk.programs.way_back(&core.desk.at);
        if core.shown.is_some() {
            self.offered_previous = true;
            self.ask_about_core(CoreQuestion::KeepsStopping { crashes: 0 }, cx);
        }
    }

    // ---- what the core says

    /// Takes in what there is, without waiting.
    pub(super) fn takes_news(&mut self, cx: &mut Context<Self>) {
        for _ in 0..NEWS_AT_ONCE {
            let Some(news) = self.core.as_mut().and_then(|core| core.session.news()) else { return };
            match news {
                News::Link(is) => self.link_is(is, cx),
                News::Views(seen) => self.views_moved(seen, cx),
                News::Says(CoreMessage::Toast(it)) => {
                    let tone = match it.tone {
                        Said::Danger => Tone::Danger,
                        Said::Warning => Tone::Warning,
                        Said::Success => Tone::Success,
                        Said::Neutral | Said::Accent | Said::Info => Tone::Info,
                    };
                    self.toast(tone, it.text.to_string(), cx);
                }
                News::Call(called) => {
                    // (what `close_window` asks for comes with the end of the link)
                    let why = if let CallWhat::CloseWindow(_) = called.what { "Deckhand's window closes once the core is gone." } else { NOT_YET };
                    if let Some(core) = &mut self.core {
                        core.session.answer(called, Refusal::new(ErrorCode::Unsupported, why).into());
                    }
                }
                // of what this window hasn't asked for
                News::Asks { .. } | News::Ended { .. } | News::Terminal(..) | News::Doc(_) | News::Says(_) => {}
            }
        }
        self.core.iter().for_each(|core| _ = core.wake.try_send(()));
    }

    fn link_is(&mut self, is: LinkIs, cx: &mut Context<Self>) {
        match is {
            LinkIs::Starting => {}
            LinkIs::Live => {
                let core = &self.core.as_ref().expect("it said so").session.welcome().expect("it is live").core;
                let info = CoreInfo { version: core.version.as_ref().map(ToString::to_string).unwrap_or_default(), core_id: core.epoch.to_string(), ..Default::default() };
                self.offered_previous = false;
                self.meets(&info, cx);
                self.set_connection(ConnectionState::Connected(info), cx);
                if let Launch::Add { dir, .. } = std::mem::replace(&mut self.launch, Launch::None) {
                    self.toast(Tone::Danger, format!("{dir}: {NOT_YET}"), cx);
                }
            }
            LinkIs::Lost(why) => self.on_reconnecting(why, cx),
            LinkIs::Ended(Over::Closed(why)) => {
                self.core_quits(why.as_str(), true, cx);
                if self.quit_requested {
                    cx.quit();
                }
            }
            LinkIs::Ended(Over::Refused(it)) if it.code() == ErrorCode::AlreadyExists => {
                self.link_lost(cx);
                self.set_connection(ConnectionState::ViewedElsewhere(it.message().into()), cx);
            }
            LinkIs::Ended(over) => {
                self.on_disconnected(over.to_string(), cx);
                if let Over::GaveUp(_) = over {
                    self.offers_the_one_before(cx);
                }
            }
        }
    }

    fn views_moved(&mut self, seen: Seen, _cx: &mut Context<Self>) {
        let Some(core) = &mut self.core else { return };
        let Some(views) = core.session.views() else { return };
        self.snapshot = CoreSnapshot::of(views, self.snapshot.fulls + u64::from(matches!(seen, Seen::All)));
        let shown = views.desk.as_ref().and_then(|desk| desk.session).and_then(|session| views.panes.as_ref()?.0.get(&session));
        core.sizes.arranged(shown);
        if TEST_HOOKS {
            let s = &self.snapshot;
            eprintln!("deckhand: views={} projects={} sessions={}", s.selector_count, s.workspace_count, s.session_count);
        }
        core.tells_sizes();
    }

    /// Measures the panes as they are drawn now, and tells the core what is new of that.
    pub(super) fn measure_panes(&mut self, cx: &App) {
        let (Some(core), Some(surfaces)) = (&mut self.core, &self.surfaces) else { return };
        let (metrics, padding) = surfaces.read(cx).cells(self.link.facts().scale, cx);
        let around = f64::from(f32::from(padding)) * 2.0;
        let room = self.shell.read(cx).room_of_one().map(|one| PaneRoom {
            width: f32::from(one.width) as u32,
            height: (f64::from(f32::from(one.height)) + STRIP) as u32,
            cell_w: f32::from(metrics.cell_w).into(),
            cell_h: f32::from(metrics.cell_h).into(),
            around_w: around,
            around_h: around + STRIP,
        });
        // (no screen draws a pane of this core's yet: W2-I's T1 says here where each is)
        core.sizes.laid_out(|_| None, &metrics, padding, room.filter(|room| room.check().is_ok()));
        core.tells_sizes();
    }
}

impl Core {
    fn tells_sizes(&mut self) {
        if let Some(panes) = self.sizes.tells() {
            self.session.panes(panes);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::{ErrorKind, Read as _, Write as _};
    use std::os::unix::fs::{OpenOptionsExt as _, symlink};
    use std::os::unix::net::{UnixListener, UnixStream};

    use deckhand_core_client::gate::{Gate, check};
    use deckhand_core_client::paths::folders;
    use deckhand_core_client::programs::Programs;
    use deckhand_os::places::Cores;
    use deckhand_protocol::frame::Frame;
    use deckhand_protocol::limits::FRAME_BYTES_MAX;
    use deckhand_trust::kernel::peer_read;

    use super::super::link_tests::{answer, defaults_with, draw, open_app_from, prompt, with_surfaces};
    use super::*;
    use crate::program;

    /// What is still to come after this never comes.
    const SOON: Duration = Duration::from_secs(20);

    /// A window whose core's program is a script that writes down what it is asked, and whose core the test plays.
    struct Window {
        cx: HeadlessAppContext,
        handle: AnyWindowHandle,
        view: Entity<DeckhandApp>,
        listener: UnixListener,
        place: tempfile::TempDir,
    }
    struct Peer {
        link: UnixStream,
        came: Vec<u8>,
    }

    impl Window {
        /// `does`: what that program does when it is asked to start a core, or to go back to the one before.
        fn new(does: &str, defaults: &Path) -> Self {
            let (window, desk) = Self::of(does, defaults);
            window.begins(desk)
        }
        fn of(does: &str, defaults: &Path) -> (Self, Desk) {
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
            let (cx, handle, view) = open_app_from(defaults, Launch::None, None, WINDOW_MIN);
            (Self { cx, handle, view, listener, place }, Desk { at: checked, programs })
        }
        fn begins(mut self, desk: Desk) -> Self {
            let door = Self::door(&desk);
            self.cx.update(|cx| self.view.update(cx, |v, cx| v.has_core(desk, door, cx)));
            self
        }
        fn door(desk: &Desk) -> Door {
            // (a test's own process isn't signed as the core is: tests/scripts/window-signed-attach.sh)
            Door { check: |socket| Ok(peer_read(socket)), waits: Waits { again: Duration::from_millis(2), ..Waits::default() }, ..door(desk) }
        }
        fn asked(&self) -> Vec<String> {
            std::fs::read_to_string(self.place.path().join("asked")).unwrap_or_default().lines().map(str::to_owned).collect()
        }
        #[track_caller]
        fn until<T>(&mut self, mut is_so: impl FnMut(&mut Self) -> Option<T>) -> T {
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
        fn is(&mut self, state: &str) -> String {
            self.until(|w| {
                w.cx.read_entity(&w.view, |v, _| {
                    let (now, why) = v.connection.said();
                    (now == state).then(|| why.to_owned())
                })
            })
        }
        #[track_caller]
        fn peer(&mut self) -> Peer {
            let link = self.until(|w| w.listener.accept().ok()).0;
            link.set_nonblocking(true).unwrap();
            Peer { link, came: vec![] }
        }
        fn nobody_dials(&mut self) -> bool {
            self.cx.run_until_parked();
            let ended = self.cx.read_entity(&self.view, |v, _| v.core.as_ref().is_some_and(|c| matches!(c.session.link(), LinkIs::Ended(_))));
            ended && self.listener.accept().is_err_and(|e| e.kind() == ErrorKind::WouldBlock)
        }
        /// The next message. `None`: the window has hung up.
        #[track_caller]
        fn hears(&mut self, peer: &mut Peer) -> Option<Value> {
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
        fn welcomes(&mut self) -> (Peer, Vec<Value>) {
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
        fn runs(&mut self, action: &str) {
            self.cx.update(|cx| self.view.update(cx, |v, cx| v.run_action(deckhand_kit::action(action).unwrap(), None, cx)));
            draw(&mut self.cx, self.handle);
        }
        fn toasts(&mut self) -> usize {
            self.cx.update_window(self.handle, |_, window, cx| gpui_kit::component::WindowExt::notifications(window, cx).len()).unwrap()
        }
    }
    impl Peer {
        fn says(&mut self, message: Value) {
            let mut bytes = vec![];
            Frame::Message(message.to_string().as_bytes()).write(&mut bytes);
            self.link.write_all(&bytes).unwrap();
        }
        fn refuses(&mut self, code: &str) {
            self.says(json!({ "type": "refused", "protocol": { "speaks": 2, "accepts": 2 }, "refusal": { "code": code, "message": "It is so." } }));
        }
    }
    fn nothing() -> tempfile::TempDir {
        defaults_with(|_| false)
    }

    #[test]
    fn an_empty_workspace_is_shown_and_again_after_the_core_started_anew() {
        let mut window = Window::new("echo it was busy >&2", &host::defaults_dir().0);
        let (mut peer, _) = window.welcomes();
        assert_eq!(window.asked(), ["install", "launch"]);
        assert!(window.toasts() > 0, "what they said is shown");
        draw(&mut window.cx, window.handle);
        let shown = window.cx.read_entity(&window.view, |v, cx| (v.snapshot.clone(), v.shell.read(cx).state()));
        assert_eq!((shown.0.fulls, shown.0.selector_count, shown.0.workspace_count, shown.0.session_count), (1, 3, 0, 0));
        assert_eq!((&shown.1["ui"]["core"]["state"], &shown.1["problems"]), (&json!("connected"), &json!({})));
        assert!(shown.1["panels"].as_object().unwrap().values().all(|panel| panel["error"].is_null()), "{}", shown.1["panels"]);

        // a screen that isn't moved is refused, and nothing of it goes out: the next word is the answer to what the core asks
        let toasts = window.toasts();
        window.cx.update(|cx| window.view.update(cx, |v, cx| v.command(&json!({ "type": "new_chat", "project_id": 1 }), After::Nothing, cx)));
        assert_eq!(window.toasts(), toasts + 1);
        for (call, what) in [(7, json!({ "do": "copy_text", "text": "x" })), (8, json!({ "do": "show_setup", "open": true }))] {
            peer.says(json!({ "type": "call", "call": call, "what": what }));
            let said = std::iter::from_fn(|| window.hears(&mut peer)).find(|said| said["type"] != "panes").unwrap();
            assert_eq!((&said["type"], &said["call"], &said["answer"]["end"]), (&json!("answer"), &json!(call), &json!("refused")), "{said}");
            assert_eq!((&said["answer"]["refusal"]["code"], &said["answer"]["refusal"]["message"]), (&json!("unsupported"), &json!(NOT_YET)));
        }

        drop(peer);
        let (_peer, _) = window.welcomes();
        assert_eq!(window.cx.read_entity(&window.view, |v, _| (v.snapshot.fulls, v.snapshot.session_count)), (2, 0));
        assert_eq!(window.asked(), ["install", "launch"], "whoever ended the core starts the next one");
    }

    #[test]
    fn the_core_hears_the_room_of_the_panes_and_on_each_link_before_anything_else() {
        let (mut window, desk) = Window::of("", &host::defaults_dir().0);
        let _surfaces = with_surfaces(&mut window.cx, window.handle, &window.view);
        draw(&mut window.cx, window.handle);
        let mut window = window.begins(desk);
        for _ in 0..2 {
            let (mut peer, _) = window.welcomes();
            let said = window.hears(&mut peer).unwrap();
            let room = &said["room"];
            assert!(said["type"] == "panes" && said["panes"] == json!([]), "no screen has drawn one: {said}");
            assert!(room["width"].as_u64() > Some(0) && room["cell_w"].as_f64() > Some(1.) && room["around_h"].as_f64() > Some(STRIP), "{room}");
        }
    }

    #[test]
    fn a_window_that_was_told_to_close_never_dials_again() {
        let mut window = Window::new("", nothing().path());
        let (mut peer, _) = window.welcomes();
        peer.says(json!({ "type": "call", "call": 1, "what": { "do": "close_window", "why": "Deckhand quits." } }));
        assert_eq!(window.hears(&mut peer).unwrap()["type"], "answer");
        assert!(!window.cx.read_entity(&window.view, |v, _| v.quit_requested), "the core's last word is still to come");
        drop(peer);
        window.until(|w| w.cx.read_entity(&w.view, |v, _| v.quit_requested).then_some(()));
        assert!(window.nobody_dials());
    }

    #[test]
    fn whoever_is_refused_dials_only_when_the_user_says_so() {
        for (code, state, again) in [("client_outdated", "offline", "connect_again"), ("already_exists", "viewed_elsewhere", "take_back")] {
            let mut window = Window::new("", nothing().path());
            let mut peer = window.peer();
            window.hears(&mut peer).unwrap();
            peer.refuses(code);
            assert_eq!(window.is(state), "It is so.");
            assert!(window.hears(&mut peer).is_none(), "the link is let go");
            assert!(window.nobody_dials() && prompt(&window.cx, &window.view).is_none(), "{code}");
            window.runs(again);
            window.welcomes();
        }
    }

    #[test]
    fn the_core_before_is_offered_once_for_each_time_that_none_comes_up() {
        const NEW: &str = "2.0.0-bbbbbbbbbbbb";
        const OLD: &str = "1.0.0-aaaaaaaaaaaa";
        let does = "[ $1 = use-previous ] && ln -sfn choice-2222222222222222 cores/chosen && touch went && exit\n[ $1 = install ] || [ -e went ] || { echo it crashed >&2; exit 1; }";
        for choice in [Choice::Cancel, Choice::Approve] {
            let (mut window, desk) = Window::of(does, nothing().path());
            // (nobody listens where the core would)
            std::fs::remove_file(places::run_v2(desk.at.run()).join("core.sock")).unwrap();
            let cores = Cores::of(desk.at.data());
            cores.make().unwrap();
            for (name, current, previous) in [("choice-1111111111111111", NEW, OLD), ("choice-2222222222222222", OLD, NEW)] {
                std::fs::create_dir(cores.folder().join(name)).unwrap();
                symlink(format!("../{current}"), cores.folder().join(name).join("current")).unwrap();
                symlink(format!("../{previous}"), cores.folder().join(name).join("previous")).unwrap();
            }
            symlink("choice-1111111111111111", cores.folder().join("chosen")).unwrap();
            symlink(cores.folder(), window.place.path().join("cores")).unwrap();
            let run = places::run_v2(desk.at.run());
            window = window.begins(desk);

            assert!(window.is("offline").contains("it crashed"));
            draw(&mut window.cx, window.handle);
            assert_eq!(prompt(&window.cx, &window.view), Some(Prompt::Core(CoreQuestion::KeepsStopping { crashes: 0 }).key()));
            assert_eq!(window.asked(), ["install", "launch"], "nothing before the answer");
            if choice == Choice::Approve {
                window.listener = UnixListener::bind(run.join("core.sock")).unwrap();
                window.listener.set_nonblocking(true).unwrap();
            }
            answer(&mut window.cx, window.handle, &window.view, choice);
            if choice == Choice::Approve {
                window.welcomes();
                assert_eq!(window.asked()[2..], ["use-previous", "launch"]);
                assert_eq!(cores.choice().unwrap().unwrap().current, OLD);
            } else {
                window.runs("connect_again");
                window.until(|w| (w.asked().len() == 4).then_some(()));
                window.is("offline");
                draw(&mut window.cx, window.handle);
                assert_eq!(prompt(&window.cx, &window.view), None, "it was offered");
            }
        }
    }

    #[test]
    fn closing_the_last_window_ends_its_link() {
        let mut window = Window::new("", nothing().path());
        window.cx.update(quit_with_last_window);
        let (mut peer, _) = window.welcomes();
        let Window { mut cx, handle, view, listener: _listener, place: _place } = window;
        let view_is = view.downgrade();
        drop(view);
        cx.update_window(handle, |_, window, _| window.remove_window()).unwrap();
        cx.run_until_parked();
        assert!(view_is.upgrade().is_none(), "nothing keeps the closed window's view");
        let until = Instant::now() + SOON;
        while peer.link.read(&mut [0; 4096]).map_or_else(|e| e.kind() == ErrorKind::WouldBlock, |bytes| bytes > 0) {
            assert!(Instant::now() < until, "it never hung up");
            std::thread::yield_now();
        }
    }

    #[test]
    fn only_a_shot_that_attaches_dials() {
        let (mut window, desk) = Window::of("", nothing().path());
        let door = Window::door(&desk);
        let listener = window.listener.try_clone().unwrap();
        listener.set_nonblocking(false).unwrap();
        // (the shot has this thread until it is done)
        let core = std::thread::spawn(move || {
            let (link, _) = listener.accept().unwrap();
            let mut peer = Peer { link, came: vec![] };
            let core = json!({ "machine": "0123456789abcdef", "name": "x", "epoch": "1", "os": "x", "arch": "x", "managed": false });
            peer.says(json!({ "type": "welcome", "protocol": 2, "core": core, "store_epoch": "0000000000000001", "caller": { "kind": "user_here" }, "commands": [] }));
            peer.says(json!({ "type": "view.full", "at": { "epoch": "1", "rev": 1 }, "views": { "sessions": {} } }));
            peer
        });
        attach_shot(&mut window.cx, &window.view, desk, door);
        drop(core.join().unwrap());
        window.cx.read_entity(&window.view, |v, _| assert_eq!((v.connection.said().0, v.snapshot.fulls), ("connected", 1)));
    }
}
