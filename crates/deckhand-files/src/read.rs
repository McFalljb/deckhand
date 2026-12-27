//! Reading a file: opened without waiting, looked at, and only then read, up to a limit.
//!
//! Everything that can refuse a file does so between the open and the first byte, about the file that is open.
//! What a path led to a moment earlier says nothing.

use std::{
    ffi::OsStr,
    fmt,
    fs::{File, Metadata},
    io::{self, Read, Seek, SeekFrom},
    os::unix::fs::FileExt,
    os::{
        fd::{AsFd, BorrowedFd},
        unix::fs::MetadataExt,
    },
    path::{Path, PathBuf},
};

use rustix::{
    fs::{CWD, Mode, OFlags},
    io::Errno,
};

use crate::credentials::Credentials;

/// Whether somebody can read it. v1's rule (`looks_binary`): by its beginning, no zero, and few other bytes that no text has. (A letter that is cut in two
/// there counts, too: up to three bytes, of over 800 that it takes.)
pub fn is_text(bytes: &[u8]) -> bool {
    let head = &bytes[..bytes.len().min(8192)];
    let odd = head.iter().filter(|byte| **byte < b' ' && !matches!(byte, b'\n' | b'\r' | b'\t' | 0x1b | 0x0c | 0x08)).count();
    let invalid = head.utf8_chunks().map(|chunk| chunk.invalid().len()).sum::<usize>();
    !head.contains(&0) && (odd + invalid) * 10 <= head.len()
}

/// Who the file belongs to, which decides what is asked of it. There is no default: a reader has to say.
#[derive(Clone, Copy)]
pub enum Of<'a> {
    /// Deckhand's own state: the user's file, not another's.
    Deckhand,
    /// A copy that Deckhand made to stay as it is. It has no second name either, through which it could change.
    Copy,
    /// Anyone's, a project's or an agent's: refused if it is a credential.
    Anyone(&'a Credentials),
    /// Anyone's, whose text is remembered or shown to others: refused if it is a secret of any kind ([`Credentials::is_secret`]), or if it
    /// isn't right in `within`, a folder as [`real_path`] says it.
    Remembered { within: Option<&'a Path>, credentials: &'a Credentials },
    /// A chat, which is in an agent's folder where [`Of::Anyone`] sees nothing: refused if it is a sign-in under another
    /// name, or if it isn't below `root`, the folder of that agent's chats as [`real_path`] says it.
    Chat { root: &'a Path, credentials: &'a Credentials },
    /// The sign-in file itself, for the code that has to use it.
    SignIn,
}
impl Of<'_> {
    /// Whether what has this name is refused for that alone.
    fn refuses(self, path: &Path) -> bool {
        match self {
            Self::Anyone(credentials) => credentials.is_credential_file(path),
            Self::Remembered { credentials, .. } => credentials.is_credential_file(path) || credentials.is_secret_place(path),
            _ => false,
        }
    }
}

/// Whether a symbolic link at the path's end is followed.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Links {
    Follow,
    Refuse,
}

/// What happens to a file that is larger than the limit.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Over {
    Refuse,
    /// Its start is enough.
    Head,
    /// Its end is enough.
    Tail,
}

#[derive(Debug)]
pub enum ReadError {
    Missing,
    /// A symbolic link where none may be.
    Link,
    /// A folder, a pipe, a socket or a device.
    NotAFile,
    /// Deckhand's own file, but another user's.
    NotOurs,
    /// Deckhand's own copy, but with a second name somewhere.
    HardLinked,
    Credential,
    /// It isn't below the folder that it should be in.
    Elsewhere,
    TooLarge,
    /// It changed while it was read.
    Changed,
    Io(io::Error),
}

impl fmt::Display for ReadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Missing => "there is no such file",
            Self::Link => "it is a symbolic link",
            Self::NotAFile => "it is not a file",
            Self::NotOurs => "it belongs to another user",
            Self::HardLinked => "it has a second name",
            Self::Credential => "it is a credentials file, which Deckhand never opens",
            Self::Elsewhere => "it leads out of its folder",
            Self::TooLarge => "it is too large",
            Self::Changed => "it changed while it was read",
            Self::Io(error) => return error.fmt(f),
        })
    }
}

impl std::error::Error for ReadError {}

impl From<io::Error> for ReadError {
    fn from(error: io::Error) -> Self {
        match error.raw_os_error().map(Errno::from_raw_os_error) {
            Some(Errno::NOENT) => Self::Missing,
            Some(Errno::LOOP) => Self::Link,
            _ => Self::Io(error),
        }
    }
}

impl From<Errno> for ReadError {
    fn from(error: Errno) -> Self {
        io::Error::from(error).into()
    }
}

/// What tells one state of a file from another without reading it.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Stamp {
    pub dev: u64,
    pub ino: u64,
    pub size: u64,
    /// When it was written, in nanoseconds since 1970.
    pub written: i128,
    /// Its permission bits.
    pub mode: u32,
}

impl From<&Metadata> for Stamp {
    fn from(file: &Metadata) -> Self {
        Self { dev: file.dev(), ino: file.ino(), size: file.size(), written: i128::from(file.mtime()) * 1_000_000_000 + i128::from(file.mtime_nsec()), mode: file.mode() & 0o7777 }
    }
}

/// A file that may be read: regular, and refused by none of the rules it was opened under.
#[derive(Debug)]
pub struct Opened {
    file: File,
    stamp: Stamp,
    owner: u32,
    real: PathBuf,
}

/// What was read of a file.
#[derive(Debug)]
pub struct Contents {
    pub bytes: Vec<u8>,
    /// Whether there is more of it than `bytes`.
    pub cut: bool,
}

/// Opens the file at `path` to read it. It never waits, not for a pipe either.
pub fn open(path: &Path, links: Links, of: Of) -> Result<Opened, ReadError> {
    // (whatever is there: a link isn't followed from such a name, and nobody makes a file that can't be read)
    if of.refuses(path) {
        return Err(ReadError::Credential);
    }
    open_at(CWD, path.as_os_str(), links, of)
}

/// Opens `name` in an open folder. `name` has no slash in it.
pub fn open_in(dir: BorrowedFd, name: &OsStr, links: Links, of: Of) -> Result<Opened, ReadError> {
    if !is_name(name) {
        return Err(ReadError::Missing);
    }
    open_at(dir, name, links, of)
}

/// Whether `name` is a single name of something in a folder.
pub(crate) fn is_name(name: &OsStr) -> bool {
    !matches!(name.as_encoded_bytes(), b"" | b"." | b"..") && !name.as_encoded_bytes().contains(&b'/')
}

fn open_at(dir: BorrowedFd, path: &OsStr, links: Links, of: Of) -> Result<Opened, ReadError> {
    let mut flags = OFlags::RDONLY | OFlags::NONBLOCK | OFlags::CLOEXEC | OFlags::NOCTTY;
    if links == Links::Refuse {
        flags |= OFlags::NOFOLLOW;
    }
    let file = File::from(rustix::fs::openat(dir, path, flags, Mode::empty()).map_err(|why| match why {
        // (nobody opens a socket like that: Linux says the one, a Mac the other)
        Errno::NXIO | Errno::OPNOTSUPP => ReadError::NotAFile,
        why => why.into(),
    })?);
    let about = file.metadata()?;
    if !about.is_file() {
        return Err(ReadError::NotAFile);
    }
    match of {
        Of::Deckhand | Of::Copy if about.uid() != rustix::process::geteuid().as_raw() => return Err(ReadError::NotOurs),
        Of::Copy if about.nlink() > 1 => return Err(ReadError::HardLinked),
        Of::Anyone(credentials) | Of::Remembered { credentials, .. } | Of::Chat { credentials, .. } if credentials.is_sign_in((&about).into()) => return Err(ReadError::Credential),
        _ => {}
    }
    // (where the open file is can't be told once it is deleted: then there is no such file)
    let real = real_path(file.as_fd())?;
    match of {
        _ if of.refuses(&real) => return Err(ReadError::Credential),
        Of::Remembered { within: Some(within), .. } if real.parent() != Some(within) => return Err(ReadError::Elsewhere),
        Of::Chat { root, .. } if !real.starts_with(root) => return Err(ReadError::Elsewhere),
        _ => {}
    }
    Ok(Opened { stamp: Stamp::from(&about), owner: about.uid(), file, real })
}

impl Opened {
    /// Where the file is, with no link in the path. A rule of the caller's own asks this before it reads. Of a
    /// file with several names a Mac may say any.
    pub fn real(&self) -> &Path {
        &self.real
    }

    pub fn stamp(&self) -> Stamp {
        self.stamp
    }

    /// The user whom it belongs to.
    pub(crate) fn owner(&self) -> u32 {
        self.owner
    }

    pub(crate) fn file(&self) -> &File {
        &self.file
    }

    /// The file itself, to read it in pieces.
    pub fn into_file(self) -> File {
        self.file
    }

    /// Reads it, at most `most` bytes. A file that says it is empty is read all the same: those in Linux's
    /// `/proc` do.
    pub fn read(&mut self, most: usize, over: Over) -> Result<Contents, ReadError> {
        let limit = most as u64;
        if over == Over::Refuse && self.stamp.size > limit {
            return Err(ReadError::TooLarge);
        }
        let start = if over == Over::Tail { self.stamp.size.saturating_sub(limit) } else { 0 };
        self.file.seek(SeekFrom::Start(start))?;
        let mut bytes = Vec::with_capacity(self.stamp.size.min(limit) as usize + 1);
        // one more than allowed tells whether there is more
        self.file.by_ref().take(limit.saturating_add(1)).read_to_end(&mut bytes)?;
        let longer = bytes.len() > most;
        if longer && over == Over::Refuse {
            return Err(ReadError::TooLarge);
        }
        bytes.truncate(most);
        assert!(bytes.len() <= most, "a read stays within its limit");
        Ok(Contents { bytes, cut: start > 0 || longer })
    }

    /// Reads all of it, and fails if it changed meanwhile: for a file whose text is written back.
    pub fn read_unchanged(&mut self, most: usize) -> Result<Vec<u8>, ReadError> {
        let contents = self.read(most, Over::Refuse); // (one that has grown too large has changed)
        if Stamp::from(&self.file.metadata()?) != self.stamp {
            return Err(ReadError::Changed);
        }
        Ok(contents?.bytes)
    }
}

/// At most `most` bytes of an open file from this one on. Fewer only at its end.
pub fn part(file: &File, from: u64, most: usize) -> Result<Vec<u8>, ReadError> {
    let mut bytes = vec![0; most.min(usize::try_from(file.metadata()?.len().saturating_sub(from)).unwrap_or(most))];
    let mut read = 0;
    while read < bytes.len() {
        match file.read_at(&mut bytes[read..], from + read as u64) {
            Ok(0) => break,
            Ok(n) => read += n,
            Err(why) if why.kind() == io::ErrorKind::Interrupted => {}
            Err(why) => return Err(why.into()),
        }
    }
    bytes.truncate(read);
    Ok(bytes)
}

/// Deckhand's own file, whole. `None` if there is none.
pub fn read_own(path: &Path, most: usize) -> Result<Option<Vec<u8>>, ReadError> {
    match open(path, Links::Refuse, Of::Deckhand).and_then(|mut file| file.read_unchanged(most)) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(ReadError::Missing) => Ok(None),
        Err(error) => Err(error),
    }
}

/// Where an open file or folder is now.
pub fn real_path(file: BorrowedFd) -> Result<PathBuf, ReadError> {
    use std::os::unix::ffi::OsStringExt;
    #[cfg(target_vendor = "apple")]
    let path = rustix::fs::getpath(file)?.into_bytes();
    #[cfg(not(target_vendor = "apple"))]
    let path = {
        use std::os::fd::AsRawFd;
        if rustix::fs::fstat(file)?.st_nlink == 0 {
            return Err(ReadError::Missing);
        }
        rustix::fs::readlinkat(CWD, format!("/proc/self/fd/{}", file.as_raw_fd()), Vec::new())?.into_bytes()
    };
    Ok(std::ffi::OsString::from_vec(path).into())
}
