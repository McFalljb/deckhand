//! What Pi's extension takes from here, as TypeScript: its tools, and what to do about each refusal. It is data and one
//! function, and does nothing when it is loaded: another extension may have a tool of the same name, and Pi doesn't start
//! with two of them, so the extension looks before it registers one.

use std::collections::BTreeMap;

use serde::Serialize;
use serde_json::json;

use super::tools::{PiTool, pi};
use crate::{
    catalogue::tools::{Harness, Profile, Tool},
    command::CommandName,
    error::{ErrorCode, NextStep},
};

/// One way to say a sentence of a next step, for an agent that has these tools.
#[derive(Debug, Clone, PartialEq, Serialize)]
struct Way {
    needs: Vec<String>,
    say: String,
}

const SHELL: Profile = Profile { harness: Harness::Pi, shell: true };
const NO_SHELL: Profile = Profile { harness: Harness::Pi, shell: false };

/// # Panics
/// If the text of a tool isn't the same with a shell and without one. `texts` holds them to what is.
pub fn extension() -> String {
    let mut tools: BTreeMap<String, PiTool> = BTreeMap::new();
    for (tool, profile) in [SHELL, NO_SHELL].into_iter().flat_map(|profile| profile.tools().into_iter().map(move |tool| (tool, profile))) {
        let is = pi(profile, tool);
        let before = tools.insert(tool.name(), is.clone());
        assert!(before.is_none_or(|before| before == is), "{} is two tools", tool.name());
    }
    let names = |profile: Profile| profile.tools().into_iter().map(Tool::name).collect::<Vec<_>>();
    let steps = ErrorCode::ALL.iter().map(|code| format!("  {}: {}", code.as_str(), json!([SHELL, NO_SHELL].map(|profile| ways(profile, *code)))));
    format!(
        r#"// Made by deckhand-gen from crates/deckhand-protocol. Don't edit:
// cargo run -p deckhand-protocol --features export --bin deckhand-gen
//
// Nothing here is registered, and nothing happens when this is loaded.

/** A tool, as `registerTool` takes it. The extension adds `execute`. */
export interface AgentTool {{
  readonly name: string;
  readonly label: string;
  readonly description: string;
  readonly promptSnippet: string;
  readonly promptGuidelines: readonly string[];
  /** A JSON schema. What it lets through is still checked by Deckhand, which says what is missing. */
  readonly parameters: Readonly<Record<string, unknown>>;
}}

/** Every tool that an agent in Pi can have, by its name. */
export const TOOLS: Readonly<Record<string, AgentTool>> = {tools};

/** Which of them an agent is offered: with a shell, and without one. What its policy keeps from it is left out of these. */
export const OFFERED: {{ readonly shell: readonly string[]; readonly noShell: readonly string[] }} = {offered};

/** A sentence, for an agent that has all the tools it needs. */
interface Way {{
  readonly needs: readonly string[];
  readonly say: string;
}}

/** For each error code its sentences, with a shell and without one. The first way that an agent has the tools for counts. */
const NEXT_STEPS: Readonly<Record<string, readonly [withShell: readonly (readonly Way[])[], without: readonly (readonly Way[])[]]>> = {steps};

/** What an agent can do about a refusal. `has`: whether it was given a tool, by the list as it is registered. */
export function nextStep(code: string, shell: boolean, has: (tool: string) => boolean): string {{
  const sentences = (NEXT_STEPS[code] ?? NEXT_STEPS["{later}"])[shell ? 0 : 1];
  return sentences.map((ways) => ways.find((way) => way.needs.every(has))?.say ?? "").join(" ");
}}
"#,
        tools = pretty(&tools),
        offered = pretty(&json!({ "shell": names(SHELL), "noShell": names(NO_SHELL) })),
        steps = format!("{{\n{},\n}}", steps.collect::<Vec<_>>().join(",\n")),
        later = ErrorCode::Unrecognised,
    )
}

fn pretty(value: &impl Serialize) -> String {
    serde_json::to_string_pretty(value).expect("it is JSON")
}

/// The sentences of a next step, each in all the ways that agents of this profile read it. Which one is theirs depends on
/// the few tools that it can name: the first way counts that needs none they lack, so one with more tools comes first.
fn ways(profile: Profile, code: ErrorCode) -> Vec<Vec<Way>> {
    let NextStep { then, say } = code.next_step();
    let of_sentence = |say: &'static str| {
        let step = NextStep { then, say };
        let of = |command: CommandName| if command.entry().is_some_and(|entry| entry.native) { vec![Tool::Command(command)] } else { vec![Tool::Read, Tool::Run] };
        let mut named: Vec<_> = step.commands().into_iter().flat_map(of).filter(|tool| profile.tools().contains(tool)).collect();
        named.dedup();
        let mut sets: Vec<Vec<Tool>> = (0..1usize << named.len()).map(|set| named.iter().enumerate().filter(|(i, _)| set >> i & 1 == 1).map(|(_, tool)| *tool).collect()).collect();
        sets.sort_by_key(|set| std::cmp::Reverse(set.len()));
        let mut ways: Vec<_> = sets.iter().map(|given| Way { needs: given.iter().map(|tool| tool.name()).collect(), say: step.text(|command| profile.says(command, given)) }).collect();
        // One that says what a later one says is left out, as long as everybody still reads the same.
        for at in (0..ways.len()).rev() {
            let fewer: Vec<_> = ways.iter().enumerate().filter(|(i, _)| *i != at).map(|(_, way)| way.clone()).collect();
            if sets.iter().all(|given| said(&fewer, given) == said(&ways, given)) {
                ways = fewer;
            }
        }
        ways
    };
    say.split_inclusive(". ").map(|sentence| of_sentence(sentence.trim_end())).collect()
}

/// What `nextStep` finds for an agent with these tools.
fn said<'a>(ways: &'a [Way], given: &[Tool]) -> Option<&'a str> {
    ways.iter().find(|way| way.needs.iter().all(|name| given.iter().any(|tool| tool.name() == *name))).map(|way| way.say.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What the file says is what `Profile::next_step` says, whichever tools an agent was given.
    #[test]
    fn the_file_has_each_next_step_as_everybody_reads_it() {
        let mut several = 0;
        for (code, profile) in ErrorCode::ALL.iter().flat_map(|code| [(*code, SHELL), (*code, NO_SHELL)]) {
            let (ways, tools) = (ways(profile, code), profile.tools());
            several += usize::from(ways.iter().any(|ways| ways.len() > 1));
            // (all but two is enough: a sentence names one command, for which there are two tools at most)
            for (i, j) in (0..=tools.len()).flat_map(|i| (0..=tools.len()).map(move |j| (i, j))) {
                let given: Vec<_> = tools.iter().enumerate().filter(|(at, _)| *at != i && *at != j).map(|(_, tool)| *tool).collect();
                for given in [&given[..], &[]] {
                    let read = ways.iter().map(|ways| said(ways, given).unwrap()).collect::<Vec<_>>().join(" ");
                    assert_eq!(read, profile.next_step(code, given), "{code}, {profile:?}, {given:?}");
                }
            }
        }
        assert!(several > 20, "{several}");
    }
}
