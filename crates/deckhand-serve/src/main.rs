//! `deckhand-core-serve`: the core as a program.

use std::process::ExitCode;

use deckhand_serve::command::{USAGE, Wish, obey};
use deckhand_serve::launch::system::System;

const _: () = assert!(cfg!(debug_assertions) || !deckhand_core::HAS_TESTING, "the world made up for tests is never in a program that is released");

fn main() -> ExitCode {
    let Some(wish) = Wish::read(&std::env::args_os().skip(1).collect::<Vec<_>>()) else {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    };
    obey(&wish, &System::here())
}
