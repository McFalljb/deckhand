//! `deckhand`, the command line: what agents and people type, hooks, the MCP server and the status line.
//!
//! | To find | Look in |
//! |---|---|
//! | one command, from its words to its exit code | [`run`] |
//! | the same command asked of the core, and a page of its answer | [`ask`] |
//! | files, the input, and the one way out | [`edge`] |
//! | `deckhand help` | [`help`] |
//! | what an answer looks like, a page at a time | [`show`] |
//! | a picture that the core has put into a file | [`pictures`] |
//! | `deckhand mcp`, which a harness runs | [`mcp`] |
//! | `deckhand hook`, which it runs when something happens in it | [`hooks`] |
//! | `deckhand statusline`, which Claude Code runs for its footer | [`statusline`] |
//!
//! Which commands there are is said in `deckhand_protocol::catalogue`, and nowhere here.

mod ask;
mod diagnostics;
mod edge;
mod help;
mod hooks;
mod mcp;
mod pictures;
mod run;
mod show;
mod statusline;

use std::{env, process::ExitCode};

fn main() -> ExitCode {
    let typed: Result<Vec<_>, _> = env::args_os().skip(1).map(std::ffi::OsString::into_string).collect();
    ExitCode::from(typed.map_or_else(
        |_| {
            edge::complain("deckhand: an argument isn't text in UTF-8.\n");
            run::USAGE
        },
        |typed| run::run(&typed),
    ))
}
