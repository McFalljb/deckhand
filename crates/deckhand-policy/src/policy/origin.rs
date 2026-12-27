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
    /// The user, or Deckhand itself. It has what is set for its role, and of that no more than was `asked` (its profile only reads).
    User {
        role: AgentRole,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        asked: Option<Box<Bounds>>,
    },
    /// Another agent, and it never has more than that one. `place`: `OwnSession` if it is in that one's own session, and
    /// `PairedMachines` if it is on another machine. Whatever else this says, how far their projects are from each other is asked each
    /// time (`between`). The rest is as in `Starting`.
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
    /// make a child somebody that the user started. What was asked for it is what `now` says: its profile can be another one by now.
    /// `starters`: the project of whoever started it. A session is in one project.
    pub(super) fn goes_on(&self, now: &Self, starters: Option<ProjectId>) -> Self {
        let mut goes_on = Self { by: self.by.clone(), forgotten: self.forgotten, ..now.clone() };
        if let (StartedBy::Agent { asked, .. }, StartedBy::Agent { asked: now, .. }) | (StartedBy::User { asked, .. }, StartedBy::User { asked: now, .. }) = (&mut goes_on.by, &now.by) {
            asked.clone_from(now);
        }
        // (how far it is from somebody else says nothing)
        let said = if let StartedBy::Agent { agent, place, .. } = &now.by { self.parent().filter(|it| *it == agent).map(|_| *place) } else { None };
        if said.is_some() || self.project != now.project {
            goes_on.is_in_its_session(said == Some(Reach::OwnSession) && now.project == starters);
        }
        goes_on
    }
    /// Whether it is in the session of whoever started it, now that one of them went on.
    pub(super) fn is_in_its_session(&mut self, is_in: bool) {
        if let StartedBy::Agent { place, .. } = &mut self.by {
            *place = if is_in { Reach::OwnSession } else { Reach::AllLocal };
        }
    }
    /// How far whoever started it has to reach to get to where it is now. `between`: how far their projects are from each other.
    pub(super) fn from(&self, starter: &Self, between: Reach) -> Reach {
        match (&starter.by, &self.by) {
            // (the way between the two machines has been counted by then: `AgentRights::visiting`)
            (StartedBy::Elsewhere(_), _) => Reach::AllLocal,
            (_, StartedBy::Agent { place: place @ (Reach::OwnSession | Reach::PairedMachines), .. }) => *place,
            _ => between,
        }
    }
    pub(super) fn parent(&self) -> Option<&AgentId> {
        if let StartedBy::Agent { agent, .. } = &self.by { Some(agent) } else { None }
    }
    /// `parent`: how whoever started it stands. `None`: nobody knows what it may. `place`: how far from there it is now.
    pub(super) fn rights(&self, parent: Option<&Standing>, place: Reach, set: &Policies) -> Option<Standing> {
        let (project, confinement, shell) = (self.project.as_ref(), self.confinement, self.shell);
        match &self.by {
            StartedBy::User { role, asked } => {
                let less = |it: AgentRights| if let Some(asked) = asked { AgentRights { bounds: it.bounds.both(asked), ..it } } else { it };
                set.rights(project, *role, confinement, shell).map(|it| Ok(less(it)))
            }
            StartedBy::Agent { beside, for_job, asked, .. } => {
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
