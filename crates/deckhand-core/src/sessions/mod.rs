//! Sessions, tabs and panes: restoring, titles, who needs you, and how notices are shown.
//!
//! **What others use** is in this file:
//!
//! - `begin` makes a session without tabs, and `change` does everything that becomes of its tabs and panes: a `Change` is
//!   done whole, or refused and nothing of it is.
//! - A new tab says what it is (`Tab::kind`, `Tab::stays`), where it goes (`To`) and how far to the front (`Front`). `To::Side` is
//!   right for nearly everybody: an agent's tab then opens where the agent is, and the user's where they are.
//! - `Sessions::session` and `Sessions::tab` have what is stored, and `Sessions::layout` answers where a tab is and what a pane's
//!   strip has. That is everybody's.
//! - `Sessions::sight` answers what one viewer has in front of them there: which tab each pane shows, which pane has the keyboard,
//!   and which tabs can be seen (`Sight::visible`). `Viewer::of` says who looks. `size_of` says how large a terminal is in a pane.
//! - Who has something in a tab hears before it goes (`InTabs`), and `News::TabClosed` says that it has gone.
//!
//! - `conversations_in` takes the harnesses' folders. `history` and `transcripts` read the same scan, for viewers and the indexer.
//! - `notice` hears what `activity` rings for, independently of the bell. Only the local window can receive a reply button.
//! - `asks` is for whoever keeps what an agent asks its user beside its work: the tab has its mark by it. `sees_all` ends all that is unseen,
//!   and `shows_atlas` brings Atlas before one client, or brings that one back.
//!
//! **Where each client is** stands in `shown`, and how its window is arranged in `arranged`. `mark` has the one function that says which dot a tab
//! has. What needs the user is in the order of `attention`, and the left column in that of `sidebar`: these are two, on purpose.
//!
//! **An agent in a tab** is started, goes on and ends with its commands (`agents`), and starts again or reloads (`again`). Whoever writes
//! into a conversation, `harness` decides. `start` has what a start is, and `opens_again` is for whoever opens a session once more.
//!
//! **One that another agent starts for a result** has no tab, and all of that is the same for it. What is its own `children` has: how many there
//! are at once, how long they may be at work, and that none runs on for nobody. `checkout` holds that one of them writes in a checkout, and
//! `results` has the files with what is too long for an answer.
//!
//! `membership` holds which tab is where, `sight` what each viewer has in front of them, `tree` how panes share their room, `repair`
//! puts right what was stored, `panes` has the commands, and `close` has what it takes until a tab can go.

mod again;
mod agents;
mod arranged;
mod attention;
mod checkout;
mod children;
mod close;
mod copy;
pub(crate) use copy::{Contents, PART, ReadPi, export};
mod delivery;
mod history;
mod mark;
mod membership;
mod notice;
mod open;
mod panes;
mod repair;
mod restore;
pub use restore::{Arrangement, Dormant, Navigation, PastChat, RestoredSession, RestoredTab, StoredDesk, brings_chat, brings_navigation, brings_session, offline_marks, stored_desk};
mod shell;
mod shown;
mod sidebar;
mod sight;
mod start;
mod titles;
mod tree;

#[cfg(test)]
pub(crate) mod proofs;

pub use again::Later;
pub use agents::Its;
pub(crate) use agents::may_see_session;
pub use arranged::navigation;
pub use attention::attention;
pub use close::{Closes, InTabs};
pub(crate) use delivery::{Agent as LaunchAgent, AgentLaunch, Prepared, prepare as prepare_library};
pub use history::{Conversations, ConversationsIn, Transcript, conversations_in, history, transcripts};
pub use mark::{Tabs, asks, sees_all};
pub use membership::{Change, Front, Layout, Side, To, begin, change};
pub(crate) use open::check_open;
pub use open::{begin_open, finish_open};
pub(crate) use panes::meant;
pub use panes::panes;
pub use shown::{atlas as atlas_session, atlas_agent, desk, is_seen, shows_atlas};
pub(crate) use shown::{goes_to, main_agent};
pub use sidebar::in_projects;
pub use sight::{Sight, Viewer};
pub use start::{atlas_tab_began, opens_again};

use std::borrow::Cow;

use deckhand_holder_wire::{ChildKey, Moment};
use deckhand_protocol::{
    activity::Exit,
    caller::{AgentRole, Caller, Placement},
    error::{ErrorCode, Refusal},
    id::{AgentId, ClientId, ConversationId, PaneId, ProjectId, RequestId, SessionId, TabId},
    table::Table,
    text::{HarnessId, Line, Text, Wall},
    view::{Mark, SessionRow, ShellState, ShellTab, TabRow, TabShows},
};
use serde::{Deserialize, Serialize};

use self::{
    membership::What,
    sight::{Covers, Shown},
    tree::Tree,
};
use crate::{
    activity, docs,
    engine::{Cx, LinkId, Now, UnitNo, above, links},
    harness, launch,
    model::{
        self, Domain, Model,
        place::{Place, Words},
        rows::state,
    },
    policy::StartedBy,
    settings, terminal,
    views::See,
    workspace::{self, OpenIn},
};

state! {
    pub struct Sessions {
        sessions: Kept<SessionId, Session> = "sessions",
        tabs: Kept<TabId, Tab> = "tabs",
        dormant: Kept<TabId, Dormant> = "dormant_tabs",
        /// Without an `Exit` nobody knows how.
        exits: Live<TabId, Option<Exit>>,
        /// One request to open Pi's model chooser, for this very launch only.
        pickers: Live<AgentId, start::Picker>,
        /// What the window here has in front of it stands in the session's row, but for this.
        covers: Live<SessionId, Covers>,
        /// What the others have in front of them, since they did something there. It goes with their client.
        sights: Live<(SessionId, ClientId), Sight>,
        /// Which start is at it for an agent, from its first moment until the holder is told. No two are for the same.
        going: Live<AgentId, UnitNo>,
        /// Shell tabs whose start is in flight, from tab creation until the holder reports the process ran.
        shell_going: Live<TabId, UnitNo>,
        /// Provisional shell tabs committed before spawning a child (cleaned up if the core crashes before spawn).
        shell_starting: Kept<TabId, ()> = "shell_starting",
        /// Deadline until which a newly started shell stays in `ShellState::Starting` (plan §3.2).
        shell_startup: Live<TabId, Moment>,
        /// In-flight opens into a session, keeping an empty file-only session alive until they finish or time out.
        pending_opens: Live<SessionId, Vec<(u64, Moment)>>,
        /// Monotonic ticket generator for `pending_opens` so two opens in one unit never collide.
        next_open_ticket: Live<(), u64>,
        /// Those that ran until this core began, and don't any more: whether the user has looked at them since. Then they go on.
        resting: Live<TabId, bool>,
        /// Why it couldn't go on.
        why: Live<TabId, Words>,
        /// The user has typed there, for a program that hadn't run yet.
        typed: Live<TabId, ()>,
        /// What waits until an agent is idle.
        later: Kept<AgentId, Later> = "agents_later",
        /// When that is tried again, if it wasn't to be.
        tries: Live<AgentId, Moment>,
        /// What an agent is to do first, and couldn't be given with its start.
        first: Kept<AgentId, Text> = "agents_first",
        /// Those that an agent started for a result.
        children: Kept<AgentId, children::Child> = "agent_children",
        /// Where the window here is, and where each other client is: `shown`.
        window_place: Kept<(), shown::At> = "window_place",
        /// (The window has one here only while the stored one can't be read, and isn't to be lost: `shown::may_store`.)
        places: Live<Viewer, shown::At>,
        /// Those that were shown any view, so that they find their place again when they come back.
        looked: Live<ClientId, ()>,
        /// Those at which the user is now.
        front: Live<LinkId, ()>,
        /// What the bell was told that they see.
        seen: Live<(), Vec<activity::InFront>>,
        /// Each tab's, as everybody was told it: `mark`.
        dots: Live<TabId, mark::Dot>,
        unseen: Live<TabId, ()>,
        /// Something is open there that its agent asked beside its work.
        asking: Live<TabId, ()>,
        pace: Live<(), notice::Paced>,
        /// Until the answer to an open: its own new tab isn't another agent that it wanted resumed.
        opening: Live<AgentId, RequestId>,
        incoming: Live<(),copy::Inbox>,
        receipt: Live<(),copy::Receipt>,
        chats: Kept<ConversationId, history::Chat> = "sessions_history",
        homes: Live<(), Vec<ConversationsIn>>,
        reading: Live<(), workspace::Reading>,
        /// The last scan, live report or Pi rename that saw this conversation.
        read: Live<ConversationId, workspace::Reading>,
        reported: Live<TabId, ConversationId>,
        files: Live<(), std::sync::Arc<Vec<Transcript>>>,
        /// What `workspace` was told of each project.
        used: Live<ProjectId, workspace::Used>,
        pinned: Kept<sidebar::PinnedOf, Vec<sidebar::Listed>> = "sidebar_pinned",
        hidden: Kept<sidebar::Listed, ()> = "sidebar_hidden",
        /// How the window here is arranged, and how each other client's is: `arranged`.
        window_arranged: Kept<(), arranged::Arranged> = "window_arranged",
        arranged: Live<Viewer, arranged::Arranged>,
        arranged_now: Live<Viewer, arranged::Now>,
    }
}
#[derive(Debug, Clone)]
pub enum News {
    Chose(Viewer),
    TabClosed(TabId),
    Saw(TabId),
    SawAll,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Session {
    /// Atlas's own. It has no side for files, and only the user arranges it.
    #[serde(default)]
    atlas: bool,
    /// A project or a folder opened for its files, with no program of its own.
    #[serde(default)]
    pub(crate) files_only: bool,
    /// Where it works.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    works_in: Option<OpenIn>,
    /// It is there only for an agent that is yet to run: if none ever does, it goes with the last of their tabs.
    #[serde(default)]
    unkept: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    created: Option<Wall>,
    layout: Layout,
    /// What the window here shows of it: the pane that was used last comes last.
    #[serde(default)]
    shown: Vec<Shown>,
}
impl Session {
    fn empty(atlas: bool, pane: PaneId) -> Self {
        Self { atlas, files_only: false, works_in: None, unkept: false, created: None, layout: Layout::empty(pane), shown: vec![Shown { pane, tab: None }] }
    }
    pub fn is_atlas(&self) -> bool {
        self.atlas
    }
    pub fn works_in(&self) -> Option<&OpenIn> {
        self.works_in.as_ref()
    }
}

/// A tab outlives its program, and its number is never used again. Where it is stands in its session's layout, and what it is here:
/// that doesn't depend on its place, and isn't lost with it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Tab {
    pub session: SessionId,
    pub title: Words,
    pub child: Option<u64>,
    #[serde(default)]
    pub kind: Kind,
    /// It goes only with its session: the main tab, and Atlas's own pages.
    #[serde(default)]
    pub stays: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<Its>,
}
/// The kinds of `TabShows`, without what is in them. It says on which side of a session a tab can be. That it agrees with what whoever
/// has the tab keeps of it (a document, an agent, a page), S2 holds: here it is only believed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    #[default]
    Shell,
    Agent,
    Doc,
    Changes,
    Browser,
    App,
    /// One of Atlas's own pages.
    Atlas,
}
impl Tab {
    fn what(&self) -> What {
        What { kind: self.kind, stays: self.stays }
    }
    fn child(&self) -> Option<ChildKey> {
        self.child.and_then(ChildKey::new)
    }
}

/// Programs that may still be using a folder, including a holder whose state isn't known.
pub struct InFolders;
impl workspace::Above for InFolders {
    fn running_in(&self, model: &Model, folder: &model::place::Place) -> bool {
        model[Sessions].tabs.iter().any(|(_, tab)| {
            tab.child().is_some_and(|child| launch::may_run(model, child) != launch::MayRun::No) && workspace::worked_in(model, tab.session).is_some_and(|at| folder.way_to(at).is_some())
        })
    }
    fn open_dock_session(&self, cx: &mut Cx<'_>, project: ProjectId, folder: &model::place::Place) -> Option<SessionId> {
        Some(open::open_dock_session(cx, project, folder.clone()))
    }
}

fn no_session(session: SessionId) -> Refusal {
    Refusal::new(ErrorCode::NotFound, format!("There is no {session}."))
}
fn no_tab(tab: TabId) -> Refusal {
    Refusal::new(ErrorCode::NotFound, format!("There is no {tab}."))
}
impl Sessions {
    pub fn session(&self, session: SessionId) -> Result<&Session, Refusal> {
        self.sessions.get(&session).ok_or_else(|| no_session(session))
    }
    /// (None of a session that this core can't read.)
    pub fn tab(&self, tab: TabId) -> Result<&Tab, Refusal> {
        self.tabs.get(&tab).filter(|tab| self.sessions.get(&tab.session).is_some()).ok_or_else(|| no_tab(tab))
    }
    /// Whether this agent works for the one that started it, also if this core can't read what is known of that.
    pub fn has_child(&self, agent: AgentId) -> bool {
        self.children.find(&agent).is_some()
    }
    /// The session that has this pane.
    pub fn with_pane(&self, pane: PaneId) -> Result<SessionId, Refusal> {
        let found = self.sessions.iter().find(|(_, session)| session.layout.side_of(pane).is_some());
        found.map(|(id, _)| *id).ok_or_else(|| Refusal::new(ErrorCode::NotFound, format!("There is no {pane}.")))
    }
    /// Where a session's tabs are.
    pub fn layout(&self, session: SessionId) -> Result<Cow<'_, Layout>, Refusal> {
        Ok(self.session(session)?.layout.as_far_as(&self.tabs_of(session)))
    }
    /// What somebody has in front of them there. Who has done nothing there yet is shown what the window has.
    pub fn sight(&self, session: SessionId, viewer: Viewer) -> Result<Sight, Refusal> {
        let own = if let Viewer::Client(client) = viewer { self.sights.get(&(session, client)) } else { None };
        if let Some(own) = own {
            return Ok(own.clone());
        }
        let stored = self.session(session)?;
        let mut sight = Sight { panes: stored.shown.clone(), covers: self.covers.get(&session).copied().unwrap_or_default() };
        if let layout @ Cow::Owned(_) = self.layout(session)? {
            sight.settle(&stored.layout, &layout);
        }
        Ok(sight)
    }
    /// From now on whoever looks at this session has their own place there: `shown` says so when somebody comes to it.
    fn has_own_place(&mut self, session: SessionId, viewer: Viewer) -> Result<(), Refusal> {
        let sight = self.sight(session, viewer)?;
        if let Viewer::Client(client) = viewer {
            self.sights.insert((session, client), sight);
        }
        Ok(())
    }
}

/// A provisional session opened in the background for a job handoff.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HandoffSession {
    pub session: SessionId,
    pub tab: TabId,
    pub agent: AgentId,
}

/// Opens a new non-focused provisional session and starts its harness agent in the background.
/// Never moves the user's focus or selected project.
pub fn open_handoff(cx: &mut Cx<'_>, project: Option<ProjectId>, folder: Place, harness_id: HarnessId, title: &str, model_name: Option<Line>, key: Option<Line>) -> Result<HandoffSession, Refusal> {
    let session = begin(cx, false);
    cx.model[Sessions].sessions.change(&session).expect("just begun").unkept = true;
    works_in(cx, session, OpenIn { folder: folder.clone(), project, alone: project.is_none() });
    let tab = cx.new_id();
    let agent = cx.new_id();
    let clean_title = Words::new(title);
    let its = Its { agent, next: None, talked: false, key, whose: None };
    let row = Tab { session, title: clean_title.clone(), child: None, kind: Kind::Agent, stays: true, agent: Some(its) };
    change(cx, session, Change::New { tab, row, to: To::Side(Side::Main), front: Front::Behind, preview: false })?;
    let by = StartedBy::User { role: AgentRole::TabAgent, asked: None };
    let mut wish = start::plain(launch::Owner::Tab(tab), agent, harness_id, by, (folder, project));
    wish.title = Some(activity::Title { text: clean_title, by_user: false });
    wish.chosen.model = model_name;
    wish.size = Some(deckhand_holder_wire::launch::Size { columns: 80, rows: 24, width: 0, height: 0 });
    let start =
        start::Start { tab: Some(tab), agent, no: cx.unit(), by: Caller::Core {}, new: Some(Box::new(wish)), prompt: None, model: None, size: None, pick_model: false, anew: false, again: false };
    if let Err(why) = start.by_itself(cx) {
        let _ = close_handoff(cx, session);
        return Err(why);
    }
    Ok(HandoffSession { session, tab, agent })
}

/// Whether the user has interacted with (focused, visited, typed in, or taken over) a provisional handoff session.
pub fn is_handoff_touched(model: &Model, session: SessionId, tab: TabId, agent: AgentId) -> bool {
    shown::was_visited(model, session) || model[Sessions].typed.get(&tab).is_some() || activity::is_taken_over(model, agent)
}

/// Closes an untouched provisional handoff session and ends its agent cleanly.
/// Returns `true` if the session was still open and closed.
pub fn close_handoff(cx: &mut Cx<'_>, session: SessionId) -> bool {
    if cx.model[Sessions].session(session).is_err() {
        return false;
    }
    let tabs: Vec<TabId> = cx.model[Sessions].tabs.iter().filter(|(_, tab)| tab.session == session).map(|(id, _)| *id).collect();
    let tab_agents: Vec<AgentId> = tabs.iter().filter_map(|tab| cx.model[Sessions].tabs.get(tab)?.agent.as_ref().map(|its| its.agent)).collect();
    for agent in tab_agents {
        agents::ends(cx, agent, &Caller::Core {}, Some("Handoff timed out"));
    }
    if cx.model[Sessions].session(session).is_err() {
        return true;
    }
    let remaining: Vec<TabId> = cx.model[Sessions].tabs.iter().filter(|(_, tab)| tab.session == session).map(|(id, _)| *id).collect();
    let closes = Closes { tabs: remaining, session: Some(session), comments: None, after: cx.unit() };
    change(cx, session, Change::Close(closes)).is_ok()
}

/// Whether a session is still open or any open tab's agent currently holds `conversation`.
pub fn has_open_session_or_conversation(model: &Model, session: Option<SessionId>, conversation: Option<&ConversationId>) -> bool {
    if let Some(conv) = conversation {
        return model[Sessions].tabs.iter().any(|(_, tab)| tab.agent.as_ref().and_then(|its| harness::started(model, its.agent)).and_then(|started| started.conversation.as_ref()) == Some(conv));
    }
    session.is_some_and(|id| model[Sessions].session(id).is_ok())
}

/// Returns the conversation ID currently associated with an agent, if started.
pub fn session_conversation(model: &Model, agent: AgentId) -> Option<ConversationId> {
    harness::started(model, agent).and_then(|started| started.conversation.clone())
}

/// Opens a document tab showing `file` in the caller's current session (creating a session if none is active) and brings it to focus.
pub fn open_doc_tab(cx: &mut Cx<'_>, file: Place, title: &str) -> Result<TabId, Refusal> {
    let session = match shown::current_session(cx).filter(|id| cx.model[Sessions].session(*id).is_ok()) {
        Some(session) => session,
        None => begin(cx, false),
    };
    let side = if cx.model[Sessions].session(session)?.is_atlas() { Side::Main } else { Side::Files };
    let tab = cx.new_id();
    let row = Tab { session, title: Words::new(title), child: None, kind: Kind::Doc, stays: false, agent: None };
    change(cx, session, Change::New { tab, row, to: To::Side(side), front: Front::Keys, preview: false })?;
    docs::shows(cx, tab, file);
    shown::goes_to(cx, session, Some(side));
    Ok(tab)
}

/// A local terminal for the user to log in themselves. No command, no input and no agent token.
pub(crate) fn login_shell(cx: &mut Cx<'_>) -> Result<TabId, Refusal> {
    use crate::model::place::Place;
    use deckhand_holder_wire::launch::{Role, Size};
    let session = {
        let at = shown::at(cx.model, Viewer::Window);
        cx.model[Sessions].sessions.iter().filter(|(id, row)| id.machine.is_none() && !row.is_atlas()).max_by_key(|(id, _)| (Some(**id) == at.session, at.visited(**id))).map(|(id, _)| *id)
    };
    let program = Place::new(launch::users_have(cx.model, "SHELL").unwrap_or("/bin/sh")).map_err(|_| Refusal::new(ErrorCode::NotFound, "No login shell is available."))?;
    let env = launch::Env { is_for: launch::For::User, sets: Default::default() };
    let spec = launch::Spec { program, args: vec![], folder: cx.model.engine.setup().home.clone(), env };
    let plan = launch::LaunchPlan { spec, role: Role::Terminal(Size { columns: 80, rows: 24, width: 0, height: 0 }), placement: Placement::Host, speaks: None };
    let tab = cx.new_id();
    let child = launch::start(cx, launch::Owner::Tab(tab), plan)?;
    let session = session.unwrap_or_else(|| begin(cx, false));
    let row = Tab { session, title: Words::new("Log in with SSH"), child: Some(child.get()), kind: Kind::Shell, stays: false, agent: None };
    change(cx, session, Change::New { tab, row, to: To::Side(Side::Main), front: Front::Keys, preview: false })?;
    shown::goes_to(cx, session, Some(Side::Main));
    Ok(tab)
}

/// The private terminal for an install. It can be the very first tab, before any project exists.
pub(crate) fn install_tab(cx: &mut Cx<'_>, tab: TabId, child: Option<ChildKey>) -> Result<(), Refusal> {
    if let Some(child) = child {
        let session = begin(cx, false);
        let row = Tab { session, title: Words::new("Install"), child: Some(child.get()), kind: Kind::Shell, stays: false, agent: None };
        change(cx, session, Change::New { tab, row, to: To::Side(Side::Main), front: Front::Keys, preview: false })?;
        shown::goes_to(cx, session, Some(Side::Main));
    } else {
        let session = cx.model[Sessions].tab(tab)?.session;
        let alone = cx.model[Sessions].tabs.iter().all(|(id, row)| *id == tab || row.session != session);
        let closes = Closes { tabs: vec![tab], session: alone.then_some(session), comments: None, after: cx.unit() };
        change(cx, session, Change::Close(closes))?;
    }
    Ok(())
}

/// A shell for a test that is about something else. Its session is there from then on.
#[cfg(test)]
pub(crate) fn put(cx: &mut Cx<'_>, tab: TabId, session: SessionId, title: &str, child: Option<u64>) {
    if cx.model[Sessions].session(session).is_err() {
        let empty = Session::empty(false, cx.new_id());
        cx.model[Sessions].sessions.insert(session, empty);
    }
    let row = Tab { session, title: Words::new(title), child, kind: Kind::Shell, stays: false, agent: None };
    if cx.model[Sessions].tab(tab).is_ok() {
        cx.model[Sessions].tabs.insert(tab, row);
    } else {
        change(cx, session, Change::New { tab, row, to: To::Side(Side::Main), front: Front::Shown, preview: false }).unwrap();
    }
}

/// How many columns and rows a terminal has in this pane, as the panes are now for whoever looks at them: ask right before its
/// program starts. (If a client has laid that pane out by then, what it says of it is better.) Nothing, if nobody knows how large
/// the panes are.
pub fn size_of(see: &See<'_>, pane: PaneId) -> Option<(u16, u16)> {
    let sessions = &see.model[Sessions];
    let session = sessions.with_pane(pane).ok()?;
    let covers = sessions.sight(session, Viewer::of(see)).ok()?.covers.contains(&Some(pane));
    let layout = sessions.layout(session).ok()?;
    // (one that covers the others has all of their room)
    let tree = if covers { &Tree::one(pane) } else { layout.tree(layout.side_of(pane)?)? };
    tree.size_of(pane, &terminal::room_for(see)?)
}

/// What it does for the engine.
pub const FOR_ENGINE: above::Tabs = above::Tabs { session_of: |model, tab| Some(model[Sessions].tab(tab).ok()?.session), project_of };
impl Domain for Sessions {
    fn start(cx: &mut Cx<'_>) {
        repair::repair(cx);
        shown::begins(cx);
        mark::begins(cx);
        start::begins(cx);
        shell::begins(cx);
        children::begins(cx);
        again::begins(cx);
        shown::settle(cx);
    }
    fn next(model: &Model, now: Now) -> Option<Moment> {
        let rested = start::rested(model).next().map(|_| now.mono);
        let picker = model[Sessions].pickers.iter().map(|(_, it)| it.next(now.mono)).min();
        [model[Sessions].incoming.get(&()).filter(|i| !i.writing).map(|i| i.until), rested, picker, again::next(model, now), children::next(model), open::next(model), shell::next(model)]
            .into_iter()
            .flatten()
            .min()
    }
    fn due(cx: &mut Cx<'_>) {
        let now = cx.now().mono;
        cx.model[Sessions].incoming.remove_each(|_, i| !i.writing && now >= i.until);
        let rested = start::rested(cx.model).collect();
        start::has_go_on(cx, rested);
        start::pick_models(cx);
        again::due(cx);
        children::due(cx);
        open::due(cx);
        shell::due(cx);
    }
    fn check(model: &Model) {
        copy::check(model);
        Self::check_layouts(model);
        agents::check(model);
        children::check(model);
        checkout::check(model);
        shown::check(model);
        mark::check(model);
        sidebar::check(model);
    }
    /// Whoever was shown anything finds their place again, and how their window was arranged. Also if both are as the window's are: that one
    /// goes on, and theirs doesn't. (Who only asked something, and ends, has nothing here.)
    fn keeps_for(&self, client: ClientId) -> bool {
        self.looked.get(&client).is_some()
    }
    fn hear(cx: &mut Cx<'_>, news: &model::News) {
        if let Some(links::News::Went(link)) = news.of() {
            copy::went(cx, *link);
        }
        shown::hear(cx, news);
        mark::hear(cx, news);
        notice::hear(cx, news);
        history::hear(cx, news);
        start::hear(cx, news);
        shell::hear(cx, news);
        children::hear(cx, news);
        again::hear(cx, news);
        // A new holder has no terminal left to report Exited for a shell from the previous one.
        let ended = match news.of() {
            Some(launch::News::Failed { owner: launch::Owner::Tab(tab), child, .. }) => Some((*tab, *child, None)),
            Some(launch::News::Over { owner: launch::Owner::Tab(tab), child, exit }) => Some((*tab, *child, *exit)),
            _ => None,
        };
        if let Some((tab, child, exit)) = ended
            && cx.model[Sessions].shell_going.get(&tab).is_none()
            && cx.model[Sessions].tab(tab).is_ok_and(|row| row.kind == Kind::Shell && row.child() == Some(child))
        {
            cx.model[Sessions].exits.insert(tab, exit);
            close::program_ended(cx, tab, &exit);
        }
        if let Some(terminal::News::Exited { child, exit }) = news.of() {
            let sessions = &mut cx.model[Sessions];
            let Some(tab) = sessions.tabs.iter().find(|(_, tab)| tab.child() == Some(*child)).map(|(id, _)| *id) else { return };
            sessions.exits.insert(tab, *exit);
            close::program_ended(cx, tab, exit);
        }
        if let Some(links::News::Left(client)) = news.of() {
            cx.model[Sessions].sights.remove_each(|(_, of), _| of == client);
        }
        if let Some(docs::News::Saved { doc, rev, .. }) = news.of() {
            close::text_saved(cx, *doc, rev.clone().map(drop));
        }
        if let Some(workspace::News::Gone(project)) = news.of() {
            sidebar::went(cx, *project);
        }
        // (most of what is seen of an agent changes nothing of this. Its conversation does, if that is another one)
        let is_about_an_agent = match news.of() {
            Some(activity::News::Saw { agent, seen }) => seen.conversation.is_some() && agents::tab_of(cx.model, *agent).is_some_and(|tab| shown::is_seen(cx.model, tab)),
            it => it.is_some(),
        };
        let is_about_a_program = news.of::<launch::News>().is_some() || matches!(news.of(), Some(terminal::News::Exited { .. }));
        let is_about_a_client = news.of::<links::News>().is_some() || matches!(news.of(), Some(settings::News::Front { .. }));
        if is_about_an_agent || is_about_a_program || is_about_a_client {
            shown::settle(cx);
        }
    }
}

/// Whatever is still open that this agent asked beside its work, in its present conversation.
pub fn asks_by(cx: &mut Cx<'_>, agent: AgentId, open: bool) {
    if let Some(tab) = agents::tab_of(cx.model, agent) {
        asks(cx, tab, open);
    }
}

/// The project that a session is in.
pub fn project_of(model: &Model, session: SessionId) -> Option<ProjectId> {
    model[Sessions].sessions.get(&session)?.works_in.as_ref()?.project
}
pub(crate) fn existing_files(model: &Model, folder: &OpenIn) -> Option<SessionId> {
    model[Sessions].sessions.iter().find_map(|(id, row)| (row.files_only && row.works_in() == Some(folder)).then_some(*id))
}
/// Only after the folder or file was found: two opening at once share one session and no failure leaves an empty one.
pub(crate) fn files_session(cx: &mut Cx<'_>, folder: OpenIn) -> SessionId {
    if let Some(id) = existing_files(cx.model, &folder) {
        return id;
    }
    let id = begin(cx, false);
    let row = cx.model[Sessions].sessions.change(&id).expect("just made");
    row.files_only = true;
    row.unkept = true; // the last tab closes it
    works_in(cx, id, folder);
    id
}
/// A session works there from now on.
pub fn works_in(cx: &mut Cx<'_>, session: SessionId, folder: OpenIn) {
    if let Some(row) = cx.model[Sessions].sessions.change(&session) {
        row.works_in = Some(folder.clone());
        workspace::works_in(cx, session, Some(folder));
    }
}
/// Updates a tab's title.
pub fn rename_tab(cx: &mut Cx<'_>, tab: TabId, title: Words) {
    if let Some(row) = cx.model[Sessions].tabs.change(&tab) {
        row.title = title;
    }
}

pub fn tabs(see: &See<'_>) -> Table<TabId, TabRow> {
    let sessions = &see.model[Sessions];
    let row = |id: TabId, tab: &Tab, session: &Session| {
        let shell = || TabShows::Shell(shell::shown(see, id));
        let shows = match sessions.dormant.get(&id) {
            Some(Dormant::Document { path, view }) if let Some(path) = see.file_of(path) => TabShows::Doc(deckhand_protocol::view::DocTab { view: *view, path, doc: None, compared_with: None }),
            Some(Dormant::Atlas { page }) => TabShows::Atlas(deckhand_protocol::view::AtlasTab { page: *page }),
            Some(item) => TabShows::Shell(ShellTab {
                state: ShellState::NotStarted,
                folder: match item {
                    Dormant::Shell { folder } | Dormant::Agent { folder, .. } => see.file_of(folder),
                    _ => None,
                },
                program: match item {
                    Dormant::Agent { harness, .. } => Some(Line::cleaned(harness.as_str())),
                    _ => None,
                },
                exit: None,
            }),
            None => tab.agent.as_ref().map_or_else(shell, |its| TabShows::Agent(agents::shown(see, id, its))),
        };
        TabRow {
            tab: id,
            session: tab.session,
            title: see.line(&tab.title),
            mark: sessions.dots.get(&id).map_or(Mark::Quiet, |dot| dot.mark),
            unseen: sessions.unseen.get(&id).is_some(),
            placement: Placement::Host,
            preview: session.layout.member(id).is_some_and(|member| member.preview),
            pinned: session.is_atlas() && tab.stays,
            shows,
            opened_by: None,
            opened_by_plugin: None,
            report: None,
        }
    };
    // (those of a session that this core can't read are shown to nobody, and an agent's only to whoever may see that)
    Table(sessions.tabs.iter().filter(|(id, _)| agents::may_see(see, **id)).filter_map(|(id, tab)| Some((*id, row(*id, tab, sessions.sessions.get(&tab.session)?)))).collect())
}

/// What a session is called: like the tab that stays, or the first one there. Without any it is its folder's.
fn title(model: &Model, session: SessionId) -> Words {
    let sessions = &model[Sessions];
    let Some(row) = sessions.sessions.get(&session) else { return Words::new("") };
    let tabs = || row.layout.tabs.iter().filter_map(|it| sessions.tabs.get(&it.tab));
    if row.is_atlas() {
        return tabs().find(|tab| tab.stays && tab.kind == Kind::Agent).map_or_else(|| Words::new("Atlas"), |tab| tab.title.clone());
    }
    let folder = || row.works_in.as_ref().map_or("New session", |it| it.folder.name());
    tabs().find(|tab| tab.stays).or_else(|| tabs().next()).map_or_else(|| Words::new(folder()), |tab| tab.title.clone())
}
/// Total elapsed time across open tabs in a status, without exposing any tab contents.
pub fn status_ms(model: &Model, status: Mark, now: Wall) -> f64 {
    model[Sessions]
        .dots
        .iter()
        .filter(|(_, dot)| dot.mark == status || (status == Mark::Waiting && dot.mark == Mark::Question))
        .filter_map(|(_, dot)| dot.since)
        .map(|since| (now.ms() - since.ms()).max(0) as f64)
        .sum()
}
/// All that are open, Atlas's with them. In which order the left column has them stands in `view.navigation`.
pub fn sessions(see: &See<'_>) -> Option<Table<SessionId, SessionRow>> {
    let (viewer, sessions, at) = (Viewer::of(see), &see.model[Sessions], shown::at(see.model, Viewer::of(see)));
    let row = |id: SessionId, session: &Session| {
        let (mark, unseen) = mark::of_session(see, id);
        let is_told = |tab: &TabId| agents::may_see(see, *tab);
        let tabs: Vec<_> = sessions.layout(id).ok()?.tabs.iter().map(|it| it.tab).filter(is_told).collect();
        let its = shown::main_agent(see.model, id).filter(|agent| activity::is_shown(see, *agent)).and_then(|agent| harness::started(see.model, agent));
        let chat = its.and_then(|its| sessions.chats.get(its.conversation.as_ref()?).filter(|it| it.harness == its.harness && activity::Account::same(it.account.as_ref(), its.account.as_ref())));
        let works_in = session.works_in();
        let main = tabs.iter().copied().find(|tab| sessions.tabs.get(tab).is_some_and(|tab| tab.stays));
        let copied = main.and_then(|tab| match sessions.dormant.get(&tab)? {
            Dormant::Agent { conversation, fork_from: Some(_), .. } => conversation.clone(),
            _ => None,
        });
        let row = SessionRow {
            session: id,
            title: see.line(&title(see.model, id)),
            mark,
            unseen,
            placement: Placement::Host,
            missing: chat.is_some_and(|it| it.gone),
            hidden: sidebar::is_hidden(see.model, id),
            main,
            active: sessions.sight(id, viewer).ok()?.in_front().filter(is_told),
            tabs,
            created: session.created.unwrap_or(Wall::at(0)),
            unsent_comments: 0,
            pinned: sidebar::pinned(see.model, id),
            project: works_in.and_then(|it| it.project),
            conversation: its.and_then(|its| its.conversation.clone()).or(copied),
            on_disk: chat.map(|it| !it.gone),
            folder: works_in.and_then(|it| see.file_of(&it.folder)),
            used: at.used(id),
        };
        Some((id, row))
    };
    Some(Table(sessions.sessions.iter().filter(|(id, _)| agents::may_see_session(see, **id)).filter_map(|(id, session)| row(*id, session)).collect()))
}
