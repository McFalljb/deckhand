//! Files, open documents, git changes and Dry Docks.

use super::desk::DocDecision;
use crate::{
    id::{DocId, DockId, ProjectId, RecipeId, SessionId, TabId, TrashId},
    image::ImageKind,
    limits::{DOC_EDIT_BYTES_MAX, DOC_OPS_MAX, IMAGE_SOURCE_BYTES_MAX, SEARCH_BYTES_MAX},
    macros::{args, checked, choice, union, wire},
    number::{Count, Positive, Serial},
    stream::Streamed,
    text::{FileArg, Heading, HostPath, Line, Sha256, Text, Wall, WebAddress},
    which::{OneTab, OrAll},
};

// ---- files on disk
args! {
    pub struct FileList { path: FileArg ; ignored: bool }
    pub struct FileFind { query: Line ; root: FileArg, limit: Positive }
    pub struct FileCreate { path: FileArg }
    pub struct FileCreateFolder { path: FileArg }
    pub struct FileMove { from: FileArg, to: FileArg }
    pub struct FileCopy { from: FileArg, to: FileArg ; unique: bool }
    pub struct FileTrash { paths: Vec<FileArg> ; undoable: bool }
    pub struct FileRestore { trash: TrashId }
    pub struct FileRevealOutside { path: FileArg }
    pub struct FileCopyPath { path: FileArg }
    /// `unsaved`: about the document in the preview that this one takes the place of.
    pub struct FileOpen { path: FileArg ; line: Positive, column: Positive, session: SessionId, preview: bool, background: bool, unsaved: Vec<DocDecision> }
}
checked! {
    /// In the checkout this client shows. An empty text clears the results.
    pub struct FileSearch { text: Text }
    /// Beside the user's view, for an agent that wants to show something. `press`: the press of a row in its panel (`UsePanel`) that this
    /// file is for, so whoever pressed is taken to it. That is good for one file, and until that call is answered: then it is `stale`.
    pub struct FileShow { path: FileArg ; line: Positive, anchor: Heading, session: SessionId, press: Count }
}
impl FileSearch {
    pub fn check(&self) -> Result<(), &'static str> {
        let text = self.text.as_str();
        if text.len() > SEARCH_BYTES_MAX || text.contains(['\n', '\r']) { Err("`text`: a part of one line, of at most 4096 bytes") } else { Ok(()) }
    }
}
impl FileShow {
    pub fn check(&self) -> Result<(), &'static str> {
        if self.line.is_some() && self.anchor.is_some() { Err("`anchor`: it doesn't go with a `line`") } else { Ok(()) }
    }
}
choice! {
    pub enum EntryKind { File, Folder, Link }
    pub enum GitState { Clean, Modified, Added, Deleted, Renamed, Untracked, Ignored, Conflicted }
}
wire! {
    /// `git_pending`: git hasn't said yet what was changed, so ask again. What is ignored it has. `more`: so many aren't here.
    /// `problem`: why there can be others besides.
    pub struct FileListReply { path: FileArg, git_pending: bool, entries: Vec<FileEntry> ; more: Count, problem: Line }
    pub struct FileEntry { name: String, kind: EntryKind ; git: GitState }
    /// `paths`: from `root`, the best first. `more`: so many others fit, as far as somebody looked: they
    /// stop at 1,000. `problem`: why there can be some that nobody saw.
    pub struct FileFindReply { root: FileArg, paths: Vec<String>, more: Count, loading: bool ; problem: Line }
    /// `skipped`: what is never copied, like a socket. `failed`: what should have been.
    pub struct FileCopyReply { path: FileArg, copied: Count, skipped: Vec<PathProblem>, failed: Vec<PathProblem> ; stopped: Line }
    pub struct PathProblem { path: FileArg, why: Line }
    pub struct FileTrashReply { trashed: Vec<TrashedFile>, failed: Vec<PathProblem> }
    pub struct TrashedFile { path: FileArg ; trash: TrashId }
    pub struct FileShowReply { tab: TabId, session: SessionId, path: FileArg, shown_as: crate::view::DocView, already_open: bool }
}

// ---- the Files tree of one client
args! {
    pub struct FileTreeExpand { path: FileArg, expanded: bool }
    pub struct FileTreeCollapseAll { root: FileArg }
    pub struct FileTreeReveal { ; path: FileArg, tab: TabId }
    /// Without `path`: the project's own folder again.
    pub struct FileTreeSetRoot { ; path: FileArg, base: FileArg }
    pub struct FileTreeFilter { text: Line }
    pub struct FileTreeHideIgnored { hide: bool }
    pub struct FileTreePage { page: u32 }
}

// ---- documents
checked! {
    /// Against the text at `base_rev`: places in bytes, in order, not overlapping. `group`: edits of one are
    /// undone together. `changes` can be none if it has one: others took away all that this step did, and an undo
    /// behind it is of this step. If its answer never came, `mine` and `oldest_base` of a new `doc.open` say whether it
    /// was taken.
    pub struct DocEdit { doc: DocId, base_rev: Count, changes: Vec<DocChange> ; group: Serial }
    /// An image the document shows, by the text that names it there. See `image`.
    pub struct DocImage { doc: DocId, source: String }
}
impl DocEdit {
    pub fn check(&self) -> Result<(), &'static str> {
        if self.changes.len() > DOC_OPS_MAX || self.changes.iter().map(|change| change.insert.len()).sum::<usize>() > DOC_EDIT_BYTES_MAX {
            return Err("one edit has at most 1000 changes and 1 MiB of text: send several");
        }
        Ok(())
    }
}
impl DocImage {
    pub fn check(&self) -> Result<(), &'static str> {
        let fits = (1..=IMAGE_SOURCE_BYTES_MAX).contains(&self.source.len()) && !self.source.contains('\0');
        if fits { Ok(()) } else { Err("an image is named by 1 to 4096 bytes, none of them zero") }
    }
}
args! {
    /// `attach`: this client keeps a view of it, and gets every batch of the others as `doc.patch` until it lets
    /// go with `doc.close`. `interactive`: the one of its views that the user types in. **`doc.patch` and `doc.anew` of a document can
    /// come before its text is there: keep them. Apply the patches after its `rev`, and after a `doc.anew` with a later one open it again.**
    pub struct DocOpen { target: DocTarget ; attach: bool, interactive: bool }
    pub struct DocChange { at: Count, delete: Count, insert: String }
    /// `replacing`: what is on disk, as the user saw it when they chose to write over it.
    pub struct DocSave { doc: DocId, rev: Count ; replacing: OnDisk }
    /// `losing`: the unsaved revision the user agreed to lose.
    pub struct DocReload { doc: DocId ; losing: Count }
    pub struct DocKeep { doc: DocId }
    pub struct DocCompare { doc: DocId, with: CompareWith }
    pub struct DocUndo { doc: DocId }
    pub struct DocRedo { doc: DocId }
    /// `all`: every view of it that this client has. Nobody else's, and a tab that shows it still does. `losing`: the unsaved
    /// revision that may go if nobody has it open then. Only the user may say so, and whoever wrote all that is unsaved.
    pub struct DocClose { doc: DocId, which: OrAll<OneTab> ; losing: Count }
    /// `copy`: a key of the view `recoverable`.
    pub struct DocRecover { copy: String, action: RecoverAction }
    /// The core has the window answer this (`message::TabCall`). **It answers only after it has sent everything that was
    /// typed in the document:** closing, saving and quitting rely on it.
    pub struct DocState { target: DocTarget }
    pub struct DocGoto { tab: TabId, line: Positive ; column: Positive }
    pub struct DocWrap { tab: TabId, on: bool }
    /// Without `path`: Deckhand's own guide.
    pub struct DocOpenMarkdown { ; path: FileArg, session: SessionId, anchor: Heading }
    pub struct DocViewSource { tab: TabId, source: bool }
    pub struct DocScroll { tab: TabId ; anchor: Heading, line: Positive }
    pub struct DocFollowLink { tab: TabId, url: WebAddress }

    pub struct DocAtPath { path: FileArg }
    pub struct DocInTab { tab: TabId }
    /// `for_tab`: the client's view of it is this tab's, if that still shows it.
    pub struct DocOfId { doc: DocId ; for_tab: TabId }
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
    /// `path` and `tab`: whichever document that is now. `doc`: this very one, or `not_found`. No other ever has its id, not after a
    /// restart either. So whoever has something of a document that isn't sent asks by that.
    pub enum DocTarget {
        Path(DocAtPath) = "path",
        Tab(DocInTab) = "tab",
        Doc(DocOfId) = "doc",
    }
    "kind"
    /// What is where the document's file should be.
    pub enum OnDisk {
        File(DiskHas) = "file",
        Nothing(DiskHasNothing) = "nothing",
    }
}
/// Whether a document has text that is only in Deckhand. `saved`, wherever a document is spoken of, is the revision
/// that its file has. It is left out when the file has none of them: after *Keep mine*, when somebody else's text is
/// there. (A file that is gone is `DiskState::Missing`. It doesn't make a saved text unsaved, as in v1.)
pub fn unsaved(rev: Count, saved: Option<Count>) -> bool {
    saved != Some(rev)
}

wire! {
    /// The whole text at `rev`. `serial` is this client's own, for the order of edits at one place;
    /// `mine` the last revision made of an edit of this client, and `oldest_base` how far back that is known, so
    /// it can tell whether one whose answer never came was taken.
    pub struct DocOpenReply { doc: DocId, rev: Count, line_end: LineEnd, readonly: bool, text: Streamed, serial: Serial, oldest_base: Count ; saved: Count, mine: Count }
    pub struct DocEditReply { rev: Count, rebased: bool }
    pub struct DocRevReply { rev: Count }
    /// `disk`: what is in the file now.
    pub struct DocSaveReply { saved: Count, disk: Sha256 }
    /// `rev`: the document's, when the other text was read.
    pub struct DocCompareReply { with: CompareWith, rev: Count, text: Streamed }
    /// `closed`: the core doesn't have it any more. `why` it does although its text is saved and nobody else has it open.
    pub struct DocCloseReply { closed: bool ; why: Line }
    /// `text`: the copy's, `disk`: the file's. `diverged`: that isn't what the copy was made from.
    pub struct DocRecoverReply { ; doc: DocId, text: Streamed, disk: Streamed, diverged: bool, missing: bool }
    pub struct DocImageReply { kind: ImageKind, image: Streamed }
    /// From `tab` on: of the editor that was asked about, or that the user looked at last.
    pub struct DocStateReply {
        doc: DocId, path: FileArg, rev: Count, line_end: LineEnd, readonly: bool, disk: DiskState, lines: Count, bytes: Count
        ; saved: Count, language: Line, indent: Line, git: DocGit, tab: TabId, shown_as: crate::view::DocView, line: u32, column: u32, selection: DocSelection, visible: LineRange, wrap: bool
    }
    /// Lines that differ from the last commit.
    pub struct DocGit { tracked: bool, added: Count, modified: Count, removed: Count }
    /// `text` is cut when it is long.
    pub struct DocSelection { from: DocPlace, to: DocPlace, bytes: Count, text: String }
    pub struct DocPlace { line: u32, column: u32 }
    pub struct LineRange { from: u32, to: u32 }
}

// ---- git changes
args! {
    pub struct ChangesOpen { ; session: SessionId, path: FileArg }
    pub struct ChangesList { ; tab: TabId, path: FileArg }
    pub struct ChangesSelect { tab: TabId, change: SelectedChange }
    /// `hunk`: only that part, by its `@@` line, so a file that changed meanwhile is refused.
    pub struct ChangesStage { tab: TabId, file: ChangedFile ; hunk: Line }
    pub struct ChangesUnstage { tab: TabId, file: ChangedFile ; hunk: Line }
    /// `trash`: agreed for a file git doesn't have.
    pub struct ChangesDiscard { tab: TabId, file: ChangedFile ; trash: bool }
    pub struct ChangesCommit { tab: TabId, message: Text }
    pub struct ChangesDiffFile { tab: TabId, with: CompareWith }
    /// A change goes by its path and what it is: one deleted in the index and there again is two.
    pub struct ChangedFile { path: String, state: GitState }
    pub struct SelectedChange { file: ChangedFile, scope: ChangeScope, staged: bool }
}
choice! {
    pub enum ChangeScope { Uncommitted, Committed }
    pub enum Staged { None, Partly, All }
}
wire! {
    pub struct ChangesListReply { root: FileArg, loading: bool, files: Vec<ChangeRow>, truncated: bool ; branch: Line, default_branch: Line, ahead: Count, problem: Line }
    pub struct ChangeRow {
        file: ChangedFile, scope: ChangeScope, staged: Staged, binary: bool, credential: bool
        ; added: Count, removed: Count, from: String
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
        /// An independent repository.
        Clone,
        /// A checkout of its own that shares the repository's history.
        Worktree,
        Copy,
        /// The original itself.
        Symlink,
    }
}
wire! {
    /// `folder`: of a new one. `missing`: tools of its recipe that aren't here.
    pub struct DockReply { dock: DockId ; folder: HostPath, project: ProjectId, session: SessionId, tools: Vec<Line>, missing: Vec<Line>, tools_problem: Line }
    pub struct DockListReply { docks: Vec<DockRow>, recipes: Vec<RecipeRow> }
    pub struct DockRow { dock: DockId, name: Line, created: Wall, resources: Vec<DockedResource> ; unfinished: Line, opened: Wall, project: ProjectId, recipe: RecipeId, folder: HostPath }
    /// `live`: an edit in the dock changes the original, and `warning` says so. `at`: only at this machine.
    pub struct DockedResource { resource: DockResource, live: bool ; at: HostPath, warning: Line }
    pub struct RecipeRow { recipe: RecipeId, name: Line, resources: Vec<DockResource> ; description: Line, tools: Vec<super::library::ToolChoice> }
    pub struct RecipeReply { recipe: RecipeId }
}
