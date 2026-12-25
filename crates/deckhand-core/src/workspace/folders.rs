//! What a worker saw where somebody named a folder or a repository.
//!
//! **What was seen is one value** ([`Found`]): when the worker was sent, and for each thing that it was asked about whether that is here,
//! gone (the folder that it would be in was read, and it isn't in it), or unknown, and why. [`note`] is the only one who takes it in:
//! - Only what is gone takes anything away. Of what is unknown, the last that is known stays, and nobody gets anywhere by it.
//! - What was seen earlier never takes the place of what was seen later.
//!
//! A worker that came too late, or not at all, saw nothing: all that it was asked about is unknown.

use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};

use deckhand_holder_wire::Moment;
use deckhand_protocol::{
    command::desk::{Done, ProjectRescan, WorkspaceForget},
    error::{ErrorCode, Refusal},
    number::Count,
    text::Line,
    view::RecentFolder,
};

use super::{Held, Looked, Reading, Seen, Workspace, checkouts, git, projects, unsaved_in};
use crate::{
    engine::{
        Cx, Handle, Outcome, Step, Unasked, UnitNo, Warning,
        io::{
            Effect, Outside, Pool, Work,
            files::{Files, Id, Kind, Last, SignIn},
        },
        on,
    },
    limits::RECENT_FOLDERS_MAX,
    model::place::Place,
    tables::ABOVE_FOLDERS,
    views::See,
};

/// Looks at folders, and at what repositories have on record. Nothing in them is read but git's own files. What it finds are facts for
/// the core: whoever is told of them gets at the real place, too.
#[derive(Debug, Clone, PartialEq)]
pub struct Looks {
    pub folders: BTreeSet<Place>,
    pub repositories: BTreeSet<Place>,
    began: UnitNo,
}
pub struct Found {
    began: UnitNo,
    folders: BTreeMap<Place, Result<There, Refusal>>,
    repositories: BTreeMap<Place, Result<Option<git::Repository>, Refusal>>,
}
#[derive(Debug, Clone, PartialEq)]
pub struct There {
    pub real: Place,
    /// `None`: it is gone.
    pub is: Option<(Id, Kind)>,
    /// It is private to an agent.
    pub guarded: bool,
    git: Result<Git, Refusal>,
}
/// What git's own files say of a folder.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Git {
    /// It has a `.git` itself.
    pub top: bool,
    /// The top of the checkout that it is in, and the repository of that.
    pub of: Option<(Place, Place)>,
}
impl There {
    /// The very folder, if it is one.
    pub fn folder(&self) -> Option<Id> {
        self.is.filter(|(_, kind)| *kind == Kind::Folder).map(|(id, _)| id)
    }
    fn at(files: &mut dyn Files, folder: &Place) -> Result<Self, Refusal> {
        let mut found = files.at(folder, Last::Followed)?;
        // (a link that leads to nothing is still one: what is gone is the folder that it names)
        for _ in 0..LINKS_MAX {
            let link = if found.is.is_none() { files.at(&found.real, Last::Itself)?.is.and_then(|is| is.link) } else { None };
            let to = link.as_ref().and_then(|link| git::from(&found.real.folder()?, link.to_str()?));
            let Some(to) = to else { break };
            found = files.at(&to, Last::Followed)?;
        }
        let mut there = Self { real: found.real, is: found.is.as_ref().map(|is| (is.id, is.kind)), guarded: false, git: Ok(Git::default()) };
        if there.folder().is_some() {
            there.guarded = found.is.is_some_and(|is| is.sign_in == SignIn::Is);
            let top = there.real.inside(".git").map_or(Ok(false), |git| files.at(&git, Last::Itself).map(|git| git.is.is_some()));
            there.git = top.and_then(|top| Ok(Git { top, of: git::belongs(files, &there.real)? }));
        }
        Ok(there)
    }
}
/// As many as a system follows.
const LINKS_MAX: usize = 32;

impl Looks {
    pub fn at(cx: &Cx<'_>, folders: BTreeSet<Place>, repositories: BTreeSet<Place>) -> Self {
        Self { folders, repositories, began: cx.unit() }
    }
    /// What is seen by a worker that never came, or whose word couldn't be kept.
    fn nothing(self, why: &Refusal) -> Found {
        let folders = self.folders.into_iter().map(|it| (it, Err(why.clone()))).collect();
        Found { began: self.began, folders, repositories: self.repositories.into_iter().map(|it| (it, Err(why.clone()))).collect() }
    }
}
impl Work for Looks {
    type Made = Found;
    const POOL: Pool = Pool::Files;
    const EFFECT: Effect = Effect::Looks;
    const AT_MOST: Duration = Duration::from_secs(60);
    /// (If it has to end, it tells what it has.)
    fn work(self, outside: &mut dyn Outside) -> Result<Found, Refusal> {
        fn look<T>(outside: &mut dyn Outside, at: &Place, look: impl Fn(&mut dyn Files, &Place) -> Result<T, Refusal>) -> Result<T, Refusal> {
            if outside.cancelled() { Err(Refusal::new(ErrorCode::Cancelled, "There was no time to look.")) } else { look(outside.files(), at) }
        }
        let folders = self.folders.into_iter().map(|at| (at.clone(), look(outside, &at, There::at))).collect();
        let repositories = self.repositories.into_iter().map(|at| (at.clone(), look(outside, &at, git::read))).collect();
        Ok(Found { began: self.began, folders, repositories })
    }
}
impl Found {
    /// What is at the only folder that was asked about.
    pub fn one(&self) -> Result<There, Refusal> {
        self.folders.values().next().expect("one was asked about").clone()
    }
    /// The folders that are here, if nobody has seen anything newer of their places.
    pub fn here(&self, it: &Workspace) -> impl Iterator<Item = (Id, &Place)> {
        let is_newest = |at: &Place| it.looked(at).is_some_and(|known| known.at == self.began);
        self.folders.values().filter_map(|it| it.as_ref().ok()).filter_map(|it| Some((it.folder()?, &it.real))).filter(move |(_, at)| is_newest(at))
    }
    /// It had to end before it was through.
    fn is_cut(&self) -> bool {
        let is_cut = |why: Option<&Refusal>| why.is_some_and(|why| why.code() == ErrorCode::Cancelled);
        self.folders.values().any(|it| is_cut(it.as_ref().err())) || self.repositories.values().any(|it| is_cut(it.as_ref().err()))
    }
}

/// Takes in what a worker saw.
pub fn note(cx: &mut Cx<'_>, found: &Found) {
    // (first: what was found just now can be about to become a project)
    forget_facts(cx);
    let began = found.began;
    let it = &mut cx.model.workspace;
    for (asked, saw) in &found.folders {
        let is_newer = |it: &Workspace, at: &Place| it.looked.get(at).is_some_and(|known| known.at > began);
        if is_newer(it, asked) || it.names.get(asked).is_some_and(|(_, at)| *at > began) {
            continue;
        }
        let Ok(there) = saw else {
            let real = it.names.get(asked).map_or_else(|| asked.clone(), |(real, _)| real.clone());
            if let Some(known) = it.looked.change(&real).filter(|known| known.at <= began) {
                (known.sure, known.at) = (false, began);
            }
            continue;
        };
        if *asked == there.real {
            it.names.remove(asked);
        } else {
            it.names.insert(asked.clone(), (there.real.clone(), began));
            // (a link has its place now)
            if let Some(known) = it.looked.change(asked) {
                *known = Looked { is: None, git: Git::default(), sure: true, at: began };
            }
        }
        if is_newer(it, &there.real) {
            continue;
        }
        let known = || it.looked.get(&there.real).filter(|known| known.is == there.folder()).map(|known| known.git.clone());
        let git = there.git.clone().unwrap_or_else(|_| known().unwrap_or_default());
        if let Some((_, common)) = &git.of
            && it.repositories.get(common).is_none()
        {
            it.repositories.insert(common.clone(), checkouts::Known::wanted());
        }
        it.looked.insert(there.real.clone(), Looked { is: there.folder(), git, sure: there.git.is_ok(), at: began });
    }
    for (common, saw) in &found.repositories {
        if let Some(known) = it.repositories.change(common) {
            known.sees(saw, began);
        }
    }
    projects::came_back(cx);
    checkouts::drop_lost(cx);
    checkouts::begin(cx);
}
/// What nobody needs any more: of folders that are no project's, no session's, and none that was opened lately.
fn forget_facts(cx: &mut Cx<'_>) {
    /// More than that, and those go that nobody has. (v1: `WT_WHERE_MAX`)
    const MORE: usize = 256;
    let it = &cx.model.workspace;
    if it.looked.len() <= it.projects.len() + it.open.len() + it.recent.len() + MORE {
        return;
    }
    let had = known(&cx.model.workspace);
    let it = &mut cx.model.workspace;
    it.looked.remove_each(|folder, _| !had.contains(folder));
    it.names.remove_each(|_, (real, _)| !had.contains(real));
    let used: BTreeSet<Place> = it.looked.iter().filter_map(|(_, it)| it.git.of.as_ref().map(|(_, common)| common.clone())).collect();
    it.repositories.remove_each(|common, _| !used.contains(common));
}
/// Every folder that something is known of for good, or as long as a session is open.
fn known(it: &Workspace) -> BTreeSet<Place> {
    let projects = it.projects.iter().map(|(_, it)| it.folder.clone());
    projects.chain(it.open.iter().map(|(_, it)| it.folder.clone())).chain(it.recent.iter().map(|(folder, _)| folder.clone())).collect()
}

/// Begins to look at this folder. What is found is a fact, and whoever waits for it goes on.
pub fn look_at(cx: &mut Cx<'_>, folder: &Place) -> Result<(), Refusal> {
    begin(cx, Looks::at(cx, BTreeSet::from([folder.clone()]), BTreeSet::new()))
}
pub fn begin(cx: &mut Cx<'_>, looks: Looks) -> Result<(), Refusal> {
    cx.begin(on::work(looks.clone()), LooksAt(looks))
}
#[derive(Debug, Clone, PartialEq)]
struct LooksAt(Looks);
impl Step for LooksAt {
    type Came = Found;
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Found, Refusal>) -> Outcome<Done> {
        let found = came.unwrap_or_else(|why| self.0.clone().nothing(&why));
        note(cx, &found);
        checkouts::is_over(cx, &self.0);
        Ok(Done {}.into())
    }
}
impl Unasked for LooksAt {
    fn still(&self, _: &Cx<'_>) -> bool {
        true
    }
}

// ---- all of them, and the conversations

/// How long between two looks at everything that nobody asked for. (v1: `RESCAN_ON_ACTIVE`)
const BETWEEN: Duration = Duration::from_secs(3 * 60);
/// For a look at everything. Reading the conversations comes before it.
const SCAN_WAIT: Duration = Duration::from_secs(120);

#[derive(Debug, Clone, PartialEq)]
pub struct Scan {
    reading: Reading,
    at: Moment,
    /// Until it is over.
    running: bool,
}

/// Begins to look at everything again, if nobody does just now. Which reading of the conversations that is. `None`: nobody can read them,
/// and there is no folder to look at. Then no worker is sent.
fn scans(cx: &mut Cx<'_>) -> Result<Option<Reading>, Refusal> {
    let now = cx.now().mono;
    if let Some(scan) = cx.model.workspace.scan.get(&()).filter(|scan| scan.running && now.since(scan.at) <= SCAN_WAIT) {
        return Ok(Some(scan.reading));
    }
    let reading = super::reads(cx);
    cx.model.workspace.scan.insert((), Scan { reading, at: now, running: true });
    if !ABOVE_FOLDERS.iter().any(|it| it.reads_again(cx, reading)) {
        if known(&cx.model.workspace).is_empty() {
            cx.model.workspace.scan.insert((), Scan { reading, at: now, running: false });
            return Ok(None);
        }
        // (the folders are looked at all the same)
        looks_where(cx, Talk { found: vec![], at: reading, whole: false }, Some(Ok(())))?;
    }
    Ok(Some(reading))
}
pub fn look_at_all(cx: &mut Cx<'_>) {
    // (without room, the next one who comes begins it)
    if scans(cx).is_err() {
        cx.model.workspace.scan.remove(&());
    }
}
pub fn glance(cx: &mut Cx<'_>) {
    let last = cx.model.workspace.scan.get(&()).map(|scan| scan.at);
    if last.is_none_or(|last| cx.now().mono.since(last) >= BETWEEN) {
        look_at_all(cx);
    }
}

/// What was read of the conversations, by somebody who began then.
#[derive(Debug, Clone, PartialEq)]
pub struct Talk {
    pub found: Vec<Seen>,
    pub at: Reading,
    /// Whatever isn't among it had none then.
    pub whole: bool,
}
/// Looks at the folders of these conversations, and at all others that somebody has. `settles`: it ends the scan of that reading, which
/// had this end.
pub fn looks_where(cx: &mut Cx<'_>, talk: Talk, settles: Option<Result<(), Refusal>>) -> Result<(), Refusal> {
    let mut folders = known(&cx.model.workspace);
    folders.extend(talk.found.iter().map(|it| it.folder.clone()));
    let looks = Looks::at(cx, folders, BTreeSet::new());
    cx.begin(on::work(looks.clone()), Scanned { looks, talk, settles })
}
/// Whether somebody has told since of a conversation in a folder that is still being looked at for the first time: it can be any project's.
pub fn is_one_on_its_way(cx: &Cx<'_>, talk: &Talk) -> bool {
    let it = &cx.model.workspace;
    cx.is_awaited(|later: &Scanned| later.talk.at > talk.at && later.talk.found.iter().any(|seen| it.leads(&seen.folder).is_none()))
}
#[derive(Debug, Clone, PartialEq)]
struct Scanned {
    looks: Looks,
    talk: Talk,
    settles: Option<Result<(), Refusal>>,
}
impl Step for Scanned {
    type Came = Found;
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Found, Refusal>) -> Outcome<Done> {
        let failed = came.as_ref().err().cloned();
        let found = came.unwrap_or_else(|why| self.looks.nothing(&why));
        note(cx, &found);
        projects::found(cx, &found, &self.talk);
        if let Some(end) = self.settles {
            checkouts::want_all(cx);
            let end = failed.map_or(end, Err);
            // (nobody but the clock ends it)
            let end = if found.is_cut() { end.and(Err(Refusal::new(ErrorCode::Timeout, "It took too long. Not all of the folders were looked at."))) } else { end };
            if let Some(scan) = cx.model.workspace.scan.change(&()).filter(|scan| scan.reading == self.talk.at) {
                scan.running = false;
            }
            cx.end(&end, |step: &Rescans| step.0 == self.talk.at);
        }
        Ok(Done {}.into())
    }
}
impl Unasked for Scanned {
    fn still(&self, _: &Cx<'_>) -> bool {
        true
    }
}

impl Handle for ProjectRescan {
    /// Whoever asks while it is being done waits for that one, and for no other.
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        match scans(cx)? {
            Some(reading) => cx.wait(on::word(SCAN_WAIT), Rescans(reading)),
            None => Ok(Done {}.into()),
        }
    }
}
#[derive(Debug, Clone, PartialEq)]
struct Rescans(Reading);
impl Step for Rescans {
    /// How the scan ended.
    type Came = Result<(), Refusal>;
    type Reply = Done;
    fn go_on(self, _: &mut Cx<'_>, came: Result<Result<(), Refusal>, Refusal>) -> Outcome<Done> {
        came?.map(|()| Done {}.into())
    }
}

// ---- those that were opened by themselves

pub fn opened_alone(cx: &mut Cx<'_>, folder: &Place) {
    // (without room, the next look at everything finds it)
    let _ = look_at(cx, folder);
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
    /// Its texts stay open. Only whoever sits here can still save them then.
    fn warns(&self, cx: &Cx<'_>) -> Option<Warning> {
        let folder = cx.model.workspace.real_name(&cx.place(&self.path, None).ok()?);
        cx.model.workspace.recent.get(&folder)?;
        unsaved_in(cx, &folder)
    }
    /// One that isn't there is forgotten already.
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let folder = cx.model.workspace.real_name(&cx.place(&self.path, None)?);
        let it = &mut cx.model.workspace;
        if it.recent.remove(&folder).is_some() {
            it.trees.remove_each(|(_, base), _| *base == folder);
        } else if it.listed_at(&folder).is_some() {
            return Err(Refusal::new(ErrorCode::WrongKind, "That is a project, and no recent folder. Take the project off the list instead."));
        }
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
