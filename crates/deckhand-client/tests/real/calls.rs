//! What a call gives back, and to whom.

use std::{
    thread,
    time::{Duration, Instant},
};

use deckhand_client::{Answer, Client, Fate, LongText, Unanswered, Who, Why};
use deckhand_protocol::{
    caller::Caller,
    command::{Command, CommandName, desk::Done},
    error::ErrorCode,
    text::{Secret, Sha256},
};
use serde_json::json;

use crate::rig::{CLOSE, COMPARE, Core, SOON, close, compare, done, in_ms, later, soon, text};

#[test]
fn a_reply_a_refusal_and_a_question_are_three_things() {
    let mut core = Core::new();
    let mut client = core.client();
    assert_eq!(client.welcome().caller, Caller::Script {});
    assert!(client.welcome().has(CommandName::TabClose) && !client.welcome().has(CommandName::DocRecover));
    core.plans(CLOSE, done());
    let Answer::Done(it) = client.call(close(1), soon()).unwrap() else { panic!() };
    assert_eq!((it.reply, it.text), (Done {}, LongText::None));

    core.plans(CLOSE, json!({ "how": "refused", "refusal": { "code": "busy", "message": "No." } }));
    assert!(matches!(client.call(close(2), soon()), Ok(Answer::Refused(refusal)) if refusal.code() == ErrorCode::Busy));

    core.plans(CLOSE, done());
    core.does(json!({ "do": "ask_first", "command": CLOSE, "words": "npm would end." }));
    let Ok(Answer::Asks(question)) = client.call(close(3), soon()) else { panic!() };
    assert!(question.summary.as_str().contains("npm would end"), "{question:?}");
    assert_eq!(core.ran().len(), 2, "nothing is done before the user agrees");
    // It goes on being asked: nobody cancels it, and other things can be done meanwhile.
    let Ok(Answer::Asks(question)) = client.wait_on(question, in_ms(50)) else { panic!() };
    core.does(json!({ "do": "ask_first", "command": CLOSE, "words": null }));
    assert!(matches!(client.call(close(4), soon()), Ok(Answer::Done(_))));
    let ask = question.ask;
    thread::scope(|scope| {
        let waits = scope.spawn(|| client.wait_on(question, soon()));
        core.does(json!({ "do": "decide", "ask": ask, "yes": true }));
        assert!(matches!(waits.join().unwrap(), Ok(Answer::Done(it)) if it.reply == Done {}));
    });
    let asked: Vec<_> = core.asked().into_iter().map(|(_, name)| name).collect();
    assert_eq!((asked, core.ran().len()), (vec![CLOSE.to_owned(); 4], 4));
}

/// The answer to a question can come while something else is asked.
#[test]
fn an_answer_waits_for_whoever_takes_it_up() {
    let mut core = Core::new();
    let mut client = core.client();
    core.plans(CLOSE, done());
    core.does(json!({ "do": "ask_first", "command": CLOSE, "words": "x" }));
    let Ok(Answer::Asks(question)) = client.call(close(1), soon()) else { panic!() };
    core.does(json!({ "do": "decide", "ask": question.ask, "yes": false }));
    core.does(json!({ "do": "ask_first", "command": CLOSE, "words": null }));
    assert!(matches!(client.call(close(2), soon()), Ok(Answer::Done(_))));
    assert!(matches!(client.wait_on(question, soon()), Ok(Answer::Refused(refusal)) if refusal.code() == ErrorCode::Declined));
    assert_eq!(core.asked().len(), 2, "nobody had to ask for it");
}

#[test]
fn what_takes_a_while_is_waited_for_and_what_takes_too_long_is_cancelled() {
    let mut core = Core::new();
    let mut client = core.client();
    core.plans(CLOSE, later());
    thread::scope(|scope| {
        let waits = scope.spawn(|| client.call(close(1), soon()));
        let request = core.next("runs")["request"].clone();
        core.does(json!({ "do": "finish", "request": request, "does": { "then": done() } }));
        assert!(matches!(waits.join().unwrap(), Ok(Answer::Done(_))));
    });
    let late = client.call(close(2), in_ms(300)).unwrap_err();
    assert_eq!(late, Unanswered { fate: Fate::Stopped, why: Why::Late });
    core.plans(CLOSE, done());
    assert!(matches!(client.call(close(3), soon()), Ok(Answer::Done(_))));
    assert_eq!(client.call(close(4), in_ms(0)).unwrap_err(), Unanswered { fate: Fate::NotRun, why: Why::Late });
    let asked: Vec<_> = core.asked().into_iter().map(|(_, name)| name).collect();
    assert_eq!(asked, [CLOSE, CLOSE, "request.cancel", CLOSE], "and all on one link");
    assert_eq!(core.said.iter().filter(|it| it["is"] == "opened").count(), 1);
}

#[test]
fn a_long_text_comes_whole_with_its_reply() {
    let mut core = Core::new();
    let mut client = core.client();
    let long: String = (0..300_000).map(|n| char::from(b'a' + (n % 26) as u8)).collect::<String>() + "ä\n\"";
    for its in [&long, ""] {
        core.plans(COMPARE, text(its));
        assert!(matches!(client.call(compare(), soon()), Ok(Answer::Done(it)) if it.text == LongText::Here(its.into())));
        let Ok(Answer::Done(it)) = client.call_any(compare().into(), soon()) else { panic!() };
        let whole: serde_json::Value = it.whole().unwrap().read().unwrap();
        assert_eq!(whole, json!({ "with": "disk", "rev": 1, "text": its }), "as JSON it stands where it belongs, and no channel is there");
    }
}

#[test]
fn what_is_too_large_for_the_core_is_refused_before_it_is_sent() {
    let mut core = Core::new();
    let mut client = core.client();
    let send = json!({ "type": "agent.send", "to": "agt_1", "text": "x", "images": [{ "mime": "image/png", "data": "A".repeat(17 << 20) }] });
    let send: Command = serde_json::from_value(send).unwrap();
    assert!(matches!(client.call_any(send, soon()), Ok(Answer::Refused(refusal)) if refusal.code() == ErrorCode::TooLarge));
    core.plans(CLOSE, done());
    assert!(matches!(client.call(close(1), soon()), Ok(Answer::Done(_))));
    assert_eq!(core.asked().len(), 1);
}

#[test]
fn without_a_core_it_is_said_at_once_and_with_a_wrong_token_too() {
    let core = Core::new();
    let mut place = core.place();
    place.who = Who::Program { token: Secret::new("hunter3") };
    let why = Client::connect(place.clone(), soon()).err().unwrap();
    assert!(matches!(&why, Why::Refused(refusal) if refusal.code() == ErrorCode::UnknownToken));
    assert!(![format!("{why}"), format!("{why:?}"), format!("{place:?}")].iter().any(|text| text.contains("hunter")), "{why:?}");

    // Whoever has no time left says nothing.
    let mut core = Core::new();
    assert_eq!(Client::connect(core.place(), in_ms(0)).err(), Some(Why::Late));
    let _next = core.client();
    assert_eq!(core.all().iter().filter(|it| it["is"] == "opened").count(), 1, "links are opened one after the other, and that was the first");

    for (name, is_left_over) in [("gone.sock", false), ("dead.sock", true)] {
        place.socket.set_file_name(name);
        if is_left_over {
            drop(std::os::unix::net::UnixListener::bind(&place.socket).unwrap());
        }
        let before = std::time::Instant::now();
        let why = Client::connect(place.clone(), soon()).err().unwrap();
        assert!(matches!(why, Why::NotThere(_)) && why.to_string().starts_with("cannot connect to Deckhand (is it still running?): /"), "{why}");
        assert!(before.elapsed() < Duration::from_secs(5), "nobody waits for a core that isn't there");
    }
}

#[test]
fn each_of_our_programs_is_who_it_says() {
    let mut core = Core::of(json!({ "kind": "plugin", "plugin": "notes", "package": "05".repeat(32), "may": ["read_state"], "token": "p" }));
    let plugin = |id: &str| Who::Plugin { token: Secret::new("p"), plugin: id.parse().unwrap(), package: Sha256([5; 32]) };
    let client = Client::connect(core.place_of(plugin("notes")), soon()).unwrap();
    assert!(client.welcome().has(CommandName::StateGet) && !client.welcome().has(CommandName::TabClose));
    // Taken for another plugin, or for no plugin, it asks nothing.
    assert!(matches!(Client::connect(core.place_of(plugin("other")), soon()).err(), Some(Why::Stranger(_))));
    core.does(json!({ "do": "comes", "peer": { "kind": "agent", "agent": "agt_1", "level": "free", "token": "a" } }));
    let integration = serde_json::from_value(json!({ "harness": "claude", "version": "1", "tools": [], "abilities": [] })).unwrap();
    let mut client = Client::connect(core.place_of(Who::Integration { token: Secret::new("a"), integration }), soon()).unwrap();
    assert!(matches!(client.welcome().caller, Caller::Agent { .. }));
    // It was shown its news, and the core knows when this comes back.
    client.news_seen(3u32.into(), soon()).unwrap();
    let said: Vec<_> = core.all().iter().filter(|it| it["is"] == "said").map(|it| it["text"].as_str().unwrap().to_owned()).collect();
    assert_eq!(said.len(), 5, "three hellos and two messages: {said:#?}");
    assert_eq!(said[3], r#"{"type":"news.seen","seq":3}"#);
}

/// By another thread: its user has cancelled, or the program is to end. It is as if the time were over.
#[test]
fn a_wait_can_be_stopped_from_outside() {
    let mut core = Core::new();
    let mut client = core.client();
    let stopper = client.stopper();
    let before = Instant::now();
    core.plans(CLOSE, later());
    thread::scope(|scope| {
        let waits = scope.spawn(|| client.call(close(1), soon()));
        core.next("runs");
        stopper.stop();
        let stopped = waits.join().unwrap().unwrap_err();
        assert_eq!(stopped, Unanswered { fate: Fate::Stopped, why: Why::Stopped });
        assert_eq!(stopped.to_string(), "this program waits no longer: it was stopped, and part of it may have been done");
    });
    // If nobody waits, it is for whoever is the next, and for nobody after that.
    core.plans(CLOSE, done());
    stopper.stop();
    assert_eq!(client.call(close(2), soon()).unwrap_err(), Unanswered { fate: Fate::NotRun, why: Why::Stopped });
    assert!(matches!(client.call(close(3), soon()), Ok(Answer::Done(_))));
    let asked: Vec<_> = core.asked().into_iter().map(|(_, name)| name).collect();
    assert_eq!(asked, [CLOSE, "request.cancel", CLOSE]);

    // A question stays open, and an event comes the next time.
    core.does(json!({ "do": "ask_first", "command": CLOSE, "words": "x" }));
    let Ok(Answer::Asks(question)) = client.call(close(4), soon()) else { panic!() };
    let question = thread::scope(|scope| {
        let waits = scope.spawn(|| client.wait_on(question, soon()));
        thread::sleep(Duration::from_millis(30));
        stopper.clone().stop();
        let Ok(Answer::Asks(question)) = waits.join().unwrap() else { panic!() };
        question
    });
    core.does(json!({ "do": "decide", "ask": question.ask, "yes": true }));
    assert!(matches!(client.wait_on(question, soon()), Ok(Answer::Done(_))));
    stopper.stop();
    assert_eq!(client.next_event(soon()), Ok(None));

    // Also while there is no core.
    drop(core);
    thread::scope(|scope| {
        let waits = scope.spawn(|| client.call(close(5), soon()));
        thread::sleep(Duration::from_millis(100));
        stopper.stop();
        assert_eq!(waits.join().unwrap().unwrap_err(), Unanswered { fate: Fate::NotRun, why: Why::Stopped });
    });
    assert!(before.elapsed() < SOON / 2, "{:?}", before.elapsed());
}
