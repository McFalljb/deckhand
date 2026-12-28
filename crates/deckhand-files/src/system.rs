//! This machine: its disk, for [`crate::acts`], and its programs. `deckhand-serve` gives them to its workers, and a test to a
//! domain's, in a folder of the test's own: so there is one.

use std::{
    collections::BTreeMap,
    ffi::{OsStr, OsString},
    fs::File,
    io::{self, Read, Write},
    os::{
        fd::{AsFd, BorrowedFd, OwnedFd},
        unix::ffi::{OsStrExt, OsStringExt},
    },
    path::{Component, Path, PathBuf},
    process::Command,
    sync::Arc,
    time::Duration,
};

use rustix::{
    fs::{AtFlags, CWD, Dir, FileType, Mode, OFlags, RenameFlags},
    io::Errno,
};

use crate::{
    acts::{Bin, Drive, Gate, Id, Kind, Open, SavePolicy, SignIn, Thing, Was, Whole, is_own},
    credentials::{Credentials, Places},
    git::Git,
    program::{Ran, Run, RunError, SAID, act, begin, on_path, until},
    read::{self, Links, Of, Over, ReadError, is_name},
    save::{self, Saved, Why},
    tree::open_folder_as,
    write::{Sync, make_folders, nonce, permissions, rename_new_at, sync},
};

/// This machine's git, for `within` this time from now: all that it is asked has come to its end then, and what became of it is said at
/// most `program::AFTER` later. `env`: all of the user's own. `guests`: all folders that a guest can write to now.
pub fn git<G: Gate>(env: Arc<BTreeMap<String, String>>, guests: Vec<PathBuf>, within: Duration, gate: G) -> Git<G> {
    Git::new(env, guests, within, gate)
}

/// Runs a program that changes something. **An error: it never began, and nothing was done.** It reads nothing.
pub fn run(run: &Run, gate: &impl Gate) -> Result<Ran, RunError> {
    with_command(run, SAID, gate, |command, limits| act(command, b"", limits, &|| gate.is_stopped()))
}
/// A job with input and separate, independently bounded stdout and stderr.
pub fn capture(run: &Run, input: &[u8], most: usize, gate: &impl Gate) -> Result<crate::program::Captured, RunError> {
    with_command(run, most, gate, |command, limits| crate::program::capture(command, input, limits, &|| gate.is_stopped()))
}
fn with_command<T>(run: &Run, most: usize, gate: &impl Gate, mut execute: impl FnMut(Command, crate::program::RunLimits) -> io::Result<T>) -> Result<T, RunError> {
    let program = if run.program.contains('/') { Some(run.program.clone().into()) } else { on_path(&run.program, run.env.get("PATH").map_or("", String::as_str)) };
    let program = program.ok_or_else(|| RunError::Io(io::ErrorKind::NotFound.into()))?;
    let mut command = Command::new(program);
    command.args(&run.args).current_dir(&run.folder).env_clear().envs(&run.env);
    let (until, mut command, mut ran) = (until(run.within), Some(command), Err(RunError::Stopped));
    gate.through(&mut || {
        if let Some(command) = command.take() {
            ran = begin(gate, until, most).and_then(|limits| Ok(execute(command, limits)?));
        }
    });
    ran
}

/// What a new file of a save may be, before the user's own mask takes from it.
const NEW: u32 = 0o666;

/// Where something goes that the user may want back.
#[derive(Clone)]
pub enum Trash {
    /// [`Bin::Folders`], in this one.
    Folder(PathBuf),
    /// [`Drive::trash`]: the system does it.
    Systems(fn(&Path) -> Result<Option<PathBuf>, Errno>),
}

pub struct System {
    /// As the disk was when this was made: so there is a new one for each longer piece of work.
    credentials: Credentials,
    trash: Trash,
}
impl System {
    pub fn new(places: &Places, trash: Trash) -> Self {
        Self { credentials: Credentials::new(places), trash }
    }

    fn thing(&self, at: &Stat, link: Option<OsString>, path: &Path, above: Option<u64>) -> Thing {
        let kind = at.kind;
        let is_sign_in = match kind {
            Kind::Link => self.credentials.refuses(path),
            Kind::File => self.credentials.is_credential_file(path) || self.credentials.is_sign_in(at.id),
            _ => self.credentials.is_credential(path),
        };
        let sign_in = match kind {
            _ if is_sign_in => SignIn::Is,
            Kind::Folder if self.credentials.is_above_one(path) => SignIn::Holds,
            _ => self.credentials.class_of_no_sign_in(path),
        };
        Thing {
            id: at.id,
            kind,
            size: if kind == Kind::File { at.size } else { 0 },
            written: at.written,
            mode: if matches!(kind, Kind::File | Kind::Folder) { at.mode } else { 0 },
            names: if kind == Kind::File { at.names } else { 1 },
            link,
            is_mount: at.is_mount || above.is_some_and(|dev| dev != at.id.dev),
            sign_in,
        }
    }
    fn thing_at(&self, within: BorrowedFd, name: &OsStr, path: &Path, above: Option<u64>) -> Result<Thing, Errno> {
        let at = stat(within, name, AtFlags::SYMLINK_NOFOLLOW)?;
        let link = if at.kind == Kind::Link { Some(OsString::from_vec(rustix::fs::readlinkat(within, name, vec![])?.into_bytes())) } else { None };
        Ok(self.thing(&at, link, path, above))
    }
    fn thing_open(&self, file: &File, path: &Path) -> Result<Thing, Errno> {
        Ok(self.thing(&stat_open(file)?, None, path, None))
    }
    fn whole(&self, mut file: read::Opened, most: usize, over: Over) -> Result<Whole, ReadError> {
        let (real, is) = (file.real().to_owned(), self.thing_open(file.file(), file.real())?);
        let read::Contents { bytes, cut } = file.read(most, over)?;
        Ok(Whole { bytes, cut, real, is })
    }
}

/// A folder that is open to look names up in it, and where it was then.
pub struct Folder {
    fd: OwnedFd,
    path: PathBuf,
    dev: u64,
}
impl Folder {
    fn new(fd: OwnedFd, path: PathBuf) -> Result<Self, Errno> {
        // (by a name in it: Linux opens one that the user can't search, too)
        let dev = stat(fd.as_fd(), ".".as_ref(), AtFlags::empty())?.id.dev;
        Ok(Self { fd, path, dev })
    }
    /// Open to be read, too: its names, and to sync it.
    fn to_read(&self) -> Result<File, Errno> {
        Ok(rustix::fs::openat(&self.fd, ".", OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC, Mode::empty())?.into())
    }
}
pub struct OpenFile {
    file: File,
    path: PathBuf,
}

/// What opens a folder without asking for its names.
#[cfg(target_vendor = "apple")]
const SEARCH: OFlags = OFlags::from_bits_retain(libc::O_SEARCH as u32).union(OFlags::CLOEXEC);
#[cfg(not(target_vendor = "apple"))]
const SEARCH: OFlags = OFlags::PATH.union(OFlags::DIRECTORY).union(OFlags::CLOEXEC);

/// [`Drive::open`].
#[cfg(target_vendor = "apple")]
fn open_exactly(path: &Path) -> Result<OwnedFd, Errno> {
    rustix::fs::openat(CWD, path, SEARCH | OFlags::from_bits_retain(libc::O_NOFOLLOW_ANY as u32), Mode::empty())
}
#[cfg(not(target_vendor = "apple"))]
fn open_exactly(path: &Path) -> Result<OwnedFd, Errno> {
    path.iter().skip(1).try_fold(rustix::fs::openat(CWD, "/", SEARCH, Mode::empty())?, |folder, name| open_folder_as(folder.as_fd(), name, SEARCH))
}

/// [`Drive::ignores_case`]. A Mac says it of each disk.
#[cfg(target_vendor = "apple")]
fn ignores_case(folder: &Folder) -> bool {
    use std::os::fd::AsRawFd;
    // SAFETY: the folder is open for as long as the call takes
    let is_told = unsafe { libc::fpathconf(folder.fd.as_raw_fd(), libc::_PC_CASE_SENSITIVE) };
    is_told != 1
}
/// Linux has folders that do, and disks of other systems.
#[cfg(not(target_vendor = "apple"))]
fn ignores_case(folder: &Folder) -> bool {
    /// `FS_CASEFOLD_FL`
    const FOLDS: u32 = 0x4000_0000;
    /// FAT, exFAT, NTFS (both drivers), and three kinds of a Windows share.
    const OTHERS: [u32; 7] = [0x4d44, 0x2011_bab0, 0x5346_544e, 0x7366_746e, 0x517b, 0xfe53_4d42, 0xff53_4d42];
    let is_told = folder.to_read().and_then(rustix::fs::ioctl_getflags).is_ok_and(|flags| flags.bits() & FOLDS != 0);
    is_told || rustix::fs::fstatfs(&folder.fd).is_ok_and(|disk| OTHERS.contains(&(disk.f_type as u32)))
}

/// What the system says of something, of what differs between the two.
struct Stat {
    id: Id,
    kind: Kind,
    mode: u32,
    size: u64,
    written: i64,
    names: u64,
    is_mount: bool,
}
const SECOND: i64 = 1_000_000_000;
const MODE: u32 = 0o7777;

fn kind(mode: rustix::fs::RawMode) -> Kind {
    match FileType::from_raw_mode(mode) {
        FileType::RegularFile => Kind::File,
        FileType::Directory => Kind::Folder,
        FileType::Symlink => Kind::Link,
        _ => Kind::Other,
    }
}

#[cfg(target_vendor = "apple")]
impl From<rustix::fs::Stat> for Stat {
    fn from(it: rustix::fs::Stat) -> Self {
        let time = |seconds: i64, rest: i64| seconds * SECOND + rest;
        Self {
            id: Id { dev: it.st_dev as u64, ino: it.st_ino, born: time(it.st_birthtime, it.st_birthtime_nsec) },
            kind: kind(it.st_mode),
            mode: u32::from(it.st_mode) & MODE,
            size: it.st_size as u64,
            written: time(it.st_mtime, it.st_mtime_nsec),
            names: it.st_nlink.into(),
            is_mount: false, // its disk says so
        }
    }
}
#[cfg(target_vendor = "apple")]
fn stat(within: BorrowedFd, name: &OsStr, how: AtFlags) -> Result<Stat, Errno> {
    rustix::fs::statat(within, name, how).map(Stat::from)
}
#[cfg(target_vendor = "apple")]
fn stat_open(it: impl AsFd) -> Result<Stat, Errno> {
    rustix::fs::fstat(it).map(Stat::from)
}

#[cfg(not(target_vendor = "apple"))]
fn stat(within: BorrowedFd, name: &OsStr, how: AtFlags) -> Result<Stat, Errno> {
    use rustix::fs::{StatxAttributes, StatxFlags, StatxTimestamp};
    let it = rustix::fs::statx(within, name, how, StatxFlags::BASIC_STATS | StatxFlags::BTIME)?;
    let time = |it: StatxTimestamp| it.tv_sec * SECOND + i64::from(it.tv_nsec);
    let is_born = it.stx_mask & StatxFlags::BTIME.bits() != 0;
    Ok(Stat {
        id: Id { dev: rustix::fs::makedev(it.stx_dev_major, it.stx_dev_minor), ino: it.stx_ino, born: if is_born { time(it.stx_btime) } else { 0 } },
        kind: kind(it.stx_mode.into()),
        mode: u32::from(it.stx_mode) & MODE,
        size: it.stx_size,
        written: time(it.stx_mtime),
        names: it.stx_nlink.into(),
        is_mount: it.stx_attributes.contains(StatxAttributes::MOUNT_ROOT),
    })
}
#[cfg(not(target_vendor = "apple"))]
fn stat_open(it: impl AsFd) -> Result<Stat, Errno> {
    stat(it.as_fd(), "".as_ref(), AtFlags::EMPTY_PATH)
}

/// Which thing a path leads to.
pub(crate) fn id(path: &Path) -> Result<Id, Errno> {
    stat(CWD, path.as_os_str(), AtFlags::empty()).map(|it| it.id)
}

fn errno(error: io::Error) -> Errno {
    error.raw_os_error().map_or(Errno::IO, Errno::from_raw_os_error)
}
/// Whether that is one name in a folder, and nothing that leads elsewhere.
fn one(name: &OsStr) -> Result<&OsStr, Errno> {
    if is_name(name) { Ok(name) } else { Err(Errno::INVAL) }
}

impl Drive for System {
    type Folder = Folder;
    type File = OpenFile;

    fn open(&mut self, path: &Path) -> Result<Folder, Errno> {
        if !path.is_absolute() || path.components().any(|part| part == Component::ParentDir) {
            return Err(Errno::INVAL);
        }
        Folder::new(open_exactly(path)?, path.into())
    }
    fn enter(&mut self, within: &Folder, name: &OsStr) -> Result<Folder, Errno> {
        Folder::new(open_folder_as(within.fd.as_fd(), one(name)?, SEARCH)?, within.path.join(name))
    }
    fn share_logs(&mut self, folder: Folder) -> Result<Folder, Errno> {
        // Linux's search-only descriptor cannot take a flock. Reopen the pinned directory, not its name.
        let file = folder.to_read()?;
        rustix::fs::flock(&file, rustix::fs::FlockOperation::NonBlockingLockShared)?;
        Folder::new(file.into(), folder.path)
    }
    fn real(&mut self, path: &Path) -> Result<(PathBuf, Thing), Errno> {
        // (a Mac's `realpath` goes on from `file/..`, where nothing else does)
        rustix::fs::stat(path)?;
        let real = path.canonicalize().map_err(errno)?;
        let above = real.parent().map(|above| Ok(stat(CWD, above.as_os_str(), AtFlags::empty())?.id.dev)).transpose()?;
        let mut is = self.thing_at(CWD, real.as_os_str(), &real, above)?;
        is.is_mount |= above.is_none();
        Ok((real, is))
    }
    fn writable(&mut self, path: &Path) -> bool {
        rustix::fs::accessat(CWD, path, rustix::fs::Access::WRITE_OK, AtFlags::EACCESS).is_ok()
    }
    fn about(&mut self, within: &Folder, name: &OsStr) -> Result<Thing, Errno> {
        self.thing_at(within.fd.as_fd(), one(name)?, &within.path.join(name), Some(within.dev))
    }
    fn names_after(&mut self, folder: &Folder, after: Option<&OsStr>, most: usize) -> Result<(Vec<OsString>, bool), Errno> {
        let (mut names, mut more) = (vec![], false);
        let mut cut = |names: &mut Vec<OsString>| {
            names.sort();
            more |= names.len() > most;
            names.truncate(most);
        };
        for entry in Dir::new(folder.to_read()?)? {
            let name = OsStr::from_bytes(entry?.file_name().to_bytes()).to_owned();
            if is_name(&name) && after.is_none_or(|after| *name > *after) {
                names.push(name);
            }
            // (a folder may have any number of them)
            if names.len() > most.saturating_mul(2).saturating_add(1000) {
                cut(&mut names);
            }
        }
        cut(&mut names);
        Ok((names, more))
    }

    fn ignores_case(&mut self, folder: &Folder) -> bool {
        ignores_case(folder)
    }

    fn path(&mut self, folder: &Folder) -> PathBuf {
        read::real_path(folder.fd.as_fd()).unwrap_or_else(|_| folder.path.clone())
    }

    fn new_folder(&mut self, within: &Folder, name: &OsStr, mode: u32) -> Result<(), Errno> {
        rustix::fs::mkdirat(&within.fd, one(name)?, permissions(mode))
    }
    fn new_link(&mut self, within: &Folder, name: &OsStr, to: &OsStr) -> Result<(), Errno> {
        rustix::fs::symlinkat(to, &within.fd, one(name)?)
    }
    fn new_file(&mut self, within: &Folder, name: &OsStr, mode: u32) -> Result<OpenFile, Errno> {
        let flags = OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        let file = rustix::fs::openat(&within.fd, one(name)?, flags, permissions(mode))?.into();
        Ok(OpenFile { file, path: within.path.join(name) })
    }
    fn rename(&mut self, from: (&Folder, &OsStr), to: (&Folder, &OsStr)) -> Result<(), Errno> {
        rename_new_at((from.0.fd.as_fd(), one(from.1)?), (to.0.fd.as_fd(), one(to.1)?))
    }
    fn exchange(&mut self, a: (&Folder, &OsStr), b: (&Folder, &OsStr)) -> Result<(), Errno> {
        rustix::fs::renameat_with(&a.0.fd, one(a.1)?, &b.0.fd, one(b.1)?, RenameFlags::EXCHANGE)
    }
    fn respell(&mut self, within: &Folder, name: &OsStr, new: &OsStr) -> Result<(), Errno> {
        rustix::fs::renameat(&within.fd, one(name)?, &within.fd, one(new)?)
    }

    fn file(&mut self, within: &Folder, name: &OsStr) -> Result<OpenFile, Errno> {
        let file = read::open_in(within.fd.as_fd(), one(name)?, Links::Refuse, Of::Anyone(&self.credentials)).map_err(|why| match why {
            ReadError::Io(why) => errno(why),
            ReadError::Missing => Errno::NOENT,
            ReadError::Link | ReadError::NotAFile => Errno::LOOP,
            _ => Errno::ACCESS,
        })?;
        Ok(OpenFile { path: file.real().into(), file: file.into_file() })
    }
    fn about_open(&mut self, of: Open<'_, Self>) -> Result<Thing, Errno> {
        match of {
            Open::Folder(folder) => Ok(self.thing(&stat(folder.fd.as_fd(), ".".as_ref(), AtFlags::empty())?, None, &folder.path, None)),
            Open::File(file) => self.thing_open(&file.file, &file.path),
        }
    }
    fn read(&mut self, file: &mut OpenFile, into: &mut [u8]) -> Result<usize, Errno> {
        loop {
            match file.file.read(into).map_err(errno) {
                Err(Errno::INTR) => {}
                read => return read,
            }
        }
    }
    fn write(&mut self, file: &mut OpenFile, bytes: &[u8]) -> Result<(), Errno> {
        file.file.write_all(bytes).map_err(errno)
    }
    fn set_mode(&mut self, of: Open<'_, Self>, mode: u32) -> Result<(), Errno> {
        match of {
            Open::Folder(folder) => rustix::fs::fchmod(folder.to_read()?, permissions(mode)),
            Open::File(file) => rustix::fs::fchmod(&file.file, permissions(mode)),
        }
    }
    fn sync(&mut self, of: Open<'_, Self>, how: Sync) -> Result<(), Errno> {
        match of {
            Open::Folder(folder) => sync(&folder.to_read()?, how),
            Open::File(file) => sync(&file.file, how),
        }
        .map_err(errno)
    }

    fn unlink(&mut self, within: &Folder, name: &OsStr) -> Result<(), Errno> {
        assert!(is_own(name), "nothing goes by a name that others know");
        rustix::fs::unlinkat(&within.fd, one(name)?, AtFlags::empty())
    }
    fn remove_folder(&mut self, within: &Folder, name: &OsStr) -> Result<(), Errno> {
        rustix::fs::unlinkat(&within.fd, one(name)?, AtFlags::REMOVEDIR)
    }

    fn read_whole(&mut self, path: &Path, most: usize, over: Over) -> Result<Whole, ReadError> {
        self.whole(read::open(path, Links::Follow, Of::Anyone(&self.credentials))?, most, over)
    }
    fn read_to_remember(&mut self, path: &Path, within: Option<&Path>, most: usize) -> Result<Whole, ReadError> {
        let links = if within.is_some() { Links::Refuse } else { Links::Follow };
        self.whole(read::open(path, links, Of::Remembered { within, credentials: &self.credentials })?, most, Over::Refuse)
    }
    fn chat(&mut self, path: &Path, root: &Path) -> Result<OpenFile, ReadError> {
        let file = read::open(path, Links::Refuse, Of::Chat { root, credentials: &self.credentials })?;
        Ok(OpenFile { path: file.real().into(), file: file.into_file() })
    }
    fn part(&mut self, file: &OpenFile, from: u64, most: usize) -> Result<Vec<u8>, ReadError> {
        read::part(&file.file, from, most)
    }
    fn save(&mut self, to: &Path, text: &[u8], instead_of: Option<Was>, within: Option<Id>, most: usize, policy: SavePolicy) -> Saved {
        let is_it = |found: &save::Found| {
            let number = instead_of.and_then(|was| was.is).map(|is| (is.dev, is.ino));
            found.hash() == instead_of.map(|was| was.hash) && (number.is_none() || number == found.stamp().map(|is| (is.dev, is.ino)))
        };
        match save::look(to, &self.credentials, most) {
            Ok(found) if is_it(&found) => save::save(found.within(within).policy(policy), text, NEW),
            Ok(_) | Err(ReadError::Changed) => Saved::Untouched(Why::Changed),
            Err(ReadError::TooLarge) => Saved::Untouched(Why::TooLarge),
            Err(ReadError::Io(why)) => Saved::Untouched(Why::Failed(why)),
            Err(why) => Saved::Untouched(Why::Failed(io::Error::other(why.to_string()))),
        }
    }
    fn promises_restore(&self) -> bool {
        matches!(self.trash, Trash::Folder(_))
    }
    fn bin(&mut self) -> Result<Bin, Errno> {
        let Trash::Folder(trash) = &self.trash else { return Ok(Bin::Systems) };
        let there = |name| {
            let folder = trash.join(name);
            make_folders(&folder, None).and_then(|()| folder.canonicalize()).map_err(errno)
        };
        Ok(Bin::Folders { files: there("files")?, info: there("info")? })
    }
    fn trash(&mut self, path: &Path) -> Result<Option<PathBuf>, Errno> {
        if let Trash::Systems(trash) = self.trash { trash(path) } else { Err(Errno::NOTSUP) }
    }

    fn is_secret(&self, path: &Path) -> bool {
        self.credentials.is_secret(path)
    }
    fn class(&self, path: &Path) -> SignIn {
        self.credentials.class(path)
    }
    fn nonce(&mut self) -> String {
        nonce()
    }
    fn local_time(&self) -> String {
        jiff::ZonedDateTime::now().strftime("%Y-%m-%dT%H:%M:%S").to_string()
    }
}
