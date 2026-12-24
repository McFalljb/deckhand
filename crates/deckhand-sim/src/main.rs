//! The simulator: cores, a holder and their clients on one thread, with simulated I/O, faults and a seed.
//!
//!   deckhand-sim stand-in     a core for the tests of its clients, over lines of JSON on stdin and stdout

mod agents;
mod domains;
mod holder;
mod stand_in;

use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<_> = std::env::args().skip(1).collect();
    match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["stand-in"] => stand_in::run(std::io::stdin().lock(), std::io::stdout()),
        _ => {
            eprintln!("deckhand-sim: stand-in, and the rest isn't written yet");
            return ExitCode::FAILURE;
        }
    }
    ExitCode::SUCCESS
}
