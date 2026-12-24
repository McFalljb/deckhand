//! How long it takes. Not a check: a machine that is busy has no fault. `cargo nextest run --release -p deckhand-client
//! --run-ignored only speed --no-capture`

use std::time::{Duration, Instant};

use deckhand_client::Answer;

use crate::rig::{CLOSE, Core, close, done, soon};

fn half(mut all: Vec<Duration>) -> [Duration; 2] {
    all.sort_unstable();
    [all[all.len() / 2], all[all.len() * 95 / 100]]
}

#[test]
#[ignore = "it only measures"]
fn speed() {
    let mut core = Core::new();
    core.plans(CLOSE, done());
    let mut client = core.client();
    let mut calls = vec![];
    for tab in 1..=2000 {
        let before = Instant::now();
        assert!(matches!(client.call(close(tab), soon()), Ok(Answer::Done(_))));
        calls.push(before.elapsed());
    }
    let mut hellos = vec![];
    for tab in 1..=500 {
        let before = Instant::now();
        assert!(matches!(core.client().call(close(tab), soon()), Ok(Answer::Done(_))));
        hellos.push(before.elapsed());
    }
    println!("a call on a ready link (median, 95 of 100): {:?}\nhello and one call: {:?}", half(calls), half(hellos));
}
