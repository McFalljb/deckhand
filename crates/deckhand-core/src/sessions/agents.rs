//! The agents in the tabs, and those that agents start for a result: what is written down of each, and the commands that start, resume and
//! end one. What a start is stands in `start`.
//!
//! **Not shown is not there:** whoever names an agent or a tab gets it by `find` or `tab`, and hears of one that they aren't shown only
//! that there is none, before anything else is looked at.

use std::time::Duration;

use deckhand_files::secrets;
use deckhand_holder_wire::ChildKey;
use deckhand_protocol::{
    activity::{ActivityState, Exit},
    agent::AgentRef,
    authority::{Is, Target, Verdict, decide},
    caller::{AgentRole, Caller, Placement},
    command::{
        CommandName,
        agents::{AgentPlace, AgentResume, AgentStart, AgentStarted, AgentStop, Ended, EndedConversation},
        desk::Done,
    },
    error::{ErrorCode, Refusal},
    id::{AgentId, ConversationId, ProjectId, SessionId, TabId},
    policy::Reach,
    text::{FileArg, Line},
    view::{AgentNeed, AgentTab, Banner, BannerKind, NeedState},
};
use serde::{Deserialize, Serialize};

use super::{
    Change, Front, Kind, Later, Sessions, Side, Tab, To, again, begin, change, children, history,
    membership::not_now,
    no_session, no_tab,
    panes::{meant, own_session},
    start::{Start, cancelled, drops, fell, is_at_it, is_starting, is_there, may_tell, plain},
    works_in,
};
use crate::{
    activity::{self, Title},
    engine::{
        Cx, Handle, Outcome, Step, Warning,
        io::{
            Effect, Outside, Pool, Work,
            files::{self as file, SignIn},
        },
        on,
        tokens::Given,
    },
    harness::{self, Chosen, Talk, Wish},
    launch::{self, Owner},
    limits::PEER_TABS_MAX,
    model::{
        Model,
        place::{Place, Words},
    },
    policy::{self, StartedBy},
    views::See,
    workspace::{self, Bounds, For, OpenIn},
};

/// So much of a prompt stands in its tab's title, in bytes.
const TITLE_MAX: usize = 60;

/// The agent that a tab has, or one that another agent started for a result (`Child`). **It stands here before anybody else knows of it,** so that no core leaves a tab without one.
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
    pub(super) key: Option<Line>,
    /// The agent whose name for it that is. Without one it is that of the user and their programs, who have one list.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) whose: Option<AgentId>,
}
impl Its {
    /// A tab agent with no pending replacement or user key.
    pub fn of(agent: AgentId) -> Self {
        Self { agent, next: None, talked: false, key: None, whose: None }
    }
}
pub(super) fn its(model: &Model, tab: TabId) -> Option<&Its> {
    model[Sessions].tab(tab).ok()?.agent.as_ref()
}
/// The same of an agent, wherever it is. `None`: it is neither in a tab nor another agent's.
pub(super) fn its_of(model: &Model, agent: AgentId) -> Option<&Its> {
    let child = || model[Sessions].children.get(&agent).map(|child| &child.its);
    tab_of(model, agent).and_then(|tab| its(model, tab)).or_else(child)
}
/// Whether somebody is told of this tab. One that is starting `activity` doesn't know yet, so other agents aren't told of it.
pub(super) fn may_see(see: &See<'_>, tab: TabId) -> bool {
    let Some(row) = see.model[Sessions].tabs.get(&tab) else { return true };
    // Setup owns the whole session, even if the window opened another tab beside it.
    if !matches!(see.who, Caller::UserHere {})
        && let Some(install) = harness::installer(see.model)
        && see.model[Sessions].tabs.get(&install.tab).is_some_and(|it| it.session == row.session)
    {
        return false;
    }
    row.agent.as_ref().map_or_else(|| !is_atlas(see.model, tab) || may_see_atlas(see), |its| activity::is_shown(see, its.agent))
}
/// A session is there for whoever may see one of its tabs, if it has any.
pub(crate) fn may_see_session(see: &See<'_>, session: SessionId) -> bool {
    let sessions = &see.model[Sessions];
    let is_there = || !sessions.session(session).is_ok_and(|session| session.is_atlas()) || may_see_atlas(see);
    sessions.layout(session).is_ok_and(|layout| if layout.tabs.is_empty() { is_there() } else { layout.tabs.iter().any(|it| may_see(see, it.tab)) })
}
/// Atlas is there for those who may write to it, as `activity` has it of its agent: also while it has none.
fn may_see_atlas(see: &See<'_>) -> bool {
    let is_another = matches!(see.who, Caller::Agent { role, .. } if *role != AgentRole::Atlas);
    let atlas = Target::new(Reach::AllLocal, Is::Agent { started: false, taken_over: false, muted: false, other_account: false, atlas: true });
    !is_another || !matches!(decide(see.who.asker(&Given(see.model)), CommandName::AgentSend, &atlas), Verdict::Refuse(_))
}
/// The tab that somebody names.
pub(super) fn tab<'a>(cx: &'a Cx<'_>, tab: TabId) -> Result<&'a Tab, Refusal> {
    cx.model[Sessions].tab(tab).and_then(|row| if may_see(&cx.see(), tab) { Ok(row) } else { Err(no_tab(tab)) })
}
/// The agent that somebody names.
pub(super) fn find(cx: &Cx<'_>, which: AgentRef) -> Result<AgentId, Refusal> {
    let agent = activity::find(&cx.see(), which)?;
    if activity::is_shown(&cx.see(), agent) { Ok(agent) } else { Err(activity::no_such_agent()) }
}
pub(super) fn tab_of(model: &Model, agent: AgentId) -> Option<TabId> {
    model[Sessions].tabs.iter().find(|(_, tab)| tab.agent.as_ref().is_some_and(|its| its.agent == agent)).map(|(id, _)| *id)
}
/// It is started here, and nowhere else.
pub(super) fn is_ours(model: &Model, agent: AgentId) -> Result<(), Refusal> {
    let is_ours = tab_of(model, agent).is_some() || model[Sessions].has_child(agent);
    if is_ours { Ok(()) } else { Err(Refusal::new(ErrorCode::Unsupported, "Nobody started it here, so it is only shown.")) }
}

// ---- the commands

/// Where a new one is to be.
pub(super) struct Where {
    pub session: Option<SessionId>,
    pub open: OpenIn,
    pub at: Reach,
    /// Somebody named another folder.
    pub named: Option<Place>,
    /// In a tab. Else it works for whoever starts it.
    pub beside: bool,
}
impl Where {
    fn of(cx: &Cx<'_>, session: Option<SessionId>, project: Option<ProjectId>) -> Result<Self, Refusal> {
        let open = match (session, project) {
            (Some(session), _) if !may_see_session(&cx.see(), session) => return Err(no_session(session)),
            (Some(session), _) => cx.model[Sessions].session(session)?.works_in().cloned().ok_or_else(|| not_now("This session has no folder in which an agent could work."))?,
            (None, Some(project)) => {
                workspace::is_listed(cx.model, project)?;
                OpenIn { folder: workspace::folder_of(cx.model, project)?.clone(), project: Some(project), alone: false }
            }
            (None, None) => OpenIn { folder: workspace::chats(cx.model).cloned().ok_or_else(|| not_now("Deckhand doesn't know yet where chats run."))?, project: None, alone: true },
        };
        let is_own = session.is_some() && session == own_session(cx);
        let own = whose(cx).and_then(|agent| policy::origin(cx.model, &agent)?.project);
        let at = if is_own { Reach::OwnSession } else { policy::between(cx.model, own, open.project) };
        Ok(Self { session, open, at, named: None, beside: true })
    }
    /// The folder that somebody names there, by its path alone. Where that leads a worker sees (`LooksIn`).
    fn within(mut self, cx: &Cx<'_>, folder: Option<&FileArg>) -> Result<Self, Refusal> {
        let folder = folder.map(|folder| cx.place(folder, Some(&self.open.folder))).transpose()?;
        if let Some(folder) = folder.filter(|folder| *folder != self.open.folder) {
            let reached = workspace::reach(cx.model, cx.caller, &folder, For::List)?;
            if self.open.folder.way_to(&folder).is_none() {
                self.at = self.at.max(reached.at);
            }
            self.named = Some(folder);
        }
        Ok(self)
    }
    /// The tab, and its session if that is new.
    fn makes(&self, cx: &mut Cx<'_>, title: Words, its: Its) -> Result<TabId, Refusal> {
        // Count open tabs, including those still starting, before creating either a tab or a session.
        if let Some(owner) = its.whose {
            let peers = cx.model[Sessions].tabs.iter().filter(|(_, tab)| tab.agent.as_ref().and_then(|it| it.whose) == Some(owner));
            if peers.count() >= PEER_TABS_MAX {
                return Err(Refusal::new(ErrorCode::QueueFull, format!("You already have {PEER_TABS_MAX} peer tabs. Close one before opening another.")));
            }
        }
        let session = self.session.unwrap_or_else(|| {
            let session = begin(cx, false);
            cx.model[Sessions].sessions.change(&session).expect("just begun").unkept = true;
            works_in(cx, session, self.open.clone());
            session
        });
        if cx.model[Sessions].session(session)?.is_atlas() && !cx.caller.is_user() {
            return Err(Refusal::new(ErrorCode::UserOnly, "Only the user opens a tab beside Atlas."));
        }
        let front = if cx.caller.is_user() { Front::Keys } else { Front::Behind };
        let tab = cx.new_id();
        let row = Tab { session, title, child: None, kind: Kind::Agent, stays: self.session.is_none(), agent: Some(its) };
        change(cx, session, Change::New { tab, row, to: To::Side(Side::Main), front, preview: false })?;
        if front == Front::Keys {
            super::shown::goes_to(cx, session, Some(Side::Main));
        }
        Ok(tab)
    }
}
/// As whom it is started, and what it may at most.
fn started_by(cx: &Cx<'_>, &Where { at, beside, .. }: &Where) -> StartedBy {
    // (what it may at most, `harness::with_its_profile` adds each time)
    if let Caller::Agent { agent, role } = cx.caller {
        StartedBy::Agent { agent: *agent, place: at, beside, for_job: *role == AgentRole::Job, asked: None }
    } else {
        StartedBy::User { role: AgentRole::TabAgent, asked: None }
    }
}
fn whereto(it: &AgentStart, cx: &Cx<'_>) -> Result<Where, Refusal> {
    children::may_start(cx, whose(cx))?;
    let at = match &it.place {
        AgentPlace::Child(_) => children::beside(cx, whose(cx)),
        AgentPlace::Tab(tab) => Where::of(cx, Some(meant(cx, tab.session)?), None),
        AgentPlace::Session(session) => Where::of(cx, None, session.project),
    };
    at?.within(cx, it.folder.as_ref())
}
pub(super) fn whose(cx: &Cx<'_>) -> Option<AgentId> {
    if let Caller::Agent { agent, .. } = cx.caller { Some(*agent) } else { None }
}
/// The one that whoever asks calls so, if they are shown it. (One that they have just had start is theirs before anybody is.) One that works
/// for them is it also once it has ended, as long as it could go on. (One of the conversation before isn't theirs any more.)
fn there(it: &AgentStart, cx: &Cx<'_>) -> Option<AgentStarted> {
    let sessions = &cx.model[Sessions];
    let is_theirs = |its: &&Its| {
        let is_shown = || activity::is_shown(&cx.see(), its.agent) || !activity::is_there(cx.model, its.agent);
        it.key.is_some() && its.key == it.key && its.whose == whose(cx) && is_shown()
    };
    let works_for_them = |its: &&Its| whose(cx).is_some() && children::starter(cx.model, its.agent) == whose(cx);
    let runs = |its: &&Its| is_at_it(cx.model, its.agent).is_err();
    let children = || sessions.children.iter().map(|(_, child)| &child.its).filter(is_theirs).filter(works_for_them);
    let found = sessions.tabs.iter().filter_map(|(_, tab)| tab.agent.as_ref()).filter(is_theirs).find(runs).or_else(|| children().find(|its| children::runs(cx.model, its.agent)));
    let ended = || children().find(|its| harness::started(cx.model, its.agent).is_some());
    Some(is_there(cx, found.or_else(ended)?.agent, found.is_some()))
}
/// Looks where the folder leads in which somebody wants an agent to work, and whether they may have it there.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct LooksIn {
    pub(super) within: Bounds,
    pub(super) is_here: bool,
}
impl Work for LooksIn {
    type Made = Place;
    const POOL: Pool = Pool::Files;
    const EFFECT: Effect = Effect::Looks;
    const AT_MOST: Duration = Duration::from_secs(20);
    fn work(self, outside: &mut dyn Outside) -> Result<Place, Refusal> {
        let found = self.within.look(outside.files())?;
        let it = found.is.ok_or_else(|| Refusal::new(ErrorCode::NotFound, "There is no such folder."))?;
        if it.kind != file::Kind::Folder {
            return Err(Refusal::new(ErrorCode::WrongKind, "An agent works in a folder, and this isn't one."));
        }
        if !self.is_here && matches!(it.sign_in, SignIn::Is | SignIn::Private) {
            return Err(Refusal::new(ErrorCode::CredentialsFile, "This folder is for keys and passwords, so no agent starts there."));
        }
        Ok(found.real)
    }
}
/// It works where the name really leads, and that is what is written down: whoever has it go on doesn't follow the name again.
#[derive(Debug, Clone, PartialEq)]
struct InFolder {
    it: AgentStart,
    /// For whom it is to work.
    works_for: Option<AgentId>,
    /// The account that it would have had when it was asked for.
    account: Option<Place>,
}
fn account_of(it: &AgentStart, cx: &Cx<'_>, project: Option<ProjectId>) -> Option<Place> {
    harness::account_for(cx.model, &it.harness, project, it.account.as_ref())
}
impl Step for InFolder {
    type Came = Place;
    type Reply = AgentStarted;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Place, Refusal>) -> Outcome<AgentStarted> {
        let (Self { it, account, .. }, folder) = (self, came?);
        if let Some(it) = there(&it, cx) {
            return Ok(it.into());
        }
        let mut at = whereto(&it, cx)?;
        workspace::is_part_of(cx.model, &at.open, &folder)?;
        if account.is_some_and(|was| account_of(&it, cx, at.open.project).is_some_and(|now| now != was)) {
            return Err(harness::another_account());
        }
        at.open.folder = folder;
        begins(it, at, cx)
    }
}
/// Another conversation runs in this one, or it is stopped: whom it wanted before nobody looks for any more.
pub(super) fn looks_no_more(cx: &mut Cx<'_>, starter: AgentId) {
    cx.end_with(&cancelled(), |step: &InFolder| step.works_for == Some(starter));
}
/// Its tab, if it is to have one, and its program.
fn begins(it: AgentStart, at: Where, cx: &mut Cx<'_>) -> Outcome<AgentStarted> {
    let by = started_by(cx, &at);
    // (what is secret is hidden before anything is cut)
    let by_user = it.title.is_some() && cx.caller.is_user();
    let title = match (&it.title, &it.prompt) {
        (Some(title), _) if by_user => Some(Line::cleaned(&secrets::hidden(title.as_str()))),
        (Some(title), _) => Some(Line::cleaned(&secrets::hidden_in_a_prompt(title.as_str()))),
        (None, prompt) => prompt.as_ref().map(|prompt| Line::cleaned(&secrets::hidden_in_a_prompt(prompt.as_str())).cut(TITLE_MAX)),
    };
    let title = title.filter(|title| !title.as_str().is_empty()).map(|title| Title { text: Words::new(title.as_str()), by_user });
    let agent = cx.new_id();
    let shown = title.as_ref().map_or_else(|| Words::new(it.harness.as_str()), |title| title.text.clone());
    let its = Its { agent, next: None, talked: false, key: it.key, whose: whose(cx) };
    let owner = if at.beside {
        Owner::Tab(at.makes(cx, shown, its)?)
    } else {
        let task = it.prompt.clone().ok_or_else(|| Refusal::new(ErrorCode::BadArguments, "It works for a result, so say in the `prompt` what it is to do."))?;
        children::comes(cx, its, task);
        Owner::Agent(agent)
    };
    let (by_hand, placement) = (cx.caller.is_user(), it.placement.unwrap_or(Placement::Host));
    // (`about` has refused flags from anybody else)
    let gives_flags = by_hand || *cx.caller == (Caller::Script {});
    let chosen = Chosen { profile: it.profile, model: it.model, thinking: it.thinking, account: it.account, flags: it.flags.unwrap_or_default(), by_user: false, rights: it.rights.map(Box::new) };
    let tools = it.required_tools.unwrap_or_default();
    let use_default_for_now = it.use_default_for_now == Some(true);
    let new = Wish { by_hand, gives_flags, use_default_for_now, placement, title, chosen, prompt: it.prompt, tools, ..plain(owner, agent, it.harness, by, (at.open.folder, at.open.project)) };
    Start { new: Some(Box::new(new)), size: it.size, ..Start::on(cx, agent) }.for_them(cx)
}
impl Handle<Sessions> for AgentStart {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        activity::flags_are_the_users(self, cx.caller)?;
        let Where { at, beside, open, .. } = whereto(self, cx)?;
        let other_account = harness::is_another_account(cx, &self.harness, open.project, self.account.as_ref())?;
        Ok(Target::new(at, Is::NewAgent { beside, started: false, other_account }))
    }
    fn asks(&self, cx: &Cx<'_>) -> String {
        let project = whereto(self, cx).ok().and_then(|at| at.open.project);
        let what = harness::asks_for(cx.model, &self.harness, project, self.account.as_ref());
        what.map_or_else(|| CommandName::AgentStart.about().into(), |what| format!("Start {what}."))
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<AgentStarted> {
        if let Some(it) = there(&self, cx) {
            return Ok(it.into());
        }
        let at = whereto(&self, cx)?;
        let Some(folder) = &at.named else { return begins(self, at, cx) };
        let within = workspace::bounds(cx.model, cx.caller, folder, For::List)?;
        let (works_for, account) = (whose(cx).filter(|_| !at.beside), account_of(&self, cx, at.open.project));
        cx.wait(on::work(LooksIn { within, is_here: matches!(cx.caller, Caller::UserHere {}) }), InFolder { it: self, works_for, account })
    }
}

/// A previous agent keeps its own rights. An unopened conversation needs a new tab and a new agent, with its starter's bounds.
enum Which {
    Agent(AgentId),
    Old(Box<Old>),
}
struct Old {
    id: ConversationId,
    chat: history::Chat,
    at: Where,
}
fn current_account_name(model: &Model, harness: &deckhand_protocol::text::HarnessId, account: &activity::Account) -> Result<deckhand_protocol::text::AccountName, Refusal> {
    let all = harness::accounts(model, harness)?;
    let one = all.into_iter().find(|it| it.folder == account.folder).ok_or_else(history::missing)?;
    one.name.as_str().parse().map_err(|_| history::missing())
}
fn account_matches(model: &Model, harness: &deckhand_protocol::text::HarnessId, actual: Option<&activity::Account>, asked: &deckhand_protocol::text::AccountName) -> bool {
    let Some(actual) = actual else { return false };
    let want = asked.as_str().trim().to_lowercase();
    harness::accounts(model, harness).ok().and_then(|all| all.into_iter().find(|it| it.name.as_str().trim().to_lowercase() == want)).is_some_and(|it| it.folder == actual.folder)
}
impl Old {
    fn warns(&self, cx: &Cx<'_>) -> Option<Warning> {
        harness::warns_of(cx.model, &self.chat.harness, &self.at.open.folder, self.chat.account.as_ref(), &self.id, self.chat.created, cx.caller.is_user())
    }
    fn begin(&self, cx: &mut Cx<'_>, it: &AgentResume) -> Outcome<AgentStarted> {
        self.start(cx, it.model.clone(), it.prompt.clone(), it.size)?.for_them(cx)
    }
    fn start(&self, cx: &mut Cx<'_>, model: Option<Line>, prompt: Option<deckhand_protocol::text::Text>, size: Option<deckhand_protocol::command::desk::StartSize>) -> Result<Start, Refusal> {
        let account = self.chat.account.as_ref().map(|it| current_account_name(cx.model, &self.chat.harness, it)).transpose()?;
        let agent = cx.new_id();
        let its = Its { agent, next: None, talked: true, key: None, whose: whose(cx) };
        let title = self.chat.title.words(cx.model, &self.chat);
        let tab = self.at.makes(cx, title.clone(), its)?;
        let by = started_by(cx, &self.at);
        let open = &self.at.open;
        let talk = Talk::GoesOn { conversation: self.id.clone(), began: self.chat.created, or_new: false };
        let mut chosen = self.chat.chosen.clone().unwrap_or_default();
        chosen.account = account;
        if model.is_some() {
            chosen.model = model;
        }
        let title = Some(Title { text: title, by_user: matches!(self.chat.title, super::titles::Title::User(_)) });
        let by_hand = cx.caller.is_user();
        let new = Wish { talk, title, chosen, prompt, by_hand, unwatched: !by_hand, ..plain(Owner::Tab(tab), agent, self.chat.harness.clone(), by, (open.folder.clone(), open.project)) };
        Ok(Start { new: Some(Box::new(new)), size, ..Start::on(cx, agent) })
    }
}

/// A folder below a project root can use that project's settings, never another listed project's.
pub(super) fn history_project(model: &Model, chat: &history::Chat, hint: Option<ProjectId>) -> Result<Option<ProjectId>, Refusal> {
    if let Some(id) = hint {
        workspace::is_listed(model, id)?;
        let of = OpenIn { folder: workspace::folder_of(model, id)?.clone(), project: hint, alone: false };
        workspace::is_part_of(model, &of, chat.folder(model))?;
    }
    Ok(chat.project(model).or(hint))
}

/// Starts a history conversation in a new session, returning `SessionReply` once the program runs.
pub(super) fn open_history_session(
    cx: &mut Cx<'_>,
    id: ConversationId,
    chat: history::Chat,
    project_hint: Option<ProjectId>,
    size: Option<deckhand_protocol::command::desk::StartSize>,
) -> Outcome<deckhand_protocol::command::desk::SessionReply> {
    let folder = chat.folder(cx.model).clone();
    let project = history_project(cx.model, &chat, project_hint)?;
    let at = chat.at(&cx.see());
    let open = OpenIn { folder, project, alone: project.is_none() };
    let old = Old { id, chat, at: Where { session: None, open, at, named: None, beside: true } };
    old.start(cx, None, None, size)?.for_session(cx)
}

/// Starts a new session in a project's checkout (worktree), returning `SessionReply` once the program runs.
pub(super) fn start_worktree_session(
    cx: &mut Cx<'_>,
    project: ProjectId,
    folder: Place,
    harness: deckhand_protocol::text::HarnessId,
    use_default_for_now: bool,
    size: Option<deckhand_protocol::command::desk::StartSize>,
) -> Outcome<deckhand_protocol::command::desk::SessionReply> {
    let own = whose(cx).and_then(|agent| policy::origin(cx.model, &agent)?.project);
    let at = Where { session: None, open: OpenIn { folder: folder.clone(), project: Some(project), alone: false }, at: policy::between(cx.model, own, Some(project)), named: None, beside: true };
    let by = started_by(cx, &at);
    let agent = cx.new_id();
    let its = Its { agent, next: None, talked: false, key: None, whose: whose(cx) };
    let tab = at.makes(cx, Words::new(harness.as_str()), its)?;
    let by_hand = cx.caller.is_user();
    let new = Wish {
        by_hand,
        gives_flags: by_hand || *cx.caller == (Caller::Script {}),
        use_default_for_now,
        placement: Placement::Host,
        ..plain(Owner::Tab(tab), agent, harness, by, (folder, Some(project)))
    };
    Start { new: Some(Box::new(new)), size, ..Start::on(cx, agent) }.for_session(cx)
}
/// Check the actual working folder, not just the name supplied by a transcript. A moved project needs a fresh request.
#[derive(Debug, Clone, PartialEq)]
struct OpensChat {
    it: AgentResume,
    harness: deckhand_protocol::text::HarnessId,
    account: Option<activity::Account>,
}
impl Step for OpensChat {
    type Came = Place;
    type Reply = AgentStarted;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Place, Refusal>) -> Outcome<AgentStarted> {
        let folder = came?;
        if let Which::Old(old) = which(&self.it, cx)?
            && old.at.open.folder == folder
            && old.chat.harness == self.harness
            && activity::Account::same(old.chat.account.as_ref(), self.account.as_ref())
        {
            return old.begin(cx, &self.it);
        }
        Err(Refusal::new(ErrorCode::Stale, "The conversation or its folder changed. Open it again."))
    }
}
fn which(it: &AgentResume, cx: &Cx<'_>) -> Result<Which, Refusal> {
    let EndedConversation { conversation, account, session } = match &it.what {
        Ended::Conversation(it) => it,
        Ended::Agent(it) => {
            let agent = find(cx, it.agent)?;
            is_ours(cx.model, agent)?;
            return Ok(Which::Agent(agent));
        }
    };
    let matches = |agent: &AgentId| {
        let just_opened = cx.request().is_some_and(|request| cx.model[Sessions].opening.get(agent) == Some(&request));
        !just_opened && harness::started(cx.model, *agent).is_some_and(|its| its.conversation.as_ref() == Some(conversation))
    };
    let in_tabs = cx.model[Sessions].tabs.iter().filter_map(|(_, tab)| Some(tab.agent.as_ref()?.agent));
    if let Some(agent) = in_tabs.chain(children::all(cx.model)).find(matches) {
        let its = harness::started(cx.model, agent).expect("just found");
        if !activity::is_shown(&cx.see(), agent) || account.as_ref().is_some_and(|asked| !account_matches(cx.model, &its.harness, its.account.as_ref(), asked)) {
            return Err(history::missing());
        }
        return Ok(Which::Agent(agent));
    }
    let chat = history::find(&cx.see(), conversation)?;
    if chat.gone
        || !chat.verified()
        || account.is_none() && chat.needs_account(cx.model)
        || account.as_ref().is_some_and(|asked| !account_matches(cx.model, &chat.harness, chat.account.as_ref(), asked))
        || chat.account.as_ref().is_some_and(|acc| harness::accounts(cx.model, &chat.harness).is_ok_and(|all| !all.iter().any(|it| it.folder == acc.folder)))
    {
        return Err(history::missing());
    }
    if it.anew == Some(true) {
        return Err(Refusal::new(ErrorCode::BadArguments, "Only an agent started for a result can begin anew."));
    }
    let folder = chat.folder(cx.model).clone();
    let project = chat.project(cx.model);
    let mut at = chat.at(&cx.see());
    if let Some(session) = session {
        let dest = Where::of(cx, Some(*session), None)?;
        at = at.max(dest.at);
    }
    let open = OpenIn { folder, project, alone: project.is_none() };
    Ok(Which::Old(Box::new(Old { id: conversation.clone(), chat: chat.clone(), at: Where { session: *session, open, at, named: None, beside: true } })))
}
fn start_of(agent: AgentId, it: &AgentResume, cx: &Cx<'_>) -> Result<Start, Refusal> {
    let anew = it.anew == Some(true);
    if anew && !cx.model[Sessions].has_child(agent) {
        return Err(Refusal::new(ErrorCode::Unsupported, "Only an agent that another one started for a result begins anew. Start another one."));
    }
    let mut start = Start { prompt: it.prompt.clone(), model: it.model.clone(), size: it.size, anew, ..Start::on(cx, agent) };
    if it.pick_model == Some(true) {
        let pi_tab = start.tab.filter(|_| harness::started(cx.model, agent).is_some_and(|it| it.harness.as_str() == "pi"));
        if !cx.caller.is_user() || pi_tab.is_none() || it.prompt.is_some() || it.model.is_some() {
            return Err(Refusal::new(ErrorCode::Unsupported, "Only the user can open the chooser in a Pi tab, without a prompt or model."));
        }
        if matches!(pi_tab.and_then(|tab| cx.model[Sessions].exits.get(&tab)), Some(Some(Exit::Code(127)))) {
            return Err(Refusal::new(ErrorCode::Unsupported, "Pi was not found on PATH. Check the installation first."));
        }
        start.pick_model = true;
    }
    Ok(start)
}
impl Handle<Sessions> for AgentResume {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        let agent = match which(self, cx)? {
            Which::Agent(agent) => agent,
            Which::Old(old) => {
                return Ok(Target { harmless: self.prompt.is_none(), ..Target::new(old.at.at, Is::NewAgent { beside: true, started: false, other_account: old.chat.other_account(&cx.see()) }) });
            }
        };
        if tab_of(cx.model, agent).is_some_and(|tab| is_atlas(cx.model, tab)) && !cx.caller.is_user() {
            return Err(Refusal::new(ErrorCode::UserOnly, "Only the user has Atlas go on."));
        }
        children::is_theirs(cx, agent)?;
        // (one that works for a result is told to go on, also if nobody says with which words)
        let tells = self.prompt.is_some() || cx.model[Sessions].has_child(agent);
        if tells {
            may_tell(cx.model, cx.caller, agent)?;
        }
        // (it opens no tab)
        Ok(Target { harmless: !tells, ..activity::goes_on(&cx.see(), agent, false) })
    }
    fn warns(&self, cx: &Cx<'_>) -> Option<Warning> {
        match which(self, cx).ok()? {
            Which::Old(old) => old.warns(cx),
            Which::Agent(agent) => harness::warns(cx.model, &start_of(agent, self, cx).ok()?.wish(cx).ok()?),
        }
    }
    fn asks(&self, cx: &Cx<'_>) -> String {
        let who = match which(self, cx) {
            Ok(Which::Agent(agent)) => agent.to_string(),
            Ok(Which::Old(old)) => old.id.to_string(),
            Err(_) => return CommandName::AgentResume.about().into(),
        };
        self.prompt.as_ref().map_or_else(|| format!("Have {who} go on."), |prompt| format!("Have {who} go on, and tell it: {}", prompt.as_str()))
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<AgentStarted> {
        let start = match which(&self, cx)? {
            Which::Agent(agent) => start_of(agent, &self, cx)?,
            Which::Old(_) if self.pick_model == Some(true) => return Err(Refusal::new(ErrorCode::Unsupported, "Open the chooser from a Pi tab.")),
            Which::Old(old) => {
                let within = workspace::bounds(cx.model, cx.caller, &old.at.open.folder, For::List)?;
                let step = OpensChat { it: self, harness: old.chat.harness, account: old.chat.account };
                return cx.wait(on::work(LooksIn { within, is_here: matches!(cx.caller, Caller::UserHere {}) }), step);
            }
        };
        is_at_it(cx.model, start.agent)?;
        start.for_them(cx)
    }
}
pub(super) fn is_atlas(model: &Model, tab: TabId) -> bool {
    model[Sessions].tab(tab).is_ok_and(|tab| model[Sessions].session(tab.session).is_ok_and(|session| session.is_atlas()))
}

/// What an agent does that ends with its program. The user agrees to that for this very program.
pub(super) fn loses(cx: &Cx<'_>, agent: AgentId) -> Option<Warning> {
    let model = &*cx.model;
    let state = activity::does_behind(model, agent, cx.now().wall)?;
    let words = match &state {
        ActivityState::Working(_) => "is at work, and that ends.",
        ActivityState::NeedsUser(_) => "waits for your answer, and that ends.",
        ActivityState::WaitingOnBackground(_) => "still has something running in the background, and that ends.",
        ActivityState::Unknown(_) => "may be at work: Deckhand can't tell.",
        ActivityState::NotStarted(_) | ActivityState::Parked(_) | ActivityState::Idle(_) | ActivityState::Exited(_) => return None,
    };
    let child = harness::started(model, agent).map(|its| its.child.get());
    let title = tab_of(model, agent).and_then(|tab| Some(model[Sessions].tab(tab).ok()?.title.told().into())).unwrap_or_else(|| agent.to_string());
    if let ActivityState::WaitingOnBackground(bg) = state
        && let Some(record) = activity::record(model, agent).filter(|it| it.harness().as_str() == "claude")
    {
        // The user agrees to this work, not the next batch in the same program. Titles never contain a command.
        let tasks = record.tasks().filter(|task| task.ended.is_none() && task.kind.holds());
        let titles: Vec<_> = tasks.take(8).map(|task| task.title.clone().cut(80).to_string()).collect();
        let mut warning = format!("{title} {words}");
        if !titles.is_empty() {
            warning.push(' ');
            warning.push_str(&titles.join(", "));
            let more = bg.what.as_slice().len() - titles.len();
            if more > 0 {
                warning.push_str(&format!(" and {more} more"));
            }
        }
        return Some(Warning::new(&(agent, child, bg.what), warning));
    }
    Some(Warning::new(&(agent, child), format!("{title} {words}")))
}
/// As with `tab.close`: whoever runs in a session leaves what stands beside them there to the user, and Atlas everybody does. `is_own`:
/// they started it. (One without a tab is its starter's: `children::is_theirs`.)
pub(super) fn is_theirs_to_end(cx: &Cx<'_>, agent: AgentId, is_own: bool) -> Result<(), Refusal> {
    let tab = tab_of(cx.model, agent);
    cx.not_itself(tab, None)?;
    children::is_theirs(cx, agent)?;
    let is_beside = tab.and_then(|tab| Some(cx.model[Sessions].tab(tab).ok()?.session)).is_some_and(|session| own_session(cx) == Some(session));
    if !cx.caller.is_user() && (is_beside && !is_own || tab.is_some_and(|tab| is_atlas(cx.model, tab))) {
        return Err(Refusal::new(ErrorCode::UserOnly, "Only the user does that with this one."));
    }
    Ok(())
}
fn is_own(target: &Target) -> bool {
    matches!(target.is, Is::Agent { started: true, .. })
}
impl Handle<Sessions> for AgentStop {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        let agent = find(cx, self.agent)?;
        let target = activity::target(&cx.see(), agent);
        is_theirs_to_end(cx, agent, is_own(&target)).map(|()| target)
    }
    /// (Whoever started it knows what they end.)
    fn warns(&self, cx: &Cx<'_>) -> Option<Warning> {
        let agent = find(cx, self.agent).ok()?;
        let own = loses(cx, agent).filter(|_| !is_own(&activity::target(&cx.see(), agent)));
        Warning::all(own.into_iter().chain(children::end_with(cx.model, agent)))
    }
    fn asks(&self, cx: &Cx<'_>) -> String {
        find(cx, self.agent).map_or_else(|_| CommandName::AgentStop.about().into(), |agent| format!("End {agent}."))
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let agent = find(cx, self.agent)?;
        let by = cx.caller.clone();
        if ends(cx, agent, &by, None) { Ok(Done {}.into()) } else { Err(Refusal::new(ErrorCode::AlreadyDone, "It has ended already.")) }
    }
}
/// **Ends an agent, and all that works for it,** whether they run or are about to. `why`: if it isn't just that `by` wanted it. Whether there was
/// anything to end.
pub(super) fn ends(cx: &mut Cx<'_>, agent: AgentId, by: &Caller, why: Option<&str>) -> bool {
    let below = children::of(cx.model, agent).into_iter().map(|child| (child, Some(children::STARTER_STOPPED)));
    let all: Vec<_> = [(agent, why)].into_iter().chain(below).collect();
    let is_there = children::runs(cx.model, agent) || all.len() > 1;
    for (agent, why) in all {
        let (was_starting, programs): (_, Vec<_>) = (is_starting(cx.model, agent), children::programs(cx.model, agent).collect());
        drops(cx, agent, &cancelled());
        looks_no_more(cx, agent);
        cx.model[Sessions].first.remove(&agent);
        harness::set_first_pending(cx, agent, false);
        if !programs.is_empty() {
            activity::stops(cx, agent, by.clone(), why.map(Line::cleaned));
        } else if was_starting {
            fell(cx, agent, &cancelled());
        }
        programs.into_iter().for_each(|child| launch::end(cx, child));
    }
    is_there
}

pub(super) fn shown(see: &See<'_>, tab: TabId, its: &Its) -> AgentTab {
    let sessions = &see.model[Sessions];
    let banner = sessions.why.get(&tab).map(|why| Banner { kind: BannerKind::NotStarted, text: see.line(why), until: None, revision: None });
    let needs = sessions.later.get(&its.agent).map(|later| vec![AgentNeed { offer: later.offer(), restart: later.restarts, state: NeedState::Queued, runs: None }]);
    harness::in_tab(see, AgentTab { agent: its.agent, needs, held: None, held_why: None, held_revision: None, panels: None, action_items: None, todos: None, banner, waiting_mail: None })
}
pub(super) fn check(model: &Model) {
    let sessions = &model[Sessions];
    let mut all = std::collections::BTreeSet::new();
    for (tab, row) in sessions.tabs.iter() {
        let Some(its) = &row.agent else { continue };
        assert!(row.kind == Kind::Agent && all.insert(its.agent), "{tab} has an agent that isn't its own");
        assert!(activity::in_tab(model, *tab).is_none_or(|agent| agent == its.agent), "{tab} has another agent than `activity` says");
        assert!(its.next.is_none() || row.child.is_some(), "{tab} has a second program and no first one");
        let is_starting = sessions.going.get(&its.agent).is_some();
        assert!(!is_starting || its.next.is_none(), "{} starts twice", its.agent);
        assert!(activity::is_there(model, its.agent) || is_starting || sessions.sessions.get(&row.session).is_none(), "nobody knows the agent of {tab}, and nobody starts it");
        let is_kept = |row: &Later| row.is_between() || again::still_runs(model, its.agent);
        assert!(sessions.later.get(&its.agent).is_none_or(is_kept), "something waits for the agent of {tab}, and nothing ends that");
    }
    all.extend(children::all(model));
    assert!(sessions.going.iter().map(|it| it.0).chain(sessions.later.iter().map(|it| it.0)).all(|agent| all.contains(agent)), "an agent that is nowhere starts, or waits");
}
