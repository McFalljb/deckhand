//! Linux: the core's unit, and scopes. **The programs that would ask this user's systemd are played,** and note down what they
//! were asked. The real ones run on GitHub's machine only (`tests/linux-systemd-check.sh --real`).

use std::fs;
use std::io::Write;
use std::os::fd::AsFd;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, ExitCode, Stdio};
use std::time::Duration;

use deckhand_os::places::{self, Cores};
use deckhand_os::process::{self, Life};
use deckhand_os::start::Start;
use deckhand_serve::launch::systemd::unit_text;
use rustix::process::Pid;
use serde_json::{Value, json};

use crate::installs::{said, small};
use crate::rig::Rig;
use crate::stand_in::system;

pub const TESTS: &[(&str, fn())] = &[
    ("the_unit_is_for_the_accounts_own_folder_only", the_unit_is_for_the_accounts_own_folder_only),
    ("the_unit_says_what_the_first_versions_did", the_unit_says_what_the_first_versions_did),
    ("the_core_is_the_unit_if_that_is_ours", the_core_is_the_unit_if_that_is_ours),
    ("what_systemd_refuses_is_started_in_another_way", what_systemd_refuses_is_started_in_another_way),
    ("a_start_that_does_nothing_since_the_unit_still_ends_is_made_again", a_start_that_does_nothing_since_the_unit_still_ends_is_made_again),
    ("each_is_started_as_it_is_chosen_at_that_moment", each_is_started_as_it_is_chosen_at_that_moment),
    ("a_core_in_a_scope_may_have_become_the_one_on_trial", a_core_in_a_scope_may_have_become_the_one_on_trial),
    ("what_systemd_says_late_misleads_no_launch", what_systemd_says_late_misleads_no_launch),
    ("a_unit_that_cannot_be_read_holds_nobody_up", a_unit_that_cannot_be_read_holds_nobody_up),
    ("a_start_that_comes_late_is_no_second_one", a_start_that_comes_late_is_no_second_one),
    ("twenty_launches_at_once_start_one_of_each_however_slow_systemd_is", twenty_launches_at_once_start_one_of_each_however_slow_systemd_is),
    ("a_program_is_in_a_scope_of_its_own_or_started_directly", a_program_is_in_a_scope_of_its_own_or_started_directly),
    ("systemd_reads_any_path_as_it_is", systemd_reads_any_path_as_it_is),
    ("linger_is_told_and_never_forced", linger_is_told_and_never_forced),
];

/// A core has ended like this, if systemd is played here.
pub fn has_ended(data: &Path, code: i32) {
    if data.join("tools").is_dir() {
        fs::write(data.join("tools").join(format!("ended-{}", std::process::id())), code.to_string()).unwrap();
    }
}
/// How the unit's program ended. `None`: it runs, or systemd hasn't noticed its end yet. One that wrote down nothing was killed.
fn end_of_the_unit(data: &Path, notices_late: bool) -> Option<i32> {
    let pid: i32 = fs::read_to_string(data.join("tools/unit")).ok().and_then(|pid| pid.trim().parse().ok())?;
    if process::life(Pid::from_raw(pid).unwrap(), 0) == Life::Runs {
        return None;
    }
    let ended = data.join("tools").join(format!("ended-{pid}"));
    let Ok(code) = fs::read_to_string(&ended) else { return Some(libc::SIGKILL) };
    let is_new = ended.metadata().unwrap().modified().unwrap().elapsed().is_ok_and(|age| age < Duration::from_secs(1));
    (!(notices_late && is_new)).then(|| code.parse().unwrap())
}

/// `tool NAME DATA WORD...`: one of systemd's programs.
pub fn tool(tool: &str, data: &Path, words: &[&str]) -> ExitCode {
    let orders: Value = serde_json::from_slice(&fs::read(data.join("stand-in.json")).unwrap()).unwrap();
    // (whoever reads this knows that the orders were read)
    let mut calls = fs::File::options().create(true).append(true).open(data.join("tools/calls")).unwrap();
    calls.write_all(format!("{tool} {}\n", words.join(" ")).as_bytes()).unwrap();
    let fails = |why: &str| {
        eprintln!("{why}");
        ExitCode::FAILURE
    };
    let is = |name: &str, how: &str| orders[name].as_str() == Some(how);
    // `waits`: until the test has done what it has to do meanwhile, however long that takes. `tries again`: for 1 s after its first
    // start, whatever ends then (the real one does that five times, 2 s apart)
    let is_new = || data.join("tools/unit").metadata().and_then(|about| about.modified()).is_ok_and(|at| at.elapsed().is_ok_and(|age| age < Duration::from_secs(1)));
    let waits = is("unit", "waits") && !data.join("go-on").exists() || is("unit", "tries again") && is_new();
    match (tool, words) {
        ("systemd-run", _) if is("scope", "fails") => fails("Failed to connect to bus: No medium found"),
        ("systemd-run", ["--user", "--scope", "--quiet", "--collect", "--unit", _, "--", program, rest @ ..]) if is("scope", "is slow") => {
            std::thread::sleep(Duration::from_millis(300));
            panic!("{}", Command::new(program).args(rest).exec())
        }
        ("systemd-run", _) if is("scope", "hangs") => {
            std::thread::sleep(Duration::from_secs(60)); // longer than a launch may take
            ExitCode::FAILURE
        }
        ("systemd-run", ["--user", "--scope", "--quiet", "--collect", "--unit", _, "--", program, rest @ ..]) => {
            panic!("{}", Command::new(program).args(rest).exec())
        }
        ("systemctl", ["--user", "--no-ask-password", rest @ ..]) => match rest {
            _ if is("unit", "no manager") => fails("Failed to connect to bus: No medium found"),
            ["start", _] if is("unit", "hangs") => {
                std::thread::sleep(Duration::from_secs(60));
                ExitCode::FAILURE
            }
            ["daemon-reload"] => ExitCode::SUCCESS,
            ["reset-failed", unit] => fails(&format!("Failed to reset failed state of unit {unit}: Unit {unit} not loaded.")),
            ["start", _] if is("unit", "fails") || is("unit", "starts and fails") => {
                if is("unit", "starts and fails") {
                    start_the_unit(data);
                }
                fails("Job failed. See \"journalctl -xe\"")
            }
            ["show", ..] if is("unit", "starts and fails") => fails("Failed to connect to bus: No medium found"),
            // (as the real one: that is done if it runs, or seems to)
            ["start", _] => {
                // (`is slow`: at the last try it says that this is done once that is counted)
                let is_last = is("unit", "is slow") && data.join("v2/core/chosen/trial-1").exists();
                if !waits && (!data.join("tools/unit").exists() || end_of_the_unit(data, is("unit", "notices late")).is_some()) {
                    start_the_unit(data);
                }
                if is_last {
                    crate::rig::wait_for(&data.join("v2/core/chosen/trial-2"));
                }
                ExitCode::SUCCESS
            }
            ["show", "--property=ActiveState,MainPID,ExecMainStatus", _] if waits => {
                println!("ActiveState=activating\nMainPID=0\nExecMainStatus=0");
                ExitCode::SUCCESS
            }
            ["show", "--property=ActiveState,MainPID,ExecMainStatus", _] => {
                if !data.join("tools/unit").exists() {
                    start_the_unit(data); // (it has waited)
                }
                let (state, pid, code) = match end_of_the_unit(data, is("unit", "notices late")) {
                    None => ("active", fs::read_to_string(data.join("tools/unit")).unwrap(), 0),
                    Some(code) => (if code == 0 { "inactive" } else { "failed" }, "0".into(), code),
                };
                println!("ActiveState={state}\nMainPID={pid}\nExecMainStatus={code}");
                ExitCode::SUCCESS
            }
            _ => panic!("systemctl {words:?}"),
        },
        ("loginctl", ["show-user", user, "--property=Linger"]) => {
            assert_eq!(*user, rustix::process::getuid().to_string());
            match orders["linger"].as_str().unwrap_or("yes") {
                "nobody" => fails("Failed to get user: User ID 1000 is not logged in or lingering"),
                "no bus" => fails("Failed to connect to bus: No such file or directory"),
                "not booted" => fails("System has not been booted with systemd as init system (PID 1). Can't operate.\nFailed to connect to bus: Host is down"),
                "read only" | "says yes" => {
                    println!("Linger=no");
                    ExitCode::SUCCESS
                }
                state => {
                    println!("Linger={state}");
                    ExitCode::SUCCESS
                }
            }
        }
        ("loginctl", ["--no-ask-password", "enable-linger"]) if is("linger", "no") => {
            let mut orders = orders.clone();
            orders["linger"] = "yes".into();
            fs::write(data.join("stand-in.json"), orders.to_string()).unwrap();
            ExitCode::SUCCESS
        }
        ("loginctl", ["--no-ask-password", "enable-linger"]) if is("linger", "read only") => fails("Could not enable linger: Read-only file system"),
        ("loginctl", ["--no-ask-password", "enable-linger"]) if is("linger", "says yes") => ExitCode::SUCCESS,
        ("loginctl", ["--no-ask-password", "enable-linger"]) => fails("Could not enable linger: Interactive authentication required."),
        _ => panic!("{tool} {words:?}"),
    }
}

/// What the unit's `ExecStart` says.
fn start_the_unit(data: &Path) {
    let system = system(data);
    let run = places::folders(&system.account.unwrap().home).unwrap().run;
    let nothing = fs::File::options().read(true).write(true).open("/dev/null").unwrap();
    let unit = Start {
        program: &Cores::of(data).program(places::CURRENT, places::CORE),
        arguments: &["serve".as_ref(), "--run".as_ref(), run.as_ref(), "--data".as_ref(), data.as_ref()],
        environment: &[("BY", "the unit".as_ref())],
        folder: Path::new("/"),
        input: nothing.as_fd(),
        output: nothing.as_fd(),
        errors: nothing.as_fd(),
    }
    .alone()
    .unwrap();
    fs::write(data.join("tools/unit"), unit.to_string()).unwrap();
}

/// Has systemd's programs played.
pub fn with_tools(rig: Rig) -> Rig {
    let tools = rig.data.join("tools");
    fs::create_dir(&tools).unwrap();
    for name in ["systemctl", "systemd-run", "loginctl"] {
        let quoted = |path: &Path| format!("'{}'", path.to_str().unwrap().replace('\'', "'\\''"));
        fs::write(tools.join(name), format!("#!/bin/sh\nexec {} tool {name} {} \"$@\"\n", quoted(&std::env::current_exe().unwrap()), quoted(&rig.data))).unwrap();
        fs::set_permissions(tools.join(name), PermissionsExt::from_mode(0o755)).unwrap();
    }
    rig
}
/// What they were asked since the last time.
fn calls(rig: &Rig) -> Vec<String> {
    let path = rig.data.join("tools/calls");
    let calls = fs::read_to_string(&path).unwrap_or_default();
    if !calls.is_empty() {
        fs::remove_file(path).unwrap(); // (else somebody is about to write the first line)
    }
    calls.lines().map(|line| line.replace(&rig.family(), "OURS").replace(rig.root.path().to_str().unwrap(), "ROOT")).collect()
}

fn unit(rig: &Rig) -> std::path::PathBuf {
    rig.home.join(".config/systemd/user").join(format!("{}.unit.service", rig.family()))
}
fn text(rig: &Rig) -> String {
    unit_text(&rig.cores().program(places::CURRENT, places::CORE), &rig.run, &rig.data).unwrap()
}

const LINGER: &str = "loginctl show-user UID --property=Linger";

fn the_unit_is_for_the_accounts_own_folder_only() {
    let linger = LINGER.replace("UID", &rustix::process::getuid().to_string());
    let rig = with_tools(Rig::at_home());
    let package = small(&rig, "one");
    let install = || {
        let done = crate::installs::copy(&rig, &package).output().unwrap();
        assert!(done.status.success(), "{done:?}");
        fs::read_to_string(unit(&rig)).unwrap()
    };
    assert_eq!(install(), text(&rig));
    assert_eq!(unit(&rig).metadata().unwrap().permissions().mode() & 0o777, 0o644);
    assert_eq!(calls(&rig), ["systemctl --user --no-ask-password daemon-reload", &linger]);
    // the file is written anew, as it says, and what the user has beside it stays
    let own = unit(&rig).with_extension("service.d").join("own.conf");
    fs::create_dir(own.parent().unwrap()).unwrap();
    fs::write(&own, "[Service]\nNice=5\n").unwrap();
    fs::write(unit(&rig), "somebody's own").unwrap();
    assert_eq!(install(), text(&rig), "it is this version's again");
    assert!(text(&rig).lines().next().unwrap().contains("anew") && text(&rig).lines().next().unwrap().contains(".service.d/"));
    assert_eq!(fs::read_to_string(&own).unwrap(), "[Service]\nNice=5\n");
    assert_eq!(calls(&rig).len(), 2);

    // what a person should know doesn't keep a core from being installed
    rig.play(json!({ "unit": "no manager", "linger": "nobody" }));
    let done = rig.ask(&rig.package("two"), &["install"]);
    let notes = String::from_utf8(done.stderr).unwrap();
    assert!(done.status.success() && notes.contains("No medium found") && notes.contains("loginctl enable-linger"), "{notes}");

    let other = with_tools(Rig::new());
    let done = other.ask(&other.package("one"), &["install"]);
    let notes = String::from_utf8(done.stderr).unwrap();
    assert!(done.status.success() && notes.contains(&format!("{} isn't this account's own data folder, so the core gets no systemd unit", other.data.display())), "{notes}");
    other.launch().unwrap();
    assert!(!unit(&other).exists() && !other.home.join(".config").exists());
    assert!(calls(&other).iter().all(|call| call.starts_with("systemd-run ")), "nothing is asked about a unit");
}

fn the_core_is_the_unit_if_that_is_ours() {
    let rig = with_tools(Rig::at_home());
    let one = rig.install(&rig.package("one"));
    rig.update(&rig.package("two"));
    calls(&rig);
    // Whoever launches wants a core, however many have crashed in the last minute. (That fails here each time, as with a unit that
    // never ran.) And it is asked whose the core is that answers
    let all = ["reset-failed OURS.unit.service", "start OURS.unit.service", "show --property=ActiveState,MainPID,ExecMainStatus OURS.unit.service"];
    let asked_for = all.map(|words| format!("systemctl --user --no-ask-password {words}"));
    let said = rig.launch().unwrap();
    assert!(said.contains("started the core") && said.contains(&format!("systemd's unit {}.unit.service", rig.family())), "{said}");
    rig.check_one_of_each();
    let (scopes, asked): (Vec<_>, Vec<_>) = calls(&rig).into_iter().partition(|call| call.starts_with("systemd-run "));
    // (it is asked again every half second, as long as the core takes)
    let once = |mut asked: Vec<String>| {
        asked.dedup();
        asked
    };
    assert!(scopes.len() == 1 && scopes[0].starts_with("systemd-run --user --scope --quiet --collect --unit OURS.holder-"), "{scopes:?}");
    assert_eq!(once(asked), asked_for);
    assert_eq!(rig.starts()[0]["environment"]["BY"], json!("the unit"));

    // the user goes back to the one before. The unit starts whatever is current
    assert_eq!(rig.use_previous().unwrap(), one);
    rig.kill(rig.core());
    let starts = rig.wait_for_starts(2);
    rig.check_one_of_each();
    assert!(starts[1]["program"].as_str().unwrap().contains(&one) && starts[1]["environment"]["BY"] == json!("the unit"), "{}", starts[1]);
    assert_eq!(once(calls(&rig)), asked_for[1..], "what the holder starts by itself counts");

    // a unit that somebody else wrote stays, and isn't asked for
    let theirs = text(&rig).replace("Restart=on-failure", "Restart=no");
    fs::write(unit(&rig), &theirs).unwrap();
    rig.kill(rig.core());
    assert!(rig.wait_for_starts(3)[2]["environment"].get("BY").is_none());
    rig.check_one_of_each();
    assert!(calls(&rig).iter().all(|call| call.starts_with("systemd-run ")));
    assert_eq!(fs::read_to_string(unit(&rig)).unwrap(), theirs);
}

fn what_systemd_refuses_is_started_in_another_way() {
    let rig = with_tools(Rig::at_home());
    rig.install(&rig.package("one"));
    for how in ["fails", "no manager", "starts and fails"] {
        rig.play(json!({ "unit": how }));
        let before = rig.starts().len();
        let said = rig.launch().unwrap();
        rig.check_one_of_each();
        // the third one is started twice, since nobody can know better, and one of the two finds the other
        assert_eq!(rig.starts().len() - before, if how == "starts and fails" { 2 } else { 1 }, "{how}: {said}");
        let core = said.lines().last().unwrap();
        assert!(said.contains("systemd doesn't start") && core.contains("the core") && core.contains(&format!("(process {})", rig.core())), "{how}: {said}");
        rig.kill(rig.holder());
        rig.wait_until("the core ends without its holder", || rig.processes().is_empty());
    }
}

/// The user quits and opens Deckhand again, and the last core is still at its end: for systemd the unit runs. (A real core, whose
/// holder stands still.)
fn a_start_that_does_nothing_since_the_unit_still_ends_is_made_again() {
    for how in ["works", "notices late"] {
        let rig = with_tools(Rig::at_home());
        rig.play(json!({ "core": "serves", "unit": how }));
        rig.install(&rig.package("one"));
        rig.launch().unwrap();
        rig.wait_until("it is attached", || rig.log("holder.log").contains("a core attached"));
        let (holder, before) = (rig.holder(), rig.core());
        process::signal(holder, libc::SIGSTOP).unwrap();
        process::signal(before, libc::SIGTERM).unwrap();
        let socket = places::run_v2(&rig.run).join(places::CORE_SOCKET);
        rig.wait_until("nobody can come in any more", || !socket.exists());
        let said = std::thread::scope(|scope| {
            let launch = scope.spawn(|| rig.launch());
            std::thread::sleep(Duration::from_millis(150));
            process::signal(holder, libc::SIGCONT).unwrap();
            launch.join().unwrap()
        });
        let said = said.unwrap_or_else(|why| panic!("{how}: {why}"));
        rig.check_one_of_each();
        assert!(rig.core() != before && said.contains(&format!("(process {}, systemd's unit", rig.core())), "{how}: {said}");
        assert_eq!((rig.starts().len(), rig.starts()[1]["environment"]["BY"].as_str()), (2, Some("the unit")), "{how}: {said}");
    }
}

/// The user goes back to the core before while one is being started. The unit starts what is current then, a scope what was when it
/// was asked for, and it is told which one runs. Its holder is of the same version.
fn each_is_started_as_it_is_chosen_at_that_moment() {
    for has_unit in [true, false] {
        let rig = with_tools(if has_unit { Rig::at_home() } else { Rig::new() });
        let one = rig.install(&rig.package("one"));
        let two = rig.update(&rig.package("two"));
        rig.play(if has_unit { json!({ "unit": "waits" }) } else { json!({ "core": "waits" }) });
        calls(&rig);
        let said = std::thread::scope(|scope| {
            let launch = scope.spawn(|| rig.launch().unwrap());
            let is_asked_for = || fs::read_to_string(rig.data.join("tools/calls")).is_ok_and(|calls| calls.contains(" start "));
            rig.wait_until("the core is being started", || if has_unit { is_asked_for() } else { !rig.starts().is_empty() });
            assert_eq!(rig.use_previous().unwrap(), one);
            fs::write(rig.data.join("go-on"), "").unwrap();
            launch.join().unwrap()
        });
        rig.check_one_of_each();
        let [start] = &rig.starts()[..] else { panic!("one core was started") };
        let core = if has_unit { &one } else { &two };
        assert!(start["program"].as_str().unwrap().contains(core) && (start["environment"].get("BY").is_some() == has_unit), "{start}");
        assert!(said.contains(&format!("started the core of version {core} (process {}", rig.core())), "{said}");
        let holder = fs::read_link(format!("/proc/{}/exe", rig.holder())).unwrap();
        assert_eq!(holder, rig.cores().program(core, places::HOLDER));
    }
}

/// `launch` stands still meanwhile, so it sees it only as the other version.
fn a_core_in_a_scope_may_have_become_the_one_on_trial() {
    let rig = with_tools(Rig::new());
    rig.has(&["one"]);
    let two = rig.install(&rig.package("two"));
    rig.play(json!({ "core": "serves", "scope": "is slow" }));
    let launch = rig.command(&rig.cores().program(places::CURRENT, places::CORE), &["launch"]).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    let pid = Pid::from_child(&launch);
    rig.wait_until("systemd-run has begun", || rig.data.join("tools/calls").exists());
    process::signal(pid, libc::SIGSTOP).unwrap();
    rig.wait_until("the one on trial serves", || crate::core::answers(&rig));
    let core = rig.core();
    process::signal(pid, libc::SIGCONT).unwrap();
    let said = said(launch.wait_with_output().unwrap()).unwrap();
    assert!(!said.contains("started directly"), "{said}");
    assert_eq!((rig.core(), rig.trial()), (core, Some((two, 1))));
}

/// It says that the unit is started when the last try is counted already: that wasn't the current one, which serves then. And before it
/// says that the unit has failed, it has started it again and again, and that takes most of a launch's 15 s: it isn't asked for it twice.
fn what_systemd_says_late_misleads_no_launch() {
    for (how, [first, second], sentence, tries) in [("is slow", ["serves", "ends"], "didn't work here, so", places::CHANCES), ("tries again", ["ends", "serves"], "is started without it", 1)] {
        let rig = with_tools(Rig::at_home());
        let [one, two] = ["one", "two"].map(|name| rig.install(&rig.package(name)));
        rig.play(json!({ "cores": { &one: first, &two: second }, "unit": how }));
        let said = rig.launch().unwrap();
        assert!(said.contains(sentence) && rig.trial() == Some((two, tries)), "{how}: {said}");
        let asked = calls(&rig).iter().filter(|call| call.contains(" start ")).count();
        assert!(how == "is slow" || asked == 1, "{how}: it was asked {asked} times: {said}");
    }
}

fn a_unit_that_cannot_be_read_holds_nobody_up() {
    let rig = with_tools(Rig::at_home());
    rig.install(&rig.package("one"));
    let elsewhere = rig.root.path().join("elsewhere");
    fs::write(&elsewhere, text(&rig)).unwrap();
    let pipe = || rustix::fs::mknodat(rustix::fs::CWD, unit(&rig), rustix::fs::FileType::Fifo, rustix::fs::Mode::RUSR | rustix::fs::Mode::WUSR, 0).unwrap();
    let plant: [(&str, &dyn Fn()); 4] = [
        ("a pipe", &pipe),
        ("a link", &|| symlink(&elsewhere, unit(&rig)).unwrap()),
        ("a folder", &|| fs::create_dir(unit(&rig)).unwrap()),
        ("endless", &|| fs::File::create(unit(&rig)).unwrap().set_len(1 << 40).unwrap()),
    ];
    for (n, (what, plant)) in plant.into_iter().enumerate() {
        fs::remove_file(unit(&rig)).unwrap();
        plant();
        rig.launch().unwrap_or_else(|why| panic!("{what}: {why}"));
        rig.check_one_of_each();
        assert!(rig.starts()[n]["environment"].get("BY").is_none(), "{what}: it isn't ours");
        rig.kill(rig.holder());
        rig.wait_until("the core ends without its holder", || rig.processes().is_empty());
        if what == "a folder" {
            fs::remove_dir(unit(&rig)).and_then(|()| fs::write(unit(&rig), "")).unwrap();
        }
    }
}

fn a_program_is_in_a_scope_of_its_own_or_started_directly() {
    let rig = with_tools(Rig::new());
    rig.has(&["one"]);
    calls(&rig);
    // (each name ends with random digits)
    let names = |calls: &[String]| calls.iter().map(|call| call.split(' ').nth(6).unwrap().rsplit_once('-').unwrap().0.to_owned()).collect::<Vec<_>>();
    for (how, sentence) in [("works", None), ("fails", Some("No medium found")), ("hangs", Some("systemd-run took too long"))] {
        rig.play(json!({ "scope": how }));
        if how == "hangs" {
            rig.waits(json!({ "system": 300 }));
        }
        let before = rig.log("core.log").len();
        let said = rig.launch().unwrap();
        rig.check_one_of_each();
        // of the holder the core says it
        let its = &rig.log("core.log")[before..];
        for said in [&said[..], its] {
            assert_eq!(said.matches("is started directly, since the system refused").count(), usize::from(sentence.is_some()), "{said}");
            assert!(sentence.is_none_or(|sentence| said.contains(sentence)), "{said}");
        }
        assert_eq!([&said[..], its].map(|said| said.contains("its sessions can end when you log out")), [false, sentence.is_some()], "{said}{its}");
        let asked = calls(&rig);
        assert_eq!(names(&asked), ["OURS.core", "OURS.holder"], "{asked:?}");
        rig.kill(rig.holder());
        rig.wait_until("the core ends without its holder", || rig.processes().is_empty());
    }
}

/// What the first version's unit had to say, and why (`src/core/systemd_unit_test.odin`). Written down here, and not taken from the
/// program.
fn the_unit_says_what_the_first_versions_did() {
    let core = Path::new("/home/u/.local/share/deckhand/v2/core/chosen/current/deckhand-core-serve");
    let text = unit_text(core, Path::new("/home/u/.local/state/deckhand/run"), Path::new("/home/u/.local/share/deckhand")).unwrap();
    let mut section = "";
    let lines: Vec<_> = text
        .lines()
        .filter_map(|line| {
            if line.starts_with('[') {
                section = line;
            }
            (!line.starts_with(['[', '#']) && !line.is_empty()).then_some((section, line))
        })
        .collect();
    for wanted in [
        // a core that always fails isn't started for ever
        ("[Unit]", "StartLimitIntervalSec=60"),
        ("[Unit]", "StartLimitBurst=5"),
        // a program that can't be run is a start that fails, and then it is started in another way
        ("[Service]", "Type=exec"),
        ("[Service]", r#"ExecStart="/home/u/.local/share/deckhand/v2/core/chosen/current/deckhand-core-serve" serve --run "/home/u/.local/state/deckhand/run" --data "/home/u/.local/share/deckhand""#),
        ("[Service]", "Restart=on-failure"),
        ("[Service]", "RestartSec=2"),
        // wrong arguments, and another core that runs
        ("[Service]", "RestartPreventExitStatus=2 3"),
        // the sessions aren't its own
        ("[Service]", "KillMode=process"),
    ] {
        assert_eq!(lines.iter().filter(|line| **line == wanted).count(), 1, "{wanted:?}: {text}");
    }
    assert!(!text.contains("[Install]"), "nobody enables it: it is started when it is needed");
}

/// What it would read wrongly is started without it, and all else reaches the program as it is.
fn systemd_reads_any_path_as_it_is() {
    let folder = tempfile::tempdir().unwrap();
    let units = ["a b", "100%h %% %", "it's \"quoted\"", "back\\slash\\n", "é 日本", "semi;colon #1", "$HOME ${X} $$"].into_iter().enumerate().map(|(n, name)| {
        let place = folder.path().join(name);
        fs::create_dir(&place).unwrap();
        // where it can't say the program, it can say the folders
        let can_say = !name.contains(['$', '\'', '"', '\\']);
        let program = if can_say { place.join(places::CORE) } else { folder.path().join(format!("program {n}")) };
        assert_eq!(unit_text(&place.join(places::CORE), &place, &place).is_ok(), can_say, "{name}");
        let unit = folder.path().join(format!("u{n}.service"));
        fs::write(&unit, unit_text(&program, &place, &place).unwrap()).unwrap();
        (name, program, unit)
    });
    let units: Vec<_> = units.collect();
    // what it says of each of these units. (It also complains of the machine's own)
    let verify = || {
        let done = Command::new("systemd-analyze").args(["verify", "--man=no"]).args(units.iter().map(|(.., unit)| unit)).output().expect("systemd-analyze is needed for this");
        let said = String::from_utf8_lossy(&done.stderr).into_owned();
        let of_one = |unit: &Path| said.lines().filter(|line| line.contains(unit.file_name().unwrap().to_str().unwrap())).collect::<Vec<_>>().join("\n");
        (done.status.success(), units.iter().map(|(.., unit)| of_one(unit)).collect::<Vec<_>>())
    };
    // it names the program that it looked for
    let (is_fine, all) = verify();
    assert!(!is_fine);
    for ((name, program, _), said) in units.iter().zip(all) {
        assert!(said.contains(program.to_str().unwrap()), "{name}: {said}");
        fs::copy("/usr/bin/true", program).unwrap();
    }
    assert_eq!(verify(), (true, vec![String::new(); units.len()]));
}

fn linger_is_told_and_never_forced() {
    let rig = with_tools(Rig::new());
    // what it prints, whether it succeeds, and what it was asked
    let ask = |state: &str, words: &[&str]| {
        rig.play(json!({ "linger": state }));
        let done = rig.ask(&std::env::current_exe().unwrap(), words);
        let [printed, sentence] = [done.stdout, done.stderr].map(|text| String::from_utf8(text).unwrap());
        let asked: Vec<_> = calls(&rig).iter().map(|call| call.split(' ').find(|word| word.contains("-user") || word.contains("-linger")).unwrap().to_owned()).collect();
        (printed.trim_end().to_owned(), done.status.success(), sentence, asked)
    };
    for (state, told) in [("yes", "on"), ("no", "off"), ("nobody", "off"), ("no bus", "unknown"), ("not booted", "unknown"), ("maybe", "unknown")] {
        assert_eq!(ask(state, &["linger"]), (told.into(), true, String::new(), vec!["show-user".into()]), "{state}");
    }
    let (look, enable) = ("show-user", "enable-linger");
    let refused = "doesn't allow it without a password. Turn it on yourself: loginctl enable-linger";
    let cases: [(&str, &str, &str, &[&str]); 8] = [
        ("read only", "off", "couldn't be turned on: loginctl failed (1): Could not enable linger: Read-only file system", &[look, enable, look]),
        ("says yes", "off", "says that it is done, and it isn't", &[look, enable, look]),
        ("yes", "on", "", &[look]),
        ("no", "on", "", &[look, enable, look]),
        ("nobody", "off", refused, &[look, enable, look]),
        ("no bus", "unknown", "couldn't be found out: loginctl failed (1): Failed to connect to bus", &[look, enable, look]),
        ("maybe", "unknown", "couldn't be found out: loginctl says Linger=maybe", &[look, enable, look]),
        ("not booted", "unknown", "there is no login manager here", &[look]),
    ];
    for (state, told, sentence, asked) in cases {
        let (printed, is_done, said, calls) = ask(state, &["linger", "--enable"]);
        assert_eq!((printed.as_str(), is_done, calls), (told, told == "on", asked.iter().map(|word| word.to_string()).collect()), "{state}: {said}");
        assert!(said.contains(sentence) && said.is_empty() == sentence.is_empty(), "{state}: {said}");
    }
    fs::remove_file(rig.data.join("tools/loginctl")).unwrap();
    let (printed, is_done, said, _) = ask("yes", &["linger", "--enable"]);
    assert!(printed == "unknown" && !is_done && said.contains("there is no login manager here"), "{printed} {said}");
}

/// The launcher is killed while it waits for `systemd-run`, which starts the core all the same, and later than the next launcher
/// starts another one.
fn a_start_that_comes_late_is_no_second_one() {
    let rig = with_tools(Rig::new());
    rig.has(&["one"]);
    rig.play(json!({ "scope": "is slow" }));
    calls(&rig);
    let mut launcher = rig.command(&rig.cores().program(places::CURRENT, places::CORE), &["launch"]).spawn().unwrap();
    rig.wait_until("systemd-run is at it", || !calls(&rig).is_empty());
    launcher.kill().unwrap();
    launcher.wait().unwrap();
    rig.play(json!({ "scope": "works" }));
    let said = rig.never_two(|| {
        let said = rig.launch().unwrap();
        rig.wait_until("the late one has come", || rig.processes().iter().all(|(_, arguments)| !arguments.contains(" tool systemd-run ")));
        rig.check_one_of_each(); // (it waits a while for the other one before it ends)
        said
    });
    assert!(said.contains(&format!("(process {}", rig.core())), "{said}");
}

fn twenty_launches_at_once_start_one_of_each_however_slow_systemd_is() {
    let rig = with_tools(Rig::new());
    rig.has(&["one"]);
    rig.play(json!({ "scope": "is slow" }));
    let program = rig.cores().program(places::CURRENT, places::CORE);
    let done: Vec<_> = rig.never_two(|| {
        let all: Vec<_> = (0..20).map(|_| rig.command(&program, &["launch"]).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap()).collect();
        let done = all.into_iter().map(|one| said(one.wait_with_output().unwrap()).unwrap()).collect();
        rig.check_one_of_each();
        done
    });
    let core = format!("the core runs already (process {})", rig.core());
    assert_eq!(done.iter().filter(|said| **said == core).count(), 19, "{done:?}");
}
