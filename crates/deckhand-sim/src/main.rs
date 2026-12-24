//! The simulator: cores, a holder and their clients on one thread, with simulated I/O, faults and a seed.
//!
//!   deckhand-sim --suite pr            20 seeds, each twice, and everything has to be reached
//!   deckhand-sim --steps 'STEP …'      just these, as a failure names them

mod agents;
mod domains;
mod holder;
mod lane;
mod plan;
mod run;

use std::{collections::BTreeMap, process::ExitCode};

fn main() -> ExitCode {
    let args: Vec<_> = std::env::args().skip(1).collect();
    plan::listen();
    let plans: Vec<Vec<plan::Step>> = match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["--suite", "pr"] => (0..20).map(plan::of_seed).collect(),
        ["--steps", steps] => match steps.split_whitespace().map(str::parse).collect() {
            Ok(steps) => vec![steps],
            Err(why) => return says(&why),
        },
        _ => return says("--suite pr, or --steps 'STEP …'"),
    };
    let mut reached = BTreeMap::<String, u64>::new();
    for steps in &plans {
        let (first, second) = match (plan::runs(steps), plan::runs(steps)) {
            (Ok(first), Ok(second)) => (first, second),
            (Err(broke), _) | (_, Err(broke)) => {
                let short: Vec<_> = plan::shorter(steps.clone(), &broke).iter().map(plan::Step::to_string).collect();
                return says(&format!("{}\n  at {}, {} steps of {}. Again: --steps '{}'", broke.why, broke.at, short.len(), steps.len(), short.join(" ")));
            }
        };
        if let Some((at, (one, other))) = first.trail.iter().zip(&second.trail).enumerate().find(|(_, (one, other))| one != other) {
            return says(&format!("the same steps differ at {at}: {one}, and then {other}"));
        }
        if first.said != second.said || first.trail.len() != second.trail.len() {
            return says("the same steps say something else the second time");
        }
        first.reached.into_iter().for_each(|(what, times)| *reached.entry(what).or_default() += times);
    }
    reached.iter().for_each(|(what, times)| println!("{times:>6}  {what}"));
    let all = domains::lanes().into_iter().flat_map(|lane| {
        let steps = lane.steps().into_iter().map(|(name, _)| format!("{}.{name}", lane.name()));
        steps.chain(lane.sometimes().iter().map(|it| it.to_string())).collect::<Vec<_>>()
    });
    let never: Vec<_> = all.filter(|what| !reached.contains_key(what)).collect();
    if plans.len() > 1 && !never.is_empty() {
        return says(&format!("never reached: {}", never.join(", ")));
    }
    ExitCode::SUCCESS
}
fn says(what: &str) -> ExitCode {
    eprintln!("deckhand-sim: {what}");
    ExitCode::FAILURE
}
