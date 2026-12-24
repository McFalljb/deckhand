//! `deckhand-core-serve`: the core as a program.

use std::process::ExitCode;

use deckhand_serve::command::{USAGE, Wish, obey};
use deckhand_serve::launch::system::System;

fn main() -> ExitCode {
    let Some(wish) = Wish::read(&std::env::args_os().skip(1).collect::<Vec<_>>()) else {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    };
    match System::here() {
        Ok(system) => obey(&wish, &system),
        Err(why) => {
            eprintln!("deckhand-core-serve: {why}");
            ExitCode::FAILURE
        }
    }
}
