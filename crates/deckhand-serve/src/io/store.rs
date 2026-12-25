//! The core's store on the drive: [`deckhand_files::sqlite::rows`], as the engine wants it.

use std::path::{Path, PathBuf};

use deckhand_core::{
    engine::io::{Found, Lasts, Marked, Storage, Stored},
    model::rows::Change,
};
use deckhand_files::{
    sqlite::{is_full, rows::Rows},
    write,
};
use deckhand_os::{machine, places};
use deckhand_protocol::error::{ErrorCode, Refusal};

/// Only for the core that has the lock ([`deckhand_os::lock`]).
#[derive(Debug)]
pub struct Store {
    path: PathBuf,
    rows: Option<Rows>,
}

impl Store {
    /// The one in this data folder. It is opened, or made, by the first `load`.
    pub fn of(data: &Path) -> Self {
        Self { path: places::store(data), rows: None }
    }
    fn open(&mut self) -> Result<Found, Box<dyn std::error::Error>> {
        self.rows = None;
        let (rows, all) = Rows::open(&self.path, &machine::this_start()?)?;
        let all = all.into_iter().map(|[table, key, row]| Stored { table, key, row }).collect();
        let (revision, may_lack) = (rows.revision(), rows.may_lack());
        self.rows = Some(rows);
        Ok(Found { rows: all, revision, may_lack, marked: Marked::Nothing })
    }
}

impl Storage for Store {
    fn load(&mut self) -> Result<Found, String> {
        self.open().map_err(|why| format!("Deckhand can't read its store, and has left it as it is. {}: {why}", self.path.display()))
    }
    fn commit(&mut self, changes: &[Change], lasts: Lasts) -> Result<u64, Refusal> {
        let lasts = match lasts {
            Lasts::Crash => write::Lasts::Crash,
            Lasts::PowerCut => write::Lasts::PowerCut,
        };
        let changes = changes.iter().map(|change| (change.table, &*change.key, change.row.as_deref()));
        self.rows.as_mut().expect("it was loaded").commit(changes, lasts).map_err(|why| {
            if is_full(&why) {
                Refusal::new(ErrorCode::DiskFull, "The disk is full, so nothing can be stored.")
            } else {
                Refusal::new(ErrorCode::NoAccess, format!("Deckhand's store can't be written to: {why}."))
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use std::{
        fs,
        os::unix::fs::PermissionsExt,
        time::{Duration, Instant},
    };

    use super::*;

    fn data() -> (tempfile::TempDir, PathBuf) {
        let folder = tempfile::tempdir().unwrap();
        fs::create_dir(folder.path().join("v2")).unwrap();
        let path = places::store(folder.path());
        (folder, path)
    }
    fn change(key: &str, row: Option<&str>) -> Change {
        Change { table: "tabs", key: key.into(), row: row.map(Into::into) }
    }
    fn texts(found: Found) -> Vec<String> {
        found.rows.into_iter().map(|it| format!("{} {} {}", it.table, it.key, it.row)).collect()
    }

    #[test]
    fn a_core_finds_what_the_one_before_it_stored() {
        let (data, _) = data();
        let mut store = Store::of(data.path());
        let found = store.load().unwrap();
        assert!(!found.may_lack && found.rows.is_empty());
        let first = store.commit(&[change("\"a\"", Some("1")), change("\"b\"", Some("2"))], Lasts::Crash).unwrap();
        let next = store.commit(&[change("\"a\"", None), change("\"b\"", Some("\"é\""))], Lasts::PowerCut).unwrap();
        assert!(next > first);
        drop(store);
        let mut store = Store::of(data.path());
        let found = store.load().unwrap();
        assert!(!found.may_lack);
        assert_eq!(texts(found), ["tabs \"b\" \"é\""]);
        assert!(store.commit(&[], Lasts::PowerCut).unwrap() > next);
    }

    /// Each of them says which file it is, and none counts as an empty store.
    #[test]
    fn a_store_that_cant_be_used_is_named() {
        let (data, path) = data();
        let mut store = Store::of(data.path());
        store.load().unwrap();
        store.commit(&[change("\"a\"", Some("1"))], Lasts::Crash).unwrap();
        drop(store);
        let load = || Store::of(data.path()).load();
        assert_eq!(texts(load().unwrap()), ["tabs \"a\" 1"]);
        let good = fs::read(&path).unwrap();
        let refused = |why: &str| assert_eq!(load().unwrap_err(), format!("Deckhand can't read its store, and has left it as it is. {}: {why}", path.display()));
        for (bytes, why) in [(&b""[..], "the database is damaged"), (b"something else, and long enough", "the database is damaged")] {
            fs::write(&path, bytes).unwrap();
            refused(why);
        }
        let mut newer = good.clone();
        newer[60..64].copy_from_slice(&2_u32.to_be_bytes()); // (its schema's number, where SQLite's format has it)
        fs::write(&path, newer).unwrap();
        refused("a newer version of Deckhand has written this database");
        fs::write(&path, &good).unwrap();
        let folder = path.parent().unwrap();
        for (what, mode, why) in [(&*path, 0o400, "Permission denied (os error 13)"), (&*path, 0o000, "Permission denied (os error 13)"), (folder, 0o500, "attempt to write a readonly database")] {
            let before = what.metadata().unwrap().permissions();
            fs::set_permissions(what, fs::Permissions::from_mode(mode)).unwrap();
            refused(why);
            fs::set_permissions(what, before).unwrap();
        }
        assert_eq!(texts(load().unwrap()), ["tabs \"a\" 1"], "and it is all there");
    }
    /// More than anybody has: v1's largest state is a few thousand. On a real disk, with real waits.
    #[test]
    fn ten_thousand_rows_are_no_wait() {
        let (data, path) = data();
        let mut store = Store::of(data.path());
        store.load().unwrap();
        let text = format!("\"{}\"", "x".repeat(400));
        let rows = |keys: std::ops::Range<usize>| keys.map(|key| change(&key.to_string(), Some(&text))).collect::<Vec<_>>();
        let measure = |what: &str, most: u64, times: u32, does: &mut dyn FnMut(usize)| {
            let begun = Instant::now();
            (0..times as usize).for_each(does);
            let each = begun.elapsed() / times;
            println!("{what}: {each:?}");
            assert!(each < Duration::from_millis(most), "{what} took {each:?}");
        };
        let all = rows(0..10_000);
        measure("a commit of 10,000 rows", 10_000, 1, &mut |_| _ = store.commit(&all, Lasts::PowerCut).unwrap());
        measure("a commit of a row, for a crash", 100, 500, &mut |n| _ = store.commit(&rows(n..n + 1), Lasts::Crash).unwrap());
        measure("a commit of a row, for a power cut", 5_000, 5, &mut |n| _ = store.commit(&rows(n..n + 1), Lasts::PowerCut).unwrap());
        drop(store);
        let mut store = Store::of(data.path());
        measure("opening and loading them", 5_000, 1, &mut |_| assert_eq!(store.load().unwrap().rows.len(), 10_000));
        println!("{} bytes", path.metadata().unwrap().len());
    }
}
