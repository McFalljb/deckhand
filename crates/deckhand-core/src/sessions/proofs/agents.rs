//! Agents in tabs, as the user, a script and another agent start, end and start them again. The programs are the made-up holder's.

use std::time::Duration;

use deckhand_protocol::{
    activity::ActivityState,
    agent::{AgentRef, ConversationFact, Fact},
    caller::{AgentRole, Caller},
    command::{
        Command,
        agents::{
            AgentPlace, AgentReload, AgentReloadLater, AgentRestart, AgentResume, AgentSet, AgentSetReply, AgentStart, AgentStarted, AgentStop, AllAgents, AsSession, AsTab, ChangedAgents, Ended,
            EndedConversation, OfferKind, OneAgent,
        },
        desk::{ConfirmAccept, PolicySet, TabFocus},
    },
    message::{CoreMessage, Finished},
    policy::{Control, Level, PolicyChange, PolicyControl, PolicyPreset, PolicyReach, Reach},
    view::{AgentTab, TabShows},
    which,
};
use serde_json::json;

use super::*;
use crate::{
    activity,
    engine::{
        testing::{finished, for_script},
        tokens::{Gets, Token},
    },
    harness, launch,
    launch::MayRun,
    model::place::Place,
    policy::{self, StartedBy},
    workspace::Held,
};
use Heard::{Asks, Done, Pending, Refused};

const PROGRAM: &str = "/home/ada/bin/scripted";

struct Hand {
    desk: Desk,
    window: Someone,
}
impl Hand {
    fn new() -> Self {
        let mut desk = Desk::new();
        desk.attaches();
        {
            let world = desk.there.0.borrow();
            world.files.put(PROGRAM, "");
            world.files.mode(PROGRAM, 0o755);
        }
        desk.does(|cx| {
            cx.model.probe.set("keeps", "1");
        });
        let window = looks(&mut desk);
        let mut hand = Self { desk, window };
        hand.knows();
        hand
    }
    fn knows(&mut self) {
        let users = [("HOME", "/home/ada"), ("PATH", "/home/ada/bin:/usr/bin")];
        self.desk.does(|cx| launch::users_environment(cx, users.map(|(name, is)| (name.into(), is.into())).into()));
        self.desk.does(|cx| workspace::holds(cx, [(Held::Chats, Place::new("/home/ada/chats").unwrap())]));
    }
    /// The next core, with what the holder has.
    fn again(&mut self, how: Ends) {
        self.desk.restart(how);
        self.desk.attaches();
        self.knows();
        self.window = looks(&mut self.desk);
    }
    /// The machine starts anew. (What was stored last has to last, too: whatever acts sees to that.)
    fn reboots(&mut self) {
        self.desk.runs(&mut self.window, "act build");
        self.again(Ends::PowerCut);
    }
    fn asks(&mut self, command: impl Into<Command>) -> Heard {
        self.desk.asks(&mut self.window, command);
        let mut said = self.desk.heard(&mut self.window);
        assert_eq!(said.len(), 1, "{said:?}");
        said.pop().unwrap()
    }
    fn agrees(&mut self, asked: Heard) -> Vec<Heard> {
        let Asks(ask, _, Some(token)) = asked else { panic!("{asked:?}") };
        self.desk.asks(&mut self.window, ConfirmAccept { ask, token });
        self.desk.heard(&mut self.window)
    }
    /// The worker looks for the program and the conversation.
    fn looked(&mut self) {
        self.desk.works("Looks { harness");
    }
    fn is_looking(&self) -> bool {
        self.desk.is_at_work("Looks { harness")
    }
    /// The program that the holder was told to start runs.
    fn runs(&mut self) -> ChildKey {
        self.desk.holder(|holder| holder.reads_all());
        let all = self.desk.there.0.borrow().holder.starting();
        assert_eq!(all.len(), 1, "{all:?}, {:?}", self.desk.hears(&mut self.window));
        self.desk.holder(|holder| vec![holder.starts(all[0])]);
        all[0]
    }
    /// The user starts one, and it runs.
    fn starts(&mut self, start: AgentStart) -> AgentStarted {
        assert_eq!(self.asks(start), Pending);
        self.looked();
        self.runs();
        self.started()
    }
    /// The answer to a start.
    fn started(&mut self) -> AgentStarted {
        match &mut self.desk.hears(&mut self.window)[..] {
            [CoreMessage::Finished(Finished { answer, .. })] => answer.clone().read::<AgentStart>().unwrap(),
            other => panic!("{other:?}"),
        }
    }
    /// One that has talked, and whose conversation is on the disk.
    fn talks(&mut self) -> AgentStarted {
        let its = self.starts(start(None));
        self.turn(its.agent, true);
        self.turn(its.agent, false);
        self.is_kept(its.agent);
        its
    }
    fn is_kept(&mut self, agent: AgentId) {
        let its = self.conversation(agent);
        self.desk.there.0.borrow().files.put(format!("/home/ada/.scripted/talks/{its}"), "1");
    }
    fn conversation(&self, agent: AgentId) -> String {
        harness::started(self.desk.model(), agent).unwrap().conversation.as_ref().unwrap().local.as_str().into()
    }
    /// Its integration says that a turn began, or is over.
    fn turn(&mut self, agent: AgentId, begins: bool) {
        self.desk.later(Duration::from_millis(5));
        let fact = if begins { json!({ "fact": "turn_began", "prompt": "Go" }) } else { json!({ "fact": "turn_ended", "how": "finished" }) };
        let its = harness::started(self.desk.model(), agent).unwrap().clone();
        let conversation = Some(ConversationFact { conversation: its.conversation.unwrap(), file: None, folder: None, resumed: None, permission_mode: None });
        let facts: Vec<Fact> = vec![serde_json::from_value(fact).unwrap()];
        let seen = deckhand_protocol::activity::Seen { began: None, conversation, facts };
        self.desk.does(|cx| drop(activity::saw(cx, agent, its.child, seen).unwrap()));
    }
    /// The program that was told to end does.
    fn ends_as_told(&mut self) {
        self.desk.later(Duration::ZERO);
        self.desk.works("End(");
        self.desk.holder(|holder| holder.over().into_iter().map(|child| holder.says(child)).collect());
    }
    /// It ends by itself.
    fn exits(&mut self, agent: AgentId) {
        let child = self.child(agent);
        self.desk.holder(|holder| vec![holder.ends(child, Some(0))]);
    }
    fn child(&self, agent: AgentId) -> ChildKey {
        harness::started(self.desk.model(), agent).unwrap().child
    }
    fn has(&self, agent: AgentId) -> bool {
        launch::may_run(self.desk.model(), self.child(agent)) == MayRun::Yes
    }
    fn shown(&mut self, tab: TabId) -> Option<AgentTab> {
        assert!(self.desk.hears(&mut self.window).is_empty());
        let TabShows::Agent(it) = &self.window.views.views().tabs.as_ref().unwrap().0.get(&tab)?.shows else { panic!("not an agent's") };
        Some(it.clone())
    }
    fn why(&mut self, tab: TabId) -> Option<String> {
        self.shown(tab).unwrap().banner.map(|banner| banner.text.as_str().into())
    }
    fn argv(&self) -> Vec<String> {
        self.desk.there.0.borrow().holder.ran.last().unwrap().launch.argv.clone()
    }
    /// Another agent of the user's, on this level, which handles the whole workspace: in this session, or in one of its own.
    fn agent(&mut self, session: Option<SessionId>, level: Level) -> Someone {
        let role = AgentRole::TabAgent;
        let allowed = [
            PolicyChange::Preset(PolicyPreset { preset: level, role: Some(role) }),
            PolicyChange::Control(PolicyControl { role, control: Control::Workspace }),
            PolicyChange::Reach(PolicyReach { role, reach: Reach::AllLocal }),
        ];
        for change in allowed {
            assert_eq!(self.asks(PolicySet { change, place: which::Place::Default(which::Yes) }), Done);
        }
        let its = self.starts(start(session));
        self.of(its.agent, its.session, its.tab)
    }
    fn of(&mut self, agent: AgentId, session: Option<SessionId>, tab: Option<TabId>) -> Someone {
        self.desk.program(Token { caller: Caller::Agent { agent, role: AgentRole::TabAgent }, gets: Gets::Nothing, tab, session, good: crate::engine::testing::always() })
    }
    fn said(&mut self, who: &mut Someone, command: impl Into<Command>) -> Heard {
        self.desk.asks(who, command);
        let mut said = self.desk.heard(who);
        assert_eq!(said.len(), 1, "{said:?}");
        said.pop().unwrap()
    }
}
fn start(session: Option<SessionId>) -> AgentStart {
    let place = if session.is_some() { AgentPlace::Tab(AsTab { session, reason: None }) } else { AgentPlace::Session(AsSession { project: None }) };
    serde_json::from_value(json!({ "harness": "scripted", "place": place })).unwrap()
}
fn one(agent: AgentId) -> OneAgent {
    OneAgent { agent: AgentRef::Agent(agent) }
}
fn resume(agent: AgentId) -> AgentResume {
    AgentResume { what: Ended::Agent(one(agent)), prompt: None, model: None, pick_model: None, size: None }
}
fn restart(agent: AgentId) -> AgentRestart {
    AgentRestart { which: AgentSet::One(one(agent)), losing_work: None }
}
fn restart_all() -> AgentRestart {
    AgentRestart { which: AgentSet::All(AllAgents { harness: "scripted".parse().unwrap() }), losing_work: None }
}
fn text(text: &str) -> Text {
    Text::new(text).unwrap()
}

// ---- a start

#[test]
fn a_tab_is_there_before_its_program_and_goes_with_a_start_that_fails() {
    let mut hand = Hand::new();
    let its = hand.starts(AgentStart { prompt: Some(text("Build it")), ..start(None) });
    let (tab, session) = (its.tab.unwrap(), its.session.unwrap());
    assert_eq!((hand.argv().last().unwrap().as_str(), hand.desk.model().sessions.tab(tab).unwrap().title.as_str()), ("Build it", "Build it"));
    assert_eq!(its.conversation.unwrap().local.as_str(), hand.conversation(its.agent));

    // (why it fails, and whether the user types there meanwhile)
    for (by_holder, types) in [(false, false), (true, false), (true, true)] {
        let tabs = |hand: &mut Hand| {
            hand.desk.hears(&mut hand.window);
            hand.window.views.views().tabs.as_ref().unwrap().0.keys().copied().collect::<Vec<_>>()
        };
        let before = tabs(&mut hand);
        assert_eq!(hand.asks(start(Some(session))), Pending);
        let new = *tabs(&mut hand).iter().find(|tab| !before.contains(tab)).expect("its tab is there");
        let agent = hand.shown(new).unwrap().agent;
        assert!(!activity::is_there(hand.desk.model(), agent), "it is starting");
        // Whatever comes of other tabs meanwhile stays.
        let other = 900 + tabs(&mut hand).len() as u64;
        hand.desk.does(|cx| put(cx, tab_of(other), session, "sh", None));
        let why = if by_holder {
            hand.looked();
            hand.desk.holder(|holder| holder.reads_all());
            let child = hand.desk.there.0.borrow().holder.starting()[0];
            if types {
                hand.desk.does(|cx| cx.tell(terminal::News::Typed { child, by: Caller::UserHere {} }));
            }
            hand.desk.holder(|holder| vec![holder.fails(child, deckhand_holder_wire::record::Step::Program, 2)]);
            ErrorCode::ProgramFailed
        } else {
            hand.desk.there.0.borrow().files.mode(PROGRAM, 0o644);
            hand.looked();
            hand.desk.there.0.borrow().files.mode(PROGRAM, 0o755);
            ErrorCode::NotInstalled
        };
        let said = hand.desk.answer(&mut hand.window);
        assert!(matches!(&said, Heard::Finished(it) if matches!(**it, Refused(_))), "{why:?}: {said:?}");
        let after = tabs(&mut hand);
        assert_eq!((after.contains(&new), after.contains(&tab_of(other)), after.contains(&tab)), (types, true, true), "{by_holder}, {types}");
        if types {
            assert!(hand.why(new).is_some());
        }
    }
    // One in a session of its own takes that along.
    let sessions = hand.desk.model().sessions.sessions.len();
    hand.desk.there.0.borrow().files.mode(PROGRAM, 0o644);
    assert_eq!(hand.asks(start(None)), Pending);
    hand.looked();
    assert_eq!((hand.desk.answer(&mut hand.window), hand.desk.model().sessions.sessions.len()), (finished(Refused(ErrorCode::NotInstalled)), sessions));
}
fn tab_of(n: u64) -> TabId {
    TabId::here(n)
}

/// A core that dies in between leaves no tab without an agent, and no agent without a tab.
#[test]
fn a_start_that_a_core_didnt_get_to_leaves_nothing() {
    let mut hand = Hand::new();
    let its = hand.starts(start(None));
    assert_eq!(hand.asks(start(its.session)), Pending);
    hand.again(Ends::Killed);
    assert_eq!(hand.window.views.views().tabs.as_ref().unwrap().0.keys().copied().collect::<Vec<_>>(), [its.tab.unwrap()]);
    assert!(hand.has(its.agent) && !hand.is_looking(), "and the one that runs isn't started twice");
}

#[test]
fn the_same_key_gives_the_same_agent() {
    let mut hand = Hand::new();
    let keyed = || AgentStart { key: Some(Line::new("reviewer").unwrap()), ..start(None) };
    let its = hand.starts(keyed());
    hand.desk.asks(&mut hand.window, keyed());
    let again = hand.desk.reply::<AgentStart>(&mut hand.window);
    assert_eq!((again.agent, again.already_running), (its.agent, Some(true)));
    // Somebody else calls theirs as they like.
    let mut agent = hand.agent(its.session, Level::Free);
    assert_eq!(hand.said(&mut agent, AgentStart { key: keyed().key, ..start(its.session) }), Pending);
    hand.looked();
    hand.runs();
    assert_eq!(hand.desk.answer(&mut agent), finished(Done));
    // An agent gives no flags, and only an agent gives less than it has.
    let flags = Some(vec!["--fast".to_string()]);
    assert_eq!(hand.said(&mut agent, AgentStart { flags, ..start(its.session) }), Refused(ErrorCode::UserOnly));
    assert_eq!(hand.asks(AgentStart { rights: Some(deckhand_protocol::policy::Bounds::none()), ..start(None) }), Refused(ErrorCode::CantNarrow));
}

// ---- it goes on

#[test]
fn one_that_ended_goes_on_in_its_tab_and_one_that_cant_says_why() {
    let mut hand = Hand::new();
    let its = hand.talks();
    let (agent, tab) = (its.agent, its.tab.unwrap());
    let conversation = hand.conversation(agent);
    let as_conversation =
        || AgentResume { what: Ended::Conversation(EndedConversation { conversation: ConversationId::named(&conversation).unwrap(), session: None, account: None }), ..resume(agent) };
    // As long as it runs nobody else goes on with it, whatever they call it by.
    assert_eq!([hand.asks(resume(agent)), hand.asks(as_conversation())], [Refused(ErrorCode::StillRunning), Refused(ErrorCode::StillRunning)]);
    let old = hand.child(agent);
    hand.exits(agent);
    assert_eq!(hand.shown(tab).unwrap().agent, agent, "its tab stays");

    // Its program went. That is said once, and looked for again only when the user wants it.
    hand.desk.there.0.borrow().files.mode(PROGRAM, 0o644);
    assert_eq!(hand.asks(resume(agent)), Pending);
    assert_eq!(hand.asks(resume(agent)), Refused(ErrorCode::Busy), "nor twice");
    hand.looked();
    assert_eq!(hand.desk.answer(&mut hand.window), finished(Refused(ErrorCode::NotInstalled)));
    assert!(hand.why(tab).unwrap().contains("isn't installed"));
    hand.asks(TabFocus { tab });
    assert!(!hand.is_looking());

    hand.desk.there.0.borrow().files.mode(PROGRAM, 0o755);
    assert_eq!(hand.asks(AgentResume { prompt: Some(text("Go on")), ..as_conversation() }), Pending);
    hand.looked();
    assert_eq!(hand.desk.model().sessions.tab(tab).unwrap().child(), Some(old), "the last screen stays until the next one runs");
    let new = hand.runs();
    let (started, is_shown) = (hand.started(), hand.desk.model().sessions.tab(tab).unwrap().child());
    assert_eq!((started.agent, started.tab, is_shown), (agent, Some(tab), Some(new)));
    assert_eq!(hand.argv()[1..], ["--go-on", &conversation, "Go on"]);
    assert_eq!(hand.why(tab), None);

    // A conversation that is gone isn't begun anew behind the user's back.
    hand.exits(agent);
    hand.desk.there.0.borrow().files.delete(format!("/home/ada/.scripted/talks/{conversation}"));
    assert_eq!(hand.asks(resume(agent)), Pending);
    hand.looked();
    assert_eq!(hand.desk.answer(&mut hand.window), finished(Refused(ErrorCode::Gone)));
}

/// It never said a word, so its harness has written nothing down, and nothing is lost if it begins anew.
#[test]
fn one_that_never_talked_begins_anew() {
    let mut hand = Hand::new();
    let its = hand.starts(start(None));
    hand.exits(its.agent);
    assert_eq!(hand.asks(resume(its.agent)), Pending);
    hand.looked();
    hand.looked();
    hand.runs();
    assert_eq!((hand.started().agent, hand.argv()[1].as_str()), (its.agent, "--new"));
}

/// One that is on the disk alone, from another Deckhand or a terminal, becomes an agent in a tab.
#[test]
fn a_conversation_that_no_agent_is_in_goes_on() {
    let mut hand = Hand::new();
    let conversation = ConversationId::named("old").unwrap();
    let old = Old { harness: "scripted".parse().unwrap(), folder: Place::new("/w/old").unwrap(), project: None, began: None };
    hand.desk.does(|cx| _ = cx.model.sessions.old.insert(conversation.clone(), old));
    hand.desk.there.0.borrow().files.put("/home/ada/.scripted/talks/old", "1");
    let it = |name: &str| AgentResume { what: Ended::Conversation(EndedConversation { conversation: ConversationId::named(name).unwrap(), session: None, account: None }), ..resume(AgentId::here(1)) };
    assert_eq!(hand.asks(it("another")), Refused(ErrorCode::NotFound));
    assert_eq!(hand.asks(it("old")), Pending);
    hand.looked();
    hand.runs();
    assert!(hand.started().tab.is_some());
    assert_eq!((hand.argv()[1..].to_vec(), &*hand.desk.there.0.borrow().holder.ran.last().unwrap().launch.cwd), (vec!["--go-on".into(), "old".into()], "/w/old"));
}

// ---- who may

/// Without a prompt nobody is told anything, so nobody is asked. With one it is a message, and what refuses that refuses this.
#[test]
fn an_agent_that_has_the_users_go_on_with_a_prompt_asks_as_for_a_message() {
    let mut hand = Hand::new();
    let its = hand.talks();
    hand.exits(its.agent);
    let mut other = hand.agent(None, Level::Strict);
    let told = || AgentResume { prompt: Some(text("Push it")), ..resume(its.agent) };
    assert!(matches!(hand.said(&mut other, told()), Asks(..)));
    let (_, words, _) = hand.desk.question(&mut hand.window).unwrap();
    assert!(words.contains("Push it") && words.contains(&its.agent.to_string()), "{words}");
    assert!(!hand.is_looking());
    hand.desk.does(|cx| activity::mute(cx, its.agent, true));
    assert_eq!(hand.desk.heard(&mut other), [finished(Refused(ErrorCode::Muted))], "nor does a yes help now");
    assert_eq!(hand.said(&mut other, told()), Refused(ErrorCode::Muted));
    assert_eq!(hand.said(&mut other, resume(its.agent)), Pending, "it goes on, and is told nothing");
    hand.looked();
    hand.runs();
    assert_eq!(hand.desk.answer(&mut other), finished(Done));
    assert!(matches!(policy::origin(hand.desk.model(), &its.agent).unwrap().by, StartedBy::User { .. }), "it stays whose it was");
}

/// Flags with which a harness asks less are given again by the user and their script, and by nobody else.
#[test]
fn flags_that_weaken_need_the_user() {
    let mut hand = Hand::new();
    let its = hand.starts(AgentStart { flags: Some(vec!["--ask-nothing".into()]), ..start(None) });
    hand.turn(its.agent, true);
    hand.turn(its.agent, false);
    hand.is_kept(its.agent);
    let mut other = hand.agent(None, Level::Free);
    let mut script = hand.desk.program(for_script());
    for (by, has) in [(0, false), (1, true), (2, true)] {
        hand.exits(its.agent);
        let said = match by {
            0 => hand.said(&mut other, resume(its.agent)),
            1 => hand.asks(resume(its.agent)),
            _ => hand.said(&mut script, resume(its.agent)),
        };
        assert_eq!(said, Pending);
        hand.looked();
        hand.runs();
        hand.desk.hears(&mut hand.window);
        assert_eq!(hand.argv().contains(&"--ask-nothing".into()), has, "{by}");
    }
}

/// What stands beside an agent in its session is the user's, but for what it started. Atlas is theirs alone.
#[test]
fn an_agent_ends_nothing_beside_it_but_its_own() {
    let mut hand = Hand::new();
    let its = hand.talks();
    let mut beside = hand.agent(its.session, Level::Free);
    assert_eq!(hand.said(&mut beside, AgentStop { agent: AgentRef::Agent(its.agent) }), Refused(ErrorCode::UserOnly));
    assert_eq!(hand.said(&mut beside, restart(its.agent)), Refused(ErrorCode::UserOnly));
    let mut itself = hand.of(its.agent, its.session, its.tab);
    assert_eq!(hand.said(&mut itself, AgentStop { agent: AgentRef::Agent(its.agent) }), Refused(ErrorCode::NotNow));
    let mut script = hand.desk.program(for_script());
    assert_eq!(hand.said(&mut script, restart(its.agent)), Refused(ErrorCode::UserOnly), "a script restarts no certain one");

    assert_eq!(hand.said(&mut beside, start(its.session)), Pending);
    hand.looked();
    hand.runs();
    let CoreMessage::Finished(Finished { answer, .. }) = hand.desk.hears(&mut beside).pop().unwrap() else { panic!() };
    let own = answer.read::<AgentStart>().unwrap().agent;
    assert_eq!(hand.said(&mut beside, AgentStop { agent: AgentRef::Agent(own) }), Done);
    assert!(hand.has(its.agent));
}

// ---- it ends

#[test]
fn whoever_ends_one_at_work_is_asked_and_its_tab_stays() {
    let mut hand = Hand::new();
    let its = hand.talks();
    let stop = || AgentStop { agent: AgentRef::Agent(its.agent) };
    hand.turn(its.agent, true);
    let asked = hand.asks(stop());
    assert!(matches!(&asked, Asks(_, words, _) if words.contains("is at work")), "{asked:?}");
    assert_eq!(hand.agrees(asked), [Done, finished(Done)]);
    hand.ends_as_told();
    assert!(!hand.has(its.agent) && hand.shown(its.tab.unwrap()).is_some());
    assert_eq!(hand.asks(stop()), Refused(ErrorCode::AlreadyDone));
    // One that is only being looked for ends as well, and never begins.
    assert_eq!((hand.asks(resume(its.agent)), hand.asks(stop())), (Pending, Done));
    if hand.is_looking() {
        hand.looked();
    }
    hand.desk.holder(|holder| holder.reads_all());
    assert!(hand.desk.there.0.borrow().holder.starting().is_empty());
}

// ---- it starts again

/// The old program is gone before the next one begins, and its screen stays until that runs.
#[test]
fn one_writer_at_a_time() {
    let mut hand = Hand::new();
    let its = hand.talks();
    let (old, conversation) = (hand.child(its.agent), hand.conversation(its.agent));
    hand.turn(its.agent, true);
    let asked = hand.asks(restart(its.agent));
    assert!(hand.has(its.agent) && !hand.is_looking());
    assert_eq!(hand.agrees(asked), [Done, finished(Done)]);
    hand.looked();
    let starting = |hand: &mut Hand| {
        hand.desk.holder(|holder| holder.reads_all());
        hand.desk.there.0.borrow().holder.starting().len()
    };
    assert_eq!((starting(&mut hand), hand.is_looking()), (0, false), "it was told to end, and hasn't yet");
    assert_eq!(hand.asks(restart(its.agent)), Refused(ErrorCode::Busy));
    hand.ends_as_told();
    assert_eq!(starting(&mut hand), 0, "everything is looked for anew");
    hand.looked();
    assert_eq!(hand.desk.model().sessions.tab(its.tab.unwrap()).unwrap().child(), Some(old));
    let new = hand.runs();
    assert_eq!(hand.desk.model().sessions.tab(its.tab.unwrap()).unwrap().child(), Some(new));
    assert_eq!(hand.argv()[1..], ["--go-on", &conversation]);
}

/// Nobody is asked about one that does nothing. Of one that hasn't said what it does nobody knows, so the user is asked.
#[test]
fn only_an_idle_one_starts_again_unasked() {
    let mut hand = Hand::new();
    let its = hand.talks();
    let starts_again = |hand: &mut Hand| {
        hand.looked();
        hand.ends_as_told();
        hand.looked();
        hand.runs()
    };
    assert_eq!(hand.asks(restart(its.agent)), Done);
    let (old, new) = (hand.child(its.agent), starts_again(&mut hand));
    assert_ne!(old, new);
    hand.again(Ends::Killed);
    let asked = hand.asks(restart(its.agent));
    assert!(matches!(&asked, Asks(_, words, _) if words.contains("may be at work")), "{asked:?}");
    // (once that has ended there is nothing left to say yes to)
    hand.exits(its.agent);
    assert_eq!(hand.desk.heard(&mut hand.window), [finished(Refused(ErrorCode::NotNow))]);
    assert!(!hand.has(its.agent) && !hand.is_looking());
}

/// It becomes idle and begins a turn before its program was found, twice. The third time nobody comes between.
#[test]
fn a_turn_that_begins_meanwhile_wins_and_it_starts_again_later() {
    let mut hand = Hand::new();
    let its = hand.talks();
    let old = hand.child(its.agent);
    hand.turn(its.agent, true);
    hand.desk.asks(&mut hand.window, restart_all());
    let reply: AgentSetReply = hand.desk.reply::<AgentRestart>(&mut hand.window);
    assert_eq!((reply.now, reply.once_idle, reply.cant), (vec![], vec![its.agent], vec![]));
    for _ in 0..2 {
        hand.turn(its.agent, false);
        hand.desk.later(Duration::ZERO);
        assert!(hand.is_looking());
        hand.turn(its.agent, true);
        hand.looked();
        hand.desk.later(Duration::from_secs(20));
        assert!(hand.has(its.agent) && hand.child(its.agent) == old && !hand.is_looking() && !hand.desk.is_at_work("End("));
    }
    // (it waits in the store)
    hand.again(Ends::Killed);
    hand.turn(its.agent, false);
    hand.desk.later(Duration::ZERO);
    hand.looked();
    hand.ends_as_told();
    hand.looked();
    hand.runs();
    assert_ne!(hand.child(its.agent), old);
    // Done is done.
    hand.turn(its.agent, true);
    hand.turn(its.agent, false);
    hand.desk.later(Duration::from_secs(20));
    assert!(!hand.is_looking() && hand.desk.model().sessions.later.is_empty());
}

/// The user's no takes away what waits, also while its program is being looked for. And only what waits for that very offer.
#[test]
fn the_users_no_leaves_nothing_behind() {
    let later = |offer| AgentReloadLater { harness: "scripted".parse().unwrap(), offer };
    for is_looking in [false, true] {
        for (offer, goes) in [(OfferKind::Version, true), (OfferKind::Files, false)] {
            let mut hand = Hand::new();
            let its = hand.talks();
            hand.desk.does(|cx| cx.model.probe.set(&format!("needs Version {}", its.agent), "restart"));
            hand.turn(its.agent, true);
            let changed = AgentRestart { which: AgentSet::Changed(ChangedAgents { harness: "scripted".parse().unwrap(), offer: OfferKind::Version }), losing_work: None };
            assert_eq!(hand.asks(changed), Done);
            let need = &hand.shown(its.tab.unwrap()).unwrap().needs.unwrap()[0];
            assert_eq!((need.offer, need.restart, need.state), (OfferKind::Version, true, deckhand_protocol::view::NeedState::Queued));
            if is_looking {
                hand.turn(its.agent, false);
                hand.desk.later(Duration::ZERO);
            }
            assert_eq!(hand.asks(later(offer)), Done);
            if !is_looking {
                hand.turn(its.agent, false);
                hand.desk.later(Duration::ZERO);
            }
            if hand.is_looking() {
                hand.looked();
            }
            hand.desk.later(Duration::from_secs(20));
            assert_eq!((hand.desk.model().sessions.later.is_empty(), hand.desk.is_at_work("End(")), (goes, !goes), "{is_looking}, {offer:?}");
        }
    }
}

/// What speaks against it for good is said, and the row goes. Its program runs on.
#[test]
fn a_start_again_that_cant_be_is_refused_once() {
    let mut hand = Hand::new();
    let its = hand.talks();
    hand.turn(its.agent, true);
    assert_eq!(hand.asks(restart_all()), Done);
    hand.desk.there.0.borrow().files.mode(PROGRAM, 0o644);
    hand.turn(its.agent, false);
    hand.desk.later(Duration::ZERO);
    hand.looked();
    assert!(hand.why(its.tab.unwrap()).unwrap().contains("isn't installed"));
    hand.desk.later(Duration::from_secs(20));
    assert!(hand.has(its.agent) && !hand.is_looking() && hand.desk.model().sessions.later.is_empty());
}

#[test]
fn it_reads_its_settings_once_it_is_idle() {
    let mut hand = Hand::new();
    let [idle, busy, old] = [(); 3].map(|()| hand.talks().agent);
    hand.turn(busy, true);
    hand.desk.does(|cx| {
        [idle, busy].iter().for_each(|agent| cx.model.probe.set(&format!("needs Files {agent}"), "reload"));
        cx.model.probe.set(&format!("needs Files {old}"), "restart");
    });
    let reload = |offer| AgentReload { which: AgentSet::Changed(ChangedAgents { harness: "scripted".parse().unwrap(), offer }) };
    hand.desk.asks(&mut hand.window, reload(OfferKind::Files));
    let reply = hand.desk.reply::<AgentReload>(&mut hand.window);
    assert_eq!((reply.now, reply.once_idle, reply.cant), (vec![idle], vec![busy], vec![old]));
    let told = |hand: &Hand| hand.desk.model().probe.row("told").unwrap().to_string();
    assert_eq!(told(&hand), format!("{idle} reloads"));
    let row = hand.desk.model().sessions.later.get(&busy).cloned();
    hand.turn(busy, false);
    hand.desk.later(Duration::ZERO);
    assert_eq!(told(&hand), format!("{busy} reloads"));
    // One that had begun a turn when it was told waits for the next time.
    let busy_now = Refusal::new(ErrorCode::Busy, "It is at work.");
    assert!(hand.desk.model().sessions.later.is_empty());
    hand.desk.does(|cx| again::was_told(cx, busy, row, Err(busy_now)));
    assert!(hand.desk.model().sessions.later.get(&busy).is_some());
    assert_eq!(hand.asks(reload(OfferKind::Tools)), Refused(ErrorCode::NotFound));
    hand.desk.does(|cx| [idle, busy].iter().for_each(|agent| cx.model.probe.set(&format!("needs Files {agent}"), "restart")));
    assert_eq!(hand.asks(reload(OfferKind::Files)), Refused(ErrorCode::WrongKind));
}

// ---- a new core

/// The machine was started anew. What the user looks at goes on, without the flags that need them, and nothing else: not what an agent
/// brings to the front, and not twice.
#[test]
fn only_what_the_user_looks_at_comes_back() {
    let mut hand = Hand::new();
    let first = hand.starts(AgentStart { flags: Some(vec!["--ask-nothing".into()]), ..start(None) });
    let second = hand.starts(start(first.session));
    let third = hand.starts(start(first.session));
    for its in [&first, &second, &third] {
        hand.turn(its.agent, true);
        hand.turn(its.agent, false);
        hand.is_kept(its.agent);
    }
    hand.reboots();
    hand.desk.later(Duration::from_secs(20));
    assert!(!hand.is_looking(), "nobody looks");
    let mut agent = hand.agent(first.session, Level::Free);
    hand.said(&mut agent, TabFocus { tab: second.tab.unwrap() });
    assert!(!hand.is_looking(), "an agent's look is none");

    assert_eq!(hand.asks(TabFocus { tab: first.tab.unwrap() }), Done);
    hand.looked();
    hand.runs();
    assert!(!hand.argv().contains(&"--ask-nothing".into()) && hand.argv()[1] == "--go-on");
    // Its program went, so the next one ends with a reason, and a second look doesn't try again.
    hand.desk.there.0.borrow().files.mode(PROGRAM, 0o644);
    assert_eq!(hand.asks(TabFocus { tab: second.tab.unwrap() }), Done);
    hand.looked();
    assert!(hand.why(second.tab.unwrap()).unwrap().contains("isn't installed"));
    hand.asks(TabFocus { tab: first.tab.unwrap() });
    hand.asks(TabFocus { tab: second.tab.unwrap() });
    assert!(!hand.is_looking());
    // To open its session once more isn't only a look.
    hand.desk.there.0.borrow().files.mode(PROGRAM, 0o755);
    hand.desk.does_as(&hand.window, |cx| opens_again(cx, first.session.unwrap()));
    hand.looked();
    hand.runs();
    assert!(hand.has(second.agent) && !hand.has(third.agent));
    let does = activity::does(hand.desk.model(), third.agent).unwrap().0;
    assert!(!matches!(does, ActivityState::Working(_)), "{does:?}");
}

/// Atlas goes on when the user says so, and by nothing that they or anybody else look at.
#[test]
fn atlas_never_comes_back_unasked() {
    let mut hand = Hand::new();
    let its = hand.talks();
    let session = its.session.unwrap();
    hand.desk.does(|cx| cx.model.sessions.sessions.change(&session).unwrap().atlas = true);
    hand.reboots();
    assert_eq!(hand.asks(TabFocus { tab: its.tab.unwrap() }), Done);
    assert!(!hand.is_looking());
    let mut agent = hand.agent(None, Level::Free);
    assert_eq!(hand.said(&mut agent, resume(its.agent)), Refused(ErrorCode::UserOnly));
    assert_eq!(hand.asks(resume(its.agent)), Pending);
    assert!(hand.is_looking());
}

/// A harness that takes no prompt with its start gets it once it can be told, before whatever else waits, and once.
#[test]
fn a_prompt_that_had_to_wait_is_given_once() {
    let mut hand = Hand::new();
    let its = hand.talks();
    hand.desk.does(|cx| _ = cx.model.sessions.first.insert(its.agent, text("Build it")));
    hand.desk.later(Duration::ZERO);
    let told = hand.desk.model().probe.row("told").unwrap().to_string();
    assert_eq!(told, format!("{} is given Build it", its.agent));
    assert!(matches!(activity::does(hand.desk.model(), its.agent).unwrap().0, ActivityState::Working(_)) && hand.desk.model().sessions.first.is_empty());
}
