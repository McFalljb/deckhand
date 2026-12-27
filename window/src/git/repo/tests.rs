//! Against real repositories in a folder of the test's own; the "other side" is a bare one beside it.

use std::cell::{Cell, RefCell};

use super::super::run::exit;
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

/// A folder's files, by their paths in it (None: a folder).
type Files = Vec<(PathBuf, Option<Vec<u8>>)>;

fn files(root: &Path) -> Files {
    let (mut all, mut folders) = (Files::new(), vec![root.to_owned()]);
    while let Some(folder) = folders.pop() {
        for path in std::fs::read_dir(folder).unwrap().map(|entry| entry.unwrap().path()) {
            let file = (!path.is_dir()).then(|| std::fs::read(&path).unwrap());
            all.push((path.strip_prefix(root).unwrap().to_owned(), file));
            folders.extend(path.is_dir().then_some(path));
        }
    }
    all
}

/// A new folder with these; where a file's text has `was`, a copy has `is`.
fn copy(files: &Files, was: &str, is: Option<&str>) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let is = is.unwrap_or(dir.path().to_str().unwrap());
    // (git writes a Windows path into its configuration with each `\` doubled)
    let in_config = |path: &str| path.replace('\\', r"\\");
    let moved = |text: &str| text.replace(&in_config(was), &in_config(is)).replace(was, is);
    for (path, file) in files {
        let path = dir.path().join(path);
        match file {
            None => std::fs::create_dir(path),
            Some(bytes) => std::fs::write(path, std::str::from_utf8(bytes).map_or(bytes.clone(), |text| moved(text).into())),
        }
        .unwrap();
    }
    dir
}

fn root_of(repo: &Repo) -> PathBuf {
    repo.path("").components().collect()
}

fn see(root: &Path) -> State {
    state(root, &|| false).unwrap()
}

fn all(root: &Path) -> Vec<Branch> {
    branches(root, &|| false).unwrap()
}

impl Two {
    /// A copy of the first one a test made: git takes some thirty processes to make them.
    fn new() -> Self {
        static FIRST: std::sync::OnceLock<(String, [Files; 3], String)> = std::sync::OnceLock::new();
        let (was, [hub, mine, theirs], kept) = FIRST.get_or_init(|| {
            let first = Self::made();
            let all = [first.hub.path(), first.mine.0.path(), first.theirs.0.path()].map(files);
            (first.hub.path().to_str().unwrap().to_owned(), all, first.kept.clone())
        });
        let hub = copy(hub, was, None);
        let of = |files: &Files| {
            let repo = Repo(copy(files, was, hub.path().to_str()));
            // (the index knows a file by its time and its number too, and a copy's are others)
            repo.git(&["update-index", "-q", "--refresh"]);
            repo
        };
        let (mine, theirs) = (of(mine), of(theirs));
        Self { hub, mine, theirs, kept: kept.clone() }
    }

    fn made() -> Self {
        let hub = tempfile::tempdir().unwrap();
        let mine = Repo::new();
        mine.git(&["init", "-q", "--bare", "-b", "main", "--template=", hub.path().to_str().unwrap()]);
        Repo::configure(&hub.path().join("config"));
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
        root_of(&self.mine)
    }

    fn state(&self) -> State {
        see(&self.root())
    }

    /// (branch, upstream, ahead, behind, unpushed)
    fn stands(&self) -> (Option<String>, Option<String>, usize, usize, Option<usize>) {
        let state = self.state();
        (state.branch, state.upstream, state.ahead, state.behind, state.unpushed)
    }

    /// A branch as the user sees it now.
    fn of(&self, full: &str) -> Named {
        named(&self.mine, full)
    }

    fn mine_commits(&self, file: &str, text: &str) {
        self.mine.write(file, text);
        self.mine.commit();
    }

    fn they_push(&self, file: &str, text: &str) {
        self.theirs.write(file, text);
        self.theirs.commit();
        self.theirs.git(&["push", "-q", "origin", "HEAD:main"]);
    }

    fn push(&self) -> Result<String, Trouble> {
        on(|w| push(&self.state(), w))
    }

    fn fetch(&self) {
        on(|w| fetch(&self.state(), false, w)).unwrap();
    }

    fn join(&self, how: How) -> Done {
        join(&self.state(), how)
    }

    fn read(&self, file: &str) -> String {
        std::fs::read_to_string(self.mine.path(file)).unwrap()
    }

    fn hub(&self, args: &[&str]) -> String {
        self.mine.git(&[&["--git-dir", self.hub.path().to_str().unwrap()], args].concat())
    }

    /// Another remote, with nothing in it.
    fn remote(&self, name: &str) -> tempfile::TempDir {
        let other = tempfile::tempdir().unwrap();
        self.mine.git(&["init", "-q", "--bare", other.path().to_str().unwrap()]);
        self.mine.git(&["remote", "add", name, other.path().to_str().unwrap()]);
        other
    }
}

impl Drop for Two {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            assert_eq!(self.mine.git(&["log", "-g", "--format=%H", "refs/stash"]), self.kept);
        }
    }
}

fn named(repo: &Repo, full: &str) -> Named {
    Named { full: full.into(), commit: repo.git(&["rev-parse", full]).trim().into() }
}

fn on<T>(network: impl FnOnce(&mut Watch) -> T) -> T {
    network(&mut Watch { stop: &|| false, hears: &mut |_| {} })
}

fn stands(branch: &str, upstream: Option<&str>, ahead: usize, behind: usize, unpushed: Option<usize>) -> (Option<String>, Option<String>, usize, usize, Option<usize>) {
    (Some(branch.into()), upstream.map(str::to_owned), ahead, behind, unpushed)
}

fn kind<T>(done: Result<T, Trouble>) -> &'static str {
    done.err().map_or("done", |trouble| trouble.kind)
}

#[test]
fn commits_go_to_the_other_side_and_come_from_it() {
    let (two, main) = (Two::new(), Some("origin/main"));
    assert_eq!(two.stands(), stands("main", main, 0, 0, Some(0)));
    two.mine_commits("mine.txt", "1\n");
    assert_eq!(two.stands(), stands("main", main, 1, 0, Some(1)));
    assert_eq!(two.push().unwrap(), "origin/main");
    assert_eq!(two.stands(), stands("main", main, 0, 0, Some(0)));

    two.theirs.git(&["pull", "-q"]);
    two.they_push("theirs.txt", "1\n");
    assert_eq!(two.stands(), stands("main", main, 0, 0, Some(0)), "nothing is fetched by itself");
    two.fetch();
    assert_eq!(two.stands(), stands("main", main, 0, 1, Some(0)));
    two.join(How::Forward).unwrap();
    assert_eq!((two.stands(), two.mine.path("theirs.txt").exists()), (stands("main", main, 0, 0, Some(0)), true));
}

#[test]
fn a_refused_push_changes_nothing_there() {
    let two = Two::new();
    two.they_push("theirs.txt", "1\n");
    let there = two.hub(&["rev-parse", "main"]);
    two.mine_commits("mine.txt", "1\n");
    // whatever the configuration would have forced
    two.mine.git(&["config", "remote.origin.push", "+refs/heads/*:refs/heads/*"]);
    let refused = two.push().unwrap_err();
    assert_eq!((refused.kind, refused.why.contains("pull first")), ("pull_first", true), "{refused:?}");
    two.fetch();
    assert_eq!(kind(two.push()), "pull_first", "and once it is known here");
    assert_eq!(two.hub(&["rev-parse", "main"]), there);

    // apart: only the user's word joins them
    let head = two.state().head;
    assert_eq!((kind(two.join(How::Forward)), two.state().head), ("apart", head));
    two.join(How::Merge).unwrap();
    assert_eq!(two.stands(), stands("main", Some("origin/main"), 2, 0, Some(2)));
    two.push().unwrap();
    // a server that says no says why
    #[cfg(unix)]
    {
        let hook = two.hub.path().join("hooks/pre-receive");
        std::fs::create_dir_all(hook.parent().unwrap()).unwrap();
        crate::program::write(&hook, "#!/bin/sh\necho 'not on a Friday' >&2\nexit 1\n");
        two.mine_commits("more.txt", "1\n");
        let refused = two.push().unwrap_err();
        assert_eq!((refused.kind, &*refused.why), ("failed", "not on a Friday"));
    }
}

#[test]
fn a_merge_or_a_rebase_that_stops_can_be_taken_back() {
    let two = Two::new();
    two.they_push("a.txt", "theirs\n");
    two.mine_commits("a.txt", "mine\n");
    two.fetch();
    let head = two.state().head;
    for (how, what) in [(How::Merge, "merge"), (How::Rebase, "rebase")] {
        // as it is left, and once its conflict is settled
        for settled in [false, true] {
            let stopped = two.join(how).unwrap_err();
            assert_eq!((stopped.kind, stopped.why.contains("both sides")), ("conflict", true), "{stopped:?}");
            let state = two.state();
            assert_eq!((state.doing, state.conflicts, state.branch.as_deref()), (Some(what), 1, Some("main")));
            assert!(two.read("a.txt").contains("<<<<<<<"), "as git leaves it");
            assert_eq!(kind(two.join(how)), "failed", "one thing after the other");
            if settled {
                two.mine.write("a.txt", "both\n");
                two.mine.git(&["add", "a.txt"]);
            }
            abort(&two.state()).unwrap();
            let state = two.state();
            assert_eq!((state.doing, &state.head, state.conflicts), (None, &head, 0));
            assert_eq!(two.read("a.txt"), "mine\n");
        }
    }
    assert!(abort(&two.state()).is_err());
}

// What a merge or a rebase had nothing to do with stays, or the abort is refused with its name.
#[test]
fn an_abort_loses_nothing_else() {
    for (how, what) in [(How::Merge, "merge"), (How::Rebase, "rebase")] {
        let two = Two::new();
        two.mine_commits("kept.txt", "k\n");
        two.mine_commits("b.txt", "b\n");
        two.push().unwrap();
        two.theirs.git(&["pull", "-q"]);
        two.theirs.git(&["rm", "-q", "b.txt"]);
        two.they_push("a.txt", "theirs\n");
        two.mine_commits("a.txt", "mine\n");
        two.fetch();
        assert_eq!(kind(two.join(how)), "conflict");
        let refused = |file: &str, text: &str| {
            let refused = abort(&two.state()).unwrap_err();
            assert_eq!((refused.kind, &*refused.files), ("would_lose", &[file.to_owned()][..]), "{what} {file}: {refused:?}");
            assert_eq!((two.state().doing, &*two.read(file)), (Some(what), text), "{what}: nothing was done");
        };
        // a file that comes back by it has something else in its place
        two.mine.write("b.txt", "work\n");
        refused("b.txt", "work\n");
        std::fs::remove_file(two.mine.path("b.txt")).unwrap();
        // one that is staged is taken back by both
        two.mine.write("new.txt", "work\n");
        two.mine.git(&["add", "new.txt"]);
        refused("new.txt", "work\n");
        two.mine.git(&["rm", "-q", "--cached", "new.txt"]);
        // one that is only saved: by a rebase, not by a merge
        two.mine.write("kept.txt", "work\n");
        if how == How::Merge {
            abort(&two.state()).unwrap();
            assert_eq!(two.read("kept.txt"), "work\n");
        } else {
            refused("kept.txt", "work\n");
            // nor one git was told not to look at
            two.mine.git(&["update-index", "--assume-unchanged", "kept.txt"]);
            refused("kept.txt", "work\n");
        }
    }
}

// Git would put them back at the end, in a way that may add to the stash.
#[test]
fn an_abort_is_refused_while_git_keeps_changes_for_it() {
    for (how, what) in [(["merge", "--autostash", "-q"], "merge"), (["rebase", "--autostash", "-q"], "rebase")] {
        let two = Two::new();
        two.mine_commits("b.txt", "b\n");
        two.push().unwrap();
        two.theirs.git(&["pull", "-q"]);
        two.they_push("a.txt", "theirs\n");
        two.mine_commits("a.txt", "mine\n");
        two.fetch();
        two.mine.write("b.txt", "work\n");
        let _ = super::super::run::command().arg("-C").arg(two.root()).args(how).arg("origin/main").output().unwrap();
        assert_eq!((two.state().doing, &*two.read("b.txt")), (Some(what), "b\n"), "it is put away");
        let refused = abort(&two.state()).unwrap_err();
        assert!(refused.why.contains("in a terminal"), "{refused:?}");
        assert_eq!(two.state().doing, Some(what));
    }
}

#[test]
fn a_push_goes_where_git_is_told_or_nowhere() {
    let two = Two::new();
    create(&two.state(), "feat/é", Some(&two.of("refs/remotes/origin/main")), true).unwrap();
    // it follows main, as a worktree's new branch may: a push does not go there
    assert_eq!(two.stands(), stands("feat/é", Some("origin/main"), 0, 0, None));
    two.mine_commits("new.txt", "1\n");
    let main = two.hub(&["rev-parse", "main"]);
    assert_eq!(two.push().unwrap(), "origin/feat/é");
    assert_eq!(two.stands(), stands("feat/é", Some("origin/feat/é"), 0, 0, Some(0)));
    assert_eq!(two.hub(&["rev-parse", "main"]), main);
    // gone there, and so not known here
    two.hub(&["branch", "-D", "feat/é"]);
    two.mine.git(&["fetch", "-q", "--prune"]);
    assert_eq!(two.stands(), stands("feat/é", None, 0, 0, None));

    // who pushes to another remote than they pull from goes on to
    switch(&two.state(), &two.of("refs/heads/main")).unwrap();
    let fork = two.remote("fork");
    two.mine.git(&["config", "remote.pushDefault", "fork"]);
    assert_eq!(two.push().unwrap(), "fork/main");
    assert_eq!((two.state().upstream.as_deref(), two.state().target.as_deref(), two.state().unpushed), (Some("origin/main"), Some("fork/main"), Some(0)));
    // a mapping of the remote's is followed, unless it leads to no branch
    two.mine.git(&["config", "remote.fork.push", "refs/heads/main:refs/heads/review"]);
    assert_eq!((two.push().unwrap(), two.state().target.as_deref()), ("fork/review".into(), Some("fork/review")));
    let there = |name: &str| two.mine.git(&["--git-dir", fork.path().to_str().unwrap(), "for-each-ref", "--format=%(refname)", name]);
    assert_eq!(there("refs/heads"), "refs/heads/main\nrefs/heads/review\n");
    let nowhere = |setting: &str, value: &str, says: &str| {
        let was = two.mine.git(&["config", "--default", "", "--get", setting]);
        two.mine.git(&["config", setting, value]);
        let (state, refused) = (two.state(), two.push().unwrap_err());
        assert!(state.target.is_none() && state.why.as_deref() == Some(&*refused.why) && refused.why.contains(says), "{setting}: {refused:?}");
        if was.trim().is_empty() {
            two.mine.git(&["config", "--unset", setting])
        } else {
            two.mine.git(&["config", setting, was.trim()])
        };
    };
    nowhere("remote.fork.push", "refs/heads/main:refs/for/main", "refs/for/main");
    nowhere("remote.fork.push", "refs/heads/other:refs/heads/other", "leave this branch out");
    two.mine.git(&["config", "--unset", "remote.fork.push"]);
    // a remote that is not there any more is never another, whatever there is
    nowhere("branch.main.pushRemote", "gone", "gone");
    nowhere("branch.main.pushRemote", &format!("https://me:{}@example.invalid/x", "hunter2"), "https://example.invalid/x");
    two.mine.git(&["config", "--unset", "remote.pushDefault"]);
    nowhere("push.default", "nothing", "push.default");
    assert_eq!(there("refs"), "refs/heads/main\nrefs/heads/review\n");
    assert_eq!(two.hub(&["for-each-ref", "--format=%(refname)"]), "refs/heads/main\n");
}

#[test]
fn a_branch_that_is_published_by_a_mapping_follows_where_it_went() {
    let two = Two::new();
    let maps = |from: &str| two.mine.git(&["config", "remote.origin.push", &format!("refs/heads/{from}:refs/heads/review-{from}")]);
    create(&two.state(), "new", None, false).unwrap();
    maps("new");
    assert_eq!(two.push().unwrap(), "origin/review-new");
    assert_eq!(two.stands(), stands("new", Some("origin/review-new"), 0, 0, Some(0)));
    // one that follows another branch goes on to
    create(&two.state(), "beside", Some(&two.of("refs/remotes/origin/main")), true).unwrap();
    maps("beside");
    assert_eq!(two.push().unwrap(), "origin/review-beside");
    assert_eq!(two.stands(), stands("beside", Some("origin/main"), 0, 0, Some(0)));
}

// The user saw one thing: another is not what they pressed for.
#[test]
fn a_press_is_refused_when_what_it_was_about_is_another() {
    let two = Two::new();
    let root = two.root();
    two.mine.git(&["branch", "other"]);
    let seen = two.state().seen;
    let now = |fetched: bool| still(&root, &seen, fetched).map(|_| ());
    assert_eq!(now(false), Ok(()));
    let moved = |fetched: bool, says: &str| {
        let refused = now(fetched).unwrap_err();
        assert!(refused.kind == "moved" && refused.why.contains(says), "{says}: {refused:?}");
    };
    two.mine.git(&["switch", "-q", "other"]);
    moved(false, "is on other now");
    two.mine.git(&["switch", "-q", "main"]);
    two.mine.git(&["config", "branch.main.pushRemote", "elsewhere"]);
    moved(true, "is pushed to");
    two.mine.git(&["config", "--unset", "branch.main.pushRemote"]);
    two.mine.git(&["branch", "-q", "--set-upstream-to=other"]);
    moved(true, "follows");
    two.mine.git(&["branch", "-q", "--set-upstream-to=origin/main"]);
    // the same names, and another place behind them
    let hub = two.hub.path().to_str().unwrap();
    for (setting, address) in [("remote.origin.pushurl", "/elsewhere"), ("remote.origin.url", "/elsewhere"), ("url./elsewhere.insteadOf", hub), ("url./elsewhere.pushInsteadOf", hub)] {
        let was = two.mine.git(&["config", "--default", "", "--get", setting]);
        two.mine.git(&["config", setting, address]);
        moved(false, "another address");
        moved(true, "another address");
        let told = format!("{:?} {}", two.state(), serde_json::to_string(&two.state()).unwrap());
        assert!(!told.contains("elsewhere") && !told.contains(hub), "{told}");
        if was.trim().is_empty() {
            two.mine.git(&["config", "--unset", setting])
        } else {
            two.mine.git(&["config", setting, was.trim()])
        };
        assert_eq!(now(false), Ok(()), "as it was");
    }
    // the other side's commits are others: only a fetch may do that
    two.they_push("theirs.txt", "1\n");
    two.mine.git(&["fetch", "-q"]);
    moved(false, "follows");
    assert_eq!(now(true), Ok(()));
    two.mine_commits("mine.txt", "1\n");
    moved(true, "other commits");
    assert_eq!(kind(still(&two.theirs.path(""), &seen, false)), "moved", "another checkout");

    // a branch of a list that is somewhere else by now, or gone
    let other = two.of("refs/heads/other");
    two.mine.git(&["branch", "-f", "other", "main"]);
    for refused in [switch(&two.state(), &other), delete(&two.state(), &other), create(&two.state(), "x", Some(&other), false)] {
        assert_eq!(kind(refused), "moved");
    }
    two.mine.git(&["branch", "-D", "other"]);
    assert_eq!(kind(switch(&two.state(), &other)), "moved");
}

// To look at what is in the way takes as long as the repository is large.
#[test]
fn what_is_another_by_the_end_of_the_checks_is_not_changed() {
    for how in [How::Forward, How::Merge, How::Rebase] {
        let two = Two::new();
        two.they_push("a.txt", "theirs\n");
        if how != How::Forward {
            two.mine_commits("b.txt", "1\n");
        }
        two.fetch();
        let now = two.state();
        two.mine.git(&["switch", "-q", "-c", "beside"]);
        let refused = join(&now, how).unwrap_err();
        assert!(refused.kind == "moved" && refused.why.contains("is on beside now"), "{how:?}: {refused:?}");
        assert_eq!(two.of("refs/heads/beside").commit, now.seen.at.unwrap());
    }
}

// git asks the user's own program how files are merged, while it only looks.
#[cfg(unix)] // (the program is a shell script)
#[test]
fn what_is_another_once_the_merge_was_looked_at_is_not_changed() {
    let two = Two::new();
    two.mine_commits(".gitattributes", "a.txt merge=slow\n");
    two.they_push("a.txt", "theirs\n");
    two.mine_commits("a.txt", "mine\n");
    two.fetch();
    let now = two.state();
    two.mine.git(&["branch", "beside"]);
    let driver = two.mine.program(".git/slow", &format!("#!/bin/sh\necho ran >> '{0}/ran'\necho 'ref: refs/heads/beside' > '{0}/HEAD'\n", two.mine.path(".git").display()));
    two.mine.git(&["config", "merge.slow.driver", driver.to_str().unwrap()]);
    let refused = join(&now, How::Merge).unwrap_err();
    assert!(refused.kind == "moved" && refused.why.contains("is on beside now"), "{refused:?}");
    assert_eq!((two.of("refs/heads/beside").commit, two.of("refs/heads/main").commit), (now.seen.at.clone().unwrap(), now.seen.at.unwrap()));
    assert_eq!((&*two.read(".git/ran"), two.state().doing), ("ran\n", None), "while it looked, and not again");

    // an abort is of the merge that was seen
    let two = Two::new();
    two.mine.git(&["switch", "-q", "-c", "other"]);
    two.mine_commits("a.txt", "other\n");
    two.mine.git(&["switch", "-q", "main"]);
    two.they_push("a.txt", "theirs\n");
    two.mine_commits("a.txt", "mine\n");
    two.fetch();
    two.join(How::Merge).unwrap_err();
    let now = two.state();
    two.mine.git(&["merge", "--abort"]);
    let _ = super::super::run::command().arg("-C").arg(two.root()).args(["merge", "-q", "other"]).output().unwrap();
    assert_eq!((kind(abort(&now)), two.state().doing), ("moved", Some("merge")));
}

#[test]
fn what_is_not_committed_is_never_written_over() {
    let two = Two::new();
    two.mine.git(&["switch", "-q", "-c", "other"]);
    two.mine.write("a.txt", "other\n");
    two.mine.write("new file", "theirs\n");
    two.mine.write(".gitignore", "local\n");
    two.mine.write("local", "tracked there\n");
    two.mine.git(&["add", "-f", "local"]);
    two.mine.commit();
    two.mine.git(&["switch", "-q", "main"]);
    let other = two.of("refs/heads/other");
    for (file, text) in [("a.txt", "changed\n"), ("new file", "untracked\n"), ("local", "ignored\n")] {
        two.mine.write(file, text);
        two.mine.write(".git/info/exclude", "local\n");
        let refused = switch(&two.state(), &other).unwrap_err();
        assert_eq!((refused.kind, &refused.files), ("in_the_way", &vec![file.to_owned()]), "{refused:?}");
        assert_eq!((two.read(file), two.state().branch.as_deref()), (text.to_owned(), Some("main")));
        if file == "a.txt" {
            two.mine.git(&["checkout", "-q", "a.txt"])
        } else {
            std::fs::remove_file(two.mine.path(file)).map(|()| String::new()).unwrap()
        };
    }
    switch(&two.state(), &other).unwrap();
    assert_eq!(two.state().branch.as_deref(), Some("other"));
}

// Git keeps no ignored file for these, and says nothing of it.
#[test]
fn a_file_in_the_way_of_what_comes_is_never_written_over() {
    // (what they have, what is here, what is named)
    let cases = [("local", "local", "local"), ("local/x", "local", "local"), ("local", "local/deep/x", "local/deep/x"), ("Local", "Local", "Local")];
    for (theirs, here, says) in cases {
        let two = Two::new();
        two.they_push(theirs, "theirs\n");
        two.mine_commits("mine.txt", "1\n");
        two.fetch();
        two.mine.write(".git/info/exclude", "local\nLocal\n");
        let head = two.state().head;
        for how in [How::Merge, How::Rebase] {
            two.mine.git(&["reset", "-q", "--hard", head.as_deref().unwrap()]);
            two.mine.write(here, "work\n");
            let refused = two.join(how).unwrap_err();
            assert_eq!((refused.kind, &*refused.files), ("would_lose", &[says.to_owned()][..]), "{how:?} {theirs}: {refused:?}");
            assert_eq!((two.read(here), two.state().head, two.state().doing), ("work\n".into(), head.clone(), None));
            // out of the way, it goes on
            std::fs::remove_file(two.mine.path(here)).unwrap();
            two.join(how).unwrap();
            assert_eq!(two.read(theirs), "theirs\n");
        }
    }
    // a rebase makes each commit again: also one whose file is gone since
    let two = Two::new();
    two.they_push("theirs.txt", "1\n");
    two.mine_commits("local", "once\n");
    two.mine.git(&["rm", "-q", "local"]);
    two.mine.commit();
    two.fetch();
    two.mine.write(".git/info/exclude", "local\n");
    two.mine.write("local", "work\n");
    assert_eq!((kind(two.join(How::Rebase)), &*two.read("local")), ("would_lose", "work\n"));
    two.join(How::Merge).unwrap();
    assert_eq!(two.read("local"), "work\n", "a merge does not");
}

// `Local` is git's own, and `local` is that file on one disk and another one on the next.
#[test]
fn a_name_in_other_letters_is_gits_own_only_if_it_is_the_same_file() {
    for how in [How::Merge, How::Rebase] {
        let two = Two::new();
        two.mine_commits("Local", "one\ntwo\nthree\n");
        two.push().unwrap();
        two.theirs.git(&["pull", "-q", "origin", "main"]);
        let one_file = two.mine.path("lOCAL").exists();
        if one_file {
            // they write its name otherwise: what is there is git's own
            two.theirs.git(&["mv", "Local", "local"]);
        } else {
            two.theirs.write("local", "theirs\n");
        }
        two.theirs.git(&["add", "-A"]);
        two.theirs.git(&["commit", "-q", "-m", "other letters"]);
        two.theirs.git(&["push", "-q", "origin", "HEAD:main"]);
        two.mine_commits("mine.txt", "1\n");
        two.fetch();
        if one_file {
            two.join(how).unwrap();
            assert_eq!(two.read("local"), "one\ntwo\nthree\n");
        } else {
            two.mine.write(".git/info/exclude", "local\n");
            two.mine.write("local", "work\n");
            let refused = two.join(how).unwrap_err();
            assert_eq!((refused.kind, &*refused.files, &*two.read("local")), ("would_lose", &["local".to_owned()][..], "work\n"));
        }
    }
}

// What the user configured is for their terminal: here a press does what it says, and that alone.
#[test]
fn the_configuration_does_not_widen_what_is_done() {
    let two = Two::new();
    let set = |key: &str, value: &str| two.mine.git(&["config", key, value]);
    for (key, value) in [
        ("push.followTags", "true"),
        ("push.recurseSubmodules", "on-demand"),
        ("push.autoSetupRemote", "true"),
        ("rebase.updateRefs", "true"),
        ("rebase.autoStash", "true"),
        ("rebase.autoSquash", "true"),
        ("merge.autoStash", "true"),
        ("merge.ff", "false"),
        ("branch.main.mergeOptions", "--squash"),
        ("fetch.pruneTags", "true"),
        ("fetch.recurseSubmodules", "true"),
        ("submodule.recurse", "true"),
    ] {
        set(key, value);
    }
    two.mine.git(&["tag", "-a", "mine", "-m", "mine"]);
    two.mine_commits("mine.txt", "1\n");
    two.push().unwrap();
    assert_eq!(two.hub(&["tag"]), "", "no tag goes along");
    two.theirs.git(&["pull", "-q"]);
    two.they_push("theirs.txt", "1\n");
    two.fetch();
    assert_eq!(two.mine.git(&["tag"]), "mine\n", "no tag is taken away");
    two.join(How::Forward).unwrap();
    assert_eq!(two.stands(), stands("main", Some("origin/main"), 0, 0, Some(0)), "and it is no merge");

    two.they_push("theirs.txt", "2\n");
    two.mine_commits("mine.txt", "2\n");
    two.mine.git(&["branch", "beside"]);
    two.mine_commits("mine.txt", "3\n");
    two.fetch();
    let beside = two.mine.git(&["rev-parse", "beside"]);
    // nothing is stashed for it
    two.mine.write("a.txt", "work\n");
    assert_eq!((kind(two.join(How::Rebase)), &*two.read("a.txt")), ("failed", "work\n"));
    two.mine.git(&["checkout", "-q", "a.txt"]);
    two.join(How::Rebase).unwrap();
    assert_eq!(two.mine.git(&["rev-parse", "beside"]), beside, "another branch stays");
    two.they_push("theirs.txt", "3\n");
    two.fetch();
    two.join(How::Merge).unwrap();
    assert_eq!(two.mine.git(&["rev-list", "--count", "--merges", "origin/main..main"]), "1\n", "it is a merge, and committed");

    // a fetch that would change branches of this repository, or take from more than one, is not started
    for (key, value) in [("remote.origin.fetch", "+refs/heads/*:refs/heads/*"), ("remotes.origin", "origin fork")] {
        two.mine.git(&["config", "--add", key, value]);
        assert!(on(|w| fetch(&two.state(), false, w)).unwrap_err().why.contains("in a terminal"), "{key}");
        two.mine.git(&["config", "--unset", key, &value.replace(['+', '*'], ".")]);
    }
    two.fetch();
}

#[test]
fn a_switch_leaves_the_files_of_a_submodule_alone() {
    let (two, inner) = (Two::new(), Repo::new());
    inner.write("x", "1\n");
    inner.commit();
    two.mine.git(&["-c", "protocol.file.allow=always", "submodule", "-q", "add", root_of(&inner).to_str().unwrap(), "sub"]);
    two.mine.commit();
    two.mine.git(&["branch", "old"]);
    let sub = two.mine.path("sub");
    two.mine.git(&["-C", sub.to_str().unwrap(), "-c", "user.name=T", "-c", "user.email=t@example.com", "commit", "-q", "--allow-empty", "-m", "more"]);
    two.mine.commit();
    let at = || two.mine.git(&["-C", sub.to_str().unwrap(), "rev-parse", "HEAD"]);
    let was = at();
    two.mine.git(&["config", "submodule.recurse", "true"]);
    switch(&two.state(), &two.of("refs/heads/old")).unwrap();
    assert_eq!(at(), was);
}

#[test]
fn branches_are_listed_and_only_a_merged_one_goes() {
    let two = Two::new();
    let root = two.root();
    let tree = tempfile::tempdir().unwrap();
    let away = super::super::real(tree.path()).unwrap().join("away");
    two.mine.git(&["worktree", "add", "-q", "-b", "away", away.to_str().unwrap()]);
    two.mine.git(&["branch", "merged"]);
    create(&two.state(), "open", None, false).unwrap();
    two.mine_commits("b.txt", "1\n");
    switch(&two.state(), &two.of("refs/heads/main")).unwrap();
    let listed = all(&root);
    let of = |name: &str| listed.iter().find(|one| one.name == name).unwrap();
    assert_eq!(listed.iter().map(|one| &*one.name).collect::<BTreeSet<_>>(), ["main", "away", "merged", "open", "origin/main"].into());
    assert_eq!((of("main").here, of("main").upstream.as_deref(), of("origin/main").remote.as_deref()), (true, Some("refs/remotes/origin/main"), Some("origin")));
    assert_eq!((of("away").tree.as_deref(), of("open").tree.as_deref()), (Some(&*super::super::slashed(&away)), None));
    assert_eq!((of("merged").merged, of("open").merged, &*of("open").subject), (true, false, "a commit"));
    let press = |name: &str| Named { full: of(name).full.clone(), commit: of(name).commit.clone() };
    assert_eq!(kind(switch(&two.state(), &press("away"))), "failed", "it is checked out there");
    assert!(delete(&two.state(), &press("open")).unwrap_err().why.contains("it stays"));
    // (git itself would take one that is in what it follows)
    two.mine.git(&["push", "-q", "-u", "origin", "open"]);
    assert!(delete(&two.state(), &press("open")).unwrap_err().why.contains("Not all of its commits are in main"));
    assert!(delete(&two.state(), &press("away")).is_err() && delete(&two.state(), &press("main")).is_err());
    delete(&two.state(), &press("merged")).unwrap();
    assert!(all(&root).iter().all(|one| one.name != "merged"));

    for (name, fine) in
        [("ok/é-1", true), ("main", false), ("-D", false), ("--force", false), ("a b", false), ("a..b", false), ("@{-1}", false), ("@", false), ("HEAD", false), ("-", false), ("", false)]
    {
        assert_eq!(name_problem(&root, name, &|| false).unwrap().is_none(), fine, "{name:?}");
        assert_eq!(create(&two.state(), name, None, false).is_ok(), fine, "{name:?}");
    }
}

// What git takes for something else by its short name is known by its whole one, or refused.
#[test]
fn a_branch_is_the_one_that_was_chosen() {
    let two = Two::new();
    let root = two.root();
    let hub = two.hub.path().to_str().unwrap().to_owned();
    two.they_push("theirs.txt", "1\n");
    two.theirs.git(&["push", "-q", "origin", "HEAD:feature", "HEAD:deep/er"]);
    two.mine.git(&["config", "remote.team/fork.url", &hub]);
    two.mine.git(&["config", "remote.team/fork.fetch", "+refs/heads/*:refs/remotes/team/fork/*"]);
    two.mine.git(&["fetch", "-q", "--all"]);
    // one of this repository is called as the other side's is
    two.mine.git(&["branch", "origin/feature", "main"]);
    let listed = all(&root);
    let of = |full: &str| listed.iter().find(|one| one.full == full).unwrap();
    let theirs = of("refs/remotes/origin/feature");
    assert_eq!((&*theirs.name, &*theirs.own, theirs.remote.as_deref()), ("origin/feature", "feature", Some("origin")));
    let deep = of("refs/remotes/team/fork/deep/er");
    assert_eq!((&*deep.own, deep.remote.as_deref()), ("deep/er", Some("team/fork")));
    create(&two.state(), &theirs.own, Some(&Named { full: theirs.full.clone(), commit: theirs.commit.clone() }), true).unwrap();
    assert_eq!((two.state().seen.at, two.state().upstream), (Some(theirs.commit.clone()), Some("origin/feature".into())));
    assert_eq!(two.state().seen.upstream.unwrap().known, "refs/remotes/origin/feature");

    // names that mean something else to `git switch`
    switch(&two.state(), &two.of("refs/heads/main")).unwrap();
    for name in ["refs/heads/-", "refs/heads/@", "refs/heads/HEAD"] {
        two.mine.git(&["update-ref", name, "refs/heads/feature"]);
        for refused in [switch(&two.state(), &two.of(name)), delete(&two.state(), &two.of(name))] {
            assert!(refused.unwrap_err().why.contains("use a terminal"), "{name}");
        }
        assert_eq!(two.state().branch.as_deref(), Some("main"), "{name}");
        two.mine.git(&["update-ref", "-d", name]);
    }
    assert_eq!(kind(switch(&two.state(), &two.of("refs/remotes/origin/main"))), "failed", "it is none of this repository's");
    let odd = Named { full: "--detach".into(), commit: String::new() };
    assert!(switch(&two.state(), &odd).is_err() && create(&two.state(), "x", Some(&odd), false).is_err());
}

#[test]
fn a_repository_without_commits_a_branch_or_a_remote() {
    let repo = Repo::new();
    let root = root_of(&repo);
    let now = see(&root);
    let seen = Seen { on: Some("refs/heads/main".into()), addresses: now.seen.addresses.clone(), ..Seen::default() };
    assert_eq!(now, State { root: root.clone(), branch: Some("main".into()), seen, ..State::default() });
    assert!(all(&root).is_empty());
    assert!(on(|w| fetch(&see(&root), false, w)).unwrap_err().why.contains("no remote"));
    create(&see(&root), "first", None, false).unwrap();
    assert_eq!(see(&root).branch.as_deref(), Some("first"));
    repo.write("a", "1\n");
    repo.commit();
    repo.git(&["switch", "-q", "--detach"]);
    let detached = see(&root);
    assert_eq!((&detached.branch, detached.head.is_some(), detached.unpushed), (&None, true, None));
    assert!(on(|w| push(&detached, w)).unwrap_err().why.contains("No branch"));
    assert!(join(&detached, How::Forward).is_err());
    // it follows a branch of its own repository: there is nothing to fetch, and a push goes nowhere
    repo.git(&["switch", "-q", "-c", "second", "--track", "first"]);
    on(|w| fetch(&see(&root), true, w)).unwrap();
    assert_eq!((see(&root).upstream.as_deref(), see(&root).target), (Some("first"), None));
    let outside = tempfile::tempdir().unwrap();
    assert!(state(outside.path(), &|| false).unwrap_err().contains("not in a Git repository"));
    // git am leaves rebase-apply/applying (unlike rebase)
    let applying = repo.path(".git/rebase-apply");
    std::fs::create_dir(&applying).unwrap();
    std::fs::write(applying.join("applying"), "").unwrap();
    assert_eq!(see(&root).doing, Some("am"));
    std::fs::remove_dir_all(&applying).unwrap();
    // a folder with a line break in its name (Windows has none), in which a cherry-pick stopped
    #[cfg(unix)]
    {
        let odd = outside.path().canonicalize().unwrap().join("a\nb");
        std::fs::rename(repo.path(""), &odd).unwrap();
        std::fs::create_dir(repo.0.path()).unwrap(); // (its own to take away)
        std::fs::write(odd.join(".git/CHERRY_PICK_HEAD"), "1").unwrap();
        assert_eq!((&see(&odd).root, see(&odd).doing), (&odd, Some("cherry-pick")));
    }
}

// The window asks this by itself, every few seconds.
#[test]
fn to_look_runs_none_of_the_users_programs() {
    let two = Two::new();
    two.mine_commits("b.txt", "b\n");
    two.push().unwrap();
    two.theirs.git(&["pull", "-q"]);
    two.they_push("a.txt", "theirs\n");
    two.mine_commits("a.txt", "mine\n");
    two.fetch();
    assert_eq!(kind(two.join(How::Merge)), "conflict");
    let ran = two.mine.path("ran");
    two.mine.git(&["config", "filter.net.clean", &format!("touch '{}'; cat", ran.display())]);
    two.mine.write(".git/info/attributes", "* filter=net\n");
    two.mine.write("b.txt", "changed\n");
    assert_eq!(two.state().conflicts, 1);
    all(&two.root());
    assert!(!ran.exists());
    two.mine.git(&["diff", "--name-only"]);
    assert!(ran.exists(), "(git does run it for another question)");
}

// The hook goes on for minutes: it ends with the push, and nothing went there.
#[cfg(unix)]
#[test]
fn a_push_that_is_stopped_ends_with_its_hooks() {
    let two = Two::new();
    two.mine_commits("b.txt", "1\n");
    let there = two.hub(&["rev-parse", "main"]);
    let hook = two.mine.program(".git/hooks/pre-push", "#!/bin/sh\necho 'the hook runs' >&2\nsleep 300 &\necho $! > .git/pid\nwait\n");
    let (heard, since) = (RefCell::new(String::new()), std::time::Instant::now());
    let runs = Cell::new(false);
    let stop = || {
        runs.set(two.mine.path(".git/pid").metadata().is_ok_and(|pid| pid.len() > 0) && heard.borrow().contains("the hook runs"));
        runs.get()
    };
    let stopped = push(&two.state(), &mut Watch { stop: &stop, hears: &mut |said| heard.borrow_mut().push_str(said) });
    assert_eq!(kind(stopped), "stopped");
    assert!(runs.get() && since.elapsed() < Duration::from_secs(120));
    let pid: i32 = two.read(".git/pid").trim().parse().unwrap();
    // SAFETY: signal 0 only asks whether it is there.
    let gone = || unsafe { libc::kill(pid, 0) } != 0;
    let until = std::time::Instant::now() + Duration::from_secs(60);
    while !gone() && std::time::Instant::now() < until {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(gone(), "what the hook started is gone too");
    assert_eq!(two.hub(&["rev-parse", "main"]), there);
    std::fs::remove_file(hook).unwrap();
    two.push().unwrap();
    assert_eq!(two.stands().4, Some(0));
}

// Not for the length of what it prints: it would be left half way.
#[test]
fn what_changes_something_is_not_ended_for_what_it_prints() {
    let repo = Repo::new();
    let much = "a line\n".repeat(1 << 20);
    repo.write("much", &much);
    repo.commit();
    let prints = ["cat-file", "blob", "HEAD:much"];
    assert_eq!(Git::acts(&root_of(&repo), None).does(&prints), Ok(()));
    assert_eq!(Git::looks(&root_of(&repo)).run(&prints, 1 << 20), Err(Failed::TooBig));
    assert!(!Failed::TooBig.to_string().contains("file"));
}

#[test]
fn no_password_is_ever_said() {
    let failed = |said: &str| Trouble::from(exit(said.as_bytes(), false));
    // each letter that may stand in the user part, and those that may not and do
    for c in (0x21..0x7f_u8).map(char::from).chain([' ', 'é', '\t']) {
        for who in [format!("me:hun{c}ter2"), format!("me:{c}hunter2"), format!("me:hunter2{c}"), format!("hunter2{c}x:"), format!("me:1{c}hunter2")] {
            for said in [
                format!("fatal: unable to access 'https://{who}@example.com/x.git/': no"),
                format!("remote: see ssh://{who}@example.com:22/x"),
                format!("a https://b.c/d and http://{who}@example.com"),
            ] {
                let told = serde_json::to_string(&failed(&said)).unwrap() + &exit(said.as_bytes(), false).to_string();
                assert!(!told.contains("hunter2") && told.contains("example.com"), "{said} -> {told}");
            }
        }
    }
    for said in ["no address: a@b.c", "https://example.com:8443/a@b", "see https://example.com. Or a@b.c", "http://localhost:80/@x", "ssh://[::1]:22/a@b"] {
        assert_eq!(redact(said), said);
    }
    // what was cut has no start by which it is known
    let cut = b"nter2@example.com/x\nfatal: no\n";
    assert_eq!(exit(cut, true), Failed::Exit("fatal: no".into()));
    assert_eq!(exit(b"nter2@example.com/x", true), Failed::Exit(String::new()));
    assert_eq!(failed("fatal: could not read Username for 'https://example.com': terminal prompts disabled").kind, "sign_in");
    assert_eq!(failed("git@example.com: Permission denied (publickey).\nfatal: Could not read from remote repository.").kind, "sign_in");

    assert_eq!(progress("remote: Counting objects: 100% (5/5), done.\rReceiving objects:   7% (1/14)\rReceiving objects:  45% (6/14)\r"), Some(45));
    assert_eq!(progress("To example.com"), None);
}

// So much is said that its start is let go: in the middle of an address.
#[cfg(unix)]
#[test]
fn a_password_in_what_is_cut_is_not_said() {
    let two = Two::new();
    two.mine_commits("b.txt", "1\n");
    two.mine.program(".git/hooks/pre-push", "#!/bin/sh\ni=0\nwho=me:hunter2\nwhile [ $i -lt 6000 ]; do echo \"https://$who@example.com/$i\"; i=$((i+1)); done >&2\nexit 1\n");
    let told = serde_json::to_string(&two.push().unwrap_err()).unwrap();
    assert!(!told.contains("hunter2") && told.contains("https://example.com/5999"), "{told}");
}

// Nothing git starts for the user may ask anything: there is nobody to answer.
#[cfg(unix)]
#[test]
fn it_asks_nobody_for_a_password() {
    let two = Two::new();
    let root = two.root();
    let asked = two.mine.path("asked");
    let asks = two.mine.program("askpass", &format!("#!/bin/sh\ntouch '{}'\necho secret\n", asked.display()));
    two.mine.git(&["config", "core.askPass", asks.to_str().unwrap()]);
    // an ssh that only says how it was called
    let ssh = two.mine.program("ssh", "#!/bin/sh\necho \"called with $*\" >&2\nexit 255\n");
    two.mine.git(&["config", "core.sshCommand", ssh.to_str().unwrap()]);
    two.mine.git(&["config", "remote.origin.url", "ssh://me@example.invalid/x.git"]);
    let failed = on(|w| fetch(&two.state(), false, w)).unwrap_err();
    assert!(failed.said.contains("BatchMode=yes") && failed.said.contains("example.invalid"), "{failed:?}");
    // git's own question, of a helper that has no answer
    let credential = Git::acts(&root, None).reads("protocol=https\nhost=example.invalid\n\n").run(&["credential", "fill"], 1 << 16);
    assert_eq!(Trouble::from(credential.unwrap_err()).kind, "sign_in");
    assert!(!asked.exists());
    two.mine.git(&["config", "ssh.variant", "plink"]);
    assert_eq!(ssh_command(&root), None);
}
