//! The projects: what is stored of each, how one comes and goes, and the list that everybody sees.
//!
//! **Finding one isn't adding it.** A folder with conversations in it gets a row, so that its id stays. As long as nobody decided
//! anything about it, it is listed only while its folder is there, and goes with its last conversation. What was added by hand,
//! named, pinned, hidden or is open stays.

use std::collections::{BTreeMap, BTreeSet};

use deckhand_protocol::{
    authority::{Is, Target},
    caller::Caller,
    command::desk::{Done, NewProject, ProjectAdd, ProjectRename, ProjectReply, ProjectSelect},
    error::{ErrorCode, Refusal},
    id::{DockId, ProjectId},
    policy::Reach,
    table::Table,
    text::{FileKind, Line, Wall},
    view::{Mark, ProjectRow},
};
use serde::{Deserialize, Serialize};

use super::{
    Held, Looked, News, Reading, Seen, Talked, Workspace, above,
    folders::{self, Found},
    roots::viewer,
    tidy, tree,
};
use crate::{
    engine::{Cx, Handle, Outcome, Step, io::files::Id, on},
    model::{Model, place::Place},
    policy, settings,
    views::See,
};

/// What somebody decided about a folder, or nobody can tell again. Whether it is there, what it is called without a name and which
/// branch it is on, a worker finds out (`Looked`). One of another machine isn't in here.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Project {
    /// The real one: its agents run there.
    pub folder: Place,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<Line>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub by_hand: bool,
    /// The user took it out of the list. A search still finds it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hidden: bool,
    /// Its folder was gone, and the user let go of it. It isn't listed until that is there again, or somebody adds it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub forgotten: bool,
    /// The Dry Dock that it is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dock: Option<DockId>,
    /// Since when it has a row.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since: Option<Wall>,
    /// Which folder that was when all were looked at last: another one can have its place since.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub is: Option<Id>,
    /// What stands for it in its repository's main checkout, or itself: the last that could be told of this very folder, also when it is
    /// gone since. `None`: nobody could tell yet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub main: Option<Place>,
}
impl Project {
    pub fn at(folder: Place) -> Self {
        Self { folder, name: None, by_hand: false, hidden: false, forgotten: false, dock: None, since: None, is: None, main: None }
    }
}

impl Workspace {
    pub(super) fn project(&self, id: ProjectId) -> Result<&Project, Refusal> {
        self.projects.get(&id).ok_or_else(|| Refusal::new(ErrorCode::NotFound, format!("There is no {id}.")))
    }
    pub(super) fn project_at(&self, folder: &Place) -> Option<ProjectId> {
        self.projects.iter().find(|(_, it)| it.folder == *folder).map(|(id, _)| *id)
    }
    fn is_open(&self, id: ProjectId) -> bool {
        self.open.iter().any(|(_, it)| it.project == Some(id))
    }

    /// **The list of projects.** Whoever selects one, adds, finds or forgets it goes by this, and so does what is shown.
    fn list(&self) -> impl Iterator<Item = Listed<'_>> {
        let open: BTreeSet<ProjectId> = self.open.iter().filter_map(|(_, it)| it.project).collect();
        self.projects.iter().filter_map(move |(id, is)| self.row(*id, is, open.contains(id)))
    }
    /// `None`: it isn't in the list, though it has a row, for whatever hangs on that.
    fn row<'a>(&'a self, id: ProjectId, is: &'a Project, open: bool) -> Option<Listed<'a>> {
        let (looked, used) = (self.looked(&is.folder), self.used.get(&id).copied().unwrap_or_default());
        let (missing, in_use) = (looked.is_some_and(|it| it.is.is_none()), used.pinned.is_some() || used.waits || open);
        let is_kept = in_use || is.by_hand || is.name.is_some() || is.hidden || is.dock.is_some();
        // (where chats run isn't a project, also if it was one before)
        let is_listed = !is.forgotten && (!missing || is_kept) && !self.is_where_chats_run(&is.folder);
        is_listed.then_some(Listed { id, is, looked, pinned: used.pinned, in_use, missing, temporary: false, shown: false })
    }
    pub(super) fn is_where_chats_run(&self, folder: &Place) -> bool {
        self.own.iter().any(|((of, it), ())| *of == Held::Chats && it == folder)
    }
    pub(super) fn listed(&self, id: ProjectId) -> Result<&Project, Refusal> {
        self.row(id, self.project(id)?, self.is_open(id)).map(|row| row.is).ok_or_else(|| Refusal::new(ErrorCode::NotFound, format!("{id} isn't in the list of projects.")))
    }
    pub(super) fn listed_at(&self, folder: &Place) -> Option<ProjectId> {
        self.project_at(folder).filter(|id| self.listed(*id).is_ok())
    }
    pub(super) fn first_listed(&self) -> Option<ProjectId> {
        self.list().next().map(|row| row.id)
    }
}
struct Listed<'a> {
    id: ProjectId,
    is: &'a Project,
    looked: Option<&'a Looked>,
    pinned: Option<u32>,
    /// Pinned or open, or work waits there.
    in_use: bool,
    missing: bool,
    /// Only for the view, which says these two.
    temporary: bool,
    shown: bool,
}
/// A command that names a project is about it, as far as it is from whoever sent it.
fn about(cx: &Cx<'_>, id: ProjectId) -> Result<Target, Refusal> {
    cx.model[Workspace].listed(id)?;
    let is_own = matches!(cx.caller, Caller::Agent { agent, .. } if policy::origin(cx.model, agent).is_some_and(|it| it.project == Some(id)));
    Ok(Target::new(if is_own { Reach::SameProject } else { Reach::AllLocal }, Is::Thing { started: false, taken_over: false }))
}

/// Staged project attributes for offline import without starting folder scans.
#[derive(Debug, Clone, PartialEq)]
pub struct BringsProject {
    pub folder: Place,
    pub name: Option<Line>,
    pub by_hand: bool,
    pub hidden: bool,
    pub forgotten: bool,
}

/// Snapshot of a stored project row for inspection and verification.
#[derive(Debug, Clone, PartialEq)]
pub struct ProjectInfo {
    pub id: ProjectId,
    pub folder: Place,
    pub name: Option<Line>,
    pub by_hand: bool,
    pub hidden: bool,
    pub forgotten: bool,
}

/// Inserts a project row offline with a deterministic fresh id and zero filesystem work.
/// Refuses Chats/account folders and duplicate folders.
pub fn brings_project(cx: &mut Cx<'_>, item: BringsProject) -> Result<ProjectId, Refusal> {
    let it = &cx.model[Workspace];
    if it.projects.has_unread() {
        return Err(Refusal::new(ErrorCode::CoreOutdated, "Stored projects cannot be read."));
    }
    if it.is_where_chats_run(&item.folder) {
        return Err(Refusal::new(ErrorCode::WrongKind, "Chats run in that folder. They have their own place in the list."));
    }
    if it.own.iter().any(|((of, own), ())| *of == Held::Account && (own.way_to(&item.folder).is_some() || item.folder.way_to(own).is_some())) {
        return Err(Refusal::new(ErrorCode::NoAccess, "That folder belongs to a harness: its sign-ins and conversations are in there."));
    }
    if it.project_at(&item.folder).is_some() {
        return Err(Refusal::new(ErrorCode::AlreadyExists, format!("{} already has a project row.", item.folder.told())));
    }
    let name = item.name.and_then(|line| {
        let trimmed = line.as_str().trim();
        (!trimmed.is_empty()).then(|| Line::cleaned(trimmed))
    });
    let id = cx.new_id();
    let project = Project { folder: item.folder.clone(), name, by_hand: item.by_hand, hidden: item.hidden, forgotten: item.forgotten, dock: None, since: Some(cx.now().wall), is: None, main: None };
    cx.model[Workspace].projects.insert(id, project);
    cx.show_folder(&item.folder);
    if !item.forgotten {
        folders::is_project_now(cx, &item.folder);
    }
    Ok(id)
}

/// Sets the local window's selected project offline without triggering tree scans.
pub fn brings_selected(cx: &mut Cx<'_>, project: ProjectId) -> Result<(), Refusal> {
    cx.model[Workspace].listed(project)?;
    cx.model[Workspace].standalone.remove(&());
    cx.model[Workspace].selected.insert(None, project);
    Ok(())
}

/// All stored project rows, including hidden and forgotten entries.
pub fn stored_projects(model: &Model) -> Vec<ProjectInfo> {
    model[Workspace].projects.iter().map(|(id, p)| ProjectInfo { id: *id, folder: p.folder.clone(), name: p.name.clone(), by_hand: p.by_hand, hidden: p.hidden, forgotten: p.forgotten }).collect()
}

/// Ensures a folder is listed as a project without changing any viewer's selected project.
/// Refuses folders owned by Deckhand itself (chats or harness account directories).
pub fn ensure_listed(cx: &mut Cx<'_>, folder: &Place) -> Result<ProjectId, Refusal> {
    if let Some(id) = cx.model[Workspace].listed_at(folder) {
        return Ok(id);
    }
    let it = &cx.model[Workspace];
    if it.is_where_chats_run(folder) {
        return Err(Refusal::new(ErrorCode::WrongKind, "Chats run in that folder. They have their own place in the list."));
    }
    if it.own.iter().any(|((of, own), ())| *of == Held::Account && own.way_to(folder).is_some()) {
        return Err(Refusal::new(ErrorCode::NoAccess, "That folder belongs to a harness: its sign-ins and conversations are in there."));
    }
    let id = at(cx, folder);
    change(cx, id, |project| (project.by_hand, project.hidden, project.forgotten) = (true, false, false))?;
    folders::is_project_now(cx, folder);
    settle(cx);
    Ok(id)
}

/// The project at this real folder. If there is none, there is now.
fn at(cx: &mut Cx<'_>, folder: &Place) -> ProjectId {
    if let Some(id) = cx.model[Workspace].project_at(folder) {
        return id;
    }
    let id = cx.new_id();
    let is = cx.model[Workspace].looked(folder).and_then(|it| it.is);
    let project = Project { since: Some(cx.now().wall), is, main: cx.model[Workspace].main_of(folder), ..Project::at(folder.clone()) };
    cx.model[Workspace].projects.insert(id, project);
    cx.show_folder(folder);
    folders::is_project_now(cx, folder);
    cx.tell(News::Added(id));
    id
}
pub fn change(cx: &mut Cx<'_>, id: ProjectId, change: impl FnOnce(&mut Project)) -> Result<(), Refusal> {
    cx.model[Workspace].project(id)?;
    cx.model[Workspace].projects.change(&id).map(change);
    Ok(())
}

/// Somebody tells of conversations in these folders, as they are named there, and began to read them then. `whole`: these are all.
pub fn told(cx: &mut Cx<'_>, found: Vec<Seen>, at: Reading, whole: bool) {
    let it = &mut cx.model[Workspace];
    // (a reading of all that began later knew of these. What it hadn't is gone)
    if it.read.get(&()).is_some_and(|last| at < *last) {
        return;
    }
    if whole {
        it.read.insert((), at);
        it.talks.remove_each(|_, talk| talk.told < at);
    }
    for Seen { folder, newest, oldest } in found {
        let talk = Talked { newest, oldest, told: at };
        let talk = it.talks.get(&folder).map_or(talk, |known| known.and(talk));
        it.talks.insert(folder, talk);
    }
    counts(cx);
}
/// **Which projects there are is worked out** from the conversations as they are named, and from where these names lead. This is all of
/// it, after every look: as long as one name isn't sure, nobody goes, and the next look does what this one couldn't.
pub fn settle(cx: &mut Cx<'_>) {
    if !counts(cx) || cx.model[Workspace].read.get(&()).is_none() {
        return;
    }
    let it = &cx.model[Workspace];
    let ids = it.projects.iter().filter(|(id, project)| it.talked.get(id).is_none() && !is_wanted(cx.model, **id, project));
    for id in ids.map(|(id, _)| *id).collect::<Vec<_>>() {
        goes(cx, id);
    }
}
/// Its part that takes nobody away: when somebody talked in each project, and a row for each folder that surely is here, where somebody
/// talks. Whether every name is sure. News of a project count at once by the last that is known of their name.
fn counts(cx: &mut Cx<'_>) -> bool {
    let it = &cx.model[Workspace];
    let (mut talks, mut is_all_sure) = (BTreeMap::<Place, (Talked, bool)>::new(), true);
    for (name, talk) in it.talks.iter() {
        let (folder, is_sure) = it.leads(name, talk.told);
        is_all_sure &= is_sure;
        // (one folder can be written in several ways)
        talks.entry(folder).and_modify(|known| *known = (known.0.and(*talk), known.1 || is_sure)).or_insert((*talk, is_sure));
    }
    let known: BTreeSet<&Place> = it.projects.iter().map(|(_, it)| &it.folder).collect();
    // (one that a conversation remembers and nobody else is no project, nor is the one where chats run)
    let is_new = |folder: &Place| !known.contains(folder) && it.is_there(folder) == Some(true) && !it.is_where_chats_run(folder);
    let new: Vec<_> = talks.iter().filter(|(folder, (_, is_sure))| *is_sure && is_new(folder)).map(|(folder, _)| folder.clone()).collect();
    for folder in &new {
        at(cx, folder);
    }
    let Workspace { projects, talked, .. } = &mut cx.model[Workspace];
    for (id, project) in projects.iter() {
        match talks.get(&project.folder) {
            Some((talk, _)) if talked.get(id) != Some(talk) => drop(talked.insert(*id, *talk)),
            Some(_) => {}
            None => drop(talked.remove(id)),
        }
    }
    if !new.is_empty() {
        tree::settle(cx);
    }
    is_all_sure
}
/// A project goes with its folder, and not with the place, if both that folder and another one in its place were seen in one look. Without
/// another one it stays where it is: a folder can be gone and come back, or be put back from a backup, and is a new one then. From where
/// to where those went that stood for themselves. `None`: each has the folder that it had.
pub fn moved(cx: &mut Cx<'_>, found: &Found) -> Option<Vec<(Place, Place)>> {
    let it = &cx.model[Workspace];
    let here: BTreeMap<Id, &Place> = found.here(it).collect();
    let now: BTreeMap<&Place, Id> = here.iter().map(|(id, at)| (*at, *id)).collect();
    let mut moves: BTreeMap<&Place, ProjectId> = BTreeMap::new();
    for (id, project) in it.projects.iter() {
        let was = project.is.filter(|is| now.get(&project.folder).is_some_and(|now| now != is));
        if let Some(to) = was.and_then(|is| here.get(&is)) {
            moves.entry(to).or_insert(*id);
        }
    }
    // (no two have one folder: where another project stays, nobody comes)
    while let Some(to) = moves.keys().find(|to| it.project_at(to).is_some_and(|id| !moves.values().any(|goes| *goes == id))).copied() {
        moves.remove(to);
    }
    let moves: Vec<_> = moves.into_iter().map(|(to, id)| (to.clone(), id)).collect();
    let (mut went, has_moved) = (vec![], !moves.is_empty());
    for (to, id) in moves {
        cx.show_folder(&to);
        folders::is_project_now(cx, &to);
        let project = cx.model[Workspace].projects.change(&id).expect("just seen");
        let from = std::mem::replace(&mut project.folder, to.clone());
        if project.main.as_ref() == Some(&from) {
            project.main = Some(to.clone());
            went.push((from, to));
        }
    }
    let is_new = |project: &Project| now.get(&project.folder).copied().filter(|now| project.is != Some(*now));
    let new: Vec<_> = cx.model[Workspace].projects.iter().filter_map(|(id, project)| Some((*id, is_new(project)?))).collect();
    let is_any_new = !new.is_empty();
    for (id, is) in new {
        let project = cx.model[Workspace].projects.change(&id).expect("just seen");
        (project.is, project.main) = (Some(is), None);
    }
    (has_moved || is_any_new).then_some(went)
}
/// What stands for each in its repository's main checkout, as far as somebody could tell. What nobody could tell now stays as it was, but
/// for a folder that is another one since. `went`: what [`moved`] says.
pub fn stand(cx: &mut Cx<'_>, went: Option<Vec<(Place, Place)>>) {
    let it = &cx.model[Workspace];
    let is_same = |project: &Project| it.looked(&project.folder).is_none_or(|looked| looked.is.is_none() || looked.is == project.is);
    let now = |project: &Project| it.main_of(&project.folder).or_else(|| project.main.clone().filter(|_| is_same(project)));
    let new = it.projects.iter().map(|(id, project)| (*id, now(project), project)).filter(|(_, now, project)| *now != project.main);
    let new: Vec<_> = new.map(|(id, now, project)| (id, now, is_same(project))).collect();
    if new.is_empty() && went.is_none() {
        return;
    }
    let mut went = went.unwrap_or_default();
    for (id, main, is_same) in new {
        let project = cx.model[Workspace].projects.change(&id).expect("just seen");
        let was = std::mem::replace(&mut project.main, main.clone());
        // (it stood for itself, and is in a worktree now)
        if let (Some(was), Some(main), true) = (was, main, is_same)
            && was == project.folder
        {
            match went.iter_mut().find(|(_, to)| *to == was) {
                Some((_, to)) => *to = main,
                None => went.push((was, main)),
            }
        }
    }
    cx.tell(News::Stands { went });
}
/// Whether somebody decided something about it, or is in it.
fn is_wanted(model: &Model, id: ProjectId, project: &Project) -> bool {
    let it = &model[Workspace];
    let is_decided = project.by_hand || project.name.is_some() || project.hidden || project.dock.is_some();
    is_decided || it.used.get(&id).is_some_and(|it| it.pinned.is_some() || it.waits) || it.is_open(id) || policy::knows(model, id) || above(model).any(|it| it.needs(model, id))
}
fn goes(cx: &mut Cx<'_>, id: ProjectId) {
    let it = &mut cx.model[Workspace];
    it.projects.remove(&id);
    it.used.remove(&id);
    it.talked.remove(&id);
    it.selected.remove_each(|_, chosen| *chosen == id);
    cx.tell(News::Gone(id));
}
/// Those come back that were forgotten, and whose folder is there again.
pub fn came_back(cx: &mut Cx<'_>) {
    let it = &cx.model[Workspace];
    let back = it.projects.iter().filter(|(_, project)| project.forgotten && it.is_there(&project.folder) == Some(true));
    for (id, folder) in back.map(|(id, project)| (*id, project.folder.clone())).collect::<Vec<_>>() {
        cx.model[Workspace].projects.change(&id).expect("just seen").forgotten = false;
        folders::is_project_now(cx, &folder);
    }
}
pub fn forget_missing(cx: &mut Cx<'_>, which: Option<&[ProjectId]>) -> Vec<ProjectId> {
    let it = &mut cx.model[Workspace];
    let ids: Vec<_> = it.list().filter(|row| row.missing && !row.in_use && which.is_none_or(|which| which.contains(&row.id))).map(|row| row.id).collect();
    for id in &ids {
        it.projects.change(id).expect("just seen").forgotten = true;
    }
    it.selected.remove_each(|_, chosen| ids.contains(chosen));
    ids
}

// ---- commands

impl Handle<Workspace> for ProjectAdd {
    fn about(&self, _: &Cx<'_>) -> Result<Target, Refusal> {
        Ok(Target::new(Reach::AllLocal, Is::Thing { started: false, taken_over: false }))
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<ProjectReply> {
        let it = match self.what {
            NewProject::Folder(it) => it,
            NewProject::Dock(it) => {
                let folder = super::docks::ready(cx.model, &it.dock)?.folder.clone();
                return cx.wait(on::work(folders::Looks::at(cx, BTreeSet::from([folder]), BTreeSet::new())), Adds(Some(it.dock)));
            }
        };
        // (whoever isn't here is told no paths, and can still name a folder that they know)
        let folder = match it.folder.kind() {
            FileKind::Whole(path) => Place::new(path).ok(),
            FileKind::Home(path) => cx.model.engine.home().and_then(|home| home.inside(path)),
            FileKind::Handle { .. } => Some(cx.place(&it.folder, None)?),
            FileKind::Relative(_) => None,
        };
        let folder = folder.ok_or_else(|| Refusal::new(ErrorCode::BadArguments, "Name the folder by its whole path: `/…` or `~/…`."))?;
        cx.wait(on::work(folders::Looks::at(cx, BTreeSet::from([folder]), BTreeSet::new())), Adds(None))
    }
}
#[derive(Debug, Clone, PartialEq)]
struct Adds(Option<DockId>);
impl Step for Adds {
    type Came = Found;
    type Reply = ProjectReply;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Found, Refusal>) -> Outcome<ProjectReply> {
        let came = came?;
        let is = came.one()?;
        if self.0.as_ref().is_some_and(|id| !super::docks::is_root(cx.model, id, &is.real, is.folder())) {
            return Err(super::place::stale());
        }
        // What the user names has to be there: they wouldn't see it in the list, as if nothing had happened. An agent can name one that
        // it is about to make.
        let is_known = cx.model[Workspace].listed_at(&is.real).is_some();
        if is.folder().is_none() && !is_known && (cx.caller.is_user() || is.is.is_some()) {
            let named = cx.see().named(&is.real);
            return Err(match is.is {
                None => Refusal::new(ErrorCode::NotFound, format!("There is no folder {named}.")),
                Some(_) => Refusal::new(ErrorCode::WrongKind, format!("{named} isn't a folder.")),
            });
        }
        folders::no_project(cx, &is)?;
        folders::note(cx, &came, false);
        let project = at(cx, &is.real);
        change(cx, project, |it| {
            (it.by_hand, it.hidden, it.forgotten) = (true, false, false);
            if self.0.is_some() {
                it.dock = self.0;
            }
        })?;
        folders::is_project_now(cx, &is.real);
        settle(cx);
        selects(cx, project);
        Ok(ProjectReply { project }.into())
    }
}
/// (The window of another machine chooses among its own: here nothing moves for it.)
pub(super) fn selects(cx: &mut Cx<'_>, project: ProjectId) {
    if !matches!(cx.caller, Caller::UserElsewhere { .. }) {
        if viewer(cx.caller).is_none() {
            cx.model[Workspace].standalone.remove(&());
        }
        cx.model[Workspace].selected.insert(viewer(cx.caller), project);
        match cx.caller {
            Caller::UserHere {} => cx.tell(super::News::ChoseProject(None)),
            Caller::UserInBrowser { .. } => cx.tell(super::News::ChoseProject(cx.client())),
            _ => {}
        }
    }
    tree::settle(cx);
}
impl Handle<Workspace> for ProjectSelect {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        about(cx, self.project)
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        selects(cx, self.project);
        Ok(Done {}.into())
    }
}
impl Handle<Workspace> for ProjectRename {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        about(cx, self.project)
    }
    /// Without a name it is called what its folder is.
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let name = Line::cleaned(self.name.as_str().trim());
        change(cx, self.project, |it| it.name = Some(name).filter(|name| !name.as_str().is_empty()))?;
        Ok(Done {}.into())
    }
}

// ---- the list

pub fn rows(see: &See<'_>) -> Table<ProjectId, ProjectRow> {
    let (it, home) = (&see.model[Workspace], see.model.engine.home());
    let tidies = settings::tidies_projects(see.model);
    let mut all: Vec<Listed<'_>> = Vec::with_capacity(it.projects.len());
    all.extend(it.list().map(|row| {
        let temporary = tidies && tidy::is_temporary(&row.is.folder, see.model.engine.temporary());
        Listed { temporary, shown: !row.is.hidden && (row.in_use || !(tidies && row.missing || temporary)), ..row }
    }));
    let has_git = |row: &Listed<'_>| row.looked.is_some_and(|it| it.git.top);
    let rows: Vec<_> = all.iter().map(|row| tidy::Row { folder: &row.is.folder, top: row.is.by_hand || row.pinned.is_some() || has_git(row), shown: row.shown }).collect();
    let stands = if tidies { tidy::stands(&rows, home) } else { vec![tidy::Stands::default(); rows.len()] };
    let mut names: BTreeMap<&str, usize> = BTreeMap::new();
    for row in all.iter().filter(|row| row.shown && row.is.name.is_none()) {
        *names.entry(row.is.folder.name()).or_default() += 1;
    }

    let called = |row: &Listed<'_>| {
        let folder = &row.is.folder;
        let others = names.get(folder.name()).map_or(0, |all| all - usize::from(row.shown));
        let name = if others > 0 { longer(see, folder) } else { base(folder).into() };
        Line::of(&name).unwrap_or_else(|_| Line::cleaned(&name))
    };
    // (many rows can be in one)
    let mut groups: BTreeMap<&str, Line> = BTreeMap::new();
    let made = all.iter().zip(&stands).map(|(row, stands)| {
        let above = stands.under.map(|n| &all[n]);
        let group = stands.group.map(|group| groups.entry(group).or_insert_with(|| Line::cleaned(&group_name(see, above.map(|row| &row.is.folder), group))).clone());
        let talked = it.talked.get(&row.id);
        let row = ProjectRow {
            project: row.id,
            name: row.is.name.clone().unwrap_or_else(|| called(row)),
            folder: see.file(&row.is.folder),
            repository: has_git(row),
            mark: Mark::Quiet,
            unseen: false,
            missing: row.missing,
            temporary: row.temporary,
            hidden: row.is.hidden,
            pinned: row.pinned,
            parent: above.map(|row| row.id),
            group,
            branch: row.looked.and_then(|looked| it.branch(looked)),
            used: talked.and_then(|it| it.newest),
            created: talked.and_then(|it| it.oldest).or(row.is.since),
            dock: row.is.dock.clone(),
            linked: None,
            elsewhere: None,
            launch_revision: None,
        };
        (row.project, row)
    });
    Table(made.collect())
}
fn base(folder: &Place) -> &str {
    if folder.name().is_empty() { "/" } else { folder.name() }
}
/// More of its path, since another one is called the same. Whoever isn't here is told one folder more, and not where that is.
fn longer(see: &See<'_>, folder: &Place) -> String {
    let above = folder.folder().filter(|above| !above.name().is_empty());
    match see.model.engine.home().and_then(|home| home.way_to(folder)) {
        _ if see.is_elsewhere() => above.map_or_else(|| base(folder).into(), |above| format!("{}/{}", above.name(), folder.name())),
        Some(way) => format!("~/{way}"),
        None => see.named(folder),
    }
}
/// The folders between the row that it stands under and the group's, or where the group is if it stands under none.
fn group_name(see: &See<'_>, under: Option<&Place>, group: &str) -> String {
    let group = Place::new(group).expect("it is above a place");
    match under.and_then(|under| under.way_to(&group)) {
        Some(way) => way.into(),
        None => longer(see, &group),
    }
}
impl Workspace {
    /// The one that the checkout is on that this folder is in, once git has said it.
    fn branch(&self, folder: &Looked) -> Option<Line> {
        let (top, repository) = folder.git.of.as_ref()?;
        let checkout = self.repositories.get(repository)?.checkouts.iter().find(|it| it.folder == *top)?;
        checkout.git.as_ref()?.branch.clone()
    }
}
