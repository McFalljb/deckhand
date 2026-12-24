//! Writes every file generated from the protocol; `--check` fails if one is stale.
//!
//!     cargo run -p deckhand-protocol --features export --bin deckhand-gen [-- --check]

use std::{env, io, path::Path, process::ExitCode};

use deckhand_protocol::r#gen::{FOLDER, catalogue, differing, smt, stale, write, write_these};

fn main() -> ExitCode {
    // Agents read what is made of it, so nothing is made of one that is wrong.
    let problems = catalogue::problems();
    if !problems.is_empty() {
        problems.iter().for_each(|problem| eprintln!("deckhand-gen: the catalogue: {problem}"));
        return ExitCode::FAILURE;
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let (folder, proofs) = (root.join(FOLDER), root.join(smt::FOLDER));
    let all_stale = || -> io::Result<_> { Ok([stale(&folder)?, differing(&proofs, &smt::files())?].concat()) };
    let done = match env::args().skip(1).collect::<Vec<_>>().iter().map(String::as_str).collect::<Vec<_>>()[..] {
        [] => write(&folder).and_then(|()| write_these(&proofs, &smt::files())).map(|()| vec![]),
        ["--check"] => all_stale(),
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
