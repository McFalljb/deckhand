//! macOS: the holder and the core as jobs of the real launchd, under a label that only this test has. They are taken out
//! whatever becomes of the test ([`take_out_all`], which `rig.rs` calls). `TMPDIR` can't be on a disk image for this: such a
//! disk has no owners, and launchd takes no property list from there.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::process::Command;

use deckhand_serve::launch::launchd::{ended, family};
use deckhand_serve::launch::login;
use serde_json::json;

use crate::rig::Rig;
use crate::stand_in::system;

pub const TESTS: &[(&str, fn())] = &[
    ("each_is_a_job_of_launchds_and_ended_ones_are_taken_out", each_is_a_job_of_launchds_and_ended_ones_are_taken_out),
    ("what_launchd_refuses_is_started_directly_but_from_a_login_that_has_ended", what_launchd_refuses_is_started_directly_but_from_a_login_that_has_ended),
];

fn launchctl(words: &[&str]) -> String {
    String::from_utf8(Command::new("/bin/launchctl").args(words).output().unwrap().stdout).unwrap()
}

/// The labels that begin so, with the number of each one's program.
fn jobs(prefix: &str) -> Vec<(String, Option<i32>)> {
    let of_a_line = |line: &str| {
        let words: Vec<_> = line.split('\t').collect();
        let [pid, _, label] = words[..] else { return None };
        label.starts_with(prefix).then(|| (label.to_owned(), pid.parse().ok()))
    };
    launchctl(&["list"]).lines().filter_map(of_a_line).collect()
}

pub fn take_out_all(test: &str) {
    assert!(test.starts_with("dev.deckhand.test.") && test.len() > 22, "never anybody else's: {test}");
    let mut all = jobs(&format!("{test}."));
    // if one is this process, it comes last: it ends with that
    all.sort_by_key(|(_, pid)| *pid == Some(std::process::id() as i32));
    for (label, _) in all {
        launchctl(&["bootout", &format!("gui/{}/{label}", rustix::process::getuid())]);
    }
}

fn each_is_a_job_of_launchds_and_ended_ones_are_taken_out() {
    let rig = Rig::new();
    rig.play(json!({ "manager": "launchd" }));
    rig.install(&rig.package("it's \"one\" & é"));
    let names = system(&rig.data).names;
    let [holders, cores] = [names.holder_jobs, names.core_jobs].map(|prefix| family(prefix, &rig.run));
    let said = rig.launch().unwrap();
    rig.check_one_of_each();
    let (holder, core) = (rig.holder(), rig.core());
    let number = |pid: rustix::process::Pid| Some(pid.as_raw_nonzero().get());
    assert!(!said.contains("directly") && said.contains("launchd's job"), "{said}");
    assert!(rig.log("core.log").contains("launchd's job"), "the core started the holder: {}", rig.log("core.log"));
    assert_eq!(jobs(&holders).iter().map(|(_, pid)| *pid).collect::<Vec<_>>(), [number(holder)], "the job is the holder itself");
    assert_eq!(jobs(&cores).iter().map(|(_, pid)| *pid).collect::<Vec<_>>(), [number(core)]);
    assert_eq!(rig.starts()[0]["parent"], json!(1));
    assert!(rig.log("holder.log").contains(&format!("process {} is responsible", holder.as_raw_nonzero())), "macOS asks about Deckhand Core: {}", rig.log("holder.log"));

    // the holder starts the core that crashed in the same way, and the job that is over goes
    let (old, _) = jobs(&cores).remove(0);
    rig.kill(core);
    rig.wait_for_starts(2);
    rig.check_one_of_each();
    rig.wait_until("only the new job is there", || jobs(&cores).iter().map(|(_, pid)| *pid).collect::<Vec<_>>() == [number(rig.core())]);
    assert!(jobs(&cores).iter().all(|(label, _)| *label != old));
    let starts = rig.starts();
    // launchd adds a few of its own, which say where they come from
    let plain = |start: &serde_json::Value| {
        let mut all = start["environment"].as_object().unwrap().clone();
        all.retain(|name, _| !name.starts_with("XPC_") && !name.starts_with("__CF") && name != "OSLogRateLimit" && name != "SSH_AUTH_SOCK" && name != "TMPDIR");
        all.into_iter().map(|(name, _)| name).collect::<Vec<_>>()
    };
    assert_eq!((plain(&starts[0]), &starts[1]["parent"]), (["HOME", "LOGNAME", "PATH", "SHELL", "USER"].map(String::from).to_vec(), &json!(1)));
    assert_eq!(plain(&starts[1]), plain(&starts[0]));

    // a core that ends at once: launchd says how, and the next launch takes the job out
    rig.kill(rig.holder());
    rig.wait_until("the core ends without its holder", || rig.processes().is_empty());
    rig.play(json!({ "core": "ends" }));
    for _ in 0..2 {
        let why = rig.launch().unwrap_err();
        assert!(why.contains("ended at once (exit status: 7)") && why.contains("the core's store is broken"), "{why}");
        assert_eq!(jobs(&cores).len(), 1);
    }
    rig.play(json!({ "core": "runs" }));
    rig.launch().unwrap();
    let listed = launchctl(&["list"]);
    assert_eq!(ended(&listed, &[holders, cores]), <[&str; 0]>::default());
}

/// Here `launchctl` is played: it refuses every job, and notes down what it was asked.
fn what_launchd_refuses_is_started_directly_but_from_a_login_that_has_ended() {
    let rig = Rig::new();
    rig.install(&rig.package("one"));
    let tools = rig.data.join("tools");
    fs::create_dir(&tools).unwrap();
    let refuse_with = |error: &str| {
        let calls = tools.join("calls");
        let _ = fs::remove_file(&calls);
        let script = format!("#!/bin/sh\necho \"$*\" >> '{}'\n[ \"$1\" != bootstrap ] || {{ echo 'Bootstrap failed: {error}' >&2; exit 1; }}\n", calls.display());
        fs::write(tools.join("launchctl"), script).unwrap();
        fs::set_permissions(tools.join("launchctl"), PermissionsExt::from_mode(0o700)).unwrap();
        calls
    };
    // from a login at the screen it means that this one has ended, and what is started there finds no accounts and no DNS.
    // From any other login it can mean something else
    refuse_with("141: Reentrancy avoided");
    if login::own().at_the_screen == Some(true) {
        let why = rig.launch().unwrap_err();
        assert!(why.contains("from a login that has ended") && why.contains("Open Deckhand again"), "{why}");
        assert_eq!((rig.processes(), rig.starts()), (vec![], vec![]));
    } else {
        assert!(rig.launch().unwrap().contains("started the core"));
        rig.kill(rig.holder());
        rig.wait_until("the core ends without its holder", || rig.processes().is_empty());
    }

    let calls = refuse_with("5: Input/output error");
    let said = rig.launch().unwrap();
    rig.check_one_of_each();
    for said in [said, rig.log("core.log")] {
        assert!(said.contains("is started directly, since the system refused: launchctl failed"), "{said}");
    }
    // one that was refused is taken out, by its own label
    let calls = fs::read_to_string(calls).unwrap();
    let out: Vec<_> = calls.lines().filter_map(|line| line.strip_prefix("bootout ")?.rsplit('/').next()).collect();
    assert_eq!(out.len(), 2, "{calls}");
    assert!(out.iter().all(|label| calls.contains(&format!("job-{label}.plist"))), "{calls}");
}
