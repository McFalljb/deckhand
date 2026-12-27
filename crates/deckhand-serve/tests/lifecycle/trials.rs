//! A version that was just chosen gets its trial: the real core of two versions, one after the other, with the real session holder.
//! What goes wrong with the newer one, its own process does to it (`stand_in::serve`), or the test, which kills it.
//!
//! Whoever watches ([`watches`]) looks all the time at what is chosen and who serves. No test says itself that this changed only as
//! it may.

use std::{
    fs,
    io::{ErrorKind, Read},
    os::{
        fd::AsRawFd,
        unix::{
            fs::{MetadataExt, PermissionsExt},
            net::UnixStream,
        },
    },
    process::Stdio,
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

use deckhand_holder_wire::message::Leave;
use deckhand_os::{
    lock,
    places::{self, CHANCES, Choice, Trial},
    process, sock,
};
use deckhand_protocol::{
    error::{ErrorCode, Refusal},
    hello::Refused,
    message::CoreMessage,
    version::PROTOCOL,
};
use rustix::process::Pid;
use serde_json::{Value, json};

use crate::{
    core::{Core, LONG, Played, all_is_well, answers, end, installed, row},
    installs::damage,
    rig::{Rig, SOON},
};

pub const TESTS: &[(&str, fn())] = &[
    ("a_version_that_ends_leaves_the_one_before", || each_with_two(["ends", "serves without an account", "is killed"], leaves_the_one_before)),
    ("a_version_that_hangs_leaves_the_one_before", || one_with_two("hangs", leaves_the_one_before)),
    ("a_version_that_is_judged_and_hangs_leaves_the_one_before", || one_with_two("is judged, and hangs", leaves_the_one_before)),
    ("a_version_that_serves_and_hangs_leaves_the_one_before", || one_with_two("serves, and hangs", leaves_the_one_before)),
    ("a_version_that_failed_is_tried_again_only_if_the_user_says_so", a_version_that_failed_is_tried_again_only_if_the_user_says_so),
    ("a_version_that_works_stays_whatever_becomes_of_it_later", a_version_that_works_stays_whatever_becomes_of_it_later),
    ("a_core_that_ends_as_it_is_told_has_used_up_no_chance", || a_core_that_ends_as_it_is_told_has_used_up_no_chance(&[0, 10, 100])),
    ("one_that_cant_work_here_is_never_started", || is_never_started(json!("no such library"), [1, 2], "`check` fails (1): no such library")),
    ("one_that_stores_in_another_way_is_never_started", || is_never_started(json!({ "store": 2 }), [2, 2], "it stores things in another way")),
    ("one_that_cant_take_over_is_never_started", || is_never_started(json!({ "goes_on": false }), [2, 2], "it can't take the place of a core that runs")),
    ("one_that_cant_speak_with_the_holder_is_never_started", || is_never_started(json!({ "holder_wire": { "oldest": 900, "newest": 900 } }), [2, 2], "it can't speak with the session holder")),
    ("one_that_was_changed_is_never_started", || is_never_started(Value::Null, [2, 2], "was changed")),
    ("while_nobody_can_count_the_current_one_serves", while_nobody_can_count_the_current_one_serves),
    ("what_is_chosen_while_a_core_begins_is_seen_when_it_serves", what_is_chosen_while_a_core_begins_is_seen_when_it_serves),
    ("without_a_holder_it_is_tried_and_with_one_that_hangs_it_isnt", without_a_holder_it_is_tried_and_with_one_that_hangs_it_isnt),
    ("if_the_current_one_cant_start_the_one_on_trial_does_without_it", if_the_current_one_cant_start_the_one_on_trial_does_without_it),
    ("what_the_user_has_left_meanwhile_isnt_started", what_the_user_has_left_meanwhile_isnt_started),
    ("a_working_version_is_remembered_when_the_disk_recovers", a_working_version_is_remembered_when_the_disk_recovers),
    ("a_core_that_stood_still_didnt_hang", a_core_that_stood_still_didnt_hang),
    ("another_cores_answer_says_nothing_of_this_one", another_cores_answer_says_nothing_of_this_one),
    #[cfg(target_os = "linux")]
    ("a_holder_started_by_the_core_before_is_still_reaped", a_holder_started_by_the_core_before_is_still_reaped),
];
/// (It waits for as long as a version has to say whether it can work here.)
pub const LONG_ONES: &[(&str, fn())] = &[
    ("a_core_that_ends_as_it_is_told_at_any_moment_has_used_up_no_chance", || a_core_that_ends_as_it_is_told_has_used_up_no_chance(&[0, 1, 2, 5, 10, 20, 50, 100, 200, 500, 1000])),
    ("one_that_never_says_whether_it_can_work_here_is_never_started", || is_never_started(json!("waits"), [0, 0], "`check` takes longer than 10s")),
];

/// How long a new version may be silent, and has to go on, and how often it is asked, in milliseconds. (A good one is given
/// longer: a busy machine is no fault of its own.)
pub const SHORT: [u64; 3] = [1000, 3000, 150];
/// Whoever wants to see it on trial, or to do something meanwhile, has it wait for that (`serves when told`).
pub const PATIENT: [u64; 3] = [30_000, 300, 100];
/// It never comes to its minute in a test.
pub const LONG_TRIAL: [u64; 3] = [30_000, 600_000, 200];

/// How many files a core is given at its beginning, right after it has noted down how it was started. It has that raised for itself,
/// and not for the one that it becomes.
pub const FILES: u64 = 300;

// ---- who watches

/// The version that lets somebody in, by the kernel's word.
pub fn serves(rig: &Rig) -> Option<String> {
    let link = sock::connect(&places::run_v2(&rig.run).join(places::CORE_SOCKET)).ok()?;
    let runs = process::program(Pid::from_raw(deckhand_trust::peer_read_token(link.as_raw_fd()).0.pid)?)?;
    rig.versions().into_iter().find(|version| rig.cores().program(version, places::CORE).metadata().is_ok_and(|it| (it.dev(), it.ino()) == runs))
}
pub fn waits_for(rig: &Rig, version: &str) {
    rig.wait_until("that version serves", || serves(rig).as_deref() == Some(version));
}

/// Does it, and looks meanwhile. Nobody of the user's chooses anything in there, so only cores and launches may have changed the
/// choice: how often the one on trial was tried, or that it works.
pub fn watches<T>(rig: &Rig, what: impl FnOnce() -> T) -> T {
    let is_over = AtomicBool::new(false);
    struct Over<'a>(&'a AtomicBool);
    impl Drop for Over<'_> {
        fn drop(&mut self) {
            self.0.store(true, Ordering::Relaxed);
        }
    }
    let choice = || rig.cores().choice().unwrap().unwrap();
    std::thread::scope(|scope| {
        let over = Over(&is_over);
        let begins = choice();
        let looks = scope.spawn(|| {
            let mut last = begins;
            loop {
                let is_last = is_over.load(Ordering::Relaxed);
                let now = choice();
                now.check();
                assert!(may_follow(&last, &now), "{last:?}\n{now:?}");
                last = now;
                if is_last {
                    return;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
        });
        #[cfg(target_os = "linux")]
        let done = rig.never_two(what);
        #[cfg(not(target_os = "linux"))]
        let done = what();
        drop(over);
        looks.join().unwrap();
        done
    })
}
/// (Between two looks more than one core can have come and gone.)
fn may_follow(before: &Choice, after: &Choice) -> bool {
    let Some(Trial { version, .. }) = &before.trial else { return before == after };
    let works = Choice { current: version.clone(), previous: Some(before.current.clone()), turned_away: None, trial: None };
    let is_the_same = after.trial.as_ref().is_some_and(|trial| trial.version == *version) && Choice { trial: before.trial.clone(), ..after.clone() } == *before;
    is_the_same || *after == works
}

/// How each core was started: its version and its process.
pub fn starts(rig: &Rig) -> Vec<(String, i64)> {
    let versions = rig.versions();
    let version = |start: &Value| versions.iter().find(|version| start["program"].as_str().unwrap().contains(version.as_str())).unwrap().clone();
    rig.starts().iter().map(|start| (version(start), start["pid"].as_i64().unwrap())).collect()
}
pub fn some(version: &str) -> Option<String> {
    Some(version.to_owned())
}
pub fn tried(version: &str, tries: u8) -> Option<(String, u8)> {
    Some((version.to_owned(), tries))
}

/// The version `one` has served here, and has ended. It has a program. Then `two` was installed.
fn with_two() -> (Rig, String, String) {
    let rig = installed();
    rig.launch().unwrap();
    end(&rig);
    let one = rig.links()[0].clone().unwrap();
    let mut core = Played::new(&rig);
    core.begins(1, LONG);
    core.leaves(Leave::Stay);
    let two = rig.has(&["one", "two"]).remove(1);
    assert_eq!((rig.links(), rig.trial()), ([some(&one), None, None], tried(&two, 0)));
    (rig, one, two)
}
fn one_with_two<T>(it: T, test: impl Fn(T, &Rig, &str, &str)) {
    let (rig, one, two) = with_two();
    test(it, &rig, &one, &two);
}
fn each_with_two<T: Send, const N: usize>(all: [T; N], test: impl Fn(T, &Rig, &str, &str) + Sync) {
    each(all, |_| with_two(), test);
}
/// All at once, each with a place of its own. (Those aren't made on several threads: whoever forks while another one copies a program has
/// that open for a moment.)
pub fn each<T: Send, const N: usize>(all: [T; N], makes: impl Fn(&T) -> (Rig, String, String), test: impl Fn(T, &Rig, &str, &str) + Sync) {
    let (rigs, test) = (all.map(|it| (makes(&it), it)), &test);
    std::thread::scope(|scope| {
        let all = rigs.map(|((rig, one, two), it)| {
            scope.spawn(move || {
                test(it, &rig, &one, &two);
                rig
            })
        });
        all.into_iter().for_each(|one| drop(one.join().unwrap()));
    });
}

// ---- the tests themselves

/// Each fails in a way of its own, each time that it is started: before its first line, before anybody judges it, or later. Nobody but
/// the user's one launch asks for a core.
fn leaves_the_one_before(how: &str, rig: &Rig, one: &str, two: &str) {
    let is_killed = how == "is killed";
    rig.play(json!({ "cores": { two: if is_killed { "serves" } else { how } }, "trial": if is_killed { LONG_TRIAL } else { SHORT }, "files": FILES }));
    let launched = watches(rig, || {
        let launched = std::thread::scope(|scope| {
            let launch = scope.spawn(|| rig.launch());
            for n in 1..=CHANCES {
                if ["serves, and hangs", "is killed"].contains(&how) {
                    waits_for(rig, two);
                    // (somebody is connected to it when it ends)
                    let link = UnixStream::connect(places::run_v2(&rig.run).join(places::CORE_SOCKET));
                    assert_eq!(rig.trial(), tried(two, n), "{how}");
                    if is_killed {
                        rig.wait_until("launch saw it serving", || rig.running("launch").is_empty());
                        rig.kill(rig.core());
                    }
                    let (mut link, _) = (link.unwrap(), rig.wait_until("it ends", || rig.starts().len() > 1 + 2 * usize::from(n)));
                    let _ = link.set_read_timeout(Some(SOON)); // (macOS refuses that if the other end is gone, and then nobody waits)
                    let end = link.read(&mut [0; 1]);
                    assert!(end.as_ref().map_or_else(|e| e.kind() == ErrorKind::ConnectionReset, |count| *count == 0), "{how}: whoever was connected is let go of: {end:?}");
                }
            }
            launch.join().unwrap()
        });
        waits_for(rig, one);
        all_is_well(rig, &[1]);
        launched
    });
    assert_eq!((rig.links(), rig.trial()), ([some(one), None, None], tried(two, CHANCES)), "{how}");
    // one process each time, which was the current core before it was the other one
    let order = starts(rig);
    assert_eq!(order.iter().map(|(version, _)| &**version).collect::<Vec<_>>(), [one, one, two, one, two, one], "{how}");
    assert!(order[1].1 == order[2].1 && order[3].1 == order[4].1 && order[5].1 == i64::from(rig.core().as_raw_nonzero().get()), "{how}: {order:?}");
    let launched = launched.unwrap_or_else(|why| panic!("{how}: {why}"));
    let last = launched.lines().last().unwrap();
    let is_there_soon = how.starts_with("serves, ") || is_killed;
    let sentence = if is_there_soon { format!("version {two} is on trial: it becomes the current one") } else { format!("version {two} didn't work here, so {one} serves") };
    assert!(last.contains(&sentence), "{how}: {launched}");
    // nothing of a core is left in the next one but its lock and its link, and it is as if somebody had launched it
    let all = rig.starts();
    all[2..].iter().for_each(|start| is_as_launched(how, &all[1], start));
}
pub fn is_as_launched(how: &str, launched: &Value, start: &Value) {
    let plain = |start: &Value| ["folder", "ignored", "leads", "run", "environment"].map(|what| start[what].clone());
    let goes_on = start["goes_on"] == json!(true);
    assert_eq!(start["open"], if goes_on { json!([0, 1, 2, 3, 4]) } else { json!([0, 1, 2]) }, "{how}: {start}");
    assert_eq!(plain(start), plain(launched), "{how}");
    assert_eq!(start["files"], if goes_on { json!(FILES) } else { launched["files"].clone() }, "{how}: as many as the one before it was given");
}

/// Whatever becomes of the current one meanwhile, and no install changes that. What the other one has stored by then is kept, unread.
fn a_version_that_failed_is_tried_again_only_if_the_user_says_so() {
    let (rig, one, two) = with_two();
    let mut core = Played::new(&rig);
    let later = [("a_table_of_later", "x"), ("settings", "a_setting_of_later")];
    core.stores(&later.map(|(table, key)| (table, json!(key), Some(json!("of a later version")))));
    core.leaves(Leave::Stay);
    rig.play(json!({ "cores": { &two: "serves without an account" } }));
    rig.launch().unwrap();
    watches(&rig, || {
        let before = rig.core();
        // (nor by somebody who has decided on it before that, and starts it only now)
        let mut late = rig.command(&rig.cores().program(&two, places::CORE), &["serve", "--run", rig.run.to_str().unwrap()]);
        let mut late = late.stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
        rig.wait_until("it is over", || late.try_wait().unwrap().is_some());
        assert_eq!((late.wait().unwrap().success(), rig.core()), (false, before));
        rig.kill(before);
        rig.wait_until("the holder starts one", || rig.running("serve").first().is_some_and(|core| *core != before));
        all_is_well(&rig, &[1]);
        assert_eq!(serves(&rig), some(&one));
    });
    let two_again = rig.package("two");
    let done = rig.ask(&two_again, &["install"]);
    let note = String::from_utf8(done.stderr).unwrap();
    assert!(done.status.success() && note.contains(&format!("{one} stays the current one, since {two} didn't work here")), "{note}");
    assert_eq!((rig.links(), rig.trial()), ([some(&one), None, None], tried(&two, CHANCES)));
    end(&rig);
    for (table, key) in later {
        assert_eq!(row(&rig, table, key), Some(json!("of a later version")), "{table}");
    }

    // the user tries it once more
    rig.play(json!({ "cores": {} }));
    assert_eq!(rig.use_previous().unwrap(), two);
    rig.launch().unwrap();
    assert_eq!(serves(&rig), some(&two));
}

/// After its trial it is a version like any other: the holder starts it again, and nobody goes back. From the first core's beginning
/// on until then nobody else could have had the lock.
fn a_version_that_works_stays_whatever_becomes_of_it_later() {
    let (rig, one, two) = with_two();
    rig.play(json!({ "trial": PATIENT }));
    let stays = || assert_eq!((rig.links(), rig.trial()), ([some(&two), some(&one), None], None));
    watches(&rig, || {
        let is_free = || lock::take(&places::data_v2(&rig.data), Instant::now()).unwrap().is_some();
        let _core = Core::new(&rig);
        rig.wait_until("the core has its lock", || !is_free());
        let before = rig.core();
        while rig.trial().is_some() {
            assert!(!is_free(), "somebody else could have become the core");
        }
        assert_eq!((rig.core(), serves(&rig)), (before, some(&two)), "it is the same process");
        stays();
        for _ in 0..=CHANCES {
            let before = rig.core();
            rig.kill(before);
            rig.wait_until("the holder starts one", || rig.running("serve").first().is_some_and(|core| *core != before));
            all_is_well(&rig, &[1]);
        }
    });
    // the user's window installs it at each start
    rig.install(&rig.package("two"));
    stays();
    end(&rig);
}

/// The user opens Deckhand and closes it at once, again and again, before anybody could know whether it works: at whatever moment, from
/// when it is counted until it serves and longer.
fn a_core_that_ends_as_it_is_told_has_used_up_no_chance(waits: &[u64]) {
    let (rig, one, two) = with_two();
    rig.play(json!({ "trial": LONG_TRIAL }));
    for wait in waits.iter().copied() {
        assert_eq!((rig.links(), rig.trial()), ([some(&one), None, None], tried(&two, 0)), "{wait}");
        let core = Core::new(&rig);
        rig.wait_until("it is counted", || rig.trial() == tried(&two, 1));
        std::thread::sleep(Duration::from_millis(wait));
        let status = core.told_to_end();
        assert!(status.success() && !answers(&rig), "{wait}: {status}");
    }
    // the last chance is as good as the first one
    let kill = |core: Core| drop(core);
    let core = Core::new(&rig);
    waits_for(&rig, &two);
    kill(core);
    rig.wait_until("the holder starts one", || rig.trial() == tried(&two, 2));
    waits_for(&rig, &two);
    end(&rig);
    assert_eq!(rig.trial(), tried(&two, 1));
    // and while it runs on that one, the user can turn away from it
    rig.launch().unwrap();
    assert_eq!((serves(&rig), rig.trial()), (some(&two), tried(&two, 2)));
    assert!(rig.use_previous_from(&["--from", &one]).is_ok_and(|version| version == two), "it is tried again");
    rig.use_previous_from(&["--from", &two]).unwrap();
    end(&rig);
    assert_eq!((rig.links(), rig.trial()), ([some(&one), None, some(&two)], tried(&two, 2)));
}

/// What it says of itself, or that it doesn't say it, and how often it counts as tried after one start and after the next.
fn is_never_started(check: Value, tries: [u8; 2], sentence: &str) {
    let (rig, one, two) = with_two();
    if check.is_null() {
        damage(&rig, &two);
    }
    rig.play(json!({ "checks": { &two: check } }));
    for tries in tries {
        let said = watches(&rig, || rig.launch().unwrap());
        assert_eq!((serves(&rig).as_deref(), rig.links(), rig.trial()), (Some(&*one), [some(&one), None, None], tried(&two, tries)), "{sentence}: {said}");
        let last = if tries == CHANCES { format!("version {two} didn't work here, so {one} serves") } else { format!("version {two} is on trial, but {one} serves this time") };
        assert!(said.lines().last().unwrap().contains(&last), "{sentence}: {said}");
        all_is_well(&rig, &[1]);
        end(&rig);
    }
    let log = rig.log("core.log");
    let why = log.lines().filter(|line| line.contains(&two)).collect::<Vec<_>>();
    assert!(why.len() == if tries[0] == CHANCES { 1 } else { 2 } && why.iter().all(|line| line.contains(sentence)), "one line each time, {sentence}: {log}");
    assert!(starts(&rig).iter().all(|(version, _)| *version == one), "{sentence}");
}

/// It says why, once, and nobody starts it again and again.
fn while_nobody_can_count_the_current_one_serves() {
    let (rig, one, two) = with_two();
    let install = lock::take(rig.cores().folder(), Instant::now()).unwrap().unwrap();
    let said = rig.launch().unwrap();
    all_is_well(&rig, &[1]);
    assert_eq!((serves(&rig), rig.trial(), rig.starts().len()), (some(&one), tried(&two, 0), 2));
    assert!(said.contains(&format!("version {two} is on trial, but {one} serves this time. More: ")), "{said}");
    assert_eq!(rig.log("core.log").matches("another install is still at it").count(), 1, "{}", rig.log("core.log"));
    // (with two names in turn the holder would count anew each time, and never give up)
    let named = || rig.log("holder.log").lines().filter(|line| line.contains("this is started")).map(|line| line.contains(&two)).collect::<Vec<_>>();
    rig.wait_until("the holder watches again", || named().len() == 3);
    assert_eq!(named(), [false, true, true], "{}", rig.log("holder.log"));
    end(&rig);
    drop(install);
    rig.play(json!({ "trial": PATIENT }));
    watches(&rig, || {
        rig.launch().unwrap();
        rig.wait_until("it is known that it works", || rig.trial().is_none());
        all_is_well(&rig, &[1]);
    });
}

/// It has asked one version what it is, and nobody could tell it anything meanwhile. It was repaired, too: so it has a new folder of the same
/// name, and from then on nobody can tell any more from its program which version it is. (The one that is chosen then is there already:
/// whoever copies one now may be too late.)
fn what_is_chosen_while_a_core_begins_is_seen_when_it_serves() {
    let (rig, one, two) = with_two();
    let (three, packages) = (rig.install(&rig.package("three")), ["one", "two"].map(|name| rig.package(name)));
    rig.play(json!({ "checks": { &three: "waits" }, "trial": LONG_TRIAL }));
    let _core = Core::new(&rig);
    rig.wait_until("its check runs", || rig.processes().iter().any(|(_, arguments)| arguments.ends_with(" check")));
    if cfg!(target_os = "linux") {
        damage(&rig, &one);
        assert_eq!((rig.install(&packages[0]), rig.trial()), (one, tried(&three, 0)));
    }
    rig.install(&packages[1]);
    fs::write(rig.data.join("go-on"), "").unwrap();
    waits_for(&rig, &two);
    assert_eq!((rig.trial(), rig.starts().len()), (tried(&two, 1), 3));
    all_is_well(&rig, &[1]);
    assert!(!rig.log("holder.log").contains("(deleted)"), "nobody could start that: {}", rig.log("holder.log"));
}

/// If there is none and none can be started, that may be what the new version mends.
fn without_a_holder_it_is_tried_and_with_one_that_hangs_it_isnt() {
    let rig = Rig::new();
    rig.play(json!({ "core": "serves", "holder": "ends", "trial": PATIENT }));
    let one = rig.install(&rig.package_with_no_holder());
    let two = rig.install(&rig.package("two"));
    rig.launch().unwrap();
    rig.wait_until("it is known that it works", || rig.trial().is_none());
    assert_eq!((serves(&rig), rig.links()), (some(&two), [some(&two), some(&one), None]));
    assert!(rig.log("core.log").contains("there is no session holder that could watch over the next core"), "{}", rig.log("core.log"));
    let holder = fs::canonicalize(rig.starts().last().unwrap()["program"].as_str().unwrap()).unwrap().with_file_name(places::HOLDER);
    assert!(rig.processes().iter().any(|(_, arguments)| arguments.contains(holder.to_str().unwrap())), "the new one has started its own: {:?}", rig.processes());

    let (rig, one, two) = with_two();
    let holder = rig.holder();
    rig.waits(json!({ "holder": 300 }));
    process::signal(holder, libc::SIGSTOP).unwrap();
    let said = rig.launch_within(deckhand_serve::launch::LIMIT).unwrap();
    assert_eq!((serves(&rig), rig.trial()), (some(&one), tried(&two, 0)), "{said}");
    process::signal(holder, libc::SIGCONT).unwrap();
    all_is_well(&rig, &[1]);
}

/// The current core ends each time. While `launch` asks the other one what it is, the user goes back from that.
fn what_the_user_has_left_meanwhile_isnt_started() {
    let (rig, one, two) = with_two();
    rig.play(json!({ "cores": { &one: "ends" }, "checks": { &two: "waits" } }));
    let why = std::thread::scope(|scope| {
        let launch = scope.spawn(|| rig.launch());
        rig.wait_until("its check runs", || rig.processes().iter().any(|(_, arguments)| arguments.ends_with(" check")));
        assert_eq!(rig.use_previous().unwrap(), one);
        fs::write(rig.data.join("go-on"), "").unwrap();
        launch.join().unwrap().unwrap_err()
    });
    assert!(why.contains("something else was chosen just now") && starts(&rig).iter().all(|(version, _)| *version == one), "{why}");
}

/// But not as long as it can, and not if the current one couldn't go on after it.
fn if_the_current_one_cant_start_the_one_on_trial_does_without_it() {
    let all = ["it ends", "it is damaged", "it ends, and couldn't go on", "it ends twice"];
    each_with_two(all, |what, rig, one, two| {
        // (it has been started once before)
        let how = if what == "it ends twice" { "ends until start 4" } else { "ends" };
        rig.play(json!({ "cores": { one: how, two: "serves when told" }, "trial": PATIENT, "checks": if what.contains("go on") { json!({ two: { "store": 2 } }) } else { json!({}) } }));
        if what == "it is damaged" {
            damage(rig, one);
        }
        let comes = !what.contains("go on");
        let launched = std::thread::scope(|scope| {
            let launch = scope.spawn(|| rig.ask(&std::env::current_exe().unwrap(), &["launch"]));
            if comes {
                rig.wait_until("it is counted", || rig.trial() == tried(two, 1));
                fs::write(rig.data.join("go-on"), "").unwrap();
            }
            launch.join().unwrap()
        });
        let said = String::from_utf8([launched.stdout, launched.stderr].concat()).unwrap();
        let order = starts(rig)[1..].iter().map(|(version, _)| version.clone()).collect::<Vec<_>>();
        let last = rig.starts().last().unwrap()["goes_on"] == json!(true);
        let (wanted, sentence, goes_on) = match what {
            "it ends" => (vec![one, one, one, two], "is started without it", false),
            "it is damaged" => (vec![two], "is started without it", false),
            "it ends twice" => (vec![one, one, one, two], "is on trial: it becomes the current one", true),
            _ => (vec![one, one, one], "couldn't read what it stores", false),
        };
        assert!(order == wanted && last == goes_on && said.contains(sentence), "{what}: {order:?} {said}");
        assert_eq!((launched.status.success(), wanted.contains(&two)), (comes, comes), "{what}: {said}");
        if !comes {
            return assert_eq!((rig.links(), rig.trial()), ([some(one), None, None], tried(two, 0)), "{what}");
        }
        rig.wait_until("it is known that it works", || rig.trial().is_none());
        all_is_well(rig, &[1]);
        assert_eq!((serves(rig).as_deref(), rig.links()), (Some(two), [some(two), some(one), None]), "{what}");
    });
}

/// It goes on, and what nobody could write down is written then.
fn a_working_version_is_remembered_when_the_disk_recovers() {
    let (rig, _, two) = with_two();
    rig.play(json!({ "cores": { &two: "serves when told" }, "trial": PATIENT }));
    let folder = rig.cores().folder().to_owned();
    std::thread::scope(|scope| {
        let launch = scope.spawn(|| rig.launch().unwrap());
        rig.wait_for_starts(3);
        assert_eq!(rig.trial(), tried(&two, 1));
        fs::set_permissions(&folder, PermissionsExt::from_mode(0o500)).unwrap();
        fs::write(rig.data.join("go-on"), "").unwrap();
        launch.join().unwrap();
    });
    rig.wait_until("it has tried it twice", || rig.log("core.log").matches("works, but that can't be written down yet").count() >= 2);
    assert_eq!(rig.trial(), tried(&two, 1));
    fs::set_permissions(&folder, PermissionsExt::from_mode(0o700)).unwrap();
    rig.wait_until("it is written down", || rig.trial().is_none());
    all_is_well(&rig, &[1]);
    assert_eq!((serves(&rig), rig.starts().len()), (some(&two), 3));
}

/// For longer than it may be silent. As a machine that sleeps, or a virtual one that its host has stopped.
fn a_core_that_stood_still_didnt_hang() {
    let (rig, _, two) = with_two();
    rig.play(json!({ "cores": { &two: "serves, and stands still" }, "trial": [SHORT[0], 700, SHORT[2]] }));
    watches(&rig, || {
        std::thread::scope(|scope| {
            let launch = scope.spawn(|| rig.launch().unwrap());
            rig.wait_until("it stands still", || rig.data.join("stands-still").exists());
            let core = rig.core();
            assert_eq!(rig.trial(), tried(&two, 1), "nobody knows yet");
            std::thread::sleep(Duration::from_millis(SHORT[0] + 200));
            rig.wait_until("it is known that it works", || {
                // (again and again: it writes that down a moment before it is so)
                process::signal(core, libc::SIGCONT).unwrap();
                rig.trial().is_none()
            });
            assert_eq!((rig.core(), serves(&rig)), (core, some(&two)));
            launch.join().unwrap();
        });
    });
}

/// Cores of several data folders can have one runtime folder. This one hangs before it listens, and another one says no to all
/// that it is asked, as to every program that it doesn't know. The holder is a new one, and has heard of this version only from the
/// core before it. So that one waited until the holder watched.
fn another_cores_answer_says_nothing_of_this_one() {
    let (rig, _, two) = with_two();
    rig.play(json!({ "cores": { &two: "is judged when told, and hangs" }, "trial": SHORT }));
    rig.kill(rig.holder());
    let mut core = Core::new(&rig);
    rig.wait_until("it is counted", || rig.trial() == tried(&two, 1));
    let holder = rig.holder();
    // (which would start the next one)
    process::signal(holder, libc::SIGSTOP).unwrap();
    let other = sock::listen(&places::run_v2(&rig.run).join(places::CORE_SOCKET)).unwrap();
    let mut no = serde_json::to_vec(&CoreMessage::Refused(Refused { protocol: PROTOCOL, refusal: Refusal::new(ErrorCode::UnknownToken, "Not here.") })).unwrap();
    no.push(b'\n');
    fs::write(rig.data.join("go-on"), "").unwrap();
    let mut asked = vec![];
    rig.wait_until("it is ended", || {
        // (whoever has seen whose answer it would be is gone by then)
        asked.extend(sock::accept(&other).ok().inspect(|link| drop(sock::send(link, &no, &[]))));
        rig.running("serve").is_empty()
    });
    assert_eq!((core.waited(SOON).code(), rig.trial()), (Some(1), tried(&two, 1)), "{}", rig.log("core.log"));
    // (macOS doesn't show whoever has hung up before they were let in)
    assert!(!asked.is_empty() || cfg!(target_os = "macos"), "it asks there");
    assert!(rig.log("core.log").contains("hasn't answered for 1s, so it is ended"), "{}", rig.log("core.log"));
    drop(other);
    process::signal(holder, libc::SIGCONT).unwrap();
    rig.wait_until("the holder starts the next one", || rig.trial() == tried(&two, 2));
}

/// It is a child of the same process, whatever program that is by now.
#[cfg(target_os = "linux")]
fn a_holder_started_by_the_core_before_is_still_reaped() {
    let rig = installed();
    let two = rig.install(&rig.package("two"));
    rig.play(json!({ "trial": LONG_TRIAL }));
    rig.launch().unwrap();
    waits_for(&rig, &two);
    let (holder, core) = (rig.holder(), rig.core());
    let status = format!("/proc/{holder}/status");
    let before = fs::read_to_string(&status).unwrap();
    assert!(before.lines().any(|line| line.strip_prefix("PPid:").is_some_and(|parent| parent.trim() == core.to_string())), "the core has started it: {before}");
    rig.kill(holder);
    rig.wait_until("there is another one", || rig.running("hold").iter().any(|other| *other != holder));
    rig.wait_until("the first one is reaped", || !fs::exists(&status).unwrap());
    assert_eq!((rig.core(), serves(&rig)), (core, some(&two)));
}

/// Before a step of the current core, until the other one serves and has ended. `tries`: how often that was tried before. The first chance has
/// every other step and the last one those between them, in two halves each, since each of these rounds starts five programs or more. `skips`:
/// that half. `None`: one step of every other kind, with the others at the other chance.
#[cfg(target_os = "linux")]
pub fn killed_at_any_step_on_trial(tries: u8, skips: Option<usize>) {
    let (rig, one, two) = with_two();
    let program = rig.cores().program(places::CURRENT, places::CORE);
    let choice = |tries| Choice { current: one.clone(), previous: None, turned_away: None, trial: Some(Trial { version: two.clone(), tries }) };
    // (whether it was counted, and all of its steps if it came to its end)
    let killed_before = |step| {
        crate::steps::was_tried(&rig, tries);
        rig.play(json!({ "cores": { &two: "serves once" }, "trial": LONG_TRIAL }));
        let whole = crate::steps::kill_before(&mut rig.command(&program, &["serve", "--run", rig.run.to_str().unwrap()]), step, false);
        rig.play(json!({ "cores": {} }));
        let now = rig.cores().choice().unwrap().unwrap();
        assert!([choice(tries), choice(tries + 1)].contains(&now), "killed before step {step}: {now:?}");
        let is_counted = now == choice(tries + 1);
        // whoever starts a core has one that works: the other one as long as it has a chance, and then the current one
        rig.launch().unwrap_or_else(|why| panic!("killed before step {step}: {why}"));
        rig.wait_until("a core serves", || rig.running("launch").is_empty() && rig.running("serve").len() == 1 && answers(&rig));
        let wanted = if tries + u8::from(is_counted) < CHANCES { &two } else { &one };
        assert_eq!(serves(&rig).as_ref(), Some(wanted), "killed before step {step}");
        rig.holder();
        end(&rig);
        assert!(whole.is_none() || !is_counted, "it has ended as it was told to");
        (is_counted, whole)
    };
    let all: Vec<_> = match skips {
        Some(skips) => (usize::from(tries) + skips..400).step_by(4).map(killed_before).take_while(|(_, whole)| whole.is_none()).collect(),
        None => {
            let steps = killed_before(usize::MAX).1.unwrap();
            // (it is counted under another name first. Not every start has as many steps before that: so well before it)
            let uncounted = steps.iter().position(crate::steps::is_rename).unwrap() / 2;
            crate::steps::one_of_each(&steps).into_iter().skip(tries.into()).step_by(2).chain([uncounted]).map(killed_before).collect()
        }
    };
    let (kills, counted, least) = (all.len(), all.iter().filter(|(is_counted, _)| *is_counted).count(), if skips.is_some() { 6 } else { 1 });
    println!("states: {kills} kills from {tries} tries on, {counted} after it was counted");
    assert!(counted >= least && kills - counted >= least && kills < 90, "{kills} {counted}");
    assert_eq!(crate::core::ran(&rig), [1]);
}
