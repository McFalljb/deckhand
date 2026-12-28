//! What `deckhand-core` is asked for. Everything is said by name, once, and nothing is guessed.

use deckhand_holder_wire::ChildKey;

/// Of these only the first is for a launcher and the last for an updater; the holder asks itself for the others, and an
/// older holder asks a newer one to resume (`deckhand_holder_wire::handoff::Taker`).
pub(crate) const USAGE: &str = "usage: deckhand-core hold --run DIR --data DIR
       deckhand-core hold --run DIR --data DIR --resume SOCKET --keeper PID
       deckhand-core hold --run DIR --data DIR --dry-run-resume SOCKET
       deckhand-core check core FILE | window TOKEN
       deckhand-core relaunch --pid PID --app BUNDLE --exe FILE --run DIR (macOS)";

/// The holder started itself again, so that nobody else is responsible for it.
pub(crate) const AGAIN: &str = "--again";

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Wish<'a> {
    Hold {
        run_dir: &'a str,
        data_dir: &'a str,
        how: How,
    },
    WriteLog {
        key: ChildKey,
        run_dir: &'a str,
        data_dir: &'a str,
        log: &'a str,
    },
    Check(&'a [String]),
    #[cfg(target_os = "macos")]
    Relaunch(Relaunch<'a>),
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum How {
    Begin { again: bool },
    Resume { socket: i32, keeper: i32 },
    Try { socket: i32 },
}

#[cfg(target_os = "macos")]
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Relaunch<'a> {
    /// The app that is updating.
    pub pid: i32,
    pub app: &'a str,
    /// Its new executable.
    pub exe: &'a str,
    pub run_dir: &'a str,
}

pub(crate) fn read(args: &[String]) -> Option<Wish<'_>> {
    let (what, rest) = args.split_first()?;
    match what.as_str() {
        "hold" => {
            let (again, rest) = if rest.last().is_some_and(|a| a == AGAIN) { (true, &rest[..rest.len() - 1]) } else { (false, rest) };
            let mut said = Said::new(rest, &["--run", "--data", "--resume", "--keeper", "--dry-run-resume"])?;
            let (run_dir, data_dir) = (said.path("--run")?, said.path("--data")?);
            let how = match (said.number("--resume")?, said.number("--keeper")?, said.number("--dry-run-resume")?) {
                (None, None, None) => How::Begin { again },
                (Some(socket), Some(keeper), None) if !again => How::Resume { socket, keeper },
                (None, None, Some(socket)) if !again => How::Try { socket },
                _ => return None,
            };
            Some(Wish::Hold { run_dir, data_dir, how })
        }
        "write-log" => {
            let mut said = Said::new(rest, &["--run", "--data", "--log", "--key"])?;
            let key = ChildKey::new(said.value("--key")?.parse().ok()?)?;
            Some(Wish::WriteLog { key, run_dir: said.path("--run")?, data_dir: said.path("--data")?, log: said.path("--log")? })
        }
        "check" => Some(Wish::Check(rest)),
        #[cfg(target_os = "macos")]
        "relaunch" => {
            let mut said = Said::new(rest, &["--pid", "--app", "--exe", "--run"])?;
            let pid = said.number("--pid")?.filter(|pid| *pid > 1)?;
            Some(Wish::Relaunch(Relaunch { pid, app: said.path("--app")?, exe: said.path("--exe")?, run_dir: said.path("--run")? }))
        }
        _ => None,
    }
}

/// `--name value` pairs.
struct Said<'a>(Vec<(&'a str, &'a str)>);

impl<'a> Said<'a> {
    /// `None`: one that isn't known, one without a value, or one that is there twice.
    fn new(args: &'a [String], known: &[&str]) -> Option<Self> {
        let (pairs, rest) = args.as_chunks::<2>();
        let said: Vec<_> = pairs.iter().map(|[name, value]| (name.as_str(), value.as_str())).collect();
        let once = said.iter().enumerate().all(|(i, (name, _))| known.contains(name) && said[..i].iter().all(|(n, _)| n != name));
        (rest.is_empty() && once).then_some(Self(said))
    }
    fn value(&mut self, name: &str) -> Option<&'a str> {
        self.0.iter().find(|(n, _)| *n == name).map(|(_, value)| *value)
    }
    fn path(&mut self, name: &str) -> Option<&'a str> {
        self.value(name).filter(|path| path.starts_with('/')).map(|path| if path.len() > 1 { path.trim_end_matches('/') } else { path })
    }
    /// `None`: that is no number. `Some(None)`: it wasn't said.
    #[expect(clippy::option_option, reason = "there or not, and right or not, are two things")]
    fn number(&mut self, name: &str) -> Option<Option<i32>> {
        match self.value(name) {
            None => Some(None),
            Some(value) => value.parse().ok().filter(|n| *n >= 0).map(Some),
        }
    }
}

#[cfg(test)]
mod tests {
    use deckhand_holder_wire::handoff::Taker;

    use super::*;

    fn strings(words: &str) -> Vec<String> {
        words.split_whitespace().map(String::from).collect()
    }

    #[test]
    fn what_is_asked_for() {
        let how = |words: &str| match read(&strings(words)) {
            Some(Wish::Hold { run_dir: "/r", data_dir: "/d", how }) => Some(how),
            _ => None,
        };
        assert_eq!(how("hold --run /r --data /d"), Some(How::Begin { again: false }));
        assert_eq!(how("hold --data /d/ --run /r --again"), Some(How::Begin { again: true }));
        for wrong in [
            "hold",
            "hold --run /r",
            "hold --run r --data /d",
            "hold --run /r --data /d --ready x",
            "hold --run /r --run /r --data /d",
            "hold --run /r --data /d --resume 5",
            "hold --run /r --data /d --resume 5 --keeper x",
            "hold --run /r --data /d --resume -1 --keeper 7",
            "hold --run /r --data /d --dry-run-resume 5 --again",
            "__detach",
            "",
        ] {
            assert_eq!(how(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn writer_takes_only_a_child_key_and_absolute_paths() {
        let words = "write-log --key 42 --run /r --data /d --log /d/a/current.log";
        assert_eq!(read(&strings(words)), Some(Wish::WriteLog { key: ChildKey::new(42).unwrap(), run_dir: "/r", data_dir: "/d", log: "/d/a/current.log" }));
        for bad in [words.replace("42", "0"), words.replace("/r", "relative"), words.replace("--log", "--run"), format!("{words} --unknown 5"), words.replace("--data /d", "")] {
            assert_eq!(read(&strings(&bad)), None);
        }
    }

    /// As every holder that was ever released asks for it.
    #[test]
    fn an_older_holder_is_understood() {
        let hold = |how| Some(Wish::Hold { run_dir: "/r", data_dir: "/d", how });
        assert_eq!(read(&Taker::Real { socket: 5, keeper: 77 }.arguments("/r", "/d")), hold(How::Resume { socket: 5, keeper: 77 }));
        assert_eq!(read(&Taker::Dry { socket: 5 }.arguments("/r", "/d")), hold(How::Try { socket: 5 }));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_relaunch_says_everything() {
        let right = strings("relaunch --pid 77 --app /A.app --exe /A.app/x --run /r");
        assert_eq!(read(&right), Some(Wish::Relaunch(Relaunch { pid: 77, app: "/A.app", exe: "/A.app/x", run_dir: "/r" })));
        for wrong in [
            "relaunch --pid 1 --app /A --exe /x --run /r",
            "relaunch --app /A --exe /x --run /r",
            "relaunch --pid 77 --app A --exe /x --run /r",
            "relaunch --pid 77 --app /A --exe /x --run /r --no-open",
        ] {
            assert_eq!(read(&strings(wrong)), None, "{wrong}");
        }
    }
}
