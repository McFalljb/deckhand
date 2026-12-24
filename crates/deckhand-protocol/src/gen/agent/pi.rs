//! What Pi's extension takes from here, as TypeScript: its tools, and what to do about each refusal. It is data and one
//! function that says it, and does nothing when it is loaded: another extension may have a tool of the same name, and Pi
//! doesn't start with two of them, so the extension looks before it registers one.

use std::{cmp::Reverse, collections::BTreeMap};

use serde::Serialize;
use serde_json::json;

use super::tools::{PiData, pi, with_all};
use crate::{
    catalogue::{
        given::Named,
        names::{Names, Piece, Reader, each_sentence, pieces},
        tools::{Agent, Harness, Profile, TOGETHER, Tool},
    },
    command::CommandName,
    error::{ErrorCode, NextStep},
};

/// A tool, with the sentences of each of its guidelines.
#[derive(Debug, Serialize)]
struct PiTool {
    #[serde(flatten)]
    tool: PiData,
    guidelines: Vec<Vec<Sentence>>,
}

/// One sentence in the ways in which agents read it. The first counts whose needs an agent has. Without one it isn't told.
type Sentence = Vec<Way>;

#[derive(Debug, Clone, PartialEq, Serialize)]
struct Way {
    needs: Needs,
    say: String,
}

/// What an agent needs to be told something.
#[derive(Debug, Clone, PartialEq, Default, Serialize)]
struct Needs {
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    shell: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    tools: Vec<Tool>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    commands: Vec<CommandName>,
}

impl Needs {
    fn many(&self) -> usize {
        usize::from(self.shell) + self.tools.len() + self.commands.len()
    }
    fn has(&self, other: &Self) -> bool {
        (self.shell || !other.shell) && other.tools.iter().all(|tool| self.tools.contains(tool)) && other.commands.iter().all(|command| self.commands.contains(command))
    }
    fn agent(&self) -> Agent<'_> {
        Agent { profile: Profile { harness: Harness::Pi, shell: self.shell }, given: &self.tools, may: &self.commands }
    }
}

/// Everything that decides how these sentences are told: one `Needs` for each single thing.
fn decides(sentence: &str) -> Vec<Needs> {
    let shell = || Needs { shell: true, ..Needs::default() };
    let tool = |tool| Needs { tools: vec![tool], ..Needs::default() };
    let mut found = vec![];
    for piece in pieces(sentence) {
        let more = match piece {
            Piece::Names(Names::Tool(named)) => vec![tool(named)],
            Piece::Names(Names::Named(Named::Command(named)) | Names::Line(Named::Command(named), _)) => match named.entry() {
                Some(entry) if entry.native => vec![tool(Tool::Command(named))],
                Some(_) => vec![shell(), tool(Tool::Read), tool(Tool::Run), Needs { commands: vec![named], ..Needs::default() }],
                None => vec![],
            },
            Piece::Names(Names::Named(Named::Own(_)) | Names::Line(Named::Own(_), _)) => vec![shell()],
            Piece::Names(Names::Arg(_)) | Piece::Text(_) | Piece::Nothing(_) => vec![],
        };
        found.extend(more.into_iter().filter(|more| !found.contains(more)).collect::<Vec<_>>());
    }
    found
}

/// A sentence in all the ways in which agents in Pi read it. `say`: how one with these things is told it.
fn ways(sentence: &str, say: impl Fn(Agent<'_>) -> String) -> Sentence {
    let single = decides(sentence);
    let all = (0..1usize << single.len()).map(|set| {
        single.iter().enumerate().filter(|(i, _)| set >> i & 1 == 1).fold(Needs::default(), |mut all, (_, one)| {
            all.shell |= one.shell;
            all.tools.extend(&one.tools);
            all.commands.extend(&one.commands);
            all
        })
    });
    let mut ways: Vec<_> = all.map(|needs| Way { say: say(needs.agent()), needs }).collect();
    ways.sort_by_key(|way| (Reverse(way.needs.many()), !way.needs.shell));
    // One that says what a later one says is left out, as long as everybody still reads the same.
    let everybody = ways.clone();
    for at in (0..ways.len()).rev() {
        let one = ways.remove(at);
        if everybody.iter().any(|agent| said(&ways, &agent.needs) != agent.say) {
            ways.insert(at, one);
        }
    }
    ways
}

/// What `said` in the file finds for an agent with these things.
fn said<'a>(sentence: &'a [Way], has: &Needs) -> &'a str {
    sentence.iter().find(|way| has.has(&way.needs)).map_or("", |way| &way.say)
}

fn guidelines(tool: Tool) -> Vec<Vec<Sentence>> {
    let of = |sentence: &'static str| ways(sentence, |agent| Reader::Agent(agent).sentences(sentence, tool.args()));
    tool.advice().iter().map(|advice| each_sentence(advice).map(of).collect()).collect()
}

fn next_step(code: ErrorCode) -> Vec<Sentence> {
    let NextStep { then, say } = code.next_step();
    each_sentence(say).map(|say| ways(say, |agent| NextStep { then, say }.text(|command| agent.says(command)))).collect()
}

pub fn extension() -> String {
    let profiles = [true, false].map(|shell| Profile { harness: Harness::Pi, shell });
    let all = profiles.iter().flat_map(|profile| profile.tools());
    let tools: BTreeMap<String, PiTool> = with_all(profiles[0], |agent| all.map(|tool| (tool.name(), PiTool { tool: pi(agent, tool), guidelines: guidelines(tool) })).collect());
    let [shell, no_shell] = profiles.map(Profile::tools);
    let steps = ErrorCode::ALL.iter().map(|code| format!("  {}: {}", code.as_str(), json!(next_step(*code))));
    format!(
        r#"// Made by deckhand-gen from crates/deckhand-protocol. Don't edit:
// cargo run -p deckhand-protocol --features export --bin deckhand-gen
//
// Nothing here is registered, and nothing happens when this is loaded.

/** An agent, by all that decides what can be named to it. Ask when it is told something: its tools can get fewer. */
export interface Agent {{
  /** It has a shell in which `deckhand` works. */
  readonly shell: boolean;
  /** Whether it was given this tool, by the list as it is registered. */
  has(tool: string): boolean;
  /** Whether it may use this command: one of those that the core said in its welcome. */
  may(command: string): boolean;
}}

/** One way to say a sentence, for an agent that has all of this. */
interface Way {{
  readonly needs: {{ readonly shell?: true; readonly tools?: readonly string[]; readonly commands?: readonly string[] }};
  readonly say: string;
}}
/** Sentences, each in all its ways. The first way counts whose needs an agent has. Without one the sentence isn't for it. */
type Sentences = readonly (readonly Way[])[];

/** A tool, as `registerTool` takes it. The extension adds `execute`, and `promptGuidelines` by the function of that name. */
export interface AgentTool {{
  readonly name: string;
  readonly label: string;
  readonly description: string;
  readonly promptSnippet: string;
  readonly guidelines: readonly Sentences[];
  /** A JSON schema. What it lets through is still checked by Deckhand, which says what is missing. */
  readonly parameters: Readonly<Record<string, unknown>>;
}}

/** Every tool that an agent in Pi can have, by its name. */
export const TOOLS: Readonly<Record<string, AgentTool>> = {tools};

/**
 * Which of them an agent is offered: with a shell, and without one. What its policy keeps from it is left out of these.
 * Register both of {together}, or neither: each speaks of the other.
 */
export const OFFERED: {{ readonly shell: readonly string[]; readonly noShell: readonly string[] }} = {offered};

/** What to do about each refusal, by its code. */
const NEXT_STEPS: Readonly<Record<string, Sentences>> = {{
{steps},
}};

function said(sentences: Sentences, agent: Agent): string {{
  const fits = ({{ needs }}: Way) =>
    (agent.shell || !needs.shell) && (needs.tools ?? []).every((tool) => agent.has(tool)) && (needs.commands ?? []).every((command) => agent.may(command));
  return sentences.flatMap((ways) => ways.find(fits)?.say || []).join(" ");
}}

/** What this agent can be told about when and how to use a tool. */
export function promptGuidelines(tool: AgentTool, agent: Agent): string[] {{
  return tool.guidelines.map((sentences) => said(sentences, agent)).filter((text) => text !== "");
}}

/** What this agent can do about a refusal. */
export function nextStep(code: string, agent: Agent): string {{
  return said(NEXT_STEPS[code] ?? NEXT_STEPS["{later}"], agent);
}}
"#,
        tools = pretty(&tools),
        together = TOGETHER.map(|tool| format!("`{}`", tool.name())).join(" and "),
        offered = pretty(&json!({ "shell": shell, "noShell": no_shell })),
        steps = steps.collect::<Vec<_>>().join(",\n"),
        later = ErrorCode::Unrecognised,
    )
}

fn pretty(value: &impl Serialize) -> String {
    serde_json::to_string_pretty(value).expect("it is JSON")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalogue::commands;

    /// What the file says is what `Agent` says, whatever an agent has: everything, nothing, one tool, or one thing less.
    #[test]
    fn the_file_says_what_everybody_is_told() {
        let may: Vec<_> = commands().map(|(command, _)| command).collect();
        let mut several = 0;
        for profile in [true, false].map(|shell| Profile { harness: Harness::Pi, shell }) {
            let tools = profile.tools();
            let all = Needs { shell: profile.shell, tools: tools.clone(), commands: may.clone() };
            let mut agents = vec![all.clone(), Needs { tools: vec![], ..all.clone() }, Needs { commands: vec![], ..all.clone() }];
            for tool in &tools {
                agents.push(Needs { tools: vec![*tool], ..all.clone() });
                let left: Vec<_> = tools.iter().filter(|other| *other != tool).copied().collect();
                agents.push(Needs { tools: left.clone(), ..all.clone() });
                agents.push(Needs { tools: left, commands: vec![], ..all.clone() });
            }
            let named = ErrorCode::ALL.iter().flat_map(|code| code.next_step().commands()).chain([CommandName::Help, CommandName::RequestOutcome]);
            agents.extend(named.map(|gone| Needs { commands: may.iter().filter(|command| **command != gone).copied().collect(), ..all.clone() }));
            let read = |sentences: &[Sentence], has: &Needs| sentences.iter().map(|ways| said(ways, has)).filter(|said| !said.is_empty()).collect::<Vec<_>>().join(" ");
            for code in ErrorCode::ALL {
                let sentences = next_step(*code);
                several += usize::from(sentences.iter().any(|ways| ways.len() > 2));
                for has in &agents {
                    assert_eq!(read(&sentences, has), has.agent().next_step(*code), "{code}: {:?}", (has.shell, &has.tools));
                }
            }
            for tool in &tools {
                let guidelines = guidelines(*tool);
                for has in &agents {
                    let read: Vec<_> = guidelines.iter().map(|sentences| read(sentences, has)).filter(|said| !said.is_empty()).collect();
                    assert_eq!(read, has.agent().advice(*tool), "{}: {:?}", tool.name(), (has.shell, &has.tools));
                }
            }
        }
        assert!(several > 20, "{several}");
    }
}
