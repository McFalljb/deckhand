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
    git(&["init", "-q"]);
    git(&["add", "test"]);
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
    let request = desk.asks(&mut user, go);
    desk.works("ReadChecks");
    desk.works("Prepare(");
    let at = home.join(".local/share/deckhand/v2");
    assert!(fs::read_dir(&at).unwrap().any(|it| it.unwrap().file_name().to_string_lossy().starts_with("verify-")));
    desk.asks(&mut user, deckhand_protocol::command::desk::RequestCancel { request });
    crate::ledger::testing::rests(&mut desk);
    assert!(!fs::read_dir(at).unwrap().any(|it| it.unwrap().file_name().to_string_lossy().starts_with("verify-")));
}
