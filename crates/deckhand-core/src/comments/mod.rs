//! Comments on pages, apps, documents and changes. Each belongs to a session, and goes to its agent.

use deckhand_protocol::{
    command::desk::CommentsFate,
    error::{ErrorCode, Refusal},
    id::{CommentId, SessionId, TabId},
    table::Table,
    view::SessionRow,
};

use crate::{
    engine::{Cx, UnitNo, Warning, command::stubs},
    model::{Domain, rows::state},
    sessions::{Closes, InTabs},
    views::See,
};

state! {
    pub struct Comments {
        /// Those that no agent was sent yet.
        unsent: Live<CommentId, Unsent>,
    }
}
#[derive(Debug, Clone, PartialEq)]
pub struct Unsent {
    /// Where it was made.
    tab: TabId,
    /// In which unit it was written, or changed last.
    since: UnitNo,
}

/// Those in tabs that close.
pub struct InClosing;
impl InTabs for InClosing {
    fn lost(&self, cx: &Cx<'_>, closes: &Closes) -> Result<Option<Warning>, Refusal> {
        let these: Vec<_> = cx.model[Comments].unsent.iter().filter(|(_, it)| closes.tabs.contains(&it.tab)).collect();
        let decided = closes.comments.filter(|_| these.iter().all(|(_, it)| it.since <= closes.after));
        let count = these.len();
        let words = if count == 1 { "A comment there wasn't sent to its agent".into() } else { format!("{count} comments there weren't sent to their agent") };
        match decided {
            _ if count == 0 => Ok(None),
            None => Err(Refusal::new(ErrorCode::UnsentComments, format!("{words}."))),
            Some(CommentsFate::Send) if closes.session.is_some() => Err(Refusal::new(ErrorCode::NotNow, "The agent ends with its session. Send the comments before you close it, or drop them.")),
            Some(CommentsFate::Send) => Err(Refusal::new(ErrorCode::Unsupported, "This Deckhand can't send comments yet.")),
            // (the user has said so)
            Some(CommentsFate::Drop) if cx.caller.is_user() => Ok(None),
            Some(CommentsFate::Drop) => Ok(Some(Warning::new(&these.iter().map(|(id, _)| *id).collect::<Vec<_>>(), format!("{words}, and would be lost.")))),
        }
    }
    fn let_go(&self, cx: &mut Cx<'_>, closes: &Closes) {
        cx.model[Comments].unsent.remove_each(|_, it| closes.tabs.contains(&it.tab));
    }
}
#[cfg(test)]
impl Comments {
    pub(crate) fn waiting(&self) -> usize {
        self.unsent.len()
    }
}
#[cfg(test)]
pub(crate) fn comment(cx: &mut Cx<'_>, tab: TabId) {
    let (id, since) = (cx.new_id(), cx.unit());
    cx.model[Comments].unsent.insert(id, Unsent { tab, since });
}
/// The user writes something else in those of a tab.
#[cfg(test)]
pub(crate) fn edit(cx: &mut Cx<'_>, tab: TabId) {
    let now = cx.unit();
    cx.model[Comments].unsent.change_each(|_, it| it.since = if it.tab == tab { now } else { it.since });
}
#[derive(Debug)]
pub enum News {}
impl Domain for Comments {}

/// How many wait to be sent.
pub fn in_sessions(_: &See<'_>, _: &mut Table<SessionId, SessionRow>) {}

stubs! {
    Comments;
    agents: CommentAdd CommentEdit CommentDelete CommentResolve CommentClear CommentSend CommentKeep CommentList CommentTake;
}
