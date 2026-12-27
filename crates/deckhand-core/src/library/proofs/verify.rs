//! The preview is inert, including in a project with a git. A pass is for one commit and one text.
use super::{skills::run, *};
use crate::{launch, workspace::testing::adds};
use deckhand_protocol::command::library::{CheckState, SkillVerify};
use std::{fs, os::unix::fs::PermissionsExt, process::Command};
fn preview(project: ProjectId) -> SkillVerify {
    SkillVerify { skill: "test".parse().unwrap(), project: Some(project), run: None, checks: None }
}
fn skill(check: &str) -> String {
    a_skill("test", "").replace("## Error Recovery", &format!("## Verify\n- {check}\n\n## Error Recovery\nverify: sh -c bad"))
}
#[test]
fn preview_validates_every_operand_and_starts_nothing() {
    let (mut desk, [site, ..]) = a_desk();
    let mut user = desk.window();
    let disk = files(&desk);
    for bad in [
        "sh -c true",
        "git status",
        "/bin/true",
        "../test",
        "./a/../test",
        "./test x --help",
        "./test 'x; echo'",
        "./test x /tmp",
        "pytest x @args",
        "go test example.com",
        "make test A=B",
        "cargo test --foo",
        "./test 'unclosed",
    ] {
        disk.put(skill_file("test"), skill(bad));
        let mut cmd = preview(site);
        let shown = run(&mut desk, &mut user, cmd.clone()).unwrap();
        assert!(!shown.problems.is_empty(), "{bad}");
        cmd.run = Some(true);
        cmd.checks = Some(shown.digest);
        assert!(run(&mut desk, &mut user, cmd).is_err());
    }
    disk.put(skill_file("test"), skill("`./test 'two words'`\nverify: `go test ./...`\n```\nmake test\n```"));
    let shown = run(&mut desk, &mut user, preview(site)).unwrap();
    assert_eq!(shown.checks, [vec!["./test", "two words"], vec!["go", "test", "./..."], vec!["make", "test"]]);
    disk.put(skill_file("test"), skill("cargo check").replace("- cargo check", "Run the test suite:\n```\ncargo check\n```"));
    let prose = run(&mut desk, &mut user, preview(site)).unwrap();
    assert!(prose.problems.is_empty() && prose.checks == [vec!["cargo", "check"]]);
    let mut browser = desk.browser();
    assert!(run(&mut desk, &mut browser, preview(site)).is_err());
}

#[test]
fn real_detached_run_drains_redacts_and_expires() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let home = root.join(&HOME[1..]);
    let repo = home.join("work");
    let managed = home.join("skills/test");
    fs::create_dir_all(&repo).unwrap();
    fs::create_dir_all(&managed).unwrap();
    let path = std::env::var("PATH").unwrap();
    let git = |args: &[&str]| {
        let did = Command::new("git")
            .env_clear()
            .env("HOME", &home)
            .env("PATH", &path)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .current_dir(&repo)
            .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
            .args(args)
            .output()
            .unwrap();
        assert!(did.status.success(), "{:?}", did.stderr);
    };
    let script = repo.join("test");
    let secret = concat!("password", "=hunter2");
    fs::write(&script,format!("#!/bin/sh\nset -eu\ntest \"$1\" = 'two words'\ntest -d .git\n! git symbolic-ref -q HEAD || exit 2\npwd > \"$HOME/ran\"\ntouch tracked\nyes 'some output' | head -n 12000\necho {secret} >&2\necho finish\nsleep 3 &\n")).unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
    fs::write(repo.join("fail"), "#!/bin/sh\npwd > \"$HOME/ran\"\necho failed >&2\nexit 9\n").unwrap();
    fs::set_permissions(repo.join("fail"), fs::Permissions::from_mode(0o755)).unwrap();
    git(&["init", "-q"]);
    git(&["add", "test", "fail"]);
    git(&["commit", "-qm", "first"]);
    let file = managed.join("SKILL.md");
    let raw = skill("./test 'two words'\n- ./test 'two words'");
    fs::write(&file, &raw).unwrap();
    let mut desk = Desk::on_this_machine(&root);
    let mut user = desk.window();
    let folders = Folders { skills: Some(place(home.join("skills").to_str().unwrap())), ..Default::default() };
    let env = |cx: &mut Cx<'_>, path: String| launch::users_environment(cx, [("HOME".into(), home.to_str().unwrap().into()), ("PATH".into(), path), ("GIT_CONFIG_NOSYSTEM".into(), "1".into())].into());
    desk.does(|cx| {
        reads_from(cx, folders);
        env(cx, path.clone());
    });
    let project = adds(&mut desk, &mut user, repo.to_str().unwrap()).unwrap();
    let cmd = preview(project);
    let trap = home.join("git");
    fs::write(&trap, "#!/bin/sh\ntouch \"$HOME/started\"\nexit 1\n").unwrap();
    fs::set_permissions(&trap, fs::Permissions::from_mode(0o755)).unwrap();
    desk.does(|cx| env(cx, format!("{}:{path}", home.display())));
    let shown = run(&mut desk, &mut user, cmd.clone()).unwrap();
    assert!(!home.join("started").exists() && !home.join("ran").exists());
    assert_eq!(shown.checks, [vec!["./test", "two words"], vec!["./test", "two words"]]);
    desk.does(|cx| env(cx, path.clone()));
    let go = SkillVerify { run: Some(true), checks: Some(shown.digest), ..cmd.clone() };
    desk.asks(&mut user, go.clone());
    desk.works("ReadChecks");
    desk.asks(&mut user, go.clone());
    assert_eq!(answer::<SkillVerify>(&mut desk, &mut user).unwrap().unwrap_err().code(), ErrorCode::Busy);
    crate::ledger::testing::rests(&mut desk);
    let result = answer::<SkillVerify>(&mut desk, &mut user).unwrap().unwrap();
    assert_eq!(result.state, CheckState::Passed, "{result:?}");
    let last = result.last.unwrap();
    let output = last.results[1].output.as_str();
    assert!(last.results.iter().map(|it| it.output.as_str().len()).sum::<usize>() <= 4096);
    assert!(last.results[1].truncated && output.len() <= 4096 && output.ends_with("finish") && !output.contains("hunter2"));
    let cloned = fs::read_to_string(home.join("ran")).unwrap();
    assert!(!std::path::Path::new(cloned.trim()).exists() && !repo.join("tracked").exists());
    assert_eq!(run(&mut desk, &mut user, cmd.clone()).unwrap().state, CheckState::Passed);
    git(&["pack-refs", "--all", "--prune"]);
    assert_eq!(run(&mut desk, &mut user, cmd.clone()).unwrap().state, CheckState::Passed);
    fs::write(&file, format!("{raw}\n")).unwrap();
    assert_eq!(run(&mut desk, &mut user, cmd.clone()).unwrap().state, CheckState::NotRun);
    assert_eq!(run(&mut desk, &mut user, go.clone()).unwrap_err().code(), ErrorCode::Stale);
    fs::write(&file, &raw).unwrap();
    git(&["commit", "--allow-empty", "-qm", "new head"]);
    assert_eq!(run(&mut desk, &mut user, cmd.clone()).unwrap().state, CheckState::NotRun);
    desk.asks(&mut user, go.clone());
    desk.works("ReadChecks");
    desk.works("Prepare(");
    desk.works("Verify {");
    git(&["commit", "--allow-empty", "-qm", "second"]);
    crate::ledger::testing::rests(&mut desk);
    assert_eq!(answer::<SkillVerify>(&mut desk, &mut user).unwrap().unwrap_err().code(), ErrorCode::Stale);
    assert_eq!(run(&mut desk, &mut user, cmd).unwrap().state, CheckState::NotRun);
    let linked = home.join("linked");
    git(&["worktree", "add", "-q", "-b", "topic", linked.to_str().unwrap()]);
    git(&["pack-refs", "--all", "--prune"]);
    let linked_project = adds(&mut desk, &mut user, linked.to_str().unwrap()).unwrap();
    let linked_cmd = preview(linked_project);
    let check = run(&mut desk, &mut user, linked_cmd.clone()).unwrap();
    let linked_go = SkillVerify { run: Some(true), checks: Some(check.digest), ..linked_cmd.clone() };
    assert_eq!(run(&mut desk, &mut user, linked_go).unwrap().state, CheckState::Passed);
    git(&["commit", "--allow-empty", "-qm", "other branch"]);
    assert_eq!(run(&mut desk, &mut user, linked_cmd).unwrap().state, CheckState::Passed);
    fs::write(&file, skill("./fail")).unwrap();
    let failing = run(&mut desk, &mut user, preview(project)).unwrap();
    let failed = run(&mut desk, &mut user, SkillVerify { run: Some(true), checks: Some(failing.digest), ..preview(project) }).unwrap();
    assert_eq!(failed.state, CheckState::Failed);
    assert_eq!(failed.last.unwrap().results[0].output.as_str(), "failed");
    let cloned = fs::read_to_string(home.join("ran")).unwrap();
    assert!(!std::path::Path::new(cloned.trim()).exists());
    fs::write(&file, &raw).unwrap();
    let request = desk.asks(&mut user, go);
    desk.works("ReadChecks");
    desk.works("Prepare(");
    let at = home.join(".local/share/deckhand/v2");
    assert!(fs::read_dir(&at).unwrap().any(|it| it.unwrap().file_name().to_string_lossy().starts_with("verify-")));
    desk.asks(&mut user, deckhand_protocol::command::desk::RequestCancel { request });
    crate::ledger::testing::rests(&mut desk);
    assert!(!fs::read_dir(at).unwrap().any(|it| it.unwrap().file_name().to_string_lossy().starts_with("verify-")));
}

fn scheduled() -> (Desk, Someone, deckhand_protocol::id::RequestId) {
    let (mut desk, [site, ..]) = a_desk();
    let mut user = desk.window();
    let disk = files(&desk);
    disk.put(skill_file("test"), skill("cargo check\n- cargo test"));
    desk.does(|cx| launch::users_environment(cx, [("PATH".into(), "/bin".into())].into()));
    let cmd = preview(site);
    let digest = run(&mut desk, &mut user, cmd.clone()).unwrap().digest;
    let request = desk.asks(&mut user, SkillVerify { run: Some(true), checks: Some(digest), ..cmd });
    desk.works("ReadChecks");
    (desk, user, request)
}
#[test]
fn cancel_during_preparation_removes_exactly_the_created_folder() {
    let (mut desk, mut user, request) = scheduled();
    let disk = files(&desk);
    let slot = *desk.there.0.borrow().jobs.keys().next().unwrap();
    desk.asks(&mut user, deckhand_protocol::command::desk::RequestCancel { request });
    assert!(desk.works_in(slot, true));
    crate::ledger::testing::rests(&mut desk);
    assert!(!disk.all().iter().any(|(path, _, _)| path.file_name().is_some_and(|name| name.to_string_lossy().starts_with("verify-"))));
}
#[test]
fn commands_share_the_clone_deadline_and_keep_timeout_diagnostics() {
    use crate::engine::{
        io::git::{Cloned, End, Found},
        testing::answers,
    };
    for exhausted in [false, true] {
        let (mut desk, mut user, _) = scheduled();
        desk.works("Prepare(");
        let disk = files(&desk);
        let root = disk.all().into_iter().map(|(path, _, _)| path).find(|path| path.file_name().is_some_and(|name| name.to_string_lossy().starts_with("verify-"))).unwrap();
        let checkout = root.join("checkout");
        const HEAD: &str = "1234567890123456789012345678901234567890";
        disk.put(format!("{SITE}/.git/HEAD"), HEAD);
        let script = desk.there.0.borrow().answers.clone();
        script.to(&format!("find {SITE}"), || Ok(Some(Found { repository: answers::repository(SITE), is_redirected: false })));
        script.to(&format!("{SITE}: rev-parse --verify HEAD"), || answers::answer(HEAD));
        let cloned = checkout.clone();
        let drive = disk.clone();
        let clock = script.clone();
        script.to(&format!("{SITE}: clone {} --at={HEAD} --shared", checkout.display()), move || {
            clock.time_left(if exhausted { Duration::ZERO } else { Duration::from_secs(12) });
            drive.folder(&cloned);
            Ok(Cloned { is: Some(drive.thing(&cloned).unwrap().id), ran: answers::ran(End::Code(0), ""), left: None })
        });
        if !exhausted {
            let clock = script.clone();
            script.to(&format!("{}: cargo check", checkout.display()), move || {
                clock.time_left(Duration::from_secs(2));
                Ok(answers::ran(End::Code(0), "first"))
            });
            script.to(&format!("{}: cargo test", checkout.display()), || Ok(answers::ran(End::TimeUp, "diagnostic")));
        }
        desk.later(Duration::from_secs(30));
        assert!(desk.there.0.borrow().cancelled.is_empty(), "the worker must have time to finish reporting the timeout");
        crate::ledger::testing::rests(&mut desk);
        let reply = answer::<SkillVerify>(&mut desk, &mut user).unwrap().unwrap();
        assert_eq!(reply.state, CheckState::Failed);
        let last = reply.last.unwrap();
        if exhausted {
            assert!(script.run_limits().is_empty() && last.results.is_empty());
        } else {
            assert_eq!(script.run_limits(), [Duration::from_secs(12), Duration::from_secs(2)]);
            assert_eq!(last.results[1].output.as_str(), "diagnostic");
        }
        assert!(last.summary.unwrap().as_str().contains("30"));
        assert!(disk.thing(root).is_none());
    }
}
