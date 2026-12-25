//! For tests: SQLite's files on a drive that can be cut off. It counts the syncs, breaks off at any step of a commit, and
//! knows what a power cut can leave: of all that was written since a file's last sync any part, in any order.
//!
//! What it does is told to a thread, and [`begin`] is for the whole test program.

use crate::write::log::{self, Did};
use rusqlite::ffi;
use std::{
    cell::RefCell,
    collections::BTreeMap,
    ffi::{CStr, OsStr, c_char, c_int},
    fs, io,
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
    sync::OnceLock,
};

/// What goes wrong from some step on. A step is whatever changes a file, or waits for the drive.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trouble {
    /// The program is killed: nothing it does counts any more.
    Killed,
    /// The disk is full.
    Full,
    /// The drive says that it couldn't take what it was given.
    NoSync,
    /// It says so once, as Linux does. What it was given is lost, and the next sync says that all is well.
    LostOnce,
}

enum Step {
    Write(usize, Vec<u8>),
    Length(usize),
    Removed,
}

/// A file as the drive has it for sure, and what was done to it since.
#[derive(Default)]
struct Kept {
    synced: Vec<u8>,
    since: Vec<Step>,
}

#[derive(Default)]
struct Drive {
    files: BTreeMap<PathBuf, Kept>,
    open: BTreeMap<usize, (Methods, PathBuf)>,
    /// The syncs: whether each asked for a full flush.
    syncs: Vec<bool>,
    /// How many steps are left until then, what it is, and whether it was met.
    trouble: Option<(usize, Trouble, bool)>,
}

type Methods = &'static ffi::sqlite3_io_methods;

thread_local! {
    static DRIVE: RefCell<Drive> = RefCell::default();
}

struct Original(*mut ffi::sqlite3_vfs);
// SAFETY: SQLite's own table of functions, which is there for as long as the program and never changes
unsafe impl Send for Original {}
// SAFETY: the same
unsafe impl Sync for Original {}
static ORIGINAL: OnceLock<Original> = OnceLock::new();

/// From here on SQLite's files are on this drive. The syncs aren't really done.
pub fn begin() {
    log::ONLY_NOTED.set(true);
    ORIGINAL.get_or_init(|| {
        // SAFETY: the default functions are there after the first call that needs them. The copy is never freed
        unsafe {
            let original = ffi::sqlite3_vfs_find(std::ptr::null());
            let ours = Box::leak(Box::new(ffi::sqlite3_vfs { xOpen: Some(open), xDelete: Some(delete), pNext: std::ptr::null_mut(), zName: c"drive".as_ptr(), ..*original }));
            assert_eq!(ffi::sqlite3_vfs_register(ours, 1), ffi::SQLITE_OK);
            Original(original)
        }
    });
}

/// Full flushes of an operation, with those that aren't SQLite's, and the other syncs.
pub fn syncs<T>(operation: impl FnOnce() -> T) -> ((usize, usize), T) {
    DRIVE.with_borrow_mut(|drive| drive.syncs.clear());
    log::take();
    let result = operation();
    let all = DRIVE.with_borrow_mut(|drive| std::mem::take(&mut drive.syncs));
    let own = log::take().iter().filter(|did| matches!(did, Did::Sync(_))).count();
    let full = all.iter().filter(|full| **full).count();
    ((full + own, all.len() - full), result)
}

/// Does something while from its step `at` on there is trouble. Whether it met with any.
pub fn with<T>(at: usize, trouble: Trouble, operation: impl FnOnce() -> T) -> (bool, T) {
    DRIVE.with_borrow_mut(|drive| drive.trouble = Some((at, trouble, false)));
    let result = operation();
    (DRIVE.with_borrow_mut(|drive| drive.trouble.take()).expect("nobody else takes it").2, result)
}

/// All that is in the folder is on the drive.
pub fn settle(folder: &Path) {
    let read = |entry: fs::DirEntry| (entry.path(), Kept { synced: fs::read(entry.path()).unwrap(), since: vec![] });
    let files = fs::read_dir(folder).unwrap().map(|entry| read(entry.unwrap())).collect();
    DRIVE.with_borrow_mut(|drive| drive.files = files);
}

/// The power goes, and comes back. `chance` says of each thing that wasn't synced whether it was in time. Nobody may have a file
/// open.
pub fn cut(mut chance: impl FnMut() -> u64) {
    DRIVE.with_borrow_mut(|drive| {
        for (path, kept) in &mut drive.files {
            let mut left = Some(std::mem::take(&mut kept.synced));
            for step in kept.since.drain(..) {
                let was_in_time = chance().is_multiple_of(2);
                match step {
                    // (a file that is still there gets nothing of what a new one of its name got)
                    Step::Removed if !was_in_time => break,
                    Step::Write(at, mut bytes) if !was_in_time => {
                        // (a drive writes sectors, each whole)
                        bytes.truncate((chance() as usize % (bytes.len() / 512 + 1)) * 512);
                        if !bytes.is_empty() {
                            does(&mut left, Step::Write(at, bytes));
                        }
                    }
                    Step::Length(_) if !was_in_time => {}
                    step => does(&mut left, step),
                }
            }
            match left {
                Some(left) => {
                    fs::write(path, &left).unwrap();
                    kept.synced = left;
                }
                None => drop(fs::remove_file(path)),
            }
        }
    });
}

fn does(file: &mut Option<Vec<u8>>, step: Step) {
    match step {
        Step::Removed => *file = None,
        Step::Length(length) => file.get_or_insert_default().resize(length, 0),
        Step::Write(at, bytes) => {
            let file = file.get_or_insert_default();
            file.resize(file.len().max(at + bytes.len()), 0);
            file[at..at + bytes.len()].copy_from_slice(&bytes);
        }
    }
}

impl Drive {
    /// What becomes of the next step.
    fn step(&mut self) -> Option<Trouble> {
        let (left, trouble, is_met) = self.trouble.as_mut()?;
        if *left > 0 {
            *left -= 1;
            return None;
        }
        *is_met = true;
        Some(*trouble)
    }
    fn did(&mut self, path: &Path, step: Step) {
        self.files.entry(path.into()).or_default().since.push(step);
    }
}

/// Somebody else than SQLite writes this in a file.
pub fn gets(path: &Path, at: u64, bytes: &[u8]) -> io::Result<()> {
    DRIVE.with_borrow_mut(|drive| match drive.step() {
        Some(Trouble::Killed) => Err(io::ErrorKind::Other.into()),
        Some(Trouble::Full) => Err(io::ErrorKind::StorageFull.into()),
        None | Some(Trouble::NoSync | Trouble::LostOnce) => {
            drive.did(path, Step::Write(at as usize, bytes.into()));
            Ok(())
        }
    })
}

/// Somebody else than SQLite gives a file its name.
pub fn names() -> io::Result<()> {
    if DRIVE.with_borrow_mut(Drive::step) == Some(Trouble::Killed) { Err(io::ErrorKind::Other.into()) } else { Ok(()) }
}

/// The functions of the file that SQLite means, and its path.
fn of(file: *mut ffi::sqlite3_file) -> (Methods, PathBuf) {
    DRIVE.with_borrow(|drive| drive.open[&(file as usize)].clone())
}

unsafe extern "C" fn write(file: *mut ffi::sqlite3_file, from: *const std::ffi::c_void, length: c_int, at: ffi::sqlite3_int64) -> c_int {
    let (methods, path) = of(file);
    match DRIVE.with_borrow_mut(Drive::step) {
        Some(Trouble::Killed) => return ffi::SQLITE_IOERR_WRITE,
        Some(Trouble::Full) => return ffi::SQLITE_FULL,
        None | Some(Trouble::NoSync | Trouble::LostOnce) => {}
    }
    // SAFETY: SQLite's own call, handed on, with as many bytes as it says
    let (result, bytes) = unsafe { (methods.xWrite.unwrap()(file, from, length, at), std::slice::from_raw_parts(from.cast::<u8>(), length as usize)) };
    if result == ffi::SQLITE_OK {
        DRIVE.with_borrow_mut(|drive| drive.did(&path, Step::Write(at as usize, bytes.into())));
    }
    result
}

unsafe extern "C" fn truncate(file: *mut ffi::sqlite3_file, length: ffi::sqlite3_int64) -> c_int {
    let (methods, path) = of(file);
    if DRIVE.with_borrow_mut(Drive::step) == Some(Trouble::Killed) {
        return ffi::SQLITE_IOERR_TRUNCATE;
    }
    // SAFETY: SQLite's own call, handed on
    let result = unsafe { methods.xTruncate.unwrap()(file, length) };
    if result == ffi::SQLITE_OK {
        DRIVE.with_borrow_mut(|drive| drive.did(&path, Step::Length(length as usize)));
    }
    result
}

unsafe extern "C" fn sync(file: *mut ffi::sqlite3_file, flags: c_int) -> c_int {
    let (_, path) = of(file);
    DRIVE.with_borrow_mut(|drive| {
        drive.syncs.push(flags & 0x0f == ffi::SQLITE_SYNC_FULL);
        let trouble = drive.step();
        let kept = drive.files.entry(path).or_default();
        if trouble == Some(Trouble::LostOnce) {
            // (the file that has this name now. That another one had it before, and was removed, is no part of it)
            let own = kept.since.iter().rposition(|step| matches!(step, Step::Removed)).map_or(0, |at| at + 1);
            kept.since.truncate(own);
            drive.trouble = Some((usize::MAX, Trouble::LostOnce, true));
        }
        if trouble.is_some_and(|trouble| trouble != Trouble::Full) {
            return ffi::SQLITE_IOERR_FSYNC;
        }
        let mut whole = Some(std::mem::take(&mut kept.synced));
        kept.since.drain(..).for_each(|step| does(&mut whole, step));
        kept.synced = whole.unwrap_or_default();
        ffi::SQLITE_OK
    })
}

unsafe extern "C" fn delete(_: *mut ffi::sqlite3_vfs, name: *const c_char, folder_too: c_int) -> c_int {
    let original = ORIGINAL.get().unwrap().0;
    if DRIVE.with_borrow_mut(Drive::step) == Some(Trouble::Killed) {
        return ffi::SQLITE_IOERR_DELETE;
    }
    // SAFETY: SQLite's own call, handed on to the functions it is meant for, with a name that ends with a zero
    let (result, path) = unsafe { ((*original).xDelete.unwrap()(original, name, folder_too), path(name)) };
    if result == ffi::SQLITE_OK {
        DRIVE.with_borrow_mut(|drive| drive.did(&path, Step::Removed));
    }
    result
}

unsafe extern "C" fn open(_: *mut ffi::sqlite3_vfs, name: *const c_char, file: *mut ffi::sqlite3_file, flags: c_int, out: *mut c_int) -> c_int {
    let original = ORIGINAL.get().unwrap().0;
    // SAFETY: (a file for the moment has no name) a name ends with a zero
    let path = if name.is_null() { PathBuf::new() } else { unsafe { path(name) } };
    if flags & ffi::SQLITE_OPEN_CREATE != 0 && !path.exists() && DRIVE.with_borrow_mut(Drive::step) == Some(Trouble::Killed) {
        // SAFETY: `file` is writable, and one without functions isn't closed
        unsafe { (*file).pMethods = std::ptr::null() };
        return ffi::SQLITE_CANTOPEN;
    }
    // SAFETY: SQLite's own call, handed on to the functions it is meant for. A file that was opened has a table of
    // functions, and gets a copy that is never freed, as SQLite expects of one
    unsafe {
        let result = (*original).xOpen.unwrap()(original, name, file, flags, out);
        if let Some(methods) = (*file).pMethods.as_ref()
            && result == ffi::SQLITE_OK
        {
            DRIVE.with_borrow_mut(|drive| drive.open.insert(file as usize, (methods, path)));
            (*file).pMethods = Box::leak(Box::new(ffi::sqlite3_io_methods { xWrite: Some(write), xTruncate: Some(truncate), xSync: Some(sync), ..*methods }));
        }
        result
    }
}

unsafe fn path(name: *const c_char) -> PathBuf {
    // SAFETY: the caller says that it is a name
    OsStr::from_bytes(unsafe { CStr::from_ptr(name) }.to_bytes()).into()
}
