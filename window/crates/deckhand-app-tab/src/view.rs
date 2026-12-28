//! One app tab: its program, its frames, its input and what the pane shows of them.

use std::collections::{BTreeMap, VecDeque};
use std::io;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use deckhand_kit::{Button, Input, KitThemeExt as _, Tone, Tooltip};
use deckhand_protocol::bridge::Message;
use deckhand_protocol::command::Command;
use deckhand_protocol::command::agents::{CommentAdd, CommentOn, CommentOnTab, ImageData};
use deckhand_protocol::command::pages::{AppCall, AppCallReply, AppInspect, AppRestart, AppScreenshot, AppScreenshotReply, Rect as Part, ScreenshotReply};
use deckhand_protocol::error::{ErrorCode, Refusal};
use deckhand_protocol::json::Json;
use deckhand_protocol::message::{AppDoor, AppEnv, AppNews, AppStarts, Final, ToApp};
use deckhand_protocol::number::Count;
use deckhand_protocol::text::{AppLine, FileArg, Line, Secret, Text};
use deckhand_protocol::view::AppState;
use deckhand_shown::tabs::Key;
use deckhand_surfaces::{FrameRing, FrameService, Polled, SurfaceLayout, SurfaceSlot, frame_service};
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
use crate::tabs::{Launch, Shared};
use crate::wire::{self, AppBox, Rect, gone};

const STALL_AFTER: Duration = Duration::from_secs(2);
const PING_TIMEOUT: Duration = Duration::from_secs(1);
/// While no frames come, a ping this often (it may hang later).
const PING_AGAIN: Duration = Duration::from_secs(3);
const CALL_TIMEOUT: Duration = Duration::from_secs(10);
/// A pane's size has settled when it stayed the same this long; then the ring follows it.
const RING_SETTLE: Duration = Duration::from_millis(100);
/// How long a hidden tab's screenshot waits for a fresh frame (then: the last one, or no_frame).
const PEEK_TIMEOUT: Duration = Duration::from_secs(3);
/// How long writing a screenshot may take.
const SHOT_TIMEOUT: Duration = Duration::from_secs(30);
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
    /// the core's call that it answers. `None`: Deckhand's own
    call: Option<u64>,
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
    call: u64,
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
    /// its `comment.add`, on its way
    sent: Option<u64>,
    /// where it is written, with its buttons
    focus: FocusHandle,
    window: AnyWindowHandle,
}

pub struct AppTabView {
    key: Key,
    launch: Launch,
    shared: Rc<Shared>,
    focus: FocusHandle,
    window_subscriptions: Vec<Subscription>,
    status: AppState,
    exit_code: i32,
    /// why it didn't start
    why: Option<String>,
    /// what the core heard last, on this link
    told: Option<AppNews>,

    // the program
    process: Option<Process>,
    events: Option<Task<()>>,
    /// its environment is asked for, until then
    waits_for_env: Option<Instant>,
    /// the number of the last start, which that has too
    attempt: Count,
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
    service: Option<FrameService>,
    /// the pane's size since when, while the ring is not that size
    settling: Option<((u32, u32, f32), Instant)>,
    visible: bool,
    told_visible: Option<bool>,
    told_display: Option<(u32, f32)>,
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
    pub(crate) fn new(key: Key, launch: Launch, shared: Rc<Shared>, cx: &mut Context<Self>) -> Self {
        Self {
            key,
            launch,
            shared,
            focus: cx.focus_handle(),
            window_subscriptions: Vec::new(),
            status: AppState::Exited,
            exit_code: -1,
            why: None,
            told: None,
            process: None,
            events: None,
            waits_for_env: None,
            attempt: Count::default(),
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
            service: None,
            settling: None,
            visible: false,
            told_visible: None,
            told_display: None,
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

    pub fn key(&self) -> Key {
        self.key
    }

    pub fn launch(&self) -> &Launch {
        &self.launch
    }

    pub fn status(&self) -> AppState {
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
        self.process.is_some() || self.waits_for_env.is_some()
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
        self.shared.options.borrow().data_dir.join("apps").join(format!("{}.log", self.key.tab))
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

    /// Asks the core for its environment; the program starts when that comes ([`AppTabView::env_came`]).
    fn start(&mut self, cx: &mut Context<Self>) {
        debug_assert!(self.process.is_none(), "one program at a time");
        let now = cx.background_executor().now();
        self.started_at = now;
        self.socket = Socket::default();
        self.why = None;
        (self.channel, self.hung, self.silent, self.framed) = (false, false, false, false);
        (self.quiet_since, self.ping, self.settling) = (None, None, None);
        (self.told_visible, self.told_display) = (None, None);
        self.held = Held { pointer: self.held.pointer, ..Held::default() };
        let log = self.log_path();
        self.output.get_or_insert_with(|| Output::to_file(&log));
        self.note(format!("starting: {}", self.launch.argv.join(" ")));
        self.open_ring(cx);
        self.status = AppState::Starting;
        self.attempt = self.attempt.plus(1);
        if !self.shared.link.starts(AppStarts { tab: self.key.tab, attempt: self.attempt }) {
            return self.not_started("Deckhand's background core can't be reached", cx);
        }
        self.waits_for_env = Some(now + CALL_TIMEOUT);
        // (where it draws, the core knows before the program is there to ask)
        self.report();
        self.turn(cx);
        cx.notify();
    }

    fn open_ring(&mut self, cx: &mut Context<Self>) {
        if let Some(slot) = &self.slot {
            slot.ring_mut().restart();
            return;
        }
        let opened = frame_service(cx).and_then(|service| {
            self.service = Some(service);
            FrameRing::for_app(self.key.tab.local.get(), cx)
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

    /// A number for something that is asked.
    fn next(&mut self) -> u64 {
        self.next_id += 1;
        self.next_id
    }

    /// What this start's program gets in its environment, or that of a start before it, which nobody waits for any more.
    pub(crate) fn env_came(&mut self, env: AppEnv, cx: &mut Context<Self>) {
        if env.attempt == self.attempt && self.waits_for_env.take().is_some() {
            self.spawn(&env.env, cx);
        }
    }

    /// The end of what was asked for the user.
    pub(crate) fn ended(&mut self, ask: u64, end: Result<(), String>, cx: &mut Context<Self>) {
        match end {
            Ok(()) if self.is_sending(ask) => {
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
            }
            Ok(()) => return,
            Err(why) => {
                // (what was typed is still there, to be sent again)
                if let Some(draft) = self.draft.as_mut().filter(|draft| draft.sent == Some(ask)) {
                    draft.sent = None;
                }
                cx.emit(AppTabEvent::Failed(why));
            }
        }
        cx.notify();
    }

    fn spawn(&mut self, own: &BTreeMap<String, Secret>, cx: &mut Context<Self>) {
        let env = wire::child_env(&self.shared.options.borrow().env, own);
        // the frame channel knows it before it runs: its HELLO may be the first thing it does
        let register = |pid| self.slot.iter().for_each(|slot| slot.ring_mut().set_process(pid));
        let folder = self.launch.folder.clone().unwrap_or_default();
        let process = match Process::spawn(&self.launch.argv, &folder, &env, self.output.clone().unwrap_or_default(), register) {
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
        self.report();
        self.turn(cx);
    }

    fn not_started(&mut self, why: &str, cx: &mut Context<Self>) {
        self.note(why);
        self.why = Some(why.into());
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
        }
    }

    /// The program is gone, or never came: its last frame stays, everything it held goes.
    fn gone(&mut self, code: i32, cx: &mut Context<Self>) {
        self.process = None;
        self.waits_for_env = None;
        self.channel = false;
        self.socket = Socket::default();
        self.held = Held { pointer: self.held.pointer, ..Held::default() };
        self.ping = None;
        (self.status, self.exit_code) = (if self.why.is_some() { AppState::FailedToStart } else { AppState::Exited }, code);
        if let Some(slot) = &self.slot {
            slot.ring_mut().app_gone();
        }
        self.fail_pending(|| gone("The app has ended."));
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

    /// Tells the core how the program is, if it hasn't heard that on this link.
    pub(crate) fn report(&mut self) {
        let news = self.news();
        if self.told.as_ref() != Some(&news) && self.shared.link.reports(news.clone()) {
            self.told = Some(news);
        }
    }

    fn news(&self) -> AppNews {
        let exited = || (self.status == AppState::Exited && self.exit_code >= 0).then(|| format!("It ended with code {}.", self.exit_code));
        // (nobody draws there once it has ended, and the next one gets a key of its own)
        let door = self.slot.as_ref().filter(|_| self.running()).zip(self.service.as_ref()).and_then(|(slot, service)| {
            let (fps, scale) = self.shared.options.borrow().display;
            Some(AppDoor { service: Line::new(&*service.name).ok()?, key: Secret::new(slot.ring().key_hex()), device: Count::new(service.device)?, fps, scale: scale.into() })
        });
        AppNews {
            tab: self.key.tab,
            attempt: self.attempt,
            state: self.status,
            message: self.why.clone().or_else(exited).map(|why| Line::cleaned(&why)),
            pid: self.pid().map(i32::cast_unsigned),
            door,
            exit: (self.status == AppState::Exited && self.exit_code >= 0).then_some(deckhand_protocol::activity::Exit::Code(self.exit_code)),
        }
    }

    /// `app.open` and `app.restart`: whatever runs there is stopped first, also if it hangs.
    pub(crate) fn restart(&mut self, launch: Launch, cx: &mut Context<Self>) {
        if self.running() {
            self.gone(137, cx); // (dropping the process kills its group)
        }
        self.restarts.clear();
        self.launch = launch;
        self.start(cx);
    }

    /// The tab closed. Its program, asked to quit, for the caller to see off.
    pub(crate) fn close(&mut self, cx: &mut Context<Self>) -> Option<Process> {
        self.release_input();
        self.lets_go(|| Refusal::new(ErrorCode::Gone, "The tab was closed."));
        self.draft = None; // (its picture can still be on its way, and whoever draws can still have this view)
        self.send_line(&wire::call_line("quit", "tab.quit", ""));
        self.socket = Socket::default();
        self.told = None;
        self.visible = false;
        self.window_subscriptions.clear();
        self.boxes.clear();
        self.hover = None;
        (self.events, self.watch, self.timer, self.waits_for_env) = (None, None, None, None);
        self.slot = None;
        cx.notify();
        self.process.take()
    }

    /// Every call that still waits ends with this.
    fn lets_go(&mut self, why: impl Fn() -> Refusal) {
        self.fail_pending(&why);
        let waits = std::mem::take(&mut self.shot_waits).into_iter().map(|it| it.call);
        // (a picture that is still being written goes with its shot)
        let calls: Vec<u64> = waits.chain(std::mem::take(&mut self.shots_writing).into_iter().map(|it| it.call)).collect();
        calls.into_iter().for_each(|call| self.shared.link.answers(call, why().into()));
    }

    /// The link that asked for them is lost.
    pub(crate) fn work_ends(&mut self, cx: &mut Context<Self>) {
        self.lets_go(|| gone("The link to the background core was lost."));
        // (a comment on its way stays so: whatever becomes of the link, its end is told)
        if self.waits_for_env.is_some() {
            self.not_started("the link to Deckhand's background core was lost", cx);
        }
        self.turn(cx);
        cx.notify();
    }

    pub(crate) fn tell_again(&mut self, same_core: bool, cx: &mut Context<Self>) {
        if !same_core {
            // its own link ended with that core, which isn't the program's fault
            self.socket = Socket::default();
            (self.told_visible, self.told_display) = (None, None);
        }
        self.told = None;
        self.report();
        self.turn(cx);
    }

    /// The program's own connection.
    pub(crate) fn connected(&mut self, up: bool, cx: &mut Context<Self>) {
        // (whose word comes before this start's program is there speaks of the one before)
        if self.process.is_some() && self.socket.up != up {
            self.socket.up = up;
            self.turn(cx);
        }
    }

    /// A line of the program's: the answer to one of ours, or its boxes.
    pub(crate) fn said(&mut self, line: &str, cx: &mut Context<Self>) {
        let Ok(message) = Message::read(line.as_bytes()) else { return };
        match (&*message.kind, &message.id) {
            ("result", Some(id)) => self.answered(id, message.field("result"), cx),
            ("event", _) if message.field::<String>("event").as_deref() == Some("tab.boxes") => {
                if let Some(boxes) = wire::boxes(line) {
                    self.set_boxes(boxes, cx);
                }
            }
            _ => {}
        }
    }

    // ---- requests and lines to it ----

    /// One line to the program. False: it is not connected.
    fn send_line(&self, line: &str) -> bool {
        self.socket.up && AppLine::new(line).is_ok_and(|line| self.shared.link.line(ToApp { tab: self.key.tab, attempt: self.attempt, line }))
    }

    /// Sends a request; its reply answers the core's `call`.
    fn request(&mut self, call: Option<u64>, method: &str, params: &str, timeout: Duration, now: Instant) -> Option<String> {
        let wire = format!("a{}", self.next());
        self.send_line(&wire::call_line(&wire, method, params)).then(|| {
            self.pending.push(Pending { wire: wire.clone(), call, deadline: now + timeout });
            wire
        })
    }

    fn fail_pending(&mut self, why: impl Fn() -> Refusal) {
        if let Some(ping) = &mut self.ping {
            ping.wire = None; // (one of them: it is asked again)
        }
        for call in self.pending.drain(..).filter_map(|p| p.call) {
            self.shared.link.answers(call, why().into());
        }
    }

    /// `app.call`: any method of the app's own. The core has checked it, as the command says how.
    pub(crate) fn call(&mut self, it: &AppCall, call: u64, cx: &mut Context<Self>) -> Result<(), Refusal> {
        let timeout = it.timeout_ms.map_or(CALL_TIMEOUT, |ms| Duration::from_millis(ms.get().into()));
        let now = cx.background_executor().now();
        let params = it.params.as_ref().map_or("", Json::text);
        self.request(Some(call), &it.method, params, timeout, now).ok_or_else(not_connected)?;
        self.turn(cx);
        Ok(())
    }

    /// The program answered one of the requests.
    fn answered(&mut self, wire: &str, result: Option<Json>, cx: &mut Context<Self>) {
        let Some(i) = self.pending.iter().position(|p| p.wire == wire) else { return }; // timed out already
        if let Some(call) = self.pending.swap_remove(i).call {
            let answer = wire::reply(result).map_or_else(Final::from, |result| Final::ok::<AppCall>(&AppCallReply { result }));
            self.shared.link.answers(call, answer);
        }
        if let Some(ping) = &mut self.ping
            && ping.wire.as_deref() == Some(wire)
        {
            (ping.wire, ping.answered) = (None, true);
        }
        self.turn(cx);
    }

    /// `app.input`: an agent's events. How many it got.
    pub(crate) fn agent_input(&mut self, events: &[Json]) -> Result<Count, Refusal> {
        // (all are looked at before the first is sent)
        let lines: Vec<String> = events.iter().map(|event| wire::agent_input_line(event.text())).collect();
        if lines.iter().any(|line| AppLine::new(line.as_str()).is_err()) {
            return Err(Refusal::new(ErrorCode::TooLarge, "One of the events is longer than a line to an app may be."));
        }
        if lines.iter().all(|line| self.send_line(line)) { Ok(Count::from(lines.len() as u32)) } else { Err(not_connected()) }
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
        if self.waits_for_env.is_some_and(|until| clock.due(until)) {
            return self.not_started("Deckhand's background core gave no environment for the app", cx);
        }
        if self.process.is_some() {
            self.watch_socket();
            self.size_ring(clock);
            self.tell(clock);
            self.watch_silence(clock, cx);
        }
        self.time_out(clock, cx);
        // (whoever hasn't said anything on this link yet was just put here, and may be about to be started)
        if self.told.is_some() {
            self.report();
        }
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
    fn watch_socket(&mut self) {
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
        if self.told_visible != Some(show) && self.request(None, "tab.visible", &json!({ "visible": show }).to_string(), CALL_TIMEOUT, clock.now).is_some() {
            self.told_visible = Some(show);
        }
        let display = self.shared.options.borrow().display;
        if self.told_display != Some(display) && self.request(None, "tab.display", &json!({ "fps": display.0, "scale": display.1 }).to_string(), CALL_TIMEOUT, clock.now).is_some() {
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
            AppState::NotResponding
        } else if !self.channel {
            AppState::Starting
        } else if silent_at.is_some_and(|at| clock.due(at)) {
            if self.ping.as_ref().is_none_or(|p| p.wire.is_none() && clock.due(p.at + PING_AGAIN)) {
                let wire = self.request(None, "tab.ping", "", PING_TIMEOUT, clock.now);
                self.ping = Some(Ping { at: clock.now, wire, answered: false });
            }
            let status = self.silence(clock);
            if status == AppState::Stalled {
                // the bar counts the seconds
                let since = self.quiet_since.unwrap_or(clock.now);
                clock.due(since + Duration::from_secs((clock.now - since).as_secs() + 1));
                cx.notify();
            }
            status
        } else {
            self.ping = None;
            if self.framed { AppState::Running } else { AppState::Starting }
        };
        if status != self.status {
            self.status = status;
            cx.notify();
        }
    }

    fn silence(&self, clock: &mut Clock) -> AppState {
        let Some(ping) = &self.ping else { return self.status };
        let late = clock.due(ping.at + PING_TIMEOUT);
        match self.status {
            _ if ping.answered && !self.framed => AppState::Starting, // it takes its time
            _ if ping.answered => AppState::Stalled,
            _ if late => AppState::NotResponding,
            status => status,
        }
    }

    fn time_out(&mut self, clock: &mut Clock, cx: &mut Context<Self>) {
        let (late, waiting): (Vec<_>, Vec<_>) = std::mem::take(&mut self.pending).into_iter().partition(|p| clock.due(p.deadline));
        self.pending = waiting;
        for p in late {
            if let Some(call) = p.call {
                self.shared.link.answers(call, Refusal::new(ErrorCode::Timeout, "The app did not answer in time.").into());
            }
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
            self.shared.link.answers(shot.call, Refusal::new(ErrorCode::Timeout, "The screenshot was not written in time.").into());
        }
        if self.shot_waits.is_empty() && self.process.is_some() {
            self.tell(clock); // hidden again
        }
    }

    // ---- screenshots ----

    /// `app.screenshot`: the frame on show as a PNG; a hidden app draws one for it first.
    pub(crate) fn screenshot(&mut self, part: Option<Part>, call: u64, cx: &mut Context<Self>) -> Result<(), Refusal> {
        let rect = part.map(|it| [it.x, it.y, it.w, it.h].map(|v| v as f32));
        if self.visible || self.process.is_none() || self.slot.is_none() {
            let taken = self.shot_now(rect, call, cx);
            self.turn(cx);
            return taken;
        }
        if self.shot_waits.len() >= SHOTS_IN_FLIGHT {
            return Err(Refusal::new(ErrorCode::Busy, "Screenshots are still being taken."));
        }
        let seq = self.slot.as_ref().and_then(|s| s.ring().newest()).map_or(0, |f| f.seq);
        self.shot_waits.push(ShotWait { call, rect, seq, deadline: cx.background_executor().now() + PEEK_TIMEOUT });
        self.turn(cx);
        Ok(())
    }

    fn shot_waited(&mut self, wait: ShotWait, cx: &mut Context<Self>) {
        if let Err(why) = self.shot_now(wait.rect, wait.call, cx) {
            self.shared.link.answers(wait.call, why.into());
        }
    }

    /// Copies the frame held now (the slot is Deckhand's until a newer one replaces it); the PNG is
    /// made off this thread, and ends the request, unless the tab closed or its time was up before.
    /// The caller turns the tab: there is a new deadline.
    fn shot_now(&mut self, rect: Option<Rect>, call: u64, cx: &mut Context<Self>) -> Result<(), Refusal> {
        if self.shared.shots_running.get() >= SHOTS_IN_FLIGHT {
            return Err(Refusal::new(ErrorCode::Busy, "Screenshots are still being written."));
        }
        let Some((ring, frame)) = self.slot.as_ref().map(|s| s.ring()).and_then(|r| r.newest().map(|f| (r, f))) else {
            return Err(Refusal::new(ErrorCode::NoFrame, "The app has shown no frame yet."));
        };
        let Some(crop) = wire::crop(rect, frame.scale, frame.width, frame.height) else {
            return Err(Refusal::new(ErrorCode::BadArguments, "`rect`: nothing of the frame is in it."));
        };
        let Some(pixels) = ring.read(crop) else {
            return Err(Refusal::new(ErrorCode::NoFrame, "The frame could not be read."));
        };
        drop(ring);
        let [x, y, w, h] = crop;
        self.shots += 1;
        let (dir, tab, n) = (shot::dir(&self.shared.options.borrow().data_dir), self.key.tab, self.shots);
        let (scale, count) = (f64::from(frame.scale), |n: u64| Count::default().plus(n));
        let rect = Part { x: f64::from(x) / scale, y: f64::from(y) / scale, w: f64::from(w) / scale, h: f64::from(h) / scale };
        let (seq, tick, on_screen) = (count(frame.seq), count(frame.tick), self.visible);
        let shot = Shot::new(&dir, tab, n, call, cx.background_executor().now() + SHOT_TIMEOUT);
        let off = shot.off.clone();
        self.shots_writing.push(shot);
        let shared = self.shared.clone();
        shared.shots_running.update(|n| n + 1);
        let written = cx.background_spawn(async move { shot::write(&dir, tab, n, pixels, (w, h), &off) });
        cx.spawn(async move |tab, cx| {
            let written = written.await;
            shared.shots_running.update(|n| n - 1);
            let picture = written.and_then(|(path, bytes)| {
                let path = path.to_str().and_then(|path| FileArg::new(path).ok()).ok_or_else(|| io::Error::other("its path isn't a text"))?;
                Ok(ScreenshotReply { path, width: w, height: h, bytes: count(bytes as u64), scale, rect, on_screen })
            });
            let _ = tab.update(cx, |tab, cx| tab.shot_written(n, picture.map(|picture| AppScreenshotReply { picture, seq, tick }), cx));
        })
        .detach();
        Ok(())
    }

    fn shot_written(&mut self, n: u64, written: io::Result<AppScreenshotReply>, cx: &mut Context<Self>) {
        self.turn(cx); // its time may be up
        let Some(i) = self.shots_writing.iter().position(|s| s.n == n) else { return }; // it was, or the tab closed
        let shot = self.shots_writing.swap_remove(i);
        let call = shot.call;
        let answer = match written {
            Ok(reply) => {
                shot.done();
                Final::ok::<AppScreenshot>(&reply)
            }
            Err(e) => {
                let code = if e.kind() == io::ErrorKind::StorageFull { ErrorCode::DiskFull } else { ErrorCode::NoAccess };
                Refusal::new(code, format!("The screenshot could not be written: {e}")).into()
            }
        };
        self.shared.link.answers(call, answer);
    }

    // ---- inspecting ----

    /// The app's boxes over its frame.
    pub(crate) fn set_inspect(&mut self, on: bool, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.inspect, on) != on {
            self.leave();
            self.update_hover(cx);
            self.turn(cx);
            cx.notify();
        }
    }

    fn set_boxes(&mut self, boxes: Vec<AppBox>, cx: &mut Context<Self>) {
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
        let ask = self.next();
        let Some(draft) = self.draft.as_mut().filter(|draft| draft.sent.is_none()) else { return };
        let typed = draft.field.read(cx).value().trim().to_string();
        if typed.is_empty() {
            return;
        }
        let text = match Text::new(typed) {
            Ok(text) => text,
            Err(why) => return cx.emit(AppTabEvent::Failed(format!("The comment is {why}"))),
        };
        draft.sent = Some(ask);
        let (key, what, picture) = (self.key, Line::cleaned(&draft.on.what()), draft.picture.clone());
        let written = cx.background_spawn(async move {
            let (pixels, size) = picture?;
            shot::crop(pixels.to_vec(), size).inspect_err(|e| eprintln!("[app] a comment's picture could not be made: {e}")).ok()
        });
        let shared = self.shared.clone();
        cx.spawn(async move |this, cx| {
            let crop = written.await.map(|data| ImageData { mime: Line::cleaned("image/png"), data });
            // (cancelled meanwhile, or its tab closed: the core hasn't heard of it)
            if this.read_with(cx, |tab, _| tab.is_sending(ask)).unwrap_or_default() {
                let on = CommentOn::Tab(CommentOnTab { tab: key.tab, what, crop });
                shared.link.asks(key, ask, CommentAdd { on, text, session: None }.into());
            }
        })
        .detach();
        cx.notify();
    }

    /// Whether the comment being written is on its way to the core by this number.
    fn is_sending(&self, ask: u64) -> bool {
        self.draft.as_ref().is_some_and(|draft| draft.sent == Some(ask))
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

    /// A command of the user's, through the core, whose row it changes.
    fn command(&mut self, command: impl Into<Command>) {
        let ask = self.next();
        self.shared.link.asks(self.key, ask, command.into());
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
            AppState::Exited if self.exit_code < 0 => Some("App stopped when the window closed".to_string()),
            AppState::Exited => Some(format!("{title} exited (code {})", self.exit_code)),
            AppState::FailedToStart => Some(format!("{title} could not be started")),
            AppState::NotResponding => Some(format!("{title} is not responding")),
            AppState::Stalled => {
                let since = self.quiet_since.map_or(0, |t| (cx.background_executor().now() - t).as_secs());
                Some(format!("No frames for {since}s"))
            }
            AppState::Starting | AppState::Running => None,
        };
        let restart = matches!(self.status, AppState::Exited | AppState::FailedToStart | AppState::NotResponding);
        let (tab, inspect) = (self.key.tab, self.inspect);
        if text.is_none() && !inspect {
            return None;
        }
        let kit = cx.kit();
        let (palette, spacing, typography) = (kit.palette(), kit.spacing(), kit.typography());
        let dot = if self.status == AppState::Stalled { palette.status.warning } else { palette.status.danger };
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
            .when(inspect, |bar| bar.child(Button::new("app-inspect").label("Stop inspecting").on_click(cx.listener(move |view, _, _, _| view.command(AppInspect { tab, on: false })))))
            .when(self.status == AppState::NotResponding, |bar| bar.child(Button::new("app-wait").label("Wait").on_click(cx.listener(|tab, _, _, cx| tab.wait(cx)))))
            .when(text.is_some(), |bar| bar.child(Button::new("app-log").label("Log").on_click(cx.listener(|tab, _, _, cx| cx.emit(AppTabEvent::OpenLog(tab.log_path()))))))
            .when(restart, |bar| bar.child(Button::new("app-restart").label("Restart").primary().on_click(cx.listener(move |view, _, _, _| view.command(AppRestart { tab })))));
        Some(bar)
    }

    /// What a program that ended printed last, over its last frame.
    fn last_words(&self, cx: &App) -> Option<impl IntoElement + use<>> {
        let lines = if matches!(self.status, AppState::Exited | AppState::FailedToStart) { self.output_tail(TAIL_LINES) } else { Vec::new() };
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

fn not_connected() -> Refusal {
    gone("The app is not connected.")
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
                .id(("app-tab", self.key.tab.local.get()))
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
    use std::cell::{Cell, RefCell};
    use std::sync::Arc;

    use deckhand_protocol::id::{SessionId, TabId};
    use gpui_kit::{HeadlessAppContext, NoopTextSystem};

    use super::*;
    use crate::{AppLink, AppTabs, AppTabsOptions};

    struct Link {
        live: Rc<Cell<bool>>,
        told: Rc<RefCell<Vec<AppNews>>>,
    }

    impl AppLink for Link {
        fn starts(&self, AppStarts { tab, .. }: AppStarts) -> bool {
            panic!("{tab} starts, and nobody said so")
        }
        fn line(&self, _: ToApp) -> bool {
            self.live.get()
        }
        fn reports(&self, news: AppNews) -> bool {
            self.live.get() && {
                self.told.borrow_mut().push(news);
                true
            }
        }
        fn answers(&self, _: u64, _: Final) {}
        fn asks(&self, _: Key, _: u64, _: Command) {}
    }

    // A tab whose program went with the window before: it is told of as ended, on each link once, and never started.
    #[test]
    fn a_tab_that_comes_is_ended_and_each_link_hears_it_once() {
        let _renderer = gpui_kit::platform::current_headless_renderer(); // rings are on its device
        let mut cx = HeadlessAppContext::new(Arc::new(NoopTextSystem::new()));
        let dir = tempfile::tempdir().unwrap();
        let (live, told) = (Rc::new(Cell::new(true)), Rc::new(RefCell::new(Vec::new())));
        let options = AppTabsOptions { data_dir: dir.path().into(), env: Vec::new(), display: (60, 1.0), pane_size: (320.0, 240.0) };
        let link = Link { live: live.clone(), told: told.clone() };
        let tabs = cx.update(|cx| cx.new(|cx| AppTabs::new(link, options, cx)));
        let key = |tab: u64| Key { tab: TabId::here(tab), born: tab };
        let launch = Launch { session: SessionId::here(1), title: "A".into(), argv: vec!["/usr/bin/false".into()], folder: Some("/".into()), by_agent: false };
        cx.update(|cx| {
            tabs.update(cx, |tabs, cx| {
                tabs.comes(key(5), launch.clone(), false, cx);
                tabs.comes(key(6), launch, true, cx);
                tabs.view(key(5).tab).unwrap().clone().update(cx, |tab, cx| {
                    let mut ring = FrameRing::local(5, cx).unwrap();
                    assert!(ring.resize(64, 48, 1.0));
                    tab.slot = Some(SurfaceSlot::new(ring));
                    tab.turn(cx);
                });
            });
        });
        let heard = || std::mem::take(&mut *told.borrow_mut()).into_iter().map(|news| (news.tab, news.state, news.pid, news.door.is_some())).collect::<Vec<_>>();
        let ended = |tab| (key(tab).tab, AppState::Exited, None, false);
        assert_eq!(heard(), [ended(5)], "whoever is about to be started hasn't ended");
        cx.update(|cx| tabs.update(cx, |tabs, cx| tabs.set_display(120, 2.0, cx)));
        assert_eq!(heard(), [], "it has that");
        live.set(false);
        cx.update(|cx| {
            tabs.update(cx, |tabs, cx| {
                tabs.work_ends(key(5), cx);
                live.set(true);
                tabs.tell_again(Key { born: 99, ..key(5) }, true, cx); // (of a tab that had this id before)
                [5, 6].into_iter().for_each(|tab| tabs.tell_again(key(tab), true, cx));
            });
        });
        assert_eq!(heard(), [ended(5), ended(6)]);
    }
}
