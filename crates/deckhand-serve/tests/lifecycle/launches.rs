//! Launching: a core runs afterwards, and the holder that it starts if there is none: one of each, whatever was there before.

use std::collections::BTreeSet;
use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::os::unix::net::UnixListener;
use std::path::Path;
use std::process::Stdio;
use std::time::{Duration, Instant};

use deckhand_os::{lock, places, process};
use serde_json::json;

use crate::installs::said;
use crate::rig::{Rig, SOON, names, picture};

pub const TESTS: &[(&str, fn())] = &[
    ("from_nothing_a_holder_and_a_core_run", from_nothing_a_holder_and_a_core_run),
    ("a_core_that_crashed_is_started_again_with_what_it_had", a_core_that_crashed_is_started_again_with_what_it_had),
    ("launches_at_once_start_one_of_each", launches_at_once_start_one_of_each),
    ("a_holder_that_hangs_is_left_and_keeps_no_core_away", a_holder_that_hangs_is_left_and_keeps_no_core_away),
    ("a_socket_that_is_not_deckhands_is_named", a_socket_that_is_not_deckhands_is_named),
    ("a_dead_holders_socket_is_in_nobodys_way", a_dead_holders_socket_is_in_nobodys_way),
    ("a_version_that_was_changed_is_not_started", a_version_that_was_changed_is_not_started),
    ("a_core_that_ends_or_hangs_is_told_in_a_sentence", a_core_that_ends_or_hangs_is_told_in_a_sentence),
    ("whoever_had_the_lock_can_be_gone_by_now", whoever_had_the_lock_can_be_gone_by_now),
    ("what_keeps_a_launcher_from_its_lock_is_told_as_it_is", what_keeps_a_launcher_from_its_lock_is_told_as_it_is),
    ("a_log_that_cannot_be_written_is_told", a_log_that_cannot_be_written_is_told),
    ("a_launch_goes_on_when_nobody_listens_to_it", a_launch_goes_on_when_nobody_listens_to_it),
    ("without_an_account_nothing_is_guessed", without_an_account_nothing_is_guessed),
    ("who_is_from_a_login_that_has_ended_is_replaced", who_is_from_a_login_that_has_ended_is_replaced),
    ("the_first_version_of_deckhand_stays_as_it_is", the_first_version_of_deckhand_stays_as_it_is),
];

fn from_nothing_a_holder_and_a_core_run() {
    let rig = Rig::new();
    let version = rig.install(&rig.package("one"));
    // however whoever asks for it was started itself: an agent in one of Deckhand's own terminals
    let mut command = rig.command(&rig.cores().program(places::CURRENT, places::CORE), &["launch"]);
    command.env("DECKHAND_TOKEN", "secret").env("HOME", "/tmp").env("CLAUDE_CONFIG_DIR", "/x").stdout(Stdio::piped());
    let leaked = rustix::io::fcntl_dupfd_cloexec(std::io::stderr(), 70).unwrap();
    rustix::io::fcntl_setfd(&leaked, rustix::io::FdFlags::empty()).unwrap();
    // SAFETY: ignoring a signal needs no code of ours.
    unsafe { libc::signal(libc::SIGHUP, libc::SIG_IGN) };
    let begin = Instant::now();
    let done = said(command.output().unwrap()).unwrap();
    let took = begin.elapsed();
    drop(leaked);
    rig.check_one_of_each();
    let (holder, core) = (rig.holder(), rig.core());
    let lines: Vec<_> = done.lines().filter(|line| !line.contains("started directly")).collect();
    assert!(lines.len() == 1 && lines[0].starts_with(&format!("started the core of version {version} (process {core})")), "{done}");
    // what there is to say of the holder, the core says
    assert!(rig.log("core.log").contains(&format!("started the session holder of version {version} (process {holder})")), "{}", rig.log("core.log"));
    println!("from nothing: {took:?}");

    let [start] = &rig.starts()[..] else { panic!("one core was started") };
    assert_eq!(start["program"].as_str().unwrap(), rig.cores().program(&version, places::CORE).to_str().unwrap(), "from the version's own folder");
    let environment: BTreeSet<_> = start["environment"].as_object().unwrap().keys().map(String::as_str).filter(|name| !["XDG_RUNTIME_DIR", "__CF_USER_TEXT_ENCODING"].contains(name)).collect();
    assert_eq!(environment, ["HOME", "LOGNAME", "PATH", "SHELL", "USER"].into());
    assert_eq!(start["environment"]["HOME"].as_str().unwrap(), rig.home.to_str().unwrap(), "the account's, whatever the launcher has");
    assert_eq!((&start["folder"], &start["leads"], &start["ignored"]), (&json!("/"), &json!(true), &json!([])));
    assert!(start["open"].as_array().unwrap().iter().all(|n| n.as_i64().unwrap() < 70), "{start}");
    assert!(rig.log("core.log").contains("a core's own words"));
    // the holder isn't in the launcher's group either, waits for nobody's input, and what it says is kept
    assert_eq!((rustix::process::getpgid(Some(holder)).unwrap(), rustix::process::getsid(Some(holder)).unwrap()), (holder, holder));
    assert!(rig.log("holder.log").contains("listens on"));
    #[cfg(target_os = "linux")]
    {
        let of_the_holder = |n: usize| fs::read_link(format!("/proc/{holder}/fd/{n}")).unwrap();
        let log = places::run_v2(&rig.run).join("holder.log");
        assert_eq!([0, 1, 2].map(of_the_holder), ["/dev/null".into(), log.clone(), log]);
    }
    assert_eq!(places::run_v2(&rig.run).join("core.log").metadata().unwrap().permissions().mode() & 0o777, 0o600);

    let again = rig.launch().unwrap();
    assert_eq!(again, format!("the core runs already (process {core})\n"));
    rig.check_one_of_each();
    assert_eq!((rig.holder(), rig.core(), rig.starts().len()), (holder, core, 1));
}

/// By the holder, from the environment that it has: the same as a person's launch, and nobody's child.
fn a_core_that_crashed_is_started_again_with_what_it_had() {
    let rig = Rig::new();
    let one = rig.install(&rig.package("one"));
    let two = rig.install(&rig.package("two"));
    rig.launch().unwrap();
    rig.check_one_of_each();
    let (holder, core) = (rig.holder(), rig.core());
    rig.kill(core);
    let starts = rig.wait_for_starts(2);
    rig.wait_until("it serves", || rig.running("serve").len() == 1 && rig.log("core.log").contains("started the core"));
    rig.check_one_of_each();
    assert_eq!((rig.holder(), rig.starts().len()), (holder, 2));
    for name in ["program", "environment", "folder", "leads", "ignored", "run"] {
        assert_eq!(starts[0][name], starts[1][name], "{name}");
    }
    assert_ne!(starts[1]["parent"], json!(holder.as_raw_nonzero().get()));
    assert!(starts[1]["program"].as_str().unwrap().contains(&two));

    assert_eq!(rig.use_previous().unwrap(), one);
    assert_eq!(rig.starts().len(), 2, "nothing is started or stopped by that");
    rig.kill(rig.core());
    let starts = rig.wait_for_starts(3);
    rig.check_one_of_each();
    assert!(starts[2]["program"].as_str().unwrap().contains(&one), "{}", starts[2]);
    assert_eq!(rig.links(), [Some(one), Some(two.clone()), Some(two)]);
    assert_eq!(rig.holder(), holder);
}

fn launches_at_once_start_one_of_each() {
    let rig = Rig::new();
    rig.install(&rig.package("one"));
    for round in 1..=3 {
        let program = rig.cores().program(places::CURRENT, places::CORE);
        let all: Vec<_> = (0..6).map(|_| rig.command(&program, &["launch"]).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap()).collect();
        let done: Vec<_> = all.into_iter().map(|one| said(one.wait_with_output().unwrap()).unwrap()).collect();
        rig.check_one_of_each();
        assert_eq!(rig.starts().len(), round, "{done:?}");
        for (what, count) in [("started the core", 1), ("runs already", 5)] {
            assert_eq!(done.iter().filter(|said| said.contains(what)).count(), count, "{done:?}");
        }
        assert_eq!(rig.log("core.log").matches("started the session holder").count(), round);
        // and once more from nothing. The holder first, or it would start another core
        rig.kill(rig.holder());
        rig.wait_until("the core ends without its holder", || rig.processes().is_empty());
    }
}

/// Whether it answers is no question of the launcher's: the core asks, and can serve without one. (What the real core does then:
/// `whatever_the_holder_does_a_core_serves_in_time`.)
fn a_holder_that_hangs_is_left_and_keeps_no_core_away() {
    let rig = Rig::new();
    rig.install(&rig.package("one"));
    rig.launch().unwrap();
    let (holder, core) = (rig.holder(), rig.core());
    process::signal(holder, libc::SIGSTOP).unwrap();
    assert_eq!(rig.launch().unwrap().trim_end(), format!("the core runs already (process {core})"));
    assert_eq!((rig.holder(), rig.core()), (holder, core), "nobody was ended or started");
    rig.kill(core);
    let said = rig.launch().unwrap();
    assert!(said.contains(&format!("(process {}", rig.core())) && !said.contains("the session holder"), "{said}");
    assert_eq!(rig.holder(), holder);
    process::signal(holder, libc::SIGCONT).unwrap();
    rig.wait_until("they find each other", || rig.log("holder.log").matches("a core attached").count() == 2);
    rig.check_one_of_each();
}

fn a_socket_that_is_not_deckhands_is_named() {
    let rig = Rig::new();
    rig.install(&rig.package("one"));
    let place = places::prepare_run(&rig.run).unwrap();
    // This test's program listens. On Linux it is taken for Deckhand's, as every process of this user is, until somebody says hello
    // to it. The core does, and says so (`holder::tests::nobody_who_answers_isnt_nobody`)
    let (holders, cores) = (place.join("holder-0000abcd.sock"), place.join(places::CORE_SOCKET));
    let answers = |path: &std::path::Path, with: &'static [u8]| {
        let listener = UnixListener::bind(path).unwrap();
        std::thread::spawn(move || {
            for mut link in listener.incoming().map_while(Result::ok) {
                use std::io::{Read, Write};
                let _ = link.write_all(with);
                let _ = link.read_to_end(&mut vec![]); // until the other end has gone
            }
        });
    };
    answers(&holders, b"HTTP/1.1 400 Bad Request\r\nConnection: close\r\n\r\n");
    let done = rig.launch();
    if cfg!(target_os = "linux") {
        let said = done.unwrap();
        assert!(said.contains(&format!("(process {}", rig.core())) && rig.running("hold").is_empty(), "{said}");
        return;
    }
    let said = done.unwrap();
    assert!(said.contains("started the core"), "{said}");
    rig.wait_until("both run", || rig.processes().len() == 2);
    let who = format!("process {} listens on {}, and isn't Deckhand's", std::process::id(), holders.display());
    assert!(rig.log("core.log").contains(&who), "{}", rig.log("core.log"));
    // where a core listens there is no way around it
    rig.kill(rig.holder());
    rig.wait_until("the core ends without its holder", || rig.processes().is_empty());
    fs::remove_file(&cores).unwrap();
    answers(&cores, b"");
    let why = rig.launch().unwrap_err();
    assert!(why.contains(&format!("process {} listens on {}", std::process::id(), cores.display())) && why.contains("End it"), "{why}");
    assert_eq!(rig.processes(), []);
}

fn a_dead_holders_socket_is_in_nobodys_way() {
    let rig = Rig::new();
    rig.install(&rig.package("one"));
    rig.launch().unwrap();
    rig.kill(rig.holder());
    rig.wait_until("the core ends without its holder", || rig.processes().is_empty());
    let place = places::run_v2(&rig.run);
    let sockets = |place| names(place).into_iter().filter(|name| name.ends_with(".sock")).count();
    assert_eq!(sockets(&place), 2, "neither of them had the time to remove its own");
    rig.launch().unwrap();
    rig.check_one_of_each();
    assert_eq!(sockets(&place), 2, "the new holder removes what nobody listens on");
}

fn a_version_that_was_changed_is_not_started() {
    let rig = Rig::new();
    let version = rig.install(&rig.package("one"));
    let mark = picture(rig.cores().folder()).into_keys().find(|path| path.ends_with("copilot/mark")).unwrap();
    fs::remove_file(&mark).unwrap();
    fs::write(&mark, "somebody else's").unwrap();
    let why = rig.launch().unwrap_err();
    assert!(why.contains(&version) && why.contains("was changed") && why.contains("Install Deckhand again"), "{why}");
    assert_eq!((rig.processes(), rig.starts()), (vec![], vec![]));
    rig.install(&rig.root.path().join("package one").join(if cfg!(target_os = "macos") { "Deckhand Core.app/Contents/MacOS/deckhand-core-serve" } else { places::CORE }));
    rig.launch().unwrap();
    rig.check_one_of_each();
}

fn a_core_that_ends_or_hangs_is_told_in_a_sentence() {
    let rig = Rig::new();
    rig.install(&rig.package("one"));
    rig.play(json!({ "core": "ends" }));
    let begin = Instant::now();
    let why = rig.launch().unwrap_err();
    assert!(begin.elapsed() < SOON / 2, "nobody waits for one that has ended: {:?}", begin.elapsed());
    assert!(why.contains("the core was started (process ") && why.contains("ended at once (exit") && why.contains("core.log: the core's store is broken"), "{why}");
    assert_eq!((rig.starts().len(), rig.processes()), (1, vec![]), "it isn't tried in another way, and it started no holder");

    rig.play(json!({ "core": "hangs" }));
    let why = rig.launch_within(Duration::from_secs(8)).unwrap_err();
    assert!(why.contains("doesn't answer yet") && why.contains("core.log"), "{why}");
    let core = rig.core(); // it may be busy with what is the user's
    // another one is started, and finds it. Nobody can say which one that is
    let why = rig.launch_within(Duration::from_secs(8)).unwrap_err();
    assert!(why.contains(&format!("the core is there already, by its lock on {}, but it doesn't answer", rig.data.join("v2").display())), "{why}");
    assert!(why.contains("log out and in again, or restart") && !why.contains(&core.to_string()), "{why}");
    assert_eq!((rig.starts().len(), rig.core()), (3, core));
    rig.kill(rig.core());
    rig.play(json!({ "core": "runs" }));
    rig.launch().unwrap();
    rig.check_one_of_each();
}

/// Somebody has the lock and doesn't listen, and ends when the one that was started has given up already.
fn whoever_had_the_lock_can_be_gone_by_now() {
    let rig = Rig::new();
    rig.install(&rig.package("one"));
    let place = places::prepare_run(&rig.run).unwrap();
    for (folder, log) in [(place.clone(), "holder.log"), (rig.data.join("v2"), "core.log")] {
        let held = lock::be_the_one(&folder).unwrap().unwrap();
        // (a core says nothing of it. But by then it was there and is gone)
        let has_given_up = || if log == "holder.log" { rig.log(log).contains("runs here already") } else { !rig.starts().is_empty() && rig.running("serve").is_empty() };
        let done = std::thread::scope(|scope| {
            let launch = scope.spawn(|| rig.launch());
            rig.wait_until("the one that was started has given up", has_given_up);
            drop(held);
            launch.join().unwrap()
        });
        let said = done.unwrap_or_else(|why| panic!("{log}: {why}"));
        assert!(said.contains(&format!("started the core of version {} (process {})", rig.links()[0].as_ref().unwrap(), rig.core())), "{said}");
        rig.check_one_of_each();
        rig.kill(rig.holder());
        rig.wait_until("the core ends without its holder", || rig.processes().is_empty());
        fs::remove_file(rig.data.join("started")).unwrap();
    }
    // it stays: then nobody is named, since nobody can know who that is, and the core goes on without a holder
    let _held = lock::be_the_one(&place).unwrap().unwrap();
    rig.play(json!({ "core": "serves" }));
    let said = rig.launch_within(deckhand_serve::launch::LIMIT).unwrap();
    assert!(said.contains(&format!("(process {}", rig.core())), "{said}");
    let why = format!("the session holder is there already, by its lock on {}, but it doesn't answer", place.display());
    rig.wait_until("the core says so", || rig.log("core.log").contains(&why));
    let said = rig.log("core.log");
    assert!(said.contains("log out and in again, or restart") && !said.contains(&format!("process {}", std::process::id())), "{said}");
}

/// Two things that a person does something else about.
fn what_keeps_a_launcher_from_its_lock_is_told_as_it_is() {
    let rig = Rig::new();
    rig.install(&rig.package("one"));
    let path = places::prepare_run(&rig.run).unwrap().join("launch.lock");
    symlink("elsewhere", &path).unwrap();
    let why = rig.launch().unwrap_err();
    assert!(why.contains(&format!("{} can't be locked: ", path.display())) && why.contains("Remove it") && !why.contains("being started"), "{why}");
    assert!(!path.with_file_name("elsewhere").exists());
    fs::remove_file(&path).unwrap();
    let held = places::own_file(&path).unwrap();
    assert!(lock::wait_for(&held, Instant::now()).unwrap());
    let why = rig.launch_within(Duration::from_secs(1)).unwrap_err();
    assert!(why.contains("Deckhand is being started already") && !why.contains("can't be locked"), "{why}");
    assert_eq!(rig.processes(), []);
}

/// Also where whoever writes would wait for somebody who reads, or would write in another file.
fn a_log_that_cannot_be_written_is_told() {
    let rig = Rig::new();
    rig.install(&rig.package("one"));
    let place = places::prepare_run(&rig.run).unwrap();
    let logs = [place.join("core.log"), place.join("holder.log")];
    let elsewhere = rig.root.path().join("elsewhere");
    fs::write(&elsewhere, "somebody's").unwrap();
    let pipe = |path: &Path| rustix::fs::mknodat(rustix::fs::CWD, path, rustix::fs::FileType::Fifo, rustix::fs::Mode::RUSR | rustix::fs::Mode::WUSR, 0).unwrap();
    type Plant<'a> = (&'a str, &'a dyn Fn(&Path));
    let plant: [Plant; 3] = [("a folder", &|path| fs::create_dir(path).unwrap()), ("a link", &|path| symlink(&elsewhere, path).unwrap()), ("a pipe", &pipe)];
    for (n, (what, plant)) in plant.into_iter().enumerate() {
        logs.iter().for_each(|log| plant(log));
        let said = rig.launch().unwrap();
        let is_told = |said: &str, log: &Path| said.contains(&format!("{} can't be written", log.display()));
        assert!(is_told(&said, &logs[0]) && said.contains("started the core"), "{what}: {said}");
        rig.check_one_of_each();
        // the holder, too, starts one without a log
        rig.kill(rig.core());
        rig.wait_for_starts(3 * n + 2);
        rig.check_one_of_each();
        for log in &logs {
            rig.kill(rig.holder());
            rig.wait_until("the core ends without its holder", || rig.processes().is_empty());
            let _ = if log.symlink_metadata().unwrap().is_dir() { fs::remove_dir(log) } else { fs::remove_file(log) };
            // of the holder's the core says it, once that has a log itself
            if *log == logs[0] {
                let said = rig.launch().unwrap();
                rig.check_one_of_each();
                assert!(!said.contains("can't be written") && is_told(&rig.log("core.log"), &logs[1]), "{what}: {said}");
            }
        }
        fs::remove_file(&logs[0]).unwrap();
    }
    assert_eq!(fs::read_to_string(&elsewhere).unwrap(), "somebody's");
    // and what one says that fails at once is lost, and nobody waits for it
    pipe(&logs[0]);
    rig.play(json!({ "core": "ends" }));
    let why = rig.launch().unwrap_err();
    assert!(why.contains("ended at once") && !why.contains("last words"), "{why}");
    fs::remove_file(&logs[0]).unwrap();
    rig.play(json!({ "core": "runs" }));

    fs::set_permissions(&place, PermissionsExt::from_mode(0o755)).unwrap();
    assert!(rig.launch().unwrap_err().contains("nobody else can enter"));
    fs::set_permissions(&place, PermissionsExt::from_mode(0o700)).unwrap();
    rig.launch().unwrap();
    rig.check_one_of_each();
}

/// The window that asked for it is gone, say. The first word comes before there is a core: that the system refuses to start one.
fn a_launch_goes_on_when_nobody_listens_to_it() {
    let rig = Rig::new();
    rig.install(&rig.package("one"));
    let (listens, says) = std::io::pipe().unwrap();
    drop(listens);
    let mut command = rig.command(&rig.cores().program(places::CURRENT, places::CORE), &["launch"]);
    let done = command.stdout(says).status().unwrap();
    assert!(done.success(), "{done}");
    rig.check_one_of_each();
}

/// As in a container that runs under any number. `HOME` is there and says nothing.
fn without_an_account_nothing_is_guessed() {
    let rig = Rig::new();
    rig.play(json!({ "home": null }));
    let done = rig.ask(&rig.package("one"), &["install"]);
    let notes = String::from_utf8(done.stderr).unwrap();
    assert!(done.status.success() && std::env::var_os("HOME").is_some(), "{notes}");
    assert!(cfg!(target_os = "macos") || notes.contains("the system has no account for this user, so the core gets no systemd unit"), "{notes}");
    rig.launch().unwrap();
    rig.check_one_of_each();
    let start = &rig.starts()[0]["environment"];
    assert!(start.get("PATH").is_some() && start.get("HOME").is_none() && start.get("USER").is_none(), "{start}");
}

/// Which login that is, a test can only say: nobody can log out here. The rule is tested beside it.
fn who_is_from_a_login_that_has_ended_is_replaced() {
    let rig = Rig::new();
    rig.install(&rig.package("one"));
    rig.launch().unwrap();
    let (holder, core) = (rig.holder(), rig.core());
    rig.play(json!({ "left_over": [holder.as_raw_nonzero().get(), core.as_raw_nonzero().get()] }));
    let said = rig.launch().unwrap();
    rig.check_one_of_each();
    assert!(rig.holder() != holder && rig.core() != core);
    assert!(["the core", "the session holder"].iter().all(|what| said.contains(&format!("{what} (process "))) && said.contains("started the core"), "{said}");
    assert_eq!(rig.starts().len(), 2, "the holder's own start of a core was not needed");
    assert!(rig.launch().unwrap().contains("runs already"));
}

/// A home where the first version is installed and has run, with everything that has a name like one of ours.
fn the_first_version_of_deckhand_stays_as_it_is() {
    let rig = Rig::at_home();
    let v1 = [
        rig.data.join("core/0.32.3-0123456789ab/deckhand-core-serve"),
        rig.data.join("core/.install.lock"),
        rig.data.join("core/use-previous"),
        rig.data.join("ui/theme.json"),
        rig.run.join("core.log"),
        rig.run.join("holder.log"),
        rig.run.join("job-0a1b2c/job.plist"),
        rig.home.join(".config/systemd/user/deckhand-core.service"),
        rig.home.join("Library/LaunchAgents/dev.deckhand.app.plist"),
    ];
    for path in &v1 {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, format!("v1's {}", path.display())).unwrap();
    }
    fs::set_permissions(&rig.run, PermissionsExt::from_mode(0o700)).unwrap();
    for (link, to) in [("current", "0.32.3-0123456789ab"), ("previous", "gone")] {
        std::os::unix::fs::symlink(to, rig.data.join("core").join(link)).unwrap();
    }
    // its core and its holder run, and answer
    let sockets = [places::CORE_SOCKET, "holder-0a1b2c3d.sock"].map(|name| UnixListener::bind(rig.run.join(name)).unwrap());
    sockets.iter().for_each(|socket| socket.set_nonblocking(true).unwrap());
    let all = || {
        let ours = [rig.data.join("v2"), rig.run.join("v2"), rig.home.join(".config/systemd/user").join(format!("{}.unit.service", rig.family()))];
        let shared = [&rig.data, &rig.run, &rig.home.join(".config/systemd/user")]; // where something of ours is new
        let mut all = picture(&rig.home);
        all.retain(|path, said| {
            if shared.contains(&path) {
                *said = said.split(' ').next().unwrap().to_owned();
            }
            let is_the_tests = ["stand-in.json", "stand-in.new", "started"].iter().any(|name| path.ends_with(name));
            !is_the_tests && !ours.iter().any(|ours| path.starts_with(ours))
        });
        all
    };
    let before = all();
    let one = rig.install(&rig.package("one"));
    rig.launch().unwrap();
    let two = rig.install(&rig.package("two"));
    rig.kill(rig.core());
    rig.wait_for_starts(2);
    rig.check_one_of_each();
    assert_eq!(rig.use_previous().unwrap(), one);
    assert_eq!(rig.use_previous().unwrap(), two);
    rig.works();
    rig.install(&rig.package("three"));
    deckhand_serve::versions::remove_unused(&rig.data, &deckhand_serve::versions::Users { processes: &[rig.holder(), rig.core()], children: &[] }).unwrap();
    assert_eq!(rig.links()[1], Some(two));
    assert!(rig.versions().contains(&one), "the holder is from there");
    rig.end_all();
    assert_eq!(all(), before);
    assert!(v1.iter().all(|path| before.contains_key(path)));
    for socket in sockets {
        assert_eq!(socket.accept().unwrap_err().kind(), std::io::ErrorKind::WouldBlock, "nobody has knocked there");
    }
}
