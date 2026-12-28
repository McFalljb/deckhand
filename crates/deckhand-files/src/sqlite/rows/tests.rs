//! What the store promises, against a map in memory: whoever was told that a commit is done finds it, and whoever was told that
//! it isn't never does.

use super::super::drive::{self, Trouble};
use super::*;
use proptest::prelude::*;
use std::{collections::BTreeMap, fs};

fn open(path: &Path, start: &str) -> Result<Rows, OpenError> {
    let (rows, all) = Rows::open(path, start)?;
    assert!(all.iter().map(|[table, key, row]| ((table.clone(), key.clone()), row.clone())).eq(map(&rows).into_iter().filter(|((table, _), _)| !table.starts_with(FAR))));
    Ok(rows)
}

type Map = BTreeMap<(String, String), String>;

/// All that there is, also what is far.
fn map(rows: &Rows) -> Map {
    let mut all = rows.connection.prepare(r#"SELECT "table", key, row FROM rows"#).unwrap();
    all.query_map([], |row| Ok(((row.get(0)?, row.get(1)?), row.get(2)?))).unwrap().collect::<Result<_, _>>().unwrap()
}

/// One of a few keys, and how long its text is, if it gets one.
type Changes = Vec<(u8, Option<u16>)>;

#[derive(Clone, Debug)]
enum Then {
    Commit(Changes, bool),
    /// There is trouble from this step of the commit on.
    Troubled(Changes, bool, usize, Trouble),
    /// The program ends, and says so to nobody, or in good order.
    Ends {
        killed: bool,
    },
    /// It is killed while it opens the store.
    KilledAtTheStart(usize),
    PowerCut(u64),
}

const TROUBLES: [Trouble; 4] = [Trouble::Killed, Trouble::Full, Trouble::NoSync, Trouble::LostOnce];

/// Every trouble at every step of a commit that waits and of one that doesn't, and then the power goes. And what chance has found.
fn on_purpose() -> Vec<Vec<Then>> {
    let one = |trouble, waits, at| {
        let changes = |key| vec![(key, Some(3000))];
        vec![Then::Commit(changes(0), false), Then::Troubled(changes(1), waits, at, trouble), Then::PowerCut(at as u64)]
    };
    let mut all: Vec<_> = TROUBLES.iter().flat_map(|trouble| [false, true].into_iter().flat_map(move |waits| (0..16).map(move |at| one(*trouble, waits, at)))).collect();
    // (a log that was removed, and the drive loses some of the next one)
    all.extend((0..32).map(|seed| {
        vec![
            Then::Commit(vec![], false),
            Then::Commit(vec![], true),
            Then::Ends { killed: false },
            Then::Troubled(vec![], false, 0, Trouble::NoSync),
            Then::Troubled(vec![(0, Some(6630))], true, 0, Trouble::LostOnce),
            Then::PowerCut(seed),
        ]
    }));
    all
}
fn histories() -> impl Strategy<Value = Vec<Then>> {
    let changes = || prop::collection::vec((0..12_u8, prop::option::weighted(0.8, 0..9000_u16)), 0..6);
    let trouble = prop::sample::select(TROUBLES.to_vec());
    let then = prop_oneof![
        6 => (changes(), any::<bool>()).prop_map(|(changes, waits)| Then::Commit(changes, waits)),
        4 => (changes(), any::<bool>(), 0..16_usize, trouble).prop_map(|(changes, waits, at, trouble)| Then::Troubled(changes, waits, at, trouble)),
        1 => any::<bool>().prop_map(|killed| Then::Ends { killed }),
        1 => (0..6_usize).prop_map(Then::KilledAtTheStart),
        2 => any::<u64>().prop_map(Then::PowerCut),
    ];
    prop::collection::vec(then, 1..30)
}

/// A store, and what it said of itself.
struct Told {
    path: PathBuf,
    rows: Option<Rows>,
    start: u64,
    /// The rows after each commit that may be there: of those before the first nobody has to say anything.
    after: BTreeMap<u64, Map>,
    /// What was met, so that a test can see that it was.
    met: BTreeMap<&'static str, usize>,
}

fn lasts(waits: bool) -> Lasts {
    if waits { Lasts::PowerCut } else { Lasts::Crash }
}

impl Told {
    fn new(folder: &Path) -> Self {
        let path = folder.join("core.db");
        let rows = open(&path, "0").unwrap();
        assert!(!rows.may_lack() && map(&rows).is_empty());
        drive::settle(folder);
        Self { path, start: 0, after: [(rows.revision(), Map::new())].into(), rows: Some(rows), met: BTreeMap::new() }
    }
    /// The next commit that waits moves it into the file.
    fn with_a_long_log(folder: &Path) -> Self {
        let mut told = Self::new(folder);
        told.commits(&vec![(4, Some(1))], true);
        // (each time another text: what is the same isn't written again)
        (0..70).for_each(|less| told.commits(&(0..4).map(|key| (key, Some(9000 - less))).collect(), false));
        assert!(told.rows.as_ref().unwrap().log_length() > LOG_MOST);
        told
    }
    fn met(&mut self, what: &'static str) {
        *self.met.entry(what).or_default() += 1;
    }
    fn now(&self) -> &Map {
        self.after.last_key_value().unwrap().1
    }
    fn open(&self) -> Rows {
        open(&self.path, &self.start.to_string()).unwrap()
    }
    fn with(&self, changes: &Changes) -> Map {
        let mut map = self.now().clone();
        for (key, row) in changes {
            match row {
                Some(length) => drop(map.insert(key_of(*key), text(*key, *length))),
                None => drop(map.remove(&key_of(*key))),
            }
        }
        map
    }

    fn does(&mut self, then: &Then) {
        match then {
            Then::Commit(changes, waits) => self.commits(changes, *waits),
            Then::Troubled(changes, waits, at, trouble) => self.is_troubled(changes, *waits, *at, *trouble),
            Then::Ends { killed: true } => self.is_killed(usize::MAX, |_| ()),
            Then::Ends { killed: false } => {
                self.rows = None;
                self.rows = Some(self.open());
            }
            Then::KilledAtTheStart(at) => {
                self.rows = None;
                let _ = drive::with(*at, Trouble::Killed, || drop(open(&self.path, &self.start.to_string())));
                self.rows = Some(self.open());
            }
            Then::PowerCut(seed) => self.loses_power(*seed),
        }
        self.check();
    }
    fn commits(&mut self, changes: &Changes, waits: bool) {
        let map = self.with(changes);
        let before = self.rows.as_ref().unwrap().revision();
        let revision = commit(self.rows.as_mut().unwrap(), changes, waits).unwrap();
        assert_eq!(revision, before + 1);
        if waits {
            self.after.clear();
        }
        self.after.insert(revision, map);
    }
    fn is_troubled(&mut self, changes: &Changes, waits: bool, at: usize, trouble: Trouble) {
        let (before, after) = (self.now().clone(), self.with(changes));
        if trouble == Trouble::Killed {
            let mut done = false;
            self.is_killed(at, |rows| done = commit(rows, changes, waits).is_ok());
            let (revision, there) = (self.rows.as_ref().unwrap().revision(), map(self.rows.as_ref().unwrap()));
            // (nobody was told, so it may be either)
            assert!(there == after || !done && there == before, "it is there if somebody was told so, and there is no half of it");
            self.met(if done {
                "done, then killed"
            } else if there == after {
                "killed, and there"
            } else {
                "killed, and not there"
            });
            if done && waits {
                self.after.clear();
            }
            self.after.insert(revision, there);
            return;
        }
        let rows = self.rows.as_mut().unwrap();
        let (is_met, done) = drive::with(at, trouble, || commit(rows, changes, waits));
        assert!(is_met || done.is_ok());
        let (revision, there) = (rows.revision(), map(rows));
        assert!(there == if done.is_ok() { after } else { before }, "{done:?}");
        if done.is_ok() && waits {
            self.after.clear();
        }
        self.met(if done.is_ok() { "done all the same" } else { "refused" });
        self.after.insert(revision, there);
    }
    /// Another program opens what this one has left, which was killed at this step.
    fn is_killed(&mut self, at: usize, does: impl FnOnce(&mut Rows)) {
        let mut rows = self.rows.take().unwrap();
        let _ = drive::with(at, Trouble::Killed, || does(&mut rows));
        let _ = drive::with(0, Trouble::Killed, || drop(rows)); // (a program that was killed closes nothing in good order)
        let rows = self.open();
        assert!(!rows.may_lack(), "a crash takes nothing");
        self.rows = Some(rows);
    }
    fn loses_power(&mut self, mut seed: u64) {
        let rows = self.rows.take().unwrap();
        let _ = drive::with(0, Trouble::Killed, || drop(rows));
        drive::cut(|| {
            // (SplitMix64)
            seed = seed.wrapping_add(0x9e37_79b9_7f4a_7c15);
            let mixed = (seed ^ (seed >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            let mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
            mixed ^ (mixed >> 31)
        });
        self.start += 1;
        let mut rows = self.open();
        assert!(rows.may_lack(), "nobody can tell that it doesn't");
        let (revision, there) = (rows.revision(), map(&rows));
        let before = self.after.remove(&revision).unwrap_or_else(|| panic!("{revision} isn't one of {:?}: a commit that had to last is gone", self.after.keys()));
        assert!(there == before, "the rows of another revision than {revision}");
        self.met(if self.after.range(revision..).next().is_some() { "a power cut that took something" } else { "a power cut that took nothing" });
        self.after = [(revision, there)].into();
        // (until something is stored again it may lack something, also for the next one)
        rows.commit([], Lasts::Crash).unwrap();
        self.after.insert(revision + 1, before);
        self.rows = Some(rows);
        self.is_killed(0, |_| ());
    }
    fn check(&self) {
        let rows = self.rows.as_ref().unwrap();
        let (revision, now) = self.after.last_key_value().unwrap();
        assert!((rows.revision(), &map(rows)) == (*revision, now), "it holds what it said");
        assert!(rows.since <= rows.revision);
    }
}

fn key_of(key: u8) -> (String, String) {
    (["tabs", "requests", "far/entries"][usize::from(key % 3)].into(), format!("\"{key}\""))
}
fn text(key: u8, length: u16) -> String {
    format!("{key}:{length}:{}", "é".repeat(usize::from(length)))
}
fn commit(rows: &mut Rows, changes: &Changes, waits: bool) -> rusqlite::Result<u64> {
    let all: Vec<_> = changes.iter().map(|(key, row)| (key_of(*key), row.map(|length| text(*key, length)))).collect();
    rows.commit(all.iter().map(|((table, key), row)| (&**table, &**key, row.as_deref())), lasts(waits))
}

#[test]
fn what_was_said_to_last_does_through_40_histories() {
    what_was_said_to_last_does(40);
}
#[test]
#[ignore = "the same for long: a thousand of them"]
fn what_was_said_to_last_does_through_1000_histories() {
    what_was_said_to_last_does(1000);
}
fn what_was_said_to_last_does(cases: u32) {
    drive::begin();
    let goes_through = |history: &[Then]| {
        let folder = tempfile::tempdir().unwrap();
        let mut told = Told::new(&folder.path().canonicalize().unwrap());
        history.iter().for_each(|then| told.does(then));
        told.met
    };
    // (chance has another seed each time, and can miss what is rare: so what has to be met is met here)
    let mut met = BTreeMap::<_, usize>::new();
    on_purpose().iter().flat_map(|history| goes_through(history)).for_each(|(what, times)| *met.entry(what).or_default() += times);
    for what in ["done, then killed", "killed, and there", "killed, and not there", "done all the same", "refused", "a power cut that took something", "a power cut that took nothing"] {
        assert!(met.contains_key(what), "{what} was never tried: {met:?}");
    }
    let mut runner = proptest::test_runner::TestRunner::new(ProptestConfig { cases, failure_persistence: None, ..ProptestConfig::default() });
    let ran = runner.run(&histories(), |history| {
        goes_through(&history);
        Ok(())
    });
    ran.unwrap_or_else(|why| panic!("{why}"));
}

/// The one that SQLite's own ways don't have: nothing is changed, and all that was committed before has to be on the drive.
#[test]
fn a_commit_without_a_change_keeps_those_before_it() {
    drive::begin();
    for seed in 0..100 {
        let folder = tempfile::tempdir().unwrap();
        let mut told = Told::new(&folder.path().canonicalize().unwrap());
        for key in 0..5 {
            told.commits(&vec![(key, Some(3000))], false);
        }
        told.is_killed(0, |_| ()); // (also those of the program before it)
        let all = told.now().clone();
        told.commits(&vec![], true);
        told.loses_power(seed);
        assert!(told.now() == &all, "{seed}");
    }
}

/// A long log goes into the file, and whoever is killed on the way, and loses power then, has all that had to last.
#[test]
fn nothing_is_lost_while_the_log_goes_into_the_file() {
    nothing_is_lost(5);
}
#[test]
#[ignore = "the same for long: at each step"]
fn nothing_is_lost_while_the_log_goes_into_the_file_at_each_step() {
    nothing_is_lost(1);
}
fn nothing_is_lost(one_in: usize) {
    drive::begin();
    let mut met = 0;
    for at in (0..).step_by(one_in) {
        let folder = tempfile::tempdir().unwrap();
        let mut told = Told::with_a_long_log(&folder.path().canonicalize().unwrap());
        told.is_troubled(&vec![(5, Some(1))], true, at, Trouble::Killed);
        let done = told.met.contains_key("done, then killed");
        told.loses_power(at as u64);
        assert!(told.now().contains_key(&key_of(4)) && (!done || told.now().contains_key(&key_of(5))), "killed at {at}");
        met += usize::from(told.met.contains_key("a power cut that took something"));
        if done {
            assert!(at > 20 && met > 0 && length(&told.path).unwrap() > Some(70 << 10), "{at} steps, and {met} times something was lost");
            return;
        }
    }
}

/// A drive that couldn't take something says so once, and then that all is well. Nobody who waits may believe that.
#[test]
fn what_the_drive_has_lost_is_given_to_it_again() {
    what_the_drive_has_lost(5);
}
#[test]
#[ignore = "the same for long: each pair of steps, and five power cuts each"]
fn what_the_drive_has_lost_is_given_to_it_again_at_length() {
    what_the_drive_has_lost(1);
}
fn what_the_drive_has_lost(one_in: usize) {
    drive::begin();
    let (mut lost, mut goes_on) = (0, 0);
    // the first one is refused, or not, and its program ends. The next one's commit waits, too, and may be killed on the way
    for (at, killed) in (0..10).flat_map(|at| (0..16).map(move |killed| (at, killed))) {
        // (each pair by day, and each time another cut)
        for seed in ((at + killed) as u64 % one_in as u64..5).step_by(one_in) {
            let folder = tempfile::tempdir().unwrap();
            let mut told = Told::new(&folder.path().canonicalize().unwrap());
            told.commits(&vec![(4, Some(1))], true);
            told.commits(&vec![(6, Some(9000)), (7, Some(5000))], false);
            told.is_troubled(&vec![(5, Some(1))], true, at, Trouble::LostOnce);
            lost += usize::from(told.met.contains_key("refused"));
            told.is_killed(0, |_| ());
            told.is_troubled(&vec![(8, Some(1))], true, killed, Trouble::Killed);
            goes_on += usize::from(told.met.contains_key("done, then killed"));
            told.loses_power(seed);
        }
    }
    assert!(lost > 50 / one_in && goes_on > 50 / one_in, "{lost} times something was lost, and {goes_on} commits were done after that");
}

/// The same while a long log goes into the file, and in the same program.
#[test]
fn a_commit_that_waits_is_refused_with_the_log_before_it() {
    a_commit_that_waits_is_refused(7);
}
#[test]
#[ignore = "the same for long: at each step"]
fn a_commit_that_waits_is_refused_with_the_log_before_it_at_each_step() {
    a_commit_that_waits_is_refused(1);
}
fn a_commit_that_waits_is_refused(one_in: usize) {
    drive::begin();
    let mut refused = 0;
    for (at, goes_on) in (0..80).step_by(one_in).flat_map(|at| [(at, false), (at, true)]) {
        let folder = tempfile::tempdir().unwrap();
        let mut told = Told::with_a_long_log(&folder.path().canonicalize().unwrap());
        told.is_troubled(&vec![(5, Some(1))], true, at, Trouble::LostOnce);
        refused += usize::from(told.met.contains_key("refused"));
        if goes_on {
            told.commits(&vec![(6, Some(1))], true);
        }
        told.loses_power(at as u64);
    }
    assert!(refused >= 2, "{refused}");
}

/// What it can't write it doesn't keep in part, and it goes on when there is room.
#[test]
fn a_full_disk_costs_no_row_and_keeps_nobody_from_opening_it() {
    drive::begin();
    let folder = tempfile::tempdir().unwrap();
    let mut told = Told::new(&folder.path().canonicalize().unwrap());
    told.commits(&vec![(0, Some(10))], false);
    let all = told.now().clone();
    let (met, rows) = drive::with(0, Trouble::Full, || {
        told.rows = None;
        let mut rows = told.open();
        assert!(map(&rows) == all);
        let why = rows.commit([("tabs", "1", Some("x"))], Lasts::Crash).unwrap_err();
        assert_eq!(why.sqlite_error_code(), Some(rusqlite::ErrorCode::DiskFull), "{why}");
        rows
    });
    told.rows = Some(rows);
    assert!(met && map(told.rows.as_ref().unwrap()) == all);
    told.commits(&vec![(1, Some(10))], true);
    // a new one can't be made then, and what there is of it is in nobody's way
    let new = folder.path().join("new.db");
    let mut refused = 0;
    for at in 0..60 {
        match drive::with(at, Trouble::Full, || open(&new, "0").map(drop)) {
            (met, Ok(())) => {
                fs::remove_file(&new).unwrap();
                if !met {
                    assert!(refused > 5, "{refused}");
                    return;
                }
            }
            (_, Err(why)) => {
                assert!(matches!(&why, OpenError::Sql(why) if why.sqlite_error_code() == Some(rusqlite::ErrorCode::DiskFull)) && !new.exists(), "at {at}: {why}");
                refused += 1;
            }
        }
    }
    panic!("it is never made");
}

/// Whoever is killed while a new store is made has none, or the whole one.
#[test]
fn a_new_store_is_whole_or_there_is_none() {
    drive::begin();
    for at in 0..60 {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("core.db");
        let (met, _) = drive::with(at, Trouble::Killed, || drop(open(&path, "0")));
        if let Ok(about) = path.metadata() {
            assert!(about.len() > 0 && !folder.path().join("core.db.new").exists(), "it has its name, and it isn't whole");
        }
        let mut rows = open(&path, "0").unwrap();
        assert!(rows.commit([("tabs", "1", Some("x"))], Lasts::PowerCut).unwrap() == 1 && !rows.may_lack());
        drop(rows);
        let left = fs::read_dir(folder.path()).unwrap().map(|entry| entry.unwrap().file_name()).filter(|name| name != "core.db");
        assert_eq!(left.count(), 0, "nothing is left beside it");
        if !met {
            assert!(at > 10);
            return;
        }
    }
    panic!("it is never made");
}

// ---- a store that was put back

/// Has the store say one row in `path`, in one more commit that waits, and in one that doesn't.
fn says(path: &Path, start: &str, row: &str) {
    let mut rows = open(path, start).unwrap();
    rows.commit([("tabs", "1", Some(row))], Lasts::PowerCut).unwrap();
}
fn said(rows: &Rows) -> Option<String> {
    rows.row("tabs", "1").unwrap()
}

#[test]
fn a_store_that_was_put_back_is_known() {
    drive::begin();
    let folder = tempfile::tempdir().unwrap();
    let (path, copy) = (folder.path().join("core.db"), folder.path().join("copy.db"));
    says(&path, "1", "old");
    assert!(!open(&path, "1").unwrap().may_lack(), "it ended, and began again");
    assert!(open(&path, "2").unwrap().may_lack() && open(&path, "2").unwrap().may_lack(), "until something is stored after the restart");
    fs::copy(&path, &copy).unwrap();
    says(&path, "1", "new");
    // in its place, with another number or, on a disk that gives numbers again, made at another time
    fs::remove_file(&path).unwrap();
    fs::copy(&copy, &path).unwrap();
    let mut rows = open(&path, "1").unwrap();
    assert_eq!((rows.may_lack(), said(&rows).as_deref()), (true, Some("old")));
    rows.commit([], Lasts::Crash).unwrap();
    drop(rows);
    assert!(!open(&path, "1").unwrap().may_lack(), "it was told once");
    // away and back is no other one
    fs::rename(&path, &copy).unwrap();
    fs::rename(&copy, &path).unwrap();
    assert!(!open(&path, "1").unwrap().may_lack());
}

/// A program was killed, so its log is there. Somebody puts another file in the store's place, or writes over it.
#[test]
fn a_file_beside_the_log_of_another_one_is_refused() {
    drive::begin();
    let folder = tempfile::tempdir().unwrap();
    let at = |name: &str| folder.path().join(name);
    let path = at("core.db");
    let killed_after = |row: &str| {
        let mut rows = open(&path, "1").unwrap();
        rows.commit([("tabs", "1", Some(row))], Lasts::PowerCut).unwrap();
        let _ = drive::with(0, Trouble::Killed, || drop(rows));
    };
    let copy = |from: &str, to: &str| {
        fs::copy(at(from), at(to)).unwrap();
    };
    says(&path, "1", "first");
    copy("core.db", "old.db");
    says(&path, "1", "second");
    killed_after("third");
    copy("core.db", "second.db");
    copy("core.db-wal", "third.db-wal");
    // its own log
    assert_eq!(said(&open(&path, "1").unwrap()).as_deref(), Some("third"));
    for (file, log) in [("old.db", "third.db-wal"), ("core.db", "third.db-wal")] {
        if file == "core.db" {
            copy("second.db", "core.db");
            copy("third.db-wal", "core.db-wal");
            says(&path, "1", "fourth"); // (now the log is the older one)
            killed_after("fifth");
            drop(open(&path, "1").unwrap());
        } else {
            copy(file, "core.db");
        }
        copy(log, "core.db-wal");
        let before = [fs::read(&path).unwrap(), fs::read(at("core.db-wal")).unwrap()];
        assert!(matches!(open(&path, "1"), Err(OpenError::NotItsLog)), "{file} with {log}");
        assert!([fs::read(&path).unwrap(), fs::read(at("core.db-wal")).unwrap()] == before, "and stays as it is");
    }
    // both of them are a whole store, and an older one
    copy("second.db", "core.db");
    assert_eq!(said(&open(&path, "1").unwrap()).as_deref(), Some("third"));
    // SQLite's own copy says the same of itself, and has its rows on other pages: with the log it would be some of each
    Connection::open(&path).unwrap().execute("VACUUM INTO ?1", [at("vacuumed.db").to_str()]).unwrap();
    copy("vacuumed.db", "core.db");
    copy("third.db-wal", "core.db-wal");
    let before = [fs::read(&path).unwrap(), fs::read(at("core.db-wal")).unwrap()];
    let why = open(&path, "1").unwrap_err();
    assert!(matches!(why, OpenError::NotItsLog), "{why}");
    assert!([fs::read(&path).unwrap(), fs::read(at("core.db-wal")).unwrap()] == before);
    fs::remove_file(at("core.db-wal")).unwrap();
    assert_eq!(said(&open(&path, "1").unwrap()).as_deref(), Some("third"));
}

/// Nothing of it is written over, and nobody begins with an empty one in its place.
#[test]
fn what_cant_be_read_is_an_error_and_stays() {
    drive::begin();
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("core.db");
    says(&path, "1", "x");
    let good = fs::read(&path).unwrap();
    let mut rows = open(&path, "1").unwrap();
    rows.commit([("tabs", "2", Some("y"))], Lasts::Crash).unwrap();
    let _ = drive::with(0, Trouble::Killed, || drop(rows));
    let log = fs::read(beside(&path, "-wal")).unwrap();
    let refused = |file: Option<&[u8]>, log: Option<&[u8]>| {
        for (path, bytes) in [(path.clone(), file), (beside(&path, "-wal"), log)] {
            let _ = fs::remove_file(&path);
            if let Some(bytes) = bytes {
                fs::write(&path, bytes).unwrap();
            }
        }
        let why = open(&path, "1").unwrap_err();
        assert!((fs::read(&path).ok().as_deref(), fs::read(beside(&path, "-wal")).ok().as_deref()) == (file, log), "it was changed: {why}");
        why.to_string()
    };
    let (damaged, another, newer) = ("the database is damaged", "this is another database", "a newer version of Deckhand has written this database");
    assert_eq!(refused(Some(b""), None), damaged, "cut to nothing");
    assert_eq!(refused(Some(b""), Some(&log)), damaged);
    assert_eq!(refused(None, Some(&log)), damaged, "its log is still there");
    assert_eq!(refused(Some(&b"no database, ".repeat(1000)), None), damaged);
    let mut broken = good.clone();
    // (the rows are in the second page)
    broken[4096..8192].fill(0x5a);
    assert_eq!(refused(Some(&broken), None), damaged);
    let with = |sql: &str| {
        let other = folder.path().join("other.db");
        fs::write(&other, &good).unwrap();
        Connection::open(&other).unwrap().execute_batch(sql).unwrap();
        fs::read(&other).unwrap()
    };
    assert_eq!(refused(Some(&with("PRAGMA application_id = 7")), None), another);
    assert_eq!(refused(Some(&with("PRAGMA user_version = 2")), None), newer);
    assert_eq!(refused(Some(&with("DELETE FROM store")), None), damaged, "it says nothing of itself");
    assert_eq!(refused(Some(&with("PRAGMA journal_mode = delete; DELETE FROM store")), None), damaged, "nor does one that has no log");
    fs::remove_file(&path).unwrap();
    fs::create_dir(&path).unwrap();
    assert!(open(&path, "1").is_err());
}

/// What is refused is left alone, whatever is wrong with it and wherever that shows: its log isn't moved into it. And what isn't
/// refused is right.
#[test]
fn a_damaged_store_is_refused_or_right_and_stays_as_it_is() {
    drive::begin();
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("core.db");
    let log = beside(&path, "-wal");
    let mut rows = open(&path, "1").unwrap();
    let all: Vec<_> = (0..12).map(|key| (key, Some(3000 + 400 * key as u16))).collect();
    commit(&mut rows, &all, true).unwrap();
    drop(rows);
    let mut rows = open(&path, "1").unwrap();
    commit(&mut rows, &vec![(3, Some(5))], false).unwrap();
    let whole = map(&rows);
    let good = {
        let _ = drive::with(0, Trouble::Killed, || drop(rows));
        [fs::read(&path).unwrap(), fs::read(&log).unwrap()]
    };
    let without = open(&path, "1").unwrap();
    without.connection.execute_batch("DELETE FROM store").unwrap();
    let _ = drive::with(0, Trouble::Killed, || drop(without));
    let without = [fs::read(&path).unwrap(), fs::read(&log).unwrap()];
    // SQLite's own copy, which has no log until somebody asks for one
    let (other, copy) = (folder.path().join("other.db"), folder.path().join("copy.db"));
    fs::write(&other, &good[0]).unwrap();
    fs::write(beside(&other, "-wal"), &good[1]).unwrap();
    Connection::open(&other).unwrap().execute("VACUUM INTO ?1", [copy.to_str()]).unwrap();
    fs::remove_file(&other).unwrap();
    let copied = [fs::read(&copy).unwrap(), vec![]];
    Connection::open(&copy).unwrap().execute("DELETE FROM store", []).unwrap();
    let copied_without = [fs::read(&copy).unwrap(), vec![]];
    let cut = |to: usize| [good[0][..to].to_vec(), good[1].clone()];
    let broken = |of: &[Vec<u8>; 2], page: usize| {
        let [mut file, log] = of.clone();
        file[page * 4096..(page + 1) * 4096].fill(0xff); // (which is in no text)
        [file, log]
    };
    let pages = good[0].len() / 4096;
    let mut all: Vec<_> = (0..pages).map(|page| (format!("page {page} is broken"), broken(&good, page))).collect();
    all.extend((0..copied[0].len() / 4096).map(|page| (format!("page {page} of a copy is broken"), broken(&copied, page))));
    all.extend([100, 4096, good[0].len() / 8192 * 4096].map(|to| (format!("cut to {to} bytes"), cut(to))));
    all.push(("it says nothing of itself".into(), without));
    all.push(("nor does the copy".into(), copied_without));
    all.push(("a copy".into(), copied));
    // (somebody's empty database)
    Connection::open(&other).unwrap().execute_batch("PRAGMA journal_mode = wal; CREATE TABLE a (n); DROP TABLE a").unwrap();
    all.push(("it has no tables".into(), [fs::read(&other).unwrap(), vec![]]));
    let (mut refused, mut far_refused) = (0, 0);
    for (what, bytes) in &all {
        fs::write(&path, &bytes[0]).unwrap();
        fs::write(&log, &bytes[1]).unwrap();
        match Rows::open(&path, "1") {
            Ok((rows, near)) => {
                assert!(near.len() == whole.keys().filter(|(table, _)| !table.starts_with(FAR)).count(), "{what}, and nobody says so");
                assert!(near.into_iter().all(|[table, key, row]| whole.get(&(table, key)) == Some(&row)), "{what}, and nobody says so");
                // (one that is far is right, or whoever asks hears that it can't be read: never that it isn't there)
                for ((table, key), row) in whole.iter().filter(|((table, _), _)| table.starts_with(FAR)) {
                    match rows.row(table, key) {
                        Ok(found) => assert!(found.as_ref() == Some(row), "{what}, and nobody says so of {key}"),
                        Err(_) => far_refused += 1,
                    }
                }
            }
            Err(why) => {
                assert!(matches!(why, OpenError::Damaged), "{what}: {why}");
                assert!([fs::read(&path).unwrap(), fs::read(&log).unwrap()] == *bytes, "{what}: it was changed");
                refused += 1;
            }
        }
    }
    assert!(refused > 4 && refused < all.len() && far_refused > 0, "{refused} of {}, and {far_refused} far ones", all.len());
    [&path, &log].into_iter().zip(&good).for_each(|(path, good)| fs::write(path, good).unwrap());
    assert!(map(&open(&path, "1").unwrap()) == whole, "and it is all there when the damage is gone");
}

/// Wherever it leads, somebody made it. An empty store in its place would look as if everything were gone.
#[test]
fn a_link_is_no_store() {
    drive::begin();
    let folder = tempfile::tempdir().unwrap();
    let (path, real) = (folder.path().join("core.db"), folder.path().join("real.db"));
    says(&real, "1", "x");
    let good = fs::read(&real).unwrap();
    for (at, to) in [(path.clone(), real.clone()), (path.clone(), "/nowhere/core.db".into()), (beside(&path, "-wal"), "/nowhere/core.db-wal".into())] {
        std::os::unix::fs::symlink(&to, &at).unwrap();
        let why = open(&path, "1").unwrap_err();
        assert_eq!((why.to_string().as_str(), fs::read_link(&at).unwrap()), ("there is a link in its place, which Deckhand never follows", to));
        assert!(fs::read(&real).unwrap() == good && fs::read_dir(folder.path()).unwrap().count() == 2, "nothing was made or changed");
        fs::remove_file(&at).unwrap();
    }
    // and whatever comes there while a new one is made, stays
    let path = without_links(&path).unwrap();
    fs::write(&path, "somebody else's").unwrap();
    assert!(make(&path, "1").is_err() && fs::read(&path).unwrap() == b"somebody else's");
}

/// Two stores whose programs were killed, and their numbers would fit.
#[test]
fn another_stores_log_is_refused() {
    drive::begin();
    let folder = tempfile::tempdir().unwrap();
    let [one, two] = ["one.db", "two.db"].map(|name| folder.path().join(name));
    for path in [&one, &two] {
        let mut rows = open(path, "1").unwrap();
        (0..3).for_each(|_| drop(commit(&mut rows, &vec![(1, Some(3))], true)));
        let _ = drive::with(0, Trouble::Killed, || drop(rows));
    }
    let log = beside(&one, "-wal");
    let own = fs::read(&log).unwrap();
    fs::copy(beside(&two, "-wal"), &log).unwrap();
    let before = [fs::read(&one).unwrap(), fs::read(&log).unwrap()];
    assert!(matches!(open(&one, "1"), Err(OpenError::NotItsLog)));
    assert!([fs::read(&one).unwrap(), fs::read(&log).unwrap()] == before);
    fs::write(&log, own).unwrap();
    assert_eq!(open(&one, "1").unwrap().revision(), 3);
}

/// While one has it, nobody else can write in it, or read what is only half there.
#[test]
fn it_is_open_once() {
    drive::begin();
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("core.db");
    let rows = open(&path, "1").unwrap();
    assert!(matches!(Rows::open_within(&path, "1", Duration::from_millis(50)), Err(OpenError::Sql(why)) if why.sqlite_error_code() == Some(rusqlite::ErrorCode::DatabaseBusy)));
    drop(rows);
    assert!(open(&path, "1").is_ok());
    assert!(!beside(&path, "-shm").exists());
}

#[test]
fn in_memory_draft_seals_verifies_and_preserves_copied_store_detection() {
    use std::io::Write;

    let folder = tempfile::tempdir().unwrap();
    let dir = folder.path().canonicalize().unwrap();
    let (mut draft, initial) = Rows::in_memory("boot-1", 1 << 20).unwrap();
    assert!(initial.is_empty());
    let rev1 = draft.commit([("projects", "\"p1\"", Some("{\"name\":\"Alpha\"}")), ("far/entries", "\"e1\"", Some("\"body\""))], Lasts::PowerCut).unwrap();
    assert_eq!(rev1, 1);

    // Bind store.file to an exclusively created temp file's metadata and serialize.
    let temp_path = dir.join(".core.db.tmp-1");
    let mut temp = File::options().read(true).write(true).create_new(true).mode(0o600).open(&temp_path).unwrap();
    let temp_meta = temp.metadata().unwrap();
    let (image, expected_file) = draft.seal_into(&temp_meta, 512 << 10).unwrap();
    assert!(image.is_sqlite_owned(), "in-memory seal_into must retain SQLite-owned buffer without an extra Vec copy");
    let image_copy = image.to_vec();

    // Reload a disposable writable copy without mutating `image`.
    let (mut reloaded, rows) = Rows::from_bytes(&image, "boot-1", &expected_file, 512 << 10).unwrap();
    assert!(!reloaded.may_lack());
    assert_eq!(rows, vec![["projects".to_owned(), "\"p1\"".to_owned(), "{\"name\":\"Alpha\"}".to_owned()]]);
    assert_eq!(reloaded.row("far/entries", "\"e1\"").unwrap().as_deref(), Some("\"body\""));
    // Writing to the disposable copy leaves the original image byte-for-byte immutable.
    reloaded.commit([("projects", "\"p2\"", Some("{\"name\":\"Beta\"}"))], Lasts::Crash).unwrap();
    assert_eq!(&*image, image_copy.as_slice());
    drop(reloaded);

    // Wrong expected file identity triggers copied-store detection (`may_lack == true`).
    let (wrong_file, _) = Rows::from_bytes(&image, "boot-1", "999999 0", 512 << 10).unwrap();
    assert!(wrong_file.may_lack());

    // Install image via same-directory rename and verify ordinary `Rows::open` accepts it with `may_lack == false`.
    temp.write_all(&image).unwrap();
    temp.sync_all().unwrap();
    drop(temp);
    let final_path = dir.join("core.db");
    fs::rename(&temp_path, &final_path).unwrap();

    let (opened, loaded) = Rows::open(&final_path, "boot-1").unwrap();
    assert!(!opened.may_lack(), "renamed temp inode must match sealed store.file");
    assert_eq!(loaded, vec![["projects".to_owned(), "\"p1\"".to_owned(), "{\"name\":\"Alpha\"}".to_owned()]]);
    assert_eq!(opened.row("far/entries", "\"e1\"").unwrap().as_deref(), Some("\"body\""));
    drop(opened);

    // Copying core.db to another inode MUST still trigger `may_lack == true`.
    let copied_path = dir.join("copied.db");
    fs::copy(&final_path, &copied_path).unwrap();
    let (copied, _) = Rows::open(&copied_path, "boot-1").unwrap();
    assert!(copied.may_lack(), "copied store must still be detected by Rows::open");

    // Hard memory/page bound enforced on oversized commit and pre-serialize budget check.
    let (mut tiny, _) = Rows::in_memory("boot-1", 16 * 1024).unwrap();
    let big = format!("\"{}\"", "x".repeat(64 * 1024));
    assert!(tiny.commit([("projects", "\"big\"", Some(big.as_str()))], Lasts::PowerCut).is_err());

    let (over_budget, _) = Rows::in_memory("boot-1", 64 * 1024).unwrap();
    let err = over_budget.seal_into(&temp_meta, 4096).expect_err("store larger than max_bytes must refuse before serialize");
    assert!(err.to_string().contains("exceeds serialization budget"), "unexpected error: {err}");
}

#[test]
fn open_existing_refuses_missing_or_mismatched_identity_without_creating() {
    let folder = tempfile::tempdir().unwrap();
    let dir = folder.path().canonicalize().unwrap();
    let missing = dir.join("missing.db");

    // Missing store must fail closed with NotFound and NEVER create a database file.
    let err = Rows::open_existing(&missing, "boot-1", None).expect_err("open_existing must refuse missing file");
    assert!(matches!(err, OpenError::Io(ref io_err) if io_err.kind() == io::ErrorKind::NotFound), "unexpected error: {err}");
    assert!(!missing.exists(), "open_existing must never create a missing database");

    // Create a real store, commit a row, and verify open_existing succeeds for matching identity and refuses wrong identity.
    let db = dir.join("core.db");
    {
        let (mut rows, _) = Rows::open(&db, "boot-1").unwrap();
        rows.commit([("projects", "\"p1\"", Some("\"ok\""))], Lasts::PowerCut).unwrap();
    }
    let meta = db.symlink_metadata().unwrap();
    let id = (meta.dev(), meta.ino());

    let wrong = Rows::open_existing(&db, "boot-1", Some((id.0, id.1.wrapping_add(1)))).expect_err("mismatched expected identity must refuse");
    assert!(wrong.to_string().contains("identity changed"), "unexpected error: {wrong}");

    let (mut existing, loaded) = Rows::open_existing(&db, "boot-1", Some(id)).unwrap();
    assert_eq!(loaded, vec![["projects".to_owned(), "\"p1\"".to_owned(), "\"ok\"".to_owned()]]);
    existing.commit([("projects", "\"p2\"", Some("\"ok2\""))], Lasts::PowerCut).unwrap();
}
