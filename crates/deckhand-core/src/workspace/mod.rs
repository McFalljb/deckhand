//! Projects, files, git, worktrees, Dry Docks and the Trash.

use deckhand_protocol::{
    id::ProjectId,
    table::Table,
    view::{FileTreeView, ProjectRow, WorkspacesView},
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

/// The recent folders and the Dry Docks.
pub fn in_workspaces(_: &See<'_>, _: &mut WorkspacesView) {}

stubs! {
    desk: ProjectAdd ProjectSelect ProjectRename ProjectRescan WorkspaceForget WorktreeList;
    files: FileList FileFind FileSearch FileCreate FileCreateFolder FileMove FileCopy FileTrash FileRestore FileRevealOutside FileCopyPath FileTreeExpand
        FileTreeCollapseAll FileTreeSetRoot FileTreeFilter FileTreeHideIgnored FileTreePage DockList DockAddResource DockRemoveResource DockRecipeSave
        DockRecipeDelete;
}
