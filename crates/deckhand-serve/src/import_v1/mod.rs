//! Brings v1's data over, once. The only code that knows a v1 name or format.

pub mod back;
#[cfg(test)]
mod back_tests;
mod backup;
pub mod chats;
#[cfg(test)]
mod chats_tests;
pub mod into;
pub mod locks;
pub mod look;
pub mod publish;
pub mod read;
pub mod stop;
pub mod switch;
pub use switch::{VerifiedStage, may_start_core, may_start_core_with_holder};
pub mod rights;
#[cfg(test)]
mod rights_tests;

use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use deckhand_os::places::Folders;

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
        if let Some(what) = cfg!(any(test, debug_assertions)).then(|| places.real_one(is_real)).flatten() {
            panic!("a build for tests was handed {what} of the user who runs it: only a release may see that");
        }
        if let Ok(scratch) = scratch.canonicalize() {
            for source in [&places.folders.data, &places.folders.run] {
                assert!(!source.canonicalize().is_ok_and(|root| scratch.starts_with(&root) || root.starts_with(scratch.join("v1-database"))), "database scratch must be separate from v1");
            }
        }
        places
    }

    fn drive(&self) -> deckhand_files::system::System {
        use deckhand_files::system::{System, Trash};
        let paths = deckhand_files::credentials::Places { home: Some(self.home.clone()), data: self.folders.data.clone(), run: Some(self.folders.run.clone()), ..Default::default() };
        System::new(&paths, Trash::Folder(self.scratch.clone()))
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

fn safe(path: &Path) {
    assert!(!is_real(path), "a test was handed a path outside its temporary folders");
}

/// Tests only use temporary folders. Reject everything else *before* even looking up the user's home.
/// Walk links one at a time: canonicalizing the whole path would visit their targets, and a missing
/// final component could hide that a parent leads outside the test.
fn is_real(path: &Path) -> bool {
    if !cfg!(any(test, debug_assertions)) {
        return false;
    }
    static TEMP: LazyLock<[PathBuf; 3]> = LazyLock::new(|| {
        let temp = std::env::temp_dir();
        [temp.canonicalize().expect("temporary folder"), temp, Path::new("/tmp").canonicalize().expect("short socket folder")]
    });
    outside(path, &TEMP[..], 0)
}

fn outside(path: &Path, roots: &[PathBuf], depth: u8) -> bool {
    let Some(root) = roots.iter().find(|root| path.starts_with(root)) else { return true };
    if depth > 40 || path == root || root.parent().is_none() {
        return true;
    }
    let mut at = root.clone();
    let mut rest = path.strip_prefix(root).unwrap().components();
    while let Some(part) = rest.next() {
        if part == std::path::Component::ParentDir {
            if at == *root {
                return true;
            }
            at.pop();
        } else {
            at.push(part);
            if let Ok(to) = at.read_link() {
                return outside(&at.parent().unwrap().join(to).join(rest.as_path()), roots, depth + 1);
            }
        }
    }
    at == *root
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_build_for_tests_refuses_the_real_home() {
        // A stand-in outside the allowlist. Never ask the system for the actual account.
        let home = Path::new("/home/not-a-fixture");
        let temp = tempfile::tempdir().unwrap();
        let ok = temp.path();
        let make = |[home, data, run, scratch]: [&Path; 4], processes| Places::new(home, Folders { data: data.into(), run: run.into() }, processes, scratch);
        let scratch = ok.join("scratch");
        make([ok, ok, ok, &scratch], vec![(4242, 7)]);
        let link = ok.join("link");
        std::os::unix::fs::symlink(home, &link).unwrap();
        for path in [
            home.to_owned(),
            home.join("Library/Application Support/Deckhand"),
            home.join(".local/share/deckhand"),
            home.join(".local/state/deckhand/run"),
            link.join("missing"),
            ok.join("../../outside"),
        ] {
            for index in 0..4 {
                let mut names = [ok, ok, ok, &scratch];
                names[index] = &path;
                assert!(std::panic::catch_unwind(|| make(names, vec![])).is_err(), "{index}: {}", path.display());
            }
        }
        assert!(std::panic::catch_unwind(|| make([ok, ok, ok, &scratch], vec![(1, 0)])).is_err());
    }
}

#[cfg(test)]
mod cut_tests;
