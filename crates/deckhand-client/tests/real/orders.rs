//! Losses, restarts and late answers in random orders. **Each request ends once, or is said to be unknown, and is never done
//! twice.** The judge reads what went over the wire and the engine's own list of what was done.

use std::{
    cell::RefCell,
    collections::BTreeMap,
    iter::{self, Peekable},
    mem,
    slice::Iter,
    thread,
    time::Duration,
};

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

/// Those that are left of a step.
type Left<'a> = Peekable<Iter<'a, Loss>>;
/// A cut waits for its bytes. (A core is started anew, or ends a link, while it does something.)
fn is_cut(loss: &Loss) -> bool {
    matches!(loss, Loss::OnTheWay(_) | Loss::OnTheWayBack(_))
}
/// The next one happens. Cuts that follow each other are said at once: a client can be back before the test hears of the first.
/// How many links are cut by that.
fn happens(core: &mut Core, losses: &mut Left<'_>) -> usize {
    let cuts: Vec<_> = iter::from_fn(|| losses.next_if(|loss| is_cut(loss))).collect();
    if !cuts.is_empty() {
        let all = cuts.iter().rfold(Value::Null, |then, loss| match loss {
            Loss::OnTheWay(bytes) => json!({ "do": "cuts", "from_client": bytes, "then": then }),
            Loss::OnTheWayBack(bytes) => json!({ "do": "cuts", "to_client": bytes, "then": then }),
            other => unreachable!("{other:?} is no cut"),
        });
        core.says(&all);
        return cuts.len();
    }
    match losses.next() {
        Some(Loss::Ended) => {
            let link = core.said.iter().filter(|it| it["is"] == "opened").count();
            core.says(&json!({ "do": "end_link", "link": link, "why": { "code": "queue_full", "message": "x" } }));
        }
        Some(Loss::Restart { keeps_store }) => core.says(&json!({ "do": "restart", "keeps_store": keeps_store })),
        _ => {}
    }
    0
}
type Ended = Result<Answer<Done>, Unanswered>;

/// What really became of the links, as the bridge says it.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Lost {
    OnTheWay,
    OnTheWayBack,
    ByTheCore,
    WithTheCore,
    /// The next welcome was from another run of the core, or from one with another store.
    TheRun,
    TheStore,
}
/// Of the lines from `from` on. `known`: which core the client knew then. (A welcome before that can have been cut off.)
fn losses(said: &[Value], from: usize, known: &[Value; 2]) -> Vec<Lost> {
    let message = |it: &Value, kind: &str| (it["is"] == "message").then(|| serde_json::from_str::<Value>(it["text"].as_str().unwrap()).unwrap()).filter(|it| it["type"] == kind);
    let is_refused = |link: &Value| said.iter().any(|it| it["link"] == *link && message(it, "refused").is_some());
    let core = |it: &Value| message(it, "welcome").map(|it| [&it["core"]["machine"], &it["core"]["epoch"]].map(Value::clone));
    let mut last = known.clone();
    let loss = |it: &Value| match (it["is"].as_str()?, it["way"].as_str()) {
        ("lost", Some("from_client")) => Some(Lost::OnTheWay),
        ("lost", Some("to_client")) => Some(Lost::OnTheWayBack),
        ("ended", _) if is_refused(&it["link"]) => Some(Lost::ByTheCore),
        ("ended", _) => Some(Lost::WithTheCore),
        _ => {
            let new = core(it)?;
            let old = mem::replace(&mut last, new.clone());
            (old != new).then_some(if old[0] == new[0] { Lost::TheRun } else { Lost::TheStore })
        }
    };
    said[from..].iter().filter_map(loss).collect()
}

struct Played {
    /// What its caller was told.
    ended: Ended,
    /// What became of the links meanwhile.
    lost: Vec<Lost>,
    /// It was done, and to its end: a core that is started anew before that knows of none.
    is_over: bool,
}
/// How each command ended. `gives_up`: when its caller does so with one that never ends, in ms.
fn plays(steps: &[Step], gives_up: u64) -> (Core, Vec<Played>) {
    let mut core = Core::new();
    core.is_wild = true;
    let mut client = core.client();
    let (mut all, mut began, mut finishes) = (vec![], vec![], vec![]);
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
        let mut losses = step.losses.iter().peekable();
        let mut cuts = if losses.peek().is_some_and(|loss| is_cut(loss)) { happens(&mut core, &mut losses) } else { 0 };
        core.does(json!({ "do": "time", "now": 0 }));
        let known = serde_json::to_value(&client.welcome().core).unwrap();
        began.push((core.said.len(), [&known["machine"], &known["epoch"]].map(Value::clone)));
        let mut finish = None;
        let until = if matches!(step.does, Does::Later { ends: false, .. }) { in_ms(gives_up) } else { in_ms(5000) };
        let ended = thread::scope(|scope| {
            let call = scope.spawn(|| client.call(close(tab), until));
            while !call.is_finished() {
                let Some(line) = core.hears_within(Duration::from_millis(5)) else { continue };
                let is = line["is"].as_str().unwrap();
                cuts = cuts.saturating_sub(usize::from(is == "lost"));
                if cuts == 0 && (matches!(is, "lost" | "ended") || is == "runs" && !losses.peek().is_some_and(|loss| is_cut(loss))) {
                    cuts = happens(&mut core, &mut losses);
                }
                if is == "runs" && matches!(step.does, Does::Later { ends: true, .. }) {
                    finish = Some(core.told);
                    core.says(&json!({ "do": "finish", "request": line["request"], "does": { "views": { "tabs": {} }, "then": done() } }));
                }
            }
            call.join().unwrap()
        });
        if matches!(ended, Err(Unanswered { why: Why::AnotherCore, .. })) {
            core.does(json!({ "do": "cuts", "to_client": u32::MAX }));
            client = core.client();
        }
        all.push(ended);
        finishes.push(finish);
    }
    let ends = began.iter().skip(1).map(|(to, _)| *to).chain([core.all().len()]);
    let lost: Vec<_> = began.iter().zip(ends).map(|((from, known), to)| losses(&core.said[..to], *from, known)).collect();
    core.all();
    let over = steps.iter().zip(finishes).map(|(step, finish)| step.does == Does::AtOnce || finish.is_some_and(|line| core.did(line)));
    let played = all.into_iter().zip(lost).zip(over.collect::<Vec<_>>()).map(|((ended, lost), is_over)| Played { ended, lost, is_over });
    (core, played.collect())
}

/// What it says of a call, if that is true.
fn judge(step: &Step, Played { ended, lost, is_over }: &Played, sent: usize, ran: usize) -> Result<&'static str, String> {
    let was_restarted = [Lost::WithTheCore, Lost::TheRun, Lost::TheStore].iter().any(|it| lost.contains(it));
    let was_lost = !lost.is_empty();
    // (of one that did nothing yet, the next core says that it never ran, and that is so)
    let left_something = !matches!(step.does, Does::Refuses | Does::Later { did: false, .. });
    let (what, is_true) = match ended {
        Ok(Answer::Done(_)) if was_lost => ("done, and its link was lost", ran == 1 && *is_over),
        Ok(Answer::Done(_)) => ("done", ran == 1 && *is_over),
        Ok(Answer::Refused(refusal)) => ("refused", ran == 1 && step.does == Does::Refuses && refusal.code() == ErrorCode::Busy),
        Ok(Answer::Asks(_)) => ("asks", false),
        Err(Unanswered { fate: Fate::NotRun, .. }) if ran == 1 => ("undone", was_restarted && !left_something),
        Err(Unanswered { fate: Fate::NotRun, .. }) => ("not run", ran == 0),
        Err(Unanswered { fate: Fate::Stopped, why }) => ("stopped", *why == Why::Late && matches!(step.does, Does::Later { .. })),
        Err(Unanswered { fate: Fate::Done, .. }) => ("answer lost", ran == 1 && was_restarted && *is_over),
        Err(Unanswered { fate: Fate::Unknown, .. }) => ("unknown", was_restarted || lost.len() > 1 || matches!(step.does, Does::Later { .. }) && was_lost),
    };
    let is_plain = match ended {
        Err(Unanswered { why: Why::AnotherCore, .. }) => lost.contains(&Lost::TheStore),
        Err(Unanswered { why: Why::Nonsense(_) | Why::Stranger(_) | Why::NoToken, .. }) => false,
        // (else it waited for what had come)
        Err(Unanswered { why: Why::Late, .. }) => matches!(step.does, Does::Later { ends: false, .. }),
        _ => true,
    };
    if is_true && is_plain && ran <= sent && sent <= 1 { Ok(what) } else { Err(format!("{what}, sent {sent} and ran {ran}")) }
}

/// What it says of each command.
fn check(steps: &[Step], gives_up: u64) -> Result<Vec<(&'static str, Vec<Lost>)>, String> {
    let (mut core, all) = plays(steps, gives_up);
    let tab = |command: &Value| command["tab"].as_str().map(str::to_owned);
    let said: Vec<Value> = core.all().iter().filter(|it| it["is"] == "said").map(|it| serde_json::from_str(it["text"].as_str().unwrap()).unwrap()).collect();
    let sent: Vec<_> = said.iter().filter_map(|it| tab(&it["command"])).collect();
    let ran: Vec<_> = core.said.iter().filter(|it| it["is"] == "runs").filter_map(|it| tab(&it["command"])).collect();
    let each = (1..).zip(steps.iter().zip(all)).map(|(n, (step, played))| {
        let count = |all: &[String]| all.iter().filter(|tab| **tab == format!("tab_{n}")).count();
        let what = judge(step, &played, count(&sent), count(&ran)).map_err(|why| {
            let said: Vec<_> = core.said.iter().map(|it| it.to_string().chars().take(300).collect::<String>()).collect();
            format!("command {n}: {why}\n{:?}\n{said:#?}", played.ended)
        })?;
        Ok((what, played.lost))
    });
    each.collect()
}

/// Each kind of loss, where it is sure to meet the command, and each end.
#[test]
fn whatever_is_lost_it_ends_as_it_has_to() {
    let later = |did| Does::Later { did, ends: true };
    let cases = [
        (Does::AtOnce, vec![], "done", vec![]),
        (Does::Refuses, vec![], "refused", vec![]),
        (Does::Later { did: true, ends: false }, vec![], "stopped", vec![]),
        (Does::AtOnce, vec![Loss::OnTheWay(40)], "not run", vec![Lost::OnTheWay]),
        (Does::AtOnce, vec![Loss::OnTheWayBack(40)], "done, and its link was lost", vec![Lost::OnTheWayBack]),
        // (the second one hits a welcome: it goes on trying)
        (Does::AtOnce, vec![Loss::OnTheWayBack(40), Loss::OnTheWayBack(40)], "done, and its link was lost", vec![Lost::OnTheWayBack; 2]),
        (later(true), vec![Loss::Ended], "done, and its link was lost", vec![Lost::ByTheCore]),
        (later(true), vec![Loss::Restart { keeps_store: true }], "unknown", vec![Lost::WithTheCore, Lost::TheRun]),
        (later(false), vec![Loss::Restart { keeps_store: true }], "undone", vec![Lost::WithTheCore, Lost::TheRun]),
        (later(false), vec![Loss::Restart { keeps_store: false }], "unknown", vec![Lost::WithTheCore, Lost::TheStore]),
    ];
    for (does, losses, what, lost) in cases {
        let step = Step { does, losses };
        // (time enough that it surely left, on a busy machine too)
        assert_eq!(check(std::slice::from_ref(&step), 600).unwrap_or_else(|why| panic!("{why}")), [(what, lost)], "{step:?}");
    }
}

#[test]
fn each_ends_once_and_nothing_is_done_twice() {
    any_orders(12);
}
#[test]
#[ignore = "the same for long: many more of them"]
fn each_ends_once_and_nothing_is_done_twice_at_length() {
    any_orders(400);
}
fn any_orders(cases: u32) {
    let seen = RefCell::new(BTreeMap::<String, u32>::new());
    let mut runner = TestRunner::new(Config { cases, max_shrink_iters: 60, failure_persistence: None, ..Config::default() });
    let checked = runner.run(&prop::collection::vec(step(), 1..6), |steps| {
        for (what, lost) in check(&steps, 60).map_err(TestCaseError::fail)? {
            lost.iter().map(|it| format!("{it:?}")).chain([what.into()]).for_each(|it| *seen.borrow_mut().entry(it).or_default() += 1);
        }
        Ok(())
    });
    checked.unwrap_or_else(|why| panic!("{why}"));
    println!("{:?}", seen.into_inner());
}
