//! Sessions, tabs and panes: restoring, titles, who needs you, and how notices are shown.
//!
//! **What others use** is in this file:
//!
//! - `begin` makes a session without tabs, and `change` does everything that becomes of its tabs and panes: a `Change` is
//!   done whole, or refused and nothing of it is.
//! - A new tab says where it goes (`To`) and whether it is in front (`Front`). `To::Side` is right for nearly everybody: an
//!   agent's tab then opens where the agent is, and the user's where they are.
//! - `Sessions::session` and `Sessions::tab` have what is stored, and a session's `layout()` answers where a tab is, what a
//!   pane's strip has and which tab has the keyboard.
//! - `Sessions::visible` says which tabs of a side can be seen, and `size_of` how large a terminal is in a pane.
//! - Who has something in a tab hears before it goes (`InTabs`), and `News::TabClosed` says that it has gone.
//!
//! `membership` holds which tab is where, `tree` how panes share their room, `repair` puts right what was stored, `panes` has the
//! commands, and `close` has what it takes until a tab can go.

mod close;
mod membership;
mod panes;
mod repair;
mod tree;

#[cfg(test)]
mod proofs;

pub use close::{Closes, InTabs};
pub use membership::{Change, Front, Layout, Side, To, begin, change};
pub use panes::panes;

use deckhand_holder_wire::ChildKey;
use deckhand_protocol::{
    activity::Exit,
    authority::Target,
    caller::Placement,
    command::{
        CommandArgs,
        agents::{AgentStart, AgentStarted},
    },
    error::{ErrorCode, Refusal},
    id::{ConversationId, PaneId, ProjectId, SessionId, TabId},
    message::PaneRoom,
    table::Table,
    text::Line,
    view::{AttentionView, ConversationRow, DeskView, Mark, NavigationView, ProjectRow, SessionRow, ShellState, ShellTab, TabRow, TabShows},
};
use serde::{Deserialize, Serialize};

use self::membership::Covers;
use crate::{
    activity, docs,
    engine::{
        Cx, Handle, Outcome,
        command::{not_built, stubs},
    },
    model::{self, Domain, Model, rows::state},
    terminal,
    views::See,
};

state! {
    pub struct Sessions {
        sessions: Kept<SessionId, Session> = "sessions",
        tabs: Kept<TabId, Tab> = "tabs",
        /// Without an `Exit` nobody knows how.
        exits: Live<TabId, Option<Exit>>,
        covers: Live<SessionId, Covers>,
        /// What a test says, until `terminal` keeps it: `Sessions::room`.
        room: Live<(), PaneRoom>,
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
    layout: Layout,
}
impl Session {
    pub fn is_atlas(&self) -> bool {
        self.atlas
    }
    pub fn layout(&self) -> &Layout {
        &self.layout
    }
}

/// A tab outlives its program, and its number is never used again.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Tab {
    pub session: SessionId,
    pub title: Line,
    pub child: Option<u64>,
}
impl Tab {
    fn child(&self) -> Option<ChildKey> {
        self.child.and_then(ChildKey::new)
    }
}

impl Sessions {
    pub fn session(&self, session: SessionId) -> Result<&Session, Refusal> {
        self.sessions.get(&session).ok_or_else(|| Refusal::new(ErrorCode::NotFound, format!("There is no {session}.")))
    }
    pub fn tab(&self, tab: TabId) -> Result<&Tab, Refusal> {
        self.tabs.get(&tab).ok_or_else(|| Refusal::new(ErrorCode::NotFound, format!("There is no {tab}.")))
    }
    /// The session that has this pane.
    pub fn with_pane(&self, pane: PaneId) -> Result<SessionId, Refusal> {
        let found = self.sessions.iter().find(|(_, session)| session.layout.side_of(pane).is_some());
        found.map(|(id, _)| *id).ok_or_else(|| Refusal::new(ErrorCode::NotFound, format!("There is no {pane}.")))
    }
    /// The tabs that whoever looks at this side sees: one for each pane, or only that of the one that covers the others.
    pub fn visible(&self, session: SessionId, side: Side) -> Vec<TabId> {
        let covers = self.covers(session)[side as usize];
        let panes = self.sessions.get(&session).into_iter().flat_map(|session| session.layout.panes_of(side));
        panes.filter(|leaf| covers.is_none_or(|pane| pane == leaf.id)).filter_map(|leaf| leaf.shows).collect()
    }
    fn covers(&self, session: SessionId) -> Covers {
        self.covers.get(&session).copied().unwrap_or_default()
    }
    /// How large all panes together are for whoever looks at them. **A stand-in:** nobody keeps yet what clients say in `Panes`
    /// (`terminal::panes`, W2-E), so nobody knows, and every pane can be split.
    fn room(&self) -> Option<PaneRoom> {
        self.room.get(&()).copied()
    }

    /// A tab for a test that is about something else. Its session is there from then on.
    #[cfg(test)]
    pub(crate) fn put(&mut self, id: TabId, tab: Tab) {
        let mut session = self.sessions.get(&tab.session).cloned().unwrap_or_else(|| {
            // (far from every number that is counted up to)
            Session { atlas: false, layout: Layout::empty(PaneId::here(1_000_000 + tab.session.local.get())) }
        });
        if session.layout.member(id).is_none() {
            session.layout.adopt(id);
            self.sessions.insert(tab.session, session);
        }
        self.tabs.insert(id, tab);
    }
}

/// How many columns and rows a terminal has in this pane, as the panes are now: ask right before its program starts. (If a
/// client has laid that pane out by then, what it says of it is better.) Nothing, if nobody knows how large the panes are.
pub fn size_of(model: &Model, pane: PaneId) -> Option<(u16, u16)> {
    let sessions = &model.sessions;
    let layout = &sessions.session(sessions.with_pane(pane).ok()?).ok()?.layout;
    layout.tree(layout.side_of(pane)?)?.size_of(pane, &sessions.room()?)
}

impl Domain for Sessions {
    fn start(cx: &mut Cx<'_>) {
        repair::repair(cx);
    }
    fn check(model: &Model) {
        model.sessions.check_layouts();
    }
    fn hear(cx: &mut Cx<'_>, news: &model::News) {
        match news {
            model::News::Terminals(terminal::News::Exited { child, exit }) => {
                let sessions = &mut cx.model.sessions;
                let Some(tab) = sessions.tabs.iter().find(|(_, tab)| tab.child() == Some(*child)).map(|(id, _)| *id) else { return };
                sessions.exits.insert(tab, *exit);
                close::program_ended(cx, tab, exit);
            }
            model::News::Docs(docs::News::Saved { doc, rev }) => close::text_saved(cx, *doc, rev.clone().map(drop)),
            _ => {}
        }
    }
}

/// The project that a session is in.
pub fn project_of(_: &Model, _: SessionId) -> Option<ProjectId> {
    None
}

pub fn tabs(see: &See<'_>) -> Table<TabId, TabRow> {
    let sessions = &see.model.sessions;
    let row = |id: TabId, tab: &Tab| {
        let session = sessions.sessions.get(&tab.session);
        let member = session.and_then(|session| session.layout.member(id));
        let exit = sessions.exits.get(&id).copied();
        let state = if exit.is_some() { ShellState::Exited } else { ShellState::Running };
        let shows = TabShows::Shell(ShellTab { state, folder: None, program: None, exit: exit.flatten() });
        TabRow {
            tab: id,
            session: tab.session,
            title: tab.title.clone(),
            mark: Mark::Quiet,
            unseen: false,
            placement: Placement::Host,
            preview: member.is_some_and(|member| member.preview),
            pinned: session.is_some_and(Session::is_atlas) && member.is_some_and(|member| member.stays),
            shows,
            opened_by: None,
            opened_by_plugin: None,
            report: None,
        }
    };
    Table(sessions.tabs.iter().map(|(id, tab)| (*id, row(*id, tab))).collect())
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

/// (It isn't built yet. What it is about begins with this: an agent hears at once that the flags aren't its to give.)
impl Handle for AgentStart {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        activity::flags_are_the_users(self, cx.caller)?;
        Err(not_built(Self::NAME))
    }
    fn run(self, _: &mut Cx<'_>) -> Outcome<AgentStarted> {
        Err(not_built(Self::NAME))
    }
}

stubs! {
    desk: SessionOpen SessionFocus SessionShowNone SessionNextNeedingYou SessionClose SessionHide SessionPin SessionMarkUnread ConversationInfo
        ConversationRename ConversationReceiveCopy ShellOpen ViewFocus ViewLayout ViewPanel ViewPanelCollapse ViewSidebar ViewFold ViewSort ViewFilter ViewLeftTab
        ViewPageDetail ProjectForgetMissing WorktreeRemove
        WorktreeSession ViewExpandRow TerminalSendText TerminalCopySelection;
    agents: AgentResume AgentStop AgentRestart AgentReload;
    files: DockCreate;
}
