//! The tabs against a core and an engine that only write down what they are told: what goes out on
//! the wire, and what reaches the page.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use deckhand_wire::CoreMsg;
use gpui_kit::{AppContext as _, Entity, HeadlessAppContext, Keystroke, Modifiers, NoopTextSystem};
use serde_json::{Value, json};

use crate::engine::{BrowserId, Engine, NO_BROWSER, NoEngine, Report, StartOptions};
use crate::page::{NOT_BUILT_IN, NOT_STARTED, WAITS};
use crate::tabs::{BrowserLink, BrowserTabs, BrowserTabsEvent, BrowserTabsOptions};
use crate::{CommentRecord, SessionRecord, TabRecord};

/// What the page says to a question of `browser_act.js`, by its "op".
type Answers = Box<dyn Fn(&str) -> Value>;

struct Fake {
    say: async_channel::Sender<(BrowserId, Report)>,
    log: RefCell<Vec<String>>,
    /// slot: generation
    open: RefCell<BTreeMap<i32, u32>>,
    generation: Cell<u32>,
    room: usize,
    starts: bool,
    paints: Cell<bool>,
    zoom: Cell<f64>,
    devtools: Cell<bool>,
    answers: RefCell<Option<Answers>>,
}

impl Fake {
    fn note(&self, what: String) {
        self.log.borrow_mut().push(what);
    }

    fn live(&self, id: BrowserId) -> bool {
        self.open.borrow().get(&id.slot) == Some(&id.generation)
    }

    fn give(&self, url: &str) -> Option<BrowserId> {
        let mut open = self.open.borrow_mut();
        let slot = (1..=self.room as i32).find(|s| !open.contains_key(s))?;
        self.generation.set(self.generation.get() + 1);
        let id = BrowserId { slot, generation: self.generation.get() };
        open.insert(slot, id.generation);
        self.note(format!("open {} {url}", id.slot));
        Some(id)
    }

    fn reply(&self, id: BrowserId, call: i32, json: Value) {
        self.say.try_send((id, Report::Devtools { call, ok: true, method: String::new(), json: json.to_string() })).unwrap();
    }
}

impl Engine for Fake {
    fn paints(&self) -> bool {
        self.paints.get()
    }
    fn start(&self, _: &StartOptions) -> Result<(), String> {
        self.note("start".into());
        if self.starts { Ok(()) } else { Err("no framework".into()) }
    }
    fn free(&self, _: bool) -> usize {
        self.room - self.open.borrow().len()
    }
    fn open(&self, url: &str, _: (i32, i32), _: f32, _: u64) -> Option<BrowserId> {
        self.give(url)
    }
    fn ready(&self, id: BrowserId) -> bool {
        self.live(id)
    }
    fn close(&self, id: BrowserId) {
        assert!(self.live(id), "closed twice, or another's: {id:?}");
        self.open.borrow_mut().remove(&id.slot);
        self.note(format!("close {}", id.slot));
    }
    fn resize(&self, _: BrowserId, size: (i32, i32), scale: f32) {
        self.note(format!("resize {size:?} {scale}"));
    }
    fn set_hidden(&self, _: BrowserId, hidden: bool) {
        self.note(format!("hidden {hidden}"));
    }
    fn focus(&self, _: BrowserId, focused: bool) {
        self.note(format!("focus {focused}"));
    }
    fn invalidate(&self, _: BrowserId) {}
    fn navigate(&self, _: BrowserId, url: &str) {
        self.note(format!("navigate {url}"));
    }
    fn history(&self, _: BrowserId, what: i32) {
        self.note(format!("history {what}"));
    }
    fn mouse_move(&self, _: BrowserId, at: (i32, i32), _: i32, leave: bool) {
        self.note(format!("move {at:?} {leave}"));
    }
    fn mouse_click(&self, _: BrowserId, at: (i32, i32), _: i32, button: i32, up: bool, _: i32) {
        self.note(format!("{} {button} {at:?}", if up { "up" } else { "down" }));
    }
    fn wheel(&self, _: BrowserId, _: (i32, i32), _: i32, delta: (i32, i32)) {
        self.note(format!("wheel {delta:?}"));
    }
    fn key(&self, _: BrowserId, kind: i32, code: i32, _: i32, ch: u16) {
        self.note(format!("key {kind} {code} {ch}"));
    }
    fn devtools(&self, id: BrowserId, json: &str) -> bool {
        let v: Value = serde_json::from_str(json).unwrap();
        let (call, method, params) = (v["id"].as_i64().unwrap() as i32, v["method"].as_str().unwrap(), &v["params"]);
        if method.starts_with("Input.") {
            self.note(format!("{method} {}", params["text"].as_str().or(params["type"].as_str()).unwrap_or_default()));
            self.reply(id, call, json!({}));
        } else if method == "Runtime.evaluate" && params["returnByValue"] == true {
            let expression = params["expression"].as_str().unwrap();
            if let Some(answers) = &*self.answers.borrow() {
                let value = answers(expression);
                if !value.is_null() {
                    self.reply(id, call, json!({ "result": { "value": value.to_string() } }));
                }
            }
        }
        true
    }
    fn edit(&self, _: BrowserId, op: i32) {
        self.note(format!("edit {op}"));
    }
    fn dialog_answer(&self, _: BrowserId, ok: bool, text: &str) -> bool {
        self.note(format!("dialog {ok} {text}"));
        true
    }
    fn find(&self, _: BrowserId, text: &str, forward: bool, next: bool) {
        self.note(format!("find {text:?} {forward} {next}"));
    }
    fn zoom(&self, _: BrowserId) -> f64 {
        self.zoom.get()
    }
    fn set_zoom(&self, _: BrowserId, level: f64) {
        self.zoom.set(level);
    }
    fn download_answer(&self, _: BrowserId, download: u32, path: Option<&Path>) -> bool {
        self.note(format!("download {download} {}", path.is_some()));
        true
    }
    fn download_cancel(&self, download: u32) {
        self.note(format!("cancel {download}"));
    }
    fn permission_answer(&self, _: BrowserId, allow: bool) -> bool {
        self.note(format!("permission {allow}"));
        true
    }
    fn devtools_show(&self, _: BrowserId, _: Option<(i32, i32)>) -> bool {
        self.devtools.set(true);
        true
    }
    fn devtools_open(&self, _: BrowserId) -> bool {
        self.devtools.get()
    }
    fn devtools_close(&self, _: BrowserId) {
        self.devtools.set(false);
    }
    fn cancel_file_dialogs(&self, _: BrowserId, cancel: bool) {
        self.note(format!("choosers {}", if cancel { "cancelled" } else { "shown" }));
    }
    fn set_ring(&self, _: u64, _: Option<deckhand_surfaces::SurfaceSlot>) {}
    fn shutdown(&self) {
        self.note("shutdown".into());
    }
}

struct Wire(Rc<RefCell<Vec<Value>>>);

impl BrowserLink for Wire {
    fn send(&self, message: String) {
        self.0.borrow_mut().push(serde_json::from_str(&message).unwrap());
    }
}

pub(crate) struct Desk {
    pub cx: HeadlessAppContext,
    pub tabs: Entity<BrowserTabs>,
    sent: Rc<RefCell<Vec<Value>>>,
    engine: Rc<Fake>,
    say: async_channel::Sender<(BrowserId, Report)>,
    toasts: Rc<RefCell<Vec<String>>>,
    calls: u64,
    dir: tempfile::TempDir,
}

const USER: &str = r#"{"kind":"window"}"#;
const PI: &str = r#"{"kind":"panel","tab_id":50}"#;
const ATLAS: &str = r#"{"kind":"control"}"#;

impl Desk {
    fn new(room: usize) -> Self {
        Self::build(HeadlessAppContext::new(Arc::new(NoopTextSystem::new())), room, true, false)
    }

    /// `off`: with no engine at all.
    pub fn build(mut cx: HeadlessAppContext, room: usize, starts: bool, off: bool) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let (say, reports) = async_channel::unbounded();
        let engine = Rc::new(Fake {
            say: say.clone(),
            log: RefCell::default(),
            open: RefCell::default(),
            generation: Cell::new(0),
            room,
            starts,
            paints: Cell::new(false),
            zoom: Cell::new(0.0),
            devtools: Cell::new(false),
            answers: RefCell::default(),
        });
        let sent = Rc::new(RefCell::default());
        let toasts: Rc<RefCell<Vec<String>>> = Rc::default();
        let options = BrowserTabsOptions { data_dir: dir.path().join("data"), home: dir.path().into(), downloads_dir: dir.path().join("Downloads"), ..Default::default() };
        let (link, used, told) = (Wire(Rc::clone(&sent)), if off { Rc::new(NoEngine) as Rc<dyn Engine> } else { engine.clone() }, Rc::clone(&toasts));
        let tabs = cx.update(|cx| {
            let tabs = cx.new(|cx| BrowserTabs::with_engine(link, options, used, reports, cx));
            cx.subscribe(&tabs, move |_, event, _| {
                if let BrowserTabsEvent::Toast(text) = event {
                    told.borrow_mut().push(text.clone());
                }
            })
            .detach();
            tabs
        });
        Self { cx, tabs, sent, engine, say, toasts, calls: 0, dir }
    }

    fn settle(&mut self) {
        self.cx.run_until_parked();
    }

    pub fn update<R>(&mut self, f: impl FnOnce(&mut BrowserTabs, &mut gpui_kit::Context<BrowserTabs>) -> R) -> R {
        let tabs = self.tabs.clone();
        let r = self.cx.update(|cx| tabs.update(cx, f));
        self.settle();
        r
    }

    fn hear(&mut self, message: Value) -> bool {
        let message = CoreMsg::parse(&message.to_string()).expect("a message the wire reads");
        self.update(|tabs, cx| tabs.message(&message, cx))
    }

    /// One tab_host.call; its answer.
    fn call_new(&mut self, tab_id: u64, caller: &str, request_id: u64, command: Value) -> Value {
        self.calls += 1;
        let id = format!("h{}", self.calls);
        let caller: Value = serde_json::from_str(caller).unwrap();
        assert!(self.hear(json!({ "v": 1, "type": "tab_host.call", "id": id, "request_id": request_id, "tab_id": tab_id, "caller": caller, "command": command })));
        let sent = self.sent.borrow();
        let answers: Vec<&Value> = sent.iter().filter(|m| m["id"] == json!(id)).collect();
        assert_eq!(answers.len(), 1, "one answer to {command}");
        answers[0].clone()
    }

    fn call(&mut self, caller: &str, request_id: u64, command: Value) -> Value {
        self.call_new(0, caller, request_id, command)["result"].clone()
    }

    /// The answer a pending request ended with.
    fn ended(&self, request_id: u64) -> Option<Value> {
        let sent = self.sent.borrow();
        let ends: Vec<&Value> = sent.iter().filter(|m| m["type"] == "finished" && m["request_id"] == request_id).collect();
        assert!(ends.len() <= 1, "a request ends once: {ends:?}");
        ends.first().map(|m| (*m).clone())
    }

    fn say(&mut self, tab_id: u64, report: Report) {
        let id = self.browser(tab_id).expect("a browser");
        self.say.try_send((id, report)).unwrap();
        self.settle();
    }

    fn browser(&mut self, tab_id: u64) -> Option<BrowserId> {
        self.update(|tabs, _| tabs.page(tab_id).and_then(|p| p.browser))
    }

    /// The tab's document is there, and our world in it.
    fn document(&mut self, tab_id: u64, frame: Value) {
        self.say(tab_id, Report::Devtools { call: 0, ok: true, method: "Page.frameNavigated".into(), json: json!({ "frame": frame }).to_string() });
        let hello = json!({ "t": "hello", "url": frame["url"], "title": "T", "sx": 0, "sy": 0, "vw": 800, "vh": 600 }).to_string();
        self.bind(tab_id, 7, &hello);
    }

    fn bind(&mut self, tab_id: u64, world: i64, payload: &str) {
        let json = json!({ "name": "__pdAnnot", "executionContextId": world, "payload": payload }).to_string();
        self.say(tab_id, Report::Devtools { call: 0, ok: true, method: "Runtime.bindingCalled".into(), json });
    }

    fn open(&mut self, tab_id: u64, url: &str) {
        let answer = self.call_new(tab_id, USER, 0, json!({ "browser_open": { "session": 1, "url": url } }));
        assert_eq!((&answer["result"]["ok"], &answer["result"]["created_id"]), (&json!(true), &json!(tab_id)));
    }

    /// Open, loaded and ready for an agent.
    fn page(&mut self, tab_id: u64, url: &str) {
        self.open(tab_id, url);
        self.document(tab_id, json!({ "id": "F", "url": url }));
    }

    fn session(&mut self, tabs: &[(u64, &str)]) {
        let tabs = tabs.iter().map(|(tab_id, url)| TabRecord { tab_id: *tab_id, title: "Kept".into(), url: (*url).into(), opened_by: String::new() }).collect();
        let panes = BTreeMap::from([(50, 1), (9, 2)]);
        let comment = CommentRecord { id: 3, tab_id: 9, source: "browser".into(), what: "area".into(), text: "wide".into(), has_crop: true };
        self.update(|t, cx| t.set_sessions(vec![SessionRecord { id: 1, title: "S".into(), tabs, panes, comments: vec![comment] }], cx));
    }

    pub fn log(&self) -> Vec<String> {
        std::mem::take(&mut self.engine.log.borrow_mut())
    }

    fn facts(&self, tab_id: u64) -> Value {
        let sent = self.sent.borrow();
        sent.iter().rev().find(|m| m["type"] == "window.tab_facts" && m["tab_id"] == tab_id).map_or(Value::Null, |m| m["facts"].clone())
    }

    fn events(&self) -> Vec<Value> {
        self.sent.borrow().iter().filter(|m| m["type"] == "tab_host.event").map(|m| m["command"].clone()).collect()
    }

    /// Nothing is left to wake the window.
    fn assert_idle(&mut self) {
        assert!(!self.update(|tabs, _| tabs.is_armed()), "a timer is left");
    }
}

#[test]
fn a_tab_opens_reports_and_closes() {
    let mut d = Desk::new(8);
    d.assert_idle();
    assert!(d.log().is_empty(), "no engine before the first tab");
    d.open(9, "example.com");
    let log = d.log();
    assert!(log.starts_with(&["start".into(), "open 1 https://example.com".into()]), "{log:?}");
    assert_eq!(d.facts(9)["page"], "open");

    d.say(9, Report::Address("https://example.com/a".into()));
    d.say(9, Report::Title("Example".into()));
    d.say(9, Report::Nav { loading: false, can_back: true, can_forward: false });
    let told = d.events();
    assert_eq!(told.len(), 3);
    assert_eq!(told[0]["browser_update"], json!({ "tab_id": 9, "what": ["url"], "url": "https://example.com/a", "title": "" }));
    assert_eq!((&told[1]["browser_update"]["title"], &told[2]["browser_update"]["can_back"]), (&json!("Example"), &json!(true)));

    assert_eq!(d.call(USER, 0, json!({ "browser_navigate": { "tab_id": 9, "url": "b.org" } }))["ok"], true);
    for name in ["back", "forward", "reload", "stop"] {
        assert_eq!(d.call(USER, 0, json!({ format!("browser_{name}"): { "tab_id": 9 } }))["ok"], true);
    }
    assert_eq!(d.log().iter().filter(|l| l.starts_with("nav") || l.starts_with("hist")).cloned().collect::<Vec<_>>(), ["navigate https://b.org", "history 0", "history 1", "history 2", "history 3"]);
    assert_eq!(d.call(USER, 0, json!({ "browser_navigate": { "tab_id": 9, "url": "javascript:alert(1)" } }))["ok"], false);
    assert_eq!(d.call(USER, 0, json!({ "browser_reload": { "tab_id": 77 } }))["error"], "no such tab");

    d.update(|t, cx| t.close(9, cx));
    assert_eq!(d.log().last().unwrap(), "close 1");
    assert_eq!(d.facts(9), Value::Null, "the core forgets its facts");
    d.assert_idle();
}

#[test]
fn a_hidden_idle_page_has_no_timer() {
    let mut d = Desk::new(8);
    d.page(9, "https://a.b");
    d.cx.advance_clock(Duration::from_secs(10));
    d.settle();
    d.assert_idle();
    let before = d.sent.borrow().len();
    d.cx.advance_clock(Duration::from_secs(3600));
    d.settle();
    assert_eq!(d.sent.borrow().len(), before);
}

#[test]
fn restored_tabs_load_when_shown_and_close_with_the_record() {
    let mut d = Desk::new(8);
    d.session(&[(9, "https://a.b"), (10, "https://c.d")]);
    assert!(d.log().is_empty(), "nothing loads unseen");
    assert_eq!((d.facts(9)["page"].clone(), d.facts(10)["page"].clone()), (json!("unloaded"), json!("unloaded")));
    // an agent that reads it loads it, unseen
    assert_eq!(d.call(PI, 5, json!({ "browser_read": { "tab_id": 10 } }))["pending"], true);
    assert_eq!(d.log()[..2], ["start", "open 1 https://c.d"]);
    d.session(&[(9, "https://a.b")]);
    assert_eq!(d.ended(5).unwrap()["result"]["data"]["code"], "tab_gone");
    assert!(d.log().contains(&"close 1".into()));
    assert_eq!(d.update(|t, _| t.tab_ids().collect::<Vec<_>>()), [9]);
}

#[test]
fn a_tab_with_no_room_waits_and_opens_when_there_is_some() {
    let mut d = Desk::new(1);
    d.open(9, "https://a.b");
    d.open(10, "https://c.d");
    assert!(d.browser(9).is_some() && d.browser(10).is_none());
    assert_eq!((d.facts(10)["page"].clone(), d.update(|t, _| t.page(10).unwrap().message.clone())), (json!("waiting"), WAITS.into()));
    d.assert_idle();
    d.update(|t, cx| t.close(9, cx));
    assert!(d.browser(10).is_some(), "it took the place");
}

#[test]
fn an_engine_that_does_not_start_is_told_once() {
    let mut d = Desk::build(HeadlessAppContext::new(Arc::new(NoopTextSystem::new())), 8, false, false);
    d.open(9, "https://a.b");
    d.open(10, "https://c.d");
    assert_eq!(d.log(), ["start"]);
    let messages = d.update(|t, _| [9, 10].map(|id| t.page(id).unwrap().message.clone()));
    assert_eq!(messages, [NOT_STARTED, NOT_STARTED]);
    assert_eq!(d.call(ATLAS, 6, json!({ "browser_read": { "tab_id": 9 } }))["pending"], true);
    assert_eq!(d.ended(6).unwrap()["result"]["data"]["code"], "no_page");
}

// ---- without a browser ----

/// Every command there is ends at once with an answer; nothing is left waiting.
#[test]
fn without_an_engine_every_call_is_answered() {
    let mut d = Desk::build(HeadlessAppContext::new(Arc::new(NoopTextSystem::new())), 0, false, true);
    assert!(!d.update(|t, _| t.available()));
    d.session(&[(9, "https://a.b")]);
    d.open(10, "https://user:secret@c.d/x");
    let page = d.update(|t, _| (t.page(9).unwrap().message.clone(), t.page(10).unwrap().message.clone(), t.page(10).unwrap().shown_address()));
    assert_eq!(page, (NOT_BUILT_IN.into(), NOT_BUILT_IN.into(), "https://c.d/x".into()));

    let target = json!({ "selector": "a" });
    let calls = [
        ("read", json!({})),
        ("screenshot", json!({})),
        ("page_wait", json!({ "what": "load" })),
        ("click", json!({ "target": target, "button": "left" })),
        ("hover", json!({ "target": target })),
        ("scroll", json!({ "dy": 10.0 })),
        ("type", json!({ "text": "x" })),
        ("press", json!({ "keys": "Enter" })),
        ("select", json!({ "selector": "a", "label": "x", "has_label": true })),
    ];
    for (i, (name, mut fields)) in calls.into_iter().enumerate() {
        let request = 100 + i as u64;
        fields["tab_id"] = json!(9);
        let answer = d.call(ATLAS, request, json!({ format!("browser_{name}"): fields }));
        let end = if answer["pending"] == true { d.ended(request).unwrap_or_else(|| panic!("{name} hangs"))["result"].clone() } else { answer };
        assert_eq!((&end["ok"], &end["data"]["code"]), (&json!(false), &json!("no_page")), "{name}: {end}");
        assert!(end["error"].as_str().unwrap().contains(NOT_BUILT_IN), "{name}: {end}");
    }
    for (name, fields) in [("back", json!({})), ("reload", json!({})), ("zoom", json!({ "step": "in" })), ("find", json!({ "text": "x" })), ("devtools", json!({})), ("edit", json!({ "op": "copy" }))]
    {
        let mut fields = fields;
        fields["tab_id"] = json!(9);
        let end = d.call(USER, 0, json!({ format!("browser_{name}"): fields }));
        assert_eq!((&end["ok"], &end["error"]), (&json!(false), &json!("the page is not loaded")), "{name}");
    }
    // the tab still keeps an address, and lists
    assert_eq!(d.call(USER, 0, json!({ "browser_navigate": { "tab_id": 9, "url": "e.org" } }))["ok"], true);
    assert_eq!(d.update(|t, _| t.page(9).unwrap().message.clone()), NOT_BUILT_IN);
    assert_eq!(d.call(ATLAS, 0, json!({ "browser_tabs": {} }))["data"]["tabs"][0]["page"], "closed");
    d.cx.advance_clock(Duration::from_secs(10)); // (the agent strip goes)
    d.settle();
    d.assert_idle();
}

#[test]
fn an_unreadable_call_is_answered_and_another_surfaces_is_left() {
    let mut d = Desk::new(8);
    let answer = d.call(ATLAS, 0, json!({ "browser_dance": { "tab_id": 1 } }));
    assert!(answer["error"].as_str().unwrap().contains("unknown command"), "{answer}");
    let answer = d.call(ATLAS, 0, json!({ "browser_type": { "tab_id": 1, "text": 7 } }));
    assert!(answer["error"].as_str().unwrap().contains("wrong type"), "{answer}");
    let call = |command: Value| json!({ "v": 1, "type": "tab_host.call", "id": "h", "request_id": 0, "tab_id": 0, "caller": {}, "command": command });
    assert!(!d.hear(call(json!({ "app_open": {} }))));
    assert!(!d.hear(call(json!({ "request_cancel": { "request_id": 12 } }))));
}

// ---- agents ----

#[test]
fn a_read_is_private_and_asked_again_in_a_new_document() {
    let mut d = Desk::new(8);
    d.page(9, "https://a.b");
    assert_eq!(d.call(ATLAS, 5, json!({ "browser_read": { "tab_id": 9 } }))["pending"], true);
    assert!(d.ended(5).is_none(), "the page does not answer");
    // its document goes with the question: the next one is asked
    *d.engine.answers.borrow_mut() = Some(Box::new(|_| json!({ "text": "hi", "url": "https://a.b/?token=hunter2" })));
    d.document(9, json!({ "id": "F", "url": "https://a.b/2" }));
    d.bind(9, 8, r#"{"t":"hello","url":"https://a.b/2"}"#);
    d.cx.advance_clock(Duration::from_secs(1));
    d.settle();
    let end = d.ended(5).expect("read");
    assert_eq!((&end["private"], &end["result"]["ok"]), (&json!(true), &json!(true)), "{end}");
    let data = end["result"].to_string();
    assert!(data.contains("hi") && !data.contains("hunter2"), "{data}");
}

#[test]
fn a_waiting_request_ends_once_by_its_cancel_or_its_deadline() {
    let mut d = Desk::new(8);
    d.page(9, "https://a.b");
    d.call(PI, 5, json!({ "browser_page_wait": { "tab_id": 9, "what": "text", "value": "x", "timeout_ms": 900 } }));
    d.call(PI, 6, json!({ "browser_page_wait": { "tab_id": 9, "what": "text", "value": "y", "timeout_ms": 900 } }));
    assert_eq!(d.facts(9)["browser"]["agent"]["busy"], true);
    assert_eq!(d.call(ATLAS, 0, json!({ "request_cancel": { "request_id": 5, "closed": true } }))["ok"], true);
    assert_eq!(d.ended(5).unwrap()["result"]["data"]["code"], "cancelled");
    assert!(d.ended(6).is_none());
    d.cx.advance_clock(Duration::from_secs(1));
    d.settle();
    assert_eq!(d.ended(6).unwrap()["result"]["data"]["code"], "timeout");
    assert_eq!(d.facts(9)["browser"]["agent"]["busy"], false);
}

fn act_answers(kind: &'static str) -> Answers {
    Box::new(move |expression| match expression {
        e if e.contains(r#""op":"target""#) => json!({ "x": 10, "y": 20, "hit": { "role": "textbox", "name": "Name" }, "sensitive": kind == "sensitive" }),
        e if e.contains(r#""op":"check""#) => json!({ "kind": kind, "plain": true }),
        _ => Value::Null,
    })
}

#[test]
fn an_agent_types_into_a_field_and_never_into_a_password() {
    let mut d = Desk::new(8);
    d.page(9, "https://a.b");
    *d.engine.answers.borrow_mut() = Some(act_answers("text"));
    let typed = json!({ "browser_type": { "tab_id": 9, "selector": "input", "text": "hello" } });
    assert_eq!(d.call(ATLAS, 5, typed.clone())["pending"], true);
    d.cx.advance_clock(Duration::from_secs(1));
    d.settle();
    let end = d.ended(5).expect("typed");
    assert_eq!((&end["result"]["ok"], end["result"]["data"]["chars"].as_u64()), (&json!(true), Some(5)), "{end}");
    assert!(d.log().contains(&"Input.insertText hello".into()));

    *d.engine.answers.borrow_mut() = Some(act_answers("sensitive"));
    d.call(ATLAS, 6, typed);
    assert_eq!(d.ended(6).unwrap()["result"]["data"]["code"], "sensitive_field");
    assert!(!d.log().iter().any(|l| l.starts_with("Input.")), "nothing was typed");
}

#[test]
fn an_action_ends_when_the_page_changes_under_it() {
    let mut d = Desk::new(8);
    d.page(9, "https://a.b");
    *d.engine.answers.borrow_mut() = Some(act_answers("text"));
    d.call(ATLAS, 5, json!({ "browser_press": { "tab_id": 9, "keys": "a b" } }));
    assert!(d.log().iter().any(|l| l.starts_with("Input.dispatchKeyEvent")), "the first chord went");
    d.document(9, json!({ "id": "F", "url": "https://bank.example" }));
    d.cx.advance_clock(Duration::from_secs(1));
    d.settle();
    let end = d.ended(5).unwrap()["result"].clone();
    assert_eq!(end["data"]["code"], "page_changed");
    assert!(end["error"].as_str().unwrap().contains("1 of 2 chords"), "{end}");
    assert!(!d.log().iter().any(|l| l.starts_with("Input.")), "the second did not");
}

#[test]
fn the_users_own_click_takes_the_tab_over() {
    let mut d = Desk::new(8);
    d.session(&[(9, "https://a.b")]);
    d.show(9);
    d.document(9, json!({ "id": "F", "url": "https://a.b" }));
    assert_eq!(d.call(PI, 5, json!({ "browser_hover": { "tab_id": 9, "target": { "selector": "a" } } }))["pending"], true);
    d.with(9, |p, step| p.mouse_down(0, 1, Modifiers::default(), step));
    assert_eq!(d.ended(5).unwrap()["result"]["data"]["code"], "user_has_control");
    assert_eq!(d.facts(9)["browser"]["agent"]["user"], true);
    let refused = d.call(PI, 6, json!({ "browser_read": { "tab_id": 9 } }));
    assert_eq!(refused["data"]["code"], "user_has_control");
    assert_eq!(d.call(USER, 0, json!({ "browser_agent_take_over": { "tab_id": 9, "on": false } }))["ok"], true);
    assert_eq!(d.call(PI, 7, json!({ "browser_read": { "tab_id": 9 } }))["pending"], true);
    assert_eq!(d.call(USER, 0, json!({ "browser_agent_stop": { "tab_id": 9 } }))["ok"], true);
    assert_eq!(d.ended(7).unwrap()["result"]["data"]["code"], "stopped");
}

#[test]
fn an_upload_waits_for_the_user_and_checks_its_files_again() {
    let mut d = Desk::new(8);
    d.page(9, "https://a.b");
    let file = d.dir.path().canonicalize().unwrap().join("a.txt");
    std::fs::write(&file, "x").unwrap();
    d.update(|t, _| t.places_mut().home = file.parent().unwrap().into());
    *d.engine.answers.borrow_mut() = Some(act_answers("text"));
    let upload = json!({ "browser_upload": { "tab_id": 9, "selector": "input", "paths": [file] } });
    let answer = d.call(ATLAS, 5, upload.clone());
    assert_eq!(answer["pending"], true, "{answer}");
    assert_eq!(d.facts(9)["browser"]["upload_ask"], json!({ "files": ["a.txt"], "who": "Atlas" }));
    assert_eq!(d.call(ATLAS, 6, json!({ "browser_read": { "tab_id": 9 } }))["pending"], true, "reads go on");
    assert_eq!(d.call(ATLAS, 7, json!({ "browser_click": { "tab_id": 9, "target": { "selector": "a" } } }))["data"]["code"], "busy");
    d.call(USER, 0, json!({ "browser_upload_answer": { "tab_id": 9, "allow": false } }));
    assert_eq!(d.ended(5).unwrap()["result"]["data"]["code"], "upload_blocked");
    assert_eq!(d.facts(9)["browser"].get("upload_ask"), None);

    d.call(ATLAS, 8, upload);
    std::fs::remove_file(&file).unwrap();
    d.call(USER, 0, json!({ "browser_upload_answer": { "tab_id": 9, "allow": true } }));
    assert_eq!(d.ended(8).unwrap()["result"]["data"]["code"], "bad_file");
}

#[test]
fn a_lost_core_is_answered_nothing_and_a_new_one_hears_everything() {
    let mut d = Desk::new(8);
    d.page(9, "https://a.b");
    d.call(ATLAS, 5, json!({ "browser_read": { "tab_id": 9 } }));
    d.update(|t, cx| t.link_lost(cx));
    assert!(d.ended(5).is_none(), "its request is unknown to the next core");
    d.sent.borrow_mut().clear();
    d.update(|t, cx| t.link_up(cx));
    assert_eq!(d.facts(9)["page"], "open");
    assert_eq!(d.events().len(), 2, "address and navigation");
    assert!(!d.log().iter().any(|l| l.starts_with("close")), "the page stayed");
}

// ---- popups ----

fn popup(d: &mut Desk, opener: u64, background: bool) -> BrowserId {
    let popup = d.engine.give("https://p.op").unwrap();
    d.say(opener, Report::Popup { popup, channel: 1 << 63 | 1, url: "https://p.op".into(), background });
    popup
}

#[test]
fn a_popup_keeps_its_browser_and_what_it_said_before_its_tab_came() {
    let mut d = Desk::new(8);
    d.session(&[(9, "https://a.b")]);
    d.show(9);
    let id = popup(&mut d, 9, false);
    let asked = d.sent.borrow().iter().rfind(|m| m["type"] == "tab_host.event").unwrap().clone();
    assert_eq!(asked["command"]["browser_popup_open"], json!({ "opener": 9, "url": "https://p.op", "background": false, "pane": 0 }));
    d.say.try_send((id, Report::Title("Early".into()))).unwrap();
    d.settle();
    // the core's record comes before its answer: the tab opens no browser of its own
    d.log();
    d.session(&[(9, "https://a.b"), (10, "https://p.op")]);
    assert!(d.browser(10).is_none() && !d.log().iter().any(|l| l.starts_with("open")));
    assert!(d.hear(json!({ "v": 1, "type": "result", "id": asked["id"], "result": { "ok": true, "created_id": 10 } })));
    assert_eq!(d.browser(10), Some(id));
    assert_eq!(d.update(|t, _| t.page(10).unwrap().title.clone()), "Early");
    d.update(|t, cx| t.close(10, cx));
    assert!(!d.engine.live(id));
}

#[test]
fn a_refused_popup_closes_and_a_blocked_one_is_told() {
    let mut d = Desk::new(8);
    d.open(9, "https://a.b");
    let id = popup(&mut d, 9, true);
    let asked = d.sent.borrow().iter().rfind(|m| m["type"] == "tab_host.event").unwrap()["id"].clone();
    d.hear(json!({ "v": 1, "type": "result", "id": asked, "result": { "ok": false, "error": "no" } }));
    assert!(!d.engine.live(id), "nobody has it");
    let id = popup(&mut d, 9, true);
    d.update(|t, cx| t.link_lost(cx));
    assert!(!d.engine.live(id), "nobody will answer");
    for n in ["1", "2"] {
        d.say(9, Report::PopupBlocked(format!("https://ad.s/{n}")));
    }
    assert_eq!(d.facts(9)["browser"]["popups_blocked"], 2);
    let blocked = |d: &Desk| d.events().iter().filter_map(|e| e["browser_update"]["blocked"].as_str().map(String::from)).collect::<Vec<_>>();
    assert_eq!(blocked(&d), ["https://ad.s/1"], "told once a second at most");
    d.cx.advance_clock(Duration::from_secs(2));
    d.settle();
    assert_eq!(blocked(&d), ["https://ad.s/1", "https://ad.s/2"]);
}

// A popup nobody can be asked about closes at once, and holds no later tab back.
#[test]
fn a_popup_while_disconnected_holds_nothing_back() {
    let mut d = Desk::new(8);
    d.open(9, "https://a.b");
    d.update(|t, cx| t.link_lost(cx));
    let id = popup(&mut d, 9, false);
    assert!(!d.engine.live(id), "nobody can make its tab");
    assert_eq!(d.toasts.borrow().len(), 1, "and the user is told");
    d.update(|t, cx| t.link_up(cx));
    d.open(10, "https://c.d");
    assert!(!d.update(|t, _| t.page(10).unwrap().held_back));
    assert!(d.browser(10).is_some(), "its page loads");

    // one that was asked on a link whose end was not heard of
    let id = popup(&mut d, 9, false);
    d.update(|t, cx| t.link_up(cx));
    assert!(!d.engine.live(id));
    d.open(11, "https://e.f");
    assert!(d.browser(11).is_some());
}

#[test]
fn the_users_comments_are_their_sessions_whatever_is_on_screen() {
    let mut d = Desk::new(8);
    d.session(&[(9, "https://a.b")]);
    let asked = |d: &mut Desk, caller: &str| d.call(caller, 0, json!({ "browser_comments": {} }));
    assert_eq!(asked(&mut d, USER)["error"], "session or tab_id is needed", "no session is on screen");
    // the session's terminal is in front: none of its pages is on screen
    d.update(|t, _| t.set_current_session(1));
    let got = asked(&mut d, USER);
    assert_eq!((&got["ok"], &got["data"]["session"]), (&json!(true), &json!(1)), "{got}");
    assert_eq!(got["data"]["comments"][0]["text"], "wide");
    assert_eq!(asked(&mut d, ATLAS)["error"], "session or tab_id is needed", "an agent names it");
    assert_eq!(asked(&mut d, PI)["data"]["session"], 1, "a pi tab has its own");
}

// ---- the user's input, bars ----

impl Desk {
    fn with(&mut self, tab_id: u64, f: impl FnOnce(&mut crate::page::Page, &mut crate::step::Step)) {
        self.update(|t, cx| {
            t.with(tab_id, cx, f).expect("a page");
            t.turn(cx);
        });
    }

    /// On screen in a pane of 400 by 300, with the keyboard.
    fn show(&mut self, tab_id: u64) {
        self.update(|t, cx| t.set_visible(tab_id, true, cx));
        self.with(tab_id, |p, _| {
            p.layout = Some(deckhand_surfaces::SurfaceLayout { x: 0, y: 0, width: 800, height: 600, scale: 2.0 });
            p.keys_here = true;
        });
        self.with(tab_id, |_, _| ());
    }
}

#[test]
fn a_page_out_of_reach_gets_no_input_and_what_was_held_is_let_go() {
    let mut d = Desk::new(8);
    d.session(&[(9, "https://a.b")]);
    d.show(9);
    let (a, none) = (Keystroke::parse("a").unwrap(), Modifiers::default());
    let press = |d: &mut Desk| {
        d.log();
        let mut taken = false;
        d.with(9, |p, step| {
            p.mouse_down(0, 1, none, step);
            p.wheel((0, 9), none, step);
            taken = p.key_down(&a, step);
        });
        (taken, d.log())
    };
    let (taken, log) = press(&mut d);
    assert!(taken && log.contains(&"down 0 (0, 0)".into()) && log.contains(&"wheel (0, 9)".into()) && log.iter().any(|l| l.starts_with("key 0")), "{log:?}");

    // a dialog of Deckhand's over the pane: the key and the button go up, and no more comes
    d.update(|t, cx| t.set_covered(true, cx));
    let log = d.log();
    assert!(log.contains(&"up 0 (0, 0)".into()) && log.iter().any(|l| l.starts_with("key 2")) && log.contains(&"focus false".into()), "{log:?}");
    let (taken, log) = press(&mut d);
    assert!(!taken && log.is_empty(), "{log:?}");

    d.update(|t, cx| t.set_covered(false, cx));
    assert!(press(&mut d).0);
    d.update(|t, cx| t.set_visible(9, false, cx));
    let log = d.log();
    assert!(log.contains(&"up 0 (0, 0)".into()) && log.contains(&"hidden true".into()), "{log:?}");
    let (taken, log) = press(&mut d);
    assert!(!taken && log.is_empty(), "{log:?}");
}

#[test]
fn bars_ask_and_their_answers_reach_the_page() {
    let mut d = Desk::new(8);
    d.session(&[(9, "https://a.b")]);
    d.show(9);
    d.say(9, Report::Dialog { kind: 2, message: "Name?".into(), default_text: "x".into(), origin: "https://a.b".into() });
    assert_eq!(d.facts(9)["browser"]["dialog"], json!({ "kind": "prompt", "message": "Name?", "origin": "https://a.b" }));
    let now = d.cx.background_executor().now();
    assert!(!d.update(|t, _| t.page(9).unwrap().bars_take_clicks(now)), "a bar that just came takes no click");
    assert!(d.update(|t, _| t.page(9).unwrap().bars_take_clicks(now + Duration::from_secs(1))));
    d.log();
    assert_eq!(d.call(USER, 0, json!({ "browser_dialog": { "tab_id": 9, "ok": true, "text": "me" } }))["ok"], true);
    assert_eq!(d.call(USER, 0, json!({ "browser_dialog": { "tab_id": 9, "ok": true } }))["ok"], false, "it was answered");
    d.say(9, Report::Permission(1, "https://a.b".into()));
    assert_eq!(d.call(USER, 0, json!({ "browser_permission": { "tab_id": 9, "allow": false } }))["ok"], true);
    d.call(USER, 0, json!({ "browser_find": { "tab_id": 9, "text": "x" } }));
    // (a match is selected once all are marked: a request on the heels of the first one is lost, or goes one too far)
    d.say(9, Report::Find { count: 3, active: 0, last: false });
    assert_eq!(d.facts(9)["browser"]["find"], json!({ "text": "x", "matches": 3, "active": 0 }));
    for active in [0, 1] {
        d.say(9, Report::Find { count: 3, active, last: true });
    }
    assert_eq!(d.facts(9)["browser"]["find"], json!({ "text": "x", "matches": 3, "active": 1 }));
    d.call(USER, 0, json!({ "browser_find_close": { "tab_id": 9 } }));
    let log = d.log();
    assert_eq!(log, ["dialog true me", "permission false", "find \"x\" true false", "find \"x\" true true", "find \"\" true false"]);
    d.call(USER, 0, json!({ "browser_zoom": { "tab_id": 9, "step": "in" } }));
    assert!(d.facts(9)["browser"]["zoom"].as_f64().unwrap() > 1.0);
}

#[test]
fn a_download_no_click_asked_for_asks_the_user() {
    let mut d = Desk::new(8);
    d.session(&[(9, "https://a.b")]);
    d.show(9);
    d.say(9, Report::DownloadAsks { id: 4, suggested: "../a.zip".into() });
    let name = d.facts(9)["browser"]["download_ask"]["name"].as_str().unwrap().to_string();
    assert!(name.ends_with("a.zip") && !name.contains('/'), "{name}");
    d.log();
    assert_eq!(d.call(USER, 0, json!({ "browser_download": { "download_id": 4, "op": "allow" } }))["ok"], true);
    assert_eq!(d.log(), ["download 4 true"]);
    let path = PathBuf::from(d.facts(9)["browser"]["downloads"][0]["path"].as_str().unwrap());
    assert_eq!(path.parent(), Some(&*d.dir.path().join("Downloads")));
    d.say.try_send((NO_BROWSER, Report::Download { id: 4, state: 2, received: 5, total: 5, path: String::new(), quarantined: true })).unwrap();
    d.settle();
    assert_eq!(d.facts(9)["browser"]["downloads"][0]["state"], "done");
    // it outlives its tab
    d.update(|t, cx| t.close(9, cx));
    assert!(d.update(|t, _| t.downloads().bar(9).is_some()));
}

#[test]
fn a_picked_element_becomes_a_comment_with_a_marker() {
    let mut d = Desk::new(8);
    d.session(&[(9, "https://a.b")]);
    d.show(9);
    d.document(9, json!({ "id": "F", "url": "https://a.b" }));
    d.with(9, |p, step| {
        p.comment_mode(true, step);
        p.comment_down((30.0, 40.0));
        p.comment_up((30.0, 40.0), step);
    });
    d.bind(9, 7, r#"{"t":"pick","seq":1,"r":[10,20,30,40],"tag":"button","name":"Save","sel":"button"}"#);
    let picked = d.update(|t, _| t.page(9).unwrap().overlay.draft.as_ref().map(|p| p.pick.head()));
    assert_eq!(picked.as_deref(), Some("button \"Save\""));
    d.update(|t, cx| t.add_comment(9, " wrong colour ", cx));
    let sent = d.sent.borrow().iter().rfind(|m| m["id"].as_str().is_some_and(|id| id.starts_with("browser:"))).unwrap().clone();
    let add = &sent["command"]["comment_add"];
    assert_eq!((&add["text"], &add["tab_id"], &add["source"]), (&json!("wrong colour"), &json!(9), &json!("browser")), "{sent}");
    d.hear(json!({ "v": 1, "type": "result", "id": sent["id"], "result": { "ok": true, "created_id": 3 } }));
    let marker = &d.facts(9)["browser"]["markers"][0];
    assert_eq!((&marker["comment_id"], &marker["n"], &marker["where_"]), (&json!(3), &json!(1), &json!("on")), "{marker}");
    // sent to an agent, it is no longer pending
    d.update(|t, cx| t.set_sessions(vec![SessionRecord { id: 1, tabs: vec![TabRecord { tab_id: 9, ..Default::default() }], ..Default::default() }], cx));
    assert_eq!(d.facts(9)["browser"]["markers"], json!([]));
}

#[test]
fn a_failed_command_of_the_users_is_told() {
    let mut d = Desk::new(8);
    d.update(|t, _| t.user_command(json!({ "type": "browser_back", "tab_id": 9 })));
    let id = d.sent.borrow().last().unwrap()["id"].clone();
    assert!(d.hear(json!({ "v": 1, "type": "result", "id": id, "result": { "ok": false, "error": "no such tab" } })));
    assert_eq!(*d.toasts.borrow(), ["no such tab"]);
    assert!(!d.hear(json!({ "v": 1, "type": "result", "id": "doc:1", "result": { "ok": true } })), "another's");
}

// ---- in a window ----

#[cfg(target_os = "macos")]
mod window {
    use std::sync::{Mutex, MutexGuard};
    use std::task::{Context as TaskContext, Poll, Waker};

    use deckhand_surfaces::Acquired;
    use gpui_kit::prelude::*;
    use gpui_kit::{
        AnyWindowHandle, Bounds, KeyUpEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PlatformInput, Point, ScrollDelta, ScrollEvent, Window, WindowBounds, WindowOptions, div,
        point, px, rgb, size,
    };
    use image::RgbaImage;
    use objc2_io_surface::{IOSurfaceLockOptions, IOSurfaceRef};

    use super::*;

    static GPU: Mutex<()> = Mutex::new(());
    const PAGE: [u8; 4] = [0xC0, 0x40, 0x10, 0xFF];
    const MODAL: [u8; 4] = [0x20, 0x90, 0x30, 0xFF];

    /// A pane with a tab in it, and at times something of Deckhand's over its right half.
    struct Pane {
        tabs: Entity<BrowserTabs>,
        modal: bool,
        /// (px; none: the window's)
        width: Option<f32>,
    }

    impl Render for Pane {
        fn render(&mut self, _: &mut Window, cx: &mut gpui_kit::Context<Self>) -> impl IntoElement {
            let view = self.tabs.read(cx).view(9).cloned();
            div()
                .size_full()
                .when_some(self.width, |d, w| d.w(px(w)))
                .relative()
                .children(view)
                .when(self.modal, |d| d.child(div().absolute().top_0().right_0().w(px(300.0)).h_full().occlude().bg(rgb(0x209030))))
        }
    }

    struct Shown {
        d: Desk,
        window: AnyWindowHandle,
        pane: Entity<Pane>,
        seq: u64,
        /// moments at which a password showed ([`Shown::ready`]'s page counts them while it is watched)
        reveals: Rc<Cell<u64>>,
        _gpu: MutexGuard<'static, ()>,
    }

    impl Shown {
        fn new(off: bool) -> Self {
            let gpu = GPU.lock().unwrap_or_else(|e| e.into_inner());
            let mut cx = HeadlessAppContext::with_platform(Arc::new(gpui_platform_apple::AppleTextSystem::new()), Arc::new(gpui_kit::assets::Assets), gpui_kit::platform::current_headless_renderer);
            cx.update(|cx| {
                gpui_kit::init(cx);
                deckhand_kit::init(cx);
            });
            let mut d = Desk::build(cx, 8, true, off);
            d.engine.paints.set(!off);
            d.session(&[(9, "https://a.b/x")]);
            let tabs = d.tabs.clone();
            let opening = d.cx.update(|cx| {
                let bounds = Bounds { origin: Default::default(), size: size(px(900.0), px(400.0)) };
                gpui_kit::open_window(WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), focus: true, show: false, ..Default::default() }, cx, |_, cx| {
                    cx.new(|_| Pane { tabs, modal: false, width: None })
                })
            });
            d.settle();
            let Poll::Ready(opened) = std::pin::pin!(opening).as_mut().poll(&mut TaskContext::from_waker(Waker::noop())) else { panic!("the window did not open") };
            let (window, pane) = opened.expect("open_window");
            d.cx.simulate_window_scale_factor_change(window, 1.0);
            d.cx.update_window(window, |_, window, _| window.activate_window()).unwrap();
            let mut shown = Self { d, window, pane, seq: 0, reveals: Rc::default(), _gpu: gpu };
            shown.d.update(|t, cx| t.set_visible(9, true, cx));
            shown.draw();
            shown.shot(); // (a drawn window has the GPU)
            shown.d.cx.advance_clock(Duration::from_secs(1));
            shown.draw();
            shown
        }

        fn draw(&mut self) {
            for _ in 0..2 {
                self.d.settle();
                self.d.cx.update_window(self.window, |_, window, cx| window.draw(cx).clear(cx)).unwrap();
            }
            self.d.settle();
        }

        fn width(&mut self, width: f32) {
            let pane = self.pane.clone();
            self.d.cx.update(|cx| {
                pane.update(cx, |pane, cx| {
                    pane.width = Some(width);
                    cx.notify();
                })
            });
        }

        fn shot(&mut self) -> RgbaImage {
            self.d.settle();
            self.d.cx.capture_screenshot(self.window).expect("capture_screenshot")
        }

        fn send(&mut self, event: PlatformInput) {
            self.d.cx.update_window(self.window, |_, window, cx| window.dispatch_event(event, cx)).unwrap();
            self.draw();
        }

        fn click(&mut self, position: Point<gpui_kit::Pixels>) {
            let button = MouseButton::Left;
            self.send(PlatformInput::MouseMove(MouseMoveEvent { position, ..Default::default() }));
            self.send(PlatformInput::MouseDown(MouseDownEvent { button, position, click_count: 1, ..Default::default() }));
            self.send(PlatformInput::MouseUp(MouseUpEvent { button, position, click_count: 1, ..Default::default() }));
        }

        fn keys(&mut self, keys: &'static str) {
            for key in keys.split(' ') {
                let key = Keystroke::parse(key).unwrap().with_simulated_ime();
                self.d
                    .cx
                    .update_window(self.window, |_, window, cx| {
                        window.dispatch_keystroke(key.clone(), cx);
                        window.dispatch_event(PlatformInput::KeyUp(KeyUpEvent { keystroke: key }), cx);
                    })
                    .unwrap();
                self.draw();
            }
        }

        fn paint(&mut self) {
            self.paint_as(1);
        }

        fn paint_as(&mut self, seq: u64) {
            let slot = self.d.update(|t, _| t.page(9).unwrap().slot.clone()).expect("a slot");
            assert!(slot.ring_mut().resize(1024, 512, 1.0));
            let Acquired::Slot { generation, slot: index, surface, .. } = slot.ring_mut().acquire(900, 368) else { panic!("no slot") };
            // SAFETY: a slot this producer holds; locked while its rows are written.
            unsafe {
                let s = &*surface.cast::<IOSurfaceRef>();
                assert_eq!(s.lock(IOSurfaceLockOptions::empty(), std::ptr::null_mut()), 0);
                let bytes = std::slice::from_raw_parts_mut(s.base_address().as_ptr().cast::<u8>(), s.bytes_per_row() * s.height());
                bytes.as_chunks_mut::<4>().0.fill([PAGE[2], PAGE[1], PAGE[0], PAGE[3]]);
                assert_eq!(s.unlock(IOSurfaceLockOptions::empty(), std::ptr::null_mut()), 0);
            }
            assert!(slot.ring_mut().submit(generation, index, seq, 900, 368));
            self.d.say(9, Report::Painted(900, 368));
            self.draw();
        }

        /// The page's next frame.
        fn frame(&mut self) {
            self.seq += 1;
            self.paint_as(self.seq);
        }

        /// Our world in the page, which says that `revealed` passwords show, and between an arm and its
        /// verify whether one did (as browser_act.js: tests/browser_act_js_test.mjs); time enough for a
        /// shot.
        fn ready(&mut self, revealed: &Rc<Cell<i32>>) {
            let (shows, reveals, armed) = (revealed.clone(), self.reveals.clone(), RefCell::new(BTreeMap::new()));
            *self.d.engine.answers.borrow_mut() = Some(Box::new(move |e| {
                let request = e.rsplit_once(")(").and_then(|(_, r)| serde_json::from_str::<Value>(r.strip_suffix(')')?).ok()).unwrap_or_default();
                if request["op"] != "revealed" {
                    return Value::Null;
                }
                let tainted = match (request["arm"].as_u64(), request["verify"].as_u64()) {
                    (Some(id), None) => {
                        armed.borrow_mut().insert(id, reveals.get());
                        shows.get() > 0
                    }
                    (None, Some(id)) => armed.borrow_mut().remove(&id) != Some(reveals.get()),
                    _ => return json!({ "revealed": shows.get() }),
                };
                json!({ "revealed": shows.get(), "tainted": tainted, "reveal_epoch": reveals.get() })
            }));
            self.frame();
            self.d.document(9, json!({ "id": "F", "url": "https://a.b/x" }));
            self.wait(1000);
        }

        fn wait(&mut self, ms: u64) {
            self.d.cx.advance_clock(Duration::from_millis(ms));
            self.d.settle();
        }

        fn shoot(&mut self, request_id: u64) {
            let answer = self.d.call(ATLAS, request_id, json!({ "browser_screenshot": { "tab_id": 9 } }));
            assert_eq!(answer["pending"], true, "{answer}");
        }

        fn pngs(&self) -> Vec<PathBuf> {
            std::fs::read_dir(self.d.dir.path().join("data/apps/shots")).into_iter().flatten().flatten().map(|e| e.path()).collect()
        }

        /// What is written on screen, by where.
        fn texts(&mut self) -> Vec<gpui_kit::base::test_support::TextSnapshot> {
            self.draw();
            let all = |window: &mut gpui_kit::Window, cx: &mut gpui_kit::App| {
                window.refresh(); // (what is not painted again is not told again)
                window.draw(cx).clear(cx);
                gpui_kit::base::test_support::texts(window)
            };
            self.d.cx.update_window(self.window, |_, window, cx| all(window, cx)).unwrap()
        }

        fn commands(&self) -> Vec<Value> {
            self.d.sent.borrow().iter().filter(|m| m["type"] == "command").map(|m| m["command"].clone()).collect()
        }
    }

    #[track_caller]
    fn assert_px(image: &RgbaImage, x: u32, y: u32, want: [u8; 4], what: &str) {
        let got = image.get_pixel(x, y).0;
        assert!(got.iter().zip(want).all(|(g, w)| g.abs_diff(w) <= 1), "{what}: {got:02x?} at ({x}, {y}), not {want:02x?}");
    }

    #[test]
    fn the_page_is_drawn_under_what_is_over_it_and_gets_no_input_there() {
        let mut s = Shown::new(false);
        let log = s.d.log();
        assert!(log.contains(&"open 1 https://a.b/x".into()), "{log:?}");
        s.paint();
        let image = s.shot();
        for x in [5, 450, 890] {
            assert_px(&image, x, 200, PAGE, "the page");
        }
        s.d.log();
        // (the toolbar is 32 px high)
        s.click(point(px(100.0), px(82.0)));
        let log = s.d.log();
        assert!(log.contains(&"down 0 (100, 50)".into()) && log.contains(&"up 0 (100, 50)".into()), "{log:?}");
        s.keys("a tab");
        let log = s.d.log();
        let typed = |ch: u16| log.contains(&format!("key 3 0 {ch}"));
        assert!(typed(97) && typed(9), "a letter and Tab are the page's: {log:?}");
        s.send(PlatformInput::Scroll(ScrollEvent { position: point(px(100.0), px(82.0)), delta: ScrollDelta::Lines(point(0.0, -1.0)), ..Default::default() }));
        assert_eq!(s.d.log(), ["wheel (0, -40)"]);

        let pane = s.pane.clone();
        s.d.cx.update(|cx| {
            pane.update(cx, |pane, cx| {
                pane.modal = true;
                cx.notify();
            })
        });
        s.draw();
        let image = s.shot();
        assert_px(&image, 100, 200, PAGE, "beside it");
        assert_px(&image, 800, 200, MODAL, "over the live page");
        s.d.log();
        s.click(point(px(800.0), px(82.0)));
        s.send(PlatformInput::Scroll(ScrollEvent { position: point(px(800.0), px(82.0)), delta: ScrollDelta::Lines(point(0.0, -1.0)), ..Default::default() }));
        let log = s.d.log();
        assert!(!log.iter().any(|l| l.starts_with("down") || l.starts_with("wheel")), "a click on the modal is not the page's: {log:?}");
        s.d.update(|t, cx| t.set_covered(true, cx));
        s.d.log();
        s.click(point(px(100.0), px(82.0)));
        s.keys("a");
        assert_eq!(s.d.log(), Vec::<String>::new(), "covered: nothing reaches it");
    }

    #[test]
    fn a_typed_address_goes_through_the_core() {
        let mut s = Shown::new(false);
        s.click(point(px(300.0), px(200.0)));
        s.keys("cmd-l e x . o r g");
        assert!(s.commands().is_empty());
        s.keys("enter");
        assert_eq!(s.commands(), [json!({ "type": "browser_navigate", "tab_id": 9, "url": "ex.org" })]);
        s.d.log();
        s.keys("b");
        assert!(s.d.log().iter().any(|l| l == "key 3 0 98"), "the page has the keyboard again");
        s.keys("cmd-f");
        assert_eq!(s.commands().last().unwrap(), &json!({ "type": "browser_find", "tab_id": 9, "text": "" }));
        s.keys("cmd-=");
        assert_eq!(s.commands().last().unwrap()["step"], "in");
    }

    // A new tab is drawn before the window gives it the keyboard.
    #[test]
    fn a_blank_tab_takes_an_address_from_the_first_key() {
        let mut s = Shown::new(false);
        s.d.cx.update_window(s.window, |_, window, cx| window.blur(cx)).unwrap();
        s.d.update(|t, cx| {
            t.script_pages().for_each(|page| page.focus_address = true);
            t.turn(cx);
        });
        s.draw();
        let focus = s.d.cx.read_entity(&s.d.tabs, |t, cx| gpui_kit::Focusable::focus_handle(t.view(9).unwrap().read(cx), cx));
        s.d.cx.update_window(s.window, |_, window, cx| window.focus(&focus, cx)).unwrap();
        s.draw();
        s.keys("e x . o r g enter");
        assert_eq!(s.commands(), [json!({ "type": "browser_navigate", "tab_id": 9, "url": "ex.org" })]);
    }

    // The core says who has the keyboard, and it knows of a field only by the window.
    #[test]
    fn the_core_hears_which_field_the_user_types_in() {
        let mut s = Shown::new(false);
        let said = |s: &mut Shown| -> Vec<(String, String)> {
            let said = |m: Value| m["command"].as_object().unwrap().iter().map(|(name, of)| (name.clone(), of["widget"].as_str().unwrap_or_default().to_owned())).collect::<Vec<_>>();
            s.draw();
            s.d.sent.borrow_mut().extract_if(.., |m| m["type"] == "window.command").flat_map(said).collect()
        };
        let one = |command: &str, widget: &str| (command.to_owned(), widget.to_owned());
        s.click(point(px(300.0), px(200.0)));
        assert!(said(&mut s).is_empty(), "the page is no field");
        s.keys("cmd-l");
        assert_eq!(said(&mut s), [one("focus_take", "browser_url")]);
        s.keys("e x");
        assert!(said(&mut s).is_empty(), "once");
        s.click(point(px(300.0), px(200.0)));
        assert_eq!(said(&mut s), [one("focus_release", "browser_url")], "the page has it");

        // from one field to another: the last word is of the one that has it
        s.keys("cmd-f");
        s.d.call(USER, 0, json!({ "browser_find": { "tab_id": 9, "text": "" } }));
        assert_eq!(said(&mut s).last(), Some(&one("focus_take", "browser_find")));
        s.keys("cmd-l");
        assert_eq!(said(&mut s).last(), Some(&one("focus_take", "browser_url")));

        // another link's core has heard nothing, and one whose tab goes is let go of
        s.d.update(|t, cx| t.link_up(cx));
        assert_eq!(said(&mut s), [one("focus_take", "browser_url")]);
        // out of sight, or under a dialog, it has no keyboard; the user comes back to it and types on
        s.keys("e x");
        type Goes = fn(&mut BrowserTabs, bool, &mut gpui_kit::Context<BrowserTabs>);
        let ways: [Goes; 2] = [|t, back, cx| t.set_visible(9, back, cx), |t, back, cx| t.set_covered(!back, cx)];
        for goes in ways {
            s.d.update(|t, cx| goes(t, false, cx));
            assert_eq!(said(&mut s), [one("focus_release", "browser_url")]);
            s.d.update(|t, cx| t.link_up(cx));
            assert!(said(&mut s).is_empty(), "nor for another link's core");
            s.d.update(|t, cx| goes(t, true, cx));
            assert_eq!(said(&mut s), [one("focus_take", "browser_url")]);
        }
        s.keys(". o r g enter");
        assert_eq!(s.commands().last().unwrap()["url"], "ex.org");
        s.keys("cmd-l");
        said(&mut s);
        s.d.update(|t, cx| t.close(9, cx));
        assert_eq!(said(&mut s), [one("focus_release", "browser_url")]);
    }

    // The menus open and step the find bar with the keyboard anywhere, and it takes it.
    #[test]
    fn a_menu_finds_in_the_page_without_its_focus() {
        let mut s = Shown::new(false);
        let view = s.d.tabs.clone();
        let find = |s: &mut Shown, back: bool| {
            s.d.cx
                .update_window(s.window, |_, window, cx| {
                    window.blur(cx);
                    let view = view.read(cx).view(9).unwrap().clone();
                    view.update(cx, |v, cx| v.find_again(back, window, cx));
                })
                .unwrap();
            s.draw();
            s.commands().pop().unwrap()
        };
        let command = |text: &str| json!({ "type": "browser_find", "tab_id": 9, "text": text });
        assert_eq!(find(&mut s, false), command(""), "nothing to step to yet: it opens");
        s.d.call(USER, 0, json!({ "browser_find": { "tab_id": 9, "text": "" } }));
        s.draw();
        s.keys("h i");
        assert_eq!(s.commands().pop().unwrap(), command("hi"), "the bar has the keyboard");
        s.d.call(USER, 0, json!({ "browser_find": { "tab_id": 9, "text": "hi" } }));
        s.draw();
        // (letters so fast that the field tells of the first when all are in it)
        s.d.cx
            .update_window(s.window, |_, window, cx| {
                for key in ["t", "s"] {
                    window.dispatch_keystroke(Keystroke::parse(key).unwrap().with_simulated_ime(), cx);
                }
            })
            .unwrap();
        s.draw();
        let asked = s.commands().iter().filter(|c| **c == command("hits")).count();
        assert_eq!(asked, 1, "once: asking again goes on to the next match");
        s.keys("backspace backspace");
        s.d.call(USER, 0, json!({ "browser_find": { "tab_id": 9, "text": "hi" } }));
        s.draw();
        assert_eq!(find(&mut s, true), json!({ "type": "browser_find", "tab_id": 9, "text": "hi", "back": true }));
    }

    #[test]
    fn without_an_engine_a_tab_says_so() {
        let mut s = Shown::new(true);
        let image = s.shot();
        let ink = |image: &RgbaImage| image.enumerate_pixels().filter(|(_, y, p)| *y > 150 && *y < 300 && p.0 != image.get_pixel(5, 200).0).count();
        assert!(ink(&image) > 200, "the notice is drawn");
        s.click(point(px(450.0), px(350.0)));
        s.keys("a");
        assert!(s.d.log().is_empty());
    }

    // A picture is of the page that was looked at, and it is looked at again once its frame is there.
    #[test]
    fn a_shot_is_checked_with_the_frame_it_gives() {
        let revealed = Rc::new(Cell::new(0));
        let mut s = Shown::new(false);
        s.ready(&revealed);
        s.shoot(5);
        assert!(s.d.ended(5).is_none() && s.pngs().is_empty(), "it waits for a frame");
        s.frame();
        let end = s.d.ended(5).expect("a picture")["result"].clone();
        assert_eq!((&end["ok"], &end["data"]["w"], &end["data"]["on_screen"]), (&json!(true), &json!(900), &json!(true)), "{end}");
        let path = PathBuf::from(end["data"]["path"].as_str().unwrap());
        assert_eq!(image::open(&path).unwrap().to_rgba8().get_pixel(3, 3).0, PAGE);

        // the password is shown after the page was looked at, before its frame came
        s.shoot(6);
        revealed.set(1);
        s.frame();
        let end = s.d.ended(6).expect("refused")["result"].clone();
        assert_eq!(end["data"]["code"], "sensitive_visible", "{end}");
        assert_eq!(s.pngs(), [path], "the frame went nowhere");
    }

    // The page showed a password for the one frame that was copied, and hides it before it is asked
    // again: nothing shows by then, but the picture has it.
    #[test]
    fn a_password_shown_for_one_frame_is_in_no_picture() {
        let revealed = Rc::new(Cell::new(0));
        let mut s = Shown::new(false);
        s.ready(&revealed);
        s.shoot(5);
        assert!(s.d.ended(5).is_none(), "looked at, and waiting for a frame");
        s.reveals.set(s.reveals.get() + 1); // shown, and hidden again
        s.frame();
        assert_eq!(revealed.get(), 0, "none shows now");
        let end = s.d.ended(5).expect("refused")["result"].clone();
        assert_eq!((&end["ok"], &end["data"]["code"]), (&json!(false), &json!("sensitive_visible")), "{end}");
        assert_eq!(s.pngs(), Vec::<PathBuf>::new());
        // what showed before a shot is not in it
        s.shoot(6);
        s.frame();
        assert_eq!(s.d.ended(6).expect("a picture")["result"]["ok"], true);
        assert_eq!(s.pngs().len(), 1);
    }

    #[test]
    fn a_shot_starts_again_on_the_page_it_was_led_to() {
        let revealed = Rc::new(Cell::new(0));
        let mut s = Shown::new(false);
        s.ready(&revealed);
        // another document comes while it waits for a frame: a login, with its password shown
        s.shoot(5);
        revealed.set(1);
        s.d.document(9, json!({ "id": "F", "url": "https://a.b/login" }));
        s.frame();
        assert!(s.d.ended(5).is_none() && s.pngs().is_empty(), "this frame may be of either document");
        s.wait(700);
        s.frame();
        assert_eq!(s.d.ended(5).expect("refused")["result"]["data"]["code"], "sensitive_visible");

        // a navigation makes it look again before any frame; a page with nothing to hide is shot
        revealed.set(0);
        s.shoot(6);
        revealed.set(1);
        s.d.say(9, Report::Navigated);
        assert_eq!(s.d.ended(6).expect("refused")["result"]["data"]["code"], "sensitive_visible");
        revealed.set(0);
        s.shoot(8);
        s.d.say(9, Report::Navigated);
        s.frame();
        assert_eq!(s.d.ended(8).expect("a picture")["result"]["ok"], true);
        assert_eq!(s.pngs().len(), 1);

        // a page that does not answer once its frame is there gives none
        s.shoot(7);
        *s.d.engine.answers.borrow_mut() = None;
        s.frame();
        assert!(s.d.ended(7).is_none());
        s.wait(5100);
        assert_eq!(s.d.ended(7).expect("late")["result"]["data"]["code"], "timeout");
        assert_eq!(s.pngs().len(), 1);
    }

    // One called off while its file is written leaves none and is answered once; its place is taken
    // until its worker is done.
    #[test]
    fn a_shot_that_is_called_off_leaves_no_file_and_no_answer() {
        const FOUR: std::ops::Range<u64> = 10..14;
        let revealed = Rc::new(Cell::new(0));
        let mut s = Shown::new(false);
        s.ready(&revealed);
        type Ends = fn(&mut BrowserTabs, &mut gpui_kit::Context<BrowserTabs>);
        fn run(t: &mut BrowserTabs, cx: &mut gpui_kit::Context<BrowserTabs>, command: Value) {
            let call = json!({ "v": 1, "type": "tab_host.call", "id": "e", "request_id": 0, "tab_id": 0, "caller": { "kind": "window" }, "command": command });
            assert!(t.message(&CoreMsg::parse(&call.to_string()).unwrap(), cx));
        }
        let ends: [(Option<&str>, Ends); 6] = [
            (Some("stopped"), |t, cx| run(t, cx, json!({ "browser_agent_stop": { "tab_id": 9 } }))),
            (Some("user_has_control"), |t, cx| {
                run(t, cx, json!({ "browser_agent_take_over": { "tab_id": 9, "on": true } }));
                run(t, cx, json!({ "browser_agent_take_over": { "tab_id": 9, "on": false } }));
            }),
            (Some("cancelled"), |t, cx| FOUR.for_each(|id| run(t, cx, json!({ "request_cancel": { "request_id": id } })))),
            (None, |t, cx| t.link_lost(cx)),
            (None, |t, cx| t.link_up(cx)), // the lost one was not heard of
            (Some("tab_gone"), |t, cx| t.close(9, cx)),
        ];
        for (code, end) in ends {
            s.d.sent.borrow_mut().clear();
            FOUR.for_each(|id| s.shoot(id));
            let answers = s.d.engine.answers.take(); // the page looks again, and is slow to say
            s.frame();
            *s.d.engine.answers.borrow_mut() = answers;
            let tabs = s.d.tabs.clone();
            // (the workers run only once everything here is done)
            s.d.cx.update(|cx| {
                tabs.update(cx, |t, cx| {
                    let nothing = json!({ "result": { "value": r#"{"revealed":0}"# } }).to_string();
                    t.with(9, cx, |p, step| {
                        (1..1000).for_each(|call| {
                            p.reported(Report::Devtools { call, ok: true, method: String::new(), json: nothing.clone() }, step);
                        })
                    });
                    t.turn(cx);
                    assert_eq!(t.writing(), 4, "{code:?}: all being written");
                    end(t, cx);
                    assert_eq!(t.writing(), 4, "{code:?}: called off, but their workers are not done");
                    assert_eq!(t.with(9, cx, |_, step| step.pictures).unwrap_or(0), 0, "no more until then");
                })
            });
            s.d.settle();
            assert_eq!(s.d.update(|t, _| t.writing()), 0);
            assert_eq!(s.pngs(), Vec::<PathBuf>::new(), "{code:?}");
            for id in FOUR {
                assert_eq!(s.d.ended(id).map(|e| e["result"]["data"]["code"].clone()), code.map(|c| json!(c)), "{id}");
            }
        }
    }

    #[test]
    fn an_upload_shows_every_path_it_asks_for() {
        let mut s = Shown::new(false);
        let home = s.d.dir.path().canonicalize().unwrap();
        s.d.update(|t, _| t.places_mut().home = home.clone());
        let deep = home.join(["a-folder-with-a-rather-long-name"; 6].join("/"));
        std::fs::create_dir_all(&deep).unwrap();
        let files = [deep.join("report.txt"), home.join("id_rsa_backup"), home.join("a\u{202e}txt.exe")];
        files.iter().for_each(|f| std::fs::write(f, "x").unwrap());
        s.d.document(9, json!({ "id": "F", "url": "https://a.b/x" }));
        *s.d.engine.answers.borrow_mut() = Some(Box::new(|_| json!({ "x": 10, "y": 20, "hit": {}, "multiple": true })));
        let answer = s.d.call(ATLAS, 5, json!({ "browser_upload": { "tab_id": 9, "selector": "input", "paths": files } }));
        assert_eq!(answer["pending"], true, "{answer}");

        let texts = s.texts();
        let shown = |path: &str| texts.iter().find(|t| t.text() == path).unwrap_or_else(|| panic!("{path} is not on screen: {:?}", texts.iter().map(|t| t.text().to_string()).collect::<Vec<_>>()));
        let rows = [shown(files[0].to_str().unwrap()), shown(files[1].to_str().unwrap()), shown(&home.join("a\\u{202e}txt.exe").to_string_lossy())];
        assert!(rows.iter().all(|r| r.visible() && r.bounds().right() <= px(900.0)));
        let height = |i: usize| f32::from(rows[i].bounds().size.height);
        assert!(height(0) >= 2.0 * height(1), "the long one goes on, on the next line: {} {}", height(0), height(1));
        assert!(rows[0].bounds().bottom() <= rows[1].bounds().top() && rows[1].bounds().bottom() <= rows[2].bounds().top(), "each on its own");
    }

    #[test]
    fn a_narrow_browser_keeps_its_controls_and_find_results_in_the_pane() {
        use gpui_kit::test::TestWindowExt as _;

        for width in [260.0, 320.0] {
            let mut s = Shown::new(false);
            s.width(width);
            s.d.document(9, json!({ "id": "F", "url": "https://a.b/x" }));
            s.d.call(USER, 0, json!({ "browser_zoom": { "tab_id": 9, "step": "in" } }));
            s.d.call(PI, 5, json!({ "browser_read": { "tab_id": 9 } }));
            s.d.call(USER, 0, json!({ "browser_find": { "tab_id": 9, "text": "preview" } }));
            s.d.say(9, Report::Find { count: 0, active: 0, last: true });
            let texts = s.texts();
            let count = texts.iter().find(|t| t.text() == "No matches").expect("the result count");
            assert!(count.visible() && count.bounds().right() <= px(width), "{width}: {:?}", count.bounds());
            let control = |s: &mut Shown, id: &'static str| {
                let at = s.d.cx.update_window(s.window, |_, window, _| window.find(id).bounds()).unwrap();
                assert!(at.left() >= px(0.) && at.right() <= px(width) && at.size.width > px(0.), "{id} at {width}: {at:?}");
                at.center()
            };
            for id in ["browser-more", "browser-annotate", "browser-zoom", "browser-agent-stop", "browser-find-previous", "browser-find-close"] {
                control(&mut s, id);
            }
            let next = control(&mut s, "browser-find-next");
            s.click(next);
            assert!(s.commands().is_empty(), "no match to go to");
            s.d.say(9, Report::Find { count: 2, active: 1, last: true });
            s.draw();
            s.click(next);
            assert_eq!(s.commands(), [json!({ "type": "browser_find", "tab_id": 9, "text": "preview", "back": false })]);

            let toggle = control(&mut s, "browser-agent-control");
            s.click(toggle);
            let take = |on| json!({ "type": "browser_agent_take_over", "tab_id": 9, "on": on });
            assert_eq!(s.commands().last(), Some(&take(true)));
            s.d.call(USER, 0, json!({ "browser_agent_take_over": { "tab_id": 9, "on": true } }));
            s.draw();
            s.click(toggle);
            assert_eq!(s.commands().len(), 2, "a second click must not hand control back");
            s.wait(1000);
            s.click(toggle);
            assert_eq!(s.commands().last(), Some(&take(false)));
        }
    }

    #[test]
    fn a_narrow_browser_shows_what_the_user_is_answering_above_the_buttons() {
        let site = "https://documentation.development-preview.services.example.org:8443";
        let file = "project-archive-and-release-checklist.zip";
        for (report, message, answer) in [
            (Report::Permission(1 << 2 | 1 << 12, site.into()), format!("{site} wants to use your camera and microphone"), json!({"type":"browser_permission", "tab_id":9, "allow":true})),
            (Report::DownloadAsks { id: 4, suggested: file.into() }, format!("https://a.b wants to download {file}"), json!({"type":"browser_download", "tab_id":9, "download_id":4, "op":"allow"})),
            (
                Report::Dialog { kind: 2, message: "Name this project".into(), default_text: "Harbor".into(), origin: "https://a.b".into() },
                "https://a.b says: Name this project".into(),
                json!({"type":"browser_dialog", "tab_id":9, "ok":true, "text":"Harbor"}),
            ),
        ] {
            let mut s = Shown::new(false);
            let width = 260.0;
            s.width(width);
            s.d.say(9, report);
            let texts = s.texts();
            let request = texts.iter().find(|t| t.text() == message.as_str()).unwrap_or_else(|| panic!("missing {message}"));
            let at = request.bounds();
            assert!(request.visible() && at.left() >= px(0.0) && at.right() <= px(width) && at.size.height > px(24.0), "{message}: {at:?}");
            s.wait(1000); // past the bar's click guard, on the virtual clock
            s.click(point(px(width - 30.0), at.bottom() + px(18.0)));
            assert_eq!(s.commands(), [answer], "{message}");
        }
    }

    // However narrow the pane and long the names, the whole origin is over the button that allows it.
    #[test]
    fn an_upload_shows_all_of_where_it_goes() {
        let long = format!("https://{}.example.com:8443", ["accounts-login-verification-secure"; 5].join("."));
        for (origin, width) in [("https://a.b", 900.0), ("https://a.b", 260.0), (&*long, 900.0), (&*long, 260.0)] {
            let mut s = Shown::new(false);
            let home = s.d.dir.path().canonicalize().unwrap();
            s.d.update(|t, _| t.places_mut().home = home.clone());
            let file = home.join("a.txt");
            std::fs::write(&file, "x").unwrap();
            let title = "A session about a great many things, and with a title that goes on and on ".repeat(4);
            let session = SessionRecord { id: 1, title, tabs: vec![TabRecord { tab_id: 9, url: origin.into(), ..Default::default() }], panes: BTreeMap::from([(50, 1), (9, 2)]), ..Default::default() };
            s.d.update(|t, cx| t.set_sessions(vec![session], cx));
            s.width(width);
            s.d.say(9, Report::Address(format!("{origin}/upload")));
            s.d.document(9, json!({ "id": "F", "url": format!("{origin}/upload") }));
            *s.d.engine.answers.borrow_mut() = Some(Box::new(|_| json!({ "x": 10, "y": 20, "hit": {}, "multiple": true })));
            let answer = s.d.call(PI, 5, json!({ "browser_upload": { "tab_id": 9, "selector": "input", "paths": [file] } }));
            assert_eq!(answer["pending"], true, "{answer}");
            assert!(s.d.facts(9)["browser"]["upload_ask"]["who"].as_str().unwrap().len() > 200);

            let texts = s.texts();
            let shown = |text: &str| texts.iter().find(|t| t.text() == text).unwrap_or_else(|| panic!("{text} is not on screen: {:?}", texts.iter().map(|t| t.text().to_string()).collect::<Vec<_>>()));
            let (to, path) = (shown(origin), shown(file.to_str().unwrap()));
            let at = to.bounds();
            assert!(to.visible() && at.left() >= px(0.0) && at.right() <= px(width), "{origin} in {width}: {at:?}");
            // wrapped, not cut: room for each of its characters (none is narrower than 3 px, a line is 24 px at most)
            let lines = f32::from(at.size.height) / 24.0;
            assert!((origin.len() as f32) * 3.0 <= lines.ceil() * width, "{origin} in {width}: {at:?}");
            assert!(at.bottom() < path.bounds().top(), "over the files");

            // the first place under it that allows, or that takes any click at all
            let mut y = f32::from(at.bottom()) + 2.0;
            s.wait(1000);
            while s.commands().is_empty() && y < f32::from(path.bounds().top()) {
                for x in [90.0, 100.0, 110.0] {
                    s.click(point(px(x), px(y)));
                }
                y += 6.0;
            }
            assert_eq!(s.commands().first(), Some(&json!({ "type": "browser_upload_answer", "tab_id": 9, "allow": true })), "Allow is under it, and in the pane");
        }
    }

    // While one of the tab's own menus is open the page hears nothing, nor of the click that closes it.
    #[test]
    fn an_open_menu_keeps_the_pointer_from_the_page() {
        for own_menu in [true, false] {
            let mut s = Shown::new(false);
            s.paint();
            let (inside, outside) = (point(px(100.0), px(300.0)), point(px(100.0), px(10.0)));
            s.send(PlatformInput::MouseMove(MouseMoveEvent { position: inside, ..Default::default() }));
            if own_menu {
                let more = point(px(900.0 - 24.0), px(16.0));
                let button = MouseButton::Left;
                s.send(PlatformInput::MouseDown(MouseDownEvent { button, position: more, click_count: 1, ..Default::default() }));
                s.send(PlatformInput::MouseUp(MouseUpEvent { button, position: more, click_count: 1, ..Default::default() }));
            } else {
                s.d.say(9, Report::ContextMenu { flags: 0, edit: 0, link: String::new() });
                s.draw();
            }
            assert!(s.d.update(|t, _| t.page(9).unwrap().menu_open), "own menu: {own_menu}");
            let input = |log: Vec<String>| log.into_iter().filter(|l| ["down", "up", "move", "wheel", "key"].iter().any(|k| l.starts_with(k))).collect::<Vec<_>>();
            s.d.log();
            s.send(PlatformInput::Scroll(ScrollEvent { position: inside, delta: ScrollDelta::Lines(point(0.0, -1.0)), ..Default::default() }));
            for position in [inside, outside, inside] {
                s.send(PlatformInput::MouseMove(MouseMoveEvent { position, ..Default::default() }));
            }
            s.send(PlatformInput::MouseExited(gpui_kit::MouseExitEvent { position: outside, ..Default::default() }));
            // whatever a window's hit test misses is refused by the page itself
            s.d.with(9, |p, step| {
                p.wheel((0, 9), Modifiers::default(), step);
                p.mouse_move(Modifiers::default(), step);
                p.mouse_leave(step);
                p.mouse_down(0, 1, Modifiers::default(), step);
            });
            assert_eq!(input(s.d.log()), [""; 0], "own menu: {own_menu}");
            let (button, position) = (MouseButton::Left, point(px(500.0), px(350.0))); // (the page's menu is at `inside`)
            s.send(PlatformInput::MouseDown(MouseDownEvent { button, position, click_count: 1, ..Default::default() }));
            s.send(PlatformInput::MouseUp(MouseUpEvent { button, position, click_count: 1, ..Default::default() }));
            assert_eq!(input(s.d.log()), [""; 0], "the click that closed it, own menu: {own_menu}");
            assert!(!s.d.update(|t, _| t.page(9).unwrap().menu_open), "it closed");
            // and the page has the pointer and the keyboard again
            s.click(inside);
            s.keys("a");
            let log = input(s.d.log());
            assert!(log.iter().any(|l| l.starts_with("down 0")) && log.contains(&"key 3 0 97".into()), "{log:?}");
        }
    }
}
