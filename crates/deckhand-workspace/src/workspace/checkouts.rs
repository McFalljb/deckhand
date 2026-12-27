//! The checkouts of a repository, as its own files have them: which folders those are, and who gets at them. What is shown of each, git
//! says itself (`says`), once after each look that a list is wanted of; until then it is left out.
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
        desk::{BranchRow, Done, WorktreeGit, WorktreeList, WorktreeListReply, WorktreeRow},
        files::FileTreeSetRoot,
    },
    error::{ErrorCode, Refusal},
    number::Count,
    text::{FileArg, Line},
};

use super::{
    For, Shown, Workspace, folders,
    git::{Checkout, Lacks, Repository},
    reach,
    roots::viewer,
    rounds::Rounds,
    says::{Asks, Said},
    tree,
};
use crate::{
    engine::{Cx, Handle, Outcome, Step, UnitNo, io::files::Id, on},
    launch,
    limits::TREE_ROOTS_MAX,
    model::{
        Model,
        place::{Place, Words},
    },
    views::{See, see::is_elsewhere},
};

/// What is known of a repository, and how far somebody is with looking at it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Known {
    /// Its very folder. `None`: nobody has read it yet, or it is gone.
    pub is: Option<Id>,
    pub checkouts: Vec<Checkout>,
    pub lacks: Option<Lacks>,
    rounds: Rounds,
    says: Says,
}
/// What git said of all of it, right after a look.
#[derive(Debug, Clone, Default, PartialEq)]
struct Says {
    /// When that look began.
    after: Option<UnitNo>,
    /// The repository itself, if it is bare: then no folder is its main checkout.
    bare: Option<WorktreeGit>,
    branches: Vec<BranchRow>,
    default_branch: Option<Line>,
}
/// Between two looks at one repository. (v1: `WT_GAP`)
const GAP: Duration = Duration::from_secs(2);
const LIST_WAIT: Duration = Duration::from_secs(60);

impl Known {
    /// One that nobody has read yet.
    pub fn wanted() -> Self {
        Self { rounds: Rounds { wanted: true, ..Rounds::default() }, ..Self::default() }
    }
    pub fn sees(&mut self, saw: &Result<Option<Repository>, Refusal>) {
        self.rounds.end();
        match saw {
            Ok(Some(now)) => {
                let before = std::mem::take(&mut self.checkouts);
                // (another repository can have been put in its place)
                let before = if self.is == Some(now.is) { before } else { vec![] };
                if self.is != Some(now.is) {
                    self.says = Says::default();
                }
                (self.is, self.lacks, self.checkouts) = (Some(now.is), now.lacks(), now.clone().after(before).checkouts);
            }
            Ok(None) => (self.is, self.lacks, self.checkouts, self.says) = (None, None, vec![], Says::default()),
            Err(_) => {
                self.lacks = Some(Lacks::Unread);
                self.checkouts.iter_mut().for_each(|it| it.sure = false);
            }
        }
    }
}

pub fn changed(cx: &mut Cx<'_>, place: &Place) {
    let now = cx.unit();
    cx.model[Workspace].repositories.change_each(|common, known| {
        if common.way_to(place).is_some() || known.checkouts.iter().any(|it| it.folder.way_to(place).is_some()) {
            known.rounds.changed = Some(now);
        }
    });
}
/// A tree shows its own folder again once the checkout that it showed surely isn't one any more.
pub fn drop_lost(cx: &mut Cx<'_>) {
    let (it, homes) = (&cx.model[Workspace], cx.model.engine.homes());
    let is_lost = |base: &Place, shown: &Shown| {
        let Some(looked) = it.looked(base).filter(|looked| it.is_git_sure(base) && looked.is.is_some()) else { return false };
        let Some((_, common)) = &looked.git.of else { return true };
        let known = it.repositories.get(common).filter(|known| known.rounds.over.is_some() && known.lacks.is_none());
        known.is_some() && !it.on_record(homes, base).any(|it| it.folder == shown.folder)
    };
    let lost: Vec<_> = it.trees.iter().filter(|((_, base), shown)| is_lost(base, shown)).map(|(key, _)| key.clone()).collect();
    lost.iter().for_each(|key| drop(cx.model[Workspace].trees.remove(key)));
}

// ---- looking

pub fn next(it: &super::Workspace) -> Option<Moment> {
    it.repositories.iter().filter_map(|(_, known)| known.rounds.next()).min()
}
/// Begins to look at each repository that somebody wants, if its time has come. Its folders are looked at, too: whether they still belong
/// to it.
pub fn begin(cx: &mut Cx<'_>) {
    let now = cx.now().mono;
    let it = &cx.model[Workspace];
    let repositories: BTreeSet<Place> = it.repositories.iter().filter(|(_, known)| known.rounds.next().is_some_and(|at| at <= now)).map(|(common, _)| common.clone()).collect();
    if repositories.is_empty() {
        return;
    }
    let is_in = |it: &super::Looked| it.git.of.as_ref().is_some_and(|(_, common)| repositories.contains(common));
    let folders = it.looked.iter().filter(|(_, it)| is_in(it)).map(|(folder, _)| folder.clone()).collect();
    let looks = folders::Looks::at(cx, folders, repositories.clone());
    let sent = folders::begin(cx, looks).is_ok().then(|| (cx.unit(), now));
    for common in &repositories {
        let known = cx.model[Workspace].repositories.change(common).expect("just seen");
        known.rounds.begin(sent, now.after(GAP));
    }
}
/// Somebody wants to know what these repositories have now. A look that is under way says it, if nothing changed since it began.
pub fn want(cx: &mut Cx<'_>, which: impl Fn(&Place) -> bool) {
    cx.model[Workspace].repositories.change_each(|common, known| {
        if which(common) {
            known.rounds.want();
        }
    });
    begin(cx);
}
fn repository_of<'a>(cx: &'a Cx<'_>, base: &Place) -> Option<(&'a Place, &'a Known)> {
    let (_, common) = cx.model[Workspace].looked(base)?.git.of.as_ref()?;
    Some((common, cx.model[Workspace].repositories.get(common)?))
}
/// What is known of the repository of this folder is only moments old.
fn is_new(cx: &Cx<'_>, base: &Place) -> bool {
    let is_new = |known: &Known| known.lacks != Some(Lacks::Unread) && known.rounds.is_new(cx.now().mono, GAP);
    cx.model[Workspace].is_git_sure(base) && repository_of(cx, base).is_some_and(|(_, known)| is_new(known))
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
        self.base = cx.model[Workspace].real_name(&self.base);
        let Some(common) = repository_of(cx, &self.base).map(|(common, _)| common.clone()).filter(|now| self.of.as_ref() != Some(now)) else { return false };
        want(cx, |it| *it == common);
        let looks = cx.model[Workspace].repositories.get(&common).and_then(|known| known.rounds.still(known.rounds.looks));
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
    cx.model[Workspace].open.get(&cx.at().1?).map(|it| it.folder.clone())
}
fn base_of(cx: &Cx<'_>, named: Option<&FileArg>) -> Result<Place, Refusal> {
    let usual = usual_base(cx);
    match named {
        Some(named) => cx.place(named, usual.as_ref()).map(|place| cx.model[Workspace].real_name(&place)),
        None => usual.ok_or_else(|| Refusal::new(ErrorCode::BadArguments, "No project is chosen. Name a folder.")),
    }
}

impl Handle<Workspace> for WorktreeList {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        let base = base_of(cx, self.path.as_ref())?;
        reach(cx.model, cx.caller, &base, For::List).map(|it| Target::new(it.at, Is::Shared))
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<WorktreeListReply> {
        let base = base_of(cx, self.path.as_ref())?;
        if is_new(cx, &base) {
            return asks_git(cx, base);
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
        asks_git(cx, self.0.base)
    }
}
/// Answers with what git says, too: it is asked once after each look. As long as nobody knows the user's own environment, it can't be.
fn asks_git(cx: &mut Cx<'_>, base: Place) -> Outcome<WorktreeListReply> {
    let asks = repository_of(cx, &base).filter(|(_, known)| known.says.after != known.rounds.over.map(|(began, _)| began));
    let asks = asks.and_then(|(common, known)| {
        let checkouts: Vec<_> = known.checkouts.iter().filter(|it| it.sure).filter_map(|it| Some((it.folder.clone(), it.is?))).collect();
        Some((Asks { git: launch::git(cx).ok()?, common: common.clone(), checkouts }, known.is?, known.rounds.over?.0))
    });
    match asks {
        Some((asks, is, after)) if !asks.checkouts.is_empty() => {
            let common = asks.common.clone();
            cx.wait(on::work(asks), HasSaid { base, common, is, after })
        }
        _ => reply(cx, &base, None).map(Into::into),
    }
}
#[derive(Debug, Clone, PartialEq)]
struct HasSaid {
    base: Place,
    common: Place,
    /// The very repository, and when the look at it began.
    is: Id,
    after: UnitNo,
}
impl Step for HasSaid {
    type Came = Said;
    type Reply = WorktreeListReply;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Said, Refusal>) -> Outcome<WorktreeListReply> {
        reach(cx.model, cx.caller, &self.base, For::List)?;
        let why = came.as_ref().err().cloned();
        if let Ok(said) = came
            && let Some(known) = cx.model[Workspace].repositories.change(&self.common).filter(|known| known.is == Some(self.is))
        {
            known.said(said, self.after);
        }
        reply(cx, &self.base, why.as_ref()).map(Into::into)
    }
}
impl Known {
    /// Of a checkout it counts only if that is still the very one.
    fn said(&mut self, said: Said, after: UnitNo) {
        let Said { records, work, branches, default_branch } = said;
        let bare = records.first().filter(|it| it.git.bare).map(|it| it.git.clone());
        for it in &mut self.checkouts {
            if let Some(record) = records.iter().find(|record| record.folder.as_ref() == Some(&it.folder)) {
                it.git = Some(WorktreeGit { missing: it.is.is_none(), ..record.git.clone() });
            }
            it.work = work.iter().find(|((folder, is), _)| *folder == it.folder && Some(*is) == it.is).map(|(_, work)| work.clone());
        }
        self.says = Says { after: Some(after), bare, branches, default_branch };
    }
}
/// `why`: git was asked, and said nothing.
fn reply(cx: &mut Cx<'_>, base: &Place, why: Option<&Refusal>) -> Result<WorktreeListReply, Refusal> {
    let is_sure = cx.model[Workspace].is_git_sure(base);
    let Some((_, known)) = repository_of(cx, base) else {
        let named = cx.see().named(base);
        return Err(match is_sure {
            true => Refusal::new(ErrorCode::NotFound, format!("{named} is in no git repository.")),
            false => Refusal::new(ErrorCode::NotReadable, format!("Nobody could look at {named} just now.")),
        });
    };
    let (says, lacks) = (known.says.clone(), if is_sure { known.lacks } else { Some(Lacks::Unread) });
    if cx.see().is_elsewhere() {
        told(cx.model, cx.caller, base).iter().for_each(|folder| cx.show_folder(folder));
    }
    let see = cx.see();
    let root = super::tree_root(cx.model, cx.caller, base);
    Ok(WorktreeListReply {
        root: see.file(root),
        loading: false,
        worktrees: rows(&see, base),
        branches: says.branches.into_iter().map(|it| BranchRow { subject: it.subject.map(|it| see.line(&Words::new(it.as_str()))), ..it }).collect(),
        base: Some(see.file(base)),
        default_branch: says.default_branch,
        problem: match lacks {
            Some(Lacks::More) => Some(Line::cleaned("This repository has more checkouts than are shown.")),
            Some(Lacks::Unread) => Some(Line::cleaned("Not all of it could be read just now, so this can be out of date.")),
            None => why.map(|why| Line::cleaned(see.refusal(why.clone()).message())),
        },
    })
}
/// The other checkouts of this folder's repository that somebody is told of. (A browser can name one of those that a project may show, and
/// gets no others.)
pub fn told(model: &Model, who: &Caller, base: &Place) -> Vec<Place> {
    let is_elsewhere = is_elsewhere(who);
    model[Workspace].others_of(model.engine.homes(), base).filter(|it| !(is_elsewhere && it.guarded)).map(|it| it.folder.clone()).collect()
}
/// Those of the repository of this folder, as its last look had them.
pub fn rows(see: &See<'_>, base: &Place) -> Vec<WorktreeRow> {
    let it = &see.model[Workspace];
    let of = it.looked(base).and_then(|it| it.git.of.as_ref());
    let Some((common, known)) = of.and_then(|(_, common)| Some((common, it.repositories.get(common)?))) else { return vec![] };
    let bare = known.says.bare.clone().map(|git| Checkout::bare(common.clone(), git));
    let others = if see.is_elsewhere() { told(see.model, see.who, base) } else { vec![] };
    bare.iter().chain(&known.checkouts).filter(|it| !see.is_elsewhere() || it.folder == *base || others.contains(&it.folder)).map(|it| row(see, it)).collect()
}
fn row(see: &See<'_>, it: &Checkout) -> WorktreeRow {
    // (P5: whether it can be removed)
    WorktreeRow {
        path: see.file(&it.folder),
        main: it.is_main(),
        can_remove: !it.is_main() && it.sure && it.is.is_some() && it.git.as_ref().is_some_and(|git| !git.bare && !git.locked && !git.missing),
        git: it.git.clone(),
        work: it.work.clone(),
        removing: None,
        not_removed: None,
    }
}

impl Handle<Workspace> for FileTreeSetRoot {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        let base = base_of(cx, self.base.as_ref())?;
        reach(cx.model, cx.caller, &base, For::List).map(|it| Target::new(it.at, Is::Thing { started: false, taken_over: false }))
    }
    /// Of what somebody chooses for one folder only the last counts, also over an answer that comes late.
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let base = base_of(cx, self.base.as_ref())?;
        let it = &cx.model[Workspace];
        if it.project_at(&base).is_none() && !it.open.iter().any(|(_, it)| it.folder == base) {
            return Err(Refusal::new(ErrorCode::BadArguments, "`base` has to be a project's or a session's own folder."));
        }
        let path = self.path.map(|path| cx.place(&path, Some(&base))).transpose()?.map(|path| cx.model[Workspace].real_name(&path));
        let key = (tree::whose(cx)?, base.clone());
        cx.model[Workspace].wishes.remove(&key);
        let Some(path) = path.filter(|path| *path != base) else {
            cx.model[Workspace].trees.remove(&key);
            tree::settle(cx);
            return Ok(Done {}.into());
        };
        if is_new(cx, &base) && may_show(cx, &base, &path) {
            return shows(cx, base, path);
        }
        let wish = cx.unit();
        let wants = Wants::new(cx, base)?;
        cx.model[Workspace].wishes.insert(key, wish);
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
        if cx.model[Workspace].wishes.get(&key) != Some(&self.wish) {
            return Err(Refusal::new(ErrorCode::Stale, "Something else was chosen for this folder meanwhile."));
        }
        came?;
        if self.wants.goes_on(cx) {
            return cx.wait(on::word(self.wants.left(cx)), self);
        }
        if !may_show(cx, &self.wants.base, &self.path) {
            return Err(Refusal::new(ErrorCode::NotFound, "That is no other checkout of this project's repository. Only a project at the top of its repository shows them."));
        }
        cx.model[Workspace].wishes.remove(&key);
        shows(cx, self.wants.base, self.path)
    }
}
/// Only what is on record there is shown, whoever asks.
fn may_show(cx: &Cx<'_>, base: &Place, path: &Place) -> bool {
    told(cx.model, cx.caller, base).contains(path)
}
fn shows(cx: &mut Cx<'_>, base: Place, path: Place) -> Outcome<Done> {
    let trees = &mut cx.model[Workspace].trees;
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
    pub(super) common: Place,
    /// The very folders of the repository and of the checkout.
    pub(super) are: (Id, Id),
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
