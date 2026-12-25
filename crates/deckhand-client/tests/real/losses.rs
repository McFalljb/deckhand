//! What becomes of a call when its link is lost: it has one end, and nothing is done twice.

use std::thread;

use deckhand_client::{Answer, Client, Fate, Heard, LongText, Unanswered, Why};
use deckhand_protocol::message::EventsSubscribe;
use serde_json::{Value, json};

use crate::rig::{CLOSE, COMPARE, Core, close, compare, done, in_ms, later, soon, text};

fn links(core: &mut Core) -> usize {
    core.all().iter().filter(|it| it["is"] == "opened").count()
}
fn is_done<R>(answer: &Result<Answer<R>, Unanswered>) -> bool {
    matches!(answer, Ok(Answer::Done(_)))
}

#[test]
fn an_answer_that_was_lost_comes_again() {
    let mut core = Core::new();
    let mut client = core.client();
    core.plans(CLOSE, done());
    core.does(json!({ "do": "cuts", "to_client": 0 }));
    assert!(is_done(&client.call(close(1), soon())));
    assert_eq!((core.ran().len(), links(&mut core)), (1, 2));
    // Half of it is as good as nothing.
    core.does(json!({ "do": "cuts", "to_client": 30 }));
    assert!(is_done(&client.call(close(2), soon())) && is_done(&client.call(close(3), soon())));
    assert_eq!((core.ran().len(), links(&mut core)), (3, 3));
    assert!(!core.asked().iter().any(|(_, name)| name == "request.outcome"), "nobody asks for what comes by itself");
}

#[test]
fn what_never_reached_the_core_is_left_to_whoever_asked() {
    let mut core = Core::new();
    let mut client = core.client();
    core.plans(CLOSE, done());
    core.does(json!({ "do": "cuts", "from_client": 40 }));
    let not_run = client.call(close(1), soon()).unwrap_err();
    assert_eq!((not_run.fate, &not_run.why, core.ran().len()), (Fate::NotRun, &Why::Lost, 0));
    assert_eq!(not_run.to_string(), "Deckhand closed the connection: nothing was done");
    assert!(is_done(&client.call(close(1), soon())));
    assert_eq!(core.ran().len(), 1);
}

#[test]
fn a_core_that_is_started_anew_says_what_it_knows() {
    // (with a new store it is another core, whatever it says)
    let cases = [(true, true, Fate::Unknown, Why::Lost), (false, true, Fate::NotRun, Why::Lost), (true, false, Fate::Unknown, Why::AnotherCore)];
    for (did, keeps_store, fate, why) in cases {
        let mut core = Core::new();
        let mut client = core.client();
        core.plans(CLOSE, json!({ "how": "later", "did": did }));
        thread::scope(|scope| {
            let waits = scope.spawn(|| client.call(close(1), soon()));
            core.next("runs");
            core.does(json!({ "do": "restart", "keeps_store": keeps_store }));
            assert_eq!(waits.join().unwrap().unwrap_err(), Unanswered { fate, why }, "{did} {keeps_store}");
        });
        core.plans(CLOSE, done());
        let mut client = if keeps_store { client } else { core.client() };
        assert!(is_done(&client.call(close(2), soon())), "and the run goes on");
        assert_eq!(core.ran().len(), 2);
    }
}

/// The welcome that says it counts from 1 again can be lost, too. The next one says only that it has given no answer yet.
#[test]
fn a_core_that_counts_anew_is_noticed_also_without_its_first_welcome() {
    let mut core = Core::new();
    let mut client = core.client();
    core.plans(CLOSE, json!({ "how": "later", "did": true }));
    thread::scope(|scope| {
        let waits = scope.spawn(|| client.call(close(1), soon()));
        core.next("runs");
        core.does(json!({ "do": "cuts", "to_client": 100 }));
        core.does(json!({ "do": "restart", "keeps_store": true }));
        assert_eq!(waits.join().unwrap().unwrap_err(), Unanswered { fate: Fate::Unknown, why: Why::Lost });
    });
    core.plans(CLOSE, done());
    assert!(is_done(&client.call(close(2), soon())));
    assert_eq!(links(&mut core), 3);
}

/// Nobody who asks something now should pay for what happened to the link an hour ago.
#[test]
fn a_link_that_was_lost_long_ago_costs_nobody_an_answer() {
    let mut core = Core::new();
    let mut client = core.client();
    core.plans(CLOSE, done());
    let ended = json!({ "do": "end_link", "link": 3, "why": { "code": "queue_full", "message": "x" } });
    for (tab, line) in [(1, json!({ "do": "restart", "keeps_store": true })), (2, json!({ "do": "cuts" })), (3, ended)] {
        core.does(line);
        assert!(is_done(&client.call(close(tab), soon())), "{tab}");
    }
    assert_eq!((core.ran().len(), links(&mut core)), (3, 4));
    assert!(!core.asked().iter().any(|(_, name)| name == "request.outcome"));
}

/// Whether the reply was here before its link was lost, or comes again without its text.
#[test]
fn a_text_that_was_cut_off_is_said_to_be_lost() {
    let mut core = Core::new();
    let mut client = core.client();
    core.plans(COMPARE, text(&"long ".repeat(100_000)));
    for (cut, ran) in [(200_000, 1), (50, 3)] {
        core.does(json!({ "do": "cuts", "to_client": cut }));
        let Ok(Answer::Done(it)) = client.call_any(compare().into(), soon()) else { panic!() };
        assert_eq!((&it.text, core.ran().len()), (&LongText::Lost, ran));
        assert_eq!(it.whole(), None);
        // Asked anew, it is another request.
        assert!(matches!(client.call(compare(), soon()), Ok(Answer::Done(it)) if matches!(&it.text, LongText::Here(text) if text.len() == 500_000)));
        assert_eq!(core.ran().len(), ran + 1);
    }
}

#[test]
fn a_question_outlives_its_link() {
    let mut core = Core::new();
    let mut client = core.client();
    core.plans(CLOSE, done());
    core.does(json!({ "do": "ask_first", "command": CLOSE, "words": "x" }));
    let Ok(Answer::Asks(question)) = client.call(close(1), soon()) else { panic!() };
    core.does(json!({ "do": "cuts" }));
    let Ok(Answer::Asks(question)) = client.wait_on(question, in_ms(100)) else { panic!() };
    core.does(json!({ "do": "cuts" }));
    core.does(json!({ "do": "decide", "ask": question.ask, "yes": true }));
    assert!(is_done(&client.wait_on(question, soon())));
    // With the core its questions are gone, and nothing was done. That can still be said after other things were, which the
    // core has stored: they change something that is seen.
    let Ok(Answer::Asks(question)) = client.call(close(2), soon()) else { panic!() };
    core.does(json!({ "do": "ask_first", "command": CLOSE, "words": null }));
    core.does(json!({ "do": "plans", "command": CLOSE, "does": { "views": { "tabs": {} }, "then": done() } }));
    assert!((3..6).all(|tab| is_done(&client.call(close(tab), soon()))));
    core.does(json!({ "do": "restart", "keeps_store": true }));
    assert_eq!(client.wait_on(question, soon()).unwrap_err(), Unanswered { fate: Fate::NotRun, why: Why::Lost });
    assert_eq!(core.ran().len(), 4);
}

/// What each of its codes means for whoever is told (`message`, promise 6).
#[test]
fn a_core_that_ends_the_link_says_what_to_do_then() {
    let stops = ["switched_off", "unknown_token", "not_accepting", "client_outdated", "core_outdated", "not_deckhand", "bad_message", "hello_first", "too_large"];
    let comes_back = ["queue_full", "too_many_links", "timeout", "internal"];
    for (code, comes_back) in stops.iter().map(|code| (code, false)).chain(comes_back.iter().map(|code| (code, true))) {
        let mut core = Core::new();
        let mut client = core.client();
        core.plans(CLOSE, later());
        thread::scope(|scope| {
            let waits = scope.spawn(|| client.call(close(1), soon()));
            let request = core.next("runs")["request"].clone();
            core.does(json!({ "do": "end_link", "link": 1, "why": { "code": code, "message": "It is so." } }));
            core.does(json!({ "do": "finish", "request": request, "does": { "then": done() } }));
            let answer = waits.join().unwrap();
            let is_told = matches!(&answer, Err(it) if it.fate == Fate::Unknown && it.why.to_string() == "It is so.");
            assert!(if comes_back { is_done(&answer) } else { is_told }, "{code}: {answer:?}");
        });
        assert_eq!(client.over().is_some(), !comes_back, "{code}");
        // Nobody who isn't let in any more comes again, and this is all that is said from now on.
        core.plans(CLOSE, done());
        let next = client.call(close(2), soon());
        let is_told = matches!(&next, Err(it) if it.fate == Fate::NotRun && matches!(&it.why, Why::Refused(why) if why.message() == "It is so."));
        assert!(if comes_back { is_done(&next) } else { is_told }, "{code}: {next:?}");
        assert_eq!(links(&mut core), 1 + usize::from(comes_back), "{code}");
    }
}

/// Somebody who does something for each event hears of it before the next one, and doesn't have to ask the core for anything.
#[test]
fn whoever_is_let_in_no_more_can_know_it_before_the_next_event() {
    let mut core = Core::new();
    let mut client = core.client();
    client.listen(EventsSubscribe { only: None, session: None, project: None, harness: None, since: None }, soon()).unwrap();
    core.does(json!({ "do": "happens", "what": { "event": "core.tick" } }));
    assert_eq!(client.over(), None);
    core.does(json!({ "do": "end_link", "link": 1, "why": { "code": "switched_off", "message": "It is off." } }));
    let until = soon();
    let why = loop {
        assert!(std::time::Instant::now() < until);
        if let Some(why) = client.over() {
            break why;
        }
        thread::sleep(std::time::Duration::from_millis(1));
    };
    assert_eq!(why.to_string(), "It is off.");
    assert!(matches!(client.next_event(soon()), Ok(Some(Heard::Event(_)))), "it came before");
    assert_eq!(client.next_event(soon()), Err(why));
}

/// The run is somebody else's now. Whoever asks next begins a new one, and nobody can tell what became of the last call.
#[test]
fn a_run_that_is_taken_is_given_up() {
    let mut core = Core::new();
    let mut client = core.client();
    core.plans(CLOSE, later());
    thread::scope(|scope| {
        let waits = scope.spawn(|| client.call(close(1), soon()));
        core.next("runs");
        core.does(json!({ "do": "end_link", "link": 1, "why": { "code": "already_exists", "message": "x" } }));
        assert!(matches!(waits.join().unwrap(), Err(it) if it.fate == Fate::Unknown));
    });
    core.plans(CLOSE, done());
    assert!(is_done(&client.call(close(2), soon())));
    let run = |hello: &Value| serde_json::from_str::<Value>(hello["text"].as_str().unwrap()).unwrap()["run"]["id"].clone();
    let hellos: Vec<_> = core.all().iter().filter(|it| it["is"] == "said" && it["text"].as_str().unwrap().contains("\"hello\"")).map(run).collect();
    assert!(hellos.len() == 2 && hellos[0] != hellos[1], "{hellos:?}");
}

#[test]
fn a_core_that_doesnt_come_back_isnt_waited_for_longer_than_was_said() {
    let core = Core::new();
    let place = core.place();
    let mut client = Client::connect(place, soon()).unwrap();
    drop(core);
    let before = std::time::Instant::now();
    let gone = client.call(close(1), in_ms(300)).unwrap_err();
    assert!(gone.fate == Fate::NotRun && matches!(gone.why, Why::NotThere(_) | Why::Late), "{gone:?}");
    assert!(before.elapsed().as_secs() < 5);
    assert_eq!(client.next_event(in_ms(100)).ok().flatten(), None);
}
