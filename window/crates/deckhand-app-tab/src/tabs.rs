//! Every app tab of the window: the core's messages in, the commands' answers out, and closed tabs
//! until their program is gone.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use deckhand_surfaces::FrameService;
use deckhand_wire::commands::{AppSocketOp, WindowCommand};
use deckhand_wire::msg::{TabHostCaller, out};
use deckhand_wire::request::WindowOp;
use deckhand_wire::{CoreMsg, result::CommandResult};
use gpui_kit::{App, AppContext as _, AsyncApp, Context, Entity, KeyBinding, NoAction};
use serde_json::{Value, json};

use crate::process::{Process, ProcessEvent, Signal};
use crate::view::{AppStatus, AppTabView, KEY_CONTEXT};
use crate::{shot, wire};

/// App tabs a session's agents may have running at once, closing ones included.
const AGENT_MAX: usize = 8;
/// A closed tab's program: tab.quit, then SIGTERM after this long, SIGKILL after that long.
const QUIT_TERM: Duration = Duration::from_secs(2);
const QUIT_KILL: Duration = Duration::from_secs(5);
/// How often a closed tab whose program ended looks whether what that started did too.
const GROUP_LOOK: Duration = Duration::from_millis(20);
/// Quitting: how long programs have between SIGTERM and SIGKILL.
const SHUTDOWN_GRACE: Duration = Duration::from_millis(300);

/// The way to the core. Both are called while a tab is being updated: queue, do not call back.
pub trait AppLink {
    /// A channel-0 message (`deckhand_wire::msg::out`), in order.
    fn send(&self, message: String);
    /// The frame service runs: window.facts has its name and device from now on, and must reach
    /// the core before the messages sent after this. An app's hello reply is made of them.
    fn frame_service(&self, service: &FrameService);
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

/// What a tab runs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Launch {
    pub tab_id: u64,
    pub session: u64,
    pub title: String,
    pub argv: Vec<String>,
    pub cwd: PathBuf,
    /// a session's agent opened it: counted against [`AGENT_MAX`]
    pub by_agent: bool,
}

/// What the tabs share.
pub(crate) struct Shared {
    link: Box<dyn AppLink>,
    pub options: RefCell<AppTabsOptions>,
    /// screenshots being written, each with a copy of its frame
    pub shots_running: Cell<usize>,
    /// comments' pictures written so far
    pub crops: Cell<u64>,
    service: RefCell<Option<FrameService>>,
}

impl Shared {
    pub fn send(&self, message: String) {
        self.link.send(message);
    }

    pub fn socket(&self, id: &str, tab_id: u64, op: AppSocketOp, line: String) {
        // Mint and Forget run as they are read: never after a token minted since
        self.send(out::window_command(id, &WindowCommand::AppSocket { tab_id, op, line }, op != AppSocketOp::Send));
    }

    pub fn frame_service(&self, service: FrameService) {
        if self.service.borrow().as_ref() != Some(&service) {
            self.link.frame_service(&service);
            *self.service.borrow_mut() = Some(service);
        }
    }

    pub fn finish(&self, request_id: u64, result: &CommandResult) {
        if request_id != 0 {
            self.send(out::tab_host_done(request_id, result, false));
        }
    }
}

pub struct AppTabs {
    shared: Rc<Shared>,
    tabs: BTreeMap<u64, Entity<AppTabView>>,
    /// closed tabs whose program still runs: tab → its session, if an agent opened it
    closing: BTreeMap<u64, Closing>,
}

struct Closing {
    agents_of: Option<u64>,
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
            shared: Rc::new(Shared { link: Box::new(link), options: RefCell::new(options), shots_running: Cell::new(0), crops: Cell::new(0), service: RefCell::default() }),
            tabs: BTreeMap::new(),
            closing: BTreeMap::new(),
        }
    }

    pub fn view(&self, tab_id: u64) -> Option<&Entity<AppTabView>> {
        self.tabs.get(&tab_id)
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

    /// The window has a core (again): it hears every tab's facts, one that shows nothing new too.
    pub fn link_up(&mut self, cx: &mut Context<Self>) {
        for tab in self.tabs.values() {
            tab.update(cx, |tab, cx| tab.link_up(cx));
        }
    }

    /// The core's word on whether the tab's program is on its socket (`tab.live.app_connected`),
    /// with every state it sends.
    pub fn set_connected(&mut self, tab_id: u64, connected: bool, cx: &mut Context<Self>) {
        if let Some(tab) = self.tabs.get(&tab_id) {
            tab.update(cx, |tab, cx| tab.set_connected(connected, cx));
        }
    }

    /// A tab the core still lists from an earlier window, whose program went with that window. It
    /// shows as exited; only Restart runs it.
    pub fn restore(&mut self, launch: Launch, cx: &mut Context<Self>) {
        let tab_id = launch.tab_id;
        if self.tabs.contains_key(&tab_id) {
            return;
        }
        self.shared.socket("", tab_id, AppSocketOp::Forget, String::new());
        let shared = self.shared.clone();
        let view = cx.new(|cx| AppTabView::new(launch, shared, cx));
        view.update(cx, |tab, _| tab.report());
        self.tabs.insert(tab_id, view);
        cx.notify();
    }

    /// The tab closed: its surfaces go now, its program is asked to quit, then stopped.
    pub fn close(&mut self, tab_id: u64, cx: &mut Context<Self>) {
        let Some(view) = self.tabs.remove(&tab_id) else { return };
        let (process, launch) = view.update(cx, |tab, cx| (tab.close(cx), tab.launch().clone()));
        cx.notify();
        let Some(process) = process else {
            return self.shared.socket("", tab_id, AppSocketOp::Forget, String::new());
        };
        let process = Rc::new(RefCell::new(Some(process)));
        self.closing.insert(tab_id, Closing { agents_of: launch.by_agent.then_some(launch.session), process: process.clone() });
        cx.spawn(async move |tabs, cx| {
            stop(&process, cx).await;
            let _ = tabs.update(cx, |tabs, cx| {
                tabs.closing.remove(&tab_id);
                tabs.shared.socket("", tab_id, AppSocketOp::Forget, String::new());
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

    /// A message from the core. False: not an app tab's.
    pub fn message(&mut self, message: &CoreMsg, cx: &mut Context<Self>) -> bool {
        match message {
            CoreMsg::Result { id, result, .. } | CoreMsg::Finished { id, result, .. } => {
                let Some(tab_id) = id.strip_prefix("app.").and_then(|rest| rest.split_once('.')).and_then(|(tab, _)| tab.parse().ok()) else { return false };
                if let Some(tab) = self.tabs.get::<u64>(&tab_id) {
                    tab.update(cx, |tab, cx| tab.result(id, result, cx));
                }
                true
            }
            CoreMsg::WindowRequest { request, .. } if request.op == WindowOp::AppBoxes => {
                if let (Some(tab), Some(boxes)) = (self.tabs.get(&request.tab_id), wire::boxes(&request.text)) {
                    tab.update(cx, |tab, cx| tab.set_boxes(boxes, cx));
                }
                true
            }
            CoreMsg::TabHostCall { id, request_id, tab_id, caller, command } => {
                let Some((name, args)) = command.as_object().filter(|c| c.len() == 1).and_then(|c| c.iter().next()) else { return false };
                let Some((result, changed)) = self.command(name, args, *tab_id, caller, *request_id, cx) else { return false };
                self.shared.send(out::tab_host_finished(id, &result, changed, false, 0));
                true
            }
            _ => false,
        }
    }

    /// An app command's answer, and whether the core's record changes. None: not an app command.
    fn command(&mut self, name: &str, args: &Value, new_tab: u64, caller: &TabHostCaller, request_id: u64, cx: &mut Context<Self>) -> Option<(CommandResult, bool)> {
        let by_agent = caller.kind == "panel";
        if name == "new_app_tab" {
            return Some(self.open(args, new_tab, by_agent, cx));
        }
        if !["app_restart", "app_input", "app_call", "app_call_done", "app_screenshot", "app_inspect"].contains(&name) {
            return None;
        }
        let tab_id = args["tab_id"].as_u64().unwrap_or(0);
        let Some(tab) = self.tabs.get(&tab_id).cloned() else {
            // an answer to a tab that closed: nobody waits
            return Some((if name == "app_call_done" { CommandResult::ok() } else { CommandResult::fail("no such app tab") }, false));
        };
        if name == "app_restart" {
            let (session, counted) = tab.read_with(cx, |t, _| (t.launch().session, by_agent && t.launch().by_agent && !t.running()));
            if counted && let Some(refusal) = self.too_many(session, cx) {
                return Some((refusal, false));
            }
        }
        Some(tab.update(cx, |tab, cx| match name {
            "app_restart" => {
                tab.restart(cx);
                (CommandResult::ok(), true)
            }
            "app_input" => (tab.agent_input(args), false),
            "app_call" => (tab.call(args, request_id, cx), false),
            "app_call_done" => {
                tab.call_done(args, cx);
                (CommandResult::ok(), false)
            }
            "app_screenshot" => match wire::shot_rect(args) {
                Ok(rect) => (tab.screenshot(rect, request_id, cx), false),
                Err(why) => (wire::refused(why, "bad_args"), false),
            },
            _ => {
                let changed = tab.set_inspect(args["on"] == true, cx);
                (CommandResult::ok(), changed)
            }
        }))
    }

    fn open(&mut self, args: &Value, tab_id: u64, by_agent: bool, cx: &mut Context<Self>) -> (CommandResult, bool) {
        let text = |k: &str| args[k].as_str().unwrap_or_default().to_string();
        let argv: Vec<String> = args["argv"].as_array().into_iter().flatten().filter_map(Value::as_str).map(String::from).collect();
        let session = args["session"].as_u64().unwrap_or(0);
        if tab_id == 0 || argv.is_empty() {
            return (CommandResult::fail("no app to start"), false);
        }
        if self.tabs.contains_key(&tab_id) {
            return (CommandResult::fail("the tab is open already"), false);
        }
        if by_agent && let Some(refusal) = self.too_many(session, cx) {
            return (refusal, false);
        }
        let launch = Launch { tab_id, session, title: text("title"), argv, cwd: text("cwd").into(), by_agent };
        let shared = self.shared.clone();
        let view = cx.new(|cx| AppTabView::new(launch, shared, cx));
        view.update(cx, |tab, cx| tab.start(cx));
        self.tabs.insert(tab_id, view);
        cx.notify();
        (CommandResult { created_id: tab_id, ..CommandResult::ok() }, true)
    }

    fn too_many(&self, session: u64, cx: &App) -> Option<CommandResult> {
        let open = self.tabs.values().filter(|t| {
            let t = t.read(cx);
            t.launch().by_agent && t.launch().session == session && t.running()
        });
        let closing = self.closing.values().filter(|c| c.agents_of == Some(session));
        let running = open.count() + closing.count();
        (running >= AGENT_MAX).then(|| CommandResult::fail(format!("this session already has {running} app tabs its agents opened running (or still closing): close one first (app_close)")))
    }

    /// [`AppStatus`] of a tab, for the shell's own marks.
    pub fn status(&self, tab_id: u64, cx: &App) -> Option<AppStatus> {
        Some(self.tabs.get(&tab_id)?.read(cx).status())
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

/// `{"<command>":{…}}` for the core (tab_host.event).
pub(crate) fn report(tab_id: u64, status: AppStatus, exit_code: i32) -> String {
    out::tab_host_event("", &json!({"app_update": {"tab_id": tab_id, "status": status.name(), "exit_code": exit_code}}).to_string(), true)
}
