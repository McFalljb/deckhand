//! Writing a file whole: beside its place first, then into it, so a crash leaves the old text or the new.
//!
//! # What survives a power cut
//! A crash of the core loses nothing that was written. A power cut loses what the disk still had in its own
//! memory, unless the write waits for it: on a Mac 5 to 10 ms, in which it flushes the whole drive for every program,
//! against 0.2 ms for a write that doesn't ([`Lasts`]). So one operation waits once, however many files it writes. A
//! database takes the same choice when it is opened.
//!
//! | Store | Survives | Why |
//! |---|---|---|
//! | A file the user saves | a power cut | it may be the only copy, and its journal goes once it is saved |
//! | The journal of unsaved text | a power cut | it is there for crashes. It is written after a pause, not with each key |
//! | The core's durable state: tabs, agents, jobs, pending messages, notes and what was forgotten | a power cut | **it hands out work.** A start or a message leaves after the commit, so a commit that vanished would send it twice |
//! | Plugin approvals, permissions, paired machines, keys | a power cut | a lost *no* would be a *yes* again |
//! | `accounts.json` | a power cut | another program edits it too, and it is rarely written |
//! | Package copies | a power cut | the approval names their hash, and is written after them |
//! | `memory.db` (a chat's project) | a power cut | nothing else has it |
//! | `plugin-store.db` | a power cut | it is the plugin's only copy |
//! | `memory-index.db` | a crash | a cache: damaged or empty, it is built again |
//! | Hints, caches, window sizes and other per-run files | a crash | the same |
//!
//! Some disks, such as many network ones, can't promise it. Then the write says so ([`WriteError::NotKept`]), and a
//! database that has to survive a power cut isn't opened. A package's copy is made there all the same: its hash
//! tells one that was lost.

use std::{
    ffi::{OsStr, OsString},
    fmt,
    fs::{File, Metadata},
    hash::{BuildHasher, RandomState},
    io::{self, Write},
    os::{
        fd::{AsFd, BorrowedFd, OwnedFd},
        unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
    },
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

use rustix::{
    fs::{AtFlags, CWD, FileType, Mode, OFlags, RenameFlags},
    io::Errno,
};

/// What a finished write survives.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Lasts {
    /// The end of the program. After a power cut the file may be old or empty: for what can be made again.
    Crash,
    /// A power cut too.
    PowerCut,
}

#[derive(Debug)]
pub enum WriteError {
    /// There is a link, a folder or something else than a file in its place.
    NotAFile,
    /// Nothing was changed.
    Io(io::Error),
    /// More than its reader takes. Nothing was changed.
    TooLarge,
    /// Its reader would refuse it, such as lists within lists that are too deep. Nothing was changed.
    Unreadable(serde_json::Error),
    /// The new text is in place, but the disk couldn't be made to keep it, or can't promise that it does.
    NotKept(io::Error),
}

impl fmt::Display for WriteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotAFile => f.write_str("there is something else than a file in its place"),
            Self::Io(error) => error.fmt(f),
            Self::TooLarge => f.write_str("it would be too large to be read again"),
            Self::Unreadable(error) => write!(f, "it could not be read again: {error}"),
            Self::NotKept(error) => write!(f, "it is written, but may not survive a power cut: {error}"),
        }
    }
}

impl std::error::Error for WriteError {}

impl From<io::Error> for WriteError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

/// Puts `bytes` at `path`, with the permissions `mode`. Whatever goes wrong, the old file or the new one is
/// there, and nothing beside it. The folder has to exist ([`make_folder`]).
pub fn write_atomic(path: &Path, bytes: &[u8], mode: u32, lasts: Lasts) -> Result<(), WriteError> {
    write_atomic_with(path, bytes, mode, lasts, &mut |_| Ok(()))
}

/// A file of our own that is worth nothing after a power cut: nobody but the user reads it, and its folder is made.
pub fn own(path: &Path, bytes: &[u8]) -> Result<(), WriteError> {
    make_folders(folder_of(path), None)?;
    write_atomic(path, bytes, 0o600, Lasts::Crash)
}

/// Where a write stands when it can still fail.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum At {
    Made,
    Written,
    Synced,
    Renamed,
}

fn write_atomic_with(path: &Path, bytes: &[u8], mode: u32, lasts: Lasts, at: &mut dyn FnMut(At) -> io::Result<()>) -> Result<(), WriteError> {
    match path.symlink_metadata() {
        Ok(there) if !there.is_file() => return Err(WriteError::NotAFile),
        Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error.into()),
        _ => {}
    }
    let mut temporary = Temporary::beside(path, 0o600, "", &format!(".tmp-{}", nonce()))?;
    at(At::Made)?;
    temporary.file.write_all(bytes)?;
    // (after the text: nobody else opens a file that is half there)
    rustix::fs::fchmod(&temporary.file, permissions(mode)).map_err(io::Error::from)?;
    let kept = if lasts == Lasts::PowerCut { promised(at(At::Written).and_then(|()| sync(&temporary.file, Sync::InOrder)))? } else { Ok(()) };
    at(At::Synced)?;
    rename(&temporary.path, path)?;
    temporary.goes = None;
    // (this one covers the text too)
    let named = at(At::Renamed).and_then(|()| if lasts == Lasts::PowerCut { sync_folder(folder_of(path), Sync::Kept) } else { Ok(()) });
    kept.and(named).map_err(WriteError::NotKept)
}

/// A new file beside another.
pub(crate) struct Temporary {
    pub path: PathBuf,
    pub file: File,
    /// Which file is removed when this is dropped, if that is the one at `path` then: at first the new one. `None`: whatever is there
    /// stays.
    pub goes: Option<Number>,
}

impl Temporary {
    /// Makes `<start><name><end>` beside `path`. A long name is cut, to leave room for the rest.
    pub fn beside(path: &Path, mode: u32, start: &str, end: &str) -> io::Result<Self> {
        let name = path.file_name().ok_or(io::ErrorKind::InvalidInput)?;
        let path = path.with_file_name(name_beside(name, start, end));
        let file = File::options().write(true).create_new(true).mode(mode).custom_flags(rustix::fs::OFlags::NOFOLLOW.bits() as i32).open(&path)?;
        let goes = Some(number(&file.metadata()?));
        Ok(Self { path, file, goes })
    }
}
pub(crate) fn name_beside(name: &OsStr, start: &str, end: &str) -> OsString {
    let mut whole = OsString::from(start);
    if name.len() + start.len() + end.len() <= 255 {
        whole.push(name);
    } else {
        let name = name.to_string_lossy();
        whole.push(&name[..name.floor_char_boundary(200)]);
    }
    whole.push(end);
    whole
}

impl Drop for Temporary {
    fn drop(&mut self) {
        if self.goes.is_some() && self.goes == self.path.symlink_metadata().ok().as_ref().map(number) {
            // (nothing depends on it: a name of its own, which `sweep` finds again)
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

/// Which file it is: its disk, and its number there.
pub(crate) type Number = (u64, u64);
pub(crate) fn number(about: &Metadata) -> Number {
    (about.dev(), about.ino())
}

/// Sixteen hex digits that no other temporary file here has.
pub(crate) fn nonce() -> String {
    format!("{:016x}", RandomState::new().hash_one(std::process::id()))
}
pub(crate) fn is_nonce(text: &[u8]) -> bool {
    text.len() == 16 && text.iter().all(|digit| matches!(digit, b'0'..=b'9' | b'a'..=b'f'))
}

pub(crate) fn permissions(mode: u32) -> Mode {
    Mode::from_bits_truncate((mode & 0o7777) as rustix::fs::RawMode)
}

pub(crate) fn folder_of(path: &Path) -> &Path {
    path.parent().filter(|folder| !folder.as_os_str().is_empty()).unwrap_or(Path::new("."))
}

/// Whether what was written survives a power cut: an error if the disk can't promise it.
pub(crate) type Kept = io::Result<()>;

/// Tells a sync that this disk doesn't have from one that failed.
pub(crate) fn promised(synced: io::Result<()>) -> io::Result<Kept> {
    match synced {
        Err(error) if is_unsupported(&error) => Ok(Err(error)),
        synced => synced.map(Ok),
    }
}

/// For what is seen to be lost, and can be made again: a disk that promises nothing will do.
pub(crate) fn if_it_can(synced: io::Result<()>) -> io::Result<()> {
    promised(synced).map(drop)
}

/// How far a sync goes. On a Mac only the last one costs much: it flushes the whole drive, for every program. So an
/// operation has one of those at most, at its end, and it covers all that the disk was given before. (Linux has one
/// kind for all three. A Mac's disk that can't put writes in order needs a full one in its place.)
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Sync {
    /// The disk is given it, to write in whatever order: for each of many files, before one of the others.
    Given,
    /// Nothing that is written later is on the disk before it. An error if the disk can't promise that.
    InOrder,
    /// It survives a power cut.
    Kept,
}

/// Gives the disk what is in a file or a folder. It fails too on a disk that can't do it ([`promised`]).
pub(crate) fn sync(file: &File, how: Sync) -> io::Result<()> {
    #[cfg(test)]
    {
        log::note(log::Did::Sync(how));
        if log::ONLY_NOTED.get() {
            return Ok(());
        }
    }
    let fsync = || rustix::fs::fsync(file).map_err(io::Error::from);
    let synced = match how {
        Sync::Given => return fsync(),
        #[cfg(test)]
        Sync::InOrder if log::NO_BARRIER.get() => Err(Errno::NOTSUP.into()),
        Sync::InOrder => barrier(file),
        // (F_FULLFSYNC on a Mac)
        Sync::Kept => file.sync_all(),
    };
    match synced {
        // without an order, only the text's being there keeps its name from being there first
        Err(error) if is_unsupported(&error) && how == Sync::InOrder => sync(file, Sync::Kept),
        // a network disk may have neither, and does what it can then
        Err(error) if is_unsupported(&error) => if_it_can(fsync()).and(Err(error)),
        synced => synced,
    }
}

#[cfg(target_vendor = "apple")]
fn barrier(file: &File) -> io::Result<()> {
    use std::os::fd::AsRawFd;
    // SAFETY: the file is open for as long as the call takes, and this command has no argument
    if unsafe { libc::fcntl(file.as_raw_fd(), libc::F_BARRIERFSYNC) } == -1 { Err(io::Error::last_os_error()) } else { Ok(()) }
}

#[cfg(not(target_vendor = "apple"))]
fn barrier(file: &File) -> io::Result<()> {
    Ok(rustix::fs::fsync(file)?)
}

/// [`sync`] for the names in a folder.
pub(crate) fn sync_folder(folder: &Path, how: Sync) -> io::Result<()> {
    sync(&File::open(folder)?, how)
}

/// What this thread's operations did, for the tests that count it.
#[cfg(test)]
pub(crate) mod log {
    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    pub(crate) enum Did {
        Sync(super::Sync),
        /// Something got its name.
        Named,
    }

    thread_local! {
        /// Whether the disk is one that can't put writes in order.
        pub(crate) static NO_BARRIER: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
        /// Whether a sync is only written down.
        pub(crate) static ONLY_NOTED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
        static DID: std::cell::RefCell<Vec<Did>> = const { std::cell::RefCell::new(Vec::new()) };
    }

    pub(crate) fn note(did: Did) {
        DID.with_borrow_mut(|all| all.push(did));
    }

    pub(crate) fn take() -> Vec<Did> {
        DID.take()
    }
}

fn is_unsupported(error: &io::Error) -> bool {
    matches!(error.raw_os_error().map(Errno::from_raw_os_error), Some(Errno::INVAL | Errno::NOTSUP | Errno::NOTTY | Errno::NOSYS))
}

/// Makes a folder that only the user can enter, and the missing ones above it. They survive a power cut, if the disk
/// can promise that.
pub fn make_folder(path: &Path) -> io::Result<()> {
    make_folders(path, Some(Sync::Kept))
}

/// [`make_folder`], with this for the last folder: [`Sync::Given`] if a write that is kept follows, `None` if
/// nothing has to be.
pub(crate) fn make_folders(path: &Path, last: Option<Sync>) -> io::Result<()> {
    if path.is_dir() {
        return Ok(());
    }
    let above = folder_of(path);
    if above != path {
        make_folders(above, last.and(Some(Sync::Given)))?;
    }
    match std::fs::DirBuilder::new().mode(0o700).create(path) {
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists && path.is_dir() => return Ok(()),
        result => result?,
    }
    last.map_or(Ok(()), |how| if_it_can(sync_folder(above, how))).inspect_err(|_| {
        // (else the next try would find it there, and nobody would wait for the disk)
        let _ = std::fs::remove_dir(path);
    })
}

/// Renames a file over another one.
pub(crate) fn rename(from: &Path, to: &Path) -> io::Result<()> {
    #[cfg(test)]
    log::note(log::Did::Named);
    std::fs::rename(from, to)
}

/// How a rename that never replaces anything ended.
#[derive(Debug)]
pub enum Moved {
    Done,
    /// Something has the new name.
    Taken,
    /// The new name is on another disk: only a copy gets there.
    OtherDisk,
    /// This disk can't do it, or it can't be done, such as a folder into itself.
    Unsupported,
    Failed(io::Error),
}

/// Renames `from` to `to` unless something is there.
pub fn rename_new(from: &Path, to: &Path) -> Moved {
    moved(rename_new_at((CWD, from.as_os_str()), (CWD, to.as_os_str())))
}

/// A name in an open folder, or a path and [`CWD`].
pub(crate) type Name<'a> = (BorrowedFd<'a>, &'a OsStr);

/// [`rename_new`]: in one step, if the disk can do that.
pub(crate) fn rename_new_at(from: Name, to: Name) -> rustix::io::Result<()> {
    if cfg!(target_os = "macos") && is_same(from, to) {
        return Err(Errno::EXIST);
    }
    match rustix::fs::renameat_with(from.0, from.1, to.0, to.1, RenameFlags::NOREPLACE) {
        // (it can't, like many network disks. `INVAL` is a folder into itself, too: on a Mac that alone)
        Err(why @ (Errno::INVAL | Errno::NOTSUP | Errno::NOSYS)) if why != Errno::INVAL || cfg!(target_os = "linux") => take_and_rename(from, to),
        done => done,
    }
}

/// Whether both names are of one thing. A Mac says of a thing's own name that nothing is there, however it is written.
fn is_same(a: Name, b: Name) -> bool {
    let is = |(folder, name): Name| rustix::fs::statat(folder, name, AtFlags::SYMLINK_NOFOLLOW).map(|is| (is.st_dev, is.st_ino));
    is(a).is_ok_and(|a| is(b) == Ok(a))
}

/// [`rename_new`] on a disk that can't do it in one step. It takes the name first, with something empty, which fails if anything has
/// it, and then renames over that. A folder only ever goes over an empty one.
///
/// Between the two a file that somebody puts in the place of ours is lost, and if the core is killed there, the empty one stays.
pub(crate) fn take_and_rename(from: Name, to: Name) -> rustix::io::Result<()> {
    let is_folder = FileType::from_raw_mode(rustix::fs::statat(from.0, from.1, AtFlags::SYMLINK_NOFOLLOW)?.st_mode) == FileType::Directory;
    let ours = if is_folder {
        rustix::fs::mkdirat(to.0, to.1, Mode::RWXU)?;
        None
    } else {
        let flags = OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        Some(rustix::fs::openat(to.0, to.1, flags, Mode::RUSR | Mode::WUSR)?)
    };
    let Err(why) = rustix::fs::renameat(from.0, from.1, to.0, to.1) else { return Ok(()) };
    // (what we put there goes again, if it is still ours and empty)
    let is_ours = |file: &OwnedFd| {
        let (Ok(ours), Ok(there)) = (rustix::fs::fstat(file), rustix::fs::statat(to.0, to.1, AtFlags::SYMLINK_NOFOLLOW)) else { return false };
        (ours.st_dev, ours.st_ino, 0) == (there.st_dev, there.st_ino, there.st_size)
    };
    let _ = match &ours {
        None => rustix::fs::unlinkat(to.0, to.1, AtFlags::REMOVEDIR),
        Some(file) if is_ours(file) => rustix::fs::unlinkat(to.0, to.1, AtFlags::empty()),
        Some(_) => Ok(()),
    };
    // (something of somebody's is there by now)
    Err(if matches!(why, Errno::NOTEMPTY | Errno::ISDIR | Errno::NOTDIR) { Errno::EXIST } else { why })
}

pub(crate) fn moved(result: rustix::io::Result<()>) -> Moved {
    #[cfg(test)]
    log::note(log::Did::Named);
    match result {
        Ok(()) => Moved::Done,
        Err(Errno::EXIST) => Moved::Taken,
        Err(Errno::XDEV) => Moved::OtherDisk,
        Err(Errno::INVAL | Errno::NOTSUP | Errno::NOSYS) => Moved::Unsupported,
        Err(error) => Moved::Failed(error.into()),
    }
}

/// Exchanges two files in one step. `false`: nothing happened, as on a disk that can't.
pub(crate) fn swap(a: &Path, b: &Path) -> bool {
    #[cfg(test)]
    log::note(log::Did::Named);
    rustix::fs::renameat_with(CWD, a, CWD, b, RenameFlags::EXCHANGE).is_ok()
}

/// Removes the temporary files that writes of `path` left when they were cut short. One younger than `age` may
/// belong to another program that is writing now.
pub fn sweep(path: &Path, now: SystemTime, age: Duration) {
    sweep_beside(path, now, age, is_litter);
}

/// Whether a name that goes on like this after a file's own is what a killed [`write_atomic`] left of it.
pub(crate) fn is_litter(end: &str) -> bool {
    end.strip_prefix(".tmp-").is_some_and(|digits| is_nonce(digits.as_bytes()))
}

/// Removes files beside `path` that are named as it is and then as `is_litter` says, and are older than `age`.
pub(crate) fn sweep_beside(path: &Path, now: SystemTime, age: Duration, is_litter: impl Fn(&str) -> bool) {
    let Some(start) = path.file_name().map(OsStr::to_string_lossy) else { return };
    let is_old = |file: &Metadata| file.is_file() && file.modified().is_ok_and(|then| now.duration_since(then).is_ok_and(|since| since > age));
    for entry in std::fs::read_dir(folder_of(path)).into_iter().flatten().flatten() {
        let is_litter = entry.file_name().to_str().and_then(|name| name.strip_prefix(&*start)).is_some_and(&is_litter);
        if is_litter && entry.metadata().is_ok_and(|file| is_old(&file)) {
            // (the next write tries again)
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// Whether the user may write to a file. A rename over it wouldn't ask.
pub(crate) fn may_write(path: &Path) -> bool {
    rustix::fs::access(path, rustix::fs::Access::WRITE_OK).is_ok()
}

/// Gives a new file the group `gid`, or takes the group's permissions out of `mode`: they were meant for others.
pub(crate) fn mode_for_group(file: &File, gid: u32, mode: u32) -> io::Result<u32> {
    if file.metadata()?.gid() == gid || rustix::fs::fchown(file.as_fd(), None, Some(rustix::fs::Gid::from_raw(gid))).is_ok() {
        return Ok(mode);
    }
    Ok(mode & !0o070)
}

#[cfg(test)]
mod tests;
