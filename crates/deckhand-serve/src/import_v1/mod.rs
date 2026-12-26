//! Brings v1's data over, once. The only code that knows a v1 name or format.

pub mod read;

use std::path::{Path, PathBuf};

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
        if cfg!(debug_assertions)
            && let Some(account) = places::account()
            && let Some(what) = places.real_one(&account.home)
        {
            panic!("a build for tests was handed {what} of the user who runs it: only a release may see that");
        }
        places
    }

    /// Which of these is the real one of the user with this home.
    fn real_one(&self, own: &Path) -> Option<&'static str> {
        // (as it is written comes first: then nothing of theirs is even looked at)
        let is = |path: &Path, wrong: &dyn Fn(&Path) -> bool| wrong(path) || path.canonicalize().is_ok_and(|real| wrong(&real));
        let own_real = own.canonicalize().unwrap_or_else(|_| own.into());
        let is_kept_there = |path: &Path| [own, &own_real].iter().any(|own| path == *own || [".local", "Library"].iter().any(|kept| path.starts_with(own.join(kept))));
        [("the home folder", &self.home), ("the data folder", &self.folders.data), ("the runtime folder", &self.folders.run), ("the folder for copies", &self.scratch)]
            .into_iter()
            .find_map(|(what, path)| is(path, &is_kept_there).then_some(what))
            // (every system's first process is on each real list)
            .or_else(|| self.processes.iter().any(|(number, _)| *number == 1).then_some("the processes"))
    }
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
        let [own, made_up, link] = ["ada", "made-up", "link"].map(|name| folder.path().join(name));
        for path in [own.join(".local/share/deckhand"), own.join("Library/Application Support/Deckhand"), made_up.join("data/run")] {
            std::fs::create_dir_all(path).unwrap();
        }
        std::os::unix::fs::symlink(&own, &link).unwrap();
        let data = made_up.join("data");
        let real_one = |home: &Path, data: &Path, run: &Path, processes: &[_]| places(home, data, run, processes).real_one(&own);
        assert_eq!(real_one(&made_up, &data, &data.join("run"), &[(4242, 7)]), None);
        assert_eq!(real_one(&own, &data, &data, &[]), Some("the home folder"));
        assert_eq!(real_one(&link, &data, &data, &[]), Some("the home folder"));
        assert_eq!(real_one(&made_up, &places::data_folders(&own)[0], &data, &[]), Some("the data folder"));
        assert_eq!(real_one(&made_up, &places::data_folders(&link)[0], &data, &[]), Some("the data folder"));
        assert_eq!(real_one(&made_up, &data, &own.join(".local/state/deckhand/run"), &[]), Some("the runtime folder"));
        assert_eq!(real_one(&made_up, &data, &data, &[(1, 0)]), Some("the processes"));
    }

    #[test]
    #[should_panic(expected = "the home folder of the user who runs it")]
    fn a_build_for_tests_refuses_the_real_home() {
        let nowhere = Path::new("/nowhere");
        Places::new(&places::account().unwrap().home, Folders { data: nowhere.into(), run: nowhere.into() }, vec![], nowhere);
    }
}
