//! Terminal emulators and the core's side of the holder's children.

use deckhand_holder_wire::ChildKey;
use deckhand_protocol::{
    activity::Exit,
    message::{Facts, Panes, TerminalAttach, TerminalDetach},
};

use crate::{
    engine::{Cx, LinkId, command::stubs},
    model::{Domain, rows::state},
};

state! {
    pub struct Terminals {
        children: Live<ChildKey, Child>,
    }
}
#[derive(Debug, Clone)]
pub enum News {
    /// Its program has ended, and so has its output.
    Exited { child: ChildKey, exit: Exit },
}
impl Domain for Terminals {}

/// How large each pane is on a client's screen.
pub fn panes(_: &mut Cx<'_>, _: LinkId, _: Panes) {}
/// What only a client knows of itself.
pub fn facts(_: &mut Cx<'_>, _: LinkId, _: Facts) {}
/// A client shows a terminal from now on.
pub fn attach(_: &mut Cx<'_>, _: LinkId, _: TerminalAttach) {}
pub fn detach(_: &mut Cx<'_>, _: LinkId, _: TerminalDetach) {}

#[derive(Debug, Clone, PartialEq)]
pub struct Child {
    /// What runs in front of the shell.
    program: Option<String>,
    stopping: bool,
}

impl Terminals {
    pub fn running(&self, child: ChildKey) -> Option<&str> {
        self.children.get(&child)?.program.as_deref()
    }
    #[cfg(test)]
    pub(crate) fn put(&mut self, child: ChildKey, program: &str) {
        self.children.insert(child, Child { program: Some(program.into()), stopping: false });
    }
    #[cfg(test)]
    pub(crate) fn is_stopping(&self, child: ChildKey) -> bool {
        self.children.get(&child).is_some_and(|child| child.stopping)
    }
}

/// Ends it. `Exited` follows.
pub fn stop(cx: &mut Cx<'_>, child: ChildKey) {
    if let Some(child) = cx.model.terminal.children.change(&child) {
        child.stopping = true;
    }
}

stubs! {
    desk: TerminalSendText TerminalCopySelection TerminalOpenLink HolderReplace HolderRecover HolderRestart SetupRefreshShellEnv;
}

#[cfg(test)]
pub(crate) fn exited(cx: &mut Cx<'_>, child: ChildKey, exit: Exit) {
    cx.model.terminal.children.remove(&child);
    cx.tell(News::Exited { child, exit });
}
