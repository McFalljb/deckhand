//! A folder with all that is in it: reading one that may hold anything, and making one in a single step.
//!
//! Only regular files and folders count. One link, pipe or device in it, or one file too many, and the whole folder
//! is refused, by the name of what is wrong. Each name is opened within the folder that is already open, so nothing
//! can lead out of it, not even a link that takes a folder's place meanwhile.

use crate::{
    read::{self, Links, Of, Opened, ReadError, Stamp, is_name},
    write::{Moved, Sync, if_it_can, is_litter, moved, nonce, sync, sync_folder},
};
use rustix::{
    fs::{AtFlags, CWD, Dir, FileType, Mode, OFlags, RenameFlags},
    io::Errno,
};
use std::{
    ffi::{OsStr, OsString},
    fmt,
    io::{self, Read},
    os::{
        fd::{AsFd, BorrowedFd, OwnedFd},
        unix::ffi::OsStrExt,
    },
    path::{Path, PathBuf},
};

/// How much a folder may hold.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct TreeLimits {
    /// Files and folders.
    pub entries: usize,
    /// Folders within folders.
    pub depth: usize,
    /// Of one file.
    pub file_bytes: u64,
    /// Of all files.
    pub bytes: u64,
}

/// Why a folder is refused, and because of what in it.
#[derive(Debug)]
pub struct TreeError {
    /// Its path within the folder, empty for the folder itself.
    pub path: String,
    pub why: Why,
}

#[derive(Debug)]
pub enum Why {
    Link,
    /// A pipe, a socket or a device.
    Special,
    /// Its name isn't text.
    Name,
    TooMany,
    TooDeep,
    TooLarge,
    /// It isn't a file that may be read.
    Read(ReadError),
    /// The new folder can't be written.
    Write(io::Error),
}

impl fmt::Display for TreeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: ", if self.path.is_empty() { "the folder" } else { &self.path })?;
        match &self.why {
            Why::Link => f.write_str("symbolic links aren't allowed"),
            Why::Special => f.write_str("only files and folders are allowed"),
            Why::Name => f.write_str("its name isn't text"),
            Why::TooMany => f.write_str("too many files"),
            Why::TooDeep => f.write_str("too many folders within folders"),
            Why::TooLarge => f.write_str("too large"),
            Why::Read(error) => error.fmt(f),
            Why::Write(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for TreeError {}

pub(crate) fn error(path: &str, why: Why) -> TreeError {
    let why = match why {
        Why::Read(ReadError::Link) => Why::Link,
        Why::Read(ReadError::NotAFile) => Why::Special,
        why => why,
    };
    TreeError { path: path.to_owned(), why }
}

fn unread(path: &str) -> impl Fn(Errno) -> TreeError {
    move |errno| error(path, Why::Read(errno.into()))
}

const FOLDER: OFlags = OFlags::RDONLY.union(OFlags::DIRECTORY).union(OFlags::NOFOLLOW).union(OFlags::CLOEXEC);

/// Opens a folder that isn't a link, by a path or by a name in an open one.
fn open_folder(within: BorrowedFd, name: &OsStr) -> rustix::io::Result<OwnedFd> {
    open_folder_as(within, name, FOLDER)
}
pub(crate) fn open_folder_as(within: BorrowedFd, name: &OsStr, how: OFlags) -> rustix::io::Result<OwnedFd> {
    rustix::fs::openat(within, name, how | OFlags::NOFOLLOW, Mode::empty()).map_err(|error| {
        // (with these flags a link is "no folder" on Linux)
        let is_link = || rustix::fs::statat(within, name, AtFlags::SYMLINK_NOFOLLOW).is_ok_and(|it| FileType::from_raw_mode(it.st_mode) == FileType::Symlink);
        if error == Errno::NOTDIR && is_link() { Errno::LOOP } else { error }
    })
}

/// Has the user open and change a folder of theirs, whatever the process that made it was told to take away from new ones. Never
/// what a link leads to that has taken its place.
#[cfg(target_vendor = "apple")]
pub(crate) fn unlock(within: BorrowedFd, name: &OsStr) -> rustix::io::Result<()> {
    rustix::fs::chmodat(within, name, Mode::RWXU, AtFlags::SYMLINK_NOFOLLOW)
}
/// (Linux can't say that by name before 6.6)
#[cfg(not(target_vendor = "apple"))]
pub(crate) fn unlock(within: BorrowedFd, name: &OsStr) -> rustix::io::Result<()> {
    use std::os::fd::AsRawFd;
    let folder = open_folder_as(within, name, OFlags::PATH | OFlags::DIRECTORY | OFlags::CLOEXEC)?;
    rustix::fs::chmodat(CWD, format!("/proc/self/fd/{}", folder.as_raw_fd()), Mode::RWXU, AtFlags::empty())
}

/// The names in an open folder, sorted, or `None` if there are more than `most`.
fn names(folder: BorrowedFd, most: usize) -> rustix::io::Result<Option<Vec<OsString>>> {
    let mut names = Vec::new();
    for entry in Dir::read_from(folder)? {
        let name = OsStr::from_bytes(entry?.file_name().to_bytes()).to_owned();
        if is_name(&name) {
            if names.len() == most {
                return Ok(None);
            }
            names.push(name);
        }
    }
    names.sort();
    Ok(Some(names))
}

/// Gives each file below `root` to `visit`, with its path, in order. `root` itself may not be a link.
pub fn walk(root: &Path, limits: TreeLimits, of: Of, mut visit: impl FnMut(&str, Opened) -> Result<(), TreeError>) -> Result<(), TreeError> {
    let mut left = limits;
    walk_on(root, "", &mut left, of, &mut visit)
}

/// [`walk`] for one of several folders, which share what is `left`. All paths begin with `within`.
pub(crate) fn walk_on(root: &Path, within: &str, left: &mut TreeLimits, of: Of, visit: &mut dyn FnMut(&str, Opened) -> Result<(), TreeError>) -> Result<(), TreeError> {
    let folder = open_folder(CWD, root.as_os_str()).map_err(unread(within))?;
    walk_in(folder.as_fd(), within, left, of, visit)
}

fn walk_in(folder: BorrowedFd, path: &str, left: &mut TreeLimits, of: Of, visit: &mut dyn FnMut(&str, Opened) -> Result<(), TreeError>) -> Result<(), TreeError> {
    let names = names(folder, left.entries).map_err(unread(path))?.ok_or_else(|| error(path, Why::TooMany))?;
    left.entries -= names.len();
    for name in names {
        let shown = if path.is_empty() { name.to_string_lossy().into_owned() } else { format!("{path}/{}", name.to_string_lossy()) };
        if name.to_str().is_none() {
            return Err(error(&shown, Why::Name));
        }
        let about = rustix::fs::statat(folder, &name, AtFlags::SYMLINK_NOFOLLOW).map_err(unread(&shown))?;
        match FileType::from_raw_mode(about.st_mode) {
            FileType::Directory => {
                left.depth = left.depth.checked_sub(1).ok_or_else(|| error(&shown, Why::TooDeep))?;
                let inner = open_folder(folder, &name).map_err(unread(&shown))?;
                walk_in(inner.as_fd(), &shown, left, of, visit)?;
                left.depth += 1;
            }
            FileType::Symlink => return Err(error(&shown, Why::Link)),
            FileType::RegularFile => {
                let file = read::open_in(folder, &name, Links::Refuse, of).map_err(|why| error(&shown, Why::Read(why)))?;
                let size = file.stamp().size;
                if size > left.file_bytes || size > left.bytes {
                    return Err(error(&shown, Why::TooLarge));
                }
                left.bytes -= size;
                visit(&shown, file)?;
            }
            _ => return Err(error(&shown, Why::Special)),
        }
    }
    Ok(())
}

/// A folder that is being made, under a name of its own. It goes again unless it is [put in place](Self::publish).
pub(crate) struct NewFolder {
    parent: OwnedFd,
    /// Where `parent` is, to sync and to say.
    parent_path: PathBuf,
    name: OsString,
    folder: OwnedFd,
    is_published: bool,
}

/// What became of a new folder.
pub(crate) enum Published {
    Done,
    /// Something has its name, and stays.
    Taken,
}

impl NewFolder {
    /// `parent` has to exist and may not be a link.
    pub fn within(parent: &Path) -> io::Result<Self> {
        let parent_path = parent.to_owned();
        let parent = open_folder(CWD, parent.as_os_str())?;
        let name = OsString::from(format!(".tmp-{}", nonce()));
        rustix::fs::mkdirat(&parent, &name, Mode::RWXU)?;
        unlock(parent.as_fd(), &name)?;
        let folder = open_folder(parent.as_fd(), &name)?;
        Ok(Self { parent, parent_path, name, folder, is_published: false })
    }

    pub fn path(&self) -> PathBuf {
        self.parent_path.join(&self.name)
    }

    /// Makes a file at `path`, and the folders above it.
    pub fn file(&self, path: &str, mode: u32) -> io::Result<std::fs::File> {
        let (above, name) = path.rsplit_once('/').unwrap_or(("", path));
        let mut folder = self.folder.try_clone()?;
        for part in above.split('/').filter(|part| !part.is_empty()) {
            if !is_name(OsStr::new(part)) {
                return Err(io::ErrorKind::InvalidInput.into());
            }
            match rustix::fs::mkdirat(&folder, part, Mode::RWXU) {
                Err(Errno::EXIST) => {}
                made => made.and_then(|()| unlock(folder.as_fd(), OsStr::new(part)))?,
            }
            folder = open_folder(folder.as_fd(), OsStr::new(part))?;
        }
        if !is_name(OsStr::new(name)) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let flags = OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        let mode = crate::write::permissions(mode);
        let file = rustix::fs::openat(&folder, name, flags, mode)?;
        rustix::fs::fchmod(&file, mode)?;
        Ok(file.into())
    }

    /// Gives all folders in it the permissions `mode`, and gives it its name if that is free. The disk has all that is
    /// in it before the name, and the name as `last` says when this returns. Whoever wrote the files has given them to
    /// the disk.
    ///
    /// Its own permissions come last: macOS 15 doesn't rename a folder that its owner can't write to. After a crash
    /// between the two it is whole, has its name, and only lacks them ([`set_mode`]).
    pub fn publish(self, name: &OsStr, mode: u32, last: Sync) -> io::Result<Published> {
        self.name_it(name, mode, last, RenameFlags::NOREPLACE)
    }

    /// [`Self::publish`] in the place of a folder that has the name. That one is removed.
    pub fn replace(self, name: &OsStr, mode: u32, last: Sync) -> io::Result<()> {
        match self.name_it(name, mode, last, RenameFlags::EXCHANGE)? {
            Published::Done => Ok(()),
            Published::Taken => unreachable!("an exchange asks for something in its place"),
        }
    }

    /// Whether nothing has this name yet.
    pub fn is_free(&self, name: &OsStr) -> io::Result<bool> {
        match rustix::fs::statat(&self.parent, name, AtFlags::SYMLINK_NOFOLLOW) {
            Err(Errno::NOENT) => Ok(true),
            there => Ok(there.map(|_| false)?),
        }
    }

    fn name_it(mut self, name: &OsStr, mode: u32, last: Sync, how: RenameFlags) -> io::Result<Published> {
        seal_inner(self.folder.as_fd(), mode)?;
        if_it_can(sync(&self.folder.try_clone()?.into(), Sync::InOrder))?;
        let own = Mode::from_raw_mode(rustix::fs::fstat(&self.folder)?.st_mode);
        assert!(own.contains(Mode::WUSR), "a folder that is renamed can be written to by its owner");
        match moved(rustix::fs::renameat_with(&self.parent, &self.name, &self.parent, name, how)) {
            Moved::Done => {
                if how == RenameFlags::NOREPLACE {
                    self.name = name.to_owned(); // else the other one has our old name now, and goes with us
                }
                rustix::fs::fchmod(&self.folder, crate::write::permissions(mode))?;
                if_it_can(sync_folder(&self.parent_path, last))?;
                self.is_published = how == RenameFlags::NOREPLACE;
                Ok(Published::Done)
            }
            Moved::Taken => Ok(Published::Taken),
            Moved::Failed(error) => Err(error),
            Moved::OtherDisk | Moved::Unsupported => Err(io::ErrorKind::Unsupported.into()),
        }
    }
}

/// Sets the permissions of a folder that isn't a link.
pub(crate) fn set_mode(folder: &Path, mode: u32) -> io::Result<()> {
    Ok(rustix::fs::fchmod(open_folder(CWD, folder.as_os_str())?, crate::write::permissions(mode))?)
}

/// Sets the permissions of all folders in a folder and gives the disk their names, the innermost first.
fn seal_inner(folder: BorrowedFd, mode: u32) -> io::Result<()> {
    for name in names(folder, usize::MAX)?.unwrap_or_default() {
        if FileType::from_raw_mode(rustix::fs::statat(folder, &name, AtFlags::SYMLINK_NOFOLLOW)?.st_mode) == FileType::Directory {
            let inner = open_folder(folder, &name)?;
            seal_inner(inner.as_fd(), mode)?;
            rustix::fs::fchmod(&inner, crate::write::permissions(mode))?;
            if_it_can(sync(&inner.into(), Sync::Given))?;
        }
    }
    Ok(())
}

impl Drop for NewFolder {
    fn drop(&mut self) {
        if !self.is_published {
            // (litter with a name of its own; nothing uses it)
            let _ = remove_in(self.parent.as_fd(), &self.name);
        }
    }
}

/// What [`copy_out`] copied.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct CopiedOut {
    pub files: usize,
    pub bytes: u64,
}

/// Copies a folder that a guest can write to, to the new folder `name` in `parent`: all of it or nothing. A link, a
/// second name of a file elsewhere, another user's file or anything that isn't a file refuses the whole folder.
/// Nothing in the copy can be run, and only the user can read it. `name` may not be taken.
pub fn copy_out(from: &Path, parent: &Path, name: &OsStr, limits: TreeLimits) -> Result<CopiedOut, TreeError> {
    let unwritten = |path: &str| {
        let path = path.to_owned();
        move |why: io::Error| error(&path, Why::Write(why))
    };
    if !is_name(name) {
        return Err(unwritten("")(io::ErrorKind::InvalidInput.into()));
    }
    let new = NewFolder::within(parent).map_err(unwritten(""))?;
    let mut copied = CopiedOut::default();
    walk(from, limits, Of::Copy, |path, file| {
        let before = file.stamp();
        let source = file.into_file();
        let mut target = new.file(path, 0o600).map_err(unwritten(path))?;
        // (one byte more tells that it has grown, and it can't grow past the limits)
        let count = io::copy(&mut (&source).take(before.size + 1), &mut target).map_err(unwritten(path))?;
        let after = source.metadata().map_err(|why| error(path, Why::Read(why.into())))?;
        if count != before.size || Stamp::from(&after) != before {
            return Err(error(path, Why::Read(ReadError::Changed)));
        }
        if_it_can(sync(&target, Sync::Given)).map_err(unwritten(path))?;
        copied.files += 1;
        copied.bytes += count;
        Ok(())
    })?;
    match new.publish(name, 0o700, Sync::Kept).map_err(unwritten(""))? {
        Published::Done => Ok(copied),
        Published::Taken => Err(unwritten("")(io::ErrorKind::AlreadyExists.into())),
    }
}

/// Whether a name is what a folder, a link or a file has while it is being made here.
pub fn is_unfinished(name: &OsStr) -> bool {
    name.to_str().is_some_and(is_litter)
}

/// Removes what `is_wanted` chooses in a folder, by its name, with all that is in it, read-only folders too. The
/// folder itself may not be a link, and what a link in it leads to stays.
pub fn remove_within(folder: &Path, is_wanted: impl Fn(&OsStr) -> bool) -> io::Result<()> {
    let folder = match open_folder(CWD, folder.as_os_str()) {
        Err(Errno::NOENT) => return Ok(()),
        folder => folder?,
    };
    for name in names(folder.as_fd(), usize::MAX)?.unwrap_or_default() {
        if is_wanted(&name) {
            remove_in(folder.as_fd(), &name)?;
        }
    }
    Ok(())
}

fn remove_in(parent: BorrowedFd, name: &OsStr) -> io::Result<()> {
    let about = match rustix::fs::statat(parent, name, AtFlags::SYMLINK_NOFOLLOW) {
        Err(Errno::NOENT) => return Ok(()),
        about => about?,
    };
    if FileType::from_raw_mode(about.st_mode) != FileType::Directory {
        return Ok(rustix::fs::unlinkat(parent, name, AtFlags::empty())?);
    }
    let folder = match open_folder(parent, name) {
        Err(Errno::ACCESS) => unlock(parent, name).and_then(|()| open_folder(parent, name)),
        folder => folder,
    }?;
    rustix::fs::fchmod(&folder, Mode::RWXU)?;
    for inner in names(folder.as_fd(), usize::MAX)?.unwrap_or_default() {
        remove_in(folder.as_fd(), &inner)?;
    }
    Ok(rustix::fs::unlinkat(parent, name, AtFlags::REMOVEDIR)?)
}
