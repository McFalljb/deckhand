//! The one way Deckhand starts the user's `git`: on a repository it wrote down before, without the programs that a
//! folder could make it run.
//!
//! [`Git::find`] looks for the repository of a folder once, when the user adds a project or Deckhand makes a worktree.
//! After that [`Git::run`] names the recorded folders to `git`, which never looks for itself, and refuses a
//! repository that a guest can write to or that was turned into a pointer to another one.
//!
//! **Off, whatever the settings say:** `core.fsmonitor`, hooks in files and in the settings, pagers, programs that
//! show or merge differences or check signatures, and everything that runs `git` *in* a submodule, where its own
//! settings name programs. For that each [`Command`] gets only a few options, and any other is an error before `git`
//! starts. So `status` and `diff` show a submodule whose commit moved, and not what is changed inside it: look at each
//! of [`Git::submodules`] as a repository of its own. And `git add` isn't offered: [`Command::UpdateIndex`] with
//! `--add --remove -z --stdin` does the same for a file.
//!
//! **Another user's repository** is refused, unless the user's own settings name it in `safe.directory`, as for `git`.
//!
//! **Not off:** the filters (such as Git LFS) and the fetching of missing objects that the *recorded* repository's
//! own settings, or the user's, ask for. Without them files would look changed that aren't. A guest can't write
//! those settings. And the user's own commit isn't for this launcher: it runs their hooks, as in a terminal.

pub use crate::program::{End, Output, Ran, RunLimits};

use crate::program::{RunError, run};
use crate::read::{Links, Of, Over, ReadError, open};
use serde::{Deserialize, Serialize};
use std::{
    ffi::{OsStr, OsString},
    fmt, io,
    os::unix::{
        ffi::{OsStrExt, OsStringExt},
        fs::MetadataExt,
    },
    path::{Component, Path, PathBuf},
    sync::atomic::AtomicBool,
    time::Duration,
};

/// Larger than any of the files that say where a repository is.
const POINTER: usize = 8192;

/// Where a checkout and its repository are. Keep it, and don't look for it again in a folder others can write to.
#[derive(Clone, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub struct Repository {
    work_tree: PathBuf,
    git_dir: PathBuf,
    common_dir: PathBuf,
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
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Submodule {
    /// Where it is in the checkout.
    pub path: PathBuf,
    /// Itself, to run commands on like on any other one. It may have submodules too.
    pub repository: Repository,
}

#[derive(Debug)]
pub enum GitError {
    /// It isn't a folder, or isn't where it was when it was recorded.
    Missing(PathBuf),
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
    /// It took longer than [`RunLimits::time`].
    TimedOut,
    /// More output than [`RunLimits::output`].
    TooMuch,
    /// Its caller stopped it.
    Stopped,
    /// A signal ended it.
    Killed,
    Io(io::Error),
}

impl fmt::Display for GitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Missing(path) => write!(f, "{} isn't there any more", path.display()),
            Self::Malformed(path) => write!(f, "{} isn't part of a git repository", path.display()),
            Self::NotOurs(path) => write!(f, "{} belongs to another user, and git's safe.directory doesn't name the repository", path.display()),
            Self::Guest(path) => write!(f, "a sandbox can write to {}", path.display()),
            Self::Redirected(path) => write!(f, "{} leads to another repository now", path.display()),
            Self::NotAllowed(option) => write!(f, "git isn't started with {} here", option.display()),
            Self::TimedOut => f.write_str("git took too long and was stopped"),
            Self::TooMuch => f.write_str("git's answer is too large"),
            Self::Stopped => f.write_str("git was stopped"),
            Self::Killed => f.write_str("git was ended by a signal"),
            Self::Io(error) => error.fmt(f),
        }
    }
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

/// The repository whose checkout starts at `work_tree`, if one does. `owner` is as in [`pointer`].
fn look_at(work_tree: &Path, owner: Option<u32>) -> Result<Option<Found>, GitError> {
    let dot = work_tree.join(".git");
    let Ok(about) = dot.symlink_metadata() else { return Ok(None) };
    let missing = || GitError::Missing(dot.clone());
    let git_dir = if about.is_file() { pointer(&dot, "gitdir:", work_tree, owner)?.ok_or_else(missing)? } else { dot.canonicalize().map_err(|_| missing())? };
    let common_dir = common_dir(&git_dir, owner)?;
    if !(git_dir.join("HEAD").symlink_metadata().is_ok() && common_dir.join("objects").is_dir() && common_dir.join("refs").is_dir()) {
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

/// The place that a file of git's names in its first line, after `start`. `None` if there is no such file. The file
/// has to belong to `owner`, if there is one.
fn pointer(file: &Path, start: &str, within: &Path, owner: Option<u32>) -> Result<Option<PathBuf>, GitError> {
    let malformed = || GitError::Malformed(file.into());
    let mut open = match open(file, Links::Refuse, Of::SignIn) {
        Err(ReadError::Missing) => return Ok(None),
        file => file.map_err(|_| malformed())?,
    };
    if owner.is_some_and(|owner| owner != open.owner()) {
        return Err(GitError::NotOurs(file.into()));
    }
    let text = open.read_unchanged(POINTER).map_err(|_| malformed())?;
    let line = text.split(|byte| *byte == b'\n').next().unwrap_or_default();
    let path = line.strip_prefix(start.as_bytes()).map(<[u8]>::trim_ascii).filter(|path| !path.is_empty());
    let path = within.join(OsStr::from_bytes(path.ok_or_else(malformed)?));
    path.canonicalize().map(Some).map_err(|_| GitError::Missing(path))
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

    /// Whether it still is what was recorded, belongs to `owner`, if there is one, and no guest can write to it.
    fn check(&self, guests: &[PathBuf], owner: Option<u32>) -> Result<(), GitError> {
        for folder in [&self.work_tree, &self.git_dir, &self.common_dir] {
            // (a link anywhere in the path changes the real one, and git follows a file in place of its folder)
            let about = folder.symlink_metadata().ok().filter(|about| about.is_dir() && folder.canonicalize().is_ok_and(|real| real == *folder));
            let about = about.ok_or_else(|| GitError::Missing(folder.clone()))?;
            if *folder != self.work_tree {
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

/// What `git` may be asked for, each with the few options that Deckhand needs. None of these reaches the network by
/// itself, and an alias can't take their names.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Command {
    Apply,
    Branch,
    CheckIgnore,
    Diff,
    ForEachRef,
    LsFiles,
    MergeBase,
    Restore,
    RevList,
    RevParse,
    Rm,
    ShowRef,
    Status,
    SymbolicRef,
    /// To stage files, in place of `git add` (the module says why).
    UpdateIndex,
    Worktree,
}

impl Command {
    /// Its name, and what it always gets.
    fn words(self) -> &'static [&'static str] {
        match self {
            Self::Apply => &["apply"],
            Self::Branch => &["branch"],
            Self::CheckIgnore => &["check-ignore"],
            Self::Diff => &["diff", "--ignore-submodules=dirty", "--submodule=short", "--no-ext-diff", "--no-textconv"],
            Self::ForEachRef => &["for-each-ref"],
            Self::LsFiles => &["ls-files"],
            Self::MergeBase => &["merge-base"],
            Self::Restore => &["restore"],
            Self::RevList => &["rev-list"],
            Self::RevParse => &["rev-parse"],
            Self::Rm => &["rm"],
            Self::ShowRef => &["show-ref"],
            Self::Status => &["status", "--ignore-submodules=dirty"],
            Self::SymbolicRef => &["symbolic-ref"],
            Self::UpdateIndex => &["update-index"],
            Self::Worktree => &["worktree"],
        }
    }

    /// The options that it may get. One that ends with `=` takes any value. With others some commands start a program
    /// that the repository names (`status -v`, `apply -3`) or write a file (`diff --output`).
    fn options(self) -> &'static [&'static str] {
        match self {
            Self::Apply => &["--cached", "--whitespace=nowarn", "-R"],
            Self::Branch => &["-d", "-D"],
            Self::CheckIgnore => &["--stdin", "-z"],
            Self::Diff => &["--cached", "--name-status", "--no-color", "--numstat", "-M", "-z"],
            Self::ForEachRef => &["--format=", "--merged="],
            Self::LsFiles => &["--cached", "--deleted", "--exclude-standard", "--others", "--stage", "-z"],
            Self::MergeBase => &["--is-ancestor"],
            Self::Restore => &["--source=HEAD", "--staged", "--worktree"],
            Self::RevList => &["--branches", "--count", "--left-right", "--not", "--remotes", "--tags"],
            Self::RevParse => &["--absolute-git-dir", "--quiet", "--show-toplevel", "--verify", "-q"],
            Self::Rm => &["--cached", "--ignore-unmatch", "-q"],
            Self::ShowRef => &["--verify", "-q"],
            Self::Status => &["--ignored=matching", "--porcelain=v1", "--untracked-files=all", "--untracked-files=normal", "-z"],
            Self::SymbolicRef => &["--short", "-q"],
            Self::UpdateIndex => &["--add", "--remove", "--stdin", "-z"],
            Self::Worktree => &["--detach", "--force", "--porcelain", "--quiet", "-b", "-q", "-z"],
        }
    }

    fn check(self, args: &[OsString]) -> Result<(), GitError> {
        let names = args.iter().position(|arg| arg == "--");
        for arg in args[..names.unwrap_or(args.len())].iter().filter(|arg| arg.as_bytes().starts_with(b"-")) {
            let is_listed = self.options().iter().any(|option| if option.ends_with('=') { arg.as_bytes().starts_with(option.as_bytes()) } else { arg == option });
            // (a branch may have the name of an option that deletes the others)
            let is_name = self == Self::Branch && names.is_none();
            // (it asks `gpg.program`. A branch in the format may have any name)
            let has_signature = self == Self::ForEachRef && ["(signature", "(*signature"].iter().any(|field| arg.to_string_lossy().contains(field));
            if !is_listed || is_name || has_signature {
                return Err(GitError::NotAllowed(arg.clone()));
            }
        }
        Ok(())
    }

    /// Whether it can write the index or a branch, which is when git runs hooks. `diff` can: it writes down that a
    /// file has only another time, in spite of `--no-optional-locks`, and without that such a file looks changed.
    fn may_run_hooks(self) -> bool {
        matches!(self, Self::Apply | Self::Branch | Self::Diff | Self::Restore | Self::Rm | Self::SymbolicRef | Self::UpdateIndex | Self::Worktree)
    }
}

/// How long it takes at most, once git's time is up or its caller stopped it, until it is said what became of it: git is asked to end
/// and tidies up, and then somebody looks.
pub const AFTER: Duration = Duration::from_secs(3);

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
    Restore,
    Rm,
    /// To stage files, in place of `git add` (the module says why).
    UpdateIndex,
    WorktreeAdd,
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
/// What git said.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Answer {
    /// Its exit code. Some questions are answered with it.
    pub code: i32,
    pub out: Vec<u8>,
    /// Whether there was more than `out`.
    pub cut: bool,
    /// The start of what it said was wrong.
    pub errors: String,
}

/// What came of a git that was to change something. It was begun.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Did<P = PathBuf> {
    pub ran: Ran,
    /// What is there now, if git didn't end well, and nobody takes away:
    /// - `index.lock`, in the checkout's git folder. Git left it, or another git has it and is at work;
    /// - what there is of a clone.
    ///
    /// (A checkout that was being made or removed is looked for where it was to be.)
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
    /// The new commit. It is there whatever became of git: a hook that comes after it can have failed, or taken too long.
    New(String),
    AsBefore,
    /// Nobody could tell.
    Unknown,
}
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Committed<P = PathBuf> {
    pub did: Did<P>,
    pub head: Head,
}

/// What a clone is to be.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct CloneAs {
    /// Which one it has checked out. `None`: whatever the other one has.
    pub branch: Option<String>,
    /// It has no objects of its own, so it is quickly made, and only good as long as the other one is there.
    pub borrows: bool,
}

/// How `git` is started.
#[derive(Clone, Copy, Debug)]
pub struct Git<'a> {
    /// The user's `git`, by its path, or by its name on the `PATH`.
    pub program: &'a Path,
    /// All folders that a guest can write to now.
    pub guests: &'a [PathBuf],
    pub limits: RunLimits,
}

const ALWAYS: &[&str] =
    &["--no-pager", "--no-optional-locks", "-c", "core.fsmonitor=false", "-c", "core.hooksPath=/dev/null", "-c", "submodule.recurse=false", "-c", "status.submoduleSummary=false", "--git-dir"];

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

impl Git<'_> {
    /// The repository that `folder` is in, if any. The folder has to be one the user trusts.
    pub fn find(&self, folder: &Path, stop: &AtomicBool) -> Result<Option<Found>, GitError> {
        self.find_as(me(), folder, stop)
    }

    fn find_as(&self, me: u32, folder: &Path, stop: &AtomicBool) -> Result<Option<Found>, GitError> {
        let real = folder.canonicalize().map_err(|_| GitError::Missing(folder.into()))?;
        for work_tree in real.ancestors() {
            let found = self.allowed(me, work_tree, stop, |owner| {
                let found = look_at(work_tree, owner)?;
                found.as_ref().map_or(Ok(()), |found| found.repository.check(self.guests, owner))?;
                Ok(found)
            })?;
            if found.is_some() {
                return Ok(found);
            }
        }
        Ok(None)
    }

    /// The submodules of a checkout that are checked out themselves. Where a submodule's git folder is follows from
    /// the repository, or it is in the submodule: what the submodule says about it isn't asked, since a guest may have
    /// written that. One that `.gitmodules` doesn't have isn't there.
    pub fn submodules(&self, repository: &Repository, stop: &AtomicBool) -> Result<Vec<Submodule>, GitError> {
        self.check(repository, stop)?;
        let file = repository.work_tree.join(".gitmodules");
        let settings = match open(&file, Links::Refuse, Of::SignIn).and_then(|mut file| file.read(self.limits.output, Over::Refuse)) {
            Err(ReadError::Missing) => return Ok(Vec::new()),
            settings => settings.map_err(|_| GitError::Malformed(file.clone()))?.bytes,
        };
        let is_inside = |path: &Path| path.components().all(|part| matches!(part, Component::Normal(_))) && !path.as_os_str().is_empty();
        let output = self.config(&repository.work_tree, &["--file", "-", "--get-regexp", r"^submodule\..*\.path$"], &settings, stop)?;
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
        let output = self.run(repository, Command::LsFiles, args, b"", stop)?;
        if output.code != 0 {
            return Err(io::Error::other(output.errors).into());
        }
        let is_one = |path: &Path| output.bytes.split(|byte| *byte == 0).any(|line| line.starts_with(b"160000 ") && line.ends_with(&[b"\t", path.as_os_str().as_bytes()].concat()));
        let mut submodules = Vec::new();
        for (path, name) in names {
            let work_tree = repository.work_tree.join(path);
            let Ok(dot) = work_tree.join(".git").symlink_metadata() else { continue };
            let git_dir = if dot.is_dir() { work_tree.join(".git") } else { repository.git_dir.join("modules").join(name) };
            let is_new = !submodules.iter().any(|known: &Submodule| known.path == path);
            if is_new && is_one(path) && git_dir.join("HEAD").symlink_metadata().is_ok() {
                // (it is no worktree of another one. If it became one, no command runs on it)
                submodules.push(Submodule { path: path.into(), repository: Repository { work_tree, common_dir: git_dir.clone(), git_dir } });
            }
        }
        Ok(submodules)
    }

    fn check(&self, repository: &Repository, stop: &AtomicBool) -> Result<(), GitError> {
        self.allowed(me(), &repository.work_tree, stop, |owner| repository.check(self.guests, owner))
    }

    /// Does `look` for a repository of this user's, and then for anyone's, if the user's settings allow that.
    fn allowed<T>(&self, me: u32, work_tree: &Path, stop: &AtomicBool, look: impl Fn(Option<u32>) -> Result<T, GitError>) -> Result<T, GitError> {
        match look(Some(me)) {
            Err(GitError::NotOurs(_)) if self.is_safe(work_tree, stop)? => look(None),
            result => result,
        }
    }

    /// Whether `safe.directory` names a checkout, by git's own rules. Git doesn't ask it when it is told where the
    /// repository is. Only the settings of the user and the machine count: a repository can't vouch for itself.
    fn is_safe(&self, work_tree: &Path, stop: &AtomicBool) -> Result<bool, GitError> {
        let output = self.config(work_tree, &["--type=path", "--get-all", "safe.directory"], b"", stop)?;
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

    /// Runs `command` at the top of the checkout, with `input` to read, until `stop` says otherwise. An exit code other
    /// than 0 isn't an error here.
    ///
    /// What begins with `-` has to be one of the few options that the command may get, unless it comes after a `--`: put
    /// that before names that others choose, and always before the names of branches to delete. Paths mean the files with
    /// these very names.
    pub fn run(&self, repository: &Repository, command: Command, args: impl IntoIterator<Item = impl AsRef<OsStr>>, input: &[u8], stop: &AtomicBool) -> Result<Output, GitError> {
        let args: Vec<OsString> = args.into_iter().map(|arg| arg.as_ref().to_owned()).collect();
        command.check(&args)?;
        self.check(repository, stop)?;
        let hooks = if command.may_run_hooks() { self.hooks(repository, stop)? } else { Vec::new() };
        let mut git = self.command(repository);
        if command != Command::CheckIgnore {
            git.arg("--literal-pathspecs"); // (it refuses the flag, and takes no patterns)
        }
        git.args(command.words()).args(args);
        // by the environment, since a hook may have a "=" in its name
        git.env("GIT_CONFIG_COUNT", hooks.len().to_string());
        for (n, mut key) in hooks.into_iter().enumerate() {
            key.push(".enabled");
            git.env(format!("GIT_CONFIG_KEY_{n}"), key).env(format!("GIT_CONFIG_VALUE_{n}"), "false");
        }
        Ok(run(git, input, self.limits, stop)?)
    }

    /// The hooks that the settings name (git 2.54 and later). `core.hooksPath` doesn't turn them off, and nothing
    /// turns off all of them.
    fn hooks(&self, repository: &Repository, stop: &AtomicBool) -> Result<Vec<OsString>, GitError> {
        let mut git = self.command(repository);
        git.args(["config", "-z", "--name-only", "--get-regexp", r"^hook\."]).env("GIT_CONFIG_COUNT", "0");
        let output = run(git, b"", self.limits, stop)?;
        match output.code {
            0 => {}
            1 => return Ok(Vec::new()), // none
            _ => return Err(io::Error::other(output.errors).into()),
        }
        // "hook.<name>.<setting>"
        let ends = |key: &[u8]| key.iter().rposition(|byte| *byte == b'.').filter(|end| *end > "hook.".len());
        let mut hooks: Vec<_> = output.bytes.split(|byte| *byte == 0).filter_map(|key| ends(key).map(|end| OsString::from_vec(key[..end].into()))).collect();
        hooks.sort();
        hooks.dedup();
        Ok(hooks)
    }

    fn command(&self, repository: &Repository) -> std::process::Command {
        let mut git = self.bare_command();
        git.args(ALWAYS).arg(&repository.git_dir).arg("--work-tree").arg(&repository.work_tree).current_dir(&repository.work_tree);
        git
    }

    /// Asks for settings without those of any repository, also not of the one that `within` is in.
    fn config(&self, within: &Path, args: &[&str], input: &[u8], stop: &AtomicBool) -> Result<Output, GitError> {
        let mut git = self.bare_command();
        git.args(["config", "-z"]).args(args).current_dir(within).env("GIT_DIR", "/dev/null").env("GIT_CONFIG_COUNT", "0");
        Ok(run(git, input, self.limits, stop)?)
    }

    fn bare_command(&self) -> std::process::Command {
        let mut git = std::process::Command::new(self.program);
        for name in NOT_INHERITED {
            git.env_remove(name);
        }
        git
    }
}

#[cfg(test)]
mod tests;
