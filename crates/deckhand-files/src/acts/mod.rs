//! What somebody wants done with files and folders, as whole acts: *move this there, where nothing is*.
//!
//! **An act names the thing itself** ([`Thing`]), and not only where it was. It looks again right before each change, never
//! replaces anything, and says what really came of it, also when it broke off in the middle. No rule of its caller's is in it:
//! who may, which folder is a project's, what is asked first.
//!
//! **It goes by real paths.** A folder on the way that is a link, or has become one, is another folder than the one that was
//! meant ([`Hitch::Changed`]). [`Acts::at`] says the real path of any.
//!
//! The acts are written once, over a [`Drive`]: this machine's ([`crate::system`]) or one that is made up for tests. So all
//! that the two can do differently is in those few functions.

mod copy;
mod look;
mod make;
mod remove;
mod shift;
mod trash;

use std::{
    ffi::{OsStr, OsString},
    fmt,
    fs::Metadata,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};

/// How a [`Drive`] says that something failed. Both kinds say the same.
pub use rustix::io::Errno;

pub use self::{
    copy::{Copied, Part},
    look::{Entry, Found, Inside, List, Reach},
    make::New,
    remove::Holding,
    trash::{InTrash, Trashed},
};
use crate::save::Saved;
pub use crate::{
    read::{Over, ReadError},
    write::Sync,
};

/// Which thing it is, whatever its name is now. One that is made later can have the same numbers, but was born later.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, serde::Serialize, serde::Deserialize)]
pub struct Id {
    /// The disk. Only a copy gets from one to another.
    pub dev: u64,
    pub ino: u64,
    /// In nanoseconds since 1970, or 0 where the disk doesn't say.
    pub born: i64,
}
impl From<&Metadata> for Id {
    fn from(it: &Metadata) -> Self {
        let born = it.created().ok().and_then(|at| at.duration_since(UNIX_EPOCH).ok());
        Self { dev: it.dev(), ino: it.ino(), born: born.map_or(0, |since| since.as_nanos() as i64) }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, serde::Serialize, serde::Deserialize)]
pub enum Kind {
    File,
    Folder,
    Link,
    /// A pipe, a socket or a device.
    Other,
}

/// What [`crate::credentials`] says of it.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, serde::Serialize, serde::Deserialize)]
pub enum SignIn {
    No,
    /// A folder above such a place.
    Holds,
    /// It is one, or leads to one, or is private to an agent. Nobody reads or copies it here.
    Is,
}

/// Something on a disk, as it was when somebody looked.
#[derive(Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Thing {
    pub id: Id,
    pub kind: Kind,
    /// Of a file, in bytes. 0 for all else.
    pub size: u64,
    /// In nanoseconds since 1970.
    pub written: i64,
    /// The permission bits of a file or a folder. 0 for all else.
    pub mode: u32,
    /// How many names a file has. 1 for all else.
    pub names: u64,
    /// Where a link leads, as it says it.
    pub link: Option<OsString>,
    /// Another disk or folder is mounted here.
    pub is_mount: bool,
    pub sign_in: SignIn,
}
impl Thing {
    /// Whether that is this very thing, whatever became of it.
    fn is_it(&self, now: &Self) -> bool {
        (self.id, self.kind) == (now.id, now.kind)
    }
    /// Whether that is still this one: the same thing, and a file with the same size, time and permissions. What is in a folder
    /// can have changed, and with it its time.
    pub fn is_still(&self, now: &Self) -> bool {
        let state = |it: &Self| (it.kind == Kind::File).then_some((it.size, it.written, it.mode));
        self.is_it(now) && state(self) == state(now)
    }
}
/// (where a link leads is a path, and this ends in logs)
impl fmt::Debug for Thing {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self { id, kind, size, mode, sign_in, .. } = self;
        write!(f, "{kind:?}({}:{}, {size} bytes, {mode:o}, sign-in: {sign_in:?})", id.dev, id.ino)
    }
}

/// Why something wasn't done.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Hitch {
    /// It isn't there any more.
    Missing,
    /// Something else is there than what was named, or it was changed since. The same for a folder on the way.
    Changed,
    /// Something has the name that it was to get.
    Taken,
    /// The folder that it was to go into isn't there.
    NoFolder,
    /// A folder can't go into itself.
    IntoItself,
    /// It is on another disk, where only a copy gets, or something of another one is in it.
    OtherDisk,
    /// The folder isn't empty, as it was to be.
    NotEmpty,
    /// It is a sign-in, or neither a file nor a folder nor a link.
    Refused,
    NoAccess,
    Full,
    /// Its job was cancelled, or the core is ending.
    Stopped,
    Failed(Errno),
}
impl From<Errno> for Hitch {
    fn from(error: Errno) -> Self {
        match error {
            Errno::NOENT => Self::Missing,
            Errno::LOOP | Errno::NOTDIR => Self::Changed,
            Errno::EXIST => Self::Taken,
            // (what is mounted there can be neither renamed nor removed)
            Errno::XDEV | Errno::BUSY => Self::OtherDisk,
            Errno::NOTEMPTY => Self::NotEmpty,
            Errno::ACCESS | Errno::PERM | Errno::ROFS => Self::NoAccess,
            Errno::NOSPC | Errno::DQUOT => Self::Full,
            error => Self::Failed(error),
        }
    }
}

/// Nothing came of an act on one thing. All is as it was, but for what is `left`.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct NotDone<P = PathBuf> {
    pub why: Hitch,
    /// Where the thing, or something of it, is now: nobody could put it back, or take it away. Mostly under a name of its own
    /// ([`crate::tree::is_unfinished`]).
    pub left: Option<P>,
}
impl<P, E: Into<Hitch>> From<E> for NotDone<P> {
    fn from(why: E) -> Self {
        Self { why: why.into(), left: None }
    }
}
type Done<T> = Result<T, NotDone>;

/// Who lets an act go on. The program has one that is closed when the core ends, a test one that does something meanwhile.
/// Each of its copies is the same one.
pub trait Gate: Clone {
    /// Does all of an act that changes something, or nothing of it: `false`. The end of the core waits until it is through.
    fn through(&self, act: &mut dyn FnMut()) -> bool;
    /// Asked right before each change, after the last look, and before each folder that is listed. `false`: it ends here, takes
    /// away what is half done, and says how far it came.
    fn goes_on(&self) -> bool;
}

/// What the acts need of a disk. A folder that is open stays the same one, whatever has its name by then, and no name in it is
/// followed if it is a link. Opening one asks nothing of it: only reading its names needs the permission to read.
pub trait Drive {
    type Folder;
    type File;

    /// The folder at exactly this path. One that is reached through a link is `LOOP`, and one that can't be searched `ACCESS`.
    fn open(&mut self, path: &Path) -> Result<Self::Folder, Errno>;
    fn enter(&mut self, within: &Self::Folder, name: &OsStr) -> Result<Self::Folder, Errno>;
    /// Where a path leads, and the thing there. Links are followed.
    fn real(&mut self, path: &Path) -> Result<(PathBuf, Thing), Errno>;
    fn about(&mut self, within: &Self::Folder, name: &OsStr) -> Result<Thing, Errno>;
    /// The first `most` names in a folder, in the order of their bytes, and whether there are more.
    fn names(&mut self, folder: &Self::Folder, most: usize) -> Result<(Vec<OsString>, bool), Errno>;

    // ---- Each of these is `EXIST` if something has the name. The user's own mask narrows a mode.
    fn new_folder(&mut self, within: &Self::Folder, name: &OsStr, mode: u32) -> Result<(), Errno>;
    fn new_link(&mut self, within: &Self::Folder, name: &OsStr, to: &OsStr) -> Result<(), Errno>;
    fn new_file(&mut self, within: &Self::Folder, name: &OsStr, mode: u32) -> Result<Self::File, Errno>;
    fn rename(&mut self, from: (&Self::Folder, &OsStr), to: (&Self::Folder, &OsStr)) -> Result<(), Errno>;

    // ---- files that are open
    fn file(&mut self, within: &Self::Folder, name: &OsStr) -> Result<Self::File, Errno>;
    /// What an open file is by now.
    fn about_file(&mut self, file: &Self::File) -> Result<Thing, Errno>;
    /// 0 at its end.
    fn read(&mut self, file: &mut Self::File, into: &mut [u8]) -> Result<usize, Errno>;
    fn write(&mut self, file: &mut Self::File, bytes: &[u8]) -> Result<(), Errno>;
    /// Exactly these permissions.
    fn set_mode(&mut self, of: Open<'_, Self>, mode: u32) -> Result<(), Errno>;
    fn sync(&mut self, of: Open<'_, Self>, how: Sync) -> Result<(), Errno>;

    // ---- what goes for good
    /// Of anything but a folder.
    fn unlink(&mut self, within: &Self::Folder, name: &OsStr) -> Result<(), Errno>;
    /// Of an empty one.
    fn remove_folder(&mut self, within: &Self::Folder, name: &OsStr) -> Result<(), Errno>;
    /// Lets the user open and change a folder of theirs, to remove it.
    fn unlock(&mut self, within: &Self::Folder, name: &OsStr) -> Result<(), Errno>;

    // ---- whole acts of its own
    /// A file, by the rules of [`crate::read`].
    fn read_whole(&mut self, path: &Path, most: usize, over: Over) -> Result<Whole, ReadError>;
    /// [`crate::save`], if what is there has this SHA-256. `None`: if nothing is there. Neither may be larger than `most`.
    fn save(&mut self, to: &Path, text: &[u8], instead_of: Option<[u8; 32]>, most: usize) -> Saved;
    fn bin(&self) -> Bin;
    /// Into the [`Bin::Systems`], and where it is there, if that is said.
    fn trash(&mut self, path: &Path) -> Result<Option<PathBuf>, Errno>;

    /// A name that nothing here has.
    fn nonce(&mut self) -> String;
    /// The user's day and hour, as `2026-12-24T18:30:00`.
    fn local_time(&self) -> String;
}

/// Something that is open.
pub enum Open<'a, D: Drive + ?Sized> {
    Folder(&'a D::Folder),
    File(&'a D::File),
}

/// Which Trash there is.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Bin {
    /// A folder as freedesktop.org has it, with `files` and `info` in it. It is made if it isn't there.
    Folder(PathBuf),
    /// The system does it: [`Drive::trash`].
    Systems,
}

/// All of a file, or its start or end.
pub struct Whole {
    pub bytes: Vec<u8>,
    /// Whether there is more of it than `bytes`.
    pub cut: bool,
    pub real: PathBuf,
    pub is: Thing,
}

/// A worker's hands: a disk, and who lets them go on.
pub struct Acts<D, G> {
    pub drive: D,
    pub gate: G,
}

impl<D: Drive, G: Gate> Acts<D, G> {
    /// Does all of this act, or nothing of it: `stopped`.
    fn through<T>(&mut self, act: impl FnOnce(&mut Self) -> T, stopped: impl FnOnce() -> T) -> T {
        let (gate, mut act, mut done) = (self.gate.clone(), Some(act), None);
        gate.through(&mut || {
            if let Some(act) = act.take() {
                done = Some(act(self));
            }
        });
        done.unwrap_or_else(stopped)
    }
    fn act<T>(&mut self, act: impl FnOnce(&mut Self) -> Done<T>) -> Done<T> {
        self.through(act, || Err(Hitch::Stopped.into()))
    }
    /// Before each change.
    fn step(&self) -> Result<(), Hitch> {
        if self.gate.goes_on() { Ok(()) } else { Err(Hitch::Stopped) }
    }

    /// The folder that a thing is in, and its name there.
    fn above<'p>(&mut self, path: &'p Path) -> Result<(D::Folder, &'p OsStr), Hitch> {
        let (Some(folder), Some(name)) = (path.parent(), path.file_name()) else { return Err(Hitch::Refused) };
        Ok((self.drive.open(folder)?, name))
    }
    /// The same for something that is to come there.
    fn above_new<'p>(&mut self, path: &'p Path) -> Result<(D::Folder, &'p OsStr), Hitch> {
        self.above(path).map_err(|why| if why == Hitch::Missing { Hitch::NoFolder } else { why })
    }
    /// Whether that thing is still there.
    fn look(&mut self, (folder, name): (&D::Folder, &OsStr), is: &Thing) -> Result<Thing, Hitch> {
        let now = self.drive.about(folder, name)?;
        if is.is_still(&now) { Ok(now) } else { Err(Hitch::Changed) }
    }
    fn is_free(&mut self, folder: &D::Folder, name: &OsStr) -> Result<(), Hitch> {
        match self.drive.about(folder, name) {
            Err(Errno::NOENT) => Ok(()),
            there => there.map_or_else(|why| Err(why.into()), |_| Err(Hitch::Taken)),
        }
    }
    /// A name for something that isn't finished: [`crate::tree::is_unfinished`].
    fn aside(&mut self) -> OsString {
        format!(".tmp-{}", self.drive.nonce()).into()
    }

    /// Gives the thing this name, if nothing has it, and looks whether it was the one that was meant. If somebody was faster,
    /// theirs goes back. `to_path`: where that is.
    fn rename(&mut self, is: &Thing, from: (&D::Folder, &OsStr), to: (&D::Folder, &OsStr), to_path: &Path) -> Done<()> {
        self.step()?;
        // (there is nothing else that is wrong with such a rename)
        self.drive.rename(from, to).map_err(|why| if why == Errno::INVAL { Hitch::IntoItself } else { why.into() })?;
        if self.drive.about(to.0, to.1).is_ok_and(|now| is.is_it(&now)) {
            return Ok(());
        }
        let left = self.drive.rename(to, from).is_err().then(|| to_path.into());
        Err(NotDone { why: Hitch::Changed, left })
    }

    /// All of a file, by the rules of [`crate::read`]: links are followed, and a sign-in is never read.
    pub fn read(&mut self, path: &Path, most: usize, over: Over) -> Result<Whole, ReadError> {
        self.drive.read_whole(path, most, over)
    }
    /// [`Drive::save`]. `None`: it is too late for it.
    pub fn save(&mut self, to: &Path, text: &[u8], instead_of: Option<[u8; 32]>, most: usize) -> Option<Saved> {
        self.through(|it| Some(it.drive.save(to, text, instead_of, most)), || None)
    }
}
