//! The files a UI is made of: the window's own (`window/defaults`) and the user's.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs, io,
    path::Path,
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

/// Writes, or clears, `<name>.error` in the user's folder: what is wrong with the file beside it.
pub(crate) fn report(root: &Path, name: &str, error: Option<&str>) {
    let path = root.join(format!("{name}.error"));
    let result = match error {
        Some(error) => fs::write(&path, format!("{error}\n")),
        None => match fs::remove_file(&path) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        },
    };
    if let Err(error) = result {
        eprintln!("deckhand: {}: {error}", path.display());
    }
}

/// Puts the app's own files (the guide and the types) in the user's folder, as this version has them.
/// They are rewritten at every launch; nothing else there is touched.
pub fn install_guides(defaults: &Path, user: &Path) -> io::Result<()> {
    let copy = |from: &Path, name: &str| -> io::Result<()> {
        let (text, to) = (fs::read(from).map_err(|error| at(from, error))?, user.join(name));
        if fs::read(&to).ok().as_ref() != Some(&text) {
            fs::write(&to, text).map_err(|error| at(&to, error))?;
        }
        Ok(())
    };
    fs::create_dir_all(user).map_err(|error| at(user, error))?;
    copy(&defaults.join("AGENTS.md"), "AGENTS.md")?;
    for name in crate::codegen::FILES {
        copy(&defaults.join("types").join(name), name)?;
    }
    Ok(())
}
