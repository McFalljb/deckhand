//! The Files tree: which folders are open in it, and the rows that somebody sees.
//!
//! **Three things, and each is kept once.** What a folder has is a fact ([`Listing`]), for all who look there. What is open in a tree is
//! its viewer's, and stays. What they do there now, the filter and the page, goes when they leave.
//! Whoever reads the tree of this machine's window without being there, like a script, is told what they may know, and not what it shows
//! (`roots::tells`).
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
    limits::PATH_BYTES_MAX,
    number::Count,
    text::{FileArg, Line},
    view::{FileRow, FileRows, FileTreeView, ViewName},
};
use serde::{Deserialize, Serialize};

use super::{
    Bounds, For, Reached, Workspace, bounds, checkouts,
    find::{self, Hunt, What},
    listing::{Entry, FOLDER_ROWS_MAX, Listing, Lists, some},
    reach,
    roots::{LEADS_AWAY, is_here, tells, viewer},
};
use crate::{
    engine::{
        Cx, Handle, Outcome, Step, Unasked, UnitNo,
        io::{
            Effect, Outside, Pool, Work,
            files::{Kind, SignIn},
        },
        links::Link,
        on,
    },
    launch,
    limits::{FOLDERS_OPEN_MAX, TREE_ROOTS_MAX},
    model::{Model, place::Place},
    views::{See, see::is_elsewhere},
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
/// What somebody does with their tree now, at this root. At another one only the filter stays.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Looks {
    of: Option<Place>,
    page: u32,
    reveal: Option<Place>,
    filter: String,
    search: String,
}
impl Looks {
    fn at(&mut self, root: Option<&Place>) {
        if self.of.as_ref() != root {
            *self = Self { of: root.cloned(), filter: std::mem::take(&mut self.filter), ..Self::default() };
        }
    }
}
/// Somebody looks for something that is shown, like what is in a folder.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Sent {
    /// `None`: it has yet to begin. (There can be no room.)
    pub began: Option<UnitNo>,
    /// Something changed there since.
    pub again: bool,
}
impl Sent {
    pub fn at(began: UnitNo) -> Self {
        Self { began: Some(began), again: false }
    }
    pub fn waits(self) -> bool {
        self.began.is_none()
    }
    /// (one that is only being sent sees it)
    pub fn again(self, now: UnitNo) -> Self {
        Self { again: self.began.is_some_and(|began| began != now), ..self }
    }
}
const PAGE: usize = 200;
/// Of all folders that are open in a tree. (v1: `FILES_ROWS_MAX`)
const ROWS_MAX: usize = 200_000;

// ---- which folders are shown

pub fn caller(viewer: &Viewer) -> Caller {
    viewer.clone().map_or(Caller::UserHere {}, |device| Caller::UserInBrowser { device })
}
/// Whose trees they are, of those who are at such a link. (Another machine has trees of its own.)
fn viewers(model: &Model, which: impl Fn(&Link, &Caller) -> bool) -> BTreeSet<Viewer> {
    let callers = model.engine.links().filter_map(|(_, link)| link.caller.as_ref().filter(|who| which(link, who)));
    callers.filter(|who| !matches!(who, Caller::UserElsewhere { .. })).map(viewer).collect()
}
fn showing(model: &Model) -> BTreeSet<Viewer> {
    viewers(model, |link, _| link.views.contains(&ViewName::FileTree))
}
/// Whose tree a command changes. Another machine has its own there.
pub fn whose(cx: &Cx<'_>) -> Result<Viewer, Refusal> {
    if viewer(cx.caller).is_none() && !is_here(cx.caller) && cx.model[Workspace].standalone.get(&()).is_some() {
        return Err(no_project());
    }
    let is_theirs = !matches!(cx.caller, Caller::UserElsewhere { .. });
    is_theirs.then(|| viewer(cx.caller)).ok_or_else(|| Refusal::new(ErrorCode::NotNow, "The window of another machine has trees of its own, and none here."))
}
/// The project's folder that somebody chose, and the one that their tree shows for it.
pub fn root<'a>(model: &'a Model, who: &Caller) -> Option<(&'a Place, &'a Place)> {
    if matches!(who, Caller::UserElsewhere { .. }) {
        return None;
    }
    // A script or an agent shares the window's slot, not a second tree of the selected project.
    if viewer(who).is_none()
        && let Some(id) = model[Workspace].standalone.get(&())
    {
        if !is_here(who) {
            return None;
        }
        let root = super::worked_in(model, *id)?;
        return Some((root, root));
    }
    let base = super::folder_of(model, super::selected(model, who)?).ok()?;
    Some((base, super::tree_root(model, who, base)))
}

/// A tree as this reader is told of it, from its root on. It can be somebody else's.
struct Walk<'a> {
    model: &'a Model,
    open: BTreeSet<&'a str>,
    hides_ignored: bool,
    here: bool,
    is_elsewhere: bool,

    rows: Vec<Row<'a>>,
    /// The root, and each folder that is open.
    folders: Vec<Went<'a>>,
}
struct Went<'a> {
    at: Place,
    /// `None`: nobody has looked yet.
    listing: Option<&'a Listing>,
    /// It isn't gone into: it really is somewhere else.
    leads_away: bool,
    /// So many in it aren't among the rows.
    more: usize,
}
struct Row<'a> {
    /// Which of the folders it is in, and if it is an open one, which of them it is.
    folder: usize,
    open: Option<usize>,
    entry: &'a Entry,
    depth: u32,
}
impl<'a> Walk<'a> {
    fn of(model: &'a Model, who: &Caller, root: &Place) -> Self {
        let (it, viewer) = (&model[Workspace], viewer(who));
        let open = it.opened.get(&(viewer.clone(), root.clone())).map_or(&[][..], |it| &it.folders);
        let hides_ignored = it.hides_ignored.get(&viewer).is_some();
        let open = open.iter().map(String::as_str).collect();
        let mut walk = Self { model, open, hides_ignored, here: is_here(who), is_elsewhere: is_elsewhere(who), rows: vec![], folders: vec![] };
        walk.walks(root.clone(), "", 0);
        walk
    }
    /// Which of the folders this one is.
    fn walks(&mut self, at: Place, way: &str, depth: u32) -> usize {
        let listing = self.model[Workspace].listings.get(&at).map(|it| &**it);
        let real = listing.and_then(|it| it.real.as_ref()).unwrap_or(&at);
        let (this, leads_away) = (self.folders.len(), !tells(self.here, &at, real, SignIn::No));
        // (what stands for a root is longer than some paths to it)
        let room = PATH_BYTES_MAX.saturating_sub(1 + at.path().as_os_str().len().max(if self.is_elsewhere { 34 + way.len() } else { 0 }));
        self.folders.push(Went { at, listing, leads_away, more: 0 });
        let Some(listing) = listing.filter(|_| !leads_away) else { return this };
        let (here, hides) = (self.here, self.hides_ignored);
        let told = listing.entries.iter().filter(|it| !(hides && it.ignored) && tells(here, &listing.at, &listing.at, it.sign_in));
        let mut shown = 0;
        for entry in told {
            if shown == FOLDER_ROWS_MAX || self.rows.len() == ROWS_MAX || entry.name.len() > room {
                self.folders[this].more += 1;
                continue;
            }
            shown += 1;
            let row = self.rows.len();
            self.rows.push(Row { folder: this, open: None, entry, depth });
            if entry.kind != EntryKind::Folder || !entry.is_text || self.open.is_empty() {
                continue;
            }
            let way = if way.is_empty() { entry.name.to_string() } else { format!("{way}/{}", entry.name) };
            if self.open.contains(&*way) && (here || !entry.is_link) {
                let it = self.walks(listing.at.inside(&entry.name).expect("there is room"), &way, depth + 1);
                self.rows[row].open = Some(it).filter(|it| !self.folders[*it].leads_away);
            }
        }
        this
    }
}
/// Every folder that is open in a tree that somebody shows. (One that became a link since is looked at still: it can be a folder again.)
pub fn shown(model: &Model) -> BTreeSet<Place> {
    let who = showing(model).into_iter().map(|viewer| caller(&viewer));
    who.filter_map(|who| Some(Walk::of(model, &who, root(model, &who)?.1).folders)).flatten().map(|it| it.at).collect()
}

// ---- looking at them

/// What is shown can be another now.
pub fn settle(cx: &mut Cx<'_>) {
    let shown = shown(cx.model);
    cx.watches(super::watched(cx.model));
    // (a browser names a folder by what stands for it)
    for who in showing(cx.model).iter().filter(|viewer| viewer.is_some()).map(caller).collect::<Vec<_>>() {
        if let Some((base, root)) = root(cx.model, &who).map(|(base, root)| (base.clone(), root.clone())) {
            checkouts::told(cx.model, &who, &base).into_iter().chain([root]).for_each(|folder| cx.show_folder(&folder));
        }
    }
    // (a script can look at the window's tree, and keeps nothing of it alive)
    let here = viewers(cx.model, |_, who| who.is_user());
    let roots: BTreeMap<_, _> = here.into_iter().map(|viewer| (viewer.clone(), root(cx.model, &caller(&viewer)).map(|(_, root)| root.clone()))).collect();
    let it = &mut cx.model[Workspace];
    it.looks.remove_each(|viewer, _| !roots.contains_key(viewer));
    it.looks.change_each(|viewer, looks| looks.at(roots[viewer].as_ref()));
    it.listings.remove_each(|folder, _| !shown.contains(folder));
    it.sent.remove_each(|folder, _| !shown.contains(folder));
    for folder in shown {
        if it.listings.get(&folder).is_none() && it.sent.get(&folder).is_none() {
            it.sent.insert(folder, Sent::default());
        }
    }
    begin(cx);
    let of = |viewer: Viewer| {
        let looks = cx.model[Workspace].looks.get(&viewer)?;
        let root = looks.of.as_ref()?;
        let wanted = [(What::Names, &looks.filter), (What::Texts, &looks.search)].into_iter().filter(|(_, text)| !text.is_empty());
        Some(wanted.map(|(what, text)| ((viewer.clone(), what), (root.clone(), text.clone()))).collect::<Vec<_>>())
    };
    let wanted = showing(cx.model).into_iter().filter_map(of).flatten().collect();
    find::settle(cx, wanted);
}
/// Looks again at those of the folders that are shown, also where somebody looks for the first time just now.
pub fn again(cx: &mut Cx<'_>, which: impl Fn(&Place) -> bool) {
    let now = cx.unit();
    let it = &mut cx.model[Workspace];
    let which: BTreeSet<_> = it.listings.iter().map(|(at, _)| at).chain(it.sent.iter().map(|(at, _)| at)).filter(|at| which(at)).cloned().collect();
    for folder in which {
        let sent = it.sent.get(&folder).copied().unwrap_or_default();
        it.sent.insert(folder, sent.again(now));
    }
    begin(cx);
}
/// (without room it is wanted still)
pub fn begin(cx: &mut Cx<'_>) {
    find::begin(cx);
    let folders: Vec<_> = cx.model[Workspace].sent.iter().filter(|(_, sent)| sent.waits()).map(|(folder, _)| folder.clone()).collect();
    if folders.is_empty() {
        return;
    }
    let (began, git) = (cx.unit(), launch::git(cx).ok());
    if cx.begin(on::work(Lists { folders: folders.clone(), git, bounds: None }), Listed { folders: folders.clone(), began }).is_ok() {
        for folder in folders {
            cx.model[Workspace].sent.insert(folder, Sent::at(began));
        }
    }
}
pub fn next(it: &super::Workspace) -> Option<Moment> {
    (it.sent.iter().any(|(_, sent)| sent.waits()) || find::waits(it)).then_some(Moment(0))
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
        let it = &mut cx.model[Workspace];
        let mut others = vec![];
        for (folder, saw) in came {
            // (nobody has it open any more, or somebody has again since, and another look is on its way)
            let Some(sent) = it.sent.get(&folder).filter(|sent| sent.began == Some(self.began)).cloned() else { continue };
            let before = it.listings.get(&folder).map(|it| &**it);
            let now = saw.unwrap_or_else(|why| Listing::failed(folder.clone(), before, &why));
            if before.is_some_and(|before| before.rules != now.rules) {
                others.push(folder.clone());
            }
            if before != Some(&now) {
                it.listings.insert(folder.clone(), Arc::new(now));
            }
            if sent.again {
                it.sent.insert(folder, Sent::default());
            } else {
                it.sent.remove(&folder);
            }
        }
        settle(cx);
        if !others.is_empty() {
            again(cx, |it| others.iter().any(|folder| folder != it && folder.way_to(it).is_some()));
        }
        Ok(Done {}.into())
    }
}
impl Unasked for Listed {
    fn still(&self, cx: &Cx<'_>) -> bool {
        self.folders.iter().any(|folder| cx.model[Workspace].sent.get(folder).is_some_and(|sent| sent.began == Some(self.began)))
    }
}

// ---- the view

pub fn view(see: &See<'_>) -> Option<FileTreeView> {
    let (base, root) = root(see.model, see.who)?;
    reach(see.model, see.who, root, For::List).ok()?;
    let (it, viewer) = (&see.model[Workspace], viewer(see.who));
    let looks = it.looks.get(&viewer).cloned().unwrap_or_default();
    let walk = Walk::of(see.model, see.who, root);
    let found = it.hunts.get(&(viewer.clone(), What::Names)).filter(|_| !looks.filter.is_empty() && !walk.folders[0].leads_away);
    // The page is known only once the listings have come back.
    let revealed = looks.reveal.as_ref().and_then(|file| {
        let folder = file.folder()?;
        walk.rows.iter().position(|row| walk.folders[row.folder].at == folder && &*row.entry.name == file.name())
    });
    let page = revealed.map_or(looks.page, |index| (index / PAGE) as u32);
    let (page, tree) = found.map_or_else(|| rows(see, &walk, page), |hunt| filtered(see, root, hunt, looks.page));
    Some(FileTreeView {
        root: see.file(root),
        checkouts: checkouts::rows(see, base),
        expanded: walk.folders[1..].iter().filter(|it| !it.leads_away).filter_map(|it| see.file_of(&it.at)).collect(),
        hide_ignored: walk.hides_ignored,
        filter: Line::cleaned(&looks.filter),
        page,
        tree,
        changes: vec![],
        loading: false,
        outline: vec![],
        default_branch: None,
        problem: None,
        selected: None,
        diff: None,
        search: find::view(see, &viewer),
    })
}
/// Which page of so many rows is seen, how many there are, and what is on it. Past the last one is the last one.
fn paged<T>(rows: &[T], wanted: u32) -> (u32, u32, &[T]) {
    let pages = rows.len().div_ceil(PAGE).max(1);
    let page = (wanted as usize).min(pages - 1);
    (page as u32, pages as u32, &rows[page * PAGE..rows.len().min((page + 1) * PAGE)])
}
fn rows(see: &See<'_>, walk: &Walk<'_>, wanted: u32) -> (u32, FileRows) {
    let lacks = |it: &Went<'_>| {
        let away = || it.leads_away.then(|| Line::cleaned(LEADS_AWAY));
        (some(it.more), it.listing.and_then(|it| it.problem.as_ref()).map(|why| see.line(why)).filter(|_| !it.leads_away).or_else(away))
    };
    let row = |row: &Row<'_>| {
        let path = walk.folders[row.folder].at.inside(&row.entry.name).filter(|_| row.entry.is_text).and_then(|at| see.file_of(&at));
        let (more, problem) = row.open.map_or((None, None), |it| lacks(&walk.folders[it]));
        let git = row.entry.ignored.then_some(GitState::Ignored);
        FileRow { path, name: (*row.entry.name).into(), kind: row.entry.kind, depth: row.depth, expanded: row.open.is_some(), git, more, problem }
    };
    let (more, problem) = lacks(&walk.folders[0]);
    let loading = walk.folders.iter().any(|it| it.listing.is_none());
    let (page, pages, rows) = paged(&walk.rows, wanted);
    (page, FileRows { rows: rows.iter().map(row).collect(), pages, loading, more, problem })
}
/// The files that fit the filter, and which page of them it is.
fn filtered(see: &See<'_>, root: &Place, hunt: &Hunt, wanted: u32) -> (u32, FileRows) {
    let (hits, problem) = hunt.found.told(see);
    let mut rows: Vec<_> = hits.iter().filter_map(|hit| Some((see.file_of(&root.inside(&hit.way)?)?, hit))).collect();
    rows.truncate(find::FOUND_MAX);
    let more = some(hits.len() - rows.len());
    let row = |(path, hit): &(FileArg, &&find::Hit)| FileRow { path: Some(path.clone()), name: hit.way.clone(), kind: hit.kind, depth: 0, expanded: false, git: None, more: None, problem: None };
    let (page, pages, rows) = paged(&rows, wanted);
    (page, FileRows { rows: rows.iter().map(row).collect(), pages, loading: !hunt.is_over(), more, problem })
}

// ---- commands

/// The folder that somebody names in a tree, and the root of that tree: the one that they see, or else that of the project it is in.
fn named(cx: &Cx<'_>, path: &FileArg) -> Result<(Reached, Place, Place), Refusal> {
    whose(cx)?;
    let place = cx.place(path, checkouts::usual_base(cx).as_ref())?;
    let reached = reach(cx.model, cx.caller, &place, For::List)?;
    let seen = root(cx.model, cx.caller).map(|(_, root)| root).filter(|root| root.way_to(&place).is_some());
    let root = seen.or(reached.root.as_ref().map(|root| &root.folder)).unwrap_or(&place).clone();
    Ok((reached, place, root))
}
fn about(cx: &Cx<'_>, path: &FileArg) -> Result<Target, Refusal> {
    named(cx, path).map(|(it, ..)| Target::new(it.at, Is::Thing { started: false, taken_over: false }))
}
impl Handle<Workspace> for FileTreeExpand {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        about(cx, &self.path)
    }
    /// For whoever sits here, the listing that it stands in says whether it is a folder, if somebody has seen that. If not, it shows
    /// nothing until it is one. For everybody else somebody looks first where all of the way there really leads.
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let (_, place, root) = named(cx, &self.path)?;
        if place == root {
            let refused = || Refusal::new(ErrorCode::BadArguments, "The folder that a tree begins with is always open.");
            return if self.expanded { Ok(Done {}.into()) } else { Err(refused()) };
        }
        if self.expanded && cx.see().file_of(&place).is_none() {
            return Err(Refusal::new(ErrorCode::BadArguments, format!("The path to {} is too long to be named from elsewhere.", place.name())));
        }
        if self.expanded && !is_here(cx.caller) {
            let opens = Opens { bounds: bounds(cx.model, cx.caller, &place, For::List)?, root, place };
            return cx.wait(on::work(opens.clone()), opens);
        }
        let listing = place.folder().and_then(|folder| cx.model[Workspace].listings.get(&folder));
        if self.expanded && listing.and_then(|it| it.entry(place.name())).is_some_and(|it| it.kind != EntryKind::Folder) {
            return Err(no_folder(&place));
        }
        opens(cx, &root, &place, self.expanded)
    }
}
fn no_folder(place: &Place) -> Refusal {
    Refusal::new(ErrorCode::WrongKind, format!("{} isn't a folder.", place.name()))
}
/// Somebody else opens a folder in a tree, once a worker has seen that it really is one there.
#[derive(Debug, Clone, PartialEq)]
struct Opens {
    bounds: Bounds,
    root: Place,
    place: Place,
}
impl Work for Opens {
    type Made = ();
    const POOL: Pool = Pool::Files;
    const EFFECT: Effect = Effect::Looks;
    const AT_MOST: Duration = Duration::from_secs(20);
    fn work(self, outside: &mut dyn Outside) -> Result<(), Refusal> {
        let (found, _) = self.bounds.look_in_tree(outside.files())?;
        found.is.filter(|it| it.kind == Kind::Folder).map(drop).ok_or_else(|| no_folder(&self.place))
    }
}
impl Step for Opens {
    type Came = ();
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<(), Refusal>) -> Outcome<Done> {
        came?;
        opens(cx, &self.root, &self.place, true)
    }
}
/// In the caller's tree with this root, or closes it.
fn opens(cx: &mut Cx<'_>, root: &Place, place: &Place, is_open: bool) -> Outcome<Done> {
    let way = root.way_to(place).expect("it is in there");
    folders(cx, root, &[way], is_open);
    settle(cx);
    // (whoever opens it wants to see what is there now)
    again(cx, |it| is_open && it == place);
    Ok(Done {}.into())
}
/// Open the ancestors together, after the caller has checked the file on disk.
pub fn reveal(cx: &mut Cx<'_>, file: Place) -> Outcome<Done> {
    let root = root(cx.model, cx.caller).ok_or_else(no_project)?.1.clone();
    let way = root.way_to(&file).ok_or_else(|| Refusal::new(ErrorCode::OutsideProject, "This isn't in the tree that is shown."))?;
    let parents: Vec<_> = way.match_indices('/').map(|(at, _)| &way[..at]).collect();
    if parents.len() > FOLDERS_OPEN_MAX {
        return Err(Refusal::new(ErrorCode::TooLarge, "The file is too deep in this tree."));
    }
    folders(cx, &root, &parents, true);
    looks(cx, |it| {
        it.filter.clear();
        it.reveal = Some(file);
        it.page = 0;
    })
}
fn folders(cx: &mut Cx<'_>, root: &Place, ways: &[&str], is_open: bool) {
    let whose = viewer(cx.caller);
    let opened = &mut cx.model[Workspace].opened;
    let last = opened.iter().map(|(_, it)| it.at.get()).max().unwrap_or_default();
    let key = (whose.clone(), root.clone());
    let mut folders = opened.get(&key).map_or(vec![], |it| it.folders.clone());
    if ways.iter().any(|way| folders.iter().any(|it| it == way) != is_open) {
        folders.retain(|it| !ways.contains(&it.as_str()));
        if is_open {
            folders.extend(ways.iter().map(|way| (*way).to_owned()));
        }
        folders.drain(..folders.len().saturating_sub(FOLDERS_OPEN_MAX));
        if folders.is_empty() {
            opened.remove(&key);
        } else {
            opened.insert(key, Opened { folders, at: Count::new(last + 1).unwrap_or(Count::MAX) });
        }
        let trees: BTreeMap<_, _> = opened.iter().filter(|((of, _), _)| *of == whose).map(|(key, it)| (it.at, key.clone())).collect();
        if trees.len() > TREE_ROOTS_MAX {
            opened.remove(trees.values().next().expect("there are some"));
        }
    }
}
impl Handle<Workspace> for FileTreeCollapseAll {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        about(cx, &self.root)
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let (.., root) = named(cx, &self.root)?;
        cx.model[Workspace].opened.remove(&(viewer(cx.caller), root));
        settle(cx);
        Ok(Done {}.into())
    }
}
impl Handle<Workspace> for FileTreeHideIgnored {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let (whose, hides) = (whose(cx)?, &mut cx.model[Workspace].hides_ignored);
        if self.hide {
            hides.insert(whose, ());
        } else {
            hides.remove(&whose);
        }
        settle(cx);
        Ok(Done {}.into())
    }
}
impl Handle<Workspace> for FileTreePage {
    /// (past the last one is the last one)
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        if self.page as usize > ROWS_MAX / PAGE {
            return Err(Refusal::new(ErrorCode::BadArguments, "No tree has so many pages."));
        }
        looks(cx, |it| it.page = self.page)
    }
}
impl Handle<Workspace> for FileTreeFilter {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        let root = root(cx.model, cx.caller).ok_or_else(no_project)?.1;
        reach(cx.model, cx.caller, root, For::List).map(|it| Target::new(it.at, Is::Thing { started: false, taken_over: false }))
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        looks(cx, |it| (it.page, it.filter) = (0, self.text.as_str().trim().into()))
    }
}
pub fn no_project() -> Refusal {
    Refusal::new(ErrorCode::NotNow, "No project is chosen.")
}
/// An empty text ends the search.
pub fn searches(cx: &mut Cx<'_>, text: &str) -> Outcome<Done> {
    looks(cx, |it| it.search = text.into())
}
/// What the caller does with the tree that they see now.
fn looks(cx: &mut Cx<'_>, change: impl FnOnce(&mut Looks)) -> Outcome<Done> {
    let whose = whose(cx)?;
    let root = root(cx.model, cx.caller).map(|(_, root)| root.clone());
    let all = &mut cx.model[Workspace].looks;
    let mut it = all.get(&whose).cloned().unwrap_or_default();
    it.at(root.as_ref());
    it.reveal = None;
    change(&mut it);
    all.insert(whose, it);
    settle(cx);
    Ok(Done {}.into())
}

/// Every folder that is shown was looked at, or somebody is sent there. (A root that a test has put there by itself doesn't count.)
pub fn check(model: &Model) {
    let it = &model[Workspace];
    for who in showing(model).iter().map(caller) {
        let Some((_, root)) = root(model, &who) else { continue };
        let is_known = |folder: &Place| it.listings.get(folder).is_some() || it.sent.get(folder).is_some();
        assert!(!is_known(root) || Walk::of(model, &who, root).folders.iter().all(|it| is_known(&it.at)), "nobody looks at a folder that is shown");
    }
    assert!(it.looks.iter().all(|(viewer, it)| it.of.as_ref() == root(model, &caller(viewer)).map(|(_, root)| root)), "somebody does something with a tree that they don't see");
    assert!(it.opened.iter().all(|(_, it)| (1..=FOLDERS_OPEN_MAX).contains(&it.folders.len())), "too much is open, or nothing");
}

/// Stages a checkout root override for the local window offline without starting workers.
pub fn brings_tree_root(cx: &mut Cx<'_>, base: Place, folder: Place) -> Result<(), Refusal> {
    if base == folder {
        return Err(Refusal::new(ErrorCode::BadArguments, "A tree root must differ from its base folder."));
    }
    let it = &mut cx.model[Workspace];
    if it.trees.has_unread() {
        return Err(Refusal::new(ErrorCode::CoreOutdated, "Stored tree roots cannot be read."));
    }
    for place in [&base, &folder] {
        if it.is_where_chats_run(place) {
            return Err(Refusal::new(ErrorCode::WrongKind, "Chats run in that folder."));
        }
        if it.own.iter().any(|((of, own), ())| *of == super::Held::Account && (own.way_to(place).is_some() || place.way_to(own).is_some())) {
            return Err(Refusal::new(ErrorCode::NoAccess, "That folder belongs to a harness account."));
        }
    }
    let key = (None, base);
    let local_count = it.trees.iter().filter(|((viewer, _), _)| viewer.is_none()).count();
    if it.trees.get(&key).is_none() && local_count >= TREE_ROOTS_MAX {
        return Err(Refusal::new(ErrorCode::TooLarge, format!("At most {TREE_ROOTS_MAX} tree roots are kept.")));
    }
    let next = it.trees.iter().filter(|((viewer, _), _)| viewer.is_none()).map(|(_, s)| s.at.get()).max().unwrap_or_default() + 1;
    it.trees.insert(key, super::Shown { folder, at: Count::new(next).unwrap_or(Count::MAX) });
    Ok(())
}

/// Stages expanded relative subdirectories for a tree root in the local window offline.
pub fn brings_opened(cx: &mut Cx<'_>, root: Place, folders: Vec<String>) -> Result<(), Refusal> {
    if folders.is_empty() {
        return Err(Refusal::new(ErrorCode::BadArguments, "Give at least one relative folder to expand."));
    }
    if folders.len() > FOLDERS_OPEN_MAX {
        return Err(Refusal::new(ErrorCode::TooLarge, format!("At most {FOLDERS_OPEN_MAX} folders can be open in one tree.")));
    }
    let mut seen = BTreeSet::new();
    for way in &folders {
        if way.is_empty()
            || way.starts_with('/')
            || way.ends_with('/')
            || way.split('/').any(|part| part.is_empty() || part == "." || part == ".." || part.eq_ignore_ascii_case(".git"))
            || root.inside(way).is_none()
            || !seen.insert(way.as_str())
        {
            return Err(Refusal::new(ErrorCode::BadArguments, format!("Invalid relative folder path: {way}")));
        }
    }
    let it = &mut cx.model[Workspace];
    if it.opened.has_unread() {
        return Err(Refusal::new(ErrorCode::CoreOutdated, "Stored expanded folders cannot be read."));
    }
    if it.own.iter().any(|((of, own), ())| *of == super::Held::Account && (own.way_to(&root).is_some() || root.way_to(own).is_some())) {
        return Err(Refusal::new(ErrorCode::NoAccess, "That folder belongs to a harness account."));
    }
    let key = (None, root);
    let local_count = it.opened.iter().filter(|((viewer, _), _)| viewer.is_none()).count();
    if it.opened.get(&key).is_none() && local_count >= TREE_ROOTS_MAX {
        return Err(Refusal::new(ErrorCode::TooLarge, format!("At most {TREE_ROOTS_MAX} expanded trees are kept.")));
    }
    let next = it.opened.iter().filter(|((viewer, _), _)| viewer.is_none()).map(|(_, o)| o.at.get()).max().unwrap_or_default() + 1;
    it.opened.insert(key, Opened { folders, at: Count::new(next).unwrap_or(Count::MAX) });
    Ok(())
}

/// Stages whether the local window's file tree hides gitignored entries offline.
pub fn brings_hides_ignored(cx: &mut Cx<'_>, hide: bool) {
    let hides = &mut cx.model[Workspace].hides_ignored;
    if hide {
        hides.insert(None, ());
    } else {
        hides.remove(&None);
    }
}

/// Whether this viewer hides gitignored entries in the file tree.
pub fn hides_ignored(model: &Model, who: &Caller) -> bool {
    model[Workspace].hides_ignored.get(&viewer(who)).is_some()
}

/// Relative folders expanded in this viewer's tree rooted at `root`.
pub fn opened_folders<'a>(model: &'a Model, who: &Caller, root: &Place) -> &'a [String] {
    model[Workspace].opened.get(&(viewer(who), root.clone())).map_or(&[], |opened| &opened.folders)
}

/// All stored checkout roots for this viewer, keyed by base folder, with their recency counters.
pub fn stored_tree_roots(model: &Model, who: &Caller) -> BTreeMap<Place, (Place, u64)> {
    let who = viewer(who);
    model[Workspace].trees.iter().filter(|((v, _), _)| *v == who).map(|((_, base), shown)| (base.clone(), (shown.folder.clone(), shown.at.get()))).collect()
}

/// All stored expanded folder lists for this viewer, keyed by tree root, with their recency counters.
pub fn stored_opened(model: &Model, who: &Caller) -> BTreeMap<Place, (Vec<String>, u64)> {
    let who = viewer(who);
    model[Workspace].opened.iter().filter(|((v, _), _)| *v == who).map(|((_, root), opened)| (root.clone(), (opened.folders.clone(), opened.at.get()))).collect()
}

/// Expanded folders keep their relative places under a renamed folder, for every viewer.
pub fn moved(cx: &mut Cx<'_>, from: &Place, to: &Place) {
    let opened = &mut cx.model[Workspace].opened;
    opened.change_each(|(_, root), it| {
        it.folders.retain_mut(|way| {
            let Some(old) = root.inside(way) else { return false };
            let Some(rest) = from.way_to(&old) else { return true };
            let Some(new) = to.inside(rest) else { return false };
            let Some(relative) = root.way_to(&new) else { return false };
            *way = relative.into();
            true
        });
    });
    opened.remove_each(|_, it| it.folders.is_empty());
    settle(cx);
}
