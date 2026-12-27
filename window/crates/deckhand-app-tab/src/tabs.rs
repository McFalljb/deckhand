//! Every app tab of the window: which there are, what the core says of them, and how their programs end.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::future::Future as _;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use deckhand_protocol::command::Command;
use deckhand_protocol::command::desk::{CountReply, Done, TabReply};
use deckhand_protocol::command::pages::{AppInput, AppInspect, AppOpen, AppRestart};
use deckhand_protocol::error::{ErrorCode, Refusal};
use deckhand_protocol::id::{SessionId, TabId};
use deckhand_protocol::message::{AppEnv, AppNews, Final, FromApp, TabCall, ToApp};
use deckhand_protocol::view::AppState;
use deckhand_shown::tabs::Key;
use gpui_kit::{App, AppContext as _, AsyncApp, Context, Entity, KeyBinding, NoAction};

use crate::process::{Process, ProcessEvent, Signal};
use crate::shot;
use crate::view::{AppTabView, KEY_CONTEXT};

/// App tabs a session's agents may have running at once, closing ones included.
const AGENT_MAX: usize = 8;
/// A closed tab's program: tab.quit, then SIGTERM after this long, SIGKILL after that long.
const QUIT_TERM: Duration = Duration::from_secs(2);
const QUIT_KILL: Duration = Duration::from_secs(5);
/// How often a closed tab whose program ended looks whether what that started did too.
const GROUP_LOOK: Duration = Duration::from_millis(20);
/// Quitting: how long programs have between SIGTERM and SIGKILL.
const SHUTDOWN_GRACE: Duration = Duration::from_millis(300);

/// The way to the core. All of it is called while a tab is being updated: nothing here calls back.
pub trait AppLink {
    /// A program is about to be started: its environment comes ([`AppTabs::env`]). `false`: there is no core to ask.
    fn starts(&self, tab: TabId) -> bool;
    /// A line for the program. `false`: no core passes it on.
    fn line(&self, line: ToApp) -> bool;
    /// How the program is.
    fn reports(&self, news: AppNews) -> bool;
    /// What came of a [`AppTabs::call`], once.
    fn answers(&self, call: u64, answer: Final);
    /// The user's own command. How it ended comes with the same number ([`AppTabs::ended`]).
    fn asks(&self, tab: Key, ask: u64, command: Command);
}

pub struct AppTabsOptions {
    /// Deckhand's data dir: logs and screenshots go to `apps/` in it.
    pub data_dir: PathBuf,
    /// What apps inherit (Deckhand's own names are taken out).
    pub env: Vec<(String, String)>,
    /// The screen's maximum frames per second, and its scale ([`AppTabs::set_display`]).
    pub display: (u32, f32),
    /// The size (logical px) of a tab that starts without ever having been on screen.
    pub pane_size: (f32, f32),
}

/// What a tab runs, as its row says it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Launch {
    pub session: SessionId,
    pub title: String,
    pub argv: Vec<String>,
    /// `None`: where it was started isn't known, and so it isn't started again
    pub folder: Option<PathBuf>,
    /// a session's agent opened it: counted against [`AGENT_MAX`]
    pub by_agent: bool,
}

/// What the tabs share.
pub(crate) struct Shared {
    pub link: Box<dyn AppLink>,
    pub options: RefCell<AppTabsOptions>,
    /// screenshots being written, each with a copy of its frame
    pub shots_running: Cell<usize>,
}

pub struct AppTabs {
    shared: Rc<Shared>,
    tabs: BTreeMap<TabId, Entity<AppTabView>>,
    /// closed tabs whose program still runs
    closing: BTreeMap<Key, Closing>,
}

struct Closing {
    /// its session, if an agent opened it
    agents_of: Option<SessionId>,
    process: Rc<RefCell<Option<Process>>>,
}

impl AppTabs {
    pub fn new(link: impl AppLink + 'static, options: AppTabsOptions, cx: &mut Context<Self>) -> Self {
        let shots = shot::dir(&options.data_dir);
        cx.background_spawn(async move { shot::prune(&shots, std::time::SystemTime::now()) }).detach();
        cx.bind_keys(["tab", "shift-tab"].map(|key| KeyBinding::new(key, NoAction {}, Some(KEY_CONTEXT))));
        cx.on_app_quit(|tabs, cx| {
            tabs.shutdown(cx);
            async {}
        })
        .detach();
        Self {
            shared: Rc::new(Shared { link: Box::new(link), options: RefCell::new(options), shots_running: Cell::new(0) }),
            tabs: BTreeMap::new(),
            closing: BTreeMap::new(),
        }
    }

    pub fn view(&self, tab: TabId) -> Option<&Entity<AppTabView>> {
        self.tabs.get(&tab)
    }

    /// Whether a program of an app tab runs, a closed tab's included.
    pub fn any_running(&self, cx: &App) -> bool {
        !self.closing.is_empty() || self.tabs.values().any(|t| t.read(cx).running())
    }

    /// Whether an app tab on screen shows live frames: the display link at its full rate.
    pub fn live(&self, cx: &App) -> bool {
        self.tabs.values().any(|t| t.read(cx).live(cx))
    }

    /// What the apps are told of the window's screen: its maximum frames per second and scale.
    pub fn display(&self) -> (u32, f32) {
        self.shared.options.borrow().display
    }

    /// The window's screen changed: its maximum frames per second and scale, told to every app.
    pub fn set_display(&mut self, fps: u32, scale: f32, cx: &mut Context<Self>) {
        self.shared.options.borrow_mut().display = (fps, scale);
        for tab in self.tabs.values() {
            tab.update(cx, |tab, cx| tab.turn(cx));
        }
    }

    /// The core has heard nothing of this tab on this link. `same_core`: it is the one from before, so that it still has the
    /// program's own link.
    pub fn tell_again(&mut self, key: Key, same_core: bool, cx: &mut Context<Self>) {
        self.of(key, cx, |tab, cx| tab.tell_again(same_core, cx));
    }

    /// Nobody waits any more for what was asked of it on the link that is lost.
    pub fn work_ends(&mut self, key: Key, cx: &mut Context<Self>) {
        self.of(key, cx, AppTabView::work_ends);
    }

    /// A tab that has a row. Whatever that says of its program, none runs here: that went with the window which had started it, or the
    /// core is about to ask for it ([`AppTabs::call`]). Only that runs it, and the user's Restart, which comes the same way.
    pub fn comes(&mut self, key: Key, launch: Launch, state: AppState, cx: &mut Context<Self>) {
        let shared = self.shared.clone();
        let view = cx.new(|cx| AppTabView::new(key, launch, shared, cx));
        // (whoever is being started isn't told of as one that has ended)
        if state != AppState::Starting {
            view.update(cx, |tab, _| tab.report());
        }
        self.tabs.insert(key.tab, view);
        cx.notify();
    }

    fn of(&self, key: Key, cx: &mut Context<Self>, does: impl FnOnce(&mut AppTabView, &mut Context<AppTabView>)) {
        if let Some(tab) = self.tabs.get(&key.tab).filter(|tab| tab.read(cx).key() == key) {
            tab.update(cx, does);
        }
    }

    /// The tab closed: its surfaces go now, its program is asked to quit, then stopped.
    pub fn close(&mut self, key: Key, cx: &mut Context<Self>) {
        let Some(view) = self.tabs.get(&key.tab).filter(|tab| tab.read(cx).key() == key).cloned() else { return };
        self.tabs.remove(&key.tab);
        let (process, launch) = view.update(cx, |tab, cx| (tab.close(cx), tab.launch().clone()));
        cx.notify();
        let Some(process) = process else { return };
        let process = Rc::new(RefCell::new(Some(process)));
        self.closing.insert(key, Closing { agents_of: launch.by_agent.then_some(launch.session), process: process.clone() });
        cx.spawn(async move |tabs, cx| {
            stop(&process, cx).await;
            let _ = tabs.update(cx, |tabs, cx| {
                tabs.closing.remove(&key);
                cx.notify();
            });
        })
        .detach();
    }

    /// Every program is stopped, now: the window is going. Blocks for a moment at most.
    pub fn shutdown(&mut self, cx: &mut Context<Self>) {
        let mut processes: Vec<Process> = self.closing.values().filter_map(|c| c.process.borrow_mut().take()).collect();
        processes.extend(std::mem::take(&mut self.tabs).into_values().filter_map(|tab| tab.update(cx, |tab, cx| tab.close(cx))));
        for p in &processes {
            p.signal(Signal::Term);
        }
        let deadline = Instant::now() + SHUTDOWN_GRACE;
        processes.into_iter().for_each(|p| p.stop_by(deadline));
    }

    /// What the program that is about to be started gets in its environment.
    pub fn env(&mut self, env: AppEnv, cx: &mut Context<Self>) {
        if let Some(tab) = self.tabs.get(&env.tab) {
            tab.update(cx, |tab, cx| tab.env_came(env.env, cx));
        }
    }

    /// The program connected, or its connection is gone.
    pub fn connected(&mut self, tab: TabId, up: bool, cx: &mut Context<Self>) {
        if let Some(tab) = self.tabs.get(&tab) {
            tab.update(cx, |tab, cx| tab.connected(up, cx));
        }
    }

    /// A line of the program's.
    pub fn said(&mut self, from: &FromApp, cx: &mut Context<Self>) {
        if let Some(tab) = self.tabs.get(&from.tab) {
            tab.update(cx, |tab, cx| tab.said(from.line.as_str(), cx));
        }
    }

    /// How a command of the user's ended. `Err`: why it wasn't done.
    pub fn ended(&mut self, key: Key, ask: u64, end: Result<(), String>, cx: &mut Context<Self>) {
        self.of(key, cx, |tab, cx| tab.ended(ask, end, cx));
    }

    /// The core asks for something, and gets one answer by this number. `launch`: as the tab's row has it now.
    pub fn call(&mut self, call: u64, asked: &TabCall, launch: Option<Launch>, cx: &mut Context<Self>) {
        let answer = match (self.tabs.get(&asked.tab).cloned(), launch) {
            (Some(tab), Some(launch)) => self.does(call, asked, &tab, launch, cx),
            _ => Err(Refusal::new(ErrorCode::Gone, "This app tab isn't there any more.")),
        };
        match answer {
            Ok(None) => {}
            Ok(Some(answer)) => self.shared.link.answers(call, answer),
            Err(why) => self.shared.link.answers(call, why.into()),
        }
    }

    /// `None`: the answer comes later.
    fn does(&mut self, call: u64, asked: &TabCall, tab: &Entity<AppTabView>, launch: Launch, cx: &mut Context<Self>) -> Result<Option<Final>, Refusal> {
        match &asked.command {
            Command::AppOpen(_) | Command::AppRestart(_) => {
                let opens = matches!(asked.command, Command::AppOpen(_));
                if opens && tab.read(cx).running() {
                    return Err(Refusal::new(ErrorCode::AlreadyExists, "The app of this tab runs already."));
                }
                if launch.by_agent && !tab.read(cx).running() {
                    self.has_room(launch.session, cx)?;
                }
                tab.update(cx, |tab, cx| tab.restart(launch, cx));
                Ok(Some(if opens { Final::ok::<AppOpen>(&TabReply { tab: asked.tab, session: tab.read(cx).launch().session }) } else { Final::ok::<AppRestart>(&Done {}) }))
            }
            Command::AppInput(it) => tab.update(cx, |tab, _| tab.agent_input(it.events.as_slice())).map(|taken| Some(Final::ok::<AppInput>(&CountReply { count: taken }))),
            Command::AppCall(it) => tab.update(cx, |tab, cx| tab.call(it, call, cx)).map(|()| None),
            Command::AppScreenshot(it) => tab.update(cx, |tab, cx| tab.screenshot(it.rect.clone(), call, cx)).map(|()| None),
            Command::AppInspect(it) => {
                tab.update(cx, |tab, cx| tab.set_inspect(it.on, cx));
                Ok(Some(Final::ok::<AppInspect>(&Done {})))
            }
            other => Err(Refusal::new(ErrorCode::WrongKind, format!("{} is nothing that an app tab does.", other.name().as_str()))),
        }
    }

    fn has_room(&self, session: SessionId, cx: &App) -> Result<(), Refusal> {
        let open = self.tabs.values().filter(|t| {
            let t = t.read(cx);
            t.launch().by_agent && t.launch().session == session && t.running()
        });
        let closing = self.closing.values().filter(|c| c.agents_of == Some(session));
        let running = open.count() + closing.count();
        if running < AGENT_MAX {
            return Ok(());
        }
        Err(Refusal::new(ErrorCode::TooManyTabs, format!("This session already has {running} apps running that its agents opened, or that are still closing. Close one first.")))
    }
}

/// Waits for a program that was asked to quit, and for all it started, then makes them.
async fn stop(process: &RefCell<Option<Process>>, cx: &mut AsyncApp) {
    let Some(events) = process.borrow().as_ref().map(|p| p.events.clone()) else { return };
    let timer = |after: Duration| cx.background_executor().timer(after);
    let signal = |signal| process.borrow().iter().for_each(|p| p.signal(signal));
    let exited = async {
        while events.recv().await.is_ok_and(|e| e != ProcessEvent::Exited) {}
        if let Some(p) = &mut *process.borrow_mut() {
            p.reap();
        }
        signal(Signal::Term); // what it left behind was not asked
        while process.borrow().as_ref().is_some_and(|p| !p.over()) {
            timer(GROUP_LOOK).await;
        }
    };
    let escalate = async {
        timer(QUIT_TERM).await;
        signal(Signal::Term);
        timer(QUIT_KILL - QUIT_TERM).await;
        signal(Signal::Kill);
        std::future::pending::<()>().await
    };
    let (mut exited, mut escalate) = (std::pin::pin!(exited), std::pin::pin!(escalate));
    std::future::poll_fn(|cx| if exited.as_mut().poll(cx).is_ready() { std::task::Poll::Ready(()) } else { escalate.as_mut().poll(cx) }).await;
    process.borrow_mut().take();
}
