//! What agents, jobs and scripts may do: what the user chose, and what each agent got from whoever started it. What they
//! come to for one command, `deckhand_protocol::authority` says.
//!
//! **Stored are only the choices and where each agent comes from.** What follows from them, `work_out` says, after each change
//! and when the core starts. So a change holds for every agent from the next turn on, however it was started, and nothing
//! that was worked out by another core is ever used.
//!
//! **What can't be read never allows more:**
//!
//! | In the store | What holds |
//! |---|---|
//! | no row | what a new Deckhand has, or what holds everywhere |
//! | a choice that this core doesn't know, like one about an area of a newer one | the strictest for what it is about. The rest counts |
//! | a row that can't be read | `Policy::unread` for everybody there, and no choice for another place widens it. Only the user's next choice there replaces it |
//! | an agent without a row, or with one that can't be read | it may nothing, and neither may those that it started |
//!
//! **An agent has what it was given for as long as it can come back,** and not only while its program runs. So nothing is said here
//! when that ends: then its token is gone, and with it all that it could do. It goes on with the rights that follow by then.

mod choice;
mod origin;
#[cfg(test)]
mod proofs;

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::LazyLock,
};

use deckhand_protocol::{
    authority::v1,
    caller::AgentRole,
    command::desk::{Done, PolicySet, StandingApprovalAdd, StandingApprovalRevoke},
    error::{ErrorCode, Refusal},
    id::{AgentId, ProjectId},
    number::Count,
    policy::{AgentRights, Level, Policies, Policy as Rules, PolicyChange, PolicyPreset, ProjectPolicy, StandingApproval},
    view::{PolicyView, PolicyWithin, SettingsView},
    which::{Place, Yes},
};

use crate::{
    engine::{Cx, Handle, Outcome},
    model::{
        Domain, Model,
        rows::{State as _, state},
    },
    views::See,
};
use choice::Choice;
pub use origin::{Origin, StartedBy};

/// What a new Deckhand has.
const NEW: Level = Level::Balanced;

state! {
    pub struct Policy {
        /// What the user chose, in order: everywhere under `None`, and in each project where they chose otherwise. The row for
        /// everywhere begins with a preset for all.
        chosen: Kept<Option<ProjectId>, Vec<Choice>> = "policy",
        /// By their number. `None`: it was taken back, and its number is never another one's.
        approvals: Kept<Count, Option<StandingApproval>> = "standing_approvals",
        origins: Kept<AgentId, Origin> = "agent_origins",
        /// What the user's choices come to.
        set: Live<(), Policies>,
        /// What each agent that is there may do.
        rights: Live<AgentId, AgentRights>,
    }
}
#[derive(Debug)]
pub enum News {
    /// The user chose something else for agents or scripts. It holds from now on.
    Set(PolicySet),
}

impl Policy {
    fn set(&self) -> &Policies {
        static NOT_YET: LazyLock<Policies> = LazyLock::new(|| Policies::new(Rules::unread()));
        self.set.get(&()).unwrap_or(&NOT_YET)
    }
    /// What holds where no project says otherwise.
    pub fn everywhere(&self) -> &Rules {
        &self.set().everywhere
    }
    /// Where this core can't read what the user chose.
    fn unread(&self) -> BTreeSet<Option<ProjectId>> {
        // (a row that names no place counts for all)
        self.chosen.unread().chain(self.chosen.has_unread_key().then_some(None)).collect()
    }
    fn chosen_at(&self, place: &Option<ProjectId>) -> Vec<PolicyChange> {
        self.chosen.get(place).into_iter().flatten().filter_map(Choice::counts).collect()
    }
    /// What the user's choices come to now.
    fn all_set(&self) -> Policies {
        let unread = self.unread();
        let is_new = self.chosen.get(&None).is_none() && !unread.contains(&None);
        let mut all = Policies::new(if is_new { Rules::preset(NEW) } else { Rules::unread() });
        for place in self.chosen.iter().map(|(place, _)| place).filter(|place| !unread.contains(place)) {
            // (scripts belong to no project, whatever a row says)
            self.chosen_at(place).into_iter().for_each(|choice| drop(all.change(place.as_ref(), choice)));
        }
        let of_a_project = |changes: Vec<PolicyChange>| changes.into_iter().filter(|change| !matches!(change, PolicyChange::Script(_))).collect::<Vec<_>>();
        if unread.contains(&None) {
            for at in 0..all.projects.len() {
                let least = all.within(Some(&all.projects[at].project)).both(&all.everywhere);
                all.projects[at].changes = of_a_project(least.unlike(&all.everywhere));
            }
            all.projects.retain(|own| !own.changes.is_empty());
        }
        let closed = of_a_project(all.everywhere.both(&Rules::unread()).choices());
        all.projects.extend(unread.into_iter().flatten().map(|project| ProjectPolicy { project, changes: closed.clone() }));
        all.approvals = self.approvals.iter().filter_map(|(_, approval)| approval.clone()).collect();
        let last = self.approvals.unread().chain(self.approvals.iter().map(|(id, _)| *id)).max();
        all.next_approval = Count::new(last.unwrap_or_default().get() + 1).unwrap_or(Count::MAX);
        all
    }

    /// What each agent has now, from the top of its chain.
    fn all_rights(&self, set: &Policies) -> BTreeMap<AgentId, AgentRights> {
        let mut found = BTreeMap::new();
        self.origins.iter().for_each(|(agent, _)| drop(self.rights_from(agent, set, &mut found)));
        let is_there = |agent: &AgentId| self.origins.get(agent).is_some_and(|origin| !origin.forgotten);
        found.into_iter().filter_map(|(agent, rights)| rights.filter(|_| is_there(&agent)).map(|rights| (agent, rights))).collect()
    }
    fn rights_from(&self, agent: &AgentId, set: &Policies, found: &mut BTreeMap<AgentId, Option<AgentRights>>) -> Option<AgentRights> {
        if let Some(rights) = found.get(agent) {
            return rights.clone();
        }
        // (whoever would come from themselves has nothing)
        found.insert(*agent, None);
        let origin = self.origins.get(agent)?;
        let parent = origin.parent().and_then(|parent| match &self.origins.get(parent)?.by {
            // What it starts here is on another machine for it, and gets no more than what it has at home.
            StartedBy::Elsewhere { rights } => Some((**rights).clone()),
            _ => self.rights_from(parent, set, found),
        });
        let rights = origin.rights(parent.as_ref(), set);
        found.insert(*agent, rights.clone());
        rights
    }

    /// Everything that follows from what is stored. Whoever changes a stored table here calls this.
    fn work_out(&mut self) {
        // Whoever is forgotten has a row as long as somebody that it started has one. (One that can't be read can be anybody's.)
        while !self.origins.has_unread() {
            let parents: BTreeSet<_> = self.origins.iter().filter_map(|(_, origin)| origin.parent().copied()).collect();
            if self.origins.remove_each(|agent, origin| origin.forgotten && !parents.contains(agent)).is_empty() {
                break;
            }
        }
        let set = self.all_set();
        let rights = self.all_rights(&set);
        // (what is as it was is left alone, so that no view is built again for it)
        if self.set.get(&()) != Some(&set) {
            self.set.insert((), set);
        }
        self.rights.remove_each(|agent, _| !rights.contains_key(agent));
        for (agent, rights) in rights {
            if self.rights.get(&agent) != Some(&rights) {
                self.rights.insert(agent, rights);
            }
        }
    }

    /// What holds, and what each agent may, follows from what is stored: worked out once more, it is the same.
    pub(crate) fn check_all(&self) {
        let set = self.all_set();
        assert_eq!(set.check(), Ok(()));
        assert_eq!(self.set(), &set, "what holds isn't what was chosen");
        let rights = self.all_rights(&set);
        assert!(self.rights.iter().eq(rights.iter()), "an agent has other rights than those that follow");
        for (agent, origin) in self.origins.iter().filter(|_| !self.origins.has_unread()) {
            assert!(!origin.forgotten || self.origins.iter().any(|(_, other)| other.parent() == Some(agent)), "{agent} has a row for nobody");
        }
    }

    fn choose(&mut self, place: &Option<ProjectId>, change: PolicyChange) -> Result<(), Refusal> {
        let mut set = self.set().clone();
        let shown = match place {
            None => Some(set.everywhere.choices()),
            Some(project) => set.projects.iter().find(|own| own.project == *project).map(|own| own.changes.clone()),
        };
        // (it says whether that can be chosen there at all)
        set.change(place.as_ref(), change.clone())?;
        let mut row = if self.unread().contains(place) {
            // Everything else stays as it was shown: one choice doesn't open what nobody can read.
            shown.into_iter().flatten().map(Choice::Known).collect()
        } else {
            let first = || place.is_none().then_some(Choice::Known(PolicyChange::Preset(PolicyPreset { preset: NEW, role: None })));
            self.chosen.get(place).cloned().unwrap_or_else(|| first().into_iter().collect())
        };
        self.chosen.let_go_of(|key| key == Some(place) || key.is_none() && place.is_none());
        if matches!(change, PolicyChange::Follow(_)) {
            self.chosen.remove(place);
        } else {
            row.retain(|there| !there.is_replaced_by(&change));
            row.push(Choice::Known(change));
            self.chosen.insert(*place, row);
        }
        self.work_out();
        Ok(())
    }
}

/// What this agent may do now, whoever started it and whatever was changed since. `None`: nothing.
pub fn rights_of<'a>(model: &'a Model, agent: &AgentId) -> Option<&'a AgentRights> {
    model.policy.rights.get(agent)
}
/// **This comes first, whoever starts an agent:** it writes down where its rights come from, in the unit that makes the agent and
/// before `launch::start`. Without it the agent may nothing. Refused if whoever starts it may not start one there.
///
/// One that goes on needs no word, unless it does so in another project or confined otherwise. Then this is called for it again,
/// and it stays whose it was, whatever `origin.by` says. (Who may have it go on, `authority` has decided before: the row of
/// `agent.resume` lets whoever started it, and those who may handle all that is the user's.)
pub fn begins(cx: &mut Cx<'_>, agent: AgentId, origin: Origin) -> Result<(), Refusal> {
    let policy = &mut cx.model.policy;
    let (may_start, origin) = match policy.origins.get(&agent) {
        Some(before) => (true, before.goes_on(origin)),
        None => (origin.parent().is_none_or(|parent| policy.rights.get(parent).is_some()), origin),
    };
    policy.origins.insert(agent, origin);
    policy.work_out();
    let may = may_start && policy.rights.get(&agent).is_some();
    if may { Ok(()) } else { Err(Refusal::new(ErrorCode::GivenLess, "Whoever would start this agent may not start one there.")) }
}
/// It can never go on. **Whoever keeps its record calls this,** in the unit in which that goes, and nobody when only its program
/// ends.
pub fn forgotten(cx: &mut Cx<'_>, agent: &AgentId) {
    let policy = &mut cx.model.policy;
    if let Some(origin) = policy.origins.change(agent) {
        origin.forgotten = true;
        policy.work_out();
    }
}
/// What the user approves of, for an agent of this role in this project: to be told to it when it starts, and after each
/// compaction. It is told, and decides nothing.
pub fn standing<'a>(model: &'a Model, project: &'a ProjectId, role: AgentRole) -> impl Iterator<Item = &'a StandingApproval> {
    model.policy.set().standing(project, role)
}
/// The import: `settings` of v1's workspace file become what is chosen everywhere.
pub fn import(cx: &mut Cx<'_>, settings: &serde_json::Value) {
    let policy = &mut cx.model.policy;
    let choices = v1::Settings::read(settings).policy().choices();
    policy.chosen.insert(None, choices.into_iter().map(Choice::Known).collect());
    policy.work_out();
}

impl Domain for Policy {
    fn start(cx: &mut Cx<'_>) {
        cx.model.policy.work_out();
    }
    /// (Working it all out once more would take most of the time of a turn that is about something else.)
    fn check(model: &Model) {
        if model.policy.tables().iter().filter(|table| table.take_moved()).count() > 0 {
            model.policy.check_all();
        }
    }
}

impl Handle for PolicySet {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let place = if let Place::Project(project) = &self.place { Some(*project) } else { None };
        cx.model.policy.choose(&place, self.change.clone())?;
        cx.tell(News::Set(self));
        Ok(Done {}.into())
    }
}
impl Handle for StandingApprovalAdd {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let mut set = cx.model.policy.set().clone();
        set.approve(self, cx.now().wall)?;
        let new = set.approvals.pop().expect("just approved");
        cx.model.policy.approvals.insert(new.id, Some(new));
        cx.model.policy.work_out();
        Ok(Done {}.into())
    }
}
impl Handle for StandingApprovalRevoke {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        cx.model.policy.set().clone().revoke(&self)?;
        cx.model.policy.approvals.insert(self.approval, None);
        cx.model.policy.work_out();
        Ok(Done {}.into())
    }
}

pub fn in_settings(see: &See<'_>, view: &mut SettingsView) {
    let policy = &see.model.policy;
    let set = policy.set();
    let names = |rules: &Rules| AgentRole::ALL.iter().map(|role| (*role, rules.name(*role))).collect();
    let within = |own: &ProjectPolicy| {
        let rules = set.within(Some(&own.project));
        PolicyWithin { project: own.project, level: rules.level, names: names(&rules), policy: see.only_here(rules) }
    };
    view.policy = PolicyView {
        level: set.everywhere.level,
        names: names(&set.everywhere),
        within: set.projects.iter().map(within).collect(),
        unread: policy.unread().into_iter().map(|place| place.map_or(Place::Default(Yes), Place::Project)).collect(),
        set: see.only_here(set.clone()),
    };
}
