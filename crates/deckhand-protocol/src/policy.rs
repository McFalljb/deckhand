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
    command::CommandName,
    error::{ErrorCode, Refusal},
    id::ProjectId,
    macros::{args, choice, union, wire},
    settings::SettingName,
    text::{Line, Wall},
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
        /// Skills, subagents, instructions, tools and templates.
        Library,
        Jobs,
        Services,
    }
    /// A kind of change that can need a yes of its own, whatever the area. The first eight are v1's.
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
        /// Skills, subagents, tools, templates and jobs, where it can be undone.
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
    /// The name of a policy as it is now. `Custom` is what a level is called once something was changed.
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
        Library "See and change skills, subagents, instructions and tools.",
        Jobs "See, write and run jobs.",
        Services "See, start and stop services.",
    }
    Act {
        CloseTab "Close a tab or session in which something still runs or isn't saved.",
        RestartAgent "Restart another agent, or have it reload its settings.",
        ChangeSettings "Change settings such as the model an agent starts with.",
        Quit "Quit Deckhand.",
        Delete "Delete files, checkouts, jobs, or something in the library for good.",
        WriteFiles "Create, move, copy or save files outside its own project.",
        OpenLink "Open a link from a document in a browser.",
        WriteLibrary "Change skills, subagents, tools, templates or jobs. This can be undone.",
        WriteNote "Save a note for later agents, or replace one.",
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

    /// What one running agent may do, as the machine it runs on worked it out. A capability or act that isn't
    /// there is denied. `opens_tabs`: it wasn't itself opened by an agent. `shell`: it has one. `given_less`: than
    /// the settings allow, by whoever started it.
    pub struct AgentRights {
        role: AgentRole, level: Level, control: Control, reach: Reach, capabilities: BTreeMap<Capability, Decision>, acts: BTreeMap<Act, Decision>,
        confinement: Confinement, shell: bool, opens_tabs: bool, given_less: bool
    }
}

// ---- changing it
args! {
    pub struct PolicyPreset { preset: Level }
    pub struct PolicyCapability { role: AgentRole, capability: Capability, decision: Decision }
    pub struct PolicyAct { role: AgentRole, act: Act, decision: Decision }
    pub struct PolicyControl { role: AgentRole, control: Control }
    pub struct PolicyReach { role: AgentRole, reach: Reach }
    /// Scripts belong to no project.
    pub struct PolicyScript { act: Act, decision: Decision }
    /// The project follows what holds everywhere again.
    pub struct PolicyFollow {}
    /// `role`: only for agents of that role.
    pub struct PolicyApprove { text: Line ; role: AgentRole }
    pub struct PolicyRevoke { approval: u64 }
}
union! {
    "kind"
    /// One change of what agents may do: everywhere, or in the project the command names.
    pub enum PolicyChange {
        Preset(PolicyPreset) = "preset",
        Capability(PolicyCapability) = "capability",
        Act(PolicyAct) = "act",
        Control(PolicyControl) = "control",
        Reach(PolicyReach) = "reach",
        Script(PolicyScript) = "script",
        Follow(PolicyFollow) = "follow",
        /// Give a standing approval. It is for one project.
        Approve(PolicyApprove) = "approve",
        Revoke(PolicyRevoke) = "revoke",
    }
}

wire! {
    /// Something the user allowed once and for all in a project, in their own words: "merge and push without
    /// asking". Every session of the project is told when it starts and after a compaction. It is an
    /// instruction to agents and no permission: nothing that decides about a command ever reads it.
    pub struct StandingApproval { id: u64, project: ProjectId, text: Line, granted_at: Wall ; role: AgentRole }
    /// Where a project chose otherwise: the changes, in order, on top of what holds everywhere.
    pub struct ProjectPolicy { project: ProjectId, changes: Vec<PolicyChange> }
    /// Everything the user set. What holds in a project: `within`.
    pub struct Policies { everywhere: Policy, projects: Vec<ProjectPolicy>, approvals: Vec<StandingApproval>, next_approval: u64 }
}

impl Policy {
    /// The policy that comes with a level. It is v1's, by way of what v1's settings become, so that a user who
    /// changed nothing there finds the same here.
    pub fn preset(level: Level) -> Self {
        crate::authority::v1::Settings::level(level).policy()
    }

    /// What to call it.
    pub fn name(&self) -> Preset {
        match self.level {
            _ if *self != Self::preset(self.level) => Preset::Custom,
            Level::Strict => Preset::Strict,
            Level::Balanced => Preset::Balanced,
            Level::Free => Preset::Free,
        }
    }

    fn change(&mut self, change: &PolicyChange) {
        let mut role = |role: &AgentRole, set: &dyn Fn(&mut RolePolicy)| self.roles.get_mut(role).into_iter().for_each(set);
        match change {
            PolicyChange::Preset(to) => *self = Self::preset(to.preset),
            PolicyChange::Capability(to) => role(&to.role, &|policy| _ = policy.capabilities.insert(to.capability, to.decision)),
            PolicyChange::Act(to) => role(&to.role, &|policy| _ = policy.acts.insert(to.act, to.decision)),
            PolicyChange::Control(to) => role(&to.role, &|policy| policy.control = to.control),
            PolicyChange::Reach(to) => role(&to.role, &|policy| policy.reach = to.reach),
            PolicyChange::Script(to) => _ = self.scripts.acts.insert(to.act, to.decision),
            PolicyChange::Follow(_) | PolicyChange::Approve(_) | PolicyChange::Revoke(_) => {}
        }
    }

    /// What an agent of this role gets that the user or Deckhand itself starts. Unless the role is missing.
    pub fn rights(&self, role: AgentRole, confinement: Confinement, shell: bool) -> Option<AgentRights> {
        let RolePolicy { control, reach, capabilities, acts } = self.roles.get(&role)?.clone();
        Some(AgentRights { role, level: self.level, control, reach, capabilities, acts, confinement, shell, opens_tabs: true, given_less: false })
    }
}

/// Whether two changes set the same thing, so that the later one replaces the other.
fn same_setting(one: &PolicyChange, other: &PolicyChange) -> bool {
    use PolicyChange::*;
    match (one, other) {
        (Capability(a), Capability(b)) => (a.role, a.capability) == (b.role, b.capability),
        (Act(a), Act(b)) => (a.role, a.act) == (b.role, b.act),
        (Control(a), Control(b)) => a.role == b.role,
        (Reach(a), Reach(b)) => a.role == b.role,
        // A preset sets everything.
        (_, Preset(_)) => true,
        _ => false,
    }
}

impl Policies {
    pub fn new(everywhere: Policy) -> Self {
        Self { everywhere, projects: vec![], approvals: vec![], next_approval: 1 }
    }

    /// What holds in this project, or for one that is in none.
    pub fn within(&self, project: Option<&ProjectId>) -> Policy {
        let mut policy = self.everywhere.clone();
        let own = self.projects.iter().find(|own| Some(&own.project) == project);
        own.into_iter().flat_map(|own| &own.changes).for_each(|change| policy.change(change));
        policy
    }

    /// Makes one change of `policy.set`. A refusal changes nothing.
    pub fn change(&mut self, project: Option<&ProjectId>, change: PolicyChange, now: Wall) -> Result<(), Refusal> {
        let unfit = |why| Err(Refusal::new(ErrorCode::BadArguments, why));
        match (change, project) {
            (PolicyChange::Follow(_) | PolicyChange::Approve(_), None) => return unfit("Say for which project."),
            (PolicyChange::Script(_), Some(_)) => return unfit("Scripts belong to no project. Leave the project out."),
            (PolicyChange::Follow(_), Some(project)) => self.projects.retain(|own| own.project != *project),
            (PolicyChange::Approve(PolicyApprove { text, role }), Some(project)) => {
                if text.as_str().trim().is_empty() || text.as_str().chars().count() > APPROVAL_CHARS_MAX {
                    return unfit("An approval is one short sentence of at most 200 characters.");
                }
                if self.approvals.iter().filter(|approval| approval.project == *project).count() >= APPROVALS_MAX {
                    return Err(Refusal::new(ErrorCode::NoRoom, "Every session reads all of a project's approvals, so there can be 20. Revoke one first."));
                }
                self.approvals.push(StandingApproval { id: self.next_approval, project: *project, text, granted_at: now, role });
                self.next_approval += 1;
            }
            (PolicyChange::Revoke(PolicyRevoke { approval }), _) => {
                let before = self.approvals.len();
                self.approvals.retain(|there| there.id != approval);
                if self.approvals.len() == before {
                    return Err(Refusal::new(ErrorCode::NotFound, "There is no such approval."));
                }
            }
            (change, None) => self.everywhere.change(&change),
            (change, Some(project)) => {
                let at = self.projects.iter().position(|own| own.project == *project).unwrap_or_else(|| {
                    self.projects.push(ProjectPolicy { project: *project, changes: vec![] });
                    self.projects.len() - 1
                });
                let changes = &mut self.projects[at].changes;
                changes.retain(|there| !same_setting(there, &change));
                changes.push(change);
            }
        }
        debug_assert_eq!(self.check(), Ok(()));
        Ok(())
    }

    /// The approvals that an agent of this role in this project is told.
    pub fn standing<'a>(&'a self, project: &'a ProjectId, role: AgentRole) -> impl Iterator<Item = &'a StandingApproval> {
        self.approvals.iter().filter(move |approval| approval.project == *project && approval.role.is_none_or(|of| of == role))
    }

    /// What always holds of it, for tests and after it was read from the disk.
    pub fn check(&self) -> Result<(), &'static str> {
        let ids = self.approvals.windows(2).all(|two| two[0].id < two[1].id) && self.approvals.last().is_none_or(|last| last.id < self.next_approval);
        if !ids {
            return Err("two approvals have one id");
        }
        for (i, own) in self.projects.iter().enumerate() {
            if own.changes.is_empty() || self.projects[..i].iter().any(|other| other.project == own.project) {
                return Err("a project is there twice, or for nothing");
            }
            for (j, change) in own.changes.iter().enumerate() {
                if matches!(change, PolicyChange::Script(_) | PolicyChange::Follow(_) | PolicyChange::Approve(_) | PolicyChange::Revoke(_)) {
                    return Err("a project holds a change that isn't its own");
                }
                if own.changes[j + 1..].iter().any(|later| same_setting(change, later)) {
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
    /// What holds where it will work, on that machine.
    pub policy: &'a Policy,
    pub confinement: Confinement,
    pub shell: bool,
    /// Fewer rights, if the parent wants that.
    pub asked: Option<&'a AgentRights>,
}

impl AgentRights {
    pub fn capability(&self, capability: Capability) -> Decision {
        self.capabilities.get(&capability).copied().unwrap_or(Decision::Deny)
    }
    pub fn act(&self, act: Act) -> Decision {
        self.acts.get(&act).copied().unwrap_or(Decision::Deny)
    }

    /// The rights of an agent that this one starts: a subagent, a tab, a session, one on another machine, or
    /// one for a job. Never more than its own, and never less confined. `None`: it may not start one there.
    pub fn child(&self, starting: &Starting<'_>) -> Option<Self> {
        // Whoever a job starts has nobody to ask either.
        let role = if self.role == AgentRole::Job { AgentRole::Job } else { AgentRole::TabAgent };
        let set = starting.policy.rights(role, starting.confinement, starting.shell)?;
        let mut child = self.elsewhere(starting.place, &set)?;
        if let Some(asked) = starting.asked {
            child = child.narrowed(asked);
        }
        child.opens_tabs &= !starting.beside;
        child.given_less = !set.is_within(&Self { opens_tabs: true, ..child.clone() });
        debug_assert!(child.is_within(self));
        Some(child)
    }

    /// What this agent may do on another machine that it reaches: `policy` is that machine's.
    pub fn visiting(&self, policy: &Policy) -> Option<Self> {
        let set = policy.rights(self.role, self.confinement, self.shell)?;
        let visitor = self.elsewhere(Reach::PairedMachines, &set)?;
        Some(Self { given_less: !set.is_within(&Self { opens_tabs: true, ..visitor.clone() }), ..visitor })
    }

    fn elsewhere(&self, place: Reach, set: &Self) -> Option<Self> {
        let reach = self.reach.carried_to(place)?.min(set.reach);
        Some(Self { role: set.role, reach, ..self.narrowed(set) })
    }

    /// What both allow, for this agent.
    pub fn narrowed(&self, to: &Self) -> Self {
        fn both<K: Ord + Copy>(one: &BTreeMap<K, Decision>, other: &BTreeMap<K, Decision>) -> BTreeMap<K, Decision> {
            one.iter().filter_map(|(key, decision)| Some((*key, *decision.min(other.get(key)?)))).collect()
        }
        Self {
            role: self.role,
            level: self.level.min(to.level),
            control: self.control.min(to.control),
            reach: self.reach.min(to.reach),
            capabilities: both(&self.capabilities, &to.capabilities),
            acts: both(&self.acts, &to.acts),
            confinement: self.confinement.max(to.confinement),
            shell: self.shell && to.shell,
            opens_tabs: self.opens_tabs && to.opens_tabs,
            given_less: self.given_less,
        }
    }

    /// Whether it allows nothing that `other` doesn't.
    pub fn is_within(&self, other: &Self) -> bool {
        let capabilities = Capability::ALL.iter().all(|it| self.capability(*it) <= other.capability(*it));
        let acts = Act::ALL.iter().all(|it| self.act(*it) <= other.act(*it));
        let flags = self.shell <= other.shell && self.opens_tabs <= other.opens_tabs && self.confinement >= other.confinement;
        capabilities && acts && flags && self.level <= other.level && self.control <= other.control && self.reach <= other.reach
    }
}

impl ScriptPolicy {
    pub fn act(&self, act: Act) -> Decision {
        self.acts.get(&act).copied().unwrap_or(Decision::Deny)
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
    /// `needed`, here and below: the least that would do.
    pub struct CapabilitySetting { role: AgentRole, capability: Capability, needed: Decision }
    pub struct ActSetting { role: AgentRole, act: Act, needed: Decision }
    pub struct ControlSetting { role: AgentRole, needed: Control }
    pub struct ReachSetting { role: AgentRole, needed: Reach }
    pub struct LevelSetting { needed: Level }
    pub struct ScriptSetting { act: Act, needed: Decision }
    pub struct NamedSetting { name: SettingName }
    pub struct SwitchSetting { command: CommandName }
}
union! {
    "kind"
    /// A setting that can lift a refusal. Each names something that exists, so a client can offer it as a
    /// button. All but the last two are changed by `policy.set`.
    pub enum SettingRef {
        Capability(CapabilitySetting) = "capability",
        Act(ActSetting) = "act",
        Control(ControlSetting) = "control",
        Reach(ReachSetting) = "reach",
        /// The preset, for what no matrix loosens.
        Level(LevelSetting) = "level",
        Script(ScriptSetting) = "script",
        /// One that `setting.set` changes.
        Named(NamedSetting) = "setting",
        /// A switch with a command of its own, like `web.set_access`.
        Switch(SwitchSetting) = "switch",
    }
}
impl SettingRef {
    /// The change of `policy.set` that makes it so. `None` for the last two kinds: they have commands of their own.
    pub fn change(&self) -> Option<PolicyChange> {
        Some(match self {
            Self::Capability(it) => PolicyChange::Capability(PolicyCapability { role: it.role, capability: it.capability, decision: it.needed }),
            Self::Act(it) => PolicyChange::Act(PolicyAct { role: it.role, act: it.act, decision: it.needed }),
            Self::Control(it) => PolicyChange::Control(PolicyControl { role: it.role, control: it.needed }),
            Self::Reach(it) => PolicyChange::Reach(PolicyReach { role: it.role, reach: it.needed }),
            Self::Level(it) => PolicyChange::Preset(PolicyPreset { preset: it.needed }),
            Self::Script(it) => PolicyChange::Script(PolicyScript { act: it.act, decision: it.needed }),
            Self::Named(_) | Self::Switch(_) => return None,
        })
    }
}
wire! {
    /// What it would take to allow what was refused: `setting` and every one in `also`, in this order, since a
    /// preset sets the others anew.
    pub struct Lift { setting: SettingRef, also: Vec<SettingRef> ; capability: Capability }
}
