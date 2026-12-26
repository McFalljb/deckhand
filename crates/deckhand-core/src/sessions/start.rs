//! What a start of an agent in a tab is, from the wish to the program that runs, and what becomes of both afterwards.
//!
//! **Who may write into a conversation `harness` decides, and nothing here.** Here is whose start it is, and what the user reads.
//!
//! **A start that somebody asked for is their request's own, step by step** (`LaidOut`, `Theirs`, `Began`), so the engine asks before each
//! whether they may still have it. One that nobody waits for goes `ByItself`: for a row in `later`, which knows who wanted it and is judged
//! by that, or with a new core for what the user looks at. Both do the same, and end in one of two ways: `began`, or `fails`.
//!
//! `Sessions::going` has the number of the start that is at it, from the first moment of its tab until the holder is told. **Whatever takes
//! that away ends the start** (`drops`): a late look finds another number, or none. What the agent was is asked anew in each step
//! (`Start::wish`), and until its next program runs its tab shows the last one's screen (`Its::next`).
//!
//! (A script's token that is taken back isn't noticed by a row: `Caller::Script` doesn't say which one it had.)

use std::{fmt, time::Duration};

use deckhand_holder_wire::ChildKey;
use deckhand_protocol::{
    activity::ActivityState,
    authority::{Verdict, decide},
    caller::{Caller, Placement},
    command::{
        CommandName,
        agents::AgentStarted,
        desk::{Done, StartSize},
    },
    error::{ErrorCode, Refusal},
    id::{AgentId, PaneId, ProjectId, SessionId, TabId},
    text::{HarnessId, Line, Text},
};

use super::{
    Change, Closes, Side, Viewer,
    again::{self, Later},
    agents::{self, is_atlas, its, tab_of},
    change,
};
use crate::{
    activity,
    engine::{Cx, GivenUp, LinkId, Outcome, Step, Unasked, UnitNo, on, tokens::Given},
    harness::{self, Begun, Chosen, Saw, Talk, Wish},
    launch::{self, How, MayRun, Owner},
    model::{
        self, Model,
        place::{Place, Words},
    },
    policy::{self, StartedBy},
    terminal,
    views::See,
    workspace,
};

/// How long a start waits for the pane that comes with its tab.
const LAID_OUT_WAIT: Duration = Duration::from_secs(2);

/// Somebody has the agent of a tab start.
#[derive(Clone, PartialEq)]
pub(super) struct Start {
    pub tab: TabId,
    pub agent: AgentId,
    /// Which one it is: the unit that wanted it. That of a row has the row's own (`Later::made`).
    pub no: UnitNo,
    /// Who wants it. The core, if nobody does.
    pub by: Caller,
    /// Of one that begins: all but its place. `None`: it goes on as what it was.
    pub new: Option<Box<Wish>>,
    pub prompt: Option<Text>,
    pub model: Option<Line>,
    pub size: Option<StartSize>,
    /// What was looked for had become something else once already.
    pub again: bool,
}
/// (Without its prompt: this ends in logs.)
impl fmt::Debug for Start {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Start({} in {}, {:?})", self.agent, self.tab, self.no)
    }
}

/// A wish for the agent of a tab that says nothing more. Its place and its size `Start::wish` adds.
pub(super) fn plain(tab: TabId, agent: AgentId, harness: HarnessId, by: StartedBy, (folder, project): (Place, Option<ProjectId>)) -> Wish {
    let (session, title, prompt, size, warned, tools) = Default::default();
    let (owner, placement, chosen) = (Owner::Tab(tab), Placement::Host, Chosen::default());
    Wish { agent, owner, session, harness, by, by_hand: false, gives_flags: false, unwatched: false, warned, project, folder, placement, title, talk: Talk::New, chosen, prompt, tools, size }
}
/// **A prompt for an agent that goes on is a message to it,** from everybody but the user. So whatever refuses that refuses this: that
/// the user muted it, that it is Atlas on Strict, or that a plugin wasn't approved for it. (What the user is asked, the row of
/// `agent.resume` says.)
pub(super) fn may_tell(model: &Model, by: &Caller, agent: AgentId) -> Result<(), Refusal> {
    if by.is_user() {
        return Ok(());
    }
    let about = activity::target(&See { model, who: by, client: None }, agent);
    if let Verdict::Refuse(why) = decide(by.asker(&Given(model)), CommandName::AgentSend, &about) { Err(why) } else { Ok(()) }
}

impl Start {
    pub fn on(cx: &Cx<'_>, tab: TabId, agent: AgentId) -> Self {
        let (new, prompt, model, size) = Default::default();
        Self { tab, agent, no: cx.unit(), by: cx.caller.clone(), new, prompt, model, size, again: false }
    }
    /// The wish that it is for, if that had to wait.
    fn row<'a>(&self, model: &'a Model) -> Option<&'a Later> {
        model.sessions.later.get(&self.agent).filter(|row| row.made == self.no)
    }
    /// What it comes to now. Flags that weaken it only the user has it given again.
    pub fn wish(&self, cx: &Cx<'_>) -> Result<Wish, Refusal> {
        let (sessions, row) = (&cx.model.sessions, self.row(cx.model));
        let session = sessions.tab(self.tab)?.session;
        let mut wish = if let Some(new) = &self.new {
            (**new).clone()
        } else {
            let its = harness::started(cx.model, self.agent).zip(policy::origin(cx.model, &self.agent));
            let (its, origin) = its.ok_or_else(|| Refusal::new(ErrorCode::Gone, "Nothing ever ran here that could go on. Start another agent."))?;
            let or_new = agents::its(cx.model, self.tab).is_some_and(|its| !its.talked);
            let talk = its.conversation.clone().map_or(Talk::New, |conversation| Talk::GoesOn { conversation, began: None, or_new });
            let chosen = Chosen { model: self.model.clone().or(its.chosen.model.clone()), ..its.chosen.clone() };
            let (by_hand, unwatched, prompt) = (self.by.is_user() && row.is_none(), !self.by.is_user(), self.prompt.clone());
            Wish { by_hand, unwatched, talk, chosen, prompt, ..plain(self.tab, self.agent, its.harness.clone(), origin.by.clone(), (its.folder.clone(), origin.project)) }
        };
        let said = if let Some(StartSize::Pane(grid)) = self.size { Some(grid) } else { None };
        let pane = sessions.layout(session)?.pane_of(self.tab);
        (wish.session, wish.warned) = (Some(session), row.map_or(vec![], |row| row.warned.clone()));
        wish.size = Some(terminal::size_for(cx.model, cx.link(), said, pane, None).size);
        Ok(wish)
    }
    /// With all doubts that whoever asked has agreed to: **only in their own command and its steps,** where the engine has just compared
    /// those with what they read.
    fn agreed(&self, cx: &Cx<'_>) -> Result<Wish, Refusal> {
        let wish = self.wish(cx)?;
        Ok(Wish { warned: harness::agreed(cx.model, &wish), ..wish })
    }
    /// The request waits until it runs. Its program is looked for, if nothing speaks against it already.
    pub fn for_them(self, cx: &mut Cx<'_>) -> Outcome<AgentStarted> {
        let looks = harness::looks(cx, &self.agreed(cx)?)?;
        cx.model.sessions.going.insert(self.agent, self.no);
        match cx.link().filter(|_| self.size == Some(StartSize::NotLaidOut)) {
            Some(link) if !shows(cx.model, link, self.tab) => cx.wait(on::end_of(&the_pane_of(self.tab), LAID_OUT_WAIT), LaidOut(self, link)),
            _ => cx.wait(on::work(looks), Theirs(self)),
        }
    }
    /// The same where nobody waits for it. An error: it has failed already, and that is said.
    pub fn by_itself(self, cx: &mut Cx<'_>) -> Result<(), Refusal> {
        cx.model.sessions.going.insert(self.agent, self.no);
        let looks = self.wish(cx).and_then(|wish| harness::looks(cx, &wish));
        looks.and_then(|looks| cx.begin(on::work(looks), ByItself(self.clone()))).inspect_err(|why| self.fails(cx, why))
    }
    fn is_on(&self, model: &Model) -> bool {
        model.sessions.going.get(&self.agent) == Some(&self.no)
    }
    /// What was looked for is another one by now, so it looks once more. Once.
    fn looks_again(&self, why: &Refusal) -> Option<Self> {
        (why.code() == ErrorCode::Stale && !self.again).then(|| Self { again: true, ..self.clone() })
    }
    /// The holder is told to start it.
    fn began(&self, cx: &mut Cx<'_>, begun: &Begun) {
        // (W2-E E3: `terminal::starts_with(cx, begun.child, …)` belongs exactly here, with all that `size_for` said in `wish`)
        let sessions = &mut cx.model.sessions;
        let tab = sessions.tabs.change(&self.tab).expect("its wish has read it");
        let is_first = tab.child().is_none();
        if is_first {
            tab.child = Some(begun.child.get())
        } else {
            tab.agent.as_mut().expect("it is an agent's").next = Some(begun.child)
        }
        sessions.going.remove(&self.agent);
        sessions.resting.remove(&self.tab);
        sessions.why.remove(&self.tab);
        sessions.later.remove(&self.agent);
        sessions.tries.remove(&self.agent);
        begun.prompt.iter().for_each(|prompt| _ = sessions.first.insert(self.agent, prompt.clone()));
        if is_first {
            terminal::shows(cx, self.tab, Some(begun.child), false);
        }
    }
    /// Nothing comes of it, and nothing waits for it any more. (Whoever took it away has seen to the rest.)
    fn fails(&self, cx: &mut Cx<'_>, why: &Refusal) {
        if self.is_on(cx.model) {
            cx.model.sessions.going.remove(&self.agent);
            cx.model.sessions.later.remove(&self.agent);
            fell(cx, self.tab, why);
        }
    }
}
fn cancelled() -> Refusal {
    Refusal::new(ErrorCode::Cancelled, "It was ended before it ran.")
}
/// Nobody has it start any more, and whoever waits for that hears why at once. Whether anybody had.
pub(super) fn drops(cx: &mut Cx<'_>, agent: AgentId, why: &Refusal) -> bool {
    cx.end_with(why, |step: &LaidOut| step.0.agent == agent);
    cx.end_with(why, |step: &Theirs| step.0.agent == agent);
    cx.end(&Err(why.clone()), |step: &Began| step.agent == agent);
    cx.model.sessions.going.remove(&agent).is_some()
}
/// A start came to nothing: a tab in which nothing ever was goes with it, and with the last of these a session that nobody kept.
/// **Nothing else changes:** whatever became of other tabs meanwhile stays.
pub(super) fn fell(cx: &mut Cx<'_>, tab: TabId, why: &Refusal) {
    let sessions = &cx.model.sessions;
    let Ok(row) = sessions.tab(tab) else { return };
    let Some(its) = &row.agent else { return };
    let was_there = row.child.is_some() || its.next.is_some() || harness::started(cx.model, its.agent).is_some() || sessions.typed.get(&tab).is_some();
    let session = row.session;
    // (a tab that this core can't read counts, too)
    let is_over = sessions.session(session).is_ok_and(|session| session.unkept && session.layout.tabs.len() == 1);
    let closes = Closes { tabs: vec![tab], session: is_over.then_some(session), comments: None, after: cx.unit() };
    if was_there || change(cx, session, Change::Close(closes)).is_err() {
        cx.model.sessions.why.insert(tab, Words::new(why.message()));
    }
}
/// From the first moment of its tab until its program runs, and from the end of its last one until the next.
pub(super) fn is_starting(model: &Model, agent: AgentId) -> bool {
    let sessions = &model.sessions;
    let begins = harness::begins(model, agent).is_some_and(|child| launch::may_run(model, child) == MayRun::Yes);
    begins || sessions.going.get(&agent).is_some() || sessions.later.get(&agent).is_some_and(|row| row.restarts && row.begun)
}
/// Its program can run, or is on its way.
pub(super) fn is_at_it(model: &Model, agent: AgentId) -> Result<(), Refusal> {
    if is_starting(model, agent) {
        Err(Refusal::new(ErrorCode::Busy, "It is starting already."))
    } else if again::still_runs(model, agent) {
        Err(Refusal::new(ErrorCode::StillRunning, "It still runs. Send it a message with `agent.send`."))
    } else {
        Ok(())
    }
}

// ---- its steps

fn pane_of(model: &Model, tab: TabId) -> Option<PaneId> {
    model.sessions.layout(model.sessions.tab(tab).ok()?.session).ok()?.pane_of(tab)
}
fn shows(model: &Model, link: LinkId, tab: TabId) -> bool {
    pane_of(model, tab).is_some_and(|pane| model.terminal.shows_pane(link, pane))
}
fn the_pane_of(tab: TabId) -> String {
    format!("the pane of {tab}")
}
/// The pane is laid out, or doesn't come. (That isn't a word that somebody gives, so a command line that is gone has it go on.)
#[derive(Debug, Clone, PartialEq)]
struct LaidOut(Start, LinkId);
impl Step for LaidOut {
    type Came = ();
    type Reply = AgentStarted;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<(), Refusal>) -> Outcome<AgentStarted> {
        came.or_else(|why| if why.code() == ErrorCode::Timeout { Ok(()) } else { Err(why) })?;
        Start { size: None, ..self.0 }.for_them(cx)
    }
    fn given_up(self, cx: &mut Cx<'_>, _: GivenUp, said: &Refusal) {
        self.0.fails(cx, said);
    }
}
/// A worker has looked for the program and the conversation, for whoever asked.
#[derive(Debug, Clone, PartialEq)]
struct Theirs(Start);
impl Step for Theirs {
    type Came = Saw;
    type Reply = AgentStarted;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Saw, Refusal>) -> Outcome<AgentStarted> {
        let (Self(start), saw) = (self, came?);
        if !start.is_on(cx.model) {
            return Err(cancelled());
        }
        let wish = start.agreed(cx)?;
        let begun = match harness::start(cx, &wish, &saw) {
            Ok(begun) => begun,
            Err(why) => return start.looks_again(&why).ok_or(why)?.for_them(cx),
        };
        start.began(cx, &begun);
        cx.wait(on::word(launch::WAIT), Began { tab: start.tab, agent: start.agent, child: begun.child, warnings: begun.warnings })
    }
    fn given_up(self, cx: &mut Cx<'_>, _: GivenUp, said: &Refusal) {
        self.0.fails(cx, said);
    }
}
/// The same where nobody waits. **A row is asked here, in the very unit that ends or starts something:** whether its agent does nothing,
/// so a turn that began meanwhile wins, and whether whoever wanted it still may.
#[derive(Debug, Clone, PartialEq)]
struct ByItself(Start);
impl Step for ByItself {
    type Came = Saw;
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Saw, Refusal>) -> Outcome<Done> {
        let Self(start) = self;
        if !start.is_on(cx.model) {
            return Ok(Done {}.into());
        }
        let saw = came?;
        let row = start.row(cx.model).cloned();
        if let Some(row) = &row {
            if !row.begun && !row.loses && !again::is_idle(cx.model, start.agent, cx.now().wall) {
                cx.model.sessions.going.remove(&start.agent);
                return Ok(Done {}.into());
            }
            again::may(cx.model, start.agent, row)?;
        }
        let wish = start.wish(cx)?;
        let ends = if row.is_some_and(|row| !row.begun) { harness::restarts(cx, &wish, &saw) } else { Ok(None) };
        let begun = ends.and_then(|ends| if ends.is_none() { harness::start(cx, &wish, &saw).map(Some) } else { Ok(None) });
        match begun {
            Ok(Some(begun)) => start.began(cx, &begun),
            // Its last program ends first. From this unit on the row says so, and `again::due` goes on once that is gone, in whichever core.
            Ok(None) => {
                cx.model.sessions.later.change(&start.agent).expect("only a row ends one").begun = true;
                cx.model.sessions.going.remove(&start.agent);
            }
            Err(why) => start.looks_again(&why).ok_or(why)?.by_itself(cx)?,
        }
        Ok(Done {}.into())
    }
    fn given_up(self, cx: &mut Cx<'_>, _: GivenUp, said: &Refusal) {
        self.0.fails(cx, said);
    }
}
impl Unasked for ByItself {
    fn still(&self, cx: &Cx<'_>) -> bool {
        self.0.is_on(cx.model)
    }
}

/// The holder was told, and it runs, or surely doesn't. If nobody can tell yet, it is starting, and that is the answer.
#[derive(Debug, Clone, PartialEq)]
struct Began {
    tab: TabId,
    agent: AgentId,
    child: ChildKey,
    warnings: Vec<Line>,
}
impl Step for Began {
    type Came = Result<(), Refusal>;
    type Reply = AgentStarted;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Self::Came, Refusal>) -> Outcome<AgentStarted> {
        came.unwrap_or(Ok(()))?;
        let warnings = Some(self.warnings).filter(|all| !all.is_empty());
        Ok(AgentStarted { warnings, already_running: None, ..is_there(cx, self.tab, self.agent)? }.into())
    }
}
pub(super) fn is_there(cx: &Cx<'_>, tab: TabId, agent: AgentId) -> Result<AgentStarted, Refusal> {
    let session = cx.model.sessions.tab(tab)?.session;
    let conversation = harness::started(cx.model, agent).and_then(|its| its.conversation.clone());
    Ok(AgentStarted { agent, tab: Some(tab), session: Some(session), conversation, already_running: Some(true), warnings: None })
}

// ---- what happens to it

pub(super) fn hear(cx: &mut Cx<'_>, news: &model::News) {
    match news {
        model::News::Launches(launch::News::Runs { child, owner: Owner::Tab(tab), .. }) => {
            cx.end(&Ok(()), |step: &Began| step.child == *child);
            runs(cx, *tab, *child);
        }
        model::News::Launches(launch::News::Failed { child, owner: Owner::Tab(tab), why }) => never_ran(cx, *tab, *child, why),
        model::News::Launches(launch::News::Over { child, owner: Owner::Tab(tab), exit }) => {
            if its(cx.model, *tab).is_some_and(|its| !harness::has_run(cx.model, its.agent, *child)) {
                never_ran(cx, *tab, *child, &Refusal::new(ErrorCode::ProgramFailed, "It ended before it ran."));
            }
            // (with an end that somebody saw it has ended here, and stays so. Else the machine went, or the holder)
            if exit.is_some() {
                cx.model.sessions.resting.remove(tab);
            }
        }
        model::News::Terminals(terminal::News::Attached { .. }) | model::News::Launches(launch::News::Gone(_)) => looks_again(cx),
        model::News::Terminals(terminal::News::Typed { child, by }) if by.is_user() => typed(cx, *child),
        model::News::Terminals(terminal::News::Panes(_)) => {
            let laid_out: Vec<_> = cx.waiting::<LaidOut>().filter(|LaidOut(start, link)| shows(cx.model, *link, start.tab)).map(|step| step.0.tab).collect();
            laid_out.into_iter().for_each(|tab| cx.end_of(&the_pane_of(tab), &Ok(())));
        }
        model::News::Activity(activity::News::Changed { agent, to: ActivityState::Working(_), .. }) | model::News::Activity(activity::News::Apart(agent)) => {
            let Some(tab) = tab_of(cx.model, *agent).filter(|tab| its(cx.model, *tab).is_some_and(|its| !its.talked)) else { return };
            cx.model.sessions.tabs.change(&tab).and_then(|tab| tab.agent.as_mut()).expect("just seen").talked = true;
        }
        _ => {}
    }
}
/// The tab has it from now on, and lets go of the one before. Its session is there for good.
fn runs(cx: &mut Cx<'_>, tab: TabId, child: ChildKey) {
    let sessions = &mut cx.model.sessions;
    sessions.resting.remove(&tab);
    sessions.typed.remove(&tab);
    let Some(row) = sessions.tabs.get(&tab).filter(|row| row.agent.is_some()) else { return };
    let (session, is_next) = (row.session, row.agent.as_ref().is_some_and(|its| its.next == Some(child)));
    if sessions.sessions.get(&session).is_some_and(|session| session.unkept) {
        sessions.sessions.change(&session).expect("just seen").unkept = false;
    }
    if !is_next {
        return;
    }
    let row = sessions.tabs.change(&tab).expect("just seen");
    row.agent.as_mut().expect("just seen").next = None;
    let before = row.child.replace(child.get()).and_then(ChildKey::new);
    sessions.exits.remove(&tab);
    before.into_iter().for_each(|before| launch::let_go(cx, before));
    terminal::shows(cx, tab, Some(child), false);
}
/// What was to be the tab's program isn't.
fn never_ran(cx: &mut Cx<'_>, tab: TabId, child: ChildKey, why: &Refusal) {
    let Some(row) = cx.model.sessions.tabs.change(&tab) else { return };
    let Some(its) = &mut row.agent else { return };
    let agent = its.agent;
    if its.next == Some(child) {
        its.next = None;
    } else if row.child == Some(child.get()) {
        row.child = None;
    } else {
        return;
    }
    if cx.model.launch.get(child).is_some() {
        launch::let_go(cx, child);
    }
    drops(cx, agent, why);
    cx.model.sessions.later.remove(&agent);
    fell(cx, tab, why);
}
/// The user has typed there.
fn typed(cx: &mut Cx<'_>, child: ChildKey) {
    let its = |tab: &super::Tab| tab.agent.as_ref().filter(|its| tab.child() == Some(child) || its.next == Some(child)).map(|its| its.agent);
    let Some((tab, agent)) = cx.model.sessions.tabs.iter().find_map(|(id, tab)| Some((*id, its(tab)?))) else { return };
    if harness::started(cx.model, agent).is_none() {
        cx.model.sessions.typed.insert(tab, ());
    }
    if policy::origin(cx.model, &agent).is_some_and(|origin| matches!(origin.by, StartedBy::Agent { .. })) {
        activity::taken_over(cx, agent);
    }
}
/// The tab goes, and all that is its agent's.
pub(super) fn let_go(cx: &mut Cx<'_>, tab: TabId) {
    let Some(row) = cx.model.sessions.tabs.get(&tab).filter(|row| row.agent.is_some()).cloned() else { return };
    let its = row.agent.as_ref().expect("just seen");
    drops(cx, its.agent, &Refusal::new(ErrorCode::Cancelled, "Its tab was closed."));
    let sessions = &mut cx.model.sessions;
    sessions.later.remove(&its.agent);
    sessions.tries.remove(&its.agent);
    sessions.first.remove(&its.agent);
    sessions.resting.remove(&tab);
    sessions.why.remove(&tab);
    sessions.typed.remove(&tab);
    [row.child(), its.next].into_iter().flatten().for_each(|child| launch::let_go(cx, child));
    terminal::shows(cx, tab, None, false);
    if activity::is_there(cx.model, its.agent) {
        activity::forgotten(cx, its.agent);
    }
}

// ---- a new core

/// What the one before had. A tab whose agent it never got to start goes: nobody else knows of it. One whose end somebody saw stays
/// ended.
pub(super) fn begins(cx: &mut Cx<'_>) {
    let folders: Vec<_> = cx.model.sessions.sessions.iter().filter_map(|(id, row)| Some((*id, row.works_in.clone()?))).collect();
    folders.into_iter().for_each(|(session, folder)| workspace::works_in(cx, session, Some(folder)));
    let all: Vec<_> = cx.model.sessions.tabs.iter().filter_map(|(tab, row)| Some((*tab, row.agent.as_ref()?.agent))).collect();
    for (tab, agent) in all {
        let start = harness::started(cx.model, agent).and_then(|its| cx.model.launch.get(its.child));
        if !activity::is_there(cx.model, agent) {
            fell(cx, tab, &Refusal::new(ErrorCode::Interrupted, "Deckhand ended before it was started."));
        } else if !is_starting(cx.model, agent) && !is_atlas(cx.model, tab) && !start.is_some_and(|start| matches!(start.how, How::Over(Some(_)))) {
            cx.model.sessions.resting.insert(tab, false);
        }
    }
}
/// Somebody sees this session as it is now. **Only the user's look has an agent go on, never an agent's,** and never Atlas's own.
pub(super) fn seen(cx: &mut Cx<'_>, session: SessionId) {
    let sessions = &cx.model.sessions;
    if !cx.caller.is_user() || sessions.resting.is_empty() {
        return;
    }
    let (Ok(layout), Ok(sight)) = (sessions.layout(session), sessions.sight(session, Viewer::of(&cx.see()))) else { return };
    let tabs: Vec<_> = sight.visible(&layout, Side::Main).into_iter().filter(|tab| sessions.resting.get(tab).is_some()).collect();
    tabs.iter().for_each(|tab| _ = cx.model.sessions.resting.insert(*tab, true));
    looks_again(cx);
}
/// Whether a program can be looked for and started at all: in a new core the holder comes in one turn, and the user's `PATH` in another.
pub(super) fn can_start(model: &Model) -> bool {
    model.terminal.holder().is_some() && launch::users_have(model, "PATH").is_some()
}
/// Those that the user has looked at go on, once that can be. (Whether the last program still runs, that one says. Then this comes
/// once more, if there is anything to do.)
fn looks_again(cx: &mut Cx<'_>) {
    if can_start(cx.model) {
        let looked: Vec<_> = cx.model.sessions.resting.iter().filter(|(_, looked)| **looked).map(|(tab, _)| *tab).collect();
        has_go_on(cx, looked, |start| Start { by: Caller::Core {}, ..start });
    }
}
/// Those of these tabs whose agent has ended.
fn has_go_on(cx: &mut Cx<'_>, tabs: Vec<TabId>, how: impl Fn(Start) -> Start) {
    for tab in tabs {
        if let Some(agent) = its(cx.model, tab).map(|its| its.agent).filter(|agent| is_at_it(cx.model, *agent).is_ok()) {
            cx.model.sessions.resting.remove(&tab);
            _ = how(Start::on(cx, tab, agent)).by_itself(cx);
        }
    }
}
/// **The user opens this session once more,** which isn't only a look: what has ended in its main tab, or in one that they see, goes on.
pub fn opens_again(cx: &mut Cx<'_>, session: SessionId) {
    let sessions = &cx.model.sessions;
    let (Ok(layout), Ok(sight)) = (sessions.layout(session), sessions.sight(session, Viewer::of(&cx.see()))) else { return };
    if !cx.caller.is_user() || sessions.session(session).is_ok_and(|session| session.is_atlas()) {
        return;
    }
    let mut tabs = sight.visible(&layout, Side::Main);
    tabs.extend(layout.tabs.iter().map(|it| it.tab).filter(|tab| sessions.tab(*tab).is_ok_and(|tab| tab.stays)));
    tabs.sort();
    tabs.dedup();
    has_go_on(cx, tabs, |start| start);
}
