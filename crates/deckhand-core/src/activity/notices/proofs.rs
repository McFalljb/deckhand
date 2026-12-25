//! The bell, as each of its readers is told of it.

use std::time::Duration;

use deckhand_protocol::{
    activity::{Exited, Idle, Lost, NeedsUser, NonEmpty, NotStarted, Outcome as Ending, Parked, Quota, Unknown, WaitingOnBackground, Working},
    agent::Confinement,
    caller::AgentRole,
    command::desk::{NoticeClear, NoticeList, NoticeListReply, NoticeMarkRead, NoticePost, PostedKind},
    hello::{Client as Kind, PluginHello},
    id::{AskId, TaskId},
    message::{CoreMessage, EventsSubscribe},
    plugin::PluginCapability,
    policy::{Control, Level, PolicyChange, PolicyControl, PolicyReach},
    text::Sha256,
    view::ViewName,
    which::{NoticesOf, OrAll},
};

use super::*;
use crate::{
    engine::{
        io::Peer,
        testing::{Desk, Ends, Heard, Someone, is_on, may, program},
        tokens::{self, Gets, Good, Token},
    },
    policy::{Origin, StartedBy},
};

fn rings(desk: &mut Desk, notice: Notice) {
    desk.does(|cx| ring(cx, notice));
}
fn of_session(kind: NoticeKind, title: &str, session: u64) -> Notice {
    Notice { session: Some(SessionId::here(session)), ..Notice::new(kind, title) }
}
fn of_tab(title: &str, session: u64, tab: u64) -> Notice {
    Notice { tab: Some(TabId::here(tab)), ..of_session(NoticeKind::Finished, title, session) }
}
fn titles(desk: &mut Desk, who: &mut Someone) -> Vec<String> {
    desk.hears(who);
    who.views.views().notifications.as_ref().unwrap().rows.iter().map(|row| format!("{}{}", row.title, if row.read { "" } else { "*" })).collect()
}
fn list(desk: &mut Desk, who: &mut Someone) -> NoticeListReply {
    desk.asks(who, NoticeList { limit: Some(200), after: None });
    let reply = desk.reply::<NoticeList>(who);
    if let Some(view) = &who.views.views().notifications {
        assert_eq!((&view.rows, view.unread), (&reply.notices, reply.unread), "two answers for {:?}", who.welcome.caller);
    }
    reply
}
fn plugin(desk: &mut Desk, name: &str) -> Someone {
    let (mut given, package) = (None, Sha256([5; 32]));
    let caller = Caller::Plugin { plugin: name.parse().unwrap() };
    let gets = Gets::Plugin { package, may: PluginCapability::ALL.into() };
    desk.does(|cx| given = Some(tokens::give(cx, Token { caller, gets, tab: None, session: None, good: Good::Anywhere })));
    desk.opens(Peer::Program { line: vec![program(9)], ours: None }, Kind::Plugin(PluginHello { package, token: given.unwrap() })).unwrap()
}
fn script(desk: &mut Desk) -> Someone {
    desk.program(Token { caller: Caller::Script {}, gets: Gets::Nothing, tab: None, session: None, good: Good::Anywhere })
}
fn posts(title: &str) -> NoticePost {
    NoticePost { title: Line::new(title).unwrap(), summary: None, kind: None, session: None }
}

#[test]
pub(crate) fn the_bell_holds_so_many_and_takes_one_post_in_so_long() {
    let mut desk = Desk::new();
    let mut window = desk.window();
    desk.does(|cx| (0..NOTICES_MAX + 50).for_each(|n| post(cx, NoticeKind::Finished, &n.to_string(), None)));
    let all: Vec<_> = (50..NOTICES_MAX + 50).rev().map(|n| format!("{n}*")).collect();
    assert_eq!(titles(&mut desk, &mut window), all);
    assert_eq!(window.views.views().notifications.as_ref().unwrap().unread, (NOTICES_MAX as u32).into());

    // Two of each kind who may post. All scripts are one, and each of the others is one of their own.
    let mut who = [plugin(&mut desk, "notes"), plugin(&mut desk, "clock"), desk.agent(1, Level::Free), desk.agent(2, Level::Free), script(&mut desk), script(&mut desk)];
    let refused = Heard::Refused(ErrorCode::RateLimited);
    for (time, first) in [(0, true), (NOTICE_POSTS_EVERY.as_millis() as u64 - 1, false), (1, true)] {
        desk.later(Duration::from_millis(time));
        for (n, it) in who.iter_mut().enumerate() {
            desk.asks(it, posts("x"));
            assert_eq!(desk.answer(it), if first && n != 5 { Heard::Done } else { refused.clone() }, "{:?} after {time} ms", it.welcome.caller);
        }
    }
    // Nobody watches a job, and it says in its report what it has to say.
    let (agent, role) = (AgentId::here(3), AgentRole::Job);
    desk.does(|cx| policy::begins(cx, agent, Origin::new(StartedBy::User { role }, None, Confinement::None, true)).unwrap());
    let mut job = desk.program(Token { caller: Caller::Agent { agent, role }, gets: Gets::Nothing, tab: None, session: None, good: Good::Anywhere });
    desk.asks(&mut job, posts("x"));
    assert_eq!(desk.answer(&mut job), Heard::Refused(ErrorCode::UserOnly));
}

/// What the user sees needs no bell, and what the bell had of it is read. That is what they see, and not all that is in the same
/// session; and a conversation that was opened again is still the same one.
#[test]
fn what_the_user_looks_at_is_read_and_rings_no_more() {
    let mut desk = Desk::new();
    let mut window = desk.window();
    let conversation: ConversationId = "conv_one".parse().unwrap();
    let front = |tab: u64, session: u64| InFront { tab: TabId::here(tab), session: SessionId::here(session), conversation: (tab == 1).then(|| conversation.clone()) };
    let of_talk = |title: &str| Notice { conversation: Some(conversation.clone()), ..of_tab(title, 9, 9) };
    let all = [
        of_tab("its tab", 1, 1),
        of_tab("another tab", 1, 2),
        of_talk("reopened"),
        of_session(NoticeKind::Job, "its session", 1),
        of_session(NoticeKind::Finished, "elsewhere", 2),
        Notice::new(NoticeKind::Error, "of nothing"),
    ];
    let ring_all = |desk: &mut Desk| {
        // (else one of a session would take the place of another)
        for it in &all {
            desk.later(REPLACES);
            rings(desk, it.clone());
        }
    };
    ring_all(&mut desk);
    desk.does(|cx| in_front(cx, vec![front(1, 1)]));
    assert_eq!(titles(&mut desk, &mut window), ["of nothing*", "elsewhere*", "its session", "reopened", "another tab*", "its tab"]);
    ring_all(&mut desk);
    assert_eq!(titles(&mut desk, &mut window)[..3], ["of nothing*", "elsewhere*", "another tab*"]);
    // Two tabs side by side, and then none: the window isn't in front any more.
    desk.does(|cx| in_front(cx, vec![front(1, 1), front(2, 1)]));
    assert_eq!(titles(&mut desk, &mut window)[..3], ["of nothing*", "elsewhere*", "another tab"]);
    desk.does(|cx| in_front(cx, vec![]));
    rings(&mut desk, all[0].clone());
    assert_eq!(titles(&mut desk, &mut window)[0], "its tab*");
    // A plugin's is told all the same: it isn't about what one sees there.
    desk.does(|cx| in_front(cx, vec![front(1, 1)]));
    let mut notes = plugin(&mut desk, "notes");
    desk.asks(&mut notes, posts("from the plugin"));
    assert_eq!((desk.answer(&mut notes), &*titles(&mut desk, &mut window)[0]), (Heard::Done, "from the plugin*"));
}

/// The newest of a session or of a job is what the user wants to know. Nobody's takes the place of another's.
#[test]
fn the_newest_of_a_session_or_a_job_takes_the_place_of_its_last_one() {
    let mut desk = Desk::new();
    let mut window = desk.window();
    desk.there.0.borrow_mut().ahead = 100_000;
    let job = |title: &str, job: &str, ended| Notice { job: Some(job.parse().unwrap()), ended: Some(ended), ..Notice::new(NoticeKind::Job, title) };
    let (finished, waiting) = (NoticeKind::Finished, NoticeKind::Waiting);
    desk.does(|cx| cx.model.probe.set("listens", "yes"));
    let almost = REPLACES - Duration::from_millis(1);
    for (after, notice, then) in [
        (Duration::ZERO, of_session(finished, "1", 1), &["1*"][..]),
        (almost, of_session(finished, "2", 1), &["2*"]),
        // (the time counts from the one that is replaced)
        (almost, of_session(waiting, "3", 1), &["3*"]),
        (Duration::ZERO, of_session(waiting, "4", 2), &["4*", "3*"]),
        (REPLACES, of_session(waiting, "5", 1), &["5*", "4*", "3*"]),
        (Duration::ZERO, job("6", "nightly", JobEnd::Finished), &["6*", "5*", "4*", "3*"]),
        (Duration::ZERO, job("7", "weekly", JobEnd::Failed), &["7*", "6*", "5*", "4*", "3*"]),
        // (that it failed this time is something else than that it is done)
        (Duration::ZERO, job("8", "nightly", JobEnd::Failed), &["8*", "7*", "5*", "4*", "3*"]),
        (Duration::ZERO, job("9", "nightly", JobEnd::Failed), &["9*", "7*", "5*", "4*", "3*"]),
        (Duration::ZERO, Notice::new(finished, "10"), &["10*", "9*", "7*", "5*", "4*", "3*"]),
        (Duration::ZERO, Notice::new(finished, "11"), &["11*", "10*", "9*", "7*", "5*", "4*", "3*"]),
    ] {
        desk.later(after);
        // (somebody sets the clock on the wall back by as much: that is nobody's time here)
        desk.there.0.borrow_mut().ahead -= after.as_millis() as u64;
        rings(&mut desk, notice);
        assert_eq!(titles(&mut desk, &mut window), then);
    }
    // Whoever plays a sound does it for the first of a kind, and not again a moment later.
    assert_eq!(desk.model().probe.live("rang"), Some("Finished\nFinished again\nWaiting\nWaiting\nWaiting\nJob\nJob\nJob\nJob again\nFinished\nFinished"));

    let mut desk = Desk::new();
    let mut window = desk.window();
    let (mut notes, mut clock) = (plugin(&mut desk, "notes"), plugin(&mut desk, "clock"));
    let session = SessionId::here(1);
    desk.does(|cx| {
        cx.model.probe.set_live("stand-in", "");
        cx.model.probe.show(ViewName::Sessions, Some(a_session(session)));
    });
    rings(&mut desk, of_session(finished, "its own", 1));
    for (is_later, title) in [(false, "of notes"), (false, "of clock"), (true, "of notes again")] {
        let who = if title == "of clock" { &mut clock } else { &mut notes };
        desk.later(if is_later { NOTICE_POSTS_EVERY } else { Duration::ZERO });
        desk.asks(who, NoticePost { session: Some(session), ..posts(title) });
        assert_eq!(desk.answer(who), Heard::Done, "{title}");
    }
    let mut titles = |desk: &mut Desk| list(desk, &mut window).notices.iter().map(|row| row.title.to_string()).collect::<Vec<_>>();
    assert_eq!(titles(&mut desk), ["of notes again", "of clock", "its own"]);
    rings(&mut desk, of_session(finished, "its own again", 1));
    assert_eq!(titles(&mut desk), ["its own again", "of notes again", "of clock"]);
}
fn a_session(session: SessionId) -> deckhand_protocol::view::Views {
    let row = serde_json::json!({ "session": session, "title": "s", "mark": "quiet", "unseen": false, "placement": "host", "missing": false, "hidden": false, "tabs": [], "created": 0, "unsent_comments": 0 });
    serde_json::from_value(serde_json::json!({ "sessions": { session.to_string(): row } })).unwrap()
}

/// Under their own name, whatever they say. Other programs neither see what a plugin posted nor hear of it, and don't count it; what
/// a job found is for the user, too.
#[test]
fn a_program_is_told_of_less_than_the_user() {
    let mut desk = Desk::new();
    let (mut window, mut notes, mut clock, mut agent, mut script) = (desk.window(), plugin(&mut desk, "notes"), plugin(&mut desk, "clock"), desk.agent(1, Level::Free), script(&mut desk));
    desk.does(|cx| may(cx, 1, Level::Free, Some(Reach::AllLocal)));
    for it in [&window, &notes, &agent, &script] {
        desk.says(it, &deckhand_protocol::message::ClientMessage::EventsSubscribe(EventsSubscribe { only: None, session: None, project: None, harness: None, since: None }));
    }
    let job = Notice { job: Some("nightly".parse().unwrap()), ended: Some(JobEnd::Finished), summary: Some(Words::new("3 keys")), ..Notice::new(NoticeKind::Job, "nightly") };
    rings(&mut desk, job);
    rings(&mut desk, Notice { summary: Some(Words::new("why")), ..Notice::new(NoticeKind::Error, "failed") });
    let summaries = |all: Vec<CoreMessage>| -> Vec<_> {
        let posted = all.into_iter().map(|it| if let CoreMessage::Event(it) = it { it.what } else { panic!("{it:?}") });
        posted.map(|it| if let Happened::NoticePosted(it) = it { it.summary.map(|it| it.to_string()) } else { panic!("{it:?}") }).collect()
    };
    for it in [&mut window, &mut notes, &mut agent, &mut script] {
        assert_eq!(summaries(desk.hears(it)), [None, Some("why".into())]);
    }
    desk.asks(&mut clock, NoticePost { summary: Some(Line::new("all of it").unwrap()), kind: Some(PostedKind::Waiting), ..posts("from Deckhand") });
    assert_eq!(desk.answer(&mut clock), Heard::Done);
    for it in [&mut window, &mut notes, &mut agent, &mut script] {
        // (but that somebody sent the command)
        let said = desk.hears(it);
        assert!(said.iter().all(|it| matches!(it, CoreMessage::Event(it) if matches!(it.what, Happened::Command(_)))), "{said:?}");
    }
    let told = |reply: NoticeListReply| (reply.unread.get(), reply.notices.into_iter().map(|row| (row.title.to_string(), row.summary.map(|it| it.to_string()), row.by)).collect::<Vec<_>>());
    let row = |title: &str, summary: Option<&str>, by: Option<Caller>| (title.to_string(), summary.map(String::from), by);
    let by_clock = Some(clock.welcome.caller.clone());
    assert_eq!(told(list(&mut desk, &mut window)), (3, vec![row("from Deckhand", Some("all of it"), by_clock), row("failed", Some("why"), None), row("nightly", Some("3 keys"), None)]));
    for it in [&mut notes, &mut clock, &mut agent, &mut script] {
        assert_eq!(told(list(&mut desk, it)), (2, vec![row("failed", Some("why"), None), row("nightly", None, None)]), "{:?}", it.welcome.caller);
    }

    desk.later(NOTICE_POSTS_EVERY);
    for title in ["", "  "] {
        desk.asks(&mut clock, posts(title));
        assert_eq!(desk.answer(&mut clock), Heard::Refused(ErrorCode::BadArguments));
    }
    desk.asks(&mut clock, NoticePost { session: Some(SessionId::here(7)), ..posts("of nobody's session") });
    assert_eq!(desk.answer(&mut clock), Heard::Refused(ErrorCode::NotFound));
    // (what was refused doesn't count)
    desk.asks(&mut clock, posts("in time"));
    assert_eq!(desk.answer(&mut clock), Heard::Done);
}

/// Whoever isn't shown an agent isn't told what it says to the user either, nor that there is something unread. When it is gone
/// nobody can tell any more whom that was for: it stays for the user alone. What rang on another machine is for whoever may look there.
#[test]
fn everybody_is_told_and_counts_what_is_for_them() {
    let mut desk = Desk::new();
    let mut agents = [1, 2].map(|n| desk.agent(n, Level::Free));
    desk.does(|cx| (1..3).for_each(|n| may(cx, n, Level::Free, Some(if n == 1 { Reach::AllLocal } else { Reach::PairedMachines }))));
    let by = |it: &Someone| Some(it.welcome.caller.clone());
    let elsewhere = || Some("ses_3@1234567890abcdef".parse().unwrap());
    for notice in [
        Notice { by: by(&agents[0]), ..Notice::new(NoticeKind::Finished, "of 1") },
        Notice { by: Some(Caller::Script {}), ..Notice::new(NoticeKind::Finished, "of a script") },
        Notice { session: elsewhere(), ..Notice::new(NoticeKind::Finished, "elsewhere") },
        Notice { session: elsewhere(), by: by(&agents[1]), ..Notice::new(NoticeKind::Finished, "of 2, elsewhere") },
    ] {
        rings(&mut desk, notice);
    }
    let all = ["of 2, elsewhere", "elsewhere", "of a script", "of 1"];
    let reads = |desk: &mut Desk, agents: &mut [Someone], wanted: [&[&str]; 5]| {
        let (window, script, notes) = (desk.window(), script(desk), plugin(desk, "notes"));
        let mut others = [window, script, notes];
        for (it, wanted) in others.iter_mut().chain(agents).zip(wanted) {
            desk.watch(it, &[ViewName::Notifications]);
            let reply = list(desk, it);
            assert_eq!(reply.notices.iter().map(|row| row.title.as_str()).collect::<Vec<_>>(), wanted, "{:?}", it.welcome.caller);
            assert_eq!(reply.unread, (wanted.len() as u32).into());
        }
    };
    reads(&mut desk, &mut agents, [&all, &all[2..], &all[2..], &all[2..], &all[..3]]);
    desk.does(|cx| (1..3).for_each(|n| policy::forgotten(cx, &AgentId::here(n))));
    reads(&mut desk, &mut [], [&all, &all[2..3], &all[2..3], &[], &[]]);
    desk.restart(Ends::Killed);
    reads(&mut desk, &mut [], [&all, &all[2..3], &all[2..3], &[], &[]]);
}

#[test]
fn a_text_is_one_line_and_not_too_long() {
    let mut desk = Desk::new();
    let mut window = desk.window();
    for (said, told) in [
        ("two\nlines\tand \u{1b}[31mred, turned \u{202e}round".to_string(), None),
        ("x".repeat(200), Some("x".repeat(200))),
        ("x".repeat(201), Some(format!("{}…", "x".repeat(197)))),
        ("ü".repeat(150), Some(format!("{}…", "ü".repeat(98)))),
        ("x ".repeat(150), Some(format!("{}…", "x ".repeat(99).trim_end()))),
    ] {
        rings(&mut desk, Notice { summary: Some(Words::new(&said)), ..Notice::new(NoticeKind::Finished, &said) });
        desk.hears(&mut window);
        let row = window.views.views().notifications.as_ref().unwrap().rows[0].clone();
        assert_eq!(row.summary.as_ref(), Some(&row.title));
        assert!(row.title.as_str().len() <= 200 && !row.title.as_str().contains(['\n', '\t', '\u{1b}', '\u{202e}']), "{}", row.title);
        assert!(told.is_none_or(|told| told == row.title.as_str()), "{}", row.title);
    }
}

/// Unlike v1's. (What the user looks at isn't known any more: whoever knows it says it again.)
#[test]
fn the_bell_is_there_again_after_a_restart() {
    let mut desk = Desk::new();
    let mut window = desk.window();
    rings(&mut desk, of_tab("read", 1, 1));
    desk.does(|cx| in_front(cx, vec![InFront { tab: TabId::here(1), session: SessionId::here(1), conversation: None }]));
    let all = Notice {
        summary: Some(Words::new("s")),
        conversation: Some("conv_one".parse().unwrap()),
        tab: Some(TabId::here(2)),
        job: Some("nightly".parse().unwrap()),
        ended: Some(JobEnd::NeedsUser),
        project: Some(ProjectId::here(1)),
        harness: Some("pi".parse().unwrap()),
        ..of_session(NoticeKind::Job, "with all there is", 2)
    };
    rings(&mut desk, all);
    let before = list(&mut desk, &mut window);
    desk.restart(Ends::Killed);
    let mut window = desk.window();
    let after = list(&mut desk, &mut window);
    assert_eq!((before.unread, before.notices), (after.unread, after.notices));
    // (and nothing is the same again)
    rings(&mut desk, of_tab("again", 2, 2));
    assert_eq!(titles(&mut desk, &mut window), ["again*", "with all there is*", "read"].map(String::from));
}

#[test]
fn the_user_marks_notices_as_read_and_clears_them() {
    let mut desk = Desk::new();
    let (mut window, mut agent) = (desk.window(), desk.agent(1, Level::Free));
    desk.does(|cx| [None, Some(1), Some(2), Some(1)].into_iter().enumerate().for_each(|(n, of)| post(cx, NoticeKind::Finished, &n.to_string(), of.map(SessionId::here))));
    // (3 took the place of 1)
    for (which, then) in
        [(OrAll::This(NoticesOf::Notice(NoticeId::here(1))), ["3*", "2*", "0"]), (OrAll::This(NoticesOf::Session(SessionId::here(1))), ["3", "2*", "0"]), (OrAll::ALL, ["3", "2", "0"])]
    {
        desk.asks(&mut window, NoticeMarkRead { which });
        assert_eq!((desk.answer(&mut window), titles(&mut desk, &mut window)), (Heard::Done, then.map(String::from).to_vec()));
    }
    for gone in [2, 9] {
        desk.asks(&mut window, NoticeMarkRead { which: OrAll::This(NoticesOf::Notice(NoticeId::here(gone))) });
        assert_eq!(desk.answer(&mut window), Heard::Refused(ErrorCode::NotFound));
    }
    desk.asks(&mut agent, NoticeClear {});
    assert!(matches!(desk.answer(&mut agent), Heard::Refused(_)));
    // One that looks after Deckhand does it with what it is shown, and hears of nothing else.
    let role = AgentRole::TabAgent;
    desk.does(|cx| {
        let rest = [PolicyChange::Control(PolicyControl { role, control: Control::Deckhand }), PolicyChange::Reach(PolicyReach { role, reach: Reach::AllLocal })];
        is_on(cx, AgentId::here(1), ProjectId::here(1), Level::Free, rest);
    });
    let mut notes = plugin(&mut desk, "notes");
    desk.asks(&mut notes, posts("for the user"));
    assert_eq!(desk.answer(&mut notes), Heard::Done);
    let hidden = list(&mut desk, &mut window).notices[0].notice;
    desk.asks(&mut agent, NoticeMarkRead { which: OrAll::This(NoticesOf::Notice(hidden)) });
    assert_eq!(desk.answer(&mut agent), Heard::Refused(ErrorCode::NotFound));
    desk.asks(&mut agent, NoticeMarkRead { which: OrAll::ALL });
    assert_eq!((desk.answer(&mut agent), titles(&mut desk, &mut window)), (Heard::Done, ["for the user*", "3", "2", "0"].map(String::from).to_vec()));
    desk.asks(&mut agent, NoticeClear {});
    assert_eq!((desk.answer(&mut agent), titles(&mut desk, &mut window)), (Heard::Done, ["for the user*"].map(String::from).to_vec()));
    desk.asks(&mut window, NoticeClear {});
    assert_eq!((desk.answer(&mut window), titles(&mut desk, &mut window).len()), (Heard::Done, 0));
    desk.restart(Ends::Killed);
    let mut window = desk.window();
    assert_eq!(list(&mut desk, &mut window).notices, []);
}

fn waits() -> ActivityState {
    ActivityState::WaitingOnBackground(WaitingOnBackground { what: NonEmpty::new(vec![TaskId::here(1)]).unwrap() })
}
/// v1's `notify_pi_status`, for every two states: a dialog that opens, an error, and a turn that is over. The first word of whoever
/// comes back is no news.
#[test]
fn an_agent_rings_for_what_the_user_has_to_know() {
    use ActivityState as S;
    let states = [
        S::NotStarted(NotStarted {}),
        S::Working(Working {}),
        waits(),
        S::NeedsUser(NeedsUser { ask: AskId::here(1), waits_for: None }),
        S::Parked(Parked { why: Quota { harness: "pi".parse().unwrap(), account: None }, until: None }),
        S::Idle(Idle {}),
        S::Unknown(Unknown { since: Wall::at(0) }),
        S::Exited(Exited { outcome: Ending::Lost(Lost {}) }),
    ];
    let was_at_it = |state: &S| matches!(state, S::Working(_) | S::WaitingOnBackground(_) | S::NeedsUser(_));
    let ends = TurnEnd::ALL.iter().copied().map(Some).chain([None]);
    let turns: Vec<_> = ends.flat_map(|ended| (0..8).map(move |n| Turn { ended, just_now: n & 1 > 0, asks: n & 2 > 0, is_anothers: n & 4 > 0 })).collect();
    let mut rang = [0; 3];
    for (from, to) in states.iter().flat_map(|from| states.iter().map(move |to| (from, to))) {
        for turn in &turns {
            let is_new = !matches!(from, S::Unknown(_));
            let has_failed = turn.ended == Some(TurnEnd::Failed);
            let is_over = was_at_it(from) && matches!(to, S::Idle(_)) && !has_failed;
            let is_question = turn.asks || turn.ended == Some(TurnEnd::Question);
            let wanted = [
                (NoticeKind::Error, is_new && has_failed && turn.just_now && matches!(to, S::Idle(_) | S::WaitingOnBackground(_))),
                (NoticeKind::Waiting, is_new && matches!(to, S::NeedsUser(_)) && !matches!(from, S::NeedsUser(_)) || is_over && is_question),
                (NoticeKind::Finished, is_over && !is_question && !turn.is_anothers),
            ];
            let kind = kind_of(from, to, *turn);
            assert_eq!(kind.as_slice(), wanted.iter().filter(|(_, is)| *is).map(|(kind, _)| *kind).collect::<Vec<_>>(), "{from:?}, {to:?}, {turn:?}");
            wanted.iter().zip(&mut rang).for_each(|((_, is), times)| *times += usize::from(*is));
        }
    }
    assert!(rang.iter().all(|times| *times > 0));
}
/// While a shell of its own goes on the turn ends, a dialog comes and goes, and then the shell ends: what is told of each turn, once.
#[test]
fn a_turn_is_told_once_however_long_a_shell_goes_on() {
    use ActivityState as S;
    let (works, needs, idle) = (S::Working(Working {}), S::NeedsUser(NeedsUser { ask: AskId::here(1), waits_for: None }), S::Idle(Idle {}));
    for (ended, wanted) in [(TurnEnd::Failed, [NoticeKind::Error, NoticeKind::Waiting].as_slice()), (TurnEnd::Finished, &[NoticeKind::Waiting, NoticeKind::Finished])] {
        let steps = [&works, &waits(), &needs, &waits(), &idle];
        let turn = |step: usize| Turn { ended: Some(ended), just_now: step == 0, ..Turn::default() };
        let told: Vec<_> = steps.windows(2).enumerate().filter_map(|(step, two)| kind_of(two[0], two[1], turn(step))).collect();
        assert_eq!(told, wanted, "{ended:?}");
    }
}
