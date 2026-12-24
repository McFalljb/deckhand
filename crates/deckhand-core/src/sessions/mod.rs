//! Sessions, tabs and panes: restoring, titles, who needs you, and how notices are shown.

mod close;

use deckhand_holder_wire::ChildKey;
use deckhand_protocol::{
    activity::Exit,
    caller::Placement,
    error::{ErrorCode, Refusal},
    id::{SessionId, TabId},
    table::Table,
    text::Line,
    view::{Mark, ShellState, ShellTab, TabRow, TabShows},
};
use serde::{Deserialize, Serialize};

use crate::{
    engine::Cx,
    model::{self, Domain, rows::state},
    terminal,
    views::See,
};

state! {
    pub struct Sessions {
        tabs: Kept<TabId, Tab> = "tabs",
        exits: Live<TabId, Exit>,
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
        if let model::News::Terminals(terminal::News::Exited { child, exit }) = news {
            let sessions = &mut cx.model.sessions;
            let Some(tab) = sessions.tabs.iter().find(|(_, tab)| tab.child() == Some(*child)).map(|(id, _)| *id) else { return };
            sessions.exits.insert(tab, exit.clone());
            close::program_ended(cx, tab, exit);
        }
    }
}

pub fn tabs(see: &See<'_>) -> Table<TabId, TabRow> {
    let sessions = &see.model.sessions;
    let row = |id: TabId, tab: &Tab| {
        let exit = sessions.exits.get(&id).cloned();
        let state = if exit.is_some() { ShellState::Exited } else { ShellState::Running };
        let shows = TabShows::Shell(ShellTab { state, folder: None, program: None, exit });
        TabRow {
            tab: id,
            session: tab.session,
            title: tab.title.clone(),
            mark: Mark::Quiet,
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
