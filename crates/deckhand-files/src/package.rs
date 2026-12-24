//! A plugin's package: a folder that the user approves by its hash, and the read-only copy that runs.
//!
//! The hash covers every file: its path, whether it can be run, its length and its contents. Empty folders and
//! other permissions aren't in it, and not in the copy either, so what runs is exactly what was approved.

use crate::{
    read::{Of, Over, ReadError, is_name},
    tree::{self, NewFolder, Published, TreeError, TreeLimits, Why, error, walk},
    write::{Sync, if_it_can, make_folders, sync, sync_folder},
};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::OsStr,
    fmt,
    io::{self, Write},
    path::{Path, PathBuf},
    str::FromStr,
};

/// What a user approves. Written as 64 hex digits.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub struct PackageHash(pub [u8; 32]);

impl fmt::Display for PackageHash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.iter().try_for_each(|byte| write!(f, "{byte:02x}"))
    }
}

impl FromStr for PackageHash {
    type Err = ();

    fn from_str(text: &str) -> Result<Self, ()> {
        let mut hash = [0; 32];
        if text.len() != 64 || !text.bytes().all(|digit| matches!(digit, b'0'..=b'9' | b'a'..=b'f')) {
            return Err(());
        }
        for (at, byte) in hash.iter_mut().enumerate() {
            *byte = u8::from_str_radix(&text[2 * at..2 * at + 2], 16).map_err(|_| ())?;
        }
        Ok(Self(hash))
    }
}

/// What the hash says of a file.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct FileInfo {
    pub is_executable: bool,
    pub size: u64,
    /// The SHA-256 of its contents.
    pub hash: [u8; 32],
}

/// All files of a package by their paths. It is enough to compute the hash, so a machine that has only some of the
/// files can still check that they belong to it.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct FileList(BTreeMap<String, FileInfo>);

/// A path that no package can have, or one that is there twice.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct BadPath(pub String);

impl fmt::Display for BadPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "a package can't have the path {:?}", self.0)
    }
}

impl std::error::Error for BadPath {}

impl FileList {
    /// A list from another machine, in any order.
    pub fn new(files: impl IntoIterator<Item = (String, FileInfo)>) -> Result<Self, BadPath> {
        let mut list = BTreeMap::new();
        for (path, file) in files {
            let is_good = path.split('/').all(|part| is_name(OsStr::new(part)) && !part.contains('\0'));
            if !is_good || list.contains_key(&path) {
                return Err(BadPath(path));
            }
            list.insert(path, file);
        }
        // a file can't have files below it
        for path in list.keys() {
            if path.match_indices('/').any(|(end, _)| list.contains_key(&path[..end])) {
                return Err(BadPath(path.clone()));
            }
        }
        Ok(Self(list))
    }

    /// In the order of their paths.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &FileInfo)> {
        self.0.iter().map(|(path, file)| (path.as_str(), file))
    }

    pub fn get(&self, path: &str) -> Option<&FileInfo> {
        self.0.get(path)
    }

    pub fn hash(&self) -> PackageHash {
        let mut hash = Sha256::new_with_prefix(b"deckhand-package 1\0");
        for (path, file) in &self.0 {
            // (with its length, no path can run into what follows it)
            hash.update((path.len() as u64).to_le_bytes());
            hash.update(path);
            hash.update([u8::from(file.is_executable)]);
            hash.update(file.size.to_le_bytes());
            hash.update(file.hash);
        }
        PackageHash(hash.finalize().into())
    }
}

/// A package in memory. Its hash, its copy and what the window gets of it are made from the same bytes.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Package {
    list: FileList,
    contents: BTreeMap<String, Vec<u8>>,
}

impl Package {
    /// Reads all of a folder that the user is about to approve.
    pub fn read(folder: &Path, limits: TreeLimits, of: Of) -> Result<Self, TreeError> {
        let mut package = Self::default();
        walk(folder, limits, of, |path, mut file| {
            let stamp = file.stamp();
            // (no more than it had when it was counted)
            let most = usize::try_from(stamp.size).map_err(|_| error(path, Why::TooLarge))?;
            let bytes = file.read(most, Over::Refuse).map_err(|why| error(path, Why::Read(why)))?.bytes;
            let info = FileInfo { is_executable: stamp.mode & 0o100 != 0, size: bytes.len() as u64, hash: Sha256::digest(&bytes).into() };
            package.list.0.insert(path.to_owned(), info);
            package.contents.insert(path.to_owned(), bytes);
            Ok(())
        })?;
        Ok(package)
    }

    pub fn files(&self) -> &FileList {
        &self.list
    }

    pub fn hash(&self) -> PackageHash {
        self.list.hash()
    }

    /// Just enough for this package.
    fn limits(&self) -> TreeLimits {
        let sizes = || self.list.0.values().map(|file| file.size);
        let folders: BTreeSet<_> = self.list.0.keys().flat_map(|path| path.match_indices('/').map(|(end, _)| &path[..end])).collect();
        TreeLimits {
            entries: self.list.0.len() + folders.len(),
            depth: self.list.0.keys().map(|path| path.matches('/').count()).max().unwrap_or(0),
            file_bytes: sizes().max().unwrap_or(0),
            bytes: sizes().sum(),
        }
    }

    pub fn contents(&self, path: &str) -> Option<&[u8]> {
        self.contents.get(path).map(Vec::as_slice)
    }
}

#[derive(Debug)]
pub enum CopyError {
    /// There is a copy, but it isn't what was approved. Nothing may run from it.
    /// [Remove](keep_copies) it, and make it again from a package with the right hash.
    Damaged(PathBuf),
    /// What was written didn't come out as it was approved, so there is no copy: this disk may take two of its
    /// names for one.
    Differs,
    Io(io::Error),
}

impl fmt::Display for CopyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Damaged(path) => write!(f, "{} isn't what was approved", path.display()),
            Self::Differs => f.write_str("the copy isn't what was approved: this disk may take two names of the package for one"),
            Self::Io(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for CopyError {}

impl From<io::Error> for CopyError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

/// The permissions of a copy's folders: nobody changes it by mistake.
const SEALED: u32 = 0o500;

/// `<packages>/<id>/<hash>`, where the copy of a package is.
pub fn copy_path(packages: &Path, id: &str, hash: PackageHash) -> PathBuf {
    packages.join(id).join(hash.to_string())
}

/// Makes the read-only copy of a package, unless it is there, and says where it is. It is whole when this returns,
/// and the disk has it, if it can promise that: so an approval that is written after it has its copy. Several cores may
/// make the same one.
pub fn make_copy(packages: &Path, id: &str, package: &Package) -> Result<PathBuf, CopyError> {
    make_copy_with(packages, id, package, &mut |_, _| {})
}

/// Where a copy that is being made stands, for the tests.
#[derive(Clone, Copy, PartialEq, Eq)]
enum At {
    /// All is in this folder, and nothing was looked at yet.
    Written,
    /// Another core was faster, and its copy is there.
    Taken,
}

fn make_copy_with(packages: &Path, id: &str, package: &Package, at: &mut dyn FnMut(At, &Path)) -> Result<PathBuf, CopyError> {
    if !is_name(OsStr::new(id)) {
        return Err(io::Error::from(io::ErrorKind::InvalidInput).into());
    }
    let hash = package.hash();
    let path = copy_path(packages, id, hash);
    let parent = packages.join(id);
    for has_tried_twice in [false, false, true] {
        if read_copy(packages, id, hash, package.limits())?.is_some() {
            // (whoever made it may have been stopped right before this, or not have come to it yet)
            tree::set_mode(&path, SEALED)?;
            if_it_can(sync_folder(&parent, Sync::Kept))?;
            return Ok(path);
        }
        if has_tried_twice {
            break;
        }
        make_folders(&parent, Some(Sync::Given))?;
        let folder = NewFolder::within(&parent)?;
        for (name, bytes) in &package.contents {
            let is_executable = package.list.0[name].is_executable;
            let mut file = folder.file(name, if is_executable { 0o500 } else { 0o400 })?;
            file.write_all(bytes)?;
            if_it_can(sync(&file, Sync::Given))?;
        }
        at(At::Written, &folder.path());
        if !Package::read(&folder.path(), package.limits(), Of::Copy).is_ok_and(|copy| copy.hash() == hash) {
            return Err(CopyError::Differs);
        }
        match folder.publish(OsStr::new(&hash.to_string()), SEALED, Sync::Kept)? {
            Published::Done => return Ok(path),
            Published::Taken => at(At::Taken, &path),
        }
    }
    Err(io::Error::other("another program makes the copy and removes it again").into())
}

/// Reads the copy of a package to run it or to show its panel. `None` if there is none. What this gives is what was
/// approved: a copy that was changed is an error.
pub fn read_copy(packages: &Path, id: &str, hash: PackageHash, limits: TreeLimits) -> Result<Option<Package>, CopyError> {
    if !is_name(OsStr::new(id)) {
        return Err(io::Error::from(io::ErrorKind::InvalidInput).into());
    }
    let path = copy_path(packages, id, hash);
    match Package::read(&path, limits, Of::Copy) {
        Ok(package) if package.hash() == hash => Ok(Some(package)),
        Err(TreeError { path, why: Why::Read(ReadError::Missing) }) if path.is_empty() => Ok(None),
        Err(TreeError { why: Why::Read(ReadError::Io(error)), .. }) => Err(error.into()),
        _ => Err(CopyError::Damaged(path)),
    }
}

/// Removes all copies of a plugin but these, and what a copy that was cut short has left.
pub fn keep_copies(packages: &Path, id: &str, keep: &[PackageHash]) -> io::Result<()> {
    if !is_name(OsStr::new(id)) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let keep: Vec<String> = keep.iter().map(PackageHash::to_string).collect();
    tree::remove_within(&packages.join(id), |name| !keep.iter().any(|hash| name == hash.as_str()))
}

#[cfg(test)]
mod tests;
