//! `deckhand-core`: the session holder as a program. Here its arguments are read, and nothing else.

mod args;
#[cfg(target_os = "macos")]
mod relaunch;
mod world;

use std::process::ExitCode;

use args::{How, Wish};

fn main() -> ExitCode {
    let args: Vec<_> = std::env::args().skip(1).collect();
    match args::read(&args) {
        Some(Wish::Hold { run_dir, data_dir, how }) => match how {
            How::Resume { socket, keeper } => world::hold::resume(socket, keeper, run_dir, data_dir),
            How::Try { socket } => world::hold::try_to_resume(socket, run_dir, data_dir),
            How::Begin { again: _again } => {
                #[cfg(target_os = "macos")]
                if !_again {
                    world::begin_again(args::AGAIN);
                }
                world::hold::begin(run_dir, data_dir)
            }
        },
        Some(Wish::WriteLog { key, run_dir, data_dir, log }) => world::write_log(key, run_dir, data_dir, log),
        Some(Wish::Check(about)) => world::check_for_a_holder(about).unwrap_or_else(usage),
        #[cfg(target_os = "macos")]
        Some(Wish::Relaunch(it)) => relaunch::relaunch(&it),
        None => usage(),
    }
}

fn usage() -> ExitCode {
    eprintln!("{}", args::USAGE);
    ExitCode::from(2)
}
