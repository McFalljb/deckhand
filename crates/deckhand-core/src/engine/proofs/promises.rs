//! What a client and the core promise each other: the list at the head of `deckhand_protocol::message`, by its numbers.

use std::collections::BTreeMap;

use deckhand_protocol::{hello::ClientRun, id::ClientId};
use proptest::prelude::*;

use super::*;

// ---- 1. a link is of one run

#[derive(Debug, Clone, Copy)]
enum Does {
    Opens,
    /// With how many answers it says to have. So two tabs of a browser, one made from the other, take each other for nobody.
    Hello(usize, u32),
    Sends(usize),
    Ends(usize),
}
fn steps() -> impl Strategy<Value = Vec<Does>> {
    let which = 0..4_usize;
    let hello = (which.clone(), 0..5_u32).prop_map(|(link, received)| Does::Hello(link, received));
    proptest::collection::vec(prop_oneof![2 => Just(Does::Opens), 3 => hello, 4 => which.clone().prop_map(Does::Sends), 1 => which.prop_map(Does::Ends)], 1..20)
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Is {
    Silent,
    Let,
    /// By the core, which has to say why.
    Ended,
    /// By the client.
    Closed,
}

proptest! {
    /// Whatever comes late, over whichever link: the one that was opened last has the run, and every command on it is done.
    /// Nothing that another sent before its end is lost, and nothing is done that it sends after.
    #[test]
    fn a_run_has_the_link_that_was_opened_last(steps in steps()) {
        let mut desk = Desk::new();
        let browser = desk.browser();
        let ((peer, kind), epoch, run) = (browser.end(), browser.epoch, 7);
        let mut links: Vec<(LinkId, Is)> = vec![];
        // (what was sent, over which link, and whether that had the run)
        let mut sent = BTreeMap::new();
        for (seq, step) in (1_u64..).zip(steps) {
            match step {
                Does::Opens if links.len() < 4 => links.push((desk.connects(&peer), Is::Silent)),
                Does::Hello(n, received) if links.get(n).is_some_and(|(_, is)| *is == Is::Silent) => {
                    desk.says_hello(links[n].0, &kind, Some(ClientRun { id: ClientId(run), received: received.into() }));
                    let is_late = links[n + 1..].iter().any(|(_, is)| *is == Is::Let);
                    links.iter_mut().filter(|(_, is)| !is_late && *is == Is::Let).for_each(|(_, is)| *is = Is::Ended);
                    links[n].1 = if is_late { Is::Ended } else { Is::Let };
                }
                Does::Sends(n) if links.get(n).is_some_and(|(_, is)| matches!(is, Is::Let | Is::Ended)) => {
                    let id = RequestId { epoch, client: run, seq: seq.into() };
                    let command = a_script(&format!("set {seq} 1"));
                    desk.turn(Event::Said { link: links[n].0, bytes: write(&ClientMessage::Command(Request { id, command })) });
                    let has_run = links[n].1 == Is::Let;
                    prop_assert_eq!(row(&desk, &seq.to_string()).is_some(), has_run, "command {} on link {}", seq, n);
                    sent.insert(id, (links[n].0, has_run));
                }
                Does::Ends(n) if links.get(n).is_some_and(|(_, is)| *is != Is::Closed) => {
                    desk.turn(Event::Closed { link: links[n].0, by_them: false });
                    if links[n].1 != Is::Ended {
                        links[n].1 = Is::Closed;
                    }
                }
                _ => {}
            }
        }
        for (link, is) in links {
            let mut said = desk.reads(link);
            if is == Is::Ended {
                let last = said.pop();
                let why = if let Some(CoreMessage::Refused(it)) = &last { Some(it.refusal.code()) } else { None };
                prop_assert_eq!(why, Some(ErrorCode::AlreadyExists), "the last on {:?} is {:?}", link, last);
            }
            let mut answered = vec![];
            for message in said {
                match message {
                    CoreMessage::Result(it) => {
                        let is_done = matches!(it.result, Said::Final(Finally { answer: Final::Ok(_) }));
                        // (on a later link it can come again)
                        prop_assert!(is_done && sent.get(&it.id).is_some_and(|(over, _)| *over <= link), "{:?} on {:?}", it.id, link);
                        answered.push(it.id);
                    }
                    CoreMessage::Welcome(_) => {}
                    other => prop_assert!(false, "{:?}", other),
                }
            }
            // Each command that it sent while it had the run is answered on it, before its last word.
            let its: Vec<_> = sent.iter().filter(|(_, (over, has_run))| *has_run && *over == link).map(|(id, _)| *id).collect();
            prop_assert!(its.iter().all(|id| answered.contains(id)), "{:?} wants {:?}, and has {:?}", link, its, answered);
        }
    }
}

// ---- 2. nothing is passed over in silence

/// A client that is older or newer than this core, for example. It hears which command it was and goes on, or that its link
/// ends.
#[test]
fn a_message_that_cant_be_read_costs_only_itself() {
    let command = |id: &str, command: &str| format!(r#"{{"type":"command"{id},"command":{command}}}"#);
    let who: [fn(&mut Desk) -> Someone; 4] = [Desk::window, Desk::browser, |desk| desk.agent(1, Level::Free), |desk| desk.pairs(a_machine()).unwrap()];
    for who in who {
        let mut desk = Desk::new();
        let mut client = who(&mut desk);
        let own = |seq: u64| format!(r#","id":"{}""#, RequestId { epoch: client.epoch, client: client.run, seq: seq.into() });
        let (another, reused) = (format!(r#","id":"{}""#, RequestId { epoch: client.epoch, client: 9, seq: 1.into() }), own(1));
        let deep = format!("{}1{}", "[".repeat(200), "]".repeat(200));
        let long = "x".repeat(deckhand_protocol::limits::FRAME_BYTES_MAX as usize);
        let goes_on = [
            (command(&own(901), r#"{"type":"set_pi_inline","on":false}"#), vec![Refused(ErrorCode::UnknownCommand)]),
            (command(&own(902), r#"{"type":"tab.close"}"#), vec![Refused(ErrorCode::BadArguments)]),
            (command(&own(903), &format!(r#"{{"type":"tab.close","tab":{deep}}}"#)), vec![Refused(ErrorCode::BadMessage)]),
            (command(&own(904), &format!(r#"{{"type":"tab.close","tab":"{long}"}}"#)), vec![Refused(ErrorCode::TooLarge)]),
            (r#"{"type":"term.prompts"}"#.into(), vec![]),
            (r#"{"type":"panes","panes":7}"#.into(), vec![]),
        ];
        let ends = [
            "no JSON".into(),
            r#"{"type":"ping"}"#.into(),
            r#"{"type":"view.subscribe","views":7}"#.into(),
            command("", r#"{"type":"tab.close","tab":"tab_1"}"#),
            command(&another, r#"{"type":"tab.close","tab":"tab_1"}"#),
            command(&another, "7"),
            // Said as it should be, by whoever it isn't for.
            if client.welcome.caller.is_user() { "7".into() } else { r#"{"type":"terminal.attach","tab":"tab_1","formats":["vt"]}"#.into() },
        ];
        for (message, answers) in goes_on {
            let (store, notes) = (desk.there.0.borrow().store.clone(), desk.there.0.borrow().notes.len());
            desk.turn(Event::Said { link: client.link, bytes: message.clone().into() });
            assert_eq!(desk.heard(&mut client), answers, "{message:.80}");
            assert!(desk.there.0.borrow().store == store && desk.there.0.borrow().notes.len() > notes, "{message:.80}");
            desk.runs(&mut client, "set a 1");
            assert_eq!(desk.answer(&mut client), Done, "after {message:.80}");
        }
        for message in ends {
            desk.turn(Event::Said { link: client.link, bytes: message.clone().into() });
            assert_eq!(desk.heard(&mut client), [Ended(ErrorCode::BadMessage)], "{message}");
            desk.runs(&mut client, "set b 1");
            assert_eq!((desk.heard(&mut client), row(&desk, "b")), (vec![], None));
            desk.comes_back(&mut client);
        }
        // A run that a link doesn't name can't send a command on it. All else it can.
        let (peer, kind) = client.end();
        let link = desk.connects(&peer);
        desk.says_hello(link, &kind, None);
        for message in [r#"{"type":"ping","n":1}"#.into(), command(&reused, r#"{"type":"tab.close","tab":"tab_1"}"#)] {
            desk.turn(Event::Said { link, bytes: message.into() });
        }
        let said = desk.reads(link);
        assert!(matches!(&said[..], [CoreMessage::Welcome(_), CoreMessage::Pong(_), CoreMessage::Refused(it)] if it.refusal.code() == ErrorCode::BadMessage), "{said:?}");
    }
}
