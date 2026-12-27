//! Nothing that the user typed is lost, and nothing that runs is ended, without their yes.

use deckhand_protocol::{
    caller::{AgentRole, Caller},
    command::{
        desk::{ConfirmAccept, DocDecision, Quit, RequestCancel, SettingSet, UnsavedFate, UpdateInstall},
        files::DocState,
    },
    id::{AgentId, DocId, SessionId, TabId},
    message::Final,
    number::Count,
    settings::Setting,
};

use super::*;
use crate::{
    docs::Docs,
    engine::{ends::Ending, testing::on_disk},
    launch::testing as launched,
    model::place::Place,
    sessions,
    workspace::Workspace,
};

const FILE: &str = "/w/a.md";
const SESSION: u64 = 1;
fn leaves(stop_sessions: Option<bool>, unsaved: Option<UnsavedFate>, rev: u32) -> Quit {
    Quit { stop_sessions, unsaved: unsaved.map(|then| decides(then, rev)) }
}
fn decides(then: UnsavedFate, rev: u32) -> Vec<DocDecision> {
    vec![DocDecision { doc: DocId::here(1), rev: rev.into(), then }]
}
/// A tab with a shell, which is called this.
fn runs(desk: &mut Desk, tab: u64, title: &str) {
    desk.does(|cx| sessions::put(cx, TabId::here(tab), SessionId::here(SESSION), title, Some(tab + 100)));
}
fn types(desk: &mut Desk, text: &str, rev: u32) {
    let disk = on_disk(desk.there.0.borrow().files.get(FILE).as_deref());
    desk.does(|cx| {
        cx.model[Workspace].allow(Place::new("/w").unwrap(), true, false);
        cx.model[Docs].put(DocId::here(1), Place::new(FILE).unwrap(), text, rev, disk, TabId::here(1));
    });
}
/// The window has sent all that was typed.
fn answers(desk: &mut Desk, window: &Someone, call: Count) {
    let state = r#"{"doc":"doc_1","path":"/w/a.md","rev":3,"line_end":"lf","readonly":false,"disk":"same","lines":1,"bytes":5}"#;
    desk.answers(window, call, Final::ok::<DocState>(&serde_json::from_str(state).unwrap()));
}
fn asked(desk: &mut Desk, who: &mut Someone, command: impl Into<Command>) -> Vec<Heard> {
    desk.asks(who, command);
    desk.heard(who)
}
fn is_open(desk: &Desk) -> bool {
    desk.core.ending().is_none()
}
/// A tab with a text that isn't saved.
fn typed() -> (Desk, Someone) {
    let mut desk = Desk::new();
    let window = desk.window();
    desk.there.0.borrow().files.put(FILE, "base");
    runs(&mut desk, 1, "a.md");
    types(&mut desk, "typed", 3);
    (desk, window)
}

/// What runs goes on in the session holder, whether there is a link to it now or not.
#[test]
fn a_quit_ends_nothing_and_asks_nothing() {
    for is_linked in [true, false] {
        let mut desk = Desk::new();
        let mut window = desk.window();
        if is_linked {
            desk.attaches();
        }
        runs(&mut desk, 1, "npm");
        assert_eq!(asked(&mut desk, &mut window, leaves(None, None, 0)), [Done]);
        assert_eq!(desk.core.ending(), Some(Ending::Quit));
    }
}

/// Unless the user has chosen that it ends. Five are named, and one alone is enough for a question.
#[test]
fn what_would_end_is_said_first() {
    for (by_setting, count, words) in [
        (true, 1, "1 program ends: t1."),
        (false, 1, "1 program ends: t1."),
        (false, 2, "2 programs end: t1 and t2."),
        (false, 5, "5 programs end: t1, t2, t3, t4 and t5."),
        (true, 7, "7 programs end: t1, t2, t3, t4, t5, and 2 more."),
    ] {
        let mut desk = Desk::new();
        let mut window = desk.window();
        if by_setting {
            assert_eq!(asked(&mut desk, &mut window, SettingSet { setting: Setting::KeepSessions(false) }), [Done]);
        }
        (1..=count).for_each(|tab| runs(&mut desk, tab, &format!("t{tab}")));
        let said = asked(&mut desk, &mut window, leaves(if by_setting { None } else { Some(true) }, None, 0));
        let [Asks(ask, says, Some(token))] = &said[..] else { panic!("{said:?}") };
        assert!(says.ends_with(words) && is_open(&desk), "{says}");
        assert_eq!(asked(&mut desk, &mut window, ConfirmAccept { ask: *ask, token: token.clone() }), [Done, Finished(Box::new(Done))]);
        assert_eq!(desk.core.ending(), Some(if by_setting { Ending::Quit } else { Ending::StopAll }));
    }
    // With nothing that runs there is nothing to say.
    let mut desk = Desk::new();
    let mut window = desk.window();
    assert_eq!(asked(&mut desk, &mut window, leaves(Some(true), None, 0)), [Done]);
}

/// An agent needs no tab to be at work.
#[test]
fn an_agent_without_a_tab_ends_too() {
    let mut desk = Desk::new();
    let mut window = desk.window();
    desk.attaches();
    desk.may(7, deckhand_protocol::policy::Level::Free, None);
    desk.does(|cx| {
        launch::users_environment(cx, [("HOME".to_string(), "/home/ada".to_string())].into());
        launched::launch(cx, "child.agent-3", launch::LaunchPlan { speaks: None, ..launched::plan(launch::Speaker::Script) }).unwrap();
        launched::launch(cx, "child.agent-7", launched::plan(launch::Speaker::Agent(AgentId::here(7)))).unwrap();
    });
    let said = asked(&mut desk, &mut window, leaves(Some(true), None, 0));
    assert!(matches!(&said[..], [Asks(_, says, _)] if says.ends_with("1 program ends: agt_7.")), "{said:?}");
}

/// The yes was to those very programs. Fewer are fine.
#[test]
fn a_program_that_came_since_isnt_ended() {
    for comes in [true, false] {
        let mut desk = Desk::new();
        let mut window = desk.window();
        [1, 2].iter().for_each(|tab| runs(&mut desk, *tab, "npm"));
        let said = asked(&mut desk, &mut window, leaves(Some(true), None, 0));
        let [Asks(ask, _, Some(token))] = &said[..] else { panic!("{said:?}") };
        if comes {
            runs(&mut desk, 3, "make");
        } else {
            desk.does(|cx| crate::terminal::exited(cx, deckhand_holder_wire::ChildKey::new(102).unwrap(), deckhand_protocol::activity::Exit::Code(0)));
        }
        let said = asked(&mut desk, &mut window, ConfirmAccept { ask: *ask, token: token.clone() });
        assert_eq!((said.contains(&Finished(Box::new(Done))), is_open(&desk)), (!comes, comes), "{said:?}");
    }
}

/// The window sends what it has first. Then each text is decided about, by what it says now.
#[test]
fn no_text_goes_unasked() {
    let cases = [
        (None, 3, Refused(ErrorCode::UnsavedChanges), "base"),
        (Some(UnsavedFate::Save), 2, Refused(ErrorCode::UnsavedChanges), "base"),
        (Some(UnsavedFate::Discard), 2, Refused(ErrorCode::UnsavedChanges), "base"),
        (Some(UnsavedFate::Discard), 3, Done, "base"),
        (Some(UnsavedFate::Save), 3, Done, "typed"),
    ];
    for stops in [None, Some(false)] {
        for (then, rev, says, file) in cases.clone() {
            let (mut desk, mut window) = typed();
            let said = asked(&mut desk, &mut window, leaves(stops, then, rev));
            let [Called(call), Pending] = said[..] else { panic!("{said:?}") };
            assert!(is_open(&desk), "nobody knows yet what was typed last");
            answers(&mut desk, &window, call);
            if desk.is_at_work("Save") {
                assert!(is_open(&desk));
                desk.works("Save");
            }
            let is_done = says == Done;
            assert_eq!(desk.answer(&mut window), Finished(Box::new(says)), "{then:?} {rev}");
            assert_eq!((is_open(&desk), desk.there.0.borrow().files.get(FILE).unwrap()), (!is_done, file.as_bytes().to_vec()));
        }
    }
}

#[test]
fn what_is_typed_or_goes_wrong_while_it_saves_keeps_deckhand_open() {
    let types_more: fn(&mut Desk) = |desk| types(desk, "typed more", 4);
    let full: fn(&mut Desk) = |desk| desk.there.0.borrow().files.put_anew(FILE, "somebody else's");
    for (meanwhile, why) in [(types_more, ErrorCode::UnsavedChanges), (full, ErrorCode::Conflict)] {
        let (mut desk, mut window) = typed();
        let said = asked(&mut desk, &mut window, leaves(None, Some(UnsavedFate::Save), 3));
        let Called(call) = said[0] else { panic!("{said:?}") };
        answers(&mut desk, &window, call);
        meanwhile(&mut desk);
        desk.works("Save");
        assert_eq!((desk.answer(&mut window), is_open(&desk)), (Finished(Box::new(Refused(why))), true));
    }
}

/// A window that doesn't answer isn't one in which nothing was typed. The next time that is what the user is asked, and nobody waits again.
#[test]
fn a_window_that_doesnt_answer_is_asked_about() {
    for speaks_again in [false, true] {
        let mut desk = Desk::new();
        let mut window = desk.window();
        desk.watch(&mut window, &[ViewName::Confirmations]);
        runs(&mut desk, 1, "a.md");
        types(&mut desk, "typed", 3);
        let quit = || leaves(None, Some(UnsavedFate::Discard), 3);
        let said = asked(&mut desk, &mut window, quit());
        let Called(call) = said[0] else { panic!("{said:?}") };
        desk.later(Duration::from_millis(1900));
        assert_eq!(desk.heard(&mut window), []);
        desk.later(Duration::from_millis(100));
        assert_eq!((desk.answer(&mut window), is_open(&desk)), (Finished(Box::new(Refused(ErrorCode::Timeout))), true));
        if speaks_again {
            answers(&mut desk, &window, call);
            let said = asked(&mut desk, &mut window, quit());
            assert!(matches!(said[..], [Called(_), Pending]), "{said:?}");
            continue;
        }
        let said = asked(&mut desk, &mut window, quit());
        let [Asks(ask, words, Some(token))] = &said[..] else { panic!("{said:?}") };
        assert!(words.contains("nobody knows whether something in it isn't saved"), "{words}");
        assert_eq!(asked(&mut desk, &mut window, ConfirmAccept { ask: *ask, token: token.clone() }), [Done, Finished(Box::new(Done))]);
        assert!(!is_open(&desk));
    }
}

/// Nor is no window at all. And whoever isn't the user has them asked, whatever would be lost.
#[test]
fn without_a_window_nobody_knows_what_is_unsaved() {
    let mut desk = Desk::new();
    let mut browser = desk.browser();
    desk.watch(&mut browser, &[ViewName::Confirmations]);
    let said = asked(&mut desk, &mut browser, leaves(None, None, 0));
    let [Asks(_, words, _)] = &said[..] else { panic!("{said:?}") };
    assert!(words.contains("No window is there"), "{words}");
    // (the window is there now, so nobody asks that any more)
    let _window = desk.window();
    assert_eq!(asked(&mut desk, &mut browser, leaves(None, None, 0)), [Done]);
}
#[test]
fn an_agent_never_quits_unasked() {
    let mut desk = Desk::new();
    let mut window = desk.window();
    desk.watch(&mut window, &[ViewName::Confirmations]);
    let mut agent = desk.agent(1, deckhand_protocol::policy::Level::Free);
    let _: Caller = Caller::Agent { agent: AgentId::here(1), role: AgentRole::TabAgent };
    let said = asked(&mut desk, &mut agent, leaves(None, None, 0));
    assert!(is_open(&desk) && !said.contains(&Done), "{said:?}");
}

// ---- before an update takes the app's place

/// The same texts first. What runs goes on, so nobody is asked about that.
#[test]
fn an_update_loses_no_text() {
    for then in [None, Some(UnsavedFate::Save), Some(UnsavedFate::Discard)] {
        let mut mac = Mac::with_update();
        mac.disk().put(FILE, "base");
        runs(&mut mac.desk, 1, "a.md");
        types(&mut mac.desk, "typed", 3);
        let said = mac.says(UpdateInstall { unsaved: then.map(|then| decides(then, 3)) });
        let [Called(call), Pending] = said[..] else { panic!("{said:?}") };
        answers(&mut mac.desk, &mac.window, call);
        assert!(!mac.desk.is_at_work("Exchanges") || then == Some(UnsavedFate::Discard));
        if then == Some(UnsavedFate::Save) {
            mac.desk.works("Save");
        }
        assert_eq!(mac.desk.is_at_work("Exchanges"), then.is_some());
        if then.is_none() {
            assert_eq!(mac.desk.answer(&mut mac.window), Finished(Box::new(Refused(ErrorCode::UnsavedChanges))));
        } else {
            mac.checks_again(None);
            mac.desk.works("Exchanges");
            mac.later(0);
            assert!(mac.is_told_to_close());
            mac.another_window(101);
            mac.is_known(APP, Some(NEW), [true, true]);
            mac.tidies();
            assert!(!mac.desk.core.has_unsaved(), "handover blocked after {then:?}");
            let expected = if then == Some(UnsavedFate::Save) { "typed" } else { "base" };
            assert_eq!(mac.disk().get(FILE).unwrap(), expected.as_bytes());
        }
    }
}

/// The yes was for this window and this update.
#[test]
fn an_update_is_installed_only_for_the_window_that_was_asked() {
    let mut mac = Mac::with_update();
    runs(&mut mac.desk, 1, "a.md");
    types(&mut mac.desk, "typed", 3);
    let said = mac.says(UpdateInstall { unsaved: Some(decides(UnsavedFate::Save, 3)) });
    let Called(call) = said[0] else { panic!("{said:?}") };
    answers(&mut mac.desk, &mac.window, call);
    mac.another_window(101);
    mac.is_known(APP, Some(OLD), [true, true]);
    mac.desk.works("Save");
    assert!(!mac.desk.is_at_work("Exchanges"));
    assert_eq!(mac.state(), UpdateState::Ready);
    // Nor without a window.
    let mut mac = Mac::with_update();
    let mut browser = mac.desk.browser();
    assert_ne!(asked(&mut mac.desk, &mut browser, UpdateInstall { unsaved: None }), [Done], "only at this machine");
    assert!(!mac.desk.is_at_work("Exchanges"));
}

#[test]
fn a_queued_install_needs_the_same_consent() {
    for cancel in [true, false] {
        let mut mac = Mac::with_update();
        runs(&mut mac.desk, 1, "a.md");
        types(&mut mac.desk, "typed", 3);
        let places = crate::limits::workers(crate::engine::io::Pool::Programs).0;
        mac.desk.does(|cx| (0..places).for_each(|n| crate::probe::begin(cx, &format!("busy{n}"), "").unwrap()));
        let request = mac.desk.asks(&mut mac.window, UpdateInstall { unsaved: Some(decides(UnsavedFate::Discard, 3)) });
        let [Called(call), Pending] = mac.desk.heard(&mut mac.window)[..] else { panic!() };
        answers(&mut mac.desk, &mac.window, call);
        assert_eq!(mac.state(), UpdateState::Installing);
        assert!(!mac.desk.is_at_work("Exchanges"));
        if cancel {
            mac.says(RequestCancel { request });
        } else {
            types(&mut mac.desk, "more", 4);
        }
        mac.desk.works("busy0");
        assert!(!mac.desk.is_at_work("Exchanges"), "cancel={cancel}");
        assert_eq!(mac.state(), UpdateState::Ready);
        assert!(mac.desk.core.has_unsaved());
        assert!(!mac.is_told_to_close());
    }
}

#[test]
fn typing_during_an_exchange_keeps_the_window_open() {
    let mut mac = Mac::with_update();
    runs(&mut mac.desk, 1, "a.md");
    types(&mut mac.desk, "typed", 3);
    let said = mac.says(UpdateInstall { unsaved: Some(decides(UnsavedFate::Discard, 3)) });
    let Called(call) = said[0] else { panic!() };
    answers(&mut mac.desk, &mac.window, call);
    mac.checks_again(None);
    types(&mut mac.desk, "more", 4);
    mac.desk.works("Exchanges");
    mac.later(0);
    assert!(mac.desk.core.has_unsaved());
    assert!(!mac.is_told_to_close());
}
