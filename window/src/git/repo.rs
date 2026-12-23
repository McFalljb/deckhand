//! The branches of a checkout, how the one it is on stands to the other side, and what the user does with
//! them. Nothing here is ever forced, and nothing is stashed: what git refuses is told in words.
//!
//! Every call runs git and waits for it: never on the window's thread.

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Serialize;

use super::run::{Failed, Git, redact, ssh_command};

/// A real network, and a large repository. The user can stop it before.
const NETWORK_TIMEOUT: Duration = Duration::from_secs(30 * 60);
/// What is done here, with the hooks that run at it.
const HERE_TIMEOUT: Duration = Duration::from_secs(10 * 60);
/// All refs of a repository that has very many.
const LIST_MAX: usize = 16 << 20;
/// Of what git said, this many lines are shown.
const SAID_LINES: usize = 20;

/// The top folder of the checkout `folder` is in.
pub fn top(folder: &Path) -> Result<PathBuf, String> {
    match Git::looks(folder).run(&["rev-parse", "--show-toplevel"], 1 << 16) {
        Ok(said) => Ok(PathBuf::from(String::from_utf8_lossy(&said).trim_end_matches('\n'))),
        Err(Failed::Exit(why)) if why.contains("not a git repository") || why.contains("must be run in a work tree") => Err("This folder is not in a Git repository".into()),
        Err(why) => Err(why.to_string()),
    }
}

/// The checkout the file at `path` is in, and the file's path from the top of it.
pub fn place(path: &Path) -> Result<(PathBuf, String), String> {
    let folder = path.parent().and_then(|folder| folder.canonicalize().ok()).ok_or("Its folder is gone")?;
    let root = top(&folder)?;
    let file = folder.join(path.file_name().unwrap_or_default());
    let inside = file.strip_prefix(&root).map_err(|_| "This file is not in the checkout")?.to_string_lossy().into_owned();
    Ok((root, inside))
}

/// How a checkout stands.
#[derive(Debug, Default, PartialEq, Serialize)]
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
    /// Where a push goes, as `origin/main`; none: there is no remote.
    pub target: Option<String>,
    /// How many commits a push would bring; none: the target is not there yet.
    pub unpushed: Option<usize>,
    pub remotes: Vec<String>,
    /// What git stopped in the middle of: "merge", "rebase", or what the terminal is for.
    pub doing: Option<&'static str>,
    /// The files in a conflict.
    pub conflicts: usize,
}

fn line(git: Git, args: &[&str]) -> Option<String> {
    let said = String::from_utf8(git.run(args, 1 << 20).ok()?).ok()?;
    Some(said.trim_end_matches('\n').to_owned()).filter(|said| !said.is_empty())
}

/// Where a push of `branch` goes: the remote, the branch there, and the ref that is known of it here.
struct Target {
    remote: String,
    /// `refs/heads/main`
    there: String,
    /// `refs/remotes/origin/main`
    known: String,
}

fn remotes(root: &Path) -> Vec<String> {
    line(Git::looks(root), &["remote"]).map(|said| said.lines().map(str::to_owned).collect()).unwrap_or_default()
}

fn target(root: &Path, branch: &str, remotes: &[String]) -> Option<Target> {
    let said = line(Git::looks(root), &["for-each-ref", "--format=%(push:remotename)%00%(push)%00%(upstream)%00%(upstream:remoteref)", &format!("refs/heads/{branch}")])?;
    let mut said = said.split('\0').map(str::to_owned);
    let (named, push, upstream, there) = (said.next()?, said.next()?, said.next()?, said.next()?);
    let remote = Some(named).filter(|named| remotes.contains(named)).or_else(|| remotes.iter().find(|one| *one == "origin").or(remotes.first()).cloned())?;
    // (`push.default` may have it go to the branch that is followed, whatever that is called)
    if !push.is_empty() && push == upstream && push.starts_with(&format!("refs/remotes/{remote}/")) {
        return Some(Target { remote, there, known: push });
    }
    Some(Target { there: format!("refs/heads/{branch}"), known: format!("refs/remotes/{remote}/{branch}"), remote })
}

/// What git is in the middle of, by what it left in its folder, and the branch that is rebased.
fn doing(root: &Path) -> (Option<&'static str>, Option<String>) {
    let Some(dir) = line(Git::looks(root), &["rev-parse", "--absolute-git-dir"]).map(PathBuf::from) else { return (None, None) };
    for folder in ["rebase-merge", "rebase-apply"] {
        let folder = dir.join(folder);
        if folder.join("applying").exists() {
            return (Some("am"), None);
        }
        if folder.is_dir() {
            let name = std::fs::read_to_string(folder.join("head-name")).ok();
            return (Some("rebase"), name.and_then(|name| Some(name.trim().strip_prefix("refs/heads/")?.to_owned())));
        }
    }
    let marks = [("MERGE_HEAD", "merge"), ("CHERRY_PICK_HEAD", "cherry-pick"), ("REVERT_HEAD", "revert")];
    (marks.into_iter().find(|(mark, _)| dir.join(mark).exists()).map(|(_, what)| what), None)
}

pub fn state(folder: &Path) -> Result<State, String> {
    let root = top(folder)?;
    let (doing, rebased) = doing(&root);
    let on = line(Git::looks(&root), &["symbolic-ref", "-q", "HEAD"]).and_then(|name| Some(name.strip_prefix("refs/heads/")?.to_owned()));
    let remotes = remotes(&root);
    let mut state = State { branch: on.clone().or(rebased), head: line(Git::looks(&root), &["rev-parse", "-q", "--verify", "--short", "HEAD"]), doing, ..State::default() };
    if doing.is_some() {
        let said = Git::looks(&root).run(&["diff", "--name-only", "--diff-filter=U", "-z"], LIST_MAX).unwrap_or_default();
        state.conflicts = said.iter().filter(|byte| **byte == 0).count();
    }
    if let Some(branch) = on.filter(|_| state.head.is_some()) {
        let format = "--format=%(upstream:short)%00%(upstream:track,nobracket)";
        if let Some((upstream, track)) = line(Git::looks(&root), &["for-each-ref", format, &format!("refs/heads/{branch}")]).as_deref().and_then(|said| said.split_once('\0')) {
            let count = |word: &str| track.split(", ").find_map(|part| part.strip_prefix(word)?.trim().parse().ok()).unwrap_or(0);
            if !upstream.is_empty() && track != "gone" {
                (state.upstream, state.ahead, state.behind) = (Some(upstream.into()), count("ahead"), count("behind"));
            }
        }
        if let Some(to) = target(&root, &branch, &remotes) {
            state.unpushed = line(Git::looks(&root), &["rev-list", "--count", &format!("{}..HEAD", to.known), "--"]).and_then(|count| count.parse().ok());
            state.target = Some(format!("{}/{}", to.remote, to.there.trim_start_matches("refs/heads/")));
        }
    }
    (state.root, state.remotes) = (root, remotes);
    Ok(state)
}

/// A branch, of this repository or, as it was last fetched, of a remote.
#[derive(Debug, PartialEq, Serialize)]
pub struct Branch {
    /// `main`; of a remote `origin/main`
    pub name: String,
    pub remote: bool,
    /// the checkout is on it
    pub here: bool,
    /// the other checkout that is on it
    pub tree: Option<String>,
    pub upstream: Option<String>,
    /// when its last commit was made, in seconds, and what it says first
    pub at: i64,
    pub subject: String,
    /// All of it is in the branch the checkout is on, so that it may be deleted.
    pub merged: bool,
}

/// All of them, the one with the newest commit first.
pub fn branches(folder: &Path) -> Result<Vec<Branch>, String> {
    let root = top(folder)?;
    let format = "--format=%(refname)%00%(symref)%00%(HEAD)%00%(worktreepath)%00%(upstream:short)%00%(committerdate:unix)%00%(contents:subject)";
    let said = Git::looks(&root).run(&["for-each-ref", "--sort=-committerdate", format, "refs/heads", "refs/remotes"], LIST_MAX).map_err(|why| why.to_string())?;
    let merged = Git::looks(&root).run(&["for-each-ref", "--merged=HEAD", "--format=%(refname)", "refs/heads"], LIST_MAX).unwrap_or_default();
    let merged: std::collections::HashSet<_> = String::from_utf8_lossy(&merged).lines().map(str::to_owned).collect();
    let some = |text: &str| Some(text.to_owned()).filter(|text| !text.is_empty());
    Ok(String::from_utf8_lossy(&said)
        .lines()
        .filter_map(|row| {
            let mut row = row.splitn(7, '\0');
            let mut next = || row.next();
            let (name, link, here, tree, upstream, at, subject) = (next()?, next()?, next()? == "*", next()?, next()?, next()?, next()?);
            // (`origin/HEAD` is only another name)
            let (own, there) = (name.strip_prefix("refs/heads/"), name.strip_prefix("refs/remotes/").filter(|_| link.is_empty()));
            Some(Branch {
                name: own.or(there)?.into(),
                remote: own.is_none(),
                here,
                tree: some(tree).filter(|_| !here),
                upstream: some(upstream),
                at: at.parse().unwrap_or(0),
                subject: subject.into(),
                merged: merged.contains(name),
            })
        })
        .collect())
}

/// Why a new branch cannot have this name; none: it can.
pub fn name_problem(folder: &Path, name: &str) -> Option<&'static str> {
    // (git takes `@{-1}` for the branch before, and says its name)
    if line(Git::looks(folder), &["check-ref-format", "--branch", name]).as_deref() != Some(name) {
        return Some("Git takes no branch of this name");
    }
    has(folder, &format!("refs/heads/{name}")).then_some("There is a branch of this name")
}

fn has(folder: &Path, name: &str) -> bool {
    Git::looks(folder).run(&["show-ref", "--verify", "--quiet", "--", name], 1 << 16).is_ok()
}

// ---- what the user does ----

/// Why something was not done, for the panel to say and to offer the way on.
#[derive(Debug, Default, PartialEq, Serialize)]
pub struct Trouble {
    /// "sign_in", "pull_first", "apart", "in_the_way", "conflict", "stopped", "unsaved", or "failed"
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
            Failed::Exit(said) => redact(&said),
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

/// Whether the user stopped it, and who hears how far it is.
pub struct Watch<'a> {
    pub stop: &'a dyn Fn() -> bool,
    pub hears: &'a mut dyn FnMut(&str),
}

/// What is done in the checkout itself is never stopped half way.
fn here(root: &Path, args: &[&str]) -> Done {
    Ok(Git::acts(root, None).within(HERE_TIMEOUT).run(args, 1 << 20).map(drop)?)
}

fn there(root: &Path, args: &[&str], watch: &mut Watch) -> Done {
    let ssh = ssh_command(root);
    Ok(Git::acts(root, ssh.as_deref()).within(NETWORK_TIMEOUT).until(watch.stop).telling(watch.hears).run(args, 1 << 20).map(drop)?)
}

/// Git leaves an ignored file as little to be written over as any other.
const SWITCH: [&str; 3] = ["switch", "--no-guess", "--no-overwrite-ignore"];

pub fn switch(root: &Path, branch: &str) -> Done {
    if !has(root, &format!("refs/heads/{branch}")) {
        return Err(Trouble::new("failed", format!("There is no branch {branch} any more")));
    }
    here(root, &[&SWITCH[..], &["--end-of-options", branch]].concat())
}

/// A new branch, and the checkout goes on it. `from`: a branch, of a remote too (`origin/main`); none: from here.
/// `follows`: it is that one's own.
pub fn create(root: &Path, name: &str, from: Option<&str>, follows: bool) -> Done {
    if let Some(why) = name_problem(root, name) {
        return Err(Trouble::new("failed", why));
    }
    let start = match from {
        None => None,
        Some(from) => match ["refs/heads/", "refs/remotes/"].map(|kind| format!("{kind}{from}")).into_iter().find(|full| has(root, full)) {
            Some(full) => Some(full),
            None => return Err(Trouble::new("failed", format!("There is no branch {from} any more"))),
        },
    };
    let mut args = [&SWITCH[..], &["--create", name]].concat();
    if let Some(start) = &start {
        args.extend([if follows { "--track" } else { "--no-track" }, start]);
    }
    here(root, &args)
}

/// Only one whose commits are all in another: git refuses the rest.
pub fn delete(root: &Path, branch: &str) -> Done {
    here(root, &["branch", "-d", "--end-of-options", branch])
}

/// Of the branch's remote; of one that follows none, where it would be pushed to.
pub fn fetch(root: &Path, watch: &mut Watch) -> Done {
    let all = remotes(root);
    let on = line(Git::looks(root), &["symbolic-ref", "-q", "HEAD"]).unwrap_or_default();
    let of = line(Git::looks(root), &["for-each-ref", "--format=%(upstream:remotename)", &on]);
    if on.starts_with("refs/heads/") && of.as_deref() == Some(".") {
        return Ok(()); // it follows a branch of this repository
    }
    let Some(remote) = of.filter(|of| all.contains(of)).or_else(|| all.iter().find(|one| *one == "origin").or(all.first()).cloned()) else {
        return Err(Trouble::new("failed", "This repository has no remote"));
    };
    there(root, &["fetch", "--progress", "--end-of-options", &remote], watch)
}

/// How the commits of the other side come into the branch.
#[derive(Clone, Copy, Debug, PartialEq, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum How {
    /// Only when there are none here that are not there.
    Forward,
    Merge,
    Rebase,
}

/// The second half of a pull, once it is fetched. A conflict stays as git leaves it.
pub fn join(root: &Path, how: How) -> Done {
    let merge = ["merge", "--no-autostash", "--no-overwrite-ignore", "--no-edit"];
    let done = match how {
        How::Forward => here(root, &[&merge[..], &["--ff-only", "@{upstream}"]].concat()),
        How::Merge => here(root, &[&merge[..], &["--ff", "@{upstream}"]].concat()),
        How::Rebase => here(root, &["rebase", "--no-autostash"]),
    };
    done.map_err(|trouble| match state(root) {
        Ok(State { doing: Some("merge" | "rebase"), conflicts, .. }) => {
            let why = if conflicts > 0 { "Some files have changes from both sides".into() } else { trouble.why };
            Trouble { kind: "conflict", why, ..trouble }
        }
        _ => trouble,
    })
}

/// The branch goes to its own place on the other side, which it follows from then on if it was not there.
/// `remote`: another than git's own choice.
pub fn push(root: &Path, remote: Option<&str>, watch: &mut Watch) -> Done {
    let all = remotes(root);
    let Some(branch) = line(Git::looks(root), &["symbolic-ref", "-q", "HEAD"]).and_then(|name| Some(name.strip_prefix("refs/heads/")?.to_owned())) else {
        return Err(Trouble::new("failed", "No branch is checked out"));
    };
    let to = match remote {
        Some(remote) if all.iter().any(|one| one == remote) => Some(Target { remote: remote.into(), there: format!("refs/heads/{branch}"), known: format!("refs/remotes/{remote}/{branch}") }),
        Some(_) => None,
        None => target(root, &branch, &all),
    };
    let Some(to) = to else { return Err(Trouble::new("failed", "This repository has no such remote")) };
    let mut args = vec!["push", "--progress"];
    let follows = line(Git::looks(root), &["for-each-ref", "--format=%(upstream:remotename)", &format!("refs/heads/{branch}")]);
    // (who follows one remote and pushes to another goes on to)
    if !has(root, &to.known) && follows.is_none_or(|of| of == "." || of == to.remote) {
        args.push("--set-upstream");
    }
    // (the whole refspec: whatever the configuration would push besides, or by force, is not)
    let refs = format!("refs/heads/{branch}:{}", to.there);
    args.extend(["--end-of-options", &to.remote, &refs]);
    there(root, &args, watch)
}

/// Back to before the merge or the rebase that stopped.
pub fn abort(root: &Path) -> Done {
    match doing(root).0 {
        Some(what @ ("merge" | "rebase")) => here(root, &[what, "--abort"]),
        _ => Err(Trouble::new("failed", "There is no merge or rebase to stop")),
    }
}

/// How far git is, of what it says on its way: `Receiving objects:  45% (9/20)`.
pub fn progress(said: &str) -> Option<(String, u32)> {
    let last = said.split(['\r', '\n']).rev().find(|line| line.contains("% ("))?;
    let (what, rest) = last.trim_start_matches("remote: ").split_once(':')?;
    Some((what.trim().to_owned(), rest.split('%').next()?.trim().parse().ok()?))
}

#[cfg(test)]
mod tests;
