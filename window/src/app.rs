//! GPUI application shell, zero-polling `deckhand-core-serve` bridge, `deckhand shot`, and
//! `deckhand check` (docs/plans/gpui-frontend-rewrite.md, W0-C).

use std::collections::VecDeque;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::rc::Rc;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::task::{Poll, Waker};
use std::time::{Duration, Instant};

use deckhand_core_client::args::AppArgs;
#[cfg(unix)]
use deckhand_core_client::client::{CORE_START_WAIT, RECONNECT_BACKOFF};
use deckhand_core_client::env::{Env, Hook};
#[cfg(unix)]
use deckhand_core_client::{DialError, Link, Reconnect, Turn};
use deckhand_wire::facts::WindowFacts;
use deckhand_wire::frame::JSON_CHANNEL;
use deckhand_wire::msg::out;
use deckhand_wire::request::WindowOp;
use deckhand_wire::result::CommandResult;
use deckhand_wire::{CloseReason, CoreMsg, Kind, OwnedFrame, Transport, ViewStore, WindowHost, run_request};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::label::Label;
use gpui_kit::component::{Theme, ThemeMode, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::{AnyView, App, AsyncApp, Bounds, Context, Entity, FocusHandle, HeadlessAppContext, Role, SharedString, WeakEntity, Window, WindowBounds, WindowOptions, div, px, rgb, size};
use serde_json::{Value, json};

use crate::TEST_HOOKS;
use crate::surfaces::{self, CoreLink, Surfaces, SurfacesEvent, SurfacesOptions, metal_device_registry_id};

/// What apps are told the screen shows a second at most: GPUI does not say what it does.
const DISPLAY_FPS: u32 = 60;

const DEFAULT_SHOT_PATH: &str = "deckhand-shot.png";
const SHOT_WIDTH_PX: f32 = 960.0;
const SHOT_HEIGHT_PX: f32 = 640.0;
const SHOT_CONNECT_WAIT: Duration = Duration::from_secs(3);
const SHOT_FULL_WAIT: Duration = Duration::from_secs(3);

/// What the bridge holds for the UI at most: past either bound the link's reader waits, then the
/// core's socket (transport.rs's backlog), never this process's memory.
const BRIDGE_MAX_BATCHES: usize = 64;
const BRIDGE_MAX_BYTES: usize = 4 << 20;
/// One batch at most (its last frame may pass the bytes).
const BATCH_MAX_FRAMES: usize = 256;
const BATCH_MAX_BYTES: usize = 1 << 20;
/// How long the bridge blocks for a frame at a time (a close wakes it).
const LINK_IDLE_WAIT: Duration = Duration::from_secs(3600);

/// Read-only projection extracted from [`ViewStore`] for the W0-C status view.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CoreSnapshot {
    pub rev: u64,
    pub fulls: u64,
    pub selector_count: usize,
    pub workspace_count: usize,
    pub workspace_names: Vec<String>,
    pub session_count: u64,
    pub open_session_count: usize,
    pub left_open: bool,
    pub host_name: String,
    pub theme: String,
}

impl CoreSnapshot {
    pub fn from_store(store: &ViewStore) -> Self {
        let mut snap = Self { rev: store.rev(), fulls: store.fulls(), selector_count: store.selectors().count(), left_open: true, ..Default::default() };

        if let Some(ws) = store.get("workspaces")
            && let Some(items) = ws.value.get("items").and_then(|v| v.as_array())
        {
            snap.workspace_count = items.len();
            snap.workspace_names = items
                .iter()
                .take(5)
                .filter_map(|item| {
                    item.get("name")
                        .and_then(|v| v.as_str())
                        .filter(|s| !s.is_empty())
                        .or_else(|| item.get("label").and_then(|v| v.as_str()))
                        .or_else(|| item.get("cwd").and_then(|v| v.as_str()))
                        .map(ToOwned::to_owned)
                })
                .collect();
        }

        if let Some(sess) = store.get("sessions") {
            snap.session_count = sess.value.get("count").and_then(|v| v.as_u64()).unwrap_or(0);
            if let Some(open) = sess.value.get("open").and_then(|v| v.as_array()) {
                snap.open_session_count = open.len();
            }
        }

        if let Some(st) = store.get("status") {
            if let Some(left) = st.value.get("left_open").and_then(|v| v.as_bool()) {
                snap.left_open = left;
            }
            if let Some(host) = st.value.get("host_name").and_then(|v| v.as_str()) {
                snap.host_name = host.to_string();
            }
        }

        if let Some(settings) = store.get("settings")
            && let Some(theme) = settings.value.get("theme").and_then(|v| v.as_str())
        {
            snap.theme = theme.to_string();
        }

        snap
    }

    /// From get_state's data (src/core/json_write.odin's write_state), counted as the views count:
    /// a missing project is no workspace, Home and a bare Files session are no sessions.
    fn from_state(state: &Value) -> Option<Self> {
        let list = |key: &str| state.get(key).and_then(Value::as_array);
        let text = |v: &Value, key: &str| v.get(key).and_then(Value::as_str).unwrap_or_default().to_string();
        let set = |v: &Value, key: &str| v.get(key).and_then(Value::as_bool).unwrap_or(false);
        let projects: Vec<&Value> = list("projects")?.iter().filter(|p| !set(p, "missing")).collect();
        let sessions = list("open_sessions")?.iter().filter(|s| !set(s, "home") && !(text(s, "agent") == "files" && s["project_id"] == 0)).count();
        Some(Self {
            rev: state["version"].as_u64().unwrap_or(0),
            workspace_count: projects.len(),
            workspace_names: projects.iter().take(5).filter_map(|p| ["name", "label", "cwd"].iter().map(|k| text(p, k)).find(|s| !s.is_empty())).collect(),
            session_count: sessions as u64,
            open_session_count: sessions,
            left_open: state["layout"]["left_open"].as_bool().unwrap_or(true),
            theme: text(&state["settings"], "theme"),
            ..Default::default()
        })
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CoreInfo {
    pub version: String,
    pub generation: i64,
    pub peer_pid: i32,
    pub core_id: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum ConnectionState {
    Connecting(String),
    Connected(CoreInfo),
    Reconnecting(String),
    Disconnected(String),
    /// another machine's Deckhand or a browser took the core (who): never dialled again
    ViewedElsewhere(String),
    /// `deckhand shot` without a window's link: where its numbers are from
    Detached(String),
}

/// `deckhand [--claude] DIR` (src/main.odin's init_separate and launch_start): DIR's project, then
/// one new session in it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
enum Launch {
    #[default]
    None,
    /// for the next link that comes up
    Add { dir: String, claude: bool },
    /// add_project sent as command `id`
    Adding { id: String, dir: String, claude: bool },
    /// the project is there: its session starts once the core knows which harnesses are installed
    Start { project_id: u64, claude: bool },
}

impl Launch {
    fn from_args(args: AppArgs) -> Self {
        let Some(dir) = args.dir else { return Self::None };
        // the core resolves a relative path against its own folder, not this terminal's
        let dir = std::path::absolute(&dir).map_or(dir, |p| p.to_string_lossy().into_owned());
        Self::Add { dir, claude: args.claude }
    }
}

/// launch_start's command for a new session in the project. None: not known yet (the core lists
/// its harnesses in the settings view), or not settled (launch_settled: while the core asks the
/// login shell about a harness it is `pending`, and counts as installed).
fn launch_command(project_id: u64, claude: bool, settings: Option<&Value>) -> Option<Value> {
    let session = |harness: &str| json!({"type": "new_claude_session", "project_id": project_id, "harness": harness});
    if claude {
        return Some(session("claude"));
    }
    let harnesses = settings?.get("harnesses")?.as_array().filter(|l| !l.is_empty())?;
    if harnesses.iter().any(|h| h["pending"] == true) {
        return None;
    }
    let installed = |id: &str| harnesses.iter().any(|h| h["id"] == id && h["installed"] == true);
    let instead = if installed("pi") { None } else { ["claude", "codex", "copilot"].into_iter().find(|h| installed(h)) };
    Some(instead.map_or_else(|| json!({"type": "new_chat", "project_id": project_id}), session))
}

/// The arguments that only a core inside the window's process reads (src/main.odin's init reads
/// them; init_separate, whose core is another process as this window's always is, does not): the
/// core restores its workspace and mints its tokens itself. Said rather than dropped in silence.
fn separate_core_notes(args: &AppArgs) -> Vec<String> {
    let mut notes = Vec::new();
    if args.fresh {
        notes.push("--fresh has no effect: the background core has its workspace open already".to_string());
    }
    if let Some(kind) = &args.token_kind {
        notes.push(format!("--print-token {kind} prints nothing: the background core mints its tokens (Settings › Copy a control token)"));
    }
    notes
}

struct LastResult {
    id: String,
    ok: bool,
    summary: String,
}

pub struct DeckhandApp {
    connection: ConnectionState,
    transport: Option<Arc<Transport>>,
    view_store: ViewStore,
    snapshot: CoreSnapshot,
    deltas_received: u64,
    next_cmd_id: u64,
    last_command: Option<String>,
    last_result: Option<LastResult>,
    last_toast: Option<(String, bool)>,
    launch: Launch,
    /// `transport` as the surfaces have it, and window.facts
    link: Rc<CoreLink>,
    /// None: a picture's window (`deckhand shot`), which runs no tab
    surfaces: Option<Entity<Surfaces>>,
    /// the tab on screen (0: none), and its view
    shown: u64,
    pane: Option<AnyView>,
    quit_requested: bool,
    /// the core process last connected to (hello's `core`)
    core_id: String,
    focus_handle: FocusHandle,
}

/// What this window does of what the core asks (window.request). Everything else has
/// deckhand_wire's answer, a window's that did nothing: a quit is never held, no URL claimed open.
impl WindowHost for DeckhandApp {
    fn quit(&mut self, why: &str) {
        if TEST_HOOKS {
            eprintln!("deckhand: core asked the window to quit: {why}");
        }
        self.quit_requested = true;
    }

    fn viewed_from(&mut self, machine: &str, browser: bool) {
        let who = if machine.is_empty() { "another machine" } else { machine };
        self.set_transport(None);
        self.connection = ConnectionState::ViewedElsewhere(if browser { format!("Viewed in a browser ({who})") } else { format!("Viewed from {who}") });
    }
}

impl DeckhandApp {
    fn new(launch: Launch, window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe_window_activation(window, Self::window_changed).detach();
        cx.observe_window_bounds(window, Self::window_changed).detach(); // its size and its scale
        cx.observe_window_visibility(window, |this, _, window, cx| this.window_changed(window, cx)).detach();
        let link = Rc::new(CoreLink::default());
        link.set_facts(|f| *f = window_facts(window));
        Self {
            connection: ConnectionState::Connecting("Connecting to Deckhand background core...".into()),
            transport: None,
            view_store: ViewStore::new(),
            snapshot: CoreSnapshot::default(),
            deltas_received: 0,
            next_cmd_id: 1,
            last_command: None,
            last_result: None,
            last_toast: None,
            launch,
            link,
            surfaces: None,
            shown: 0,
            pane: None,
            quit_requested: false,
            core_id: String::new(),
            focus_handle: cx.focus_handle(),
        }
    }

    /// From now on the window shows its tabs.
    fn start_surfaces(&mut self, options: SurfacesOptions, window: &mut Window, cx: &mut Context<Self>) {
        let surfaces = cx.new(|cx| Surfaces::new(self.link.clone(), options, cx));
        cx.observe_in(&surfaces, window, |this, _, window, cx| this.show_active(window, cx)).detach();
        cx.subscribe(&surfaces, |this, _, event, cx| {
            if let SurfacesEvent::Toast(text) = event {
                this.last_toast = Some((text.clone(), true));
                cx.notify();
            }
        })
        .detach();
        self.surfaces = Some(surfaces);
    }

    /// The tab with the user's focus is the one on screen, until the window has a shell.
    fn show_active(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(surfaces) = self.surfaces.clone() else { return };
        let tab = if window.is_visible() { surfaces.read(cx).active_tab() } else { 0 };
        let pane = surfaces.update(cx, |s, cx| s.mount(tab, window, cx));
        if self.shown != tab {
            let was = std::mem::replace(&mut self.shown, tab);
            surfaces.update(cx, |s, cx| {
                s.set_visible(was, false, cx);
                s.set_visible(tab, true, cx);
            });
            if let Some(focus) = surfaces.read(cx).focus_handle(tab, cx) {
                window.focus(&focus, cx);
            }
        }
        if self.pane != pane {
            self.pane = pane;
            cx.notify();
        }
    }

    fn set_transport(&mut self, transport: Option<Arc<Transport>>) {
        self.link.connect(transport.clone());
        self.transport = transport;
    }

    fn on_connected(&mut self, info: CoreInfo, transport: Arc<Transport>, cx: &mut Context<Self>) {
        let same_core = !info.core_id.is_empty() && self.core_id == info.core_id;
        self.core_id.clone_from(&info.core_id);
        self.connection = ConnectionState::Connected(info.clone());
        self.set_transport(Some(transport));
        if TEST_HOOKS {
            eprintln!("deckhand: connected core_version={} generation={} peer_pid={}", info.version, info.generation, info.peer_pid);
        }
        self.link.set_facts(|f| f.frames_device = metal_device_registry_id());
        if let Some(surfaces) = &self.surfaces {
            surfaces.update(cx, |s, cx| s.on_link_up(same_core, cx));
        }
        if let Launch::Add { dir, claude } = self.launch.clone()
            && let Some(id) = self.dispatch_command("add_project", &json!({"type": "add_project", "cwd": dir}).to_string(), true, cx)
        {
            self.launch = Launch::Adding { id, dir, claude };
        }
        cx.notify();
    }

    fn window_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut facts = window_facts(window);
        if let Some(surfaces) = &self.surfaces {
            let theirs = surfaces.read(cx).window_facts(cx);
            (facts.frames_service, facts.frames_device, facts.unsaved) = (theirs.frames_service, theirs.frames_device, theirs.unsaved);
            surfaces.update(cx, |s, cx| s.set_display(DISPLAY_FPS, facts.scale, cx));
        }
        self.link.set_facts(|f| *f = facts);
        self.show_active(window, cx);
    }

    /// The core went, for now or for good. What the tabs hold stays.
    fn link_lost(&mut self, cx: &mut Context<Self>) {
        self.set_transport(None);
        if let Some(surfaces) = &self.surfaces {
            surfaces.update(cx, |s, cx| s.on_link_lost(cx));
        }
    }

    /// add_project's answer: the project to start in, or why there is none (nothing starts then,
    /// never a session in whichever project was selected before).
    fn launch_added(&mut self, id: &str, result: &CommandResult) {
        let Launch::Adding { id: adding, dir, claude } = &self.launch else { return };
        if id != adding {
            return;
        }
        self.launch = if result.ok && result.created_id != 0 {
            Launch::Start { project_id: result.created_id, claude: *claude }
        } else {
            eprintln!("Deckhand: {dir}: {}", result.error);
            Launch::None
        };
    }

    fn launch_start(&mut self, cx: &mut Context<Self>) {
        let Launch::Start { project_id, claude } = self.launch else { return };
        let settings = self.view_store.get("settings");
        if let Some(cmd) = launch_command(project_id, claude, settings.as_ref().map(|v| &v.value))
            && self.transport.is_some()
        {
            self.launch = Launch::None;
            self.dispatch_command("new session", &cmd.to_string(), true, cx);
        }
    }

    fn on_reconnecting(&mut self, why: String, cx: &mut Context<Self>) {
        self.link_lost(cx);
        // its answer went with the link: add_project finds the project if it was added
        if let Launch::Adding { dir, claude, .. } = &self.launch {
            self.launch = Launch::Add { dir: dir.clone(), claude: *claude };
        }
        self.connection = ConnectionState::Reconnecting(why);
        cx.notify();
    }

    fn on_disconnected(&mut self, why: String, cx: &mut Context<Self>) {
        self.link_lost(cx);
        self.connection = ConnectionState::Disconnected(why);
        cx.notify();
    }

    fn on_frames(&mut self, frames: Vec<OwnedFrame>, cx: &mut Context<Self>) {
        let mut dirty = false;

        for frame in frames {
            if frame.channel != JSON_CHANNEL
                && let Some(surfaces) = &self.surfaces
            {
                surfaces.update(cx, |s, cx| s.on_frame(&frame, cx));
            }
            if frame.channel != JSON_CHANNEL || frame.kind != Kind::Data as u8 {
                continue;
            }
            let Ok(text) = std::str::from_utf8(&frame.payload) else {
                continue;
            };
            let msg = match CoreMsg::parse(text) {
                Ok(msg) => msg,
                Err(why) => {
                    if let Some(surfaces) = &self.surfaces {
                        surfaces.read(cx).on_unreadable(text, &why);
                    }
                    continue;
                }
            };
            if let Some(surfaces) = &self.surfaces
                && surfaces.update(cx, |s, cx| s.handle_core_msg(&msg, cx))
            {
                continue;
            }
            match msg {
                CoreMsg::ViewFull { rev, views } => {
                    let changed = self.view_store.apply(true, rev, &views);
                    self.snapshot = CoreSnapshot::from_store(&self.view_store);
                    if TEST_HOOKS {
                        eprintln!(
                            "deckhand: view.full rev={} selectors={} workspaces={} sessions={}",
                            self.snapshot.rev, self.snapshot.selector_count, self.snapshot.workspace_count, self.snapshot.session_count
                        );
                    }
                    if !changed.is_empty() || self.snapshot.fulls == 1 {
                        dirty = true;
                    }
                }
                CoreMsg::ViewDelta { rev, views } => {
                    let changed = self.view_store.apply(false, rev, &views);
                    if !changed.is_empty() {
                        self.deltas_received += 1;
                        self.snapshot = CoreSnapshot::from_store(&self.view_store);
                        if TEST_HOOKS {
                            eprintln!("deckhand: view.delta rev={} changed={} left_open={}", self.snapshot.rev, changed.iter().cloned().collect::<Vec<_>>().join(","), self.snapshot.left_open);
                        }
                        dirty = true;
                    }
                }
                CoreMsg::Result { id, result, .. } | CoreMsg::Finished { id, result, .. } => {
                    let summary = format_command_result(&result);
                    if TEST_HOOKS {
                        eprintln!("deckhand: result id={id} ok={} {summary}", result.ok);
                    }
                    self.launch_added(&id, &result);
                    self.last_result = Some(LastResult { id, ok: result.ok, summary });
                    dirty = true;
                }
                CoreMsg::Toast { text, err } => {
                    self.last_toast = Some((text, err));
                    dirty = true;
                }
                CoreMsg::WindowRequest { id, request } => {
                    let transport = self.transport.clone(); // viewed_from lets it go
                    let surface = self.surfaces.clone().and_then(|s| s.update(cx, |s, cx| s.window_request(&request, cx)));
                    let reply = surface.unwrap_or_else(|| run_request(self, &request));
                    if !id.is_empty()
                        && let Some(t) = transport
                    {
                        let _ = t.send_json(&out::reply(&id, &reply));
                    }
                    if request.op == WindowOp::ViewedFrom {
                        self.link_lost(cx);
                        dirty = true;
                    }
                }
                CoreMsg::State { .. }
                | CoreMsg::ConfirmationParked { .. }
                | CoreMsg::DocPatch(_)
                | CoreMsg::TabHostCall { .. }
                | CoreMsg::Term { .. }
                | CoreMsg::ModsUiBundle { .. }
                | CoreMsg::Unknown { .. } => {}
            }
        }

        self.launch_start(cx);
        if dirty {
            cx.notify();
        }
        if self.quit_requested {
            cx.quit();
        }
    }

    /// Sends a ui command (now: run at once, else queued behind the others). Its id, if it went.
    fn dispatch_command(&mut self, label: &str, command_json: &str, now: bool, cx: &mut Context<Self>) -> Option<String> {
        let Some(transport) = &self.transport else {
            self.last_result = Some(LastResult { id: "-".into(), ok: false, summary: "not connected to core".into() });
            cx.notify();
            return None;
        };
        let id = format!("w{}", self.next_cmd_id);
        self.next_cmd_id += 1;
        self.last_command = Some(format!("{id}: {label}"));
        cx.notify();
        if let Err(err) = transport.send_json(&out::command(&id, command_json, now, "")) {
            self.last_result = Some(LastResult { id, ok: false, summary: format!("send failed: {err:?}") });
            return None;
        }
        Some(id)
    }

    fn dispatch_toggle_sidebar(&mut self, cx: &mut Context<Self>) {
        let next = !self.snapshot.left_open;
        let json = format!(r#"{{"type":"set_layout","left_open":{next}}}"#);
        self.dispatch_command(&format!("set_layout(left_open={next})"), &json, false, cx);
    }

    fn dispatch_get_state(&mut self, cx: &mut Context<Self>) {
        self.dispatch_command("get_state", r#"{"type":"get_state"}"#, false, cx);
    }
}

impl Render for DeckhandApp {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (status_badge, status_color, core_detail) = match &self.connection {
            ConnectionState::Connecting(msg) => ("CONNECTING", rgb(0xd08770), msg.clone()),
            ConnectionState::Connected(info) => {
                let ver = if info.version.is_empty() { "dev" } else { info.version.as_str() };
                ("CONNECTED", rgb(0xa3be8c), format!("Core {ver} · gen {} · pid {}", info.generation, info.peer_pid))
            }
            ConnectionState::Reconnecting(why) => ("RECONNECTING", rgb(0xebcb8b), why.clone()),
            ConnectionState::Disconnected(why) => ("OFFLINE", rgb(0xbf616a), why.clone()),
            ConnectionState::ViewedElsewhere(who) => ("VIEWED ELSEWHERE", rgb(0xb48ead), who.clone()),
            ConnectionState::Detached(source) => ("SNAPSHOT", rgb(0x88c0d0), source.clone()),
        };

        let device = self.link.facts().frames_device;
        let metal_label = if device != 0 { format!("gpui-fast 0.1.24 · Metal GPU 0x{device:x}") } else { "gpui-fast 0.1.24 · Metal".to_string() };
        let host_label = if self.snapshot.host_name.is_empty() { "local".to_string() } else { self.snapshot.host_name.clone() };
        let theme_label = if self.snapshot.theme.is_empty() { "default".to_string() } else { self.snapshot.theme.clone() };
        let sidebar_state = if self.snapshot.left_open { "open" } else { "collapsed" };

        let result_line = match &self.last_result {
            Some(r) => format!("[{}] {} — {}", r.id, if r.ok { "ok" } else { "error" }, r.summary),
            None => "No command dispatched yet.".to_string(),
        };
        let command_line = self.last_command.clone().unwrap_or_else(|| "Idle — click a button to dispatch over core.sock".into());

        let ws_preview = if self.snapshot.workspace_names.is_empty() { "No workspaces loaded yet".to_string() } else { self.snapshot.workspace_names.join(" · ") };

        let dashboard = v_flex()
            .gap(px(16.0))
            // Live ViewStore Metrics Grid
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap(px(12.0))
                    .child(metric_card("Workspaces", format!("{}", self.snapshot.workspace_count), ws_preview))
                    .child(metric_card("Sessions", format!("{}", self.snapshot.session_count), format!("{} open in view", self.snapshot.open_session_count)))
                    .child(metric_card(
                        "View Stream",
                        format!("rev {}", self.snapshot.rev),
                        format!("{} full · {} delta · {} selectors", self.snapshot.fulls, self.deltas_received, self.snapshot.selector_count),
                    ))
                    .child(metric_card("Desk State", sidebar_state.to_string(), format!("host: {host_label} · theme: {theme_label}"))),
            )
            // Interactive Command Dispatch Panel
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(12.0))
                    .p(px(16.0))
                    .rounded(px(10.0))
                    .bg(rgb(0x181d26))
                    .border_1()
                    .border_color(rgb(0x273040))
                    .child(
                        div().flex().flex_row().items_center().justify_between().child(Label::new("Live Core Command Dispatch")).child(
                            div()
                                .flex()
                                .flex_row()
                                .gap(px(8.0))
                                .child(Button::new("toggle-sidebar").primary().label("Toggle Sidebar").on_click(cx.listener(|this, _, _, cx| this.dispatch_toggle_sidebar(cx))))
                                .child(Button::new("ping-core").label("Ping Core").on_click(cx.listener(|this, _, _, cx| this.dispatch_get_state(cx)))),
                        ),
                    )
                    .child(div().text_sm().text_color(rgb(0x9aa7ba)).child(format!("Last command: {command_line}")))
                    .child(div().text_sm().text_color(rgb(0xc8d4e3)).child(format!("Last result:  {result_line}")))
                    .when_some(self.last_toast.clone(), |el, (text, is_err)| el.child(div().text_sm().text_color(if is_err { rgb(0xbf616a) } else { rgb(0x88c0d0) }).child(format!("Toast: {text}")))),
            );

        div()
            .id("deckhand-root")
            .track_focus(&self.focus_handle)
            .role(Role::Main)
            .flex()
            .flex_col()
            .size_full()
            .bg(rgb(0x11141a))
            .text_color(rgb(0xe6edf5))
            .p(px(24.0))
            .gap(px(16.0))
            // Header
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .pb(px(12.0))
                    .border_b_1()
                    .border_color(rgb(0x252c38))
                    .child(
                        div().flex().flex_col().gap(px(4.0)).child(div().text_xl().text_color(rgb(0xf4f7fb)).child("Deckhand 2.0")).child(div().text_sm().text_color(rgb(0x8e9bae)).child(metal_label)),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(10.0))
                            .child(div().px(px(10.0)).py(px(4.0)).rounded(px(6.0)).bg(rgb(0x1b212c)).text_color(status_color).text_sm().child(status_badge))
                            .child(div().text_sm().text_color(rgb(0xa7b3c5)).child(core_detail)),
                    ),
            )
            .when_some(self.pane.clone(), |el, pane| {
                let note = self.last_toast.clone().map(|(text, _)| text).or_else(|| Some(self.surfaces.as_ref()?.read(cx).diff_note(self.shown)?.to_string()));
                el.when_some(note, |el, note| el.child(div().text_sm().text_color(rgb(0x88c0d0)).child(note))).child(div().flex_1().min_h_0().w_full().overflow_hidden().child(pane))
            })
            .when(self.pane.is_none(), |el| el.child(dashboard))
    }
}

fn metric_card(title: &str, value: String, subtitle: String) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .flex_1()
        .gap(px(6.0))
        .p(px(14.0))
        .rounded(px(10.0))
        .bg(rgb(0x181d26))
        .border_1()
        .border_color(rgb(0x273040))
        .child(div().text_xs().text_color(rgb(0x8e9bae)).child(SharedString::from(title.to_string())))
        .child(div().text_2xl().text_color(rgb(0xf4f7fb)).child(SharedString::from(value)))
        .child(div().text_xs().text_color(rgb(0x9aa7ba)).child(SharedString::from(subtitle)))
}

fn format_command_result(result: &CommandResult) -> String {
    if !result.ok {
        return if result.error.is_empty() { "failed".into() } else { result.error.clone() };
    }
    if result.pending {
        return "pending".into();
    }
    let data = result.data_text();
    if data.is_empty() {
        "ok".into()
    } else if data.len() > 80 {
        format!("data ({} bytes)", data.len())
    } else {
        data.to_string()
    }
}

/// What only the window knows (client_facts, client_layout_facts in src/client*.odin). The whole
/// content is the panes' area until this window has a sidebar.
fn window_facts(window: &Window) -> WindowFacts {
    let scale = window.scale_factor();
    let content = window.viewport_size();
    WindowFacts {
        active: window.is_window_active(),
        dpi: scale,
        scale,
        frames_device: metal_device_registry_id(),
        centre: [f32::from(content.width) * scale, f32::from(content.height) * scale, scale],
        exe: std::env::current_exe().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default(),
        hidden: !window.is_visible(), // hidden, minimised or covered
        ..Default::default()
    }
}

/// Runs `deckhand check`: CLI entrypoint stub ready for W2-B layout/kit/schema checks.
pub fn run_check() -> i32 {
    let backend = if gpui_kit::GPUI_FAST { "gpui-fast 0.1.24" } else { "gpui 0.3.0" };
    println!("deckhand check: ok (backend={backend}, test_hooks={TEST_HOOKS})");
    0
}

/// Runs the interactive GPUI window attached to live `deckhand-core-serve`.
pub fn run_window(app_args: AppArgs, gui: bool) {
    for note in separate_core_notes(&app_args) {
        eprintln!("Deckhand: {note}");
    }
    let launch = Launch::from_args(app_args);
    gpui_kit::application().with_assets(gpui_kit::assets::Assets).run(move |cx: &mut App| {
        gpui_kit::init(cx);
        surfaces::init(cx);

        let bounds = Bounds::centered(None, size(px(SHOT_WIDTH_PX), px(SHOT_HEIGHT_PX)), cx);
        let opts = WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), focus: true, show: true, ..Default::default() };

        #[cfg(unix)]
        let queue = BridgeQueue::new();
        #[cfg(unix)]
        quit_with_last_window(queue.clone(), cx);
        let opening = gpui_kit::open_window(opts, cx, |window, cx| {
            cx.new(|cx| {
                let mut app = DeckhandApp::new(launch, window, cx);
                app.start_surfaces(SurfacesOptions::of_this_user((DISPLAY_FPS, window.scale_factor()), (SHOT_WIDTH_PX, SHOT_HEIGHT_PX)), window, cx);
                app
            })
        });
        cx.spawn(async move |cx| {
            let view = match opening.await {
                Ok((_window, view)) => view,
                Err(err) => {
                    eprintln!("Deckhand: cannot open a window: {err:#}");
                    cx.update(|cx| cx.quit());
                    return;
                }
            };
            let weak = view.downgrade();
            drop(view); // the window's own: it goes when the window closes
            #[cfg(unix)]
            {
                if let Err(err) = spawn_core_bridge(queue.clone(), CoreDial { gui }) {
                    queue.push(BridgeEvent::Disconnected(format!("cannot start the core link: {err}")));
                }
                follow_bridge(queue, weak, cx).await;
            }
            #[cfg(not(unix))]
            let _ = (weak, gui);
        })
        .detach();
    });
}

/// Closing the last window ends the core link at once, then the app: on macOS GPUI would keep the
/// process, and with it the core's one window link, with nothing on screen.
#[cfg(unix)]
fn quit_with_last_window(queue: Arc<BridgeQueue>, cx: &mut App) {
    cx.on_window_closed(move |cx, _| {
        if cx.windows().is_empty() {
            queue.close();
            cx.quit();
        }
    })
    .detach();
}

/// Hands the bridge's events to the view until the bridge ends or the view is gone.
#[cfg(unix)]
async fn follow_bridge(queue: Arc<BridgeQueue>, view: WeakEntity<DeckhandApp>, cx: &mut AsyncApp) {
    while let Some(ev) = queue.next().await {
        let alive = view.update(cx, |v, cx| match ev {
            BridgeEvent::Connected(info, transport) => v.on_connected(info, transport, cx),
            BridgeEvent::Frames(frames) => v.on_frames(frames, cx),
            BridgeEvent::Reconnecting(why) => v.on_reconnecting(why, cx),
            BridgeEvent::Disconnected(why) => v.on_disconnected(why, cx),
        });
        if alive.is_err() {
            queue.close();
            return;
        }
    }
}

/// Runs `deckhand shot [--attach] [OUT.png]`: renders the GPUI view through GPUI's offscreen GPU
/// renderer (`render_to_image` — no screen recording permission required), writes a PNG, and exits.
/// Its numbers come over the control socket when DECKHAND_SOCKET and DECKHAND_TOKEN are set
/// (populate_shot).
pub fn run_shot(out: Option<String>, attach: bool, gui: bool) -> i32 {
    let out_path = PathBuf::from(out.unwrap_or_else(|| DEFAULT_SHOT_PATH.to_string()));
    match capture_shot(&out_path, attach, gui) {
        Ok((w, h, snap)) => {
            println!("deckhand shot: {} ({w}x{h}, fulls={}, rev={}, workspaces={}, sessions={})", out_path.display(), snap.fulls, snap.rev, snap.workspace_count, snap.session_count);
            0
        }
        Err(err) => {
            eprintln!("deckhand shot: {err:#}");
            1
        }
    }
}

pub(crate) fn ready<T: 'static>(task: gpui_kit::Task<T>) -> T {
    use std::future::Future as _;
    let mut task = std::pin::pin!(task);
    match task.as_mut().poll(&mut std::task::Context::from_waker(std::task::Waker::noop())) {
        std::task::Poll::Ready(v) => v,
        std::task::Poll::Pending => panic!("headless GPUI task did not resolve after run_until_parked"),
    }
}

fn capture_shot(out_path: &Path, attach: bool, gui: bool) -> anyhow::Result<(u32, u32, CoreSnapshot)> {
    let mut cx = HeadlessAppContext::with_platform(gpui_kit::platform::current_platform(true).text_system(), Arc::new(gpui_kit::assets::Assets), gpui_kit::platform::current_headless_renderer);
    cx.update(|cx| {
        gpui_kit::init(cx);
        Theme::change(ThemeMode::Dark, None, cx);
    });

    let opening = cx.update(|cx| {
        gpui_kit::open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds { origin: Default::default(), size: size(px(SHOT_WIDTH_PX), px(SHOT_HEIGHT_PX)) })),
                focus: false,
                show: false,
                ..Default::default()
            },
            cx,
            |window, cx| cx.new(|cx| DeckhandApp::new(Launch::None, window, cx)),
        )
    });
    cx.run_until_parked();
    let (handle, view) = ready(opening)?;

    #[cfg(unix)]
    {
        let env = Env::process(TEST_HOOKS);
        let target = deckhand_core_client::ctl::ctl_target(|k| env.get(k));
        populate_shot(&mut cx, &view, attach, target, || dial_core(DialHow::Initial, SHOT_CONNECT_WAIT, gui));
    }
    #[cfg(not(unix))]
    let _ = (attach, gui);

    cx.run_until_parked();
    let img = cx.capture_screenshot(handle)?;
    if let Some(parent) = out_path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)?;
    }
    img.save(out_path)?;
    let snap = cx.read_entity(&view, |v, _| v.snapshot.clone());
    Ok((img.width(), img.height(), snap))
}

/// The shot's numbers, synchronously (bounded). The core has one window link and the newest wins:
/// it tells the window that had it to quit (window_link.odin's core_attach_window_sock). So a shot
/// only asks get_state over the control socket (target), or shows none; it dials the window's link
/// for `--attach` alone.
#[cfg(unix)]
fn populate_shot(cx: &mut HeadlessAppContext, view: &Entity<DeckhandApp>, attach: bool, target: Option<(String, String)>, dial: impl FnOnce() -> Result<Link, DialError>) {
    if attach {
        return attach_shot(cx, view, dial());
    }
    let (source, snapshot) = match target.map(control_snapshot) {
        None => ("not connected (DECKHAND_SOCKET and DECKHAND_TOKEN are not set)".to_string(), None),
        Some(Ok(snapshot)) => ("read over the control socket".to_string(), Some(snapshot)),
        Some(Err(why)) => {
            eprintln!("deckhand shot: {why}");
            (why, None)
        }
    };
    cx.update(|cx| {
        view.update(cx, |v, cx| {
            v.connection = ConnectionState::Detached(source);
            v.snapshot = snapshot.unwrap_or_default();
            cx.notify();
        });
    });
}

/// get_state over the control socket, as `deckhand --ctl` asks it.
#[cfg(unix)]
fn control_snapshot(target: (String, String)) -> Result<CoreSnapshot, String> {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let status = deckhand_core_client::ctl::ctl_main(&[r#"{"type":"get_state"}"#.to_string()], Some(target), &mut out, &mut err, SHOT_CONNECT_WAIT);
    let replies = String::from_utf8_lossy(&out);
    let snapshot = replies.lines().filter_map(|l| serde_json::from_str::<Value>(l).ok()).find_map(|v| CoreSnapshot::from_state(&v["result"]["data"]));
    snapshot.filter(|_| status == 0).ok_or_else(|| {
        let why = String::from_utf8_lossy(&err).trim().to_string();
        if why.is_empty() { "get_state over the control socket gave no workspace state".to_string() } else { why }
    })
}

#[cfg(unix)]
fn attach_shot(cx: &mut HeadlessAppContext, view: &Entity<DeckhandApp>, dialled: Result<Link, DialError>) {
    let link = match dialled {
        Ok(link) => link,
        Err(e) => {
            cx.update(|cx| view.update(cx, |v, cx| v.on_disconnected(e.why, cx)));
            return;
        }
    };
    let info = core_info(&link);
    let transport = Arc::new(link.transport);
    let _ = transport.send_json(&out::view_subscribe(&[]));
    cx.update(|cx| {
        view.update(cx, |v, cx| v.on_connected(info, transport.clone(), cx));
    });

    let deadline = Instant::now() + SHOT_FULL_WAIT;
    while Instant::now() < deadline {
        let left = deadline.saturating_duration_since(Instant::now());
        match transport.recv_timeout(left.min(Duration::from_millis(250))) {
            Ok(Some(first)) => {
                let batch = gather_batch(&transport, first);
                let has_full = cx.update(|cx| {
                    view.update(cx, |v, cx| {
                        v.on_frames(batch, cx);
                        v.view_store.fulls() > 0
                    })
                });
                if has_full {
                    break;
                }
            }
            Ok(None) => continue,
            Err(_) => break,
        }
    }
    transport.close();
}

#[cfg(unix)]
fn core_info(link: &Link) -> CoreInfo {
    CoreInfo { version: link.hello.version.clone(), generation: link.hello.generation, peer_pid: link.peer.pid, core_id: link.hello.core.clone() }
}

/// Which dial this is (client_core.odin's client_core_connect, client_core_reconnect).
#[cfg(unix)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DialHow {
    /// the first attach: a core that is not this app's is handed over to the bundled one
    Initial,
    /// never a handover: the core that answers is the supervisor's or a successor's
    Reconnect,
}

#[cfg(unix)]
fn dial_core(how: DialHow, start_wait: Duration, gui: bool) -> Result<Link, DialError> {
    use deckhand_core_client::client::{self, CORE_HANDOVER_WAIT, Dial, handover_to};
    use deckhand_core_client::launch::{LaunchSpec, client_core_launch, core_install};
    use deckhand_core_client::paths::{core_serve_bin_find, core_use_previous_serve, data_dir, runtime_dir};

    let failed = |why: String| DialError { why, timed_out: false, refused_identity_pid: None, other_login: None };
    let env = Env::process(TEST_HOOKS);
    let data = data_dir(&env).ok_or_else(|| failed("cannot resolve Deckhand data directory".to_string()))?;
    let run = runtime_dir(&env, &data).map_err(failed)?;
    let exe = std::env::current_exe().unwrap_or_default();
    let bundled = core_serve_bin_find(&exe);
    let spec = LaunchSpec { gui, ..Default::default() };

    let mut launch_fn = || client_core_launch(&exe, &run, &data, &env, &spec);
    let launch_opt: Option<client::LaunchFn<'_>> = if bundled.is_some() { Some(&mut launch_fn) } else { None };

    let mut dial = Dial::new(&run, "", launch_opt);
    dial.env = env.clone();
    dial.start_wait = start_wait;
    if how == DialHow::Reconnect {
        return dial.dial();
    }

    let use_previous = core_use_previous_serve(&data).is_some();
    let self_hook = env.hook(Hook::CoreHandover) == "self";
    let mut ask = |_msg: &str| false;
    let mut install = |bin: &Path| core_install(bin, &data, &env);

    client::connect(&mut dial, |link| handover_to(link.skew, use_previous, bundled.as_deref(), self_hook, &mut ask, &mut install), CORE_HANDOVER_WAIT)
}

#[cfg(unix)]
enum BridgeEvent {
    Connected(CoreInfo, Arc<Transport>),
    Frames(Vec<OwnedFrame>),
    Reconnecting(String),
    Disconnected(String),
}

#[cfg(unix)]
impl BridgeEvent {
    fn bytes(&self) -> usize {
        match self {
            BridgeEvent::Frames(frames) => frames.iter().map(|f| f.payload.len()).sum(),
            _ => 0,
        }
    }
}

#[cfg(unix)]
#[derive(Default)]
struct QueueState {
    events: VecDeque<BridgeEvent>,
    /// the events' payload bytes
    bytes: usize,
    waker: Option<Waker>,
    /// the link the bridge reads now: a close ends its wait
    transport: Option<Arc<Transport>>,
    /// no more events go in; what is queued still comes out
    closed: bool,
}

#[cfg(unix)]
impl QueueState {
    /// One event always fits an empty queue (a view.full over the whole budget).
    fn room(&self, n: usize) -> bool {
        self.events.is_empty() || (self.events.len() < BRIDGE_MAX_BATCHES && self.bytes + n <= BRIDGE_MAX_BYTES)
    }

    fn check(&self) {
        debug_assert!(self.events.len() <= BRIDGE_MAX_BATCHES);
        debug_assert!(self.bytes <= BRIDGE_MAX_BYTES || self.events.len() == 1, "{} bytes in {} events", self.bytes, self.events.len());
        debug_assert!(!self.events.is_empty() || self.bytes == 0);
    }
}

/// The bounded handoff from the bridge's thread to GPUI's foreground executor: a full queue blocks
/// the bridge (so the link's own backpressure holds), and the UI is woken only through its Waker.
#[cfg(unix)]
#[derive(Default)]
struct BridgeQueue {
    st: Mutex<QueueState>,
    /// room came, or the queue closed
    changed: Condvar,
}

#[cfg(unix)]
impl BridgeQueue {
    fn new() -> Arc<Self> {
        Arc::default()
    }

    fn lock(&self) -> MutexGuard<'_, QueueState> {
        self.st.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Queues ev, waiting for room. False: closed, and ev is dropped.
    fn push(&self, ev: BridgeEvent) -> bool {
        let n = ev.bytes();
        let mut st = self.changed.wait_while(self.lock(), |st| !st.closed && !st.room(n)).unwrap_or_else(|e| e.into_inner());
        if st.closed {
            return false;
        }
        st.events.push_back(ev);
        st.bytes += n;
        st.check();
        let waker = st.waker.take();
        drop(st);
        if let Some(w) = waker {
            w.wake();
        }
        true
    }

    /// The link the bridge reads from now on. False: closed meanwhile, and so is the link.
    fn set_transport(&self, transport: &Arc<Transport>) -> bool {
        let mut st = self.lock();
        let old = st.transport.replace(transport.clone());
        let closed = st.closed;
        drop(st);
        drop(old); // its threads are joined: never under the lock
        if closed {
            transport.close();
        }
        !closed
    }

    /// The bridge is done: the owner takes what is queued, then hears the end.
    fn finish(&self) {
        let mut st = self.lock();
        st.closed = true;
        let waker = st.waker.take();
        drop(st);
        self.changed.notify_all();
        if let Some(w) = waker {
            w.wake();
        }
    }

    /// The owner is done: the link closes, and whatever the bridge waits for ends.
    fn close(&self) {
        self.finish();
        let transport = self.lock().transport.take();
        if let Some(t) = transport {
            t.close();
        }
    }

    fn is_closed(&self) -> bool {
        self.lock().closed
    }

    /// Waits d, or until the queue closes.
    fn pause(&self, d: Duration) {
        let _ = self.changed.wait_timeout_while(self.lock(), d, |st| !st.closed);
    }

    fn next(self: &Arc<Self>) -> BridgeNext {
        BridgeNext(self.clone())
    }
}

#[cfg(unix)]
struct BridgeNext(Arc<BridgeQueue>);

#[cfg(unix)]
impl Future for BridgeNext {
    type Output = Option<BridgeEvent>;

    fn poll(self: Pin<&mut Self>, cx: &mut std::task::Context<'_>) -> Poll<Self::Output> {
        let mut st = self.0.lock();
        if let Some(ev) = st.events.pop_front() {
            st.bytes -= ev.bytes();
            st.check();
            drop(st);
            self.0.changed.notify_all();
            return Poll::Ready(Some(ev));
        }
        if st.closed {
            return Poll::Ready(None);
        }
        st.waker = Some(cx.waker().clone());
        Poll::Pending
    }
}

/// How the bridge reaches a core and tells the time (tests: their own).
#[cfg(unix)]
trait CoreDialer {
    fn dial(&mut self, how: DialHow) -> Result<Link, DialError>;
    fn now(&self) -> Instant {
        Instant::now()
    }
    /// Waits d between two turns of the reconnect policy, or until the queue closes.
    fn pause(&mut self, tx: &BridgeQueue, d: Duration) {
        tx.pause(d);
    }
}

#[cfg(unix)]
struct CoreDial {
    gui: bool,
}

#[cfg(unix)]
impl CoreDialer for CoreDial {
    fn dial(&mut self, how: DialHow) -> Result<Link, DialError> {
        dial_core(how, CORE_START_WAIT, self.gui)
    }
}

#[cfg(unix)]
fn spawn_core_bridge(tx: Arc<BridgeQueue>, mut dialer: impl CoreDialer + Send + 'static) -> std::io::Result<std::thread::JoinHandle<()>> {
    std::thread::Builder::new().name("deckhand-core-link".into()).spawn(move || {
        run_bridge(&tx, &mut dialer);
        tx.finish();
    })
}

/// The link's life (client_core.odin): one attach, then a reconnect whenever the link is lost,
/// until the policy gives up, the core says quit, another viewer takes it, or the window goes.
#[cfg(unix)]
fn run_bridge(tx: &BridgeQueue, dialer: &mut dyn CoreDialer) {
    let mut lost = match attach(tx, dialer, DialHow::Initial) {
        Attach::Up(transport) => match pump(tx, &transport, None) {
            Pumped::Lost(why) => why,
            Pumped::State | Pumped::Stopped => return,
        },
        Attach::NoState(why) => why,
        // no core to begin with (15 s and its launches are in the dial), or one this window can't use
        Attach::NotDialled(e) => {
            tx.push(BridgeEvent::Disconnected(e.why));
            return;
        }
        Attach::Stopped => return,
    };
    // one for every outage: a link that comes up and drops again spends the same minute's budget
    let mut reconnect = Reconnect::default();
    loop {
        if !tx.push(BridgeEvent::Reconnecting(lost)) {
            return;
        }
        let Some(transport) = redial(tx, dialer, &mut reconnect) else { return };
        lost = match pump(tx, &transport, None) {
            Pumped::Lost(why) => why,
            Pumped::State | Pumped::Stopped => return,
        };
    }
}

/// client_core_tick until the link is up again. None: given up (and said), or stopped.
#[cfg(unix)]
fn redial(tx: &BridgeQueue, dialer: &mut dyn CoreDialer, reconnect: &mut Reconnect) -> Option<Arc<Transport>> {
    while !tx.is_closed() {
        let mut up = None;
        let mut stopped = false;
        let turn = reconnect.tick(dialer.now(), &mut || match attach(tx, dialer, DialHow::Reconnect) {
            Attach::Up(transport) => {
                up = Some(transport);
                Ok(())
            }
            Attach::Stopped => {
                stopped = true;
                Ok(())
            }
            Attach::NoState(why) => Err((why, false)),
            Attach::NotDialled(e) => Err((e.why, e.timed_out)),
        });
        if stopped {
            return None;
        }
        match turn {
            Turn::Reconnected { .. } => return up,
            Turn::GaveUp(why) => {
                tx.push(BridgeEvent::Disconnected(why));
                return None;
            }
            Turn::Retry { why, .. } => {
                if !tx.push(BridgeEvent::Reconnecting(why)) {
                    return None;
                }
            }
            Turn::Wait => {}
        }
        dialer.pause(tx, RECONNECT_BACKOFF); // every backoff is a multiple of it
    }
    None
}

#[cfg(unix)]
enum Attach {
    /// the core's state came: only now is a reconnect one that worked
    Up(Arc<Transport>),
    NotDialled(DialError),
    /// it answered the hello, then sent no state (client_core_subscribe)
    NoState(String),
    Stopped,
}

/// One dial and its subscribe, up to the first view.full.
#[cfg(unix)]
fn attach(tx: &BridgeQueue, dialer: &mut dyn CoreDialer, how: DialHow) -> Attach {
    let link = match dialer.dial(how) {
        Ok(link) => link,
        Err(e) => return Attach::NotDialled(e),
    };
    let info = core_info(&link);
    let transport = Arc::new(link.transport);
    let _ = transport.send_json(&out::view_subscribe(&[]));
    if !tx.set_transport(&transport) || !tx.push(BridgeEvent::Connected(info, transport.clone())) {
        return Attach::Stopped;
    }
    match pump(tx, &transport, Some(Instant::now() + CORE_START_WAIT)) {
        Pumped::State => Attach::Up(transport),
        Pumped::Stopped => Attach::Stopped,
        Pumped::Lost(why) => {
            transport.close(); // the core sees the end and lets it go
            Attach::NoState(format!("Deckhand's background core sent no state ({why})"))
        }
    }
}

#[cfg(unix)]
enum Pumped {
    /// view.full came (only with state_by)
    State,
    /// never dialled again: the window goes, the core said quit, or another viewer took it
    Stopped,
    Lost(String),
}

/// Hands the link's frames to the UI until it ends; with state_by, until the core's state came,
/// at the latest then. Blocks in the transport's Condvar: nothing polls.
#[cfg(unix)]
fn pump(tx: &BridgeQueue, transport: &Transport, state_by: Option<Instant>) -> Pumped {
    loop {
        let wait = state_by.map_or(LINK_IDLE_WAIT, |at| at.saturating_duration_since(Instant::now()));
        let batch = match transport.recv_timeout(wait) {
            Ok(Some(first)) => gather_batch(transport, first),
            Ok(None) if state_by.is_some_and(|at| Instant::now() >= at) => return Pumped::Lost("none within 15 s".into()),
            Ok(None) => continue,
            Err(CloseReason::Local) => return Pumped::Stopped,
            Err(reason) => return Pumped::Lost(format!("the core link ended: {}", reason.text())),
        };
        let mut state = false;
        let mut last = false;
        for frame in &batch {
            match link_news(frame) {
                Some(LinkNews::State) => state = true,
                Some(LinkNews::Last) => last = true,
                None => {}
            }
        }
        if !tx.push(BridgeEvent::Frames(batch)) || last {
            return Pumped::Stopped;
        }
        if state && state_by.is_some() {
            return Pumped::State;
        }
    }
}

/// The frames that are there, up to a batch's bounds.
#[cfg(unix)]
fn gather_batch(transport: &Transport, first: OwnedFrame) -> Vec<OwnedFrame> {
    let mut bytes = first.payload.len();
    let mut batch = vec![first];
    while batch.len() < BATCH_MAX_FRAMES
        && bytes < BATCH_MAX_BYTES
        && let Ok(Some(next)) = transport.try_recv()
    {
        bytes += next.payload.len();
        batch.push(next);
    }
    batch
}

/// What a frame says about the link itself. Read on the bridge's thread, before the socket's end
/// is: the UI hears the same frame later, too late to stop a redial.
#[cfg(unix)]
enum LinkNews {
    State,
    /// quit or viewed_from: this link is this window's last
    Last,
}

#[cfg(unix)]
fn link_news(frame: &OwnedFrame) -> Option<LinkNews> {
    if frame.channel != JSON_CHANNEL || frame.kind != Kind::Data as u8 {
        return None;
    }
    let text = std::str::from_utf8(&frame.payload).ok()?;
    if !text.contains(r#""view.full""#) && !text.contains(r#""window.request""#) {
        return None; // most frames: not parsed twice
    }
    match CoreMsg::parse(text).ok()? {
        CoreMsg::ViewFull { .. } => Some(LinkNews::State),
        CoreMsg::WindowRequest { request, .. } if matches!(request.op, WindowOp::Quit | WindowOp::ViewedFrom) => Some(LinkNews::Last),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn core_snapshot_extracts_live_counts_from_view_store() {
        let mut store = ViewStore::new();
        let full = CoreMsg::parse(
            r#"{
                "type":"view.full",
                "rev":7,
                "views":{
                    "workspaces":{"items":[{"name":"deckhand"},{"cwd":"/tmp/demo"}]},
                    "sessions":{"count":3,"open":[{"id":1},{"id":2},{"id":3}]},
                    "status":{"left_open":false,"host_name":"macbook"},
                    "settings":{"theme":"deckhand"}
                }
            }"#,
        )
        .unwrap();
        store.apply_msg(&full);

        let snap = CoreSnapshot::from_store(&store);
        assert_eq!(snap.rev, 7);
        assert_eq!(snap.fulls, 1);
        assert_eq!(snap.selector_count, 4);
        assert_eq!(snap.workspace_count, 2);
        assert_eq!(snap.workspace_names, vec!["deckhand", "/tmp/demo"]);
        assert_eq!(snap.session_count, 3);
        assert_eq!(snap.open_session_count, 3);
        assert!(!snap.left_open);
        assert_eq!(snap.host_name, "macbook");
        assert_eq!(snap.theme, "deckhand");
    }

    #[test]
    fn check_subcommand_reports_gpui_fast_backend() {
        const {
            assert!(gpui_kit::GPUI_FAST, "W0-C locks gpui-fast backend");
        }
        assert_eq!(run_check(), 0);
    }

    #[test]
    fn core_snapshot_counts_get_state_as_the_views_do() {
        let snap = CoreSnapshot::from_state(&state_json()).unwrap();
        assert_eq!((snap.rev, snap.workspace_count, snap.session_count, snap.open_session_count), (41, 2, 2, 2), "no missing project, no Home, no bare Files session");
        assert_eq!(snap.workspace_names, vec!["Desk", "demo"]);
        assert!(!snap.left_open);
        assert_eq!(snap.theme, "graphite");
        assert_eq!(CoreSnapshot::from_state(&json!({"session": 1})), None, "a pi tab's token: its own session only");
    }

    pub(super) fn state_json() -> Value {
        json!({
            "version": 41,
            "projects": [{"id": 1, "name": "Desk", "label": "deckhand", "cwd": "/p/deckhand"}, {"id": 2, "name": "", "label": "demo", "cwd": "/p/demo"}, {"id": 3, "label": "gone", "missing": true}],
            "open_sessions": [
                {"id": 5, "agent": "pi", "project_id": 1},
                {"id": 6, "agent": "claude", "project_id": 2},
                {"id": 7, "agent": "pi", "project_id": 0, "home": true},
                {"id": 8, "agent": "files", "project_id": 0},
            ],
            "layout": {"left_open": false},
            "settings": {"theme": "graphite"},
        })
    }

    // launch_start's order: pi, else Claude Code, else Codex, else Copilot, else a pi chat.
    #[test]
    fn the_session_dir_starts_is_the_installed_harnesses() {
        let settings = |installed: &[&str]| {
            let list: Vec<Value> = ["agy", "claude", "codex", "copilot", "pi"].iter().map(|id| json!({"id": id, "installed": installed.contains(id)})).collect();
            json!({"harnesses": list})
        };
        let start = |installed: &[&str]| launch_command(3, false, Some(&settings(installed))).unwrap();
        let session = |harness: &str| json!({"type": "new_claude_session", "project_id": 3, "harness": harness});
        let chat = json!({"type": "new_chat", "project_id": 3});
        assert_eq!(start(&["pi", "claude", "codex"]), chat);
        assert_eq!(start(&["copilot", "codex", "claude"]), session("claude"));
        assert_eq!(start(&["copilot", "codex"]), session("codex"));
        assert_eq!(start(&["copilot"]), session("copilot"));
        assert_eq!(start(&["agy"]), chat);
        assert_eq!(launch_command(3, false, None), None);
        assert_eq!(launch_command(3, false, Some(&json!({"harnesses": []}))), None, "not gathered yet");
        let asking = json!({"harnesses": [{"id": "claude", "installed": true}, {"id": "pi", "installed": true, "pending": true}]});
        assert_eq!(launch_command(3, false, Some(&asking)), None, "the login shell is still asked about pi");
        assert_eq!(launch_command(3, true, Some(&asking)), Some(session("claude")), "--claude waits for nothing");
        assert_eq!(launch_command(3, true, None), Some(session("claude")));
    }

    #[test]
    fn arguments_only_an_in_process_core_reads_are_said() {
        assert!(separate_core_notes(&AppArgs { dir: Some("/p".into()), claude: true, ..Default::default() }).is_empty());
        let notes = separate_core_notes(&AppArgs { fresh: true, token_kind: Some("script".into()), ..Default::default() });
        assert_eq!(notes.len(), 2);
        assert!(notes[0].starts_with("--fresh") && notes[1].starts_with("--print-token script"), "{notes:?}");
    }
}

/// The bridge, the window and the shot over real Unix sockets.
#[cfg(all(test, unix))]
mod link_tests {
    use std::io::{BufRead, BufReader, Read, Write};
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::sync::mpsc;

    use deckhand_wire::hello::HelloReply;
    use deckhand_wire::skew::Skew;
    use deckhand_wire::transport::Options;
    use deckhand_wire::trust::Peer;
    use gpui_kit::{AnyWindowHandle, NoopTextSystem, WindowVisibility};

    use super::tests::state_json;
    use super::*;

    // ---- a core's end of a link ----

    const VIEW_FULL: &str = r#"{"v":1,"type":"view.full","rev":3,"views":{"status":{"left_open":true}}}"#;
    const QUIT: &str = r#"{"v":1,"type":"window.request","id":"","request":{"op":"quit","text":"another Deckhand window attached"}}"#;
    const VIEWED_FROM: &str = r#"{"v":1,"type":"window.request","id":"","request":{"op":"viewed_from","text":"studio"}}"#;

    fn json_frame(text: &str) -> OwnedFrame {
        OwnedFrame { channel: JSON_CHANNEL, kind: Kind::Data as u8, payload: text.as_bytes().to_vec() }
    }

    fn link_over(sock: UnixStream) -> Link {
        let transport = Transport::open(Box::new(sock), Options::default()).unwrap();
        Link { transport, hello: HelloReply::default(), skew: Skew::Ok, peer: Peer::default() }
    }

    /// A link whose core sent these messages already, and the core's end.
    fn core_that_said(messages: &[&str]) -> (Link, UnixStream) {
        let (window, mut core) = UnixStream::pair().unwrap();
        let mut bytes = Vec::new();
        for m in messages {
            deckhand_wire::frame::encode(&mut bytes, JSON_CHANNEL, Kind::Data, m.as_bytes());
        }
        core.write_all(&bytes).unwrap();
        (link_over(window), core)
    }

    fn dial_error(why: &str, timed_out: bool) -> DialError {
        DialError { why: why.into(), timed_out, refused_identity_pid: None, other_login: None }
    }

    /// Dials by script (the call's number, from 0) on a clock that only `pause` moves.
    struct ScriptedDialer<F> {
        script: F,
        started: Instant,
        paused: Duration,
        /// each dial, and the clock's ms at it
        dials: Vec<(DialHow, u64)>,
    }

    impl<F: FnMut(usize) -> Result<Link, DialError>> ScriptedDialer<F> {
        fn new(script: F) -> Self {
            Self { script, started: Instant::now(), paused: Duration::ZERO, dials: Vec::new() }
        }
    }

    impl<F: FnMut(usize) -> Result<Link, DialError>> CoreDialer for ScriptedDialer<F> {
        fn dial(&mut self, how: DialHow) -> Result<Link, DialError> {
            self.dials.push((how, self.paused.as_millis() as u64));
            assert!(self.dials.len() <= 20, "dialled without end: {:?}", self.dials);
            (self.script)(self.dials.len() - 1)
        }
        fn now(&self) -> Instant {
            self.started + self.paused
        }
        fn pause(&mut self, _: &BridgeQueue, d: Duration) {
            self.paused += d;
        }
    }

    /// A core that says these and ends the connection once the window's subscribe is in. (It closes:
    /// macOS can lose the end of a half-closed Unix socket under a read that already waits.)
    fn says_and_drops(messages: &[&str]) -> Result<Link, DialError> {
        let (link, mut core) = core_that_said(messages);
        std::thread::spawn(move || core.read(&mut [0; 256]));
        Ok(link)
    }

    /// Runs the bridge to its end; its events, by kind (and the reason it was cut off for).
    fn bridge_events<F: FnMut(usize) -> Result<Link, DialError>>(dialer: &mut ScriptedDialer<F>) -> Vec<String> {
        let queue = BridgeQueue::new();
        run_bridge(&queue, dialer);
        queue.finish();
        std::iter::from_fn(|| match poll_queue(&queue) {
            Poll::Ready(ev) => ev,
            Poll::Pending => panic!("a finished queue is never pending"),
        })
        .map(|ev| match ev {
            BridgeEvent::Connected(..) => "connected".into(),
            BridgeEvent::Frames(_) => "frames".into(),
            BridgeEvent::Reconnecting(_) => "reconnecting".into(),
            BridgeEvent::Disconnected(why) => format!("disconnected: {why}"),
        })
        .collect()
    }

    fn poll_queue(queue: &Arc<BridgeQueue>) -> Poll<Option<BridgeEvent>> {
        std::pin::pin!(queue.next()).poll(&mut std::task::Context::from_waker(Waker::noop()))
    }

    // ---- the bridge ----

    // The core says quit or viewed_from and ends the connection in the same breath: never a redial,
    // which would take the view back. Also before its state came, and on a reconnected link.
    #[test]
    fn quit_and_viewed_from_never_reconnect() {
        for last in [QUIT, VIEWED_FROM] {
            for messages in [&[VIEW_FULL, last][..], &[last][..]] {
                let mut dialer = ScriptedDialer::new(|_| says_and_drops(messages));
                let events = bridge_events(&mut dialer);
                assert_eq!(dialer.dials, [(DialHow::Initial, 0)], "{messages:?}");
                assert_eq!((events.first().unwrap().as_str(), events.last().unwrap().as_str()), ("connected", "frames"), "the UI hears it last: {events:?}");
                assert!(!events.contains(&"reconnecting".to_string()), "{events:?}");

                let mut dialer = ScriptedDialer::new(|n| if n == 0 { says_and_drops(&[VIEW_FULL]) } else { says_and_drops(messages) });
                bridge_events(&mut dialer);
                assert_eq!(dialer.dials, [(DialHow::Initial, 0), (DialHow::Reconnect, 0)], "{messages:?} on a reconnected link");
            }
        }
        // another request says nothing about the link: that one is dialled again
        let mut dialer = ScriptedDialer::new(|n| if n == 0 { says_and_drops(&[VIEW_FULL, &QUIT.replace("\"quit\"", "\"sound\"")]) } else { says_and_drops(&[QUIT]) });
        bridge_events(&mut dialer);
        assert_eq!(dialer.dials.len(), 2);
    }

    // A core that attaches the window and drops it, over and over: RECONNECTS_MAX in the minute,
    // then given up, with only the first dial an attach (its handover).
    #[test]
    fn a_core_that_attaches_and_drops_spends_the_reconnect_budget() {
        let mut dialer = ScriptedDialer::new(|_| says_and_drops(&[VIEW_FULL]));
        let events = bridge_events(&mut dialer);
        let mut want = vec![(DialHow::Initial, 0)];
        want.extend([(DialHow::Reconnect, 0); deckhand_core_client::client::RECONNECTS_MAX as usize]);
        assert_eq!(dialer.dials, want);
        assert!(events.last().unwrap().starts_with("disconnected: it tried to reach its background core 6 times in a minute"), "{events:?}");
    }

    // One that says its hello but sends no state has not attached (client_core_subscribe): each try
    // waits twice as long as the one before, as a dial that fails does.
    #[test]
    fn failed_reconnects_back_off_and_give_up() {
        let no_state: fn(usize) -> Result<Link, DialError> = |n| says_and_drops(if n == 0 { &[VIEW_FULL] } else { &[] });
        let refused: fn(usize) -> Result<Link, DialError> = |n| if n == 0 { says_and_drops(&[VIEW_FULL]) } else { Err(dial_error("the background core refused this window", false)) };
        for (script, why) in [(no_state, "Deckhand's background core sent no state"), (refused, "the background core refused this window")] {
            let mut dialer = ScriptedDialer::new(script);
            let events = bridge_events(&mut dialer);
            let at: Vec<u64> = dialer.dials[1..].iter().map(|(how, ms)| (*how == DialHow::Reconnect).then_some(*ms).unwrap()).collect();
            assert_eq!(at, [0, 250, 750, 1750, 3750, 7750]);
            let last = events.last().unwrap();
            assert!(last.starts_with("disconnected: it tried") && last.contains(why), "{events:?}");
        }
    }

    // A dial that waited its whole start wait is final (DialError::timed_out), not tried again.
    #[test]
    fn a_timed_out_reconnect_gives_up_at_once() {
        let why = "Deckhand's background core did not start within 15 s";
        let mut dialer = ScriptedDialer::new(|n| if n == 0 { says_and_drops(&[VIEW_FULL]) } else { Err(dial_error(why, true)) });
        let events = bridge_events(&mut dialer);
        assert_eq!(dialer.dials, [(DialHow::Initial, 0), (DialHow::Reconnect, 0)]);
        assert_eq!(events.last().unwrap(), &format!("disconnected: {why}"));
        // and an attach that fails (a core this window can't use): said, never dialled past
        let mut dialer = ScriptedDialer::new(|_| Err(dial_error("update Deckhand", false)));
        assert_eq!(bridge_events(&mut dialer), ["disconnected: update Deckhand"]);
        assert_eq!(dialer.dials, [(DialHow::Initial, 0)]);
    }

    #[track_caller]
    fn join_within(bridge: std::thread::JoinHandle<()>, wait: Duration) {
        let start = Instant::now();
        while !bridge.is_finished() {
            assert!(start.elapsed() < wait, "the bridge's thread still runs after {wait:?}");
            std::thread::sleep(Duration::from_millis(1));
        }
        bridge.join().unwrap();
    }

    #[test]
    fn closing_the_queue_ends_a_blocked_link() {
        let queue = BridgeQueue::new();
        let (link, _core) = core_that_said(&[VIEW_FULL]);
        let mut only = Some(link);
        let bridge = spawn_core_bridge(queue.clone(), ScriptedDialer::new(move |_| Ok(only.take().expect("one dial")))).unwrap();
        // connected and its state here: the bridge then blocks for the next frame
        let deadline = Instant::now() + Duration::from_secs(5);
        let transport = loop {
            assert!(Instant::now() < deadline, "the bridge never connected");
            if let Poll::Ready(Some(BridgeEvent::Connected(_, t))) = poll_queue(&queue) {
                break t;
            }
        };
        std::thread::sleep(Duration::from_millis(50));
        assert!(!bridge.is_finished() && !transport.is_closed());
        queue.close();
        join_within(bridge, Duration::from_millis(500));
        assert_eq!(transport.reason(), CloseReason::Local);
        // a link that comes up after the close is closed too
        let (late, _core) = core_that_said(&[]);
        let late = Arc::new(late.transport);
        assert!(!queue.set_transport(&late) && late.is_closed());
        assert!(!queue.push(BridgeEvent::Frames(vec![])));
    }

    /// Pushes from another thread; the push's answer comes once it returned.
    fn push_from_a_thread(queue: &Arc<BridgeQueue>, ev: BridgeEvent) -> mpsc::Receiver<bool> {
        let (tx, rx) = mpsc::channel();
        let queue = queue.clone();
        std::thread::spawn(move || tx.send(queue.push(ev)));
        rx
    }

    fn batch(bytes: usize) -> BridgeEvent {
        BridgeEvent::Frames(vec![OwnedFrame { channel: JSON_CHANNEL, kind: Kind::Data as u8, payload: vec![0; bytes] }])
    }

    #[test]
    fn a_full_queue_blocks_the_bridge() {
        let blocked = Duration::from_millis(100);
        let soon = Duration::from_secs(5);
        // by count, by bytes, and behind one batch over the whole budget (an empty queue takes it)
        for (fill, bytes, next) in [(BRIDGE_MAX_BATCHES, 1, 1), (4, BRIDGE_MAX_BYTES / 4, 1), (1, BRIDGE_MAX_BYTES + 1, 0)] {
            let queue = BridgeQueue::new();
            for _ in 0..fill {
                assert!(queue.push(batch(bytes)));
            }
            let pushed = push_from_a_thread(&queue, batch(next));
            assert_eq!(pushed.recv_timeout(blocked), Err(mpsc::RecvTimeoutError::Timeout), "{fill} x {bytes} bytes is full");
            assert!(matches!(poll_queue(&queue), Poll::Ready(Some(_))));
            assert_eq!(pushed.recv_timeout(soon), Ok(true), "one taken makes room");

            while queue.lock().room(bytes) {
                assert!(queue.push(batch(bytes)));
            }
            let pushed = push_from_a_thread(&queue, batch(bytes));
            assert_eq!(pushed.recv_timeout(blocked), Err(mpsc::RecvTimeoutError::Timeout));
            queue.close();
            assert_eq!(pushed.recv_timeout(soon), Ok(false), "a close ends the wait, and the batch is dropped");
        }
    }

    // ---- the window ----

    fn open_app(launch: Launch) -> (HeadlessAppContext, AnyWindowHandle, Entity<DeckhandApp>) {
        let mut cx = HeadlessAppContext::new(Arc::new(NoopTextSystem::new()));
        cx.update(gpui_kit::init);
        let opening = cx.update(|cx| {
            let bounds = Bounds { origin: Default::default(), size: size(px(300.0), px(200.0)) };
            let opts = WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), focus: false, show: false, ..Default::default() };
            gpui_kit::open_window(opts, cx, |window, cx| cx.new(|cx| DeckhandApp::new(launch, window, cx)))
        });
        cx.run_until_parked();
        let (handle, view) = ready(opening).unwrap();
        (cx, handle, view)
    }

    /// Both ends of the app's link.
    struct AppLink {
        window: Arc<Transport>,
        core: Transport,
    }

    impl AppLink {
        fn connect(cx: &mut HeadlessAppContext, view: &Entity<DeckhandApp>) -> Self {
            let (window, core) = UnixStream::pair().unwrap();
            let link = Self { window: Arc::new(link_over(window).transport), core: link_over(core).transport };
            cx.update(|cx| view.update(cx, |v, cx| v.on_connected(CoreInfo::default(), link.window.clone(), cx)));
            link
        }

        /// What the app sent since the last call.
        fn sent(&self) -> Vec<Value> {
            self.window.send_json(r#"{"type":"barrier"}"#).unwrap();
            let mut sent = Vec::new();
            loop {
                let frame = self.core.recv_timeout(Duration::from_secs(5)).unwrap().expect("the barrier");
                let v: Value = serde_json::from_slice(&frame.payload).unwrap();
                if v["type"] == "barrier" {
                    return sent;
                }
                sent.push(v);
            }
        }
    }

    fn hear(cx: &mut HeadlessAppContext, view: &Entity<DeckhandApp>, messages: &[&str]) {
        let frames = messages.iter().map(|m| json_frame(m)).collect();
        cx.update(|cx| view.update(cx, |v, cx| v.on_frames(frames, cx)));
    }

    // Every request that wants an answer gets one, and what this window doesn't do is never ok:
    // the core goes on with a quit, and says a link could not be opened.
    #[test]
    fn window_requests_get_honest_answers() {
        let (mut cx, _, view) = open_app(Launch::None);
        let link = AppLink::connect(&mut cx, &view);
        link.sent();
        for op in WindowOp::ALL.iter().filter(|op| !matches!(op, WindowOp::Quit | WindowOp::ViewedFrom)) {
            hear(&mut cx, &view, &[&json!({"type": "window.request", "id": "q1", "request": {"op": op.wire_name(), "text": "https://example.test"}}).to_string()]);
            let sent = link.sent();
            assert_eq!(sent.len(), 1, "{}: one reply: {sent:?}", op.wire_name());
            assert_eq!((&sent[0]["type"], &sent[0]["id"]), (&json!("window.reply"), &json!("q1")));
            assert_eq!(sent[0]["reply"]["ok"], false, "{}", op.wire_name());
        }
        hear(&mut cx, &view, &[r#"{"type":"window.request","id":"","request":{"op":"open_url"}}"#]);
        assert!(link.sent().is_empty(), "id \"\": no reply wanted");
        cx.read_entity(&view, |v, _| assert!(!v.quit_requested && matches!(v.connection, ConnectionState::Connected(_))));
    }

    #[test]
    fn viewed_from_and_quit_reach_the_window() {
        for (count, who) in [(0, "Viewed from studio"), (1, "Viewed in a browser (studio)")] {
            let (mut cx, _, view) = open_app(Launch::None);
            let _link = AppLink::connect(&mut cx, &view);
            hear(&mut cx, &view, &[&json!({"type": "window.request", "id": "", "request": {"op": "viewed_from", "text": "studio", "count": count}}).to_string()]);
            cx.read_entity(&view, |v, _| {
                assert_eq!(v.connection, ConnectionState::ViewedElsewhere(who.into()));
                assert!(v.transport.is_none() && !v.quit_requested);
            });
        }
        let (mut cx, _, view) = open_app(Launch::None);
        hear(&mut cx, &view, &[QUIT]);
        assert!(cx.read_entity(&view, |v, _| v.quit_requested));
    }

    #[test]
    fn window_facts_follow_the_window() {
        let (mut cx, handle, view) = open_app(Launch::None);
        let link = AppLink::connect(&mut cx, &view);
        let facts = |sent: Vec<Value>| -> Vec<WindowFacts> { sent.into_iter().filter(|m| m["type"] == "window.facts").map(|m| serde_json::from_value(m["facts"].clone()).unwrap()).collect() };
        let seen = |f: &WindowFacts| (f.active, f.dpi, f.scale, f.centre);

        let first = facts(link.sent());
        assert_eq!(first.len(), 1, "on connect");
        assert_eq!(seen(&first[0]), (false, 2.0, 2.0, [600.0, 400.0, 2.0]));
        assert_eq!(first[0].exe, std::env::current_exe().unwrap().to_string_lossy());

        cx.update_window(handle, |_, window, _| window.activate_window()).unwrap();
        cx.run_until_parked();
        let f = facts(link.sent());
        assert_eq!(f.iter().map(seen).collect::<Vec<_>>(), [(true, 2.0, 2.0, [600.0, 400.0, 2.0])], "activated: once");

        cx.update_window(handle, |_, window, cx| {
            window.resize(size(px(500.0), px(250.0)));
            window.bounds_changed(cx);
        })
        .unwrap();
        assert_eq!(facts(link.sent()).iter().map(seen).collect::<Vec<_>>(), [(true, 2.0, 2.0, [1000.0, 500.0, 2.0])], "resized");

        cx.simulate_window_scale_factor_change(handle, 1.0);
        assert_eq!(facts(link.sent()).iter().map(seen).collect::<Vec<_>>(), [(true, 1.0, 1.0, [500.0, 250.0, 1.0])], "moved to another screen");

        assert!(!first[0].hidden);
        for (visibility, hidden) in [(WindowVisibility::Hidden, true), (WindowVisibility::Visible, false)] {
            cx.simulate_window_visibility_change(handle, visibility);
            assert_eq!(facts(link.sent()).iter().map(|f| f.hidden).collect::<Vec<_>>(), [hidden], "{visibility:?}: once");
        }

        cx.update_window(handle, |_, window, cx| window.bounds_changed(cx)).unwrap();
        assert!(link.sent().is_empty(), "nothing changed, nothing sent");
        // a new link's core has none of them
        let link = AppLink::connect(&mut cx, &view);
        assert_eq!(facts(link.sent()).iter().map(seen).collect::<Vec<_>>(), [(true, 1.0, 1.0, [500.0, 250.0, 1.0])]);
    }

    // What the core says is in front is on screen, takes the keyboard, and gives both up when the
    // window is hidden; the next link asks for everything again.
    #[test]
    fn the_active_tab_is_on_screen() {
        let (mut cx, handle, view) = open_app(Launch::None);
        let dir = tempfile::tempdir().unwrap();
        let options = crate::surfaces::tests::options(dir.path());
        cx.update_window(handle, |_, window, cx| view.update(cx, |v, cx| v.start_surfaces(options, window, cx))).unwrap();
        let link = AppLink::connect(&mut cx, &view);
        let types = |sent: &[Value]| sent.iter().map(|m| m["type"].as_str().unwrap().to_string()).collect::<Vec<_>>();
        assert_eq!(types(&link.sent()), ["window.facts", "state.subscribe"]);
        let state = |active: u64| {
            let sessions = json!({"open_sessions": [{"id": 1, "active_tab": active}], "current_session": 1});
            json!({"type": "state.full", "state": {"sessions": sessions, "tabs:1": [{"id": 7, "kind": {"shell_tab": {}}}, {"id": 8, "kind": {"pi_tab": {}}}]}}).to_string()
        };
        let attaches = |cx: &mut HeadlessAppContext, link: &AppLink| {
            cx.run_until_parked();
            link.sent().iter().filter(|m| m["type"] == "term.attach").map(|m| m["tab_id"].as_u64().unwrap()).collect::<Vec<_>>()
        };
        hear(&mut cx, &view, &[&state(7)]);
        assert_eq!(attaches(&mut cx, &link), [7]);
        hear(&mut cx, &view, &[&state(8)]);
        assert_eq!(attaches(&mut cx, &link), [8]);
        let surfaces = cx.read_entity(&view, |v, _| {
            assert!(v.shown == 8 && v.pane.is_some());
            v.surfaces.clone().unwrap()
        });
        assert!(cx.update_window(handle, |_, window, cx| surfaces.read(cx).focus_handle(8, cx).unwrap().is_focused(window)).unwrap());

        cx.simulate_window_visibility_change(handle, WindowVisibility::Hidden);
        assert_eq!(cx.read_entity(&view, |v, _| (v.shown, v.pane.is_some())), (0, false));
        cx.simulate_window_visibility_change(handle, WindowVisibility::Visible);
        assert_eq!(cx.read_entity(&view, |v, _| (v.shown, v.pane.is_some())), (8, true));

        cx.update(|cx| view.update(cx, |v, cx| v.on_reconnecting("lost".into(), cx)));
        let link = AppLink::connect(&mut cx, &view);
        let sent = types(&link.sent());
        assert_eq!(sent[..2], ["window.facts", "state.subscribe"], "{sent:?}");
        assert!(sent[2..].iter().all(|t| t == "term.attach") && sent.len() > 2, "{sent:?}");
        hear(&mut cx, &view, &[r#"{"type":"tab_host.call","id":"h1","command":{}}"#]);
        assert_eq!(types(&link.sent()), ["finished"], "unreadable, and answered");
    }

    // The last window's close lets the view go, ends the link (the core sees it) and the thread.
    #[test]
    fn closing_the_last_window_ends_the_link() {
        let (mut cx, handle, view) = open_app(Launch::None);
        let queue = BridgeQueue::new();
        let (link, _core) = core_that_said(&[VIEW_FULL]);
        let mut only = Some(link);
        let bridge = spawn_core_bridge(queue.clone(), ScriptedDialer::new(move |_| Ok(only.take().expect("one dial")))).unwrap();
        let weak = view.downgrade();
        cx.update(|cx| {
            quit_with_last_window(queue.clone(), cx);
            let (queue, weak) = (queue.clone(), weak.clone());
            cx.spawn(async move |cx| follow_bridge(queue, weak, cx).await).detach();
        });
        let deadline = Instant::now() + Duration::from_secs(5);
        while cx.read_entity(&view, |v, _| v.snapshot.fulls) == 0 {
            assert!(Instant::now() < deadline, "the view never got the core's state");
            cx.run_until_parked();
            std::thread::sleep(Duration::from_millis(1));
        }
        drop(view);
        assert!(!bridge.is_finished());

        cx.update_window(handle, |_, window, _| window.remove_window()).unwrap();
        join_within(bridge, Duration::from_millis(500));
        assert!(queue.is_closed());
        cx.run_until_parked();
        assert!(weak.upgrade().is_none(), "nothing keeps the closed window's view");
    }

    // ---- the command line ----

    fn launch_at(dir: &str, claude: bool) -> Launch {
        Launch::from_args(AppArgs { dir: Some(dir.into()), claude, ..Default::default() })
    }

    fn commands(sent: &[Value]) -> Vec<Value> {
        sent.iter().filter(|m| m["type"] == "command").map(|m| m["command"].clone()).collect()
    }

    #[test]
    fn the_dir_argument_adds_its_project_then_starts_a_session() {
        assert_eq!(Launch::from_args(AppArgs::default()), Launch::None);
        assert_eq!(
            launch_at("sub", false),
            Launch::Add { dir: std::env::current_dir().unwrap().join("sub").to_string_lossy().into_owned(), claude: false },
            "from this terminal's folder, not the core's"
        );

        // --claude: at once
        let (mut cx, _, view) = open_app(launch_at("/p", true));
        let link = AppLink::connect(&mut cx, &view);
        let sent = link.sent();
        assert_eq!(commands(&sent), [json!({"type": "add_project", "cwd": "/p"})]);
        let id = sent.iter().find(|m| m["type"] == "command").unwrap()["id"].as_str().unwrap().to_string();
        let added = json!({"type": "result", "id": id, "result": {"ok": true, "created_id": 9}}).to_string();
        hear(&mut cx, &view, &[&added.replace(&id, "other")]);
        assert!(link.sent().is_empty(), "another command's result");
        hear(&mut cx, &view, &[&added]);
        assert_eq!(commands(&link.sent()), [json!({"type": "new_claude_session", "project_id": 9, "harness": "claude"})]);
        // once: neither its result nor a reconnect starts it again
        hear(&mut cx, &view, &[&added]);
        cx.update(|cx| view.update(cx, |v, cx| v.on_reconnecting("lost".into(), cx)));
        assert!(commands(&AppLink::connect(&mut cx, &view).sent()).is_empty());

        // without it: once the core said what is installed
        let (mut cx, _, view) = open_app(launch_at("/p", false));
        let link = AppLink::connect(&mut cx, &view);
        assert_eq!(commands(&link.sent()).len(), 1);
        // the link went before the answer: asked again on the next one
        cx.update(|cx| view.update(cx, |v, cx| v.on_reconnecting("lost".into(), cx)));
        let link = AppLink::connect(&mut cx, &view);
        let sent = link.sent();
        assert_eq!(commands(&sent), [json!({"type": "add_project", "cwd": "/p"})]);
        let id = &sent.iter().find(|m| m["type"] == "command").unwrap()["id"];
        hear(&mut cx, &view, &[&json!({"type": "result", "id": id, "result": {"ok": true, "created_id": 4}}).to_string()]);
        assert!(link.sent().is_empty(), "which harness: not known yet");
        hear(&mut cx, &view, &[r#"{"type":"view.full","rev":1,"views":{"settings":{"harnesses":[{"id":"pi","installed":true}]}}}"#]);
        assert_eq!(commands(&link.sent()), [json!({"type": "new_chat", "project_id": 4})]);

        // a cold core counts pi as installed while it asks the login shell: nothing starts until it
        // knows, then the harness that is there, once
        let (mut cx, _, view) = open_app(launch_at("/p", false));
        let link = AppLink::connect(&mut cx, &view);
        let id = &link.sent().iter().find(|m| m["type"] == "command").unwrap()["id"].clone();
        hear(&mut cx, &view, &[&json!({"type": "result", "id": id, "result": {"ok": true, "created_id": 4}}).to_string()]);
        let settings = |kind: &str, rev: u64, pi: bool, pending: bool| {
            let harnesses = json!([{"id": "claude", "installed": true, "pending": false}, {"id": "pi", "installed": pi, "pending": pending}]);
            json!({"type": kind, "rev": rev, "views": {"settings": {"harnesses": harnesses}}}).to_string()
        };
        hear(&mut cx, &view, &[&settings("view.full", 1, true, true)]);
        assert!(commands(&link.sent()).is_empty(), "pi is pending");
        hear(&mut cx, &view, &[&settings("view.delta", 2, false, false)]);
        assert_eq!(commands(&link.sent()), [json!({"type": "new_claude_session", "project_id": 4, "harness": "claude"})]);
        hear(&mut cx, &view, &[&settings("view.delta", 3, true, false)]);
        assert!(commands(&link.sent()).is_empty(), "started once");

        // a folder the core refuses starts nothing
        let (mut cx, _, view) = open_app(launch_at("/p", true));
        let link = AppLink::connect(&mut cx, &view);
        let id = &link.sent().iter().find(|m| m["type"] == "command").unwrap()["id"].clone();
        hear(&mut cx, &view, &[&json!({"type": "result", "id": id, "result": {"ok": false, "error": "no"}}).to_string()]);
        assert!(link.sent().is_empty());
        assert_eq!(cx.read_entity(&view, |v, _| v.launch.clone()), Launch::None);
    }

    // ---- shot ----

    // The default shot says a control hello and get_state, never the framed hello that makes the
    // core let its window go, and never dials core.sock.
    #[test]
    fn a_shot_never_takes_the_windows_link() {
        let path = format!("/tmp/dh-shot-{}.sock", std::process::id());
        let _ = std::fs::remove_file(&path);
        let listener = UnixListener::bind(&path).unwrap();
        let core = std::thread::spawn(move || {
            let (mut sock, _) = listener.accept().unwrap();
            let mut asked = Vec::new();
            for line in BufReader::new(sock.try_clone().unwrap()).lines() {
                let v: Value = serde_json::from_str(&line.unwrap()).unwrap();
                let data = if v["type"] == "hello" { json!({}) } else { state_json() };
                writeln!(sock, "{}", json!({"id": v["id"], "result": {"ok": true, "data": data}})).unwrap();
                asked.push(v);
            }
            asked
        });
        let (mut cx, _, view) = open_app(Launch::None);
        populate_shot(&mut cx, &view, false, Some((path.clone(), "tok".into())), || panic!("a shot dialled the window's link"));
        let asked = core.join().unwrap();
        std::fs::remove_file(&path).unwrap();
        assert_eq!(asked.len(), 2);
        assert_eq!((&asked[0]["type"], &asked[0]["token"], asked[0].get("framed")), (&json!("hello"), &json!("tok"), None));
        assert_eq!(asked[1]["command"]["type"], "get_state");
        cx.read_entity(&view, |v, _| {
            assert_eq!((v.snapshot.workspace_count, v.snapshot.session_count), (2, 2));
            assert_eq!(v.connection, ConnectionState::Detached("read over the control socket".into()));
        });

        // no control socket named, or one nobody answers on: drawn all the same, nothing dialled
        for target in [None, Some((path, "tok".to_string()))] {
            let (mut cx, _, view) = open_app(Launch::None);
            populate_shot(&mut cx, &view, false, target, || panic!("a shot dialled the window's link"));
            cx.read_entity(&view, |v, _| assert!(matches!(v.connection, ConnectionState::Detached(_)) && v.snapshot == CoreSnapshot::default()));
        }
    }

    #[test]
    fn shot_attach_reads_the_view_stream() {
        let (mut cx, _, view) = open_app(Launch::None);
        let (link, _core) = core_that_said(&[r#"{"type":"view.full","rev":8,"views":{"sessions":{"count":4}}}"#]);
        populate_shot(&mut cx, &view, true, None, || Ok(link));
        cx.read_entity(&view, |v, _| assert_eq!((v.snapshot.rev, v.snapshot.fulls, v.snapshot.session_count), (8, 1, 4)));
    }
}
