//! However this program is started: as long as the gate doesn't let it in, nothing of the user's is touched, and nothing but the
//! one question is started. The program itself is run, in a home of the test's own, beside a core that is a script.
#![cfg(all(unix, feature = "test-hooks"))]

#[path = "../crates/tests/program.rs"]
mod program;

use std::collections::BTreeMap;
use std::os::unix::fs::MetadataExt;
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use deckhand_core_client::{env::Env, paths::folders};

struct Desk {
    place: tempfile::TempDir,
    window: PathBuf,
}

impl Desk {
    /// `answer`: what its core does when it is asked whether an earlier version's data is here.
    fn new(answer: &str) -> Self {
        let place = tempfile::Builder::new().prefix("dh").tempdir_in("/tmp").unwrap();
        let at = |name: &str| place.path().join(name);
        for folder in ["app", "home", "project"] {
            std::fs::create_dir(at(folder)).unwrap();
        }
        let window = at("app/deckhand");
        let built = env!("CARGO_BIN_EXE_deckhand");
        std::fs::hard_link(built, &window).or_else(|_| std::fs::copy(built, &window).map(drop)).unwrap();
        std::fs::write(at("app/deckhand-core"), "").unwrap();
        let top = place.path().display();
        let asked = format!("#!/bin/sh\necho \"$1\" >> '{top}/asked'\n[ \"$1\" = import-v1 ] || exit 0\nls -lAnR '{top}/home' > '{top}/during'\n{answer}\n");
        program::write(&at("app/deckhand-core-serve"), &asked);
        program::write(&at("shell"), &format!("#!/bin/sh\necho shell >> '{top}/asked'\nexit 1\n"));
        Self { place, window }
    }
    fn at(&self, name: &str) -> PathBuf {
        self.place.path().join(name)
    }
    /// What an earlier version left, with the socket of one that has ended.
    fn has_data(&self) {
        let at = folders(&Env::fixed(true, &[("HOME", self.at("home").to_str().unwrap())])).unwrap();
        std::fs::create_dir_all(at.data.join("ui/panels")).unwrap();
        std::fs::create_dir_all(&at.run).unwrap();
        std::fs::write(at.data.join("workspace.json"), "{\"made\":\"up\"}").unwrap();
        std::fs::write(at.data.join("ui/panels/own.js"), "mine").unwrap();
        std::fs::write(at.run.join("window.token"), "t").unwrap();
        drop(UnixListener::bind(at.run.join("core.sock")).unwrap());
    }
    /// As if it was opened from the Dock: once it may begin, it asks the login shell.
    fn starts(&self, words: &[&str]) -> Output {
        let mut window = Command::new(&self.window);
        window.args(words).current_dir(self.place.path()).stdin(Stdio::null()).env_clear();
        window.envs([("PATH", "/usr/bin:/bin"), ("DECKHAND_GUI_LAUNCH", "1"), ("DECKHAND_QUIET", "1"), ("DECKHAND_TOKEN", "t")]);
        window.env("HOME", self.at("home")).env("SHELL", self.at("shell")).output().unwrap()
    }
    /// What was started, in its order.
    fn asked(&self) -> Vec<String> {
        std::fs::read_to_string(self.at("asked")).unwrap_or_default().lines().map(str::to_owned).collect()
    }
    fn listed(&self) -> String {
        String::from_utf8(Command::new("/bin/ls").arg("-lAnR").arg(self.at("home")).output().unwrap().stdout).unwrap()
    }
}

/// Everything in there: its kind and rights, when it was changed, and what is in a file.
fn all_of(folder: &Path) -> BTreeMap<PathBuf, (u32, i64, i64, Vec<u8>)> {
    let mut all = BTreeMap::new();
    let mut left = vec![folder.to_owned()];
    while let Some(path) = left.pop() {
        let is = std::fs::symlink_metadata(&path).unwrap();
        if is.is_dir() {
            left.extend(std::fs::read_dir(&path).unwrap().map(|entry| entry.unwrap().path()));
        }
        let text = if is.is_file() { std::fs::read(&path).unwrap() } else { vec![] };
        all.insert(path, (is.mode(), is.mtime(), is.mtime_nsec(), text));
    }
    all
}

#[test]
fn whoever_is_not_let_in_changes_nothing_and_starts_nothing() {
    let answers = [(r#"echo '{"this":["2 sessions that still run"]}'"#, "2 sessions that still run"), ("echo 'usage: deckhand-core-serve install' >&2; exit 2", "usage: deckhand-core-serve install")];
    for (answer, said) in answers {
        for has_data in [true, false] {
            let desk = Desk::new(answer);
            if has_data {
                desk.has_data();
            }
            let project = desk.at("project");
            let project = project.to_str().unwrap();
            let (before, listed, around) = (all_of(&desk.at("home")), desk.listed(), all_of(&desk.at("project")));
            let ways: [&[&str]; 7] = [&[], &[project], &["--claude", project], &["--ctl", r#"{"type":"tab.new"}"#], &["shot", "out.png"], &["shot", "--attach", "out.png"], &["check"]];
            for way in ways {
                let ended = desk.starts(way);
                let why = String::from_utf8_lossy(&ended.stderr).into_owned();
                assert_eq!(ended.status.code(), Some(1), "{way:?}: {why}");
                assert!(why.contains(said) && ended.stdout.is_empty(), "{way:?}: {why}");
                assert_eq!(desk.asked(), ["import-v1"], "{way:?}: it asks once, and starts nothing else");
                assert_eq!(std::fs::read_to_string(desk.at("during")).unwrap(), listed, "{way:?}: while it asks");
                assert_eq!(all_of(&desk.at("home")), before, "{way:?}");
                assert!(all_of(&desk.at("project")) == around && !desk.at("out.png").exists(), "{way:?}");
                std::fs::remove_file(desk.at("asked")).unwrap();
            }
        }
    }
}

#[test]
fn a_new_home_is_let_in_and_a_copy_without_a_core_says_so() {
    let desk = Desk::new(r#"echo '{"nothing":{}}'"#);
    let checks = desk.starts(&["check"]);
    assert!(checks.status.success() && String::from_utf8_lossy(&checks.stdout).starts_with("deckhand check: ok"), "{checks:?}");
    assert_eq!((desk.asked(), all_of(&desk.at("home")).len()), (vec!["import-v1".into()], 1), "it only read");

    // (this core starts nothing, and it is told so)
    let ctl = desk.starts(&["--ctl", r#"{"type":"tab.new"}"#]);
    assert_eq!(ctl.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&ctl.stderr).contains("was started, and doesn't answer"), "{ctl:?}");
    assert_eq!(desk.asked(), ["import-v1", "import-v1", "install", "launch"]);

    std::fs::remove_file(desk.at("app/deckhand-core-serve")).unwrap();
    let alone = desk.starts(&["check"]);
    assert_eq!(alone.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&alone.stderr).contains("has no core with it"), "{alone:?}");
}
