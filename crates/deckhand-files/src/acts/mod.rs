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
mod drive;
mod look;
mod make;
mod remove;
mod shift;
mod trash;

use std::{
    ffi::{OsStr, OsString},
    fmt,
    fs::Metadata,
    os::unix::{ffi::OsStrExt, fs::MetadataExt},
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};

/// Folders within folders, in every act: it has each of them open. What is deeper isn't on a list, which says that there is
/// [`Inside::More`], and so nothing is begun with it.
pub const DEPTH_MAX: usize = 256;
/// What the user may do with a folder that something is to be put into, or taken out of.
const OWNERS: u32 = 0o700;

/// How a [`Drive`] says that something failed. Both kinds say the same.
pub use rustix::io::Errno;

pub use self::{
    copy::Copied,
    drive::{Bin, Drive, Open, Was, Whole},
    look::{Entry, Found, Inside, Item, Listed, Page, Reach},
    make::New,
    trash::InTrash,
};
pub use crate::{
    read::{Over, ReadError},
    write::Sync,
};
use crate::{save::Saved, tree::is_unfinished, write::is_nonce};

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

/// What [`crate::credentials`] says of it. Of two names of a file, the later one here is the stricter.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, serde::Serialize, serde::Deserialize)]
pub enum SignIn {
    No,
    /// What the user wrote in an agent's own folder: a prompt, a setting. Whoever sits here may see it, and nobody else is told what it
    /// says ([`Credentials::is_an_agents`](crate::credentials::Credentials::is_an_agents)).
    Agents,
    /// A key, or a file like `.env`. The same, and its text is kept nowhere else, too: in no crash journal
    /// ([`Credentials::is_private`](crate::credentials::Credentials::is_private)).
    Private,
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
    /// Something came into a folder that was to go.
    NotEmpty,
    /// The list isn't whole, so nobody knows what is in it.
    Unlisted,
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
            Errno::CANCELED => Self::Stopped,
            error => Self::Failed(error),
        }
    }
}

/// It isn't done. All is as it was, but for what is `left`, and for what others did meanwhile. (They can have taken the thing right from
/// its new place. Nobody can say where it is then, and nothing is `left`.)
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct NotDone<P = PathBuf> {
    pub why: Hitch,
    pub left: Option<Left<P>>,
}
/// Something is there now that wasn't. It can be whole:
/// - the thing itself, in a folder that somebody moved in the last moment;
/// - or what somebody put in its place then, which went in its stead;
/// - or what is left of a thing that was being removed, under another name;
/// - or what the act was making, under a name that nobody is shown ([`crate::tree::is_unfinished`]).
///
/// Whoever wants to do something with it looks first whether that is the one that the act means.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Left<P = PathBuf> {
    pub at: P,
    /// The one that the act was at, or has made, as it knows it from what it had open. If another is there, that is somebody else's.
    /// `None`: that couldn't be told, so nobody can say whose it is.
    pub id: Option<Id>,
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
    /// Asked right before each change, each start of a program, and each folder that is listed. `false`: it ends here, takes away what is
    /// half done, and says how far it came.
    fn goes_on(&self) -> bool;
    /// Whether its job was cancelled. For whoever waits for something, and asks all the time: a test doesn't count that.
    fn is_stopped(&self) -> bool;
}

/// A worker's hands: a disk, and who lets them go on.
pub struct Acts<D, G> {
    pub drive: D,
    pub gate: G,
}

/// A name in a folder that is open.
type At<'a, F> = (&'a F, &'a OsStr);

/// **Whatever can fail is done before a change. After it an act looks once, by the path that it is going to name, and otherwise only
/// says what is so.** Nothing is undone: whoever put something else there may have done so before the change or after it, and that
/// looks the same. (Only [`Acts::remove`] gives a name back, as long as all of the thing is there.)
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
    fn look(&mut self, at: At<'_, D::Folder>, is: &Thing) -> Result<Thing, Hitch> {
        let now = self.drive.about(at.0, at.1)?;
        if is.is_still(&now) { Ok(now) } else { Err(Hitch::Changed) }
    }
    fn is_free(&mut self, at: At<'_, D::Folder>) -> Result<(), Hitch> {
        match self.drive.about(at.0, at.1) {
            Err(Errno::NOENT) => Ok(()),
            there => there.map_or_else(|why| Err(why.into()), |_| Err(Hitch::Taken)),
        }
    }
    /// The thing, if this path leads to it.
    fn found(&mut self, path: &Path, is: &Thing) -> Option<Thing> {
        let (folder, name) = self.above(path).ok()?;
        self.drive.about(&folder, name).ok().filter(|now| is.is_it(now))
    }

    /// For what this act makes, and may be thrown away: [`crate::tree::is_unfinished`].
    fn aside(&mut self) -> OsString {
        format!(".tmp-{}", self.drive.nonce()).into()
    }
    /// For what was there before and is about to go: everybody sees it, and what it was called. (What has such a name already, since
    /// somebody was killed while they removed it, gets another number, and never a second ending.)
    fn beside(&mut self, name: &OsStr) -> OsString {
        let mut beside = cut(first_name(name));
        beside.push(format!("{REMOVING}{}", self.drive.nonce()));
        beside
    }

    /// Gives the thing this name, where nothing is, so that `path` leads to it. If it doesn't then, somebody was faster: they put
    /// something else in its place, or moved the folder. Then it says where that is which has the name now.
    fn rename(&mut self, is: &Thing, from: At<'_, D::Folder>, to: At<'_, D::Folder>, path: &Path) -> Done<Thing> {
        if !is.is_it(&self.drive.about(from.0, from.1)?) {
            return Err(Hitch::Changed.into());
        }
        // (there is nothing else that is wrong with such a rename)
        self.drive.rename(from, to).map_err(|why| if why == Errno::INVAL { Hitch::IntoItself } else { why.into() })?;
        self.found(path, is).ok_or_else(|| NotDone { why: Hitch::Changed, left: self.left(to, Some(is.id)) })
    }
    /// Where that is which has this name. `id`: which one the act was at. `None`: nothing has it any more.
    fn left(&mut self, at: At<'_, D::Folder>, id: Option<Id>) -> Option<Left> {
        let is_gone = matches!(self.drive.about(at.0, at.1), Err(Errno::NOENT));
        (!is_gone).then(|| Left { at: self.drive.path(at.0).join(at.1), id })
    }

    /// All of a file, by the rules of [`crate::read`]: links are followed, and a sign-in is never read.
    pub fn read(&mut self, path: &Path, most: usize, over: Over) -> Result<Whole, ReadError> {
        self.drive.read_whole(path, most, over)
    }
    /// [`Drive::save`]. `None`: it is too late for it.
    pub fn save(&mut self, to: &Path, text: &[u8], instead_of: Option<Was>, within: Option<Id>, most: usize) -> Option<Saved> {
        self.through(|it| Some(it.drive.save(to, text, instead_of, within, most)), || None)
    }
}

const REMOVING: &str = ".removing-";
/// Whether an act gave something this name, with a number in it that nobody else knows: only by such a name does anything go for good.
pub fn is_own(name: &OsStr) -> bool {
    is_unfinished(name) || first_name(name) != name
}
/// What something was called before somebody began to remove it. Any other name is its own first one.
pub fn first_name(name: &OsStr) -> &OsStr {
    let (start, number) = name.as_bytes().split_at(name.len().saturating_sub(16));
    start.strip_suffix(REMOVING.as_bytes()).filter(|_| is_nonce(number)).map_or(name, OsStr::from_bytes)
}

/// So much of a name that there is room for what comes after it.
fn cut(name: &OsStr) -> OsString {
    const MOST: usize = 200;
    match name.to_str() {
        Some(text) => text[..text.floor_char_boundary(MOST)].into(),
        None => OsStr::from_bytes(&name.as_bytes()[..name.len().min(MOST)]).into(),
    }
}
