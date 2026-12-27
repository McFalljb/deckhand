//! What the user chose holds for everybody at once, nobody gets more by a row that can't be read, and nobody by whoever
//! started them being gone.

use std::collections::BTreeMap;

use deckhand_protocol::{
    agent::Confinement,
    caller::Caller,
    command::{Command, CommandName},
    error::ErrorCode,
    id::AgentId,
    message::{ClientMessage, CoreMessage, Final, Finally, Request, ResultMessage, Said},
    policy::{Act, Bounds, Capability, Control, Decision, PolicyAct, PolicyCapability, PolicyControl, PolicyFollow, PolicyPreset, PolicyReach, PolicyScript, Preset, Reach, SettingRef, Starting},
    text::Line,
    version::OrNew,
    view::ViewName,
    which::{Everything, OneRole, OrAll},
};
use serde_json::{Value, json};

use super::*;
use crate::{
    engine::{
        io::{Lasts, Storage as _},
        testing::{Heard::*, *},
        tokens::{self, Gets, Token},
    },
    model::rows::Kept,
    probe::{Probe, Rest, a_script},
};

const TAB: AgentRole = AgentRole::TabAgent;

fn project(n: u64) -> ProjectId {
    ProjectId::here(n)
}
fn agent(n: u64) -> AgentId {
    AgentId::here(n)
}
fn preset(preset: Level) -> PolicyChange {
    PolicyChange::Preset(PolicyPreset { preset, role: None })
}
fn files(role: AgentRole, decision: Decision) -> PolicyChange {
    PolicyChange::Capability(PolicyCapability { role, capability: Capability::Files, decision })
}
fn choose(place: Option<ProjectId>, change: PolicyChange) -> PolicySet {
    PolicySet { change, place: place.map_or(Place::Default(Yes), Place::Project) }
}
fn by_user(role: AgentRole, at: u64) -> Origin {
    Origin::new(StartedBy::User { role, asked: None }, Some(project(at)), Confinement::None, true)
}
fn by_agent(parent: u64, place: Reach, at: u64) -> Origin {
    Origin::new(StartedBy::Agent { agent: agent(parent), place, beside: false, for_job: false, asked: None }, Some(project(at)), Confinement::None, true)
}
/// An agent of another machine, and what it has there with these settings.
fn visitor() -> AgentId {
    "agt_1@0707070707070707".parse().unwrap()
}
fn at_home(home: &Policies, role: AgentRole) -> AgentRights {
    home.rights(None, role, Confinement::None, true).unwrap()
}
/// It comes here, and starts one in the first project: nearer than it can be, which counts for nothing.
fn comes(cx: &mut Cx<'_>, home: &Policies, role: AgentRole) {
    begins(cx, visitor(), Origin::new(StartedBy::Elsewhere(AtHome::default()), None, Confinement::None, true)).unwrap();
    visits(cx, &visitor(), at_home(home, role));
    let by = StartedBy::Agent { agent: visitor(), place: Reach::OwnSession, beside: true, for_job: false, asked: None };
    begins(cx, agent(2), Origin::new(by, Some(project(1)), Confinement::None, true)).unwrap();
}
fn rights(desk: &Desk, n: u64) -> Option<AgentRights> {
    rights_of(desk.model(), &agent(n)).cloned()
}
/// What such an agent gets where nobody can read what the user chose.
fn closed(role: AgentRole) -> AgentRights {
    Policies::new(Rules::unread()).rights(None, role, Confinement::None, true).unwrap()
}
fn a_row(desk: &Desk, table: &str, key: &Value) -> Option<String> {
    desk.there.0.borrow().store.get(&(table.into(), key.to_string())).cloned()
}
/// Another core wrote this, and then this one starts.
fn finds(desk: &mut Desk, table: &str, key: &Value, row: &Value) {
    desk.there.0.borrow_mut().store.insert((table.into(), key.to_string()), row.to_string());
    desk.restart(Ends::Killed);
}
fn full(desk: &Desk, is_full: bool) {
    desk.there.0.borrow_mut().trouble = is_full.then(|| Refusal::new(ErrorCode::DiskFull, "The disk is full."));
}

/// Rows that nobody can read here: not a row at all, a limit of a newer Deckhand, a preset of one, and a choice that says more
/// than this core knows of it.
fn unreadable() -> [Value; 5] {
    [
        json!({ "new": 1 }),
        json!([{ "kind": "preset", "preset": "free" }, { "kind": "hours", "role": "tab_agent", "from": 9, "to": 17 }]),
        json!([{ "kind": "preset", "preset": "paranoid" }]),
        json!([{ "kind": "preset", "preset": "free", "until": 1 }]),
        json!([{ "kind": "preset", "preset": "free" }, { "kind": "capability", "capability": "files", "decision": "allow" }]),
    ]
}

/// A choice that isn't known counts as the strictest for what it is about, and the rest counts as it is.
#[test]
fn a_choice_of_a_newer_deckhand_counts_as_a_no() {
    let act = |act, decision| PolicyChange::Act(PolicyAct { role: TAB, act, decision });
    for (choice, counts) in [
        (json!({ "kind": "capability", "role": "tab_agent", "capability": "files", "decision": "allow_twice" }), Some(files(TAB, Decision::Deny))),
        (json!({ "kind": "capability", "role": "tab_agent", "capability": "files", "decision": "allow", "until": 7 }), Some(files(TAB, Decision::Deny))),
        (json!({ "kind": "act", "role": "tab_agent", "act": "delete", "decision": 1 }), Some(act(Act::Delete, Decision::Deny))),
        (json!({ "kind": "control", "role": "tab_agent", "control": "galaxy" }), Some(PolicyChange::Control(PolicyControl { role: TAB, control: Control::OwnWork }))),
        (json!({ "kind": "reach", "role": "tab_agent", "reach": "galaxy" }), Some(PolicyChange::Reach(PolicyReach { role: TAB, reach: Reach::OwnSession }))),
        (json!({ "kind": "script", "act": "delete", "decision": "maybe" }), Some(PolicyChange::Script(PolicyScript { act: Act::Delete, decision: Decision::Deny }))),
        // (of an area, a kind of change and a role that aren't here)
        (json!({ "kind": "capability", "role": "tab_agent", "capability": "payments", "decision": "allow" }), None),
        (json!({ "kind": "act", "role": "tab_agent", "act": "pay", "decision": "allow" }), None),
        (json!({ "kind": "reach", "role": "butler", "reach": "all_local" }), None),
    ] {
        let mut desk = Desk::new();
        let row = json!([{ "kind": "preset", "preset": "free" }, choice]);
        finds(&mut desk, "policy", &json!(null), &row);
        let mut want = Policies::new(Rules::preset(Level::Free));
        counts.into_iter().for_each(|change| want.change(None, change).unwrap());
        assert_eq!(desk.model()[Policy].everywhere(), &want.everywhere, "{choice}");
        assert_eq!(desk.there.0.borrow().notes, Vec::<String>::new());

        // The user chooses something else there, and the newer Deckhand finds its own again. Unless a preset covers that.
        let mut window = desk.window();
        desk.asks(&mut window, choose(None, act(Act::Quit, Decision::Deny)));
        assert_eq!(desk.answer(&mut window), Done);
        let now: Value = serde_json::from_str(&a_row(&desk, "policy", &json!(null)).unwrap()).unwrap();
        assert_eq!(now, json!([row[0], choice, { "kind": "act", "role": "tab_agent", "act": "quit", "decision": "deny" }]));
        desk.asks(&mut window, choose(None, PolicyChange::Preset(PolicyPreset { preset: Level::Free, role: Some(AgentRole::Job) })));
        assert_eq!(desk.answer(&mut window), Done);
        assert!(a_row(&desk, "policy", &json!(null)).unwrap().contains(&choice.to_string()), "it is about another role: {choice}");
        desk.asks(&mut window, choose(None, preset(Level::Free)));
        assert_eq!(desk.answer(&mut window), Done);
        assert_eq!(a_row(&desk, "policy", &json!(null)).unwrap(), json!([{ "kind": "preset", "preset": "free" }]).to_string());
    }
}

/// What the two places have in the store, and what the user does then, in every order. While a row can't be read, nobody
/// there has more than what asks before everything, and nothing is written over it. One choice there opens one thing.
#[test]
fn what_cant_be_read_never_allows_more() {
    what_cant_be_read(3, [100, 0]);
}
#[test]
#[ignore = "the same for long: with one step more"]
fn what_cant_be_read_never_allows_more_after_one_step_more() {
    what_cant_be_read(4, [1_000, 10]);
}
/// `least`: how often somebody was held back, and how often a choice gave back what was gone.
fn what_cant_be_read(steps: usize, least: [usize; 2]) {
    #[derive(Debug, Clone, Copy, PartialEq)]
    enum It {
        /// A newer core had the store meanwhile.
        Unreadable(Option<u64>),
        /// The user allows files there. At first the disk is full.
        Chooses(Option<u64>),
        Starts,
    }
    use It::*;
    let places = [None, Some(1)];
    let all: Vec<_> = places.iter().flat_map(|at| [Unreadable(*at), Chooses(*at)]).chain([Starts]).collect();
    let mut orders: Vec<Vec<It>> = vec![vec![]];
    for _ in 0..steps {
        let more = |order: &Vec<It>| all.iter().filter(|it| order.last() != Some(it)).map(|it| [&order[..], &[*it]].concat()).collect::<Vec<_>>();
        orders = orders.iter().flat_map(more).collect();
    }
    let role = |n: u64| AgentRole::ALL[n as usize - 1];
    let key = |place: Option<u64>| json!(place.map(project));
    let (mut was_closed, mut was_opened) = (0, 0);
    for (nth, order) in orders.into_iter().enumerate() {
        let unreadable = &unreadable()[nth % 5];
        let mut desk = Desk::new();
        desk.does(|cx| {
            cx.model[Policy].choose(&None, preset(Level::Free)).unwrap();
            cx.model[Policy].choose(&Some(project(1)), PolicyChange::Reach(PolicyReach { role: TAB, reach: Reach::AllLocal })).unwrap();
            // The project says no to one thing itself.
            cx.model[Policy].choose(&Some(project(1)), PolicyChange::Act(PolicyAct { role: TAB, act: Act::Quit, decision: Decision::Deny })).unwrap();
            (1..=3).for_each(|n| begins(cx, agent(n), by_user(role(n), 1)).unwrap());
        });
        let mut window = desk.window();
        let now = |desk: &Desk| [1, 2, 3].map(|n| rights(desk, n).unwrap());
        let mut unread = BTreeSet::new();
        for (at, it) in order.iter().enumerate() {
            let what = format!("{:?} with {unreadable}", &order[..=at]);
            let before = now(&desk);
            match *it {
                Unreadable(place) => {
                    finds(&mut desk, "policy", &key(place), unreadable);
                    unread.insert(place);
                    let named = format!("policy that this Deckhand can't read, and leaves it: {}", key(place));
                    assert!(desk.there.0.borrow().notes.iter().any(|note| note.contains(&named)), "{what}");
                    desk.comes_back(&mut window);
                }
                Starts => {
                    desk.restart(Ends::Killed);
                    desk.comes_back(&mut window);
                    assert_eq!(now(&desk), before, "{what}");
                }
                Chooses(place) => {
                    let allow = choose(place.map(project), files(TAB, Decision::Allow));
                    full(&desk, true);
                    desk.asks(&mut window, allow.clone());
                    assert_eq!((desk.answer(&mut window), now(&desk)), (Refused(ErrorCode::DiskFull), before.clone()), "{what}");
                    full(&desk, false);
                    let row = a_row(&desk, "policy", &key(place));
                    assert!(!unread.contains(&place) || row == Some(unreadable.to_string()), "{what}");
                    // (the same as what the protocol says that one choice does)
                    let mut want = desk.model()[Policy].set().clone();
                    want.change(place.map(project).as_ref(), allow.change.clone()).unwrap();
                    desk.asks(&mut window, allow);
                    assert_eq!((desk.answer(&mut window), desk.model()[Policy].set()), (Done, &want), "{what}");
                    if unread.remove(&place) && unread.is_empty() && place == Some(1) {
                        was_opened += 1;
                        for (n, (now, before)) in (1..).zip(now(&desk).iter().zip(&before)) {
                            let opened = |it: Capability| role(n) == TAB && it == Capability::Files;
                            let others =
                                |it: &AgentRights| Bounds { capabilities: Capability::ALL.iter().filter(|area| !opened(**area)).map(|area| (*area, it.capability(*area))).collect(), ..it.all() };
                            assert_eq!(others(now), others(before), "one choice opens one thing: {what}");
                            assert_eq!(now.capability(Capability::Files), if role(n) == TAB { Decision::Allow } else { Decision::Ask }, "{what}");
                        }
                    }
                }
            }
            assert_eq!(desk.model()[Policy].unread(), unread.iter().map(|place| place.map(project)).collect(), "{what}");
            for place in &unread {
                assert_eq!(a_row(&desk, "policy", &key(*place)), Some(unreadable.to_string()), "nothing is written over it: {what}");
            }
            for (n, now) in (1..).zip(now(&desk)).filter(|_| !unread.is_empty()) {
                was_closed += 1;
                assert!(now.is_within(&closed(role(n))), "{:?} has more than what asks for everything: {what}", role(n));
                // (as long as the project's own row was never one that can't be read)
                let denies = role(n) == TAB && !order[..=at].contains(&Unreadable(Some(1)));
                assert_eq!(now.act(Act::Quit), if denies { Decision::Deny } else { Decision::Ask }, "what the project denies stays denied: {what}");
            }
            if unread.contains(&None) {
                assert_eq!(desk.model()[Policy].everywhere(), &Rules::unread(), "scripts ask, too: {what}");
            }
        }
    }
    assert!(was_closed > least[0] && was_opened > least[1], "{was_closed} {was_opened}");
}

/// Whoever does what a refusal says gets there, also where something can't be read. That is named first, each place for itself, and
/// what the project chose is still there then, and is named as well.
#[test]
fn what_a_refusal_names_lifts_it() {
    let own_work = PolicyChange::Control(PolicyControl { role: TAB, control: Control::OwnWork });
    for (unread, steps) in [(vec![], vec![Some(1)]), (vec![None], vec![None, Some(1)]), (vec![Some(1)], vec![Some(1), Some(1)]), (vec![None, Some(1)], vec![None, Some(1), Some(1)])] {
        let mut desk = Desk::new();
        let (mut window, mut client) = (desk.window(), desk.agent(1, Level::Free));
        desk.asks(&mut window, choose(None, preset(Level::Free)));
        desk.asks(&mut window, choose(Some(project(1)), own_work.clone()));
        unread.iter().for_each(|place: &Option<u64>| finds(&mut desk, "policy", &json!(place.map(project)), &json!(7)));
        [&mut window, &mut client].into_iter().for_each(|it| desk.comes_back(it));
        for (at, step) in steps.iter().enumerate() {
            desk.runs(&mut client, "set a 1");
            let refusal = refused(&mut desk, &mut client);
            let lift = refusal.lift().unwrap_or_else(|| panic!("{unread:?}, {at}: {refusal:?}"));
            let SettingRef::Policy(set) = &lift.setting else { panic!("{lift:?}") };
            let change = if at < unread.len() { preset(Level::NEW) } else { PolicyChange::Control(PolicyControl { role: TAB, control: Control::Workspace }) };
            assert_eq!((set, &lift.also[..]), (&choose(step.map(project), change), &[][..]), "{unread:?}, {at}");
            desk.asks(&mut window, set.clone());
            desk.hears(&mut window);
        }
        desk.runs(&mut client, "set a 1");
        assert_eq!((desk.answer(&mut client), desk.model()[Probe].row("a")), (Done, Some("1")), "{unread:?}");
    }
}

/// An agent whose starter doesn't get to it any more may nothing, and neither may those that it started. It still hears why, and
/// what would help: whoever does that has it go on. Until then its hello says that there is nothing it can do.
#[test]
fn whoever_lost_their_place_hears_what_gives_it_back() {
    let reach = |reach| PolicyChange::Reach(PolicyReach { role: TAB, reach });
    let control = PolicyChange::Control(PolicyControl { role: TAB, control: Control::Workspace });
    // (the preset gives the starter less than it had: then all that this takes is named)
    let after = [control.clone(), reach(Reach::AllLocal)];
    for (unread, steps) in [(None, vec![&after[1..]]), (Some(1), vec![&[preset(Level::NEW)][..], &after])] {
        let mut desk = Desk::new();
        let mut window = desk.window();
        desk.does(|cx| {
            may(cx, 1, Level::Free, Some(Reach::AllLocal));
            may(cx, 2, Level::Free, None);
            forgotten(cx, &agent(2));
            begins(cx, agent(2), by_agent(1, Reach::AllLocal, 2)).unwrap();
            begins(cx, agent(3), by_agent(2, Reach::OwnSession, 2)).unwrap();
        });
        let mut clients = [2, 3].map(|n| desk.program(Token { caller: Caller::Agent { agent: agent(n), role: TAB }, gets: Gets::Nothing, tab: None, session: None, good: always() }));
        for client in &mut clients {
            desk.runs(client, "set a 1");
            assert_eq!(desk.answer(client), Done);
        }
        if let Some(n) = unread {
            finds(&mut desk, "policy", &json!(project(n)), &json!(7));
            clients.iter_mut().chain([&mut window]).for_each(|it| desk.comes_back(it));
        } else {
            desk.asks(&mut window, choose(Some(project(1)), reach(Reach::SameProject)));
            desk.hears(&mut window);
        }
        for (n, changes) in steps.into_iter().enumerate() {
            assert_eq!([2, 3].map(|n| rights(&desk, n)), [None, None]);
            for client in &mut clients {
                desk.comes_back(client);
                assert_eq!(client.welcome.commands, []);
                desk.runs(client, "set a 2");
                let refusal = refused(&mut desk, client);
                let lift = refusal.lift().unwrap_or_else(|| panic!("{refusal:?}"));
                let named: Vec<_> = std::iter::once(&lift.setting).chain(&lift.also).cloned().collect();
                assert_eq!(named, changes.iter().map(|change| SettingRef::Policy(choose(Some(project(1)), change.clone()))).collect::<Vec<_>>(), "{refusal:?}");
                let why = if unread.is_some() && n == 0 { "can't read" } else { "doesn't get to where it works" };
                assert!(refusal.message().contains(why), "{refusal:?}");
            }
            changes.iter().for_each(|change| _ = desk.asks(&mut window, choose(Some(project(1)), change.clone())));
            desk.hears(&mut window);
        }
        for client in &mut clients {
            desk.comes_back(client);
            assert!(client.welcome.commands.contains(&OrNew::Known(CommandName::TerminalSendText)), "{unread:?}");
            desk.runs(client, "set a 2");
            assert_eq!(desk.answer(client), Done, "{unread:?}");
        }
    }
}
fn refused(desk: &mut Desk, client: &mut Someone) -> Refusal {
    match desk.hears(client).pop() {
        Some(CoreMessage::Result(ResultMessage { result: Said::Final(Finally { answer: Final::Refused(refused) }), .. })) => refused.refusal,
        other => panic!("{other:?}"),
    }
}

/// 1 and 2 are linked from now on, and nothing else is.
fn links(cx: &mut Cx<'_>) {
    near(cx, [((project(1), project(2)), Reach::LinkedProjects)].into());
}

/// How far an agent is from its starter goes by where both are now, and by whether those are linked now, whatever anybody said of that
/// then. Only whether it is in its starter's own session is said, by whoever has it go on.
#[test]
fn how_far_an_agent_is_from_its_starter_goes_by_where_both_are() {
    use Reach::*;
    let from = |starter: u64, place| StartedBy::Agent { agent: agent(starter), place, beside: false, for_job: false, asked: None };
    let user = || StartedBy::User { role: TAB, asked: None };
    // 1 has 2 in its own session. Then somebody goes on elsewhere, and this far 1 has to reach.
    type Moves = Vec<(u64, u64, StartedBy)>;
    // (`None`: as far as their projects are)
    let cases: [(&str, Moves, Option<Reach>); 10] = [
        ("elsewhere", vec![(2, 2, user())], None),
        ("whoever has it go on says that this is a linked one", vec![(2, 2, from(1, LinkedProjects))], None),
        ("from somebody else, who is nearer", vec![(2, 2, from(3, OwnSession))], None),
        ("another project is in no session of the starter's", vec![(2, 2, from(1, OwnSession))], None),
        ("there and back", vec![(2, 2, user()), (2, 1, user())], Some(SameProject)),
        ("in the same place, confined otherwise", vec![(2, 1, user())], Some(OwnSession)),
        ("in the same project, and somebody says how far", vec![(2, 1, from(1, SameProject))], Some(SameProject)),
        ("the starter goes", vec![(1, 2, user())], None),
        ("the starter goes, and comes back", vec![(1, 2, user()), (1, 1, user())], Some(SameProject)),
        ("both go", vec![(1, 2, user()), (2, 2, user())], Some(SameProject)),
    ];
    for (what, moves, takes) in cases {
        for (reach, are_linked) in Reach::ALL.iter().flat_map(|reach| [(reach, false), (reach, true)]) {
            let takes = takes.unwrap_or(if are_linked { LinkedProjects } else { AllLocal });
            let mut desk = Desk::new();
            desk.does(|cx| {
                drop(choose(None, PolicyChange::Reach(PolicyReach { role: TAB, reach: PairedMachines })).run(cx).unwrap());
                (1..=3).for_each(|n| {
                    if n != 2 {
                        begins(cx, agent(n), by_user(TAB, 1)).unwrap()
                    }
                });
                begins(cx, agent(2), by_agent(1, OwnSession, 1)).unwrap();
                for (n, to, by) in &moves {
                    begins(cx, agent(*n), Origin::new(by.clone(), Some(project(*to)), Confinement::None, true)).unwrap();
                }
                let there = moves.iter().rfind(|it| it.0 == 1).map_or(1, |it| it.1);
                drop(choose(Some(project(there)), PolicyChange::Reach(PolicyReach { role: TAB, reach: *reach })).run(cx).unwrap());
            });
            desk.restart(Ends::Killed);
            // (as it was said again to this core)
            if are_linked {
                desk.does(links);
            }
            assert_eq!(rights(&desk, 2).is_some(), *reach >= takes, "{what}, with {reach:?}, linked: {are_linked}");
        }
    }
    // Then it doesn't begin there, and whoever tried hears what it takes.
    let mut desk = Desk::new();
    desk.does(|cx| {
        begins(cx, agent(1), by_user(TAB, 1)).unwrap();
        begins(cx, agent(2), by_agent(1, OwnSession, 1)).unwrap();
        let refusal = begins(cx, agent(2), by_user(TAB, 2)).unwrap_err();
        let to = choose(None, PolicyChange::Reach(PolicyReach { role: TAB, reach: AllLocal }));
        assert_eq!((refusal.code(), refusal.lift().map(|lift| &lift.setting)), (ErrorCode::OutOfReach, Some(&SettingRef::Policy(to))), "{refusal:?}");
        cx.model.undo();
    });
}

/// A row whose very key can't be read could be about any place, so it counts for all. The user's next choice for everywhere
/// takes it out.
#[test]
fn a_row_for_nobody_knows_where_closes_everywhere() {
    let mut desk = Desk::new();
    let mut window = desk.window();
    desk.asks(&mut window, choose(Some(project(1)), preset(Level::Free)));
    desk.asks(&mut window, choose(None, preset(Level::Free)));
    finds(&mut desk, "policy", &json!({ "galaxy": 1 }), &json!([{ "kind": "preset", "preset": "strict" }]));
    desk.comes_back(&mut window);
    desk.does(|cx| begins(cx, agent(1), by_user(TAB, 1)).unwrap());
    assert!(rights(&desk, 1).unwrap().is_within(&closed(TAB)));
    desk.asks(&mut window, choose(Some(project(1)), preset(Level::Free)));
    assert!(rights(&desk, 1).unwrap().is_within(&closed(TAB)), "it can be about more than this project");
    desk.asks(&mut window, choose(None, preset(Level::Free)));
    desk.hears(&mut window);
    assert_eq!(rights(&desk, 1).unwrap().all(), Policies::new(Rules::preset(Level::Free)).rights(None, TAB, Confinement::None, true).unwrap().all());
    let left: Vec<_> = desk.there.0.borrow().store.keys().filter(|(table, _)| table == "policy").map(|(_, key)| key.clone()).collect();
    assert_eq!(left, ["\"prj_1\"", "null"]);
}

/// A starts B, B starts C, A and B are forgotten, somebody else has B go on elsewhere, the user tightens and loosens, and the core
/// starts anew: in every order. Whoever can come back has what follows from the whole story, which the test alone remembers.
mod whose_child_an_agent_is_is_kept {
    use super::*;

    /// Every so-manieth order, from the `first` on.
    fn each(first: usize, every: usize) {
        #[derive(Debug, Clone, Copy, PartialEq)]
        enum It {
            AStartsB,
            BStartsC,
            Forgotten(u64),
            /// The user has it go on, in C's project and confined.
            BGoesOn,
            Tightens,
            Loosens,
            Restarts,
        }
        use It::*;
        let less = Bounds { reach: Reach::SameProject, ..Bounds::none() };
        // A is where the user denies files, and the others aren't. B got less than it could have.
        let b = StartedBy::Agent { agent: agent(1), place: Reach::LinkedProjects, beside: true, for_job: false, asked: Some(Box::new(less)) };
        let origins = [by_user(AgentRole::Atlas, 1), Origin::new(b, Some(project(2)), Confinement::Sandboxed, true), by_agent(2, Reach::OwnSession, 3)];
        /// By the story, however long ago whoever started it is forgotten. `began`: where each and its starter were when it was
        /// started. As long as both are there, it is in the session that was said then. Else it goes by where they are now.
        fn told(n: u64, origins: &[Origin; 3], began: &[[Option<ProjectId>; 2]; 3], set: &Policies) -> Option<AgentRights> {
            let it = &origins[n as usize - 1];
            let StartedBy::Agent { agent, place: said, beside, for_job, asked } = &it.by else { return set.rights(it.project.as_ref(), AgentRole::Atlas, it.confinement, it.shell) };
            let parent = told(agent.local.get(), origins, began, set)?;
            let are = [it.project, origins[agent.local.get() as usize - 1].project];
            let place = match are {
                _ if are == began[n as usize - 1] && *said == Reach::OwnSession => *said,
                [here, there] if here == there => Reach::SameProject,
                _ if are.iter().all(|it| [Some(project(1)), Some(project(2))].contains(it)) => Reach::LinkedProjects,
                _ => Reach::AllLocal,
            };
            let child = parent.child(&Starting {
                place,
                beside: *beside,
                for_job: *for_job,
                policies: set,
                project: it.project.as_ref(),
                confinement: it.confinement,
                shell: it.shell,
                asked: asked.as_deref(),
            });
            child.ok()
        }
        let mut orders: Vec<Vec<It>> = vec![vec![]];
        let all = [AStartsB, BStartsC, Forgotten(1), Forgotten(2), BGoesOn, Tightens, Loosens, Restarts];
        for _ in 0..all.len() {
            let after = |order: &Vec<It>, it: &It| {
                let was = |other| order.contains(&other);
                !was(*it)
                    && match it {
                        BStartsC | BGoesOn => was(AStartsB) && !was(Forgotten(2)),
                        Forgotten(2) => was(AStartsB),
                        AStartsB => !was(Forgotten(1)),
                        Loosens => was(Tightens),
                        _ => true,
                    }
            };
            orders = orders.iter().flat_map(|order| all.iter().filter(|it| after(order, it)).map(move |it| [&order[..], &[*it]].concat())).collect();
        }
        assert!(orders.len() > 500, "{}", orders.len());
        let (mut orphans, mut too_far, mut went_on) = (0, 0, 0);
        for (nth, order) in orders.into_iter().enumerate().skip(first).step_by(every) {
            let mut desk = Desk::new();
            let mut origins = origins.clone();
            let mut set = Policies::new(Rules::preset(Level::NEW));
            let user = |desk: &mut Desk, set: &mut Policies, place: Option<ProjectId>, change: PolicyChange| {
                set.change(place.as_ref(), change.clone()).unwrap();
                desk.does(|cx| drop(choose(place, change).run(cx).unwrap()));
            };
            user(&mut desk, &mut set, Some(project(1)), files(AgentRole::Atlas, Decision::Deny));
            user(&mut desk, &mut set, None, PolicyChange::Reach(PolicyReach { role: AgentRole::Atlas, reach: Reach::AllLocal }));
            desk.does(|cx| {
                links(cx);
                begins(cx, agent(1), origins[0].clone()).unwrap();
            });
            let (mut there, mut began) = (vec![1], [[None; 2]; 3]);
            for (at, it) in order.iter().enumerate() {
                match *it {
                    AStartsB | BStartsC => {
                        let n = if *it == AStartsB { 2 } else { 3 };
                        began[n as usize - 1] = [n, n - 1].map(|n| origins[n as usize - 1].project);
                        let may = there.contains(&(n - 1)) && told(n, &origins, &began, &set).is_some();
                        let tried = tries(&mut desk, agent(n), &origins[n as usize - 1]);
                        assert_eq!(tried.is_ok(), may, "{:?}", &order[..=at]);
                        there.extend(may.then_some(n));
                    }
                    Forgotten(n) => {
                        desk.does(|cx| forgotten(cx, &agent(n)));
                        there.retain(|other| *other != n);
                    }
                    BGoesOn if there.contains(&2) => {
                        let now = Origin::new(StartedBy::User { role: AgentRole::Atlas, asked: None }, Some(project(3)), Confinement::ReadOnly, false);
                        let mut then = origins.clone();
                        then[1] = Origin { by: origins[1].by.clone(), ..now.clone() };
                        let may = told(2, &then, &began, &set).is_some();
                        assert_eq!(tries(&mut desk, agent(2), &now).is_ok(), may, "{:?}", &order[..=at]);
                        if may {
                            origins = then;
                            went_on += usize::from(!there.contains(&1));
                        }
                    }
                    BGoesOn => {}
                    // (or A doesn't reach any more to where B is)
                    Tightens if nth % 2 == 0 => user(&mut desk, &mut set, None, PolicyChange::Reach(PolicyReach { role: AgentRole::Atlas, reach: Reach::OwnSession })),
                    Tightens => user(&mut desk, &mut set, None, preset(Level::Strict)),
                    Loosens => user(&mut desk, &mut set, None, preset(Level::Free)),
                    Restarts => {
                        desk.restart(Ends::Killed);
                        desk.does(links);
                    }
                }
                for n in 1..=3 {
                    let want = there.contains(&n).then(|| told(n, &origins, &began, &set)).flatten();
                    assert_eq!(rights(&desk, n), want, "{n} after {:?}", &order[..=at]);
                    too_far += usize::from(there.contains(&n) && want.is_none());
                    if n > 1
                        && let Some(rights) = &want
                    {
                        assert_eq!(rights.capability(Capability::Files), Decision::Deny, "it has what A never had");
                        orphans += usize::from(!there.contains(&(n - 1)));
                    }
                }
            }
            there.iter().for_each(|n| desk.does(|cx| forgotten(cx, &agent(*n))));
            assert!(!desk.there.0.borrow().store.keys().any(|(table, _)| table == "agent_origins"), "{order:?}");
        }
        assert!(orphans > 1_500 / every && too_far > 300 / every && went_on > 150 / every, "{orphans} {too_far} {went_on}");
    }

    #[test]
    fn a() {
        each(0, 15);
    }
    #[test]
    fn b() {
        each(1, 15);
    }
    #[test]
    fn c() {
        each(2, 15);
    }
    #[test]
    #[ignore = "the same for long: every order"]
    fn all() {
        each(0, 1);
    }
}

/// A starts B, and both programs end. The user takes something from A's project, A is forgotten, and B goes on. It is what it
/// was, with the rights that follow by then, whenever the core starts anew in between. While it had no program, nothing could act
/// in its name.
#[test]
fn whoever_goes_on_is_what_they_were() {
    let caller = |n| Caller::Agent { agent: agent(n), role: TAB };
    let token = |n| Token { caller: caller(n), gets: Gets::Nothing, tab: None, session: None, good: always() };
    let less = || choose(Some(project(1)), PolicyChange::Control(PolicyControl { role: TAB, control: Control::OwnWork }));
    for (restarts, tightens) in (0..32).flat_map(|restarts| [(restarts, true), (restarts, false)]) {
        let mut desk = Desk::new();
        let _a = desk.agent(1, Level::Free);
        desk.does(|cx| {
            may(cx, 1, Level::Free, Some(Reach::AllLocal));
            drop(choose(None, PolicyChange::Control(PolicyControl { role: TAB, control: Control::Workspace })).run(cx).unwrap());
            begins(cx, agent(2), by_agent(1, Reach::AllLocal, 2)).unwrap();
        });
        let mut b = desk.program(token(2));
        desk.runs(&mut b, "set a 1");
        assert_eq!(desk.answer(&mut b), Done);
        let steps: [&dyn Fn(&mut Cx<'_>); 5] = [
            &|cx| tokens::revoke(cx, |of| *of == caller(1)),
            &|cx| tokens::revoke(cx, |of| *of == caller(2)),
            &|cx| {
                if tightens {
                    drop(less().run(cx).unwrap())
                }
            },
            &|cx| forgotten(cx, &agent(1)),
            &|_| (),
        ];
        for (n, step) in steps.into_iter().enumerate() {
            desk.does(step);
            assert!(n == 0 || desk.there.0.borrow().dropped.contains(&b.link), "its program has ended");
            if restarts & 1 << n != 0 {
                desk.restart(Ends::Killed);
            }
        }
        let mut b = desk.program(token(2));
        desk.runs(&mut b, "set a 2");
        assert_eq!(desk.answer(&mut b), if tightens { Refused(ErrorCode::NotPermitted) } else { Done }, "{restarts:b}");
        assert_eq!(rights(&desk, 1), None);
    }
}

/// A newer Deckhand wrote something new about B, an older one has the store for a while, and then the newer one comes back. In
/// between nobody can say whose child B is, so it may nothing; and no row goes that could be its parent's.
#[test]
fn an_older_core_loses_nobody() {
    let mut desk = Desk::new();
    desk.does(|cx| {
        begins(cx, agent(1), by_user(AgentRole::Atlas, 1)).unwrap();
        begins(cx, agent(2), by_agent(1, Reach::OwnSession, 1)).unwrap();
        forgotten(cx, &agent(1));
    });
    let before = rights(&desk, 2);
    assert!(before.is_some());
    let key = json!(agent(2));
    let row: Value = serde_json::from_str(&a_row(&desk, "agent_origins", &key).unwrap()).unwrap();
    let mut newer = row.clone();
    newer["until"] = json!(7);
    finds(&mut desk, "agent_origins", &key, &newer);
    desk.restart(Ends::Killed);
    desk.does(|cx| {
        begins(cx, agent(3), by_user(TAB, 1)).unwrap();
        forgotten(cx, &agent(3));
    });
    assert_eq!(rights(&desk, 2), None);
    // (the newer one reads its own row. Here that is one which this core can read.)
    finds(&mut desk, "agent_origins", &key, &row);
    assert_eq!(rights(&desk, 2), before);
    desk.does(|cx| forgotten(cx, &agent(2)));
    assert!(!desk.there.0.borrow().store.keys().any(|(table, _)| table == "agent_origins"), "nothing is kept for nobody");
}
/// As in a command: if it is refused, nothing of it stays.
fn tries(desk: &mut Desk, agent: AgentId, origin: &Origin) -> Result<(), ErrorCode> {
    let mut said = Ok(());
    desk.does(|cx| {
        said = begins(cx, agent, origin.clone()).map_err(|refusal| refusal.code());
        if said.is_err() {
            cx.model.undo();
        }
    });
    said
}

/// Where everybody asks, the user is asked for an agent in a tab. A job has nobody to ask, so it is told no at once, and
/// nothing of it waits.
#[test]
fn a_job_is_told_no_where_others_ask() {
    use crate::engine::{
        Warning,
        command::{AnyCommand, Told, told},
        io::{Effect, Outside, Pool, Work},
        on,
    };
    use deckhand_protocol::authority::{Is, Target};
    #[derive(Debug, PartialEq)]
    struct LookMemory;
    impl Work for LookMemory {
        type Made = ();
        const POOL: Pool = Pool::Files;
        const EFFECT: Effect = Effect::Looks;
        const AT_MOST: std::time::Duration = std::time::Duration::from_secs(10);
        fn work(self, _: &mut dyn Outside) -> Result<(), Refusal> {
            Ok(())
        }
    }
    #[derive(Debug, Clone, PartialEq)]
    struct LookedMemory;
    impl crate::engine::Step for LookedMemory {
        type Came = ();
        type Reply = deckhand_protocol::command::desk::Done;
        fn go_on(self, _: &mut Cx<'_>, came: Result<(), Refusal>) -> crate::engine::Outcome<Self::Reply> {
            came?;
            Ok(deckhand_protocol::command::desk::Done {}.into())
        }
    }
    struct OwnWork;
    impl AnyCommand for OwnWork {
        fn about(&self, _: &Cx<'_>) -> Result<Target, Refusal> {
            Ok(Target::new(Reach::OwnSession, Is::Shared))
        }
        fn warns(&self, _: &Cx<'_>) -> Option<Warning> {
            None
        }
        fn asks(&self, _: &Cx<'_>) -> String {
            "Pin it?".into()
        }
        fn propose(&self, _: &mut Cx<'_>) -> Result<Told, Refusal> {
            Err(Refusal::new(ErrorCode::Internal, "OwnWork doesn't propose."))
        }
        fn run(&self, cx: &mut Cx<'_>) -> Result<Told, Refusal> {
            cx.wait(on::work(LookMemory), LookedMemory).map(told)
        }
    }
    fn commands(command: &Command) -> Box<dyn AnyCommand + '_> {
        if matches!(command, Command::MemoryPin(_)) { Box::new(OwnWork) } else { (crate::engine::testing::CAST.domains.commands)(command) }
    }
    static DOMAINS: crate::model::Domains = crate::model::Domains { commands, ..*crate::engine::testing::CAST.domains };
    static LOCAL: Cast = Cast { domains: &DOMAINS, ..crate::engine::testing::CAST };

    let write: Command = serde_json::from_str(r#"{"type":"memory.pin","note":"note_k1#9f3c01aa","pinned":true}"#).unwrap();
    for role in [TAB, AgentRole::Job] {
        let mut desk = Desk::of(setup(), &LOCAL);
        let mut window = desk.window();
        desk.asks(&mut window, choose(None, preset(Level::Free)));
        desk.does(|cx| begins(cx, agent(1), by_user(role, 1)).unwrap());
        let caller = Caller::Agent { agent: agent(1), role };
        let mut client = desk.program(Token { caller, gets: Gets::Nothing, tab: None, session: None, good: always() });
        desk.asks(&mut client, write.clone());
        assert_eq!(desk.answer(&mut client), Pending, "{role:?}");
        finds(&mut desk, "policy", &json!(null), &json!(7));
        [&mut window, &mut client].into_iter().for_each(|it| desk.comes_back(it));
        desk.asks(&mut client, write.clone());
        let asks = matches!(desk.answer(&mut client), Asks(..));
        assert_eq!((asks, desk.question(&mut window).is_some()), (role == TAB, role == TAB), "{role:?}");
        if role == AgentRole::Job {
            desk.asks(&mut client, write.clone());
            assert_eq!(desk.answer(&mut client), Refused(ErrorCode::Unattended));
        }
    }
}

/// Without a row, or with one that nobody can read, an agent may nothing, and neither may those that it started. It never
/// becomes somebody that the user started.
#[test]
fn an_agent_from_nowhere_may_nothing() {
    let row = json!({ "by": { "User": { "role": "tab_agent" } }, "confinement": "none", "shell": true });
    let with = |name: &str, value: Value| {
        let mut row = row.clone();
        row[name] = value;
        row
    };
    let of = |parent: u64| json!({ "Agent": { "agent": agent(parent), "place": "own_session", "beside": false, "for_job": false } });
    for bad in [
        None,
        Some(with("until", json!(7))),
        Some(with("confinement", json!("moonlit"))),
        Some(with("by", json!({ "User": { "role": "butler" } }))),
        Some(with("by", json!({ "User": { "role": "tab_agent", "within": "hours" } }))),
        Some(with("by", of(7))),
        // (from themselves, and from their own child)
        Some(with("by", of(1))),
        Some(with("by", of(2))),
    ] {
        let mut desk = Desk::new();
        let mut client = desk.agent(1, Level::Free);
        desk.does(|cx| {
            begins(cx, agent(2), by_agent(1, Reach::OwnSession, 1)).unwrap();
            begins(cx, agent(3), by_agent(2, Reach::OwnSession, 1)).unwrap();
        });
        desk.runs(&mut client, "set a 1");
        assert_eq!(desk.answer(&mut client), Done);
        match &bad {
            Some(bad) => finds(&mut desk, "agent_origins", &json!(agent(1)), bad),
            None => {
                desk.there.0.borrow_mut().store.remove(&("agent_origins".into(), json!(agent(1)).to_string()));
                desk.restart(Ends::Killed);
            }
        }
        assert_eq!([1, 2, 3].map(|n| rights(&desk, n)), [None, None, None], "{bad:?}");
        desk.comes_back(&mut client);
        desk.runs(&mut client, "set a 2");
        assert_eq!(desk.answer(&mut client), Refused(ErrorCode::UserOnly), "{bad:?}");
    }
}

/// Who may not start one there starts none, and who is forgotten starts nobody.
#[test]
fn a_start_that_isnt_allowed_leaves_nothing() {
    let mut desk = Desk::new();
    desk.does(|cx| {
        begins(cx, agent(1), by_user(TAB, 1)).unwrap();
        begins(cx, agent(2), by_agent(1, Reach::OwnSession, 1)).unwrap();
        forgotten(cx, &agent(1));
    });
    let there = |desk: &Desk| (desk.there.0.borrow().store.clone(), [1, 2, 3].map(|n| rights(desk, n)));
    let before = there(&desk);
    assert_eq!([&before.1[0], &before.1[2]], [&None; 2]);
    let less = ErrorCode::GivenLess;
    // (a setting would let it start one there, and nothing starts one for somebody that is forgotten)
    for (n, origin, why) in
        [(3, by_agent(2, Reach::PairedMachines, 1), ErrorCode::OutOfReach), (3, by_agent(1, Reach::OwnSession, 1), less), (3, by_agent(9, Reach::OwnSession, 1), less), (1, by_user(TAB, 1), less)]
    {
        assert_eq!(tries(&mut desk, agent(n), &origin), Err(why), "{origin:?}");
        assert_eq!(there(&desk), before);
    }
}

/// An agent of another machine has what both machines give it, and whoever it starts here never has more: neither by a setting for
/// their own role, nor by one that this machine takes from the other's.
#[test]
fn an_agent_from_elsewhere_follows_the_settings_here() {
    const ATLAS: AgentRole = AgentRole::Atlas;
    let mut desk = Desk::new();
    let mut home = Policies::new(Rules::preset(Level::Free));
    home.change(None, files(ATLAS, Decision::Ask)).unwrap();
    let has = |desk: &Desk| [&visitor(), &agent(2)].map(|it| rights_of(desk.model(), it).map(|it| it.capability(Capability::Files)));
    desk.does(|cx| comes(cx, &home, ATLAS));
    use Decision::{Allow, Ask, Deny};
    for (atlas, tab, both) in [(Allow, Allow, [Ask, Ask]), (Allow, Deny, [Ask, Deny]), (Deny, Allow, [Deny, Deny]), (Allow, Allow, [Ask, Ask])] {
        desk.does(|cx| [files(ATLAS, atlas), files(TAB, tab)].into_iter().for_each(|it| drop(choose(None, it).run(cx).unwrap())));
        assert_eq!(has(&desk), both.map(Some), "{atlas:?} {tab:?}");
        assert!([&visitor(), &agent(2)].iter().all(|it| rights_of(desk.model(), it).unwrap().reach() < Reach::PairedMachines));
    }
    // It is in no project here. So with less than all of this machine it gets nowhere: it may nothing, and neither may whoever it
    // started. Both hear what would help.
    let reach = |reach| choose(None, PolicyChange::Reach(PolicyReach { role: ATLAS, reach }));
    let mut clients =
        [(visitor(), ATLAS), (agent(2), TAB)].map(|(agent, role)| desk.program(Token { caller: Caller::Agent { agent, role }, gets: Gets::Nothing, tab: None, session: None, good: always() }));
    desk.does(|cx| drop(reach(Reach::LinkedProjects).run(cx).unwrap()));
    assert_eq!(has(&desk), [None; 2]);
    for client in &mut clients {
        desk.runs(client, "set a 1");
        let refusal = refused(&mut desk, client);
        let lifts = refusal.lift().is_some_and(|lift| [&lift.setting].into_iter().chain(&lift.also).any(|it| *it == SettingRef::Policy(reach(Reach::AllLocal))));
        assert!(lifts && refusal.code() == ErrorCode::OutOfReach, "{refusal:?}");
    }
    desk.does(|cx| drop(reach(Reach::AllLocal).run(cx).unwrap()));
    assert_eq!(has(&desk), [Some(Ask); 2]);
}

/// What its own machine takes away or gives again counts here in that very unit, for whoever it started, too, and the next core
/// goes by the last word. That it is a visitor is said once: said again, nothing changes, and nothing is refused.
#[test]
fn what_an_agent_from_elsewhere_has_at_home_counts_from_the_word_of_it() {
    const ATLAS: AgentRole = AgentRole::Atlas;
    use Decision::{Allow, Deny};
    let mut desk = Desk::new();
    let mut home = Policies::new(Rules::preset(Level::Free));
    let again = Origin::new(StartedBy::Elsewhere(AtHome::default()), None, Confinement::None, true);
    // (before the first word it may nothing, and starts nobody)
    assert_eq!(tries(&mut desk, visitor(), &again), Ok(()));
    let child = Origin::new(StartedBy::Agent { agent: visitor(), place: Reach::AllLocal, beside: true, for_job: false, asked: None }, Some(project(1)), Confinement::None, true);
    assert_eq!((tries(&mut desk, agent(2), &child), stands(desk.model(), &visitor())), (Err(ErrorCode::GivenLess), Err(None)));
    desk.does(|cx| comes(cx, &home, ATLAS));
    let reach = |reach| PolicyChange::Reach(PolicyReach { role: ATLAS, reach });
    for (change, has) in [
        (reach(Reach::AllLocal), None),
        (files(ATLAS, Deny), None),
        (reach(Reach::PairedMachines), Some(Deny)),
        (files(ATLAS, Allow), Some(Allow)),
        (reach(Reach::OwnSession), None),
        (reach(Reach::PairedMachines), Some(Allow)),
    ] {
        home.change(None, change.clone()).unwrap();
        desk.does(|cx| visits(cx, &visitor(), at_home(&home, ATLAS)));
        for restarts in [false, true] {
            if restarts {
                desk.restart(Ends::Killed);
            }
            assert_eq!([visitor(), agent(2)].map(|it| rights_of(desk.model(), &it).map(|it| it.capability(Capability::Files))), [has; 2], "{change:?}");
            assert_eq!(tries(&mut desk, visitor(), &again), Ok(()));
        }
    }
    // Of somebody who isn't from there it says nothing.
    desk.does(|cx| {
        begins(cx, agent(3), by_user(TAB, 1)).unwrap();
        let before = rights_of(cx.model, &agent(3)).cloned();
        [agent(3), agent(9)].iter().for_each(|it| visits(cx, it, at_home(&home, ATLAS)));
        assert_eq!((rights_of(cx.model, &agent(3)).cloned(), stands(cx.model, &agent(9))), (before, Err(None)));
    });
}

/// What an agent of another machine lacks at home, no setting here gives it. So neither it nor one that it starts is sent to one,
/// also if it isn't let out any more by then.
#[test]
fn what_an_agent_from_elsewhere_lacks_at_home_no_setting_here_lifts() {
    let reach = |reach| PolicyChange::Reach(PolicyReach { role: TAB, reach });
    for less in [PolicyChange::Control(PolicyControl { role: TAB, control: Control::OwnWork }), reach(Reach::AllLocal)] {
        let mut desk = Desk::new();
        let mut home = Policies::new(Rules::preset(Level::Free));
        home.change(None, reach(Reach::PairedMachines)).unwrap();
        desk.does(|cx| {
            // (nothing here is in its way)
            drop(choose(None, reach(Reach::AllLocal)).run(cx).unwrap());
            comes(cx, &home, TAB);
        });
        let mut clients = [visitor(), agent(2)].map(|agent| desk.program(Token { caller: Caller::Agent { agent, role: TAB }, gets: Gets::Nothing, tab: None, session: None, good: always() }));
        home.change(None, less.clone()).unwrap();
        desk.does(|cx| visits(cx, &visitor(), at_home(&home, TAB)));
        for client in &mut clients {
            desk.runs(client, "set a 1");
            let refusal = refused(&mut desk, client);
            assert_eq!((refusal.code(), refusal.lift()), (ErrorCode::GivenLess, None), "{less:?}: {refusal:?}");
        }
    }
}

/// The user takes something away while a command waits: for their yes, for a worker's place, for a worker, for the window, for a
/// word, or for its part. From then on nothing more of it is done, also if the core is killed first and the agent sends it again.
#[test]
fn a_change_holds_for_whatever_waits() {
    let less = || choose(Some(project(1)), PolicyChange::Control(PolicyControl { role: TAB, control: Control::OwnWork }));
    let refused = || finished(Refused(ErrorCode::NotPermitted));
    for (waits, script) in [
        ("for a yes", "of c; set a 1"),
        ("for a yes to a part", "of d; do (of c; set a 1); set a 1"),
        ("for a place", "look mine; set a 1"),
        ("for a worker", "look mine; set a 1"),
        ("for the window", "copy x; set a 1"),
        ("for a word", "wait; set a 1"),
        ("for a part that works", "do (look mine; set a 1); set a 1"),
    ] {
        for (restored, killed) in [(false, false), (true, false), (false, true), (true, true)] {
            let mut desk = Desk::new();
            let mut window = desk.window();
            let mut client = desk.agent(1, Level::Free);
            desk.does(|cx| {
                cx.model[Probe].set("lost.c", "npm");
                cx.model[Probe].set("a", "0");
            });
            if waits == "for a place" {
                (0..4).for_each(|n| _ = desk.runs(&mut window, &format!("look other {n}")));
            }
            let id = desk.runs(&mut client, script);
            let first = desk.answer(&mut client);
            assert!(matches!(first, Pending | Asks(..)), "{waits}: {first:?}");
            let call = desk.heard(&mut window).into_iter().find_map(|it| if let Called(call) = it { Some(call) } else { None });
            desk.asks(&mut window, less());
            // (what was allowed again before it goes on was never missing, but for a question: that is gone)
            if restored {
                desk.asks(&mut window, choose(Some(project(1)), PolicyChange::Control(PolicyControl { role: TAB, control: Control::Workspace })));
            }
            assert_eq!(desk.heard(&mut window), vec![Done; 1 + usize::from(restored)]);
            let asks = waits.starts_with("for a yes");
            let ended = desk.heard(&mut client);
            assert_eq!(ended, if asks { vec![refused()] } else { vec![] }, "{waits}");
            assert_eq!(desk.question(&mut window), None, "{waits}");
            if killed {
                desk.restart(Ends::Killed);
                [&mut window, &mut client].into_iter().for_each(|it| desk.comes_back(it));
                desk.says(&client, &ClientMessage::Command(Request { id, command: a_script(script) }));
                // (what was refused before stays refused)
                let want = if restored && !asks { Pending } else { Refused(ErrorCode::NotPermitted) };
                assert_eq!((desk.answer(&mut client), desk.model()[Probe].row("a")), (want, Some("0")), "{waits}, {restored}");
                continue;
            }
            match waits {
                "for a place" => {
                    assert!(!desk.there.0.borrow().trail.iter().any(|it| it.contains("mine")));
                    desk.works("other 0");
                    let began = desk.there.0.borrow().trail.iter().any(|it| it.contains("mine"));
                    assert_eq!(began, restored, "it only began if it may");
                    if restored {
                        desk.works("mine");
                    }
                }
                "for a worker" | "for a part that works" => desk.works("mine"),
                "for the window" => desk.answers(&window, call.expect("it was asked"), done()),
                "for a word" => desk.does(|cx| cx.end(&String::new(), |_: &Rest<String>| true)),
                _ => {}
            }
            let want = if restored && !asks { finished(Done) } else { refused() };
            if !asks {
                assert_eq!(desk.heard(&mut client), [want], "{waits}, {restored}");
            }
            assert_eq!(desk.model()[Probe].row("a"), Some(if restored && !asks { "1" } else { "0" }), "{waits}");
        }
    }
}

/// From the very next turn on, in both directions, for an agent and for all scripts, and after a restart.
#[test]
fn a_change_holds_from_the_next_turn_on() {
    let mut desk = Desk::new();
    let mut window = desk.window();
    let mut client = desk.agent(1, Level::Free);
    let mut script = desk.program(Token { caller: Caller::Script {}, gets: Gets::Nothing, tab: None, session: None, good: always() });
    let write: Command = serde_json::from_str(r#"{"type":"skill.scope","skill":"tidy","scope":{"all":true}}"#).unwrap();
    for (decision, answer) in [(Decision::Deny, Refused(ErrorCode::NotPermitted)), (Decision::Allow, Pending), (Decision::Deny, Refused(ErrorCode::NotPermitted))] {
        desk.asks(&mut window, choose(None, PolicyChange::Script(PolicyScript { act: Act::Customise, decision })));
        assert_eq!(desk.answer(&mut window), Done);
        desk.asks(&mut script, write.clone());
        assert_eq!(desk.answer(&mut script), answer);
    }
    desk.works("skill");
    assert_eq!(desk.answer(&mut script), finished(Refused(ErrorCode::Interrupted)), "it had begun, and may not go on");
    for (control, answer) in [(Control::OwnWork, Refused(ErrorCode::NotPermitted)), (Control::Workspace, Done), (Control::OwnWork, Refused(ErrorCode::NotPermitted))] {
        desk.asks(&mut window, choose(Some(project(1)), PolicyChange::Control(PolicyControl { role: TAB, control })));
        assert_eq!(desk.answer(&mut window), Done);
        for _ in 0..2 {
            desk.runs(&mut client, "set a 1");
            assert_eq!(desk.answer(&mut client), answer);
            desk.restart(Ends::Killed);
            [&mut window, &mut client].into_iter().for_each(|it| desk.comes_back(it));
        }
    }
}

/// Only this machine's own window chooses. A browser and an agent see the level and what each role has is called, and no
/// more; and where something can't be read, everybody sees that.
#[test]
fn who_sees_what_the_user_chose() {
    let mut desk = Desk::new();
    let (mut window, mut browser, mut machine, mut client) = (desk.window(), desk.browser(), desk.pairs(a_machine()).unwrap(), desk.agent(1, Level::Balanced));
    desk.does(|cx| may(cx, 1, Level::Balanced, Some(Reach::AllLocal)));
    [&mut window, &mut browser, &mut machine, &mut client].into_iter().for_each(|it| desk.watch(it, &[ViewName::Settings]));
    for other in [&mut browser, &mut machine, &mut client] {
        desk.asks(other, choose(None, preset(Level::Free)));
        assert_eq!(desk.answer(other), Refused(ErrorCode::UserOnly));
        desk.asks(other, StandingApprovalAdd { project: project(1), text: Line::new("Merge.").unwrap(), which: OrAll::This(OneRole { role: TAB }) });
        assert_eq!(desk.answer(other), Refused(ErrorCode::UserOnly));
    }
    let free = |role| PolicyChange::Preset(PolicyPreset { preset: Level::Free, role: Some(role) });
    for command in [choose(None, free(AgentRole::Atlas)), choose(None, files(TAB, Decision::Deny)), choose(Some(project(2)), preset(Level::Strict))] {
        desk.asks(&mut window, command);
        assert_eq!(desk.answer(&mut window), Done);
    }
    let at_the_window = window.link;
    let named = |names: [Preset; 3]| AgentRole::ALL.iter().copied().zip(names).collect::<BTreeMap<_, _>>();
    for client in [&mut window, &mut browser, &mut machine, &mut client] {
        assert_eq!(desk.hears(client), []);
        let policy = &client.views.views().settings.as_ref().expect("it is there").policy;
        let here = client.link == at_the_window;
        assert_eq!((policy.level, &policy.names), (Level::Balanced, &named([Preset::Free, Preset::Custom, Preset::Balanced])));
        let within: Vec<_> = policy.within.iter().map(|it| (it.project, it.level, it.names.clone())).collect();
        assert_eq!(within[1], (project(2), Level::Strict, named([Preset::Strict; 3])));
        assert_eq!((policy.set.is_some(), policy.within.iter().all(|it| it.policy.is_some()), policy.unread.len()), (here, here, 0));
        if let Some(set) = &policy.set {
            assert_eq!(set.get().everywhere.roles[&TAB].capabilities[&Capability::Files], Decision::Deny);
        }
    }
    let who = [&window, &browser, &machine].map(|it| desk.caller(it).unwrap());
    assert!(matches!(&who, [Caller::UserHere {}, Caller::UserInBrowser { .. }, Caller::UserElsewhere { .. }]), "{who:?}");
    finds(&mut desk, "policy", &json!(null), &json!(7));
    for ((client, here), who) in [(&mut window, true), (&mut browser, false), (&mut machine, false)].into_iter().zip(who) {
        desk.comes_back(client);
        assert_eq!(desk.caller(client), Some(who.clone()));
        desk.hears(client);
        let policy = &client.views.views().settings.as_ref().unwrap().policy;
        assert_eq!((policy.level, &policy.unread[..], policy.set.is_some()), (Level::Strict, &[Place::Default(Yes)][..], here), "{who:?}");
    }
}

/// A project that follows again has no row, and its agents have what holds everywhere.
#[test]
fn a_project_can_follow_again() {
    let mut desk = Desk::new();
    let mut window = desk.window();
    desk.does(|cx| begins(cx, agent(1), by_user(TAB, 1)).unwrap());
    let before = rights(&desk, 1);
    let follow = || PolicyChange::Follow(PolicyFollow {});
    desk.asks(&mut window, choose(Some(project(1)), preset(Level::Strict)));
    assert_ne!(rights(&desk, 1), before);
    desk.asks(&mut window, choose(Some(project(1)), follow()));
    assert_eq!((rights(&desk, 1), a_row(&desk, "policy", &json!(project(1)))), (before.clone(), None));
    // Also from what can't be read. And not for everywhere, which follows nothing.
    finds(&mut desk, "policy", &json!(project(1)), &json!(7));
    desk.comes_back(&mut window);
    desk.hears(&mut window);
    assert_ne!(rights(&desk, 1), before);
    desk.asks(&mut window, choose(Some(project(1)), follow()));
    desk.asks(&mut window, choose(None, follow()));
    desk.asks(&mut window, choose(Some(project(1)), PolicyChange::Script(PolicyScript { act: Act::Quit, decision: Decision::Allow })));
    assert_eq!(desk.heard(&mut window), [Done, Refused(ErrorCode::BadArguments), Refused(ErrorCode::BadArguments)]);
    assert_eq!((rights(&desk, 1), a_row(&desk, "policy", &json!(project(1)))), (before, None));
}

/// They are told, they last, no number is given twice, and nobody may more by one.
#[test]
fn a_standing_approval_is_told_and_decides_nothing() {
    let mut desk = Desk::new();
    let mut window = desk.window();
    desk.does(|cx| begins(cx, agent(1), by_user(TAB, 1)).unwrap());
    let before = rights(&desk, 1);
    let add = |text: &str, role: Option<AgentRole>| StandingApprovalAdd {
        project: project(1),
        text: Line::new(text).unwrap(),
        which: role.map_or(OrAll::All(Everything { all: Yes }), |role| OrAll::This(OneRole { role })),
    };
    let told = |desk: &Desk, at: u64, role| standing(desk.model(), &project(at), role).map(|it| (it.id.get(), it.text.to_string())).collect::<Vec<_>>();
    desk.asks(&mut window, add("Merge and push.", None));
    desk.asks(&mut window, add("Delete branches.", Some(AgentRole::Atlas)));
    assert_eq!(desk.heard(&mut window), [Done, Done]);
    desk.restart(Ends::Killed);
    desk.comes_back(&mut window);
    let both = vec![(1, "Merge and push.".to_string()), (2, "Delete branches.".to_string())];
    assert_eq!((told(&desk, 1, AgentRole::Atlas), told(&desk, 1, TAB), told(&desk, 2, TAB)), (both.clone(), both[..1].to_vec(), vec![]));
    for (id, answer) in [(2, Done), (2, Refused(ErrorCode::NotFound)), (9, Refused(ErrorCode::NotFound))] {
        desk.asks(&mut window, StandingApprovalRevoke { approval: Count::new(id).unwrap() });
        assert_eq!(desk.answer(&mut window), answer);
    }
    desk.restart(Ends::Killed);
    desk.comes_back(&mut window);
    desk.asks(&mut window, add("Rebase.", None));
    desk.asks(&mut window, add(" ", None));
    assert_eq!(desk.heard(&mut window), [Done, Refused(ErrorCode::BadArguments)]);
    assert_eq!(told(&desk, 1, AgentRole::Atlas), [both[0].clone(), (3, "Rebase.".into())]);
    // One that can't be read isn't told, and its number stays its own.
    finds(&mut desk, "standing_approvals", &json!(7), &json!({ "new": 1 }));
    desk.comes_back(&mut window);
    desk.asks(&mut window, add("Tag.", None));
    assert_eq!(told(&desk, 1, TAB), [both[0].clone(), (3, "Rebase.".into()), (8, "Tag.".into())]);
    assert_eq!(rights(&desk, 1), before);
}

/// What v1 saved holds here, and stays so.
#[test]
fn what_v1_saved_is_taken_over() {
    for file in
        [json!({}), json!({ "permission_level": "free", "confirm": { "control": { "delete": "ask" } } }), json!({ "dial_mods": "strict", "confirm": { "script": { "delete": "auto" } } }), json!(7)]
    {
        let mut desk = Desk::new();
        desk.there.0.borrow_mut().store.clear();
        desk.there.commit(&[matrix::imported(&file)], Lasts::PowerCut).unwrap();
        desk.restart(Ends::Killed);
        assert_eq!(desk.model()[Policy].everywhere(), &matrix::v1::rights::Settings::read(&file).policy(), "{file}");
        assert_eq!(desk.there.0.borrow().notes, Vec::<String>::new());
    }
}

/// What was worked out before doesn't stay when what it follows from moves: whatever is changed by hand here, the next look sees.
#[test]
fn what_doesnt_follow_is_seen() {
    type Breaks<'a> = (&'a str, &'a dyn Fn(&mut Policy));
    let breaks: [Breaks<'_>; 5] = [
        ("what holds isn't what was chosen", &|policy| drop(policy.chosen.insert(None, vec![Choice::Known(preset(Level::Free))]))),
        ("what holds isn't what was chosen", &|policy| drop(policy.set.insert((), Policies::new(Rules::preset(Level::Strict))))),
        ("other rights than those that follow", &|policy| drop(policy.origins.remove(&agent(1)))),
        ("other rights than those that follow", &|policy| drop(policy.rights.remove(&agent(1)))),
        ("a row for nobody", &|policy| {
            policy.origins.change(&agent(1)).unwrap().forgotten = true;
            policy.rights.remove(&agent(1));
        }),
    ];
    for (what, breaks) in breaks {
        let mut desk = Desk::new();
        desk.does(|cx| begins(cx, agent(1), by_user(TAB, 1)).unwrap());
        desk.core.check();
        let seen = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| desk.does(|cx| breaks(&mut cx.model[Policy])))).expect_err(what);
        let seen = seen.downcast_ref::<String>().map(String::as_str).or(seen.downcast_ref::<&str>().copied()).unwrap();
        assert!(seen.contains(what), "{what}: {seen}");
        // (it would look once more)
        std::mem::forget(desk);
    }
}

/// What the user chooses for agents isn't lost in a power cut.
#[test]
fn a_choice_is_on_the_drive_before_it_is_answered() {
    let mut desk = Desk::new();
    let on_drive = |desk: &Desk| desk.there.0.borrow().on_drive == desk.there.0.borrow().store;
    let mut window = desk.window();
    desk.asks(&mut window, choose(None, preset(Level::Strict)));
    assert!(desk.answer(&mut window) == Heard::Done && on_drive(&desk));
}

/// What holds at a place now, and in a project also once the user chose each preset for everywhere: so it shows what the project chose itself.
fn sooner_or_later(set: &Policies, place: Option<&ProjectId>) -> Vec<Rules> {
    let later = Level::ALL.iter().filter(|_| place.is_some()).map(|level| {
        let mut set = set.clone();
        set.change(None, preset(*level)).unwrap();
        set.within(place)
    });
    [set.within(place)].into_iter().chain(later).collect()
}
/// Whoever hears of a choice is told what held before, and the one choice that brings it back, if one does: chosen, it does, also for whatever
/// is chosen for everywhere later.
#[test]
fn a_choice_says_how_what_held_before_comes_back() {
    let act = |decision| PolicyChange::Act(PolicyAct { role: TAB, act: Act::Delete, decision });
    let one = |preset| PolicyChange::Preset(PolicyPreset { preset, role: Some(TAB) });
    let follow = || PolicyChange::Follow(PolicyFollow {});
    let everything = [
        vec![preset(Level::Strict), preset(Level::Balanced), preset(Level::Free)],
        vec![one(Level::Strict), one(Level::Free), act(Decision::Deny), act(Decision::Allow), files(TAB, Decision::Deny)],
        vec![PolicyChange::Control(PolicyControl { role: TAB, control: Control::Deckhand }), PolicyChange::Reach(PolicyReach { role: TAB, reach: Reach::AllLocal })],
        vec![PolicyChange::Script(PolicyScript { act: Act::Delete, decision: Decision::Deny }), follow()],
    ]
    .concat();
    let mut seen = [0; 3];
    for place in [None, Some(project(1))] {
        // Each choice after each two others, with presets before single-field overrides too.
        for (first, second) in everything.iter().enumerate().flat_map(|(n, first)| everything[n..].iter().map(move |second| (first, second))) {
            let mut policy = Policy::default();
            policy.work_out();
            drop(policy.choose(&place, first.clone()));
            drop(policy.choose(&place, second.clone()));
            for change in &everything {
                let mut now = Policy { chosen: Kept::named("policy"), ..Policy::default() };
                policy.chosen.iter().for_each(|(place, row)| drop(now.chosen.insert(*place, row.clone())));
                now.work_out();
                let before = now.set().clone();
                if now.choose(&place, change.clone()).is_err() {
                    continue;
                }
                let was = sooner_or_later(&before, place.as_ref());
                let (is, back) = (sooner_or_later(now.set(), place.as_ref()), now.back(place.as_ref(), &before));
                seen[match &back {
                    Back::AsItWas => {
                        assert_eq!(is, was, "{first:?}, {second:?}, {change:?}");
                        0
                    }
                    Back::By(by) => {
                        now.choose(&place, by.clone()).unwrap();
                        assert_eq!(sooner_or_later(now.set(), place.as_ref()), was, "{first:?}, {second:?}, {change:?}: {by:?}");
                        1
                    }
                    Back::ByNone => {
                        for by in &everything {
                            let mut set = now.set().clone();
                            let is_back = set.change(place.as_ref(), by.clone()).is_ok() && set.within(place.as_ref()) == was[0] && sooner_or_later(&set, place.as_ref()) == was;
                            assert!(!is_back, "{first:?}, {second:?}, {change:?}: {by:?}");
                        }
                        2
                    }
                }] += 1;
            }
        }
    }
    assert!(seen.iter().all(|times| *times > 50), "{seen:?}");
}
/// What nobody here could read is no more once the user chose anew, and nothing says that a choice would bring it back.
#[test]
fn nothing_brings_back_what_nobody_could_read() {
    for row in unreadable() {
        let mut desk = Desk::new();
        finds(&mut desk, "policy", &json!(null), &row);
        desk.does(|cx| {
            let policy = &mut cx.model[Policy];
            let before = policy.set().clone();
            policy.choose(&None, preset(Level::Free)).unwrap();
            assert_eq!(policy.back(None, &before), Back::ByNone);
        });
    }
}
/// A project chose something for a while. Undone, it follows what holds everywhere again, and doesn't keep what that was at the time. If it has
/// something else of its own, no single choice does that, and none is offered that would only seem to.
#[test]
fn what_a_project_chose_for_a_while_doesnt_stay_with_it() {
    let writes = |decision| PolicyChange::Act(PolicyAct { role: TAB, act: Act::WriteSkill, decision });
    for has_another in [false, true] {
        let mut policy = Policy::default();
        policy.work_out();
        if has_another {
            policy.choose(&Some(project(1)), files(TAB, Decision::Ask)).unwrap();
        }
        let before = policy.set().clone();
        policy.choose(&Some(project(1)), writes(Decision::Deny)).unwrap();
        let back = policy.back(Some(&project(1)), &before);
        assert_eq!(back, if has_another { Back::ByNone } else { Back::By(PolicyChange::Follow(PolicyFollow {})) });
        let Back::By(by) = back else { continue };
        policy.choose(&Some(project(1)), by).unwrap();
        policy.choose(&None, writes(Decision::Deny)).unwrap();
        assert_eq!(policy.set().within(Some(&project(1))).roles[&TAB].acts[&Act::WriteSkill], Decision::Deny);
    }
}
/// A project had chosen one thing of its own, whichever, and follows again. That one choice brings it back, also if just the same held
/// everywhere at the time.
#[test]
fn the_one_thing_that_a_project_had_chosen_comes_back() {
    for only in [
        PolicyChange::Act(PolicyAct { role: TAB, act: Act::Delete, decision: Decision::Deny }),
        PolicyChange::Act(PolicyAct { role: TAB, act: Act::WriteSkill, decision: Decision::Allow }),
        files(TAB, Decision::Ask),
        PolicyChange::Control(PolicyControl { role: TAB, control: Control::Deckhand }),
        PolicyChange::Reach(PolicyReach { role: TAB, reach: Reach::OwnSession }),
        PolicyChange::Preset(PolicyPreset { preset: Level::Free, role: Some(AgentRole::Job) }),
        preset(Level::Strict),
    ] {
        let mut policy = Policy::default();
        policy.work_out();
        policy.choose(&Some(project(1)), only.clone()).unwrap();
        let before = policy.set().clone();
        policy.choose(&Some(project(1)), PolicyChange::Follow(PolicyFollow {})).unwrap();
        assert_eq!(policy.back(Some(&project(1)), &before), Back::By(only));
    }
}
