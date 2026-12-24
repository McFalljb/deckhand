//! Linux: the core's unit, and scopes. **The programs that would ask this user's systemd are played,** and note down what they
//! were asked. The real ones run on GitHub's machine only (`tests/linux-systemd-check.sh --real`).

use std::fs;
use std::io::Write;
use std::os::fd::AsFd;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, ExitCode};
use std::time::{Duration, Instant};

use deckhand_os::places::{self, Cores};
use deckhand_os::start::Start;
use deckhand_serve::launch::systemd::unit_text;
use serde_json::{Value, json};

use crate::installs::small;
use crate::rig::Rig;
use crate::stand_in::system;

pub const TESTS: &[(&str, fn())] = &[
    ("the_unit_is_for_the_accounts_own_folder_only", the_unit_is_for_the_accounts_own_folder_only),
    ("the_core_is_the_unit_if_that_is_ours_and_meant", the_core_is_the_unit_if_that_is_ours_and_meant),
    ("what_systemd_refuses_is_started_in_another_way", what_systemd_refuses_is_started_in_another_way),
    ("a_program_is_in_a_scope_of_its_own_or_started_directly", a_program_is_in_a_scope_of_its_own_or_started_directly),
    ("systemd_reads_any_path_as_it_is", systemd_reads_any_path_as_it_is),
    ("linger_is_told_and_never_forced", linger_is_told_and_never_forced),
];

/// `tool NAME DATA WORD...`: one of systemd's programs.
pub fn tool(tool: &str, data: &Path, words: &[&str]) -> ExitCode {
    let mut calls = fs::File::options().create(true).append(true).open(data.join("tools/calls")).unwrap();
    calls.write_all(format!("{tool} {}\n", words.join(" ")).as_bytes()).unwrap();
    let orders: Value = serde_json::from_slice(&fs::read(data.join("stand-in.json")).unwrap()).unwrap();
    let fails = |why: &str| {
        eprintln!("{why}");
        ExitCode::FAILURE
    };
    let is = |name: &str, how: &str| orders[name].as_str() == Some(how);
    match (tool, words) {
        ("systemd-run", _) if is("scope", "fails") => fails("Failed to connect to bus: No medium found"),
        ("systemd-run", _) if is("scope", "hangs") => {
            std::thread::sleep(Duration::from_secs(60));
            ExitCode::FAILURE
        }
        ("systemd-run", ["--user", "--scope", "--quiet", "--collect", "--unit", _, "--", program, rest @ ..]) => {
            panic!("{}", Command::new(program).args(rest).exec())
        }
        ("systemctl", ["--user", "--no-ask-password", rest @ ..]) => match rest {
            _ if is("unit", "no manager") => fails("Failed to connect to bus: No medium found"),
            ["daemon-reload"] | ["stop", _] => ExitCode::SUCCESS,
            ["start", _] if is("unit", "fails") || is("unit", "comes later") => {
                if is("unit", "comes later") {
                    start_the_unit(data);
                }
                fails("Job failed. See \"journalctl -xe\"")
            }
            ["start", _] => {
                start_the_unit(data);
                ExitCode::SUCCESS
            }
            ["show", "--property=ActiveState", "--value", _] => {
                println!("{}", if is("unit", "fails") { "failed" } else { "activating" });
                ExitCode::SUCCESS
            }
            _ => panic!("systemctl {words:?}"),
        },
        ("loginctl", ["show-user", user, "--property=Linger"]) => {
            assert_eq!(*user, rustix::process::getuid().to_string());
            match orders["linger"].as_str().unwrap_or("yes") {
                "nobody" => fails("Failed to get user: User ID 1000 is not logged in or lingering"),
                "none" => fails("Failed to connect to bus: No such file or directory"),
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
        ("loginctl", ["--no-ask-password", "enable-linger"]) => fails("Could not enable linger: Interactive authentication required."),
        _ => panic!("{tool} {words:?}"),
    }
}

/// What the unit's `ExecStart` says.
fn start_the_unit(data: &Path) {
    let system = system(data);
    let run = places::run_folder(data, &system.account.home);
    let nothing = fs::File::options().read(true).write(true).open("/dev/null").unwrap();
    Start {
        program: &Cores::of(data).program("current", places::CORE),
        arguments: &["serve".as_ref(), "--run".as_ref(), run.as_ref(), "--data".as_ref(), data.as_ref()],
        environment: &[("BY", "the unit".as_ref())],
        input: nothing.as_fd(),
        output: nothing.as_fd(),
    }
    .alone()
    .unwrap();
}

/// Has systemd's programs played.
fn with_tools(rig: Rig) -> Rig {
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
    let _ = fs::remove_file(path);
    calls.lines().map(|line| line.replace(&rig.family(), "OURS").replace(rig.root.path().to_str().unwrap(), "ROOT")).collect()
}

fn unit(rig: &Rig) -> std::path::PathBuf {
    rig.home.join(".config/systemd/user").join(format!("{}.unit.service", rig.family()))
}
fn text(rig: &Rig) -> String {
    unit_text(&rig.cores().program("current", places::CORE), &rig.run, &rig.data).unwrap()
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
    fs::write(unit(&rig), "somebody's own").unwrap();
    assert_eq!(install(), text(&rig), "it is this version's again");
    assert_eq!(calls(&rig).len(), 2);

    // what a person should know doesn't keep a core from being installed
    rig.play(json!({ "unit": "no manager", "linger": "nobody" }));
    let done = rig.ask(&rig.package("two"), &["install"]);
    let notes = String::from_utf8(done.stderr).unwrap();
    assert!(done.status.success() && notes.contains("No medium found") && notes.contains("loginctl enable-linger"), "{notes}");

    let other = with_tools(Rig::new());
    other.install(&other.package("one"));
    other.launch().unwrap();
    assert!(!unit(&other).exists() && !other.home.join(".config").exists());
    assert!(calls(&other).iter().all(|call| call.starts_with("systemd-run ")), "nothing is asked about a unit");
}

fn the_core_is_the_unit_if_that_is_ours_and_meant() {
    let rig = with_tools(Rig::at_home());
    let one = rig.install(&rig.package("one"));
    rig.install(&rig.package("two"));
    calls(&rig);
    let start = "systemctl --user --no-ask-password start OURS.unit.service";
    let said = rig.launch().unwrap();
    assert!(said.contains("started the core") && said.contains(&format!("systemd's unit {}.unit.service", rig.family())), "{said}");
    rig.check_one_of_each();
    let asked = calls(&rig);
    assert!(asked[0].starts_with("systemd-run --user --scope --quiet --collect --unit OURS.holder-"), "{asked:?}");
    assert_eq!(asked[1..], [start]);
    assert_eq!(rig.starts()[0]["environment"]["BY"], json!("the unit"));

    // the one before is meant: the unit would start the other one
    rig.cores().use_previous().unwrap();
    rig.kill(rig.core());
    let starts = rig.wait_for_starts(2);
    rig.check_one_of_each();
    assert!(starts[1]["program"].as_str().unwrap().contains(&one) && starts[1]["environment"].get("BY").is_none(), "{}", starts[1]);
    let asked = calls(&rig);
    assert_eq!(asked[0], "systemctl --user --no-ask-password stop OURS.unit.service");
    assert!(asked[1].starts_with("systemd-run --user --scope --quiet --collect --unit OURS.core-") && asked.len() == 2, "{asked:?}");

    // a unit that somebody else wrote stays, and isn't asked for
    fs::remove_file(rig.cores().use_previous_mark()).unwrap();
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
    for (n, (how, by_unit)) in [("fails", false), ("no manager", false), ("comes later", true)].into_iter().enumerate() {
        rig.play(json!({ "unit": how }));
        let said = rig.launch().unwrap();
        rig.check_one_of_each();
        assert_eq!(said.contains("systemd doesn't start"), !by_unit, "{how}: {said}");
        let starts = rig.starts();
        assert_eq!((starts.len(), starts[n]["environment"].get("BY").is_some()), (n + 1, by_unit), "{how}: never two");
        rig.kill(rig.holder());
        rig.wait_until("the core ends without its holder", || rig.processes().is_empty());
    }
}

fn a_program_is_in_a_scope_of_its_own_or_started_directly() {
    let rig = with_tools(Rig::new());
    rig.install(&rig.package("one"));
    calls(&rig);
    // (each name ends with random digits)
    let names = |calls: &[String]| calls.iter().map(|call| call.split(' ').nth(6).unwrap().rsplit_once('-').unwrap().0.to_owned()).collect::<Vec<_>>();
    for (how, sentence) in [("works", None), ("fails", Some("No medium found")), ("hangs", Some("systemd-run took too long"))] {
        rig.play(json!({ "scope": how }));
        let begin = Instant::now();
        let said = rig.launch().unwrap();
        assert!(begin.elapsed() < Duration::from_secs(10), "{how}: {:?}", begin.elapsed());
        rig.check_one_of_each();
        assert_eq!(said.matches("is started directly, since the system refused").count(), if sentence.is_some() { 2 } else { 0 }, "{said}");
        assert!(sentence.is_none_or(|sentence| said.contains(sentence)), "{said}");
        let asked = calls(&rig);
        assert_eq!(names(&asked), ["OURS.holder", "OURS.core"], "{asked:?}");
        rig.kill(rig.holder());
        rig.wait_until("the core ends without its holder", || rig.processes().is_empty());
    }
}

/// What it would read wrongly is started without it, and all else reaches the program as it is.
fn systemd_reads_any_path_as_it_is() {
    let folder = tempfile::tempdir().unwrap();
    for (n, name) in ["a b", "100%h %% %", "it's \"quoted\"", "back\\slash\\n", "é 日本", "semi;colon #1", "$HOME ${X} $$"].into_iter().enumerate() {
        let place = folder.path().join(name);
        fs::create_dir(&place).unwrap();
        // where it can't say the program, it can say the folders
        let can_say = !name.contains(['$', '\'', '"', '\\']);
        let program = if can_say { place.join(places::CORE) } else { folder.path().join(format!("program {n}")) };
        assert_eq!(unit_text(&place.join(places::CORE), &place, &place).is_ok(), can_say, "{name}");
        let text = unit_text(&program, &place, &place).unwrap();
        let unit = folder.path().join(format!("u{n}.service"));
        fs::write(&unit, &text).unwrap();
        let verify = || {
            let done = Command::new("systemd-analyze").args(["verify", "--man=no"]).arg(&unit).output().expect("systemd-analyze is needed for this");
            (done.status.success(), String::from_utf8_lossy(&done.stderr).into_owned())
        };
        // it names the program that it looked for
        let (is_fine, said) = verify();
        assert!(!is_fine && said.contains(program.to_str().unwrap()), "{name}: {said}");
        fs::copy("/usr/bin/true", &program).unwrap();
        assert_eq!(verify(), (true, String::new()), "{name}");
    }
}

fn linger_is_told_and_never_forced() {
    let rig = with_tools(Rig::new());
    let ask = |words: &[&str]| {
        // (it takes no folder: the test gives one, to know whose it is)
        let system = system(&rig.data);
        let deckhand_serve::launch::system::Manager::Systemd { loginctl, .. } = &system.manager else { unreachable!() };
        let until = Instant::now() + Duration::from_secs(5);
        if words.is_empty() { deckhand_serve::launch::systemd::linger(&system, loginctl, until).name() } else { deckhand_serve::launch::systemd::enable_linger(&system, loginctl, until).name() }
    };
    for (state, told, then) in [("yes", "on", "on"), ("no", "off", "on"), ("nobody", "off", "off"), ("none", "unknown", "unknown"), ("maybe", "unknown", "unknown")] {
        rig.play(json!({ "linger": state }));
        assert_eq!(ask(&[]), told, "{state}");
        assert_eq!(ask(&["--enable"]), then, "{state}");
    }
    assert!(calls(&rig).iter().all(|call| call.starts_with("loginctl ")));
    fs::remove_dir_all(rig.data.join("tools")).unwrap();
    assert_eq!(ask(&[]), "unknown", "there is no such program");
}
