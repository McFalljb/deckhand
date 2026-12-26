//! Agents that an agent starts for a result. Its promise: *each start runs once at most; each ends once; its starter hears that once; it may never
//! do more than its starter may at that moment; and nobody's runs on for nobody.*

use deckhand_protocol::{
    activity::Outcome,
    agent::NewsItem,
    command::{
        agents::{AgentStatus, AsChild},
        desk::TabClose,
    },
    settings::Setting,
};

use std::collections::BTreeMap;

use deckhand_holder_wire::{launch::Role, message::Code};

use super::*;
use crate::{
    activity::is_there,
    engine::testing::holder::Asked,
    launch::{How, Owner},
    limits::{CHILDREN_MAX, RESULT_WAIT},
    sessions::children,
};

/// Somebody who starts some.
struct Starter {
    who: Someone,
    agent: AgentId,
    tab: TabId,
}
fn family() -> (Hand, Starter) {
    let mut hand = Hand::new();
    let starter = starter(&mut hand);
    (hand, starter)
}
fn starter(hand: &mut Hand) -> Starter {
    starter_in(hand, start(None))
}
/// It has had a turn, and is idle. (So it hears of ends.)
fn starter_in(hand: &mut Hand, first: AgentStart) -> Starter {
    // (the first tab of a session goes only with that)
    let main = hand.starts(first);
    let who = hand.agent(main.session, Level::Free);
    let agent = of(&who);
    hand.turn(agent, true);
    hand.turn(agent, false);
    let tab = crate::sessions::agents::tab_of(hand.desk.model(), agent).unwrap();
    Starter { who, agent, tab }
}
fn of(who: &Someone) -> AgentId {
    if let Caller::Agent { agent, .. } = who.welcome.caller { agent } else { panic!("an agent") }
}
fn line(text: &str) -> Line {
    Line::new(text).unwrap()
}
/// One that writes, if nothing else is said.
fn child() -> AgentStart {
    AgentStart { place: AgentPlace::Child(AsChild {}), prompt: Some(text("Look at the tests")), ..start(None) }
}
fn reads() -> AgentStart {
    AgentStart { profile: Some(line("researcher")), ..child() }
}
fn keyed(start: AgentStart, key: &str) -> AgentStart {
    AgentStart { key: Some(line(key)), ..start }
}
impl Hand {
    /// Its integration has connected, and it is at its turn. (Nobody knows what one without a terminal does before that.)
    fn works(&mut self, agent: AgentId) {
        self.says(agent, json!([{ "fact": "now", "turn": true, "running": [], "dialogs": [] }]));
        assert!(matches!(activity::does(self.desk.model(), agent), Some((ActivityState::Working(_), _))));
    }
    /// Its integration says what it gives, and that its turn is over with that.
    fn gives(&mut self, agent: AgentId, result: &str) {
        self.says(agent, json!([{ "fact": "turn_ended", "how": "finished", "result": result }]));
    }
    /// What this agent is told now. It is told once.
    fn news(&mut self, agent: AgentId) -> Vec<NewsItem> {
        let mut all = vec![];
        self.desk.does(|cx| {
            let news = activity::takes(cx, agent);
            if let Some(last) = news.last() {
                activity::was_shown(cx, agent, last.seq).unwrap();
            }
            all = news.into_iter().map(|it| it.news).collect();
        });
        all
    }
    /// How each of those ended whose end this agent hears now.
    fn ends(&mut self, agent: AgentId) -> Vec<(AgentId, Outcome)> {
        let one = |news| if let NewsItem::Agent(it) = news { (it.agent, it.activity) } else { panic!("{news:?}") };
        let all = self.news(agent).into_iter().map(one);
        // (that one waits for the user is told, too)
        all.filter_map(|(agent, is)| if let ActivityState::Exited(it) = is { Some((agent, it.outcome)) } else { None }).collect()
    }
    /// It gives this, and its program ends by itself.
    fn is_done(&mut self, agent: AgentId, result: &str) {
        self.works(agent);
        self.gives(agent, result);
        self.exits(agent);
    }
    fn runs_still(&self, agent: AgentId) -> bool {
        children::programs(self.desk.model(), agent).next().is_some()
    }
    /// The programs that are being ended do, and nobody waits any more for what they printed.
    fn all_end(&mut self) {
        self.desk.later(Duration::ZERO);
        while self.desk.is_at_work("End(") {
            self.ends_as_told();
        }
        self.desk.later(RESULT_WAIT);
    }
    fn files_are_done(&mut self) {
        for job in ["Lists(", "Writes(", "Removes("] {
            while self.desk.is_at_work(job) {
                self.desk.works(job);
            }
        }
    }
}
fn stopped(outcome: &Outcome) -> Option<(Caller, Option<String>)> {
    if let Outcome::Stopped(it) = outcome { Some((it.by.clone().unwrap(), it.why.as_ref().map(|why| why.as_str().into()))) } else { None }
}

// ---- a start, and what comes of it

#[test]
fn it_works_beside_its_starter_and_its_end_is_told_once() {
    let (mut hand, mut a) = family();
    let session = hand.desk.model().sessions.tab(a.tab).unwrap().session;
    let its = hand.started_by(&mut a.who, child());
    assert_eq!((its.tab, its.session, its.already_running), (None, Some(session), None));
    // It writes where its starter does, and that one is told so.
    assert!(its.warnings.unwrap().iter().any(|it| it.as_str().contains("in the checkout that you work in")));
    let started = |hand: &Hand, agent| harness::started(hand.desk.model(), agent).unwrap().clone();
    assert_eq!((started(&hand, its.agent).folder, started(&hand, its.agent).terminal), (started(&hand, a.agent).folder, false));
    let by = policy::origin(hand.desk.model(), &its.agent).unwrap().by.clone();
    assert!(matches!(by, StartedBy::Agent { agent, place: Reach::OwnSession, beside: false, .. } if agent == a.agent));

    hand.works(its.agent);
    hand.gives(its.agent, "All of them are good.");
    assert_eq!(hand.news(a.agent), [], "it is still ending");
    hand.exits(its.agent);
    let all = hand.news(a.agent);
    let [NewsItem::Agent(news)] = &all[..] else { panic!("{all:?}") };
    assert_eq!((news.agent, news.result.as_ref().unwrap().as_str(), &news.result_file), (its.agent, "All of them are good.", &None));
    assert_eq!(hand.news(a.agent), []);
    // Nobody hears of it again, whichever core there is.
    hand.again(Ends::Killed);
    assert_eq!(hand.news(a.agent), []);
    assert!(is_there(hand.desk.model(), its.agent) && !hand.runs_still(its.agent), "it can go on");
}

#[test]
fn what_cant_be_is_said_before_anything_starts() {
    let (mut hand, mut a) = family();
    let without = AgentStart { prompt: None, ..child() };
    assert_eq!(hand.said(&mut a.who, without), Refused(ErrorCode::BadArguments));
    assert_eq!(hand.said(&mut a.who, AgentStart { profile: Some(line("wizard")), ..child() }), Refused(ErrorCode::NotFound));
    assert_eq!(hand.said(&mut a.who, AgentStart { required_tools: Some(vec![line("painter")]), profile: Some(line("worker")), ..child() }), Pending);
    // (its harness doesn't say which tools it has, so nobody can tell yet)
    hand.looked();
    hand.desk.hears(&mut a.who);
    assert_eq!(hand.asks(child()), Refused(ErrorCode::WrongKind), "the user has none that works for them like that");
    let its = hand.runs();
    // One that another one started starts none, wherever.
    let (agent, _) = hand.desk.model().sessions.children.iter().next().map(|(agent, its)| (*agent, its.clone())).unwrap();
    assert_eq!(hand.child(agent), its);
    let mut child_of_it = hand.of(agent, None, None);
    for start in [child(), reads(), start(None)] {
        assert_eq!(hand.said(&mut child_of_it, start), Refused(ErrorCode::GivenLess));
    }
}

#[test]
fn the_same_key_is_the_same_one_also_once_it_has_ended() {
    let (mut hand, mut a) = family();
    let its = hand.started_by(&mut a.who, keyed(reads(), "tests"));
    let again = |hand: &mut Hand, a: &mut Starter| {
        hand.desk.asks(&mut a.who, keyed(reads(), "tests"));
        let reply = hand.desk.reply::<AgentStart>(&mut a.who);
        (reply.agent, reply.already_running)
    };
    assert_eq!(again(&mut hand, &mut a), (its.agent, Some(true)));
    hand.is_done(its.agent, "Done.");
    assert_eq!(again(&mut hand, &mut a), (its.agent, Some(false)));
    hand.reboots();
    a.who = hand.of(a.agent, None, Some(a.tab));
    assert_eq!(again(&mut hand, &mut a), (its.agent, Some(false)));
    // Somebody else calls theirs as they like.
    let mut b = starter(&mut hand);
    assert_ne!(hand.started_by(&mut b.who, keyed(reads(), "tests")).agent, its.agent);
    // One that never ran has no key.
    hand.desk.there.0.borrow().files.mode(PROGRAM, 0o644);
    assert_eq!(hand.said(&mut a.who, keyed(reads(), "other")), Pending);
    hand.looked();
    assert_eq!(hand.desk.answer(&mut a.who), finished(Refused(ErrorCode::NotInstalled)));
    hand.desk.there.0.borrow().files.mode(PROGRAM, 0o755);
    let other = hand.started_by(&mut a.who, keyed(reads(), "other"));
    assert_eq!((other.already_running, hand.desk.model().sessions.children.len()), (None, 3));
}

/// Whoever waits for the start hears it as the answer, and not once more. If nobody waits any more, it is told as an end.
#[test]
fn a_start_that_fails_at_the_holder_is_said_once() {
    for waits in [true, false] {
        let (mut hand, mut a) = family();
        assert_eq!(hand.said(&mut a.who, reads()), Pending);
        hand.looked();
        let agent = *hand.desk.model().sessions.children.iter().next().unwrap().0;
        if !waits {
            hand.desk.later(launch::WAIT);
            assert_eq!(hand.desk.answer(&mut a.who), finished(Done), "it is starting, as far as anybody knows");
        }
        hand.desk.holder(|holder| holder.reads_all());
        let key = hand.desk.there.0.borrow().holder.starting()[0];
        hand.desk.holder(|holder| vec![holder.fails(key, deckhand_holder_wire::record::Step::Program, 2)]);
        if waits {
            assert_eq!(hand.desk.answer(&mut a.who), finished(Refused(ErrorCode::NotFound)));
            assert_eq!(hand.news(a.agent), []);
            assert!(!is_there(hand.desk.model(), agent) && hand.desk.model().sessions.children.is_empty());
        } else {
            let all = hand.ends(a.agent);
            assert!(matches!(&all[..], [(it, Outcome::Failed(_))] if *it == agent), "{all:?}");
        }
        assert_eq!(hand.news(a.agent), []);
    }
}

// ---- how many

pub(crate) fn sixteen_work_at_once_for_one_and_the_refusal_names_them() {
    let (mut hand, mut a) = family();
    let all: Vec<_> = (0..CHILDREN_MAX).map(|_| hand.started_by(&mut a.who, reads()).agent).collect();
    hand.desk.asks(&mut a.who, reads());
    let said = format!("{:?}", hand.desk.hears(&mut a.who));
    assert!(said.contains("QueueFull") && all.iter().all(|agent| said.contains(&format!("{agent},")) || said.contains(&format!("{agent}."))), "{said}");
    // Those of others don't count, and neither do the tabs that it opens.
    let mut b = starter(&mut hand);
    hand.started_by(&mut b.who, reads());
    let tab = hand.started_by(&mut a.who, start(None));
    assert!(tab.tab.is_some());
    // One that has ended makes room, and isn't one more when it goes on.
    hand.is_done(all[0], "Done.");
    let next = hand.started_by(&mut a.who, reads());
    assert_eq!(hand.said(&mut a.who, resume(all[0])), Refused(ErrorCode::QueueFull));
    hand.is_done(next.agent, "Done.");
    hand.is_kept(all[0]);
    assert_eq!(hand.said(&mut a.who, resume(all[0])), Pending);
}
#[test]
fn sixteen_work_at_once() {
    sixteen_work_at_once_for_one_and_the_refusal_names_them();
}

// ---- one writer in a checkout

#[test]
fn two_that_can_write_arent_in_one_checkout() {
    let (mut hand, mut a) = family();
    let busy = finished(Refused(ErrorCode::Busy));
    let second = |hand: &mut Hand, who: &mut Someone, start: AgentStart| {
        assert_eq!(hand.said(who, start), Pending);
        hand.looked();
        hand.desk.answer(who)
    };
    let writes = hand.started_by(&mut a.who, child());
    assert_eq!(second(&mut hand, &mut a.who, child()), busy);
    assert_eq!(hand.desk.model().sessions.children.len(), 1, "nothing is left of it");
    // Another agent's is one, too, also in a tab of its own.
    let mut b = starter(&mut hand);
    assert_eq!(second(&mut hand, &mut b.who, child()), busy);
    assert_eq!(second(&mut hand, &mut b.who, start(None)), busy);
    // Those that only read go beside it, and so do the user's own.
    hand.started_by(&mut b.who, reads());
    hand.starts(start(None));
    // Once it has ended there is room, and then not for it.
    hand.is_done(writes.agent, "Done.");
    hand.is_kept(writes.agent);
    let tab = hand.started_by(&mut b.who, start(None));
    assert_eq!(second(&mut hand, &mut a.who, child()), busy);
    assert_eq!(hand.said(&mut a.who, resume(writes.agent)), Pending);
    hand.looked();
    assert_eq!(hand.desk.answer(&mut a.who), busy);
    // The user types in that tab, so it is theirs, and doesn't count any more.
    let typed = hand.child(tab.agent);
    hand.desk.does(|cx| cx.tell(terminal::News::Typed { child: typed, by: Caller::UserHere {} }));
    hand.started_by(&mut a.who, child());
}
#[test]
fn a_checkout_is_the_same_however_deep_and_another_one_isnt() {
    let mut hand = Hand::new();
    let [site] = workspace::proofs::projects(&mut hand.desk, ["/w/site"]);
    hand.window = looks(&mut hand.desk);
    {
        let world = hand.desk.there.0.borrow();
        let own = "/w/site/.git/worktrees/two";
        world.files.put("/w/site/.git/HEAD", "ref: refs/heads/main");
        world.files.put("/w/site/web/a.ts", "");
        world.files.put("/w/site/two/.git", format!("gitdir: {own}"));
        world.files.put(format!("{own}/gitdir"), "/w/site/two/.git");
        world.files.put(format!("{own}/commondir"), "../..");
    }
    let mut a = starter_in(&mut hand, AgentStart { place: AgentPlace::Session(AsSession { project: Some(site) }), ..start(None) });
    let within = |folder: &str| AgentStart { folder: Some(serde_json::from_value(json!(folder)).unwrap()), ..child() };
    hand.started_by(&mut a.who, child());
    for (folder, is_free) in [("/w/site/web", false), ("/w/site/two", true), ("/w/site/two", false)] {
        assert_eq!(hand.said(&mut a.who, within(folder)), Pending);
        hand.looked();
        if is_free {
            hand.runs();
            assert_eq!(hand.desk.answer(&mut a.who), finished(Done), "{folder}");
        } else {
            assert_eq!(hand.desk.answer(&mut a.who), finished(Refused(ErrorCode::Busy)), "{folder}");
        }
    }
}
/// Both were let in, and both are looked for. The one whose program is found first has it.
#[test]
fn of_two_that_start_at_once_one_gets_the_checkout() {
    let (mut hand, mut a) = family();
    assert_eq!(hand.said(&mut a.who, child()), Pending);
    assert_eq!(hand.said(&mut a.who, child()), Pending);
    hand.desk.works("Looks { harness");
    hand.desk.works("Looks { harness");
    hand.runs();
    let mut said = hand.desk.heard(&mut a.who);
    said.sort_by_key(|it| format!("{it:?}"));
    assert_eq!(said, [finished(Done), finished(Refused(ErrorCode::Busy))]);
}
/// Its holder is gone, and nobody can tell whether it runs. It has its checkout still.
#[test]
fn one_that_may_run_has_its_checkout() {
    let (mut hand, mut a) = family();
    let its = hand.started_by(&mut a.who, child());
    hand.desk.holder_dies();
    hand.desk.attaches();
    hand.desk.later(Duration::ZERO);
    if launch::may_run(hand.desk.model(), hand.child(its.agent)) != MayRun::No {
        hand.said(&mut a.who, child());
        hand.looked();
        assert_eq!(hand.desk.answer(&mut a.who), finished(Refused(ErrorCode::Busy)));
    }
}

// ---- whom it lives for

#[derive(Debug, Clone, Copy, PartialEq)]
enum Leaves {
    Closed,
    Clear,
    Stopped,
}
/// **Gone for good.** Those that work for it end, and they aren't told to anybody but whoever still can hear it.
#[test]
fn whoever_is_gone_for_good_takes_along_those_that_work_for_it() {
    for how in [Leaves::Closed, Leaves::Clear, Leaves::Stopped] {
        for in_between in [false, true] {
            let (mut hand, mut a) = family();
            let its = hand.started_by(&mut a.who, child());
            hand.works(its.agent);
            match how {
                Leaves::Closed => {
                    let asked = hand.asks(TabClose { tab: a.tab, comments: None, unsaved: None });
                    let Asks(_, words, _) = &asked else { panic!("{asked:?}") };
                    assert!(words.contains("An agent that it started is at work"), "{words}");
                    hand.agrees(asked);
                    hand.all_end();
                }
                Leaves::Clear => {
                    let child = hand.child(a.agent);
                    let new = json!({ "conversation": "conv_other", "resumed": false });
                    hand.desk.later(Duration::from_millis(5));
                    let seen = deckhand_protocol::activity::Seen { began: None, conversation: serde_json::from_value(new).unwrap(), facts: vec![] };
                    hand.desk.does(|cx| drop(activity::saw(cx, a.agent, child, seen).unwrap()));
                }
                Leaves::Stopped => {
                    let asked = hand.asks(AgentStop { agent: AgentRef::Agent(a.agent) });
                    let Asks(_, words, _) = &asked else { panic!("{asked:?}") };
                    assert!(words.contains("An agent that it started is at work"), "{words}");
                    hand.agrees(asked);
                }
            }
            if in_between {
                hand.again(Ends::Killed);
                // (the holder may be at it, and has its time for that)
                hand.desk.later(Duration::from_secs(10));
            }
            hand.all_end();
            assert!(!hand.runs_still(its.agent), "{how:?}: it runs on for nobody");
            let is_kept = how == Leaves::Stopped;
            assert_eq!((is_there(hand.desk.model(), its.agent), hand.desk.model().sessions.children.len()), (is_kept, usize::from(is_kept)), "{how:?}");
            if is_kept {
                let all = hand.ends(a.agent);
                let [(agent, outcome)] = &all[..] else { panic!("{all:?}") };
                assert_eq!((*agent, stopped(outcome)), (its.agent, Some((Caller::UserHere {}, Some(children::STARTER_STOPPED.into())))));
            }
        }
    }
}
/// **Only its program is over.** Whoever works for it goes on, and it has them again.
#[test]
fn a_starter_whose_program_has_only_ended_keeps_them() {
    for how in ["ended", "crashed", "restarts"] {
        let (mut hand, mut a) = family();
        hand.is_kept(a.agent);
        let its = hand.started_by(&mut a.who, child());
        hand.works(its.agent);
        match how {
            "ended" => hand.exits(a.agent),
            "crashed" => {
                let program = hand.child(a.agent);
                hand.desk.holder(|holder| vec![holder.ends(program, None)]);
            }
            _ => {
                let asked = hand.asks(restart(a.agent));
                if let Asks(..) = asked {
                    hand.agrees(asked);
                }
                hand.looked();
                hand.ends_as_told();
                assert!(hand.has(its.agent), "{how}, in the middle");
                hand.looked();
                hand.runs();
            }
        }
        hand.desk.later(Duration::from_secs(60));
        assert!(hand.has(its.agent) && !hand.desk.is_at_work("End("), "{how}");
        if how != "restarts" {
            assert_eq!(hand.asks(resume(a.agent)), Pending, "{how}");
            hand.looked();
            hand.runs();
            hand.desk.hears(&mut hand.window);
        }
        assert_eq!(activity::starter(hand.desk.model(), its.agent), Some(a.agent), "{how}");
        hand.gives(its.agent, "Done.");
        hand.exits(its.agent);
        assert!(matches!(&hand.ends(a.agent)[..], [(agent, Outcome::Done(_))] if *agent == its.agent), "{how}");
    }
}
/// **The core doesn't know yet:** it has just begun, and no holder has said anything. That is no end of anybody.
#[test]
fn nobody_is_ended_before_the_holder_was_heard() {
    let (mut hand, mut a) = family();
    let its = hand.started_by(&mut a.who, child());
    hand.works(its.agent);
    hand.desk.restart(Ends::Killed);
    hand.desk.later(Duration::from_secs(60));
    assert!(!hand.desk.is_at_work("End(") && activity::starter(hand.desk.model(), its.agent) == Some(a.agent));
    hand.desk.attaches();
    hand.knows();
    hand.window = looks(&mut hand.desk);
    hand.desk.later(Duration::from_secs(60));
    assert!(hand.has(its.agent) && hand.has(a.agent) && !hand.desk.is_at_work("End("));
}

// ---- its time

#[test]
fn its_time_at_work_is_over_once_and_it_goes_on_with_a_new_one() {
    const HOUR: Duration = Duration::from_secs(3600);
    let (mut hand, mut a) = family();
    let its = hand.started_by(&mut a.who, child());
    hand.works(its.agent);
    hand.desk.later(4 * HOUR);
    // It waits for the user, which isn't its work, and a core comes in between.
    hand.says(its.agent, json!([{ "fact": "dialog_opened", "dialog": "d", "question": "May it?", "waits_for": "permission" }]));
    hand.desk.later(20 * HOUR);
    hand.again(Ends::Killed);
    let dialog = json!({ "dialog": "d", "question": "May it?", "waits_for": "permission" });
    hand.says(its.agent, json!([{ "fact": "now", "turn": true, "running": [], "dialogs": [dialog] }]));
    hand.desk.later(20 * HOUR);
    assert!(hand.has(its.agent) && !hand.desk.is_at_work("End("));
    hand.says(its.agent, json!([{ "fact": "dialog_closed", "dialog": "d" }]));
    hand.works(its.agent);
    hand.desk.later(HOUR);
    assert!(!hand.desk.is_at_work("End("));
    hand.desk.later(HOUR + Duration::from_secs(1));
    hand.all_end();
    assert!(!hand.runs_still(its.agent));
    let ends: Vec<_> = hand.ends(a.agent).into_iter().filter_map(|(agent, outcome)| Some((agent, stopped(&outcome)?))).collect();
    let [(agent, (Caller::Core {}, Some(why)))] = &ends[..] else { panic!("{ends:?}") };
    assert!(*agent == its.agent && why.contains("6 h at work"), "{why}");
    // The setting holds for the next time.
    assert_eq!(hand.asks(deckhand_protocol::command::desk::SettingSet { setting: Setting::SubagentHours(1) }), Done);
    hand.is_kept(its.agent);
    let mut who = hand.of(a.agent, None, Some(a.tab));
    assert_eq!(hand.said(&mut who, resume(its.agent)), Pending);
    hand.looked();
    hand.runs();
    hand.works(its.agent);
    hand.desk.later(HOUR - Duration::from_secs(1));
    assert!(!hand.desk.is_at_work("End("));
    hand.desk.later(Duration::from_secs(2));
    assert!(hand.desk.is_at_work("End("));
}

// ---- it goes on

#[test]
fn it_goes_on_in_its_conversation_or_anew() {
    let (mut hand, mut a) = family();
    let its = hand.started_by(&mut a.who, AgentStart { model: Some(line("large")), ..child() });
    hand.works(its.agent);
    let talk = hand.conversation(its.agent);
    // Its starter interrupts it: that is an end, and whose it was is said.
    assert_eq!(hand.said(&mut a.who, AgentStop { agent: AgentRef::Agent(its.agent) }), Done);
    hand.all_end();
    let all = hand.ends(a.agent);
    let [(_, outcome)] = &all[..] else { panic!("{all:?}") };
    assert_eq!(stopped(outcome), Some((Caller::Agent { agent: a.agent, role: AgentRole::TabAgent }, None)));
    hand.is_kept(its.agent);

    let prompt = |hand: &Hand| hand.desk.model().sessions.first.get(&its.agent).map(|it| it.as_str().to_string());
    for (goes, task, model, is_same) in [
        (AgentResume { prompt: Some(text("And the others")), model: Some(line("small")), ..resume(its.agent) }, "And the others", "small", true),
        (resume(its.agent), "Go on where you stopped.", "small", true),
        (AgentResume { anew: Some(true), ..resume(its.agent) }, "Look at the tests", "large", false),
    ] {
        assert_eq!(hand.said(&mut a.who, goes), Pending);
        hand.looked();
        hand.runs();
        assert_eq!(hand.desk.answer(&mut a.who), finished(Done));
        assert_eq!((prompt(&hand).unwrap().as_str(), hand.argv().windows(2).any(|two| two == ["--model", model])), (task, true));
        assert_eq!(hand.conversation(its.agent) == talk, is_same);
        hand.works(its.agent);
        hand.gives(its.agent, "Done.");
        hand.exits(its.agent);
        // Also in another conversation it is its starter's, who hears of each end once.
        assert!(matches!(&hand.ends(a.agent)[..], [(agent, Outcome::Done(_))] if *agent == its.agent), "{task}");
    }
    // One in a tab begins nothing anew.
    assert_eq!(hand.asks(AgentResume { anew: Some(true), ..resume(a.agent) }), Refused(ErrorCode::Unsupported));
}

// ---- a long result

#[test]
fn a_long_result_is_whole_in_a_file_that_goes_with_its_record() {
    let (mut hand, mut a) = family();
    let long = "All of them are good. ".repeat(1_000);
    let at = |agent: AgentId| format!("/home/ada/.local/share/deckhand/v2/results/{agent}.txt");
    let status = |hand: &mut Hand, a: &mut Starter, agent| {
        hand.desk.asks(&mut a.who, AgentStatus { agent: AgentRef::Agent(agent), tail: None });
        hand.desk.reply::<AgentStatus>(&mut a.who)
    };
    let its = hand.started_by(&mut a.who, child());
    hand.works(its.agent);
    hand.gives(its.agent, &long);
    hand.files_are_done();
    hand.exits(its.agent);
    let (text, mode) = {
        let world = hand.desk.there.0.borrow();
        (world.files.get(at(its.agent)).unwrap(), world.files.thing(at(its.agent)).unwrap().mode & 0o777)
    };
    assert_eq!((String::from_utf8(text).unwrap(), mode), (long.clone(), 0o600));
    let all = hand.news(a.agent);
    let [NewsItem::Agent(news)] = &all[..] else { panic!("{all:?}") };
    assert!(news.result.as_ref().unwrap().as_str().len() < long.len() && serde_json::to_string(&news.result_file).unwrap().contains("results/agt_"), "{news:?}");
    let said = status(&mut hand, &mut a, its.agent);
    assert_eq!((said.result.unwrap().as_str(), said.result_file), (&*long, news.result_file.clone()));

    // A core ends between the record and the file: the next one sees to that, and touches no other.
    let left = at(AgentId::here(77));
    hand.desk.there.0.borrow().files.put(&left, "of nobody");
    hand.again(Ends::Killed);
    a.who = hand.of(a.agent, None, Some(a.tab));
    let short = hand.started_by(&mut a.who, reads());
    hand.files_are_done();
    let has = |hand: &Hand, at: &str| hand.desk.there.0.borrow().files.get(at).is_some();
    assert_eq!((has(&hand, &left), has(&hand, &at(its.agent)), has(&hand, &at(short.agent))), (false, true, false));
    let asked = hand.asks(TabClose { tab: a.tab, comments: None, unsaved: None });
    hand.agrees(asked);
    hand.all_end();
    hand.files_are_done();
    assert!(!is_there(hand.desk.model(), its.agent) && !has(&hand, &at(its.agent)));
}

// ---- any order

#[derive(Debug, Clone, Copy)]
enum Goes {
    /// What becomes of the tabs, of the world, and of what they may.
    Any(Now),
    Child {
        writes: bool,
        keyed: bool,
    },
    Resumes {
        anew: bool,
    },
    Restarts,
    Stops,
    Works,
    Gives {
        long: bool,
    },
    /// With this code, or nobody knows how.
    Exits(Option<i32>),
    /// All of them in one moment.
    AllExit,
    Clears,
    // ---- what goes wrong
    /// The core ends once so many more things have left it: right before a commit, right after it, or before anybody hears of it.
    /// With the power goes what was stored and isn't on the drive.
    Dies {
        after: u64,
        power: bool,
    },
    /// Nothing can be stored from now on, or again.
    Full(bool),
    /// The link to the holder goes, and so many frames still arrive. Or it is there again.
    Link(usize),
    /// The next one is another. What has no terminal goes on, and is nobody's child.
    HolderDies,
    TurnsAway,
    Fails,
    /// So many seconds in which nobody answers anything.
    Time(u64),
}
/// **What the promise says, and nothing else.** Which runs there were it reads from the drive, and what became of them from the made-up holder.
#[derive(Default)]
struct Judge {
    /// The programs that each was started with, in order.
    runs: BTreeMap<AgentId, Vec<ChildKey>>,
    /// How often its starter heard that it ended, also as the answer to a start that they waited for.
    heard: BTreeMap<AgentId, usize>,
    /// As much of `heard` as is on the drive. The rest can be lost with the power, and is told `again` then.
    safe: BTreeMap<AgentId, usize>,
    again: BTreeMap<AgentId, usize>,
    /// Whoever waits for a start, of whom, and how many runs that one had before.
    waits: Vec<(Someone, AgentId, usize)>,
    /// Their holder went before it said which process they are, or that there is none. Nobody can end them.
    unknown: BTreeSet<ChildKey>,
    talks: u32,
}
fn many(all: &BTreeMap<AgentId, usize>, agent: AgentId) -> usize {
    all.get(&agent).copied().unwrap_or_default()
}
impl Judge {
    fn reads(&mut self, starts: &BTreeMap<(String, String), String>) {
        for ((_, child), row) in starts.iter().filter(|((table, _), _)| table == "starts") {
            if let Owner::Agent(agent) = serde_json::from_str::<launch::Start>(row).unwrap().owner {
                let (runs, child) = (self.runs.entry(agent).or_default(), ChildKey::new(child.parse().unwrap()).unwrap());
                if !runs.contains(&child) {
                    runs.push(child);
                    runs.sort();
                }
            }
        }
    }
    /// The core has just ended.
    fn dies(&mut self, hand: &Hand) {
        let world = hand.desk.there.0.borrow();
        self.reads(if world.loses_power { &world.on_drive } else { &world.store });
        self.waits.clear();
        if world.loses_power {
            for (agent, heard) in &self.heard {
                *self.again.entry(*agent).or_default() += heard - many(&self.safe, *agent);
            }
        }
    }
    fn holder_dies(&mut self, hand: &Hand) {
        let world = hand.desk.there.0.borrow();
        let is_known = |table: &str, row: &str| if table == "starts" { !matches!(serde_json::from_str::<launch::Start>(row).unwrap().how, How::Sent | How::Starts) } else { row.contains("\"pid\"") };
        let all = world.store.iter().filter(|((table, _), row)| ["starts", "to_end"].contains(&&**table) && !is_known(table, row));
        self.unknown.extend(all.map(|((_, child), _)| ChildKey::new(child.parse().unwrap()).unwrap()));
    }
    fn looks(&mut self, hand: &mut Hand) {
        self.reads(&hand.desk.there.0.borrow().store);
        let model = hand.desk.model();
        for (agent, _) in model.sessions.children.iter() {
            // It may never do more than its starter may at that moment.
            if let (Some(starter), Some(its)) = (activity::starter(model, *agent), policy::rights_of(model, agent)) {
                let most = &policy::rights_of(model, &starter).expect("one that may nothing has nobody who may something").bounds;
                assert_eq!(its.bounds.both(most), its.bounds, "{agent} may more than {starter}");
            }
        }
        {
            let world = hand.desk.there.0.borrow();
            let running: Vec<_> = world.holder.ran.iter().filter(|it| it.runs && matches!(it.launch.role, Role::Stdio)).collect();
            let writers: Vec<_> = running.iter().filter(|it| !it.launch.argv.contains(&"--read-only".into())).map(|it| it.key).collect();
            assert!(writers.len() <= 1, "all are in one checkout, and these write there at once: {writers:?}");
            assert!(running.len() <= CHILDREN_MAX || model.sessions.tabs.iter().count() > 1, "{} work for one", running.len());
        }
        self.waits.retain_mut(|(who, agent, before)| {
            let is_over = |it: Heard| if let Heard::Finished(how) = it { Some(*how) } else { None };
            let Some(how) = hand.desk.heard(who).into_iter().find_map(is_over) else { return true };
            // (that it was cancelled, or that nobody knows, is no end yet: that comes, too)
            let is_end = !matches!(how, Done | Refused(ErrorCode::Cancelled | ErrorCode::Interrupted)) && self.runs.get(agent).is_some_and(|runs| runs.len() > *before);
            *self.heard.entry(*agent).or_default() += usize::from(is_end);
            false
        });
        // (on a full disk nobody is told anything. And how far the core gets with telling is none of the steps)
        if hand.desk.there.0.borrow().trouble.is_some() {
            return;
        }
        let lives = hand.desk.there.0.borrow_mut().lives.take();
        for starter in hand.talkers() {
            for (agent, outcome) in hand.ends(starter) {
                *self.heard.entry(agent).or_default() += 1;
                let most = self.runs.get(&agent).map_or(0, Vec::len) + many(&self.again, agent);
                assert!(many(&self.heard, agent) <= most, "{starter} hears of more ends of {agent} than it had: {outcome:?}");
            }
        }
        let mut world = hand.desk.there.0.borrow_mut();
        world.lives = lives;
        if world.store == world.on_drive {
            self.safe = self.heard.clone();
        }
    }
    fn at_rest(&self, hand: &Hand) {
        let (model, world) = (hand.desk.model(), hand.desk.there.0.borrow());
        let mut keys = BTreeSet::new();
        for (agent, its) in model.sessions.children.iter() {
            // (the name of one that never ran is free again)
            let has_name = its.its.key.is_some() && harness::started(model, *agent).is_some();
            assert!(!has_name || keys.insert((its.its.whose, its.its.key.clone())), "two are called the same");
            assert!(activity::starter(model, *agent).is_some(), "{agent} is there for nobody");
            // **As many ends were told as there were runs with one.**
            let ends = self.runs[agent].iter().filter(|run| launch::may_run(model, **run) == MayRun::No).count();
            let (heard, again) = (many(&self.heard, *agent), many(&self.again, *agent));
            assert!((ends..=ends + again).contains(&heard), "{agent} ended {ends} times, and its starter heard {heard} ({again} can come twice)");
        }
        // Whatever runs has a record, and nobody has two.
        let mut whose = BTreeSet::new();
        for it in world.holder.ran.iter().filter(|it| it.runs && !self.unknown.contains(&it.key)) {
            let owner = self.runs.iter().find(|(_, runs)| runs.contains(&it.key)).map(|(agent, _)| *agent);
            assert!(owner.is_none_or(|agent| model.sessions.has_child(agent) && whose.insert(agent)), "{owner:?} runs twice, or for nobody");
        }
        // And no row, start or file is left.
        let is_there = |agent: &AgentId| model.sessions.has_child(*agent) || crate::sessions::agents::tab_of(model, *agent).is_some();
        let sessions = &model.sessions;
        assert!(sessions.first.iter().map(|it| it.0).chain(sessions.tries.iter().map(|it| it.0)).all(is_there), "something is kept for nobody");
        assert!(sessions.going.is_empty() && sessions.later.iter().all(|(_, row)| !row.is_between()), "something still starts");
        for ((table, child), row) in world.store.iter().filter(|((table, _), _)| ["starts", "to_end"].contains(&&**table)) {
            let child = ChildKey::new(child.parse().unwrap()).unwrap();
            let is_its = table == "starts" && match serde_json::from_str::<launch::Start>(row).unwrap().owner {
                Owner::Agent(agent) => is_there(&agent) && launch::may_run(model, child) != MayRun::No,
                _ => true,
            };
            assert!(is_its || self.unknown.contains(&child), "{child:?} is over, and there is a row of it in {table}: {row}");
        }
        for (path, ..) in world.files.all().iter().filter(|(path, ..)| path.parent().is_some_and(|it| it.ends_with("results"))) {
            assert!(is_there(&path.file_stem().unwrap().to_str().unwrap().parse().unwrap()), "{path:?} is nobody's");
        }
    }
}
fn any_order(steps: &[(Goes, u8)]) {
    let (mut hand, a) = family();
    hand.handles_all();
    let (mut agent, mut asked, mut judge) = (a.who, (None, None), Judge::default());
    let is_dead = |hand: &Hand| hand.desk.there.0.borrow().is_dead;
    for (step, which) in steps {
        hand.goes(&mut agent, &mut asked, &mut judge, *step, *which);
        if is_dead(&hand) {
            judge.dies(&hand);
            hand.next_core(&mut agent);
        }
        judge.looks(&mut hand);
    }
    {
        let mut world = hand.desk.there.0.borrow_mut();
        (world.lives, world.trouble) = (None, None);
    }
    if !hand.desk.there.0.borrow().holder.linked {
        hand.desk.attaches();
    }
    for _ in 0..12 {
        for now in [Now::Looks, Now::Holder] {
            hand.steps(&mut agent, &mut asked, now, 0);
            judge.looks(&mut hand);
        }
        hand.desk.later(Duration::from_secs(20));
        // (nobody is told in the middle of a turn that somebody has ended)
        for tab in hand.talkers() {
            if harness::started(hand.desk.model(), tab).is_some() && hand.speaks(tab) {
                hand.turn(tab, false);
            }
        }
        judge.looks(&mut hand);
    }
    judge.at_rest(&hand);
}
impl Hand {
    /// Whoever has a tab.
    fn talkers(&self) -> Vec<AgentId> {
        self.desk.model().sessions.tabs.iter().filter_map(|(_, tab)| Some(tab.agent.as_ref()?.agent)).collect()
    }
    fn next_core(&mut self, agent: &mut Someone) {
        let loses_power = std::mem::take(&mut self.desk.there.0.borrow_mut().loses_power);
        self.again(if loses_power { Ends::PowerCut } else { Ends::Killed });
        let main = self.desk.model().sessions.tabs.iter().next().map(|(tab, row)| (row.agent.as_ref().unwrap().agent, Some(row.session), Some(*tab)));
        if let Some((id, session, tab)) = main.filter(|_| self.desk.there.0.borrow().trouble.is_none()) {
            *agent = self.of(id, session, tab);
        }
    }
    fn goes_wrong(&mut self, judge: &mut Judge, step: Goes) {
        let desk = &mut self.desk;
        let (linked, unread) = (desk.there.0.borrow().holder.linked, desk.there.0.borrow().holder.unread());
        match step {
            Goes::Dies { after, power } => {
                let mut world = desk.there.0.borrow_mut();
                (world.lives, world.loses_power) = (Some(after), power);
            }
            Goes::Full(is) => desk.there.0.borrow_mut().trouble = is.then(|| Refusal::new(ErrorCode::DiskFull, "The disk is full.")),
            Goes::Link(arrive) if linked => desk.cuts(arrive.min(unread)),
            Goes::Link(_) => desk.attaches(),
            Goes::HolderDies => {
                judge.holder_dies(self);
                if linked { self.desk.holder_dies() } else { self.desk.there.0.borrow_mut().holder.dies() }
            }
            Goes::TurnsAway => {
                let is_a_start = matches!(desk.there.0.borrow().holder.on_its_way().first(), Some(Asked::Spawn(_)));
                desk.holder(|holder| is_a_start.then(|| holder.turns_away(Code::NoRoom)).into_iter().collect());
            }
            Goes::Fails => desk.holder(|holder| {
                holder.reads_all();
                holder.starting().into_iter().map(|child| holder.fails(child, deckhand_holder_wire::record::Step::Program, 2)).collect()
            }),
            Goes::Time(seconds) => desk.later(Duration::from_secs(seconds)),
            other => panic!("{other:?} isn't wrong"),
        }
    }
}
impl Hand {
    fn goes(&mut self, agent: &mut Someone, asked: &mut (Option<deckhand_protocol::id::RequestId>, Option<deckhand_protocol::id::RequestId>), judge: &mut Judge, step: Goes, which: u8) {
        let model = self.desk.model();
        let nth = usize::from(which) / 2;
        let tabs: Vec<_> = model.sessions.tabs.iter().filter_map(|(id, row)| Some((*id, row.session, row.agent.as_ref()?.agent))).filter(|it| harness::started(model, it.2).is_some()).collect();
        let all: Vec<_> = model.sessions.children.iter().map(|(agent, _)| *agent).filter(|agent| harness::started(model, *agent).is_some()).collect();
        let its = (!all.is_empty()).then(|| all[nth % all.len()]);
        let runs = its.filter(|it| self.desk.there.0.borrow().holder.running().contains(&self.child(*it)));
        let command: Command = match (step, its) {
            // (the last word on that `any_order` has)
            (Goes::Any(Now::Crashes), _) => return self.desk.there.0.borrow_mut().is_dead = true,
            (Goes::Any(now), _) => return self.steps(agent, asked, now, which),
            (Goes::Child { writes, keyed }, _) => {
                let start = if writes { child() } else { reads() };
                if keyed { keyed_as_one(start).into() } else { start.into() }
            }
            (Goes::Resumes { anew }, Some(it)) => AgentResume { anew: Some(anew), ..resume(it) }.into(),
            (Goes::Restarts, Some(it)) => restart(it).into(),
            (Goes::Stops, Some(it)) => AgentStop { agent: AgentRef::Agent(it) }.into(),
            (Goes::Works | Goes::Gives { .. }, _) => {
                let fact = if let Goes::Gives { long } = step {
                    json!([{ "fact": "turn_ended", "how": "finished", "result": "Done. ".repeat(if long { 4_000 } else { 1 }) }])
                } else {
                    json!([{ "fact": "now", "turn": true, "running": [], "dialogs": [] }])
                };
                if let Some(it) = runs.filter(|it| self.speaks(*it)) {
                    self.says(it, fact);
                    self.is_kept(it);
                }
                return;
            }
            (Goes::Exits(code), _) => {
                let child = runs.map(|it| self.child(it));
                return self.desk.holder(|holder| child.map(|child| holder.ends(child, code)).into_iter().collect());
            }
            (Goes::AllExit, _) => {
                let all: Vec<_> = all.into_iter().map(|it| self.child(it)).collect();
                return self.desk.holder(|holder| holder.running().into_iter().filter(|child| all.contains(child)).map(|child| holder.ends(child, Some(0))).collect());
            }
            (Goes::Clears, _) => {
                if let Some(it) = (!tabs.is_empty()).then(|| tabs[nth % tabs.len()].2).filter(|it| self.speaks(*it)) {
                    judge.talks += 1;
                    let new = serde_json::from_value(json!({ "conversation": format!("conv_other{}", judge.talks), "resumed": false })).unwrap();
                    let program = self.child(it);
                    self.desk.later(Duration::from_millis(5));
                    self.desk.does(|cx| drop(activity::saw(cx, it, program, deckhand_protocol::activity::Seen { began: None, conversation: new, facts: vec![] }).unwrap()));
                }
                return;
            }
            (Goes::Resumes { .. } | Goes::Restarts | Goes::Stops, None) => return,
            _ => return self.goes_wrong(judge, step),
        };
        // (whoever started it asks, or the user. Only an agent starts one, and on a full disk none gets its token)
        let is_full = self.desk.there.0.borrow().trouble.is_some();
        let is_users = (which.is_multiple_of(2) || is_full) && !matches!(step, Goes::Child { .. });
        let whose = its.and_then(|it| activity::starter(self.desk.model(), it)).filter(|_| !matches!(step, Goes::Child { .. }));
        let who = whose.or_else(|| (!tabs.is_empty()).then(|| tabs[nth % tabs.len()].2)).filter(|_| !is_users && !is_full);
        if let Some(who) = who {
            let (session, tab) = tabs.iter().find(|it| it.2 == who).map(|it| (it.1, it.0)).unzip();
            let lives = self.desk.there.0.borrow_mut().lives.take();
            let mut who = self.of(who, session, tab);
            self.desk.there.0.borrow_mut().lives = lives;
            let newest = |hand: &Self| hand.desk.model().sessions.children.iter().map(|it| *it.0).max();
            let before = newest(self);
            asks(&mut self.desk, &mut who, command);
            let agent = if matches!(step, Goes::Child { .. }) { newest(self).filter(|it| Some(*it) > before) } else { its.filter(|_| matches!(step, Goes::Resumes { .. })) };
            judge.waits.extend(agent.map(|agent| (who, agent, judge.runs.get(&agent).map_or(0, Vec::len))));
        } else if is_users {
            asks(&mut self.desk, &mut self.window, command);
        }
        self.desk.hears(&mut self.window);
        if let Some((ask, _, token)) = self.desk.question(&mut self.window) {
            asks(&mut self.desk, &mut self.window, ConfirmAccept { ask, token }.into());
        }
    }
}
fn keyed_as_one(start: AgentStart) -> AgentStart {
    keyed(start, "one")
}
fn goes() -> impl Strategy<Value = Goes> {
    let flag = any::<bool>;
    let world = proptest::sample::select(vec![Now::Stops, Now::Closes, Now::MayLess, Now::MayMore, Now::Exits, Now::Crashes, Now::Restarts, Now::Resumes, Now::HangsUp]);
    let wrong = prop_oneof![
        3 => (0..12_u64, flag()).prop_map(|(after, power)| Goes::Dies { after, power }),
        2 => flag().prop_map(Goes::Full),
        3 => (0..4_usize).prop_map(Goes::Link),
        1 => Just(Goes::HolderDies),
        2 => proptest::sample::select(vec![Goes::TurnsAway, Goes::Fails]),
        2 => proptest::sample::select(vec![6, 60, 7 * 3_600]).prop_map(Goes::Time),
    ];
    prop_oneof![
        5 => (flag(), flag()).prop_map(|(writes, keyed)| Goes::Child { writes, keyed }),
        3 => world.prop_map(Goes::Any),
        1 => flag().prop_map(|begins| Goes::Any(Now::Turn(begins))),
        6 => proptest::sample::select(vec![Now::Looks, Now::Holder]).prop_map(Goes::Any),
        2 => flag().prop_map(|anew| Goes::Resumes { anew }),
        6 => proptest::sample::select(vec![Goes::Restarts, Goes::Stops, Goes::Works, Goes::Works, Goes::Gives { long: false }, Goes::Gives { long: true }, Goes::Clears]),
        3 => proptest::sample::select(vec![Goes::Exits(Some(0)), Goes::Exits(Some(1)), Goes::Exits(None), Goes::AllExit]),
        4 => wrong,
    ]
}
proptest! {
    // (each is a whole core)
    #![proptest_config(ProptestConfig { cases: ProptestConfig::default().cases / 4, max_shrink_iters: 2_000, ..ProptestConfig::default() })]
    #[test]
    fn whatever_comes_when_each_runs_for_somebody_and_ends_once(steps in proptest::collection::vec((goes(), any::<u8>()), 1..40)) {
        any_order(&steps);
    }
}
/// Two that are just starting, and whoever wants them begins another conversation.
#[test]
fn whoever_begins_anew_takes_along_those_that_are_starting() {
    let reads = |which| (Goes::Child { writes: false, keyed: false }, which);
    any_order(&[reads(60), reads(4), (Goes::Any(Now::Turn(false)), 68), (Goes::Any(Now::Looks), 0), (Goes::Clears, 132)]);
}
/// It had given its result, so nobody waits for more of it, and its starter begins another conversation before it has ended.
#[test]
fn one_that_is_done_and_there_for_nobody_leaves_nothing() {
    let reads = |which| (Goes::Child { writes: false, keyed: false }, which);
    let any = |now, which| (Goes::Any(now), which);
    any_order(&[reads(60), any(Now::Looks, 0), any(Now::Holder, 0), (Goes::Gives { long: false }, 0), any(Now::Turn(false), 68), (Goes::Clears, 132), reads(0)]);
}
/// Its program is over, and what that printed is still waited for. The user can't have it go on for nobody.
#[test]
fn one_that_is_there_for_nobody_doesnt_go_on() {
    let any = |now, which| (Goes::Any(now), which);
    let child = (Goes::Child { writes: false, keyed: false }, 60);
    any_order(&[child, any(Now::Looks, 0), any(Now::Holder, 0), (Goes::Exits(Some(0)), 0), any(Now::Turn(false), 68), (Goes::Clears, 132), (Goes::Resumes { anew: false }, 0)]);
}
/// It is looked for, to go on, and the tab of its starter closes.
#[test]
fn one_that_is_to_go_on_goes_with_its_starter() {
    let any = |now, which| (Goes::Any(now), which);
    let child = (Goes::Child { writes: false, keyed: false }, 114);
    any_order(&[child, any(Now::Looks, 0), any(Now::Holder, 0), (Goes::Gives { long: false }, 0), (Goes::Exits(Some(0)), 0), (Goes::Resumes { anew: false }, 0), any(Now::Closes, 86)]);
}
/// It has ended, goes on, and is stopped before that runs: two ends, and each is said once.
#[test]
fn how_it_ended_before_it_goes_on_is_said_and_then_how_it_ended_again() {
    let (mut hand, mut a) = family();
    let its = hand.started_by(&mut a.who, reads());
    hand.exits(its.agent);
    assert_eq!(hand.ends(a.agent), [], "what it printed last is waited for");
    assert_eq!(hand.asks(resume(its.agent)), Pending);
    hand.looked();
    let first = hand.ends(a.agent);
    assert!(matches!(&first[..], [(agent, Outcome::Failed(why))] if *agent == its.agent && why.code == ErrorCode::NoResult), "{first:?}");
    asks(&mut hand.desk, &mut hand.window, AgentStop { agent: AgentRef::Agent(its.agent) }.into());
    hand.steps(&mut a.who, &mut (None, None), Now::Holder, 0);
    hand.all_end();
    let second = hand.ends(a.agent);
    assert!(matches!(&second[..], [(agent, outcome)] if *agent == its.agent && stopped(outcome) == Some((Caller::UserHere {}, None))), "{second:?}");
    hand.desk.later(Duration::from_secs(60));
    assert_eq!(hand.ends(a.agent), []);
}
