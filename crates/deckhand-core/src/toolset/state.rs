//! `state.get`: the rows of the views that somebody asks for and may look at, an answer's worth at a time.
//!
//! **Who may look at what is said twice, and both count:** each view gives a reader only what is for them, and each row is asked of
//! the policy by how far it is from them (`Asked`).
//!
//! **An answer ends.** Ids are given in order, so a cursor says which was the newest of each kind when somebody began to ask, and
//! nothing with a newer number is told. What fits what was asked for all the time is told exactly once. What began or ceased to fit
//! meanwhile is told or not, as it was when its turn came.

use std::{cell::OnceCell, fmt, str::FromStr};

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
    id::{AgentId, AskId, MachineId, ProjectId, SessionId, TabId, is_on_another_machine},
    policy::Reach,
    table::Table,
    text::{Line, Text},
    view::{AskRow, Asked as Question, MachineRow, Mark, ProjectRow, SessionPanes, SessionRow, TabRow, TabShows, ViewName, Views},
};

use crate::{
    engine::{Cx, Handle, Outcome},
    tables,
    views::{
        self, See, may_look,
        pages::{Page, Row},
    },
};

/// A row by its own id, in the order in which an answer has them: first what waits for the user.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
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
    /// Which kind it is, its number among those, and its id.
    fn parts(&self) -> (usize, u64, &dyn fmt::Display) {
        match self {
            Self::Ask(id) => (0, id.local.get(), id),
            Self::Panes => (1, 1, &"panes"),
            Self::Project(id) => (2, id.local.get(), id),
            Self::Session(id) => (3, id.local.get(), id),
            Self::Tab(id) => (4, id.local.get(), id),
            Self::Agent(id) => (5, id.local.get(), id),
            // (chosen at random, and hardly ever is there a new one)
            Self::Machine(id) => (6, u64::from_be_bytes(id.0), id),
        }
    }
}
/// As its id, also in a cursor.
impl fmt::Debug for At {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.parts().2.fmt(f)
    }
}
impl FromStr for At {
    type Err = ();
    fn from_str(text: &str) -> Result<Self, ()> {
        fn id<T: FromStr>(text: &str, of: fn(T) -> At) -> Option<At> {
            text.parse().ok().map(of)
        }
        let ids = [id(text, Self::Ask), id(text, Self::Project), id(text, Self::Session), id(text, Self::Tab), id(text, Self::Agent), id(text, Self::Machine)];
        ids.into_iter().flatten().next().or((text == "panes").then_some(Self::Panes)).ok_or(())
    }
}

/// The newest number of each kind when somebody began to ask.
type Newest = [u64; 7];
/// `all:prj_2:12.0.4.9.30.31.0`: what was asked, since behind a row of one answer nobody knows what is left of another; the last
/// row that was told; and the newest.
fn cursor(wanted: Wanted, last: At, newest: Newest) -> Line {
    Line::new(format!("{wanted}:{last:?}:{}", newest.map(|it| it.to_string()).join("."))).expect("two ids and seven numbers")
}
fn go_on(after: &Line, wanted: Wanted) -> Result<(At, Newest), Refusal> {
    let read = || {
        let (last, newest) = after.as_str().strip_prefix(&wanted.to_string())?.strip_prefix(':')?.split_once(':')?;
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
    fn rows<R: Row>(&mut self, rows: impl Iterator<Item = (At, R)>) -> Result<Vec<R>, Refusal> {
        let Self { page, newest, is_first } = self;
        page.rows(rows.filter(|(at, _)| {
            let (kind, number, _) = at.parts();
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
    // (built only if somebody asks)
    projects: OnceCell<Table<ProjectId, ProjectRow>>,
    sessions: OnceCell<Table<SessionId, SessionRow>>,
}
impl<'a> Near<'a> {
    pub fn new(see: See<'a>, own: Option<SessionId>) -> Self {
        Self { see, own, projects: OnceCell::new(), sessions: OnceCell::new() }
    }
    pub fn of(cx: &'a Cx<'_>) -> Self {
        Self::new(cx.see(), cx.at().1)
    }
    pub fn projects(&self) -> &Table<ProjectId, ProjectRow> {
        self.projects.get_or_init(|| build(&self.see, &[ViewName::Projects]).projects.unwrap_or_default())
    }
    pub fn sessions(&self) -> &Table<SessionId, SessionRow> {
        self.sessions.get_or_init(|| build(&self.see, &[ViewName::Sessions]).sessions.unwrap_or_default())
    }
    /// Which there is, for a command that names it.
    pub fn session(&self, session: SessionId) -> Result<&SessionRow, Refusal> {
        self.sessions().0.get(&session).ok_or_else(|| none(session))
    }
    pub fn project_of(&self, session: Option<SessionId>) -> Option<ProjectId> {
        self.sessions().0.get(&session?)?.project
    }
    /// What is their own is as near as can be. But for an agent of another machine all of this one is far. What is in no session and no
    /// project is only as near as the rest of this machine.
    pub fn at(&self, of: &Of) -> Reach {
        let is_away = of.away || is_on_another_machine(of.session) || is_on_another_machine(of.project) || is_on_another_machine(of.agent);
        if is_away || matches!(self.see.who, Caller::Agent { agent, .. } if is_on_another_machine(*agent)) {
            return Reach::PairedMachines;
        }
        if of.own || of.session.is_some() && of.session == self.own {
            return Reach::OwnSession;
        }
        // (without a session of their own nothing is nearer than the rest)
        let Some(own) = self.own.and_then(|own| self.project_of(Some(own))) else { return Reach::AllLocal };
        let linked = || self.projects().0.get(&own).and_then(|own| own.linked.clone()).unwrap_or_default();
        match of.project.or_else(|| self.project_of(of.session)) {
            Some(project) if own == project => Reach::SameProject,
            Some(project) if linked().contains(&project) => Reach::LinkedProjects,
            _ => Reach::AllLocal,
        }
    }
    /// Whether they may look at it, if nobody was asked about it.
    pub fn may_look(&self, of: &Of) -> bool {
        may_look(&self.see, self.at(of))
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

/// What something is of. An id of another machine says that it is there.
#[derive(Default)]
pub(super) struct Of {
    pub session: Option<SessionId>,
    pub project: Option<ProjectId>,
    pub agent: Option<AgentId>,
    /// It waits for the user.
    pub waits: bool,
    /// It is the caller's own, wherever it is.
    pub own: bool,
    /// It is on another machine, whatever it is of.
    pub away: bool,
}
fn waits(mark: Mark) -> bool {
    matches!(mark, Mark::Waiting | Mark::Question)
}
impl Of {
    fn ask(row: &AskRow, who: &Caller) -> Self {
        let agent = if let Caller::Agent { agent, .. } = row.by { Some(agent) } else { None };
        Self { session: row.session, project: row.project, agent, waits: true, own: row.by == *who, away: is_on_another_machine(row.ask) }
    }
    fn project(row: &ProjectRow) -> Self {
        Self { project: Some(row.project), waits: waits(row.mark), ..Self::default() }
    }
    fn session(row: &SessionRow) -> Self {
        Self { session: Some(row.session), project: row.project, waits: waits(row.mark), ..Self::default() }
    }
    fn tab(row: &TabRow) -> Self {
        let agent = if let TabShows::Agent(it) = &row.shows { Some(it.agent) } else { None };
        Self { session: Some(row.session), agent, waits: waits(row.mark), away: is_on_another_machine(row.tab), ..Self::default() }
    }
    fn agent(row: &AgentRow, who: &Caller) -> Self {
        let own = matches!(who, Caller::Agent { agent, .. } if *agent == row.agent);
        Self { session: row.session, agent: Some(row.agent), waits: matches!(row.activity, ActivityState::NeedsUser(_)), own, ..Self::default() }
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
impl fmt::Display for Wanted {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::All => f.write_str("all"),
            Self::NeedsMe => f.write_str("needs_me"),
            Self::Project(id) => id.fmt(f),
            Self::Session(id) => id.fmt(f),
            Self::Agent(id) => id.fmt(f),
        }
    }
}
/// What is asked for, and by whom. **The gate, the question to the user and the answer go by this one:** how far it is, what it is, and
/// what they are told of the desk.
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
            Some(StateSelect::Project(SelectProject { project })) => Wanted::Project(near.projects().0.get(project).ok_or_else(|| none(project))?.project),
            Some(StateSelect::Session(SelectSession { session })) => Wanted::Session(near.session(*session)?.session),
            Some(StateSelect::Agent(SelectAgent { agent })) => Wanted::Agent(find(near.see.who, &agents, *agent).ok_or_else(|| none("such agent"))?.agent),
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
        self.is_named(of) || self.near.may_look(of)
    }
    /// Whether the answer has it.
    fn has(&self, of: &Of) -> bool {
        match self.wanted {
            Wanted::All => self.may_see(of),
            Wanted::NeedsMe => of.waits && self.may_see(of),
            Wanted::Project(_) | Wanted::Session(_) | Wanted::Agent(_) => self.is_named(of),
        }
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

/// Who it is, where, what it does and what of it still runs.
impl Row for ProjectRow {}
impl Row for SessionRow {}
impl Row for SessionPanes {}
impl Row for AgentRow {
    fn shorten(&mut self) -> bool {
        self.last_message = None;
        self.tasks.iter_mut().for_each(|tasks| {
            tasks.retain(|task| task.ended.is_none());
            tasks.iter_mut().for_each(|task| task.last_output = None);
        });
        false
    }
}
impl Row for TabRow {
    fn shorten(&mut self) -> bool {
        match &mut self.shows {
            TabShows::Agent(it) => (it.held, it.panels, it.action_items, it.todos, it.banner, it.waiting_mail) = Default::default(),
            TabShows::Browser(it) => (it.asks, it.popup, it.downloads) = Default::default(),
            _ => {}
        }
        false
    }
}
impl Row for AskRow {
    fn shorten(&mut self) -> bool {
        match &mut self.asked {
            Question::Question(it) => begins(&mut it.question),
            Question::Confirm(it) => begins(&mut it.summary) | it.detail.as_mut().is_some_and(begins),
            // (a line each)
            Question::Terminal(_) | Question::Plugin(_) => false,
        }
    }
}
impl Row for MachineRow {}
/// So much of a text is in a summary, in characters.
const IN_SHORT: usize = 400;
/// `true`: it is longer.
fn begins(text: &mut Text) -> bool {
    let Some((end, _)) = text.as_str().char_indices().nth(IN_SHORT) else { return false };
    *text = Text::new(format!("{}…", &text.as_str()[..end])).expect("it is shorter than it was");
    true
}

impl Handle for StateGet {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        Ok(target(Asked::of(cx, self.select.as_ref())?.at()))
    }
    fn asks(&self, cx: &Cx<'_>) -> String {
        let what = Asked::of(cx, self.select.as_ref()).map_or_else(|why| why.to_string(), |it| it.wanted.to_string());
        format!("{} Here: {what}.", Self::NAME.about())
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<StateGetReply> {
        let mut asked = Asked::of(cx, self.select.as_ref())?;
        let after = self.after.as_ref().map(|after| go_on(after, asked.wanted)).transpose()?;
        let agents = std::mem::take(&mut asked.agents);
        let (who, near, wanted) = (asked.near.see.who, &asked.near, asked.wanted);
        let views = build(&near.see, &[ViewName::Confirmations, ViewName::Tabs, ViewName::Panes, ViewName::Workspaces, ViewName::Desk]);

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
        let page = Page::new(Self::NAME, &reply, after.map(|(last, _)| last), usize::MAX, matches!(wanted, Wanted::All));
        let mut walk = Walk { page, newest: after.map_or([0; 7], |(_, newest)| newest), is_first: after.is_none() };
        let asks = views.confirmations.unwrap_or_default().0.into_values();
        reply.asks = walk.rows(asks.filter(|row| asked.has(&Of::ask(row, who))).map(|row| (At::Ask(row.ask), row)))?;
        let one = if let Wanted::Session(it) = wanted { Some(it) } else { None };
        let panes = views.panes.zip(one).and_then(|(mut all, it)| all.0.remove(&it));
        reply.panes = walk.rows(panes.into_iter().map(|it| (At::Panes, it)))?.pop();
        // (and the project of that session)
        let around = near.project_of(one);
        let has = |row: &ProjectRow| asked.has(&Of::project(row)) || around == Some(row.project) && near.may_look(&Of::project(row));
        reply.projects = walk.rows(near.projects().0.values().filter(|row| has(row)).map(|row| (At::Project(row.project), row.clone())))?;
        reply.sessions = walk.rows(near.sessions().0.values().filter(|row| asked.has(&Of::session(row))).map(|row| (At::Session(row.session), row.clone())))?;
        let tabs = views.tabs.unwrap_or_default().0.into_values();
        reply.tabs = walk.rows(tabs.filter(|row| asked.has(&Of::tab(row))).map(|row| (At::Tab(row.tab), row)))?;
        reply.agents = walk.rows(agents.0.into_values().filter(|row| asked.has(&Of::agent(row, who))).map(|row| (At::Agent(row.agent), row)))?;
        let mut machines = views.workspaces.map_or(vec![], |it| it.machines);
        machines.retain(|_| asked.has(&Of { away: true, ..Of::default() }));
        machines.sort_by_key(|row| row.machine);
        reply.machines = walk.rows(machines.into_iter().map(|row| (At::Machine(row.machine), row)))?;
        reply.shortened = walk.page.is_shortened.then_some(true);
        let newest = walk.newest;
        reply.after = walk.page.after().map(|last| cursor(wanted, last, newest));
        Ok(reply.into())
    }
}
