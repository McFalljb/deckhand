//! Contract of the two sockets. The native window is a Desk client, the program speaks actual v1 bytes.
use super::*;
use crate::{
    engine::{Event, LinkId, io::Lives, outbox::Sending},
    policy,
    workspace::testing::{adds, files},
};
use deckhand_protocol::{
    activity::Exit,
    agent::Confinement,
    command::{CommandArgs, desk::TabReply},
    json::Json,
    message::{AppStarts, ToApp, read_command, write},
    number::Positive,
    text::{AppLine, Line, Secret, SomeLine},
    view::{AppState, AppTab},
};

const ROOT: &str = "/work/game";
const LIST: &str = "/work/game/.deckhand/apps.json";
const GAME: &str = r#"{"apps":[{"name":"game","argv":["play","--quiet"]}]}"#;
const APP: LinkId = LinkId(71);
fn listed(name: &str) -> AppOpen {
    AppOpen { app: AppChoice::Listed(ListedApp { name: SomeLine::new(name).unwrap() }), session: None, title: None }
}
fn once() -> AppOpen {
    AppOpen { app: AppChoice::OneOff(OneOffApp { argv: vec!["preview".into()], folder: None }), session: None, title: None }
}
fn method(tab: TabId) -> AppCall {
    AppCall { tab, method: "tab.describe".into(), params: None, timeout_ms: None }
}
fn setup() -> (Pages, Someone) {
    let mut p = Pages::new();
    files(&p.desk).put(LIST, GAME);
    p.at(ROOT);
    let agent = p.agent(1);
    let id = program(200);
    p.desk.there.0.borrow_mut().runs.insert(id);
    p.desk.there.0.borrow_mut().processes.push(Lives { id, parent: 1, group: 200, cpu: None });
    (p, agent)
}
impl Pages {
    fn at(&mut self, folder: &str) {
        files(&self.desk).folder(folder);
        self.desk.does(|cx| sessions::works_in(cx, session(1), OpenIn { folder: Place::new(folder).unwrap(), project: None, alone: false }));
    }
    fn finish<C: CommandArgs>(&mut self, who: &mut Someone) -> Result<C::Reply, Refusal> {
        let said = self.desk.hears(who);
        let [CoreMessage::Finished(it)] = &said[..] else { panic!("{said:?}") };
        it.answer.clone().read::<C>()
    }
    fn apps(&mut self, who: &mut Someone) -> Result<Vec<AppRow>, Refusal> {
        self.desk.asks(who, AppList { session: None });
        assert_eq!(self.desk.answer(who), Heard::Pending);
        self.desk.works("Lists");
        self.finish::<AppList>(who).map(|it| it.apps)
    }
    fn refused(&mut self, who: &mut Someone, what: impl Into<Command>) -> ErrorCode {
        self.desk.asks(who, what);
        let said = self.desk.answer(who);
        let Heard::Refused(code) = said else { panic!("{said:?}") };
        assert!(self.calls().is_empty());
        code
    }
    fn opening(&mut self, who: &mut Someone, command: AppOpen) -> (Count, TabId) {
        self.desk.asks(who, command);
        assert_eq!(self.desk.answer(who), Heard::Pending);
        self.desk.works("Resolve");
        let (call, tab, Command::AppOpen(open)) = self.call() else { panic!() };
        let AppChoice::OneOff(actual) = open.app else { panic!("the window never resolves a name") };
        let row = self.app(tab);
        assert_eq!((row.argv, row.folder), (actual.argv, actual.folder));
        assert_eq!(row.state, AppState::Starting);
        (call, tab)
    }
    fn starts(&mut self, tab: TabId, attempt: u32) {
        self.desk.says(&self.window, &ClientMessage::AppStarts(AppStarts { tab, attempt: attempt.into() }));
    }
    fn env(&mut self, tab: TabId, attempt: u32) -> Secret {
        self.starts(tab, attempt);
        let said = self.desk.hears(&mut self.window);
        let [CoreMessage::AppEnv(env)] = &said[..] else { panic!("{said:?}") };
        assert_eq!((env.tab, env.attempt), (tab, attempt.into()));
        assert!(!env.env["DECKHAND_SOCKET"].reveal().is_empty());
        env.env["DECKHAND_TOKEN"].clone()
    }
    fn opened(&mut self, who: &mut Someone, command: AppOpen) -> (TabId, Secret) {
        let (call, tab) = self.opening(who, command);
        let secret = self.env(tab, 1);
        self.desk.answers(&self.window, call, Final::ok::<AppOpen>(&TabReply { tab, session: session(1) }));
        assert_eq!(self.finish::<AppOpen>(who).unwrap().tab, tab);
        (tab, secret)
    }
    fn app(&self, tab: TabId) -> AppTab {
        let TabShows::App(row) = &self.window.views.views().tabs.as_ref().unwrap().0[&tab].shows else { panic!() };
        row.clone()
    }
    fn news(&mut self, tab: TabId, attempt: u32, more: Value) {
        let mut what = json!({"kind":"app","tab":tab,"attempt":attempt,"state":"running"});
        what.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        self.reports(what)
    }
    fn door(&mut self, tab: TabId, attempt: u32) {
        self.news(tab, attempt, json!({"door":{"service":"door","key":"key","device":4294969123_u64,"fps":120,"scale":2.0}}))
    }
    fn pid(&mut self, tab: TabId, attempt: u32) {
        self.news(tab, attempt, json!({"pid":200}));
        self.desk.works("Identify");
    }
    fn app_says(&mut self, link: LinkId, line: &str) {
        self.desk.turn(Event::Said { link, bytes: line.as_bytes().to_vec() })
    }
    fn window_says(&mut self, tab: TabId, attempt: u32, line: &str) {
        self.desk.says(&self.window, &ClientMessage::AppLine(ToApp { tab, attempt: attempt.into(), line: AppLine::new(line).unwrap() }))
    }
    fn live(&mut self, who: &mut Someone) -> TabId {
        let (tab, token) = self.opened(who, once());
        self.door(tab, 1);
        self.pid(tab, 1);
        self.desk.app_says_hello(APP, &token);
        assert!(matches!(self.desk.hears(&mut self.window)[..],[CoreMessage::AppLink(ref it)] if it.up && it.tab==tab));
        assert_eq!(self.desk.lines(APP)[0]["result"]["ok"], true);
        tab
    }
    fn confine(&mut self, confinement: Confinement, shell: bool) {
        self.desk.does(|cx| {
            let id = AgentId::here(1);
            let mut origin = policy::origin(cx.model, &id).unwrap().clone();
            origin.confinement = confinement;
            origin.shell = shell;
            policy::begins(cx, id, origin).unwrap();
        });
    }
}
#[test]
fn lists_stop_at_the_outer_project_and_nearest_names_win() {
    let (mut p, mut who) = setup();
    let disk = files(&p.desk);
    disk.put("/work/.deckhand/apps.json", r#"{"apps":[{"name":"outer","argv":["preview"],"cwd":"out"},{"name":"game","argv":["wrong"]}]}"#);
    disk.folder("/work/out");
    disk.put("/.deckhand/apps.json", "not JSON");
    disk.put("/work/game/sub/.deckhand/apps.json", r#"{"apps":[{"name":"first","argv":["local"]}]}"#);
    p.at("/work/game/sub");
    assert_eq!(p.apps(&mut who).unwrap().len(), 1, "no project: this folder only");
    adds(&mut p.desk, &mut p.window, "/work").unwrap();
    adds(&mut p.desk, &mut p.window, ROOT).unwrap();
    let rows = p.apps(&mut who).unwrap();
    assert_eq!(rows.iter().map(|it| (it.name.as_str(), it.folder.as_str())).collect::<Vec<_>>(), [("first", "/work/game/sub"), ("game", ROOT), ("outer", "/work")]);
    assert_eq!(rows[1].argv, ["play", "--quiet"]);
    let (tab, _) = p.opened(&mut who, listed("outer"));
    assert_eq!(p.app(tab).folder.unwrap().as_str(), "/work/out");
    p.opened(&mut who, once());
    assert_eq!(p.apps(&mut who).unwrap(), rows, "one-off writes no list");
    p.desk.asks(&mut who, listed("missing"));
    assert_eq!(p.desk.answer(&mut who), Heard::Pending);
    p.desk.works("Resolve");
    let why = p.finish::<AppOpen>(&mut who).unwrap_err();
    assert_eq!(why.code(), NotFound);
    assert!(why.message().contains("first, game, outer"));
    assert!(p.calls().is_empty());
}
#[test]
fn only_a_regular_bounded_project_list_can_start_a_program() {
    for bad in ["link", "linked folder", "folder", "pipe", "large", "bad shape", "duplicate", "broken"] {
        let (mut p, mut who) = setup();
        let disk = files(&p.desk);
        p.at("/test");
        let path = "/test/.deckhand/apps.json";
        match bad {
            "link" => disk.link(path, LIST),
            "linked folder" => disk.link("/test/.deckhand", "/work/game/.deckhand"),
            "folder" => disk.folder(path),
            "pipe" => disk.pipe(path),
            "large" => disk.put(path, GAME.to_owned() + &" ".repeat(262145 - GAME.len())),
            "bad shape" => disk.put(path, "[]"),
            "duplicate" => disk.put(path, r#"{"apps":[],"apps":[]}"#),
            _ => disk.put(path, "{"),
        }
        assert!(p.apps(&mut who).unwrap().is_empty(), "{bad}");
        p.desk.asks(&mut who, listed("game"));
        assert_eq!(p.desk.answer(&mut who), Heard::Pending);
        p.desk.works("Resolve");
        assert_eq!(p.finish::<AppOpen>(&mut who).unwrap_err().code(), NotFound, "{bad}");
        assert!(p.calls().is_empty());
    }
    let (mut p, mut who) = setup();
    let good = json!({"apps":[{"name":"x".repeat(81),"argv":["long"]},{"name":"é".repeat(80),"argv":["ok"]},null,{"name":"bad","argv":[false]}]}).to_string();
    let bytes = good.len();
    files(&p.desk).put(LIST, good + &" ".repeat(262144 - bytes));
    let apps = p.apps(&mut who).unwrap();
    assert_eq!(apps.len(), 1);
    assert_eq!(apps[0].argv, ["ok"]);
}
#[test]
fn a_broken_ancestor_list_cannot_hide_an_inner_project() {
    let (mut p, mut who) = setup();
    adds(&mut p.desk, &mut p.window, "/work").unwrap();
    adds(&mut p.desk, &mut p.window, ROOT).unwrap();
    files(&p.desk).put("/work/.deckhand/apps.json", "{");
    let rows = p.apps(&mut who).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].name.as_str(), "game");
    let (tab, _) = p.opened(&mut who, listed("game"));
    assert_eq!(p.app(tab).argv, ["play", "--quiet"]);
}
#[test]
fn the_original_launch_controls_restart_even_after_the_list_changes() {
    let (mut p, mut who) = setup();
    let before = p.in_front(1);
    let (listed_tab, _) = p.opened(&mut who, listed("game"));
    let (other, _) = p.opened(&mut who, AppOpen { title: Some(Line::cleaned(&format!("  ev\u{202e}il\nline\u{1b}{}", "é".repeat(90)))), ..once() });
    assert_eq!(p.in_front(1), before);
    let rows = &p.window.views.views().tabs.as_ref().unwrap().0;
    let title = rows[&other].title.as_str();
    assert!(title.starts_with("evil line"), "{title}");
    assert_eq!(title.chars().count(), 80);
    assert_eq!(rows[&listed_tab].title.as_str(), "game");
    files(&p.desk).put(LIST, r#"{"apps":[{"name":"game","argv":["preview"]}]}"#);
    p.confine(Confinement::Sandboxed, true);
    assert_eq!(p.refused(&mut who, AppRestart { tab: other }), UserOnly);
    let call = p.asks(&mut who, AppRestart { tab: listed_tab }).unwrap();
    assert_eq!(p.app(listed_tab).argv, ["play", "--quiet"]);
    assert_eq!(p.app(listed_tab).folder.unwrap().as_str(), ROOT);
    p.env(listed_tab, 2);
    p.answers(call, json!({}));
    assert_eq!(p.desk.answer(&mut who), finished(Heard::Done));
}
#[test]
fn confinement_can_only_narrow_the_app_capability() {
    for (confined, shell, listed_ok, one_off) in [
        (Confinement::None, true, true, true),
        (Confinement::Sandboxed, true, true, false),
        (Confinement::ReadOnly, true, false, false),
        (Confinement::NotKnown, true, false, false),
        (Confinement::None, false, false, false),
    ] {
        let (mut p, mut who) = setup();
        p.confine(confined, shell);
        for (command, allowed) in [(listed("game"), listed_ok), (once(), one_off)] {
            if allowed {
                p.opened(&mut who, command);
            } else {
                assert_eq!(p.refused(&mut who, command), UserOnly, "{confined:?} {shell}")
            }
        }
    }
}

#[test]
fn the_hello_precedes_every_input_in_all_six_orders() {
    const KEY: &str = r#"{"v":1,"type":"input","event":"key","key":"a"}"#;
    for order in ["hpd", "hdp", "phd", "pdh", "dhp", "dph"] {
        let (mut p, mut who) = setup();
        let (call, tab) = p.opening(&mut who, once());
        let token = p.env(tab, 1);
        p.starts(tab, 1);
        p.starts(tab, 2);
        p.starts(super::tab(91), 1);
        p.starts(super::tab(999), 1);
        for step in order.bytes() {
            p.window_says(tab, 1, KEY);
            assert!(p.desk.lines(APP).is_empty(), "{order}");
            assert!(p.desk.hears(&mut p.window).is_empty(), "{order}");
            match step {
                b'h' => p.desk.app_says_hello(APP, &token),
                b'p' => p.pid(tab, 1),
                _ => p.door(tab, 1),
            }
        }
        p.window_says(tab, 1, KEY);
        let lines = p.desk.lines(APP);
        let [welcome, key] = &lines[..] else { panic!("{order}") };
        let data = &welcome["result"]["data"];
        assert_eq!(welcome["v"], 1);
        assert_eq!(data["tab_id"], tab.local.get());
        assert_eq!(data["frames"]["device"], 4294969123_u64);
        assert_eq!(data["reconnect_token"], token.reveal());
        assert_eq!(data["display"], json!({"fps":120,"scale":2.0}));
        assert_eq!(key["key"], "a");
        assert!(matches!(p.desk.hears(&mut p.window)[..],[CoreMessage::AppLink(ref it)] if it.up));
        p.answers(call, json!({"tab":tab,"session":session(1)}));
        assert_eq!(p.finish::<AppOpen>(&mut who).unwrap().tab, tab);
    }
}
#[test]
fn no_late_pid_door_line_or_reply_can_reach_a_replacement() {
    let (mut p, mut who) = setup();
    let (tab, old) = p.opened(&mut who, once());
    p.desk.app_says_hello(APP, &old);
    p.news(tab, 1, json!({"pid":200}));
    let restart = p.asks(&mut who, AppRestart { tab }).unwrap();
    assert_eq!(p.desk.lines(APP)[0]["result"]["ok"], false);
    let token = p.env(tab, 2);
    assert_ne!(old, token);
    p.answers(restart, json!({}));
    p.finish::<AppRestart>(&mut who).unwrap();
    let new = LinkId(72);
    p.desk.app_says_hello(new, &token);
    p.desk.works("Identify");
    p.door(tab, 1);
    p.news(tab, 1, json!({"state":"exited","exit":{"code":42}}));
    p.pid(tab, 2);
    assert!(p.desk.lines(new).is_empty());
    p.door(tab, 2);
    assert_eq!(p.desk.lines(new)[0]["result"]["ok"], true);
    p.desk.hears(&mut p.window);
    p.window_says(tab, 1, r#"{"id":"a1","v":1,"type":"tab.quit"}"#);
    assert!(p.desk.lines(new).is_empty());
    let call = p.asks(&mut who, method(tab)).unwrap();
    p.news(tab, 2, json!({"state":"exited","exit":{"code":42}}));
    let end = p.finish::<AppCall>(&mut who).unwrap_err();
    assert_ne!(end.code(), Timeout);
    p.answers(call, json!({"result":"stale"}));
    assert!(p.desk.hears(&mut who).is_empty());
    p.desk.hears(&mut p.window);
    assert_eq!(p.app(tab).exit, Some(Exit::Code(42)));
    assert_eq!(p.app(tab).state, AppState::Exited);
    p.starts(tab, 3);
    assert!(p.calls().is_empty());
    p.desk.app_says_hello(LinkId(73), &token);
    assert_eq!(p.desk.lines(LinkId(73))[0]["result"]["ok"], false);
}
#[test]
fn a_restart_racing_exit_75_cannot_acknowledge_the_superseded_attempt() {
    let (mut p, mut who) = setup();
    let tab = p.live(&mut who);
    let call = p.asks(&mut who, AppRestart { tab }).unwrap();
    p.news(tab, 1, json!({"state":"exited","exit":{"code":75}}));
    let automatic = p.env(tab, 2);
    p.news(tab, 2, json!({"state":"exited","exit":{"code":137}}));
    p.starts(tab, 3);
    p.answers(call, json!({}));
    assert_eq!(p.finish::<AppRestart>(&mut who).unwrap_err().code(), Gone);
    let said = p.desk.hears(&mut p.window);
    let [CoreMessage::AppEnv(env)] = &said[..] else { panic!("{said:?}") };
    assert_eq!(env.attempt, 3.into());
    assert_ne!(env.env["DECKHAND_TOKEN"], automatic);
    p.door(tab, 3);
    p.pid(tab, 3);
    p.desk.app_says_hello(LinkId(72), &env.env["DECKHAND_TOKEN"]);
    assert_eq!(p.desk.lines(LinkId(72))[0]["result"]["ok"], true);
}
#[test]
fn a_restart_already_sent_to_the_window_survives_its_callers_departure() {
    for (disconnect, retry_before_start) in [(false, false), (true, true)] {
        let (mut p, mut who) = setup();
        let tab = p.live(&mut who);
        let mut script = p.desk.program(Token { session: Some(session(1)), ..for_script() });
        let request = p.desk.asks(&mut script, AppRestart { tab });
        let call = p.call().0;
        if disconnect {
            p.desk.hangs_up(&script);
        } else {
            p.desk.asks(&mut script, RequestCancel { request });
        }
        p.desk.later(Duration::from_secs(71));
        if !disconnect {
            assert_eq!(p.desk.heard(&mut script), [Heard::Pending, Heard::Done, finished(Heard::Refused(Interrupted))]);
        }
        let retry = retry_before_start.then(|| p.asks(&mut who, AppRestart { tab }).unwrap());
        p.env(tab, 2);
        p.answers(call, json!({}));
        let retry = retry.unwrap_or_else(|| p.asks(&mut who, AppRestart { tab }).unwrap());
        p.news(tab, 2, json!({"state":"exited","exit":{"code":137}}));
        p.env(tab, 3);
        p.answers(retry, json!({}));
        let result = p.finish::<AppRestart>(&mut who);
        if retry_before_start {
            assert_eq!(result.unwrap_err().code(), Gone);
        } else {
            result.unwrap();
        }
    }
}
#[test]
fn exit_75_still_restarts_when_identifying_the_dead_process_fails() {
    for exit_first in [false, true] {
        let (mut p, mut who) = setup();
        let (tab, old) = p.opened(&mut who, once());
        p.news(tab, 1, json!({"pid":999}));
        if !exit_first {
            p.desk.works("Identify");
        }
        p.news(tab, 1, json!({"state":"exited","exit":{"code":75}}));
        assert_ne!(p.env(tab, 2), old);
        if exit_first {
            p.desk.works("Identify");
        }
        p.pid(tab, 2);
        p.desk.hears(&mut p.window);
        assert_eq!(p.app(tab).state, AppState::Running);
    }
}
#[test]
fn calls_keep_raw_params_results_and_the_apps_own_error_fields() {
    use deckhand_protocol::error::{AppErrorDetail, Detail};
    let (mut p, mut who) = setup();
    let tab = p.live(&mut who);
    let raw = r#"{"z":1e400,"b":1234567890123456789012345, "a":-0.0}"#;
    let params: Json = serde_json::from_str(raw).unwrap();
    for ok in [true, false] {
        p.desk.asks(&mut who, AppCall { params: Some(params.clone()), timeout_ms: Positive::new(u32::MAX), ..method(tab) });
        assert_eq!(p.desk.answer(&mut who), Heard::Pending);
        let (call, _, Command::AppCall(it)) = p.call() else { panic!() };
        assert_eq!(it.timeout_ms.unwrap().get(), 600_000);
        assert_eq!(it.params.unwrap().text(), raw);
        let request = format!(r#"{{"id":"a3","v":1,"type":"tab.describe",{}"#, &raw[1..]);
        p.window_says(tab, 1, &request);
        let Some(Sending::Message(bytes)) = p.desk.takes(APP) else { panic!() };
        assert_eq!(bytes, request.as_bytes());
        let result = format!(r#"{{"ok":{ok},"error":"gone","code":"gone","path":"x","data":{raw}}}"#);
        let reply = format!(r#"{{"id":"a3","v":1,"type":"result","result":{result}}}"#);
        p.app_says(APP, &reply);
        let messages = p.desk.hears(&mut p.window);
        let [CoreMessage::AppSaid(it)] = &messages[..] else { panic!() };
        assert_eq!(it.line.as_str(), reply);
        if ok {
            p.desk.answers(&p.window, call, Final::ok::<AppCall>(&AppCallReply { result: params.clone() }));
            assert_eq!(p.finish::<AppCall>(&mut who).unwrap().result.text(), raw);
        } else {
            let detail = Detail::App(AppErrorDetail { data: serde_json::from_str(&result).unwrap() });
            p.desk.answers(&p.window, call, Refusal::new(AppError, "gone").with(detail));
            let error = p.finish::<AppCall>(&mut who).unwrap_err();
            assert_eq!(error.code(), AppError);
            assert!(String::from_utf8(write(&error)).unwrap().contains(&result));
        }
    }
}
#[test]
fn only_one_line_of_strict_json_and_a_whole_input_batch_go_through() {
    let (mut p, mut who) = setup();
    let tab = p.live(&mut who);
    let input = |events: &str| read_command(format!(r#"{{"type":"app.input","tab":"{tab}","events":[{{"event":"key"}},{events}]}}"#).as_bytes());
    for bad in ["7", r#"{"event":"key","source":"user"}"#, r#"{"event":"key","v":1}"#, r#"{"event":"key","event":"mouse"}"#, r#"{"event":"key","type":"tab.quit"}"#] {
        assert!(input(bad).is_err(), "{bad}")
    }
    for params in ["{\"a\":\r1}", "{\"a\":1\n}", r#"{"id":1}"#, r#"{"a":1,"a":2}"#, r#"{"a":1,}"#] {
        assert!(read_command(format!(r#"{{"type":"app.call","tab":"{tab}","method":"run","params":{params}}}"#).as_bytes()).is_err())
    }
    for line in [
        r#"{"v":1,"type":"command","id":"a"}"#,
        r#"{"v":1,"type":"event","event":"tab.log","x":1,"x":2}"#,
        r#"{"v":1,"type":"event","event":"tab.log"} {}"#,
        r#"{"v":1,"type":"event","event":"tab.log","id":"a"}"#,
    ] {
        p.app_says(APP, line)
    }
    p.window_says(tab, 1, "{\"id\":\"a\",\"v\":1,\r\"type\":\"game\"}");
    assert!(p.desk.lines(APP).is_empty() && p.calls().is_empty());
    let call = p.asks(&mut who, input(r#"{"event":"move"}"#).unwrap()).unwrap();
    for event in ["key", "move"] {
        p.window_says(tab, 1, &format!(r#"{{"v":1,"type":"input","source":"agent","event":"{event}"}}"#));
    }
    p.answers(call, json!({"count":2}));
    assert_eq!(p.finish::<AppInput>(&mut who).unwrap().count.get(), 2);
    let lines = p.desk.lines(APP);
    assert_eq!(lines.len(), 2);
    assert!(lines.iter().all(|line| line["source"] == "agent"));
}

#[test]
fn events_are_bounded_by_topic_and_page_after_an_exclusive_cursor() {
    let (mut p, mut who) = setup();
    let tab = p.live(&mut who);
    let raw = r#"{"v":1,"type":"event","event":"tab.log","z":1e400,"a":-0.0}"#;
    p.app_says(APP, &format!("{raw} {{}}"));
    p.app_says(APP, &format!("{raw}\r{raw}"));
    for _ in 0..501 {
        p.app_says(APP, raw);
    }
    for n in 1..=32 {
        p.app_says(APP, &format!(r#"{{"v":1,"type":"event","event":"t{n}"}}"#));
    }
    let mut page = |topic: &str, after: Option<Count>, limit| {
        p.desk.asks(&mut who, AppEvents { tab, topic: SomeLine::new(topic).unwrap(), after, limit });
        p.desk.reply::<AppEvents>(&mut who)
    };
    let logs = page("log", None, None);
    assert_eq!((logs.events.len(), logs.events[0].seq, logs.next), (100, 2.into(), 101.into()));
    assert_eq!(logs.events[0].event.text(), raw);
    let more = page("log", Some(logs.next), Positive::new(1));
    assert_eq!((more.events.len(), more.events[0].seq, more.next), (1, 102.into(), 102.into()));
    assert_eq!(page("log", None, Positive::new(501)).events.len(), 500);
    let none = page("log", Some(501.into()), None);
    assert_eq!((none.events.len(), none.next), (0, 501.into()));
    assert_eq!(page("t31", None, None).events.len(), 1);
    assert!(page("t32", None, None).events.is_empty());
    assert!(p.calls().is_empty());
}
#[test]
fn inspect_is_per_tab_and_only_box_lists_replace_what_the_window_draws() {
    let (mut p, mut who) = setup();
    let tab = p.live(&mut who);
    let mut owner = p.desk.program(for_script());
    let call = p.asks(&mut owner, AppInspect { tab, on: true }).unwrap();
    p.answers(call, json!({}));
    p.finish::<AppInspect>(&mut owner).unwrap();
    let boxes = |list: &str| format!(r#"{{"v":1,"type":"event","event":"tab.boxes","boxes":{list}}}"#);
    let first = boxes(r#"[{"id":"lower","rect":{"x":1,"y":2,"w":3,"h":4}},{"id":"top","rect":{"x":1,"y":2,"w":3,"h":4}}]"#);
    p.app_says(APP, &first);
    p.app_says(APP, &boxes("{}"));
    p.app_says(APP, &boxes("[]"));
    let seen = p.desk.hears(&mut p.window);
    let [CoreMessage::AppSaid(set), CoreMessage::AppSaid(clear)] = &seen[..] else { panic!("{seen:?}") };
    assert_eq!(set.line.as_str(), first, "preserve draw order, last hit wins");
    assert_eq!(clear.line.as_str(), boxes("[]"));
    assert_eq!(p.app(tab).inspected, Some(true));
    p.desk.asks(&mut who, AppEvents { tab, topic: SomeLine::new("boxes").unwrap(), after: None, limit: None });
    assert!(p.desk.reply::<AppEvents>(&mut who).events.is_empty());
}
#[test]
fn an_exit_preserves_the_pending_picture_and_inspect_change() {
    for state in [AppState::Exited, AppState::FailedToStart] {
        let (mut p, mut who) = setup();
        let tab = p.live(&mut who);
        let mut owner = p.desk.program(for_script());
        let shot = p.asks(&mut who, AppScreenshot { tab, rect: None }).unwrap();
        let inspect = p.asks(&mut owner, AppInspect { tab, on: true }).unwrap();
        p.news(tab, 1, json!({"state":state}));
        p.answers(inspect, json!({}));
        p.answers(shot, json!({"picture":{"path":"/shots/frame.png","width":2,"height":7,"scale":1.0,"bytes":123,"rect":{"x":0,"y":0,"w":2,"h":7},"on_screen":false},"seq":7,"tick":42}));
        let picture = p.finish::<AppScreenshot>(&mut who);
        let change = p.finish::<AppInspect>(&mut owner);
        assert!(picture.is_ok() && change.is_ok(), "{picture:?} {change:?}");
        assert_eq!(picture.unwrap().tick, 42.into());
        p.desk.hears(&mut p.window);
        assert_eq!((p.app(tab).state, p.app(tab).inspected), (state, Some(true)));
    }
}
#[test]
fn a_screenshot_has_a_whole_crop_and_a_bounded_reply_even_after_exit() {
    let (mut p, mut who) = setup();
    let tab = p.live(&mut who);
    p.news(tab, 1, json!({"state":"exited","exit":{"code":3}}));
    let shot = |x| AppScreenshot { tab, rect: Some(Rect { x, y: -1.0, w: 3.0, h: 4.5 }) };
    assert_eq!(p.refused(&mut who, shot(-5.0)), NoFrame);
    assert!(read_command(format!(r#"{{"type":"app.screenshot","tab":"{tab}","rect":{{"x":2}}}}"#).as_bytes()).is_err());
    for bytes in [123, 20 * 1024 * 1024 + 1] {
        p.desk.asks(&mut who, shot(-2.0));
        assert_eq!(p.desk.answer(&mut who), Heard::Pending);
        let (call, _, Command::AppScreenshot(it)) = p.call() else { panic!() };
        assert_eq!(it.rect, Some(Rect { x: 0.0, y: 0.0, w: 1.0, h: 3.5 }));
        p.answers(call, json!({"picture":{"path":"/shots/frame.png","width":2,"height":7,"scale":2.0,"bytes":bytes,"rect":it.rect,"on_screen":false},"seq":7,"tick":42}));
        let reply = p.finish::<AppScreenshot>(&mut who);
        if bytes == 123 {
            assert_eq!(reply.unwrap().tick, 42.into());
        } else {
            assert_eq!(reply.unwrap_err().code(), TooLarge);
        }
    }
    let call = p.asks(&mut who, AppScreenshot { tab, rect: None }).unwrap();
    p.refuses(call, NoFrame);
    assert_eq!(p.finish::<AppScreenshot>(&mut who).unwrap_err().code(), NoFrame);
}
#[test]
fn a_session_agent_never_opens_lists_drives_restarts_or_closes_elsewhere() {
    let (mut p, mut who) = setup();
    let (app, _) = p.opened(&mut who, once());
    let mut other = p.agent(2);
    p.desk.may(2, Level::Free, Some(Reach::AllLocal));
    for command in [
        Command::from(AppOpen { session: Some(session(1)), ..once() }),
        AppList { session: Some(session(1)) }.into(),
        method(app).into(),
        AppRestart { tab: app }.into(),
        TabClose { tab: app, comments: None, unsaved: None }.into(),
    ] {
        assert_eq!(p.refused(&mut other, command), UserOnly);
    }
    assert_eq!(p.refused(&mut who, AppRestart { tab: tab(91) }), WrongKind);
    let mut script = p.desk.program(for_script());
    assert_eq!(p.refused(&mut script, once()), NotNow);
    assert_eq!(p.refused(&mut script, AppList { session: None }), NotNow);
    p.desk.asks(&mut who, TabClose { tab: app, comments: None, unsaved: None });
    assert_eq!(p.desk.answer(&mut who), Heard::Done);
    assert!(p.desk.model()[Sessions].tab(app).is_err());
}
#[test]
fn a_refused_open_a_window_loss_and_a_core_restart_leave_no_app() {
    for how in ["refused", "window", "killed"] {
        let (mut p, mut who) = setup();
        let (call, tab) = p.opening(&mut who, once());
        let token = p.env(tab, 1);
        match how {
            "refused" => {
                p.refuses(call, Busy);
                assert_eq!(p.finish::<AppOpen>(&mut who).unwrap_err().code(), Busy);
            }
            "window" => {
                p.desk.hangs_up(&p.window);
                assert!(p.finish::<AppOpen>(&mut who).is_err());
            }
            _ => p.desk.restart(Ends::Killed),
        }
        assert!(p.desk.model()[Sessions].tab(tab).is_err(), "{how}");
        p.desk.app_says_hello(APP, &token);
        assert_eq!(p.desk.lines(APP)[0]["result"]["ok"], false, "{how}");
    }
}
#[test]
fn late_answers_end_nothing_twice_on_disconnect_restart_or_close() {
    for how in ["eof", "restart", "close", "window"] {
        let (mut p, mut who) = setup();
        let tab = p.live(&mut who);
        let call = p.asks(&mut who, method(tab)).unwrap();
        let mut script = p.desk.program(Token { session: Some(session(1)), ..for_script() });
        match how {
            "eof" => p.desk.turn(Event::Closed { link: APP, by_them: true }),
            "window" => p.desk.hangs_up(&p.window),
            "restart" => {
                p.desk.asks(&mut script, AppRestart { tab });
            }
            _ => {
                p.desk.asks(&mut script, TabClose { tab, comments: None, unsaved: None });
            }
        }
        assert!(p.finish::<AppCall>(&mut who).is_err(), "{how}");
        if how != "window" {
            p.answers(call, json!({"result":42}));
        }
        assert!(p.desk.hears(&mut who).is_empty());
    }
}

#[test]
fn files_alone_or_no_native_window_cannot_host_a_launch() {
    use crate::{
        model::place::Words,
        sessions::{Change, Front, Kind, Side, Tab, To},
    };
    let (mut p, mut who) = setup();
    let mut id = session(99);
    p.desk.does(|cx| {
        let _ = cx.new_id::<Session>();
        let _ = cx.new_id::<Session>();
        id = sessions::begin(cx, false);
        let row = Tab { kind: Kind::Changes, session: id, title: Words::new("Changes"), child: None, stays: false, agent: None };
        sessions::change(cx, id, Change::New { tab: tab(81), row, to: To::Side(Side::Files), front: Front::Shown, preview: false }).unwrap();
    });
    let mut script = p.desk.program(for_script());
    assert_eq!(p.refused(&mut script, AppOpen { session: Some(id), ..once() }), NotNow);
    p.desk.hangs_up(&p.window);
    p.desk.asks(&mut who, once());
    assert_eq!(p.desk.answer(&mut who), Heard::Refused(NoWindow));
}
#[test]
fn an_escaping_cwd_or_selection_that_changed_during_the_read_does_not_start() {
    let (mut p, mut who) = setup();
    let disk = files(&p.desk);
    disk.folder("/elsewhere");
    disk.link("/work/game/out", "/elsewhere");
    for cwd in ["out", "../other", "/elsewhere", "missing", ".deckhand/apps.json"] {
        disk.put(LIST, json!({"apps":[{"name":"bad","argv":["x"],"cwd":cwd}]}).to_string());
        p.desk.asks(&mut who, listed("bad"));
        assert_eq!(p.desk.answer(&mut who), Heard::Pending);
        p.desk.works("Resolve");
        assert_eq!(p.finish::<AppOpen>(&mut who).unwrap_err().code(), OutsideProject);
    }
    p.desk.asks(&mut who, once());
    assert_eq!(p.desk.answer(&mut who), Heard::Pending);
    p.at("/elsewhere");
    p.desk.works("Resolve");
    assert_eq!(p.finish::<AppOpen>(&mut who).unwrap_err().code(), Gone);
    assert!(p.calls().is_empty());
}
#[test]
fn only_the_bound_process_can_come_back_and_only_the_current_link_counts() {
    let (mut p, mut who) = setup();
    let (tab, token) = p.opened(&mut who, once());
    p.door(tab, 1);
    p.pid(tab, 1);
    p.desk.turn(Event::Opened { link: LinkId(70), peer: crate::engine::io::Peer::Program { line: vec![program(999)], ours: None } });
    p.app_says(LinkId(70), &json!({"v":1,"type":"hello","id":"h","pid":200,"token":token}).to_string());
    assert_eq!(p.desk.lines(LinkId(70))[0]["result"]["ok"], false);
    p.desk.app_says_hello(APP, &token);
    assert_eq!(p.desk.lines(APP)[0]["result"]["ok"], true);
    let _ = p.desk.hears(&mut p.window);
    let old = p.asks(&mut who, method(tab)).unwrap();
    let new = LinkId(72);
    p.desk.app_says_hello(new, &token);
    assert_eq!(p.desk.lines(new)[0]["result"]["ok"], true);
    assert!(p.finish::<AppCall>(&mut who).is_err());
    p.answers(old, json!({"result":"late"}));
    p.app_says(APP, r#"{"id":"a","v":1,"type":"result","result":{"ok":true}}"#);
    assert!(matches!(p.desk.hears(&mut p.window)[..],[CoreMessage::AppLink(ref it)] if it.up));
    p.desk.turn(Event::Closed { link: APP, by_them: false });
    p.window_says(tab, 1, r#"{"v":1,"type":"input","event":"focus"}"#);
    assert_eq!(p.desk.lines(new)[0]["event"], "focus");
    assert!(p.desk.hears(&mut who).is_empty());
}

#[test]
fn nobody_can_use_an_app_capability_that_was_taken_back_during_lookup() {
    let (mut p, mut who) = setup();
    p.desk.asks(&mut who, listed("game"));
    assert_eq!(p.desk.answer(&mut who), Heard::Pending);
    let deny = PolicyChange::Capability(PolicyCapability { role: AgentRole::TabAgent, capability: Capability::AppTabs, decision: Decision::Deny });
    p.desk.does(|cx| is_on(cx, AgentId::here(1), ProjectId::here(1), Level::Free, [deny]));
    p.desk.works("Resolve");
    assert_eq!(p.finish::<AppOpen>(&mut who).unwrap_err().code(), NotPermitted);
    assert_eq!(p.refused(&mut who, once()), NotPermitted);
    assert_eq!(p.refused(&mut who, AppList { session: None }), NotPermitted);
}
#[test]
fn a_control_program_names_another_session_or_uses_its_own_without_a_folder() {
    let (mut p, _) = setup();
    let mut control = p.desk.program(Token { session: Some(session(2)), tab: Some(tab(92)), ..for_script() });
    let (own, home_tab) = p.opening(&mut control, once());
    assert_eq!(p.app(home_tab).folder, None);
    p.env(home_tab, 1);
    p.answers(own, json!({"tab":home_tab,"session":session(2)}));
    assert_eq!(p.finish::<AppOpen>(&mut control).unwrap().session, session(2));
    let (app, _) = p.opened(&mut control, AppOpen { session: Some(session(1)), ..listed("game") });
    assert_eq!(p.in_front(1), Some(app));
    assert_eq!(p.in_front(2), Some(home_tab));
}
#[test]
fn a_dead_program_cannot_finish_hello_and_its_requested_restart_gets_a_new_token() {
    let (mut p, mut who) = setup();
    let (tab, token) = p.opened(&mut who, once());
    p.news(tab, 1, json!({"state":"exited","exit":{"code":75}}));
    let next = p.env(tab, 2);
    assert_ne!(token, next);
    p.desk.app_says_hello(APP, &next);
    p.door(tab, 2);
    p.desk.there.0.borrow_mut().runs.remove(&program(200));
    p.pid(tab, 2);
    assert_eq!(p.desk.lines(APP)[0]["result"]["ok"], false);
    assert!(p.calls().is_empty());
    assert_eq!(p.app(tab).state, AppState::FailedToStart);
    assert_eq!(p.refused(&mut who, method(tab)), AppNotResponding);
}
