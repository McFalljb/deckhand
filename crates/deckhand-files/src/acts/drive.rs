//! What the acts need of a disk.

use std::{
    ffi::{OsStr, OsString},
    path::{Path, PathBuf},
};

use super::{Errno, Id, Over, ReadError, SavePolicy, Saved, SignIn, Sync, Thing};

/// A folder that is open stays the same one, whatever has its name by then, and no name in it is
/// followed if it is a link. Opening one asks nothing of it: only reading its names needs the permission to read.
pub trait Drive {
    type Folder;
    type File;

    /// The folder at exactly this path. One that is reached through a link is `LOOP`, and one that can't be searched `ACCESS`.
    fn open(&mut self, path: &Path) -> Result<Self::Folder, Errno>;
    fn enter(&mut self, within: &Self::Folder, name: &OsStr) -> Result<Self::Folder, Errno>;
    /// Pin a coherent set of service log names. Never wait for the writer; drop the folder to unlock.
    fn share_logs(&mut self, folder: Self::Folder) -> Result<Self::Folder, Errno>;
    /// Where a path leads, and the thing there. Links are followed.
    fn real(&mut self, path: &Path) -> Result<(PathBuf, Thing), Errno>;
    /// Whether the effective user can write here now. A hint, never permission for a later write.
    fn writable(&mut self, path: &Path) -> bool;
    fn about(&mut self, within: &Self::Folder, name: &OsStr) -> Result<Thing, Errno>;
    /// The first `most` names in a folder, in the order of their bytes, and whether there are more.
    fn names(&mut self, folder: &Self::Folder, most: usize) -> Result<(Vec<OsString>, bool), Errno> {
        self.names_after(folder, None, most)
    }
    /// The same of those that come after this one.
    fn names_after(&mut self, folder: &Self::Folder, after: Option<&OsStr>, most: usize) -> Result<(Vec<OsString>, bool), Errno>;

    /// Whether two names in it that differ only in their case are one. When in doubt, as the system usually has it.
    fn ignores_case(&mut self, folder: &Self::Folder) -> bool;

    /// Where an open folder is by now, whoever has moved it. If that can't be told: where it was when it was opened.
    fn path(&mut self, folder: &Self::Folder) -> PathBuf;

    // ---- Each of these is `EXIST` if something has the name. The user's own mask narrows a mode.
    fn new_folder(&mut self, within: &Self::Folder, name: &OsStr, mode: u32) -> Result<(), Errno>;
    fn new_link(&mut self, within: &Self::Folder, name: &OsStr, to: &OsStr) -> Result<(), Errno>;
    fn new_file(&mut self, within: &Self::Folder, name: &OsStr, mode: u32) -> Result<Self::File, Errno>;
    fn rename(&mut self, from: (&Self::Folder, &OsStr), to: (&Self::Folder, &OsStr)) -> Result<(), Errno>;
    /// Each gets the other's name, in one step. A disk that can't do that says so, and does nothing.
    fn exchange(&mut self, a: (&Self::Folder, &OsStr), b: (&Self::Folder, &OsStr)) -> Result<(), Errno>;
    /// Writes a name in another way that this disk takes for the same. It may do nothing, and say so by nothing.
    fn respell(&mut self, within: &Self::Folder, name: &OsStr, new: &OsStr) -> Result<(), Errno>;

    // ---- files and folders that are open
    /// What it is by now, whatever its name is.
    fn about_open(&mut self, of: Open<'_, Self>) -> Result<Thing, Errno>;
    fn file(&mut self, within: &Self::Folder, name: &OsStr) -> Result<Self::File, Errno>;
    /// 0 at its end.
    fn read(&mut self, file: &mut Self::File, into: &mut [u8]) -> Result<usize, Errno>;
    fn write(&mut self, file: &mut Self::File, bytes: &[u8]) -> Result<(), Errno>;
    /// Exactly these permissions.
    fn set_mode(&mut self, of: Open<'_, Self>, mode: u32) -> Result<(), Errno>;
    fn sync(&mut self, of: Open<'_, Self>, how: Sync) -> Result<(), Errno>;

    // ---- what goes for good
    /// Of anything but a folder, and never by a name that others know ([`super::is_own`]): that can be another thing's by now.
    fn unlink(&mut self, within: &Self::Folder, name: &OsStr) -> Result<(), Errno>;
    /// Of an empty one.
    fn remove_folder(&mut self, within: &Self::Folder, name: &OsStr) -> Result<(), Errno>;

    // ---- whole acts of its own
    /// A file, by the rules of [`crate::read`].
    fn read_whole(&mut self, path: &Path, most: usize, over: Over) -> Result<Whole, ReadError>;
    /// All of a file, by [`crate::read::Of::Remembered`]. `within`: the real folder that it has to be right in, and then no link at its end
    /// is followed either.
    fn read_to_remember(&mut self, path: &Path, within: Option<&Path>, most: usize) -> Result<Whole, ReadError>;
    /// Opens a chat, by [`crate::read::Of::Chat`]. `root`: the real folder of the harness's chats.
    fn chat(&mut self, path: &Path, root: &Path) -> Result<Self::File, ReadError>;
    /// So much of an open file from this byte on. Fewer only at its end.
    fn part(&mut self, file: &Self::File, from: u64, most: usize) -> Result<Vec<u8>, ReadError>;
    /// [`crate::save`], if this is there, and `within` this very folder. `None`: if nothing is, and whatever folder that is. Neither text may
    /// be larger than `most`. `policy`: whether to keep existing permissions or write the replacement temporary file `0o600`.
    fn save(&mut self, to: &Path, text: &[u8], instead_of: Option<Was>, within: Option<Id>, most: usize, policy: SavePolicy) -> Saved;
    /// Whether this Trash tells where every item goes, without making its folders yet.
    fn promises_restore(&self) -> bool;
    /// (Its folders stay, once they are made. `EXIST`: something else is in the place of one.)
    fn bin(&mut self) -> Result<Bin, Errno>;
    /// Into the [`Bin::Systems`], and where it is there, if that is said.
    fn trash(&mut self, path: &Path) -> Result<Option<PathBuf>, Errno>;

    /// Whether a path is a sign-in's, or that of a key or another secret ([`crate::credentials`]), whatever is there.
    fn is_secret(&self, path: &Path) -> bool;
    /// How secret what is there is by its name alone.
    fn class(&self, path: &Path) -> SignIn;
    /// A name that nothing here has.
    fn nonce(&mut self) -> String;
    /// The user's day and hour, as `2026-12-24T18:30:00`.
    fn local_time(&self) -> String;
}

/// The file that a save replaces.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Was {
    /// The SHA-256 of its text.
    pub hash: [u8; 32],
    /// Only this very one, and not another with the same text.
    pub is: Option<Id>,
}
/// Something that is open.
pub enum Open<'a, D: Drive + ?Sized> {
    Folder(&'a D::Folder),
    File(&'a D::File),
}

/// Which Trash there is.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Bin {
    /// Folders as freedesktop.org has them. They are there, and this is where they really are.
    Folders { files: PathBuf, info: PathBuf },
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
