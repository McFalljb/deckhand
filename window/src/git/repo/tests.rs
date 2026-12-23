//! Against real repositories in a folder of the test's own; the "other side" is a bare one beside it.

use std::cell::{Cell, RefCell};

use super::super::tests::Repo;
use super::*;

/// A repository with one commit on `main`, which follows the hub's, and somebody else's clone.
struct Two {
    hub: tempfile::TempDir,
    mine: Repo,
    theirs: Repo,
    /// The commit that `refs/stash` is at: what the user put away.
    kept: String,
}

impl Two {
    fn new() -> Self {
        let hub = tempfile::tempdir().unwrap();
        let mine = Repo::new();
        mine.git(&["init", "-q", "--bare", "-b", "main", hub.path().to_str().unwrap()]);
        mine.write("a.txt", "one\n");
        mine.commit();
        // (whatever is done after this, it is still there, and alone)
        let kept = mine.git(&["commit-tree", "-m", "put away", "HEAD^{tree}"]);
        mine.git(&["update-ref", "--create-reflog", "refs/stash", kept.trim()]);
        mine.git(&["remote", "add", "origin", hub.path().to_str().unwrap()]);
        mine.git(&["push", "-q", "-u", "origin", "main"]);
        let theirs = Repo::new();
        theirs.git(&["remote", "add", "origin", hub.path().to_str().unwrap()]);
        theirs.git(&["pull", "-q", "origin", "main"]);
        theirs.git(&["branch", "-q", "--set-upstream-to=origin/main"]);
        Self { hub, mine, theirs, kept }
    }

    fn root(&self) -> PathBuf {
        self.mine.path("").components().collect()
    }

    fn state(&self) -> State {
        state(&self.root()).unwrap()
    }

    /// (branch, upstream, ahead, behind, unpushed)
    fn stands(&self) -> (Option<String>, Option<String>, usize, usize, Option<usize>) {
        let state = self.state();
        (state.branch, state.upstream, state.ahead, state.behind, state.unpushed)
    }

    fn they_push(&self, file: &str, text: &str) {
        self.theirs.write(file, text);
        self.theirs.commit();
        self.theirs.git(&["push", "-q", "origin", "HEAD:main"]);
    }

    fn hub(&self, args: &[&str]) -> String {
        self.mine.git(&[&["--git-dir", self.hub.path().to_str().unwrap()], args].concat())
    }
}

impl Drop for Two {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            assert_eq!(self.mine.git(&["log", "-g", "--format=%H", "refs/stash"]), self.kept);
        }
    }
}

fn on(network: impl FnOnce(&mut Watch) -> Done) -> Done {
    network(&mut Watch { stop: &|| false, hears: &mut |_| {} })
}

fn stands(branch: &str, upstream: Option<&str>, ahead: usize, behind: usize, unpushed: Option<usize>) -> (Option<String>, Option<String>, usize, usize, Option<usize>) {
    (Some(branch.into()), upstream.map(str::to_owned), ahead, behind, unpushed)
}

fn kind(done: Done) -> &'static str {
    done.err().map_or("done", |trouble| trouble.kind)
}

#[test]
fn commits_go_to_the_other_side_and_come_from_it() {
    let two = Two::new();
    let (root, main) = (two.root(), Some("origin/main"));
    assert_eq!(two.stands(), stands("main", main, 0, 0, Some(0)));
    two.mine.write("mine.txt", "1\n");
    two.mine.commit();
    assert_eq!(two.stands(), stands("main", main, 1, 0, Some(1)));
    on(|w| push(&root, None, w)).unwrap();
    assert_eq!(two.stands(), stands("main", main, 0, 0, Some(0)));

    two.theirs.git(&["pull", "-q"]);
    two.they_push("theirs.txt", "1\n");
    assert_eq!(two.stands(), stands("main", main, 0, 0, Some(0)), "nothing is fetched by itself");
    on(|w| fetch(&root, w)).unwrap();
    assert_eq!(two.stands(), stands("main", main, 0, 1, Some(0)));
    join(&root, How::Forward).unwrap();
    assert_eq!((two.stands(), two.mine.path("theirs.txt").exists()), (stands("main", main, 0, 0, Some(0)), true));
}

#[test]
fn a_refused_push_changes_nothing_there() {
    let two = Two::new();
    let root = two.root();
    two.they_push("theirs.txt", "1\n");
    let there = two.hub(&["rev-parse", "main"]);
    two.mine.write("mine.txt", "1\n");
    two.mine.commit();
    // whatever the configuration would have forced
    two.mine.git(&["config", "remote.origin.push", "+refs/heads/*:refs/heads/*"]);
    let refused = on(|w| push(&root, None, w)).unwrap_err();
    assert_eq!((refused.kind, refused.why.contains("pull first")), ("pull_first", true), "{refused:?}");
    on(|w| fetch(&root, w)).unwrap();
    assert_eq!(kind(on(|w| push(&root, None, w))), "pull_first", "and once it is known here");
    assert_eq!(two.hub(&["rev-parse", "main"]), there);

    // apart: only the user's word joins them
    let head = two.state().head;
    assert_eq!((kind(join(&root, How::Forward)), two.state().head), ("apart", head));
    join(&root, How::Merge).unwrap();
    assert_eq!(two.stands(), stands("main", Some("origin/main"), 2, 0, Some(2)));
    on(|w| push(&root, None, w)).unwrap();
    // a server that says no says why
    #[cfg(unix)]
    {
        let hook = two.hub.path().join("hooks/pre-receive");
        std::fs::create_dir_all(hook.parent().unwrap()).unwrap();
        std::fs::write(&hook, "#!/bin/sh\necho 'not on a Friday' >&2\nexit 1\n").unwrap();
        std::fs::set_permissions(&hook, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        two.mine.write("more.txt", "1\n");
        two.mine.commit();
        let refused = on(|w| push(&root, None, w)).unwrap_err();
        assert_eq!((refused.kind, &*refused.why), ("failed", "not on a Friday"));
    }
}

#[test]
fn a_merge_or_a_rebase_that_stops_can_be_taken_back() {
    let two = Two::new();
    let root = two.root();
    two.they_push("a.txt", "theirs\n");
    two.mine.write("a.txt", "mine\n");
    two.mine.commit();
    on(|w| fetch(&root, w)).unwrap();
    let head = two.state().head;
    for (how, what) in [(How::Merge, "merge"), (How::Rebase, "rebase")] {
        let stopped = join(&root, how).unwrap_err();
        assert_eq!((stopped.kind, stopped.why.contains("both sides")), ("conflict", true), "{stopped:?}");
        let state = two.state();
        assert_eq!((state.doing, state.conflicts, state.branch.as_deref()), (Some(what), 1, Some("main")));
        assert!(std::fs::read_to_string(two.mine.path("a.txt")).unwrap().contains("<<<<<<<"), "as git leaves it");
        abort(&root).unwrap();
        let state = two.state();
        assert_eq!((state.doing, &state.head, state.conflicts), (None, &head, 0));
        assert_eq!(std::fs::read_to_string(two.mine.path("a.txt")).unwrap(), "mine\n");
    }
    assert!(abort(&root).is_err());
    two.mine.git(&["config", "rebase.autoStash", "true"]);
    two.mine.write("a.txt", "not committed\n");
    assert_eq!(kind(join(&root, How::Rebase)), "failed", "nothing is stashed for it, whatever is configured");
    assert_eq!(std::fs::read_to_string(two.mine.path("a.txt")).unwrap(), "not committed\n");
}

#[test]
fn a_branch_is_published_under_its_own_name() {
    let two = Two::new();
    let root = two.root();
    create(&root, "feat/é", Some("origin/main"), true).unwrap();
    // it follows main, as a worktree's new branch may: a push does not go there
    assert_eq!(two.stands(), stands("feat/é", Some("origin/main"), 0, 0, None));
    assert_eq!(two.state().target.as_deref(), Some("origin/feat/é"));
    two.mine.write("new.txt", "1\n");
    two.mine.commit();
    let main = two.hub(&["rev-parse", "main"]);
    on(|w| push(&root, None, w)).unwrap();
    assert_eq!(two.stands(), stands("feat/é", Some("origin/feat/é"), 0, 0, Some(0)));
    assert_eq!(two.hub(&["rev-parse", "main"]), main);
    // gone there, and so not known here
    two.hub(&["branch", "-D", "feat/é"]);
    two.mine.git(&["fetch", "-q", "--prune"]);
    assert_eq!(two.stands(), stands("feat/é", None, 0, 0, None));
    // to another remote, while the one it follows stays
    let other = tempfile::tempdir().unwrap();
    two.mine.git(&["init", "-q", "--bare", other.path().to_str().unwrap()]);
    two.mine.git(&["remote", "add", "fork", other.path().to_str().unwrap()]);
    switch(&root, "main").unwrap();
    on(|w| push(&root, Some("fork"), w)).unwrap();
    assert_eq!((two.state().upstream.as_deref(), two.state().remotes), (Some("origin/main"), vec!["fork".to_owned(), "origin".to_owned()]));
    assert_eq!(kind(on(|w| push(&root, Some("--mirror"), w))), "failed");
}

#[test]
fn what_is_not_committed_is_never_written_over() {
    let two = Two::new();
    let root = two.root();
    two.mine.git(&["switch", "-q", "-c", "other"]);
    two.mine.write("a.txt", "other\n");
    two.mine.write("new file", "theirs\n");
    two.mine.write(".gitignore", "local\n");
    two.mine.write("local", "tracked there\n");
    two.mine.git(&["add", "-f", "local"]);
    two.mine.commit();
    switch(&root, "main").unwrap();
    let main = two.state();
    for (file, text) in [("a.txt", "changed\n"), ("new file", "untracked\n"), ("local", "ignored\n")] {
        two.mine.write(file, text);
        two.mine.write(".git/info/exclude", "local\n");
        let refused = switch(&root, "other").unwrap_err();
        assert_eq!((refused.kind, &refused.files), ("in_the_way", &vec![file.to_owned()]), "{refused:?}");
        assert_eq!((std::fs::read_to_string(two.mine.path(file)).unwrap(), two.state()), (text.to_owned(), State { root: root.clone(), ..two.state() }));
        assert_eq!(two.state().branch, main.branch);
        if file == "a.txt" {
            two.mine.git(&["checkout", "-q", "a.txt"])
        } else {
            std::fs::remove_file(two.mine.path(file)).map(|()| String::new()).unwrap()
        };
    }
    switch(&root, "other").unwrap();
    assert_eq!(two.state().branch.as_deref(), Some("other"));
}

#[test]
fn branches_are_listed_and_only_a_merged_one_goes() {
    let two = Two::new();
    let root = two.root();
    let tree = tempfile::tempdir().unwrap();
    let away = tree.path().canonicalize().unwrap().join("away");
    two.mine.git(&["worktree", "add", "-q", "-b", "away", away.to_str().unwrap()]);
    two.mine.git(&["branch", "merged"]);
    create(&root, "open", None, false).unwrap();
    two.mine.write("b.txt", "1\n");
    two.mine.commit();
    switch(&root, "main").unwrap();
    let listed = branches(&root).unwrap();
    let of = |name: &str| listed.iter().find(|one| one.name == name).unwrap();
    assert_eq!(listed.iter().map(|one| &*one.name).collect::<std::collections::BTreeSet<_>>(), ["main", "away", "merged", "open", "origin/main"].into());
    assert_eq!((of("main").here, of("main").upstream.as_deref(), of("origin/main").remote), (true, Some("origin/main"), true));
    assert_eq!((of("away").tree.as_deref(), of("open").tree.as_deref()), (away.to_str(), None));
    assert_eq!((of("merged").merged, of("open").merged, &*of("open").subject), (true, false, "a commit"));
    assert_eq!(kind(switch(&root, "away")), "failed", "it is checked out there");
    assert!(delete(&root, "open").unwrap_err().why.contains("it stays"));
    assert!(delete(&root, "away").is_err() && delete(&root, "main").is_err());
    delete(&root, "merged").unwrap();
    assert_eq!(branches(&root).unwrap().len(), listed.len() - 1);

    for (name, fine) in [("ok/é-1", true), ("main", false), ("-D", false), ("--force", false), ("a b", false), ("a..b", false), ("@{-1}", false), ("HEAD", false), ("", false)] {
        assert_eq!(name_problem(&root, name).is_none(), fine, "{name:?}");
        assert_eq!(create(&root, name, None, false).is_ok(), fine, "{name:?}");
    }
    assert_eq!(kind(switch(&root, "--detach")), "failed");
    assert_eq!(kind(create(&root, "x", Some("--orphan"), false)), "failed");
}

#[test]
fn a_repository_without_commits_a_branch_or_a_remote() {
    let repo = Repo::new();
    let root: PathBuf = repo.path("").components().collect();
    let none = State { root: root.clone(), branch: Some("main".into()), ..State::default() };
    assert_eq!(state(&root).unwrap(), none);
    assert!(branches(&root).unwrap().is_empty());
    assert!(on(|w| fetch(&root, w)).unwrap_err().why.contains("no remote"));
    create(&root, "first", None, false).unwrap();
    assert_eq!(state(&root).unwrap().branch.as_deref(), Some("first"));
    repo.write("a", "1\n");
    repo.commit();
    repo.git(&["switch", "-q", "--detach"]);
    let detached = state(&root).unwrap();
    assert_eq!((detached.branch, detached.head.is_some(), detached.unpushed), (None, true, None));
    assert!(on(|w| push(&root, None, w)).unwrap_err().why.contains("No branch"));
    assert!(join(&root, How::Forward).is_err());
    // it follows a branch of its own repository: there is nothing to fetch
    repo.git(&["switch", "-q", "-c", "second", "--track", "first"]);
    on(|w| fetch(&root, w)).unwrap();
    assert_eq!(state(&root).unwrap().upstream.as_deref(), Some("first"));
    let outside = tempfile::tempdir().unwrap();
    assert!(state(outside.path()).unwrap_err().contains("not in a Git repository"));
}

// The hook goes on for a minute: it ends with the push, and nothing went there.
#[cfg(unix)]
#[test]
fn a_push_that_is_stopped_ends_with_its_hooks() {
    let two = Two::new();
    let root = two.root();
    two.mine.write("b.txt", "1\n");
    two.mine.commit();
    let there = two.hub(&["rev-parse", "main"]);
    let hook = two.mine.write(".git/hooks/pre-push", "#!/bin/sh\necho 'the hook runs' >&2\nsleep 60 &\necho $! > .git/pid\nwait\n");
    std::fs::set_permissions(&hook, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    let (heard, since) = (RefCell::new(String::new()), std::time::Instant::now());
    let runs = Cell::new(false);
    let stop = || {
        runs.set(two.mine.path(".git/pid").metadata().is_ok_and(|pid| pid.len() > 0));
        runs.get()
    };
    let stopped = push(&root, None, &mut Watch { stop: &stop, hears: &mut |said| heard.borrow_mut().push_str(said) });
    assert_eq!(kind(stopped), "stopped");
    assert!(runs.get() && since.elapsed() < Duration::from_secs(30) && heard.borrow().contains("the hook runs"));
    let pid: i32 = std::fs::read_to_string(two.mine.path(".git/pid")).unwrap().trim().parse().unwrap();
    // SAFETY: signal 0 only asks whether it is there.
    let gone = || unsafe { libc::kill(pid, 0) } != 0;
    let until = std::time::Instant::now() + Duration::from_secs(5);
    while !gone() && std::time::Instant::now() < until {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(gone(), "what the hook started is gone too");
    assert_eq!(two.hub(&["rev-parse", "main"]), there);
    std::fs::remove_file(hook).unwrap();
    on(|w| push(&root, None, w)).unwrap();
    assert_eq!(two.stands().4, Some(0));
}

#[test]
fn no_password_is_ever_said() {
    let failed = |said: &str| Trouble::from(Failed::Exit(said.into()));
    let secrets = ["hunter2", "p@ss", "ghp_token"];
    for said in [
        "fatal: Authentication failed for 'https://me:hunter2@example.com/x.git/'",
        "fatal: unable to access 'https://me:p@ss@example.com/x.git/': Could not resolve host: example.com",
        "remote: see https://ghp_token@example.com/a and http://a:hunter2@b.c",
        "error: failed to push some refs to 'ssh://me:hunter2@example.com:22/x'",
    ] {
        let trouble = failed(said);
        let told = serde_json::to_string(&trouble).unwrap() + &Failed::Exit(said.into()).to_string();
        assert!(secrets.iter().all(|secret| !told.contains(secret)) && told.contains("example.com"), "{told}");
    }
    assert_eq!(failed("fatal: could not read Username for 'https://example.com': terminal prompts disabled").kind, "sign_in");
    assert_eq!(failed("git@example.com: Permission denied (publickey).\nfatal: Could not read from remote repository.").kind, "sign_in");
    assert_eq!(redact("no address: a@b.c"), "no address: a@b.c");

    assert_eq!(progress("remote: Counting objects: 100% (5/5), done.\rReceiving objects:   7% (1/14)\rReceiving objects:  45% (6/14)\r"), Some(("Receiving objects".into(), 45)));
    assert_eq!(progress("To example.com"), None);
}

// Nothing git starts for the user may ask anything: there is nobody to answer.
#[cfg(unix)]
#[test]
fn it_asks_nobody_for_a_password() {
    let two = Two::new();
    let root = two.root();
    let asked = two.mine.path("asked");
    let program = |name: &str, text: String| {
        let path = two.mine.write(name, text);
        std::fs::set_permissions(&path, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        path
    };
    let asks = program("askpass", format!("#!/bin/sh\ntouch '{}'\necho secret\n", asked.display()));
    two.mine.git(&["config", "core.askPass", asks.to_str().unwrap()]);
    // an ssh that only says how it was called
    let ssh = program("ssh", "#!/bin/sh\necho \"called with $*\" >&2\nexit 255\n".into());
    two.mine.git(&["config", "core.sshCommand", ssh.to_str().unwrap()]);
    two.mine.git(&["config", "remote.origin.url", "ssh://me@example.invalid/x.git"]);
    let failed = on(|w| fetch(&root, w)).unwrap_err();
    assert!(failed.said.contains("BatchMode=yes") && failed.said.contains("example.invalid"), "{failed:?}");
    // git's own question, of a helper that has no answer
    let credential = Git::acts(&root, None).reads("protocol=https\nhost=example.invalid\n\n").run(&["credential", "fill"], 1 << 16);
    assert_eq!(Trouble::from(credential.unwrap_err()).kind, "sign_in");
    assert!(!asked.exists());
    two.mine.git(&["config", "ssh.variant", "plink"]);
    assert_eq!(ssh_command(&root), None);
}
