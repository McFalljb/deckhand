//! What is changed in a checkout: what isn't committed, and what the branch has committed that the default branch doesn't have.
//!
//! **One row for each real checkout,** whoever looks at it and in whichever tab. It is read once at a time, when somebody asks, and after a
//! change for as long as a client has it in front of them (`diff`). All that changes a checkout by git goes through its row, one after the
//! other (`stage`). A list that couldn't be read anew stays, and says so.

use std::{collections::BTreeMap, sync::Arc, time::Duration};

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
    Bounds, For, GitSays, WorktreeWork, checkouts, diff, git, git_says, one_checkout, reach,
    rounds::{Rounds, Sent},
    says,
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
    views::See,
};

/// (v1: `CHANGES_GAP`, `CHANGES_DEBOUNCE`, `CHANGES_FILES_MAX` of each scope, `CHANGES_WHERE_MAX`)
const GAP: Duration = Duration::from_millis(1500);
const QUIET: Duration = Duration::from_millis(400);
const FILES_MAX: usize = 2000;
const CHECKOUTS_MAX: usize = 64;
/// Files that git doesn't have are counted up to this size, and all together up to that. (v1: `CHANGES_UNTRACKED_COUNT_MAX`)
const COUNTED_MAX: usize = 4 << 20;
const COUNTED_ALL_MAX: usize = 64 << 20;
const WITHIN: Duration = Duration::from_secs(30);
const LIST_WAIT: Duration = Duration::from_secs(60);
/// What git compares with where there is no commit yet.
const NOTHING: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";

/// A checkout, and the folder for which somebody was let in: `reach` is asked for that, whoever asks and whenever.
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
    /// The last commit has it, by its path now or by its old one.
    pub is_committed: bool,
    /// What was in its place in the checkout.
    pub is: Option<Thing>,
    /// Lines that came and went.
    lines: Option<(Count, Count)>,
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
    /// Whoever isn't here isn't shown it.
    pub fn is_only_here(&self) -> bool {
        self.is_secret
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
    pub has_commit: bool,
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

/// What is known of a checkout's changes.
#[derive(Debug, Clone, PartialEq)]
pub struct Known {
    of: InCheckout,
    pub list: Option<Arc<List>>,
    /// Why the last look saw nothing.
    problem: Option<Refusal>,
    rounds: Rounds,
    /// Somebody changes it by git.
    pub acts: bool,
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
        // (git doesn't say what is changed inside one)
        for submodule in git.submodules(of)? {
            let Some(path) = submodule.path.to_str().filter(|path| !files.iter().any(|it| it.path == *path)) else { continue };
            let said = says::ask(git, &submodule.repository, Look::Status, ["--porcelain=v2", "-z", "--untracked-files=normal"])?.unwrap_or_default();
            if !said.is_empty() {
                let it = says::Entry { path: path.into(), from: None, index: '.', work: 'M', is_submodule: true, says: String::new() };
                files.push(uncommitted(it, &numbers));
            }
        }
        mark_secrets(outside.files(), &self.of.top, &mut files);
        see(outside.files(), &self.of.top, &mut files);

        let default = says::default_branch(git, of)?;
        let left = default.as_ref().filter(|default| status.commit.is_some() && status.branch.as_ref() != Some(default));
        let left = left.map(|default| says::ask(git, of, Look::MergeBase, [&*format!("refs/heads/{default}"), "HEAD"])).transpose()?.flatten();
        let base = left.map(|said| String::from_utf8_lossy(&said).trim().to_owned()).filter(|base| !base.is_empty());
        let mut ahead = Count::default();
        if let Some(base) = &base {
            ahead = says::apart(git, of, base, "HEAD")?.map(|(_, ahead)| ahead).unwrap_or_default();
            let said = |how| says::ask(git, of, Look::Diff, [how, "-z", "-M", base, "HEAD"]).and_then(|said| said.ok_or_else(says::no_answer));
            if ahead > Count::default() {
                let mut committed = committed(&said("--name-status")?, &lines(&said("--numstat")?));
                is_cut |= committed.len() > FILES_MAX;
                committed.truncate(FILES_MAX);
                files.append(&mut committed);
            }
        }
        mark_secrets(outside.files(), &self.of.top, &mut files);
        files.sort_by(|a, b| (a.scope as u8, rank(a.state), &a.path).cmp(&(b.scope as u8, rank(b.state), &b.path)));
        let line = |name: String| Line::cleaned(&name);
        Ok(List { branch: status.branch.map(line), has_commit: status.commit.is_some(), default_branch: default.map(line), base, ahead, files, is_cut })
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
    let is_committed = !matches!(state, GitState::Untracked | GitState::Added);
    File { path, from, state, scope: ChangeScope::Uncommitted, staged, index, work, says, is_submodule, is_committed, is: None, lines, is_binary, is_secret: false }
}
/// `git diff --name-status -z`.
fn committed(said: &[u8], lines: &Lines) -> Vec<File> {
    let mut words = said.split(|byte| *byte == 0).filter(|word| !word.is_empty()).map(|word| String::from_utf8_lossy(word).into_owned());
    let mut all = vec![];
    while let (Some(how), Some(first)) = (words.next(), words.next()) {
        let (path, from) = if how.starts_with(['R', 'C']) { (words.next().unwrap_or_default(), Some(first)) } else { (first, None) };
        let state = match how.chars().next() {
            Some('A' | 'C') => GitState::Added,
            Some('D') => GitState::Deleted,
            Some('R') => GitState::Renamed,
            _ => GitState::Modified,
        };
        let entry = says::Entry { path, from, index: '.', work: '.', is_submodule: false, says: String::new() };
        let it = uncommitted(entry.clone(), lines);
        let from = entry.from.filter(|_| state == GitState::Renamed);
        all.push(File { state, from, scope: ChangeScope::Committed, staged: Staged::None, ..it });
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
        let is_secret = |way: &String| names_a_secret(way) || top.inside(way).is_none_or(|place| files.is_secret(&place));
        it.is_secret = is_secret(&it.path) || it.from.as_ref().is_some_and(is_secret);
    }
}
/// By the last name of a path. More than has to be kept: here a text is shown to whoever looks at the screen. (v1: `wt_secret_name`)
fn names_a_secret(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or_default().to_lowercase();
    name.starts_with(".env") || name.starts_with("id_") || name.contains("secret") || name.contains("credential") || name == "auth.json"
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
fn rank(state: GitState) -> u8 {
    match state {
        GitState::Modified => 0,
        GitState::Added => 1,
        GitState::Deleted => 2,
        GitState::Renamed => 3,
        GitState::Conflicted => 4,
        GitState::Untracked => 5,
        GitState::Clean | GitState::Ignored => 6,
    }
}

// ---- when it is read

impl super::Workspace {
    pub(super) fn changes_next(&self) -> Option<deckhand_holder_wire::Moment> {
        self.changes.iter().filter_map(|(_, known)| known.rounds.next()).min()
    }
}
/// Somebody wants to know what is changed there now.
pub fn want(cx: &mut Cx<'_>, of: &InCheckout) {
    let known = cx.model.workspace.changes.get(&of.top).filter(|known| known.of.common == of.common);
    let (list, problem, rounds, acts) = known.map(|it| (it.list.clone(), it.problem.clone(), it.rounds.clone(), it.acts)).unwrap_or_default();
    let mut known = Known { of: of.clone(), list, problem, rounds, acts };
    known.rounds.want();
    cx.model.workspace.changes.insert(of.top.clone(), known);
    make_room(cx, &of.top);
    begin(cx);
}
/// The one that was read the longest ago goes, if nobody looks at it.
fn make_room(cx: &mut Cx<'_>, but: &Place) {
    let it = &cx.model.workspace;
    let is_idle = |top: &Place, known: &Known| top != but && !known.acts && known.rounds.looks.is_none() && !known.rounds.wanted && !diff::is_looked_at(it, top);
    let oldest = it.changes.iter().filter(|(top, known)| is_idle(top, known)).min_by_key(|(_, known)| known.rounds.over).map(|(top, _)| top.clone());
    if let Some(oldest) = oldest.filter(|_| it.changes.len() > CHECKOUTS_MAX) {
        cx.model.workspace.changes.remove(&oldest);
    }
}
/// Begins with each whose time has come.
pub fn begin(cx: &mut Cx<'_>) {
    let now = cx.now().mono;
    let due: Vec<_> = cx.model.workspace.changes.iter().filter(|(_, known)| known.rounds.next().is_some_and(|at| at <= now)).map(|(top, known)| (top.clone(), known.of.clone())).collect();
    for (top, of) in due {
        let sent = (cx.unit(), now);
        let reads = HasRead { top: top.clone(), began: sent };
        let begun = launch::git(cx).map(|git| cx.begin(on::work(Reads { git, of }), reads.clone()).is_ok());
        let known = cx.model.workspace.changes.change(&top).expect("just seen");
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
    let is_looked_at = diff::is_looked_at(&cx.model.workspace, top);
    // (another repository can be in that folder by now)
    let Some(known) = cx.model.workspace.changes.change(top).filter(|known| known.rounds.looks == Some(look.began)) else { return };
    known.rounds.end();
    // (it changed while it was read)
    known.rounds.wanted |= is_looked_at && known.rounds.still(Some(look.began)).is_none();
    known.problem = came.as_ref().err().cloned();
    let changed = came.map(|list| {
        let changed = list.files.iter().filter(|it| it.scope == ChangeScope::Uncommitted).count();
        known.list = Some(Arc::new(list));
        changed
    });
    if let Ok(changed) = changed {
        if let Some(one) = one_checkout(cx.model, top)
            && let Some(work) = cx.model.workspace.still(&one).and_then(|it| it.work.clone())
        {
            git_says(cx, &one, GitSays::Work(WorktreeWork { changed: Count::new(changed as u64).unwrap_or(Count::MAX), ..work }));
        }
        diff::follow(cx, top);
    }
    cx.end(&(), |step: &Lists| step.of.top == *top && look.began.0 >= step.from);
}
/// Something changed at this place on the disk. Only what somebody looks at is read again for that.
pub fn changed(cx: &mut Cx<'_>, place: &Place) {
    let (unit, soon) = (cx.unit(), cx.now().mono.after(QUIET));
    let has_it = |known: &Known| {
        let in_git = |way: &str| {
            let name = way.rsplit('/').next().unwrap_or_default();
            name.starts_with("index") && !name.ends_with(".lock") || name.ends_with("HEAD") || name.starts_with("packed-refs") || format!("/{way}/").contains("/refs/") || way.is_empty()
        };
        let in_top = known.of.top.way_to(place).is_some_and(|way| way.strip_prefix(".git/").is_none_or(in_git));
        in_top || known.of.common.way_to(place).is_some_and(in_git)
    };
    let hit: Vec<_> = cx.model.workspace.changes.iter().filter(|(_, known)| has_it(known)).map(|(top, _)| top.clone()).collect();
    for top in hit {
        let is_looked_at = diff::is_looked_at(&cx.model.workspace, &top);
        let rounds = &mut cx.model.workspace.changes.change(&top).expect("just seen").rounds;
        rounds.changed = Some(unit);
        if is_looked_at && !rounds.wanted {
            (rounds.wanted, rounds.next) = (true, rounds.next.max(soon));
        }
    }
}

// ---- an act on it (`stage`)

/// Nobody else changes this checkout by git until `acted`.
pub fn acts(cx: &mut Cx<'_>, top: &Place) -> Result<(), Refusal> {
    let known = cx.model.workspace.changes.change(top).ok_or_else(being_read)?;
    if std::mem::replace(&mut known.acts, true) {
        return Err(Refusal::new(ErrorCode::Busy, "Something else is being done with git in this checkout."));
    }
    Ok(())
}
/// It is over, whatever came of it: all is looked at again, at once.
pub fn acted(cx: &mut Cx<'_>, top: &Place) {
    let (unit, now) = (cx.unit(), cx.now().mono);
    checkouts::changed(cx, top);
    if let Some(known) = cx.model.workspace.changes.change(top) {
        known.acts = false;
        (known.rounds.changed, known.rounds.wanted, known.rounds.next) = (Some(unit), true, now);
    }
    begin(cx);
}
pub fn being_read() -> Refusal {
    Refusal::new(ErrorCode::Busy, "The changes are still being read. Try again.")
}
/// The list of this checkout, as somebody last had it.
pub fn listed<'a>(model: &'a Model, of: &InCheckout) -> Result<(&'a Known, &'a List), Refusal> {
    let known = model.workspace.changes.get(&of.top).filter(|known| known.of.common == of.common).ok_or_else(being_read)?;
    known.list.as_deref().map(|list| (known, list)).ok_or_else(|| known.problem.clone().unwrap_or_else(being_read))
}

// ---- what is told of it

/// `changes.list`, once it is known which checkout is meant.
pub fn list(cx: &mut Cx<'_>, of: InCheckout) -> Outcome<ChangesListReply> {
    let is_new = |known: &Known| known.of.common == of.common && known.problem.is_none() && !known.acts && known.rounds.is_new(cx.now().mono, GAP);
    if cx.model.workspace.changes.get(&of.top).is_some_and(is_new) {
        return reply(cx, &of).map(Into::into);
    }
    want(cx, &of);
    let known = cx.model.workspace.changes.get(&of.top).expect("just made");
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
    reach(cx.model, cx.caller, &of.folder, For::List)?;
    if cx.see().is_elsewhere() {
        cx.show_folder(&of.top);
    }
    let (see, known) = (cx.see(), cx.model.workspace.changes.get(&of.top).ok_or_else(being_read)?);
    let list = known.list.as_deref();
    if let (None, Some(why)) = (list, &known.problem) {
        return Err(why.clone());
    }
    Ok(ChangesListReply {
        root: see.file(&of.top),
        loading: known.is_loading(),
        files: list.map_or(vec![], |list| list.files.iter().map(File::row).collect()),
        truncated: list.is_some_and(|list| list.is_cut),
        branch: list.and_then(|list| list.branch.clone()),
        default_branch: list.and_then(|list| list.default_branch.clone()),
        ahead: list.filter(|list| list.base.is_some()).map(|list| list.ahead),
        problem: known.problem(&see),
    })
}
impl Known {
    pub fn is_of(&self, top: &Place) -> bool {
        self.of.top == *top
    }
    fn is_loading(&self) -> bool {
        self.rounds.looks.is_some() || self.rounds.wanted
    }
    /// Why it isn't all, or not as it is now.
    fn problem(&self, see: &See<'_>) -> Option<Line> {
        let is_cut = self.list.as_ref().is_some_and(|list| list.is_cut);
        let cut = || is_cut.then(|| Line::cleaned("There are more changes than are shown."));
        self.problem.as_ref().map(|why| Line::cleaned(see.refusal(why.clone()).message())).or_else(cut)
    }
}

/// The view's part: of the checkout whose changes this client looks at, and else of the one that its tree shows. What somebody has
/// chosen there is for the user alone, and what can hold a secret isn't named to whoever isn't here.
pub fn in_file_tree(see: &See<'_>, view: &mut FileTreeView) {
    let it = &see.model.workspace;
    let chosen = see.client.filter(|_| matches!(see.who, Caller::UserHere {} | Caller::UserInBrowser { .. })).and_then(|client| it.chosen.get(&client));
    let shown = see.place(&view.root, None).ok();
    let is_shown = |known: &&Known| shown.as_ref().is_some_and(|root| known.of.top.way_to(root).is_some());
    let deepest = || it.changes.iter().map(|(_, known)| known).filter(is_shown).max_by_key(|known| known.of.top.path().as_os_str().len());
    let known = match chosen {
        Some(chosen) => it.changes.get(&chosen.of.top),
        None => deepest(),
    };
    let Some(known) = known.filter(|known| reach(see.model, see.who, &known.of.folder, For::List).is_ok()) else { return };
    view.loading |= known.is_loading();
    view.problem = known.problem(see);
    if let Some(list) = &known.list {
        view.changes = list.files.iter().filter(|it| !(see.is_elsewhere() && it.is_only_here())).map(File::row).collect();
        view.default_branch = list.default_branch.clone();
    }
    if let Some(chosen) = chosen {
        chosen.in_file_tree(view);
    }
}
