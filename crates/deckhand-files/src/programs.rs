//! Programs, with the files that belong to them, copied into a new folder that is named after what is in it. And links
//! that say which of several such folders is meant.
//!
//! **What is installed is never written over.** A program that runs would change under itself, and macOS would no longer
//! know whose it is. So each copy is made beside the others, and gets its name when it is whole.
//!
//! Only one program at a time may change such a folder of folders: its caller has a lock. What a program that was killed
//! left there has a name of its own ([`tree::is_unfinished`]).

use crate::{
    package::{FileInfo, FileList},
    read::{Links, Of, Opened, Stamp, open},
    tree::{NewFolder, Published, TreeError, TreeLimits, Why, error, walk_on},
    write::{Sync, folder_of, if_it_can, nonce, rename, sync, sync_folder},
};
use rustix::fs::{CWD, RenameFlags, renameat_with};
use sha2::{Digest, Sha256};
use std::{
    ffi::OsStr,
    io::{self, Read, Write},
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};

/// A file or a folder, and where it is in the copy: `a/b`, or nothing for a folder whose contents are the copy.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Part {
    pub from: PathBuf,
    pub to: String,
}

/// Every file of the parts, by its path in the copy. Nothing is kept in memory but that.
pub fn list(parts: &[Part], limits: TreeLimits, of: Of) -> Result<FileList, TreeError> {
    each(parts, limits, of, |path, file| pass(path, file, |_| Ok(())))
}

fn each(parts: &[Part], limits: TreeLimits, of: Of, mut take: impl FnMut(&str, Opened) -> Result<FileInfo, TreeError>) -> Result<FileList, TreeError> {
    let mut left = limits;
    let mut files = vec![];
    for Part { from, to } in parts {
        let mut visit = |path: &str, file: Opened| {
            files.push((path.to_owned(), take(path, file)?));
            Ok(())
        };
        if from.symlink_metadata().is_ok_and(|it| it.is_dir()) {
            walk_on(from, to, &mut left, of, &mut visit)?;
            continue;
        }
        let file = open(from, Links::Refuse, of).map_err(|why| error(to, Why::Read(why)))?;
        let size = file.stamp().size;
        if left.entries == 0 || size > left.file_bytes || size > left.bytes {
            return Err(error(to, if left.entries == 0 { Why::TooMany } else { Why::TooLarge }));
        }
        (left.entries, left.bytes) = (left.entries - 1, left.bytes - size);
        visit(to, file)?;
    }
    FileList::new(files).map_err(|bad| error(&bad.0, Why::Name))
}

/// Reads a file to its end, and gives each piece to `give`.
fn pass(path: &str, file: Opened, mut give: impl FnMut(&[u8]) -> Result<(), TreeError>) -> Result<FileInfo, TreeError> {
    let unread = |why: io::Error| error(path, Why::Read(why.into()));
    let before = file.stamp();
    let file = file.into_file();
    // (one byte more tells that it has grown, and it can't grow past the limits)
    let mut rest = (&file).take(before.size + 1);
    let (mut hash, mut size, mut piece) = (Sha256::new(), 0, vec![0; 256 << 10]);
    loop {
        let count = match rest.read(&mut piece) {
            Err(why) if why.kind() == io::ErrorKind::Interrupted => continue,
            count => count.map_err(unread)?,
        };
        if count == 0 {
            break;
        }
        hash.update(&piece[..count]);
        give(&piece[..count])?;
        size += count as u64;
    }
    if size != before.size || Stamp::from(&file.metadata().map_err(unread)?) != before {
        return Err(error(path, Why::Read(crate::read::ReadError::Changed)));
    }
    Ok(FileInfo { is_executable: before.mode & 0o100 != 0, size, hash: hash.finalize().into() })
}

/// A copy that has no name yet. It goes again unless it is [put in its place](Self::put).
pub struct NewCopy {
    folder: NewFolder,
    files: FileList,
}

/// Copies the parts into a new folder in `parent`, which has to exist. Nobody writes to the files by mistake; the folders
/// can be changed by the user, so they can be removed as any others.
pub fn copy(parts: &[Part], parent: &Path, limits: TreeLimits, of: Of) -> Result<NewCopy, TreeError> {
    let folder = NewFolder::within(parent).map_err(|why| error("", Why::Write(why)))?;
    let files = each(parts, limits, of, |path, file| {
        let unwritten = |why: io::Error| error(path, Why::Write(why));
        let is_executable = file.stamp().mode & 0o100 != 0;
        let mut target = folder.file(path, if is_executable { 0o500 } else { 0o400 }).map_err(unwritten)?;
        let info = pass(path, file, |piece| target.write_all(piece).map_err(unwritten))?;
        if_it_can(sync(&target, Sync::Given)).map_err(unwritten)?;
        Ok(info)
    })?;
    Ok(NewCopy { folder, files })
}

impl NewCopy {
    /// Where it is until it has its place.
    pub fn path(&self) -> PathBuf {
        self.folder.path()
    }

    /// What was read of the parts. [`list`] of [`Self::path`] tells whether the disk gives the same back.
    pub fn files(&self) -> &FileList {
        &self.files
    }

    /// Gives it its name, in one step. A folder that has it already is removed after that. Nothing that is written later
    /// is on the disk before it; [`keep`] is what waits for the disk.
    pub fn put(self, name: &OsStr) -> io::Result<()> {
        const OWNERS: u32 = 0o700;
        if self.folder.is_free(name)? {
            match self.folder.publish(name, OWNERS, Sync::InOrder)? {
                Published::Done => Ok(()),
                Published::Taken => Err(io::ErrorKind::AlreadyExists.into()),
            }
        } else {
            self.folder.replace(name, OWNERS, Sync::InOrder)
        }
    }
}

/// Has the disk write the names in a folder before whatever is written later. Also what somebody changed there who was killed
/// before it did this.
pub fn settle(folder: &Path) -> io::Result<()> {
    if_it_can(sync_folder(folder, Sync::InOrder))
}

/// Makes a folder in `parent` with links in it, by their names and where each one leads. Its own name is new: it begins as
/// that says, and is returned. Nothing that is written later is on the disk before it.
pub fn links(parent: &Path, begins: &str, links: &[(&str, String)]) -> io::Result<String> {
    let name = format!("{begins}{}", nonce());
    let folder = parent.join(&name);
    std::fs::create_dir(&folder)?;
    std::fs::set_permissions(&folder, PermissionsExt::from_mode(0o700))?; // whatever this process was told to take away
    for (name, to) in links {
        std::os::unix::fs::symlink(to, folder.join(name))?;
    }
    settle(&folder)?;
    settle(parent)?;
    Ok(name)
}

/// Makes the link at `path` lead to `to`, in one step: before it the old one is there, or none, and then the new one.
pub fn switch(path: &Path, to: &OsStr) -> io::Result<()> {
    let new = path.with_file_name(format!(".tmp-{}", nonce()));
    std::os::unix::fs::symlink(to, &new)?;
    rename(&new, path).inspect_err(|_| {
        // (else it is found by its name later)
        let _ = std::fs::remove_file(&new);
    })
}

/// Waits until the disk has all the names in a folder, and everything that it was given before. On a Mac that flushes the
/// whole drive for every program, so an operation does it once, at its end.
pub fn keep(folder: &Path) -> io::Result<()> {
    if_it_can(sync_folder(folder, Sync::Kept))
}

/// Removes a folder with all that is in it. From the first moment on nothing has its name, so half of it is never taken
/// for the whole.
pub fn remove(path: &Path) -> io::Result<()> {
    let parent = folder_of(path);
    let aside = format!(".tmp-{}", nonce());
    renameat_with(CWD, path, CWD, parent.join(&aside), RenameFlags::NOREPLACE)?;
    crate::tree::remove_within(parent, |name| name == aside.as_str())
}
