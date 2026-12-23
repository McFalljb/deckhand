//! The simulator: cores, a holder and their clients on one thread, with simulated I/O, faults and a seed.

mod agents;
mod domains;
mod holder;

use std::process::ExitCode;

fn main() -> ExitCode {
    eprintln!("deckhand-sim: not written yet");
    ExitCode::FAILURE
}
