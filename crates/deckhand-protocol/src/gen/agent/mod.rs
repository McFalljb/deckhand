//! What agents get, as files: each harness's tools, what to do about each refusal, and the command reference. All of it
//! comes from the catalogue. `deckhand help` isn't among them: the CLI has it from `catalogue::help`, and so has the
//! reference.

pub mod calls;
pub mod pi;
pub mod texts;
pub mod tools;

use std::fmt::Write as _;

use super::Files;
use crate::catalogue::{
    GROUPS, help,
    tools::{Harness, Profile},
};

/// Every file, by its path in `agent/`.
pub fn files() -> Files {
    let servers = Profile::all().filter(|profile| profile.harness != Harness::Pi);
    let servers = servers.map(|profile| (format!("mcp/{}.json", tools::name(profile)), tools::server(profile)));
    servers.chain([("pi.gen.ts".into(), pi::extension()), ("commands.md".into(), reference())]).collect()
}

/// Every command, as `deckhand help` shows it.
fn reference() -> String {
    let mut out = format!(
        "<!-- Made by deckhand-gen from crates/deckhand-protocol. Don't edit. -->\n\n# The `deckhand` command\n\n\
         What an agent, a script or you can do with Deckhand from a shell. This is what `deckhand help` prints. There it has only what the one who asks may use.\n\n```text\n{}```\n",
        help::list(|_| true)
    );
    for (group, about) in GROUPS.iter().flat_map(|(_, groups)| *groups) {
        writeln!(out, "\n## {group}\n\n{}.", capital(about)).unwrap();
        for named in help::in_group(group) {
            writeln!(out, "\n### deckhand {}\n\n```text\n{}```", named.words(), help::page(named, true)).unwrap();
        }
    }
    out
}

fn capital(text: &str) -> String {
    let mut rest = text.chars();
    rest.next().map_or(String::new(), |first| first.to_uppercase().chain(rest).collect())
}
