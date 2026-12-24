//! What a file, a change or a link opens: it finds the document and the tab for it.

use deckhand_protocol::view::FileTreeView;

use crate::{
    engine::command::stubs,
    model::{Domain, rows::state},
    views::See,
};

state! {
    pub struct Viewer {}
}
#[derive(Debug)]
pub enum News {}
impl Domain for Viewer {}

/// The change that is looked at.
pub fn in_file_tree(_: &See<'_>, _: &mut FileTreeView) {}

stubs! {
    files: FileOpen FileShow ChangesOpen DocOpenMarkdown DocFollowLink ChangesList ChangesSelect ChangesStage ChangesUnstage ChangesDiscard ChangesCommit
        ChangesDiffFile FileTreeReveal DocGoto DocWrap DocViewSource DocScroll;
    desk: WorkspaceOpen;
}
