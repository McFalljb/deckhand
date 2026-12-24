//! The tools of each profile, as its harness is told of them: by MCP, or by what Pi's extension registers.

use serde::Serialize;

use crate::{
    catalogue::{
        names::Reader,
        tools::{Harness, Profile, Tool},
    },
    r#gen::catalogue::{Schema, takes},
};

/// What an MCP server says of itself and in answer to `tools/list`.
#[derive(Debug, Serialize)]
struct Server {
    instructions: String,
    tools: Vec<McpTool>,
}

#[derive(Debug, Serialize)]
struct McpTool {
    name: String,
    description: String,
    #[serde(rename = "inputSchema")]
    takes: Schema,
    annotations: Annotations,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
#[allow(clippy::struct_field_names, reason = "they are MCP's")]
struct Annotations {
    read_only_hint: bool,
    destructive_hint: bool,
    open_world_hint: bool,
}

/// What Pi's `registerTool` takes, but for what the extension does itself.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PiTool {
    pub name: String,
    label: String,
    description: String,
    prompt_snippet: String,
    prompt_guidelines: Vec<String>,
    parameters: Schema,
}

/// The name of a profile's file.
pub fn name(profile: Profile) -> String {
    let harness = match profile.harness {
        Harness::Pi => "pi",
        Harness::Claude => "claude",
        Harness::Codex => "codex",
        Harness::Antigravity => "antigravity",
        Harness::Copilot => "copilot",
        Harness::Other => "other",
    };
    if profile.shell { harness.into() } else { format!("{harness}-no-shell") }
}

/// Everything that the harness is told, as it is sent.
pub fn told(profile: Profile, tools: &[Tool]) -> String {
    let told = if profile.harness == Harness::Pi {
        serde_json::to_string(&tools.iter().map(|tool| pi(profile, *tool)).collect::<Vec<_>>())
    } else {
        serde_json::to_string(&mcp(profile, tools))
    };
    told.expect("it is JSON")
}

pub fn server(profile: Profile) -> String {
    serde_json::to_string_pretty(&mcp(profile, &profile.tools())).expect("it is JSON") + "\n"
}

fn mcp(profile: Profile, tools: &[Tool]) -> Server {
    let all = profile.tools();
    let tool = |tool: &Tool| {
        let hints = tool.hints();
        McpTool {
            name: tool.name(),
            description: [text(profile, *tool, tool.about())].into_iter().chain(advice(profile, *tool)).collect::<Vec<_>>().join(" "),
            takes: takes(*tool, Reader::Agent(profile, &all)),
            annotations: Annotations { read_only_hint: hints.read_only, destructive_hint: hints.destructive, open_world_hint: hints.open_world },
        }
    };
    Server { instructions: profile.instructions(&all), tools: tools.iter().map(tool).collect() }
}

pub fn pi(profile: Profile, tool: Tool) -> PiTool {
    let (name, about) = (tool.name(), text(profile, tool, tool.about()));
    PiTool {
        label: super::capital(&name.replace('_', " ")),
        prompt_snippet: about.split_inclusive(". ").next().unwrap_or_default().trim_end().into(),
        description: about,
        prompt_guidelines: advice(profile, tool),
        parameters: takes(tool, Reader::Agent(profile, &profile.tools())),
        name,
    }
}

fn advice(profile: Profile, tool: Tool) -> Vec<String> {
    tool.advice().iter().map(|advice| text(profile, tool, advice)).collect()
}

fn text(profile: Profile, tool: Tool, text: &str) -> String {
    Reader::Agent(profile, &profile.tools()).text(text, tool.args())
}
