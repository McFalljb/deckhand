//! What `deckhand-gen` writes: the schema, TypeScript, `deckhand.d.ts`, the Z3 tables and the agent surface.
//! Every file is made whole from the types of this crate, the same bytes each time, and is committed.

pub mod agent;
pub mod catalogue;
mod schema;
pub mod smt;
mod typescript;

use std::{
    collections::BTreeMap,
    fs, io,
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
    let own = [("protocol.schema.json", schema::protocol()), ("protocol.gen.ts", typescript::protocol()), ("deckhand.d.ts", typescript::plugin_sdk())];
    let agent = agent::files().into_iter().map(|(name, text)| (format!("agent/{name}"), text));
    own.into_iter().map(|(name, text)| (name.into(), text)).chain(agent).collect()
}

/// What in `folder`, and in the folders in it, isn't as it should be: missing, changed by hand, or nobody's.
pub fn stale(folder: &Path, files: &Files) -> io::Result<Vec<PathBuf>> {
    let mut there = vec![];
    each_file(folder, &mut there)?;
    let extra = there.into_iter().filter(|path| !files.keys().any(|name| folder.join(name) == *path));
    let mut stale: Vec<_> = extra.collect();
    for (name, text) in files {
        let path = folder.join(name);
        match fs::read(&path) {
            Ok(found) if found == text.as_bytes() => {}
            Ok(_) => stale.push(path),
            Err(why) if matches!(why.kind(), io::ErrorKind::NotFound | io::ErrorKind::NotADirectory) => stale.push(path),
            Err(why) => return Err(why),
        }
    }
    stale.sort();
    Ok(stale)
}

/// Whatever isn't a folder, a link to one included.
fn each_file(folder: &Path, found: &mut Vec<PathBuf>) -> io::Result<()> {
    let there = match fs::read_dir(folder) {
        Err(why) if why.kind() == io::ErrorKind::NotFound => return Ok(()),
        there => there?,
    };
    for entry in there {
        let entry = entry?;
        if entry.file_type()?.is_dir() { each_file(&entry.path(), found)? } else { found.push(entry.path()) }
    }
    Ok(())
}

/// Writes every file. One that nobody makes any more is left for a person to delete, and `stale` names it.
pub fn write(folder: &Path, files: &Files) -> io::Result<()> {
    for (name, text) in files {
        let path = folder.join(name);
        fs::create_dir_all(path.parent().expect("it is in the folder"))?;
        fs::write(path, text)?;
    }
    Ok(())
}
