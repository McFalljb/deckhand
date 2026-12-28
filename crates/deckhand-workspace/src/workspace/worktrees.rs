//! Git alone removes a checkout. A normal removal leaves the branch; cleanup first proves it merged.

use super::{Workspace, changes, checkouts, docks, folders, git, place, says};
use crate::{
    engine::{
        Cx, Outcome, Step, Warning,
        io::{
            Effect, Outside, Pool, Work,
            files::{Files, Id, Kind, Last, New, NewFolder},
            git::{AFTER, Ask, Change, Git, Look, Repository},
        },
        on,
    },
    launch::{self, UsersGit},
    model::place::Place,
};
use deckhand_protocol::{
    command::desk::{Done, WorktreeGit},
    error::{ErrorCode, Refusal},
    text::Line,
};
use std::time::Duration;

pub const BUDGET: Duration = Duration::from_secs(120);
pub const UNDO: Duration = Duration::from_secs(10);
fn refuse(why: &str) -> Refusal {
    Refusal::new(ErrorCode::NotNow, why)
}
pub fn repository(files: &mut dyn Files, git: &dyn Git, at: &Place) -> Result<Repository, Refusal> {
    let common = git::checkout_of(files, at)?.ok_or_else(place::stale)?;
    says::find(git, at, &common)
}
pub fn branch_ok(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 200
        && !name.starts_with('-')
        && !name.ends_with('.')
        && !name.contains(['~', '^', ':', '?', '*', '[', '\\'])
        && !name.contains("..")
        && !name.contains("@{")
        && !name.chars().any(|c| c.is_control() || c.is_whitespace())
        && name.split('/').all(|part| !part.is_empty() && !part.starts_with('.') && !part.ends_with(".lock"))
}
fn change<const N: usize>(git: &dyn Git, repo: &Repository, what: Change, args: [&str; N]) -> Result<(), Refusal> {
    let did = git.change(repo, &Ask::new(what, args))?;
    if did.is_done() { Ok(()) } else { Err(Refusal::new(ErrorCode::Interrupted, format!("Git did not finish {what:?}. Check the worktree and branch before trying again."))) }
}
pub fn revision(git: &dyn Git, repo: &Repository, name: &str) -> Result<Option<String>, Refusal> {
    let value = says::ask(git, repo, Look::RevParse, ["--verify", "--quiet", name])?;
    Ok(value.map(|bytes| String::from_utf8_lossy(&bytes).trim().to_owned()))
}
/// The tip the branch had when made, if this command made it. Git refuses `-b` if somebody else got there first.
pub fn add(files: &mut dyn Files, git: &dyn Git, repo: &Repository, to: &Place, branch: Option<&str>) -> Result<(Id, Option<String>), Refusal> {
    let head = revision(git, repo, "HEAD")?.ok_or_else(says::no_answer)?;
    let new = match branch {
        Some(name) if !branch_ok(name) => return Err(refuse("Not a branch name.")),
        Some(name) => revision(git, repo, &format!("refs/heads/{name}"))?.is_none(),
        None => false,
    };
    // Git accepts a pre-existing empty folder; never take somebody else's for our own.
    let own = files.make(to, &New::Folder(NewFolder { mode: 0o700, files: vec![] })).map_err(|not| crate::engine::io::files::not_made(to.name(), &not))?;
    let path = to.told();
    let added = match branch {
        None => change(git, repo, Change::WorktreeAdd, ["--quiet", "--detach", "--", path.as_str(), &head]),
        Some(name) if new => change(git, repo, Change::WorktreeAdd, ["--quiet", "-b", name, "--", path.as_str(), &head]),
        Some(name) => change(git, repo, Change::WorktreeAdd, ["--quiet", "--", path.as_str(), name]),
    };
    if let Err(why) = added {
        let _ = files.remove(&crate::engine::io::files::Listed::only(own));
        return Err(why);
    }
    Ok((own.is.id, new.then_some(head)))
}
fn clean(git: &dyn Git, repo: &Repository) -> Result<(), Refusal> {
    let status = says::ask(git, repo, Look::Status, ["--porcelain=v1", "-z", "--untracked-files=all", "--ignored=matching"])?.ok_or_else(says::no_answer)?;
    if !status.is_empty() {
        return Err(refuse("This checkout has changed, untracked or ignored files. Move or commit them first."));
    }
    let alone = says::ask(git, repo, Look::RevList, ["--count", "HEAD", "--not", "--branches", "--tags", "--remotes"])?.ok_or_else(says::no_answer)?;
    if alone != b"0\n" {
        return Err(refuse("This checkout has a commit on no branch, tag or remote. Make a branch first."));
    }
    Ok(())
}
/// `made` is only for undoing the creation of a branch. A different tip belongs to the user.
pub fn remove(files: &mut dyn Files, git: &dyn Git, at: &Place, id: Id, cleanup: bool, made: Option<(&str, &str, &str)>, agreed: Option<&WorktreeGit>) -> Result<(), Refusal> {
    let (base, row) = removable(files, git, at, id, cleanup, made, agreed)?;
    let branch = row.branch.as_ref().map(Line::as_str).filter(|_| cleanup || made.is_some());
    change(git, &base, Change::WorktreeRemove, ["--", at.told().as_str()])?;
    if let Some(branch) = branch {
        let tip = revision(git, &base, &format!("refs/heads/{branch}"));
        if !matches!(tip, Ok(Some(ref tip)) if Some(tip.as_str()) == row.commit.as_ref().map(Line::as_str)) || change(git, &base, Change::Branch, ["-d", "--", branch]).is_err() {
            return Err(Refusal::new(ErrorCode::Interrupted, format!("The checkout is gone. Git could not confirm removal of branch {branch}.")));
        }
    }
    Ok(())
}
/// The read-only part of removal. Inspect the same identities and losses again just before Git acts.
fn removable(files: &mut dyn Files, git: &dyn Git, at: &Place, id: Id, cleanup: bool, made: Option<(&str, &str, &str)>, agreed: Option<&WorktreeGit>) -> Result<(Repository, WorktreeGit), Refusal> {
    let repo = repository(files, git, at)?;
    if repo.git_dir() == repo.common_dir() {
        return Err(refuse("The main checkout is never removed."));
    }
    let records = says::records(git, &repo)?;
    let main = records[0].folder.as_ref().ok_or_else(place::stale)?;
    // Git's safe `branch -d` checks against HEAD. For rollback that is the checkout we created the branch from,
    // which may itself be linked and ahead of main. A bare repository has no main checkout to run from.
    let base = if let Some((_, _, source)) = made {
        repository(files, git, &Place::new(source).map_err(|_| place::stale())?)?
    } else if main.path() == repo.common_dir() {
        repo.without_checkout()
    } else {
        repository(files, git, main)?
    };
    if base.common_dir() != repo.common_dir() || base.git_dir() == repo.git_dir() {
        return Err(place::stale());
    }
    let row = &records.iter().skip(1).find(|row| row.folder.as_ref() == Some(at)).ok_or_else(place::stale)?.git;
    if agreed.is_some_and(|seen| seen != row) {
        return Err(place::stale());
    }
    if row.locked || row.forgettable || row.missing {
        return Err(refuse("This checkout is locked or missing."));
    }
    clean(git, &repo)?;
    if cleanup || made.is_some() {
        let branch = row.branch.as_ref().ok_or_else(|| refuse("There is no branch to clean up."))?.as_str();
        if !branch_ok(branch) {
            return Err(place::stale());
        }
        if let Some((name, tip, _)) = made {
            if branch != name || row.commit.as_ref().map(Line::as_str) != Some(tip) {
                return Err(place::stale());
            }
        } else {
            let default = says::default_branch(git, &base, || Ok(records.clone()))?.ok_or_else(says::no_answer)?;
            if branch == default {
                return Err(place::stale());
            }
            if says::ask(git, &base, Look::MergeBase, ["--is-ancestor", &format!("refs/heads/{branch}"), &format!("refs/heads/{default}")])?.is_none() {
                return Err(refuse("The branch is not merged into the default branch."));
            }
        }
    }
    verify(files, at, id)?;
    Ok((base, row.clone()))
}
pub fn verify(files: &mut dyn Files, at: &Place, id: Id) -> Result<(), Refusal> {
    let found = files.at(at, Last::Itself)?;
    if found.real == *at && found.is.is_some_and(|it| it.id == id && it.kind == Kind::Folder) { Ok(()) } else { Err(place::stale()) }
}
#[derive(Debug, Clone, PartialEq)]
struct Checkout {
    at: Place,
    id: Id,
    common: Place,
    repo: Id,
    add: Option<(Place, Option<Line>)>,
    cleanup: bool,
    agreed: Option<WorktreeGit>,
    within: Duration,
    git: UsersGit,
    done_before: Option<String>,
}
impl Checkout {
    fn verify(&self, files: &mut dyn Files) -> Result<(), Refusal> {
        verify(files, &self.at, self.id)?;
        verify(files, &self.common, self.repo)?;
        if git::checkout_of(files, &self.at)?.as_ref() != Some(&self.common) {
            return Err(place::stale());
        }
        Ok(())
    }
}
impl Work for Checkout {
    type Made = ();
    const POOL: Pool = Pool::Git;
    const EFFECT: Effect = Effect::Acts;
    const AT_MOST: Duration = BUDGET.saturating_add(AFTER);
    fn work(self, outside: &mut dyn Outside) -> Result<(), Refusal> {
        let git = &*outside.git(&self.git, self.within);
        let files = outside.files();
        self.verify(files)?;
        if let Some((to, branch)) = self.add {
            let repo = repository(files, git, &self.at)?;
            add(files, git, &repo, &to, branch.as_ref().map(Line::as_str)).map(drop)
        } else {
            remove(files, git, &self.at, self.id, self.cleanup, None, self.agreed.as_ref())
        }
    }
}
impl Step for Checkout {
    type Came = ();
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<(), Refusal>) -> Outcome<Done> {
        if let Err(why) = came {
            return Err(match self.done_before {
                Some(done) => Refusal::new(ErrorCode::Interrupted, format!("{done} {}", why.message())),
                None => why,
            });
        }
        checkouts::changed(cx, &self.at);
        folders::look_at_all(cx);
        Ok(Done {}.into())
    }
}
pub fn busy(cx: &Cx<'_>, at: &Place) -> bool {
    let acts = |it: &Checkout| it.at == *at || it.add.as_ref().is_some_and(|(to, _)| to == at);
    cx.waiting::<Checkout>().any(acts) || cx.is_at_work(acts) || docks::busy(cx, at)
}
fn act(cx: &mut Cx<'_>, at: &Place, add: Option<(Place, Option<Line>)>, cleanup: bool) -> Outcome<Done> {
    super::reach(cx.model, cx.caller, at, super::For::List)?;
    let one = super::one_checkout(cx.model, at).ok_or_else(place::missing)?;
    if changes::is_acting(cx, at) {
        return Err(Refusal::new(ErrorCode::Busy, "Git is working in this checkout."));
    }
    let job = Checkout { at: at.clone(), id: one.are.1, common: one.common, repo: one.are.0, add, cleanup, git: launch::git(cx)?, agreed: None, within: BUDGET, done_before: None };
    if job.add.is_some() {
        return cx.wait(on::work(job.clone()), job);
    }
    unused(cx, at)?;
    let check = InspectCheckout(job, cx.now().mono);
    cx.wait(on::work(check.clone()), check)
}
pub(super) fn unused(cx: &Cx<'_>, at: &Place) -> Result<(), Refusal> {
    place::free(cx, at)?;
    if cx.model[Workspace].open.iter().any(|(_, it)| at.way_to(&it.folder).is_some()) {
        return Err(refuse("A session works in this checkout."));
    }
    Ok(())
}
/// A user agrees to a checkout at a commit and, for cleanup, the branch that will be lost, not a folder name.
#[derive(Debug, Clone, PartialEq)]
pub struct InspectCheckout(Checkout, deckhand_holder_wire::Moment);
impl Work for InspectCheckout {
    type Made = WorktreeGit;
    const POOL: Pool = Pool::Git;
    const EFFECT: Effect = Effect::Looks;
    const AT_MOST: Duration = BUDGET.saturating_add(AFTER);
    fn work(self, outside: &mut dyn Outside) -> Result<WorktreeGit, Refusal> {
        let one = self.0;
        let git = &*outside.git(&one.git, one.within);
        let files = outside.files();
        one.verify(files)?;
        removable(files, git, &one.at, one.id, one.cleanup, None, one.agreed.as_ref()).map(|(_, row)| row)
    }
}
impl Step for InspectCheckout {
    type Came = WorktreeGit;
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<WorktreeGit, Refusal>) -> Outcome<Done> {
        let mut job = self.0;
        let seen = came?;
        unused(cx, &job.at)?;
        if changes::is_acting(cx, &job.at) {
            return Err(refuse("Git is working in this checkout."));
        }
        let warning = warning_for(cx, &job, &seen);
        if let Some(ask) = cx.confirm(warning)? {
            return Ok(ask);
        }
        job.agreed = Some(seen);
        job.within = BUDGET.saturating_sub(cx.now().mono.since(self.1));
        cx.wait(on::work(job.clone()), job)
    }
}
fn warning_for(cx: &Cx<'_>, job: &Checkout, seen: &WorktreeGit) -> Warning {
    let branch = seen.branch.as_ref().map_or("detached HEAD", Line::as_str);
    let what = if job.cleanup { format!("and its merged branch {branch}") } else { format!("({branch}), keeping its branches") };
    Warning::new(&(&job.at, job.id, job.repo, seen, job.cleanup), format!("Remove {} {what}?", cx.see().named(&job.at)))
}
/// Prepared checkout cleanup awaiting combined confirmation (with open sessions) before execution.
#[derive(Debug, Clone, PartialEq)]
pub struct CheckedWorktree {
    job: Checkout,
    started: deckhand_holder_wire::Moment,
}
impl CheckedWorktree {
    pub fn folder(&self) -> &Place {
        &self.job.at
    }
    pub fn inspect_again(&self, cx: &Cx<'_>, seen: &WorktreeGit) -> InspectCheckout {
        let mut job = self.job.clone();
        job.within = BUDGET.saturating_sub(cx.now().mono.since(self.started));
        job.agreed = Some(seen.clone());
        InspectCheckout(job, self.started)
    }
}
/// Begins read-only git inspection of a checkout to clean up, before closing any open sessions.
pub fn inspect_clean_up(cx: &Cx<'_>, at: &Place) -> Result<(InspectCheckout, CheckedWorktree), Refusal> {
    super::reach(cx.model, cx.caller, at, super::For::List)?;
    let one = super::one_checkout(cx.model, at).ok_or_else(place::missing)?;
    if changes::is_acting(cx, at) {
        return Err(Refusal::new(ErrorCode::Busy, "Git is working in this checkout."));
    }
    place::free(cx, at)?;
    let job = Checkout { at: at.clone(), id: one.are.1, common: one.common, repo: one.are.0, add: None, cleanup: true, git: launch::git(cx)?, agreed: None, within: BUDGET, done_before: None };
    let started = cx.now().mono;
    Ok((InspectCheckout(job.clone(), started), CheckedWorktree { job, started }))
}
/// Confirmation warning for removing this inspected checkout and its merged branch.
pub fn checkout_warning(cx: &Cx<'_>, checked: &CheckedWorktree, seen: &WorktreeGit) -> Warning {
    warning_for(cx, &checked.job, seen)
}
/// Checks whether git or file operations are busy in this checkout (ignoring open sessions).
pub fn may_remove_after_sessions(cx: &Cx<'_>, at: &Place) -> Result<(), Refusal> {
    place::free(cx, at)?;
    if changes::is_acting(cx, at) {
        return Err(refuse("Git is working in this checkout."));
    }
    Ok(())
}
/// Executes a checkout cleanup that has already been confirmed with the user and whose sessions are closed.
pub fn finish_clean_up(cx: &mut Cx<'_>, mut checked: CheckedWorktree, seen: WorktreeGit, done_before: Option<String>) -> Outcome<Done> {
    unused(cx, &checked.job.at)?;
    if changes::is_acting(cx, &checked.job.at) {
        return Err(refuse("Git is working in this checkout."));
    }
    checked.job.agreed = Some(seen);
    checked.job.within = BUDGET.saturating_sub(cx.now().mono.since(checked.started));
    checked.job.done_before = done_before;
    cx.wait(on::work(checked.job.clone()), checked.job)
}
/// Make a linked checkout of a known repository. A missing branch means detached HEAD.
pub fn make_checkout(cx: &mut Cx<'_>, source: &Place, to: Place, branch: Option<Line>) -> Outcome<Done> {
    act(cx, source, Some((to, branch)), false)
}
/// Remove a linked checkout without deleting a branch.
pub fn remove_checkout(cx: &mut Cx<'_>, at: &Place) -> Outcome<Done> {
    act(cx, at, None, false)
}
/// Remove a merged checkout and its branch, but never the default branch.
pub fn clean_up(cx: &mut Cx<'_>, at: &Place) -> Outcome<Done> {
    act(cx, at, None, true)
}
