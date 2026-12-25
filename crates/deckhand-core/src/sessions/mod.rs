//! Sessions, tabs and panes: restoring, titles, who needs you, and how notices are shown.

mod close;

pub use close::{Closes, InTabs};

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
    id::{ConversationId, ProjectId, SessionId, TabId},
    table::Table,
    text::Line,
    view::{AttentionView, ConversationRow, DeskView, Mark, NavigationView, ProjectRow, SessionPanes, SessionRow, ShellState, ShellTab, TabRow, TabShows},
};
use serde::{Deserialize, Serialize};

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
        tabs: Kept<TabId, Tab> = "tabs",
        /// Without an `Exit` nobody knows how.
        exits: Live<TabId, Option<Exit>>,
    }
}
#[derive(Debug, Clone)]
pub enum News {
    TabClosed(TabId),
}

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
    pub fn tab(&self, tab: TabId) -> Result<&Tab, Refusal> {
        self.tabs.get(&tab).ok_or_else(|| Refusal::new(ErrorCode::NotFound, format!("There is no {tab}.")))
    }
    #[cfg(test)]
    pub(crate) fn put(&mut self, id: TabId, tab: Tab) {
        self.tabs.insert(id, tab);
    }
}

impl Domain for Sessions {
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
            preview: false,
            pinned: false,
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
pub fn panes(_: &See<'_>) -> Option<Table<SessionId, SessionPanes>> {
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
        ConversationRename ConversationReceiveCopy ShellOpen TabFocus TabKeep TabMove PaneSplit PaneClose PaneFocus PaneResize PaneEqualize PaneZoom ViewFocus
        ViewLayout ViewPanel ViewPanelCollapse ViewSidebar ViewFold ViewSort ViewFilter ViewLeftTab ViewPageDetail ProjectForgetMissing WorktreeRemove
        WorktreeSession ViewExpandRow TerminalSendText TerminalCopySelection;
    // (`AgentReload` and `AgentRestart` say in what they are about whether it is several: `Changed` and `All`. `authority` asks
    // about that. They `warn` only of what would be lost: a turn that runs, or what an agent still has in the background. That is
    // for everybody, the user too)
    agents: AgentResume AgentStop AgentRestart AgentReload;
    files: DockCreate;
}
