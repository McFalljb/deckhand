//! Losses, restarts and late answers in random orders. **Each request ends once, or is said to be unknown, and is never done
//! twice.** The judge reads what went over the wire and the engine's own list of what was done.

use std::{cell::RefCell, collections::BTreeMap, thread, time::Duration};

use deckhand_client::{Answer, Fate, Unanswered, Why};
use deckhand_protocol::{command::desk::Done, error::ErrorCode};
use proptest::{
    prelude::*,
    test_runner::{Config, TestRunner},
};
use serde_json::{Value, json};

use crate::rig::{CLOSE, Core, close, done, in_ms};

#[derive(Debug, Clone, Copy, PartialEq)]
enum Does {
    AtOnce,
    Refuses,
    /// `did`: something of it is done before the rest.
    Later {
        did: bool,
        ends: bool,
    },
}
#[derive(Debug, Clone, Copy, PartialEq)]
enum Loss {
    /// After so many more bytes of the client's.
    OnTheWay(usize),
    /// After so many more bytes of the core's.
    OnTheWayBack(usize),
    /// By the core, while it does the command.
    Ended,
    Restart {
        keeps_store: bool,
    },
}
#[derive(Debug, Clone)]
struct Step {
    does: Does,
    /// One after the other: the next once the last has happened.
    losses: Vec<Loss>,
}

fn step() -> impl Strategy<Value = Step> {
    let does = prop_oneof![3 => Just(Does::AtOnce), 1 => Just(Does::Refuses), 3 => (any::<bool>(), prop::bool::weighted(0.8)).prop_map(|(did, ends)| Does::Later { did, ends })];
    // (a command has some 150 bytes, an answer as many, and a welcome a few thousand)
    let loss = prop_oneof![
        2 => (0..300usize).prop_map(Loss::OnTheWay),
        3 => prop_oneof![0..400usize, 0..8000usize].prop_map(Loss::OnTheWayBack),
        1 => Just(Loss::Ended),
        2 => any::<bool>().prop_map(|keeps_store| Loss::Restart { keeps_store }),
    ];
    (does, prop::collection::vec(loss, 0..3)).prop_map(|(does, losses)| Step { does, losses })
}

fn happens(core: &mut Core, loss: Option<Loss>) {
    match loss {
        Some(Loss::OnTheWay(bytes)) => core.says(&json!({ "do": "cuts", "from_client": bytes })),
        Some(Loss::OnTheWayBack(bytes)) => core.says(&json!({ "do": "cuts", "to_client": bytes })),
        Some(Loss::Ended) => {
            let link = core.said.iter().filter(|it| it["is"] == "opened").count();
            core.says(&json!({ "do": "end_link", "link": link, "why": { "code": "queue_full", "message": "x" } }));
        }
        Some(Loss::Restart { keeps_store }) => core.says(&json!({ "do": "restart", "keeps_store": keeps_store })),
        None => {}
    }
}
type Ended = Result<Answer<Done>, Unanswered>;

fn plays(steps: &[Step]) -> (Core, Vec<Ended>) {
    let mut core = Core::new();
    core.is_wild = true;
    let mut client = core.client();
    let mut all = vec![];
    for (tab, step) in (1..).zip(steps) {
        let then = match step.does {
            Does::AtOnce => done(),
            Does::Refuses => json!({ "how": "refused", "refusal": { "code": "busy", "message": "No." } }),
            Does::Later { did, .. } => json!({ "how": "later", "did": did }),
        };
        let views = if step.does == Does::AtOnce { json!({ "tabs": {} }) } else { json!({}) };
        core.does(json!({ "do": "plans", "command": CLOSE, "does": { "views": views, "then": then } }));
        // (a cut that the last command had too few bytes for isn't this one's)
        core.says(&json!({ "do": "cuts", "to_client": u32::MAX }));
        let mut losses = step.losses.iter().copied();
        // (a core is started anew, or ends a link, while it does something. A cut waits for its bytes)
        let is_cut = |loss: &Loss| matches!(loss, Loss::OnTheWay(_) | Loss::OnTheWayBack(_));
        let mut next = losses.next();
        if next.as_ref().is_some_and(is_cut) {
            happens(&mut core, next.take());
            next = losses.next();
        }
        core.does(json!({ "do": "time", "now": 0 }));
        let until = if matches!(step.does, Does::Later { ends: false, .. }) { in_ms(60) } else { in_ms(5000) };
        let ended = thread::scope(|scope| {
            let call = scope.spawn(|| client.call(close(tab), until));
            while !call.is_finished() {
                let Some(line) = core.hears_within(Duration::from_millis(5)) else { continue };
                let is = line["is"].as_str().unwrap();
                if is == "runs" && !next.as_ref().is_some_and(is_cut) || matches!(is, "lost" | "ended") {
                    happens(&mut core, next.take());
                    next = losses.next();
                }
                if is == "runs" && matches!(step.does, Does::Later { ends: true, .. }) {
                    core.says(&json!({ "do": "finish", "request": line["request"], "does": { "views": { "tabs": {} }, "then": done() } }));
                }
            }
            call.join().unwrap()
        });
        all.push(ended);
    }
    (core, all)
}

/// What it says of a call, if that is true.
fn judge(step: &Step, ended: &Ended, sent: usize, ran: usize) -> Result<&'static str, String> {
    let was_restarted = step.losses.iter().any(|loss| matches!(loss, Loss::Restart { .. }));
    let was_lost = !step.losses.is_empty();
    // (of one that did nothing yet, the next core says that it never ran, and that is so)
    let left_something = !matches!(step.does, Does::Refuses | Does::Later { did: false, .. });
    let (what, is_true) = match ended {
        Ok(Answer::Done(_)) if was_lost => ("done, and its link was lost", ran == 1 && matches!(step.does, Does::AtOnce | Does::Later { ends: true, .. })),
        Ok(Answer::Done(_)) => ("done", ran == 1 && matches!(step.does, Does::AtOnce | Does::Later { ends: true, .. })),
        Ok(Answer::Refused(refusal)) => ("refused", ran == 1 && step.does == Does::Refuses && refusal.code() == ErrorCode::Busy),
        Ok(Answer::Asks(_)) => ("asks", false),
        Err(Unanswered { fate: Fate::NotRun, .. }) if ran == 1 => ("undone", was_restarted && !left_something),
        Err(Unanswered { fate: Fate::NotRun, .. }) => ("not run", ran == 0),
        Err(Unanswered { fate: Fate::Stopped, why }) => ("stopped", *why == Why::Late && matches!(step.does, Does::Later { .. })),
        Err(Unanswered { fate: Fate::Done, .. }) => ("answer lost", ran == 1 && was_restarted),
        Err(Unanswered { fate: Fate::Unknown, .. }) => ("unknown", was_restarted || step.losses.len() > 1 || matches!(step.does, Does::Later { .. }) && was_lost),
    };
    let is_plain = match ended {
        Err(Unanswered { why: Why::Nonsense(_) | Why::Stranger(_) | Why::NoToken, .. }) => false,
        // (else it waited for what had come)
        Err(Unanswered { why: Why::Late, .. }) => matches!(step.does, Does::Later { ends: false, .. }),
        _ => true,
    };
    if is_true && is_plain && ran <= sent && sent <= 1 { Ok(what) } else { Err(format!("{what}, sent {sent} and ran {ran}")) }
}

#[test]
fn each_ends_once_and_nothing_is_done_twice() {
    let seen = RefCell::new(BTreeMap::<&str, u32>::new());
    let mut runner = TestRunner::new(Config { cases: 150, max_shrink_iters: 60, failure_persistence: None, ..Config::default() });
    let checked = runner.run(&prop::collection::vec(step(), 1..6), |steps| {
        let (mut core, all) = plays(&steps);
        let tab = |command: &Value| command["tab"].as_str().map(str::to_owned);
        let said: Vec<Value> = core.all().iter().filter(|it| it["is"] == "said").map(|it| serde_json::from_str(it["text"].as_str().unwrap()).unwrap()).collect();
        let sent: Vec<_> = said.iter().filter_map(|it| tab(&it["command"])).collect();
        let ran: Vec<_> = core.said.iter().filter(|it| it["is"] == "runs").filter_map(|it| tab(&it["command"])).collect();
        for (n, (step, ended)) in (1..).zip(steps.iter().zip(&all)) {
            let count = |all: &[String]| all.iter().filter(|tab| **tab == format!("tab_{n}")).count();
            match judge(step, ended, count(&sent), count(&ran)) {
                Ok(what) => *seen.borrow_mut().entry(what).or_default() += 1,
                Err(why) => {
                    let said: Vec<_> = core.said.iter().map(|it| it.to_string().chars().take(300).collect::<String>()).collect();
                    return Err(TestCaseError::fail(format!("command {n}: {why}\n{ended:?}\n{said:#?}")));
                }
            }
        }
        Ok(())
    });
    checked.unwrap_or_else(|why| panic!("{why}"));
    let seen = seen.into_inner();
    let wanted = ["done", "done, and its link was lost", "refused", "not run", "undone", "stopped", "unknown"];
    assert!(wanted.iter().all(|what| seen.contains_key(what)), "it went through all of it: {seen:?}");
    println!("{seen:?}");
}
