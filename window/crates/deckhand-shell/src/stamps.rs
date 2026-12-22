//! What a file is and how it stands, to tell later whether it is that file still and as it was: a panel
//! that undoes what was done to it asks. (`files_lstamp` and `files_tree_stamp`, src/core/files_ops.odin,
//! are the same of the core's own.)

use std::{fs, path::Path};

use serde_json::{Value, json};

/// Of a folder no more than this is looked at: one with more is never as it was.
const ENTRIES_MAX: usize = 20_000;

/// `{file, state, empty}` of each path, `null` where there is nothing. `file` is the same as long as it is
/// that file, wherever it is moved; `state` as long as nothing was written in it, of a folder at any depth.
/// Links are not followed.
pub(crate) fn of(paths: &[String]) -> Value {
    paths.iter().map(|path| stamp(Path::new(path)).unwrap_or(Value::Null)).collect()
}

fn stamp(path: &Path) -> Option<Value> {
    let meta = path.symlink_metadata().ok()?;
    let own = format!("{} {}", meta.len(), modified(&meta));
    if !meta.is_dir() {
        return Some(json!({ "file": identity(&meta), "state": own, "empty": meta.len() == 0 }));
    }
    let inside = inside(path);
    let state = inside.map_or(Value::Null, |(count, newest)| format!("{own} {count} {newest}").into());
    Some(json!({ "file": identity(&meta), "state": state, "empty": inside.is_some_and(|(count, _)| count == 0) }))
}

/// How many entries there are under a folder, and when the last of them changed; None: not all could be
/// looked at.
fn inside(folder: &Path) -> Option<(usize, u128)> {
    let (mut count, mut newest, mut folders) = (0, 0, vec![folder.to_path_buf()]);
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(folder).ok()? {
            let entry = entry.ok()?;
            count += 1;
            if count > ENTRIES_MAX {
                return None;
            }
            let meta = entry.metadata().ok()?; // (of a link: its own)
            newest = newest.max(modified(&meta));
            if meta.is_dir() {
                folders.push(entry.path());
            }
        }
    }
    Some((count, newest))
}

fn modified(meta: &fs::Metadata) -> u128 {
    meta.modified().ok().and_then(|at| at.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |since| since.as_nanos())
}

#[cfg(unix)]
fn identity(meta: &fs::Metadata) -> String {
    use std::os::unix::fs::MetadataExt as _;
    format!("{} {}", meta.dev(), meta.ino())
}

#[cfg(not(unix))]
fn identity(meta: &fs::Metadata) -> String {
    format!("{:?}", meta.created().ok())
}

#[cfg(test)]
mod tests {
    use super::*;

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
        fs::create_dir(at("empty")).unwrap();
        assert_eq!(of("empty")["empty"], json!(true));
    }
}
