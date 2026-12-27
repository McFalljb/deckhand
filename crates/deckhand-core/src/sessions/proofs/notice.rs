//! What reaches the user's window, independently of what stayed in the bell.
use std::time::Duration;

use super::agents::Hand;
use super::*;
use crate::activity::Notice;
use deckhand_protocol::{
    agent::AgentRef,
    caller::Caller,
    command::{
        agents::{ActionItemAnswer, ActionItemSet, ActionItemWithdraw},
        desk::{NoticeKind, SettingSet},
    },
    id::{JobId, MachineId},
    message::{Call, CallWhat, CoreMessage, Notify},
    settings::{NoticeSound, NotificationSettings, NotifyBy, NotifyWhen, Setting},
    view::JobEnd,
};

fn sent(desk: &mut Desk, window: &mut Someone) -> Vec<Notify> {
    desk.hears(window)
        .into_iter()
        .filter_map(|message| match message {
            CoreMessage::Call(Call { what: CallWhat::Notify(it), .. }) => Some(it),
            _ => None,
        })
        .collect()
}

#[test]
fn not_collecting_does_not_silence_a_notice() {
    let mut desk = Desk::new();
    let mut window = desk.window();
    desk.watch(&mut window, &[ViewName::Notifications]);
    let mut settings = NotificationSettings::at_first();
    settings.waiting = Some(NotifyBy { bell: false, system: NotifyWhen::Never, sound: NoticeSound::Glass });
    desk.asks(&mut window, SettingSet { setting: Setting::Notifications(settings) });
    assert_eq!(desk.answer(&mut window), Heard::Done);
    desk.does(|cx| activity::post(cx, NoticeKind::Waiting, "For you", None));
    let calls = sent(&mut desk, &mut window);
    assert_eq!(calls.len(), 1);
    assert_eq!((calls[0].shown, calls[0].sound), (false, NoticeSound::Glass));
    assert!(window.views.views().notifications.as_ref().unwrap().rows.is_empty());
}

#[test]
fn groups_are_independent_and_a_finished_job_is_bell_only() {
    let defaults = NotificationSettings::at_first();
    let behind = |what: &Notice, by: NotifyBy| super::super::notice::decide(what, &by, false);
    let job = |ended| Notice { ended: Some(ended), ..Notice::new(NoticeKind::Job, "Build") };
    assert_eq!(behind(&job(JobEnd::Finished), defaults.jobs.clone().unwrap()), (false, NoticeSound::None));
    assert_eq!(behind(&job(JobEnd::Failed), defaults.jobs.unwrap()), (true, NoticeSound::None));
    for (kind, by, wants) in [
        (NoticeKind::Finished, defaults.finished, (false, NoticeSound::None)),
        (NoticeKind::Waiting, defaults.waiting, (true, NoticeSound::Tink)),
        (NoticeKind::Error, defaults.errors, (true, NoticeSound::None)),
    ] {
        let what = Notice::new(kind, "test");
        assert_eq!(behind(&what, by.unwrap()), wants);
        for system in [NotifyWhen::Never, NotifyWhen::Background, NotifyWhen::Always] {
            for bell in [true, false] {
                let by = NotifyBy { system, bell, sound: NoticeSound::Glass };
                assert_eq!(behind(&what, by.clone()), (system != NotifyWhen::Never, NoticeSound::Glass));
                assert_eq!(super::super::notice::decide(&what, &by, true), if system == NotifyWhen::Always { (true, NoticeSound::Glass) } else { (false, NoticeSound::None) });
            }
        }
    }
}

#[test]
fn a_burst_has_two_banners_one_summary_and_no_pile_of_sounds() {
    let mut desk = Desk::new();
    let mut window = desk.window();
    let mut settings = NotificationSettings::at_first();
    settings.finished = settings.waiting.clone();
    settings.errors.as_mut().unwrap().bell = false;
    desk.asks(&mut window, SettingSet { setting: Setting::Notifications(settings) });
    assert_eq!(desk.answer(&mut window), Heard::Done);
    let mut ring = |ms, kind, session, by| {
        desk.later(Duration::from_millis(ms));
        desk.does(|cx| activity::ring(cx, Notice { by, session: Some(SessionId::here(session)), ..Notice::new(kind, "/private/work/file") }));
        sent(&mut desk, &mut window)
    };
    use NoticeKind::*;
    let posted = ring(0, Waiting, 1, Some(Caller::Plugin { plugin: "plugin_build".parse().unwrap() }));
    assert_eq!(posted[0].sound, NoticeSound::None);
    assert!(posted[0].title.as_str().starts_with("plugin_build"));
    assert!(posted[0].item.is_none() && !posted[0].title.as_str().contains('/'));
    let first = ring(0, Waiting, 1, None);
    assert_eq!(first[0].sound, NoticeSound::Tink);
    assert!(!first[0].title.as_str().contains('/'));
    assert!(ring(0, Error, 1, None).is_empty());
    assert_eq!(ring(999, Finished, 2, None)[0].sound, NoticeSound::None);
    let sum = ring(1, Waiting, 3, None).remove(0);
    assert_eq!((sum.sound, sum.session, sum.tab, sum.item), (NoticeSound::Tink, None, None, None));
    assert_eq!(sum.body.as_str(), "2 sessions need you, 1 finished");
    assert!(ring(3999, Waiting, 4, None).is_empty());
    assert_eq!(ring(1, Waiting, 5, None).len(), 1);
    assert!(ring(4999, Waiting, 1, None).is_empty());
    assert_eq!(ring(1, Finished, 1, None).len(), 1);
    desk.does(|cx| activity::post(cx, Error, "Couldn't save", None));
    desk.hears(&mut window);
    desk.does_as(&window, |cx| {
        let all: Vec<_> = activity::bell(&cx.see()).collect();
        assert_eq!(all[0].title.as_str(), "Couldn't save");
        assert_eq!(all.iter().filter(|row| row.kind == Error).count(), 1);
    });
}

#[test]
fn the_button_is_only_for_the_question_that_was_shown() {
    let mut hand = Hand::new();
    let its = hand.talks();
    let mut who = hand.of(its.agent, its.session, its.tab);
    let ask = |question: &str| serde_json::from_value::<ActionItemSet>(serde_json::json!({"item":"where","question":question})).unwrap();
    hand.turn(its.agent, true);
    assert_eq!(hand.said(&mut who, ask("First?")), Heard::Done);
    hand.turn(its.agent, false);
    let mut all = sent(&mut hand.desk, &mut hand.window);
    assert_eq!(all.len(), 1);
    let button = all.pop().unwrap();
    assert_eq!((button.agent, button.session, button.tab), (Some(its.agent), its.session, its.tab));
    let answer = ActionItemAnswer {
        agent: AgentRef::Agent(button.agent.unwrap()),
        item: button.item.unwrap(),
        rev: button.rev.unwrap(),
        text: Some(Text::new("A reply").unwrap()),
        chosen: None,
        changes: None,
    };
    assert_eq!(hand.said(&mut who, ask("Second?")), Heard::Done);
    assert_eq!(hand.asks(answer.clone()), Heard::Refused(ErrorCode::Stale));
    assert_eq!(hand.said(&mut who, ActionItemWithdraw { item: answer.item.clone() }), Heard::Done);
    assert_eq!(hand.asks(answer), Heard::Refused(ErrorCode::Stale));
    assert_eq!(hand.said(&mut who, ask("Third?")), Heard::Done);
    let other = ActionItemSet { item: Line::cleaned("other"), ..ask("Which?") };
    assert_eq!(hand.said(&mut who, other), Heard::Done);
    let button = |hand: &mut Hand, session| {
        hand.desk.later(Duration::from_secs(11));
        hand.desk.does(|cx| activity::ring(cx, Notice { session: Some(session), tab: its.tab, ..Notice::new(NoticeKind::Waiting, "Waiting") }));
        sent(&mut hand.desk, &mut hand.window).remove(0)
    };
    let here = its.session.unwrap();
    assert!(button(&mut hand, here).item.is_none());
    assert_eq!(hand.said(&mut who, ActionItemWithdraw { item: Line::cleaned("other") }), Heard::Done);
    assert!(button(&mut hand, SessionId::on(MachineId([1; 8]), 1)).item.is_none());
    let last = button(&mut hand, here);
    let reply =
        ActionItemAnswer { agent: AgentRef::Agent(last.agent.unwrap()), item: last.item.unwrap(), rev: last.rev.unwrap(), text: Some(Text::new("Keep this").unwrap()), chosen: None, changes: None };
    assert_eq!(hand.asks(reply.clone()), Heard::Done);
    assert_eq!(hand.asks(reply), Heard::Refused(ErrorCode::AlreadyAnswered));
    let choice = serde_json::from_value::<ActionItemSet>(serde_json::json!({"item":"only","question":"Go?","only_options":true,"options":[{"label":"Yes"}]})).unwrap();
    assert_eq!(hand.said(&mut who, choice), Heard::Done);
    assert!(button(&mut hand, here).item.is_none());
}

#[test]
fn a_job_is_named_and_a_repeat_only_updates_the_bell() {
    let mut desk = Desk::new();
    let mut window = desk.window();
    let job: JobId = "job_nightly".parse().unwrap();
    for (ended, calls) in [(JobEnd::Finished, 0), (JobEnd::NeedsUser, 1), (JobEnd::Failed, 0)] {
        desk.does(|cx| activity::ring(cx, Notice { job: Some(job.clone()), ended: Some(ended), ..Notice::new(NoticeKind::Job, "Nightly") }));
        let got = sent(&mut desk, &mut window);
        assert_eq!(got.len(), calls);
        assert!(got.iter().all(|it| it.job.as_ref() == Some(&job)));
        desk.does_as(&window, |cx| assert_eq!(activity::bell(&cx.see()).map(|row| row.ended).collect::<Vec<_>>(), [Some(ended)]));
    }
}

#[test]
fn only_the_window_here_hears_and_only_always_in_front() {
    use deckhand_protocol::message::{ClientMessage, Facts};
    let mut desk = Desk::new();
    let mut window = desk.window();
    let mut browser = desk.browser();
    desk.says(&window, &ClientMessage::Facts(Facts { focused: true, hidden: false, usage_visible: None, light: None, scale: None, fps: None }));
    desk.does(|cx| activity::post(cx, NoticeKind::Waiting, "One", None));
    assert!(sent(&mut desk, &mut window).is_empty());
    let mut settings = NotificationSettings::at_first();
    settings.waiting.as_mut().unwrap().system = NotifyWhen::Always;
    desk.asks(&mut window, SettingSet { setting: Setting::Notifications(settings) });
    assert_eq!(desk.answer(&mut window), Heard::Done);
    let words = ["my password is ", "notpublic"].concat();
    desk.does(|cx| activity::post(cx, NoticeKind::Waiting, &words, None));
    let got = sent(&mut desk, &mut window);
    assert_eq!((got[0].in_front, got[0].shown, got[0].sound), (true, true, NoticeSound::Tink));
    assert!(!got[0].title.as_str().contains("notpublic"));
    assert!(sent(&mut desk, &mut browser).is_empty());
}

#[test]
fn always_notifies_only_for_tabs_out_of_sight() {
    use deckhand_protocol::message::{ClientMessage, Facts};
    let mut hand = Hand::new();
    let behind = hand.talks();
    let front = hand.talks();
    hand.desk.says(&hand.window, &ClientMessage::Facts(Facts { focused: true, hidden: false, usage_visible: None, light: None, scale: None, fps: None }));
    let mut settings = NotificationSettings::at_first();
    settings.waiting.as_mut().unwrap().system = NotifyWhen::Always;
    assert_eq!(hand.asks(SettingSet { setting: Setting::Notifications(settings) }), Heard::Done);
    for it in [&front, &behind] {
        hand.turn(it.agent, true);
        hand.says(it.agent, serde_json::json!([{"fact":"dialog_opened","dialog":"d","question":"Go?","waits_for":"permission"}]));
    }
    let calls = sent(&mut hand.desk, &mut hand.window);
    assert_eq!(calls.len(), 1, "{calls:?}");
    assert_eq!((calls[0].tab, calls[0].in_front, calls[0].shown, calls[0].sound), (behind.tab, true, true, NoticeSound::Tink));
}

#[test]
fn a_blocking_question_is_answered_once_by_its_own_number() {
    use deckhand_protocol::command::{agents::AskUser, desk::AskAnswer};
    let mut hand = Hand::new();
    let it = hand.talks();
    let mut who = hand.of(it.agent, it.session, it.tab);
    let ask = || AskUser { question: Text::new("What next?").unwrap(), options: None, several: None, only_options: None, timeout_ms: None };
    assert_eq!(hand.said(&mut who, ask()), Heard::Pending);
    let call = sent(&mut hand.desk, &mut hand.window).remove(0);
    let response = AskAnswer { ask: call.ask.unwrap(), chosen: None, text: Some(Text::new("A reply").unwrap()) };
    assert_eq!(hand.asks(response.clone()), Heard::Done);
    assert_eq!(hand.desk.answer(&mut who), crate::engine::testing::finished(Heard::Done));
    assert_eq!(hand.said(&mut who, ask()), Heard::Pending);
    assert_eq!(hand.asks(response), Heard::Refused(ErrorCode::AlreadyAnswered));
    assert!(hand.desk.hears(&mut who).is_empty());
}

#[test]
fn only_an_error_exit_rings_except_for_pi() {
    use super::super::notice::rings_on_exit;
    for (exit, wants) in [(Exit::Code(0), false), (Exit::Code(127), false), (Exit::Signal(9), false), (Exit::Code(2), true)] {
        assert!(rings_on_exit("pi", exit));
        for harness in ["claude", "codex", "copilot"] {
            assert_eq!(rings_on_exit(harness, exit), wants);
        }
    }
    let mut hand = Hand::new();
    let it = hand.talks();
    let child = hand.child(it.agent);
    hand.desk.holder(|holder| vec![holder.ends(child, Some(2))]);
    let sent = sent(&mut hand.desk, &mut hand.window);
    assert_eq!((sent[0].kind, sent[0].tab), (NoticeKind::Exited, it.tab));
}

#[test]
fn the_turn_rings_when_it_fails_and_not_when_background_work_ends() {
    use serde_json::json;
    let mut hand = Hand::new();
    let it = hand.talks();
    hand.turn(it.agent, true);
    hand.says(it.agent, json!([{"fact":"task_began","task":"build","kind":"command","title":"Compile"},{"fact":"turn_ended","how":"failed"}]));
    let calls = sent(&mut hand.desk, &mut hand.window);
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].kind, NoticeKind::Error);
    hand.desk.later(Duration::from_secs(11));
    hand.says(it.agent, json!([{"fact":"task_ended","task":"build","exit":{"code":0}}]));
    assert!(sent(&mut hand.desk, &mut hand.window).is_empty());
    hand.desk.does_as(&hand.window, |cx| assert_eq!(activity::bell(&cx.see()).map(|it| it.kind).collect::<Vec<_>>(), [NoticeKind::Error]));
}
