//! What somebody is told by `help` and `state.get`, over the bytes of the messages. `bell` has whom an entry of the bell is for.

mod bell;
mod overview;

use std::{
    collections::{BTreeMap, BTreeSet},
    time::{Duration, Instant},
};

use deckhand_protocol::{
    agent::Confinement,
    caller::{AgentRole, Caller},
    catalogue::{
        Does,
        given::{Named, Nowhere},
        names::Reader,
        tools::{self, Tool},
    },
    command::{
        Command, CommandArgs, CommandName,
        desk::{
            AsksFirst, ConfirmAccept, ConfirmCancel, Help, HelpReply, HelpRow, NoticeClear, NoticeKind, NoticeList, NoticeMarkRead, NoticePost, PolicySet, StateGet, StateGetReply, StateSelect,
            TabClose,
        },
    },
    error::{ErrorCode, Refusal},
    id::{AgentId, NoticeId, ProjectId, SessionId, TabId},
    json::Typed,
    limits::FRAME_BYTES_MAX,
    message::{ClientMessage, CoreMessage, Event, EventPlace, EventsSubscribe, Final, Finally, Happened, ResultMessage, Said, write},
    number::Positive,
    plugin::PluginCapability,
    policy::{Capability, Control, Decision, Level, PolicyCapability, PolicyChange, PolicyControl, PolicyPreset, PolicyReach, Reach},
    text::Line,
    version::OrNew,
    view::{Asked as Question, SessionPanes, ViewName, Views},
    which::{self, NoticesOf, OrAll},
};
use proptest::prelude::*;
use serde_json::{Value, json};

use crate::{
    activity::{self, Notice},
    engine::{
        Cx, Handle,
        command::Answer,
        testing::{self, Desk, Heard, Someone, finished, is_on, may},
        tokens::Token,
    },
    policy::{self, Origin, StartedBy},
    probe::Probe,
    sessions,
    views::See,
};

/// What the views have from now on, in place of what the domains make.
pub(super) fn shows(desk: &mut Desk, views: &Value) {
    desk.does(|cx| {
        cx.model[Probe].set_live("stand-in", "");
        for (name, view) in views.as_object().unwrap() {
            let all: Views = serde_json::from_value(json!({ name: view })).unwrap_or_else(|why| panic!("{name}: {why}"));
            cx.model[Probe].show(ViewName::from_name(name).unwrap(), Some(all));
        }
    });
}
/// An agent of this number, in the session of the same number.
pub(super) fn agent_in(desk: &mut Desk, n: u64, reach: Reach) -> Someone {
    desk.does(|cx| may(cx, n, Level::Balanced, Some(reach)));
    desk.program(Token { session: Some(SessionId::here(n)), ..testing::for_agent(n) })
}
const ROLE: AgentRole = AgentRole::TabAgent;
fn reaches(reach: Reach) -> PolicyChange {
    PolicyChange::Reach(PolicyReach { role: ROLE, reach })
}
fn controls(control: Control) -> PolicyChange {
    PolicyChange::Control(PolicyControl { role: ROLE, control })
}
fn asks_to_look() -> PolicyChange {
    PolicyChange::Capability(PolicyCapability { role: ROLE, capability: Capability::Workspace, decision: Decision::Ask })
}
/// The only thing that somebody hears, which is an answer, and its length as it was sent.
fn hears(desk: &mut Desk, who: &mut Someone) -> (Result<Final, Refusal>, usize) {
    let said = desk.hears(who);
    let [message @ CoreMessage::Result(ResultMessage { result: Said::Final(Finally { answer }), .. })] = &said[..] else { panic!("{said:?}") };
    (if let Final::Refused(it) = answer { Err(it.refusal.clone()) } else { Ok(answer.clone()) }, write(message).len())
}
pub(super) fn answer<C: CommandArgs>(desk: &mut Desk, who: &mut Someone) -> (C::Reply, usize) {
    let (answer, bytes) = hears(desk, who);
    (answer.unwrap().read::<C>().unwrap(), bytes)
}

/// What stands in a row besides what it has to have.
#[derive(Debug, Clone, Copy)]
struct Size {
    text: usize,
    list: usize,
}
const KINDS: [&str; 6] = ["ask", "prj", "ses", "tab", "agt", "machine"];
type Rows = BTreeMap<(usize, u64), Size>;

fn id(kind: usize, n: u64) -> String {
    if kind == 5 { format!("{n:016x}") } else { format!("{}_{n}", KINDS[kind]) }
}
/// Every second session is in project 1. All else is in the session that its number says.
fn views(rows: &Rows) -> Value {
    // (each of these takes two bytes in the answer)
    let line = |size: &Size| "\"".repeat(size.text.min(500));
    let text = |size: &Size| "\\".repeat(size.text);
    let session = |n: u64| format!("ses_{}", 1 + n % 4);
    let row = |kind: usize, n: u64, size: &Size| {
        let own = id(kind, n);
        match kind {
            0 => json!({ "ask": own, "by": { "kind": "agent", "agent": "agt_1", "role": "tab_agent" }, "at": 0, "session": session(n),
                "asked": { "kind": "question", "question": text(size), "options": vec![json!({ "label": line(size) }); size.list], "several": false, "free_text": true } }),
            1 => json!({ "project": own, "name": line(size), "folder": "/w/a", "repository": true, "mark": "quiet", "unseen": false, "missing": false, "temporary": false, "hidden": false }),
            2 => json!({ "session": own, "title": line(size), "mark": "quiet", "unseen": false, "placement": "host", "missing": false, "hidden": false, "tabs": vec!["tab_1"; size.list],
                "created": 0, "unsent_comments": 0, "project": format!("prj_{}", 1 + n % 2) }),
            3 => json!({ "tab": own, "session": session(n), "title": line(size), "mark": "quiet", "unseen": false, "placement": "host", "preview": false, "pinned": false,
                "shows": { "kind": "agent", "agent": format!("agt_{n}"), "held": vec![json!({ "text": text(size), "at": 0, "from": { "kind": "user_here" }, "maybe_there": false }); size.list] } }),
            4 => {
                json!({ "agent": own, "run": 1, "harness": "pi", "role": "tab_agent", "activity": { "state": "idle" }, "placement": "host", "confinement": "none", "session": session(n), "tab": id(3, n), "title": line(size),
                "tasks": vec![json!({ "task": "task_1", "kind": "command", "title": line(size), "started": 0, "last_output": text(size) }); size.list] })
            }
            _ => json!({ "machine": own, "name": line(size), "state": "online", "os": "linux", "arch": "arm64", "said": text(size) }),
        }
    };
    let of = |kind: usize| rows.iter().filter(move |((of, _), _)| *of == kind);
    let table = |kind: usize| Value::Object(of(kind).map(|((_, n), size)| (id(kind, *n), row(kind, *n, size))).collect());
    // (the machines are a list, in whichever order)
    let machines: Vec<_> = of(5).rev().map(|((_, n), size)| row(5, *n, size)).collect();
    let here = json!({ "machine": id(5, 0xffff), "name": "desk", "state": "here", "os": "linux", "arch": "arm64" });
    json!({ "confirmations": table(0), "projects": table(1), "sessions": table(2), "tabs": table(3), "agents": table(4),
        "workspaces": { "here": here, "machines": machines, "order": [], "recent": [], "docks": [], "recipes": [] } })
}
/// Which rows an answer has, in its order.
fn told(reply: &StateGetReply) -> Vec<String> {
    let asks = reply.asks.iter().map(|row| row.ask.to_string());
    let rest = reply.projects.iter().map(|row| row.project.to_string()).chain(reply.sessions.iter().map(|row| row.session.to_string()));
    let rest = rest.chain(reply.tabs.iter().map(|row| row.tab.to_string())).chain(reply.agents.iter().map(|row| row.agent.to_string()));
    asks.chain(rest).chain(reply.machines.iter().map(|row| row.machine.to_string())).collect()
}
fn select(json: Value) -> Option<StateSelect> {
    serde_json::from_value(json).unwrap()
}

fn sizes() -> impl Strategy<Value = Size> {
    let text = prop_oneof![4 => 0..60_usize, 2 => 400..900_usize, 1 => 3_000..12_000_usize];
    (text, prop_oneof![3 => 0..3_usize, 1 => 20..400_usize]).prop_map(|(text, list)| Size { text, list: list.min(20_000 / (text + 20)) })
}
/// What happens to the desk between two answers: a new row of a kind, and maybe one that was there goes, or is another by now.
fn changes() -> impl Strategy<Value = (usize, Size, Option<(usize, Option<Size>)>)> {
    (0..KINDS.len(), sizes(), proptest::option::of((0..100_usize, proptest::option::of(sizes()))))
}
proptest! {
    #![proptest_config(ProptestConfig::with_cases(24))]
    /// Whatever the rows are and however long, and while there is always something new: an answer fits its budget as it is sent, or is one
    /// row alone. Each row that stayed is told exactly once, and whole. What is new isn't told, so there are no more answers than there
    /// were rows at first.
    #[test]
    fn whoever_follows_the_cursors_is_told_every_row_that_stayed(
        first in proptest::collection::btree_map((0..KINDS.len(), 1..14_u64), sizes(), 0..50),
        then in proptest::collection::vec(changes(), 1..8),
        of_a_project in any::<bool>(),
    ) {
        let mut desk = Desk::new();
        let mut window = desk.window();
        let mut rows = first;
        // (of these it depends which of the others belong to the project)
        (1..5).for_each(|n| _ = rows.entry((2, n)).or_insert(Size { text: 3, list: 1 }));
        rows.entry((1, 2)).or_insert(Size { text: 3, list: 1 });
        let is_asked = |kind: usize, n: u64| !of_a_project || match kind { 1 => n == 2, 2 => 1 + n % 2 == 2, 5 => false, _ => 1 + (1 + n % 4) % 2 == 2 };
        let select = select(if of_a_project { json!({ "kind": "project", "project": "prj_2" }) } else { Value::Null });
        let at_first: BTreeSet<_> = rows.keys().copied().filter(|(kind, n)| is_asked(*kind, *n)).collect();
        let (mut stayed, mut then, mut next) = (at_first.clone(), then.into_iter().cycle(), 14..);

        let (mut all, mut after, mut answers) = (vec![], None, 0);
        loop {
            let there = views(&rows);
            shows(&mut desk, &there);
            desk.asks(&mut window, StateGet { select: select.clone(), after: after.clone() });
            let (reply, bytes) = answer::<StateGet>(&mut desk, &mut window);
            let its = told(&reply);
            prop_assert!(bytes <= 8 << 10 || its.len() == 1, "{bytes} bytes for {its:?}");
            prop_assert!(!its.iter().any(|it| all.contains(it)), "told twice: {its:?} after {all:?}");
            let is_long = |row: &deckhand_protocol::view::AskRow| rows[&(0, row.ask.local.get())].text > 400;
            prop_assert_eq!(reply.shortened, (!of_a_project && reply.asks.iter().any(is_long)).then_some(true));
            if of_a_project {
                let said = serde_json::to_value(&reply).unwrap();
                for (name, id) in [("confirmations", "ask"), ("projects", "project"), ("sessions", "session"), ("tabs", "tab"), ("agents", "agent")] {
                    let its = said[if name == "confirmations" { "asks" } else { name }].as_array().unwrap();
                    prop_assert!(its.iter().all(|row| *row == there[name][row[id].as_str().unwrap()]), "not all of it is told");
                }
            }
            all.extend(its);
            answers += 1;
            prop_assert!(answers <= at_first.len().max(1), "{answers} answers for {} rows, and it goes on", at_first.len());
            after = reply.after;
            if after.is_none() {
                break;
            }
            let (kind, size, other) = then.next().unwrap();
            rows.insert((kind, next.next().unwrap()), size);
            if let Some((other, size)) = other {
                let row = *rows.keys().nth(other % rows.len()).unwrap();
                match size {
                    Some(size) => _ = rows.insert(row, size),
                    None if of_a_project && matches!(row.0, 1 | 2) => {}
                    None => {
                        rows.remove(&row);
                        stayed.remove(&row);
                    }
                }
            }
        }
        let ids = |rows: &BTreeSet<(usize, u64)>| -> BTreeSet<_> { rows.iter().map(|(kind, n)| id(*kind, *n)).collect() };
        prop_assert!(all.iter().all(|it| ids(&at_first).contains(it)), "{all:?} of {at_first:?}");
        prop_assert!(ids(&stayed).iter().all(|it| all.contains(it)), "{all:?}, and {stayed:?} stayed");
    }
}

/// A desk of three projects: 1 is linked to 2. Sessions 1 and 2 are in 1, 3 in 2, 4 in 3, and 5 in none. Each has a tab, an agent
/// and a question of its own number.
fn three_projects() -> Value {
    let project = |n: u64, linked: &[&str]| {
        json!({ "project": id(1, n), "name": "p", "folder": "/w/a", "repository": true, "mark": if n == 2 { "waiting" } else { "quiet" }, "unseen": false, "missing": false, "temporary": false,
            "hidden": false, "linked": linked })
    };
    let mut all = views(&(0..6).flat_map(|kind| (1..6).map(move |n| ((kind, n), Size { text: 2, list: 1 }))).filter(|((kind, n), _)| *kind != 5 || *n == 1).collect());
    all["projects"] = json!({ "prj_1": project(1, &["prj_2"]), "prj_2": project(2, &["prj_1"]), "prj_3": project(3, &[]) });
    for n in 1..6 {
        let session = &mut all["sessions"][id(2, n)];
        session["project"] = [Value::Null, "prj_1".into(), "prj_1".into(), "prj_2".into(), "prj_3".into(), Value::Null][n as usize].clone();
        session["mark"] = if n == 3 { "question".into() } else { "unseen".into() };
        for (view, kind) in [("confirmations", 0), ("tabs", 3), ("agents", 4)] {
            all[view][id(kind, n)]["session"] = id(2, n).into();
        }
        all["confirmations"][id(0, n)]["by"]["agent"] = id(4, n).into();
    }
    all["agents"]["agt_4"]["activity"] = json!({ "state": "needs_user", "ask": "ask_4" });
    all["agents"]["agt_2"]["parent"] = "agt_1".into();
    all["agents"]["agt_1"]["last_message"] = "Done.".into();
    all["agents"]["agt_1"]["tasks"] = json!([
        { "task": "task_1", "kind": "command", "title": "over", "started": 0, "ended": 1, "last_output": "x" },
        { "task": "task_2", "kind": "command", "title": "runs", "started": 0, "last_output": "y" },
    ]);
    all["desk"] = json!({ "atlas_open": false, "left_tab": "sessions", "project": "prj_2", "session": "ses_3" });
    let leaf = json!({ "nodes": [{ "kind": "pane", "pane": "pane_1", "tabs": ["tab_1"] }], "focused": "pane_1" });
    all["panes"] = json!({ "ses_1": { "main": leaf }, "ses_3": { "main": leaf } });
    all
}
/// As `memory` tells it.
fn links(cx: &mut Cx<'_>) {
    policy::near(cx, [((ProjectId::here(1), ProjectId::here(2)), Reach::LinkedProjects)].into());
}
fn asks(desk: &mut Desk, who: &mut Someone, of: Value) -> StateGetReply {
    desk.asks(who, StateGet { select: select(of), after: None });
    answer::<StateGet>(desk, who).0
}
fn ids(rows: &[&str]) -> Vec<String> {
    rows.iter().flat_map(|row| row.split(' ')).map(Into::into).collect()
}

/// The user's settings say how far, and nothing beyond that is told: no row, no name in front, and not by asking for it.
#[test]
fn an_agent_is_told_of_what_it_reaches_and_of_nothing_else() {
    let mut desk = Desk::new();
    shows(&mut desk, &three_projects());
    desk.does(links);
    let near: [(Reach, &[&str]); 5] = [
        (Reach::OwnSession, &["ask_1 ses_1 tab_1 agt_1"]),
        (Reach::SameProject, &["ask_1 ask_2 prj_1 ses_1 ses_2 tab_1 tab_2 agt_1 agt_2"]),
        (Reach::LinkedProjects, &["ask_1 ask_2 ask_3 prj_1 prj_2 ses_1 ses_2 ses_3 tab_1 tab_2 tab_3 agt_1 agt_2 agt_3"]),
        (Reach::AllLocal, &["ask_1 ask_2 ask_3 ask_4 ask_5 prj_1 prj_2 prj_3 ses_1 ses_2 ses_3 ses_4 ses_5 tab_1 tab_2 tab_3 tab_4 tab_5 agt_1 agt_2 agt_3 agt_4 agt_5"]),
        (Reach::PairedMachines, &["ask_1 ask_2 ask_3 ask_4 ask_5 prj_1 prj_2 prj_3 ses_1 ses_2 ses_3 ses_4 ses_5 tab_1 tab_2 tab_3 tab_4 tab_5 agt_1 agt_2 agt_3 agt_4 agt_5", "0000000000000001"]),
    ];
    for (reach, wanted) in near {
        let mut agent = agent_in(&mut desk, 1, reach);
        let reply = asks(&mut desk, &mut agent, Value::Null);
        assert_eq!(told(&reply), ids(wanted), "{reach:?}");
        assert_eq!((reply.project.is_some(), reply.session.is_some()), (reach >= Reach::LinkedProjects, reach >= Reach::LinkedProjects), "{reach:?}");
        for (at, select) in [
            (Reach::OwnSession, json!({ "kind": "session", "session": "ses_1" })),
            (Reach::OwnSession, json!({ "kind": "agent", "agent": "tab_1" })),
            (Reach::OwnSession, json!({ "kind": "needs_me" })),
            (Reach::SameProject, json!({ "kind": "project", "project": "prj_1" })),
            (Reach::SameProject, json!({ "kind": "agent", "agent": "agt_2" })),
            (Reach::LinkedProjects, json!({ "kind": "session", "session": "ses_3" })),
            (Reach::AllLocal, json!({ "kind": "session", "session": "ses_5" })),
            (Reach::AllLocal, json!({ "kind": "project", "project": "prj_3" })),
        ] {
            desk.asks(&mut agent, StateGet { select: self::select(select.clone()), after: None });
            let wanted = if reach >= at { Heard::Done } else { Heard::Refused(ErrorCode::OutOfReach) };
            assert_eq!(desk.answer(&mut agent), wanted, "{select} for {reach:?}");
        }
    }
    // Its own question is its own, wherever the user is asked, and so is itself, wherever it runs.
    let mut elsewhere = three_projects();
    elsewhere["confirmations"]["ask_4"]["by"]["agent"] = "agt_1".into();
    elsewhere["agents"]["agt_1"]["session"] = Value::Null;
    shows(&mut desk, &elsewhere);
    let mut agent = agent_in(&mut desk, 1, Reach::OwnSession);
    assert_eq!(told(&asks(&mut desk, &mut agent, Value::Null)), ids(&["ask_1 ask_4 ses_1 tab_1 agt_1"]));
    assert_eq!(told(&asks(&mut desk, &mut agent, json!({ "kind": "agent", "agent": "agt_1" }))), ids(&["ask_1 ask_4 tab_1 agt_1"]));
}

/// Where the user has to be asked, their yes is to what was asked for. That is in the answer, and nothing else that nobody asked them
/// about. Who is in a tab by then is somebody else, however near: they are asked again.
#[test]
fn what_the_user_agreed_to_is_in_the_answer() {
    let mut desk = Desk::new();
    shows(&mut desk, &three_projects());
    desk.does(links);
    // (the numbers of its questions are taken)
    desk.does(|cx| (0..5).for_each(|_| _ = cx.new_id::<deckhand_protocol::id::Ask>()));
    let mut window = desk.window();
    desk.watch(&mut window, &[ViewName::Confirmations]);
    let mut agent = agent_in(&mut desk, 1, Reach::AllLocal);
    desk.does(|cx| is_on(cx, AgentId::here(1), ProjectId::here(1), Level::Balanced, [reaches(Reach::AllLocal), controls(Control::Deckhand), asks_to_look()]));
    let mut says_yes = |desk: &mut Desk, agent: &mut Someone, meanwhile: Option<&Value>| {
        let (ask, words, token) = desk.question(&mut window).unwrap();
        meanwhile.into_iter().for_each(|all| shows(desk, all));
        desk.asks(&mut window, ConfirmAccept { ask, token });
        assert_eq!(desk.answer(&mut window), Heard::Done);
        (words, desk.hears(agent))
    };
    let of_the_tab = StateGet { select: select(json!({ "kind": "agent", "agent": "tab_2" })), after: None };
    desk.asks(&mut agent, of_the_tab.clone());
    assert!(matches!(desk.answer(&mut agent), Heard::Asks(..)));
    let another_is_there = serde_json::from_str(&three_projects().to_string().replace("agt_2", "agt_6")).unwrap();
    let (words, said) = says_yes(&mut desk, &mut agent, Some(&another_is_there));
    assert!(words.ends_with("Here: agt_2.") && said.is_empty(), "{words} {said:?}");
    let (words, said) = says_yes(&mut desk, &mut agent, None);
    let [CoreMessage::Finished(done)] = &said[..] else { panic!("{said:?}") };
    assert_eq!((words.ends_with("Here: agt_6."), told(&done.answer.clone().read::<StateGet>().unwrap())), (true, ids(&["ask_2 tab_2 agt_6"])));

    let mut agrees = |desk: &mut Desk, command: Command| {
        desk.asks(&mut agent, command);
        assert!(matches!(desk.answer(&mut agent), Heard::Asks(..)));
        let (_, said) = says_yes(desk, &mut agent, None);
        let [CoreMessage::Finished(done)] = &said[..] else { panic!("{said:?}") };
        done.answer.clone()
    };
    for (of, wanted) in [
        (Value::Null, "ask_1 ses_1 tab_1 agt_1"),
        (json!({ "kind": "session", "session": "ses_3" }), "ask_3 ses_3 tab_3 agt_3"),
        (json!({ "kind": "project", "project": "prj_3" }), "ask_4 prj_3 ses_4 tab_4 agt_4"),
        (json!({ "kind": "agent", "agent": "agt_6" }), "ask_2 tab_2 agt_6"),
    ] {
        let reply = agrees(&mut desk, StateGet { select: select(of.clone()), after: None }.into()).read::<StateGet>().unwrap();
        assert_eq!(told(&reply), ids(&[wanted]), "{of}");
    }
    desk.does(|cx| (1..6).for_each(|n| activity::post(cx, NoticeKind::Finished, &n.to_string(), Some(SessionId::here(n)))));
    let rang = |answer: Final| answer.read::<NoticeList>().unwrap().notices.into_iter().map(|row| (row.title.to_string(), row.notice)).collect::<Vec<_>>();
    let its = rang(agrees(&mut desk, NoticeList { limit: None, after: None }.into()));
    assert_eq!(its.iter().map(|(title, _)| &**title).collect::<Vec<_>>(), ["1"]);
    // (this one is about all of Deckhand here)
    let of_another = NoticeId::here(its[0].1.local.get() + 3);
    let done = agrees(&mut desk, NoticeMarkRead { which: OrAll::This(NoticesOf::Notice(of_another)) }.into());
    assert!(matches!(done, Final::Ok(_)), "{done:?}");
}

#[test]
fn everybody_else_is_told_what_is_for_them() {
    let mut desk = Desk::new();
    // (what is on another machine, and nobody here knows where it is there)
    let mut all = three_projects();
    for (view, id, name) in [("confirmations", "ask_2", "ask"), ("tabs", "tab_2", "tab"), ("agents", "agt_2", "agent")] {
        let there = format!("{id}@1234567890abcdef");
        let mut row = all[view][id].clone();
        row[name] = there.clone().into();
        if name != "tab" {
            row["session"] = Value::Null;
        }
        all[view][there] = row;
    }
    shows(&mut desk, &all);
    let (mut window, mut browser) = (desk.window(), desk.browser());
    let mut script = desk.program(testing::for_script());
    let (mut reads, mut displays) = (desk.plugin("notes", &[PluginCapability::ReadState]), desk.plugin("clock", &[PluginCapability::Display]));
    let count = |reply: &StateGetReply| (reply.asks.len(), reply.projects.len(), reply.sessions.len(), reply.tabs.len(), reply.agents.len(), reply.machines.len());
    assert_eq!(count(&asks(&mut desk, &mut window, Value::Null)), (6, 3, 5, 6, 6, 1));
    assert_eq!(count(&asks(&mut desk, &mut browser, Value::Null)), (6, 3, 5, 6, 6, 1));
    assert_eq!(count(&asks(&mut desk, &mut script, Value::Null)), (5, 3, 5, 5, 5, 0));
    let reply = asks(&mut desk, &mut reads, Value::Null);
    assert_eq!((reply.asks.len(), reply.tabs.len()), (0, 5), "no question to the user is a plugin's");
    desk.asks(&mut displays, StateGet { select: None, after: None });
    assert!(matches!(desk.answer(&mut displays), Heard::Refused(_)));
}

#[test]
fn one_part_of_the_desk_is_told_whole_and_all_of_it_in_short() {
    let mut desk = Desk::new();
    shows(&mut desk, &three_projects());
    desk.does(links);
    let (mut window, mut agent) = (desk.window(), agent_in(&mut desk, 2, Reach::AllLocal));
    for (of, rows) in [
        (json!({ "kind": "needs_me" }), "ask_1 ask_2 ask_3 ask_4 ask_5 prj_2 ses_3 agt_4"),
        (json!({ "kind": "project", "project": "prj_1" }), "ask_1 ask_2 prj_1 ses_1 ses_2 tab_1 tab_2 agt_1 agt_2"),
        (json!({ "kind": "session", "session": "ses_1" }), "ask_1 prj_1 ses_1 tab_1 agt_1"),
        (json!({ "kind": "session", "session": "ses_5" }), "ask_5 ses_5 tab_5 agt_5"),
        (json!({ "kind": "agent", "agent": "agt_4" }), "ask_4 tab_4 agt_4"),
    ] {
        assert_eq!(told(&asks(&mut desk, &mut window, of.clone())), ids(&[rows]), "{of}");
    }
    let parent = asks(&mut desk, &mut agent, json!({ "kind": "agent", "agent": "parent" }));
    assert_eq!(told(&parent), ids(&["ask_1 tab_1 agt_1"]));
    for (nobody, who) in [("parent", &mut window), ("atlas", &mut agent)] {
        desk.asks(who, StateGet { select: select(json!({ "kind": "agent", "agent": nobody })), after: None });
        assert_eq!(desk.answer(who), Heard::Refused(ErrorCode::NotFound));
    }
    for gone in [json!({ "kind": "project", "project": "prj_9" }), json!({ "kind": "session", "session": "ses_9" })] {
        desk.asks(&mut window, StateGet { select: select(gone), after: None });
        assert_eq!(desk.answer(&mut window), Heard::Refused(ErrorCode::NotFound));
    }

    let (all, one) = (asks(&mut desk, &mut window, Value::Null), asks(&mut desk, &mut window, json!({ "kind": "session", "session": "ses_1" })));
    let said = |reply: &StateGetReply| {
        let row = serde_json::to_value(reply).unwrap();
        let (tasks, held) = (row["agents"][0]["tasks"].as_array().unwrap().clone(), &row["tabs"][0]["shows"]["held"]);
        (tasks.len(), tasks.last().unwrap()["last_output"].is_string(), row["agents"][0]["last_message"].is_string(), held.is_array(), row["panes"].is_object())
    };
    assert_eq!((said(&all), said(&one)), ((1, false, false, false, false), (2, true, true, true, true)));
    assert!(asks(&mut desk, &mut window, json!({ "kind": "session", "session": "ses_2" })).panes.is_none());
}

/// A cursor names the question, the last row, also one that is gone, and the newest of each kind. It is nobody's secret: whoever has
/// another's gets their own rows behind it.
#[test]
fn an_answer_goes_on_only_for_the_same_question() {
    let mut desk = Desk::new();
    shows(&mut desk, &three_projects());
    desk.does(links);
    let mut window = desk.window();
    let mut goes_on = |of: Value, after: &str| {
        desk.asks(&mut window, StateGet { select: select(of), after: Some(Line::new(after).unwrap()) });
        let answer = hears(&mut desk, &mut window).0.map_err(|it| it.code())?;
        Ok(told(&answer.read::<StateGet>().unwrap()).first().cloned())
    };
    let session = json!({ "kind": "session", "session": "ses_3" });
    assert_eq!(goes_on(Value::Null, "all:prj_2:9.9.9.9.9.9.9"), Ok(Some("prj_3".into())));
    assert_eq!(goes_on(Value::Null, "all:prj_2:9.9.2.9.9.9.9"), Ok(Some("ses_1".into())), "that one is newer");
    assert_eq!(goes_on(Value::Null, "all:tab_99:9.9.9.9.9.9.9"), Ok(Some("agt_1".into())), "a row that isn't there has a place, too");
    assert_eq!(goes_on(session.clone(), "ses_3:panes:9.9.9.9.9.9.9"), Ok(Some("prj_2".into())));
    assert_eq!(goes_on(session.clone(), "ses_3:agt_3:9.9.9.9.9.9.9"), Ok(None));
    // (whoever is in the tab, and not the tab)
    let in_the_tab = json!({ "kind": "agent", "agent": "tab_3" });
    assert_eq!(goes_on(in_the_tab.clone(), "agt_3:tab_3:9.9.9.9.9.9.9"), Ok(Some("agt_3".into())));
    assert_eq!([goes_on(in_the_tab.clone(), "tab_3:tab_3:9.9.9.9.9.9.9"), goes_on(in_the_tab, "agt_4:tab_3:9.9.9.9.9.9.9")], [const { Err(ErrorCode::BadArguments) }; 2]);
    for (of, after) in [(Value::Null, "ses_3:tab_1:9.9.9.9.9.9.9"), (session.clone(), "all:tab_1:9.9.9.9.9.9.9"), (session, "ses_1:tab_1:9.9.9.9.9.9.9")] {
        assert_eq!(goes_on(of.clone(), after), Err(ErrorCode::BadArguments), "{after} for {of}");
    }
    for after in ["all", "all:", "tab_1", "all:tab_1", "all:doc_1:9.9.9.9.9.9.9", "all:tab_1:9.9", "all:tab_1:9.9.9.9.9.9.9.9", "all:tab_1:9.9.9.9.9.9.x"] {
        assert_eq!(goes_on(Value::Null, after), Err(ErrorCode::BadArguments), "{after}");
    }
}

/// Between two answers the user lets it reach less.
#[test]
fn whoever_may_look_at_less_by_now_is_told_less() {
    let mut desk = Desk::new();
    shows(&mut desk, &three_projects());
    desk.does(links);
    let mut agent = agent_in(&mut desk, 1, Reach::AllLocal);
    let mut goes_on = |desk: &mut Desk| {
        desk.asks(&mut agent, StateGet { select: None, after: Some(Line::new("all:prj_2:9.9.9.9.9.9.9").unwrap()) });
        told(&answer::<StateGet>(desk, &mut agent).0)
    };
    assert_eq!(goes_on(&mut desk).len(), 1 + 3 * 5);
    desk.does(|cx| may(cx, 1, Level::Balanced, Some(Reach::OwnSession)));
    assert_eq!(goes_on(&mut desk), ids(&["ses_1 tab_1 agt_1"]));
}

/// Half a frame is the most that a row takes, and that comes in an answer of its own, all of it. What is larger is told as in the
/// summary, and without such a form not at all, whoever made it.
#[test]
fn a_row_that_no_answer_has_room_for_comes_alone_and_never_breaks_a_frame() {
    let mut desk = Desk::new();
    let (mut window, mut all) = (desk.window(), three_projects());
    let mut tells = |all: &Value, of: Value, after: Option<Line>| {
        shows(&mut desk, all);
        desk.asks(&mut window, StateGet { select: select(of), after });
        let (answer, bytes) = hears(&mut desk, &mut window);
        assert!(bytes <= FRAME_BYTES_MAX as usize);
        answer.map(|it| it.read::<StateGet>().unwrap())
    };
    let text = |bytes: usize| Value::from("t".repeat(bytes));
    let (half, agent) = (FRAME_BYTES_MAX as usize / 2, json!({ "kind": "agent", "agent": "agt_1" }));
    let empty = all["confirmations"]["ask_1"].to_string().len() - all["confirmations"]["ask_1"]["asked"]["question"].to_string().len() + 2;
    for (bytes, is_whole) in [(half - empty, true), (half - empty + 1, false)] {
        all["confirmations"]["ask_1"]["asked"]["question"] = text(bytes);
        let reply = tells(&all, agent.clone(), None).unwrap();
        let Question::Question(it) = &reply.asks[0].asked else { panic!() };
        assert_eq!((it.question.as_str().len() == bytes, reply.shortened), (is_whole, (!is_whole).then_some(true)), "{bytes}");
        assert_eq!(told(&reply), if is_whole { ids(&["ask_1"]) } else { ids(&["ask_1 tab_1 agt_1"]) });
    }
    // A tab and an agent gather what came in several messages.
    all["confirmations"] = json!({});
    let gathers = |what: Value| vec![what; 2];
    all["tabs"]["tab_1"]["shows"]["held"] = gathers(json!({ "text": text(half * 2 / 3), "at": 0, "from": { "kind": "user_here" }, "maybe_there": false })).into();
    all["agents"]["agt_1"]["tasks"] = gathers(json!({ "task": "task_1", "kind": "command", "title": "over", "started": 0, "ended": 1, "last_output": text(half * 2 / 3) })).into();
    let reply = tells(&all, agent, None).unwrap();
    assert_eq!((told(&reply), reply.shortened, reply.agents[0].tasks.as_deref()), (ids(&["tab_1 agt_1"]), Some(true), Some(&[][..])));
    // (one more than fits, with what stands around it)
    all = three_projects();
    all["workspaces"]["machines"][0]["said"] = text(half - 2);
    let first = tells(&all, Value::Null, None).unwrap();
    let why = tells(&all, Value::Null, first.after).unwrap_err();
    assert_eq!((why.code(), first.machines.len()), (ErrorCode::TooLarge, 0));
    assert!(why.message().starts_with("0000000000000001 is too large"), "{why:?}");

    let mut all = three_projects();
    all["confirmations"]["ask_1"]["asked"]["question"] = "\"".repeat(5_000).into();
    let tabs: Vec<_> = (1..1_000).map(|n| format!("tab_{n}")).collect();
    all["panes"]["ses_1"] = json!({ "main": { "nodes": [{ "kind": "pane", "pane": "pane_1", "tabs": tabs }], "focused": "pane_1" } });
    let panes: SessionPanes = serde_json::from_value(all["panes"]["ses_1"].clone()).unwrap();
    let (mut answers, mut after) = (vec![], None);
    for _ in 0..3 {
        let reply = tells(&all, json!({ "kind": "session", "session": "ses_1" }), after).unwrap();
        after = reply.after.clone();
        answers.push((told(&reply), reply.panes));
    }
    assert_eq!(answers, [(ids(&["ask_1"]), None), (vec![], Some(panes)), (ids(&["prj_1 ses_1 tab_1 agt_1"]), None)]);
    assert_eq!(after, None);

    let first = tells(&all, Value::Null, None).unwrap();
    let Question::Question(it) = &first.asks[0].asked else { panic!() };
    assert_eq!((it.question.as_str(), first.shortened), (&*format!("{}…", "\"".repeat(400)), Some(true)));
}

// ---- the bell

/// Of everything that isn't theirs, `notice.list` tells a program no more than `state.get`, and counts nothing else as unread.
#[test]
fn an_agent_is_told_what_rang_where_it_reaches() {
    let mut desk = Desk::new();
    shows(&mut desk, &three_projects());
    desk.does(links);
    let of = |session: u64| Notice { session: Some(SessionId::here(session)), ..Notice::new(NoticeKind::Finished, &session.to_string()) };
    desk.does(|cx| {
        (1..6).for_each(|n| activity::ring(cx, of(n)));
        activity::ring(cx, Notice { project: Some(ProjectId::here(2)), ..Notice::new(NoticeKind::Error, "prj_2") });
        activity::ring(cx, Notice::new(NoticeKind::Error, "nowhere"));
    });
    for (reach, wanted) in
        [(Reach::OwnSession, &["1"][..]), (Reach::SameProject, &["2", "1"]), (Reach::LinkedProjects, &["prj_2", "3", "2", "1"]), (Reach::AllLocal, &["nowhere", "prj_2", "5", "4", "3", "2", "1"])]
    {
        let mut agent = agent_in(&mut desk, 1, reach);
        desk.asks(&mut agent, NoticeList { limit: None, after: None });
        let (reply, _) = answer::<NoticeList>(&mut desk, &mut agent);
        assert_eq!(reply.notices.iter().map(|row| row.title.as_str()).collect::<Vec<_>>(), wanted, "{reach:?}");
        assert_eq!(reply.unread, (wanted.len() as u32).into(), "{reach:?}");
        // As an event, too, but for what is about themselves.
        let since = Some(EventPlace { epoch: 1.into(), seq: 0.into() });
        desk.says(&agent, &ClientMessage::EventsSubscribe(EventsSubscribe { only: None, session: None, project: None, harness: None, since }));
        let heard =
            desk.hears(&mut agent).into_iter().rev().filter_map(|it| if let CoreMessage::Event(Event { what: Happened::NoticePosted(it), .. }) = it { Some(it.title.to_string()) } else { None });
        assert_eq!(heard.collect::<Vec<_>>(), wanted[..wanted.len() - 1], "{reach:?}");
    }
}

/// When its session is closed, nobody could tell any more where it was. Once the project is off the list, too, it is the user's alone.
#[test]
fn a_posted_notice_keeps_its_project() {
    let mut desk = Desk::new();
    let mut all = three_projects();
    shows(&mut desk, &all);
    let mut script = desk.program(testing::for_script());
    desk.asks(&mut script, NoticePost { title: Line::new("done").unwrap(), session: Some(SessionId::here(2)), summary: None, kind: None });
    assert_eq!(desk.answer(&mut script), Heard::Done);
    let reads = |desk: &mut Desk, all: &Value| {
        shows(desk, all);
        let script = desk.program(testing::for_script());
        [desk.window(), script, agent_in(desk, 1, Reach::SameProject), agent_in(desk, 3, Reach::SameProject)].map(|mut it| {
            desk.asks(&mut it, NoticeList { limit: None, after: None });
            let rows = answer::<NoticeList>(desk, &mut it).0.notices;
            assert!(rows.iter().all(|row| row.project == Some(ProjectId::here(1))));
            rows.len()
        })
    };
    assert_eq!(reads(&mut desk, &all), [1, 1, 1, 0]);
    for (view, id) in [("sessions", "ses_2"), ("agents", "agt_2"), ("tabs", "tab_2"), ("confirmations", "ask_2")] {
        all[view].as_object_mut().unwrap().remove(id);
    }
    assert_eq!(reads(&mut desk, &all), [1, 1, 1, 0]);
    desk.restart(testing::Ends::Killed);
    assert_eq!(reads(&mut desk, &all), [1, 1, 1, 0]);
    all["projects"].as_object_mut().unwrap().remove("prj_1");
    assert_eq!(reads(&mut desk, &all), [1, 0, 0, 0]);
}

/// Session 1 goes on with a conversation that was in another session, and that rang there. Its agent needn't run for that, and can have
/// begun another one since.
#[test]
fn a_session_that_is_read_is_read_with_what_its_conversations_said_elsewhere() {
    let mut desk = Desk::new();
    let mut all = three_projects();
    all["sessions"]["ses_1"]["conversation"] = "conv_one".into();
    all["agents"]["agt_1"]["conversation"] = "conv_new".into();
    shows(&mut desk, &all);
    let mut window = desk.window();
    let of =
        |conversation: &str, session: u64| Notice { conversation: Some(conversation.parse().unwrap()), session: Some(SessionId::here(session)), ..Notice::new(NoticeKind::Finished, conversation) };
    desk.does(|cx| [of("conv_one", 8), of("conv_new", 7), of("conv_two", 9), of("conv_two", 1)].into_iter().for_each(|it| activity::ring(cx, it)));
    desk.asks(&mut window, NoticeMarkRead { which: OrAll::This(NoticesOf::Session(SessionId::here(1))) });
    desk.hears(&mut window);
    desk.asks(&mut window, NoticeList { limit: None, after: None });
    assert_eq!(answer::<NoticeList>(&mut desk, &mut window).0.notices.iter().map(|row| row.read).collect::<Vec<_>>(), [true, false, true, true]);
}

/// Something rings, with so much text, and maybe in a session that rang a moment ago; or some of it is read.
#[derive(Debug, Clone)]
enum Bell {
    Rings(usize, u64),
    IsRead(u64),
}
fn bells() -> impl Strategy<Value = Bell> {
    prop_oneof![4 => (prop_oneof![0..30_usize, 150..260_usize], 0..60_u64).prop_map(|(text, session)| Bell::Rings(text, session)), 1 => (1..80_u64).prop_map(Bell::IsRead)]
}
fn does(desk: &mut Desk, bell: &Bell) {
    desk.does(|cx| match bell {
        Bell::Rings(text, session) => {
            let notice = Notice::new(NoticeKind::Finished, &"\"".repeat(*text));
            // (what is of no session takes nobody's place)
            activity::ring(cx, Notice { summary: Some(notice.title.clone()), session: Some(*session).filter(|it| *it < 20).map(|it| SessionId::here(it + 1)), ..notice });
        }
        Bell::IsRead(one) => activity::mark_read(cx, |id, _| id.local.get() == *one),
    });
}
proptest! {
    #![proptest_config(ProptestConfig::with_cases(48))]
    /// Newest first, so what comes meanwhile isn't told, and what stays is told exactly once.
    #[test]
    fn whoever_follows_the_cursors_is_told_every_notice_that_stayed(first in proptest::collection::vec(bells(), 0..60), then in proptest::collection::vec(bells(), 0..40), limit in proptest::option::of(1..30_u32)) {
        let mut desk = Desk::new();
        let mut window = desk.window();
        first.iter().for_each(|bell| does(&mut desk, bell));
        let there = |desk: &mut Desk| -> Vec<_> {
            let mut all = None;
            desk.does(|cx| all = Some(super::bell(&See { who: &Caller::UserHere {}, ..cx.see() }).rows));
            all.unwrap().into_iter().map(|row| row.notice).collect()
        };
        let at_first = there(&mut desk);
        let (mut all, mut after, mut then, mut has_more) = (vec![], None, then.iter(), false);
        loop {
            desk.asks(&mut window, NoticeList { limit: limit.and_then(Positive::new), after });
            let (reply, bytes) = answer::<NoticeList>(&mut desk, &mut window);
            prop_assert!(bytes <= 8 << 10, "{bytes} bytes");
            prop_assert!(reply.notices.len() <= limit.unwrap_or(20) as usize);
            prop_assert!(!reply.notices.is_empty() || reply.after.is_none() && !has_more, "an answer that brings nothing on");
            all.extend(reply.notices.iter().map(|row| row.notice));
            prop_assert!(all.windows(2).all(|two| two[0] > two[1]), "{all:?}");
            after = reply.after;
            if after.is_none() {
                break;
            }
            let changes: Vec<_> = then.by_ref().take(4).collect();
            has_more = changes.is_empty();
            changes.into_iter().for_each(|bell| does(&mut desk, bell));
        }
        let last = there(&mut desk);
        prop_assert!(all.iter().all(|it| at_first.contains(it)));
        prop_assert!(at_first.iter().filter(|it| last.contains(it)).all(|it| all.contains(it)), "{all:?} of {at_first:?}");
    }
}

// ---- help

fn helps(desk: &mut Desk, who: &mut Someone, words: &str) -> HelpReply {
    desk.asks(who, Help { command: Some(words).filter(|it| !it.is_empty()).map(|it| Line::new(it).unwrap()) });
    answer::<Help>(desk, who).0
}
fn name(row: &HelpRow) -> CommandName {
    if let OrNew::Known(name) = row.command { name } else { panic!("{row:?}") }
}
fn names(reply: &HelpReply) -> BTreeSet<CommandName> {
    reply.commands.iter().map(name).collect()
}
/// What `help` says of a command is what becomes of it, through its own handler, whoever sends it and whatever it is about by then. (That it
/// holds for every command and all that there is, `deckhand-protocol` proves.)
#[test]
fn help_says_what_the_gate_does() {
    let mut desk = Desk::new();
    shows(&mut desk, &three_projects());
    desk.does(links);
    let mut window = desk.window();
    let mut all = vec![desk.browser(), desk.plugin("all", PluginCapability::ALL), desk.plugin("reads", &[PluginCapability::ReadState]), desk.program(testing::for_script())];
    let agents = [(1, Level::Strict, vec![controls(Control::Workspace)]), (2, Level::Free, vec![controls(Control::Workspace), asks_to_look()]), (3, Level::Free, vec![controls(Control::Deckhand)])];
    for (n, level, more) in agents {
        desk.does(|cx| is_on(cx, AgentId::here(n), ProjectId::here(n), level, [reaches(Reach::AllLocal)].into_iter().chain(more)));
        all.push(desk.program(testing::for_agent(n)));
    }
    let all_of = |project: &str| StateGet { select: select(json!({ "kind": "project", "project": project })), after: None };
    let commands: [Command; 7] = [
        all_of("prj_1").into(),
        all_of("prj_3").into(),
        NoticeList { limit: None, after: None }.into(),
        NoticeMarkRead { which: OrAll::ALL }.into(),
        NoticeClear {}.into(),
        TabClose { tab: TabId::here(1), comments: None, unsaved: None }.into(),
        PolicySet { change: asks_to_look(), place: which::Place::Project(ProjectId::here(9)) }.into(),
    ];
    let mut came = BTreeSet::new();
    for it in &mut all {
        let rows = helps(&mut desk, it, "").commands;
        assert!(rows.iter().all(|row| row.arguments.is_none() && row.reply.is_none() && row.example.is_none()));
        for command in &commands {
            desk.does(|cx| sessions::put(cx, TabId::here(1), SessionId::here(1), "sh", None));
            desk.asks(it, command.clone());
            let became = match desk.answer(it) {
                Heard::Done => "done",
                Heard::Refused(ErrorCode::UserOnly | ErrorCode::OutOfReach | ErrorCode::NotPermitted) => "refused",
                Heard::Asks(ask, ..) => {
                    desk.asks(&mut window, ConfirmCancel { ask });
                    assert_eq!((desk.answer(&mut window), desk.answer(it)), (Heard::Done, finished(Heard::Refused(ErrorCode::Declined))));
                    "asked"
                }
                other => panic!("{command:?}: {other:?}"),
            };
            came.insert((rows.iter().find(|row| name(row) == command.name()).map(|row| row.asks_first), became));
        }
    }
    use AsksFirst::{Always, Never, Sometimes};
    assert_eq!(came, [(None, "refused"), (Some(Never), "done"), (Some(Sometimes), "done"), (Some(Always), "asked")].into());
}

/// With what a caller needs to use it: what it takes and gives, and an example that the core takes.
#[test]
fn a_command_alone_comes_with_all_that_there_is_to_know_of_it() {
    let whole: Value = serde_json::from_str(include_str!("../../../../schema/v2/protocol.schema.json")).unwrap();
    let mut desk = Desk::new();
    let mut agent = desk.agent(1, Level::Free);
    let mut told = 0;
    for (named, name) in Named::all().filter_map(|named| if let Named::Command(name) = named { Some((named, name)) } else { None }) {
        let reply = helps(&mut desk, &mut agent, &named.words());
        assert!(reply.text.contains(&format!("deckhand {}", named.words())), "{}", reply.text);
        let [row] = &reply.commands[..] else {
            assert!(reply.commands.is_empty() && reply.text.contains("You may not use this now."), "{name}: {reply:?}");
            continue;
        };
        told += 1;
        assert_eq!((self::name(row), &*row.about), (name, name.about()));
        assert_eq!(row.example.as_ref().unwrap().read::<Command>().unwrap().name(), name);
        for (part, schema) in [("arguments", &row.arguments), ("reply", &row.reply)] {
            assert_eq!(schema.as_ref().unwrap().read::<Value>().unwrap()["$ref"], whole["commands"][name.as_str()][part]["$ref"], "{name}");
        }
    }
    assert!(told > 150, "{told}");
    for words in ["agent.start", "agent_start", "deckhand agent start", "  agent   start "] {
        assert_eq!(names(&helps(&mut desk, &mut agent, words)), [CommandName::AgentStart].into(), "{words}");
    }
    let (group, all) = (helps(&mut desk, &mut agent, "agent"), names(&helps(&mut desk, &mut agent, "")));
    assert_eq!(names(&group), all.into_iter().filter(|name| name.words().starts_with("agent ")).collect());
    // (that one runs in the program that the agent starts, and is no command of the core's)
    assert!(helps(&mut desk, &mut agent, "do").commands.is_empty());
    desk.asks(&mut agent, Help { command: Some(Line::new("agent fly").unwrap()) });
    assert_eq!(desk.answer(&mut agent), Heard::Refused(ErrorCode::UnknownCommand));
}

/// `deckhand_read` and `deckhand_run` are its command line: a line of `help` goes through one of them, and what starts a program
/// isn't in there.
#[test]
fn an_agent_without_a_shell_can_do_all_that_help_tells_it_of() {
    let mut desk = Desk::new();
    desk.does(|cx| {
        is_on(cx, AgentId::here(1), ProjectId::here(1), Level::Free, [controls(Control::Workspace)]);
        policy::forgotten(cx, &AgentId::here(1));
        policy::begins(cx, AgentId::here(1), Origin::new(StartedBy::User { role: ROLE, asked: None }, Some(ProjectId::here(1)), Confinement::None, false)).unwrap();
    });
    let mut agent = desk.program(testing::for_agent(1));
    let told = names(&helps(&mut desk, &mut agent, ""));
    let has = |name: &str| told.iter().any(|it| it.as_str() == name);
    let without = "state.get notice.list browser.read browser.click app.call app.screenshot comment.list file.show memory.search memory.note agent.list \
        agent.inbox action_item.set action_item.withdraw agent.watch skill.list library.instructions help";
    assert_eq!(without.split_whitespace().filter(|name| !has(name)).collect::<Vec<_>>(), [""; 0]);
    // (another agent it may start: that one has what its harness gives it)
    assert_eq!(["app.open", "service.start", "job.run"].map(has), [false; 3]);
    for name in told {
        let (tool, named) = (if name.entry().unwrap().does == Does::Reads { Tool::Read } else { Tool::Run }, Named::Command(name));
        let line = format!("{} {}", named.words(), name.entry().unwrap().example);
        let sent = tools::line(tool, &line, Some("the text"), &Nowhere(Reader::Line)).unwrap_or_else(|why| panic!("{line}: {why:?}"));
        assert_eq!(sent.name, name);
    }
}

/// Its starter doesn't get to it any more.
#[test]
fn a_cut_off_agent_is_offered_nothing() {
    let mut desk = Desk::new();
    let mut window = desk.window();
    desk.does(|cx| {
        may(cx, 1, Level::Free, Some(Reach::AllLocal));
        let by = StartedBy::Agent { agent: AgentId::here(1), place: Reach::AllLocal, beside: false, for_job: false, asked: None };
        policy::begins(cx, AgentId::here(2), Origin::new(by, Some(ProjectId::here(2)), Confinement::None, true)).unwrap();
    });
    let mut agent = desk.program(testing::for_agent(2));
    assert!(names(&helps(&mut desk, &mut agent, "")).len() > 50);
    let change = PolicyChange::Preset(PolicyPreset { preset: Level::Strict, role: None });
    desk.asks(&mut window, PolicySet { change, place: which::Place::Project(ProjectId::here(1)) });
    desk.hears(&mut window);
    desk.asks(&mut agent, Help { command: None });
    assert!(matches!(desk.answer(&mut agent), Heard::Refused(_)));
    desk.comes_back(&mut agent);
    assert_eq!(agent.welcome.commands, []);
}

/// The core has one loop, and everybody waits for it. Of `help` it is what the command does, and that its answer becomes JSON; of
/// `state.get` the whole turn, with what the desk of the tests looks at besides.
#[test]
#[ignore = "measures: says nothing in a debug build"]
fn what_an_answer_costs_the_loop() {
    fn says(what: &str, mut took: Vec<Duration>) {
        let first = took.remove(0);
        took.sort();
        println!("{what}: first {first:?}, later {:?}, the slowest {:?}", took[took.len() / 2], took[took.len() - 1]);
    }
    let mut desk = Desk::new();
    for words in ["agent start", "state get", "request outcome", "agent", "all of them"] {
        let help = Help { command: Some(words).filter(|it| *it != "all of them").map(|it| Line::new(it).unwrap()) };
        let (mut took, mut bytes) = (vec![], 0);
        for _ in 0..500 {
            desk.does(|cx| {
                let began = Instant::now();
                let Ok(Answer::Now(reply)) = help.clone().run(cx) else { panic!("it answers at once") };
                bytes = Typed::of(&reply).text().len();
                took.push(began.elapsed());
            });
        }
        says(&format!("help, {words}, {bytes} bytes"), took);
    }
    let rows = (0..5).flat_map(|kind| (1..400).map(move |n| ((kind, n), Size { text: 40, list: 2 }))).collect();
    shows(&mut desk, &views(&rows));
    let mut agent = agent_in(&mut desk, 1, Reach::AllLocal);
    let turn = |_| {
        let began = Instant::now();
        desk.asks(&mut agent, StateGet { select: None, after: None });
        let took = began.elapsed();
        assert_eq!(desk.answer(&mut agent), Heard::Done);
        took
    };
    says("state.get of 2,000 rows", (0..200).map(turn).collect());
}
