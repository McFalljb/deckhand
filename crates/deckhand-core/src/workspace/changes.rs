//! What is changed in a checkout: what isn't committed, and what the branch has committed that the default branch doesn't have.
//!
//! **One row for each real checkout,** whoever looks at it and in whichever tab. It is read once at a time, when somebody asks, and after a
//! change for as long as a client shows it (`diff`). All that changes a checkout by git goes through its row, one after the
//! other (`stage`). A list that couldn't be read anew stays, and says so.

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
    time::Duration,
};

use deckhand_files::credentials;
use deckhand_protocol::{
    caller::Caller,
    command::files::{ChangeRow, ChangeScope, ChangedFile, ChangesListReply, GitState, Staged},
    error::{ErrorCode, Refusal},
    number::Count,
    text::Line,
    view::FileTreeView,
};
use serde::{Deserialize, Serialize};

use super::{
    Bounds, For, Workspace, diff, git, reach,
    rounds::{Rounds, Sent},
    says,
    stage::Acts,
};
use crate::{
    engine::{
        Cx, Outcome, Step, Unasked, UnitNo,
        io::{
            Effect, Outside, Pool, Work,
            files::{Files, Found, Kind, Last, Over, Thing},
            git::{AFTER, Git, Look, Repository},
        },
        on,
    },
    launch::{self, UsersGit},
    model::{Model, place::Place},
    views::{See, see::is_elsewhere},
};

/// (v1: `CHANGES_GAP`, `CHANGES_DEBOUNCE`, `CHANGES_FILES_MAX` of each scope, `CHANGES_WHERE_MAX`)
pub const GAP: Duration = Duration::from_millis(1500);
const QUIET: Duration = Duration::from_millis(400);
const FILES_MAX: usize = 2000;
const CHECKOUTS_MAX: usize = 64;
/// Files that git doesn't have are counted up to this size, and all together up to that. (v1: `CHANGES_UNTRACKED_COUNT_MAX`)
const COUNTED_MAX: usize = 4 << 20;
const COUNTED_ALL_MAX: usize = 64 << 20;
/// Folders that are watched for all checkouts whose changes somebody shows.
const WATCHED_MAX: usize = 256;
const WITHIN: Duration = Duration::from_secs(30);
const LIST_WAIT: Duration = Duration::from_secs(60);
/// What git compares with where there is no commit yet.
const NOTHING: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";

/// A checkout, and the folder of whoever asks: `reach` is asked for that, whoever asks and whenever.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InCheckout {
    pub folder: Place,
    /// The checkout's top folder. That can be above the project.
    pub top: Place,
    /// The folder that all checkouts of its repository share.
    common: Place,
}
impl InCheckout {
    /// For a worker: it still is that one, by both sides' word.
    pub fn repository(&self, outside: &mut dyn Outside, git: &dyn Git) -> Result<Repository, Refusal> {
        let now = git::belongs(outside.files(), &self.folder)?;
        if now.is_none_or(|(top, common)| (top, common) != (self.top.clone(), self.common.clone())) {
            return Err(Refusal::new(ErrorCode::Stale, format!("The checkout {} isn't there any more.", self.top.name())));
        }
        says::find(git, &self.top, &self.common)
    }
}

/// Looks which checkout a folder or a file is in.
#[derive(Debug, PartialEq)]
pub struct Finds(pub Bounds);
#[derive(Debug, Clone, PartialEq)]
pub struct IsIn {
    pub checkout: InCheckout,
    /// The way to the file, if it was one that was named, also if it is gone.
    pub file: Option<String>,
}
impl Work for Finds {
    type Made = IsIn;
    const POOL: Pool = Pool::Files;
    const EFFECT: Effect = Effect::Looks;
    const AT_MOST: Duration = Duration::from_secs(30);
    fn work(self, outside: &mut dyn Outside) -> Result<IsIn, Refusal> {
        let files = outside.files();
        let Found { real, is } = self.0.look(files)?;
        let is_folder = is.is_some_and(|is| is.kind == Kind::Folder);
        let none = || Refusal::new(ErrorCode::NotFound, format!("{} is in no git repository.", real.told()));
        let folder = if is_folder { Some(real.clone()) } else { real.folder() }.ok_or_else(none)?;
        let (top, common) = git::belongs(files, &folder)?.ok_or_else(none)?;
        let file = top.way_to(&real).filter(|_| !is_folder).map(Into::into);
        Ok(IsIn { checkout: InCheckout { folder, top, common }, file })
    }
}

/// A changed file, or a submodule.
#[derive(Debug, Clone, PartialEq)]
pub struct File {
    pub path: String,
    /// The old name of one that was renamed.
    pub from: Option<String>,
    pub state: GitState,
    pub scope: ChangeScope,
    pub staged: Staged,
    /// Git's words for it (`says::Entry`).
    pub index: char,
    pub work: char,
    pub says: String,
    pub is_submodule: bool,
    /// What was in its place in the checkout.
    pub is: Option<Thing>,
    /// Lines that came and went.
    pub lines: Option<(Count, Count)>,
    pub is_binary: bool,
    /// By either name: its text is shown to nobody.
    pub is_secret: bool,
}
impl File {
    pub fn is(&self) -> ChangedFile {
        ChangedFile { path: self.path.clone(), state: self.state }
    }
    /// Something of it isn't staged.
    pub fn has_unstaged(&self) -> bool {
        self.work != '.'
    }
    fn row(&self) -> ChangeRow {
        let (added, removed) = self.lines.unzip();
        ChangeRow { file: self.is(), scope: self.scope, staged: self.staged, binary: self.is_binary, credential: self.is_secret, added, removed, from: self.from.clone() }
    }
    /// The same change, as another look had it: what somebody has decided about the first holds for this.
    pub fn is_same(&self, other: &Self) -> bool {
        (&self.path, &self.from, self.index, self.work, self.scope) == (&other.path, &other.from, other.index, other.work, other.scope)
    }
}
#[derive(Debug, Clone, PartialEq)]
pub struct List {
    branch: Option<Line>,
    /// Where its `index` and `HEAD` are.
    git_dir: Option<Place>,
    default_branch: Option<Line>,
    /// The commit where the branch left the default one.
    pub base: Option<String>,
    ahead: Count,
    /// What isn't committed first. Each by its state, and then by its path.
    pub files: Vec<File>,
    is_cut: bool,
}
impl List {
    pub fn find(&self, file: &ChangedFile, scope: ChangeScope) -> Option<&File> {
        self.files.iter().find(|it| it.path == file.path && it.state == file.state && it.scope == scope)
    }
}

/// What is known of a checkout's changes, whoever looked. (Its top is the key.)
#[derive(Debug, Clone, PartialEq)]
pub struct Known {
    common: Place,
    pub list: Option<Arc<List>>,
    /// Why the last look saw nothing.
    problem: Option<Refusal>,
    rounds: Rounds,
}

// ---- reading

#[derive(Debug, PartialEq)]
struct Reads {
    git: UsersGit,
    of: InCheckout,
}
impl Work for Reads {
    type Made = List;
    const POOL: Pool = Pool::Git;
    const EFFECT: Effect = Effect::Looks;
    const AT_MOST: Duration = WITHIN.saturating_add(AFTER);
    fn work(self, outside: &mut dyn Outside) -> Result<List, Refusal> {
        let git = &*outside.git(&self.git, WITHIN);
        let of = &self.of.repository(outside, git)?;
        let status = status(git, of)?;
        let base = if status.commit.is_some() { "HEAD" } else { NOTHING };
        let numbers = says::ask(git, of, Look::Diff, ["--numstat", "-z", "-M", base])?.map(|said| lines(&said)).unwrap_or_default();
        let mut is_cut = status.lacks || status.entries.len() > FILES_MAX;
        let mut files: Vec<File> = status.entries.into_iter().take(FILES_MAX).map(|it| uncommitted(it, &numbers)).collect();
        // (git doesn't say what is changed inside one. If `.gitmodules` is broken, only these marks are missing)
        for submodule in git.submodules(of).unwrap_or_default() {
            let Some(path) = submodule.path.to_str().filter(|path| !files.iter().any(|it| it.path == *path)) else { continue };
            let said = says::ask(git, &submodule.repository, Look::Status, ["--porcelain=v2", "-z", "--untracked-files=normal"])?.unwrap_or_default();
            if !said.is_empty() {
                let it = says::Entry { path: path.into(), from: None, index: '.', work: 'M', is_submodule: true, says: String::new() };
                files.push(uncommitted(it, &numbers));
            }
        }
        mark_secrets(outside.files(), &self.of.top, &mut files);
        see(outside.files(), &self.of.top, &mut files);

        let default = says::default_branch(git, of, || says::records(git, of))?;
        let left = default.as_ref().filter(|default| status.commit.is_some() && status.branch.as_ref() != Some(default));
        let left = left.map(|default| says::ask(git, of, Look::MergeBase, [&*format!("refs/heads/{default}"), "HEAD"])).transpose()?.flatten();
        let base = left.map(|said| String::from_utf8_lossy(&said).trim().to_owned()).filter(|base| !base.is_empty());
        let mut ahead = Count::default();
        if let Some(base) = &base {
            ahead = says::apart(git, of, base, "HEAD")?.map(|(_, ahead)| ahead).unwrap_or_default();
            let said = |how| says::ask(git, of, Look::Diff, [how, "-z", "-M", base, "HEAD"]).and_then(|said| said.ok_or_else(says::no_answer));
            if ahead > Count::default() {
                let committed = committed(&said("--name-status")?, &lines(&said("--numstat")?));
                is_cut |= committed.len() > FILES_MAX;
                files.extend(committed.into_iter().take(FILES_MAX));
            }
        }
        mark_secrets(outside.files(), &self.of.top, &mut files);
        files.sort_by(|a, b| (a.scope as u8, rank(a), &a.path).cmp(&(b.scope as u8, rank(b), &b.path)));
        let ([branch, default_branch], git_dir) = ([status.branch, default].map(|name| name.map(|it| Line::cleaned(&it))), of.git_dir().to_str().and_then(|dir| Place::new(dir).ok()));
        Ok(List { branch, git_dir, default_branch, base, ahead, files, is_cut })
    }
}
/// All that isn't committed, each file by itself.
pub fn status(git: &dyn Git, of: &Repository) -> Result<says::Status, Refusal> {
    let said = says::ask(git, of, Look::Status, ["--porcelain=v2", "--branch", "-z", "--untracked-files=all"])?;
    Ok(says::status(&said.ok_or_else(says::no_answer)?))
}
pub fn uncommitted(it: says::Entry, lines: &Lines) -> File {
    let says::Entry { path, from, index, work, is_submodule, says } = it;
    let state = match (index, work) {
        ('?', _) => GitState::Untracked,
        ('U', _) => GitState::Conflicted,
        ('R', _) | (_, 'R') => GitState::Renamed,
        ('A' | 'C', _) | (_, 'A' | 'C') => GitState::Added,
        ('D', _) | (_, 'D') => GitState::Deleted,
        _ => GitState::Modified,
    };
    let staged = match (index, work) {
        ('.' | '?', _) => Staged::None,
        (_, '.') => Staged::All,
        _ => Staged::Partly,
    };
    let (lines, is_binary) = lines.get(&path).copied().unwrap_or_default();
    // (of a copy, the other one has nothing to do with it)
    let from = from.filter(|_| state == GitState::Renamed);
    File { path, from, state, scope: ChangeScope::Uncommitted, staged, index, work, says, is_submodule, is: None, lines, is_binary, is_secret: false }
}
/// `git diff --name-status -z`.
fn committed(said: &[u8], lines: &Lines) -> Vec<File> {
    let mut words = said.split(|byte| *byte == 0).filter(|word| !word.is_empty()).map(|word| String::from_utf8_lossy(word).into_owned());
    let mut all = vec![];
    while let (Some(how), Some(first)) = (words.next(), words.next()) {
        let (path, from) = if how.starts_with(['R', 'C']) { (words.next().unwrap_or_default(), Some(first)) } else { (first, None) };
        let index = how.chars().next().unwrap_or('.');
        let it = uncommitted(says::Entry { path, from, index, work: '.', is_submodule: false, says: String::new() }, lines);
        all.push(File { scope: ChangeScope::Committed, staged: Staged::None, index: '.', ..it });
    }
    all
}
/// By the path now: how many lines came and went, and whether it is a binary one.
pub type Lines = BTreeMap<String, (Option<(Count, Count)>, bool)>;
/// `git diff --numstat -z`.
fn lines(said: &[u8]) -> Lines {
    let mut words = said.split(|byte| *byte == 0).map(String::from_utf8_lossy);
    let mut all = Lines::new();
    while let Some(word) = words.next() {
        let [added, removed, path] = word.splitn(3, '\t').collect::<Vec<_>>()[..] else { continue };
        // (of a renamed one both names follow)
        let path = if path.is_empty() { words.nth(1).unwrap_or_default().into_owned() } else { path.into() };
        let number = |word: &str| Count::new(word.parse().ok()?);
        all.insert(path, (number(added).zip(number(removed)), added == "-"));
    }
    all
}
/// Before anybody reads one.
fn mark_secrets(files: &mut dyn Files, top: &Place, all: &mut [File]) {
    for it in all {
        let named = |way: &String| credentials::is_secret_name(way.rsplit('/').next().unwrap_or_default());
        let is_secret = |way: &String| named(way) || top.inside(way).is_none_or(|place| files.is_secret(&place));
        it.is_secret = is_secret(&it.path) || it.from.as_ref().is_some_and(is_secret);
    }
}
/// What is in the place of each, and how many lines one has that git doesn't have.
fn see(files: &mut dyn Files, top: &Place, all: &mut [File]) {
    let mut left = COUNTED_ALL_MAX;
    for it in all {
        let Some(place) = top.inside(&it.path) else { continue };
        it.is = files.at(&place, Last::Itself).ok().and_then(|found| found.is);
        let Some(size) = it.is.as_ref().filter(|is| it.state == GitState::Untracked && is.kind == Kind::File).map(|is| is.size as usize) else { continue };
        if it.is_secret || size > COUNTED_MAX.min(left) {
            continue;
        }
        let Ok(read) = files.read(&place, COUNTED_MAX, Over::Refuse) else { continue };
        left -= size;
        it.is_binary = is_binary(&read.bytes);
        let ends = read.bytes.iter().filter(|byte| **byte == b'\n').count() + usize::from(read.bytes.last().is_some_and(|last| *last != b'\n'));
        it.lines = Count::new(ends as u64).filter(|_| !it.is_binary).map(|added| (added, Count::default()));
    }
}
/// As git tells it.
pub fn is_binary(text: &[u8]) -> bool {
    text[..text.len().min(8000)].contains(&0)
}
fn rank(it: &File) -> Option<usize> {
    use GitState::*;
    [Modified, Added, Deleted, Renamed, Conflicted, Untracked].iter().position(|state| *state == it.state)
}

// ---- when it is read

impl super::Workspace {
    pub(super) fn changes_next(&self) -> Option<deckhand_holder_wire::Moment> {
        self.changes.iter().filter_map(|(_, known)| known.rounds.next()).min()
    }
}
/// Somebody wants to know what is changed there now.
pub fn want(cx: &mut Cx<'_>, of: &InCheckout) {
    let known = cx.model[Workspace].changes.get(&of.top).filter(|known| known.common == of.common).cloned();
    let mut known = known.unwrap_or_else(|| Known { common: of.common.clone(), list: None, problem: None, rounds: Rounds::default() });
    known.rounds.want();
    cx.model[Workspace].changes.insert(of.top.clone(), known);
    make_room(cx, &of.top);
    begin(cx);
}
/// The one that was read the longest ago goes, if nobody looks at it.
fn make_room(cx: &mut Cx<'_>, but: &Place) {
    let it = &cx.model[Workspace];
    let is_idle = |top: &Place, known: &Known| top != but && known.rounds.looks.is_none() && !known.rounds.wanted && !diff::is_looked_at(cx.model, top);
    let oldest = it.changes.iter().filter(|(top, known)| is_idle(top, known)).min_by_key(|(_, known)| known.rounds.over).map(|(top, _)| top.clone());
    if let Some(oldest) = oldest.filter(|_| it.changes.len() > CHECKOUTS_MAX) {
        cx.model[Workspace].changes.remove(&oldest);
    }
}
/// Begins with each whose time has come.
pub fn begin(cx: &mut Cx<'_>) {
    let now = cx.now().mono;
    let due: Vec<_> = cx.model[Workspace].changes.iter().filter(|(_, known)| known.rounds.next().is_some_and(|at| at <= now)).map(|(top, known)| known.seen_from(top, top)).collect();
    for of in due {
        if is_acting(cx, &of.top) {
            // (nothing tells here that it is over, if it failed)
            cx.model[Workspace].changes.change(&of.top).expect("just seen").rounds.next = now.after(GAP);
            continue;
        }
        let sent = (cx.unit(), now);
        let reads = HasRead { top: of.top.clone(), began: sent };
        let begun = launch::git(cx).map(|git| cx.begin(on::work(Reads { git, of }), reads.clone()).is_ok());
        let known = cx.model[Workspace].changes.change(&reads.top).expect("just seen");
        known.rounds.begin((begun != Ok(false)).then_some(sent), now.after(GAP));
        if let Err(why) = begun {
            has_read(cx, &reads, Err(why));
        }
    }
}
#[derive(Debug, Clone, PartialEq)]
struct HasRead {
    top: Place,
    began: Sent,
}
impl Step for HasRead {
    type Came = List;
    type Reply = deckhand_protocol::command::desk::Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<List, Refusal>) -> Outcome<Self::Reply> {
        has_read(cx, &self, came);
        Ok(deckhand_protocol::command::desk::Done {}.into())
    }
}
impl Unasked for HasRead {
    fn still(&self, _: &Cx<'_>) -> bool {
        true
    }
}
fn has_read(cx: &mut Cx<'_>, look: &HasRead, came: Result<List, Refusal>) {
    let top = &look.top;
    let (is_looked_at, is_acting) = (diff::is_looked_at(cx.model, top), is_acting(cx, top));
    // (another repository can be in that folder by now)
    let Some(known) = cx.model[Workspace].changes.change(top).filter(|known| known.rounds.looks == Some(look.began)) else { return };
    known.rounds.end();
    if is_acting {
        // (what somebody agreed to stays what it was, and all is read again after it)
        return;
    }
    // (it changed while it was read)
    known.rounds.wanted |= is_looked_at && known.rounds.still(Some(look.began)).is_none();
    known.problem = came.as_ref().err().cloned();
    if let Ok(list) = came {
        known.list = Some(Arc::new(list));
        diff::follow(cx, top);
        // (what has changed is watched from now on)
        cx.watches(super::watched(cx.model));
    }
    cx.end(&(), |step: &Lists| step.of.top == *top && look.began.0 >= step.from);
}
/// The folders in which a change is one of a checkout's that somebody shows: its top, git's own with the `index` and `HEAD`, and those of
/// the files that are changed already. (What else changes is seen when somebody looks the next time.)
pub fn watched(model: &Model) -> BTreeSet<Place> {
    let folders = |(top, known): (&Place, &Known)| {
        let list = known.list.clone();
        let files = list.iter().flat_map(|list| &list.files).filter(|it| it.scope == ChangeScope::Uncommitted);
        let mut all = BTreeSet::from_iter(files.filter_map(|it| top.inside(&it.path)?.folder()));
        all.extend([list.as_ref().and_then(|list| list.git_dir.clone()), Some(top.clone())].into_iter().flatten());
        all
    };
    let shown = model[Workspace].changes.iter().filter(|(top, _)| diff::is_looked_at(model, top));
    // (the top comes before what is in it)
    shown.flat_map(folders).take(WATCHED_MAX).collect()
}
/// Something changed at this place, or right in this folder. Only what somebody shows is read again for that.
pub fn changed(cx: &mut Cx<'_>, place: &Place) {
    let (unit, soon) = (cx.unit(), cx.now().mono.after(QUIET));
    let has_it = |(top, known): &(&Place, &Known)| {
        let in_top = top.way_to(place).is_some_and(|way| way.split('/').next() != Some(".git"));
        in_top || known.list.as_ref().is_some_and(|list| list.git_dir.as_ref() == Some(place))
    };
    let hit: Vec<_> = cx.model[Workspace].changes.iter().filter(has_it).map(|(top, _)| top.clone()).collect();
    for top in hit {
        let is_looked_at = diff::is_looked_at(cx.model, &top);
        let rounds = &mut cx.model[Workspace].changes.change(&top).expect("just seen").rounds;
        rounds.changed = Some(unit);
        if is_looked_at && !rounds.wanted {
            (rounds.wanted, rounds.next) = (true, rounds.next.max(soon));
        }
    }
}

// ---- an act on it (`stage`)

pub fn is_acting(cx: &Cx<'_>, top: &Place) -> bool {
    let is_it = |step: &Acts| step.top == *top;
    cx.waiting::<Acts>().any(is_it) || cx.is_at_work(is_it)
}
/// All is looked at again, but no sooner than this, and not before an act is over.
pub fn again(cx: &mut Cx<'_>, top: &Place, after: Duration) -> Result<(), Refusal> {
    let (unit, next) = (cx.unit(), cx.now().mono.after(after));
    let rounds = &mut cx.model[Workspace].changes.change(top).ok_or_else(being_read)?.rounds;
    (rounds.changed, rounds.wanted, rounds.next) = (Some(unit), true, next);
    Ok(())
}
pub fn being_read() -> Refusal {
    Refusal::new(ErrorCode::Busy, "The changes are still being read. Try again.")
}
/// The list of this checkout, as somebody last had it.
pub fn listed<'a>(model: &'a Model, of: &InCheckout) -> Result<(&'a Known, &'a List), Refusal> {
    let known = model[Workspace].changes.get(&of.top).filter(|known| known.common == of.common).ok_or_else(being_read)?;
    known.list.as_deref().map(|list| (known, list)).ok_or_else(|| known.problem.clone().unwrap_or_else(being_read))
}

// ---- what is told of it

/// What a reader gets of a checkout, by the folder that is theirs. Whoever sits here gets all of it, and so does whoever gets at its top as
/// easily as at their own folder. To nobody else is anything told of what is above or beside the folder that they reach, but that there is
/// something; nor, if they are elsewhere, that there is a secret.
pub struct Part {
    root: Place,
    /// The way there from the top.
    way: String,
    is_elsewhere: bool,
}
impl Part {
    pub fn of(model: &Model, who: &Caller, of: &InCheckout) -> Result<Self, Refusal> {
        let reached = reach(model, who, &of.folder, For::List)?;
        let is_all = matches!(who, Caller::UserHere {}) || reach(model, who, &of.top, For::List).is_ok_and(|top| top.at <= reached.at);
        let root = if is_all { &of.top } else { reached.root.as_ref().map_or(&of.folder, |root| &root.folder) };
        // (a folder can have another name in the list of projects)
        let (root, way) = of.top.way_to(root).map_or((&of.folder, of.top.way_to(&of.folder).unwrap_or_default()), |way| (root, way));
        Ok(Self { root: root.clone(), way: way.into(), is_elsewhere: is_elsewhere(who) })
    }
    /// A path in the checkout, as they name it.
    pub fn own<'a>(&self, path: &'a str) -> Option<&'a str> {
        if self.way.is_empty() { Some(path) } else { path.strip_prefix(&self.way)?.strip_prefix('/') }
    }
    /// The same of a change, if they are told of it.
    pub fn path<'a>(&self, it: &'a File) -> Option<&'a str> {
        self.own(&it.path).filter(|_| !(self.is_elsewhere && it.is_secret))
    }
    /// What they name, by its path in the checkout.
    pub fn meant(&self, file: &ChangedFile) -> ChangedFile {
        ChangedFile { path: if self.way.is_empty() { file.path.clone() } else { format!("{}/{}", self.way, file.path) }, state: file.state }
    }
    fn rows(&self, list: &List) -> Vec<ChangeRow> {
        let row =
            |it: &File| Some(ChangeRow { file: ChangedFile { path: self.path(it)?.into(), state: it.state }, from: it.from.as_ref().and_then(|from| self.own(from)).map(Into::into), ..it.row() });
        list.files.iter().filter_map(row).collect()
    }
    /// Why it isn't all, or not as it is now.
    fn problem(&self, see: &See<'_>, known: &Known) -> Option<Line> {
        let list = known.list.as_ref();
        let why = known.problem.as_ref().map(|why| Line::cleaned(see.refusal(why.clone()).message()));
        let cut = || list.filter(|list| list.is_cut).map(|_| Line::cleaned("There are more changes than are shown."));
        let has_others = |list: &&Arc<List>| list.files.iter().any(|it| self.own(&it.path).is_none());
        why.or_else(cut).or_else(|| list.filter(has_others).map(|_| Line::cleaned("There are changes in this repository outside this folder, too. They aren't shown here.")))
    }
}

/// `changes.list`, once it is known which checkout is meant.
pub fn list(cx: &mut Cx<'_>, of: InCheckout) -> Outcome<ChangesListReply> {
    let known = cx.model[Workspace].changes.get(&of.top).filter(|known| known.common == of.common);
    // (while somebody changes it, the last one is all there is)
    if known.is_some_and(|known| known.is_new(cx) || known.list.is_some() && is_acting(cx, &of.top)) {
        return reply(cx, &of).map(Into::into);
    }
    want(cx, &of);
    let known = cx.model[Workspace].changes.get(&of.top).expect("just made");
    let from = known.rounds.still(known.rounds.looks).map_or(cx.unit(), |(began, _)| began);
    if known.rounds.looks.is_none() && !known.rounds.wanted {
        // (nobody can ask git now, and that is the answer)
        return reply(cx, &of).map(Into::into);
    }
    cx.wait(on::word(LIST_WAIT), Lists { of, from })
}
#[derive(Debug, Clone, PartialEq)]
struct Lists {
    of: InCheckout,
    /// Only a look that began then, or later, says it.
    from: UnitNo,
}
impl Step for Lists {
    type Came = ();
    type Reply = ChangesListReply;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<(), Refusal>) -> Outcome<ChangesListReply> {
        came?;
        reply(cx, &self.of).map(Into::into)
    }
}
fn reply(cx: &mut Cx<'_>, of: &InCheckout) -> Result<ChangesListReply, Refusal> {
    let part = Part::of(cx.model, cx.caller, of)?;
    if part.is_elsewhere {
        cx.show_folder(&part.root);
    }
    let (see, known) = (cx.see(), cx.model[Workspace].changes.get(&of.top).ok_or_else(being_read)?);
    let list = known.list.as_deref();
    if let (None, Some(why)) = (list, &known.problem) {
        return Err(why.clone());
    }
    Ok(ChangesListReply {
        root: see.file(&part.root),
        loading: known.is_loading(),
        files: list.map_or(vec![], |list| part.rows(list)),
        truncated: list.is_some_and(|list| list.is_cut),
        branch: list.and_then(|list| list.branch.clone()),
        default_branch: list.and_then(|list| list.default_branch.clone()),
        ahead: list.filter(|list| list.base.is_some()).map(|list| list.ahead),
        problem: part.problem(&see, known),
    })
}
impl Known {
    /// For whoever comes by this folder of it.
    fn seen_from(&self, top: &Place, folder: &Place) -> InCheckout {
        InCheckout { folder: folder.clone(), top: top.clone(), common: self.common.clone() }
    }
    pub fn is_new(&self, cx: &Cx<'_>) -> bool {
        self.problem.is_none() && self.rounds.is_new(cx.now().mono, GAP)
    }
    fn is_loading(&self) -> bool {
        self.rounds.looks.is_some() || self.rounds.wanted
    }
}

/// The view's part: of the checkout whose changes this client looks at, and else of the one that its tree shows. What somebody has
/// chosen there is for the user alone, and what can hold a secret isn't named to whoever isn't here.
pub fn in_file_tree(see: &See<'_>, view: &mut FileTreeView) {
    let it = &see.model[Workspace];
    let chosen = see.client.filter(|_| matches!(see.who, Caller::UserHere {} | Caller::UserInBrowser { .. })).and_then(|client| it.chosen.get(&client));
    let shown = see.place(&view.root, None).ok();
    let theirs = |(top, known): (&Place, &Known)| shown.as_ref().filter(|root| top.way_to(root).is_some()).map(|root| known.seen_from(top, root));
    let deepest = || it.changes.iter().filter_map(theirs).max_by_key(|of| of.top.path().as_os_str().len());
    let Some(of) = chosen.map(|chosen| chosen.of.clone()).or_else(deepest) else { return };
    let (Some(known), Ok(part)) = (it.changes.get(&of.top), Part::of(see.model, see.who, &of)) else { return };
    view.loading |= known.is_loading();
    view.problem = part.problem(see, known);
    if let Some(list) = &known.list {
        view.changes = part.rows(list);
        view.default_branch = list.default_branch.clone();
    }
    if let Some(chosen) = chosen {
        chosen.in_file_tree(see, &part, view);
    }
}
