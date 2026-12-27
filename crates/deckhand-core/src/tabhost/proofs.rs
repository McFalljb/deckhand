//! Whose a browser tab is, what an answer of the window counts for, and what is told and stored of a page: judged by what clients are sent,
//! what the window is asked, and the store.

use std::time::Duration;

use deckhand_protocol::{
    caller::Caller,
    command::{
        Command,
        desk::{RequestCancel, TabClose, TabFocus, TerminalOpenLink},
        pages::*,
    },
    error::{
        ErrorCode::{self, *},
        Refusal,
    },
    id::{AgentId, DownloadId, Session, SessionId, TabId},
    message::{CallWhat, ClientMessage, CoreMessage, Final},
    number::Count,
    policy::{Level, Reach},
    text::{Text, WebAddress},
    view::{BrowserTab, TabRow, TabShows, ViewName},
    which::OrAll,
};
use serde_json::{Value, json};

use super::pages::{told, typed};
use crate::{
    engine::{
        testing::{Desk, Ends, Heard, Someone, finished, for_agent, for_script, program},
        tokens::Token,
    },
    sessions::{self, Sessions, Viewer},
};

const NAME: &str = concat!("ann", ":", "pass-1", "@");

fn tab(n: u64) -> TabId {
    TabId::here(n)
}
fn session(n: u64) -> SessionId {
    SessionId::here(n)
}
fn at(url: &str) -> WebAddress {
    WebAddress::new(url).unwrap()
}
fn page(url: &str, more: Value) -> Value {
    let mut page = json!({ "url": url, "loading": false, "page": "open", "private_page": false, "per_cent_zoom": 100 });
    page.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
    page
}
fn page_at(url: &str) -> Value {
    page(url, json!({}))
}
fn after(url: &str, navigated: bool) -> Value {
    json!({ "page": { "url": url, "navigated": navigated, "loading": false }, "at": { "x": 1.0, "y": 1.0 } })
}
fn text_of(url: &str) -> Value {
    json!({ "mode": "text", "url": url, "title": "One", "text": "what-it-says", "chars": 12, "truncated": false, "frames": 0 })
}
fn read(tab: TabId) -> Command {
    BrowserRead { tab, mode: None, selector: None, max_chars: None }.into()
}
fn click(tab: TabId) -> Command {
    BrowserClick { tab, at: Target::Point(Point { x: 1.0, y: 1.0 }), button: None, double: None, modifiers: None }.into()
}
fn wait(tab: TabId) -> Command {
    BrowserWait { tab, until: PageEvent::Loaded(LoadedEvent {}), timeout_ms: None }.into()
}

/// Sessions 1 and 2, each with a shell: tab 91 and tab 92. The user's window is there.
struct Pages {
    desk: Desk,
    window: Someone,
    number: u32,
}
impl Pages {
    fn new() -> Self {
        let mut desk = Desk::new();
        desk.does(|cx| [1, 2].iter().for_each(|n| sessions::put(cx, tab(90 + n), session(*n), "sh", None)));
        let window = desk.window();
        let mut it = Self { desk, window, number: 0 };
        it.looks();
        it
    }
    fn looks(&mut self) {
        self.desk.watch(&mut self.window, &[ViewName::Tabs, ViewName::Panes]);
    }
    /// An agent in the shell of session `n`.
    fn agent(&mut self, n: u64) -> Someone {
        self.desk.may(n, Level::Free, Some(Reach::OwnSession));
        self.desk.program(Token { session: Some(session(n)), tab: Some(tab(90 + n)), ..for_agent(n) })
    }
    /// What the window is asked for now.
    fn calls(&mut self) -> Vec<(Count, TabId, Command)> {
        let called = |message| match message {
            CoreMessage::Call(call) => match call.what {
                CallWhat::Tab(it) => (call.call, it.tab, it.command),
                CallWhat::OpenOutside(it) => (call.call, tab(0), BrowserOpen { url: it.url, session: None }.into()),
                other => panic!("{other:?}"),
            },
            other => panic!("{other:?}"),
        };
        self.desk.hears(&mut self.window).into_iter().map(called).collect()
    }
    fn call(&mut self) -> (Count, TabId, Command) {
        let mut calls = self.calls();
        assert_eq!(calls.len(), 1, "{calls:?}");
        calls.remove(0)
    }
    fn answers(&mut self, call: Count, reply: Value) {
        let answer: Final = serde_json::from_value(json!({ "end": "ok", "reply": reply })).unwrap();
        self.desk.answers(&self.window, call, answer);
    }
    fn refuses(&mut self, call: Count, code: ErrorCode) {
        self.desk.answers(&self.window, call, Refusal::new(code, "The window says no."));
    }
    /// `who` asks for it, and it goes to the window, if it does.
    fn asks(&mut self, who: &mut Someone, command: impl Into<Command>) -> Result<Count, ErrorCode> {
        self.desk.asks(who, command);
        match self.desk.answer(who) {
            Heard::Pending => Ok(self.call().0),
            Heard::Refused(code) => Err(code),
            other => panic!("{other:?}"),
        }
    }
    fn users(&mut self, command: impl Into<Command>) -> Vec<Heard> {
        let mut window = self.window.clone();
        self.desk.asks(&mut window, command);
        self.window = window;
        let mut said = self.desk.heard(&mut self.window);
        // (the call can come before the word that it is on its way)
        said.sort_by_key(|it| matches!(it, Heard::Called(_)));
        said
    }
    /// The user does it, and the window answers.
    fn user_does(&mut self, command: impl Into<Command>, reply: Value) -> Heard {
        let said = self.users(command);
        let [Heard::Pending, Heard::Called(call)] = said[..] else { panic!("{said:?}") };
        self.answers(call, reply);
        let [Heard::Finished(end)] = &self.desk.heard(&mut self.window)[..] else { panic!() };
        (**end).clone()
    }
    /// A browser tab of session `n`, whose page is open there: document 1.
    fn opens(&mut self, n: u64, url: &str) -> TabId {
        let mut agent = self.desk.program(Token { session: Some(session(n)), ..for_script() });
        let address = if url.starts_with("file:") { "about:blank" } else { url };
        let call = self.asks(&mut agent, BrowserOpen { url: at(address), session: None }).unwrap();
        self.answers(call, json!({ "tab": "tab_1", "session": "ses_1" }));
        let CoreMessage::Finished(it) = self.desk.hears(&mut agent).remove(0) else { panic!() };
        let tab = it.answer.read::<BrowserOpen>().unwrap().tab;
        self.says(tab, 1, "One", page(url, json!({})));
        tab
    }
    fn says(&mut self, tab: TabId, document: u32, title: &str, page: Value) {
        self.number += 1;
        self.says_as(self.number, tab, document, title, page);
    }
    fn says_as(&mut self, number: u32, tab: TabId, document: u32, title: &str, page: Value) {
        self.reports(json!({ "kind": "page", "tab": tab, "number": number, "document": document, "title": title, "page": page }));
    }
    fn reports(&mut self, what: Value) {
        self.desk.says(&self.window, &ClientMessage::TabReport(serde_json::from_value(json!({ "what": what })).unwrap()));
    }
    fn rows(&mut self) -> Vec<TabRow> {
        assert_eq!(self.calls(), []);
        self.window.views.views().tabs.as_ref().unwrap().0.values().filter(|row| matches!(row.shows, TabShows::Browser(_))).cloned().collect()
    }
    fn row(&mut self, tab: TabId) -> (TabRow, BrowserTab) {
        let row = self.rows().into_iter().find(|row| row.tab == tab).unwrap();
        let TabShows::Browser(page) = row.shows.clone() else { panic!() };
        (row, page)
    }
    fn in_front(&self, n: u64) -> Option<TabId> {
        self.desk.model()[Sessions].sight(session(n), Viewer::Window).unwrap().in_front()
    }
}

#[test]
fn a_tab_belongs_to_the_session_that_asked_for_it() {
    let mut it = Pages::new();
    let mut agent = it.agent(2);
    let call = it.asks(&mut agent, BrowserOpen { url: at("site.example/a"), session: None }).unwrap();
    // The user has gone somewhere else by the time that the window answers, and says there what it likes.
    assert_eq!(it.users(TabFocus { tab: tab(91) }), [Heard::Done]);
    it.answers(call, json!({ "tab": "tab_91", "session": "ses_1" }));
    assert_eq!(it.desk.answer(&mut agent), finished(Heard::Done));
    let row = it.rows().remove(0);
    assert_eq!((row.session, row.opened_by, it.in_front(1), it.in_front(2)), (session(2), Some(AgentId::here(2)), Some(tab(91)), Some(tab(92))), "behind, where its agent is");
    assert_eq!(it.row(row.tab).1.url, "https://site.example/a");
    // It doesn't get into another session, and whoever is in none says which.
    assert_eq!(it.asks(&mut agent, BrowserOpen { url: at("site.example"), session: Some(session(1)) }), Err(OutOfReach));
    let mut script = it.desk.program(for_script());
    assert_eq!(it.asks(&mut script, BrowserOpen { url: at("site.example"), session: None }), Err(NotNow));
    // The user's comes to the front of the session that they name.
    assert_eq!(it.users(BrowserOpen { url: at("localhost:3000"), session: Some(session(1)) })[0], Heard::Pending);
}

/// No answer, a refusal, or one that nobody waits for any more: then there is no tab.
#[test]
fn a_tab_comes_only_with_the_answer_that_somebody_waits_for() {
    let mut it = Pages::new();
    let mut agent = it.agent(2);
    let open = || BrowserOpen { url: at("site.example"), session: None };
    let call = it.asks(&mut agent, open()).unwrap();
    it.refuses(call, Busy);
    assert_eq!(it.desk.answer(&mut agent), finished(Heard::Refused(Busy)));

    let request = it.desk.asks(&mut agent, open());
    let call = it.call().0;
    it.desk.asks(&mut agent, RequestCancel { request });
    it.desk.later(Duration::from_secs(60));
    assert_eq!(it.desk.heard(&mut agent), [Heard::Pending, Heard::Done, finished(Heard::Refused(Interrupted))]);
    it.answers(call, json!({ "tab": "tab_91", "session": "ses_1" }));

    let call = it.asks(&mut agent, open()).unwrap();
    it.desk.later(Duration::from_secs(71));
    assert_eq!(it.desk.answer(&mut agent), finished(Heard::Refused(Interrupted)));
    it.answers(call, json!({ "tab": "tab_91", "session": "ses_1" }));
    assert_eq!(it.rows(), []);
}

/// Who asks for what, what happens before the answer, and what comes of it.
#[test]
fn an_answer_counts_only_for_the_page_that_was_asked_about() {
    const HERE: &str = "https://site.example/a";
    const OTHER: &str = "https://other.example/a";
    type Case = (fn(TabId) -> Command, Option<(u32, &'static str, Value)>, Value, Heard);
    let waited = || json!({ "waited_ms": 5 });
    let cases: [Case; 10] = [
        (read, None, text_of(HERE), Heard::Done),
        (read, Some((1, "https://site.example/b", json!({}))), text_of("https://site.example/b"), Heard::Done),
        (read, Some((2, HERE, json!({}))), text_of(HERE), Heard::Refused(PageChanged)),
        (read, Some((1, OTHER, json!({}))), text_of(HERE), Heard::Refused(PageChanged)),
        (read, None, text_of(OTHER), Heard::Refused(PageChanged)),
        (read, Some((1, HERE, json!({ "taken_over": true }))), text_of(HERE), Heard::Refused(UserHasControl)),
        (click, Some((2, OTHER, json!({}))), after(OTHER, true), Heard::Done),
        (click, Some((2, OTHER, json!({}))), after(OTHER, false), Heard::Refused(PageChanged)),
        (click, Some((1, HERE, json!({ "taken_over": true }))), after(HERE, false), Heard::Refused(UserHasControl)),
        (wait, Some((2, OTHER, json!({}))), waited(), Heard::Done),
    ];
    for (n, (command, happens, reply, end)) in cases.into_iter().enumerate() {
        let mut it = Pages::new();
        let mut agent = it.agent(2);
        let tab = it.opens(2, HERE);
        let call = it.asks(&mut agent, command(tab)).unwrap();
        if let Some((document, url, more)) = happens {
            it.says(tab, document, "", page(url, more));
        }
        it.answers(call, reply);
        assert_eq!(it.desk.answer(&mut agent), finished(end), "case {n}");
    }
    // And not for a tab that is gone.
    let mut it = Pages::new();
    let (mut agent, tab) = (it.agent(2), it.opens(2, HERE));
    let call = it.asks(&mut agent, read(tab)).unwrap();
    assert_eq!(it.users(TabClose { tab, comments: None, unsaved: None }), [Heard::Done]);
    it.answers(call, text_of(HERE));
    assert!(matches!(it.desk.answer(&mut agent), Heard::Finished(end) if matches!(*end, Heard::Refused(_))));
}

#[test]
fn what_the_user_has_is_refused_with_the_word_for_it() {
    let dialog = json!({ "asks": { "asks": "dialog", "ask": "ask_1", "kind": "alert", "message": "Hello", "origin": "https://site.example" } });
    let upload = json!({ "asks": { "asks": "upload", "ask": "ask_1", "files": ["/w/a.md"], "by": "an agent", "origin": "https://site.example" } });
    let permission = json!({ "asks": { "asks": "permission", "ask": "ask_1", "what": ["your location"], "origin": "https://site.example" } });
    let site = "https://site.example/";
    // (what the page is, what comes of reading it, of a click, of waiting there, and of going elsewhere)
    let cases = [
        (site, json!({}), [None; 4]),
        (site, json!({ "taken_over": true }), [Some(UserHasControl); 4]),
        (site, dialog, [Some(Busy); 4]),
        (site, upload, [None, Some(Busy), Some(Busy), Some(Busy)]),
        (site, permission, [None; 4]),
        ("file:///w/notes.html", json!({}), [Some(PageNotAllowed), Some(PageNotAllowed), Some(PageNotAllowed), None]),
    ];
    for (url, more, ends) in cases {
        let mut it = Pages::new();
        let (mut agent, tab) = (it.agent(2), it.opens(2, url));
        it.says(tab, 1, "", page(url, more.clone()));
        for (command, end) in [read(tab), click(tab), wait(tab), BrowserNavigate { tab, url: at(site) }.into()].into_iter().zip(ends) {
            let said = format!("{command:?} with {more}");
            assert_eq!(it.asks(&mut agent, command.clone()).err(), end, "{said}");
            assert_eq!(it.users(command)[0], Heard::Pending, "{said}, by the user");
        }
    }
    // A field for a password only the window knows, and its word for it reaches whoever asked. Nobody says the text again.
    let mut it = Pages::new();
    let (mut agent, tab) = (it.agent(2), it.opens(2, site));
    let types = BrowserType { tab, text: Text::new("typed-text").unwrap(), selector: None, clear: None, submit: None };
    let call = it.asks(&mut agent, types).unwrap();
    it.refuses(call, SensitiveField);
    let said = format!("{:?}", it.desk.hears(&mut agent));
    assert!(said.contains("SensitiveField") && !said.contains("typed-text"), "{said}");
    // The user takes it over, and that counts before the window has said so. Then they hand it back.
    for (on, end) in [(true, Some(UserHasControl)), (false, None)] {
        assert_eq!(it.user_does(BrowserTakeOver { tab, on }, json!({})), Heard::Done);
        assert_eq!(it.asks(&mut agent, read(tab)).err(), end);
    }
}

/// In whatever order three reports come, the one with the highest number holds, and one that comes twice changes nothing.
#[test]
fn a_report_never_takes_the_place_of_a_newer_one() {
    for order in [[1, 2, 3], [1, 3, 2], [2, 1, 3], [2, 3, 1], [3, 1, 2], [3, 2, 1]] {
        let mut it = Pages::new();
        let tab = it.opens(1, "https://site.example/");
        for n in order.into_iter().chain(order) {
            it.says_as(10 + n, tab, 1, &format!("title {n}"), page(&format!("https://site.example/{n}"), json!({ "loading": n != 3 })));
        }
        let (row, page) = it.row(tab);
        assert_eq!((row.title.as_str(), page.url.as_str(), page.loading), ("title 3", "https://site.example/3", false), "{order:?}");
        // Whoever else leaves takes no page along.
        let script = it.desk.program(for_script());
        it.desk.leaves(&script);
        assert_eq!(it.row(tab).1.page, PageState::Open);
        // Another window counts from the beginning, also if the one before is still there when it comes.
        it.window = it.desk.window_of(program(101)).unwrap();
        it.looks();
        assert_eq!(it.row(tab).1.page, PageState::Unloaded, "the page went with its window");
        it.says_as(1, tab, 1, "anew", page_at("https://site.example/new"));
        assert_eq!(it.row(tab).0.title.as_str(), "anew");
    }
}

#[test]
fn a_page_is_told_without_what_it_has_no_right_to_say() {
    let mut it = Pages::new();
    let tab = it.opens(1, "https://site.example/");
    let secret = format!("https://{NAME}site.example/a?q=1#part");
    let blocked = json!({ "popup": { "ask": "ask_1", "url": secret } });
    it.says(tab, 1, &format!("Two\nlines \u{202e}{}", "x".repeat(600)), page(&secret, blocked));
    let (row, page) = it.row(tab);
    assert_eq!((page.url.as_str(), page.popup.unwrap().url.as_str()), ("https://site.example/a?q=1#part", "https://site.example/a?q=1#part"));
    assert!(row.title.as_str().starts_with("Two lines x") && row.title.as_str().ends_with('…') && row.title.as_str().chars().count() <= 512, "{}", row.title);
    // A page without a title goes by its address, and one that is loaded no more keeps what it had.
    it.says(tab, 1, "", page_at("https://site.example/b"));
    assert_eq!(it.row(tab).0.title.as_str(), "site.example/b");
    it.says(tab, 1, "", page_at(""));
    assert_eq!(it.row(tab).1.url, "https://site.example/b");
    // What the page calls itself is in no sentence of Deckhand's, and in an answer its address has no name either.
    let mut agent = it.agent(1);
    let row = json!({ "seq": 1, "method": "GET", "url": secret, "kind": "document", "done": true });
    let network = json!({ "entries": [row], "next": 2, "recording": { "on": true, "began_now": false, "seconds": 300 } });
    let answers = [(read(tab), text_of(&secret)), (click(tab), after(&secret, false)), (BrowserNetwork { tab, after: None, limit: None }.into(), network)];
    for (command, reply) in answers {
        let call = it.asks(&mut agent, command).unwrap();
        it.answers(call, reply);
        let said = format!("{:?}", it.desk.hears(&mut agent));
        assert!(said.contains("https://site.example/a?q=1") && !said.contains(NAME), "{said}");
    }
}

/// After a start the tab is there with its address, its title and who opened it. Nobody loads its page until somebody looks.
#[test]
fn a_tab_comes_back_without_its_page() {
    let mut it = Pages::new();
    let mut agent = it.agent(2);
    let call = it.asks(&mut agent, BrowserOpen { url: at("https://site.example/"), session: None }).unwrap();
    it.answers(call, json!({ "tab": "tab_1", "session": "ses_1" }));
    let tab = it.rows()[0].tab;
    let more = json!({ "per_cent_zoom": 150, "can_go_back": true, "find": { "text": "sought", "matches": 1, "active": 1 }, "error": "went wrong" });
    it.says(tab, 4, "One", page("https://site.example/a?q=1", more));
    let stored = |it: &Pages| it.desk.there.0.borrow().store.iter().filter(|((table, _), _)| *table == "browser_pages").map(|(_, row)| serde_json::from_str::<Value>(row).unwrap()).collect::<Vec<_>>();
    assert_eq!(stored(&it), [json!({ "address": "https://site.example/a?q=1", "title": "One", "opened_by": "agt_2" })]);

    it.desk.restart(Ends::Killed);
    it.window = it.desk.window();
    it.looks();
    let (row, page) = it.row(tab);
    assert_eq!((row.title.as_str(), row.opened_by, row.session), ("One", Some(AgentId::here(2)), session(2)));
    assert_eq!((page.url.as_str(), page.page, page.per_cent_zoom, page.can_go_back), ("https://site.example/a?q=1", PageState::Unloaded, 100, None));
    assert_eq!(it.users(BrowserBack { tab }), [Heard::Refused(NotNow)], "where it has been is gone");
    // Whoever reads it has it loaded, and the first thing that is said of it is no other page.
    let mut agent = it.agent(2);
    let call = it.asks(&mut agent, read(tab)).unwrap();
    it.says(tab, 1, "One", page_at("https://site.example/a?q=1"));
    it.answers(call, text_of("https://site.example/a?q=1"));
    assert_eq!(it.desk.answer(&mut agent), finished(Heard::Done));
    // It goes for good with its tab.
    it.users(TabClose { tab, comments: None, unsaved: None });
    assert_eq!((stored(&it), it.rows()), (vec![], vec![]));
}

#[test]
fn a_page_that_a_page_opens_belongs_to_its_opener() {
    let mut it = Pages::new();
    let (opener, other) = (it.opens(2, "https://site.example/"), it.opens(2, "https://other.example/"));
    assert_eq!(it.users(TabFocus { tab: opener }), [Heard::Done]);
    assert_eq!(it.users(TabFocus { tab: tab(91) }), [Heard::Done]);
    let popup = |url: &str, more: Value| {
        let mut what = json!({ "kind": "popup", "opener": opener, "url": url });
        what.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        what
    };
    // It comes at once, right of its opener, and the window hears which tab it is.
    it.reports(popup("https://popup.example/", json!({})));
    let (call, new, command) = it.call();
    assert_eq!(command, BrowserOpen { url: at("https://popup.example/"), session: Some(session(2)) }.into());
    assert_eq!((it.row(new).0.session, it.in_front(2), it.in_front(1)), (session(2), Some(new), Some(tab(91))));
    let strip = |it: &Pages| {
        let layout = it.desk.model()[Sessions].layout(session(2)).unwrap().into_owned();
        layout.strip(layout.pane_of(opener).unwrap()).collect::<Vec<_>>()
    };
    assert_eq!(strip(&it), [tab(92), opener, new, other]);
    it.answers(call, json!({ "tab": new, "session": "ses_2" }));
    // What was to open behind does, and so does what an agent's click has opened.
    it.reports(popup("https://popup.example/2", json!({ "background": true })));
    it.call();
    it.says(opener, 1, "", page("https://site.example/", json!({ "agent": "agt_2", "doing": "clicks" })));
    it.reports(popup("https://popup.example/3", json!({})));
    let by_agent = it.call().1;
    assert_eq!((it.in_front(2), it.row(by_agent).0.opened_by), (Some(new), Some(AgentId::here(2))));
    // Nobody on the web leads to a file here. A page that is a file does.
    it.reports(popup("file:///w/a.html", json!({})));
    assert_eq!((it.calls(), it.rows().len()), (vec![], 5));
    it.says(opener, 2, "", page_at("file:///w/index.html"));
    it.reports(popup("file:///w/a.html", json!({})));
    assert!(it.calls().len() == 1 && it.rows().len() == 6);
}

/// The user answers one question of a page, and never the next one.
#[test]
fn an_answer_to_a_page_goes_to_the_question_that_was_seen() {
    let mut it = Pages::new();
    let tab = it.opens(1, "https://site.example/");
    let blocked = |ask: &str, url: &str| page("https://site.example/", json!({ "popup": { "ask": ask, "url": url } }));
    let opens = |ask: &str| BrowserAnswerPopup { tab, ask: ask.parse().unwrap(), open: true };
    it.says(tab, 1, "", blocked("ask_1", "https://popup.example/"));
    assert_eq!(it.users(opens("ask_2")), [Heard::Refused(Gone)]);
    // Another one is blocked before the window has answered: that one stays.
    let [Heard::Pending, Heard::Called(call)] = it.users(opens("ask_1"))[..] else { panic!() };
    it.says(tab, 1, "", blocked("ask_2", "file:///w/a.html"));
    it.answers(call, json!({}));
    let mut window = it.window.clone();
    assert_eq!(it.desk.answer(&mut window), finished(Heard::Done));
    it.window = window;
    assert_eq!((it.rows().len(), it.row(tab).1.popup.unwrap().ask), (2, "ask_2".parse().unwrap()));
    assert_eq!(it.users(opens("ask_2")), [Heard::Refused(PageNotAllowed)]);
    let leaves = BrowserAnswerPopup { open: false, ..opens("ask_2") };
    assert_eq!((it.user_does(leaves.clone(), json!({})), it.users(leaves)), (Heard::Done, vec![Heard::Refused(Gone)]), "each is answered once");

    let asks = json!({ "asks": { "asks": "dialog", "ask": "ask_3", "kind": "confirm", "message": "Sure?", "origin": "https://site.example" } });
    it.says(tab, 1, "", page("https://site.example/", asks));
    let answer = |ask: &str| BrowserAnswerDialog { tab, ask: ask.parse().unwrap(), accept: true, text: None };
    assert_eq!(it.users(answer("ask_2")), [Heard::Refused(Gone)]);
    assert_eq!((it.user_does(answer("ask_3"), json!({})), it.users(answer("ask_3"))), (Heard::Done, vec![Heard::Refused(Gone)]));
}

/// The core sends on what the window can do, and refuses the rest itself. Atlas's pages are for the user, who hears of files only here.
#[test]
fn a_command_finds_its_page_and_only_its_user() {
    let mut it = Pages::new();
    let download = json!({ "download": "dl_1", "name": "a.zip", "received": 1, "done": true, "path": "/w/secret-place/a.zip" });
    let tab = it.opens(1, "https://site.example/");
    it.says(tab, 1, "", page("file:///w/secret-place/x.html", json!({ "can_go_back": true, "can_go_forward": false, "downloads": [download] })));
    assert_eq!((it.user_does(BrowserBack { tab }, json!({})), it.users(BrowserForward { tab })), (Heard::Done, vec![Heard::Refused(NotNow)]));
    let of = |n: u64| BrowserDownload { download: DownloadId::here(n), action: DownloadAction::Reveal };
    assert_eq!((it.user_does(of(1), json!({})), it.users(of(2))), (Heard::Done, vec![Heard::Refused(NotFound)]));
    assert_eq!(it.users(BrowserReload { tab: self::tab(91) }), [Heard::Refused(WrongKind)], "a shell");
    let mut browser = it.desk.browser();
    it.desk.watch(&mut browser, &[ViewName::Tabs]);
    let shown = format!("{:?}", browser.views.views().tabs);
    assert!(shown.contains("x.html") && !shown.contains("secret-place"), "{shown}");
    assert!(it.row(tab).1.downloads.unwrap()[0].path.is_some());

    let mut atlas = None;
    it.desk.does(|cx| {
        // (sessions 1 and 2 were put there by hand)
        for _ in 0..2 {
            cx.new_id::<Session>();
        }
        atlas = Some(sessions::begin(cx, true));
    });
    let open = BrowserOpen { url: at("site.example"), session: atlas };
    it.desk.may(2, Level::Free, Some(Reach::AllLocal));
    let mut agent = it.desk.program(Token { session: Some(session(2)), ..for_agent(2) });
    assert_eq!((it.asks(&mut agent, open.clone()), it.users(open)[0].clone()), (Err(UserOnly), Heard::Pending));
}

/// What is asked of a page, as it is, and what the window answers if it isn't only that it was done.
fn each_command(tab: TabId) -> Vec<(Value, Value)> {
    let (log, done) = (json!({ "entries": [], "next": 1, "recording": { "on": true, "began_now": true, "seconds": 300 } }), json!({}));
    let page = after("https://site.example/", false);
    let with = |more: Value| page.as_object().unwrap().iter().filter(|(key, _)| *key == "page").map(|(key, it)| (key.clone(), it.clone())).chain(more.as_object().unwrap().clone()).collect::<Value>();
    let picture = json!({ "path": "/w/tmp/a.png", "width": 1, "height": 1, "bytes": 1, "scale": 1.0, "rect": { "x": 0.0, "y": 0.0, "w": 1.0, "h": 1.0 }, "on_screen": false });
    let at = json!({ "kind": "selector", "selector": "a" });
    [
        ("navigate", json!({ "url": "https://site.example/" }), &done),
        ("reload", json!({}), &done),
        ("stop", json!({}), &done),
        ("read", json!({ "mode": "text", "max_chars": 9 }), &text_of("https://site.example/")),
        ("screenshot", json!({}), &picture),
        ("wait", json!({ "until": { "kind": "text", "text": "Done" }, "timeout_ms": 500 }), &json!({ "waited_ms": 5 })),
        ("console", json!({ "limit": 3 }), &log),
        ("network", json!({ "after": 3 }), &log),
        ("click", json!({ "at": at, "double": true }), &page),
        ("hover", json!({ "at": at }), &page),
        ("type", json!({ "text": "a", "submit": true }), &with(json!({ "chars": 1, "submitted": true }))),
        ("press", json!({ "keys": "Shift+Tab" }), &with(json!({ "pressed": 1 }))),
        ("scroll", json!({ "dy": 5.0 }), &with(json!({ "scrolled_to": { "x": 0.0, "y": 5.0 }, "moved": true }))),
        ("select", json!({ "selector": "a", "option": { "by": "label", "label": "One" } }), &with(json!({ "chosen": "One" }))),
        ("upload", json!({ "selector": "a", "paths": ["/w/a.md"] }), &with(json!({ "files": ["a.md"] }))),
        ("zoom", json!({ "step": "in" }), &done),
        ("find", json!({ "text": "sought", "back": true }), &done),
        ("find_close", json!({}), &done),
        ("edit", json!({ "action": "copy" }), &done),
        ("devtools", json!({}), &done),
        ("open_outside", json!({}), &done),
        ("stop_agent", json!({}), &done),
        ("take_over", json!({ "on": false }), &done),
    ]
    .into_iter()
    .map(|(name, mut command, reply)| {
        command.as_object_mut().unwrap().extend([("type".into(), format!("browser.{name}").into()), ("tab".into(), json!(tab))]);
        (command, reply.clone())
    })
    .collect()
}

/// With this machine's window each goes to it as one call, and its answer comes back. Without it nobody waits, and the core still knows its
/// tabs.
#[test]
fn pages_need_the_window_of_this_machine() {
    let mut it = Pages::new();
    let tab = it.opens(2, "https://site.example/");
    let each = each_command(tab);
    let read = |command: &Value| serde_json::from_value::<Command>(command.clone()).unwrap();
    for (command, reply) in &each {
        let mut window = it.window.clone();
        it.desk.asks(&mut window, read(command));
        let said = it.desk.hears(&mut window);
        it.window = window;
        let calls: Vec<_> = said.iter().filter_map(|it| if let CoreMessage::Call(call) = it { Some((call.call, &call.what)) } else { None }).collect();
        let [(call, CallWhat::Tab(asked))] = calls[..] else { panic!("{command}: {said:?}") };
        assert_eq!((asked.tab, &asked.command, &asked.by), (tab, &read(command), &Caller::UserHere {}));
        it.answers(call, reply.clone());
        let [CoreMessage::Finished(end)] = &it.desk.hears(&mut it.window)[..] else { panic!("{command}") };
        assert_eq!(serde_json::to_value(&end.answer).unwrap(), json!({ "end": "ok", "reply": reply }), "{command}");
    }

    let mut agent = it.agent(2);
    it.asks(&mut agent, self::read(tab)).unwrap();
    let window = it.window.clone();
    it.desk.leaves(&window);
    assert_eq!(it.desk.answer(&mut agent), finished(Heard::Refused(NoWindow)), "at once");
    let opens = json!({ "type": "browser.open", "url": "https://site.example/" });
    // (from `zoom` on they are the user's)
    let agents: Vec<_> = [opens].into_iter().chain(each.into_iter().map(|(command, _)| command)).take_while(|command| command["type"] != "browser.zoom").collect();
    let mut all = |it: &mut Pages, code| {
        for command in &agents {
            it.desk.asks(&mut agent, read(command));
            assert_eq!(it.desk.answer(&mut agent), Heard::Refused(code), "{command}");
        }
        it.desk.asks(&mut agent, BrowserTabs { which: None });
        let tabs = it.desk.reply::<BrowserTabs>(&mut agent).tabs;
        assert!(matches!(&tabs[..], [row] if row.tab == tab && row.page == PageState::Unloaded && !row.on_screen), "{tabs:?}");
    };
    all(&mut it, NoWindow);
    // A paired browser is shown what the core knows. It has no pages itself.
    let mut browser = it.desk.browser();
    all(&mut it, BrowserNotHere);
    assert!(it.desk.hears(&mut browser).is_empty());
}

/// What a page says goes to whoever asked, and to nobody else: no other client, no list, and not into the store.
#[test]
fn what_is_read_is_the_readers_alone() {
    let mut it = Pages::new();
    let (mut agent, mut other, tab) = (it.agent(2), it.agent(1), it.opens(2, "https://site.example/"));
    it.desk.says(&other, &ClientMessage::EventsSubscribe(serde_json::from_value(json!({})).unwrap()));
    let call = it.asks(&mut agent, read(tab)).unwrap();
    it.answers(call, text_of("https://site.example/"));
    assert_eq!(it.desk.answer(&mut agent), finished(Heard::Done));
    let entries = json!({ "entries": [{ "seq": 1, "level": "info", "text": "what-it-says" }], "next": 2, "recording": { "on": true, "began_now": false, "seconds": 300 } });
    let call = it.asks(&mut agent, BrowserConsole { tab, after: None, limit: None }).unwrap();
    it.answers(call, entries);
    assert_eq!(it.desk.answer(&mut agent), finished(Heard::Done));
    // Nor does anybody hear what stands in an address that somebody goes to.
    it.users(BrowserNavigate { tab, url: at(&format!("https://{NAME}site.example/?code=c0de")) });
    let heard = format!("{:?}{:?}", it.desk.hears(&mut other), it.window.views.views());
    assert!(["what-it-says", NAME, "c0de"].iter().all(|text| !heard.contains(text)) && !format!("{:?}", it.desk.there.0.borrow().store).contains("what-it-says"), "{heard}");
    // Another session's page isn't for this agent at all.
    assert_eq!(it.asks(&mut other, read(tab)), Err(OutOfReach));
    it.desk.asks(&mut other, BrowserTabs { which: Some(OrAll::ALL) });
    assert_eq!(it.desk.answer(&mut other), Heard::Refused(OutOfReach));
    // Which of its logs are kept, the window says.
    it.says(tab, 1, "", page("https://site.example/", json!({ "recording": ["console"] })));
    it.desk.asks(&mut agent, BrowserTabs { which: None });
    assert_eq!(it.desk.reply::<BrowserTabs>(&mut agent).tabs[0].recording, [PageLog::Console]);
}

/// (whose, the link, whether the user wants it outside, and where it goes: a tab beside, the user's own browser, or nowhere)
#[test]
fn a_terminals_link_opens_where_it_can_do_no_harm() {
    let far: TabId = "tab_5@0707070707070707".parse().unwrap();
    let site = "https://site.example/";
    for (from, url, outside, end) in [
        (tab(92), site, false, Ok(true)),
        (tab(92), site, true, Ok(false)),
        (tab(92), "mailto:ann@site.example", false, Ok(false)),
        (far, site, false, Ok(false)),
        (tab(92), "javascript:alert(1)", false, Err(PageNotAllowed)),
        (tab(92), "file:///w/a.html", false, Err(PageNotAllowed)),
    ] {
        let mut it = Pages::new();
        let said = it.users(TerminalOpenLink { tab: from, url: at(url), outside: Some(outside) });
        let Ok(is_tab) = end else {
            assert_eq!(said, [Heard::Refused(end.unwrap_err())], "{url}");
            continue;
        };
        let [Heard::Pending, Heard::Called(call)] = said[..] else { panic!("{said:?}") };
        it.answers(call, if is_tab { json!({ "tab": "tab_1", "session": "ses_1" }) } else { json!({}) });
        it.desk.hears(&mut it.window);
        assert_eq!(it.rows().iter().map(|row| row.session).collect::<Vec<_>>(), if is_tab { vec![session(2)] } else { vec![] }, "{from} {url} {outside}");
    }
}

/// v1's cases, and what they missed.
#[test]
fn what_somebody_types_becomes_an_address() {
    for (text, want) in [
        ("https://site.example/a?b#c", "https://site.example/a?b#c"),
        ("  HTTP://Site.example  ", "HTTP://Site.example"),
        ("file:///w/x.html", "file:///w/x.html"),
        ("About:Blank", "about:blank"),
        ("docs.site.example/x?q=1", "https://docs.site.example/x?q=1"),
        ("site.example/?next=http://x.example", "https://site.example/?next=http://x.example"),
        ("site.example:8443/x", "https://site.example:8443/x"),
        ("8.8.8.8", "https://8.8.8.8"),
        ("bücher.example", "https://bücher.example"),
        ("localhost", "http://localhost"),
        ("app.localhost:5173", "http://app.localhost:5173"),
        ("127.0.0.1:8080", "http://127.0.0.1:8080"),
        ("127.site.example", "https://127.site.example"),
        ("[::1]:9000/x", "http://[::1]:9000/x"),
        ("[2001:db8::1]", "https://[2001:db8::1]"),
        ("192.168.1.20:8080/x", "http://192.168.1.20:8080/x"),
        ("100.101.102.103:3001", "http://100.101.102.103:3001"),
        ("NUC:3001/x", "http://NUC:3001/x"),
        ("nuc/", "http://nuc/"),
    ] {
        assert_eq!(typed(text).unwrap().as_str(), want, "{text}");
    }
    let named = format!("{NAME}site.example");
    let refused =
        ["how to bake bread", "word", "a.b1", "a.c", ".site.example", "site.example.", "host:port", "host:123456", "-nuc:3001", "nu_c:3001", "nuc:", "[::1", "1.2.3.4x", "https://", "un_der.example"];
    let schemes = ["javascript:alert(1)", "data:text/html,x", "about:config", "chrome://settings", "ftp://site.example", "view-source:https://site.example"];
    for text in refused.into_iter().chain(schemes).chain([&*named, "127.0.0.1@evil.example", "https://si\u{202e}te.example"]) {
        assert!(typed(text).is_err(), "{text}");
    }
}

#[test]
fn an_address_is_told_without_a_name_and_a_password() {
    let site = |before: &str, after: &str| (format!("https://{before}site.example{after}"), format!("https://site.example{after}"));
    let same = |url: &str| (url.to_string(), url.to_string());
    let long = "x".repeat(70_000);
    let cases = [
        site(NAME, "/a?q=1#f"),
        site("ann@", ":3000/"),
        site(&[NAME, NAME].concat(), "?x"),
        same("https://site.example/p@th?x=a@b.example"),
        same("about:blank"),
        (format!("https://{NAME}Site.example/{long}"), "https://site.example".into()),
        (format!("data:text/html,{long}"), "data:".into()),
        (format!("https://{long}/"), "about:blank".into()),
    ];
    for (url, want) in cases {
        assert_eq!(told(&url), want, "{}", &url[..url.len().min(80)]);
    }
}
