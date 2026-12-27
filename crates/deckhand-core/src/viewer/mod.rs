//! What a file, a change or a link opens: it finds the document and the tab for it.
//!
//! `changes` has the tabs that show what is changed in a checkout. What git says of that, and all that is done with it, is `workspace`'s.

mod changes;
#[cfg(test)]
mod proofs;

use deckhand_protocol::id::TabId;

use crate::{
    engine::{Cx, command::stubs},
    model::{self, Domain, rows::state},
    sessions, workspace,
};

state! {
    pub struct Viewer {
        /// The checkout of each Changes tab.
        changes: Kept<TabId, workspace::InCheckout> = "changes_tabs",
    }
}
#[derive(Debug)]
pub enum News {}
impl Domain for Viewer {
    fn hear(cx: &mut Cx<'_>, news: &model::News) {
        if let Some(sessions::News::TabClosed(tab)) = news.of() {
            let of = cx.model[Viewer].changes.remove(tab);
            if let Some(of) = of.filter(|of| !cx.model[Viewer].changes.iter().any(|(_, it)| it.top == of.top)) {
                workspace::closes_changes(cx, &of.top);
            }
        }
    }
}

stubs! {
    Viewer;
    files: FileOpen FileShow DocOpenMarkdown DocFollowLink ChangesDiffFile FileTreeReveal DocGoto DocWrap DocViewSource DocScroll;
    desk: WorkspaceOpen;
}
