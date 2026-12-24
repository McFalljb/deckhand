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

/// Where the files are, from the repository's root. `agent/` in it has a list of its own.
pub const FOLDER: &str = "schema/v2";

/// Every file, by its name in `FOLDER`.
pub fn files() -> BTreeMap<&'static str, String> {
    [("protocol.schema.json", schema::protocol()), ("protocol.gen.ts", typescript::protocol()), ("deckhand.d.ts", typescript::plugin_sdk())].into()
}

/// Those of `files` that aren't in `folder` as they should be: missing, or changed by hand.
pub fn differing(folder: &Path, files: &BTreeMap<&'static str, String>) -> io::Result<Vec<PathBuf>> {
    let mut stale = vec![];
    for (name, text) in files {
        let path = folder.join(name);
        match fs::read(&path) {
            Ok(found) if found == text.as_bytes() => {}
            Ok(_) => stale.push(path),
            Err(why) if why.kind() == io::ErrorKind::NotFound => stale.push(path),
            Err(why) => return Err(why),
        }
    }
    Ok(stale)
}

/// The files in `folder` that aren't what they should be: missing, changed by hand, or nobody's.
pub fn stale(folder: &Path) -> io::Result<Vec<PathBuf>> {
    let files = files();
    let mut stale = differing(folder, &files)?;
    let there = match fs::read_dir(folder) {
        Ok(there) => there.collect::<io::Result<Vec<_>>>()?,
        Err(why) if why.kind() == io::ErrorKind::NotFound => vec![],
        Err(why) => return Err(why),
    };
    for entry in there {
        let ours = entry.file_name().to_str().is_some_and(|name| files.contains_key(name));
        if !ours && entry.file_type()?.is_file() {
            stale.push(entry.path());
        }
    }
    stale.sort();
    Ok(stale)
}

/// Writes every file. One that nobody makes any more is left for a person to delete.
pub fn write(folder: &Path) -> io::Result<()> {
    write_these(folder, &files())
}

pub fn write_these(folder: &Path, files: &BTreeMap<&'static str, String>) -> io::Result<()> {
    fs::create_dir_all(folder)?;
    files.iter().try_for_each(|(name, text)| fs::write(folder.join(name), text))
}
