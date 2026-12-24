//! What only this run of the core may leave in the runtime folder: `window.token`, by which its window proves that it may read
//! this user's files, and `core.sock`. Both are there for as long as the core can be asked something. Whoever has the core's lock
//! writes and removes them, so they go before the lock does.

use std::{
    fs::{self, File},
    io::{self, Write},
    os::{
        fd::{AsFd, BorrowedFd, OwnedFd},
        unix::fs::{FileTypeExt, MetadataExt, OpenOptionsExt},
    },
    path::{Path, PathBuf},
};

use deckhand_os::{places, sock};
use deckhand_protocol::text::Secret;

/// A name in the runtime folder that leads to something of ours. It is taken away again when this is dropped, unless it leads
/// to something else by then.
#[derive(Debug)]
struct Name {
    path: PathBuf,
    is: Is,
}
/// What tells a file from every other. (Its number is used again as soon as it is gone.)
type Is = (u64, u64, i64, i64);
impl Name {
    fn of(path: PathBuf) -> io::Result<Self> {
        Ok(Self { is: Self::is(&path)?, path })
    }
    fn is(path: &Path) -> io::Result<Is> {
        path.symlink_metadata().map(|about| (about.dev(), about.ino(), about.ctime(), about.ctime_nsec()))
    }
}
impl Drop for Name {
    fn drop(&mut self) {
        if Self::is(&self.path).is_ok_and(|is| is == self.is) {
            let _ = fs::remove_file(&self.path);
        }
    }
}

/// The window's token, where the window finds it.
#[derive(Debug)]
pub struct Published(#[expect(dead_code, reason = "it is there until this is dropped")] Name);

impl Published {
    /// `place`: [`places::prepare_run`]. Whatever was there is replaced and never written into, so a link in its place leads
    /// nobody's token anywhere.
    pub fn new(place: &Path, token: &Secret) -> Result<Self, String> {
        let path = place.join(places::WINDOW_TOKEN);
        let new = path.with_extension("new");
        let write = || {
            // (of a core that was killed just here)
            fs::remove_file(&new).or_else(|e| if e.kind() == io::ErrorKind::NotFound { Ok(()) } else { Err(e) })?;
            let mut file = File::options().write(true).create_new(true).mode(0o600).custom_flags(libc::O_NOFOLLOW).open(&new)?;
            file.write_all(token.reveal().as_bytes())?;
            fs::rename(&new, &path)?;
            Name::of(path.clone())
        };
        write().map(Self).map_err(|e| format!("{} can't be written: {e}", path.display()))
    }
}

/// `core.sock`.
#[derive(Debug)]
pub struct Listening {
    socket: OwnedFd,
    #[expect(dead_code, reason = "it is there until this is dropped")]
    name: Name,
}

impl Listening {
    /// Before anything is written there: takes away a dead core's socket. If somebody listens on it, another core has this
    /// runtime folder with another data folder, and everything in it is that one's.
    pub fn make_room(place: &Path) -> Result<(), String> {
        let path = place.join(places::CORE_SOCKET);
        let wrong = |e: io::Error| format!("{}: {e}", path.display());
        match path.symlink_metadata() {
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(wrong(e)),
            Ok(about) if about.file_type().is_socket() && sock::connect(&path).map_or_else(|e| e.kind() == io::ErrorKind::WouldBlock, |_| true) => {
                Err(format!("another core listens on {}", path.display()))
            }
            Ok(_) => fs::remove_file(&path).map_err(wrong),
        }
    }
    /// From here on clients come.
    pub fn new(place: &Path) -> Result<Self, String> {
        let path = place.join(places::CORE_SOCKET);
        let wrong = |e: io::Error| format!("{}: {e}", path.display());
        let socket = sock::listen(&path).map_err(wrong)?;
        Ok(Self { socket, name: Name::of(path.clone()).map_err(wrong)? })
    }
}
impl AsFd for Listening {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.socket.as_fd()
    }
}
