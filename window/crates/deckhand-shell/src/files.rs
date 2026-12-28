//! The files a UI is made of: the window's own (`window/defaults`) and the user's.

use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::OsStr,
    fs,
    io::{self, Read as _, Write as _},
    path::{Path, PathBuf},
};

use crate::{keys, provider::Sources};

/// Larger than any source; a file past it is not one.
const MAX_FILE: u64 = 4 << 20;
const MAX_DEPTH: usize = 8;

/// Every file under `root` that means something to the shell, by its path from there: `keys.json`,
/// `themes/*.json`, `layouts/*.json`, `lib/**.js` and `panels/**`.
pub(crate) fn read(root: &Path) -> io::Result<Sources> {
    let mut files = Sources::new();
    for name in keys::files() {
        add(&mut files, &root.join(&name), name)?;
    }
    for dir in ["themes", "layouts", "lib", "panels"] {
        walk(&mut files, &root.join(dir), dir, 0)?;
    }
    Ok(files)
}

fn walk(files: &mut Sources, dir: &Path, name: &str, depth: usize) -> io::Result<()> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(at(dir, error)),
    };
    for entry in entries {
        let entry = entry.map_err(|error| at(dir, error))?;
        let Ok(own) = entry.file_name().into_string() else { continue };
        let (path, name) = (entry.path(), format!("{name}/{own}"));
        if own.starts_with('.') || own == "node_modules" {
            continue;
        }
        if path.is_dir() {
            if depth < MAX_DEPTH {
                walk(files, &path, &name, depth + 1)?;
            }
        } else if own.ends_with(".js") || own.ends_with(".json") {
            add(files, &path, name)?;
        }
    }
    Ok(())
}

fn add(files: &mut Sources, path: &Path, name: String) -> io::Result<()> {
    match fs::metadata(path) {
        Ok(meta) if meta.is_file() && meta.len() <= MAX_FILE => {}
        Ok(_) => return Err(at(path, io::Error::other("it is not a file of at most 4 MiB"))),
        // gone since it was listed, or a link to nothing
        Err(_) => return Ok(()),
    }
    match fs::read(path) {
        Ok(bytes) => drop(files.insert(name, String::from_utf8_lossy(&bytes).into_owned())),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(at(path, error)),
    }
    Ok(())
}

fn at(path: &Path, error: io::Error) -> io::Error {
    io::Error::new(error.kind(), format!("{}: {error}", path.display()))
}

/// The paths that are not the same in both.
pub(crate) fn changed(before: &Sources, after: &Sources) -> BTreeSet<String> {
    let differs = |path: &&String| before.get(*path) != after.get(*path);
    before.keys().chain(after.keys()).filter(differs).cloned().collect()
}

/// The panels some of these paths belong to.
pub(crate) fn panels_of(paths: &BTreeSet<String>) -> BTreeSet<String> {
    paths.iter().filter_map(|path| Some(path.strip_prefix("panels/")?.split_once('/')?.0.to_string())).collect()
}

/// `themes/mine.json` -> (`themes/mine`, its source).
pub(crate) fn themes(files: &Sources) -> BTreeMap<&str, &str> {
    files.iter().filter_map(|(path, source)| Some((path.strip_suffix(".json").filter(|path| path.starts_with("themes/"))?, source.as_str()))).collect()
}

/// A folder of the user's, held open: what is done in it is done there, wherever its path leads by then.
/// A link (someone's dotfiles, a mod's doing) could lead anywhere, so none is followed on the way to a
/// folder, not even the first, and none is read, replaced or removed in one.
#[cfg(unix)]
struct Folder {
    dir: rustix::fd::OwnedFd,
    path: PathBuf,
}

#[cfg(unix)]
impl Folder {
    /// Opens the folder at `path`. What it is in is the system's or the user's to place.
    fn open(path: &Path) -> io::Result<Self> {
        use rustix::fs::{CWD, Mode, OFlags};
        let (parent, name) = parts(path)?;
        let dir = rustix::fs::openat(CWD, parent, OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC, Mode::empty()).map_err(|error| at(parent, error.into()))?;
        Self { dir, path: parent.into() }.folder(name)
    }

    fn folder(&self, name: &OsStr) -> io::Result<Self> {
        use rustix::{
            fs::{Mode, OFlags},
            io::Errno,
        };
        let path = self.path.join(name);
        // not by a path with a slash at its end, which would follow a link there
        let dir = rustix::fs::openat(&self.dir, name, OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC, Mode::empty());
        dir.map(|dir| Self { dir, path: path.clone() }).map_err(|error| match error {
            Errno::LOOP | Errno::NOTDIR => at(&path, io::Error::other("it is not a folder of its own")),
            error => at(&path, error.into()),
        })
    }

    fn make(&self, name: &str) -> io::Result<()> {
        match rustix::fs::mkdirat(&self.dir, name, rustix::fs::Mode::from_raw_mode(0o777)) {
            Err(error) if error != rustix::io::Errno::EXIST => Err(error.into()),
            _ => Ok(()),
        }
    }

    /// Whether `name` is a file, `None` when it is nothing.
    fn is_file(&self, name: &str) -> io::Result<Option<bool>> {
        match rustix::fs::statat(&self.dir, name, rustix::fs::AtFlags::SYMLINK_NOFOLLOW) {
            Ok(stat) => Ok(Some(rustix::fs::FileType::from_raw_mode(stat.st_mode).is_file())),
            Err(rustix::io::Errno::NOENT) => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    fn read(&self, name: &str) -> io::Result<fs::File> {
        use rustix::fs::{Mode, OFlags};
        // without waiting for whoever writes to a pipe that took the file's place
        Ok(rustix::fs::openat(&self.dir, name, OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC, Mode::empty())?.into())
    }

    /// A file nobody had, that nobody but the user reads or writes.
    fn create_new(&self, name: &str) -> io::Result<fs::File> {
        use rustix::fs::{Mode, OFlags};
        let flags = OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        Ok(rustix::fs::openat(&self.dir, name, flags, Mode::from_raw_mode(0o600))?.into())
    }

    /// Whether `name` is still `file`, and not what someone put in its place.
    fn is(&self, name: &str, file: &fs::File) -> io::Result<bool> {
        let (open, there) = (rustix::fs::fstat(file)?, rustix::fs::statat(&self.dir, name, rustix::fs::AtFlags::SYMLINK_NOFOLLOW)?);
        Ok((open.st_dev, open.st_ino) == (there.st_dev, there.st_ino))
    }

    fn rename(&self, from: &str, to: &str) -> io::Result<()> {
        Ok(rustix::fs::renameat(&self.dir, from, &self.dir, to)?)
    }

    fn unlink(&self, name: &str) -> io::Result<()> {
        Ok(rustix::fs::unlinkat(&self.dir, name, rustix::fs::AtFlags::empty())?)
    }
}

/// The same by paths, where the system has no open folders to work in: a link is refused when it is
/// there before.
#[cfg(not(unix))]
struct Folder {
    path: PathBuf,
}

#[cfg(not(unix))]
impl Folder {
    fn open(path: &Path) -> io::Result<Self> {
        let (parent, name) = parts(path)?;
        Self { path: parent.into() }.folder(name)
    }

    fn folder(&self, name: &OsStr) -> io::Result<Self> {
        let path = self.path.join(name);
        match fs::symlink_metadata(&path) {
            Ok(meta) if meta.is_dir() => Ok(Self { path }),
            Ok(_) => Err(at(&path, io::Error::other("it is not a folder of its own"))),
            Err(error) => Err(at(&path, error)),
        }
    }

    fn make(&self, name: &str) -> io::Result<()> {
        match fs::create_dir(self.path.join(name)) {
            Err(error) if error.kind() != io::ErrorKind::AlreadyExists => Err(error),
            _ => Ok(()),
        }
    }

    fn is_file(&self, name: &str) -> io::Result<Option<bool>> {
        match fs::symlink_metadata(self.path.join(name)) {
            Ok(meta) => Ok(Some(meta.is_file())),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
        }
    }

    fn read(&self, name: &str) -> io::Result<fs::File> {
        fs::File::open(self.path.join(name))
    }

    fn create_new(&self, name: &str) -> io::Result<fs::File> {
        fs::OpenOptions::new().write(true).create_new(true).open(self.path.join(name))
    }

    /// The standard library has no number of a file to tell it by here: its name, which nobody can
    /// guess, has to do.
    fn is(&self, _: &str, _: &fs::File) -> io::Result<bool> {
        Ok(true)
    }

    fn rename(&self, from: &str, to: &str) -> io::Result<()> {
        fs::rename(self.path.join(from), self.path.join(to))
    }

    fn unlink(&self, name: &str) -> io::Result<()> {
        fs::remove_file(self.path.join(name))
    }
}

/// A folder's parent and its own name in it.
fn parts(path: &Path) -> io::Result<(&Path, &OsStr)> {
    let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else { return Err(at(path, io::Error::other("it is not a folder of its own"))) };
    Ok((if parent.as_os_str().is_empty() { Path::new(".") } else { parent }, name))
}

impl Folder {
    /// The folder `name` (`panels/work.error`) is in, and its own name there.
    fn of<'a>(root: &Path, name: &'a str) -> io::Result<(Self, &'a str)> {
        let (folders, own) = name.rsplit_once('/').unwrap_or(("", name));
        let mut folder = Self::open(root)?;
        for part in folders.split('/').filter(|part| !part.is_empty()) {
            folder = folder.folder(OsStr::new(part))?;
        }
        Ok((folder, own))
    }

    fn at(&self, name: &str, error: io::Error) -> io::Error {
        at(&self.path.join(name), error)
    }

    /// Whether there is a file `name`. Anything else of that name is not ours to touch.
    fn has(&self, name: &str) -> io::Result<bool> {
        match self.is_file(name) {
            Ok(Some(false)) => Err(self.at(name, io::Error::other("it is not a file of its own"))),
            Ok(there) => Ok(there.is_some()),
            Err(error) => Err(self.at(name, error)),
        }
    }

    /// Puts `text` at `name`: beside it first, so that what was there is replaced and never written into.
    fn put(&self, name: &str, text: &[u8]) -> io::Result<()> {
        self.has(name)?;
        let (beside, mut file) = self.beside(name).map_err(|error| self.at(name, error))?;
        file.write_all(text).and_then(|()| self.place(&beside, &file, name)).map_err(|error| {
            self.discard(&beside, &file);
            self.at(name, error)
        })
    }

    /// A new file to become `name`, and its own name until then: 128 random bits, so nobody can have one
    /// there before, or wait for it.
    fn beside(&self, name: &str) -> io::Result<(String, fs::File)> {
        let mut random = [0; 16];
        getrandom::fill(&mut random)?;
        let beside = format!(".{name}.{:032x}.tmp", u128::from_ne_bytes(random));
        let file = self.create_new(&beside)?;
        Ok((beside, file))
    }

    /// Gives `file` the name it was made for, if it is still what `beside` names. No system renames by
    /// the file, so whoever may write in this folder and lists it could come between the look and the
    /// rename; they could as well write `name` itself.
    fn place(&self, beside: &str, file: &fs::File, name: &str) -> io::Result<()> {
        if !self.is(beside, file)? {
            return Err(io::Error::other("another file took the place of the new one"));
        }
        self.rename(beside, name)
    }

    /// Removes `file`, and nothing that took its place.
    fn discard(&self, beside: &str, file: &fs::File) {
        if self.is(beside, file).unwrap_or(false) {
            self.unlink(beside).ok();
        }
    }

    fn remove(&self, name: &str) -> io::Result<()> {
        if !self.has(name)? {
            return Ok(());
        }
        match self.unlink(name) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(self.at(name, error)),
            _ => Ok(()),
        }
    }

    /// Puts `text` at `name` unless that is what it has.
    fn install(&self, name: &str, text: &[u8]) -> io::Result<()> {
        let mut now = Vec::new();
        if self.has(name)? && self.read(name).and_then(|mut file| file.read_to_end(&mut now)).is_ok() && now == text {
            return Ok(());
        }
        self.put(name, text)
    }
}

/// The local recovery latch lives beside `ui/`, never in the tree of editable panels.
/// `epoch` is the minimum reset epoch that could acknowledge this request.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct ResetMarker {
    pub epoch: deckhand_protocol::number::Count,
    pub pending: bool,
}

impl ResetMarker {
    const NAME: &str = "ui-reset.json";

    pub fn read(data: &Path) -> io::Result<Option<Self>> {
        match Folder::open(data) {
            Ok(dir) => Self::from_dir(&dir),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
        }
    }

    fn from_dir(dir: &Folder) -> io::Result<Option<Self>> {
        if !dir.has(Self::NAME)? {
            return Ok(None);
        }
        let mut bytes = Vec::new();
        dir.read(Self::NAME)?.take(129).read_to_end(&mut bytes)?;
        let marker: Self = serde_json::from_slice(&bytes)?;
        if bytes.len() > 128 || marker.epoch.get() == 0 {
            return Err(io::Error::other("invalid UI reset marker"));
        }
        Ok(Some(marker))
    }

    /// Atomic across a process crash, not a power cut. Never write through a link or
    /// replace an unrecognized file, or roll back a newer window's reset.
    pub fn save(self, data: &Path) -> io::Result<()> {
        debug_assert!(self.epoch.get() > 0);
        let mut folders = fs::DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut folders, 0o700);
        folders.recursive(true).create(data)?;
        self.update(data, false)
    }

    /// A picker may release only the exact acknowledged marker it showed the user.
    pub fn release(self, data: &Path) -> io::Result<()> {
        self.update(data, true)
    }

    fn update(self, data: &Path, release: bool) -> io::Result<()> {
        let dir = Folder::open(data)?;
        // Lock the stable directory, not the file whose inode changes at rename. A
        // competing window must retry, never block the UI or overwrite a newer epoch.
        #[cfg(unix)]
        let lock = fs::File::from(dir.dir.try_clone()?);
        #[cfg(unix)]
        lock.try_lock()?;
        let saved = Self::from_dir(&dir)?;
        if release {
            if self.pending || saved != Some(self) {
                return Err(io::Error::other("the UI reset has changed"));
            }
            return dir.remove(Self::NAME);
        }
        if let Some(old) = saved
            && (old.epoch > self.epoch || old.epoch == self.epoch && !old.pending && self.pending)
        {
            return Err(io::Error::other("a newer UI reset was saved"));
        }
        dir.put(Self::NAME, &serde_json::to_vec(&self)?)
    }
}

/// Writes, or clears, `<name>.error` in the user's folder: what is wrong with the file beside it.
pub(crate) fn report(root: &Path, name: &str, error: Option<&str>) {
    let name = format!("{name}.error");
    let result = Folder::of(root, &name).and_then(|(folder, name)| match error {
        Some(error) => folder.put(name, format!("{error}\n").as_bytes()),
        None => folder.remove(name),
    });
    if let Err(error) = result {
        eprintln!("deckhand: {error}");
    }
}

/// Puts the app's own files (the guide and the types) in the user's folder, as this version has them.
/// They are rewritten at every launch; nothing else there is touched. A `tsconfig.json` is written only
/// where there is none: the user may have their own.
pub fn install_guides(defaults: &Path, user: &Path) -> io::Result<()> {
    let copy = |from: &str, folder: &Folder, name: &str| -> io::Result<()> {
        let from = defaults.join(from);
        let text = fs::read(&from).map_err(|error| at(&from, error))?;
        folder.install(name, &text)
    };
    fs::create_dir_all(user).map_err(|error| at(user, error))?;
    let root = Folder::open(user)?;
    copy("AGENTS.md", &root, "AGENTS.md")?;
    for name in crate::codegen::FILES {
        copy(&format!("types/{name}"), &root, name)?;
    }
    // the types name the store's, by the path `tsconfig.json` gives `lib/`
    root.make("lib").map_err(|error| root.at("lib", error))?;
    let lib = root.folder(OsStr::new("lib"))?;
    copy("lib/store.d.ts", &lib, "store.d.ts")?;
    lib.install("protocol.gen.ts", crate::codegen::PROTOCOL.as_bytes())?;
    if root.is_file("tsconfig.json").map_err(|error| root.at("tsconfig.json", error))?.is_none() {
        copy("tsconfig.json", &root, "tsconfig.json")?;
    }
    Ok(())
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn reset_marker_distinguishes_a_fresh_folder_from_a_link() {
        let temp = tempfile::tempdir().unwrap();
        let data = temp.path().join("new/data");
        assert_eq!(ResetMarker::read(&data).unwrap(), None);
        assert!(!data.exists());
        let first = ResetMarker { epoch: 1.into(), pending: true };
        first.save(&data).unwrap();
        assert_eq!(ResetMarker::read(&data).unwrap(), Some(first));
        let link = temp.path().join("alias");
        std::os::unix::fs::symlink(&data, &link).unwrap();
        assert!(ResetMarker::read(&link).is_err() && first.save(&link).is_err());
    }

    #[test]
    fn reset_marker_checks_the_epoch_under_the_same_lock_as_the_rename() {
        let temp = tempfile::tempdir().unwrap();
        let data = temp.path();
        let older = ResetMarker { epoch: 4.into(), pending: true };
        let newer = ResetMarker { epoch: 5.into(), pending: false };
        // Another window has checked the epoch but not yet renamed its replacement.
        let other = fs::File::open(data).unwrap();
        other.try_lock().unwrap();
        assert!(older.save(data).is_err());
        assert_eq!(ResetMarker::read(data).unwrap(), None);
        drop(other);
        newer.save(data).unwrap();
        assert!(older.save(data).is_err());
        assert!(ResetMarker { pending: true, ..newer }.save(data).is_err());
        assert!(ResetMarker { pending: false, ..older }.release(data).is_err());
        assert_eq!(ResetMarker::read(data).unwrap(), Some(newer));
        newer.release(data).unwrap();
        assert_eq!(ResetMarker::read(data).unwrap(), None);
    }

    #[test]
    fn a_folder_that_is_swapped_for_a_link_is_still_the_one_that_was_opened() {
        use std::os::unix::fs::symlink;
        let (user, outside) = (tempfile::TempDir::new().unwrap(), tempfile::TempDir::new().unwrap());
        let (root, moved) = (user.path().join("ui"), user.path().join("moved"));
        fs::create_dir_all(root.join("panels")).unwrap();
        fs::write(root.join("panels/old.error"), "ours").unwrap();
        for name in ["old.error", "work.error"] {
            fs::write(outside.path().join(name), "mine").unwrap();
        }
        let (folder, name) = Folder::of(&root, "panels/work.error").unwrap();
        // between the look and the write
        fs::rename(root.join("panels"), &moved).unwrap();
        symlink(outside.path(), root.join("panels")).unwrap();
        folder.put(name, b"wrong").unwrap();
        folder.remove("old.error").unwrap();
        assert_eq!(fs::read_to_string(moved.join("work.error")).unwrap(), "wrong");
        assert!(!moved.join("old.error").exists());
        for name in ["old.error", "work.error"] {
            assert_eq!(fs::read_to_string(outside.path().join(name)).unwrap(), "mine", "{name}");
        }
        assert_eq!(fs::read_dir(outside.path()).unwrap().count(), 2);
    }

    #[test]
    fn a_new_file_is_the_users_alone_under_a_name_nobody_can_guess() {
        use std::os::unix::fs::PermissionsExt as _;
        let user = tempfile::TempDir::new().unwrap();
        let folder = Folder::open(user.path()).unwrap();
        let mut names = BTreeSet::new();
        for _ in 0..64 {
            let (name, file) = folder.beside("work.error").unwrap();
            let random = name.strip_prefix(".work.error.").and_then(|name| name.strip_suffix(".tmp")).unwrap();
            assert!(random.len() == 32 && random.bytes().all(|byte| byte.is_ascii_hexdigit()), "{name}");
            assert_eq!(file.metadata().unwrap().permissions().mode() & 0o777, 0o600);
            // a counter or the time would have its high digits in common
            names.insert(random[..16].to_string());
            folder.discard(&name, &file);
        }
        assert_eq!(names.len(), 64);
        assert_eq!(fs::read_dir(user.path()).unwrap().count(), 0, "its own it removes");
    }

    #[test]
    fn what_took_the_place_of_a_new_file_is_neither_put_nor_removed() {
        let user = tempfile::TempDir::new().unwrap();
        let folder = Folder::open(user.path()).unwrap();
        fs::write(user.path().join("work.error"), "before").unwrap();
        let (beside, file) = folder.beside("work.error").unwrap();
        // `file` is still open, so its number is not given to another
        fs::remove_file(user.path().join(&beside)).unwrap();
        fs::write(user.path().join(&beside), "someone's").unwrap();
        assert!(folder.place(&beside, &file, "work.error").is_err());
        folder.discard(&beside, &file);
        assert_eq!(fs::read_to_string(user.path().join(&beside)).unwrap(), "someone's");
        assert_eq!(fs::read_to_string(user.path().join("work.error")).unwrap(), "before");
        // nor does a link to the very file pass for it
        let (beside, file) = folder.beside("work.error").unwrap();
        fs::rename(user.path().join(&beside), user.path().join("moved")).unwrap();
        std::os::unix::fs::symlink("moved", user.path().join(&beside)).unwrap();
        assert!(folder.place(&beside, &file, "work.error").is_err());
        folder.discard(&beside, &file);
        assert!(user.path().join(&beside).is_symlink());
    }
}
