//! `state.get`: the rows of the views that somebody asks for and may look at, an answer's worth at a time.
//!
//! **Who may look at what is said twice, and both count:** each view gives a reader only what is for them, and each row is asked of
//! the policy by how far it is from them (`Asked`).
//!
//! **An answer ends.** Ids are given in order, so a cursor says which was the newest of each kind when somebody began to ask, and
//! what came later isn't told. (Another machine counts its own: what is new there can still be told, up to the same number.)

use std::{fmt, str::FromStr};

use deckhand_protocol::{
    activity::ActivityState,
    agent::{AgentRef, AgentRow},
    authority::{Is, Target},
    caller::{AgentRole, Caller},
    command::{
        CommandArgs,
        desk::{SelectAgent, SelectAll, SelectProject, SelectSession, StateGet, StateGetReply, StateSelect},
    },
    error::{ErrorCode, Refusal},
    id::{AgentId, AskId, MachineId, ProjectId, SessionId, TabId},
    policy::Reach,
    table::Table,
    text::{Line, Text},
    view::{AskRow, Asked as Question, Mark, ProjectRow, SessionRow, TabRow, TabShows, ViewName, Views},
};
use serde::Serialize;

use super::pages::{Page, fits_a_frame};
use crate::{
    engine::{Cx, Handle, Outcome},
    tables,
    views::{self, See, may_look},
};

/// A row by its own id, in the order in which an answer has them: first what waits for the user.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum At {
    Ask(AskId),
    /// Of the one session that was asked for.
    Panes,
    Project(ProjectId),
    Session(SessionId),
    Tab(TabId),
    Agent(AgentId),
    Machine(MachineId),
}
impl At {
    /// Which kind it is, and its number among those.
    fn numbered(&self) -> (usize, u64) {
        match self {
            Self::Ask(id) => (0, id.local.get()),
            Self::Panes => (1, 1),
            Self::Project(id) => (2, id.local.get()),
            Self::Session(id) => (3, id.local.get()),
            Self::Tab(id) => (4, id.local.get()),
            Self::Agent(id) => (5, id.local.get()),
            // (chosen at random, and hardly ever is there a new one)
            Self::Machine(id) => (6, u64::from_be_bytes(id.0)),
        }
    }
}
impl fmt::Display for At {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Ask(id) => id.fmt(f),
            Self::Panes => f.write_str("panes"),
            Self::Project(id) => id.fmt(f),
            Self::Session(id) => id.fmt(f),
            Self::Tab(id) => id.fmt(f),
            Self::Agent(id) => id.fmt(f),
            Self::Machine(id) => id.fmt(f),
        }
    }
}
impl FromStr for At {
    type Err = ();
    fn from_str(text: &str) -> Result<Self, ()> {
        fn id<T: FromStr>(text: &str, of: fn(T) -> At) -> Option<At> {
            text.parse().ok().map(of)
        }
        let panes = (text == "panes").then_some(Self::Panes);
        let one = panes.or_else(|| id(text, Self::Ask)).or_else(|| id(text, Self::Project)).or_else(|| id(text, Self::Session));
        one.or_else(|| id(text, Self::Tab)).or_else(|| id(text, Self::Agent)).or_else(|| id(text, Self::Machine)).ok_or(())
    }
}

/// What was asked for, as a cursor says it.
fn in_words(select: Option<&StateSelect>) -> String {
    match select {
        None => "all".into(),
        Some(StateSelect::NeedsMe(SelectAll {})) => "needs_me".into(),
        Some(StateSelect::Project(SelectProject { project })) => project.to_string(),
        Some(StateSelect::Session(SelectSession { session })) => session.to_string(),
        Some(StateSelect::Agent(SelectAgent { agent })) => agent.to_string(),
    }
}
/// The newest number of each kind when somebody began to ask.
type Newest = [u64; 7];
/// `all:prj_2:12.0.4.9.30.31.0`: what was asked, since behind a row of one answer nobody knows what is left of another; the last
/// row that was told; and the newest.
fn cursor(select: Option<&StateSelect>, last: At, newest: Newest) -> Line {
    Line::new(format!("{}:{last}:{}", in_words(select), newest.map(|it| it.to_string()).join("."))).expect("two ids and seven numbers")
}
fn go_on(after: &Line, select: Option<&StateSelect>) -> Result<(At, Newest), Refusal> {
    let read = || {
        let (last, newest) = after.as_str().strip_prefix(&in_words(select))?.strip_prefix(':')?.split_once(':')?;
        let newest: Vec<_> = newest.split('.').map(|it| it.parse().ok()).collect::<Option<_>>()?;
        Some((last.parse().ok()?, newest.try_into().ok()?))
    };
    read().ok_or_else(|| Refusal::new(ErrorCode::BadArguments, "This isn't where an answer to the same question ended. Ask without `after`, or for the same as before."))
}
/// From one answer to the next, until all that was there at first is told.
struct Walk {
    page: Page<At>,
    newest: Newest,
    is_first: bool,
}
impl Walk {
    fn rows<R: Serialize>(&mut self, rows: impl Iterator<Item = (At, R)>) -> Vec<R> {
        let Self { page, newest, is_first } = self;
        page.rows(rows.filter(|(at, _)| {
            let (kind, number) = at.numbered();
            if *is_first {
                newest[kind] = newest[kind].max(number);
            }
            number <= newest[kind]
        }))
    }
}

/// Whoever asks, and how far everything is from them.
pub(super) struct Near<'a> {
    pub see: See<'a>,
    /// Where they are themselves.
    own: Option<SessionId>,
    projects: Table<ProjectId, ProjectRow>,
    pub sessions: Table<SessionId, SessionRow>,
}
impl<'a> Near<'a> {
    pub fn of(cx: &'a Cx<'_>) -> Self {
        let see = cx.see();
        let views = build(&see, &[ViewName::Projects, ViewName::Sessions]);
        Self { see, own: cx.at().1, projects: views.projects.unwrap_or_default(), sessions: views.sessions.unwrap_or_default() }
    }
    /// Which there is, for a command that names it.
    pub fn session(&self, session: SessionId) -> Result<&SessionRow, Refusal> {
        self.sessions.0.get(&session).ok_or_else(|| none(session))
    }
    fn project_of(&self, session: Option<SessionId>) -> Option<ProjectId> {
        self.sessions.0.get(&session?)?.project
    }
    /// What is their own is as near as can be. But for an agent of another machine all of this one is far.
    pub fn own(&self) -> Reach {
        if matches!(self.see.who, Caller::Agent { agent, .. } if agent.machine.is_some()) { Reach::PairedMachines } else { Reach::OwnSession }
    }
    /// What is in no session and no project is only as near as the rest of this machine.
    pub fn how_far(&self, session: Option<SessionId>, project: Option<ProjectId>) -> Reach {
        let is_away = session.is_some_and(|it| it.machine.is_some()) || project.is_some_and(|it| it.machine.is_some());
        if is_away || self.own() == Reach::PairedMachines {
            return Reach::PairedMachines;
        }
        if session.is_some() && session == self.own {
            return Reach::OwnSession;
        }
        match (self.project_of(self.own), project.or_else(|| self.project_of(session))) {
            (Some(own), Some(project)) if own == project => Reach::SameProject,
            (Some(own), Some(project)) if self.projects.0.get(&own).and_then(|own| own.linked.as_ref()).is_some_and(|linked| linked.contains(&project)) => Reach::LinkedProjects,
            _ => Reach::AllLocal,
        }
    }
    fn at(&self, of: &Of) -> Reach {
        match of {
            Of { away: true, .. } => Reach::PairedMachines,
            Of { own: true, .. } => self.own(),
            _ => self.how_far(of.session, of.project),
        }
    }
}
pub(super) fn target(at: Reach) -> Target {
    Target::new(at, Is::Thing { started: false, taken_over: false })
}
pub(super) fn none(what: impl fmt::Display) -> Refusal {
    Refusal::new(ErrorCode::NotFound, format!("There is no {what}."))
}
/// These views, as far as they are for such a caller at all.
pub(super) fn build(see: &See<'_>, which: &[ViewName]) -> Views {
    let mut all = Views::default();
    which.iter().filter(|view| views::is_for(see.who, **view)).for_each(|view| tables::build(*view, see, &mut all));
    all
}

/// What a row is of.
#[derive(Default)]
struct Of {
    session: Option<SessionId>,
    project: Option<ProjectId>,
    agent: Option<AgentId>,
    /// It waits for the user.
    waits: bool,
    /// It is the caller's own, wherever it is.
    own: bool,
    /// Another machine.
    away: bool,
}
fn waits(mark: Mark) -> bool {
    matches!(mark, Mark::Waiting | Mark::Question)
}
impl Of {
    fn ask(row: &AskRow, who: &Caller) -> Self {
        let agent = if let Caller::Agent { agent, .. } = row.by { Some(agent) } else { None };
        Self { session: row.session, project: row.project, agent, waits: true, own: row.by == *who, ..Self::default() }
    }
    fn agent(row: &AgentRow, who: &Caller) -> Self {
        let own = matches!(who, Caller::Agent { agent, .. } if *agent == row.agent);
        Self { session: row.session, agent: Some(row.agent), waits: matches!(row.activity, ActivityState::NeedsUser(_)), own, ..Self::default() }
    }
    fn tab(row: &TabRow) -> Self {
        let agent = if let TabShows::Agent(it) = &row.shows { Some(it.agent) } else { None };
        Self { session: Some(row.session), agent, waits: waits(row.mark), ..Self::default() }
    }
}

#[derive(Clone, Copy)]
enum Wanted {
    All,
    NeedsMe,
    Project(ProjectId),
    Session(SessionId),
    Agent(AgentId),
}
/// What is asked for, with an agent by its own id, and by whom. **The gate and the answer go by this one:** how far it is, and what
/// they are told of the desk.
struct Asked<'a> {
    near: Near<'a>,
    agents: Table<AgentId, AgentRow>,
    wanted: Wanted,
}
impl<'a> Asked<'a> {
    fn of(cx: &'a Cx<'_>, select: Option<&StateSelect>) -> Result<Self, Refusal> {
        let near = Near::of(cx);
        let agents = build(&near.see, &[ViewName::Agents]).agents.unwrap_or_default();
        let wanted = match select {
            None => Wanted::All,
            Some(StateSelect::NeedsMe(SelectAll {})) => Wanted::NeedsMe,
            Some(StateSelect::Project(SelectProject { project })) => Wanted::Project(near.projects.0.get(project).ok_or_else(|| none(project))?.project),
            Some(StateSelect::Session(SelectSession { session })) => Wanted::Session(near.session(*session)?.session),
            Some(StateSelect::Agent(SelectAgent { agent })) => Wanted::Agent(find(near.see.who, &agents, *agent).ok_or_else(|| Refusal::new(ErrorCode::NotFound, "There is no such agent."))?.agent),
        };
        Ok(Self { near, agents, wanted })
    }
    /// How far it is from them. If they name nothing it is about where they are themselves.
    fn at(&self) -> Reach {
        self.near.at(&match self.wanted {
            Wanted::All | Wanted::NeedsMe => Of { own: true, ..Of::default() },
            Wanted::Project(it) => Of { project: Some(it), ..Of::default() },
            Wanted::Session(it) => Of { session: Some(it), ..Of::default() },
            Wanted::Agent(it) => Of::agent(&self.agents.0[&it], self.near.see.who),
        })
    }
    /// Whether that is what the request names. The gate has let it through, maybe after the user's yes.
    fn is_named(&self, of: &Of) -> bool {
        match self.wanted {
            Wanted::All | Wanted::NeedsMe => of.own || self.near.at(of) == Reach::OwnSession,
            Wanted::Project(it) => of.project.or_else(|| self.near.project_of(of.session)) == Some(it),
            Wanted::Session(it) => of.session == Some(it),
            Wanted::Agent(it) => of.agent == Some(it),
        }
    }
    /// Nobody was asked about the rest, so they have to be allowed that without a question.
    fn may_see(&self, of: &Of) -> bool {
        self.is_named(of) || may_look(&self.near.see, self.near.at(of))
    }
    /// Whether the answer has it.
    fn has(&self, of: &Of) -> bool {
        let is_asked_for = match self.wanted {
            Wanted::All => true,
            Wanted::NeedsMe => of.waits,
            // (and the row of its project)
            Wanted::Session(it) => self.is_named(of) || of.session.is_none() && of.project.is_some() && of.project == self.near.project_of(Some(it)),
            Wanted::Project(_) | Wanted::Agent(_) => self.is_named(of),
        };
        is_asked_for && self.may_see(of)
    }
}

/// Of those that whoever asks is shown.
fn find<'r>(who: &Caller, agents: &'r Table<AgentId, AgentRow>, which: AgentRef) -> Option<&'r AgentRow> {
    let own = if let Caller::Agent { agent, .. } = who { agents.0.get(agent) } else { None };
    match which {
        AgentRef::Agent(agent) => agents.0.get(&agent),
        AgentRef::Tab(tab) => agents.0.values().find(|row| row.tab == Some(tab)),
        AgentRef::Parent => agents.0.get(&own?.parent?),
        AgentRef::Atlas => agents.0.values().find(|row| row.role == AgentRole::Atlas),
    }
}

/// An agent in a long list: who it is, where, what it does and what of it still runs.
fn agent_in_short(mut row: AgentRow) -> AgentRow {
    row.last_message = None;
    row.tasks.iter_mut().for_each(|tasks| {
        tasks.retain(|task| task.ended.is_none());
        tasks.iter_mut().for_each(|task| task.last_output = None);
    });
    row
}
fn tab_in_short(mut row: TabRow) -> TabRow {
    match &mut row.shows {
        TabShows::Agent(it) => (it.held, it.panels, it.action_items, it.todos, it.banner, it.waiting_mail) = Default::default(),
        TabShows::Browser(it) => (it.asks, it.popup, it.downloads) = Default::default(),
        _ => {}
    }
    row
}
/// So much of a text is in a summary, in characters.
const IN_SHORT: usize = 400;
/// `true`: it is longer.
fn begins(text: &mut Text) -> bool {
    let Some((end, _)) = text.as_str().char_indices().nth(IN_SHORT) else { return false };
    *text = Text::new(format!("{}…", &text.as_str()[..end])).expect("it is shorter than it was");
    true
}
/// A question in a long list. `true`: it is longer.
fn ask_in_short(row: &mut AskRow) -> bool {
    match &mut row.asked {
        Question::Question(it) => begins(&mut it.question),
        Question::Confirm(it) => begins(&mut it.summary) | it.detail.as_mut().is_some_and(begins),
        // (a line each)
        Question::Terminal(_) | Question::Plugin(_) => false,
    }
}

impl Handle for StateGet {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        Ok(target(Asked::of(cx, self.select.as_ref())?.at()))
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<StateGetReply> {
        let select = self.select.as_ref();
        let after = self.after.as_ref().map(|after| go_on(after, select)).transpose()?;
        let mut asked = Asked::of(cx, select)?;
        let agents = std::mem::take(&mut asked.agents);
        let (who, near) = (asked.near.see.who, &asked.near);
        let views = build(&near.see, &[ViewName::Confirmations, ViewName::Tabs, ViewName::Panes, ViewName::Workspaces, ViewName::Desk]);
        let is_short = matches!(asked.wanted, Wanted::All);

        let (project, session) = views.desk.map_or((None, None), |desk| (desk.project, desk.session));
        let mut reply = StateGetReply {
            projects: vec![],
            sessions: vec![],
            tabs: vec![],
            agents: vec![],
            asks: vec![],
            machines: vec![],
            project: project.filter(|it| asked.may_see(&Of { project: Some(*it), ..Of::default() })),
            session: session.filter(|it| asked.may_see(&Of { session: Some(*it), ..Of::default() })),
            panes: None,
            after: None,
            shortened: None,
        };
        let page = Page::new(Self::NAME, &reply, after.map(|(last, _)| last), usize::MAX);
        let mut walk = Walk { page, newest: after.map_or([0; 7], |(_, newest)| newest), is_first: after.is_none() };
        let asks = views.confirmations.unwrap_or_default().0.into_values().filter(|row| asked.has(&Of::ask(row, who)));
        let mut longer = vec![];
        reply.asks = walk.rows(asks.map(|mut row| {
            if is_short && ask_in_short(&mut row) {
                longer.push(At::Ask(row.ask));
            }
            (At::Ask(row.ask), row)
        }));
        let panes = views.panes.zip(if let Wanted::Session(it) = asked.wanted { Some(it) } else { None }).and_then(|(mut all, it)| all.0.remove(&it));
        reply.panes = walk.rows(panes.into_iter().map(|it| (At::Panes, it))).pop();
        let of = |row: &ProjectRow| Of { project: Some(row.project), waits: waits(row.mark), ..Of::default() };
        let projects = walk.rows(near.projects.0.values().filter(|row| asked.has(&of(row))).map(|row| (At::Project(row.project), row)));
        reply.projects = projects.into_iter().cloned().collect();
        let of = |row: &SessionRow| Of { session: Some(row.session), project: row.project, waits: waits(row.mark), ..Of::default() };
        let sessions = walk.rows(near.sessions.0.values().filter(|row| asked.has(&of(row))).map(|row| (At::Session(row.session), row)));
        reply.sessions = sessions.into_iter().cloned().collect();
        let tabs = views.tabs.unwrap_or_default().0.into_values().filter(|row| asked.has(&Of::tab(row)));
        reply.tabs = walk.rows(tabs.map(|row| {
            let is_too_long = !is_short && !fits_a_frame(&row);
            if is_too_long {
                longer.push(At::Tab(row.tab));
            }
            (At::Tab(row.tab), if is_short || is_too_long { tab_in_short(row) } else { row })
        }));
        let mut told = reply.asks.iter().map(|row| At::Ask(row.ask)).chain(reply.tabs.iter().map(|row| At::Tab(row.tab)));
        reply.shortened = told.any(|it| longer.contains(&it)).then_some(true);
        let agents = agents.0.into_values().filter(|row| asked.has(&Of::agent(row, who)));
        reply.agents = walk.rows(agents.map(|row| (At::Agent(row.agent), if is_short { agent_in_short(row) } else { row })));
        let mut machines = views.workspaces.map_or(vec![], |it| it.machines);
        machines.retain(|_| asked.has(&Of { away: true, ..Of::default() }));
        machines.sort_by_key(|row| row.machine);
        reply.machines = walk.rows(machines.into_iter().map(|row| (At::Machine(row.machine), row)));
        let newest = walk.newest;
        reply.after = walk.page.after().map(|last| cursor(select, last, newest));
        Ok(reply.into())
    }
}
