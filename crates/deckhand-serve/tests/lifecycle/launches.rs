//! Launching: a holder and a core run afterwards, one of each, whatever was there before.

use std::collections::BTreeSet;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixListener;
use std::process::Stdio;
use std::time::{Duration, Instant};

use deckhand_os::places::{self, Which};
use deckhand_os::process;
use serde_json::json;

use crate::installs::said;
use crate::rig::{Rig, names, picture};

pub const TESTS: &[(&str, fn())] = &[
    ("from_nothing_a_holder_and_a_core_run", from_nothing_a_holder_and_a_core_run),
    ("a_core_that_crashed_is_started_again_with_what_it_had", a_core_that_crashed_is_started_again_with_what_it_had),
    ("launches_at_once_start_one_of_each", launches_at_once_start_one_of_each),
    ("a_holder_that_hangs_is_named_and_left", a_holder_that_hangs_is_named_and_left),
    ("a_socket_that_is_not_deckhands_is_named", a_socket_that_is_not_deckhands_is_named),
    ("a_dead_holders_socket_is_in_nobodys_way", a_dead_holders_socket_is_in_nobodys_way),
    ("a_version_that_was_changed_is_not_started", a_version_that_was_changed_is_not_started),
    ("a_core_that_ends_or_hangs_is_told_in_a_sentence", a_core_that_ends_or_hangs_is_told_in_a_sentence),
    ("a_log_that_cannot_be_written_is_told", a_log_that_cannot_be_written_is_told),
    ("who_is_from_a_login_that_has_ended_is_replaced", who_is_from_a_login_that_has_ended_is_replaced),
    ("the_first_version_of_deckhand_stays_as_it_is", the_first_version_of_deckhand_stays_as_it_is),
];

fn from_nothing_a_holder_and_a_core_run() {
    let rig = Rig::new();
    let version = rig.install(&rig.package("one"));
    // however whoever asks for it was started itself: an agent in one of Deckhand's own terminals
    let mut command = rig.command(&rig.cores().program("current", places::CORE), &["launch"]);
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
    assert!(lines[0].starts_with(&format!("started the session holder of version {version} (process {holder},")), "{done}");
    assert!(lines[1].starts_with(&format!("started the core of version {version} (process {core},")), "{done}");
    assert_eq!(lines.len(), 2, "{done}");
    println!("from nothing: {took:?}");

    let [start] = &rig.starts()[..] else { panic!("one core was started") };
    assert_eq!(start["program"].as_str().unwrap(), rig.cores().program(&version, places::CORE).to_str().unwrap(), "from the version's own folder");
    let environment: BTreeSet<_> = start["environment"].as_object().unwrap().keys().map(String::as_str).filter(|name| !["XDG_RUNTIME_DIR", "__CF_USER_TEXT_ENCODING"].contains(name)).collect();
    assert_eq!(environment, ["HOME", "LOGNAME", "PATH", "SHELL", "USER"].into());
    assert_eq!(start["environment"]["HOME"].as_str().unwrap(), rig.home.to_str().unwrap(), "the account's, whatever the launcher has");
    assert_eq!((&start["folder"], &start["leads"], &start["ignored"]), (&json!("/"), &json!(true), &json!([])));
    assert!(start["open"].as_array().unwrap().iter().all(|n| n.as_i64().unwrap() < 70), "{start}");
    assert!(rig.log("core.log").contains("a core's own words"));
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

    rig.cores().use_previous().unwrap();
    rig.kill(rig.core());
    let starts = rig.wait_for_starts(3);
    rig.check_one_of_each();
    assert!(starts[2]["program"].as_str().unwrap().contains(&one), "{}", starts[2]);
    assert_eq!((rig.links(), rig.cores().chosen()), ([Some(two), Some(one)], Some(Which::Previous)), "the links stay: the next one is the user's choice still");
    assert_eq!(rig.holder(), holder);
}

fn launches_at_once_start_one_of_each() {
    let rig = Rig::new();
    rig.install(&rig.package("one"));
    for round in 1..=3 {
        let program = rig.cores().program("current", places::CORE);
        let all: Vec<_> = (0..6).map(|_| rig.command(&program, &["launch"]).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap()).collect();
        let done: Vec<_> = all.into_iter().map(|one| said(one.wait_with_output().unwrap()).unwrap()).collect();
        rig.check_one_of_each();
        assert_eq!(rig.starts().len(), round, "{done:?}");
        for (what, count) in [("started the session holder", 1), ("started the core", 1), ("runs already", 5)] {
            assert_eq!(done.iter().filter(|said| said.contains(what)).count(), count, "{done:?}");
        }
        // and once more from nothing. The holder first, or it would start another core
        rig.kill(rig.holder());
        rig.wait_until("the core ends without its holder", || rig.processes().is_empty());
    }
}

fn a_holder_that_hangs_is_named_and_left() {
    let rig = Rig::new();
    rig.install(&rig.package("one"));
    rig.launch().unwrap();
    let (holder, core) = (rig.holder(), rig.core());
    process::signal(holder, libc::SIGSTOP).unwrap();
    let begin = Instant::now();
    let why = rig.launch().unwrap_err();
    assert!(begin.elapsed() < launch_limit(), "{:?}", begin.elapsed());
    assert!(why.contains(&format!("the session holder (process {holder}) doesn't answer")) && why.contains("sessions"), "{why}");
    assert_eq!((rig.holder(), rig.core()), (holder, core), "nobody was ended or started");
    process::signal(holder, libc::SIGCONT).unwrap();
    assert!(rig.launch().unwrap().contains("runs already"));
    rig.check_one_of_each();
}

fn launch_limit() -> Duration {
    deckhand_serve::launch::LIMIT + Duration::from_secs(1)
}

fn a_socket_that_is_not_deckhands_is_named() {
    let rig = Rig::new();
    rig.install(&rig.package("one"));
    let place = places::prepare_run(&rig.run).unwrap();
    // This test's program listens. On Linux it is taken for Deckhand's, as every process of this user is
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
        let why = done.unwrap_err();
        assert!(why.contains(&format!("process {}) answers in a way that no session holder does", std::process::id())), "{why}");
        assert_eq!(rig.processes(), []);
        fs::remove_file(&holders).unwrap();
        rig.launch().unwrap();
        return;
    }
    let said = done.unwrap();
    let who = format!("process {} listens on {}, and isn't Deckhand's", std::process::id(), holders.display());
    assert!(said.contains(&who) && said.contains("started the core"), "{said}");
    rig.wait_until("both run", || rig.processes().len() == 2);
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
    // Linux knows that it is dead. On macOS it could be one that has too much to do, whose sessions nobody would find again
    assert_eq!(sockets(&place), if cfg!(target_os = "linux") { 2 } else { 3 });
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
    let version = rig.install(&rig.package("one"));
    rig.play(json!({ "core": "ends" }));
    let begin = Instant::now();
    let why = rig.launch().unwrap_err();
    assert!(begin.elapsed() < Duration::from_secs(8), "nobody waits for one that has ended: {:?}", begin.elapsed());
    assert!(why.contains(&format!("the core of version {version} was started")) && why.contains("ended at once (exit") && why.contains("core.log: the core's store is broken"), "{why}");
    assert_eq!((rig.starts().len(), rig.running("serve")), (1, vec![]), "it isn't tried in another way");
    let holder = rig.holder();

    rig.play(json!({ "core": "hangs", "limit": 1500 }));
    let begin = Instant::now();
    let why = rig.launch().unwrap_err();
    assert!(begin.elapsed() < Duration::from_secs(4), "{:?}", begin.elapsed());
    assert!(why.contains("doesn't answer yet") && why.contains("core.log"), "{why}");
    assert_eq!(rig.running("serve").len(), 1, "it may be busy with what is the user's");
    assert_eq!(rig.holder(), holder);
    rig.kill(rig.core());
    rig.play(json!({ "core": "runs", "limit": 15_000 }));
    rig.launch().unwrap();
    rig.check_one_of_each();
}

fn a_log_that_cannot_be_written_is_told() {
    let rig = Rig::new();
    rig.install(&rig.package("one"));
    let place = places::prepare_run(&rig.run).unwrap();
    fs::create_dir(place.join("core.log")).unwrap();
    let why = rig.launch().unwrap_err();
    assert!(why.contains("the core can't be started") && why.contains("directory"), "{why}");
    assert_eq!(rig.running("serve"), []);
    fs::remove_dir(place.join("core.log")).unwrap();
    fs::set_permissions(&place, PermissionsExt::from_mode(0o755)).unwrap();
    assert!(rig.launch().unwrap_err().contains("nobody else can enter"));
    fs::set_permissions(&place, PermissionsExt::from_mode(0o700)).unwrap();
    rig.launch().unwrap();
    rig.check_one_of_each();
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
    for what in ["the core", "the session holder"] {
        assert!(said.contains(&format!("{what} (process ")) && said.contains(&format!("started {what}")), "{said}");
    }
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
            let is_the_tests = ["stand-in.json", "stand-in.new", "started", "one core"].iter().any(|name| path.ends_with(name));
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
    rig.cores().use_previous().unwrap();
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
