//! How a domain uses git and a program that changes something: the same `Work` with answers that the test writes, and with the real ones
//! in a temporary folder. (What the launcher itself promises is in `deckhand-files`: `tests/it/git.rs`, `tests/it/runs.rs`.)

use std::{collections::BTreeMap, fs, process::Command, time::Duration};

use deckhand_protocol::{
    command::desk::Done,
    error::{ErrorCode, Refusal},
};

use super::row;
use crate::{
    engine::{
        Cx, Outcome, Step, Unasked,
        io::{
            Effect, Outside, Pool, Work,
            files::{Item, Last, Listed, New, NewFolder, not_made},
            git::*,
        },
        on,
        testing::{
            Desk, a_real_worker, a_worker_with,
            answers::{Answers, answer, done, linked, ran, repository},
            disk::{Disk, Steps},
            users_git,
        },
    },
    launch::{self, Env, For, Program, ToRun, UsersGit},
    model::place::Place,
    probe::Probe,
};

/// As a domain does it: a checkout beside the project, on a branch of its own. What breaks off is taken back by a job of its own
/// ([`TakeBack`]). (docs/plans/rust-core-engine.md has it as the example.)
#[derive(Debug, PartialEq)]
struct MakeCheckout {
    git: UsersGit,
    of: Place,
    at: Place,
    branch: String,
}
const MAKING: Duration = Duration::from_secs(60);
/// What this very attempt made, and not what has the same name: each only once somebody has said so. Whoever wants to remove the checkout
/// later keeps this in its row.
#[derive(Debug, Clone, PartialEq)]
struct Mine {
    of: Repository,
    folder: Item,
    /// (Git refuses one that is there. A git that was ended in that very moment says nothing, so such a branch stays. It has no commit of
    /// its own.)
    branch: Option<Branch>,
    /// Whether our `worktree add` was at work in the folder. (One that failed has taken back by itself what it did.)
    has_checkout: bool,
}
#[derive(Debug, Clone, PartialEq)]
struct Branch {
    name: String,
    /// The commit that it was made at.
    at: String,
}
#[derive(Debug, Clone, PartialEq)]
struct Made {
    mine: Mine,
    /// How it ended. Nothing but `Code(0)` is a checkout.
    ended: Result<End, Refusal>,
}
impl Work for MakeCheckout {
    type Made = Made;
    const POOL: Pool = Pool::Git;
    const EFFECT: Effect = Effect::Acts;
    const AT_MOST: Duration = MAKING.saturating_add(AFTER);
    fn work(self, outside: &mut dyn Outside) -> Result<Made, Refusal> {
        let git = outside.git(&self.git, MAKING);
        let found = git.find(&self.of)?.filter(|found| !found.is_redirected);
        let Some(Found { repository: of, .. }) = found else { return Err(Refusal::new(ErrorCode::NotFound, "That is no repository of its own.")) };
        // It makes the folder itself, where nothing is, and git takes an empty one: so it is known which one is its own
        let folder = outside.files().make(&self.at, &New::Folder(NewFolder { mode: 0o777, files: vec![] }));
        let folder = folder.map_err(|not| not_made(self.at.name(), &not))?;
        // From here on something is there, so an error of git's is told with that
        let mut mine = Mine { of, folder, branch: None, has_checkout: false };
        let ended = self.fill(&*git, &mut mine);
        Ok(Made { mine, ended })
    }
}
impl MakeCheckout {
    fn fill(self, git: &dyn Git, mine: &mut Mine) -> Result<End, Refusal> {
        let Some(at) = commit(git, &mine.of, "HEAD")? else { return Err(Refusal::new(ErrorCode::NotFound, "There is no commit yet.")) };
        let branch = git.change(&mine.of, &Ask::new(Change::Branch, ["--", &self.branch, &at]))?;
        if !branch.is_done() {
            return Ok(branch.ran.end);
        }
        let checkout = Ask::new(Change::WorktreeAdd, ["--".as_ref(), self.at.path().as_os_str(), self.branch.as_ref()]);
        mine.branch = Some(Branch { name: self.branch, at });
        let ended = git.change(&mine.of, &checkout)?.ran.end;
        mine.has_checkout = !matches!(ended, End::Code(1..));
        Ok(ended)
    }
}
/// Which one this name leads to. `None`: there is no such name.
fn commit(git: &dyn Git, of: &Repository, name: &str) -> Result<Option<String>, Refusal> {
    let Answer { code, out, .. } = git.ask(of, &Ask::new(Look::RevParse, ["--verify", "-q", name]), 100)?;
    match code {
        Some(0) => Ok(Some(String::from_utf8_lossy(&out).trim().into())),
        Some(1) => Ok(None),
        _ => Err(Refusal::new(ErrorCode::ProgramFailed, "Git doesn't say which commit that is.")),
    }
}

/// Takes back what an attempt made, as far as nobody has put anything into it since. **Each thing by its own proof, or it stays:** that the
/// folder is ours says nothing of what is in it, nor of the branch. A job of its own: the one that made it has no time left, or was
/// cancelled, and then nothing begins in it any more.
#[derive(Debug, PartialEq)]
struct TakeBack {
    git: UsersGit,
    mine: Mine,
    /// `Cx::nonce`.
    nonce: String,
}
const UNDOING: Duration = Duration::from_secs(20);
/// To put back what isn't to go: also when it was the look at it that took too long.
const PUTTING_BACK: Duration = Duration::from_secs(5);
/// What is there all the same, for the user.
#[derive(Debug, Clone, PartialEq)]
struct Stays {
    /// Where. That can be another name than it was made with.
    folder: Option<Place>,
    branch: bool,
}
impl Work for TakeBack {
    type Made = Stays;
    const POOL: Pool = Pool::Git;
    const EFFECT: Effect = Effect::Acts;
    const AT_MOST: Duration = UNDOING.saturating_add(PUTTING_BACK).saturating_add(AFTER).saturating_add(AFTER);
    fn work(self, outside: &mut dyn Outside) -> Result<Stays, Refusal> {
        let git = outside.git(&self.git, UNDOING);
        let folder = if self.mine.has_checkout { self.take_checkout(outside, &*git) } else { self.take_empty(outside) };
        Ok(Stays { folder, branch: self.take_branch(&*git) })
    }
}
/// (nobody but this job knows the name that it gives something)
fn is_there(outside: &mut dyn Outside, at: &Place) -> Result<bool, Refusal> {
    Ok(outside.files().at(at, Last::Itself)?.is.is_some())
}
impl TakeBack {
    /// The folder that was made, and no other one that has its name.
    fn is_ours(&self, outside: &mut dyn Outside, at: &Place) -> Result<bool, Refusal> {
        Ok(outside.files().at(at, Last::Itself)?.is.is_some_and(|now| self.mine.folder.is.is_still(&now)))
    }

    /// Only the folder. Git isn't even asked what is in it: that isn't ours, and keeps it.
    fn take_empty(&self, outside: &mut dyn Outside) -> Option<Place> {
        let folder = &self.mine.folder;
        let left = outside.files().remove(&Listed::only(folder.clone())).err().and_then(|not| not.left).map(|left| left.at);
        // (one that can't be looked at may be there)
        left.or_else(|| self.is_ours(outside, &folder.at).unwrap_or(true).then(|| folder.at.clone()))
    }

    /// **First out of everybody's reach, then looked at, then gone.** Whoever puts a file into it by the name that they know does so before
    /// the look, or can't.
    fn take_checkout(&self, outside: &mut dyn Outside, git: &dyn Git) -> Option<Place> {
        let (of, at) = (&self.mine.of, &self.mine.folder.at);
        let moves = |from: &Place, to: &Place| Ask::new(Change::WorktreeMove, ["--".as_ref(), from.path().as_os_str(), to.path().as_os_str()]);
        let aside = at.folder().and_then(|folder| folder.inside(&format!("{}.removing-{}", at.name(), self.nonce)));
        let aside = aside.filter(|aside| {
            self.is_ours(outside, at) == Ok(true) && {
                let did = git.change(of, &moves(at, aside));
                is_there(outside, aside).unwrap_or(did.is_ok_and(|it| it.is_done()))
            }
        });
        // (git never came so far, or it is one that it doesn't move: locked, or with submodules in it)
        let Some(aside) = aside else { return self.take_empty(outside) };
        if self.is_untouched(outside, git, &aside) {
            // (without `--force`, so git looks once more. What it leaves keeps this name, which says what it is)
            let _ = git.change(of, &Ask::new(Change::WorktreeRemove, ["--".as_ref(), aside.path().as_os_str()]));
        } else if is_there(outside, at) == Ok(false) {
            let _ = outside.git(&self.git, PUTTING_BACK).change(of, &moves(&aside, at));
        }
        // (git moves it into a folder that came there in that moment)
        let elsewhere = [Some(aside.clone()), at.inside(aside.name())].into_iter().flatten().find(|it| is_there(outside, it).unwrap_or(true));
        elsewhere.or_else(|| self.is_ours(outside, at).unwrap_or(true).then(|| at.clone()))
    }
    /// Whether it is as we made it: our folder, with our branch at its commit, and nothing else in it, also no file that git ignores, such as
    /// an `.env`.
    fn is_untouched(&self, outside: &mut dyn Outside, git: &dyn Git, aside: &Place) -> bool {
        let found = git.find(aside).ok().flatten().map(|found| found.repository);
        let checkout = found.filter(|it| it.work_tree() == aside.path() && it.common_dir() == self.mine.of.common_dir());
        let (Some(checkout), Some(Branch { name, at }), Ok(true)) = (checkout, &self.mine.branch, self.is_ours(outside, aside)) else { return false };
        let all = Ask::new(Look::Status, ["--porcelain=v2", "--branch", "-z", "--untracked-files=all", "--ignored=matching"]);
        // (it says `# branch.oid 0123…`, `# branch.head task`, and for each file a line that begins otherwise)
        let Ok(Answer { code: Some(0), out, .. }) = git.ask(&checkout, &all, 4096) else { return false };
        let lines: Vec<&[u8]> = out.split(|byte| *byte == 0).filter(|line| !line.is_empty()).collect();
        let says = |line: String| lines.contains(&line.as_bytes());
        says(format!("# branch.oid {at}")) && says(format!("# branch.head {name}")) && lines.iter().all(|line| line.starts_with(b"# "))
    }

    /// If it still is where it was made. Whether it stays.
    fn take_branch(&self, git: &dyn Git) -> bool {
        let Mine { of, branch: Some(Branch { name, at }), .. } = &self.mine else { return false };
        let now = || commit(git, of, &format!("refs/heads/{name}"));
        if now().is_ok_and(|now| now.as_ref() == Some(at)) {
            // Somebody can move it right now. Git keeps one that is checked out, or has a commit of its own: so only a name can be lost
            // here, and never a commit. (`update-ref -d` would know its commit, and take it from under a checkout)
            let _ = git.change(of, &Ask::new(Change::Branch, ["-d", "--", name]));
        }
        now() != Ok(None)
    }
}

/// What became of it goes to the core, which goes on with it.
#[derive(Debug, Clone, PartialEq)]
struct IsMade;
impl Step for IsMade {
    type Came = Made;
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Made, Refusal>) -> Outcome<Done> {
        // (an error: nothing was done)
        let ended = came.and_then(|Made { mine, ended }| {
            if ended != Ok(End::Code(0)) {
                let (git, nonce) = (launch::git(cx)?, cx.nonce());
                cx.model[Probe].set("nonce", &nonce); // (in its row, so that a later core can find it)
                cx.begin(on::work(TakeBack { git, mine, nonce }), IsTakenBack)?;
            }
            ended
        });
        cx.model[Probe].set("made", &ended.map_or_else(|why| format!("{:?}", why.code()), |end| format!("{end:?}")));
        Ok(Done {}.into())
    }
}
impl Unasked for IsMade {
    fn still(&self, _: &Cx<'_>) -> bool {
        true
    }
}
#[derive(Debug, Clone, PartialEq)]
struct IsTakenBack;
impl Step for IsTakenBack {
    type Came = Stays;
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Stays, Refusal>) -> Outcome<Done> {
        let says = |Stays { folder, branch }: Stays| format!("{} {branch}", folder.as_ref().map_or("nothing", Place::name));
        cx.model[Probe].set("stays", &came.map_or_else(|why| why.to_string(), says));
        Ok(Done {}.into())
    }
}
impl Unasked for IsTakenBack {
    fn still(&self, _: &Cx<'_>) -> bool {
        true
    }
}

const HEAD: &str = "/w/r: rev-parse --verify -q HEAD";
const NEW_BRANCH: &str = "/w/r: branch -- task c0";
const ADD: &str = "/w/r: worktree add -- /w/task task";
/// A core in which this has begun. It knows the repository.
fn making(prepare: impl FnOnce(&Answers, &Disk)) -> Desk {
    let mut desk = Desk::new();
    let (answers, disk) = (desk.there.0.borrow().answers.clone(), desk.there.0.borrow().files.clone());
    answers.to("find /w/r", || Ok(Some(Found { repository: repository("/w/r"), is_redirected: false })));
    answers.to(HEAD, || answer("c0\n"));
    prepare(&answers, &disk);
    let place = |path: &str| Place::new(path).unwrap();
    desk.does(|cx| {
        launch::users_environment(cx, [("HOME".into(), "/home/ada".into())].into());
        let work = MakeCheckout { git: launch::git(cx).unwrap(), of: place("/w/r"), at: place("/w/task"), branch: "task".into() };
        cx.begin(on::work(work), IsMade).unwrap();
    });
    desk
}
fn asked(desk: &Desk) -> Vec<String> {
    desk.there.0.borrow().answers.asked().into_iter().map(|(question, _)| question).collect()
}
fn ends(end: End) -> Result<Did, Refusal> {
    Ok(Did { ran: ran(end, ""), left: None })
}
/// What git does or says in the second job of [`MakeCheckout`]. The numbers are [`End::Code`].
#[derive(Clone, Copy)]
enum Git2 {
    MovesIt(i32),
    /// The checkout there.
    Finds,
    /// [`Answer::code`], and what it says of that checkout.
    Says(Option<i32>, &'static str),
    /// It takes all the time that there was for taking back, and nothing comes of it.
    IsSlow,
    Removes(i32),
    PutsItBack(i32),
    /// The commit of the branch.
    IsAt(Option<&'static str>),
    Deletes(i32),
}
/// That job asks these, and none but these. `wanted`: what it says that stays.
fn takes_back(desk: &mut Desk, says: &[Git2], wanted: &str) {
    let (answers, disk) = (desk.there.0.borrow().answers.clone(), desk.there.0.borrow().files.clone());
    let aside = format!("/w/task.removing-{}", row(desk, "nonce").unwrap());
    asked(desk);
    let mut questions = vec![];
    for says in says.iter().copied() {
        let (disk, aside) = (disk.clone(), aside.clone());
        let mut to = |question: String| {
            questions.push(question.clone());
            question
        };
        // (one that ends with 0 has done it)
        match says {
            Git2::MovesIt(code) => answers.to(&to(format!("/w/r: worktree move -- /w/task {aside}")), move || {
                (code == 0).then(|| disk.rename("/w/task", aside));
                ends(End::Code(code))
            }),
            Git2::Finds => answers.to(&to(format!("find {aside}")), move || Ok(Some(Found { repository: linked(&aside, "/w/r"), is_redirected: false }))),
            Git2::Says(code, out) => {
                let question = to(format!("{aside}: status --porcelain=v2 --branch -z --untracked-files=all --ignored=matching"));
                answers.to(&question, move || Ok(Answer { code, ..answer(out).unwrap() }));
            }
            Git2::IsSlow => {
                let (question, late) = (to(format!("{aside}: status --porcelain=v2 --branch -z --untracked-files=all --ignored=matching")), answers.clone());
                answers.to(&question, move || {
                    late.takes_all_the_time();
                    Err::<Answer, _>(Refusal::new(ErrorCode::Timeout, "too long"))
                });
            }
            Git2::Removes(code) => answers.to(&to(format!("/w/r: worktree remove -- {aside}")), move || {
                (code == 0).then(|| disk.delete(aside));
                ends(End::Code(code))
            }),
            Git2::PutsItBack(code) => answers.to(&to(format!("/w/r: worktree move -- {aside} /w/task")), move || {
                (code == 0).then(|| disk.rename(aside, "/w/task"));
                ends(End::Code(code))
            }),
            Git2::IsAt(commit) => {
                answers.to(&to("/w/r: rev-parse --verify -q refs/heads/task".into()), move || Ok(Answer { code: Some(i32::from(commit.is_none())), ..answer(commit.unwrap_or_default()).unwrap() }))
            }
            Git2::Deletes(code) => answers.to(&to("/w/r: branch -d -- task".into()), move || ends(End::Code(code))),
        }
    }
    desk.works("TakeBack");
    assert_eq!(row(desk, "stays").unwrap(), wanted.replace("aside", aside.rsplit('/').next().unwrap()));
    assert_eq!(asked(desk), questions);
}

#[test]
fn a_domains_git_is_what_its_test_says() {
    use Git2::*;
    // all is well
    let mut desk = making(|git, _| [NEW_BRANCH, ADD].into_iter().for_each(|it| git.to(it, done)));
    desk.works("MakeCheckout");
    assert_eq!((row(&desk, "made").as_deref(), asked(&desk)), (Some("Code(0)"), ["find /w/r", HEAD, NEW_BRANCH, ADD].map(String::from).to_vec()));
    assert!(!desk.is_at_work("TakeBack"));
    // it takes too long, or is cancelled in the middle: another job takes it back. What isn't as it was made, or can't be told, stays
    let untouched = "# branch.oid c0\0# branch.head task\0";
    for end in [End::TimeUp, End::Stopped] {
        for (does, stays) in [
            (&[MovesIt(0), Finds, Says(Some(0), untouched), Removes(0), IsAt(Some("c0\n")), Deletes(0), IsAt(None)][..], "nothing false"),
            (&[MovesIt(0), Finds, Says(Some(0), untouched), Removes(128), IsAt(Some("c0\n")), Deletes(1), IsAt(Some("c0\n"))], "aside true"),
            (&[MovesIt(0), Finds, Says(None, untouched), PutsItBack(0), IsAt(Some("c0\n")), Deletes(1), IsAt(Some("c0\n"))], "task true"),
            (&[MovesIt(0), Finds, Says(None, untouched), PutsItBack(128), IsAt(Some("c1\n")), IsAt(Some("c1\n"))], "aside true"),
            // (what the look took isn't missing when it is put back. Nobody can tell of the branch any more)
            (&[MovesIt(0), Finds, IsSlow, PutsItBack(0)], "task true"),
            (&[MovesIt(128), IsAt(Some("c0\n")), Deletes(1), IsAt(Some("c0\n"))], "task true"),
        ] {
            let mut desk = making(|git, disk| {
                let (steps, disk) = (disk.steps().clone(), disk.clone());
                git.to(NEW_BRANCH, done);
                git.to(ADD, move || {
                    disk.put("/w/task/a", "one");
                    (end == End::Stopped).then(|| steps.stops(0));
                    ends(end)
                });
            });
            desk.works("MakeCheckout");
            assert_eq!(row(&desk, "made"), Some(format!("{end:?}")));
            desk.there.0.borrow().files.steps().forget(); // (it had nothing more to ask)
            takes_back(&mut desk, does, stays);
        }
    }
    // cancelled before it begins: nothing was done, and there is nothing to take back
    let mut desk = making(|_, disk| disk.steps().stops(0));
    desk.works("MakeCheckout");
    assert_eq!((row(&desk, "made").as_deref(), asked(&desk).len(), desk.is_at_work("TakeBack")), (Some("Cancelled"), 0, false));
    // and once there is a folder: that goes, and git isn't asked about it
    let mut desk = making(|_, disk| When(2, 0).stops(disk.steps()));
    desk.works("MakeCheckout");
    assert_eq!((row(&desk, "made").as_deref(), asked(&desk).len()), (Some("Cancelled"), 1));
    assert!(desk.there.0.borrow().files.thing("/w/task").is_some());
    takes_back(&mut desk, &[], "nothing false");
    assert!(desk.there.0.borrow().files.thing("/w/task").is_none());
    // another folder that has its name by then is somebody else's
    let mut desk = making(|git, _| git.to(NEW_BRANCH, || ends(End::Code(128))));
    desk.works("MakeCheckout");
    {
        let world = desk.there.0.borrow();
        world.files.delete("/w/task");
        world.files.folder("/w/task");
    }
    takes_back(&mut desk, &[], "nothing false");
    assert!(desk.there.0.borrow().files.thing("/w/task").is_some());
    // the core is killed right before it: nobody hears of it
    let mut desk = making(|_, disk| disk.steps().dies(0));
    desk.works("MakeCheckout");
    assert_eq!((row(&desk, "made"), asked(&desk).len()), (None, 0));
}

/// What the real one refuses or cuts, the made-up one does, too.
#[test]
fn the_made_up_git_keeps_the_rules() {
    let (answers, of) = (Answers::default(), repository("/w/r"));
    let git = a_worker_with(Disk::default().files(), &answers).git(&users_git("/home/ada".as_ref(), "/bin", &[]), MAKING);
    let not = |why: Result<(), Refusal>| assert_eq!(why.unwrap_err().code(), ErrorCode::BadArguments);
    not(git.ask(&of, &Ask::new(Look::Status, ["-v"]), 9).map(drop));
    not(git.change(&of, &Ask::new(Change::Branch, ["-D", "main"])).map(drop));
    assert!(answers.asked().is_empty());
    answers.to("/w/r: ls-files -z", || answer("a\0b\0"));
    answers.to("/w/r: ls-files -z", || answer("a\0b\0"));
    let list = |most| git.ask(&of, &Ask::new(Look::LsFiles, ["-z"]), most).unwrap();
    assert_eq!((list(4), list(3)), (answer("a\0b\0").unwrap(), Answer { code: None, ..answer("a\0b").unwrap() }));
    // and what it was given to read is there to be looked at
    answers.to("/w/r: commit", || Ok(Committed { did: done().unwrap(), head: Head::New("1234".into()) }));
    assert_eq!(git.commit(&of, "why").unwrap().head, Head::New("1234".into()));
    assert_eq!(answers.asked().last().unwrap(), &("/w/r: commit".into(), b"why".to_vec()));
}

// ---- the real ones

struct Home(tempfile::TempDir);
impl Home {
    /// With a repository `r` that has a commit.
    fn new() -> Self {
        let home = Self(tempfile::tempdir().unwrap());
        fs::write(home.at(".gitconfig").path(), "[user]\nname = t\nemail = t@example.invalid\n[init]\ndefaultBranch = main\n").unwrap();
        for args in [&["init", "-q", "r"][..], &["-C", "r", "commit", "-q", "--allow-empty", "-m", "one"]] {
            assert!(Command::new("git").env_clear().envs(&**home.git().env()).current_dir(home.path()).args(args).status().unwrap().success());
        }
        home
    }
    fn path(&self) -> std::path::PathBuf {
        self.0.path().canonicalize().unwrap()
    }
    fn at(&self, name: &str) -> Place {
        Place::new(self.path().join(name).to_str().unwrap()).unwrap()
    }
    fn git(&self) -> UsersGit {
        users_git(&self.path(), &std::env::var("PATH").unwrap(), &[])
    }
    fn makes(&self, at: &str, branch: &str, steps: &Steps) -> Result<Made, Refusal> {
        MakeCheckout { git: self.git(), of: self.at("r"), at: self.at(at), branch: branch.into() }.work(&mut a_real_worker(&self.path(), steps))
    }
    fn takes_back(&self, made: Made, steps: &Steps) -> Stays {
        TakeBack { git: self.git(), mine: made.mine, nonce: "0123456789abcdef".into() }.work(&mut a_real_worker(&self.path(), steps)).unwrap()
    }
    /// What a git of the test's own says there, in one line.
    fn says(&self, within: &str, args: &[&str]) -> String {
        let made = Command::new("git").env_clear().envs(&**self.git().env()).current_dir(self.at(within).path()).args(args).output().unwrap();
        String::from_utf8(made.stdout).unwrap().trim().replace('\n', " ")
    }
    fn branches(&self) -> String {
        self.says("r", &["for-each-ref", "--format=%(refname:short)", "refs/heads"])
    }
}
/// In which of the acts, and at which of its steps.
#[derive(Debug, Clone, Copy)]
struct When(usize, usize);
impl When {
    fn happens(self, steps: &Steps, does: impl FnOnce() + 'static) {
        let (Self(act, step), later) = (self, steps.clone());
        match act {
            0 => steps.meanwhile(step, does),
            _ => steps.meanwhile(0, move || Self(act - 1, step).happens(&later, does)),
        }
    }
    fn stops(self, steps: &Steps) {
        let it = steps.clone();
        self.happens(steps, move || it.is_cancelled(true));
    }
}
/// Once for each step at which something can happen.
fn at_each_step(does: impl Fn(When, &Steps)) {
    let mut count = 0;
    let mut happens = |act, step| {
        let steps = Steps::default();
        does(When(act, step), &steps);
        count += usize::from(steps.all_happened());
        steps.all_happened()
    };
    (0..).take_while(|act| (0..).take_while(|step| happens(*act, *step)).count() > 0).for_each(drop);
    assert!(count > 1, "there is more than one step");
}

#[test]
fn a_domains_work_runs_on_the_real_git() {
    let home = Home::new();
    let made = home.makes("task", "task", &Steps::default()).unwrap();
    assert_eq!((made.ended.clone(), home.says("task", &["symbolic-ref", "HEAD"]).as_str(), home.branches().as_str()), (Ok(End::Code(0)), "refs/heads/task", "main task"));
    // the same again, or beside another one: nothing of that one's goes
    fs::write(home.at("task/not-yet-added").path(), "keep this").unwrap();
    assert_eq!(home.makes("task", "other", &Steps::default()).unwrap_err().code(), ErrorCode::AlreadyExists);
    let again = home.makes("again", "task", &Steps::default()).unwrap();
    assert_eq!((&again.ended, again.mine.branch.is_some()), (&Ok(End::Code(128)), false));
    assert_eq!(home.takes_back(again, &Steps::default()), NOTHING);
    assert_eq!((fs::read(home.at("task/not-yet-added").path()).unwrap(), home.branches().as_str()), (b"keep this".to_vec(), "main task"));
    // no words of ours have a folder in them
    fs::rename(home.path().join("r"), home.path().join("moved")).unwrap();
    let why = home.makes("other", "other", &Steps::default()).unwrap_err();
    assert_eq!((why.code(), why.message()), (ErrorCode::NotFound, "Git can't do that: r isn't there any more."));
}
const NOTHING: Stays = Stays { folder: None, branch: false };
/// Wherever it breaks off, all that it made goes, and with it nothing that somebody put there meanwhile.
#[test]
fn a_checkout_that_breaks_off_is_taken_back() {
    at_each_step(|when, steps| {
        let home = Home::new();
        when.stops(steps);
        match home.makes("task", "task", steps) {
            Ok(made) if made.ended != Ok(End::Code(0)) => assert_eq!(home.takes_back(made, &Steps::default()), NOTHING, "{when:?}"),
            made => assert_eq!(made.is_ok(), !steps.all_happened(), "{when:?}"),
        }
        assert!(!steps.all_happened() || (!home.at("task").path().exists() && home.branches() == "main"), "{when:?}");
    });
    // all of it is there, and somebody has used it: a file, one that git ignores, a commit, another branch, or a lock
    type Uses = fn(&Home);
    let uses: [(Uses, bool, &str); 6] = [
        (|_| {}, false, "main"),
        (|home| fs::write(home.at("task/new").path(), "theirs").unwrap(), true, "main task"),
        (|home| fs::write(home.at("task/.env").path(), "theirs").unwrap(), true, "main task"),
        (|home| drop(home.says("task", &["commit", "-q", "--allow-empty", "-m", "theirs"])), true, "main task"),
        (|home| drop(home.says("task", &["switch", "-q", "-c", "theirs"])), true, "main theirs"),
        (|home| drop(home.says("r", &["worktree", "lock", "../task"])), true, "main task"),
    ];
    for (n, (uses, stays, branches)) in uses.into_iter().enumerate() {
        let home = Home::new();
        fs::write(home.at("r/.git/info/exclude").path(), ".env\n").unwrap();
        let made = home.makes("task", "task", &Steps::default()).unwrap();
        uses(&home);
        assert_eq!(home.takes_back(made, &Steps::default()), Stays { folder: stays.then(|| home.at("task")), branch: branches.contains("task") }, "{n}");
        assert_eq!((home.at("task/.git").path().exists(), &*home.branches(), fs::read_dir(home.path()).unwrap().count()), (stays, branches, if stays { 3 } else { 2 }), "{n}");
    }
    // what somebody has put into the folder before git came
    let home = Home::new();
    let made = home.makes("task", "main", &Steps::default()).unwrap();
    fs::write(home.at("task/a").path(), "theirs").unwrap();
    assert_eq!(home.takes_back(made, &Steps::default()), Stays { folder: Some(home.at("task")), branch: false });
    assert!(home.at("task/a").path().exists());
}
/// Whenever somebody is at work there while it is taken back: what they did is there afterwards, or where the answer says.
#[test]
fn what_comes_while_it_is_taken_back_stays() {
    let made = || {
        let home = Home::new();
        fs::write(home.at("r/.git/info/exclude").path(), ".env\n").unwrap();
        let made = home.makes("task", "task", &Steps::default()).unwrap();
        assert_eq!(made.ended, Ok(End::Code(0)));
        (home, made)
    };
    let is_somewhere = |home: &Home, stays: &Stays, is_it: &dyn Fn(&Place) -> bool| [Some(home.at("task")), stays.folder.clone()].iter().flatten().any(is_it);
    let wrote = std::rc::Rc::new(std::cell::Cell::new(0));
    // a file that git ignores, as long as the folder has the name that they know
    at_each_step(|when, steps| {
        let ((home, made), wrote, before) = (made(), wrote.clone(), wrote.get());
        let env = home.at("task/.env");
        let writes = wrote.clone();
        when.happens(steps, move || writes.set(writes.get() + usize::from(fs::write(env.path(), "theirs").is_ok())));
        let stays = home.takes_back(made, steps);
        let is_there = is_somewhere(&home, &stays, &|at| at.inside(".env").unwrap().path().exists());
        assert_eq!((is_there, stays.folder.is_some()), (wrote.get() > before, wrote.get() > before), "{when:?} {stays:?}");
    });
    assert!(wrote.get() > 0);
    // a checkout of their own in its place, with a commit that no branch has
    at_each_step(|when, steps| {
        let (home, made) = made();
        let theirs = home.says("r", &["commit-tree", "HEAD^{tree}", "-m", "theirs"]);
        let (env, folder, commit) = (home.git().env().clone(), home.at("r"), theirs.clone());
        when.happens(steps, move || {
            for args in [&["worktree", "move", "../task", "../kept"][..], &["worktree", "add", "-q", "--detach", "../task", &commit]] {
                let _ = Command::new("git").env_clear().envs(&*env).current_dir(folder.path()).args(args).output().unwrap();
            }
        });
        let stays = home.takes_back(made, steps);
        let is_there = is_somewhere(&home, &stays, &|at| at.path().exists() && home.says(at.name(), &["rev-parse", "HEAD"]) == theirs);
        assert_eq!(is_there, steps.all_happened(), "{when:?} {stays:?}");
    });
    // a folder of theirs, where one that is used has to go back to
    at_each_step(|when, steps| {
        let (home, made) = made();
        fs::write(home.at("task/new").path(), "theirs").unwrap();
        let folder = home.at("task");
        when.happens(steps, move || drop(fs::create_dir(folder.path())));
        let stays = home.takes_back(made, steps);
        assert!(stays.folder.as_ref().is_some_and(|at| at.inside("new").unwrap().path().exists()), "{when:?} {stays:?}");
    });
}

/// A program: with its folder and environment, and its last words.
#[test]
fn a_domains_program_runs_on_both() {
    let home = Home::new();
    let to_run = |program: Program, args: &[&str], folder: Place| ToRun {
        program,
        args: args.iter().map(|arg| arg.to_string()).collect(),
        folder,
        env: Env { is_for: For::Nobody { path: None, passes: vec!["MINE".into()] }, sets: [("TASK".into(), Some("t1".into()))].into() },
        within: Duration::from_secs(60),
    };
    let mut desk = Desk::new();
    let users = [("HOME", home.path().to_str().unwrap().to_owned()), ("PATH", std::env::var("PATH").unwrap()), ("MINE", "yes".into()), ("API_KEY", "secret".into())];
    desk.does(|cx| {
        let nobody = |it: Refusal| assert_eq!((it.code(), it.message()), (ErrorCode::Busy, "Deckhand doesn't know the environment of your shell yet."));
        nobody(launch::run(cx, to_run(Program::Named("sh".into()), &[], home.at("r"))).unwrap_err());
        nobody(launch::git(cx).unwrap_err());
        launch::users_environment(cx, users.map(|(name, is)| (name.into(), is)).into());
    });
    let run = |desk: &mut Desk, it: ToRun| {
        let mut run = None;
        desk.does(|cx| run = Some(launch::run(cx, it)));
        run.unwrap()
    };
    let script = ["-c", "echo $TASK $MINE $API_KEY; basename \"$PWD\"; exit 3"];
    let it = run(&mut desk, to_run(Program::Named("sh".into()), &script, home.at("r"))).unwrap();
    assert_eq!(format!("{it:?}"), "Run(sh)");
    let made = a_real_worker(&home.path(), &Steps::default()).run(&it).unwrap();
    assert_eq!((made.end, String::from_utf8(made.said).unwrap()), (End::Code(3), "t1 yes\nr\n".into()));
    // one that can't begin is an error, by name
    let none = run(&mut desk, to_run(Program::At(home.at("none")), &[], home.at("r"))).unwrap();
    let why = a_real_worker(&home.path(), &Steps::default()).run(&none).unwrap_err();
    assert!(why.code() == ErrorCode::NotFound && why.message().starts_with("none can't be run in r: "), "{why:?}");
    // nor does one that has no time
    let late = run(&mut desk, ToRun { within: Duration::ZERO, ..to_run(Program::Named("sh".into()), &["-c", "echo > made"], home.at("r")) }).unwrap();
    assert_eq!(a_real_worker(&home.path(), &Steps::default()).run(&late).unwrap_err().code(), ErrorCode::Timeout);
    assert!(!home.at("r/made").path().exists());
    // what can't be one is refused before there is a job
    for (program, args) in [("", &[][..]), ("./sh", &[]), ("sh", &["a\0b"])] {
        assert_eq!(run(&mut desk, to_run(Program::Named(program.into()), args, home.at("r"))).unwrap_err().code(), ErrorCode::BadArguments);
    }
    let named = ToRun { env: Env { is_for: For::User, sets: BTreeMap::from([("A=B".into(), Some(String::new()))]) }, ..to_run(Program::Named("sh".into()), &[], home.at("r")) };
    assert_eq!(run(&mut desk, named).unwrap_err().code(), ErrorCode::BadArguments);

    // and with the test's own answer
    let answers = Answers::default();
    let question = format!("{}: sh -c {:?}", home.path().join("r").display(), script[1]);
    answers.to(&question, || Ok(ran(End::Code(0), "fine")));
    assert_eq!(a_worker_with(Disk::default().files(), &answers).run(&it).unwrap(), ran(End::Code(0), "fine"));
}
/// The user's own git has all that is theirs, and nothing of a terminal's or of Deckhand's.
#[test]
fn the_users_git_has_their_environment() {
    let git = users_git("/home/ada".as_ref(), "/bin", &[("SSH_AUTH_SOCK", "/s"), ("TMUX", "/t"), ("DECKHAND_TOKEN", "x")]);
    let has = |name: &str| git.env().get(name).map(String::as_str);
    assert_eq!((has("HOME"), has("PATH"), has("SSH_AUTH_SOCK"), has("TMUX"), has("DECKHAND_TOKEN")), (Some("/home/ada"), Some("/bin"), Some("/s"), None, None));
}

/// Whenever somebody leads the checkout elsewhere: nothing is committed, there or here.
#[test]
fn a_commit_never_takes_another_checkouts_index() {
    for is_linked in [true, false] {
        at_each_step(|when, steps| {
            let (home, here) = (Home::new(), if is_linked { "task" } else { "r" });
            assert_eq!(home.makes("task", "task", &Steps::default()).unwrap().ended, Ok(End::Code(0)));
            home.says(".", &["clone", "-q", "r", "other"]);
            let git = a_real_worker(&home.path(), steps).git(&home.git(), MAKING);
            let of = git.find(&home.at(here)).unwrap().unwrap().repository;
            for checkout in ["task", "r", "other"] {
                fs::write(home.at(checkout).path().join("note"), checkout).unwrap();
                home.says(checkout, &["add", "note"]);
            }
            // (at the very first one nobody has looked yet: then the other one is the repository at this place)
            let is_before = !is_linked && matches!(when, When(0, 0));
            let (at, elsewhere, kept) = (home.at(&format!("{here}/.git")), home.at("other/.git"), home.at("kept"));
            when.happens(steps, move || {
                fs::rename(at.path(), kept.path()).unwrap();
                let leads = || fs::write(at.path(), format!("gitdir: {}\n", elsewhere.path().display()));
                if is_linked { leads().unwrap() } else { fs::rename(elsewhere.path(), at.path()).unwrap() }
            });
            let commits = git.commit(&of, "mine");
            if !steps.all_happened() {
                assert!(matches!(commits, Ok(Committed { head: Head::New(_), .. })), "{commits:?}");
            } else if !is_before {
                assert_eq!(commits.unwrap_err().code(), ErrorCode::Conflict, "{when:?}");
                // (the one that was named, wherever it is now, and the other one)
                for git in if is_linked { ["r", "other"] } else { ["kept", "r"] } {
                    assert_eq!(home.says(git, &["log", "--all", "--format=%s"]), "one", "{when:?} {git}");
                }
            }
        });
    }
}

/// A folder that comes there meanwhile is somebody else's, though it is empty. And a clone that breaks off leaves nothing, or says so.
#[test]
fn a_clone_has_a_folder_of_its_own() {
    let clones = |home: &Home, steps: &Steps, how: &CloneAs| {
        let git = a_real_worker(&home.path(), steps).git(&home.git(), MAKING);
        let of = a_real_worker(&home.path(), &Steps::default()).git(&home.git(), MAKING).find(&home.at("r")).unwrap().unwrap().repository;
        git.clone_to(&of, &home.at("copy"), how)
    };
    at_each_step(|when, steps| {
        let home = Home::new();
        let (theirs, kept) = (home.at("copy"), home.at("kept"));
        when.happens(steps, move || {
            let _ = fs::rename(theirs.path(), kept.path()); // (ours, if it is there by then)
            fs::create_dir(theirs.path()).unwrap();
        });
        let made = clones(&home, steps, &CloneAs::default());
        assert_eq!(made.as_ref().is_ok_and(Cloned::is_done), !steps.all_happened(), "{when:?} {made:?}");
        if steps.all_happened() {
            assert!(made.is_err_and(|why| [ErrorCode::AlreadyExists, ErrorCode::NotFound].contains(&why.code())), "{when:?}");
            assert!(fs::read_dir(home.at("copy").path()).unwrap().next().is_none(), "{when:?}");
        }
    });
    // somebody moves the folder that it is in: what is there by then is named
    let was_left = std::cell::Cell::new(false);
    at_each_step(|when, steps| {
        let home = Home::new();
        let (inside, moved) = (home.at("in"), home.at("moved"));
        fs::create_dir(inside.path()).unwrap();
        when.happens(steps, move || fs::rename(inside.path(), moved.path()).unwrap());
        let git = a_real_worker(&home.path(), steps).git(&home.git(), MAKING);
        let of = a_real_worker(&home.path(), &Steps::default()).git(&home.git(), MAKING).find(&home.at("r")).unwrap().unwrap().repository;
        let made = git.clone_to(&of, &home.at("in/copy"), &CloneAs::default());
        assert_eq!(made.as_ref().is_ok_and(Cloned::is_done), !steps.all_happened(), "{when:?} {made:?}");
        if let Ok(Cloned { left: Some(left), .. }) = made {
            assert_eq!(left, home.at("moved/copy"));
            assert!(left.path().exists());
            was_left.set(true);
        }
    });
    assert!(was_left.get());
    // the source goes on, or the job is stopped
    at_each_step(|when, steps| {
        let home = Home::new();
        let at = home.says("r", &["rev-parse", "HEAD"]);
        let of = home.at("r");
        let env = home.git().env().clone();
        when.happens(steps, move || {
            assert!(Command::new("git").env_clear().envs(&*env).current_dir(of.path()).args(["commit", "-q", "--allow-empty", "-m", "two"]).status().unwrap().success());
        });
        let made = clones(&home, steps, &CloneAs { at: Some(at.clone()), borrows: true, ..CloneAs::default() }).unwrap();
        assert!(made.is_done(), "{when:?} {made:?}");
        assert_eq!((home.says("copy", &["rev-parse", "HEAD"]), home.says("copy", &["branch", "--show-current"])), (at, String::new()));
    });
    at_each_step(|when, steps| {
        let home = Home::new();
        when.stops(steps);
        let made = clones(&home, steps, &CloneAs { at: Some(home.says("r", &["rev-parse", "HEAD"])), ..CloneAs::default() });
        let is_there = home.at("copy").path().exists();
        match made {
            Err(why) => assert_eq!((why.code(), is_there), (ErrorCode::Cancelled, false), "{when:?}"),
            Ok(made) => assert_eq!((made.ran.end, made.is_done()), if steps.all_happened() { (End::Stopped, false) } else { (End::Code(0), true) }),
        }
    });
}

/// A long way up is not looked at to its end once nobody wants to know.
#[test]
fn a_search_for_a_repository_can_be_stopped() {
    let home = Home::new();
    let deep = (0..5).fold(home.at("r"), |at, _| at.inside("a").unwrap());
    fs::create_dir_all(deep.path()).unwrap();
    let steps = Steps::default();
    let git = a_real_worker(&home.path(), &steps).git(&home.git(), MAKING);
    for step in 0..=6 {
        steps.is_cancelled(false);
        steps.stops(step);
        assert_eq!(git.find(&deep).map(drop).unwrap_err().code(), ErrorCode::Cancelled, "{step}");
    }
    steps.is_cancelled(false);
    assert!(git.find(&deep).unwrap().is_some());
}

#[test]
fn a_cancellation_on_the_disk_also_stops_the_made_up_git() {
    let disk = Disk::default();
    let answers = Answers::default();
    let mut outside = a_worker_with(disk.files(), &answers);
    let users = users_git("/home/ada".as_ref(), "/bin", &[]);
    let git = outside.git(&users, MAKING);
    let of = repository("/w/r");

    answers.to("/w/r: branch task", done);
    disk.steps().stops(0);
    let result = git.change(&of, &Ask::new(Change::Branch, ["task"]));

    assert_eq!(result.unwrap_err().code(), ErrorCode::Cancelled);
    assert!(outside.cancelled());
    assert!(disk.steps().all_happened());
    assert!(answers.asked().is_empty());
    assert!(!answers.all_given());
}

#[test]
fn the_made_up_git_distinguishes_one_name_from_two() {
    let answers = Answers::default();
    let of = repository("/w/r");
    let users = users_git("/home/ada".as_ref(), "/bin", &[]);
    let git = a_worker_with(Disk::default().files(), &answers).git(&users, MAKING);
    let one = Ask::new(Look::LsFiles, ["-z", "--", "a b"]);
    let two = Ask::new(Look::LsFiles, ["-z", "--", "a", "b"]);

    answers.to(&format!("/w/r: {}", one.typed()), || answer("a b\0"));
    answers.to(&format!("/w/r: {}", two.typed()), || answer("a\0b\0"));

    assert_eq!(git.ask(&of, &two, 100).unwrap().out, b"a\0b\0");
    assert_eq!(git.ask(&of, &one, 100).unwrap().out, b"a b\0");
    assert!(answers.all_given());
}

#[test]
fn taking_back_a_folder_does_not_take_another_checkout() {
    let home = Home::new();
    let made = home.makes("task", "main", &Steps::default()).unwrap();
    assert_ne!(made.ended, Ok(End::Code(0)));
    assert!(made.mine.branch.is_none());

    home.says("r", &["worktree", "add", "-q", "--detach", "../task", "HEAD"]);
    assert!(home.at("task/.git").path().is_file());
    home.says("task", &["commit", "-q", "--allow-empty", "-m", "theirs"]);
    let theirs = home.says("task", &["rev-parse", "HEAD"]);
    assert_ne!(theirs, home.says("r", &["rev-parse", "HEAD"]));

    let stays = home.takes_back(made, &Steps::default());

    assert!(home.at("task/.git").path().is_file(), "{stays:?}");
    assert_eq!(home.says("task", &["rev-parse", "HEAD"]), theirs);
    assert!(home.says("r", &["worktree", "list", "--porcelain"]).contains(&theirs));
}

#[test]
fn taking_back_a_branch_keeps_one_that_somebody_moved() {
    let home = Home::new();
    home.says("r", &["commit", "-q", "--allow-empty", "-m", "two"]);
    let earlier = home.says("r", &["rev-parse", "HEAD^"]);
    assert!(!earlier.is_empty());

    let steps = Steps::default();
    When(4, 0).stops(&steps);
    let made = home.makes("task", "task", &steps).unwrap();
    assert!(steps.all_happened());
    assert_eq!(made.mine.branch.as_ref().map(|it| &*it.name), Some("task"));
    assert_eq!(made.ended.unwrap_err().code(), ErrorCode::Cancelled);

    home.says("r", &["branch", "-f", "task", "HEAD^"]);
    assert_eq!(home.says("r", &["rev-parse", "refs/heads/task"]), earlier);

    let stays = home.takes_back(Made { mine: made.mine, ended: Ok(End::Stopped) }, &Steps::default());

    assert!(stays.branch);
    assert_eq!(home.says("r", &["rev-parse", "refs/heads/task"]), earlier);
}

#[test]
fn checking_out_a_clone_never_changes_a_replacement() {
    let exchanged = std::rc::Rc::new(std::cell::Cell::new(false));
    at_each_step(|when, steps| {
        let home = Home::new();
        home.says(".", &["clone", "-q", "r", "other"]);
        assert_eq!(home.says("other", &["branch", "--show-current"]), "main");
        let at = home.says("r", &["rev-parse", "HEAD"]);
        let of = a_real_worker(&home.path(), &Steps::default()).git(&home.git(), MAKING).find(&home.at("r")).unwrap().unwrap().repository;

        let (copy, kept, other) = (home.at("copy"), home.at("kept"), home.at("other"));
        let happened = exchanged.clone();
        when.happens(steps, move || {
            if copy.path().join(".git").is_dir() {
                fs::rename(copy.path(), kept.path()).unwrap();
                fs::rename(other.path(), copy.path()).unwrap();
                happened.set(true);
            }
        });

        let git = a_real_worker(&home.path(), steps).git(&home.git(), MAKING);
        let result = git.clone_to(&of, &home.at("copy"), &CloneAs { at: Some(at), ..CloneAs::default() });
        if home.at("kept").path().exists() {
            assert_eq!(home.says("copy", &["branch", "--show-current"]), "main", "{when:?} {result:?}");
            assert!(!result.is_ok_and(|made| made.is_done()));
        }
    });
    assert!(exchanged.get());
}

/// Why there is no folder is said as it is, and also what is left of it.
#[test]
fn a_folder_that_cant_be_made_says_why() {
    let place = |path: &str| Place::new(path).unwrap();
    let says = |prepare: &dyn Fn(&Disk)| {
        let (disk, answers) = (Disk::default(), Answers::default());
        prepare(&disk);
        answers.to("find /w/r", || Ok(Some(Found { repository: repository("/w/r"), is_redirected: false })));
        let git = users_git("/home/ada".as_ref(), "/bin", &[]);
        let why = MakeCheckout { git, of: place("/w/r"), at: place("/w/task"), branch: "task".into() }.work(&mut a_worker_with(disk.files(), &answers)).unwrap_err();
        assert!(answers.all_given());
        (why.code(), why.message().to_owned())
    };
    let why = |prepare: &dyn Fn(&Disk)| says(prepare).0;
    assert_eq!(why(&|disk| disk.put("/w/task", "theirs")), ErrorCode::AlreadyExists);
    assert_eq!(why(&|disk| disk.mode("/w", 0o555)), ErrorCode::NoAccess);
    assert_eq!(why(&|disk| disk.delete("/w")), ErrorCode::NotFound);
    assert_eq!(why(&|disk| disk.has_room(Some(0))), ErrorCode::DiskFull);
    // somebody moves the folder that it is to go into, in the last moment
    let moved = says(&|disk| {
        let there = disk.clone();
        When(1, 1).happens(disk.steps(), move || there.rename("/w", "/moved"));
    });
    assert_eq!(moved, (ErrorCode::NotFound, "task can't be made: the folder that it was to be in isn't there any more. task is left of it.".into()));
}

#[test]
fn a_checkout_stopped_while_making_its_folder_says_so() {
    for step in 0..=1 {
        let home = Home::new();
        let steps = Steps::default();
        When(1, step).stops(&steps);
        let why = home.makes("task", "task", &steps).unwrap_err();

        assert!(steps.all_happened());
        assert_eq!(why.code(), ErrorCode::Cancelled, "{step}: {why:?}");
        assert!(!home.at("task").path().exists());
        assert_eq!(home.branches(), "main");
    }
}
