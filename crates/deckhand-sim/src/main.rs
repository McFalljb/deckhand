//! The simulator: cores, a holder and their clients on one thread, with simulated I/O, faults and a seed.
//!
//!   deckhand-sim --suite pr                         what a pull request has to pass: the tests of this crate
//!   deckhand-sim --suite nightly --seed N           other runs from seed N on, for 30 minutes. How many: --minutes N
//!                                                   and --threads N
//!   deckhand-sim --seed N [--trace]                 one run, and with `--trace` all that happens in it
//!   deckhand-sim --steps 'STEP …' [--trace]         just these steps, as a failure names them
//!   deckhand-sim stand-in     a core for the tests of its clients, over lines of JSON on stdin and stdout

mod agents;
mod book;
mod domains;
mod holder;
mod judge;
mod lane;
mod plan;
mod run;
mod stand_in;
mod suite;

use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<_> = std::env::args().skip(1).collect();
    match does(&args.iter().map(String::as_str).collect::<Vec<_>>()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(why) => {
            eprintln!("deckhand-sim: {why}");
            ExitCode::FAILURE
        }
    }
}
fn does(args: &[&str]) -> Result<(), String> {
    match args {
        ["stand-in"] => {
            stand_in::run();
            Ok(())
        }
        ["--suite", "pr"] => suite::pr(),
        ["--suite", "nightly", rest @ ..] => {
            let (mut seed, mut minutes, mut threads) = (0, 30, suite::threads() as u64);
            for pair in rest.chunks(2) {
                match pair {
                    ["--seed", n] => seed = number(n)?,
                    ["--minutes", n] => minutes = number(n)?,
                    ["--threads", n] => threads = number(n)?,
                    other => return Err(format!("what is {other:?}?")),
                }
            }
            suite::nightly(seed, minutes, threads as usize)
        }
        ["--seed", seed, rest @ ..] => one(&plan::mixed(number(seed)?), rest),
        ["--steps", steps, rest @ ..] => one(&plan::read(steps)?, rest),
        _ => Err("--suite pr · --suite nightly --seed N · --seed N [--trace] · --steps 'STEP …' [--trace] · stand-in".into()),
    }
}
fn one(steps: &[plan::Step], rest: &[&str]) -> Result<(), String> {
    let ran = plan::runs(steps, rest == ["--trace"], |_| ()).map_err(|broke| format!("{}\n  at {}", broke.why, broke.at))?;
    ran.reached.iter().for_each(|(what, times)| println!("{times:>8}  {what}"));
    Ok(())
}
fn number(text: &str) -> Result<u64, String> {
    text.parse().map_err(|_| format!("{text} isn't a number"))
}
