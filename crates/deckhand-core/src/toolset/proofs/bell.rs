//! Who is shown what of the bell, and who changes what in it.

use deckhand_protocol::{
    command::desk::{NoticeListReply, PostedKind},
    view::{JobEnd, NoticeRow},
};

use super::*;
use crate::{
    activity::{Account, Known, New, testing::NOTICE_POSTS_EVERY},
    engine::testing::{Ends, for_script},
    model::place::{Place, Words},
};

fn rings(desk: &mut Desk, notice: Notice) {
    desk.does(|cx| activity::ring(cx, notice));
}
fn titles(desk: &mut Desk, who: &mut Someone) -> Vec<String> {
    desk.hears(who);
    who.views.views().notifications.as_ref().unwrap().rows.iter().map(|row| format!("{}{}", row.title, if row.read { "" } else { "*" })).collect()
}
fn list(desk: &mut Desk, who: &mut Someone) -> NoticeListReply {
    desk.asks(who, NoticeList { limit: Positive::new(200), after: None });
    let reply = desk.reply::<NoticeList>(who);
    if let Some(view) = &who.views.views().notifications {
        assert_eq!((&view.rows, view.unread), (&reply.notices, reply.unread), "two answers for {:?}", who.welcome.caller);
    }
    reply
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
fn listens(since: Option<EventPlace>) -> ClientMessage {
    ClientMessage::EventsSubscribe(EventsSubscribe { only: None, session: None, project: None, harness: None, since })
}

/// Under their own name, whatever they say. Other programs neither see what a plugin posted nor hear of it, and don't count it; what
/// a job found is for the user, too. A plugin is told no summary: it can be what somebody said in a conversation.
#[test]
fn a_program_is_told_of_less_than_the_user() {
    let mut desk = Desk::new();
    let (mut window, mut notes, mut clock, mut agent, mut script) = (desk.window(), plugin(&mut desk, "notes"), plugin(&mut desk, "clock"), desk.agent(1, Level::Free), script(&mut desk));
    desk.does(|cx| may(cx, 1, Level::Free, Some(Reach::AllLocal)));
    for it in [&window, &notes, &agent, &script] {
        desk.says(it, &ClientMessage::EventsSubscribe(EventsSubscribe { only: None, session: None, project: None, harness: None, since: None }));
    }
    let job = Notice { job: Some("nightly".parse().unwrap()), ended: Some(JobEnd::Finished), summary: Some(Words::new("3 keys")), ..Notice::new(NoticeKind::Job, "nightly") };
    rings(&mut desk, job);
    rings(&mut desk, Notice { summary: Some(Words::new("why")), ..Notice::new(NoticeKind::Error, "failed") });
    let events = |desk: &mut Desk, who: &mut Someone| -> Vec<_> {
        desk.hears(who)
            .into_iter()
            .filter(|m| !matches!(m,CoreMessage::Call(deckhand_protocol::message::Call {what:deckhand_protocol::message::CallWhat::Notify(_),..}) if who.welcome.caller.is_user()))
            .collect()
    };
    let summaries = |all: Vec<CoreMessage>| -> Vec<_> {
        let posted = all.into_iter().map(|it| if let CoreMessage::Event(it) = it { it.what } else { panic!("{it:?}") });
        posted.map(|it| if let Happened::NoticePosted(it) = it { it.summary.map(|it| it.to_string()) } else { panic!("{it:?}") }).collect()
    };
    for (it, why) in [(&mut window, Some("why")), (&mut notes, None), (&mut agent, Some("why")), (&mut script, Some("why"))] {
        assert_eq!(summaries(events(&mut desk, it)), [None, why.map(String::from)]);
    }
    desk.asks(&mut clock, NoticePost { summary: Some(Line::new("all of it").unwrap()), kind: Some(PostedKind::Waiting), ..posts("from Deckhand") });
    assert_eq!(desk.answer(&mut clock), Heard::Done);
    for it in [&mut window, &mut notes, &mut agent, &mut script] {
        // (but that somebody sent the command)
        let said = events(&mut desk, it);
        assert!(said.iter().all(|it| matches!(it, CoreMessage::Event(it) if matches!(it.what, Happened::Command(_)))), "{said:?}");
    }
    let told = |reply: NoticeListReply| (reply.unread.get(), reply.notices.into_iter().map(|row| (row.title.to_string(), row.summary.map(|it| it.to_string()), row.by)).collect::<Vec<_>>());
    let row = |title: &str, summary: Option<&str>, by: Option<Caller>| (title.to_string(), summary.map(String::from), by);
    let by_clock = Some(clock.welcome.caller.clone());
    assert_eq!(told(list(&mut desk, &mut window)), (3, vec![row("from Deckhand", Some("all of it"), by_clock), row("failed", Some("why"), None), row("nightly", Some("3 keys"), None)]));
    for (it, why) in [(&mut notes, None), (&mut clock, None), (&mut agent, Some("why")), (&mut script, Some("why"))] {
        assert_eq!(told(list(&mut desk, it)), (2, vec![row("failed", why, None), row("nightly", None, None)]), "{:?}", it.welcome.caller);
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
/// nobody can tell any more whom that was for: it stays for the user alone. What is on another machine is for whoever may look there,
/// also if only its own id says so. **Their events are what the bell shows them,** when it rings and when they ask for it again.
#[test]
fn everybody_is_told_and_counts_what_is_for_them() {
    let mut desk = Desk::new();
    let [near, far] = [1, 2].map(|n| desk.agent(n, Level::Free));
    desk.does(|cx| (1..3).for_each(|n| may(cx, n, Level::Free, Some(if n == 1 { Reach::AllLocal } else { Reach::PairedMachines }))));
    let visitor = "agt_9@1234567890abcdef".parse().unwrap();
    desk.does(|cx| is_on(cx, visitor, ProjectId::here(9), Level::Free, []));
    let (by_near, by_far) = (Some(near.welcome.caller.clone()), Some(far.welcome.caller.clone()));
    let mut all = [desk.window(), script(&mut desk), plugin(&mut desk, "notes"), near, far];
    let listens = |since| ClientMessage::EventsSubscribe(EventsSubscribe { only: None, session: None, project: None, harness: None, since });
    all.iter().for_each(|it| desk.says(it, &listens(None)));
    let elsewhere = || Some("ses_3@1234567890abcdef".parse().unwrap());
    let job = |id: &str| Notice { job: Some(id.parse().unwrap()), ended: Some(JobEnd::Failed), ..Notice::new(NoticeKind::Job, id) };
    for notice in [
        Notice { by: by_near, ..Notice::new(NoticeKind::Finished, "of 1") },
        Notice { by: Some(Caller::Script {}), ..Notice::new(NoticeKind::Finished, "of a script") },
        job("nightly"),
        job("nightly@1234567890abcdef"),
        Notice { session: elsewhere(), ..Notice::new(NoticeKind::Finished, "elsewhere") },
        Notice { session: elsewhere(), by: by_far, ..Notice::new(NoticeKind::Finished, "of 2, elsewhere") },
        Notice { by: Some(Caller::Agent { agent: visitor, role: AgentRole::TabAgent }), ..Notice::new(NoticeKind::Finished, "of a visitor") },
    ] {
        rings(&mut desk, notice);
    }
    let everything = ["of a visitor", "of 2, elsewhere", "elsewhere", "nightly@1234567890abcdef", "nightly", "of a script", "of 1"];
    let titles = |reply: &NoticeListReply, which: &dyn Fn(&NoticeRow) -> bool| reply.notices.iter().filter(|row| which(row)).map(|row| row.title.to_string()).collect::<Vec<_>>();
    let reads = |desk: &mut Desk, all: &mut [Someone], wanted: &[&[&str]]| {
        for (it, wanted) in all.iter_mut().zip(wanted) {
            desk.watch(it, &[ViewName::Notifications]);
            let reply = list(desk, it);
            assert_eq!(titles(&reply, &|_| true), *wanted, "{:?}", it.welcome.caller);
            assert_eq!(reply.unread, (wanted.len() as u32).into());
        }
    };
    let events = |said: Vec<CoreMessage>| -> Vec<_> { said.into_iter().filter_map(|it| if let CoreMessage::Event(it) = it { Some(it) } else { None }).collect() };
    for it in &mut all {
        let live = events(desk.hears(it));
        desk.says(it, &listens(Some(EventPlace { seq: 0.into(), ..live[0].place })));
        assert_eq!(events(desk.hears(it)), live);
        let heard = live.iter().rev().map(|it| if let Happened::NoticePosted(it) = &it.what { it.title.to_string() } else { panic!("{it:?}") });
        assert_eq!(heard.collect::<Vec<_>>(), titles(&list(&mut desk, it), &|row| row.by.is_none()), "{:?}", it.welcome.caller);
    }
    reads(&mut desk, &mut all, &[&everything, &everything[4..], &everything[4..], &everything[4..], &everything[..6]]);
    desk.does(|cx| (1..3).for_each(|n| policy::forgotten(cx, &AgentId::here(n))));
    reads(&mut desk, &mut all, &[&everything, &everything[4..6], &everything[4..6]]);
    desk.restart(Ends::Killed);
    all[..2].iter_mut().for_each(|it| desk.comes_back(it));
    all[2] = plugin(&mut desk, "notes");
    reads(&mut desk, &mut all, &[&everything, &everything[4..6], &everything[4..6]]);
}

/// What rang for an agent is for those who may see that one: it says by its tab whose it is. Of what says that by nothing but that it is an
/// agent's, or whose tab is gone, no other agent hears. A plugin does, but not what was said there.
#[test]
fn what_rang_for_a_hidden_agent_is_hidden_with_it() {
    let mut desk = Desk::new();
    // 5 is of the same account as 1, and 6 isn't. Both may look everywhere here.
    desk.does(|cx| {
        for (n, account) in [(1, "work"), (5, "work"), (6, "third")] {
            may(cx, n, Level::Free, Some(Reach::AllLocal));
            let account = Some(Account { name: Line::new(account).unwrap(), folder: Place::new(&format!("/home/ada/.{account}")).unwrap() });
            let new = activity::testing::new(n);
            activity::comes(cx, AgentId::here(n), New { known: Known { account, ..new.known }, ..new });
        }
    });
    let mut readers = [desk.window(), script(&mut desk), desk.browser(), plugin(&mut desk, "notes"), desk.program(testing::for_agent(5)), desk.program(testing::for_agent(6))];
    for it in &mut readers {
        desk.watch(it, &[ViewName::Notifications]);
        desk.says(it, &listens(None));
    }
    let (harness, conversation) = (Some("pi".parse().unwrap()), Some("conv_x".parse().unwrap()));
    let of = |title: &str| Notice { summary: Some(Words::new("what it said")), ..Notice::new(NoticeKind::Error, title) };
    let in_tab = |title: &str, tab: u64| Notice { tab: Some(TabId::here(tab)), session: Some(SessionId::here(tab)), harness: harness.clone(), conversation: conversation.clone(), ..of(title) };
    for notice in
        [in_tab("in its tab", 1), in_tab("its tab is gone", 77), Notice { harness: harness.clone(), ..of("without a tab") }, Notice { conversation: conversation.clone(), ..of("of a conversation") }]
    {
        rings(&mut desk, notice);
    }
    let all = ["of a conversation", "without a tab", "its tab is gone", "in its tab"];
    for (it, (sees, is_told)) in readers.iter_mut().zip([(&all[..], true), (&all, true), (&all, true), (&all, false), (&all[3..], true), (&[], true)]) {
        let events = desk.hears(it).into_iter().rev().filter_map(|it| if let CoreMessage::Event(Event { what: Happened::NoticePosted(it), .. }) = it { Some((it.title, it.summary)) } else { None });
        let (heard, listed) = (events.collect::<Vec<_>>(), list(&mut desk, it).notices.into_iter().map(|row| (row.title, row.summary)).collect::<Vec<_>>());
        assert_eq!(listed.iter().map(|(title, _)| title.as_str()).collect::<Vec<_>>(), sees, "{:?}", it.welcome.caller);
        assert!(listed.iter().all(|(_, summary)| summary.is_some() == is_told), "{:?}", it.welcome.caller);
        assert_eq!(heard, listed, "{:?}", it.welcome.caller);
    }
}

#[test]
fn the_user_marks_notices_as_read_and_clears_them() {
    let mut desk = Desk::new();
    let (mut window, mut agent) = (desk.window(), desk.agent(1, Level::Free));
    desk.does(|cx| [None, Some(1), Some(2), Some(1)].into_iter().enumerate().for_each(|(n, of)| activity::post(cx, NoticeKind::Finished, &n.to_string(), of.map(SessionId::here))));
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
