//! What the engine's stand-in can't show: calls, a socket that nobody reads, a core that says nothing, and what no core does.

use std::{io::Write, net::Shutdown, thread, time::Duration};

use deckhand_protocol::{
    command::files::{CompareWith, DocCompare},
    error::{ErrorCode, Refusal},
    frame::{Channel, Frame},
    id::DocId,
    message::{CoreMessage, Final, Panes},
    stream::Streamed,
};
use deckhand_session::{Door, End, LinkIs, News, Over, Session, Waits, WhyNot};
use serde_json::{Value, json};

use crate::rig::{Listens, Window, close};

fn live(core: &Listens) -> (Window, crate::rig::Peer) {
    let mut window = core.window();
    let (peer, _) = window.while_it(|| core.welcomes());
    window.is_live();
    (window, peer)
}
/// The user's yes. (What it shows is no name's value here: a test counts what looks like a secret in this repository.)
fn accepts() -> Value {
    let shown = "x";
    json!({ "type": "confirm.accept", "ask": "ask_1", "token": shown })
}
fn toast(n: u32) -> Value {
    json!({ "type": "toast", "text": format!("{n} {}", "x".repeat(400)), "tone": "info" })
}
fn toasts(window: &Window) -> usize {
    window.news.iter().filter(|it| matches!(it, News::Says(CoreMessage::Toast(_)))).count()
}
/// Fills the window until it reads no more. How many went out, and how many bytes.
fn fills(peer: &mut crate::rig::Peer) -> (u32, usize) {
    peer.link.set_write_timeout(Some(Duration::from_millis(500))).unwrap();
    let (mut n, mut bytes) = (0, 0);
    loop {
        let mut frame = vec![];
        Frame::Message(toast(n).to_string().as_bytes()).write(&mut frame);
        let mut rest = &frame[..];
        while !rest.is_empty() {
            match peer.link.write(rest) {
                Ok(sent) => rest = &rest[sent..],
                Err(_) => return (n, bytes),
            }
        }
        (n, bytes) = (n + 1, bytes + frame.len());
        assert!(bytes < 64 << 20, "it reads all of it");
    }
}

/// So the core can end the link of a window that hangs, and nothing piles up in here.
#[test]
fn a_window_that_takes_nothing_stops_the_reading() {
    let core = Listens::new();
    let (mut window, mut peer) = live(&core);
    let (whole, bytes) = fills(&mut peer);
    assert!(bytes < 8 << 20, "{bytes}");
    // (the last one was cut in the middle, and the link with it)
    peer.link.shutdown(Shutdown::Both).unwrap();
    window.until(|it| matches!(it.session.link(), LinkIs::Lost(_)));
    assert_eq!(toasts(&window), whole as usize, "all that was whole, in order");
}

/// The core says why, and is gone at once: the window has the reason, not only a lost link, and doesn't come again.
#[test]
fn why_it_was_refused_is_known_though_the_core_is_gone_at_once() {
    let core = Listens::new();
    let (mut window, mut peer) = live(&core);
    peer.refuses_the_link("already_exists");
    drop(peer);
    window.until(|it| !matches!(it.session.link(), LinkIs::Live));
    let LinkIs::Ended(Over::Refused(why)) = window.session.link() else { panic!("{:?}", window.session.link()) };
    assert_eq!(why.code(), ErrorCode::AlreadyExists);
    // (it would dial after 32 ms at most; the old link may still wake it, which does nothing)
    window.while_it(|| thread::sleep(Duration::from_millis(500)));
    assert!(core.nobody_dials() && matches!(window.session.link(), LinkIs::Ended(Over::Refused(_))), "it stays so");
}

/// The owner never waits for the socket, and what it asks is bounded.
#[test]
fn a_core_that_reads_nothing_holds_nobody_up() {
    let core = Listens::new();
    let (mut window, peer) = live(&core);
    let panes = json!({ "panes": [] });
    let ids: Vec<_> = (0..100).map(|n| (window.session.ask(close(n + 1)), window.session.panes(serde_json::from_value(panes.clone()).unwrap())).0).collect();
    window.takes();
    let not_run = |window: &Window| ids.iter().filter(|id| window.end_of(**id) == Some(&End::NotRun(WhyNot::TooMany))).count();
    assert_eq!(not_run(&window), 100 - 64);
    drop(peer);
    window.until(|it| matches!(it.session.link(), LinkIs::Lost(_)));
    let late = window.session.ask(close(1));
    window.takes();
    assert_eq!(window.end_of(late), Some(&End::NotRun(WhyNot::Offline)));
}

#[test]
fn each_call_is_answered_once_and_only_on_its_own_link() {
    let core = Listens::new();
    let (mut window, mut peer) = live(&core);
    peer.calls(1, json!({ "do": "a thing of a later build" }));
    peer.calls(2, json!({ "do": "interrupt" }));
    peer.calls(3, json!({ "do": "copy_text", "text": "one" }));
    peer.calls(4, json!({ "do": "copy_text", "text": "two" }));
    let calls = |window: &Window| window.news.iter().filter(|it| matches!(it, News::Call(_))).count();
    window.until(|it| calls(it) == 2);
    let codes: Vec<_> = (0..2).map(|_| peer.hears_a("answer")).map(|it| (it["call"].clone(), it["answer"]["refusal"]["code"].clone())).collect();
    assert_eq!(codes, [(json!(1), json!("client_outdated")), (json!(2), json!("unsupported"))]);
    let mut called: Vec<_> = window.news.extract_if(.., |it| matches!(it, News::Call(_))).map(|it| if let News::Call(it) = it { it } else { unreachable!() }).collect();
    let no = || Final::from(Refusal::new(ErrorCode::Unsupported, "Not here."));
    window.session.answer(called.remove(0), no());
    assert_eq!(peer.hears_a("answer")["call"], 3);
    // The other one is answered too late: nobody waits for it on the next link, and a number there is another call's.
    drop(peer);
    let (mut peer, _) = window.while_it(|| core.welcomes());
    window.is_live();
    window.session.answer(called.remove(0), no());
    window.session.panes(Panes { panes: vec![], room: None });
    assert_eq!(peer.hears()["type"], "panes");
}

/// The core ends because it was asked to: whoever asked hears that it was done, and the window doesn't try again.
#[test]
fn after_close_window_the_answer_still_comes_and_no_new_link() {
    let core = Listens::new();
    let (mut window, mut peer) = live(&core);
    let id = window.session.ask(close(1));
    let asked = peer.hears_a("command");
    peer.calls(1, json!({ "do": "close_window", "why": "Deckhand quits." }));
    peer.is_done(&asked, json!({}));
    drop(peer);
    window.until(|it| matches!(it.session.link(), LinkIs::Ended(Over::Closed(why)) if why.to_string() == "Deckhand quits."));
    assert!(matches!(window.end_of(id), Some(End::Done { .. })));
}

/// Nobody can tell any more what became of what was open, once there won't be another link.
#[test]
fn all_that_is_open_ends_with_the_last_link() {
    let core = Listens::new();
    let (mut window, mut peer) = live(&core);
    let ids = [window.session.ask(close(1)), window.session.ask(close(2))];
    let asked = peer.hears_a("command");
    peer.serial += 1;
    // (this one's view never comes)
    peer.says(json!({ "type": "result", "id": asked["id"], "serial": 1, "needs": { "epoch": "1", "rev": 9 }, "result": { "state": "final", "answer": { "end": "ok", "reply": {} } } }));
    peer.hears_a("command");
    peer.refuses_the_link("switched_off");
    window.until(|it| matches!(it.session.link(), LinkIs::Ended(_)));
    assert!(matches!(window.end_of(ids[0]), Some(End::Done { .. })));
    assert_eq!(window.end_of(ids[1]), Some(&End::Unknown(None)));
    assert!(window.session.views().is_some(), "what was shown stays");
    // The user tries again.
    window.session.start();
    let _peer = window.while_it(|| core.welcomes());
    window.is_live();
}

fn compare(window: &mut Window) -> deckhand_protocol::id::RequestId {
    window.session.ask(DocCompare { doc: DocId::here(1), with: CompareWith::Disk })
}
#[test]
fn an_answer_comes_with_its_text_and_before_what_the_document_did_next() {
    let core = Listens::new();
    let (mut window, mut peer) = live(&core);
    let (first, second) = (compare(&mut window), compare(&mut window));
    let patch = json!({ "type": "doc.anew", "doc": "doc_1", "rev": 2 });
    for whole in [true, false] {
        let asked = peer.hears_a("command");
        peer.is_done(&asked, json!({ "with": "disk", "rev": 1, "text": Streamed::new(Channel::MIN, b"abc") }));
        peer.says(patch.clone());
        peer.sends(&Frame::Data { channel: Channel::MIN, offset: 0, bytes: b"ab" });
        if whole {
            peer.sends(&Frame::Data { channel: Channel::MIN, offset: 2, bytes: b"c" });
        }
        peer.sends(&Frame::Close { channel: Channel::MIN });
    }
    window.until(|it| it.end_of(second).is_some() && matches!(it.news.last(), Some(News::Doc(_))));
    let texts = |id| if let Some(End::Done { texts, .. }) = window.end_of(id) { texts.clone() } else { panic!() };
    assert_eq!((texts(first), texts(second)), (vec![("text", Some(b"abc".to_vec()))], vec![("text", None)]));
    let kinds: Vec<_> = window.news.iter().skip_while(|it| matches!(it, News::Link(_))).map(|it| matches!(it, News::Doc(_))).collect();
    assert_eq!(kinds, [false, true, false, true]);
}

/// An answer that waits for its view is told with the first whole ones of the next link, and no earlier. The panes come first of
/// all, before something is sent again that could start a program.
#[test]
fn on_a_new_link_the_panes_come_first_and_the_views_before_any_answer() {
    let core = Listens::new();
    let (mut window, mut peer) = live(&core);
    window.session.panes(Panes { panes: vec![], room: None });
    let waits = window.session.ask(close(1));
    let lost = window.session.ask(close(2));
    let asked = peer.hears_a("command");
    peer.says(json!({ "type": "result", "id": asked["id"], "serial": 1, "needs": { "epoch": "9", "rev": 9 }, "result": { "state": "final", "answer": { "end": "ok", "reply": {} } } }));
    drop(peer);
    window.until(|it| matches!(it.session.link(), LinkIs::Lost(_)));
    let mut peer = core.peer();
    assert_eq!(peer.hears()["run"]["received"], 1);
    peer.welcome(json!({ "after": 1, "up_to": 1 }));
    peer.serial = 1;
    let said = window.while_it(|| [0; 3].map(|_| peer.hears()));
    assert!(window.end_of(waits).is_none());
    assert_eq!([&said[0]["type"], &said[1]["type"]], ["view.subscribe", "panes"]);
    let outcome = &said[2];
    assert_eq!((outcome["command"]["type"].clone(), outcome["command"]["request"].clone()), (json!("request.outcome"), json!(lost.to_string())));
    peer.shows();
    window.until(|it| it.end_of(waits).is_some());
    assert!(matches!(window.session.link(), LinkIs::Lost(_)), "it isn't known yet what became of the other");
    peer.is_done(outcome, json!({ "state": "not_run" }));
    window.is_live();
    assert_eq!(peer.hears_a("command")["id"], lost.to_string());
}

/// A yes was given to what the user read. On another link it is for something else.
#[test]
fn a_yes_that_was_lost_is_not_given_again() {
    let core = Listens::new();
    let (mut window, mut peer) = live(&core);
    let yes = deckhand_protocol::message::read_command(accepts().to_string().as_bytes()).unwrap();
    let id = window.session.ask(yes);
    peer.hears_a("command");
    drop(peer);
    let (mut peer, _) = window.while_it(|| core.welcomes());
    let outcome = peer.hears_a("command");
    peer.is_done(&outcome, json!({ "state": "not_run" }));
    window.until(|it| it.end_of(id).is_some());
    assert_eq!(window.end_of(id), Some(&End::NotRun(WhyNot::LinkLost)));
}

#[test]
fn the_token_goes_only_to_whom_the_check_passes_and_is_read_anew() {
    let core = Listens::new();
    // Nobody passes: not a byte is sent.
    let waits = Waits { again: Duration::from_millis(1), ..Waits::default() };
    let mut window = Window::new(Door { check: |_| Err("it is a stranger".into()), waits, ..core.place.door() });
    window.while_it(|| (0..7).for_each(|_| assert!(core.peer().next().is_none())));
    window.until(|it| *it.session.link() == LinkIs::Ended(Over::GaveUp("it is a stranger".into())));

    // A file that others can write isn't the core's: it is waited for one that is.
    core.place.has_token(&"1".repeat(64), 0o666);
    let mut window = core.window();
    thread::sleep(Duration::from_millis(250));
    core.place.has_token(&"2".repeat(64), 0o600);
    let token = |hello: &Value| hello["client"]["token"].as_str().unwrap()[..1].to_owned();
    let mut peer = window.while_it(|| {
        loop {
            let mut peer = core.peer();
            // (it looked, and hung up)
            if let Some(crate::rig::Said::Message(hello)) = peer.next() {
                assert_eq!(token(&hello), "2");
                return peer;
            }
        }
    });
    // The core was started anew just then, and has another one. That is no reason to stop.
    core.place.has_token(&"3".repeat(64), 0o600);
    peer.refuses_the_link("unknown_token");
    let mut peer = window.while_it(|| core.peer());
    assert_eq!(token(&peer.hears()), "3");
    peer.refuses_the_link("unknown_token");
    window.until(|it| matches!(it.session.link(), LinkIs::Ended(Over::Refused(_))));
}

/// A core that says nothing is left for another link: before its welcome, before its views, and later, when only the `pong` counts.
#[test]
fn a_core_that_says_nothing_is_dead_after_a_while() {
    let core = Listens::new();
    let ms = Duration::from_millis;
    let waits = Waits { welcome: ms(100), live: ms(100), quiet: ms(100), pong: ms(600), again: ms(1), tries: 100 };
    let mut window = Window::new(Door { waits, ..core.place.door() });
    thread::scope(|scope| {
        scope.spawn(|| {
            let mut peer = core.peer();
            peer.hears();
            assert!(peer.next().is_none());
            let mut peer = core.peer();
            peer.hears();
            peer.welcome(json!(null));
            peer.hears_a("view.subscribe");
            assert!(peer.next().is_none());
            let (mut peer, _) = core.welcomes();
            for _ in 0..2 {
                let n = peer.hears_a("ping")["n"].clone();
                peer.says(json!({ "type": "pong", "n": n }));
            }
            peer.hears_a("ping");
            // (that is no answer)
            for n in 0..15 {
                peer.says(toast(n));
                thread::sleep(ms(20));
            }
            assert!(peer.next().is_none());
        });
        window.until(|it| *it.session.link() == LinkIs::Lost("Deckhand's core isn't answering".into()));
    });
}

/// A made-up session that was never started has nothing to say, and one that finds no core says nothing until there is one.
#[test]
fn a_core_that_starts_late_is_waited_for() {
    let place = crate::rig::Place::new();
    let mut session = Session::new(place.door(), || {});
    assert!(session.news().is_none() && session.views().is_none());
    session.start();
    thread::sleep(Duration::from_millis(300));
    assert!(session.news().is_none() && *session.link() == LinkIs::Starting);
}

#[test]
fn what_isnt_of_the_protocol_ends_the_link_and_not_the_session() {
    type Says = fn(&mut crate::rig::Peer);
    let cases: [Says; 7] = [
        |peer| peer.sends(&Frame::Message(b"{\"type\":\"resu")),
        |peer| drop(peer.link.write_all(b"\x01\0\0\0\x07\0\0\0\0")),
        |peer| drop(peer.welcome(json!(null))),
        |peer| peer.is_done(&json!({ "id": "req_0000000000000001_00000000000000a1_1" }), json!({})),
        |peer| peer.says(json!({ "type": "view.delta", "after": 7, "at": { "epoch": "1", "rev": 8 }, "moved": {} })),
        |peer| peer.says(json!({ "type": "view.large", "at": { "epoch": "1", "rev": 8 }, "views": { "channel": 1, "bytes": 1u64 << 40, "hash": "0".repeat(64) } })),
        |peer| peer.says(json!({ "type": "pong", "n": 99 })),
    ];
    let core = Listens::new();
    let (mut window, mut peer) = live(&core);
    for (n, says) in cases.into_iter().enumerate() {
        // (a pong proves that all before it had an answer, and this has none)
        window.session.ask(close(1));
        peer.hears_a("command");
        says(&mut peer);
        window.until(|it| matches!(it.session.link(), LinkIs::Lost(_)));
        // (after the delta that didn't fit, nobody knows what there is: that isn't nothing)
        assert_eq!(window.session.views().is_none(), n == 4);
        window.news.clear();
        peer = window.while_it(|| {
            let (mut peer, _) = core.welcomes();
            for _ in 0..=n {
                let outcome = peer.hears_a("command");
                peer.is_done(&outcome, json!({ "state": "running" }));
            }
            peer
        });
        window.is_live();
    }
}

/// One of the two programs is too old: another build comes, and the core still knows what became of what was asked.
#[test]
fn a_refusal_of_the_build_ends_the_link_and_no_request() {
    for code in ["client_outdated", "core_outdated", "window_too_old"] {
        let core = Listens::new();
        let (mut window, mut peer) = live(&core);
        let id = window.session.ask(close(1));
        let asked = peer.hears_a("command");
        drop(peer);
        window.until(|it| matches!(it.session.link(), LinkIs::Lost(_)));
        let mut peer = core.peer();
        let run = peer.hears()["run"]["id"].clone();
        peer.refuses_the_link(code);
        window.until(|it| !matches!(it.session.link(), LinkIs::Lost(_)));
        assert!(matches!(window.session.link(), LinkIs::Ended(Over::Refused(_))) && window.end_of(id).is_none(), "{code}");
        window.session.start();
        let mut peer = core.peer();
        assert_eq!(peer.hears()["run"]["id"], run);
        peer.welcome(json!({ "after": 0, "up_to": 0 }));
        let outcome = window.while_it(|| peer.hears_a("command"));
        assert_eq!(outcome["command"]["request"], asked["id"]);
        peer.is_done(&asked, json!({}));
        peer.shows();
        window.until(|it| matches!(it.end_of(id), Some(End::Done { .. })));
    }
}

/// Else the first program would start with the size of before.
#[test]
fn sizes_that_change_before_the_link_is_live_go_out_too() {
    let core = Listens::new();
    let mut window = core.window();
    let mut peer = core.peer();
    peer.hears();
    peer.welcome(json!(null));
    window.while_it(|| peer.hears_a("view.subscribe"));
    let panes = json!([{ "pane": "pane_1", "grid": { "cols": 101, "rows": 31, "width": 909, "height": 496 } }]);
    window.session.panes(serde_json::from_value(json!({ "panes": panes })).unwrap());
    window.session.facts(serde_json::from_value(json!({ "focused": true, "hidden": false, "scale": 2.0 })).unwrap());
    peer.shows();
    window.is_live();
    window.session.ask(close(1));
    let said = [0; 3].map(|_| peer.hears());
    assert_eq!((&said[0]["panes"], &said[1]["scale"], &said[2]["type"]), (&panes, &json!(2.0), &json!("command")));
}

#[test]
fn with_all_places_taken_the_user_can_still_say_yes_no_or_cancel() {
    let core = Listens::new();
    let (mut window, mut peer) = live(&core);
    let first = window.session.ask(close(1));
    (2..=64).for_each(|n| _ = window.session.ask(close(n)));
    let says = [accepts(), json!({ "type": "confirm.cancel", "ask": "ask_1" }), json!({ "type": "request.cancel", "request": first })];
    let ids: Vec<_> = says.iter().cycle().take(65).map(|it| window.session.ask(deckhand_protocol::message::read_command(it.to_string().as_bytes()).unwrap())).collect();
    window.takes();
    let refused: Vec<_> = ids.iter().map(|id| window.end_of(*id).cloned()).collect();
    assert!(refused[..64].iter().all(Option::is_none) && refused[64] == Some(End::NotRun(WhyNot::TooMany)), "{refused:?}");
    let heard = (0..128).map(|_| peer.hears_a("command")).last().unwrap();
    assert_eq!(heard["id"], ids[63].to_string());
}

#[test]
fn a_running_request_is_not_repeated_and_a_retry_is_not_acknowledged_early() {
    let core = Listens::new();
    let (mut window, mut peer) = live(&core);
    let running = window.session.ask(close(1));
    let first = peer.hears_a("command");
    peer.answers(&first, json!({ "state": "pending" }));
    window.while_it(|| assert_eq!(peer.hears_a("received")["serial"], 1));
    let retry = window.session.ask(close(2));
    drop(peer);
    window.until(|it| matches!(it.session.link(), LinkIs::Lost(_)));
    let mut peer = core.peer();
    assert_eq!(peer.hears()["run"]["received"], 1);
    peer.welcome(json!({ "after": 1, "up_to": 1 }));
    peer.serial = 1;
    let [one, two] = window.while_it(|| [0; 2].map(|_| peer.hears_a("command")));
    assert_eq!([&one["command"]["request"], &two["command"]["request"]], [&json!(running), &json!(retry)]);
    peer.is_done(&one, json!({ "state": "running" }));
    peer.is_done(&two, json!({ "state": "not_run" }));
    peer.says(toast(1));
    window.until(|it| toasts(it) == 1);
    assert_ne!(*window.session.link(), LinkIs::Live, "the views are still those of the link before");
    let again = peer.hears();
    assert_eq!((&again["type"], &again["id"]), (&json!("command"), &json!(retry)), "nothing is acknowledged yet, and only what never ran goes out again");
    peer.shows();
    window.is_live();
    window.session.panes(Panes { panes: vec![], room: None });
    assert_eq!(peer.hears()["type"], "panes", "it has no answer yet");
    peer.is_done(&again, json!({}));
    window.until(|it| it.end_of(retry).is_some());
    assert_eq!(peer.hears_a("received")["serial"], 4);
    assert!(window.end_of(running).is_none());
}

#[test]
fn plugin_files_belong_to_one_live_generation_and_arrive_whole() {
    let core = Listens::new();
    let (mut window, mut peer) = live(&core);
    let hash = "12".repeat(32);
    let view = |generation: u32| {
        json!({"type":"view.full","at":{"epoch":"1","rev":generation},"views":{"plugins":{"tidy":{
            "about":{"plugin":"tidy","package":hash,"approved":hash,"generation":generation,"name":"Tidy","version":"1","state":"running","capabilities":["display"],"errors":0},
            "shown":{"bars":[],"styles":[],"actions":[]},"data":{}
        }}}})
    };
    let channel = |n| Channel::new(n).unwrap();
    let announce = |n, generation: u32| {
        json!({"type":"plugin.bundles","removed":[],"plugins":[{
            "plugin":"tidy","package":hash,"generation":generation,"local":true,"capabilities":["display"],
            "manifest":{"id":"tidy","version":"1","api":1,"name":"Tidy","capabilities":["display"]},
            "files":[{"path":"a.js","code":Streamed::new(channel(n),b"ab")},{"path":"b.json","code":Streamed::new(channel(n+1),b"{}")}]
        }]})
    };
    peer.says(view(2));
    for n in (2..=16).step_by(2) {
        let mut message = announce(n, 2);
        if n == 10 {
            message["plugins"][0]["files"][1]["code"]["channel"] = json!(n);
        }
        if n == 12 {
            message["plugins"][0]["files"][1]["code"]["bytes"] = json!(4 << 20);
        }
        peer.says(message);
        peer.sends(&Frame::Data { channel: channel(n + 1), offset: 0, bytes: if n == 4 { b"[]" } else { b"{}" } });
        peer.sends(&Frame::Close { channel: channel(n + 1) });
        peer.sends(&Frame::Data { channel: channel(n), offset: 0, bytes: b"a" });
        if n == 8 {
            peer.says(json!({"type":"plugin.bundles","plugins":[],"removed":["tidy"]}));
        }
        if n == 14 {
            peer.says(view(3));
        }
        if n != 6 {
            peer.sends(&Frame::Data { channel: channel(n), offset: 1, bytes: b"b" });
        }
        peer.sends(&Frame::Close { channel: channel(n) });
    }
    peer.says(toast(1));
    window.until(|w| toasts(w) == 1);
    let mut received = window.news.iter().filter_map(|news| if let News::Plugin(one) = news { Some(one) } else { None });
    let one = received.next().expect("one complete package");
    assert_eq!((one.bundle.files[0].code.channel, one.code.as_slice()), (channel(2), ["ab".to_string(), "{}".to_string()].as_slice()));
    assert!(received.next().is_none());
    assert_eq!(window.news.iter().filter(|n| matches!(n, News::PluginGone(_))).count(), 9);
}
