//! Files, open documents, git changes and Dry Docks.

use crate::{
    frame::Channel,
    id::{DocId, DockId, ProjectId, RecipeId, SessionId, TabId, TrashId},
    image::ImageKind,
    macros::{args, choice, union, wire},
    text::{FileArg, HostPath, Line, Sha256, Text, Wall},
};

// ---- files on disk
args! {
    pub struct FileList { path: FileArg ; ignored: bool, unless: Sha256 }
    pub struct FileFind { query: Line ; root: FileArg, limit: u32 }
    /// In the checkout this client shows. An empty text clears the results.
    pub struct FileSearch { text: Line }
    pub struct FileCreate { path: FileArg }
    pub struct FileCreateFolder { path: FileArg }
    pub struct FileMove { from: FileArg, to: FileArg }
    pub struct FileCopy { from: FileArg, to: FileArg ; unique: bool }
    pub struct FileTrash { paths: Vec<FileArg> }
    pub struct FileRestore { trash: TrashId }
    pub struct FileReveal { path: FileArg }
    pub struct FileCopyPath { path: FileArg }
    pub struct FileOpen { path: FileArg ; line: u32, column: u32, session: SessionId, preview: bool, background: bool }
    /// Beside the user's view, for an agent that wants to show something.
    pub struct FileShow { path: FileArg ; line: u32, anchor: Line, session: SessionId }
}
choice! {
    pub enum EntryKind { File, Folder, Link }
    pub enum GitState { Clean, Modified, Added, Deleted, Renamed, Untracked, Ignored, Conflicted }
}
wire! {
    /// `entries` is left out if the folder is as `unless` said.
    pub struct FileListReply { path: HostPath, hash: Sha256 ; entries: Vec<FileEntry> }
    pub struct FileEntry { name: String, kind: EntryKind ; git: GitState }
    pub struct FileFindReply { root: HostPath, paths: Vec<String>, more: u64, loading: bool }
    pub struct FileCopyReply { path: HostPath, copied: u64, skipped: u64 }
    pub struct FileTrashReply { trashed: Vec<TrashId> }
    pub struct FileShowReply { tab: TabId, session: SessionId, path: HostPath, already_open: bool }
}

// ---- the Files tree of one client
args! {
    pub struct FilesExpand { path: FileArg, expanded: bool }
    pub struct FilesCollapseAll { root: FileArg }
    pub struct FilesReveal { ; path: FileArg, tab: TabId }
    /// Without `path`: the project's own folder again.
    pub struct FilesSetRoot { ; path: FileArg, base: FileArg }
    pub struct FilesFilter { text: Line }
    pub struct FilesHideIgnored { hide: bool }
}

// ---- documents
args! {
    pub struct DocOpen { target: DocTarget ; attach: bool, interactive: bool }
    /// Against the text at `base_rev`: places in bytes, in order, not overlapping.
    pub struct DocEdit { doc: DocId, base_rev: u64, changes: Vec<DocChange> ; group: u64 }
    pub struct DocChange { at: u64, delete: u64, insert: String }
    /// `replacing`: what is on disk, as the user saw it when they chose to write over it.
    pub struct DocSave { doc: DocId, rev: u64 ; replacing: OnDisk }
    /// `losing`: the unsaved revision the user agreed to lose.
    pub struct DocReload { doc: DocId ; losing: u64 }
    pub struct DocKeep { doc: DocId }
    pub struct DocCompare { doc: DocId, with: CompareWith }
    pub struct DocUndo { doc: DocId }
    pub struct DocRedo { doc: DocId }
    pub struct DocClose { doc: DocId ; tab: TabId, losing: u64 }
    pub struct DocRecover { copy: Line, action: RecoverAction }
    /// An image the document shows, by the text that names it there. See `image`.
    pub struct DocImage { doc: DocId, source: String }
    pub struct DocState { doc: DocId }
    pub struct DocGoto { tab: TabId, line: u32 ; column: u32 }
    pub struct DocWrap { tab: TabId, on: bool }
    /// Without `path`: Deckhand's own guide.
    pub struct DocOpenMarkdown { ; path: FileArg, session: SessionId, anchor: Line }
    pub struct DocViewSource { tab: TabId, source: bool }
    pub struct DocScroll { tab: TabId ; anchor: Line, line: u32 }
    pub struct DocFollowLink { tab: TabId, url: Line }

    pub struct DocAtPath { path: FileArg }
    pub struct DocInTab { tab: TabId }
    pub struct DiskHas { hash: Sha256 }
    pub struct DiskHasNothing {}
}
choice! {
    pub enum CompareWith { Disk, Recovery, Head }
    pub enum RecoverAction { Restore, Discard, Compare }
    pub enum LineEnd { Lf, Crlf }
    pub enum DiskState { Same, Changed, Missing }
}
union! {
    "kind"
    pub enum DocTarget {
        Path(DocAtPath) = "path",
        Tab(DocInTab) = "tab",
    }
    "kind"
    /// What is where the document's file should be.
    pub enum OnDisk {
        File(DiskHas) = "file",
        Nothing(DiskHasNothing) = "nothing",
    }
}
wire! {
    /// The whole text at `rev`. `serial` is this client's own, for the order of edits at one place;
    /// `mine` the last revision made of an edit of this client, so it knows whether a lost one was taken.
    pub struct DocOpenReply { doc: DocId, rev: u64, saved_rev: u64, line_end: LineEnd, readonly: bool, text: String, serial: u64, oldest_base: u64 ; mine: u64 }
    pub struct DocEditReply { rev: u64, rebased: bool }
    pub struct DocRevReply { rev: u64 }
    pub struct DocCompareReply { with: CompareWith, text: String }
    pub struct DocCloseReply { closed: bool }
    pub struct DocRecoverReply { ; doc: DocId, text: String, disk: String, diverged: bool }
    /// The image's bytes follow as data on `channel`, then its close.
    pub struct DocImageReply { channel: Channel, kind: ImageKind, bytes: u64, hash: Sha256 }
    pub struct DocStateReply {
        doc: DocId, path: HostPath, rev: u64, saved_rev: u64, line_end: LineEnd, readonly: bool, disk: DiskState
        ; language: Line, line: u32, column: u32
    }
}

// ---- git changes
args! {
    pub struct ChangesOpen { ; session: SessionId, path: FileArg }
    pub struct ChangesList { ; tab: TabId, path: FileArg }
    pub struct ChangesSelect { tab: TabId, file: ChangedFile }
    pub struct ChangesStage { tab: TabId, path: String }
    pub struct ChangesUnstage { tab: TabId, path: String }
    /// By its `@@` line, so a file that changed meanwhile is refused.
    pub struct ChangesStageHunk { tab: TabId, path: String, hunk: Line ; unstage: bool }
    /// `trash`: agreed for a file git doesn't have.
    pub struct ChangesDiscard { tab: TabId, path: String ; trash: bool }
    pub struct ChangesCommit { tab: TabId, message: Text }
    pub struct ChangesDiffFile { tab: TabId, with: CompareWith }
    pub struct ChangedFile { path: String, scope: ChangeScope, staged: bool }
}
choice! {
    pub enum ChangeScope { Uncommitted, Committed }
    pub enum Staged { None, Partly, All }
}
wire! {
    pub struct ChangesListReply { root: HostPath, loading: bool, files: Vec<ChangeRow> ; branch: Line, default_branch: Line, ahead: u64 }
    pub struct ChangeRow {
        path: String, scope: ChangeScope, state: GitState, staged: Staged, binary: bool, credential: bool
        ; added: u64, removed: u64, from: String
    }
}

// ---- Dry Docks
args! {
    pub struct DockCreate { ; name: Line, resources: Vec<DockResource>, recipe: RecipeId, open: bool }
    pub struct DockList { ; query: Line }
    pub struct DockAddResource { dock: DockId, resource: DockResource }
    pub struct DockRemoveResource { dock: DockId, alias: Line }
    pub struct DockRecipeSave { name: Line, resources: Vec<DockResource> ; recipe: RecipeId, description: Line, tools: Vec<super::library::ToolChoice> }
    pub struct DockRecipeDelete { recipe: RecipeId }
    pub struct DockResource { alias: Line, method: DockMethod, source: FileArg ; branch: Line }
}
choice! {
    pub enum DockMethod {
        /// A checkout of its own that shares the repository's history.
        Worktree,
        Copy,
        /// The original itself.
        Symlink,
    }
}
wire! {
    pub struct DockReply { dock: DockId ; project: ProjectId, session: SessionId }
    pub struct DockListReply { docks: Vec<DockRow>, recipes: Vec<RecipeRow> }
    pub struct DockRow { dock: DockId, name: Line, created: Wall, resources: Vec<DockResource> ; project: ProjectId, recipe: RecipeId, folder: HostPath }
    pub struct RecipeRow { recipe: RecipeId, name: Line, resources: Vec<DockResource> ; description: Line }
    pub struct RecipeReply { recipe: RecipeId }
}
