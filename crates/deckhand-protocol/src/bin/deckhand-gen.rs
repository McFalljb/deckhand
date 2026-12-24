//! Writes every file generated from the protocol; `--check` fails if one is missing, changed or nobody's.
//!
//!     cargo run -p deckhand-protocol --features export --bin deckhand-gen [-- --check]

use std::{env, io, path::Path, process::ExitCode};

use deckhand_protocol::r#gen::{make, stale, write};

fn main() -> ExitCode {
    let check = match env::args().skip(1).collect::<Vec<_>>().iter().map(String::as_str).collect::<Vec<_>>()[..] {
        [] => false,
        ["--check"] => true,
        _ => {
            eprintln!("usage: deckhand-gen [--check]");
            return ExitCode::from(2);
        }
    };
    let folders = match make() {
        Ok(folders) => folders,
        Err(problems) => {
            problems.iter().for_each(|problem| eprintln!("deckhand-gen: the catalogue: {problem}"));
            return ExitCode::FAILURE;
        }
    };
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let left = || -> io::Result<_> {
        let mut left = vec![];
        for (folder, files) in &folders {
            let folder = root.join(folder);
            if !check {
                write(&folder, files)?;
            }
            left.extend(stale(&folder, files)?);
        }
        Ok(left)
    };
    match left() {
        Ok(left) if left.is_empty() => ExitCode::SUCCESS,
        Ok(left) => {
            left.iter().for_each(|file| eprintln!("deckhand-gen: {} isn't what the protocol makes", file.display()));
            eprintln!("deckhand-gen: {}", if check { "change the types in crates/deckhand-protocol and run it without --check" } else { "nobody makes these any more: delete them" });
            ExitCode::FAILURE
        }
        Err(why) => {
            eprintln!("deckhand-gen: {why}");
            ExitCode::FAILURE
        }
    }
}
