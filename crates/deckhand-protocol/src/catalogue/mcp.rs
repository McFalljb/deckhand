//! What Deckhand's MCP server tells the harness of one agent: its instructions, and the answer to `tools/list`. It is made
//! when it is asked for, from the tools that this agent is given and the commands it may use. The files in
//! `schema/v2/agent/mcp` are what is made here for an agent that has everything.

use serde::Serialize;

use super::tools::{Agent, Tool};

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Server<S> {
    pub instructions: String,
    pub tools: Vec<McpTool<S>>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct McpTool<S> {
    pub name: String,
    pub description: String,
    #[serde(rename = "inputSchema")]
    pub takes: S,
    pub annotations: Annotations,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
#[allow(clippy::struct_field_names, reason = "they are MCP's")]
pub struct Annotations {
    read_only_hint: bool,
    destructive_hint: bool,
    open_world_hint: bool,
}

/// `schema`: of a tool's arguments, the same for every agent. `deckhand-gen` makes them from the commands' types. A
/// server, which has no library for that, takes them from what that wrote: `schema/v2/agent/schemas.json`.
pub fn server<S>(agent: Agent<'_>, schema: impl Fn(Tool) -> S) -> Server<S> {
    let tool = |tool: &Tool| {
        let hints = tool.hints();
        McpTool {
            name: tool.name(),
            description: [agent.about(*tool)].into_iter().chain(agent.advice(*tool)).collect::<Vec<_>>().join(" "),
            takes: schema(*tool),
            annotations: Annotations { read_only_hint: hints.read_only, destructive_hint: hints.destructive, open_world_hint: hints.open_world },
        }
    };
    Server { instructions: agent.instructions(), tools: agent.given.iter().map(tool).collect() }
}
