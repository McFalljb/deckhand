//! The bell, as each of its readers is told of it.

use std::time::Duration;

use deckhand_protocol::{
    activity::{Exited, Failed, Idle, Lost, NeedsUser, NonEmpty, NotStarted, Parked, Quota, Succeeded, Unknown, WaitingOnBackground, Working},
    command::{
        CommandName,
        desk::{NoticeList, NoticeListReply, NoticeMarkRead, NoticePost, PostedKind},
    },
    hello::{Client as Kind, PluginHello},
    id::{AskId, TaskId},
    message::{CoreMessage, EventsSubscribe},
    plugin::PluginCapability,
    policy::{Level, Reach},
    text::Sha256,
    version::OrNew,
    view::ViewName,
    which::{NoticesOf, OrAll},
};

use super::*;
use crate::engine::{
    io::Peer,
    testing::{Desk, Ends, Heard, Someone, may, program},
    tokens::{self, Gets, Good, Token},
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
    desk.reply::<NoticeList>(who)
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
    let mut who = vec![plugin(&mut desk, "notes"), plugin(&mut desk, "clock")];
    who.extend([desk.agent(1, Level::Free), desk.agent(2, Level::Free), script(&mut desk), script(&mut desk)]);
    let may: Vec<_> = who.iter().map(|it| it.welcome.commands.contains(&OrNew::Known(CommandName::NoticePost))).collect();
    let refused = Heard::Refused(ErrorCode::RateLimited);
    for (time, first) in [(0, true), (NOTICE_POSTS_EVERY.as_millis() as u64 - 1, false), (1, true)] {
        desk.later(Duration::from_millis(time));
        for (n, it) in who.iter_mut().enumerate().filter(|(n, _)| may[*n]) {
            desk.asks(it, posts("x"));
            assert_eq!(desk.answer(it), if first && n != 5 { Heard::Done } else { refused.clone() }, "{:?} after {time} ms", it.welcome.caller);
        }
    }
    assert!(may[0] && may[1]);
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
    let job = |title: &str, job: &str| Notice { job: Some(job.parse().unwrap()), ..Notice::new(NoticeKind::Job, title) };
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
        (Duration::ZERO, job("6", "nightly"), &["6*", "5*", "4*", "3*"]),
        (Duration::ZERO, job("7", "weekly"), &["7*", "6*", "5*", "4*", "3*"]),
        (Duration::ZERO, job("8", "nightly"), &["8*", "7*", "5*", "4*", "3*"]),
        (Duration::ZERO, Notice::new(finished, "9"), &["9*", "8*", "7*", "5*", "4*", "3*"]),
        (Duration::ZERO, Notice::new(finished, "10"), &["10*", "9*", "8*", "7*", "5*", "4*", "3*"]),
    ] {
        desk.later(after);
        rings(&mut desk, notice);
        assert_eq!(titles(&mut desk, &mut window), then);
    }
    // Whoever plays a sound does it for the first of a kind, and not again a moment later.
    assert_eq!(desk.model().probe.live("rang"), Some("Finished\nFinished again\nWaiting\nWaiting\nWaiting\nJob\nJob\nJob again\nFinished\nFinished"));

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

/// Whoever isn't shown that agent isn't told what it says to the user either, nor that there is something unread.
#[test]
fn what_an_agent_posted_is_told_to_those_who_are_shown_the_agent() {
    let mut desk = Desk::new();
    let (mut window, mut its, mut other, mut script, mut notes) = (desk.window(), desk.agent(1, Level::Free), desk.agent(2, Level::Free), script(&mut desk), plugin(&mut desk, "notes"));
    desk.does(|cx| (1..3).for_each(|n| may(cx, n, Level::Free, Some(Reach::AllLocal))));
    rings(&mut desk, Notice { by: Some(its.welcome.caller.clone()), ..Notice::new(NoticeKind::Finished, "of the agent") });
    rings(&mut desk, Notice { by: Some(Caller::Script {}), ..Notice::new(NoticeKind::Finished, "of a script") });
    for (it, is_told) in [(&mut window, true), (&mut its, true), (&mut other, false), (&mut script, true), (&mut notes, true)] {
        let reply = list(&mut desk, it);
        assert_eq!((reply.unread.get(), reply.notices.len()), if is_told { (2, 2) } else { (1, 1) }, "{:?}", it.welcome.caller);
        assert!(reply.notices.iter().all(|row| row.by.is_some()));
    }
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
    rings(&mut desk, of_tab("again", 3, 1));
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
    desk.asks(&mut window, NoticeClear {});
    assert_eq!((desk.answer(&mut window), titles(&mut desk, &mut window).len()), (Heard::Done, 0));
    desk.restart(Ends::Killed);
    let mut window = desk.window();
    assert_eq!(list(&mut desk, &mut window).notices, []);
}

/// v1's `notify_pi_status`, for every two states: a dialog that opens, an error, and a turn that is over. The first word of whoever
/// comes back is no news.
#[test]
fn an_agent_rings_for_what_the_user_has_to_know() {
    use ActivityState as S;
    let failed = || Ending::Failed(Failed { code: ErrorCode::ProgramFailed, message: None });
    let states = [
        S::NotStarted(NotStarted {}),
        S::Working(Working {}),
        S::WaitingOnBackground(WaitingOnBackground { what: NonEmpty::new(vec![TaskId::here(1)]).unwrap() }),
        S::NeedsUser(NeedsUser { ask: AskId::here(1), waits_for: None }),
        S::Parked(Parked { why: Quota { harness: "pi".parse().unwrap(), account: None }, until: None }),
        S::Idle(Idle {}),
        S::Unknown(Unknown { since: Wall::at(0) }),
        S::Exited(Exited { outcome: Ending::Lost(Lost {}) }),
    ];
    let (done, lost, not_done) = (Ending::Done(Succeeded { warnings: vec![] }), Ending::Lost(Lost {}), failed());
    let was_at_it = |state: &S| matches!(state, S::Working(_) | S::WaitingOnBackground(_) | S::NeedsUser(_));
    let mut rang = 0;
    for (from, to) in states.iter().flat_map(|from| states.iter().map(move |to| (from, to))) {
        for (ended, asks, is_anothers) in [None, Some(&done), Some(&lost), Some(&not_done)].into_iter().flat_map(|it| [(it, false, false), (it, true, false), (it, false, true), (it, true, true)]) {
            let kind = kind_of(from, to, Turn { ended, asks, is_anothers });
            let is_over = was_at_it(from) && matches!(to, S::Idle(_));
            let is_asked = matches!(to, S::NeedsUser(_)) && !matches!(from, S::NeedsUser(_) | S::Unknown(_));
            let has_failed = is_over && matches!(ended, Some(Ending::Failed(_)));
            assert_eq!(kind == Some(NoticeKind::Error), has_failed);
            assert_eq!(kind == Some(NoticeKind::Waiting), is_asked || is_over && !has_failed && asks, "{from:?}, {to:?}");
            assert_eq!(kind == Some(NoticeKind::Finished), is_over && !has_failed && !asks && !is_anothers, "{from:?}, {to:?}");
            assert_eq!(kind.is_some(), matches!(kind, Some(NoticeKind::Error | NoticeKind::Waiting | NoticeKind::Finished)));
            rang += usize::from(kind.is_some());
        }
    }
    assert!(rang > 0);
}
