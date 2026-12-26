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
mod diff;
mod find;
mod folders;
mod git;
mod listing;
mod projects;
#[cfg(test)]
pub(crate) mod proofs;
mod roots;
mod rounds;
mod says;
mod stage;
mod tidy;
mod tree;

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

pub use self::{
    changes::{Finds, InCheckout, IsIn, in_file_tree as changes_in_file_tree, list as list_changes},
    diff::{let_go as closes_changes, looks_at as looks_at_changes, select as select_change},
    stage::{Does, commit, discard, discard_loses, may_discard, stage},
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
    view::{FileTreeView, ProjectRow, WorkspacesView},
};
use serde::{Deserialize, Serialize};

use crate::{
    engine::{
        Cx, Now, UnitNo, Warning,
        command::stubs,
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
        /// Which folders are open in a tree, by its root.
        opened: Kept<(Option<DeviceId>, Place), tree::Opened> = "file_tree_opened",
        /// Whose trees leave out what git ignores.
        hides_ignored: Kept<Option<DeviceId>, ()> = "file_tree_hides_ignored",
        /// The folders that were opened by themselves: which came last has the highest number.
        recent: Kept<Place, Count> = "recent_folders",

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
    /// It is on the list now, by hand or because somebody talked there.
    Added(ProjectId),
    /// It isn't any more, with its id: nobody decided anything about it, and no conversation is left.
    Gone(ProjectId),
    /// Something else stands for some project than before (`main_of`), or somebody can tell now, or nobody can any more. `went`: from where
    /// to where what stood for itself went. Whoever keeps such a place goes along.
    Stands { went: Vec<(Place, Place)> },
    /// Something may have changed right in these folders, which somebody shows. It is only a hint.
    OnDisk(Vec<Place>),
}
impl Domain for Workspace {
    fn start(cx: &mut Cx<'_>) {
        folders::look_at_all(cx);
    }
    /// Somebody comes to look, who may have worked in a terminal meanwhile.
    fn hear(cx: &mut Cx<'_>, news: &model::News) {
        let model::News::Links(news) = news else { return };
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
        let it = &model.workspace;
        checkouts::next(it).into_iter().chain(it.changes_next()).chain(tree::next(it)).min()
    }
    fn due(cx: &mut Cx<'_>) {
        checkouts::begin(cx);
        changes::begin(cx);
        tree::begin(cx);
    }
    fn check(model: &Model) {
        model.workspace.check();
        tree::check(model);
    }
}

/// What stands above this domain and knows something of its folders. `tables::ABOVE_FOLDERS` names each.
pub trait Above: Sync {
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
    let all: BTreeSet<_> = all.into_iter().collect();
    let own = &mut cx.model.workspace.own;
    own.remove_each(|it, ()| !all.contains(it));
    for it in all {
        own.insert(it, ());
    }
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
/// The folders of which somebody has to hear when something changes right in them.
fn watched(model: &Model) -> BTreeSet<Place> {
    let mut all = tree::shown(model);
    all.extend(changes::watched(model));
    all
}
/// What git said of this checkout, and of no other one that has its place meanwhile. It counts for as long as it is that one.
pub fn git_says(cx: &mut Cx<'_>, of: &OneCheckout, says: GitSays) {
    if let Some(it) = cx.model.workspace.still(of) {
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
    cx.model.workspace.listed(project)?;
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
    model.workspace.project(project).map(|it| &it.folder)
}
/// Whether an agent may work here (a real place) for a session that works there: in its folder, in its project, or in another
/// checkout of that.
pub fn is_part_of(model: &Model, of: &OpenIn, place: &Place) -> Result<(), Refusal> {
    let it = &model.workspace;
    let project = of.project.and_then(|project| folder_of(model, project).ok());
    let checkouts = project.into_iter().flat_map(|project| it.others_of(model.engine.homes(), project)).map(|it| &it.folder);
    let is_in = [Some(&of.folder), project].into_iter().flatten().chain(checkouts).any(|folder| it.real_name(folder).way_to(place).is_some());
    if is_in { Ok(()) } else { Err(Refusal::new(ErrorCode::OutsideProject, "An agent works in the project of its session, or in a checkout of that. Start it there.")) }
}
/// The folder of an open session.
pub fn worked_in(model: &Model, session: SessionId) -> Option<&Place> {
    model.workspace.open.get(&session).map(|it| &it.folder)
}
/// Whether it is in the list of projects, which is all that anybody is shown of them. If not, it is refused like one that isn't there.
pub fn is_listed(model: &Model, project: ProjectId) -> Result<(), Refusal> {
    model.workspace.listed(project).map(drop)
}
/// **What stands for a project:** itself, or for one in a worktree the same folder in the main checkout of its repository. `repo-fix/web` is
/// `repo/web`, and not all of `repo`. It is the last that could be told of the very folder that it has, also when that is gone or nobody
/// can look; and it is the same whoever asks. `None`: nobody could tell yet.
pub fn main_of(model: &Model, project: ProjectId) -> Option<&Place> {
    model.workspace.projects.get(&project)?.main.as_ref()
}
/// The same for any real folder. If nobody can tell now, a project that has it still knows. Where chats run is no project.
pub fn main_at(model: &Model, folder: &Place) -> Option<Place> {
    let it = &model.workspace;
    let known = || main_of(model, it.project_at(folder)?).cloned();
    it.main_of(folder).or_else(known).filter(|_| !it.is_where_chats_run(folder))
}
/// [`main_at`] for a worker, who comes to folders that nobody has looked at: it looks itself.
pub fn mains_for_a_worker(model: &Model) -> Mains {
    let it = &model.workspace;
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
    #[cfg(test)]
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
    model.workspace.project(project).is_ok_and(|it| model.workspace.main_of(&it.folder).is_some())
}
/// Every project of which somebody knows what stands for it, listed or not.
pub fn mains(model: &Model) -> impl Iterator<Item = (ProjectId, &Place)> {
    model.workspace.projects.iter().filter_map(|(id, it)| Some((*id, it.main.as_ref()?)))
}
/// Where chats run, that are in no project.
pub fn chats(model: &Model) -> Option<&Place> {
    model.workspace.own.iter().find(|((of, _), ())| *of == Held::Chats).map(|((_, folder), ())| folder)
}
/// The project that has this very folder.
pub fn project_at(model: &Model, folder: &Place) -> Option<ProjectId> {
    model.workspace.project_at(folder)
}
/// The one that this viewer has chosen, or the first of the list.
pub fn selected(model: &Model, who: &Caller) -> Option<ProjectId> {
    let chosen = model.workspace.selected.get(&roots::viewer(who)).copied();
    chosen.filter(|id| model.workspace.listed(*id).is_ok()).or_else(|| model.workspace.first_listed())
}
/// What this viewer's Files tree shows for a project's or a session's folder.
pub fn tree_root<'a>(model: &'a Model, who: &Caller, base: &'a Place) -> &'a Place {
    model.workspace.tree_root(roots::viewer(who), base).unwrap_or(base)
}
/// The checkout that this folder is the top of, for whoever has git look at it. `None`: none is known there.
pub fn one_checkout(model: &Model, folder: &Place) -> Option<OneCheckout> {
    model.workspace.one_checkout(folder)
}
/// What would be lost with a folder that is taken off a list, for the question to the user.
pub fn unsaved_in(cx: &Cx<'_>, folder: &Place) -> Option<Warning> {
    Warning::all(crate::tables::ABOVE_FOLDERS.iter().filter_map(|it| it.unsaved_in(cx, folder)))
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
    pub(crate) fn knows_session(&self, session: SessionId) -> bool {
        self.open.get(&session).is_some()
    }
    /// As if its project had been removed.
    pub(crate) fn forbid(&mut self, folder: &Place) {
        self.projects.remove_each(|_, it| it.folder == *folder);
        self.own.remove(&(Held::ReadOnly, folder.clone()));
    }
}

stubs! {
    files: FileCreate FileCreateFolder FileMove FileCopy FileTrash FileRestore FileRevealOutside FileCopyPath DockList DockAddResource DockRemoveResource DockRecipeSave DockRecipeDelete;
}
