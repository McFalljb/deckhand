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

use std::{
    ffi::{OsStr, OsString},
    fmt,
    path::{Path, PathBuf},
};

/// How a [`Drive`] says that something failed. Both kinds say the same.
pub use rustix::io::Errno;

use crate::{read::ReadError, save::Saved};
pub use crate::read::Over;

/// Which thing it is, whatever its name is now. One that is made later can have the same numbers, but was born later.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, serde::Serialize, serde::Deserialize)]
pub struct Id {
    /// The disk. A move goes from one to another only as a copy.
    pub dev: u64,
    pub ino: u64,
    /// In nanoseconds since 1970, or 0 where the disk doesn't say.
    pub born: i64,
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
    /// It is one, or is private to an agent. Nobody reads or copies it here.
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
    pub sign_in: SignIn,
}
impl Thing {
    /// Whether that is still this one: the same thing, and a file with the same size, time and permissions. What is in a folder
    /// can have changed, and with it its time.
    pub fn is_still(&self, now: &Self) -> bool {
        let state = |it: &Self| (it.kind == Kind::File).then_some((it.size, it.written, it.mode));
        (self.id, self.kind) == (now.id, now.kind) && state(self) == state(now)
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
    /// It is on another disk. Only a copy gets there.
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

/// Nothing came of an act on one thing. All is as it was, but for what is `left`.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct NotDone<P = PathBuf> {
    pub why: Hitch,
    /// Where something of it still is, under a name of its own ([`crate::tree::is_unfinished`]): nobody could take it away, or
    /// put it back.
    pub left: Option<P>,
}

/// Who lets an act go on. The program has one that is closed when the core ends, a test one that does something meanwhile.
pub trait Gate {
    /// Does all of an act that changes something, or nothing of it: `false`. The end of the core waits until it is through.
    fn through(&self, act: &mut dyn FnMut()) -> bool;
    /// Asked before each change, right after the look before it, and before each folder that is read. `false`: it ends here,
    /// takes away what is half done, and says how far it came.
    fn goes_on(&self) -> bool;
}

/// What the acts need of a disk. A folder that is open stays the same one, whatever has its name by then, and no name in it is
/// followed if it is a link.
pub trait Drive {
    type Folder;
    type File;

    /// The folder at exactly this path. One that is reached through a link is `LOOP`.
    fn open(&mut self, path: &Path) -> Result<Self::Folder, Errno>;
    /// A folder in this one.
    fn enter(&mut self, within: &Self::Folder, name: &OsStr) -> Result<Self::Folder, Errno>;
    /// Where a path leads, and the thing there. Links are followed.
    fn real(&mut self, path: &Path) -> Result<(PathBuf, Thing), Errno>;
    fn about(&mut self, within: &Self::Folder, name: &OsStr) -> Result<Thing, Errno>;
    /// The names in a folder, sorted. If there are more than `most`, the second is true, and which ones these are is the disk's.
    fn names(&mut self, folder: &Self::Folder, most: usize) -> Result<(Vec<OsString>, bool), Errno>;

    // Each of these is `EXIST` if something has the name.
    fn new_folder(&mut self, within: &Self::Folder, name: &OsStr) -> Result<(), Errno>;
    fn new_link(&mut self, within: &Self::Folder, name: &OsStr, to: &OsStr) -> Result<(), Errno>;
    fn new_file(&mut self, within: &Self::Folder, name: &OsStr) -> Result<Self::File, Errno>;
    fn rename(&mut self, from: (&Self::Folder, &OsStr), to: (&Self::Folder, &OsStr)) -> Result<(), Errno>;

    /// A file, to copy it: never a sign-in.
    fn file(&mut self, within: &Self::Folder, name: &OsStr) -> Result<(Self::File, Thing), Errno>;
    fn read(&mut self, file: &mut Self::File, into: &mut [u8]) -> Result<usize, Errno>;
    fn write(&mut self, file: &mut Self::File, bytes: &[u8]) -> Result<(), Errno>;
    fn set_mode(&mut self, of: Open<'_, Self::Folder, Self::File>, mode: u32) -> Result<(), Errno>;
    /// Of a file, a link or anything else but a folder.
    fn unlink(&mut self, within: &Self::Folder, name: &OsStr) -> Result<(), Errno>;
    /// Of an empty one.
    fn remove_folder(&mut self, within: &Self::Folder, name: &OsStr) -> Result<(), Errno>;

    /// All of a file ([`crate::read`]), and what [`crate::save`] does.
    fn read_whole(&mut self, path: &Path, most: usize, over: Over) -> Result<(Vec<u8>, bool, PathBuf, Thing), ReadError>;
    fn save(&mut self, to: &Path, text: &[u8], instead_of: Option<[u8; 32]>) -> Saved;
    /// Into the system's Trash, and where it is there, if that is said.
    fn trash(&mut self, path: &Path) -> Result<Option<PathBuf>, Errno>;
}
/// Something that is open.
pub enum Open<'a, Folder, File> {
    Folder(&'a Folder),
    File(&'a File),
}

/// A worker's hands: a disk, and who lets them go on.
pub struct Acts<'a, D> {
    pub drive: D,
    pub gate: &'a dyn Gate,
}

/// (where a link leads is a path, and this ends in logs)
impl fmt::Debug for Thing {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?}({} {}, {} bytes, {:o})", self.kind, self.id.dev, self.id.ino, self.size, self.mode)
    }
}
