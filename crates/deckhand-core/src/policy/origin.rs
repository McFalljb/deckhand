//! Where an agent's rights come from: whoever started it, and what they gave it.

use deckhand_protocol::{
    agent::Confinement,
    caller::AgentRole,
    id::{AgentId, ProjectId},
    policy::{AgentRights, Bounds, Policies, Reach, Starting},
};
use serde::{Deserialize, Serialize};

use super::Standing;

/// What it takes to work out an agent's rights again, whatever the user has set by then. (Whoever adds a limit here sees to it
/// that an older Deckhand can't read a row that has one: then its agent may nothing there, instead of too much.)
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Origin {
    pub by: StartedBy,
    /// Where it works.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<ProjectId>,
    pub confinement: Confinement,
    /// It has one.
    pub shell: bool,
    /// It never comes back, and somebody that it started can.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(super) forgotten: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum StartedBy {
    /// The user, or Deckhand itself. It has what is set for its role.
    User { role: AgentRole },
    /// Another agent, and it never has more than that one. `place`: how far that one has to reach to get to where this one is now.
    /// (If it is from another machine that is always `AllLocal`, whatever this says.) The rest is as in `Starting`.
    Agent {
        agent: AgentId,
        place: Reach,
        beside: bool,
        for_job: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        asked: Option<Box<Bounds>>,
    },
    /// It runs on another machine and asks for something here. Whoever says so knows nothing else: `StartedBy::Elsewhere(AtHome::default())`.
    Elsewhere(AtHome),
}
/// What an agent of another machine has there, by the last word from there. Only `visits` changes it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AtHome {
    /// `None`: there was no word yet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) rights: Option<Box<AgentRights>>,
}

impl Origin {
    pub fn new(by: StartedBy, project: Option<ProjectId>, confinement: Confinement, shell: bool) -> Self {
        Self { by, project, confinement, shell, forgotten: false }
    }
    /// The same agent goes on, and `now` says where and how. It stays whose it was, whoever has it go on: else a restart would
    /// make a child somebody that the user started. `starters`: the project of whoever started it.
    pub(super) fn goes_on(&self, now: &Self, starters: Option<ProjectId>) -> Self {
        // (how far it is from somebody else says nothing)
        let said = if let StartedBy::Agent { agent, place, .. } = &now.by { self.parent().filter(|it| *it == agent).map(|_| *place) } else { None };
        let mut goes_on = Self { by: self.by.clone(), forgotten: self.forgotten, ..now.clone() };
        if said.is_some() || self.project != now.project {
            goes_on.is_apart(starters, said);
        }
        goes_on
    }
    /// It or whoever started it has gone on, maybe in another project. `said`: how far the two are from each other now, if somebody
    /// knows. It is never nearer than their projects are.
    pub(super) fn is_apart(&mut self, starters: Option<ProjectId>, said: Option<Reach>) {
        if let StartedBy::Agent { place, .. } = &mut self.by {
            let is_together = self.project == starters;
            *place = match said {
                Some(said) => said.clamp(if is_together { Reach::OwnSession } else { Reach::LinkedProjects }, Reach::AllLocal),
                None if is_together && starters.is_some() => Reach::SameProject,
                None => Reach::AllLocal,
            };
        }
    }
    pub(super) fn parent(&self) -> Option<&AgentId> {
        if let StartedBy::Agent { agent, .. } = &self.by { Some(agent) } else { None }
    }
    /// `parent`: how whoever started it stands. `None`: nobody knows what it may. `is_visitors`: that one is from another machine.
    pub(super) fn rights(&self, parent: Option<&Standing>, is_visitors: bool, set: &Policies) -> Option<Standing> {
        let (project, confinement, shell) = (self.project.as_ref(), self.confinement, self.shell);
        match &self.by {
            StartedBy::User { role } => set.rights(project, *role, confinement, shell).map(Ok),
            StartedBy::Agent { place, beside, for_job, asked, .. } => {
                // (the way between the two machines has been counted by then: `AgentRights::visiting`)
                let place = if is_visitors { Reach::AllLocal } else { *place };
                let starting = Starting { place, beside: *beside, for_job: *for_job, policies: set, project, confinement, shell, asked: asked.as_deref() };
                Some(match parent? {
                    Ok(parent) => parent.child(&starting),
                    Err(parent) => Err(parent.child(&starting)),
                })
            }
            StartedBy::Elsewhere(at_home) => at_home.rights.as_ref().map(|rights| rights.visiting(set)),
        }
    }
}
