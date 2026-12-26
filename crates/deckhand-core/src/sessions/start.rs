//! What a start of an agent in a tab is, from the wish to the program that runs, and what becomes of both afterwards.
//!
//! **Who may write into a conversation `harness` decides, and nothing here.** Here is whose tab it is and what the user reads:
//!
//! | | |
//! |---|---|
//! | its tab is there | before its program is looked for. Until that runs, it is starting (`is_at_it`) |
//! | the start fails | its tab goes again, if nothing ever ran there and nobody typed. Else the tab stays as it was, with the reason |
//! | it goes on | the last program's screen stays until the next one runs (`Its::next`) |
//! | it has ended | its tab stays |
//! | a new core | goes on with those that ran until then and that the user looks at (`seen`), and tries each once. Never because of an agent, and never Atlas |
//!
//! Every start is a `Go`: who wants it and what they said. What the agent was is asked anew in each step (`Go::wish`). Whatever takes a
//! `Go` away answers whoever waits for it (`drops`).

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
    id::{AgentId, ProjectId, SessionId, TabId},
    text::{HarnessId, Line, Text},
};

use super::{
    Change, Closes, Side, Viewer,
    again::{self, Later},
    agents::{is_atlas, its, tab_of},
    change,
};
use crate::{
    activity,
    engine::{
        Cx, GivenUp, LinkId, Outcome, Step, Unasked,
        io::{
            Effect, Outside, Pool, Work,
            files::{Kind, SignIn},
        },
        on,
        tokens::Given,
    },
    harness::{self, Chosen, Looks, Saw, Talk, Wish},
    launch::{self, How, MayRun, Owner},
    model::{
        self, Model,
        place::{Place, Words},
    },
    policy::{self, StartedBy},
    terminal,
    views::See,
    workspace::{self, Bounds},
};

/// How long a start waits for the pane that comes with its tab.
const LAID_OUT_WAIT: Duration = Duration::from_secs(2);
/// Until it is known whether its program can start at all. (Looking for it ends by itself before that.)
const BEGINS_WAIT: Duration = Duration::from_secs(60);

/// Somebody has the agent of a tab start.
#[derive(Clone, PartialEq)]
pub(super) struct Go {
    pub tab: TabId,
    pub agent: AgentId,
    /// Of one that begins: all but its place. `None`: it goes on as what it was.
    pub new: Option<Box<Wish>>,
    /// Who does it now. The core, if nobody does.
    pub by: Caller,
    /// The client that shows its pane.
    pub link: Option<LinkId>,
    /// It is given its flags again, also those that weaken it: the user does it, or did when it had to wait.
    pub flags: bool,
    pub warned: Vec<ChildKey>,
    pub prompt: Option<Text>,
    pub model: Option<Line>,
    pub size: Option<StartSize>,
    /// The folder that somebody named, to be judged by where it leads.
    pub folder: Option<Bounds>,
    /// It never got to write its conversation, so it begins one.
    pub anew: bool,
    /// Only if it does nothing then. Else this waits for that.
    pub idle: Option<Later>,
    /// What was looked for had become something else once already.
    pub again: bool,
}
/// (Without its prompt: this ends in logs.)
impl fmt::Debug for Go {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Go({} in {})", self.agent, self.tab)
    }
}
#[derive(Debug, Clone, PartialEq)]
pub struct Going {
    pub(super) go: Go,
    /// Its last program, which ends first. Else its next one is being looked for.
    pub(super) ends: Option<ChildKey>,
}

/// A wish for the agent of a tab that says nothing more. Its place and its size `Go::wish` adds.
pub(super) fn plain(tab: TabId, agent: AgentId, harness: HarnessId, by: StartedBy, (folder, project): (Place, Option<ProjectId>)) -> Wish {
    let (session, title, prompt, size, warned, tools) = Default::default();
    let (owner, placement, chosen) = (Owner::Tab(tab), Placement::Host, Chosen::default());
    Wish { agent, owner, session, harness, by, by_hand: false, gives_flags: false, unwatched: false, warned, project, folder, placement, title, talk: Talk::New, chosen, prompt, tools, size }
}
/// **A prompt for an agent that goes on is a message to it,** from everybody but the user. So whatever refuses that refuses this: that
/// the user muted it, that it is Atlas on Strict, or that a plugin wasn't approved for it. It is asked once more in the unit that starts
/// the program. (What the user is asked, the row of `agent.resume` says.)
pub(super) fn may_tell(model: &Model, by: &Caller, agent: AgentId) -> Result<(), Refusal> {
    if by.is_user() {
        return Ok(());
    }
    let about = activity::target(&See { model, who: by, client: None }, agent);
    if let Verdict::Refuse(why) = decide(by.asker(&Given(model)), CommandName::AgentSend, &about) { Err(why) } else { Ok(()) }
}

impl Go {
    pub fn on(cx: &Cx<'_>, tab: TabId, agent: AgentId) -> Self {
        let (new, warned, prompt, model, size, folder, idle) = Default::default();
        Self { tab, agent, new, by: cx.caller.clone(), link: cx.link(), flags: cx.caller.is_user(), warned, prompt, model, size, folder, anew: false, idle, again: false }
    }
    /// What it comes to now.
    pub fn wish(&self, cx: &Cx<'_>) -> Result<Wish, Refusal> {
        let sessions = &cx.model.sessions;
        let session = sessions.tab(self.tab)?.session;
        let mut wish = if let Some(new) = &self.new {
            (**new).clone()
        } else {
            let its = harness::started(cx.model, self.agent).zip(policy::origin(cx.model, &self.agent));
            let (its, origin) = its.ok_or_else(|| Refusal::new(ErrorCode::Gone, "Nothing ever ran here that could go on. Start another agent."))?;
            let talk = its.conversation.clone().filter(|_| !self.anew).map_or(Talk::New, |conversation| Talk::GoesOn { conversation, began: None });
            let chosen = Chosen { model: self.model.clone().or(its.chosen.model.clone()), ..its.chosen.clone() };
            let (by_hand, unwatched, prompt) = (self.by.is_user(), !self.flags, self.prompt.clone());
            Wish { by_hand, unwatched, talk, chosen, prompt, ..plain(self.tab, self.agent, its.harness.clone(), origin.by.clone(), (its.folder.clone(), origin.project)) }
        };
        let said = if let Some(StartSize::Pane(grid)) = self.size { Some(grid) } else { None };
        let pane = sessions.layout(session)?.pane_of(self.tab);
        (wish.session, wish.warned) = (Some(session), self.warned.clone());
        wish.size = Some(terminal::size_for(cx.model, self.link, said, pane, None).size);
        Ok(wish)
    }
    fn is_laid_out(&self, model: &Model) -> bool {
        let pane = || model.sessions.layout(model.sessions.tab(self.tab).ok()?.session).ok()?.pane_of(self.tab);
        self.size != Some(StartSize::NotLaidOut) || self.link.zip(pane()).is_some_and(|(link, pane)| model.terminal.shows_pane(link, pane))
    }
    /// The request waits until it runs.
    pub fn begins(self, cx: &mut Cx<'_>) -> Outcome<AgentStarted> {
        let step = Begins { tab: self.tab, agent: self.agent, starts: None };
        self.sets_off(cx)?;
        cx.wait(on::word(BEGINS_WAIT), step)
    }
    /// Its program is looked for, if nothing speaks against it already. What comes of that, `Looked` says.
    pub fn sets_off(self, cx: &mut Cx<'_>) -> Result<(), Refusal> {
        let looks = harness::looks(cx, &self.wish(cx)?)?;
        if self.is_laid_out(cx.model) {
            let is_here = matches!(self.by, Caller::UserHere {});
            cx.begin(on::work(Look { looks, folder: self.folder.clone(), is_here }), Looked(self.clone()))?
        } else {
            cx.begin(on::word(LAID_OUT_WAIT), LaidOut(self.clone()))?
        }
        cx.model.sessions.going.insert(self.agent, Going { go: self, ends: None });
        Ok(())
    }
    /// The same where nobody waits for it. Whether it is on its way.
    pub fn by_itself(self, cx: &mut Cx<'_>) -> bool {
        self.clone().sets_off(cx).map_err(|why| self.refused(cx, &why)).is_ok()
    }
    fn is_on(&self, model: &Model) -> bool {
        model.sessions.going.get(&self.agent).is_some_and(|going| going.go == *self)
    }
    /// Its program and its conversation were looked for. **Whether it does nothing is asked here, in the unit in which its last program is
    /// told to end:** so a turn that began meanwhile wins, and only that has it wait. Whatever refuses it here is said once.
    fn goes_on(&self, cx: &mut Cx<'_>, saw: &Saw) -> Result<(), Refusal> {
        if self.has_to_begin_anew(saw, cx.model) {
            Self { anew: true, ..self.clone() }.by_itself(cx);
            return Ok(());
        }
        let runs = harness::started(cx.model, self.agent).is_some_and(|its| launch::may_run(cx.model, its.child) == MayRun::Yes);
        if let Some(later) = self.idle.clone().filter(|_| runs && !again::is_idle(cx.model, self.agent, cx.now().wall)) {
            cx.model.sessions.going.remove(&self.agent);
            // (a row that was there already is this very one: whatever takes that away takes this start with it)
            cx.model.sessions.later.insert(self.agent, later);
            return Ok(());
        }
        if self.new.is_none() && self.prompt.is_some() {
            may_tell(cx.model, &self.by, self.agent)?;
        }
        let ends = harness::restarts(cx, &self.wish(cx)?, saw)?;
        cx.model.sessions.going.change(&self.agent).expect("it is on").ends = ends;
        if ends.is_none() { self.starts(cx, saw) } else { Ok(()) }
    }
    /// The conversation isn't there, and it never was: then it begins one.
    fn has_to_begin_anew(&self, saw: &Saw, model: &Model) -> bool {
        let is_missing = saw.conversation.as_ref().is_some_and(|found| found.them.is_empty() && found.whole.is_ok());
        is_missing && self.new.is_none() && !self.anew && its(model, self.tab).is_some_and(|its| !its.talked)
    }
    /// It starts. (`harness::restarts` has asked all of it in this unit, so a refusal has changed nothing.)
    fn starts(&self, cx: &mut Cx<'_>, saw: &Saw) -> Result<(), Refusal> {
        let begun = harness::start(cx, &self.wish(cx)?, saw)?;
        // (W2-E E3: `terminal::starts_with(cx, begun.child, …)` belongs exactly here, with all that `size_for` said in `wish`)
        let sessions = &mut cx.model.sessions;
        let tab = sessions.tabs.change(&self.tab).expect("its wish has read it");
        let is_first = tab.child().is_none();
        let its = tab.agent.as_mut().expect("it is an agent's");
        its.talked &= !self.anew;
        if is_first {
            tab.child = Some(begun.child.get())
        } else {
            its.next = Some(begun.child)
        }
        sessions.going.remove(&self.agent);
        sessions.resting.remove(&self.tab);
        sessions.why.remove(&self.tab);
        sessions.later.remove(&self.agent);
        sessions.tries.remove(&self.agent);
        begun.prompt.into_iter().for_each(|prompt| _ = sessions.first.insert(self.agent, prompt));
        if is_first {
            terminal::shows(cx, self.tab, Some(begun.child), false);
        }
        cx.end(&Ok((begun.child, begun.warnings)), |step: &Begins| step.agent == self.agent);
        Ok(())
    }
    /// Nothing comes of it, and nothing waits for it any more. If something was another one by then, it looks once more.
    fn refused(&self, cx: &mut Cx<'_>, why: &Refusal) {
        if why.code() == ErrorCode::Stale && !self.again && (Self { again: true, ..self.clone() }).sets_off(cx).is_ok() {
            return;
        }
        cx.model.sessions.later.remove(&self.agent);
        drops(cx, self.agent, why);
        fell(cx, self.tab, why);
    }
}
/// Nobody has it start any more, and whoever waits for that hears why. Whether anybody had.
pub(super) fn drops(cx: &mut Cx<'_>, agent: AgentId, why: &Refusal) -> bool {
    cx.end(&Err(why.clone()), |step: &Begins| step.agent == agent);
    cx.model.sessions.going.remove(&agent).is_some()
}
/// A start came to nothing: a tab in which nothing ever was goes with it, and its session if that has nothing else. **Nothing else
/// changes:** whatever became of other tabs meanwhile stays.
fn fell(cx: &mut Cx<'_>, tab: TabId, why: &Refusal) {
    let sessions = &cx.model.sessions;
    let Ok(row) = sessions.tab(tab) else { return };
    let Some(its) = &row.agent else { return };
    let was_there = row.child.is_some() || its.next.is_some() || harness::started(cx.model, its.agent).is_some() || sessions.typed.get(&tab).is_some();
    let session = row.session;
    // (a tab that this core can't read counts, too)
    let is_alone = row.stays && sessions.session(session).is_ok_and(|session| session.layout.tabs.len() == 1);
    let closes = Closes { tabs: vec![tab], session: is_alone.then_some(session), comments: None, after: cx.unit() };
    if was_there || change(cx, session, Change::Close(closes)).is_err() {
        cx.model.sessions.why.insert(tab, Words::new(why.message()));
    }
}
/// Its program runs, or can, or is on its way: from the first moment of its tab until its program has ended.
pub(super) fn is_at_it(model: &Model, agent: AgentId) -> Result<(), Refusal> {
    let runs = |child: Option<ChildKey>| child.is_some_and(|child| launch::may_run(model, child) == MayRun::Yes);
    if model.sessions.going.get(&agent).is_some() || runs(harness::begins(model, agent)) {
        Err(Refusal::new(ErrorCode::Busy, "It is starting already."))
    } else if runs(harness::started(model, agent).map(|its| its.child)) {
        Err(Refusal::new(ErrorCode::StillRunning, "It still runs. Send it a message with `agent.send`."))
    } else {
        Ok(())
    }
}

/// Looks for the program and the conversation, once the folder that somebody named is one where they may have an agent work.
#[derive(Debug, Clone, PartialEq)]
struct Look {
    looks: Looks,
    folder: Option<Bounds>,
    is_here: bool,
}
impl Work for Look {
    type Made = Saw;
    const POOL: Pool = Looks::POOL;
    const EFFECT: Effect = Looks::EFFECT;
    const AT_MOST: Duration = Looks::AT_MOST;
    fn work(self, outside: &mut dyn Outside) -> Result<Saw, Refusal> {
        if let Some(within) = &self.folder {
            let it = within.look(outside.files())?.is.ok_or_else(|| Refusal::new(ErrorCode::NotFound, "There is no such folder."))?;
            if it.kind != Kind::Folder {
                return Err(Refusal::new(ErrorCode::WrongKind, "An agent works in a folder, and this isn't one."));
            }
            if !self.is_here && matches!(it.sign_in, SignIn::Is | SignIn::Private) {
                return Err(Refusal::new(ErrorCode::CredentialsFile, "This folder is for keys and passwords, so no agent starts there."));
            }
        }
        self.looks.work(outside)
    }
}
/// The pane is laid out, or doesn't come.
#[derive(Debug, Clone, PartialEq)]
struct LaidOut(Go);
impl Step for LaidOut {
    type Came = ();
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, _: Result<(), Refusal>) -> Outcome<Done> {
        if self.0.is_on(cx.model) {
            Go { size: None, ..self.0 }.by_itself(cx);
        }
        Ok(Done {}.into())
    }
}
impl Unasked for LaidOut {
    fn still(&self, cx: &Cx<'_>) -> bool {
        self.0.is_on(cx.model)
    }
}
/// A worker has looked for the program and the conversation.
#[derive(Debug, Clone, PartialEq)]
struct Looked(Go);
impl Step for Looked {
    type Came = Saw;
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Saw, Refusal>) -> Outcome<Done> {
        // (somebody else ended it meanwhile)
        if self.0.is_on(cx.model)
            && let Err(why) = came.and_then(|saw| self.0.goes_on(cx, &saw))
        {
            self.0.refused(cx, &why);
        }
        Ok(Done {}.into())
    }
    fn given_up(self, cx: &mut Cx<'_>, why: GivenUp, _: &Refusal) {
        self.0.refused(cx, &why.into());
    }
}
impl Unasked for Looked {
    fn still(&self, cx: &Cx<'_>) -> bool {
        self.0.is_on(cx.model)
    }
}

/// Its program starts, and then it runs, or neither. If nobody can tell yet whether it runs, it is starting, and that is the answer.
#[derive(Debug, Clone, PartialEq)]
struct Begins {
    tab: TabId,
    agent: AgentId,
    /// The one that starts, and what there is to say of it.
    starts: Option<Starts>,
}
type Starts = (ChildKey, Vec<Line>);
impl Step for Begins {
    type Came = Result<Starts, Refusal>;
    type Reply = AgentStarted;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Self::Came, Refusal>) -> Outcome<AgentStarted> {
        let Some((_, warnings)) = self.starts else {
            let starts = Some(came??);
            return cx.wait(on::word(launch::WAIT), Self { starts, ..self });
        };
        if let Ok(Err(why)) = came {
            return Err(why);
        }
        let warnings = Some(warnings).filter(|all| !all.is_empty());
        Ok(AgentStarted { warnings, already_running: None, ..is_there(cx, self.tab, self.agent)? }.into())
    }
    /// (If whoever asked is only gone, it goes on: its tab is there.)
    fn given_up(self, cx: &mut Cx<'_>, why: GivenUp, _: &Refusal) {
        let going = cx.model.sessions.going.get(&self.agent).map(|going| going.go.clone());
        if let Some(go) = going.filter(|_| why == GivenUp::Refused) {
            go.refused(cx, &why.into());
        }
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
            cx.end(&Ok((*child, vec![])), |step: &Begins| step.starts.as_ref().is_some_and(|it| it.0 == *child));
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
        model::News::Terminals(terminal::News::Attached { .. }) => looks_again(cx),
        model::News::Launches(launch::News::Gone(child)) => {
            // (its last program is surely gone, so everything is looked for anew)
            let next = cx.model.sessions.going.iter().find(|(_, going)| going.ends == Some(*child)).map(|(_, going)| Go { idle: None, ..going.go.clone() });
            next.into_iter().for_each(|go| _ = go.by_itself(cx));
            looks_again(cx);
        }
        model::News::Terminals(terminal::News::Typed { child, by }) if by.is_user() => typed(cx, *child),
        model::News::Terminals(terminal::News::Panes(_)) => {
            let laid_out: Vec<_> = cx.waiting::<LaidOut>().filter(|step| step.0.is_laid_out(cx.model)).map(|step| step.0.tab).collect();
            cx.end(&(), |step: &LaidOut| laid_out.contains(&step.0.tab));
        }
        model::News::Activity(activity::News::Changed { agent, to: ActivityState::Working(_), .. }) | model::News::Activity(activity::News::Apart(agent)) => {
            let Some(tab) = tab_of(cx.model, *agent).filter(|tab| its(cx.model, *tab).is_some_and(|its| !its.talked)) else { return };
            cx.model.sessions.tabs.change(&tab).and_then(|tab| tab.agent.as_mut()).expect("just seen").talked = true;
        }
        _ => {}
    }
}
/// The tab has it from now on, and lets go of the one before.
fn runs(cx: &mut Cx<'_>, tab: TabId, child: ChildKey) {
    let sessions = &mut cx.model.sessions;
    sessions.resting.remove(&tab);
    sessions.typed.remove(&tab);
    if !sessions.tabs.get(&tab).is_some_and(|row| row.agent.as_ref().is_some_and(|its| its.next == Some(child))) {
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
    sessions.told.remove(&its.agent);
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
        } else if !is_atlas(cx.model, tab) && !start.is_some_and(|start| matches!(start.how, How::Over(Some(_)))) {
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
/// Those that the user has looked at go on, once there is a holder. (Whether the last program still runs, that one says. Then this comes
/// once more, if there is anything to do.)
fn looks_again(cx: &mut Cx<'_>) {
    if cx.model.terminal.holder().is_some() {
        let looked: Vec<_> = cx.model.sessions.resting.iter().filter(|(_, looked)| **looked).map(|(tab, _)| *tab).collect();
        has_go_on(cx, looked, |go| Go { by: Caller::Core {}, flags: false, ..go });
    }
}
/// Those of these tabs whose agent has ended.
fn has_go_on(cx: &mut Cx<'_>, tabs: Vec<TabId>, how: impl Fn(Go) -> Go) {
    for tab in tabs {
        if let Some(agent) = its(cx.model, tab).map(|its| its.agent).filter(|agent| is_at_it(cx.model, *agent).is_ok()) {
            cx.model.sessions.resting.remove(&tab);
            how(Go::on(cx, tab, agent)).by_itself(cx);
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
    has_go_on(cx, tabs, |go| go);
}
