//! The files a UI is made of: the window's own (`window/defaults`) and the user's.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{self, Write as _},
    path::{Path, PathBuf},
};

use crate::{keys, provider::Sources};

/// Larger than any source; a file past it is not one.
const MAX_FILE: u64 = 4 << 20;
const MAX_DEPTH: usize = 8;

/// Every file under `root` that means something to the shell, by its path from there: `keys.json`,
/// `themes/*.json`, `layouts/*.json`, `lib/**.js` and `panels/**`.
pub(crate) fn read(root: &Path) -> io::Result<Sources> {
    let mut files = Sources::new();
    for name in keys::files() {
        add(&mut files, &root.join(&name), name)?;
    }
    for dir in ["themes", "layouts", "lib", "panels"] {
        walk(&mut files, &root.join(dir), dir, 0)?;
    }
    Ok(files)
}

fn walk(files: &mut Sources, dir: &Path, name: &str, depth: usize) -> io::Result<()> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(at(dir, error)),
    };
    for entry in entries {
        let entry = entry.map_err(|error| at(dir, error))?;
        let Ok(own) = entry.file_name().into_string() else { continue };
        let (path, name) = (entry.path(), format!("{name}/{own}"));
        if own.starts_with('.') || own == "node_modules" {
            continue;
        }
        if path.is_dir() {
            if depth < MAX_DEPTH {
                walk(files, &path, &name, depth + 1)?;
            }
        } else if own.ends_with(".js") || own.ends_with(".json") {
            add(files, &path, name)?;
        }
    }
    Ok(())
}

fn add(files: &mut Sources, path: &Path, name: String) -> io::Result<()> {
    match fs::metadata(path) {
        Ok(meta) if meta.is_file() && meta.len() <= MAX_FILE => {}
        Ok(_) => return Err(at(path, io::Error::other("it is not a file of at most 4 MiB"))),
        // gone since it was listed, or a link to nothing
        Err(_) => return Ok(()),
    }
    match fs::read(path) {
        Ok(bytes) => drop(files.insert(name, String::from_utf8_lossy(&bytes).into_owned())),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(at(path, error)),
    }
    Ok(())
}

fn at(path: &Path, error: io::Error) -> io::Error {
    io::Error::new(error.kind(), format!("{}: {error}", path.display()))
}

/// The paths that are not the same in both.
pub(crate) fn changed(before: &Sources, after: &Sources) -> BTreeSet<String> {
    let differs = |path: &&String| before.get(*path) != after.get(*path);
    before.keys().chain(after.keys()).filter(differs).cloned().collect()
}

/// The panels some of these paths belong to.
pub(crate) fn panels_of(paths: &BTreeSet<String>) -> BTreeSet<String> {
    paths.iter().filter_map(|path| Some(path.strip_prefix("panels/")?.split_once('/')?.0.to_string())).collect()
}

/// `themes/mine.json` -> (`themes/mine`, its source).
pub(crate) fn themes(files: &Sources) -> BTreeMap<&str, &str> {
    files.iter().filter_map(|(path, source)| Some((path.strip_suffix(".json").filter(|path| path.starts_with("themes/"))?, source.as_str()))).collect()
}

/// Where `name` is under `root`, when that is a place of ours to write: every folder on the way is a
/// folder and the file, if there is one, a file. A link (someone's dotfiles, a mod's doing) could lead
/// anywhere, so none is followed, and none replaced.
fn own_place(root: &Path, name: &str) -> io::Result<PathBuf> {
    let mut path = root.to_path_buf();
    let mut parts = name.split('/').peekable();
    while let Some(part) = parts.next() {
        path.push(part);
        let last = parts.peek().is_none();
        match fs::symlink_metadata(&path) {
            Ok(meta) if last && !meta.is_file() => return Err(at(&path, io::Error::other("it is not a file of its own"))),
            Ok(meta) if !last && !meta.is_dir() => return Err(at(&path, io::Error::other("it is not a folder of its own"))),
            Err(error) if !last || error.kind() != io::ErrorKind::NotFound => return Err(at(&path, error)),
            _ => {}
        }
    }
    Ok(path)
}

/// Puts `text` at `name` under `root`: beside it first, so that what was there is replaced and never
/// written into.
fn put(root: &Path, name: &str, text: &[u8]) -> io::Result<()> {
    let path = own_place(root, name)?;
    let beside = path.with_file_name(format!(".{}.tmp", path.file_name().unwrap_or_default().display()));
    // left by one that was killed
    fs::remove_file(&beside).ok();
    let written = fs::OpenOptions::new().write(true).create_new(true).open(&beside).and_then(|mut file| file.write_all(text)).and_then(|()| fs::rename(&beside, &path));
    written.map_err(|error| {
        fs::remove_file(&beside).ok();
        at(&path, error)
    })
}

/// Writes, or clears, `<name>.error` in the user's folder: what is wrong with the file beside it.
pub(crate) fn report(root: &Path, name: &str, error: Option<&str>) {
    let file = format!("{name}.error");
    let result = match error {
        Some(error) => put(root, &file, format!("{error}\n").as_bytes()),
        None => own_place(root, &file).and_then(|path| match fs::remove_file(&path) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(at(&path, error)),
            _ => Ok(()),
        }),
    };
    if let Err(error) = result {
        eprintln!("deckhand: {error}");
    }
}

/// Puts the app's own files (the guide and the types) in the user's folder, as this version has them.
/// They are rewritten at every launch; nothing else there is touched. A `tsconfig.json` is written only
/// where there is none: the user may have their own.
pub fn install_guides(defaults: &Path, user: &Path) -> io::Result<()> {
    let copy = |from: &str, name: &str| -> io::Result<()> {
        let from = defaults.join(from);
        let text = fs::read(&from).map_err(|error| at(&from, error))?;
        if fs::read(own_place(user, name)?).ok().as_ref() != Some(&text) {
            put(user, name, &text)?;
        }
        Ok(())
    };
    fs::create_dir_all(user).map_err(|error| at(user, error))?;
    copy("AGENTS.md", "AGENTS.md")?;
    for name in crate::codegen::FILES {
        copy(&format!("types/{name}"), name)?;
    }
    // the types name the store's, by the path `tsconfig.json` gives `lib/`
    let lib = user.join("lib");
    match fs::create_dir(&lib) {
        Err(error) if error.kind() != io::ErrorKind::AlreadyExists => return Err(at(&lib, error)),
        _ => {}
    }
    copy("lib/store.d.ts", "lib/store.d.ts")?;
    if fs::symlink_metadata(user.join("tsconfig.json")).is_err() {
        copy("tsconfig.json", "tsconfig.json")?;
    }
    Ok(())
}
