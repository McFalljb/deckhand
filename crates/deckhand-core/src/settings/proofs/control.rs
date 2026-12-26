//! The control token, as the window, a shell and whoever comes with one have it.

use std::{process::Command as Shell, time::Duration};

use deckhand_protocol::{
    caller::Caller,
    command::{
        Command,
        desk::{PolicySet, RequestCancel, TokenCopyControl},
    },
    hello::{Client as Kind, ProgramHello},
    id::RequestId,
    message::{Call, CallWhat, ClientMessage, CoreMessage, EventsSubscribe},
    number::Count,
    policy::{Act, Decision, PolicyChange, PolicyScript},
    text::Secret,
    which::{Place, Yes},
};

use super::*;
use crate::{
    engine::{
        ends::Ending,
        io::Peer,
        testing::{Seen, a_machine, done, finished, for_agent, program},
        tokens::{self, Good, Token},
    },
    limits::{CALL_WAIT, CONTROL_TOKENS_MAX},
    settings::control::exports,
};

/// What the window is to copy, and the token in it.
struct Asked {
    request: RequestId,
    call: Count,
    text: String,
    token: Secret,
}
/// The user wants one.
fn asks(desk: &mut Desk, window: &mut Someone) -> Asked {
    let request = desk.asks(window, TokenCopyControl {});
    let said = desk.hears(window);
    let calls: Vec<_> = said.iter().filter_map(|it| if let CoreMessage::Call(call) = it { Some(call) } else { None }).collect();
    let [Call { call, what: CallWhat::CopySecret(copy) }] = calls[..] else { panic!("{said:?}") };
    assert_eq!(copy.clear_ms, 60_000.into());
    let text = copy.secret.reveal().to_string();
    let (_, token) = text.rsplit_once("DECKHAND_TOKEN='").unwrap();
    let token = Secret::new(token.trim_end_matches("'\n"));
    Asked { request, call: *call, text, token }
}
fn copies(desk: &mut Desk, window: &mut Someone) -> Secret {
    let Asked { call, token, .. } = asks(desk, window);
    desk.answers(window, call, done());
    assert!(desk.hears(window).iter().any(|it| matches!(it, CoreMessage::Toast(_))));
    token
}
/// Somebody whom Deckhand didn't start comes with this one.
fn comes(desk: &mut Desk, token: &Secret) -> Result<Caller, ErrorCode> {
    let who = desk.opens(Peer::Program { line: vec![program(300)], ours: None }, Kind::Program(ProgramHello { token: token.clone() }));
    who.map(|it| it.welcome.caller).map_err(|why| why.code())
}
fn good(desk: &Desk) -> usize {
    tokens::copies(desk.model())
}

#[test]
fn a_control_token_goes_to_the_window_that_asked_and_nowhere_else() {
    let mut desk = Desk::new();
    let mut window = desk.window();
    let mut others = [desk.browser(), desk.agent(1, PolicyLevel::Free), desk.program(for_script())];
    for client in others.iter().chain([&window]) {
        desk.says(client, &ClientMessage::EventsSubscribe(EventsSubscribe { only: None, session: None, project: None, harness: None, since: None }));
    }
    desk.there.0.borrow_mut().seen = Some(Seen::default());
    let Asked { call, text, token, .. } = asks(&mut desk, &mut window);
    assert!(text.starts_with("export DECKHAND_SOCKET='/") && text.ends_with("'\n"), "{text}");
    assert_eq!((token.reveal().len(), comes(&mut desk, &token)), (64, Err(ErrorCode::UnknownToken)), "not before the window has it");

    desk.answers(&window, call, done());
    let said = desk.hears(&mut window);
    let toast = said.iter().find_map(|it| if let CoreMessage::Toast(it) = it { Some(it.text.as_str()) } else { None }).unwrap();
    assert!(toast.contains("within a minute") && toast.contains("until you quit or update Deckhand"), "{toast}");
    assert!(said.into_iter().filter(|it| matches!(it, CoreMessage::Finished(_))).map(Heard::of).eq([finished(Did)]));
    assert_eq!(comes(&mut desk, &token), Ok(Caller::Script {}));

    // It comes back and is told anew what it missed, and so does the next core.
    desk.leaves(&window);
    window.serial = Count::default();
    desk.comes_back(&mut window);
    desk.restart(Ends::Killed);
    desk.comes_back(&mut window);
    desk.hears(&mut window);
    others.iter_mut().for_each(|other| drop(desk.hears(other)));
    let world = desk.there.0.borrow();
    let all = String::from_utf8_lossy(&world.seen.as_ref().unwrap().all).into_owned();
    assert_eq!(all.matches(token.reveal()).count(), 1, "of all that left the core, only the call has it");
    let call = all.lines().find(|line| line.contains(token.reveal())).unwrap();
    assert!(call.contains("copy_secret"), "{call}");
    let kept = format!("{:?} {:?} {:?} {:?}", world.store, world.notes, world.happened, world.trail);
    assert!(!kept.contains(token.reveal()) && !kept.contains(&tokens::hash(&token).to_string()), "nor is it stored, or its hash");
    assert!(world.happened.iter().any(|line| line.contains("token.copy_control")), "that one was copied is told");
}

#[test]
fn a_token_that_the_window_didnt_get_was_never_good() {
    type Goes = fn(&mut Desk, &mut Someone, (RequestId, Count));
    let ends: [(&str, Goes); 7] = [
        ("it says no", |desk, window, (_, call)| desk.answers(window, call, Refusal::new(ErrorCode::NoAccess, "No clipboard."))),
        ("it goes away", |desk, window, _| desk.leaves(window)),
        ("it closes", |desk, window, _| desk.hangs_up(window)),
        ("it takes too long, and has it then", |desk, window, (_, call)| {
            desk.later(CALL_WAIT + Duration::from_secs(1));
            desk.answers(window, call, done());
        }),
        ("the user gives it up", |desk, window, (request, call)| {
            desk.asks(window, RequestCancel { request });
            desk.answers(window, call, done());
        }),
        ("the disk is full", |desk, window, (_, call)| {
            desk.there.0.borrow_mut().trouble = Some(Refusal::new(ErrorCode::DiskFull, "The disk is full."));
            desk.answers(window, call, done());
            desk.there.0.borrow_mut().trouble = None;
        }),
        ("the core ends", |desk, _, _| desk.restart(Ends::Killed)),
    ];
    for (what, goes) in ends {
        let mut desk = Desk::new();
        let mut window = desk.window();
        let Asked { request, call, token, .. } = asks(&mut desk, &mut window);
        goes(&mut desk, &mut window, (request, call));
        assert_eq!((comes(&mut desk, &token), good(&desk)), (Err(ErrorCode::UnknownToken), 0), "{what}");
        if !desk.there.0.borrow().dropped.contains(&window.link) {
            let said = desk.hears(&mut window);
            assert!(!said.iter().any(|it| matches!(it, CoreMessage::Toast(_))), "{what}: {said:?}");
        }
    }
}

/// Also not for one with every right that there is, nor for the user somewhere else.
#[test]
fn only_the_user_at_this_machines_window_gets_a_control_token() {
    let mut desk = Desk::new();
    let mut window = desk.window();
    let others = [desk.browser(), desk.pairs(a_machine()).unwrap(), desk.agent(1, PolicyLevel::Free), desk.program(for_script()), desk.plugin("clock", &[])];
    for mut other in others {
        desk.asks(&mut other, TokenCopyControl {});
        let said = desk.answer(&mut other);
        assert!(matches!(said, Refused(_)), "{:?}: {said:?}", other.welcome.caller);
        assert!(!desk.hears(&mut window).iter().any(|it| matches!(it, CoreMessage::Call(_))), "{:?}", other.welcome.caller);
    }
}

/// As v1's did, for that was in memory only: however its core ends, and also if nothing can be stored then. Those of the programs that
/// run on stay.
#[test]
fn a_control_token_ends_with_its_core() {
    let ends = [None, Some(Ending::Quit), Some(Ending::StopAll), Some(Ending::Signal), Some(Ending::Rest), Some(Ending::Successor)];
    let mut good = vec![];
    for (how, is_full) in ends.into_iter().flat_map(|how| [(how, false), (how, true)]) {
        let mut desk = Desk::new();
        let mut window = desk.window();
        let copied = copies(&mut desk, &mut window);
        desk.there.0.borrow_mut().runs.insert(program(300));
        let mut own = None;
        desk.does(|cx| own = Some(tokens::give(cx, Token { good: Good::While(vec![program(300)]), ..for_agent(1) })));
        desk.there.0.borrow_mut().trouble = is_full.then(|| Refusal::new(ErrorCode::DiskFull, "The disk is full."));
        if let Some(how) = how {
            desk.core.end(how);
        }
        desk.there.0.borrow_mut().trouble = None;
        desk.restart(Ends::Killed);
        good.extend(comes(&mut desk, &copied).is_ok().then_some((how, is_full)));
        assert!(comes(&mut desk, &own.unwrap()).is_ok(), "{how:?}");
    }
    assert_eq!(good, [], "the next core knows it (after which end, and whether the disk was full)");
}

/// The window that took the other's place didn't ask, and is told nothing.
#[test]
fn a_window_that_takes_anothers_place_gets_no_control_token() {
    let mut desk = Desk::new();
    let mut window = desk.window();
    let Asked { call, token, .. } = asks(&mut desk, &mut window);
    let mut newer = desk.window_of(program(999)).unwrap();
    [&window, &newer].into_iter().for_each(|it| desk.answers(it, call, done()));
    assert_eq!((comes(&mut desk, &token), good(&desk)), (Err(ErrorCode::UnknownToken), 0));
    let said = desk.hears(&mut newer);
    assert!(!said.iter().any(|it| matches!(it, CoreMessage::Call(Call { what: CallWhat::CopySecret(_), .. }) | CoreMessage::Toast(_))), "{said:?}");
}

/// Whoever is in by one may what scripts may at that moment, and only as long as it is good.
#[test]
fn whoever_comes_with_a_control_token_follows_the_policy_and_goes_with_it() {
    type Takes = fn(&mut Cx<'_>, &Secret);
    let ends: [Takes; 2] = [|cx, token| tokens::take_back(cx, &tokens::hash(token)), |cx, _| tokens::revoke(cx, |of| *of == Caller::Script {})];
    for takes in ends {
        let mut desk = Desk::new();
        let mut window = desk.window();
        let token = copies(&mut desk, &mut window);
        let mut script = desk.opens(Peer::Program { line: vec![program(300)], ours: None }, Kind::Program(ProgramHello { token: token.clone() })).unwrap();
        let write: Command = serde_json::from_value(json!({ "type": "skill.scope", "skill": "tidy", "scope": { "all": true } })).unwrap();
        for (decision, is) in [(Decision::Allow, Heard::Pending), (Decision::Deny, Refused(ErrorCode::NotPermitted))] {
            let change = PolicyChange::Script(PolicyScript { act: Act::Customise, decision });
            desk.asks(&mut window, PolicySet { change, place: Place::Default(Yes) });
            assert_eq!(desk.answer(&mut window), Did);
            desk.asks(&mut script, write.clone());
            assert_eq!(desk.answer(&mut script), is, "{decision:?}");
        }
        desk.does(|cx| takes(cx, &token));
        assert!(desk.there.0.borrow().dropped.contains(&script.link));
        assert_eq!((comes(&mut desk, &token), good(&desk)), (Err(ErrorCode::UnknownToken), 0));
    }
}

#[test]
pub fn only_so_many_control_tokens_are_good_at_once() {
    let mut desk = Desk::new();
    let mut window = desk.window();
    let first = copies(&mut desk, &mut window);
    (2..CONTROL_TOKENS_MAX).for_each(|_| drop(copies(&mut desk, &mut window)));
    // Of two for the last place one gets it.
    let [last, late] = [asks(&mut desk, &mut window), asks(&mut desk, &mut window)];
    [last.call, late.call].into_iter().for_each(|call| desk.answers(&window, call, done()));
    desk.hears(&mut window);
    assert_eq!([&first, &last.token, &late.token].map(|token| comes(&mut desk, token).is_ok()), [true, true, false]);
    desk.asks(&mut window, TokenCopyControl {});
    assert_eq!((desk.answer(&mut window), good(&desk)), (Refused(ErrorCode::TooLarge), CONTROL_TOKENS_MAX));
}

/// A user's name, or a folder of theirs, has whatever they like in it.
#[test]
fn every_shell_takes_the_line_whatever_is_in_the_path() {
    let path = "/tmp/Ada's \"own\" $HOME `id` \\ ;&\n!!/core.sock";
    let line = exports(path, &Secret::new("t0k3n"));
    // (macOS has all three. Elsewhere zsh can be missing.)
    let mut tried = 0;
    for shell in ["sh", "bash", "zsh"] {
        let script = format!("{}printf '%s|%s' \"$DECKHAND_SOCKET\" \"$DECKHAND_TOKEN\"", line.reveal());
        let Ok(ran) = Shell::new(shell).args(["-c", &script]).output() else { continue };
        assert_eq!(String::from_utf8(ran.stdout).unwrap(), format!("{path}|t0k3n"), "{shell}");
        tried += 1;
    }
    assert!(tried >= 2, "there is sh, and another");
}
