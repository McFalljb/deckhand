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

use std::collections::BTreeMap;
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use deckhand_files::read::{self, Links, Of, ReadError, Stamp};
use serde::Serialize;

use super::backup::{self, Snapshot};
use super::look::digest;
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

/// Decode-time evidence for a single source file: binds link identity, opened-file stamp,
/// and SHA-256 of the exact bounded bytes decoded (or explicit absence / unreadability).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub(crate) enum FileEvidence {
    #[default]
    Missing,
    Read {
        /// `lstat` identity of the path entry: `(dev, ino, is_symlink)`.
        link: (u64, u64, bool),
        /// Opened file descriptor stamp: `(dev, ino, size, written_ns, mode)`.
        stamp: (u64, u64, u64, i128, u32),
        /// SHA-256 hex digest of the exact bounded bytes decoded.
        digest: String,
    },
    Unreadable {
        link: Option<(u64, u64, bool, u32)>,
        target: Option<(u64, u64, u64, i128, u32)>,
    },
}

/// Decode-time evidence for an individual directory entry.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) enum EntryEvidence {
    File(FileEvidence),
    Profile { link: (u64, u64, bool, u32), target: Option<(u64, u64, bool)> },
}

/// Decode-time evidence for a directory inventory (`workspaces_aside` or `antigravity/profiles`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub(crate) enum DirEvidence {
    #[default]
    Missing,
    Listed {
        /// Target directory identity `(dev, ino)` plus entry lstat if applicable.
        dir: (u64, u64),
        entry: Option<(u64, u64, bool, u32)>,
        entries: BTreeMap<String, EntryEvidence>,
    },
    Unreadable {
        entry: Option<(u64, u64, bool, u32)>,
    },
}

/// Complete decode-time evidence captured during [`read`] for the sources consumed by staging.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct SourceEvidence {
    pub workspace: FileEvidence,
    pub workspaces_aside: DirEvidence,
    pub workspace_ids: FileEvidence,
    pub update: FileEvidence,
    pub antigravity_accounts: FileEvidence,
    pub antigravity_profiles: DirEvidence,
}

#[derive(Serialize)]
enum SemanticFile<'a> {
    Missing,
    Read(&'a str),
    Unreadable,
}

#[derive(Serialize)]
enum SemanticEntry<'a> {
    File(SemanticFile<'a>),
    Profile { is_dir: Option<bool>, resolved: Result<String, String> },
}

#[derive(Serialize)]
enum SemanticDir<'a> {
    Missing,
    Listed(BTreeMap<&'a str, SemanticEntry<'a>>),
    Unreadable,
}

fn semantic_file(ev: &FileEvidence) -> SemanticFile<'_> {
    match ev {
        FileEvidence::Missing => SemanticFile::Missing,
        FileEvidence::Read { digest, .. } => SemanticFile::Read(digest),
        FileEvidence::Unreadable { .. } => SemanticFile::Unreadable,
    }
}

fn semantic_profiles<'a>(ev: &'a DirEvidence, data_root: &Path) -> SemanticDir<'a> {
    match ev {
        DirEvidence::Missing => SemanticDir::Missing,
        DirEvidence::Unreadable { .. } => SemanticDir::Unreadable,
        DirEvidence::Listed { entries, .. } => {
            let profiles_root = data_root.join("antigravity/profiles");
            let map = entries
                .iter()
                .map(|(name, entry)| {
                    let item = match entry {
                        EntryEvidence::Profile { target, .. } => {
                            let resolved = backup::resolved(&profiles_root.join(name)).map(|p| p.to_string_lossy().into_owned()).map_err(|e| e.to_string());
                            SemanticEntry::Profile { is_dir: target.map(|(_, _, is_dir)| is_dir), resolved }
                        }
                        EntryEvidence::File(file) => SemanticEntry::File(semantic_file(file)),
                    };
                    (name.as_str(), item)
                })
                .collect();
            SemanticDir::Listed(map)
        }
    }
}

impl SourceEvidence {
    /// Re-verifies every tracked source against the pinned real data directory without refreshing the baseline.
    /// v1-owned files are verified strictly; shared Antigravity accounts/profiles are verified by semantic
    /// identity so identical atomic rewrites (new inode, same bytes/targets) do not spuriously fail.
    pub(crate) fn verify(&self, root: &Path) -> io::Result<()> {
        let agy_accounts_now = probe_file(&root.join("antigravity/accounts.json"), Links::Follow, 2 * MIB);
        let agy_profiles_now = probe_profiles(&root.join("antigravity/profiles"));
        let agy_accounts_ok = serde_json::to_vec(&semantic_file(&agy_accounts_now))? == serde_json::to_vec(&semantic_file(&self.antigravity_accounts))?;
        let agy_profiles_ok = serde_json::to_vec(&semantic_profiles(&agy_profiles_now, root))? == serde_json::to_vec(&semantic_profiles(&self.antigravity_profiles, root))?;
        let checks = [
            ("workspace.json", probe_file(&root.join(workspace::FILE), workspace::KIND.links, workspace::KIND.most) == self.workspace),
            ("workspace asides", probe_asides(root) == self.workspaces_aside),
            ("workspace-ids.json", probe_file(&root.join("workspace-ids.json"), Links::Follow, 4 * MIB) == self.workspace_ids),
            ("update.json", probe_file(&root.join("update.json"), Links::Follow, 4 * MIB) == self.update),
            ("antigravity/accounts.json", agy_accounts_ok),
            ("antigravity/profiles", agy_profiles_ok),
        ];
        for (name, ok) in checks {
            if !ok {
                return Err(io::Error::other(format!("v1 source files changed ({name})")));
            }
        }
        Ok(())
    }

    /// Verifies that the decoded evidence matches the backup snapshot (no drift between decode and backup).
    pub(super) fn verify_against_backup(&self, snapshot: &Snapshot) -> io::Result<()> {
        let check_file = |key: &str, ev: &FileEvidence, required_in_backup: bool| -> io::Result<()> {
            let path = Path::new(key);
            match ev {
                FileEvidence::Missing => {
                    if snapshot.files.contains_key(path) {
                        return Err(io::Error::other(format!("{key} appeared between read and backup")));
                    }
                }
                FileEvidence::Read { digest: decoded, .. } => match snapshot.files.get(path) {
                    Some((_, backed_up)) if backed_up == decoded => {}
                    Some(_) => return Err(io::Error::other(format!("{key} changed between read and backup"))),
                    None if required_in_backup => return Err(io::Error::other(format!("{key} missing from backup"))),
                    None => {}
                },
                FileEvidence::Unreadable { .. } => {
                    if required_in_backup && snapshot.files.contains_key(path) {
                        return Err(io::Error::other(format!("{key} changed between read and backup")));
                    }
                }
            }
            Ok(())
        };
        check_file("data/workspace.json", &self.workspace, true)?;
        check_file("data/workspace-ids.json", &self.workspace_ids, false)?;
        check_file("data/update.json", &self.update, false)?;
        check_file("data/antigravity/accounts.json", &self.antigravity_accounts, false)?;

        if let DirEvidence::Listed { entries, .. } = &self.workspaces_aside {
            for (name, ev) in entries {
                if let EntryEvidence::File(file_ev) = ev {
                    check_file(&format!("data/{name}"), file_ev, false)?;
                }
            }
            for key in snapshot.files.keys() {
                if let Some(rel) = key.strip_prefix("data").ok().and_then(|p| p.to_str())
                    && workspace::aside_at(rel).is_some()
                    && !entries.contains_key(rel)
                {
                    return Err(io::Error::other(format!("aside {rel} appeared between read and backup")));
                }
            }
        }
        Ok(())
    }

    /// Stable semantic digest of v1-owned decoded sources (`workspace.json`, asides,
    /// `workspace-ids.json`, and `update.json`), covering hardlinked files that backup marks
    /// unreadable while keeping shared Antigravity accounts separate.
    pub(crate) fn v1_semantic_digest(&self) -> io::Result<String> {
        let asides = match &self.workspaces_aside {
            DirEvidence::Missing => SemanticDir::Missing,
            DirEvidence::Unreadable { .. } => SemanticDir::Unreadable,
            DirEvidence::Listed { entries, .. } => SemanticDir::Listed(
                entries
                    .iter()
                    .map(|(k, v)| {
                        let entry = match v {
                            EntryEvidence::File(f) => SemanticEntry::File(semantic_file(f)),
                            EntryEvidence::Profile { .. } => SemanticEntry::File(SemanticFile::Unreadable),
                        };
                        (k.as_str(), entry)
                    })
                    .collect(),
            ),
        };
        let bytes = serde_json::to_vec(&(semantic_file(&self.workspace), asides, semantic_file(&self.workspace_ids), semantic_file(&self.update)))?;
        Ok(digest(&bytes))
    }

    /// Stable semantic digest of Antigravity account/profile decode evidence (invariant across
    /// identical atomic rewrites with a new inode, sensitive to any content, entry, or target change).
    pub(crate) fn antigravity_semantic_digest(&self, data_root: &Path) -> io::Result<String> {
        let bytes = serde_json::to_vec(&(semantic_file(&self.antigravity_accounts), semantic_profiles(&self.antigravity_profiles, data_root)))?;
        Ok(digest(&bytes))
    }
}

/// All of v1's data.
#[derive(Clone, Debug)]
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
    pub(crate) evidence: SourceEvidence,
}

impl PartialEq for V1 {
    /// Equality compares the parsed v1 data, not decode-time inode/mtime evidence.
    fn eq(&self, other: &Self) -> bool {
        let Self { workspace, workspaces_aside, recovery, jobs, job_notes, notes, timelines, ledger, stores, library, evidence: _ } = self;
        *workspace == other.workspace
            && *workspaces_aside == other.workspaces_aside
            && *recovery == other.recovery
            && *jobs == other.jobs
            && *job_notes == other.job_notes
            && *notes == other.notes
            && *timelines == other.timelines
            && *ledger == other.ledger
            && *stores == other.stores
            && *library == other.library
    }
}

pub fn read(places: &Places) -> V1 {
    let data = &places.folders.data;
    let (stores, workspace_ids_ev, update_ev) = stores::read_with_evidence(data);
    let mut workspace_ev = FileEvidence::Missing;
    let workspace = here(|at| {
        let (res, ev) = workspace::read_with_evidence(&data.join(workspace::FILE), &places.home, at);
        workspace_ev = ev;
        res
    });
    let (workspaces_aside, asides_ev) = workspace::aside_with_evidence(data, &places.home);
    let (library, agy_accounts_ev, agy_profiles_ev) = library::read_with_evidence(data, part_of_main_folder(&workspace, "skills", None), &stores);
    let evidence = SourceEvidence {
        workspace: workspace_ev,
        workspaces_aside: asides_ev,
        workspace_ids: workspace_ids_ev,
        update: update_ev,
        antigravity_accounts: agy_accounts_ev,
        antigravity_profiles: agy_profiles_ev,
    };
    V1 {
        workspaces_aside,
        recovery: recovery::read(data),
        jobs: jobs::read(data),
        job_notes: part_of_main_folder(&workspace, "jobs", Some(|folders| &folders.jobs)).and_then(|folder| jobs::notes(&folder)),
        // (the setting for this one only names a second folder to search)
        notes: part_of_main_folder(&workspace, "memory", None).and_then(|folder| notes::read(&folder)),
        timelines: timelines::read(data, &places.scratch),
        ledger: ledger::read(data),
        library,
        stores,
        workspace,
        evidence,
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
    pub(crate) fn verify_domains(&self, data: &Path) -> io::Result<()> {
        if ledger::read(data) != self.ledger {
            return Err(io::Error::other("ledger changed while staging"));
        }
        let (usage, seen) = library::activity(data);
        if usage != self.library.skill_uses || seen != self.library.skill_uses_seen {
            return Err(io::Error::other("skill usage changed while staging"));
        }
        let stores = stores::read(data);
        let skills = part_of_main_folder(&self.workspace, "skills", None).and_then(|dir| library::skills(&dir, &stores));
        if skills != self.library.skills
            || library::adoptions(data) != self.library.adoptions
            || stores.proposals != self.stores.proposals
            || stores.rejections != self.stores.rejections
            || stores.docks != self.stores.docks
            || stores.tools != self.stores.tools
            || stores.instructions_applied != self.stores.instructions_applied
            || stores.overlays != self.stores.overlays
            || stores.skill_uses != self.stores.skill_uses
            || stores.project_harnesses != self.stores.project_harnesses
        {
            return Err(io::Error::other("library changed while staging"));
        }
        if recovery::read(data) != self.recovery {
            return Err(io::Error::other("recovery copies changed while staging"));
        }
        let notes = part_of_main_folder(&self.workspace, "jobs", Some(|folders| &folders.jobs)).and_then(|dir| jobs::notes(&dir));
        if notes != self.job_notes || jobs::read(data) != self.jobs || library::markers(data) != self.library.done_once {
            return Err(io::Error::other("job notes, state, runs or seed markers changed while staging"));
        }
        Ok(())
    }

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

fn stamp_tuple(s: Stamp) -> (u64, u64, u64, i128, u32) {
    (s.dev, s.ino, s.size, s.written, s.mode)
}

fn lstat_tuple(m: &std::fs::Metadata) -> (u64, u64, bool, u32) {
    (m.dev(), m.ino(), m.is_symlink(), m.mode() & 0o7777)
}

/// All of a file, if it is the same before and after, also by its name, along with decode-time evidence.
pub(super) fn bytes_with_evidence(path: &Path, links: Links, most: usize) -> (Result<Vec<u8>, Not>, FileEvidence) {
    if is_real(path) {
        return (Err(Not::Readable("outside the test folder".into())), FileEvidence::Unreadable { link: None, target: None });
    }
    let link_before = match path.symlink_metadata() {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return (Err(Not::Missing), FileEvidence::Missing),
        Err(e) => return (Err(Not::from(e)), FileEvidence::Unreadable { link: None, target: None }),
        Ok(lm) => lstat_tuple(&lm),
    };
    let mut file = match read::open(path, links, Of::Deckhand) {
        Ok(file) => file,
        Err(why) => {
            let target = path.metadata().ok().map(|m| stamp_tuple(Stamp::from(&m)));
            return (Err(not(path, why)), FileEvidence::Unreadable { link: Some(link_before), target });
        }
    };
    let stamp = file.stamp();
    let bytes = match file.read_unchanged(most) {
        Ok(bytes) => bytes,
        Err(why) => return (Err(why.into()), FileEvidence::Unreadable { link: Some(link_before), target: Some(stamp_tuple(stamp)) }),
    };
    let now_target = path.metadata().map(|now| Stamp::from(&now));
    let now_link = path.symlink_metadata().ok().map(|lm| lstat_tuple(&lm));
    if now_target.is_ok_and(|now| now == stamp) && now_link == Some(link_before) {
        let hash = digest(&bytes);
        let ev = FileEvidence::Read { link: (link_before.0, link_before.1, link_before.2), stamp: stamp_tuple(stamp), digest: hash };
        (Ok(bytes), ev)
    } else {
        (Err(Not::Unchanged), FileEvidence::Unreadable { link: Some(link_before), target: Some(stamp_tuple(stamp)) })
    }
}

pub(super) fn probe_file(path: &Path, links: Links, most: usize) -> FileEvidence {
    bytes_with_evidence(path, links, most).1
}

pub(super) fn probe_asides(data: &Path) -> DirEvidence {
    if is_real(data) {
        return DirEvidence::Unreadable { entry: None };
    }
    let meta = match data.metadata() {
        Err(e) if e.kind() == io::ErrorKind::NotFound && !data.is_symlink() => return DirEvidence::Missing,
        Err(_) => return DirEvidence::Unreadable { entry: data.symlink_metadata().ok().map(|m| lstat_tuple(&m)) },
        Ok(m) if !m.is_dir() => return DirEvidence::Unreadable { entry: Some(lstat_tuple(&m)) },
        Ok(m) => m,
    };
    let mut at = At::default();
    let Ok(names) = folder_names(data, &mut at) else {
        return DirEvidence::Unreadable { entry: Some(lstat_tuple(&meta)) };
    };
    if !at.lost.is_empty() {
        return DirEvidence::Unreadable { entry: Some(lstat_tuple(&meta)) };
    }
    let mut entries = BTreeMap::new();
    for name in names {
        if workspace::aside_at(&name).is_some() {
            entries.insert(name.clone(), EntryEvidence::File(probe_file(&data.join(&name), workspace::KIND.links, workspace::KIND.most)));
        }
    }
    DirEvidence::Listed { dir: (meta.dev(), meta.ino()), entry: None, entries }
}

pub(super) fn probe_profiles(profiles: &Path) -> DirEvidence {
    if is_real(profiles) {
        return DirEvidence::Unreadable { entry: None };
    }
    let lm = match profiles.symlink_metadata() {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return DirEvidence::Missing,
        Err(_) => return DirEvidence::Unreadable { entry: None },
        Ok(lm) => lm,
    };
    let entry_lstat = lstat_tuple(&lm);
    let m = match profiles.metadata() {
        Ok(m) if m.is_dir() => m,
        _ => return DirEvidence::Unreadable { entry: Some(entry_lstat) },
    };
    let mut at = At::default();
    let Ok(names) = folder_names(profiles, &mut at) else {
        return DirEvidence::Unreadable { entry: Some(entry_lstat) };
    };
    if !at.lost.is_empty() {
        return DirEvidence::Unreadable { entry: Some(entry_lstat) };
    }
    let mut entries = BTreeMap::new();
    for name in names {
        let child = profiles.join(&name);
        let Ok(clm) = child.symlink_metadata() else {
            return DirEvidence::Unreadable { entry: Some(entry_lstat) };
        };
        let target = child.metadata().ok().map(|cm| (cm.dev(), cm.ino(), cm.is_dir()));
        entries.insert(name, EntryEvidence::Profile { link: lstat_tuple(&clm), target });
    }
    DirEvidence::Listed { dir: (m.dev(), m.ino()), entry: Some(entry_lstat), entries }
}

fn json_at_with_evidence<T: Stored>(path: &Path, kind: Kind, at: &mut At) -> (Result<T, Not>, FileEvidence) {
    let (raw, ev) = bytes_with_evidence(path, kind.links, kind.most);
    let parsed = raw.and_then(|bytes| versioned(&bytes, kind.version, at));
    (parsed, ev)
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
