//! The core that this app brings along, and what the window asks of it: whether it may begin, and that a core is installed,
//! chosen and running. How that is done is the core's own business (`deckhand-core-serve`).

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::time::Duration;

use deckhand_os::places::{Choice, Cores};
use deckhand_protocol::environment::{is_claudes, is_ours};
use serde::Deserialize;
use serde_json::Value;

use crate::gate::{Checked, Found, Look};
use crate::paths::core_serve_bin_find;
use crate::run::{Variables, run};

const LOOK: Duration = Duration::from_secs(30);
/// It waits up to a minute for another install, and then it copies and reads the whole core.
const INSTALL: Duration = Duration::from_secs(120);
/// It comes to its own end after 30 s, however badly it goes, and says why.
const LAUNCH: Duration = Duration::from_secs(40);

pub struct Programs {
    core: PathBuf,
    environment: Variables,
}

/// What it said, as it is, for the user or the log: it did what it was asked for all the same.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Told {
    pub out: String,
    pub notes: String,
}

impl Programs {
    /// Of the app that this program is in. `None`: it brings no core along. `environment`: this process's.
    pub fn of(window: &Path, environment: &Variables) -> Option<Self> {
        let environment = environment.iter().filter(|(name, _)| !is_ours(name) && !is_claudes(name));
        Some(Self { core: core_serve_bin_find(window)?, environment: environment.map(|(name, value)| (name.clone(), value.clone())).collect() })
    }

    /// Puts this app's core among the installed ones and chooses it, unless the user has turned away from it.
    pub fn install(&self, at: &Checked) -> Result<Told, String> {
        self.ask(&["install".as_ref(), "--data".as_ref(), at.data().as_os_str()], INSTALL)
    }

    /// Has the chosen core run.
    pub fn launch(&self, at: &Checked) -> Result<Told, String> {
        self.ask(&["launch".as_ref(), "--run".as_ref(), at.run().as_os_str(), "--data".as_ref(), at.data().as_os_str()], LAUNCH)
    }

    /// Goes back to the core before this one. `shown`: what was chosen when the user was asked. A second time would undo it, so
    /// it is only done if that is still so, and whoever got no good answer looks at what is chosen now.
    pub fn use_previous(&self, at: &Checked, shown: &Choice) -> Result<Told, String> {
        let cores = Cores::of(at.data());
        if cores.choice()?.as_ref() != Some(shown) {
            return Err("Another core has been chosen meanwhile. Look again at which one runs".into());
        }
        self.ask(&["use-previous".as_ref(), "--data".as_ref(), at.data().as_os_str()], INSTALL).or_else(|why| match cores.choice() {
            Ok(Some(now)) if Some(&now.current) == shown.previous.as_ref() => Ok(Told { out: String::new(), notes: why }),
            Ok(_) => Err(why),
            Err(unknown) => Err(format!("{why}\nWhich core is chosen now isn't known: {unknown}")),
        })
    }

    /// An error is what it said is wrong, as it is.
    fn ask(&self, words: &[&OsStr], within: Duration) -> Result<Told, String> {
        let said = run(&self.core, words, &self.environment, true, within)?;
        let [out, notes] = [said.out, said.errors].map(|text| String::from_utf8_lossy(&text).trim().to_owned());
        match said.exit.code {
            Some(0) => Ok(Told { out, notes }),
            _ if notes.is_empty() => Err(format!("{} failed without a word", self.core.display())),
            _ => Err(notes),
        }
    }
}

/// `deckhand-core-serve import-v1 --check`: one JSON value, `{"may_begin":true}`, or `{"may_begin":false,"shows":…}` with what
/// the user is to be shown. **Everything else isn't known,** a core that doesn't have this command among it.
impl Look for Programs {
    fn look(&self, data: &Path, run: &Path) -> Result<Found, String> {
        #[derive(Deserialize)]
        struct Answer {
            may_begin: bool,
            shows: Option<Value>,
        }
        let unknown = |why: String| format!("Deckhand can't tell whether an earlier version's data is here, so it changes nothing. {why}");
        let words = ["import-v1".as_ref(), "--check".as_ref(), "--run".as_ref(), run.as_os_str(), "--data".as_ref(), data.as_os_str()];
        let told = self.ask(&words, LOOK).map_err(unknown)?;
        match serde_json::from_str(&told.out) {
            Ok(Answer { may_begin: true, shows: None }) => Ok(Found::Ours),
            Ok(Answer { may_begin: false, shows: Some(shows) }) => Ok(Found::Earlier(shows)),
            _ => Err(unknown("Its answer makes no sense".into())),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::symlink;

    use super::*;
    use crate::env::Env;
    use crate::gate::{Gate, check};
    use crate::program;

    /// A home of the test's own, with an app whose core is a script that writes down what it is asked.
    struct Desk {
        place: tempfile::TempDir,
        programs: Programs,
        env: Env,
    }

    impl Desk {
        fn new(core: &str) -> Self {
            let place = tempfile::Builder::new().prefix("dh").tempdir_in("/tmp").unwrap();
            let at = |name: &str| place.path().join(name);
            std::fs::create_dir(at("app")).unwrap();
            std::fs::create_dir(at("home")).unwrap();
            let window = at("app/deckhand");
            assert!(Programs::of(&window, &Variables::new()).is_none());
            std::fs::write(at("app/deckhand-core"), "").unwrap();
            let head = format!("#!/bin/sh\ncd '{}'\necho \"$*\" >> asked\nenv > environment\n", place.path().display());
            program::write(&at("app/deckhand-core-serve"), &format!("{head}{core}\n"));
            let environment = [("PATH", "/usr/bin:/bin"), ("KEY", "k"), ("DECKHAND_TOKEN", "t"), ("CLAUDECODE", "1")];
            let environment = environment.into_iter().map(|(name, value)| (name.to_owned(), value.into())).collect();
            let programs = Programs::of(&window, &environment).unwrap();
            let env = Env::fixed(true, &[("HOME", at("home").to_str().unwrap())]);
            Self { place, programs, env }
        }
        fn at(&self, name: &str) -> PathBuf {
            self.place.path().join(name)
        }
        fn gate(&self) -> Gate {
            check(&self.env, &self.programs)
        }
        /// As if the check had said so.
        fn checked(&self) -> Checked {
            struct Yes;
            impl Look for Yes {
                fn look(&self, _: &Path, _: &Path) -> Result<Found, String> {
                    Ok(Found::Ours)
                }
            }
            let Gate::Open(checked) = check(&self.env, &Yes) else { panic!("it is shut") };
            checked
        }
        fn asked(&self) -> Vec<String> {
            let asked = std::fs::read_to_string(self.at("asked")).unwrap_or_default();
            let _ = std::fs::remove_file(self.at("asked"));
            asked.lines().map(str::to_owned).collect()
        }
    }

    #[test]
    fn only_a_clear_yes_opens_the_gate_and_nothing_is_made_by_asking() {
        let answers = [
            (r#"echo '{"may_begin":true}'"#, "open"),
            (r#"echo '{"may_begin":false,"shows":["a session"]}'"#, "asks"),
            // what a core says that doesn't have the command
            ("echo 'usage: deckhand-core-serve install' >&2; exit 2", "shut"),
            (r#"echo '{"may_begin":true}'; exit 1"#, "shut"),
            (r#"echo '{"may_begin":true}'; kill -KILL $$"#, "shut"),
            ("", "shut"),
            ("echo yes", "shut"),
            ("echo '{}'", "shut"),
            (r#"echo '{"may_begin":false}'"#, "shut"),
            (r#"echo '{"may_begin":true,"shows":["a session"]}'"#, "shut"),
            (r#"echo '{"may_begin":true}'; echo '{"may_begin":false,"shows":[]}'"#, "shut"),
        ];
        for (core, wanted) in answers {
            let desk = Desk::new(core);
            let gate = desk.gate();
            let is = match &gate {
                Gate::Open(checked) => {
                    assert_eq!(*checked, desk.checked());
                    "open"
                }
                Gate::Asks(shows) => {
                    assert_eq!(*shows, serde_json::json!(["a session"]));
                    "asks"
                }
                Gate::Shut(_) => "shut",
            };
            assert_eq!(is, wanted, "{core}: {gate:?}");
            assert_eq!(std::fs::read_dir(desk.at("home")).unwrap().count(), 0, "{core}");
            let at = desk.checked();
            assert_eq!(desk.asked(), [format!("import-v1 --check --run {} --data {}", at.run().display(), at.data().display())]);
        }
        let desk = Desk::new("");
        std::fs::remove_file(desk.at("app/deckhand-core-serve")).unwrap();
        assert!(matches!(desk.gate(), Gate::Shut(_)), "it is gone");
        assert!(matches!(check(&Env::fixed(true, &[]), &desk.programs), Gate::Shut(_)), "there is no home");
    }

    #[test]
    fn it_is_asked_by_name_and_what_it_says_is_kept() {
        let desk = Desk::new("echo out; echo a note >&2; echo and another >&2");
        let at = desk.checked();
        let (run, data) = (at.run().display(), at.data().display());
        let told = Told { out: "out".into(), notes: "a note\nand another".into() };
        assert_eq!([desk.programs.install(&at), desk.programs.launch(&at)], [Ok(told), Ok(Told { out: "out".into(), notes: "a note\nand another".into() })]);
        assert_eq!(desk.asked(), [format!("install --data {data}"), format!("launch --run {run} --data {data}")]);
        let environment = std::fs::read_to_string(desk.at("environment")).unwrap();
        assert!(environment.contains("KEY=k") && !environment.contains("DECKHAND_TOKEN") && !environment.contains("CLAUDECODE"), "{environment}");
        assert_eq!(Desk::new("echo first >&2; echo why >&2; exit 1").programs.install(&at), Err("first\nwhy".into()));
        assert!(Desk::new("exit 1").programs.launch(&at).unwrap_err().ends_with("failed without a word"));
    }

    #[test]
    fn going_back_is_done_once_and_what_became_of_it_is_looked_up() {
        const NEW: &str = "2.0.0-bbbbbbbbbbbb";
        const OLD: &str = "1.0.0-aaaaaaaaaaaa";
        // (as `deckhand-core-serve` does it: another folder of links, then the one link to it)
        let choose = "ln -sfn choice-2222222222222222 cores/chosen";
        for (core, is_done) in [
            (choose.to_owned(), true),
            (format!("{choose}; echo it was cut off >&2; kill -KILL $$"), true),
            ("echo no room >&2; exit 1".to_owned(), false),
            ("rm cores/chosen; mkdir cores/chosen; echo odd >&2; exit 1".to_owned(), false),
        ] {
            let desk = Desk::new(&core);
            let at = desk.checked();
            let cores = Cores::of(at.data());
            cores.make().unwrap();
            for (choice, current, previous) in [("choice-1111111111111111", NEW, OLD), ("choice-2222222222222222", OLD, NEW)] {
                std::fs::create_dir(cores.folder().join(choice)).unwrap();
                symlink(format!("../{current}"), cores.folder().join(choice).join("current")).unwrap();
                symlink(format!("../{previous}"), cores.folder().join(choice).join("previous")).unwrap();
            }
            symlink("choice-1111111111111111", cores.folder().join("chosen")).unwrap();
            symlink(cores.folder(), desk.at("cores")).unwrap();
            let shown = cores.choice().unwrap().unwrap();
            let went = desk.programs.use_previous(&at, &shown);
            assert_eq!((went.is_ok(), desk.asked().len()), (is_done, 1), "{core}: {went:?}");
            if is_done {
                assert_eq!(cores.choice().unwrap().unwrap().current, OLD);
                assert!(desk.programs.use_previous(&at, &shown).is_err(), "a second time would undo it");
                assert_eq!(desk.asked(), [""; 0]);
            }
        }
    }
}
