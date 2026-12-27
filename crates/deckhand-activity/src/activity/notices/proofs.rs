//! The bell, as the user has it. (Who else is shown what of it, `toolset` proves.)

use std::time::Duration;

use deckhand_protocol::{
    activity::{Exited, Idle, Lost, NeedsUser, NonEmpty, NotStarted, Outcome as Ending, Parked, Quota, Unknown, WaitingOnBackground, Working},
    agent::Confinement,
    caller::AgentRole,
    command::desk::NoticePost,
    id::{AgentId, AskId, TaskId},
    plugin::PluginCapability,
    policy::Level,
};

use super::*;
use crate::{
    activity::proofs::desk::Desk,
    engine::{
        testing::{Ends, Heard, Someone, always, for_script, probe::Probe},
        tokens::{Gets, Token},
    },
    policy::{self, Origin, StartedBy},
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
fn plugin(desk: &mut Desk, name: &str) -> Someone {
    desk.plugin(name, PluginCapability::ALL)
}
fn script(desk: &mut Desk) -> Someone {
    desk.program(for_script())
}
fn posts(title: &str) -> NoticePost {
    NoticePost { title: Line::new(title).unwrap(), summary: None, kind: None, session: None }
}

#[test]
pub(in crate::activity) fn the_bell_holds_so_many_and_takes_one_post_in_so_long() {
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
    desk.does(|cx| policy::begins(cx, agent, Origin::new(StartedBy::User { role, asked: None }, None, Confinement::None, true)).unwrap());
    let mut job = desk.program(Token { caller: Caller::Agent { agent, role }, gets: Gets::Nothing, tab: None, session: None, good: always() });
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
    let job = |title: &str, job: &str, ended| Notice { job: Some(job.parse().unwrap()), ended: Some(ended), ..Notice::new(NoticeKind::Job, title) };
    let (finished, waiting) = (NoticeKind::Finished, NoticeKind::Waiting);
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
        desk.there.0.borrow_mut().wall -= after.as_millis() as i64;
        rings(&mut desk, notice);
        assert_eq!(titles(&mut desk, &mut window), then);
    }
    // Whoever plays a sound does it for the first of a kind, and not again a moment later.
    assert_eq!(desk.model()[Probe].live("rang"), Some("Finished\nFinished again\nWaiting\nWaiting\nWaiting\nJob\nJob\nJob\nJob again\nFinished\nFinished"));

    let mut desk = Desk::new();
    let mut window = desk.window();
    let (mut notes, mut clock) = (plugin(&mut desk, "notes"), plugin(&mut desk, "clock"));
    let session = SessionId::here(1);
    rings(&mut desk, of_session(finished, "its own", 1));
    for (is_later, title) in [(false, "of notes"), (false, "of clock"), (true, "of notes again")] {
        let who = if title == "of clock" { &mut clock } else { &mut notes };
        desk.later(if is_later { NOTICE_POSTS_EVERY } else { Duration::ZERO });
        desk.asks(who, NoticePost { session: Some(session), ..posts(title) });
        assert_eq!(desk.answer(who), Heard::Done, "{title}");
    }
    assert_eq!(titles(&mut desk, &mut window), ["of notes again*", "of clock*", "its own*"]);
    rings(&mut desk, of_session(finished, "its own again", 1));
    assert_eq!(titles(&mut desk, &mut window), ["its own again*", "of notes again*", "of clock*"]);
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
    desk.hears(&mut window);
    let before = window.views.views().notifications.clone().unwrap();
    assert_eq!(before.rows.len(), 2);
    desk.restart(Ends::Killed);
    let mut window = desk.window();
    desk.hears(&mut window);
    assert_eq!(window.views.views().notifications.as_ref(), Some(&before));
    // (and nothing is the same again)
    rings(&mut desk, of_tab("again", 2, 2));
    assert_eq!(titles(&mut desk, &mut window), ["again*", "with all there is*", "read"].map(String::from));
}

/// What the user hears while an agent goes through these, one after the other. `works:failed`: its turn failed in the step in which it
/// came to that. (v1's `notify_pi_status`, but that nothing hides a turn that failed.)
#[test]
fn an_agent_rings_for_what_the_user_has_to_know() {
    use ActivityState as S;
    let state = |word: &str| match word {
        "new" => S::NotStarted(NotStarted {}),
        "works" => S::Working(Working {}),
        "shell" => S::WaitingOnBackground(WaitingOnBackground { what: NonEmpty::new(vec![TaskId::here(1)]).unwrap() }),
        "asks" => S::NeedsUser(NeedsUser { ask: AskId::here(1), waits_for: None }),
        "parked" => S::Parked(Parked { why: Quota { harness: "pi".parse().unwrap(), account: None }, until: None }),
        "idle" => S::Idle(Idle { after: None }),
        "lost" => S::Unknown(Unknown { since: Wall::at(0) }),
        "over" => S::Exited(Exited { outcome: Ending::Lost(Lost {}) }),
        other => panic!("{other}"),
    };
    let hears = |history: &str, asks: bool, is_anothers: bool| -> String {
        let steps: Vec<_> = history.split(' ').map(|step| step.split_once(':').unwrap_or((step, ""))).collect();
        let (mut ended, mut heard) = (None, vec![]);
        for two in steps.windows(2) {
            let ([(from, _), (to, how)], just_now) = ([two[0], two[1]], !two[1].1.is_empty());
            // (how it ended is known until another one begins)
            ended = if just_now { Some(serde_json::from_value(how.into()).unwrap()) } else { ended.filter(|_| to != "works") };
            heard.extend(kind_of(&state(from), &state(to), Turn { ended, just_now, asks, is_anothers }).map(|kind| format!("{kind:?}")));
        }
        heard.join(" ")
    };
    for (history, heard) in [
        ("new works idle:finished works idle:finished", "Finished Finished"),
        ("works idle:question", "Waiting"),
        ("works asks works idle:finished", "Waiting Finished"),
        // While a shell of its own goes on the turn ends, a dialog comes and goes, and then the shell ends.
        ("works shell:finished asks shell idle", "Waiting Finished"),
        ("works shell:failed asks shell idle", "Error Waiting"),
        // It fails while a question is open or there is no quota, and that goes by or not.
        ("works asks asks:failed idle works idle:finished", "Waiting Error Finished"),
        ("works parked:failed idle", "Error"),
        ("works parked parked:failed over", "Error"),
        ("works over:failed", "Error"),
        // A question that opens in the same step says enough.
        ("works asks:failed idle", "Waiting"),
        // The first word of whoever comes back is no news, whatever it is.
        ("works lost idle:failed works idle:finished", "Finished"),
        ("lost asks", ""),
        ("works parked idle", ""),
        ("works over", ""),
    ] {
        assert_eq!(hears(history, false, false), heard, "{history}");
    }
    // One of its action items is open; and another agent started it and hears by itself that it is done.
    for (asks, is_anothers, finished) in [(true, false, "Waiting"), (false, true, ""), (true, true, "Waiting")] {
        assert_eq!(["finished", "question", "failed"].map(|how| hears(&format!("works idle:{how}"), asks, is_anothers)), [finished, "Waiting", "Error"], "{asks} {is_anothers}");
    }
}
