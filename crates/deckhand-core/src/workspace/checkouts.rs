//! The checkouts of a repository, as its own files have them: which folders those are, and who gets at them. What is shown of each, git
//! says itself (`super::git_says`); until then it is left out.
//!
//! **Each repository is looked at once at a time,** whoever asks and for whichever of its folders, and only when somebody does. Between two
//! looks are two seconds: what is wanted sooner is put off, and never lost. Whoever asks gets what a look saw that began after they
//! asked, or one that was under way if nothing changed since it began.

use std::{collections::BTreeSet, time::Duration};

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

use super::{
    For, Shown, folders,
    git::{Checkout, Lacks, Repository},
    reach,
    roots::viewer,
};
use crate::{
    engine::{Cx, Handle, Outcome, Step, UnitNo, io::files::Id, on},
    limits::TREE_ROOTS_MAX,
    model::place::Place,
    views::See,
};

/// What is known of a repository, and how far somebody is with looking at it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Known {
    /// Its very folder. `None`: nobody has read it yet, or it is gone.
    pub is: Option<Id>,
    pub checkouts: Vec<Checkout>,
    pub lacks: Option<Lacks>,
    /// When the last look began that is over, whatever it saw.
    over: Option<UnitNo>,
    /// When the one began that is under way.
    looks: Option<UnitNo>,
    /// When a worker was last sent, or found no room.
    sent: Option<Moment>,
    /// When somebody last said that something in it changed.
    changed: Option<UnitNo>,
    /// Somebody waits for a look that hasn't begun.
    wanted: bool,
}
/// Between two looks at one repository. (v1: `WT_GAP`)
const GAP: Duration = Duration::from_secs(2);
const LIST_WAIT: Duration = Duration::from_secs(60);

impl Known {
    /// One that nobody has read yet.
    pub fn wanted() -> Self {
        Self { wanted: true, ..Self::default() }
    }
    pub fn sees(&mut self, saw: &Result<Option<Repository>, Refusal>, began: UnitNo) {
        (self.over, self.looks) = (Some(began), None);
        match saw {
            Ok(Some(now)) => {
                let before = std::mem::take(&mut self.checkouts);
                // (another repository can have been put in its place)
                let before = if self.is == Some(now.is) { before } else { vec![] };
                (self.is, self.lacks, self.checkouts) = (Some(now.is), now.lacks(), now.clone().after(before).checkouts);
            }
            Ok(None) => (self.is, self.lacks, self.checkouts) = (None, None, vec![]),
            Err(_) => {
                self.lacks = Some(Lacks::Unread);
                self.checkouts.iter_mut().for_each(|it| it.sure = false);
            }
        }
    }
    /// Nobody said that something changed after this look began.
    fn is_as_seen_by(&self, began: UnitNo) -> bool {
        self.changed.is_none_or(|changed| changed < began)
    }
    /// When the look may begin that somebody wants.
    fn next(&self) -> Option<Moment> {
        (self.wanted && self.looks.is_none()).then(|| self.sent.map_or(Moment::default(), |sent| sent.after(GAP)))
    }
}

pub fn changed(cx: &mut Cx<'_>, place: &Place) {
    let now = cx.unit();
    cx.model.workspace.repositories.change_each(|common, known| {
        if common.way_to(place).is_some() || known.checkouts.iter().any(|it| it.folder.way_to(place).is_some()) {
            known.changed = Some(now);
        }
    });
}
/// A tree shows its own folder again once the checkout that it showed surely isn't one any more.
pub fn drop_lost(cx: &mut Cx<'_>) {
    let (it, homes) = (&cx.model.workspace, cx.model.engine.homes());
    let is_lost = |base: &Place, shown: &Shown| {
        let Some(looked) = it.looked(base).filter(|it| it.sure && it.is.is_some()) else { return false };
        let Some((_, common)) = &looked.git.of else { return true };
        let known = it.repositories.get(common).filter(|known| known.over.is_some() && known.lacks.is_none());
        known.is_some() && !it.on_record(homes, base).any(|it| it.folder == shown.folder)
    };
    let lost: Vec<_> = it.trees.iter().filter(|((_, base), shown)| is_lost(base, shown)).map(|(key, _)| key.clone()).collect();
    lost.iter().for_each(|key| drop(cx.model.workspace.trees.remove(key)));
}

// ---- looking

pub fn next(it: &super::Workspace) -> Option<Moment> {
    it.repositories.iter().filter_map(|(_, known)| known.next()).min()
}
/// Begins to look at each repository that somebody wants, if its time has come. Its folders are looked at, too: whether they still belong
/// to it.
pub fn begin(cx: &mut Cx<'_>) {
    let now = cx.now().mono;
    let it = &cx.model.workspace;
    let repositories: BTreeSet<Place> = it.repositories.iter().filter(|(_, known)| known.next().is_some_and(|at| at <= now)).map(|(common, _)| common.clone()).collect();
    if repositories.is_empty() {
        return;
    }
    let is_in = |it: &super::Looked| it.git.of.as_ref().is_some_and(|(_, common)| repositories.contains(common));
    let folders = it.looked.iter().filter(|(_, it)| is_in(it)).map(|(folder, _)| folder.clone()).collect();
    let looks = folders::Looks::at(cx, folders, repositories.clone());
    let began = folders::begin(cx, looks).is_ok().then(|| cx.unit());
    for common in &repositories {
        let known = cx.model.workspace.repositories.change(common).expect("just seen");
        // (without room it is wanted still, and the time until the next try is the same)
        (known.looks, known.sent, known.wanted) = (began, Some(now), began.is_none());
    }
}
/// All are looked at again, as the folders were.
pub fn want_all(cx: &mut Cx<'_>) {
    cx.model.workspace.repositories.change_each(|_, known| known.wanted = true);
    begin(cx);
}
/// Somebody wants to know what this repository has now. Which look says it: one that began then, or later.
fn want(cx: &mut Cx<'_>, common: &Place) -> UnitNo {
    let now = cx.unit();
    let Some(known) = cx.model.workspace.repositories.change(common) else { return now };
    if let Some(began) = known.looks.filter(|began| known.is_as_seen_by(*began)) {
        return began;
    }
    known.wanted = true;
    begin(cx);
    now
}
fn repository_of<'a>(cx: &'a Cx<'_>, base: &Place) -> Option<(&'a Place, &'a Known)> {
    let (_, common) = cx.model.workspace.looked(base)?.git.of.as_ref()?;
    Some((common, cx.model.workspace.repositories.get(common)?))
}
/// What is known of the repository of this folder is only moments old.
fn is_new(cx: &Cx<'_>, base: &Place) -> bool {
    let is_sure = cx.model.workspace.looked(base).is_some_and(|it| it.sure);
    let is_over = |known: &Known| known.looks.is_none() && known.lacks != Some(Lacks::Unread) && known.over.is_some_and(|over| known.is_as_seen_by(over));
    let is_new = |known: &Known| is_over(known) && known.sent.is_some_and(|sent| cx.now().mono.since(sent) < GAP);
    is_sure && repository_of(cx, base).is_some_and(|(_, known)| is_new(known))
}

/// Whoever waits to hear what the repository of a folder has now.
#[derive(Debug, Clone, PartialEq)]
struct Wants {
    base: Place,
    /// Which repository that is, and from which look on it counts. `None`: the folder itself is looked at first.
    of: Option<(Place, UnitNo)>,
    until: Moment,
}
impl Wants {
    fn new(cx: &mut Cx<'_>, base: Place) -> Result<Self, Refusal> {
        let mut it = Self { base, of: None, until: cx.now().mono.after(LIST_WAIT) };
        if !it.finds(cx) {
            folders::look_at(cx, &it.base)?;
        }
        Ok(it)
    }
    /// Whether the folder is in a repository, as far as is known by now. Then it is that one that they wait for.
    fn finds(&mut self, cx: &mut Cx<'_>) -> bool {
        let common = repository_of(cx, &self.base).map(|(common, _)| common.clone());
        self.of = common.map(|common| {
            let from = want(cx, &common);
            (common, from)
        });
        self.of.is_some()
    }
    /// Some look is over. Whether it was the one that they wait for: if not, they go on waiting.
    fn has_come(&mut self, cx: &mut Cx<'_>) -> bool {
        let Some((now, known)) = repository_of(cx, &self.base) else { return true };
        if let Some((common, from)) = &self.of
            && common == now
        {
            return known.over.is_some_and(|over| over >= *from);
        }
        // (it is in another one by now, or only now is it known in which)
        is_new(cx, &self.base) || !self.finds(cx)
    }
    fn left(&self, cx: &Cx<'_>) -> Duration {
        self.until.since(cx.now().mono)
    }
    fn is_about(&self, looks: &folders::Looks) -> bool {
        looks.folders.contains(&self.base) || self.of.as_ref().is_some_and(|(common, _)| looks.repositories.contains(common))
    }
}
/// These looks are over, whatever they saw.
pub fn is_over(cx: &mut Cx<'_>, looks: &folders::Looks) {
    cx.end(&(), |step: &Lists| step.0.is_about(looks));
    cx.end(&(), |step: &Shows| step.wants.is_about(looks));
}

// ---- commands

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
        if is_new(cx, &base) {
            return reply(cx, &base).map(Into::into);
        }
        let wants = Wants::new(cx, base)?;
        cx.wait(on::word(wants.left(cx)), Lists(wants))
    }
}
/// (If a link led there, `about` has asked anew for the place that it really is.)
#[derive(Debug, Clone, PartialEq)]
struct Lists(Wants);
impl Step for Lists {
    type Came = ();
    type Reply = WorktreeListReply;
    fn go_on(mut self, cx: &mut Cx<'_>, came: Result<(), Refusal>) -> Outcome<WorktreeListReply> {
        came?;
        if !self.0.has_come(cx) {
            return cx.wait(on::word(self.0.left(cx)), self);
        }
        let base = cx.model.workspace.real_name(&self.0.base);
        reach(cx.model, cx.caller, &base, For::List)?;
        reply(cx, &base).map(Into::into)
    }
}
fn reply(cx: &mut Cx<'_>, base: &Place) -> Result<WorktreeListReply, Refusal> {
    let is_sure = cx.model.workspace.looked(base).is_some_and(|it| it.sure);
    let Some((_, known)) = repository_of(cx, base) else {
        let named = cx.see().named(base);
        return Err(match is_sure {
            true => Refusal::new(ErrorCode::NotFound, format!("{named} is in no git repository.")),
            false => Refusal::new(ErrorCode::NotReadable, format!("Nobody could look at {named} just now.")),
        });
    };
    let (known, lacks) = (known.checkouts.clone(), if is_sure { known.lacks } else { Some(Lacks::Unread) });
    let is_elsewhere = cx.see().is_elsewhere();
    // (a browser can name one of those that a project may show, and gets no others)
    let others: Vec<Place> = cx.model.workspace.others_of(cx.model.engine.homes(), base).filter(|it| !it.guarded).map(|it| it.folder.clone()).collect();
    let is_told = |it: &&Checkout| !is_elsewhere || it.folder == *base || others.contains(&it.folder);
    if is_elsewhere {
        others.iter().for_each(|folder| cx.show_folder(folder));
    }
    let see = cx.see();
    let root = super::tree_root(cx.model, cx.caller, base);
    Ok(WorktreeListReply {
        root: see.file(root),
        loading: false,
        worktrees: known.iter().filter(is_told).map(|it| row(&see, it)).collect(),
        // (P4: only git tells them)
        branches: vec![],
        base: Some(see.file(base)),
        default_branch: None,
        problem: lacks.map(|lacks| {
            Line::cleaned(match lacks {
                Lacks::More => "This repository has more checkouts than are shown.",
                Lacks::Unread => "Not all of it could be read just now, so this can be out of date.",
            })
        }),
    })
}
fn row(see: &See<'_>, it: &Checkout) -> WorktreeRow {
    // (P5: whether it can be removed)
    WorktreeRow { path: see.file(&it.folder), main: it.is_main(), can_remove: false, git: it.git.clone(), work: it.work.clone(), removing: None, not_removed: None }
}

impl Handle for FileTreeSetRoot {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        let base = base_of(cx, self.base.as_ref())?;
        reach(cx.model, cx.caller, &base, For::List).map(|it| Target::new(it.at, Is::Thing { started: false, taken_over: false }))
    }
    /// Of what somebody chooses for one folder only the last counts, also over an answer that comes late.
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let base = base_of(cx, self.base.as_ref())?;
        let it = &cx.model.workspace;
        if it.project_at(&base).is_none() && !it.open.iter().any(|(_, it)| it.folder == base) {
            return Err(Refusal::new(ErrorCode::BadArguments, "`base` has to be a project's or a session's own folder."));
        }
        let path = self.path.map(|path| cx.place(&path, Some(&base))).transpose()?.map(|path| cx.model.workspace.real_name(&path));
        let key = (viewer(cx.caller), base.clone());
        cx.model.workspace.wishes.remove(&key);
        let Some(path) = path.filter(|path| *path != base) else {
            cx.model.workspace.trees.remove(&key);
            return Ok(Done {}.into());
        };
        if is_new(cx, &base) && may_show(cx, &base, &path) {
            return shows(cx, base, path);
        }
        let wish = cx.unit();
        let wants = Wants::new(cx, base)?;
        cx.model.workspace.wishes.insert(key, wish);
        cx.wait(on::word(wants.left(cx)), Shows { wants, path, wish })
    }
}
#[derive(Debug, Clone, PartialEq)]
struct Shows {
    wants: Wants,
    path: Place,
    wish: UnitNo,
}
impl Step for Shows {
    type Came = ();
    type Reply = Done;
    fn go_on(mut self, cx: &mut Cx<'_>, came: Result<(), Refusal>) -> Outcome<Done> {
        let key = (viewer(cx.caller), self.wants.base.clone());
        if cx.model.workspace.wishes.get(&key) != Some(&self.wish) {
            return Err(Refusal::new(ErrorCode::Stale, "Something else was chosen for this folder meanwhile."));
        }
        came?;
        if !self.wants.has_come(cx) {
            return cx.wait(on::word(self.wants.left(cx)), self);
        }
        if !may_show(cx, &self.wants.base, &self.path) {
            return Err(Refusal::new(ErrorCode::NotFound, "That is no other checkout of this project's repository. Only a project at the top of its repository shows them."));
        }
        cx.model.workspace.wishes.remove(&key);
        shows(cx, self.wants.base, self.path)
    }
}
/// Only what is on record there is shown, whoever asks.
fn may_show(cx: &Cx<'_>, base: &Place, path: &Place) -> bool {
    let is_elsewhere = cx.see().is_elsewhere();
    cx.model.workspace.others_of(cx.model.engine.homes(), base).any(|it| it.folder == *path && !(is_elsewhere && it.guarded))
}
fn shows(cx: &mut Cx<'_>, base: Place, path: Place) -> Outcome<Done> {
    let trees = &mut cx.model.workspace.trees;
    let whose = viewer(cx.caller);
    let last = trees.iter().map(|(_, it)| it.at.get()).max().unwrap_or_default();
    trees.insert((whose.clone(), base), Shown { folder: path.clone(), at: Count::new(last + 1).unwrap_or(Count::MAX) });
    while trees.iter().filter(|((of, _), _)| *of == whose).count() > TREE_ROOTS_MAX {
        let first = trees.iter().filter(|((of, _), _)| *of == whose).min_by_key(|(_, it)| it.at.get()).map(|(key, _)| key.clone());
        trees.remove(&first.expect("there are some"));
    }
    folders::is_project_now(cx, &path);
    Ok(Done {}.into())
}

// ---- what git says

/// One checkout as it is now, for whoever has git look at it: what git says then is of this one alone.
#[derive(Debug, Clone, PartialEq)]
pub struct OneCheckout {
    pub folder: Place,
    repository: (Place, Option<Id>),
    is: Option<Id>,
}
impl super::Workspace {
    pub(super) fn one_checkout(&self, folder: &Place) -> Option<OneCheckout> {
        let (common, known, it) = self.repositories.iter().find_map(|(common, known)| Some((common, known, known.checkouts.iter().find(|it| it.folder == *folder)?)))?;
        Some(OneCheckout { folder: folder.clone(), repository: (common.clone(), known.is), is: it.is })
    }
    /// It, if it is still that very one.
    pub(super) fn still(&mut self, one: &OneCheckout) -> Option<&mut Checkout> {
        let (common, is) = &one.repository;
        let known = self.repositories.change(common).filter(|known| known.is == *is)?;
        known.checkouts.iter_mut().find(|it| it.folder == one.folder && it.is == one.is)
    }
}
