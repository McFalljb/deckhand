//! The one way Deckhand starts the user's `git`: on a repository it wrote down before, without the programs that a
//! folder could make it run.
//!
//! [`Git::find`] looks for the repository of a folder once, when the user adds a project or Deckhand makes a worktree.
//! After that each question names the recorded folders to `git`, which never looks for itself, and is refused for a
//! repository that a guest can write to or that was turned into a pointer to another one.
//!
//! **Off, whatever the settings say:** `core.fsmonitor`, hooks in files and in the settings, pagers, programs that
//! show or merge differences or check signatures, a `git` that lies in the checkout, and everything that runs `git` *in* a
//! submodule, where its own settings name programs. For that each [`Look`] and each [`Change`] has only a few options, and any
//! other is an error before `git` starts. So `status` and `diff` show a submodule whose commit moved, and not what is changed
//! inside it: look at each of [`Git::submodules`] as a repository of its own. And `git add` isn't offered:
//! [`Change::UpdateIndex`] with `--add --remove -z --stdin` does the same for a file.
//!
//! **Another user's repository** is refused, unless the user's own settings name it in `safe.directory`, as for `git`.
//!
//! **Not off:** the filters (such as Git LFS) and the fetching of missing objects that the *recorded* repository's
//! own settings, or the user's, ask for. Without them files would look changed that aren't. A guest can't write
//! those settings.
//!
//! **A commit is the user's own,** so [`Git::commit`] turns nothing off: it runs their hooks and signs as in their terminal, but
//! nobody is there to answer a question. It is the only one, and takes nothing but a message. (Git's own tidying up afterwards goes on
//! by itself, outside of its process group, as in a terminal.)

pub use crate::program::{AFTER, Answer, End, Ran};

use crate::acts::{Acts, Gate, Hitch, Id, New, NotDone};
use crate::credentials::Places;
use crate::program::{self, GRACE, Output, RunError, RunLimits, SAID};
use crate::read::{Links, Of, Over, ReadError, open};
use crate::system::{System, Trash};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    ffi::{OsStr, OsString},
    fmt, fs, io,
    os::unix::{
        ffi::{OsStrExt, OsStringExt},
        fs::MetadataExt,
    },
    path::{Component, Path, PathBuf},
    process::Command,
    sync::Arc,
    time::{Duration, Instant},
};

/// Larger than any of the files that say where a repository is.
const POINTER: usize = 8192;
/// And than all that the settings say of one kind.
const SETTINGS: usize = 1 << 20;
/// For a look at what became of a commit, after all of its time.
const LAST_LOOK: Duration = Duration::from_millis(500);
const _: () = assert!(GRACE.as_millis() + LAST_LOOK.as_millis() < AFTER.as_millis());

/// Where a checkout and its repository are. Keep it, and don't look for it again in a folder others can write to.
#[derive(Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Repository {
    work_tree: PathBuf,
    git_dir: PathBuf,
    common_dir: PathBuf,
}

/// (a folder can tell something, and this ends in logs)
impl fmt::Debug for Repository {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Repository(…/{})", self.work_tree.file_name().unwrap_or_default().display())
    }
}

/// The repository that a folder is in.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Found {
    pub repository: Repository,
    /// Its `.git`, or the branches of that, are in another folder, which doesn't name this checkout as a worktree of its
    /// own: a submodule, a separate git folder, a worktree that was moved, or a trap. Ask the user before you keep it.
    pub is_redirected: bool,
}

/// A submodule that is checked out.
#[derive(Clone, PartialEq, Eq)]
pub struct Submodule {
    /// Where it is in the checkout.
    pub path: PathBuf,
    /// Itself, to run commands on like on any other one. It may have submodules too.
    pub repository: Repository,
}

impl fmt::Debug for Submodule {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Submodule({:?})", self.repository)
    }
}

/// Of something that was to be changed: nothing was.
#[derive(Debug)]
pub enum GitError {
    /// There is no `git` on the user's `PATH`.
    NotInstalled,
    /// It isn't a folder, or isn't where it was when it was recorded.
    Missing(PathBuf),
    /// There is no folder for a clone, for this reason.
    NotMade(PathBuf, Hitch),
    /// It isn't what a repository has there.
    Malformed(PathBuf),
    /// It belongs to another user, whose settings `git` would follow, and the user's own don't name it as safe.
    NotOurs(PathBuf),
    /// A guest can write to the repository.
    Guest(PathBuf),
    /// It now leads to another repository than the recorded one.
    Redirected(PathBuf),
    /// An option that isn't on the command's list, or a name that looks like one.
    NotAllowed(OsString),
    /// Git can't work with it, and says this, in which there can be folders.
    Broken(PathBuf, String),
    /// All the time that it was given is over.
    TimedOut,
    /// More settings than anybody has.
    TooMuch,
    /// Its caller stopped it.
    Stopped,
    /// A signal ended it.
    Killed,
    Io(io::Error),
}

/// (by name, since this is said to people who may not know the user's folders)
impl fmt::Display for GitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotInstalled => f.write_str("there is no git on your PATH"),
            Self::Missing(path) => write!(f, "{} isn't there any more", name(path)),
            Self::NotMade(path, why) => write!(f, "{} can't be made: {why:?}", name(path)),
            Self::Malformed(path) => write!(f, "{} isn't part of a git repository", name(path)),
            Self::NotOurs(path) => write!(f, "{} belongs to another user, and git's safe.directory doesn't name the repository", name(path)),
            Self::Guest(path) => write!(f, "a sandbox can write to {}", name(path)),
            Self::Redirected(path) => write!(f, "{} leads to another repository now", name(path)),
            Self::Broken(path, _) => write!(f, "git can't work with {} as it is, and says why if it is asked there", name(path)),
            Self::NotAllowed(option) => write!(f, "git isn't started with {} here", option.display()),
            Self::TimedOut => f.write_str("git took too long and was stopped"),
            Self::TooMuch => f.write_str("git's answer is too large"),
            Self::Stopped => f.write_str("git was stopped"),
            Self::Killed => f.write_str("git was ended by a signal"),
            Self::Io(error) => error.fmt(f),
        }
    }
}

/// `r/.git` for a git folder, and else its last part.
fn name(path: &Path) -> String {
    let own = path.file_name().unwrap_or(path.as_os_str()).to_string_lossy();
    let above = path.parent().and_then(Path::file_name).filter(|_| own == ".git");
    above.map_or_else(|| own.clone().into_owned(), |above| format!("{}/{own}", above.to_string_lossy()))
}

impl std::error::Error for GitError {}

impl From<io::Error> for GitError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

impl From<RunError> for GitError {
    fn from(error: RunError) -> Self {
        match error {
            RunError::TimedOut => Self::TimedOut,
            RunError::TooMuch => Self::TooMuch,
            RunError::Stopped => Self::Stopped,
            RunError::Killed => Self::Killed,
            RunError::Io(error) => Self::Io(error),
        }
    }
}

/// What is there, or `None`. **What can't be looked at isn't gone:** that is an error.
fn there<T>(it: io::Result<T>) -> Result<Option<T>, GitError> {
    match it {
        Err(why) if matches!(why.kind(), io::ErrorKind::NotFound | io::ErrorKind::NotADirectory) => Ok(None),
        it => Ok(Some(it?)),
    }
}
/// The same for what has to be there.
fn real(path: &Path) -> Result<PathBuf, GitError> {
    there(path.canonicalize())?.ok_or_else(|| GitError::Missing(path.into()))
}

/// The repository whose checkout starts at `work_tree`, if one does. `owner` is as in [`pointer`].
fn look_at(work_tree: &Path, owner: Option<u32>) -> Result<Option<Found>, GitError> {
    let dot = work_tree.join(".git");
    let Some(about) = there(dot.symlink_metadata())? else { return Ok(None) };
    let git_dir = if about.is_file() { pointer(&dot, "gitdir: ", work_tree, owner)?.ok_or_else(|| GitError::Missing(dot.clone()))? } else { real(&dot)? };
    let common_dir = common_dir(&git_dir, owner)?;
    let is_folder = |name: &str| Ok::<_, GitError>(there(common_dir.join(name).metadata())?.is_some_and(|it| it.is_dir()));
    if !(there(git_dir.join("HEAD").symlink_metadata())?.is_some() && is_folder("objects")? && is_folder("refs")?) {
        // (only a folder with this name: git passes it over too)
        return if about.is_dir() { Ok(None) } else { Err(GitError::Malformed(git_dir)) };
    }
    let is_worktree = || {
        let back = pointer(&git_dir.join("gitdir"), "", &git_dir, owner);
        git_dir.parent() == Some(&common_dir.join("worktrees")) && matches!((back, dot.canonicalize()), (Ok(Some(back)), Ok(dot)) if back == dot)
    };
    let is_redirected = !(about.is_dir() && common_dir == git_dir) && !is_worktree();
    Ok(Some(Found { repository: Repository { work_tree: work_tree.into(), git_dir, common_dir }, is_redirected }))
}

/// The place that a file of git's names after `start`, read as git does: all that comes then but the ends of lines at the end, so a
/// name keeps its spaces. `None` if there is no such file. The file has to belong to `owner`, if there is one.
fn pointer(file: &Path, start: &str, within: &Path, owner: Option<u32>) -> Result<Option<PathBuf>, GitError> {
    let malformed = || GitError::Malformed(file.into());
    let mut open = match open(file, Links::Refuse, Of::SignIn) {
        Err(ReadError::Missing) => return Ok(None),
        Err(ReadError::Io(why)) => return Err(why.into()),
        file => file.map_err(|_| malformed())?,
    };
    if owner.is_some_and(|owner| owner != open.owner()) {
        return Err(GitError::NotOurs(file.into()));
    }
    let text = open.read_unchanged(POINTER).map_err(|_| malformed())?;
    let end = text.iter().rposition(|byte| !matches!(byte, b'\n' | b'\r')).map_or(0, |last| last + 1);
    let path = text[..end].strip_prefix(start.as_bytes()).filter(|path| !path.is_empty());
    let path = within.join(OsStr::from_bytes(path.ok_or_else(malformed)?));
    real(&path).map(Some)
}

/// The folder with the branches and objects of `git_dir`: another one, if that is a worktree's.
fn common_dir(git_dir: &Path, owner: Option<u32>) -> Result<PathBuf, GitError> {
    Ok(pointer(&git_dir.join("commondir"), "", git_dir, owner)?.unwrap_or_else(|| git_dir.into()))
}

impl Repository {
    /// The checkout's top folder.
    pub fn work_tree(&self) -> &Path {
        &self.work_tree
    }

    /// The checkout's own git folder, with its index.
    pub fn git_dir(&self) -> &Path {
        &self.git_dir
    }

    /// The git folder that all worktrees of the repository share.
    pub fn common_dir(&self) -> &Path {
        &self.common_dir
    }

    /// The shared git directory, with no checkout. A linked checkout of a bare repository can remove even itself from here.
    pub fn without_checkout(&self) -> Self {
        Self { work_tree: self.common_dir.clone(), git_dir: self.common_dir.clone(), common_dir: self.common_dir.clone() }
    }

    /// Whether it still is what was recorded, belongs to `owner`, if there is one, and no guest can write to it.
    fn check(&self, guests: &[PathBuf], owner: Option<u32>) -> Result<(), GitError> {
        for folder in [&self.work_tree, &self.git_dir, &self.common_dir] {
            // (a link anywhere in the path changes the real one, and git follows a file in place of its folder)
            let is_it = |real: PathBuf| real == *folder;
            let about = if there(folder.canonicalize())?.is_some_and(is_it) { there(folder.symlink_metadata())? } else { None };
            let about = about.filter(|about| about.is_dir()).ok_or_else(|| GitError::Missing(folder.clone()))?;
            if *folder == self.git_dir || *folder == self.common_dir {
                if owner.is_some_and(|owner| owner != about.uid()) {
                    return Err(GitError::NotOurs(folder.clone()));
                }
                for guest in guests {
                    if is_within(folder, guest)? || is_within(guest, folder)? {
                        return Err(GitError::Guest(folder.clone()));
                    }
                }
            }
        }
        // (`GIT_COMMON_DIR` doesn't help: git still follows this file for the branches)
        if common_dir(&self.git_dir, owner)? != self.common_dir {
            return Err(GitError::Redirected(self.git_dir.clone()));
        }
        Ok(())
    }
}

/// How a git that nobody leads comes from a checkout to its repository.
#[derive(PartialEq)]
struct Start {
    /// The checkout's `.git` is a file. Git tells its hooks then which repository it is (`GIT_DIR`), and otherwise not.
    is_told: bool,
    /// The folder that it comes to, and which one that is.
    folder: PathBuf,
    is: Id,
}
impl Start {
    fn is_still_there(&self) -> bool {
        // (following a link: git does, too)
        self.folder.metadata().is_ok_and(|now| Id::from(&now) == self.is)
    }
}
impl Repository {
    /// An error if it would come to another repository than this one. It runs nothing.
    fn start(&self, guests: &[PathBuf], owner: Option<u32>) -> Result<Start, GitError> {
        self.check(guests, owner)?;
        let dot = self.work_tree.join(".git");
        if look_at(&self.work_tree, owner)?.is_none_or(|found| found.repository != *self) {
            return Err(GitError::Redirected(dot));
        }
        let is_told = dot.symlink_metadata()?.is_file();
        let folder = if is_told { self.git_dir.clone() } else { dot };
        Ok(Start { is: Id::from(&folder.metadata()?), is_told, folder })
    }
}

/// Whether `path` is `folder` or in it, told by the folders themselves and not by how they are written.
fn is_within(path: &Path, folder: &Path) -> io::Result<bool> {
    let (path, folder) = match (path.canonicalize(), folder.metadata()) {
        (Ok(path), Ok(folder)) => (path, folder),
        // (what isn't there can't be written to)
        (Err(error), _) | (_, Err(error)) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
        (Err(error), _) | (_, Err(error)) => return Err(error),
    };
    for above in path.ancestors() {
        let above = above.metadata()?;
        if (above.dev(), above.ino()) == (folder.dev(), folder.ino()) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// What only looks. None of these reaches the network by itself, and an alias can't take their names.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Look {
    /// A file as a commit or the index has it: `blob`, and `HEAD:a/b` or `:a/b`. (`git show` would do the same, and with a commit it
    /// starts `gpg.program`, if the repository's settings want signatures shown.)
    CatFile,
    CheckIgnore,
    Diff,
    ForEachRef,
    LsFiles,
    MergeBase,
    RevList,
    RevParse,
    ShowRef,
    Status,
    SymbolicRef,
    Worktrees,
}
/// What changes something: the index, files, branches, or which checkouts there are.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Change {
    Apply,
    /// Makes one, or deletes some.
    Branch,
    /// Writes files out of the index, where nothing is.
    CheckoutIndex,
    Rm,
    /// To stage files, in place of `git add` (the module says why).
    UpdateIndex,
    WorktreeAdd,
    /// Gives a checkout another folder, where nothing is: into one that is there, git moves it.
    WorktreeMove,
    WorktreePrune,
    WorktreeRemove,
}

/// One question to git, with what follows its name. What begins with `-` has to be one of the few options that this one may have,
/// unless it comes after a `--`: put that before names that others choose, and always before the names of branches to delete. Paths
/// mean the files with these very names.
#[derive(Clone, PartialEq, Eq)]
pub struct Ask<C> {
    what: C,
    args: Vec<OsString>,
    input: Vec<u8>,
}
impl<C: Kind> Ask<C> {
    pub fn new(what: C, args: impl IntoIterator<Item = impl AsRef<OsStr>>) -> Self {
        Self { what, args: args.into_iter().map(|arg| arg.as_ref().to_owned()).collect(), input: Vec::new() }
    }

    /// With this to read.
    pub fn reads(self, input: impl Into<Vec<u8>>) -> Self {
        Self { input: input.into(), ..self }
    }

    /// As one would type it: [`typed`].
    pub fn typed(&self) -> String {
        typed(self.what.rule().typed.iter().map(OsStr::new).chain(self.args.iter().map(OsString::as_os_str)))
    }

    pub fn input(&self) -> &[u8] {
        &self.input
    }

    /// Whether git may be asked this. It needs no git to say so.
    pub fn check(&self) -> Result<(), GitError> {
        // (no name of anything has one, and no program can be given one)
        if let Some(arg) = self.args.iter().find(|arg| arg.as_bytes().contains(&0)) {
            return Err(GitError::NotAllowed(arg.clone()));
        }
        let rule = self.what.rule();
        let names = self.args.iter().position(|arg| arg == "--");
        let is_option = |arg: &&OsString| arg.as_bytes().starts_with(b"-");
        for arg in self.args[..names.unwrap_or(self.args.len())].iter().filter(is_option) {
            let is_listed = rule.options.iter().any(|option| if option.ends_with('=') { arg.as_bytes().starts_with(option.as_bytes()) } else { arg == option });
            // (a branch may have the name of an option that deletes the others)
            let is_name = rule.typed == ["branch"] && names.is_none();
            // (it asks `gpg.program`. A branch in the format may have any name)
            let has_signature = rule.typed == ["for-each-ref"] && ["(signature", "(*signature"].iter().any(|field| arg.to_string_lossy().contains(field));
            if !is_listed || is_name || has_signature {
                return Err(GitError::NotAllowed(arg.clone()));
            }
        }
        // (with a second name it leads the first one there)
        let changes = rule.typed == ["symbolic-ref"] && self.args.iter().filter(|arg| !is_option(arg)).count() > 1;
        if changes { Err(GitError::NotAllowed(self.args.last().cloned().unwrap_or_default())) } else { Ok(()) }
    }
}
/// Words in one line, so that no two lists of them look the same: one that isn't plain, as with a space in it, is in quotes.
pub fn typed<'a>(words: impl IntoIterator<Item = &'a OsStr>) -> String {
    let is_plain = |word: &&str| !word.is_empty() && !word.contains(|it: char| it.is_whitespace() || it.is_control() || "\"'\\".contains(it));
    let quoted = |word: &OsStr| word.to_str().filter(is_plain).map_or_else(|| format!("{word:?}"), Into::into);
    words.into_iter().map(quoted).collect::<Vec<_>>().join(" ")
}
/// (the names in it are the user's, and this ends in logs)
impl<C: Kind> fmt::Debug for Ask<C> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?}({} arguments)", self.what, self.args.len())
    }
}

/// [`Look`] or [`Change`].
pub trait Kind: Copy + fmt::Debug {
    fn rule(self) -> Rule;
}
/// How git is asked for something.
pub struct Rule {
    /// Its name.
    typed: &'static [&'static str],
    /// What it always gets.
    always: &'static [&'static str],
    /// The options that it may get. One that ends with `=` takes any value. With others some commands start a program that the
    /// repository names (`status -v`, `apply -3`) or write a file (`diff --output`).
    options: &'static [&'static str],
}
impl Rule {
    const fn of(typed: &'static [&'static str], options: &'static [&'static str]) -> Self {
        Self { typed, always: &[], options }
    }
}
impl Kind for Look {
    fn rule(self) -> Rule {
        match self {
            Self::CatFile => Rule::of(&["cat-file"], &["-e", "-s", "-t"]),
            Self::CheckIgnore => Rule::of(&["check-ignore"], &["--stdin", "-z"]),
            Self::Diff => Rule {
                typed: &["diff"],
                always: &["--ignore-submodules=dirty", "--submodule=short", "--no-ext-diff", "--no-textconv"],
                // (`--unified` is a number of lines, in place of the one that the user's settings have)
                options: &["--cached", "--diff-filter=R", "--name-status", "--no-color", "--numstat", "--unified=", "-M", "-z"],
            },
            Self::ForEachRef => Rule::of(&["for-each-ref"], &["--format=", "--merged="]),
            Self::LsFiles => Rule::of(&["ls-files"], &["--cached", "--deleted", "--exclude-standard", "--others", "--stage", "-z"]),
            Self::MergeBase => Rule::of(&["merge-base"], &["--is-ancestor"]),
            Self::RevList => Rule::of(&["rev-list"], &["--branches", "--count", "--left-right", "--not", "--remotes", "--tags"]),
            Self::RevParse => Rule::of(&["rev-parse"], &["--absolute-git-dir", "--quiet", "--show-toplevel", "--verify", "-q"]),
            Self::ShowRef => Rule::of(&["show-ref"], &["--verify", "-q"]),
            Self::Status => Rule {
                typed: &["status"],
                always: &["--ignore-submodules=dirty"],
                options: &["--branch", "--ignored=matching", "--porcelain=v1", "--porcelain=v2", "--untracked-files=all", "--untracked-files=normal", "-z"],
            },
            Self::SymbolicRef => Rule::of(&["symbolic-ref"], &["--short", "-q"]),
            Self::Worktrees => Rule::of(&["worktree", "list"], &["--porcelain", "-z"]),
        }
    }
}
impl Kind for Change {
    fn rule(self) -> Rule {
        match self {
            Self::Apply => Rule::of(&["apply"], &["--cached", "--whitespace=nowarn", "-R"]),
            Self::Branch => Rule::of(&["branch"], &["-d", "-D"]),
            // (without `--force` it never writes over what is there)
            Self::CheckoutIndex => Rule::of(&["checkout-index"], &["-u"]),
            Self::Rm => Rule::of(&["rm"], &["--cached", "--ignore-unmatch", "-q"]),
            // (these change the index alone, and no file: `--force-remove` takes a name out of it, whatever the file has; `--replace` one
            // that is a folder now, or was one, as `git add` does; `--cacheinfo` gives it an entry, and refuses such a name without that)
            Self::UpdateIndex => Rule::of(&["update-index"], &["--add", "--cacheinfo", "--force-remove", "--remove", "--replace", "--stdin", "-z"]),
            Self::WorktreeAdd => Rule::of(&["worktree", "add"], &["--detach", "--quiet", "-b", "-q"]),
            Self::WorktreeMove => Rule::of(&["worktree", "move"], &[]),
            Self::WorktreePrune => Rule::of(&["worktree", "prune"], &[]),
            Self::WorktreeRemove => Rule::of(&["worktree", "remove"], &["--force"]),
        }
    }
}

/// What came of a git that was to change something. It was begun.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Did<P = PathBuf> {
    pub ran: Ran,
    /// `index.lock` in the checkout's git folder, if git didn't end well and it is there now. Git left it, or another git has it and is at
    /// work. Nobody takes it away. (A checkout that was being made or removed is looked for where it was to be. The lock of a branch isn't
    /// looked for: the next git that meets it says so.)
    pub left: Option<P>,
}
impl<P> Did<P> {
    /// Whether git says that all of it is done.
    pub fn is_done(&self) -> bool {
        self.ran.end == End::Code(0)
    }
}
/// What a checkout has checked out after a commit.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Head {
    /// Another commit than before: the new one, or one that somebody made in that very moment. It is there whatever became of git: a hook
    /// that comes after it can have failed, or taken too long.
    New(String),
    AsBefore,
    /// Nobody can tell, so there may be a commit.
    Unknown(Unsure),
}
/// Why nobody can tell what became of a commit.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Unsure {
    /// Git doesn't say what is checked out.
    NoAnswer,
    /// The checkout's git folder isn't there any more, or another one is. The commit can be in either.
    Exchanged,
}
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Committed<P = PathBuf> {
    pub did: Did<P>,
    pub head: Head,
}

/// What a clone is to be. Of `branch` and `at` it can have one. Without either it has checked out whatever the other one has.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct CloneAs {
    pub branch: Option<String>,
    /// The commit that it has checked out, and no branch, whatever becomes of the other one meanwhile. By its whole number: a name can
    /// lead to another one in the next moment.
    pub at: Option<String>,
    /// It has no objects of its own, so it is quickly made, and only good as long as the other one is there.
    pub borrows: bool,
}
impl CloneAs {
    /// Whether git may be asked for it. It needs no git to say so.
    pub fn check(&self) -> Result<(), GitError> {
        let is_number = |at: &String| matches!(at.len(), 40 | 64) && at.bytes().all(|byte| byte.is_ascii_hexdigit());
        let wrong = self.at.as_ref().filter(|at| self.branch.is_some() || !is_number(at));
        wrong.map_or(Ok(()), |at| Err(GitError::NotAllowed(at.into())))
    }
}
/// What came of a clone, once a folder was made for it. **Whose the folder is and whether the clone is done are two answers.**
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Cloned<P = PathBuf> {
    /// How it ended: `Code(0)` only if every git that it takes has ended so. One that never began ends with 127 as in a shell, or as it was
    /// kept from it, and `said` is why.
    pub ran: Ran,
    /// That folder, whatever is in it, and only by this is it known later as Deckhand's own. `None`: it isn't there any more, or another
    /// one is. (One that can't be looked at just now is.) If nothing came of the clone, that is as it should be: one that stayed empty was taken away again.
    pub is: Option<Id>,
    /// Where something is that came of making the folder, if not even that was done. It has another name than the clone was to have, or is
    /// in a folder that somebody moved.
    pub left: Option<P>,
}
impl<P> Cloned<P> {
    /// Whether all of it is done, and there.
    pub fn is_done(&self) -> bool {
        self.ran.end == End::Code(0) && self.is.is_some()
    }
}

/// The user's `git`, for some time and as long as `gate` lets it: all that it is asked in that time, one after the other. Whoever has
/// the system makes one: `system::git`.
pub struct Git<G> {
    /// All of the user's own environment, as their login shell has it. Its `PATH` says which `git`.
    env: Arc<BTreeMap<String, String>>,
    /// All folders that a guest can write to now.
    guests: Vec<PathBuf>,
    until: Instant,
    gate: G,
}

const ALWAYS: &[&str] = &["--no-pager", "--no-optional-locks", "-c", "core.fsmonitor=false", "-c", "core.hooksPath=/dev/null", "-c", "submodule.recurse=false", "-c", "status.submoduleSummary=false"];

/// What each question gets, but for those that aren't about paths: they mean the files with these very names.
const NAMES: &str = "--literal-pathspecs";

/// Variables of the environment that would lead `git` to another repository, or change what it does with this one.
const NOT_INHERITED: [&str; 19] = [
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_ATTR_SOURCE",
    "GIT_COMMON_DIR",
    "GIT_CONFIG",
    "GIT_CONFIG_PARAMETERS",
    "GIT_DIR",
    "GIT_EXTERNAL_DIFF",
    "GIT_GLOB_PATHSPECS",
    "GIT_GRAFT_FILE",
    "GIT_ICASE_PATHSPECS",
    "GIT_INDEX_FILE",
    "GIT_LITERAL_PATHSPECS",
    "GIT_NAMESPACE",
    "GIT_NOGLOB_PATHSPECS",
    "GIT_OBJECT_DIRECTORY",
    "GIT_PREFIX",
    "GIT_REPLACE_REF_BASE",
    "GIT_SHALLOW_FILE",
    "GIT_WORK_TREE",
];

fn me() -> u32 {
    rustix::process::geteuid().as_raw()
}

impl<G: Gate> Git<G> {
    /// All that it is asked has come to its end `within` this time from now, and what became of it is said at most [`AFTER`] later.
    pub(crate) fn new(env: Arc<BTreeMap<String, String>>, guests: Vec<PathBuf>, within: Duration, gate: G) -> Self {
        Self { env, guests, until: program::until(within), gate }
    }

    /// Time left for work sharing this git's deadline, including non-git programs.
    pub fn remaining(&self) -> Duration {
        self.until.saturating_duration_since(Instant::now())
    }

    /// The repository that `folder` is in, if any. The folder has to be one the user trusts.
    pub fn find(&self, folder: &Path) -> Result<Option<Found>, GitError> {
        self.through(|| self.find_as(me(), folder))
    }

    /// The submodules of a checkout that are checked out themselves. Where a submodule's git folder is follows from
    /// the repository, or it is in the submodule: what the submodule says about it isn't asked, since a guest may have
    /// written that. One that `.gitmodules` doesn't have isn't there.
    pub fn submodules(&self, repository: &Repository) -> Result<Vec<Submodule>, GitError> {
        self.through(|| self.checked_out(repository))
    }

    /// Asks git something at the top of the checkout. An exit code other than 0 isn't an error here. Of the answer it gives so many
    /// bytes at most, and says if there was more.
    pub fn ask(&self, repository: &Repository, ask: &Ask<Look>, most: usize) -> Result<Answer, GitError> {
        ask.check()?;
        self.through(|| {
            self.check(repository)?;
            self.answer(repository, ask, most)
        })
    }

    /// Has git change something there. **An error: it never began, and nothing was done.**
    pub fn change(&self, repository: &Repository, ask: &Ask<Change>) -> Result<Did, GitError> {
        ask.check()?;
        self.through(|| {
            self.check(repository)?;
            let git = self.question(repository, ask, true)?;
            let ran = self.act(git, &ask.input, self.begin(SAID)?)?;
            Ok(did(ran, repository.git_dir.join(LOCK)))
        })
    }

    /// Makes a clone in a folder of its own that wasn't there, in one that is. An error: as in [`Self::change`], and nothing is there.
    pub fn clone_to(&self, repository: &Repository, to: &Path, how: &CloneAs) -> Result<Cloned, GitError> {
        how.check()?;
        self.through(|| {
            self.check(repository)?;
            let hooks = self.hooks(repository)?;
            let mut git = self.bare_command()?;
            // (from nowhere, so that no other repository's settings count)
            git.args(ALWAYS).args(["clone", "--quiet", "--no-recurse-submodules"]).current_dir("/").env("GIT_CEILING_DIRECTORIES", to.parent().unwrap_or(to));
            git.args(how.borrows.then_some("--shared")).args(how.at.is_some().then_some("--no-checkout"));
            git.args(how.branch.iter().map(|branch| format!("--branch={branch}")));
            // (the recorded folder, and not the checkout, whose `.git` can lead elsewhere by now)
            git.arg("--").arg(&repository.git_dir).arg(to);
            switch_off(&mut git, hooks.clone());

            // Git takes an empty folder that somebody else made for its own. So this makes one, which fails where anything is
            // (no sign-in and no Trash has to do with that)
            let mut acts = Acts { drive: System::new(&Places::default(), Trash::Folder(PathBuf::new())), gate: Within(self) };
            let is = match acts.make(to, &New::Folder { mode: 0o777, files: Vec::new() }) {
                Ok(made) => made.id,
                Err(NotDone { why, left }) => {
                    // (or there is no time left)
                    let why = self.begin(0).err().filter(|_| why == Hitch::Stopped).unwrap_or(GitError::NotMade(to.into(), why));
                    return left.map(|left| Cloned { ran: not_run(&why), is: None, left: Some(left.at) }).ok_or(why);
                }
            };
            // From here on something is there. An error is only that it has gone again
            let now = || is_still(to, is);
            let take_away = || drop(now().is_ok_and(|is_it| is_it).then(|| fs::remove_dir(to))); // (one with anything in it stays)
            let begun = self.act_in(to, is, git);
            let is_done = begun.as_ref().is_ok_and(|ran| ran.end == End::Code(0));
            let begun = match &how.at {
                Some(commit) if is_done => Ok(self.check_out(to, commit, hooks).and_then(|git| self.act_in(to, is, git)).unwrap_or_else(|why| not_run(&why))),
                _ => begun,
            };
            if !begun.as_ref().is_ok_and(|ran| ran.end == End::Code(0)) {
                take_away();
            }
            let is = now().unwrap_or(true).then_some(is);
            let ran = if is.is_some() { begun.unwrap_or_else(|why| not_run(&why)) } else { begun? };
            Ok(Cloned { ran, is, left: None })
        })
    }
    /// The second half of a clone.
    fn check_out(&self, clone: &Path, commit: &str, hooks: Vec<OsString>) -> Result<Command, GitError> {
        let git_dir = clone.join(".git");
        let mut git = self.command(&Repository { work_tree: clone.into(), common_dir: git_dir.clone(), git_dir })?;
        git.args(["checkout", "--quiet", "--detach", commit]);
        switch_off(&mut git, hooks);
        Ok(git)
    }
    /// Has it work in that very folder. An error: it never began.
    fn act_in(&self, folder: &Path, is: Id, git: Command) -> Result<Ran, GitError> {
        let limits = self.begin(SAID)?;
        // (nothing is asked or begun between this look and git)
        if is_still(folder, is)? { self.act(git, b"", limits) } else { Err(GitError::Missing(folder.into())) }
    }

    /// Commits what is staged, with this message, as if the user did it in a terminal in the checkout: with their environment, their
    /// hooks and their signature. Nobody can answer what one of those asks. An error: as in [`Self::change`].
    ///
    /// **It stays in the repository that was named,** and its hooks see what they see in a terminal. Where `.git` is a file, git is told
    /// what is in it, as it tells its hooks. Where it is a folder, git has to find that by itself, or a hook that asks about another
    /// repository gets this one: so whoever puts another folder in its place in the moment between the last look at it and git's own has
    /// the commit there, and the answer is [`Unsure::Exchanged`], since that folder is looked at again afterwards.
    pub fn commit(&self, repository: &Repository, message: &str) -> Result<Committed, GitError> {
        self.through(|| {
            let owner = self.owner(repository)?;
            let start = repository.start(&self.guests, owner)?;
            let before = self.head(repository, self.begin(SETTINGS)?, &|| self.gate.is_stopped())?;
            let mut git = self.users_command()?;
            git.args(["commit", "-F", "-"]).current_dir(&repository.work_tree);
            let limits = self.begin(SAID)?;
            // (nothing is asked or begun between this look and git)
            if repository.start(&self.guests, owner)? != start {
                return Err(GitError::Redirected(start.folder));
            }
            if start.is_told {
                git.env("GIT_DIR", &repository.git_dir);
            }
            let ran = self.act(git, message.as_bytes(), limits)?;
            // (also if there is no time left, or nobody wants to know)
            let last = RunLimits { time: LAST_LOOK, grace: Duration::ZERO, output: SETTINGS };
            let now = self.head(repository, last, &|| false);
            let head = match now {
                // (looked at last, so that both times it is this one's `HEAD` that was asked)
                _ if !start.is_still_there() => Head::Unknown(Unsure::Exchanged),
                Ok(now) if now == before => Head::AsBefore,
                Ok(Some(new)) => Head::New(new),
                Ok(None) | Err(_) => Head::Unknown(Unsure::NoAnswer),
            };
            Ok(Committed { did: did(ran, repository.git_dir.join(LOCK)), head })
        })
    }

    // ---- what they are made of, once the gate is open

    fn through<T>(&self, act: impl FnOnce() -> Result<T, GitError>) -> Result<T, GitError> {
        let (mut act, mut done) = (Some(act), Err(GitError::Stopped));
        self.gate.through(&mut || {
            if let Some(act) = act.take() {
                done = self.begin(0).and_then(|_| act());
            }
        });
        done
    }

    fn begin(&self, output: usize) -> Result<RunLimits, GitError> {
        Ok(program::begin(&self.gate, self.until, output)?)
    }

    /// Runs what changes something.
    fn act(&self, git: Command, input: &[u8], limits: RunLimits) -> Result<Ran, GitError> {
        Ok(program::act(git, input, limits, &|| self.gate.is_stopped())?)
    }

    /// Runs what only looks.
    fn run(&self, git: Command, input: &[u8]) -> Result<Output, GitError> {
        Ok(program::run(git, input, self.begin(SETTINGS)?, &|| self.gate.is_stopped())?)
    }

    fn answer(&self, repository: &Repository, ask: &Ask<Look>, most: usize) -> Result<Answer, GitError> {
        // (`diff` writes the index: it notes that a file has only another time, in spite of `--no-optional-locks`, and without that such
        // a file looks changed. That runs hooks)
        let git = self.question(repository, ask, ask.what == Look::Diff)?;
        Ok(program::ask(git, &ask.input, self.begin(most)?, &|| self.gate.is_stopped())?)
    }

    /// What `HEAD` is. `None`: there is no commit yet.
    fn head(&self, repository: &Repository, limits: RunLimits, stop: &dyn Fn() -> bool) -> Result<Option<String>, GitError> {
        let ask = Ask::new(Look::RevParse, ["--verify", "-q", "HEAD"]);
        let output = program::run(self.question(repository, &ask, false)?, b"", limits, stop)?;
        match output.code {
            0 => Ok(Some(String::from_utf8_lossy(&output.bytes).trim().into())),
            1 => Ok(None),
            _ => Err(GitError::Broken(repository.work_tree.clone(), output.errors)),
        }
    }

    fn find_as(&self, me: u32, folder: &Path) -> Result<Option<Found>, GitError> {
        let real = real(folder)?;
        for work_tree in real.ancestors() {
            self.begin(0)?;
            let found = self.allowed(me, work_tree, |owner| {
                let found = look_at(work_tree, owner)?;
                found.as_ref().map_or(Ok(()), |found| found.repository.check(&self.guests, owner))?;
                Ok(found)
            })?;
            if found.is_some() {
                return Ok(found);
            }
        }
        Ok(None)
    }

    fn checked_out(&self, repository: &Repository) -> Result<Vec<Submodule>, GitError> {
        self.check(repository)?;
        let file = repository.work_tree.join(".gitmodules");
        let settings = match open(&file, Links::Refuse, Of::SignIn).and_then(|mut file| file.read(SETTINGS, Over::Refuse)) {
            Err(ReadError::Missing) => return Ok(Vec::new()),
            settings => settings.map_err(|_| GitError::Malformed(file.clone()))?.bytes,
        };
        let is_inside = |path: &Path| path.components().all(|part| matches!(part, Component::Normal(_))) && !path.as_os_str().is_empty();
        let output = self.config(&repository.work_tree, &["--file", "-", "--get-regexp", r"^submodule\..*\.path$"], &settings)?;
        if output.code > 1 {
            return Err(GitError::Malformed(file));
        }
        let mut names = Vec::new();
        for entry in output.bytes.split(|byte| *byte == 0).filter(|entry| !entry.is_empty()) {
            // "submodule.<name>.path" and its value. (A key without one ends right there)
            let at = entry.iter().position(|byte| *byte == b'\n').ok_or_else(|| GitError::Malformed(file.clone()))?;
            let name = Path::new(OsStr::from_bytes(&entry["submodule.".len()..at - ".path".len()]));
            let path = Path::new(OsStr::from_bytes(&entry[at + 1..]));
            if is_inside(name) && is_inside(path) {
                names.push((path, name));
            }
        }
        if names.is_empty() {
            return Ok(Vec::new());
        }
        let args = ["-z", "--stage", "--"].map(OsStr::new).into_iter().chain(names.iter().map(|(path, _)| path.as_os_str()));
        let output = self.answer(repository, &Ask::new(Look::LsFiles, args), SETTINGS)?;
        if output.code.ok_or(GitError::TooMuch)? != 0 {
            return Err(GitError::Broken(repository.work_tree.clone(), output.errors));
        }
        let is_one = |path: &Path| output.out.split(|byte| *byte == 0).any(|line| line.starts_with(b"160000 ") && line.ends_with(&[b"\t", path.as_os_str().as_bytes()].concat()));
        let mut submodules = Vec::new();
        for (path, name) in names {
            self.begin(0)?;
            let work_tree = repository.work_tree.join(path);
            let Some(dot) = there(work_tree.join(".git").symlink_metadata())? else { continue };
            let git_dir = if dot.is_dir() { work_tree.join(".git") } else { repository.git_dir.join("modules").join(name) };
            let is_new = !submodules.iter().any(|known: &Submodule| known.path == path);
            if is_new && is_one(path) && there(git_dir.join("HEAD").symlink_metadata())?.is_some() {
                // (it is no worktree of another one. If it became one, no command runs on it)
                submodules.push(Submodule { path: path.into(), repository: Repository { work_tree, common_dir: git_dir.clone(), git_dir } });
            }
        }
        Ok(submodules)
    }

    fn check(&self, repository: &Repository) -> Result<(), GitError> {
        self.owner(repository).map(drop)
    }
    /// The same, and whose it has to be: this user's, or anyone's (`None`), if the user's settings allow that.
    fn owner(&self, repository: &Repository) -> Result<Option<u32>, GitError> {
        self.allowed(me(), &repository.work_tree, |owner| repository.check(&self.guests, owner).map(|()| owner))
    }

    /// Does `look` for a repository of this user's, and then for anyone's, if the user's settings allow that.
    fn allowed<T>(&self, me: u32, work_tree: &Path, look: impl Fn(Option<u32>) -> Result<T, GitError>) -> Result<T, GitError> {
        match look(Some(me)) {
            Err(GitError::NotOurs(_)) if self.is_safe(work_tree)? => look(None),
            result => result,
        }
    }

    /// Whether `safe.directory` names a checkout, by git's own rules. Git doesn't ask it when it is told where the
    /// repository is. Only the settings of the user and the machine count: a repository can't vouch for itself.
    fn is_safe(&self, work_tree: &Path) -> Result<bool, GitError> {
        let output = self.config(work_tree, &["--type=path", "--get-all", "safe.directory"], b"")?;
        // (none, or settings that can't be read)
        if output.code != 0 {
            return Ok(false);
        }
        let mut is_safe = false;
        let real = |path| Path::new(OsStr::from_bytes(path)).canonicalize();
        let output = output.bytes.strip_suffix(b"\0").unwrap_or_default();
        for named in output.split(|byte| *byte == 0) {
            is_safe = match named {
                b"" => false, // none of those before
                // (the second: at the top of the checkout, which is where it runs)
                b"*" | b"." | b"/*" => true,
                relative if !relative.starts_with(b"/") => is_safe,
                named => match named.strip_suffix(b"/*") {
                    Some(above) => is_safe || real(above).is_ok_and(|above| work_tree != above && work_tree.starts_with(above)),
                    None => is_safe || real(named).is_ok_and(|named| named == work_tree),
                },
            };
        }
        Ok(is_safe)
    }

    /// `ask`, at the top of the checkout.
    fn question<C: Kind>(&self, repository: &Repository, ask: &Ask<C>, runs_hooks: bool) -> Result<Command, GitError> {
        let hooks = if runs_hooks { self.hooks(repository)? } else { Vec::new() };
        let rule = ask.what.rule();
        let mut git = self.command(repository)?;
        if rule.typed != ["check-ignore"] {
            git.arg(NAMES); // (it refuses the flag, and takes no patterns)
        }
        git.args(rule.typed).args(rule.always).args(&ask.args);
        switch_off(&mut git, hooks);
        Ok(git)
    }

    /// The hooks that the settings name (git 2.54 and later). `core.hooksPath` doesn't turn them off, and nothing
    /// turns off all of them.
    fn hooks(&self, repository: &Repository) -> Result<Vec<OsString>, GitError> {
        let mut git = self.command(repository)?;
        git.args(["config", "-z", "--name-only", "--get-regexp", r"^hook\."]).env("GIT_CONFIG_COUNT", "0");
        let output = self.run(git, b"")?;
        match output.code {
            0 => {}
            1 => return Ok(Vec::new()), // none
            _ => return Err(GitError::Broken(repository.work_tree.clone(), output.errors)),
        }
        // "hook.<name>.<setting>"
        let ends = |key: &[u8]| key.iter().rposition(|byte| *byte == b'.').filter(|end| *end > "hook.".len());
        let mut hooks: Vec<_> = output.bytes.split(|byte| *byte == 0).filter_map(|key| ends(key).map(|end| OsString::from_vec(key[..end].into()))).collect();
        hooks.sort();
        hooks.dedup();
        Ok(hooks)
    }

    fn command(&self, repository: &Repository) -> Result<Command, GitError> {
        let mut git = self.bare_command()?;
        git.args(ALWAYS).arg("--git-dir").arg(&repository.git_dir).current_dir(&repository.work_tree);
        if repository.work_tree != repository.common_dir {
            git.arg("--work-tree").arg(&repository.work_tree);
        }
        Ok(git)
    }

    /// Asks for settings without those of any repository, also not of the one that `within` is in.
    fn config(&self, within: &Path, args: &[&str], input: &[u8]) -> Result<Output, GitError> {
        let mut git = self.bare_command()?;
        git.args(["config", "-z"]).args(args).current_dir(within).env("GIT_DIR", "/dev/null").env("GIT_CONFIG_COUNT", "0");
        self.run(git, input)
    }

    /// Without the folders on the user's `PATH` that depend on where git starts, such as `./node_modules/.bin`: a repository could have
    /// a `git` or a `git-lfs` of its own there.
    fn bare_command(&self) -> Result<Command, GitError> {
        let mut git = self.users_command()?;
        git.env("PATH", program::whole_paths(self.path()).collect::<Vec<_>>().join(":"));
        Ok(git)
    }

    /// With all of their environment, but for what leads to another repository. It asks nobody for a password.
    fn users_command(&self) -> Result<Command, GitError> {
        let mut git = Command::new(program::on_path("git", self.path()).ok_or(GitError::NotInstalled)?);
        git.env_clear().envs(self.env.iter().filter(|(name, _)| !NOT_INHERITED.contains(&name.as_str()))).env("GIT_TERMINAL_PROMPT", "0");
        Ok(git)
    }

    fn path(&self) -> &str {
        self.env.get("PATH").map_or("", String::as_str)
    }
}

/// For an act on the disk in the middle of one of git's: the gate is open already, and the time is git's.
struct Within<'a, G>(&'a Git<G>);
impl<G> Clone for Within<'_, G> {
    fn clone(&self) -> Self {
        Self(self.0)
    }
}
impl<G: Gate> Gate for Within<'_, G> {
    fn through(&self, act: &mut dyn FnMut()) -> bool {
        act();
        true
    }
    fn goes_on(&self) -> bool {
        self.0.begin(0).is_ok()
    }
    fn is_stopped(&self) -> bool {
        self.0.gate.is_stopped()
    }
}

/// Whether that folder is there, and no other one with its name.
fn is_still(at: &Path, is: Id) -> Result<bool, GitError> {
    Ok(there(at.symlink_metadata())?.is_some_and(|now| Id::from(&now) == is))
}
/// For a git that never began, where something is there all the same.
fn not_run(why: &GitError) -> Ran {
    let end = match why {
        GitError::Stopped => End::Stopped,
        GitError::TimedOut => End::TimeUp,
        _ => End::Code(127),
    };
    Ran { end, said: why.to_string().into(), cut: false }
}

/// What git holds while it changes the index.
const LOCK: &str = "index.lock";

fn did(ran: Ran, left: PathBuf) -> Did {
    // (or it can't be looked at)
    let is_there = ran.end != End::Code(0) && !matches!(there(left.symlink_metadata()), Ok(None));
    Did { ran, left: is_there.then_some(left) }
}

/// By the environment, since a hook may have a "=" in its name.
fn switch_off(git: &mut Command, hooks: Vec<OsString>) {
    git.env("GIT_CONFIG_COUNT", hooks.len().to_string());
    for (n, mut key) in hooks.into_iter().enumerate() {
        key.push(".enabled");
        git.env(format!("GIT_CONFIG_KEY_{n}"), key).env(format!("GIT_CONFIG_VALUE_{n}"), "false");
    }
}

#[cfg(test)]
mod tests;
