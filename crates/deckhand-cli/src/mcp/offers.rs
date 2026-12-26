//! Which tools this agent has now. The core says at each hello which commands it may use, and the catalogue which tools its
//! harness is given: what is in both is offered. If nobody could say it, nothing is.

use std::{collections::BTreeMap, sync::LazyLock};

use deckhand_client::Why;
use deckhand_protocol::{
    caller::{AgentRole, Caller},
    catalogue::{
        Does,
        mcp::{self, Server},
        tools::{Agent, Profile, Tool, by_line},
    },
    command::CommandName,
    hello::Welcome,
    version::OrNew,
};
use serde_json::value::RawValue;

use crate::{ask::hidden, show::text::quoted};

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Offers {
    tools: Vec<Tool>,
    may: Vec<CommandName>,
}

/// Why they aren't known.
#[derive(Debug, Clone, PartialEq)]
pub struct Unknown {
    pub why: String,
    /// Looking again soon is no use.
    pub is_final: bool,
}
pub type Looked = Result<Offers, Unknown>;

impl Offers {
    pub fn of(profile: Profile, welcome: &Welcome) -> Self {
        let may: Vec<_> = welcome.commands.iter().filter_map(|command| if let OrNew::Known(command) = command { Some(*command) } else { None }).collect();
        // (what a job may do without a shell is only to read and to report)
        let has_lines = !matches!(welcome.caller, Caller::Agent { role: AgentRole::Job, .. });
        let any = |reads: bool| has_lines && may.iter().any(|command| by_line(*command) && command.entry().is_some_and(|entry| (entry.does == Does::Reads) == reads));
        let tools = profile.offered(|tool| match tool {
            Tool::Command(command) => may.contains(&command),
            Tool::Read => any(true),
            Tool::Run => any(false),
            Tool::Local(_) => false,
        });
        Self { tools, may }
    }
    pub fn agent(&self, profile: Profile) -> Agent<'_> {
        Agent { profile, given: &self.tools, may: &self.may }
    }
    pub fn may(&self, command: CommandName) -> bool {
        self.may.contains(&command)
    }
    /// What its harness is told of them.
    pub fn server(&self, profile: Profile) -> Server<&'static RawValue> {
        mcp::server(self.agent(profile), |tool| &*SCHEMAS[&tool.name()])
    }
}
impl Unknown {
    /// (the system or the core said that)
    pub fn of(why: &Why) -> Self {
        Self { why: format!("Deckhand couldn't be asked which tools you have: {}", quoted(&hidden(None).out_of(why.to_string()))), is_final: why.is_final() }
    }
}

/// Of each tool's arguments, as `deckhand-gen` wrote them, but each on one line: here a message ends with its line. (Inside a
/// text of JSON no line ends.)
static SCHEMAS: LazyLock<BTreeMap<String, Box<RawValue>>> = LazyLock::new(|| {
    let written = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../schema/v2/agent/schemas.json"));
    serde_json::from_str(&written.lines().map(str::trim).collect::<String>()).expect("made by `deckhand-gen`")
});
