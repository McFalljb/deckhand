//! How often each operation waits for the disk, to the exact number. On a Mac a [`Kept`] flushes the whole drive for
//! every program that runs, so an operation has one at most, and what comes before it is only put in order.

use crate::{
    accounts::update,
    credentials::{Credentials, Places},
    json_file::JsonFile,
    lock::Lock,
    package::{Package, copy_path, keep_copies, make_copy},
    programs::{self, Part},
    read::Of,
    save::{Saved, look, save},
    tree::{TreeLimits, copy_out},
    write::{
        Lasts,
        Sync::{Given, InOrder, Kept},
        log::{
            Did::{self, Named, Sync},
            NO_BARRIER, take,
        },
        make_folder, write_atomic,
    },
};
use std::{fs, time::SystemTime};

const TEXT: [Did; 1] = [Sync(InOrder)];
const NAME: [Did; 2] = [Named, Sync(Kept)];

/// What an operation did, in its order.
fn did<T>(operation: impl FnOnce() -> T) -> Vec<Did> {
    take();
    operation();
    take()
}

#[test]
fn a_file_is_put_in_order_before_its_name_and_kept_once_after_it() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("a");
    let credentials = Credentials::new(&Places::default());
    let one_save = || {
        let found = look(&path, &credentials, 100).unwrap();
        did(|| assert!(matches!(save(found, b"text", 0o600), Saved::Saved(_))))
    };
    let whole = [&TEXT[..], &NAME].concat();
    assert_eq!(one_save(), whole, "a new file");
    assert_eq!(one_save(), whole, "one that is there");
    assert_eq!(did(|| write_atomic(&path, b"text", 0o600, Lasts::PowerCut).unwrap()), whole);
    assert_eq!(did(|| write_atomic(&path, b"text", 0o600, Lasts::Crash).unwrap()), [Named]);

    // a disk that can't put writes in order has the text before its name all the same
    NO_BARRIER.set(true);
    let whole_without = [&TEXT[..], &[Sync(Kept)], &NAME].concat();
    assert_eq!(one_save(), whole_without);
    assert_eq!(did(|| write_atomic(&path, b"text", 0o600, Lasts::PowerCut).unwrap()), whole_without);
    NO_BARRIER.set(false);

    // with folders to make, and a file to keep a copy of
    for (lasts, new, again) in [(Lasts::PowerCut, [&[Sync(Given); 2][..], &whole].concat(), [&TEXT[..], &[Named], &whole].concat()), (Lasts::Crash, vec![Named], vec![Named; 2])] {
        let path = folder.path().join(format!("{lasts:?}/deep/a"));
        let (mut file, _) = JsonFile::<u32>::open(&path, 100, lasts, SystemTime::UNIX_EPOCH);
        assert_eq!(did(|| file.save(&1, SystemTime::UNIX_EPOCH).unwrap()), new, "{lasts:?}");
        file.keep_a_copy();
        assert_eq!(did(|| file.save(&2, SystemTime::UNIX_EPOCH).unwrap()), again, "{lasts:?}");
    }
    assert_eq!(did(|| make_folder(&folder.path().join("x/y/z")).unwrap()), [Sync(Given), Sync(Given), Sync(Kept)]);
    assert_eq!(did(|| make_folder(&folder.path().join("x/y/z")).unwrap()), []);
    let accounts = folder.path().join("antigravity/accounts.json");
    let one_update = || did(|| update(&accounts, 1000, SystemTime::now(), |all| all.insert("a".into(), 1.into()).is_none()).unwrap());
    assert_eq!(one_update(), [&[Sync(Given)][..], &whole].concat(), "a new folder");
    assert_eq!(one_update(), [], "nothing to change");
    assert_eq!(did(|| drop(Lock::take(&folder.path().join("lock"), SystemTime::now()).unwrap())), []);
    assert_eq!(did(|| programs::switch(&folder.path().join("link"), "x".as_ref()).unwrap()), [Named]);
    assert_eq!(did(|| programs::settle(folder.path()).unwrap()), [Sync(InOrder)]);
    // what is in it, and then its name: before the link to it, which has the one that is kept after it
    assert_eq!(did(|| drop(programs::links(folder.path(), "links-", &[("a", "b".into())]).unwrap())), [Sync(InOrder); 2]);
    assert_eq!(did(|| programs::keep(folder.path()).unwrap()), [Sync(Kept)]);
}

#[test]
fn a_copy_of_many_files_waits_as_often_as_one_of_a_single_file() {
    let folder = tempfile::tempdir().unwrap();
    let limits = TreeLimits { entries: 100, depth: 3, file_bytes: 100, bytes: 1000 };
    for files in [1, 50] {
        let (from, packages) = (folder.path().join(format!("{files}")), folder.path().join("packages"));
        fs::create_dir_all(from.join("deep/er")).unwrap();
        (0..files).for_each(|n| fs::write(from.join(format!("deep/er/{n}")), "text").unwrap());
        fs::create_dir_all(packages.join("p")).unwrap();
        let package = Package::read(&from, limits, Of::Deckhand).unwrap();
        // the files and the two folders in it, in any order, then the folder itself, its name, and once for all
        let whole = [&vec![Sync(Given); files + 2][..], &TEXT, &NAME].concat();
        assert_eq!(did(|| make_copy(&packages, "p", &package).unwrap()), whole, "{files} files");
        assert!(copy_path(&packages, "p", package.hash()).exists());
        assert_eq!(did(|| make_copy(&packages, "p", &package).unwrap()), [Sync(Kept)], "it is there, and may only just be");
        assert_eq!(did(|| copy_out(&from, folder.path(), format!("out {files}").as_ref(), limits).unwrap()), whole);
        assert_eq!(did(|| keep_copies(&packages, "p", &[]).unwrap()), []);
        // and programs, whose links come after them and are kept with them
        let parts = [Part { from, to: "all".into() }];
        let copied = || programs::copy(&parts, folder.path(), limits, Of::Deckhand).unwrap().put(format!("programs {files}").as_ref()).unwrap();
        let in_order = [&vec![Sync(Given); files + 3][..], &[Sync(InOrder), Named, Sync(InOrder)]].concat();
        assert_eq!([did(copied), did(copied)], [in_order.clone(), in_order], "new, and in the place of one that is there");
    }
}

#[cfg(feature = "sqlite")]
mod databases {
    use super::*;
    use crate::sqlite::{Schema, open};
    use rusqlite::{Connection, ffi};
    use std::{
        cell::RefCell,
        ffi::{c_char, c_int},
        path::Path,
        sync::OnceLock,
        time::Duration,
    };

    type SyncFn = unsafe extern "C" fn(*mut ffi::sqlite3_file, c_int) -> c_int;

    struct Original(*mut ffi::sqlite3_vfs);
    // SAFETY: SQLite's own table of functions, which is there for as long as the program and never changes
    unsafe impl Send for Original {}
    // SAFETY: the same
    unsafe impl std::marker::Sync for Original {}

    static ORIGINAL: OnceLock<Original> = OnceLock::new();
    static SYNC: OnceLock<SyncFn> = OnceLock::new();

    thread_local! {
        /// The syncs of SQLite's files in this thread: whether each asked for a full flush.
        static FULL: RefCell<Vec<bool>> = const { RefCell::new(Vec::new()) };
    }

    unsafe extern "C" fn sync(file: *mut ffi::sqlite3_file, flags: c_int) -> c_int {
        FULL.with_borrow_mut(|all| all.push(flags & 0x0f == ffi::SQLITE_SYNC_FULL));
        // SAFETY: SQLite's own call, handed on
        unsafe { SYNC.get().unwrap()(file, flags) }
    }

    unsafe extern "C" fn open_file(_: *mut ffi::sqlite3_vfs, name: *const c_char, file: *mut ffi::sqlite3_file, flags: c_int, out: *mut c_int) -> c_int {
        let original = ORIGINAL.get().unwrap().0;
        // SAFETY: SQLite's own call, handed on to the functions it is meant for. A file that was opened has a table of
        // functions, and gets a copy that is never freed, as SQLite expects of one
        unsafe {
            let result = (*original).xOpen.unwrap()(original, name, file, flags, out);
            if let Some(methods) = (*file).pMethods.as_ref()
                && result == ffi::SQLITE_OK
            {
                SYNC.get_or_init(|| methods.xSync.unwrap());
                (*file).pMethods = Box::leak(Box::new(ffi::sqlite3_io_methods { xSync: Some(sync), ..*methods }));
            }
            result
        }
    }

    /// From here on SQLite opens its files through [`open_file`].
    fn count_syncs() {
        ORIGINAL.get_or_init(|| {
            // SAFETY: the default functions are there after the first call that needs them. The copy is never freed
            unsafe {
                let original = ffi::sqlite3_vfs_find(std::ptr::null());
                let counting = Box::leak(Box::new(ffi::sqlite3_vfs { xOpen: Some(open_file), pNext: std::ptr::null_mut(), zName: c"counting".as_ptr(), ..*original }));
                assert_eq!(ffi::sqlite3_vfs_register(counting, 1), ffi::SQLITE_OK);
                Original(original)
            }
        });
    }

    /// Full flushes, with those of our own, and the other syncs.
    fn syncs<T>(operation: impl FnOnce() -> T) -> ((usize, usize), T) {
        FULL.take();
        take();
        let result = operation();
        let (full, own) = (FULL.take(), take());
        assert!(own.iter().all(|did| *did == Sync(Kept)));
        let flushes = full.iter().filter(|full| **full).count();
        ((flushes + own.len(), full.len() - flushes), result)
    }

    const SCHEMA: Schema = Schema { id: 7, steps: &["CREATE TABLE a (n INTEGER) STRICT"] };

    #[test]
    fn a_commit_waits_once_if_it_must_and_never_if_it_need_not() {
        count_syncs();
        let folder = tempfile::tempdir().unwrap();
        let commit = |connection: &Connection| syncs(|| connection.execute("INSERT INTO a VALUES (1)", []).unwrap()).0;
        // each as (full flushes, others). A commit after a checkpoint starts the log again, which SQLite puts in order
        // with a flush of its own; and a checkpoint has two, before and after it moves the log into the file
        struct Row {
            new: (usize, usize),
            commit: (usize, usize),
            checkpoint: (usize, usize),
            first_after_it: (usize, usize),
            open: (usize, usize),
        }
        let kept = Row { new: (1, 5), commit: (1, 0), checkpoint: (2, 0), first_after_it: (2, 0), open: (1, 0) };
        let not = Row { new: (0, 4), commit: (0, 0), checkpoint: (0, 2), first_after_it: (0, 1), open: (0, 0) };
        for (lasts, row) in [(Lasts::PowerCut, kept), (Lasts::Crash, not)] {
            let path = folder.path().join(format!("{lasts:?}.db"));
            let open = |path: &Path| open(path, &SCHEMA, lasts, Duration::from_secs(1)).unwrap();
            let (new, connection) = syncs(|| open(&path));
            assert_eq!(new, row.new, "{lasts:?}");
            assert_eq!([commit(&connection), commit(&connection)], [row.commit; 2], "{lasts:?}");
            let (checkpoint, ()) = syncs(|| connection.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(())).unwrap());
            assert_eq!(checkpoint, row.checkpoint, "{lasts:?}");
            assert_eq!([commit(&connection), commit(&connection)], [row.first_after_it, row.commit], "{lasts:?}");
            // the last one to close it moves the log, if there is any
            assert_eq!(syncs(|| drop(connection)).0, row.checkpoint, "{lasts:?}");
            let (again, connection) = syncs(|| open(&path));
            assert_eq!((again, syncs(|| drop(connection)).0), (row.open, (0, 0)), "{lasts:?}");
        }
    }
}
