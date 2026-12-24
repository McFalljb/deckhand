//! What an agent may do: its role, preset and scope.

use std::sync::LazyLock;

use deckhand_protocol::{
    id::AgentId,
    policy::{AgentRights, Level, Policy as Rules},
    view::SettingsView,
};

use crate::{
    engine::command::stubs,
    model::{Domain, Model, rows::state},
    views::See,
};

state! {
    pub struct Policy {
        /// What a test says that an agent may. W2-A part 3a works it out, from where the agent's rights come from.
        rights: Live<AgentId, AgentRights>,
    }
}
#[derive(Debug)]
pub enum News {}
impl Domain for Policy {}

impl Policy {
    /// What holds where no project says otherwise. W2-A part 3: until then the preset that a new Deckhand has.
    pub fn everywhere(&self) -> &Rules {
        static NEW: LazyLock<Rules> = LazyLock::new(|| Rules::preset(Level::Balanced));
        &NEW
    }
}

/// What this agent may do now, whoever started it and whatever was changed since. `None`: nothing. Whoever starts one writes down
/// where its rights come from in the same unit, before `launch::start`.
pub fn rights_of(model: &Model, agent: &AgentId) -> Option<AgentRights> {
    model.policy.rights.get(agent).cloned()
}
#[cfg(test)]
pub(crate) fn put(model: &mut Model, agent: AgentId, rights: Option<AgentRights>) {
    match rights {
        Some(rights) => drop(model.policy.rights.insert(agent, rights)),
        None => drop(model.policy.rights.remove(&agent)),
    }
}

pub fn in_settings(_: &See<'_>, _: &mut SettingsView) {}

stubs! {
    desk: PolicySet StandingApprovalAdd StandingApprovalRevoke;
}
