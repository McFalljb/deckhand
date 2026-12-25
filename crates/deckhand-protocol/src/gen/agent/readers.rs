//! Agents of every kind, for whoever holds a text against what each of them may use.

use crate::{
    agent::Confinement,
    authority::{Asker, offers},
    caller::AgentRole,
    catalogue::given::Named,
    policy::{AgentRights, Capability, Decision, Level, Policies, Policy, PolicyCapability, PolicyChange},
};

pub struct One {
    pub who: String,
    pub shell: bool,
    pub rights: AgentRights,
}

impl One {
    /// Whether `deckhand help` names it to them. What the CLI does by itself is there for every line.
    pub fn may(&self, named: Named) -> bool {
        let Named::Command(command) = named else { return true };
        offers(Asker::Agent(&self.rights), command)
    }
}

/// Agents of each role and level, with a shell and without one, in a sandbox and in one that only reads, by what the
/// authority table lets them do. And those whom the user keeps from the desk and from other agents.
pub fn all() -> Vec<One> {
    let mut all = vec![];
    for (role, level) in AgentRole::ALL.iter().flat_map(|role| Level::ALL.iter().map(|level| (*role, *level))) {
        let mut denied = Policies::new(Policy::preset(level));
        for capability in [Capability::Workspace, Capability::Agents] {
            denied.change(None, PolicyChange::Capability(PolicyCapability { role, capability, decision: Decision::Deny })).expect("the user may deny anything");
        }
        let open = Policies::new(Policy::preset(level));
        let kinds =
            [("", &open, Confinement::None), (", kept from the desk", &denied, Confinement::None), (", in a sandbox", &open, Confinement::Sandboxed), (", only reading", &open, Confinement::ReadOnly)];
        for (what, policies, confinement) in kinds {
            all.extend([true, false].into_iter().filter_map(|shell| Some(One { who: format!("{role:?} on {level:?}{what}"), shell, rights: policies.rights(None, role, confinement, shell)? })));
        }
    }
    all
}
