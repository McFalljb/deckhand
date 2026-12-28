//! Probe without creating anything. After consent keep both locks in each distinct data folder.

use std::collections::BTreeMap;
use std::fs::{File, OpenOptions, TryLockError};
use std::io;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use super::{Places, safe};

pub(super) type Id = (u64, u64);
pub(super) const LOCKS: [&str; 2] = ["core.lock", "instance.lock"];

pub(super) fn id(path: &Path) -> io::Result<Option<Id>> {
    safe(path);
    match path.symlink_metadata() {
        Ok(m) if m.is_symlink() => Err(io::Error::other(format!("unexpected link at {}", path.display()))),
        Ok(m) => Ok(Some((m.dev(), m.ino()))),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

pub(super) fn folders(places: &[Places; 2]) -> io::Result<BTreeMap<PathBuf, Option<Id>>> {
    let mut found = BTreeMap::new();
    for place in places {
        let path = &place.folders.data;
        safe(path);
        let number = match path.metadata() {
            Ok(m) if m.is_dir() => Some((m.dev(), m.ino())),
            Err(e) if e.kind() == io::ErrorKind::NotFound && !path.is_symlink() => None,
            _ => return Err(io::Error::other(format!("cannot identify data folder {}", path.display()))),
        };
        found.insert(path.clone(), number);
    }
    Ok(found)
}

fn exclusive(file: &File) -> io::Result<bool> {
    match file.try_lock() {
        Ok(()) => Ok(true),
        Err(TryLockError::WouldBlock) => Ok(false),
        Err(TryLockError::Error(e)) => Err(e),
    }
}

fn open(path: &Path, create: bool) -> io::Result<Option<File>> {
    safe(path);
    let file = OpenOptions::new().read(true).write(create).create(create).mode(0o600).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(path);
    match file {
        Err(e) if !create && e.kind() == io::ErrorKind::NotFound => Ok(None),
        Ok(file) if file.metadata()?.is_file() => Ok(Some(file)),
        Ok(_) => Err(io::Error::other("lock is not a file")),
        Err(e) => Err(e),
    }
}

pub(super) fn busy(path: &Path) -> io::Result<bool> {
    match open(path, false)? {
        Some(file) => Ok(!exclusive(&file)?),
        None => Ok(false),
    }
}

/// Match the holder's open descriptions by inode, never by order or by a caller's claim.
/// Taking the exclusive lock again on the same description doesn't release it.
pub(super) fn inherited(places: &[Places; 2], files: &[File]) -> io::Result<BTreeMap<PathBuf, File>> {
    let mut found = BTreeMap::new();
    for file in files {
        let path = places.iter().map(|p| p.folders.data.join(LOCKS[1])).find(|path| deckhand_os::lock::is_at(file, path));
        let Some(path) = path else { return Err(io::Error::other("unexpected holder lock")) };
        if !file.metadata()?.is_file() || !deckhand_os::lock::is_ours(file) || found.insert(path.canonicalize()?, file.try_clone()?).is_some() {
            return Err(io::Error::other("invalid holder lock"));
        }
    }
    Ok(found)
}

/// Dropping this releases the exclusion. Keep it through the last core/holder handoff.
pub struct Locks {
    roots: BTreeMap<PathBuf, Option<Id>>,
    files: BTreeMap<PathBuf, File>,
}

impl Locks {
    pub(super) fn serialize(places: &[Places; 2]) -> io::Result<Self> {
        let mut this = Self { roots: folders(places)?, files: BTreeMap::new() };
        let mut seen = vec![];
        for place in places {
            let root = &place.folders.data;
            let Some(number) = this.roots[root] else { continue };
            if seen.contains(&number) {
                continue;
            }
            seen.push(number);
            let real = root.canonicalize()?;
            for dir in [real.clone(), real.join("v2")] {
                if id(&dir)?.is_none() {
                    continue;
                }
                let file = OpenOptions::new().read(true).custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW).open(&dir)?;
                if !exclusive(&file)? {
                    return Err(io::Error::other("a switch or v2 core is already running"));
                }
                this.files.insert(dir, file);
            }
        }
        this.verify(places)?;
        Ok(this)
    }

    pub(super) fn root_id(&self, data: &Path) -> Option<Id> {
        self.roots.get(data).copied().flatten()
    }

    pub(super) fn verify(&self, places: &[Places; 2]) -> io::Result<()> {
        if self.roots != folders(places)? {
            return Err(io::Error::other("a data folder changed"));
        }
        for (path, file) in &self.files {
            let m = file.metadata()?;
            if id(path)? != Some((m.dev(), m.ino())) {
                return Err(io::Error::other(format!("replaced: {}", path.display())));
            }
        }
        Ok(())
    }

    pub(super) fn take(&mut self, places: &[Places; 2], name: &str) -> io::Result<()> {
        self.verify(places)?;
        for (root, number) in &self.roots {
            if number.is_none() {
                continue;
            }
            let path = root.canonicalize()?.join(name);
            if self.files.contains_key(&path) {
                continue;
            }
            let file = open(&path, true)?.ok_or_else(|| io::Error::other("lost lock"))?;
            if !exclusive(&file)? {
                return Err(io::Error::other(format!("still running: {}", path.display())));
            }
            self.files.insert(path, file);
        }
        self.verify(places)
    }

    pub(super) fn moved(&mut self, from: &Path, to: &Path) {
        if let Some(file) = self.files.remove(from) {
            self.files.insert(to.into(), file);
        }
    }

    pub(super) fn inherit(&mut self, places: &[Places; 2], files: &[File]) -> io::Result<()> {
        self.files.extend(inherited(places, files)?);
        self.verify(places)
    }

    pub(super) fn take_core_lock(&mut self, data: &Path) -> io::Result<File> {
        self.files.remove(&data.canonicalize()?.join("v2")).ok_or_else(|| io::Error::other("missing v2 lock"))
    }

    /// Pass these same open descriptions on, without re-opening or downgrading them.
    pub fn instance_files(&self) -> impl Iterator<Item = &File> {
        self.files.iter().filter(|(p, _)| p.ends_with(LOCKS[1])).map(|(_, f)| f)
    }
}
