//! Who asks. The core works this out from the link, its token and its process, never from what the client
//! says about itself. Authority depends on nothing else (`docs/plans/rust-core-rewrite.md` §1, 5).

use serde::de::Error as _;

use crate::{
    id::{AgentId, DeviceId, HasIds, MachineId, PluginId, SandboxId, SeeId, SessionId, TabId, no_ids},
    json::{self, Fields},
    macros::choice,
};

choice! {
    /// What an agent is here for. Each has a policy of its own.
    pub enum AgentRole {
        /// Deckhand's own agent.
        Atlas,
        /// One in a tab, on a stdio channel, or started by such a one.
        TabAgent,
        /// One that a job runs, with nobody there to answer.
        Job,
    }
}

/// Who asks. There is no "nobody yet" and no default: a link has no caller until its hello was accepted,
/// and until then nothing can be asked.
#[derive(Debug, Clone, PartialEq, Eq, Hash, serde::Serialize)]
#[cfg_attr(feature = "export", derive(ts_rs::TS, schemars::JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Caller {
    /// The user, in this machine's own window. The only one who may change what others may.
    UserHere {},
    /// The user, from a paired browser.
    UserInBrowser { device: DeviceId },
    /// The user of another machine, through its core.
    UserElsewhere { machine: MachineId },
    /// An agent. One of another machine has that machine in its id.
    Agent { agent: AgentId, role: AgentRole },
    /// An agent in a sandbox: refused everything that no row of the authority table grants it.
    Sandboxed { sandbox: SandboxId, session: SessionId },
    /// A program the user gave a control token.
    Script {},
    /// A plugin, with the capabilities approved for it. Never the user, whoever clicked.
    Plugin { plugin: PluginId },
    /// The program of an app tab: it answers, and asks nothing.
    App { tab: TabId },
    /// What a page or an app in a tab says through the window that shows it.
    TabHost { tab: TabId },
    /// The core itself.
    Core {},
}

/// (A derived one would take an array for the record.)
impl<'de> serde::Deserialize<'de> for Caller {
    fn deserialize<D: serde::Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        fn read(mut fields: Fields) -> Result<Caller, serde_json::Error> {
            const KINDS: &[&str] = &["user_here", "user_in_browser", "user_elsewhere", "agent", "sandboxed", "script", "plugin", "app", "tab_host", "core"];
            Ok(match fields.needed::<String>("kind")?.as_str() {
                "user_here" => Caller::UserHere {},
                "user_in_browser" => Caller::UserInBrowser { device: fields.needed("device")? },
                "user_elsewhere" => Caller::UserElsewhere { machine: fields.needed("machine")? },
                "agent" => Caller::Agent { agent: fields.needed("agent")?, role: fields.needed("role")? },
                "sandboxed" => Caller::Sandboxed { sandbox: fields.needed("sandbox")?, session: fields.needed("session")? },
                "script" => Caller::Script {},
                "plugin" => Caller::Plugin { plugin: fields.needed("plugin")? },
                "app" => Caller::App { tab: fields.needed("tab")? },
                "tab_host" => Caller::TabHost { tab: fields.needed("tab")? },
                "core" => Caller::Core {},
                other => return Err(serde::de::Error::unknown_variant(json::short(other), KINDS)),
            })
        }
        read(Fields::deserialize(from)?).map_err(|error| D::Error::custom(json::why(&error)))
    }
}

impl Caller {
    /// The user, wherever they are.
    pub fn is_user(&self) -> bool {
        matches!(self, Self::UserHere {} | Self::UserInBrowser { .. } | Self::UserElsewhere { .. })
    }
}

impl HasIds for Caller {
    fn each_id(&mut self, see: SeeId<'_>) {
        match self {
            Self::UserInBrowser { device } => device.each_id(see),
            Self::Agent { agent, .. } => agent.each_id(see),
            Self::Sandboxed { session, .. } => session.each_id(see),
            Self::Plugin { plugin } => plugin.each_id(see),
            Self::App { tab } | Self::TabHost { tab } => tab.each_id(see),
            // (a machine as such isn't a thing on a machine)
            Self::UserHere {} | Self::UserElsewhere { .. } | Self::Script {} | Self::Core {} => {}
        }
    }
}

/// Where something runs. Always said, never assumed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[cfg_attr(feature = "export", derive(ts_rs::TS, schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum Placement {
    /// On the machine itself, as the user.
    Host,
    /// No launch makes one yet: asking for it is refused.
    Sandbox(SandboxId),
}
no_ids!(Placement);

#[cfg(test)]
mod samples {
    use super::*;
    use crate::sample::{Sample, Source};

    impl Sample for Caller {
        fn sample(from: &mut Source) -> Self {
            let makers: &[fn(&mut Source) -> Self] = &[
                |_| Self::UserHere {},
                |from| Self::UserInBrowser { device: Sample::sample(from) },
                |from| Self::UserElsewhere { machine: Sample::sample(from) },
                |from| Self::Agent { agent: Sample::sample(from), role: Sample::sample(from) },
                |from| Self::Sandboxed { sandbox: Sample::sample(from), session: Sample::sample(from) },
                |_| Self::Script {},
                |from| Self::Plugin { plugin: Sample::sample(from) },
                |from| Self::App { tab: Sample::sample(from) },
                |from| Self::TabHost { tab: Sample::sample(from) },
                |_| Self::Core {},
            ];
            from.one_of(makers)(from)
        }
    }
    impl Sample for Placement {
        fn sample(from: &mut Source) -> Self {
            if bool::sample(from) { Self::Host } else { Self::Sandbox(Sample::sample(from)) }
        }
    }
}
