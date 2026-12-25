//! `state.get`: the rows of the views that somebody asks for and may look at, an answer's worth at a time.
//!
//! **Who may look at what is said twice, and both count:** each view gives a reader only what is for them, and each row is asked of
//! the policy by how far it is from them.

use std::{fmt, str::FromStr};

use deckhand_protocol::{
    activity::ActivityState,
    agent::{AgentRef, AgentRow},
    authority::{Is, Target, Verdict, decide},
    caller::{AgentRole, Caller},
    command::{
        CommandArgs, CommandName,
        desk::{SelectAgent, SelectAll, SelectProject, SelectSession, StateGet, StateGetReply, StateSelect},
    },
    error::{ErrorCode, Refusal},
    id::{AgentId, AskId, MachineId, ProjectId, SessionId, TabId},
    policy::Reach,
    table::Table,
    text::Line,
    view::{AskRow, Mark, ProjectRow, SessionRow, TabRow, TabShows, ViewName, Views},
};

use super::pages::Page;
use crate::{
    engine::{Cx, Handle, Outcome, tokens::Given},
    tables,
    views::{self, See},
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
fn asked(select: Option<&StateSelect>) -> String {
    match select {
        None => "all".into(),
        Some(StateSelect::NeedsMe(SelectAll {})) => "needs_me".into(),
        Some(StateSelect::Project(SelectProject { project })) => project.to_string(),
        Some(StateSelect::Session(SelectSession { session })) => session.to_string(),
        Some(StateSelect::Agent(SelectAgent { agent })) => agent.to_string(),
    }
}
/// It says what was asked, too: behind a row of one answer nobody knows what is left of another.
fn go_on(after: &Line, select: Option<&StateSelect>) -> Result<At, Refusal> {
    let row = after.as_str().strip_prefix(&asked(select)).and_then(|rest| rest.strip_prefix(':')).and_then(|row| row.parse().ok());
    row.ok_or_else(|| Refusal::new(ErrorCode::BadArguments, "This isn't where an answer to the same question ended. Ask without `after`, or for the same as before."))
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
    /// Whether they may look at something that is so far from them.
    pub fn may_look(&self, at: Reach) -> bool {
        decide(self.see.who.asker(&Given(self.see.model)), CommandName::StateGet, &target(at)) == Verdict::Allow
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

/// What is asked for, with an agent by its own id.
#[derive(Clone, Copy)]
enum Wanted {
    All,
    NeedsMe,
    Project(ProjectId),
    Session(SessionId),
    Agent(AgentId),
}
impl Wanted {
    fn of(select: Option<&StateSelect>, near: &Near<'_>, agents: &Table<AgentId, AgentRow>) -> Result<Self, Refusal> {
        Ok(match select {
            None => Self::All,
            Some(StateSelect::NeedsMe(SelectAll {})) => Self::NeedsMe,
            Some(StateSelect::Project(SelectProject { project })) => Self::Project(near.projects.0.get(project).ok_or_else(|| none(project))?.project),
            Some(StateSelect::Session(SelectSession { session })) => Self::Session(near.session(*session)?.session),
            Some(StateSelect::Agent(SelectAgent { agent })) => Self::Agent(find(near.see.who, agents, *agent).ok_or_else(|| Refusal::new(ErrorCode::NotFound, "There is no such agent."))?.agent),
        })
    }
    fn has(self, near: &Near<'_>, of: &Of) -> bool {
        let project = of.project.or_else(|| near.project_of(of.session));
        let is_asked = match self {
            Self::All => true,
            Self::NeedsMe => of.waits,
            Self::Project(it) => project == Some(it),
            // (and the row of its project)
            Self::Session(it) => of.session == Some(it) || of.session.is_none() && of.project.is_some() && of.project == near.project_of(Some(it)),
            Self::Agent(it) => of.agent == Some(it),
        };
        let at = match of {
            Of { away: true, .. } => Reach::PairedMachines,
            Of { own: true, .. } => near.own(),
            _ => near.how_far(of.session, of.project),
        };
        is_asked && near.may_look(at)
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
    if let TabShows::Agent(it) = &mut row.shows {
        (it.held, it.panels, it.action_items, it.todos, it.banner, it.waiting_mail) = Default::default();
    }
    row
}

impl Handle for StateGet {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        let near = Near::of(cx);
        let agents = build(&near.see, &[ViewName::Agents]).agents.unwrap_or_default();
        Ok(target(match Wanted::of(self.select.as_ref(), &near, &agents)? {
            Wanted::All | Wanted::NeedsMe => near.own(),
            Wanted::Project(project) => near.how_far(None, Some(project)),
            Wanted::Session(session) => near.how_far(Some(session), None),
            Wanted::Agent(agent) => agents.0.get(&agent).map_or(Reach::AllLocal, |row| near.how_far(row.session, None)),
        }))
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<StateGetReply> {
        let select = self.select.as_ref();
        let after = self.after.as_ref().map(|after| go_on(after, select)).transpose()?;
        let (who, near) = (cx.see().who, Near::of(cx));
        let views = build(&near.see, &[ViewName::Confirmations, ViewName::Tabs, ViewName::Agents, ViewName::Panes, ViewName::Workspaces, ViewName::Desk]);
        let agents = views.agents.unwrap_or_default();
        let wanted = Wanted::of(select, &near, &agents)?;
        let is_told = |of: Of| wanted.has(&near, &of);
        let is_short = matches!(wanted, Wanted::All);

        let desk = views.desk;
        let mut reply = StateGetReply {
            projects: vec![],
            sessions: vec![],
            tabs: vec![],
            agents: vec![],
            asks: vec![],
            machines: vec![],
            project: desk.as_ref().and_then(|desk| desk.project).filter(|it| near.may_look(near.how_far(None, Some(*it)))),
            session: desk.as_ref().and_then(|desk| desk.session).filter(|it| near.may_look(near.how_far(Some(*it), None))),
            panes: None,
            after: None,
            shortened: None,
        };
        let mut page = Page::new(Self::NAME, &reply, after, usize::MAX);
        reply.asks = page.rows(views.confirmations.unwrap_or_default().0.into_values().filter(|row| is_told(Of::ask(row, who))).map(|row| (At::Ask(row.ask), row)));
        // (they are a tree, and half of one is none)
        let panes = views.panes.zip(if let Wanted::Session(session) = wanted { Some(session) } else { None }).and_then(|(mut all, session)| all.0.remove(&session));
        reply.panes = page.rows(panes.filter(|panes| page.fits(panes)).map(|panes| (At::Panes, panes))).pop();
        reply.projects =
            page.rows(near.projects.0.values().filter(|row| is_told(Of { project: Some(row.project), waits: waits(row.mark), ..Of::default() })).map(|row| (At::Project(row.project), row.clone())));
        let of = |row: &SessionRow| Of { session: Some(row.session), project: row.project, waits: waits(row.mark), ..Of::default() };
        reply.sessions = page.rows(near.sessions.0.values().filter(|row| is_told(of(row))).map(|row| (At::Session(row.session), row.clone())));
        let tabs = views.tabs.unwrap_or_default().0.into_values().filter(|row| is_told(Of::tab(row)));
        reply.tabs = page.rows(tabs.map(|row| (At::Tab(row.tab), if is_short { tab_in_short(row) } else { row })));
        let agents = agents.0.into_values().filter(|row| is_told(Of::agent(row, who)));
        reply.agents = page.rows(agents.map(|row| (At::Agent(row.agent), if is_short { agent_in_short(row) } else { row })));
        let mut machines = views.workspaces.map_or(vec![], |it| it.machines);
        machines.retain(|_| is_told(Of { away: true, ..Of::default() }));
        machines.sort_by_key(|row| row.machine);
        reply.machines = page.rows(machines.into_iter().map(|row| (At::Machine(row.machine), row)));
        reply.shortened = page.shortened.then_some(true);
        reply.after = page.after().map(|last| Line::new(format!("{}:{last}", asked(select))).expect("two ids"));
        Ok(reply.into())
    }
}
