//! The real window under a scene script (`DECKHAND_SCRIPT`, [`crate::autotest`]). Test builds only.
//!
//! A step reads what the core knows by then, so the messages it waits for are handed on here, in the
//! order they came ([`BridgeQueue::try_next`]), and not by the bridge's own task.

use std::cell::Cell;
use std::collections::HashMap;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use deckhand_core_client::env::{Env, Hook};
use deckhand_wire::msg::{PROTOCOL_VERSION, out};
use deckhand_wire::result::CommandResult;
use gpui_kit::base::test_support::{self, ElementSnapshot};
use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{AnyWindowHandle, App, Entity, Keystroke, PlatformInput, WeakEntity, Window};
use serde_json::{Value, json};

use crate::app::{BridgeQueue, DeckhandApp};
use crate::autotest::{self, Driver, HostStep, Next, NodePoint, ScriptCaller, ScriptHost};

const ID_PREFIX: &str = "autotest:";
/// How long a step waits for the core's answer (SCRIPT_CORE_WAIT, src/autotest.odin).
const CORE_WAIT: Duration = Duration::from_secs(20);
/// Between two looks at the bridge's queue.
const LOOK: Duration = Duration::from_millis(1);

/// What the app keeps for a script.
#[derive(Default)]
pub struct Script {
    pub frames: Rc<Cell<u64>>,
    last_id: u64,
    results: HashMap<u64, Value>,
    finished: HashMap<u64, Value>,
}

impl Script {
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
pub fn start(env: &Env, window: AnyWindowHandle, app: WeakEntity<DeckhandApp>, queue: Arc<BridgeQueue>, cx: &mut App) {
    let Some(driver) = Driver::from_env(env) else { return };
    let data_dir = env.hook(Hook::DataDir);
    autotest::spawn(driver, cx, move |driver, cx| {
        let next = tick(driver, window, &app, &queue, &data_dir, cx);
        if let Next::Quit { status, .. } = next {
            queue.close();
            cx.shutdown(); // (GPUI's own quit has no exit status)
            std::process::exit(status);
        }
        next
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

    /// ...once it is drawn as things are now: macOS gives a window that is covered no frames.
    fn in_drawn<T>(&mut self, f: impl FnOnce(&mut Window) -> T) -> Option<T> {
        self.in_window(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
            f(window)
        })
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
                None if Instant::now() >= deadline => return None,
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

    /// The core ends as it would in the user's own quit, confirmed; until its link is gone.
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
        self.in_drawn(|window| window.elements().into_iter().filter(|node| at_keypath(node, keypath)).collect()).unwrap_or_default()
    }
}

/// `a/b`: the element `b` somewhere in `a`; `row:*`: any whose id starts with that.
fn at_keypath(node: &ElementSnapshot, keypath: &str) -> bool {
    let is = |id: &str, want: &str| want.strip_suffix('*').map_or(id == want, |start| id.starts_with(start));
    let mut ids = node.path().iter().rev().map(ToString::to_string);
    let mut wants = keypath.rsplit('/');
    ids.next().zip(wants.next()).is_some_and(|(id, want)| is(&id, want)) && wants.all(|want| ids.any(|id| is(&id, want)))
}

impl ScriptHost for Desk<'_> {
    fn now(&self) -> Instant {
        self.cx.background_executor().now()
    }

    fn frames_drawn(&self) -> u64 {
        self.app.read(self.cx).script.frames.get()
    }

    fn request_frame(&mut self) {
        self.in_drawn(|_| ());
    }

    fn state(&mut self) -> Value {
        let asked = self.submit(ScriptCaller::Script, &json!({ "type": "get_state" }));
        self.result(asked)["data"].take()
    }

    fn screen_text(&mut self) -> String {
        let app = self.app.read(self.cx);
        let surfaces = app.surfaces.as_ref().map(|s| s.read(self.cx));
        let terminal = surfaces.and_then(|s| s.terminal(s.active_tab())).and_then(|t| t.read(self.cx).terminal());
        terminal.and_then(|t| t.plain_text().ok()).map(|text| String::from_utf8_lossy(&text).into_owned()).unwrap_or_default()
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
        // the core's own test steps
        if !matches!(verb, "jobs_clock" | "detach_window" | "attach_window") {
            return HostStep::Unknown;
        }
        let line = format!("{verb} {rest}");
        let asked = self.send(|id| json!({ "v": PROTOCOL_VERSION, "type": "script.core", "id": id, "line": line.trim() }).to_string());
        let result = self.result(asked);
        if result["ok"] == true { HostStep::Done } else { HostStep::Failed(format!("{line}, in the core: {}", result["error"])) }
    }
}
