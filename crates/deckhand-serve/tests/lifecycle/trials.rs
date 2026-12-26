//! A version that was just chosen, and doesn't work: the real core of two versions, one after the other, with the real session
//! holder. What goes wrong with the newer one is done to it by its own process (`stand_in::serve_really`).
//!
//! Whoever watches ([`watches`]) looks all the time at what is chosen and who serves. No test says itself that this changed only as
//! it may.

use std::{
    fs,
    io::{ErrorKind, Read},
    os::{
        fd::AsRawFd,
        unix::{fs::MetadataExt, net::UnixStream},
    },
    process::Stdio,
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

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
    core::{Core, LONG, Played, all_is_well, answers, end, installed, ran, row},
    installs::{said, small},
    rig::{Rig, SOON},
};

pub const TESTS: &[(&str, fn())] = &[
    ("a_version_that_doesnt_work_gives_way_to_the_one_before", a_version_that_doesnt_work_gives_way_to_the_one_before),
    ("a_version_that_works_stays_whatever_becomes_of_it_later", a_version_that_works_stays_whatever_becomes_of_it_later),
    ("a_core_that_ends_as_it_is_told_has_used_up_no_chance", a_core_that_ends_as_it_is_told_has_used_up_no_chance),
    ("while_an_install_is_at_work_nothing_is_counted", while_an_install_is_at_work_nothing_is_counted),
    ("a_core_that_stood_still_didnt_hang", a_core_that_stood_still_didnt_hang),
    ("another_cores_answer_says_nothing_of_this_one", another_cores_answer_says_nothing_of_this_one),
    ("with_no_whole_version_before_it_there_is_no_way_back", with_no_whole_version_before_it_there_is_no_way_back),
];

/// How long a new version may be silent, and has to go on, and how often it is asked, in milliseconds. (A good one is given
/// longer: a busy machine is no fault of its own.)
const SHORT: [u64; 3] = [3000, 3000, 200];
const PATIENT: [u64; 3] = [30_000, 3000, 200];

/// How many files a core may open at its beginning. It has that raised for itself, and not for the next one.
const FILES: u64 = 300;

// ---- who watches

/// The version that lets somebody in, by the kernel's word.
fn serves(rig: &Rig) -> Option<String> {
    let link = sock::connect(&places::run_v2(&rig.run).join(places::CORE_SOCKET)).ok()?;
    let runs = process::program(Pid::from_raw(deckhand_trust::peer_read_token(link.as_raw_fd()).0.pid)?)?;
    rig.versions().into_iter().find(|version| rig.cores().program(version, places::CORE).metadata().is_ok_and(|it| (it.dev(), it.ino()) == runs))
}

/// Does it, and looks meanwhile. Nobody of the user's chooses anything in there, so only a core may have changed the choice: its own trial, or back
/// from a version that had its chances to the one before it.
fn watches<T>(rig: &Rig, what: impl FnOnce() -> T) -> T {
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
                    return last;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
        });
        #[cfg(target_os = "linux")]
        let done = rig.never_two(what);
        #[cfg(not(target_os = "linux"))]
        let done = what();
        drop(over);
        let last = looks.join().unwrap();
        assert_eq!(serves(rig), Some(last.current), "at rest what is chosen serves");
        done
    })
}
/// (Between two looks more than one core can have come and gone.)
fn may_follow(before: &Choice, after: &Choice) -> bool {
    let is_the_same = before.current == after.current && before.previous == after.previous && before.turned_away == after.turned_away;
    let version = Some(before.current.clone());
    let failed = Trial { version: before.current.clone(), tries: CHANCES };
    let went_back = Choice { current: before.previous.clone().unwrap_or_default(), previous: version.clone(), turned_away: version, trial: Some(failed) };
    before == after || before.is_on_trial() && (is_the_same && (after.trial.is_none() || after.is_on_trial()) || *after == went_back)
}

/// How each core was started: its version and its process.
fn starts(rig: &Rig) -> Vec<(String, i64)> {
    let versions = rig.versions();
    let version = |start: &Value| versions.iter().find(|version| start["program"].as_str().unwrap().contains(version.as_str())).unwrap().clone();
    rig.starts().iter().map(|start| (version(start), start["pid"].as_i64().unwrap())).collect()
}

/// The version `one` has served here, and has ended. It has a program, and a store in which something is that only a later version
/// knows. Then `two` was installed.
fn with_two() -> (Rig, String, String) {
    let rig = installed();
    rig.launch().unwrap();
    end(&rig);
    let one = rig.links()[0].clone().unwrap();
    let mut core = Played::new(&rig);
    core.begins(1, LONG);
    core.stores(&LATER.map(|(table, key)| (table, json!(key), Some(json!({ "of": "a later version" })))));
    core.leaves(deckhand_holder_wire::message::Leave::Stay);
    let two = rig.install(&rig.package("two"));
    assert_eq!((rig.links(), rig.trial()), ([Some(two.clone()), Some(one.clone()), None], Some((two.clone(), 0))));
    (rig, one, two)
}
const LATER: [(&str, &str); 2] = [("a_table_of_later", "x"), ("settings", "a_setting_of_later")];
fn has_what_is_later(rig: &Rig) {
    for (table, key) in LATER {
        assert_eq!(row(rig, table, key), Some(json!({ "of": "a later version" })), "{table}");
    }
}

// ---- the tests themselves

/// Each fails in a way of its own, each time that it is started. Nobody but the user's one launch asks for a core.
fn a_version_that_doesnt_work_gives_way_to_the_one_before() {
    // and whether it is still the same process then
    let all = [("serves without an account", true), ("serves until it is counted", false), ("serves until it is counted, and hangs", true), ("serves, and hangs", true), ("serves for 1500 ms", false)];
    // (not on several threads: whoever forks while another one copies a program has that open for a moment)
    let rigs: Vec<_> = all.map(|it| (it, with_two())).into();
    std::thread::scope(|scope| {
        let all: Vec<_> = rigs.into_iter().map(|((how, is_the_same), (rig, one, two))| scope.spawn(move || gives_way(&rig, &one, &two, how, is_the_same))).collect();
        all.into_iter().for_each(|one| one.join().unwrap());
    });
}
fn gives_way(rig: &Rig, one: &str, two: &str, how: &str, is_the_same: bool) {
    let holder = rig.holder();
    rig.play(json!({ "cores": { two: how }, "trial": SHORT, "files": FILES }));
    let begin = Instant::now();
    let mut link = None;
    let launched = watches(rig, || {
        let launched = rig.launch();
        // (somebody is connected to the one that hangs)
        link = (serves(rig).as_deref() == Some(two)).then(|| UnixStream::connect(places::run_v2(&rig.run).join(places::CORE_SOCKET)).unwrap());
        rig.wait_until("the one before serves again", || serves(rig).as_deref() == Some(one));
        all_is_well(rig, &[1]);
        launched
    });
    println!("{how}: {:?}, {launched:?}", begin.elapsed());
    let some = |version: &str| Some(version.to_owned());
    let failed = ([some(one), some(two), some(two)], Some((some(two).unwrap(), CHANCES)));
    assert_eq!((rig.links(), rig.trial()), failed, "{how}");
    assert!(launched.unwrap().contains("the core of version"), "{how}");
    // (one that is started beside another ends at once)
    let mut order = starts(rig);
    let tries = order.iter().filter(|(version, _)| version == two).count();
    let (pid, first) = (i64::from(rig.core().as_raw_nonzero().get()), order[1].1);
    order.dedup_by(|a, b| a.0 == b.0);
    assert_eq!((order.iter().map(|(version, _)| &**version).collect::<Vec<_>>(), pid == first), (vec![one, two, one], is_the_same), "{how}");
    assert!(tries > usize::from(CHANCES), "{how}: {tries}");
    // nothing of the old program's is left in the new one, and it is as if somebody had launched it
    let (all, plain) = (rig.starts(), |start: &Value| ["folder", "open", "ignored", "leads", "run"].map(|what| start[what].clone()));
    let its = all.iter().rfind(|start| start["pid"] == json!(pid)).unwrap();
    assert_eq!(plain(its), plain(&all[1]), "{how}");
    assert_eq!((&its["open"], &its["folder"], &its["files"]), (&json!([0, 1, 2]), &json!("/"), &json!(FILES)), "{how}");
    assert!(its["environment"] == all[1]["environment"] || how.contains("account"), "{how}: {}", its["environment"]);
    if let Some(link) = &mut link {
        let _ = link.set_read_timeout(Some(SOON)); // (macOS refuses that if the other end is gone, and then nobody waits)
        let end = link.read(&mut [0; 1]);
        assert!(end.as_ref().map_or_else(|e| e.kind() == ErrorKind::ConnectionReset, |count| *count == 0), "{how}: whoever was connected is let go of: {end:?}");
    }

    // it isn't on trial: whatever becomes of it, it serves, and no install brings the other one back
    watches(rig, || {
        let before = rig.core();
        // (nor somebody who had looked which one is current before that, and starts it only now)
        let mut late = rig.command(&rig.cores().program(two, places::CORE), &["serve", "--run", rig.run.to_str().unwrap()]);
        let mut late = late.stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
        rig.wait_until("it finds the other one", || late.try_wait().unwrap().is_some());
        assert_eq!((late.wait().unwrap().code(), rig.core()), (Some(lock::THERE_IS_ONE.into()), before), "{how}");
        rig.kill(before);
        rig.wait_until("the holder starts one", || rig.running("serve").first().is_some_and(|core| *core != before));
        all_is_well(rig, &[1]);
    });
    let done = rig.ask(&rig.root.path().join("package two").join(rig.cores().program("", places::CORE).strip_prefix(rig.cores().folder()).unwrap()), &["install"]);
    let note = String::from_utf8(done.stderr).unwrap();
    assert!(done.status.success() && note.contains(&format!("{one} stays the current one, since {two} didn't work here")), "{note}");
    assert_eq!((rig.links(), rig.trial()), failed, "{how}");
    end(rig);
    has_what_is_later(rig);

    // the user tries it once more, and now it works
    rig.play(json!({ "cores": {}, "trial": PATIENT }));
    assert_eq!(rig.use_previous().unwrap(), two);
    assert_eq!((rig.links(), rig.trial()), ([some(two), some(one), some(one)], Some((some(two).unwrap(), 0))));
    watches(rig, || {
        rig.launch().unwrap();
        rig.wait_until("it is known that it works", || rig.trial().is_none());
        all_is_well(rig, &[1]);
    });
    assert_eq!((rig.links(), rig.holder(), ran(rig)), ([some(two), some(one), some(one)], holder, vec![1]), "{how}");
    end(rig);
    has_what_is_later(rig);
}

/// After its trial it is a version like any other: the holder starts it again, and nobody goes back.
fn a_version_that_works_stays_whatever_becomes_of_it_later() {
    let (rig, one, two) = with_two();
    rig.play(json!({ "trial": PATIENT }));
    let stays = || assert_eq!((rig.links(), rig.trial()), ([Some(two.clone()), Some(one.clone()), None], None));
    watches(&rig, || {
        rig.launch().unwrap();
        rig.wait_until("it is known that it works", || rig.trial().is_none());
        for _ in 0..=CHANCES {
            let before = rig.core();
            rig.kill(before);
            rig.wait_until("the holder starts one", || rig.running("serve").first().is_some_and(|core| *core != before));
            all_is_well(&rig, &[1]);
        }
    });
    stays();
    // the user's window installs it at each start
    rig.install(&rig.package("two"));
    stays();
    // one that has answered and ends as it is told to works, too
    rig.play(json!({ "trial": [30_000, 60_000, 200] }));
    end(&rig);
    let three = rig.install(&rig.package("three"));
    let mut time = Duration::from_millis(500);
    while rig.trial().is_some() {
        // (on a busy machine it may not have been asked by then, and that counts for nothing)
        assert!(rig.trial() == Some((three.clone(), 0)) && time < SOON, "{:?}", rig.trial());
        rig.launch().unwrap();
        std::thread::sleep(time);
        end(&rig);
        rig.wait_until("it lets go of its lock", || lock::take(&places::data_v2(&rig.data), Instant::now()).unwrap().is_some());
        time *= 2;
    }
    assert_eq!(rig.links(), [Some(three), Some(two.clone()), None]);
}

/// The user opens Deckhand and closes it at once, again and again, before anybody could know whether it works.
fn a_core_that_ends_as_it_is_told_has_used_up_no_chance() {
    let (rig, _, two) = with_two();
    // (without its holder it takes a while until it serves)
    process::signal(rig.holder(), libc::SIGSTOP).unwrap();
    for _ in 0..=CHANCES {
        assert_eq!(rig.trial(), Some((two.clone(), 0)));
        let core = Core::new(&rig);
        rig.wait_until("it has counted itself", || rig.trial() == Some((two.clone(), 1)));
        assert!(core.told_to_end().success() && !answers(&rig));
    }
    assert_eq!((rig.links()[0].as_ref(), rig.trial()), (Some(&two), Some((two.clone(), 0))));
}

/// It is a chance more, and nobody starts one again and again meanwhile.
fn while_an_install_is_at_work_nothing_is_counted() {
    let (rig, one, two) = with_two();
    rig.play(json!({ "cores": { &two: "serves without an account" }, "trial": SHORT }));
    let install = lock::take(rig.cores().folder(), Instant::now()).unwrap().unwrap();
    for _ in 0..=CHANCES {
        assert_eq!(Core::new(&rig).waited(SOON).code(), Some(1));
        assert_eq!((rig.links()[0].as_ref(), rig.trial()), (Some(&two), Some((two.clone(), 0))));
    }
    drop(install);
    watches(&rig, || {
        rig.launch().unwrap();
        rig.wait_until("the one before serves again", || serves(&rig).as_ref() == Some(&one));
    });
}

/// For longer than it may be silent. As a machine that sleeps, or a virtual one that its host has stopped.
fn a_core_that_stood_still_didnt_hang() {
    let (rig, _, two) = with_two();
    rig.play(json!({ "trial": [6000, 4000, 200] }));
    watches(&rig, || {
        rig.launch().unwrap();
        let core = rig.core();
        process::signal(core, libc::SIGSTOP).unwrap();
        std::thread::sleep(Duration::from_secs(9));
        process::signal(core, libc::SIGCONT).unwrap();
        rig.wait_until("it is known that it works", || rig.trial().is_none());
        assert_eq!((rig.core(), serves(&rig)), (core, Some(two.clone())));
    });
}

/// Cores of several data folders can have one runtime folder. This one hangs before it listens, and another one says no to all
/// that it is asked, as to every program that it doesn't know.
fn another_cores_answer_says_nothing_of_this_one() {
    let (rig, _, two) = with_two();
    rig.play(json!({ "cores": { &two: "serves until it is counted, and hangs" }, "trial": SHORT }));
    let mut core = Core::new(&rig);
    let is_tried_once = || rig.trial() == Some((two.clone(), 1));
    rig.wait_until("it has counted itself", is_tried_once);
    let other = sock::listen(&places::run_v2(&rig.run).join(places::CORE_SOCKET)).unwrap();
    let mut no = serde_json::to_vec(&CoreMessage::Refused(Refused { protocol: PROTOCOL, refusal: Refusal::new(ErrorCode::UnknownToken, "Not here.") })).unwrap();
    no.push(b'\n');
    let mut asked = vec![];
    rig.wait_until("it is ended", || {
        // (whoever has seen whose answer it would be is gone by then)
        asked.extend(sock::accept(&other).ok().inspect(|link| drop(sock::send(link, &no, &[]))));
        rig.running("serve").is_empty()
    });
    // (the next one can't begin while somebody listens there)
    assert_eq!((core.waited(SOON).code(), is_tried_once()), (Some(1), true), "{}", rig.log("core.log"));
    // (macOS doesn't show whoever has hung up before they were let in)
    assert!(!asked.is_empty() || cfg!(target_os = "macos"), "it asks there");
    assert!(rig.log("core.log").contains("hasn't answered for 3s, so it is ended"), "{}", rig.log("core.log"));
}

/// Then it serves as well as it can, and a crash is a crash.
fn with_no_whole_version_before_it_there_is_no_way_back() {
    let (rig, one, two) = with_two();
    rig.choose(&Choice { current: two.clone(), previous: Some(one.clone()), turned_away: None, trial: Some(Trial { version: two.clone(), tries: CHANCES }) });
    crate::installs::damage(&rig, &one);
    rig.launch().unwrap();
    all_is_well(&rig, &[1]);
    assert_eq!((rig.links(), rig.trial()), ([Some(two.clone()), Some(one.clone()), None], None));
    assert!(rig.log("core.log").contains("there is no other one to go back to") && rig.log("core.log").contains("was changed"), "{}", rig.log("core.log"));

    // The first one that was ever installed has none, and isn't on trial
    let rig = Rig::new();
    said(crate::installs::copy(&rig, &small(&rig, "one")).output().unwrap()).unwrap();
    assert_eq!(rig.trial(), None);
    assert!(fs::read_dir(rig.cores().folder().join(places::CHOSEN)).unwrap().count() == 1);
}

/// Before each step until it has counted itself, and until the one before it has begun in its place.
#[cfg(target_os = "linux")]
pub fn killed_at_any_step_on_trial() {
    for tries in [0, CHANCES] {
        let (rig, one, two) = with_two();
        let program = rig.cores().program(places::CURRENT, places::CORE);
        let trial = |tries| Some(Trial { version: two.clone(), tries });
        let before = Choice { current: two.clone(), previous: Some(one.clone()), turned_away: None, trial: trial(tries) };
        let after = if tries < CHANCES {
            Choice { trial: trial(tries + 1), ..before.clone() }
        } else {
            Choice { current: one.clone(), previous: Some(two.clone()), turned_away: Some(two.clone()), trial: trial(CHANCES) }
        };
        let (mut is_done, mut kills) = (0, 0);
        while is_done < 5 {
            assert!(kills < 200, "it never comes to it");
            rig.choose(&before);
            let begun = rig.starts().len();
            rig.play(json!({ "core": "serves once" }));
            crate::steps::kill_before(&mut rig.command(&program, &["serve", "--run", rig.run.to_str().unwrap()]), kills);
            rig.play(json!({ "core": "serves" }));
            let now = rig.cores().choice().unwrap().unwrap();
            assert!(now == before || now == after, "killed before step {kills}: {now:?}");
            // (the one before has begun, too)
            let has_begun = tries < CHANCES || starts(&rig)[begun..].iter().any(|(version, _)| *version == one);
            is_done += usize::from(now == after && has_begun);
            rig.launch().unwrap_or_else(|why| panic!("killed before step {kills}: {why}"));
            // (not whether its program still runs: that lives for less than three minutes)
            rig.wait_until("a core serves", || rig.running("launch").is_empty() && rig.running("serve").len() == 1 && answers(&rig));
            assert_eq!(serves(&rig).as_ref(), Some(&after.current), "killed before step {kills}");
            rig.holder();
            end(&rig);
            kills += 1;
        }
        println!("{kills} kills from {tries} tries on");
        assert!(kills > 10, "{kills}");
        assert_eq!(ran(&rig), [1]);
    }
}
