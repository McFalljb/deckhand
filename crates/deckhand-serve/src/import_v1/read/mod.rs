//! v1's stores as plain values, by v1's own rules. **Reading changes nothing:** no file is written, moved, tidied up or opened
//! in a way that changes it, and a database is read from a private copy.
//!
//! What a store says isn't judged here. But whatever can't be read is named, and never the same as nothing.

pub(super) mod database;
mod fields;
pub mod jobs;
pub mod ledger;
pub mod library;
pub mod notes;
pub mod recovery;
pub mod stores;
#[cfg(test)]
mod tests;
pub mod timelines;
pub mod workspace;

use std::io;
use std::path::{Path, PathBuf};

use deckhand_files::read::{self, Links, Of, ReadError, Stamp};

use super::{Places, is_real};
pub(super) use fields::Told;
use fields::{At, Stored, parse};
use serde_json::Value;
use workspace::{Folders, Workspace};

/// What became of a store, or of a part of one that is read by itself.
pub type Found<T> = Result<Here<T>, Not>;

/// It is this, as far as it could be read.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Here<T> {
    pub it: T,
    /// What is in the store and not in `it`, since it can't be read.
    pub lost: Vec<Lost>,
    /// The keys that this v1 doesn't know, or that say nothing to v2.
    pub left: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Lost {
    /// Its place in the store: a key, a line or a file.
    pub what: String,
    pub why: String,
}

/// Why there is no value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Not {
    /// It isn't there.
    Missing,
    /// It is there, or nobody can tell.
    Readable(String),
    /// It changed while it was read: somebody is at work in it.
    Unchanged,
}

impl From<ReadError> for Not {
    fn from(why: ReadError) -> Self {
        match why {
            ReadError::Missing => Self::Missing,
            ReadError::Changed => Self::Unchanged,
            why => Self::Readable(why.to_string()),
        }
    }
}
impl From<io::Error> for Not {
    fn from(why: io::Error) -> Self {
        ReadError::from(why).into()
    }
}

/// All of v1's data.
#[derive(Clone, Debug, PartialEq)]
pub struct V1 {
    pub workspace: Found<workspace::Workspace>,
    /// Those that v1 set aside, the oldest first.
    pub workspaces_aside: Found<Vec<workspace::Aside>>,
    /// Text that wasn't saved.
    pub recovery: Found<Vec<Entry<recovery::Unsaved>>>,
    pub jobs: Found<Vec<Entry<jobs::Job>>>,
    pub job_notes: Found<Folder<jobs::Note>>,
    pub notes: Found<notes::Notes>,
    pub timelines: Found<timelines::Timelines>,
    pub ledger: Found<ledger::Ledger>,
    pub stores: stores::Stores,
    pub library: library::Library,
}

pub fn read(places: &Places) -> V1 {
    let data = &places.folders.data;
    let stores = stores::read(data);
    let workspace = here(|at| workspace::read(&data.join(workspace::FILE), &places.home, at));
    V1 {
        workspaces_aside: workspace::aside(data, &places.home),
        recovery: recovery::read(data),
        jobs: jobs::read(data),
        job_notes: part_of_main_folder(&workspace, "jobs", Some(|folders| &folders.jobs)).and_then(|folder| jobs::notes(&folder)),
        // (the setting for this one only names a second folder to search)
        notes: part_of_main_folder(&workspace, "memory", None).and_then(|folder| notes::read(&folder)),
        timelines: timelines::read(data, &places.scratch),
        ledger: ledger::read(data),
        library: library::read(data, part_of_main_folder(&workspace, "skills", None), &stores),
        stores,
        workspace,
    }
}

/// Where the workspace says that one of the main folder's parts is, or what it says `instead`. **If that can't be read, or leads nowhere, it is no folder
/// without anything in it:** nobody looks where it might be. (The disk that it is on can be away.)
fn part_of_main_folder(workspace: &Found<Workspace>, part: &str, instead: Option<fn(&Folders) -> &str>) -> Result<PathBuf, Not> {
    let says = |what: &str| Not::Readable(format!("{} says where it is, and {what}", workspace::FILE));
    let workspace = match workspace {
        Err(Not::Missing) => return Err(Not::Missing),
        workspace => workspace.as_ref().map_err(|_| says("can't be read"))?,
    };
    if workspace.lost.iter().any(|lost| {
        ["settings", "settings.home_dir", "settings.notes_dir"].contains(&&*lost.what) || instead.is_some() && (lost.what == "settings.folders" || lost.what == format!("settings.folders.{part}"))
    }) {
        return Err(says("that can't be read"));
    }
    let settings = &workspace.it.settings;
    let (instead, main) = (Path::new(instead.map_or("", |instead| instead(&settings.folders))), Path::new(&settings.home_dir));
    let (named, path) = match (instead.as_os_str().is_empty(), main.as_os_str().is_empty()) {
        (false, _) => (instead, instead.into()),
        (_, false) => (main, main.join(part)),
        _ => return Err(Not::Missing),
    };
    if named.is_absolute() && !is_real(named) && named.is_dir() { Ok(path) } else { Err(says("no folder is there")) }
}

// ---- what can't be read

/// Says what in it can't be read. `name` is its own: of a file in the data folder the path from there, else the whole one.
pub trait Unread {
    fn unread(&self, name: &str, to: &mut Vec<Lost>) {
        let _ = (name, to); // (it has no parts that are read by themselves)
    }
}

impl<T: Unread> Unread for Found<T> {
    fn unread(&self, name: &str, to: &mut Vec<Lost>) {
        let mut lose = |what: String, why: &str| to.push(Lost { what, why: why.into() });
        match self {
            Err(Not::Missing) => {}
            Err(Not::Readable(why)) => lose(name.into(), why),
            Err(Not::Unchanged) => lose(name.into(), "it changed while it was read"),
            Ok(here) => {
                here.lost.iter().for_each(|lost| lose(format!("{name}: {}", lost.what), &lost.why));
                here.it.unread(name, to);
            }
        }
    }
}
/// `name`: `jobs`, or `mods/*/mod.toml` if one file of each is what counts.
impl<T: Unread> Unread for Vec<Entry<T>> {
    fn unread(&self, name: &str, to: &mut Vec<Lost>) {
        let (folder, file) = name.split_once("/*/").map_or((name, String::new()), |(folder, file)| (folder, format!("/{file}")));
        self.iter().for_each(|entry| entry.holds.unread(&format!("{folder}/{}{file}", entry.name), to));
    }
}
impl<T: Unread> Unread for Folder<T> {
    fn unread(&self, _: &str, to: &mut Vec<Lost>) {
        self.files.unread(&self.path.to_string_lossy(), to);
    }
}

impl V1 {
    /// Everything that is there and can't be read, by its file. Nothing of it is in the values.
    pub fn unread(&self) -> Vec<Lost> {
        let mut to = vec![];
        self.workspace.unread(workspace::FILE, &mut to);
        self.workspaces_aside.unread("the data folder", &mut to);
        self.recovery.unread("recovery", &mut to);
        self.jobs.unread("jobs", &mut to);
        self.job_notes.unread("the folder of jobs", &mut to);
        self.notes.unread("the folder of notes", &mut to);
        self.timelines.unread(timelines::FILE, &mut to);
        self.ledger.unread(ledger::FILE, &mut to);
        self.stores.unread(&mut to);
        self.library.unread(&mut to);
        to
    }

    /// Whether the user had this forgotten, by v1's own comparison, or the note with this id. It holds for notes and for the entries of
    /// timelines. **An error: nobody can tell, so it can't come in before the user has decided.**
    pub fn is_forgotten(&self, text: &str, id: Option<&str>) -> Result<bool, Not> {
        match &self.notes {
            Err(Not::Missing) => Ok(false),
            notes => notes.as_ref().map_err(Clone::clone)?.it.is_forgotten(text, id),
        }
    }
}

// ---- files

const MIB: usize = 1 << 20;

/// How a file of JSON is read.
#[derive(Clone, Copy)]
struct Kind {
    links: Links,
    most: usize,
    /// The key of its version, and the one that v1 reads, if it looks at that.
    version: (&'static str, Option<i64>),
}

/// All of a file, if it is the same before and after, also by its name.
fn bytes(path: &Path, links: Links, most: usize) -> Result<Vec<u8>, Not> {
    bytes_while(path, links, most, || {})
}
fn bytes_while(path: &Path, links: Links, most: usize, meanwhile: impl FnOnce()) -> Result<Vec<u8>, Not> {
    if is_real(path) {
        return Err(Not::Readable("outside the test folder".into()));
    }
    let mut file = read::open(path, links, Of::Deckhand).map_err(|why| not(path, why))?;
    let stamp = file.stamp();
    meanwhile();
    let bytes = file.read_unchanged(most)?;
    // (whoever writes a new file under the name leaves the open one as it was)
    let now = path.metadata().map(|now| Stamp::from(&now));
    if now.is_ok_and(|now| now == stamp) { Ok(bytes) } else { Err(Not::Unchanged) }
}

/// What `one` makes of each line that isn't empty. A line has its end, unless it is the last one and has none.
fn lines<T>(file: &Path, most: usize, at: &mut At, mut one: impl FnMut(usize, &str, &mut At) -> Option<T>) -> Result<Vec<T>, Not> {
    let file = bytes(file, Links::Refuse, most)?;
    let lines = file.split_inclusive(|byte| *byte == b'\n').enumerate().filter(|(_, line)| !line.trim_ascii().is_empty());
    let read = |(before, line)| {
        at.within(format_args!("line {}", before + 1), |at| match std::str::from_utf8(line) {
            Ok(line) => one(before + 1, line, at),
            Err(_) => (at.lose("it isn't text"), None).1,
        })
    };
    Ok(lines.filter_map(read).collect())
}

/// Why `path` can't be opened. A link that leads nowhere isn't nothing: the disk behind it can be away.
fn not(path: &Path, why: ReadError) -> Not {
    let is_there = matches!(why, ReadError::Missing) && path.symlink_metadata().is_ok();
    if is_there { Not::Readable("it is a link that leads nowhere".into()) } else { why.into() }
}

/// What `read` gives, with what it notes down.
fn here<T>(read: impl FnOnce(&mut At) -> Result<T, Not>) -> Found<T> {
    let mut at = At::default();
    let it = read(&mut at)?;
    Ok(Here { it, lost: at.lost, left: at.left })
}

fn json_at<T: Stored>(path: &Path, kind: Kind, at: &mut At) -> Result<T, Not> {
    versioned(&bytes(path, kind.links, kind.most)?, kind.version, at)
}

/// A value of JSON whose version is `known`, if v1 looks at that.
fn versioned<T: Stored>(text: &[u8], (key, known): (&str, Option<i64>), at: &mut At) -> Result<T, Not> {
    let Value::Object(mut map) = parse(text).map_err(Not::Readable)? else { return Err(Not::Readable("it isn't an object".into())) };
    let version = map.remove(key);
    if known.is_some() && version.as_ref().and_then(Value::as_i64) != known {
        return Err(Not::Readable(version.map_or("it doesn't say its version", |_| "v1 doesn't know its version").into()));
    }
    T::stored(map.into(), at).ok_or_else(|| Not::Readable("it is something else".into()))
}

// ---- folders

/// What is in a folder that the workspace names.
#[derive(Clone, Debug, PartialEq)]
pub struct Folder<T> {
    pub path: PathBuf,
    pub files: Vec<Entry<T>>,
}

/// Something with a name in a folder.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry<T> {
    pub name: String,
    pub holds: Found<T>,
}

/// Each thing in a folder whose name is one of those.
fn each<T>(folder: &Path, is_one: impl Fn(&str) -> bool, one: impl Fn(&Path, &mut At) -> Result<T, Not>) -> Found<Vec<Entry<T>>> {
    here(|at| unchanged(folder, is_one, at, |names| names.iter().map(|name| Entry { name: name.clone(), holds: here(|at| one(&folder.join(name), at)) }).collect()))
}

/// The folders in one.
fn each_folder<T>(folder: &Path, one: impl Fn(&Path, &mut At) -> Result<T, Not>) -> Found<Vec<Entry<T>>> {
    // (one that can't be looked at is no file)
    each(folder, |name| is_real(&folder.join(name)) || folder.join(name).metadata().map_or(true, |about| about.is_dir()), one)
}

/// [`each`] of a folder that is v1's own. Every other name in it is in `left`.
fn each_own<T>(folder: &Path, is_one: impl Fn(&str) -> bool, one: impl Fn(&Path, &mut At) -> Result<T, Not>) -> Found<Vec<Entry<T>>> {
    own(folder)?;
    let mut found = each(folder, &is_one, one)?;
    found.left = folder_names(folder, &mut At::default())?.into_iter().filter(|name| !is_one(name)).collect();
    Ok(found)
}

fn in_folder<T>(path: &Path, found: Found<Vec<Entry<T>>>) -> Found<Folder<T>> {
    found.map(|Here { it: files, lost, left }| Here { it: Folder { path: path.into(), files }, lost, left })
}

/// What `read` makes of the names in a folder that are one of those, if they are the same ones before and after.
fn unchanged<T>(folder: &Path, is_one: impl Fn(&str) -> bool, at: &mut At, read: impl FnOnce(&[String]) -> T) -> Result<T, Not> {
    let names = || -> Result<_, Not> {
        let mut at = At::default(); // (for the names that aren't text)
        Ok((folder_names(folder, &mut at)?.into_iter().filter(|name| is_one(name)).collect::<Vec<_>>(), at.lost))
    };
    let before = names()?;
    at.lost.extend_from_slice(&before.1);
    let found = read(&before.0);
    if names() == Ok(before) { Ok(found) } else { Err(Not::Unchanged) }
}

/// Whether a folder is v1's own. A link is none, wherever it leads.
fn own(folder: &Path) -> Result<(), Not> {
    if folder.is_symlink() { Err(Not::Readable("it is a link, and v1 takes none there".into())) } else { Ok(()) }
}

/// The names in a folder, in order.
fn folder_names(folder: &Path, at: &mut At) -> Result<Vec<String>, Not> {
    const MOST: usize = 100_000;
    if is_real(folder) {
        return Err(Not::Readable("outside the test folder".into()));
    }
    let mut names = vec![];
    for entry in std::fs::read_dir(folder).map_err(|why| not(folder, why.into()))? {
        if names.len() == MOST {
            return Err(Not::Readable(format!("there are more than {MOST} things in it")));
        }
        match entry?.file_name().into_string() {
            Ok(name) => names.push(name),
            Err(name) => at.within(name.display(), |at| at.lose("its name isn't text")),
        }
    }
    names.sort();
    Ok(names)
}
