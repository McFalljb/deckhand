//! Who sees which agent, and what of it: in all that anybody can get.

use deckhand_protocol::{
    command::{
        agents::AgentStop,
        desk::{NoticeKind, NoticeList},
    },
    hello::PluginHello,
    message::ClientMessage,
    plugin::PluginCapability,
    text::Sha256,
};

use super::*;
use crate::engine::tokens;

/// Every text that a harness, a model or another agent can supply. Each carries a folder.
const MARKS: [&str; 16] = ["MODEL", "THINKING", "TITLE", "TASK", "OUTPUT", "WHY", "GAVE", "WARNING", "MISSES", "QUOTA", "WORDS", "RESULT", "PROMPT", "QUESTION", "CHILD", "OFCHILD"];
fn says(mark: &str) -> String {
    format!("{mark}: see /home/ada/work/{mark}-x.md")
}

/// All that `who` was sent, as text: messages and views.
fn gets(team: &mut Team, who: &mut Someone, all: &mut String) {
    for message in team.desk.hears(who) {
        *all += &serde_json::to_string(&message).unwrap();
    }
    *all += &serde_json::to_string(who.views.views()).unwrap();
}

#[test]
fn nobody_gets_more_of_an_agent_than_they_may_see() {
    let on = |new: New, account: &str| {
        let account = Some(Account { name: Line::new(account).unwrap(), folder: Place::new(&format!("/home/ada/.{account}")).unwrap() });
        New { known: Known { account, ..new.known }, ..new }
    };
    let mut team = Team::new();
    // 1 is who it is about. 4 has started it, and it starts 2: both are on another account. 3 will fail.
    team.starts(4, on(new(4), "other"));
    let named = New { known: Known { title: title(&says("TITLE"), false), ..new(1).known }, ..child_of(4, 1, false) };
    team.starts(1, on(named, "work"));
    team.starts(3, on(new(3), "work"));
    // 5 may see all of its account's, and so may 6, which is on a third one.
    team.starts(5, on(new(5), "work"));
    team.starts(6, on(new(6), "third"));
    team.desk.does(|cx| [5, 6].into_iter().for_each(|n| testing::may(cx, n, Level::Free, Some(Reach::AllLocal))));
    let given = |caller, gets| Token { caller, gets, tab: None, session: None, good: Good::Anywhere };
    let package = Sha256([1; 32]);
    let mut token = None;
    let plugin = given(Caller::Plugin { plugin: "notes".parse().unwrap() }, Gets::Plugin { package, may: vec![PluginCapability::ReadState] });
    team.desk.does(|cx| token = Some(tokens::give(cx, plugin)));
    let plugin = team.desk.opens(Peer::Program { line: vec![testing::program(300)], ours: None }, Client::Plugin(PluginHello { token: token.unwrap(), package })).unwrap();
    let mut readers = vec![
        ("the window", team.window.clone()),
        ("a script", team.desk.program(given(Caller::Script {}, Gets::Nothing))),
        ("a browser", team.desk.browser()),
        ("one of its account", team.links.remove(&5).unwrap()),
        ("a stranger", team.links.remove(&6).unwrap()),
        ("a plugin", plugin),
    ];
    let listen = |since| ClientMessage::EventsSubscribe(EventsSubscribe { only: None, session: None, project: None, harness: None, since });
    let mut got = vec![String::new(); readers.len()];
    for (_, reader) in &mut readers {
        team.desk.watch(reader, &[ViewName::Agents, ViewName::Notifications]);
        team.desk.says(reader, &listen(None));
    }

    let stages: [&dyn Fn(&mut Team); 5] = [
        &|team| {
            team.desk.does(|cx| warned(cx, agent(1), Line::new(says("MISSES")).unwrap()));
            team.reports(1, &[now(false, &[]), json!({ "fact": "model", "model": says("MODEL"), "thinking": says("THINKING") })]);
            team.reports(1, &[json!({ "fact": "turn_began", "prompt": says("PROMPT") }), json!({ "fact": "dialog_opened", "dialog": "d", "question": says("QUESTION") })]);
        },
        &|team| {
            let title = title(&says("CHILD"), false);
            team.starts(2, on(New { known: Known { title, ..child_of(1, 2, true).known }, ..child_of(1, 2, true) }, "other"));
            let task = |name: &str| json!({ "fact": "task_began", "task": name, "kind": "command", "title": says("TASK") });
            team.reports(1, &[task("a"), task("b")]);
            team.reports(
                1,
                &[
                    json!({ "fact": "task_ended", "task": "a", "failed": true, "message": says("WHY"), "output": says("OUTPUT") }),
                    json!({ "fact": "task_ended", "task": "b", "result": says("GAVE"), "warnings": [says("WARNING")] }),
                ],
            );
        },
        &|team| {
            team.reports(2, &[now(true, &[]), gives(&says("OFCHILD"))]);
            team.ends(2, Some(Exit::Code(0)));
            team.reports(1, &[json!({ "fact": "dialog_closed", "dialog": "d" }), json!({ "fact": "quota_exhausted", "account": says("QUOTA") })]);
            // (commands that name it or its tab, and one of its own)
            team.desk.asks(&mut team.window, AgentStop { agent: AgentRef::Agent(agent(1)) });
            team.desk.asks(&mut team.window, AgentStop { agent: AgentRef::Tab(TabId::here(1_u64)) });
            let mut own = team.links[&1].clone();
            team.desk.runs(&mut own, "set a 1");
            team.desk.hears(&mut own);
            team.links.insert(1, own);
        },
        &|team| {
            team.reports(1, &[json!({ "fact": "turn_ended", "how": "failed", "message": says("WORDS") }), begins("last")]);
            // (as whoever sees it end rings: of 1, and of one that is gone with its tab)
            let rings = |tab: u64, title: &str| {
                let (title, summary, harness, conversation) = (says(title), Some(Words::new(&says("WORDS"))), Some("claude".parse().unwrap()), Some("conv_x".parse().unwrap()));
                Notice { tab: Some(TabId::here(tab)), session: Some(SessionId::here(tab)), summary, harness, conversation, ..Notice::new(NoticeKind::Error, &title) }
            };
            team.desk.does(|cx| [rings(1, "TITLE"), rings(77, "CHILD")].into_iter().for_each(|it| ring(cx, it)));
            team.reports(3, &[now(true, &[]), json!({ "fact": "turn_ended", "how": "failed", "message": says("WORDS") })]);
            team.ends(3, Some(Exit::Code(1)));
            // 8 is of the first account, and 4 ends it.
            team.starts(8, on(child_of(4, 8, false), "work"));
            team.desk.does(|cx| stops(cx, agent(8), Caller::Agent { agent: agent(4), role: AgentRole::TabAgent }));
            team.ends(8, Some(Exit::Signal(15)));
        },
        &|team| {
            team.starts(7, on(child_of(1, 7, true), "other"));
            team.reports(1, &[turn_begins(), gives(&says("RESULT"))]);
            team.ends(1, Some(Exit::Code(0)));
        },
    ];
    for stage in stages {
        stage(&mut team);
        for ((_, reader), got) in readers.iter_mut().zip(&mut got) {
            gets(&mut team, reader, got);
            team.desk.asks(reader, AgentList { project: None });
            team.desk.asks(reader, NoticeList { limit: None, after: None });
            for agent in ["agt_1", "agt_2", "agt_3", "tab_1"] {
                team.desk.asks(reader, AgentStatus { agent: agent.parse().unwrap(), tail: None });
            }
            // (a refusal answers what was asked: the name in it is the reader's own)
            gets(&mut team, reader, got);
        }
    }
    // (whoever comes from another run of the core gets all that is kept)
    let from_the_start = deckhand_protocol::message::EventPlace { epoch: 0.into(), seq: deckhand_protocol::number::Count::default() };
    for ((_, reader), got) in readers.iter_mut().zip(&mut got) {
        team.desk.says(reader, &listen(Some(from_the_start)));
        gets(&mut team, reader, got);
    }

    let all_but = |hidden: &[&str]| MARKS.into_iter().filter(|mark| !hidden.contains(mark)).collect::<Vec<_>>();
    // (no reader is shown what the user wrote, nor what a harness asks them: that is in the conversation)
    let never = ["PROMPT", "QUESTION"];
    for ((who, _), got) in readers.iter().zip(&got) {
        let sees: Vec<_> = MARKS.into_iter().filter(|mark| got.contains(&format!("{mark}: see "))).collect();
        let names = |id: &str| got.split(|c: char| !c.is_ascii_alphanumeric() && c != '_').any(|word| word == id);
        match *who {
            "the window" | "a script" => assert_eq!(sees, all_but(&never), "{who}"),
            "a browser" => {
                assert_eq!(sees, all_but(&never), "{who}");
                assert!(!got.contains("/home/ada"), "{who}");
            }
            "one of its account" => {
                assert_eq!(sees, all_but(&["PROMPT", "QUESTION", "CHILD", "OFCHILD"]), "{who}");
                assert!(names("agt_1") && names("agt_8") && !["agt_2", "agt_4", "agt_7", "tab_4"].into_iter().any(names), "{who} hears of one that is hidden");
            }
            "a stranger" => {
                assert_eq!(sees, [""; 0], "{who}");
                assert!(!["agt_1", "agt_2", "agt_3", "agt_8", "tab_1", "ses_1"].into_iter().any(names), "{who} hears of one that is hidden");
            }
            // (what an account is called stands in `account`, too)
            _ => assert_eq!(sees, ["MODEL", "THINKING", "TITLE", "TASK", "QUOTA", "CHILD"], "{who}: nothing of what is said in a conversation"),
        }
    }
}

/// Of an agent on another machine nothing is known here until that machine says it. Those hear who may look there, and it itself.
#[test]
fn an_agent_on_another_machine_is_shown_to_whoever_reaches_there() {
    let mut desk = Desk::new();
    let away: AgentId = "agt_9@0707070707070707".parse().unwrap();
    for (n, reach) in [(1, Reach::AllLocal), (2, Reach::PairedMachines)] {
        desk.does(|cx| {
            testing::may(cx, n, Level::Free, Some(reach));
            comes(cx, agent(n), new(n));
        });
    }
    let an_agent = |agent| Caller::Agent { agent, role: AgentRole::TabAgent };
    let whom = [Caller::UserHere {}, an_agent(agent(1)), an_agent(agent(2)), an_agent(away)];
    assert_eq!(whom.each_ref().map(|who| is_shown(&See { model: desk.model(), who, client: None }, away)), [true, false, true, true]);
}
