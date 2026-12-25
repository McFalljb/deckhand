//! What is at a folder that somebody named: a worker looks, and what it found is a fact with its time. An older one never
//! takes the place of a newer one, and one that couldn't be told says nothing.

use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};

use deckhand_holder_wire::Moment;
use deckhand_protocol::{
    authority::{Is, Target},
    command::desk::{Done, ProjectRescan, WorkspaceForget},
    error::{ErrorCode, Refusal},
    id::ProjectId,
    number::Count,
    policy::Reach,
    text::Line,
    view::RecentFolder,
};

use super::{Bounds, Held, Looked, Seen, Workspace, checkouts, git, projects, unsaved_in};
use crate::{
    engine::{
        Cx, Handle, Outcome, Step, Unasked, Warning,
        io::{
            Effect, Outside, Pool, Work,
            files::{Kind, Last, SignIn},
        },
        on,
    },
    limits::RECENT_FOLDERS_MAX,
    model::place::Place,
    tables::ABOVE_FOLDERS,
    views::See,
};

/// Looks at folders. Nothing in them is read but git's own files.
#[derive(Debug, Clone, PartialEq)]
pub struct Looks {
    pub folders: Vec<Place>,
    /// If somebody named it who doesn't get everywhere: of the only one.
    pub bounds: Option<Bounds>,
}
pub struct Found {
    looks: Vec<Look>,
    repositories: BTreeMap<Place, git::Repository>,
}
struct Look {
    asked: Place,
    is: Result<There, Refusal>,
}
#[derive(Debug, Clone, PartialEq)]
pub struct There {
    pub real: Place,
    /// `None`: nothing is there.
    pub kind: Option<Kind>,
    /// It is private to an agent.
    pub guarded: bool,
    has_git: bool,
    top: Option<Place>,
    pub repository: Option<Place>,
}
impl There {
    pub fn is_folder(&self) -> bool {
        self.kind == Some(Kind::Folder)
    }
}
impl Work for Looks {
    type Made = Found;
    const POOL: Pool = Pool::Files;
    const EFFECT: Effect = Effect::Looks;
    const AT_MOST: Duration = Duration::from_secs(60);
    /// (If it has to end, it tells what it has.)
    fn work(self, outside: &mut dyn Outside) -> Result<Found, Refusal> {
        let mut found = Found { looks: vec![], repositories: BTreeMap::new() };
        for folder in self.folders {
            if outside.cancelled() {
                break;
            }
            let files = outside.files();
            let at = if let Some(bounds) = &self.bounds { bounds.look(files) } else { files.at(&folder, Last::Followed) };
            let is = at.map(|at| {
                let mut there = There { real: at.real, kind: at.is.as_ref().map(|is| is.kind), guarded: false, has_git: false, top: None, repository: None };
                if there.is_folder() {
                    there.guarded = at.is.is_some_and(|is| is.sign_in == SignIn::Is);
                    there.has_git = there.real.inside(".git").is_some_and(|git| files.at(&git, Last::Itself).is_ok_and(|git| git.is.is_some()));
                    (there.top, there.repository) = git::belongs(files, &there.real).unzip();
                }
                if let Some(common) = &there.repository
                    && !found.repositories.contains_key(common)
                {
                    found.repositories.insert(common.clone(), git::read(files, common));
                }
                there
            });
            found.looks.push(Look { asked: folder, is });
        }
        Ok(found)
    }
}
impl Found {
    /// What is at the only folder that was asked about.
    pub fn one(&self) -> Result<There, Refusal> {
        self.looks.first().map_or_else(|| Err(Refusal::new(ErrorCode::Cancelled, "Nobody looked.")), |look| look.is.clone())
    }
}

/// Notes what a worker found that was sent at `began`.
pub fn note(cx: &mut Cx<'_>, found: Found, began: Moment) {
    let it = &mut cx.model.workspace;
    for (common, repository) in found.repositories {
        if it.repositories.get(&common).is_none_or(|known| known.at <= began) {
            it.repositories.insert(common, checkouts::Known { checkouts: repository.checkouts, at: began, changed: false });
        }
    }
    for Look { asked, is } in found.looks {
        let Ok(is) = is else { continue };
        if it.looked.get(&is.real).is_some_and(|known| known.at > began) {
            continue;
        }
        if asked != is.real {
            it.names.insert(asked, is.real.clone());
        } else {
            it.names.remove(&asked);
        }
        let there = is.is_folder();
        it.looked.insert(is.real, Looked { there, has_git: is.has_git, top: is.top, repository: is.repository, at: began });
    }
    projects::came_back(cx);
    forget_facts(cx);
    checkouts::drop_lost(cx);
}
/// What nobody needs any more: of folders that are no project's, no session's, and none that was opened lately.
fn forget_facts(cx: &mut Cx<'_>) {
    /// More than that, and those go that nobody has. (v1: `WT_WHERE_MAX`)
    const MORE: usize = 256;
    let it = &cx.model.workspace;
    if it.looked.len() <= it.projects.len() + it.open.len() + it.recent.len() + MORE {
        return;
    }
    let had: BTreeSet<Place> = known(&cx.model.workspace).into_iter().collect();
    let it = &mut cx.model.workspace;
    it.looked.remove_each(|folder, _| !had.contains(folder));
    it.names.remove_each(|_, real| !had.contains(real));
    let used: BTreeSet<Place> = it.looked.iter().filter_map(|(_, it)| it.repository.clone()).collect();
    it.repositories.remove_each(|common, _| !used.contains(common));
}
/// Every folder that something is known of for good, or as long as a session is open.
fn known(it: &Workspace) -> Vec<Place> {
    let projects = it.projects.iter().map(|(_, it)| it.folder.clone());
    projects.chain(it.open.iter().map(|(_, it)| it.folder.clone())).chain(it.recent.iter().map(|(folder, _)| folder.clone())).collect()
}

// ---- all of them

/// How long between two looks at everything that nobody asked for. (v1: `RESCAN_ON_ACTIVE`)
const BETWEEN: Duration = Duration::from_secs(3 * 60);
/// For a look at everything. Reading the conversations comes before it.
const SCAN_WAIT: Duration = Duration::from_secs(120);

#[derive(Debug, Clone, PartialEq)]
pub struct Scan {
    began: Moment,
    /// Until it is over.
    running: bool,
}

/// Begins to look at everything again, if nobody does just now.
fn scans(cx: &mut Cx<'_>) -> Result<(), Refusal> {
    let now = cx.now().mono;
    if cx.model.workspace.scan.get(&()).is_some_and(|scan| scan.running && now.since(scan.began) <= SCAN_WAIT) {
        return Ok(());
    }
    cx.model.workspace.scan.insert((), Scan { began: now, running: true });
    let will_tell = ABOVE_FOLDERS.iter().filter(|it| it.reads_again(cx)).count() > 0;
    if will_tell { Ok(()) } else { seen(cx, vec![], false) }
}
pub fn look_at_all(cx: &mut Cx<'_>) {
    // (without room, the next one who comes begins it)
    if !known(&cx.model.workspace).is_empty() && scans(cx).is_err() {
        cx.model.workspace.scan.remove(&());
    }
}
pub fn glance(cx: &mut Cx<'_>) {
    let last = cx.model.workspace.scan.get(&()).map(|scan| scan.began);
    if last.is_none_or(|last| cx.now().mono.since(last) >= BETWEEN) {
        look_at_all(cx);
    }
}
pub fn seen(cx: &mut Cx<'_>, found: Vec<Seen>, whole: bool) -> Result<(), Refusal> {
    let folders: BTreeSet<Place> = found.iter().map(|it| it.folder.clone()).chain(known(&cx.model.workspace)).collect();
    let work = Looks { folders: folders.into_iter().collect(), bounds: None };
    let last = cx.model.workspace.projects.iter().last().map(|(id, _)| *id);
    let step = Scanned { found, whole, began: cx.now().mono, last };
    cx.begin(on::work(work), step)
}
#[derive(Debug, Clone, PartialEq)]
struct Scanned {
    found: Vec<Seen>,
    whole: bool,
    began: Moment,
    /// The newest project then. What came while the worker looked isn't among what was found.
    last: Option<ProjectId>,
}
impl Step for Scanned {
    type Came = Found;
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Found, Refusal>) -> Outcome<Done> {
        if let Some(scan) = cx.model.workspace.scan.change(&()) {
            scan.running = false;
        }
        if let Ok(came) = came {
            let is_all = came.looks.len() >= self.found.len();
            note(cx, came, self.began);
            projects::found(cx, &self.found, self.last.filter(|_| self.whole && is_all));
        }
        cx.end(&(), |_: &Rescans| true);
        Ok(Done {}.into())
    }
}
impl Unasked for Scanned {
    fn still(&self, _: &Cx<'_>) -> bool {
        true
    }
}

impl Handle for ProjectRescan {
    /// Whoever asks while it is being done waits for that one.
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        scans(cx)?;
        cx.wait(on::word(SCAN_WAIT), Rescans)
    }
}
#[derive(Debug, Clone, PartialEq)]
struct Rescans;
impl Step for Rescans {
    type Came = ();
    type Reply = Done;
    fn go_on(self, _: &mut Cx<'_>, came: Result<(), Refusal>) -> Outcome<Done> {
        came.map(|()| Done {}.into())
    }
}

// ---- one of them

/// Begins to look at this folder, if nobody does just now. What is found is a fact, and whoever waits for it goes on. `bounds`: of
/// whoever named it.
pub fn look_at(cx: &mut Cx<'_>, folder: &Place, bounds: Option<Bounds>) -> Result<(), Refusal> {
    let now = cx.now().mono;
    if cx.model.workspace.looking.get(folder).is_some_and(|began| now.since(*began) < Looks::AT_MOST * 2) {
        return Ok(());
    }
    let work = Looks { folders: vec![folder.clone()], bounds };
    cx.begin(on::work(work), LooksAt { folder: folder.clone(), began: now })?;
    cx.model.workspace.looking.insert(folder.clone(), now);
    Ok(())
}
#[derive(Debug, Clone, PartialEq)]
struct LooksAt {
    folder: Place,
    began: Moment,
}
impl Step for LooksAt {
    type Came = Found;
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Found, Refusal>) -> Outcome<Done> {
        cx.model.workspace.looking.remove(&self.folder);
        if let Ok(came) = came {
            note(cx, came, self.began);
        }
        cx.end(&(), |step: &checkouts::Lists| step.base == self.folder);
        Ok(Done {}.into())
    }
}
impl Unasked for LooksAt {
    fn still(&self, cx: &Cx<'_>) -> bool {
        cx.model.workspace.looking.get(&self.folder) == Some(&self.began)
    }
}

// ---- those that were opened by themselves

pub fn opened_alone(cx: &mut Cx<'_>, folder: &Place) {
    // (without room, the next look at everything finds it)
    let _ = look_at(cx, folder, None);
    let it = &mut cx.model.workspace;
    if it.projects.iter().any(|(_, project)| !project.forgotten && project.folder.way_to(folder).is_some()) {
        return;
    }
    let last = it.recent.iter().map(|(_, at)| at.get()).max().unwrap_or_default();
    it.recent.insert(folder.clone(), Count::new(last + 1).unwrap_or(Count::MAX));
    while it.recent.len() > RECENT_FOLDERS_MAX {
        let first = it.recent.iter().min_by_key(|(_, at)| **at).map(|(folder, _)| folder.clone());
        it.recent.remove(&first.expect("there are some"));
    }
}
/// This is a project's folder now, or the checkout that is shown for it: nothing in it was opened by itself.
pub fn is_project_now(cx: &mut Cx<'_>, folder: &Place) {
    cx.model.workspace.recent.remove_each(|recent, _| folder.way_to(recent).is_some());
}
pub fn recent(see: &See<'_>) -> Vec<RecentFolder> {
    let it = &see.model.workspace;
    let mut all: Vec<_> = it.recent.iter().collect();
    all.sort_by_key(|(_, at)| std::cmp::Reverse(**at));
    all.into_iter().map(|(folder, _)| RecentFolder { folder: see.file(folder), name: Line::cleaned(folder.name()), missing: it.is_there(folder) == Some(false) }).collect()
}
impl Handle for WorkspaceForget {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        cx.place(&self.path, None)?;
        Ok(Target::new(Reach::AllLocal, Is::Thing { started: false, taken_over: false }))
    }
    /// Its texts stay open. Only whoever sits here can still save them then.
    fn warns(&self, cx: &Cx<'_>) -> Option<Warning> {
        let folder = cx.model.workspace.real_name(&cx.place(&self.path, None).ok()?);
        cx.model.workspace.recent.get(&folder)?;
        unsaved_in(cx, &folder)
    }
    /// One that isn't there is forgotten already.
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let folder = cx.model.workspace.real_name(&cx.place(&self.path, None)?);
        cx.model.workspace.recent.remove(&folder);
        cx.model.workspace.trees.remove_each(|(_, base), _| *base == folder);
        Ok(Done {}.into())
    }
}

/// Why this folder can't be a project. (v1: `commands.odin:1616`)
pub fn no_project(cx: &Cx<'_>, is: &There) -> Result<(), Refusal> {
    let it = &cx.model.workspace;
    if it.own.iter().any(|((of, folder), ())| *of == Held::Chats && *folder == is.real) {
        return Err(Refusal::new(ErrorCode::WrongKind, "Chats run in that folder. They have their own place in the list."));
    }
    let is_account = it.own.iter().any(|((of, folder), ())| *of == Held::Account && folder.way_to(&is.real).is_some());
    if is_account || is.guarded {
        return Err(Refusal::new(ErrorCode::NoAccess, "That folder belongs to a harness: its sign-ins and conversations are in there."));
    }
    Ok(())
}
