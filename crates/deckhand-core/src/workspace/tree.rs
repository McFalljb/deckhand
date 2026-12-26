//! The Files tree: which folders are open in it, and the rows that somebody sees.
//!
//! **Three things, and each is kept once.** What a folder has is a fact ([`Listing`]), for all who look there. What is open in a tree is
//! its viewer's, and stays. What they do there now, the filter and the page, goes when they leave.
//!
//! **Which folders are listed and watched is worked out** ([`shown`]): those that are open in a tree that somebody shows. [`settle`] is called
//! after everything that can change that. It drops the others, and sends for what is missing. So an answer that comes after its viewer went on
//! finds nobody who wants it, whatever the order is.

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
    time::Duration,
};

use deckhand_holder_wire::Moment;
use deckhand_protocol::{
    authority::{Is, Target},
    caller::Caller,
    command::{
        desk::Done,
        files::{EntryKind, FileTreeCollapseAll, FileTreeExpand, FileTreeFilter, FileTreeHideIgnored, FileTreePage, GitState},
    },
    error::{ErrorCode, Refusal},
    id::DeviceId,
    number::Count,
    text::{FileArg, Line},
    view::{FileRow, FileRows, FileTreeView, ViewName},
};
use serde::{Deserialize, Serialize};

use super::{
    For, checkouts,
    find::{self, Hit, Hunt, What},
    listing::{self, Entry, FOLDER_ROWS_MAX, Listing, some},
    reach,
    roots::viewer,
};
use crate::{
    engine::{
        Cx, Handle, Outcome, Step, Unasked, UnitNo,
        io::{Effect, Outside, Pool, Work},
        on,
    },
    launch::{self, UsersGit},
    limits::{FOLDERS_OPEN_MAX, TREE_ROOTS_MAX},
    model::{Model, place::Place},
    views::See,
};

/// Whose tree it is: a browser's, and `None` that of this machine's window.
pub type Viewer = Option<DeviceId>;

/// What is open in a tree, by the ways from its root, as they are written: a link in them is one. The last one that was opened comes last.
/// One in a folder that is closed stays, and shows again with that.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Opened {
    folders: Vec<String>,
    /// Which tree was used last has the highest number.
    at: Count,
}
/// What somebody does with their tree now. The page is one of `of`, and the first again at any other root.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Looks {
    of: Option<Place>,
    page: u32,
    filter: String,
    /// What they search for, and where. It ends when their tree shows another folder.
    search: Option<(Place, String)>,
}
/// Somebody looks at a folder that is shown.
#[derive(Debug, Clone, PartialEq)]
pub struct Sent {
    /// `None`: there was no room, so it has yet to begin.
    began: Option<UnitNo>,
    /// Something changed there since.
    again: bool,
}
const PAGE: usize = 200;

// ---- which folders are shown

pub fn caller(viewer: &Viewer) -> Caller {
    viewer.clone().map_or(Caller::UserHere {}, |device| Caller::UserInBrowser { device })
}
/// Those who are connected, or only those of them who show the tree.
fn viewers(model: &Model, only_shown: bool) -> BTreeSet<Viewer> {
    let links = model.engine.links().filter(|(_, link)| !only_shown || link.views.contains(&ViewName::FileTree));
    links.filter_map(|(_, link)| link.caller.as_ref()).map(viewer).collect()
}
/// The project's folder that somebody chose, and the one that their tree shows for it.
pub fn root<'a>(model: &'a Model, who: &Caller) -> Option<(&'a Place, &'a Place)> {
    let base = super::folder_of(model, super::selected(model, who)?).ok()?;
    Some((base, super::tree_root(model, who, base)))
}

/// A tree as somebody sees it, from its root on.
struct Walk<'a> {
    model: &'a Model,
    open: BTreeSet<&'a str>,
    hides_ignored: bool,
    /// Whoever sits here follows a link to a folder, wherever it leads. Nobody else does.
    follows: bool,
    /// Whoever isn't at this machine isn't told of an agent's sign-ins, nor of what is beside them.
    is_elsewhere: bool,

    /// The first row that is wanted, and how many.
    page: (usize, usize),
    rows: Vec<Row<'a>>,
    all: usize,
    /// The folders that are open in it. Not all of them have a listing yet.
    folders: Vec<Place>,
}
struct Row<'a> {
    folder: &'a Place,
    entry: &'a Entry,
    depth: u32,
    is_open: bool,
}
impl<'a> Walk<'a> {
    fn of(model: &'a Model, who: &Caller, root: &Place, page: (usize, usize)) -> Self {
        let (it, viewer) = (&model.workspace, viewer(who));
        let open = it.opened.get(&(viewer.clone(), root.clone())).map_or(&[][..], |it| &it.folders);
        let mut walk = Self {
            model,
            open: open.iter().map(String::as_str).collect(),
            hides_ignored: it.hides_ignored.get(&viewer).is_some(),
            follows: matches!(who, Caller::UserHere {}),
            is_elsewhere: crate::views::see::is_elsewhere(who),
            page,
            rows: vec![],
            all: 0,
            folders: vec![],
        };
        walk.walks(root.clone(), "", 0);
        walk
    }
    fn walks(&mut self, folder: Place, way: &str, depth: u32) {
        let listing = self.model.workspace.listings.get(&folder);
        self.folders.push(folder);
        let Some(listing) = listing else { return };
        for entry in self.entries(listing).take(FOLDER_ROWS_MAX).collect::<Vec<_>>() {
            let way = if way.is_empty() { entry.name.to_string() } else { format!("{way}/{}", entry.name) };
            let is_open = entry.kind == EntryKind::Folder && self.open.contains(&*way) && (self.follows || !entry.is_link);
            if (self.page.0..self.page.0 + self.page.1).contains(&self.all) {
                self.rows.push(Row { folder: &listing.at, entry, depth, is_open });
            }
            self.all += 1;
            if let Some(folder) = listing.at.inside(&entry.name).filter(|_| is_open) {
                self.walks(folder, &way, depth + 1);
            }
        }
    }
    /// Those that this reader may see and wants to.
    fn entries(&self, listing: &'a Listing) -> impl Iterator<Item = &'a Entry> + use<'a> {
        let (hides, is_elsewhere) = (self.hides_ignored, self.is_elsewhere);
        listing.entries.iter().filter(move |it| !(hides && it.ignored || is_elsewhere && it.guarded))
    }
    /// Of an open folder: how many of it aren't shown, and why it can't be read.
    fn lacks(&self, see: &See<'_>, folder: &Place) -> (Option<Count>, Option<Line>) {
        let Some(listing) = self.model.workspace.listings.get(folder) else { return (None, None) };
        (some(self.entries(listing).skip(FOLDER_ROWS_MAX).count()), listing.problem.as_ref().map(|why| see.line(why)))
    }
}
/// Every folder that is open in a tree that somebody shows.
pub fn shown(model: &Model) -> BTreeSet<Place> {
    let who = viewers(model, true).into_iter().map(|viewer| caller(&viewer));
    who.filter_map(|who| Some(Walk::of(model, &who, root(model, &who)?.1, (0, 0)).folders)).flatten().collect()
}

// ---- looking at them

/// What is shown can be another now.
pub fn settle(cx: &mut Cx<'_>) {
    let (here, shown) = (viewers(cx.model, false), shown(cx.model));
    cx.watches(shown.clone());
    // (a browser names a folder by what stands for it)
    for who in viewers(cx.model, true).iter().filter(|viewer| viewer.is_some()).map(caller).collect::<Vec<_>>() {
        if let Some((base, root)) = root(cx.model, &who).map(|(base, root)| (base.clone(), root.clone())) {
            checkouts::told(cx.model, &who, &base).into_iter().chain([root]).for_each(|folder| cx.show_folder(&folder));
        }
    }
    let it = &mut cx.model.workspace;
    it.looks.remove_each(|viewer, _| !here.contains(viewer));
    it.listings.remove_each(|folder, _| !shown.contains(folder));
    it.sent.remove_each(|folder, _| !shown.contains(folder));
    for folder in shown {
        if it.listings.get(&folder).is_none() && it.sent.get(&folder).is_none() {
            it.sent.insert(folder, Sent { began: None, again: false });
        }
    }
    begin(cx);
    let of = |viewer: &Viewer| {
        let looks = cx.model.workspace.looks.get(viewer)?;
        let root = root(cx.model, &caller(viewer))?.1;
        let filter = Some((root.clone(), looks.filter.clone())).filter(|(_, text)| !text.is_empty());
        let search = looks.search.clone().filter(|(of, _)| of == root);
        Some([(What::Names, filter), (What::Texts, search)].map(|(what, it)| Some(((viewer.clone(), what), it?))))
    };
    let wanted = viewers(cx.model, true).iter().filter_map(of).flatten().flatten().collect();
    find::settle(cx, wanted);
}
/// Looks again at those of the folders that are shown.
pub fn again(cx: &mut Cx<'_>, which: impl Fn(&Listing) -> bool) {
    let it = &mut cx.model.workspace;
    let which: Vec<_> = it.listings.iter().filter(|(_, listing)| which(listing)).map(|(folder, _)| folder.clone()).collect();
    for folder in which {
        let sent = it.sent.get(&folder).map_or(Sent { began: None, again: false }, |sent| Sent { again: sent.began.is_some(), ..sent.clone() });
        it.sent.insert(folder, sent);
    }
    begin(cx);
}
/// (without room it is wanted still)
pub fn begin(cx: &mut Cx<'_>) {
    find::begin(cx);
    let folders: Vec<_> = cx.model.workspace.sent.iter().filter(|(_, sent)| sent.began.is_none()).map(|(folder, _)| folder.clone()).collect();
    if folders.is_empty() {
        return;
    }
    let (began, git) = (cx.unit(), launch::git(cx).ok());
    if cx.begin(on::work(Lists { folders: folders.clone(), git }), Listed { folders: folders.clone(), began }).is_ok() {
        for folder in folders {
            cx.model.workspace.sent.insert(folder, Sent { began: Some(began), again: false });
        }
    }
}
pub fn next(it: &super::Workspace) -> Option<Moment> {
    (it.sent.iter().any(|(_, sent)| sent.began.is_none()) || find::waits(it)).then_some(Moment(0))
}
#[derive(Debug, Clone, PartialEq)]
struct Lists {
    folders: Vec<Place>,
    git: Option<UsersGit>,
}
impl Work for Lists {
    type Made = Vec<(Place, Result<Listing, Refusal>)>;
    const POOL: Pool = Pool::Git;
    const EFFECT: Effect = Effect::Looks;
    const AT_MOST: Duration = Duration::from_secs(40);
    fn work(self, outside: &mut dyn Outside) -> Result<Self::Made, Refusal> {
        Ok(listing::list(outside, self.git.as_ref(), self.folders))
    }
}
#[derive(Debug, Clone, PartialEq)]
struct Listed {
    folders: Vec<Place>,
    began: UnitNo,
}
impl Step for Listed {
    type Came = Vec<(Place, Result<Listing, Refusal>)>;
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Self::Came, Refusal>) -> Outcome<Done> {
        let came = came.unwrap_or_else(|why| self.folders.iter().map(|folder| (folder.clone(), Err(why.clone()))).collect());
        let it = &mut cx.model.workspace;
        for (folder, saw) in came {
            // (nobody has it open any more, or somebody has again since, and another look is on its way)
            let Some(sent) = it.sent.get(&folder).filter(|sent| sent.began == Some(self.began)).cloned() else { continue };
            let before = it.listings.get(&folder).map(|it| &**it);
            let now = saw.unwrap_or_else(|why| Listing::failed(folder.clone(), before, &why));
            if before != Some(&now) {
                it.listings.insert(folder.clone(), Arc::new(now));
            }
            if sent.again {
                it.sent.insert(folder, Sent { began: None, again: false });
            } else {
                it.sent.remove(&folder);
            }
        }
        settle(cx);
        Ok(Done {}.into())
    }
}
impl Unasked for Listed {
    fn still(&self, cx: &Cx<'_>) -> bool {
        self.folders.iter().any(|folder| cx.model.workspace.sent.get(folder).is_some())
    }
}

// ---- the view

pub fn view(see: &See<'_>) -> Option<FileTreeView> {
    let (base, root) = root(see.model, see.who)?;
    reach(see.model, see.who, root, For::List).ok()?;
    let (it, viewer) = (&see.model.workspace, viewer(see.who));
    let looks = it.looks.get(&viewer).cloned().unwrap_or_default();
    let wanted = if looks.of.as_ref() == Some(root) { looks.page as usize } else { 0 };
    let mut walk = Walk::of(see.model, see.who, root, (wanted * PAGE, PAGE));
    let search = looks.search.as_ref().filter(|(of, _)| of == root).and_then(|(_, text)| find::view(see, &viewer, text));
    let pages = walk.all.div_ceil(PAGE).max(1);
    let page = wanted.min(pages - 1);
    if page != wanted {
        walk = Walk::of(see.model, see.who, root, (page * PAGE, PAGE));
    }
    let row = |row: &Row<'_>| {
        let at = row.folder.inside(&row.entry.name).unwrap_or_else(|| row.folder.clone());
        let (more, problem) = if row.is_open { walk.lacks(see, &at) } else { (None, None) };
        let git = row.entry.ignored.then_some(GitState::Ignored);
        FileRow { path: see.file(&at), name: (*row.entry.name).into(), kind: row.entry.kind, depth: row.depth, expanded: row.is_open, git, more, problem }
    };
    let (more, problem) = walk.lacks(see, root);
    let tree = FileRows { rows: walk.rows.iter().map(row).collect(), pages: pages as u32, loading: walk.folders.iter().any(|it| see.model.workspace.listings.get(it).is_none()), more, problem };
    let found = it.hunts.get(&(viewer, What::Names)).filter(|_| !looks.filter.is_empty());
    let (page, tree) = found.map_or((page, tree), |hunt| filtered(see, root, hunt, wanted));
    Some(FileTreeView {
        root: see.file(root),
        checkouts: checkouts::rows(see, base),
        expanded: walk.open.iter().filter_map(|way| Some(see.file(&root.inside(way)?))).collect(),
        hide_ignored: walk.hides_ignored,
        filter: Line::cleaned(&looks.filter),
        page: page as u32,
        tree,
        changes: vec![],
        loading: false,
        outline: vec![],
        default_branch: None,
        problem: None,
        selected: None,
        diff: None,
        search,
    })
}
/// The files that fit the filter, and which page of them it is.
fn filtered(see: &See<'_>, root: &Place, hunt: &Hunt, wanted: usize) -> (usize, FileRows) {
    let pages = hunt.hits(see).count().div_ceil(PAGE).max(1);
    let page = wanted.min(pages - 1);
    let row = |hit: &Hit| Some(FileRow { path: see.file(&root.inside(&hit.way)?), name: hit.way.clone(), kind: hit.kind, depth: 0, expanded: false, git: None, more: None, problem: None });
    let (more, problem) = hunt.lacks(see);
    (page, FileRows { rows: hunt.hits(see).skip(page * PAGE).take(PAGE).filter_map(row).collect(), pages: pages as u32, loading: !hunt.is_over(), more, problem })
}

// ---- commands

/// The folder that somebody names in a tree, and which tree that is: the one that they see, or else that of the project it is in.
fn named(cx: &Cx<'_>, path: &FileArg) -> Result<(Place, Place), Refusal> {
    let place = cx.place(path, checkouts::usual_base(cx).as_ref())?;
    let reached = reach(cx.model, cx.caller, &place, For::List)?;
    let seen = root(cx.model, cx.caller).map(|(_, root)| root).filter(|root| root.way_to(&place).is_some());
    let root = seen.cloned().or(reached.root.map(|root| root.folder)).unwrap_or_else(|| place.clone());
    Ok((place, root))
}
fn about(cx: &Cx<'_>, path: &FileArg) -> Result<Target, Refusal> {
    let (place, _) = named(cx, path)?;
    reach(cx.model, cx.caller, &place, For::List).map(|it| Target::new(it.at, Is::Thing { started: false, taken_over: false }))
}
impl Handle for FileTreeExpand {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        about(cx, &self.path)
    }
    /// Whether it is a folder says the listing that it stands in, if somebody has seen that. If not, it shows nothing until it is one.
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let (place, root) = named(cx, &self.path)?;
        let way = root.way_to(&place).unwrap_or_default().to_owned();
        if way.is_empty() {
            let refused = || Refusal::new(ErrorCode::BadArguments, "The folder that a tree begins with is always open.");
            return if self.expanded { Ok(Done {}.into()) } else { Err(refused()) };
        }
        let it = &cx.model.workspace;
        let entry = place.folder().and_then(|folder| it.listings.get(&folder)).and_then(|listing| listing.entry(place.name()));
        if self.expanded && entry.is_some_and(|it| it.kind != EntryKind::Folder) {
            return Err(Refusal::new(ErrorCode::WrongKind, format!("{} isn't a folder.", place.name())));
        }
        if self.expanded && entry.is_some_and(|it| it.is_link) && !matches!(cx.caller, Caller::UserHere {}) {
            return Err(Refusal::new(ErrorCode::OutsideProject, format!("{} is a link. Only the user opens it, at this machine.", place.name())));
        }
        opens(cx, &root, &way, self.expanded);
        settle(cx);
        // (whoever opens it wants to see what is there now)
        again(cx, |it| self.expanded && it.at == place);
        Ok(Done {}.into())
    }
}
fn opens(cx: &mut Cx<'_>, root: &Place, way: &str, is_open: bool) {
    let whose = viewer(cx.caller);
    let opened = &mut cx.model.workspace.opened;
    let last = opened.iter().map(|(_, it)| it.at.get()).max().unwrap_or_default();
    let key = (whose.clone(), root.clone());
    let mut folders = opened.get(&key).map_or(vec![], |it| it.folders.clone());
    if folders.iter().any(|it| it == way) == is_open {
        return;
    }
    folders.retain(|it| it != way);
    if is_open {
        folders.push(way.into());
        folders.drain(..folders.len().saturating_sub(FOLDERS_OPEN_MAX));
    }
    if folders.is_empty() {
        opened.remove(&key);
        return;
    }
    opened.insert(key, Opened { folders, at: Count::new(last + 1).unwrap_or(Count::MAX) });
    let trees: BTreeMap<_, _> = opened.iter().filter(|((of, _), _)| *of == whose).map(|(key, it)| (it.at, key.clone())).collect();
    if trees.len() > TREE_ROOTS_MAX {
        opened.remove(trees.values().next().expect("there are some"));
    }
}
impl Handle for FileTreeCollapseAll {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        about(cx, &self.root)
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let (_, root) = named(cx, &self.root)?;
        cx.model.workspace.opened.remove(&(viewer(cx.caller), root));
        settle(cx);
        Ok(Done {}.into())
    }
}
impl Handle for FileTreeHideIgnored {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let hides = &mut cx.model.workspace.hides_ignored;
        if self.hide {
            hides.insert(viewer(cx.caller), ());
        } else {
            hides.remove(&viewer(cx.caller));
        }
        settle(cx);
        Ok(Done {}.into())
    }
}
impl Handle for FileTreePage {
    /// (past the last one is the last one)
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        looks(cx, |it| it.page = self.page);
        Ok(Done {}.into())
    }
}
impl Handle for FileTreeFilter {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        let root = root(cx.model, cx.caller).ok_or_else(no_project)?.1;
        reach(cx.model, cx.caller, root, For::List).map(|it| Target::new(it.at, Is::Thing { started: false, taken_over: false }))
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        looks(cx, |it| (it.page, it.filter) = (0, self.text.as_str().trim().into()));
        Ok(Done {}.into())
    }
}
pub fn no_project() -> Refusal {
    Refusal::new(ErrorCode::NotNow, "No project is chosen.")
}
/// An empty text ends the search.
pub fn searches(cx: &mut Cx<'_>, root: &Place, text: &str) {
    looks(cx, |it| it.search = (!text.is_empty()).then(|| (root.clone(), text.into())));
}
/// What the caller does with the tree that they see now.
fn looks(cx: &mut Cx<'_>, change: impl FnOnce(&mut Looks)) {
    let of = root(cx.model, cx.caller).map(|(_, root)| root.clone());
    let all = &mut cx.model.workspace.looks;
    let mut it = all.get(&viewer(cx.caller)).cloned().unwrap_or_default();
    if it.of != of {
        (it.of, it.page) = (of, 0);
    }
    change(&mut it);
    all.insert(viewer(cx.caller), it);
    settle(cx);
}

/// Every folder that is shown was looked at, or somebody is sent there. (A root that a test has put there by itself doesn't count.)
pub fn check(model: &Model) {
    let it = &model.workspace;
    for who in viewers(model, true).iter().map(caller) {
        let Some((_, root)) = root(model, &who) else { continue };
        let is_known = |folder: &Place| it.listings.get(folder).is_some() || it.sent.get(folder).is_some();
        assert!(!is_known(root) || Walk::of(model, &who, root, (0, 0)).folders.iter().all(is_known), "nobody looks at a folder that is shown");
    }
    assert!(it.opened.iter().all(|(_, it)| (1..=FOLDERS_OPEN_MAX).contains(&it.folders.len())), "too much is open, or nothing");
}
