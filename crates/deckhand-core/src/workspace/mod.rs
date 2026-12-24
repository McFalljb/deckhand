//! Projects, files, git, worktrees, Dry Docks and the Trash.

use deckhand_protocol::{
    id::ProjectId,
    table::Table,
    view::{FileTreeView, ProjectRow},
};

use crate::{
    engine::command::stubs,
    model::{Domain, rows::state},
    views::See,
};

state! {
    pub struct Workspace {}
}
#[derive(Debug)]
pub enum News {}
impl Domain for Workspace {}

pub fn projects(_: &See<'_>) -> Option<Table<ProjectId, ProjectRow>> {
    None
}
pub fn file_tree(_: &See<'_>) -> Option<FileTreeView> {
    None
}

stubs! {
    desk: ProjectAdd ProjectSelect ProjectRename ProjectForgetMissing ProjectRescan WorkspaceOpen WorkspaceForget WorktreeList WorktreeRemove WorktreeSession
        ViewExpandRow;
    files: FileList FileFind FileSearch FileCreate FileCreateFolder FileMove FileCopy FileTrash FileRestore FileRevealOutside FileCopyPath FileTreeExpand
        FileTreeCollapseAll FileTreeReveal FileTreeSetRoot FileTreeFilter FileTreeHideIgnored FileTreePage ChangesList ChangesSelect ChangesStage ChangesUnstage
        ChangesDiscard ChangesCommit ChangesDiffFile DockCreate DockList DockAddResource DockRemoveResource DockRecipeSave DockRecipeDelete;
}
