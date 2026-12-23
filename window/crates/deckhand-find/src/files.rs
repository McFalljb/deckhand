//! A project's files.

use std::{
    path::Path,
    sync::{
        atomic::{AtomicUsize, Ordering},
        mpsc,
    },
};

use ignore::{WalkBuilder, WalkState};

use crate::{Stop, guard::Guard};

/// More files than this in one folder is no project; the rest are left out.
pub const FILES_MAX: usize = 500_000;

/// How many threads read the disk.
pub(crate) fn threads() -> usize {
    std::thread::available_parallelism().map_or(4, |cores| cores.get().clamp(2, 8))
}

/// The files under `root`, by their paths from it and in their order: those git would show, or with
/// `ignored` all but git's own. Links are not followed. `root` is where the folder really is.
pub fn list(root: &Path, guard: &Guard, ignored: bool, stop: &Stop) -> Vec<String> {
    up_to(FILES_MAX, root, guard, ignored, stop)
}

fn up_to(most: usize, root: &Path, guard: &Guard, ignored: bool, stop: &Stop) -> Vec<String> {
    let mut walk = WalkBuilder::new(root);
    walk.hidden(false).follow_links(false).ignore(!ignored).git_ignore(!ignored).git_global(!ignored).git_exclude(!ignored).parents(!ignored).threads(threads());
    // (a folder that is no repository has nothing that says its packages are not its own)
    walk.filter_entry(move |entry| entry.file_name() != ".git" && (ignored || entry.file_name() != "node_modules" || entry.depth() == 0));
    let (found, files) = mpsc::channel::<Vec<String>>();
    let count = &AtomicUsize::new(0);
    walk.build_parallel().run(|| {
        let mut batch = Batch { files: Vec::new(), found: found.clone() };
        Box::new(move |entry| {
            if stop() {
                return WalkState::Quit;
            }
            if let Ok(entry) = entry
                && entry.file_type().is_some_and(|kind| kind.is_file())
                && let Some(rel) = entry.path().strip_prefix(root).ok().and_then(Path::to_str)
                && !guard.hides(entry.path())
            {
                batch.files.push(rel.into());
                if count.fetch_add(1, Ordering::Relaxed) + 1 >= most {
                    return WalkState::Quit;
                }
            }
            WalkState::Continue
        })
    });
    drop(found);
    let mut files: Vec<String> = files.into_iter().flatten().collect();
    files.sort_unstable();
    files.truncate(most);
    files
}

/// What one thread found, sent when that thread is done.
struct Batch {
    files: Vec<String>,
    found: mpsc::Sender<Vec<String>>,
}

impl Drop for Batch {
    fn drop(&mut self) {
        self.found.send(std::mem::take(&mut self.files)).ok();
    }
}

#[cfg(all(test, unix))] // (elsewhere the guard hides every file)
pub(crate) mod tests {
    use std::{fs, path::PathBuf};

    use super::*;

    /// A folder with these files in it, and nobody's home.
    pub(crate) fn project(files: &[(&str, &str)]) -> (tempfile::TempDir, PathBuf, Guard) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap().join("p");
        for (path, text) in files {
            fs::create_dir_all(root.join(path).parent().unwrap()).unwrap();
            fs::write(root.join(path), text).unwrap();
        }
        let guard = Guard::new(&crate::Places::default());
        (dir, root, guard)
    }

    #[test]
    fn lists_what_git_would_show_and_no_secret() {
        let files = [
            (".git/config", ""),
            (".gitignore", "*.log\n/out\n"),
            (".github/ci.yml", ""),
            ("a.rs", ""),
            ("a.log", ""),
            ("out/b.rs", ""),
            ("src/deep/c.rs", ""),
            ("src/.env", ""),
            ("src/.deckhand-replace-12-3", ""),
            ("node_modules/d.js", ""),
        ];
        let (_dir, root, guard) = project(&files);
        let go = || false;
        assert_eq!(list(&root, &guard, false, &go), [".github/ci.yml", ".gitignore", "a.rs", "src/deep/c.rs"]);
        assert_eq!(list(&root, &guard, true, &go), [".github/ci.yml", ".gitignore", "a.log", "a.rs", "node_modules/d.js", "out/b.rs", "src/deep/c.rs"]);
        assert!(list(&root, &guard, true, &|| true).len() < 7, "it is stopped");
    }

    #[test]
    fn a_folder_with_too_many_files_is_not_gone_through_to_its_end() {
        let names: Vec<String> = (0..1_500).map(|n| format!("{}/{n}", n / 50)).collect();
        let (_dir, root, guard) = project(&names.iter().map(|name| (name.as_str(), "")).collect::<Vec<_>>());
        let seen = std::sync::atomic::AtomicUsize::new(0);
        let look = || seen.fetch_add(1, std::sync::atomic::Ordering::Relaxed) == usize::MAX;
        assert_eq!(up_to(100, &root, &guard, false, &look).len(), 100);
        // (each thread looks at one more before it hears of it)
        let seen = seen.into_inner();
        assert!(seen < 1_000, "{seen} were looked at");
        assert_eq!(up_to(1_500, &root, &guard, false, &|| false).len(), 1_500);
    }
}
