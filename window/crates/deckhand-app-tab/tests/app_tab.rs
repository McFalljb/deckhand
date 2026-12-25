//! App tabs against a real app (crates/deckhand-fake-app): spawned as a child, drawing on the GPU into
//! rings this process shares over Mach, shown in a headless window.
//!
//! `python3 tests/window.py deckhand-app-tab` builds the app and says where it is in DECKHAND_FAKE_APP
//! ([`fake_app`]).
//!
//! [`Desk`] stands in for the core: its socket, the app's token and hello, and the messages both ways.
//! To the app it speaks the bridge's protocol, as every core does (`deckhand_protocol::bridge`), to the
//! window still v1's: all through `CoreMsg::parse` and the texts the window really sends.
#![cfg(target_os = "macos")]

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::io::{BufRead as _, BufReader, Write as _};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, mpsc};
use std::task::Poll;
use std::time::{Duration, Instant};

use deckhand_app_tab::{AppLink, AppStatus, AppTabEvent, AppTabView, AppTabs, AppTabsOptions};
use deckhand_protocol::bridge;
use deckhand_protocol::hello::{FirstMessage, read_hello};
use deckhand_protocol::message::AppDoor;
use deckhand_protocol::number::Count;
use deckhand_protocol::text::{Line, Secret, Sha256};
use deckhand_surfaces::{FrameService, testing};
use deckhand_wire::CoreMsg;
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyWindowHandle, Bounds, Context, Entity, Focusable as _, HeadlessAppContext, KeyDownEvent, KeyUpEvent, Keystroke, Modifiers, ModifiersChangedEvent, MouseButton, MouseDownEvent, MouseExitEvent,
    MouseMoveEvent, MouseUpEvent, PlatformInput, Point, ScrollDelta, ScrollEvent, Window, WindowBounds, WindowOptions, div, point, px, size,
};
use gpui_platform_apple::deckhand_metal::{metal_handles, take_bgra_surface_iosurface_id};
use image::RgbaImage;
use serde_json::{Value, json};
use sha2::Digest as _;

static GPU: Mutex<()> = Mutex::new(());

const GROUND: [u8; 3] = [0x20, 0x28, 0x30];
const SQUARE: [u8; 3] = [0xFF, 0x40, 0x40];
const WALL: [u8; 3] = [0x40, 0xA0, 0x40];
const COIN: [u8; 3] = [0xF0, 0xD0, 0x20];
/// The bar over the top of the frame, when there is one.
const BAR: u32 = 32;

const FAKE_APP: &str = "crates/deckhand-fake-app";

/// The app these tests start: DECKHAND_FAKE_APP, from the repository's root if it is relative. There is
/// no other, so that nobody tests yesterday's.
///
/// Its path and SHA-256 are in the output of every run, also when all passes: libtest keeps back only
/// what `print!` and its like write, and this goes to stderr itself.
fn fake_app() -> &'static Path {
    static PATH: LazyLock<PathBuf> = LazyLock::new(|| {
        let how = format!("(python3 tests/window.py deckhand-app-tab builds {FAKE_APP} and says it; by hand: cargo build -p deckhand-fake-app, and target/debug/deckhand-fake-app)");
        let said = std::env::var_os("DECKHAND_FAKE_APP").unwrap_or_else(|| panic!("DECKHAND_FAKE_APP doesn't say which app these tests start {how}"));
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..").canonicalize().unwrap().join(said);
        let program = std::fs::read(&path).unwrap_or_else(|why| panic!("DECKHAND_FAKE_APP, {}: {why} {how}", path.display()));
        let mut stderr = std::io::stderr(); // (not eprintln!, which libtest keeps back)
        writeln!(stderr, "the fake app: {} sha256 {}", path.display(), Sha256(sha2::Sha256::digest(&program).into())).unwrap();
        path
    });
    &PATH
}

/// The window: the shown tab fills a box whose size a test sets.
struct Shell {
    shown: Option<Entity<AppTabView>>,
    size: (f32, f32),
}

impl Render for Shell {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(div().w(px(self.size.0)).h(px(self.size.1)).children(self.shown.clone()))
    }
}

struct Link {
    sent: Rc<RefCell<VecDeque<String>>>,
    service: Rc<RefCell<Option<FrameService>>>,
}

impl AppLink for Link {
    fn send(&self, message: String) {
        self.sent.borrow_mut().push_back(message);
    }
    fn frame_service(&self, service: &FrameService) {
        *self.service.borrow_mut() = Some(service.clone());
    }
}

/// By connection, in the order they came.
enum FromApp {
    Hello(usize, UnixStream, String),
    Line(usize, String),
    Closed(usize),
}

struct Desk {
    cx: HeadlessAppContext,
    window: AnyWindowHandle,
    shell: Entity<Shell>,
    tabs: Entity<AppTabs>,
    events: Rc<RefCell<Vec<AppTabEvent>>>,
    /// Up to when the window's clock has followed the machine's; None: it stands, but for [`Desk::skip`]
    clock: Option<Instant>,
    // the core
    socket: PathBuf,
    from_apps: mpsc::Receiver<FromApp>,
    sent: Rc<RefCell<VecDeque<String>>>,
    service: Rc<RefCell<Option<FrameService>>>,
    token: Option<String>,
    keys: HashMap<u64, String>,
    app: Option<(usize, UnixStream)>,
    /// What a connection said after another one had taken its place: nobody's any more
    late: Vec<String>,
    calls: u64,
    answers: HashMap<String, Value>,
    done: HashMap<u64, Value>,
    /// each comment_add, and its message's id
    comments: Vec<(String, Value)>,
    /// every status the core was told, in order
    reported: Vec<(String, i64)>,
    pids: Vec<i32>,
    dir: tempfile::TempDir,
    _gpu: MutexGuard<'static, ()>,
}

const TAB: u64 = 9;

impl Desk {
    fn open() -> Self {
        let gpu = GPU.lock().unwrap_or_else(|e| e.into_inner());
        // (a socket's path must be short)
        let dir = tempfile::Builder::new().prefix("dh").tempdir_in("/tmp").unwrap();
        let socket = dir.path().join("s");
        let listener = UnixListener::bind(&socket).unwrap();
        let (to_desk, from_apps) = mpsc::channel();
        std::thread::spawn(move || {
            for (n, stream) in listener.incoming().map_while(Result::ok).enumerate() {
                let to_desk = to_desk.clone();
                std::thread::spawn(move || {
                    let mut lines = BufReader::new(stream.try_clone().unwrap()).lines().map_while(Result::ok);
                    let hello = lines.next().map(|line| FromApp::Hello(n, stream, line));
                    for said in hello.into_iter().chain(lines.map(|line| FromApp::Line(n, line))) {
                        if to_desk.send(said).is_err() {
                            return;
                        }
                    }
                    let _ = to_desk.send(FromApp::Closed(n));
                });
            }
        });

        let (sent, service, events) = <(Rc<RefCell<VecDeque<String>>>, Rc<RefCell<Option<FrameService>>>, Rc<RefCell<Vec<AppTabEvent>>>)>::default();
        let mut cx = HeadlessAppContext::with_platform(Arc::new(gpui_platform_apple::AppleTextSystem::new()), Arc::new(gpui_kit::assets::Assets), gpui_kit::platform::current_headless_renderer);
        cx.allow_parking(); // Mach, the child's exit and its output wake it from their own threads
        let link = Link { sent: sent.clone(), service: service.clone() };
        let env = vec![("PATH".to_string(), "/usr/bin:/bin".to_string()), ("DECKHAND_TOKEN".to_string(), "not this one".to_string())];
        let options = AppTabsOptions { data_dir: dir.path().join("data"), env, display: (120, 1.0), pane_size: (320.0, 240.0) };
        let (tabs, opening) = cx.update(|cx| {
            gpui_kit::init(cx);
            deckhand_kit::init(cx);
            let tabs = cx.new(|cx| AppTabs::new(link, options, cx));
            let bounds = Bounds { origin: Default::default(), size: size(px(700.), px(500.)) };
            let options = WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), focus: true, show: true, ..Default::default() };
            (tabs, gpui_kit::open_window(options, cx, move |_, cx| cx.new(|_| Shell { shown: None, size: (400.0, 300.0) })))
        });
        cx.run_until_parked();
        let mut opening = std::pin::pin!(opening);
        let Poll::Ready(opened) = opening.as_mut().poll(&mut std::task::Context::from_waker(std::task::Waker::noop())) else { panic!("the window did not open") };
        let (window, shell) = opened.expect("open_window");
        cx.simulate_window_scale_factor_change(window, 1.0);
        cx.update_window(window, |_, window, _| window.activate_window()).unwrap();
        testing::test_track(true, 0);
        Self {
            cx,
            window,
            shell,
            tabs,
            events,
            clock: Some(Instant::now()),
            socket,
            from_apps,
            sent,
            service,
            token: None,
            keys: HashMap::new(),
            app: None,
            late: Vec::new(),
            calls: 0,
            answers: HashMap::new(),
            done: HashMap::new(),
            comments: Vec::new(),
            reported: Vec::new(),
            pids: Vec::new(),
            dir,
            _gpu: gpu,
        }
    }

    // ---- the core ----

    fn message(&mut self, message: Value) -> bool {
        let message = CoreMsg::parse(&message.to_string()).unwrap();
        self.tabs.clone().update(&mut self.cx, |tabs, cx| tabs.message(&message, cx))
    }

    /// Sends a command to the window's part. Its request id.
    fn call(&mut self, command: Value, caller: &str) -> u64 {
        self.calls += 1;
        let (n, name) = (self.calls, command.as_object().unwrap().keys().next().unwrap().clone());
        let taken = self.message(
            json!({"v":1,"type":"tab_host.call","id":format!("h{n}"),"request_id":n,"tab_id":if name == "new_app_tab" { TAB } else { 0 },"caller":{"kind":caller,"tab_id":2},"command":command}),
        );
        assert!(taken, "{name} is an app tab's");
        n
    }

    /// ...and its result, a pending one's when it is finished.
    #[track_caller]
    fn result(&mut self, command: Value) -> Value {
        let n = self.call(command, "ui");
        let mut result = Value::Null;
        self.until("an answer", |desk| {
            let answer = desk.answers.get(&format!("h{n}"));
            result = if answer.is_some_and(|a| a["pending"] == true) { desk.done.get(&n) } else { answer }.cloned().unwrap_or_default();
            !result.is_null()
        });
        result
    }

    /// Everything the window and the apps said, answered.
    fn pump(&mut self) {
        if let Some(clock) = &mut self.clock {
            let now = Instant::now();
            self.cx.advance_clock(now - std::mem::replace(clock, now));
        }
        self.cx.run_until_parked();
        while let Ok(from_app) = self.from_apps.try_recv() {
            match from_app {
                FromApp::Closed(n) => drop(self.app.take_if(|(app, _)| *app == n)),
                FromApp::Hello(n, stream, line) => self.app_came(n, stream, &line),
                FromApp::Line(n, line) if self.app.as_ref().is_some_and(|(app, _)| *app == n) => self.app_said(&line),
                FromApp::Line(_, line) => self.late.push(line),
            }
        }
        let connected = self.app.is_some();
        self.tabs.clone().update(&mut self.cx, |tabs, cx| tabs.set_connected(TAB, connected, cx));
        loop {
            let Some(text) = self.sent.borrow_mut().pop_front() else { break };
            self.window_said(&serde_json::from_str(&text).unwrap());
        }
        let pid = self.view().and_then(|v| self.cx.update(|cx| v.read(cx).pid()));
        self.pids.extend(pid.filter(|pid| !self.pids.contains(pid)));
    }

    fn app_came(&mut self, n: usize, mut stream: UnixStream, line: &str) {
        let (id, hello) = match read_hello(line.as_bytes()) {
            FirstMessage::App { id, hello: Ok(hello) } => (id, hello),
            other => panic!("{} says no hello of an app's: {other:?}", fake_app().display()),
        };
        assert_eq!(Some(hello.token.reveal()), self.token.take().as_deref(), "the token is good once");
        let service = self.service.borrow().clone().expect("the frame service was told before the token was asked for");
        // (another display than the one that the window tells it of then)
        let door = AppDoor { service: Line::new(&*service.name).unwrap(), key: Secret::new(&*self.keys[&TAB]), device: Count::new(service.device).unwrap(), fps: 75, scale: 3.0 };
        stream.write_all(&[&bridge::welcome(&id, TAB, &hello.token, &door)[..], b"\n"].concat()).unwrap();
        self.app = Some((n, stream));
    }

    fn app_said(&mut self, line: &str) {
        let message: Value = serde_json::from_str(line).unwrap();
        match message["type"].as_str().unwrap() {
            "result" => {
                let r = &message["result"];
                let mut rest = r.as_object().unwrap().clone();
                let data = if r["ok"] == true { r["data"].clone() } else { (rest.remove("ok"), rest.remove("error"), Value::from(rest)).2 };
                let done = json!({"tab_id":TAB,"wire":message["id"],"ok":r["ok"],"error":r["error"].as_str().unwrap_or(""),"code":r["code"].as_str().unwrap_or(""),"data":data.to_string(),"from_worker":false,"file":""});
                self.call(json!({ "app_call_done": done }), "tab_host");
            }
            "event" if message["event"] == "tab.boxes" => {
                assert!(self.message(json!({"v":1,"type":"window.request","id":"","request":{"op":"app_boxes","tab_id":TAB,"text":line}})));
            }
            _ => {}
        }
    }

    fn window_said(&mut self, m: &Value) {
        match m["type"].as_str().unwrap() {
            "window.tab_facts" => {
                self.keys.insert(m["tab_id"].as_u64().unwrap(), m["facts"]["frames_key"].as_str().unwrap().into());
            }
            "window.command" if m["command"]["comment_add"].is_object() => self.comments.push((m["id"].as_str().unwrap().into(), m["command"]["comment_add"].clone())),
            "window.command" => {
                let socket = &m["command"]["app_socket"];
                match socket["op"].as_str().unwrap() {
                    "mint" => {
                        let token = format!("token-{}", self.calls);
                        let env = json!([format!("DECKHAND_SOCKET={}", self.socket.display()), format!("DECKHAND_TOKEN={token}")]);
                        self.token = Some(token);
                        assert!(self.message(json!({"v":1,"type":"result","id":m["id"],"result":{"ok":true,"data":env}})));
                    }
                    "send" => {
                        if let Some((_, app)) = &mut self.app {
                            let _ = app.write_all(format!("{}\n", socket["line"].as_str().unwrap()).as_bytes());
                        }
                    }
                    "forget" => self.token = None,
                    op => panic!("{op}"),
                }
            }
            // the user's, from the bar: back to the window's part, as the core routes it
            "command" => {
                let mut command = m["command"].as_object().unwrap().clone();
                let name = command.remove("type").unwrap();
                self.call(json!({ name.as_str().unwrap(): command }), "ui");
            }
            "tab_host.event" => {
                let update = &m["command"]["app_update"];
                self.reported.push((update["status"].as_str().unwrap().into(), update["exit_code"].as_i64().unwrap()));
            }
            "finished" => match m["id"].as_str() {
                Some(id) => drop(self.answers.insert(id.into(), m["result"].clone())),
                None => assert!(self.done.insert(m["request_id"].as_u64().unwrap(), m["result"].clone()).is_none(), "a request ends once"),
            },
            other => panic!("{other}"),
        }
    }

    #[track_caller]
    fn until(&mut self, what: &str, mut done: impl FnMut(&mut Self) -> bool) {
        let started = Instant::now();
        loop {
            self.pump();
            if done(self) {
                return;
            }
            if started.elapsed() > Duration::from_secs(60) {
                let log = self.log();
                panic!("never happened: {what}\nreported: {:?}\n{log}", self.reported);
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// So much time goes by for the window at once.
    fn skip(&mut self, ms: u64) {
        self.cx.advance_clock(Duration::from_millis(ms));
        self.pump();
    }

    // ---- the window ----

    /// Opens the tab and shows it.
    fn start(&mut self, args: &[&str]) {
        self.start_hidden(args);
        self.show(true);
        self.until("the first frame on screen", |desk| {
            desk.shot();
            desk.frames() > 0
        });
    }

    fn start_hidden(&mut self, args: &[&str]) {
        let argv: Vec<String> = [fake_app().display().to_string()].into_iter().chain(args.iter().map(|a| a.to_string())).collect();
        let command = json!({"new_app_tab":{"session":3,"name":"","argv":argv,"command":"","cwd":self.dir.path(),"title":"sandbox"}});
        assert_eq!(self.result(command), json!({"ok":true,"created_id":TAB}));
        let (view, events) = (self.view().unwrap(), self.events.clone());
        self.cx.update(|cx| cx.subscribe(&view, move |_, e, _| events.borrow_mut().push(e.clone())).detach());
    }

    fn show(&mut self, on: bool) {
        let view = self.view().unwrap();
        self.shell.clone().update(&mut self.cx, |shell, cx| {
            shell.shown = on.then(|| view.clone());
            cx.notify();
        });
        view.update(&mut self.cx, |v, cx| v.set_visible(on, cx));
        self.pump();
    }

    fn view(&mut self) -> Option<Entity<AppTabView>> {
        let tabs = self.tabs.clone();
        self.cx.update(|cx| tabs.read(cx).view(TAB).cloned())
    }

    fn read<R>(&mut self, f: impl FnOnce(&AppTabView) -> R) -> R {
        let view = self.view().unwrap();
        self.cx.update(|cx| f(view.read(cx)))
    }

    fn frames(&mut self) -> u64 {
        self.read(|v| v.surface().unwrap().ring().presented())
    }

    fn status(&mut self) -> AppStatus {
        self.read(AppTabView::status)
    }

    fn log(&mut self) -> String {
        self.view().map(|_| self.read(|v| v.output_tail(60)).join("\n")).unwrap_or_default()
    }

    /// Screenshots there are, whole or not.
    fn shots(&self) -> usize {
        std::fs::read_dir(self.dir.path().join("data/apps/shots")).map_or(0, |d| d.count())
    }

    /// The input the app got, without the envelope.
    fn inputs(&mut self) -> Vec<Value> {
        let lines = self.read(|v| v.output_tail(2000));
        let events = lines.iter().filter_map(|l| l.strip_prefix("input: ")).map(|l| serde_json::from_str::<Value>(l).unwrap());
        events
            .map(|mut e| {
                let e = e.as_object_mut().unwrap();
                assert_eq!((e.remove("v"), e.remove("type")), (Some(json!(1)), Some(json!("input"))));
                Value::from(e.clone())
            })
            .collect()
    }

    fn resize(&mut self, w: f32, h: f32) {
        self.shell.clone().update(&mut self.cx, |shell, cx| {
            shell.size = (w, h);
            cx.notify();
        });
    }

    fn shot(&mut self) -> RgbaImage {
        self.cx.run_until_parked();
        self.cx.capture_screenshot(self.window).expect("capture_screenshot")
    }

    fn dispatch(&mut self, events: impl IntoIterator<Item = PlatformInput>) {
        for event in events {
            self.cx.update_window(self.window, |_, window, cx| window.dispatch_event(event, cx)).unwrap();
            self.pump();
        }
    }

    fn press(&mut self, key: Keystroke) {
        self.shot();
        self.cx.update_window(self.window, |_, window, cx| window.dispatch_keystroke(key, cx)).unwrap();
        self.pump();
    }

    /// A click on what is drawn at a place in the window.
    fn click(&mut self, at: Point<gpui_kit::Pixels>) {
        let (button, position) = (MouseButton::Left, at);
        self.dispatch([
            PlatformInput::MouseMove(MouseMoveEvent { position, ..Default::default() }),
            PlatformInput::MouseDown(MouseDownEvent { button, position, click_count: 1, ..Default::default() }),
            PlatformInput::MouseUp(MouseUpEvent { button, position, click_count: 1, ..Default::default() }),
        ]);
    }

    /// The square stops at (x, y) and that is on screen.
    fn fix_square(&mut self, x: i32, y: i32) {
        let reply = self.result(json!({"app_call":{"tab_id":TAB,"method":"game.set","params":format!(r#"{{"path":"square","value":{{"x":{x},"y":{y}}}}}"#),"timeout_ms":0}}));
        assert_eq!(reply["data"]["value"], json!({"x":x,"y":y,"w":40,"h":40,"moving":false}));
        self.until("the square there", |desk| {
            let img = desk.shot();
            near(&img, x as u32 + 2, y as u32 + 2, SQUARE) && near(&img, x as u32 + 37, y as u32 + 37, SQUARE)
        });
    }

    /// Closes the tab: nothing of it is left, no process, surface or send right.
    fn close(mut self) {
        self.close_tab();
        self.gone();
    }

    fn close_tab(&mut self) {
        self.shell.clone().update(&mut self.cx, |shell, cx| {
            shell.shown = None;
            cx.notify();
        });
        self.tabs.clone().update(&mut self.cx, |tabs, cx| tabs.close(TAB, cx));
        self.pump();
        assert_eq!(testing::totals().0, 0, "its surfaces go at once");
    }

    fn gone(&mut self) {
        let pids = std::mem::take(&mut self.pids);
        assert!(!pids.is_empty());
        let tabs = self.tabs.clone();
        self.until("its program to end", |desk| !desk.cx.update(|cx| tabs.read(cx).any_running(cx)) && testing::totals() == (0, 0, 0) && !pids.iter().any(|pid| alive(*pid)));
        assert_eq!(testing::inflight_writes(), 0, "a slot was given back while the GPU still read it");
    }
}

unsafe extern "C" {
    // src/native/frames_macos.m, which deckhand-surfaces links
    fn dh_frames_chan_set_proc(tab_id: u64, pgid: i32, sid: i32);
    fn dh_frames_connect(service: *const std::ffi::c_char, key: *const u8, tab_id: u64, device: *mut std::ffi::c_void, err: *mut std::ffi::c_char, cap: i32) -> *mut std::ffi::c_void;
}

fn alive(pid: i32) -> bool {
    // SAFETY: signal 0 only asks.
    unsafe { libc::kill(pid, 0) == 0 }
}

fn near(img: &RgbaImage, x: u32, y: u32, [r, g, b]: [u8; 3]) -> bool {
    x < img.width() && y < img.height() && img.get_pixel(x, y).0.iter().zip([r, g, b, 0xFF]).all(|(got, want)| got.abs_diff(want) <= 1)
}

#[track_caller]
fn assert_px(img: &RgbaImage, x: u32, y: u32, want: [u8; 3], what: &str) {
    assert!(near(img, x, y, want), "{what}: {:02x?} at ({x}, {y}), not {want:02x?}", img.get_pixel(x, y).0);
}

// What the app draws is what the window shows, pixel for pixel, sampled from the shared surface
// itself; its calls come back as it sent them; its screenshot is the frame.
#[test]
fn the_app_is_on_screen_and_answers() {
    let mut desk = Desk::open();
    desk.start(&[]);
    desk.fix_square(100, 60);
    assert_eq!(desk.status(), AppStatus::Running);
    assert_eq!(desk.reported, [("running".to_string(), -1)]);
    assert!(!desk.log().contains("HELLO was refused"));

    take_bgra_surface_iosurface_id();
    let img = desk.shot();
    let id = take_bgra_surface_iosurface_id();
    assert_ne!(id, 0);
    assert_eq!(desk.read(|v| v.surface().unwrap().ring().surface_id()), Some(id), "the shader sampled the ring's surface");
    // the frame has all of the pane while the app runs, one of its pixels to one of the window's
    for (x, y, want, what) in [
        (0, 0, GROUND, "the first pixel"),
        (399, 299, GROUND, "the last pixel"),
        (99, 60, GROUND, "left of the square"),
        (100, 60, SQUARE, "the square's first pixel"),
        (139, 99, SQUARE, "its last"),
        (140, 99, GROUND, "right of it"),
        (20, 120, WALL, "the wall's first pixel"),
        (219, 139, WALL, "its last"),
        (220, 139, GROUND, "right of it"),
        (300, 200, COIN, "the coin"),
        (315, 215, COIN, "its last pixel"),
        (316, 215, GROUND, "right of it"),
    ] {
        assert_px(&img, x, y, want, what);
    }
    assert!(!near(&img, 200, 300, GROUND) && !near(&img, 400, 100, GROUND), "only in its pane");

    let get = |params: &str, method: &str| json!({"app_call":{"tab_id":TAB,"method":method,"params":params,"timeout_ms":2000}});
    assert!(desk.log().contains("display fps 75 scale 3.00"));
    assert_eq!(desk.result(get(r#"{"path":"display"}"#, "game.get"))["data"]["value"], json!({"fps":120,"scale":1.0,"pace":60}), "tab.display reached it");
    let missing = desk.result(get(r#"{"path":"nope"}"#, "game.get"));
    assert_eq!((missing["ok"].as_bool(), missing["error"].as_str(), missing["data"]["at"].as_str()), (Some(false), Some("no such path"), Some("game")));
    assert_eq!(desk.result(get("", "no.such.method"))["data"]["code"], "not_supported");
    assert_eq!(desk.result(get("", "tab.quit"))["data"]["code"], "reserved");
    assert_eq!(desk.result(get(r#"{"id":1}"#, "game.get"))["data"]["code"], "bad_args");

    let whole = desk.result(json!({"app_screenshot":{"tab_id":TAB,"rect":{"x":0.0,"y":0.0,"w":0.0,"h":0.0},"has_rect":false}}));
    let data = &whole["data"];
    assert_eq!((data["w"].as_u64(), data["h"].as_u64(), data["visible"].as_bool()), (Some(400), Some(300), Some(true)), "{whole}");
    let path = Path::new(data["path"].as_str().unwrap());
    assert!(path.starts_with(desk.dir.path().join("data/apps/shots")));
    assert_eq!(path.metadata().unwrap().len(), data["bytes"].as_u64().unwrap());
    let png = image::open(path).unwrap().to_rgba8();
    let window = image::imageops::crop_imm(&img, 0, 0, 400, 300).to_image();
    assert_eq!(png.dimensions(), window.dimensions());
    assert!(png.pixels().zip(window.pixels()).all(|(a, b)| a.0[..3].iter().zip(&b.0[..3]).all(|(a, b)| a.abs_diff(*b) <= 1)), "the PNG is the frame on screen");
    let part = desk.result(json!({"app_screenshot":{"tab_id":TAB,"rect":{"x":130.0,"y":90.0,"w":20.0,"h":20.0},"has_rect":true}}));
    let part = image::open(part["data"]["path"].as_str().unwrap()).unwrap().to_rgba8();
    assert_eq!((part.dimensions(), &part.get_pixel(9, 9).0[..3], &part.get_pixel(10, 10).0[..3]), ((20, 20), &SQUARE[..], &GROUND[..]));
    let outside = desk.result(json!({"app_screenshot":{"tab_id":TAB,"rect":{"x":900.0,"y":0.0,"w":5.0,"h":5.0},"has_rect":true}}));
    assert_eq!(outside["data"]["code"], "bad_args");
    let files = desk.shots();
    for rect in [json!({"x":null,"y":0.0,"w":20.0,"h":20.0}), json!({"x":0.0,"y":0.0,"w":1e300,"h":20.0}), json!({"x":0.0,"y":0.0,"w":-20.0,"h":20.0}), json!(null)] {
        let bad = desk.result(json!({"app_screenshot":{"tab_id":TAB,"rect":rect,"has_rect":true}}));
        assert_eq!((bad["ok"].as_bool(), bad["data"]["code"].as_str()), (Some(false), Some("bad_args")), "{rect}");
    }
    assert_eq!(desk.shots(), files, "no picture of the whole frame instead");
    desk.close();
}

// Every slot the window drew comes back to the app only behind the GPU frame that replaced it: with
// that held back, no surface the window went on from is drawn into again any sooner.
#[test]
fn the_app_gets_no_slot_back_before_the_gpu_is_done() {
    const LAG: Duration = Duration::from_millis(200);
    let mut desk = Desk::open();
    desk.start(&[]);
    testing::test_track(true, LAG.as_millis() as u32);
    // (surface, since when another is on screen); a frame committed before the lag may be there once
    let (mut on_screen, mut left, mut again) = (0, HashMap::new(), 0);
    let started = Instant::now();
    while started.elapsed() < LAG * 8 {
        desk.pump();
        take_bgra_surface_iosurface_id();
        let before = Instant::now();
        desk.shot();
        let id = take_bgra_surface_iosurface_id();
        if id == on_screen {
            continue;
        }
        if let Some(since) = left.remove(&id).filter(|since| *since > started + LAG) {
            assert!(before.elapsed() + (before - since) >= LAG, "surface {id} has a new frame {:?} after the window left it", before - since);
            again += 1;
        }
        left.insert(on_screen, before);
        on_screen = id;
    }
    assert!(again >= 2, "slots do come back: {again}");
    testing::test_track(true, 0);
    desk.close();
}

// A pane that changes size and scale, a drag's worth of sizes at a time: the app gets a new ring
// each time it settles, draws on without a break, and its frame ends where the pane does.
#[test]
fn the_ring_follows_the_pane() {
    let mut desk = Desk::open();
    desk.start(&[]);
    let mut generation = desk.read(|v| v.surface().unwrap().ring().current());
    for (i, scale) in [1.0, 2.0, 2.0, 1.0, 1.0, 1.0].into_iter().enumerate() {
        let frames = desk.frames();
        if i == 1 || i == 3 {
            desk.cx.simulate_window_scale_factor_change(desk.window, scale);
        }
        for step in 0..6 {
            desk.resize(360.0 + (i * 37 + step * 9) as f32, 280.0 + (i * 13 + step * 5) as f32);
            desk.shot();
            // however long the picture took, the drag's next step comes 20 ms after the last
            desk.clock = Some(Instant::now() - Duration::from_millis(20));
            desk.pump();
        }
        let current = desk.read(|v| v.surface().unwrap().ring().current());
        assert_eq!(current, generation, "no ring while the size changes");
        let (w, h) = (360 + i as u32 * 37 + 45, 280 + i as u32 * 13 + 25);
        let want = ((w as f32 * scale) as u32, (h as f32 * scale) as u32);
        desk.until("a frame of the pane's size", |desk| {
            desk.shot();
            desk.read(|v| v.surface().unwrap().ring().newest().is_some_and(|f| (f.width, f.height) == want && f.scale == scale))
        });
        let next = desk.read(|v| v.surface().unwrap().ring().current());
        assert_eq!(next, generation + 1, "a drag is one new ring");
        generation = next;
        let img = desk.shot();
        assert_px(&img, want.0 - 1, want.1 - 1, GROUND, "the pane's last pixel");
        assert!(!near(&img, want.0, want.1 - 1, GROUND));
        assert_px(&img, (20.0 * scale) as u32, (120.0 * scale) as u32, WALL, "drawn at the ring's scale");
        assert!(desk.frames() > frames);
        desk.until("the old rings to go", |desk| desk.read(|v| v.surface().unwrap().ring().surface_count()) == 3);
    }
    assert_eq!((desk.status(), desk.reported.len()), (AppStatus::Running, 1), "never stalled");
    desk.close();
}

fn key(name: &'static str, text: Option<&str>) -> Keystroke {
    Keystroke { key_char: text.map(String::from), ..Keystroke::parse(name).unwrap() }
}

// The user's keyboard and mouse, in the frame's own px, and an agent's, as the app got them.
#[test]
fn input_reaches_the_app() {
    let mut desk = Desk::open();
    desk.start(&["--fps", "30"]);
    let at = |x: f32, y: f32| point(px(x), px(y));
    let down = |s: Keystroke, is_held| PlatformInput::KeyDown(KeyDownEvent { keystroke: s, is_held, prefer_character_input: false });
    let up = |s| PlatformInput::KeyUp(KeyUpEvent { keystroke: s });
    let mods = |modifiers| PlatformInput::ModifiersChanged(ModifiersChangedEvent { modifiers, ..Default::default() });
    let (left, shift, cmd) = (MouseButton::Left, Modifiers { shift: true, ..Default::default() }, Modifiers { platform: true, ..Default::default() });
    let moved = |x, y| PlatformInput::MouseMove(MouseMoveEvent { position: at(x, y), ..Default::default() });
    desk.dispatch([
        down(key("q", Some("q")), false), // nobody clicked there yet
        moved(10.0, 20.0),
        moved(12.5, 20.0),
        PlatformInput::MouseDown(MouseDownEvent { button: left, position: at(12.5, 20.0), click_count: 2, modifiers: shift, ..Default::default() }),
        moved(650.0, 21.0), // outside: the press goes on there
        moved(600.0, 21.0),
        PlatformInput::MouseExited(MouseExitEvent { position: at(705.0, 21.0), pressed_button: Some(left), modifiers: Modifiers::default() }),
        moved(30.0, 21.0), // and back, with no word of either
        moved(650.0, 21.0),
        PlatformInput::MouseUp(MouseUpEvent { button: left, position: at(650.0, 21.0), click_count: 2, ..Default::default() }),
        PlatformInput::Scroll(ScrollEvent { position: at(5.0, 6.0), delta: ScrollDelta::Pixels(point(px(0.0), px(-30.0))), ..Default::default() }),
        moved(651.0, 21.0), // the press is over: not the app's
        down(key("w", Some("w")), false),
        down(key("w", Some("w")), true),
        mods(shift),
        down(key("!", Some("!")), false),
        up(key("1", None)),
        down(key("tab", Some("\t")), false),
        mods(Modifiers::default()),
        down(key("cmd-k", None), false), // Deckhand's
        mods(cmd),                       // w and tab are let go
        mods(Modifiers::default()),
        down(key("space", Some(" ")), false),
        moved(1.0, 1.0),
        PlatformInput::MouseExited(MouseExitEvent { position: at(-5.0, 1.0), pressed_button: None, modifiers: Modifiers::default() }),
    ]);
    // the keyboard goes elsewhere with space down
    desk.cx.update_window(desk.window, |_, window, cx| window.blur(cx)).unwrap();
    let agents = json!({"app_input":{"tab_id":TAB,"events":[r#"{"event":"key","action":"down","key":"w"}"#, r#"{"event":"char","text":"é"}"#]}});
    assert_eq!(desk.result(agents), json!({"ok":true,"data":{"sent":2}}));
    let refused = desk.result(json!({"app_input":{"tab_id":TAB,"events":[r#"{"event":"key"}"#, r#"{"event":"key","source":"user"}"#]}}));
    assert_eq!(refused["ok"], false, "none of them is sent");

    let press = |action: &str, key: &str, repeat: bool, mods: &[&str]| json!({"event":"key","action":action,"key":key,"repeat":repeat,"mods":mods});
    let want = [
        json!({"event":"enter","x":10.0,"y":20.0}),
        json!({"event":"move","x":10.0,"y":20.0,"dx":10.0,"dy":20.0}),
        json!({"event":"move","x":12.5,"y":20.0,"dx":2.5,"dy":0.0}),
        json!({"event":"mouse","action":"down","button":"left","x":12.5,"y":20.0,"clicks":2,"mods":["shift"]}),
        json!({"event":"focus","focused":true}),
        json!({"event":"move","x":650.0,"y":21.0,"dx":637.5,"dy":1.0}),
        json!({"event":"move","x":600.0,"y":21.0,"dx":-50.0,"dy":0.0}),
        json!({"event":"move","x":30.0,"y":21.0,"dx":-570.0,"dy":0.0}),
        json!({"event":"move","x":650.0,"y":21.0,"dx":620.0,"dy":0.0}),
        json!({"event":"mouse","action":"up","button":"left","x":650.0,"y":21.0,"clicks":2,"mods":[]}),
        json!({"event":"leave"}),
        json!({"event":"scroll","dx":0.0,"dy":-3.0,"x":5.0,"y":6.0}),
        press("down", "w", false, &[]),
        json!({"event":"char","text":"w"}),
        press("down", "w", true, &[]),
        json!({"event":"char","text":"w"}),
        press("down", "left_shift", false, &["shift"]),
        press("down", "1", false, &["shift"]),
        json!({"event":"char","text":"!"}),
        press("up", "1", false, &[]),
        press("down", "tab", false, &[]),
        press("up", "left_shift", false, &[]),
        press("up", "w", false, &[]),
        press("up", "tab", false, &[]),
        press("down", "space", false, &[]),
        json!({"event":"char","text":" "}),
        json!({"event":"enter","x":1.0,"y":1.0}),
        json!({"event":"move","x":1.0,"y":1.0,"dx":-4.0,"dy":-5.0}),
        json!({"event":"leave"}),
        press("up", "space", false, &[]),
        json!({"event":"focus","focused":false}),
        json!({"source":"agent","event":"key","action":"down","key":"w"}),
        json!({"source":"agent","event":"char","text":"é"}),
    ];
    desk.until("all of it", |desk| desk.inputs().len() >= want.len());
    let got = desk.inputs();
    for (i, (got, want)) in got.iter().zip(&want).enumerate() {
        assert_eq!(got, want, "event {i}");
    }
    assert_eq!(got.len(), want.len());
    desk.close();
}

// Inspecting: the app's boxes on the frame's own pixels, the hovered one named, a click picks one
// and the app hears nothing of it.
#[test]
fn inspecting_draws_the_apps_boxes() {
    let mut desk = Desk::open();
    desk.start(&[]);
    desk.fix_square(100, 60);
    let accent = desk.cx.update(|cx| deckhand_kit::KitThemeExt::kit(cx).palette().accent.text.0);
    let accent = [accent[0], accent[1], accent[2]];
    let plain = desk.shot();
    let ring = desk.read(|v| v.surface().unwrap().ring().current());
    assert_px(&plain, 20, 130, WALL, "no boxes yet");
    let inputs = desk.inputs().len();
    assert_eq!(desk.result(json!({"app_inspect":{"tab_id":TAB,"on":true}}))["ok"], true);
    let img = desk.shot();
    for (x, y, want) in
        [(20, 120, accent), (219, 139, accent), (20, 130, accent), (21, 130, WALL), (218, 138, WALL), (220, 130, GROUND), (100, 60, accent), (139, 99, accent), (120, 80, SQUARE), (300, 200, accent)]
    {
        assert_px(&img, x, y, want, "one pixel around each box");
    }
    // the first thing the mouse does here is a press: nothing told of its coming
    let (button, position) = (MouseButton::Left, point(px(305.0), px(205.0)));
    desk.dispatch([
        PlatformInput::MouseDown(MouseDownEvent { button, position, click_count: 1, ..Default::default() }),
        PlatformInput::MouseUp(MouseUpEvent { button, position, click_count: 1, ..Default::default() }),
    ]);
    let commenting = |desk: &mut Desk| desk.read(|v| v.commenting_on().map(|b| b.label.clone()));
    assert_eq!(commenting(&mut desk).as_deref(), Some("coin"));
    desk.press(key("escape", None));
    assert_eq!(commenting(&mut desk), None);
    let position = point(px(110.0), px(70.0));
    desk.dispatch([PlatformInput::MouseMove(MouseMoveEvent { position, ..Default::default() })]);
    assert_eq!(desk.read(|v| v.hovered_box().map(|b| b.label.clone())).as_deref(), Some("square"));
    let hovered = desk.shot();
    assert!(!near(&hovered, 120, 80, SQUARE), "the hovered box is tinted");
    assert_ne!(hovered.get_pixel(104, 50), plain.get_pixel(104, 50), "its label above it");
    // the comment has the box and its picture as they were at the click, and no key of it is the app's
    desk.click(position);
    desk.fix_square(300, 60);
    desk.press(key("enter", None));
    assert!(desk.comments.is_empty(), "nothing was typed");
    desk.press(key("a", Some("a bit larger")));
    desk.press(key("enter", None));
    desk.until("the comment", |desk| desk.comments.len() == 1);
    let (id, comment) = desk.comments.pop().unwrap();
    assert_eq!((&comment["source"], &comment["tab_id"], &comment["text"]), (&json!("app"), &json!(TAB), &json!("a bit larger")));
    assert_eq!(comment["what"], json!("box \"square\" (\"e:1:1\") at 100,60 40×40"));
    let crop = PathBuf::from(comment["crop"].as_str().unwrap());
    assert_eq!(crop.parent().unwrap(), desk.dir.path().join("data/comments"), "where the core takes it from (comments_crop_ok)");
    assert!(crop.file_name().unwrap().to_str().unwrap().starts_with("c-"));
    let picture = image::open(&crop).unwrap().to_rgba8();
    assert_eq!(picture.dimensions(), (88, 88), "24 px around it");
    assert_px(&picture, 44, 44, SQUARE, "the square, where it was");
    // refused, it is still there to be sent again; taken, it is gone
    desk.message(json!({"v":1,"type":"result","id":id,"result":{"ok":false,"error":"too many comments"}}));
    assert!(matches!(&desk.events.take()[..], [AppTabEvent::Failed(why)] if why == "too many comments"));
    assert_eq!(commenting(&mut desk).as_deref(), Some("square"));
    // the keyboard is still in it: a letter is no key of the app's, and Escape gives it up
    desk.press(key("b", Some(" now")));
    desk.click(point(px(400.0 - 30.0), px(300.0 - 20.0)));
    desk.until("the comment again", |desk| desk.comments.len() == 1);
    let (id, comment) = desk.comments.pop().unwrap();
    assert_eq!(comment["text"], "a bit larger now");
    let of_the_app = |desk: &mut Desk| {
        let view = desk.view().unwrap();
        desk.cx.update_window(desk.window, |_, window, cx| view.read(cx).focus_handle(cx).is_focused(window)).unwrap()
    };
    assert!(!of_the_app(&mut desk), "the core has not taken it yet");
    desk.message(json!({"v":1,"type":"result","id":id,"result":{"ok":true,"created_id":4}}));
    desk.pump();
    assert_eq!((commenting(&mut desk), of_the_app(&mut desk)), (None, true));
    // cancelled while its picture is being made: nobody hears of it, and the picture goes
    let pictures = |desk: &Desk| std::fs::read_dir(desk.dir.path().join("data/comments")).unwrap().count();
    let before = pictures(&desk);
    desk.click(point(px(320.0), px(80.0)));
    desk.press(key("c", Some("never mind")));
    desk.shot();
    for key in ["enter", "escape"] {
        // (each is an update of its own, and what runs beside the window gets no turn between them)
        desk.cx.update_window(desk.window, |_, window, cx| window.dispatch_keystroke(Keystroke::parse(key).unwrap(), cx)).unwrap();
    }
    assert_eq!(commenting(&mut desk), None);
    let until = Instant::now() + Duration::from_millis(500);
    while Instant::now() < until {
        desk.pump();
    }
    assert_eq!((desk.comments.len(), pictures(&desk)), (0, before));
    // another place: the boxes follow
    desk.fix_square(200, 60);
    let img = desk.shot();
    assert_px(&img, 200, 80, accent, "the box went with it");
    assert_px(&img, 100, 80, GROUND, "and is not where it was");
    // the way out is in the corner, over the frame: it has the size it had, and a click there is no box's
    assert_eq!(desk.read(|v| v.surface().unwrap().ring().current()), ring, "no other ring");
    desk.events.take();
    desk.click(point(px(400.0 - 40.0), px(BAR as f32 / 2.0)));
    assert!(!desk.read(|v| v.inspecting()) && desk.events.take().is_empty());
    assert_px(&desk.shot(), 20, 130, WALL, "no boxes any more");
    let heard: Vec<Value> = desk.inputs().split_off(inputs).into_iter().filter(|e| e["event"] != "focus").collect();
    assert_eq!(heard, [json!(null); 0]);
    desk.close();
}

// A crash: the last frame stays, dimmed, under what the app printed and the bar, whose Restart
// starts it again.
#[test]
fn a_crash_shows_the_bar_and_restart_runs_it_again() {
    let mut desk = Desk::open();
    let once = desk.dir.path().join("crashed").display().to_string();
    desk.start(&["--crash-after", "20", "--once", &once]);
    desk.until("the crash", |desk| {
        desk.shot();
        // (the drawing may be what sees it: the core is told at once, and hears of it at the next turn)
        desk.reported.last().is_some_and(|(status, _)| status == "exited") && desk.log().contains("crashing after")
    });
    assert_eq!(desk.read(|v| (v.status(), v.exit_code(), v.pid())), (AppStatus::Exited, 134, None));
    assert_eq!(desk.reported.last(), Some(&("exited".to_string(), 134)));
    assert_eq!(testing::totals(), (1, 0, 0), "only the last frame's surface is left");
    let img = desk.shot();
    let dimmed = GROUND.map(|c| (f32::from(c) * 0.43).round() as u8);
    assert_px(&img, 390, 20 + BAR, dimmed, "its last frame, dimmed");
    let quiet = desk.result(json!({"app_call":{"tab_id":TAB,"method":"tab.describe","params":"","timeout_ms":0}}));
    assert_eq!(quiet["data"]["code"], "tab_gone");
    let kept = desk.result(json!({"app_screenshot":{"tab_id":TAB,"has_rect":false}}));
    assert_eq!(kept["ok"], true, "the last frame can still be taken: {kept}");
    assert!(near(&image::open(kept["data"]["path"].as_str().unwrap()).unwrap().to_rgba8(), 390, 20, GROUND));

    // the bar's last button
    let restart = point(px(400.0 - 40.0), px(BAR as f32 / 2.0));
    desk.click(restart);
    let (last, mut starting) = (desk.frames(), 0);
    desk.until("the app again", |desk| {
        let img = desk.shot();
        if desk.frames() == last && desk.pids.len() == 2 {
            assert_px(&img, 390, 20 + BAR, dimmed, "the old frame stays dimmed until there is a new one");
            starting += 1;
        }
        desk.status() == AppStatus::Running
    });
    assert!(starting > 0);
    assert_eq!(desk.pids.len(), 2);
    desk.fix_square(100, 60);
    assert_px(&desk.shot(), 390, 20 + BAR, GROUND, "in full light");
    assert_eq!(testing::totals().0, 3, "a ring of its own");
    desk.close();
}

// "Restart me" (75) is obeyed three times, then it is an exit like any other.
#[test]
fn exit_75_restarts_three_times() {
    let mut desk = Desk::open();
    desk.start_hidden(&["--exit", "75"]);
    desk.until("it to stay down", |desk| {
        desk.reported.last().is_some_and(|(status, _)| status == "exited") && desk.log().matches("exit 75: restarting").count() == 3 && !desk.read(|v| v.pid().is_some())
    });
    assert_eq!(desk.log().matches("exited (code 75)").count(), 4);
    assert_eq!(desk.reported.last(), Some(&("exited".to_string(), 75)));
    desk.close();
}

// An app that stops drawing but answers is stalled; one that answers nothing is not responding,
// its calls time out, and closing its tab still ends it.
#[test]
fn a_silent_app_is_told_from_a_hung_one() {
    let mut desk = Desk::open();
    desk.start(&["--freeze-after", "10"]);
    let last_frame = |desk: &mut Desk| desk.read(|v| v.surface().unwrap().ring().newest().is_some_and(|f| f.seq == 10));
    desk.until("its last frame", last_frame);
    desk.skip(2000);
    desk.until("the stall", |desk| desk.status() == AppStatus::Stalled);
    assert_eq!(desk.result(json!({"app_call":{"tab_id":TAB,"method":"tab.ping","params":"","timeout_ms":0}}))["ok"], true);
    desk.close();

    let mut desk = Desk::open();
    desk.start(&["--hang-after", "10"]);
    desk.until("its last frame", last_frame);
    desk.skip(2000); // it is asked
    desk.skip(1000);
    desk.until("the hang", |desk| desk.status() == AppStatus::NotResponding);
    let late = desk.result(json!({"app_call":{"tab_id":TAB,"method":"game.get","params":"","timeout_ms":100}}));
    assert_eq!(late["data"]["code"], "timeout");
    desk.clock = None;
    desk.close_tab();
    desk.skip(1900);
    std::thread::sleep(Duration::from_millis(50)); // (it would be gone by now, once the window has looked)
    desk.pump();
    assert!(desk.pids.iter().all(|pid| alive(*pid)), "it was asked first");
    desk.skip(100);
    desk.until("its end after 2 s", |desk| !desk.pids.iter().any(|pid| alive(*pid)));
    desk.clock = Some(Instant::now());
    desk.gone();
}

// An engine that connects and hangs before its first frame is not responding, not starting for good:
// this test is it, with the tab's own token and key.
#[test]
fn an_app_that_never_draws_is_told_from_one_that_starts() {
    let mut desk = Desk::open();
    assert_eq!(desk.result(json!({"new_app_tab":{"session":3,"argv":["/bin/sh", "-c", "sleep 300"],"cwd":"/","title":"silent"}}))["ok"], true);
    desk.show(true);
    desk.until("its token", |desk| desk.token.is_some() && !desk.pids.is_empty());
    let connects = |desk: &mut Desk| {
        let mut socket = UnixStream::connect(&desk.socket).unwrap();
        writeln!(socket, "{}", json!({"id":"1","v":1,"type":"hello","token":desk.token})).unwrap();
        desk.until("the hello", |desk| desk.token.is_none());
        socket
    };
    let mut first = connects(&mut desk);
    let service = std::ffi::CString::new(desk.service.borrow().as_ref().unwrap().name.clone()).unwrap();
    let key: Vec<u8> = desk.keys[&TAB].as_bytes().chunks(2).map(|x| u8::from_str_radix(std::str::from_utf8(x).unwrap(), 16).unwrap()).collect();
    desk.clock = None;
    // SAFETY: this process' own group; the strings and the key outlive the calls.
    unsafe {
        dh_frames_chan_set_proc(TAB, libc::getpgid(0), libc::getsid(0));
        assert!(!dh_frames_connect(service.as_ptr(), key.as_ptr(), TAB, metal_handles().unwrap().device, std::ptr::null_mut(), 0).is_null());
    }
    desk.until("its ring", |desk| {
        desk.shot();
        desk.read(|v| v.surface().unwrap().ring().size().is_some())
    });
    assert_eq!(desk.status(), AppStatus::Starting);
    // asked after 2 s, and given one to answer
    for ms in [1900, 100, 900] {
        desk.skip(ms);
        assert_eq!(desk.status(), AppStatus::Starting);
    }
    desk.skip(100);
    assert_eq!(desk.status(), AppStatus::NotResponding);
    desk.clock = Some(Instant::now());
    assert_eq!(desk.reported, [("not_responding".to_string(), -1)]);
    // the bar has its buttons: the last one starts it again
    desk.click(point(px(400.0 - 40.0), px(BAR as f32 / 2.0)));
    desk.until("another program", |desk| desk.pids.len() == 2 && desk.token.is_some());
    assert_eq!(desk.status(), AppStatus::Starting);
    // what the one before it still says is no answer of this one's
    let mut second = connects(&mut desk);
    desk.skip(2000); // (sooner after a start, that it is connected may still be said of that one)
    let asked = desk.call(json!({"app_call":{"tab_id":TAB,"method":"tab.ping","params":"","timeout_ms":0}}), "ui");
    desk.pump();
    assert_eq!(desk.answers[&format!("h{asked}")]["pending"], true);
    second.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
    let mut lines = BufReader::new(second.try_clone().unwrap()).lines().skip(1).map(|line| serde_json::from_str::<Value>(&line.unwrap()).unwrap());
    let id = lines.find(|line| line["type"] == "tab.ping").unwrap()["id"].clone();
    let answer = |of: u8| json!({"id":id,"v":1,"type":"result","result":{"ok":true,"data":{"of":of}}});
    writeln!(first, "{}", answer(1)).unwrap();
    desk.until("the late line", |desk| desk.late.len() == 1);
    assert!(!desk.done.contains_key(&asked));
    writeln!(second, "{}", answer(2)).unwrap();
    desk.until("the answer", |desk| desk.done.contains_key(&asked));
    assert_eq!(desk.done[&asked]["data"], json!({"of":2}));
    desk.close();
}

// A closed tab's program goes on SIGTERM, what it started does not: that is killed too.
#[test]
fn closing_ends_all_that_a_program_started() {
    let mut desk = Desk::open();
    let argv = json!(["/bin/sh", "-c", "(trap '' TERM; echo deaf; exec sleep 300) & trap 'exit 0' TERM; echo child $!; while :; do sleep 0.02; done"]);
    assert_eq!(desk.result(json!({"new_app_tab":{"session":3,"argv":argv,"cwd":"/","title":"stubborn"}}))["ok"], true);
    desk.until("its child", |desk| ["child ", "deaf"].iter().all(|said| desk.log().lines().any(|l| l.starts_with(said))));
    let child = desk.log().lines().find_map(|l| l.strip_prefix("child ")).unwrap().parse().unwrap();
    desk.pids.push(child);
    desk.clock = None;
    desk.close_tab();
    desk.skip(2000);
    desk.skip(2900);
    std::thread::sleep(Duration::from_millis(50)); // (it would be gone by now)
    assert!(alive(child), "it has 5 s");
    desk.skip(100);
    desk.until("the child's end after 5 s", |_| !alive(child));
    desk.clock = Some(Instant::now());
    desk.gone();
}

// A tab behind the user's view draws its first frame, then rests; a screenshot wakes it for one
// more. Agents may have eight.
#[test]
fn a_hidden_app_draws_only_when_asked() {
    let mut desk = Desk::open();
    desk.start_hidden(&[]);
    desk.until("its first frame, and rest", |desk| desk.log().contains("visible: false"));
    desk.until("a second in which it didn't even ask for a surface", |desk| desk.log().contains("last second: 0 frames, no slot 0 of 0"));
    assert_eq!(desk.read(|v| v.surface().unwrap().ring().size()), Some((320, 240, 1.0)), "the size it was given for want of a pane");
    let before = desk.read(|v| v.surface().unwrap().ring().newest()).unwrap();
    let shot = desk.result(json!({"app_screenshot":{"tab_id":TAB,"has_rect":false}}));
    assert_eq!((shot["data"]["w"].as_u64(), shot["data"]["visible"].as_bool()), (Some(320), Some(false)), "{shot}");
    assert!(shot["data"]["seq"].as_u64().unwrap() > before.seq, "a fresh frame");
    desk.until("rest again", |desk| desk.log().matches("visible: false").count() == 2);
    desk.show(true);
    desk.until("frames of the pane's size", |desk| {
        desk.shot();
        desk.read(|v| v.surface().unwrap().ring().newest().is_some_and(|f| f.width == 400))
    });
    desk.close();
}

// A tab may be hidden with its view still in the window: no scene has its surface then, so the slot
// a screenshot's frame replaces is not drawn from after it went back.
#[test]
fn a_hidden_tab_in_the_window_is_in_no_scene() {
    let mut desk = Desk::open();
    desk.start(&[]);
    let view = desk.view().unwrap();
    view.update(&mut desk.cx, |v, cx| v.set_visible(false, cx));
    let sampled = |desk: &mut Desk| {
        desk.shot();
        take_bgra_surface_iosurface_id()
    };
    sampled(&mut desk);
    for round in 0..3 {
        let before = desk.frames();
        let n = desk.call(json!({"app_screenshot":{"tab_id":TAB,"has_rect":false}}), "ui");
        desk.until("the screenshot", |desk| {
            assert_eq!(sampled(desk), 0, "round {round}: a hidden tab's surface was drawn");
            desk.done.contains_key(&n)
        });
        assert!(desk.done[&n]["ok"] == true && desk.frames() > before, "a fresh frame, taken unseen");
    }
    view.update(&mut desk.cx, |v, cx| v.set_visible(true, cx));
    desk.until("it on screen again", |desk| sampled(desk) != 0);
    desk.close();
}

// A screenshot still being written when its tab closes, or its time is up, is answered then, once,
// and leaves no file.
#[test]
fn a_screenshot_nobody_waits_for_any_more_leaves_nothing() {
    let mut desk = Desk::open();
    desk.start(&[]);
    let ask = json!({"app_screenshot":{"tab_id":TAB,"has_rect":false}});
    let late = desk.call(ask.clone(), "ui");
    // (nothing is written until the tests' executor runs, and the time alone does not make it)
    desk.cx.background_executor().scheduler_executor().scheduler().as_test().unwrap().clock().advance(Duration::from_secs(31));
    desk.until("its end", |desk| desk.done.contains_key(&late));
    assert_eq!((desk.done[&late]["ok"].as_bool(), desk.done[&late]["data"]["code"].as_str()), (Some(false), Some("timeout")));
    desk.pump();
    assert_eq!(desk.shots(), 0);

    let kept = desk.result(ask.clone());
    assert_eq!((kept["ok"].as_bool(), desk.shots()), (Some(true), 1));
    let cut = desk.call(ask, "ui");
    let tabs = desk.tabs.clone();
    desk.shell.clone().update(&mut desk.cx, |shell, _| shell.shown = None);
    tabs.update(&mut desk.cx, |tabs, cx| tabs.close(TAB, cx));
    for _ in 0..20 {
        desk.pump(); // (a second answer would fail there)
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(desk.done[&cut]["data"]["code"], "tab_gone");
    assert_eq!(desk.shots(), 1, "only the one that was answered");
    desk.gone();
}

// Quitting with an app that ignores everything: it is gone when the window is.
#[test]
fn quitting_leaves_no_app_behind() {
    let mut desk = Desk::open();
    desk.start(&["--hang-after", "5"]);
    desk.until("the hang", |desk| desk.log().contains("hanging after 5 frames"));
    desk.shell.clone().update(&mut desk.cx, |shell, _| shell.shown = None);
    let tabs = desk.tabs.clone();
    let quitting = Instant::now();
    tabs.update(&mut desk.cx, |tabs, cx| tabs.shutdown(cx));
    assert!(quitting.elapsed() < Duration::from_secs(2), "not the two seconds a closed tab's app has to end");
    desk.shell.clone().update(&mut desk.cx, |_, cx| cx.notify());
    desk.gone();
}
