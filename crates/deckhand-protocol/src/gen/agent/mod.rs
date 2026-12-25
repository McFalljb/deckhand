//! What agents get, as files: each harness's tools, what to do about each refusal, the command reference, and the skills,
//! prompts and roles. All of it comes from the catalogue and the texts in `templates/`, and is what an agent is told that has
//! everything. `deckhand help` isn't among them: the CLI has it from `catalogue::help`, and so has the reference.

pub mod calls;
pub mod pages;
pub mod pi;
pub mod readers;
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
    let mut files: Files = servers.map(|profile| (format!("mcp/{}.json", tools::name(profile)), tools::with_all(profile, |agent| pretty(&tools::server(agent))))).collect();
    let schemas = tools::with_all(Profile { harness: Harness::Other, shell: true }, tools::schemas);
    files.extend([("schemas.json".into(), pretty(&schemas)), ("pi.gen.ts".into(), pi::extension()), ("commands.md".into(), reference())]);
    files.extend(pages::files());
    files
}

fn pretty(value: &impl serde::Serialize) -> String {
    serde_json::to_string_pretty(value).expect("it is JSON") + "\n"
}

/// Every command, as `deckhand help` shows it.
fn reference() -> String {
    let mut out = format!(
        "<!-- Made by deckhand-gen from crates/deckhand-protocol. Don't edit. -->\n\n# The `deckhand` command\n\n\
         What an agent, a script or you can do with Deckhand from a shell. This is what `deckhand help` prints. There it has only what the one who asks may use.\n\n```text\n{}```\n",
        help::list(|_| true)
    );
    for one in GROUPS.iter().flat_map(|(_, groups)| *groups) {
        let group = one.name;
        writeln!(out, "\n## {group}\n\n{}.", capital(&one.about(|_| true))).unwrap();
        if let Some(guide) = help::guide(group, |_| true) {
            writeln!(out, "\n```text\n{guide}```").unwrap();
        }
        for named in help::in_group(group) {
            writeln!(out, "\n### deckhand {}\n\n```text\n{}```", named.words(), help::page(named, |_| true)).unwrap();
        }
    }
    out
}

fn capital(text: &str) -> String {
    let mut rest = text.chars();
    rest.next().map_or(String::new(), |first| first.to_uppercase().chain(rest).collect())
}
