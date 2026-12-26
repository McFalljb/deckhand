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
    caller::Caller,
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
    tree,
};
use crate::{
    engine::{Cx, Handle, Outcome, Step, UnitNo, io::files::Id, on},
    limits::TREE_ROOTS_MAX,
    model::{Model, place::Place},
    views::{See, see::is_elsewhere},
};

/// What is known of a repository, and how far somebody is with looking at it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Known {
    /// Its very folder. `None`: nobody has read it yet, or it is gone.
    pub is: Option<Id>,
    pub checkouts: Vec<Checkout>,
    pub lacks: Option<Lacks>,
    /// The last look that is over, whatever it saw. How old an answer is, it alone says.
    over: Option<Sent>,
    /// The one that is under way.
    looks: Option<Sent>,
    /// The next one begins no sooner, whether the last found room or not.
    next: Moment,
    /// When somebody last said that something in it changed.
    changed: Option<UnitNo>,
    /// Somebody waits for a look that hasn't begun.
    wanted: bool,
}
/// When a look began, by both clocks.
type Sent = (UnitNo, Moment);
/// Between two looks at one repository. (v1: `WT_GAP`)
const GAP: Duration = Duration::from_secs(2);
const LIST_WAIT: Duration = Duration::from_secs(60);

impl Known {
    /// One that nobody has read yet.
    pub fn wanted() -> Self {
        Self { wanted: true, ..Self::default() }
    }
    pub fn sees(&mut self, saw: &Result<Option<Repository>, Refusal>) {
        self.over = self.looks.take();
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
    /// This look, if nobody said that something changed after it began.
    fn still(&self, look: Option<Sent>) -> Option<Sent> {
        look.filter(|(began, _)| self.changed.is_none_or(|changed| changed < *began))
    }
    /// When the look may begin that somebody wants.
    fn next(&self) -> Option<Moment> {
        (self.wanted && self.looks.is_none()).then_some(self.next)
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
        let Some(looked) = it.looked(base).filter(|looked| it.is_git_sure(base) && looked.is.is_some()) else { return false };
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
    let sent = folders::begin(cx, looks).is_ok().then(|| (cx.unit(), now));
    for common in &repositories {
        let known = cx.model.workspace.repositories.change(common).expect("just seen");
        // (without room it is wanted still)
        (known.looks, known.wanted, known.next) = (sent, sent.is_none(), now.after(GAP));
    }
}
/// Somebody wants to know what these repositories have now. A look that is under way says it, if nothing changed since it began.
pub fn want(cx: &mut Cx<'_>, which: impl Fn(&Place) -> bool) {
    cx.model.workspace.repositories.change_each(|common, known| known.wanted |= which(common) && known.still(known.looks).is_none());
    begin(cx);
}
fn repository_of<'a>(cx: &'a Cx<'_>, base: &Place) -> Option<(&'a Place, &'a Known)> {
    let (_, common) = cx.model.workspace.looked(base)?.git.of.as_ref()?;
    Some((common, cx.model.workspace.repositories.get(common)?))
}
/// What is known of the repository of this folder is only moments old.
fn is_new(cx: &Cx<'_>, base: &Place) -> bool {
    let is_new = |known: &Known| known.lacks != Some(Lacks::Unread) && known.still(known.over).is_some_and(|(_, sent)| cx.now().mono.since(sent) < GAP);
    cx.model.workspace.is_git_sure(base) && repository_of(cx, base).is_some_and(|(_, known)| is_new(known))
}

/// Whoever waits to hear what the repository of a folder has now.
#[derive(Debug, Clone, PartialEq)]
struct Wants {
    base: Place,
    /// Which repository that is. `None`: the folder itself is looked at first.
    of: Option<Place>,
    /// Only a look that began then, or later, says it.
    from: UnitNo,
    until: Moment,
}
impl Wants {
    fn new(cx: &mut Cx<'_>, base: Place) -> Result<Self, Refusal> {
        let mut it = Self { base, of: None, from: cx.unit(), until: cx.now().mono.after(LIST_WAIT) };
        if !it.goes_on(cx) {
            folders::look_at(cx, &it.base)?;
        }
        Ok(it)
    }
    /// What they waited for has come. Whether they wait on, since only now it is known which repository it is.
    fn goes_on(&mut self, cx: &mut Cx<'_>) -> bool {
        self.base = cx.model.workspace.real_name(&self.base);
        let Some(common) = repository_of(cx, &self.base).map(|(common, _)| common.clone()).filter(|now| self.of.as_ref() != Some(now)) else { return false };
        want(cx, |it| *it == common);
        let looks = cx.model.workspace.repositories.get(&common).and_then(|known| known.still(known.looks));
        (self.from, self.of) = (looks.map_or(cx.unit(), |(began, _)| began), Some(common));
        true
    }
    fn is_said_by(&self, looks: &folders::Looks) -> bool {
        looks.began >= self.from && self.of.as_ref().map_or(looks.folders.contains(&self.base), |common| looks.repositories.contains(common))
    }
    fn left(&self, cx: &Cx<'_>) -> Duration {
        self.until.since(cx.now().mono)
    }
}
/// These looks are over, whatever they saw.
pub fn is_over(cx: &mut Cx<'_>, looks: &folders::Looks) {
    cx.end(&(), |step: &Lists| step.0.is_said_by(looks));
    cx.end(&(), |step: &Shows| step.wants.is_said_by(looks));
}

// ---- commands

/// The project's or session's folder that a command without one is about.
pub fn usual_base(cx: &Cx<'_>) -> Option<Place> {
    let chosen = || super::folder_of(cx.model, super::selected(cx.model, cx.caller)?).ok().cloned();
    own_base(cx).or_else(chosen)
}
/// That of the caller's own session.
pub fn own_base(cx: &Cx<'_>) -> Option<Place> {
    cx.model.workspace.open.get(&cx.at().1?).map(|it| it.folder.clone())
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
        if self.0.goes_on(cx) {
            return cx.wait(on::word(self.0.left(cx)), self);
        }
        reach(cx.model, cx.caller, &self.0.base, For::List)?;
        reply(cx, &self.0.base).map(Into::into)
    }
}
fn reply(cx: &mut Cx<'_>, base: &Place) -> Result<WorktreeListReply, Refusal> {
    let is_sure = cx.model.workspace.is_git_sure(base);
    let Some((_, known)) = repository_of(cx, base) else {
        let named = cx.see().named(base);
        return Err(match is_sure {
            true => Refusal::new(ErrorCode::NotFound, format!("{named} is in no git repository.")),
            false => Refusal::new(ErrorCode::NotReadable, format!("Nobody could look at {named} just now.")),
        });
    };
    let lacks = if is_sure { known.lacks } else { Some(Lacks::Unread) };
    if cx.see().is_elsewhere() {
        told(cx.model, cx.caller, base).iter().for_each(|folder| cx.show_folder(folder));
    }
    let see = cx.see();
    let root = super::tree_root(cx.model, cx.caller, base);
    Ok(WorktreeListReply {
        root: see.file(root),
        loading: false,
        worktrees: rows(&see, base),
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
/// The other checkouts of this folder's repository that somebody is told of. (A browser can name one of those that a project may show, and
/// gets no others.)
pub fn told(model: &Model, who: &Caller, base: &Place) -> Vec<Place> {
    let is_elsewhere = is_elsewhere(who);
    model.workspace.others_of(model.engine.homes(), base).filter(|it| !(is_elsewhere && it.guarded)).map(|it| it.folder.clone()).collect()
}
/// Those of the repository of this folder, as its last look had them.
pub fn rows(see: &See<'_>, base: &Place) -> Vec<WorktreeRow> {
    let it = &see.model.workspace;
    let of = it.looked(base).and_then(|it| it.git.of.as_ref());
    let known = of.and_then(|(_, common)| it.repositories.get(common)).map_or(&[][..], |it| &it.checkouts);
    let others = if see.is_elsewhere() { told(see.model, see.who, base) } else { vec![] };
    known.iter().filter(|it| !see.is_elsewhere() || it.folder == *base || others.contains(&it.folder)).map(|it| row(see, it)).collect()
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
            tree::settle(cx);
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
        if self.wants.goes_on(cx) {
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
    tree::settle(cx);
    Ok(Done {}.into())
}

impl super::Workspace {
    /// What stands for this folder in the main checkout, as the last look had it. `None`: it couldn't tell.
    pub(super) fn main_of(&self, folder: &Place) -> Option<Place> {
        let looked = self.looked(folder).filter(|it| it.is.is_some() && self.is_git_sure(folder))?;
        let Some((top, common)) = &looked.git.of else { return Some(folder.clone()) };
        if top.inside(".git").as_ref() == Some(common) {
            return Some(folder.clone());
        }
        let known = self.repositories.get(common).filter(|known| known.is.is_some())?;
        let main = match known.checkouts.iter().find(|it| it.is_main()) {
            Some(main) => &main.folder,
            None if known.lacks == Some(Lacks::Unread) => return None,
            // (those of a repository without a main one come together where that is itself)
            None => common,
        };
        main.inside(top.way_to(folder)?)
    }
}

// ---- what git says

/// One checkout as it is now, for whoever has git look at it: what git says then is of this one alone, also once it was moved.
#[derive(Debug, Clone, PartialEq)]
pub struct OneCheckout {
    pub folder: Place,
    common: Place,
    /// The very folders of the repository and of the checkout.
    are: (Id, Id),
}
impl super::Workspace {
    /// The one that is in this folder now. If somebody has looked there, that says of which repository; one that has it on record only,
    /// and saw something else there, has none.
    pub(super) fn one_checkout(&self, folder: &Place) -> Option<OneCheckout> {
        let now = self.looked(folder);
        self.repositories.iter().find_map(|(common, known)| {
            let is = known.checkouts.iter().find(|it| it.folder == *folder)?.is?;
            let is_it = now.is_none_or(|now| now.is == Some(is) && now.git.of.as_ref().is_some_and(|(_, of)| of == common));
            is_it.then_some(OneCheckout { folder: folder.clone(), common: common.clone(), are: (known.is?, is) })
        })
    }
    /// It, if it is still there.
    pub(super) fn still(&mut self, one: &OneCheckout) -> Option<&mut Checkout> {
        let known = self.repositories.change(&one.common).filter(|known| known.is == Some(one.are.0))?;
        known.checkouts.iter_mut().find(|it| it.is == Some(one.are.1))
    }
}
