//! The window's one link with the core. First the core that this app brings along is installed and running, which its own program
//! does ([`crate::Desk`]); then the [`Session`] dials, and comes back by itself after a loss.
//!
//! What the core says goes to whoever shows it, in its order: an end comes after the step ([`Shell::step`]) that shows what it
//! speaks of. For all that is here at once there is one step, however often the views moved in between. The files' tabs aren't
//! moved to it yet: they show nothing of the core's, and what is asked of them is refused with [`NOT_YET`].

use deckhand_os::places::{self, Choice as ChosenCores};
use deckhand_protocol::command::agents::Tone as Said;
use deckhand_protocol::command::desk::{Done, NoticePost};
use deckhand_protocol::error::{ErrorCode, Refusal};
use deckhand_protocol::message::{CallWhat, CoreMessage, Facts, Final, PaneRoom};
use deckhand_protocol::text::Line;
use deckhand_session::{Door, InTerminal, LinkIs, News, Over, Seen, Session, Waits};
use deckhand_trust::core_peer_check;

use super::*;
use crate::Desk;
use crate::surfaces::pane_sizes::PaneSizes;

/// So much news is taken before the window is drawn again.
const NEWS_AT_ONCE: usize = 256;
/// The tabs above a pane's terminal, in points (STRIP in window/defaults/panels/work/main.js; `Shell::room_of_one`).
pub(super) const STRIP: f64 = 36.0;

pub(super) struct Core {
    desk: Arc<Desk>,
    /// The tabs speak with it by themselves. Nobody keeps it borrowed while a tab does something.
    pub(super) session: Rc<RefCell<Session>>,
    pub(super) sizes: PaneSizes,
    /// What it was told of this window.
    facts: Option<Facts>,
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

impl DeckhandApp {
    /// From now on this window has a link. `door`: [`door`], or a test's.
    pub(super) fn has_core(&mut self, desk: Desk, door: Door, cx: &mut Context<Self>) {
        let (wake, woken) = async_channel::bounded(1);
        let wakes = wake.clone();
        let session = Rc::new(RefCell::new(Session::new(door, move || _ = wakes.try_send(()))));
        if let Some(surfaces) = &self.surfaces {
            surfaces.update(cx, |s, _| s.has_core(session.clone()));
        }
        let follows = cx.spawn(async move |this, cx| while woken.recv().await.is_ok() && this.update(cx, |app, cx| app.takes_news(cx)).is_ok() {});
        self.core = Some(Core { desk: desk.into(), session, sizes: PaneSizes::default(), facts: None, shown: None, wake, _follows: follows, _starts: None });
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
        self.tell_facts(cx);
        let Some(core) = &mut self.core else { return };
        // (it tells each later link the last ones by itself)
        core.sizes.link_began();
        core.tells_sizes();
        core.session.borrow_mut().start();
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
        let mut heard = vec![];
        for _ in 0..NEWS_AT_ONCE {
            let Some(core) = &mut self.core else { return };
            let news = core.session.borrow_mut().news();
            let Some(news) = news else { return self.tells(heard, cx) };
            match news {
                News::Views(seen) => {
                    // (keep wire order: `terminal.gone` before the agent-ready delta that re-attaches it; batch other news so one views step runs)
                    if heard.iter().any(|news| matches!(news, News::Terminal(_, InTerminal::Gone(_)))) {
                        self.tells(std::mem::take(&mut heard), cx);
                    }
                    self.snapshot.fulls += u64::from(matches!(seen, Seen::All));
                    let Some(core) = self.core.as_ref() else { return };
                    let its = CoreIs::from(core.session.borrow().welcome().expect("whoever sent them was welcomed"));
                    let moved = if let Seen::Moved(moved) = seen { Some(moved) } else { None };
                    self.shell.update(cx, |shell, _| shell.came(its, moved));
                }
                // (what was said before was said on the link before, or by a core that is gone now)
                News::Link(is) => {
                    self.tells(std::mem::take(&mut heard), cx);
                    self.link_is(is, cx);
                }
                // Don't queue a turn's worth of multi-megabyte packages for one frame.
                news @ News::Plugin(_) => {
                    heard.push(news);
                    break;
                }
                news => heard.push(news),
            }
        }
        self.tells(heard, cx);
        self.core.iter().for_each(|core| _ = core.wake.try_send(()));
    }
    /// First the views as they are now, which show at least what each of these speaks of.
    fn tells(&mut self, heard: Vec<News>, cx: &mut Context<Self>) {
        self.shows(cx);
        for news in heard {
            match news {
                News::PluginRefresh(header) => self.shell.update(cx, |shell, cx| shell.refreshing(header, cx)),
                News::Plugin(one) => {
                    self.shell.update(cx, |shell, cx| shell.run_mods(vec![one], cx));
                    self.finish_look(cx);
                }
                News::PluginGone(id) => self.shell.update(cx, |shell, cx| shell.forget_mods(Some(id), cx)),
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
                    if let CallWhat::Notify(notice) = &called.what {
                        self.notify_user(notice, cx);
                        if let Some(core) = &self.core {
                            core.session.borrow_mut().answer(called, Final::ok::<NoticePost>(&Done {}));
                        }
                        continue;
                    }
                    let mut left = Some(called);
                    self.with_tabs(cx, |tabs, views, cx| left = left.take().and_then(|called| tabs.is_asked(called, views, cx)));
                    let Some(called) = left else { continue };
                    // (what `close_window` asks for comes with the end of the link)
                    let why = if let CallWhat::CloseWindow(_) = called.what { "Deckhand's window closes once the core is gone." } else { NOT_YET };
                    if let Some(core) = &self.core {
                        core.session.borrow_mut().answer(called, Refusal::new(ErrorCode::Unsupported, why).into());
                    }
                }
                News::Asks { id, ask } => self.is_asked(id, ask, cx),
                News::Ended { id, end } => self.has_ended(id, end, cx),
                News::Terminal(tab, what) => _ = self.with_tabs(cx, |tabs, _, cx| tabs.in_terminal(tab, what, cx)),
                News::Says(what) => _ = self.with_tabs(cx, |tabs, _, cx| tabs.is_told(what, cx)),
                // of what this window hasn't asked for
                News::Doc(_) => {}
                News::Views(_) | News::Link(_) => unreachable!("they are taken in at once"),
            }
        }
    }

    fn link_is(&mut self, is: LinkIs, cx: &mut Context<Self>) {
        if matches!(is, LinkIs::Lost(_) | LinkIs::Ended(_)) {
            self.shell.update(cx, |shell, cx| shell.forget_mods(None, cx));
        }
        match is {
            LinkIs::Starting => {}
            LinkIs::Live => {
                let session = self.core.as_ref().expect("it said so").session.clone();
                let (info, its) = {
                    let session = session.borrow();
                    let welcome = session.welcome().expect("it is live");
                    let core = &welcome.core;
                    (CoreInfo { version: core.version.as_ref().map(ToString::to_string).unwrap_or_default(), core_id: core.epoch.to_string() }, CoreIs::from(welcome))
                };
                if TEST_HOOKS {
                    eprintln!("deckhand: connected core_version={} core={}", info.version, info.core_id);
                }
                self.offered_previous = false;
                self.set_connection(ConnectionState::Connected(info), cx);
                self.reset_waits_for_room = false;
                self.sync_reset(cx);
                self.finish_look(cx);
                self.with_tabs(cx, |tabs, _, cx| tabs.link_is(Some(its), cx));
                self.dress(cx); // (without a link nothing waits for the user, and the views can be the same ones as before)
                self.launch_goes_on(cx);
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

    /// The window shows the views as they are now, however often they moved since it did.
    fn shows(&mut self, cx: &mut Context<Self>) {
        let Some(core) = &mut self.core else { return };
        let session = core.session.borrow();
        let (Some(views), Some(welcome)) = (session.views(), session.welcome()) else { return };
        let (its, is_live) = (CoreIs::from(welcome), *session.link() == LinkIs::Live);
        let Some(step) = self.shell.update(cx, |shell, cx| shell.step(its, views, cx)) else { return };
        self.snapshot = CoreSnapshot::of(views, self.snapshot.fulls);
        let shown = views.desk.as_ref().and_then(|desk| desk.session).and_then(|session| views.panes.as_ref()?.0.get(&session));
        let anew = core.sizes.arranged(shown);
        drop(session);
        core.tells_sizes();
        self.with_tabs(cx, |tabs, views, cx| tabs.shows(its, &step, views, is_live, cx));
        if let Some(places) = self.places.as_ref().filter(|_| anew) {
            places.draw_panes_anew(cx);
        }
        if TEST_HOOKS {
            let s = &self.snapshot;
            eprintln!("deckhand: views={} projects={} sessions={}", s.views, s.projects, s.sessions);
        }
        self.steps(&step, cx);
    }

    /// Only what is another than it was told: the window asks at each frame's work.
    pub(super) fn says_facts(&mut self, cx: &App) {
        let its = self.seen;
        let usage_visible = !its.hidden && self.shell.read(cx).usage_open();
        let facts = Facts { focused: its.active, hidden: its.hidden, usage_visible: Some(usage_visible), light: Some(self.system_light), scale: Some(f64::from(its.scale)), fps: Some(its.fps) };
        let Some(core) = self.core.as_mut().filter(|core| core.facts.as_ref() != Some(&facts)) else { return };
        core.session.borrow_mut().facts(facts.clone());
        core.facts = Some(facts);
    }

    /// Measures the panes as they are drawn now, and tells the core what is new of that.
    pub(super) fn measure_panes(&mut self, cx: &App) {
        let (Some(core), Some(surfaces)) = (&mut self.core, &self.surfaces) else { return };
        let (metrics, padding) = surfaces.read(cx).cells(self.seen.scale, cx);
        let around = f64::from(f32::from(padding)) * 2.0;
        let room = self.shell.read(cx).room_of_one().map(|one| PaneRoom {
            width: f32::from(one.width) as u32,
            height: (f64::from(f32::from(one.height)) + STRIP) as u32,
            cell_w: f32::from(metrics.cell_w).into(),
            cell_h: f32::from(metrics.cell_h).into(),
            around_w: around,
            around_h: around + STRIP,
        });
        let places = self.places.as_ref();
        core.sizes.laid_out(|pane| places?.room_of(pane), &metrics, padding, room.filter(|room| room.check().is_ok()));
        core.tells_sizes();
    }
}

impl Core {
    fn tells_sizes(&mut self) {
        if let Some(panes) = self.sizes.tells() {
            self.session.borrow_mut().panes(panes);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::{ErrorKind, Read as _};
    use std::os::unix::fs::symlink;
    use std::os::unix::net::UnixListener;

    use deckhand_os::places::Cores;

    use super::super::stand_in::{Peer, SOON, Window};
    use super::super::tests::{answer, defaults_with, draw, prompt, with_surfaces};
    use super::*;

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
        assert_eq!((shown.0.fulls, shown.0.views, shown.0.projects, shown.0.sessions), (1, 3, 0, 0));
        assert_eq!((&shown.1["ui"]["core"]["state"], &shown.1["problems"]), (&json!("connected"), &json!({})));
        assert!(shown.1["panels"].as_object().unwrap().values().all(|panel| panel["error"].as_str().is_none_or(|why| why.starts_with(NOT_YET))), "{}", shown.1["panels"]);

        // what no screen does yet is refused, so that the core doesn't wait for it
        for (call, what) in [(7, json!({ "do": "copy_text", "text": "x" })), (8, json!({ "do": "show_setup", "open": true }))] {
            peer.says(json!({ "type": "call", "call": call, "what": what }));
            let said = std::iter::from_fn(|| window.hears(&mut peer)).find(|said| said["type"] == "answer").unwrap();
            assert_eq!((&said["type"], &said["call"], &said["answer"]["end"]), (&json!("answer"), &json!(call), &json!("refused")), "{said}");
            assert_eq!((&said["answer"]["refusal"]["code"], &said["answer"]["refusal"]["message"]), (&json!("unsupported"), &json!(NOT_YET)));
        }

        drop(peer);
        let (_peer, _) = window.welcomes();
        assert_eq!(window.cx.read_entity(&window.view, |v, _| (v.snapshot.fulls, v.snapshot.sessions)), (2, 0));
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
        assert!(std::iter::from_fn(|| window.hears(&mut peer)).any(|said| said["type"] == "answer"));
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
