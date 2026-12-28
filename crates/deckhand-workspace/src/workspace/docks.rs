//! The dock itself is the write-ahead record. A name without a receipt is a possibility, never permission to remove it.

use super::copy::digest;
use super::{
    Workspace, changes, copy, git, place, project_at, recipes,
    worktrees::{self, BUDGET, UNDO},
};
use crate::{
    engine::{
        Cx, Handle, Outcome, Step, Unasked, Warning,
        io::{
            Effect, Outside, Pool, Work,
            files::{self, Files, Id, Inside, Item, Kind, Last, Listed, New, NewFolder},
            git::{AFTER, CloneAs, Git, Repository},
        },
        on,
    },
    launch::{self, UsersGit},
    model::{
        Model,
        place::{Place, Words},
    },
    views::See,
};
use DockMethod::*;
use deckhand_holder_wire::Moment;
use deckhand_protocol::{
    authority::Target,
    command::{
        desk::{DockProject, Done, NewProject, ProjectAdd, ProjectReply},
        files::{DockAddResource, DockCreate, DockMethod, DockRemoveResource, DockReply, DockResource, DockRow, DockedResource, RecipeRow},
    },
    error::{ErrorCode, Refusal},
    id::{DockId, RecipeId},
    json::Typed,
    policy::Reach,
    text::{Line, Wall},
};
use serde::{Deserialize, Serialize};
use std::time::Duration;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Dock {
    pub name: Line,
    pub recipe: Option<RecipeId>,
    created: Wall,
    pub folder: Place,
    root: Option<Id>,
    pub resources: Vec<DockResource>,
    made: Vec<Receipt>,
    phase: Phase,
    problem: Option<Line>,
}
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
enum Phase {
    /// A pre-existing folder without creation receipts. Never sweep or remove its contents.
    Unverified,
    Making,
    Adding,
    Removing(usize),
    Done,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Receipt {
    id: Id,
    tree: [u8; 32],
    /// The tip returned by a successful `worktree add -b`, never a branch that was already there.
    branch: Option<String>,
}
impl Dock {
    pub fn identity(&self) -> Option<Id> {
        self.root.filter(|_| self.phase == Phase::Done)
    }
    pub fn check(&self) {
        assert!(self.made.len() <= self.resources.len() && self.resources.len() <= 32);
        if self.phase == Phase::Unverified {
            assert!(self.root.is_none() && self.made.is_empty());
        }
        if self.phase == Phase::Done {
            assert!(self.root.is_some() && self.made.len() == self.resources.len());
        }
    }
    fn at(&self, i: usize) -> Place {
        self.folder.inside(self.resources[i].alias.as_str()).expect("checked alias")
    }
    fn targets(&self) -> std::ops::Range<usize> {
        match self.phase {
            Phase::Removing(i) => i..i + 1,
            Phase::Adding => self.resources.len() - 1..self.resources.len(),
            Phase::Making => 0..self.resources.len(),
            Phase::Done | Phase::Unverified => 0..0,
        }
    }
}
pub fn ready<'a>(model: &'a Model, id: &DockId) -> Result<&'a Dock, Refusal> {
    model[Workspace].docks.get(id).filter(|row| row.phase == Phase::Done).ok_or_else(place::missing)
}
pub fn is_root(model: &Model, id: &DockId, at: &Place, is: Option<Id>) -> bool {
    ready(model, id).is_ok_and(|row| row.folder == *at && row.root == is)
}
fn live(method: DockMethod) -> Option<&'static str> {
    match method {
        Symlink => Some("Live: writes here change the original."),
        Worktree => Some("Live: branches, commits and stashes are shared with the original repository."),
        Copy | Clone => None,
    }
}
pub fn row(see: &See<'_>, id: &DockId, it: &Dock) -> DockRow {
    let resources = it
        .resources
        .iter()
        .enumerate()
        .map(|(i, spec)| {
            let warning = live(spec.method).map(Line::cleaned);
            DockedResource { resource: recipes::resource(see, spec), live: warning.is_some(), warning, at: see.host(&it.at(i)) }
        })
        .collect();
    let unfinished =
        (it.phase != Phase::Done).then(|| it.problem.clone().filter(|_| !see.is_elsewhere()).unwrap_or_else(|| Line::cleaned("Unfinished. Check these resources before retrying removal.")));
    DockRow {
        dock: id.clone(),
        name: it.name.clone(),
        created: it.created,
        resources,
        unfinished,
        opened: None,
        project: project_at(see.model, &it.folder),
        recipe: it.recipe.clone(),
        folder: see.host(&it.folder),
    }
}
fn reply(id: DockId) -> DockReply {
    DockReply { dock: id, folder: None, project: None, session: None, tools: None, missing: None, tools_problem: None }
}
fn occupied() -> Refusal {
    Refusal::new(ErrorCode::Busy, "This dock or checkout is in use.")
}

#[derive(Debug, Clone, PartialEq)]
struct Begin {
    deadline: Moment,
    id: DockId,
    dock: Dock,
    recipe: Option<RecipeRow>,
    open: bool,
}
/// `sessions` starts here with `Handle::PREFLIGHT`. The done commit comes before opening a project or applying a recipe's tools.
pub fn make_dock(cx: &mut Cx<'_>, create: DockCreate) -> Outcome<DockReply> {
    let it = &cx.model[Workspace];
    let recipe = create.recipe.as_ref().map(|id| it.recipes.get(id).cloned().ok_or_else(place::missing)).transpose()?;
    let name = recipes::name(create.name.as_ref().or_else(|| recipe.as_ref().map(|r| &r.name)).ok_or_else(|| recipes::bad("Name the dock."))?)?;
    let mut resources = create.resources.filter(|v| !v.is_empty()).or_else(|| recipe.as_ref().map(|r| r.resources.clone())).unwrap_or_default();
    recipes::validate(&mut resources)?;
    if it.docks.len() >= 256 {
        return Err(recipes::bad("There are already 256 docks."));
    }
    let id = (1..=257).filter_map(|n| DockId::named(&recipes::slug(&name, "dock", n)).ok()).find(|id| it.docks.find(id).is_none()).ok_or_else(place::taken)?;
    let folder = cx.model.engine.data().inside(&format!("docks/{}", id.local)).ok_or_else(place::missing)?;
    let dock = Dock { name, recipe: create.recipe, created: cx.now().wall, folder, root: None, resources, made: vec![], phase: Phase::Making, problem: None };
    begin(cx, Begin { deadline: cx.now().mono.after(BUDGET), id, dock, recipe, open: create.open == Some(true) })
}
impl Handle<Workspace> for DockAddResource {
    const PREFLIGHT: bool = true;
    fn about(&self, _: &Cx<'_>) -> Result<Target, Refusal> {
        Ok(place::target(Reach::AllLocal))
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<DockReply> {
        let mut dock = ready(cx.model, &self.dock)?.clone();
        dock.resources.push(self.resource);
        recipes::validate(&mut dock.resources)?;
        dock.phase = Phase::Adding;
        begin(cx, Begin { deadline: cx.now().mono.after(BUDGET), id: self.dock, dock, recipe: None, open: false })
    }
}
fn begin(cx: &mut Cx<'_>, start: Begin) -> Outcome<DockReply> {
    let dock = &start.dock;
    let job = Resolve { git: launch::git(cx).ok(), data: cx.model.engine.data().clone(), folder: dock.folder.clone(), root: dock.root, specs: dock.resources[dock.made.len()..].to_vec() };
    cx.wait(on::work(job), start)
}
#[derive(Debug, Clone, PartialEq)]
struct Resolve {
    git: Option<UsersGit>,
    data: Place,
    folder: Place,
    root: Option<Id>,
    specs: Vec<DockResource>,
}
#[derive(Debug, Clone, PartialEq, Serialize)]
struct Source {
    item: Item,
    tree: Option<[u8; 32]>,
    repo: Option<Tip>,
}
#[derive(Debug, Clone, PartialEq, Serialize)]
struct Tip {
    common: Id,
    head: Option<String>,
    branch: Option<String>,
}
fn tip(files: &mut dyn Files, git: &dyn Git, repo: &Repository, spec: &DockResource) -> Result<Tip, Refusal> {
    let common = Place::new(repo.common_dir().to_str().ok_or_else(place::missing)?).map_err(|_| place::missing())?;
    let common = item(files, &common, Last::Itself)?.is.id;
    let head = worktrees::revision(git, repo, "HEAD")?;
    let branch = if let Some(name) = &spec.branch { worktrees::revision(git, repo, &format!("refs/heads/{name}"))? } else { None };
    Ok(Tip { common, head, branch })
}
fn item(files: &mut dyn Files, at: &Place, last: Last) -> Result<Item, Refusal> {
    let found = files.at(at, last)?;
    Ok(Item { at: found.real, is: found.is.ok_or_else(place::missing)? })
}
impl Work for Resolve {
    type Made = (place::Spot, Vec<Source>);
    const POOL: Pool = Pool::Files;
    const EFFECT: Effect = Effect::Looks;
    const AT_MOST: Duration = BUDGET;
    fn work(self, outside: &mut dyn Outside) -> Result<Self::Made, Refusal> {
        let git = self.git.map(|env| outside.git(&env, BUDGET - UNDO));
        let files = outside.files();
        let found = files.at(&self.folder, Last::Itself)?;
        if found.real != self.folder || found.is.as_ref().map(|it| it.id) != self.root {
            return Err(place::taken());
        }
        let target = place::Spot::above(files, self.folder, found.is)?;
        let sources = self
            .specs
            .into_iter()
            .map(|spec| {
                let at = Place::new(spec.source.as_str()).map_err(|_| place::missing())?;
                let mut source = item(files, &at, Last::Followed)?;
                if source.at.path().iter().any(|part| part.eq_ignore_ascii_case(".git")) || source.is.sign_in != files::SignIn::No {
                    return Err(place::secret());
                }
                let repo = if matches!(spec.method, Worktree | Clone) {
                    let (top, _) = git::belongs(files, &source.at)?.ok_or_else(|| recipes::bad("A worktree or clone needs a repository."))?;
                    source = item(files, &top, Last::Itself)?;
                    let git = git.as_deref().ok_or_else(|| recipes::bad("Git isn't ready."))?;
                    let repo = worktrees::repository(files, git, &top)?;
                    Some(tip(files, git, &repo, &spec)?)
                } else {
                    None
                };
                let at = &source.at;
                if self.data.way_to(at).is_some() || at.way_to(&self.data).is_some() || at.path().iter().any(|part| part.eq_ignore_ascii_case(".git")) || source.is.sign_in != files::SignIn::No {
                    return Err(place::secret());
                }
                if source.is.kind != Kind::Folder && !(spec.method == Symlink && source.is.kind == Kind::File) {
                    return Err(recipes::bad("This resource needs a folder."));
                }
                let tree = if spec.method == Copy { Some(digest(&copy::list(files, source.clone(), true, true)?.0)) } else { None };
                Ok(Source { item: source, tree, repo })
            })
            .collect::<Result<_, Refusal>>()?;
        Ok((target, sources))
    }
}
impl Step for Begin {
    type Came = <Resolve as Work>::Made;
    type Reply = DockReply;
    fn go_on(mut self, cx: &mut Cx<'_>, came: Result<Self::Came, Refusal>) -> Outcome<DockReply> {
        let (target, sources) = came?;
        let dock = &mut self.dock;
        let it = &cx.model[Workspace];
        if let Some(recipe) = &self.recipe
            && it.recipes.get(&recipe.recipe) != Some(recipe)
        {
            return Err(place::stale());
        }
        if dock.phase == Phase::Adding {
            if pending(cx, |id| *id == self.id) {
                return Err(occupied());
            }
            let mut was = dock.clone();
            was.resources.pop();
            was.phase = Phase::Done;
            if it.docks.get(&self.id) != Some(&was) {
                return Err(place::stale());
            }
        } else if it.docks.find(&self.id).is_some() {
            return Err(place::taken());
        }
        let mut warnings = vec![];
        for (spec, source) in dock.resources[dock.made.len()..].iter_mut().zip(&sources) {
            spec.source = source.item.at.told().into();
            if let Some(why) = live(spec.method) {
                warnings.push(format!("{} ({}): {why}", spec.alias, spec.source))
            }
            if matches!(spec.method, Worktree | Clone) && changes::is_acting(cx, &source.item.at) {
                return Err(occupied());
            }
        }
        if !warnings.is_empty() || cx.needs_confirmation() {
            let what = (&self.id, &target, &dock.name, &dock.resources, &sources, &self.recipe);
            let words = if warnings.is_empty() { format!("Use these resources in {}?", dock.name) } else { format!("{}: {}", dock.name, warnings.join(" ")) };
            if let Some(ask) = cx.confirm(Warning::new(&what, words))? {
                return Ok(ask);
            }
        }
        let step = Building { id: self.id.clone(), target, sources, deadline: self.deadline, recipe: self.recipe };
        cx.model[Workspace].docks.insert(self.id.clone(), self.dock);
        step.next(cx)?;
        cx.wait(on::end_of(&self.id, BUDGET.saturating_add(AFTER)), Answer { open: self.open })
    }
}

#[derive(Debug, Clone, PartialEq)]
struct Building {
    target: place::Spot,
    id: DockId,
    sources: Vec<Source>,
    deadline: Moment,
    recipe: Option<RecipeRow>,
}
// The request waits for the dock, not the worker. Cancellation prevents a queued mount from starting,
// but a worker that already acted still delivers its receipt and can start a rollback of its own.
impl Unasked for Building {
    fn is_for(&self) -> Option<on::EndOf> {
        Some(on::EndOf::of::<DockReply>(&self.id))
    }
}
impl Building {
    fn next(self, cx: &mut Cx<'_>) -> Result<(), Refusal> {
        let dock = cx.model[Workspace].docks.get(&self.id).expect("registered");
        let within = self.deadline.since(cx.now().mono);
        if within <= UNDO {
            return Err(Refusal::new(ErrorCode::Timeout, "The two minutes for making the dock are up."));
        }
        let job = if let Some(root) = dock.root {
            let i = dock.made.len();
            let spec = dock.resources[i].clone();
            let source = self.sources[self.sources.len() - (dock.resources.len() - i)].clone();
            Mount { at: dock.at(i), target: None, resource: Some((root, spec, source)), git: launch::git(cx).ok(), within: within - UNDO }
        } else {
            Mount { at: dock.folder.clone(), target: Some(self.target.clone()), resource: None, git: None, within: within - UNDO }
        };
        cx.begin(on::work(job), self)
    }
}
#[derive(Debug, Clone, PartialEq)]
struct Mount {
    target: Option<place::Spot>,
    at: Place,
    resource: Option<(Id, DockResource, Source)>,
    git: Option<UsersGit>,
    within: Duration,
}
fn manifest(files: &mut dyn Files, at: &Place, id: Id) -> Result<Listed, Refusal> {
    let root = item(files, at, Last::Itself)?;
    if root.at != *at || root.is.id != id {
        return Err(place::stale());
    }
    if root.is.kind != Kind::Folder {
        return Ok(Listed::only(root));
    }
    let list = files.list(at, &files::Reach { entries: 100_000, depth: files::DEPTH_MAX, enters: &|_| true })?;
    if list.item != root || list.inside != Inside::All || list.entries.iter().any(|it| it.inside.is_some_and(|inside| inside != Inside::All)) {
        return Err(place::stale());
    }
    Ok(list)
}
impl Work for Mount {
    type Made = (Receipt, bool);
    const POOL: Pool = Pool::Git;
    const EFFECT: Effect = Effect::Acts;
    const AT_MOST: Duration = BUDGET.saturating_add(AFTER);
    fn work(self, outside: &mut dyn Outside) -> Result<Self::Made, Refusal> {
        let at = &self.at;
        let failed = |not| files::not_made(at.name(), &not);
        let Some((root, spec, source)) = self.resource else {
            let files = outside.files();
            let target = self.target.expect("a new dock");
            target.verify(files)?;
            target.parents(files)?;
            let made = files.make(at, &New::Folder(NewFolder { mode: 0o700, files: vec![] })).map_err(failed)?;
            return Ok((Receipt { id: made.is.id, tree: [0; 32], branch: None }, true));
        };
        worktrees::verify(outside.files(), &at.folder().ok_or_else(place::missing)?, root)?;
        if item(outside.files(), &source.item.at, Last::Itself)? != source.item {
            return Err(place::stale());
        }
        let (id, branch, whole) = match spec.method {
            Symlink => {
                let link = New::Link(Words::new(source.item.at.told().as_str()));
                (outside.files().make(at, &link).map_err(failed)?.is.id, None, true)
            }
            Copy => {
                let list = copy::list(outside.files(), source.item, true, true)?.0;
                if Some(digest(&list)) != source.tree {
                    return Err(place::stale());
                }
                let done = outside.files().copy(&list, at).map_err(failed)?;
                (done.is.is.id, None, done.missing.is_empty() && done.stopped.is_none())
            }
            Clone | Worktree => {
                let git = &*outside.git(&self.git.ok_or_else(|| recipes::bad("Git isn't ready."))?, self.within);
                let repo = worktrees::repository(outside.files(), git, &source.item.at)?;
                if Some(tip(outside.files(), git, &repo, &spec)?) != source.repo {
                    return Err(place::stale());
                }
                if spec.method == Clone {
                    let clone = git.clone_to(&repo, at, &CloneAs { branch: spec.branch.map(Line::into_string), at: None, borrows: false })?;
                    (clone.is.ok_or_else(place::stale)?, None, clone.is_done())
                } else {
                    let (id, branch) = worktrees::add(outside.files(), git, &repo, at, spec.branch.as_ref().map(Line::as_str))?;
                    (id, branch, true)
                }
            }
        };
        let tree = digest(&manifest(outside.files(), at, id)?);
        Ok((Receipt { id, tree, branch }, whole))
    }
}
impl Step for Building {
    type Came = <Mount as Work>::Made;
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Self::Came, Refusal>) -> Outcome<Done> {
        let (receipt, whole) = match came {
            Ok(done) => done,
            Err(why) => return undo(cx, self.id, why),
        };
        let wanted = cx.is_awaited::<DockReply>(&self.id);
        let dock = cx.model[Workspace].docks.change(&self.id).expect("registered");
        if dock.root.is_none() {
            dock.root = Some(receipt.id)
        } else {
            dock.made.push(receipt)
        }
        if !wanted {
            return undo(cx, self.id, Refusal::new(ErrorCode::Cancelled, "Dock creation was cancelled."));
        }
        if !whole {
            return undo(cx, self.id, Refusal::new(ErrorCode::Interrupted, "A resource was only partly made."));
        }
        if dock.made.len() != dock.resources.len() {
            let id = self.id.clone();
            return match self.next(cx) {
                Ok(()) => Ok(Done {}.into()),
                Err(why) => undo(cx, id, why),
            };
        }
        dock.phase = Phase::Done;
        dock.check();
        let mut done = reply(self.id.clone());
        done.folder = Some(dock.folder.told());
        if let Some(tools) = self.recipe.and_then(|it| it.tools).filter(|tools| !tools.is_empty()) {
            done.missing = Some(tools.into_iter().map(|it| it.tool).collect());
            done.tools_problem = Some(Line::cleaned("The dock is ready. Its tools still need to be applied."));
        }
        cx.end_of(&self.id, &Ok(done));
        Ok(Done {}.into())
    }
}
#[derive(Debug, Clone, PartialEq)]
struct Opened(DockReply);
impl Step for Opened {
    type Came = Typed;
    type Reply = DockReply;
    fn go_on(mut self, cx: &mut Cx<'_>, came: Result<Typed, Refusal>) -> Outcome<DockReply> {
        self.0.project = came.ok().and_then(|it| it.read::<ProjectReply>().ok()).map(|it| it.project);
        if let Some(project) = self.0.project {
            if let Some(folder) = self.0.folder.as_ref().and_then(|it| Place::new(it.as_str()).ok()) {
                self.0.session = super::above(cx.model).find_map(|it| it.open_dock_session(cx, project, &folder));
            }
        } else {
            self.0.tools_problem = Some(Line::cleaned("The dock is ready, but the project could not be opened."))
        }
        Ok(self.0.into())
    }
}

// Removal and rollback both consume the same receipts, newest first. Even a second crash leaves the same names to check.
impl Handle<Workspace> for DockRemoveResource {
    const PREFLIGHT: bool = true;
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        if let Some(row) = cx.model[Workspace].docks.get(&self.dock) {
            for (i, spec) in row.resources.iter().enumerate() {
                if spec.alias.as_str().eq_ignore_ascii_case(self.alias.as_str()) || row.targets().contains(&i) {
                    worktrees::unused(cx, &row.at(i))?;
                }
            }
        }
        Ok(place::target(Reach::AllLocal))
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<DockReply> {
        let id = self.dock;
        if pending(cx, |other| *other == id) {
            return Err(occupied());
        }
        let mut dock = cx.model[Workspace].docks.get(&id).ok_or_else(place::missing)?.clone();
        let i = dock.resources.iter().position(|it| it.alias.as_str().eq_ignore_ascii_case(self.alias.as_str())).ok_or_else(place::missing)?;
        if dock.phase == Phase::Done {
            dock.phase = Phase::Removing(i)
        } else if !dock.targets().contains(&i) {
            return Err(occupied());
        }
        if !matches!(dock.phase, Phase::Removing(_)) || dock.resources[i].method != Symlink || cx.needs_confirmation() {
            let words = match dock.phase {
                Phase::Removing(_) => format!("Remove {} from {}? This deletes the mounted resource, including local changes to copies or clones.", self.alias, dock.name),
                _ => format!("Retry rollback of {}? Only unchanged resources made by Deckhand go.", dock.name),
            };
            let warning = Warning::new(&(&id, &dock), words);
            if let Some(ask) = cx.confirm(warning)? {
                return Ok(ask);
            }
        }
        cx.model[Workspace].docks.insert(id.clone(), dock);
        sweep(cx, &id, None)?;
        cx.wait(on::end_of(&id, BUDGET.saturating_add(AFTER)), Answer { open: false })
    }
}
fn undo(cx: &mut Cx<'_>, id: DockId, why: Refusal) -> Outcome<Done> {
    // Even if no worker is available, commit the last receipt for a later retry.
    if let Err(why) = sweep(cx, &id, Some(why)) {
        cx.end_of::<DockReply>(&id, &Err(why));
    }
    Ok(Done {}.into())
}
fn sweep(cx: &mut Cx<'_>, id: &DockId, failure: Option<Refusal>) -> Result<(), Refusal> {
    let dock = cx.model[Workspace].docks.get(id).expect("registered").clone();
    let job = Sweep { dock, git: launch::git(cx).ok() };
    cx.begin(on::work(job), Removed { id: id.clone(), failure })
}
#[derive(Debug, Clone, PartialEq)]
struct Sweep {
    dock: Dock,
    git: Option<UsersGit>,
}
impl Sweep {
    fn take(&self, outside: &mut dyn Outside, i: usize) -> Result<(), Refusal> {
        let dock = &self.dock;
        let at = dock.at(i);
        let spec = &dock.resources[i];
        let found = outside.files().at(&at, Last::Itself)?;
        if found.real != at {
            return Err(place::stale());
        }
        if found.is.is_none() {
            // A failed `branch -d` must not disappear from the account on a retry just because the checkout is gone.
            if !matches!(dock.phase, Phase::Removing(_))
                && spec.method == Worktree
                && let Some(branch) = &spec.branch
                && dock.made.get(i).is_some_and(|it| it.branch.is_some())
            {
                let git = &*outside.git(self.git.as_ref().ok_or_else(place::missing)?, UNDO);
                let at = Place::new(spec.source.as_str()).map_err(|_| place::missing())?;
                let repo = worktrees::repository(outside.files(), git, &at)?;
                if worktrees::revision(git, &repo, &format!("refs/heads/{branch}"))?.is_some() {
                    return Err(Refusal::new(ErrorCode::Interrupted, format!("The checkout is gone. Check branch {branch} before retrying.")));
                }
            }
            return Ok(());
        }
        let made = dock.made.get(i).ok_or_else(place::stale)?;
        let list = manifest(outside.files(), &at, made.id)?;
        let undo = !matches!(dock.phase, Phase::Removing(_));
        if undo && digest(&list) != made.tree {
            return Err(place::stale());
        }
        if spec.method == Worktree {
            let branch = spec.branch.as_ref().zip(made.branch.as_ref()).filter(|_| undo).map(|(name, tip)| (name.as_str(), tip.as_str(), spec.source.as_str()));
            let git = &*outside.git(self.git.as_ref().ok_or_else(place::missing)?, if undo { UNDO } else { BUDGET });
            worktrees::remove(outside.files(), git, &at, made.id, false, branch, None)
        } else {
            outside.files().remove(&list).map_err(|not| files::not_made(at.name(), &not))
        }
    }
}
impl Work for Sweep {
    type Made = Vec<String>;
    const POOL: Pool = Pool::Git;
    const EFFECT: Effect = Effect::Acts;
    const AT_MOST: Duration = BUDGET.saturating_add(AFTER);
    fn work(self, outside: &mut dyn Outside) -> Result<Self::Made, Refusal> {
        let dock = &self.dock;
        let mut left = vec![];
        let root = outside.files().at(&dock.folder, Last::Itself)?;
        if root.real != dock.folder {
            return Err(place::stale());
        }
        let Some(is) = root.is else { return Ok(left) };
        if Some(is.id) != dock.root {
            return Err(place::stale());
        }
        for i in dock.targets().rev() {
            if let Err(why) = self.take(outside, i) {
                left.push(format!("{}: {}", dock.resources[i].alias, why.message()))
            }
        }
        if left.is_empty() && dock.phase == Phase::Making {
            let list = Listed::only(Item { at: dock.folder.clone(), is });
            if let Err(not) = outside.files().remove(&list) {
                left.push(files::not_made(dock.folder.name(), &not).message().into())
            }
        }
        Ok(left)
    }
}
#[derive(Debug, Clone, PartialEq)]
struct Removed {
    id: DockId,
    failure: Option<Refusal>,
}
impl Unasked for Removed {
    fn still(&self, cx: &Cx<'_>) -> bool {
        !cx.is_at_work::<Building>(|step| step.id == self.id) && cx.model[Workspace].docks.get(&self.id).is_some_and(|dock| dock.targets().all(|i| worktrees::unused(cx, &dock.at(i)).is_ok()))
    }
    fn is_for(&self) -> Option<on::EndOf> {
        // Rollback belongs to the dock. A user's removal still belongs to the original request.
        self.failure.is_none().then(|| on::EndOf::of::<DockReply>(&self.id))
    }
}
impl Step for Removed {
    type Came = Vec<String>;
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Self::Came, Refusal>) -> Outcome<Done> {
        let left = came.unwrap_or_else(|why| vec![why.message().to_owned()]);
        let dock = cx.model[Workspace].docks.change(&self.id).expect("registered");
        let result = if left.is_empty() {
            match dock.phase {
                Phase::Making => {
                    cx.model[Workspace].docks.remove(&self.id);
                }
                Phase::Adding | Phase::Removing(_) => {
                    let i = dock.targets().start;
                    dock.resources.remove(i);
                    if i < dock.made.len() {
                        dock.made.remove(i);
                    }
                    dock.phase = Phase::Done;
                    dock.problem = None;
                    dock.check();
                }
                Phase::Done | Phase::Unverified => unreachable!(),
            }
            self.failure.map_or_else(|| Ok(reply(self.id.clone())), Err)
        } else if matches!(dock.phase, Phase::Removing(_)) {
            dock.phase = Phase::Done;
            dock.problem = None;
            dock.check();
            Err(Refusal::new(ErrorCode::Interrupted, left.join("; ")))
        } else {
            let words = format!("{} remains unfinished: {}. Check it and retry removal.", dock.name, left.join("; "));
            dock.problem = Some(Line::cleaned(&words));
            Err(Refusal::new(ErrorCode::Interrupted, words))
        };
        cx.end_of(&self.id, &result);
        Ok(Done {}.into())
    }
}
#[derive(Debug, Clone, PartialEq)]
struct Answer {
    open: bool,
}
impl Step for Answer {
    type Came = DockReply;
    type Reply = DockReply;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<DockReply, Refusal>) -> Outcome<DockReply> {
        let mut done = came?;
        if self.open {
            let what = NewProject::Dock(DockProject { dock: done.dock.clone() });
            match cx.wait(on::command(ProjectAdd { what }.into()), Opened(done.clone())) {
                Ok(wait) => return Ok(wait),
                Err(_) => done.tools_problem = Some(Line::cleaned("The dock is ready. Open its project separately.")),
            }
        }
        Ok(done.into())
    }
}
pub fn busy(cx: &Cx<'_>, at: &Place) -> bool {
    pending(cx, |id| {
        cx.model[Workspace].docks.get(id).is_some_and(|row| {
            // A timed-out removal may still be running after its refusal restored the dock.
            let mut targets = if row.phase == Phase::Done { 0..row.resources.len() } else { row.targets() };
            targets.any(|i| row.at(i) == *at || row.resources[i].source.as_str() == at.told().as_str())
        })
    })
}
fn pending(cx: &Cx<'_>, acts: impl Fn(&DockId) -> bool) -> bool {
    let building = |step: &Building| acts(&step.id);
    let removing = |step: &Removed| acts(&step.id);
    cx.waiting().any(building) || cx.is_at_work(building) || cx.waiting().any(removing) || cx.is_at_work(removing)
}

pub fn brings_dock(cx: &mut Cx<'_>, id: DockId, name: Line, folder: Place, created: Wall, recipe: Option<RecipeId>, mut resources: Vec<DockResource>) -> Result<(), Refusal> {
    let name = recipes::name(&name)?;
    recipes::validate(&mut resources)?;
    let table = &mut cx.model[Workspace].docks;
    if table.len() >= 256 || table.find(&id).is_some() || table.iter().any(|(_, d)| d.folder == folder) {
        return Err(place::taken());
    }
    let row = Dock {
        name,
        folder,
        created,
        recipe,
        resources,
        root: None,
        made: vec![],
        phase: Phase::Unverified,
        problem: Some(Line::cleaned("Read only: the original creation receipts aren't available.")),
    };
    row.check();
    table.insert(id, row);
    Ok(())
}
pub fn stored_docks(model: &Model) -> (Vec<(DockId, Dock)>, Vec<RecipeRow>) {
    let ws = &model[Workspace];
    (ws.docks.iter().map(|(k, v)| (k.clone(), v.clone())).collect(), ws.recipes.iter().map(|(_, r)| r.clone()).collect())
}
