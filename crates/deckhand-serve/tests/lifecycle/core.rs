//! The real core with the real session holder, one life after another: killed, told to end, with a store that was put back, with
//! a holder that hangs, and with nothing to be kept.
//!
//! No real core has a program started yet: the environment of the user's shell isn't known to it. So a test does that itself, as a
//! core would (`Played`): the row first, then its mark, then the start. The real core finds the row in its store and the program
//! with the holder.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File},
    os::{fd::AsFd, unix::fs::FileExt},
    path::{Path, PathBuf},
    process::{Child, ExitStatus},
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
    launch::{Confinement, Launch, Role},
    message::{Leave, ToCore, ToHolder},
    record::Process,
};
use deckhand_os::{framed::Framed, lock, places, poll, process, sock};
use deckhand_serve::io::store::Store;
use rustix::process::Pid;
use serde_json::{Value, json};

use crate::{
    rig::{Rig, SOON},
    stand_in,
};

pub const TESTS: &[(&str, fn())] = &[
    ("a_store_that_was_put_back_says_of_nothing_that_it_never_ran", a_store_that_was_put_back_says_of_nothing_that_it_never_ran),
    ("no_core_comes_back_after_a_clean_end_and_one_does_after_each_kill", no_core_comes_back_after_a_clean_end_and_one_does_after_each_kill),
    ("a_holder_that_hangs_isnt_an_empty_one", a_holder_that_hangs_isnt_an_empty_one),
    ("a_holder_that_is_gone_is_replaced", a_holder_that_is_gone_is_replaced),
    ("a_core_that_stood_still_finds_its_holder_again", a_core_that_stood_still_finds_its_holder_again),
    ("with_nothing_to_be_kept_no_program_outlives_its_core", with_nothing_to_be_kept_no_program_outlives_its_core),
    ("a_holder_that_hears_of_it_only_with_the_goodbye_keeps_nothing", a_holder_that_hears_of_it_only_with_the_goodbye_keeps_nothing),
    ("a_core_that_isnt_awaited_gives_way", a_core_that_isnt_awaited_gives_way),
    ("programs_may_open_as_many_files_as_before", programs_may_open_as_many_files_as_before),
    #[cfg(target_os = "linux")]
    ("at_rest_nothing_wakes_a_core_but_its_ping", at_rest_nothing_wakes_a_core_but_its_ping),
];
#[cfg(target_os = "linux")]
pub const KILLED_AT_EACH_STEP: &[(&str, fn())] = &[("killed_at_any_step_beside_a_holder", || killed_at_any_step(true)), ("killed_at_any_step_without_a_holder", || killed_at_any_step(false))];

/// How many holders a test takes that does the same again and again. Fewer on macOS: there each commit that has to survive a power
/// cut flushes the whole drive, for every program, and nothing in these tests is another there.
const HOLDERS: u64 = if cfg!(target_os = "macos") { 2 } else { 10 };

// ---- the core

/// A core that this test has started. (One that the holder starts is found by [`Rig::core`].)
struct Core(Child);
impl Core {
    fn new(rig: &Rig) -> Self {
        let mut command = rig.command(&rig.cores().program(places::CURRENT, places::CORE), &["serve", "--run", rig.run.to_str().unwrap()]);
        // (the folder is there as soon as anything was launched here)
        let log = File::options().create(true).append(true).open(places::run_v2(&rig.run).join("core.log")).unwrap();
        Self(command.stdout(log.try_clone().unwrap()).stderr(log).spawn().unwrap())
    }
    /// Until it has seen what the holder has, and has stored what follows from that.
    fn settled(rig: &Rig) -> Self {
        let before = attachments(rig);
        let core = Self::new(rig);
        rig.wait_until("the core has the holder's list", || attachments(rig) > before);
        core
    }
    fn pid(&self) -> Pid {
        Pid::from_child(&self.0)
    }
    fn killed(mut self) {
        self.0.kill().unwrap();
        self.0.wait().unwrap();
    }
    fn told_to_end(self) -> ExitStatus {
        self.told(libc::SIGTERM)
    }
    fn told(mut self, signal: i32) -> ExitStatus {
        process::signal(self.pid(), signal).unwrap();
        self.waited(SOON)
    }
    fn waited(&mut self, most: Duration) -> ExitStatus {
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
fn installed() -> Rig {
    let rig = Rig::new();
    rig.play(json!({ "core": "serves" }));
    rig.install(&rig.package("one"));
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
fn end(rig: &Rig) {
    process::signal(rig.core(), libc::SIGTERM).unwrap();
    rig.wait_until("it ends", || rig.running("serve").is_empty());
}
fn answers(rig: &Rig) -> bool {
    sock::connect(&places::run_v2(&rig.run).join(places::CORE_SOCKET)).is_ok()
}

// ---- what is stored

/// What the core's store says. A copy is read: whoever opens the store itself has changed it.
struct Seen {
    mark: Mark,
    starts: BTreeMap<u64, Value>,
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
    Seen { mark: Mark { epoch, revision: found.revision }, starts: rows("starts").map(|(key, row)| (key.parse().unwrap(), row)).collect() }
}

// ---- programs

/// A core for a moment, which the test plays while there is no other one.
struct Played<'a> {
    rig: &'a Rig,
    link: Framed,
    its: Attached,
}
/// It says that it was here, and goes on for longer than any test, but not for ever.
const LONG: &str = r#"echo "$0" >> "$1/ran"; for n in $(seq 170); do sleep 1; done"#;
const SHORT: &str = r#"echo "$0" >> "$1/ran""#;

impl<'a> Played<'a> {
    fn new(rig: &'a Rig) -> Self {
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
    fn stores(&mut self, rows: &[(&'static str, Value, Option<Value>)]) {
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
        let argv = ["/bin/sh", "-c", script, &format!("child {child}"), self.rig.root.path().to_str().unwrap()].map(String::from).into();
        let launch = Launch { argv, env: vec!["PATH=/usr/bin:/bin".into()], cwd: "/".into(), label: String::new(), role: Role::Stdio, confinement: Confinement };
        self.says(&ToHolder::Spawn { key: key(child), launch });
        self.until(|said| matches!(said, ToCore::Child { key: its, record, .. } if its == key(child) && record.process != Process::Starting).then_some(()));
    }
    fn begins(&mut self, child: u64, script: &str) {
        self.writes_down(child);
        self.starts(child, script);
    }
    fn lets_go(&mut self, child: u64) {
        self.stores(&[("starts", json!(child), None), ("probe", json!(format!("child.{child}")), None)]);
        self.says(&ToHolder::Release { key: key(child) });
    }
    fn leaves(mut self, how: Leave) -> Option<[u8; 32]> {
        self.says(&ToHolder::Goodbye(how));
        self.until(|said| if let ToCore::Bye { secret } = said { Some(secret.copied()) } else { None })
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
/// Each one that ever ran, as often as it did.
fn ran(rig: &Rig) -> Vec<u64> {
    let mut all: Vec<u64> = fs::read_to_string(rig.root.path().join("ran")).unwrap_or_default().lines().map(|line| line.trim_start_matches("child ").parse().unwrap()).collect();
    all.sort_unstable();
    all
}
/// A core that serves, one holder, and these programs, which the core knows.
fn all_is_well(rig: &Rig, children: &[u64]) {
    rig.wait_until("a core serves", || rig.running("launch").is_empty() && rig.running("serve").len() == 1 && answers(rig));
    rig.holder();
    assert_eq!(running(rig), children.iter().copied().collect(), "{}", rig.log("holder.log"));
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
        let all: Vec<_> = rigs.into_iter().map(|(seed, rig)| scope.spawn(move || a_history(&rig, seed))).collect();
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
fn a_history(rig: &Rig, seed: u64) -> Sometimes {
    has_a_holder(rig);
    let (mut chance, mut seen_so_far) = (Chance(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15)), Sometimes::default());
    let holder = rig.holder();
    // (the holder goes if it has nothing for ten seconds)
    Played::new(rig).begins(1, LONG);

    let (mut next, mut has_run, mut held) = (2, BTreeSet::from([1]), BTreeSet::from([1]));
    let (mut copy, mut is_touched) = (None, false);
    let all_of = |rig: &Rig| files(rig).map(|file| fs::read(file).ok());
    for act in 0..30 {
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

/// From its first step to its goodbye. The next core finds one holder, and all that ran runs.
#[cfg(target_os = "linux")]
fn killed_at_any_step(has_holder: bool) {
    let rig = with_a_holder();
    let children: &[u64] = if has_holder { &[1, 2, 3] } else { &[] };
    if has_holder {
        let mut core = Played::new(&rig);
        children.iter().for_each(|child| core.begins(*child, LONG));
        core.leaves(Leave::Stay);
    }
    let holder = has_holder.then(|| rig.holder());
    for step in 0.. {
        if !has_holder {
            rig.kill(rig.holder());
        }
        assert!(step < 400, "it never comes to its end");
        rig.play(json!({ "core": "serves once" }));
        let program = rig.cores().program(places::CURRENT, places::CORE);
        let whole = crate::steps::kill_before(&mut rig.command(&program, &["serve", "--run", rig.run.to_str().unwrap()]), step);
        rig.play(json!({ "core": "serves" }));
        if has_holder {
            assert_eq!(running(&rig).len(), children.len(), "killed before step {step}");
        }
        rig.launch().unwrap_or_else(|why| panic!("killed before step {step}: {why}"));
        all_is_well(&rig, children);
        assert!(holder.is_none_or(|holder| rig.holder() == holder), "killed before step {step}: another holder");
        let known = seen(&rig).starts;
        assert!(known.keys().eq(children) && known.values().all(|row| row["how"].get("Runs").is_some()), "killed before step {step}: {known:?}");
        if whole.is_some() {
            println!("{step} steps");
            assert!(step > 30, "{step}");
            return;
        }
        end(&rig);
    }
}

// ---- (c) clean ends, and kills

/// Ten holders ([`HOLDERS`]), each with ten clean ends and two kills, half of them with a program. (After six kills in a row a holder gives up,
/// unless a core lasted a minute.)
fn no_core_comes_back_after_a_clean_end_and_one_does_after_each_kill() {
    std::thread::scope(|scope| {
        let rigs: Vec<_> = (0..HOLDERS).map(|n| (n, installed())).collect();
        let all: Vec<_> = rigs.into_iter().map(|(n, rig)| scope.spawn(move || clean_ends_and_kills(&rig, n % 2 == 0))).collect();
        all.into_iter().for_each(|one| one.join().unwrap());
    });
}
fn clean_ends_and_kills(rig: &Rig, has_child: bool) {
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
    for n in 0..10 {
        let core = Core::settled(rig);
        starts += 1;
        if n % 5 == 4 {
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
    // (one that was taken for a crash is started again after a second or two)
    std::thread::sleep(Duration::from_millis(2500));
    assert_eq!((rig.starts().len(), started_again()), (starts, 2), "{}", rig.log("holder.log"));
    assert!(rig.running("serve").is_empty() && rig.holder() == holder);
}

// ---- a holder that hangs, or is gone

/// The core serves, says so, starts none beside it, and finds it once it answers.
fn a_holder_that_hangs_isnt_an_empty_one() {
    let rig = with_a_holder();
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
    rig.wait_until("it says so", || rig.log("core.log").contains("no link to the session holder: it doesn't answer"));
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
    let rig = with_a_holder();
    let mut core = Played::new(&rig);
    core.begins(1, LONG);
    core.leaves(Leave::Stay);
    let (holder, starts) = (rig.holder(), rig.starts().len());
    let core = Core::settled(&rig);
    let told = |what: &str| rig.log("holder.log").matches(what).count();
    let attached = told("a core attached");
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

    // What the holder was told last counts, also if the core goes right after it. And who is awaited finds all.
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

    let mut core = Played::new(&rig);
    assert!(!core.its.holder.keeps_sessions);
    core.begins(2, LONG);
    let secret = core.leaves(Leave::Successor).unwrap();
    std::thread::sleep(Duration::from_secs(3));
    let core = Played::with(&rig, Some(&secret));
    assert_eq!(core.its.children.len(), 1);
    all_children(&rig, &[2]);
    // and one that never comes
    let begin = Instant::now();
    core.leaves(Leave::Successor).unwrap();
    all_children(&rig, &[]);
    assert!(begin.elapsed() > Duration::from_secs(15), "they waited for it: {:?}", begin.elapsed());
}

/// The core had no link when the setting changed, and none since.
fn a_holder_that_hears_of_it_only_with_the_goodbye_keeps_nothing() {
    let rig = with_a_holder();
    let mut core = Played::new(&rig);
    core.stores(&[("settings", json!("keep_sessions"), Some(json!({ "name": "keep_sessions", "value": false })))]);
    core.begins(1, LONG);
    core.leaves(Leave::Stay);
    let holder = rig.holder();
    process::signal(holder, libc::SIGSTOP).unwrap();
    let core = Core::new(&rig);
    rig.wait_until("it serves", || answers(&rig));
    assert_eq!(running(&rig), BTreeSet::from([1]));
    process::signal(core.pid(), libc::SIGTERM).unwrap();
    process::signal(holder, libc::SIGCONT).unwrap();
    assert!(core.told_to_end().success());
    all_children(&rig, &[]);
    assert_eq!((attachments(&rig), rig.holder()), (1, holder));
}

// ---- what a core costs, and what it has

/// Those of a holder that the core has started, too.
fn programs_may_open_as_many_files_as_before() {
    let rig = installed();
    rig.play(json!({ "core": "serves, and may open 777 files" }));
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

/// With a holder and a program, and nobody else: the question whether the holder is there every five seconds, and its answer. (That
/// neither is a turn of the core is proved in `holder::tests`.)
#[cfg(target_os = "linux")]
fn at_rest_nothing_wakes_a_core_but_its_ping() {
    const SECONDS: u64 = 20;
    let rig = with_a_holder();
    let mut core = Played::new(&rig);
    core.begins(1, LONG);
    core.leaves(Leave::Stay);
    let core = Core::settled(&rig);
    std::thread::sleep(Duration::from_secs(1));
    // (the test's own thread in that process isn't the core's: only its first one is counted)
    let slept = || {
        let status = fs::read_to_string(format!("/proc/{0}/task/{0}/status", core.pid())).unwrap();
        status.lines().find_map(|line| line.strip_prefix("voluntary_ctxt_switches:")).unwrap().trim().parse::<u64>().unwrap()
    };
    let (before, stored) = (slept(), files(&rig).map(|file| fs::read(file).ok()));
    std::thread::sleep(Duration::from_secs(SECONDS));
    let wakes = slept() - before;
    println!("{wakes} wakes in {SECONDS} s");
    assert!((1..=2 * (SECONDS / 5 + 1)).contains(&wakes), "{wakes}");
    assert!(stored == files(&rig).map(|file| fs::read(file).ok()), "nothing is stored");
}
