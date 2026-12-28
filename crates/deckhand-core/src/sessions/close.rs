//! Closing a tab or a whole session: nothing typed is lost unasked, and its programs have ended before anything is gone.

use std::time::Duration;

use deckhand_holder_wire::ChildKey;
use deckhand_protocol::{
    activity::Exit,
    authority::{Is, Target},
    caller::{AgentRole, Caller},
    command::{
        desk::{CommentsFate, DocDecision, Done, SessionClose, TabClose, UnsavedFate, WorktreeGit},
        files::{DocInTab, DocState, DocStateReply, DocTarget},
    },
    error::{ErrorCode, Refusal},
    id::{AgentId, DocId, SessionId, TabId},
    message::{Happened, SessionClosed},
    number::Count,
    settings::{CloseRule, TabKind},
    view::ShellState,
};

use super::{
    Change, Kind, Sessions, agents, change, children, no_session,
    panes::{self, own_session},
    shell, shown,
};
use crate::{
    activity,
    docs::{self, Docs},
    engine::{Cx, Handle, Outcome, Step, UnitNo, Warning, on},
    harness,
    model::{Model, place::Place},
    settings::Settings,
    tables::IN_TABS,
    terminal::{self, Terminals},
    workspace,
};

const STOP_WAIT: Duration = Duration::from_secs(10);

/// What closes: a tab, or a session with all that it has.
#[derive(Debug, Clone, PartialEq)]
pub struct Closes {
    pub tabs: Vec<TabId>,
    /// If it is a whole session. Its agent ends with it, and can be sent nothing more.
    pub session: Option<SessionId>,
    pub comments: Option<CommentsFate>,
    /// What was changed in a later unit nobody decided about.
    pub after: UnitNo,
}
/// Something in a tab that belongs to a domain above this one, and goes with the tab: comments that nobody was sent, a job
/// that runs there, a page's half filled form. `tables::IN_TABS` names whoever has such a thing.
pub trait InTabs: Sync {
    /// What would be lost now that the user hasn't agreed to. Refused, and nothing closes: they have to decide first, or it
    /// can't be done as they decided.
    fn lost(&self, cx: &Cx<'_>, closes: &Closes) -> Result<Option<Warning>, Refusal>;
    /// Does what they decided, in the unit in which the tabs go, and before them.
    fn let_go(&self, cx: &mut Cx<'_>, closes: &Closes);
}
fn closes_tab(it: &TabClose, cx: &Cx<'_>) -> Closes {
    Closes { tabs: vec![it.tab], session: None, comments: it.comments, after: cx.came_after() }
}
fn closes_session(cx: &Cx<'_>, session: SessionId, comments: Option<CommentsFate>) -> Result<Closes, Refusal> {
    let tabs: Vec<TabId> = cx.model[Sessions].layout(session)?.tabs.iter().map(|it| it.tab).collect();
    Ok(Closes { tabs, session: Some(session), comments, after: cx.came_after() })
}
/// What would be lost of all that belongs to domains above.
fn lost_above(cx: &Cx<'_>, closes: &Closes) -> Result<Option<Warning>, Refusal> {
    let each: Result<Vec<_>, _> = IN_TABS.iter().map(|it| it.lost(cx, closes)).collect();
    Ok(Warning::all(each?.into_iter().flatten()))
}

fn tab_kind(kind: Kind) -> TabKind {
    match kind {
        Kind::Shell => TabKind::Shell,
        Kind::Agent => TabKind::Agent,
        Kind::Doc => TabKind::Editor,
        Kind::Changes => TabKind::Changes,
        Kind::Browser => TabKind::Browser,
        Kind::App | Kind::Atlas => TabKind::App,
    }
}

/// What would be lost with a single tab itself (its program, shell, or agent + held texts).
fn lost_in_tab(cx: &Cx<'_>, tab_id: TabId) -> Result<Option<Warning>, Refusal> {
    let tab = agents::tab(cx, tab_id)?;
    let mut warnings = Vec::new();
    let title = tab.title.told();
    if let Some(its) = &tab.agent {
        let agent = its.agent;
        let harness = harness::started(cx.model, agent).map(|s| s.harness.clone());
        let rule = cx.model[Settings].asks_to_close(TabKind::Agent, harness.as_ref());
        if rule != CloseRule::Never {
            let own = agents::loses(cx, agent);
            if let Some(w) = own {
                warnings.push(w);
            } else if rule == CloseRule::Always {
                warnings.push(Warning::new(&(tab_id, agent, "always"), format!("{title} will be closed.")));
            }
            if let Some(w) = children::end_with(cx.model, agent) {
                warnings.push(w);
            }
            let held = harness::held_count(cx.model, agent);
            if held > 0 {
                let rev = harness::held_revision(cx.model, agent);
                warnings.push(Warning::new(&(tab_id, agent, "held", held, rev), format!("Unsent text waits in {title}, and will be lost.")));
            }
        }
    } else if tab.kind == Kind::Shell {
        let rule = cx.model[Settings].asks_to_close(TabKind::Shell, None);
        if rule != CloseRule::Never {
            let st = shell::state(cx.model, tab_id);
            if st == ShellState::Starting {
                if rule == CloseRule::Always {
                    warnings.push(Warning::new(&(tab_id, tab.child, st), format!("{title} is still open, and ends with it.")));
                }
            } else if let Some(program) = tab.child().and_then(|child| cx.model[Terminals].running(child)) {
                warnings.push(Warning::new(&(tab.child, program), format!("{program} still runs in {title}, and ends with it.")));
            } else {
                let warn = match (rule, st) {
                    (CloseRule::Auto, ShellState::Running) => Some(format!("A program still runs in {title}, and ends with it.")),
                    (CloseRule::Auto, ShellState::Unknown) => Some(format!("{title} may still have a running program, and ends with it.")),
                    (CloseRule::Always, ShellState::AtPrompt | ShellState::Running | ShellState::Unknown) => Some(format!("{title} is still open, and ends with it.")),
                    _ => None,
                };
                if let Some(words) = warn {
                    warnings.push(Warning::new(&(tab_id, tab.child, st), words));
                }
            }
        }
    } else {
        let rule = cx.model[Settings].asks_to_close(tab_kind(tab.kind), None);
        if let Some(program) = tab.child().and_then(|child| cx.model[Terminals].running(child))
            && rule != CloseRule::Never
        {
            warnings.push(Warning::new(&(tab.child, program), format!("{program} still runs in {title}, and ends with it.")));
        }
    }
    Ok(Warning::all(warnings))
}

/// Complete snapshot of tabs, child identities, agent identities, and composer revisions for confirmation binding.
type TabBinding = (TabId, Option<u64>, Option<AgentId>, Option<(usize, Count)>);

fn membership_binding(model: &Model, tabs: &[TabId]) -> Vec<TabBinding> {
    tabs.iter()
        .map(|&tab_id| {
            let row = model[Sessions].tab(tab_id).ok();
            let child = row.and_then(|r| r.child);
            let agent = row.and_then(|r| r.agent.as_ref()).map(|a| a.agent);
            let held = agent.map(|a| (harness::held_count(model, a), harness::held_revision(model, a)));
            (tab_id, child, agent, held)
        })
        .collect()
}

/// Complete membership binding for a list of sessions (used by `worktree.remove`).
pub(super) fn sessions_binding(model: &Model, sessions: &[SessionId]) -> Vec<(SessionId, Vec<TabBinding>)> {
    sessions
        .iter()
        .map(|&session| {
            let tabs: Vec<TabId> = model[Sessions].layout(session).map(|l| l.tabs.iter().map(|it| it.tab).collect()).unwrap_or_default();
            (session, membership_binding(model, &tabs))
        })
        .collect()
}

/// What would be lost with a `Closes` set (a single tab or a whole session).
fn lost_for_closes(cx: &Cx<'_>, closes: &Closes) -> Result<Option<Warning>, Refusal> {
    let mut all = Vec::new();
    for tab in &closes.tabs {
        if let Some(w) = lost_in_tab(cx, *tab)? {
            all.push(w);
        }
    }
    if let Some(w) = lost_above(cx, closes)? {
        all.push(w);
    }
    Ok(Warning::all(all).map(|w| w.bind(&("closes", closes.session, membership_binding(cx.model, &closes.tabs)))))
}

/// All non-Atlas open sessions whose working folder is inside `folder`.
pub(super) fn sessions_in(model: &Model, folder: &Place) -> Vec<SessionId> {
    model[Sessions].sessions.iter().filter(|(_, row)| !row.is_atlas() && row.works_in().is_some_and(|w| folder.way_to(&w.folder).is_some())).map(|(id, _)| *id).collect()
}

/// Combined loss warning across a set of sessions (for `worktree.remove`).
pub(super) fn lost_for_sessions(cx: &Cx<'_>, sessions: &[SessionId]) -> Result<Option<Warning>, Refusal> {
    let mut all = Vec::new();
    for &session in sessions {
        let closes = closes_session(cx, session, None)?;
        if let Some(w) = lost_for_closes(cx, &closes)? {
            all.push(w);
        }
    }
    Ok(Warning::all(all))
}

/// Closes all listed sessions atomically (checking doc states, saving/discarding decided docs,
/// stopping running programs), then finishes the already-confirmed worktree cleanup.
pub(super) fn close_sessions_then(cx: &mut Cx<'_>, sessions: Vec<SessionId>, unsaved: Vec<DocDecision>, checked: workspace::CheckedWorktree, seen: WorktreeGit) -> Outcome<Done> {
    let mut sets = Vec::with_capacity(sessions.len());
    for session in sessions {
        sets.push(closes_session(cx, session, None)?);
    }
    Closing::start(cx, sets, unsaved, Some((checked, seen)))
}

impl Handle<Sessions> for TabClose {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        let tab = agents::tab(cx, self.tab)?;
        cx.not_itself(Some(self.tab), None)?;
        // As in v1: whoever runs in a session, an agent or a script, closes only an app there, and nobody reaches Atlas's from outside.
        let is_own = own_session(cx) == Some(tab.session);
        let why = match is_own {
            true if tab.kind != Kind::App => Some("Whoever runs in a session closes only an app there. The user closes its other tabs."),
            false if tab.kind == Kind::App && matches!(cx.caller, Caller::Agent { role: AgentRole::TabAgent | AgentRole::Job, .. } | Caller::Sandboxed { .. }) => {
                Some("An agent closes app tabs only in its own session.")
            }
            false if cx.model[Sessions].session(tab.session)?.is_atlas() => Some("Only the user closes Atlas's tabs."),
            _ => None,
        };
        if let Some(why) = why.filter(|_| !cx.caller.is_user()) {
            return Err(Refusal::new(ErrorCode::UserOnly, why));
        }
        if tab.stays {
            return Err(Refusal::new(ErrorCode::NotNow, "This tab goes only with its session."));
        }
        let c = closes_tab(self, cx);
        let harmless = lost_for_closes(cx, &c)?.is_none() && cx.model[Docs].lost_with(self.tab).is_empty();
        // (one with an agent as `agent.stop` has it)
        let (at, is) = match tab.agent.as_ref().map(|its| activity::target(&cx.see(), its.agent)) {
            Some(Target { at, is: Is::Agent { started, taken_over, .. }, .. }) => (at, Is::Thing { started, taken_over }),
            _ => (panes::reach(cx, tab.session), Is::Thing { started: false, taken_over: false }),
        };
        Ok(Target { harmless, ..Target::new(at, is) })
    }
    fn warns(&self, cx: &Cx<'_>) -> Option<Warning> {
        lost_for_closes(cx, &closes_tab(self, cx)).ok()?
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        Closing::start(cx, vec![closes_tab(&self, cx)], self.unsaved.unwrap_or_default(), None)
    }
}

impl Handle<Sessions> for SessionClose {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        if !agents::may_see_session(&cx.see(), self.session) {
            return Err(no_session(self.session));
        }
        let session = cx.model[Sessions].session(self.session)?;
        if session.is_atlas() {
            return Err(Refusal::new(ErrorCode::NotNow, "Atlas cannot be closed."));
        }
        cx.not_itself(None, Some(self.session))?;
        let is_own = own_session(cx) == Some(self.session);
        if is_own && !cx.caller.is_user() {
            return Err(Refusal::new(ErrorCode::UserOnly, "Whoever runs in a session cannot close it. Only the user closes it."));
        }
        let c = closes_session(cx, self.session, self.comments)?;
        let harmless = lost_for_closes(cx, &c)?.is_none() && cx.model[Docs].lost_with_tabs(&c.tabs).is_empty();
        let (mut started, mut taken_over) = (false, false);
        let mut at = panes::reach(cx, self.session);
        for tab in &c.tabs {
            if let Ok(row) = cx.model[Sessions].tab(*tab)
                && let Some(its) = &row.agent
            {
                let t = activity::target(&cx.see(), its.agent);
                at = at.max(t.at);
                if let Is::Agent { started: s, taken_over: tk, .. } = t.is {
                    started |= s;
                    taken_over |= tk;
                }
            }
        }
        Ok(Target { harmless, ..Target::new(at, Is::Thing { started, taken_over }) })
    }
    fn warns(&self, cx: &Cx<'_>) -> Option<Warning> {
        let c = closes_session(cx, self.session, self.comments).ok()?;
        lost_for_closes(cx, &c).ok()?
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        if !agents::may_see_session(&cx.see(), self.session) {
            return Err(no_session(self.session));
        }
        if cx.model[Sessions].session(self.session)?.is_atlas() {
            return Err(Refusal::new(ErrorCode::NotNow, "Atlas cannot be closed."));
        }
        let c = closes_session(cx, self.session, self.comments)?;
        Closing::start(cx, vec![c], self.unsaved.unwrap_or_default(), None)
    }
}

/// Closes one tab, one session, or multiple sessions (before removing a worktree).
#[derive(Debug, Clone, PartialEq)]
struct Closing {
    sets: Vec<Closes>,
    /// Tabs and their child identities captured when `Closing::start` began.
    expected_children: Vec<(TabId, Option<u64>)>,
    /// Tabs still waiting for a `DocState` flush from the window.
    pending_docs: Vec<TabId>,
    unsaved: Vec<DocDecision>,
    /// When set, execute this already-confirmed checkout cleanup once all sessions are closed.
    cleanup_worktree: Option<(workspace::CheckedWorktree, WorktreeGit)>,
}
impl Step for Closing {
    type Came = DocStateReply;
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<DocStateReply, Refusal>) -> Outcome<Done> {
        came?;
        self.next_doc_or_go(cx)
    }
}
/// Its text is in its file, or isn't. That matters only if it was to be saved.
#[derive(Debug, Clone, PartialEq)]
struct Saved {
    closing: Closing,
    doc: DocId,
    then: UnsavedFate,
}
impl Step for Saved {
    type Came = Result<(), Refusal>;
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Self::Came, Refusal>) -> Outcome<Done> {
        came?.or_else(|why| if self.then == UnsavedFate::Save { Err(why) } else { Ok(()) })?;
        self.closing.go(cx)
    }
}
/// The program has ended.
#[derive(Debug, Clone, PartialEq)]
struct Stopped {
    closing: Closing,
    tab: TabId,
}
impl Step for Stopped {
    type Came = Option<Exit>;
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Option<Exit>, Refusal>) -> Outcome<Done> {
        came?;
        self.closing.go(cx)
    }
}

impl Closing {
    fn start(cx: &mut Cx<'_>, sets: Vec<Closes>, unsaved: Vec<DocDecision>, cleanup_worktree: Option<(workspace::CheckedWorktree, WorktreeGit)>) -> Outcome<Done> {
        let expected_children: Vec<(TabId, Option<u64>)> = sets.iter().flat_map(|s| s.tabs.iter().copied()).map(|tab| (tab, cx.model[Sessions].tab(tab).ok().and_then(|r| r.child))).collect();
        let pending_docs: Vec<TabId> = sets.iter().flat_map(|s| s.tabs.iter().copied()).filter(|tab| cx.model[Docs].is_shown_in(*tab)).collect();
        let closing = Self { sets, expected_children, pending_docs, unsaved, cleanup_worktree };
        closing.next_doc_or_go(cx)
    }

    fn next_doc_or_go(mut self, cx: &mut Cx<'_>) -> Outcome<Done> {
        while let Some(tab) = self.pending_docs.first().copied() {
            self.pending_docs.remove(0);
            if cx.model[Docs].is_shown_in(tab) {
                return cx.wait(on::window(tab, DocState { target: DocTarget::Tab(DocInTab { tab }) }), self);
            }
        }
        self.go(cx)
    }

    fn all_tabs(&self) -> Vec<TabId> {
        self.sets.iter().flat_map(|s| s.tabs.iter().copied()).collect()
    }

    /// As far as it gets now. Validates all decisions before the first act so a refusal changes nothing.
    fn go(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        // Verify no new tab appeared and no child identity changed while waiting on DocState/Saved/Stopped.
        let mut live_sets = Vec::with_capacity(self.sets.len());
        for set in &self.sets {
            if let Some(session) = set.session {
                if cx.model[Sessions].session(session).is_err() {
                    continue;
                }
                let current: Vec<TabId> = cx.model[Sessions].layout(session)?.tabs.iter().map(|it| it.tab).collect();
                if current.iter().any(|tab| !set.tabs.contains(tab)) {
                    return Err(Refusal::new(ErrorCode::Stale, "A new tab opened while closing this session. Close it again."));
                }
                let tabs: Vec<TabId> = set.tabs.iter().copied().filter(|tab| current.contains(tab)).collect();
                live_sets.push(Closes { tabs, session: Some(session), comments: set.comments, after: set.after });
            } else {
                live_sets.push(set.clone());
            }
        }
        for &(tab, expected_child) in &self.expected_children {
            if let Ok(row) = cx.model[Sessions].tab(tab)
                && row.child != expected_child
            {
                return Err(Refusal::new(ErrorCode::Stale, "A program changed while closing. Close it again."));
            }
        }
        let closing = Self { sets: live_sets, ..self };
        for set in &closing.sets {
            lost_above(cx, set)?;
        }
        let all_tabs = closing.all_tabs();
        let lost_docs = cx.model[Docs].lost_with_tabs(&all_tabs);
        // Check every unsaved doc decision up front before saving/discarding any of them.
        let decisions: Vec<(DocId, UnsavedFate)> = lost_docs.iter().map(|&doc| Ok((doc, docs::decided(cx, doc, &closing.unsaved)?))).collect::<Result<_, Refusal>>()?;
        for (doc, then) in decisions {
            let waits = match then {
                UnsavedFate::Save => docs::save(cx, doc).map(|()| true)?,
                UnsavedFate::Discard => docs::discard(cx, doc),
            };
            if waits {
                return cx.wait(on::word(docs::SAVE_WAIT), Saved { closing, doc, then });
            }
        }
        // Stop any foreground programs tracked in `Terminals::running` before closing tabs.
        let running: Option<(TabId, ChildKey)> = all_tabs.iter().find_map(|&tab| {
            let child = cx.model[Sessions].tab(tab).ok()?.child()?;
            cx.model[Terminals].running(child).map(|_| (tab, child))
        });
        if let Some((tab, child)) = running {
            terminal::stop(cx, child);
            return cx.wait(on::word(STOP_WAIT), Stopped { closing, tab });
        }
        for set in closing.sets {
            if let Some(session) = set.session {
                let project = cx.model[Sessions].session(session).ok().and_then(|s| s.works_in()).and_then(|w| w.project);
                let main = shown::main_agent(cx.model, session).and_then(|a| harness::started(cx.model, a)).cloned();
                let emptied = set.tabs.is_empty();
                change(cx, session, Change::Close(set))?;
                cx.happened(Happened::SessionClosed(SessionClosed {
                    session,
                    by: cx.caller.clone(),
                    emptied,
                    project,
                    harness: main.as_ref().map(|it| it.harness.clone()),
                    conversation: main.and_then(|it| it.conversation),
                }));
            } else if let Some(&tab) = set.tabs.first() {
                let session = cx.model[Sessions].tab(tab)?.session;
                change(cx, session, Change::Close(set))?;
            }
        }
        if let Some((checked, seen)) = closing.cleanup_worktree {
            return workspace::finish_clean_up(cx, checked, seen);
        }
        Ok(Done {}.into())
    }
}

pub(super) fn program_ended(cx: &mut Cx<'_>, tab: TabId, exit: &Option<Exit>) {
    cx.end(exit, |step: &Stopped| step.tab == tab);
}
pub(super) fn text_saved(cx: &mut Cx<'_>, doc: DocId, how: Result<(), Refusal>) {
    cx.end(&how, |step: &Saved| step.doc == doc);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        comments::{self, Comments},
        engine::{
            testing::{Desk, Heard::*, Someone, always, finished, may, on_disk},
            tokens::{Gets, Token},
        },
        model::place::Place,
        policy::{self, Origin, StartedBy},
        sessions,
        workspace::Workspace,
    };
    use deckhand_holder_wire::ChildKey;
    use deckhand_protocol::{
        agent::Confinement,
        caller::{AgentRole, Caller},
        command::desk::{ConfirmAccept, PolicySet},
        id::AgentId,
        message::Final,
        number::Count,
        policy::{Act, Control, Decision, Level, PolicyAct, PolicyChange, PolicyControl, PolicyPreset, PolicyReach, Reach},
        view::ViewName,
        which,
    };

    const TAB: u64 = 1;
    fn child() -> ChildKey {
        ChildKey::new(5).unwrap()
    }
    const FILE: &str = "/w/a.md";
    /// Its text began from what is in the file.
    fn types(desk: &mut Desk, text: &str, rev: u32) {
        let disk = on_disk(desk.there.0.borrow().files.get(FILE).as_deref());
        desk.does(|cx| {
            cx.model[Workspace].allow(Place::new("/w").unwrap(), true, false);
            cx.model[Docs].put(DocId::here(1), Place::new(FILE).unwrap(), text, rev, disk, TabId::here(TAB));
        });
    }
    fn file(desk: &Desk) -> String {
        String::from_utf8(desk.there.0.borrow().files.get(FILE).unwrap()).unwrap()
    }
    fn exits(desk: &mut Desk) {
        desk.does(|cx| terminal::exited(cx, child(), Exit::Code(0)));
    }

    /// The user has agreed to end npm, and to save what was there at `rev`. The window is asked what else was typed.
    fn agreed(rev: u32) -> (Desk, Someone, Count) {
        let mut desk = Desk::new();
        let mut window = desk.window();
        desk.watch(&mut window, &[ViewName::Tabs]);
        desk.does(|cx| {
            cx.model[Terminals].put(child(), "npm");
            sessions::put(cx, TabId::here(TAB), SessionId::here(1), "site", Some(5));
        });
        desk.there.0.borrow().files.put(FILE, b"base");
        types(&mut desk, "typed", 3);
        let unsaved = Some(vec![DocDecision { doc: DocId::here(1), rev: rev.into(), then: UnsavedFate::Save }]);
        desk.asks(&mut window, TabClose { tab: TabId::here(TAB), comments: None, unsaved });
        let Asks(ask, words, Some(token)) = desk.answer(&mut window) else { panic!() };
        assert!(words.contains("npm still runs in site"), "{words}");
        desk.asks(&mut window, ConfirmAccept { ask, token });
        let said: Vec<_> = desk.heard(&mut window);
        let [Done, Called(call)] = said[..] else { panic!("{said:?}") };
        (desk, window, call)
    }
    fn answers(desk: &mut Desk, window: &Someone, call: Count) {
        let state = r#"{"doc":"doc_1","path":"/w/a.md","rev":3,"line_end":"lf","readonly":false,"disk":"same","lines":1,"bytes":5}"#;
        desk.answers(window, call, Final::ok::<DocState>(&serde_json::from_str(state).unwrap()));
    }
    fn tabs(window: &Someone) -> usize {
        window.views.views().tabs.as_ref().unwrap().0.len()
    }

    #[test]
    fn a_tab_closes_when_its_text_is_saved_and_its_program_has_ended() {
        let (mut desk, mut window, call) = agreed(3);
        answers(&mut desk, &window, call);
        assert!(!desk.model()[Terminals].is_stopping(child()), "the text comes first");
        desk.works("Save");
        assert_eq!(file(&desk), "typed");
        assert!(desk.heard(&mut window).is_empty() && desk.model()[Terminals].is_stopping(child()) && tabs(&window) == 1);
        exits(&mut desk);
        assert_eq!((desk.answer(&mut window), tabs(&window)), (finished(Done), 0));
    }

    /// All scripts are one caller, and yet each is in a tab of its own.
    #[test]
    fn nobody_closes_the_tab_that_they_run_in() {
        let mut desk = Desk::new();
        let tabs = [1, 2, 3].map(TabId::here);
        desk.does(|cx| tabs.iter().for_each(|tab| sessions::put(cx, *tab, SessionId::here(1), "sh", None)));
        for own in &tabs[..2] {
            let token = Token { caller: Caller::Script {}, gets: Gets::Nothing, tab: Some(*own), session: None, good: always() };
            let mut script = desk.program(token);
            let mut closes = |tab: TabId| {
                desk.asks(&mut script, TabClose { tab, comments: None, unsaved: None });
                desk.answer(&mut script)
            };
            assert_eq!(closes(*own), Refused(ErrorCode::NotNow));
            assert_eq!(closes(tabs[2]), Refused(ErrorCode::UserOnly), "nor another one of their session");
        }
    }

    /// Nobody is there who could agree to a loss, whatever the user has set. So a job hears of one at once, and never that a setting
    /// would help. A tab in which nothing is lost goes, whatever is set, and nothing waits for a yes. What it doesn't get to, it isn't
    /// told the name of either.
    #[test]
    fn a_job_closes_only_what_nobody_misses() {
        let role = AgentRole::Job;
        let cases = [Decision::Ask, Decision::Deny, Decision::Allow].into_iter().flat_map(|decision| [(decision, true, false), (decision, true, true), (decision, false, true)]);
        for (decision, reaches, runs) in cases {
            let allowed = [
                PolicyChange::Preset(PolicyPreset { preset: Level::Free, role: Some(role) }),
                PolicyChange::Control(PolicyControl { role, control: Control::Workspace }),
                PolicyChange::Reach(PolicyReach { role, reach: if reaches { Reach::AllLocal } else { Reach::OwnSession } }),
                PolicyChange::Act(PolicyAct { role, act: Act::CloseTab, decision }),
            ];
            let mut desk = Desk::new();
            let mut window = desk.window();
            for change in allowed {
                desk.asks(&mut window, PolicySet { change, place: which::Place::Default(which::Yes) });
                assert_eq!(desk.answer(&mut window), Done);
            }
            desk.does(|cx| {
                policy::begins(cx, AgentId::here(1), Origin::new(StartedBy::User { role, asked: None }, None, Confinement::None, true)).unwrap();
                cx.model[Terminals].put(child(), "npm");
                sessions::put(cx, TabId::here(TAB), SessionId::here(1), "site", runs.then_some(5));
            });
            let mut job = desk.program(Token { caller: Caller::Agent { agent: AgentId::here(1), role }, gets: Gets::Nothing, tab: None, session: None, good: always() });
            desk.asks(&mut job, TabClose { tab: TabId::here(TAB), comments: None, unsaved: None });
            let said = desk.hears(&mut job);
            let what = format!("{decision:?}, {reaches}, {runs}: {said:?}");
            assert_eq!(what.contains("npm still runs in site"), runs && reaches && decision != Decision::Deny, "{what}");
            assert!(!runs || what.contains("nobody watches a job") && what.contains("lift: None"), "{what}");
            let said: Vec<_> = said.into_iter().map(crate::engine::testing::Heard::of).collect();
            assert_eq!(said, [if runs { Refused(ErrorCode::UserOnly) } else { Done }], "{what}");
            assert_eq!((desk.question(&mut window).is_some(), is_open(&desk).0), (false, runs), "{what}");
        }
    }

    /// Nor does whoever may close any tab: they can say that the text is to go, and it isn't theirs.
    #[test]
    fn an_agent_gives_up_no_text_of_the_user() {
        let mut desk = Desk::new();
        desk.does(|cx| {
            may(cx, 1, Level::Free, Some(Reach::AllLocal));
            sessions::put(cx, TabId::here(TAB), SessionId::here(1), "site", None);
        });
        types(&mut desk, "typed", 3);
        let caller = Caller::Agent { agent: AgentId::here(1), role: AgentRole::TabAgent };
        let mut agent = desk.program(Token { caller, gets: Gets::Nothing, tab: None, session: None, good: always() });
        let mut window = desk.window();
        desk.watch(&mut window, &[ViewName::Confirmations]);
        let unsaved = Some(vec![DocDecision { doc: DocId::here(1), rev: 3_u32.into(), then: UnsavedFate::Discard }]);
        desk.asks(&mut agent, TabClose { tab: TabId::here(TAB), comments: None, unsaved });
        // (the user says yes to a tab that closes. Of the text nobody told them)
        let (ask, _, token) = desk.question(&mut window).unwrap();
        desk.asks(&mut window, ConfirmAccept { ask, token });
        let said = desk.heard(&mut window);
        let [Done, Called(call)] = said[..] else { panic!("{said:?}") };
        answers(&mut desk, &window, call);
        let said = desk.heard(&mut agent);
        assert_eq!((said.last(), is_open(&desk).0), (Some(&finished(Refused(ErrorCode::NoAccess))), true), "{said:?}");
        assert_eq!(desk.model()[Docs].lost_with(TabId::here(TAB)), [DocId::here(1)]);
    }

    /// `xtext` is typed in a tab whose file has `text`, and then this becomes of its project.
    fn typed(is_so: impl FnOnce(&mut Workspace)) -> (Desk, Someone) {
        let mut desk = Desk::new();
        desk.there.0.borrow().files.put(FILE, "text");
        desk.does(|cx| sessions::put(cx, TabId::here(TAB), SessionId::here(1), "site", None));
        types(&mut desk, "xtext", 1);
        desk.does(|cx| is_so(&mut cx.model[Workspace]));
        let window = desk.window();
        (desk, window)
    }
    fn decides(desk: &mut Desk, who: &mut Someone, then: Option<UnsavedFate>) {
        let unsaved = then.map(|then| vec![DocDecision { doc: DocId::here(1), rev: 1.into(), then }]);
        desk.asks(who, TabClose { tab: TabId::here(TAB), comments: None, unsaved });
    }
    /// Closing a tab asks no less than closing the document. Whoever may only read the file neither throws the text away nor has it
    /// written, and whoever may not even do that isn't told which file it is.
    #[test]
    fn whoever_closes_a_tab_decides_only_about_what_they_may_write() {
        let cases = [(true, None, ErrorCode::UnsavedChanges), (true, Some(UnsavedFate::Discard), ErrorCode::NoAccess), (true, Some(UnsavedFate::Save), ErrorCode::NoAccess)];
        for (reads, then, says) in cases.into_iter().chain([None, Some(UnsavedFate::Discard)].map(|then| (false, then, ErrorCode::OutsideProject))) {
            let (mut desk, mut window) = typed(|it| it.allow(Place::new("/w").unwrap(), reads, true));
            let mut browser = desk.browser();
            decides(&mut desk, &mut browser, then);
            assert_eq!(desk.answer(&mut browser), Pending);
            let [Called(call)] = desk.heard(&mut window)[..] else { panic!("it is asked for what isn't here yet") };
            answers(&mut desk, &window, call);
            let said = desk.hears(&mut browser);
            assert_eq!(format!("{said:?}").contains("a.md"), reads, "{said:?}");
            assert_eq!(said.into_iter().map(crate::engine::testing::Heard::of).collect::<Vec<_>>(), [finished(Refused(says))], "{then:?}");
            assert!(desk.model()[Docs].lost_with(TabId::here(TAB)) == [DocId::here(1)] && !desk.is_at_work("Save"));
            desk.does(|cx| docs::save(cx, DocId::here(1)).unwrap());
            desk.works("Save");
            assert_eq!(file(&desk), "xtext", "it is as it was");
        }
    }
    /// The file in it can't be written any more, or its project has gone.
    #[test]
    fn whoever_sits_here_can_close_every_tab_here() {
        let to_read: fn(&mut Workspace) = |it| it.allow(Place::new("/w").unwrap(), true, true);
        let gone: fn(&mut Workspace) = |it| it.forbid(&Place::new("/w").unwrap());
        for (is_so, no) in [(to_read, Some(ErrorCode::NoAccess)), (gone, None)] {
            let (mut desk, mut window) = typed(is_so);
            // (the first says that something isn't saved, so that the window can ask. They save whatever they have open, in a project or not)
            let saves = no.map(|no| (Some(UnsavedFate::Save), Some(no)));
            let steps = [Some((None, Some(ErrorCode::UnsavedChanges))), saves, Some((Some(UnsavedFate::Discard), None))];
            for (then, says) in steps.into_iter().flatten() {
                decides(&mut desk, &mut window, then);
                let heard = desk.heard(&mut window);
                let [Called(call), Pending] = heard[..] else { panic!("it is asked for what isn't here yet: {heard:?}") };
                answers(&mut desk, &window, call);
                assert_eq!(desk.answer(&mut window), finished(says.map_or(Done, Refused)), "{then:?}");
                assert_eq!((is_open(&desk).0, desk.model()[Docs].is_shown_in(TabId::here(TAB))), (says.is_some(), says.is_some()));
            }
        }
    }

    fn closes_with(desk: &mut Desk, who: &mut Someone, comments: Option<CommentsFate>) -> Vec<crate::engine::testing::Heard> {
        desk.asks(who, TabClose { tab: TabId::here(TAB), comments, unsaved: None });
        desk.heard(who)
    }
    /// A tab with a comment that nobody was sent, and maybe a program.
    fn commented(desk: &mut Desk, runs: bool) {
        desk.does(|cx| {
            if runs {
                cx.model[Terminals].put(child(), "npm");
            }
            sessions::put(cx, TabId::here(TAB), SessionId::here(1), "site", runs.then_some(5));
            comments::comment(cx, TabId::here(TAB));
        });
    }
    fn is_open(desk: &Desk) -> (bool, usize) {
        (desk.model()[Sessions].tab(TabId::here(TAB)).is_ok(), desk.model()[Comments].waiting())
    }

    #[test]
    fn what_belongs_to_a_domain_above_is_asked_about_before_anything_closes() {
        let mut desk = Desk::new();
        let mut window = desk.window();
        commented(&mut desk, false);
        types(&mut desk, "typed", 3);
        // The comment comes first. When it is decided about, the text follows, and is as unsaved as before.
        assert_eq!(closes_with(&mut desk, &mut window, None), [Refused(ErrorCode::UnsentComments)]);
        let said = closes_with(&mut desk, &mut window, Some(CommentsFate::Drop));
        let [Called(call), Pending] = said[..] else { panic!("{said:?}") };
        answers(&mut desk, &window, call);
        assert_eq!((desk.answer(&mut window), is_open(&desk)), (finished(Refused(ErrorCode::UnsavedChanges)), (true, 1)));
        // The user has said it, so nobody asks them once more.
        desk.does(|cx| docs::let_go(cx, TabId::here(TAB)));
        assert_eq!((closes_with(&mut desk, &mut window, Some(CommentsFate::Drop)), is_open(&desk)), (vec![Done], (false, 0)));
    }

    /// An agent that drops the user's comment has to ask, in one question with the rest. A yes to both is one to the
    /// comment as well, once the program has ended. Whatever was written after the command came, nobody decided about: before
    /// the yes, after it, and all in one moment.
    #[test]
    fn a_comment_that_came_after_the_decision_is_not_lost() {
        let new: fn(&mut Cx<'_>) = |cx| comments::comment(cx, TabId::here(TAB));
        let edited: fn(&mut Cx<'_>) = |cx| comments::edit(cx, TabId::here(TAB));
        for by_agent in [false, true] {
            for (before_yes, after_yes) in [(None, None), (Some(new), None), (Some(edited), None), (None, Some(new)), (None, Some(edited))] {
                let mut desk = Desk::new();
                let (mut window, mut agent) = (desk.window(), desk.program(Token { caller: Caller::Script {}, gets: Gets::Nothing, tab: None, session: None, good: always() }));
                commented(&mut desk, true);
                let who = if by_agent { &mut agent } else { &mut window };
                let said = closes_with(&mut desk, who, Some(CommentsFate::Drop));
                let (ask, token) = match &said[..] {
                    [Asks(ask, words, Some(token))] => {
                        assert!(!by_agent && words.contains("npm still runs") && !words.contains("comment"), "{words}");
                        (*ask, token.clone())
                    }
                    _ => {
                        let (ask, words, token) = desk.question(&mut window).unwrap_or_else(|| panic!("{said:?}"));
                        assert!(by_agent && words.contains("npm still runs") && words.contains("A comment there wasn't sent to its agent, and would be lost."), "{words}");
                        (ask, token)
                    }
                };
                let another = before_yes.or(after_yes).is_some();
                before_yes.into_iter().for_each(|writes| desk.does(writes));
                desk.asks(&mut window, ConfirmAccept { ask, token });
                desk.heard(&mut window);
                assert_eq!(desk.model()[Terminals].is_stopping(child()), before_yes.is_none(), "nothing stops for a yes to something else");
                after_yes.into_iter().for_each(|writes| desk.does(writes));
                exits(&mut desk);
                let (is_there, comments) = is_open(&desk);
                assert_eq!((is_there, comments > 0), (another, another), "by an agent: {by_agent}, before: {}, after: {}", before_yes.is_some(), after_yes.is_some());
            }
        }
    }

    /// Closing a session ends the agent that would be sent them. The session's only tab closes in another way.
    #[test]
    fn whoever_has_something_in_a_tab_knows_whether_its_session_closes() {
        let mut desk = Desk::new();
        commented(&mut desk, false);
        desk.does(|cx| {
            let sends = |session| {
                let closes = Closes { tabs: vec![TabId::here(TAB)], session, comments: Some(CommentsFate::Send), after: cx.unit() };
                comments::InClosing.lost(cx, &closes).unwrap_err().code()
            };
            assert_eq!([sends(None), sends(Some(SessionId::here(1)))], [ErrorCode::Unsupported, ErrorCode::NotNow]);
        });
    }

    #[test]
    fn a_text_that_moved_on_is_asked_about_again() {
        let (mut desk, mut window, call) = agreed(2);
        answers(&mut desk, &window, call);
        assert_eq!((desk.answer(&mut window), tabs(&window)), (finished(Refused(ErrorCode::UnsavedChanges)), 1));
        assert_eq!(file(&desk), "base");
    }

    #[test]
    fn what_is_typed_while_it_closes_is_not_lost() {
        // while its text is saved, and while its program ends
        for saved in [false, true] {
            let (mut desk, mut window, call) = agreed(3);
            answers(&mut desk, &window, call);
            if saved {
                desk.works("Save");
            }
            types(&mut desk, "typed more", 4);
            if saved {
                exits(&mut desk)
            } else {
                desk.works("Save")
            }
            assert_eq!((desk.answer(&mut window), tabs(&window)), (finished(Refused(ErrorCode::UnsavedChanges)), 1));
        }
    }

    /// The save replaces what the text began from, and nothing else.
    #[test]
    fn what_another_program_wrote_meanwhile_is_not_lost() {
        let (mut desk, mut window, call) = agreed(3);
        desk.there.0.borrow().files.put(FILE, b"theirs");
        answers(&mut desk, &window, call);
        desk.works("Save");
        assert_eq!((desk.answer(&mut window), tabs(&window)), (finished(Refused(ErrorCode::Conflict)), 1));
        assert_eq!((file(&desk).as_str(), desk.model()[Docs].lost_with(TabId::here(TAB))), ("theirs", vec![DocId::here(1)]), "and neither is the user's");
        assert!(!desk.model()[Terminals].is_stopping(child()));
    }

    /// A save that waits for its place isn't begun any more, and one that has begun is waited for. Whoever wanted it is told.
    #[test]
    fn a_text_that_was_discarded_is_not_written_later() {
        let unsaved = |then| Some(vec![DocDecision { doc: DocId::here(1), rev: 3.into(), then }]);
        for begun in [false, true] {
            let mut desk = Desk::new();
            let (mut window, mut browser) = (desk.window(), desk.browser());
            desk.does(|cx| sessions::put(cx, TabId::here(TAB), SessionId::here(1), "site", None));
            types(&mut desk, "mine", 3);
            let (places, _) = crate::limits::workers(crate::engine::io::Pool::Files);
            if !begun {
                (0..places).for_each(|n| _ = desk.runs(&mut browser, &format!("look {n}")));
                desk.hears(&mut browser);
            }
            let mut closes = |desk: &mut Desk, who: &mut Someone, then| {
                desk.asks(who, TabClose { tab: TabId::here(TAB), comments: None, unsaved: unsaved(then) });
                let Called(call) = desk.heard(&mut window)[0] else { panic!() };
                answers(desk, &window, call);
                desk.heard(who)
            };
            assert_eq!(closes(&mut desk, &mut browser, UnsavedFate::Save), [Pending]);
            let mut second = desk.browser();
            let said = closes(&mut desk, &mut second, UnsavedFate::Discard);
            if begun {
                assert_eq!((said, is_open(&desk).0), (vec![Pending], true), "it may be half way through");
                desk.works("Save");
                assert_eq!((desk.heard(&mut browser), desk.heard(&mut second)), (vec![finished(Done)], vec![finished(Refused(ErrorCode::NotFound))]));
                assert_eq!(file(&desk), "mine");
            } else {
                assert_eq!((said, is_open(&desk).0), (vec![Pending, finished(Done)], false));
                assert!(format!("{:?}", desk.hears(&mut browser)).contains(r#"code: Interrupted, message: "Something of it was done, and the rest wasn't: There is no tab_1.""#), "right away");
                (0..places).for_each(|n| desk.works(&format!("Looks(\"{n}\")")));
                assert!(!desk.is_at_work("Save") && desk.there.0.borrow().files.get(FILE).is_none(), "nobody wants it any more");
            }
        }
    }

    /// Discarded, and then saved after all, before the first save had its place. Those who wait now are told of theirs.
    #[test]
    fn a_text_can_be_saved_after_all() {
        for more in [false, true] {
            let mut desk = Desk::new();
            let mut browser = desk.browser();
            let (places, _) = crate::limits::workers(crate::engine::io::Pool::Files);
            (0..places).for_each(|n| _ = desk.runs(&mut browser, &format!("look {n}")));
            types(&mut desk, "mine", 3);
            desk.does(|cx| {
                docs::save(cx, DocId::here(1)).unwrap();
            });
            desk.does(|cx| assert!(!docs::discard(cx, DocId::here(1)), "it hasn't begun"));
            if more {
                types(&mut desk, "mine, too", 4);
            }
            desk.does(|cx| docs::save(cx, DocId::here(1)).unwrap());
            (0..places).for_each(|n| desk.works(&format!("Looks(\"{n}\")")));
            assert_eq!(desk.there.0.borrow().jobs.len(), 1);
            desk.works("Save");
            assert_eq!((file(&desk).as_str(), desk.model()[Docs].lost_with(TabId::here(TAB))), (if more { "mine, too" } else { "mine" }, vec![]));
        }
    }

    #[test]
    fn a_text_that_cant_be_saved_stays_unsaved() {
        let mut desk = Desk::new();
        types(&mut desk, "typed", 3);
        desk.there.0.borrow_mut().trouble = Some(Refusal::new(ErrorCode::DiskFull, "The disk is full."));
        let saves = |desk: &mut Desk| {
            desk.does(|cx| docs::save(cx, DocId::here(1)).unwrap());
            desk.works("Save");
            desk.model()[Docs].lost_with(TabId::here(TAB)).is_empty()
        };
        assert!(!saves(&mut desk));
        desk.there.0.borrow_mut().trouble = None;
        assert!(saves(&mut desk));
    }
}
