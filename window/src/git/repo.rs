//! The branches of a checkout, how the one it is on stands to the other side, and what the user does with
//! them. Nothing here is ever forced, and nothing is stashed: what git refuses is told in words.
//!
//! A press is about what the user saw: [`Seen`] goes to the panel with the [`State`] and comes back with each
//! request, and [`still`] is the one place that compares it, right before anything is done, and again after a
//! fetch and after checks that take long ([`changes`]). Refs have their full names from the list to the command.
//!
//! What a merge, a rebase or their end would write over is looked for first ([`lost`]): git itself keeps no
//! ignored file, and `rebase --abort` keeps nothing at all.
//!
//! Every call runs git and waits for it: never on the window's thread.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::hash::{BuildHasher as _, RandomState};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use super::run::{Failed, Git, redact, ssh_command};

/// A real network, and a large repository. The user can stop it before.
const NETWORK_TIMEOUT: Duration = Duration::from_secs(30 * 60);
/// What is done here, with the hooks that run at it.
const HERE_TIMEOUT: Duration = Duration::from_secs(10 * 60);
/// All refs of a repository that has very many, or all of its files' names.
const LIST_MAX: usize = 64 << 20;
/// Of what git said, this many lines are shown.
const SAID_LINES: usize = 20;

/// A checkout that is looked at, until `stop` says that nobody waits for it any more.
#[derive(Clone, Copy)]
pub struct At<'a> {
    pub root: &'a Path,
    pub stop: &'a dyn Fn() -> bool,
}

impl<'a> At<'a> {
    pub fn new(root: &'a Path, stop: &'a dyn Fn() -> bool) -> Self {
        Self { root, stop }
    }

    pub fn git(&self) -> Git<'a> {
        Git::looks(self.root).until(self.stop)
    }

    /// The one line git answers. None: it answers that there is none, by its exit code and without a word.
    pub fn line(&self, args: &[&str]) -> Result<Option<String>, Failed> {
        match self.git().run(args, 1 << 20) {
            Ok(said) => Ok(Some(String::from_utf8_lossy(&said).trim_end_matches('\n').to_owned()).filter(|said| !said.is_empty())),
            Err(Failed::Exit(said)) if said.is_empty() => Ok(None),
            Err(why) => Err(why),
        }
    }

    /// Names, each with a NUL behind it.
    fn names(&self, args: &[&str]) -> Result<Vec<String>, Failed> {
        Ok(split(&self.git().within(HERE_TIMEOUT).run(args, LIST_MAX)?))
    }

    /// The commit a ref is at.
    pub fn commit(&self, name: &str) -> Result<Option<String>, Failed> {
        self.line(&["rev-parse", "-q", "--verify", "--end-of-options", name])
    }
}

fn split(said: &[u8]) -> Vec<String> {
    String::from_utf8_lossy(said).split('\0').filter(|name| !name.is_empty()).map(str::to_owned).collect()
}

/// The top folder of the checkout `folder` is in.
pub fn top(folder: &Path, stop: &dyn Fn() -> bool) -> Result<PathBuf, String> {
    asked(folder, stop, &["rev-parse", "--show-toplevel"]).map(PathBuf::from)
}

/// What git says of the checkout `folder` is in.
fn asked(folder: &Path, stop: &dyn Fn() -> bool, args: &[&str]) -> Result<String, String> {
    match At::new(folder, stop).line(args) {
        Ok(Some(said)) => Ok(said),
        Err(Failed::Exit(why)) if why.contains("not a git repository") || why.contains("must be run in a work tree") => Err("This folder is not in a Git repository".into()),
        Ok(None) => Err("This folder is not in a Git repository".into()),
        Err(why) => Err(why.to_string()),
    }
}

/// The checkout the file at `path` is in, and the file's path from the top of it.
pub fn place(path: &Path) -> Result<(PathBuf, String), String> {
    let folder = path.parent().and_then(super::real).ok_or("Its folder is gone")?;
    let root = top(&folder, &|| false)?;
    let file = folder.join(path.file_name().unwrap_or_default());
    let inside = file.strip_prefix(&root).map(super::slashed).map_err(|_| "This file is not in the checkout")?;
    Ok((root, inside))
}

/// A branch of a remote, and what is known of it here.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Place {
    /// `.`: this repository
    pub remote: String,
    /// `refs/heads/main`
    pub there: String,
    /// `refs/remotes/origin/main`
    pub known: String,
    /// The commit that is at. None: it is not there, as far as is known.
    pub at: Option<String>,
    /// Of where a push goes: the branch follows it from then on.
    #[serde(default)]
    pub follows: bool,
}

impl Place {
    /// `origin/main`; of this repository `main`.
    fn name(&self) -> String {
        let there = self.there.strip_prefix("refs/heads/").unwrap_or(&self.there);
        if self.remote == "." { there.into() } else { format!("{}/{there}", self.remote) }
    }
}

/// What a request is about. All of it has to be so still when it is done.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Seen {
    /// What HEAD is: `refs/heads/main`. None: it is detached.
    pub on: Option<String>,
    /// Its commit. None: there is none yet.
    pub at: Option<String>,
    /// What git stopped in the middle of, and between which commits.
    pub doing: Option<String>,
    /// What is pulled.
    pub upstream: Option<Place>,
    /// Where a push goes.
    pub target: Option<Place>,
    /// What is fetched from.
    pub remote: Option<String>,
    /// Stands for the addresses of all remotes ([`Settings::addresses`]).
    #[serde(default)]
    pub addresses: String,
}

/// How a checkout stands.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct State {
    pub root: PathBuf,
    /// The branch it is on; none: a detached HEAD. While it is rebased, the one that is.
    pub branch: Option<String>,
    /// Its last commit, short; none: there is none yet.
    pub head: Option<String>,
    /// The branch it follows, as `origin/main`; none, or it is gone: nothing can be pulled.
    pub upstream: Option<String>,
    /// Commits here that the upstream does not have, and there that are not here.
    pub ahead: usize,
    pub behind: usize,
    /// Where a push goes, as `origin/main`; none: it goes nowhere.
    pub target: Option<String>,
    /// How many commits a push would bring; none: the target is not there yet.
    pub unpushed: Option<usize>,
    pub remotes: Vec<String>,
    /// Why nothing can be pushed, or fetched, though there is a remote.
    pub why: Option<String>,
    /// What git stopped in the middle of: "merge", "rebase", or what the terminal is for.
    pub doing: Option<&'static str>,
    /// The files in a conflict.
    pub conflicts: usize,
    pub seen: Seen,
}

/// What of the configuration says where commits go and come from. An address may have a password in it: none
/// leaves this, and so it has no `Debug`.
struct Settings(Vec<(String, String)>);

impl Settings {
    fn read(at: &At) -> Result<Self, Failed> {
        const KEYS: &str = r"^(push\.default|remotes\..*|remote\..*\.(push|fetch|url|pushurl)|url\..*\.(insteadof|pushinsteadof)|branch\..*\.remote)$";
        let said = match at.git().run(&["config", "-z", "--get-regexp", KEYS], LIST_MAX) {
            Err(Failed::Exit(said)) if said.is_empty() => Vec::new(),
            said => said?,
        };
        Ok(Self(split(&said).iter().map(|one| one.split_once('\n').unwrap_or((one, ""))).map(|(key, value)| (key.to_owned(), value.to_owned())).collect()))
    }

    fn all<'a>(&'a self, key: &'a str) -> impl Iterator<Item = &'a str> {
        self.0.iter().filter(move |(one, _)| one == key).map(|(_, value)| value.as_str())
    }

    /// One word that is another once any address is, and tells nothing of them: its key is this run's alone.
    fn addresses(&self) -> String {
        static KEY: LazyLock<RandomState> = LazyLock::new(RandomState::new);
        let is_address = |key: &str| [".url", ".pushurl", ".insteadof", ".pushinsteadof"].iter().any(|end| key.ends_with(end));
        format!("{:016x}", KEY.hash_one(self.0.iter().filter(|(key, _)| is_address(key)).collect::<Vec<_>>()))
    }
}

/// The remote git means by `named`. One that is not there is never another; without a name it is `origin`, or the only one.
fn remote_of(named: Option<&str>, all: &[String]) -> Result<String, String> {
    match named {
        Some(named) if all.iter().any(|one| one == named) => Ok(named.into()),
        // (an address may be here too)
        Some(named) => Err(format!("This branch goes with the remote {}, which is not set up here", redact(named))),
        None if all.is_empty() => Err("This repository has no remote".into()),
        None => match all.iter().find(|one| *one == "origin").or(if all.len() == 1 { all.first() } else { None }) {
            Some(one) => Ok(one.clone()),
            None => Err("This repository has several remotes, and Git is not told which one is this branch's".into()),
        },
    }
}

/// What git says of a branch: `%(upstream)`, `%(push)` and their parts.
const STANDS: &str = "--format=%(upstream)%00%(upstream:remotename)%00%(upstream:remoteref)%00%(upstream:track,nobracket)%00%(push)%00%(push:remotename)%00%(push:remoteref)";

/// Where a push of `branch` goes: where git's configuration sends it, and only if that says nothing, to a
/// branch of its own name. An error where that cannot be told, or is no branch.
fn target(branch: &str, stands: &[String], remotes: &[String], settings: &Settings) -> Result<Place, String> {
    let [upstream, followed, there, _, push, named, mapped] = stands else { return Err("Git does not say where this branch goes".into()) };
    if named == "." {
        return Err("This branch follows one of this repository: push it in a terminal".into());
    }
    let remote = remote_of(Some(named.as_str()).filter(|named| !named.is_empty()), remotes)?;
    let own = format!("refs/heads/{branch}");
    let known = format!("refs/remotes/{remote}/{branch}");
    // (who follows one remote and pushes to another goes on to)
    let follows = settings.all(&format!("branch.{branch}.remote")).last().is_none_or(|of| of == remote);
    if settings.all(&format!("remote.{remote}.push")).next().is_some() {
        return match mapped.as_str() {
            "" => Err(format!("The push settings of {remote} leave this branch out: push it in a terminal")),
            to if to.starts_with("refs/heads/") => Ok(Place { known: if push.is_empty() { known } else { push.clone() }, there: to.into(), remote, follows: upstream.is_empty() && follows, at: None }),
            to => Err(format!("The push settings of {remote} send this branch to {to}: push it in a terminal")),
        };
    }
    if push.is_empty() && settings.all("push.default").last().is_some_and(|how| how == "nothing") {
        return Err("push.default says that nothing is pushed: push it in a terminal".into());
    }
    if !push.is_empty() && push == upstream && *followed == remote {
        return Ok(Place { there: there.clone(), known: push.clone(), remote, ..Place::default() });
    }
    Ok(Place { there: own, known: if push.is_empty() { known } else { push.clone() }, remote, follows, at: None })
}

/// What git is in the middle of.
struct Doing {
    what: &'static str,
    /// The commits it is about.
    of: String,
    /// The branch that is rebased.
    branch: Option<String>,
    /// Changes git put away for its time: it brings them back at the end, in a way that may lose them.
    stashed: bool,
    /// Where the branch was before; none: where HEAD is.
    from: Option<String>,
}

/// Where git keeps what it has of the checkout.
fn dir_of(at: &At) -> Result<PathBuf, Failed> {
    Ok(PathBuf::from(at.line(&["rev-parse", "--absolute-git-dir"])?.unwrap_or_default()))
}

/// `dir`: [`dir_of`].
fn doing(dir: &Path) -> Option<Doing> {
    for folder in ["rebase-merge", "rebase-apply"] {
        let folder = dir.join(folder);
        if folder.is_dir() {
            let read = |name: &str| std::fs::read_to_string(folder.join(name)).unwrap_or_default().trim().to_owned();
            if folder.join("applying").exists() {
                return Some(Doing { what: "am", of: String::new(), branch: None, stashed: false, from: None });
            }
            let from = read("orig-head");
            let branch = read("head-name").strip_prefix("refs/heads/").map(str::to_owned);
            return Some(Doing { what: "rebase", of: format!("{from} {}", read("onto")), branch, stashed: folder.join("autostash").exists(), from: Some(from) });
        }
    }
    let marks = [("MERGE_HEAD", "merge"), ("CHERRY_PICK_HEAD", "cherry-pick"), ("REVERT_HEAD", "revert")];
    marks.into_iter().find_map(|(mark, what)| {
        let of = std::fs::read_to_string(dir.join(mark)).ok()?.trim().to_owned();
        Some(Doing { what, of, branch: None, stashed: dir.join("MERGE_AUTOSTASH").exists(), from: None })
    })
}

pub fn state(folder: &Path, stop: &dyn Fn() -> bool) -> Result<State, String> {
    let both = asked(folder, stop, &["rev-parse", "--show-toplevel", "--absolute-git-dir"])?;
    // (more lines than two: a folder has one in its name)
    let (root, dir) = match both.split('\n').collect::<Vec<_>>()[..] {
        [root, dir] => (root.into(), dir.into()),
        _ => (top(folder, stop)?, dir_of(&At::new(folder, stop)).map_err(|why| why.to_string())?),
    };
    stands(&At::new(&root, stop), &dir).map_err(|why| why.to_string())
}

fn stands(at: &At, dir: &Path) -> Result<State, Failed> {
    let doing = doing(dir);
    let on = at.line(&["symbolic-ref", "-q", "HEAD"])?;
    let commit = at.commit("HEAD")?;
    let branch = on.as_deref().and_then(|on| on.strip_prefix("refs/heads/")).map(str::to_owned);
    let remotes: Vec<String> = at.line(&["remote"])?.map(|said| said.lines().map(str::to_owned).collect()).unwrap_or_default();
    let mut state = State {
        root: at.root.into(),
        branch: branch.clone().or_else(|| doing.as_ref()?.branch.clone()),
        head: commit.as_ref().map(|hash| hash[..hash.len().min(8)].to_owned()),
        doing: doing.as_ref().map(|doing| doing.what),
        remotes,
        ..State::default()
    };
    if doing.is_some() {
        // (as the index has it: to compare the files would run the user's filters)
        state.conflicts = unmerged(at, "--unmerged")?.len();
    }
    let settings = Settings::read(at)?;
    // (one that follows a branch of this repository has no remote of its own)
    let named = branch.as_ref().and_then(|branch| settings.0.iter().rfind(|(key, _)| *key == format!("branch.{branch}.remote"))).map(|(_, value)| value.as_str()).filter(|named| *named != ".");
    let remote = remote_of(named, &state.remotes);
    let mut seen =
        Seen { on, at: commit.clone(), doing: doing.map(|doing| format!("{} {}", doing.what, doing.of)), remote: remote.as_ref().ok().cloned(), addresses: settings.addresses(), ..Seen::default() };
    state.why = remote.err();
    if let (Some(branch), Some(commit)) = (branch, commit) {
        let said = at.git().run(&["for-each-ref", STANDS, &format!("refs/heads/{branch}")], 1 << 20)?;
        let said: Vec<String> = String::from_utf8_lossy(&said).trim_end_matches('\n').split('\0').map(str::to_owned).collect();
        if let [upstream, followed, there, track, ..] = &said[..]
            && !upstream.is_empty()
            && track != "gone"
        {
            let count = |word: &str| track.split(", ").find_map(|part| part.strip_prefix(word)?.trim().parse().ok()).unwrap_or(0);
            let place = Place { remote: followed.clone(), there: there.clone(), known: upstream.clone(), at: at.commit(upstream)?, follows: true };
            (state.upstream, state.ahead, state.behind) = (Some(place.name()), count("ahead"), count("behind"));
            seen.upstream = Some(place);
        }
        match target(&branch, &said, &state.remotes, &settings) {
            Ok(mut to) => {
                match &seen.upstream {
                    // (git counted what that does not have already)
                    Some(upstream) if upstream.known == to.known => (to.at, state.unpushed) = (upstream.at.clone(), upstream.at.as_ref().map(|_| state.ahead)),
                    _ => {
                        to.at = at.commit(&to.known)?;
                        if let Some(known) = &to.at {
                            state.unpushed = at.line(&["rev-list", "--count", &format!("{known}..{commit}"), "--"])?.and_then(|count| count.parse().ok());
                        }
                    }
                }
                state.target = Some(to.name());
                seen.target = Some(to);
            }
            Err(why) => state.why = Some(why),
        }
    }
    state.why = state.why.filter(|_| !state.remotes.is_empty());
    state.seen = seen;
    Ok(state)
}

/// How the checkout stands, if that is as the user saw it when they asked for something. `fetched`: but for
/// where the other side's branches are.
pub fn still(root: &Path, seen: &Seen, fetched: bool) -> Result<State, Trouble> {
    let now = state(root, &|| false).map_err(|why| Trouble::new("failed", why))?;
    let place = |place: &Option<Place>| place.clone().map(|place| if fetched { Place { at: None, ..place } } else { place });
    let is = &now.seen;
    let here = now.branch.clone().unwrap_or_else(|| "a detached HEAD".into());
    let other = if now.root != root {
        "This checkout is another now".into()
    } else if is.on != seen.on {
        format!("This checkout is on {here} now")
    } else if is.doing != seen.doing {
        "Git is in the middle of something else here now".into()
    } else if is.at != seen.at {
        format!("There are other commits on {here} now")
    } else if place(&is.upstream) != place(&seen.upstream) {
        format!("What {here} follows is another now")
    } else if (place(&is.target), &is.remote) != (place(&seen.target), &seen.remote) {
        format!("Where {here} is pushed to is another now")
    } else if is.addresses != seen.addresses {
        "A remote has another address now".into()
    } else {
        return Ok(now);
    };
    Err(Trouble::new("moved", format!("{other}. Nothing was done: look again")))
}

/// A branch, of this repository or, as it was last fetched, of a remote.
#[derive(Debug, PartialEq, Serialize)]
pub struct Branch {
    /// `main`; of a remote `origin/main`
    pub name: String,
    /// `refs/heads/main`
    #[serde(rename = "ref")]
    pub full: String,
    /// The commit it is at.
    pub commit: String,
    pub remote: Option<String>,
    /// What it is called without its remote.
    pub own: String,
    /// the checkout is on it
    pub here: bool,
    /// the other checkout that is on it
    pub tree: Option<String>,
    /// `refs/remotes/origin/main`
    pub upstream: Option<String>,
    /// when its last commit was made, in seconds, and what it says first
    pub at: i64,
    pub subject: String,
    /// All of it is in the branch the checkout is on, so that it may be deleted.
    pub merged: bool,
}

/// All of them, the one with the newest commit first. Not one that could be of either of two remotes.
pub fn branches(folder: &Path, stop: &dyn Fn() -> bool) -> Result<Vec<Branch>, String> {
    let root = top(folder, stop)?;
    listed(&At::new(&root, stop)).map_err(|why| why.to_string())
}

fn listed(at: &At) -> Result<Vec<Branch>, Failed> {
    let format = "--format=%(refname)%00%(symref)%00%(HEAD)%00%(worktreepath)%00%(upstream)%00%(committerdate:unix)%00%(objectname)%00%(contents:subject)";
    let said = at.git().run(&["for-each-ref", "--sort=-committerdate", format, "refs/heads", "refs/remotes"], LIST_MAX)?;
    let merged = match at.commit("HEAD")? {
        Some(head) => at.git().run(&["for-each-ref", &format!("--merged={head}"), "--format=%(refname)", "refs/heads"], LIST_MAX)?,
        None => Vec::new(),
    };
    let merged: HashSet<_> = String::from_utf8_lossy(&merged).lines().map(str::to_owned).collect();
    let remotes: Vec<String> = at.line(&["remote"])?.map(|said| said.lines().map(str::to_owned).collect()).unwrap_or_default();
    let some = |text: &str| Some(text.to_owned()).filter(|text| !text.is_empty());
    Ok(String::from_utf8_lossy(&said)
        .lines()
        .filter_map(|row| {
            let mut row = row.splitn(8, '\0');
            let mut next = || row.next();
            let (full, link, here, tree, upstream, at, commit, subject) = (next()?, next()?, next()? == "*", next()?, next()?, next()?, next()?, next()?);
            let (name, remote, own) = match full.strip_prefix("refs/heads/") {
                Some(name) => (name, None, name),
                None => {
                    // (`origin/HEAD` is only another name)
                    let name = full.strip_prefix("refs/remotes/").filter(|_| link.is_empty())?;
                    let mut of = remotes.iter().filter_map(|remote| Some((remote, name.strip_prefix(remote.as_str())?.strip_prefix('/')?)));
                    let (remote, own) = of.next().filter(|_| of.next().is_none())?;
                    (name, Some(remote.clone()), own)
                }
            };
            Some(Branch {
                name: name.into(),
                remote,
                own: own.into(),
                here,
                tree: some(tree).filter(|_| !here),
                upstream: some(upstream),
                at: at.parse().unwrap_or(0),
                subject: subject.into(),
                merged: merged.contains(full),
                commit: commit.into(),
                full: full.into(),
            })
        })
        .collect())
}

/// Whether git takes `name` for the branch of that name, and for nothing else: `-` is the branch before, `@` is HEAD.
fn is_plain(at: &At, name: &str) -> Result<bool, Failed> {
    // (it says the name of the branch before for `@{-1}`)
    match at.line(&["check-ref-format", "--branch", name]) {
        Ok(said) => Ok(name != "@" && said.as_deref() == Some(name)),
        Err(Failed::Exit(_)) => Ok(false),
        Err(why) => Err(why),
    }
}

/// Why a new branch cannot have this name; none: it can.
pub fn name_problem(folder: &Path, name: &str, stop: &dyn Fn() -> bool) -> Result<Option<&'static str>, Failed> {
    let at = At::new(folder, stop);
    if !is_plain(&at, name)? {
        return Ok(Some("Git takes no branch of this name"));
    }
    Ok(at.commit(&format!("refs/heads/{name}"))?.map(|_| "There is a branch of this name"))
}

// ---- what the user does ----

/// Why something was not done, for the panel to say and to offer the way on.
#[derive(Debug, Default, PartialEq, Serialize)]
pub struct Trouble {
    /// "sign_in", "pull_first", "apart", "in_the_way", "would_lose", "conflict", "stopped", "unsaved", "moved" or "failed"
    pub kind: &'static str,
    pub why: String,
    /// git's own words, without a password in them
    #[serde(skip_serializing_if = "String::is_empty")]
    pub said: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<String>,
}

impl Trouble {
    pub fn new(kind: &'static str, why: impl Into<String>) -> Self {
        Self { kind, why: why.into(), ..Self::default() }
    }
}

const SIGN_IN: &[&str] = &[
    "could not read Username",
    "could not read Password",
    "terminal prompts disabled",
    "Authentication failed",
    "Permission denied (",
    "Host key verification failed",
    "Invalid username or",
    "HTTP Basic: Access denied",
];
const UNREACHED: &[&str] = &["Could not resolve host", "Couldn't connect", "Connection refused", "Connection timed out", "Operation timed out", "Network is unreachable", "No route to host"];

impl From<Failed> for Trouble {
    fn from(failed: Failed) -> Self {
        let said = match failed {
            Failed::Exit(said) => said,
            Failed::Stopped => return Self::new("stopped", "Stopped"),
            other => return Self::new("failed", other.to_string()),
        };
        let has = |words: &[&str]| words.iter().any(|word| said.contains(word));
        // (git indents the files that are in its way, and nothing else, by a tab)
        let files: Vec<String> = if has(&["would be overwritten by", "would lose untracked files", "would be removed by"]) {
            said.lines().filter_map(|line| Some(line.strip_prefix('\t')?.trim().to_owned())).collect()
        } else {
            Vec::new()
        };
        let (kind, why) = if !files.is_empty() {
            ("in_the_way", "These files have changes that would be lost".to_owned())
        } else if has(SIGN_IN) {
            ("sign_in", "Git needs a password or a key".to_owned())
        } else if has(&["(fetch first)", "(non-fast-forward)", "(needs force)", "(stale info)"]) {
            ("pull_first", "The other side has commits that are not here: pull first".to_owned())
        } else if has(&["Not possible to fast-forward"]) {
            ("apart", "Both sides have commits of their own".to_owned())
        } else if has(UNREACHED) {
            ("failed", "The other side cannot be reached".to_owned())
        } else if has(&[".lock': File exists"]) {
            ("failed", "Another Git command is at work here: try again".to_owned())
        } else if has(&["even though it is merged to HEAD"]) {
            ("failed", "The branch it follows does not have all of its commits: it stays".to_owned())
        } else if has(&["is not fully merged"]) {
            ("failed", "Not all of its commits are merged: it stays".to_owned())
        } else {
            // what a server says is worth more than that git failed for it, but not how far it is
            let of = |word: &'static str| {
                said.lines().filter(|line| !line.contains("% (") && !line.trim_end().ends_with("done.")).filter_map(move |line| Some(line.strip_prefix(word)?.trim())).find(|line| !line.is_empty())
            };
            let why = of("remote: ").or_else(|| of("fatal: ")).or_else(|| of("error: ")).or(said.lines().last()).unwrap_or("Git did not say why");
            ("failed", why.trim().to_owned())
        };
        let lines: Vec<&str> = said.lines().map(|line| line.rsplit('\r').next().unwrap_or(line).trim_end()).filter(|line| !line.is_empty() && !line.starts_with("hint:")).collect();
        let said = lines[lines.len().saturating_sub(SAID_LINES)..].join("\n");
        Self { kind, why, said, files }
    }
}

type Done = Result<(), Trouble>;

fn refused(why: impl Into<String>) -> Trouble {
    Trouble::new("failed", why)
}

/// Whether the user stopped it, and who hears how far it is.
pub struct Watch<'a> {
    pub stop: &'a dyn Fn() -> bool,
    pub hears: &'a mut dyn FnMut(&str),
}

/// What is done in the checkout itself is never stopped half way.
fn here(root: &Path) -> Git<'static> {
    Git::acts(root, None).within(HERE_TIMEOUT)
}

/// The same after checks that take as long as the repository is large, if the checkout is still as it was before them.
fn changes(now: &State) -> Result<Git<'static>, Trouble> {
    still(&now.root, &now.seen, false)?;
    Ok(here(&now.root))
}

fn there(root: &Path, args: &[&str], watch: &mut Watch) -> Done {
    let ssh = ssh_command(root);
    Ok(Git::acts(root, ssh.as_deref()).within(NETWORK_TIMEOUT).until(watch.stop).telling(watch.hears).does(args)?)
}

/// A branch the user chose: its full name, and the commit it was at.
#[derive(Clone, Debug, Deserialize)]
pub struct Named {
    #[serde(rename = "ref")]
    pub full: String,
    pub commit: String,
}

impl Named {
    /// Its name without `refs/heads/` or `refs/remotes/`, if it is where it was.
    fn still(&self, root: &Path) -> Result<&str, Trouble> {
        let short = ["refs/heads/", "refs/remotes/"].iter().find_map(|kind| self.full.strip_prefix(kind)).ok_or_else(|| refused(format!("{} is no branch", self.full)))?;
        match At::new(root, &|| false).commit(&self.full)? {
            None => Err(Trouble::new("moved", format!("There is no branch {short} any more"))),
            Some(now) if now != self.commit => Err(Trouble::new("moved", format!("There are other commits on {short} now. Nothing was done: look again"))),
            Some(_) => Ok(short),
        }
    }

    /// The same of one of this repository, which git takes by its short name alone.
    fn own(&self, root: &Path) -> Result<&str, Trouble> {
        let short = self.still(root)?;
        if !self.full.starts_with("refs/heads/") || !is_plain(&At::new(root, &|| false), short)? {
            return Err(refused(format!("Git takes “{short}” for something else than this branch: use a terminal")));
        }
        Ok(short)
    }
}

/// Git leaves an ignored file as little to be written over as any other.
const SWITCH: [&str; 3] = ["switch", "--no-guess", "--no-overwrite-ignore"];

pub fn switch(now: &State, branch: &Named) -> Done {
    let name = branch.own(&now.root)?;
    Ok(here(&now.root).does(&[&SWITCH[..], &["--end-of-options", name]].concat())?)
}

/// A new branch, and the checkout goes on it. `from`: another branch it starts at; none: from here.
/// `follows`: it is that one's own.
pub fn create(now: &State, name: &str, from: Option<&Named>, follows: bool) -> Done {
    if let Some(why) = name_problem(&now.root, name, &|| false)? {
        return Err(refused(why));
    }
    let mut args = [&SWITCH[..], &["--create", name]].concat();
    if let Some(from) = from {
        from.still(&now.root)?;
    }
    args.extend(match from {
        Some(from) if follows => vec!["--track", &from.full],
        // (`branch.autoSetupMerge` may have it follow what it starts at)
        Some(from) => vec!["--no-track", &from.commit],
        None => vec!["--no-track"],
    });
    Ok(here(&now.root).does(&args)?)
}

/// Only one whose commits are all in the branch the checkout is on. (`-d` alone takes one that is in its own
/// upstream too.)
pub fn delete(now: &State, branch: &Named) -> Done {
    let name = branch.own(&now.root)?;
    let head = now.seen.at.as_deref().unwrap_or_default();
    match Git::looks(&now.root).run(&["merge-base", "--is-ancestor", &branch.commit, head], 1 << 16) {
        Ok(_) => {
            let git = changes(now)?;
            branch.still(&now.root)?;
            Ok(git.does(&["branch", "-d", "--end-of-options", name])?)
        }
        Err(Failed::Exit(said)) if said.is_empty() => Err(refused(format!("Not all of its commits are in {}: it stays", now.branch.as_deref().unwrap_or("HEAD")))),
        Err(why) => Err(why.into()),
    }
}

/// Of the branch's remote; `pull`: of what it follows.
pub fn fetch(now: &State, pull: bool, watch: &mut Watch) -> Done {
    let remote = if pull {
        &now.seen.upstream.as_ref().ok_or_else(|| refused("This branch follows none that could be pulled"))?.remote
    } else {
        now.seen.remote.as_ref().ok_or_else(|| refused(now.why.clone().unwrap_or_else(|| "This repository has no remote".into())))?
    };
    if remote == "." {
        return Ok(()); // it follows a branch of this repository
    }
    let settings = Settings::read(&At::new(&now.root, &|| false))?;
    // only what is known of the other side may become another by it: no branch or tag of this repository
    let outside = |spec: &str| !spec.starts_with('^') && spec.split_once(':').is_some_and(|(_, to)| !to.is_empty() && !to.starts_with("refs/remotes/"));
    if settings.all(&format!("remote.{remote}.fetch")).any(outside) || settings.all(&format!("remotes.{}", remote.to_lowercase())).next().is_some() {
        return Err(refused(format!("The fetch settings of {remote} change more than what is known of it: fetch in a terminal")));
    }
    there(&now.root, &["fetch", "--progress", "--no-recurse-submodules", "--no-prune-tags", "--end-of-options", remote], watch)
}

/// How the commits of the other side come into the branch.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum How {
    /// Only when there are none here that are not there.
    Forward,
    Merge,
    Rebase,
}

/// The second half of a pull, once it is fetched: `now` is how it stands since. A conflict stays as git leaves it.
pub fn join(now: &State, how: How) -> Done {
    let root = &now.root;
    let (Some(from), Some(theirs), Some(ours)) = (&now.seen.upstream, now.seen.upstream.as_ref().and_then(|from| from.at.as_deref()), now.seen.at.as_deref()) else {
        return Err(refused("This branch follows none that could be pulled"));
    };
    if now.doing.is_some() {
        return Err(refused("Git is in the middle of something here: finish that first"));
    }
    if how != How::Forward {
        // (a fast-forward keeps ignored files itself)
        nothing_in_the_way(root, comes(root, ours, theirs, how)?, &BTreeSet::new())?;
    }
    let branch = now.branch.as_deref().unwrap_or_default();
    let options = format!("branch.{branch}.mergeOptions");
    let into = if matches!(branch, "main" | "master") { String::new() } else { format!(" into {branch}") };
    let says = format!("Merge {}branch '{}'{into}", if from.remote == "." { "" } else { "remote-tracking " }, from.name());
    let merge = ["merge", "--no-autostash", "--no-overwrite-ignore", "--no-edit", "--no-stat", "--no-squash", "--commit"];
    let git = changes(now)?;
    let done = match how {
        How::Forward => git.with(&options, "").does(&[&merge[..], &["--ff-only", theirs]].concat()),
        How::Merge => git.with(&options, "").does(&[&merge[..], &["--ff", "--strategy=ort", "-m", &says, theirs]].concat()),
        // (a file that is put elsewhere because its folder was renamed there is one nobody looked for)
        How::Rebase => git.with("merge.directoryRenames", "false").does(&["rebase", "--merge", "--no-autostash", "--no-update-refs", "--no-autosquash", "--no-fork-point", "--no-stat", theirs]),
    };
    done.map_err(|failed| {
        let trouble = Trouble::from(failed);
        match state(root, &|| false) {
            Ok(State { doing: Some("merge" | "rebase"), conflicts, .. }) => {
                let why = if conflicts > 0 { "Some files have changes from both sides".into() } else { trouble.why };
                Trouble { kind: "conflict", why, ..trouble }
            }
            _ => trouble,
        }
    })
}

/// The branch goes to its own place on the other side, which it follows from then on if it was not there.
/// Where that was.
pub fn push(now: &State, watch: &mut Watch) -> Result<String, Trouble> {
    let on = now.seen.on.as_deref().filter(|on| on.starts_with("refs/heads/")).ok_or_else(|| refused("No branch is checked out"))?;
    let to = now.seen.target.as_ref().ok_or_else(|| refused(now.why.clone().unwrap_or_else(|| "This repository has no remote".into())))?;
    let mut args = vec!["push", "--progress", "--no-follow-tags", "--no-recurse-submodules"];
    if to.follows && to.at.is_none() {
        args.push("--set-upstream");
    }
    // (the whole refspec: whatever the configuration would push besides, or by force, is not)
    let refs = format!("{on}:{}", to.there);
    args.extend(["--end-of-options", &to.remote, &refs]);
    there(&now.root, &args, watch)?;
    Ok(to.name())
}

/// Back to before the merge or the rebase that stopped.
pub fn abort(now: &State) -> Done {
    let at = At::new(&now.root, &|| false);
    let Some(Doing { what: what @ ("merge" | "rebase"), stashed, from, .. }) = doing(&dir_of(&at)?) else {
        return Err(refused("There is no merge or rebase to abort"));
    };
    if stashed {
        return Err(refused(format!("Git put changes away for the time of this {what}, and might not get them back: finish or abort it in a terminal")));
    }
    lost(&at, what, from.as_deref().unwrap_or("HEAD"))?;
    Ok(changes(now)?.does(&[what, "--abort"])?)
}

// ---- what would be lost ----

/// The files git has in a conflict (`--unmerged`), or that were in one until they were settled (`--resolve-undo`).
fn unmerged(at: &At, which: &str) -> Result<BTreeSet<String>, Failed> {
    // <mode> <object> <stage>\t<path>
    Ok(at.names(&["ls-files", which, "-z"])?.iter().filter_map(|one| Some(one.split_once('\t')?.1.to_owned())).collect())
}

/// Refuses an abort that would take more back than what the merge or the rebase did, and how its conflicts
/// were settled. `from`: the commit it goes back to.
fn lost(at: &At, what: &str, from: &str) -> Done {
    let settled: BTreeSet<_> = unmerged(at, "--unmerged")?.into_iter().chain(unmerged(at, "--resolve-undo")?).collect();
    // git's own word on what it left in the files as it stopped; without one all that is not committed counts
    let left = if at.commit("AUTO_MERGE")?.is_some() { "AUTO_MERGE" } else { "HEAD" };
    let differs = |args: &[&str]| at.names(&[&["diff", "--name-only", "-z", "--no-renames", "--no-ext-diff", "--no-textconv"], args].concat());
    let mut other: BTreeSet<String> = differs(&["--cached", left, "--"])?.into_iter().collect();
    if what == "rebase" {
        // (a merge leaves what is not staged, or stops at it)
        other.extend(differs(&[left, "--"])?);
        // (and those git was told not to look at)
        other.extend(at.names(&["ls-files", "-v", "-z"])?.iter().filter(|one| one.starts_with(|tag: char| tag.is_ascii_lowercase())).map(|one| one[2..].to_owned()));
    }
    let other: Vec<String> = other.difference(&settled).cloned().collect();
    if !other.is_empty() {
        let why = format!("These files have changes that are not of the {what}, and would be lost");
        return Err(Trouble { files: other, ..Trouble::new("would_lose", why) });
    }
    // what comes back is not in the index now: something else may be in its place
    nothing_in_the_way(at.root, differs(&["--cached", "--diff-filter=D", from, "--"])?, &settled)
}

/// The paths that are written while `theirs` is joined with `ours`, but for those `ours` has.
fn comes(root: &Path, ours: &str, theirs: &str, how: How) -> Result<Vec<String>, Trouble> {
    let at = At::new(root, &|| false);
    let new = |to: &str| at.names(&["diff-tree", "-r", "-z", "--name-only", "--no-renames", "--diff-filter=A", ours, to]);
    let mut all = new(theirs)?;
    if how == How::Rebase {
        // each commit of the branch is made again, also one whose files are gone since
        all.extend(at.names(&["log", "--format=", "--name-only", "-z", "--no-renames", "-m", &format!("{theirs}..{ours}"), "--"])?);
    } else {
        // git tells what the merge makes, without a touch of the files
        let made = here(root).or(1).run(&["merge-tree", "--write-tree", "--no-messages", "--name-only", "-z", ours, theirs], LIST_MAX);
        let made = made.ok().and_then(|made| split(&made).into_iter().next()).ok_or_else(|| refused("What the merge would change cannot be told: merge in a terminal"))?;
        all.extend(new(&made)?);
    }
    Ok(all)
}

/// Refuses when something that git does not have is where one of `paths` is to be written, or a folder of it.
fn nothing_in_the_way(root: &Path, paths: Vec<String>, but: &BTreeSet<String>) -> Done {
    let at = At::new(root, &|| false);
    let unknown = |why: std::io::Error| refused(format!("Whether a file is in the way cannot be told: {why}"));
    let is = |path: &str| match std::fs::symlink_metadata(root.join(path)) {
        Ok(is) => Ok(Some(is.is_dir())),
        Err(why) if matches!(why.kind(), std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory) => Ok(None),
        Err(why) => Err(unknown(why)),
    };
    let mut folders: HashMap<String, Option<bool>> = HashMap::new();
    let mut found = BTreeSet::new();
    'paths: for path in paths.iter().filter(|path| !but.contains(*path)) {
        for (end, _) in path.match_indices('/') {
            let folder = &path[..end];
            let known = match folders.get(folder) {
                Some(known) => *known,
                None => *folders.entry(folder.into()).or_insert(is(folder)?),
            };
            match known {
                Some(true) => {}
                Some(false) => {
                    found.insert(folder.to_owned());
                    continue 'paths;
                }
                None => continue 'paths,
            }
        }
        match is(path)? {
            None => {}
            Some(false) => drop(found.insert(path.clone())),
            // a folder where a file comes: what is in it goes, ignored or not
            Some(true) => found.extend(at.names(&["ls-files", "--others", "-z", "--", path])?),
        }
    }
    if found.is_empty() {
        return Ok(());
    }
    // git looks after its own files, also after one that this disk has by other letters too
    let tracked: HashSet<String> = at.names(&["ls-files", "-z"])?.into_iter().collect();
    let mut by_letters: HashMap<String, Vec<&String>> = HashMap::new();
    tracked.iter().for_each(|name| by_letters.entry(name.to_lowercase()).or_default().push(name));
    let is_gits = |name: &String| tracked.contains(name) || by_letters.get(&name.to_lowercase()).is_some_and(|all| all.iter().any(|one| is_same_file(&root.join(one), &root.join(name))));
    let files: Vec<String> = found.into_iter().filter(|name| !is_gits(name)).collect();
    if files.is_empty() { Ok(()) } else { Err(Trouble { files, ..Trouble::new("would_lose", "Git does not have these files, and would write over them") }) }
}

/// Whether two names are of one file on the disk; not when that cannot be told.
#[cfg(unix)]
fn is_same_file(one: &Path, other: &Path) -> bool {
    use std::os::unix::fs::MetadataExt as _;
    let place = |path: &Path| std::fs::symlink_metadata(path).ok().map(|is| (is.dev(), is.ino()));
    place(one).is_some_and(|at| place(other) == Some(at))
}

#[cfg(not(unix))]
fn is_same_file(one: &Path, other: &Path) -> bool {
    !one.is_symlink() && !other.is_symlink() && deckhand_find::same_file(one, other)
}

/// How far git is, of what it says on its way: `Receiving objects:  45% (9/20)`.
pub fn progress(said: &str) -> Option<u32> {
    let last = said.split(['\r', '\n']).rev().find(|line| line.contains("% ("))?;
    last.split_once('%')?.0.rsplit([' ', ':']).next()?.parse().ok()
}

#[cfg(test)]
mod tests;
