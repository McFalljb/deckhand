//! The tabs against a core and an engine that only write down what they are told: what the core hears, and what reaches the page.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use deckhand_protocol::caller::Caller;
use deckhand_protocol::command::Command;
use deckhand_protocol::command::agents::CommentOn;
use deckhand_protocol::command::pages::PageState;
use deckhand_protocol::error::{ErrorCode, Refusal};
use deckhand_protocol::id::{AskId, SessionId, TabId};
use deckhand_protocol::json::Typed;
use deckhand_protocol::message::{Final, PageNews, PopupNews, TabCall, TabNews};
use deckhand_protocol::view::{PageAsks, PageDialog};
use deckhand_shown::tabs::Key;
use gpui_kit::{AppContext as _, Entity, HeadlessAppContext, Keystroke, Modifiers, NoopTextSystem};
use serde_json::{Value, json};

use crate::engine::{BrowserId, Engine, NO_BROWSER, NoEngine, Report, StartOptions};
use crate::page::{NOT_BUILT_IN, NOT_STARTED, WAITS};
use crate::tabs::{BrowserTabs, BrowserTabsEvent, BrowserTabsOptions, PageLink};
use crate::{PageIs, Who};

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

/// What the window says, in its order.
#[derive(Clone, Debug)]
enum Said {
    Page(PageNews),
    Popup(PopupNews),
    Answers(u64, Final),
    Asks(u64, Command),
    Types(Option<&'static str>),
}

struct Link {
    said: Rc<RefCell<Vec<Said>>>,
    /// there is no core
    lost: Rc<Cell<bool>>,
}

impl PageLink for Link {
    fn reports(&self, news: TabNews) -> bool {
        let said = match news {
            TabNews::Page(news) => Said::Page(news),
            TabNews::Popup(news) => Said::Popup(news),
            other => panic!("no page's: {other:?}"),
        };
        if !self.lost.get() {
            self.said.borrow_mut().push(said);
        }
        !self.lost.get()
    }
    fn answers(&self, call: u64, answer: Final) {
        self.said.borrow_mut().push(Said::Answers(call, answer));
    }
    fn asks(&self, _: Option<Key>, ask: u64, command: Command) {
        self.said.borrow_mut().push(Said::Asks(ask, command));
    }
    fn types(&self, widget: Option<&'static str>) {
        self.said.borrow_mut().push(Said::Types(widget));
    }
}

pub(crate) struct Desk {
    pub cx: HeadlessAppContext,
    pub tabs: Entity<BrowserTabs>,
    sent: Rc<RefCell<Vec<Said>>>,
    lost: Rc<Cell<bool>>,
    engine: Rc<Fake>,
    say: async_channel::Sender<(BrowserId, Report)>,
    toasts: Rc<RefCell<Vec<String>>>,
    calls: u64,
    dir: tempfile::TempDir,
}

const USER: &str = "the user";
const PI: &str = "pi";
const ATLAS: &str = "Atlas";

/// Who that is, and what the window knows of them.
fn caller(name: &str) -> (Caller, Who) {
    match name {
        USER => (Caller::UserHere {}, Who::default()),
        PI => (
            serde_json::from_value(json!({ "kind": "agent", "agent": "agt_1", "role": "tab_agent" })).unwrap(),
            Who { name: "pi".into(), session: Some("S".into()), pane: Some("pane_3".parse().unwrap()) },
        ),
        _ => (serde_json::from_value(json!({ "kind": "agent", "agent": "agt_2", "role": "atlas" })).unwrap(), Who { name: name.into(), ..Who::default() }),
    }
}

/// The tab as the window has it: the first one of its id.
fn key(tab: u64) -> Key {
    Key { tab: TabId::here(tab), born: 1 }
}

fn row() -> PageIs {
    PageIs { session: SessionId::here(1), title: "Kept".into(), opened_by: String::new() }
}

/// `{"type": "browser.read", "tab": "tab_9", …}`
fn command(name: &str, tab: u64, mut args: Value) -> Command {
    (args["type"], args["tab"]) = (format!("browser.{name}").into(), format!("tab_{tab}").into());
    serde_json::from_value(args.clone()).unwrap_or_else(|why| panic!("{args}: {why}"))
}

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
        let (sent, lost) = (Rc::new(RefCell::default()), Rc::new(Cell::new(false)));
        let toasts: Rc<RefCell<Vec<String>>> = Rc::default();
        let options = BrowserTabsOptions { data_dir: dir.path().join("data"), home: dir.path().into(), downloads_dir: dir.path().join("Downloads"), ..Default::default() };
        let (link, used, told) = (Link { said: Rc::clone(&sent), lost: Rc::clone(&lost) }, if off { Rc::new(NoEngine) as Rc<dyn Engine> } else { engine.clone() }, Rc::clone(&toasts));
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
        Self { cx, tabs, sent, lost, engine, say, toasts, calls: 0, dir }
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

    /// The core asks for this. The call's number.
    fn asked(&mut self, by: &str, tab: u64, command: Command) -> u64 {
        self.calls += 1;
        let (call, (by, who)) = (self.calls, caller(by));
        let asked = TabCall { tab: TabId::here(tab), by, command };
        self.update(|tabs, cx| tabs.call(call, &asked, who, cx));
        call
    }

    fn call(&mut self, by: &str, name: &str, tab: u64, args: Value) -> u64 {
        self.asked(by, tab, command(name, tab, args))
    }

    /// What came of it, if anything did yet.
    fn answer(&self, call: u64) -> Option<Result<Value, Refusal>> {
        let sent = self.sent.borrow();
        let mut answers = sent.iter().filter_map(|said| if let Said::Answers(of, answer) = said { (*of == call).then_some(answer) } else { None });
        let answer = answers.next()?;
        assert!(answers.next().is_none(), "one answer to a call");
        Some(match answer {
            Final::Ok(done) => Ok(done.reply.read().unwrap()),
            Final::Refused(refused) => Err(refused.refusal.clone()),
        })
    }

    #[track_caller]
    fn done(&self, call: u64) -> Value {
        self.answer(call).expect("an answer").unwrap_or_else(|why| panic!("{why}"))
    }

    #[track_caller]
    fn refused(&self, call: u64) -> Refusal {
        self.answer(call).expect("an answer").expect_err("a refusal")
    }

    #[track_caller]
    fn code(&self, call: u64) -> ErrorCode {
        self.refused(call).code()
    }

    #[track_caller]
    fn waits(&self, call: u64) {
        assert!(self.answer(call).is_none(), "{:?}", self.answer(call));
    }

    /// The user's, which is done.
    #[track_caller]
    fn does(&mut self, name: &str, tab: u64, args: Value) {
        let call = self.call(USER, name, tab, args);
        self.done(call);
    }

    /// The window's own commands.
    fn commands(&self) -> Vec<(u64, Value)> {
        self.sent.borrow().iter().filter_map(|said| if let Said::Asks(ask, command) = said { Some((*ask, json!(command))) } else { None }).collect()
    }

    fn ended(&mut self, ask: u64, reply: Result<Value, &str>) {
        let end = reply.map(|reply| Some(Typed::of(&reply))).map_err(String::from);
        self.update(|tabs, cx| tabs.ended(ask, end, cx));
    }

    fn lose_the_core(&mut self, tabs: &[u64]) {
        self.lost.set(true);
        self.update(|t, cx| tabs.iter().for_each(|tab| t.work_ends(key(*tab), cx)));
    }

    fn have_a_core(&mut self, tabs: &[u64]) {
        self.lost.set(false);
        self.update(|t, cx| tabs.iter().for_each(|tab| t.tell_again(key(*tab), cx)));
    }

    fn say(&mut self, tab: u64, report: Report) {
        let id = self.browser(tab).expect("a browser");
        self.say.try_send((id, report)).unwrap();
        self.settle();
    }

    fn browser(&mut self, tab: u64) -> Option<BrowserId> {
        self.update(|tabs, _| tabs.page(key(tab)).and_then(|p| p.browser))
    }

    fn message(&mut self, tab: u64) -> String {
        self.update(|tabs, _| tabs.page(key(tab)).unwrap().message.clone())
    }

    /// The tab's document is there, and our world in it.
    fn document(&mut self, tab: u64, url: &str) {
        self.say(tab, Report::Devtools { call: 0, ok: true, method: "Page.frameNavigated".into(), json: json!({ "frame": { "id": "F", "url": url } }).to_string() });
        let hello = json!({ "t": "hello", "url": url, "title": "T", "sx": 0, "sy": 0, "vw": 800, "vh": 600 }).to_string();
        self.bind(tab, 7, &hello);
    }

    fn bind(&mut self, tab: u64, world: i64, payload: &str) {
        let json = json!({ "name": "__pdAnnot", "executionContextId": world, "payload": payload }).to_string();
        self.say(tab, Report::Devtools { call: 0, ok: true, method: "Runtime.bindingCalled".into(), json });
    }

    /// The core has this tab.
    fn comes(&mut self, tab: u64, url: &str) {
        self.update(|t, cx| t.comes(key(tab), url, row(), cx));
    }

    /// ...since the user just opened it.
    fn open(&mut self, tab: u64, url: &str) {
        self.comes(tab, url);
        let opens = serde_json::from_value(json!({ "type": "browser.open", "url": url })).unwrap();
        let call = self.asked(USER, tab, opens);
        assert_eq!(self.done(call), json!({ "tab": format!("tab_{tab}"), "session": "ses_1" }));
    }

    /// Open, loaded and ready for an agent.
    fn page(&mut self, tab: u64, url: &str) {
        self.open(tab, url);
        self.document(tab, url);
    }

    pub fn log(&self) -> Vec<String> {
        std::mem::take(&mut self.engine.log.borrow_mut())
    }

    /// How many times the core heard of a page, and what it heard last.
    fn heard(&self, tab: u64) -> (usize, Option<PageNews>) {
        let sent = self.sent.borrow();
        let news: Vec<&PageNews> = sent.iter().filter_map(|said| if let Said::Page(news) = said { Some(news) } else { None }).filter(|news| news.tab == TabId::here(tab)).collect();
        (news.len(), news.last().map(|news| (*news).clone()))
    }

    #[track_caller]
    fn news(&self, tab: u64) -> PageNews {
        self.heard(tab).1.expect("news of the page")
    }

    fn state(&self, tab: u64) -> PageState {
        self.news(tab).page.page
    }

    /// The question the page asks.
    fn ask(&self, tab: u64) -> AskId {
        match self.news(tab).page.asks.expect("a question") {
            PageAsks::Dialog(it) => it.ask,
            PageAsks::Permission(it) => it.ask,
            PageAsks::Upload(it) => it.ask,
        }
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
    assert_eq!(d.state(9), PageState::Open);

    d.say(9, Report::Address("https://example.com/a".into()));
    d.say(9, Report::Title("Example".into()));
    d.say(9, Report::Nav { loading: false, can_back: true, can_forward: false });
    let news = d.news(9);
    assert_eq!((&*news.title, &*news.page.url, news.page.can_go_back, news.page.can_go_forward), ("Example", "https://example.com/a", Some(true), Some(false)));
    let times = d.heard(9).0;
    d.say(9, Report::Title("Example".into()));
    assert_eq!(d.heard(9).0, times, "the same isn't told again");

    d.does("navigate", 9, json!({ "url": "b.org" }));
    for name in ["back", "forward", "reload", "stop"] {
        d.does(name, 9, json!({}));
    }
    assert_eq!(d.log().iter().filter(|l| l.starts_with("nav") || l.starts_with("hist")).cloned().collect::<Vec<_>>(), ["navigate https://b.org", "history 0", "history 1", "history 2", "history 3"]);
    let bad = d.call(USER, "navigate", 9, json!({ "url": "javascript:alert(1)" }));
    let nobody = d.call(USER, "reload", 77, json!({}));
    assert_eq!((d.code(bad), d.code(nobody)), (ErrorCode::BadArguments, ErrorCode::Gone));

    d.update(|t, cx| t.close(key(9), cx));
    assert_eq!(d.log().last().unwrap(), "close 1");
    d.assert_idle();
}

// Its id can be another tab's by then: whatever was meant for this one goes nowhere.
#[test]
fn nothing_late_reaches_the_tab_that_has_its_id_now() {
    let mut d = Desk::new(8);
    let old = Key { born: 0, ..key(9) };
    d.update(|t, cx| t.comes(old, "https://a.b", row(), cx));
    d.update(|t, cx| t.set_visible(old, true, cx));
    d.update(|t, cx| t.close(old, cx));
    d.comes(9, "https://c.d");
    d.log();
    let late = PageIs { title: "Late".into(), ..row() };
    d.update(|t, cx| {
        t.set_visible(old, true, cx);
        t.is(old, late, cx);
        t.work_ends(old, cx);
        t.user_command(old, command("back", 9, json!({})));
        assert!(t.with(old, cx, |_, _| ()).is_none() && t.page(old).is_none());
        t.typing(old, "browser_url", true);
        t.close(old, cx);
    });
    let page = d.update(|t, _| t.page(key(9)).map(|p| (p.visible, p.title.clone())));
    assert_eq!(page, Some((false, "Kept".into())));
    assert!(d.log().is_empty() && !d.sent.borrow().iter().any(|said| matches!(said, Said::Types(_))));
    assert_eq!(d.commands(), [], "what the user did in the one before is nothing for this one");
}

#[test]
fn closing_one_old_page_during_store_switch_does_not_report_another_unheard_page() {
    let mut d = Desk::new(8);
    let (a, b) = (key(9), key(10));
    d.page(9, "https://a.b");
    d.page(10, "https://c.d");
    d.update(|t, cx| {
        t.work_ends(a, cx);
        t.work_ends(b, cx);
    });
    // Page B's title changes while disconnected, before store 2 closes A then B
    d.say(10, Report::Title("Changed offline".into()));
    d.sent.borrow_mut().clear();
    d.update(|t, cx| t.close(a, cx));
    assert!(!d.sent.borrow().iter().any(|said| matches!(said, Said::Page(p) if p.tab == b.tab)), "closing A must not leak B's old state to a new store");
    // Same-store reconnect calls tell_again and then reports B
    d.update(|t, cx| t.tell_again(b, cx));
    assert!(d.sent.borrow().iter().any(|said| matches!(said, Said::Page(p) if p.tab == b.tab && p.title == "Changed offline")));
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
    d.comes(9, "https://a.b");
    d.comes(10, "https://c.d");
    assert!(d.log().is_empty(), "nothing loads unseen");
    assert_eq!((d.state(9), d.state(10)), (PageState::Unloaded, PageState::Unloaded));
    assert_eq!(d.news(9).title, "Kept");
    // an agent that reads it loads it, unseen
    let read = d.call(PI, "read", 10, json!({}));
    d.waits(read);
    assert_eq!(d.log()[..2], ["start", "open 1 https://c.d"]);
    d.update(|t, cx| t.close(key(10), cx));
    assert_eq!(d.code(read), ErrorCode::Gone);
    assert!(d.log().contains(&"close 1".into()));
    assert_eq!(d.update(|t, _| t.tab_ids().collect::<Vec<_>>()), [TabId::here(9)]);
}

#[test]
fn a_tab_with_no_room_waits_and_opens_when_there_is_some() {
    let mut d = Desk::new(1);
    d.open(9, "https://a.b");
    d.open(10, "https://c.d");
    assert!(d.browser(9).is_some() && d.browser(10).is_none());
    assert_eq!((d.state(10), d.message(10)), (PageState::Waiting, WAITS.into()));
    d.assert_idle();
    d.update(|t, cx| t.close(key(9), cx));
    assert!(d.browser(10).is_some(), "it took the place");
}

#[test]
fn an_engine_that_does_not_start_is_told_once() {
    let mut d = Desk::build(HeadlessAppContext::new(Arc::new(NoopTextSystem::new())), 8, false, false);
    d.open(9, "https://a.b");
    d.open(10, "https://c.d");
    assert_eq!(d.log(), ["start"]);
    assert_eq!([d.message(9), d.message(10)], [NOT_STARTED, NOT_STARTED]);
    let read = d.call(ATLAS, "read", 9, json!({}));
    assert_eq!(d.code(read), ErrorCode::NoPage);
}

// ---- without a browser ----

/// Every command there is ends at once with an answer; nothing is left waiting.
#[test]
fn without_an_engine_every_call_is_answered() {
    let mut d = Desk::build(HeadlessAppContext::new(Arc::new(NoopTextSystem::new())), 0, false, true);
    assert!(!d.update(|t, _| t.available()));
    d.comes(9, "https://a.b");
    d.open(10, "https://user:secret@c.d/x");
    let shown = d.update(|t, _| t.page(key(10)).unwrap().shown_address());
    assert_eq!((d.message(9), d.message(10), &*shown, &*d.news(10).page.url), (NOT_BUILT_IN.into(), NOT_BUILT_IN.into(), "https://c.d/x", "https://c.d/x"));

    let at = json!({ "kind": "selector", "selector": "a" });
    let calls = [
        ("read", json!({})),
        ("screenshot", json!({})),
        ("wait", json!({ "until": { "kind": "loaded" } })),
        ("wait", json!({ "until": { "kind": "url", "url": "nowhere" } })),
        ("click", json!({ "at": at })),
        ("hover", json!({ "at": at })),
        ("scroll", json!({ "dy": 10.0 })),
        ("type", json!({ "text": "x" })),
        ("press", json!({ "keys": "Enter" })),
        ("select", json!({ "selector": "a", "option": { "by": "label", "label": "x" } })),
    ];
    for (name, args) in calls {
        let call = d.call(ATLAS, name, 9, args);
        let why = d.refused(call);
        assert_eq!(why.code(), ErrorCode::NoPage, "{name}: {why}");
        assert!(why.message().contains(NOT_BUILT_IN), "{name}: {why}");
    }
    for (name, args) in
        [("back", json!({})), ("reload", json!({})), ("zoom", json!({ "step": "in" })), ("find", json!({ "text": "x" })), ("devtools", json!({})), ("edit", json!({ "action": "copy" }))]
    {
        let call = d.call(USER, name, 9, args);
        assert_eq!(d.code(call), ErrorCode::NoPage, "{name}");
    }
    // the tab still keeps an address
    d.does("navigate", 9, json!({ "url": "e.org" }));
    assert_eq!((d.message(9), &*d.news(9).page.url, d.state(9)), (NOT_BUILT_IN.into(), "https://e.org", PageState::Closed));
    d.cx.advance_clock(Duration::from_secs(10)); // (the agent strip goes)
    d.settle();
    d.assert_idle();
}

#[test]
fn a_call_that_no_page_does_is_answered() {
    let mut d = Desk::new(8);
    d.open(9, "https://a.b");
    let app = serde_json::from_value(json!({ "type": "app.restart", "tab": "tab_9" })).unwrap();
    let call = d.asked(ATLAS, 9, app);
    assert_eq!(d.code(call), ErrorCode::WrongKind);
}

// ---- agents ----

#[test]
fn a_read_is_private_and_asked_again_in_a_new_document() {
    let mut d = Desk::new(8);
    d.page(9, "https://a.b");
    let read = d.call(ATLAS, "read", 9, json!({}));
    d.waits(read); // the page does not answer
    // its document goes with the question: the next one is asked
    *d.engine.answers.borrow_mut() = Some(Box::new(|_| json!({ "text": "hi", "url": "https://a.b/?token=hunter2" })));
    d.document(9, "https://a.b/2");
    d.bind(9, 8, r#"{"t":"hello","url":"https://a.b/2"}"#);
    d.cx.advance_clock(Duration::from_secs(1));
    d.settle();
    let end = d.done(read);
    assert_eq!((&end["text"], &end["mode"], &end["url"]), (&json!("hi"), &json!("text"), &json!("https://a.b/?token=***")));
}

#[test]
fn a_waiting_request_ends_once_by_stop_or_its_deadline() {
    let mut d = Desk::new(8);
    d.page(9, "https://a.b");
    let wait = |d: &mut Desk, text: &str| d.call(PI, "wait", 9, json!({ "until": { "kind": "text", "text": text }, "timeout_ms": 900 }));
    let first = wait(&mut d, "x");
    assert_eq!(d.news(9).page.agent, Some("agt_1".parse().unwrap()));
    assert_eq!(d.news(9).page.doing.unwrap().as_str(), "waiting on");
    d.does("stop_agent", 9, json!({}));
    assert_eq!(d.code(first), ErrorCode::Stopped);
    assert_eq!(d.news(9).page.agent, None);
    let second = wait(&mut d, "y");
    d.waits(second);
    d.cx.advance_clock(Duration::from_secs(1));
    d.settle();
    assert_eq!(d.code(second), ErrorCode::Timeout);
}

#[test]
fn a_wait_for_an_address_ends_when_the_page_is_there() {
    let mut d = Desk::new(8);
    d.page(9, "https://a.b");
    let wait = |d: &mut Desk, part: &str| d.call(PI, "wait", 9, json!({ "until": { "kind": "url", "url": part }, "timeout_ms": 900 }));
    let (there, comes, never) = (wait(&mut d, "a.b"), wait(&mut d, "/done"), wait(&mut d, "hunter2"));
    assert_eq!(d.done(there), json!({ "waited_ms": 0 }));
    d.waits(comes);
    d.say(9, Report::Address("https://a.b/done?token=hunter2".into()));
    d.done(comes);
    d.waits(never); // (nobody finds out a secret in it by guessing)
    d.cx.advance_clock(Duration::from_secs(1));
    d.settle();
    assert_eq!(d.code(never), ErrorCode::Timeout);
}

fn act_answers(kind: &'static str) -> Answers {
    Box::new(move |expression| match expression {
        e if e.contains(r#""op":"target""#) => json!({ "x": 10, "y": 20, "hit": { "role": "textbox", "name": "Name", "tag": "input", "ref": "e3" }, "sensitive": kind == "sensitive" }),
        e if e.contains(r#""op":"check""#) => json!({ "kind": kind, "plain": true }),
        e if e.contains(r#""op":"scroll""#) => json!({ "x": 0, "y": if kind == "text" { 0 } else { 40 }, "inner": 0 }),
        e if e.contains(r#""op":"select""#) => json!({ "hit": { "role": "listbox", "name": "Size", "tag": "select" }, "chosen": { "label": "Large" } }),
        _ => Value::Null,
    })
}

#[test]
fn an_agent_types_into_a_field_and_never_into_a_password() {
    let mut d = Desk::new(8);
    d.page(9, "https://a.b");
    *d.engine.answers.borrow_mut() = Some(act_answers("text"));
    let typed = json!({ "selector": "input", "text": "hello" });
    let call = d.call(ATLAS, "type", 9, typed.clone());
    d.waits(call);
    d.cx.advance_clock(Duration::from_secs(1));
    d.settle();
    let hit = json!({ "role": "textbox", "name": "Name", "tag": "input", "reference": "e3" });
    assert_eq!(d.done(call), json!({ "page": { "url": "https://a.b", "navigated": false, "loading": false, "hit": hit }, "chars": 5, "submitted": false }));
    assert!(d.log().contains(&"Input.insertText hello".into()));

    *d.engine.answers.borrow_mut() = Some(act_answers("sensitive"));
    let call = d.call(ATLAS, "type", 9, typed);
    let why = d.refused(call);
    assert_eq!(why.code(), ErrorCode::SensitiveField);
    assert!(!why.message().contains("hello") && !d.log().iter().any(|l| l.starts_with("Input.")), "nothing was typed");
}

/// Each answer is one of its own command's.
#[test]
fn what_an_agent_does_is_answered_as_the_command_has_it() {
    let mut d = Desk::new(8);
    d.page(9, "https://a.b");
    *d.engine.answers.borrow_mut() = Some(act_answers("text"));
    let on = json!({ "kind": "selector", "selector": "a" });
    let calls = [
        ("click", json!({ "at": on, "button": "right", "double": true, "modifiers": ["shift"] }), "at", json!({ "x": 10.0, "y": 20.0 })),
        ("hover", json!({ "at": { "kind": "point", "x": 10, "y": 20 } }), "at", json!({ "x": 10.0, "y": 20.0 })),
        ("press", json!({ "keys": "a Tab" }), "pressed", json!(2)),
        ("select", json!({ "selector": "select", "option": { "by": "value", "value": "l" } }), "chosen", json!("Large")),
        ("scroll", json!({ "dy": 40 }), "scrolled_to", json!({ "x": 0.0, "y": 0.0 })),
    ];
    for (name, args, field, want) in calls {
        let call = d.call(ATLAS, name, 9, args);
        for _ in 0..4 {
            d.cx.advance_clock(Duration::from_millis(400));
            d.settle();
        }
        let done = d.done(call);
        assert_eq!((&done[field], &done["page"]["url"]), (&want, &json!("https://a.b")), "{name}: {done}");
    }
    let clicks = d.log().iter().filter(|l| l.starts_with("Input.dispatchMouseEvent mousePressed")).count();
    assert_eq!(clicks, 2, "a double click");
    let nowhere = d.call(ATLAS, "scroll", 9, json!({ "at": { "kind": "point", "x": 1, "y": 1 } }));
    let unsupported = d.call(ATLAS, "click", 9, json!({ "at": { "kind": "selector", "selector": "input[value^=a]" } }));
    assert_eq!((d.code(nowhere), d.code(unsupported)), (ErrorCode::BadArguments, ErrorCode::BadArguments));
}

#[test]
fn an_action_ends_when_the_page_changes_under_it() {
    let mut d = Desk::new(8);
    d.page(9, "https://a.b");
    *d.engine.answers.borrow_mut() = Some(act_answers("text"));
    let call = d.call(ATLAS, "press", 9, json!({ "keys": "a b" }));
    assert!(d.log().iter().any(|l| l.starts_with("Input.dispatchKeyEvent")), "the first chord went");
    d.document(9, "https://bank.example");
    d.cx.advance_clock(Duration::from_secs(1));
    d.settle();
    let why = d.refused(call);
    assert_eq!(why.code(), ErrorCode::PageChanged);
    assert!(why.message().contains("1 of 2 chords"), "{why}");
    assert!(!d.log().iter().any(|l| l.starts_with("Input.")), "the second did not");
}

#[test]
fn the_users_own_click_takes_the_tab_over() {
    let mut d = Desk::new(8);
    d.comes(9, "https://a.b");
    d.show(9);
    d.document(9, "https://a.b");
    let hover = d.call(PI, "hover", 9, json!({ "at": { "kind": "selector", "selector": "a" } }));
    d.waits(hover);
    d.with(9, |p, step| p.mouse_down(0, 1, Modifiers::default(), step));
    assert_eq!(d.code(hover), ErrorCode::UserHasControl);
    assert_eq!(d.news(9).page.taken_over, Some(true));
    let read = d.call(PI, "read", 9, json!({}));
    assert_eq!(d.code(read), ErrorCode::UserHasControl);
    d.does("take_over", 9, json!({ "on": false }));
    let read = d.call(PI, "read", 9, json!({}));
    d.waits(read);
    d.does("stop_agent", 9, json!({}));
    assert_eq!(d.code(read), ErrorCode::Stopped);
}

#[test]
fn an_upload_waits_for_the_user_and_checks_its_files_again() {
    let mut d = Desk::new(8);
    d.page(9, "https://a.b");
    let file = d.dir.path().canonicalize().unwrap().join("a.txt");
    std::fs::write(&file, "x").unwrap();
    d.update(|t, _| t.places_mut().home = file.parent().unwrap().into());
    *d.engine.answers.borrow_mut() = Some(act_answers("text"));
    let upload = |d: &mut Desk| d.call(PI, "upload", 9, json!({ "selector": "input", "paths": [&file] }));
    let first = upload(&mut d);
    d.waits(first);
    let ask = d.ask(9);
    assert_eq!(json!(d.news(9).page.asks), json!({ "asks": "upload", "ask": ask, "files": [&file], "by": "pi in “S”", "origin": "https://a.b" }));
    let read = d.call(ATLAS, "read", 9, json!({}));
    d.waits(read); // reads go on
    let click = d.call(ATLAS, "click", 9, json!({ "at": { "kind": "selector", "selector": "a" } }));
    assert_eq!(d.code(click), ErrorCode::Busy);
    d.does("answer_upload", 9, json!({ "ask": ask, "allow": false }));
    assert_eq!(d.code(first), ErrorCode::Declined);
    assert_eq!(d.news(9).page.asks, None);

    let second = upload(&mut d);
    let late = d.call(USER, "answer_upload", 9, json!({ "ask": ask, "allow": true }));
    assert_eq!(d.code(late), ErrorCode::Gone, "that was for the first");
    d.waits(second);
    std::fs::remove_file(&file).unwrap();
    let ask = d.ask(9);
    d.does("answer_upload", 9, json!({ "ask": ask, "allow": true }));
    assert_eq!(d.code(second), ErrorCode::NotReadable);
}

#[test]
fn a_lost_core_is_answered_nothing_and_a_new_one_hears_everything() {
    let mut d = Desk::new(8);
    d.page(9, "https://a.b");
    let read = d.call(ATLAS, "read", 9, json!({}));
    d.lose_the_core(&[9]);
    d.waits(read); // the next core knows nothing of it
    d.say(9, Report::Title("Meanwhile".into()));
    d.sent.borrow_mut().clear();
    d.have_a_core(&[9]);
    assert_eq!((d.state(9), d.news(9).title), (PageState::Open, "Meanwhile".into()));
    d.have_a_core(&[9]);
    assert_eq!(d.heard(9).0, 2, "each link's core, also when nothing is another");
    assert!(!d.log().iter().any(|l| l.starts_with("close")), "the page stayed");
}

// ---- popups ----

fn popup(d: &mut Desk, opener: u64, background: bool) -> BrowserId {
    let popup = d.engine.give("https://p.op").unwrap();
    d.say(opener, Report::Popup { popup, channel: 1 << 63 | 1, url: "https://p.op".into(), background });
    popup
}

fn popups(d: &Desk) -> Vec<Value> {
    d.sent.borrow().iter().filter_map(|said| if let Said::Popup(news) = said { Some(json!(news)) } else { None }).collect()
}

#[test]
fn a_popup_keeps_its_browser_and_what_it_said_before_its_tab_came() {
    let mut d = Desk::new(8);
    d.comes(9, "https://a.b");
    d.show(9);
    let id = popup(&mut d, 9, false);
    assert_eq!(popups(&d), [json!({ "opener": "tab_9", "url": "https://p.op", "background": false })]);
    d.say.try_send((id, Report::Title("Early".into()))).unwrap();
    d.settle();
    d.log();
    // of another session, or elsewhere: not the one that was made for it
    d.update(|t, cx| t.comes(key(10), "https://p.op", PageIs { session: SessionId::here(2), ..row() }, cx));
    d.comes(11, "https://else.where");
    d.comes(12, "https://p.op");
    assert_eq!([10, 11, 12].map(|tab| d.browser(tab)), [None, None, Some(id)]);
    assert!(!d.log().iter().any(|l| l.starts_with("open")), "it opens no browser of its own");
    assert_eq!((d.news(12).title, d.state(12)), ("Early".into(), PageState::Open));
    d.comes(13, "https://p.op");
    assert_eq!(d.browser(13), None, "there was one");
    d.update(|t, cx| t.close(key(12), cx));
    assert!(!d.engine.live(id));
}

#[test]
fn an_agents_popup_opens_behind_in_its_own_pane() {
    let mut d = Desk::new(8);
    d.page(9, "https://a.b");
    *d.engine.answers.borrow_mut() = Some(act_answers("text"));
    let click = d.call(PI, "click", 9, json!({ "at": { "kind": "selector", "selector": "a" } }));
    d.waits(click);
    popup(&mut d, 9, false);
    assert_eq!(popups(&d), [json!({ "opener": "tab_9", "url": "https://p.op", "background": true, "pane": "pane_3" })]);
    d.comes(10, "https://p.op");
    d.cx.advance_clock(Duration::from_secs(1));
    d.settle();
    assert_eq!(d.done(click)["page"]["popup"], "tab_10");
}

#[test]
fn a_refused_popup_closes_and_a_blocked_one_is_told() {
    let mut d = Desk::new(8);
    d.open(9, "https://a.b");
    let id = popup(&mut d, 9, true);
    d.cx.advance_clock(Duration::from_secs(9));
    d.settle();
    assert!(d.engine.live(id));
    d.cx.advance_clock(Duration::from_secs(2));
    d.settle();
    assert!(!d.engine.live(id), "no tab came: nobody has it");
    d.assert_idle();
    for n in ["1", "2"] {
        d.say(9, Report::PopupBlocked(format!("https://ad.s/{n}")));
    }
    assert_eq!(d.news(9).page.popups_blocked, Some(2));
    let blocked = |d: &Desk| d.news(9).page.popup.unwrap();
    let first = blocked(&d);
    assert_eq!(first.url, "https://ad.s/1", "told once a second at most");
    d.cx.advance_clock(Duration::from_secs(2));
    d.settle();
    let second = blocked(&d);
    assert_eq!(second.url, "https://ad.s/2");
    let late = d.call(USER, "answer_popup", 9, json!({ "ask": first.ask, "open": true }));
    assert_eq!(d.code(late), ErrorCode::Gone, "a click on the one before");
    d.does("answer_popup", 9, json!({ "ask": second.ask, "open": true }));
    assert_eq!((d.news(9).page.popup, d.news(9).page.popups_blocked), (None, None));
}

// A popup nobody can be asked about closes at once, and holds no later tab back.
#[test]
fn a_popup_while_disconnected_holds_nothing_back() {
    let mut d = Desk::new(8);
    d.open(9, "https://a.b");
    d.lose_the_core(&[9]);
    let id = popup(&mut d, 9, false);
    assert!(!d.engine.live(id), "nobody can make its tab");
    assert_eq!(d.toasts.borrow().len(), 1, "and the user is told");
    d.have_a_core(&[9]);
    d.open(10, "https://c.d");
    assert!(d.browser(10).is_some(), "its page loads");

    // one that was told on a link that was lost: its tab can have been made
    let id = popup(&mut d, 9, false);
    d.lose_the_core(&[9, 10]);
    d.have_a_core(&[9, 10]);
    d.comes(11, "https://p.op");
    assert_eq!(d.browser(11), Some(id));
}

// Its opener closes before its tab came, by the user or because the store is another: it closes too, and no tab with its address, in a
// session with that number, gets its browser and what that said.
#[test]
fn a_popup_goes_with_the_tab_that_opened_it() {
    let mut d = Desk::new(8);
    d.open(9, "https://a.b");
    d.open(8, "https://e.f");
    let (id, other) = (popup(&mut d, 9, false), popup(&mut d, 8, false));
    d.lose_the_core(&[8, 9]);
    d.update(|t, cx| {
        t.close(key(9), cx);
        t.comes(Key { born: 2, ..key(9) }, "https://a.b", row(), cx);
    });
    assert_eq!((d.engine.live(id), d.engine.live(other)), (false, true), "only what it opened itself");
    d.update(|t, cx| t.close(key(8), cx));
    d.comes(10, "https://p.op");
    assert_eq!((d.browser(10), d.engine.live(other)), (None, false));
}

// ---- the user's input, bars ----

impl Desk {
    fn with(&mut self, tab: u64, f: impl FnOnce(&mut crate::page::Page, &mut crate::step::Step)) {
        self.update(|t, cx| {
            t.with(key(tab), cx, f).expect("a page");
            t.turn(cx);
        });
    }

    /// On screen in a pane of 400 by 300, with the keyboard.
    fn show(&mut self, tab: u64) {
        self.update(|t, cx| t.set_visible(key(tab), true, cx));
        self.with(tab, |p, _| {
            p.layout = Some(deckhand_surfaces::SurfaceLayout { x: 0, y: 0, width: 800, height: 600, scale: 2.0 });
            p.keys_here = true;
        });
        self.with(tab, |_, _| ());
    }
}

#[test]
fn a_page_out_of_reach_gets_no_input_and_what_was_held_is_let_go() {
    let mut d = Desk::new(8);
    d.comes(9, "https://a.b");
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
    d.update(|t, cx| t.set_visible(key(9), false, cx));
    let log = d.log();
    assert!(log.contains(&"up 0 (0, 0)".into()) && log.contains(&"hidden true".into()), "{log:?}");
    let (taken, log) = press(&mut d);
    assert!(!taken && log.is_empty(), "{log:?}");
}

#[test]
fn bars_ask_and_their_answers_reach_the_page() {
    let mut d = Desk::new(8);
    d.comes(9, "https://a.b");
    d.show(9);
    d.say(9, Report::Permission(1 << 2, "https://a.b".into()));
    let permission = d.ask(9);
    d.say(9, Report::Dialog { kind: 2, message: "Name?".into(), default_text: "x".into(), origin: "https://a.b".into() });
    let ask = d.ask(9);
    let Some(PageAsks::Dialog(PageDialog { message, origin, .. })) = d.news(9).page.asks else { panic!("a dialog holds up all else") };
    assert_eq!((message.as_str(), origin.as_str()), ("Name?", "https://a.b"));
    let now = d.cx.background_executor().now();
    assert!(!d.update(|t, _| t.page(key(9)).unwrap().bars_take_clicks(now)), "a bar that just came takes no click");
    assert!(d.update(|t, _| t.page(key(9)).unwrap().bars_take_clicks(now + Duration::from_secs(1))));
    d.log();
    let answer = json!({ "ask": ask, "accept": true, "text": "me" });
    d.does("answer_dialog", 9, answer.clone());
    let again = d.call(USER, "answer_dialog", 9, answer);
    assert_eq!(d.code(again), ErrorCode::Gone, "it was answered");
    assert_eq!(d.ask(9), permission, "what the page asked before is next");
    d.does("answer_permission", 9, json!({ "ask": permission, "allow": false }));
    d.does("find", 9, json!({ "text": "x" }));
    // (a match is selected once all are marked: a request on the heels of the first one is lost, or goes one too far)
    let find = |d: &Desk| json!(d.news(9).page.find);
    d.say(9, Report::Find { count: 3, active: 0, last: false });
    assert_eq!(find(&d), json!({ "text": "x", "matches": 3, "active": 0 }));
    for active in [0, 1] {
        d.say(9, Report::Find { count: 3, active, last: true });
    }
    assert_eq!(find(&d), json!({ "text": "x", "matches": 3, "active": 1 }));
    d.does("find_close", 9, json!({}));
    let log = d.log();
    assert_eq!(log, ["dialog true me", "permission false", "find \"x\" true false", "find \"x\" true true", "find \"\" true false"]);
    d.does("zoom", 9, json!({ "step": "in" }));
    assert_eq!(d.news(9).page.per_cent_zoom, 110);
}

#[test]
fn a_download_no_click_asked_for_asks_the_user() {
    let mut d = Desk::new(8);
    d.comes(9, "https://a.b");
    d.show(9);
    d.say(9, Report::DownloadAsks { id: 4, suggested: "../a.zip".into() });
    let row = |d: &Desk| json!(d.news(9).page.downloads.expect("a download")[0]);
    assert_eq!(row(&d), json!({ "download": "dl_4", "name": "a.zip", "received": 0, "done": false, "asks_first": true }));
    d.log();
    d.does_download(4, "accept");
    assert_eq!(d.log(), ["download 4 true"]);
    let path = d.update(|t, _| t.downloads().bar(key(9)).expect("a download").path.clone());
    assert_eq!(path.parent(), Some(&*d.dir.path().join("Downloads")));
    #[cfg(unix)]
    assert_eq!(row(&d)["path"].as_str(), path.to_str());
    d.say.try_send((NO_BROWSER, Report::Download { id: 4, state: 2, received: 5, total: 5, path: String::new(), quarantined: true })).unwrap();
    d.settle();
    assert_eq!((&row(&d)["done"], &row(&d)["received"]), (&json!(true), &json!(5)));
    // it outlives its tab
    d.update(|t, cx| t.close(key(9), cx));
    assert!(d.update(|t, _| t.downloads().bar(key(9)).is_some()));
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, "x").unwrap();
    for action in ["reveal", "clear"] {
        d.does_download(4, action);
    }
}

impl Desk {
    #[track_caller]
    fn does_download(&mut self, id: u32, action: &str) {
        let command = serde_json::from_value(json!({ "type": "browser.download", "download": format!("dl_{id}"), "action": action })).unwrap();
        let call = self.asked(USER, 9, command);
        self.done(call);
    }
}

#[test]
fn a_picked_element_becomes_a_comment_with_a_marker() {
    let mut d = Desk::new(8);
    d.comes(9, "https://a.b");
    d.show(9);
    d.document(9, "https://a.b");
    d.with(9, |p, step| {
        p.comment_mode(true, step);
        p.comment_down((30.0, 40.0));
        p.comment_up((30.0, 40.0), step);
    });
    d.bind(9, 7, r#"{"t":"pick","seq":1,"r":[10,20,30,40],"tag":"button","name":"Save","sel":"button"}"#);
    let picked = d.update(|t, _| t.page(key(9)).unwrap().overlay.draft.as_ref().map(|p| p.pick.head()));
    assert_eq!(picked.as_deref(), Some("button \"Save\""));
    d.update(|t, cx| t.add_comment(key(9), " wrong colour ", cx));
    let (ask, add) = d.commands().pop().unwrap();
    assert_eq!((&add["type"], &add["text"], &add["on"]["kind"], &add["on"]["tab"]), (&json!("comment.add"), &json!("wrong colour"), &json!("tab"), &json!("tab_9")));
    let command: Command = serde_json::from_value(add).unwrap();
    assert!(matches!(command, Command::CommentAdd(it) if matches!(&it.on, CommentOn::Tab(on) if on.what.as_str().starts_with("button \"Save\""))));
    d.ended(ask, Ok(json!({ "comment": "com_3" })));
    // its number is the user's own, by the list of what wasn't sent yet
    let marks = |d: &mut Desk| d.update(|t, _| t.page(key(9)).unwrap().drawn(t.numbers(SessionId::here(1))).markers.into_iter().map(|m| (m.comment.to_string(), m.label)).collect::<Vec<_>>());
    let lists = |d: &mut Desk, comments: Value| {
        let (ask, list) = d.commands().pop().unwrap();
        assert_eq!(list, json!({ "type": "comment.list", "session": "ses_1" }));
        d.ended(ask, Ok(json!({ "comments": comments })));
    };
    let comment = json!({ "comment": "com_3", "number": 2, "source": "page", "session": "ses_1", "what": "", "text": "", "resolved": false, "has_crop": false });
    lists(&mut d, json!([comment]));
    assert_eq!(marks(&mut d), [("com_3".into(), "2".into())]);
    let before = d.commands().len();
    d.update(|t, cx| t.unsent(SessionId::here(1), 1, cx));
    assert_eq!(d.commands().len(), before + 1);
    // sent to an agent, it is no longer there
    lists(&mut d, json!([]));
    assert!(marks(&mut d).is_empty());
    d.update(|t, cx| t.unsent(SessionId::here(1), 0, cx));
    assert_eq!(d.commands().len(), before + 1, "no marker is left: nobody has to ask");
}

#[test]
fn a_failed_command_of_the_users_is_told() {
    let mut d = Desk::new(8);
    d.comes(9, "https://a.b");
    for (end, told) in [(Ok(json!({})), 0), (Err("There is no such tab."), 1)] {
        d.update(|t, _| t.user_command(key(9), command("back", 9, json!({}))));
        let (ask, back) = d.commands().pop().unwrap();
        assert_eq!(back, json!({ "type": "browser.back", "tab": "tab_9" }));
        d.ended(ask, end);
        assert_eq!(d.toasts.borrow().len(), told);
    }
    assert_eq!(*d.toasts.borrow(), ["There is no such tab."]);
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
            let view = self.tabs.read(cx).view(TabId::here(9)).cloned();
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
            d.comes(9, "https://a.b/x");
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
            shown.d.update(|t, cx| t.set_visible(key(9), true, cx));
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
            let slot = self.d.update(|t, _| t.page(key(9)).unwrap().slot.clone()).expect("a slot");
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
            self.d.document(9, "https://a.b/x");
            self.wait(1000);
        }

        fn wait(&mut self, ms: u64) {
            self.d.cx.advance_clock(Duration::from_millis(ms));
            self.d.settle();
        }

        fn shoot(&mut self) -> u64 {
            let call = self.d.call(ATLAS, "screenshot", 9, json!({}));
            self.d.waits(call);
            call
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
            self.d.commands().into_iter().map(|(_, command)| command).collect()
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
        assert_eq!(s.commands(), [json!({ "type": "browser.navigate", "tab": "tab_9", "url": "ex.org" })]);
        s.d.log();
        s.keys("b");
        assert!(s.d.log().iter().any(|l| l == "key 3 0 98"), "the page has the keyboard again");
        s.keys("cmd-f");
        assert_eq!(s.commands().last().unwrap(), &json!({ "type": "browser.find", "tab": "tab_9", "text": "", "back": false }));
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
        let focus = s.d.cx.read_entity(&s.d.tabs, |t, cx| gpui_kit::Focusable::focus_handle(t.view(TabId::here(9)).unwrap().read(cx), cx));
        s.d.cx.update_window(s.window, |_, window, cx| window.focus(&focus, cx)).unwrap();
        s.draw();
        s.keys("e x . o r g enter");
        assert_eq!(s.commands(), [json!({ "type": "browser.navigate", "tab": "tab_9", "url": "ex.org" })]);
    }

    // The core says who has the keyboard, and it knows of a field only by the window.
    #[test]
    fn the_core_hears_which_field_the_user_types_in() {
        let mut s = Shown::new(false);
        let said = |s: &mut Shown| -> Vec<Option<&'static str>> {
            s.draw();
            s.d.sent.borrow_mut().extract_if(.., |said| matches!(said, Said::Types(_))).map(|said| if let Said::Types(widget) = said { widget } else { None }).collect()
        };
        let (url, find) = (Some("browser_url"), Some("browser_find"));
        s.click(point(px(300.0), px(200.0)));
        assert!(said(&mut s).is_empty(), "the page is no field");
        s.keys("cmd-l");
        assert_eq!(said(&mut s), [url]);
        s.keys("e x");
        assert!(said(&mut s).is_empty(), "once");
        s.click(point(px(300.0), px(200.0)));
        assert_eq!(said(&mut s), [None], "the page has it");

        // from one field to another: the last word is of the one that has it
        s.keys("cmd-f");
        s.d.does("find", 9, json!({ "text": "" }));
        assert_eq!(said(&mut s).last(), Some(&find));
        s.keys("cmd-l");
        assert_eq!(said(&mut s).last(), Some(&url));

        // another link's core has heard nothing, and one whose tab goes is let go of
        s.d.have_a_core(&[9]);
        assert_eq!(said(&mut s), [url]);
        // out of sight, or under a dialog, it has no keyboard; the user comes back to it and types on
        s.keys("e x");
        type Goes = fn(&mut BrowserTabs, bool, &mut gpui_kit::Context<BrowserTabs>);
        let ways: [Goes; 2] = [|t, back, cx| t.set_visible(key(9), back, cx), |t, back, cx| t.set_covered(!back, cx)];
        for goes in ways {
            s.d.update(|t, cx| goes(t, false, cx));
            assert_eq!(said(&mut s), [None]);
            s.d.have_a_core(&[9]);
            assert!(said(&mut s).is_empty(), "nor for another link's core");
            s.d.update(|t, cx| goes(t, true, cx));
            assert_eq!(said(&mut s), [url]);
        }
        s.keys(". o r g enter");
        assert_eq!(s.commands().last().unwrap()["url"], "ex.org");
        s.keys("cmd-l");
        said(&mut s);
        s.d.update(|t, cx| t.close(key(9), cx));
        assert_eq!(said(&mut s), [None]);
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
                    let view = view.read(cx).view(TabId::here(9)).unwrap().clone();
                    view.update(cx, |v, cx| v.find_again(back, window, cx));
                })
                .unwrap();
            s.draw();
            s.commands().pop().unwrap()
        };
        let command = |text: &str| json!({ "type": "browser.find", "tab": "tab_9", "text": text, "back": false });
        assert_eq!(find(&mut s, false), command(""), "nothing to step to yet: it opens");
        s.d.does("find", 9, json!({ "text": "" }));
        s.draw();
        s.keys("h i");
        assert_eq!(s.commands().pop().unwrap(), command("hi"), "the bar has the keyboard");
        s.d.does("find", 9, json!({ "text": "hi" }));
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
        s.d.does("find", 9, json!({ "text": "hi" }));
        s.draw();
        assert_eq!(find(&mut s, true), json!({ "type": "browser.find", "tab": "tab_9", "text": "hi", "back": true }));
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
        let shot = s.shoot();
        assert!(s.pngs().is_empty(), "it waits for a frame");
        s.frame();
        let done = s.d.done(shot);
        assert_eq!((&done["width"], &done["on_screen"], &done["rect"]), (&json!(900), &json!(true), &json!({ "x": 0.0, "y": 0.0, "w": 900.0, "h": 368.0 })), "{done}");
        let path = PathBuf::from(done["path"].as_str().unwrap());
        assert_eq!(image::open(&path).unwrap().to_rgba8().get_pixel(3, 3).0, PAGE);

        // the password is shown after the page was looked at, before its frame came
        let shot = s.shoot();
        revealed.set(1);
        s.frame();
        assert_eq!(s.d.code(shot), ErrorCode::SensitiveVisible);
        assert_eq!(s.pngs(), [path], "the frame went nowhere");
    }

    // The page showed a password for the one frame that was copied, and hides it before it is asked
    // again: nothing shows by then, but the picture has it.
    #[test]
    fn a_password_shown_for_one_frame_is_in_no_picture() {
        let revealed = Rc::new(Cell::new(0));
        let mut s = Shown::new(false);
        s.ready(&revealed);
        let shot = s.shoot(); // looked at, and waiting for a frame
        s.reveals.set(s.reveals.get() + 1); // shown, and hidden again
        s.frame();
        assert_eq!(revealed.get(), 0, "none shows now");
        assert_eq!(s.d.code(shot), ErrorCode::SensitiveVisible);
        assert_eq!(s.pngs(), Vec::<PathBuf>::new());
        // what showed before a shot is not in it
        let shot = s.shoot();
        s.frame();
        s.d.done(shot);
        assert_eq!(s.pngs().len(), 1);
    }

    #[test]
    fn a_shot_starts_again_on_the_page_it_was_led_to() {
        let revealed = Rc::new(Cell::new(0));
        let mut s = Shown::new(false);
        s.ready(&revealed);
        // another document comes while it waits for a frame: a login, with its password shown
        let shot = s.shoot();
        revealed.set(1);
        s.d.document(9, "https://a.b/login");
        s.frame();
        s.d.waits(shot); // this frame may be of either document
        assert!(s.pngs().is_empty());
        s.wait(700);
        s.frame();
        assert_eq!(s.d.code(shot), ErrorCode::SensitiveVisible);

        // a navigation makes it look again before any frame; a page with nothing to hide is shot
        revealed.set(0);
        let shot = s.shoot();
        revealed.set(1);
        s.d.say(9, Report::Navigated);
        assert_eq!(s.d.code(shot), ErrorCode::SensitiveVisible);
        revealed.set(0);
        let shot = s.shoot();
        s.d.say(9, Report::Navigated);
        s.frame();
        s.d.done(shot);
        assert_eq!(s.pngs().len(), 1);

        // a page that does not answer once its frame is there gives none
        let shot = s.shoot();
        *s.d.engine.answers.borrow_mut() = None;
        s.frame();
        s.d.waits(shot);
        s.wait(5100);
        assert_eq!(s.d.code(shot), ErrorCode::Timeout);
        assert_eq!(s.pngs().len(), 1);
    }

    // One called off while its file is written leaves none and is answered once; its place is taken
    // until its worker is done.
    #[test]
    fn a_shot_that_is_called_off_leaves_no_file_and_no_answer() {
        let revealed = Rc::new(Cell::new(0));
        let mut s = Shown::new(false);
        s.ready(&revealed);
        type Ends = fn(&mut BrowserTabs, &mut gpui_kit::Context<BrowserTabs>);
        fn run(t: &mut BrowserTabs, cx: &mut gpui_kit::Context<BrowserTabs>, name: &str, args: Value) {
            let (by, who) = caller(USER);
            t.call(1000, &TabCall { tab: TabId::here(9), by, command: command(name, 9, args) }, who, cx);
        }
        let ends: [(Option<ErrorCode>, Ends); 4] = [
            (Some(ErrorCode::Stopped), |t, cx| run(t, cx, "stop_agent", json!({}))),
            (Some(ErrorCode::UserHasControl), |t, cx| {
                run(t, cx, "take_over", json!({ "on": true }));
                run(t, cx, "take_over", json!({ "on": false }));
            }),
            (None, |t, cx| t.work_ends(key(9), cx)),
            (Some(ErrorCode::Gone), |t, cx| t.close(key(9), cx)),
        ];
        for (code, end) in ends {
            s.d.sent.borrow_mut().clear();
            let shots = [(); 4].map(|()| s.shoot());
            let answers = s.d.engine.answers.take(); // the page looks again, and is slow to say
            s.frame();
            *s.d.engine.answers.borrow_mut() = answers;
            let tabs = s.d.tabs.clone();
            // (the workers run only once everything here is done)
            s.d.cx.update(|cx| {
                tabs.update(cx, |t, cx| {
                    let nothing = json!({ "result": { "value": r#"{"revealed":0}"# } }).to_string();
                    t.with(key(9), cx, |p, step| {
                        (1..1000).for_each(|call| {
                            p.reported(Report::Devtools { call, ok: true, method: String::new(), json: nothing.clone() }, step);
                        })
                    });
                    t.turn(cx);
                    assert_eq!(t.writing(), 4, "{code:?}: all being written");
                    end(t, cx);
                    assert_eq!(t.writing(), 4, "{code:?}: called off, but their workers are not done");
                    assert_eq!(t.with(key(9), cx, |_, step| step.pictures).unwrap_or(0), 0, "no more until then");
                })
            });
            s.d.settle();
            assert_eq!(s.d.update(|t, _| t.writing()), 0);
            assert_eq!(s.pngs(), Vec::<PathBuf>::new(), "{code:?}");
            for shot in shots {
                assert_eq!(s.d.answer(shot).map(|answer| answer.unwrap_err().code()), code, "{shot}");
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
        s.d.document(9, "https://a.b/x");
        *s.d.engine.answers.borrow_mut() = Some(Box::new(|_| json!({ "x": 10, "y": 20, "hit": {}, "multiple": true })));
        let upload = s.d.call(ATLAS, "upload", 9, json!({ "selector": "input", "paths": files }));
        s.d.waits(upload);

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
            s.d.document(9, "https://a.b/x");
            s.d.does("zoom", 9, json!({ "step": "in" }));
            s.d.call(PI, "read", 9, json!({}));
            s.d.does("find", 9, json!({ "text": "preview" }));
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
            assert_eq!(s.commands(), [json!({ "type": "browser.find", "tab": "tab_9", "text": "preview", "back": false })]);

            let toggle = control(&mut s, "browser-agent-control");
            s.click(toggle);
            let take = |on| json!({ "type": "browser.take_over", "tab": "tab_9", "on": on });
            assert_eq!(s.commands().last(), Some(&take(true)));
            s.d.does("take_over", 9, json!({ "on": true }));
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
        for (report, message, mut answer) in [
            (Report::Permission(1 << 2 | 1 << 12, site.into()), format!("{site} wants to use your camera and microphone"), json!({"type":"browser.answer_permission", "tab":"tab_9", "allow":true})),
            (Report::DownloadAsks { id: 4, suggested: file.into() }, format!("https://a.b wants to download {file}"), json!({"type":"browser.download", "download":"dl_4", "action":"accept"})),
            (
                Report::Dialog { kind: 2, message: "Name this project".into(), default_text: "Harbor".into(), origin: "https://a.b".into() },
                "https://a.b says: Name this project".into(),
                json!({"type":"browser.answer_dialog", "tab":"tab_9", "accept":true, "text":"Harbor"}),
            ),
        ] {
            let mut s = Shown::new(false);
            let width = 260.0;
            s.width(width);
            s.d.say(9, report);
            if answer["type"] != "browser.download" {
                answer["ask"] = json!(s.d.ask(9));
            }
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
            s.width(width);
            s.d.say(9, Report::Address(format!("{origin}/upload")));
            s.d.document(9, &format!("{origin}/upload"));
            *s.d.engine.answers.borrow_mut() = Some(Box::new(|_| json!({ "x": 10, "y": 20, "hit": {}, "multiple": true })));
            let (by, who) = caller(PI);
            let asked = TabCall { tab: TabId::here(9), by, command: command("upload", 9, json!({ "selector": "input", "paths": [&file] })) };
            s.d.update(|t, cx| t.call(5, &asked, Who { session: Some(title), ..who }, cx));
            s.d.waits(5);
            let ask = s.d.ask(9);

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
            assert_eq!(s.commands().first(), Some(&json!({ "type": "browser.answer_upload", "tab": "tab_9", "ask": ask, "allow": true })), "Allow is under it, and in the pane");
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
            assert!(s.d.update(|t, _| t.page(key(9)).unwrap().menu_open), "own menu: {own_menu}");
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
            assert!(!s.d.update(|t, _| t.page(key(9)).unwrap().menu_open), "it closed");
            // and the page has the pointer and the keyboard again
            s.click(inside);
            s.keys("a");
            let log = input(s.d.log());
            assert!(log.iter().any(|l| l.starts_with("down 0")) && log.contains(&"key 3 0 97".into()), "{log:?}");
        }
    }
}
