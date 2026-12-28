//! Projects, files, git, worktrees, Dry Docks and the Trash.
//!
//! **What others use** is in this file.
//! - **Whether somebody gets at a file** is `reach` alone, for each of `For`. A worker gets `bounds` along and looks where the path
//!   really leads, before it reads or changes anything. Whoever keeps it open asks `reach_opened` for everybody who comes later.
//! - **What `sessions` knows is told beforehand:** which folders its sessions are in (`works_in`), what the user pinned, and where work
//!   waits (`uses`), and which folders the harnesses have conversations of: as it hears of one (`seen`), and of all of them, whenever
//!   `Above::reads_again` asks (`seen_all`).
//! - **What `harness` knows, too:** which folders are Deckhand's own or an account's (`holds`).
//! - **What git says of a checkout** is of that very one: `one_checkout` before it runs, and `git_says` with that.
//! - **What is changed in a checkout,** and what the user does with it, is in `changes`, `diff` and `stage`. Whoever has a tab for that keeps
//!   an `InCheckout`, which a worker finds for a folder (`Finds`), and hands it to `list_changes`, `looks_at_changes`, `select_change`,
//!   `stage`, `discard` and `commit`. What of it a client is shown is `changes_in_file_tree`.
//! - What stands above this domain and is asked by it: `Above`.
//!
//! `projects` has the list, `tidy` how it is nested, `folders` what a worker finds of a folder, `git` which repository that belongs
//! to, `checkouts` a repository's other folders, `says` what git itself says of these, and `roots` who gets where. `tree` is what somebody
//! sees of the files, and `listing` what is in a folder. `find` finds files by their names, and what is in them.

mod changes;
mod checkouts;
mod copy;
mod diff;
mod docks;
mod find;
mod folders;
mod git;
mod listing;
mod place;
mod projects;
#[cfg(test)]
mod proofs;
mod recipes;
mod roots;
mod rounds;
mod says;
mod stage;
#[cfg(any(test, feature = "testing"))]
pub mod testing;
mod tidy;
mod trash;
mod tree;
mod worktrees;

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

pub use self::{
    changes::{Finds, InCheckout, IsIn, in_file_tree as changes_in_file_tree, list as list_changes},
    diff::{let_go as closes_changes, looks_at as looks_at_changes, select as select_change},
    docks::{Dock, brings_dock, make_dock, stored_docks},
    recipes::brings_recipe,
    stage::{Does, commit, discard, discard_loses, may_discard, stage},
    tree::{reveal, root as shown_tree},
    worktrees::{CheckedWorktree, InspectCheckout, checkout_warning, clean_up, finish_clean_up, inspect_clean_up, make_checkout, may_remove_after_sessions, remove_checkout},
};

use deckhand_holder_wire::Moment;
use deckhand_protocol::{
    caller::Caller,
    command::desk::{WorktreeGit, WorktreeWork},
    error::{ErrorCode, Refusal},
    id::{ClientId, DeviceId, ProjectId, SessionId},
    number::Count,
    table::Table,
    text::Wall,
    view::{FileTreeView, ProjectRow, ViewName, Views, WorkspacesView},
};
use serde::{Deserialize, Serialize};

use crate::{
    engine::{
        Cx, Now, UnitNo, Warning,
        above::{self, ForEngine},
        command::commands,
        io::{
            Where,
            files::{Files, Id, Kind, Last},
        },
        links,
    },
    model::{self, Domain, Model, place::Place, rows::state},
    views::See,
};
pub use checkouts::OneCheckout;
pub use folders::{brings_recent, recent as recent_folders};
use projects::Project;
pub use projects::{BringsProject, ProjectInfo, brings_project, brings_selected, ensure_listed, stored_projects};
pub use roots::{Bounds, For, Opened, Reached, Root, bounds, reach, reach_opened};
pub use tree::{brings_hides_ignored, brings_opened, brings_tree_root, hides_ignored, opened_folders, stored_opened, stored_tree_roots};

state! {
    pub struct Workspace {
        /// By the id that a project has for good. No two have the same folder.
        projects: Kept<ProjectId, Project> = "projects",
        /// The project that each viewer has chosen: a browser its own, and `None` this machine's window.
        selected: Kept<Option<DeviceId>, ProjectId> = "selected_projects",
        /// The checkout that somebody's Files tree shows instead of a project's or a session's own folder.
        trees: Kept<(Option<DeviceId>, Place), Shown> = "file_tree_roots",
        /// A folder opened on this machine instead of a project. Never shown to a browser.
        standalone: Live<(), SessionId>,
        /// Which folders are open in a tree, by its root.
        opened: Kept<(Option<DeviceId>, Place), tree::Opened> = "file_tree_opened",
        /// Whose trees leave out what git ignores.
        hides_ignored: Kept<Option<DeviceId>, ()> = "file_tree_hides_ignored",
        /// The folders that were opened by themselves: which came last has the highest number.
        recent: Kept<Place, Count> = "recent_folders",

        docks: Kept<deckhand_protocol::id::DockId, docks::Dock> = "workspace_docks",
        recipes: Kept<deckhand_protocol::id::RecipeId, deckhand_protocol::command::files::RecipeRow> = "workspace_recipes",
        trashed: Live<deckhand_protocol::id::TrashId, trash::Back>,
        /// Told: the folder of each open session.
        open: Live<SessionId, OpenIn>,
        /// Told: what the user does with a project.
        used: Live<ProjectId, Used>,
        /// Told: the conversations that there are, by the folder as it is named there.
        talks: Live<Place, Talked>,
        /// Told: when the last reading of them all began. What was read earlier says nothing any more, also of what is gone since.
        read: Live<(), Reading>,
        /// Worked out from these: when somebody first and last talked in a project.
        talked: Live<ProjectId, Talked>,
        /// Told: folders that aren't just the user's.
        own: Live<(Held, Place), ()>,

        /// Seen: what is at a folder that somebody asked about, by its real place.
        looked: Live<Place, Looked>,
        /// Seen: another way to write such a folder, which leads there.
        names: Live<Place, Leads>,
        /// Seen: each repository that one of them belongs to, by the folder that its checkouts share. Told: what git says of these.
        repositories: Live<Place, checkouts::Known>,
        /// The checkout that a viewer wants to see for a folder, until it is known whether it is one: their last wish.
        wishes: Live<(Option<DeviceId>, Place), UnitNo>,
        /// What is changed in a checkout, by its top folder.
        changes: Live<Place, changes::Known>,
        /// The change that each client looks at.
        chosen: Live<ClientId, diff::Chosen>,
        /// The last time that all folders were looked at.
        scan: Live<(), folders::Scan>,

        /// What each viewer does with their tree now.
        looks: Live<Option<DeviceId>, tree::Looks>,
        /// Seen: what is in each folder that is open in a tree that somebody shows, as it is written there.
        listings: Live<Place, Arc<listing::Listing>>,
        /// Told: folders watched on behalf of domains (such as open documents or bundled integrations).
        followed: Live<&'static str, BTreeSet<Place>>,
        /// Those of them where somebody looks just now.
        sent: Live<Place, tree::Sent>,
        /// What each of them filters their tree by, or searches for in it, and what was found.
        hunts: Live<(Option<DeviceId>, find::What), find::Hunt>,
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
    /// The user's own prompts, skills, extensions and themes for Pi, each such folder: Settings makes, renames and deletes what is in it,
    /// for whoever sits here.
    Prompts,
    /// What Settings shows of a harness's folder besides, or keeps for the user: whoever sits here can have it shown in the system's own
    /// file manager, with all that is in it. (Never a sign-in.)
    Shown,
}
/// The folder that a session is in. `alone`: it was opened by itself, and belongs to no project.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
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
/// When somebody began to read which conversations there are: `reads`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Reading(UnitNo);
#[derive(Debug, Clone, Copy, PartialEq)]
struct Talked {
    newest: Option<Wall>,
    oldest: Option<Wall>,
    /// As of which reading: the last that had it.
    told: Reading,
}
impl Talked {
    fn and(self, other: Self) -> Self {
        let oldest = [self.oldest, other.oldest].into_iter().flatten().min();
        Self { newest: self.newest.max(other.newest), oldest, told: self.told.max(other.told) }
    }
}
/// Where a name leads. `sure`: the last look could tell, which began then. If not, it is where it led before.
#[derive(Debug, Clone, PartialEq)]
struct Leads {
    to: Place,
    sure: bool,
    at: UnitNo,
}
/// What is known of a folder: the last that a worker saw.
#[derive(Debug, Clone, PartialEq)]
struct Looked {
    /// The very folder. `None`: there is none.
    is: Option<Id>,
    git: folders::Git,
    /// The last look could tell. If not, this is what was known before, and nobody gets anywhere by it.
    sure: bool,
    /// When that look began.
    at: UnitNo,
}
/// Each comes from a git of its own.
#[derive(Debug, Clone, PartialEq)]
pub enum GitSays {
    Git(WorktreeGit),
    Work(WorktreeWork),
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Shown {
    folder: Place,
    /// Which came last has the highest number.
    at: Count,
}

#[derive(Debug)]
pub enum News {
    /// A user chose a project on this machine. None is this machine's own window.
    ChoseProject(Option<deckhand_protocol::id::ClientId>),
    /// Files, documents and tabs follow this move in the same unit.
    Moved { from: Place, to: Place },
    /// It is on the list now, by hand or because somebody talked there.
    Added(ProjectId),
    /// It isn't any more, with its id: nobody decided anything about it, and no conversation is left.
    Gone(ProjectId),
    /// Something else stands for some project than before (`main_of`), or somebody can tell now, or nobody can any more. `went`: from where
    /// to where what stood for itself went. Whoever keeps such a place goes along.
    Stands { went: Vec<(Place, Place)> },
    /// Something may have changed right in these folders, which somebody shows, or has a document of open. It is only a hint.
    OnDisk(Vec<Place>),
}
/// What it does for the engine.
pub const FOR_ENGINE: above::Folders = above::Folders { on_disk };
impl Domain for Workspace {
    const FOR_ENGINE: ForEngine = ForEngine::Folders(FOR_ENGINE);
    commands! {
        ProjectAdd ProjectSelect ProjectRename ProjectRescan WorkspaceForget WorktreeList FileList FileFind FileSearch FileCreate
        FileCreateFolder FileMove FileCopy FileTrash FileRestore FileRevealOutside FileCopyPath FileTreeExpand FileTreeCollapseAll
        FileTreeSetRoot FileTreeFilter FileTreeHideIgnored FileTreePage DockList DockAddResource DockRemoveResource DockRecipeSave
        DockRecipeDelete
    }
    fn view(view: ViewName, see: &See<'_>, into: &mut Views) {
        match view {
            ViewName::Projects => into.projects = projects(see),
            ViewName::FileTree => {
                into.file_tree = file_tree(see);
                into.file_tree.iter_mut().for_each(|view| changes_in_file_tree(see, view));
            }
            ViewName::Workspaces => into.workspaces.iter_mut().for_each(|view| in_workspaces(see, view)),
            _ => {}
        }
    }
    fn start(cx: &mut Cx<'_>) {
        folders::look_at_all(cx);
    }
    /// Somebody comes to look, who may have worked in a terminal meanwhile.
    fn hear(cx: &mut Cx<'_>, news: &model::News) {
        let Some(news) = news.of() else { return };
        tree::settle(cx);
        diff::settle(cx);
        let links::News::Came(link) = news else { return };
        let who = cx.model.engine.links().find(|(id, _)| *id == link).and_then(|(_, link)| link.caller.clone());
        if matches!(who, Some(Caller::UserHere {} | Caller::UserInBrowser { .. })) {
            glance(cx);
        }
    }
    /// A repository that somebody wants to have looked at again so soon has to wait.
    fn next(model: &Model, _: Now) -> Option<Moment> {
        let it = &model[Workspace];
        checkouts::next(it).into_iter().chain(it.changes_next()).chain(tree::next(it)).min()
    }
    fn due(cx: &mut Cx<'_>) {
        checkouts::begin(cx);
        changes::begin(cx);
        tree::begin(cx);
    }
    fn check(model: &Model) {
        model[Workspace].check();
        tree::check(model);
    }
}

/// What stands above this domain and knows something of its folders. A core is given all of them at its start: `AllAbove`.
pub trait Above: Sync {
    /// A program is running in this folder or below it.
    fn running_in(&self, _: &Model, _: &Place) -> bool {
        false
    }
    /// Reads anew which conversations there are, of all harnesses, and tells `seen_all` in the end, also if it couldn't. `false`: that
    /// isn't for this one to do.
    fn reads_again(&self, _: &mut Cx<'_>, _: Reading) -> bool {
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
    /// Opens a session for a newly created dock project when `dock.create` asked to `open` it.
    fn open_dock_session(&self, _: &mut Cx<'_>, _: ProjectId, _: &Place) -> Option<SessionId> {
        None
    }
}

/// One of `engine::above::Above::others`. Whoever puts a core together makes it, and only this domain sees who is in it.
pub struct AllAbove(&'static [&'static dyn Above]);
impl AllAbove {
    pub const fn new(all: &'static [&'static dyn Above]) -> Self {
        Self(all)
    }
}
fn above(model: &Model) -> impl Iterator<Item = &'static dyn Above> + use<> {
    model.given::<AllAbove>().0.iter().copied()
}

// ---- what others tell

/// The folder of a session, as long as it is open. `sessions` calls it in the unit in which that changes.
pub fn works_in(cx: &mut Cx<'_>, session: SessionId, folder: Option<OpenIn>) {
    match folder {
        Some(it) => {
            // (without room, the next look at everything finds it)
            let _ = folders::look_at(cx, &it.folder);
            cx.model[Workspace].open.insert(session, it);
        }
        None => {
            cx.model[Workspace].open.remove(&session);
            if cx.model[Workspace].standalone.get(&()) == Some(&session) {
                cx.model[Workspace].standalone.remove(&());
                tree::settle(cx);
            }
        }
    }
}
/// Of one that has gone meanwhile it is nothing.
pub fn uses(cx: &mut Cx<'_>, project: ProjectId, used: Used) {
    if cx.model[Workspace].projects.get(&project).is_some() {
        cx.model[Workspace].used.insert(project, used);
    }
}
/// All of them, in place of those before.
pub fn holds(cx: &mut Cx<'_>, all: impl IntoIterator<Item = (Held, Place)>) {
    let all: BTreeSet<_> = all.into_iter().collect();
    let own = &mut cx.model[Workspace].own;
    own.remove_each(|it, ()| !all.contains(it));
    for it in all {
        own.insert(it, ());
    }
}
/// Replace only the folders chosen in Setup, leaving the account and access rules in place.
pub fn holds_folders(cx: &mut Cx<'_>, chosen: impl IntoIterator<Item = (Held, Place)>) {
    let setup = |kind: &Held| matches!(kind, Held::Main | Held::Chats | Held::Jobs | Held::Atlas);
    let own = &mut cx.model[Workspace].own;
    own.remove_each(|(kind, _), ()| setup(kind));
    for row in chosen {
        assert!(setup(&row.0));
        own.insert(row, ());
    }
}
/// Roots which belong to a harness account, never to Setup.
pub fn account_roots(model: &Model) -> impl Iterator<Item = &Place> {
    model[Workspace].own.iter().filter_map(|((kind, at), ())| (*kind == Held::Account).then_some(at))
}
/// Somebody begins to read all conversations. Only for one who does it unasked: `Above::reads_again` is given one.
pub fn reads(cx: &Cx<'_>) -> Reading {
    Reading(cx.unit())
}
/// Somebody talked in these folders, or a conversation was found there. It says nothing of others. It finds projects, and changes nothing
/// that somebody decided. An error, here and below: there is no room, and it has to be told again.
pub fn seen(cx: &mut Cx<'_>, found: Vec<Seen>) -> Result<(), Refusal> {
    projects::told(cx, found, reads(cx), false);
    folders::looks(cx, None)
}
/// The folders of all conversations of all harnesses, as this reading had them: whatever isn't among them had none when it began. What was
/// told since counts more. `whole`: or why they aren't all, which is the answer to whoever asked for them.
pub fn seen_all(cx: &mut Cx<'_>, reading: Reading, found: Vec<Seen>, whole: Result<(), Refusal>) -> Result<(), Refusal> {
    projects::told(cx, found, reading, whole.is_ok());
    folders::looks(cx, Some((reading, whole)))
}
/// Somebody comes back to Deckhand: a client comes, or its window comes to the front. All is looked at again, if that is long ago.
pub fn glance(cx: &mut Cx<'_>) {
    folders::glance(cx);
    diff::settle(cx);
}
/// Something changed at this place on the disk: whoever did it here says so. (Both names of what got another one.) It is only a hint:
/// what is shown is looked at again now, and what else is said of it when somebody asks.
pub fn changed(cx: &mut Cx<'_>, place: &Place) {
    changed_in(cx, &place.folder().into_iter().chain([place.clone()]).collect());
}
/// The same from whoever watches [`watched`].
pub fn on_disk(cx: &mut Cx<'_>, place: &Where) {
    let folders = if let Where::In(folders) = place { folders.clone() } else { watched(cx.model) };
    changed_in(cx, &folders);
}
fn changed_in(cx: &mut Cx<'_>, folders: &BTreeSet<Place>) {
    for folder in folders {
        checkouts::changed(cx, folder);
        changes::changed(cx, folder);
    }
    tree::again(cx, |it| folders.contains(it));
    find::again(cx, |root| folders.iter().any(|folder| root.way_to(folder).is_some()));
    let told: Vec<_> = watched(cx.model).intersection(folders).cloned().collect();
    if !told.is_empty() {
        cx.tell(News::OnDisk(told));
    }
}
/// The folders of all files that are open as documents, in place of those before: `News::OnDisk` tells of them, too.
pub fn follows(cx: &mut Cx<'_>, folders: BTreeSet<Place>) {
    watch_for(cx, "docs", folders);
}
/// Folders watched on behalf of `owner`, in place of those before: `News::OnDisk` tells of them, too.
pub fn watch_for(cx: &mut Cx<'_>, owner: &'static str, folders: BTreeSet<Place>) {
    if cx.model[Workspace].followed.get(&owner).map_or(folders.is_empty(), |before| *before == folders) {
        return;
    }
    if folders.is_empty() {
        cx.model[Workspace].followed.remove(&owner);
    } else {
        cx.model[Workspace].followed.insert(owner, folders);
    }
    cx.watches(watched(cx.model));
}
/// The folders of which somebody has to hear when something changes right in them.
fn watched(model: &Model) -> BTreeSet<Place> {
    let mut all = tree::shown(model);
    all.extend(model[Workspace].followed.iter().flat_map(|(_, folders)| folders.clone()));
    all.extend(changes::watched(model));
    all
}
/// What git said of this checkout, and of no other one that has its place meanwhile. It counts for as long as it is that one.
pub fn git_says(cx: &mut Cx<'_>, of: &OneCheckout, says: GitSays) {
    if let Some(it) = cx.model[Workspace].still(of) {
        match says {
            GitSays::Git(says) => it.git = Some(says),
            GitSays::Work(says) => it.work = Some(says),
        }
    }
}
/// Somebody opened this folder by itself: it is the first of the recent ones. It must be a real one. In a project it is none.
pub fn opened_alone(cx: &mut Cx<'_>, folder: &Place) {
    folders::opened_alone(cx, folder);
}
/// The user hides a project that is in the list, or shows it again.
pub fn hide(cx: &mut Cx<'_>, project: ProjectId, hidden: bool) -> Result<(), Refusal> {
    cx.model[Workspace].listed(project)?;
    projects::change(cx, project, |it| it.hidden = hidden)
}
/// Takes those off the list whose folder is gone, as somebody has just looked: of these, or of all. None that is pinned, open, or where
/// work waits. They come back once their folder is there again, or when somebody adds them. Which.
pub fn forget_missing(cx: &mut Cx<'_>, which: Option<&[ProjectId]>) -> Vec<ProjectId> {
    let gone = projects::forget_missing(cx, which);
    tree::settle(cx);
    gone
}

// ---- what others ask

/// The real folder of a project.
pub fn folder_of(model: &Model, project: ProjectId) -> Result<&Place, Refusal> {
    model[Workspace].project(project).map(|it| &it.folder)
}
/// Whether an agent may work here (a real place) for a session that works there: in its folder, in its project, or in another
/// checkout of that.
pub fn is_part_of(model: &Model, of: &OpenIn, place: &Place) -> Result<(), Refusal> {
    let it = &model[Workspace];
    let project = of.project.and_then(|project| folder_of(model, project).ok());
    let checkouts = project.into_iter().flat_map(|project| it.others_of(model.engine.homes(), project)).map(|it| &it.folder);
    let is_in = [Some(&of.folder), project].into_iter().flatten().chain(checkouts).any(|folder| it.real_name(folder).way_to(place).is_some());
    if is_in { Ok(()) } else { Err(Refusal::new(ErrorCode::OutsideProject, "An agent works in the project of its session, or in a checkout of that. Start it there.")) }
}
/// Whether a project stands in this folder, or is it, however long nobody could look at it.
pub fn is_around_a_project(model: &Model, folder: &Place) -> bool {
    model[Workspace].projects.iter().filter_map(|(_, project)| project.main.as_ref()).any(|main| folder.way_to(main).is_some())
}
/// The folder of an open session.
pub fn worked_in(model: &Model, session: SessionId) -> Option<&Place> {
    model[Workspace].open.get(&session).map(|it| &it.folder)
}
/// Whether it is in the list of projects, which is all that anybody is shown of them. If not, it is refused like one that isn't there.
pub fn is_listed(model: &Model, project: ProjectId) -> Result<(), Refusal> {
    model[Workspace].listed(project).map(drop)
}
/// **What stands for a project:** itself, or for one in a worktree the same folder in the main checkout of its repository. `repo-fix/web` is
/// `repo/web`, and not all of `repo`. It is the last that could be told of the very folder that it has, also when that is gone or nobody
/// can look; and it is the same whoever asks. `None`: nobody could tell yet.
pub fn main_of(model: &Model, project: ProjectId) -> Option<&Place> {
    model[Workspace].projects.get(&project)?.main.as_ref()
}
/// The same for any real folder. If nobody can tell now, a project that has it still knows. Where chats run is no project.
pub fn main_at(model: &Model, folder: &Place) -> Option<Place> {
    let it = &model[Workspace];
    let known = || main_of(model, it.project_at(folder)?).cloned();
    it.main_of(folder).or_else(known).filter(|_| !it.is_where_chats_run(folder))
}
/// [`main_at`] for a worker, who comes to folders that nobody has looked at: it looks itself.
pub fn mains_for_a_worker(model: &Model) -> Mains {
    let it = &model[Workspace];
    let known = it.projects.iter().filter_map(|(_, project)| Some((project.folder.clone(), project.main.clone()?))).collect();
    Mains { known, chats: it.own.iter().filter(|((of, _), ())| *of == Held::Chats).map(|((_, folder), ())| folder.clone()).collect() }
}
/// What stood for each project when a worker was sent, and where chats run.
#[derive(Debug, Clone, PartialEq)]
pub struct Mains {
    known: BTreeMap<Place, Place>,
    chats: BTreeSet<Place>,
}
impl Mains {
    /// What stands for the folder that has this name. `None`: nobody can tell, or it is no project.
    pub fn at(&self, files: &mut dyn Files, folder: &Place) -> Option<Place> {
        let found = files.at(folder, Last::Followed).ok();
        let real = found.as_ref().map_or(folder, |found| &found.real);
        let is_there = found.as_ref().and_then(|found| found.is.as_ref()).is_some_and(|is| is.kind == Kind::Folder);
        let seen = if is_there { git::stands_for(files, real).ok().flatten() } else { None };
        seen.or_else(|| self.known.get(real).cloned()).filter(|_| !self.chats.contains(real))
    }
}
/// The checkout that a program works in. **Two are the same if their folders are,** whatever those are called and however deep in one the
/// program works.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorksIn {
    /// Its top, or the program's own folder if that is in none.
    pub top: Place,
    /// That very folder. `None`: nobody could tell.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    is: Option<Id>,
    /// It is a repository's.
    git: bool,
}
impl WorksIn {
    #[cfg(any(test, feature = "testing"))]
    pub fn named(folder: &Place) -> Self {
        Self { top: folder.clone(), is: None, git: false }
    }
    /// As a worker sees it. What can't be looked at is only known by its name.
    pub fn look(files: &mut dyn Files, folder: &Place) -> Self {
        let top = git::belongs(files, folder).ok().flatten().map(|(top, _)| top);
        let (git, top) = (top.is_some(), top.unwrap_or_else(|| folder.clone()));
        let is = files.at(&top, Last::Followed).ok().and_then(|found| found.is).map(|it| it.id);
        Self { top, is, git }
    }
    /// (One that is in no repository has everything below it.)
    pub fn is_same(&self, other: &Self) -> bool {
        let is_in = |one: &Self, other: &Self| !one.git && one.top.way_to(&other.top).is_some();
        self.top == other.top || self.is.is_some() && self.is == other.is || is_in(self, other) || is_in(other, self)
    }
}
/// The last look saw the folder of this project, and what stands for it.
pub fn is_here(model: &Model, project: ProjectId) -> bool {
    model[Workspace].project(project).is_ok_and(|it| model[Workspace].main_of(&it.folder).is_some())
}
/// Every project of which somebody knows what stands for it, listed or not.
pub fn mains(model: &Model) -> impl Iterator<Item = (ProjectId, &Place)> {
    model[Workspace].projects.iter().filter_map(|(id, it)| Some((*id, it.main.as_ref()?)))
}
/// Where chats run, that are in no project.
pub fn chats(model: &Model) -> Option<&Place> {
    model[Workspace].own.iter().find(|((of, _), ())| *of == Held::Chats).map(|((_, folder), ())| folder)
}
/// The project that has this very folder.
pub fn project_at(model: &Model, folder: &Place) -> Option<ProjectId> {
    model[Workspace].project_at(folder)
}
/// The deepest listed project holding this path, including its chosen checkout.
pub fn project_for(model: &Model, who: &Caller, place: &Place) -> Option<OpenIn> {
    let it = &model[Workspace];
    let holds = |(id, project): (&ProjectId, &Project)| {
        let folder = &project.folder;
        let root = [folder, tree_root(model, who, folder)].into_iter().filter(|root| root.way_to(place).is_some()).max()?;
        it.listed(*id).ok()?;
        Some((root.path().as_os_str().len(), OpenIn { folder: folder.clone(), project: Some(*id), alone: false }))
    };
    it.projects.iter().filter_map(holds).max_by_key(|(depth, _)| *depth).map(|(_, of)| of)
}
/// Follow a standalone folder into and out of focus, including when the window is restored.
/// Other session switches leave the user's explicit project selection alone.
pub fn window_focus(cx: &mut Cx<'_>, session: Option<SessionId>) {
    let it = &mut cx.model[Workspace];
    let of = session.and_then(|id| it.open.get(&id));
    let alone = session.filter(|_| of.is_some_and(|of| of.alone));
    if it.standalone.get(&()).copied() == alone {
        return;
    }
    if let Some(id) = alone {
        it.standalone.insert((), id);
    } else {
        if let Some(project) = of.and_then(|of| of.project).filter(|id| it.listed(*id).is_ok()) {
            it.selected.insert(None, project);
        }
        it.standalone.remove(&());
    }
    tree::settle(cx);
}
/// Show the project or the folder that was opened by itself.
pub fn shows_files(cx: &mut Cx<'_>, session: SessionId) {
    let Some(of) = cx.model[Workspace].open.get(&session).cloned() else { return };
    if let Some(project) = of.project.filter(|id| is_listed(cx.model, *id).is_ok()) {
        projects::selects(cx, project);
    } else if of.alone && matches!(cx.caller, Caller::UserHere {}) {
        opened_alone(cx, &of.folder);
        window_focus(cx, Some(session));
    }
}
/// The one that this viewer has chosen, or the first of the list.
pub fn selected(model: &Model, who: &Caller) -> Option<ProjectId> {
    let chosen = model[Workspace].selected.get(&roots::viewer(who)).copied();
    chosen.filter(|id| model[Workspace].listed(*id).is_ok()).or_else(|| model[Workspace].first_listed())
}
/// What this viewer's Files tree shows for a project's or a session's folder.
pub fn tree_root<'a>(model: &'a Model, who: &Caller, base: &'a Place) -> &'a Place {
    model[Workspace].tree_root(roots::viewer(who), base).unwrap_or(base)
}
/// The checkout that this folder is the top of, for whoever has git look at it. `None`: none is known there.
pub fn one_checkout(model: &Model, folder: &Place) -> Option<OneCheckout> {
    model[Workspace].one_checkout(folder)
}
/// Whether `folder` is a listed git checkout belonging to `project`.
pub fn is_checkout_of(model: &Model, project: ProjectId, folder: &Place) -> Result<(), Refusal> {
    let project_folder = folder_of(model, project)?.clone();
    let open = OpenIn { folder: project_folder.clone(), project: Some(project), alone: false };
    is_part_of(model, &open, folder)?;
    let Some(target) = one_checkout(model, folder) else {
        return Err(Refusal::new(ErrorCode::NotFound, "There is no git worktree at that folder."));
    };
    if let Some(main) = one_checkout(model, &project_folder)
        && target.common != main.common
    {
        return Err(Refusal::new(ErrorCode::OutsideProject, "That worktree belongs to another repository."));
    }
    Ok(())
}
/// What would be lost with a folder that is taken off a list, for the question to the user.
pub fn unsaved_in(cx: &Cx<'_>, folder: &Place) -> Option<Warning> {
    Warning::all(above(cx.model).filter_map(|it| it.unsaved_in(cx, folder)))
}

impl Workspace {
    /// The place that this one leads to, as far as somebody has looked: its folder can have been named by a link.
    fn real_name(&self, place: &Place) -> Place {
        let leads = |(name, it): (&Place, &Leads)| Some((name.path().as_os_str().len(), it.to.inside(name.way_to(place)?)?));
        self.names.iter().filter_map(leads).max_by_key(|(length, _)| *length).map_or_else(|| place.clone(), |(_, real)| real)
    }
    /// The same for a name that somebody told of then, and whether it is sure: the last look could tell, and began after that.
    fn leads(&self, name: &Place, told: Reading) -> (Place, bool) {
        let known = self.names.get(name).map(|it| (&it.to, it.sure, it.at)).or_else(|| self.looked(name).map(|it| (name, it.sure, it.at)));
        known.map_or_else(|| (self.real_name(name), false), |(to, sure, at)| (to.clone(), sure && Reading(at) >= told))
    }
    /// The last look could read what git's files say of this folder.
    fn is_git_sure(&self, folder: &Place) -> bool {
        self.looked(folder).is_some_and(|it| it.sure && !it.git.unread)
    }
    fn looked(&self, folder: &Place) -> Option<&Looked> {
        self.looked.get(folder)
    }
    /// `None`: nobody has looked yet.
    fn is_there(&self, folder: &Place) -> Option<bool> {
        self.looked(folder).map(|it| it.is.is_some())
    }
    fn tree_root(&self, viewer: Option<DeviceId>, base: &Place) -> Option<&Place> {
        self.trees.get(&(viewer, base.clone())).map(|it| &it.folder)
    }

    fn check(&self) {
        assert!(self.trashed.len() <= crate::limits::RESTORE_MAX);
        for (_, dock) in self.docks.iter() {
            dock.check();
        }
        let mut folders = BTreeSet::new();
        for (id, project) in self.projects.iter() {
            assert!(folders.insert(&project.folder), "{id} has the folder of another one");
            assert!(project.forgotten || self.recent.get(&project.folder).is_none(), "{id} is a recent folder, too");
            assert!(self.main_of(&project.folder).is_none_or(|main| project.main == Some(main)), "{id} has another one stand for it than the last look saw");
        }
        // (one whose row this core can't read is still one)
        let is_one = |id: &ProjectId| self.projects.get(id).is_some() || self.projects.has_unread();
        assert!(self.selected.iter().all(|(_, id)| is_one(id)), "a project is chosen that isn't there");
        assert!(self.used.iter().all(|(id, _)| is_one(id)) && self.talked.iter().all(|(id, _)| is_one(id)), "something is known of a project that isn't there");
        assert!(self.trees.iter().all(|((_, base), it)| *base != it.folder), "a tree shows its own folder instead of itself");
        assert!(self.recent.len() <= crate::limits::RECENT_FOLDERS_MAX, "too many recent folders");
        for (common, known) in self.repositories.iter() {
            assert!(known.checkouts.len() <= crate::limits::CHECKOUTS_MAX, "too many checkouts of {common:?}");
            assert!(known.is.is_some() || known.checkouts.is_empty(), "{common:?} has checkouts, and nobody has read it");
        }
    }
}

// ---- views

pub fn projects(see: &See<'_>) -> Option<Table<ProjectId, ProjectRow>> {
    Some(projects::rows(see))
}
/// Without git's part, which `viewer` fills in.
pub fn file_tree(see: &See<'_>) -> Option<FileTreeView> {
    tree::view(see)
}
/// The recent folders and the Dry Docks.
pub fn in_workspaces(see: &See<'_>, view: &mut WorkspacesView) {
    view.recent = folders::recent(see);
    let list = recipes::list(see, None);
    view.docks = list.docks;
    view.recipes = list.recipes;
}
