//! A real tab with the test harness and a made-up disk, clock, holder and hook client. Nothing runs outside the desk.

use std::{
    sync::LazyLock,
    time::{Duration, Instant},
};

use deckhand_holder_wire::ChildKey;
use deckhand_protocol::{
    activity::ActivityState as State,
    agent::{AgentRef, TurnEnd},
    caller::{AgentRole, Caller},
    command::{
        agents::{AgentDismissBanner, AgentPlace, AgentReport, AgentStart, AgentStarted, AsSession},
        desk::{NoticeKind, SessionShowNone, StateGet},
    },
    error::{ErrorCode, Refusal},
    id::{AgentId, TabId},
    message::{CoreMessage, Finished},
    number::Serial,
    view::{AgentTab, Banner, BannerKind, Mark, TabRow, TabShows, ViewName},
};
use serde_json::{Value, json};

use crate::{
    activity,
    engine::{
        Cx, On,
        io::Outside,
        testing::{ALL, Cast, Desk, Ends, Heard, Someone, always, setup},
        tokens::{Gets, Token},
    },
    harness::{self, scripted::NAMES},
    launch,
    model::place::Place,
    workspace::{self, Held},
};

pub(crate) struct StandIn;
impl harness::Harness for StandIn {
    fn facts(&self) -> &'static harness::Facts {
        static FACTS: LazyLock<harness::Facts> = LazyLock::new(|| harness::Facts { harness: "claude", ..*NAMES.facts() });
        &FACTS
    }
    fn plan(&self, ready: &harness::Ready<'_>) -> Result<harness::Own, Refusal> {
        NAMES.plan(ready)
    }
    fn find(&self, outside: &mut dyn Outside, home: &Place, which: harness::Which<'_>) -> harness::Found {
        NAMES.find(outside, home, which)
    }
    fn act(&self, cx: &mut Cx<'_>, agent: AgentId, what: harness::Do) -> Result<On<()>, Refusal> {
        NAMES.act(cx, agent, what)
    }
}

struct Tab {
    desk: Desk,
    window: Someone,
    hook: Someone,
    agent: AgentId,
    tab: TabId,
    child: ChildKey,
}
impl Tab {
    fn new() -> Self {
        Self::at("2.1.295")
    }
    fn at(version: &str) -> Self {
        static CLAUDE: Cast = Cast { domains: &crate::tables::WITH_CLAUDE, ..ALL };
        let mut desk = Desk::of(setup(), &CLAUDE);
        desk.attaches();
        {
            let disk = &desk.there.0.borrow().files;
            let path = format!("/home/ada/scripted/versions/{version}");
            disk.put(&path, "");
            disk.mode(&path, 0o755);
            disk.link("/home/ada/bin/scripted", path);
        }
        desk.does(|cx| {
            launch::users_environment(cx, [("HOME".into(), "/home/ada".into()), ("PATH".into(), "/home/ada/bin".into())].into());
            workspace::holds(cx, [(Held::Chats, Place::new("/home/ada/chats").unwrap())]);
        });
        let mut window = desk.window();
        desk.watch(&mut window, &[ViewName::Tabs, ViewName::Notifications]);
        let place = AgentPlace::Session(AsSession { project: None });
        desk.asks(&mut window, serde_json::from_value::<AgentStart>(json!({"harness":"claude", "place":place})).unwrap());
        assert_eq!(desk.answer(&mut window), Heard::Pending);
        while desk.is_at_work("Looks { folders") {
            desk.works("Looks { folders");
        }
        desk.works("Looks { harness");
        desk.holder(|h| h.reads_all());
        let child = desk.there.0.borrow().holder.starting()[0];
        desk.holder(|h| vec![h.starts(child)]);
        desk.holder(|h| h.reads_confirms());
        desk.later(Duration::from_millis(300));
        let CoreMessage::Finished(Finished { answer, .. }) = desk.hears(&mut window).pop().unwrap() else { panic!() };
        let AgentStarted { agent, tab, session, .. } = answer.read::<AgentStart>().unwrap();
        let hook = desk.program(Token { caller: Caller::Agent { agent, role: AgentRole::TabAgent }, gets: Gets::Nothing, tab, session, good: always() });
        desk.asks(&mut window, SessionShowNone {});
        assert_eq!(desk.answer(&mut window), Heard::Done);
        Self { desk, window, hook, agent, tab: tab.unwrap(), child }
    }
    fn says(&mut self, facts: Value) {
        self.late(0, facts);
    }
    fn late(&mut self, behind: u64, facts: Value) {
        self.desk.later(Duration::from_millis(1));
        let began = Serial::new((self.desk.there.0.borrow().now - behind) * 1_000_000);
        self.desk.asks(&mut self.hook, AgentReport { facts: serde_json::from_value(facts).unwrap(), began, conversation: None, delivery_digest: None, takes_news: None });
        assert_eq!(self.desk.answer(&mut self.hook), Heard::Done);
    }
    fn prints(&mut self, bytes: &str) {
        self.desk.holder(|h| {
            h.prints(self.child, bytes.as_bytes());
            h.sends(self.child)
        });
    }
    fn state(&self) -> State {
        activity::does(self.desk.model(), self.agent).unwrap().0
    }
    fn row(&mut self) -> TabRow {
        self.desk.hears(&mut self.window);
        self.window.views.views().tabs.as_ref().unwrap().0[&self.tab].clone()
    }
    fn shown(&mut self) -> AgentTab {
        let TabShows::Agent(tab) = self.row().shows else { panic!() };
        tab
    }
    fn panels(&mut self) -> String {
        serde_json::to_string(&self.shown().panels).unwrap()
    }
    fn dismiss(&mut self, banner: &Banner) -> Heard {
        self.desk.asks(&mut self.window, AgentDismissBanner { agent: AgentRef::Agent(self.agent), kind: banner.kind, revision: banner.revision.unwrap() });
        self.desk.answer(&mut self.window)
    }
    fn begin(&mut self) {
        self.says(json!([{"fact":"turn_began","prompt":"Go"}]));
    }
    fn stop(&mut self) {
        self.says(json!([{"fact":"turn_ended","how":"finished"}]));
    }
    fn dialog(&mut self) {
        self.says(json!([{"fact":"dialog_opened","dialog":"permission_prompt","question":"May I?","waits_for":"permission"}]));
    }
}

#[test]
fn a_working_terminal_disagrees_with_stop_and_idle_alone_never_types() {
    let mut it = Tab::new();
    it.prints("\x1b[?2004h\x1b]7501;state=idle\x07");
    assert!(it.shown().banner.is_none());
    it.says(json!([{"fact":"model","model":"m"},{"fact":"usage"},{"fact":"todos","todos":[]}]));
    assert!(matches!(it.state(), State::Unknown(_)));
    assert!(harness::may_give(it.desk.model(), it.agent).is_err());
    it.begin();
    it.dialog();
    it.prints("\x1b]7501;state=working\x07");
    assert!(matches!(it.state(), State::Working(_)));
    let mut waiter = it.desk.program(crate::engine::testing::for_script());
    let wait: deckhand_protocol::command::agents::Wait = serde_json::from_value(json!({ "any": [{ "kind":"agent", "agent":it.agent }] })).unwrap();
    it.desk.asks(&mut waiter, wait);
    assert_eq!(it.desk.answer(&mut waiter), Heard::Pending);
    it.stop();
    it.desk.later(Duration::from_secs(20));
    assert!(matches!(it.state(), State::Unknown(_)));
    assert!(!it.row().unseen);
    it.desk.later(Duration::ZERO);
    assert!(it.desk.heard(&mut waiter).is_empty());
    it.prints("\x1b]7501;state=idle\x07");
    assert!(harness::may_give(it.desk.model(), it.agent).is_err());
    it.stop();
    assert_eq!(harness::may_give(it.desk.model(), it.agent), Ok(()));
    it.desk.later(Duration::ZERO);
    assert_eq!(it.desk.answer(&mut waiter), Heard::Finished(Box::new(Heard::Done)));
    it.begin();
    it.prints("\x1b]7501;state=working\x07");
    it.prints("\x1b]7501;state=idle\x07");
    it.desk.later(Duration::from_secs(20));
    assert!(matches!(it.state(), State::Unknown(_)), "Escape without a Stop");
}

#[test]
fn a_turn_finishes_once_in_either_order_of_stop_and_idle() {
    for idle_first in [false, true] {
        for (how, bell) in [(TurnEnd::Finished, NoticeKind::Finished), (TurnEnd::Question, NoticeKind::Waiting), (TurnEnd::Failed, NoticeKind::Error)] {
            let mut it = Tab::new();
            it.begin();
            it.prints("\x1b]7501;state=working\x07");
            let idle = |it: &mut Tab| it.prints("\x1b]7501;state=idle\x07");
            let stop = |it: &mut Tab| it.says(json!([{"fact":"turn_ended","how":how}]));
            if idle_first {
                idle(&mut it)
            } else {
                stop(&mut it)
            }
            it.desk.later(Duration::from_millis(50));
            assert!(matches!(it.state(), State::Working(_)));
            assert!(!it.row().unseen && it.window.views.views().notifications.as_ref().unwrap().rows.is_empty());
            if idle_first {
                stop(&mut it)
            } else {
                idle(&mut it)
            }
            assert!(matches!(it.state(), State::Idle(end) if end.after == Some(how)));
            assert!(it.row().unseen);
            let notices = &it.window.views.views().notifications.as_ref().unwrap().rows;
            assert_eq!(notices.len(), 1);
            assert_eq!(notices[0].kind, bell);
        }
    }
}

#[test]
fn neither_a_late_dialog_nor_an_idle_prompt_loses_a_pending_stop() {
    let mut it = Tab::new();
    it.begin();
    it.prints("\x1b]7501;state=working\x07");
    it.says(json!([{"fact":"turn_ended","how":"question"}]));
    it.late(2, json!([{"fact":"dialog_opened","dialog":"permission_prompt","question":"May I?"}]));
    assert!(matches!(it.state(), State::Working(_)));
    it.says(json!([{"fact":"turn_ended"}]));
    it.prints("\x1b]7501;state=idle\x07");
    assert_eq!(it.row().mark, Mark::Question);
}

#[test]
fn a_terminal_dialog_lasts_only_while_blocked_even_before_the_first_hook() {
    for next in ["idle", "clear"] {
        for known in [true, false] {
            let mut it = Tab::new();
            if known {
                it.stop();
            }
            it.prints("\x1b]7501;state=blocked\x07");
            assert_eq!(it.row().mark, Mark::Waiting);
            assert!(matches!(it.state(), State::NeedsUser(_)) && activity::asks_there(it.desk.model(), it.agent));
            it.prints(&format!("\x1b]7501;state={next}\x07"));
            assert!(!activity::asks_there(it.desk.model(), it.agent));
            assert!(matches!((known, it.state()), (true, State::Idle(_)) | (false, State::Unknown(_))));
        }
    }
}

#[test]
fn a_working_screen_does_not_overtake_a_hook_in_flight() {
    let mut it = Tab::new();
    it.begin();
    it.dialog();
    it.desk.later(Duration::from_millis(10));
    it.prints("\x1b]7501;state=working\x07");
    assert!(matches!(it.state(), State::Working(_)));
    it.prints("\x1b]7501;state=idle\x07");
    it.late(5, json!([{"fact":"turn_ended","how":"failed"}]));
    assert_eq!(it.row().mark, Mark::Error);
}

#[test]
fn a_dialog_tied_with_the_last_turn_is_not_hidden() {
    let mut it = Tab::new();
    it.stop();
    it.prints("\x1b]7501;state=working\x07");
    assert!(matches!(it.state(), State::Unknown(_)));
    it.late(1, json!([{"fact":"dialog_opened","dialog":"permission_prompt","question":"May I?"}]));
    assert_eq!(it.row().mark, Mark::Waiting);
}

#[test]
fn questions_are_not_dialogs_and_a_stop_after_a_dialog_rings_once() {
    let mut it = Tab::new();
    it.begin();
    it.dialog();
    assert_eq!(it.row().mark, Mark::Waiting);
    it.stop();
    assert!(it.row().unseen);
    let bell = |it: &Tab| it.window.views.views().notifications.as_ref().unwrap().rows[0].clone();
    let first = bell(&it);
    assert_eq!(first.kind, NoticeKind::Finished);
    it.stop();
    it.row();
    assert_eq!(first, bell(&it));
    let asks = json!([{"fact":"turn_ended","how":"question"}]);
    it.says(asks.clone());
    it.says(json!([{"fact":"compacted"},{"fact":"turn_ended"}]));
    assert_eq!(it.row().mark, Mark::Question);
    assert!(!activity::asks_there(it.desk.model(), it.agent));
    it.stop();
    assert_ne!(it.row().mark, Mark::Question, "/loop");
    it.says(asks);
    it.dialog();
    it.says(json!([{"fact":"turn_ended"}]));
    assert_ne!(it.row().mark, Mark::Question);
    it.begin();
    it.says(json!([{"fact":"turn_ended","how":"failed"}]));
    assert!(matches!(it.state(), State::Idle(idle) if idle.after == Some(TurnEnd::Failed)));
    assert_eq!(it.row().mark, Mark::Error);
}

#[test]
fn silence_begins_at_a_prompt_and_dismissals_name_their_banner_and_run() {
    let mut it = Tab::at("2.1.294");
    let old = it.shown().banner.unwrap();
    assert_eq!(old.kind, BannerKind::TooOld);
    it.prints("\x1b]7501;state=blocked\x07");
    it.desk.later(Duration::from_secs(50));
    it.prints("\x1b]7501;state=idle\x07");
    it.desk.later(Duration::from_millis(19_999));
    assert_eq!(it.shown().banner.as_ref(), Some(&old));
    it.desk.later(Duration::from_millis(1));
    let silent = it.shown().banner.unwrap();
    assert_eq!(silent.kind, BannerKind::Silent);
    assert_eq!(it.dismiss(&old), Heard::Refused(ErrorCode::Stale));
    let stale = Banner { revision: Some(Serial::random(silent.revision.unwrap().get() + 1)), ..silent.clone() };
    assert_eq!(it.dismiss(&stale), Heard::Refused(ErrorCode::Stale));
    assert_eq!(it.dismiss(&silent), Heard::Done);
    assert_eq!(it.shown().banner.as_ref(), Some(&old));
    it.begin();
    assert_eq!(it.dismiss(&old), Heard::Done);
    it.desk.restart(Ends::Killed);
    it.desk.attaches();
    it.window = it.desk.window();
    it.desk.watch(&mut it.window, &[ViewName::Tabs]);
    assert!(it.shown().banner.is_none());
}

#[test]
fn the_version_hint_can_be_dismissed_immediately_after_the_hooks_hint() {
    let mut it = Tab::at("2.1.294");
    let old = it.shown().banner.unwrap();
    it.prints("\x1b]7501;state=idle\x07");
    it.desk.later(Duration::from_secs(20));
    let silent = it.shown().banner.unwrap();
    assert_eq!(silent.kind, BannerKind::Silent);
    assert_eq!(it.dismiss(&silent), Heard::Done);
    assert_eq!(it.dismiss(&old), Heard::Done);
    assert!(it.shown().banner.is_none());
}

#[test]
fn a_snapshot_that_overtook_a_native_start_cannot_end_it() {
    let mut it = Tab::new();
    it.begin();
    let listed = json!([{"fact":"tasks","running":[{"task":"a","kind":"subagent","title":"Explore"}]},{"fact":"turn_ended","how":"finished"}]);
    it.says(listed.clone());
    let first = it.state();
    assert!(matches!(first, State::WaitingOnBackground(_)));
    it.late(2, json!([{"fact":"task_began","task":"a","kind":"subagent","title":"Explore"}]));
    it.says(listed);
    it.says(json!([{"fact":"tasks","running":[]}]));
    assert_eq!(it.state(), first);
    it.says(json!([{"fact":"task_ended","task":"a"}]));
    assert!(matches!(it.state(), State::Idle(_)));
}

#[test]
fn snapshots_never_census_siblings_or_count_cards() {
    let mut it = Tab::new();
    it.begin();
    for n in 1..=18 {
        it.says(json!([{"fact":"task_began","task":format!("a{n}"),"kind":"subagent","title":"Explore"}]));
    }
    it.says(json!([{"fact":"tasks","background":true,"running":[{"task":"a2","kind":"subagent","title":"Explore"}]}]));
    it.says(json!([{"fact":"task_ended","task":"a1"},{"fact":"tasks","background":true,"running":[]} ]));
    it.stop();
    it.desk.later(Duration::from_secs(3600));
    assert!(matches!(it.state(), State::WaitingOnBackground(bg) if bg.what.as_slice().len() == 17));
    assert_eq!(it.shown().panels.unwrap()[0].rows.len(), 16);
    for n in 2..=18 {
        it.says(json!([{"fact":"task_ended","task":format!("a{n}")}]));
    }
    assert!(matches!(it.state(), State::Idle(_)));
    assert!(it.panels().contains("Explore"));
    it.begin();
    assert!(!it.panels().contains("Explore"));
    let running: Vec<_> = (1..=20).map(|n| json!({"task":format!("t{n}"),"kind":"command","title":"Build"})).collect();
    it.says(json!([{"fact":"tasks","running":running,"background":true},{"fact":"turn_ended","how":"finished"}]));
    assert!(matches!(it.state(), State::WaitingOnBackground(bg) if bg.what.as_slice().len() == 20));
    assert!(it.panels().contains("+4 more running"));
}

#[test]
fn one_launch_keeps_one_name_and_work_holds_idle_without_leaking_commands() {
    let mut it = Tab::new();
    it.begin();
    let launch = json!([{"fact":"task_began","task":"b9xyz","kind":"command","title":"Build","command":"private invocation"}]);
    it.says(launch.clone());
    let snapshot = json!([{"fact":"tasks","background":true,"running":[{"task":"task-b9xyz","kind":"command","title":"Other"}, {"task":"wake","kind":"timer","title":"private prompt","command":"private prompt"}]},{"fact":"turn_ended","how":"finished"}]);
    it.says(snapshot.clone());
    let State::WaitingOnBackground(first) = it.state() else { panic!() };
    it.says(snapshot);
    it.says(json!([{"fact":"tasks","cut":true,"background":true,"running":[]}]));
    it.stop();
    assert_eq!(it.state(), State::WaitingOnBackground(first));
    let record = activity::record(it.desk.model(), it.agent).unwrap();
    assert_eq!(record.tasks().count(), 2);
    assert_eq!(record.tasks().next().unwrap().title.as_str(), "Build");
    assert!(!format!("{:?}", record.tasks().collect::<Vec<_>>()).contains("private"));
    assert!(!it.panels().contains("private"));
    it.says(json!([{"fact":"tasks","background":true,"running":[]}]));
    assert!(matches!(it.state(), State::Idle(_)));
    it.begin();
    it.says(launch.clone());
    it.stop();
    it.late(2, launch);
    assert!(matches!(it.state(), State::Idle(_)));
}

#[test]
fn an_ambiguous_launch_is_not_joined() {
    let mut it = Tab::new();
    it.begin();
    for id in ["b9xyz", "9xyz"] {
        it.says(json!([{"fact":"task_began","task":id,"kind":"command","title":"Launch"}]));
    }
    it.says(json!([{"fact":"tasks","background":true,"running":[{"task":"task-b9xyz","kind":"command","title":"Listed"}]}]));
    let record = activity::record(it.desk.model(), it.agent).unwrap();
    assert_eq!(record.tasks().find(|row| row.ended.is_none()).unwrap().title.as_str(), "Listed");
}

#[test]
fn task_tools_are_shared_todos_and_a_subagent_owns_its_tools_and_list() {
    let mut it = Tab::new();
    it.begin();
    it.says(json!([{"fact":"todo","todo":"1","state":"done"},{"fact":"todo","todo":"2","removed":true}]));
    it.late(5, json!([{"fact":"todo","todo":"1","state":"pending","text":"Fix it"},{"fact":"todo","todo":"2","text":"Gone"}]));
    it.says(json!([{"fact":"todos","subagent":"missing","todos":[{"text":"Unknown","state":"working"}]}]));
    it.stop();
    assert!(matches!(it.state(), State::Idle(_)));
    assert_eq!(serde_json::to_value(it.shown().todos).unwrap(), json!([{"text":"Fix it","state":"done"}]));
    it.says(json!([{"fact":"todos","todos":[{"text":"Main","state":"pending"}]}]));
    it.says(json!([{"fact":"task_began","task":"a","kind":"subagent","title":"Find it"},{"fact":"todos","subagent":"a","todos":[{"text":"Search","state":"working"},{"text":"Plan","state":"done"}]}]));
    assert_eq!(serde_json::to_value(it.shown().todos).unwrap(), json!([{"text":"Main","state":"pending"}]));
    it.says(json!([{"fact":"task_output","task":"a","tool":"Read"}]));
    it.late(2, json!([{"fact":"task_output","task":"a","tool":"Write"}]));
    it.late(4, json!([{"fact":"todos","subagent":"a","todos":[]}]));
    let panel = it.panels();
    assert!(panel.contains("Todos 1/2") && panel.contains("Plan"), "{panel}");
    assert!(panel.contains("Read") && !panel.contains("Write") && panel.contains("2 steps") && panel.contains("Search"), "{panel}");
    it.says(json!([{"fact":"task_ended","task":"a"}]));
    let done = it.panels();
    assert!(done.contains("Todos 1/2") && done.contains("2 steps") && !done.contains("Search"));
}

#[test]
fn deleting_tasks_makes_room_for_new_todos() {
    let mut it = Tab::new();
    for id in 1..=101 {
        let todo = id.to_string();
        it.says(json!([{"fact":"todo","todo":todo,"text":"Old"},{"fact":"todo","todo":todo,"removed":true}]));
    }
    it.late(102, json!([{"fact":"todo","todo":"1","text":"Gone"}]));
    it.late(3, json!([{"fact":"todo","todo":"101","text":"Gone"}]));
    it.says(json!([{"fact":"todo","todo":"102","text":"New"}]));
    assert_eq!(serde_json::to_value(it.shown().todos).unwrap(), json!([{"text":"New","state":"pending"}]));
}

#[test]
fn state_from_a_stand_in_claude_tab_answers_within_200_ms() {
    let mut it = Tab::new();
    it.stop();
    let start = Instant::now();
    it.desk.asks(&mut it.hook, StateGet { select: None, after: None });
    let reply = it.desk.reply::<StateGet>(&mut it.hook);
    assert!(start.elapsed() < Duration::from_millis(200));
    assert!(reply.agents.iter().any(|row| row.agent == it.agent));
}

#[test]
fn restarting_warns_of_the_tasks_but_not_their_commands() {
    use deckhand_protocol::command::agents::{AgentRestart, AgentSet, OneAgent};
    let mut it = Tab::new();
    it.begin();
    it.says(json!([{"fact":"tasks","background":true,"running":[
        {"task":"a","kind":"command","title":"Check the build","command":"private invocation"},
        {"task":"b","kind":"command","title":"private invocation","command":"private invocation"}
    ]},{"fact":"turn_ended","how":"finished"}]));
    let which = AgentSet::One(OneAgent { agent: AgentRef::Agent(it.agent) });
    it.desk.asks(&mut it.window, AgentRestart { which, losing_work: None });
    let Heard::Asks(_, said, _) = it.desk.answer(&mut it.window) else { panic!("asked before a restart") };
    assert!(said.contains("Check the build") && said.contains("shell #b") && !said.contains("private"), "{said}");
}

#[test]
fn a_new_conversation_drops_the_private_lists_but_compaction_keeps_them() {
    let mut it = Tab::new();
    let conversation = |tab: &mut Tab, name: &str| {
        tab.desk.later(Duration::from_millis(1));
        let conversation = serde_json::from_value(json!({"conversation":name,"resumed":false})).unwrap();
        tab.desk.asks(&mut tab.hook, AgentReport { conversation: Some(conversation), facts: vec![], began: None, delivery_digest: None, takes_news: None });
        assert_eq!(tab.desk.answer(&mut tab.hook), Heard::Done);
    };
    conversation(&mut it, "conv_first");
    it.stop();
    it.says(json!([{"fact":"todos","todos":[{"text":"Main","state":"pending"}]}, {"fact":"task_began","task":"a","kind":"subagent","title":"Look"}]));
    it.says(json!([{"fact":"compacted"}]));
    assert!(it.shown().todos.is_some() && it.shown().panels.is_some());
    conversation(&mut it, "conv_another");
    assert!(it.shown().todos.is_none() && it.shown().panels.is_none());
    assert!(matches!(it.state(), State::Unknown(_)));
}

#[test]
fn overdue_contradictions_stay_unknown_across_screen_changes_and_preserve_deadlines() {
    // 1. Escape (`Idle` without `Stop`) -> 20 s -> `Working` stays `Unknown`.
    let mut it = Tab::new();
    it.begin();
    it.prints("\x1b]7501;state=working\x07");
    it.prints("\x1b]7501;state=idle\x07");
    it.desk.later(Duration::from_secs(20));
    let State::Unknown(first) = it.state() else { panic!("expected Unknown") };
    it.prints("\x1b]7501;state=working\x07");
    assert_eq!(it.state(), State::Unknown(first));

    // 2. Sustained `Stop` contradiction -> 20 s -> `clear` -> `working` stays `Unknown` and keeps the `Stop` barrier.
    let mut it = Tab::new();
    it.begin();
    it.prints("\x1b]7501;state=working\x07");
    it.stop();
    it.desk.later(Duration::from_secs(20));
    let State::Unknown(first) = it.state() else { panic!("expected Unknown") };
    it.prints("\x1b]7501;state=clear\x07");
    it.prints("\x1b]7501;state=working\x07");
    assert_eq!(it.state(), State::Unknown(first.clone()));
    it.late(20_005, json!([{"fact":"turn_began","prompt":"Old"}]));
    assert_eq!(it.state(), State::Unknown(first));

    // 3. `Idle` -> `blocked` -> `Idle` keeps the original deadline and never resets overdue `Unknown`.
    let mut it = Tab::new();
    it.begin();
    it.prints("\x1b]7501;state=working\x07");
    it.prints("\x1b]7501;state=idle\x07");
    it.desk.later(Duration::from_secs(12));
    it.prints("\x1b]7501;state=blocked\x07");
    it.prints("\x1b]7501;state=idle\x07");
    it.desk.later(Duration::from_secs(8));
    let State::Unknown(first) = it.state() else { panic!("deadline should not extend") };
    it.prints("\x1b]7501;state=clear\x07");
    it.prints("\x1b]7501;state=idle\x07");
    assert_eq!(it.state(), State::Unknown(first));
}

#[test]
fn a_mismatched_delayed_subagent_start_never_breaks_command_task_invariants() {
    let mut it = Tab::new();
    it.begin();
    it.desk.later(Duration::from_millis(10));
    it.says(json!([{"fact":"tasks","background":true,"running":[{"task":"a","kind":"command","title":"Build"}]}]));
    it.late(5, json!([{"fact":"task_began","task":"a","kind":"subagent","title":"Explore"}]));
    let record = activity::record(it.desk.model(), it.agent).unwrap();
    assert_eq!(record.check(), Ok(()));
}

#[test]
fn answered_dialogs_reject_replays_and_startup_answers_never_fabricate_a_turn() {
    let mut it = Tab::new();
    it.begin();
    it.dialog();
    assert!(matches!(it.state(), State::NeedsUser(_)));
    it.prints("\x1b]7501;state=working\x07");
    assert!(matches!(it.state(), State::Working(_)));
    it.late(2, json!([{"fact":"dialog_opened","dialog":"permission_prompt","question":"May I?","waits_for":"permission"}]));
    assert!(matches!(it.state(), State::Working(_)));

    // Answering a startup terminal dialog before any hook must not fabricate a running turn.
    let mut it = Tab::new();
    it.prints("\x1b]7501;state=blocked\x07");
    assert!(matches!(it.state(), State::NeedsUser(_)));
    it.prints("\x1b]7501;state=working\x07");
    it.prints("\x1b]7501;state=idle\x07");
    it.says(json!([{"fact":"turn_ended"}]));
    assert!(!it.row().unseen);
    assert!(it.window.views.views().notifications.as_ref().unwrap().rows.is_empty());
}

#[test]
fn only_the_launch_changes_and_the_users_agents_and_status_line_win() {
    use crate::engine::testing::{a_worker, disk::Disk};
    use crate::harness::Harness;
    let disk = Disk::default();
    let mut worker = a_worker(disk.files());
    let home = Place::new("/acct").unwrap();
    let folder = Place::new("/work").unwrap();
    let (cli, plugin, managed) = if cfg!(target_os = "macos") {
        ("/app/Deckhand Core.app/Contents/MacOS/deckhand", "/app/Deckhand Core.app/Contents/Resources/integrations/claude-code", "/Library/Application Support/ClaudeCode/managed-settings.json")
    } else {
        ("/app/deckhand", "/app/claude-code", "/etc/claude-code/managed-settings.json")
    };
    disk.put(cli, "");
    disk.mode(cli, 0o755);
    disk.put(format!("{plugin}/.claude-plugin/plugin.json"), "{}");
    disk.put(format!("{plugin}/agents/worker.md"), "---\ndescription: Builds\ntools: Edit, Read\n---\nWork");
    let settings = json!({"statusLine":{"type":"command","command":"footer","padding":7}}).to_string();
    disk.put("/acct/settings.json", &*settings);
    let mut prepare = |args: &[&str]| {
        let options = harness::Preparation { flags: args.iter().map(|it| it.to_string()).collect(), installation: Place::new("/app").ok(), status_line: true, restricted: false };
        super::Code.prepare(&mut worker, &home, &folder, &options)
    };
    let wrapped = prepare(&["--settings", r#"{"theme":"dark"}"#]);
    assert!(wrapped.warnings.is_empty());
    let value = |key| -> Value { serde_json::from_str(&wrapped.flags.windows(2).find(|pair| pair[0] == key).unwrap()[1]).unwrap() };
    assert_eq!(value("--settings")["theme"], "dark");
    assert_eq!(value("--settings")["statusLine"]["padding"], 7);
    let bundled: Value = serde_json::from_str(wrapped.bundled_agents.as_deref().unwrap()).unwrap();
    assert_eq!(bundled["worker"]["tools"], json!(["Edit", "Read"]));
    assert_eq!(wrapped.sets[crate::usage::USERS_FOOTER].as_deref(), Some("footer"));
    for own in ["broken", "{", "[]", "file.json", r#"{"statusLine":{}}"#, r#"{"disableAllHooks":true}"#] {
        let theirs = prepare(&["--agents={}", "--settings", own]);
        assert_eq!(&theirs.flags[..3], &["--agents={}", "--settings", own]);
        assert_eq!(theirs.flags.len(), 5);
        assert!(!theirs.warnings.is_empty());
    }
    disk.put(managed, r#"{"allowManagedHooksOnly":true}"#);
    let theirs = prepare(&["--agents", "{}"]);
    assert_eq!(theirs.flags, ["--agents", "{}", "--plugin-dir", plugin]);
    assert!(theirs.warnings[0].as_str().contains("Managed"));
    assert_eq!(disk.get("/acct/settings.json").unwrap(), settings.as_bytes());
}

#[test]
fn claude_lists_only_switches_names_and_transports() {
    use crate::engine::testing::{a_worker, disk::Disk};
    use crate::harness::Harness;
    let disk = Disk::default();
    disk.put("/acct/settings.json", r#"{"enabledPlugins":{"yes@local":true,"no":false,"ignore":1}}"#);
    disk.put("/acct/.mcp.json", r#"{"mcpServers":{"a":{"command":"private"},"b":{"type":"HTTP","url":"private"},"c":{"type":"two words"},"d":false},"projects":{"private":{}}}"#);
    let lists = super::Code.lists(&mut a_worker(disk.files()), &Place::new("/acct").unwrap()).unwrap();
    assert_eq!(lists.plugins, [("yes@local".into(), true), ("no".into(), false)].into());
    assert_eq!(lists.servers, [("a".into(), Some("stdio".into())), ("b".into(), Some("http".into())), ("c".into(), None)].into());
    let harness::Models::These(models) = super::Code.has().models else { panic!() };
    assert!(models.iter().any(|model| model.as_str() == "sonnet"));
}

#[test]
fn claude_lookup_rechecks_identity_and_refuses_ambiguous_or_linked_files() {
    use crate::engine::testing::{a_worker, disk::Disk};
    use crate::harness::Harness;
    let disk = Disk::default();
    let home = Place::new("/acct").unwrap();
    let id = deckhand_protocol::id::ConversationId::named("one").unwrap();
    let find = || super::Code.find(&mut a_worker(disk.files()), &home, harness::Which::One(&id));
    let file = "/acct/projects/-work-a-b/one.jsonl";
    let other = "/acct/projects/other/one.jsonl";
    let text = "{\"sessionId\":\"one\",\"cwd\":\"/work/a-b\",\"type\":\"user\",\"message\":{\"role\":\"user\",\"content\":\"Go\"}}\n";
    disk.put(file, text);
    let first = find();
    assert_eq!(first.whole, Ok(()));
    assert_eq!(first.them[0].file, Place::new(file).ok());
    assert_eq!(first.them[0].folder, Place::new("/work/a-b").ok());
    disk.put(other, text);
    assert!(find().them.is_empty());
    disk.delete(other);
    for invalid in [text.trim().into(), text.replace("one", "two"), text.replace("\"type\"", "\"isSidechain\":true,\"type\""), text.replace("cwd", "where")] {
        disk.put(file, invalid);
        assert!(find().them.is_empty());
    }
    disk.delete(file);
    disk.put("/outside", text);
    disk.link(file, "/outside");
    assert!(find().them.is_empty());
    disk.delete(file);
    disk.put(file, text);
    disk.rename("/acct/projects", "/elsewhere");
    disk.link("/acct/projects", "/elsewhere");
    assert!(find().them.is_empty());

    // A symlinked account folder resolves to its canonical projects path, while linked transcripts inside stay rejected.
    let real_file = "/volumes/work/claude/projects/-work-a-b/one.jsonl";
    disk.put(real_file, text);
    disk.link("/acct-work", "/volumes/work/claude");
    let linked_home = Place::new("/acct-work").unwrap();
    let find_linked = || super::Code.find(&mut a_worker(disk.files()), &linked_home, harness::Which::One(&id));
    let ok = find_linked();
    assert_eq!(ok.whole, Ok(()));
    assert_eq!(ok.them[0].file, Place::new(real_file).ok());
    disk.delete(real_file);
    disk.link(real_file, "/outside");
    assert!(find_linked().them.is_empty());
}

#[test]
fn claude_accounts_need_no_readable_sign_in_and_removal_keeps_the_guard() {
    use deckhand_protocol::command::agents::{AgentAccountRemove, AgentAccountRename};
    let mut desk = Desk::with_adapters();
    let mut window = desk.window();
    desk.watch(&mut window, &[ViewName::Settings]);
    let home = setup().home;
    let folder = home.inside(".claude-work").unwrap();
    let marker = folder.inside(".credentials.json").unwrap();
    let disk = workspace::testing::files(&desk);
    disk.put(marker.path(), "");
    disk.mode(marker.path(), 0);
    let before = disk.thing(marker.path()).unwrap();
    desk.does(|cx| {
        launch::users_environment(cx, [("HOME".into(), home.into()), ("PATH".into(), "/programs".into())].into());
        harness::looks_anew(cx);
    });
    for job in ["OnDisk {", "Scans("] {
        while desk.is_at_work(job) {
            desk.works(job);
        }
    }
    desk.hears(&mut window);
    let rows = &window.views.views().settings.as_ref().unwrap().accounts;
    let work = rows.iter().find(|it| it.harness.as_str() == "claude" && it.account.as_str() == "Work").unwrap();
    assert_eq!(work.signed_in, Some(true));
    let harness = work.harness.clone();
    let account = work.account.clone();
    let label = "Other".parse().unwrap();
    desk.asks(&mut window, AgentAccountRename { harness: harness.clone(), account, label });
    assert_eq!(desk.answer(&mut window), Heard::Done);
    desk.asks(&mut window, AgentAccountRemove { harness: harness.clone(), account: "Other".parse().unwrap() });
    assert_eq!(desk.answer(&mut window), Heard::Done);
    assert!(!harness::accounts(desk.model(), &harness).unwrap().iter().any(|it| it.folder == folder));
    for _ in 0..2 {
        assert!(desk.there.0.borrow().guarded.iter().any(|it| it.folder == folder && it.removed));
        assert!(disk.thing(marker.path()).is_some_and(|it| before.is_still(&it)));
        desk.restart(Ends::Killed);
    }
}

#[test]
fn claude_managed_only_status_line_excludes_account_settings_and_keeps_user_flags() {
    use crate::{
        engine::{io::Work, testing::a_worker},
        library::{Folders, GiveRequest, export_given, gather_for_launch, reads_from, resolve_given},
        policy::StartedBy,
    };
    use deckhand_holder_wire::launch::Size;
    use deckhand_protocol::{
        caller::Placement,
        command::library::{Inherited, LibraryToolPolicy},
        which::{Place as Where, Yes},
    };

    let mut desk = Desk::with_adapters();
    desk.attaches();
    let disk = desk.there.0.borrow().files.clone();
    let bin = "/opt/bin";
    disk.put("/opt/claude/versions/2.1.295", "stand-in");
    disk.mode("/opt/claude/versions/2.1.295", 0o755);
    disk.link(format!("{bin}/claude"), "/opt/claude/versions/2.1.295");
    let setup = desk.model().engine.setup();
    let core = setup.data.inside(&format!("v2/core/{}", setup.installed.as_ref().unwrap())).unwrap();
    let (cli, plugin_rel) =
        if cfg!(target_os = "macos") { ("Deckhand Core.app/Contents/MacOS/deckhand", "Deckhand Core.app/Contents/Resources/integrations/claude-code") } else { ("deckhand", "claude-code") };
    disk.put(core.inside(cli).unwrap(), "stand-in");
    disk.mode(core.inside(cli).unwrap(), 0o755);
    let plugin = core.inside(plugin_rel).unwrap();
    disk.put(plugin.inside(".claude-plugin/plugin.json").unwrap(), "{}");
    disk.put(plugin.inside("agents/worker.md").unwrap(), "---\ndescription: Builds\n---\nWork");

    let home = desk.model().engine.home().unwrap().clone();
    let project_folder = Place::new("/work").unwrap();
    disk.folder(&project_folder);
    let main = Place::new("/library").unwrap();
    disk.folder(main.inside("skills").unwrap());
    disk.put(main.inside("instructions/AGENTS.md").unwrap(), "Managed rules.\n");
    disk.put(main.inside("instructions/agents/reader.md").unwrap(), "---\ndescription: Reads\nmode: read-only\npermissionMode: plan\n---\nInspect only.\n");
    desk.does(|cx| {
        launch::users_environment(cx, [("HOME".into(), String::from(home.clone())), ("PATH".into(), bin.into())].into());
        reads_from(cx, Folders { skills: main.inside("skills"), instructions: main.inside("instructions"), own: vec![] });
    });

    let mut window = desk.window();
    desk.asks(&mut window, LibraryToolPolicy { place: Where::Default(Yes), managed_only: Inherited::On });
    assert_eq!(desk.answer(&mut window), Heard::Pending);
    crate::ledger::testing::rests(&mut desk);
    let CoreMessage::Finished(Finished { answer, .. }) = desk.hears(&mut window).pop().unwrap() else { panic!() };
    answer.read::<LibraryToolPolicy>().unwrap();

    let make_wish = |n: u64, flags: Vec<String>| harness::Wish {
        agent: AgentId::here(n),
        owner: launch::Owner::Tab(TabId::here(n)),
        session: None,
        harness: "claude".parse().unwrap(),
        by: StartedBy::User { role: AgentRole::TabAgent, asked: None },
        by_hand: true,
        gives_flags: true,
        unwatched: false,
        use_default_for_now: false,
        warned: vec![],
        project: None,
        folder: project_folder.clone(),
        placement: Placement::Host,
        title: None,
        talk: harness::Talk::New,
        atlas: None,
        anew: false,
        chosen: harness::Chosen { flags, ..Default::default() },
        picked: None,
        prompt: None,
        tools: vec![],
        size: Some(Size { columns: 80, rows: 24, width: 0, height: 0 }),
    };
    let look = |d: &mut Desk, w: &harness::Wish| {
        let looks = d.tries(|cx| harness::looks(cx, w)).unwrap();
        looks.work(&mut a_worker(disk.files())).unwrap()
    };
    let export = |d: &Desk, facts: &harness::EffectiveLaunch| {
        let req = GiveRequest {
            project: facts.project,
            folder: facts.folder.clone(),
            account: facts.account.clone(),
            pi_home: facts.pi_home.clone(),
            harness: facts.harness.clone(),
            model: facts.model.clone(),
            is_atlas: facts.is_atlas,
            is_chat: facts.is_chat,
            shared_profile: facts.shared_profile,
            user_args: facts.user_args.clone(),
            codex_version: facts.version,
            mcp_problem: None,
            claude_has_managed_mcp: matches!(facts.mcp, harness::McpFacts::Claude { managed: true }),
            codex_mcp_server_ids: vec![],
            copilot_mcp_server_ids: vec![],
        };
        let gathered = gather_for_launch(d.model(), &req).unwrap().work(&mut a_worker(disk.files())).unwrap();
        let given = resolve_given(d.model(), &req, &gathered).unwrap();
        assert!(given.managed_only.on);
        export_given(&given, d.model().engine.data(), &req).unwrap()
    };
    let settings_json = |argv: &[String]| -> Option<Value> { argv.windows(2).find(|pair| pair[0] == "--settings").map(|pair| serde_json::from_str(&pair[1]).unwrap()) };
    let footer_env = |env: &[String]| -> Option<String> {
        let prefix = format!("{}=", crate::usage::USERS_FOOTER);
        env.iter().find_map(|entry| entry.strip_prefix(&prefix).map(str::to_owned))
    };

    // (a) Account settings.json defines a statusLine with command + padding.
    let acct_settings = home.inside(".claude/settings.json").unwrap();
    disk.put(&acct_settings, json!({"statusLine":{"type":"command","command":"my-bar","padding":7}}).to_string());

    // Unstaged launch still wraps with the account's statusLine (no regression when delivery.is_none()).
    let unstaged_wish = make_wish(1, vec![]);
    let saw = look(&mut desk, &unstaged_wish);
    let begun = desk.tries(|cx| harness::start(cx, &unstaged_wish, &saw)).unwrap();
    assert!(begun.warnings.is_empty());
    desk.holder(|h| h.reads_all());
    let launch = desk.there.0.borrow().holder.launch(begun.child);
    assert_eq!(footer_env(&launch.env).as_deref(), Some("my-bar"));
    assert_eq!(settings_json(&launch.argv).unwrap()["statusLine"]["padding"], 7);

    // Managed-only staged launch MUST exclude account settings.json from DECKHAND_STATUSLINE_USER and --settings.
    let managed_wish = make_wish(2, vec![]);
    let saw = look(&mut desk, &managed_wish);
    let facts = desk.tries(|cx| harness::effective_launch(cx, &managed_wish, &saw)).unwrap();
    let plan = export(&desk, &facts);
    assert!(plan.args.windows(2).any(|pair| pair == ["--setting-sources", "project,local"]));
    let inputs =
        harness::LaunchInputs { stage_dir: &plan.stage_dir, args: &plan.args, env: &plan.env, codex_skills_catalog: plan.codex_skills_catalog.as_deref(), delivery_digest: plan.delivery_digest };
    let begun = desk
        .tries(|cx| {
            let begun = harness::start_prepared(cx, &managed_wish, &saw, &facts, &inputs)?;
            cx.model[crate::probe::Probe].set("child.2", &begun.child.get().to_string());
            Ok(begun)
        })
        .unwrap();
    assert!(begun.warnings.is_empty(), "unexpected warnings: {:?}", begun.warnings);
    desk.holder(|h| h.reads_all());
    desk.holder(|h| vec![h.starts(begun.child)]);
    let launch = desk.there.0.borrow().holder.launch(begun.child);
    assert_eq!(footer_env(&launch.env).as_deref(), Some(""));
    let wrapped = settings_json(&launch.argv).expect("managed-only must still wrap Deckhand status line");
    assert!(wrapped["statusLine"]["command"].as_str().unwrap().ends_with(" statusline"));
    assert!(wrapped["statusLine"].get("padding").is_none(), "account padding leaked into --settings: {wrapped}");
    assert_eq!(launch.argv.windows(2).filter(|pair| *pair == ["--setting-sources", "project,local"]).count(), 1);
    assert!(harness::started(desk.model(), managed_wish.agent).unwrap().chosen.flags.is_empty());

    // Project settings.json MUST still apply under --setting-sources project,local.
    let project_settings = project_folder.inside(".claude/settings.json").unwrap();
    disk.put(&project_settings, json!({"statusLine":{"type":"command","command":"proj-bar","padding":3}}).to_string());
    let proj_wish = make_wish(3, vec![]);
    let saw = look(&mut desk, &proj_wish);
    let facts = desk.tries(|cx| harness::effective_launch(cx, &proj_wish, &saw)).unwrap();
    let plan = export(&desk, &facts);
    let inputs =
        harness::LaunchInputs { stage_dir: &plan.stage_dir, args: &plan.args, env: &plan.env, codex_skills_catalog: plan.codex_skills_catalog.as_deref(), delivery_digest: plan.delivery_digest };
    let begun = desk.tries(|cx| harness::start_prepared(cx, &proj_wish, &saw, &facts, &inputs)).unwrap();
    assert!(begun.warnings.is_empty());
    desk.holder(|h| h.reads_all());
    let launch = desk.there.0.borrow().holder.launch(begun.child);
    assert_eq!(footer_env(&launch.env).as_deref(), Some("proj-bar"));
    assert_eq!(settings_json(&launch.argv).unwrap()["statusLine"]["padding"], 3);
    disk.delete(&project_settings);

    // (b) Account settings.json sets disableAllHooks: true.
    disk.put(&acct_settings, json!({"disableAllHooks":true}).to_string());

    // Unstaged launch still respects account disableAllHooks and warns.
    let unstaged_hooks_off = make_wish(4, vec![]);
    let saw = look(&mut desk, &unstaged_hooks_off);
    let begun = desk.tries(|cx| harness::start(cx, &unstaged_hooks_off, &saw)).unwrap();
    assert!(begun.warnings.iter().any(|w| w.as_str().contains("hooks are disabled")));
    desk.holder(|h| h.reads_all());
    assert!(settings_json(&desk.there.0.borrow().holder.launch(begun.child).argv).is_none());

    // Managed-only staged launch MUST ignore account disableAllHooks: wraps status line with no HooksOff warning.
    let managed_hooks_off = make_wish(5, vec![]);
    let saw = look(&mut desk, &managed_hooks_off);
    let facts = desk.tries(|cx| harness::effective_launch(cx, &managed_hooks_off, &saw)).unwrap();
    let plan = export(&desk, &facts);
    let inputs =
        harness::LaunchInputs { stage_dir: &plan.stage_dir, args: &plan.args, env: &plan.env, codex_skills_catalog: plan.codex_skills_catalog.as_deref(), delivery_digest: plan.delivery_digest };
    let begun = desk
        .tries(|cx| {
            let begun = harness::start_prepared(cx, &managed_hooks_off, &saw, &facts, &inputs)?;
            cx.model[crate::probe::Probe].set("child.5", &begun.child.get().to_string());
            Ok(begun)
        })
        .unwrap();
    assert!(begun.warnings.is_empty(), "false HooksOff warning emitted under managed-only: {:?}", begun.warnings);
    desk.holder(|h| h.reads_all());
    desk.holder(|h| vec![h.starts(begun.child)]);
    let launch = desk.there.0.borrow().holder.launch(begun.child);
    assert!(settings_json(&launch.argv).is_some(), "status line must be wrapped when account disableAllHooks is excluded");
    assert_eq!(footer_env(&launch.env).as_deref(), Some(""));
    assert!(harness::started(desk.model(), managed_hooks_off.agent).unwrap().chosen.flags.is_empty());

    // (c) User explicitly passed --setting-sources user: exporter omits --setting-sources, account settings apply,
    //     and a conflicting staged --setting-sources is refused.
    disk.put(&acct_settings, json!({"statusLine":{"type":"command","command":"my-bar","padding":7}}).to_string());
    let user_sources_wish = make_wish(6, vec!["--setting-sources".into(), "user".into()]);
    let saw = look(&mut desk, &user_sources_wish);
    let facts = desk.tries(|cx| harness::effective_launch(cx, &user_sources_wish, &saw)).unwrap();
    let plan = export(&desk, &facts);
    assert!(!plan.args.iter().any(|a| a == "--setting-sources"));
    let conflict_args = vec!["--setting-sources".into(), "project,local".into()];
    let conflict =
        harness::LaunchInputs { stage_dir: &plan.stage_dir, args: &conflict_args, env: &plan.env, codex_skills_catalog: plan.codex_skills_catalog.as_deref(), delivery_digest: plan.delivery_digest };
    assert_eq!(desk.tries(|cx| harness::start_prepared(cx, &user_sources_wish, &saw, &facts, &conflict)).unwrap_err().code(), ErrorCode::BadArguments);
    let inputs =
        harness::LaunchInputs { stage_dir: &plan.stage_dir, args: &plan.args, env: &plan.env, codex_skills_catalog: plan.codex_skills_catalog.as_deref(), delivery_digest: plan.delivery_digest };
    let begun = desk
        .tries(|cx| {
            let begun = harness::start_prepared(cx, &user_sources_wish, &saw, &facts, &inputs)?;
            cx.model[crate::probe::Probe].set("child.6", &begun.child.get().to_string());
            Ok(begun)
        })
        .unwrap();
    assert!(begun.warnings.is_empty());
    desk.holder(|h| h.reads_all());
    desk.holder(|h| vec![h.starts(begun.child)]);
    let launch = desk.there.0.borrow().holder.launch(begun.child);
    assert_eq!(footer_env(&launch.env).as_deref(), Some("my-bar"));
    assert_eq!(settings_json(&launch.argv).unwrap()["statusLine"]["padding"], 7);
    assert_eq!(harness::started(desk.model(), user_sources_wish.agent).unwrap().chosen.flags, ["--setting-sources", "user"]);
}
