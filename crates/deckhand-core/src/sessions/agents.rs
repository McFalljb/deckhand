//! An agent in a tab: how it is started, goes on, ends, and is found again by the next core.
//!
//! **Who may write into a conversation `harness` decides, and nothing here.** Here is whose tab it is and what the user reads:
//!
//! | | |
//! |---|---|
//! | its tab is there | before its program is looked for. Until that runs, it is starting |
//! | the start fails | its own tab goes again, if nothing ever ran there and nobody typed. Else the tab stays as it was, with the reason |
//! | it goes on | the last program's screen stays until the next one runs (`Its::next`) |
//! | it has ended | its tab stays |
//! | a new core | goes on with those that the user looks at (`seen`), and tries each once. Never because of an agent, and never Atlas |
//!
//! Every start is a `Go`: who wants it and what they said. What the agent was is asked anew in each step (`Go::wish`).

use std::{fmt, time::Duration};

use deckhand_holder_wire::ChildKey;
use deckhand_protocol::{
    activity::ActivityState,
    authority::{Is, Target, Verdict, decide},
    caller::{AgentRole, Caller, Placement},
    command::{
        CommandName,
        agents::{AgentPlace, AgentResume, AgentStart, AgentStarted, AgentStop, Ended},
        desk::{Done, StartSize},
    },
    error::{ErrorCode, Refusal},
    id::{AgentId, ConversationId, ProjectId, SessionId, TabId},
    policy::Reach,
    text::{HarnessId, Line, Text, Wall},
    view::{AgentNeed, AgentTab, Banner, BannerKind, NeedState},
};
use serde::{Deserialize, Serialize};

use super::{
    Change, Closes, Front, Kind, Side, Tab, To, Viewer, again, begin, change,
    membership::not_now,
    panes::{meant, own_session},
    works_in,
};
use crate::{
    activity::{self, Title},
    engine::{Cx, GivenUp, Handle, Outcome, Step, Unasked, Warning, on, tokens::Given},
    harness::{self, Chosen, Saw, Talk, Wish},
    launch::{self, MayRun, Owner},
    model::{
        self, Model,
        place::{Place, Words},
    },
    policy::{self, StartedBy},
    terminal,
    views::See,
    workspace::{self, OpenIn},
};

/// How long a start waits for the pane that comes with its tab.
const LAID_OUT_WAIT: Duration = Duration::from_secs(2);
/// Until it is known whether its program can start at all. (Looking for it ends by itself before that.)
const BEGINS_WAIT: Duration = Duration::from_secs(60);
/// So much of a prompt stands in its tab's title, in bytes.
const TITLE_MAX: usize = 60;

/// The agent that a tab has. **It stands here before anybody else knows of it,** so that no core leaves a tab without one.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Its {
    pub agent: AgentId,
    /// What takes the place of the tab's program once it runs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) next: Option<ChildKey>,
    /// It was at work. If it never was, its harness may not have written its conversation, and that isn't lost then.
    #[serde(default)]
    pub(super) talked: bool,
    /// The name that whoever started it gave it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    key: Option<Line>,
}
/// A conversation on the disk that no agent here is in.
#[derive(Debug, Clone, PartialEq)]
pub struct Old {
    pub harness: HarnessId,
    pub folder: Place,
    pub project: Option<ProjectId>,
    pub began: Option<Wall>,
}
/// Somebody has the agent of a tab start.
#[derive(Clone, PartialEq)]
pub(super) struct Go {
    pub tab: TabId,
    pub agent: AgentId,
    /// Of one that begins. `None`: it goes on as what it was.
    pub new: Option<Box<New>>,
    /// The user does it now.
    pub by_hand: bool,
    /// They, or their script: it has all its flags.
    pub flags: bool,
    pub warned: Vec<ChildKey>,
    pub prompt: Option<Text>,
    pub model: Option<Line>,
    pub size: Option<StartSize>,
    /// It never got to write its conversation, so it begins one.
    pub anew: bool,
    /// Only if it does nothing then.
    pub if_idle: bool,
    /// It was there when this core began, and the user looks at it.
    pub is_back: bool,
}
/// (Without its prompt: this ends in logs.)
impl fmt::Debug for Go {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Go({} in {})", self.agent, self.tab)
    }
}
#[derive(Clone, PartialEq)]
pub(super) struct New {
    harness: HarnessId,
    folder: Place,
    project: Option<ProjectId>,
    by: StartedBy,
    chosen: Chosen,
    title: Option<Title>,
    tools: Vec<Line>,
    talk: Talk,
}
#[derive(Debug, Clone, PartialEq)]
pub struct Going {
    pub(super) go: Go,
    /// Its last program, which ends first. Else its next one is being looked for.
    pub(super) ends: Option<ChildKey>,
}

impl Go {
    pub fn on(cx: &Cx<'_>, tab: TabId, agent: AgentId) -> Self {
        let by_hand = cx.caller.is_user();
        let flags = by_hand || *cx.caller == (Caller::Script {});
        Self { tab, agent, new: None, by_hand, flags, warned: vec![], prompt: None, model: None, size: None, anew: false, if_idle: false, is_back: false }
    }
    /// What it comes to now.
    pub fn wish(&self, cx: &Cx<'_>) -> Result<Wish, Refusal> {
        let sessions = &cx.model.sessions;
        let session = sessions.tab(self.tab)?.session;
        let new = if let Some(new) = &self.new {
            (**new).clone()
        } else {
            let its = harness::started(cx.model, self.agent).zip(policy::origin(cx.model, &self.agent));
            let (its, origin) = its.ok_or_else(|| Refusal::new(ErrorCode::Gone, "Nothing ever ran here that could go on. Start another agent."))?;
            let talk = its.conversation.clone().filter(|_| !self.anew).map_or(Talk::New, |conversation| Talk::GoesOn { conversation, began: None });
            New { harness: its.harness.clone(), folder: its.folder.clone(), project: origin.project, by: origin.by.clone(), chosen: its.chosen.clone(), title: None, tools: vec![], talk }
        };
        let said = if let Some(StartSize::Pane(grid)) = self.size { Some(grid) } else { None };
        let pane = sessions.layout(session)?.pane_of(self.tab);
        let size = terminal::size_for(cx.model, cx.link(), said, pane, None).size;
        let mut chosen = new.chosen;
        chosen.model = self.model.clone().or(chosen.model);
        Ok(Wish {
            agent: self.agent,
            owner: Owner::Tab(self.tab),
            session: Some(session),
            harness: new.harness,
            by: new.by,
            by_hand: self.by_hand,
            unwatched: !self.flags,
            warned: self.warned.clone(),
            project: new.project,
            folder: new.folder,
            placement: Placement::Host,
            title: new.title,
            talk: new.talk,
            chosen,
            prompt: self.prompt.clone(),
            tools: new.tools,
            size: Some(size),
        })
    }
    fn is_laid_out(&self, cx: &Cx<'_>) -> bool {
        let pane = || cx.model.sessions.layout(cx.model.sessions.tab(self.tab).ok()?.session).ok()?.pane_of(self.tab);
        let shows = cx.link().zip(pane()).is_some_and(|(link, pane)| cx.model.terminal.shows_pane(link, pane));
        self.size != Some(StartSize::NotLaidOut) || shows
    }
    /// The request waits until it runs.
    fn begins(self, cx: &mut Cx<'_>) -> Outcome<AgentStarted> {
        let step = Begins { tab: self.tab, agent: self.agent };
        self.sets_off(cx)?;
        cx.wait(on::word(BEGINS_WAIT), step)
    }
    /// Its program is looked for, if nothing speaks against it already. What comes of that, `Looked` says.
    pub fn sets_off(self, cx: &mut Cx<'_>) -> Result<(), Refusal> {
        let looks = harness::looks(cx, &self.wish(cx)?)?;
        if self.is_laid_out(cx) {
            cx.begin(on::work(looks), Looked(self.clone()))?
        } else {
            cx.begin(on::word(LAID_OUT_WAIT), LaidOut(self.clone()))?
        }
        cx.model.sessions.going.insert(self.agent, Going { go: self, ends: None });
        Ok(())
    }
    /// The same where nobody waits for it.
    pub fn by_itself(self, cx: &mut Cx<'_>) {
        if let Err(why) = self.clone().sets_off(cx) {
            self.refused(cx, &why);
        }
    }
    fn is_on(&self, model: &Model) -> bool {
        model.sessions.going.get(&self.agent).is_some_and(|going| going.go == *self)
    }
    /// Its program and its conversation were looked for. **Whether it does nothing is asked here, in the unit in which its last program is
    /// told to end:** so a turn that began meanwhile wins. `true`: it can start now.
    fn may_start(&self, cx: &mut Cx<'_>, saw: &Saw) -> Result<bool, Refusal> {
        if self.if_idle && !again::is_idle(cx.model, self.agent) {
            return Err(Refusal::new(ErrorCode::Busy, "It is at work again."));
        }
        let ends = harness::restarts(cx, &self.wish(cx)?, saw)?;
        if ends.is_some() {
            cx.model.sessions.going.change(&self.agent).expect("it is on").ends = ends;
        }
        Ok(ends.is_none())
    }
    /// The conversation isn't there, and it never was: then it begins one.
    fn has_to_begin_anew(&self, saw: &Saw, model: &Model) -> bool {
        let is_missing = saw.conversation.as_ref().is_some_and(|found| found.them.is_empty() && found.whole.is_ok());
        is_missing && self.new.is_none() && !self.anew && its(model, self.tab).is_some_and(|its| !its.talked)
    }
    /// It starts, in this unit or not at all.
    pub fn starts(&self, cx: &mut Cx<'_>, saw: &Saw) -> Result<harness::Begun, Refusal> {
        let wish = self.wish(cx)?;
        let begun = harness::start(cx, &wish, saw)?;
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
        if let Some(prompt) = begun.prompt.clone() {
            sessions.first.insert(self.agent, prompt);
        }
        if is_first {
            terminal::shows(cx, self.tab, Some(begun.child), false);
        }
        Ok(begun)
    }
    /// Nothing comes of it, or not now. What waits for the agent to be idle goes on waiting if it was only at work, or something was
    /// another one by then. Whatever else speaks against it stays so, and is said once.
    pub fn refused(&self, cx: &mut Cx<'_>, why: &Refusal) {
        let sessions = &mut cx.model.sessions;
        sessions.going.remove(&self.agent);
        let is_queued = sessions.later.get(&self.agent).is_some();
        match why.code() {
            ErrorCode::Busy | ErrorCode::Stale if is_queued => return again::not_now(cx, self.agent),
            ErrorCode::Stale if self.clone().sets_off(cx).is_ok() => return,
            // (the holder isn't there yet, for example)
            ErrorCode::Busy if self.is_back => _ = cx.model.sessions.resting.insert(self.tab, true),
            _ => {}
        }
        cx.model.sessions.later.remove(&self.agent);
        cx.end(&Err(why.clone()), |step: &Begins| step.agent == self.agent);
        fell(cx, self.tab, why);
    }
}
/// A start came to nothing: a tab in which nothing ever was goes with it, and with it the session that was made for it. **Nothing else
/// changes:** whatever became of other tabs meanwhile stays.
fn fell(cx: &mut Cx<'_>, tab: TabId, why: &Refusal) {
    let sessions = &cx.model.sessions;
    let Ok(row) = sessions.tab(tab) else { return };
    let Some(its) = &row.agent else { return };
    let was_there = row.child.is_some() || its.next.is_some() || harness::started(cx.model, its.agent).is_some() || sessions.typed.get(&tab).is_some();
    let (session, stays) = (row.session, row.stays);
    let is_alone = sessions.layout(session).is_ok_and(|layout| layout.tabs.len() == 1);
    if was_there || stays && !is_alone {
        cx.model.sessions.why.insert(tab, Line::cleaned(why.message()));
        return;
    }
    let closes = Closes { tabs: vec![tab], session: stays.then_some(session), comments: None, after: cx.unit() };
    if let Err(why) = change(cx, session, Change::Close(closes)) {
        cx.model.sessions.why.insert(tab, Line::cleaned(why.message()));
    }
}
pub(super) fn its(model: &Model, tab: TabId) -> Option<&Its> {
    model.sessions.tab(tab).ok()?.agent.as_ref()
}
/// Whether somebody is told of this tab. One that is starting `activity` doesn't know yet, so other agents aren't told of it.
pub(super) fn may_see(see: &See<'_>, tab: TabId) -> bool {
    see.model.sessions.tabs.get(&tab).and_then(|tab| tab.agent.as_ref()).is_none_or(|its| activity::is_shown(see, its.agent))
}
pub(super) fn tab_of(model: &Model, agent: AgentId) -> Option<TabId> {
    model.sessions.tabs.iter().find(|(_, tab)| tab.agent.as_ref().is_some_and(|its| its.agent == agent)).map(|(id, _)| *id)
}
pub(super) fn named(cx: &Cx<'_>, agent: AgentId) -> Result<TabId, Refusal> {
    tab_of(cx.model, agent).ok_or_else(|| Refusal::new(ErrorCode::Unsupported, "It isn't in a tab, so whoever started it has to do that."))
}
/// Its program runs, or can, or is on its way.
pub(super) fn is_at_it(model: &Model, agent: AgentId) -> Result<(), Refusal> {
    let next = tab_of(model, agent).and_then(|tab| its(model, tab)?.next);
    let child = harness::started(model, agent).map(|its| its.child);
    if model.sessions.going.get(&agent).is_some() || next.is_some() {
        Err(Refusal::new(ErrorCode::Busy, "It is starting already."))
    } else if child.is_some_and(|child| launch::may_run(model, child) == MayRun::Yes) {
        Err(Refusal::new(ErrorCode::StillRunning, "It still runs. Send it a message with `agent.send`."))
    } else {
        Ok(())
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
    fn given_up(self, cx: &mut Cx<'_>, why: GivenUp) {
        self.0.refused(cx, &why.into());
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
        if !self.0.is_on(cx.model) {
            return Ok(Done {}.into());
        }
        let saw = match came {
            Ok(saw) => saw,
            Err(why) => {
                self.0.refused(cx, &why);
                return Ok(Done {}.into());
            }
        };
        let go = self.0;
        if go.has_to_begin_anew(&saw, cx.model) {
            Go { anew: true, ..go }.by_itself(cx);
            return Ok(Done {}.into());
        }
        match go.may_start(cx, &saw) {
            Ok(true) => {
                let begun = go.starts(cx, &saw)?;
                cx.end(&Ok((begun.child, begun.warnings)), |step: &Begins| step.agent == go.agent);
            }
            Ok(false) => {}
            Err(why) => go.refused(cx, &why),
        }
        Ok(Done {}.into())
    }
    fn given_up(self, cx: &mut Cx<'_>, why: GivenUp) {
        self.0.refused(cx, &why.into());
    }
}
impl Unasked for Looked {
    fn still(&self, cx: &Cx<'_>) -> bool {
        self.0.is_on(cx.model)
    }
}

/// Its program begins, or it won't.
#[derive(Debug, Clone, PartialEq)]
struct Begins {
    tab: TabId,
    agent: AgentId,
}
impl Step for Begins {
    type Came = Result<(ChildKey, Vec<Line>), Refusal>;
    type Reply = AgentStarted;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Self::Came, Refusal>) -> Outcome<AgentStarted> {
        let (child, warnings) = came??;
        cx.wait(on::word(launch::WAIT), Runs { begins: self, child, warnings })
    }
    /// (If whoever asked is only gone, it goes on: its tab is there.)
    fn given_up(self, cx: &mut Cx<'_>, why: GivenUp) {
        let going = cx.model.sessions.going.get(&self.agent).map(|going| going.go.clone());
        if let Some(go) = going.filter(|_| why == GivenUp::Refused) {
            go.refused(cx, &why.into());
        }
    }
}
/// It runs, or never did. If nobody can tell yet, it is starting, and that is the answer.
#[derive(Debug, Clone, PartialEq)]
struct Runs {
    begins: Begins,
    child: ChildKey,
    warnings: Vec<Line>,
}
impl Step for Runs {
    type Came = Result<(), Refusal>;
    type Reply = AgentStarted;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Self::Came, Refusal>) -> Outcome<AgentStarted> {
        came.unwrap_or(Ok(()))?;
        let Begins { tab, agent } = self.begins;
        let warnings = Some(self.warnings).filter(|all| !all.is_empty());
        Ok(AgentStarted { warnings, already_running: None, ..is_there(cx, tab, agent)? }.into())
    }
}
fn is_there(cx: &Cx<'_>, tab: TabId, agent: AgentId) -> Result<AgentStarted, Refusal> {
    let session = cx.model.sessions.tab(tab)?.session;
    let conversation = harness::started(cx.model, agent).and_then(|its| its.conversation.clone());
    Ok(AgentStarted { agent, tab: Some(tab), session: Some(session), conversation, already_running: Some(true), warnings: None })
}

// ---- the commands

/// Where a new one is to be.
struct Where {
    session: Option<SessionId>,
    open: OpenIn,
    at: Reach,
}
impl Where {
    fn of(cx: &Cx<'_>, session: Option<SessionId>, project: Option<ProjectId>) -> Result<Self, Refusal> {
        let open = match (session, project) {
            (Some(session), _) => cx.model.sessions.session(session)?.works_in().cloned().ok_or_else(|| not_now("This session has no folder in which an agent could work."))?,
            (None, Some(project)) => {
                workspace::is_listed(cx.model, project)?;
                OpenIn { folder: workspace::folder_of(cx.model, project)?.clone(), project: Some(project), alone: false }
            }
            (None, None) => OpenIn { folder: workspace::chats(cx.model).cloned().ok_or_else(|| not_now("Deckhand doesn't know yet where chats run."))?, project: None, alone: true },
        };
        let is_own = session.is_some() && session == own_session(cx);
        let own = if let Caller::Agent { agent, .. } = cx.caller { policy::origin(cx.model, agent).and_then(|origin| origin.project) } else { None };
        let at = if is_own { Reach::OwnSession } else { policy::between(cx.model, own, open.project) };
        Ok(Self { session, open, at })
    }
    /// The folder that somebody names there. Outside of it is anywhere.
    fn within(mut self, cx: &Cx<'_>, folder: Option<&deckhand_protocol::text::FileArg>) -> Result<Self, Refusal> {
        if let Some(folder) = folder {
            let folder = cx.place(folder, Some(&self.open.folder))?;
            if self.open.folder != folder && self.open.folder.way_to(&folder).is_none() {
                self.at = self.at.max(Reach::AllLocal);
            }
            self.open.folder = folder;
        }
        Ok(self)
    }
    /// The tab, and its session if that is new.
    fn makes(&self, cx: &mut Cx<'_>, title: Line, its: Its) -> Result<TabId, Refusal> {
        let session = self.session.unwrap_or_else(|| {
            let session = begin(cx, false);
            works_in(cx, session, self.open.clone());
            session
        });
        if cx.model.sessions.session(session)?.is_atlas() && !cx.caller.is_user() {
            return Err(Refusal::new(ErrorCode::UserOnly, "Only the user opens a tab beside Atlas."));
        }
        let front = if cx.caller.is_user() { Front::Keys } else { Front::Behind };
        let tab = cx.new_id();
        let row = Tab { session, title, child: None, kind: Kind::Agent, stays: self.session.is_none(), agent: Some(its) };
        change(cx, session, Change::New { tab, row, to: To::Side(Side::Main), front, preview: false })?;
        Ok(tab)
    }
}
/// As whom it is started, and what it may at most.
fn started_by(cx: &Cx<'_>, at: Reach, asked: Option<deckhand_protocol::policy::Bounds>) -> Result<StartedBy, Refusal> {
    match cx.caller {
        Caller::Agent { agent, role } => Ok(StartedBy::Agent { agent: *agent, place: at, beside: true, for_job: *role == AgentRole::Job, asked: asked.map(Box::new) }),
        _ if asked.is_some() => Err(Refusal::new(ErrorCode::CantNarrow, "Only an agent gives another one less than it has. What the user's agents may is set in Settings.")),
        _ => Ok(StartedBy::User { role: AgentRole::TabAgent }),
    }
}
fn whereto(it: &AgentStart, cx: &Cx<'_>) -> Result<Where, Refusal> {
    let at = match &it.place {
        // (its harness spawns it itself: W4-J)
        AgentPlace::Child(_) => return Err(Refusal::new(ErrorCode::Unsupported, "This Deckhand starts agents only in tabs yet. Give it a place of its own.")),
        AgentPlace::Tab(tab) => Where::of(cx, Some(meant(cx, tab.session)?), None),
        AgentPlace::Session(session) => Where::of(cx, None, session.project),
    };
    at?.within(cx, it.folder.as_ref())
}
/// The one that whoever asks calls so.
fn there(it: &AgentStart, cx: &Cx<'_>) -> Option<(TabId, AgentId)> {
    let key = it.key.as_ref()?;
    let own = if let Caller::Agent { agent, .. } = cx.caller { Some(agent) } else { None };
    let is_mine = |agent: &AgentId, go: Option<&New>| {
        let by = go.map(|new| &new.by).or(policy::origin(cx.model, agent).map(|origin| &origin.by));
        by.is_some_and(|by| if let StartedBy::Agent { agent, .. } = by { Some(agent) == own } else { own.is_none() })
    };
    let mut all = cx.model.sessions.tabs.iter().filter_map(|(tab, row)| Some((*tab, row.agent.as_ref()?)));
    let found = all.find(|(_, its)| {
        let new = cx.model.sessions.going.get(&its.agent).and_then(|going| going.go.new.as_deref());
        its.key.as_ref() == Some(key) && is_mine(&its.agent, new) && is_at_it(cx.model, its.agent).is_err()
    });
    found.map(|(tab, its)| (tab, its.agent))
}
impl Handle for AgentStart {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        activity::flags_are_the_users(self, cx.caller)?;
        Ok(Target::new(whereto(self, cx)?.at, Is::NewAgent { beside: true, started: false, other_account: false }))
    }
    // (`use_default_for_now` and `launch_revision` are about what a project chose: H3 has that, and reads them)
    fn run(self, cx: &mut Cx<'_>) -> Outcome<AgentStarted> {
        if let Some((tab, agent)) = there(&self, cx) {
            return Ok(is_there(cx, tab, agent)?.into());
        }
        let at = whereto(&self, cx)?;
        let by = started_by(cx, at.at, self.rights)?;
        let words = self.title.clone().or_else(|| Some(Line::cleaned(self.prompt.as_ref()?.as_str()).cut(TITLE_MAX))).filter(|title| !title.as_str().is_empty());
        let title = words.clone().map(|text| Title { text: Words::new(text.as_str()), by_user: self.title.is_some() && cx.caller.is_user() });
        let agent = cx.new_id();
        let shown = words.unwrap_or_else(|| Line::cleaned(self.harness.as_str()));
        let tab = at.makes(cx, shown, Its { agent, next: None, talked: false, key: self.key })?;
        let chosen = Chosen { profile: self.profile, model: self.model, thinking: self.thinking, account: self.account, flags: self.flags.unwrap_or_default() };
        let new = New { harness: self.harness, folder: at.open.folder, project: at.open.project, by, chosen, title, tools: self.required_tools.unwrap_or_default(), talk: Talk::New };
        Go { new: Some(Box::new(new)), prompt: self.prompt, size: self.size, ..Go::on(cx, tab, agent) }.begins(cx)
    }
}

/// What goes on.
enum Which {
    /// It is in a tab here, and stays there.
    There(TabId, AgentId),
    Old(ConversationId, Old, Where),
}
fn which(it: &AgentResume, cx: &Cx<'_>) -> Result<Which, Refusal> {
    let it = match &it.what {
        Ended::Agent(it) => return activity::find(&cx.see(), it.agent).and_then(|agent| Ok(Which::There(named(cx, agent)?, agent))),
        Ended::Conversation(it) => it,
    };
    let has_it = |(tab, row): (&TabId, &Tab)| {
        let agent = row.agent.as_ref()?.agent;
        let is_in_it = harness::started(cx.model, agent)?.conversation.as_ref() == Some(&it.conversation);
        (is_in_it && activity::is_shown(&cx.see(), agent)).then_some(Which::There(*tab, agent))
    };
    if let Some(there) = cx.model.sessions.tabs.iter().find_map(has_it) {
        return Ok(there);
    }
    let old = cx.model.sessions.old.get(&it.conversation).cloned().ok_or_else(|| Refusal::new(ErrorCode::NotFound, "Deckhand knows no such conversation."))?;
    let at = Where::of(cx, it.session, old.project.filter(|_| it.session.is_none()));
    // (one of a project that isn't in the list any more, or of none, has its folder all the same)
    let alone = || Ok::<_, Refusal>(Where { session: None, open: OpenIn { folder: old.folder.clone(), project: None, alone: true }, at: Reach::AllLocal });
    let at = if it.session.is_none() { at.or_else(|_: Refusal| alone())? } else { at? };
    Ok(Which::Old(it.conversation.clone(), old, at))
}
fn go_of(it: &AgentResume, cx: &Cx<'_>, tab: TabId, agent: AgentId) -> Go {
    Go { prompt: it.prompt.clone(), model: it.model.clone(), size: it.size, ..Go::on(cx, tab, agent) }
}
/// **A prompt for an agent that goes on is a message to it,** so whatever refuses that refuses this: that the user muted it, or that
/// it is Atlas on Strict. (What the user is asked, the row of `agent.resume` says.)
fn may_tell(cx: &Cx<'_>, agent: AgentId) -> Result<(), Refusal> {
    let about = activity::target(&cx.see(), agent);
    if let Verdict::Refuse(why) = decide(cx.caller.asker(&Given(cx.model)), CommandName::AgentSend, &about) { Err(why) } else { Ok(()) }
}
impl Handle for AgentResume {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        let target = match which(self, cx)? {
            Which::There(tab, agent) => {
                if is_atlas(cx.model, tab) && !cx.caller.is_user() {
                    return Err(Refusal::new(ErrorCode::UserOnly, "Only the user has Atlas go on."));
                }
                if self.prompt.is_some() && matches!(cx.caller, Caller::Agent { .. }) {
                    may_tell(cx, agent)?;
                }
                // (it opens no tab)
                activity::goes_on(&cx.see(), agent, false)
            }
            Which::Old(_, _, at) => {
                let other_account = matches!(&self.what, Ended::Conversation(it) if it.account.is_some());
                Target::new(at.at, Is::NewAgent { beside: true, started: false, other_account })
            }
        };
        Ok(Target { harmless: self.prompt.is_none(), ..target })
    }
    fn warns(&self, cx: &Cx<'_>) -> Option<Warning> {
        let Ok(Which::There(tab, agent)) = which(self, cx) else { return None };
        harness::warns(cx.model, &go_of(self, cx, tab, agent).wish(cx).ok()?)
    }
    fn asks(&self, cx: &Cx<'_>) -> String {
        let who = match which(self, cx) {
            Ok(Which::There(_, agent)) => agent.to_string(),
            Ok(Which::Old(conversation, ..)) => conversation.to_string(),
            Err(_) => return CommandName::AgentResume.about().into(),
        };
        self.prompt.as_ref().map_or_else(|| format!("Have {who} go on."), |prompt| format!("Have {who} go on, and tell it: {}", prompt.as_str()))
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<AgentStarted> {
        if self.pick_model == Some(true) {
            return Err(Refusal::new(ErrorCode::Unsupported, "This Deckhand can't open its model chooser yet. Name the `model`."));
        }
        match which(&self, cx)? {
            Which::There(tab, agent) => {
                is_at_it(cx.model, agent)?;
                let go = go_of(&self, cx, tab, agent);
                let warned = harness::agreed(cx.model, &go.wish(cx)?);
                Go { warned, ..go }.begins(cx)
            }
            Which::Old(conversation, old, at) => {
                let by = started_by(cx, at.at, None)?;
                let agent = cx.new_id();
                let tab = at.makes(cx, Line::cleaned(old.harness.as_str()), Its { agent, next: None, talked: true, key: None })?;
                let account = if let Ended::Conversation(it) = &self.what { it.account.clone() } else { None };
                let talk = Talk::GoesOn { conversation, began: old.began };
                let new = New { harness: old.harness, folder: old.folder, project: at.open.project, by, chosen: Chosen { account, ..Chosen::default() }, title: None, tools: vec![], talk };
                Go { new: Some(Box::new(new)), ..go_of(&self, cx, tab, agent) }.begins(cx)
            }
        }
    }
}
pub(super) fn is_atlas(model: &Model, tab: TabId) -> bool {
    model.sessions.tab(tab).is_ok_and(|tab| model.sessions.session(tab.session).is_ok_and(|session| session.is_atlas()))
}

/// What an agent does that ends with its program. The user agrees to that for this very program.
pub(super) fn loses(model: &Model, agent: AgentId) -> Option<Warning> {
    let words = match activity::does(model, agent)?.0 {
        ActivityState::Working(_) => "is at work, and that ends.",
        ActivityState::NeedsUser(_) => "waits for your answer, and that ends.",
        ActivityState::WaitingOnBackground(_) => "still has something running in the background, and that ends.",
        ActivityState::Unknown(_) => "may be at work: Deckhand can't tell.",
        ActivityState::NotStarted(_) | ActivityState::Parked(_) | ActivityState::Idle(_) | ActivityState::Exited(_) => return None,
    };
    let child = harness::started(model, agent).map(|its| its.child.get());
    let title = tab_of(model, agent).and_then(|tab| Some(model.sessions.tab(tab).ok()?.title.clone()));
    let title = title.map_or_else(|| agent.to_string(), |title| title.as_str().into());
    Some(Warning::new(&(agent, child), format!("{title} {words}")))
}
/// As with `tab.close`: whoever runs in a session leaves what stands beside them there to the user, and Atlas everybody does. `is_own`:
/// they started it.
pub(super) fn is_theirs_to_end(cx: &Cx<'_>, tab: Option<TabId>, is_own: bool) -> Result<(), Refusal> {
    cx.not_itself(tab, None)?;
    let is_beside = tab.and_then(|tab| Some(cx.model.sessions.tab(tab).ok()?.session)).is_some_and(|session| own_session(cx) == Some(session));
    if !cx.caller.is_user() && (is_beside && !is_own || tab.is_some_and(|tab| is_atlas(cx.model, tab))) {
        return Err(Refusal::new(ErrorCode::UserOnly, "Only the user does that with this one."));
    }
    Ok(())
}
impl Handle for AgentStop {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        let agent = activity::find(&cx.see(), self.agent)?;
        let target = activity::target(&cx.see(), agent);
        let is_own = matches!(target.is, Is::Agent { started: true, .. });
        is_theirs_to_end(cx, tab_of(cx.model, agent), is_own)?;
        Ok(target)
    }
    /// (Whoever started it knows what they end.)
    fn warns(&self, cx: &Cx<'_>) -> Option<Warning> {
        let agent = activity::find(&cx.see(), self.agent).ok()?;
        let is_own = matches!(activity::target(&cx.see(), agent).is, Is::Agent { started: true, .. });
        loses(cx.model, agent).filter(|_| !is_own)
    }
    fn asks(&self, cx: &Cx<'_>) -> String {
        activity::find(&cx.see(), self.agent).map_or_else(|_| CommandName::AgentStop.about().into(), |agent| format!("End {agent}."))
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let agent = activity::find(&cx.see(), self.agent)?;
        let tab = tab_of(cx.model, agent);
        let sessions = &mut cx.model.sessions;
        sessions.later.remove(&agent);
        sessions.first.remove(&agent);
        let going = sessions.going.remove(&agent);
        let next = tab.and_then(|tab| its(cx.model, tab)?.next);
        let runs = harness::started(cx.model, agent).map(|its| its.child);
        let first = tab.and_then(|tab| cx.model.sessions.tab(tab).ok()?.child());
        let mut all: Vec<_> = [runs, next, first].into_iter().flatten().filter(|child| launch::may_run(cx.model, *child) != MayRun::No).collect();
        all.dedup();
        if all.is_empty() && going.is_none() {
            return Err(Refusal::new(ErrorCode::AlreadyDone, "It has ended already."));
        }
        activity::stops(cx, agent, cx.caller.clone());
        all.into_iter().for_each(|child| launch::end(cx, child));
        Ok(Done {}.into())
    }
}

// ---- what happens to it

pub(super) fn hear(cx: &mut Cx<'_>, news: &model::News) {
    match news {
        model::News::Launches(launch::News::Runs { child, owner: Owner::Tab(tab), .. }) => {
            cx.end(&Ok(()), |step: &Runs| step.child == *child);
            runs(cx, *tab, *child);
        }
        model::News::Launches(launch::News::Failed { child, owner: Owner::Tab(tab), why }) => {
            cx.end(&Err(why.clone()), |step: &Runs| step.child == *child);
            let Some(row) = cx.model.sessions.tabs.change(tab) else { return };
            let Some(its) = &mut row.agent else { return };
            if its.next == Some(*child) {
                its.next = None;
            } else if row.child == Some(child.get()) {
                row.child = None;
            } else {
                return;
            }
            fell(cx, *tab, why);
        }
        model::News::Terminals(terminal::News::Attached { .. }) => looks_again(cx),
        // (with an end that somebody saw it has ended here, and stays so. Else the machine went, or the holder)
        model::News::Launches(launch::News::Over { owner: Owner::Tab(tab), exit: Some(_), .. }) => _ = cx.model.sessions.resting.remove(tab),
        model::News::Launches(launch::News::Gone(child)) => {
            // (its last program is surely gone, so everything is looked for anew)
            let next = cx.model.sessions.going.iter().find(|(_, going)| going.ends == Some(*child)).map(|(_, going)| Go { if_idle: false, ..going.go.clone() });
            next.into_iter().for_each(|go| go.by_itself(cx));
            looks_again(cx);
        }
        model::News::Terminals(terminal::News::Typed { child, by }) if by.is_user() => {
            let has = |tab: &Tab| tab.child() == Some(*child) || tab.agent.as_ref().is_some_and(|its| its.next == Some(*child));
            let Some((tab, agent)) = cx.model.sessions.tabs.iter().find_map(|(id, tab)| has(tab).then_some((*id, tab.agent.as_ref()?.agent))) else { return };
            if harness::started(cx.model, agent).is_none() {
                cx.model.sessions.typed.insert(tab, ());
            }
            if policy::origin(cx.model, &agent).is_some_and(|origin| matches!(origin.by, StartedBy::Agent { .. })) {
                activity::taken_over(cx, agent);
            }
        }
        model::News::Terminals(terminal::News::Panes(link)) => {
            // (each looks itself whether it is its own pane)
            let is_there =
                |go: &Go| cx.model.sessions.tab(go.tab).ok().and_then(|tab| cx.model.sessions.layout(tab.session).ok()?.pane_of(go.tab)).is_some_and(|pane| cx.model.terminal.shows_pane(*link, pane));
            let laid_out: Vec<_> = cx.waiting::<LaidOut>().filter(|step| is_there(&step.0)).map(|step| step.0.tab).collect();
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
/// The tab goes, and all that is its agent's.
pub(super) fn let_go(cx: &mut Cx<'_>, tab: TabId) {
    let Some(row) = cx.model.sessions.tabs.get(&tab).filter(|row| row.agent.is_some()).cloned() else { return };
    let its = row.agent.as_ref().expect("just seen");
    let sessions = &mut cx.model.sessions;
    sessions.going.remove(&its.agent);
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

/// What the one before had. A tab whose agent it never got to start goes: nobody else knows of it.
pub(super) fn begins(cx: &mut Cx<'_>) {
    let folders: Vec<_> = cx.model.sessions.sessions.iter().filter_map(|(id, row)| Some((*id, row.works_in.clone()?))).collect();
    folders.into_iter().for_each(|(session, folder)| workspace::works_in(cx, session, Some(folder)));
    let all: Vec<_> = cx.model.sessions.tabs.iter().filter_map(|(tab, row)| Some((*tab, row.agent.as_ref()?.agent))).collect();
    for (tab, agent) in all {
        if !activity::is_there(cx.model, agent) {
            fell(cx, tab, &Refusal::new(ErrorCode::Interrupted, "Deckhand ended before it was started."));
        } else if !is_atlas(cx.model, tab) {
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
    for tab in tabs {
        cx.model.sessions.resting.insert(tab, true);
        comes_back(cx, tab);
    }
}
fn looks_again(cx: &mut Cx<'_>) {
    let looked: Vec<_> = cx.model.sessions.resting.iter().filter(|(_, looked)| **looked).map(|(tab, _)| *tab).collect();
    looked.into_iter().for_each(|tab| comes_back(cx, tab));
}
/// (Whether the last one still runs, the holder says. Then this comes once more, if there is anything to do.)
fn comes_back(cx: &mut Cx<'_>, tab: TabId) {
    let Some(agent) = its(cx.model, tab).map(|its| its.agent).filter(|agent| is_at_it(cx.model, *agent).is_ok()) else { return };
    cx.model.sessions.resting.remove(&tab);
    Go { by_hand: false, flags: false, is_back: true, ..Go::on(cx, tab, agent) }.by_itself(cx);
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
    for tab in tabs {
        if let Some(agent) = its(cx.model, tab).map(|its| its.agent).filter(|agent| is_at_it(cx.model, *agent).is_ok()) {
            Go::on(cx, tab, agent).by_itself(cx);
        }
    }
}

pub(super) fn shown(model: &Model, tab: TabId, its: &Its) -> AgentTab {
    let sessions = &model.sessions;
    let banner = sessions.why.get(&tab).map(|why| Banner { kind: BannerKind::NotStarted, text: why.clone(), until: None });
    let need = sessions.later.get(&its.agent).and_then(|later| Some(AgentNeed { offer: later.offer?, restart: later.restarts, state: NeedState::Queued, runs: None }));
    AgentTab { agent: its.agent, needs: need.map(|need| vec![need]), held: None, held_why: None, panels: None, action_items: None, todos: None, banner, waiting_mail: None }
}
pub(super) fn check(model: &Model) {
    let sessions = &model.sessions;
    let mut all = std::collections::BTreeSet::new();
    for (tab, row) in sessions.tabs.iter() {
        let Some(its) = &row.agent else { continue };
        assert!(row.kind == Kind::Agent && all.insert(its.agent), "{tab} has an agent that isn't its own");
        assert!(activity::in_tab(model, *tab).is_none_or(|agent| agent == its.agent), "{tab} has another agent than `activity` says");
        assert!(its.next.is_none() || row.child.is_some(), "{tab} has a second program and no first one");
        let is_starting = sessions.going.get(&its.agent).is_some();
        assert!(!is_starting || its.next.is_none(), "{} starts twice", its.agent);
        assert!(activity::is_there(model, its.agent) || is_starting || sessions.sessions.get(&row.session).is_none(), "nobody knows the agent of {tab}, and nobody starts it");
    }
    assert!(sessions.going.iter().all(|(agent, going)| all.contains(agent) && going.go.agent == *agent), "an agent starts without a tab");
}
