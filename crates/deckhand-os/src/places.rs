//! Where Deckhand's folders are, and which of the installed cores is meant. For everybody who has to agree on it: the core,
//! the holder, the command line and the window.
//!
//! Nothing here reads the environment. A program of Deckhand's that somebody starts with a `HOME` of their own finds the
//! same folder, with the same locks and tokens in it, as every other one. Whoever wants another folder says so by name.

use std::ffi::{CStr, OsStr, OsString};
use std::fs::File;
use std::io::{self, Read};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, FileTypeExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use crate::sock;

// ---- the data folder and the runtime folder

/// This user, as the system's list of users has them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Account {
    pub home: PathBuf,
    pub name: OsString,
    pub shell: PathBuf,
}

pub fn account() -> Option<Account> {
    account_with(|entry, buffer, found| {
        // SAFETY: all three are valid for the call, and the buffer's length is said.
        unsafe { libc::getpwuid_r(libc::getuid(), entry, buffer.as_mut_ptr(), buffer.len(), found) }
    })
}

/// `look_up` is `getpwuid_r`, or a test's.
fn account_with(mut look_up: impl FnMut(&mut libc::passwd, &mut [libc::c_char], &mut *mut libc::passwd) -> i32) -> Option<Account> {
    const MOST: usize = 1 << 20;
    // SAFETY: what an entry that was filled in points to is text that ends with a zero, in the buffer, which still lives.
    let text = |at: *mut libc::c_char| (!at.is_null()).then(|| OsStr::from_bytes(unsafe { CStr::from_ptr(at) }.to_bytes()).to_owned());
    let mut size = 4096;
    while size <= MOST {
        let mut buffer = vec![0; size];
        // SAFETY: a passwd of zeros is a valid one, with null pointers in it.
        let mut entry: libc::passwd = unsafe { std::mem::zeroed() };
        let mut found = std::ptr::null_mut();
        match look_up(&mut entry, &mut buffer, &mut found) {
            libc::ERANGE => size *= 2,
            0 if !found.is_null() => {
                let home = PathBuf::from(text(entry.pw_dir)?);
                let account = Account { home, name: text(entry.pw_name).unwrap_or_default(), shell: text(entry.pw_shell).unwrap_or_default().into() };
                return Some(account).filter(|account| account.home.is_absolute());
            }
            _ => return None,
        }
    }
    None
}

/// Where the data folder of a home is, and where it was before Deckhand had its name.
pub fn data_folders(home: &Path) -> [PathBuf; 2] {
    let (place, name) = if cfg!(target_os = "macos") { ("Library/Application Support", "Deckhand") } else { (".local/share", "deckhand") };
    [name, "pi-desk"].map(|name| home.join(place).join(name))
}

/// The data folder of a home. The old one counts if there is no new one, or if both are there and something of Deckhand's
/// still runs in the old one, whose sessions would be lost otherwise. **So the answer can change when that ends:** ask once,
/// before anything is stopped, and hand the answer on.
pub fn data_folder(home: &Path) -> PathBuf {
    let [new, old] = data_folders(home);
    let is_moved = || old.is_symlink() && old.canonicalize().is_ok_and(|to| new.canonicalize().is_ok_and(|new| to == new));
    if old.is_dir() && !is_moved() && (!new.is_dir() || something_answers_in(&old.join("run"))) { old } else { new }
}

/// Whether a holder's or a core's socket in this runtime folder takes a connection. Nothing is said on it.
fn something_answers_in(run: &Path) -> bool {
    let answers = |path: &Path| match sock::connect(path) {
        Ok(_) => true,
        Err(e) => e.kind() == io::ErrorKind::WouldBlock, // so many wait there already
    };
    let entries = std::fs::read_dir(run).into_iter().flatten().flatten();
    entries.filter(|entry| is_holder_socket(&entry.file_name()) || entry.file_name() == CORE_SOCKET).any(|entry| answers(&entry.path()))
}

/// The runtime folder that belongs to a data folder. v2's part of it is [`RUN_V2`] below it.
pub fn run_folder(data: &Path, home: &Path) -> PathBuf {
    if cfg!(target_os = "linux") && data == data_folder(home) { home.join(".local/state/deckhand/run") } else { data.join("run") }
}

// ---- the sockets

/// Below the data folder, and below the runtime folder.
const V2: &str = "v2";
/// In [`run_v2`].
pub const CORE_SOCKET: &str = "core.sock";

/// The longest path that a socket can have, without the zero at its end.
const SOCKET_PATH_MOST: usize = if cfg!(target_os = "macos") { 103 } else { 107 };

/// `<run>/v2`, where v2's sockets and logs are.
pub fn run_v2(run: &Path) -> PathBuf {
    run.join(V2)
}

/// `holder-<8 hex digits>.sock`: each holder has a name of its own.
pub fn is_holder_socket(name: &OsStr) -> bool {
    let digits = name.to_str().and_then(|name| name.strip_prefix("holder-")?.strip_suffix(".sock"));
    digits.is_some_and(|digits| digits.len() == 8 && digits.bytes().all(|digit| matches!(digit, b'0'..=b'9' | b'a'..=b'f')))
}

/// The sockets of holders in v2's runtime folder, dead ones too.
pub fn holder_sockets(run: &Path) -> io::Result<Vec<PathBuf>> {
    let entries = match std::fs::read_dir(run_v2(run)) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(vec![]),
        entries => entries?,
    };
    let mut sockets = vec![];
    for entry in entries {
        let entry = entry?;
        if is_holder_socket(&entry.file_name()) && entry.file_type()?.is_socket() {
            sockets.push(entry.path());
        }
    }
    sockets.sort();
    Ok(sockets)
}

/// Makes the runtime folder and [`run_v2`] in it where they are missing, and says why nothing may be started there: nobody
/// but this user may change the first or enter the second, and a socket's path has to fit. What is there stays as it is:
/// the first one is v1's, too.
pub fn prepare_run(run: &Path) -> Result<PathBuf, String> {
    let place = run_v2(run);
    let longest = place.join("holder-00000000.sock").as_os_str().len();
    if longest > SOCKET_PATH_MOST {
        return Err(format!("{} is too long a path for the sockets in it, by {} bytes: use a data folder with a shorter one", run.display(), longest - SOCKET_PATH_MOST));
    }
    if let Some(above) = run.parent() {
        std::fs::DirBuilder::new().recursive(true).mode(0o700).create(above).map_err(|e| format!("{} can't be made: {e}", above.display()))?;
    }
    make_ours(run, CHANGE)?;
    make_ours(&place, ENTER)?;
    Ok(place)
}

/// What others may not do with a folder of ours.
const CHANGE: (u32, &str) = (0o022, "change");
const ENTER: (u32, &str) = (0o077, "enter");

/// Makes a folder where there is none. Says whether it did, or why the one that is there is none of ours.
fn make_ours(path: &Path, others: (u32, &str)) -> Result<bool, String> {
    let made = match std::fs::DirBuilder::new().mode(0o700).create(path) {
        // (this process may have been told to take away more than that)
        Ok(()) => std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700)).map(|()| true),
        Err(_) if path.symlink_metadata().is_ok() => Ok(false),
        Err(e) => Err(e),
    };
    let made = made.map_err(|e| format!("{} can't be made: {e}", path.display()))?;
    is_ours(path, others).map(|()| made)
}

/// Whether it is a real folder of this user's. Never through a link: somebody else could have put it there, and one of the
/// user's own can lead into v1's folders, which have the same names in them.
fn is_ours(path: &Path, (others, what): (u32, &str)) -> Result<(), String> {
    let about = path.symlink_metadata().map_err(|e| format!("{}: {e}", path.display()))?;
    if !about.is_dir() || about.uid() != rustix::process::geteuid().as_raw() || about.mode() & others != 0 {
        return Err(format!("{} has to be a folder of yours that nobody else can {what}, and no link", path.display()));
    }
    Ok(())
}

// ---- the installed cores

pub const CORE: &str = "deckhand-core-serve";
pub const HOLDER: &str = "deckhand-core";
/// On macOS a version's folder has this in it, and the programs are in there. Elsewhere they are in the folder itself.
pub const BUNDLE: &str = "Deckhand Core.app";
const PROGRAMS: &str = if cfg!(target_os = "macos") { "Deckhand Core.app/Contents/MacOS" } else { "" };

/// A link to a version's folder, beside it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Which {
    Current,
    /// The one that was current before.
    Previous,
}

impl Which {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Current => "current",
            Self::Previous => "previous",
        }
    }
}

/// `<data>/v2/core`: a folder for each installed version, the two links, and what the user wants of them. Whoever installs
/// a core keeps the links; whoever starts one goes by [`Self::chosen`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cores {
    folder: PathBuf,
}

impl Cores {
    pub fn of(data: &Path) -> Self {
        Self { folder: data.join(V2).join("core") }
    }
    pub fn folder(&self) -> &Path {
        &self.folder
    }

    /// `<data>`, `<data>/v2` and `<data>/v2/core`. **The last two have to be real folders of this user's**, looked at one by
    /// one, for everybody who writes, starts or removes something there: a link in the place of one leads into v1's cores. What
    /// is above them is the user's business, a link in the data folder's own place too.
    fn way(&self) -> [&Path; 3] {
        let v2 = self.folder.parent().expect("it is below the data folder");
        [v2.parent().expect("it is below the data folder"), v2, &self.folder]
    }

    /// Makes the folder and what is missing above it. The disk has been given the new names, and nobody has waited for it.
    pub fn make(&self) -> Result<(), String> {
        let [data, v2, folder] = self.way();
        std::fs::DirBuilder::new().recursive(true).mode(0o700).create(data).map_err(|e| format!("{} can't be made: {e}", data.display()))?;
        for (path, above) in [(v2, data), (folder, v2)] {
            if make_ours(path, CHANGE)? {
                let _ = File::open(above).map(rustix::fs::fsync); // (not every disk can)
            }
        }
        Ok(())
    }

    /// Whether the folder is there. An error: something else is, and nothing of ours may be done there.
    pub fn is_there(&self) -> Result<bool, String> {
        let [_, v2, folder] = self.way();
        for path in [v2, folder] {
            if path.symlink_metadata().is_err_and(|e| e.kind() == io::ErrorKind::NotFound) {
                return Ok(false);
            }
            is_ours(path, CHANGE)?;
        }
        Ok(true)
    }

    /// The name of the version that a link leads to. A link to anywhere else than beside it counts for nothing.
    pub fn version(&self, which: Which) -> Option<OsString> {
        let to = std::fs::read_link(self.folder.join(which.name())).ok()?;
        (to.file_name() == Some(to.as_os_str())).then(|| to.into_os_string())
    }

    /// Where a program of a version is. `version` can be a link's name.
    pub fn program(&self, version: impl AsRef<OsStr>, name: &str) -> PathBuf {
        self.folder.join(version.as_ref()).join(PROGRAMS).join(name)
    }

    /// The file that holds the name of the version that the user turned away from.
    pub fn use_previous_mark(&self) -> PathBuf {
        self.folder.join("use-previous")
    }

    /// The version that the user turned away from, if they ever did. Whatever else is there says nothing: a named pipe would
    /// keep us waiting.
    pub fn turned_away_from(&self) -> Option<OsString> {
        let file = File::options().read(true).custom_flags(libc::O_NONBLOCK).open(self.use_previous_mark()).ok()?;
        let mut name = vec![];
        file.metadata().ok()?.is_file().then(|| file.take(4096).read_to_end(&mut name))?.ok()?;
        Some(OsStr::from_bytes(name.trim_ascii()).to_owned())
    }

    /// Which core is to be started, if any is installed: the current one, or the one before it if the user turned away from
    /// this very one. Another version made current ends that by itself.
    pub fn chosen(&self) -> Option<Which> {
        let is_there = |which: Which| self.version(which).is_some_and(|version| self.program(version, CORE).is_file());
        let turned_away = || self.turned_away_from().is_some_and(|name| self.version(Which::Current) == Some(name));
        if is_there(Which::Previous) && turned_away() { Some(Which::Previous) } else { Some(Which::Current).filter(|current| is_there(*current)) }
    }

    /// The user turns away from the current core. From now on the one before it is started, until another version is
    /// installed. Nothing is stopped or started by this.
    pub fn use_previous(&self) -> Result<(), String> {
        let current = self.version(Which::Current).ok_or("no core is installed")?;
        if !self.version(Which::Previous).is_some_and(|previous| previous != current && self.program(previous, CORE).is_file()) {
            return Err("no core from before this one is installed".into());
        }
        let mark = self.use_previous_mark();
        // (cut short, it names no version, and the current one goes on being started)
        std::fs::write(&mark, current.as_bytes()).map_err(|e| format!("{} can't be written: {e}", mark.display()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_account_is_asked_for_with_as_much_room_as_it_needs() {
        let with_home = |entry: &mut libc::passwd, buffer: &mut [libc::c_char], found: &mut *mut libc::passwd, home: &[u8]| {
            for (to, from) in buffer.iter_mut().zip(home) {
                *to = *from as libc::c_char;
            }
            entry.pw_dir = buffer.as_mut_ptr();
            *found = entry;
            0
        };
        let mut calls = 0;
        let account = account_with(|entry, buffer, found| {
            calls += 1;
            if buffer.len() < 20_000 { libc::ERANGE } else { with_home(entry, buffer, found, b"/home/big\0") }
        });
        assert_eq!((account, calls), (Some(Account { home: "/home/big".into(), name: "".into(), shell: "".into() }), 4));
        assert_eq!(account_with(|_, _, _| 0), None, "there is no such user");
        assert_eq!(account_with(|_, _, _| libc::EIO), None);
        assert_eq!(account_with(|_, _, _| libc::ERANGE), None, "it stops at some size");
        assert_eq!(account_with(|entry, buffer, found| with_home(entry, buffer, found, b"x\0")), None, "a folder below wherever this runs is nobody's home");
    }
}
