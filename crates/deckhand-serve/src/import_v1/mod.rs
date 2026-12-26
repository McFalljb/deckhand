//! Brings v1's data over, once. The only code that knows a v1 name or format.

pub mod chats;
#[cfg(test)]
mod chats_tests;
pub mod read;
pub mod rights;
#[cfg(test)]
mod rights_tests;

use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use deckhand_os::places::{self, Folders};

/// Where everything of one user is, and what runs. Whoever starts something in here hands it over: nothing below looks for a
/// folder, a socket or a process anywhere else.
#[derive(Clone, Debug)]
pub struct Places {
    home: PathBuf,
    folders: Folders,
    /// By number, each with its birth.
    processes: Vec<(i32, u64)>,
    /// A folder of the caller's own, where the copies of databases are while they are read.
    scratch: PathBuf,
}

impl Places {
    /// **A program that was built for tests ends here if one of these is the real one of whoever runs it.**
    pub fn new(home: &Path, folders: Folders, processes: Vec<(i32, u64)>, scratch: &Path) -> Self {
        let places = Self { home: home.into(), folders, processes, scratch: scratch.into() };
        if let Some(what) = cfg!(debug_assertions).then(|| places.real_one(is_real)).flatten() {
            panic!("a build for tests was handed {what} of the user who runs it: only a release may see that");
        }
        places
    }

    /// Which of these is the real one of the user who runs this.
    fn real_one(&self, is_real: impl Fn(&Path) -> bool) -> Option<&'static str> {
        [("the home folder", &self.home), ("the data folder", &self.folders.data), ("the runtime folder", &self.folders.run), ("the folder for copies", &self.scratch)]
            .into_iter()
            .find_map(|(what, path)| is_real(path).then_some(what))
            // (every system's first process is on each real list)
            .or_else(|| self.processes.iter().any(|(number, _)| *number == 1).then_some("the processes"))
    }
}

/// Whether a path is one of the real user's things, **in a build for tests:** there nothing of theirs is opened or listed, whatever a
/// made-up workspace names and wherever a link leads. If nobody can tell who that is, everything is.
fn is_real(path: &Path) -> bool {
    static KNOWN: LazyLock<Option<(PathBuf, [PathBuf; 2])>> = LazyLock::new(|| {
        let real = |path: &Path| path.canonicalize().unwrap_or_else(|_| path.into());
        Some((real(&places::account()?.home), [real(Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))), real(&std::env::temp_dir())]))
    });
    cfg!(debug_assertions) && KNOWN.as_ref().is_none_or(|(home, made_up)| is_theirs(path, home, made_up))
}

/// Whether it is below their home, but not where tests make theirs up. (As it is written comes first: then it isn't even looked at.)
fn is_theirs(path: &Path, home: &Path, made_up: &[PathBuf]) -> bool {
    let is = |path: &Path| path.starts_with(home) && !made_up.iter().any(|top| path.starts_with(top));
    is(path) || path.canonicalize().is_ok_and(|real| is(&real))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn places(home: &Path, data: &Path, run: &Path, processes: &[(i32, u64)]) -> Places {
        Places { home: home.into(), folders: Folders { data: data.into(), run: run.into() }, processes: processes.into(), scratch: "/nowhere/copies".into() }
    }

    #[test]
    fn the_real_folders_and_processes_are_known_under_any_name() {
        let folder = tempfile::tempdir().unwrap();
        let [own, made_up, link] = ["ada", "ada/tmp/made-up", "link"].map(|name| folder.path().canonicalize().unwrap().join(name));
        for path in [own.join(".local/share/deckhand"), own.join("Library/Application Support/Deckhand"), made_up.join("data/run")] {
            std::fs::create_dir_all(path).unwrap();
        }
        std::os::unix::fs::symlink(&own, &link).unwrap();
        let is_theirs = |path: &Path| is_theirs(path, &own, &[own.join("tmp")]);
        let data = made_up.join("data");
        let real_one = |home: &Path, data: &Path, run: &Path, processes: &[_]| places(home, data, run, processes).real_one(is_theirs);
        assert_eq!(real_one(&made_up, &data, &data.join("run"), &[(4242, 7)]), None);
        assert_eq!(real_one(&own, &data, &data, &[]), Some("the home folder"));
        assert_eq!(real_one(&link, &data, &data, &[]), Some("the home folder"));
        assert_eq!(real_one(&made_up, &places::data_folders(&own)[0], &data, &[]), Some("the data folder"));
        assert_eq!(real_one(&made_up, &places::data_folders(&link)[0], &data, &[]), Some("the data folder"));
        assert_eq!(real_one(&made_up, &data, &own.join(".local/state/deckhand/run"), &[]), Some("the runtime folder"));
        assert_eq!(real_one(&made_up, &data, &data, &[(1, 0)]), Some("the processes"));
        // whatever a made-up workspace names, and wherever a link in a made-up folder leads
        std::os::unix::fs::symlink(own.join(".local"), data.join("recovery")).unwrap();
        for (path, is) in [(own.join("work/jobs"), true), (data.join("recovery/share"), true), (own.join("tmp/../.local"), true), (data.join("run"), false), ("/nowhere".into(), false)] {
            assert_eq!(is_theirs(&path), is, "{}", path.display());
        }
    }

    #[test]
    #[should_panic(expected = "the home folder of the user who runs it")]
    fn a_build_for_tests_refuses_the_real_home() {
        let nowhere = Path::new("/nowhere");
        Places::new(&places::account().unwrap().home, Folders { data: nowhere.into(), run: nowhere.into() }, vec![], nowhere);
    }
}
