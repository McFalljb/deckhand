//! The checkouts of a repository, as its own files have them. One look at a time, for whoever asks, and only when somebody does.
//!
//! What only git can say of one is told by whoever has it run (`super::git_says`). Until then no numbers are named, and nothing says
//! that it could be removed.

use std::time::Duration;

use deckhand_holder_wire::Moment;
use deckhand_protocol::{
    authority::{Is, Target},
    command::{
        desk::{Done, WorktreeList, WorktreeListReply, WorktreeRow},
        files::FileTreeSetRoot,
    },
    error::{ErrorCode, Refusal},
    number::Count,
    text::{FileArg, Line},
};

use super::{For, Shown, Worked, folders, git, reach, roots::viewer};
use crate::{
    engine::{Cx, Handle, Outcome, Step, on},
    limits::TREE_ROOTS_MAX,
    model::place::Place,
    views::See,
};

/// What was read of a repository.
#[derive(Debug, Clone, PartialEq)]
pub struct Known {
    pub checkouts: Vec<git::Checkout>,
    pub whole: bool,
    /// When the worker was sent.
    pub at: Moment,
    /// Something in it has changed since. It is still shown, and read again for the next one who asks.
    pub changed: bool,
}
/// A list isn't read again before that. (v1: `WT_GAP`)
const GAP: Duration = Duration::from_secs(2);
const LIST_WAIT: Duration = Duration::from_secs(60);

pub fn changed(cx: &mut Cx<'_>, place: &Place) {
    cx.model.workspace.repositories.change_each(|common, known| {
        known.changed |= common.way_to(place).is_some() || known.checkouts.iter().any(|it| it.folder.way_to(place).is_some());
    });
}
/// What git said of a checkout goes with it, and a tree shows its own folder again once the checkout that it showed isn't one any more.
pub fn drop_lost(cx: &mut Cx<'_>) {
    let super::Workspace { repositories, worked, .. } = &mut cx.model.workspace;
    let on_record: std::collections::BTreeSet<&Place> = repositories.iter().flat_map(|(_, known)| &known.checkouts).map(|it| &it.folder).collect();
    worked.remove_each(|folder, _| !on_record.contains(folder));
    let (it, home) = (&cx.model.workspace, cx.model.engine.home());
    let is_known = |base: &Place| it.looked(base).and_then(|it| it.repository.as_ref()).is_some_and(|common| it.repositories.get(common).is_some());
    let is_lost = |base: &Place, shown: &Shown| is_known(base) && !it.others_of(home, base).any(|it| it.folder == shown.folder);
    let lost: Vec<_> = it.trees.iter().filter(|((_, base), shown)| is_lost(base, shown)).map(|(key, _)| key.clone()).collect();
    lost.iter().for_each(|key| drop(cx.model.workspace.trees.remove(key)));
}

/// The project's or session's folder that a command without one is about.
fn usual_base(cx: &Cx<'_>) -> Option<Place> {
    let it = &cx.model.workspace;
    let own = cx.at().1.and_then(|session| it.open.get(&session));
    let chosen = || super::selected(cx.model, cx.caller).and_then(|id| it.projects.get(&id));
    own.map(|it| it.folder.clone()).or_else(|| chosen().map(|it| it.folder.clone()))
}
fn base_of(cx: &Cx<'_>, named: Option<&FileArg>) -> Result<Place, Refusal> {
    let usual = usual_base(cx);
    match named {
        Some(named) => cx.place(named, usual.as_ref()).map(|place| cx.model.workspace.real_name(&place)),
        None => usual.ok_or_else(|| Refusal::new(ErrorCode::BadArguments, "No project is chosen. Name a folder.")),
    }
}

impl Handle for WorktreeList {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        let base = base_of(cx, self.path.as_ref())?;
        reach(cx.model, cx.caller, &base, For::List).map(|it| Target::new(it.at, Is::Shared))
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<WorktreeListReply> {
        let base = base_of(cx, self.path.as_ref())?;
        let is_fresh = |known: &Known| !known.changed && cx.now().mono.since(known.at) < GAP;
        if repository_of(cx, &base).is_some_and(is_fresh) {
            return reply(cx, &base).map(Into::into);
        }
        folders::look_at(cx, &base)?;
        let known = repository_of(cx, &base).map(|known| known.at);
        cx.wait(on::word(LIST_WAIT), Lists { base, known })
    }
}
/// `folders::look_at` has ended for this folder. (If a link led there, `about` has asked anew for the place that it really is.)
#[derive(Debug, Clone, PartialEq)]
pub struct Lists {
    pub base: Place,
    /// How old the list was that there was.
    known: Option<Moment>,
}
impl Step for Lists {
    type Came = ();
    type Reply = WorktreeListReply;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<(), Refusal>) -> Outcome<WorktreeListReply> {
        came?;
        let base = cx.model.workspace.real_name(&self.base);
        reach(cx.model, cx.caller, &base, For::List)?;
        let is_old = repository_of(cx, &base).is_some_and(|known| Some(known.at) == self.known);
        let mut reply = reply(cx, &base)?;
        if is_old {
            reply.problem = Some(Line::cleaned("It couldn't be read again just now, so this can be out of date."));
        }
        Ok(reply.into())
    }
}
fn repository_of<'a>(cx: &'a Cx<'_>, base: &Place) -> Option<&'a Known> {
    let it = &cx.model.workspace;
    it.looked(base).and_then(|it| it.repository.as_ref()).and_then(|common| it.repositories.get(common))
}
fn reply(cx: &mut Cx<'_>, base: &Place) -> Result<WorktreeListReply, Refusal> {
    let Some(known) = repository_of(cx, base).cloned() else {
        let named = cx.see().named(base);
        return Err(match cx.model.workspace.is_there(base) {
            Some(_) => Refusal::new(ErrorCode::NotFound, format!("{named} is in no git repository.")),
            None => Refusal::new(ErrorCode::NotReadable, format!("Nobody could look at {named} just now.")),
        });
    };
    let is_elsewhere = cx.see().is_elsewhere();
    // (a browser can name one of those that a project may show, and gets no others)
    let others: Vec<Place> = cx.model.workspace.others_of(cx.model.engine.home(), base).filter(|it| !it.guarded).map(|it| it.folder.clone()).collect();
    let is_told = |it: &&git::Checkout| !is_elsewhere || it.folder == *base || others.contains(&it.folder);
    if is_elsewhere {
        others.iter().for_each(|folder| cx.show_folder(folder));
    }
    let see = cx.see();
    let root = super::tree_root(cx.model, cx.caller, base);
    Ok(WorktreeListReply {
        root: see.file(root),
        loading: false,
        worktrees: known.checkouts.iter().filter(is_told).map(|it| row(&see, it, cx.model.workspace.worked.get(&it.folder))).collect(),
        // (P4: only git tells them)
        branches: vec![],
        base: Some(see.file(base)),
        default_branch: None,
        problem: (!known.whole).then(|| Line::cleaned("This repository has more checkouts than are shown.")),
    })
}
fn row(see: &See<'_>, it: &git::Checkout, worked: Option<&Worked>) -> WorktreeRow {
    let worked = worked.cloned().unwrap_or_default();
    // (a branch is a line that is there: an empty one says that nobody knows it)
    let (branch, head, detached) = match &it.head {
        git::Head::Branch(branch) => (branch.clone(), None, false),
        git::Head::Detached(commit) => (Line::cleaned(""), Some(commit.clone()), true),
        git::Head::Unknown => (Line::cleaned(""), None, false),
    };
    WorktreeRow {
        path: see.file(&it.folder),
        branch,
        main: it.main,
        dirty: worked.dirty,
        locked: it.locked,
        missing: it.missing,
        merged: worked.merged,
        can_remove: false,
        head,
        detached: Some(detached),
        bare: None,
        forgettable: Some(it.missing && !it.main && !it.locked),
        upstream: worked.upstream,
        ahead: worked.ahead,
        behind: worked.behind,
        removing: None,
        not_removed: None,
    }
}

impl Handle for FileTreeSetRoot {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        let base = base_of(cx, self.base.as_ref())?;
        reach(cx.model, cx.caller, &base, For::List).map(|it| Target::new(it.at, Is::Thing { started: false, taken_over: false }))
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let base = base_of(cx, self.base.as_ref())?;
        let it = &cx.model.workspace;
        if it.project_at(&base).is_none() && !it.open.iter().any(|(_, it)| it.folder == base) {
            return Err(Refusal::new(ErrorCode::BadArguments, "`base` has to be a project's or a session's own folder."));
        }
        let path = self.path.map(|path| cx.place(&path, Some(&base))).transpose()?.map(|path| cx.model.workspace.real_name(&path));
        let Some(path) = path.filter(|path| *path != base) else {
            cx.model.workspace.trees.remove(&(viewer(cx.caller), base));
            return Ok(Done {}.into());
        };
        let work = folders::Looks { folders: vec![base.clone()] };
        cx.wait(on::work(work), Shows { base, path, began: cx.now().mono })
    }
}
/// The list of the repository is new. Only what is on it is shown, whoever asks.
#[derive(Debug, Clone, PartialEq)]
struct Shows {
    base: Place,
    path: Place,
    began: Moment,
}
impl Step for Shows {
    type Came = folders::Found;
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<folders::Found, Refusal>) -> Outcome<Done> {
        let came = came?;
        came.one()?;
        folders::note(cx, came, self.began);
        let is_elsewhere = cx.see().is_elsewhere();
        let mut others = cx.model.workspace.others_of(cx.model.engine.home(), &self.base);
        if !others.any(|it| it.folder == self.path && !(is_elsewhere && it.guarded)) {
            return Err(Refusal::new(ErrorCode::NotFound, "That is no other checkout of this project's repository. Only a project at the top of its repository shows them."));
        }
        drop(others);
        let trees = &mut cx.model.workspace.trees;
        let whose = viewer(cx.caller);
        let last = trees.iter().map(|(_, it)| it.at.get()).max().unwrap_or_default();
        trees.insert((whose.clone(), self.base), Shown { folder: self.path.clone(), at: Count::new(last + 1).unwrap_or(Count::MAX) });
        while trees.iter().filter(|((of, _), _)| *of == whose).count() > TREE_ROOTS_MAX {
            let first = trees.iter().filter(|((of, _), _)| *of == whose).min_by_key(|(_, it)| it.at.get()).map(|(key, _)| key.clone());
            trees.remove(&first.expect("there are some"));
        }
        folders::is_project_now(cx, &self.path);
        Ok(Done {}.into())
    }
}
