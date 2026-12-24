//! The simulator: cores, a holder and their clients on one thread, with simulated I/O, faults and a seed.

mod agents;
mod domains;
mod holder;
#[allow(dead_code, reason = "the program that speaks these lines follows")]
mod stand_in;

use std::process::ExitCode;

fn main() -> ExitCode {
    eprintln!("deckhand-sim: not written yet");
    ExitCode::FAILURE
}
