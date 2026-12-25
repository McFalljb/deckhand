//! Projects, files, git, worktrees, Dry Docks and the Trash.
//!
//! **What others use** is in this file.
//! - **Whether somebody gets at a file** is `reach` alone, for each of `For`. A worker gets `bounds` along and looks where the path
//!   really leads, before it reads or changes anything. Whoever keeps it open asks `reach_opened` for everybody who comes later.
//! - **What `sessions` knows is told beforehand:** which folders its sessions are in (`works_in`), what the user pinned, and where work
//!   waits (`uses`), and which folders the harnesses have conversations of (`seen`).
//! - **What `harness` knows, too:** which folders are Deckhand's own or an account's (`holds`).
//! - What stands above this domain and is asked by it: `Above`.
//!
//! `projects` has the list, `tidy` how it is nested, `folders` what a worker finds of a folder, `git` which repository that belongs
//! to, `checkouts` a repository's other folders, and `roots` who gets where.

mod checkouts;
mod folders;
mod git;
mod projects;
#[cfg(test)]
pub(crate) mod proofs;
mod roots;
mod tidy;

use deckhand_holder_wire::Moment;
use deckhand_protocol::{
    caller::Caller,
    error::Refusal,
    id::{DeviceId, ProjectId, SessionId},
    number::Count,
    table::Table,
    text::{Line, Wall},
    view::{FileTreeView, ProjectRow, WorkspacesView},
};
use serde::{Deserialize, Serialize};

use crate::{
    engine::{Cx, Warning, command::stubs, links},
    model::{self, Domain, Model, place::Place, rows::state},
    views::See,
};
use projects::Project;
pub use roots::{Bounds, For, Opened, Reached, Root, bounds, reach, reach_opened};

state! {
    pub struct Workspace {
        /// By the id that a project has for good. No two have the same folder.
        projects: Kept<ProjectId, Project> = "projects",
        /// The project that each viewer has chosen: a browser its own, and `None` this machine's window.
        selected: Kept<Option<DeviceId>, ProjectId> = "selected_projects",
        /// The checkout that somebody's Files tree shows instead of a project's or a session's own folder.
        trees: Kept<(Option<DeviceId>, Place), Shown> = "file_tree_roots",
        /// The folders that were opened by themselves: which came last has the highest number.
        recent: Kept<Place, Count> = "recent_folders",

        /// Told: the folder of each open session.
        open: Live<SessionId, OpenIn>,
        /// Told: what the user does with a project.
        used: Live<ProjectId, Used>,
        /// Told: when somebody first and last talked there.
        talked: Live<ProjectId, Talked>,
        /// Told: folders that aren't just the user's.
        own: Live<(Held, Place), ()>,

        /// Seen: what is at a folder that somebody asked about, by its real place.
        looked: Live<Place, Looked>,
        /// Seen: another way to write such a folder, which leads there.
        names: Live<Place, Place>,
        /// Seen: each repository that one of them belongs to, by the folder that its checkouts share.
        repositories: Live<Place, checkouts::Known>,
        /// Told: what only git can say of a checkout, by its folder. Whoever changes one takes their turn at this row.
        worked: Live<Place, Worked>,
        /// The folders that a worker looks at just now for whoever asks.
        looking: Live<Place, Moment>,
        /// The last time that all of them were looked at.
        scan: Live<(), folders::Scan>,
    }
}

/// Which folders aren't just the user's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Held {
    /// The main folder, if the user has chosen one.
    Main,
    /// Where chats run: it is no project.
    Chats,
    /// Atlas's own.
    Atlas,
    /// An account's of a harness: nothing in it is a project.
    Account,
    /// Only the user at this machine writes there: Atlas's instructions, and the prompts of its reviews.
    UsersAlone,
    /// The jobs' notes: a job writes none.
    Jobs,
    /// Nobody changes anything there: it came with Deckhand, or a harness makes it anew.
    ReadOnly,
}
/// The folder that a session is in. `alone`: it was opened by itself, and belongs to no project.
#[derive(Debug, Clone, PartialEq)]
pub struct OpenIn {
    pub folder: Place,
    pub project: Option<ProjectId>,
    pub alone: bool,
}
/// What the user does with a project. `pinned`: its place among the pinned ones. `waits`: work there waits for them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Used {
    pub pinned: Option<u32>,
    pub waits: bool,
}
/// A folder that a harness has conversations of, as it wrote it down.
#[derive(Debug, Clone, PartialEq)]
pub struct Seen {
    pub folder: Place,
    pub newest: Option<Wall>,
    pub oldest: Option<Wall>,
}
#[derive(Debug, Clone, Copy, PartialEq)]
struct Talked {
    newest: Option<Wall>,
    oldest: Option<Wall>,
    /// When the worker was sent that looked at the folders of these conversations.
    at: Moment,
}
/// What a worker found where a folder was named. (Never as if nothing were there, if it couldn't tell.)
#[derive(Debug, Clone, PartialEq)]
struct Looked {
    /// It is a folder.
    there: bool,
    has_git: bool,
    /// The top of the checkout that it is in, and the repository of that.
    top: Option<Place>,
    repository: Option<Place>,
    /// When the worker was sent.
    at: Moment,
}
/// What only git can say of a checkout. `ahead` and `behind`: of its upstream, or of the default branch.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Worked {
    pub dirty: bool,
    pub merged: bool,
    pub upstream: Option<Line>,
    pub ahead: Option<Count>,
    pub behind: Option<Count>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Shown {
    folder: Place,
    /// Which came last has the highest number.
    at: Count,
}

#[derive(Debug)]
pub enum News {
    /// It is on the list now, by hand or because somebody talked there.
    Added(ProjectId),
    /// It isn't any more, with its id: nobody decided anything about it, and no conversation is left.
    Gone(ProjectId),
}
impl Domain for Workspace {
    fn start(cx: &mut Cx<'_>) {
        folders::look_at_all(cx);
    }
    /// Somebody comes to look, who may have worked in a terminal meanwhile.
    fn hear(cx: &mut Cx<'_>, news: &model::News) {
        let model::News::Links(links::News::Came(link)) = news else { return };
        let who = cx.model.engine.links().find(|(id, _)| *id == link).and_then(|(_, link)| link.caller.clone());
        if matches!(who, Some(Caller::UserHere {} | Caller::UserInBrowser { .. })) {
            glance(cx);
        }
    }
    fn check(model: &Model) {
        model.workspace.check();
    }
}

/// What stands above this domain and knows something of its folders. `tables::ABOVE_FOLDERS` names each.
pub trait Above: Sync {
    /// Reads anew which conversations there are, and tells `seen` of all in the end. `false`: it has none.
    fn reads_again(&self, _: &mut Cx<'_>) -> bool {
        false
    }
    /// Whether something is kept for this project by its id.
    fn needs(&self, _: &Model, _: ProjectId) -> bool {
        false
    }
    /// What nobody but the user at this machine can save any more once this folder is taken off a list.
    fn unsaved_in(&self, _: &Cx<'_>, _: &Place) -> Option<Warning> {
        None
    }
}

// ---- what others tell

/// The folder of a session, as long as it is open. `sessions` calls it in the unit in which that changes.
pub fn works_in(cx: &mut Cx<'_>, session: SessionId, folder: Option<OpenIn>) {
    match folder {
        Some(it) => {
            // (without room, the next look at everything finds it)
            let _ = folders::look_at(cx, &it.folder);
            cx.model.workspace.open.insert(session, it);
        }
        None => {
            cx.model.workspace.open.remove(&session);
        }
    }
}
/// Of one that has gone meanwhile it is nothing.
pub fn uses(cx: &mut Cx<'_>, project: ProjectId, used: Used) {
    if cx.model.workspace.projects.get(&project).is_some() {
        cx.model.workspace.used.insert(project, used);
    }
}
/// All of them, in place of those before.
pub fn holds(cx: &mut Cx<'_>, all: impl IntoIterator<Item = (Held, Place)>) {
    let all: std::collections::BTreeSet<_> = all.into_iter().collect();
    let own = &mut cx.model.workspace.own;
    own.remove_each(|it, ()| !all.contains(it));
    for it in all {
        own.insert(it, ());
    }
}
/// The folders in which there are conversations. `whole`: of all harnesses, so whatever isn't among them has none. It finds projects,
/// and changes nothing that somebody decided. An error: there is no room, and it has to be told again.
pub fn seen(cx: &mut Cx<'_>, found: Vec<Seen>, whole: bool) -> Result<(), Refusal> {
    folders::seen(cx, found, whole)
}
/// Somebody comes back to Deckhand. All folders are looked at again, if that is long ago.
pub fn glance(cx: &mut Cx<'_>) {
    folders::glance(cx);
}
/// Something changed at this place on the disk. It is only a hint: what is said of it is looked at again when somebody asks.
pub fn changed(cx: &mut Cx<'_>, place: &Place) {
    checkouts::changed(cx, place);
}
/// What git said of this checkout. It counts for as long as the repository has that one on record.
pub fn git_says(cx: &mut Cx<'_>, checkout: &Place, worked: Worked) {
    if cx.model.workspace.repositories.iter().any(|(_, known)| known.checkouts.iter().any(|it| it.folder == *checkout)) {
        cx.model.workspace.worked.insert(checkout.clone(), worked);
    }
}
/// Somebody opened this folder by itself: it is the first of the recent ones. It must be a real one. In a project it is none.
pub fn opened_alone(cx: &mut Cx<'_>, folder: &Place) {
    folders::opened_alone(cx, folder);
}
/// The user takes a project out of the list, or back in.
pub fn hide(cx: &mut Cx<'_>, project: ProjectId, hidden: bool) -> Result<(), Refusal> {
    projects::change(cx, project, |it| it.hidden = hidden)
}
/// Takes those off the list whose folder is gone, as somebody has just looked: of these, or of all. None that is pinned, open, or where
/// work waits. They come back once their folder is there again, or when somebody adds them. Which.
pub fn forget_missing(cx: &mut Cx<'_>, which: Option<&[ProjectId]>) -> Vec<ProjectId> {
    projects::forget_missing(cx, which)
}

// ---- what others ask

/// The real folder of a project.
pub fn folder_of(model: &Model, project: ProjectId) -> Result<&Place, Refusal> {
    model.workspace.project(project).map(|it| &it.folder)
}
/// The project that has this very folder.
pub fn project_at(model: &Model, folder: &Place) -> Option<ProjectId> {
    model.workspace.project_at(folder)
}
/// The one that this viewer has chosen.
pub fn selected(model: &Model, who: &Caller) -> Option<ProjectId> {
    model.workspace.selected.get(&roots::viewer(who)).copied().filter(|id| model.workspace.projects.get(id).is_some())
}
/// What this viewer's Files tree shows for a project's or a session's folder.
pub fn tree_root<'a>(model: &'a Model, who: &Caller, base: &'a Place) -> &'a Place {
    model.workspace.tree_root(roots::viewer(who), base).unwrap_or(base)
}
/// What would be lost with a folder that is taken off a list, for the question to the user.
pub fn unsaved_in(cx: &Cx<'_>, folder: &Place) -> Option<Warning> {
    Warning::all(crate::tables::ABOVE_FOLDERS.iter().filter_map(|it| it.unsaved_in(cx, folder)))
}

impl Workspace {
    /// The place that this one leads to, as far as somebody has looked: its folder can have been named by a link.
    fn real_name(&self, place: &Place) -> Place {
        let leads = |(name, real): (&Place, &Place)| Some((name.path().as_os_str().len(), real.inside(name.way_to(place)?)?));
        self.names.iter().filter_map(leads).max_by_key(|(length, _)| *length).map_or_else(|| place.clone(), |(_, real)| real)
    }
    fn looked(&self, folder: &Place) -> Option<&Looked> {
        self.looked.get(folder)
    }
    /// `None`: nobody has looked yet.
    fn is_there(&self, folder: &Place) -> Option<bool> {
        self.looked(folder).map(|it| it.there)
    }
    fn tree_root(&self, viewer: Option<DeviceId>, base: &Place) -> Option<&Place> {
        self.trees.get(&(viewer, base.clone())).map(|it| &it.folder)
    }

    fn check(&self) {
        let mut folders = std::collections::BTreeSet::new();
        for (id, project) in self.projects.iter() {
            assert!(folders.insert(&project.folder), "{id} has the folder of another one");
        }
        // (one whose row this core can't read is still one)
        let is_one = |id: &ProjectId| self.projects.get(id).is_some() || self.projects.has_unread();
        assert!(self.selected.iter().all(|(_, id)| is_one(id)), "a project is chosen that isn't there");
        assert!(self.used.iter().all(|(id, _)| is_one(id)) && self.talked.iter().all(|(id, _)| is_one(id)), "something is known of a project that isn't there");
        assert!(self.trees.iter().all(|((_, base), it)| *base != it.folder), "a tree shows its own folder instead of itself");
        assert!(self.recent.len() <= crate::limits::RECENT_FOLDERS_MAX, "too many recent folders");
        let on_record = |folder: &Place| self.repositories.iter().any(|(_, known)| known.checkouts.iter().any(|it| it.folder == *folder));
        assert!(self.worked.iter().all(|(folder, _)| on_record(folder)), "git said something of a checkout that no repository has");
        for (common, known) in self.repositories.iter() {
            assert!(known.checkouts.len() <= crate::limits::CHECKOUTS_MAX, "too many checkouts of {common:?}");
        }
    }
}

// ---- views

pub fn projects(see: &See<'_>) -> Option<Table<ProjectId, ProjectRow>> {
    Some(projects::rows(see))
}
pub fn file_tree(_: &See<'_>) -> Option<FileTreeView> {
    None
}
/// The recent folders and the Dry Docks.
pub fn in_workspaces(see: &See<'_>, view: &mut WorkspacesView) {
    view.recent = folders::recent(see);
}

/// Projects as a test has them.
#[cfg(test)]
impl Workspace {
    /// This folder is one, or isn't for `others` than the user who sits here. `readonly`: nobody changes anything there.
    pub(crate) fn allow(&mut self, folder: Place, others: bool, readonly: bool) {
        self.forbid(&folder);
        if others {
            let next = self.projects.iter().last().map_or(1_000, |(id, _)| id.local.get() + 1);
            self.projects.insert(ProjectId::here(next), Project::at(folder.clone()));
        }
        if readonly {
            self.own.insert((Held::ReadOnly, folder), ());
        }
    }
    /// As if its project had been removed.
    pub(crate) fn forbid(&mut self, folder: &Place) {
        self.projects.remove_each(|_, it| it.folder == *folder);
        self.own.remove(&(Held::ReadOnly, folder.clone()));
    }
}

stubs! {
    files: FileList FileFind FileSearch FileCreate FileCreateFolder FileMove FileCopy FileTrash FileRestore FileRevealOutside FileCopyPath FileTreeExpand
        FileTreeCollapseAll FileTreeFilter FileTreeHideIgnored FileTreePage DockList DockAddResource DockRemoveResource DockRecipeSave DockRecipeDelete;
}
