//! One credential for one start. Neither the program's claim of a pid nor the name of the tab identifies it:
//! the native window reports the pid, the system supplies its birth time, and the engine checks the connecting peer.

use super::{TabHost, apps};
use crate::{
    engine::{
        Cx, Handle, LinkId, Outcome, Step, Unasked,
        io::{Effect, Outside, Pool, ProcessId, Work},
        links, on,
        tokens::{self, Gets, Good, Token},
    },
    model::Model,
    sessions::{Kind, Sessions},
};
use deckhand_protocol::{
    activity::Exit,
    authority::Target,
    bridge::Message,
    caller::Caller,
    command::{
        desk::Done,
        pages::{AppEventRow, AppEvents, AppEventsReply},
    },
    error::Refusal,
    id::TabId,
    json::Json,
    message::{AppDoor, AppEnv, AppLink, AppNews, AppStarts, CoreMessage, FromApp, ToApp},
    number::Count,
    text::{AppLine, Secret, Sha256, SomeLine},
    view::AppState,
};
use std::{collections::VecDeque, sync::Arc, time::Duration};

#[derive(Debug, Clone, PartialEq)]
pub struct Start {
    token: Sha256,
    pid: Option<u32>,
    door: Option<AppDoor>,
    pub link: Option<LinkId>,
}
fn start<'a>(cx: &'a mut Cx<'_>, tab: TabId) -> Option<&'a mut Start> {
    cx.model[TabHost].apps.change(&tab)?.start.as_mut()
}

pub fn starts(cx: &mut Cx<'_>, AppStarts { tab, attempt }: AppStarts) {
    let Ok(app) = cx.model[TabHost].app(tab) else { return };
    let window = app.window;
    // Exit 75 can race a call already on its way to the window. Its automatic start doesn't spend the call's start.
    let automatic = app.exit == Some(Exit::Code(75));
    if app.start.is_some() || (app.expected == 0 && !automatic) || app.attempt >= attempt || app.attempt.plus(1) != attempt || cx.model.engine.window() != Some(window) {
        return;
    }
    let session = app.session;
    let secret = tokens::give(cx, Token { caller: Caller::App { tab }, gets: Gets::Nothing, session: Some(session), tab: Some(tab), good: Good::Inside(vec![]) });
    let app = cx.model[TabHost].apps.change(&tab).expect("reserved");
    assert!(app.start.is_none());
    app.start = Some(Start { token: tokens::hash(&secret), pid: None, door: None, link: None });
    app.attempt = attempt;
    if !automatic {
        app.expected -= 1;
    }
    app.state = AppState::Starting;
    app.exit = None;
    app.message = None;
    let env = [("DECKHAND_TOKEN".into(), secret), ("DECKHAND_SOCKET".into(), Secret::new(cx.socket()))].into();
    cx.send(window, CoreMessage::AppEnv(AppEnv { tab, attempt, env }));
}

pub fn stop(cx: &mut Cx<'_>, tab: TabId) {
    if let Some(start) = cx.model[TabHost].apps.change(&tab).and_then(|it| it.start.take()) {
        tokens::take_back(cx, &start.token);
    }
    apps::end_calls(cx, tab);
}
pub fn closed(cx: &mut Cx<'_>, tab: TabId) {
    if cx.model[TabHost].apps.get(&tab).is_none() {
        return;
    }
    stop(cx, tab);
    apps::end_frame(cx, tab);
    cx.model[TabHost].apps.remove(&tab);
    cx.model[TabHost].topics.remove_each(|(of, _), _| *of == tab);
}

pub fn report(cx: &mut Cx<'_>, it: AppNews) {
    let tab = it.tab;
    let Ok(app) = cx.model[TabHost].app(tab) else { return };
    if app.attempt != it.attempt || Some(app.window) != cx.model.engine.window() {
        return;
    }
    let ended = matches!(it.state, AppState::Exited | AppState::FailedToStart);
    // A restart or a failed pid lookup can revoke the credentials before the window reports the exit.
    if let Some(run) = &app.start {
        if let Some(pid) = it.pid
            && (pid == 0 || run.pid.is_some_and(|known| pid != known))
        {
            return;
        }
    } else if !ended || it.pid.is_some() || app.state == AppState::Exited || app.attempt.get() == 0 {
        return;
    }
    let app = cx.model[TabHost].apps.change(&tab).expect("its start");
    app.state = it.state;
    app.message = it.message;
    if ended {
        app.exit = it.exit;
        stop(cx, tab);
        return;
    }
    let run = app.start.as_mut().expect("its start");
    if let Some(door) = it.door.filter(|door| door.scale > 0.0 && door.fps > 0 && !door.service.as_str().is_empty() && !door.key.reveal().is_empty()) {
        run.door = Some(door)
    }
    if let Some(pid) = it.pid
        && run.pid.is_none()
    {
        let bind = Bind { tab, token: run.token };
        run.pid = Some(pid);
        if cx.begin(on::work(Identify(pid)), bind).is_err() {
            failed(cx, tab)
        }
    }
}
fn failed(cx: &mut Cx<'_>, tab: TabId) {
    stop(cx, tab);
    let app = cx.model[TabHost].apps.change(&tab).expect("its start");
    app.state = AppState::FailedToStart;
    app.message = Some(deckhand_protocol::text::Line::cleaned("The app's process could not be identified."));
}
#[derive(Debug, PartialEq)]
struct Identify(u32);
impl Work for Identify {
    type Made = ProcessId;
    const POOL: Pool = Pool::Programs;
    const EFFECT: Effect = Effect::Looks;
    const AT_MOST: Duration = Duration::from_secs(10);
    fn work(self, outside: &mut dyn Outside) -> Result<ProcessId, Refusal> {
        outside.processes()?.into_iter().map(|p| p.id).find(|id| id.pid == self.0 && id.started != 0).ok_or_else(apps::gone)
    }
}
#[derive(Debug, Clone, PartialEq)]
struct Bind {
    tab: TabId,
    token: Sha256,
}
impl Unasked for Bind {
    fn still(&self, cx: &Cx<'_>) -> bool {
        cx.model[TabHost].apps.get(&self.tab).and_then(|app| app.start.as_ref()).is_some_and(|run| run.token == self.token)
    }
}
impl Step for Bind {
    type Came = ProcessId;
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<ProcessId, Refusal>) -> Outcome<Done> {
        if self.still(cx) {
            match came {
                Ok(program) if cx.runs(program) => tokens::bind(cx, &self.token, program),
                _ => failed(cx, self.tab),
            }
        }
        Ok(Done {}.into())
    }
}
pub fn door(model: &Model, tab: TabId) -> Option<AppDoor> {
    let app = model[TabHost].apps.get(&tab)?;
    let run = app.start.as_ref()?;
    run.door.clone().filter(|_| Some(app.window) == model.engine.window())
}

pub fn links(cx: &mut Cx<'_>, news: &links::News) {
    match *news {
        links::News::Came(link) => {
            let Some((tab, name)) = cx.model.engine.links().find_map(|(id, it)| match it.caller {
                Some(Caller::App { tab }) if *id == link => Some((tab, it.app.as_ref()?.name.clone())),
                _ => None,
            }) else {
                return;
            };
            let Some(run) = start(cx, tab) else {
                cx.end_link(link, apps::gone());
                return;
            };
            if let Some(before) = run.link.replace(link) {
                cx.end_link(before, apps::gone());
                apps::end_calls(cx, tab);
            }
            let window = cx.model[TabHost].app(tab).expect("connected").window;
            cx.send(window, CoreMessage::AppLink(AppLink { tab, app: name, up: true }));
        }
        links::News::Went(link) => {
            let lost: Vec<_> = cx.model[TabHost]
                .apps
                .iter()
                .filter_map(|(tab, app)| {
                    let window = app.window == link;
                    (window || app.start.as_ref().and_then(|run| run.link) == Some(link)).then_some((*tab, app.session, window))
                })
                .collect();
            for (tab, session, window) in lost {
                if window {
                    apps::close(cx, tab, session);
                } else if let Some(run) = start(cx, tab) {
                    run.link = None;
                    apps::end_calls(cx, tab);
                    let window = cx.model[TabHost].app(tab).expect("exists").window;
                    cx.send(window, CoreMessage::AppLink(AppLink { tab, app: None, up: false }));
                }
            }
        }
        _ => {}
    }
}
/// User input and the window's requests (including agent calls) follow the hello, never a different start's.
pub fn to_app(cx: &mut Cx<'_>, it: ToApp) {
    let Ok(app) = cx.model[TabHost].app(it.tab) else { return };
    if it.attempt != app.attempt || Some(app.window) != cx.model.engine.window() || it.line.as_str().contains('\r') {
        return;
    }
    let Some(link) = app.start.as_ref().and_then(|s| s.link) else { return };
    let Ok(message) = Message::read(it.line.as_str().as_bytes()) else { return };
    if matches!(&*message.kind, "event" | "result" | "hello") {
        return;
    }
    if message.kind == "input" {
        if message.id.is_some() || message.field::<SomeLine>("event").is_none() {
            return;
        }
    } else if message.id.is_none() {
        return;
    }
    cx.send_app(link, it.line);
}

pub type Events = VecDeque<(Count, Arc<Json>)>;
const TOPICS: usize = 32;
const EVENTS: usize = 500;
/// Only answers and events come from the program. Inspect boxes belong to the window that draws and hit-tests them, never history.
pub fn app_said(cx: &mut Cx<'_>, from: LinkId, tab: TabId, bytes: &[u8]) {
    let Ok(app) = cx.model[TabHost].app(tab) else { return };
    if app.start.as_ref().and_then(|s| s.link) != Some(from) {
        return;
    }
    let window = app.window;
    let Ok(text) = std::str::from_utf8(bytes) else { return };
    let text = text.strip_suffix('\r').unwrap_or(text);
    let Ok(line) = AppLine::new(text) else { return };
    if text.contains('\r') {
        return;
    }
    let Ok(message) = Message::read(text.as_bytes()) else { return };
    match (message.kind.as_str(), message.id.as_ref()) {
        ("result", Some(_)) => {}
        ("event", None) => {
            let Some(topic) = message.field::<SomeLine>("event") else { return };
            if topic.as_str() != "tab.boxes" {
                let topic = topic.as_str().strip_prefix("tab.").unwrap_or(topic.as_str());
                if topic.is_empty() || topic.len() > 64 {
                    return;
                }
                let key = (tab, topic.to_owned());
                let fresh = cx.model[TabHost].topics.get(&key).is_none();
                if fresh && app.topics >= TOPICS {
                    return;
                }
                let Ok(event) = serde_json::from_str::<Json>(text) else { return };
                let app = cx.model[TabHost].apps.change(&tab).expect("its start");
                app.seq = app.seq.plus(1);
                let seq = app.seq;
                if fresh {
                    app.topics += 1;
                    cx.model[TabHost].topics.insert(key.clone(), Events::new());
                }
                let events = cx.model[TabHost].topics.change(&key).expect("inserted");
                if events.len() == EVENTS {
                    events.pop_front();
                }
                events.push_back((seq, Arc::new(event)));
                return;
            }
            if message.field::<Vec<Json>>("boxes").is_none() {
                return;
            }
        }
        _ => return,
    }
    cx.send(window, CoreMessage::AppSaid(FromApp { tab, line }));
}
impl Handle<TabHost> for AppEvents {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        apps::target(cx, self.tab, false)
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Self::Reply> {
        let after = self.after.unwrap_or_default();
        let limit = self.limit.map_or(100, |it| it.get() as usize).min(EVENTS);
        let topic = cx.model[TabHost].topics.get(&(self.tab, self.topic.into_string()));
        let events: Vec<_> = topic.into_iter().flatten().filter(|(seq, _)| *seq > after).take(limit).map(|(seq, event)| AppEventRow { seq: *seq, event: (**event).clone() }).collect();
        let next = events.last().map_or(after, |it| it.seq);
        Ok(AppEventsReply { events, next, after: self.after }.into())
    }
}
pub fn check(model: &Model) {
    for (tab, app) in model[TabHost].apps.iter() {
        let row = model[Sessions].tab(*tab).expect("app has a tab");
        assert_eq!((row.session, row.kind), (app.session, Kind::App));
        assert!(app.topics <= TOPICS);
        if let Some(run) = &app.start {
            assert!(app.attempt.get() > 0 && app.exit.is_none());
            if let Some(link) = run.link {
                assert!(run.door.is_some() && run.pid.is_some());
                assert!(model.engine.links().any(|(id, it)| *id == link && it.caller == Some(Caller::App { tab: *tab })));
            }
        }
    }
    for ((tab, _), events) in model[TabHost].topics.iter() {
        assert!(model[TabHost].apps.get(tab).is_some() && events.len() <= EVENTS);
    }
}
