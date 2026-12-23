//! The words of the agent policy (`docs/plans/rust-core-rewrite.md` §3.13): what an agent may do, how far it
//! reaches, and which setting says so. What they add up to for one call is decided elsewhere.

use std::collections::BTreeMap;

use crate::{
    caller::AgentRole,
    command::CommandName,
    macros::{args, choice, union, wire},
    settings::SettingName,
};

choice! {
    /// A group of things an agent can be allowed.
    pub enum Capability {
        /// Open, drive and read app tabs.
        AppTabs,
        /// See the desk; open, move and close tabs and panes; shells and what is typed into them.
        Workspace,
        /// Open pages, read them and act on them.
        Browser,
        /// Start other agents, and talk to them.
        Agents,
        Files,
        Git,
        Memory,
        /// Skills, subagents, instructions, tools and templates.
        Library,
        Jobs,
        Services,
    }
    /// What happens when an agent uses a capability. In order: a later one allows more.
    pub enum Decision { Deny, Ask, Allow }
    /// How far an agent reaches. In order: each includes those before it.
    pub enum Reach { OwnSession, SameProject, LinkedProjects, AllLocal, PairedMachines }
    /// A set of decisions with a name. `Custom` is what is left once one was changed by hand.
    pub enum Preset { Strict, Balanced, Free, Custom }
}

args! {
    /// What an agent may do, as the machine it runs on worked it out. A capability that isn't there is
    /// denied.
    pub struct AgentRights { role: AgentRole, capabilities: BTreeMap<Capability, Decision>, reach: Reach }
    pub struct CapabilitySetting { role: AgentRole, capability: Capability }
    pub struct ReachSetting { role: AgentRole }
    pub struct NamedSetting { name: SettingName }
    pub struct SwitchSetting { command: CommandName }
}

union! {
    "kind"
    /// A setting that can lift a refusal. Each names something that exists, so a client can offer it as a
    /// button.
    pub enum SettingRef {
        Capability(CapabilitySetting) = "capability",
        Reach(ReachSetting) = "reach",
        /// One that `setting.set` changes.
        Named(NamedSetting) = "setting",
        /// A switch with a command of its own, like `web.set_access`.
        Switch(SwitchSetting) = "switch",
    }
}

wire! {
    /// What it would take to allow what was refused.
    pub struct Lift { setting: SettingRef ; capability: Capability, reach_needed: Reach }
}
