//! Agents that an agent starts for a result. Its promise: *each start runs once at most; each ends once; its starter hears that once; it may never
//! do more than its starter may at that moment; and nobody's runs on for nobody.*

use deckhand_protocol::{
    activity::Outcome,
    agent::{AgentNews, NewsItem},
    command::{
        agents::{AgentStatus, AsChild},
        desk::TabClose,
    },
    settings::Setting,
    text::HostPath,
};

use std::collections::BTreeMap;

use deckhand_holder_wire::{launch::Role, message::Code};

use super::*;
use crate::{
    activity::{is_there, testing::RESULT_WAIT},
    engine::testing::holder::Asked,
    launch::{How, Owner},
    limits::CHILDREN_MAX,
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
    pub(super) fn news(&mut self, agent: AgentId) -> Vec<NewsItem> {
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
    /// Those of whose end this agent hears now. (That one waits for the user is told, too.)
    fn ended(&mut self, agent: AgentId) -> Vec<AgentNews> {
        let one = |news| if let NewsItem::Agent(it) = news { it } else { panic!("{news:?}") };
        self.news(agent).into_iter().map(one).filter(|it| matches!(it.activity, ActivityState::Exited(_))).collect()
    }
    /// How each of them ended.
    fn ends(&mut self, agent: AgentId) -> Vec<(AgentId, Outcome)> {
        self.ended(agent).into_iter().filter_map(|it| if let ActivityState::Exited(is) = it.activity { Some((it.agent, is.outcome)) } else { None }).collect()
    }
    /// It gives this, and its program ends by itself.
    fn is_done(&mut self, agent: AgentId, result: &str) {
        self.works(agent);
        self.gives(agent, result);
        self.exits(agent);
    }
    /// Another conversation begins in it.
    fn clears(&mut self, agent: AgentId, name: &str) {
        self.desk.later(Duration::from_millis(5));
        self.clears_now(agent, name);
    }
    fn clears_now(&mut self, agent: AgentId, name: &str) {
        let (new, program) = (json!({ "conversation": name, "resumed": false }), self.child(agent));
        let seen = deckhand_protocol::activity::Seen { began: None, conversation: serde_json::from_value(new).unwrap(), facts: vec![] };
        self.desk.does(|cx| drop(activity::saw(cx, agent, program, seen).unwrap()));
    }
    /// What a newer core has written of it, or so it looks to this one.
    fn cant_read(&mut self, agent: AgentId) {
        let row = self.desk.there.0.borrow_mut().store.insert(("agent_children".into(), format!("\"{agent}\"")), r#"{"newer":true}"#.into());
        assert!(row.is_some());
        self.again(Ends::Killed);
        assert!(self.desk.model()[Sessions].children.get(&agent).is_none());
    }
    /// Of each end that it is told now: whose, the text of its result, and what is in the file of that.
    fn results(&mut self, agent: AgentId) -> Vec<(AgentId, Option<String>, Option<String>)> {
        let read = |hand: &Self, at: &HostPath| String::from_utf8(hand.desk.there.0.borrow().files.get(at.as_str()).expect("it is there")).unwrap();
        let all = self.ended(agent);
        all.into_iter().map(|it| (it.agent, it.result.map(|it| it.as_str().into()), it.result_file.map(|at| read(self, &at)))).collect()
    }
    /// As if its profile said so.
    fn may_start_agents(&mut self, agent: AgentId) {
        self.desk.does(|cx| {
            let children = &mut cx.model[Sessions].children;
            let mut row = serde_json::to_value(children.get(&agent).unwrap()).unwrap();
            row["may_start_agents"] = json!(true);
            children.insert(agent, serde_json::from_value(row).unwrap());
        });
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
    /// What the holder was told to start never runs.
    fn fails(&mut self) {
        self.desk.holder(|holder| {
            holder.reads_all();
            holder.starting().into_iter().map(|child| holder.fails(child, deckhand_holder_wire::record::Step::Program, 2)).collect()
        });
    }
    fn files_are_done(&mut self) {
        while self.desk.is_at_work("Results(") {
            self.desk.works("Results(");
        }
    }
}
fn stopped(outcome: &Outcome) -> Option<(Caller, Option<String>)> {
    if let Outcome::Stopped(it) = outcome { Some((it.by.clone().unwrap(), it.why.as_ref().map(|why| why.as_str().into()))) } else { None }
}

// ---- a start, and what comes of it

#[test]
fn restarting_claude_with_only_a_child_has_no_trailing_task_count() {
    static CLAUDE: crate::engine::testing::Cast = crate::engine::testing::Cast { domains: &crate::tables::WITH_CLAUDE, ..crate::engine::testing::ALL };
    let mut hand = Hand::with(Desk::of(crate::engine::testing::setup(), &CLAUDE));
    hand.allows(Level::Free);
    let parent = hand.starts(AgentStart { harness: serde_json::from_value(json!("claude")).unwrap(), ..start(None) });
    hand.turn(parent.agent, true);
    let mut who = hand.of(parent.agent, parent.session, parent.tab);
    hand.started_by(&mut who, child());
    hand.turn(parent.agent, false);
    assert!(matches!(activity::does(hand.desk.model(), parent.agent), Some((ActivityState::WaitingOnBackground(_), _))));
    let Asks(_, words, _) = hand.asks(restart(parent.agent)) else { panic!("restart should warn") };
    assert!(words.contains("still has something running in the background") && !words.contains("and 1 more"), "{words}");
}

#[test]
fn it_works_beside_its_starter_and_its_end_is_told_once() {
    let (mut hand, mut a) = family();
    let session = hand.desk.model()[Sessions].tab(a.tab).unwrap().session;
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
    hand.exits(its.agent);
    let all = hand.news(a.agent);
    let [NewsItem::Agent(news)] = &all[..] else { panic!("{all:?}") };
    assert_eq!((news.agent, news.result.as_ref().unwrap().as_str(), &news.result_file), (its.agent, "All of them are good.", &None));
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
    assert_eq!(hand.said(&mut a.who, AgentStart { required_tools: Some(vec![line("bg_shell")]), ..child() }), Pending);
    hand.looked();
    assert_eq!(hand.desk.answer(&mut a.who), finished(Refused(ErrorCode::MissingTools)));
    assert_eq!(hand.asks(child()), Refused(ErrorCode::WrongKind), "the user has none that works for them like that");
    assert!(hand.desk.model()[Sessions].children.is_empty());
    // One that another one started starts none, wherever.
    let its = hand.started_by(&mut a.who, child());
    let mut child_of_it = hand.of(its.agent, None, None);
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
    assert_eq!((other.already_running, hand.desk.model()[Sessions].children.len()), (None, 3));
}

/// What it had given before is still to be told, and the answer says all that there is of the new one.
#[test]
fn a_resume_that_fails_at_the_holder_takes_nothing_away() {
    let (mut hand, mut a) = family();
    let its = hand.started_by(&mut a.who, reads());
    hand.turn(a.agent, true);
    hand.is_done(its.agent, "The first.");
    hand.is_kept(its.agent);
    assert_eq!(hand.said(&mut a.who, resume(its.agent)), Pending);
    hand.looked();
    hand.fails();
    assert_eq!(hand.desk.answer(&mut a.who), finished(Refused(ErrorCode::NotFound)));
    hand.turn(a.agent, false);
    assert_eq!(hand.results(a.agent), [(its.agent, Some("The first.".into()), None)]);
    hand.desk.later(Duration::from_secs(60));
    assert_eq!(hand.news(a.agent), []);
}

/// A core that ends right after it knew that nothing ran leaves the answer: nobody hears of that anywhere else.
#[test]
fn a_start_that_fails_is_answered_in_the_unit_that_knows_it() {
    let (mut hand, mut a) = family();
    let message = deckhand_protocol::message::ClientMessage::Command(a.who.request(reads()));
    hand.desk.says(&a.who, &message);
    assert_eq!(hand.desk.answer(&mut a.who), Pending);
    hand.looked();
    hand.desk.holder(|holder| holder.reads_all());
    hand.desk.there.0.borrow_mut().snapshots = Some(vec![]);
    hand.fails();
    {
        let mut world = hand.desk.there.0.borrow_mut();
        world.store = world.snapshots.take().unwrap().remove(0);
    }
    hand.again(Ends::Killed);
    hand.desk.comes_back(&mut a.who);
    hand.desk.says(&a.who, &message);
    assert_eq!(hand.desk.answer(&mut a.who), Refused(ErrorCode::NotFound));
    assert_eq!(hand.news(a.agent), []);
}

/// Nobody waits for that answer any more, or somebody else does: then it is news.
#[test]
fn a_start_that_fails_is_news_for_a_starter_who_doesnt_wait_for_it() {
    for goes_on in [false, true] {
        let (mut hand, mut a) = family();
        if goes_on {
            let its = hand.started_by(&mut a.who, reads());
            hand.is_done(its.agent, "Done.");
            hand.is_kept(its.agent);
            assert_eq!(hand.ends(a.agent).len(), 1);
            assert_eq!(hand.asks(resume(its.agent)), Pending);
        } else {
            assert_eq!(hand.said(&mut a.who, reads()), Pending);
        }
        hand.looked();
        hand.desk.holder(|holder| holder.reads_all());
        if !goes_on {
            hand.again(Ends::Killed);
        }
        hand.fails();
        assert!(matches!(&hand.ends(a.agent)[..], [(_, Outcome::Failed(_))]), "{goes_on}");
        hand.desk.later(Duration::from_secs(60));
        assert_eq!(hand.news(a.agent), []);
    }
}

// ---- how many

#[test]
pub(crate) fn peer_tabs_are_limited_per_owner_not_over_a_lifetime() {
    let (mut hand, mut a) = family();
    let session = hand.talks().session;
    let peer = || AgentStart { profile: Some(line("researcher")), ..start(session) };
    for _ in 0..33 {
        let it = hand.started_by(&mut a.who, peer());
        hand.exits(it.agent);
        let close = TabClose { tab: it.tab.unwrap(), comments: None, unsaved: None };
        assert_eq!(hand.said(&mut a.who, close), Done);
    }
    let mut b = starter(&mut hand);
    for _ in 0..16 {
        hand.started_by(&mut a.who, peer());
    }
    assert_eq!(hand.said(&mut a.who, peer()), Refused(ErrorCode::QueueFull));
    hand.started_by(&mut b.who, peer());
}

#[test]
pub(crate) fn sixteen_work_at_once_for_one_and_the_refusal_names_them() {
    let (mut hand, mut a) = family();
    let all: Vec<_> = (0..CHILDREN_MAX).map(|_| hand.started_by(&mut a.who, reads()).agent).collect();
    hand.desk.asks(&mut a.who, reads());
    let said = format!("{:?}", hand.desk.hears(&mut a.who));
    assert!(said.contains("QueueFull") && all.iter().all(|agent| said.contains(&format!("{agent},")) || said.contains(&format!("{agent}."))), "{said}");
    // The whole tree has sixteen, not each in it.
    hand.may_start_agents(all[2]);
    let mut below = hand.of(all[2], children::session_of(hand.desk.model(), all[2]), None);
    assert_eq!(hand.said(&mut below, reads()), Refused(ErrorCode::QueueFull));
    // Those of others don't count, and neither do the tabs that it opens.
    let mut b = starter(&mut hand);
    hand.started_by(&mut b.who, reads());
    let tab = hand.started_by(&mut a.who, start(None));
    assert!(tab.tab.is_some());
    // Of one that whoever asks isn't shown they hear only that there are so many.
    on_another_account(&mut hand, all[1]);
    hand.desk.asks(&mut a.who, reads());
    let said = format!("{:?}", hand.desk.hears(&mut a.who));
    assert!(said.contains("16 agents") && !said.contains(&format!("{},", all[1])) && said.contains(&all[2].to_string()), "{said}");
    // One that has ended makes room, and isn't one more when it goes on.
    hand.is_done(all[0], "Done.");
    let next = hand.started_by(&mut a.who, reads());
    assert_eq!(hand.said(&mut a.who, resume(all[0])), Refused(ErrorCode::QueueFull));
    hand.is_done(next.agent, "Done.");
    hand.is_kept(all[0]);
    assert_eq!(hand.said(&mut a.who, resume(all[0])), Pending);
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
    assert_eq!(hand.desk.model()[Sessions].children.len(), 1, "nothing is left of it");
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
    hand.desk.does(|cx| cx.tell(terminal::News::Typed { child: typed, by: Caller::UserHere {}, sent_off: None }));
    hand.started_by(&mut a.who, child());
}
#[test]
fn a_checkout_is_the_same_however_deep_and_another_one_isnt() {
    let mut hand = Hand::new();
    let [site] = workspace::testing::projects(&mut hand.desk, ["/w/site"]);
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
/// Its holder is gone, before or after it said that it runs. It has its checkout and its place, and its starter hears once that nobody can tell.
/// It has its checkout also once that starter's tab is closed.
#[test]
fn one_that_may_run_has_its_checkout() {
    for is_known in [false, true] {
        let (mut hand, mut a) = family();
        assert_eq!(hand.said(&mut a.who, keyed(child(), "one")), Pending);
        hand.looked();
        hand.desk.holder(|holder| holder.reads_all());
        let program = hand.desk.there.0.borrow().holder.starting()[0];
        hand.desk.there.0.borrow_mut().holder.begins(program);
        if is_known {
            hand.desk.holder(|holder| vec![holder.says(program)]);
        }
        hand.desk.holder_dies();
        // (and the end that Deckhand gives it can't be seen)
        hand.desk.attaches();
        hand.desk.later(Duration::from_millis(10));
        let agent = *hand.desk.model()[Sessions].children.iter().next().expect("it has its row").0;
        assert_eq!(hand.desk.answer(&mut a.who), finished(Done), "it is starting, as far as anybody knows");
        assert_eq!(launch::may_run(hand.desk.model(), program), if is_known { MayRun::Yes } else { MayRun::NobodyKnows });
        assert_eq!(hand.said(&mut a.who, child()), Pending);
        hand.looked();
        assert_eq!(hand.desk.answer(&mut a.who), finished(Refused(ErrorCode::Busy)), "{is_known}");
        // By its name it is found, and isn't started twice.
        hand.desk.asks(&mut a.who, keyed(child(), "one"));
        assert_eq!(hand.desk.reply::<AgentStart>(&mut a.who).agent, agent);
        hand.desk.later(RESULT_WAIT);
        assert!(matches!(&hand.ends(a.agent)[..], [(it, Outcome::Lost(_))] if *it == agent), "{is_known}");
        hand.desk.later(Duration::from_secs(60));
        assert_eq!(hand.news(a.agent), []);
        let asked = hand.asks(TabClose { tab: a.tab, comments: None, unsaved: None });
        if matches!(asked, Asks(..)) {
            hand.agrees(asked);
        }
        assert!(!is_there(hand.desk.model(), agent) && hand.desk.there.0.borrow().holder.ran.iter().any(|it| it.key == program && it.runs));
        let mut b = starter(&mut hand);
        assert_eq!(hand.said(&mut b.who, child()), Pending);
        hand.looked();
        assert_eq!(hand.desk.answer(&mut b.who), finished(Refused(ErrorCode::Busy)), "{is_known}");
    }
}

// ---- who may what

/// Whoever started it, and the user. **Nobody else has it do anything:** no other agent, none that works beside it, and not itself.
#[test]
fn only_its_starter_and_the_user_handle_it() {
    let (mut hand, mut a) = family();
    let (its, beside) = (hand.started_by(&mut a.who, child()), hand.started_by(&mut a.who, reads()));
    let mut others = [starter(&mut hand).who, hand.of(beside.agent, beside.session, None), hand.of(its.agent, its.session, None)];
    hand.handles_all();
    let by_conversation = |hand: &Hand| {
        let conversation = ConversationId::named(&hand.conversation(its.agent)).unwrap();
        AgentResume { what: Ended::Conversation(EndedConversation { conversation, session: None, account: None }), ..resume(its.agent) }
    };
    for ended in [false, true] {
        if ended {
            hand.is_done(its.agent, "Done.");
            hand.is_kept(its.agent);
        }
        for (n, who) in others.iter_mut().enumerate() {
            let why = if n == 2 { ErrorCode::NotNow } else { ErrorCode::UserOnly };
            let told = AgentResume { prompt: Some(text("Do this instead")), ..resume(its.agent) };
            let anew = AgentResume { anew: Some(true), ..resume(its.agent) };
            let all: [Command; 6] =
                [AgentStop { agent: AgentRef::Agent(its.agent) }.into(), restart(its.agent).into(), resume(its.agent).into(), told.into(), anew.into(), by_conversation(&hand).into()];
            for command in all {
                assert_eq!(hand.said(who, command.clone()), Refused(why), "{n}: {command:?}");
            }
        }
    }
    // To have it go on is to tell it something, also if nobody says with which words.
    hand.desk.does(|cx| activity::mute(cx, its.agent, true));
    for goes in [resume(its.agent), AgentResume { anew: Some(true), ..resume(its.agent) }, by_conversation(&hand)] {
        assert_eq!(hand.said(&mut a.who, goes), Refused(ErrorCode::Muted));
    }
    hand.desk.does(|cx| activity::mute(cx, its.agent, false));
    assert_eq!(hand.said(&mut a.who, resume(its.agent)), Pending);
}
/// A newer core has written more of it than this one can read. It is one that works for another agent all the same.
#[test]
fn one_whose_row_cant_be_read_is_no_less_careful_with() {
    let (mut hand, mut a) = family();
    let its = hand.started_by(&mut a.who, child());
    let long = "All of them are good. ".repeat(1_000);
    let gave = hand.started_by(&mut a.who, reads());
    hand.works(gave.agent);
    hand.gives(gave.agent, &long);
    hand.files_are_done();
    hand.exits(gave.agent);
    let news = hand.news(a.agent);
    let [NewsItem::Agent(AgentNews { result_file: Some(file), .. })] = &news[..] else { panic!("{news:?}") };
    // (what it is for nobody could tell it again. So it isn't started again either, also if that was wanted before)
    hand.works(its.agent);
    hand.is_kept(its.agent);
    let again = || AgentRestart { losing_work: Some(true), ..restart(its.agent) };
    assert_eq!(hand.asks(again()), Done);
    hand.cant_read(gave.agent);
    hand.cant_read(its.agent);
    hand.desk.later(Duration::from_secs(60));
    assert_eq!((hand.waits(its.agent), hand.is_looking()), (None, false));
    assert_eq!(hand.asks(again()), Refused(ErrorCode::CoreOutdated));
    assert!(hand.has(its.agent) && !hand.is_looking() && !hand.desk.is_at_work("End("));
    let mut child_of_it = hand.of(its.agent, its.session, None);
    assert_eq!(hand.said(&mut child_of_it, reads()), Refused(ErrorCode::GivenLess));
    a.who = hand.of(a.agent, its.session, Some(a.tab));
    assert_eq!(hand.said(&mut a.who, resume(gave.agent)), Refused(ErrorCode::CoreOutdated));
    assert_eq!(hand.said(&mut a.who, child()), Pending);
    hand.looked();
    assert_eq!(hand.desk.answer(&mut a.who), finished(Refused(ErrorCode::Busy)));
    let has_file = |hand: &Hand| hand.desk.there.0.borrow().files.get(file.as_str()).is_some();
    let short = hand.started_by(&mut a.who, reads());
    hand.files_are_done();
    assert!(has_file(&hand) && hand.has(short.agent));
    // It ends with its starter's tab.
    let asked = hand.asks(TabClose { tab: a.tab, comments: None, unsaved: None });
    let Asks(_, words, _) = &asked else { panic!("{asked:?}") };
    assert!(words.contains("2 agents that it started are at work"), "{words}");
    hand.agrees(asked);
    hand.all_end();
    hand.files_are_done();
    assert!(!is_there(hand.desk.model(), its.agent) && !hand.desk.there.0.borrow().holder.ran.iter().any(|it| it.runs && it.launch.role == Role::Stdio) && !has_file(&hand));
}
/// Its end is told by the next core that can read it: this one doesn't know what is still to be told, so it lets go of nothing.
#[test]
fn the_end_of_one_that_cant_be_read_waits_for_whoever_can() {
    let (mut hand, mut a) = family();
    let its = hand.started_by(&mut a.who, reads());
    hand.works(its.agent);
    hand.gives(its.agent, "All of them are good.");
    let puts = |hand: &Hand, row: (String, String), it: String| hand.desk.there.0.borrow_mut().store.insert(row, it).unwrap();
    let rows = ["agents", "agent_children"].map(|table| (table.to_string(), format!("\"{}\"", its.agent)));
    let before = rows.clone().map(|row| puts(&hand, row, r#"{"newer":true}"#.into()));
    hand.again(Ends::Killed);
    assert!(activity::does(hand.desk.model(), its.agent).is_none());
    hand.exits(its.agent);
    hand.desk.holder(|holder| holder.reads_all());
    rows.into_iter().zip(before).for_each(|(row, it)| _ = puts(&hand, row, it));
    hand.again(Ends::Killed);
    hand.desk.later(RESULT_WAIT);
    assert_eq!(hand.results(a.agent), [(its.agent, Some("All of them are good.".into()), None)]);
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
            if in_between {
                // (one that waits for its quota is no other)
                hand.says(its.agent, json!([{ "fact": "quota_exhausted" }]));
                assert!(matches!(activity::does(hand.desk.model(), its.agent), Some((ActivityState::Parked(_), _))));
            }
            match how {
                Leaves::Closed => {
                    let asked = hand.asks(TabClose { tab: a.tab, comments: None, unsaved: None });
                    let Asks(_, words, _) = &asked else { panic!("{asked:?}") };
                    assert!(words.contains("An agent that it started is at work"), "{words}");
                    hand.agrees(asked);
                    // (its tab goes once its own program has ended)
                    hand.exits(a.agent);
                }
                Leaves::Clear => {
                    hand.clears(a.agent, "conv_other");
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
            assert_eq!((is_there(hand.desk.model(), its.agent), hand.desk.model()[Sessions].children.len()), (is_kept, usize::from(is_kept)), "{how:?}");
            if is_kept {
                let all = hand.ends(a.agent);
                let [(agent, outcome)] = &all[..] else { panic!("{all:?}") };
                assert_eq!((*agent, stopped(outcome)), (its.agent, Some((Caller::UserHere {}, Some(children::STARTER_STOPPED.into())))));
            }
        }
    }
}
/// What it had them do was for the conversation before: also one whose folder is only looked for yet, and one that hasn't ended yet and is
/// called like the next. Nor is a folder looked for any more for one that is stopped.
#[test]
fn whoever_begins_anew_has_none_of_those_before() {
    let mut hand = Hand::new();
    let [site] = workspace::testing::projects(&mut hand.desk, ["/w/site"]);
    hand.window = looks(&mut hand.desk);
    hand.desk.there.0.borrow().files.folder("/w/site/docs");
    let mut a = starter_in(&mut hand, AgentStart { place: AgentPlace::Session(AsSession { project: Some(site) }), ..start(None) });
    let old = hand.started_by(&mut a.who, keyed(reads(), "tests"));
    hand.works(old.agent);
    let in_folder = || AgentStart { folder: Some(serde_json::from_value(json!("/w/site/docs")).unwrap()), ..reads() };
    assert_eq!(hand.said(&mut a.who, in_folder()), Pending);
    hand.clears(a.agent, "conv_other");
    assert_eq!(hand.desk.answer(&mut a.who), finished(Refused(ErrorCode::Cancelled)));
    assert_eq!(hand.said(&mut a.who, keyed(reads(), "tests")), Pending, "the one before is still ending");
    hand.looked();
    let ran = hand.runs();
    let children = &hand.desk.model()[Sessions].children;
    assert_eq!((children.len(), children.iter().any(|(agent, _)| hand.child(*agent) == ran)), (2, true));
    hand.desk.hears(&mut a.who);
    assert_eq!(hand.said(&mut a.who, in_folder()), Pending);
    let asked = hand.asks(AgentStop { agent: AgentRef::Agent(a.agent) });
    hand.agrees(asked);
    assert_eq!(hand.desk.answer(&mut a.who), finished(Refused(ErrorCode::Cancelled)));
}
/// Also what one started that has ended since, if its profile lets it start some.
#[test]
fn a_tree_ends_with_whoever_is_at_its_top() {
    let (mut hand, mut a) = family();
    let its = hand.started_by(&mut a.who, reads());
    hand.may_start_agents(its.agent);
    let mut who = hand.of(its.agent, its.session, None);
    let below = hand.started_by(&mut who, reads());
    hand.works(below.agent);
    hand.is_done(its.agent, "My part is done.");
    let asked = hand.asks(AgentStop { agent: AgentRef::Agent(a.agent) });
    let Asks(_, words, _) = &asked else { panic!("{asked:?}") };
    assert!(words.contains("An agent that it started is at work"), "{words}");
    hand.agrees(asked);
    hand.all_end();
    assert!(!hand.runs_still(below.agent) && !hand.runs_still(its.agent));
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
    assert!(*agent == its.agent && why.contains("360 min at work"), "{why}");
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

/// The user sets their clock, or the lid was closed for the night, and a new core begins: that is no time at work.
#[test]
fn only_time_awake_counts_whoever_counts_it() {
    const HOUR: Duration = Duration::from_secs(3600);
    let (mut hand, mut a) = family();
    let its = hand.started_by(&mut a.who, child());
    hand.works(its.agent);
    hand.desk.later(3 * HOUR);
    for hours in [9_i64, -20] {
        hand.desk.there.0.borrow_mut().wall += hours * 3_600_000;
        hand.again(Ends::Killed);
        hand.works(its.agent);
        hand.desk.later(HOUR);
        assert!(!hand.desk.is_at_work("End("), "{hours}");
    }
    hand.desk.later(HOUR + Duration::from_secs(1));
    assert!(hand.desk.is_at_work("End("), "it was at work for 6 h");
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

    let prompt = |hand: &Hand| hand.desk.model()[Sessions].first.get(&its.agent).map(|it| it.as_str().to_string());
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

/// It is another conversation: what the one before was still to be told isn't for it, nor does anybody work for it who did for that one. And
/// it runs on the model that it had first, though whoever started it has another one by now.
#[test]
fn anew_is_as_it_was_at_first() {
    for model in [None, Some(line("inherit"))] {
        let (mut hand, mut a) = family();
        hand.says(a.agent, json!([{ "fact": "model", "model": "large" }]));
        let its = hand.started_by(&mut a.who, AgentStart { model, ..reads() });
        let has_model = |hand: &Hand, model: &str| hand.argv().windows(2).any(|two| two == ["--model", model]);
        assert!(has_model(&hand, "large"));
        hand.works(its.agent);
        hand.may_start_agents(its.agent);
        let mut who = hand.of(its.agent, its.session, None);
        let below = hand.started_by(&mut who, reads());
        hand.works(below.agent);
        let about = NewsItem::Time(deckhand_protocol::agent::TimeNews {});
        hand.desk.does(|cx| activity::tell(cx, its.agent, about, activity::Voice::Wakes));
        hand.is_done(its.agent, "Done.");
        hand.says(a.agent, json!([{ "fact": "model", "model": "small" }]));
        assert_eq!(hand.said(&mut a.who, AgentResume { anew: Some(true), ..resume(its.agent) }), Pending);
        hand.looked();
        hand.runs();
        assert!(has_model(&hand, "large"));
        hand.works(its.agent);
        hand.all_end();
        assert_eq!((hand.news(its.agent), hand.runs_still(below.agent), hand.runs_still(its.agent)), (vec![], false, true));
    }
}

// ---- a long result

/// Each run has a file of its own, which is there before anybody hears of it: also if its program is over before what it gave is read.
#[test]
fn each_long_result_is_whole_in_its_own_file() {
    let (mut hand, mut a) = family();
    let all = ["The first. ", "The second. "].map(|it| it.repeat(1_000));
    let its = hand.started_by(&mut a.who, reads());
    hand.turn(a.agent, true);
    for (n, long) in all.iter().enumerate() {
        if n == 1 {
            assert_eq!(hand.said(&mut a.who, resume(its.agent)), Pending);
            hand.looked();
            hand.runs();
            assert_eq!(hand.desk.answer(&mut a.who), finished(Done));
        }
        hand.works(its.agent);
        if n == 1 {
            hand.exits(its.agent);
            hand.gives(its.agent, long);
        } else {
            hand.gives(its.agent, long);
            hand.exits(its.agent);
        }
        hand.is_kept(its.agent);
        hand.files_are_done();
    }
    hand.turn(a.agent, false);
    // (they don't fit into one answer)
    for long in &all {
        let told = hand.results(a.agent);
        assert!(matches!(&told[..], [(agent, Some(_), Some(file))] if *agent == its.agent && file == long), "{}", told.len());
    }

    // It is waited for, and not for ever. Then there is none, and that is said.
    let short = |hand: &mut Hand, a: &mut Starter| {
        let its = hand.started_by(&mut a.who, reads());
        hand.is_done(its.agent, &all[0]);
        its.agent
    };
    let late = short(&mut hand, &mut a);
    assert_eq!(hand.news(a.agent), [], "it is being written");
    hand.desk.later(RESULT_WAIT);
    assert!(matches!(&hand.results(a.agent)[..], [(agent, Some(_), None)] if *agent == late));
    // A core ends in between: the next one writes it.
    let next = short(&mut hand, &mut a);
    hand.again(Ends::Killed);
    hand.files_are_done();
    assert_eq!(hand.results(a.agent).into_iter().map(|(agent, _, file)| (agent, file)).collect::<Vec<_>>(), [(next, Some(all[0].clone()))]);
}

/// As long as its file is being written it hasn't ended for anybody. So nobody begins its next run: whoever wants that hears so, and a restart waits.
#[test]
fn its_next_run_begins_once_the_last_result_is_there() {
    let (mut hand, mut a) = family();
    let its = hand.started_by(&mut a.who, reads());
    let is_told = |hand: &mut Hand, long: &String| {
        hand.files_are_done();
        let all = hand.results(a.agent);
        assert!(matches!(&all[..], [(agent, Some(_), Some(file))] if *agent == its.agent && file == long), "{}", all.len());
    };
    let long = "The first. ".repeat(1_000);
    hand.is_done(its.agent, &long);
    hand.is_kept(its.agent);
    assert_eq!(hand.said(&mut a.who, resume(its.agent)), Refused(ErrorCode::StillRunning));
    is_told(&mut hand, &long);
    assert_eq!(hand.said(&mut a.who, resume(its.agent)), Pending);
    hand.looked();
    hand.runs();
    // It ends for the restart, or by itself while its program is still looked for.
    for by_itself in [false, true] {
        let long = format!("By itself: {by_itself}. ").repeat(1_000);
        hand.works(its.agent);
        assert_eq!(hand.asks(AgentRestart { losing_work: Some(true), ..restart(its.agent) }), Done);
        hand.gives(its.agent, &long);
        if by_itself {
            hand.exits(its.agent);
        }
        hand.looked();
        if !by_itself {
            hand.ends_as_told();
        }
        assert!(!hand.is_looking() && hand.desk.there.0.borrow().holder.starting().is_empty(), "{by_itself}");
        is_told(&mut hand, &long);
        hand.desk.later(Duration::ZERO);
        hand.looked();
        hand.runs();
    }
}
/// Its record goes while it is written, and the folder is removed first. The file doesn't stay for that.
#[test]
fn a_file_that_comes_after_its_folder_went_goes_too() {
    let (mut hand, mut a) = family();
    let its = hand.started_by(&mut a.who, reads());
    hand.is_done(its.agent, &"The first. ".repeat(1_000));
    let asked = hand.asks(TabClose { tab: a.tab, comments: None, unsaved: None });
    if matches!(asked, Asks(..)) {
        hand.agrees(asked);
    }
    hand.exits(a.agent);
    hand.desk.later(RESULT_WAIT);
    hand.desk.works(&format!("Results(Place(…/{}", its.agent));
    hand.files_are_done();
    assert!(!hand.desk.there.0.borrow().files.all().iter().any(|(path, ..)| path.to_string_lossy().contains("/results/")));
}

#[test]
pub(crate) fn a_long_result_is_whole_in_a_file_that_goes_with_its_record() {
    let (mut hand, mut a) = family();
    let long = "All of them are good. ".repeat(20_000);
    let at = |agent: AgentId| format!("/home/ada/.local/share/deckhand/v2/results/{agent}");
    let status = |hand: &mut Hand, a: &mut Starter, agent| {
        hand.desk.asks(&mut a.who, AgentStatus { agent: AgentRef::Agent(agent), tail: None });
        hand.desk.reply::<AgentStatus>(&mut a.who)
    };
    let its = hand.started_by(&mut a.who, child());
    hand.works(its.agent);
    hand.gives(its.agent, &long);
    hand.files_are_done();
    hand.exits(its.agent);
    let all = hand.news(a.agent);
    let [NewsItem::Agent(AgentNews { result: Some(result), result_file: Some(file), .. })] = &all[..] else { panic!("{all:?}") };
    let (text, mode) = {
        let world = hand.desk.there.0.borrow();
        (world.files.get(file.as_str()).unwrap(), world.files.thing(file.as_str()).unwrap().mode & 0o777)
    };
    assert_eq!((String::from_utf8(text).unwrap(), mode), (long.clone(), 0o600));
    assert!(result.as_str().len() < 8 << 10 && file.as_str().starts_with(&at(its.agent)), "{file:?}");
    // An answer has room for more of it, and not for all.
    let said = status(&mut hand, &mut a, its.agent);
    let most = said.result.unwrap();
    assert!((200 << 10..=256 << 10).contains(&most.as_str().len()) && most.as_str().contains("result_file"), "{}", most.as_str().len());
    assert_eq!(said.result_file.as_ref(), Some(file));

    // It goes with its record, also if a core ends in between. No other does.
    let mut b = starter(&mut hand);
    let other = hand.started_by(&mut b.who, reads());
    hand.is_done(other.agent, &long);
    hand.files_are_done();
    let asked = hand.asks(TabClose { tab: a.tab, comments: None, unsaved: None });
    if matches!(asked, Asks(..)) {
        hand.agrees(asked);
    }
    assert!(!is_there(hand.desk.model(), its.agent));
    hand.again(Ends::Killed);
    hand.files_are_done();
    let has = |agent| hand.desk.there.0.borrow().files.thing(at(agent)).is_some();
    assert_eq!((has(its.agent), has(other.agent)), (false, true));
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
    /// What the holder was told to start runs, and it hasn't said so yet.
    Unheard,
    /// The files of results are written.
    Files,
    /// So many seconds in which nobody answers anything.
    Time(u64),
}
/// **What the promise says, and nothing else,** for each run by its launch. Which there were it reads from the drive, what each gave from there, too,
/// and what became of them from the made-up holder.
#[derive(Default)]
struct Judge {
    /// The programs that each was started with, in order.
    runs: BTreeMap<AgentId, Vec<ChildKey>>,
    /// For whom each is, and for which conversation of theirs.
    starters: BTreeMap<AgentId, (AgentId, Option<ConversationId>)>,
    /// The result of each that gave one. No two are the same.
    gave: BTreeMap<ChildKey, String>,
    gives: u32,
    /// How often its starter heard that it ended, also as the answer to a start that they waited for.
    heard: BTreeMap<ChildKey, usize>,
    /// As much of `heard` as was stored, and as is on the drive. On a full disk, or with the power, the rest can be lost, and is told `again` then.
    stored: BTreeMap<ChildKey, usize>,
    safe: BTreeMap<ChildKey, usize>,
    again: BTreeMap<ChildKey, usize>,
    /// Whoever waits for a start, of whom, and how many runs that one had before.
    waits: Vec<(Someone, AgentId, usize)>,
    /// Their holder went before it said which process they are, or that there is none. Nobody can end them.
    unknown: BTreeSet<ChildKey>,
    /// The holder that they had is gone, so nobody has to know how they ended. (And the next one is told to end them.)
    unseen: BTreeSet<ChildKey>,
    /// Those that were to be ended.
    stopped: BTreeSet<ChildKey>,
    /// Since when each long result waits for its file, and those that may go without: the disk was full then, or the time over, or the power went.
    writes: BTreeMap<String, u64>,
    unfiled: BTreeSet<String>,
    talks: u32,
}
fn many(all: &BTreeMap<ChildKey, usize>, run: ChildKey) -> usize {
    all.get(&run).copied().unwrap_or_default()
}
fn talk_of(model: &Model, agent: AgentId) -> Option<ConversationId> {
    harness::started(model, agent)?.conversation.clone()
}
impl Judge {
    fn whose(&self, run: ChildKey) -> Option<AgentId> {
        self.runs.iter().find(|(_, runs)| runs.contains(&run)).map(|(agent, _)| *agent)
    }
    fn reads(&mut self, store: &BTreeMap<(String, String), String>) {
        for ((_, child), row) in store.iter().filter(|((table, _), _)| table == "starts") {
            if let Owner::Agent(agent) = serde_json::from_str::<launch::Start>(row).unwrap().owner {
                let (runs, child) = (self.runs.entry(agent).or_default(), ChildKey::new(child.parse().unwrap()).unwrap());
                if !runs.contains(&child) {
                    runs.push(child);
                }
            }
        }
        self.stopped.extend(store.keys().filter(|(table, _)| table == "to_end").map(|(_, child)| ChildKey::new(child.parse().unwrap()).unwrap()));
        for ((_, agent), text) in store.iter().filter(|((table, _), _)| table == "agent_results") {
            // (it goes with the next start)
            if let Some(run) = self.runs.get(&serde_json::from_str(agent).unwrap()).and_then(|runs| runs.last()) {
                self.gave.insert(*run, serde_json::from_str(text).unwrap());
            }
        }
    }
    /// The core has just ended.
    fn dies(&mut self, hand: &Hand) {
        let world = hand.desk.there.0.borrow();
        self.waits.clear();
        self.starters.clear();
        let kept = if world.loses_power { &self.safe } else { &self.stored };
        for (run, heard) in &self.heard {
            *self.again.entry(*run).or_default() += heard - many(kept, *run);
        }
        if world.loses_power {
            // (what it gave can be lost, too, if nobody had heard of it for certain)
            self.gave.retain(|run, _| many(&self.safe, *run) > 0);
        }
        self.reads(if world.loses_power { &world.on_drive } else { &world.store });
        // (the next core writes it anew, if it has to)
        self.writes = self.gave.values().map(|gave| (gave.clone(), world.now)).collect();
        if world.loses_power {
            self.unseen.extend(self.runs.values().flatten());
        }
    }
    /// **One with a result is done.** Only without one it was stopped, or failed, or nobody knows: as the holder saw it.
    fn is_so(&self, hand: &Hand, run: ChildKey, outcome: &Outcome) -> bool {
        let code = hand.desk.there.0.borrow().holder.ran.iter().find(|it| it.key == run).map(|it| it.code);
        let (gave, stopped) = (self.gave.contains_key(&run), self.stopped.contains(&run));
        match outcome {
            Outcome::Done(_) => gave,
            Outcome::Stopped(_) => !gave && stopped,
            Outcome::Failed(_) => !gave && !stopped && code != Some(None),
            Outcome::Lost(_) => !gave && (self.unseen.contains(&run) || !stopped && code == Some(None)),
        }
    }
    /// **This run is over, and its starter hears that:** once, and with what this one gave.
    fn hears(&mut self, hand: &Hand, starter: AgentId, news: &AgentNews, file: Option<String>) {
        let ActivityState::Exited(is) = &news.activity else { panic!("{news:?}") };
        let begins = |text: &str| text.split_once(". ").map_or(text.to_string(), |it| it.0.into());
        let runs = self.runs.get(&news.agent).cloned().unwrap_or_default();
        let may_hear = |run: &ChildKey| many(&self.heard, *run) < 1 + many(&self.again, *run);
        let of_it = news.result.as_ref().map(|it| begins(it.as_str()));
        let run = match &of_it {
            Some(text) => self.gave.iter().find(|(_, gave)| begins(gave) == *text).map(|(run, _)| *run).filter(|run| runs.contains(run) && may_hear(run)),
            // (one of which they haven't heard comes before one of which they can hear again)
            None => {
                let mut all: Vec<_> = runs.iter().copied().filter(|run| !self.gave.contains_key(run) && may_hear(run)).collect();
                all.sort_by_key(|run| many(&self.heard, *run) > 0);
                all.iter().copied().find(|run| many(&self.heard, *run) > 0 && self.is_so(hand, *run, &is.outcome)).filter(|_| !self.is_so(hand, all[0], &is.outcome)).or(all.first().copied())
            }
        };
        let run = run.unwrap_or_else(|| panic!("{starter} hears of an end of {} that wasn't one, or once more: {news:?}", news.agent));
        assert!(file.as_ref().is_none_or(|file| Some(file) == self.gave.get(&run)), "the file is that of another run");
        assert!(file.is_some() || self.gave.get(&run).is_none_or(|gave| gave.len() < 1_000 || self.unfiled.contains(gave)), "{run:?} has a file, and its starter isn't told");
        assert!(self.is_so(hand, run, &is.outcome), "{run:?} didn't end like this: {:?}", is.outcome);
        *self.heard.entry(run).or_default() += 1;
    }
    fn holder_dies(&mut self, hand: &Hand) {
        self.unseen.extend(self.runs.values().flatten());
        let world = hand.desk.there.0.borrow();
        let is_known = |table: &str, row: &str| if table == "starts" { !matches!(serde_json::from_str::<launch::Start>(row).unwrap().how, How::Sent | How::Starts) } else { row.contains("\"pid\"") };
        let all = world.store.iter().filter(|((table, _), row)| ["starts", "to_end"].contains(&&**table) && !is_known(table, row));
        self.unknown.extend(all.map(|((_, child), _)| ChildKey::new(child.parse().unwrap()).unwrap()));
    }
    fn sees_files(&mut self, hand: &Hand) {
        let world = hand.desk.there.0.borrow();
        let all = world.files.all();
        for gave in self.gave.values().filter(|gave| gave.len() > 1_000) {
            let since = *self.writes.entry(gave.clone()).or_insert(world.now);
            let is_late = world.trouble.is_some() || u128::from(world.now - since) >= RESULT_WAIT.as_millis();
            if is_late && !all.iter().any(|(.., text)| text == gave.as_bytes()) {
                self.unfiled.insert(gave.clone());
            }
        }
    }
    fn looks(&mut self, hand: &mut Hand) {
        self.reads(&hand.desk.there.0.borrow().store);
        self.sees_files(hand);
        let model = hand.desk.model();
        for (agent, _) in model[Sessions].children.iter() {
            if let Some(starter) = activity::starter(model, *agent) {
                self.starters.entry(*agent).or_insert_with(|| (starter, talk_of(model, starter)));
            }
            // It may never do more than its starter may at that moment.
            if let (Some(starter), Some(its)) = (activity::starter(model, *agent), policy::rights_of(model, agent)) {
                let most = &policy::rights_of(model, &starter).expect("one that may nothing has nobody who may something").bounds;
                assert_eq!(its.bounds.both(most), its.bounds, "{agent} may more than {starter}");
            }
        }
        {
            let world = hand.desk.there.0.borrow();
            let running: Vec<_> = world.holder.ran.iter().filter(|it| it.runs && matches!(it.launch.role, Role::Stdio)).collect();
            // (whoever has one go on of which nobody can tell whether it runs has agreed to that)
            let writers: BTreeSet<_> = running.iter().filter(|it| !it.launch.argv.contains(&"--read-only".into())).map(|it| self.whose(it.key)).collect();
            assert!(writers.len() <= 1, "all are in one checkout, and these write there at once: {writers:?}");
            assert!(running.len() <= CHILDREN_MAX || model[Sessions].tabs.iter().count() > 1, "{} work for one", running.len());
        }
        self.waits.retain_mut(|(who, agent, before)| {
            let is_over = |it: Heard| if let Heard::Finished(how) = it { Some(*how) } else { None };
            let Some(how) = hand.desk.heard(who).into_iter().find_map(is_over) else { return true };
            // (that it was cancelled, that nobody knows, or that nothing can be stored is no end yet: that comes, too)
            let run = self.runs.get(agent).and_then(|runs| runs.get(*before)).filter(|_| !matches!(how, Done | Refused(ErrorCode::Cancelled | ErrorCode::Interrupted | ErrorCode::DiskFull)));
            run.into_iter().for_each(|run| *self.heard.entry(*run).or_default() += 1);
            false
        });
        // (on a full disk nobody is told anything. And how far the core gets with telling is none of the steps)
        if hand.desk.there.0.borrow().trouble.is_some() {
            return;
        }
        let lives = hand.desk.there.0.borrow_mut().lives.take();
        for starter in hand.talkers() {
            for news in hand.ended(starter) {
                let file = news.result_file.as_ref().map(|at| String::from_utf8(hand.desk.there.0.borrow().files.get(at.as_str()).expect("it is there")).unwrap());
                self.hears(hand, starter, &news, file);
            }
        }
        let mut world = hand.desk.there.0.borrow_mut();
        world.lives = lives;
        self.stored = self.heard.clone();
        if world.store == world.on_drive {
            self.safe = self.heard.clone();
        }
    }
    fn at_rest(&self, hand: &Hand) {
        let (model, world) = (hand.desk.model(), hand.desk.there.0.borrow());
        let mut keys = BTreeSet::new();
        for (agent, its) in model[Sessions].children.iter() {
            // (only the name of one that surely never ran is free again)
            let has_name = its.its.key.is_some() && (harness::started(model, *agent).is_some() || children::runs(model, *agent));
            assert!(!has_name || keys.insert((its.its.whose, its.its.key.clone())), "two are called the same");
            assert!(activity::starter(model, *agent).is_some(), "{agent} is there for nobody");
        }
        // **Of each run that is over its starter has heard once,** also if nobody can tell whether it is, and if there is nothing left of it.
        let talkers = hand.talkers();
        for (agent, _) in self.starters.iter().filter(|(_, (starter, talk))| talkers.contains(starter) && talk_of(model, *starter) == *talk) {
            for run in &self.runs[agent] {
                let (heard, again) = (many(&self.heard, *run), many(&self.again, *run));
                let is_over = usize::from(!launch::runs_now(model, *run));
                assert!((is_over..=is_over + again).contains(&heard), "{run:?} of {agent} ended {is_over} times, and its starter heard {heard} ({again} can come twice)");
            }
        }
        // Whatever runs has a record, and nobody has two.
        let mut whose = BTreeSet::new();
        for it in world.holder.ran.iter().filter(|it| it.runs && !self.unknown.contains(&it.key)) {
            let owner = self.whose(it.key);
            assert!(owner.is_none_or(|agent| model[Sessions].has_child(agent) && whose.insert(agent)), "{owner:?} runs twice, or for nobody");
        }
        // And no row or start is left.
        let is_there = |agent: &AgentId| model[Sessions].has_child(*agent) || crate::sessions::agents::tab_of(model, *agent).is_some();
        let sessions = &model[Sessions];
        assert!(sessions.first.iter().map(|it| it.0).chain(sessions.tries.iter().map(|it| it.0)).all(is_there), "something is kept for nobody");
        assert!(sessions.going.is_empty() && sessions.later.iter().all(|(_, row)| !row.is_between()), "something still starts");
        for ((table, child), row) in world.store.iter().filter(|((table, _), _)| ["starts", "to_end"].contains(&&**table)) {
            let child = ChildKey::new(child.parse().unwrap()).unwrap();
            let is_its = table == "starts"
                && match serde_json::from_str::<launch::Start>(row).unwrap().owner {
                    Owner::Agent(agent) => is_there(&agent) && launch::may_run(model, child) != MayRun::No,
                    _ => true,
                };
            assert!(is_its || self.unknown.contains(&child), "{child:?} is over, and there is a row of it in {table}: {row}");
        }
    }
    /// Nor a file, at the latest once there is another core: what can't be removed that one tries once more.
    fn leaves_no_file(hand: &mut Hand) {
        hand.again(Ends::Killed);
        hand.files_are_done();
        let whose = |path: &std::path::Path| path.parent()?.ends_with("results").then(|| path.file_stem()?.to_str()?.parse::<AgentId>().ok())?;
        for (path, ..) in &hand.desk.there.0.borrow().files.all() {
            assert!(whose(path).is_none_or(|agent| hand.desk.model()[Sessions].has_child(agent)), "{path:?} is nobody's");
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
        hand.desk.holder(|holder| holder.unsaid().into_iter().map(|child| holder.says(child)).collect());
        for now in [Now::Looks, Now::Holder] {
            hand.steps(&mut agent, &mut asked, now, 0);
            hand.files_are_done();
            judge.looks(&mut hand);
        }
        hand.desk.later(Duration::from_secs(20));
        // (nobody is told in the middle of a turn that somebody has ended)
        for tab in hand.talkers() {
            if harness::started(hand.desk.model(), tab).is_some() && hand.speaks(tab) {
                hand.desk.later(Duration::from_millis(5));
                if harness::started(hand.desk.model(), tab).is_some() && hand.speaks(tab) {
                    hand.turn_now(tab, false);
                }
            }
        }
        judge.looks(&mut hand);
    }
    judge.at_rest(&hand);
    Judge::leaves_no_file(&mut hand);
}
impl Hand {
    /// Whoever has a tab.
    fn talkers(&self) -> Vec<AgentId> {
        self.desk.model()[Sessions].tabs.iter().filter_map(|(_, tab)| Some(tab.agent.as_ref()?.agent)).collect()
    }
    fn next_core(&mut self, agent: &mut Someone) {
        let loses_power = std::mem::take(&mut self.desk.there.0.borrow_mut().loses_power);
        self.again(if loses_power { Ends::PowerCut } else { Ends::Killed });
        let main = self.desk.model()[Sessions].tabs.iter().next().map(|(tab, row)| (row.agent.as_ref().unwrap().agent, Some(row.session), Some(*tab)));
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
            Goes::Fails => self.fails(),
            Goes::Unheard => {
                let holder = &mut desk.there.0.borrow_mut().holder;
                holder.reads_all();
                holder.starting().into_iter().for_each(|child| holder.begins(child));
            }
            Goes::Files => self.files_are_done(),
            Goes::Time(seconds) => desk.later(Duration::from_secs(seconds)),
            other => panic!("{other:?} isn't wrong"),
        }
    }
}
impl Hand {
    fn goes(&mut self, agent: &mut Someone, asked: &mut (Option<deckhand_protocol::id::RequestId>, Option<deckhand_protocol::id::RequestId>), judge: &mut Judge, step: Goes, which: u8) {
        let model = self.desk.model();
        let nth = usize::from(which) / 2;
        let tabs: Vec<_> = model[Sessions].tabs.iter().filter_map(|(id, row)| Some((*id, row.session, row.agent.as_ref()?.agent))).filter(|it| harness::started(model, it.2).is_some()).collect();
        let all: Vec<_> = model[Sessions].children.iter().map(|(agent, _)| *agent).filter(|agent| harness::started(model, *agent).is_some()).collect();
        let its = (!all.is_empty()).then(|| all[nth % all.len()]);
        let runs = its.filter(|it| self.desk.there.0.borrow().holder.running().contains(&self.child(*it)));
        let command: Command = match (step, its) {
            // (the last word on that `any_order` has)
            (Goes::Any(Now::Crashes), _) => return self.desk.there.0.borrow_mut().is_dead = true,
            // (whoever comes back gets a core that lives so long)
            (Goes::Any(Now::HangsUp), _) => {
                let lives = self.desk.there.0.borrow_mut().lives.take();
                self.steps(agent, asked, Now::HangsUp, which);
                return self.desk.there.0.borrow_mut().lives = lives;
            }
            (Goes::Any(now), _) => return self.steps(agent, asked, now, which),
            (Goes::Child { writes, keyed }, _) => {
                let start = if writes { child() } else { reads() };
                if keyed { keyed_as_one(start).into() } else { start.into() }
            }
            (Goes::Resumes { anew }, Some(it)) => AgentResume { anew: Some(anew), ..resume(it) }.into(),
            (Goes::Restarts, Some(it)) => restart(it).into(),
            (Goes::Stops, Some(it)) => AgentStop { agent: AgentRef::Agent(it) }.into(),
            (Goes::Works | Goes::Gives { .. }, _) => {
                judge.gives += 1;
                let fact = if let Goes::Gives { long } = step {
                    json!([{ "fact": "turn_ended", "how": "finished", "result": format!("Result {}. ", judge.gives).repeat(if long { 1_000 } else { 1 }) }])
                } else {
                    json!([{ "fact": "now", "turn": true, "running": [], "dialogs": [] }])
                };
                if let Some(it) = runs.filter(|it| self.speaks(*it)) {
                    self.desk.later(Duration::from_millis(5));
                    if harness::started(self.desk.model(), it).is_some() && self.speaks(it) {
                        self.says_now(it, fact);
                        self.is_kept(it);
                    }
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
                    self.desk.later(Duration::from_millis(5));
                    if harness::started(self.desk.model(), it).is_some() && self.speaks(it) {
                        judge.talks += 1;
                        self.clears_now(it, &format!("conv_other{}", judge.talks));
                    }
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
            let newest = |hand: &Self| hand.desk.model()[Sessions].children.iter().map(|it| *it.0).max();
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
        2 => proptest::sample::select(vec![Goes::HolderDies, Goes::Unheard]),
        2 => proptest::sample::select(vec![Goes::TurnsAway, Goes::Fails]),
        2 => proptest::sample::select(vec![6, 60, 7 * 3_600]).prop_map(Goes::Time),
    ];
    prop_oneof![
        5 => (flag(), flag()).prop_map(|(writes, keyed)| Goes::Child { writes, keyed }),
        3 => world.prop_map(Goes::Any),
        1 => flag().prop_map(|begins| Goes::Any(Now::Turn(begins))),
        6 => proptest::sample::select(vec![Now::Looks, Now::Holder]).prop_map(Goes::Any),
        2 => flag().prop_map(|anew| Goes::Resumes { anew }),
        6 => proptest::sample::select(vec![Goes::Restarts, Goes::Stops, Goes::Works, Goes::Works, Goes::Gives { long: false }, Goes::Gives { long: true }, Goes::Clears, Goes::Files]),
        3 => proptest::sample::select(vec![Goes::Exits(Some(0)), Goes::Exits(Some(1)), Goes::Exits(None), Goes::AllExit]),
        4 => wrong,
    ]
}
proptest! {
    // (each is a whole core)
    #![proptest_config(ProptestConfig { cases: ProptestConfig::default().cases / 8, max_shrink_iters: 2_000, ..ProptestConfig::default() })]
    #[test]
    fn whatever_comes_when_each_runs_for_somebody_and_ends_once(steps in proptest::collection::vec((goes(), any::<u8>()), 1..40)) {
        any_order(&steps);
    }
}
