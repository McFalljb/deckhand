//! Which dot a tab, a session and a project have by what their agents do, who is told of it, and what is unseen. (Which tabs somebody sees is
//! in `places`, and the orders are in `orders`.)

use deckhand_protocol::{
    activity::{self as state, Quota},
    agent::{NewsItem, TurnEnd, WaitsFor, WatchNews, Watched, WatchedFor},
    command::{
        agents::AgentWatch,
        desk::{
            AtlasShow, CountReply, NoticeKind, NoticeList, PaneContent, PaneSplit, PinConversation, PinProject, PinSession, Pinnable, ProjectSelect, SessionFocus, SessionHide, SessionMarkAllRead,
            SessionNextNeedingYou, SessionPin, SessionShowNone, ViewFilter, ViewFocus,
        },
    },
    id::{AskId, TaskId},
    message::{ClientMessage, EventName, EventsSubscribe, Facts, Happened, TabChanged},
    view::{AttentionView, NavigationView},
};

use super::*;
use crate::activity::Notice;

/// Every state, with and without all else that counts. What works says so whatever it asks beside that; what stands still for the user wins.
#[test]
fn one_function_says_which_dot() {
    use ActivityState as S;
    let idle = |after| S::Idle(state::Idle { after });
    let quota = Quota { harness: "pi".parse().unwrap(), account: None };
    // (what it is by itself. `None`: whatever else there is counts, and else it is quiet)
    let all = [
        (Some(S::NeedsUser(state::NeedsUser { ask: AskId::here(1), waits_for: None })), Some(Mark::Waiting)),
        (Some(S::Working(state::Working {})), Some(Mark::Working)),
        (Some(S::WaitingOnBackground(state::WaitingOnBackground { what: vec!["task_1".parse::<TaskId>().unwrap()].try_into().unwrap() })), Some(Mark::Working)),
        (Some(S::Exited(state::Exited { outcome: state::Outcome::Failed(state::Failed { code: ErrorCode::ProgramFailed, message: None }) })), Some(Mark::Exited)),
        (Some(idle(Some(TurnEnd::Failed))), Some(Mark::Error)),
        (Some(idle(Some(TurnEnd::Question))), Some(Mark::Question)),
        (Some(idle(Some(TurnEnd::Finished))), None),
        (Some(idle(Some(TurnEnd::Interrupted))), None),
        (Some(idle(None)), None),
        (Some(S::NotStarted(state::NotStarted {})), None),
        (Some(S::Parked(state::Parked { why: quota, until: None })), None),
        (Some(S::Unknown(state::Unknown { since: Wall::at(0) })), None),
        (None, None),
    ];
    for (does, own) in all {
        for n in 0..8 {
            let [ended, asks, unseen] = [n & 1, n & 2, n & 4].map(|it| it > 0);
            let else_ = if does.is_none() && ended {
                Mark::Exited
            } else if asks {
                Mark::Question
            } else if unseen {
                Mark::Unseen
            } else {
                Mark::Quiet
            };
            assert_eq!(mark::mark(does.as_ref(), ended, asks, unseen), own.unwrap_or(else_), "{does:?}, ended: {ended}, asks: {asks}, unseen: {unseen}");
        }
    }
    let by_strength = [Mark::Waiting, Mark::Error, Mark::Unseen, Mark::Question, Mark::Working, Mark::Exited, Mark::Quiet];
    for (at, strong) in by_strength.iter().enumerate() {
        by_strength[at..].iter().for_each(|weak| assert_eq!(mark::strongest([*weak, *strong]), *strong));
    }
    assert_eq!(mark::strongest([]), Mark::Quiet);
}

impl Hand {
    fn watches_all(&mut self) {
        self.window = self.desk.window();
        self.desk.watch(&mut self.window, &[ViewName::Tabs, ViewName::Panes, ViewName::Sessions, ViewName::Projects, ViewName::Attention, ViewName::Navigation, ViewName::Desk]);
    }
    fn is_in_front(&mut self, front: bool) {
        self.desk.says(&self.window, &ClientMessage::Facts(Facts { focused: front, hidden: false, usage_visible: None, light: None, scale: None, fps: None }));
    }
    fn ends_with(&mut self, agent: AgentId, how: &str) {
        self.turn(agent, true);
        self.says(agent, json!([{ "fact": "turn_ended", "how": how }]));
    }
    fn stands_at_a_question(&mut self, agent: AgentId) {
        self.turn(agent, true);
        self.says(agent, json!([{ "fact": "dialog_opened", "dialog": "d1", "question": "Push it?", "waits_for": "permission" }]));
    }
    /// As the window is told it.
    fn mark(&mut self, tab: TabId) -> (Mark, bool) {
        assert_eq!(self.desk.hears(&mut self.window), []);
        let row = &self.window.views.views().tabs.as_ref().unwrap().0[&tab];
        (row.mark, row.unseen)
    }
    fn mark_of(&mut self, session: SessionId) -> Mark {
        assert_eq!(self.desk.hears(&mut self.window), []);
        self.window.views.views().sessions.as_ref().unwrap().0[&session].mark
    }
    fn navigation(&mut self) -> NavigationView {
        assert_eq!(self.desk.hears(&mut self.window), []);
        self.window.views.views().navigation.clone().unwrap()
    }
    fn attention(&mut self) -> AttentionView {
        assert_eq!(self.desk.hears(&mut self.window), []);
        self.window.views.views().attention.clone().unwrap()
    }
    fn session(&mut self) -> Option<SessionId> {
        assert_eq!(self.desk.hears(&mut self.window), []);
        self.window.views.views().desk.clone().unwrap().session
    }
    fn marks_all(&mut self) -> u64 {
        self.desk.asks(&mut self.window, SessionMarkAllRead {});
        let CountReply { count } = self.desk.reply::<SessionMarkAllRead>(&mut self.window);
        count.get()
    }
    /// One who hears each `tab.changed`.
    fn listens(&mut self) -> Someone {
        let who = self.desk.program(for_script());
        self.desk.says(&who, &ClientMessage::EventsSubscribe(EventsSubscribe { only: Some(vec![EventName::TabChanged]), session: None, project: None, harness: None, since: None }));
        who
    }
    fn heard(&mut self, who: &mut Someone) -> Vec<(Mark, Mark, Option<WaitsFor>)> {
        let all = self.desk.hears(who).into_iter().filter_map(|it| if let CoreMessage::Event(event) = it { Some(event.what) } else { None });
        all.filter_map(|it| if let Happened::TabChanged(TabChanged { from, to, waits_for, .. }) = it { Some((from, to, waits_for)) } else { None }).collect()
    }
}
fn focus(session: SessionId) -> SessionFocus {
    SessionFocus { session }
}

/// A turn at a tab that nobody has before them, and one at a tab that somebody has. Whoever listens hears each change once, in the unit in
/// which it is one, and none for how far it got.
#[test]
fn a_dot_follows_what_the_agent_does_and_each_change_is_told_once() {
    let mut hand = Hand::new();
    hand.watches_all();
    let its = hand.starts(start(None));
    let (tab, mut listens) = (its.tab.unwrap(), hand.listens());
    hand.heard(&mut listens);
    assert_eq!(hand.mark(tab), (Mark::Quiet, false));
    use Mark::*;
    let went = |from, to| (from, to, None);

    // The window shows it, and isn't in front.
    hand.turn(its.agent, true);
    assert_eq!((hand.mark(tab), hand.heard(&mut listens)), ((Working, false), vec![went(Quiet, Working)]));
    let since = |hand: &Hand| hand.desk.model()[Sessions].dots.get(&tab).unwrap().since;
    let began = since(&hand);
    hand.says(its.agent, json!([{ "fact": "model", "model": "large" }, { "fact": "todos", "todos": [] }]));
    assert_eq!((hand.heard(&mut listens), since(&hand)), (vec![], began), "how far it is makes it no younger");
    hand.turn(its.agent, false);
    assert_eq!((hand.mark(tab), hand.heard(&mut listens)), ((Unseen, true), vec![went(Working, Unseen)]));
    hand.turn(its.agent, true);
    assert_eq!((hand.mark(tab), hand.heard(&mut listens)), ((Working, false), vec![went(Unseen, Working)]), "it works again");
    hand.turn(its.agent, false);
    hand.is_in_front(true);
    assert_eq!((hand.mark(tab), hand.heard(&mut listens)), ((Quiet, false), vec![went(Working, Unseen), went(Unseen, Quiet)]));

    // Now they look on.
    hand.turn(its.agent, true);
    hand.turn(its.agent, false);
    assert_eq!((hand.mark(tab), hand.heard(&mut listens)), ((Quiet, false), vec![went(Quiet, Working), went(Working, Quiet)]));
    hand.stands_at_a_question(its.agent);
    assert_eq!((hand.mark(tab).0, hand.heard(&mut listens)), (Waiting, vec![went(Quiet, Working), (Working, Waiting, Some(WaitsFor::Permission))]));
    hand.says(its.agent, json!([{ "fact": "dialog_closed", "dialog": "d1" }]));
    assert_eq!(hand.heard(&mut listens), [went(Waiting, Working)]);
    hand.ends_with(its.agent, "question");
    assert_eq!((hand.mark(tab), hand.heard(&mut listens)), ((Question, false), vec![(Working, Question, Some(WaitsFor::Question))]));
    // An error that nobody has seen is both.
    hand.is_in_front(false);
    hand.ends_with(its.agent, "failed");
    assert_eq!((hand.mark(tab), hand.heard(&mut listens)), ((Error, true), vec![went(Question, Working), went(Working, Error)]));
    hand.is_in_front(true);
    assert_eq!((hand.mark(tab), hand.heard(&mut listens)), ((Error, false), vec![]), "to have seen it doesn't make it good");
    hand.exits(its.agent);
    assert_eq!((hand.mark(tab).0, hand.heard(&mut listens)), (Exited, vec![went(Error, Exited)]));
}

/// A session is as its strongest tab is, and a project as its strongest session.
#[test]
fn a_session_and_a_project_have_the_strongest_dot_of_theirs() {
    let mut hand = Hand::new();
    let [project] = workspace::testing::projects(&mut hand.desk, ["/w/site"]);
    hand.watches_all();
    let one = hand.starts(start(None));
    let session = one.session.unwrap();
    let two = hand.starts(start(Some(session)));
    let other = hand.starts(start(None));
    let place = Place::new("/w/site").unwrap();
    hand.desk.does(|cx| [session, other.session.unwrap()].into_iter().for_each(|it| works_in(cx, it, OpenIn { folder: place.clone(), project: Some(project), alone: false })));
    let all = |hand: &mut Hand| {
        let of_project = |hand: &Hand| hand.window.views.views().projects.as_ref().unwrap().0[&project].mark;
        (hand.mark_of(session), hand.mark_of(other.session.unwrap()), of_project(hand))
    };
    use Mark::*;
    assert_eq!(all(&mut hand), (Quiet, Quiet, Quiet));
    hand.turn(one.agent, true);
    assert_eq!(all(&mut hand), (Working, Quiet, Working));
    hand.ends_with(other.agent, "question");
    assert_eq!(all(&mut hand), (Working, Question, Question));
    hand.ends_with(two.agent, "finished");
    assert_eq!(all(&mut hand), (Unseen, Question, Unseen));
    hand.ends_with(other.agent, "failed");
    assert_eq!(all(&mut hand), (Unseen, Error, Error));
    hand.stands_at_a_question(one.agent);
    assert_eq!(all(&mut hand), (Waiting, Error, Waiting));
}

/// What an agent asks its user beside its work whoever keeps that says (`mail`): it is a dot only once the agent doesn't work.
#[test]
fn an_open_question_is_a_dot_once_nothing_works() {
    let mut hand = Hand::new();
    hand.watches_all();
    hand.is_in_front(true);
    let its = hand.starts(start(None));
    let tab = its.tab.unwrap();
    let mut listens = hand.listens();
    hand.heard(&mut listens);
    let asks = |hand: &mut Hand, open| hand.desk.does(|cx| super::super::super::asks(cx, tab, open));
    let needs = |hand: &mut Hand| hand.attention().rows.iter().map(|row| (row.mark, row.tab)).collect::<Vec<_>>();
    asks(&mut hand, true);
    assert_eq!((hand.mark(tab).0, hand.heard(&mut listens)), (Mark::Question, vec![(Mark::Quiet, Mark::Question, Some(WaitsFor::Question))]));
    asks(&mut hand, true);
    assert_eq!(hand.heard(&mut listens), []);
    hand.turn(its.agent, true);
    assert_eq!((hand.mark(tab).0, needs(&mut hand)), (Mark::Working, vec![(Mark::Working, Some(tab))]));
    // (it is the last one that they are led to, and the first as soon as it stands still)
    let next = |hand: &mut Hand| {
        hand.desk.asks(&mut hand.window, SessionNextNeedingYou { back: None });
        hand.desk.reply::<SessionNextNeedingYou>(&mut hand.window).tab
    };
    assert_eq!(next(&mut hand), Some(tab));
    asks(&mut hand, false);
    assert_eq!((hand.mark(tab).0, next(&mut hand)), (Mark::Working, None));
    hand.turn(its.agent, false);
    assert_eq!(hand.mark(tab).0, Mark::Quiet);
    // It goes with the tab, and one that is gone has none.
    asks(&mut hand, true);
    let session = its.session.unwrap();
    hand.desk.does(|cx| change(cx, session, Change::Close(Closes { tabs: vec![tab], session: Some(session), comments: None, after: cx.unit() })).unwrap());
    asks(&mut hand, true);
    assert!(hand.desk.model()[Sessions].asking.is_empty());
}

/// What works is one group on the Deck, whether it asks something or not. The row names the tab that its place goes by: the one that has
/// worked for longest.
#[test]
fn the_deck_names_the_tab_that_has_worked_for_longest() {
    for first_asks in [true, false] {
        let mut hand = Hand::new();
        hand.watches_all();
        let first = hand.starts(start(None));
        let second = hand.starts(start(first.session));
        hand.turn(first.agent, true);
        hand.desk.later(Duration::from_secs(20));
        hand.turn(second.agent, true);
        let asks = if first_asks { &first } else { &second };
        let tab = asks.tab.unwrap();
        hand.desk.does(|cx| super::super::super::asks(cx, tab, true));
        let since = hand.desk.model()[Sessions].dots.get(&first.tab.unwrap()).unwrap().since.unwrap();
        let rows: Vec<_> = hand.attention().rows.iter().map(|row| (row.tab, row.at)).collect();
        assert_eq!(rows, [(first.tab, since)], "the first one asks: {first_asks}");
    }
}

/// Only what is finished and unseen, and each session once.
#[test]
fn mark_all_ends_only_what_is_unseen_and_counts_sessions() {
    let mut hand = Hand::new();
    hand.watches_all();
    let one = hand.starts(start(None));
    let beside = hand.starts(start(one.session));
    let others = [(); 5].map(|()| hand.starts(start(None)));
    let [two, fails, asks, waits, works] = &others;
    [&one, &beside, two].into_iter().for_each(|its| hand.ends_with(its.agent, "finished"));
    hand.ends_with(fails.agent, "failed");
    hand.ends_with(asks.agent, "question");
    hand.stands_at_a_question(waits.agent);
    hand.turn(works.agent, true);
    let mut listens = hand.listens();
    hand.heard(&mut listens);
    assert_eq!(hand.marks_all(), 2);
    assert_eq!(hand.heard(&mut listens), [(Mark::Unseen, Mark::Quiet, None); 3]);
    use Mark::*;
    let now = [&one, &beside, two, fails, asks, waits, works].map(|its| hand.mark(its.tab.unwrap()));
    assert_eq!(now, [(Quiet, false), (Quiet, false), (Quiet, false), (Error, true), (Question, true), (Waiting, false), (Working, false)]);
    assert_eq!(hand.marks_all(), 0);
}

/// Of one that another agent started that one hears, and not the user, until they have typed there.
#[test]
fn what_another_agent_started_is_unseen_only_once_it_is_the_users() {
    let mut hand = Hand::new();
    let its = hand.starts(start(None));
    hand.allows(Level::Free);
    let mut agent = hand.of(its.agent, its.session, its.tab);
    let peer = hand.started_by(&mut agent, start(None));
    hand.watches_all();
    hand.ends_with(peer.agent, "finished");
    assert_eq!(hand.mark(peer.tab.unwrap()), (Mark::Quiet, false));
    let child = hand.child(peer.agent);
    hand.desk.does(|cx| cx.tell(terminal::News::Typed { child, by: Caller::UserHere {}, sent_off: None }));
    hand.ends_with(peer.agent, "finished");
    assert_eq!(hand.mark(peer.tab.unwrap()), (Mark::Unseen, true));
}

/// Whoever closes the session that they are in comes to one of their own, also if another agent's was opened later. If only such are left it
/// is one of those, and it stays that agent's.
#[test]
fn after_a_close_an_agents_own_session_comes_last() {
    let mut hand = Hand::new();
    hand.allows(Level::Free);
    let [starter, own] = [(); 2].map(|()| hand.starts(start(None)));
    let mut agent = hand.of(starter.agent, starter.session, starter.tab);
    let peer = hand.started_by(&mut agent, start(None));
    let last = hand.starts(start(None));
    hand.watches_all();
    assert_eq!(hand.session(), last.session);
    for (closes, comes) in [(&last, &own), (&own, &starter), (&starter, &peer)] {
        let (session, tab) = (closes.session.unwrap(), closes.tab.unwrap());
        hand.desk.does(|cx| change(cx, session, Change::Close(Closes { tabs: vec![tab], session: Some(session), comments: None, after: cx.unit() })).unwrap());
        assert_eq!(hand.session(), comes.session);
        assert!(!activity::is_taken_over(hand.desk.model(), peer.agent));
    }
}

/// The user goes from one to the next: at the window it is the session and its tab, with the keyboard there. The order is `orders`'.
#[test]
fn next_one_that_needs_me_brings_the_tab() {
    let mut hand = Hand::new();
    hand.watches_all();
    let all = [(); 4].map(|()| hand.starts(start(None)));
    let [quiet, unseen, fails, waits] = &all;
    let beside = hand.starts(start(fails.session));
    hand.ends_with(unseen.agent, "finished");
    hand.ends_with(fails.agent, "failed");
    hand.stands_at_a_question(waits.agent);
    // (the one that failed is in a pane without the keyboard)
    assert_eq!(hand.asks(focus(fails.session.unwrap())), Done);
    assert_eq!(hand.asks(PaneSplit { direction: Direction::Right, content: PaneContent::Move(beside.tab.unwrap()), pane: None, focus: None }), Done);
    assert_eq!(hand.asks(focus(quiet.session.unwrap())), Done);
    let mut go = |back| {
        hand.desk.asks(&mut hand.window, SessionNextNeedingYou { back });
        let reply = hand.desk.reply::<SessionNextNeedingYou>(&mut hand.window);
        let desk = hand.window.views.views().desk.clone().unwrap();
        assert_eq!((desk.session, desk.tab), (reply.session, reply.tab));
        reply.tab
    };
    assert_eq!([None; 4].map(&mut go), [waits.tab, fails.tab, unseen.tab, waits.tab]);
    assert_eq!([Some(true); 2].map(&mut go), [unseen.tab, fails.tab]);
    assert_ne!(beside.tab, fails.tab);
    // The Deck has them in the same order, and then the others.
    let rows: Vec<_> = hand.attention().rows.iter().map(|row| (row.session, row.mark, row.tab)).collect();
    assert_eq!(rows, [(waits.session, Mark::Waiting, waits.tab), (fails.session, Mark::Error, fails.tab), (unseen.session, Mark::Unseen, unseen.tab), (quiet.session, Mark::Quiet, None)]);
}

/// Neither what is hidden nor what the filter leaves out hides what waits: the session is among the open ones, and its project is listed.
#[test]
fn waiting_work_shows_through_whatever_is_hidden_or_filtered() {
    let mut hand = Hand::new();
    let [project, docs] = workspace::testing::projects(&mut hand.desk, ["/w/site", "/w/docs"]);
    hand.watches_all();
    let its = hand.starts(start(None));
    let other = hand.starts(start(None));
    let session = its.session.unwrap();
    hand.desk.does(|cx| works_in(cx, session, OpenIn { folder: Place::new("/w/site").unwrap(), project: Some(project), alone: false }));
    let what = [Pinnable::Session(PinSession { session }), Pinnable::Project(PinProject { project })];
    what.into_iter().for_each(|what| assert_eq!(hand.asks(SessionHide { what, hidden: true }), Done));
    let filter = |text: &str| ViewFilter { text: Some(Line::cleaned(text)), running: Some(false), waiting: None, pinned: None, show_hidden: None };
    assert_eq!(hand.navigation().projects.unwrap().len(), 1);
    assert_eq!(hand.asks(filter("zzz")), Done);
    let now = hand.navigation();
    assert_eq!((now.open, now.projects, now.attention, now.waiting_filtered), (Some(vec![]), Some(vec![]), Some(vec![]), None));
    hand.stands_at_a_question(its.agent);
    // (the filter takes it out of the list of the chosen project's sessions, and that says how many)
    for (chosen, many) in [(project, Some(1)), (docs, None)] {
        let at = hand.session();
        assert_eq!(hand.asks(ProjectSelect { project: chosen }), Done);
        assert_eq!(hand.session(), at, "to look through the projects leads nowhere");
        let now = hand.navigation();
        assert_eq!((now.open, now.projects, now.attention, now.waiting_filtered), (Some(vec![session]), Some(vec![project]), Some(vec![session]), many));
    }
    assert_eq!(hand.attention().rows.len(), 2, "the Deck leaves out neither");
    assert_eq!(hand.asks(filter("")), Done);
    let now = hand.navigation();
    assert_eq!((now.open.unwrap().len(), now.waiting_filtered), (2, None));
    assert!(now.projects.unwrap().contains(&project));
    assert_ne!(other.session, its.session);
}

/// A notice of a tab that somebody has before them is read, and so are those there were as soon as they come to it.
#[test]
fn the_bell_knows_what_they_see() {
    let mut hand = Hand::new();
    hand.watches_all();
    let one = hand.starts(start(None));
    let two = hand.starts(start(None));
    hand.is_in_front(true);
    let rings = |hand: &mut Hand, its: &AgentStarted| {
        let notice = Notice { tab: its.tab, session: its.session, harness: Some("scripted".parse().unwrap()), ..Notice::new(NoticeKind::Agent, "Done") };
        hand.desk.does(|cx| activity::ring(cx, notice));
    };
    rings(&mut hand, &one);
    rings(&mut hand, &two);
    let unread = |hand: &mut Hand| {
        hand.desk.asks(&mut hand.window, NoticeList { after: None, limit: None });
        hand.desk.reply::<NoticeList>(&mut hand.window).notices.iter().filter(|row| !row.read).map(|row| row.tab).collect::<Vec<_>>()
    };
    assert_eq!(unread(&mut hand), [one.tab]);
    assert_eq!(hand.asks(focus(one.session.unwrap())), Done);
    assert_eq!(unread(&mut hand), []);
}

/// Another conversation goes on in the tab that they have before them: what the bell has of that one is read, and it rings for it no more.
#[test]
fn the_bell_knows_which_conversation_they_see() {
    let mut hand = Hand::new();
    hand.watches_all();
    let its = hand.starts(start(None));
    hand.is_in_front(true);
    let other: ConversationId = "conv_b".parse().unwrap();
    let rings = |hand: &mut Hand| {
        let notice = Notice { conversation: Some(other.clone()), session: Some(SessionId::here(99)), harness: Some("scripted".parse().unwrap()), ..Notice::new(NoticeKind::Agent, "Done") };
        hand.desk.does(|cx| activity::ring(cx, notice));
    };
    let unread = |hand: &mut Hand| {
        hand.desk.asks(&mut hand.window, NoticeList { after: None, limit: None });
        let all = hand.desk.reply::<NoticeList>(&mut hand.window).notices;
        (all.len(), all.iter().filter(|row| !row.read).count())
    };
    hand.turn(its.agent, true);
    hand.turn(its.agent, false);
    rings(&mut hand);
    assert_eq!(unread(&mut hand), (1, 1));
    let conversation = Some(ConversationFact { conversation: other.clone(), file: None, folder: None, resumed: None, permission_mode: None, position: None });
    let child = hand.child(its.agent);
    hand.desk.does(|cx| drop(activity::saw(cx, its.agent, child, deckhand_protocol::activity::Seen { began: None, conversation, facts: vec![] }).unwrap()));
    assert_eq!(unread(&mut hand), (1, 0));
    rings(&mut hand);
    assert_eq!(unread(&mut hand), (1, 0));
}

/// While Settings is open nobody sees the agent behind it: what that has done is unseen, and the bell has it.
#[test]
fn nothing_is_seen_behind_settings() {
    let mut hand = Hand::new();
    hand.watches_all();
    hand.is_in_front(true);
    let its = hand.starts(start(None));
    let tab = its.tab.unwrap();
    let to = |widget: &str| ViewFocus { widget: Line::cleaned(widget) };
    assert_eq!(hand.asks(to("settings_page")), Done);
    hand.ends_with(its.agent, "finished");
    let notice = Notice { tab: its.tab, session: its.session, harness: Some("scripted".parse().unwrap()), ..Notice::new(NoticeKind::Agent, "Done") };
    hand.desk.does(|cx| activity::ring(cx, notice));
    let unread = |hand: &mut Hand| {
        hand.desk.asks(&mut hand.window, NoticeList { after: None, limit: None });
        hand.desk.reply::<NoticeList>(&mut hand.window).notices.iter().filter(|row| !row.read).count()
    };
    assert_eq!((hand.mark(tab), unread(&mut hand)), ((Mark::Unseen, true), 1));
    assert_eq!(hand.asks(to("")), Done);
    assert_eq!((hand.mark(tab), unread(&mut hand)), ((Mark::Quiet, false), 0));
}

/// Somebody can pin or hide a session before its agent has said which conversation it is in. It is the same one afterwards, whichever of its
/// two names they use, and is on each list once.
#[test]
fn a_session_and_its_conversation_are_one_on_the_lists() {
    let mut hand = Hand::new();
    hand.watches_all();
    assert_eq!(hand.asks(start(None)), Pending);
    let session = hand.session().unwrap();
    let by_session = || Pinnable::Session(PinSession { session });
    let pins = |what, pinned, index| SessionPin { what, pinned, index };
    let hides = |what, hidden| SessionHide { what, hidden };
    let lists = |hand: &Hand| {
        let sessions = &hand.desk.model()[Sessions];
        (sessions.pinned.get(&sidebar::PinnedOf::Sessions).map_or(0, Vec::len), sessions.hidden.len())
    };
    assert_eq!([hand.asks(pins(by_session(), true, None)), hand.asks(hides(by_session(), true))], [Done, Done]);
    // (as they were put there, for each of the ways below)
    let before = {
        let sessions = &hand.desk.model()[Sessions];
        let hidden: Vec<_> = sessions.hidden.iter().map(|(it, ())| it.clone()).collect();
        (sessions.pinned.get(&sidebar::PinnedOf::Sessions).unwrap().clone(), hidden)
    };
    assert!(before.0 == [sidebar::Listed::Session(session)] && before.1 == before.0, "nobody knows its conversation yet: {before:?}");
    hand.looked();
    hand.runs();
    let conversation = hand.started().conversation.unwrap();
    let by_conversation = || Pinnable::Conversation(PinConversation { conversation: conversation.clone() });
    let again = |hand: &mut Hand| {
        hand.desk.does(|cx| {
            let sessions = &mut cx.model[Sessions];
            sessions.pinned.insert(sidebar::PinnedOf::Sessions, before.0.clone());
            sessions.hidden.remove_each(|_, ()| true);
            before.1.iter().for_each(|it| _ = sessions.hidden.insert(it.clone(), ()));
        });
        assert_eq!(lists(hand), (1, 1));
    };
    let is_there = |hand: &Hand| (sidebar::pinned(hand.desk.model(), session), sidebar::is_hidden(hand.desk.model(), session));
    let ways = [("session", by_session()), ("conversation", by_conversation())].into_iter().flat_map(|it| [true, false].map(|on| (it.clone(), on)));
    let came = ways.map(|((name, what), on)| {
        again(&mut hand);
        assert_eq!([hand.asks(pins(what.clone(), on, None)), hand.asks(hides(what, on))], [Done, Done]);
        (name, on, lists(&hand), is_there(&hand))
    });
    let (on, off) = (((1, 1), (Some(0), true)), ((0, 0), (None, false)));
    let should = [("session", true, on), ("session", false, off), ("conversation", true, on), ("conversation", false, off)];
    assert_eq!(came.collect::<Vec<_>>(), should.map(|(name, is_on, (lists, there))| (name, is_on, lists, there)));
}

/// Somebody can watch a tab in which no agent is: they hear that it closes.
#[test]
fn a_tab_without_an_agent_can_be_watched() {
    let mut hand = Hand::new();
    hand.allows(Level::Free);
    let its = hand.starts(start(None));
    let mut agent = hand.of(its.agent, its.session, its.tab);
    let (shell, other) = (tab_of(901), tab_of(902));
    let session = SessionId::here(77);
    hand.desk.does(|cx| [shell, other].into_iter().for_each(|tab| put(cx, tab, session, "sh", None)));
    let watch = |tab| AgentWatch { agent: AgentRef::Tab(tab), on: Some(vec![WatchedFor::Exited].try_into().unwrap()) };
    assert_eq!(hand.said(&mut agent, watch(shell)), Done);
    assert_eq!(hand.said(&mut agent, watch(tab_of(999))), Refused(ErrorCode::NotFound));
    hand.desk.does(|cx| change(cx, session, Change::Close(Closes { tabs: vec![shell], session: None, comments: None, after: cx.unit() })).unwrap());
    let [NewsItem::Watch(WatchNews { what, happened, .. })] = &hand.news(its.agent)[..] else { panic!() };
    assert_eq!((*what, *happened), (Watched::Tab(shell), Some(WatchedFor::Exited)));
}

/// The window comes back to a session, and that is a look: what ran in the tab that it shows goes on, and nothing else does.
#[test]
fn what_the_window_comes_back_to_goes_on() {
    let mut hand = Hand::new();
    let first = hand.talks();
    let second = hand.talks();
    for (at, goes_on) in [(Some(&first), true), (None, false)] {
        match at {
            Some(its) => assert_eq!(hand.asks(focus(its.session.unwrap())), Done),
            None => assert_eq!(hand.asks(AtlasShow { open: false }), Done),
        }
        if at.is_none() {
            hand.reboots();
        } else {
            hand.desk.runs(&mut hand.window, "act build");
            hand.again(Ends::PowerCut);
        }
        hand.desk.later(Duration::ZERO);
        assert_eq!(hand.is_looking(), goes_on);
        if goes_on {
            hand.looked();
            hand.runs();
            assert!(hand.has(first.agent) && !hand.has(second.agent));
        }
    }
    assert_eq!(hand.asks(SessionShowNone {}), Done);
}

/// Atlas's session is there for whoever may write to Atlas, also before it has any tab.
#[test]
fn an_empty_atlas_isnt_told_to_whoever_may_not_reach_it() {
    let mut hand = Hand::new();
    let mut atlas = None;
    hand.desk.does(|cx| atlas = Some(begin(cx, true)));
    let atlas = atlas.unwrap();
    for (level, may) in [(Level::Strict, false), (Level::Free, true)] {
        let change = PolicyChange::Preset(PolicyPreset { preset: level, role: None });
        assert_eq!(hand.asks(PolicySet { change, place: which::Place::Default(which::Yes) }), Done);
        let its = hand.starts(start(None));
        let mut agent = hand.of(its.agent, its.session, its.tab);
        let who = Caller::Agent { agent: its.agent, role: AgentRole::TabAgent };
        let see = See { model: hand.desk.model(), who: &who, client: None };
        assert_eq!((sessions(&see).unwrap().0.contains_key(&atlas), panes(&see).0.contains_key(&atlas)), (may, may), "{level:?}");
        assert_eq!(matches!(hand.said(&mut agent, focus(atlas)), Refused(ErrorCode::NotFound)), !may);
    }
}
