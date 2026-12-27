//! The core that this app brings along, and what the window asks of it: whether it may begin, and that a core is installed,
//! chosen and running. How that is done is the core's own business (`deckhand-core-serve`).

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::time::Duration;

use deckhand_os::places::{self, CORE_SOCKET, Choice, Cores, Folders};
use deckhand_os::sock;
use deckhand_protocol::earlier::{Earlier, read_earlier};

use crate::env::env_users;
use crate::gate::{Checked, Look};
use crate::paths::core_serve_bin_find;
use crate::run::{Said, Variables, run};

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
        let environment = environment.iter().filter(|(name, _)| env_users(name)).map(|(name, value)| (name.clone(), value.clone()));
        Some(Self { core: core_serve_bin_find(window)?, environment: environment.collect() })
    }

    /// Puts this app's core among the installed ones and chooses it, unless the user has turned away from it.
    pub fn install(&self, at: &Checked) -> Result<Told, String> {
        self.tell(&["install".as_ref(), "--data".as_ref(), at.data().as_os_str()], INSTALL)
    }

    /// Has the chosen core run.
    pub fn launch(&self, at: &Checked) -> Result<Told, String> {
        self.tell(&["launch".as_ref(), "--run".as_ref(), at.run().as_os_str(), "--data".as_ref(), at.data().as_os_str()], LAUNCH)
    }

    /// What the user can turn away from, for [`Self::use_previous`]: a core that doesn't run, with one before it.
    pub fn way_back(&self, at: &Checked) -> Option<Choice> {
        let choice = Cores::of(at.data()).choice().ok()??;
        let has_one = choice.trial.is_some() || choice.previous.is_some();
        (has_one && sock::connect(&places::run_v2(at.run()).join(CORE_SOCKET)).is_err()).then_some(choice)
    }

    /// Goes back to the core before this one. `shown`: what was chosen when the user was asked. A second time would undo it, so
    /// it is only done if that is still so, and whoever got no good answer looks at what is chosen now.
    pub fn use_previous(&self, at: &Checked, shown: &Choice) -> Result<Told, String> {
        let cores = Cores::of(at.data());
        if cores.choice()?.as_ref() != Some(shown) {
            return Err("Another core has been chosen meanwhile. Look again at which one runs".into());
        }
        self.tell(&["use-previous".as_ref(), "--data".as_ref(), at.data().as_os_str()], INSTALL).or_else(|why| match cores.choice() {
            Ok(Some(now)) if Some(&now.current) == shown.previous.as_ref() => Ok(Told { out: String::new(), notes: why }),
            Ok(_) => Err(why),
            Err(unknown) => Err(format!("{why}\nWhich core is chosen now isn't known: {unknown}")),
        })
    }

    /// An error of one that ran is all that it said, and how it ended.
    fn ask(&self, words: &[&OsStr], within: Duration) -> Result<Said, String> {
        let said = run(&self.core, words, &self.environment, true, within)?;
        if said.exit.code == Some(0) {
            return Ok(said);
        }
        let how = said.exit.code.map_or_else(|| format!("signal {}", said.exit.signal.unwrap_or_default()), |code| format!("exit code {code}"));
        let all = [text(&said.out), text(&said.errors), format!("{} ended with {how}", self.core.display())];
        Err(all.into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join("\n"))
    }
    fn tell(&self, words: &[&OsStr], within: Duration) -> Result<Told, String> {
        self.ask(words, within).map(|said| Told { out: text(&said.out), notes: text(&said.errors) })
    }
}

fn text(said: &[u8]) -> String {
    String::from_utf8_lossy(said).trim().to_owned()
}

/// `deckhand-core-serve import-v1 --check` ([`deckhand_protocol::earlier`]).
impl Look for Programs {
    fn look(&self, at: &Folders) -> Result<Earlier, String> {
        let words = ["import-v1".as_ref(), "--check".as_ref(), "--run".as_ref(), at.run.as_os_str(), "--data".as_ref(), at.data.as_os_str()];
        let answer = self.ask(&words, LOOK).and_then(|said| read_earlier(&said.out).map_err(|why| format!("Its answer makes no sense: {why}")));
        answer.map_err(|why| format!("Deckhand can't tell whether an earlier version's data is here, so it changes nothing. {why}"))
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::symlink;

    use super::*;
    use crate::env::Env;
    use crate::gate::{Gate, check};
    use crate::paths::folders;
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
            let environment = [("PATH", "/usr/bin:/bin"), ("KEY", "k"), ("DECKHAND_TOKEN", "t"), ("DECKHAND_DATA_DIR", "/d"), ("CLAUDECODE", "1")];
            let environment = environment.into_iter().map(|(name, value)| (name.to_owned(), value.into())).collect();
            let programs = Programs::of(&window, &environment).unwrap();
            let env = Env::fixed(true, &[("HOME", at("home").to_str().unwrap())]);
            Self { place, programs, env }
        }
        fn at(&self, name: &str) -> PathBuf {
            self.place.path().join(name)
        }
        fn gate(&self) -> Gate {
            folders(&self.env).map_or_else(Gate::Shut, |at| check(&at, &self.programs))
        }
        /// As if the check had said so.
        fn checked(&self) -> Checked {
            struct Yes;
            impl Look for Yes {
                fn look(&self, _: &Folders) -> Result<Earlier, String> {
                    Ok(read_earlier(br#"{"nothing":{}}"#).unwrap())
                }
            }
            let Gate::Open(checked) = check(&folders(&self.env).unwrap(), &Yes) else { panic!("it is shut") };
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
            (r#"echo '{"nothing":{}}'"#, "open"),
            (r#"echo '{"this":["a session"]}'"#, "asks"),
            // what a core says that doesn't have the command
            ("echo 'usage: deckhand-core-serve install' >&2; exit 2", "shut"),
            (r#"echo '{"nothing":{}}'; exit 1"#, "shut"),
            (r#"echo '{"nothing":{}}'; kill -KILL $$"#, "shut"),
            ("", "shut"),
            (r#"echo '[{"nothing":{}}]'"#, "shut"),
            (r#"echo '{"nothing":{},"this":null}'"#, "shut"),
            (r#"echo '{"nothing":{}}'; echo '{"this":[]}'"#, "shut"),
            (r#"printf '{"nothing":{}}\377'"#, "shut"),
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
                    assert_eq!(shows.iter().map(|line| line.as_str()).collect::<Vec<_>>(), ["a session"]);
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
        assert!(folders(&Env::fixed(true, &[])).is_err(), "there is no home");
    }

    #[test]
    fn where_the_data_is_has_to_be_known_and_is_asked_once() {
        let desk = Desk::new(r#"echo '{"nothing":{}}'"#);
        let [new, old] = deckhand_os::places::data_folders(&desk.at("home"));
        std::fs::create_dir_all(&new).unwrap();
        std::fs::create_dir_all(old.join("run")).unwrap();
        let holder = std::os::unix::net::UnixListener::bind(old.join("run/holder-0a1b2c3d.sock")).unwrap();
        let at = folders(&desk.env).unwrap();
        drop(holder); // (as when the user has said yes, and the old one was ended)
        let Gate::Open(checked) = check(&at, &desk.programs) else { panic!("it is shut") };
        assert_eq!((checked.data(), checked.run()), (old.as_path(), at.run.as_path()));
        assert_eq!(desk.asked().len(), 1);
        std::fs::remove_dir_all(old.join("run")).unwrap();
        symlink("run", old.join("run")).unwrap(); // nobody can look into it
        assert!(matches!(desk.gate(), Gate::Shut(why) if why.contains("nobody can tell")));
        assert_eq!((desk.asked(), new.join("v2").exists()), (vec![], false));
    }

    #[test]
    fn it_is_asked_by_name_and_what_it_says_is_kept() {
        let desk = Desk::new("echo out; echo a note >&2; echo and another >&2");
        let at = desk.checked();
        let (run, data) = (at.run().display(), at.data().display());
        for told in [desk.programs.install(&at), desk.programs.launch(&at)] {
            assert_eq!(told, Ok(Told { out: "out".into(), notes: "a note\nand another".into() }));
        }
        assert_eq!(desk.asked(), [format!("install --data {data}"), format!("launch --run {run} --data {data}")]);
        let environment = std::fs::read_to_string(desk.at("environment")).unwrap();
        assert!(environment.contains("KEY=k") && !environment.contains("DECKHAND_") && !environment.contains("CLAUDECODE"), "{environment}");
        for (core, all) in [("echo did; echo why >&2; exit 1", "did\nwhy\n"), ("exit 3", ""), ("echo did; kill -KILL $$", "did\n")] {
            let desk = Desk::new(core);
            let how = if core.contains("kill") { "signal 9" } else { &core[core.len() - 1..] };
            let why = desk.programs.launch(&desk.checked()).unwrap_err();
            assert!(why.starts_with(&format!("{all}/")) && why.ends_with(how), "{why}");
        }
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
            let shown = desk.programs.way_back(&at).unwrap();
            std::fs::create_dir_all(places::run_v2(at.run())).unwrap();
            let runs = std::os::unix::net::UnixListener::bind(places::run_v2(at.run()).join(CORE_SOCKET)).unwrap();
            assert_eq!(desk.programs.way_back(&at), None, "one that runs has another trouble");
            drop(runs);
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
