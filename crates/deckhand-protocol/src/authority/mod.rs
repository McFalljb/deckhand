//! Who may do what: the one place that decides (`docs/plans/rust-core-rewrite.md` §1, 5 and §3.13). The core asks
//! `decide` before a command does anything, and nothing else says yes or no.
//!
//! - [`Row`] is what the table says of a command, whoever sends it: `row(command)`.
//! - [`Asker`] is who sends it, with what they were given. It is made from a [`Caller`] in one place.
//! - [`Target`] is what the core knows of the thing the command is about. The row's [`About`] says what the
//!   core has to look up for it.
//!
//! A question to the user about losing work ("a program still runs in this tab") isn't one of authority: the
//! user's own commands are allowed here, and the command's own domain asks it. Whether anybody is there who could answer
//! is one: `decide_losing` refuses it to a job.
//!
//! What the table can't know, the domains hold: which file it is, whose note, whether a skill is locked. The rules of
//! v1 for that are listed with the part that owns each, in `tests/v1/refuses.txt`.

mod grant;
mod table;

pub use grant::{GrantFacts, GrantPlace, GrantTaken};

use crate::{
    agent::Confinement,
    caller::{AgentRole, Caller},
    command::{
        CommandName,
        agents::{AgentConfigure, HarnessSetting},
        desk::{AsksFirst, PolicySet},
    },
    error::{ErrorCode, Liftable, Refusal},
    id::{AgentId, PluginId},
    macros::choice,
    plugin::PluginCapability,
    policy::{
        Act, AgentRights, Capability, Control, Decision, Level, Lift, Lifts, Policy, PolicyAct, PolicyCapability, PolicyChange, PolicyControl, PolicyScript, Reach, RoleRights, SettingRef, Stranded,
        SwitchSetting,
    },
    settings::SettingName,
    text::Secret,
    which::{Place, Yes},
};

/// From which of their places the user may send a command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Users {
    pub here: bool,
    pub browser: InBrowser,
    /// From the core of another machine. Whether they sat at its window, that core has decided.
    pub elsewhere: bool,
}

/// What the user may do from a browser: never more than at the window, however far away the target is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InBrowser {
    Never,
    /// It is asked for there, and the user agrees at this machine's window.
    AsksHere,
    May,
}

choice! {
    /// What a command is about, and so what the core looks up before it asks: the fields of the `Is` of the
    /// same name.
    pub enum About {
        /// The one who asks, or nothing in particular. No reach is needed, so no command that names a thing of
        /// somebody else's can be about this.
        Itself,
        /// Deckhand on this machine as a whole.
        Deckhand,
        /// A project, session, tab, file or page. Nothing named: the caller's own session.
        Thing,
        /// What agents share: notes, old chats, the library and the checkouts a project has, and which agents there are.
        Shared,
        /// A note that is to be saved.
        NewNote,
        LibraryItem,
        Agent,
        /// One that is to be started, or to go on.
        NewAgent,
        /// Agents that read their settings again while they run.
        Reload,
        /// Agents that are ended while they run, and started anew.
        Restart,
        /// A job as it is.
        Job,
        /// What a job will do.
        JobText,
        /// An app's program, to be started.
        App,
        /// A setting, or what the user has before them: Atlas's drawer, and what has the keyboard.
        Setting,
        /// What `agent.configure` sets of a harness.
        HarnessSetting,
        /// Deckhand as a whole, in a narrow or a wide form.
        Extent,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Agents {
    Never,
    /// Each may, about itself. No setting takes it away: without it no agent can report or answer.
    Itself,
    May {
        capability: Capability,
        control: Control,
        /// The control it takes for what the agent started itself.
        started: Control,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Plugins {
    Never,
    /// Each may, about itself.
    Itself,
    With(PluginCapability),
}

impl Plugins {
    /// Whether one with these capabilities may.
    pub fn lets(self, has: &[PluginCapability]) -> bool {
        match self {
            Self::Never => false,
            Self::Itself => true,
            Self::With(capability) => has.contains(&capability),
        }
    }
}

/// What a command does outside Deckhand, so that no agent gets past what confines it by asking the core.
///
/// `Programs` is for a command whose caller chooses the program, its arguments or what is typed into it. What only
/// starts again, or shows, something the user set up isn't one: Atlas, an agent's restart, the login shell that is
/// asked for its environment, the folder that is shown in Finder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Effect {
    None,
    /// Changes something of Deckhand's that lasts. Most say so by their act already (`Row::lasts`).
    Lasts,
    Files,
    Programs,
    /// Starts one, unless the target is `harmless`, which says only that here.
    MayStartPrograms,
    /// Runs the same program again that the user, or somebody with a shell, opened: the caller chooses neither it nor its
    /// arguments. So it takes no shell. But it runs outside the caller's sandbox, as every program that the core starts.
    RunsAgain,
}

/// When the user is asked, whatever is set for the kind of act.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Asks {
    ByAct,
    /// Its outcome reaches further than the agent itself does (§3.16 B, D19).
    UnlessFree,
    /// A harness asks less from then on (`Is::HarnessSetting`). What several agents would lose, the command says by a warning.
    Always,
}

/// What the table says of one command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Row {
    pub users: Users,
    /// The user's alone, whatever anybody sets: what decides who may do what, and what runs as the user.
    pub trust_root: bool,
    pub about: About,
    pub agents: Agents,
    /// What kind of act it is, if somebody can be asked about that kind.
    pub act: Option<Act>,
    pub effect: Effect,
    pub asks: Asks,
    /// Of agents only Atlas, whatever the others may handle.
    pub atlas_only: bool,
    /// On Strict no agent does it, whatever is set for the kind of act.
    pub not_on_strict: bool,
    pub scripts: bool,
    /// What agents and scripts got from v1's `deckhand do`: on their own machine alone, and never the agent of a job.
    pub as_in_do: bool,
    pub plugins: Plugins,
}

pub const fn row(command: CommandName) -> Row {
    table::of(command)
}

impl Row {
    /// The area it is in, for agents.
    pub const fn capability(&self) -> Option<Capability> {
        match self.agents {
            Agents::May { capability, .. } => Some(capability),
            Agents::Never | Agents::Itself => None,
        }
    }

    /// Whether only this machine's own agents and scripts may: what looks after Deckhand itself, services, what
    /// is remembered or told to every agent here, what an agent says of itself, and what it shows of its own.
    pub const fn local_only(&self) -> bool {
        // (what somebody asked for themselves they take back wherever the user may)
        matches!(self.agents, Agents::Itself if !self.users.elsewhere)
            || matches!(self.agents, Agents::May { control: Control::Deckhand, .. } | Agents::May { capability: Capability::Services, .. })
            || matches!(self.agents, Agents::May { capability: Capability::Memory, .. } if !self.users.elsewhere)
            || matches!(self.act, Some(Act::WriteNote | Act::CurateNotes | Act::Customise))
            || self.as_in_do
    }

    /// Whether it changes something that is still there when the agent is gone. Nobody who may only read does, but for what
    /// is their own (`Agents::Itself`): which of their mail counts as read.
    pub const fn lasts(&self) -> bool {
        use Act::*;
        matches!(self.effect, Effect::Lasts | Effect::Files) || matches!(self.act, Some(Delete | WriteFiles | WriteLibrary | WriteNote | CurateNotes | WriteSkill | Customise | ChangeSettings))
    }

    /// When the user is asked about this target, whatever is set for the kind of act. For everybody who isn't the
    /// user, so that no kind of caller is forgotten. `an_agent`: or a script or a plugin.
    fn asks_about(&self, target: &Target, an_agent: bool) -> Asks {
        match self.asks {
            // It will run outside its author's limits (D19).
            Asks::ByAct if target.is == (Is::JobText { beyond_author: true }) => Asks::UnlessFree,
            // Every agent there would get it at its start, as with `memory.pin`.
            Asks::ByAct if target.is == (Is::NewNote { pinned: true }) => Asks::UnlessFree,
            // Who agrees to this isn't asked by the harness any more.
            _ if matches!(target.is, Is::HarnessSetting { weakens: true, .. }) => Asks::Always,
            // As in v1: agents go by what is set for one that restarts several, and scripts for one that reloads them.
            _ if matches!(target.is, Is::Reload { several: true, .. }) && an_agent || matches!(target.is, Is::Restart { several: true, .. }) && !an_agent => Asks::Always,
            asks => asks,
        }
    }
}

/// Who asks, with what they were given.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Asker<'a> {
    UserHere,
    UserInBrowser,
    UserElsewhere,
    Agent(&'a AgentRights),
    /// One that may nothing where it is. It hears why.
    Stranded(&'a Stranded),
    /// With what is set on this machine: for scripts, and the level.
    Script(&'a Policy),
    Plugin(&'a [PluginCapability]),
    /// In a sandbox. No row lets one do anything.
    Sandboxed,
    /// An app's program, or a page: they answer and never ask.
    Content,
    Core,
    /// One whose rights nobody knows any more.
    Nobody,
}

/// Where the core keeps what callers were given.
pub trait Holds {
    /// An error: it may nothing, and maybe somebody knows why.
    fn agent(&self, agent: &AgentId) -> Result<&AgentRights, Option<&Stranded>>;
    /// What holds outside any project: a script belongs to none.
    fn everywhere(&self) -> &Policy;
    /// The capabilities approved for the version that runs.
    fn plugin(&self, plugin: &PluginId) -> Option<&[PluginCapability]>;
}

impl Caller {
    pub fn asker<'a>(&self, holds: &'a impl Holds) -> Asker<'a> {
        match self {
            Self::UserHere {} => Asker::UserHere,
            Self::UserInBrowser { .. } => Asker::UserInBrowser,
            Self::UserElsewhere { .. } => Asker::UserElsewhere,
            Self::Agent { agent, role } => match holds.agent(agent) {
                Ok(rights) if rights.role == *role => Asker::Agent(rights),
                Err(Some(stranded)) if stranded.role() == *role => Asker::Stranded(stranded),
                _ => Asker::Nobody,
            },
            Self::Sandboxed { .. } => Asker::Sandboxed,
            Self::Script {} => Asker::Script(holds.everywhere()),
            Self::Plugin { plugin } => holds.plugin(plugin).map_or(Asker::Nobody, Asker::Plugin),
            Self::App { .. } | Self::TabHost { .. } => Asker::Content,
            Self::Core {} => Asker::Core,
        }
    }
}

/// What a command is about, as the core found it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Target {
    /// The nearest reach that includes it, from where the caller is. If the command is about several things:
    /// the farthest of them. `PairedMachines` for whatever another machine is asked for.
    pub at: Reach,
    /// Nothing gets lost: the tab is idle, the text is saved, the file to be written is in the agent's own project,
    /// or it is only a preview. Then there is nothing to ask about. For a row that `MayStartPrograms`: it starts none.
    /// `pane.split` moves a tab that is there, `job.set_enabled` switches the job off. `agent.resume`: without a prompt, so nobody is
    /// told anything. When in doubt, false.
    pub harmless: bool,
    /// The command of the switch that is off, if this belongs to something the user switched off.
    pub off: Option<CommandName>,
    pub is: Is,
}

/// What the core looked up. Each kind has its own facts, so none can be forgotten.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Is {
    Itself,
    Deckhand,
    /// `started`: by the caller, and so is an app's tab in the caller's own session, whoever opened it. `taken_over`: an agent
    /// opened it, and the user has typed there. For `file.show` it is the session that shows the file, not where the file is.
    Thing {
        started: bool,
        taken_over: bool,
    },
    Shared,
    /// `pinned`: agents are to get it at every start, or not any more. To change a pin is to pin, whichever command does it.
    NewNote {
        pinned: bool,
    },
    /// `granted`: a saved grant of the user covers this agent, this act and this item, and isn't paused.
    LibraryItem {
        granted: bool,
    },
    /// `started`: by the caller. To a caller who handles more than their own work, so is one that any agent started.
    /// `other_account`: of the caller's harness, on another account.
    Agent {
        started: bool,
        taken_over: bool,
        muted: bool,
        other_account: bool,
        atlas: bool,
    },
    /// `beside`: in a tab or session of its own, not as a subagent of the caller. Of an agent that ended and is to go on:
    /// `started` by the caller, and `other_account` as for `Agent`.
    NewAgent {
        beside: bool,
        started: bool,
        other_account: bool,
    },
    /// `several`: all of a harness, or all of them that changed. `other_account`: as for `Agent`, if it is one.
    Reload {
        several: bool,
        other_account: bool,
    },
    /// The same.
    Restart {
        several: bool,
        other_account: bool,
    },
    Job,
    /// `beyond_author`: it has a script, `script_env` or `access: full`, before or after the change. Not for one that is only switched off.
    JobText {
        beyond_author: bool,
    },
    /// `listed`: the project's own list names it.
    App {
        listed: bool,
    },
    /// `guarded`: one that only the user may change. `window`: and only at this machine's window. See `Is::setting`.
    /// `atlas.show`: guarded when it closes Atlas's drawer, and when Atlas itself asks. `view.focus`: guarded for
    /// whatever takes the user's keys (the palette, Settings, a sheet, a picker, the prompt of Atlas).
    Setting {
        guarded: bool,
        window: bool,
    },
    /// `guarded`: the same. `weakens`: with it the harness does something without asking the user. See
    /// `Is::harness_setting`.
    HarnessSetting {
        guarded: bool,
        weakens: bool,
    },
    /// `wide`: only for the user at this machine's window, among the user's places. To let all plugins go on, to
    /// undo everything since some time, to give an agent access from a browser that was paired long ago, to open a
    /// plugin's page, or to apply a template instead of showing what it would do.
    Extent {
        wide: bool,
    },
}

impl Is {
    pub const fn about(&self) -> About {
        match self {
            Self::Itself => About::Itself,
            Self::Deckhand => About::Deckhand,
            Self::Thing { .. } => About::Thing,
            Self::Shared => About::Shared,
            Self::NewNote { .. } => About::NewNote,
            Self::LibraryItem { .. } => About::LibraryItem,
            Self::Agent { .. } => About::Agent,
            Self::NewAgent { .. } => About::NewAgent,
            Self::Reload { .. } => About::Reload,
            Self::Restart { .. } => About::Restart,
            Self::Job => About::Job,
            Self::JobText { .. } => About::JobText,
            Self::App { .. } => About::App,
            Self::Setting { .. } => About::Setting,
            Self::HarnessSetting { .. } => About::HarnessSetting,
            Self::Extent { .. } => About::Extent,
        }
    }
    /// What a caller may do the most with, of what a command can be about.
    const fn easiest(about: About) -> Self {
        match about {
            About::Itself => Self::Itself,
            About::Deckhand => Self::Deckhand,
            About::Thing => Self::Thing { started: true, taken_over: false },
            About::Shared => Self::Shared,
            About::NewNote => Self::NewNote { pinned: false },
            About::LibraryItem => Self::LibraryItem { granted: true },
            About::Agent => Self::Agent { started: true, taken_over: false, muted: false, other_account: false, atlas: false },
            About::NewAgent => Self::NewAgent { beside: false, started: true, other_account: false },
            About::Reload => Self::Reload { several: false, other_account: false },
            About::Restart => Self::Restart { several: true, other_account: false },
            About::Job => Self::Job,
            About::JobText => Self::JobText { beyond_author: false },
            About::App => Self::App { listed: true },
            About::Setting => Self::Setting { guarded: false, window: false },
            About::HarnessSetting => Self::HarnessSetting { guarded: false, weakens: false },
            About::Extent => Self::Extent { wide: false },
        }
    }
    /// The same of what somebody is asked about the most.
    const fn asked_most(about: About) -> Self {
        match about {
            About::Thing => Self::Thing { started: false, taken_over: false },
            About::NewNote => Self::NewNote { pinned: true },
            About::LibraryItem => Self::LibraryItem { granted: false },
            About::Agent => Self::Agent { started: false, taken_over: false, muted: false, other_account: false, atlas: false },
            About::NewAgent => Self::NewAgent { beside: false, started: false, other_account: false },
            About::Reload => Self::Reload { several: true, other_account: false },
            About::JobText => Self::JobText { beyond_author: true },
            About::HarnessSetting => Self::HarnessSetting { guarded: false, weakens: true },
            other => Self::easiest(other),
        }
    }
    const fn started(&self) -> bool {
        matches!(self, Self::Thing { started: true, .. } | Self::Agent { started: true, .. } | Self::NewAgent { started: true, .. })
    }
    /// Whether only this machine's window may, among the user's places.
    const fn at_the_window(&self) -> bool {
        matches!(self, Self::Extent { wide: true } | Self::Setting { window: true, .. } | Self::NewNote { pinned: true })
    }
    /// Whether the user may at the window of a machine that this one is paired with. (Not to restart one certain agent.)
    const fn may_come_from_elsewhere(&self) -> bool {
        !self.at_the_window() && !matches!(self, Self::Restart { several: false, .. })
    }
    const fn atlas(&self) -> bool {
        matches!(self, Self::Agent { atlas: true, .. })
    }
}

impl Target {
    /// The caller itself, or nothing in particular.
    pub const ITSELF: Self = Self::new(Reach::OwnSession, Is::Itself);

    pub const fn new(at: Reach, is: Is) -> Self {
        Self { at, harmless: false, off: None, is }
    }
    /// What a caller may do the most with: if they may not do the command about this, then about nothing.
    pub const fn easiest(command: CommandName) -> Self {
        Self { harmless: true, ..Self::new(Reach::OwnSession, Is::easiest(row(command).about)) }
    }
    /// These stand for all that a command can be about, as to whether the user is asked: that one, the same where something is
    /// lost, and what a caller is asked about the most. (How far one is only decides whether they may.)
    pub const fn to_ask_about(command: CommandName) -> [Self; 3] {
        let easiest = Self::easiest(command);
        [easiest, Self { harmless: false, ..easiest }, Self::new(easiest.at, Is::asked_most(row(command).about))]
    }
}

/// What `decide` says.
#[derive(Debug, Clone, PartialEq)]
pub enum Verdict {
    Allow,
    /// Allowed by a saved grant, so the change belongs to that grant's undo group.
    Granted,
    /// Once the user says yes.
    Ask,
    Refuse(Refusal),
}

/// Whether `asker` may send `command` about `target`.
///
/// # Panics
/// If `target` isn't what the row says the command is about. That is a mistake in the core.
pub fn decide(asker: Asker<'_>, command: CommandName, target: &Target) -> Verdict {
    decide_losing(asker, command, target, None)
}
/// The same where `lost` would be lost, a sentence for the user. Somebody has to agree to that, so it is refused if nobody is
/// there who could. Everybody else is told what `decide` says, and is asked about it besides.
pub fn decide_losing(asker: Asker<'_>, command: CommandName, target: &Target, lost: Option<&str>) -> Verdict {
    let row = row(command);
    assert_eq!(row.about, target.is.about(), "{command}: the core looked up something else");
    let outcome = match asker {
        Asker::Core => Ok(Verdict::Allow),
        Asker::UserHere => user(row.users.here, &row, target),
        // Another machine's services are for its own window, and for that of a machine it is paired with (D10).
        Asker::UserInBrowser if row.capability() == Some(Capability::Services) && target.at == Reach::PairedMachines => user(false, &row, target),
        Asker::UserInBrowser => {
            let may = user(row.users.browser != InBrowser::Never && !target.is.at_the_window(), &row, target);
            if row.users.browser == InBrowser::AsksHere { may.map(|_| Verdict::Ask) } else { may }
        }
        // (from there, never on to a third machine)
        Asker::UserElsewhere => user(row.users.elsewhere && target.is.may_come_from_elsewhere() && target.at < Reach::PairedMachines, &row, target),
        Asker::Agent(rights) => agent(rights, None, &row, target, lost),
        Asker::Stranded(it) => agent(&it.would, Some(it), &row, target, lost),
        Asker::Script(policy) => script(policy, &row, target),
        Asker::Plugin(capabilities) => plugin(capabilities, &row, target),
        Asker::Sandboxed => Err(users_only("Nothing in a sandbox may ask Deckhand for this.")),
        Asker::Content => Err(users_only("The program of a tab can't send commands.")),
        Asker::Nobody => Err(users_only("Deckhand doesn't know this caller any more.")),
    };
    outcome.unwrap_or_else(Verdict::Refuse)
}

impl Stranded {
    /// What it takes until it may anything where it is.
    pub fn why(&self) -> Refusal {
        let mut way = InTheWay::default();
        way.add(Liftable::OutOfReach, self.would.lifts_reach(Reach::OwnSession));
        way.stranded(self);
        way.told(None).err().unwrap_or_else(given_less)
    }
}

/// Whether there is anything that `asker` may do with `command`, at once or after the user's yes. **What a caller is told
/// of goes by this:** the commands in `deckhand help`, and an agent's tools (`Profile::offered`). If not, each try would be
/// refused.
pub fn offers(asker: Asker<'_>, command: CommandName) -> bool {
    !matches!(decide(asker, command, &Target::easiest(command)), Verdict::Refuse(_))
}

/// Whether the user is asked before `asker` does this, when nobody knows yet what it will be about.
pub fn asks_first(asker: Asker<'_>, command: CommandName) -> AsksFirst {
    let said = Target::to_ask_about(command).map(|target| decide(asker, command, &target));
    let may = said.iter().filter(|it| !matches!(it, Verdict::Refuse(_)));
    let asks = may.clone().filter(|it| **it == Verdict::Ask).count();
    match asks {
        0 => AsksFirst::Never,
        all if all == may.count() => AsksFirst::Always,
        _ => AsksFirst::Sometimes,
    }
}

/// Whether this place of the user may say yes to a question about `command`: only one that could have sent
/// it. So a browser can't agree to what is for this machine's window. What only agents send, that window answers.
pub fn may_answer(user: Asker<'_>, command: CommandName, target: &Target) -> bool {
    if row(command).users == table::NOBODY {
        return user == Asker::UserHere;
    }
    matches!(user, Asker::UserHere | Asker::UserInBrowser | Asker::UserElsewhere) && decide(user, command, target) == Verdict::Allow
}

/// What `confirm.accept` takes: whoever has it may say yes. Only somebody who `may_answer` is told it.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[cfg_attr(feature = "export", derive(ts_rs::TS, schemars::JsonSchema))]
#[serde(transparent)]
pub struct AcceptToken(Secret);

impl AcceptToken {
    /// `command` and `target`: what the question is about.
    pub fn told_to(reader: Asker<'_>, command: CommandName, target: &Target, token: Secret) -> Option<Self> {
        may_answer(reader, command, target).then_some(Self(token))
    }
    /// To compare in constant time. Never to print.
    pub fn reveal(&self) -> &str {
        self.0.reveal()
    }
}
crate::id::no_ids!(AcceptToken);
#[cfg(test)]
impl crate::sample::Sample for AcceptToken {
    fn sample(from: &mut crate::sample::Source) -> Self {
        Self(crate::sample::Sample::sample(from))
    }
}

type Outcome = Result<Verdict, Refusal>;

fn users_only(message: &str) -> Refusal {
    Refusal::new(ErrorCode::UserOnly, message)
}

fn user(here: bool, row: &Row, target: &Target) -> Outcome {
    // Another machine only takes what a user may send from elsewhere.
    if here && (target.at < Reach::PairedMachines || row.users.elsewhere && target.is.may_come_from_elsewhere()) {
        return Ok(Verdict::Allow);
    }
    Err(users_only("This can only be done in Deckhand's own window, on the machine it is about."))
}

/// The rules that no setting loosens, for everybody but the user.
fn whoever(row: &Row, target: &Target) -> Result<(), Refusal> {
    if row.local_only() && target.at == Reach::PairedMachines {
        return Err(users_only("No agent or script does this on another machine than its own."));
    }
    match target.is {
        Is::Setting { guarded: true, .. } | Is::Setting { window: true, .. } | Is::HarnessSetting { guarded: true, .. } => Err(users_only("Only the user does this.")),
        // (to read a document from the disk again closes nothing)
        Is::Agent { taken_over: true, .. } | Is::Thing { taken_over: true, .. } if row.act == Some(Act::CloseTab) && row.capability() != Some(Capability::Files) => {
            Err(Refusal::new(ErrorCode::TakenOver, "The user has typed there, so only they close it."))
        }
        _ => Ok(()),
    }
}

/// The same for scripts and plugins.
fn who_is_no_agent(row: &Row, target: &Target) -> Result<(), Refusal> {
    if matches!(target.is, Is::Restart { several: false, .. }) {
        return Err(users_only("Only the user and Atlas restart one certain agent."));
    }
    whoever(row, target)
}

/// The rules that no setting loosens, for agents.
fn whatever_is_set(rights: &AgentRights, row: &Row, target: &Target) -> Result<(), Refusal> {
    match target.is {
        Is::Agent { other_account: true, .. } | Is::NewAgent { other_account: true, .. } | Is::Reload { other_account: true, .. } | Is::Restart { other_account: true, .. } => {
            return Err(Refusal::new(ErrorCode::NotFound, "There is no such agent."));
        }
        Is::Agent { muted: true, .. } if row.act == Some(Act::MessageAgent) => return Err(Refusal::new(ErrorCode::Muted, "The user muted this agent.")),
        _ => {}
    }
    if row.atlas_only && rights.role != AgentRole::Atlas {
        return Err(users_only("Only the user and Atlas do this."));
    }
    if rights.role == AgentRole::Job {
        if row.as_in_do {
            return Err(users_only("A job's agent can't do this."));
        }
        if matches!(row.about, About::Job | About::JobText) {
            return Err(users_only("A job can't create, change, start or stop jobs."));
        }
        if row.act == Some(Act::Delete) {
            return Err(users_only("A job never deletes anything: nobody is there to agree."));
        }
        if row.asks_about(target, true) == Asks::Always {
            return Err(users_only("This always needs the user's yes, and nobody watches a job."));
        }
    }
    let (confinement, shell) = (rights.bounds.confinement, rights.bounds.shell);
    let fits = match row.effect {
        // Another machine's sandbox, or a run whose confinement nobody knows, counts as one that may only read.
        _ if row.lasts() && confinement > Confinement::Sandboxed => false,
        Effect::None | Effect::Lasts => true,
        Effect::Files => confinement == Confinement::None || distance(row, target) == Reach::OwnSession,
        Effect::MayStartPrograms if target.harmless => true,
        Effect::Programs | Effect::MayStartPrograms | Effect::RunsAgain => {
            // A listed app is the project's own, and the harness still asks as it does.
            let listed = target.is == Is::App { listed: true };
            (shell || row.effect == Effect::RunsAgain) && (confinement == Confinement::None || listed && confinement == Confinement::Sandboxed)
        }
    };
    if !fits {
        return Err(users_only("This agent is confined, and this would get past that."));
    }
    if matches!(target.is, Is::NewAgent { beside: true, .. }) && !rights.opens_tabs {
        return Err(users_only("An agent that another one opened can't open more tabs."));
    }
    Ok(())
}

fn given_less() -> Refusal {
    Refusal::new(ErrorCode::GivenLess, "Whoever started this agent, or its own machine, gave it fewer rights than this takes.")
}

/// Everything that stands against a request. All of it is gathered first, and then `told` says what the caller hears of it.
#[derive(Default)]
struct InTheWay {
    /// What no setting lifts, whatever the user chooses. The first that was found.
    for_good: Option<Refusal>,
    /// Where the user has to choose anew, since nobody can read what they chose.
    anew: Vec<(Liftable, SettingRef)>,
    /// All that a setting lifts, each once. A preset comes before what it sets anew.
    settings: Vec<(Liftable, SettingRef)>,
    /// The caller may nothing where it is.
    is_stranded: bool,
}

impl InTheWay {
    fn never(&mut self, rule: Result<(), Refusal>) {
        self.for_good = self.for_good.take().or(rule.err());
    }
    /// `None`: whoever started the agent chose so, or its own machine says so.
    fn add(&mut self, code: Liftable, lifts: Option<Vec<Lifts>>) {
        self.never(lifts.as_ref().map(|_| ()).ok_or_else(given_less));
        for lifts in lifts.into_iter().flatten() {
            let (all, setting) = match lifts {
                Lifts::Anew(setting) => (&mut self.anew, setting),
                Lifts::Choice(setting) => (&mut self.settings, setting),
            };
            if !all.iter().any(|(_, there)| *there == setting) {
                all.push((code, setting));
            }
        }
    }
    fn off(&mut self, target: &Target) {
        if let Some(command) = target.off {
            self.add(Liftable::SwitchedOff, Some(vec![Lifts::Choice(SettingRef::Switch(SwitchSetting { command }))]));
        }
    }
    fn stranded(&mut self, it: &Stranded) {
        self.is_stranded = true;
        self.never(if it.for_good { Err(given_less()) } else { Ok(()) });
    }

    /// **The one rule for what is told.** The first of these that there is, and nothing of the others:
    ///
    /// 1. What no setting lifts. So a refusal without a way out comes at the first step or never, and nobody changes a setting for
    ///    nothing. It only counts if it is certain whatever a choice says that can't be read.
    /// 2. Where the user has to choose anew. A switch or settings can still come up after that, for nobody knows before what holds
    ///    there. That is the one time when somebody hears of something new.
    /// 3. The switch and all the settings that it takes, together.
    fn told(self, capability: Option<Capability>) -> Result<(), Refusal> {
        if let Some(refusal) = self.for_good {
            return Err(refusal);
        }
        let is_unread = !self.anew.is_empty();
        let mut lifts = if is_unread { self.anew } else { self.settings }.into_iter();
        let Some(first) = lifts.next() else { return Ok(()) };
        let (code, message) = match first.0 {
            _ if is_unread => (first.0, NOT_READ),
            Liftable::SwitchedOff => (first.0, why_not(&first)),
            _ if self.is_stranded => (Liftable::OutOfReach, "Whoever started this agent doesn't get to where it works any more."),
            _ => (first.0, why_not(&first)),
        };
        Err(Refusal::liftable(code, message, Lift { setting: first.1, also: lifts.map(|(_, setting)| setting).collect(), capability }))
    }
}

/// `stranded`: it may nothing now, and `rights` are only what it would have.
fn agent(rights: &AgentRights, stranded: Option<&Stranded>, row: &Row, target: &Target, lost: Option<&str>) -> Outcome {
    let mut way = InTheWay::default();
    let (verdict, capability) = match row.agents {
        Agents::Itself if target.at < Reach::PairedMachines || !row.local_only() => {
            way.add(Liftable::OutOfReach, rights.lifts_reach(distance(row, target)));
            (Verdict::Allow, None)
        }
        Agents::May { capability, control, started } => {
            way.never(whoever(row, target));
            way.never(whatever_is_set(rights, row, target));
            let control = if target.is.started() { started } else { control };
            (by_its_rights(rights, capability, control, row, target, &mut way), Some(capability))
        }
        _ => return Err(users_only("No agent can do this.")),
    };
    stranded.into_iter().for_each(|it| way.stranded(it));
    if let Some(lost) = lost.filter(|_| rights.role == AgentRole::Job) {
        // (what it is, only one hears that needs nothing but the user's yes)
        let may_know = way.anew.iter().chain(&way.settings).all(|(code, _)| *code == Liftable::Unattended);
        let lost = if may_know { lost } else { "Something would be lost." };
        way.never(Err(users_only(&format!("This needs the user's yes, and nobody watches a job. {lost}"))));
    }
    way.told(capability)?;
    if stranded.is_some() { Err(given_less()) } else { Ok(verdict) }
}

/// What its rights say, with all that is in the way of it.
fn by_its_rights(rights: &AgentRights, capability: Capability, control: Control, row: &Row, target: &Target, way: &mut InTheWay) -> Verdict {
    let role = rights.role;
    let act = act_of(row, target);
    let has_grant = target.is == (Is::LibraryItem { granted: true });
    // On Strict no grant answers. For a job that was given no more than a question, another preset is the way.
    let grant_waits = has_grant && role == AgentRole::Job && rights.level() == Level::Strict;
    let grant_waits = grant_waits && rights.bounds.capability(capability).min(act.map_or(Decision::Allow, |act| rights.bounds.act(act))) == Decision::Ask;
    let granted = has_grant && (rights.level() != Level::Strict || grant_waits);
    // Nobody is there to say yes to a job, so for one a question is a refusal, unless a grant answers it.
    let waits = role != AgentRole::Job || granted;
    let needed = if waits { Decision::Ask } else { Decision::Allow };
    let mut asked = false;
    way.off(target);

    let asks = row.asks_about(target, true);
    let mut under = None;
    if asks == Asks::UnlessFree && rights.level() != Level::Free {
        asked = true;
        under = (!waits).then_some((Liftable::Unattended, Level::Free));
    }
    let is_to_atlas = target.is.atlas() && row.act == Some(Act::MessageAgent);
    if (is_to_atlas || row.not_on_strict) && rights.level() == Level::Strict {
        under = Some((Liftable::NotPermitted, Level::Balanced));
    }
    if grant_waits {
        under = Some((Liftable::Unattended, Level::Balanced));
    }
    let preset;
    let rights = match under {
        None => rights,
        Some((code, needed)) => {
            way.add(code, rights.lifts_level(needed));
            // It sets the rest anew: what else it takes is what is still in the way then.
            preset = rights.under(needed);
            &preset
        }
    };
    let mut weigh = |decision: Decision, lifts: Option<Vec<Lifts>>| {
        asked |= decision == Decision::Ask;
        if decision < needed {
            way.add(if decision == Decision::Deny { Liftable::NotPermitted } else { Liftable::Unattended }, lifts);
        }
    };
    let below = |decision: Option<&Decision>| *decision.unwrap_or(&Decision::Deny) < needed;
    let in_area = rights.lifts(rights.bounds.capability(capability) >= needed, |it| {
        below(it.allows.capabilities.get(&capability)).then_some(PolicyChange::Capability(PolicyCapability { role: it.role, capability, decision: needed }))
    });
    weigh(rights.capability(capability), in_area);
    for act in act.into_iter().chain(also(target)) {
        let of_act = rights.lifts(rights.bounds.act(act) >= needed, |it| below(it.allows.acts.get(&act)).then_some(PolicyChange::Act(PolicyAct { role: it.role, act, decision: needed })));
        weigh(rights.act(act), of_act);
    }
    let takes = takes(control, capability, row, target);
    if takes > rights.control() {
        let lift = |it: &RoleRights| (it.allows.control < takes).then_some(PolicyChange::Control(PolicyControl { role: it.role, control: takes }));
        way.add(Liftable::NotPermitted, rights.lifts(rights.bounds.control >= takes, lift));
    }
    // (and to where it is itself)
    way.add(Liftable::OutOfReach, rights.lifts_reach(distance(row, target)));
    match (asks, asked) {
        (Asks::Always, _) => Verdict::Ask,
        (_, false) => Verdict::Allow,
        (_, true) if granted => Verdict::Granted,
        (_, true) => Verdict::Ask,
    }
}

/// The refusal names the place.
const NOT_READ: &str = "Deckhand can't read what the user chose for agents there, so this waits until they choose again.";
/// What somebody is told about the first thing in their way.
const fn why_not(first: &(Liftable, SettingRef)) -> &'static str {
    let change = if let SettingRef::Policy(set) = &first.1 { Some(&set.change) } else { None };
    match (first.0, change) {
        (Liftable::SwitchedOff, _) => "The user switched this off.",
        (Liftable::OutOfReach, _) => "This is farther than the agent may reach.",
        (Liftable::Unattended, _) => "This needs the user's yes, and nobody watches a job.",
        (Liftable::NotPermitted, Some(PolicyChange::Capability(_))) => "Agents may not do this kind of work here.",
        (Liftable::NotPermitted, Some(PolicyChange::Control(_))) => "This is beyond what the agent may handle.",
        (Liftable::NotPermitted, Some(PolicyChange::Preset(_))) => "On Strict, no agent can do this.",
        (Liftable::NotPermitted, Some(PolicyChange::Script(_))) => "Scripts may not make this kind of change here.",
        (Liftable::NotPermitted, _) => "Agents may not make this kind of change here.",
    }
}

/// How far an agent has to reach for it.
fn distance(row: &Row, target: &Target) -> Reach {
    match row.about {
        // Nothing near is out of reach. On another machine it is that machine's.
        About::Itself | About::LibraryItem if target.at < Reach::PairedMachines => Reach::OwnSession,
        // Atlas works for every project, so every agent has it near.
        About::Agent if target.is.atlas() && target.at < Reach::PairedMachines => Reach::OwnSession,
        About::Deckhand | About::Setting | About::HarnessSetting | About::Extent => target.at.max(Reach::AllLocal),
        _ => target.at,
    }
}

/// The control it takes: `row` says how much, and where the target is can make it more.
fn takes(row_says: Control, capability: Capability, row: &Row, target: &Target) -> Control {
    match target.is {
        // What isn't in its own session is the user's.
        Is::Thing { .. } | Is::App { .. } if target.at > Reach::OwnSession => row_says.max(Control::Workspace),
        Is::Shared | Is::NewNote { .. } => {
            // Beyond its own project an agent reads the notes and chats of linked ones, and nothing else of theirs.
            // Only who looks after all of Deckhand sees more of those, or changes any (§3.16 C).
            let (shared_with, beyond) = match capability {
                Capability::Agents => return row_says,
                Capability::Memory if row.act.is_none() => (Reach::LinkedProjects, Control::Deckhand),
                _ if row.act.is_none() => (Reach::SameProject, Control::Workspace),
                _ => (Reach::SameProject, Control::Deckhand),
            };
            if target.at > shared_with { row_says.max(beyond) } else { row_says }
        }
        _ => row_says,
    }
}

/// The kind of act that somebody can be asked about here. To write to an agent that the caller started, or
/// to end it, isn't any.
fn act_of(row: &Row, target: &Target) -> Option<Act> {
    // Whether a tab is idle or a file is in the agent's own project makes a difference to these. To delete
    // something, to restart an agent or to change a setting is never without effect.
    // (one that goes on is told something only with a prompt)
    let can_be_harmless = matches!((target.is, row.act), (Is::NewAgent { .. }, _) | (_, Some(Act::CloseTab | Act::WriteFiles | Act::WriteLibrary | Act::OpenLink)));
    let can_be_harmless = can_be_harmless && row.effect != Effect::MayStartPrograms;
    let own_agent = matches!((target.is, row.act), (Is::Agent { started: true, .. } | Is::NewAgent { started: true, .. }, Some(Act::CloseTab | Act::MessageAgent)));
    row.act.filter(|_| !own_agent && !(target.harmless && can_be_harmless))
}

/// To save a note with a pin is both: to save it, and to pin it.
fn also(target: &Target) -> Option<Act> {
    (target.is == Is::NewNote { pinned: true }).then_some(Act::CurateNotes)
}

fn script(policy: &Policy, row: &Row, target: &Target) -> Outcome {
    if !row.scripts || target.at == Reach::PairedMachines {
        return Err(users_only("A script can't do this."));
    }
    who_is_no_agent(row, target)?;
    let mut way = InTheWay::default();
    way.off(target);
    let act = act_of(row, target).map(|act| (act, policy.scripts.act(act)));
    if let Some((act, Decision::Deny)) = act {
        let change = PolicyChange::Script(PolicyScript { act, decision: Decision::Ask });
        way.add(Liftable::NotPermitted, Some(vec![Lifts::Choice(SettingRef::Policy(PolicySet { change, place: Place::Default(Yes) }))]));
    }
    way.told(None)?;
    let asks = match row.asks_about(target, false) {
        Asks::Always => true,
        Asks::UnlessFree => policy.level != Level::Free,
        Asks::ByAct => false,
    };
    Ok(if asks || matches!(act, Some((_, Decision::Ask))) { Verdict::Ask } else { Verdict::Allow })
}

fn plugin(capabilities: &[PluginCapability], row: &Row, target: &Target) -> Outcome {
    if !row.plugins.lets(capabilities) {
        return Err(users_only("This plugin wasn't approved for that."));
    }
    if target.at == Reach::PairedMachines {
        return Err(users_only("A plugin acts only on the machine it runs on."));
    }
    who_is_no_agent(row, target)?;
    let mut way = InTheWay::default();
    way.off(target);
    way.told(None)?;
    // No level is about plugins, so none lets one do without the user's yes. But the user approved of just this with
    // `send_text` and `file_write`.
    let is_approved = |act| matches!(act, Act::MessageAgent | Act::WriteFiles);
    let asks = row.asks_about(target, false) != Asks::ByAct || act_of(row, target).is_some_and(|act| !is_approved(act));
    Ok(if asks { Verdict::Ask } else { Verdict::Allow })
}

impl Is {
    /// `plugin.pause_all`: anywhere the user stops them, and at the window they let them go on.
    pub const fn all_plugins(paused: bool) -> Self {
        Self::Extent { wide: !paused }
    }
    /// Agents, scripts and plugins change how things look, and nothing else. What reaches the user when they
    /// aren't looking is set at this machine's window. A new setting counts as guarded.
    pub const fn setting(name: SettingName) -> Self {
        use SettingName::*;
        Self::Setting { guarded: !matches!(name, Theme | Appearance | TextSize | TerminalTextSize | ReduceMotion | DimPanes), window: matches!(name, AtlasNotifications | Notifications) }
    }
    /// The same for `agent.configure`: Atlas chooses a model and how it thinks, and for one project its flags and its account,
    /// too. What counts everywhere of these, what a harness goes on with at a limit, that it never asks, and whether a
    /// project uses it at all, only the user does. `weakens`: the harness's adapter says that it does something without
    /// asking with these flags. When in doubt, true.
    pub const fn harness_setting(to: &AgentConfigure, weakens: bool) -> Self {
        use HarnessSetting::*;
        let guarded = match to.set {
            Model(_) => false,
            Flags(_) | Account(_) => matches!(to.place, Place::Default(_)),
            Fallback(_) | SkipPermissions(_) | Use(_) => true,
        };
        Self::HarnessSetting { guarded, weakens }
    }
}
