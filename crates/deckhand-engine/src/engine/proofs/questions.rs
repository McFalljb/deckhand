//! What the user is asked before a command is done, and what their answer is to.

use super::*;

#[test]
fn the_user_is_asked_before_something_is_lost() {
    let mut desk = Desk::new();
    let mut window = desk.window();
    let mut agent = desk.agent(1, Level::Free);
    desk.runs(&mut window, "set lost npm; set title site");
    desk.hears(&mut window);
    let id = desk.runs(&mut agent, "set a 1");
    let Asks(ask, words, None) = desk.answer(&mut agent) else { panic!("an agent gets no token") };
    assert_eq!((words.as_str(), row(&desk, "a")), ("Do it? site would be lost.", None));
    assert_eq!(outcome(&mut desk, &mut agent, id), "running");

    // What it is called moves on while they read, and it is the same thing.
    desk.does(|cx| cx.model[Probe].set("title", "site *"));
    desk.hears(&mut window);
    let shown = &window.views.views().confirmations.as_ref().unwrap().0[&ask];
    let deckhand_protocol::view::Asked::Confirm(asked) = &shown.asked else { panic!("{shown:?}") };
    let token = asked.token.clone().expect("the user may answer");
    desk.asks(&mut agent, ConfirmAccept { ask, token: token.clone() });
    assert_eq!(desk.answer(&mut agent), Refused(ErrorCode::UserOnly), "not even with the token");
    desk.asks(&mut window, ConfirmAccept { ask, token: token.clone() });
    assert_eq!((desk.answer(&mut window), desk.answer(&mut agent)), (Done, finished(Done)));
    assert_eq!((row(&desk, "a").as_deref(), outcome(&mut desk, &mut agent, id)), (Some("1"), "done"));
    assert!(window.views.views().confirmations.as_ref().unwrap().0.is_empty());
    desk.asks(&mut window, ConfirmAccept { ask, token });
    assert_eq!(desk.answer(&mut window), Refused(ErrorCode::AlreadyAnswered));
}

/// From the browser as well, and also when it was about a part. Whoever sends it again hears the same, and the user isn't
/// asked twice.
#[test]
fn a_no_is_recorded() {
    let mut desk = Desk::new();
    let mut agent = desk.agent(1, Level::Free);
    for (script, here) in [("set a 1", true), ("of whole; do (set a 1)", false)] {
        let mut user = if here { desk.window() } else { desk.browser() };
        desk.does(|cx| cx.model[Probe].set("lost", "npm"));
        let id = desk.runs(&mut agent, script);
        let ask = *desk.core.model.engine.asks.iter().next().unwrap().0;
        desk.asks(&mut user, ConfirmCancel { ask });
        desk.asks(&mut user, ConfirmCancel { ask });
        assert_eq!(desk.heard(&mut user), [Done, Refused(ErrorCode::AlreadyAnswered)]);
        desk.restart(Ends::Killed);
        desk.does(|cx| cx.model[Probe].unset("lost"));
        desk.comes_back(&mut agent);
        assert_eq!(outcome(&mut desk, &mut agent, id), "refused", "{script}");
        desk.says(&agent, &ClientMessage::Command(Request { id, command: a_script(script) }));
        assert_eq!((desk.answer(&mut agent), row(&desk, "a")), (Refused(ErrorCode::Declined), None));
    }
}

#[test]
fn a_yes_is_to_what_was_shown() {
    let mut desk = Desk::new();
    let mut window = desk.window();
    desk.runs(&mut window, "set lost npm");
    desk.hears(&mut window);
    desk.runs(&mut window, "set a 1");
    let asks = desk.answer(&mut window);
    desk.does(|cx| cx.model[Probe].set("lost", "make"));
    accept(&mut desk, &mut window, asks);
    // it is asked again, about what it is now
    assert_eq!((desk.answer(&mut window), row(&desk, "a")), (Done, None));
    let again = desk.core.model.engine.asks.iter().map(|(ask, it)| (*ask, it.seen.lost.clone())).collect::<Vec<_>>();
    assert_eq!(again.len(), 1);
    assert_eq!(again[0].1, ["\"make\""]);

    // After a wait there is nobody to ask, so what isn't as it was agreed to is refused.
    desk.asks(&mut window, ConfirmCancel { ask: again[0].0 });
    assert_eq!(desk.heard(&mut window), [Done, finished(Refused(ErrorCode::Declined))]);
    desk.runs(&mut window, "look x; set a 1");
    let asks = desk.answer(&mut window);
    accept(&mut desk, &mut window, asks);
    desk.hears(&mut window);
    desk.does(|cx| cx.model[Probe].set("lost", "cargo"));
    desk.works("x");
    assert_eq!((desk.answer(&mut window), row(&desk, "a")), (finished(Refused(ErrorCode::Stale)), None));
}

/// The thing itself, and not only what would be lost with it.
#[test]
fn a_yes_is_to_the_very_thing() {
    let mut desk = Desk::new();
    let mut window = desk.window();
    desk.does(|cx| cx.model[Probe].set("lost", "npm"));
    desk.runs(&mut window, "set a 1");
    let asks = desk.answer(&mut window);
    desk.does(|cx| cx.model[Probe].set("far", "1"));
    accept(&mut desk, &mut window, asks);
    assert_eq!((desk.answer(&mut window), row(&desk, "a"), desk.core.model.engine.asks.len()), (Done, None, 1), "it is asked again");
}

/// Behind a name can be something else by then, just as far away and of the same kind. Nobody agreed to that one, whether it hasn't begun
/// yet or waits for something.
#[test]
fn a_yes_is_to_what_was_behind_the_name() {
    let mut desk = Desk::new();
    let mut window = desk.window();
    let is = |desk: &mut Desk, it: &str| desk.does(|cx| cx.model[Probe].set("is", it));
    desk.does(|cx| cx.model[Probe].set("lost", "npm"));
    for (script, wanted) in [("set a 1", None), ("look x; set a 1", Some(ErrorCode::Stale))] {
        is(&mut desk, "agt_1");
        desk.runs(&mut window, script);
        let asks = desk.answer(&mut window);
        assert!(matches!(&asks, Asks(_, words, _) if words == "Do it to agt_1? npm would be lost."), "{asks:?}");
        if let Some(code) = wanted {
            accept(&mut desk, &mut window, asks);
            desk.hears(&mut window);
            is(&mut desk, "agt_2");
            desk.works("x");
            assert_eq!(desk.answer(&mut window), finished(Refused(code)));
        } else {
            is(&mut desk, "agt_2");
            accept(&mut desk, &mut window, asks);
            assert_eq!(desk.answer(&mut window), Done);
            let again: Vec<_> = desk.core.model.engine.asks.iter().map(|(ask, it)| (*ask, it.words.told().to_string())).collect();
            let [(ask, words)] = &again[..] else { panic!("{again:?}") };
            assert_eq!(words, "Do it to agt_2? npm would be lost.");
            desk.asks(&mut window, ConfirmCancel { ask: *ask });
            desk.hears(&mut window);
        }
        assert_eq!(row(&desk, "a"), None, "{script}");
    }
}

#[test]
fn who_asks_the_same_again_is_asked_about_once() {
    let mut desk = Desk::new();
    let mut window = desk.window();
    let (mut agent, mut other) = (desk.agent(1, Level::Free), desk.agent(2, Level::Free));
    desk.does(|cx| cx.model[Probe].set("lost", "npm"));
    let shown = |window: &Someone| window.views.views().confirmations.as_ref().unwrap().0.values().cloned().collect::<Vec<_>>();
    let first = desk.runs(&mut agent, "bell x");
    let Asks(ask, ..) = desk.answer(&mut agent) else { panic!() };
    desk.hears(&mut window);
    let before = shown(&window);
    let second = desk.runs(&mut agent, "bell x");
    let said = desk.heard(&mut agent);
    assert!(matches!(&said[..], [Asks(same, ..), Finished(how)] | [Finished(how), Asks(same, ..)] if *same == ask && **how == Refused(ErrorCode::Cancelled)), "{said:?}");
    desk.hears(&mut window);
    assert_eq!(shown(&window), before, "id, place and token are the same");
    // Something else, and somebody else, is another question.
    desk.runs(&mut agent, "bell y");
    desk.runs(&mut other, "bell x");
    desk.hears(&mut window);
    assert_eq!((desk.core.model.engine.asks.len(), shown(&window).len()), (3, 3));
    let deckhand_protocol::view::Asked::Confirm(asked) = &before[0].asked else { panic!() };
    desk.asks(&mut window, ConfirmAccept { ask, token: asked.token.clone().unwrap() });
    desk.hears(&mut window);
    assert_eq!((unread(&window), [first, second].map(|id| outcome(&mut desk, &mut agent, id))), (1, ["refused", "done"]));
}

#[test]
fn a_question_goes_with_its_thing_and_with_the_rights_of_whoever_asked() {
    let mut desk = Desk::new();
    let mut window = desk.window();
    let mut agent = desk.agent(1, Level::Free);
    desk.does(|cx| ["lost", "lost.b", "lost.c"].iter().for_each(|it| cx.model[Probe].set(it, "npm")));
    desk.runs(&mut window, "set a 1");
    desk.runs(&mut window, "of b; set a 1");
    desk.runs(&mut agent, "of c; set a 1");
    desk.runs(&mut agent, "of d; do (of c; set a 2)");
    [&window, &agent].into_iter().for_each(|client| desk.has(client));
    let left = |desk: &mut Desk, window: &mut Someone| {
        desk.hears(window);
        (desk.core.model.engine.asks.len(), window.views.views().confirmations.as_ref().unwrap().0.len())
    };
    assert_eq!(left(&mut desk, &mut window), (4, 4));
    desk.hears(&mut agent);
    desk.does(|cx| ["gone.b", "gone.d"].iter().for_each(|it| cx.model[Probe].set(it, "1")));
    assert_eq!(left(&mut desk, &mut window), (2, 2), "one is gone, and one is a part of what is");
    assert_eq!(desk.answer(&mut agent), finished(Refused(ErrorCode::NotFound)));
    desk.does(|cx| tokens::revoke(cx, |caller| matches!(caller, Caller::Agent { .. })));
    assert_eq!((left(&mut desk, &mut window), row(&desk, "a")), ((1, 1), None));
}

#[test]
fn who_may_what_is_asked_again_after_every_wait() {
    let mut desk = Desk::new();
    let mut window = desk.window();
    let mut agent = desk.agent(1, Level::Balanced);
    for gone in ["far", "gone"] {
        desk.runs(&mut agent, "look x; set a 1");
        assert_eq!(desk.answer(&mut agent), Pending);
        desk.runs(&mut window, &format!("set {gone} 1"));
        desk.works("x");
        let Finished(how) = desk.answer(&mut agent) else { panic!() };
        assert_eq!((*how, row(&desk, "a")), (Refused(if gone == "far" { ErrorCode::OutOfReach } else { ErrorCode::NotFound }), None));
        desk.does(|cx| cx.model[Probe].unset(gone));
    }
}

#[test]
fn whoever_asked_can_take_it_back() {
    let mut desk = Desk::new();
    let (mut agent, mut other) = (desk.agent(1, Level::Free), desk.agent(2, Level::Free));
    desk.does(|cx| cx.model[Probe].set("lost", "npm"));
    let id = desk.runs(&mut agent, "set a 1");
    let Asks(ask, ..) = desk.answer(&mut agent) else { panic!() };
    desk.asks(&mut other, ConfirmCancel { ask });
    assert_eq!(desk.answer(&mut other), Refused(ErrorCode::UserOnly));
    desk.asks(&mut other, RequestCancel { request: id });
    assert_eq!(desk.answer(&mut other), Refused(ErrorCode::NotFound), "it isn't told that there is one");
    assert_eq!(outcome(&mut desk, &mut other, id), "unknown");
    desk.asks(&mut agent, RequestCancel { request: id });
    assert_eq!(desk.heard(&mut agent), [Done, finished(Refused(ErrorCode::Cancelled))]);
    desk.does(|cx| cx.model[Probe].unset("lost"));

    // What has begun is told to stop, and says how far it was.
    let id = desk.runs(&mut agent, "act x; set a 1");
    desk.asks(&mut agent, RequestCancel { request: id });
    assert_eq!(desk.heard(&mut agent), [Pending, Done]);
    desk.works("x");
    assert_eq!((desk.answer(&mut agent), row(&desk, "a")), (finished(Refused(ErrorCode::Interrupted)), None));
}

/// One of each kind there is, each named by the one before. So a new kind doesn't build until it has its place here, and is
/// tried below.
fn kinds() -> impl Iterator<Item = Caller> {
    let after = |caller: &Caller| {
        Some(match caller {
            Caller::UserHere {} => Caller::UserInBrowser { device: "dev_1".parse().unwrap() },
            Caller::UserInBrowser { .. } => Caller::UserElsewhere { machine: MachineId([7; 8]) },
            Caller::UserElsewhere { .. } => an_agent(),
            Caller::Agent { .. } => Caller::Sandboxed { sandbox: "box_1".parse().unwrap(), session: "ses_1".parse().unwrap() },
            Caller::Sandboxed { .. } => Caller::Script {},
            Caller::Script {} => Caller::Plugin { plugin: "notes".parse().unwrap() },
            Caller::Plugin { .. } => Caller::App { tab: "tab_1".parse().unwrap() },
            Caller::App { .. } => Caller::TabHost { tab: "tab_1".parse().unwrap() },
            Caller::TabHost { .. } => Caller::Core {},
            Caller::Core {} => return None,
        })
    };
    std::iter::successors(Some(Caller::UserHere {}), after)
}
/// Whoever is told that they may say no can, and nobody else, whichever kind asked and whichever reads it. The gate says the
/// second, and doesn't look at what was told.
#[test]
fn whoever_is_told_that_they_may_decline_gets_past_the_gate() {
    let mut desk = Desk::new();
    desk.does(|cx| cx.model[Probe].set("lost", "x"));
    desk.does(|cx| probe::may(cx, 1, Level::Free, None));
    let mut runs = BTreeMap::new();
    for (run, caller) in (1..).zip(kinds()) {
        let gets = match &caller {
            Caller::Plugin { .. } => tokens::Gets::Plugin { package: Sha256([5; 32]), may: deckhand_protocol::plugin::PluginCapability::ALL.into() },
            _ => tokens::Gets::Nothing,
        };
        desk.does(|cx| _ = tokens::give(cx, Token { caller: caller.clone(), gets, tab: None, session: None, good: always() }));
        desk.core.clients.0.insert(run, Client::from_before(caller.clone(), StoreEpoch(1), Moment(u64::MAX)));
        runs.insert(run, caller);
    }
    let mut seq = 0;
    let mut sends = |desk: &mut Desk, run: u64, command: Command| {
        seq += 1;
        let id = RequestId { epoch: desk.model().engine.epoch(), client: run, seq: seq.into() };
        let asked = requests::Asked::new(desk.model(), id, runs[&run].clone(), None, command, UnitNo::default());
        desk.core.command(asked).unwrap();
        desk.core.go_on_with_all().unwrap();
        desk.core.check();
    };
    let asks = |desk: &Desk| desk.model().engine.asks.iter().next().map(|(ask, question)| (*ask, question.clone()));
    let (mut askers, mut each) = (vec![], [0; 2]);
    for asker in 1..=runs.len() as u64 {
        for reader in 1..=runs.len() as u64 {
            sends(&mut desk, asker, a_script("set a 1"));
            let Some((ask, question)) = asks(&desk) else { continue };
            askers.push(asker);
            let told = question.told(&See { model: desk.model(), who: &runs[&reader], client: None }).may_cancel;
            sends(&mut desk, reader, ConfirmCancel { ask }.into());
            assert_eq!(asks(&desk).is_none(), told, "asked by {:?}, for {:?}", runs[&asker], runs[&reader]);
            assert!(told || reader != asker, "{:?} may drop what it asked itself", runs[&asker]);
            each[usize::from(told)] += 1;
            if !told {
                desk.does(|cx| cx.turn_down(ask, full()));
            }
        }
    }
    askers.dedup();
    let askers: Vec<_> = askers.iter().map(|run| &runs[run]).collect();
    assert!(
        matches!(askers[..], [Caller::UserHere {}, Caller::UserInBrowser { .. }, Caller::UserElsewhere { .. }, Caller::Agent { .. }, Caller::Script {}, Caller::Plugin { .. }, Caller::Core {}]),
        "{askers:?}"
    );
    assert!(each.iter().all(|times| *times > 10), "{each:?}");
}

/// Prove first (a): each of Allow, Granted, Ask, Deny across agent, script, browser, and window gives a proposal
/// in the exact one case (agent + Ask on a library item other than `skill.verify`).
#[test]
fn only_an_agents_ask_about_a_library_item_becomes_a_proposal() {
    use crate::{
        engine::{
            Handle, Outcome, Step, Warning,
            command::commands,
            on,
            testing::{Cast, cast, setup},
        },
        model::{Domain, rows::state},
    };
    use deckhand_protocol::{
        authority::{Is, Target},
        command::library::{CheckState, SkillOp, SkillReply, SkillStatus, SkillVerify, SkillVerifyReply, SkillWrite},
        id::{AgentId, ProjectId},
        policy::{Act, Control, Decision, Policies, Policy, PolicyAct, PolicyChange, PolicyControl, PolicyScript},
        text::Sha256,
        which::OrAll,
    };

    state! {
        pub struct GateProbe {
            did: Live<(), String>,
        }
    }
    #[allow(dead_code)]
    pub enum News {}
    impl Domain for GateProbe {
        commands! { SkillWrite SkillVerify }
    }
    #[derive(Debug, Clone, PartialEq)]
    struct AfterLook(&'static str);
    impl Step for AfterLook {
        type Came = String;
        type Reply = SkillReply;
        fn go_on(self, cx: &mut crate::engine::Cx<'_>, came: Result<String, Refusal>) -> Outcome<SkillReply> {
            came?;
            cx.model[GateProbe].did.insert((), self.0.into());
            Ok(SkillReply { skill: "tidy".parse().unwrap(), version: 1, status: SkillStatus::Active, change: None, proposal: None }.into())
        }
    }
    impl Handle<GateProbe> for SkillWrite {
        fn about(&self, cx: &crate::engine::Cx<'_>) -> Result<Target, Refusal> {
            Ok(Target::new(Reach::OwnSession, Is::LibraryItem { granted: cx.model[Probe].row("grant").is_some() }))
        }
        fn warns(&self, cx: &crate::engine::Cx<'_>) -> Option<Warning> {
            let lost = cx.model[Probe].row("lost")?;
            Some(Warning::new(&lost, format!("{lost} would be lost.")))
        }
        fn propose(self, cx: &mut crate::engine::Cx<'_>) -> Outcome<SkillReply> {
            if let Some(job) = cx.model[Probe].row("propose_look").map(String::from) {
                return cx.wait(on::work(probe::Looks(job)), AfterLook("proposed"));
            }
            cx.model[GateProbe].did.insert((), "proposed".into());
            Ok(SkillReply { skill: self.skill, version: 1, status: SkillStatus::Active, change: None, proposal: None }.into())
        }
        fn run(self, cx: &mut crate::engine::Cx<'_>) -> Outcome<SkillReply> {
            if let Some(job) = cx.model[Probe].row("run_look").map(String::from) {
                return cx.wait(on::work(probe::Looks(job)), AfterLook("ran"));
            }
            cx.model[GateProbe].did.insert((), "ran".into());
            Ok(SkillReply { skill: self.skill, version: 1, status: SkillStatus::Active, change: None, proposal: None }.into())
        }
    }
    // `SkillVerify` intentionally omits `propose` — proves compile-time exemption and that default never runs.
    impl Handle<GateProbe> for SkillVerify {
        fn about(&self, cx: &crate::engine::Cx<'_>) -> Result<Target, Refusal> {
            Ok(Target::new(Reach::OwnSession, Is::LibraryItem { granted: cx.model[Probe].row("grant").is_some() }))
        }
        fn run(self, cx: &mut crate::engine::Cx<'_>) -> Outcome<SkillVerifyReply> {
            cx.model[GateProbe].did.insert((), "ran".into());
            Ok(SkillVerifyReply { problems: vec![], checks: vec![], digest: Sha256([0; 32]), state: CheckState::Passed, found: None, missing: None, last: None }.into())
        }
    }
    static CAST: Cast = cast!(GateProbe);
    let did = |desk: &Desk| desk.model()[GateProbe].did.get(&()).cloned();

    let write: Command =
        SkillWrite { skill: "tidy".parse().unwrap(), op: SkillOp::Add, description: None, body: None, version: None, hash: None, scope: Some(OrAll::ALL), locked: None, evidence: None, why: None }
            .into();
    let scope_here_only: Command = serde_json::from_str(r#"{"type":"skill.scope","skill":"tidy","scope":{"all":true}}"#).unwrap();

    #[derive(Clone, Copy, Debug)]
    enum Gate {
        Allow,
        Granted,
        Ask,
        Deny,
    }
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Who {
        Agent,
        Script,
        Browser,
        Window,
    }
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum GateOutcome {
        Ran,
        Proposed,
        Asked,
        Refused,
    }

    let mut proposals = 0;
    for who in [Who::Agent, Who::Script, Who::Browser, Who::Window] {
        for gate in [Gate::Allow, Gate::Granted, Gate::Ask, Gate::Deny] {
            let mut desk = Desk::of(setup(), &CAST);
            let mut window = desk.window();
            if matches!(gate, Gate::Granted) {
                desk.does(|cx| cx.model[Probe].set("grant", "1"));
            }
            let (mut caller, command) = match who {
                Who::Agent => {
                    let level = match gate {
                        Gate::Allow => Level::Free,
                        Gate::Granted | Gate::Ask => Level::Balanced,
                        Gate::Deny => Level::Strict,
                    };
                    let extra = match gate {
                        Gate::Allow => vec![],
                        Gate::Granted | Gate::Ask => vec![PolicyChange::Act(PolicyAct { role: deckhand_protocol::caller::AgentRole::TabAgent, act: Act::WriteSkill, decision: Decision::Ask })],
                        Gate::Deny => vec![PolicyChange::Act(PolicyAct { role: deckhand_protocol::caller::AgentRole::TabAgent, act: Act::WriteSkill, decision: Decision::Deny })],
                    };
                    let agent = desk.agent(1, level);
                    if !extra.is_empty() {
                        desk.does(|cx| probe::is_on(cx, AgentId::here(1), ProjectId::here(1), level, [probe::bounds(None), extra].concat()));
                    }
                    (agent, write.clone())
                }
                Who::Script => {
                    let decision = match gate {
                        Gate::Allow => Decision::Allow,
                        Gate::Granted | Gate::Ask => Decision::Ask,
                        Gate::Deny => Decision::Deny,
                    };
                    let mut policies = Policies::new(Policy::preset(Level::Balanced));
                    let _ = policies.change(None, PolicyChange::Script(PolicyScript { act: Act::WriteSkill, decision }));
                    let policy = policies.within(None);
                    desk.does(|cx| cx.model[Probe].policy(policy));
                    (desk.program(testing::for_script()), write.clone())
                }
                Who::Browser => {
                    let mut cmd = write.clone();
                    match gate {
                        Gate::Allow | Gate::Granted => {}
                        Gate::Ask => desk.does(|cx| cx.model[Probe].set("lost", "local edits")),
                        Gate::Deny => cmd = scope_here_only.clone(),
                    }
                    (desk.browser(), cmd)
                }
                Who::Window => {
                    let mut cmd = write.clone();
                    match gate {
                        Gate::Allow | Gate::Granted => {}
                        Gate::Ask => desk.does(|cx| cx.model[Probe].set("lost", "local edits")),
                        Gate::Deny => {
                            desk.does(|cx| cx.model[Probe].set("paired", "1"));
                            cmd = scope_here_only.clone();
                        }
                    }
                    (window.clone(), cmd)
                }
            };
            desk.asks(&mut caller, command);
            let ans = desk.answer(&mut caller);
            let has_ask = !desk.model().engine.asks.is_empty();
            let got = match (did(&desk).as_deref(), has_ask, ans) {
                (Some("ran"), false, Done) => GateOutcome::Ran,
                (Some("proposed"), false, Done) => GateOutcome::Proposed,
                (None, true, Asks(..)) => GateOutcome::Asked,
                (None, false, Refused(_)) => GateOutcome::Refused,
                other => panic!("unexpected for {who:?}/{gate:?}: {other:?}"),
            };
            let want = match (who, gate) {
                (Who::Agent, Gate::Ask) => GateOutcome::Proposed,
                (Who::Agent, Gate::Allow | Gate::Granted) => GateOutcome::Ran,
                (Who::Script, Gate::Allow) => GateOutcome::Ran,
                (Who::Script, Gate::Ask | Gate::Granted) => GateOutcome::Asked,
                (Who::Browser | Who::Window, Gate::Allow | Gate::Granted) => GateOutcome::Ran,
                (Who::Browser | Who::Window, Gate::Ask) => GateOutcome::Asked,
                (_, Gate::Deny) => GateOutcome::Refused,
            };
            assert_eq!(got, want, "{who:?} under {gate:?}");
            if got == GateOutcome::Proposed {
                proposals += 1;
            }
            let _ = &mut window;
        }
    }
    assert_eq!(proposals, 1, "proposal must occur in the exact one case (agent + Ask)");

    // `skill.verify` is about a LibraryItem, yet stays a question (never proposes).
    {
        let mut desk = Desk::of(setup(), &CAST);
        let mut window = desk.window();
        let mut agent = desk.agent(1, Level::Balanced);
        desk.does(|cx| {
            probe::is_on(
                cx,
                AgentId::here(1),
                ProjectId::here(1),
                Level::Balanced,
                vec![PolicyChange::Control(PolicyControl { role: deckhand_protocol::caller::AgentRole::TabAgent, control: Control::Deckhand })],
            )
        });
        let verify: Command = SkillVerify { skill: "tidy".parse().unwrap(), project: None, run: None, checks: None }.into();
        desk.asks(&mut agent, verify);
        let ans = desk.answer(&mut agent);
        assert!(matches!(ans, Asks(..)), "skill.verify must stay a question: {ans:?}");
        assert_eq!(did(&desk), None);
        let (ask, _, token) = desk.question(&mut window).expect("question shown to user");
        desk.asks(&mut window, ConfirmAccept { ask, token });
        assert_eq!((desk.answer(&mut window), desk.answer(&mut agent)), (Done, finished(Done)));
        assert_eq!(did(&desk).as_deref(), Some("ran"));
    }

    // Warning + Ask for an agent on a proposing LibraryItem becomes a proposal directly (nobody is asked twice).
    {
        let mut desk = Desk::of(setup(), &CAST);
        let mut agent = desk.agent(1, Level::Balanced);
        desk.does(|cx| {
            probe::is_on(
                cx,
                AgentId::here(1),
                ProjectId::here(1),
                Level::Balanced,
                [probe::bounds(None), vec![PolicyChange::Act(PolicyAct { role: deckhand_protocol::caller::AgentRole::TabAgent, act: Act::WriteSkill, decision: Decision::Ask })]].concat(),
            );
            cx.model[Probe].set("lost", "local edits");
        });
        desk.asks(&mut agent, write.clone());
        assert_eq!(desk.answer(&mut agent), Done);
        assert!(desk.model().engine.asks.is_empty(), "nobody is asked twice");
        assert_eq!(did(&desk).as_deref(), Some("proposed"));
    }

    // Async `propose` waits on a worker and succeeds while Ask holds, refuses if tightened to Deny;
    // conversely, an async `run` refuses with Stale if policy tightens from Allow to Ask mid-flight.
    {
        let ask_skill = || [probe::bounds(None), vec![PolicyChange::Act(PolicyAct { role: deckhand_protocol::caller::AgentRole::TabAgent, act: Act::WriteSkill, decision: Decision::Ask })]].concat();
        let mut desk = Desk::of(setup(), &CAST);
        let mut agent = desk.agent(1, Level::Balanced);
        desk.does(|cx| {
            probe::is_on(cx, AgentId::here(1), ProjectId::here(1), Level::Balanced, ask_skill());
            cx.model[Probe].set("propose_look", "p");
        });
        desk.asks(&mut agent, write.clone());
        assert_eq!(desk.answer(&mut agent), Pending);
        desk.works("p");
        assert_eq!(desk.answer(&mut agent), finished(Done));
        assert_eq!(did(&desk).as_deref(), Some("proposed"));

        // Tightened to Deny mid-propose -> refused.
        desk.does(|cx| _ = cx.model[GateProbe].did.remove(&()));
        desk.asks(&mut agent, write.clone());
        assert_eq!(desk.answer(&mut agent), Pending);
        desk.does(|cx| {
            probe::is_on(
                cx,
                AgentId::here(1),
                ProjectId::here(1),
                Level::Strict,
                vec![PolicyChange::Act(PolicyAct { role: deckhand_protocol::caller::AgentRole::TabAgent, act: Act::WriteSkill, decision: Decision::Deny })],
            )
        });
        desk.works("p");
        assert!(matches!(desk.answer(&mut agent), Finished(ref how) if matches!(**how, Refused(_))));
        assert_eq!(did(&desk), None);

        // Normal `run` tightened from Allow to Ask mid-flight -> Stale (never silently proposes or finishes).
        desk.does(|cx| {
            probe::is_on(cx, AgentId::here(1), ProjectId::here(1), Level::Free, probe::bounds(None));
            cx.model[Probe].set("run_look", "r");
        });
        desk.asks(&mut agent, write);
        assert_eq!(desk.answer(&mut agent), Pending);
        desk.does(|cx| probe::is_on(cx, AgentId::here(1), ProjectId::here(1), Level::Balanced, ask_skill()));
        desk.works("r");
        assert_eq!(desk.answer(&mut agent), finished(Refused(ErrorCode::Stale)));
        assert_eq!(did(&desk), None);
    }

    // Visiting remote agent (`agent.machine.is_some()`) with `WriteSkill: Ask` must NEVER route into local `May::Propose`.
    {
        let mut desk = Desk::of(setup(), &CAST);
        let mut window = desk.window();
        let visiting_id: AgentId = "agt_1@0707070707070707".parse().unwrap();
        let token = Token { caller: Caller::Agent { agent: visiting_id, role: deckhand_protocol::caller::AgentRole::TabAgent }, gets: tokens::Gets::Nothing, tab: None, session: None, good: always() };
        desk.does(|cx| {
            probe::is_on(
                cx,
                visiting_id,
                ProjectId::here(1),
                Level::Balanced,
                [probe::bounds(None), vec![PolicyChange::Act(PolicyAct { role: deckhand_protocol::caller::AgentRole::TabAgent, act: Act::WriteSkill, decision: Decision::Ask })]].concat(),
            );
        });
        let mut visiting = desk.program(token);
        let cmd: Command =
            SkillWrite { skill: "tidy".parse().unwrap(), op: SkillOp::Add, description: None, body: None, version: None, hash: None, scope: Some(OrAll::ALL), locked: None, evidence: None, why: None }
                .into();
        desk.asks(&mut visiting, cmd);
        let ans = desk.answer(&mut visiting);
        assert!(matches!(ans, Asks(..)), "visiting remote agent must stay a question and never route into local Propose: {ans:?}");
        assert_eq!(did(&desk), None, "visiting remote agent must not invoke local propose()");
        assert!(!desk.model().engine.asks.is_empty());
        let _ = &mut window;
    }
}

/// Only the work that looked is repeated. Another identity under the same name asks anew.
#[test]
fn a_question_after_a_look_is_about_what_was_found() {
    let mut desk = Desk::new();
    let mut window = desk.window();
    desk.does(|cx| cx.model[Probe].set("file", "one"));
    desk.runs(&mut window, "look path; confirm file; set moved yes");
    assert_eq!(desk.answer(&mut window), Pending);
    for (before, after) in [("one", "two"), ("two", "two")] {
        desk.works("path");
        assert_eq!(row(&desk, "moved"), None);
        desk.hears(&mut window);
        let questions = &window.views.views().confirmations.as_ref().unwrap().0;
        assert_eq!(questions.len(), 1);
        let (&ask, question) = questions.iter().next().unwrap();
        let deckhand_protocol::view::Asked::Confirm(question) = &question.asked else { panic!() };
        assert!(question.summary.as_str().contains(before));
        let yes = ConfirmAccept { ask, token: question.token.clone().unwrap() };
        desk.does(|cx| cx.model[Probe].set("file", after));
        desk.asks(&mut window, yes);
        assert_eq!(desk.answer(&mut window), Done);
    }
    desk.works("path");
    assert_eq!(desk.answer(&mut window), finished(Done));
    assert_eq!(row(&desk, "moved").as_deref(), Some("yes"));
}
