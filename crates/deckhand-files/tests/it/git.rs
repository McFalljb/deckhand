//! The `git` launcher, against the real `git` and folders that are set as traps.

use deckhand_files::{
    acts::{Gate, Hitch, Id},
    git::{Answer, Ask, Change, CloneAs, Cloned, Committed, Did, End, Found, Git, GitError, Head, Kind, Look, Repository, Unsure},
    system,
};
use std::{
    cell::Cell,
    collections::BTreeMap,
    fs,
    os::unix::fs::{MetadataExt, PermissionsExt, symlink},
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

/// Longer than anything here takes.
const LONG: Duration = Duration::from_secs(60);
const MOST: usize = 1 << 20;

/// Nobody stops it.
#[derive(Clone, Copy)]
struct Go;
impl Gate for Go {
    fn through(&self, act: &mut dyn FnMut()) -> bool {
        act();
        true
    }
    fn goes_on(&self) -> bool {
        true
    }
    fn is_stopped(&self) -> bool {
        false
    }
}
/// It is stopped once this is there, which the program itself makes: so nobody has to be fast. And whether the act was closed when
/// something was asked.
struct Until<'a>(&'a Path, Cell<bool>);
impl<'a> Until<'a> {
    fn new(file: &'a Path) -> Self {
        Self(file, Cell::new(false))
    }
}
impl Gate for &Until<'_> {
    fn through(&self, act: &mut dyn FnMut()) -> bool {
        self.1.set(true);
        act();
        self.1.set(false);
        true
    }
    fn goes_on(&self) -> bool {
        !self.is_stopped()
    }
    fn is_stopped(&self) -> bool {
        assert!(self.1.get(), "something runs outside of the gate");
        self.0.exists()
    }
}
/// It is over: nothing may begin.
#[derive(Clone)]
struct Shut;
impl Gate for Shut {
    fn through(&self, _: &mut dyn FnMut()) -> bool {
        false
    }
    fn goes_on(&self) -> bool {
        false
    }
    fn is_stopped(&self) -> bool {
        true
    }
}

struct Place {
    _folder: tempfile::TempDir,
    root: PathBuf,
    env: Arc<BTreeMap<String, String>>,
}

impl Place {
    fn new() -> Self {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path().canonicalize().unwrap();
        fs::create_dir(root.join("home")).unwrap();
        // the real git, with none of this machine's settings
        let (path, home) = (std::env::var("PATH").unwrap(), root.join("home").display().to_string());
        let env = [("PATH", &*path), ("HOME", &home), ("GIT_CONFIG_NOSYSTEM", "1"), ("GIT_CONFIG_GLOBAL", &format!("{home}/settings"))].map(|(name, is)| (name.into(), is.into()));
        let place = Self { _folder: folder, root, env: Arc::new(env.into()) };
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
        std::process::Command::new("git").env_clear().envs(&*self.env).current_dir(self.at(within)).args(args).output().unwrap().status.success()
    }

    /// A repository with one commit of the file `a`.
    fn repository(&self, name: &str) {
        assert!(self.plain("", &["init", "-q", name]));
        self.write(&format!("{name}/a"), name);
        assert!(self.plain(name, &["add", "."]) && self.plain(name, &["commit", "-qm", name]));
    }

    /// What the user has more in their environment.
    fn with(&self, more: &[(&str, &str)]) -> Arc<BTreeMap<String, String>> {
        let mut env = (*self.env).clone();
        env.extend(more.iter().map(|(name, is)| (name.to_string(), is.to_string())));
        Arc::new(env)
    }

    fn git(&self, guests: &[PathBuf]) -> Git<Go> {
        system::git(self.env.clone(), guests.into(), LONG, Go)
    }

    fn look(&self, path: &str) -> Result<Option<Found>, GitError> {
        self.git(&[]).find(&self.at(path))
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

    fn run_with<C: Asked>(&self, guests: &[PathBuf], repository: &Repository, what: C, args: &[&str], input: &str) -> Result<(i32, Vec<u8>, String), GitError> {
        what.asks(&self.git(guests), repository, &Ask::new(what, args).reads(input))
    }

    fn run<C: Asked>(&self, repository: &Repository, what: C, args: &[&str], input: &str) -> String {
        let (code, said, errors) = self.run_with(&[], repository, what, args, input).unwrap();
        let said = String::from_utf8(said).unwrap();
        assert_eq!((code, errors.as_str()), (0, ""), "{what:?} {args:?}: {said}");
        said
    }
}

/// Both kinds of a question, for what holds for each: its code, what it said, and what was wrong.
trait Asked: Kind {
    fn asks(self, git: &Git<Go>, repository: &Repository, ask: &Ask<Self>) -> Result<(i32, Vec<u8>, String), GitError>;
}
impl Asked for Look {
    fn asks(self, git: &Git<Go>, repository: &Repository, ask: &Ask<Self>) -> Result<(i32, Vec<u8>, String), GitError> {
        let Answer { code, out, errors } = git.ask(repository, ask, MOST)?;
        Ok((code.expect("all of it"), out, errors))
    }
}
impl Asked for Change {
    fn asks(self, git: &Git<Go>, repository: &Repository, ask: &Ask<Self>) -> Result<(i32, Vec<u8>, String), GitError> {
        let Did { ran, left } = git.change(repository, ask)?;
        let End::Code(code) = ran.end else { panic!("{ran:?}") };
        assert_eq!((left, ran.cut), (None, false));
        Ok((code, ran.said, String::new()))
    }
}

const STATUS: &[&str] = &["--porcelain=v1", "-z", "--untracked-files=all"];

/// Every question, at least once, as the Changes view and the worktrees use them.
fn run_all(place: &Place, repository: &Repository) {
    let look = |what: Look, args: &[&str], input: &str| place.run(repository, what, args, input);
    let change = |what: Change, args: &[&str], input: &str| place.run(repository, what, args, input);
    let file = repository.work_tree().join("a");
    fs::write(&file, "changed\n").unwrap();
    assert!(look(Look::Status, STATUS, "").contains(" M a\0"));
    let patch = look(Look::Diff, &["--no-color", "-M", "--", "a"], "");
    assert!(patch.contains("+changed"));
    assert!(look(Look::Diff, &["--numstat", "-z", "HEAD"], "").contains("\ta\0"));
    change(Change::Apply, &["--cached", "--whitespace=nowarn"], &patch);
    change(Change::Apply, &["--cached", "-R"], &patch);
    fs::write(repository.work_tree().join("new"), "new").unwrap();
    change(Change::UpdateIndex, &["--add", "--remove", "-z", "--stdin"], "a\0new\0");
    let staged = look(Look::Status, STATUS, "");
    assert!(staged.contains("M  a\0") && staged.contains("A  new\0"), "{staged}");
    change(Change::Rm, &["--cached", "-q", "--", "new"], "");
    fs::remove_file(repository.work_tree().join("new")).unwrap();
    change(Change::Apply, &["--cached", "-R"], &patch);
    fs::remove_file(&file).unwrap();
    change(Change::CheckoutIndex, &["-u", "--", "a"], "");
    assert_ne!(fs::read_to_string(&file).unwrap(), "changed\n");
    change(Change::Branch, &["one"], "");
    change(Change::Branch, &["-d", "--", "one"], "");
    assert_eq!(look(Look::SymbolicRef, &["--short", "HEAD"], ""), "main\n");
    assert_eq!(look(Look::CatFile, &["blob", "HEAD:a"], ""), fs::read_to_string(&file).unwrap());
    let tree = place.at("tree").display().to_string();
    change(Change::WorktreeAdd, &["-q", &tree], "");
    assert!(look(Look::Worktrees, &["--porcelain", "-z"], "").contains(&tree));
    let has_submodule = repository.work_tree().join(".gitmodules").exists();
    if has_submodule {
        change(Change::WorktreeRemove, &["--force", "--force", &tree], "");
    } else {
        change(Change::WorktreeRemove, &[&tree], "");
    }
    change(Change::WorktreePrune, &[], "");
    change(Change::Branch, &["-D", "--", "tree"], "");
    let head = look(Look::RevParse, &["HEAD"], "");
    assert_eq!(look(Look::MergeBase, &["HEAD", "main"], ""), head);
    assert!(look(Look::RevList, &["HEAD"], "").contains(head.trim()));
    assert!(look(Look::ForEachRef, &["refs/heads"], "").contains(head.trim()) && look(Look::ShowRef, &["--verify", "refs/heads/main"], "").contains(head.trim()));
    assert!(look(Look::LsFiles, &["-z", "--cached", "--others", "--exclude-standard"], "").contains("a\0"));
    assert_eq!(place.run_with(&[], repository, Look::CheckIgnore, &["--stdin", "-z"], "a\0").unwrap().0, 1);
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
    assert_eq!(place.run(&worktree.repository, Look::Status, STATUS, ""), " M a\0");
    assert_eq!(place.run(&found.repository, Look::Status, STATUS, ""), "");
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
    let status = |repository| place.run_with(&[], repository, Look::Status, STATUS, "");
    let head = place.run(&main, Look::RevParse, &["HEAD"], "");

    // the settings can't name another checkout
    assert!(place.plain("r", &["config", "core.worktree", &place.at("other").display().to_string()]));
    assert_eq!(place.run(&main, Look::RevParse, &["--show-toplevel"], "").trim(), place.at("r").display().to_string());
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
    assert_eq!(place.run(&worktree, Look::RevParse, &["HEAD"], ""), head);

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

/// What can't be looked at isn't gone, and isn't another one either.
#[test]
fn a_repository_without_access_is_not_a_missing_one() {
    let place = Place::new();
    for name in ["r", "inner"] {
        place.repository(name);
    }
    assert!(place.plain("r", &["submodule", "add", "-q", "../inner", "sub"]));
    fs::create_dir(place.at("r/in")).unwrap();
    assert!(place.plain("r/in", &["init", "-q", "."]));
    let of = place.find("r").repository;
    let no_access = |why: Option<GitError>, what: &str| {
        let is_so = matches!(&why, Some(GitError::NotMade(_, Hitch::NoAccess))) || matches!(&why, Some(GitError::Io(why)) if why.kind() == std::io::ErrorKind::PermissionDenied);
        assert!(is_so, "{what}: {why:?}");
    };
    let locked = |path: &str, does: &dyn Fn()| {
        let mode = |mode| fs::set_permissions(place.at(path), fs::Permissions::from_mode(mode)).unwrap();
        mode(0);
        does();
        mode(0o755);
    };
    // a repository in another one: that isn't the one above it
    locked("r/in/.git", &|| no_access(place.look("r/in").err(), "its git folder"));
    locked("r/in", &|| no_access(place.look("r/in").err(), "its folder"));
    locked("r/.git", &|| no_access(place.run_with(&[], &of, Look::Status, STATUS, "").err(), "one that is known"));
    locked("r", &|| no_access(place.run_with(&[], &of, Look::Status, STATUS, "").err(), "and its folder"));
    locked("r/sub", &|| no_access(place.git(&[]).submodules(&of).err(), "a submodule"));
    fs::create_dir(place.at("to")).unwrap();
    locked("to", &|| no_access(place.git(&[]).clone_to(&of, &place.at("to/c"), &CloneAs::default()).err(), "where a clone is to go"));
    // what became of something, after git has taken the access away
    let (lock, folder) = (place.at("r/.git/index.lock"), place.at("to"));
    let locks = |of: &str, act: &str| stand_in(&place, &format!("case \" $* \" in *' {act} '*) echo > '{}'; chmod 0 '{of}'; exit 1;; esac", lock.display()));
    let did = system::git(locks(of.git_dir().to_str().unwrap(), "branch"), vec![], LONG, Go).change(&of, &Ask::new(Change::Branch, ["b"])).unwrap();
    assert_eq!(did.left, Some(lock.clone()));
    fs::set_permissions(of.git_dir(), fs::Permissions::from_mode(0o755)).unwrap();
    let cloned = system::git(locks(folder.to_str().unwrap(), "clone"), vec![], LONG, Go).clone_to(&of, &place.at("to/c"), &CloneAs::default()).unwrap();
    fs::set_permissions(&folder, fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(cloned.is, Some(Id::from(&fs::symlink_metadata(place.at("to/c")).unwrap())));
}

#[test]
fn a_repository_that_a_guest_can_write_to_is_refused() {
    let place = Place::new();
    place.repository("r");
    assert!(place.plain("r", &["worktree", "add", "-q", "../w"]));
    let (main, worktree) = (place.find("r").repository, place.find("w").repository);
    symlink(place.at("r"), place.at("alias")).unwrap();
    let status = |guest: &str, repository| place.run_with(&[place.at("home"), place.at(guest)], repository, Look::Status, STATUS, "");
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
    place.run(&repository, Look::Diff, &[], "");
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
    let patch = place.run(&repository, Look::Diff, &[], "");
    place.write("r/a", "two\n");
    assert!(place.plain("r", &["add", "a"]) && !place.was_caught());
    // without the list these run it
    assert!(place.plain("r", &["status", "-v"]) && place.was_caught());

    let refused = |what: &dyn Fn() -> Result<(), GitError>, named: String| {
        assert!(matches!(what(), Err(GitError::NotAllowed(_))), "{named}");
        assert!(!place.was_caught(), "{named}");
    };
    let looks: &[(Look, &[&str])] = &[
        (Look::Status, &["-v"]),
        (Look::Status, &["-vv"]),
        (Look::Status, &["--porcelain=v1", "--verb"]),
        (Look::Diff, &["--ext-diff"]),
        (Look::Diff, &["--textconv", "HEAD"]),
        (Look::Diff, &["--output=../written"]),
        (Look::Diff, &["HEAD", "--ext-diff"]),
        (Look::CatFile, &["--textconv", "HEAD:a"]),
        (Look::CatFile, &["--filters", "HEAD:a"]),
        (Look::ForEachRef, &["--format=%(signature)"]),
        (Look::ForEachRef, &["--format=%(refname) %(*signature:grade)"]),
        (Look::RevList, &["--count", "-D"]),
        (Look::LsFiles, &["-"]),
        // it only looks, and this would change something
        (Look::SymbolicRef, &["HEAD", "refs/heads/other"]),
        (Look::SymbolicRef, &["-d", "HEAD"]),
        (Look::Status, &["a\0b"]),
    ];
    for (what, args) in looks {
        refused(&|| place.run_with(&[], &repository, *what, args, "").map(drop), format!("{what:?} {args:?}"));
    }
    let changes: &[(Change, &[&str])] = &[
        (Change::Apply, &["-3"]),
        (Change::Apply, &["--cached", "--3way"]),
        (Change::Branch, &["--edit-description"]),
        (Change::CheckoutIndex, &["-u", "--force", "--", "a"]),
        (Change::CheckoutIndex, &["-f", "--", "a"]),
        (Change::CheckoutIndex, &["--all"]),
        (Change::CheckoutIndex, &["--prefix=/tmp/", "--", "a"]),
        // a branch by the name of an option
        (Change::Branch, &["-D", "main"]),
        (Change::Branch, &["--force", "main"]),
        (Change::WorktreeAdd, &["tree", "-f"]),
        (Change::WorktreeRemove, &["tree", "-f"]),
    ];
    for (what, args) in changes {
        refused(&|| place.run_with(&[], &repository, *what, args, &patch).map(drop), format!("{what:?} {args:?}"));
    }
    let branches = || place.run(&repository, Look::ForEachRef, &["--format=%(refname:short)", "refs/heads"], "");
    assert_eq!(branches(), "main\n");
    assert!(!place.at("written").exists());
    // behind the two dashes it is only a name
    place.write("r/-v", "new");
    assert_eq!(place.run(&repository, Look::LsFiles, &["-z", "--others", "--", "-v"], ""), "-v\0");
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
    let status = |repository: &Repository| place.run(repository, Look::Status, STATUS, "");
    assert!(!status(&repository).contains("sub"), "what isn't committed in it isn't seen from here");
    // a commit that moved is, and needs nothing but its name
    let head = |within: &str| fs::read_to_string(place.at(within)).unwrap();
    let before = head("r/.git/modules/sub/refs/heads/main");
    assert!(place.plain("r/sub", &["commit", "-qam", "more"]) && place.was_caught());
    let after = head("r/.git/modules/sub/refs/heads/main");
    place.write("r/sub/a", "and changed again");
    assert!(status(&repository).contains(" M sub\0"));
    for args in [&[][..], &["HEAD"], &["-M", "--no-color", "HEAD", "--", "sub"]] {
        let patch = place.run(&repository, Look::Diff, args, "");
        assert!(patch.contains(&format!("-Subproject commit {before}+Subproject commit {after}")), "{patch}");
    }
    run_all(&place, &repository);
    let long = place.run(&repository, Look::Status, &[], "");
    assert!(long.contains("modified:   sub") && !long.contains("* sub"), "{long}");
    place.run(&repository, Change::UpdateIndex, &["--add", "--remove", "-z", "--stdin"], "sub\0");
    place.run(&repository, Change::UpdateIndex, &["--cacheinfo", &format!("160000,{},sub", before.trim())], "");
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
    let submodules = |repository: &Repository| place.git(&[]).submodules(repository).unwrap();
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
    assert_eq!(place.run(&found[0].repository, Look::Status, STATUS, ""), " M a\0");
    let guests = [place.at("r/two"), place.at("r/lib")];
    assert!(place.run_with(&guests, &found[0].repository, Look::Status, STATUS, "").is_ok());
    assert!(matches!(place.run_with(&guests, &found[1].repository, Look::Status, STATUS, ""), Err(GitError::Guest(_))));
    // where its own file points to doesn't matter
    place.write("r/lib/one/.git", &format!("gitdir: {}\n", place.at("other/.git").display()));
    assert_eq!(submodules(&main), found);
    // and a folder that is a link isn't one
    fs::rename(place.at("r/lib/one"), place.at("one")).unwrap();
    symlink(place.at("one"), place.at("r/lib/one")).unwrap();
    assert!(submodules(&main).iter().all(|sub| place.run_with(&[], &sub.repository, Look::Status, STATUS, "").is_err() == (sub.path == *"lib/one")));

    // the checkout is looked at before anything in it is, such as settings that are no use
    let settings = fs::read_to_string(place.at("r/.gitmodules")).unwrap();
    place.write("r/.gitmodules", "[submodule");
    fs::rename(place.at("r"), place.at("moved")).unwrap();
    symlink(place.at("moved"), place.at("r")).unwrap();
    assert!(matches!(place.git(&[]).submodules(&main), Err(GitError::Missing(_))));
    fs::remove_file(place.at("r")).unwrap();
    fs::rename(place.at("moved"), place.at("r")).unwrap();
    place.write("r/.gitmodules", &settings);
    assert_eq!(submodules(&main).len(), 2);

    for text in ["[submodule \"x\"\n", "[submodule \"x\"]\npath\n"] {
        place.write("r/.gitmodules", text);
        assert!(matches!(place.git(&[]).submodules(&main), Err(GitError::Malformed(_))), "{text}");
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
    assert_eq!(place.run(&repository, Look::Status, STATUS, ""), "");
    assert!(index() == before);
    for args in [&[][..], &["--numstat", "-z", "-M", "HEAD"], &["--name-status", "-z", "-M", "HEAD"]] {
        place.touch("r/a");
        assert_eq!(place.run(&repository, Look::Diff, args, ""), "", "{args:?}");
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
    assert_eq!(place.run(&repository, Look::LsFiles, &["-z", "--others", "--", "*"], ""), "*\0");
    assert_eq!(place.run(&repository, Look::LsFiles, &["-z", "--others", "--", ":(top)x"], ""), ":(top)x\0");
}

/// A `git` that comes first on the `PATH`, and is the real one but for what `script` does with it.
fn stand_in(place: &Place, script: &str) -> Arc<BTreeMap<String, String>> {
    fs::create_dir_all(place.at("bin")).unwrap();
    place.script("bin/git", &format!("{script}\nPATH=\"${{PATH#*:}}\"; exec git \"$@\""));
    place.with(&[("PATH", &format!("{}:{}", place.at("bin").display(), place.env["PATH"]))])
}
/// It ends by itself, too: nobody else ends it if the test's own program is killed.
const FOR_A_WHILE: &str = "i=0; while [ $i -lt 3000 ]; do i=$((i+1)); sleep 0.01; done";

#[test]
fn a_git_in_the_checkout_is_never_run() {
    let place = Place::new();
    place.repository("r");
    let repository = place.find("r").repository;
    let trap = place.trap();
    fs::create_dir(place.at("r/bin")).unwrap();
    for name in ["r/git", "r/bin/git", "r/filter", "r/bin/filter"] {
        place.script(name, &format!("exec '{trap}'"));
    }
    place.write("r/.git/info/attributes", "a filter=theirs\n");
    assert!(place.plain("r", &["config", "filter.theirs.clean", "filter"]));
    place.touch("r/a");
    let path = &place.env["PATH"];
    for path in [format!(".:{path}"), format!(":{path}"), format!("bin:./bin:{path}"), format!("{path}:.:bin")] {
        let git = system::git(place.with(&[("PATH", &path)]), vec![], LONG, Go);
        assert_eq!(git.ask(&repository, &Ask::new(Look::RevParse, ["--verify", "HEAD"]), MOST).unwrap().code, Some(0));
        git.ask(&repository, &Ask::new(Look::Status, STATUS), MOST).unwrap();
        assert!(!place.was_caught(), "{path}");
    }
    let none = system::git(place.with(&[("PATH", ".:bin:relative")]), vec![], LONG, Go);
    assert!(matches!(none.ask(&repository, &Ask::new(Look::Status, STATUS), MOST), Err(GitError::NotInstalled)));
}

#[test]
fn an_answer_that_is_cut_says_so() {
    let place = Place::new();
    place.repository("r");
    place.write("r/new", "new");
    let repository = place.find("r").repository;
    let ask = |most| place.git(&[]).ask(&repository, &Ask::new(Look::LsFiles, ["-z", "--cached", "--others"]), most).unwrap();
    let all = ask(MOST).out;
    assert_eq!(all.len(), "a\0new\0".len());
    for (most, code) in [(0, None), (5, None), (6, Some(0)), (7, Some(0))] {
        let answer = ask(most);
        assert_eq!((answer.code, answer.out.as_slice()), (code, &all[..most.min(6)]), "{most}");
    }
}

#[test]
fn a_clone_is_a_repository_of_its_own() {
    let place = Place::new();
    place.repository("r");
    assert!(place.plain("r", &["branch", "other"]) && place.plain("r", &["worktree", "add", "-q", "-b", "third", "../w"]));
    place.write("w/a", "third");
    assert!(place.plain("w", &["commit", "-qam", "third"]));
    // what the repository and its user's template would have it run
    let trap = place.trap();
    fs::create_dir_all(place.at("template/hooks")).unwrap();
    for event in ["post-checkout", "reference-transaction"] {
        place.script(&format!("template/hooks/{event}"), &format!("exec '{trap}' < /dev/null"));
        assert!(place.plain("r", &["config", "--global", "--add", "hook.trap.event", event]));
    }
    for (key, value) in [("init.templateDir", &*place.at("template").display().to_string()), ("hook.trap.command", &trap)] {
        assert!(place.plain("r", &["config", "--global", key, value]));
    }
    assert!(place.plain("", &["clone", "-q", "r", "plain"]) && place.was_caught());
    let (main, worktree) = (place.find("r").repository, place.find("w").repository);
    let branch = |name: &str| CloneAs { branch: Some(name.into()), ..CloneAs::default() };
    let clones = [
        (&main, CloneAs::default(), "main", "r"),
        (&main, branch("third"), "third", "third"),
        (&worktree, CloneAs::default(), "third", "third"),
        (&worktree, CloneAs { borrows: true, ..branch("main") }, "main", "r"),
    ];
    for (n, (of, how, on, text)) in clones.into_iter().enumerate() {
        let name = format!("c{n}");
        let did = place.git(&[]).clone_to(of, &place.at(&name), &how).unwrap();
        assert!(did.is_done() && did.is == Some(Id::from(&fs::symlink_metadata(place.at(&name)).unwrap())) && !place.was_caught(), "{:?} {}", did, String::from_utf8_lossy(&did.ran.said));
        let found = place.find(&name);
        assert_eq!((found.is_redirected, found.repository.git_dir(), fs::read_to_string(place.at(&name).join("a")).unwrap()), (false, &*place.at(&name).join(".git"), text.into()));
        assert_eq!(place.run(&found.repository, Look::SymbolicRef, &["--short", "HEAD"], "").trim(), on);
        assert_eq!(place.at(&name).join(".git/objects/info/alternates").exists(), how.borrows);
    }

    // where something is, nothing changes
    place.write("file", "theirs");
    fs::create_dir(place.at("empty")).unwrap();
    symlink(place.at("nowhere"), place.at("dangling")).unwrap();
    symlink(place.at("home"), place.at("link")).unwrap();
    let not = |to: &str, how: &CloneAs| place.git(&[]).clone_to(&main, &place.at(to), how).unwrap_err();
    for taken in ["file", "empty", "dangling", "c0"] {
        assert!(matches!(not(taken, &CloneAs::default()), GitError::NotMade(path, Hitch::Taken) if path == place.at(taken)), "{taken}");
    }
    for missing in ["link/c", "none/c"] {
        assert!(matches!(not(missing, &CloneAs::default()), GitError::NotMade(_, Hitch::NoFolder | Hitch::Changed)), "{missing}");
    }
    assert!(!place.at("nowhere").exists() && fs::read_dir(place.at("empty")).unwrap().next().is_none());
    // git itself says no: a branch that isn't there, also by the name of an option
    for name in ["none", "--upload-pack=x"] {
        let did = place.git(&[]).clone_to(&main, &place.at("no"), &branch(name)).unwrap();
        assert!(matches!(did.ran.end, End::Code(128)) && did.is.is_none() && !place.at("no").exists(), "{did:?}");
        assert!(String::from_utf8_lossy(&did.ran.said).contains(name));
    }
}

fn commits(place: &Place, git: &Git<Go>, repository: &Repository, message: &str) -> (End, String, Head) {
    let Committed { did, head } = git.commit(repository, message).unwrap();
    assert_eq!(did.left, None);
    if let Head::New(new) = &head {
        assert_eq!(place.run(repository, Look::RevParse, &["HEAD"], "").trim(), new);
    }
    (did.ran.end, String::from_utf8(did.ran.said).unwrap(), head)
}

#[test]
fn a_commit_is_the_users_own() {
    let place = Place::new();
    place.repository("other");
    assert!(place.plain("", &["init", "-q", "r"]));
    let repository = place.find("r").repository;
    let (said, git) = (|| fs::read_to_string(place.at("said")).unwrap_or_default(), system::git(place.with(&[("MINE", "yes")]), vec![], LONG, Go));
    let stage = |text: &str| {
        place.write("r/a", text);
        place.run(&repository, Change::UpdateIndex, &["--add", "-z", "--stdin"], "a\0");
    };
    let message = || place.run(&repository, Look::ForEachRef, &["--format=%(contents)", "refs/heads"], "");
    // the first one, with a hook that sees the user's environment
    place.script("r/.git/hooks/pre-commit", &format!("echo \"$MINE\" > '{}'; echo from the hook", place.at("said").display()));
    stage("one");
    let (end, words, head) = commits(&place, &git, &repository, "# one\n\nwith \"more\"\n");
    assert!(end == End::Code(0) && matches!(head, Head::New(_)) && words.contains("from the hook"), "{end:?} {words}");
    assert_eq!((said(), message()), ("yes\n".into(), "# one\n\nwith \"more\"\n\n".into()));
    // nothing is staged
    let (end, words, head) = commits(&place, &git, &repository, "two");
    assert!(end == End::Code(1) && head == Head::AsBefore && words.contains("nothing to commit"), "{words}");
    // a hook says no
    stage("two");
    place.script("r/.git/hooks/pre-commit", "echo not like that >&2; exit 3");
    let (end, words, head) = commits(&place, &git, &repository, "two");
    assert_eq!((end, &*words, head), (End::Code(1), "not like that\n", Head::AsBefore));
    fs::remove_file(place.at("r/.git/hooks/pre-commit")).unwrap();
    // it is signed, by the program that the user's settings name
    let gpg = place.script("gpg", &format!("echo signs > '{}'; cat > /dev/null; echo '[GNUPG:] SIG_CREATED ' >&2; echo '-----BEGIN PGP SIGNATURE-----'", place.at("said").display()));
    for (key, value) in [("commit.gpgsign", "true"), ("gpg.program", gpg.to_str().unwrap())] {
        assert!(place.plain("r", &["config", "--global", key, value]));
    }
    let (end, words, head) = commits(&place, &git, &repository, "two");
    assert!(end == End::Code(0) && matches!(head, Head::New(_)) && said() == "signs\n", "{words}");
    // without one there is none
    place.script("gpg", "exit 1");
    stage("three");
    assert!(matches!(commits(&place, &git, &repository, "three"), (End::Code(128), _, Head::AsBefore)));

    // in the checkout that was meant, and no other
    fs::rename(place.at("r/.git"), place.at("kept")).unwrap();
    symlink(place.at("other/.git"), place.at("r/.git")).unwrap();
    assert!(matches!(git.commit(&repository, "three"), Err(GitError::Missing(_))));
    fs::remove_file(place.at("r/.git")).unwrap();
    fs::rename(place.at("kept"), place.at("r/.git")).unwrap();
    assert!(place.plain("r", &["worktree", "add", "-q", "../w"]));
    let worktree = place.find("w").repository;
    place.write("w/.git", "gitdir: ../other/.git\n");
    assert!(matches!(git.commit(&worktree, "three"), Err(GitError::Redirected(_))));
}

/// What a hook is told, what it finds when it asks git, and what becomes of what it does: here, in a folder of the checkout, in another
/// repository, and in a clone that it makes.
const HOOK: &str = r#"
says() { echo "$1: $(shift; "$@" 2>&1 | sed "s|$TOP|~|g" | tr '\n' ' ')"; }
{ says told sh -c 'env | grep ^GIT_ | grep -v "^GIT_\(CONFIG\|TERMINAL_PROMPT\|AUTHOR_DATE\)" | sort'
  says here git rev-parse --show-toplevel --absolute-git-dir
  says 'in a folder' sh -c 'cd in && git rev-parse --show-toplevel --show-prefix && git ls-files'
  says elsewhere git -C "$TOP/other" rev-parse --show-toplevel
  says 'its commit' git -C "$TOP/other" log --format=%s -1
  says 'a clone' sh -c 'git clone -q "$TOP/other" "$TOP/c"; git -C "$TOP/c" log --format=%s -1'
  echo more >> in/b; says staged sh -c 'git add in/b; git diff --cached --name-only'
} > "$TOP/said"
"#;
/// In each kind of checkout, as when the user commits there in their terminal.
#[test]
fn a_hook_sees_what_it_sees_in_a_terminal() {
    let said = |here: &str, commits: &dyn Fn(&Place)| {
        let place = Place::new();
        for name in ["other", "inner", "r"] {
            place.repository(name);
            fs::create_dir(place.at(name).join("in")).unwrap();
            // (the same files in each: a clone made by a hook leaves its own index in a checkout that isn't the main one, also in a terminal)
            place.write(&format!("{name}/a"), "a");
            place.write(&format!("{name}/in/b"), "b");
            assert!(place.plain(name, &["add", "."]) && place.plain(name, &["commit", "-qm", name]));
        }
        assert!(place.plain("r", &["worktree", "add", "-q", "../w"]) && place.plain("r", &["submodule", "add", "-q", "../inner", "sub"]) && place.plain("r", &["commit", "-qm", "sub"]));
        fs::create_dir(place.at("hooks")).unwrap();
        place.script("hooks/pre-commit", &format!("TOP='{}'; export TOP\n{HOOK}", place.root.display()));
        assert!(place.plain("r", &["config", "--global", "core.hooksPath", place.at("hooks").to_str().unwrap()]));
        place.write(&format!("{here}/a"), "changed");
        assert!(place.plain(here, &["add", "a"]));
        commits(&place);
        let commit = std::process::Command::new("git").env_clear().envs(&*place.env).current_dir(place.at(here)).args(["show", "--format=%s", "--name-only"]).output().unwrap();
        fs::read_to_string(place.at("said")).unwrap() + &String::from_utf8(commit.stdout).unwrap()
    };
    for here in ["r", "w", "r/sub"] {
        let theirs = said(here, &|place| assert!(place.plain(here, &["commit", "-qm", "mine"])));
        let ours = said(here, &|place| {
            let found = place.find(here).repository;
            let Committed { did, head } = place.git(&[]).commit(&found, "mine").unwrap();
            assert!(did.is_done() && matches!(head, Head::New(_)), "{did:?}");
        });
        assert_eq!(ours, theirs, "{here}");
        // (this is why it is told in one of them, and not in the other)
        assert_eq!(ours.contains("GIT_DIR="), here != "r", "{ours}");
    }
}

/// Then a commit can be in the other one, or in the one that was there, so nobody says that there is none.
#[test]
fn a_git_folder_that_is_exchanged_in_the_middle_of_a_commit_is_said_to_be() {
    let real = "PATH=\"${PATH#*:}\"; git \"$@\"";
    // whether git still commits, or nothing comes of it
    for (then, is_there) in [(real, true), ("exit 1", false)] {
        for here in ["r", "w"] {
            let place = Place::new();
            place.repository("r");
            place.repository("other");
            assert!(place.plain("r", &["worktree", "add", "-q", "../w"]));
            for name in [here, "other"] {
                place.write(&format!("{name}/a"), "staged");
                assert!(place.plain(name, &["add", "a"]));
            }
            let repository = place.find(here).repository;
            let (folder, kept, other) = (repository.git_dir().display(), place.at("kept"), place.at("other/.git"));
            let exchanges = stand_in(&place, &format!("case \" $* \" in ' commit '*) mv '{folder}' '{}'; [ {here} = w ] || mv '{}' '{folder}'; {then}; exit;; esac", kept.display(), other.display()));
            let Committed { did, head } = system::git(exchanges, vec![], LONG, Go).commit(&repository, "mine").unwrap();
            assert_eq!(head, Head::Unknown(Unsure::Exchanged), "{here} {did:?}");
            // (that is what the user is told of: a commit in the folder that came there)
            assert_eq!(did.is_done(), is_there && here == "r");
        }
    }
}

/// What comes after the commit can fail or take too long, and the commit is there all the same.
#[test]
fn a_commit_that_is_there_is_said_to_be() {
    let place = Place::new();
    place.repository("r");
    let repository = place.find("r").repository;
    let begun = place.at("begun");
    place.script("r/.git/hooks/post-commit", &format!("echo > '{}'; {FOR_A_WHILE}", begun.display()));
    place.write("r/a", "two");
    assert!(place.plain("r", &["add", "a"]));
    let until = Until::new(&begun);
    let Committed { did, head } = system::git(place.env.clone(), vec![], LONG, &until).commit(&repository, "two").unwrap();
    assert_eq!((did.ran.end, did.left), (End::Stopped, None));
    assert!(matches!(head, Head::New(new) if new == place.run(&repository, Look::RevParse, &["HEAD"], "").trim()));
    // and one that wasn't yet isn't
    place.script("r/.git/hooks/pre-commit", &format!("echo > '{}'; {FOR_A_WHILE}", begun.display()));
    fs::remove_file(&begun).unwrap();
    place.write("r/a", "three");
    assert!(place.plain("r", &["add", "a"]));
    let Committed { did, head } = system::git(place.env.clone(), vec![], LONG, &until).commit(&repository, "three").unwrap();
    assert_eq!((did.ran.end, head), (End::Stopped, Head::AsBefore));
}

/// Ended in the middle: the answer says what is left.
#[test]
fn what_an_ended_git_leaves_is_said() {
    // (at once, since each that doesn't end when it is asked to is waited for)
    std::thread::scope(|all| {
        all.spawn(an_ended_checkout);
        for is_ours in [true, false] {
            all.spawn(move || an_ended_clone(is_ours));
        }
        all.spawn(a_clone_that_isnt_there);
    });
}
fn an_ended_checkout() {
    let place = Place::new();
    place.repository("r");
    let repository = place.find("r").repository;
    let (begun, lock) = (place.at("begun"), place.at("r/.git/index.lock"));
    let restore = Ask::new(Change::CheckoutIndex, ["-u", "--", "a"]);
    let ends = |env: &Arc<BTreeMap<String, String>>| {
        let _ = (fs::remove_file(&begun), fs::remove_file(place.at("r/a")));
        let until = Until::new(&begun);
        let did = system::git(env.clone(), vec![], LONG, &until).change(&repository, &restore).unwrap();
        assert_eq!(did.ran.end, End::Stopped);
        did
    };
    // the real one tidies up when it is asked to end
    let begins = format!("echo > '{}'", begun.display());
    let filter = place.script("filter", &format!("{begins}; {FOR_A_WHILE}"));
    place.write("r/.git/info/attributes", "a filter=slow\n");
    assert!(place.plain("r", &["config", "filter.slow.smudge", filter.to_str().unwrap()]));
    assert_eq!((ends(&place.env).left, lock.exists()), (None, false));
    // one that doesn't is killed
    let stays = stand_in(&place, &format!("case \" $* \" in *' checkout-index '*) trap '' TERM; echo > '{}'; {begins}; {FOR_A_WHILE};; esac", lock.display()));
    assert_eq!(ends(&stays).left, Some(lock.clone()));
    // the lock of another one: git says no, and it is said to be there
    let did = place.git(&[]).change(&repository, &restore).unwrap();
    assert_eq!((did.ran.end, did.is_done(), did.left), (End::Code(128), false, Some(lock.clone())));
    fs::remove_file(&lock).unwrap();
}
/// Half a clone, in the folder that was made for it, or in another one that somebody put there.
fn an_ended_clone(is_ours: bool) {
    let place = Place::new();
    place.repository("r");
    let repository = place.find("r").repository;
    let (begun, to) = (place.at("begun"), place.at("c"));
    let begins = format!("echo > '{}'", begun.display());
    let does = if is_ours { "true".into() } else { format!("mv '{0}' '{0}.moved'; mkdir '{0}'", to.display()) };
    let stays = stand_in(&place, &format!("case \" $* \" in *' clone '*) trap '' TERM; {does}; echo > '{}/half'; {begins}; {FOR_A_WHILE};; esac", to.display()));
    let until = Until::new(&begun);
    let Cloned { ran, is, .. } = system::git(stays, vec![], LONG, &until).clone_to(&repository, &to, &CloneAs::default()).unwrap();
    assert_eq!((ran.end, is.is_some()), (End::Stopped, is_ours));
    assert!(to.join("half").exists());
}
/// All of one, but not there.
fn a_clone_that_isnt_there() {
    let place = Place::new();
    place.repository("r");
    let repository = place.find("r").repository;
    let to = place.at("c");
    let moves = stand_in(&place, &format!("case \" $* \" in *' clone '*) mv '{0}' '{0}.away'; mkdir '{0}'; exit 0;; esac", to.display()));
    let cloned = system::git(moves, vec![], LONG, Go).clone_to(&repository, &to, &CloneAs { at: Some("1".repeat(40)), ..CloneAs::default() }).unwrap();
    assert_eq!((cloned.ran.end, cloned.is, cloned.is_done()), (End::Code(127), None, false));
}

/// All that it is asked shares its time, and once that is up, or its job is over, nothing begins.
#[test]
fn nothing_begins_once_it_is_over() {
    let place = Place::new();
    place.repository("r");
    let repository = place.find("r").repository;
    let (began, to) = (place.at("began"), place.at("c"));
    let counts = stand_in(&place, &format!("echo >> '{}'", began.display()));
    let nothing = |git: &dyn Fn() -> Vec<Option<GitError>>, is_so: &dyn Fn(&GitError) -> bool| {
        for (n, error) in git().into_iter().enumerate() {
            assert!(error.as_ref().is_some_and(is_so), "{n}: {error:?}");
        }
        assert!(!began.exists() && !to.exists());
    };
    fn all<G: Gate>(git: &Git<G>, repository: &Repository, to: &Path) -> Vec<Option<GitError>> {
        vec![
            git.ask(repository, &Ask::new(Look::Status, STATUS), MOST).err(),
            git.change(repository, &Ask::new(Change::Branch, ["one"])).err(),
            git.clone_to(repository, to, &CloneAs::default()).err(),
            git.commit(repository, "message").err(),
        ]
    }
    let shut = system::git(counts.clone(), vec![], LONG, Shut);
    nothing(&|| all(&shut, &repository, &to), &|error| matches!(error, GitError::Stopped));
    let late = system::git(counts.clone(), vec![], Duration::ZERO, Go);
    nothing(&|| all(&late, &repository, &to), &|error| matches!(error, GitError::TimedOut));

    // one takes all of it
    let slow = stand_in(&place, &format!("echo >> '{}'; {FOR_A_WHILE}", began.display()));
    let (git, begun) = (system::git(slow, vec![], Duration::from_millis(200), Go), Instant::now());
    assert!(matches!(git.ask(&repository, &Ask::new(Look::Status, STATUS), MOST), Err(GitError::TimedOut)));
    assert!(begun.elapsed() >= Duration::from_millis(200));
    let _ = fs::remove_file(&began); // (it may not even have come so far)
    nothing(&|| all(&git, &repository, &to), &|error| matches!(error, GitError::TimedOut));
    // whoever wants to undo something has a time of its own for that
    assert!(system::git(place.env.clone(), vec![], LONG, Go).change(&repository, &Ask::new(Change::Branch, ["one"])).unwrap().is_done());
}

#[test]
fn a_mistake_names_no_folder() {
    let place = Place::new();
    place.repository("r");
    let repository = place.find("r").repository;
    fs::rename(place.at("r/.git"), place.at("away")).unwrap();
    let why = place.run_with(&[], &repository, Look::Status, STATUS, "").unwrap_err();
    assert_eq!(why.to_string(), "r/.git isn't there any more");
    // nor does git, in the words that are passed on
    fs::rename(place.at("away"), place.at("r/.git")).unwrap();
    place.write("r/.git/config", "[hook");
    let why = place.run_with(&[], &repository, Change::Branch, &["one"], "").unwrap_err();
    assert!(matches!(&why, GitError::Broken(_, words) if words.contains("config")));
    assert_eq!(why.to_string(), "git can't work with r as it is, and says why if it is asked there");
    assert_eq!(format!("{repository:?}"), "Repository(…/r)");
}

/// What a skill's check runs in: the commit that was asked for, by itself.
#[test]
fn a_clone_at_a_commit_has_that_one_and_no_branch() {
    let place = Place::new();
    place.repository("r");
    let of = place.find("r").repository;
    let head = |of: &Repository| place.run(of, Look::RevParse, &["--verify", "HEAD"], "").trim().to_owned();
    let at = head(&of);
    place.write("r/a", "two");
    assert!(place.plain("r", &["commit", "-qam", "two"]));
    let trap = place.trap();
    for event in ["post-checkout", "reference-transaction"] {
        assert!(place.plain("r", &["config", "--global", "--add", "hook.trap.event", event]));
    }
    assert!(place.plain("r", &["config", "--global", "hook.trap.command", &trap]));
    for borrows in [true, false] {
        let to = place.at(&format!("copy{borrows}"));
        let did = place.git(&[]).clone_to(&of, &to, &CloneAs { at: Some(at.clone()), borrows, ..CloneAs::default() }).unwrap();
        assert!(did.is_done() && !place.was_caught(), "{did:?}");
        let copy = place.find(&format!("copy{borrows}")).repository;
        assert_eq!((head(&copy), fs::read_to_string(to.join("a")).unwrap()), (at.clone(), "r".into()));
        assert_eq!(place.run_with(&[], &copy, Look::SymbolicRef, &["-q", "HEAD"], "").unwrap().0, 1);
        assert_eq!(place.run(&copy, Look::Status, STATUS, ""), "");
        assert_eq!(to.join(".git/objects/info/alternates").is_file(), borrows);
    }
    assert_eq!(place.run(&of, Look::SymbolicRef, &["--short", "HEAD"], ""), "main\n");
    // only by its whole number, and not with a branch
    let to = place.at("none");
    let clone = |at: &str, branch: Option<&str>| place.git(&[]).clone_to(&of, &to, &CloneAs { at: Some(at.into()), branch: branch.map(Into::into), borrows: false });
    for (at, branch) in [("main", None), (&at[..12], None), ("--force", None), (&"g".repeat(40), None), (&at, Some("main"))] {
        assert!(matches!(clone(at, branch), Err(GitError::NotAllowed(_))) && !to.exists(), "{at}");
    }
    // one that isn't there: git says so, and what there is of the clone is known
    let did = clone(&"1".repeat(40), None).unwrap();
    assert!(did.ran.end == End::Code(128) && !did.is_done() && String::from_utf8_lossy(&did.ran.said).contains("1111"), "{did:?}");
    assert_eq!(did.is, Some(Id::from(&fs::symlink_metadata(&to).unwrap())));
}

#[test]
fn a_stopped_git_does_not_even_begin_its_preliminary_work() {
    let place = Place::new();
    place.repository("r");
    let of = place.find("r").repository;
    let folder = place.at("r");
    let until = Until::new(&folder);
    let stopped = system::git(place.with(&[("PATH", "")]), vec![], LONG, &until);
    let status = Ask::new(Look::Status, STATUS);
    let branch = Ask::new(Change::Branch, ["task"]);

    let answers = [
        stopped.find(&folder).err(),
        stopped.submodules(&of).err(),
        stopped.ask(&of, &status, MOST).err(),
        stopped.change(&of, &branch).err(),
        stopped.clone_to(&of, &place.at("copy"), &CloneAs::default()).err(),
        stopped.commit(&of, "not now").err(),
    ];
    assert!(answers.iter().all(|why| matches!(why, Some(GitError::Stopped))), "{answers:?}");

    let late = system::git(place.env.clone(), vec![], Duration::ZERO, Go);
    assert!(matches!(late.find(&folder), Err(GitError::TimedOut)));
    assert!(matches!(late.submodules(&of), Err(GitError::TimedOut)));
    assert!(!place.at("copy").exists());
}

#[test]
fn a_clone_whose_checkout_was_skipped_is_not_done() {
    let place = Place::new();
    place.repository("r");
    let of = place.find("r").repository;
    let at = place.run(&of, Look::RevParse, &["--verify", "HEAD"], "").trim().to_owned();
    let parent = place.at("box");
    fs::create_dir(&parent).unwrap();

    let env = stand_in(
        &place,
        &format!(
            r#"case " $* " in
            *' clone '*)
                PATH="${{PATH#*:}}"
                git "$@" || exit $?
                chmod 0 '{}'
                exit $?
                ;;
        esac"#,
            parent.display()
        ),
    );
    let result = system::git(env, vec![], LONG, Go).clone_to(&of, &place.at("box/copy"), &CloneAs { at: Some(at), borrows: true, ..CloneAs::default() });
    fs::set_permissions(&parent, fs::Permissions::from_mode(0o755)).unwrap();

    let made = result.unwrap();
    assert!(place.at("box/copy/.git").is_dir());
    assert!(!place.at("box/copy/a").exists());
    assert!(made.is.is_some());
    assert!(!made.is_done(), "{made:?}");
}

/// Git can say that a clone failed and leave a repository that looks whole.
#[test]
fn a_clone_that_failed_is_not_checked_out() {
    let place = Place::new();
    place.repository("r");
    let of = place.find("r").repository;
    let at = place.run(&of, Look::RevParse, &["--verify", "HEAD"], "").trim().to_owned();
    let env = stand_in(&place, r#"case " $* " in *' clone '*) PATH="${PATH#*:}"; git "$@"; exit 7;; esac"#);
    let made = system::git(env, vec![], LONG, Go).clone_to(&of, &place.at("copy"), &CloneAs { at: Some(at), ..CloneAs::default() }).unwrap();
    assert!(place.at("copy/.git").is_dir() && made.is.is_some());
    assert_eq!((made.ran.end, made.is_done(), place.at("copy/a").exists()), (End::Code(7), false, false));
}

#[test]
fn a_commit_preserves_the_spaces_in_a_gitdir_pointer() {
    let place = Place::new();
    for name in ["r", "other"] {
        place.repository(name);
        place.write(&format!("{name}/a"), &format!("staged for {name}"));
        assert!(place.plain(name, &["add", "a"]));
    }

    fs::rename(place.at("r/.git"), place.at("meta ")).unwrap();
    fs::rename(place.at("other/.git"), place.at("meta")).unwrap();
    place.write("r/.git", "gitdir: ../meta \n");
    place.write("other/.git", "gitdir: ../meta\n");

    let theirs = place.find("other").repository;
    let before = place.run(&theirs, Look::RevParse, &["HEAD"], "");
    let ours = place.find("r").repository;
    let result = place.git(&[]).commit(&ours, "for r").unwrap();

    assert!(result.did.is_done(), "{result:?}");
    assert_eq!(place.run(&theirs, Look::RevParse, &["HEAD"], ""), before);
    assert_eq!(ours.git_dir(), place.at("meta "));
    assert!(place.plain("r", &["diff", "--cached", "--quiet"]));
    assert!(!place.plain("other", &["diff", "--cached", "--quiet"]));
}

#[test]
fn a_linked_commit_is_bound_even_after_the_last_look() {
    let place = Place::new();
    place.repository("r");
    assert!(place.plain("r", &["worktree", "add", "-q", "../w"]));
    for name in ["r", "w"] {
        place.write(&format!("{name}/a"), &format!("for {name}"));
        assert!(place.plain(name, &["add", "a"]));
    }
    let main = place.find("r").repository;
    let linked = place.find("w").repository;
    let before = place.run(&main, Look::RevParse, &["HEAD"], "");
    let env = stand_in(
        &place,
        &format!(
            r#"case " $* " in
            ' commit '*) printf 'gitdir: %s\n' '{}' > '{}' ;;
        esac"#,
            main.git_dir().display(),
            place.at("w/.git").display()
        ),
    );

    let result = system::git(env, vec![], LONG, Go).commit(&linked, "for w").unwrap();

    assert_eq!(place.run(&main, Look::RevParse, &["HEAD"], ""), before);
    assert!(result.did.is_done(), "{result:?}");
    assert!(matches!(result.head, Head::New(_)));
}

#[test]
fn a_clone_asks_again_after_making_its_folder() {
    struct AfterFolder(PathBuf, Cell<bool>);
    impl Gate for &AfterFolder {
        fn through(&self, act: &mut dyn FnMut()) -> bool {
            act();
            true
        }
        fn goes_on(&self) -> bool {
            if self.0.exists() {
                self.1.set(true);
            }
            !self.1.get()
        }
        fn is_stopped(&self) -> bool {
            self.1.get()
        }
    }

    let place = Place::new();
    place.repository("r");
    let of = place.find("r").repository;
    let to = place.at("copy");
    let gate = AfterFolder(to.clone(), Cell::new(false));
    let mark = place.at("started");
    let env = stand_in(&place, &format!(r#"case " $* " in *' clone '*) touch '{}' ;; esac"#, mark.display()));

    let result = system::git(env, vec![], LONG, &gate).clone_to(&of, &to, &CloneAs::default());

    assert!(gate.1.get(), "no check between reservation and spawn");
    assert!(!mark.exists(), "{result:?}");
    assert!(!to.exists());
    assert!(matches!(result, Err(GitError::Stopped) | Ok(Cloned { ran: deckhand_files::git::Ran { end: End::Stopped, .. }, .. })));
}
