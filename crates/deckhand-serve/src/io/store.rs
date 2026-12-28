//! The core's store on the drive: [`deckhand_files::sqlite::rows`], as the engine wants it.

use std::fs::Metadata;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use deckhand_core::{
    engine::io::{Found, Lasts, Marked, Storage, Stored},
    model::rows::Change,
};
use deckhand_files::{
    sqlite::{
        is_full,
        rows::{FileId, Rows, SealedImage},
    },
    write,
};
use deckhand_os::{machine, places};
use deckhand_protocol::error::{ErrorCode, Refusal};

#[derive(Debug, Clone, Copy)]
enum OpenMode {
    OpenOrCreate,
    Existing(Option<FileId>),
}

/// Only for the core that has the lock ([`deckhand_os::lock`]).
#[derive(Debug)]
pub struct Store {
    path: PathBuf,
    mode: OpenMode,
    rows: Option<Rows>,
}

impl Store {
    /// The one in this data folder. It is opened, or made, by the first `load`.
    pub fn of(data: &Path) -> Self {
        Self::at(places::store(data))
    }
    /// A store at an explicit path, such as inside a staging folder before publication.
    pub fn at(path: PathBuf) -> Self {
        Self { path, mode: OpenMode::OpenOrCreate, rows: None }
    }
    /// An already-existing store that must never be created if missing, optionally pinned to an expected `(dev, ino)`.
    pub fn existing(path: PathBuf, expected: Option<FileId>) -> Self {
        Self { path, mode: OpenMode::Existing(expected), rows: None }
    }
    fn open(&mut self) -> Result<Found, Box<dyn std::error::Error>> {
        self.rows = None;
        let start = machine::this_start()?;
        let (rows, all) = match self.mode {
            OpenMode::OpenOrCreate => Rows::open(&self.path, &start)?,
            OpenMode::Existing(expected) => Rows::open_existing(&self.path, &start, expected)?,
        };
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
    fn row(&self, table: &str, key: &str) -> Result<Option<String>, Refusal> {
        let row = self.rows.as_ref().expect("it was loaded").row(table, key);
        row.map_err(|why| Refusal::new(ErrorCode::NoAccess, format!("Deckhand's store can't be read: {why}.")))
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

/// Bounded pathless in-memory SQLite store for offline composition and verification.
/// Never touches the filesystem; produces a sealed SQLite image bound to a target descriptor's metadata.
#[derive(Debug)]
pub struct DraftStore {
    max_bytes: usize,
    rows: Option<Rows>,
    seed: Option<Vec<Stored>>,
    may_lack: bool,
}

impl DraftStore {
    /// Starts an empty pathless in-memory store capped to `max_bytes`.
    pub fn empty(max_bytes: usize) -> Self {
        Self { max_bytes, rows: None, seed: None, may_lack: false }
    }

    /// Loads a disposable writable in-memory copy from a serialized SQLite image while keeping `image` immutable.
    pub fn from_image(image: &[u8], expected_file: &str, max_bytes: usize) -> Result<Self, String> {
        let start = machine::this_start().map_err(|why| format!("cannot identify machine boot: {why}"))?;
        let (rows, all) = Rows::from_bytes(image, &start, expected_file, max_bytes).map_err(|why| format!("staged store image could not be verified: {why}"))?;
        let may_lack = rows.may_lack();
        let all = all.into_iter().map(|[table, key, row]| Stored { table, key, row }).collect();
        Ok(Self { max_bytes, rows: Some(rows), seed: Some(all), may_lack })
    }

    /// Whether the loaded image failed start or file-identity verification.
    pub fn may_lack(&self) -> bool {
        self.may_lack
    }

    /// Consumes the in-memory connection, binds `store.file` to `about`, and serializes this
    /// store into a bounded immutable [`SealedImage`] without allocating a third copy.
    pub fn seal_into(&mut self, about: &Metadata, max_bytes: usize) -> Result<(SealedImage, String), String> {
        self.rows.take().ok_or_else(|| "draft store was not loaded".to_owned())?.seal_into(about, max_bytes).map_err(|why| format!("cannot seal staged store: {why}"))
    }
}

/// Shared handle allowing offline `Core` to drive a [`DraftStore`] while keeping sealing/inspection after `Core` drops.
#[derive(Debug, Clone)]
pub struct DraftHandle(pub Arc<Mutex<DraftStore>>);

impl Storage for DraftHandle {
    fn load(&mut self) -> Result<Found, String> {
        let mut guard = self.0.lock().map_err(|_| "draft store lock poisoned".to_owned())?;
        if let Some(seed) = guard.seed.take() {
            let rows = guard.rows.as_ref().expect("seeded draft has rows");
            return Ok(Found { rows: seed, revision: rows.revision(), may_lack: rows.may_lack(), marked: Marked::Nothing });
        }
        guard.rows = None;
        let start = machine::this_start().map_err(|why| format!("cannot identify machine boot: {why}"))?;
        let (rows, all) = Rows::in_memory(&start, guard.max_bytes).map_err(|why| format!("cannot initialize in-memory store: {why}"))?;
        let all = all.into_iter().map(|[table, key, row]| Stored { table, key, row }).collect();
        let (revision, may_lack) = (rows.revision(), rows.may_lack());
        guard.may_lack = may_lack;
        guard.rows = Some(rows);
        Ok(Found { rows: all, revision, may_lack, marked: Marked::Nothing })
    }

    fn row(&self, table: &str, key: &str) -> Result<Option<String>, Refusal> {
        let guard = self.0.lock().map_err(|_| Refusal::new(ErrorCode::NoAccess, "Draft store lock poisoned."))?;
        let row = guard.rows.as_ref().expect("it was loaded").row(table, key);
        row.map_err(|why| Refusal::new(ErrorCode::NoAccess, format!("Deckhand's store can't be read: {why}.")))
    }

    fn commit(&mut self, changes: &[Change], lasts: Lasts) -> Result<u64, Refusal> {
        let lasts = match lasts {
            Lasts::Crash => write::Lasts::Crash,
            Lasts::PowerCut => write::Lasts::PowerCut,
        };
        let mut guard = self.0.lock().map_err(|_| Refusal::new(ErrorCode::NoAccess, "Draft store lock poisoned."))?;
        let changes = changes.iter().map(|change| (change.table, &*change.key, change.row.as_deref()));
        guard.rows.as_mut().expect("it was loaded").commit(changes, lasts).map_err(|why| {
            if is_full(&why) {
                Refusal::new(ErrorCode::DiskFull, "The staged store exceeded its size budget.")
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

    fn far(key: &str, row: &str) -> Change {
        Change { table: "far/entries", key: key.into(), row: Some(row.into()) }
    }
    /// A start gives none of them, and is none the worse for a broken page under one. Whoever asks for that row is told so.
    #[test]
    fn a_far_row_is_read_when_somebody_asks_for_it() {
        let (data, path) = data();
        let mut store = Store::of(data.path());
        store.load().unwrap();
        let rows: Vec<_> = (0..100).map(|n| far(&format!("\"{n:03}\""), &format!("\"{n:03}{}\"", "x".repeat(1000)))).collect();
        store.commit(&[&rows[..], &[change("\"a\"", Some("1"))]].concat(), Lasts::Crash).unwrap();
        drop(store);
        let mut store = Store::of(data.path());
        assert_eq!(texts(store.load().unwrap()), ["tabs \"a\" 1"]);
        let row = |store: &Store, n: usize| store.row("far/entries", &format!("\"{n:03}\"")).map_err(|why| why.code());
        assert_eq!((row(&store, 50), row(&store, 100)), (Ok(rows[50].row.clone()), Ok(None)));
        drop(store);
        let mut file = fs::read(&path).unwrap();
        let at = file.windows(9).position(|it| it == b"\"050xxxxx").unwrap() & !4095;
        file[at..at + 100].fill(0xff);
        fs::write(&path, file).unwrap();
        let mut store = Store::of(data.path());
        assert_eq!(texts(store.load().unwrap()), ["tabs \"a\" 1"]);
        assert_eq!((row(&store, 50), row(&store, 0)), (Err(ErrorCode::NoAccess), Ok(rows[0].row.clone())));
    }

    /// Ten years of 40 entries a day in one timeline and in thirty, each with all its blocks: what a start takes, one that is read as it is
    /// when nothing is summed up (each line is a block that isn't there and two entries), an entry more, and 500 that are looked at.
    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "measures: says something only for an optimized build on a quiet machine"]
    fn ten_years_of_thirty_timelines() {
        const LONG: u64 = 146_000;
        let entry = |of: usize, n: u64| format!("\"tl_{of:012}.{n:010}\"");
        let block = |of: usize, n: u64, wide: u64| format!("\"tl_{of:012}.{n:010}.{wide}\"");
        let text = "Moved the timeline's rows into the core's store, since a worker can't read it. ".repeat(2);
        let said =
            serde_json::json!({ "at": 1_800_000_000_000_u64, "by": { "source": "agent", "agent": "agt_1234", "harness": "claude" }, "chat": "0b9a4b5e-3c1f-4b7a-9d53-1f1f7e0a2b3c", "text": text })
                .to_string();
        let summed = &serde_json::json!({ "rev": 1, "text": text }).to_string();
        let blocks = |table: &'static str, key: String, row: &String| Change { table, key, row: Some(row.clone()) };
        for timelines in [0, 1, 30] {
            let (data, path) = data();
            let mut store = Store::of(data.path());
            store.load().unwrap();
            let near: Vec<_> = (0..1_000).map(|n| change(&n.to_string(), Some(&said))).collect();
            store.commit(&near, Lasts::Crash).unwrap();
            for of in 0..timelines {
                for from in (0..LONG).step_by(8192) {
                    let to = LONG.min(from + 8192);
                    let its = (from..to).flat_map(|n| {
                        let full = (1..18).map(|power| 1 << power).take_while(move |wide| (n + 1) % wide == 0);
                        let full = full.map(move |wide| blocks("far/blocks", block(of, n + 1 - wide, wide), summed));
                        [blocks("far/entries", entry(of, n), &said)].into_iter().chain(full.collect::<Vec<_>>())
                    });
                    store.commit(&its.collect::<Vec<_>>(), Lasts::Crash).unwrap();
                }
            }
            store.commit(&[], Lasts::PowerCut).unwrap();
            drop(store);
            let forgets = || {
                let file = fs::File::open(&path).unwrap();
                file.sync_all().unwrap();
                rustix::fs::fadvise(&file, 0, None, rustix::fs::Advice::DontNeed).unwrap();
            };
            let took = |does: &mut dyn FnMut()| {
                let begun = Instant::now();
                does();
                begun.elapsed()
            };
            println!("{timelines} timelines, {} MB", path.metadata().unwrap().len() >> 20);
            for how in ["cold", "warm"] {
                if how == "cold" {
                    forgets();
                }
                let mut store = Store::of(data.path());
                println!("  a start, {how}: {:?}", took(&mut || assert_eq!(store.load().unwrap().rows.len(), 1_000)));
            }
            if timelines == 0 {
                continue;
            }
            // The lines of v1's cover, from the newest.
            let (mut left, mut most, mut keys) = (LONG, 1, vec![]);
            while left > 0 {
                while most <= (LONG - left) / 4 {
                    most *= 2;
                }
                let wide = most.min(1 << left.trailing_zeros());
                left -= wide;
                keys.extend([("far/blocks", block(timelines / 2, left, wide)), ("far/entries", entry(timelines / 2, left)), ("far/entries", entry(timelines / 2, left + wide - 1))]);
            }
            forgets();
            let mut store = Store::of(data.path());
            store.load().unwrap();
            let reads = |store: &Store, keys: &[(&str, String)]| {
                keys.iter().filter(|(table, key)| store.row(table, key).unwrap().is_some_and(|row| serde_json::from_str::<serde_json::Value>(&row).is_ok())).count()
            };
            for how in ["cold", "warm", "warm"] {
                println!("  {} lines, {} reads, {how}: {:?}", keys.len() / 3, keys.len(), took(&mut || _ = reads(&store, &keys)));
            }
            let look: Vec<_> = (LONG / 2..LONG / 2 + 500).map(|n| ("far/entries", entry(0, n))).collect();
            for how in ["cold", "warm"] {
                println!("  500 to look through, {how}: {:?}", took(&mut || assert_eq!(reads(&store, &look), 500)));
            }
            for (lasts, times) in [(Lasts::Crash, 200), (Lasts::PowerCut, 50)] {
                let mut n = LONG;
                let took = took(&mut || {
                    for _ in 0..times {
                        n += 1;
                        store.commit(&[blocks("far/entries", entry(0, n), &said), change("\"tl\"", Some(&said))], lasts).unwrap();
                    }
                });
                println!("  one entry more, {lasts:?}: {:?}", took / times);
            }
        }
    }
}
