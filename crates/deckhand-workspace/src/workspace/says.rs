//! What git itself says: of a repository and its checkouts here, and by the same few questions of what is changed in one (`changes`).
//! Which folders those are is known before (`checkouts`), and a git that finds another repository there says nothing.

use std::{collections::BTreeSet, time::Duration};

use deckhand_files::secrets;
use deckhand_protocol::{
    command::desk::{BranchRow, WorktreeGit, WorktreeWork},
    error::{ErrorCode, Refusal},
    number::Count,
    text::{Line, Wall},
};

use crate::{
    engine::io::{
        Effect, Outside, Pool, Work,
        files::Id,
        git::{AFTER, Ask, Git, Look, Repository},
    },
    launch::UsersGit,
    model::place::Place,
};

/// No list of git's that anybody looks at is longer. (v1: `CHANGES_STATUS_MAX`)
pub const SAID_MAX: usize = 32 << 20;
/// Branches without a checkout, those with the newest commits. (v1: `WT_BRANCHES_MAX`)
const BRANCHES_MAX: usize = 100;
const WITHIN: Duration = Duration::from_secs(30);

/// The answer to a question, or `None` where git says no: there is no such thing.
pub fn ask<const N: usize>(git: &dyn Git, of: &Repository, look: Look, args: [&str; N]) -> Result<Option<Vec<u8>>, Refusal> {
    let answer = git.ask(of, &Ask::new(look, args), SAID_MAX)?;
    match answer.code {
        Some(0) => Ok(Some(answer.out)),
        Some(_) => Ok(None),
        None => Err(Refusal::new(ErrorCode::TooLarge, "Git has more to say of this repository than Deckhand can show.")),
    }
}
fn line<const N: usize>(git: &dyn Git, of: &Repository, look: Look, args: [&str; N]) -> Result<Option<String>, Refusal> {
    let said = ask(git, of, look, args)?;
    Ok(said.map(|said| String::from_utf8_lossy(&said).trim().into()).filter(|line: &String| !line.is_empty()))
}
/// For what has to have an answer.
pub fn no_answer() -> Refusal {
    Refusal::new(ErrorCode::ProgramFailed, "Git couldn't read this repository.")
}
/// The checkout in this very folder, if it still is one of that repository.
pub fn find(git: &dyn Git, folder: &Place, common: &Place) -> Result<Repository, Refusal> {
    let found = git.find(folder)?.map(|found| found.repository);
    let is_it = |it: &Repository| it.work_tree() == folder.path() && it.common_dir() == common.path();
    found.filter(is_it).ok_or_else(|| Refusal::new(ErrorCode::Stale, "Another repository is there now."))
}
/// So many commits only the one has, and so many only the other.
pub fn apart(git: &dyn Git, of: &Repository, one: &str, other: &str) -> Result<Option<(Count, Count)>, Refusal> {
    let said = line(git, of, Look::RevList, ["--left-right", "--count", &format!("{one}...{other}")])?;
    Ok(said.and_then(|said| two(&said, char::is_whitespace)))
}
fn two(text: &str, between: impl Fn(char) -> bool) -> Option<(Count, Count)> {
    let mut numbers = text.split(between).filter_map(|it| Count::new(it.trim_start_matches(['+', '-']).parse().ok()?));
    numbers.next().zip(numbers.next())
}

/// The branch that others are compared with: `origin`'s own, else `main` or `master`, else that of the main checkout.
pub fn default_branch(git: &dyn Git, of: &Repository, records: impl FnOnce() -> Result<Vec<Record>, Refusal>) -> Result<Option<String>, Refusal> {
    let is_here = |name: &str| Ok::<_, Refusal>(ask(git, of, Look::ShowRef, ["--verify", "-q", &format!("refs/heads/{name}")])?.is_some());
    let origins = line(git, of, Look::SymbolicRef, ["-q", "refs/remotes/origin/HEAD"])?;
    for name in origins.iter().filter_map(|it| it.strip_prefix("refs/remotes/origin/")).chain(["main", "master"]) {
        if is_here(name)? {
            return Ok(Some(name.into()));
        }
    }
    Ok(records()?.swap_remove(0).git.branch.map(Line::into_string))
}

/// What git has on record of a checkout.
#[derive(Debug, Clone, PartialEq)]
pub struct Record {
    pub folder: Option<Place>,
    pub git: WorktreeGit,
}
/// The first is the main one, or the repository itself if that is bare.
pub fn records(git: &dyn Git, of: &Repository) -> Result<Vec<Record>, Refusal> {
    let said = ask(git, of, Look::Worktrees, ["--porcelain", "-z"])?.ok_or_else(no_answer)?;
    let mut all: Vec<Record> = vec![];
    for field in said.split(|byte| *byte == 0) {
        let field = String::from_utf8_lossy(field);
        let (name, is) = field.split_once(' ').unwrap_or((&field, ""));
        if name == "worktree" {
            let git = WorktreeGit { bare: false, detached: false, locked: false, missing: false, forgettable: false, branch: None, commit: None };
            all.push(Record { folder: Place::new(is).ok(), git });
        }
        let Some(Record { git, .. }) = all.last_mut() else { continue };
        match name {
            // (one in which nothing was committed yet has only zeros)
            "HEAD" => git.commit = is.contains(|c| c != '0').then(|| Line::cleaned(is)),
            "branch" => git.branch = Some(Line::cleaned(is.strip_prefix("refs/heads/").unwrap_or(is))),
            "bare" => git.bare = true,
            "detached" => git.detached = true,
            "locked" => git.locked = true,
            "prunable" => git.forgettable = true,
            _ => {}
        }
    }
    if all.is_empty() { Err(no_answer()) } else { Ok(all) }
}

struct Branch {
    row: BranchRow,
    /// As its upstream has it, if that is still there: how many commits only this one has, and only that one.
    from_upstream: Option<(Count, Count)>,
    from_default: Option<(Count, Count)>,
}
/// All of them, the newest first.
fn branches(git: &dyn Git, of: &Repository, default: Option<&str>) -> Result<Vec<Branch>, Refusal> {
    const EACH: &str = "--format=%(refname)%00%(upstream:short)%00%(upstream:track,nobracket)%00%(committerdate:unix)%00%(contents:subject)";
    let said = ask(git, of, Look::ForEachRef, [EACH, "refs/heads"])?.ok_or_else(no_answer)?;
    let lines = |said: &[u8]| String::from_utf8_lossy(said).lines().map(String::from).collect::<Vec<_>>();
    let name = |it: &str| it.strip_prefix("refs/heads/").unwrap_or(it).to_owned();
    let mut all = vec![];
    for line in lines(&said) {
        let [whole, upstream, track, committed, subject] = line.split('\0').collect::<Vec<_>>()[..] else { continue };
        let number = |word: &str| track.split(", ").find_map(|it| Count::new(it.strip_prefix(word)?.trim().parse().ok()?)).unwrap_or_default();
        let row = BranchRow {
            name: Line::cleaned(&name(whole)),
            current: false,
            upstream: (!upstream.is_empty()).then(|| Line::cleaned(upstream)),
            ahead: None,
            behind: None,
            merged: None,
            subject: Some(Line::cleaned(&secrets::hidden(subject))),
            committed: committed.parse::<i64>().ok().map(|at| Wall::at(at.saturating_mul(1000))),
        };
        all.push(Branch { from_upstream: (row.upstream.is_some() && track != "gone").then(|| (number("ahead"), number("behind"))), from_default: None, row });
    }
    if let Some(default) = default {
        // (git 2.41 says it of all at once. An older one says only which are merged)
        let apart = ask(git, of, Look::ForEachRef, [&format!("--format=%(refname)%00%(ahead-behind:refs/heads/{default})"), "refs/heads"])?;
        let older = || ask(git, of, Look::ForEachRef, [&format!("--merged=refs/heads/{default}"), "--format=%(refname)", "refs/heads"]);
        let merged = if apart.is_none() { older()? } else { None };
        let (apart, merged) = (lines(&apart.unwrap_or_default()), merged.map(|merged| lines(&merged)));
        for it in &mut all {
            let own = |line: &str| name(line) == it.row.name.as_str();
            it.from_default = apart.iter().filter_map(|line| line.split_once('\0')).find(|(whole, _)| own(whole)).and_then(|(_, apart)| two(apart, char::is_whitespace));
            let is_merged = || Some(merged.as_ref()?.iter().any(|line| own(line)));
            it.row.merged = it.from_default.map(|(ahead, _)| ahead == Count::default()).or_else(is_merged);
            (it.row.ahead, it.row.behind) = it.from_default.unzip();
        }
    }
    all.sort_by_key(|it| std::cmp::Reverse(it.row.committed));
    Ok(all)
}

/// Asks about a repository and each of its checkouts.
#[derive(Debug, PartialEq)]
pub struct Asks {
    pub git: UsersGit,
    pub common: Place,
    /// Which very folder each is. Git is asked in the first.
    pub checkouts: Vec<(Place, Id)>,
}
#[derive(Debug)]
pub struct Said {
    pub records: Vec<Record>,
    pub work: Vec<((Place, Id), WorktreeWork)>,
    pub branches: Vec<BranchRow>,
    pub default_branch: Option<Line>,
}
impl Work for Asks {
    type Made = Said;
    const POOL: Pool = Pool::Git;
    const EFFECT: Effect = Effect::Looks;
    const AT_MOST: Duration = WITHIN.saturating_add(AFTER);
    /// (What can't be told of one checkout is left out, and the others are told.)
    fn work(self, outside: &mut dyn Outside) -> Result<Said, Refusal> {
        let git = &*outside.git(&self.git, WITHIN);
        let (first, _) = self.checkouts.first().ok_or_else(no_answer)?;
        let of = &find(git, first, &self.common)?;
        let records = records(git, of)?;
        let default = default_branch(git, of, || Ok(records.clone()))?;
        let mut branches = branches(git, of, default.as_deref())?;
        let mut work = vec![];
        for (folder, is) in self.checkouts {
            let record = records.iter().find(|it| it.folder.as_ref() == Some(&folder)).map(|it| &it.git);
            let branch = record.and_then(|it| it.branch.as_ref()).and_then(|name| branches.iter().find(|it| it.row.name == *name));
            let said = record.and_then(|record| work_in(git, &folder, &self.common, record, branch, default.as_deref()).ok());
            work.extend(said.map(|said| ((folder, is), said)));
        }
        branches.retain(|it| !records.iter().any(|record| record.git.branch.as_ref() == Some(&it.row.name)));
        let branches = branches.into_iter().map(|it| it.row).take(BRANCHES_MAX).collect();
        Ok(Said { records, work, branches, default_branch: default.map(|name| Line::cleaned(&name)) })
    }
}
fn work_in(git: &dyn Git, folder: &Place, common: &Place, record: &WorktreeGit, branch: Option<&Branch>, default: Option<&str>) -> Result<WorktreeWork, Refusal> {
    let of = find(git, folder, common)?;
    let said = ask(git, &of, Look::Status, ["--porcelain=v2", "-z", "--untracked-files=normal"])?.ok_or_else(no_answer)?;
    // (one that is deleted in the index and there again is one file)
    let files: BTreeSet<_> = status(&said).entries.into_iter().map(|it| it.path).collect();
    let changed = u32::try_from(files.len()).unwrap_or(u32::MAX).into();
    let apart = match (branch, default, &record.commit) {
        (Some(branch), ..) => branch.from_upstream.or(branch.from_default),
        // (a detached one)
        (None, Some(default), Some(commit)) => apart(git, &of, commit.as_str(), &format!("refs/heads/{default}"))?,
        _ => None,
    };
    let (ahead, behind) = apart.unzip();
    let merged = branch.is_some_and(|it| it.row.merged == Some(true) && Some(it.row.name.as_str()) != default);
    Ok(WorktreeWork { changed, merged, upstream: branch.and_then(|it| it.row.upstream.clone()), ahead, behind })
}

// ---- git status

/// `git status --porcelain=v2 -z`, and with `--branch` what is checked out.
#[derive(Debug, Default, PartialEq)]
pub struct Status {
    pub commit: Option<String>,
    pub branch: Option<String>,
    pub entries: Vec<Entry>,
    /// There are files whose names aren't text, so nobody could name them.
    pub lacks: bool,
}
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub path: String,
    /// The old name of one that was renamed or copied.
    pub from: Option<String>,
    /// Git's own letters for it: what is staged of it, and what isn't. `.`: nothing, `?`: git doesn't have it, `U`: a conflict.
    pub index: char,
    pub work: char,
    pub is_submodule: bool,
    /// All that git says of it: its modes, and which texts the last commit and the index have.
    pub says: String,
}
pub fn status(said: &[u8]) -> Status {
    let mut it = Status::default();
    let mut fields = said.split(|byte| *byte == 0).filter(|field| !field.is_empty());
    while let Some(field) = fields.next() {
        // (`2`: its old name comes as a field of its own)
        let from = (field[0] == b'2').then(|| fields.next()).flatten().map(str::from_utf8).transpose();
        let (Ok(says), Ok(from)) = (str::from_utf8(field), from) else {
            it.lacks = true;
            continue;
        };
        let (kind, rest) = says.split_once(' ').unwrap_or((says, ""));
        let words = |n| rest.splitn(n, ' ').collect::<Vec<_>>();
        match kind {
            "#" => match rest.split_once(' ') {
                Some(("branch.oid", commit)) => it.commit = (commit != "(initial)").then(|| commit.into()),
                Some(("branch.head", branch)) => it.branch = (branch != "(detached)").then(|| branch.into()),
                _ => {}
            },
            "?" => it.entries.push(Entry { path: rest.into(), from: None, index: '?', work: '?', is_submodule: false, says: says.into() }),
            "1" | "2" | "u" => {
                // (the last one is the name)
                let words = words(8 + usize::from(kind == "2") + 2 * usize::from(kind == "u"));
                let letters: Vec<char> = words[0].chars().collect();
                let ([index, work], Some(path), Some(sub)) = (&letters[..], words.last(), words.get(1)) else { continue };
                let (index, work) = if kind == "u" { ('U', 'U') } else { (*index, *work) };
                it.entries.push(Entry { path: (*path).into(), from: from.map(Into::into), index, work, is_submodule: sub.starts_with('S'), says: says.into() });
            }
            _ => {}
        }
    }
    it
}
