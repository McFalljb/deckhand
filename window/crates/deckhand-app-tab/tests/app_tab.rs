//! App tabs against a real app (crates/deckhand-fake-app): spawned as a child, drawing on the GPU into
//! rings this process shares over Mach, shown in a headless window.
//!
//! `python3 tests/window.py deckhand-app-tab` builds the app and says where it is in DECKHAND_FAKE_APP
//! ([`fake_app`]).
//!
//! [`Desk`] stands in for the core: its socket, the app's token and hello, and the messages both ways.
//! To the app it speaks the bridge's protocol, as every core does (`deckhand_protocol::bridge`), and passes its lines on
//! as they are; to the window it says what a core does, and checks each command as one.
#![cfg(target_os = "macos")]

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::io::{BufRead as _, BufReader, Write as _};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, mpsc};
use std::task::Poll;
use std::time::{Duration, Instant};

use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
use deckhand_app_tab::{AppLink, AppTabEvent, AppTabView, AppTabs, AppTabsOptions, Launch};
use deckhand_protocol::bridge;
use deckhand_protocol::caller::Caller;
use deckhand_protocol::command::Command;
use deckhand_protocol::command::agents::{CommentAdd, CommentOn, CommentOnTab};
use deckhand_protocol::command::pages::{AppCall, AppInput, AppOpen, AppScreenshot, AppScreenshotReply};
use deckhand_protocol::error::{Detail, ErrorCode, Refusal};
use deckhand_protocol::hello::{FirstMessage, read_hello};
use deckhand_protocol::id::{SessionId, TabId};
use deckhand_protocol::message::{AppDoor, AppEnv, AppNews, AppStarts, Final, FromApp, TabCall, ToApp};
use deckhand_protocol::text::{AppLine, Secret, Sha256};
use deckhand_protocol::view::AppState;
use deckhand_shown::tabs::Key;
use deckhand_surfaces::testing;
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

/// What the window says, in its order.
#[allow(clippy::large_enum_variant, reason = "a few of a test's")]
enum Said {
    Starts(AppStarts),
    Line(ToApp),
    Reports(AppNews),
    Answers(u64, Final),
    Asks(u64, Command),
}

#[derive(Clone, Default)]
struct Link(Rc<RefCell<VecDeque<Said>>>, Rc<Cell<bool>>);

impl Link {
    fn says(&self, said: Said) -> bool {
        let live = !self.1.get();
        if live {
            self.0.borrow_mut().push_back(said);
        }
        live
    }
}
impl AppLink for Link {
    fn starts(&self, what: AppStarts) -> bool {
        assert_eq!(what.tab, this().tab);
        self.says(Said::Starts(what))
    }
    fn line(&self, line: ToApp) -> bool {
        self.says(Said::Line(line))
    }
    fn reports(&self, news: AppNews) -> bool {
        self.says(Said::Reports(news))
    }
    fn answers(&self, call: u64, answer: Final) {
        self.says(Said::Answers(call, answer));
    }
    fn asks(&self, tab: Key, ask: u64, command: Command) {
        assert_eq!(tab, this());
        self.says(Said::Asks(ask, command));
    }
}

/// By connection, in the order they came.
enum Heard {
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
    from_apps: mpsc::Receiver<Heard>,
    link: Link,
    token: Option<String>,
    /// How the program is, as the core heard it last
    news: Option<AppNews>,
    /// What the row of the tab has the window start
    launch: Option<Launch>,
    app: Option<(usize, UnixStream)>,
    starts: u32,
    /// The environments wait here, while they are kept
    keeps_env: bool,
    /// What is said to the app now is lost, as with a link that is cut
    loses_lines: bool,
    kept: Vec<AppEnv>,
    /// What a connection said after another one had taken its place: nobody's any more
    late: Vec<String>,
    calls: u64,
    done: HashMap<u64, Final>,
    comments: Vec<(u64, CommentAdd)>,
    /// every state the core was told, in order
    reported: Vec<AppState>,
    pids: Vec<i32>,
    dir: tempfile::TempDir,
    _gpu: MutexGuard<'static, ()>,
}

const TAB: u64 = 9;

fn this() -> Key {
    Key { tab: TabId::here(TAB), born: 1 }
}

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
                    let hello = lines.next().map(|line| Heard::Hello(n, stream, line));
                    for said in hello.into_iter().chain(lines.map(|line| Heard::Line(n, line))) {
                        if to_desk.send(said).is_err() {
                            return;
                        }
                    }
                    let _ = to_desk.send(Heard::Closed(n));
                });
            }
        });

        let (link, events) = <(Link, Rc<RefCell<Vec<AppTabEvent>>>)>::default();
        let mut cx = HeadlessAppContext::with_platform(Arc::new(gpui_platform_apple::AppleTextSystem::new()), Arc::new(gpui_kit::assets::Assets), gpui_kit::platform::current_headless_renderer);
        cx.allow_parking(); // Mach, the child's exit and its output wake it from their own threads
        let env = vec![("PATH".to_string(), "/usr/bin:/bin".to_string()), ("DECKHAND_TOKEN".to_string(), "not this one".to_string())];
        let options = AppTabsOptions { data_dir: dir.path().join("data"), env, display: (120, 1.0), pane_size: (320.0, 240.0) };
        let (tabs, opening) = cx.update(|cx| {
            gpui_kit::init(cx);
            deckhand_kit::init(cx);
            let tabs = cx.new(|cx| AppTabs::new(link.clone(), options, cx));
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
            link,
            token: None,
            news: None,
            launch: None,
            app: None,
            starts: 0,
            keeps_env: false,
            loses_lines: false,
            kept: Vec::new(),
            late: Vec::new(),
            calls: 0,
            done: HashMap::new(),
            comments: Vec::new(),
            reported: Vec::new(),
            pids: Vec::new(),
            dir,
            _gpu: gpu,
        }
    }

    // ---- the core ----

    fn tabs(&mut self, does: impl FnOnce(&mut AppTabs, &mut Context<AppTabs>)) {
        self.tabs.clone().update(&mut self.cx, does);
    }

    /// Asks the window's part for something. The call's number.
    fn call(&mut self, command: Value) -> u64 {
        let command: Command = serde_json::from_value(command.clone()).unwrap_or_else(|why| panic!("{command}: {why}"));
        self.calls += 1;
        let (n, asked, launch) = (self.calls, TabCall { tab: this().tab, by: Caller::UserHere {}, command }, self.launch.clone());
        self.tabs(|tabs, cx| tabs.call(n, &asked, launch, cx));
        n
    }

    /// ... and its answer.
    #[track_caller]
    fn result(&mut self, command: Value) -> Final {
        let n = self.call(command);
        let mut answer = None;
        self.until("an answer", |desk| {
            answer = desk.done.get(&n).cloned();
            answer.is_some()
        });
        answer.unwrap()
    }
    /// What the app answers to `method`.
    #[track_caller]
    fn asks_app(&mut self, method: &str, params: Value, timeout_ms: u32) -> Result<Value, Refusal> {
        let answer = self.result(json!({ "type": "app.call", "tab": this().tab, "method": method, "params": params, "timeout_ms": timeout_ms }));
        answer.read::<AppCall>().map(|reply| serde_json::from_str(reply.result.text()).unwrap())
    }
    #[track_caller]
    fn screenshot(&mut self, rect: Option<[f64; 4]>) -> Result<AppScreenshotReply, Refusal> {
        self.result(screenshot(rect)).read::<AppScreenshot>()
    }

    /// Everything the window and the apps said, answered.
    fn pump(&mut self) {
        if let Some(clock) = &mut self.clock {
            let now = Instant::now();
            self.cx.advance_clock(now - std::mem::replace(clock, now));
        }
        self.cx.run_until_parked();
        loop {
            let Some(said) = self.link.0.borrow_mut().pop_front() else { break };
            self.window_said(said);
        }
        while let Ok(from_app) = self.from_apps.try_recv() {
            match from_app {
                Heard::Closed(n) => {
                    if self.app.take_if(|(app, _)| *app == n).is_some() {
                        self.tabs(|tabs, cx| tabs.connected(this().tab, false, cx));
                    }
                }
                Heard::Hello(n, stream, line) => self.app_came(n, stream, &line),
                Heard::Line(n, line) if self.app.as_ref().is_some_and(|(app, _)| *app == n) => self.app_said(&line),
                Heard::Line(_, line) => self.late.push(line),
            }
        }
        loop {
            let Some(said) = self.link.0.borrow_mut().pop_front() else { break };
            self.window_said(said);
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
        let (pid, door) = self.news.as_ref().map(|news| (news.pid, news.door.clone())).unwrap();
        assert!(pid.is_some(), "whose token it is");
        // (another display than the one that the window tells it of then)
        let door = AppDoor { fps: 75, scale: 3.0, ..door.expect("where it draws is said before it is there") };
        stream.write_all(&[&bridge::welcome(&id, TAB, &hello.token, &door)[..], b"\n"].concat()).unwrap();
        self.app = Some((n, stream));
        self.tabs(|tabs, cx| tabs.connected(this().tab, true, cx));
    }

    fn app_said(&mut self, line: &str) {
        let message = bridge::Message::read(line.as_bytes()).unwrap();
        if message.kind == "result" || message.field::<String>("event").as_deref() == Some("tab.boxes") {
            let from = FromApp { tab: this().tab, line: AppLine::new(line).unwrap() };
            self.tabs(|tabs, cx| tabs.said(&from, cx));
        }
    }

    fn window_said(&mut self, said: Said) {
        match said {
            Said::Starts(AppStarts { tab, attempt }) => {
                self.starts += 1;
                let token = format!("token-{}", self.starts);
                let env = [("DECKHAND_SOCKET", self.socket.display().to_string()), ("DECKHAND_TOKEN", token.clone()), ("DECKHAND_APP", "1".into())];
                self.token = Some(token);
                let env = AppEnv { tab, attempt, env: env.map(|(name, value)| (name.to_string(), Secret::new(value))).into() };
                if self.keeps_env {
                    self.kept.push(env);
                } else {
                    self.tabs(|tabs, cx| tabs.env(env, cx));
                }
            }
            Said::Line(to) => {
                if let Some((_, app)) = self.app.as_mut().filter(|_| !self.loses_lines) {
                    let _ = app.write_all(format!("{}\n", to.line.as_str()).as_bytes());
                }
            }
            Said::Reports(news) => {
                if self.reported.last() != Some(&news.state) {
                    self.reported.push(news.state);
                }
                self.news = Some(news);
            }
            Said::Answers(call, answer) => assert!(self.done.insert(call, answer).is_none(), "a call is answered once"),
            Said::Asks(ask, Command::CommentAdd(comment)) => self.comments.push((ask, comment)),
            // the user's, from the bar: back to the window's part, as the core has it done there
            Said::Asks(ask, command) => {
                self.call(serde_json::to_value(command).unwrap());
                self.tabs(|tabs, cx| tabs.ended(this(), ask, Ok(()), cx));
            }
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
        self.open_app(argv, "sandbox", self.dir.path().into());
        let (view, events) = (self.view().unwrap(), self.events.clone());
        self.cx.update(|cx| cx.subscribe(&view, move |_, e, _| events.borrow_mut().push(e.clone())).detach());
    }

    /// `app.open`, and first its row.
    fn open_app(&mut self, argv: Vec<String>, title: &str, folder: PathBuf) {
        let launch = Launch { session: SessionId::here(3), title: title.into(), argv: argv.clone(), folder: Some(folder.clone()), by_agent: false };
        self.launch = Some(launch.clone());
        self.tabs(|tabs, cx| tabs.comes(this(), launch, true, cx));
        let opened = self.result(json!({ "type": "app.open", "app": { "kind": "one_off", "argv": argv, "folder": folder } }));
        assert_eq!(opened.read::<AppOpen>().unwrap().tab, this().tab);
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
        self.cx.update(|cx| tabs.read(cx).view(this().tab).cloned())
    }

    fn read<R>(&mut self, f: impl FnOnce(&AppTabView) -> R) -> R {
        let view = self.view().unwrap();
        self.cx.update(|cx| f(view.read(cx)))
    }

    fn frames(&mut self) -> u64 {
        self.read(|v| v.surface().unwrap().ring().presented())
    }

    fn status(&mut self) -> AppState {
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
        let reply = self.asks_app("game.set", json!({ "path": "square", "value": { "x": x, "y": y } }), 10_000).unwrap();
        assert_eq!(reply["value"], json!({"x":x,"y":y,"w":40,"h":40,"moving":false}));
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
        self.tabs.clone().update(&mut self.cx, |tabs, cx| tabs.close(this(), cx));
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

fn screenshot(rect: Option<[f64; 4]>) -> Value {
    let mut command = json!({ "type": "app.screenshot", "tab": this().tab });
    if let Some([x, y, w, h]) = rect {
        command["rect"] = json!({ "x": x, "y": y, "w": w, "h": h });
    }
    command
}

fn inspect(on: bool) -> Value {
    json!({ "type": "app.inspect", "tab": this().tab, "on": on })
}

fn code<T: std::fmt::Debug>(refused: Result<T, Refusal>) -> ErrorCode {
    refused.unwrap_err().code()
}

fn picture(shot: &AppScreenshotReply) -> RgbaImage {
    image::open(shot.picture.path.as_str()).unwrap().to_rgba8()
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
    assert_eq!(desk.status(), AppState::Running);
    assert_eq!(desk.reported, [AppState::Starting, AppState::Running]);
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

    assert!(desk.log().contains("display fps 75 scale 3.00"));
    assert_eq!(desk.asks_app("game.get", json!({ "path": "display" }), 2000).unwrap()["value"], json!({"fps":120,"scale":1.0,"pace":60}), "tab.display reached it");
    let missing = desk.asks_app("game.get", json!({ "path": "nope" }), 2000).unwrap_err();
    let Some(Detail::App(said)) = missing.detail() else { panic!("{missing:?}") };
    let said: Value = serde_json::from_str(said.data.text()).unwrap();
    assert_eq!((missing.code(), missing.message(), &said["at"]), (ErrorCode::AppError, "no such path", &json!("game")), "all that it said of it");
    assert_eq!(code(desk.asks_app("no.such.method", json!({}), 2000)), ErrorCode::AppError);

    let whole = desk.screenshot(None).unwrap();
    let it = &whole.picture;
    assert_eq!((it.width, it.height, it.scale, it.on_screen), (400, 300, 1.0, true), "{whole:?}");
    let path = Path::new(it.path.as_str());
    assert!(path.starts_with(desk.dir.path().join("data/apps/shots")));
    assert_eq!(path.metadata().unwrap().len(), it.bytes.get());
    let png = picture(&whole);
    let window = image::imageops::crop_imm(&img, 0, 0, 400, 300).to_image();
    assert_eq!(png.dimensions(), window.dimensions());
    assert!(png.pixels().zip(window.pixels()).all(|(a, b)| a.0[..3].iter().zip(&b.0[..3]).all(|(a, b)| a.abs_diff(*b) <= 1)), "the PNG is the frame on screen");
    let part = desk.screenshot(Some([130.0, 90.0, 20.0, 20.0])).unwrap();
    let rect = &part.picture.rect;
    assert_eq!((rect.x, rect.y, rect.w, rect.h), (130.0, 90.0, 20.0, 20.0));
    let part = picture(&part);
    assert_eq!((part.dimensions(), &part.get_pixel(9, 9).0[..3], &part.get_pixel(10, 10).0[..3]), ((20, 20), &SQUARE[..], &GROUND[..]));
    let files = desk.shots();
    assert_eq!(code(desk.screenshot(Some([900.0, 0.0, 5.0, 5.0]))), ErrorCode::BadArguments);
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
    assert_eq!(desk.reported, [AppState::Starting, AppState::Running], "never stalled");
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
    let agents = json!({ "type": "app.input", "tab": this().tab, "events": [{ "event": "key", "action": "down", "key": "w" }, { "event": "char", "text": "é" }] });
    assert_eq!(desk.result(agents).read::<AppInput>().unwrap().count.get(), 2);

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
    assert!(matches!(desk.result(inspect(true)), Final::Ok(_)));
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
    let (ask, comment) = desk.comments.pop().unwrap();
    let CommentOn::Tab(CommentOnTab { tab, what, crop: Some(crop) }) = &comment.on else { panic!("{comment:?}") };
    assert_eq!((*tab, comment.text.as_str(), crop.mime.as_str()), (this().tab, "a bit larger", "image/png"));
    assert_eq!(what.as_str(), "box \"square\" (\"e:1:1\") at 100,60 40×40");
    let picture = image::load_from_memory(&BASE64.decode(&crop.data).unwrap()).unwrap().to_rgba8();
    assert_eq!(picture.dimensions(), (88, 88), "24 px around it");
    assert_px(&picture, 44, 44, SQUARE, "the square, where it was");
    // refused, it is still there to be sent again; taken, it is gone
    desk.tabs(|tabs, cx| tabs.ended(this(), ask, Err("too many comments".into()), cx));
    assert!(matches!(&desk.events.take()[..], [AppTabEvent::Failed(why)] if why == "too many comments"));
    assert_eq!(commenting(&mut desk).as_deref(), Some("square"));
    // the keyboard is still in it: a letter is no key of the app's, and Escape gives it up
    desk.press(key("b", Some(" now")));
    desk.click(point(px(400.0 - 30.0), px(300.0 - 20.0)));
    desk.until("the comment again", |desk| desk.comments.len() == 1);
    let (ask, comment) = desk.comments.pop().unwrap();
    assert_eq!(comment.text.as_str(), "a bit larger now");
    let of_the_app = |desk: &mut Desk| {
        let view = desk.view().unwrap();
        desk.cx.update_window(desk.window, |_, window, cx| view.read(cx).focus_handle(cx).is_focused(window)).unwrap()
    };
    assert!(!of_the_app(&mut desk), "the core has not taken it yet");
    let other = Key { born: 2, ..this() };
    desk.tabs(|tabs, cx| tabs.ended(other, ask, Ok(()), cx));
    assert_eq!(commenting(&mut desk).as_deref(), Some("square"), "that was of a tab that had this id before");
    desk.tabs(|tabs, cx| tabs.ended(this(), ask, Ok(()), cx));
    desk.pump();
    assert_eq!((commenting(&mut desk), of_the_app(&mut desk)), (None, true));
    // cancelled while its picture is being made: nobody hears of it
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
    assert_eq!(desk.comments.len(), 0);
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
        desk.reported.last() == Some(&AppState::Exited) && desk.log().contains("crashing after")
    });
    assert_eq!(desk.read(|v| (v.status(), v.exit_code(), v.pid())), (AppState::Exited, 134, None));
    let news = desk.news.clone().unwrap();
    assert_eq!((news.state, news.message.unwrap().as_str(), news.pid, news.door), (AppState::Exited, "It ended with code 134.", None, None));
    assert_eq!(testing::totals(), (1, 0, 0), "only the last frame's surface is left");
    let img = desk.shot();
    let dimmed = GROUND.map(|c| (f32::from(c) * 0.43).round() as u8);
    assert_px(&img, 390, 20 + BAR, dimmed, "its last frame, dimmed");
    assert_eq!(code(desk.asks_app("tab.describe", json!({}), 1000)), ErrorCode::AppNotResponding);
    let kept = desk.screenshot(None).expect("the last frame can still be taken");
    assert!(near(&picture(&kept), 390, 20, GROUND));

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
        desk.status() == AppState::Running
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
    desk.until("it to stay down", |desk| desk.reported.last() == Some(&AppState::Exited) && desk.log().matches("exit 75: restarting").count() == 3 && !desk.read(|v| v.pid().is_some()));
    assert_eq!(desk.log().matches("exited (code 75)").count(), 4);
    assert_eq!((desk.starts, desk.read(|v| v.exit_code())), (4, 75));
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
    desk.until("the stall", |desk| desk.status() == AppState::Stalled);
    assert!(desk.asks_app("tab.ping", json!({}), 10_000).is_ok());
    desk.close();

    let mut desk = Desk::open();
    desk.start(&["--hang-after", "10"]);
    desk.until("its last frame", last_frame);
    desk.skip(2000); // it is asked
    desk.skip(1000);
    desk.until("the hang", |desk| desk.status() == AppState::NotResponding);
    assert_eq!(code(desk.asks_app("game.get", json!({}), 100)), ErrorCode::Timeout);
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
    desk.open_app(["/bin/sh", "-c", "sleep 300"].map(String::from).into(), "silent", "/".into());
    desk.show(true);
    desk.until("its token", |desk| desk.token.is_some() && !desk.pids.is_empty());
    let connects = |desk: &mut Desk| {
        let mut socket = UnixStream::connect(&desk.socket).unwrap();
        writeln!(socket, "{}", json!({"id":"1","v":1,"type":"hello","token":desk.token})).unwrap();
        desk.until("the hello", |desk| desk.token.is_none());
        socket
    };
    let mut first = connects(&mut desk);
    let door = desk.news.as_ref().unwrap().door.clone().unwrap();
    let service = std::ffi::CString::new(door.service.as_str()).unwrap();
    let secret: Vec<u8> = door.key.reveal().as_bytes().chunks(2).map(|x| u8::from_str_radix(std::str::from_utf8(x).unwrap(), 16).unwrap()).collect();
    desk.clock = None;
    // SAFETY: this process' own group; the strings and the key outlive the calls.
    unsafe {
        dh_frames_chan_set_proc(TAB, libc::getpgid(0), libc::getsid(0));
        assert!(!dh_frames_connect(service.as_ptr(), secret.as_ptr(), TAB, metal_handles().unwrap().device, std::ptr::null_mut(), 0).is_null());
    }
    desk.until("its ring", |desk| {
        desk.shot();
        desk.read(|v| v.surface().unwrap().ring().size().is_some())
    });
    assert_eq!(desk.status(), AppState::Starting);
    // asked after 2 s, and given one to answer
    for ms in [1900, 100, 900] {
        desk.skip(ms);
        assert_eq!(desk.status(), AppState::Starting);
    }
    desk.skip(100);
    assert_eq!(desk.status(), AppState::NotResponding);
    desk.clock = Some(Instant::now());
    assert_eq!(desk.reported, [AppState::Starting, AppState::NotResponding]);
    // the bar has its buttons: the last one starts it again
    desk.click(point(px(400.0 - 40.0), px(BAR as f32 / 2.0)));
    desk.until("another program", |desk| desk.pids.len() == 2 && desk.token.is_some());
    assert_eq!(desk.status(), AppState::Starting);
    // what the one before it still says is no answer of this one's
    let mut second = connects(&mut desk);
    desk.pump();
    let asked = desk.call(json!({ "type": "app.call", "tab": this().tab, "method": "tab.ping" }));
    desk.pump();
    assert!(!desk.done.contains_key(&asked));
    second.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
    let mut lines = BufReader::new(second.try_clone().unwrap()).lines().skip(1).map(|line| serde_json::from_str::<Value>(&line.unwrap()).unwrap());
    let id = lines.find(|line| line["type"] == "tab.ping").unwrap()["id"].clone();
    let answer = |of: u8| json!({"id":id,"v":1,"type":"result","result":{"ok":true,"data":{"of":of}}});
    writeln!(first, "{}", answer(1)).unwrap();
    desk.until("the late line", |desk| desk.late.len() == 1);
    assert!(!desk.done.contains_key(&asked));
    writeln!(second, "{}", answer(2)).unwrap();
    desk.until("the answer", |desk| desk.done.contains_key(&asked));
    assert_eq!(desk.done[&asked].clone().read::<AppCall>().unwrap().result.text(), r#"{"of":2}"#);
    desk.close();
}

// A closed tab's program goes on SIGTERM, what it started does not: that is killed too.
#[test]
fn closing_ends_all_that_a_program_started() {
    let mut desk = Desk::open();
    let argv = ["/bin/sh", "-c", "(trap '' TERM; echo deaf; exec sleep 300) & trap 'exit 0' TERM; echo child $!; while :; do sleep 0.02; done"];
    desk.open_app(argv.map(String::from).into(), "stubborn", "/".into());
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
    let shot = desk.screenshot(None).unwrap();
    assert_eq!((shot.picture.width, shot.picture.on_screen), (320, false), "{shot:?}");
    assert!(shot.seq.get() > before.seq, "a fresh frame");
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
        let n = desk.call(screenshot(None));
        desk.until("the screenshot", |desk| {
            assert_eq!(sampled(desk), 0, "round {round}: a hidden tab's surface was drawn");
            desk.done.contains_key(&n)
        });
        assert!(matches!(desk.done[&n], Final::Ok(_)) && desk.frames() > before, "a fresh frame, taken unseen");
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
    let end = |desk: &Desk, call: u64| code(desk.done[&call].clone().read::<AppScreenshot>());
    let late = desk.call(screenshot(None));
    // (nothing is written until the tests' executor runs, and the time alone does not make it)
    desk.cx.background_executor().scheduler_executor().scheduler().as_test().unwrap().clock().advance(Duration::from_secs(31));
    desk.until("its end", |desk| desk.done.contains_key(&late));
    assert_eq!(end(&desk, late), ErrorCode::Timeout);
    desk.pump();
    assert_eq!(desk.shots(), 0);

    assert_eq!((desk.screenshot(None).is_ok(), desk.shots()), (true, 1));
    let cut = desk.call(screenshot(None));
    let tabs = desk.tabs.clone();
    desk.shell.clone().update(&mut desk.cx, |shell, _| shell.shown = None);
    tabs.update(&mut desk.cx, |tabs, cx| tabs.close(this(), cx));
    for _ in 0..20 {
        desk.pump(); // (a second answer would fail there)
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(end(&desk, cut), ErrorCode::Gone);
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

// The link to the core is cut while the app runs, and there is another: it is the same program, on the screen all the time.
// Whoever waited for it at the cut is told, and nobody twice.
#[test]
fn an_app_goes_on_through_another_link() {
    let mut desk = Desk::open();
    desk.start(&[]);
    desk.until("its word that it runs", |desk| desk.news.as_ref().is_some_and(|news| news.state == AppState::Running));
    let (pids, news) = (desk.pids.clone(), desk.news.clone());
    let waits = desk.call(screenshot(None));
    desk.link.1.set(true);
    desk.tabs(|tabs, cx| tabs.work_ends(this(), cx));
    let frames = desk.frames();
    desk.until("frames without a link", |desk| {
        desk.shot();
        desk.frames() > frames
    });
    assert!(!desk.done.contains_key(&waits), "nobody is there to hear it");
    desk.news = None;
    desk.link.1.set(false);
    desk.tabs(|tabs, cx| tabs.tell_again(this(), true, cx));
    desk.pump();
    assert_eq!((&desk.news, desk.starts, &desk.pids), (&news, 1, &pids), "the new link hears all of it");
    desk.fix_square(100, 60);
    desk.close();
}

// Its environment doesn't come in time; Restart. That of the first try comes before the second's, or never. One program starts, with
// the second's token.
#[test]
fn a_late_environment_starts_nothing() {
    for comes_late in [true, false] {
        let mut desk = Desk::open();
        desk.clock = None;
        desk.keeps_env = true;
        desk.open_app([fake_app().display().to_string()].into(), "sandbox", desk.dir.path().into());
        desk.skip(9_999);
        assert_eq!(desk.reported, [AppState::Starting]);
        desk.skip(1);
        assert_eq!(desk.reported, [AppState::Starting, AppState::FailedToStart]);
        desk.result(json!({ "type": "app.restart", "tab": this().tab }));
        desk.pump();
        let [first, second] = std::mem::take(&mut desk.kept).try_into().unwrap();
        if comes_late {
            desk.tabs(|tabs, cx| tabs.env(first, cx));
            desk.pump();
            assert!(desk.pids.is_empty(), "nobody knows that token any more");
        }
        desk.tabs(|tabs, cx| tabs.env(second, cx));
        assert!(desk.read(|v| v.pid().is_some()), "the first one came late: {comes_late}");
        desk.clock = Some(Instant::now());
        desk.until("its hello", |desk| desk.app.is_some());
        assert_eq!((desk.pids.len(), desk.starts), (1, 2));
        desk.close();
    }
}

// The link is cut while an app that draws nothing is asked whether it is there, and the question is lost with it. On the next one it is
// asked again, and answers.
#[test]
fn an_app_asked_as_the_link_was_cut_is_asked_again() {
    let mut desk = Desk::open();
    desk.start(&["--freeze-after", "10"]);
    desk.until("its last frame", |desk| desk.read(|v| v.surface().unwrap().ring().newest().is_some_and(|f| f.seq == 10)));
    desk.clock = None;
    desk.loses_lines = true;
    desk.skip(2000);
    desk.link.1.set(true);
    desk.tabs(|tabs, cx| tabs.work_ends(this(), cx));
    desk.pump();
    desk.link.1.set(false);
    desk.loses_lines = false;
    desk.tabs(|tabs, cx| tabs.tell_again(this(), true, cx));
    desk.skip(3000);
    desk.until("its answer", |desk| desk.status() == AppState::Stalled);
    desk.clock = Some(Instant::now());
    desk.close();
}

impl Desk {
    /// Writes a comment on the square, up to its Enter.
    fn comments(&mut self, text: &'static str) {
        self.click(point(px(110.0), px(70.0)));
        self.press(key("a", Some(text)));
        assert_eq!(self.commented().as_deref(), Some("square"));
        self.shot();
        self.cx.update_window(self.window, |_, window, cx| window.dispatch_keystroke(key("enter", None), cx)).unwrap();
    }
    fn commented(&mut self) -> Option<String> {
        self.read(|v| v.commenting_on().map(|on| on.label.clone()))
    }
}

// The core has it, and the link is cut before that is heard: the session still says how it ended. Until then it can't be sent again.
#[test]
fn a_comment_is_sent_once_whatever_becomes_of_its_link() {
    let mut desk = Desk::open();
    desk.start(&[]);
    desk.fix_square(100, 60);
    assert!(matches!(desk.result(inspect(true)), Final::Ok(_)));
    desk.comments("larger");
    desk.until("the comment", |desk| desk.comments.len() == 1);
    let (ask, _) = desk.comments.pop().unwrap();
    desk.link.1.set(true);
    desk.tabs(|tabs, cx| tabs.work_ends(this(), cx));
    desk.link.1.set(false);
    desk.tabs(|tabs, cx| tabs.tell_again(this(), true, cx));
    desk.press(key("enter", None));
    desk.click(point(px(400.0 - 30.0), px(300.0 - 20.0)));
    assert_eq!((desk.comments.len(), desk.commented().as_deref()), (0, Some("square")), "it is on its way already");
    desk.tabs(|tabs, cx| tabs.ended(this(), ask, Ok(()), cx));
    assert_eq!(desk.commented(), None, "it is there");
    desk.close();
}

// Its picture is still being made, and the window's last picture still has the view: its number can be another tab's by then.
#[test]
fn a_comment_of_a_tab_that_closes_goes_nowhere() {
    let mut desk = Desk::open();
    desk.start(&[]);
    desk.fix_square(100, 60);
    assert!(matches!(desk.result(inspect(true)), Final::Ok(_)));
    desk.comments("larger");
    let view = desk.view().unwrap();
    desk.close_tab();
    desk.gone();
    drop(view);
    assert_eq!(desk.comments.len(), 0);
}

#[test]
fn a_closed_view_still_held_by_the_window_reports_and_sends_nothing() {
    let mut desk = Desk::open();
    desk.start(&[]);
    let view = desk.view().unwrap();
    // Focus the running view so on_blur is armed, then close while keeping the Entity alive (like rendered_frame)
    let other_focus = desk.cx.update(|cx| cx.focus_handle());
    desk.cx
        .update_window(desk.window, |_, window, cx| {
            let focus = view.read(cx).focus_handle(cx);
            window.focus(&focus, cx);
        })
        .unwrap();
    desk.pump();
    desk.close_tab();
    desk.pump();
    desk.reported.clear();
    desk.link.0.borrow_mut().clear();
    // Blur the dying view and move/scroll over the window before dropping it
    desk.cx
        .update_window(desk.window, |_, window, cx| {
            window.focus(&other_focus, cx);
            let at = point(px(120.0), px(90.0));
            window.dispatch_event(PlatformInput::MouseMove(MouseMoveEvent { position: at, ..Default::default() }), cx);
            window.dispatch_event(PlatformInput::Scroll(ScrollEvent { position: at, delta: ScrollDelta::Lines(point(0.0, 1.0)), ..Default::default() }), cx);
        })
        .unwrap();
    desk.pump();
    assert!(desk.reported.is_empty(), "closed view must not overwrite replacement with tab.report: {:?}", desk.reported);
    assert!(!desk.link.0.borrow().iter().any(|s| matches!(s, Said::Line(_) | Said::Reports(_))), "closed view must not send app.line or tab.report");
    drop(view);
}
