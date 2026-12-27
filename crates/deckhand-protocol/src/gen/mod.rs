//! What `deckhand-gen` writes: the schema, TypeScript, `deckhand.d.ts`, what is in each reply, the Z3 tables and the agent
//! surface.
//! Every file is made whole from the types of this crate, the same bytes each time, and is committed.

pub mod agent;
pub mod catalogue;
mod replies;
mod schema;
pub mod smt;
mod typescript;

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{self, Write as _},
    path::{Path, PathBuf},
};

/// Where the files are, from the repository's root.
pub const FOLDER: &str = "schema/v2";

/// Files by their paths in a folder. Nothing else belongs into it.
pub type Files = BTreeMap<String, String>;

/// Every folder with all its files, or what is wrong with the catalogue. Agents read what is made of it, so nothing is
/// made of one with a mistake, and nothing is written before everything is made.
pub fn make() -> Result<[(&'static str, Files); 2], Vec<String>> {
    let problems = catalogue::problems();
    if problems.is_empty() { Ok([(FOLDER, files()), (smt::FOLDER, smt::files())]) } else { Err(problems) }
}

fn files() -> Files {
    let own = [
        ("protocol.schema.json", schema::protocol()),
        ("commands.schema.json", schema::alone()),
        ("protocol.gen.ts", typescript::protocol()),
        ("deckhand.d.ts", typescript::plugin_sdk()),
        ("deckhand-worker.d.ts", typescript::plugin_worker()),
        ("replies.rs", replies::table()),
    ];
    let agent = agent::files().into_iter().map(|(name, text)| (format!("agent/{name}"), text));
    own.into_iter().map(|(name, text)| (name.into(), text)).chain(agent).collect()
}

/// What in `folder` isn't as it should be: a file that is missing or was changed by hand, and whatever else stands there,
/// an empty folder included. Only plain files are opened: a link leads elsewhere, and a pipe never ends.
pub fn stale(folder: &Path, files: &Files) -> io::Result<Vec<PathBuf>> {
    let (needed, mut missing) = (folders(files), files.clone());
    let (mut stale, mut left) = (vec![], vec![PathBuf::new()]);
    while let Some(inside) = left.pop() {
        let there = match fs::read_dir(folder.join(&inside)) {
            Err(why) if why.kind() == io::ErrorKind::NotFound => continue,
            there => there?,
        };
        for entry in there {
            let (entry, is) = entry.and_then(|entry| Ok((inside.join(entry.file_name()), entry.file_type()?)))?;
            let key = entry.to_str().map(|name| name.replace('\\', "/"));
            let wanted = if is.is_file() { key.as_deref().and_then(|name| missing.remove(name)) } else { None };
            if is.is_dir() && key.as_deref().is_some_and(|name| needed.contains(name)) {
                left.push(entry);
            } else if wanted.is_none_or(|text| !fs::read(folder.join(&entry)).is_ok_and(|found| found == text.as_bytes())) {
                stale.push(folder.join(entry));
            }
        }
    }
    stale.extend(missing.keys().map(|name| native(folder, name)).filter(|path| !stale.contains(path)).collect::<Vec<_>>());
    stale.sort();
    Ok(stale)
}

/// Joins a `/`-separated key onto `folder` using the platform's separator.
fn native(folder: &Path, name: &str) -> PathBuf {
    name.split('/').fold(folder.to_path_buf(), |path, part| path.join(part))
}

/// The folders in which the files are, each before those in it (`/`-separated).
fn folders(files: &Files) -> BTreeSet<String> {
    files.keys().flat_map(|name| Path::new(name).ancestors().skip(1)).filter_map(|folder| folder.to_str()).filter(|folder| !folder.is_empty()).map(|folder| folder.replace('\\', "/")).collect()
}

/// Writes every file beside its place and then puts all of them there, so a link in a file's place is replaced and never
/// followed, and nothing is changed if one can't be written. Whatever nobody makes, or somebody else left there, is theirs
/// to delete: `stale` names it.
pub fn write(folder: &Path, files: &Files) -> io::Result<()> {
    let is_folder = |path: &Path| fs::symlink_metadata(path).map(|is| is.is_dir());
    let in_the_way = |path: &Path| Err(io::Error::other(format!("{} is in the way", path.display())));
    fs::create_dir_all(folder)?;
    for path in folders(files).iter().map(|inside| native(folder, inside)) {
        match is_folder(&path) {
            Ok(true) => {}
            Ok(false) => return in_the_way(&path),
            Err(_) => fs::create_dir(&path)?,
        }
    }
    let places = files.keys().map(|name| native(folder, name));
    if let Some(path) = places.clone().find(|path| is_folder(path).unwrap_or(false)) {
        return in_the_way(&path);
    }
    // Only what this run makes is in here, so only that is removed.
    let mut new: Vec<(PathBuf, PathBuf)> = vec![];
    let written = places.zip(files.values()).try_for_each(|(path, text)| {
        let (beside, mut file) = create_beside(&path)?;
        new.push((beside, path));
        file.write_all(text.as_bytes())
    });
    let done = written.and_then(|()| new.iter().try_for_each(|(beside, path)| fs::rename(beside, path)));
    if done.is_err() {
        new.iter().for_each(|(beside, _)| drop(fs::remove_file(beside)));
    }
    done
}

/// A new file beside this one, under a name that nothing there has.
fn create_beside(path: &Path) -> io::Result<(PathBuf, fs::File)> {
    let names = (0..100).map(|n| path.with_added_extension(format!("{}-{n}.new", std::process::id())));
    let mut last = io::ErrorKind::AlreadyExists.into();
    for beside in names {
        match fs::File::create_new(&beside) {
            Ok(file) => return Ok((beside, file)),
            Err(why) if why.kind() == io::ErrorKind::AlreadyExists => last = why,
            Err(why) => return Err(why),
        }
    }
    Err(last)
}
