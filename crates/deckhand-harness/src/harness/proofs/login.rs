//! What programs get of the user's environment, judged by what the shell was asked, and by what a program is started with.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use deckhand_protocol::{
    activity::Exit,
    command::desk::SetupRefreshShellEnv,
    environment::{CLAUDES, OURS},
    view::ViewName,
};

use super::{
    super::login::{Answer, number, read, together},
    *,
};
use crate::{
    engine::{
        Setup,
        io::BeganWith,
        testing::{Heard, Someone, finished, setup},
    },
    launch::{Looked, UsersOwn},
};

pub fn all(of: &[(&str, &str)]) -> UsersOwn {
    of.iter().map(|(name, is)| (name.to_string(), is.to_string())).collect()
}
/// As a shell prints it, with what its files print before and after.
pub fn prints(of: &[(&str, &str)]) -> Looked {
    let all: String = of.iter().map(|(name, is)| format!("{name}={is}\0")).collect();
    Looked { exit: Exit::Code(0), out: format!("Welcome!\n{MARK}{all}{MARK}bye\n").into(), err: b"oh no".into() }
}
const MARK: &str = "__deckhand_asks_for_the_environment__";
pub const BARE: &str = "/usr/bin:/bin:/usr/sbin:/sbin";
/// As launchd starts a core of a user whose shell this is.
pub fn began(shell: &str) -> Vec<(&str, &str)> {
    vec![("HOME", "/home/ada"), ("PATH", BARE), ("SHELL", shell), ("KEPT", "before")]
}

/// A core that begins like that. What each program says that only looks, `says` says, and how it was started comes, too.
pub type Asked = Rc<RefCell<Vec<Launch>>>;
pub fn a_core(began: &[(&str, &str)], says: impl Fn(&Launch) -> Result<Looked, Refusal> + 'static) -> (Desk, Asked) {
    let mut desk = Desk::with(Setup { began_with: BeganWith(all(began)), ..setup() });
    let asked = Asked::default();
    let keeps = asked.clone();
    desk.there.0.borrow_mut().looks = Some(Rc::new(move |look| {
        keeps.borrow_mut().push(look.launch().clone());
        says(look.launch())
    }));
    desk.attaches();
    desk.does(|cx| cx.model[Probe].set("keeps", "1"));
    desk.is_needed();
    (desk, asked)
}
/// Whatever is at work ends, and what that leads to, until nothing is left.
pub fn goes_on(desk: &mut Desk) {
    for _ in 0..100 {
        let Some(slot) = desk.there.0.borrow().jobs.keys().next().copied() else { return };
        desk.works_in(slot, false);
    }
    panic!("there is always something at work");
}
fn has<'a>(desk: &'a Desk, name: &str) -> Option<&'a str> {
    launch::users_have(desk.model(), name)
}
pub fn a_user(desk: &mut Desk) -> Someone {
    let mut user = desk.window();
    desk.watch(&mut user, &[ViewName::Start]);
    user
}
fn problem(desk: &Desk, user: &Someone) -> Option<String> {
    let update = serde_json::json!({ "state": "up_to_date", "checks": true, "later": false, "signed": true });
    let mut status = serde_json::from_value(serde_json::json!({ "version": "2.0.0", "holder": "connected", "update": update, "offers": [] })).unwrap();
    in_status(&See { model: desk.model(), who: &user.welcome.caller, client: None }, &mut status);
    status.shell_env_problem.map(|why| why.as_str().into())
}
/// Its answer, if there is one by now.
fn answer(desk: &mut Desk, user: &mut Someone) -> Option<Heard> {
    desk.hears(user).into_iter().map(Heard::of).rfind(|it| *it != Heard::Pending)
}
const SECRET: &str = "a-secret-value";

/// Each line of `RULES`, and what `PATH` becomes.
#[test]
fn the_shells_own_counts_and_what_says_who_somebody_is_never_does() {
    let is = |began: &[(&str, &str)], said: Option<&[(&str, &str)]>, should: &[(&str, &str)]| {
        assert_eq!(together(&all(began), said.map(all)), all(should), "{began:?} and {said:?}");
    };
    // v1's `login_env_shell_wins` and `login_env_compose_rules`
    is(
        &[("SSH_AUTH_SOCK", "/launchd"), ("SAME", "v"), ("ONLY", "i"), ("PWD", "/began"), ("EMPTY", ""), ("PATH", "/a::/usr/bin")],
        Some(&[("SSH_AUTH_SOCK", "/1p"), ("SAME", "v"), ("PWD", "/shell"), ("OLDPWD", "/x"), ("SHLVL", "3"), ("_", "env"), ("NEW", "1"), ("EMPTY", "x"), ("PATH", "/b:/a:/b")]),
        &[("SSH_AUTH_SOCK", "/1p"), ("SAME", "v"), ("ONLY", "i"), ("PWD", "/began"), ("NEW", "1"), ("EMPTY", "x"), ("PATH", "/b:/a:/usr/bin")],
    );
    is(&[("HOME", "/h")], None, &[("HOME", "/h"), ("PATH", "")]);
    // Nobody's identity comes from either, whoever answers.
    let names = OURS.iter().chain(&CLAUDES).map(|name| name.replace('*', "X")).chain(["DECKHAND_ANY_TOKEN".into()]);
    let who: Vec<_> = names.collect();
    let who: Vec<_> = who.iter().map(|name| (&**name, "x")).chain([("PATH", "/a"), ("DECKHAND_SIGN_IDENTITY", "mine")]).collect();
    for said in [None, Some(&who[..])] {
        is(&who, said, &[("PATH", "/a"), ("DECKHAND_SIGN_IDENTITY", "mine")]);
    }
    // From inside Claude Code: its settings are that session's, and only what the shell says of them is the user's.
    let nested = [("CLAUDE_CONFIG_DIR", "/theirs"), ("CLAUDE_EFFORT", "max"), ("ANTHROPIC_MODEL", "m"), ("PATH", "/a")];
    for proof in ["CLAUDE_CODE_CHILD_SESSION", "CLAUDE_CODE_SESSION_ID", "CLAUDE_PID"] {
        let began = [&nested[..], &[(proof, "1")]].concat();
        is(&began, Some(&[("CLAUDE_CONFIG_DIR", "/mine"), ("PATH", "/a")]), &[("CLAUDE_CONFIG_DIR", "/mine"), ("ANTHROPIC_MODEL", "m"), ("PATH", "/a")]);
        is(&began, None, &nested);
    }
    // (an editor's terminal isn't one)
    is(&[&nested[..], &[("CLAUDECODE", "1")]].concat(), Some(&[("PATH", "/a")]), &nested);
}

#[test]
fn only_what_stands_whole_between_the_marks_is_an_environment() {
    let says = |out: &str, exit| match read(&Looked { exit, out: out.into(), err: vec![] }) {
        Answer::Has(all) => all.into_iter().map(|(name, is)| format!("{name}={is}")).collect::<Vec<_>>().join("|"),
        Answer::NoMark => "no mark".into(),
        Answer::BrokenOff => "broken off".into(),
    };
    let ok = Exit::Code(0);
    let whole = format!("noise\n{MARK}PATH=/a:/b\0MULTI=a\nb=c\0EMPTY=\0NONE\0=x\0{MARK}");
    assert_eq!(says(&format!("{whole}noise"), ok), "EMPTY=|MULTI=a\nb=c|PATH=/a:/b");
    // (the last command of a file of theirs can fail, and one that hangs at its end can be killed)
    assert_eq!([says(&whole, Exit::Code(1)), says(&whole, Exit::Signal(9))].map(|said| said.len()), [29; 2]);
    // From wherever it is cut on it is no answer, and least of all an empty one.
    for end in 0..whole.len() {
        let is = says(&whole[..end], ok);
        assert_eq!(is, if end < 6 + MARK.len() { "no mark" } else { "broken off" }, "cut at {end}");
    }
    assert_eq!(says("killed", Exit::Signal(9)), "broken off");
    assert_eq!(says(&format!("{MARK}HOME=/x\0{MARK}"), ok), "broken off", "no environment is without a PATH");
}

/// Nothing starts before that, by nobody's hand. Then a program has all of it, and no log, view or refusal has any.
#[test]
fn a_core_asks_the_users_shell_first_of_all() {
    let (mut desk, asked) = a_core(&began("/bin/zsh"), |launch| {
        if launch.argv[1] == "-i" { Ok(prints(&[("PATH", "/home/ada/bin:/usr/bin"), ("KEY", SECRET), ("KEPT", "after")])) } else { Ok(Looked { exit: Exit::Code(1), out: vec![], err: vec![] }) }
    });
    let mut user = a_user(&mut desk);
    let it = wish(1, Talk::New);
    let early = desk.tries(|cx| looks(cx, &it)).unwrap_err();
    assert_eq!((early.code(), early.message()), (ErrorCode::Busy, "Deckhand doesn't know the environment of your shell yet."));
    assert_eq!((number(desk.model()), problem(&desk, &user)), (0, None));
    goes_on(&mut desk);
    let was = asked.borrow()[0].clone();
    assert_eq!(was.argv[..4], ["/bin/zsh", "-i", "-l", "-c"]);
    assert!(!was.argv[4].contains(MARK), "a shell that prints what it runs would print a mark");
    assert_eq!(
        (&*was.cwd, was.env.iter().cloned().collect::<std::collections::BTreeSet<_>>()),
        ("/home/ada", began("/bin/zsh").iter().map(|(name, is)| format!("{name}={is}")).collect()),
        "it is given just what the core was"
    );
    assert_eq!((has(&desk, "PATH"), has(&desk, "KEPT"), number(desk.model())), (Some("/home/ada/bin:/usr/bin:/bin:/usr/sbin:/sbin"), Some("after"), 1));

    let saw = Saw { looked: desk.tries(|cx| looks(cx, &it)).unwrap(), ..saw(2, &it) };
    let child = starts_as(&mut desk, &it, &saw).unwrap().child;
    begins(&mut desk, child);
    assert!(last(&desk).env.contains(&format!("KEY={SECRET}")));
    desk.hears(&mut user);
    let world = desk.there.0.borrow();
    let told = [&world.trail, &world.notes, &world.happened].map(|lines| lines.join("\n"));
    assert!(!told.iter().any(|told| told.contains(SECRET)) && !String::from_utf8_lossy(&world.said).contains(SECRET));
}

/// v1's `login_env_ask_exec_away_falls_back`, and each other way in which there is no answer.
#[test]
fn a_shell_that_doesnt_answer_is_no_empty_answer() {
    type Says = fn(&Launch) -> Result<Looked, Refusal>;
    let cases: [(Says, usize, Result<(), &str>); 5] = [
        // (it runs another shell in its place, and that one has no command)
        (|launch| Ok(if launch.argv[1] == "-i" { Looked { exit: Exit::Code(0), out: vec![], err: vec![] } } else { prints(&[("PATH", "/profile")]) }), 2, Ok(())),
        (|_| Ok(Looked { exit: Exit::Code(3), out: b"no".into(), err: vec![] }), 2, Err("It ended without saying its environment.")),
        (|_| Ok(Looked { out: format!("{MARK}PATH=/half").into(), ..prints(&[]) }), 1, Err("It broke off before it had said all of its environment.")),
        (|_| Ok(Looked { exit: Exit::Signal(1), out: vec![], err: vec![] }), 1, Err("It broke off before it had said all of its environment.")),
        (|_| Err(Refusal::new(ErrorCode::ProgramFailed, "zsh can't be run: no.")), 1, Err("zsh can't be run: no.")),
    ];
    for (says, times, comes) in cases {
        let (mut desk, asked) = a_core(&began("/bin/zsh"), says);
        ["/opt/homebrew/bin", "/home/ada/.volta/bin", "/usr/bin"].iter().for_each(|folder| desk.there.0.borrow().files.folder(folder));
        let user = a_user(&mut desk);
        goes_on(&mut desk);
        let of_shell = asked.borrow().iter().filter(|launch| !launch.argv.last().unwrap().starts_with("command -v")).count();
        assert_eq!(of_shell, times, "{comes:?}");
        let why = problem(&desk, &user);
        match comes {
            Ok(()) => assert_eq!((why, has(&desk, "PATH")), (None, Some(&*format!("/profile:{BARE}")))),
            Err(words) => {
                let why = why.unwrap();
                assert_eq!(why, format!("Your login shell (zsh) didn't say your environment. {words} Programs get what Deckhand was started with."));
                assert_eq!((has(&desk, "PATH"), has(&desk, "KEPT")), (Some(&*format!("{BARE}:/opt/homebrew/bin:/home/ada/.volta/bin")), Some("before")));
            }
        }
    }
}

/// Whether it could start: it doesn't.
fn could(desk: &mut Desk, it: &Wish, saw: &Saw) -> Option<ErrorCode> {
    let came = desk.tries(|cx| start(cx, it, saw).and_then(|_| Err::<(), _>(Refusal::new(ErrorCode::Cancelled, "It could."))));
    code(&came).filter(|code| *code != ErrorCode::Cancelled)
}

/// The user changes a file of their shell, and what starts from then on has it. What can't be read then takes nothing away.
#[test]
fn a_refresh_changes_all_or_nothing() {
    let says = Rc::new(RefCell::new(Some("/one")));
    let now = says.clone();
    let (mut desk, _) = a_core(&began("/bin/zsh"), move |_| now.borrow().map_or_else(|| Err(Refusal::new(ErrorCode::ProgramFailed, "No.")), |path| Ok(prints(&[("PATH", path)]))));
    let mut user = a_user(&mut desk);
    let path = |of: &str| format!("{of}:{BARE}");

    // While the first time is at work they ask for it. That one may have read the file before they changed it: another comes.
    desk.asks(&mut user, SetupRefreshShellEnv {});
    let first = desk.there.0.borrow().jobs.keys().next().copied().unwrap();
    desk.works_in(first, false);
    assert_eq!((answer(&mut desk, &mut user), has(&desk, "PATH"), number(desk.model())), (None, Some(&*path("/one")), 1));
    *says.borrow_mut() = Some("/two");
    goes_on(&mut desk);
    assert_eq!((answer(&mut desk, &mut user), has(&desk, "PATH"), number(desk.model())), (Some(finished(Heard::Done)), Some(&*path("/two")), 2));

    // What was found by the environment before isn't started with this one.
    let it = wish(1, Talk::New);
    let old = Saw { looked: desk.tries(|cx| looks(cx, &it)).unwrap(), ..saw(2, &it) };
    desk.asks(&mut user, SetupRefreshShellEnv {});
    assert_eq!(could(&mut desk, &it, &old), None, "until it is there, the one before counts");
    goes_on(&mut desk);
    assert_eq!(could(&mut desk, &it, &old), Some(ErrorCode::Stale), "though it says the same");
    assert_eq!(answer(&mut desk, &mut user), Some(finished(Heard::Done)));

    // It fails, or takes too long: whoever asked hears it, and all stays.
    *says.borrow_mut() = None;
    for is_late in [false, true] {
        desk.asks(&mut user, SetupRefreshShellEnv {});
        if is_late {
            desk.later(Duration::from_millis(3999));
            assert_eq!(answer(&mut desk, &mut user), None);
            desk.later(Duration::from_millis(1));
        }
        goes_on(&mut desk);
        assert_eq!(answer(&mut desk, &mut user), Some(finished(Heard::Refused(ErrorCode::ProgramFailed))));
        assert_eq!((problem(&desk, &user), has(&desk, "PATH"), number(desk.model())), (None, Some(&*path("/two")), 3));
    }
}
/// A worker says that when it was told to stop: here because the time was over.
fn stopped() -> Refusal {
    Refusal::new(ErrorCode::Cancelled, "It was stopped.")
}

/// Without an answer the first time a core has what it began with, and says so until the shell answers.
#[test]
fn a_shell_that_is_too_slow_is_said_until_it_answers() {
    let is_stopped = Rc::new(Cell::new(true));
    let now = is_stopped.clone();
    let (mut desk, _) = a_core(&began("/bin/bash"), move |_| if now.get() { Err(stopped()) } else { Ok(prints(&[("PATH", "/mine")])) });
    let mut user = a_user(&mut desk);
    desk.later(Duration::from_secs(4));
    desk.works("Asks(");
    desk.works("AreThere");
    let why = problem(&desk, &user).unwrap();
    assert!(why.contains("(bash)") && why.contains("longer than 4 seconds"), "{why}");
    assert_eq!((has(&desk, "PATH"), number(desk.model())), (Some(BARE), 1));
    is_stopped.set(false);
    goes_on(&mut desk);
    desk.asks(&mut user, SetupRefreshShellEnv {});
    goes_on(&mut desk);
    assert_eq!((problem(&desk, &user), has(&desk, "PATH")), (None, Some(&*format!("/mine:{BARE}"))));
    // The next core knows nothing of that: it asks again.
    desk.restart(Ends::Killed);
    assert_eq!((has(&desk, "PATH"), number(desk.model()), desk.is_at_work("Asks(")), (None, 0, true));
}
/// A shell that leaves the `PATH` as launchd made it hasn't set one.
#[test]
fn a_bare_path_gets_the_usual_folders() {
    let (mut desk, _) = a_core(&began("/bin/sh"), |_| Ok(prints(&[("PATH", BARE), ("VOLTA_HOME", "~/volta")])));
    ["/usr/local/bin", "/home/ada/volta/bin", "/home/ada/.volta/bin"].iter().for_each(|folder| desk.there.0.borrow().files.folder(folder));
    let user = a_user(&mut desk);
    goes_on(&mut desk);
    assert_eq!((problem(&desk, &user), has(&desk, "PATH")), (None, Some(&*format!("{BARE}:/usr/local/bin:/home/ada/volta/bin"))));
}

/// With the shells of this machine, in a home folder of its own: what their files set and print, and what `command -v` ends with.
#[test]
fn the_shells_of_this_machine_say_it() {
    let mut were = 0;
    for shell in ["/bin/zsh", "/bin/bash", "/bin/sh", "/bin/dash"].into_iter().filter(|shell| std::path::Path::new(shell).exists()) {
        let root = tempfile::tempdir().unwrap();
        let root = root.path().canonicalize().unwrap();
        let home = root.join("home/ada");
        let bin = home.join(".nvm/versions/node/v20.1.0/bin");
        std::fs::create_dir_all(&bin).unwrap();
        let files = "echo Welcome\nexport PATH=\"$HOME/own:$PATH\" LINES_OF_IT='a\nb=c' KEPT=after\n";
        [".zshrc", ".bash_profile", ".profile"].iter().for_each(|file| std::fs::write(home.join(file), files).unwrap());
        let at = place(home.to_str().unwrap());
        let began = [("HOME", at.path().to_str().unwrap()), ("PATH", BARE), ("SHELL", shell), ("KEPT", "before")];
        let mut desk = Desk::with(Setup { data: at.inside("data").unwrap(), home: at.clone(), began_with: BeganWith(all(&began)), ..setup() });
        {
            let mut world = desk.there.0.borrow_mut();
            world.machine = Some((root.clone(), Default::default()));
            world.looks = Some(Rc::new(|look| {
                let launch = look.launch();
                let mut command = std::process::Command::new(&launch.argv[0]);
                let env = launch.env.iter().filter_map(|it| it.split_once('='));
                let ended = command.args(&launch.argv[1..]).env_clear().envs(env).current_dir(&launch.cwd).stdin(std::process::Stdio::null()).output().unwrap();
                Ok(Looked { exit: ended.status.code().map_or(Exit::Signal(0), Exit::Code), out: ended.stdout, err: ended.stderr })
            }));
        }
        desk.attaches();
        desk.is_needed();
        goes_on(&mut desk);
        let user = a_user(&mut desk);
        assert_eq!(problem(&desk, &user), None, "{shell}");
        assert!(has(&desk, "PATH").unwrap().starts_with(&format!("{}/own:", home.display())), "{shell}: {:?}", has(&desk, "PATH"));
        assert_eq!((has(&desk, "LINES_OF_IT"), has(&desk, "KEPT")), (Some("a\nb=c"), Some("after")), "{shell}");
        let found = |desk: &Desk| installed(desk.model(), &"scripted".parse().unwrap()).expect("it is certain").program.map(|it| it.at.path().to_path_buf());
        assert_eq!(found(&desk), None, "{shell}");
        // (it would leave something if somebody ran it)
        let program = bin.join("scripted");
        std::fs::write(&program, "#!/bin/sh\n: > \"$HOME/ran\"\n").unwrap();
        std::fs::set_permissions(&program, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        desk.does(looks_anew);
        goes_on(&mut desk);
        assert_eq!((found(&desk), home.join("ran").exists()), (Some(program), false), "{shell}");
        were += 1;
    }
    assert!(were > 0, "this machine has none of them");
}
