//! How a domain uses git and a program that changes something: the same `Work` with answers that the test writes, and with the real ones
//! in a temporary folder. (What the launcher itself promises is in `deckhand-files`: `tests/git.rs`, `tests/runs.rs`.)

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
            files::{Item, Last, Listed, New, NewFolder},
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
/// What this very attempt made, and not what has the same name. Whoever wants to remove the checkout later keeps this in its row.
#[derive(Debug, Clone, PartialEq)]
struct Mine {
    of: Repository,
    folder: Item,
    /// Only once git has said that it made it: it refuses one that is there. (A git that was ended in that very moment says nothing, so
    /// such a branch stays. It has no commit of its own.)
    branch: Option<String>,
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
        let folder = folder.map_err(|not| Refusal::new(ErrorCode::AlreadyExists, format!("The checkout can't have this folder: {:?}.", not.why)))?;
        // From here on something is there, so an error of git's is told with that
        let mut mine = Mine { of, folder, branch: None };
        let ended = self.fill(&*git, &mut mine);
        Ok(Made { mine, ended })
    }
}
impl MakeCheckout {
    fn fill(self, git: &dyn Git, mine: &mut Mine) -> Result<End, Refusal> {
        let branch = git.change(&mine.of, &Ask::new(Change::Branch, ["--", &self.branch]))?;
        if !branch.is_done() {
            return Ok(branch.ran.end);
        }
        let checkout = Ask::new(Change::WorktreeAdd, ["--".as_ref(), self.at.path().as_os_str(), self.branch.as_ref()]);
        mine.branch = Some(self.branch);
        Ok(git.change(&mine.of, &checkout)?.ran.end)
    }
}

/// Takes back what an attempt made, as far as nobody has put anything into it since. A job of its own: the one that made it has no
/// time left, or was cancelled, and then nothing begins in it any more.
#[derive(Debug, PartialEq)]
struct TakeBack {
    git: UsersGit,
    mine: Mine,
}
const UNDOING: Duration = Duration::from_secs(20);
/// What is there all the same, for the user.
#[derive(Debug, Clone, PartialEq)]
struct Stays {
    folder: bool,
    branch: bool,
}
impl Work for TakeBack {
    type Made = Stays;
    const POOL: Pool = Pool::Git;
    const EFFECT: Effect = Effect::Acts;
    const AT_MOST: Duration = UNDOING.saturating_add(AFTER);
    fn work(self, outside: &mut dyn Outside) -> Result<Stays, Refusal> {
        let git = outside.git(&self.git, UNDOING);
        // (whatever comes of it: what is there is looked at)
        let _ = self.take_folder(outside, &*git);
        // Git keeps one that is checked out, or has a commit of its own
        let named = |branch: &String| git.ask(&self.mine.of, &Ask::new(Look::ShowRef, ["--verify", "-q", &format!("refs/heads/{branch}")]), 0);
        let branch = self.mine.branch.as_ref().is_some_and(|branch| {
            let _ = git.change(&self.mine.of, &Ask::new(Change::Branch, ["-d", "--", branch]));
            !named(branch).is_ok_and(|there| there.code == Some(1))
        });
        // (one that can't be looked at may be there)
        Ok(Stays { folder: self.is_there(outside).unwrap_or(true), branch })
    }
}
impl TakeBack {
    /// It and no other one with its name.
    fn is_there(&self, outside: &mut dyn Outside) -> Result<bool, Refusal> {
        let Item { at, is } = &self.mine.folder;
        Ok(outside.files().at(at, Last::Itself)?.is.is_some_and(|now| is.is_still(&now)))
    }
    fn take_folder(&self, outside: &mut dyn Outside, git: &dyn Git) -> Result<(), Refusal> {
        let Mine { of, folder, .. } = &self.mine;
        let checkout = git.find(&folder.at)?.map(|found| found.repository).filter(|it| it.work_tree() == folder.at.path());
        let Some(checkout) = checkout else {
            // git never came so far, or has tidied up. (If anything is in it, it stays)
            let _ = outside.files().remove(&Listed::only(folder.clone()));
            return Ok(());
        };
        // Is there anything that isn't in the commit? Git itself doesn't ask about files that it ignores, such as an `.env`
        let anything = Ask::new(Look::Status, ["--porcelain=v1", "-z", "--untracked-files=all", "--ignored=matching"]);
        let is_untouched = checkout.common_dir() == of.common_dir() && git.ask(&checkout, &anything, 0)?.code == Some(0);
        if is_untouched && self.is_there(outside)? {
            // (without `--force`: so git looks once more)
            git.change(of, &Ask::new(Change::WorktreeRemove, ["--".as_ref(), folder.at.path().as_os_str()]))?;
        }
        Ok(())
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
                let git = launch::git(cx)?;
                cx.begin(on::work(TakeBack { git, mine }), IsTakenBack)?;
            }
            ended
        });
        cx.model.probe.set("made", &ended.map_or_else(|why| format!("{:?}", why.code()), |end| format!("{end:?}")));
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
        cx.model.probe.set("stays", &format!("{came:?}"));
        Ok(Done {}.into())
    }
}
impl Unasked for IsTakenBack {
    fn still(&self, _: &Cx<'_>) -> bool {
        true
    }
}

const NEW_BRANCH: &str = "/w/r: branch -- task";
const ADD: &str = "/w/r: worktree add -- /w/task task";
const ANYTHING: &str = "/w/task: status --porcelain=v1 -z --untracked-files=all --ignored=matching";
const REMOVE: &str = "/w/r: worktree remove -- /w/task";
const OLD_BRANCH: &str = "/w/r: branch -d -- task";
const IS_BRANCH: &str = "/w/r: show-ref --verify -q refs/heads/task";
/// A core in which this has begun. It knows the repository.
fn making(prepare: impl FnOnce(&Answers, &Disk)) -> Desk {
    let mut desk = Desk::new();
    let (answers, disk) = (desk.there.0.borrow().answers.clone(), desk.there.0.borrow().files.clone());
    answers.to("find /w/r", || Ok(Some(Found { repository: repository("/w/r"), is_redirected: false })));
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
/// What git says to the second job of [`MakeCheckout`].
#[derive(Clone, Copy)]
enum Git2 {
    /// The checkout, or none.
    Finds(bool),
    /// [`Answer::code`], and nothing more.
    Says(Option<i32>),
    Ends(i32),
}
/// That job asks these, and none but these.
fn takes_back(desk: &mut Desk, says: &[(&'static str, Git2)], wanted: Stays) {
    let (answers, disk) = (desk.there.0.borrow().answers.clone(), desk.there.0.borrow().files.clone());
    asked(desk);
    for (question, says) in says.iter().copied() {
        let disk = disk.clone();
        match says {
            Git2::Finds(checkout) => answers.to(question, move || Ok(checkout.then(|| Found { repository: linked("/w/task", "/w/r"), is_redirected: false }))),
            Git2::Says(code) => answers.to(question, move || Ok(Answer { code, ..answer("").unwrap() })),
            Git2::Ends(code) => answers.to(question, move || {
                (question == REMOVE).then(|| disk.delete("/w/task"));
                ends(End::Code(code))
            }),
        }
    }
    desk.works("TakeBack");
    assert_eq!(row(desk, "stays"), Some(format!("Ok({wanted:?})")));
    assert_eq!(asked(desk), says.iter().map(|(question, _)| question.to_string()).collect::<Vec<_>>());
}

#[test]
fn a_domains_git_is_what_its_test_says() {
    use Git2::*;
    let nothing = Stays { folder: false, branch: false };
    // all is well
    let mut desk = making(|git, _| [NEW_BRANCH, ADD].into_iter().for_each(|it| git.to(it, done)));
    desk.works("MakeCheckout");
    assert_eq!((row(&desk, "made").as_deref(), asked(&desk)), (Some("Code(0)"), ["find /w/r", NEW_BRANCH, ADD].map(String::from).to_vec()));
    assert!(!desk.is_at_work("TakeBack"));
    // it takes too long, or is cancelled in the middle: another job takes it back, unless somebody was at work there
    for end in [End::TimeUp, End::Stopped] {
        for (does, stays) in [
            (&[("find /w/task", Finds(true)), (ANYTHING, Says(Some(0))), (REMOVE, Ends(0)), (OLD_BRANCH, Ends(0)), (IS_BRANCH, Says(Some(1)))][..], nothing.clone()),
            (&[("find /w/task", Finds(true)), (ANYTHING, Says(None)), (OLD_BRANCH, Ends(1)), (IS_BRANCH, Says(Some(0)))], Stays { folder: true, branch: true }),
            (&[("find /w/task", Finds(false)), (OLD_BRANCH, Ends(0)), (IS_BRANCH, Says(Some(1)))], nothing.clone()),
        ] {
            let mut desk = making(|git, disk| {
                let steps = disk.steps().clone();
                git.to(NEW_BRANCH, done);
                git.to(ADD, move || {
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
    // and once there is a folder
    let mut desk = making(|_, disk| When(2, 0).stops(disk.steps()));
    desk.works("MakeCheckout");
    assert_eq!((row(&desk, "made").as_deref(), asked(&desk).len()), (Some("Cancelled"), 1));
    assert!(desk.there.0.borrow().files.thing("/w/task").is_some());
    takes_back(&mut desk, &[("find /w/task", Finds(false))], nothing.clone());
    assert!(desk.there.0.borrow().files.thing("/w/task").is_none());
    // another folder that has its name by then is somebody else's
    let mut desk = making(|git, _| git.to(NEW_BRANCH, || ends(End::Code(128))));
    desk.works("MakeCheckout");
    {
        let world = desk.there.0.borrow();
        world.files.delete("/w/task");
        world.files.folder("/w/task");
    }
    takes_back(&mut desk, &[("find /w/task", Finds(true)), (ANYTHING, Says(Some(0)))], nothing);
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
    fn takes_back(&self, made: Made) -> Stays {
        TakeBack { git: self.git(), mine: made.mine }.work(&mut a_real_worker(&self.path(), &Steps::default())).unwrap()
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
    assert_eq!(home.takes_back(again), Stays { folder: false, branch: false });
    assert_eq!((fs::read(home.at("task/not-yet-added").path()).unwrap(), home.branches().as_str()), (b"keep this".to_vec(), "main task"));
    // no words of ours have a folder in them
    fs::rename(home.path().join("r"), home.path().join("moved")).unwrap();
    let why = home.makes("other", "other", &Steps::default()).unwrap_err();
    assert_eq!((why.code(), why.message()), (ErrorCode::NotFound, "Git can't do that: r isn't there any more."));
}
/// Wherever it breaks off, all that it made goes, and with it nothing that somebody put there meanwhile.
#[test]
fn a_checkout_that_breaks_off_is_taken_back() {
    let nothing = Stays { folder: false, branch: false };
    at_each_step(|when, steps| {
        let home = Home::new();
        when.stops(steps);
        match home.makes("task", "task", steps) {
            Ok(made) if made.ended != Ok(End::Code(0)) => assert_eq!(home.takes_back(made), nothing, "{when:?}"),
            made => assert_eq!(made.is_ok(), !steps.all_happened(), "{when:?}"),
        }
        assert!(!steps.all_happened() || (!home.at("task").path().exists() && home.branches() == "main"), "{when:?}");
    });
    // all of it is there, and somebody has used it: a file, one that git ignores, or a commit
    type Uses = fn(&Home);
    let uses: [(Uses, Stays); 4] = [
        (|_| {}, nothing.clone()),
        (|home| fs::write(home.at("task/new").path(), "theirs").unwrap(), Stays { folder: true, branch: true }),
        (|home| fs::write(home.at("task/.env").path(), "theirs").unwrap(), Stays { folder: true, branch: true }),
        (|home| drop(home.says("task", &["commit", "-q", "--allow-empty", "-m", "theirs"])), Stays { folder: false, branch: true }),
    ];
    for (uses, stays) in uses {
        let home = Home::new();
        fs::write(home.at("r/.git/info/exclude").path(), ".env\n").unwrap();
        let made = home.makes("task", "task", &Steps::default()).unwrap();
        uses(&home);
        assert_eq!(home.takes_back(made), stays);
        assert_eq!((home.at("task").path().exists(), home.branches() == "main task"), (stays.folder, stays.branch));
    }
    // what somebody has put into the folder before git came
    let home = Home::new();
    let made = home.makes("task", "main", &Steps::default()).unwrap();
    fs::write(home.at("task/a").path(), "theirs").unwrap();
    assert_eq!(home.takes_back(made), Stays { folder: true, branch: false });
    assert!(home.at("task/a").path().exists());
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
        let theirs = home.at("copy");
        when.happens(steps, move || fs::create_dir(theirs.path()).unwrap());
        let made = clones(&home, steps, &CloneAs::default());
        if steps.all_happened() {
            assert_eq!(made.unwrap_err().code(), ErrorCode::AlreadyExists, "{when:?}");
            assert!(fs::read_dir(home.at("copy").path()).unwrap().next().is_none(), "{when:?}");
        } else {
            assert!(made.unwrap().is_done());
        }
    });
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
