//! Every kind of command, from agents of every role and from scripts, with everything that the user can set for them. What is
//! right are the rows below. They were written by hand from the plan (§3.13, and where a row says so, another section), and each
//! says one sentence of it. **Which area a command is in** is said here, too (`AREAS`). What else it is they take from the table of
//! authority: that is held to v1's by `since_v1`, and to the plan by the table's own tests.

use deckhand_protocol::{
    authority::{About, Agents, Asks, Effect, Is, Plugins, Row, row},
    error::ErrorCode::{self, *},
    policy::{Act, Bounds, Capability, Control, Decision, Level, PolicyChange, PolicyScript, Reach, SettingRef},
};

use super::*;

/// The area of each command, by hand: of a family, or of the one that is named. The longest that fits counts. `None`: what no agent
/// may but about itself.
const AREAS: &[(Option<Capability>, &str, &str)] = {
    use Capability::*;
    &[
        (Some(AppTabs), "app.", "§3.13: `new_app_tab`, `app_call`, `app_input`, `app_screenshot`, `app_events`"),
        (
            Some(Workspace),
            "state. session. tab. pane. shell. terminal. agent.restart file.show",
            "§3.13: `read_state`, open, focus, split and close tabs and panes, shells, `send_text`, `restart_session`, `desk_show`",
        ),
        (Some(Browser), "browser. comment.", "§3.13: `browser_open`, `browser_read`, `browser_act`, `browser_comments`"),
        (Some(Agents), "agent. wait", "§3.13: `peer` messaging, `pi_tab_*`, `pi_prompt`"),
        (Some(Files), "file. file_tree. doc.", "§3.13: Files"),
        (Some(Git), "changes. worktree.", "§3.13: Git"),
        (Some(Memory), "memory.", "§3.13: Memory. Whose notes an agent sees goes by its role, too (§3.16 C): that is for W3-D's own tests"),
        (Some(Library), "library. skill. agent.profile.", "§3.13: Library"),
        (Some(Jobs), "job.", "§3.13: Jobs"),
        (Some(Services), "service.", "§3.13: Services"),
        // The plan doesn't say. By what they are nearest to.
        (Some(Workspace), "project. view. conversation. atlas. notice. setting. setup. quit worktree.session", "what the user sees of their work, and how"),
        (Some(Workspace), "plugin.action plugin.bar_ plugin.style_", "what plugins show there"),
        (Some(Agents), "conversation.rename usage.", "an agent's name, and what its account has left"),
        (Some(Files), "dock.", "a project's files, and what is made from them"),
        (Some(Library), "plugin. ledger. proposal.", "what is installed, what was changed in it, and what agents want to change"),
        (None, "help request. confirm. ask. ask_user panel. action_item.", "what somebody sent themselves, and the answers"),
        (None, "policy. standing_approval. grant. token. update. holder. web. machine. workspace. folder.", "§3.13, §3.7: only the user's"),
        (None, "ui.look.set", "§3.10: only the user in the local window selects a look"),
    ]
};
fn area_of(command: CommandName) -> Option<Capability> {
    let fits = |(area, names, _): &'static (Option<Capability>, &str, &str)| names.split(' ').filter(move |it| command.as_str().starts_with(it)).map(move |it| (it.len(), *area));
    AREAS.iter().flat_map(fits).max_by_key(|(long, _)| *long).unwrap_or_else(|| panic!("which area is {command} in? Say it in `AREAS`")).1
}

// ---- what the user chose, and what is asked for
/// Who asks. (The user's own places, and plugins, have no settings: `since_v1` has all there is of them.)
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Sender {
    Agent(AgentRole),
    Script,
}
/// What the user chose for the area of the command, or for its kind of change. `Alone`: this is allowed, and all others are
/// denied. So a rule that looks at the wrong one is seen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Chosen {
    Denied,
    Asks,
    Alone,
    Allowed,
}
/// Where they chose it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Chose {
    Everywhere,
    /// In the agent's project, and next to nothing is allowed everywhere else.
    InTheProject,
    /// Everywhere, and what they chose for the project can't be read.
    NobodyCanRead,
}
/// Who started the agent, and what they gave it less than they could have.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum From {
    User,
    /// Another agent of its role, in a tab of its own.
    Agent,
    LessLevel,
    LessControl,
    LessReach,
    LessArea,
    AskingArea,
    LessAct,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Settings {
    sender: Sender,
    level: Level,
    area: Chosen,
    act: Chosen,
    control: Control,
    reach: Reach,
    chose: Chose,
    confinement: Confinement,
    shell: bool,
    from: From,
}
#[derive(Debug, Clone, Copy)]
struct Case {
    of: Settings,
    command: CommandName,
    is: Is,
    at: Reach,
    harmless: bool,
    off: bool,
    lost: bool,
}

const CHOSEN: [Chosen; 4] = [Chosen::Allowed, Chosen::Asks, Chosen::Denied, Chosen::Alone];
const CHOSE: [Chose; 3] = [Chose::Everywhere, Chose::InTheProject, Chose::NobodyCanRead];
const FROM: [From; 8] = [From::User, From::Agent, From::LessLevel, From::LessControl, From::LessReach, From::LessArea, From::AskingArea, From::LessAct];

impl Settings {
    /// As much as anybody can have.
    fn open(sender: Sender) -> Self {
        Self {
            sender,
            level: Level::Free,
            area: Chosen::Allowed,
            act: Chosen::Allowed,
            control: Control::Deckhand,
            reach: Reach::PairedMachines,
            chose: Chose::Everywhere,
            confinement: Confinement::None,
            shell: true,
            from: From::User,
        }
    }
    /// Without what makes no difference for this one: settings about agents for a script, and nobody starts another Atlas.
    fn plain(self) -> Self {
        match self.sender {
            Sender::Script => Self { level: self.level, act: self.act, ..Self::open(Sender::Script) },
            Sender::Agent(AgentRole::Atlas) => Self { from: From::User, ..self },
            Sender::Agent(_) => self,
        }
    }
}

// ---- what the sentences of the plan speak of
impl Case {
    fn row(&self) -> Row {
        row(self.command)
    }
    /// For an agent, if it asks about something other than itself.
    fn its_area(&self) -> Option<Capability> {
        matches!(self.row().agents, Agents::May { .. }).then(|| area_of(self.command)).flatten()
    }
    fn is_script(&self) -> bool {
        self.of.sender == Sender::Script
    }
    /// "Nobody watches a job."
    fn is_job(&self) -> bool {
        self.of.sender == Sender::Agent(AgentRole::Job)
    }
    fn is_far(&self) -> bool {
        self.at == Reach::PairedMachines
    }
    fn is_confined(&self) -> bool {
        self.of.confinement != Confinement::None
    }
    fn only_reads(&self) -> bool {
        self.of.confinement > Confinement::Sandboxed
    }
    fn started(&self) -> bool {
        matches!(self.is, Is::Thing { started: true, .. } | Is::Agent { started: true, .. } | Is::NewAgent { started: true, .. })
    }
    fn is_atlas(&self) -> bool {
        matches!(self.is, Is::Agent { atlas: true, .. })
    }
    /// "This agent may edit this skill without asking": no script has one.
    fn has_grant(&self) -> bool {
        !self.is_script() && self.is == (Is::LibraryItem { granted: true })
    }
    /// Whether it changes something that is still there when the agent is gone.
    fn lasts(&self) -> bool {
        let of_its_kind = match self.row().act {
            None | Some(Act::CloseTab | Act::MessageAgent | Act::RestartAgent | Act::OpenLink | Act::Quit) => false,
            Some(Act::Delete | Act::WriteFiles | Act::WriteLibrary | Act::WriteNote | Act::CurateNotes | Act::WriteSkill | Act::Customise | Act::ChangeSettings) => true,
        };
        of_its_kind || matches!(self.row().effect, Effect::Lasts | Effect::Files)
    }
    /// The kind of change, if it is one here. By the sentences of `Act`: closing is one where something still runs or isn't saved,
    /// files are where they are outside the agent's project, a message is one to an agent that it didn't start, also as the
    /// prompt of one that goes on. What only shows
    /// what it would do changes nothing.
    fn act(&self) -> Option<Act> {
        let own_agent = matches!(self.row().about, About::Agent | About::NewAgent) && self.started();
        self.row().act.filter(|act| match act {
            Act::CloseTab => !self.harmless && !own_agent,
            // (one that goes on without a prompt is told nothing)
            Act::MessageAgent => !own_agent && !(self.row().about == About::NewAgent && self.harmless),
            Act::WriteFiles | Act::OpenLink => !self.harmless,
            // (to switch a job off starts none, and is a change all the same)
            Act::WriteLibrary => !self.harmless || self.row().effect == Effect::MayStartPrograms,
            Act::RestartAgent | Act::ChangeSettings | Act::Quit | Act::Delete | Act::WriteNote | Act::CurateNotes | Act::WriteSkill | Act::Customise => true,
        })
    }
    /// "Reach: how far from its own session an agent may go." The library and Atlas are near for every agent, and Deckhand as a
    /// whole is all of this machine.
    fn distance(&self) -> Reach {
        match self.row().about {
            About::LibraryItem | About::Itself if !self.is_far() => Reach::OwnSession,
            About::Agent if self.is_atlas() && !self.is_far() => Reach::OwnSession,
            About::Deckhand | About::Setting | About::HarnessSetting | About::Extent => self.at.max(Reach::AllLocal),
            _ => self.at,
        }
    }
    /// "Control: what it may handle there: its own work, the whole workspace, or Deckhand itself."
    fn takes(&self) -> Control {
        let Agents::May { control, started, .. } = self.row().agents else { return Control::OwnWork };
        let least = if self.started() { started } else { control };
        let of_the_place = match (self.row().about, self.its_area()) {
            // What isn't in its own session is the user's.
            (About::Thing | About::App, _) if self.at > Reach::OwnSession => Control::Workspace,
            // (that Atlas alone gets there is W3-D's to say: §3.16 C goes by role)
            (About::Shared, Some(Capability::Memory)) if self.row().act.is_none() && self.at > Reach::LinkedProjects => Control::Deckhand,
            (About::Shared | About::NewNote, Some(Capability::Memory)) if self.row().act.is_some() && self.at > Reach::SameProject => Control::Deckhand,
            // What else projects share is the user's outside its own.
            (About::Shared, Some(Capability::Git | Capability::Library)) if self.at > Reach::SameProject => Control::Workspace,
            _ => Control::OwnWork,
        };
        least.max(of_the_place)
    }
    /// "What can't be read never allows more": then everybody asks before everything, in their own session, about their own work.
    fn is_unread(&self) -> bool {
        self.of.chose == Chose::NobodyCanRead
    }
    fn level(&self) -> Level {
        if self.is_unread() || self.of.from == From::LessLevel { Level::Strict } else { self.of.level }
    }
    fn area(&self) -> Decision {
        let given = match self.of.from {
            From::LessArea => Decision::Deny,
            From::AskingArea => Decision::Ask,
            _ => Decision::Allow,
        };
        self.is(self.of.area).min(given)
    }
    fn of_act(&self) -> Decision {
        // ("Pin, move or forget notes": to save one with a pin is that, too)
        let is_two = self.is == Is::NewNote { pinned: true };
        match self.act() {
            None => Decision::Allow,
            Some(_) if is_two && self.of.act == Chosen::Alone && !self.is_unread() => Decision::Deny,
            Some(_) if self.of.from == From::LessAct => Decision::Deny,
            Some(_) => self.is(self.of.act),
        }
    }
    fn is(&self, chosen: Chosen) -> Decision {
        let it = match chosen {
            Chosen::Denied => Decision::Deny,
            Chosen::Asks => Decision::Ask,
            Chosen::Alone | Chosen::Allowed => Decision::Allow,
        };
        if self.is_unread() { it.min(Decision::Ask) } else { it }
    }
    fn control(&self) -> Control {
        if self.is_unread() || self.of.from == From::LessControl { Control::OwnWork } else { self.of.control }
    }
    fn reach(&self) -> Reach {
        if self.is_unread() || self.of.from == From::LessReach { Reach::OwnSession } else { self.of.reach }
    }
    /// D19, and §3.16 B for a note that is there at every start: "asks the user, except on Free".
    fn asks_below_free(&self) -> bool {
        (self.row().asks == Asks::UnlessFree || matches!(self.is, Is::JobText { beyond_author: true } | Is::NewNote { pinned: true })) && self.level() < Level::Free
    }
    /// What the user is asked about each time, whatever they chose.
    fn always_asks(&self) -> bool {
        match self.is {
            Is::HarnessSetting { weakens: true, .. } => true,
            // (v1: `pi_reload_all` asked each time for Atlas and jobs, and `claude_restart_changed` for scripts)
            Is::Reload { several: true, .. } => !self.is_script(),
            Is::Restart { several: true, .. } => self.is_script(),
            _ => false,
        }
    }
    /// "A caller may end what it asked for", and be told what there is: that goes with what it asked another machine, too.
    fn is_about_its_own_requests(&self) -> bool {
        matches!(self.command, CommandName::Help | CommandName::ConfirmCancel | CommandName::RequestCancel | CommandName::RequestOutcome)
    }
    /// "A grant only answers an `Ask`", and "`Deny` and `Strict` always win".
    fn is_granted(&self) -> bool {
        self.has_grant() && self.level() > Level::Strict
    }
    fn asks(&self) -> bool {
        self.area() == Decision::Ask || self.of_act() == Decision::Ask || self.asks_below_free()
    }
    /// Whether it wouldn't do however much the user allowed, for whoever started the agent gave it less.
    fn was_given_less(&self) -> bool {
        let open = Settings { from: self.of.from, ..Settings::open(self.of.sender) };
        !self.is_script() && self.takes_these().any(|(.., is_so)| is_so(&Self { of: open, off: false, ..*self }))
    }
    /// "It takes no setting to say what one does oneself" (§3.14 A), but to get to another machine for it.
    fn takes_these(&self) -> impl Iterator<Item = &'static Rule> {
        let is_its_own = self.is_its_own();
        TAKES.iter().filter(move |(_, said, _)| !is_its_own || said.starts_with("reach:"))
    }
    fn is_its_own(&self) -> bool {
        !self.is_script() && self.row().agents == Agents::Itself
    }
}

type Rule = (ErrorCode, &'static str, fn(&Case) -> bool);
type Asking = (&'static str, fn(&Case) -> bool);
/// What no setting lifts. It is refused with one of those that are so, and no setting is named.
const NEVER: &[Rule] = &[
    (UserOnly, "1: no preset or setting can ever delegate the trust root to an agent. (Nor what is the user's own: §3.7)", |it| !it.is_script() && it.row().agents == Agents::Never),
    (UserOnly, "(v1: `script` in its table) a script has the commands for scripts", |it| it.is_script() && !it.row().scripts),
    (UserOnly, "a script belongs to this machine", |it| it.is_script() && it.is_far()),
    (UserOnly, "(v1: `restart_session` was the user's and Atlas') a script restarts no certain agent", |it| it.is_script() && matches!(it.is, Is::Restart { several: false, .. })),
    (UserOnly, "§3.14 A: an agent reports to its own machine", |it| it.is_its_own() && it.is_far() && !it.is_about_its_own_requests()),
    (UserOnly, "§3.11: another machine's services are the user's", |it| it.is_far() && it.its_area() == Some(Capability::Services)),
    (UserOnly, "§3.16 C, §3.14: what is remembered, and what every agent is told, is changed by this machine's own agents", |it| {
        it.is_far() && matches!(it.row().act, Some(Act::WriteNote | Act::CurateNotes | Act::Customise))
    }),
    (UserOnly, "§3.16 C: nobody reads a timeline from another machine, its user neither", |it| it.is_far() && it.command == CommandName::MemoryTimeline),
    (UserOnly, "§3.16 G: `memory forget-block` (the user and Atlas)", |it| {
        it.command == CommandName::MemoryForgetBlock && matches!(it.of.sender, Sender::Agent(AgentRole::TabAgent | AgentRole::Job))
    }),
    (UserOnly, "§3.13: who looks after Deckhand itself does so on their own machine", |it| it.is_far() && matches!(it.row().agents, Agents::May { control: Control::Deckhand, .. })),
    (UserOnly, "§3.7: what reaches the user when they don't look, and what counts everywhere, only they set", |it| {
        matches!(it.is, Is::Setting { guarded: true, .. } | Is::Setting { window: true, .. } | Is::HarnessSetting { guarded: true, .. })
    }),
    (NotFound, "agents of the same harness on different accounts don't see each other", |it| {
        let other =
            matches!(it.is, Is::Agent { other_account: true, .. } | Is::NewAgent { other_account: true, .. } | Is::Reload { other_account: true, .. } | Is::Restart { other_account: true, .. });
        !it.is_script() && other
    }),
    (Muted, "a muted tab is left alone, by other agents", |it| !it.is_script() && matches!(it.is, Is::Agent { muted: true, .. }) && it.row().act == Some(Act::MessageAgent)),
    (TakenOver, "once the user has typed in such a tab, only the user closes it", |it| {
        // (what reads a document again closes nothing)
        matches!(it.is, Is::Thing { taken_over: true, .. } | Is::Agent { taken_over: true, .. }) && it.row().act == Some(Act::CloseTab) && it.command != CommandName::DocReload
    }),
    (UserOnly, "a job still can't create jobs. (Nor change, start or stop one, as in v1)", |it| it.is_job() && matches!(it.row().about, About::Job | About::JobText)),
    (UserOnly, "§3.8: what one shows, and a rule one proposes, is on one's own machine", |it| it.row().as_in_do && it.is_far()),
    (UserOnly, "(v1: mod_caller.odin) `deckhand do` had these, and a job's agent never had that", |it| it.row().as_in_do && it.is_job()),
    (UserOnly, "(v1: jobs_control.odin) a job never deletes", |it| it.is_job() && it.row().act == Some(Act::Delete)),
    (UserOnly, "nobody watches a job, and this takes a yes each time", |it| it.is_job() && it.always_asks()),
    (UserOnly, "nobody watches a job, and something would be lost", |it| it.is_job() && it.lost),
    (UserOnly, "a read-only agent changes nothing that lasts", |it| it.only_reads() && it.lasts()),
    (UserOnly, "a confined agent writes no file outside its own session", |it| it.is_confined() && it.row().effect == Effect::Files && it.distance() > Reach::OwnSession),
    (UserOnly, "opening a program needs an unconfined shell; but for an app that the project lists, for which a sandbox is enough", |it| {
        let starts = it.row().effect == Effect::Programs || it.row().effect == Effect::MayStartPrograms && !it.harmless;
        let listed = it.is == (Is::App { listed: true }) && it.of.confinement == Confinement::Sandboxed;
        starts && (!it.of.shell || it.is_confined() && !listed)
    }),
    (UserOnly, "(v1: mcp.odin had `app_restart` for whoever has no shell) §3.14 C bars only an app that isn't open yet; but nothing leads out of a sandbox but what the project lists", |it| {
        let listed = it.is == (Is::App { listed: true }) && it.of.confinement == Confinement::Sandboxed;
        it.command == CommandName::AppRestart && it.is_confined() && !listed
    }),
    (UserOnly, "a tab that an agent opened can't open more", |it| it.of.from != From::User && matches!(it.is, Is::NewAgent { beside: true, .. })),
    (GivenLess, "if the agent that started this one gave it less, the refusal says that and names no setting", Case::was_given_less),
];
/// What a setting lifts. It is refused with one of those that are so, and all that it takes is named.
const TAKES: &[Rule] = &[
    (SwitchedOff, "§3.3: a switch that is off", |it| it.off),
    (NotPermitted, "on `Strict`, no agent can message Atlas", |it| !it.is_script() && it.is_atlas() && it.row().act == Some(Act::MessageAgent) && it.level() == Level::Strict),
    (NotPermitted, "§3.16 G: on `Strict` nobody but the user sums up a timeline", |it| !it.is_script() && it.command == CommandName::MemoryNap && it.level() == Level::Strict),
    (NotPermitted, "areas: `Deny`", |it| !it.is_script() && it.area() == Decision::Deny),
    (NotPermitted, "changes: `Deny`", |it| it.of_act() == Decision::Deny),
    (NotPermitted, "control: what it may handle there", |it| !it.is_script() && it.takes() > it.control()),
    (OutOfReach, "reach: how far from its own session an agent may go", |it| !it.is_script() && it.distance() > it.reach()),
    (Unattended, "`Ask`, and nobody watches a job", |it| it.is_job() && it.asks() && !it.is_granted()),
];
/// What the user is asked about first.
const ASKS: &[Asking] = &[
    ("`Ask`, or D19. A saved grant answers it", |it| it.asks() && !it.is_granted()),
    ("a harness asks less from then on, or it is about several agents", Case::always_asks),
    ("something would be lost, whoever asks", |it| it.lost),
];

/// How it has to end.
#[derive(Debug, PartialEq)]
enum Right {
    /// With one of these. `lifts`: a setting helps.
    Refused {
        with: BTreeSet<ErrorCode>,
        lifts: bool,
    },
    Asked,
    Done {
        granted: bool,
    },
}
impl Case {
    fn right(&self) -> Right {
        let is_its_own = self.is_its_own();
        let about_itself = |said: &str| said.starts_with("§3.14 A") || said.ends_with("something would be lost") || said.starts_with("if the agent that started");
        let never = NEVER.iter().filter(|(_, said, _)| !is_its_own || about_itself(said));
        let [never, takes] =
            [never.collect::<Vec<_>>(), self.takes_these().collect()].map(|rules| rules.into_iter().filter(|(.., is_so)| is_so(self)).map(|(code, ..)| *code).collect::<BTreeSet<_>>());
        match (never.is_empty(), takes.is_empty()) {
            (false, _) => Right::Refused { with: never, lifts: false },
            (true, false) => Right::Refused { with: takes, lifts: true },
            (true, true) if ASKS.iter().any(|(_, is_so)| is_so(self)) && (!is_its_own || self.lost) => Right::Asked,
            _ => Right::Done { granted: !is_its_own && self.asks() && self.is_granted() },
        }
    }
}

// ---- how it comes into the store
impl Settings {
    /// What the user chose, by the place, as the store has it.
    fn store(&self, area: Option<Capability>, act: Option<Act>) -> Vec<Change> {
        let decision = |own: bool, chosen| match (own, chosen) {
            (true, Chosen::Denied) | (false, Chosen::Alone) => Decision::Deny,
            (true, Chosen::Asks) => Decision::Ask,
            _ => Decision::Allow,
        };
        let all = Bounds {
            level: self.level,
            control: self.control,
            reach: self.reach,
            capabilities: Capability::ALL.iter().map(|it| (*it, decision(area == Some(*it), self.area))).collect(),
            acts: Act::ALL.iter().map(|it| (*it, decision(act == Some(*it), self.act))).collect(),
            ..Bounds::none()
        };
        let next_to_nothing = Bounds { level: Level::Strict, reach: Reach::OwnSession, ..Bounds::none() };
        // (scripts are in no project)
        let with_scripts = |change: Change| {
            let mut row: Vec<PolicyChange> = serde_json::from_str(change.row.as_ref().expect("a row")).unwrap();
            row.extend(all.acts.iter().map(|(act, decision)| PolicyChange::Script(PolicyScript { act: *act, decision: *decision })));
            Change { row: Some(serde_json::json!(row).to_string()), ..change }
        };
        // (what they chose for another project makes no difference)
        let other = chosen(Some(project(2)), &next_to_nothing);
        match self.chose {
            Chose::Everywhere => vec![with_scripts(chosen(None, &all)), other],
            Chose::InTheProject => vec![with_scripts(chosen(None, &next_to_nothing)), chosen(Some(project(1)), &all), other],
            Chose::NobodyCanRead => vec![with_scripts(chosen(None, &all)), Change { row: Some("7".into()), ..chosen(Some(project(1)), &all) }, other],
        }
    }
    /// Lets the sender in, whoever started them.
    fn comes(&self, room: &mut Room, area: Option<Capability>, act: Option<Act>) -> Who {
        let Sender::Agent(role) = self.sender else { return room.comes(Caller::Script {}, Gets::Nothing) };
        let from_user = Origin::new(StartedBy::User { role, asked: None }, Some(project(1)), self.confinement, self.shell);
        if self.from == From::User {
            room.desk.does(|cx| begins(cx, agent(1), from_user).unwrap());
            return room.agent(1, role);
        }
        let mut less = Bounds::none();
        match self.from {
            From::User | From::Agent => {}
            From::LessLevel => less.level = Level::Strict,
            From::LessControl => less.control = Control::OwnWork,
            From::LessReach => less.reach = Reach::OwnSession,
            From::LessArea => drop(area.map(|it| less.capabilities.insert(it, Decision::Deny))),
            From::AskingArea => drop(area.map(|it| less.capabilities.insert(it, Decision::Ask))),
            From::LessAct => drop(act.map(|it| less.acts.insert(it, Decision::Deny))),
        }
        // (its starter is as confined as it is itself, or less)
        let by = StartedBy::Agent { agent: agent(1), place: Reach::OwnSession, beside: true, for_job: false, asked: Some(Box::new(less)) };
        room.desk.does(|cx| {
            begins(cx, agent(1), Origin { confinement: Confinement::None, shell: true, ..from_user }).unwrap();
            begins(cx, agent(2), Origin::new(by, Some(project(1)), self.confinement, self.shell)).unwrap();
        });
        room.agent(2, role)
    }
}

// ---- the cases
/// Every set of facts there is for a kind, each with how many of them are true.
fn facts(about: About) -> Vec<(usize, Is)> {
    let bits = |n: u32, make: fn([bool; 5]) -> Is| (0..1 << n).map(|it: u32| (it.count_ones() as usize, make([0, 1, 2, 3, 4].map(|at| it >> at & 1 > 0)))).collect();
    match about {
        About::Itself => vec![(0, Is::Itself)],
        About::Deckhand => vec![(0, Is::Deckhand)],
        About::Shared => vec![(0, Is::Shared)],
        About::Job => vec![(0, Is::Job)],
        About::Thing => bits(2, |[started, taken_over, ..]| Is::Thing { started, taken_over }),
        About::Agent => bits(5, |[started, taken_over, muted, other_account, atlas]| Is::Agent { started, taken_over, muted, other_account, atlas }),
        About::NewNote => bits(1, |[pinned, ..]| Is::NewNote { pinned }),
        About::LibraryItem => bits(1, |[granted, ..]| Is::LibraryItem { granted }),
        About::NewAgent => bits(3, |[beside, started, other_account, ..]| Is::NewAgent { beside, started, other_account }),
        About::Reload => bits(2, |[several, other_account, ..]| Is::Reload { several, other_account }),
        About::Restart => bits(2, |[several, other_account, ..]| Is::Restart { several, other_account }),
        About::JobText => bits(1, |[beyond_author, ..]| Is::JobText { beyond_author }),
        About::App => bits(1, |[listed, ..]| Is::App { listed }),
        About::Setting => bits(2, |[guarded, window, ..]| Is::Setting { guarded, window }),
        About::HarnessSetting => bits(2, |[guarded, weakens, ..]| Is::HarnessSetting { guarded, weakens }),
        About::Extent => bits(1, |[wide, ..]| Is::Extent { wide }),
    }
}
/// One command for each way a row can be in each area, but for what it says of users and plugins.
fn kinds() -> Vec<CommandName> {
    let mut seen = BTreeSet::new();
    let users = row(CommandName::StateGet).users;
    let of_others = |row: Row| Row { users, plugins: Plugins::Never, ..row };
    CommandName::ALL.iter().copied().filter(|command| seen.insert((area_of(*command), format!("{:?}", of_others(row(*command)))))).collect()
}

/// `with_lifts`: the user does what each refusal says, and it isn't refused any more.
fn each(what: &str, cases: impl Iterator<Item = Case>, with_lifts: bool) -> Counts {
    let commands = commands::one_of_each();
    let mut counts = Counts::default();
    let mut rooms = BTreeMap::<_, Vec<Case>>::new();
    for case in cases {
        assert_eq!(case.of, case.of.plain(), "something of this makes no difference");
        let row = case.row();
        // (which area and which kind only matters if there is one, and something is said of it)
        let area = case.its_area().filter(|_| case.of.area != Chosen::Allowed || matches!(case.of.from, From::LessArea | From::AskingArea));
        let act = row.act.filter(|_| case.of.act != Chosen::Allowed || case.of.from == From::LessAct);
        rooms.entry((case.of, area, act)).or_default().push(case);
    }
    let mut lifts = BTreeSet::new();
    for ((of, area, act), cases) in rooms {
        let store = of.store(area, act);
        let enter = || {
            let mut room = Room::new(&store);
            let sender = of.comes(&mut room, area, act);
            (room, sender)
        };
        let (mut room, sender) = enter();
        for case in cases {
            let command = &commands[&case.command];
            let about = Target { harmless: case.harmless, off: case.off.then_some(CommandName::MemorySetEnabled), ..Target::new(case.at, case.is) };
            let asked = Play { lost: case.lost.then_some("npm still runs."), ..about.into() };
            let end = room.sends(sender, command, asked.clone());
            counts.add(&of.sender, &end);
            let right = case.right();
            let is = match &end {
                End::Refused(it) => matches!(&right, Right::Refused { with, lifts } if with.contains(&it.code()) && *lifts == it.lift().is_some()),
                End::Asked | End::Proposed => right == Right::Asked,
                End::Done => right == Right::Done { granted: play(command, |it| it.granted) },
            };
            assert!(is, "{case:#?} ends with {end:?}, and right is {right:?}");
            match end {
                End::Done | End::Proposed => {}
                End::Asked => room.is_answered(command, &[WINDOW]),
                End::Refused(refusal) => {
                    // (the same refusal is lifted the same way, whatever it was about)
                    let Some(lift) = refusal.lift().filter(|lift| with_lifts && lifts.insert(format!("{of:?} {lift:?}"))) else { continue };
                    let (mut room, sender) = enter();
                    let steps = room.is_lifted(sender, command, asked, lift.clone());
                    assert!(steps == 1 || steps == 2 && case.is_unread(), "{case:?}: {refusal:?}, and it took {steps} times");
                }
            }
        }
    }
    counts.say(what);
    if with_lifts {
        println!("  {} of them were lifted", lifts.len());
    }
    counts
}
impl Room {
    /// "A refusal names every setting it takes to lift it": the user does all that it says at the window, and it isn't refused any
    /// more. How often they had to.
    fn is_lifted(&mut self, sender: Who, command: &Command, mut asked: Play, mut lift: deckhand_protocol::policy::Lift) -> usize {
        for step in 1..=3 {
            for setting in std::iter::once(lift.setting).chain(lift.also) {
                match setting {
                    SettingRef::Policy(set) => self.sets(set),
                    SettingRef::Switch(it) if Some(it.command) == asked.about.off => asked.about.off = None,
                    other => panic!("{other:?}"),
                }
            }
            let End::Refused(refusal) = self.sends(sender, command, asked.clone()) else { return step };
            lift = refusal.lift().unwrap_or_else(|| panic!("nobody hears that this was for nothing: {}, {refusal:?}", command.name())).clone();
        }
        panic!("it is never lifted: {}, {lift:?}", command.name());
    }
}
/// The place of a case on every axis: what is asked with what is true of it, who asks, what is set, and what else the command says.
const AXES: usize = 15;
type At = [usize; AXES];
struct Axes {
    what: Vec<(CommandName, Is)>,
}
impl Axes {
    /// `facts`: how many can be true at once.
    fn new(facts_at_once: usize) -> Self {
        let of = |command: CommandName| facts(row(command).about).into_iter().filter(|(true_, _)| *true_ <= facts_at_once).map(move |(_, is)| (command, is));
        Self { what: kinds().into_iter().flat_map(of).collect() }
    }
    /// On each the first place is the one that lets most through.
    fn sizes(&self) -> At {
        let [levels, controls, reaches] = [Level::ALL.len(), Control::ALL.len(), Reach::ALL.len()];
        [self.what.len(), SENDERS.len(), levels, CHOSEN.len(), CHOSEN.len(), controls, reaches, CHOSE.len(), Confinement::ALL.len(), 2, FROM.len(), reaches, 2, 2, 2]
    }
    fn case(&self, at: At) -> Case {
        fn last<T: Copy>(all: &[T], n: usize) -> T {
            all[all.len() - 1 - n]
        }
        let [what, sender, level, area, act, control, reach, chose, confinement, shell, from, far, harmless, off, lost] = at;
        let (command, is) = self.what[what];
        let of = Settings {
            sender: SENDERS[sender],
            level: last(Level::ALL, level),
            area: CHOSEN[area],
            act: CHOSEN[act],
            control: last(Control::ALL, control),
            reach: last(Reach::ALL, reach),
            chose: CHOSE[chose],
            confinement: Confinement::ALL[confinement],
            shell: shell == 0,
            from: FROM[from],
        };
        Case { of, command, is, at: Reach::ALL[far], harmless: harmless == 1, off: off == 1, lost: lost == 1 }
    }
    /// Any two things on two axes, where all the rest lets through as much as it can. So what is in the way of a case are those two,
    /// and nothing hides them. `by_everybody`: each comes from every sender, not only from one of them. It always is one for whom
    /// both make a difference.
    fn pairs(&self, by_everybody: bool) -> Vec<Case> {
        let (sizes, mut all) = (self.sizes(), vec![]);
        let mut add = |things: [(usize, usize); 3], from: usize, senders: usize| {
            let from_each = (0..sizes[1]).map(|sender| {
                let mut at = [0; AXES];
                things.iter().for_each(|(axis, n)| at[*axis] = *n);
                at[1] = (from + sender) % sizes[1];
                self.case(at)
            });
            all.extend(from_each.filter(|case| case.of == case.of.plain()).take(senders));
        };
        let senders = if by_everybody { sizes[1] } else { 1 };
        for what in 0..sizes[0] {
            add([(0, what); 3], 0, sizes[1]);
            for (axis, n) in (2..AXES).flat_map(|axis| (1..sizes[axis]).map(move |n| (axis, n))) {
                add([(0, what), (axis, n), (axis, n)], what + axis + n, senders);
            }
        }
        // (each time about something else)
        let two = (2..AXES).flat_map(|a| (a + 1..AXES).map(move |b| (a, b)));
        for (nth, (one, other)) in two.flat_map(|(a, b)| (1..sizes[a]).flat_map(move |x| (1..sizes[b]).map(move |y| ((a, x), (b, y))))).enumerate() {
            add([(0, nth * 7 % sizes[0]), one, other], nth, senders);
        }
        all
    }
}

/// A part of all pairs, and each way it can end for this sender. (What can't come up is as wrong as what is missing.)
fn some_pairs_from(sender: Sender, ends: &str) {
    let cases = Axes::new(1).pairs(false).into_iter().filter(|case| case.of.sender == sender).step_by(5);
    let counts = each("the plan, one pair in five", cases, true);
    assert_eq!(counts.of(&sender).keys().copied().collect::<Vec<_>>().join(" "), ends);
}
macro_rules! senders {
    ($($name:ident $sender:expr, $ends:literal;)*) => {
        const SENDERS: &[Sender] = &[$($sender),*];
        $( #[test] fn $name() { some_pairs_from($sender, $ends); } )*
    };
}
senders! {
    what_the_plan_says_happens_to_atlas Sender::Agent(AgentRole::Atlas), "asked done muted not_found not_permitted out_of_reach switched_off taken_over user_only";
    what_the_plan_says_happens_to_the_agent_of_a_tab Sender::Agent(AgentRole::TabAgent), "asked done given_less muted not_found not_permitted out_of_reach proposed switched_off taken_over user_only";
    what_the_plan_says_happens_to_the_agent_of_a_job Sender::Agent(AgentRole::Job), "done given_less muted not_found not_permitted out_of_reach switched_off taken_over unattended user_only";
    what_the_plan_says_happens_to_a_script Sender::Script, "asked done not_permitted switched_off taken_over user_only";
}

#[test]
#[ignore = "the same for long: every pair"]
fn what_the_plan_says_happens_to_everybody() {
    each("the plan, every pair", Axes::new(1).pairs(false).into_iter(), true);
}
/// Each sentence decides something by itself in the cases of these runs, and there is no kind of anything that none of them
/// is about. So whoever adds an area, a kind of change, a role or a distance hears of it here.
#[test]
fn each_sentence_of_the_plan_decides_something() {
    let axes = Axes::new(1);
    let cases = axes.pairs(false);
    let mut decides = BTreeSet::new();
    for case in &cases {
        let so = |rules: &[Rule]| rules.iter().filter(|(.., is_so)| is_so(case)).map(|(_, said, _)| *said).collect::<Vec<_>>();
        let asks: Vec<_> = ASKS.iter().filter(|(_, is_so)| is_so(case)).map(|(said, _)| *said).collect();
        match (&so(NEVER)[..], &so(TAKES)[..], &asks[..]) {
            ([one], _, _) | ([], [one], _) | ([], [], [one]) => drop(decides.insert(*one)),
            _ => {}
        }
    }
    let all = NEVER.iter().chain(TAKES).map(|(_, said, _)| *said).chain(ASKS.iter().map(|(said, _)| *said));
    assert_eq!(all.filter(|said| !decides.contains(said)).collect::<Vec<_>>(), [""; 0], "these decide nothing");

    fn come_up<T: Ord + Copy + fmt::Debug>(all: &[T], there: impl Iterator<Item = T>) {
        let there: BTreeSet<T> = there.collect();
        assert_eq!(all.iter().filter(|it| !there.contains(it)).collect::<Vec<_>>(), Vec::<&T>::new(), "no case is about these");
    }
    come_up(Capability::ALL, cases.iter().filter_map(Case::its_area));
    come_up(Act::ALL, cases.iter().filter_map(Case::act));
    come_up(About::ALL, cases.iter().map(|case| case.row().about));
    assert_eq!(AgentRole::ALL.iter().map(|role| Sender::Agent(*role)).chain([Sender::Script]).collect::<Vec<_>>(), SENDERS, "each has a test of its own");
    // And each thing on each axis is sent with all that a command can be about, where nothing else is in the way.
    let (sizes, sent) = (axes.sizes(), cases.iter().map(|case| format!("{case:?}")).collect::<BTreeSet<_>>());
    for (what, axis, n) in (0..sizes[0]).flat_map(|what| (2..AXES).flat_map(move |axis| (0..sizes[axis]).map(move |n| (what, axis, n)))) {
        let from = |sender| {
            let mut at = [0; AXES];
            (at[0], at[1], at[axis]) = (what, sender, n);
            axes.case(at)
        };
        assert!((0..sizes[1]).any(|sender| sent.contains(&format!("{:?}", from(sender)))), "nobody sends {:?}", from(1));
    }
}
/// Every command is in one area, by the table as by the list, and nothing in the list is about none.
#[test]
fn each_command_is_in_the_area_that_the_plan_has_it_in() {
    let words: Vec<_> = AREAS.iter().flat_map(|(_, names, _)| names.split(' ')).collect();
    assert_eq!(words.iter().collect::<BTreeSet<_>>().len(), words.len(), "one is there twice");
    let used: BTreeSet<_> = CommandName::ALL.iter().filter_map(|command| words.iter().filter(|it| command.as_str().starts_with(**it)).max_by_key(|it| it.len())).collect();
    assert_eq!(words.iter().filter(|it| !used.contains(it)).collect::<Vec<_>>(), [&""; 0], "no command begins with these");
    let wrong = CommandName::ALL.iter().filter(|command| row(**command).capability().is_some_and(|it| Some(it) != area_of(**command)));
    assert_eq!(wrong.collect::<Vec<_>>(), [&CommandName::Help; 0], "the table has these in another area");
}

#[test]
#[ignore = "the same for long: 36,000 cases more, a minute"]
fn what_the_plan_says_whatever_is_true() {
    // (but for what an ordinary run looks at)
    let looked_at: BTreeSet<_> = Axes::new(1).pairs(false).iter().map(|case| format!("{case:?}")).collect();
    let cases = Axes::new(usize::MAX).pairs(true).into_iter().filter(|case| !looked_at.contains(&format!("{case:?}")));
    each("the plan, every pair from everybody with all facts", cases, true);
}
#[test]
#[ignore = "the same for long: half a minute"]
fn what_the_plan_says_with_much_in_the_way_at_once() {
    let axes = Axes::new(usize::MAX);
    let mut seen = BTreeSet::new();
    let cases = every_pair(axes.sizes()).into_iter().map(|at| axes.case(at)).map(|case| Case { of: case.of.plain(), ..case });
    each("the plan, much at once", cases.filter(|case| seen.insert(format!("{case:?}"))), true);
}
/// Every role with every preset, area, kind of change, reach and control, for each kind of command and every distance.
fn the_whole(part: usize) {
    let axes = Axes::new(1);
    let sizes = axes.sizes();
    let [what, sender, level, area, act, control, reach, ..] = sizes;
    // (in this order each part has some of everything)
    let settings = [reach, control, sender, level, area, act];
    let settings = (0..settings.iter().product()).filter(|n| n % 13 == part).map(|n| place(n, settings));
    let cases = settings.flat_map(|of| (0..what * Reach::ALL.len()).map(move |n| (of, n))).map(|([reach, control, sender, level, area, act], n)| {
        let mut at = [0; AXES];
        at[..7].copy_from_slice(&[n / Reach::ALL.len(), sender, level, area, act, control, reach]);
        at[11] = n % Reach::ALL.len();
        axes.case(at)
    });
    // (without what makes no difference: a script has only one reach, and not every command is in an area or a kind of change)
    let differs = |case: &Case| {
        let row = case.row();
        case.of == case.of.plain() && (row.act.is_some() || case.of.act == CHOSEN[0]) && (case.its_area().is_some() || case.of.area == CHOSEN[0])
    };
    each("the plan, the whole", cases.filter(differs), false);
}
macro_rules! parts {
    ($($name:ident $part:literal)*) => { $(
        #[test]
        #[ignore = "the same for long: the whole, in parts of less than a minute each"]
        fn $name() {
            the_whole($part);
        }
    )* };
}
parts! { the_whole_1 0 the_whole_2 1 the_whole_3 2 the_whole_4 3 the_whole_5 4 the_whole_6 5 the_whole_7 6 the_whole_8 7 the_whole_9 8 the_whole_10 9 the_whole_11 10 the_whole_12 11 the_whole_13 12 }

#[test]
fn workspace_ask_covers_restart_session_and_desk_show() {
    let mut to = Bounds::none();
    to.capabilities.insert(Capability::Workspace, Decision::Ask);
    let commands = commands::one_of_each();
    let mut room = Room::new(&[chosen(None, &to)]);
    let role = AgentRole::Atlas;
    room.desk.does(|cx| {
        begins(cx, agent(1), Origin::new(StartedBy::User { role, asked: None }, Some(project(1)), Confinement::None, true)).unwrap();
    });
    let who = room.agent(1, role);
    for (name, is) in [(CommandName::AgentRestart, Is::Restart { several: false, other_account: false }), (CommandName::FileShow, Is::Thing { started: false, taken_over: false })] {
        assert_eq!(room.sends(who, &commands[&name], Target::new(Reach::OwnSession, is)), End::Asked, "{name}",);
        room.says_no();
    }
}
