//! How a domain uses git and a program that changes something: the same `Work` with answers that the test writes, and with the real ones
//! in a temporary folder. (What the launcher itself promises is in `deckhand-files`: `tests/git.rs`, `tests/runs.rs`.)

use std::{collections::BTreeMap, fs, path::Path, process::Command, time::Duration};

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
            files::Last,
            git::*,
        },
        on,
        testing::{
            Desk, a_real_worker, a_worker_with,
            answers::{Answers, answer, done, ran, repository},
            disk::{Disk, Steps},
            users_git,
        },
    },
    launch::{self, Env, For, Program, ToRun, UsersGit},
    model::place::Place,
};

/// As a domain does it: a checkout beside the project, on a branch of its own, and none if that breaks off. (docs/plans/rust-core-engine.md
/// has it as the example.)
#[derive(Debug, PartialEq)]
struct MakeCheckout {
    git: UsersGit,
    of: Place,
    at: Place,
    branch: String,
}
const MAKING: Duration = Duration::from_secs(60);
const UNDOING: Duration = Duration::from_secs(20);
#[derive(Debug, Clone, PartialEq)]
enum Made {
    Yes,
    /// Why, and what is there now all the same.
    No(End, Option<Place>),
}
impl Work for MakeCheckout {
    type Made = Made;
    const POOL: Pool = Pool::Git;
    const EFFECT: Effect = Effect::Acts;
    const AT_MOST: Duration = MAKING.saturating_add(UNDOING).saturating_add(AFTER.saturating_mul(2));
    fn work(self, outside: &mut dyn Outside) -> Result<Made, Refusal> {
        let git = outside.git(&self.git, MAKING);
        let found = git.find(&self.of)?.filter(|found| !found.is_redirected);
        let Some(Found { repository, .. }) = found else { return Err(Refusal::new(ErrorCode::NotFound, "That is no repository of its own.")) };
        let at = self.at.path();
        // (an error: nothing was done)
        let did = git.change(&repository, &Ask::new(Change::WorktreeAdd, ["-b".as_ref(), self.branch.as_ref(), "--".as_ref(), at.as_os_str()]))?;
        if did.is_done() {
            return Ok(Made::Yes);
        }
        // a part of it can be there. (After a cancel nothing is begun any more, this neither)
        let undo = outside.git(&self.git, UNDOING);
        let _ = undo.change(&repository, &Ask::new(Change::WorktreeRemove, ["--force".as_ref(), "--".as_ref(), at.as_os_str()]));
        // (whatever came of that: what is there, the disk says, and one that can't be looked at may be)
        let is_there = outside.files().at(&self.at, Last::Itself).map_or(true, |found| found.is.is_some());
        Ok(Made::No(did.ran.end, is_there.then_some(self.at)))
    }
}
/// What became of it goes to the core, which goes on with it.
#[derive(Debug, Clone, PartialEq)]
struct IsMade;
impl Step for IsMade {
    type Came = Made;
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Made, Refusal>) -> Outcome<Done> {
        cx.model.probe.set("made", &came.map_or_else(|why| format!("{:?}", why.code()), |made| format!("{made:?}")));
        Ok(Done {}.into())
    }
}
impl Unasked for IsMade {
    fn still(&self, _: &Cx<'_>) -> bool {
        true
    }
}

const ADD: &str = "/w/r: worktree add -b task -- /w/task";
const REMOVE: &str = "/w/r: worktree remove --force -- /w/task";
/// A core in which this has begun. It knows the repository.
fn making(prepare: impl FnOnce(&Answers)) -> Desk {
    let mut desk = Desk::new();
    let answers = desk.there.0.borrow().answers.clone();
    answers.to("find /w/r", || Ok(Some(Found { repository: repository("/w/r"), is_redirected: false })));
    prepare(&answers);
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

#[test]
fn a_domains_git_is_what_its_test_says() {
    // all is well
    let mut desk = making(|git| git.to(ADD, done));
    desk.works("MakeCheckout");
    assert_eq!((row(&desk, "made").as_deref(), asked(&desk)), (Some("Yes"), ["find /w/r", ADD].map(String::from).to_vec()));
    // it breaks off, and is undone, or not
    for (is_undone, wanted) in [(true, "No(TimeUp, None)"), (false, "No(TimeUp, Some(Place(…/task)))")] {
        let mut desk = making(|_| {});
        let world = desk.there.0.borrow();
        let (disk, also) = (world.files.clone(), world.files.clone());
        world.answers.to(ADD, move || {
            disk.folder("/w/task");
            Ok(Did { ran: ran(End::TimeUp, "Preparing"), left: None })
        });
        world.answers.to(REMOVE, move || {
            is_undone.then(|| also.delete("/w/task"));
            Ok(Did { ran: ran(End::Code(if is_undone { 0 } else { 128 }), ""), left: None })
        });
        drop(world);
        desk.works("MakeCheckout");
        assert_eq!((row(&desk, "made").as_deref(), asked(&desk).len()), (Some(wanted), 3));
        assert!(desk.there.0.borrow().answers.all_given());
    }
    // it is cancelled before it begins, or before the undoing
    let mut desk = making(|_| {});
    let steps = desk.there.0.borrow().files.steps().clone();
    steps.stops(0);
    desk.works("MakeCheckout");
    assert_eq!((row(&desk, "made").as_deref(), asked(&desk).len()), (Some("Cancelled"), 1));
    let mut desk = making(|git| git.to(ADD, || Ok(Did { ran: ran(End::Signal(15), ""), left: None })));
    let steps = desk.there.0.borrow().files.steps().clone();
    let later = steps.clone();
    steps.meanwhile(0, move || later.stops(0));
    desk.works("MakeCheckout");
    assert_eq!((row(&desk, "made").as_deref(), asked(&desk).len()), (Some("No(Signal(15), None)"), 2));
    // the core is killed right before it: nobody hears of it
    let mut desk = making(|_| {});
    desk.there.0.borrow().files.steps().dies(0);
    desk.works("MakeCheckout");
    assert_eq!((row(&desk, "made"), asked(&desk).len()), (None, 1));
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
    assert_eq!((list(4), list(3)), (answer("a\0b\0").unwrap(), Answer { cut: true, ..answer("a\0b").unwrap() }));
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
    fn makes(&self, at: &str, steps: &Steps) -> Result<Made, Refusal> {
        MakeCheckout { git: self.git(), of: self.at("r"), at: self.at(at), branch: "task".into() }.work(&mut a_real_worker(&self.path(), steps))
    }
}

#[test]
fn a_domains_work_runs_on_the_real_git() {
    let home = Home::new();
    let head = |path: &Path| fs::read_to_string(path.join("HEAD")).unwrap();
    // stopped right before it: nothing was done
    let steps = Steps::default();
    steps.stops(0);
    assert_eq!(home.makes("task", &steps).unwrap_err().code(), ErrorCode::Cancelled);
    assert!(!home.at("task").path().exists());
    assert_eq!(home.makes("task", &Steps::default()), Ok(Made::Yes));
    assert_eq!(head(&home.path().join("r/.git/worktrees/task")), "ref: refs/heads/task\n");
    // the branch is taken: git says no, and there is nothing to undo
    assert_eq!(home.makes("again", &Steps::default()), Ok(Made::No(End::Code(255), None)));
    // no words of ours have a folder in them
    fs::rename(home.path().join("r"), home.path().join("moved")).unwrap();
    let why = home.makes("other", &Steps::default()).unwrap_err();
    assert_eq!((why.code(), why.message()), (ErrorCode::NotFound, "Git can't do that: r isn't there any more."));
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
    // what can't be one is refused before there is a job
    for (program, args) in [("", &[][..]), ("./sh", &[]), ("sh", &["a\0b"])] {
        assert_eq!(run(&mut desk, to_run(Program::Named(program.into()), args, home.at("r"))).unwrap_err().code(), ErrorCode::BadArguments);
    }
    let named = ToRun { env: Env { is_for: For::User, sets: BTreeMap::from([("A=B".into(), Some(String::new()))]) }, ..to_run(Program::Named("sh".into()), &[], home.at("r")) };
    assert_eq!(run(&mut desk, named).unwrap_err().code(), ErrorCode::BadArguments);

    // and with the test's own answer
    let answers = Answers::default();
    let question = format!("{}: sh {}", home.path().join("r").display(), script.join(" "));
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
