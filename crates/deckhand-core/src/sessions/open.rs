//! Opening sessions and coordinating workspace operations that open or close sessions:
//! `session.open`, `project.forget_missing`, `worktree.remove`, `worktree.session`, `dock.create`,
//! and the pending-open lifecycle for file-only sessions.

use std::time::Duration;

use deckhand_holder_wire::Moment;
use deckhand_protocol::{
    authority::{Is, Target},
    caller::Caller,
    command::{
        CommandName,
        desk::{CountReply, DocDecision, Done, ProjectForgetMissing, SessionOpen, SessionReply, StartSize, WorktreeGit, WorktreeRemove, WorktreeSession},
        files::{DockCreate, DockReply},
    },
    error::{ErrorCode, Refusal},
    id::{AgentId, ConversationId, ProjectId, SessionId, TabId},
    message::{Happened, SessionOpened},
    policy::Reach,
    text::HarnessId,
    which::OrAll,
};

use super::{
    Change, Closes, Sessions, agents, begin, change, children, close, history, no_session,
    panes::{self, own_session},
    shown, start, works_in,
};
use crate::{
    activity,
    engine::{Cx, Handle, Outcome, Step, Warning, on},
    harness,
    model::{Model, place::Place},
    policy,
    workspace::{self, For, OpenIn},
};

/// How long an empty file-only session stays alive waiting for an in-flight open before being reaped.
const EMPTY_SESSION_TTL: Duration = Duration::from_secs(30);

// ---- file-only session pending-open tracking

/// Marks an in-flight open into `session` so closing its last tab won't delete the session while
/// the open is under way. Never resurrects a session that has already been closed.
pub fn begin_open(cx: &mut Cx<'_>, session: SessionId) -> Result<u64, Refusal> {
    if cx.model[Sessions].session(session).is_err() {
        return Err(no_session(session));
    }
    let ticket = cx.model[Sessions].next_open_ticket.get(&()).copied().unwrap_or(0) + 1;
    cx.model[Sessions].next_open_ticket.insert((), ticket);
    let deadline = cx.now().mono.after(EMPTY_SESSION_TTL);
    let mut list = cx.model[Sessions].pending_opens.get(&session).cloned().unwrap_or_default();
    list.push((ticket, deadline));
    cx.model[Sessions].pending_opens.insert(session, list);
    Ok(ticket)
}

/// Finishes an in-flight open into `session`. Refuses (never resurrects) if `session` was closed
/// while the open was under way; if `session` is still empty and unkept with no other pending
/// opens, reaps it immediately.
pub fn finish_open(cx: &mut Cx<'_>, session: SessionId, ticket: u64) -> Result<(), Refusal> {
    if let Some(mut list) = cx.model[Sessions].pending_opens.get(&session).cloned() {
        list.retain(|(no, _)| *no != ticket);
        if list.is_empty() {
            cx.model[Sessions].pending_opens.remove(&session);
        } else {
            cx.model[Sessions].pending_opens.insert(session, list);
        }
    }
    let Ok(row) = cx.model[Sessions].session(session) else {
        return Err(no_session(session));
    };
    if row.unkept && row.layout.tabs.is_empty() && !has_pending(cx.model, session) {
        let closes = Closes { tabs: vec![], session: Some(session), comments: None, after: cx.unit() };
        let _ = change(cx, session, Change::Close(closes));
    }
    Ok(())
}

pub(super) fn has_pending(model: &Model, session: SessionId) -> bool {
    model[Sessions].pending_opens.get(&session).is_some_and(|list| !list.is_empty())
}

pub(super) fn clear_pending(cx: &mut Cx<'_>, session: SessionId) {
    cx.model[Sessions].pending_opens.remove(&session);
}

pub(super) fn next(model: &Model) -> Option<Moment> {
    model[Sessions].pending_opens.iter().flat_map(|(_, list)| list.iter().map(|(_, at)| *at)).min()
}

pub(super) fn due(cx: &mut Cx<'_>) {
    let now = cx.now().mono;
    let sessions: Vec<SessionId> = cx.model[Sessions].pending_opens.iter().map(|(id, _)| *id).collect();
    for session in sessions {
        let Some(mut list) = cx.model[Sessions].pending_opens.get(&session).cloned() else { continue };
        let before = list.len();
        list.retain(|(_, deadline)| *deadline > now);
        if list.len() == before {
            continue;
        }
        if list.is_empty() {
            cx.model[Sessions].pending_opens.remove(&session);
        } else {
            cx.model[Sessions].pending_opens.insert(session, list);
        }
        if !has_pending(cx.model, session) && cx.model[Sessions].session(session).is_ok_and(|row| row.unkept && row.layout.tabs.is_empty()) {
            let closes = Closes { tabs: vec![], session: Some(session), comments: None, after: cx.unit() };
            let _ = change(cx, session, Change::Close(closes));
        }
    }
}

// ---- session.open

fn live_conversation(cx: &Cx<'_>, conversation: &ConversationId) -> Option<(TabId, SessionId, AgentId)> {
    cx.model[Sessions].tabs.iter().find_map(|(tab, row)| {
        let agent = row.agent.as_ref()?.agent;
        let just_opened = cx.request().is_some_and(|req| cx.model[Sessions].opening.get(&agent) == Some(&req));
        (!just_opened && harness::started(cx.model, agent).is_some_and(|its| its.conversation.as_ref() == Some(conversation))).then_some((*tab, row.session, agent))
    })
}

fn focus_live(cx: &mut Cx<'_>, tab: TabId, session: SessionId, agent: AgentId) -> Result<SessionReply, Refusal> {
    if !agents::may_see(&cx.see(), tab) || !activity::is_shown(&cx.see(), agent) {
        return Err(history::missing());
    }
    if cx.caller.is_user() {
        let _ = change(cx, session, Change::Show { tab, keys: true });
        panes::looks_there(cx, session)?;
        start::opens_again(cx, session);
    }
    Ok(SessionReply { session, tab: Some(tab) })
}

#[derive(Debug, Clone, PartialEq)]
struct OpenConversation {
    it: SessionOpen,
    harness: HarnessId,
    account: Option<activity::Account>,
}
impl Step for OpenConversation {
    type Came = Place;
    type Reply = SessionReply;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Place, Refusal>) -> Outcome<SessionReply> {
        let folder = came?;
        if let Some((tab, session, agent)) = live_conversation(cx, &self.it.conversation) {
            return Ok(focus_live(cx, tab, session, agent)?.into());
        }
        let chat = history::find(&cx.see(), &self.it.conversation)?;
        if chat.gone || chat.folder(cx.model) != &folder || chat.harness != self.harness || chat.account != self.account {
            return Err(Refusal::new(ErrorCode::Stale, "The conversation or its folder changed. Open it again."));
        }
        if let Some(project) = self.it.project {
            workspace::is_listed(cx.model, project)?;
        }
        agents::open_history_session(cx, self.it.conversation, chat.clone(), self.it.project, self.it.size)
    }
}

impl Handle<Sessions> for SessionOpen {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        if let Some((tab, session, agent)) = live_conversation(cx, &self.conversation) {
            if !agents::may_see(&cx.see(), tab) || !activity::is_shown(&cx.see(), agent) {
                return Err(history::missing());
            }
            return Ok(Target { harmless: true, ..Target::new(panes::reach(cx, session), Is::NewAgent { beside: true, started: false, other_account: false }) });
        }
        children::may_start(cx, agents::whose(cx))?;
        let chat = history::find(&cx.see(), &self.conversation)?;
        if chat.gone {
            return Err(history::missing());
        }
        if let Some(project) = self.project {
            workspace::is_listed(cx.model, project)?;
        }
        let other_account = chat.other_account(&cx.see());
        Ok(Target::new(chat.at(&cx.see()), Is::NewAgent { beside: true, started: false, other_account }))
    }
    fn warns(&self, cx: &Cx<'_>) -> Option<Warning> {
        if live_conversation(cx, &self.conversation).is_some() {
            return None;
        }
        let chat = history::find(&cx.see(), &self.conversation).ok()?;
        harness::warns_of(cx.model, &chat.harness, chat.folder(cx.model), chat.account.as_ref(), &self.conversation, chat.created, cx.caller.is_user())
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<SessionReply> {
        if let Some((tab, session, agent)) = live_conversation(cx, &self.conversation) {
            return Ok(focus_live(cx, tab, session, agent)?.into());
        }
        let chat = history::find(&cx.see(), &self.conversation)?.clone();
        if chat.gone {
            return Err(history::missing());
        }
        if let Some(project) = self.project {
            workspace::is_listed(cx.model, project)?;
        }
        let folder = chat.folder(cx.model).clone();
        let within = workspace::bounds(cx.model, cx.caller, &folder, For::List)?;
        let (harness, account) = (chat.harness, chat.account);
        cx.wait(on::work(agents::LooksIn { within, is_here: matches!(cx.caller, Caller::UserHere {}) }), OpenConversation { it: self, harness, account })
    }
}

// ---- project.forget_missing

impl Handle<Sessions> for ProjectForgetMissing {
    fn about(&self, _: &Cx<'_>) -> Result<Target, Refusal> {
        Ok(Target::new(Reach::AllLocal, Is::Deckhand))
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<CountReply> {
        let which: Option<Vec<ProjectId>> = match self.which {
            OrAll::All(_) => None,
            OrAll::This(these) => Some(these.projects.into()),
        };
        let forgotten = workspace::forget_missing(cx, which.as_deref());
        Ok(CountReply { count: (forgotten.len() as u32).into(), failures: None }.into())
    }
}

// ---- worktree.remove

fn check_worktree_sessions(cx: &Cx<'_>, open: &[SessionId]) -> Result<(), Refusal> {
    for &session in open {
        if !agents::may_see_session(&cx.see(), session) {
            return Err(Refusal::new(ErrorCode::NotNow, "A session works in this checkout that you cannot close."));
        }
        if !cx.caller.is_user() && own_session(cx) == Some(session) {
            return Err(Refusal::new(ErrorCode::UserOnly, "Whoever runs in a checkout cannot remove it. Only the user removes it."));
        }
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq)]
struct InspectWorktree {
    at: Place,
    checked: workspace::CheckedWorktree,
    unsaved: Vec<DocDecision>,
}
impl Step for InspectWorktree {
    type Came = WorktreeGit;
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<WorktreeGit, Refusal>) -> Outcome<Done> {
        let seen = came?;
        workspace::may_remove_after_sessions(cx, &self.at)?;
        let open = close::sessions_in(cx.model, &self.at);
        check_worktree_sessions(cx, &open)?;
        let checkout_warn = workspace::checkout_warning(cx, &self.checked, &seen);
        let sessions_warn = close::lost_for_sessions(cx, &open)?;
        let combined = Warning::all([Some(checkout_warn), sessions_warn].into_iter().flatten())
            .expect("checkout warning is always present")
            .bind(&("worktree_sessions", close::sessions_binding(cx.model, &open)));
        if let Some(ask) = cx.confirm(combined)? {
            return Ok(ask);
        }
        if open.is_empty() { workspace::finish_clean_up(cx, self.checked, seen) } else { close::close_sessions_then(cx, open, self.unsaved, self.checked, seen) }
    }
}

impl Handle<Sessions> for WorktreeRemove {
    const PREFLIGHT: bool = true;
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        let at = cx.place(&self.path, None)?;
        let reached = workspace::reach(cx.model, cx.caller, &at, For::List)?;
        let open = close::sessions_in(cx.model, &at);
        if !cx.caller.is_user()
            && let Some(own) = own_session(cx)
            && open.contains(&own)
        {
            return Err(Refusal::new(ErrorCode::UserOnly, "Whoever runs in a checkout cannot remove it. Only the user removes it."));
        }
        Ok(Target { harmless: false, ..Target::new(reached.at, Is::Thing { started: false, taken_over: false }) })
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let at = cx.place(&self.path, None)?;
        let open = close::sessions_in(cx.model, &at);
        check_worktree_sessions(cx, &open)?;
        let (inspect, checked) = workspace::inspect_clean_up(cx, &at)?;
        cx.wait(on::work(inspect), InspectWorktree { at, checked, unsaved: self.unsaved.unwrap_or_default() })
    }
}

// ---- worktree.session

fn resolve_harness(model: &Model, project: ProjectId, explicit: Option<HarnessId>) -> Result<HarnessId, Refusal> {
    explicit.or_else(|| harness::default_harness(model, Some(project))).ok_or_else(|| Refusal::new(ErrorCode::NotFound, "No coding agent harness is available for this project."))
}

#[derive(Debug, Clone, PartialEq)]
struct StartWorktreeSession {
    project: ProjectId,
    harness: HarnessId,
    use_default_for_now: bool,
    size: Option<StartSize>,
    account: Option<Place>,
}
impl Step for StartWorktreeSession {
    type Came = Place;
    type Reply = SessionReply;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Place, Refusal>) -> Outcome<SessionReply> {
        let folder = came?;
        workspace::is_listed(cx.model, self.project)?;
        workspace::is_checkout_of(cx.model, self.project, &folder)?;
        if self.account.is_some_and(|was| harness::account_for(cx.model, &self.harness, Some(self.project), None).is_some_and(|now| now != was)) {
            return Err(harness::another_account());
        }
        agents::start_worktree_session(cx, self.project, folder, self.harness, self.use_default_for_now, self.size)
    }
}

impl Handle<Sessions> for WorktreeSession {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        children::may_start(cx, agents::whose(cx))?;
        workspace::is_listed(cx.model, self.project)?;
        let project_folder = workspace::folder_of(cx.model, self.project)?;
        let place = cx.place(&self.path, Some(project_folder))?;
        let reached = workspace::reach(cx.model, cx.caller, &place, For::List)?;
        let harness = resolve_harness(cx.model, self.project, self.harness.clone())?;
        let other_account = harness::is_another_account(cx, &harness, Some(self.project), None)?;
        let own = agents::whose(cx).and_then(|agent| policy::origin(cx.model, &agent)?.project);
        let at = policy::between(cx.model, own, Some(self.project)).max(reached.at);
        Ok(Target::new(at, Is::NewAgent { beside: true, started: false, other_account }))
    }
    fn asks(&self, cx: &Cx<'_>) -> String {
        let harness = resolve_harness(cx.model, self.project, self.harness.clone()).ok();
        harness.and_then(|h| harness::asks_for(cx.model, &h, Some(self.project), None)).map_or_else(|| CommandName::WorktreeSession.about().into(), |what| format!("Start {what}."))
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<SessionReply> {
        workspace::is_listed(cx.model, self.project)?;
        let project_folder = workspace::folder_of(cx.model, self.project)?.clone();
        let place = cx.place(&self.path, Some(&project_folder))?;
        let harness = resolve_harness(cx.model, self.project, self.harness)?;
        let within = workspace::bounds(cx.model, cx.caller, &place, For::List)?;
        let account = harness::account_for(cx.model, &harness, Some(self.project), None);
        cx.wait(
            on::work(agents::LooksIn { within, is_here: matches!(cx.caller, Caller::UserHere {}) }),
            StartWorktreeSession { project: self.project, harness, use_default_for_now: self.use_default_for_now == Some(true), size: self.size, account },
        )
    }
}

// ---- dock.create

impl Handle<Sessions> for DockCreate {
    const PREFLIGHT: bool = true;
    fn about(&self, _: &Cx<'_>) -> Result<Target, Refusal> {
        Ok(Target::new(Reach::AllLocal, Is::Thing { started: false, taken_over: false }))
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<DockReply> {
        workspace::make_dock(cx, self)
    }
}

/// Opens a session for a newly created dock when `dock.create` requested `open: true`.
pub(super) fn open_dock_session(cx: &mut Cx<'_>, project: ProjectId, folder: Place) -> SessionId {
    let session = begin(cx, false);
    works_in(cx, session, OpenIn { folder, project: Some(project), alone: false });
    if cx.caller.is_user() {
        shown::goes_to(cx, session, None);
    }
    cx.happened(Happened::SessionOpened(SessionOpened { session, project: Some(project), harness: None, conversation: None }));
    session
}
