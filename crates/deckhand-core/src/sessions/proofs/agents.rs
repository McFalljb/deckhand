//! Agents in tabs, as the user, a script and another agent start, end and start them again. The programs are the made-up holder's.

pub(crate) mod children;
mod marks;

use std::time::Duration;

use deckhand_protocol::{
    activity::{ActivityState, Seen},
    agent::{AgentRef, Confinement, ConversationFact, Fact, ModelFact},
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
    policy::{Capability, Control, Decision, Level, PolicyCapability, PolicyChange, PolicyControl, PolicyPreset, PolicyReach, Reach},
    view::{AgentTab, TabShows},
    which,
};
use proptest::prelude::*;
use serde_json::json;

use super::*;
use crate::{
    activity,
    engine::Handle,
    engine::{
        testing::{finished, for_script},
        tokens::{Gets, Token},
    },
    harness::{
        self,
        scripted::{set_needs, set_told, told},
    },
    launch,
    launch::MayRun,
    model::place::Place,
    policy::{self, StartedBy},
    probe::Probe,
    workspace::Held,
    workspace::Workspace,
};
use Heard::{Asks, Done, Pending, Refused};

const PROGRAM: &str = "/home/ada/bin/scripted";

pub(super) struct Hand {
    pub(super) desk: Desk,
    pub(super) window: Someone,
}
impl Hand {
    pub(super) fn new() -> Self {
        Self::with(Desk::new())
    }
    pub(super) fn with(mut desk: Desk) -> Self {
        while desk.is_at_work("LoadPi") {
            desk.works("LoadPi");
        }
        desk.attaches();
        {
            let world = desk.there.0.borrow();
            world.files.put(PROGRAM, "");
            world.files.mode(PROGRAM, 0o755);
        }
        desk.does(|cx| {
            cx.model[Probe].set("keeps", "1");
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
        while self.desk.is_at_work("LoadPi") {
            self.desk.works("LoadPi");
        }
        self.desk.attaches();
        self.knows();
        self.window = looks(&mut self.desk);
    }
    /// The machine starts anew, while the user looks at a session without any tabs. (What was stored last has to last, too: whatever acts sees to that.)
    fn reboots(&mut self) {
        self.desk.does_as(&self.window, |cx| {
            let empty = begin(cx, false);
            shown::goes_to(cx, empty, None);
        });
        self.desk.runs(&mut self.window, "act build");
        self.again(Ends::PowerCut);
    }
    fn notices(&mut self) {
        for message in self.desk.hears(&mut self.window) {
            assert!(matches!(message, CoreMessage::Call(deckhand_protocol::message::Call { what: deckhand_protocol::message::CallWhat::Notify(_), .. })), "{message:?}");
        }
    }
    pub(super) fn asks(&mut self, command: impl Into<Command>) -> Heard {
        self.desk.asks(&mut self.window, command);
        let mut said: Vec<_> = self
            .desk
            .hears(&mut self.window)
            .into_iter()
            .filter(|m| !matches!(m, CoreMessage::Call(deckhand_protocol::message::Call { what: deckhand_protocol::message::CallWhat::Notify(_), .. })))
            .map(Heard::of)
            .collect();
        assert_eq!(said.len(), 1, "{said:?}");
        said.pop().unwrap()
    }
    fn agrees(&mut self, asked: Heard) -> Vec<Heard> {
        let Asks(ask, _, Some(token)) = asked else { panic!("{asked:?}") };
        self.desk.asks(&mut self.window, ConfirmAccept { ask, token });
        self.desk.heard(&mut self.window)
    }
    /// A worker looks where the folder leads, if somebody named one, and then for the program and the conversation.
    pub(super) fn looked(&mut self) {
        if self.desk.is_at_work("LooksIn {") {
            self.desk.works("LooksIn {");
            if !self.is_looking() {
                return;
            }
        }
        while self.desk.is_at_work("Looks { folders") {
            self.desk.works("Looks { folders");
        }
        self.desk.works("Looks { harness");
        for job in ["GatherGive", "StageGive", "VerifyDelivery"] {
            if self.desk.is_at_work(job) {
                self.desk.works(job);
            }
        }
    }
    /// The user brings it to the front, and what follows from that is done.
    fn looks_at(&mut self, tab: TabId) {
        assert_eq!(self.asks(TabFocus { tab }), Done);
        self.desk.later(Duration::ZERO);
    }
    fn is_looking(&self) -> bool {
        self.desk.is_at_work("Looks { harness")
    }
    /// The program that the holder was told to start runs.
    pub(super) fn runs(&mut self) -> ChildKey {
        self.desk.holder(|holder| holder.reads_all());
        let all = self.desk.there.0.borrow().holder.starting();
        assert_eq!(all.len(), 1, "{all:?}, {:?}", self.desk.hears(&mut self.window));
        self.desk.holder(|holder| vec![holder.starts(all[0])]);
        all[0]
    }
    /// The user starts one, and it runs.
    pub(super) fn starts(&mut self, start: AgentStart) -> AgentStarted {
        assert_eq!(self.asks(start), Pending);
        self.looked();
        self.runs();
        self.started()
    }
    /// The answer to a start.
    pub(super) fn started(&mut self) -> AgentStarted {
        match &mut self.desk.hears(&mut self.window)[..] {
            [CoreMessage::Finished(Finished { answer, .. })] => answer.clone().read::<AgentStart>().unwrap(),
            other => panic!("{other:?}"),
        }
    }
    /// One that has talked, and whose conversation is on the disk.
    pub(super) fn talks(&mut self) -> AgentStarted {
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
    pub(super) fn turn(&mut self, agent: AgentId, begins: bool) {
        self.desk.later(Duration::from_millis(5));
        self.turn_now(agent, begins);
    }
    pub(super) fn turn_now(&mut self, agent: AgentId, begins: bool) {
        let fact = if begins { json!({ "fact": "turn_began", "prompt": "Go" }) } else { json!({ "fact": "turn_ended", "how": "finished" }) };
        let its = harness::started(self.desk.model(), agent).unwrap().clone();
        let conversation = Some(ConversationFact { conversation: its.conversation.unwrap(), file: None, folder: None, resumed: None, permission_mode: None, position: None });
        let facts: Vec<Fact> = vec![serde_json::from_value(fact).unwrap()];
        let seen = deckhand_protocol::activity::Seen { began: None, conversation, facts };
        self.desk.does(|cx| drop(activity::saw(cx, agent, its.child, seen).unwrap()));
    }
    /// The program that was told to end does.
    pub(super) fn ends_as_told(&mut self) {
        self.desk.later(Duration::ZERO);
        self.desk.works("End(");
        self.desk.holder(|holder| holder.over().into_iter().map(|child| holder.says(child)).collect());
        self.desk.later(Duration::ZERO);
    }
    /// It ends by itself.
    fn exits(&mut self, agent: AgentId) {
        let child = self.child(agent);
        self.desk.holder(|holder| vec![holder.ends(child, Some(0))]);
    }
    fn prints(&mut self, child: ChildKey, bytes: &str) {
        self.desk.holder(|holder| {
            let said = holder.reads_confirms();
            holder.prints(child, bytes.as_bytes());
            said.into_iter().chain(holder.sends(child)).collect()
        });
    }
    pub(super) fn child(&self, agent: AgentId) -> ChildKey {
        harness::started(self.desk.model(), agent).unwrap().child
    }
    /// The harness's answer to what it was told.
    pub(super) fn answers(&mut self, agent: AgentId, how: Result<(), ErrorCode>) {
        self.desk.does(|cx| cx.end_of::<()>(&agent, &how.map_err(|code| Refusal::new(code, "It can't."))));
    }
    fn waits(&self, agent: AgentId) -> Option<Later> {
        self.desk.model()[Sessions].later.get(&agent).cloned()
    }
    /// Its integration reports these.
    pub(super) fn says(&mut self, agent: AgentId, facts: serde_json::Value) {
        self.desk.later(Duration::from_millis(5));
        self.says_now(agent, facts);
    }
    pub(super) fn says_now(&mut self, agent: AgentId, facts: serde_json::Value) {
        let (child, facts) = (self.child(agent), serde_json::from_value(facts).unwrap());
        self.desk.does(|cx| drop(activity::saw(cx, agent, child, deckhand_protocol::activity::Seen { began: None, conversation: None, facts }).unwrap()));
    }
    /// The answer to a start that somebody else has asked for.
    fn started_by(&mut self, who: &mut Someone, start: AgentStart) -> AgentStarted {
        assert_eq!(self.said(who, start), Pending);
        self.looked();
        self.runs();
        let CoreMessage::Finished(Finished { answer, .. }) = self.desk.hears(who).pop().unwrap() else { panic!() };
        answer.read::<AgentStart>().unwrap()
    }
    fn has(&self, agent: AgentId) -> bool {
        launch::may_run(self.desk.model(), self.child(agent)) == MayRun::Yes
    }
    /// The same, and nobody has heard yet that it is over.
    fn speaks(&self, agent: AgentId) -> bool {
        self.has(agent) && !matches!(activity::does(self.desk.model(), agent), None | Some((ActivityState::Exited(_), _)))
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
    pub(super) fn agent(&mut self, session: Option<SessionId>, level: Level) -> Someone {
        self.allows(level);
        let its = self.starts(start(session));
        self.of(its.agent, its.session, its.tab)
    }
    fn allows(&mut self, level: Level) {
        let role = AgentRole::TabAgent;
        let allowed = [
            PolicyChange::Preset(PolicyPreset { preset: level, role: Some(role) }),
            PolicyChange::Control(PolicyControl { role, control: Control::Workspace }),
            PolicyChange::Reach(PolicyReach { role, reach: Reach::AllLocal }),
        ];
        for change in allowed {
            assert_eq!(self.asks(PolicySet { change, place: which::Place::Default(which::Yes) }), Done);
        }
    }
    /// The user is asked before any of them starts one.
    fn asks_before_agents(&mut self) {
        let change = PolicyChange::Capability(PolicyCapability { role: AgentRole::TabAgent, capability: Capability::Agents, decision: Decision::Ask });
        assert_eq!(self.asks(PolicySet { change, place: which::Place::Default(which::Yes) }), Done);
    }
    /// The user has signed in in these, too: `.scripted-work` is *Work*.
    fn has_accounts(&mut self, all: &[&str]) {
        for it in all {
            self.desk.there.0.borrow().files.put(format!("/home/ada/.scripted-{it}/signed-in"), "");
        }
        self.refresh_harnesses();
    }
    fn refresh_harnesses(&mut self) {
        self.desk.does(harness::looks_anew);
        while self.desk.is_at_work("Scans(") || self.desk.is_at_work("OnDisk") {
            if self.desk.is_at_work("Scans(") {
                self.desk.works("Scans(");
            } else {
                self.desk.works("OnDisk");
            }
        }
        while self.desk.is_at_work("Discover(") {
            self.desk.works("Discover(");
        }
    }
    fn has_silent(&mut self) {
        let silent = "/home/ada/bin/silent";
        self.desk.there.0.borrow().files.put(silent, "");
        self.desk.there.0.borrow().files.mode(silent, 0o755);
    }
    /// They may restart others, too.
    fn handles_all(&mut self) {
        let change = PolicyChange::Control(PolicyControl { role: AgentRole::TabAgent, control: Control::Deckhand });
        assert_eq!(self.asks(PolicySet { change, place: which::Place::Default(which::Yes) }), Done);
    }
    pub(super) fn of(&mut self, agent: AgentId, session: Option<SessionId>, tab: Option<TabId>) -> Someone {
        self.desk.program(Token { caller: Caller::Agent { agent, role: AgentRole::TabAgent }, gets: Gets::Nothing, tab, session, good: crate::engine::testing::always() })
    }
    pub(super) fn said(&mut self, who: &mut Someone, command: impl Into<Command>) -> Heard {
        self.desk.asks(who, command);
        let mut said = self.desk.heard(who);
        assert_eq!(said.len(), 1, "{said:?}");
        said.pop().unwrap()
    }
}
/// A running terminal agent whose line is ready for a prompt, for users of the composer above sessions.
pub(crate) fn ready_for_a_prompt() -> (Desk, Someone, AgentStarted, ChildKey) {
    let mut hand = Hand::new();
    let its = hand.talks();
    let child = hand.child(its.agent);
    hand.desk.later(Duration::from_millis(250));
    hand.prints(child, "\x1b[?2004h");
    (hand.desk, hand.window, its, child)
}

pub(super) fn start(session: Option<SessionId>) -> AgentStart {
    let place = if session.is_some() { AgentPlace::Tab(AsTab { session, reason: None }) } else { AgentPlace::Session(AsSession { project: None }) };
    serde_json::from_value(json!({ "harness": "scripted", "place": place })).unwrap()
}
fn one(agent: AgentId) -> OneAgent {
    OneAgent { agent: AgentRef::Agent(agent) }
}
fn resume(agent: AgentId) -> AgentResume {
    AgentResume { what: Ended::Agent(one(agent)), prompt: None, model: None, pick_model: None, size: None, anew: None }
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
    assert_eq!((hand.argv().last().unwrap().as_str(), hand.desk.model()[Sessions].tab(tab).unwrap().title.told()), ("Build it", "Build it"));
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
                hand.desk.does(|cx| cx.tell(terminal::News::Typed { child, by: Caller::UserHere {}, sent_off: None }));
            }
            hand.desk.holder(|holder| vec![holder.fails(child, deckhand_holder_wire::record::Step::Program, 2)]);
            ErrorCode::NotFound
        } else {
            hand.desk.there.0.borrow().files.mode(PROGRAM, 0o644);
            hand.looked();
            hand.desk.there.0.borrow().files.mode(PROGRAM, 0o755);
            ErrorCode::NotInstalled
        };
        let said = hand.desk.answer(&mut hand.window);
        assert_eq!(said, finished(Refused(why)));
        let after = tabs(&mut hand);
        assert_eq!((after.contains(&new), after.contains(&tab_of(other)), after.contains(&tab)), (types, true, true), "{by_holder}, {types}");
        if types {
            assert!(hand.why(new).is_some());
        }
    }
    // One in a session of its own takes that along. And what is known of its program is looked at once more: it was there.
    hand.desk.does(harness::looks_anew);
    let known = |hand: &mut Hand| {
        while hand.desk.is_at_work("OnDisk") {
            hand.desk.works("OnDisk");
        }
        harness::installed(hand.desk.model(), &"scripted".parse().unwrap()).unwrap().program.is_some()
    };
    assert!(known(&mut hand));
    let sessions = hand.desk.model()[Sessions].sessions.len();
    hand.desk.there.0.borrow().files.mode(PROGRAM, 0o644);
    assert_eq!(hand.asks(start(None)), Pending);
    hand.looked();
    assert_eq!((hand.desk.answer(&mut hand.window), hand.desk.model()[Sessions].sessions.len()), (finished(Refused(ErrorCode::NotInstalled)), sessions));
    assert!(!known(&mut hand), "whoever starts one next is told what is so now");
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
    // An agent gives no flags.
    let flags = Some(vec!["--fast".to_string()]);
    assert_eq!(hand.said(&mut agent, AgentStart { flags, ..start(its.session) }), Refused(ErrorCode::UserOnly));
}
/// The user gives one less than theirs have, by its profile or by hand, and it has no more when it goes on.
#[test]
fn one_that_the_user_starts_can_have_less() {
    use deckhand_protocol::policy::Bounds;
    let mut hand = Hand::new();
    hand.allows(Level::Free);
    let level = |hand: &Hand, agent: &AgentId| policy::rights_of(hand.desk.model(), agent).unwrap().bounds.level;
    let by_hand = AgentStart { rights: Some(Bounds { level: Level::Strict, ..Bounds::none() }), ..start(None) };
    for (start, is) in [(start(None), Level::Free), (by_hand, Level::Strict), (AgentStart { profile: Some(Line::new("researcher").unwrap()), ..start(None) }, Level::Free)] {
        let reads = start.profile.is_some();
        let its = hand.starts(start);
        let writes = |hand: &Hand| harness::writers(hand.desk.model()).any(|(agent, ..)| agent == its.agent);
        assert_eq!((level(&hand, &its.agent), writes(&hand)), (is, !reads));
        hand.exits(its.agent);
        assert_eq!(hand.asks(resume(its.agent)), Pending);
        hand.looked();
        hand.runs();
        hand.started();
        assert_eq!((level(&hand, &its.agent), writes(&hand)), (is, !reads), "it goes on");
    }
}
/// Pi on a model of Antigravity's starts with a profile that is for those, whether somebody chose the model or its starter runs on it.
/// (No adapter of Pi's is there yet, so nothing but the profile can tell.)
#[test]
fn a_start_has_its_profile_for_the_model_that_it_will_run_on() {
    use crate::{harness::Chosen, library};
    let mut hand = Hand::new();
    let place = |path: &str| Place::new(path).unwrap();
    hand.desk.there.0.borrow().files.put("/home/ada/main/agents/for-agy.md", "---\nharnesses: [antigravity]\n---\nPaint.");
    let line = |text: &str| Line::new(text).unwrap();
    let [on_agy, on_google] = ["antigravity-work/gemini-3-pro", "google/gemini-3-pro"].map(line);
    hand.desk.does(|cx| {
        library::reads_from(cx, library::Folders { skills: None, instructions: Some(place("/home/ada/main")), own: vec![] });
        library::needs(cx, None);
        for (n, model) in [(71, &on_agy), (72, &on_google)] {
            let (agent, child, new) = (AgentId::here(n), ChildKey::new(n).unwrap(), activity::testing::new(n));
            policy::begins(cx, agent, policy::Origin::new(StartedBy::User { role: AgentRole::TabAgent, asked: None }, None, Confinement::None, true)).unwrap();
            activity::comes(cx, agent, activity::New { harness: "pi".parse().unwrap(), ..new });
            activity::began(cx, agent, child);
            let model = Fact::Model(ModelFact { model: model.clone(), provider: None, thinking: None });
            activity::saw(cx, agent, child, Seen { began: None, conversation: None, facts: vec![model] }).unwrap();
        }
    });
    hand.desk.later(Duration::ZERO);
    hand.desk.works("Reads { root");
    hand.desk.does(|cx| {
        let has_it = |model: Option<&Line>, starter: Option<u64>| {
            let by = starter.map_or(StartedBy::User { role: AgentRole::TabAgent, asked: None }, |starter| StartedBy::Agent {
                agent: AgentId::here(starter),
                place: Reach::OwnSession,
                beside: false,
                for_job: false,
                asked: None,
            });
            let agent = AgentId::here(70);
            let plain = super::super::start::plain(launch::Owner::Agent(agent), agent, "pi".parse().unwrap(), by, (place("/home/ada"), None));
            let chosen = Chosen { profile: Some(line("for-agy")), model: model.cloned(), ..Chosen::default() };
            let new = Some(Box::new(harness::Wish { chosen, ..plain }));
            let start = super::super::start::Start { tab: None, new, ..super::super::start::Start::on(cx, agent) };
            match start.wish(cx).map(drop).map_err(|why| why.code()) {
                Err(ErrorCode::NotFound) => false,
                Ok(()) | Err(ErrorCode::Unsupported) => true,
                other => panic!("{other:?}"),
            }
        };
        assert_eq!([Some(&on_agy), Some(&on_google), None].map(|model| has_it(model, None)), [true, false, false]);
        assert_eq!([71, 72].map(|starter| has_it(None, Some(starter))), [true, false]);
        assert!(has_it(Some(&line("inherit")), Some(71)) && !has_it(Some(&on_google), Some(71)), "what somebody chose comes first");
    });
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
    hand.looks_at(tab);
    assert!(!hand.is_looking());

    hand.desk.there.0.borrow().files.mode(PROGRAM, 0o755);
    assert_eq!(hand.asks(AgentResume { prompt: Some(text("Go on")), ..as_conversation() }), Pending);
    hand.looked();
    assert_eq!(hand.desk.model()[Sessions].tab(tab).unwrap().child(), Some(old), "the last screen stays until the next one runs");
    let new = hand.runs();
    let (started, is_shown) = (hand.started(), hand.desk.model()[Sessions].tab(tab).unwrap().child());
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
    hand.runs();
    assert_eq!((hand.started().agent, hand.argv()[1].as_str()), (its.agent, "--new"));
}
/// It is told to end, and has written its first turn before it did: that isn't lost.
#[test]
fn a_conversation_that_is_written_while_it_ends_goes_on() {
    let mut hand = Hand::new();
    let its = hand.starts(start(None));
    hand.says(its.agent, json!([]));
    assert_eq!(hand.asks(restart(its.agent)), Done);
    hand.looked();
    hand.turn(its.agent, true);
    hand.turn(its.agent, false);
    hand.is_kept(its.agent);
    let conversation = hand.conversation(its.agent);
    hand.ends_as_told();
    hand.looked();
    hand.runs();
    assert_eq!(hand.argv()[1..], ["--go-on", &conversation]);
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

/// Flags with which a harness asks less are given again by the user, and by nobody else.
#[test]
fn flags_that_weaken_need_the_user() {
    let mut hand = Hand::new();
    let its = hand.starts(AgentStart { flags: Some(vec!["--ask-nothing".into()]), ..start(None) });
    hand.turn(its.agent, true);
    hand.turn(its.agent, false);
    hand.is_kept(its.agent);
    let mut other = hand.agent(None, Level::Free);
    let mut script = hand.desk.program(for_script());
    let with = |all: &[&str]| AgentStart { flags: Some(all.iter().map(|it| it.to_string()).collect()), ..start(None) };
    assert_eq!(hand.said(&mut other, with(&["--fast"])), Refused(ErrorCode::UserOnly));
    assert_eq!(hand.asks(with(&["--go-on", "x"])), Refused(ErrorCode::BadArguments));
    for (by, has) in [(0, false), (1, true), (2, false)] {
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

    let own = hand.started_by(&mut beside, start(its.session)).agent;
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
    assert_eq!(hand.asks(resume(its.agent)), Pending);
    hand.desk.asks(&mut hand.window, stop());
    assert_eq!(hand.desk.heard(&mut hand.window), [Done, finished(Refused(ErrorCode::Cancelled))]);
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
    assert_eq!(hand.desk.model()[Sessions].tab(its.tab.unwrap()).unwrap().child(), Some(old));
    let new = hand.runs();
    assert_eq!(hand.desk.model()[Sessions].tab(its.tab.unwrap()).unwrap().child(), Some(new));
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
    assert!(!hand.is_looking() && hand.desk.model()[Sessions].later.is_empty());
}

/// The user's no takes away what waits, also while its program is being looked for. And only what waits for that very offer.
#[test]
fn the_users_no_leaves_nothing_behind() {
    let later = |offer| AgentReloadLater { harness: "scripted".parse().unwrap(), offer };
    for is_looking in [false, true] {
        for (offer, goes) in [(OfferKind::Version, true), (OfferKind::Files, false)] {
            let mut hand = Hand::new();
            let its = hand.talks();
            hand.desk.does(|cx| set_needs(cx, its.agent, OfferKind::Version, true));
            hand.turn(its.agent, true);
            let changed = AgentRestart { which: AgentSet::Changed(ChangedAgents { harness: "scripted".parse().unwrap(), offer: OfferKind::Version }), losing_work: None };
            assert_eq!(hand.asks(changed), Done);
            let need = &hand.shown(its.tab.unwrap()).unwrap().needs.unwrap()[0];
            assert_eq!((need.offer, need.restart, need.state), (Some(OfferKind::Version), true, deckhand_protocol::view::NeedState::Queued));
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
            assert_eq!((hand.desk.model()[Sessions].later.is_empty(), hand.desk.is_at_work("End(")), (goes, !goes), "{is_looking}, {offer:?}");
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
    assert!(hand.has(its.agent) && !hand.is_looking() && hand.desk.model()[Sessions].later.is_empty());
}

#[test]
fn it_reads_its_settings_once_it_is_idle() {
    let mut hand = Hand::new();
    let [idle, busy, old] = [(); 3].map(|()| hand.talks().agent);
    hand.turn(busy, true);
    hand.desk.does(|cx| {
        [idle, busy].iter().for_each(|agent| set_needs(cx, *agent, OfferKind::Files, false));
        set_needs(cx, old, OfferKind::Files, true);
    });
    let reload = |offer| AgentReload { which: AgentSet::Changed(ChangedAgents { harness: "scripted".parse().unwrap(), offer }) };
    hand.desk.asks(&mut hand.window, reload(OfferKind::Files));
    let reply = hand.desk.reply::<AgentReload>(&mut hand.window);
    assert_eq!((reply.now, reply.once_idle, reply.cant), (vec![idle], vec![busy], vec![old]));
    let told = |hand: &Hand| told(hand.desk.model()).unwrap().to_string();
    assert_eq!(told(&hand), format!("{idle} reloads"));
    hand.turn(busy, false);
    hand.desk.later(Duration::ZERO);
    assert_eq!(told(&hand), format!("{busy} reloads"));
    // It is on its way, so its row is there and it isn't told twice. One that had begun a turn by then says so, and waits for the next time.
    assert!(hand.waits(busy).is_some());
    hand.desk.does(|cx| set_told(cx, "nothing"));
    hand.desk.later(Duration::from_millis(500));
    assert_eq!(told(&hand), "nothing");
    hand.answers(busy, Err(ErrorCode::NotNow));
    hand.desk.later(Duration::from_secs(5));
    assert_eq!(told(&hand), format!("{busy} reloads"));
    // Whatever else it says lasts, and is said once.
    hand.answers(busy, Err(ErrorCode::Busy));
    assert!(hand.waits(busy).is_none());
    assert_eq!(hand.asks(reload(OfferKind::Tools)), Refused(ErrorCode::NotFound));
    hand.desk.does(|cx| [idle, busy].iter().for_each(|agent| set_needs(cx, *agent, OfferKind::Files, true)));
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
    hand.desk.later(Duration::ZERO);
    assert!(!hand.is_looking(), "an agent's look is none");

    hand.looks_at(first.tab.unwrap());
    hand.looked();
    hand.runs();
    assert!(!hand.argv().contains(&"--ask-nothing".into()) && hand.argv()[1] == "--go-on");
    // Its program went, so the next one ends with a reason, and a second look doesn't try again.
    hand.desk.there.0.borrow().files.mode(PROGRAM, 0o644);
    hand.looks_at(second.tab.unwrap());
    hand.looked();
    assert!(hand.why(second.tab.unwrap()).unwrap().contains("isn't installed"));
    hand.looks_at(first.tab.unwrap());
    hand.looks_at(second.tab.unwrap());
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
    hand.desk.does(|cx| cx.model[Sessions].sessions.change(&session).unwrap().atlas = true);
    hand.reboots();
    hand.looks_at(its.tab.unwrap());
    assert!(!hand.is_looking());
    let mut agent = hand.agent(None, Level::Free);
    assert_eq!(hand.said(&mut agent, resume(its.agent)), Refused(ErrorCode::UserOnly));
    assert_eq!(hand.asks(resume(its.agent)), Pending);
    assert!(hand.is_looking());
}

fn does_nothing(hand: &Hand, agent: AgentId) -> bool {
    matches!(activity::does(hand.desk.model(), agent).unwrap().0, ActivityState::Idle(_))
}
/// A harness that takes no prompt with its start gets it once it can be told, before whatever else waits, and once.
#[test]
fn a_prompt_that_had_to_wait_is_given_once() {
    let mut hand = Hand::new();
    let its = hand.talks();
    hand.desk.does(|cx| _ = cx.model[Sessions].first.insert(its.agent, text("Build it")));
    hand.desk.later(Duration::ZERO);
    let told = told(hand.desk.model()).unwrap().to_string();
    assert_eq!(told, format!("{} is given Build it", its.agent));
    assert!(hand.desk.model()[Sessions].first.is_empty() && does_nothing(&hand, its.agent), "its program takes no paste yet");
    // It is typed as any other text, and the agent counts as at work once its program has Enter.
    let child = hand.child(its.agent);
    hand.desk.later(Duration::from_millis(250));
    hand.prints(child, "\x1b[?2004h");
    for typed in ["\x1b[200~Build it\x1b[201~", "\x1b[200~Build it\x1b[201~\r"] {
        assert!(does_nothing(&hand, its.agent));
        hand.desk.later(Duration::from_millis(100));
        hand.desk.holder(|holder| holder.reads_all());
        assert_eq!(hand.desk.there.0.borrow().holder.got(child).0, typed.as_bytes());
        hand.desk.holder(|holder| holder.reads_input(child, usize::MAX));
    }
    assert!(!does_nothing(&hand, its.agent));
}
/// What the user has begun to type goes with the program, so whatever waits until the agent is idle waits for that, too.
#[test]
fn a_restart_that_waits_loses_no_line_that_the_user_has_begun() {
    let mut hand = Hand::new();
    let its = hand.talks();
    let child = hand.child(its.agent);
    hand.prints(child, "\x1b[?2004h");
    let types = |hand: &mut Hand, keys: &str| {
        hand.desk.happens(|cx| terminal::testing::user_types(cx, child, keys));
        hand.desk.holder(|holder| holder.reads_all());
        hand.desk.holder(|holder| holder.reads_input(child, usize::MAX));
    };
    types(&mut hand, "a dr");
    hand.desk.asks(&mut hand.window, restart_all());
    assert_eq!(hand.desk.reply::<AgentRestart>(&mut hand.window).once_idle, [its.agent]);
    types(&mut hand, "aft\r");
    hand.desk.later(Duration::from_secs(20));
    assert!(!hand.is_looking(), "it was just sent off");
    hand.turn(its.agent, true);
    hand.turn(its.agent, false);
    hand.desk.later(Duration::from_secs(20));
    assert!(hand.is_looking());
}

// ---- what waits

fn later(offer: OfferKind) -> AgentReloadLater {
    AgentReloadLater { harness: "scripted".parse().unwrap(), offer }
}
fn set(what: AgentSet) -> [Command; 2] {
    [AgentRestart { which: what.clone(), losing_work: None }.into(), AgentReload { which: what }.into()]
}
fn all_of_them() -> AgentSet {
    AgentSet::All(AllAgents { harness: "scripted".parse().unwrap() })
}

/// What its harness refuses for good is said once, also if that is called `busy`.
#[test]
fn a_harness_that_refuses_leaves_nothing_waiting() {
    let mut hand = Hand::new();
    let its = hand.talks();
    hand.desk.there.0.borrow().files.mode("/home/ada/bin", 0);
    hand.desk.asks(&mut hand.window, restart_all());
    assert_eq!(hand.desk.reply::<AgentRestart>(&mut hand.window).now, [its.agent]);
    hand.looked();
    assert!(hand.waits(its.agent).is_none() && hand.why(its.tab.unwrap()).unwrap().contains("couldn't look everywhere"));
    hand.desk.later(Duration::from_secs(20));
    assert!(!hand.is_looking() && hand.has(its.agent));
}

/// One that waits for its quota can be in a turn, or have something in the background, all the same.
#[test]
fn a_quota_hides_nothing_that_would_be_lost() {
    let began = json!({ "fact": "task_began", "task": "bg1", "kind": "command", "title": "build" });
    for (does, words) in [(json!({ "fact": "turn_began", "prompt": "Go" }), "is at work"), (began, "in the background")] {
        let mut hand = Hand::new();
        let its = hand.talks();
        hand.says(its.agent, json!([does, { "fact": "quota_exhausted" }]));
        assert!(matches!(activity::does(hand.desk.model(), its.agent).unwrap().0, ActivityState::Parked(_)));
        hand.desk.asks(&mut hand.window, restart_all());
        assert_eq!(hand.desk.reply::<AgentRestart>(&mut hand.window).once_idle, [its.agent]);
        assert!(!hand.is_looking());
        let asked = hand.asks(restart(its.agent));
        assert!(matches!(&asked, Asks(_, said, _) if said.contains(words)), "{asked:?}");
    }
    // Only that: nothing runs, so nothing is lost.
    let mut hand = Hand::new();
    let its = hand.talks();
    hand.says(its.agent, json!([{ "fact": "quota_exhausted" }]));
    assert_eq!(hand.asks(restart(its.agent)), Done);
}

/// A certain one is waited for from the moment in which it begins a turn. The user sees that, and their no takes it away: any no for its
/// harness, as nobody said what it is for.
#[test]
fn a_certain_one_that_begins_a_turn_is_seen_to_wait() {
    let mut hand = Hand::new();
    let its = hand.talks();
    assert_eq!(hand.asks(restart(its.agent)), Done);
    assert!(hand.is_looking());
    hand.turn(its.agent, true);
    hand.looked();
    let needs = hand.shown(its.tab.unwrap()).unwrap().needs.unwrap();
    assert_eq!((needs[0].offer, needs[0].restart), (None, true));
    assert_eq!(hand.asks(later(OfferKind::Version)), Done);
    hand.turn(its.agent, false);
    hand.desk.later(Duration::from_secs(20));
    assert!(!hand.is_looking() && hand.waits(its.agent).is_none() && hand.shown(its.tab.unwrap()).unwrap().needs.is_none());
}

/// A reload is on its way, and the user says no, or wants something else. What its harness answers then changes nothing.
#[test]
fn an_answer_that_comes_after_the_users_no_changes_nothing() {
    let mut hand = Hand::new();
    let its = hand.talks();
    let reload = || AgentReload { which: all_of_them() };
    assert_eq!(hand.asks(reload()), Done);
    let made = hand.waits(its.agent).expect("it is there until its harness has answered").made;
    assert_eq!(hand.asks(later(OfferKind::Files)), Done);
    hand.answers(its.agent, Err(ErrorCode::NotNow));
    assert!(hand.waits(its.agent).is_none());
    // The same wish once more is another one: the first answer isn't about it.
    assert_eq!(hand.asks(reload()), Done);
    assert_eq!(hand.asks(reload()), Done);
    let newer = hand.waits(its.agent).unwrap().made;
    hand.answers(its.agent, Ok(()));
    assert_eq!((hand.waits(its.agent).map(|later| later.made), made == newer), (Some(newer), false));
    hand.desk.later(Duration::ZERO);
    hand.answers(its.agent, Ok(()));
    assert!(hand.waits(its.agent).is_none());
}

/// Whatever stands beside it stays where it is.
#[test]
fn it_goes_on_beside_other_tabs_and_splits_as_they_are() {
    let mut hand = Hand::new();
    let its = hand.talks();
    let session = its.session.unwrap();
    hand.desk.does(|cx| {
        put(cx, tab_of(901), session, "sh", None);
        put(cx, tab_of(902), session, "notes", None);
        let pane = cx.model[Sessions].layout(session).unwrap().pane_of(tab_of(901)).unwrap();
        change(cx, session, Change::Move { tab: tab_of(902), to: To::Edge { pane, at: Direction::Right }, front: Front::Shown }).unwrap();
    });
    let before = drawn(&mut hand.desk, &mut hand.window, session);
    assert!(before.contains("901") && before.contains("902") && before.contains("across"), "{before}");
    assert_eq!(hand.asks(restart(its.agent)), Done);
    hand.looked();
    hand.ends_as_told();
    hand.looked();
    hand.runs();
    assert_eq!(drawn(&mut hand.desk, &mut hand.window, session), before);
}

/// What would be lost is said, of each thing that it can do.
#[test]
fn the_user_reads_what_ends_with_it() {
    let asks = json!({ "fact": "dialog_opened", "dialog": "d1", "question": "Push it?" });
    let runs = json!({ "fact": "task_began", "task": "bg1", "kind": "command", "title": "build" });
    for (fact, words) in [(asks, "waits for your answer"), (runs, "in the background")] {
        let mut hand = Hand::new();
        let its = hand.talks();
        hand.says(its.agent, json!([fact]));
        for command in [Command::from(restart(its.agent)), AgentStop { agent: AgentRef::Agent(its.agent) }.into()] {
            let asked = hand.asks(command);
            assert!(matches!(&asked, Asks(_, said, _) if said.contains(words)), "{asked:?}");
            assert!(hand.has(its.agent) && !hand.is_looking());
        }
    }
}

// ---- a start that comes to nothing

/// Its session is there for it alone, and somebody put another tab beside it meanwhile.
#[test]
fn a_start_that_fails_takes_its_tab_and_only_an_empty_session() {
    let mut hand = Hand::new();
    hand.desk.there.0.borrow().files.mode(PROGRAM, 0o644);
    for has_another in [false, true] {
        assert_eq!(hand.asks(start(None)), Pending);
        let session = *hand.desk.model()[Sessions].sessions.iter().next().unwrap().0;
        let tab = *hand.desk.model()[Sessions].tabs.iter().next().unwrap().0;
        assert!(hand.desk.model()[Workspace].knows_session(session));
        if has_another {
            hand.desk.does(|cx| put(cx, tab_of(901), session, "sh", None));
        }
        hand.looked();
        assert_eq!(hand.desk.answer(&mut hand.window), finished(Refused(ErrorCode::NotInstalled)));
        let sessions = &hand.desk.model()[Sessions];
        assert_eq!((sessions.tab(tab).is_ok(), sessions.session(session).is_ok(), hand.desk.model()[Workspace].knows_session(session)), (false, has_another, has_another));
    }
}

/// From the first moment of its tab until its program has ended it is that very one, and whoever waits for a start that is taken away
/// hears that at once.
#[test]
fn it_is_starting_until_it_runs_and_nobody_waits_for_nothing() {
    use deckhand_protocol::command::desk::TabClose;
    let mut hand = Hand::new();
    let keyed = || AgentStart { key: Some(Line::new("reviewer").unwrap()), ..start(None) };
    let same = |hand: &mut Hand| {
        hand.desk.asks(&mut hand.window, keyed());
        let again = hand.desk.reply::<AgentStart>(&mut hand.window);
        assert_eq!((again.already_running, hand.desk.model()[Sessions].tabs.len()), (Some(true), 1));
        again.agent
    };
    assert_eq!(hand.asks(keyed()), Pending);
    let agent = same(&mut hand);
    hand.looked();
    assert_eq!(same(&mut hand), agent, "the holder hasn't said yet that it runs");
    assert_eq!(hand.asks(resume(agent)), Refused(ErrorCode::Busy));
    hand.runs();
    assert_eq!((hand.started().agent, same(&mut hand)), (agent, agent));

    hand.exits(agent);
    let gone = finished(Refused(ErrorCode::Cancelled));
    assert_eq!(hand.asks(resume(agent)), Pending);
    hand.desk.asks(&mut hand.window, AgentStop { agent: AgentRef::Agent(agent) });
    let said = hand.desk.heard(&mut hand.window);
    assert!(said.len() == 2 && said.contains(&Done) && said.contains(&gone), "{said:?}");
    let session = Some(*hand.desk.model()[Sessions].sessions.iter().next().unwrap().0);
    assert_eq!(hand.asks(start(session)), Pending);
    let tab = *hand.desk.model()[Sessions].tabs.iter().last().unwrap().0;
    hand.desk.asks(&mut hand.window, TabClose { tab, comments: None, unsaved: None });
    let said = hand.desk.heard(&mut hand.window);
    assert!(said.len() == 2 && said.contains(&Done) && said.contains(&gone), "{said:?}");
}

/// It ends before it ever ran: whoever waits hears it, and its tab goes.
#[test]
fn an_end_before_it_ran_is_an_answer() {
    let mut hand = Hand::new();
    assert_eq!(hand.asks(start(None)), Pending);
    hand.looked();
    hand.desk.holder_dies();
    hand.desk.attaches();
    assert_eq!(hand.desk.answer(&mut hand.window), finished(Refused(ErrorCode::ProgramFailed)));
    assert!(hand.desk.model()[Sessions].tabs.is_empty() && hand.desk.model()[Sessions].sessions.is_empty());
    assert_eq!(hand.asks(start(None)), Pending);
    hand.looked();
    hand.again(Ends::PowerCut);
    assert!(hand.desk.model()[Sessions].tabs.is_empty() && hand.desk.model()[Sessions].sessions.is_empty());
}

#[test]
fn a_start_waits_for_the_pane_that_comes_with_its_tab() {
    use deckhand_protocol::message::{ClientMessage, PaneSize, Panes};
    for comes in [true, false] {
        let mut hand = Hand::new();
        let unseen = || AgentStart { size: Some(deckhand_protocol::command::desk::StartSize::NotLaidOut), ..start(None) };
        assert_eq!(hand.asks(unseen()), Pending);
        assert!(!hand.is_looking());
        if comes {
            let sessions = &hand.desk.model()[Sessions];
            let pane = sessions.layout(*sessions.sessions.iter().next().unwrap().0).unwrap().panes().next().unwrap();
            let grid = serde_json::from_value(json!({ "cols": 101, "rows": 37, "width": 1010, "height": 740 })).unwrap();
            hand.desk.says(&hand.window, &ClientMessage::Panes(Panes { panes: vec![PaneSize { pane, grid }], room: None }));
        } else {
            hand.desk.later(Duration::from_secs(3));
        }
        hand.looked();
        hand.runs();
        hand.started();
        let role = format!("{:?}", hand.desk.there.0.borrow().holder.ran.last().unwrap().launch.role);
        assert_eq!(role.contains("columns: 101"), comes, "{role}");
    }
}

/// One that had ended before the new core stays so. That the user opens its session again is what has it go on.
#[test]
fn one_that_had_ended_isnt_brought_back_by_a_look() {
    let mut hand = Hand::new();
    let its = hand.talks();
    let tab = its.tab.unwrap();
    hand.exits(its.agent);
    for how in [Ends::Killed, Ends::PowerCut] {
        hand.desk.runs(&mut hand.window, "act build");
        // (they look before there is a holder that could say anything)
        hand.desk.restart(how);
        hand.knows();
        hand.window = looks(&mut hand.desk);
        hand.looks_at(tab);
        hand.desk.attaches();
        hand.desk.later(Duration::ZERO);
        assert!(!hand.is_looking());
    }
    hand.desk.does_as(&hand.window, |cx| opens_again(cx, its.session.unwrap()));
    assert!(hand.is_looking());
}

// ---- whoever asks is judged

#[test]
fn a_sandbox_is_refused_before_there_is_a_tab() {
    let mut hand = Hand::new();
    let placement = Some(Placement::Sandbox(deckhand_protocol::id::SandboxId::new(1_u64)));
    assert_eq!(hand.asks(AgentStart { placement, ..start(None) }), Refused(ErrorCode::NoSandbox));
    assert!(!hand.is_looking() && hand.desk.model()[Sessions].tabs.is_empty() && hand.desk.model()[Sessions].sessions.is_empty());
}

#[test]
fn a_plugin_that_may_start_programs_may_not_write_to_an_agent() {
    use deckhand_protocol::plugin::PluginCapability::{RunProcess, SendText};
    let mut hand = Hand::new();
    let its = hand.talks();
    hand.exits(its.agent);
    let mut starts = hand.desk.plugin("clock", &[RunProcess]);
    let told = |words| AgentResume { prompt: Some(text(words)), ..resume(its.agent) };
    for words in ["", "Go on"] {
        assert_eq!(hand.said(&mut starts, told(words)), Refused(ErrorCode::UserOnly), "{words:?}");
    }
    let mut both = hand.desk.plugin("notes", &[RunProcess, SendText]);
    assert_eq!(hand.said(&mut both, told("Go on")), Pending);
    hand.looked();
    hand.runs();
    hand.exits(its.agent);
    assert_eq!(hand.said(&mut starts, resume(its.agent)), Pending);
}

/// The user mutes it after it was let through, and before its program is found.
#[test]
fn one_that_is_muted_meanwhile_is_told_nothing() {
    let mut hand = Hand::new();
    let its = hand.talks();
    hand.exits(its.agent);
    let mut other = hand.agent(None, Level::Free);
    assert_eq!(hand.said(&mut other, AgentResume { prompt: Some(text("Go on")), ..resume(its.agent) }), Pending);
    hand.desk.does(|cx| activity::mute(cx, its.agent, true));
    hand.looked();
    hand.desk.holder(|holder| holder.reads_all());
    assert!(hand.desk.there.0.borrow().holder.starting().is_empty() && !hand.has(its.agent));
    assert_eq!(hand.desk.answer(&mut other), finished(Refused(ErrorCode::Muted)));
}

/// **To go on with a prompt is never freer than to send one:** for every caller, on every level, whatever is so of the agent.
#[test]
fn a_prompt_with_which_it_goes_on_is_never_freer_than_a_message() {
    use deckhand_protocol::{
        authority::{Verdict, decide},
        command::CommandName,
        plugin::PluginCapability,
    };
    let mut hand = Hand::new();
    let its = hand.talks();
    let mut parent = hand.agent(its.session, Level::Free);
    let child = hand.started_by(&mut parent, start(its.session));
    hand.turn(child.agent, true);
    [its.agent, child.agent].into_iter().for_each(|agent| hand.exits(agent));
    let mut all = vec![("agent".to_string(), hand.agent(None, Level::Free)), ("script".into(), hand.desk.program(for_script())), ("browser".into(), hand.desk.browser())];
    for (name, may) in
        [("none", vec![]), ("runs", vec![PluginCapability::RunProcess]), ("sends", vec![PluginCapability::SendText]), ("both", vec![PluginCapability::RunProcess, PluginCapability::SendText])]
    {
        all.push((format!("plugin {name}"), hand.desk.plugin(name, &may)));
    }
    all.push(("parent".into(), parent));
    let job = AgentId::here(990);
    hand.desk.does(|cx| policy::begins(cx, job, policy::Origin::new(StartedBy::User { role: AgentRole::Job, asked: None }, None, deckhand_protocol::agent::Confinement::None, true)).unwrap());
    let elsewhere = AgentId::on(deckhand_protocol::id::MachineId([7; 8]), 1_u64);
    let nobodys = [
        Caller::Agent { agent: job, role: AgentRole::Job },
        Caller::Agent { agent: elsewhere, role: AgentRole::TabAgent },
        Caller::App { tab: its.tab.unwrap() },
        Caller::TabHost { tab: its.tab.unwrap() },
        Caller::Sandboxed { sandbox: deckhand_protocol::id::SandboxId::new(1_u64), session: its.session.unwrap() },
    ];
    let nobodys: &'static [Caller] = Box::leak(Box::new(nobodys));
    let how_free = |verdict: Result<Verdict, Refusal>| match verdict {
        Err(_) | Ok(Verdict::Refuse(_)) => 0,
        Ok(Verdict::Ask) => 1,
        Ok(_) => 2,
    };
    let mut seen = BTreeSet::new();
    let mut judges = |cx: &mut Cx<'_>, agent, name: &str| {
        // (what `agent.send` is about, whoever has that command asks here, too)
        let send = Ok(activity::target(&cx.see(), agent));
        let goes = AgentResume { prompt: Some(text("Push it")), ..resume(agent) };
        let [send, goes] = [(CommandName::AgentSend, send), (CommandName::AgentResume, goes.about(cx))]
            .map(|(command, about)| how_free(about.map(|about| decide(cx.caller.asker(&crate::engine::tokens::Given(cx.model)), command, &about))));
        assert!(goes <= send, "{name}, {agent}: {goes} and {send}");
        seen.insert((goes, send));
    };
    for (level, reach, muted) in Level::ALL.iter().flat_map(|level| [(*level, Reach::OwnSession, false), (*level, Reach::AllLocal, false), (*level, Reach::AllLocal, true)]) {
        hand.allows(level);
        let change = PolicyChange::Reach(PolicyReach { role: AgentRole::TabAgent, reach });
        assert_eq!(hand.asks(PolicySet { change, place: which::Place::Default(which::Yes) }), Done);
        for agent in [its.agent, child.agent] {
            hand.desk.does(|cx| activity::mute(cx, agent, muted));
            for (name, who) in &all {
                hand.desk.does_as(who, |cx| judges(cx, agent, name));
            }
            for who in nobodys {
                hand.desk.does(|cx| {
                    cx.caller = who;
                    judges(cx, agent, &format!("{who:?}"));
                });
            }
        }
    }
    assert!([(0, 0), (1, 1), (2, 2)].iter().all(|it| seen.contains(it)), "{seen:?}");
}

/// Without the flag that weakens it, it is still kept from what the other one kept it from.
#[test]
fn one_that_goes_on_without_its_flags_may_no_more_than_before() {
    use deckhand_protocol::agent::Confinement;
    let mut hand = Hand::new();
    let its = hand.starts(AgentStart { flags: Some(vec!["--confined=read_only".into(), "--ask-nothing".into()]), ..start(None) });
    hand.turn(its.agent, true);
    hand.turn(its.agent, false);
    hand.is_kept(its.agent);
    hand.exits(its.agent);
    let confined = |hand: &Hand| policy::origin(hand.desk.model(), &its.agent).unwrap().confinement;
    assert_eq!(confined(&hand), Confinement::ReadOnly);
    let mut other = hand.agent(None, Level::Free);
    assert_eq!(hand.said(&mut other, resume(its.agent)), Pending);
    hand.looked();
    hand.runs();
    assert_eq!(hand.desk.answer(&mut other), finished(Done));
    assert!(!hand.argv().contains(&"--ask-nothing".into()));
    assert_eq!(confined(&hand), Confinement::ReadOnly);
}

#[test]
fn a_script_gives_a_new_one_its_flags() {
    let mut hand = Hand::new();
    let mut script = hand.desk.program(for_script());
    let flags = Some(vec!["--ask-nothing".into()]);
    assert_eq!(hand.said(&mut script, AgentStart { flags, ..start(None) }), Pending);
    hand.looked();
    hand.runs();
    assert_eq!(hand.desk.answer(&mut script), finished(Done));
    assert!(hand.argv().contains(&"--ask-nothing".into()));
}

/// By where it is, and not by what it is called.
#[test]
fn a_folder_is_judged_by_where_it_leads() {
    let mut hand = Hand::new();
    let [site, _] = workspace::testing::projects(&mut hand.desk, ["/w/site", "/w/other"]);
    hand.window = looks(&mut hand.desk);
    {
        let files = &hand.desk.there.0.borrow().files;
        files.folder("/w/site/docs");
        files.folder("/home/ada/elsewhere");
        files.put("/w/site/a.txt", "a");
        files.link("/w/site/out", "/home/ada/elsewhere");
        files.link("/w/site/next", "/w/other");
    }
    let within = |folder: &str, session| AgentStart { folder: Some(deckhand_protocol::text::FileArg::new(folder).unwrap()), ..start(session) };
    let main = hand.starts(AgentStart { place: AgentPlace::Session(AsSession { project: Some(site) }), ..start(None) });
    // (an agent, on whose level a start in its own session asks nobody)
    let mut agent = hand.agent(main.session, Level::Free);
    for folder in ["/home/ada/elsewhere", "/home/ada/.ssh", "/w/site/.git"] {
        assert_eq!(hand.said(&mut agent, within(folder, main.session)), Refused(ErrorCode::OutsideProject), "{folder}");
    }
    let tabs = hand.desk.model()[Sessions].tabs.len();
    for (folder, why) in [("/w/site/out", ErrorCode::OutsideProject), ("/w/site/next", ErrorCode::OutsideProject), ("/w/site/a.txt", ErrorCode::WrongKind), ("/w/site/none", ErrorCode::NotFound)] {
        assert_eq!(hand.said(&mut agent, within(folder, main.session)), Pending, "{folder}");
        hand.desk.works("LooksIn {");
        assert_eq!(hand.desk.answer(&mut agent), finished(Refused(why)), "{folder}");
        assert_eq!(hand.desk.model()[Sessions].tabs.len(), tabs, "{folder}");
    }
    hand.started_by(&mut agent, within("/w/site/docs", main.session));
    assert_eq!(&*hand.desk.there.0.borrow().holder.ran.last().unwrap().launch.cwd, "/w/site/docs");
}

/// Neither by name, nor with all of them. Nobody is left then, so nobody is asked anything.
#[test]
fn an_agent_starts_and_reloads_nothing_beside_it() {
    let mut hand = Hand::new();
    let (its, atlas) = (hand.talks(), hand.talks());
    hand.desk.does(|cx| cx.model[Sessions].sessions.change(&atlas.session.unwrap()).unwrap().atlas = true);
    for level in [Level::Balanced, Level::Free] {
        let mut beside = hand.agent(its.session, level);
        for (which, why) in [(AgentSet::One(one(its.agent)), ErrorCode::UserOnly), (AgentSet::One(one(atlas.agent)), ErrorCode::UserOnly), (all_of_them(), ErrorCode::NotFound)] {
            for command in set(which.clone()) {
                assert_eq!(hand.said(&mut beside, command), Refused(why), "{level:?} {which:?}");
            }
        }
    }
}

/// To close its tab is to end it: whoever may not do the one may not do the other.
#[test]
fn a_tab_that_the_user_typed_in_is_theirs_to_close() {
    use deckhand_protocol::command::desk::TabClose;
    let mut hand = Hand::new();
    let main = hand.talks();
    let mut parent = hand.agent(main.session, Level::Free);
    let its = hand.started_by(&mut parent, start(main.session));
    hand.turn(its.agent, true);
    hand.turn(its.agent, false);
    let child = hand.child(its.agent);
    hand.desk.does(|cx| cx.tell(terminal::News::Typed { child, by: Caller::UserHere {}, sent_off: None }));
    let mut script = hand.desk.program(for_script());
    let close = || TabClose { tab: its.tab.unwrap(), comments: None, unsaved: None };
    assert_eq!(hand.said(&mut script, close()), Refused(ErrorCode::TakenOver));
    assert_eq!(hand.said(&mut script, AgentStop { agent: AgentRef::Agent(its.agent) }), Refused(ErrorCode::TakenOver));
    assert!(hand.has(its.agent) && hand.shown(its.tab.unwrap()).is_some());
}

// ---- who sees what

#[test]
fn a_tabs_title_and_its_reason_tell_no_more_than_its_agent_does() {
    let mut hand = Hand::new();
    let mut browser = hand.desk.browser();
    hand.desk.watch(&mut browser, &[ViewName::Tabs]);
    // (the cut is in the middle of what is secret)
    let words = ["See /home/ada/private/site ", "and then do it with ", "password", "=hunter2", "hunter3hunter4"].concat();
    assert_eq!(hand.asks(AgentStart { prompt: Some(text(&words)), ..start(None) }), Pending);
    let title = |hand: &mut Hand, who: &mut Someone| {
        assert!(hand.desk.hears(who).is_empty());
        who.views.views().tabs.as_ref().unwrap().0.values().next().unwrap().title.to_string()
    };
    for running in [false, true] {
        if running {
            hand.looked();
            hand.runs();
            hand.started();
        }
        let told = title(&mut hand, &mut browser);
        assert!(told.contains("site") && !told.contains("/home/ada/private") && !told.contains("hunter"), "{told}");
    }
    assert!(!hand.desk.model()[Sessions].tabs.iter().next().unwrap().1.title.told().contains("hunter"));
    let its = *hand.desk.model()[Sessions].tabs.iter().next().unwrap().0;
    hand.desk.does(|cx| _ = cx.model[Sessions].why.insert(its, Words::new("There is no /home/ada/private/site.")));
    assert!(hand.why(its).unwrap().contains("/home/ada/private"));
    assert!(hand.desk.hears(&mut browser).is_empty());
    let TabShows::Agent(it) = &browser.views.views().tabs.as_ref().unwrap().0[&its].shows else { panic!() };
    assert!(!it.banner.as_ref().unwrap().text.as_str().contains("/home/ada"));
}

fn on_another_account(hand: &mut Hand, agent: AgentId) {
    let account = activity::Account { name: Line::new("other").unwrap(), folder: Place::new("/home/ada/.other").unwrap() };
    hand.desk.does(|cx| activity::known(cx, agent, |known| known.account = Some(account)));
}

/// Not shown is not there, whatever is asked of it.
#[test]
fn an_agent_of_another_account_isnt_there() {
    use deckhand_protocol::command::desk::{PaneEqualize, TabClose, TabMove};
    let mut hand = Hand::new();
    let its = hand.talks();
    let (tab, session) = (its.tab.unwrap(), its.session.unwrap());
    let mut reader = hand.agent(None, Level::Free);
    on_another_account(&mut hand, its.agent);
    hand.desk.watch(&mut reader, &[ViewName::Tabs, ViewName::Panes]);
    let views = reader.views.views();
    assert!(!views.tabs.as_ref().unwrap().0.contains_key(&tab) && !views.panes.as_ref().unwrap().0.contains_key(&session));
    let pane = hand.desk.model()[Sessions].layout(session).unwrap().panes().next().unwrap();
    for ended in [false, true] {
        if ended {
            hand.exits(its.agent);
        }
        let [again, reload] = set(AgentSet::One(one(its.agent)));
        let asked: [Command; 8] = [
            TabFocus { tab }.into(),
            TabMove { tab, pane, index: None }.into(),
            TabClose { tab, comments: None, unsaved: None }.into(),
            PaneEqualize { session: Some(session) }.into(),
            again,
            reload,
            resume(its.agent).into(),
            AgentStop { agent: AgentRef::Agent(its.agent) }.into(),
        ];
        for command in asked {
            let name = command.name();
            assert_eq!(hand.said(&mut reader, command), Refused(ErrorCode::NotFound), "{name}, {ended}");
        }
        assert_eq!(hand.said(&mut reader, start(Some(session))), Refused(ErrorCode::NotFound));
    }
}

/// Once its tab is gone, too.
#[test]
fn a_notice_about_an_agent_is_for_those_who_may_see_it() {
    use deckhand_protocol::command::desk::{NoticeList, TabClose};
    let mut hand = Hand::new();
    let main = hand.talks();
    let its = hand.starts(start(main.session));
    hand.turn(its.agent, true);
    hand.turn(its.agent, false);
    let mut reader = hand.agent(None, Level::Free);
    on_another_account(&mut hand, its.agent);
    assert_eq!(hand.asks(AgentReload { which: AgentSet::One(one(its.agent)) }), Done);
    // (its harness never answers)
    hand.desk.later(Duration::from_secs(2));
    hand.notices();
    let sees = |desk: &mut Desk, who: &mut Someone| {
        desk.asks(who, NoticeList { limit: None, after: None });
        desk.reply::<NoticeList>(who).notices.iter().any(|row| row.tab == its.tab)
    };
    assert_eq!((sees(&mut hand.desk, &mut hand.window), sees(&mut hand.desk, &mut reader)), (true, false));
    hand.exits(its.agent);
    assert_eq!(hand.asks(TabClose { tab: its.tab.unwrap(), comments: None, unsaved: None }), Done);
    assert!(!sees(&mut hand.desk, &mut reader));
}

// ---- what the review of 26 December found

#[test]
fn a_new_question_or_lost_reach_prevents_the_start_itself() {
    for prompted in [true, false] {
        let mut hand = Hand::new();
        let its = hand.talks();
        hand.exits(its.agent);
        let mut other = hand.agent(None, Level::Free);
        let command = AgentResume { prompt: prompted.then(|| text("Go on")), ..resume(its.agent) };
        assert_eq!(hand.said(&mut other, command), Pending);
        if prompted {
            hand.allows(Level::Strict);
        } else {
            let change = PolicyChange::Reach(PolicyReach { role: AgentRole::TabAgent, reach: Reach::OwnSession });
            assert_eq!(hand.asks(PolicySet { change, place: which::Place::Default(which::Yes) }), Done);
        }
        if hand.is_looking() {
            hand.looked();
        }
        hand.desk.holder(|holder| holder.reads_all());
        assert!(hand.desk.there.0.borrow().holder.starting().is_empty());
        assert!(!hand.has(its.agent));
    }
}

#[test]
fn a_queued_reload_does_not_keep_rights_that_were_taken_away() {
    let mut hand = Hand::new();
    let its = hand.talks();
    let mut other = hand.agent(None, Level::Free);
    hand.turn(its.agent, true);
    let reload = AgentReload { which: AgentSet::One(one(its.agent)) };
    let said = hand.said(&mut other, reload);
    if matches!(said, Asks(..)) {
        let (ask, _, token) = hand.desk.question(&mut hand.window).unwrap();
        assert_eq!(hand.asks(ConfirmAccept { ask, token }), Done);
        assert_eq!(hand.desk.answer(&mut other), finished(Done));
    } else {
        assert_eq!(said, Done);
    }
    assert!(hand.waits(its.agent).is_some());
    let change = PolicyChange::Reach(PolicyReach { role: AgentRole::TabAgent, reach: Reach::OwnSession });
    assert_eq!(hand.asks(PolicySet { change, place: which::Place::Default(which::Yes) }), Done);
    hand.turn(its.agent, false);
    hand.desk.later(Duration::ZERO);
    assert!(told(hand.desk.model()).is_none());
    assert!(hand.waits(its.agent).is_none());
}

#[test]
fn an_old_lookup_cannot_refuse_an_identical_new_resume() {
    let mut hand = Hand::new();
    let its = hand.talks();
    hand.exits(its.agent);
    assert_eq!(hand.asks(resume(its.agent)), Pending);
    let old = *hand.desk.there.0.borrow().jobs.iter().find(|(_, job)| format!("{job:?}").contains("Looks { harness")).unwrap().0;
    hand.desk.asks(&mut hand.window, AgentStop { agent: AgentRef::Agent(its.agent) });
    assert_eq!(hand.desk.heard(&mut hand.window), [Done, finished(Refused(ErrorCode::Cancelled))]);
    assert_eq!(hand.asks(resume(its.agent)), Pending);
    hand.desk.there.0.borrow().files.mode(PROGRAM, 0o644);
    hand.desk.works_in(old, true);
    assert!(hand.desk.hears(&mut hand.window).is_empty());
    hand.desk.there.0.borrow().files.mode(PROGRAM, 0o755);
    hand.looked();
    hand.runs();
    assert_eq!(hand.started().agent, its.agent);
}

#[test]
fn a_different_listed_project_is_not_a_session_folder() {
    let mut hand = Hand::new();
    let [site, _] = workspace::testing::projects(&mut hand.desk, ["/w/site", "/w/other"]);
    hand.window = looks(&mut hand.desk);
    let command = AgentStart { place: AgentPlace::Session(AsSession { project: Some(site) }), folder: Some(deckhand_protocol::text::FileArg::new("/w/other").unwrap()), ..start(None) };
    match hand.asks(command) {
        Pending => {
            hand.looked();
            assert_eq!(hand.desk.answer(&mut hand.window), finished(Refused(ErrorCode::OutsideProject)));
        }
        said => assert_eq!(said, Refused(ErrorCode::OutsideProject)),
    }
    assert!(hand.desk.model()[Sessions].sessions.is_empty());
    hand.desk.holder(|holder| holder.reads_all());
    assert!(hand.desk.there.0.borrow().holder.starting().is_empty());
}

#[test]
fn a_resume_does_not_follow_a_changed_folder_link() {
    let mut hand = Hand::new();
    let [site] = workspace::testing::projects(&mut hand.desk, ["/w/site"]);
    hand.window = looks(&mut hand.desk);
    let files = hand.desk.there.0.borrow().files.clone();
    files.folder("/w/site/docs");
    files.folder("/home/ada/elsewhere");
    files.link("/w/site/current", "/w/site/docs");
    let main = hand.starts(AgentStart { place: AgentPlace::Session(AsSession { project: Some(site) }), ..start(None) });
    let mut parent = hand.agent(main.session, Level::Free);
    let its = hand.started_by(&mut parent, AgentStart { folder: Some(deckhand_protocol::text::FileArg::new("/w/site/current").unwrap()), ..start(main.session) });
    hand.turn(its.agent, true);
    hand.turn(its.agent, false);
    hand.is_kept(its.agent);
    hand.exits(its.agent);
    files.delete("/w/site/current");
    files.link("/w/site/current", "/home/ada/elsewhere");
    let said = hand.said(&mut parent, resume(its.agent));
    if said == Pending {
        hand.looked();
        hand.desk.holder(|holder| holder.reads_all());
        let world = hand.desk.there.0.borrow();
        for child in world.holder.starting() {
            assert_eq!(&*world.holder.launch(child).cwd, "/w/site/docs");
        }
    } else {
        assert!(matches!(said, Refused(_)));
    }
}

#[test]
fn a_key_is_not_a_way_to_read_a_hidden_agent() {
    let mut hand = Hand::new();
    let main = hand.talks();
    let mut parent = hand.agent(main.session, Level::Free);
    let keyed = || AgentStart { key: Some(Line::new("reviewer").unwrap()), ..start(main.session) };
    let its = hand.started_by(&mut parent, keyed());
    on_another_account(&mut hand, its.agent);
    assert_eq!(hand.said(&mut parent, resume(its.agent)), Refused(ErrorCode::NotFound));
    assert_eq!(hand.said(&mut parent, keyed()), Pending);
}

#[test]
fn a_reload_already_sent_is_not_sent_again_after_a_crash() {
    let mut hand = Hand::new();
    let its = hand.talks();
    assert_eq!(hand.asks(AgentReload { which: all_of_them() }), Done);
    assert_eq!(told(hand.desk.model()).unwrap(), format!("{} reloads", its.agent));
    hand.desk.does(|cx| set_told(cx, "already delivered"));
    hand.again(Ends::Killed);
    hand.turn(its.agent, true);
    hand.turn(its.agent, false);
    hand.desk.later(Duration::ZERO);
    assert_eq!(told(hand.desk.model()), Some("already delivered"));
    assert!(hand.waits(its.agent).is_none());
}

#[test]
fn a_crash_after_the_old_writer_ended_does_not_leave_an_eternal_queue() {
    let mut hand = Hand::new();
    let its = hand.talks();
    assert_eq!(hand.asks(restart_all()), Done);
    hand.looked();
    hand.ends_as_told();
    assert!(hand.is_looking());
    hand.again(Ends::Killed);
    let tab = its.tab.unwrap();
    hand.looks_at(tab);
    hand.desk.later(Duration::ZERO);
    if hand.is_looking() {
        hand.looked();
        hand.runs();
        assert!(hand.has(its.agent));
    } else {
        assert!(hand.why(tab).is_some(), "the interrupted restart must be explained");
    }
    assert!(hand.waits(its.agent).is_none());
}

#[test]
fn two_failed_provisional_tabs_leave_no_session() {
    use deckhand_protocol::command::desk::StartSize;
    let mut hand = Hand::new();
    hand.desk.there.0.borrow().files.mode(PROGRAM, 0o644);
    assert_eq!(hand.asks(start(None)), Pending);
    let session = *hand.desk.model()[Sessions].sessions.iter().next().unwrap().0;
    assert_eq!(hand.asks(AgentStart { size: Some(StartSize::NotLaidOut), ..start(Some(session)) }), Pending);
    hand.looked();
    assert_eq!(hand.desk.answer(&mut hand.window), finished(Refused(ErrorCode::NotInstalled)));
    assert!(hand.desk.model()[Sessions].session(session).is_ok());
    hand.desk.later(Duration::from_secs(3));
    hand.looked();
    assert_eq!(hand.desk.answer(&mut hand.window), finished(Refused(ErrorCode::NotInstalled)));
    assert!(hand.desk.model()[Sessions].session(session).is_err());
    assert!(!hand.desk.model()[Workspace].knows_session(session));
}

#[test]
fn a_hidden_pane_is_absent_by_name_and_from_a_mixed_tree() {
    use deckhand_protocol::command::desk::PaneClose;
    let mut hand = Hand::new();
    let its = hand.talks();
    let (session, tab) = (its.session.unwrap(), its.tab.unwrap());
    let mut reader = hand.agent(None, Level::Free);
    let pane = hand.desk.model()[Sessions].layout(session).unwrap().pane_of(tab).unwrap();
    on_another_account(&mut hand, its.agent);
    hand.desk.asks(&mut reader, PaneClose { pane });
    let said = format!("{:?}", hand.desk.hears(&mut reader));
    assert!(said.contains(&format!("There is no {pane}.")), "{said}");
    hand.desk.does(|cx| {
        put(cx, tab_of(901), session, "sh", None);
        change(cx, session, Change::Move { tab: tab_of(901), to: To::Edge { pane, at: Direction::Right }, front: Front::Shown }).unwrap();
    });
    hand.desk.watch(&mut reader, &[ViewName::Panes]);
    let shown = drawn(&mut hand.desk, &mut reader, session);
    assert!(shown.contains("901") && !shown.contains("across"), "{shown}");
}

/// The user has taken away what an agent may between the end of the old program and the start of the next one.
#[test]
fn what_an_agent_may_no_more_isnt_done_for_it_halfway() {
    let mut hand = Hand::new();
    let its = hand.talks();
    let mut other = hand.agent(None, Level::Free);
    hand.handles_all();
    assert!(matches!(hand.said(&mut other, restart_all()), Asks(..)));
    let (ask, _, token) = hand.desk.question(&mut hand.window).unwrap();
    assert_eq!(hand.asks(ConfirmAccept { ask, token }), Done);
    hand.looked();
    let reach = PolicyChange::Reach(PolicyReach { role: AgentRole::TabAgent, reach: Reach::OwnSession });
    assert_eq!(hand.asks(PolicySet { change: reach, place: which::Place::Default(which::Yes) }), Done);
    hand.ends_as_told();
    hand.looked();
    assert!(hand.why(its.tab.unwrap()).unwrap().contains("You can still do it yourself."));
    assert!(!hand.has(its.agent) && hand.waits(its.agent).is_none() && !hand.is_looking());
    assert_eq!(hand.asks(resume(its.agent)), Pending);
}

/// The old program has ended, and so has the core. The next one goes on once there is a holder, and once it knows where programs are.
#[test]
fn a_restart_that_a_core_didnt_finish_waits_for_the_holder_and_for_the_path() {
    for holder_first in [true, false] {
        let mut hand = Hand::new();
        let its = hand.talks();
        let old = hand.child(its.agent);
        assert_eq!(hand.asks(restart(its.agent)), Done);
        hand.looked();
        hand.ends_as_told();
        hand.desk.restart(Ends::Killed);
        for holder in [holder_first, !holder_first] {
            hand.desk.later(Duration::from_secs(20));
            assert!(!hand.is_looking() && hand.waits(its.agent).is_some());
            if holder { hand.desk.attaches() } else { hand.knows() }
        }
        hand.desk.later(Duration::ZERO);
        hand.looked();
        hand.runs();
        assert!(hand.has(its.agent) && hand.child(its.agent) != old && hand.waits(its.agent).is_none());
    }
}

// ---- any order

#[derive(Debug, Clone, Copy)]
enum Now {
    Starts { beside: bool, waits: bool },
    Resumes,
    Restarts,
    Reloads,
    Stops,
    Closes,
    Cancels,
    HangsUp,
    MayLess,
    MayMore,
    Turn(bool),
    Looks,
    Holder,
    Exits,
    Answers(bool),
    Crashes,
}
/// Whatever comes when: once all has come to rest nothing starts, no tab is without its agent, no session is left of starts that failed,
/// and what waits, waits for a program that is there (`check`, after every turn). Two are never in one conversation.
fn comes_to_rest(steps: &[(Now, u8)], can_start: bool) {
    let mut hand = Hand::new();
    let main = hand.talks();
    if !can_start {
        hand.desk.there.0.borrow().files.mode(PROGRAM, 0o644);
    }
    let mut agent = hand.of(main.agent, main.session, main.tab);
    hand.allows(Level::Free);
    hand.handles_all();
    let mut asked = (None, None);
    for (step, which) in steps {
        hand.steps(&mut agent, &mut asked, *step, *which);
    }
    for _ in 0..12 {
        hand.steps(&mut agent, &mut asked, Now::Looks, 0);
        hand.steps(&mut agent, &mut asked, Now::Holder, 0);
        hand.desk.later(Duration::from_secs(20));
    }
    let sessions = &hand.desk.model()[Sessions];
    assert!(sessions.going.is_empty(), "{:?}", sessions.going.iter().collect::<Vec<_>>());
    assert!(sessions.later.iter().all(|(_, row)| !row.is_between()), "{:?}", sessions.later.iter().collect::<Vec<_>>());
    for (id, session) in sessions.sessions.iter() {
        assert!(!session.unkept, "{id} was there for a start");
    }
    let mut talks = BTreeSet::new();
    for (tab, row) in sessions.tabs.iter() {
        let agent = row.agent.as_ref().unwrap().agent;
        assert!(activity::is_there(hand.desk.model(), agent), "{tab}");
        assert!(!hand.has(agent) || talks.insert(hand.conversation(agent)), "{tab} is a second one in its conversation");
    }
}
/// Whoever asks agrees to what they are asked.
fn asks(desk: &mut Desk, who: &mut Someone, command: Command) -> deckhand_protocol::id::RequestId {
    let id = desk.asks(who, command);
    for said in desk.heard(who) {
        if let Asks(ask, _, Some(token)) = said {
            desk.asks(who, ConfirmAccept { ask, token });
        }
    }
    id
}
impl Hand {
    fn steps(&mut self, agent: &mut Someone, asked: &mut (Option<deckhand_protocol::id::RequestId>, Option<deckhand_protocol::id::RequestId>), step: Now, which: u8) {
        let tabs: Vec<_> = self.desk.model()[Sessions].tabs.iter().map(|(id, row)| (*id, row.session, row.agent.as_ref().unwrap().agent)).collect();
        let its = (!tabs.is_empty()).then(|| tabs[usize::from(which) / 2 % tabs.len()]);
        // (half of all is the user's, and half another agent's)
        let who = if which.is_multiple_of(2) { &mut self.window } else { &mut *agent };
        let command: Command = match (step, its) {
            (Now::Starts { beside, waits }, _) => {
                let size = waits.then_some(deckhand_protocol::command::desk::StartSize::NotLaidOut);
                AgentStart { size, ..start(its.filter(|_| beside).map(|it| it.1)) }.into()
            }
            (Now::Resumes, Some(it)) => resume(it.2).into(),
            (Now::Restarts, Some(_)) if !which.is_multiple_of(2) => restart_all().into(),
            (Now::Restarts, Some(it)) => restart(it.2).into(),
            (Now::Reloads, Some(it)) => AgentReload { which: AgentSet::One(one(it.2)) }.into(),
            (Now::Stops, Some(it)) => AgentStop { agent: AgentRef::Agent(it.2) }.into(),
            (Now::Closes, Some(it)) => deckhand_protocol::command::desk::TabClose { tab: it.0, comments: None, unsaved: None }.into(),
            (Now::MayLess | Now::MayMore, _) => {
                let reach = if matches!(step, Now::MayMore) { Reach::AllLocal } else { Reach::OwnSession };
                let change = PolicyChange::Reach(PolicyReach { role: AgentRole::TabAgent, reach });
                asks(&mut self.desk, &mut self.window, PolicySet { change, place: which::Place::Default(which::Yes) }.into());
                return;
            }
            (Now::Cancels, _) => match if which.is_multiple_of(2) { asked.0 } else { asked.1 } {
                Some(request) => deckhand_protocol::command::desk::RequestCancel { request }.into(),
                None => return,
            },
            (Now::HangsUp, _) => {
                self.desk.leaves(&self.window);
                self.window = looks(&mut self.desk);
                return;
            }
            (Now::Turn(begins), Some(it)) if harness::started(self.desk.model(), it.2).is_some() && self.speaks(it.2) => {
                self.desk.later(Duration::from_millis(5));
                if harness::started(self.desk.model(), it.2).is_some() && self.speaks(it.2) {
                    self.turn_now(it.2, begins);
                    self.is_kept(it.2);
                }
                return;
            }
            (Now::Looks, _) => {
                let all: Vec<_> = self.desk.there.0.borrow().jobs.keys().copied().collect();
                return all.into_iter().for_each(|slot| {
                    if self.desk.there.0.borrow().jobs.contains_key(&slot) {
                        self.desk.works_in(slot, false);
                    }
                });
            }
            (Now::Holder, _) => {
                self.desk.holder(|holder| holder.reads_all());
                self.desk.holder(|holder| holder.starting().into_iter().map(|child| holder.starts(child)).collect());
                self.desk.holder(|holder| holder.over().into_iter().map(|child| holder.says(child)).collect());
                return self.desk.later(Duration::ZERO);
            }
            (Now::Exits, Some(it)) => {
                let child = harness::started(self.desk.model(), it.2).map(|its| its.child).filter(|child| self.desk.there.0.borrow().holder.running().contains(child));
                return child.into_iter().for_each(|child| self.desk.holder(|holder| vec![holder.ends(child, Some(0))]));
            }
            (Now::Answers(yes), Some(it)) => return self.answers(it.2, if yes { Ok(()) } else { Err(ErrorCode::NotNow) }),
            (Now::Crashes, _) => {
                self.again(Ends::Killed);
                let main = self.desk.model()[Sessions].tabs.iter().next().map(|(tab, row)| (row.agent.as_ref().unwrap().agent, Some(row.session), Some(*tab)));
                *agent = if let Some((id, session, tab)) = main { self.of(id, session, tab) } else { self.desk.program(for_script()) };
                return;
            }
            _ => return,
        };
        let is_start = !matches!(step, Now::Cancels);
        let id = asks(&mut self.desk, who, command);
        if is_start {
            *(if which.is_multiple_of(2) { &mut asked.0 } else { &mut asked.1 }) = Some(id);
        }
        // (what an agent wants the user has to agree to, and here they do)
        self.desk.hears(&mut self.window);
        if let Some((ask, _, token)) = self.desk.question(&mut self.window) {
            asks(&mut self.desk, &mut self.window, ConfirmAccept { ask, token }.into());
        }
    }
}
fn now() -> impl Strategy<Value = Now> {
    let flag = any::<bool>;
    prop_oneof![
        3 => (flag(), flag()).prop_map(|(beside, waits)| Now::Starts { beside, waits }),
        3 => proptest::sample::select(vec![Now::Resumes, Now::Restarts, Now::Reloads]),
        3 => proptest::sample::select(vec![Now::Stops, Now::Closes, Now::Cancels, Now::HangsUp, Now::MayLess, Now::MayMore, Now::Exits, Now::Crashes]),
        1 => flag().prop_map(Now::Turn),
        1 => flag().prop_map(Now::Answers),
        2 => Just(Now::Looks),
        2 => Just(Now::Holder),
    ]
}
proptest! {
    // (each is a whole core)
    #![proptest_config(ProptestConfig { cases: ProptestConfig::default().cases / 4, max_shrink_iters: 2_000, ..ProptestConfig::default() })]
    #[test]
    fn nothing_is_left_half_started_in_any_order(steps in proptest::collection::vec((now(), any::<u8>()), 1..30), can_start in proptest::bool::weighted(0.8)) {
        comes_to_rest(&steps, can_start);
    }
}
/// Two starts that fail in a new session, and the user closes the tab of the second one before it does.
#[test]
fn a_session_of_failed_starts_goes_with_whoever_closes_its_last_tab() {
    let starts = |beside, waits| Now::Starts { beside, waits };
    comes_to_rest(&[(starts(false, false), 0), (starts(true, true), 58), (starts(false, false), 0), (Now::Looks, 0), (Now::Closes, 2)], false);
}

/// Another one runs in the same folder and hasn't said in which conversation. Started again beside it, both could write into one: the user
/// agrees to that, or it isn't done.
#[test]
fn whoever_restarts_one_beside_a_silent_one_is_asked() {
    let mut hand = Hand::new();
    hand.desk.there.0.borrow().files.put("/home/ada/bin/silent", "");
    hand.desk.there.0.borrow().files.mode("/home/ada/bin/silent", 0o755);
    let silent = || AgentStart { harness: "silent".parse().unwrap(), ..start(None) };
    let its = hand.starts(silent());
    let child = hand.child(its.agent);
    let conversation = Some(ConversationFact { conversation: ConversationId::named("one").unwrap(), file: None, folder: None, resumed: None, permission_mode: None, position: None });
    let ended = serde_json::from_value(json!([{ "fact": "turn_ended", "how": "finished" }])).unwrap();
    hand.desk.does(|cx| drop(activity::saw(cx, its.agent, child, deckhand_protocol::activity::Seen { began: None, conversation, facts: ended }).unwrap()));
    // (what it said before the store was put back it may have left since)
    let now = hand.desk.there.0.borrow().store.clone();
    hand.desk.there.0.borrow_mut().copy = Some(now);
    hand.again(Ends::PutBack);
    hand.starts(silent());
    let asked = hand.asks(restart(its.agent));
    assert!(matches!(&asked, Asks(_, words, _) if words.contains("hasn't said yet which conversation")), "{asked:?}");
    assert!(!hand.is_looking());
    assert_eq!(hand.agrees(asked), [Done, finished(Done)]);
    hand.looked();
    hand.ends_as_told();
    assert!(hand.is_looking() && hand.why(its.tab.unwrap()).is_none(), "what they agreed to is still so for the start itself");
}

// ---- what the user chose for a harness

/// Nobody makes a tab for one of which it isn't known what it would be, and only the user at this window goes around that.
#[test]
fn what_cant_be_read_refuses_a_start_before_there_is_a_tab() {
    let mut hand = Hand::new();
    let key = ("harness_choices".to_string(), r#"[null,"scripted"]"#.to_string());
    hand.desk.there.0.borrow_mut().store.insert(key, r#"{"newer":1}"#.into());
    hand.again(Ends::Killed);
    let once = || AgentStart { use_default_for_now: Some(true), ..start(None) };
    let mut browser = hand.desk.browser();
    assert_eq!(hand.asks(start(None)), Refused(ErrorCode::ChoicesUnreadable));
    assert_eq!(hand.said(&mut browser, start(None)), Refused(ErrorCode::ChoicesUnreadable));
    assert_eq!(hand.said(&mut browser, once()), Refused(ErrorCode::UserOnly));
    assert_eq!((hand.desk.model()[Sessions].tabs.iter().count(), hand.is_looking()), (0, false));
    hand.starts(once());
    // It can be read again, and then there is nothing to go around.
    let mut hand = Hand::new();
    assert_eq!(hand.asks(once()), Refused(ErrorCode::BadArguments));
}

/// Nobody says that it would be the default account, or asks the user about that: only that nobody knows.
#[test]
fn an_agent_that_starts_one_where_nobody_can_read_what_was_chosen_hears_just_that() {
    let mut hand = Hand::new();
    hand.has_accounts(&["work"]);
    hand.has_silent();
    let own = hand.starts(AgentStart { account: Some("Work".parse().unwrap()), ..start(None) });
    let other = hand.starts(AgentStart { harness: "silent".parse().unwrap(), ..start(None) });
    hand.allows(Level::Free);
    hand.asks_before_agents();
    let key = ("harness_choices".to_string(), r#"[null,"scripted"]"#.to_string());
    hand.desk.there.0.borrow_mut().store.insert(key, r#"{"newer":1}"#.into());
    hand.again(Ends::Killed);
    hand.has_accounts(&["work"]);
    for its in [own, other] {
        let mut who = hand.of(its.agent, its.session, its.tab);
        assert_eq!(hand.said(&mut who, start(None)), Refused(ErrorCode::ChoicesUnreadable));
        assert!(hand.desk.question(&mut hand.window).is_none());
    }
}

/// Its name is another folder's while its program is looked for, or its pane is laid out, or its folder is looked at.
#[test]
fn a_start_never_goes_on_with_another_account_than_it_was_asked_for() {
    use deckhand_protocol::command::{agents::AgentAccountRename, desk::StartSize};
    let on_work = |more: AgentStart| AgentStart { account: Some("Work".parse().unwrap()), ..more };
    for waits_for in ["Looks { harness", "a pane", "LooksIn {"] {
        for is_renamed in [false, true] {
            let mut hand = Hand::new();
            hand.has_accounts(&["work", "play"]);
            let mut it = on_work(start(None));
            if waits_for == "LooksIn {" {
                let [site] = workspace::testing::projects(&mut hand.desk, ["/w/site"]);
                hand.window = looks(&mut hand.desk);
                hand.desk.there.0.borrow().files.folder("/w/site/docs");
                it.place = AgentPlace::Session(AsSession { project: Some(site) });
                it.folder = Some(deckhand_protocol::text::FileArg::new("/w/site/docs").unwrap());
            } else if waits_for == "a pane" {
                it.size = Some(StartSize::NotLaidOut);
            }
            assert_eq!(hand.asks(it), Pending);
            for (from, to) in [("Work", "Old"), ("Play", "Work")].into_iter().filter(|_| is_renamed) {
                assert_eq!(hand.asks(AgentAccountRename { harness: "scripted".parse().unwrap(), account: from.parse().unwrap(), label: to.parse().unwrap() }), Done);
            }
            if waits_for == "a pane" {
                hand.desk.later(Duration::from_secs(3));
            } else {
                hand.desk.works(waits_for);
            }
            if !is_renamed {
                if hand.is_looking() {
                    hand.looked();
                }
                hand.runs();
                hand.started();
                continue;
            }
            assert_eq!(hand.desk.answer(&mut hand.window), finished(Refused(ErrorCode::NotNow)), "{waits_for}");
            assert!(!hand.is_looking() && hand.desk.there.0.borrow().holder.ran.is_empty(), "{waits_for}");
            assert_eq!(hand.desk.model()[Sessions].tabs.iter().count(), 0, "{waits_for}");
        }
    }
}

/// A yes is for the folder that was shown. Its name is another one's by then.
#[test]
fn a_yes_to_an_agent_on_another_account_is_for_that_very_account() {
    use deckhand_protocol::command::agents::AgentAccountRename;
    let mut hand = Hand::new();
    hand.has_accounts(&["work", "play"]);
    let account = |name: &str| Some(name.parse().unwrap());
    let on_work = || AgentStart { account: account("Work"), ..start(None) };
    // Of its own harness nobody finds another account.
    let mut its = hand.agent(None, Level::Free);
    assert_eq!(hand.said(&mut its, on_work()), Refused(ErrorCode::NotFound));
    hand.has_silent();
    let other = hand.starts(AgentStart { harness: "silent".parse().unwrap(), ..start(None) });
    let mut other = hand.of(other.agent, other.session, other.tab);
    hand.asks_before_agents();
    let said = hand.said(&mut other, on_work());
    assert!(matches!(said, Asks(..)), "{said:?}");
    let (ask, shown, token) = hand.desk.question(&mut hand.window).unwrap();
    assert!(shown.contains("Scripted as Work (/home/ada/.scripted-work)"), "{shown}");
    for (from, to) in [("Work", "Old"), ("Play", "Work")] {
        assert_eq!(hand.asks(AgentAccountRename { harness: "scripted".parse().unwrap(), account: from.parse().unwrap(), label: to.parse().unwrap() }), Done);
    }
    assert_eq!(hand.asks(ConfirmAccept { ask, token }), Done);
    assert!(!hand.is_looking(), "that isn't what they agreed to");
    // They are asked anew, for the one that it is now.
    let (ask, shown, token) = hand.desk.question(&mut hand.window).unwrap();
    assert!(shown.contains("Scripted as Work (/home/ada/.scripted-play)"), "{shown}");
    assert_eq!(hand.asks(ConfirmAccept { ask, token }), Done);
    hand.looked();
    hand.runs();
    let runs = hand.desk.there.0.borrow().holder.ran.last().unwrap().launch.env.clone();
    assert!(runs.contains(&"SCRIPTED_HOME=/home/ada/.scripted-play".into()), "{runs:?}");
}

#[test]
fn claude_restart_checks_the_file_before_ending_and_drops_the_old_permission_grant() {
    let mut hand = Hand::with(Desk::with_adapters());
    let disk = workspace::testing::files(&hand.desk);
    let program = "/home/ada/bin/claude";
    let install = |version: &str| {
        let path = format!("/apps/claude/versions/{version}");
        disk.put(&path, "");
        disk.mode(&path, 0o755);
        disk.link(program, path);
    };
    install("2.1.295");
    let flags = ["--dangerously-skip-permissions", "--verbose", "--agents={}"].map(String::from);
    let it = hand.starts(AgentStart { harness: "claude".parse().unwrap(), flags: Some(flags.to_vec()), ..start(None) });
    let old = hand.child(it.agent);
    let initial = hand.desk.there.0.borrow().holder.launch(old);
    assert!(flags.iter().all(|flag| initial.argv.contains(flag)));
    assert_eq!(initial.argv.iter().filter(|it| it.starts_with("--agents")).count(), 1);
    let id = hand.conversation(it.agent);
    let file = format!("/home/ada/.claude/projects/-home-ada-chats/{id}.jsonl");
    let say = |cwd: &str| disk.put(&file, format!("{{\"type\":\"user\",\"message\":{{\"role\":\"user\",\"content\":\"Go\"}},\"sessionId\":\"{id}\",\"cwd\":\"{cwd}\"}}\n"));
    hand.turn(it.agent, true);
    hand.turn(it.agent, false);
    disk.delete(program);
    install("2.1.296");
    hand.refresh_harnesses();
    assert_eq!(harness::needs(hand.desk.model(), it.agent, OfferKind::Version), Some(true));
    hand.desk.watch(&mut hand.window, &[ViewName::Tabs, ViewName::Status]);
    let offered = |hand: &Hand| hand.window.views.views().status.as_ref().unwrap().offers.clone();
    assert!(!offered(&hand)[0].later);
    assert_eq!(hand.asks(AgentReloadLater { harness: "claude".parse().unwrap(), offer: OfferKind::Version }), Done);
    assert!(offered(&hand)[0].later);
    say("/home/ada-chats");
    assert_eq!(hand.asks(restart(it.agent)), Done);
    hand.looked();
    assert!(hand.has(it.agent) && hand.waits(it.agent).is_none());
    say(&initial.cwd);
    assert_eq!(hand.asks(restart(it.agent)), Done);
    hand.looked();
    assert_eq!(hand.desk.there.0.borrow().holder.starting().len(), 0);
    assert!(hand.waits(it.agent).is_some(), "{:?}", hand.why(it.tab.unwrap()));
    hand.ends_as_told();
    hand.looked();
    let new = hand.runs();
    let resumed = hand.desk.there.0.borrow().holder.launch(new);
    assert!(resumed.argv.windows(2).any(|pair| pair == ["--resume", &file]));
    assert!(!resumed.argv.contains(&flags[0]) && resumed.argv.contains(&flags[1]));
    assert_eq!(harness::needs(hand.desk.model(), it.agent, OfferKind::Version), None);
    assert_eq!(harness::started(hand.desk.model(), it.agent).unwrap().chosen.flags, flags);
}

#[test]
fn only_a_user_resume_reuses_custom_claude_flags() {
    for user in [true, false] {
        let mut hand = Hand::with(Desk::with_adapters());
        let disk = workspace::testing::files(&hand.desk);
        disk.put("/home/ada/bin/claude", "");
        disk.mode("/home/ada/bin/claude", 0o755);
        let flag = "--verbose".to_string();
        let it = hand.starts(AgentStart { harness: "claude".parse().unwrap(), flags: Some(vec![flag.clone()]), ..start(None) });
        assert!(hand.argv().contains(&flag));
        hand.exits(it.agent);
        hand.allows(Level::Free);
        let mut who = if user { hand.desk.window() } else { hand.desk.program(for_script()) };
        assert_eq!(hand.said(&mut who, resume(it.agent)), Pending);
        hand.looked();
        hand.runs();
        assert_eq!(hand.desk.answer(&mut who), finished(Done));
        assert_eq!(hand.argv().contains(&flag), user);
    }
}

#[test]
fn claude_does_not_take_a_script_or_a_hook_for_the_users_permission() {
    let mut hand = Hand::with(Desk::with_adapters());
    let disk = workspace::testing::files(&hand.desk);
    disk.put("/home/ada/bin/claude", "");
    disk.mode("/home/ada/bin/claude", 0o755);
    let claude = |flag: &str| AgentStart { harness: "claude".parse().unwrap(), flags: Some(vec![flag.into()]), ..start(None) };
    let mut script = hand.desk.program(for_script());
    for flag in ["--permission-mode=dontAsk", "--dangerously-skip-permissions", "--permission-mode=bypassPermissions", "--settings={}"] {
        let _ = hand.started_by(&mut script, claude(flag));
        assert!(!hand.argv().contains(&flag.to_string()));
    }
    for (flag, floor) in [("--permission-mode=plan", false), ("--dangerously-skip-permissions", true)] {
        let it = hand.starts(claude(flag));
        for (id, mode) in [("one", "auto"), ("two", "default"), ("two", "plan")] {
            let child = hand.child(it.agent);
            hand.desk.later(Duration::from_millis(2));
            let fact = ConversationFact { conversation: ConversationId::named(id).unwrap(), permission_mode: Some(Line::cleaned(mode)), file: None, folder: None, resumed: Some(true), position: None };
            hand.desk.does(|cx| drop(activity::saw(cx, it.agent, child, Seen { began: None, conversation: Some(fact), facts: vec![] }).unwrap()));
            let panels = hand.shown(it.tab.unwrap()).unwrap().panels.unwrap_or_default();
            let label = panels.iter().find(|it| it.panel.as_str() == "permissions").map(|it| it.rows[0].text.as_str());
            assert_eq!(
                label,
                if floor {
                    Some("Bypass permissions")
                } else {
                    match mode {
                        "plan" => Some("Plan"),
                        "auto" => Some("auto"),
                        _ => None,
                    }
                }
            );
        }
        hand.exits(it.agent);
    }
}

#[test]
fn claude_restores_only_when_the_user_looks_not_when_an_agent_changes_tabs() {
    let mut hand = Hand::with(Desk::with_adapters());
    let disk = workspace::testing::files(&hand.desk);
    disk.put("/home/ada/bin/claude", "");
    disk.mode("/home/ada/bin/claude", 0o755);
    let it = hand.starts(AgentStart { harness: "claude".parse().unwrap(), flags: Some(vec!["--dangerously-skip-permissions".into()]), ..start(None) });
    let session = it.session.unwrap();
    let id = hand.conversation(it.agent);
    disk.put(
        format!("/home/ada/.claude/projects/chats/{id}.jsonl"),
        format!("{{\"type\":\"user\",\"message\":{{\"role\":\"user\",\"content\":\"Go\"}},\"sessionId\":\"{id}\",\"cwd\":\"/home/ada/chats\"}}\n"),
    );
    hand.turn(it.agent, true);
    hand.turn(it.agent, false);
    hand.reboots();
    hand.allows(Level::Free);
    let caller = hand.starts(AgentStart { harness: "claude".parse().unwrap(), ..start(None) });
    let agent = hand.of(caller.agent, caller.session, caller.tab);
    let other = hand.desk.tries(|cx| Ok(opens(cx, [888]))).unwrap();
    hand.desk.does_as(&agent, |cx| {
        opens_one(cx, session, 881, a_tab(session, Kind::Doc, false), Front::Behind);
        opens_one(cx, session, 882, a_tab(session, Kind::Shell, false), Front::Behind);
        let closes = Closes { tabs: vec![tab(888)], session: Some(other), comments: None, after: cx.unit() };
        change(cx, other, Change::Close(closes)).unwrap();
        opens_again(cx, session);
    });
    hand.desk.later(Duration::from_secs(10));
    assert!(!hand.is_looking() && !hand.has(it.agent));
    hand.looks_at(it.tab.unwrap());
    hand.looked();
    hand.runs();
    assert!(hand.has(it.agent));
    assert!(hand.argv().contains(&"--resume".into()));
    assert!(!hand.argv().contains(&"--dangerously-skip-permissions".into()));
}
