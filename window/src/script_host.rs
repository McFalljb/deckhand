//! The real window under a scene script (`DECKHAND_SCRIPT`, [`crate::autotest`]). Test builds only.
//!
//! A step reads what the core knows by then, so the messages it waits for are handed on here, in the
//! order they came ([`BridgeQueue::try_next`]), and not by the bridge's own task.

use std::cell::Cell;
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash as _, Hasher as _};
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use deckhand_core_client::env::{Env, Hook};
use deckhand_terminal::StreamState;
use deckhand_wire::facts::WindowFacts;
use deckhand_wire::msg::{PROTOCOL_VERSION, out};
use deckhand_wire::result::CommandResult;
use deckhand_wire::{Frame, Kind};
use gpui_kit::base::test_support::{self, ElementSnapshot};
use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{AnyWindowHandle, App, Entity, Keystroke, Modifiers, MouseButton, Pixels, PlatformInput, Point, WeakEntity, Window, px, size};
use serde_json::{Value, json};

mod idle;
mod markdown;
mod marks;
mod panes;
mod web;

use crate::app::{BridgeQueue, DeckhandApp, Links, WINDOW_SIZE};
use crate::autotest::{self, Driver, HostStep, Next, NodePoint, ScriptCaller, ScriptHost};

const ID_PREFIX: &str = "autotest:";
/// How long a step waits for the core's answer (SCRIPT_CORE_WAIT, src/autotest.odin).
pub const CORE_WAIT: Duration = Duration::from_secs(20);
/// Between two looks at the bridge's queue.
const LOOK: Duration = Duration::from_millis(1);

/// `frames off` holds no longer than this: what waits for a frame would wait for ever.
const FRAMES_OFF_MAX: Duration = Duration::from_secs(90);
/// Between two frames of a window that macOS gives none.
const COVERED_FRAME: Duration = Duration::from_millis(33);
/// How long a step waits for every terminal's text.
const TERMINALS_WAIT: Duration = Duration::from_secs(10);

/// How a script has the window (`window back`, `hide`).
#[derive(Clone, Copy)]
struct Seen {
    active: bool,
    hidden: bool,
}

/// What the app keeps for a script.
#[derive(Default)]
pub struct Script {
    pub frames: Rc<Cell<u64>>,
    /// None: no script plays
    seen: Option<Seen>,
    /// `frames off`: the steps draw nothing until then
    frames_off: Option<Instant>,
    /// a step that waits for something of the window's: until when, and the frames its app had shown
    waits: Option<(Instant, u64)>,
    /// an `idle` step that waits: it alone draws the window
    idle: Option<idle::Idle>,
    /// how often Chromium's message loop had run at `web_mark`
    pumps: u64,
    last_id: u64,
    results: HashMap<u64, Value>,
    finished: HashMap<u64, Value>,
}

impl Script {
    /// While a script plays, the window is in front and shown until a step says otherwise, whatever
    /// covers it on this screen: tabs off screen have no terminal to read.
    pub fn set_seen(&self, facts: &mut WindowFacts) {
        if let Some(Seen { active, hidden }) = self.seen {
            (facts.active, facts.hidden) = (active, hidden);
        }
    }

    /// A command's result, or the end of one that was pending; true: it was a script's command.
    pub fn heard(&mut self, id: &str, result: &CommandResult, finished: bool) -> bool {
        let Some(id) = id.strip_prefix(ID_PREFIX).and_then(|id| id.parse().ok()) else { return false };
        let result = serde_json::to_string(result).expect("a result always encodes");
        let result = serde_json::from_str(&result).expect("and it is JSON");
        if finished { &mut self.finished } else { &mut self.results }.insert(id, result);
        true
    }
}

/// Plays the script the environment names, if it names one.
pub fn start(env: &Env, window: AnyWindowHandle, app: WeakEntity<DeckhandApp>, links: Links, cx: &mut App) {
    let Some(driver) = Driver::from_env(env) else { return };
    deckhand_kit::show_scripts();
    deckhand_shell::observe_named_elements();
    // (the core's own when the scene names none)
    let data_dir = deckhand_core_client::paths::data_dir(env).map(|dir| dir.display().to_string()).unwrap_or_default();
    if let Some(app) = app.upgrade() {
        Desk { cx, window, app, queue: links.borrow().clone(), data_dir: data_dir.clone() }.see(|seen| *seen = Seen { active: true, hidden: false });
    }
    // (a small screen cuts a window down as it opens, as that of GitHub's Macs does: scenes are written for this size)
    let _ = window.update(cx, |_, window, _| window.resize(size(px(WINDOW_SIZE.0), px(WINDOW_SIZE.1)))); // kit-lint-allow: no-raw-size (the window's own size)
    let lag = env.hook(Hook::GpuLag).parse().unwrap_or(0);
    deckhand_surfaces::testing::test_track(true, lag);
    draw_covered(window, app.clone(), cx);
    autotest::spawn(driver, cx, move |driver, cx| {
        let queue = links.borrow().clone();
        let next = tick(driver, window, &app, &queue, &data_dir, cx);
        if let Next::Quit { status, .. } = next {
            queue.close();
            cx.shutdown(); // (GPUI's own quit has no exit status)
            #[cfg(target_os = "macos")]
            crate::os::drop_the_clipboard(); // (after that: a secret is taken off it as the app ends)
            std::process::exit(status);
        }
        next
    })
    .detach();
}

/// macOS gives a window that something covers no frames, and what is not drawn is not there: a new
/// tab would never get the keyboard. While a script plays such a window is drawn here, but for what the
/// script itself hid.
fn draw_covered(window: AnyWindowHandle, app: WeakEntity<DeckhandApp>, cx: &App) {
    cx.spawn(async move |cx| {
        loop {
            cx.background_executor().timer(COVERED_FRAME).await;
            let drawn = window.update(cx, |_, window, cx| {
                let hidden = app.upgrade().is_none_or(|app| {
                    let script = &app.read(cx).script;
                    script.frames_off.is_some() || script.idle.is_some() || script.seen.is_some_and(|seen| seen.hidden)
                });
                if !hidden && !window.is_visible() {
                    window.draw(cx).clear(cx);
                }
            });
            if drawn.is_err() {
                return; // it closed
            }
        }
    })
    .detach();
}

/// One turn of the script. A quit that takes the core along is done with the core when it returns.
pub fn tick(driver: &mut Driver, window: AnyWindowHandle, app: &WeakEntity<DeckhandApp>, queue: &Arc<BridgeQueue>, data_dir: &str, cx: &mut App) -> Next {
    let Some(app) = app.upgrade() else { return Next::End }; // the window closed
    if app.read(cx).is_starting() {
        return Next::Frame;
    }
    let mut host = Desk { cx, window, app, queue: queue.clone(), data_dir: data_dir.into() };
    let next = driver.tick(&mut host);
    if let Next::Quit { keep_core: false, .. } = next {
        host.quit_core();
    }
    next
}

struct Desk<'a> {
    cx: &'a mut App,
    window: AnyWindowHandle,
    app: Entity<DeckhandApp>,
    queue: Arc<BridgeQueue>,
    data_dir: String,
}

impl Desk<'_> {
    fn in_window<T>(&mut self, f: impl FnOnce(&mut Window, &mut App) -> T) -> Option<T> {
        self.window.update(self.cx, |_, window, cx| f(window, cx)).ok()
    }

    /// ...once it is drawn as things are now: macOS gives a window that is covered no frames. While
    /// `frames off` holds it stays as it was last drawn.
    fn in_drawn<T>(&mut self, f: impl FnOnce(&mut Window) -> T) -> Option<T> {
        let off = self.app.read(self.cx).script.frames_off;
        if off.is_some_and(|until| self.now() >= until) {
            self.app.update(self.cx, |app, _| app.script.frames_off = None);
            self.log(&format!("TIMEOUT: frames off for {FRAMES_OFF_MAX:?}, and the script did not move on"));
        }
        let drawn = self.app.read(self.cx).script.frames_off.is_none();
        self.in_window(|window, cx| {
            if drawn {
                window.refresh();
                window.draw(cx).clear(cx);
            }
            f(window)
        })
    }

    /// Changes how the script has the window, and tells the app as macOS would.
    fn see(&mut self, change: impl FnOnce(&mut Seen)) {
        let app = self.app.clone();
        self.in_window(|window, cx| {
            app.update(cx, |app, cx| {
                change(app.script.seen.get_or_insert(Seen { active: true, hidden: false }));
                app.window_changed(window, cx);
            })
        });
    }

    /// Again next frame until it is Ok, for `most` at most from the step's first look.
    fn wait(&mut self, most: Duration, look: Result<(), String>) -> HostStep {
        let now = self.now();
        self.app.update(self.cx, |app, _| {
            let (until, _) = *app.script.waits.get_or_insert((now + most, 0));
            if look.is_err() && now < until {
                return HostStep::Again;
            }
            app.script.waits = None;
            look.map_or_else(|why| HostStep::Failed(format!("TIMEOUT: {why}")), |()| HostStep::Done)
        })
    }

    /// Logs a number for every terminal's text, scrollback, colours and modes, the same for two copies of one. Those
    /// off screen are the core's as they are now.
    fn screen_hashes(&mut self) -> HostStep {
        let Some(surfaces) = self.app.read(self.cx).surfaces.clone() else { return HostStep::Failed("no terminals here".into()) };
        self.request_frame(); // the ones on screen are read as they are drawn
        let hashes = self.in_window(|window, cx| {
            let tabs = surfaces.read(cx).terminal_tabs();
            let hash = |tab| {
                let (terminal, on_screen) = surfaces.update(cx, |s, cx| s.watch_terminal(tab, window, cx));
                terminal.update(cx, |t, cx| {
                    // off screen it reads on when a frame comes: an empty one
                    for _ in 0..500 {
                        if on_screen || !t.stream().has_work() || !t.on_frame(&Frame { channel: t.channel(), kind: Kind::Data as u8, payload: &[] }, cx) {
                            break;
                        }
                    }
                    if t.state() != StreamState::Live || t.stream().has_work() {
                        return Err(format!("tab {tab}'s terminal is {:?}, not all of it read", t.state()));
                    }
                    let text = t.terminal().and_then(|t| Some((t.cols(), t.rows(), t.vt_replay().ok()?))).ok_or("a terminal without text")?;
                    let mut hash = DefaultHasher::new();
                    text.hash(&mut hash);
                    Ok(format!("screen_hash {tab} view {:x}", hash.finish()))
                })
            };
            tabs.into_iter().map(hash).collect::<Result<Vec<_>, _>>()
        });
        match hashes.unwrap_or_else(|| Err("the window closed".into())) {
            Ok(lines) => {
                lines.iter().for_each(|line| self.log(line));
                self.wait(TERMINALS_WAIT, Ok(()))
            }
            Err(why) => self.wait(TERMINALS_WAIT, Err(why)),
        }
    }

    /// `app_waitframe [N] [MS]`, `app_waitstatus STATUS [MS]`, `assert_app_pixel X Y RRGGBB`, `app_click X Y`,
    /// `app_waitlog TEXT [MS]` (a line of what it printed), `assert_app_log TEXT`, `assert_not_app_log TEXT` of
    /// the app on screen, else the last one opened.
    fn app_step(&mut self, verb: &str, args: &[&str]) -> HostStep {
        let number = |i: usize| args.get(i).and_then(|n| n.parse::<f32>().ok());
        let most = Duration::from_millis(number(1).unwrap_or(5000.) as u64);
        let app = self.app.read(self.cx).surfaces.as_ref().and_then(|s| s.read(self.cx).script_app(self.cx));
        let Some(app) = app else { return self.wait(most, Err(format!("{verb}: no app tab"))) };
        let (status, shown) = (app.read(self.cx).status().name(), app.read(self.cx).surface().map_or(0, |s| s.ring().presented()));
        match (verb, args) {
            ("app_waitframe", _) => {
                let until = self.now() + most;
                let (_, from) = self.app.update(self.cx, |app, _| *app.script.waits.get_or_insert((until, shown)));
                let want = from + number(0).unwrap_or(1.) as u64;
                self.wait(most, if shown >= want { Ok(()) } else { Err(format!("app_waitframe: {shown} frames shown, want {want} ({status})")) })
            }
            ("app_waitstatus", [want, ..]) => self.wait(most, if status == *want { Ok(()) } else { Err(format!("app_waitstatus: got {status}, want {want}")) }),
            ("assert_app_pixel", [_, _, want]) => {
                let (Some(x), Some(y), Ok(want)) = (number(0), number(1), u32::from_str_radix(want, 16)) else { return HostStep::Failed("assert_app_pixel X Y RRGGBB".into()) };
                let pixel = app.read(self.cx).surface().and_then(|slot| {
                    let ring = slot.ring();
                    let (_, _, scale) = ring.size()?;
                    ring.read([(x * scale) as u32, (y * scale) as u32, 1, 1])
                });
                let Some([b, g, r, _]) = pixel.as_deref() else { return HostStep::Failed("assert_app_pixel: nothing is shown there".into()) };
                let [_, wr, wg, wb] = want.to_be_bytes();
                let got = format!("{r:02x}{g:02x}{b:02x}");
                if [(r, wr), (g, wg), (b, wb)].iter().any(|(got, want)| got.abs_diff(*want) > 8) {
                    return HostStep::Failed(format!("assert_app_pixel {}: got {got}", args.join(" ")));
                }
                self.log(&format!("assert ok: pixel {x},{y} = {got}"));
                HostStep::Held
            }
            ("app_click", _) => {
                let place = app.read(self.cx).surface().and_then(|slot| slot.layout());
                let Some((place, (x, y))) = place.zip(number(0).zip(number(1))) else { return HostStep::Missing("app_click: nowhere".into()) };
                let at = place.rect([x * place.scale, y * place.scale, 0., 0.]).origin;
                self.move_to(at, None, Modifiers::default());
                self.press_at(at, MouseButton::Left, Modifiers::default(), 1);
                self.release_at(at, MouseButton::Left, Modifiers::default(), 1);
                HostStep::Done
            }
            ("app_waitlog" | "assert_app_log" | "assert_not_app_log", [.., last]) => {
                let ms = last.parse().ok().filter(|_| verb == "app_waitlog" && args.len() > 1);
                let line = args[..args.len() - usize::from(ms.is_some())].join(" ");
                let has = std::fs::read_to_string(app.read(self.cx).log_path()).is_ok_and(|log| log.lines().any(|one| one.contains(&line)));
                let holds = if has != (verb == "assert_not_app_log") { Ok(()) } else { Err(format!("{verb} {line:?}: it does not hold")) };
                match holds {
                    _ if verb == "app_waitlog" => self.wait(Duration::from_millis(ms.unwrap_or(5000)), holds),
                    Ok(()) => HostStep::Held,
                    Err(why) => HostStep::Failed(why),
                }
            }
            _ => HostStep::Failed(format!("{verb}: it lacks something")),
        }
    }

    /// Hands on what the core sends until `done` has something, or it takes too long.
    fn until<T>(&mut self, mut done: impl FnMut(&mut DeckhandApp) -> Option<T>) -> Option<T> {
        let deadline = Instant::now() + CORE_WAIT;
        loop {
            if let Some(found) = self.app.update(self.cx, |app, _| done(app)) {
                return Some(found);
            }
            match self.queue.try_next() {
                Some(event) => self.app.update(self.cx, |app, cx| app.on_bridge(event, cx)),
                None if self.queue.is_over() || Instant::now() >= deadline => return None,
                None => std::thread::sleep(LOOK),
            }
        }
    }

    /// Sends the message made with its id's text; that id.
    fn send(&mut self, message: impl FnOnce(&str) -> String) -> u64 {
        self.app.update(self.cx, |app, _| {
            app.script.last_id += 1;
            let id = app.script.last_id;
            if !app.link.send(&message(&format!("{ID_PREFIX}{id}"))) {
                app.script.results.insert(id, json!({ "ok": false, "error": "there is no link to the core" }));
            }
            id
        })
    }

    fn result(&mut self, id: u64) -> Value {
        self.until(|app| app.script.results.remove(&id)).unwrap_or_else(|| json!({ "ok": false, "error": "the core did not answer" }))
    }

    /// The core ends as it would in the user's own quit, confirmed; until its link is gone, the last of
    /// it to go.
    fn quit_core(&mut self) {
        let quit = self.submit(ScriptCaller::Ui, &json!({ "type": "quit" }));
        let mut result = self.result(quit);
        if let Some(token) = result["needs_confirmation"]["token"].as_str() {
            let quit = self.submit(ScriptCaller::Ui, &json!({ "type": "quit", "confirm": token }));
            result = self.result(quit);
        }
        if result["ok"] != true {
            return self.log(&format!("the core did not quit: {}", result["error"]));
        }
        self.until(|app| (!app.is_linked()).then_some(()));
    }

    /// The elements laid out at KEYPATH, from the top.
    fn nodes(&mut self, keypath: &str) -> Vec<ElementSnapshot> {
        self.in_drawn(|window| {
            let at = |plain| window.elements().into_iter().filter(|node| at_keypath(node, keypath, plain)).collect::<Vec<_>>();
            // (what a component has in its box is found by the box's id, if nothing has that id itself)
            Some(at(false)).filter(|found| !found.is_empty()).unwrap_or_else(|| at(true))
        })
        .unwrap_or_default()
    }
}

/// `a/b`: the element `b` somewhere in `a`; `row:*`: any whose id starts with that; `a/"Its label"`: the one
/// with that label there.
/// `plain`: by its ids without a component's own ([`is_plain`]).
fn at_keypath(node: &ElementSnapshot, keypath: &str, plain: bool) -> bool {
    let is = |id: &str, want: &str| want.strip_suffix('*').map_or(id == want, |start| id.starts_with(start));
    let mut ids = node.path().iter().rev().map(ToString::to_string).filter(|id| !plain || is_plain(id));
    let (within, own) = match keypath.split_once('"') {
        Some((within, label)) => (within.trim_end_matches('/'), node.label().is_some_and(|own| is(own, label.trim_end_matches('"')))),
        None => {
            let (within, id) = keypath.rsplit_once('/').unwrap_or(("", keypath));
            (within, ids.next().is_some_and(|own| is(&own, id)))
        }
    };
    own && within.rsplit('/').filter(|want| !want.is_empty()).all(|want| ids.any(|id| is(&id, want)))
}

impl ScriptHost for Desk<'_> {
    fn now(&self) -> Instant {
        self.cx.background_executor().now()
    }

    fn frames_drawn(&self) -> u64 {
        self.app.read(self.cx).script.frames.get()
    }

    fn request_frame(&mut self) {
        if self.app.read(self.cx).script.idle.is_none() {
            self.in_drawn(|_| ());
        }
    }

    fn state(&mut self) -> Value {
        let asked = self.submit(ScriptCaller::Script, &json!({ "type": "get_state" }));
        self.result(asked)["data"].take()
    }

    fn view(&mut self, selector: &str) -> Option<String> {
        self.app.read(self.cx).shell().read(self.cx).views().get(selector).map(|view| view.text.clone())
    }

    fn screen_text(&mut self) -> String {
        self.request_frame(); // it is read as it is drawn
        let Some(surfaces) = self.app.read(self.cx).surfaces.clone() else { return String::new() };
        let tab = surfaces.read(self.cx).active_tab();
        if !surfaces.read(self.cx).terminal_tabs().contains(&tab) {
            return String::new();
        }
        let watched = self.in_window(|window, cx| surfaces.update(cx, |s, cx| s.watch_terminal(tab, window, cx)));
        let terminal = watched.as_ref().and_then(|(t, _)| t.read(self.cx).terminal());
        terminal.and_then(|t| t.unwrapped_text().ok()).map(|text| String::from_utf8_lossy(&text).into_owned()).unwrap_or_default()
    }

    fn drawn_texts(&mut self) -> Vec<String> {
        self.in_drawn(|window| {
            let labels = window.elements().into_iter().filter(|e| e.visible()).flat_map(|e| [e.label().map(str::to_owned), e.value().map(str::to_owned)]).flatten();
            test_support::texts(window).iter().filter(|t| t.visible()).map(|t| t.text().to_owned()).chain(labels).collect()
        })
        .unwrap_or_default()
    }

    fn node_texts(&mut self, keypath: &str, nth: usize) -> Option<String> {
        let node = self.nodes(keypath).into_iter().nth(nth)?;
        self.in_window(|window, _| {
            let texts: Vec<_> = test_support::texts(window).iter().filter(|t| t.path().starts_with(node.path())).map(|t| t.text().to_owned()).collect();
            match texts.is_empty() {
                false => texts.join("|"),
                true => window.elements().iter().filter(|e| e.path().starts_with(node.path())).filter_map(|e| e.label()).collect::<Vec<_>>().join("|"),
            }
        })
    }

    fn node_point(&mut self, keypath: &str, nth: usize) -> Result<NodePoint, String> {
        let nodes = self.nodes(keypath);
        let node = nodes.get(nth).ok_or_else(|| format!("{keypath}: {} laid out, not {}", nodes.len(), nth + 1))?;
        if node.visible() { Ok(NodePoint { at: node.bounds().center(), veiled: false }) } else { Err(format!("{keypath}: it is out of sight")) }
    }

    fn has_system_menu(&mut self, at: Point<Pixels>) -> bool {
        // a field's or an editor's, the only ones that are not drawn in the window
        let field = |e: &ElementSnapshot| e.path().last().is_some_and(|id| id.to_string().starts_with("input-"));
        self.in_drawn(|window| window.elements().iter().any(|e| e.visible() && field(e) && e.bounds().contains(&at))).unwrap_or(true)
    }

    fn var(&mut self, name: &str) -> Option<String> {
        (name == "datadir").then(|| self.data_dir.clone())
    }

    fn child_running(&mut self) -> bool {
        let state = self.state();
        let sessions = state["open_sessions"].as_array().into_iter().flatten();
        let shown = self.app.read(self.cx).surfaces.as_ref().map_or(0, |s| s.read(self.cx).active_tab());
        sessions.filter_map(|s| s["tabs"].as_array()).flatten().any(|tab| tab["id"] == shown && tab["status"] == "running")
    }

    fn key(&mut self, keystroke: Keystroke) {
        self.in_window(|window, cx| window.dispatch_keystroke(keystroke, cx));
    }

    fn event(&mut self, event: PlatformInput) {
        self.in_window(|window, cx| window.dispatch_event(event, cx));
    }

    fn paste(&mut self, text: &str) {
        let surfaces = self.app.read(self.cx).surfaces.clone();
        let terminal = surfaces.and_then(|s| s.read(self.cx).terminal(s.read(self.cx).active_tab()).cloned());
        match terminal {
            Some(terminal) => terminal.update(self.cx, |terminal, cx| terminal.paste_text(text, false, cx)),
            None => drop(self.in_window(|window, cx| window.input(text, cx))),
        }
    }

    fn submit(&mut self, caller: ScriptCaller, command: &Value) -> u64 {
        let caller = match caller {
            ScriptCaller::Ui => None,
            ScriptCaller::Script => Some(json!({ "kind": "script" })),
            ScriptCaller::Control => Some(json!({ "kind": "control" })),
            ScriptCaller::Panel(tab) => Some(json!({ "kind": "panel", "tab_id": tab })),
        };
        self.send(|id| {
            let mut message = out::command(id, &command.to_string(), true, "");
            if let Some(caller) = caller {
                message.truncate(message.len() - 1); // its `}`
                message.push_str(&format!(r#","as":{caller}}}"#));
            }
            message
        })
    }

    fn take_result(&mut self, id: u64) -> Option<Value> {
        self.app.update(self.cx, |app, _| app.script.results.remove(&id))
    }

    fn take_finished(&mut self, id: u64) -> Option<Value> {
        self.app.update(self.cx, |app, _| app.script.finished.remove(&id))
    }

    fn capture(&mut self, png: &Path) -> Result<(), String> {
        let image = self.in_drawn(|window| window.render_to_image()).ok_or("the window closed")?;
        image.map_err(|why| format!("{why:#}"))?.save(png).map_err(|why| why.to_string())
    }

    fn step(&mut self, verb: &str, rest: &str) -> HostStep {
        let args: Vec<&str> = rest.split_whitespace().collect();
        match (verb, &args[..]) {
            // `key`: in front, and with the user's keyboard, as far as GPUI knows. Without it no field and no page is
            // told that it has the focus. (macOS never gives it to a window of a script's.)
            ("window", [side @ ("back" | "front" | "key")]) => {
                let (key, was) = (*side == "key", self.in_window(|window, _| window.is_window_active()) == Some(true));
                if key != was && *side != "front" {
                    self.in_window(|window, cx| window.simulate_activation(key, cx));
                }
                self.see(|seen| seen.active = *side != "back");
            }
            ("hide", []) => {
                self.cx.hide();
                self.see(|seen| seen.hidden = true);
            }
            ("unhide", []) => {
                unhide();
                self.see(|seen| seen.hidden = false);
            }
            ("frames", [on @ ("on" | "off")]) => {
                let until = self.now() + FRAMES_OFF_MAX;
                self.app.update(self.cx, |app, _| app.script.frames_off = (*on == "off").then_some(until));
            }
            ("idle", [ms]) if ms.parse::<u64>().is_ok() => return self.idle(Duration::from_millis(ms.parse().expect("just read"))),
            ("screen_hashes", []) => return self.screen_hashes(),
            ("app_waitframe" | "app_waitstatus" | "assert_app_pixel" | "app_click" | "app_waitlog" | "assert_app_log" | "assert_not_app_log", _) => return self.app_step(verb, &args),
            ("menu", [id]) => return self.menu(id),
            #[cfg(target_os = "macos")]
            ("dock_quit", []) => {
                if !crate::os::quit_event() {
                    return HostStep::Failed("dock_quit: nobody asks about it: macOS would end the app now".into());
                }
            }
            ("toast_clear", []) => drop(self.in_window(gpui_kit::component::WindowExt::clear_notifications)),
            ("tree_dump", [name]) => return self.tree_dump(name),
            _ => {
                let mut done = self.pane_step(verb, rest);
                for more in [Self::web_step, Self::core_step] {
                    if let HostStep::Unknown = done {
                        done = more(self, verb, rest);
                    }
                }
                return done;
            }
        }
        HostStep::Done
    }

    fn check(&mut self, verb: &str, rest: &str) -> Option<Result<String, String>> {
        let args: Vec<&str> = rest.split_whitespace().collect();
        Some(match (verb, &args[..]) {
            ("assert_menu", [id, want @ ("enabled" | "disabled" | "checked" | "unchecked")]) => self.menu_item(id).and_then(|(_, enabled, checked)| {
                let holds = match *want {
                    "enabled" => enabled,
                    "disabled" => !enabled,
                    "checked" => checked,
                    _ => !checked,
                };
                if holds { Ok(format!("{id} {want}")) } else { Err(format!("{id} is not {want}")) }
            }),
            ("assert_focused", [path]) => self.focused(path),
            _ => return self.pane_check(verb, rest).or_else(|| self.mark_check(verb, rest)).or_else(|| self.web_check(verb, rest)),
        })
    }
}

/// The menu bar, the keyboard's place and the tree of elements, for the scenes that need them.
impl Desk<'_> {
    /// The item `id` as macOS would show it now: what it runs, enabled, checked.
    fn menu_item(&mut self, id: &str) -> Result<(Box<dyn gpui_kit::Action>, bool, bool), String> {
        self.in_drawn(|_| ());
        let (action, enabled, checked) = crate::menubar::item(self.cx, id).ok_or_else(|| format!("no menu has {id}"))?;
        // (macOS asks the window about each item as its menu opens)
        let taken = self.in_window(|window, cx| window.is_action_available(&*action, cx)).unwrap_or_default();
        Ok((action, enabled && taken, checked))
    }

    /// `menu ID`: a click on that item.
    fn menu(&mut self, id: &str) -> HostStep {
        match self.menu_item(id) {
            Err(why) => HostStep::Failed(format!("menu: {why}")),
            Ok((_, false, _)) => HostStep::Missing(format!("{id}: it is disabled")),
            Ok((action, ..)) => {
                self.in_window(|window, cx| window.dispatch_action(action, cx));
                HostStep::Done
            }
        }
    }

    /// `assert_focused KEYPATH`: the element there has the keyboard; `-`: none that can be named has it.
    fn focused(&mut self, keypath: &str) -> Result<String, String> {
        let focused = self.in_drawn(|window| window.elements().into_iter().filter(|e| e.try_focused() == Ok(Some(true))).collect::<Vec<_>>()).unwrap_or_default();
        let at: Vec<_> = focused.iter().map(path_of).collect();
        let holds = if keypath == "-" { focused.is_empty() } else { focused.iter().any(|e| at_keypath(e, keypath, false) || at_keypath(e, keypath, true)) };
        if holds { Ok(format!("focused {at:?}")) } else { Err(format!("the keyboard is at {at:?}, not {keypath}")) }
    }

    /// `tree_dump NAME`: what can be named, and then what can be read, in the window now to `build/NAME.txt`,
    /// to write a scene by.
    fn tree_dump(&mut self, name: &str) -> HostStep {
        let lines = self.in_drawn(|window| {
            let named = window.elements().into_iter().filter(ElementSnapshot::visible);
            let named = named.map(|e| format!("{} {:?} {:?}", path_of(&e), e.label().unwrap_or_default(), e.value().unwrap_or_default()));
            let read = test_support::texts(window).into_iter().filter(|t| t.visible()).map(|t| format!("| {}", t.text()));
            named.chain(read).collect::<Vec<_>>().join("\n")
        });
        let path = Path::new("build").join(format!("{name}.txt"));
        let written = path.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| std::fs::write(&path, lines.unwrap_or_default()));
        written.map_or_else(|e| HostStep::Failed(format!("{}: {e}", path.display())), |()| HostStep::Done)
    }
}

/// Not an id that only says what kind of view or component something is in.
fn is_plain(id: &str) -> bool {
    !id.contains("::") && !id.starts_with("view-") && !id.starts_with("gpui-shell-") && !["window-backdrop", "root"].contains(&id)
}

/// Its key path, by the ids a scene would name.
fn path_of(node: &ElementSnapshot) -> String {
    node.path().iter().map(ToString::to_string).filter(|id| is_plain(id)).collect::<Vec<_>>().join("/")
}

impl Desk<'_> {
    /// The core's own test steps.
    fn core_step(&mut self, verb: &str, rest: &str) -> HostStep {
        if !matches!(verb, "jobs_clock" | "detach_window" | "attach_window") {
            return HostStep::Unknown;
        }
        let line = format!("{verb} {rest}");
        let asked = self.send(|id| json!({ "v": PROTOCOL_VERSION, "type": "script.core", "id": id, "line": line.trim() }).to_string());
        let result = self.result(asked);
        if result["ok"] == true { HostStep::Done } else { HostStep::Failed(format!("{line}, in the core: {}", result["error"])) }
    }
}

/// Shows the hidden app again, and leaves the keyboard where it is ([`App::activate`] would not).
fn unhide() {
    #[cfg(target_os = "macos")]
    {
        use std::ffi::{CStr, c_char, c_void};
        #[link(name = "objc")]
        unsafe extern "C" {
            fn objc_getClass(name: *const c_char) -> *mut c_void;
            fn sel_registerName(name: *const c_char) -> *mut c_void;
            fn objc_msgSend();
        }
        // SAFETY: on the main thread, as every step; both methods take nothing, and return the shared
        // application and nothing.
        unsafe {
            let send: extern "C" fn(*mut c_void, *mut c_void) -> *mut c_void = std::mem::transmute(objc_msgSend as *const ());
            let name = |name: &CStr| sel_registerName(name.as_ptr());
            let app = send(objc_getClass(c"NSApplication".as_ptr()), name(c"sharedApplication"));
            send(app, name(c"unhideWithoutActivation"));
        }
    }
}
