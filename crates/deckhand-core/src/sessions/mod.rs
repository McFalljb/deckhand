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
mod checkout;
mod children;
mod close;
mod membership;
mod panes;
mod repair;
mod results;
mod sight;
mod start;
mod tree;

#[cfg(test)]
pub(crate) mod proofs;

pub use again::Later;
pub use agents::Its;
pub use children::Child;
pub use close::{Closes, InTabs};
pub use membership::{Change, Front, Layout, Side, To, begin, change};
pub use panes::panes;
pub use sight::{Sight, Viewer};
pub use start::opens_again;

use std::borrow::Cow;

use deckhand_holder_wire::{ChildKey, Moment};
use deckhand_protocol::{
    activity::Exit,
    caller::Placement,
    error::{ErrorCode, Refusal},
    id::{AgentId, ClientId, ConversationId, PaneId, ProjectId, SessionId, TabId},
    table::Table,
    text::Text,
    view::{AttentionView, ConversationRow, DeskView, Mark, NavigationView, ProjectRow, SessionRow, ShellState, ShellTab, TabRow, TabShows},
};
use serde::{Deserialize, Serialize};

use self::{
    membership::What,
    sight::{Covers, Shown},
    tree::Tree,
};
use crate::{
    docs,
    engine::{Cx, Now, UnitNo, command::stubs, links},
    model::{self, Domain, Model, place::Words, rows::state},
    terminal,
    views::See,
    workspace::{self, OpenIn},
};

state! {
    pub struct Sessions {
        sessions: Kept<SessionId, Session> = "sessions",
        tabs: Kept<TabId, Tab> = "tabs",
        /// Without an `Exit` nobody knows how.
        exits: Live<TabId, Option<Exit>>,
        /// What the window here has in front of it stands in the session's row, but for this.
        covers: Live<SessionId, Covers>,
        /// What the others have in front of them, since they did something there. It goes with their client.
        sights: Live<(SessionId, ClientId), Sight>,
        /// Which start is at it for an agent, from its first moment until the holder is told. No two are for the same.
        going: Live<AgentId, UnitNo>,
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
        children: Kept<AgentId, Child> = "agent_children",
        /// Since when each of them is at work, if it is.
        works: Live<AgentId, Moment>,
        /// This core has looked for results that nobody has any more.
        swept: Live<(), ()>,
    }
}
#[derive(Debug, Clone)]
pub enum News {
    TabClosed(TabId),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Session {
    /// Atlas's own. It has no side for files, and only the user arranges it.
    #[serde(default)]
    atlas: bool,
    /// Where it works.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    works_in: Option<OpenIn>,
    /// It is there only for an agent that is yet to run: if none ever does, it goes with the last of their tabs.
    #[serde(default)]
    unkept: bool,
    layout: Layout,
    /// What the window here shows of it: the pane that was used last comes last.
    #[serde(default)]
    shown: Vec<Shown>,
}
impl Session {
    fn empty(atlas: bool, pane: PaneId) -> Self {
        Self { atlas, works_in: None, unkept: false, layout: Layout::empty(pane), shown: vec![Shown { pane, tab: None }] }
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
    /// Whether this agent works for the one that started it.
    pub fn has_child(&self, agent: AgentId) -> bool {
        self.children.get(&agent).is_some()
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
    /// From now on whoever looks at this session has their own place there: S4 says so when somebody comes to it.
    pub fn has_own_place(&mut self, session: SessionId, viewer: Viewer) -> Result<(), Refusal> {
        let sight = self.sight(session, viewer)?;
        if let Viewer::Client(client) = viewer {
            self.sights.insert((session, client), sight);
        }
        Ok(())
    }
}

/// A shell for a test that is about something else. Its session is there from then on.
#[cfg(test)]
pub(crate) fn put(cx: &mut Cx<'_>, tab: TabId, session: SessionId, title: &str, child: Option<u64>) {
    if cx.model.sessions.session(session).is_err() {
        let empty = Session::empty(false, cx.new_id());
        cx.model.sessions.sessions.insert(session, empty);
    }
    let row = Tab { session, title: Words::new(title), child, kind: Kind::Shell, stays: false, agent: None };
    if cx.model.sessions.tab(tab).is_ok() {
        cx.model.sessions.tabs.insert(tab, row);
    } else {
        change(cx, session, Change::New { tab, row, to: To::Side(Side::Main), front: Front::Shown, preview: false }).unwrap();
    }
}

/// How many columns and rows a terminal has in this pane, as the panes are now for whoever looks at them: ask right before its
/// program starts. (If a client has laid that pane out by then, what it says of it is better.) Nothing, if nobody knows how large
/// the panes are.
pub fn size_of(see: &See<'_>, pane: PaneId) -> Option<(u16, u16)> {
    let sessions = &see.model.sessions;
    let session = sessions.with_pane(pane).ok()?;
    let covers = sessions.sight(session, Viewer::of(see)).ok()?.covers.contains(&Some(pane));
    let layout = sessions.layout(session).ok()?;
    // (one that covers the others has all of their room)
    let tree = if covers { &Tree::one(pane) } else { layout.tree(layout.side_of(pane)?)? };
    tree.size_of(pane, &terminal::room_for(see)?)
}

impl Domain for Sessions {
    fn start(cx: &mut Cx<'_>) {
        repair::repair(cx);
        start::begins(cx);
        children::begins(cx);
        again::begins(cx);
    }
    fn next(model: &Model, now: Now) -> Option<Moment> {
        let rested = start::rested(model).next().map(|_| now.mono);
        [rested, again::next(model, now), children::next(model)].into_iter().flatten().min()
    }
    fn due(cx: &mut Cx<'_>) {
        let rested = start::rested(cx.model).collect();
        start::has_go_on(cx, rested);
        again::due(cx);
        children::due(cx);
    }
    fn check(model: &Model) {
        Self::check_layouts(model);
        agents::check(model);
        children::check(model);
        checkout::check(model);
    }
    fn keeps_for(&self, client: ClientId) -> bool {
        self.sights.iter().any(|((_, of), _)| *of == client)
    }
    fn hear(cx: &mut Cx<'_>, news: &model::News) {
        start::hear(cx, news);
        children::hear(cx, news);
        again::hear(cx, news);
        match news {
            model::News::Terminals(terminal::News::Exited { child, exit }) => {
                let sessions = &mut cx.model.sessions;
                let Some(tab) = sessions.tabs.iter().find(|(_, tab)| tab.child() == Some(*child)).map(|(id, _)| *id) else { return };
                sessions.exits.insert(tab, *exit);
                close::program_ended(cx, tab, exit);
            }
            model::News::Links(links::News::Left(client)) => _ = cx.model.sessions.sights.remove_each(|(_, of), _| of == client),
            model::News::Docs(docs::News::Saved { doc, rev }) => close::text_saved(cx, *doc, rev.clone().map(drop)),
            _ => {}
        }
    }
}

/// The project that a session is in.
pub fn project_of(model: &Model, session: SessionId) -> Option<ProjectId> {
    model.sessions.sessions.get(&session)?.works_in.as_ref()?.project
}
/// A session works there from now on.
pub fn works_in(cx: &mut Cx<'_>, session: SessionId, folder: OpenIn) {
    if let Some(row) = cx.model.sessions.sessions.change(&session) {
        row.works_in = Some(folder.clone());
        workspace::works_in(cx, session, Some(folder));
    }
}

pub fn tabs(see: &See<'_>) -> Table<TabId, TabRow> {
    let sessions = &see.model.sessions;
    let row = |id: TabId, tab: &Tab, session: &Session| {
        let exit = sessions.exits.get(&id).copied();
        let state = if exit.is_some() { ShellState::Exited } else { ShellState::Running };
        let shell = || TabShows::Shell(ShellTab { state, folder: None, program: None, exit: exit.flatten() });
        let shows = tab.agent.as_ref().map_or_else(shell, |its| TabShows::Agent(agents::shown(see, id, its)));
        TabRow {
            tab: id,
            session: tab.session,
            title: see.line(&tab.title),
            mark: Mark::Quiet,
            unseen: false,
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

pub fn sessions(_: &See<'_>) -> Option<Table<SessionId, SessionRow>> {
    None
}
pub fn history(_: &See<'_>) -> Option<Table<ConversationId, ConversationRow>> {
    None
}
pub fn attention(_: &See<'_>) -> Option<AttentionView> {
    None
}
pub fn desk(_: &See<'_>) -> Option<DeskView> {
    None
}
pub fn navigation(_: &See<'_>) -> Option<NavigationView> {
    None
}

/// How its sessions are, and whether it is pinned or hidden.
pub fn in_projects(_: &See<'_>, _: &mut Table<ProjectId, ProjectRow>) {}

stubs! {
    desk: SessionOpen SessionFocus SessionShowNone SessionNextNeedingYou SessionClose SessionHide SessionPin SessionMarkUnread ConversationInfo
        ConversationRename ConversationReceiveCopy ShellOpen ViewFocus ViewLayout ViewPanel ViewPanelCollapse ViewSidebar ViewFold ViewSort ViewFilter ViewLeftTab
        ViewPageDetail ProjectForgetMissing WorktreeRemove
        WorktreeSession ViewExpandRow TerminalSendText TerminalCopySelection;
    files: DockCreate;
}
