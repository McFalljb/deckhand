//! What agents and scripts may do (`docs/plans/rust-core-rewrite.md` §3.13): the settings, and what one running agent
//! got from them. What they come to for one command is said in `authority`, and nowhere else.
//!
//! A role's policy has five parts. The strictest that applies to a command counts:
//!
//! | Part | Question |
//! |---|---|
//! | `capabilities` | Which areas may it work in: files, git, pages, jobs ...? |
//! | `acts` | Which kinds of change need a yes, whatever the area: deleting, closing, restarting ...? |
//! | `control` | Its own work only, the user's whole workspace, or also Deckhand itself? |
//! | `reach` | How far from its own session? |
//! | `level` | Which rules hold that none of the others can loosen? |

use std::collections::BTreeMap;

use crate::{
    agent::Confinement,
    caller::AgentRole,
    command::{
        CommandName,
        desk::{PolicySet, StandingApprovalAdd, StandingApprovalRevoke},
    },
    error::{ErrorCode, Refusal},
    id::ProjectId,
    macros::{args, choice, union, wire},
    number::Count,
    settings::SettingName,
    text::{Line, Wall},
    which::{OrAll, Place, Yes},
};

/// Every session of a project reads all its approvals, so they are few and short.
pub const APPROVALS_MAX: usize = 20;
pub const APPROVAL_CHARS_MAX: usize = 200;

choice! {
    /// A group of things an agent can be allowed.
    pub enum Capability {
        /// Open, drive and read app tabs.
        AppTabs,
        /// See sessions and tabs; open, move and close tabs and panes; shells and what is typed into them.
        Workspace,
        /// Open pages, read them and act on them.
        Browser,
        /// Start other agents, and talk to them.
        Agents,
        Files,
        Git,
        Memory,
        /// Skills, agent profiles, instructions, tools and templates.
        Library,
        Jobs,
        Services,
    }
    /// A kind of change that can need a yes of its own, whatever the area.
    pub enum Act {
        CloseTab,
        RestartAgent,
        ChangeSettings,
        Quit,
        /// To the Trash, or for good.
        Delete,
        WriteFiles,
        /// Follow a link out of a document.
        OpenLink,
        /// Skills, agent profiles, tools, templates and jobs, where it can be undone.
        WriteLibrary,
        /// Save a note, or replace one.
        WriteNote,
        /// Pin, move or forget a note.
        CurateNotes,
        WriteSkill,
        /// Change what every agent is told, and which skills are offered where.
        Customise,
        /// Write to an agent it didn't start.
        MessageAgent,
    }
    /// What happens when an agent uses a capability. In order: a later one allows more.
    pub enum Decision { Deny, Ask, Allow }
    /// What an agent may handle. In order: each includes those before it.
    pub enum Control { OwnWork, Workspace, Deckhand }
    /// How far an agent reaches. In order: each includes those before it.
    pub enum Reach { OwnSession, SameProject, LinkedProjects, AllLocal, PairedMachines }
    /// How careful Deckhand is. In order: a later one allows more. It holds beside a matrix that was changed
    /// by hand, for the rules that no matrix loosens.
    pub enum Level { Strict, Balanced, Free }
    /// What to call what a role has now: `Custom`, once something of it was changed.
    pub enum Preset { Strict, Balanced, Free, Custom }
}

/// One sentence each, for Settings and for a refusal.
macro_rules! sentences {
    ($( $name:ident { $( $v:ident $say:literal ),* $(,)? } )*) => { $(
        impl $name {
            pub const fn about(self) -> &'static str {
                match self { $( Self::$v => $say ),* }
            }
        }
    )* };
}
sentences! {
    Capability {
        AppTabs "Open app tabs, read them and click in them.",
        Workspace "See sessions and tabs, arrange them, and use shells.",
        Browser "Open web pages in Deckhand, read them and act on them.",
        Agents "Start other agents and talk to them.",
        Files "Read, open, change and delete files through Deckhand.",
        Git "See branches and changes through Deckhand.",
        Memory "Search and save notes, and search old chats.",
        Library "See and change skills, agent profiles, instructions and tools.",
        Jobs "See, write and run jobs.",
        Services "See, start and stop services.",
    }
    Act {
        CloseTab "Close a tab or session in which something still runs or isn't saved.",
        RestartAgent "Restart another agent, or have it reload its settings.",
        ChangeSettings "Change settings such as the model an agent starts with.",
        Quit "Quit Deckhand.",
        Delete "Delete files, checkouts, jobs, or something in the library for good.",
        WriteFiles "Create, move or copy files outside its own project.",
        OpenLink "Open a link from a document in a browser.",
        WriteLibrary "Change skills, agent profiles, tools, templates or jobs. This can be undone.",
        WriteNote "Save a note for later agents, replace one, or add to a timeline.",
        CurateNotes "Pin, move or forget notes.",
        WriteSkill "Write a skill.",
        Customise "Change the instructions every agent gets, or where a skill is offered.",
        MessageAgent "Write to an agent that it didn't start.",
    }
    Control {
        OwnWork "Only its own session, and the agents it started or may talk to.",
        Workspace "All your sessions, tabs, files and jobs, too.",
        Deckhand "Deckhand itself, too: its settings, the library and the bell.",
    }
    Reach {
        OwnSession "Only its own session.",
        SameProject "Every session of its project.",
        LinkedProjects "Also the projects you linked to it.",
        AllLocal "Everything on this machine.",
        PairedMachines "Your other machines, too.",
    }
    Level {
        Strict "Agents ask before every change that matters, and can't write notes or skills.",
        Balanced "Agents do what can be undone, and ask about the rest.",
        Free "Agents rarely ask, and may delete for good.",
    }
}

args! {
    /// What agents of one role may do. A capability or act that isn't there is denied.
    pub struct RolePolicy { control: Control, reach: Reach, capabilities: BTreeMap<Capability, Decision>, acts: BTreeMap<Act, Decision> }
    /// What a script with a control token may do besides the commands for scripts. An act that isn't there is denied.
    pub struct ScriptPolicy { acts: BTreeMap<Act, Decision> }
    /// A role that isn't there may nothing.
    pub struct Policy { level: Level, roles: BTreeMap<AgentRole, RolePolicy>, scripts: ScriptPolicy }

    /// The most an agent gets, whatever is set. A capability or act that isn't there is denied. `shell`: it has one.
    pub struct Bounds {
        level: Level, control: Control, reach: Reach, capabilities: BTreeMap<Capability, Decision>, acts: BTreeMap<Act, Decision>, confinement: Confinement, shell: bool
    }
    /// What the settings say for agents of one role. `over_link`: they are those of an agent in a linked project,
    /// so they reach less far from here (`Reach::carried_to`). `placed`: the least reach with which the agent can be where
    /// it is, since whoever started it reached there. `own`: what of it the project set itself. The rest holds everywhere.
    /// `unread`: where nobody can read what the user chose. While that counts, this is the least, and only a new choice there
    /// makes it more.
    pub struct RoleRights { role: AgentRole, level: Level, allows: RolePolicy, over_link: bool, placed: Reach ; own: ProjectPolicy, unread: Place }
    /// What one running agent may do, as the machine it runs on worked it out: the least of all of these.
    /// `bounds`: what no setting of this machine changes, since whoever started it chose so, or its own machine says
    /// so. `set`: the settings here, for its own role and for those of the agents it was started by.
    /// `opens_tabs`: it wasn't itself opened by an agent.
    pub struct AgentRights { role: AgentRole, opens_tabs: bool, bounds: Bounds, set: Vec<RoleRights> }
}

// ---- changing it
args! {
    /// Everything that it covers is as the preset has it, whatever was set before. `role`: only what this role has. The
    /// level is one for the place, and stays. Without it: every role, the scripts and the level.
    pub struct PolicyPreset { preset: Level ; role: AgentRole }
    pub struct PolicyCapability { role: AgentRole, capability: Capability, decision: Decision }
    pub struct PolicyAct { role: AgentRole, act: Act, decision: Decision }
    pub struct PolicyControl { role: AgentRole, control: Control }
    pub struct PolicyReach { role: AgentRole, reach: Reach }
    /// Scripts belong to no project.
    pub struct PolicyScript { act: Act, decision: Decision }
    /// The project follows what holds everywhere again.
    pub struct PolicyFollow {}
}
union! {
    "kind"
    /// One change of what agents may do, at the place the command names.
    pub enum PolicyChange {
        Preset(PolicyPreset) = "preset",
        Capability(PolicyCapability) = "capability",
        Act(PolicyAct) = "act",
        Control(PolicyControl) = "control",
        Reach(PolicyReach) = "reach",
        Script(PolicyScript) = "script",
        Follow(PolicyFollow) = "follow",
    }
}

args! {
    /// Where a project chose otherwise: the changes, in order, on top of what holds everywhere.
    pub struct ProjectPolicy { project: ProjectId, changes: Vec<PolicyChange> }
}
wire! {
    /// Tells agents what the user approves, in their own words: "merge and push without asking". It doesn't change
    /// their permissions. Every session of the project is told when it starts and after a compaction. It is an
    /// instruction to agents and no permission: nothing that decides about a command ever reads it. Without `role` every
    /// agent of the project is told.
    pub struct StandingApproval { id: Count, project: ProjectId, text: Line, granted_at: Wall ; role: AgentRole }
    /// Everything the user set. What holds in a project: `within`. `unread`: where nobody can read what they chose. `everywhere`
    /// is `Policy::unread` then, and such a project isn't among `projects`.
    pub struct Policies { everywhere: Policy, projects: Vec<ProjectPolicy>, unread: Vec<Place>, approvals: Vec<StandingApproval>, next_approval: Count }
}

impl Level {
    /// What a new Deckhand has.
    pub const NEW: Self = Self::Balanced;
}

impl Policy {
    /// The policy that comes with a level. A stricter one gives nobody more.
    pub fn preset(level: Level) -> Self {
        use Act::*;
        // On Strict, on Balanced and on Free.
        const NEVER: [Decision; 3] = [Decision::Deny; 3];
        const ASKED: [Decision; 3] = [Decision::Ask; 3];
        const ALWAYS: [Decision; 3] = [Decision::Allow; 3];
        const NOT_ON_STRICT: [Decision; 3] = [Decision::Deny, Decision::Allow, Decision::Allow];
        const ASKED_ON_STRICT: [Decision; 3] = [Decision::Ask, Decision::Allow, Decision::Allow];
        const ASKED_UNTIL_FREE: [Decision; 3] = [Decision::Ask, Decision::Ask, Decision::Allow];
        let acts = |of: fn([[Decision; 3]; 4]) -> [Decision; 3]| -> BTreeMap<_, _> {
            let each = Act::ALL.iter().map(|act| {
                let row = match act {
                    // Atlas, the agent of a tab, that of a job, a script
                    CloseTab | OpenLink | Quit => [ASKED, ASKED, ASKED, ASKED],
                    RestartAgent | ChangeSettings | Delete => [ASKED_UNTIL_FREE, ASKED, ASKED_UNTIL_FREE, ASKED],
                    WriteFiles => [ASKED_UNTIL_FREE, ASKED, ASKED_UNTIL_FREE, ALWAYS],
                    WriteLibrary => [ASKED_ON_STRICT, ASKED, ASKED_ON_STRICT, ASKED],
                    WriteNote | WriteSkill => [NOT_ON_STRICT, NOT_ON_STRICT, NOT_ON_STRICT, NOT_ON_STRICT],
                    CurateNotes => [ASKED_ON_STRICT, NOT_ON_STRICT, NOT_ON_STRICT, NOT_ON_STRICT],
                    Customise => [ASKED_UNTIL_FREE, ASKED_UNTIL_FREE, ASKED_UNTIL_FREE, ASKED_UNTIL_FREE],
                    MessageAgent => [ALWAYS, ASKED_ON_STRICT, ALWAYS, ALWAYS],
                };
                (*act, of(row)[level as usize])
            });
            each.collect()
        };
        let role = |control, reach, services: [Decision; 3], acts| {
            let capability = |it: &Capability| (*it, if *it == Capability::Services { services } else { ALWAYS }[level as usize]);
            RolePolicy { control, reach, capabilities: Capability::ALL.iter().map(capability).collect(), acts }
        };
        let roles = [
            (AgentRole::Atlas, role(Control::Deckhand, Reach::PairedMachines, ALWAYS, acts(|[atlas, ..]| atlas))),
            (AgentRole::TabAgent, role(Control::OwnWork, Reach::LinkedProjects, ALWAYS, acts(|[_, tab, ..]| tab))),
            (AgentRole::Job, role(Control::Workspace, Reach::AllLocal, NEVER, acts(|[.., job, _]| job))),
        ];
        Self { level, roles: roles.into(), scripts: ScriptPolicy { acts: acts(|[.., script]| script) } }
    }

    /// What holds where nobody can read what the user chose: everybody asks before everything, handles only their own work
    /// and gets no further than their own session. A job has nobody to ask, so for one it is a no.
    pub fn unread() -> Self {
        let capabilities: BTreeMap<_, _> = Capability::ALL.iter().map(|it| (*it, Decision::Ask)).collect();
        let acts: BTreeMap<_, _> = Act::ALL.iter().map(|it| (*it, Decision::Ask)).collect();
        let role = RolePolicy { control: Control::OwnWork, reach: Reach::OwnSession, capabilities, acts: acts.clone() };
        Self { level: Level::Strict, roles: AgentRole::ALL.iter().map(|it| (*it, role.clone())).collect(), scripts: ScriptPolicy { acts } }
    }
    /// What both allow.
    pub fn both(&self, other: &Self) -> Self {
        let acts = |one: &BTreeMap<Act, Decision>, other: &BTreeMap<Act, Decision>| Act::ALL.iter().map(|it| (*it, decided(one, *it).min(decided(other, *it)))).collect();
        let role = |one: &RolePolicy, other: &RolePolicy| RolePolicy {
            control: one.control.min(other.control),
            reach: one.reach.min(other.reach),
            capabilities: Capability::ALL.iter().map(|it| (*it, decided(&one.capabilities, *it).min(decided(&other.capabilities, *it)))).collect(),
            acts: acts(&one.acts, &other.acts),
        };
        Self {
            level: self.level.min(other.level),
            roles: self.roles.iter().filter_map(|(it, own)| Some((*it, role(own, other.roles.get(it)?)))).collect(),
            scripts: ScriptPolicy { acts: acts(&self.scripts.acts, &other.scripts.acts) },
        }
    }
    /// The choices that come to it, whatever was chosen before: its level's preset, and what is otherwise.
    pub fn choices(&self) -> Vec<PolicyChange> {
        let mut all = vec![PolicyChange::Preset(PolicyPreset { preset: self.level, role: None })];
        all.extend(self.unlike(&Self::preset(self.level)));
        all
    }
    /// What has to be chosen besides, where `other` holds, until all but the level is as it is here.
    pub fn unlike(&self, other: &Self) -> Vec<PolicyChange> {
        let mut all = vec![];
        let acts = |one: &BTreeMap<Act, Decision>, other: &BTreeMap<Act, Decision>| {
            let each = Act::ALL.iter().map(|act| (*act, decided(one, *act), decided(other, *act)));
            each.filter(|(_, one, other)| one != other).map(|(act, decision, _)| (act, decision)).collect::<Vec<_>>()
        };
        for (role, one, other) in self.roles.iter().filter_map(|(role, one)| Some((*role, one, other.roles.get(role)?))) {
            all.extend((one.control != other.control).then_some(PolicyChange::Control(PolicyControl { role, control: one.control })));
            all.extend((one.reach != other.reach).then_some(PolicyChange::Reach(PolicyReach { role, reach: one.reach })));
            for capability in Capability::ALL {
                let decision = decided(&one.capabilities, *capability);
                if decision != decided(&other.capabilities, *capability) {
                    all.push(PolicyChange::Capability(PolicyCapability { role, capability: *capability, decision }));
                }
            }
            all.extend(acts(&one.acts, &other.acts).into_iter().map(|(act, decision)| PolicyChange::Act(PolicyAct { role, act, decision })));
        }
        all.extend(acts(&self.scripts.acts, &other.scripts.acts).into_iter().map(|(act, decision)| PolicyChange::Script(PolicyScript { act, decision })));
        all
    }

    /// What to call what agents of this role have. The level holds beside it, and can be another.
    pub fn name(&self, role: AgentRole) -> Preset {
        match Level::ALL.iter().find(|level| Self::preset(**level).roles.get(&role) == self.roles.get(&role)) {
            Some(Level::Strict) => Preset::Strict,
            Some(Level::Balanced) => Preset::Balanced,
            Some(Level::Free) => Preset::Free,
            None => Preset::Custom,
        }
    }

    fn change(&mut self, change: &PolicyChange) {
        let mut role = |role: &AgentRole, set: &dyn Fn(&mut RolePolicy)| self.roles.get_mut(role).into_iter().for_each(set);
        match change {
            PolicyChange::Preset(PolicyPreset { preset, role: None }) => *self = Self::preset(*preset),
            PolicyChange::Preset(PolicyPreset { preset, role: Some(role) }) => self.roles.extend(Self::preset(*preset).roles.remove_entry(role)),
            PolicyChange::Capability(to) => role(&to.role, &|policy| _ = policy.capabilities.insert(to.capability, to.decision)),
            PolicyChange::Act(to) => role(&to.role, &|policy| _ = policy.acts.insert(to.act, to.decision)),
            PolicyChange::Control(to) => role(&to.role, &|policy| policy.control = to.control),
            PolicyChange::Reach(to) => role(&to.role, &|policy| policy.reach = to.reach),
            PolicyChange::Script(to) => _ = self.scripts.acts.insert(to.act, to.decision),
            PolicyChange::Follow(_) => {}
        }
    }
}

impl PolicyChange {
    /// Whether it can be chosen there at all.
    pub fn fits(&self, project: Option<&ProjectId>) -> Result<(), Refusal> {
        let unfit = |why| Err(Refusal::new(ErrorCode::BadArguments, why));
        match (self, project) {
            (Self::Follow(_), None) => unfit("Say for which project."),
            (Self::Script(_), Some(_)) => unfit("Scripts belong to no project, so this can only be said for everywhere: `default`."),
            _ => Ok(()),
        }
    }
    /// The one role that it is about, if it is only about one.
    const fn role(&self) -> Option<AgentRole> {
        match self {
            Self::Preset(to) => to.role,
            Self::Capability(to) => Some(to.role),
            Self::Act(to) => Some(to.role),
            Self::Control(to) => Some(to.role),
            Self::Reach(to) => Some(to.role),
            Self::Script(_) | Self::Follow(_) => None,
        }
    }
    /// Whether it changes what agents of this role may do.
    fn is_about(&self, role: AgentRole) -> bool {
        self.role() == Some(role) || matches!(self, Self::Preset(PolicyPreset { role: None, .. }))
    }
    /// Whether a later one sets all that this one does, so that nothing is left of it.
    pub fn is_replaced_by(&self, later: &Self) -> bool {
        use PolicyChange::*;
        match (self, later) {
            (Capability(a), Capability(b)) => (a.role, a.capability) == (b.role, b.capability),
            (Act(a), Act(b)) => (a.role, a.act) == (b.role, b.act),
            (Control(a), Control(b)) => a.role == b.role,
            (Reach(a), Reach(b)) => a.role == b.role,
            (Script(a), Script(b)) => a.act == b.act,
            (_, Preset(all)) => all.role.is_none() || all.role == self.role(),
            _ => false,
        }
    }
}

impl Policies {
    pub fn new(everywhere: Policy) -> Self {
        Self { everywhere, projects: vec![], unread: vec![], approvals: vec![], next_approval: 1.into() }
    }

    fn own(&self, project: Option<&ProjectId>) -> Option<&ProjectPolicy> {
        self.projects.iter().find(|own| Some(&own.project) == project)
    }
    /// Where nobody can read what counts in this project.
    fn unread_for(&self, project: Option<&ProjectId>) -> Option<&Place> {
        self.unread.iter().find(|place| matches!(place, Place::Default(_)) || matches!(place, Place::Project(it) if Some(it) == project))
    }
    /// What holds in this project, or for one that is in none. Where something can't be read, no choice for another place widens
    /// it, and what is denied stays denied.
    pub fn within(&self, project: Option<&ProjectId>) -> Policy {
        let mut policy = self.everywhere.clone();
        self.own(project).into_iter().flat_map(|own| &own.changes).for_each(|change| policy.change(change));
        if self.unread_for(project).is_some() { policy.both(&Policy::unread()) } else { policy }
    }
    /// What would have to be chosen there to have what holds there now.
    pub fn choices(&self, project: Option<&ProjectId>) -> Vec<PolicyChange> {
        self.within(project).choices().into_iter().filter(|change| change.fits(project).is_ok()).collect()
    }

    /// What an agent of this role gets in this project that the user or Deckhand itself starts. Unless the role is
    /// missing.
    pub fn rights(&self, project: Option<&ProjectId>, role: AgentRole, confinement: Confinement, shell: bool) -> Option<AgentRights> {
        Some(AgentRights { role, opens_tabs: true, bounds: Bounds { confinement, shell, ..Bounds::none() }, set: vec![self.role_rights(project, role)?] })
    }
    fn role_rights(&self, project: Option<&ProjectId>, role: AgentRole) -> Option<RoleRights> {
        let mut policy = self.within(project);
        let of_role = |own: &ProjectPolicy| ProjectPolicy { project: own.project, changes: own.changes.iter().filter(|change| change.is_about(role)).cloned().collect() };
        let own = self.own(project).map(of_role).filter(|own| !own.changes.is_empty());
        let unread = self.unread_for(project).cloned();
        Some(RoleRights { role, level: policy.level, allows: policy.roles.remove(&role)?, over_link: false, placed: Reach::OwnSession, own, unread })
    }

    /// Makes one change of `policy.set`. A refusal changes nothing. Where nobody could read what was chosen before, everything
    /// else stays as it was: one choice doesn't open the rest.
    pub fn change(&mut self, project: Option<&ProjectId>, change: PolicyChange) -> Result<(), Refusal> {
        change.fits(project)?;
        let place = project.map_or(Place::Default(Yes), |project| Place::Project(*project));
        if self.unread.contains(&place) {
            let rest = self.choices(project);
            self.unread.retain(|unread| *unread != place);
            rest.into_iter().for_each(|choice| self.put(project, choice));
        }
        self.put(project, change);
        debug_assert_eq!(self.check(), Ok(()));
        Ok(())
    }
    fn put(&mut self, project: Option<&ProjectId>, change: PolicyChange) {
        match (change, project) {
            (PolicyChange::Follow(_), Some(project)) => self.projects.retain(|own| own.project != *project),
            (change, None) => self.everywhere.change(&change),
            (change, Some(project)) => {
                let at = self.projects.iter().position(|own| own.project == *project).unwrap_or_else(|| {
                    self.projects.push(ProjectPolicy { project: *project, changes: vec![] });
                    self.projects.len() - 1
                });
                let changes = &mut self.projects[at].changes;
                changes.retain(|there| !there.is_replaced_by(&change));
                changes.push(change);
            }
        }
    }

    /// `standing_approval.add`. A refusal changes nothing.
    pub fn approve(&mut self, asked: StandingApprovalAdd, now: Wall) -> Result<(), Refusal> {
        let StandingApprovalAdd { project, text, which } = asked;
        let role = match which {
            OrAll::This(of) => Some(of.role),
            OrAll::All(_) => None,
        };
        if text.as_str().trim().is_empty() || text.as_str().chars().count() > APPROVAL_CHARS_MAX {
            return Err(Refusal::new(ErrorCode::BadArguments, "An approval is one short sentence of at most 200 characters."));
        }
        if self.approvals.iter().filter(|approval| approval.project == project).count() >= APPROVALS_MAX {
            return Err(Refusal::new(ErrorCode::NoRoom, "Every session reads all of a project's approvals, so there can be 20. Revoke one first."));
        }
        self.approvals.push(StandingApproval { id: self.next_approval, project, text, granted_at: now, role });
        self.next_approval = Count::new(self.next_approval.get() + 1).expect("nobody approves that often");
        debug_assert_eq!(self.check(), Ok(()));
        Ok(())
    }
    /// `standing_approval.revoke`. Its id is never given to another one.
    pub fn revoke(&mut self, asked: &StandingApprovalRevoke) -> Result<(), Refusal> {
        let at = self.approvals.iter().position(|there| there.id == asked.approval);
        self.approvals.remove(at.ok_or_else(|| Refusal::new(ErrorCode::NotFound, "There is no such approval."))?);
        Ok(())
    }

    /// The approvals that an agent of this role in this project is told.
    pub fn standing<'a>(&'a self, project: &'a ProjectId, role: AgentRole) -> impl Iterator<Item = &'a StandingApproval> {
        self.approvals.iter().filter(move |approval| approval.project == *project && approval.role.is_none_or(|of| of == role))
    }

    /// What always holds of it, for tests and after it was read from the disk.
    pub fn check(&self) -> Result<(), &'static str> {
        let ids = self.approvals.windows(2).all(|two| two[0].id < two[1].id) && self.approvals.last().is_none_or(|last| last.id < self.next_approval);
        if !ids || self.next_approval == Count::MAX {
            return Err("two approvals have one id, or the next will");
        }
        if self.unread.contains(&Place::Default(Yes)) && self.everywhere != Policy::unread() {
            return Err("something holds everywhere that nobody can read");
        }
        if self.unread.iter().enumerate().any(|(i, place)| self.unread[..i].contains(place) || self.projects.iter().any(|own| Place::Project(own.project) == *place)) {
            return Err("a place that can't be read is there twice");
        }
        for (i, own) in self.projects.iter().enumerate() {
            if own.changes.is_empty() || self.projects[..i].iter().any(|other| other.project == own.project) {
                return Err("a project is there twice, or for nothing");
            }
            for (j, change) in own.changes.iter().enumerate() {
                if matches!(change, PolicyChange::Script(_) | PolicyChange::Follow(_)) {
                    return Err("a project holds a change that isn't its own");
                }
                if own.changes[j + 1..].iter().any(|later| change.is_replaced_by(later)) {
                    return Err("a project sets one thing twice");
                }
            }
        }
        Ok(())
    }
}

/// How an agent starts another one.
#[derive(Debug, Clone, Copy)]
pub struct Starting<'a> {
    /// Where it will work, from where its parent does.
    pub place: Reach,
    /// In a tab or session of its own.
    pub beside: bool,
    /// It runs for a job, so nobody is there to answer.
    pub for_job: bool,
    /// What is set on the machine it will work on, and the project there.
    pub policies: &'a Policies,
    pub project: Option<&'a ProjectId>,
    pub confinement: Confinement,
    pub shell: bool,
    /// Less than it could have, if the parent wants that.
    pub asked: Option<&'a Bounds>,
}

fn decided<K: Ord>(decisions: &BTreeMap<K, Decision>, it: K) -> Decision {
    decisions.get(&it).copied().unwrap_or(Decision::Deny)
}

impl Bounds {
    /// Nothing is held back.
    pub fn none() -> Self {
        Self {
            level: Level::Free,
            control: Control::Deckhand,
            reach: Reach::PairedMachines,
            capabilities: Capability::ALL.iter().map(|it| (*it, Decision::Allow)).collect(),
            acts: Act::ALL.iter().map(|it| (*it, Decision::Allow)).collect(),
            confinement: Confinement::None,
            shell: true,
        }
    }
    pub fn capability(&self, capability: Capability) -> Decision {
        decided(&self.capabilities, capability)
    }
    pub fn act(&self, act: Act) -> Decision {
        decided(&self.acts, act)
    }
    /// The same for whoever is started there, and whether this gets that far at all.
    fn at(self, place: Reach) -> (Self, bool) {
        let reach = self.reach.carried_to(place);
        (Self { reach: reach.unwrap_or(Reach::OwnSession), ..self }, reach.is_some())
    }
    /// The least of both.
    pub fn both(&self, other: &Self) -> Self {
        Self {
            level: self.level.min(other.level),
            control: self.control.min(other.control),
            reach: self.reach.min(other.reach),
            capabilities: Capability::ALL.iter().map(|it| (*it, self.capability(*it).min(other.capability(*it)))).collect(),
            acts: Act::ALL.iter().map(|it| (*it, self.act(*it).min(other.act(*it)))).collect(),
            confinement: self.confinement.max(other.confinement),
            shell: self.shell && other.shell,
        }
    }
}

impl RoleRights {
    /// How far the agent gets from where it is, if this were set for the role.
    fn carried(&self, set: Reach) -> Reach {
        if self.over_link { set.carried_to(Reach::LinkedProjects).unwrap_or(Reach::OwnSession) } else { set }
    }
    /// The least to set for the role so that the agent gets that far.
    fn reach_for(&self, at: Reach) -> Reach {
        *Reach::ALL.iter().find(|set| self.carried(**set) >= at).expect("the farthest gets everywhere")
    }
    /// What helps while nobody can read what the user chose, and nothing else does: a new choice there. What else is in the way
    /// can't be said before that, since a project's own choices count again then.
    fn anew(&self) -> Option<SettingRef> {
        let change = PolicyChange::Preset(PolicyPreset { preset: Level::NEW, role: None });
        self.unread.clone().map(|place| SettingRef::Policy(PolicySet { change, place }))
    }
    /// Where a change has to be made so that it counts here: in the project, if it set the same thing itself.
    fn place_of(&self, change: &PolicyChange) -> Place {
        let own = self.own.as_ref().filter(|own| own.changes.iter().any(|there| change.is_replaced_by(there)));
        own.map_or(Place::Default(Yes), |own| Place::Project(own.project))
    }
    /// The same, once this preset is chosen where the level comes from. What a project set besides stays as it is.
    fn under(&self, level: Level) -> Option<Self> {
        let mut policy = Policy::preset(level);
        if self.place_of(&PolicyChange::Preset(PolicyPreset { preset: level, role: None })) == Place::Default(Yes) {
            self.own.iter().flat_map(|own| &own.changes).for_each(|change| policy.change(change));
        }
        Some(Self { level, allows: policy.roles.remove(&self.role)?, ..self.clone() })
    }
}

impl AgentRights {
    fn least<T: Ord>(&self, bound: T, set: impl Fn(&RoleRights) -> T) -> T {
        self.set.iter().map(set).fold(bound, T::min)
    }
    pub fn level(&self) -> Level {
        self.least(self.bounds.level, |it| it.level)
    }
    pub fn control(&self) -> Control {
        self.least(self.bounds.control, |it| it.allows.control)
    }
    pub fn reach(&self) -> Reach {
        self.least(self.bounds.reach, |it| it.carried(it.allows.reach))
    }
    pub fn capability(&self, capability: Capability) -> Decision {
        self.least(self.bounds.capability(capability), |it| decided(&it.allows.capabilities, capability))
    }
    pub fn act(&self, act: Act) -> Decision {
        self.least(self.bounds.act(act), |it| decided(&it.allows.acts, act))
    }
    /// All of it at once, for another machine: there it is what no setting changes.
    pub fn all(&self) -> Bounds {
        Bounds {
            level: self.level(),
            control: self.control(),
            reach: self.reach(),
            capabilities: Capability::ALL.iter().map(|it| (*it, self.capability(*it))).collect(),
            acts: Act::ALL.iter().map(|it| (*it, self.act(*it))).collect(),
            ..self.bounds.clone()
        }
    }

    /// The rights of an agent that this one starts: a subagent, a tab, a session, or one for a job. Never more than its own, and
    /// never less confined. An error: it may not start one there. (On another machine it starts one as somebody who is
    /// `visiting`: it is in no project there, so all of them are `AllLocal` from it.)
    ///
    /// The user can change the settings while the child runs, and it follows them (§3.13). So the core (W2-A) keeps
    /// `place`, `asked` and the rest of `Starting` with every agent. After a change it asks `Policies::rights` for those
    /// at the top again, and then this for each child, from its parent's new rights. An error means that the parent
    /// doesn't reach there any more: such a child may nothing, and hears why.
    pub fn child(&self, starting: &Starting<'_>) -> Result<Self, Stranded> {
        // Whoever a job starts has nobody to ask either.
        let role = if starting.for_job || self.role == AgentRole::Job { AgentRole::Job } else { AgentRole::TabAgent };
        let (mut bounds, in_bounds) = self.bounds.clone().at(starting.place);
        let own = starting.policies.role_rights(starting.project, role);
        let for_good = !in_bounds || own.is_none();
        let from_there = |it: RoleRights| RoleRights { placed: it.placed.max(it.reach_for(starting.place)), over_link: it.over_link || starting.place == Reach::LinkedProjects, ..it };
        let mut set: Vec<RoleRights> = vec![];
        for it in self.set.iter().cloned().map(from_there).chain(own) {
            // (each once, however many generations there are)
            match set.iter_mut().find(|there| **there == RoleRights { placed: there.placed, ..it.clone() }) {
                Some(there) => there.placed = there.placed.max(it.placed),
                None => set.push(it),
            }
        }
        let gets_there = set.iter().all(|it| it.placed <= it.allows.reach);
        bounds.confinement = bounds.confinement.max(starting.confinement);
        bounds.shell &= starting.shell;
        if let Some(asked) = starting.asked {
            bounds = bounds.both(asked);
        }
        let child = Self { role, opens_tabs: self.opens_tabs && !starting.beside, bounds, set };
        debug_assert!(child.is_within(self));
        if gets_there && !for_good { Ok(child) } else { Err(Stranded { would: child, for_good }) }
    }

    /// What this agent may do on another machine that it reaches: `policies` are that machine's. It is in none of the
    /// projects there, so all of that machine is equally far from it. An error: its role there reaches less than that.
    pub fn visiting(&self, policies: &Policies) -> Result<Self, Stranded> {
        let ((bounds, in_bounds), own) = (self.all().at(Reach::PairedMachines), policies.role_rights(None, self.role));
        let own = own.map(|it| RoleRights { placed: Reach::AllLocal, ..it });
        let (for_good, gets_there) = (!in_bounds || own.is_none(), own.iter().all(|it| it.placed <= it.allows.reach));
        let visitor = Self { role: self.role, opens_tabs: self.opens_tabs, bounds, set: own.into_iter().collect() };
        if gets_there && !for_good { Ok(visitor) } else { Err(Stranded { would: visitor, for_good }) }
    }

    /// Whether it allows nothing that `other` doesn't.
    pub fn is_within(&self, other: &Self) -> bool {
        let (own, others) = (self.all(), other.all());
        // Nobody is there for a job, so it may less than others with the same rights; Atlas has rules of its own that give it more.
        let role = (self.role == AgentRole::Job || other.role != AgentRole::Job) && (self.role != AgentRole::Atlas || other.role == AgentRole::Atlas);
        role && self.opens_tabs <= other.opens_tabs && own.both(&others) == own
    }

    /// The settings that have to change until all of them allow something: `lift` says how the one of a role has to, or
    /// nothing if that role's allows it. `None`: no setting helps, since the bounds don't allow it.
    pub(crate) fn lifts(&self, in_bounds: bool, lift: impl Fn(&RoleRights) -> Option<PolicyChange>) -> Option<Vec<Lifts>> {
        let lifts = |(it, change): (&RoleRights, PolicyChange)| it.anew().map_or_else(|| Lifts::Choice(SettingRef::Policy(PolicySet { place: it.place_of(&change), change })), Lifts::Anew);
        in_bounds.then(|| self.set.iter().filter_map(|it| Some((it, lift(it)?))).map(lifts).collect())
    }
    pub(crate) fn lifts_level(&self, needed: Level) -> Option<Vec<Lifts>> {
        self.lifts(self.bounds.level >= needed, |it| (it.level < needed).then_some(PolicyChange::Preset(PolicyPreset { preset: needed, role: None })))
    }
    /// To get that far, and to be where it is at all, which another preset can end.
    pub(crate) fn lifts_reach(&self, at: Reach) -> Option<Vec<Lifts>> {
        let needed = |it: &RoleRights| it.placed.max(it.reach_for(at));
        let to = |it: &RoleRights, reach| PolicyChange::Reach(PolicyReach { role: it.role, reach });
        self.lifts(self.bounds.reach >= at, |it| {
            // One setting can be there twice, with and without a link in between.
            let same = self.set.iter().filter(|other| other.role == it.role && other.place_of(&to(other, at)) == it.place_of(&to(it, at)));
            let most = same.map(needed).max()?;
            (it.allows.reach < needed(it)).then(|| to(it, most))
        })
    }
    /// The same agent, if the user chose this preset wherever a stricter one is set.
    pub(crate) fn under(&self, level: Level) -> Self {
        let set = self.set.iter().filter_map(|it| if it.level < level { it.under(level) } else { Some(it.clone()) });
        Self { set: set.collect(), ..self.clone() }
    }
}

/// A setting that has to change until something is allowed.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Lifts {
    Choice(SettingRef),
    /// Nobody can read what the user chose there, so they have to choose anew.
    Anew(SettingRef),
}

/// An agent that may nothing, since whoever started it doesn't get to where it is: a setting changed, or one of the two went
/// elsewhere. **These are no rights.** They only serve to say what is in its way (`authority`).
#[derive(Debug, Clone, PartialEq)]
pub struct Stranded {
    /// What it has once its starter gets there.
    pub(crate) would: AgentRights,
    /// No setting of this machine gets it there.
    pub(crate) for_good: bool,
}
impl Stranded {
    pub fn role(&self) -> AgentRole {
        self.would.role
    }
    /// Whoever it started is so, too.
    pub fn child(&self, starting: &Starting<'_>) -> Self {
        let child = self.would.child(starting).map_or_else(|stranded| stranded, |would| Self { would, for_good: false });
        Self { for_good: child.for_good || self.for_good, ..child }
    }
}

impl ScriptPolicy {
    pub fn act(&self, act: Act) -> Decision {
        decided(&self.acts, act)
    }
}

impl Reach {
    /// The reach of an agent at `place`, seen from one with this reach, so that it gets nowhere the other
    /// doesn't. `None` if the place itself is too far.
    pub const fn carried_to(self, place: Self) -> Option<Self> {
        Some(match (place, self) {
            _ if place as u8 > self as u8 => return None,
            // A project's links aren't passed on: what is linked to that one isn't to this one.
            (Self::LinkedProjects, Self::LinkedProjects) => Self::SameProject,
            // That machine's own pairings aren't this one's.
            (Self::PairedMachines, Self::PairedMachines) => Self::AllLocal,
            _ => self,
        })
    }
}

// ---- which setting lifts a refusal
args! {
    pub struct NamedSetting { name: SettingName }
    pub struct SwitchSetting { command: CommandName }
}
union! {
    "kind"
    /// A setting that can lift a refusal. Each names something that exists, so a client can offer it as a
    /// button.
    pub enum SettingRef {
        /// What `policy.set` takes: the least that would do, at the place that decides now.
        Policy(PolicySet) = "policy",
        /// One that `setting.set` changes.
        Named(NamedSetting) = "setting",
        /// A switch with a command of its own, like `web.set_access`.
        Switch(SwitchSetting) = "switch",
    }
}
wire! {
    /// What it would take to allow what was refused: `setting` and every one in `also`, in this order, since a
    /// preset sets the others anew.
    pub struct Lift { setting: SettingRef, also: Vec<SettingRef> ; capability: Capability }
}
