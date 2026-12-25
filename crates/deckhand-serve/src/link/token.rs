//! What only this run of the core may leave in the runtime folder: `window.token`, by which its window proves that it may read
//! this user's files, and `core.sock`. Both are there for as long as the core can be asked something.
//!
//! Cores with other data folders can have the same runtime folder. So whoever looks whether one is there, or puts something
//! there or takes it away, has the lock of that folder ([`deckhand_os::lock`]) while it does.

use std::{
    fs::{self, File},
    io::{self, Write},
    os::{
        fd::OwnedFd,
        unix::fs::{FileTypeExt, MetadataExt, OpenOptionsExt},
    },
    path::{Path, PathBuf},
    thread,
    time::Duration,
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

/// What a core has in the runtime folder. It is taken away when this is dropped, so then too its lock is needed.
#[derive(Debug)]
pub struct Ours {
    place: PathBuf,
    names: Vec<Name>,
}

impl Ours {
    /// `place`: [`places::prepare_run`]. Before anything is written there: takes away a dead core's socket. If somebody listens on
    /// it, everything in the folder is theirs.
    pub fn new(place: &Path) -> Result<Self, String> {
        let path = place.join(places::CORE_SOCKET);
        match path.symlink_metadata() {
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(format!("{}: {e}", path.display())),
            Ok(about) => {
                if about.file_type().is_socket() {
                    is_dead(&path)?;
                }
                fs::remove_file(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            }
        }
        Ok(Self { place: place.into(), names: vec![] })
    }
    /// The window's token, where the window finds it. Whatever was there is replaced and never written into, so a link in its
    /// place leads nobody's token anywhere.
    pub fn publish(&mut self, token: &Secret) -> Result<(), String> {
        let path = self.place.join(places::WINDOW_TOKEN);
        let new = path.with_extension("new");
        let write = || {
            // (of a core that was killed just here)
            fs::remove_file(&new).or_else(|e| if e.kind() == io::ErrorKind::NotFound { Ok(()) } else { Err(e) })?;
            let mut file = File::options().write(true).create_new(true).mode(0o600).custom_flags(libc::O_NOFOLLOW).open(&new)?;
            file.write_all(token.reveal().as_bytes())?;
            fs::rename(&new, &path)?;
            Name::of(path.clone())
        };
        self.names.push(write().map_err(|e| format!("{} can't be written: {e}", path.display()))?);
        Ok(())
    }
    /// `core.sock`: from here on clients come.
    pub fn listen(&mut self) -> Result<OwnedFd, String> {
        let path = self.place.join(places::CORE_SOCKET);
        let listens = || Ok((sock::listen(&path)?, Name::of(path.clone())?));
        let (socket, name) = listens().map_err(|e: io::Error| format!("{}: {e}", path.display()))?;
        self.names.push(name);
        Ok(socket)
    }
    /// Nobody can say whose they are by now, so they stay. Whoever comes next replaces them.
    pub fn leave(self) {
        self.names.into_iter().for_each(std::mem::forget);
    }
}

/// Whether nobody listens there any more. Only a refusal says so: whatever else goes wrong can be this process's own trouble.
fn is_dead(path: &Path) -> Result<(), String> {
    // (macOS refuses also if too many wait to be let in, and whoever lives lets them in soon)
    const ASKED: u32 = if cfg!(target_os = "macos") { 5 } else { 1 };
    for n in 1..=ASKED {
        match sock::connect(path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(e) if e.kind() == io::ErrorKind::ConnectionRefused && n == ASKED => return Ok(()),
            Err(e) if e.kind() == io::ErrorKind::ConnectionRefused => thread::sleep(Duration::from_millis(20)),
            Ok(_) => break,
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
            Err(e) => return Err(format!("nobody can tell whether a core listens on {}: {e}", path.display())),
        }
    }
    Err(format!("another core listens on {}", path.display()))
}
