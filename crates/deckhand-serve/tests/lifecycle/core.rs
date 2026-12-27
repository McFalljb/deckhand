//! The real core with the real session holder, one life after another: killed, told to end, with a store that was put back, with
//! a holder that hangs, and with nothing to be kept.
//!
//! No real core has a program started yet: the environment of the user's shell isn't known to it. So a test does that itself, as a
//! core would (`Played`): the row first, then its mark, then the start. The real core finds the row in its store and the program
//! with the holder.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File},
    io::{BufRead, BufReader, ErrorKind},
    os::{
        fd::{AsFd, AsRawFd},
        unix::{
            fs::{FileExt, MetadataExt},
            process::{CommandExt, ExitStatusExt},
        },
    },
    path::{Path, PathBuf},
    process::{Child, Command, ExitStatus, Stdio},
    time::{Duration, Instant},
};

use deckhand_core::{
    engine::io::{Lasts, Mark, Marked, Storage},
    model::rows::Change,
};
use deckhand_holder_wire::{
    ChildKey,
    attach::Attached,
    frame::Frame,
    launch::{Confinement, Launch, Role, Size},
    message::{Leave, ToCore, ToHolder},
    record::Process,
};
use deckhand_os::{framed::Framed, lock, places, poll, process, sock};
use deckhand_serve::io::store::Store;
use rustix::process::Pid;
use serde_json::{Value, json};

use crate::{
    rig::{Rig, SOON, processes},
    stand_in,
};

pub const TESTS: &[(&str, fn())] = &[
    ("a_test_that_is_killed_leaves_nothing", a_test_that_is_killed_leaves_nothing),
    // (in this one a copy is put back and a log is cut, and there are programs that ran and that never did)
    ("a_store_that_was_put_back_says_of_nothing_that_it_never_ran", || _ = a_history(&installed(), 1, 10)),
    ("no_core_comes_back_after_a_clean_end_and_one_does_after_each_kill", || clean_ends_and_kills(&installed(), true, 3)),
    ("what_a_terminal_shows_is_kept_at_the_end_of_a_core", what_a_terminal_shows_is_kept_at_the_end_of_a_core),
    ("a_holder_that_hangs_isnt_an_empty_one", || a_holder_that_hangs_isnt_an_empty_one(false)),
    ("a_holder_that_is_gone_is_replaced", a_holder_that_is_gone_is_replaced),
    ("a_core_that_stood_still_finds_its_holder_again", a_core_that_stood_still_finds_its_holder_again),
    ("with_nothing_to_be_kept_no_program_outlives_its_core", with_nothing_to_be_kept_no_program_outlives_its_core),
    ("a_holder_that_hears_of_it_only_with_the_goodbye_keeps_nothing", a_holder_that_hears_of_it_only_with_the_goodbye_keeps_nothing),
    ("a_core_that_is_told_to_end_before_it_began_leaves_as_any_other", a_core_that_is_told_to_end_before_it_began_leaves_as_any_other),
    ("what_the_holder_was_told_last_counts", || drop(what_the_holder_was_told_last_counts())),
    ("what_ran_and_nobody_stored_is_over_for_the_next_core", what_ran_and_nobody_stored_is_over_for_the_next_core),
    // (one in which all happens, and nobody waits long)
    ("in_any_order_the_core_that_was_launched_last_is_the_one", || in_any_order_the_core_that_was_launched_last_is_the_one(270..=270, 1, false)),
    #[cfg(target_os = "linux")]
    ("a_core_that_ends_while_somebody_launches_is_no_core_that_runs", a_core_that_ends_while_somebody_launches_is_no_core_that_runs),
    #[cfg(target_os = "linux")]
    ("nothing_of_a_core_outlives_its_lock", nothing_of_a_core_outlives_its_lock),
    ("a_core_that_isnt_awaited_gives_way", a_core_that_isnt_awaited_gives_way),
    ("programs_may_open_as_many_files_as_before", programs_may_open_as_many_files_as_before),
    #[cfg(target_os = "linux")]
    ("at_rest_nothing_wakes_a_core_but_its_ping", at_rest_nothing_wakes_a_core_but_its_ping),
];
pub const LONG_ONES: &[(&str, fn())] = &[
    ("a_store_that_was_put_back_says_of_nothing_that_it_never_ran_for_long", a_store_that_was_put_back_says_of_nothing_that_it_never_ran),
    ("no_core_comes_back_after_a_clean_end_and_one_does_after_each_kill_for_long", no_core_comes_back_after_a_clean_end_and_one_does_after_each_kill),
    ("a_holder_that_hangs_is_given_up_and_found_again", || a_holder_that_hangs_isnt_an_empty_one(true)),
    ("in_any_order_the_core_that_was_launched_last_is_the_one_for_long", || in_any_order_the_core_that_was_launched_last_is_the_one(1..=HOLDERS, HISTORIES, true)),
    ("whatever_the_holder_does_a_core_serves_in_time", whatever_the_holder_does_a_core_serves_in_time),
    ("whoever_is_awaited_finds_all_and_if_nobody_comes_all_ends", whoever_is_awaited_finds_all_and_if_nobody_comes_all_ends),
];
/// By day one kill at a step of each kind (`steps::one_of_each`), and for long one at each step.
#[cfg(target_os = "linux")]
pub const KILLED_AT_SOME_STEPS: &[(&str, fn())] = &[
    ("killed_at_some_steps_beside_a_holder", || killed_at_any_step(true, false)),
    ("killed_at_some_steps_without_a_holder", || killed_at_any_step(false, false)),
    ("killed_at_some_steps_of_the_first_chance", || crate::trials::killed_at_any_step_on_trial(0, None)),
    ("killed_at_some_steps_of_the_last_chance", || crate::trials::killed_at_any_step_on_trial(1, None)),
    ("killed_at_some_steps_of_giving_way", || crate::gives_way::killed_at_any_step_of_giving_way(None)),
];
#[cfg(target_os = "linux")]
pub const KILLED_AT_EACH_STEP: &[(&str, fn())] = &[
    ("killed_at_any_step_beside_a_holder", || killed_at_any_step(true, true)),
    ("killed_at_any_step_without_a_holder", || killed_at_any_step(false, true)),
    ("killed_at_any_step_of_the_first_chance_1", || crate::trials::killed_at_any_step_on_trial(0, Some(0))),
    ("killed_at_any_step_of_the_first_chance_2", || crate::trials::killed_at_any_step_on_trial(0, Some(2))),
    ("killed_at_any_step_of_the_last_chance_1", || crate::trials::killed_at_any_step_on_trial(1, Some(0))),
    ("killed_at_any_step_of_the_last_chance_2", || crate::trials::killed_at_any_step_on_trial(1, Some(2))),
    ("killed_at_any_step_of_giving_way_1", || crate::gives_way::killed_at_any_step_of_giving_way(Some(0))),
    ("killed_at_any_step_of_giving_way_2", || crate::gives_way::killed_at_any_step_of_giving_way(Some(1))),
];

/// How many holders a test takes that does the same again and again. Fewer on macOS: there each commit that has to survive a power
/// cut flushes the whole drive, for every program, and nothing in these tests is another there.
const HOLDERS: u64 = if cfg!(target_os = "macos") { 2 } else { 10 };

/// So many orders each of them goes through: thirty on Linux. With ten each it takes a minute and a half.
const HISTORIES: u64 = 3;

// ---- the core

/// A core that this test has started. (One that the holder starts is found by [`Rig::core`].)
pub struct Core(Child);
impl Core {
    pub fn new(rig: &Rig) -> Self {
        let mut command = rig.command(&rig.cores().program(places::CURRENT, places::CORE), &["serve", "--run", rig.run.to_str().unwrap()]);
        // (the folder is there as soon as anything was launched here)
        let log = File::options().create(true).append(true).open(places::run_v2(&rig.run).join("core.log")).unwrap();
        Self(command.stdout(log.try_clone().unwrap()).stderr(log).spawn().unwrap())
    }
    /// Until it has seen what the holder has, and has stored what follows from that, and the holder knows what to start again. (A Mac
    /// doesn't say who wrote what is read once its writer is gone, so the holder passes that over.)
    fn settled(rig: &Rig) -> Self {
        let is_told = || rig.log("holder.log").matches("without a word, this is started").count();
        let before = (attachments(rig), is_told());
        let core = Self::new(rig);
        rig.wait_until("the core has the holder's list", || attachments(rig) > before.0 && is_told() > before.1);
        core
    }
    fn pid(&self) -> Pid {
        Pid::from_child(&self.0)
    }
    fn killed(mut self) {
        self.0.kill().unwrap();
        self.0.wait().unwrap();
    }
    pub fn told_to_end(self) -> ExitStatus {
        self.told(libc::SIGTERM)
    }
    fn told(mut self, signal: i32) -> ExitStatus {
        process::signal(self.pid(), signal).unwrap();
        self.waited(SOON)
    }
    pub fn waited(&mut self, most: Duration) -> ExitStatus {
        let begin = Instant::now();
        loop {
            if let Some(status) = self.0.try_wait().unwrap() {
                return status;
            }
            assert!(begin.elapsed() < most, "it doesn't end");
            std::thread::sleep(Duration::from_millis(2));
        }
    }
}
impl Drop for Core {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
/// It says so once its first turn with the holder's list is stored.
fn attachments(rig: &Rig) -> usize {
    rig.log("core.log").matches("attached to the session holder").count()
}
/// With the real core. (Not on several threads at once: whoever forks while another one copies a program has that open for a
/// moment, and it can't be started.)
pub fn installed() -> Rig {
    let rig = Rig::new();
    rig.play(json!({ "core": "serves" }));
    rig.has(&["one"]);
    rig
}
/// Where a core was, and has ended.
fn with_a_holder() -> Rig {
    let rig = installed();
    has_a_holder(&rig);
    rig
}
fn has_a_holder(rig: &Rig) {
    rig.launch().unwrap();
    end(rig);
}
/// Has the core that serves end as the system would.
pub fn end(rig: &Rig) {
    process::signal(rig.core(), libc::SIGTERM).unwrap();
    rig.wait_until("it ends", || rig.running("serve").is_empty());
}
pub fn answers(rig: &Rig) -> bool {
    sock::connect(&places::run_v2(&rig.run).join(places::CORE_SOCKET)).is_ok()
}

// ---- what is stored

/// What the core's store says. A copy is read: whoever opens the store itself has changed it.
struct Seen {
    mark: Mark,
    starts: BTreeMap<u64, Value>,
    all: Vec<(String, String, Value)>,
}
fn files(rig: &Rig) -> [PathBuf; 2] {
    let store = places::store(&rig.data);
    let log = store.with_file_name("core.db-wal");
    [store, log]
}
fn seen(rig: &Rig) -> Seen {
    let copy = tempfile::tempdir_in(rig.root.path()).unwrap();
    fs::create_dir(places::data_v2(copy.path())).unwrap();
    for file in files(rig).iter().filter(|file| file.exists()) {
        fs::copy(file, places::data_v2(copy.path()).join(file.file_name().unwrap())).unwrap();
    }
    let found = Store::of(copy.path()).load().unwrap();
    let rows = |table: &'static str| found.rows.iter().filter(move |row| row.table == table).map(|row| (&row.key, serde_json::from_str::<Value>(&row.row).unwrap()));
    let epoch = rows("store").next().expect("a core has been here").1["epoch"].as_str().unwrap().parse().unwrap();
    let all = found.rows.iter().map(|row| (row.table.to_string(), row.key.clone(), serde_json::from_str(&row.row).unwrap())).collect();
    Seen { mark: Mark { epoch, revision: found.revision }, starts: rows("starts").map(|(key, row)| (key.parse().unwrap(), row)).collect(), all }
}
/// What the store has under this name.
pub fn row(rig: &Rig, table: &str, key: &str) -> Option<Value> {
    let key = json!(key).to_string();
    seen(rig).all.into_iter().find(|(its, of, _)| its == table && *of == key).map(|(.., row)| row)
}

// ---- programs

/// A core for a moment, which the test plays while there is no other one.
pub struct Played<'a> {
    rig: &'a Rig,
    link: Framed,
    its: Attached,
}
/// It says that it was here, and goes on for longer than any test may take (`killed_at_any_step_*` ten minutes, `.config/nextest.toml`),
/// but not for ever: one that ended by itself on a slow machine looked like one that Deckhand had lost.
pub const LONG: &str = r#"echo "$0" >> "$1/ran"; for n in $(seq 660); do sleep 1; done"#;
const SHORT: &str = r#"echo "$0" >> "$1/ran""#;

impl<'a> Played<'a> {
    pub fn new(rig: &'a Rig) -> Self {
        Self::with(rig, None)
    }
    fn with(rig: &'a Rig, secret: Option<&[u8; 32]>) -> Self {
        let (link, its) = stand_in::attach(&rig.run, secret);
        Self { rig, link, its }
    }
    fn says(&mut self, words: &ToHolder<'_>) {
        stand_in::say(&mut self.link, words);
    }
    fn until<T>(&mut self, mut is_it: impl FnMut(ToCore<'_>) -> Option<T>) -> T {
        loop {
            assert!(!poll::wait(&[poll::Want { name: (), fd: self.link.as_fd(), read: true, write: false }], Some(SOON)).unwrap().is_empty(), "the holder says nothing");
            let frames = stand_in::next(&mut self.link).expect("the holder is there");
            if let Some(it) = frames.iter().find_map(|bytes| is_it(ToCore::read(&Frame::parse(bytes, false).unwrap()).unwrap())) {
                return it;
            }
        }
    }
    /// All of these in one commit. Without a row it goes.
    pub fn stores(&mut self, rows: &[(&'static str, Value, Option<Value>)]) {
        let mut store = Store::of(&self.rig.data);
        store.load().unwrap();
        let changes: Vec<_> = rows.iter().map(|(table, key, row)| Change { table, key: key.to_string(), row: row.as_ref().map(Value::to_string) }).collect();
        let revision = store.commit(&changes, Lasts::Crash).unwrap();
        drop(store);
        let mark = Mark { revision, ..seen(self.rig).mark };
        self.says(&ToHolder::Stored { mark: mark.text().as_bytes() });
    }
    /// (With all features, as the whole workspace is tested, the core has the domain of the engine's own tests, `probe`. It wants to
    /// know whose each program is, and `keeps` has it keep one that is over. Else nobody reads that table.)
    fn writes_down(&mut self, child: u64) {
        let epoch = seen(self.rig).mark.epoch.to_string();
        let row = json!({ "owner": { "Tab": format!("tab_{child}") }, "how": "Sent", "holder": self.its.instance.0, "epoch": epoch, "token": null });
        self.stores(&[("starts", json!(child), Some(row)), ("probe", json!(format!("child.{child}")), Some(json!(child.to_string()))), ("probe", json!("keeps"), Some(json!("")))]);
    }
    /// And waits until it runs.
    fn starts(&mut self, child: u64, script: &str) {
        self.starts_as(child, script, Role::Stdio);
    }
    fn starts_as(&mut self, child: u64, script: &str, role: Role) {
        let argv = ["/bin/sh", "-c", script, &format!("child {child}"), self.rig.root.path().to_str().unwrap()].map(String::from).into();
        let launch = Launch { argv, env: vec!["PATH=/usr/bin:/bin".into()], cwd: "/".into(), label: String::new(), role, confinement: Confinement };
        self.says(&ToHolder::Spawn { key: key(child), launch });
        self.until(|said| matches!(said, ToCore::Child { key: its, record, .. } if its == key(child) && record.process != Process::Starting).then_some(()));
    }
    /// As the user has set it, for this core and those after it.
    fn keeps(&mut self, sessions: bool) {
        self.stores(&[("settings", json!("keep_sessions"), Some(json!({ "name": "keep_sessions", "value": sessions })))]);
        self.says(&ToHolder::Keep { sessions });
    }
    pub fn begins(&mut self, child: u64, script: &str) {
        self.writes_down(child);
        self.starts(child, script);
    }
    fn lets_go(&mut self, child: u64) {
        self.stores(&[("starts", json!(child), None), ("probe", json!(format!("child.{child}")), None)]);
        self.says(&ToHolder::Release { key: key(child) });
    }
    pub fn leaves(mut self, how: Leave) -> Option<[u8; 32]> {
        self.says(&ToHolder::Goodbye(how));
        self.until(|said| if let ToCore::Bye { secret } = said { Some(secret.copied()) } else { None })
    }
    /// The numbers that a program has printed until now, from its first one on.
    pub fn printed(&mut self, child: u64) -> Vec<u64> {
        self.says(&ToHolder::Confirm { key: key(child), offset: 0 });
        let mut all = vec![];
        self.until(|said| {
            if let ToCore::Output { key: its, piece } = said {
                assert_eq!((its, piece.offset), (key(child), all.len() as u64), "what comes goes on where the last piece ended");
                all.extend_from_slice(piece.bytes);
            }
            (all.len() > 2000).then_some(())
        });
        String::from_utf8(all).unwrap().rsplit_once('\n').unwrap().0.lines().map(|line| line.parse().unwrap()).collect()
    }
    /// All that it said was heard.
    fn is_heard(&mut self) {
        self.says(&ToHolder::Ping { ask: 1 });
        self.until(|said| matches!(said, ToCore::Pong { .. }).then_some(()));
    }
    /// It goes without a goodbye, right after its last words. (On macOS those count only once the holder has read them, for the
    /// system names nobody there who is gone: the plan, 3.4.)
    fn goes_at_once(mut self) {
        if cfg!(target_os = "macos") {
            self.is_heard();
        }
    }
}
fn key(child: u64) -> ChildKey {
    ChildKey::new(child).unwrap()
}
/// The programs that run just now.
fn running(rig: &Rig) -> BTreeSet<u64> {
    rig.processes().iter().filter_map(|(_, arguments)| arguments.split_once(" child ")?.1.split(' ').next()?.parse().ok()).collect()
}
pub fn nothing_runs(rig: &Rig) -> bool {
    running(rig).is_empty()
}
/// Each one that ever ran, as often as it did.
pub fn ran(rig: &Rig) -> Vec<u64> {
    let mut all: Vec<u64> = fs::read_to_string(rig.root.path().join("ran")).unwrap_or_default().lines().map(|line| line.trim_start_matches("child ").parse().unwrap()).collect();
    all.sort_unstable();
    all
}
/// A core that serves, one holder, and these programs, which the core knows.
pub fn all_is_well(rig: &Rig, children: &[u64]) {
    rig.wait_until("a core serves", || rig.running("launch").is_empty() && rig.running("serve").len() == 1 && answers(rig));
    rig.holder();
    assert_eq!(running(rig), children.iter().copied().collect(), "{}", rig.log("holder.log"));
}

// ---- the tests themselves

/// `is-killed`: a test in the middle of its work, and where. It plays the core itself, so nobody else has the holder start one
/// again, and that never ends by itself: it has a program, whose record it keeps until a core lets go of it.
pub fn is_killed() -> ! {
    let rig = with_a_holder();
    let mut core = Played::new(&rig);
    core.begins(1, LONG);
    println!("{}", rig.root.path().display());
    loop {
        std::thread::sleep(SOON);
    }
}
/// With all of its group, as `nextest` does it when a test's time is over, and `timeout`.
fn a_test_that_is_killed_leaves_nothing() {
    let mut test = Command::new(std::env::current_exe().unwrap()).arg("is-killed").stdin(Stdio::null()).stdout(Stdio::piped()).process_group(0).spawn().unwrap();
    let mut place = String::new();
    BufReader::new(test.stdout.take().unwrap()).read_line(&mut place).unwrap();
    let place = Path::new(place.trim_end());
    let has = processes(place).len(); // (a shell that starts another program looks like two for a moment)
    process::signal_group(Pid::from_child(&test), libc::SIGKILL).unwrap();
    test.wait().unwrap();
    let begin = Instant::now();
    while begin.elapsed() < SOON && (!processes(place).is_empty() || place.exists()) {
        std::thread::sleep(Duration::from_millis(20));
    }
    let left = processes(place);
    left.iter().for_each(|(pid, _)| drop(process::signal(*pid, libc::SIGKILL)));
    assert!(has >= 2 && left.is_empty() && !place.exists(), "{has} programs, and these are left: {left:?}");
}

// ---- (a) a store that was put back

/// Numbers that look like chance, and are the same in each run.
struct Chance(u64);
impl Chance {
    fn below(&mut self, end: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % end
    }
}
/// Bytes over a file that is there, which stays the same file. (A copy is another one: the store sees that by itself.)
fn write_in_place(path: &Path, bytes: Option<&[u8]>) {
    match bytes {
        None => drop(fs::remove_file(path)),
        Some(bytes) => {
            let file = File::options().write(true).create(true).truncate(false).open(path).unwrap();
            file.write_all_at(bytes, 0).unwrap();
            file.set_len(bytes.len() as u64).unwrap();
        }
    }
}

#[derive(Debug, Default)]
struct Sometimes {
    never_arrived: usize,
    ran_and_nobody_knows: usize,
    put_back: usize,
    cut: usize,
    new_epochs: usize,
    untouched: usize,
    let_go_of: usize,
}

/// Ten histories ([`HOLDERS`]) of starts, ends, kills, copies of the store and logs that are cut, behind a holder that goes on. None of the
/// copies can be seen in the store itself.
///
/// Whatever the store lacks: a core never says of a program that ran that it didn't, or whoever wants it would start it again.
/// It does say so of one that never ran, if nothing is missing. And as long as nothing was touched, it is the same store.
fn a_store_that_was_put_back_says_of_nothing_that_it_never_ran() {
    let mut sometimes = Sometimes::default();
    std::thread::scope(|scope| {
        let rigs: Vec<_> = (1..=HOLDERS).map(|seed| (seed, installed())).collect();
        let all: Vec<_> = rigs.into_iter().map(|(seed, rig)| scope.spawn(move || a_history(&rig, seed, 30))).collect();
        for one in all {
            let its = one.join().unwrap();
            sometimes.never_arrived += its.never_arrived;
            sometimes.ran_and_nobody_knows += its.ran_and_nobody_knows;
            sometimes.put_back += its.put_back;
            sometimes.cut += its.cut;
            sometimes.new_epochs += its.new_epochs;
            sometimes.untouched += its.untouched;
            sometimes.let_go_of += its.let_go_of;
        }
    });
    println!("{sometimes:?}");
    let Sometimes { never_arrived, ran_and_nobody_knows, put_back, cut, new_epochs, untouched, let_go_of } = sometimes;
    assert!(HOLDERS < 10 || [never_arrived, ran_and_nobody_knows, put_back, cut, new_epochs, untouched, let_go_of].iter().all(|count| *count > 0), "it goes through all");
}
fn a_history(rig: &Rig, seed: u64, acts: u32) -> Sometimes {
    has_a_holder(rig);
    let (mut chance, mut seen_so_far) = (Chance(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15)), Sometimes::default());
    let holder = rig.holder();
    // (the holder goes if it has nothing for ten seconds)
    Played::new(rig).begins(1, LONG);
    rig.wait_until("it ran", || ran(rig).contains(&1));

    let (mut next, mut has_run, mut held) = (2, BTreeSet::from([1]), BTreeSet::from([1]));
    let (mut copy, mut is_touched) = (None, false);
    let all_of = |rig: &Rig| files(rig).map(|file| fs::read(file).ok());
    for act in 0..acts {
        // (whoever comes after somebody has touched the store is a real core, which looks. The one that is played doesn't)
        let which = if is_touched { 9 + chance.below(3) } else { chance.below(14) };
        let at = format!("history {seed}, act {act} ({which})");
        match which {
            // a start, with a copy made between its record and the program
            0..=2 => {
                let mut core = Played::new(rig);
                core.writes_down(next);
                if which == 0 {
                    copy = Some(all_of(rig));
                }
                core.starts(next, if which == 1 { SHORT } else { LONG });
                rig.wait_until("it ran", || ran(rig).contains(&next));
                held.insert(next);
                has_run.insert(next);
                next += 1;
            }
            // a core that is killed before the holder hears of the start
            3 => {
                Played::new(rig).writes_down(next);
                next += 1;
            }
            // whoever wanted it wants it no more
            4 | 5 => {
                let known = seen(rig).starts;
                let Some(child) = held.iter().copied().rfind(|child| *child > 1 && known.contains_key(child)) else { continue };
                let mut core = Played::new(rig);
                core.lets_go(child);
                core.is_heard();
                held.remove(&child);
            }
            6 => copy = Some(all_of(rig)),
            7 | 12 | 13 => {
                let Some(copy) = &copy else { continue };
                files(rig).iter().zip(copy).for_each(|(file, bytes)| write_in_place(file, bytes.as_deref()));
                (is_touched, seen_so_far.put_back) = (true, seen_so_far.put_back + 1);
            }
            8 => {
                let [_, log] = files(rig);
                let Some(length) = log.metadata().ok().map(|about| about.len()).filter(|length| *length > 8192) else { continue };
                File::options().write(true).open(log).unwrap().set_len(length - 4096 - chance.below(length / 2)).unwrap();
                (is_touched, seen_so_far.cut) = (true, seen_so_far.cut + 1);
            }
            // a life of the real core, which ends in one way or the other
            _ => {
                let before = seen(rig);
                let told = Marked::read(&Played::new(rig).its.mark);
                let core = Core::settled(rig);
                if which == 9 {
                    core.killed();
                } else {
                    assert!(core.told_to_end().success(), "{at}");
                }
                // (it says goodbye for one that was killed, so none is started again)
                let next = Played::new(rig);
                let has: BTreeSet<_> = next.its.children.iter().map(|(child, ..)| child.get()).collect();
                next.leaves(Leave::Stay);
                rig.wait_until("nobody else begins", || rig.running("launch").is_empty() && rig.running("serve").is_empty());
                let after = seen(rig);
                let is_new = after.mark.epoch != before.mark.epoch;
                assert!(is_touched || !is_new, "{at}: nothing was touched, and it is another store: {told:?}, {:?}", before.mark);
                let is_older = matches!(told, Marked::Last(told) if told.epoch != before.mark.epoch || told.revision > before.mark.revision);
                assert!(!is_older || is_new, "{at}: the holder was told of {told:?}, and the store has {:?}", before.mark);
                seen_so_far.new_epochs += usize::from(is_new);
                seen_so_far.untouched += usize::from(!is_touched);
                for (child, row) in &before.starts {
                    let how = after.starts.get(child).map(|row| &row["how"]);
                    let at = format!("{at}: {child} was {} and is {how:?}", row["how"]);
                    if held.contains(child) {
                        assert!(how.is_some_and(|how| how != "Sent" && *how != json!({ "Over": null })), "{at}, and the holder has it");
                    } else if has_run.contains(child) {
                        assert!(how.is_some_and(|how| how.get("Over").is_some()), "{at}, though it ran");
                        seen_so_far.ran_and_nobody_knows += usize::from(row["how"] == "Sent");
                    } else if !is_touched && row["how"] == "Sent" {
                        assert_eq!(how, None, "{at}, and it never ran");
                        seen_so_far.never_arrived += 1;
                    }
                }
                // Nobody wants what isn't in the store. (A core that was killed before the holder heard that leaves it to the next one,
                // which finds it on the list.)
                let unknown: Vec<_> = held.iter().copied().filter(|child| !before.starts.contains_key(child)).collect();
                for child in unknown {
                    assert!(which == 9 || !has.contains(&child), "{at}: the holder still has {child}");
                    if !has.contains(&child) {
                        held.remove(&child);
                        rig.wait_until("it ends", || !running(rig).contains(&child));
                        seen_so_far.let_go_of += 1;
                    }
                }
                assert_eq!(has, held, "{at}: what the holder has");
                is_touched = false;
            }
        }
        assert_eq!(rig.holder(), holder, "{at}");
    }
    assert_eq!(ran(rig), has_run.into_iter().collect::<Vec<_>>(), "history {seed}: each ran once");
    seen_so_far
}

// ---- (b) killed at each step

/// From its first step to its goodbye, or at one of each kind. The next core finds one holder, and all that ran runs.
#[cfg(target_os = "linux")]
fn killed_at_any_step(has_holder: bool, at_each: bool) {
    let rig = with_a_holder();
    let children: &[u64] = if has_holder { &[1, 2, 3] } else { &[] };
    if has_holder {
        let mut core = Played::new(&rig);
        children.iter().for_each(|child| core.begins(*child, LONG));
        core.leaves(Leave::Stay);
    }
    let holder = has_holder.then(|| rig.holder());
    let killed_before = |step| {
        if !has_holder {
            rig.kill(rig.holder());
        }
        rig.play(json!({ "core": "serves once" }));
        let program = rig.cores().program(places::CURRENT, places::CORE);
        let whole = crate::steps::kill_before(&mut rig.command(&program, &["serve", "--run", rig.run.to_str().unwrap()]), step, false);
        rig.play(json!({ "core": "serves" }));
        if has_holder {
            assert_eq!(running(&rig).len(), children.len(), "killed before step {step}");
        }
        rig.launch().unwrap_or_else(|why| panic!("killed before step {step}: {why}"));
        all_is_well(&rig, children);
        assert!(holder.is_none_or(|holder| rig.holder() == holder), "killed before step {step}: another holder");
        let known = seen(&rig).starts;
        assert!(known.keys().eq(children) && known.values().all(|row| row["how"].get("Runs").is_some()), "killed before step {step}: {known:?}");
        end(&rig);
        whole
    };
    if at_each {
        let steps = (0..400).find(|step| killed_before(*step).is_some()).expect("it comes to its end");
        println!("{steps} steps");
        assert!(steps > 30, "{steps}");
    } else {
        let some = crate::steps::one_of_each(&killed_before(usize::MAX).unwrap());
        assert!(some.len() >= 4, "{some:?}");
        // (every other kind, and the others are those of the same test without a holder)
        some.into_iter().skip(usize::from(!has_holder)).step_by(2).for_each(|step| drop(killed_before(step)));
    }
}

// ---- (c) clean ends, and kills

/// Ten holders ([`HOLDERS`]), each with ten clean ends and two kills, half of them with a program. (After six kills in a row a holder gives up,
/// unless a core lasted a minute.)
fn no_core_comes_back_after_a_clean_end_and_one_does_after_each_kill() {
    std::thread::scope(|scope| {
        let rigs: Vec<_> = (0..HOLDERS).map(|n| (n, installed())).collect();
        let all: Vec<_> = rigs
            .into_iter()
            .map(|(n, rig)| {
                scope.spawn(move || {
                    rig.waits_as_released();
                    clean_ends_and_kills(&rig, n % 2 == 0, 10);
                })
            })
            .collect();
        all.into_iter().for_each(|one| one.join().unwrap());
    });
}
/// Every fifth end is a kill, from the third one on.
fn clean_ends_and_kills(rig: &Rig, has_child: bool, ends: usize) {
    has_a_holder(rig);
    let children: &[u64] = if has_child { &[1] } else { &[] };
    if has_child {
        let mut core = Played::new(rig);
        core.begins(1, LONG);
        core.leaves(Leave::Stay);
    }
    let holder = rig.holder();
    let started_again = || rig.log("holder.log").matches("started the core again").count();
    let mut starts = 1;
    for n in 0..ends {
        let core = Core::settled(rig);
        starts += 1;
        if n % 5 == 2 {
            let (killed, before) = (core.pid(), started_again());
            core.killed();
            rig.wait_until("the holder starts one", || started_again() == before + 1);
            all_is_well(rig, children);
            starts += 1;
            assert_ne!(rig.core(), killed);
            end(rig);
        } else {
            assert!(core.told(if n % 2 == 0 { libc::SIGTERM } else { libc::SIGINT }).success());
        }
        assert!(!answers(rig) && !places::run_v2(&rig.run).join(places::CORE_SOCKET).exists());
        assert_eq!(running(rig).len(), children.len());
    }
    // (one that was taken for a crash is started again after a second or two, or at once: `Rig::holder_waits`)
    std::thread::sleep(Duration::from_millis(if ends > 5 { 2500 } else { 100 }));
    assert_eq!((rig.starts().len(), started_again()), (starts, ends.div_ceil(5)), "{}", rig.log("holder.log"));
    // (one with nothing to do ends after ten seconds, and a slow machine takes those)
    let holders = rig.running("hold");
    assert!(rig.running("serve").is_empty() && (holders == [holder] || holders.is_empty() && !has_child), "{holders:?}");
}

/// With a real drive, terminal and holder. The first picture comes since its program has printed much. At its end a core leaves none that lacks
/// so much: there is another one by then, whether that was due before or is made just then. The next core reads that back.
fn what_a_terminal_shows_is_kept_at_the_end_of_a_core() {
    let rig = with_a_holder();
    let mut played = Played::new(&rig);
    played.writes_down(1);
    // (where its cursor is, a terminal says once it has read everything before that)
    let has_read = r#"stty -icanon -echo; printf '\033[6n'; dd bs=1 count=1 of=/dev/null 2>/dev/null"#;
    let much = format!("seq 100000 199999; until [ -e \"$1/go\" ]; do sleep 0.02; done; seq 200000 299999; {has_read}; : > \"$1/done\"; {LONG}");
    played.starts_as(1, &much, Role::Terminal(Size { columns: 80, rows: 24, width: 0, height: 0 }));
    played.leaves(Leave::Stay);
    let folder = places::run_v2(&rig.run).join("screens");
    let is = || fs::metadata(folder.join("1")).ok();
    let core = Core::settled(&rig);
    rig.wait_until("the first picture", || is().is_some());
    let first = is().unwrap();
    fs::write(rig.root.path().join("go"), "").unwrap();
    rig.wait_until("the core has read the rest", || rig.root.path().join("done").exists());
    assert!(core.told_to_end().success());
    let last = is().unwrap();
    // (the one after the next can have the number of this one again)
    let made = |it: &fs::Metadata| (it.ino(), it.mtime(), it.mtime_nsec());
    assert!(made(&last) != made(&first) && first.mode() & 0o777 == 0o600 && last.mode() & 0o777 == 0o600);
    assert_eq!(fs::metadata(&folder).unwrap().mode() & 0o777, 0o700);

    // (it is set aside for that, and gets its name back only if it was good)
    let core = Core::settled(&rig);
    rig.wait_until("it is read back", || is().is_some_and(|it| it.ino() == last.ino() && (it.ctime(), it.ctime_nsec()) != (last.ctime(), last.ctime_nsec())));
    assert!(core.told_to_end().success());
    assert_eq!(fs::read_dir(&folder).unwrap().count(), 1);
    assert!(!rig.log("core.log").contains("can't be kept"), "{}", rig.log("core.log"));
}

// ---- a holder that hangs, or is gone

/// The core serves, says so, starts none beside it, and finds it once it answers.
/// `gives_up`: only after twelve seconds without a word, and looks for it anew.
fn a_holder_that_hangs_isnt_an_empty_one(gives_up: bool) {
    let rig = with_a_holder();
    rig.waits(json!({ "holder": 100 }));
    let mut core = Played::new(&rig);
    core.begins(1, LONG);
    core.writes_down(2); // (and nobody hears of it)
    core.leaves(Leave::Stay);
    let (holder, before) = (rig.holder(), seen(&rig));
    process::signal(holder, libc::SIGSTOP).unwrap();
    let attached = attachments(&rig);
    let core = Core::new(&rig);
    rig.wait_until("it serves", || answers(&rig));
    assert_eq!((rig.holder(), attachments(&rig)), (holder, attached));
    if gives_up {
        rig.wait_until("it says so", || rig.log("core.log").contains("no link to the session holder: it doesn't answer"));
    }
    process::signal(holder, libc::SIGCONT).unwrap();
    rig.wait_until("it finds it", || attachments(&rig) > attached);
    all_is_well(&rig, &[1]);
    assert!(core.told_to_end().success());
    let after = seen(&rig);
    // Nobody could say what the store lacks, so it says of nothing that it never ran
    assert_ne!(after.mark.epoch, before.mark.epoch);
    assert!(after.starts[&1]["how"].get("Runs").is_some() && after.starts[&2]["how"] == json!({ "Over": null }), "{:?}", after.starts);
}

fn a_holder_that_is_gone_is_replaced() {
    let rig = installed();
    let core = {
        rig.launch().unwrap();
        rig.wait_until("it is attached", || attachments(&rig) == 1);
        rig.core()
    };
    let holder = rig.holder();
    rig.kill(holder);
    // (its log says the same only once in an hour)
    let attached = || rig.log("holder.log").matches("a core attached").count();
    rig.wait_until("another one is there", || attached() == 2);
    rig.check_one_of_each();
    assert!(rig.core() == core && rig.holder() != holder);
    assert!(rig.log("core.log").contains("no link to the session holder: it has closed the link"));
    // and the new one watches over it
    rig.kill(core);
    rig.wait_until("the core is started again", || attached() == 3);
}

/// For so long that the holder takes it for dead, and has another one started: but whoever launches it sees that there is one.
fn a_core_that_stood_still_finds_its_holder_again() {
    let rig = installed();
    rig.waits(json!({ "ping": 20 }));
    rig.holder_waits(json!({ "silence": 500 }));
    has_a_holder(&rig);
    let mut core = Played::new(&rig);
    core.begins(1, LONG);
    core.leaves(Leave::Stay);
    let (holder, starts) = (rig.holder(), rig.starts().len());
    let core = Core::settled(&rig);
    let told = |what: &str| rig.log("holder.log").matches(what).count();
    let attached = told("a core attached");
    rig.play(json!({ "limit": 200 })); // (as long as a launch waits for a word of the one that is there)
    process::signal(core.pid(), libc::SIGSTOP).unwrap();
    rig.wait_until("the holder wants another one", || rig.log("core.log").contains("the core runs already"));
    process::signal(core.pid(), libc::SIGCONT).unwrap();
    rig.wait_until("it is attached again", || told("a core attached") > attached);
    all_is_well(&rig, &[1]);
    assert_eq!((rig.core(), rig.holder(), rig.starts().len()), (core.pid(), holder, starts + 1));
}

/// The holder keeps the place for another core for a while. This one ends as if there was one already, and touches nothing.
fn a_core_that_isnt_awaited_gives_way() {
    let rig = with_a_holder();
    let mut core = Played::new(&rig);
    core.begins(1, LONG);
    let secret = core.leaves(Leave::Successor).expect("there is one for the next core");
    let (holder, before) = (rig.holder(), seen(&rig).mark);
    assert_eq!(Core::new(&rig).waited(SOON).code(), Some(lock::THERE_IS_ONE.into()));
    assert!(seen(&rig).mark == before && !answers(&rig) && rig.holder() == holder);
    let next = Played::with(&rig, Some(&secret));
    assert_eq!(next.its.children.len(), 1);
    all_children(&rig, &[1]);
}
fn all_children(rig: &Rig, wanted: &[u64]) {
    rig.wait_until("those that are to be kept run, and no other", || running(rig).iter().eq(wanted));
}

// ---- the end of a core, and the next one

/// What a core says when nobody heard its goodbye.
const NOT_HEARD: &str = "the session holder didn't answer the goodbye";

/// Stands between a core and its holder. (Only on Linux: on macOS it would be a stranger, who isn't signed as a holder is.)
#[cfg(target_os = "linux")]
struct Between {
    path: PathBuf,
    holds_back: std::sync::Arc<std::sync::atomic::AtomicBool>,
    links: std::sync::Arc<std::sync::Mutex<Vec<std::os::unix::net::UnixStream>>>,
}
#[cfg(target_os = "linux")]
impl Between {
    /// Whoever looks for the holder finds this one first.
    fn new(rig: &Rig) -> Self {
        use std::{
            io::{Read, Write},
            net::Shutdown,
            os::unix::net::{UnixListener, UnixStream},
            sync::atomic::Ordering::SeqCst,
            thread,
        };
        let [real] = &places::holder_sockets(&rig.run).unwrap()[..] else { panic!("one holder") };
        let (real, path) = (real.clone(), places::run_v2(&rig.run).join("holder-00000000.sock"));
        let its = Self { path: path.clone(), holds_back: Default::default(), links: Default::default() };
        let (listener, holds_back, links) = (UnixListener::bind(&path).unwrap(), its.holds_back.clone(), its.links.clone());
        thread::spawn(move || {
            for core in listener.incoming().map_while(Result::ok) {
                let holder = UnixStream::connect(&real).unwrap();
                links.lock().unwrap().extend([core.try_clone().unwrap(), holder.try_clone().unwrap()]);
                let ways = [(core.try_clone().unwrap(), holder.try_clone().unwrap(), false), (holder, core, true)];
                for (mut from, mut to, is_the_holders) in ways {
                    let holds_back = holds_back.clone();
                    thread::spawn(move || {
                        let mut bytes = [0; 4096];
                        while let Ok(count @ 1..) = from.read(&mut bytes) {
                            while is_the_holders && holds_back.load(SeqCst) {
                                thread::sleep(Duration::from_millis(2));
                            }
                            if to.write_all(&bytes[..count]).is_err() {
                                break;
                            }
                        }
                        let _ = to.shutdown(Shutdown::Both);
                    });
                }
            }
        });
        its
    }
    /// Nothing that the holder says from now on arrives, and nobody finds this one any more.
    fn holds_back(&self) {
        fs::remove_file(&self.path).unwrap();
        self.holds_back.store(true, std::sync::atomic::Ordering::SeqCst);
    }
    fn cuts(&self) {
        self.links.lock().unwrap().iter().for_each(|link| drop(link.shutdown(std::net::Shutdown::Both)));
    }
}

/// A core whose goodbye isn't answered, and that loses its link then. While it has its lock it may look for its holder again, for
/// the goodbye alone. Whoever comes next has the lock, and from then on nothing is heard of the older one: it doesn't take the
/// holder away from the next one, nor say of its programs that they aren't to be kept, nor put the holder's mark back.
#[cfg(target_os = "linux")]
fn nothing_of_a_core_outlives_its_lock() {
    for loses_it_before in [true, false] {
        let rig = with_a_holder();
        rig.waits(json!({ "goodbye": if loses_it_before { 5000 } else { 200 } }));
        let mut core = Played::new(&rig);
        core.keeps(false);
        core.leaves(Leave::Stay);
        let between = Between::new(&rig);
        let older = Core::settled(&rig);
        between.holds_back();
        process::signal(older.pid(), libc::SIGTERM).unwrap();
        rig.wait_until("the holder has the goodbye", || rig.log("holder.log").contains("the core said goodbye (Stay, 0 children)"));
        if loses_it_before {
            between.cuts();
        }
        let begin = Instant::now();
        let _lock = lock::take(&places::data_v2(&rig.data), begin + SOON).unwrap().expect("the older one ends");
        let waited = begin.elapsed();
        let mut next = Played::new(&rig);
        next.keeps(true);
        next.begins(42, LONG);
        between.cuts();
        assert!(older.told_to_end().success());
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(running(&rig), BTreeSet::from([42]), "{}", rig.log("holder.log"));
        next.is_heard();
        let mark = seen(&rig).mark;
        next.leaves(Leave::Stay);
        assert_eq!(Marked::read(&Played::new(&rig).its.mark), Marked::Last(mark));
        // (it was heard after all, over another link: or not, and says so)
        assert_eq!(rig.log("core.log").contains(NOT_HEARD), !loses_it_before, "after {waited:?}");
        assert!(waited < Duration::from_secs(if loses_it_before { 4 } else { 8 }), "{waited:?}");
    }
}

/// The holder stands still, the core that it watches over is killed, and the next one is told to end while it waits for its list.
/// If the holder goes on in time, it hears the goodbye, and starts none. Else that core says what comes of it.
///
/// Before a core listens to the signal it ends right there, and nobody has heard of it yet. That says nothing here, so the next one
/// gets twice as long for its beginning.
fn a_core_that_is_told_to_end_before_it_began_leaves_as_any_other() {
    for goes_on_in_time in [true, false] {
        let rig = with_a_holder();
        rig.waits(json!({ "goodbye": if goes_on_in_time { 5000 } else { 200 } }));
        let holder = rig.holder();
        let watched = Core::settled(&rig);
        process::signal(holder, libc::SIGSTOP).unwrap();
        watched.killed();
        let (mut tries, mut time) = (0, Duration::from_millis(100));
        let took = loop {
            tries += 1;
            let mut core = Core::new(&rig);
            let is_free = || lock::take(&places::data_v2(&rig.data), Instant::now()).unwrap().is_some();
            rig.wait_until("it begins", || !is_free());
            std::thread::sleep(time);
            let begin = Instant::now();
            process::signal(core.pid(), libc::SIGTERM).unwrap();
            std::thread::sleep(Duration::from_millis(if goes_on_in_time { 200 } else { 50 }));
            if core.0.try_wait().unwrap().is_some_and(|status| status.signal() == Some(libc::SIGTERM)) {
                assert!(tries < 5, "{time:?} after it has the lock it doesn't listen to a signal yet: {}", rig.log("core.log"));
                time *= 2;
                continue;
            }
            if goes_on_in_time {
                process::signal(holder, libc::SIGCONT).unwrap();
            }
            let status = core.told_to_end();
            assert!(status.success(), "{status}: {}", rig.log("core.log"));
            break begin.elapsed();
        };
        assert!(!answers(&rig) && took < Duration::from_secs(7), "{took:?}");
        assert_eq!(rig.log("core.log").contains(NOT_HEARD), !goes_on_in_time, "after {took:?}: {}", rig.log("core.log"));
        process::signal(holder, libc::SIGCONT).unwrap();
        if goes_on_in_time {
            std::thread::sleep(Duration::from_millis(100));
            assert_eq!((rig.starts().len(), rig.running("serve")), (2 + tries, vec![]), "{}", rig.log("holder.log"));
        }
    }
}

/// Cores that are launched, told to end and killed in any order, while their holder stands still and goes on: and then the user
/// opens Deckhand once more. That one is the core at the end, there is no other one, and its program runs, although every older
/// core said that nothing is to be kept. Its program is started in its place by a core that the test plays, with its lock. Then it
/// is closed and opened at once: the next one is another core, and the program runs on.
///
/// And whoever is told by a launch that a core runs finds that one, unless it began to end after that.
fn in_any_order_the_core_that_was_launched_last_is_the_one(seeds: std::ops::RangeInclusive<u64>, histories: u64, is_slow: bool) {
    let mut rigs = vec![];
    for seed in seeds {
        #[cfg(target_os = "linux")]
        let rig = if seed % 2 == 1 { crate::units::with_tools(Rig::at_home()) } else { Rig::new() };
        #[cfg(target_os = "macos")]
        let rig = Rig::new();
        rig.play(json!({ "core": "serves", "unit": "notices late" }));
        rig.install(&rig.package("one"));
        if is_slow {
            rig.waits_as_released();
        }
        rigs.push((seed, rig));
    }
    std::thread::scope(|scope| {
        let all: Vec<_> = rigs.into_iter().map(|(seed, rig)| scope.spawn(move || orders(&rig, seed, histories, is_slow))).collect();
        all.into_iter().for_each(|one| one.join().unwrap());
    });
}
/// The cores that let somebody in, looked at all the time, and since when each doesn't any more.
type Cores = std::sync::Arc<std::sync::Mutex<BTreeMap<i32, Option<Instant>>>>;
/// Until nobody else has the list.
fn watches(rig: &Rig, cores: &std::sync::Weak<std::sync::Mutex<BTreeMap<i32, Option<Instant>>>>) {
    while let Some(cores) = cores.upgrade() {
        std::thread::sleep(Duration::from_millis(5));
        let there = match sock::connect(&places::run_v2(&rig.run).join(places::CORE_SOCKET)) {
            Ok(link) => Some(deckhand_trust::peer_read_token(link.as_raw_fd()).0.pid),
            Err(e) if e.kind() == ErrorKind::WouldBlock => continue, // (it is there, and busy)
            Err(_) => None,
        };
        let mut cores = cores.lock().unwrap();
        cores.iter_mut().filter(|(core, gone)| Some(**core) != there && gone.is_none()).for_each(|(_, gone)| *gone = Some(Instant::now()));
        there.map(|core| cores.entry(core).or_insert(None));
    }
}
fn orders(rig: &Rig, seed: u64, histories: u64, is_slow: bool) {
    // (the longest is longer than a holder waits before it starts a core again)
    let pauses = if is_slow { [0, 20, 200, 1500] } else { [0, 5, 20, 100] };
    let mut chance = Chance(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15));
    let tell = |word, signal| rig.running(word).into_iter().for_each(|it| drop(process::signal(it, signal)));
    // (nobody else has the store then)
    let instead = || loop {
        tell("serve", libc::SIGTERM);
        if let Some(lock) = lock::take(&places::data_v2(&rig.data), Instant::now() + Duration::from_millis(100)).unwrap() {
            return lock;
        }
    };
    for n in 1..=histories {
        // every older core says that nothing is to be kept
        rig.launch().unwrap();
        let lock = instead();
        let mut core = Played::new(rig);
        core.keeps(false);
        core.leaves(Leave::Stay);
        drop(lock);
        all_children(rig, &[]);

        let mut done = vec![];
        let (said, cores) = std::thread::scope(|scope| {
            let (mut launches, cores) = (vec![], Cores::default());
            let watched = std::sync::Arc::downgrade(&cores);
            scope.spawn(move || watches(rig, &watched));
            for _ in 0..3 + chance.below(5) {
                let act = chance.below(6);
                done.push(["launch", "launch", "quit", "kill", "stop", "go on"][act as usize]);
                match act {
                    0 | 1 => launches.push(scope.spawn(|| (rig.launch(), Instant::now()))),
                    2 => tell("serve", libc::SIGTERM),
                    3 => tell("serve", libc::SIGKILL),
                    4 => tell("hold", libc::SIGSTOP),
                    _ => tell("hold", libc::SIGCONT),
                }
                std::thread::sleep(Duration::from_millis(pauses[chance.below(4) as usize]));
            }
            tell("hold", libc::SIGCONT);
            let said: Vec<_> = launches.into_iter().map(|launch| launch.join().unwrap()).collect();
            let cores = cores.lock().unwrap().clone();
            (said, cores)
        });
        let at = format!("order {seed}.{n}: {done:?}");
        for (said, then) in said {
            // (some are killed as they begin, and a launch says that. Whoever launches takes a moment to end, more on a busy machine)
            let Ok(said) = said else { continue };
            let had_gone = cores.iter().find(|(core, gone)| said.contains(&format!("(process {core}")) && gone.is_some_and(|gone| gone + Duration::from_secs(2) < then));
            assert!(had_gone.is_none(), "{at}: {said}, and that one had ended long before");
        }
        rig.launch().unwrap(); // (a holder goes if it has nothing for ten seconds: they begin anew now)

        let lock = instead();
        let mut last = Played::new(rig);
        last.keeps(true);
        last.begins(n, LONG);
        std::thread::sleep(Duration::from_millis(pauses[3]));
        assert!(running(rig).contains(&n), "{at}: an older core has ended it. {}", rig.log("holder.log"));
        last.is_heard();
        last.leaves(Leave::Stay);
        drop(lock);
        let said = rig.launch().unwrap_or_else(|why| panic!("{at}: {why}"));
        all_is_well(rig, &[n]);
        assert!(said.contains(&format!("(process {}", rig.core())), "{at}: {said}");

        let before = rig.core();
        tell("serve", libc::SIGTERM);
        rig.wait_until("nobody can come in any more", || !places::run_v2(&rig.run).join(places::CORE_SOCKET).exists());
        let said = rig.launch().unwrap_or_else(|why| panic!("{at}, and once more: {why}"));
        all_is_well(rig, &[n]);
        assert!(rig.core() != before && said.contains(&format!("(process {}", rig.core())), "{at}, and once more: {said}");
    }
}

// ---- how long a core waits for its holder

/// Each holder is played, and does as much as it is named after. Whatever that is: the core serves soon, without one if need be,
/// and whoever launches it has a core, also if systemd takes the time that it can take.
///
/// This shows that the parts are connected. That no core is ever late, whatever comes in which order, is shown with a clock that is
/// made up: `holder::tests::no_core_serves_later_than_it_may`.
fn whatever_the_holder_does_a_core_serves_in_time() {
    const ALL: [&str; 9] = ["says nothing", "reads nothing", "welcomes and lists nothing", "welcomes after 6 s", "hangs up after 5 s", "never listens", "ends", "takes a link and ends", "isn't there"];
    // (a version that lacks a program isn't launched at all: `a_version_that_was_changed_is_not_started`)
    let mut late: Vec<_> = ALL.into_iter().flat_map(|how| [(how, By::Itself), (how, By::ALaunch)]).filter(|it| *it != ("isn't there", By::ALaunch)).collect();
    #[cfg(target_os = "linux")]
    late.extend(["says nothing", "never listens"].into_iter().flat_map(|how| [(how, By::ALaunchWithout("scope")), (how, By::ALaunchWithout("unit"))]));
    // (a busy machine only ever adds to the time)
    for n in 1..=3 {
        // (macOS looks at every new program before it runs, one after the other)
        let at_once = if cfg!(target_os = "macos") { 4 } else { late.len().max(1) };
        let is_late = |some: &[(&'static str, By)]| {
            std::thread::scope(|scope| {
                let some: Vec<_> = some.iter().map(|it| (*it, scope.spawn(|| comes_in_time(it.0, it.1)))).collect();
                some.into_iter().filter_map(|(it, one)| (!one.join().unwrap()).then_some(it)).collect::<Vec<_>>()
            })
        };
        late = late.chunks(at_once).flat_map(is_late).collect();
        late.iter().for_each(|it| println!("LATE in try {n} of 3: {it:?}"));
    }
    assert!(late.is_empty(), "late each time: {late:?}");
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum By {
    Itself,
    ALaunch,
    /// systemd is asked for one of these, and nothing comes of it.
    #[cfg(target_os = "linux")]
    ALaunchWithout(&'static str),
}
/// A core that waits its 8 s for a holder serves then, and what a busy machine adds to that is no fault of its own. A core whose
/// waits add up (5 s and then 8 more) is late on any machine. Whoever launches it has a core before the launcher gives up.
fn comes_in_time(how: &str, by: By) -> bool {
    let rig = match by {
        By::Itself | By::ALaunch => Rig::new(),
        #[cfg(target_os = "linux")]
        By::ALaunchWithout(what) => {
            let rig = crate::units::with_tools(if what == "unit" { Rig::at_home() } else { Rig::new() });
            rig.play(json!({ what: "hangs" }));
            rig
        }
    };
    rig.play(json!({ "core": "serves", "holder": how }));
    rig.install(&rig.package_with_no_holder());
    if how == "isn't there" {
        let holder = rig.cores().program(places::CURRENT, places::HOLDER).canonicalize().unwrap();
        fs::set_permissions(holder.parent().unwrap(), std::os::unix::fs::PermissionsExt::from_mode(0o700)).unwrap();
        fs::remove_file(holder).unwrap();
    }
    places::prepare_run(&rig.run).unwrap();
    if by != By::Itself {
        let begin = Instant::now();
        let said = rig.launch_within(deckhand_serve::launch::LIMIT);
        println!("{by:?}  {how:<28}{:>8.2?}  {}", begin.elapsed(), said.as_ref().map_or_else(|why| why.as_str(), |_| ""));
        assert!(said.as_ref().is_err() || answers(&rig) && said.as_ref().unwrap().contains(&format!("(process {}", rig.core())), "{how}: {said:?}");
        return said.is_ok();
    }
    let _core = Core::new(&rig);
    rig.wait_for_starts(1);
    let begin = Instant::now();
    rig.wait_until("it serves", || answers(&rig));
    let took = begin.elapsed();
    println!("{by:?}  {how:<28}{took:>8.2?}");
    took < Duration::from_secs(12)
}

/// It was told to end, and stands still. Whoever launches looks for a holder that has begun in a login that is over, and that takes
/// a while, for so many wait at the first one's door. Meanwhile the core comes to its end.
#[cfg(target_os = "linux")]
fn a_core_that_ends_while_somebody_launches_is_no_core_that_runs() {
    let rig = with_a_holder();
    let core = Core::settled(&rig);
    let path = places::run_v2(&rig.run).join("holder-00000000.sock");
    let listener = sock::listen(&path).unwrap();
    let waiting: Vec<_> = std::iter::from_fn(|| sock::connect(&path).ok()).collect();
    process::signal(core.pid(), libc::SIGSTOP).unwrap();
    process::signal(core.pid(), libc::SIGTERM).unwrap();
    let said = std::thread::scope(|scope| {
        let launch = scope.spawn(|| rig.launch().unwrap());
        std::thread::sleep(Duration::from_millis(100));
        process::signal(core.pid(), libc::SIGCONT).unwrap();
        launch.join().unwrap()
    });
    all_is_well(&rig, &[]);
    assert!(rig.core() != core.pid() && said.contains(&format!("(process {}", rig.core())), "{said}");
    drop((listener, waiting));
}

// ---- (f) with nothing to be kept

fn with_nothing_to_be_kept_no_program_outlives_its_core() {
    // The real core, which has the setting in its store
    let rig = with_a_holder();
    let holder = rig.holder();
    for is_killed in [false, true] {
        let mut core = Played::new(&rig);
        assert_eq!(core.its.holder.keeps_sessions, !is_killed, "nobody has told it yet");
        core.stores(&[("settings", json!("keep_sessions"), Some(json!({ "name": "keep_sessions", "value": false })))]);
        core.says(&ToHolder::Keep { sessions: true }); // (or it would end them when this one goes)
        core.begins(1 + u64::from(is_killed), LONG);
        core.leaves(Leave::Stay);
        let core = Core::settled(&rig);
        all_is_well(&rig, &[1 + u64::from(is_killed)]);
        if is_killed {
            core.killed();
        } else {
            assert!(core.told_to_end().success());
        }
        all_children(&rig, &[]);
    }
    rig.wait_until("the holder has watched over it all the same", || rig.running("serve").len() == 1 && answers(&rig));
    assert_eq!(rig.holder(), holder);
}
/// Also if the core goes right after it. (The first program is over then, and nobody has let go of it.)
fn what_the_holder_was_told_last_counts() -> Rig {
    let rig = with_a_holder();
    let mut core = Played::new(&rig);
    core.begins(1, LONG);
    core.says(&ToHolder::Keep { sessions: false });
    core.says(&ToHolder::Keep { sessions: true });
    core.goes_at_once();
    let mut core = Played::new(&rig);
    core.says(&ToHolder::Keep { sessions: false });
    core.goes_at_once();
    all_children(&rig, &[]);
    rig
}
fn whoever_is_awaited_finds_all_and_if_nobody_comes_all_ends() {
    let rig = what_the_holder_was_told_last_counts();
    let mut core = Played::new(&rig);
    assert!(!core.its.holder.keeps_sessions);
    core.begins(2, LONG);
    let secret = core.leaves(Leave::Successor).unwrap();
    std::thread::sleep(Duration::from_secs(3));
    let core = Played::with(&rig, Some(&secret));
    let stand: Vec<_> = core.its.children.iter().map(|(child, _, record)| (child.get(), record.process == Process::Running)).collect();
    assert_eq!(stand, [(1, false), (2, true)], "nobody has let go of the first one yet");
    all_children(&rig, &[2]);
    // and one that never comes
    let begin = Instant::now();
    core.leaves(Leave::Successor).unwrap();
    all_children(&rig, &[]);
    assert!(begin.elapsed() > Duration::from_secs(15), "they waited for it: {:?}", begin.elapsed());
}
/// The next core says that it ran, and how it ended: it doesn't say that it never came to it.
fn what_ran_and_nobody_stored_is_over_for_the_next_core() {
    let rig = with_a_holder();
    let mut core = Played::new(&rig);
    core.says(&ToHolder::Keep { sessions: false });
    core.begins(1, LONG);
    rig.wait_until("it runs", || ran(&rig) == [1]);
    assert_eq!(seen(&rig).starts[&1]["how"], "Sent");
    core.goes_at_once();
    all_children(&rig, &[]);
    let core = Core::settled(&rig);
    assert_eq!(seen(&rig).starts[&1]["how"], json!({ "Over": { "signal": libc::SIGTERM } }));
    assert!(core.told_to_end().success());
}

/// The core had no link when the setting changed, and none since.
fn a_holder_that_hears_of_it_only_with_the_goodbye_keeps_nothing() {
    let rig = with_a_holder();
    let mut core = Played::new(&rig);
    core.stores(&[("settings", json!("keep_sessions"), Some(json!({ "name": "keep_sessions", "value": false })))]);
    core.begins(1, LONG);
    core.leaves(Leave::Stay);
    let holder = rig.holder();
    rig.waits(json!({ "holder": 200 }));
    process::signal(holder, libc::SIGSTOP).unwrap();
    let core = Core::new(&rig);
    rig.wait_until("it serves", || answers(&rig));
    assert_eq!(running(&rig), BTreeSet::from([1]));
    process::signal(core.pid(), libc::SIGTERM).unwrap();
    // (or it can still attach as a core that goes on, and say it then)
    rig.wait_until("it is at its end", || !places::run_v2(&rig.run).join(places::CORE_SOCKET).exists());
    process::signal(holder, libc::SIGCONT).unwrap();
    assert!(core.told_to_end().success());
    all_children(&rig, &[]);
    assert_eq!((attachments(&rig), rig.holder()), (1, holder));
}

// ---- what a core costs, and what it has

/// Those of a holder that the core has started, too.
fn programs_may_open_as_many_files_as_before() {
    let rig = installed();
    rig.play(json!({ "files": 777 }));
    rig.launch().unwrap();
    rig.wait_until("it is attached", || attachments(&rig) == 1);
    // (this one was started by the launcher. The next one is the core's)
    rig.kill(rig.holder());
    rig.wait_until("another one is there", || rig.log("holder.log").matches("a core attached").count() == 2);
    #[cfg(target_os = "linux")]
    {
        let limits = fs::read_to_string(format!("/proc/{}/limits", rig.core())).unwrap();
        let files: Vec<_> = limits.lines().find(|line| line.starts_with("Max open files")).unwrap().split_whitespace().collect();
        assert!(files[3] == files[4] || files[3] == "10240", "{files:?}");
    }
    end(&rig);
    let mut core = Played::new(&rig);
    core.begins(1, r#"ulimit -S -n > "$1/files"; echo "$0" >> "$1/ran""#);
    rig.wait_until("it has said so", || ran(&rig) == [1]);
    assert_eq!(fs::read_to_string(rig.root.path().join("files")).unwrap().trim(), "777");
}

/// With a holder and a program, and nobody else: the question whether the holder is there, and its answer. (That neither is a turn of the
/// core is proved in `holder::tests`.)
#[cfg(target_os = "linux")]
fn at_rest_nothing_wakes_a_core_but_its_ping() {
    const PING: Duration = Duration::from_millis(100);
    const PINGS: u32 = 5;
    let rig = with_a_holder();
    rig.waits(json!({ "ping": PING.as_millis() as u64 }));
    let mut core = Played::new(&rig);
    core.begins(1, LONG);
    core.leaves(Leave::Stay);
    let core = Core::settled(&rig);
    // (its first thread is the loop)
    let slept = || {
        let status = fs::read_to_string(format!("/proc/{0}/task/{0}/status", core.pid())).unwrap();
        status.lines().find_map(|line| line.strip_prefix("voluntary_ctxt_switches:")).unwrap().trim().parse::<u32>().unwrap()
    };
    // (how long a start takes is the machine's: up to 45 wakes in more than a second on a busy one)
    rig.wait_until("it is at rest", || {
        let (before, stored, begin) = (slept(), files(&rig).map(|file| fs::read(file).ok()), Instant::now());
        std::thread::sleep(PING * PINGS);
        let (wakes, pings) = (slept() - before, (begin.elapsed().as_millis() / PING.as_millis()) as u32);
        println!("{wakes} wakes in the time of {pings} pings");
        (1..=2 * (pings + 1)).contains(&wakes) && stored == files(&rig).map(|file| fs::read(file).ok())
    });
}
