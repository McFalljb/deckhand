//! The `git` launcher, against the real `git` and folders that are set as traps.

use deckhand_files::git::{Command, Found, Git, GitError, Output, Repository, RunLimits};
use std::{
    fs,
    os::unix::fs::{MetadataExt, PermissionsExt, symlink},
    path::PathBuf,
    sync::atomic::{AtomicBool, Ordering::Relaxed},
    time::{Duration, Instant},
};

const LIMITS: RunLimits = RunLimits { time: Duration::from_secs(20), grace: Duration::from_secs(2), output: 1 << 20 };
/// Nobody stops it.
static GO: AtomicBool = AtomicBool::new(false);

struct Place {
    _folder: tempfile::TempDir,
    root: PathBuf,
    program: PathBuf,
}

impl Place {
    fn new() -> Self {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path().canonicalize().unwrap();
        fs::create_dir(root.join("home")).unwrap();
        let place = Self { _folder: folder, program: root.join("git"), root };
        // the real git, with none of this machine's settings
        place.script("git", &format!("HOME='{}' GIT_CONFIG_NOSYSTEM=1 GIT_CONFIG_GLOBAL='{0}/settings' exec git \"$@\"", place.at("home").display()));
        place.write("home/settings", "[user]\nname = t\nemail = t@example.invalid\n[init]\ndefaultBranch = main\n[protocol \"file\"]\nallow = always\n");
        place
    }

    fn at(&self, path: &str) -> PathBuf {
        self.root.join(path)
    }

    fn write(&self, path: &str, text: &str) {
        fs::write(self.at(path), text).unwrap();
    }

    fn script(&self, path: &str, text: &str) -> PathBuf {
        self.write(path, &format!("#!/bin/sh\n{text}\n"));
        fs::set_permissions(self.at(path), fs::Permissions::from_mode(0o755)).unwrap();
        self.at(path)
    }

    /// `git` as anybody runs it, with nothing turned off. Whether it succeeds.
    fn plain(&self, within: &str, args: &[&str]) -> bool {
        std::process::Command::new(self.at("git")).current_dir(self.at(within)).args(args).output().unwrap().status.success()
    }

    /// A repository with one commit of the file `a`.
    fn repository(&self, name: &str) {
        assert!(self.plain("", &["init", "-q", name]));
        self.write(&format!("{name}/a"), name);
        assert!(self.plain(name, &["add", "."]) && self.plain(name, &["commit", "-qm", name]));
    }

    fn git<'a>(&'a self, guests: &'a [PathBuf]) -> Git<'a> {
        Git { program: &self.program, guests, limits: LIMITS }
    }

    fn look(&self, path: &str) -> Result<Option<Found>, GitError> {
        self.git(&[]).find(&self.at(path), &GO)
    }

    fn find(&self, path: &str) -> Found {
        self.look(path).unwrap().unwrap()
    }

    /// Gives a file another time and the same text.
    fn touch(&self, path: &str) {
        let long_ago = std::time::UNIX_EPOCH + Duration::from_secs(fs::metadata(self.at(path)).unwrap().mtime() as u64 / 2);
        fs::File::options().write(true).open(self.at(path)).unwrap().set_modified(long_ago).unwrap();
    }

    /// A program that leaves a mark, which says that something ran it.
    fn trap(&self) -> String {
        let mark = self.at("mark").display().to_string();
        self.script("trap", &format!("echo ran >> '{mark}'; cat")).display().to_string()
    }

    fn was_caught(&self) -> bool {
        fs::remove_file(self.at("mark")).is_ok()
    }

    fn run_with(&self, guests: &[PathBuf], repository: &Repository, command: Command, args: &[&str], input: &str) -> Result<Output, GitError> {
        self.git(guests).run(repository, command, args, input.as_bytes(), &GO)
    }

    fn run(&self, repository: &Repository, command: Command, args: &[&str], input: &str) -> String {
        let output = self.run_with(&[], repository, command, args, input).unwrap();
        assert_eq!((output.code, output.errors.as_str()), (0, ""), "{command:?} {args:?}");
        String::from_utf8(output.bytes).unwrap()
    }
}

const STATUS: &[&str] = &["--porcelain=v1", "-z", "--untracked-files=all"];

/// Every command, at least once, as the Changes view and the worktrees use them.
fn run_all(place: &Place, repository: &Repository) {
    let run = |command, args: &[&str], input: &str| place.run(repository, command, args, input);
    let file = repository.work_tree().join("a");
    fs::write(&file, "changed\n").unwrap();
    assert!(run(Command::Status, STATUS, "").contains(" M a\0"));
    let patch = run(Command::Diff, &["--no-color", "-M", "--", "a"], "");
    assert!(patch.contains("+changed"));
    assert!(run(Command::Diff, &["--numstat", "-z", "HEAD"], "").contains("\ta\0"));
    run(Command::Apply, &["--cached", "--whitespace=nowarn"], &patch);
    run(Command::Restore, &["--staged", "--", "a"], "");
    fs::write(repository.work_tree().join("new"), "new").unwrap();
    run(Command::UpdateIndex, &["--add", "--remove", "-z", "--stdin"], "a\0new\0");
    let staged = run(Command::Status, STATUS, "");
    assert!(staged.contains("M  a\0") && staged.contains("A  new\0"), "{staged}");
    run(Command::Rm, &["--cached", "-q", "--", "new"], "");
    fs::remove_file(repository.work_tree().join("new")).unwrap();
    run(Command::Restore, &["--source=HEAD", "--staged", "--worktree", "--", "a"], "");
    assert_ne!(fs::read_to_string(&file).unwrap(), "changed\n");
    run(Command::Branch, &["one"], "");
    run(Command::Branch, &["-d", "--", "one"], "");
    run(Command::SymbolicRef, &["refs/remotes/origin/HEAD", "refs/heads/main"], "");
    assert_eq!(run(Command::SymbolicRef, &["--short", "HEAD"], ""), "main\n");
    let tree = place.at("tree").display().to_string();
    run(Command::Worktree, &["add", "-q", &tree], "");
    assert!(run(Command::Worktree, &["list", "--porcelain", "-z"], "").contains(&tree));
    let has_submodule = repository.work_tree().join(".gitmodules").exists();
    if has_submodule {
        run(Command::Worktree, &["remove", "--force", "--force", &tree], "");
    } else {
        run(Command::Worktree, &["remove", &tree], "");
    }
    run(Command::Branch, &["-D", "--", "tree"], "");
    let head = run(Command::RevParse, &["HEAD"], "");
    assert_eq!(run(Command::MergeBase, &["HEAD", "main"], ""), head);
    assert!(run(Command::RevList, &["HEAD"], "").contains(head.trim()));
    assert!(run(Command::ForEachRef, &["refs/heads"], "").contains(head.trim()) && run(Command::ShowRef, &["--verify", "refs/heads/main"], "").contains(head.trim()));
    assert!(run(Command::LsFiles, &["-z", "--cached", "--others", "--exclude-standard"], "").contains("a\0"));
    assert_eq!(place.run_with(&[], repository, Command::CheckIgnore, &["--stdin", "-z"], "a\0").unwrap().code, 1);
}

#[test]
fn a_repository_is_found_from_any_folder_in_it() {
    let place = Place::new();
    assert_eq!(place.look("home").unwrap(), None);
    assert!(matches!(place.look("none"), Err(GitError::Missing(_))));
    place.repository("r");
    fs::create_dir_all(place.at("r/x/.git")).unwrap(); // only a folder with this name
    let found = place.find("r/x");
    assert_eq!((found.is_redirected, found.repository.work_tree(), found.repository.git_dir(), found.repository.common_dir()), (false, &*place.at("r"), &*place.at("r/.git"), &*place.at("r/.git")));
    // and it can be kept
    let kept: Repository = serde_json::from_str(&serde_json::to_string(&found.repository).unwrap()).unwrap();
    assert_eq!(kept, found.repository);
    run_all(&place, &kept);

    assert!(place.plain("r", &["worktree", "add", "-q", "../w"]));
    let worktree = place.find("w");
    assert_eq!((worktree.is_redirected, worktree.repository.git_dir(), worktree.repository.common_dir()), (false, &*place.at("r/.git/worktrees/w"), &*place.at("r/.git")));
    place.write("w/a", "in the worktree");
    assert_eq!(place.run(&worktree.repository, Command::Status, STATUS, ""), " M a\0");
    assert_eq!(place.run(&found.repository, Command::Status, STATUS, ""), "");
    // with a path that starts at its own folder, as git can write it
    place.write("r/.git/worktrees/w/gitdir", "../../../../w/.git\n");
    assert!(!place.find("w").is_redirected);
}

#[test]
fn a_git_file_that_leads_elsewhere_is_said_to() {
    let place = Place::new();
    place.repository("victim");
    assert!(place.plain("victim", &["worktree", "add", "-q", "../w"]));
    for name in ["to-main", "to-worktree", "link", "none", "text"] {
        fs::create_dir(place.at(name)).unwrap();
    }
    place.write("to-main/.git", &format!("gitdir: {}\n", place.at("victim/.git").display()));
    place.write("to-worktree/.git", "gitdir: ../victim/.git/worktrees/w\n");
    symlink(place.at("victim/.git"), place.at("link/.git")).unwrap();
    for name in ["to-main", "to-worktree", "link"] {
        let found = place.find(name);
        assert!(found.is_redirected && found.repository.work_tree() == place.at(name) && found.repository.common_dir() == place.at("victim/.git"), "{name}");
    }
    // a folder of its own that has its branches elsewhere
    fs::create_dir_all(place.at("evil/.git")).unwrap();
    place.write("evil/.git/HEAD", "ref: refs/heads/main\n");
    place.write("evil/.git/commondir", "../../victim/.git\n");
    let evil = place.find("evil");
    assert!(evil.is_redirected && evil.repository.common_dir() == place.at("victim/.git"));
    // a folder that says it is a worktree of the victim, which doesn't know it
    fs::create_dir_all(place.at("forged/git")).unwrap();
    for (name, text) in [("git/HEAD", "ref: refs/heads/main\n"), ("git/commondir", "../../victim/.git\n"), ("git/gitdir", "../.git\n"), (".git", "gitdir: git\n")] {
        place.write(&format!("forged/{name}"), text);
    }
    let forged = place.find("forged");
    assert!(forged.is_redirected && forged.repository.common_dir() == place.at("victim/.git"));
    // a worktree's way back that is a link counts for nothing
    assert!(!place.find("w").is_redirected);
    let back = place.at("victim/.git/worktrees/w/gitdir");
    fs::rename(&back, place.at("back")).unwrap();
    symlink(place.at("back"), &back).unwrap();
    assert!(place.find("w").is_redirected);

    place.write("none/.git", "gitdir: nowhere\n");
    assert!(matches!(place.look("none"), Err(GitError::Missing(_))));
    for text in ["", "something\n", "gitdir:\n", "gitdir: ../home\n"] {
        place.write("text/.git", text);
        assert!(matches!(place.look("text"), Err(GitError::Malformed(_))), "{text}");
    }
}

#[test]
fn a_repository_that_became_another_one_is_refused() {
    let place = Place::new();
    place.repository("r");
    place.repository("other");
    assert!(place.plain("r", &["worktree", "add", "-q", "../w"]));
    let (main, worktree) = (place.find("r").repository, place.find("w").repository);
    let status = |repository| place.run_with(&[], repository, Command::Status, STATUS, "");
    let head = place.run(&main, Command::RevParse, &["HEAD"], "");

    // the settings can't name another checkout
    assert!(place.plain("r", &["config", "core.worktree", &place.at("other").display().to_string()]));
    assert_eq!(place.run(&main, Command::RevParse, &["--show-toplevel"], "").trim(), place.at("r").display().to_string());
    assert!(place.plain("r", &["config", "--unset", "core.worktree"]));

    // a file that moves the branches elsewhere
    let elsewhere = place.at("other/.git").display().to_string();
    place.write("r/.git/commondir", &elsewhere);
    assert!(matches!(status(&main), Err(GitError::Redirected(_))));
    fs::remove_file(place.at("r/.git/commondir")).unwrap();
    let own = fs::read_to_string(place.at("r/.git/worktrees/w/commondir")).unwrap();
    place.write("r/.git/worktrees/w/commondir", &elsewhere);
    assert!(matches!(status(&worktree), Err(GitError::Redirected(_))));
    place.write("r/.git/worktrees/w/commondir", &own);
    assert!(status(&worktree).is_ok());

    // the checkout's own pointer isn't asked again
    place.write("w/.git", &format!("gitdir: {elsewhere}\n"));
    assert_eq!(place.run(&worktree, Command::RevParse, &["HEAD"], ""), head);

    // a pointer or a link in place of the folder
    fs::rename(place.at("r/.git"), place.at("kept")).unwrap();
    assert!(matches!(status(&main), Err(GitError::Missing(_))));
    place.write("r/.git", &format!("gitdir: {elsewhere}\n"));
    assert!(matches!(status(&main), Err(GitError::Missing(_))));
    fs::remove_file(place.at("r/.git")).unwrap();
    symlink(&elsewhere, place.at("r/.git")).unwrap();
    assert!(matches!(status(&main), Err(GitError::Missing(_))));
    fs::remove_file(place.at("r/.git")).unwrap();
    fs::rename(place.at("kept"), place.at("r/.git")).unwrap();
    assert!(status(&main).is_ok());
    // and one above it
    fs::rename(place.at("r"), place.at("moved")).unwrap();
    symlink(place.at("moved"), place.at("r")).unwrap();
    assert!(matches!(status(&main), Err(GitError::Missing(_))));
    // however far above it
    fs::create_dir(place.at("above")).unwrap();
    place.repository("above/r");
    let inner = place.find("above/r").repository;
    assert!(status(&inner).is_ok());
    fs::rename(place.at("above"), place.at("aside")).unwrap();
    symlink(place.at("aside"), place.at("above")).unwrap();
    assert!(matches!(status(&inner), Err(GitError::Missing(_))));
}

#[test]
fn a_repository_that_a_guest_can_write_to_is_refused() {
    let place = Place::new();
    place.repository("r");
    assert!(place.plain("r", &["worktree", "add", "-q", "../w"]));
    let (main, worktree) = (place.find("r").repository, place.find("w").repository);
    symlink(place.at("r"), place.at("alias")).unwrap();
    let status = |guest: &str, repository| place.run_with(&[place.at("home"), place.at(guest)], repository, Command::Status, STATUS, "");
    for guest in ["r", "r/.git", "r/.git/worktrees/w", "alias", ""] {
        assert!(matches!(status(guest, &main), Err(GitError::Guest(_))), "{guest}");
        assert!(matches!(status(guest, &worktree), Err(GitError::Guest(_))), "{guest}");
    }
    // a guest's checkout of a repository that it can't write to
    assert!(status("w", &worktree).is_ok() && status("none", &main).is_ok());
}

#[test]
fn no_program_that_the_repository_names_is_run() {
    let place = Place::new();
    place.repository("r");
    let trap = place.trap();
    let set = |key: &str, value: &str| assert!(place.plain("r", &["config", "--add", key, value]), "{key}");
    let events = ["reference-transaction", "post-index-change", "post-checkout", "pre-commit", "pre-applypatch"];
    fs::create_dir_all(place.at("hooks")).unwrap();
    for event in events {
        place.script(&format!("r/.git/hooks/{event}"), &format!("exec '{trap}' < /dev/null"));
        fs::copy(place.at("r/.git/hooks").join(event), place.at("hooks").join(event)).unwrap();
    }
    // without the launcher they all run
    assert!(place.plain("r", &["branch", "by-hook"]) && place.was_caught());
    set("core.hooksPath", &place.at("hooks").display().to_string());
    assert!(place.plain("r", &["branch", "by-other-hook"]) && place.was_caught());
    set("core.fsmonitor", &trap);
    assert!(place.plain("r", &["status"]) && place.was_caught());
    place.write("r/.git/info/attributes", "a diff=trap\n");
    set("diff.trap.textconv", &trap);
    set("diff.trap.command", &trap);
    set("diff.external", &trap);
    set("core.pager", &trap);
    set("pager.status", "true");
    // (an old git doesn't know these; a new one ran them for v1)
    for name in ["trap", "a=b", "with.dots", "Upper case"] {
        set(&format!("hook.{name}.command"), &trap);
        for event in events {
            set(&format!("hook.{name}.event"), event);
        }
    }
    let repository = place.find("r").repository;
    run_all(&place, &repository);
    place.touch("r/a");
    place.run(&repository, Command::Diff, &[], "");
    assert!(!place.was_caught());
}

#[test]
fn an_option_that_is_not_listed_never_reaches_git() {
    let place = Place::new();
    place.repository("r");
    let trap = place.trap();
    let set = |key: &str, value: &str| assert!(place.plain("r", &["config", key, value]), "{key}");
    place.write("r/.git/info/attributes", "a diff=trap merge=trap\n");
    for key in ["diff.external", "diff.trap.command", "diff.trap.textconv", "merge.trap.driver", "gpg.program", "core.editor"] {
        set(key, &trap);
    }
    let repository = place.find("r").repository;
    // a patch that fits only by a merge
    place.write("r/a", "one\n");
    let patch = place.run(&repository, Command::Diff, &[], "");
    place.write("r/a", "two\n");
    assert!(place.plain("r", &["add", "a"]) && !place.was_caught());
    let runs = |command, args: &[&str], input: &str| place.run_with(&[], &repository, command, args, input);
    // without the list these run it
    assert!(place.plain("r", &["status", "-v"]) && place.was_caught());

    let refused: &[(Command, &[&str])] = &[
        (Command::Status, &["-v"]),
        (Command::Status, &["-vv"]),
        (Command::Status, &["--porcelain=v1", "--verb"]),
        (Command::Apply, &["-3"]),
        (Command::Apply, &["--cached", "--3way"]),
        (Command::Diff, &["--ext-diff"]),
        (Command::Diff, &["--textconv", "HEAD"]),
        (Command::Diff, &["--output=../written"]),
        (Command::Diff, &["HEAD", "--ext-diff"]),
        (Command::Branch, &["--edit-description"]),
        (Command::ForEachRef, &["--format=%(signature)"]),
        (Command::ForEachRef, &["--format=%(refname) %(*signature:grade)"]),
        (Command::Restore, &["--merge", "--", "a"]),
        (Command::Restore, &["-p"]),
        // a branch by the name of an option
        (Command::Branch, &["-D", "main"]),
        (Command::Branch, &["--force", "main"]),
        (Command::RevList, &["--count", "-D"]),
        (Command::Worktree, &["add", "tree", "-f"]),
        (Command::LsFiles, &["-"]),
    ];
    let branches = || place.run(&repository, Command::ForEachRef, &["--format=%(refname:short)", "refs/heads"], "");
    for (command, args) in refused {
        assert!(matches!(runs(*command, args, &patch), Err(GitError::NotAllowed(_))), "{command:?} {args:?}");
        assert!(!place.was_caught(), "{command:?} {args:?}");
    }
    assert_eq!(branches(), "main\n");
    assert!(!place.at("written").exists());
    // behind the two dashes it is only a name
    place.write("r/-v", "new");
    assert_eq!(place.run(&repository, Command::LsFiles, &["-z", "--others", "--", "-v"], ""), "-v\0");
}

#[test]
fn nothing_in_a_submodule_is_run() {
    let place = Place::new();
    place.repository("inner");
    place.write("inner/.gitattributes", "* filter=trap\n");
    assert!(place.plain("inner", &["add", "."]) && place.plain("inner", &["commit", "-qm", "attributes"]));
    place.repository("r");
    assert!(place.plain("r", &["submodule", "add", "-q", "../inner", "sub"]) && place.plain("r", &["commit", "-qm", "sub"]));
    let trap = place.trap();
    for key in ["filter.trap.clean", "filter.trap.smudge", "core.fsmonitor"] {
        assert!(place.plain("r/sub", &["config", key, &trap]));
    }
    place.write("r/sub/a", "longer than before");
    // the repository asks for as much as it can
    for (key, value) in [("submodule.recurse", "true"), ("diff.submodule", "diff"), ("status.submoduleSummary", "true"), ("submodule.sub.ignore", "none"), ("diff.ignoreSubmodules", "none")] {
        assert!(place.plain("r", &["config", key, value]));
    }
    assert!(place.plain("r", &["config", "-f", ".gitmodules", "submodule.sub.ignore", "none"]));
    for event in ["reference-transaction", "post-index-change"] {
        place.script(&format!("r/.git/modules/sub/hooks/{event}"), &format!("exec '{trap}' < /dev/null"));
        assert!(place.plain("r/sub", &["config", "--add", "hook.trap.event", event]));
    }
    assert!(place.plain("r/sub", &["config", "hook.trap.command", &trap]));
    place.was_caught();
    assert!(place.plain("r", &["status"]) && place.was_caught());
    assert!(place.plain("r", &["add", "-A"]) && place.was_caught());
    assert!(place.plain("r", &["reset", "-q"]));
    place.was_caught();

    let repository = place.find("r").repository;
    let status = |repository: &Repository| place.run(repository, Command::Status, STATUS, "");
    assert!(!status(&repository).contains("sub"), "what isn't committed in it isn't seen from here");
    // a commit that moved is, and needs nothing but its name
    let head = |within: &str| fs::read_to_string(place.at(within)).unwrap();
    let before = head("r/.git/modules/sub/refs/heads/main");
    assert!(place.plain("r/sub", &["commit", "-qam", "more"]) && place.was_caught());
    let after = head("r/.git/modules/sub/refs/heads/main");
    place.write("r/sub/a", "and changed again");
    assert!(status(&repository).contains(" M sub\0"));
    for args in [&[][..], &["HEAD"], &["-M", "--no-color", "HEAD", "--", "sub"]] {
        let patch = place.run(&repository, Command::Diff, args, "");
        assert!(patch.contains(&format!("-Subproject commit {before}+Subproject commit {after}")), "{patch}");
    }
    run_all(&place, &repository);
    let long = place.run(&repository, Command::Status, &[], "");
    assert!(long.contains("modified:   sub") && !long.contains("* sub"), "{long}");
    place.run(&repository, Command::UpdateIndex, &["--add", "--remove", "-z", "--stdin"], "sub\0");
    place.run(&repository, Command::Restore, &["--source=HEAD", "--staged", "--worktree", "--", "sub"], "");
    assert!(!place.was_caught());
    // one opened by itself says that it is somebody's
    assert!(place.find("r/sub").is_redirected);
}

#[test]
fn a_submodule_is_a_repository_of_its_own() {
    let place = Place::new();
    for name in ["inner", "r", "other"] {
        place.repository(name);
    }
    let submodules = |repository: &Repository| place.git(&[]).submodules(repository, &GO).unwrap();
    let main = place.find("r").repository;
    assert!(submodules(&main).is_empty());
    assert!(place.plain("r", &["submodule", "add", "-q", "--name", "a name", "../inner", "lib/one"]));
    // one that has its git folder in itself, one that isn't there yet, and one that git doesn't know
    assert!(place.plain("r", &["clone", "-q", "../inner", "two"]) && place.plain("r", &["submodule", "add", "-q", "../inner", "two"]));
    assert!(place.plain("r", &["submodule", "add", "-q", "../inner", "three"]) && place.plain("r", &["submodule", "-q", "deinit", "-f", "three"]));
    let settings = fs::read_to_string(place.at("r/.gitmodules")).unwrap();
    // what a guest could write there: a way out, a name for nothing, another one's name, and a folder that is no submodule
    assert!(place.plain("r", &["clone", "-q", "../inner", "four"]));
    let more = |all: &[(&str, &str)]| all.iter().map(|(name, path)| format!("[submodule \"{name}\"]\n\tpath = {path}\n")).collect::<String>();
    let (before, after) = (more(&[("../../../other/.git", "lib/one"), ("none", "lib/one")]), more(&[("three", "lib/one"), ("four", "four"), ("a", "a"), ("out", "../inner")]));
    place.write("r/.gitmodules", &format!("{before}{settings}{after}"));
    let found = submodules(&main);
    let seen: Vec<_> = found.iter().map(|sub| (sub.path.to_str().unwrap(), sub.repository.work_tree(), sub.repository.git_dir())).collect();
    assert_eq!(seen, [("lib/one", &*place.at("r/lib/one"), &*place.at("r/.git/modules/a name")), ("two", &*place.at("r/two"), &*place.at("r/two/.git"))]);

    // it is looked at like any other
    place.write("r/lib/one/a", "changed inside");
    assert_eq!(place.run(&found[0].repository, Command::Status, STATUS, ""), " M a\0");
    let guests = [place.at("r/two"), place.at("r/lib")];
    assert!(place.run_with(&guests, &found[0].repository, Command::Status, STATUS, "").is_ok());
    assert!(matches!(place.run_with(&guests, &found[1].repository, Command::Status, STATUS, ""), Err(GitError::Guest(_))));
    // where its own file points to doesn't matter
    place.write("r/lib/one/.git", &format!("gitdir: {}\n", place.at("other/.git").display()));
    assert_eq!(submodules(&main), found);
    // and a folder that is a link isn't one
    fs::rename(place.at("r/lib/one"), place.at("one")).unwrap();
    symlink(place.at("one"), place.at("r/lib/one")).unwrap();
    assert!(submodules(&main).iter().all(|sub| place.run_with(&[], &sub.repository, Command::Status, STATUS, "").is_err() == (sub.path == *"lib/one")));

    // the checkout is looked at before anything in it is, such as settings that are no use
    let settings = fs::read_to_string(place.at("r/.gitmodules")).unwrap();
    place.write("r/.gitmodules", "[submodule");
    fs::rename(place.at("r"), place.at("moved")).unwrap();
    symlink(place.at("moved"), place.at("r")).unwrap();
    assert!(matches!(place.git(&[]).submodules(&main, &GO), Err(GitError::Missing(_))));
    fs::remove_file(place.at("r")).unwrap();
    fs::rename(place.at("moved"), place.at("r")).unwrap();
    place.write("r/.gitmodules", &settings);
    assert_eq!(submodules(&main).len(), 2);

    for text in ["[submodule \"x\"\n", "[submodule \"x\"]\npath\n"] {
        place.write("r/.gitmodules", text);
        assert!(matches!(place.git(&[]).submodules(&main, &GO), Err(GitError::Malformed(_))), "{text}");
    }
    fs::remove_file(place.at("r/.gitmodules")).unwrap();
    assert!(submodules(&main).is_empty());
}

#[test]
fn a_file_with_only_another_time_is_not_changed() {
    let place = Place::new();
    place.repository("r");
    let repository = place.find("r").repository;
    let index = || fs::read(place.at("r/.git/index")).unwrap();
    let before = index();
    place.touch("r/a");
    assert_eq!(place.run(&repository, Command::Status, STATUS, ""), "");
    assert!(index() == before);
    for args in [&[][..], &["--numstat", "-z", "-M", "HEAD"], &["--name-status", "-z", "-M", "HEAD"]] {
        place.touch("r/a");
        assert_eq!(place.run(&repository, Command::Diff, args, ""), "", "{args:?}");
    }
}

#[test]
fn paths_are_names_and_not_patterns() {
    let place = Place::new();
    place.repository("r");
    for name in ["*", ":(top)x", "b"] {
        place.write(&format!("r/{name}"), "1");
    }
    let repository = place.find("r").repository;
    assert_eq!(place.run(&repository, Command::LsFiles, &["-z", "--others", "--", "*"], ""), "*\0");
    assert_eq!(place.run(&repository, Command::LsFiles, &["-z", "--others", "--", ":(top)x"], ""), ":(top)x\0");
}

#[test]
fn a_run_ends_with_all_that_it_started() {
    let place = Place::new();
    place.repository("r");
    let repository = place.find("r").repository;
    let alive = place.at("alive").display().to_string();
    let run = |script: &str, limits: RunLimits, stop: &AtomicBool| {
        let program = place.script("stand-in", script);
        Git { program: &program, guests: &[], limits }.run(&repository, Command::Status, STATUS, b"", stop)
    };
    let short = RunLimits { time: Duration::from_millis(300), grace: Duration::from_millis(100), output: 1000 };
    // (every script ends by itself too: nothing else ends it where `run` doesn't)
    let repeat = |times: u32, what: &str| format!("i=0; while [ $i -lt {times} ]; do i=$((i+1)); {what}; done");
    // it writes a line for as long as it lives, and holds the pipes
    let child = format!("(trap '' TERM; {}) &", repeat(1000, &format!("echo >> '{alive}'; sleep 0.02")));
    let is_quiet = || {
        let size = || fs::metadata(&alive).unwrap().len();
        let before = size();
        std::thread::sleep(Duration::from_millis(150));
        let is_quiet = before > 0 && size() == before;
        fs::remove_file(&alive).unwrap();
        is_quiet
    };
    let wait = repeat(1000, &format!("[ -s '{alive}' ] && break; sleep 0.01"));

    let start = Instant::now();
    assert!(matches!(run(&format!("{child}\n{wait}\nsleep 20"), short, &GO), Err(GitError::TimedOut)));
    assert!(is_quiet());
    assert!(matches!(run(&format!("trap '' TERM\n{child}\n{wait}\nsleep 20"), short, &GO), Err(GitError::TimedOut)));
    assert!(is_quiet());
    let output = run(&format!("{child}\n{wait}\necho done; echo wrong >&2; exit 3"), LIMITS, &GO).unwrap();
    assert_eq!((output.bytes.as_slice(), output.code, output.errors.as_str()), (&b"done\n"[..], 3, "wrong\n"));
    assert!(is_quiet());

    // it is asked to end first, and has the time to tidy up
    let tidy = place.at("tidy");
    let asks = format!("trap \"echo > '{}'; exit\" TERM\n{}", tidy.display(), repeat(3000, "sleep 0.01"));
    assert!(matches!(run(&asks, RunLimits { grace: Duration::from_secs(10), ..short }, &GO), Err(GitError::TimedOut)) && tidy.exists());

    // too much, for ever, on either side
    assert!(matches!(run("yes 12345678", RunLimits { time: LIMITS.time, ..short }, &GO), Err(GitError::TooMuch)));
    assert!(matches!(run("yes >&2", short, &GO), Err(GitError::TimedOut)));
    assert_eq!(run("head -c 1000 /dev/zero", RunLimits { time: LIMITS.time, ..short }, &GO).unwrap().bytes.len(), 1000);
    assert!(matches!(run("head -c 1001 /dev/zero", RunLimits { time: LIMITS.time, ..short }, &GO), Err(GitError::TooMuch)));
    assert!(matches!(run("kill -9 $$", LIMITS, &GO), Err(GitError::Killed)));

    let stop = AtomicBool::new(false);
    std::thread::scope(|scope| {
        scope.spawn(|| {
            std::thread::sleep(Duration::from_millis(100));
            stop.store(true, Relaxed);
        });
        assert!(matches!(run("sleep 20", LIMITS, &stop), Err(GitError::Stopped)));
    });
    assert!(start.elapsed() < Duration::from_secs(15), "{:?}", start.elapsed());
}

#[test]
fn a_large_input_and_a_large_answer_dont_wait_for_each_other() {
    let place = Place::new();
    place.repository("r");
    let repository = place.find("r").repository;
    let input = "0123456789abcde\n".repeat(1 << 16);
    let echo = place.script("echo", "cat");
    let limits = RunLimits { output: input.len(), ..LIMITS };
    let output = Git { program: &echo, guests: &[], limits }.run(&repository, Command::Status, STATUS, input.as_bytes(), &GO).unwrap();
    assert!(output.bytes == input.as_bytes());
    // and one that isn't read is no error
    let deaf = place.script("deaf", "exec <&-; echo done");
    assert_eq!(Git { program: &deaf, guests: &[], limits }.run(&repository, Command::Status, STATUS, input.as_bytes(), &GO).unwrap().bytes, b"done\n");
    let none = place.at("no-such-program");
    assert!(matches!(Git { program: &none, guests: &[], limits }.run(&repository, Command::Status, STATUS, b"", &GO), Err(GitError::Io(_))));
}
