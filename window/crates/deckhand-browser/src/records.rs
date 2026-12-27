//! What a page can't know itself: what its row says of the tab, and who asks for something.

use deckhand_protocol::caller::Caller;
use deckhand_protocol::id::{AgentId, PaneId, SessionId};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PageIs {
    pub session: SessionId,
    pub title: String,
    /// the plugin that opened it ("" = none)
    pub opened_by: String,
}

/// Whoever asks for something, as the user knows them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Who {
    pub name: String,
    /// the title of its session
    pub session: Option<String>,
    /// where its own tab is: a page that it opens comes there
    pub pane: Option<PaneId>,
}

#[derive(Clone, Debug)]
pub struct By {
    pub caller: Caller,
    pub who: Who,
}

impl By {
    pub fn new(caller: Caller, who: Who) -> Self {
        Self { caller, who }
    }

    /// Not the user, nor a program of theirs.
    pub fn is_agent(&self) -> bool {
        matches!(self.caller, Caller::Agent { .. } | Caller::Sandboxed { .. } | Caller::Plugin { .. })
    }

    pub fn agent(&self) -> Option<AgentId> {
        if let Caller::Agent { agent, .. } = self.caller { Some(agent) } else { None }
    }

    pub fn name(&self) -> &str {
        if self.who.name.is_empty() { "An agent" } else { &self.who.name }
    }
}

impl Default for By {
    fn default() -> Self {
        Self::new(Caller::UserHere {}, Who::default())
    }
}
