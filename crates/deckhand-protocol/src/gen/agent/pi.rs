//! What Pi's extension takes from here, as TypeScript: its tools, what to do about each refusal, what each skill, prompt and
//! role needs, and the part of a role that always holds. It is data and the functions that say it, and does nothing when it
//! is loaded: another extension may have a tool of the same name, and Pi doesn't start with two of them, so the extension
//! looks before it registers one.

use std::collections::BTreeMap;

use serde::Serialize;
use serde_json::json;

use super::{
    pages::{self, Needed},
    tools::{PiData, pi, with_all},
};
use crate::{
    catalogue::{
        Does,
        given::Named,
        names::{self, Names, Piece, Reader, each_sentence, pieces, spell},
        tools::{Agent, Harness, Profile, TOGETHER, Tool, by_line},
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
    fn and(&self, other: &Self) -> Self {
        let mut both = self.clone();
        both.shell |= other.shell;
        both.tools.extend(other.tools.iter().filter(|tool| !self.tools.contains(tool)));
        both.commands.extend(other.commands.iter().filter(|command| !self.commands.contains(command)));
        both
    }
    fn agent(&self) -> Agent<'_> {
        Agent { profile: Profile { harness: Harness::Pi, shell: self.shell }, given: &self.tools, may: &self.commands }
    }
}

/// With what an agent can be told a name: any one of these, in the order in which `Agent::says` looks for them. None: only
/// the user has it.
fn any_of(names: Names<'_>) -> Vec<Needs> {
    let (shell, tool) = (Needs { shell: true, ..Needs::default() }, |tool| Needs { tools: vec![tool], ..Needs::default() });
    match names {
        Names::Arg(_) => vec![Needs::default()],
        Names::Tool(named) | Names::Call(named, _) => vec![tool(named)],
        Names::Named(Named::Own(_)) | Names::Line(Named::Own(_), _) => vec![shell],
        Names::Named(Named::Command(command)) | Names::Line(Named::Command(command), _) => match command.entry() {
            None => vec![],
            Some(entry) if entry.native => vec![tool(Tool::Command(command))],
            Some(entry) => {
                let by = [Some(shell), (entry.does == Does::Reads).then(|| tool(Tool::Read)), by_line(command).then(|| tool(Tool::Run))];
                by.into_iter().flatten().map(|by| Needs { commands: vec![command], ..by }).collect()
            }
        },
    }
}

/// Who has one of the first and one of the others.
fn both(first: &[Needs], others: &[Needs]) -> Vec<Needs> {
    let mut both: Vec<_> = first.iter().flat_map(|has| others.iter().map(|more| has.and(more))).collect();
    // (whoever has a shell types every line in it)
    both.retain(|has| !has.shell || !has.tools.iter().any(|tool| matches!(tool, Tool::Read | Tool::Run)));
    both
}

/// What an agent has to have for a page: all of one of these.
fn for_page(needed: &Needed) -> Vec<Needs> {
    let shell = Needs { shell: needed.shell, ..Needs::default() };
    needed.names.iter().fold(vec![shell], |has, names| both(&has, &any_of(*names)))
}

/// A line of the part of a role that always holds: as it is, or what stands before its sentences and these in their ways.
#[derive(Debug, Serialize)]
#[serde(untagged)]
enum RoleLine {
    AsItIs(String),
    Told { before: String, say: Vec<Sentence> },
}

/// `pages::problems` holds that only the sentences go that name what an agent lacks, so nothing else is asked here.
fn role_lines(role: &str) -> Vec<RoleLine> {
    let line = |(_, before, text): (_, &str, String)| {
        if !pieces(&text).iter().any(|piece| matches!(piece, Piece::Names(_))) {
            return RoleLine::AsItIs(format!("{before}{}", spell(&text, |_| None).expect("it names nothing")));
        }
        let of = |sentence: &str| ways(sentence, |agent| Reader::Agent(agent).sentences(sentence, &[]));
        RoleLine::Told { before: before.into(), say: each_sentence(&text).map(of).collect() }
    };
    names::parts(pages::always(role)).into_iter().map(line).collect()
}

/// A sentence in all the ways in which agents in Pi read it. `say`: how one with these things is told it.
fn ways(sentence: &str, say: impl Fn(Agent<'_>) -> String) -> Sentence {
    // First whoever has all that it names. Then whoever has the first of it and lacks the next: that is what is said to be missing.
    let mut ways = vec![Needs::default()];
    let mut has = ways.clone();
    for names in pieces(sentence).into_iter().filter_map(|piece| if let Piece::Names(names) = piece { Some(names) } else { None }) {
        has = both(&has, &any_of(names));
        ways.splice(0..0, has.clone());
    }
    ways.dedup();
    ways.into_iter().map(|needs| Way { say: say(needs.agent()), needs }).filter(|way| !way.say.is_empty()).collect()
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
    let of = |all: Vec<(&'static str, Needed)>| all.iter().map(|(name, needed)| (*name, for_page(needed))).collect::<BTreeMap<_, _>>();
    let pages: BTreeMap<_, _> = pages::needs().into_iter().map(|(kind, all)| (kind, of(all))).collect();
    let roles = pages::roles().map(|role| format!("  {role}: {}", json!(role_lines(role))));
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

/** What an agent has to have. */
export interface Needs {{
  readonly shell?: true;
  readonly tools?: readonly string[];
  readonly commands?: readonly string[];
}}
/** One way to say a sentence, for an agent that has all of this. */
interface Way {{
  readonly needs: Needs;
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

/**
 * What an agent has to have for each skill, prompt and role of Deckhand's: all of one of these. They are files, the same
 * for everybody, so one whose needs an agent hasn't got isn't offered to it at all (`offered`).
 */
export const PAGES: Readonly<Record<"skills" | "prompts" | "roles", Readonly<Record<string, readonly Needs[]>>>> = {pages};

/** What holds in each role, whatever the user wrote in its place. */
const ALWAYS: Readonly<Record<string, readonly (string | {{ readonly before: string; readonly say: Sentences }})[]>> = {{
{roles},
}};

function fits(needs: Needs, agent: Agent): boolean {{
  return (agent.shell || !needs.shell) && (needs.tools ?? []).every((tool) => agent.has(tool)) && (needs.commands ?? []).every((command) => agent.may(command));
}}

function said(sentences: Sentences, agent: Agent): string {{
  return sentences.flatMap((ways) => ways.find(({{ needs }}) => fits(needs, agent))?.say || []).join(" ");
}}

/** Whether an agent has what one of `PAGES` can't do without. */
export function offered(needs: readonly Needs[], agent: Agent): boolean {{
  return needs.some((one) => fits(one, agent));
}}

/** What stands behind a role's own text when an agent starts with it. Nothing for a role that isn't Deckhand's. */
export function roleAlways(role: string, agent: Agent): string {{
  const lines = (Object.hasOwn(ALWAYS, role) ? ALWAYS[role] : []).flatMap((line) => {{
    if (typeof line === "string") return [`${{line}}\n`];
    const text = said(line.say, agent);
    return text === "" ? [] : [`${{line.before}}${{text}}\n`];
  }});
  return lines.join("");
}}

/** What this agent can be told about when and how to use a tool. */
export function promptGuidelines(tool: AgentTool, agent: Agent): string[] {{
  return tool.guidelines.map((sentences) => said(sentences, agent)).filter((text) => text !== "");
}}

/** What this agent can do about a refusal. */
export function nextStep(code: string, agent: Agent): string {{
  // (a code of a later build has any name, one that every object has included)
  return said(NEXT_STEPS[Object.hasOwn(NEXT_STEPS, code) ? code : "{later}"], agent);
}}
"#,
        tools = pretty(&tools),
        together = TOGETHER.map(|tool| format!("`{}`", tool.name())).join(" and "),
        offered = pretty(&json!({ "shell": shell, "noShell": no_shell })),
        steps = steps.collect::<Vec<_>>().join(",\n"),
        pages = pretty(&pages),
        roles = roles.collect::<Vec<_>>().join(",\n"),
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

    fn has_all(agent: &Needs, needs: &Needs) -> bool {
        (agent.shell || !needs.shell) && needs.tools.iter().all(|tool| agent.tools.contains(tool)) && needs.commands.iter().all(|command| agent.commands.contains(command))
    }
    /// What `said` in the file finds for an agent with these things.
    fn said<'a>(sentence: &'a [Way], has: &Needs) -> &'a str {
        sentence.iter().find(|way| has_all(has, &way.needs)).map_or("", |way| &way.say)
    }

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
            for role in pages::roles() {
                let lines = role_lines(role);
                for has in &agents {
                    let said = |line: &RoleLine| match line {
                        RoleLine::AsItIs(line) => format!("{line}\n"),
                        RoleLine::Told { before, say } => Some(read(say, has)).filter(|said| !said.is_empty()).map_or(String::new(), |said| format!("{before}{said}\n")),
                    };
                    assert_eq!(lines.iter().map(said).collect::<String>(), pages::told_always(role, has.agent()), "{role}: {:?}", (has.shell, &has.tools));
                }
            }
        }
        assert!(several > 20, "{several}");
    }
}
