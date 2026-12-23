//! Writes every file generated from the protocol; `--check` fails if one is stale.
//!
//!     cargo run -p deckhand-protocol --features export --bin deckhand-gen [-- --check]

use std::{env, path::Path, process::ExitCode};

use deckhand_protocol::r#gen::{FOLDER, stale, write};

fn main() -> ExitCode {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").join(FOLDER);
    let done = match env::args().skip(1).collect::<Vec<_>>().iter().map(String::as_str).collect::<Vec<_>>()[..] {
        [] => write(&folder).map(|()| vec![]),
        ["--check"] => stale(&folder),
        _ => {
            eprintln!("usage: deckhand-gen [--check]");
            return ExitCode::from(2);
        }
    };
    match done {
        Ok(stale) if stale.is_empty() => ExitCode::SUCCESS,
        Ok(stale) => {
            stale.iter().for_each(|file| eprintln!("deckhand-gen: {} isn't what the protocol makes", file.display()));
            eprintln!("deckhand-gen: change the types in crates/deckhand-protocol and run it without --check");
            ExitCode::FAILURE
        }
        Err(why) => {
            eprintln!("deckhand-gen: {why}");
            ExitCode::FAILURE
        }
    }
}
