//! The tools of each profile, as its harness is told of them: by MCP, or by what Pi's extension registers.

use std::collections::BTreeMap;

use serde::Serialize;

use crate::{
    catalogue::{
        commands,
        mcp::{self, Server},
        names::Reader,
        tools::{Agent, Harness, Profile, Tool},
    },
    command::CommandName,
    r#gen::catalogue::{Schema, takes},
};

/// What Pi's `registerTool` takes, but for what the extension does itself.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct PiTool {
    #[serde(flatten)]
    tool: PiData,
    prompt_guidelines: Vec<String>,
}

/// What of it is the same for every agent that has the tool.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PiData {
    pub name: String,
    label: String,
    description: String,
    prompt_snippet: String,
    parameters: Schema,
}

/// The name of a profile's file.
pub fn name(profile: Profile) -> String {
    format!("{}{}", profile.harness.name(), if profile.shell { "" } else { "-no-shell" })
}

/// Everything that the harness of an agent with these tools is told, as it is sent.
pub fn told(profile: Profile, tools: &[Tool]) -> String {
    with_all(profile, |agent| {
        let agent = Agent { given: tools, ..agent };
        let told = if profile.harness == Harness::Pi {
            serde_json::to_string(&tools.iter().map(|tool| PiTool { tool: pi(agent, *tool), prompt_guidelines: agent.advice(*tool) }).collect::<Vec<_>>())
        } else {
            serde_json::to_string(&server(agent))
        };
        told.expect("it is JSON")
    })
}

/// An agent that was given every tool of its profile and may use every command.
pub fn with_all<T>(profile: Profile, then: impl FnOnce(Agent<'_>) -> T) -> T {
    let may: Vec<CommandName> = commands().map(|(command, _)| command).collect();
    then(Agent { profile, given: &profile.tools(), may: &may })
}

pub fn server(agent: Agent<'_>) -> Server<Schema> {
    mcp::server(agent, |tool| takes(tool, Reader::Agent(agent)))
}

/// Of every tool, what it takes, by the tool's name.
pub fn schemas(agent: Agent<'_>) -> BTreeMap<String, Schema> {
    Tool::all().into_iter().map(|tool| (tool.name(), takes(tool, Reader::Agent(agent)))).collect()
}

pub fn pi(agent: Agent<'_>, tool: Tool) -> PiData {
    let (name, about) = (tool.name(), agent.about(tool));
    PiData {
        label: super::capital(&name.replace('_', " ")),
        prompt_snippet: about.split_inclusive(". ").next().unwrap_or_default().trim_end().into(),
        description: about,
        parameters: takes(tool, Reader::Agent(agent)),
        name,
    }
}
