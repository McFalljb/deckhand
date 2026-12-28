//! Where Deckhand's folders are, and which of the installed cores is meant. For everybody who has to agree on it: the core,
//! the holder, the command line and the window.
//!
//! Nothing here reads the environment. A program of Deckhand's that somebody starts with a `HOME` of their own finds the
//! same folder, with the same locks and tokens in it, as every other one. Whoever wants another folder says so by name.

use std::ffi::{CStr, OsStr, OsString};
use std::fs::File;
use std::io;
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

/// Whether both are there, and one isn't only another name of the other.
pub fn has_two_data_folders(home: &Path) -> bool {
    matches!(data_folders(home).map(|folder| real_folder(&folder)), [Ok(Some(new)), Ok(Some(old))] if new != old)
}

/// The folder that is meant by this path. `None`: there is none.
fn real_folder(path: &Path) -> Result<Option<PathBuf>, String> {
    let real = path.canonicalize().and_then(|real| Ok(real.metadata()?.is_dir().then_some(real)));
    match real {
        Err(e) if matches!(e.kind(), io::ErrorKind::NotFound | io::ErrorKind::NotADirectory) => Ok(None),
        real => real.map_err(|e| cant_tell(path, &e)),
    }
}
fn cant_tell(path: &Path, why: &io::Error) -> String {
    format!("nobody can tell which folder Deckhand's data is in: {}: {why}", path.display())
}

/// The folders that belong together, of one user. v2's part of each is [`V2`] below it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Folders {
    pub data: PathBuf,
    pub run: PathBuf,
}

/// Those of a home. The old data folder counts if there is no new one, or if both are there and something of Deckhand's still
/// runs in the old one, whose sessions would be lost otherwise. **So the answer can change when that ends:** ask once, before
/// anything is stopped, and hand the answer on. An error: it can't be told, and that is no answer.
pub fn folders(home: &Path) -> Result<Folders, String> {
    let [new, old] = data_folders(home);
    let is_old = match (real_folder(&new)?, real_folder(&old)?) {
        (Some(one), Some(other)) if one != other => something_answers_in(&old.join("run"))?,
        (is_new, is_old) => is_old.is_some() && is_new.is_none(),
    };
    let data = if is_old { old } else { new };
    let run = if cfg!(target_os = "linux") { home.join(".local/state/deckhand/run") } else { data.join("run") };
    Ok(Folders { data, run })
}

/// Whether a holder's or a core's socket in this runtime folder takes a connection. Nothing is said on it.
fn something_answers_in(run: &Path) -> Result<bool, String> {
    let entries = match std::fs::read_dir(run) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
        entries => entries.map_err(|e| cant_tell(run, &e))?,
    };
    for entry in entries {
        let entry = entry.map_err(|e| cant_tell(run, &e))?;
        let is_one = is_holder_socket(&entry.file_name()) || entry.file_name() == CORE_SOCKET;
        if is_one && sock::is_answered(&entry.path()).map_err(|e| cant_tell(&entry.path(), &e))? {
            return Ok(true);
        }
    }
    Ok(false)
}

// ---- the sockets

/// Below the data folder, and below the runtime folder.
const V2: &str = "v2";
/// In [`run_v2`].
pub const CORE_SOCKET: &str = "core.sock";
/// Beside it: what the window of this machine shows the core. A new one for each run of the core.
pub const WINDOW_TOKEN: &str = "window.token";

/// The longest path that a socket can have, without the zero at its end.
const SOCKET_PATH_MOST: usize = if cfg!(target_os = "macos") { 103 } else { 107 };

/// `<run>/v2`, where v2's sockets and logs are. The holder has its lock ([`crate::lock`]), through every upgrade.
pub fn run_v2(run: &Path) -> PathBuf {
    run.join(V2)
}

/// `holder-<8 hex digits>.sock`: each holder has a name of its own.
pub fn is_holder_socket(name: &OsStr) -> bool {
    let digits = name.to_str().and_then(|name| name.strip_prefix("holder-")?.strip_suffix(".sock"));
    digits.is_some_and(|digits| is_hex(digits, 8))
}

/// Whether a part of a name is that many digits of the kind that Deckhand writes.
pub fn is_hex(digits: &str, count: usize) -> bool {
    digits.len() == count && digits.bytes().all(|digit| matches!(digit, b'0'..=b'9' | b'a'..=b'f'))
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

/// Opens a file in a folder of ours that several processes use at once, such as a log: to read, and to write at its end. It is
/// made if there is none. Through no link, and nothing but a file, which can't hold anybody up.
pub fn own_file(path: &Path) -> io::Result<File> {
    let file = File::options().read(true).append(true).create(true).mode(0o600).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(path)?;
    if file.metadata()?.is_file() { Ok(file) } else { Err(io::Error::other("it isn't a file")) }
}

/// Opens a file of this user's to read, from a folder of theirs that nobody else can put one into. The file is no link, and
/// nothing but a file: who opened a pipe would wait for ever. An error is a sentence without its end.
pub fn open_own(path: &Path) -> Result<File, String> {
    let bad = |why: &dyn std::fmt::Display| format!("{}: {why}", path.display());
    let (true, Some(folder), Some(name)) = (path.is_absolute(), path.parent(), path.file_name()) else { return Err(bad(&"it isn't the whole path of a file")) };
    let folder = folder.canonicalize().map_err(|e| bad(&e))?;
    open_ours(&folder, CHANGE)?.ok_or_else(|| bad(&"its folder is gone"))?;
    let file = File::options().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(folder.join(name)).map_err(|e| bad(&e))?;
    let about = file.metadata().map_err(|e| bad(&e))?;
    if about.is_file() && about.uid() == rustix::process::geteuid().as_raw() { Ok(file) } else { Err(bad(&"it isn't a plain file of yours")) }
}

/// What others may not do with a folder of ours. Below the data folder that is as the user has it.
const CHANGE: (u32, &str) = (0o022, " that nobody else can change");
const ENTER: (u32, &str) = (0o077, " that nobody else can enter");
const ANYTHING: (u32, &str) = (0, "");

/// Makes a folder where there is none. Says whether it did, or why the one that is there is none of ours.
fn make_ours(path: &Path, others: (u32, &str)) -> Result<bool, String> {
    let made = match std::fs::DirBuilder::new().mode(0o700).create(path) {
        // (this process may have been told to take away more than that)
        Ok(()) => std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700)).map(|()| true),
        Err(_) if path.symlink_metadata().is_ok() => Ok(false),
        Err(e) => Err(e),
    };
    let made = made.map_err(|e| format!("{} can't be made: {e}", path.display()))?;
    open_ours(path, others).map(|_| made)
}

/// A real folder of this user's, opened. `None`: there is nothing. Never through a link: somebody else could have put it there,
/// and one of the user's own can lead into v1's folders, which have the same names in them.
fn open_ours(path: &Path, (others, what): (u32, &str)) -> Result<Option<File>, String> {
    let none_of_ours = || format!("{} has to be a folder of yours{what}, and no link", path.display());
    let folder = match File::options().read(true).custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW).open(path) {
        Ok(folder) => folder,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) if matches!(e.raw_os_error(), Some(libc::ENOTDIR | libc::ELOOP)) => return Err(none_of_ours()),
        Err(e) => return Err(format!("{}: {e}", path.display())),
    };
    let about = folder.metadata().map_err(|e| format!("{}: {e}", path.display()))?;
    if about.uid() == rustix::process::geteuid().as_raw() && about.mode() & others == 0 { Ok(Some(folder)) } else { Err(none_of_ours()) }
}
pub(crate) fn own_folder(path: &Path) -> Result<Option<File>, String> {
    open_ours(path, ANYTHING)
}

/// `<data>/v2`. The core has its lock ([`crate::lock`]): getting it is the first thing that a core does, before its store and
/// everything else that can take long. [`Cores::make`] makes it.
pub fn data_v2(data: &Path) -> PathBuf {
    data.join(V2)
}
/// The store file name inside [`data_v2`].
pub const STORE_FILE: &str = "core.db";
/// Everything that the core has to know after a restart. Only the core that has the lock opens it.
pub fn store(data: &Path) -> PathBuf {
    data_v2(data).join(STORE_FILE)
}

/// Metadata of a direct entry obtained via `fstatat(dirfd, name, AT_SYMLINK_NOFOLLOW)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EntryStat {
    pub uid: u32,
    pub size: u64,
    pub is_file: bool,
    pub is_socket: bool,
    pub is_dir: bool,
}

/// A real directory opened with `O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC` so every child lookup and
/// file read stays anchored to this directory descriptor without following symlinks or re-walking parents.
#[derive(Debug)]
pub struct SafeDir {
    fd: std::os::fd::OwnedFd,
    uid: u32,
    mode: u32,
}

impl SafeDir {
    /// Opens `path` as a real directory without following a symlink at its final component.
    pub fn open(path: &Path) -> io::Result<Self> {
        let fd = rustix::fs::openat(
            rustix::fs::CWD,
            path,
            rustix::fs::OFlags::RDONLY | rustix::fs::OFlags::DIRECTORY | rustix::fs::OFlags::NOFOLLOW | rustix::fs::OFlags::CLOEXEC,
            rustix::fs::Mode::empty(),
        )?;
        Self::from_fd(fd)
    }

    /// Opens a direct child directory `name` relative to this directory descriptor (`O_DIRECTORY | O_NOFOLLOW`).
    pub fn open_dir(&self, name: &OsStr) -> io::Result<Self> {
        let fd =
            rustix::fs::openat(&self.fd, name, rustix::fs::OFlags::RDONLY | rustix::fs::OFlags::DIRECTORY | rustix::fs::OFlags::NOFOLLOW | rustix::fs::OFlags::CLOEXEC, rustix::fs::Mode::empty())?;
        Self::from_fd(fd)
    }

    fn from_fd(fd: std::os::fd::OwnedFd) -> io::Result<Self> {
        let stat = rustix::fs::fstat(&fd)?;
        #[allow(clippy::useless_conversion, reason = "st_mode is u16 on macOS and u32 on Linux")]
        let mode = u32::from(stat.st_mode);
        Ok(Self { fd, uid: stat.st_uid, mode })
    }

    pub fn uid(&self) -> u32 {
        self.uid
    }

    pub fn mode(&self) -> u32 {
        self.mode
    }

    /// Owned by the effective user and not writable by group or others (`mode & 0o022 == 0`).
    pub fn is_owned_unwritable_by_others(&self) -> bool {
        self.uid == rustix::process::geteuid().as_raw() && self.mode & 0o022 == 0
    }

    /// Owned by the effective user and inaccessible to group or others (`mode & 0o077 == 0`).
    pub fn is_private(&self) -> bool {
        self.uid == rustix::process::geteuid().as_raw() && self.mode & 0o077 == 0
    }

    /// Inspects a direct child entry relative to this directory descriptor without following symlinks.
    pub fn stat_entry(&self, name: &OsStr) -> io::Result<EntryStat> {
        let stat = rustix::fs::statat(&self.fd, name, rustix::fs::AtFlags::SYMLINK_NOFOLLOW)?;
        let kind = rustix::fs::FileType::from_raw_mode(stat.st_mode);
        Ok(EntryStat {
            uid: stat.st_uid,
            size: u64::try_from(stat.st_size).unwrap_or(0),
            is_file: kind == rustix::fs::FileType::RegularFile,
            is_socket: kind == rustix::fs::FileType::Socket,
            is_dir: kind == rustix::fs::FileType::Directory,
        })
    }

    /// Opens a direct regular file `name` owned by this user relative to this directory descriptor
    /// with `O_NOFOLLOW | O_NONBLOCK | O_CLOEXEC`. Refuses if this directory is writable by others
    /// or not owned by this user, or if the target is not a plain file owned by this user.
    pub fn open_own_file(&self, name: &OsStr) -> io::Result<(File, u64)> {
        if !self.is_owned_unwritable_by_others() {
            return Err(io::Error::new(io::ErrorKind::PermissionDenied, "directory is not privately owned by this user"));
        }
        let fd = rustix::fs::openat(&self.fd, name, rustix::fs::OFlags::RDONLY | rustix::fs::OFlags::NOFOLLOW | rustix::fs::OFlags::NONBLOCK | rustix::fs::OFlags::CLOEXEC, rustix::fs::Mode::empty())?;
        let stat = rustix::fs::fstat(&fd)?;
        let kind = rustix::fs::FileType::from_raw_mode(stat.st_mode);
        if kind != rustix::fs::FileType::RegularFile || stat.st_uid != rustix::process::geteuid().as_raw() {
            return Err(io::Error::new(io::ErrorKind::PermissionDenied, "entry is not a regular file owned by this user"));
        }
        Ok((File::from(fd), u64::try_from(stat.st_size).unwrap_or(0)))
    }

    /// Lists up to `limit` direct entry names from this opened directory descriptor (excluding `.` and `..`).
    pub fn entry_names(&self, limit: usize) -> io::Result<Vec<OsString>> {
        let dup = rustix::fs::openat(&self.fd, ".", rustix::fs::OFlags::RDONLY | rustix::fs::OFlags::DIRECTORY | rustix::fs::OFlags::CLOEXEC, rustix::fs::Mode::empty())?;
        let mut dir = rustix::fs::Dir::read_from(dup)?;
        let mut names = Vec::new();
        while names.len() < limit {
            let Some(entry) = dir.next() else { break };
            let entry = entry?;
            let bytes = entry.file_name().to_bytes();
            if bytes == b"." || bytes == b".." {
                continue;
            }
            names.push(OsStr::from_bytes(bytes).to_os_string());
        }
        Ok(names)
    }
}

/// `<data>/v2` is Deckhand's own, and there are texts of the user in it. If others can enter it, now they can't any more. Says whether that was
/// so. Whoever starts a core asks for it, with [`Cores::make`] before.
pub fn close_to_others(data: &Path) -> Result<bool, String> {
    let v2 = data_v2(data);
    let bad = |e: io::Error| format!("others can enter {}, and that can't be changed: {e}", v2.display());
    // (this very folder, whatever has its name by then)
    let folder = open_ours(&v2, ANYTHING)?.ok_or_else(|| format!("{} is gone", v2.display()))?;
    let is_open = folder.metadata().map_err(bad)?.mode() & ENTER.0 != 0;
    if is_open {
        folder.set_permissions(std::fs::Permissions::from_mode(0o700)).map_err(bad)?;
    }
    Ok(is_open)
}

// ---- the installed cores

pub const CORE: &str = "deckhand-core-serve";
pub const HOLDER: &str = "deckhand-core";
/// On macOS a version's folder has this in it, and all else is in there. Elsewhere that is in the folder itself.
pub const BUNDLE: &str = "Deckhand Core.app";
/// Where the programs are in a version's folder, and what the agents load.
pub const PROGRAMS: &str = if cfg!(target_os = "macos") { "Deckhand Core.app/Contents/MacOS" } else { "" };
pub const INTEGRATIONS: &str = if cfg!(target_os = "macos") { "Deckhand Core.app/Contents/Resources/integrations" } else { "" };

/// In [`Cores::folder`]: the link to the folder with the links that say what is chosen. **That one link is all that is ever
/// changed,** so there is nothing between an old choice and a new one.
pub const CHOSEN: &str = "chosen";
/// The core that is started, as a path from there. systemd's unit has it in its command.
pub const CURRENT: &str = "chosen/current";
/// What the folder is called that [`CHOSEN`] leads to, and then 16 hex digits. Each choice has a new one.
pub const CHOICE: &str = "choice-";

pub fn is_choice(name: &OsStr) -> bool {
    name.to_str().and_then(|name| name.strip_prefix(CHOICE)).is_some_and(|digits| is_hex(digits, 16))
}

/// Which of the installed versions are meant. The folder of one can be gone.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Choice {
    /// **The one that is started, always:** the last version that worked here. Nobody who starts a core looks at anything else.
    pub current: String,
    /// The one before it.
    pub previous: Option<String>,
    /// The one that the user turned away from: an install of it changes nothing.
    pub turned_away: Option<String>,
    pub trial: Option<Trial>,
}

/// The version that was chosen last, beside the current one until it is known whether it works here. A core of the current version
/// gives it its place ([`Choice::on_trial`]), and so whoever starts a core after a death starts one that works.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Trial {
    /// Never the current one: it becomes that by having worked.
    pub version: String,
    /// So often it was started, and none of these has gone well yet. After [`CHANCES`] it isn't started any more.
    pub tries: u8,
}

/// So often a version may fail. Not once: it can have been killed by somebody, or by a machine that went off.
pub const CHANCES: u8 = 2;
/// The names of the trial's link, by how often it was tried. **They never change:** an older core reads what a newer one has
/// chosen, and the other way round.
const TRIALS: [&str; CHANCES as usize + 1] = ["trial-0", "trial-1", "trial-2"];

impl Choice {
    /// Its links by their names, and the version that each leads to.
    pub fn links(&self) -> [(&'static str, Option<&str>); 4] {
        let [current, previous, turned_away] = LINKS;
        let trial = self.trial.as_ref().map_or((TRIALS[0], None), |trial| (TRIALS[usize::from(trial.tries)], Some(&*trial.version)));
        [(current, Some(&self.current)), (previous, self.previous.as_deref()), (turned_away, self.turned_away.as_deref()), trial]
    }
    /// The version that is to be started in the place of the current one, since it has a chance left.
    pub fn on_trial(&self) -> Option<&str> {
        self.trial.as_ref().filter(|trial| trial.tries < CHANCES).map(|trial| &*trial.version)
    }
    /// The version that was chosen last and has used up its chances here, unless the user has turned away from it. (Its last start
    /// counts from its beginning. So whoever runs it knows better.)
    pub fn has_failed(&self) -> Option<&str> {
        let trial = self.trial.as_ref().filter(|trial| trial.tries == CHANCES)?;
        Some(&*trial.version).filter(|version| self.turned_away.as_deref() != Some(version))
    }
    /// This version is being tried, or was started for that. (On its last chance it looks to everybody else like one that has failed.)
    pub fn is_tried(&self, version: &str) -> bool {
        self.trial.as_ref().is_some_and(|trial| trial.version == version) && self.turned_away.as_deref() != Some(version)
    }
    /// The version that a core of this one gives its place to: the one on trial, or the current one. `None`: it is the one that is to
    /// run.
    pub fn comes_after(&self, runs: &str) -> Option<&str> {
        let next = self.on_trial().unwrap_or(&self.current);
        (next != runs && !self.is_tried(runs)).then_some(next)
    }
    /// Where *use previous core* leads: from one on trial to the current one, to one that has failed once more, else to the one before.
    pub fn leads_back_to(&self) -> Option<&str> {
        let its = self.trial.as_ref().map(|trial| if trial.tries < CHANCES { &self.current } else { &trial.version });
        its.or(self.previous.as_ref()).map(String::as_str)
    }
    /// Every invariant of one that Deckhand writes. What is read holds them, too ([`Cores::choice`]).
    pub fn check(&self) {
        assert!(self.previous.as_ref() != Some(&self.current), "nobody can go back to the same one");
        assert!(self.trial.as_ref().is_none_or(|trial| self.can_be_tried(trial)), "one is on trial beside those that worked, and the user hasn't turned away from it");
    }
    fn can_be_tried(&self, trial: &Trial) -> bool {
        let version = Some(&trial.version);
        ![Some(&self.current), self.previous.as_ref()].contains(&version) && trial.tries <= CHANCES && (trial.tries == CHANCES || self.turned_away.as_ref() != version)
    }
}
const LINKS: [&str; 3] = ["current", "previous", "turned-away"];

/// `<version>-<12 hex digits>`: how the folder of an installed version is called.
pub fn is_version(name: &str) -> bool {
    name.rsplit_once('-').is_some_and(|(version, hash)| !version.is_empty() && !version.starts_with('.') && !version.contains('/') && is_hex(hash, 12))
}

/// Where a link leads. `None`: there is nothing. For every link that somebody can exchange meanwhile.
pub fn read_link(path: &Path) -> io::Result<Option<String>> {
    let mut tries = 0;
    loop {
        match std::fs::read_link(path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            // macOS says that of a link that is exchanged for another one at this very moment
            Err(e) if e.raw_os_error() == Some(libc::EINVAL) && tries < 100 => tries += 1,
            to => return to?.into_os_string().into_string().map(Some).map_err(|_| io::ErrorKind::InvalidData.into()),
        }
    }
}

/// `<data>/v2/core`: a folder for each installed version, and what is chosen of them. `deckhand-core-serve` changes that, by
/// `install` and `use-previous`; everybody else reads it here.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cores {
    folder: PathBuf,
}

impl Cores {
    pub fn of(data: &Path) -> Self {
        Self { folder: data_v2(data).join("core") }
    }
    /// Whoever changes something in it has its lock ([`crate::lock`]).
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
            if make_ours(path, ANYTHING)? {
                let _ = File::open(above).map(rustix::fs::fsync); // (not every disk can)
            }
        }
        Ok(())
    }

    /// Whether the folder is there. An error: something else is, and nothing of ours may be done there.
    pub fn is_there(&self) -> Result<bool, String> {
        let [_, v2, folder] = self.way();
        Ok(own_folder(v2)?.is_some() && own_folder(folder)?.is_some())
    }

    /// The folder that [`CHOSEN`] leads to, by its name. `None`: nothing was ever installed.
    pub fn followed(&self) -> Result<Option<String>, String> {
        let link = self.folder.join(CHOSEN);
        let to = read_link(&link).ok().filter(|to| to.as_ref().is_none_or(|to| is_choice(to.as_ref())));
        to.ok_or_else(|| format!("{} isn't a link to what is chosen. Install Deckhand again", link.display()))
    }

    /// What is chosen, all of it as it was at one moment. A trial that contradicts the rest is none. `None`: nothing is installed.
    /// An error: nobody can tell what is meant, or [the folder](Self::is_there) isn't ours.
    pub fn choice(&self) -> Result<Option<Choice>, String> {
        if !self.is_there()? {
            return Ok(None);
        }
        let version = |link: PathBuf| match read_link(&link) {
            Ok(None) => Ok(None),
            Ok(Some(to)) if to.strip_prefix("../").is_some_and(is_version) => Ok(Some(to[3..].to_owned())),
            _ => Err(format!("{} isn't a link to a version. Install Deckhand again", link.display())),
        };
        loop {
            let Some(followed) = self.followed()? else { return Ok(None) };
            let read = |name: &str| version(self.folder.join(&followed).join(name));
            let ([current, previous, turned_away], trials) = (LINKS.map(read), TRIALS.map(read));
            if self.followed()?.as_ref() != Some(&followed) {
                continue; // something else is chosen by now, and what was read may have been about to go
            }
            let current = current?.ok_or_else(|| format!("{} leads to no version. Install Deckhand again", self.folder.join(CURRENT).display()))?;
            let mut tried = vec![];
            for (tries, version) in (0..).zip(trials) {
                tried.extend(version?.map(|version| Trial { version, tries }));
            }
            let previous = previous?.filter(|previous| *previous != current);
            let choice = Choice { current, previous, turned_away: turned_away?, trial: None };
            // (whoever has written two, or one that can't be, has made a mistake. The current one works all the same)
            let trial = tried.pop().filter(|trial| tried.is_empty() && choice.can_be_tried(trial));
            return Ok(Some(Choice { trial, ..choice }));
        }
    }

    /// Where a program of a version is. [`CURRENT`] is one, too.
    pub fn program(&self, version: impl AsRef<OsStr>, name: &str) -> PathBuf {
        self.folder.join(version.as_ref()).join(PROGRAMS).join(name)
    }

    /// Whether there is another core that the user can go back to.
    pub fn has_previous(&self) -> bool {
        let choice = self.choice().ok().flatten();
        choice.is_some_and(|choice| choice.leads_back_to().is_some_and(|version| self.program(version, CORE).is_file()))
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
