//! GPUI application shell, zero-polling `deckhand-core-serve` bridge, `deckhand shot`, and
//! `deckhand check` (docs/plans/gpui-frontend-rewrite.md, W0-C).

use std::collections::VecDeque;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Poll, Waker};
use std::time::{Duration, Instant};

use deckhand_core_client::args::AppArgs;
use deckhand_core_client::env::{Env, Hook};
use deckhand_wire::frame::JSON_CHANNEL;
use deckhand_wire::msg::out;
use deckhand_wire::request::WindowReply;
use deckhand_wire::result::CommandResult;
use deckhand_wire::{CloseReason, CoreMsg, Kind, OwnedFrame, Transport, ViewStore};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::label::Label;
use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::prelude::*;
use gpui_kit::{App, Bounds, Context, Entity, FocusHandle, HeadlessAppContext, Role, SharedString, Window, WindowBounds, WindowOptions, div, px, rgb, size};

use crate::TEST_HOOKS;

const DEFAULT_SHOT_PATH: &str = "deckhand-shot.png";
const SHOT_WIDTH_PX: f32 = 960.0;
const SHOT_HEIGHT_PX: f32 = 640.0;
const SHOT_CONNECT_WAIT: Duration = Duration::from_secs(3);
const SHOT_FULL_WAIT: Duration = Duration::from_secs(3);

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
    metal_registry_id: u64,
    focus_handle: FocusHandle,
}

impl DeckhandApp {
    fn new(cx: &mut Context<Self>) -> Self {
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
            metal_registry_id: metal_device_registry_id(),
            focus_handle: cx.focus_handle(),
        }
    }

    fn on_connected(&mut self, info: CoreInfo, transport: Arc<Transport>, cx: &mut Context<Self>) {
        self.metal_registry_id = metal_device_registry_id();
        self.connection = ConnectionState::Connected(info.clone());
        self.transport = Some(transport.clone());
        if TEST_HOOKS {
            eprintln!("deckhand: connected core_version={} generation={} peer_pid={}", info.version, info.generation, info.peer_pid);
        }
        let _ = transport.send_json(&out::facts(&current_window_facts(self.metal_registry_id)));
        cx.notify();
    }

    fn on_reconnecting(&mut self, why: String, cx: &mut Context<Self>) {
        self.transport = None;
        self.connection = ConnectionState::Reconnecting(why);
        cx.notify();
    }

    fn on_disconnected(&mut self, why: String, cx: &mut Context<Self>) {
        self.transport = None;
        self.connection = ConnectionState::Disconnected(why);
        cx.notify();
    }

    fn on_frames(&mut self, frames: Vec<OwnedFrame>, cx: &mut Context<Self>) {
        let mut dirty = false;
        let mut quit_requested = false;

        for frame in frames {
            if frame.channel != JSON_CHANNEL || frame.kind != Kind::Data as u8 {
                continue;
            }
            let Ok(text) = std::str::from_utf8(&frame.payload) else {
                continue;
            };
            let Ok(msg) = CoreMsg::parse(text) else {
                continue;
            };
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
                    self.last_result = Some(LastResult { id, ok: result.ok, summary });
                    dirty = true;
                }
                CoreMsg::Toast { text, err } => {
                    self.last_toast = Some((text, err));
                    dirty = true;
                }
                CoreMsg::WindowRequest { id, request } => {
                    if request.op == deckhand_wire::request::WindowOp::Quit {
                        quit_requested = true;
                    }
                    if !id.is_empty()
                        && let Some(t) = &self.transport
                    {
                        let _ = t.send_json(&out::reply(&id, &WindowReply { ok: true, ..Default::default() }));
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

        if dirty {
            cx.notify();
        }
        if quit_requested {
            cx.quit();
        }
    }

    fn dispatch_command(&mut self, label: &str, command_json: &str, cx: &mut Context<Self>) {
        let Some(transport) = &self.transport else {
            self.last_result = Some(LastResult { id: "-".into(), ok: false, summary: "not connected to core".into() });
            cx.notify();
            return;
        };
        let id = format!("w{}", self.next_cmd_id);
        self.next_cmd_id += 1;
        self.last_command = Some(format!("{id}: {label}"));
        if let Err(err) = transport.send_json(&out::command(&id, command_json, false, "")) {
            self.last_result = Some(LastResult { id, ok: false, summary: format!("send failed: {err:?}") });
        }
        cx.notify();
    }

    fn dispatch_toggle_sidebar(&mut self, cx: &mut Context<Self>) {
        let next = !self.snapshot.left_open;
        let json = format!(r#"{{"type":"set_layout","left_open":{next}}}"#);
        self.dispatch_command(&format!("set_layout(left_open={next})"), &json, cx);
    }

    fn dispatch_get_state(&mut self, cx: &mut Context<Self>) {
        self.dispatch_command("get_state", r#"{"type":"get_state"}"#, cx);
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
        };

        let metal_label = if self.metal_registry_id != 0 { format!("gpui-fast 0.1.24 · Metal GPU 0x{:x}", self.metal_registry_id) } else { "gpui-fast 0.1.24 · Metal".to_string() };
        let host_label = if self.snapshot.host_name.is_empty() { "local".to_string() } else { self.snapshot.host_name.clone() };
        let theme_label = if self.snapshot.theme.is_empty() { "default".to_string() } else { self.snapshot.theme.clone() };
        let sidebar_state = if self.snapshot.left_open { "open" } else { "collapsed" };

        let result_line = match &self.last_result {
            Some(r) => format!("[{}] {} — {}", r.id, if r.ok { "ok" } else { "error" }, r.summary),
            None => "No command dispatched yet.".to_string(),
        };
        let command_line = self.last_command.clone().unwrap_or_else(|| "Idle — click a button to dispatch over core.sock".into());

        let ws_preview = if self.snapshot.workspace_names.is_empty() { "No workspaces loaded yet".to_string() } else { self.snapshot.workspace_names.join(" · ") };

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
            )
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

fn metal_device_registry_id() -> u64 {
    #[cfg(target_os = "macos")]
    {
        gpui_platform_apple::deckhand_metal::metal_handles().map_or(0, |h| h.device_registry_id)
    }
    #[cfg(not(target_os = "macos"))]
    {
        0
    }
}

fn current_window_facts(frames_device: u64) -> deckhand_wire::facts::WindowFacts {
    let exe = std::env::current_exe().ok().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
    deckhand_wire::facts::WindowFacts { exe, frames_device, ..Default::default() }
}

/// Runs `deckhand check`: CLI entrypoint stub ready for W2-B layout/kit/schema checks.
pub fn run_check() -> i32 {
    let backend = if gpui_kit::GPUI_FAST { "gpui-fast 0.1.24" } else { "gpui 0.3.0" };
    println!("deckhand check: ok (backend={backend}, test_hooks={TEST_HOOKS})");
    0
}

/// Runs the interactive GPUI window attached to live `deckhand-core-serve`.
pub fn run_window(_app_args: AppArgs, gui: bool) {
    gpui_kit::application().with_assets(gpui_kit::assets::Assets).run(move |cx: &mut App| {
        gpui_kit::init(cx);
        Theme::change(ThemeMode::Dark, None, cx);

        let bounds = Bounds::centered(None, size(px(SHOT_WIDTH_PX), px(SHOT_HEIGHT_PX)), cx);
        let opts = WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), focus: true, show: true, ..Default::default() };

        let opening = gpui_kit::open_window(opts, cx, |_, cx| cx.new(DeckhandApp::new));
        cx.spawn(async move |cx| {
            if let Ok((_window, view)) = opening.await {
                #[cfg(unix)]
                {
                    let queue = spawn_core_bridge(gui);
                    let weak = view.downgrade();
                    while let Some(ev) = queue.next().await {
                        let alive = weak.update(cx, |v, cx| match ev {
                            BridgeEvent::Connected(info, transport) => v.on_connected(info, transport, cx),
                            BridgeEvent::Frames(frames) => v.on_frames(frames, cx),
                            BridgeEvent::Reconnecting(why) => v.on_reconnecting(why, cx),
                            BridgeEvent::Disconnected(why) => v.on_disconnected(why, cx),
                        });
                        if alive.is_err() {
                            queue.close();
                            break;
                        }
                    }
                }
                #[cfg(not(unix))]
                {
                    let _ = (view, gui);
                }
            }
        })
        .detach();
    });
}

/// Runs `deckhand shot [OUT.png]`: attaches to `deckhand-core-serve` (when reachable), renders
/// the live GPUI view through GPUI's offscreen GPU renderer (`render_to_image` — no screen
/// recording permission required), writes a PNG, and exits.
pub fn run_shot(out: Option<String>, gui: bool) -> i32 {
    let out_path = PathBuf::from(out.unwrap_or_else(|| DEFAULT_SHOT_PATH.to_string()));
    match capture_shot(&out_path, gui) {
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

fn ready<T: 'static>(task: gpui_kit::Task<T>) -> T {
    use std::future::Future as _;
    let mut task = std::pin::pin!(task);
    match task.as_mut().poll(&mut std::task::Context::from_waker(std::task::Waker::noop())) {
        std::task::Poll::Ready(v) => v,
        std::task::Poll::Pending => panic!("headless GPUI task did not resolve after run_until_parked"),
    }
}

fn capture_shot(out_path: &Path, gui: bool) -> anyhow::Result<(u32, u32, CoreSnapshot)> {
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
            |_, cx| cx.new(DeckhandApp::new),
        )
    });
    cx.run_until_parked();
    let (handle, view) = ready(opening)?;

    // Attach to live core synchronously (bounded) before rendering the screenshot.
    #[cfg(unix)]
    populate_shot_from_core(&mut cx, &view, gui);
    #[cfg(not(unix))]
    let _ = gui;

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

#[cfg(unix)]
fn populate_shot_from_core(cx: &mut HeadlessAppContext, view: &Entity<DeckhandApp>, gui: bool) {
    match dial_core(SHOT_CONNECT_WAIT, gui) {
        Ok(link) => {
            let info = CoreInfo { version: link.hello.version.clone(), generation: link.hello.generation, peer_pid: link.peer.pid, core_id: link.hello.core.clone() };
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
                        let mut batch = vec![first];
                        while let Ok(Some(next)) = transport.try_recv() {
                            batch.push(next);
                        }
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
        Err(why) => {
            cx.update(|cx| {
                view.update(cx, |v, cx| v.on_disconnected(why, cx));
            });
        }
    }
}

#[cfg(unix)]
fn dial_core(start_wait: Duration, gui: bool) -> Result<deckhand_core_client::Link, String> {
    use deckhand_core_client::client::{self, CORE_HANDOVER_WAIT, Dial, handover_to};
    use deckhand_core_client::launch::{LaunchSpec, client_core_launch, core_install};
    use deckhand_core_client::paths::{core_serve_bin_find, core_use_previous_serve, data_dir, runtime_dir};

    let env = Env::process(TEST_HOOKS);
    let data = data_dir(&env).ok_or_else(|| "cannot resolve Deckhand data directory".to_string())?;
    let run = runtime_dir(&env, &data)?;
    let exe = std::env::current_exe().unwrap_or_default();
    let bundled = core_serve_bin_find(&exe);
    let spec = LaunchSpec { gui, ..Default::default() };

    let mut launch_fn = || client_core_launch(&exe, &run, &data, &env, &spec);
    let launch_opt: Option<client::LaunchFn<'_>> = if bundled.is_some() { Some(&mut launch_fn) } else { None };

    let mut dial = Dial::new(&run, "", launch_opt);
    dial.env = env.clone();
    dial.start_wait = start_wait;

    let use_previous = core_use_previous_serve(&data).is_some();
    let self_hook = env.hook(Hook::CoreHandover) == "self";
    let mut ask = |_msg: &str| false;
    let mut install = |bin: &Path| core_install(bin, &data, &env);

    client::connect(&mut dial, |link| handover_to(link.skew, use_previous, bundled.as_deref(), self_hook, &mut ask, &mut install), CORE_HANDOVER_WAIT).map_err(|e| e.why)
}

#[cfg(unix)]
enum BridgeEvent {
    Connected(CoreInfo, Arc<Transport>),
    Frames(Vec<OwnedFrame>),
    Reconnecting(String),
    Disconnected(String),
}

/// Zero-polling MPSC handoff from the background socket thread to the GPUI foreground executor,
/// waking GPUI strictly through `std::task::Waker`.
#[cfg(unix)]
struct BridgeQueue {
    events: Mutex<VecDeque<BridgeEvent>>,
    waker: Mutex<Option<Waker>>,
    closed: AtomicBool,
}

#[cfg(unix)]
impl BridgeQueue {
    fn new() -> Arc<Self> {
        Arc::new(Self { events: Mutex::new(VecDeque::new()), waker: Mutex::new(None), closed: AtomicBool::new(false) })
    }

    fn push(&self, ev: BridgeEvent) -> bool {
        if self.closed.load(Ordering::Acquire) {
            return false;
        }
        self.events.lock().unwrap_or_else(|e| e.into_inner()).push_back(ev);
        if let Some(w) = self.waker.lock().unwrap_or_else(|e| e.into_inner()).take() {
            w.wake();
        }
        true
    }

    fn close(&self) {
        self.closed.store(true, Ordering::Release);
        if let Some(w) = self.waker.lock().unwrap_or_else(|e| e.into_inner()).take() {
            w.wake();
        }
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
        let mut events = self.0.events.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(ev) = events.pop_front() {
            return Poll::Ready(Some(ev));
        }
        if self.0.closed.load(Ordering::Acquire) {
            return Poll::Ready(None);
        }
        *self.0.waker.lock().unwrap_or_else(|e| e.into_inner()) = Some(cx.waker().clone());
        // Re-check after registering the waker so a concurrent push can never be missed.
        if let Some(ev) = events.pop_front() {
            return Poll::Ready(Some(ev));
        }
        if self.0.closed.load(Ordering::Acquire) {
            return Poll::Ready(None);
        }
        Poll::Pending
    }
}

#[cfg(unix)]
fn spawn_core_bridge(gui: bool) -> Arc<BridgeQueue> {
    use deckhand_core_client::{Reconnect, Turn};

    let queue = BridgeQueue::new();
    let tx = queue.clone();
    let _ = std::thread::Builder::new().name("deckhand-core-link".into()).spawn(move || {
        let mut reconnect = Reconnect::default();
        loop {
            if tx.closed.load(Ordering::Acquire) {
                return;
            }
            match dial_core(deckhand_core_client::client::CORE_START_WAIT, gui) {
                Ok(link) => {
                    reconnect.outage_reset();
                    let info = CoreInfo { version: link.hello.version.clone(), generation: link.hello.generation, peer_pid: link.peer.pid, core_id: link.hello.core.clone() };
                    let transport = Arc::new(link.transport);
                    let _ = transport.send_json(&out::view_subscribe(&[]));
                    if !tx.push(BridgeEvent::Connected(info, transport.clone())) {
                        transport.close();
                        return;
                    }

                    // Zero-polling receive loop: blocks inside Transport's Condvar until a frame
                    // arrives or the link closes, then wakes GPUI strictly via BridgeQueue's Waker.
                    loop {
                        match transport.recv_timeout(Duration::from_secs(3600)) {
                            Ok(Some(first)) => {
                                let mut batch = vec![first];
                                while let Ok(Some(next)) = transport.try_recv() {
                                    batch.push(next);
                                }
                                if !tx.push(BridgeEvent::Frames(batch)) {
                                    transport.close();
                                    return;
                                }
                            }
                            Ok(None) => {
                                if tx.closed.load(Ordering::Acquire) {
                                    transport.close();
                                    return;
                                }
                            }
                            Err(reason) => {
                                let why = format!("Core link closed: {}", reason.text());
                                if reason == CloseReason::Local {
                                    tx.close();
                                    return;
                                }
                                if !tx.push(BridgeEvent::Reconnecting(why)) {
                                    return;
                                }
                                break;
                            }
                        }
                    }
                }
                Err(why) => {
                    let mut err_once = Some(why);
                    let turn = reconnect.tick(Instant::now(), &mut || Err((err_once.take().unwrap_or_else(|| "connect failed".into()), false)));
                    match turn {
                        Turn::Retry { why, .. } => {
                            if !tx.push(BridgeEvent::Reconnecting(why)) {
                                return;
                            }
                            std::thread::sleep(Duration::from_millis(250));
                        }
                        Turn::GaveUp(why) => {
                            let _ = tx.push(BridgeEvent::Disconnected(why));
                            tx.close();
                            return;
                        }
                        Turn::Wait => std::thread::sleep(Duration::from_millis(250)),
                        Turn::Reconnected { .. } => {}
                    }
                }
            }
        }
    });
    queue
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
}
