//! `deckhand-plugin-host`: plugins' workers and `deckhand do`, each in a sandbox.

#[cfg(panic = "abort")]
compile_error!("deckhand-plugin-host catches panics, so it can't be built with panic = \"abort\" (the profile `release-cli` is the CLI's)");

mod run_do;
mod sandbox;
mod worker;

use std::process::ExitCode;

fn main() -> ExitCode {
    eprintln!("deckhand-plugin-host: not written yet");
    ExitCode::FAILURE
}
