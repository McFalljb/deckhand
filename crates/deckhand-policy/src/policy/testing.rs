//! Agents with rights, for the tests of this package and of those above it.

use deckhand_protocol::{
    agent::Confinement,
    caller::AgentRole,
    command::desk::PolicySet,
    id::{AgentId, ProjectId},
    policy::{Level, Policies, PolicyChange, PolicyPreset, Reach},
    which,
};

use super::{Origin, Policy, StartedBy, begins};
use crate::{
    engine::{Cx, Handle as _, testing::probe::bounds},
    model::Model,
};

/// The agent of a tab, on this level, and maybe further than its session. It is in a project of its own, for which the user
/// chose that.
pub fn may(cx: &mut Cx<'_>, agent: u64, level: Level, reach: Option<Reach>) {
    is_on(cx, AgentId::here(agent), ProjectId::here(agent), level, bounds(reach));
}
/// This agent of a tab is in this project, for which the user chose this level and then the rest.
pub fn is_on(cx: &mut Cx<'_>, agent: AgentId, project: ProjectId, level: Level, rest: impl IntoIterator<Item = PolicyChange>) {
    let preset = PolicyChange::Preset(PolicyPreset { preset: level, role: None });
    for change in [preset].into_iter().chain(rest) {
        drop(PolicySet { change, place: which::Place::Project(project) }.run(cx).unwrap());
    }
    let user = StartedBy::User { role: AgentRole::TabAgent, asked: None };
    begins(cx, agent, Origin::new(user, Some(project), Confinement::None, true)).unwrap();
}
/// What holds everywhere, and in each project that has its own.
pub fn all_set(model: &Model) -> &Policies {
    model[Policy].set()
}
/// For `Cast::at_the_end`.
pub fn check_all(model: &Model) {
    model[Policy].check_all();
}
