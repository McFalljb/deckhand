//! `deckhand-plugin-host`: plugins' workers and `deckhand do`, each in a sandbox.
//!
//! ```text
//! deckhand-plugin-host              runs workers. The core starts it, and says which on standard input (`HostSettings`)
//! deckhand-plugin-host check FILE   whether FILE, or standard input for `-`, can be a worker: it parses, and imports nothing.
//!                                   Nothing of it runs. If not, 1, and why on standard error
//! deckhand-plugin-host do FILE …    runs one script for whoever calls it: `deckhand do` (`run_do`)
//! ```

#[cfg(panic = "abort")]
compile_error!("deckhand-plugin-host catches panics, so it can't be built with panic = \"abort\" (the profile `release-cli` is the CLI's)");

mod ask;
mod log;
mod run_do;
mod sandbox;
mod source;
mod worker;

use std::{env, ffi::OsString, io::stdin, path::Path, process::ExitCode};

use deckhand_protocol::limits::WORKER_SOURCE_BYTES_MAX;

fn main() -> ExitCode {
    let args: Vec<OsString> = env::args_os().skip(1).collect();
    match &args[..] {
        [] => worker::run(),
        [check, file] if check == "check" => match checks(file.as_ref()) {
            Ok(()) => ExitCode::SUCCESS,
            Err(why) => {
                eprintln!("{why}");
                ExitCode::FAILURE
            }
        },
        [word, words @ ..] if word == "do" => run_do::run(words),
        _ => {
            eprintln!("usage: deckhand-plugin-host\n       deckhand-plugin-host check FILE|-\n       deckhand-plugin-host do FILE [FLAGS] [-- ARGS…]");
            ExitCode::from(2)
        }
    }
}

fn checks(file: &Path) -> Result<(), String> {
    let source = if file == "-" { source::read(stdin(), WORKER_SOURCE_BYTES_MAX) } else { source::read_file(file, WORKER_SOURCE_BYTES_MAX) }?;
    let source = source::text(source)?;
    if source.is_empty() {
        return Err("it is empty".into());
    }
    sandbox::check_syntax(&source, "worker/main.js")
}
