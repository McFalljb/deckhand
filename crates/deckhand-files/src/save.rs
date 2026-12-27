//! Saving a file of the user's, which other programs write too.
//!
//! The new text goes to a temporary file beside the target. It is *swapped* in, never renamed over: what comes
//! out is looked at, and goes back if another program saved there in the meantime. So a save replaces only the
//! text it was told to replace ([`look`]), and what another program wrote is there afterwards.
//!
//! Two things no save by rename can see. On a disk that can't swap, what is written between the last look and
//! the rename is lost (over a file that is there: for a new one see [`rename_new`]). So is what a program writes
//! through a handle it opened before the save: it has the old file open.

use std::{
    ffi::{OsStr, OsString},
    fs::{File, Metadata},
    io::{self, Write},
    os::unix::{ffi::OsStrExt, fs::MetadataExt},
    path::{Path, PathBuf},
};

use rustix::fs::{AtFlags, CWD};
use sha2::{Digest, Sha256};

use crate::{
    acts::Id,
    credentials::Credentials,
    read::{Links, Of, ReadError, Stamp, open},
    system::id,
    write::{
        Kept, Moved, Number, Sync, Temporary, folder_of, is_nonce, may_write, mode_for_group, name_beside, nonce, number, permissions, promised, rename as rename_over, rename_new, swap, sync,
        sync_folder,
    },
};

/// What a path holds, as it was before its text was read: a change since shows.
#[derive(Clone, Copy, Debug)]
struct Version {
    stamp: Stamp,
    gid: u32,
    /// When anything about it changed. No program can put it back.
    changed: (i64, i64),
    hash: [u8; 32],
}

/// How [`save`] chooses permissions for the written file.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Policy {
    /// A new file takes the caller's mode (narrowed by umask); replacing an existing file keeps its permissions.
    Keep,
    /// Always writes the new or replacement temporary file with exact `0o600`, never modifying the replaced inode.
    Private,
}

/// What was at a path when it was read, and the only thing that a save of it replaces.
#[derive(Debug)]
pub struct Found {
    path: PathBuf,
    version: Option<Version>,
    text: Vec<u8>,
    most: usize,
    /// The folder that it has to be in.
    within: Option<Id>,
    policy: Policy,
}

impl Found {
    /// It is replaced only in this very folder. For whoever has looked at that before: a folder on the way can have become a link since, and
    /// then the path leads to another file.
    pub fn within(self, folder: Option<Id>) -> Self {
        Self { within: folder, ..self }
    }
    /// Sets the permission policy for the replacement temporary file.
    pub fn policy(self, policy: Policy) -> Self {
        Self { policy, ..self }
    }
    /// SHA-256 of the text. `None`: there is no file.
    pub fn hash(&self) -> Option<[u8; 32]> {
        self.version.map(|version| version.hash)
    }

    pub fn stamp(&self) -> Option<Stamp> {
        self.version.map(|version| version.stamp)
    }

    pub fn text(&self) -> &[u8] {
        &self.text
    }
}

/// Reads the file at `path`, to edit it or to save over it. `path` is where the file is, not a link to it.
pub fn look(path: &Path, credentials: &Credentials, most: usize) -> Result<Found, ReadError> {
    let mut found = Found { path: path.into(), version: None, text: Vec::new(), most, within: None, policy: Policy::Keep };
    let mut file = match open(path, Links::Refuse, Of::Anyone(credentials)) {
        Err(ReadError::Missing) => return Ok(found),
        file => file?,
    };
    let about = path.symlink_metadata()?;
    if Stamp::from(&about) != file.stamp() {
        return Err(ReadError::Changed);
    }
    found.text = file.read_unchanged(most)?;
    found.version = Some(version(&about, hash_of(&found.text)));
    Ok(found)
}

/// How a save ended.
#[derive(Debug)]
pub enum Saved {
    /// The text is in the file, and survives a power cut.
    Saved(Stamp),
    /// The text is in the file, but the disk couldn't be made to keep it, or can't promise it. After a power cut the
    /// file may be the old one or empty: keep what the text can be restored from.
    NotKept(Stamp, io::Error),
    /// It isn't, and the file is as it was, or as another program made it. Read it again before the next try,
    /// and don't go by its size and time: another program may have put those back.
    Untouched(Why),
    /// It isn't, and another version of the file is at this path now. The user has to be told its name. An error: the
    /// disk couldn't be made to keep it, or can't promise it.
    KeptBeside(PathBuf, io::Result<()>),
}

#[derive(Debug)]
pub enum Why {
    /// It isn't what was looked at any more.
    Changed,
    /// The user may not write to it.
    ReadOnly,
    /// The new text is larger than what [`look`] may read.
    TooLarge,
    Failed(io::Error),
}

impl From<io::Error> for Saved {
    fn from(error: io::Error) -> Self {
        Self::Untouched(Why::Failed(error))
    }
}

/// Puts `text` in place of what was found. If nothing was there, the file is made with `mode`, which the umask
/// narrows; else it keeps its permissions.
pub fn save(found: Found, text: &[u8], mode: u32) -> Saved {
    save_on(&mut RealDisk, found, text, mode)
}

/// Where a save stands when another program can act.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum Step {
    /// What is there is what was found. Nothing is written yet.
    Looked,
    /// Ours is written beside it, and goes to the disk.
    Syncing,
    Written,
    /// Looked again, right before the swap or rename.
    Again,
    /// Ours is in place, and what was there is beside it.
    Swapped,
    /// What was there is another program's, and is about to go back.
    Other,
    Back,
}

/// What a save needs of a disk. The tests have one that another program works on too.
trait Disk {
    fn step(&mut self, _: Step) {}
    fn swap(&self, a: &Path, b: &Path) -> bool {
        swap(a, b)
    }
    fn rename_new(&self, from: &Path, to: &Path) -> Moved {
        rename_new(from, to)
    }
    fn sync(&self, file: &File) -> io::Result<()> {
        sync(file, Sync::InOrder)
    }
    /// Waits until the disk has all that was written, and the names in `folder`.
    fn keep(&self, folder: &Path) -> io::Result<()> {
        sync_folder(folder, Sync::Kept)
    }
}

struct RealDisk;
impl Disk for RealDisk {}

fn save_on(disk: &mut impl Disk, found: Found, text: &[u8], mode: u32) -> Saved {
    let target = &*found.path;
    disk.step(Step::Looked);
    if text.len() > found.most {
        return Saved::Untouched(Why::TooLarge);
    }
    if found.version.is_some() && target.symlink_metadata().is_ok_and(|file| file.is_file()) && !may_write(target) {
        return Saved::Untouched(Why::ReadOnly);
    }
    let new_mode = if found.policy == Policy::Private || found.version.is_some() { 0o600 } else { mode };
    let mut temporary = match Temporary::beside(target, new_mode, START, &format!("{MIDDLE}{}{END}", nonce())) {
        Ok(temporary) => temporary,
        Err(error) => return error.into(),
    };
    let (ours, kept) = match write(disk, &mut temporary.file, &found, text) {
        Ok(written) => written,
        Err(error) => return error.into(),
    };
    match commit(disk, &temporary.path, &found, ours) {
        End::Untouched(why) => Saved::Untouched(why),
        End::KeptBeside => {
            temporary.goes = None;
            Saved::KeptBeside(temporary.path.clone(), keep_beside(disk, &temporary.path))
        }
        End::Saved(old) => {
            temporary.goes = old;
            // (this one covers the text too, which is on the disk before its name)
            let named = disk.keep(folder_of(target));
            match kept.and(named) {
                Ok(()) => Saved::Saved(ours.stamp),
                Err(error) => Saved::NotKept(ours.stamp, error),
            }
        }
    }
}

const START: &str = ".";
const MIDDLE: &str = ".deckhand-";
const END: &str = ".tmp";

/// What saves of this file have left beside it that were cut short, by a kill or a power cut. One of them can be the only copy of what
/// another program had written, so they never count as litter. The others are the text that was being saved, whole or not, or the one
/// before it. Whoever looks for what was lost reads them all. (One of a save that is still going on is among them.)
///
/// `path` is the file itself, not a link to it. In a folder that can't be read there seem to be none.
pub fn left_beside(path: &Path) -> Vec<PathBuf> {
    let is_one = |its: &OsStr| path.file_name().is_some_and(|name| is_left_of(name, its));
    let mut left: Vec<_> = std::fs::read_dir(folder_of(path)).into_iter().flatten().flatten().filter(|entry| is_one(&entry.file_name())).map(|entry| entry.path()).collect();
    left.sort();
    left
}
/// Whether a save of a file with this name left something with that one.
pub fn is_left_of(name: &OsStr, its: &OsStr) -> bool {
    let end = its.as_bytes().last_chunk::<{ MIDDLE.len() + 16 + END.len() }>().and_then(|end| str::from_utf8(end).ok());
    let is_end = |end: &str| end.strip_prefix(MIDDLE).and_then(|end| end.strip_suffix(END)).is_some_and(|number| is_nonce(number.as_bytes()));
    end.is_some_and(|end| is_end(end) && name_beside(name, START, end) == its)
}
/// All of those come after this in the order of the names, and right after it: for whoever goes through a folder by its names.
pub fn before_left_of(name: &OsStr) -> OsString {
    name_beside(name, START, &format!("{MIDDLE}{}{END}", "0".repeat(16)))
}

/// Has the disk keep what was put at `beside`. Its own program may not have waited for the text.
fn keep_beside(disk: &impl Disk, beside: &Path) -> io::Result<()> {
    let text = match open(beside, Links::Refuse, Of::SignIn) {
        Ok(file) => disk.sync(&file.into_file()),
        Err(ReadError::Link | ReadError::NotAFile) => Ok(()), // nothing but a name
        Err(ReadError::Io(error)) => Err(error),
        Err(error) => Err(io::Error::other(error)),
    };
    let named = disk.keep(folder_of(beside));
    text.and(named)
}

fn write(disk: &mut impl Disk, file: &mut File, found: &Found, text: &[u8]) -> io::Result<(Version, Kept)> {
    file.write_all(text)?;
    if found.policy == Policy::Private {
        rustix::fs::fchmod(&*file, permissions(0o600))?;
    } else if let Some(was) = found.version {
        let mode = mode_for_group(file, was.gid, was.stamp.mode)?;
        rustix::fs::fchmod(&*file, permissions(mode))?;
    }
    // before the sync, which takes long: what somebody writes into it since shows
    let ours = version(&file.metadata()?, hash_of(text));
    disk.step(Step::Syncing);
    Ok((ours, promised(disk.sync(file))?))
}

enum End {
    /// This, which was there, is beside it now, and nobody needs it any more.
    Saved(Option<Number>),
    Untouched(Why),
    KeptBeside,
}

/// Puts `ours`, at `beside`, where that is which was found, and never over anything else.
fn commit(disk: &mut impl Disk, beside: &Path, Found { path: target, version: was, within, policy, .. }: &Found, ours: Version) -> End {
    const CHANGED: End = End::Untouched(Why::Changed);
    let same_inode = *policy == Policy::Private;
    // (ours is in that folder. So once another one has its name, ours isn't beside the target any more, and nothing is replaced)
    let is_there = || within.is_none_or(|within| id(folder_of(target)).is_ok_and(|folder| folder == within));
    let is_ready = || holds_file(beside, &ours) && holds(beside, &ours, false, false).is_some() && is_there();
    let rename = || rename_over(beside, target).map_or_else(|error| End::Untouched(Why::Failed(error)), |()| End::Saved(None));
    disk.step(Step::Written);
    if !is_ready() {
        return CHANGED;
    }
    let Some(was) = was else {
        return match disk.rename_new(beside, target) {
            Moved::Done => End::Saved(None),
            Moved::Taken => CHANGED,
            Moved::OtherDisk | Moved::Unsupported => End::Untouched(Why::Failed(io::ErrorKind::Unsupported.into())),
            Moved::Failed(error) => End::Untouched(Why::Failed(error)),
        };
    };
    if holds(target, was, false, same_inode).is_none() {
        return CHANGED;
    }
    disk.step(Step::Again);
    if !disk.swap(beside, target) {
        return if holds(target, was, true, same_inode).is_some() && is_ready() { rename() } else { CHANGED };
    }
    disk.step(Step::Swapped);
    if !holds_file(target, &ours) && target.symlink_metadata().is_ok() {
        return End::KeptBeside; // another program's took its place, before the swap or after it
    }
    if let Some(old) = holds(beside, was, true, same_inode) {
        return End::Saved(Some(old));
    }
    disk.step(Step::Other);
    if !disk.swap(beside, target) {
        return End::KeptBeside; // ours is gone from there already
    }
    disk.step(Step::Back);
    give_back(disk, beside, target, ours, *policy)
}

/// What another program saved is back at `target`. Whether that was right: ours may have been changed while it
/// was there, and then the newest stays in place.
fn give_back(disk: &mut impl Disk, beside: &Path, target: &Path, ours: Version, policy: Policy) -> End {
    let still_ours = beside.symlink_metadata().ok().filter(|file| is_same_file(file, &ours));
    let mut mine = ours;
    mine.stamp.mode = still_ours.as_ref().map_or(ours.stamp.mode, |file| Stamp::from(file).mode);
    if holds(beside, &mine, true, false).is_none() {
        // (with the permissions that the file had before the save and may have lost meanwhile)
        if policy != Policy::Private
            && let Some(file) = still_ours
            && let Ok(back) = target.symlink_metadata()
            && back.is_file()
        {
            let _ = narrow(beside, &file, mine.stamp.mode & Stamp::from(&back).mode);
        }
        disk.swap(beside, target);
        return End::KeptBeside;
    }
    // permissions that somebody narrowed while ours was there are for the file that is back
    if policy != Policy::Private
        && mine.stamp.mode != ours.stamp.mode
        && let Ok(back) = target.symlink_metadata()
        && back.is_file()
    {
        let mode = Stamp::from(&back).mode & mine.stamp.mode;
        // (never through a link. If it can't be done, the file is as its own program left it)
        let _ = narrow(target, &back, mode);
    }
    End::Untouched(Why::Changed)
}

/// Sets the permissions of the file `about` at `path`, and of no other.
fn narrow(path: &Path, about: &Metadata, mode: u32) -> io::Result<()> {
    if cfg!(target_vendor = "apple") {
        return Ok(rustix::fs::chmodat(CWD, path, permissions(mode), AtFlags::SYMLINK_NOFOLLOW)?);
    }
    // Linux can't do that by name before 6.6: by the open file, which has to be the same
    let file = File::from(rustix::fs::open(path, rustix::fs::OFlags::RDONLY | rustix::fs::OFlags::NOFOLLOW | rustix::fs::OFlags::NONBLOCK | rustix::fs::OFlags::CLOEXEC, permissions(0))?);
    let open = file.metadata()?;
    if number(&open) == number(about) {
        rustix::fs::fchmod(&file, permissions(mode))?;
    }
    Ok(())
}

fn version(about: &Metadata, hash: [u8; 32]) -> Version {
    Version { stamp: Stamp::from(about), gid: about.gid(), changed: (about.ctime(), about.ctime_nsec()), hash }
}

pub(crate) fn hash_of(text: &[u8]) -> [u8; 32] {
    Sha256::digest(text).into()
}

fn is_same_file(about: &Metadata, file: &Version) -> bool {
    number(about) == (file.stamp.dev, file.stamp.ino)
}

/// Whether `path` names this very file. (It is held open, so its number is no other's.)
fn holds_file(path: &Path, file: &Version) -> bool {
    path.symlink_metadata().is_ok_and(|about| is_same_file(&about, file))
}

/// The file at `path`, if it still holds this version: untouched, or one with the same text and permissions. `by_text`: its times
/// don't count, which another program can put back. So it is asked of whatever is about to be deleted.
/// `same_inode`: private replacements never accept a different inode even if its bytes and mode happen to match.
fn holds(path: &Path, version: &Version, by_text: bool, same_inode: bool) -> Option<Number> {
    let about = path.symlink_metadata().ok()?;
    if same_inode && !is_same_file(&about, version) {
        return None;
    }
    let now = Stamp::from(&about);
    if !by_text && now == version.stamp && about.is_file() && (about.ctime(), about.ctime_nsec()) == version.changed {
        return Some(number(&about));
    }
    if !about.is_file() || now.mode != version.stamp.mode {
        return None;
    }
    let mut file = open(path, Links::Refuse, Of::SignIn).ok()?;
    let read = (file.stamp().dev, file.stamp().ino);
    if same_inode && read != (version.stamp.dev, version.stamp.ino) {
        return None;
    }
    // (the same text is as long)
    let text = file.read_unchanged(version.stamp.size as usize).ok()?;
    (read == number(&about) && hash_of(&text) == version.hash).then_some(read)
}

#[cfg(test)]
mod tests;
