//! The projects: what is stored of each, how one comes and goes, and the list that everybody sees.
//!
//! **Finding one isn't adding it.** A folder with conversations in it gets a row, so that its id stays. As long as nobody decided
//! anything about it, it is listed only while its folder is there, and goes with its last conversation. What was added by hand,
//! named, pinned, hidden or is open stays.

use std::collections::{BTreeMap, BTreeSet};

use deckhand_holder_wire::Moment;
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

use super::{Looked, News, Seen, Talked, Workspace, folders, git, roots::viewer, tidy};
use crate::{
    engine::{Cx, Handle, Outcome, Step, on},
    model::{Model, place::Place},
    policy, settings,
    tables::ABOVE_FOLDERS,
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
}
impl Project {
    pub fn at(folder: Place) -> Self {
        Self { folder, name: None, by_hand: false, hidden: false, forgotten: false, dock: None, since: None }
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
    fn is_pinned(&self, id: ProjectId) -> bool {
        self.used.get(&id).is_some_and(|it| it.pinned.is_some())
    }
}
/// A command that names a project is about it, as far as it is from whoever sent it.
fn about(cx: &Cx<'_>, id: ProjectId) -> Result<Target, Refusal> {
    cx.model.workspace.project(id)?;
    let is_own = matches!(cx.caller, Caller::Agent { agent, .. } if policy::project_of(cx.model, agent) == Some(id));
    Ok(Target::new(if is_own { Reach::SameProject } else { Reach::AllLocal }, Is::Thing { started: false, taken_over: false }))
}

/// The project at this real folder. If there is none, there is now.
fn at(cx: &mut Cx<'_>, folder: &Place) -> ProjectId {
    if let Some(id) = cx.model.workspace.project_at(folder) {
        return id;
    }
    let id = cx.new_id();
    let project = Project { since: Some(cx.now().wall), ..Project::at(folder.clone()) };
    cx.model.workspace.projects.insert(id, project);
    cx.show_folder(folder);
    folders::is_project_now(cx, folder);
    cx.tell(News::Added(id));
    id
}
pub fn change(cx: &mut Cx<'_>, id: ProjectId, change: impl FnOnce(&mut Project)) -> Result<(), Refusal> {
    cx.model.workspace.project(id)?;
    cx.model.workspace.projects.change(&id).map(change);
    Ok(())
}

/// What a scan found that began then. `whole`: whatever isn't among it had no conversations. What was told since counts more.
pub fn found(cx: &mut Cx<'_>, all: &[Seen], began: Moment, whole: bool) {
    let mut there: BTreeSet<ProjectId> = BTreeSet::new();
    let mut by_folder: BTreeMap<Place, ProjectId> = cx.model.workspace.projects.iter().map(|(id, it)| (it.folder.clone(), *id)).collect();
    for seen in all {
        let folder = cx.model.workspace.real_name(&seen.folder);
        let id = by_folder.get(&folder).copied();
        // (a chat's folder isn't a project, and neither is one that a conversation remembers and nobody else)
        let is_chats = cx.model.workspace.own.get(&(super::Held::Chats, folder.clone())).is_some();
        let is_new = id.is_none() && !is_chats && cx.model.workspace.is_there(&folder) == Some(true);
        let Some(id) = id.or_else(|| is_new.then(|| at(cx, &folder))) else { continue };
        by_folder.insert(folder, id);
        // (one folder can be written in several ways, and have conversations by each)
        let talked = &mut cx.model.workspace.talked;
        if talked.get(&id).is_none_or(|known| known.at <= began) {
            let other = talked.get(&id).filter(|_| there.contains(&id)).copied();
            let newest = other.and_then(|it| it.newest).max(seen.newest);
            let oldest = [other.and_then(|it| it.oldest), seen.oldest].into_iter().flatten().min();
            talked.insert(id, Talked { newest, oldest, at: began });
        }
        there.insert(id);
    }
    if whole {
        cx.model.workspace.talked.remove_each(|id, it| it.at <= began && !there.contains(id));
        let it = &cx.model.workspace;
        let ids = it.projects.iter().filter(|(id, project)| !there.contains(id) && it.talked.get(id).is_none() && !is_wanted(cx.model, **id, project));
        for id in ids.map(|(id, _)| *id).collect::<Vec<_>>() {
            goes(cx, id);
        }
    }
}
/// Whether somebody decided something about it, or is in it.
fn is_wanted(model: &Model, id: ProjectId, project: &Project) -> bool {
    let it = &model.workspace;
    let is_decided = project.by_hand || project.name.is_some() || project.hidden || project.dock.is_some();
    is_decided || it.used.get(&id).is_some_and(|it| it.pinned.is_some() || it.waits) || it.is_open(id) || policy::knows(model, id) || ABOVE_FOLDERS.iter().any(|above| above.needs(model, id))
}
fn goes(cx: &mut Cx<'_>, id: ProjectId) {
    let it = &mut cx.model.workspace;
    it.projects.remove(&id);
    it.used.remove(&id);
    it.talked.remove(&id);
    it.selected.remove_each(|_, chosen| *chosen == id);
    cx.tell(News::Gone(id));
}
/// Those come back that were forgotten, and whose folder is there again.
pub fn came_back(cx: &mut Cx<'_>) {
    let Workspace { projects, looked, .. } = &mut cx.model.workspace;
    projects.change_each(|_, it| it.forgotten &= looked.get(&it.folder).is_none_or(|looked| !looked.there));
}
pub fn forget_missing(cx: &mut Cx<'_>, which: Option<&[ProjectId]>) -> Vec<ProjectId> {
    let it = &mut cx.model.workspace;
    let is_free = |id: ProjectId| !it.is_pinned(id) && !it.is_open(id) && !it.used.get(&id).is_some_and(|it| it.waits);
    let is_gone = |id: ProjectId, project: &Project| !project.forgotten && it.is_there(&project.folder) == Some(false) && is_free(id);
    let ids: Vec<_> = it.projects.iter().filter(|(id, project)| which.is_none_or(|which| which.contains(id)) && is_gone(**id, project)).map(|(id, _)| *id).collect();
    for id in &ids {
        it.projects.change(id).expect("just seen").forgotten = true;
    }
    it.selected.remove_each(|_, chosen| ids.contains(chosen));
    ids
}

// ---- commands

impl Handle for ProjectAdd {
    fn about(&self, _: &Cx<'_>) -> Result<Target, Refusal> {
        Ok(Target::new(Reach::AllLocal, Is::Thing { started: false, taken_over: false }))
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<ProjectReply> {
        let NewProject::Folder(it) = self.what else {
            // (P5 makes them)
            return Err(Refusal::new(ErrorCode::NotFound, "There is no such Dry Dock."));
        };
        // (whoever isn't here is told no paths, and can still name a folder that they know)
        let folder = match it.folder.kind() {
            FileKind::Whole(path) => Place::new(path).ok(),
            FileKind::Home(path) => cx.model.engine.home().and_then(|home| home.inside(path)),
            FileKind::Handle { .. } => Some(cx.place(&it.folder, None)?),
            FileKind::Relative(_) => None,
        };
        let folder = folder.ok_or_else(|| Refusal::new(ErrorCode::BadArguments, "Name the folder by its whole path: `/…` or `~/…`."))?;
        cx.wait(on::work(folders::Looks { folders: vec![folder] }), Adds { began: cx.now().mono })
    }
}
#[derive(Debug, Clone, PartialEq)]
struct Adds {
    began: Moment,
}
impl Step for Adds {
    type Came = folders::Found;
    type Reply = ProjectReply;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<folders::Found, Refusal>) -> Outcome<ProjectReply> {
        let came = came?;
        let is = came.one()?;
        // What the user names has to be there: they wouldn't see it in the list, as if nothing had happened. An agent can name one that
        // it is about to make.
        let is_known = cx.model.workspace.project_at(&is.real).is_some();
        if !is.is_folder() && !is_known && (cx.caller.is_user() || is.kind.is_some()) {
            let named = cx.see().named(&is.real);
            return Err(match is.kind {
                None => Refusal::new(ErrorCode::NotFound, format!("There is no folder {named}.")),
                Some(_) => Refusal::new(ErrorCode::WrongKind, format!("{named} isn't a folder.")),
            });
        }
        folders::no_project(cx, &is)?;
        folders::note(cx, came, self.began);
        let project = at(cx, &is.real);
        change(cx, project, |it| (it.by_hand, it.hidden, it.forgotten) = (true, false, false))?;
        folders::is_project_now(cx, &is.real);
        selects(cx, project);
        Ok(ProjectReply { project }.into())
    }
}
/// (The window of another machine chooses among its own: here nothing moves for it.)
fn selects(cx: &mut Cx<'_>, project: ProjectId) {
    if !matches!(cx.caller, Caller::UserElsewhere { .. }) {
        cx.model.workspace.selected.insert(viewer(cx.caller), project);
    }
}
impl Handle for ProjectSelect {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        about(cx, self.project)
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        selects(cx, self.project);
        Ok(Done {}.into())
    }
}
impl Handle for ProjectRename {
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

struct Listed<'a> {
    id: ProjectId,
    is: &'a Project,
    looked: Option<&'a Looked>,
    pinned: Option<u32>,
    missing: bool,
    temporary: bool,
    shown: bool,
}
pub fn rows(see: &See<'_>) -> Table<ProjectId, ProjectRow> {
    let (it, home) = (&see.model.workspace, see.model.engine.home());
    let tidies = settings::tidies_projects(see.model);
    let open: BTreeSet<ProjectId> = it.open.iter().filter_map(|(_, it)| it.project).collect();
    let mut all: Vec<Listed<'_>> = Vec::with_capacity(it.projects.len());
    for (id, is) in it.projects.iter() {
        let looked = it.looked(&is.folder);
        let (used, missing) = (it.used.get(id).copied().unwrap_or_default(), looked.is_some_and(|it| !it.there));
        let in_use = used.pinned.is_some() || used.waits || open.contains(id);
        let is_listed = !is.forgotten && (!missing || in_use || is.by_hand || is.name.is_some() || is.hidden || is.dock.is_some());
        let temporary = tidies && tidy::is_temporary(&is.folder, see.model.engine.temporary());
        let shown = !is.hidden && (in_use || !(tidies && missing || temporary));
        if is_listed {
            all.push(Listed { id: *id, is, looked, pinned: used.pinned, missing, temporary, shown });
        }
    }
    let has_git = |row: &Listed<'_>| row.looked.is_some_and(|it| it.has_git);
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
    /// The one that the checkout is on that this folder is in.
    fn branch(&self, folder: &Looked) -> Option<Line> {
        let (top, repository) = (folder.top.as_ref()?, folder.repository.as_ref()?);
        let checkout = self.repositories.get(repository)?.checkouts.iter().find(|it| it.folder == *top)?;
        if let git::Head::Branch(branch) = &checkout.head { Some(branch.clone()) } else { None }
    }
}
