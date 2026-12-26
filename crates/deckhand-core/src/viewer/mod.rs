//! What a file, a change or a link opens: it finds the document and the tab for it.
//!
//! `changes` has the tabs that show what is changed in a checkout. What git says of that, and all that is done with it, is `workspace`'s.

mod changes;

use deckhand_protocol::{id::TabId, view::FileTreeView};

use crate::{
    engine::{Cx, command::stubs},
    model::{self, Domain, rows::state},
    sessions,
    views::See,
    workspace,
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
        if let model::News::Sessions(sessions::News::TabClosed(tab)) = news {
            let of = cx.model.viewer.changes.remove(tab);
            if let Some(of) = of.filter(|of| !cx.model.viewer.changes.iter().any(|(_, it)| it.top == of.top)) {
                workspace::closes_changes(cx, &of.top);
            }
        }
    }
}

/// The change that is looked at.
pub fn in_file_tree(see: &See<'_>, view: &mut FileTreeView) {
    workspace::changes_in_file_tree(see, view);
}

stubs! {
    files: FileOpen FileShow DocOpenMarkdown DocFollowLink ChangesDiffFile FileTreeReveal DocGoto DocWrap DocViewSource DocScroll;
    desk: WorkspaceOpen;
}
