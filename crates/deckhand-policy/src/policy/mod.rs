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
//! **An agent whose starter doesn't get to it may nothing either,** as long as that is so: a setting changed, a link between their
//! projects was taken away, or one of the two went to another project. It hears what would help. One from another machine is in no
//! project here, so for it all of them are equally far.
//!
//! **An agent has what it was given for as long as it can come back,** and not only while its program runs. So nothing is said here
//! when that ends: then its token is gone, and with it all that it could do. It goes on with the rights that follow by then.

mod choice;
#[cfg(test)]
mod matrix;
mod origin;
#[cfg(test)]
mod proofs;
#[cfg(any(test, feature = "testing"))]
pub mod testing;

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::LazyLock,
};

use deckhand_protocol::{
    caller::AgentRole,
    command::desk::{Done, PolicySet, StandingApprovalAdd, StandingApprovalRevoke},
    error::{ErrorCode, Refusal},
    id::{AgentId, ProjectId},
    number::Count,
    policy::{AgentRights, Control, Decision, Level, Policies, Policy as Rules, PolicyChange, PolicyFollow, PolicyPreset, Reach, StandingApproval, Stranded},
    view::{PolicyView, PolicyWithin, SettingsView, ViewName, Views},
    which::{Place, Yes},
};

use crate::{
    engine::{
        Cx, Handle, Outcome,
        above::{self, ForEngine},
        command::commands,
    },
    model::{
        Domain, Model,
        rows::{State as _, Unread, state},
    },
    views::See,
};
use choice::Choice;
pub use origin::{AtHome, Origin, StartedBy};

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
        /// What each agent that is there may do, or why it may nothing.
        rights: Live<AgentId, Standing>,
        /// Told: which two projects, the first of them first, are nearer to each other than any others: `near`.
        near: Live<(ProjectId, ProjectId), Reach>,
    }
}
type Standing = Result<AgentRights, Stranded>;
#[derive(Debug)]
pub enum News {
    /// Effective rights changed without a settings edit (a move, a new confinement or project links).
    Rights,
    /// The user chose something else for agents or scripts. It holds from now on. `before`: what held at that place until then.
    Set { set: PolicySet, before: Box<Rules>, back: Back },
}
/// How what held before can be had again.
#[derive(Debug, Clone, PartialEq)]
pub enum Back {
    /// It holds still: nothing else was chosen than what there was.
    AsItWas,
    /// By this one choice, at the same place.
    By(PolicyChange),
    /// Only by several, one after the other. (Between two of them something could be open that was closed before and is afterwards.)
    ByNone,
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
    /// Every level that holds somewhere: where no project says otherwise, and in each that does.
    pub fn levels(&self) -> impl Iterator<Item = Level> {
        let set = self.set();
        [None].into_iter().chain(set.projects.iter().map(|own| Some(&own.project))).map(|place| set.within(place).level)
    }
    /// Where this core can't read what the user chose.
    fn unread(&self) -> BTreeSet<Option<ProjectId>> {
        // (a row that names no place counts for all)
        self.chosen.unread().chain(self.chosen.has_unread_key().then_some(None)).collect()
    }
    /// What the user's choices come to now.
    fn all_set(&self) -> Policies {
        let unread = self.unread();
        let is_new = self.chosen.get(&None).is_none() && !unread.contains(&None);
        let mut all = Policies::new(if is_new { Rules::preset(Level::NEW) } else { Rules::unread() });
        for (place, row) in self.chosen.iter().filter(|(place, _)| !unread.contains(place)) {
            // (scripts belong to no project, whatever a row says)
            row.iter().filter_map(Choice::counts).for_each(|choice| drop(all.change(place.as_ref(), choice)));
        }
        all.unread = unread.into_iter().map(|place| place.map_or(Place::Default(Yes), Place::Project)).collect();
        all.approvals = self.approvals.iter().filter_map(|(_, approval)| approval.clone()).collect();
        let last = self.approvals.unread().chain(self.approvals.iter().map(|(id, _)| *id)).max();
        all.next_approval = Count::new(last.unwrap_or_default().get() + 1).unwrap_or(Count::MAX);
        all
    }

    /// What each agent has now, from the top of its chain.
    fn all_rights(&self, set: &Policies) -> BTreeMap<AgentId, Standing> {
        let mut found = BTreeMap::new();
        self.origins.iter().for_each(|(agent, _)| drop(self.rights_from(agent, set, &mut found)));
        let is_there = |agent: &AgentId| self.origins.get(agent).is_some_and(|origin| !origin.forgotten);
        found.into_iter().filter_map(|(agent, rights)| rights.filter(|_| is_there(&agent)).map(|rights| (agent, rights))).collect()
    }
    fn rights_from(&self, agent: &AgentId, set: &Policies, found: &mut BTreeMap<AgentId, Option<Standing>>) -> Option<Standing> {
        if let Some(rights) = found.get(agent) {
            return rights.clone();
        }
        // (whoever would come from themselves has nothing)
        found.insert(*agent, None);
        let rights = self.rights_by(self.origins.get(agent)?, set, found);
        found.insert(*agent, rights.clone());
        rights
    }
    fn rights_by(&self, origin: &Origin, set: &Policies, found: &mut BTreeMap<AgentId, Option<Standing>>) -> Option<Standing> {
        let starter = origin.parent().and_then(|parent| self.origins.get(parent));
        let place = starter.map_or(Reach::AllLocal, |starter| origin.from(starter, self.between(starter.project, origin.project)));
        let parent = origin.parent().and_then(|parent| self.rights_from(parent, set, found));
        origin.rights(parent.as_ref(), place, set)
    }
    /// The row of an agent that begins, or goes on, like `now`. Refused if whoever would start it isn't there, if it can never go on, and
    /// if there is one that this core can't read.
    fn row_of(&self, agent: &AgentId, now: &Origin) -> Result<Origin, Refusal> {
        let row = match self.origins.find(agent) {
            None => now.parent().is_none_or(|parent| self.rights.get(parent).is_some()).then(|| now.clone()),
            Some(Err(Unread)) => return Err(Refusal::new(ErrorCode::CoreOutdated, "A newer Deckhand has written what this agent may, and this one can't read it.")),
            Some(Ok(before)) => {
                let starters = before.parent().and_then(|parent| self.origins.get(parent)?.project);
                (!before.forgotten).then(|| before.goes_on(now, starters))
            }
        };
        row.ok_or_else(given_less)
    }

    fn between(&self, one: Option<ProjectId>, other: Option<ProjectId>) -> Reach {
        match one.zip(other) {
            Some((one, other)) if one == other => Reach::SameProject,
            Some((one, other)) => self.near.get(&(one.min(other), one.max(other))).copied().unwrap_or(Reach::AllLocal),
            None => Reach::AllLocal,
        }
    }

    /// Everything that follows from what is stored, and from what is near. Whoever changes a table of that calls this.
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

    /// The one choice that sets this place back to what was chosen there before that change, **tried on what is chosen now** and not worked out
    /// from what the change is about: a preset sets much at once. In a project not only what holds counts, but also which of that is its own:
    /// the rest goes on following what holds everywhere.
    fn back(&self, place: Option<&ProjectId>, before: &Policies) -> Back {
        let (now, was, is) = (self.set(), its_own(before, place), its_own(self.set(), place));
        // (what nobody could read here is gone now. That no choice brings back)
        if now.unread != before.unread {
            return Back::ByNone;
        }
        if is == was {
            return Back::AsItWas;
        }
        let gives_back = |by: &PolicyChange| {
            let mut set = now.clone();
            set.change(place, by.clone()).is_ok() && its_own(&set, place) == was
        };
        // If one choice does it, it is one of these: to follow, the only thing that is otherwise, something that the project had chosen, or a
        // preset.
        let follow = PolicyChange::Follow(PolicyFollow {});
        let otherwise = Some(was[0].unlike(&is[0])).filter(|all| all.len() == 1).into_iter().flatten();
        let own = before.projects.iter().filter(|own| Some(&own.project) == place).flat_map(|own| own.changes.clone());
        let roles = || [None].into_iter().chain(AgentRole::ALL.iter().copied().map(Some));
        let presets = Level::ALL.iter().flat_map(|preset| roles().map(|role| PolicyChange::Preset(PolicyPreset { preset: *preset, role })));
        [follow].into_iter().chain(otherwise).chain(own).chain(presets).find(gives_back).map_or(Back::ByNone, Back::By)
    }
    fn choose(&mut self, place: &Option<ProjectId>, change: PolicyChange) -> Result<(), Refusal> {
        change.fits(place.as_ref())?;
        let mut row = match self.chosen.get(place) {
            Some(row) if !self.unread().contains(place) => row.clone(),
            // The first choice for a project is its only one. For everywhere, and where nobody can read what was chosen, all else
            // stays as it is.
            None if place.is_some() && !self.unread().contains(place) => vec![],
            _ => self.set().choices(place.as_ref()).into_iter().map(Choice::Known).collect(),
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

/// What is chosen at this place, so that two of these are the same just if nobody could ever tell the two places apart: of a project what it
/// comes to on two sets of rules that have nothing in common. What it chose itself is the same on both, and all else follows them.
fn its_own(set: &Policies, place: Option<&ProjectId>) -> Vec<Rules> {
    if place.is_none() {
        return vec![set.everywhere.clone()];
    }
    let least = Rules::unread();
    let mut most = Rules { level: Level::Free, ..least.clone() };
    for role in most.roles.values_mut() {
        (role.control, role.reach) = (Control::Deckhand, Reach::PairedMachines);
        role.capabilities.values_mut().chain(role.acts.values_mut()).for_each(|decision| *decision = Decision::Allow);
    }
    [least, most].map(|everywhere| Policies { everywhere, unread: vec![], ..set.clone() }.within(place)).into()
}

/// What this agent may do now, whoever started it and whatever was changed since. `None`: nothing.
pub fn rights_of<'a>(model: &'a Model, agent: &AgentId) -> Option<&'a AgentRights> {
    stands(model, agent).ok()
}
/// The same for `authority`. An error: it may nothing, and hears why if somebody knows.
pub fn stands<'a>(model: &'a Model, agent: &AgentId) -> Result<&'a AgentRights, Option<&'a Stranded>> {
    model[Policy].rights.get(agent).map_or(Err(None), |standing| standing.as_ref().map_err(Some))
}
/// **How far two projects of this machine are from each other,** for whoever asks how far an agent has to reach. One is near to nobody that
/// is in none.
pub fn between(model: &Model, one: Option<ProjectId>, other: Option<ProjectId>) -> Reach {
    model[Policy].between(one, other)
}
/// `memory` says which projects are nearer to each other than others, all of them each time: those that the user linked, and several that
/// are one, like a repository and its worktrees. It holds for every agent from now on.
pub fn near(cx: &mut Cx<'_>, all: BTreeMap<(ProjectId, ProjectId), Reach>) {
    let policy = &mut cx.model[Policy];
    if policy.near.iter().eq(&all) {
        return;
    }
    assert!(all.keys().all(|(one, other)| one < other), "two projects are near to each other in both orders, or one to itself");
    policy.near.remove_each(|pair, _| !all.contains_key(pair));
    for (pair, at) in all {
        policy.near.insert(pair, at);
    }
    policy.work_out();
    cx.tell(News::Rights);
}
/// All that `near` said.
pub fn all_near(model: &Model) -> impl Iterator<Item = (&(ProjectId, ProjectId), &Reach)> {
    model[Policy].near.iter()
}
/// Whether the user chose something for this project alone, or somebody works there: then it stays the one that it is, by its id.
pub fn knows(model: &Model, project: ProjectId) -> bool {
    let policy = &model[Policy];
    policy.chosen.get(&Some(project)).is_some() || policy.chosen.has_unread() || policy.origins.iter().any(|(_, origin)| origin.project == Some(project) && !origin.forgotten)
}
/// Where an agent works and what confines it, as whoever started it said. `None`: nobody knows it.
pub fn origin<'a>(model: &'a Model, agent: &AgentId) -> Option<&'a Origin> {
    model[Policy].origins.get(agent)
}
/// **This comes first, whoever starts an agent:** it writes down where its rights come from, in the unit that makes the agent and
/// before `launch::start`. Without it the agent may nothing. Refused if whoever starts it may not start one there: it says which
/// setting it takes, if one helps.
///
/// One that goes on needs no word, unless it does so in another project or confined otherwise. Then this is called for it again,
/// and it stays whose it was, whatever `origin.by` says. **Only whether it is in its starter's own session counts of that:** the
/// `place` of a `StartedBy::Agent` that names them, whoever has it go on. (Who may have it go on, `authority` has decided before: the
/// row of `agent.resume` lets whoever started it, and those who may handle all that is the user's.)
///
/// **For one of another machine it only says that it is one,** and is never refused. What that one may, `visits` says, and until then it
/// may nothing.
pub fn begins(cx: &mut Cx<'_>, agent: AgentId, origin: Origin) -> Result<(), Refusal> {
    let expected = cfg!(debug_assertions).then(|| would(cx.model, &agent, &origin).ok());
    let policy = &mut cx.model[Policy];
    let before = policy.origins.get(&agent);
    let resumes = before.is_some();
    let goes = before.is_some_and(|before| before.project != origin.project);
    let origin = policy.row_of(&agent, &origin)?;
    let is_visitor = matches!(origin.by, StartedBy::Elsewhere(_));
    if goes {
        policy.origins.change_each(|_, other| {
            if other.parent() == Some(&agent) {
                other.is_in_its_session(false);
            }
        });
    }
    policy.origins.insert(agent, origin);
    policy.work_out();
    if resumes && !is_visitor {
        cx.tell(News::Rights);
    }
    let has = stands(cx.model, &agent);
    debug_assert!(expected.is_none_or(|expected| expected.as_ref() == has.ok()), "{agent} was to have other rights than it has");
    has.map(drop).or_else(|why| if is_visitor { Ok(()) } else { Err(why.map_or_else(given_less, Stranded::why)) })
}
/// What the agent would have if it began, or went on, like this: what `begins` comes to, and nothing is written down. An error: why
/// that would refuse it.
pub fn would(model: &Model, agent: &AgentId, origin: &Origin) -> Result<AgentRights, Refusal> {
    let policy = &model[Policy];
    let row = policy.row_of(agent, origin)?;
    // (whoever would come from themselves has nothing)
    let mut found = BTreeMap::from([(*agent, None)]);
    policy.rights_by(&row, policy.set(), &mut found).ok_or_else(given_less)?.map_err(|why| why.why())
}
fn given_less() -> Refusal {
    Refusal::new(ErrorCode::GivenLess, "Whoever would start this agent may not start one there.")
}
/// What an agent of another machine (`StartedBy::Elsewhere`) has there *now*. Whoever it started here follows from it in the same
/// unit. **This never refuses anything, also if that comes to nothing here:** so no unit is undone for it, and what was taken away
/// stays away.
///
/// While the other machine can't be reached, its last word goes on counting for those that the agent started here (the user here can
/// take it away at any time by their own settings). Whoever has the link says this with each new one *before* it passes anything on,
/// and whenever something changed at home.
pub fn visits(cx: &mut Cx<'_>, agent: &AgentId, rights: impl Into<Option<AgentRights>>) {
    let policy = &mut cx.model[Policy];
    if let Some(StartedBy::Elsewhere(at_home)) = policy.origins.change(agent).map(|origin| &mut origin.by) {
        at_home.rights = rights.into().map(Box::new);
        policy.work_out();
    }
}
/// It can never go on. **Whoever keeps its record calls this,** in the unit in which that goes, and nobody when only its program
/// ends.
pub fn forgotten(cx: &mut Cx<'_>, agent: &AgentId) {
    let policy = &mut cx.model[Policy];
    if let Some(origin) = policy.origins.change(agent) {
        origin.forgotten = true;
        policy.work_out();
        cx.tell(News::Rights);
    }
}
/// What the user approves of, for an agent of this role in this project: to be told to it when it starts, and after each
/// compaction. It is told, and decides nothing.
pub fn standing<'a>(model: &'a Model, project: &'a ProjectId, role: AgentRole) -> impl Iterator<Item = &'a StandingApproval> {
    model[Policy].set().standing(project, role)
}

/// No visitor may ask the local window, even through an agent it started here.
fn may_ask_here(model: &Model, agent: &AgentId) -> bool {
    let origins = &model[Policy].origins;
    let mut current = *agent;
    for _ in 0..origins.len() {
        if current.machine.is_some() {
            return false;
        }
        match origins.get(&current).map(|origin| &origin.by) {
            Some(StartedBy::User { .. }) => return true,
            Some(StartedBy::Agent { agent, .. }) => current = *agent,
            Some(StartedBy::Elsewhere(_)) | None => return false,
        }
    }
    false
}

/// What it does for the engine.
pub const FOR_ENGINE: above::Rights = above::Rights { stands, may_ask_here, everywhere: |model| model[Policy].everywhere() };

impl Domain for Policy {
    const FOR_ENGINE: ForEngine = ForEngine::Rights(FOR_ENGINE);
    commands! { PolicySet StandingApprovalAdd StandingApprovalRevoke }
    fn view(view: ViewName, see: &See<'_>, into: &mut Views) {
        if let (ViewName::Settings, Some(all)) = (view, &mut into.settings) {
            in_settings(see, all);
        }
    }
    fn start(cx: &mut Cx<'_>) {
        cx.model[Policy].work_out();
    }
    /// (Working it all out once more would take most of the time of a turn that is about something else.)
    fn check(model: &Model) {
        let mut has_moved = false;
        model[Policy].each_table(&mut |table| has_moved |= table.take_moved());
        if has_moved {
            model[Policy].check_all();
        }
    }
}

impl Handle<Policy> for PolicySet {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let place = if let Place::Project(project) = &self.place { Some(*project) } else { None };
        let before = cx.model[Policy].set().clone();
        cx.model[Policy].choose(&place, self.change.clone())?;
        // (most choices give one more and another less, so none is told apart)
        cx.lasts();
        let back = cx.model[Policy].back(place.as_ref(), &before);
        cx.tell(News::Set { set: self, before: before.within(place.as_ref()).into(), back });
        Ok(Done {}.into())
    }
}
impl Handle<Policy> for StandingApprovalAdd {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let mut set = cx.model[Policy].set().clone();
        set.approve(self, cx.now().wall)?;
        let new = set.approvals.pop().expect("just approved");
        cx.model[Policy].approvals.insert(new.id, Some(new));
        cx.model[Policy].work_out();
        Ok(Done {}.into())
    }
}
impl Handle<Policy> for StandingApprovalRevoke {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        cx.model[Policy].set().clone().revoke(&self)?;
        cx.model[Policy].approvals.insert(self.approval, None);
        cx.model[Policy].work_out();
        cx.lasts();
        Ok(Done {}.into())
    }
}

/// Recomputes the effective policies directly from stored rows without mutating live state.
pub fn stored_policies(model: &Model) -> Policies {
    model[Policy].all_set()
}

/// What holds where no project says otherwise.
pub fn in_settings(see: &See<'_>, view: &mut SettingsView) {
    let set = see.model[Policy].set();
    let names = |rules: &Rules| AgentRole::ALL.iter().map(|role| (*role, rules.name(*role))).collect();
    let within = |project: ProjectId| {
        let rules = set.within(Some(&project));
        PolicyWithin { project, level: rules.level, names: names(&rules), policy: see.only_here(rules) }
    };
    let unread = set.unread.iter().filter_map(|place| if let Place::Project(project) = place { Some(*project) } else { None });
    view.policy = PolicyView {
        level: set.everywhere.level,
        names: names(&set.everywhere),
        within: set.projects.iter().map(|own| own.project).chain(unread).map(within).collect(),
        unread: set.unread.clone(),
        set: see.only_here(set.clone()),
    };
}
