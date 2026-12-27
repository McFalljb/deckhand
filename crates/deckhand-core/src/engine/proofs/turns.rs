//! What a turn costs the loop, in a release build: `cargo nextest run --release --run-ignored only --no-capture -p deckhand-core --lib
//! what_turns_cost`. (docs/plans/rust-core-engine.md, *What it costs*, has what it said.)

use std::time::Instant;

use super::*;

#[test]
#[ignore = "it measures, and says nothing in a debug build"]
fn what_turns_cost() {
    fn says(what: &str, mut took: Vec<u64>) {
        let sum: u64 = took.iter().sum();
        took.sort_unstable();
        println!("TURN {what}: median {} ns, a tenth takes over {} ns, mean {} ns", took[took.len() / 2], took[took.len() * 9 / 10], sum / took.len() as u64);
    }
    const TIMES: u64 = 20_000;
    let mut desk = Desk::new();
    let mut window = desk.window();
    let mut agent = desk.agent(1, Level::Free);
    let nothing = |desk: &mut Desk| {
        (0..TIMES)
            .map(|_| {
                let began = Instant::now();
                desk.core.turn(Event::Deadline).unwrap();
                began.elapsed().as_nanos() as u64
            })
            .collect::<Vec<_>>()
    };
    says("nothing is due", nothing(&mut desk));
    let first = desk.runs(&mut agent, "set k 0");
    desk.hears(&mut agent);
    for round in ["fresh", "after 40,000 more"] {
        let (mut sets, mut asks) = (vec![], vec![]);
        for n in 0..TIMES {
            for (who, command, took) in [(&mut window, a_script(&format!("set k {n}")), &mut sets), (&mut agent, RequestOutcome { request: first }.into(), &mut asks)] {
                let (link, bytes) = (who.link, write(&ClientMessage::Command(who.request(command))));
                let began = Instant::now();
                desk.core.turn(Event::Said { link, bytes }).unwrap();
                took.push(began.elapsed().as_nanos() as u64);
                desk.hears(who);
            }
        }
        says(&format!("the window changes something, {round}"), sets);
        says(&format!("an agent asks something, {round}"), asks);
    }
    says("nothing is due, at the end", nothing(&mut desk));
}
