//! Who may do what: the one place that decides (`docs/plans/rust-core-rewrite.md` §1, 5 and §3.13). The core asks
//! `decide` before a command does anything, and nothing else says yes or no.
//!
//! - [`Row`] is what the table says of a command, whoever sends it: `row(command)`.
//! - [`Asker`] is who sends it, with what they were given. It is made from a [`Caller`] in one place.
//! - [`Target`] is what the core knows of the thing the command is about. The row's [`About`] says what the
//!   core has to look up for it.
//!
//! A question to the user about losing work ("a program still runs in this tab") isn't one of authority: the
//! user's own commands are allowed here, and the command's own domain asks it. Only what a browser may ask for and
//! this machine's window has to agree to (`Row::yes_here`) is a question for the user as well.

mod table;
pub mod v1;

use crate::{
    agent::Confinement,
    caller::{AgentRole, Caller},
    command::CommandName,
    error::{ErrorCode, Liftable, Refusal},
    id::{AgentId, PluginId},
    macros::choice,
    plugin::PluginCapability,
    policy::{
        Act, ActSetting, AgentRights, Capability, CapabilitySetting, Control, ControlSetting, Decision, Level, LevelSetting, Lift, Policy, Reach, ReachSetting, ScriptPolicy, ScriptSetting,
        SettingRef, SwitchSetting,
    },
    settings::SettingName,
};

/// From which of their places the user may send a command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Users {
    pub here: bool,
    pub browser: bool,
    /// From the core of another machine. Whether they sat at its window, that core has decided.
    pub elsewhere: bool,
}

choice! {
    /// What a command is about, and so what the core looks up before it asks: the fields of the `Is` of the
    /// same name.
    pub enum About {
        /// The one who asks, or nothing in particular. No reach is needed.
        Itself,
        /// Deckhand on this machine as a whole.
        Deckhand,
        /// A project, session, tab, file or page. Nothing named: the caller's own session.
        Thing,
        /// Notes and old chats.
        Shared,
        LibraryItem,
        Agent,
        /// One that is to be started.
        NewAgent,
        /// A job as it is.
        Job,
        /// What a job will do.
        JobText,
        /// An app's program, to be started.
        App,
        Setting,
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

/// What a command does outside Deckhand, so that no agent gets past what confines it by asking the core.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Effect {
    None,
    Files,
    Programs,
}

/// When the user is asked, whatever is set for the kind of act.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Asks {
    ByAct,
    /// Its outcome reaches further than the agent itself does (§3.16 B, D19).
    UnlessFree,
    /// It stops the work of several agents, and only the user can tell what that costs.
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
    /// Only this machine's window says yes to it, also when a browser asked.
    pub yes_here: bool,
    pub scripts: bool,
    pub plugins: Plugins,
}

pub const fn row(command: CommandName) -> Row {
    table::of(command)
}

impl Row {
    /// Whether only this machine's own agents and scripts may: what looks after Deckhand itself, services, what
    /// is remembered or told to every agent here, and what an agent says of itself.
    pub const fn local_only(&self) -> bool {
        matches!(self.agents, Agents::Itself | Agents::May { control: Control::Deckhand, .. } | Agents::May { capability: Capability::Services, .. })
            || matches!(self.act, Some(Act::WriteNote | Act::CurateNotes | Act::Customise))
    }
}

/// Who asks, with what they were given.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Asker<'a> {
    UserHere,
    UserInBrowser,
    UserElsewhere,
    Agent(&'a AgentRights),
    Script(&'a ScriptPolicy),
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
    fn agent(&self, agent: &AgentId) -> Option<&AgentRights>;
    fn scripts(&self) -> &ScriptPolicy;
    /// The capabilities approved for the version that runs.
    fn plugin(&self, plugin: &PluginId) -> Option<&[PluginCapability]>;
}

impl Caller {
    pub fn asker<'a>(&self, holds: &'a impl Holds) -> Asker<'a> {
        match self {
            Self::UserHere {} => Asker::UserHere,
            Self::UserInBrowser { .. } => Asker::UserInBrowser,
            Self::UserElsewhere { .. } => Asker::UserElsewhere,
            Self::Agent { agent, role } => holds.agent(agent).filter(|rights| rights.role == *role).map_or(Asker::Nobody, Asker::Agent),
            Self::Sandboxed { .. } => Asker::Sandboxed,
            Self::Script {} => Asker::Script(holds.scripts()),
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
    /// Nothing gets lost: the tab is idle, the text is saved, the file is one the agent made in its own
    /// project, or it is only a preview. Then there is nothing to ask about. When in doubt, false.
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
    /// `started`: by the caller. `taken_over`: an agent opened it, and the user has typed there.
    Thing {
        started: bool,
        taken_over: bool,
    },
    Shared,
    /// `granted`: a saved grant of the user covers this agent, this act and this item, and isn't paused.
    LibraryItem {
        granted: bool,
    },
    /// `other_account`: of the caller's harness, on another account.
    Agent {
        started: bool,
        taken_over: bool,
        muted: bool,
        other_account: bool,
        atlas: bool,
    },
    /// `beside`: in a tab or session of its own, not as a subagent of the caller.
    NewAgent {
        beside: bool,
    },
    Job,
    /// `beyond_author`: it has a script, `script_env` or `access: full`, before or after the change.
    JobText {
        beyond_author: bool,
    },
    /// `listed`: the project's own list names it.
    App {
        listed: bool,
    },
    /// `guarded`: one that only the user may change. `window`: and only at this machine's window. See `Is::setting`.
    Setting {
        guarded: bool,
        window: bool,
    },
    /// `wide`: only for the user at this machine's window, among the user's places. To let all plugins go on, to
    /// undo everything since some time, or to give an agent access from a browser that was paired long ago.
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
            Self::LibraryItem { .. } => About::LibraryItem,
            Self::Agent { .. } => About::Agent,
            Self::NewAgent { .. } => About::NewAgent,
            Self::Job => About::Job,
            Self::JobText { .. } => About::JobText,
            Self::App { .. } => About::App,
            Self::Setting { .. } => About::Setting,
            Self::Extent { .. } => About::Extent,
        }
    }
    const fn started(&self) -> bool {
        matches!(self, Self::Thing { started: true, .. } | Self::Agent { started: true, .. })
    }
}

impl Target {
    /// The caller itself, or nothing in particular.
    pub const ITSELF: Self = Self::new(Reach::OwnSession, Is::Itself);

    pub const fn new(at: Reach, is: Is) -> Self {
        Self { at, harmless: false, off: None, is }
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
    let row = row(command);
    assert_eq!(row.about, target.is.about(), "{command}: the core looked up something else");
    let outcome = match asker {
        Asker::Core => Ok(Verdict::Allow),
        Asker::UserHere => user(row.users.here, &row, target),
        Asker::UserInBrowser | Asker::UserElsewhere if matches!(target.is, Is::Extent { wide: true } | Is::Setting { window: true, .. }) => user(false, &row, target),
        Asker::UserInBrowser if row.yes_here && row.users.browser => Ok(Verdict::Ask),
        Asker::UserInBrowser => user(row.users.browser, &row, target),
        Asker::UserElsewhere => user(row.users.elsewhere, &row, target),
        Asker::Agent(rights) => agent(rights, &row, target),
        Asker::Script(policy) => script(policy, &row, target),
        Asker::Plugin(capabilities) => plugin(capabilities, &row, target),
        Asker::Sandboxed => Err(users_only("Nothing in a sandbox may ask Deckhand for this.")),
        Asker::Content => Err(users_only("The program of a tab can't send commands.")),
        Asker::Nobody => Err(users_only("Deckhand doesn't know this caller any more.")),
    };
    outcome.unwrap_or_else(Verdict::Refuse)
}

/// Whether this place of the user may say yes to a question about `command`: only one that could have sent
/// it. So a browser can't agree to what is for this machine's window.
pub fn may_answer(user: Asker<'_>, command: CommandName, target: &Target) -> bool {
    matches!(user, Asker::UserHere | Asker::UserInBrowser | Asker::UserElsewhere) && decide(user, command, target) == Verdict::Allow
}

type Outcome = Result<Verdict, Refusal>;

fn users_only(message: &str) -> Refusal {
    Refusal::new(ErrorCode::UserOnly, message)
}

fn user(here: bool, row: &Row, target: &Target) -> Outcome {
    // Another machine only takes it if it is one of those a user may send from elsewhere.
    if here && (target.at < Reach::PairedMachines || row.users.elsewhere) {
        return Ok(Verdict::Allow);
    }
    Err(users_only("This can only be done in Deckhand's own window, on the machine it is about."))
}

/// The rules that no setting loosens, for everybody but the user.
fn whoever(row: &Row, target: &Target) -> Result<(), Refusal> {
    if row.local_only() && target.at == Reach::PairedMachines {
        return Err(users_only("On another machine only the user can do this."));
    }
    match target.is {
        Is::Setting { guarded: true, .. } | Is::Setting { window: true, .. } => Err(users_only("Only the user changes this setting.")),
        Is::Agent { other_account: true, .. } => Err(Refusal::new(ErrorCode::NotFound, "There is no such agent.")),
        Is::Agent { muted: true, .. } if row.act == Some(Act::MessageAgent) => Err(Refusal::new(ErrorCode::Muted, "The user muted this agent.")),
        Is::Agent { taken_over: true, .. } | Is::Thing { taken_over: true, .. } if row.act == Some(Act::CloseTab) => {
            Err(Refusal::new(ErrorCode::TakenOver, "The user has typed there, so only they close it."))
        }
        _ => Ok(()),
    }
}

/// The rules that no setting loosens, for agents.
fn whatever_is_set(rights: &AgentRights, row: &Row, target: &Target) -> Result<(), Refusal> {
    if rights.role == AgentRole::Job {
        if matches!(row.about, About::Job | About::JobText) {
            return Err(users_only("A job can't create, change, start or stop jobs."));
        }
        if row.act == Some(Act::Delete) && !target.harmless {
            return Err(users_only("A job never deletes anything: nobody is there to agree."));
        }
        if row.asks == Asks::Always {
            return Err(users_only("This always needs the user's yes, and nobody watches a job."));
        }
    }
    let fits = match (row.effect, target.is) {
        (Effect::None, _) => true,
        // A listed app is the project's own, and the harness still asks as it does.
        (Effect::Programs, Is::App { listed: true }) => rights.shell && rights.confinement <= Confinement::Sandboxed,
        (Effect::Programs, _) => rights.shell && rights.confinement == Confinement::None,
        (Effect::Files, _) => rights.confinement == Confinement::None || (rights.confinement == Confinement::Sandboxed && target.at == Reach::OwnSession),
    };
    if !fits {
        return Err(users_only("This agent is confined, and this would get past that."));
    }
    if target.is == (Is::NewAgent { beside: true }) && !rights.opens_tabs {
        return Err(users_only("An agent that another one opened can't open more tabs."));
    }
    Ok(())
}

/// Everything that stands in the way and that a setting can change. All of it, so that a refusal names every
/// setting it takes. A preset comes first: it sets the others anew.
#[derive(Default)]
struct InTheWay(Vec<(Liftable, SettingRef)>);

impl InTheWay {
    fn refusal(self, message: &str, capability: Option<Capability>) -> Option<Refusal> {
        let mut settings = self.0.into_iter();
        let (code, setting) = settings.next()?;
        Some(Refusal::liftable(code, message, Lift { setting, also: settings.map(|(_, setting)| setting).collect(), capability }))
    }
}

fn agent(rights: &AgentRights, row: &Row, target: &Target) -> Outcome {
    let Agents::May { capability, control, started } = row.agents else {
        let itself = row.agents == Agents::Itself && target.at < Reach::PairedMachines;
        return if itself { Ok(Verdict::Allow) } else { Err(users_only("No agent can do this.")) };
    };
    whoever(row, target)?;
    whatever_is_set(rights, row, target)?;

    // Nobody is there to say yes to a job, so for one a question is a refusal.
    let role = rights.role;
    let needed = if role == AgentRole::Job { Decision::Allow } else { Decision::Ask };
    let granted = target.is == (Is::LibraryItem { granted: true }) && rights.level != Level::Strict;
    let mut questions = 0;
    let mut way = InTheWay::default();
    let mut weigh = |decision: Decision, setting: SettingRef| match decision {
        Decision::Allow => {}
        Decision::Ask => {
            questions += 1;
            if role == AgentRole::Job && !granted {
                way.0.push((Liftable::Unattended, setting));
            }
        }
        Decision::Deny => way.0.push((Liftable::NotPermitted, setting)),
    };

    let lasting = (row.asks == Asks::UnlessFree || target.is == (Is::JobText { beyond_author: true })) && rights.level != Level::Free;
    let to_atlas = matches!(target.is, Is::Agent { atlas: true, .. }) && row.act == Some(Act::MessageAgent) && rights.level == Level::Strict;
    if lasting {
        weigh(Decision::Ask, SettingRef::Level(LevelSetting { needed: Level::Free }));
    }
    if to_atlas {
        weigh(Decision::Deny, SettingRef::Level(LevelSetting { needed: Level::Balanced }));
    }
    // Another preset sets the rest anew: what else it takes is what is still in the way then.
    let preset = match role {
        _ if to_atlas => Some(Level::Balanced),
        AgentRole::Job if lasting && !granted => Some(Level::Free),
        _ => None,
    };
    let given_less = rights.given_less;
    let then = preset.and_then(|level| Policy::preset(level).rights(role, rights.confinement, rights.shell));
    let rights = then.as_ref().unwrap_or(rights);
    weigh(rights.capability(capability), SettingRef::Capability(CapabilitySetting { role, capability, needed }));
    if let Some(act) = act_of(row, target) {
        weigh(rights.act(act), SettingRef::Act(ActSetting { role, act, needed }));
    }
    let mut takes = if target.is.started() { started } else { control };
    // What isn't in its own session is the user's. (Agents and notes are there to be shared.)
    if matches!(target.is, Is::Thing { .. } | Is::App { .. }) && target.at > Reach::OwnSession {
        takes = takes.max(Control::Workspace);
    }
    if takes > rights.control {
        weigh(Decision::Deny, SettingRef::Control(ControlSetting { role, needed: takes }));
    }
    let at = match row.about {
        // Nothing near is out of reach. On another machine it is that machine's.
        About::Itself | About::LibraryItem => {
            if target.at == Reach::PairedMachines {
                target.at
            } else {
                Reach::OwnSession
            }
        }
        About::Deckhand | About::Setting | About::Extent => target.at.max(Reach::AllLocal),
        About::Thing | About::Shared | About::Agent | About::NewAgent | About::Job | About::JobText | About::App => target.at,
    };
    if at > rights.reach {
        way.0.push((Liftable::OutOfReach, SettingRef::Reach(ReachSetting { role, needed: at })));
    }
    if let Some(command) = target.off {
        way.0.insert(0, (Liftable::SwitchedOff, SettingRef::Switch(SwitchSetting { command })));
    }

    if given_less && way.0.iter().any(|(code, _)| *code != Liftable::SwitchedOff) {
        return Err(Refusal::new(ErrorCode::GivenLess, "The agent that started this one gave it fewer rights."));
    }
    let message = match way.0.first() {
        Some((Liftable::SwitchedOff, _)) => "The user switched this off.",
        Some((Liftable::OutOfReach, _)) => "This is farther than the agent may reach.",
        Some((Liftable::Unattended, _)) => "This needs the user's yes, and nobody watches a job.",
        Some((Liftable::NotPermitted, SettingRef::Capability(_))) => "Agents may not do this kind of work here.",
        Some((Liftable::NotPermitted, SettingRef::Control(_))) => "This is beyond what the agent may handle.",
        Some((Liftable::NotPermitted, SettingRef::Level(_))) => "On Strict, agents can't write to Atlas.",
        Some((Liftable::NotPermitted, _)) => "Agents may not make this kind of change here.",
        None => "",
    };
    if let Some(refusal) = way.refusal(message, Some(capability)) {
        return Err(refusal);
    }
    Ok(match questions {
        _ if row.asks == Asks::Always => Verdict::Ask,
        0 => Verdict::Allow,
        _ if granted => Verdict::Granted,
        _ => Verdict::Ask,
    })
}

/// The kind of act that somebody can be asked about here. To write to an agent that the caller started, or
/// to end it, isn't any.
fn act_of(row: &Row, target: &Target) -> Option<Act> {
    // Whether a tab is idle or a file is in the agent's own project makes a difference to these. To restart an
    // agent or to change a setting is never without effect.
    let can_be_harmless = matches!(row.act, Some(Act::CloseTab | Act::Delete | Act::WriteFiles | Act::WriteLibrary | Act::OpenLink));
    let own_agent = matches!((target.is, row.act), (Is::Agent { started: true, .. }, Some(Act::CloseTab | Act::MessageAgent)));
    row.act.filter(|_| !own_agent && !(target.harmless && can_be_harmless))
}

fn script(policy: &ScriptPolicy, row: &Row, target: &Target) -> Outcome {
    if !row.scripts || target.at == Reach::PairedMachines {
        return Err(users_only("A script can't do this."));
    }
    whoever(row, target)?;
    let mut way = InTheWay::default();
    if let Some(command) = target.off {
        way.0.push((Liftable::SwitchedOff, SettingRef::Switch(SwitchSetting { command })));
    }
    let act = act_of(row, target).map(|act| (act, policy.act(act)));
    if let Some((act, Decision::Deny)) = act {
        way.0.push((Liftable::NotPermitted, SettingRef::Script(ScriptSetting { act, needed: Decision::Ask })));
    }
    let message = if target.off.is_some() { "The user switched this off." } else { "Scripts may not make this kind of change here." };
    if let Some(refusal) = way.refusal(message, None) {
        return Err(refusal);
    }
    let asks = row.asks == Asks::Always || matches!(act, Some((_, Decision::Ask)));
    Ok(if asks { Verdict::Ask } else { Verdict::Allow })
}

fn plugin(capabilities: &[PluginCapability], row: &Row, target: &Target) -> Outcome {
    let may = match row.plugins {
        Plugins::Never => false,
        Plugins::Itself => true,
        Plugins::With(capability) => capabilities.contains(&capability),
    };
    if !may {
        return Err(users_only("This plugin wasn't approved for that."));
    }
    if target.at == Reach::PairedMachines {
        return Err(users_only("A plugin acts only on the machine it runs on."));
    }
    whoever(row, target)?;
    if let Some(command) = target.off {
        let lift = Lift { setting: SettingRef::Switch(SwitchSetting { command }), also: vec![], capability: None };
        return Err(Refusal::liftable(Liftable::SwitchedOff, "The user switched this off.", lift));
    }
    Ok(if act_of(row, target).is_some() { Verdict::Ask } else { Verdict::Allow })
}

impl Is {
    /// Agents, scripts and plugins change how things look, and nothing else. What reaches the user when they
    /// aren't looking is set at this machine's window. A new setting counts as guarded.
    pub const fn setting(name: SettingName) -> Self {
        use SettingName::*;
        Self::Setting { guarded: !matches!(name, Theme | Appearance | TextSize | TerminalTextSize | ReduceMotion | DimPanes), window: matches!(name, AtlasNotifications | Notifications) }
    }
}
