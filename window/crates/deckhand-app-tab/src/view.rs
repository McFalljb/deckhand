//! One app tab: its program, its frames, its input and what the pane shows of them.

use std::collections::VecDeque;
use std::io;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use deckhand_kit::{Button, Input, KitThemeExt as _, Tone, Tooltip};
use deckhand_surfaces::{FrameRing, Polled, SurfaceLayout, SurfaceSlot, frame_service};
use deckhand_wire::commands::{AppSocketOp, CommentSource, WindowCommand};
use deckhand_wire::facts::{AppView, TabFacts};
use deckhand_wire::msg::out;
use deckhand_wire::result::CommandResult;
use gpui_kit::component::input::{Escape, InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyWindowHandle, App, Context, Entity, EventEmitter, FocusHandle, Focusable, Hitbox, HitboxBehavior, KeyDownEvent, KeyUpEvent, Modifiers, ModifiersChangedEvent, MouseButton, MouseDownEvent,
    MouseExitEvent, MouseMoveEvent, MouseUpEvent, ScrollDelta, ScrollEvent, Subscription, Task, Window, canvas, div, fill, px, relative,
};
use serde_json::{Value, json};

use crate::keys;
use crate::output::Output;
use crate::process::{Process, ProcessEvent, Signal};
use crate::shot::{self, Shot};
use crate::tabs::{Launch, Shared, report};
use crate::wire::{self, AppBox, Rect, done, refused};

const STALL_AFTER: Duration = Duration::from_secs(2);
const PING_TIMEOUT: Duration = Duration::from_secs(1);
/// While no frames come, a ping this often (it may hang later).
const PING_AGAIN: Duration = Duration::from_secs(3);
const CALL_TIMEOUT: Duration = Duration::from_secs(10);
/// A pane's size has settled when it stayed the same this long; then the ring follows it.
const RING_SETTLE: Duration = Duration::from_millis(100);
/// After a start, the core's level word on the connection may still be the old program's.
const SOCKET_GRACE: Duration = Duration::from_secs(2);
/// How long a hidden tab's screenshot waits for a fresh frame (then: the last one, or no_frame).
const PEEK_TIMEOUT: Duration = Duration::from_secs(3);
/// How long writing a screenshot may take.
const SHOT_TIMEOUT: Duration = Duration::from_secs(30);
/// The core hears of the frame count at most this often.
const FACTS_EVERY: Duration = Duration::from_secs(1);
/// Exit code 75: "restart me", three times in this.
const EXIT_RESTART: i32 = 75;
const RESTART_WINDOW: Duration = Duration::from_secs(30);
const RESTARTS_MAX: usize = 3;
/// Screenshots being written, or waited for by a tab, at once.
const SHOTS_IN_FLIGHT: usize = 4;
/// Lines of an exited program's output over its last frame.
const TAIL_LINES: usize = 10;
/// What a comment's picture shows around its box (logical px; COMMENT_CROP_MARGIN, src/core/comments.odin).
const CROP_MARGIN: f32 = 24.0;

/// Where the app has the keyboard. The shell's own shortcuts work there; Tab does not move the focus.
pub(crate) const KEY_CONTEXT: &str = "AppTab";

/// What the core's record says of the program (App_Status).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AppStatus {
    Starting,
    Running,
    /// No frame for a while, but it answers.
    Stalled,
    NotResponding,
    Exited,
}

impl AppStatus {
    pub fn name(self) -> &'static str {
        match self {
            Self::Starting => "starting",
            Self::Running => "running",
            Self::Stalled => "stalled",
            Self::NotResponding => "not_responding",
            Self::Exited => "exited",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum AppTabEvent {
    /// The bar's Log button: show this file.
    OpenLog(PathBuf),
    /// A command of the bar's was refused.
    Failed(String),
}

/// A request on its way to the app.
struct Pending {
    wire: String,
    /// who asked the core; 0: Deckhand's own
    request_id: u64,
    deadline: Instant,
}

/// The tab.ping of a silence.
struct Ping {
    at: Instant,
    /// its request, while unanswered
    wire: Option<String>,
    answered: bool,
}

struct ShotWait {
    request_id: u64,
    rect: Option<Rect>,
    /// a frame newer than this
    seq: u64,
    deadline: Instant,
}

/// The core's word on the program's connection.
#[derive(Default)]
struct Socket {
    up: bool,
    seen: bool,
    told: bool,
}

/// What the app was told is down, and where the pointer is over it (logical tab px).
#[derive(Default)]
struct Held {
    focused: bool,
    keys: Vec<&'static str>,
    buttons: Vec<&'static str>,
    modifiers: Modifiers,
    pointer: (f32, f32),
    /// the pointer is over the frame
    inside: bool,
    /// ...and the app was told so (`enter`), and not since that it left
    entered: bool,
}

/// BGRA rows, and their size.
type Picture = (Arc<Vec<u8>>, (u32, u32));

/// A comment on one of the app's boxes, until the core has it.
struct Draft {
    on: AppBox,
    /// the box in the frame that was clicked
    picture: Option<Picture>,
    field: Entity<InputState>,
    _enter: Subscription,
    /// the comment_add on its way
    sent: Option<String>,
    /// where it is written, with its buttons
    focus: FocusHandle,
    window: AnyWindowHandle,
}

pub struct AppTabView {
    launch: Launch,
    shared: Rc<Shared>,
    focus: FocusHandle,
    window_subscriptions: Vec<Subscription>,
    status: AppStatus,
    exit_code: i32,

    // the program
    process: Option<Process>,
    events: Option<Task<()>>,
    /// the token asked for: its request, and until when
    minting: Option<(String, Instant)>,
    started_at: Instant,
    restarts: VecDeque<Instant>,
    output: Option<Output>,
    socket: Socket,
    pending: Vec<Pending>,
    next_id: u64,

    // its frames
    slot: Option<SurfaceSlot>,
    watch: Option<Task<()>>,
    /// its HELLO was accepted
    channel: bool,
    /// a Mach send timed out: no more are made
    hung: bool,
    /// ...and the user did not choose to wait
    silent: bool,
    /// it gave a frame that was taken
    framed: bool,
    /// since when it gave no frame: its last one, or the HELLO before the first
    quiet_since: Option<Instant>,
    ping: Option<Ping>,
    /// the pane's size since when, while the ring is not that size
    settling: Option<((u32, u32, f32), Instant)>,
    visible: bool,
    told_visible: Option<bool>,
    told_display: Option<(u32, f32)>,
    facts: Option<(TabFacts, Instant)>,
    shots: u64,
    shots_writing: Vec<Shot>,
    shot_waits: Vec<ShotWait>,

    // the user
    keys_here: bool,
    held: Held,
    inspect: bool,
    boxes: Vec<AppBox>,
    hover: Option<usize>,
    draft: Option<Draft>,

    timer: Option<(Instant, Task<()>)>,
}

impl EventEmitter<AppTabEvent> for AppTabView {}

impl Focusable for AppTabView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// The deadlines of one [`AppTabView::turn`]: which passed, and the nearest that did not.
struct Clock {
    now: Instant,
    next: Option<Instant>,
}

impl Clock {
    fn due(&mut self, at: Instant) -> bool {
        if at <= self.now {
            return true;
        }
        self.next = Some(self.next.map_or(at, |next| next.min(at)));
        false
    }
}

impl AppTabView {
    /// An exited tab; [`AppTabView::start`] runs it.
    pub(crate) fn new(launch: Launch, shared: Rc<Shared>, cx: &mut Context<Self>) -> Self {
        Self {
            launch,
            shared,
            focus: cx.focus_handle(),
            window_subscriptions: Vec::new(),
            status: AppStatus::Exited,
            exit_code: -1,
            process: None,
            events: None,
            minting: None,
            started_at: cx.background_executor().now(),
            restarts: VecDeque::new(),
            output: None,
            socket: Socket::default(),
            pending: Vec::new(),
            next_id: 0,
            slot: None,
            watch: None,
            channel: false,
            hung: false,
            silent: false,
            framed: false,
            quiet_since: None,
            ping: None,
            settling: None,
            visible: false,
            told_visible: None,
            told_display: None,
            facts: None,
            shots: 0,
            shots_writing: Vec::new(),
            shot_waits: Vec::new(),
            keys_here: false,
            held: Held::default(),
            inspect: false,
            boxes: Vec::new(),
            hover: None,
            draft: None,
            timer: None,
        }
    }

    pub fn launch(&self) -> &Launch {
        &self.launch
    }

    pub fn status(&self) -> AppStatus {
        self.status
    }

    /// The last exit (128+N: signal N; -1: none known).
    pub fn exit_code(&self) -> i32 {
        self.exit_code
    }

    /// The program's process id, its group's and its session's.
    pub fn pid(&self) -> Option<i32> {
        self.process.as_ref().map(Process::pid)
    }

    pub(crate) fn running(&self) -> bool {
        self.process.is_some() || self.minting.is_some()
    }

    pub(crate) fn live(&self, cx: &App) -> bool {
        let recent = |t: Instant| cx.background_executor().now() < t + Duration::from_secs(1);
        self.visible && self.process.is_some() && (self.channel || self.quiet_since.is_some_and(recent))
    }

    /// Its ring on screen: sizes, frame counts, the shown IOSurface.
    pub fn surface(&self) -> Option<&SurfaceSlot> {
        self.slot.as_ref()
    }

    pub fn inspecting(&self) -> bool {
        self.inspect
    }

    /// The box under the pointer, while inspecting.
    pub fn hovered_box(&self) -> Option<&AppBox> {
        self.boxes.get(self.hover?)
    }

    /// The box a comment is being written on.
    pub fn commenting_on(&self) -> Option<&AppBox> {
        self.draft.as_ref().map(|draft| &draft.on)
    }

    pub fn log_path(&self) -> PathBuf {
        self.shared.options.borrow().data_dir.join("apps").join(format!("{}.log", self.launch.tab_id))
    }

    /// The last lines it printed, Deckhand's notes between them.
    pub fn output_tail(&self, lines: usize) -> Vec<String> {
        self.output.as_ref().map(|o| o.tail(lines)).unwrap_or_default()
    }

    fn note(&self, text: impl AsRef<str>) {
        if let Some(output) = &self.output {
            output.note(text.as_ref());
        }
    }

    // ---- the program ----

    /// Asks the core for a token; the program starts when it comes ([`AppTabView::result`]).
    pub(crate) fn start(&mut self, cx: &mut Context<Self>) {
        debug_assert!(self.process.is_none(), "one program at a time");
        let now = cx.background_executor().now();
        self.started_at = now;
        self.socket = Socket { told: self.socket.told, ..Socket::default() };
        (self.channel, self.hung, self.silent, self.framed) = (false, false, false, false);
        (self.quiet_since, self.ping, self.settling) = (None, None, None);
        (self.told_visible, self.told_display) = (None, None);
        self.held = Held { pointer: self.held.pointer, ..Held::default() };
        let log = self.log_path();
        self.output.get_or_insert_with(|| Output::to_file(&log));
        self.note(format!("starting: {}", self.launch.argv.join(" ")));
        self.open_ring(cx);
        // the core has the channel's key before the token, so before any hello can ask for it
        self.send_facts(&mut Clock { now, next: None });
        let id = self.id();
        self.shared.socket(&id, self.launch.tab_id, AppSocketOp::Mint, String::new());
        self.minting = Some((id, now + CALL_TIMEOUT));
        self.status = AppStatus::Starting;
        self.turn(cx);
        cx.notify();
    }

    fn open_ring(&mut self, cx: &mut Context<Self>) {
        if let Some(slot) = &self.slot {
            slot.ring_mut().restart();
            return;
        }
        let opened = frame_service(cx).and_then(|service| {
            self.shared.frame_service(service);
            FrameRing::for_app(self.launch.tab_id, cx)
        });
        match opened {
            Ok(ring) => {
                let slot = SurfaceSlot::new(ring);
                self.watch = Some(slot.watch(cx, Self::arrived));
                self.slot = Some(slot);
            }
            Err(e) => self.note(format!("it cannot show frames: {e}")),
        }
    }

    fn id(&mut self) -> String {
        self.next_id += 1;
        format!("app.{}.{}", self.launch.tab_id, self.next_id)
    }

    /// The core's answer to one of this tab's own requests.
    pub(crate) fn result(&mut self, id: &str, result: &CommandResult, cx: &mut Context<Self>) {
        if self.minting.as_ref().is_some_and(|(minting, _)| minting == id) {
            self.minting = None;
            let minted: Vec<String> = serde_json::from_str(result.data_text()).unwrap_or_default();
            if result.ok && !minted.is_empty() {
                self.spawn(&minted, cx);
            } else {
                self.not_started(&format!("no token from Deckhand's background core: {}", result.error), cx);
            }
        } else if result.ok && self.is_sending(id) {
            // the keyboard goes on to the app, unless the user took it elsewhere meanwhile
            let draft = self.draft.take().expect("it is being sent");
            let focus = self.focus.clone();
            cx.defer(move |cx| {
                let _ = draft.window.update(cx, |_, window, cx| {
                    if draft.focus.contains_focused(window, cx) {
                        window.focus(&focus, cx);
                    }
                });
            });
            cx.notify();
        } else if !result.ok && result.needs_confirmation.is_none() {
            // (what was typed is still there, to be sent again)
            if let Some(draft) = self.draft.as_mut().filter(|draft| draft.sent.as_deref() == Some(id)) {
                draft.sent = None;
                cx.notify();
            }
            cx.emit(AppTabEvent::Failed(result.error.clone()));
        }
    }

    fn spawn(&mut self, minted: &[String], cx: &mut Context<Self>) {
        let env = wire::child_env(&self.shared.options.borrow().env, minted);
        // the frame channel knows it before it runs: its HELLO may be the first thing it does
        let register = |pid| self.slot.iter().for_each(|slot| slot.ring_mut().set_process(pid));
        let process = match Process::spawn(&self.launch.argv, &self.launch.cwd, &env, self.output.clone().unwrap_or_default(), register) {
            Ok(process) => process,
            Err(e) => return self.not_started(&format!("could not start {} ({e})", self.launch.argv[0]), cx),
        };
        let events = process.events.clone();
        self.events = Some(cx.spawn(async move |tab, cx| {
            while let Ok(event) = events.recv().await {
                if tab.update(cx, |tab, cx| tab.process_event(event, cx)).is_err() {
                    return;
                }
            }
        }));
        self.process = Some(process);
        self.turn(cx);
    }

    fn not_started(&mut self, why: &str, cx: &mut Context<Self>) {
        self.note(why);
        self.gone(127, cx);
    }

    fn process_event(&mut self, event: ProcessEvent, cx: &mut Context<Self>) {
        cx.notify(); // the last lines it printed
        if event != ProcessEvent::Exited {
            return;
        }
        let Some(code) = self.process.as_mut().and_then(Process::reap) else { return };
        let now = cx.background_executor().now();
        self.restarts.retain(|at| now < *at + RESTART_WINDOW);
        let again = code == EXIT_RESTART && self.restarts.len() < RESTARTS_MAX;
        self.gone(code, cx);
        if again {
            self.restarts.push_back(now);
            self.note("exit 75: restarting");
            self.start(cx);
            self.report();
        }
    }

    /// The program is gone, or never came: its last frame stays, everything it held goes.
    fn gone(&mut self, code: i32, cx: &mut Context<Self>) {
        self.process = None;
        self.minting = None;
        self.channel = false;
        self.socket = Socket { told: self.socket.told, ..Socket::default() };
        self.held = Held { pointer: self.held.pointer, ..Held::default() };
        self.ping = None;
        (self.status, self.exit_code) = (AppStatus::Exited, code);
        if let Some(slot) = &self.slot {
            slot.ring_mut().app_gone();
        }
        self.shared.socket("", self.launch.tab_id, AppSocketOp::Forget, String::new());
        self.fail_pending("the app exited");
        for wait in std::mem::take(&mut self.shot_waits) {
            self.shot_waited(wait, cx); // the last frame, or no_frame
        }
        self.boxes.clear();
        self.hover = None;
        self.note(format!("exited (code {code})"));
        self.report();
        self.turn(cx);
        cx.notify();
    }

    pub(crate) fn report(&self) {
        self.shared.send(report(self.launch.tab_id, self.status, self.exit_code));
    }

    /// app_restart: a program that hangs is killed first. The core sets the record's status.
    pub(crate) fn restart(&mut self, cx: &mut Context<Self>) {
        if self.running() {
            self.gone(137, cx); // (dropping the process kills its group)
        }
        self.restarts.clear();
        self.start(cx);
    }

    /// The tab closed. Its program, asked to quit, for the caller to see off.
    pub(crate) fn close(&mut self, cx: &mut Context<Self>) -> Option<Process> {
        self.release_input();
        self.fail_pending("the tab closed");
        for wait in std::mem::take(&mut self.shot_waits) {
            self.shared.finish(wait.request_id, &refused("the tab closed", "tab_gone"));
        }
        for shot in std::mem::take(&mut self.shots_writing) {
            self.shared.finish(shot.request_id, &refused("the tab closed", "tab_gone"));
        }
        self.send_line(&wire::call_line("quit", "tab.quit", ""));
        (self.events, self.watch, self.timer, self.minting) = (None, None, None, None);
        self.slot = None;
        cx.notify();
        self.process.take()
    }

    /// The core's word on the program's connection.
    pub(crate) fn set_connected(&mut self, connected: bool, cx: &mut Context<Self>) {
        // right after a start only a change counts: the word may still be the old program's
        let settled = cx.background_executor().now() >= self.started_at + SOCKET_GRACE;
        let changed = std::mem::replace(&mut self.socket.told, connected) != connected;
        if self.running() && (changed || settled) && self.socket.up != connected {
            self.socket.up = connected;
            self.turn(cx);
        }
    }

    // ---- requests and lines to it ----

    /// One line to the program. False: it is not connected.
    fn send_line(&self, line: &str) -> bool {
        if self.socket.up {
            self.shared.socket("", self.launch.tab_id, AppSocketOp::Send, line.into());
        }
        self.socket.up
    }

    /// Sends a request; its reply ends `request_id` (0: Deckhand's own).
    fn request(&mut self, request_id: u64, method: &str, params: &str, timeout: Duration, now: Instant) -> Option<String> {
        self.next_id += 1;
        let wire = format!("a{}", self.next_id);
        self.send_line(&wire::call_line(&wire, method, params)).then(|| {
            self.pending.push(Pending { wire: wire.clone(), request_id, deadline: now + timeout });
            wire
        })
    }

    fn fail_pending(&mut self, why: &str) {
        for p in self.pending.drain(..) {
            self.shared.finish(p.request_id, &refused(why, "tab_gone"));
        }
    }

    /// app_call: any method of the app's own.
    pub(crate) fn call(&mut self, args: &Value, request_id: u64, cx: &mut Context<Self>) -> CommandResult {
        let (method, params) = (args["method"].as_str().unwrap_or_default(), args["params"].as_str().unwrap_or_default());
        if let Err((why, code)) = wire::call_check(method, params) {
            return refused(why, code);
        }
        let timeout = args["timeout_ms"].as_u64().filter(|ms| *ms > 0).map_or(CALL_TIMEOUT, Duration::from_millis);
        let now = cx.background_executor().now();
        if self.request(request_id, method, params, timeout, now).is_none() {
            return refused("the app is not connected", "tab_gone");
        }
        self.turn(cx);
        CommandResult { pending: true, ..CommandResult::ok() }
    }

    /// The program answered one of the requests (app_call_done).
    pub(crate) fn call_done(&mut self, args: &Value, cx: &mut Context<Self>) {
        let wire = args["wire"].as_str().unwrap_or_default();
        let Some(i) = self.pending.iter().position(|p| p.wire == wire) else { return }; // timed out already
        let p = self.pending.swap_remove(i);
        self.shared.finish(p.request_id, &wire::reply_result(args));
        if let Some(ping) = &mut self.ping
            && ping.wire.as_deref() == Some(wire)
        {
            (ping.wire, ping.answered) = (None, true);
        }
        self.turn(cx);
    }

    /// app_input: an agent's events, all checked before the first is sent.
    pub(crate) fn agent_input(&mut self, args: &Value) -> CommandResult {
        let events = args["events"].as_array().into_iter().flatten();
        let lines: Result<Vec<String>, String> = events.map(|e| wire::agent_input_line(e.as_str().unwrap_or_default())).collect();
        match lines {
            Err(why) => CommandResult::fail(why),
            Ok(lines) if !lines.iter().all(|line| self.send_line(line)) => CommandResult::fail("the app is not connected"),
            Ok(lines) => done(json!({ "sent": lines.len() })),
        }
    }

    // ---- its frames ----

    /// Shown in a pane of the session on screen. A hidden tab draws nothing, wherever its view is.
    pub fn set_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
        if self.visible != visible {
            self.visible = visible;
            if visible {
                self.quiet_since = self.quiet_since.map(|_| cx.background_executor().now()); // its silence while hidden is no stall
            } else {
                self.held.inside = false;
                self.update_hover(cx);
            }
            self.turn(cx);
            cx.notify();
        }
    }

    /// Something came over the frame channel.
    fn arrived(&mut self, polled: Polled, cx: &mut Context<Self>) {
        if polled.connected {
            self.channel = true;
            self.quiet_since = Some(cx.background_executor().now());
            self.note("frame channel connected");
        }
        if polled.rejected {
            self.note("a HELLO was refused (key or sender)");
        }
        if polled.dead && self.channel {
            self.channel = false;
            self.note("the frame channel died");
        }
        if polled.stalled && !self.hung {
            (self.hung, self.silent) = (true, true);
            self.note("a Mach send timed out: not responding");
        }
        if polled.frame
            && let Some(slot) = &self.slot
        {
            self.quiet_since = Some(cx.background_executor().now());
            if self.visible {
                self.framed = true;
                cx.notify();
            } else if self.peeking() {
                self.framed = true;
                slot.ring_mut().present_hidden();
                cx.notify(); // the window's last scene may still have the slot that goes back
            } else {
                slot.ring_mut().discard();
            }
        }
        self.turn(cx);
    }

    /// A hidden tab is told it shows until it gave a frame, and while a screenshot waits for one.
    fn peeking(&self) -> bool {
        !self.framed || !self.shot_waits.is_empty()
    }

    /// The ring follows the pane's size once that has settled.
    fn size_ring(&mut self, clock: &mut Clock) {
        let Some(slot) = self.slot.as_ref().filter(|_| self.channel && !self.hung) else { return };
        let current = slot.ring().size();
        if !self.visible && current.is_some() {
            return;
        }
        let size = match slot.layout() {
            Some(l) => (l.width, l.height, l.scale),
            None => {
                let options = self.shared.options.borrow();
                let (scale, px) = (options.display.1, |v: f32| (v * options.display.1).round() as u32);
                (px(options.pane_size.0), px(options.pane_size.1), scale)
            }
        };
        if size.0 == 0 || size.1 == 0 || current == Some(size) {
            self.settling = None;
            return;
        }
        let since = match self.settling {
            Some((settling, since)) if settling == size => since,
            _ => clock.now,
        };
        self.settling = Some((size, since));
        // (refused: every ring is still the app's; it looks again when one comes back)
        if (current.is_none() || clock.due(since + RING_SETTLE)) && slot.ring_mut().resize(size.0, size.1, size.2) {
            self.settling = None;
            self.note(format!("ring {}: {}x{} px, scale {:.2}", slot.ring().current(), size.0, size.1, size.2));
        }
    }

    /// Does what is due and waits for the nearest thing that is not. After every change.
    pub(crate) fn turn(&mut self, cx: &mut Context<Self>) {
        let clock = &mut Clock { now: cx.background_executor().now(), next: None };
        if self.minting.as_ref().is_some_and(|(_, until)| clock.due(*until)) {
            return self.not_started("Deckhand's background core gave no token for the app", cx);
        }
        if self.process.is_some() {
            self.watch_socket(clock);
            self.size_ring(clock);
            self.tell(clock);
            self.watch_silence(clock, cx);
        }
        self.time_out(clock, cx);
        self.send_facts(clock);
        self.arm(clock.next, cx);
    }

    fn arm(&mut self, next: Option<Instant>, cx: &mut Context<Self>) {
        let Some(at) = next else {
            self.timer = None;
            return;
        };
        if self.timer.as_ref().is_some_and(|(armed, _)| *armed <= at) {
            return; // it looks again then
        }
        let timer = cx.background_executor().timer(at.saturating_duration_since(cx.background_executor().now()));
        let task = cx.spawn(async move |tab, cx| {
            timer.await;
            let _ = tab.update(cx, |tab, cx| {
                tab.timer = None;
                tab.turn(cx);
            });
        });
        self.timer = Some((at, task));
    }

    /// A program that hangs up is on its way out: it is stopped if it stays.
    fn watch_socket(&mut self, clock: &mut Clock) {
        if clock.due(self.started_at + SOCKET_GRACE) {
            self.socket.up = self.socket.told;
        }
        if self.socket.up {
            self.socket.seen = true;
        } else if std::mem::take(&mut self.socket.seen) {
            self.note("the app closed its connection: stopping it");
            self.process.iter().for_each(|p| p.signal(Signal::Term));
        }
    }

    /// What the app must know changed: whether it shows, its display, the keyboard.
    fn tell(&mut self, clock: &Clock) {
        if !self.socket.up {
            return;
        }
        let show = self.visible || self.peeking();
        if self.told_visible != Some(show) && self.request(0, "tab.visible", &json!({ "visible": show }).to_string(), CALL_TIMEOUT, clock.now).is_some() {
            self.told_visible = Some(show);
        }
        let display = self.shared.options.borrow().display;
        if self.told_display != Some(display) && self.request(0, "tab.display", &json!({ "fps": display.0, "scale": display.1 }).to_string(), CALL_TIMEOUT, clock.now).is_some() {
            self.told_display = Some(display);
        }
        if self.keys_here && self.visible {
            if !std::mem::replace(&mut self.held.focused, true) {
                self.input(json!({ "event": "focus", "focused": true }));
            }
        } else {
            self.release_input();
        }
    }

    /// A visible app that gives no frames is asked whether it is there.
    fn watch_silence(&mut self, clock: &mut Clock, cx: &mut Context<Self>) {
        let silent_at = self.quiet_since.filter(|_| self.visible).map(|t| t + STALL_AFTER);
        let status = if self.silent {
            AppStatus::NotResponding
        } else if !self.channel {
            AppStatus::Starting
        } else if silent_at.is_some_and(|at| clock.due(at)) {
            if self.ping.as_ref().is_none_or(|p| p.wire.is_none() && clock.due(p.at + PING_AGAIN)) {
                let wire = self.request(0, "tab.ping", "", PING_TIMEOUT, clock.now);
                self.ping = Some(Ping { at: clock.now, wire, answered: false });
            }
            let status = self.silence(clock);
            if status == AppStatus::Stalled {
                // the bar counts the seconds
                let since = self.quiet_since.unwrap_or(clock.now);
                clock.due(since + Duration::from_secs((clock.now - since).as_secs() + 1));
                cx.notify();
            }
            status
        } else {
            self.ping = None;
            if self.framed { AppStatus::Running } else { AppStatus::Starting }
        };
        if status != self.status {
            self.status = status;
            self.report();
            cx.notify();
        }
    }

    fn silence(&self, clock: &mut Clock) -> AppStatus {
        let Some(ping) = &self.ping else { return self.status };
        let late = clock.due(ping.at + PING_TIMEOUT);
        match self.status {
            _ if ping.answered && !self.framed => AppStatus::Starting, // it takes its time
            _ if ping.answered => AppStatus::Stalled,
            _ if late => AppStatus::NotResponding,
            status => status,
        }
    }

    fn time_out(&mut self, clock: &mut Clock, cx: &mut Context<Self>) {
        let (late, waiting): (Vec<_>, Vec<_>) = std::mem::take(&mut self.pending).into_iter().partition(|p| clock.due(p.deadline));
        self.pending = waiting;
        for p in late {
            self.shared.finish(p.request_id, &refused("the app did not answer in time", "timeout"));
            if let Some(ping) = self.ping.as_mut().filter(|ping| ping.wire.as_ref() == Some(&p.wire)) {
                ping.wire = None;
            }
        }
        let seq = self.slot.as_ref().and_then(|s| s.ring().newest()).map_or(0, |f| f.seq);
        for wait in std::mem::take(&mut self.shot_waits) {
            if self.visible || seq > wait.seq || clock.due(wait.deadline) {
                self.shot_waited(wait, cx);
            } else {
                self.shot_waits.push(wait);
            }
        }
        let (late, writing): (Vec<_>, Vec<_>) = std::mem::take(&mut self.shots_writing).into_iter().partition(|s| clock.due(s.deadline));
        self.shots_writing = writing;
        for shot in late {
            self.shared.finish(shot.request_id, &refused("the screenshot was not written in time", "timeout"));
        }
        if self.shot_waits.is_empty() && self.process.is_some() {
            self.tell(clock); // hidden again
        }
    }

    /// Another link: its core has none of the tab's facts.
    pub(crate) fn link_up(&mut self, cx: &mut Context<Self>) {
        self.facts = None;
        if let Some(draft) = &mut self.draft {
            draft.sent = None; // nobody answers what the other link was asked
            cx.notify();
        }
        self.turn(cx);
    }

    /// window.tab_facts, when they changed.
    fn send_facts(&mut self, clock: &mut Clock) {
        let ring = self.slot.as_ref().map(|slot| slot.ring());
        let mut app = AppView { inspect: self.inspect, frames: ring.as_ref().map_or(0, |r| r.presented()), ..Default::default() };
        if let Some((ring, (w, h, _))) = ring.as_ref().and_then(|r| Some((r, r.size()?))) {
            (app.has_ring, app.ring_gen, app.ring_w, app.ring_h) = (true, ring.current(), w.into(), h.into());
        }
        let key = ring.as_ref().map_or("", |r| r.key_hex());
        // (every frame comes here: nothing is copied until it is sent)
        if let Some((TabFacts { app: Some(sent), frames_key, .. }, at)) = &self.facts
            && frames_key == key
            && *sent == (AppView { frames: sent.frames, ..app.clone() })
            && (sent.frames == app.frames || !clock.due(*at + FACTS_EVERY))
        {
            return;
        }
        let facts = TabFacts { app: Some(app), frames_key: key.into(), ..Default::default() };
        drop(ring);
        self.shared.send(out::tab_facts(self.launch.tab_id, Some(&facts)));
        self.facts = Some((facts, clock.now));
    }

    // ---- screenshots ----

    /// app_screenshot: the frame on show as a PNG; a hidden app draws one for it first.
    pub(crate) fn screenshot(&mut self, rect: Option<Rect>, request_id: u64, cx: &mut Context<Self>) -> CommandResult {
        if self.visible || self.process.is_none() || self.slot.is_none() || request_id == 0 {
            let result = self.shot_now(rect, request_id, cx);
            self.turn(cx);
            return result;
        }
        if self.shot_waits.len() >= SHOTS_IN_FLIGHT {
            return refused("screenshots are still being taken; try again", "busy");
        }
        let seq = self.slot.as_ref().and_then(|s| s.ring().newest()).map_or(0, |f| f.seq);
        self.shot_waits.push(ShotWait { request_id, rect, seq, deadline: cx.background_executor().now() + PEEK_TIMEOUT });
        self.turn(cx);
        CommandResult { pending: true, ..CommandResult::ok() }
    }

    fn shot_waited(&mut self, wait: ShotWait, cx: &mut Context<Self>) {
        let result = self.shot_now(wait.rect, wait.request_id, cx);
        if !result.pending {
            self.shared.finish(wait.request_id, &result);
        }
    }

    /// Copies the frame held now (the slot is Deckhand's until a newer one replaces it); the PNG is
    /// made off this thread, and ends the request, unless the tab closed or its time was up before.
    /// The caller turns the tab: there is a new deadline.
    fn shot_now(&mut self, rect: Option<Rect>, request_id: u64, cx: &mut Context<Self>) -> CommandResult {
        if self.shared.shots_running.get() >= SHOTS_IN_FLIGHT {
            return refused("screenshots are still being written; try again", "busy");
        }
        let Some((ring, frame)) = self.slot.as_ref().map(|s| s.ring()).and_then(|r| r.newest().map(|f| (r, f))) else {
            return refused("the app has shown no frame yet", "no_frame");
        };
        let Some(crop) = wire::crop(rect, frame.scale, frame.width, frame.height) else {
            return refused("the rect is outside the frame", "bad_args");
        };
        let Some(pixels) = ring.read(crop) else {
            return refused("the frame could not be read", "no_frame");
        };
        let [x, y, w, h] = crop;
        self.shots += 1;
        let (dir, tab_id, n) = (shot::dir(&self.shared.options.borrow().data_dir), self.launch.tab_id, self.shots);
        let reply = json!({ "path": "", "w": w, "h": h, "bytes": 0, "seq": frame.seq, "tick": frame.tick, "scale": frame.scale, "rect": { "x": x, "y": y, "w": w, "h": h }, "visible": self.visible });
        let shot = Shot::new(&dir, tab_id, n, request_id, cx.background_executor().now() + SHOT_TIMEOUT);
        let off = shot.off.clone();
        self.shots_writing.push(shot);
        let shared = self.shared.clone();
        shared.shots_running.update(|n| n + 1);
        let written = cx.background_spawn(async move { shot::write(&dir, tab_id, n, pixels, (w, h), &off) });
        cx.spawn(async move |tab, cx| {
            let written = written.await;
            shared.shots_running.update(|n| n - 1);
            let _ = tab.update(cx, |tab, cx| tab.shot_written(n, written, reply, cx));
        })
        .detach();
        CommandResult { pending: true, ..CommandResult::ok() }
    }

    fn shot_written(&mut self, n: u64, written: io::Result<(PathBuf, usize)>, mut reply: Value, cx: &mut Context<Self>) {
        self.turn(cx); // its time may be up
        let Some(i) = self.shots_writing.iter().position(|s| s.n == n) else { return }; // it was, or the tab closed
        let shot = self.shots_writing.swap_remove(i);
        let request_id = shot.request_id;
        let result = match written {
            Ok((path, bytes)) => {
                shot.done();
                (reply["path"], reply["bytes"]) = (path.to_string_lossy().into(), bytes.into());
                done(reply)
            }
            Err(e) => refused(format!("the screenshot could not be written: {e}"), "write_failed"),
        };
        self.shared.finish(request_id, &result);
    }

    // ---- inspecting ----

    /// The app's boxes over its frame. True: that changed.
    pub(crate) fn set_inspect(&mut self, on: bool, cx: &mut Context<Self>) -> bool {
        let changed = std::mem::replace(&mut self.inspect, on) != on;
        if changed {
            self.leave();
            self.update_hover(cx);
            self.turn(cx);
            cx.notify();
        }
        changed
    }

    pub(crate) fn set_boxes(&mut self, boxes: Vec<AppBox>, cx: &mut Context<Self>) {
        if self.process.is_none() || self.boxes == boxes {
            return;
        }
        self.boxes = boxes;
        self.update_hover(cx);
        if self.inspect && self.visible {
            cx.notify();
        }
    }

    fn update_hover(&mut self, cx: &mut Context<Self>) {
        let hover = if self.inspect && self.held.inside { wire::box_at(&self.boxes, self.held.pointer) } else { None };
        if std::mem::replace(&mut self.hover, hover) != hover {
            cx.notify();
        }
    }

    // ---- a comment on a box ----

    /// The box and the frame as they are at the click: the app goes on while the user writes.
    fn comment_on(&mut self, on: AppBox, window: &mut Window, cx: &mut Context<Self>) {
        let [x, y, w, h] = on.rect;
        let around = [x - CROP_MARGIN, y - CROP_MARGIN, w + 2.0 * CROP_MARGIN, h + 2.0 * CROP_MARGIN];
        let picture = self.slot.as_ref().and_then(|slot| {
            let ring = slot.ring();
            let frame = ring.newest()?;
            let crop = wire::crop(Some(around), frame.scale, frame.width, frame.height)?;
            Some((Arc::new(ring.read(crop)?), (crop[2], crop[3])))
        });
        let field = cx.new(|cx| InputState::new(window, cx).placeholder("What should the agent know about it?"));
        let _enter = cx.subscribe_in(&field, window, |tab, _, event: &InputEvent, _, cx| {
            if let InputEvent::PressEnter { .. } = event {
                tab.add_comment(cx);
            }
        });
        field.update(cx, |field, cx| field.focus(window, cx));
        self.draft = Some(Draft { on, picture, field, _enter, sent: None, focus: cx.focus_handle(), window: window.window_handle() });
        cx.notify();
    }

    /// Has the core keep it for the session's agent. The draft stays until the core has it.
    fn add_comment(&mut self, cx: &mut Context<Self>) {
        let id = self.id();
        let Some(draft) = self.draft.as_mut().filter(|draft| draft.sent.is_none()) else { return };
        let text = draft.field.read(cx).value().trim().to_string();
        if text.is_empty() {
            return;
        }
        draft.sent = Some(id.clone());
        let (tab_id, what, picture) = (self.launch.tab_id, draft.on.what(), draft.picture.clone());
        let (data, n) = (self.shared.options.borrow().data_dir.clone(), self.shared.crops.get() + 1);
        self.shared.crops.set(n);
        let written = cx.background_spawn(async move {
            let (pixels, size) = picture?;
            shot::write_crop(&data, n, pixels.to_vec(), size).inspect_err(|e| eprintln!("[app] a comment's picture could not be written: {e}")).ok()
        });
        let shared = self.shared.clone();
        cx.spawn(async move |this, cx| {
            let crop = written.await;
            // cancelled meanwhile, or its tab closed: the core has not heard of it, nor of its picture
            if !this.read_with(cx, |tab, _| tab.is_sending(&id)).unwrap_or_default() {
                if let Some(path) = crop {
                    cx.background_spawn(async move { drop(std::fs::remove_file(path)) }).await;
                }
                return;
            }
            let crop = crop.map(|path| path.to_string_lossy().into_owned()).unwrap_or_default();
            let command = WindowCommand::CommentAdd { source: CommentSource::App, tab_id, what, text, crop, file: String::new(), line: 0, end_line: 0, hunk: String::new() };
            shared.send(out::window_command(&id, &command, true));
        })
        .detach();
        cx.notify();
    }

    /// Whether the comment being written is on its way to the core in this message.
    fn is_sending(&self, id: &str) -> bool {
        self.draft.as_ref().is_some_and(|draft| draft.sent.as_deref() == Some(id))
    }

    fn drop_comment(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.draft = None;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// Where the comment is written, over the bottom of the frame: the bar is at its top.
    fn comment_bar(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let draft = self.draft.as_ref()?;
        let target = format!("Comment on {}", draft.on.label);
        let tip = target.clone();
        let kit = cx.kit();
        let (palette, spacing, typography) = (kit.palette(), kit.spacing(), kit.typography());
        Some(
            div()
                .id("app-comment")
                .track_focus(&draft.focus)
                .absolute()
                .left_0()
                .right_0()
                .bottom_0()
                .occlude()
                .flex()
                .items_center()
                .px(px(spacing.md))
                .py(px(spacing.xs))
                .gap(px(spacing.sm))
                .bg(palette.bg.elevated.hsla())
                .border_t_1()
                .border_color(palette.border.default.hsla())
                .text_size(px(typography.md))
                .text_color(palette.text.primary.hsla())
                .on_action(cx.listener(|tab, _: &Escape, window, cx| tab.drop_comment(window, cx)))
                .child(div().flex_none().size(px(spacing.sm)).rounded_full().bg(Tone::Accent.colors(cx).0.hsla()))
                .child(div().id("app-comment-target").flex_none().max_w(relative(0.3)).truncate().tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx)).child(draft.on.label.clone()))
                .child(div().flex_1().min_w_0().child(Input::new(&draft.field).disabled(draft.sent.is_some()).accessibility_label(target)))
                .child(Button::new("app-comment-cancel").label("Cancel").on_click(cx.listener(|tab, _, window, cx| tab.drop_comment(window, cx))))
                .child(Button::new("app-comment-add").label("Add").primary().disabled(draft.sent.is_some()).on_click(cx.listener(|tab, _, _, cx| tab.add_comment(cx)))),
        )
    }

    // ---- input ----

    fn input(&mut self, event: Value) {
        let body = event.to_string();
        self.send_line(&format!(r#"{{"v":1,"type":"input",{}"#, &body[1..]));
    }

    fn key_input(&mut self, action: &str, key: &str, repeat: bool, mods: Modifiers) {
        self.input(json!({ "event": "key", "action": action, "key": key, "repeat": repeat, "mods": keys::mods(mods) }));
    }

    fn button_input(&mut self, action: &str, button: &str, clicks: usize, mods: Modifiers) {
        let (x, y) = self.held.pointer;
        self.input(json!({ "event": "mouse", "action": action, "button": button, "x": tenth(x), "y": tenth(y), "clicks": clicks.max(1), "mods": keys::mods(mods) }));
    }

    fn release_keys(&mut self) {
        for key in std::mem::take(&mut self.held.keys) {
            self.key_input("up", key, false, Modifiers::default());
        }
    }

    /// Lets go of what the app holds, then takes the keyboard from it.
    fn release_input(&mut self) {
        self.release_keys();
        for button in std::mem::take(&mut self.held.buttons) {
            self.button_input("up", button, 1, Modifiers::default());
        }
        if std::mem::take(&mut self.held.focused) {
            self.input(json!({ "event": "focus", "focused": false }));
        }
        self.leave();
    }

    fn focus_changed(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.keys_here = self.focus.is_focused(window) && window.is_window_active();
        self.held.modifiers = Modifiers::default();
        self.turn(cx);
    }

    /// Whether keys go to the app now: with ⌘ they are Deckhand's.
    fn takes_keys(&self, mods: Modifiers) -> bool {
        self.held.focused && !mods.platform
    }

    fn press(&mut self, key: &'static str, repeat: bool, mods: Modifiers) {
        if !self.held.keys.contains(&key) {
            self.held.keys.push(key);
        }
        self.key_input("down", key, repeat, mods);
    }

    fn release(&mut self, key: &'static str, mods: Modifiers) {
        // (one whose press went elsewhere is not the app's to know)
        if let Some(i) = self.held.keys.iter().position(|k| *k == key) {
            self.held.keys.swap_remove(i);
            self.key_input("up", key, false, mods);
        }
    }

    fn key_down(&mut self, e: &KeyDownEvent, cx: &mut Context<Self>) {
        if !self.takes_keys(e.keystroke.modifiers) {
            return;
        }
        cx.stop_propagation();
        if let Some((key, mods)) = keys::key(&e.keystroke) {
            self.press(key, e.is_held, mods);
        }
        if let Some(text) = keys::text(&e.keystroke) {
            self.input(json!({ "event": "char", "text": text }));
        }
    }

    fn key_up(&mut self, e: &KeyUpEvent) {
        if let Some((key, mods)) = keys::key(&e.keystroke) {
            self.release(key, mods);
        }
    }

    fn modifiers_changed(&mut self, now: Modifiers) {
        let before = std::mem::replace(&mut self.held.modifiers, now);
        if now.platform && !before.platform {
            self.release_keys(); // macOS tells nobody of a key that goes up while ⌘ is down
        }
        if !self.held.focused {
            return;
        }
        for (key, down) in keys::modifier_keys(before, now) {
            if !down {
                self.release(key, now);
            } else if !now.platform {
                self.press(key, false, now);
            }
        }
    }

    /// The app hears `enter` and `leave` in turn.
    fn enter(&mut self) {
        if !std::mem::replace(&mut self.held.entered, true) {
            let (x, y) = self.held.pointer;
            self.input(json!({ "event": "enter", "x": tenth(x), "y": tenth(y) }));
        }
    }

    /// `leave`, once the pointer is not over the frame, or is Deckhand's, and no press keeps it.
    fn leave(&mut self) {
        if self.held.entered && self.held.buttons.is_empty() && (self.inspect || !self.held.inside) {
            self.held.entered = false;
            self.input(json!({ "event": "leave" }));
        }
    }

    /// A press over the frame (no move need have come before it).
    fn mouse_down(&mut self, e: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.inspect && self.draft.is_some() {
            return window.prevent_default(); // the one being written first: it keeps the keyboard
        }
        window.focus(&self.focus, cx);
        self.point(e.position);
        self.held.inside = true;
        if self.inspect && self.held.buttons.is_empty() {
            self.update_hover(cx);
            if let Some(picked) = self.hovered_box().filter(|_| e.button == MouseButton::Left).cloned() {
                self.comment_on(picked, window, cx);
                window.prevent_default(); // (else the pane takes the keyboard from its field)
            }
            return;
        }
        if self.process.is_some()
            && let Some(button) = button_name(e.button)
        {
            self.enter();
            if !self.held.buttons.contains(&button) {
                self.held.buttons.push(button);
            }
            self.button_input("down", button, e.click_count, e.modifiers);
        }
    }

    /// A press keeps its release, wherever that is.
    fn mouse_up(&mut self, e: &MouseUpEvent, inside: bool, cx: &mut Context<Self>) {
        let held = button_name(e.button).and_then(|b| self.held.buttons.iter().position(|h| *h == b));
        if let Some(i) = held {
            let button = self.held.buttons.swap_remove(i);
            self.point(e.position);
            self.button_input("up", button, e.click_count, e.modifiers);
            self.held.inside = inside;
            self.leave();
            self.update_hover(cx);
        }
    }

    fn mouse_move(&mut self, e: &MouseMoveEvent, inside: bool, cx: &mut Context<Self>) {
        let captured = !self.held.buttons.is_empty();
        if !inside && !captured {
            return self.mouse_leave(cx);
        }
        let (x0, y0) = self.held.pointer;
        self.point(e.position);
        self.held.inside = inside;
        if self.inspect && !captured {
            return self.update_hover(cx);
        }
        let (x, y) = self.held.pointer;
        self.enter();
        self.input(json!({ "event": "move", "x": tenth(x), "y": tenth(y), "dx": tenth(x - x0), "dy": tenth(y - y0) }));
    }

    fn mouse_leave(&mut self, cx: &mut Context<Self>) {
        self.held.inside = false;
        self.leave();
        self.update_hover(cx);
    }

    fn wheel(&mut self, e: &ScrollEvent) {
        self.point(e.position);
        if self.inspect {
            return;
        }
        // in a wheel's steps, as sokol: a trackpad's pixels are tenths of one
        let (dx, dy) = match e.delta {
            ScrollDelta::Pixels(d) => (f32::from(d.x) * 0.1, f32::from(d.y) * 0.1),
            ScrollDelta::Lines(d) => (d.x, d.y),
            ScrollDelta::Pages(d) => (d.x * 10.0, d.y * 10.0),
        };
        if dx != 0.0 || dy != 0.0 {
            let (x, y) = self.held.pointer;
            let hundredth = |v: f32| (f64::from(v) * 100.0).round() / 100.0;
            self.input(json!({ "event": "scroll", "dx": hundredth(dx), "dy": hundredth(dy), "x": tenth(x), "y": tenth(y) }));
        }
    }

    /// The pointer, from the origin the frame is drawn at.
    fn point(&mut self, position: gpui_kit::Point<gpui_kit::Pixels>) {
        if let Some(layout) = self.slot.as_ref().and_then(SurfaceSlot::layout) {
            self.held.pointer = layout.local(position);
        }
    }

    // ---- the bar ----

    /// A command of the user's, through the core, whose record it changes.
    fn command(&mut self, command: Value) {
        let id = self.id();
        self.shared.send(out::command(&id, &command.to_string(), false, ""));
    }

    /// The bar's Wait: the next silence starts over.
    fn wait(&mut self, cx: &mut Context<Self>) {
        self.silent = false;
        self.ping = None;
        self.quiet_since = self.quiet_since.map(|_| cx.background_executor().now());
        self.turn(cx);
        cx.notify();
    }

    /// What is wrong with the app and what can be done about it, over the top of its frame; while its boxes
    /// are shown, the way out of that, in the corner. None while it just runs: the frame has all of the pane,
    /// and keeps its size when this comes and goes.
    fn bar(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let title = &self.launch.title;
        let text = match self.status {
            AppStatus::Exited if self.exit_code < 0 => Some("App stopped when the window closed".to_string()),
            AppStatus::Exited => Some(format!("{title} exited (code {})", self.exit_code)),
            AppStatus::NotResponding => Some(format!("{title} is not responding")),
            AppStatus::Stalled => {
                let since = self.quiet_since.map_or(0, |t| (cx.background_executor().now() - t).as_secs());
                Some(format!("No frames for {since}s"))
            }
            AppStatus::Starting | AppStatus::Running => None,
        };
        let restart = matches!(self.status, AppStatus::Exited | AppStatus::NotResponding);
        let (tab_id, inspect) = (self.launch.tab_id, self.inspect);
        if text.is_none() && !inspect {
            return None;
        }
        let kit = cx.kit();
        let (palette, spacing, typography) = (kit.palette(), kit.spacing(), kit.typography());
        let dot = if self.status == AppStatus::Stalled { palette.status.warning } else { palette.status.danger };
        let bar = div()
            .id("app-bar")
            .absolute()
            .top_0()
            .right_0()
            .occlude()
            .flex()
            .items_center()
            .h(px(32.0))
            .px(px(spacing.md))
            .gap(px(spacing.sm))
            .bg(palette.bg.elevated.hsla())
            .border_b_1()
            .border_color(palette.border.default.hsla())
            .map(|bar| if text.is_some() { bar.left_0() } else { bar.border_l_1().rounded_bl(kit.radius_sm()) })
            .text_size(px(typography.md))
            .text_color(palette.text.primary.hsla())
            .when_some(text.clone(), |bar, text| bar.child(div().flex_none().size(px(8.0)).rounded_full().bg(dot.hsla())).child(div().min_w_0().truncate().child(text)))
            .child(div().flex_1())
            .when(inspect, |bar| bar.child(div().flex_none().text_color(palette.text.muted.hsla()).child(format!("{} boxes", self.boxes.len()))))
            .when(inspect, |bar| {
                bar.child(Button::new("app-inspect").label("Stop inspecting").on_click(cx.listener(move |tab, _, _, _| tab.command(json!({ "type": "app_inspect", "tab_id": tab_id, "on": false })))))
            })
            .when(self.status == AppStatus::NotResponding, |bar| bar.child(Button::new("app-wait").label("Wait").on_click(cx.listener(|tab, _, _, cx| tab.wait(cx)))))
            .when(text.is_some(), |bar| bar.child(Button::new("app-log").label("Log").on_click(cx.listener(|tab, _, _, cx| cx.emit(AppTabEvent::OpenLog(tab.log_path()))))))
            .when(restart, |bar| {
                bar.child(Button::new("app-restart").label("Restart").primary().on_click(cx.listener(move |tab, _, _, _| tab.command(json!({ "type": "app_restart", "tab_id": tab_id })))))
            });
        Some(bar)
    }

    /// What a program that ended printed last, over its last frame.
    fn last_words(&self, cx: &App) -> Option<impl IntoElement + use<>> {
        let lines = if self.status == AppStatus::Exited { self.output_tail(TAIL_LINES) } else { Vec::new() };
        if lines.is_empty() {
            return None;
        }
        let kit = cx.kit();
        let (palette, spacing, typography) = (kit.palette(), kit.spacing(), kit.typography());
        Some(
            div()
                .id("app-last-words")
                .absolute()
                .left_0()
                .right_0()
                .bottom_0()
                .max_h_full()
                .overflow_hidden()
                .occlude()
                .p(px(spacing.md))
                .bg(palette.bg.elevated.hsla())
                .border_t_1()
                .border_color(palette.border.default.hsla())
                .font_family(typography.mono_family.clone())
                .text_size(px(typography.sm))
                .text_color(palette.text.secondary.hsla())
                .children(lines.into_iter().map(|line| div().truncate().child(line))),
        )
    }

    /// The app's boxes, drawn on the frame's own pixels, and the hovered one's label.
    fn overlay(&self, cx: &App) -> Option<impl IntoElement + use<>> {
        let layout = self.slot.as_ref()?.layout().filter(|_| self.inspect)?;
        let kit = cx.kit();
        let (palette, spacing, typography, radius) = (kit.palette(), kit.spacing(), kit.typography(), kit.radius_sm());
        let (rects, hover, line, tint) = (self.boxes.iter().map(|b| b.rect).collect::<Vec<_>>(), self.hover, palette.accent.text.hsla(), palette.accent.text.hsla().opacity(0.25));
        let label = self.hovered_box().map(|b| {
            let (line_height, [x, y, _, h]) = (typography.sm * typography.line_height + 2.0 * spacing.xxs, b.rect);
            // above the box; without room there, inside its top
            let top = if y >= line_height { y - line_height } else { y.max(0.0) + 1.0 };
            div()
                .absolute()
                .left(px(x.clamp(0.0, (layout.width as f32 / layout.scale - 24.0).max(0.0))))
                .top(px(top.min(y + h)))
                .h(px(line_height))
                .px(px(spacing.xs))
                .rounded(radius)
                .bg(palette.bg.elevated.hsla())
                .border_1()
                .border_color(palette.border.default.hsla())
                .text_size(px(typography.sm))
                .text_color(palette.text.primary.hsla())
                .whitespace_nowrap()
                .child(b.label.clone())
        });
        let boxes = canvas(
            |_, _, _| (),
            move |_, (), window, _| {
                for (i, rect) in rects.into_iter().enumerate() {
                    if let Some([x0, y0, x1, y1]) = box_edges(rect, &layout) {
                        let t = layout.scale.round().max(1.0).min((x1 - x0) / 2.0).min((y1 - y0) / 2.0);
                        if hover == Some(i) {
                            window.paint_quad(fill(layout.rect([x0, y0, x1 - x0, y1 - y0]), tint));
                        }
                        for side in [[x0, y0, x1 - x0, t], [x0, y1 - t, x1 - x0, t], [x0, y0 + t, t, y1 - y0 - 2.0 * t], [x1 - t, y0 + t, t, y1 - y0 - 2.0 * t]] {
                            window.paint_quad(fill(layout.rect(side), line));
                        }
                    }
                }
            },
        );
        Some(div().absolute().inset_0().child(boxes.size_full()).children(label))
    }
}

/// A box's `[left, top, right, bottom]` in whole device px, inside the surface. None: outside it.
fn box_edges([x, y, w, h]: Rect, layout: &SurfaceLayout) -> Option<[f32; 4]> {
    let edge = |v: f32, max: u32| (v * layout.scale).round().clamp(0.0, max as f32);
    let [x0, y0, x1, y1] = [edge(x, layout.width), edge(y, layout.height), edge(x + w, layout.width), edge(y + h, layout.height)];
    (x1 > x0 && y1 > y0).then_some([x0, y0, x1, y1])
}

/// One decimal, as the wire has positions.
fn tenth(v: f32) -> f64 {
    (f64::from(v) * 10.0).round() / 10.0
}

fn button_name(button: MouseButton) -> Option<&'static str> {
    match button {
        MouseButton::Left => Some("left"),
        MouseButton::Right => Some("right"),
        MouseButton::Middle => Some("middle"),
        MouseButton::Navigate(_) => None,
    }
}

impl Render for AppTabView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.window_subscriptions.is_empty() {
            self.window_subscriptions = vec![
                cx.on_focus(&self.focus, window, |tab, window, cx| tab.focus_changed(window, cx)),
                cx.on_blur(&self.focus, window, |tab, window, cx| tab.focus_changed(window, cx)),
                cx.observe_window_activation(window, |tab, window, cx| tab.focus_changed(window, cx)),
            ];
            cx.defer_in(window, |tab, window, cx| tab.focus_changed(window, cx));
        }
        // the last frame stays, dimmed, from when its program ended until the next one draws
        let dim = if self.running() && self.framed { 0.0 } else { 0.57 };
        // hidden, its frames come and go with no draw to say so: no scene may have them
        let surface = self.slot.as_ref().filter(|_| self.visible).map(|slot| {
            let tab = cx.entity();
            let on_layout = move |_: SurfaceLayout, _: &mut Window, cx: &mut App| tab.update(cx, |tab, cx| tab.turn(cx));
            slot.element().dim(dim).on_layout(on_layout).size_full()
        });
        let mouse = self.visible.then(|| {
            let tab = cx.entity();
            canvas(|bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal), move |_, over, window, _| listen(tab, over, window)).absolute().inset_0()
        });
        div().size_full().flex().flex_col().bg(cx.kit().palette().bg.base.hsla()).child(
            div()
                .id(("app-tab", self.launch.tab_id))
                .key_context(KEY_CONTEXT)
                .track_focus(&self.focus)
                .on_key_down(cx.listener(|tab, e, _, cx| {
                    if tab.visible {
                        tab.key_down(e, cx);
                    }
                }))
                .on_key_up(cx.listener(|tab, e, _, _| {
                    if tab.visible {
                        tab.key_up(e);
                    }
                }))
                .on_modifiers_changed(cx.listener(|tab, e: &ModifiersChangedEvent, _, _| {
                    if tab.visible {
                        tab.modifiers_changed(e.modifiers);
                    }
                }))
                .relative()
                .flex_1()
                .min_h_0()
                .overflow_hidden()
                .children(surface)
                .children(self.overlay(cx))
                .children(mouse)
                .children(self.last_words(cx))
                .children(self.bar(cx))
                .children(self.comment_bar(cx)),
        )
    }
}

/// The mouse over the frame, and beyond it while a button that went down there is held.
fn listen(tab: gpui_kit::Entity<AppTabView>, over: Hitbox, window: &mut Window) {
    let (view, hit) = (tab.clone(), over.clone());
    window.on_mouse_event(move |e: &MouseDownEvent, phase, window, cx| {
        if phase.bubble() && hit.is_hovered(window) {
            view.update(cx, |tab, cx| tab.mouse_down(e, window, cx));
        }
    });
    let (view, hit) = (tab.clone(), over.clone());
    window.on_mouse_event(move |e: &MouseUpEvent, phase, window, cx| {
        if phase.bubble() {
            let inside = hit.is_hovered(window);
            view.update(cx, |tab, cx| tab.mouse_up(e, inside, cx));
        }
    });
    let (view, hit) = (tab.clone(), over.clone());
    window.on_mouse_event(move |e: &MouseMoveEvent, phase, window, cx| {
        if phase.bubble() {
            let inside = hit.is_hovered(window);
            view.update(cx, |tab, cx| tab.mouse_move(e, inside, cx));
        }
    });
    let view = tab.clone();
    window.on_mouse_event(move |_: &MouseExitEvent, phase, _, cx| {
        if phase.bubble() {
            view.update(cx, |tab, cx| tab.mouse_leave(cx));
        }
    });
    window.on_mouse_event(move |e: &ScrollEvent, phase, window, cx| {
        if phase.bubble() && over.should_handle_scroll(window) {
            tab.update(cx, |tab, _| tab.wheel(e));
            cx.stop_propagation();
        }
    });
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use std::cell::RefCell;
    use std::sync::Arc;

    use deckhand_surfaces::FrameService;
    use gpui_kit::{HeadlessAppContext, NoopTextSystem};

    use super::*;
    use crate::{AppLink, AppTabs, AppTabsOptions};

    struct Link(Rc<RefCell<Vec<Value>>>);

    impl AppLink for Link {
        fn send(&self, message: String) {
            self.0.borrow_mut().push(serde_json::from_str(&message).unwrap());
        }
        fn frame_service(&self, _: &FrameService) {}
    }

    // A tab nobody looks at, whose app draws nothing new: only the link is another.
    #[test]
    fn a_new_links_core_hears_of_the_ring_of_a_still_hidden_tab() {
        let _renderer = gpui_kit::platform::current_headless_renderer(); // rings are on its device
        let mut cx = HeadlessAppContext::new(Arc::new(NoopTextSystem::new()));
        let dir = tempfile::tempdir().unwrap();
        let sent = Rc::new(RefCell::new(Vec::new()));
        let options = AppTabsOptions { data_dir: dir.path().into(), env: Vec::new(), display: (60, 1.0), pane_size: (320.0, 240.0) };
        let tabs = cx.update(|cx| cx.new(|cx| AppTabs::new(Link(sent.clone()), options, cx)));
        cx.update(|cx| {
            tabs.update(cx, |tabs, cx| {
                tabs.restore(Launch { tab_id: 5, session: 1, title: "A".into(), argv: vec!["/usr/bin/false".into()], cwd: "/".into(), by_agent: false }, cx);
                let mut ring = FrameRing::local(5, cx).unwrap();
                assert!(ring.resize(64, 48, 1.0));
                tabs.view(5).unwrap().clone().update(cx, |tab, cx| {
                    tab.slot = Some(SurfaceSlot::new(ring));
                    tab.turn(cx);
                });
            });
        });
        let facts = || std::mem::take(&mut *sent.borrow_mut()).into_iter().filter(|m| m["type"] == "window.tab_facts").map(|m| m["facts"].clone()).collect::<Vec<_>>();
        let first = facts();
        assert_eq!((first.len(), &first[0]["app"]["has_ring"], &first[0]["app"]["ring_w"], &first[0]["app"]["ring_h"]), (1, &json!(true), &json!(64), &json!(48)));
        cx.update(|cx| tabs.update(cx, |tabs, cx| tabs.set_display(60, 1.0, cx)));
        assert!(facts().is_empty(), "it has them");
        cx.update(|cx| tabs.update(cx, |tabs, cx| tabs.link_up(cx)));
        assert_eq!(facts(), first);
    }
}
