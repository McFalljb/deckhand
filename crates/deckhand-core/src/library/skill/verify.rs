//! Preview reads text only. A run owns one detached checkout and one deadline, regardless of how many commands there are.
use super::{
    super::{
        Library,
        head::{Head, Of},
        lint, list,
    },
    home_or_root, skill_item, skill_name, skills_root,
};
use crate::{
    engine::{
        Cx, GivenUp, Handle, Outcome, Step, Unasked,
        io::{
            Effect, Outside, Pool, Run, UsersGit, Work,
            files::{self, Files, Id, Kind, Last},
            git::{AFTER, Ask, CloneAs, End, Git, Look, Repository},
        },
        on,
    },
    launch, ledger,
    model::place::Place,
    workspace,
};
use deckhand_files::{
    parsers::shell,
    secrets::{self, Begins},
};
use deckhand_protocol::{
    authority::{Is, Target},
    command::{
        desk::Done,
        library::{CheckResult, CheckRun, CheckState, SkillVerify, SkillVerifyReply},
    },
    error::{ErrorCode, Refusal},
    id::{ProjectId, SkillId},
    policy::Reach,
    text::{Line, Sha256, Text, Wall},
};
use sha2::Digest;
use std::{
    collections::BTreeSet,
    sync::{Arc, OnceLock},
    time::Duration,
};

const LIMIT: Duration = Duration::from_secs(30);
const OUTPUT: usize = 4096;
const MAX: usize = 32;
fn bad(why: &str) -> Refusal {
    Refusal::new(ErrorCode::BadArguments, why)
}
fn stale() -> Refusal {
    Refusal::new(ErrorCode::Stale, "The skill or repository changed. Review the checks again.")
}
fn busy() -> Refusal {
    Refusal::new(ErrorCode::Busy, "A verification or a change of this skill is in progress.")
}

fn operand(arg: &str) -> bool {
    !arg.is_empty() && !arg.starts_with(['-', '/']) && !arg.split('/').any(|it| it == "..") && arg.chars().all(|c| c.is_alphanumeric() || "._- /+:".contains(c))
}
fn checked(line: &str) -> Option<Vec<String>> {
    if line.contains([';', '|', '&', '`', '>', '<', '$', '\\', '\0']) {
        return None;
    }
    let args = shell::arguments(line).ok()?;
    if args.iter().any(|arg| secrets::hidden(arg) != *arg) {
        return None;
    }
    let words: Vec<_> = args.iter().map(String::as_str).collect();
    let safe = match words.as_slice() {
        [script, rest @ ..] if script.starts_with("./") => operand(script) && script[2..].split('/').all(|part| !matches!(part, "" | "." | "..")) && rest.iter().all(|arg| operand(arg)),
        ["pytest", rest @ ..] => rest.iter().all(|arg| operand(arg)),
        ["go", "test" | "vet", rest @ ..] | ["odin", "check" | "test", rest @ ..] => rest.iter().all(|arg| operand(arg) && (*arg == "." || arg.starts_with("./"))),
        ["cargo", "check" | "test" | "clippy"] | ["make", "test" | "check"] | ["npm", "test"] | ["npm", "run", "test" | "check"] => true,
        _ => false,
    };
    safe.then_some(args)
}
fn parse(body: &str, reply: &mut SkillVerifyReply) -> BTreeSet<String> {
    let (mut verify, mut recovery, mut code, mut step) = (false, false, false, false);
    let mut names = BTreeSet::new();
    for line in body.lines().map(str::trim) {
        if line.starts_with("```") {
            code = !code;
            continue;
        }
        if !code && line.starts_with('#') {
            let title = line.trim_start_matches(['#', ' ', '\t']).to_ascii_lowercase();
            verify = title == "verify" || title.starts_with("verify ") || title.starts_with("verification");
            recovery = ["error recovery", "error-recovery", "troubleshooting"].iter().any(|it| title.starts_with(it));
            step = false;
            continue;
        }
        if recovery || line.is_empty() || line.starts_with('#') {
            continue;
        }
        let bare = line.strip_prefix(['*', '-', '+']).filter(|it| it.starts_with(' ')).map(str::trim).unwrap_or(line);
        let spans = || bare.split('`').skip(1).step_by(2);
        let commands = if !code && bare.get(..7).is_some_and(|it| it.eq_ignore_ascii_case("verify:")) {
            let cmd = bare[7..].trim();
            vec![cmd.strip_prefix('`').and_then(|it| it.split_once('`')).filter(|(_, end)| !end.contains([';', '|', '&', '`', '$', '>', '<'])).map_or(cmd, |(it, _)| it)]
        } else if verify && (code || (line != bare && !bare.contains('`'))) {
            vec![bare]
        } else if verify {
            spans().collect()
        } else {
            step |= !code && line.split_once(". ").is_some_and(|(n, _)| n.parse::<u32>().is_ok());
            if step && !code {
                for first in spans().filter_map(|span| span.split_whitespace().next()) {
                    if names.len() < MAX && (first.starts_with("./") || matches!(first, "git" | "cargo" | "make" | "go" | "npm" | "pytest" | "odin" | "node" | "python3")) {
                        names.insert(first.into());
                    }
                }
            }
            continue;
        };
        for cmd in commands {
            if reply.checks.len() + reply.problems.len() >= MAX {
                reply.problems.push(Line::cleaned("Too many checks for one run."));
                return names;
            }
            if let Some(argv) = checked(cmd) {
                names.insert(argv[0].clone());
                reply.checks.push(argv)
            } else {
                reply.problems.push(Line::cleaned("A check isn't a supported test command or contains an unsafe argument. Use a committed ./script and plain operands."));
            }
        }
    }
    names
}
#[derive(Clone, Debug, PartialEq)]
pub(in crate::library) struct Verification {
    digest: Sha256,
    repo: Repository,
    last: CheckRun,
}
#[derive(Clone, Debug, PartialEq)]
struct ReadChecks {
    file: Place,
    home: Place,
    project: Option<Place>,
    path: String,
    last: Option<Verification>,
}
fn project(cx: &Cx<'_>, cmd: &SkillVerify) -> Result<Option<(ProjectId, Place)>, Refusal> {
    let Some(id) = cmd.project.or_else(|| list::project_shown(cx.model, cx.caller)) else { return Ok(None) };
    list::can_see_project(cx, id)?;
    workspace::is_listed(cx.model, id)?;
    let place = workspace::folder_of(cx.model, id)?.clone();
    Ok(Some((id, place)))
}
fn marker(cx: &Cx<'_>, skill: &SkillId) -> Result<Place, Refusal> {
    let name = skill_name(skill)?;
    let file = skills_root(cx.model)?.inside(&format!("{name}/SKILL.md")).ok_or_else(stale)?;
    if ledger::is_open(cx.model, &file) {
        return Err(busy());
    }
    Ok(file)
}
fn running(cx: &Cx<'_>) -> bool {
    cx.is_at_work::<Ran>(|_| true) || cx.is_queued::<Ran>(|_| true) || cx.waiting::<Prepared>().next().is_some() || cx.waiting::<Cleaned>().next().is_some()
}
impl Handle<Library> for SkillVerify {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        if !super::is_local_user(cx.caller) {
            return Err(Refusal::new(ErrorCode::UserOnly, "Only the user here verifies a skill."));
        }
        let reach = if let Some((_, at)) = project(cx, self)? { workspace::reach(cx.model, cx.caller, &at, workspace::For::Read)?.at } else { Reach::OwnSession };
        Ok(Target::new(reach, Is::LibraryItem { granted: ledger::covers(cx, &skill_item(&self.skill)) }))
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<SkillVerifyReply> {
        if self.run == Some(true) && running(cx) {
            return Err(busy());
        }
        let place = project(cx, &self)?;
        let last = place.as_ref().and_then(|(id, _)| cx.model[Library].verified.get(&(self.skill.clone(), *id)).cloned());
        let path = launch::users_have(cx.model, "PATH").unwrap_or(launch::SYSTEMS_PATH).to_owned();
        let read = ReadChecks { file: marker(cx, &self.skill)?, home: home_or_root(cx.model), project: place.as_ref().map(|(_, at)| at.clone()), path, last };
        cx.wait(on::work(read), Read { cmd: self, place })
    }
}
fn read(files: &mut dyn Files, at: &Place, most: usize) -> Result<String, Refusal> {
    let file = files.read_to_remember(at, at.folder().as_ref(), most)?;
    if file.cut || file.is.at != *at {
        return Err(stale());
    }
    String::from_utf8(file.bytes).map_err(|_| bad("Not a text file."))
}
fn digest(text: &str, project: Option<&Place>) -> Sha256 {
    let mut hash = sha2::Sha256::new();
    hash.update(text.as_bytes());
    hash.update([0]);
    if let Some(place) = project {
        hash.update(place.path().as_os_str().as_encoded_bytes())
    }
    Sha256(hash.finalize().into())
}
/// A cached result can only be shown when ordinary file reads prove the same HEAD. Never ask git in preview.
fn still(files: &mut dyn Files, last: &Verification) -> Option<bool> {
    let expected = last.last.head.as_ref()?.as_str();
    let git = Place::new(last.repo.git_dir().to_str()?).ok()?;
    let common = Place::new(last.repo.common_dir().to_str()?).ok()?;
    let head = read(files, &git.inside("HEAD")?, 1024).ok()?;
    let Some(reference) = head.trim().strip_prefix("ref: refs/heads/") else { return Some(head.trim() == expected) };
    let reference = format!("refs/heads/{reference}");
    let at = common.inside(&reference)?;
    let found = files.at(&at, Last::Itself).ok()?;
    if found.is.is_some() {
        return Some(read(files, &at, 256).ok()?.trim() == expected);
    }
    let packed = read(files, &common.inside("packed-refs")?, 1 << 20).ok()?;
    Some(packed.lines().any(|it| it.split_once(' ') == Some((expected, reference.as_str()))))
}
fn executable(files: &mut dyn Files, at: &Place, direct: bool) -> bool {
    files.at(at, if direct { Last::Itself } else { Last::Followed }).is_ok_and(|it| (!direct || it.real == *at) && it.is.is_some_and(|file| file.kind == Kind::File && file.mode & 0o111 != 0))
}
impl Work for ReadChecks {
    type Made = SkillVerifyReply;
    const POOL: Pool = Pool::Files;
    const EFFECT: Effect = Effect::Looks;
    const AT_MOST: Duration = LIMIT;
    fn work(self, outside: &mut dyn Outside) -> Result<SkillVerifyReply, Refusal> {
        let files = outside.files();
        let raw = read(files, &self.file, 32 << 10)?;
        let digest = digest(&raw, self.project.as_ref());
        let last = self.last.filter(|it| it.digest == digest && still(files, it) == Some(true)).map(|it| it.last);
        let state = last.as_ref().map_or(CheckState::NotRun, |it| it.state);
        let problems = lint::problems(&raw, &self.home).iter().map(|it| Line::cleaned(it)).collect();
        let mut reply = SkillVerifyReply { digest, state, last, problems, checks: vec![], found: Some(vec![]), missing: Some(vec![]) };
        for name in parse(Head::read(&raw, Of::Skill).map_err(bad)?.body(), &mut reply) {
            let found = if let Some(script) = name.strip_prefix("./") {
                let Some(project) = &self.project else { continue };
                project.inside(script).is_some_and(|at| executable(files, &at, true))
            } else {
                self.path.split(':').filter_map(|dir| Place::new(dir).ok()?.inside(&name)).any(|at| executable(files, &at, false))
            };
            let into = if found { &mut reply.found } else { &mut reply.missing };
            into.get_or_insert_default().push(Line::cleaned(&name));
        }
        Ok(reply)
    }
}
#[derive(Debug, Clone, PartialEq)]
struct Read {
    cmd: SkillVerify,
    place: Option<(ProjectId, Place)>,
}
impl Step for Read {
    type Came = SkillVerifyReply;
    type Reply = SkillVerifyReply;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<SkillVerifyReply, Refusal>) -> Outcome<SkillVerifyReply> {
        let reply = came?;
        let file = marker(cx, &self.cmd.skill)?;
        if project(cx, &self.cmd)? != self.place {
            return Err(stale());
        }
        if self.cmd.run != Some(true) {
            return Ok(reply.into());
        }
        if running(cx) {
            return Err(busy());
        }
        let (id, project) = self.place.ok_or_else(|| bad("Choose a project before running checks."))?;
        if self.cmd.checks != Some(reply.digest) {
            return Err(stale());
        }
        if !reply.problems.is_empty() || reply.checks.is_empty() {
            return Err(bad("Review the skill and its checks before running them."));
        }
        cx.model[Library].verified.remove(&(self.cmd.skill.clone(), id));
        let nonce = cx.nonce();
        let root = cx.model.engine.data().inside(&format!("v2/verify-{nonce}")).ok_or_else(stale)?;
        let folder = root.inside("checkout").ok_or_else(stale)?;
        let mut runs = vec![];
        for args in &reply.checks {
            let program = match args[0].strip_prefix("./") {
                Some(rel) => launch::Program::At(folder.inside(rel).ok_or_else(stale)?),
                None => launch::Program::Named(args[0].clone()),
            };
            let env = launch::Env { is_for: launch::For::Nobody { path: None, passes: vec![] }, sets: Default::default() };
            runs.push(launch::run(cx, launch::ToRun { program, args: args[1..].to_vec(), folder: folder.clone(), env, within: LIMIT })?);
        }
        let job = Verify { git: launch::git(cx)?, file, project: project.clone(), folder: folder.clone(), reply, runs, now: cx.now().wall };
        let made = Arc::new(OnceLock::new());
        cx.wait(on::work(Prepare(root.clone(), made.clone())), Prepared { cmd: self.cmd, id, root, job, made })
    }
}
/// Reserve the enclosing directory before starting anything. Cancellation may discard the answer,
/// so give `Prepared` the identity for cleanup even then.
#[derive(Debug, PartialEq)]
struct Prepare(Place, Arc<OnceLock<Id>>);
impl Work for Prepare {
    type Made = Id;
    const POOL: Pool = Pool::Files;
    const EFFECT: Effect = Effect::Writes;
    const AT_MOST: Duration = LIMIT;
    fn work(self, outside: &mut dyn Outside) -> Result<Id, Refusal> {
        let files = outside.files();
        let found = files.at(&self.0, Last::Itself)?;
        if found.real != self.0 || found.is.is_some() {
            return Err(stale());
        }
        let no_room = |_| bad("No folder for the verification copy.");
        files::folders_above(files, &self.0).1.map_err(no_room)?;
        let id = files.make(&self.0, &files::New::Folder(files::NewFolder { mode: 0o700, files: vec![] })).map_err(no_room)?.is.id;
        self.1.set(id).expect("a directory is created once");
        Ok(id)
    }
}
#[derive(Debug, Clone, PartialEq)]
struct Prepared {
    cmd: SkillVerify,
    id: ProjectId,
    root: Place,
    job: Verify,
    made: Arc<OnceLock<Id>>,
}
impl Step for Prepared {
    type Came = Id;
    type Reply = SkillVerifyReply;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Id, Refusal>) -> Outcome<SkillVerifyReply> {
        let clean = Remove { folder: self.root, id: came? };
        let ran = Ran { cmd: self.cmd, id: self.id, project: self.job.project.clone(), file: self.job.file.clone(), clean };
        cx.wait(on::work(self.job), ran)
    }
    fn given_up(self, cx: &mut Cx<'_>, _: GivenUp, _: &Refusal) {
        if let Some(&id) = self.made.get() {
            Remove { folder: self.root, id }.after_cancel(cx);
        }
    }
}
#[derive(Debug, Clone, PartialEq)]
struct Verify {
    git: UsersGit,
    file: Place,
    project: Place,
    folder: Place,
    reply: SkillVerifyReply,
    runs: Vec<Run>,
    now: Wall,
}
fn commit(git: &dyn Git, repo: &Repository) -> Result<String, Refusal> {
    let answer = git.ask(repo, &Ask::new(Look::RevParse, ["--verify", "HEAD"]), 128)?;
    if answer.code != Some(0) {
        return Err(bad("The repository needs a commit."));
    }
    let sha = String::from_utf8(answer.out).map_err(|_| stale())?.trim().to_owned();
    if !matches!(sha.len(), 40 | 64) || !sha.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(stale());
    }
    Ok(sha)
}
impl Work for Verify {
    type Made = (Repository, SkillVerifyReply);
    const POOL: Pool = Pool::Programs;
    const EFFECT: Effect = Effect::Acts;
    // The worker must be able to report the deadline, including process-group teardown.
    const AT_MOST: Duration = LIMIT.saturating_add(AFTER);
    fn work(mut self, outside: &mut dyn Outside) -> Result<Self::Made, Refusal> {
        let git = outside.git(&self.git, LIMIT);
        let repo = git.find(&self.project)?.filter(|found| !found.is_redirected).ok_or_else(|| bad("Choose a Git checkout."))?.repository;
        let head = commit(&*git, &repo)?;
        if digest(&read(outside.files(), &self.file, 32 << 10)?, Some(&self.project)) != self.reply.digest {
            return Err(stale());
        }
        let path = outside.files().at(&self.folder, Last::Itself)?;
        if path.real != self.folder || path.is.is_some() {
            return Err(stale());
        }
        let clone = git.clone_to(&repo, &self.folder, &CloneAs { at: Some(head.clone()), borrows: true, branch: None })?;
        if !clone.is_done() {
            return Err(Refusal::new(ErrorCode::ProgramFailed, "Git could not prepare the detached copy."));
        }
        self.check(outside, &*git, &repo, head, clone.is.expect("the clone is there"))?;
        Ok((repo, self.reply))
    }
}
impl Verify {
    fn check(&mut self, outside: &mut dyn Outside, git: &dyn Git, repo: &Repository, head: String, id: Id) -> Result<(), Refusal> {
        let mut results = vec![];
        let mut state = CheckState::Passed;
        let mut timed_out = false;
        for (args, run) in self.reply.checks.iter().zip(&mut self.runs) {
            let found = outside.files().at(&self.folder, Last::Itself)?;
            if found.real != self.folder || found.is.is_none_or(|it| it.id != id) {
                return Err(stale());
            }
            if let Some(script) = args[0].strip_prefix("./")
                && !self.folder.inside(script).is_some_and(|at| executable(outside.files(), &at, true))
            {
                return Err(bad("Only executable files in the committed copy can be checked."));
            }
            if !run.shorten(git.remaining()) {
                timed_out = true;
                state = CheckState::Failed;
                break;
            }
            let ran = outside.run(run)?;
            timed_out = ran.end == End::TimeUp || git.remaining().is_zero();
            if ran.end == End::Stopped {
                return Err(Refusal::new(ErrorCode::Cancelled, "Verification stopped."));
            }
            if timed_out || ran.end != End::Code(0) {
                state = CheckState::Failed;
            }
            let begins = if ran.cut { Begins::Cut } else { Begins::There };
            let output = secrets::last_lines(&String::from_utf8_lossy(&ran.said), begins, OUTPUT, OUTPUT);
            let output = Text::new(output).map_err(|_| bad("Unreadable diagnostic."))?;
            results.push(CheckResult { command: Line::cleaned(&args.join(" ")), state, output, truncated: ran.cut || ran.said.len() > OUTPUT });
            if state != CheckState::Passed {
                break;
            }
        }
        if !timed_out && (commit(git, repo)? != head || digest(&read(outside.files(), &self.file, 32 << 10)?, Some(&self.project)) != self.reply.digest) {
            return Err(stale());
        }
        // The budget is for the run, not per command. Shorten only diagnostics that were already redacted.
        let mut left = OUTPUT;
        for result in results.iter_mut().rev() {
            if result.output.as_str().len() > left {
                result.truncated = true;
                let tail = secrets::last_lines(result.output.as_str(), Begins::There, OUTPUT, left);
                result.output = Text::new(tail).expect("shortened output");
            }
            left -= result.output.as_str().len();
        }
        self.reply.state = state;
        let summary = timed_out.then(|| Line::cleaned("The checks ran out of time (30 seconds)."));
        self.reply.last = Some(CheckRun { state, at: self.now, head: Some(Line::cleaned(&head)), summary, results });
        Ok(())
    }
}
#[derive(Clone, Debug, PartialEq)]
struct Ran {
    cmd: SkillVerify,
    id: ProjectId,
    project: Place,
    file: Place,
    clean: Remove,
}
impl Step for Ran {
    type Came = <Verify as Work>::Made;
    type Reply = SkillVerifyReply;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Self::Came, Refusal>) -> Outcome<SkillVerifyReply> {
        let (repo, reply) = came?;
        let verified = Verification { repo, digest: reply.digest, last: reply.last.clone().expect("a check was run") };
        let confirm = Confirm { clean: self.clean.clone(), file: self.file.clone(), project: self.project.clone(), verified: verified.clone() };
        cx.wait(on::work(confirm), Cleaned { ran: self, reply, verified })
    }
    fn given_up(self, cx: &mut Cx<'_>, _: GivenUp, _: &Refusal) {
        self.clean.after_cancel(cx);
    }
}
#[derive(Clone, Debug, PartialEq)]
struct Remove {
    folder: Place,
    id: Id,
}
impl Work for Remove {
    type Made = ();
    const POOL: Pool = Pool::Files;
    const EFFECT: Effect = Effect::Writes;
    const AT_MOST: Duration = LIMIT;
    fn work(self, outside: &mut dyn Outside) -> Result<(), Refusal> {
        let files = outside.files();
        let found = files.at(&self.folder, Last::Itself)?;
        if found.is.is_none() {
            return Ok(());
        }
        if found.real != self.folder || found.is.is_none_or(|it| it.id != self.id) {
            return Err(stale());
        }
        let list = files.list(&self.folder, &files::Reach { entries: 500_000, depth: files::DEPTH_MAX, enters: &|_| true })?;
        if list.item.is.id != self.id || list.item.at != self.folder {
            return Err(stale());
        }
        files.remove(&list).map_err(|_| Refusal::new(ErrorCode::NotNow, "Could not remove the temporary checkout."))
    }
}
impl Remove {
    fn after_cancel(self, cx: &mut Cx<'_>) {
        let _ = cx.begin(on::work(self), Removed);
    }
}
#[derive(Debug, Clone, PartialEq)]
struct Removed;
impl Unasked for Removed {}
impl Step for Removed {
    type Came = ();
    type Reply = Done;
    fn go_on(self, _: &mut Cx<'_>, came: Result<(), Refusal>) -> Outcome<Done> {
        came?;
        Ok(Done {}.into())
    }
}
/// Re-read the inputs *after* cleanup. A long cleanup is time enough for a branch or the skill to change.
#[derive(Debug, PartialEq)]
struct Confirm {
    clean: Remove,
    file: Place,
    project: Place,
    verified: Verification,
}
impl Work for Confirm {
    type Made = ();
    const POOL: Pool = Pool::Files;
    const EFFECT: Effect = Effect::Writes;
    const AT_MOST: Duration = LIMIT;
    fn work(self, outside: &mut dyn Outside) -> Result<(), Refusal> {
        self.clean.work(outside)?;
        if still(outside.files(), &self.verified) != Some(true) || digest(&read(outside.files(), &self.file, 32 << 10)?, Some(&self.project)) != self.verified.digest {
            return Err(stale());
        }
        Ok(())
    }
}
#[derive(Clone, Debug, PartialEq)]
struct Cleaned {
    ran: Ran,
    reply: SkillVerifyReply,
    verified: Verification,
}
impl Step for Cleaned {
    type Came = ();
    type Reply = SkillVerifyReply;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<(), Refusal>) -> Outcome<SkillVerifyReply> {
        came?;
        let Ran { cmd, id, project: at, file, .. } = self.ran;
        if marker(cx, &cmd.skill)? != file || project(cx, &cmd)? != Some((id, at)) {
            return Err(stale());
        }
        let table = &mut cx.model[Library].verified;
        if table.len() >= 128
            && let Some(old) = table.iter().min_by_key(|(_, it)| it.last.at).map(|(k, _)| k.clone())
        {
            table.remove(&old);
        }
        table.insert((cmd.skill, id), self.verified);
        Ok(self.reply.into())
    }
    fn given_up(self, cx: &mut Cx<'_>, _: GivenUp, _: &Refusal) {
        self.ran.clean.after_cancel(cx);
    }
}
