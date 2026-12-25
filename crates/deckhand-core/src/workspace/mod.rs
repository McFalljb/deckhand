//! Projects, files, git, worktrees, Dry Docks and the Trash.

use deckhand_protocol::{
    caller::Caller,
    error::{ErrorCode, Refusal},
    id::ProjectId,
    policy::Reach,
    table::Table,
    view::{FileTreeView, ProjectRow, WorkspacesView},
};

use crate::{
    engine::command::stubs,
    model::{Domain, Model, place::Place, rows::state},
    views::See,
};

state! {
    pub struct Workspace {
        /// What a test lets somebody reach, until `reach` is built: a file or a folder.
        allowed: Live<Place, Allowed>,
    }
}
/// `others`: also whoever isn't the user in this machine's window.
#[derive(Debug, Clone, PartialEq)]
struct Allowed {
    others: bool,
    readonly: bool,
}
#[derive(Debug)]
pub enum News {}
impl Domain for Workspace {}

/// What somebody wants to do with a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum For {
    Read,
    Write,
}
/// A file that somebody may get at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reached {
    /// How far from them it is, for the policy.
    pub at: Reach,
    /// Nobody changes it here: it is Deckhand's own, or a harness's.
    pub readonly: bool,
}
/// Whether this caller gets at a file at all, for this. No other domain has an opinion of its own.
///
/// **A stand-in:** it refuses everything that no test has allowed. P1 builds it, for every kind of act that v1 tells apart.
pub fn reach(model: &Model, who: &Caller, place: &Place, _: For) -> Result<Reached, Refusal> {
    let is_near = |(folder, it): &(&Place, &Allowed)| folder.way_to(place).is_some() && (it.others || *who == Caller::UserHere {});
    let near = model.workspace.allowed.iter().find(is_near);
    let far = || Refusal::new(ErrorCode::OutsideProject, "This file isn't in a project that is open here.");
    near.map(|(_, it)| Reached { at: Reach::AllLocal, readonly: it.readonly }).ok_or_else(far)
}
impl Workspace {
    #[cfg(any(test, feature = "sim"))]
    pub(crate) fn allow(&mut self, place: Place, others: bool, readonly: bool) {
        self.allowed.insert(place, Allowed { others, readonly });
    }
    /// As if its project had been removed.
    #[cfg(test)]
    pub(crate) fn forbid(&mut self, place: &Place) {
        self.allowed.remove(place);
    }
}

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
