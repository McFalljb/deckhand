//! What a file is and how it stands, to tell later whether it is that file still and as it was: a panel
//! that undoes what was done to it asks. (`files_lstamp` and `files_tree_stamp`, src/core/files_ops.odin,
//! are the same of the core's own.)

use std::{
    fs,
    path::{Path, PathBuf},
};

use sha2::{Digest as _, Sha256};

use serde_json::{Value, json};

/// Of a folder no more than this is looked at: one with more is never as it was.
const ENTRIES_MAX: usize = 20_000;

/// `{file, state, empty}` of each path, `null` where there is nothing. `file` is the same as long as it is
/// that file, wherever it is moved, and `null` where the system does not say which file one is; `state` as
/// long as nothing was written in it, of a folder at any depth.
/// What went from a folder and came back leaves it as it was: the folder's own times tell of that, and are
/// not asked. Links are not followed.
pub(crate) fn of(paths: &[String]) -> Value {
    paths.iter().map(|path| stamp(Path::new(path)).unwrap_or(Value::Null)).collect()
}

fn stamp(path: &Path) -> Option<Value> {
    let meta = path.symlink_metadata().ok()?;
    if !meta.is_dir() {
        return Some(json!({ "file": identity(&meta), "state": written(&meta), "empty": meta.len() == 0 }));
    }
    let inside = inside(path);
    let empty = inside.as_ref().is_some_and(Vec::is_empty);
    let state: Option<String> = inside.map(|all| {
        let mut hash = Sha256::new();
        for (path, what) in all {
            // (each with its length: no two trees are one text)
            for part in [path.as_os_str().as_encoded_bytes(), what.as_bytes()] {
                hash.update(part.len().to_le_bytes());
                hash.update(part);
            }
        }
        hash.finalize().iter().map(|byte| format!("{byte:02x}")).collect()
    });
    Some(json!({ "file": identity(&meta), "state": state, "empty": empty }))
}

/// All that is under a folder, by its path in there: a file with which it is and how it stands. None: not
/// all could be looked at.
fn inside(root: &Path) -> Option<Vec<(PathBuf, String)>> {
    let (mut all, mut folders) = (Vec::new(), vec![root.to_path_buf()]);
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(folder).ok()? {
            let entry = entry.ok()?;
            if all.len() == ENTRIES_MAX {
                return None;
            }
            let (path, meta) = (entry.path(), entry.metadata().ok()?); // (of a link: its own)
            let what = if meta.is_dir() { "/".into() } else { format!("{} {}", identity(&meta).unwrap_or_default(), written(&meta)) };
            all.push((path.strip_prefix(root).ok()?.to_path_buf(), what));
            if meta.is_dir() {
                folders.push(path);
            }
        }
    }
    all.sort();
    Some(all)
}

fn written(meta: &fs::Metadata) -> String {
    format!("{} {}", meta.len(), modified(meta))
}

fn modified(meta: &fs::Metadata) -> u128 {
    meta.modified().ok().and_then(|at| at.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |since| since.as_nanos())
}

#[cfg(unix)]
fn identity(meta: &fs::Metadata) -> Option<String> {
    use std::os::unix::fs::MetadataExt as _;
    Some(format!("{} {}", meta.dev(), meta.ino()))
}

#[cfg(not(unix))]
fn identity(_: &fs::Metadata) -> Option<String> {
    None // (Windows gives a new file the time that the one before it at that place was made)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(not(unix))]
    #[test]
    fn no_file_is_told_from_another() {
        let file = tempfile::NamedTempFile::new().unwrap();
        assert_eq!(of(&[file.path().to_str().unwrap().into()])[0]["file"], Value::Null);
    }

    #[cfg(unix)] // (elsewhere no file is told from another, and nothing is undone)
    #[test]
    fn a_file_is_known_where_it_goes_and_a_change_of_it_at_any_depth() {
        let root = tempfile::tempdir().unwrap();
        let at = |name: &str| root.path().join(name).to_str().unwrap().to_string();
        let of = |name: &str| of(&[at(name)])[0].clone();
        fs::create_dir_all(at("src/deep")).unwrap();
        fs::write(at("a.txt"), "one").unwrap();
        fs::write(at("src/deep/b.txt"), "b").unwrap();
        assert_eq!(of("none"), Value::Null);

        let before = of("a.txt");
        assert_eq!(before, of("a.txt"));
        fs::rename(at("a.txt"), at("c.txt")).unwrap();
        assert_eq!(before, of("c.txt"), "it was moved, and is what it was");
        fs::write(at("c.txt"), "other").unwrap();
        assert_eq!(before["file"], of("c.txt")["file"]);
        assert_ne!(before["state"], of("c.txt")["state"]);
        fs::write(at("a.txt"), "one").unwrap();
        assert_ne!(before["file"], of("a.txt")["file"], "another file in its place");

        let folder = of("src");
        assert_eq!((&folder["empty"], folder == of("src")), (&json!(false), true));
        fs::write(at("src/deep/new.txt"), "").unwrap();
        assert_ne!(folder["state"], of("src")["state"], "deep inside");
        // that went into the Trash, and another file of the same name came
        fs::rename(at("src/deep/new.txt"), at("trash")).unwrap();
        assert_eq!(folder, of("src"), "it is as it was");
        fs::rename(at("src/deep/b.txt"), at("b.txt")).unwrap();
        assert_ne!(folder["state"], of("src")["state"], "less than there was");
        fs::write(at("src/deep/b.txt"), "b").unwrap();
        fs::File::options().write(true).open(at("src/deep/b.txt")).unwrap().set_modified(fs::metadata(at("b.txt")).unwrap().modified().unwrap()).unwrap();
        assert_ne!(folder["state"], of("src")["state"], "another file in its place");
        fs::create_dir(at("empty")).unwrap();
        assert_eq!(of("empty")["empty"], json!(true));
    }
}
