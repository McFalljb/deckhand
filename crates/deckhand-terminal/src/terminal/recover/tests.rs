//! Contract proofs for `holder.replace`, `holder.recover`, `holder.restart`, authority, refusal-preserves-state, and auto-recovery backoff.

use std::time::Duration;

use deckhand_holder_wire::Moment;
use deckhand_protocol::{
    command::{
        Command, CommandArgs,
        desk::{HolderRecover, HolderReplace, HolderRestart},
    },
    error::{ErrorCode, Refusal},
    message::{CoreMessage, Finally, Finished, ResultMessage, Said},
    plugin::PluginCapability,
    view::HolderState,
};

use super::*;
use crate::{
    engine::testing::{Desk, Someone, holder::Asked},
    terminal::{holder_action, holder_from_another_build, holder_recover_failed, holder_status},
};

fn ask<C: CommandArgs + Into<Command>>(desk: &mut Desk, who: &mut Someone, command: C) -> Result<C::Reply, Refusal> {
    desk.hears(who);
    desk.asks(who, command);
    let said = desk.hears(who);
    let mut answers = said.iter().filter_map(|msg| match msg {
        CoreMessage::Result(ResultMessage { result: Said::Final(Finally { answer }), .. }) | CoreMessage::Finished(Finished { answer, .. }) => Some(answer.clone()),
        _ => None,
    });
    let (Some(answer), None) = (answers.next(), answers.next()) else { panic!("expected 1 answer: {said:?}") };
    answer.read::<C>()
}

#[test]
fn holder_commands_enforce_user_here_authority() {
    let mut desk = Desk::new();
    desk.attaches();
    let mut plugin = desk.plugin("plug", PluginCapability::ALL);
    let mut browser = desk.browser();

    for cmd in [Command::from(HolderRestart {}), Command::from(HolderRecover { stop: None }), Command::from(HolderReplace { stop: true })] {
        for caller in [&mut plugin, &mut browser] {
            desk.hears(caller);
            desk.asks(caller, cmd.clone());
            let said = desk.hears(caller);
            let refused = said.iter().find_map(|msg| match msg {
                CoreMessage::Result(ResultMessage { result: Said::Final(Finally { answer }), .. }) => answer.clone().read::<HolderRestart>().err(),
                _ => None,
            });
            let err = refused.expect("non-local caller must be refused");
            assert!(matches!(err.code(), ErrorCode::UserOnly | ErrorCode::NotPermitted | ErrorCode::OutOfReach), "{cmd:?}: {err:?}");
        }
    }
    assert_eq!(holder_status(desk.model()), (HolderState::Connected, None));
}

#[test]
fn holder_restart_sends_goodbye_end_all_and_recovers_cleanly() {
    let mut desk = Desk::new();
    let mut window = desk.window();

    // Refused while not connected (preserves Connecting state).
    assert_eq!(ask(&mut desk, &mut window, HolderRestart {}).unwrap_err().code(), ErrorCode::NotNow);
    assert_eq!(holder_status(desk.model()), (HolderState::Connecting, None));

    // Attach, then restart.
    desk.attaches();
    assert_eq!(holder_status(desk.model()), (HolderState::Connected, None));
    ask(&mut desk, &mut window, HolderRestart {}).unwrap();
    assert_eq!(holder_action(desk.model()), HolderAction::Restarting);

    // Verify `ToHolder::Goodbye(Leave::EndAll)` reached the holder wire!
    let expected = Asked::Other("Goodbye(EndAll)".into());
    let holder = desk.there.0.borrow();
    let sent_end_all = holder.holder.asked.contains(&expected) || holder.holder.on_its_way().contains(&expected);
    drop(holder);
    assert!(sent_end_all, "HolderRestart must send ToHolder::Goodbye(Leave::EndAll)");

    // Second restart while already restarting is refused with Busy.
    assert_eq!(ask(&mut desk, &mut window, HolderRestart {}).unwrap_err().code(), ErrorCode::Busy);
    assert_eq!(holder_action(desk.model()), HolderAction::Restarting);

    // Intentional disconnect moves to Connecting (NOT Lost), then new attach restores Connected.
    desk.holder_dies();
    assert_eq!(holder_status(desk.model()), (HolderState::Connecting, None));
    assert_eq!(ask(&mut desk, &mut window, HolderRecover { stop: None }).unwrap_err().code(), ErrorCode::NotNow);

    desk.attaches();
    assert_eq!(holder_status(desk.model()), (HolderState::Connected, None));
    assert_eq!(holder_action(desk.model()), HolderAction::None);
}

#[test]
fn holder_recover_handles_loss_failed_retry_stop_escalation_and_reattach() {
    let mut desk = Desk::new();
    let mut window = desk.window();

    // Refused before any holder was ever attached.
    assert_eq!(ask(&mut desk, &mut window, HolderRecover { stop: None }).unwrap_err().code(), ErrorCode::NotNow);

    // Refused while connected.
    desk.attaches();
    assert_eq!(ask(&mut desk, &mut window, HolderRecover { stop: None }).unwrap_err().code(), ErrorCode::NotNow);
    assert_eq!(holder_status(desk.model()), (HolderState::Connected, None));

    // Unexpected holder loss -> Lost state.
    desk.holder_dies();
    assert_eq!(holder_status(desk.model()), (HolderState::Lost, Some(0)));

    // Non-stop recover starts recovery; duplicate non-stop recover while recovering is Busy.
    ask(&mut desk, &mut window, HolderRecover { stop: Some(false) }).unwrap();
    assert_eq!(holder_action(desk.model()), HolderAction::Recovering { pid: 2, stop: false });
    assert_eq!(ask(&mut desk, &mut window, HolderRecover { stop: None }).unwrap_err().code(), ErrorCode::Busy);

    // If recovery fails, recover_failed clears in-flight flag; user can escalate to stop: true.
    desk.does(holder_recover_failed);
    assert_eq!(holder_action(desk.model()), HolderAction::None);
    ask(&mut desk, &mut window, HolderRecover { stop: Some(true) }).unwrap();
    assert_eq!(holder_action(desk.model()), HolderAction::Recovering { pid: 2, stop: true });

    // Reattaching clears Lost -> Connected.
    desk.attaches();
    assert_eq!(holder_status(desk.model()), (HolderState::Connected, None));
    assert_eq!(holder_action(desk.model()), HolderAction::None);
}

#[test]
fn holder_replace_handles_foreign_build_stop_and_continue_without_and_refuses_otherwise() {
    let mut desk = Desk::new();
    let mut window = desk.window();

    // Refused when no foreign holder is waiting (both when Connecting and when Connected).
    assert_eq!(ask(&mut desk, &mut window, HolderReplace { stop: true }).unwrap_err().code(), ErrorCode::NotNow);
    desk.attaches();
    assert_eq!(ask(&mut desk, &mut window, HolderReplace { stop: false }).unwrap_err().code(), ErrorCode::NotNow);
    assert_eq!(holder_status(desk.model()), (HolderState::Connected, None), "refusal leaves connected holder alone");

    // Foreign-build holder reported -> status shows FromAnotherBuild with session count; holder.recover is refused.
    let mut desk = Desk::new();
    let mut window = desk.window();
    desk.does(|cx| holder_from_another_build(cx, 4242, 3));
    assert_eq!(holder_status(desk.model()), (HolderState::FromAnotherBuild, Some(3)));
    assert_eq!(ask(&mut desk, &mut window, HolderRecover { stop: None }).unwrap_err().code(), ErrorCode::NotNow);

    // Answer stop: false -> continues without replacing; a second holder.replace is refused.
    ask(&mut desk, &mut window, HolderReplace { stop: false }).unwrap();
    assert_eq!(holder_action(desk.model()), HolderAction::ContinueWithout);
    assert_eq!(ask(&mut desk, &mut window, HolderReplace { stop: true }).unwrap_err().code(), ErrorCode::NotNow);

    // Answer stop: true on another foreign holder -> enters Replacing { pid } until new holder attaches.
    let mut desk = Desk::new();
    let mut window = desk.window();
    desk.does(|cx| holder_from_another_build(cx, 9001, 5));
    ask(&mut desk, &mut window, HolderReplace { stop: true }).unwrap();
    assert_eq!(holder_action(desk.model()), HolderAction::Replacing { pid: 9001 });
    assert_eq!(ask(&mut desk, &mut window, HolderReplace { stop: true }).unwrap_err().code(), ErrorCode::Busy);
    desk.attaches();
    assert_eq!(holder_status(desk.model()), (HolderState::Connected, None));
    assert_eq!(holder_action(desk.model()), HolderAction::None);
}

#[test]
fn regression_holder_controls_require_consumer_dispatch_real_actions_and_never_strand_retries() {
    use crate::engine::io::{Event, FromHolder, HolderControl};

    // Without a runtime consumer, holder.recover and holder.replace refuse NotNow and preserve state (never fake Ok!).
    let mut desk = Desk::new();
    desk.there.0.borrow_mut().no_holder_control = true;
    let mut window = desk.window();
    desk.attaches();
    desk.holder_dies();
    assert_eq!(ask(&mut desk, &mut window, HolderRecover { stop: Some(false) }).unwrap_err().code(), ErrorCode::NotNow);
    assert_eq!(holder_action(desk.model()), HolderAction::None);

    let mut desk = Desk::new();
    desk.there.0.borrow_mut().no_holder_control = true;
    let mut window = desk.window();
    desk.turn(Event::Holder(FromHolder::FromAnotherBuild { pid: 7777, sessions: 4 }));
    assert_eq!(holder_status(desk.model()), (HolderState::FromAnotherBuild, Some(4)));
    assert_eq!(ask(&mut desk, &mut window, HolderReplace { stop: true }).unwrap_err().code(), ErrorCode::NotNow);
    assert_eq!(holder_status(desk.model()), (HolderState::FromAnotherBuild, Some(4)));

    // With a runtime consumer: FromHolder events and HolderControl dispatches work end-to-end,
    // and RecoverFailed restores FromAnotherBuild / clears recovering so retries are never stranded at Busy!
    let mut desk = Desk::new();
    let mut window = desk.window();
    desk.attaches();
    desk.holder_dies();
    ask(&mut desk, &mut window, HolderRecover { stop: Some(false) }).unwrap();
    assert_eq!(desk.there.0.borrow().holder_controls, vec![HolderControl::Recover { pid: 2, stop: false }]);
    // Escalating non-stop -> stop: true dispatches Recover { stop: true }, and a second stop: true is Busy.
    ask(&mut desk, &mut window, HolderRecover { stop: Some(true) }).unwrap();
    assert_eq!(desk.there.0.borrow().holder_controls, vec![HolderControl::Recover { pid: 2, stop: false }, HolderControl::Recover { pid: 2, stop: true }]);
    assert_eq!(ask(&mut desk, &mut window, HolderRecover { stop: Some(true) }).unwrap_err().code(), ErrorCode::Busy);
    // RecoverFailed via real engine FromHolder event clears recovering so a retry succeeds!
    desk.turn(Event::Holder(FromHolder::RecoverFailed));
    assert_eq!(holder_action(desk.model()), HolderAction::None);
    ask(&mut desk, &mut window, HolderRecover { stop: Some(false) }).unwrap();

    // Foreign holder replacement failure restores FromAnotherBuild (with session count!) so user can retry or choose stop: false.
    let mut desk = Desk::new();
    let mut window = desk.window();
    desk.turn(Event::Holder(FromHolder::FromAnotherBuild { pid: 8080, sessions: 6 }));
    ask(&mut desk, &mut window, HolderReplace { stop: true }).unwrap();
    assert_eq!(desk.there.0.borrow().holder_controls, vec![HolderControl::Replace { pid: 8080, stop: true }]);
    assert_eq!(ask(&mut desk, &mut window, HolderReplace { stop: true }).unwrap_err().code(), ErrorCode::Busy);
    desk.turn(Event::Holder(FromHolder::RecoverFailed));
    assert_eq!(holder_status(desk.model()), (HolderState::FromAnotherBuild, Some(6)));
    ask(&mut desk, &mut window, HolderReplace { stop: false }).unwrap();
    assert_eq!(desk.there.0.borrow().holder_controls, vec![HolderControl::Replace { pid: 8080, stop: true }, HolderControl::Replace { pid: 8080, stop: false }]);
    assert_eq!(holder_action(desk.model()), HolderAction::ContinueWithout);
}

#[test]
fn auto_recovery_schedule_requires_proven_death_backs_off_and_resets_after_steady_run() {
    let mut sched = AutoSchedule::default();
    let t0 = Moment(1_000_000_000);

    // Never triggers when holder is merely unreachable (not proven dead).
    assert!(!sched.due(t0, false));
    assert_eq!(sched.attempts(), 0);

    // Attempt 1 immediate -> next at +5s.
    assert!(sched.due(t0, true));
    assert_eq!(sched.attempts(), 1);
    assert!(!sched.due(t0.after(Duration::from_secs(4)), true));

    // Attempt 2 at +5s -> next at +30s.
    let t1 = t0.after(Duration::from_secs(5));
    assert!(sched.due(t1, true));
    assert!(!sched.due(t1.after(Duration::from_secs(29)), true));

    // Attempt 3 at +35s -> next at +120s.
    let t2 = t1.after(Duration::from_secs(30));
    assert!(sched.due(t2, true));
    assert!(!sched.due(t2.after(Duration::from_secs(119)), true));

    // Attempt 4 at +155s -> next at +600s (cap).
    let t3 = t2.after(Duration::from_secs(120));
    assert!(sched.due(t3, true));
    assert_eq!(sched.next_at(), Some(t3.after(Duration::from_secs(600))));
    assert!(!sched.due(t3.after(Duration::from_secs(599)), true));

    // Attempt 5 stays capped at +600s.
    let t4 = t3.after(Duration::from_secs(600));
    assert!(sched.due(t4, true));
    assert_eq!(sched.next_at(), Some(t4.after(Duration::from_secs(600))));

    // After recovering and staying steady for 10 minutes (600s), backoff resets to 5s!
    sched.recovered(t4);
    let t5 = t4.after(AUTO_STEADY);
    assert!(sched.due(t5, true));
    assert_eq!(sched.attempts(), 1);
    assert_eq!(sched.next_at(), Some(t5.after(Duration::from_secs(5))));
}

#[test]
fn regression_lost_holder_reports_running_session_count() {
    use crate::terminal::viewers::tests::{SIZE, Stage};

    let mut stage = Stage::new();
    stage.starts(2, SIZE);
    stage.starts(3, SIZE);
    let child3 = stage.key(3);
    stage.desk.holder(|holder| vec![holder.ends(child3, Some(0))]);

    stage.desk.holder_dies();
    assert_eq!(holder_status(stage.desk.model()), (HolderState::Lost, Some(2)), "Lost must publish exact running child count (excluding exited children)");
}
