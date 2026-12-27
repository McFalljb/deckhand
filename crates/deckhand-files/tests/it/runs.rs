//! Programs that change something: how each came to its end, and that nothing of it stays.

use deckhand_files::{
    acts::Gate,
    program::{End, Ran, Run, RunError, RunLimits, SAID, ask, on_path},
    system,
};
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant},
};

/// Longer than anything here takes.
const LONG: Duration = Duration::from_secs(60);

/// It is stopped once this is there. The program makes it, so nobody has to be fast.
#[derive(Clone)]
struct Until(Option<PathBuf>);
const GO: Until = Until(None);
impl Gate for Until {
    fn through(&self, act: &mut dyn FnMut()) -> bool {
        act();
        true
    }
    fn goes_on(&self) -> bool {
        !self.is_stopped()
    }
    fn is_stopped(&self) -> bool {
        self.0.as_ref().is_some_and(|file| file.exists())
    }
}

struct Place(tempfile::TempDir);
impl Place {
    fn new() -> Self {
        Self(tempfile::tempdir().unwrap())
    }
    fn at(&self, name: &str) -> PathBuf {
        self.0.path().join(name)
    }
    fn shell(&self, script: &str, within: Duration) -> Run {
        let env = [("PATH".to_owned(), std::env::var("PATH").unwrap()), ("MINE".into(), "yes".into())].into();
        Run { program: "/bin/sh".into(), args: vec!["-c".into(), script.into()], folder: self.0.path().into(), env, within }
    }
    fn runs(&self, script: &str) -> (End, String) {
        let Ran { end, said, cut } = system::run(&self.shell(script, LONG), &GO).unwrap();
        assert!(!cut);
        (end, String::from_utf8(said).unwrap())
    }
}
/// (every script ends by itself, too: nothing else ends it if the test's own program is killed)
fn repeat(times: u32, what: &str) -> String {
    format!("i=0; while [ $i -lt {times} ]; do i=$((i+1)); {what}; done")
}

#[test]
fn it_is_told_how_a_program_ended_and_what_it_said() {
    let place = Place::new();
    assert_eq!(place.runs("echo one; echo two >&2; echo three; exit 4"), (End::Code(4), "one\ntwo\nthree\n".into()), "both its outputs are one");
    assert_eq!(place.runs("echo \"$MINE$HOME\"; pwd -P; cat"), (End::Code(0), format!("yes\n{}\n", place.0.path().canonicalize().unwrap().display())));
    assert_eq!(place.runs("kill -9 $$"), (End::Signal(9), String::new()));
    // more than fits: the end of it counts
    for (more, cut) in [(0, false), (1, true), (1_000_000, true)] {
        let script = format!("head -c {} /dev/zero | tr '\\0' x; printf 'the end'", SAID - 7 + more);
        let ran = system::run(&place.shell(&script, LONG), &GO).unwrap();
        assert_eq!((ran.end, ran.said.len(), ran.cut), (End::Code(0), SAID, cut), "{more}");
        assert!(ran.said.ends_with(b"xthe end"));
    }
}

#[test]
fn what_cant_begin_has_done_nothing() {
    let place = Place::new();
    let run = |change: &dyn Fn(&mut Run), gate: &Until| {
        let mut run = place.shell("echo > began", LONG);
        change(&mut run);
        let why = system::run(&run, gate).unwrap_err();
        assert!(!place.at("began").exists());
        why
    };
    let is_missing = |why: RunError| matches!(why, RunError::Io(why) if why.kind() == std::io::ErrorKind::NotFound);
    assert!(is_missing(run(&|run| run.program = place.at("none").display().to_string(), &GO)));
    assert!(is_missing(run(&|run| run.program = "no-such-program".into(), &GO)));
    assert!(is_missing(run(&|run| run.folder = place.at("none"), &GO)));
    fs::write(place.at("text"), "text").unwrap();
    assert!(matches!(run(&|run| run.program = place.at("text").display().to_string(), &GO), RunError::Io(why) if why.kind() == std::io::ErrorKind::PermissionDenied));
    assert!(matches!(run(&|_| {}, &Until(Some(place.at("text")))), RunError::Stopped));
}

#[test]
fn a_name_is_looked_for_only_in_whole_folders() {
    let place = Place::new();
    for (folder, mode) in [("a", 0o644), ("b", 0o755), ("c", 0o755)] {
        fs::create_dir(place.at(folder)).unwrap();
        fs::write(place.at(folder).join("it"), "#!/bin/sh\necho $0").unwrap();
        fs::set_permissions(place.at(folder).join("it"), fs::Permissions::from_mode(mode)).unwrap();
    }
    fs::create_dir_all(place.at("d/it")).unwrap();
    let at = |name: &str| place.at(name).display().to_string();
    let path = |all: &[&str]| all.join(":");
    // (not where it can't be run, or is a folder)
    assert_eq!(on_path("it", &path(&["", ".", "b", &at("none"), &at("d"), &at("a"), &at("c"), &at("b")])), Some(place.at("c/it")));
    // (the way there from where this test runs: it is found by that, if anybody looks)
    let up = std::env::current_dir().unwrap().components().skip(1).map(|_| "..").collect::<Vec<_>>().join("/");
    let relative = format!("{up}{}", place.at("b").canonicalize().unwrap().display());
    assert!(Path::new(&relative).join("it").is_file());
    assert_eq!(on_path("it", &path(&[&relative, &format!("./{relative}"), ""])), None);
    for name in ["", "b/it", "../it"] {
        assert_eq!(on_path(name, &at("b")), None, "{name}");
    }
    let mut run = place.shell("", LONG);
    run.env.insert("PATH".into(), path(&["b", &at("c")]));
    (run.program, run.args) = ("it".into(), vec![]);
    assert_eq!(String::from_utf8(system::run(&run, &GO).unwrap().said).unwrap().trim(), at("c/it"));
}

/// By itself, because it is told to, or because its time is up: also what ignores that, and holds its outputs.
#[test]
fn a_run_ends_with_all_that_it_started() {
    // (at once, since each that ignores it is waited for)
    std::thread::scope(|all| {
        all.spawn(|| ends_with_all(None, false));
        for deaf in ["", "trap '' TERM"] {
            for is_stopped in [true, false] {
                all.spawn(move || ends_with_all(Some(deaf), is_stopped));
            }
        }
    });
}
/// `None`: it comes to its end by itself. Or it is told to, or its time is up.
fn ends_with_all(deaf: Option<&str>, is_stopped: bool) {
    let place = Place::new();
    let alive = place.at("alive");
    // it writes a line for as long as it lives
    let child = format!("(trap '' TERM; {}) &", repeat(1000, &format!("echo >> '{}'; sleep 0.02", alive.display())));
    let wait = repeat(3000, &format!("[ -s '{}' ] && break; sleep 0.01", alive.display()));
    let is_quiet = || {
        let size = || fs::metadata(&alive).unwrap().len();
        let before = size();
        std::thread::sleep(Duration::from_millis(150));
        let is_quiet = before > 0 && size() == before;
        fs::remove_file(&alive).unwrap();
        is_quiet
    };
    let Some(deaf) = deaf else {
        assert_eq!(place.runs(&format!("{child}\n{wait}\necho done; exit 3")), (End::Code(3), "done\n".into()));
        return assert!(is_quiet());
    };
    let script = format!("{deaf}\n{child}\n{}", repeat(3000, "sleep 0.01"));
    if is_stopped {
        assert_eq!(system::run(&place.shell(&script, LONG), &Until(Some(alive.clone()))).unwrap().end, End::Stopped);
        return assert!(is_quiet(), "stopped: {deaf}");
    }
    // (longer, if it hadn't begun by then)
    let mut within = Duration::from_millis(200);
    while !alive.exists() {
        let begun = Instant::now();
        assert_eq!(system::run(&place.shell(&script, within), &GO).unwrap().end, End::TimeUp);
        assert!(begun.elapsed() >= within);
        within *= 2;
    }
    assert!(is_quiet(), "too late: {deaf}");
}

/// It has the time to tidy up, and is heard meanwhile: more than a pipe holds.
#[test]
fn a_program_that_is_asked_to_end_can_say_how_it_stands() {
    let place = Place::new();
    let tidies = format!("trap \"head -c 200000 /dev/zero | tr '\\0' x; echo tidy; exit 5\" TERM; echo > begun; {}", repeat(3000, "sleep 0.01"));
    let ran = system::run(&place.shell(&tidies, LONG), &Until(Some(place.at("begun")))).unwrap();
    assert_eq!((ran.end, ran.cut), (End::Stopped, true));
    assert!(ran.said.ends_with(b"xtidy\n"), "{:?}", String::from_utf8_lossy(&ran.said[ran.said.len() - 20..]));
}

/// The same hands, for what only looks.
#[test]
fn a_large_input_and_a_large_answer_dont_wait_for_each_other() {
    let input = "0123456789abcde\n".repeat(1 << 16);
    let shell = |script: &str, input: &str, output: usize| {
        let mut command = Command::new("/bin/sh");
        command.args(["-c", script]).current_dir(Path::new("/"));
        ask(command, input.as_bytes(), RunLimits { time: LONG, grace: Duration::ZERO, output }, &|| false)
    };
    let answer = shell("cat", &input, input.len()).unwrap();
    assert!(answer.out == input.as_bytes() && answer.code == Some(0));
    // more than anybody wants: it is ended then, and says so. It never comes to its own end
    let (place, to_the_end) = (Place::new(), repeat(1000, "sleep 0.01"));
    for script in ["cat", &format!("cat; {to_the_end}; echo > '{}'", place.at("ended").display())] {
        let answer = shell(script, &input, input.len() - 1).unwrap();
        assert!(answer.out == input.as_bytes()[..input.len() - 1] && answer.code.is_none());
    }
    assert!(!place.at("ended").exists());
    // one that isn't read is no error
    let answer = shell("exec <&-; echo done; echo wrong >&2; exit 3", &input, 100).unwrap();
    assert_eq!((answer.out.as_slice(), answer.code, &*answer.errors), (&b"done\n"[..], Some(3), "wrong\n"));
    assert!(matches!(shell("kill -9 $$", "", 100), Err(RunError::Killed)));
    // one that was only stopped goes on when somebody lets it (macOS tells of it as if it had ended)
    let answer = shell("while sleep 0.05; do kill -CONT $$; done & kill -STOP $$; echo on", "", 100).unwrap();
    assert_eq!((answer.out.as_slice(), answer.code), (&b"on\n"[..], Some(0)));
}
