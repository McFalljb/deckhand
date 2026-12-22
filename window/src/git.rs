//! What the window asks of git itself, for this Mac's files: a file's text in HEAD and in the index, and
//! to stage one change of it. (The core lists the changes and stages files; the changes of a file that is
//! being edited are those of the text that is here.)
//!
//! Every call runs git and waits for it: never on the window's thread. As the core does
//! (`GIT_FLAGS`, src/core/changes_run.odin), without optional locks, the repository's hooks or its
//! file-system monitor, and never for longer than [`TIMEOUT`].

use std::ffi::OsStr;
use std::io::{Read, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

const TIMEOUT: Duration = Duration::from_secs(5);
/// More of a file than this is not compared.
const TEXT_MAX: usize = 16 << 20;

/// A file in HEAD.
#[derive(Clone, Debug, PartialEq)]
pub enum Head {
    /// Its text there. `from`: the name it has there, when it was renamed since.
    Text { text: String, from: Option<String> },
    /// HEAD does not have it: a new file, or nothing is committed yet.
    New,
    /// Why there is nothing to compare with.
    None(String),
}

impl Head {
    fn none(why: impl Into<String>) -> Self {
        Self::None(why.into())
    }
}

/// The file at `path` as HEAD of its checkout has it.
pub fn head(path: &Path) -> Head {
    // by its name first: nothing of such a file is read
    if secret(path) || path.canonicalize().is_ok_and(|real| secret(&real)) {
        return Head::none("This file may hold credentials: what is in it is not compared");
    }
    let Some((folder, name)) = place(path) else { return Head::none("The file's folder is gone") };
    let git = |args: &[&OsStr], cap| run(&folder, args, cap);
    let inside = git(&["rev-parse".as_ref(), "--show-toplevel".as_ref()], 1 << 16);
    match inside {
        Ok(_) => {}
        Err(Failed::Exit(why)) if why.contains("not a git repository") || why.contains("must be run in a work tree") => return Head::none("This file is not in a Git repository"),
        Err(why) => return Head::none(why.to_string()),
    }
    let blob = |at: &str| {
        let mut object = std::ffi::OsString::from(at);
        object.push(&name);
        git(&["cat-file".as_ref(), "blob".as_ref(), &object], TEXT_MAX)
    };
    let (bytes, from) = match blob("HEAD:./") {
        Ok(bytes) => (bytes, None),
        Err(Failed::Exit(_)) => match renamed_from(&folder, &name) {
            Some(old) => match git(&["cat-file".as_ref(), "blob".as_ref(), format!("HEAD:{old}").as_ref()], TEXT_MAX) {
                Ok(bytes) => (bytes, Some(old)),
                Err(why) => return Head::none(why.to_string()),
            },
            None => return Head::New,
        },
        Err(why) => return Head::none(why.to_string()),
    };
    if bytes.starts_with(b"version https://git-lfs.github.com/spec/") {
        return Head::none("Git LFS keeps this file: HEAD has only a pointer to it");
    }
    if let Some(filter) = filter(&folder, &name) {
        return Head::none(format!("The Git filter “{filter}” changes this file as it is committed: HEAD does not have its text"));
    }
    match String::from_utf8(bytes) {
        Ok(text) if !text.contains('\0') => Head::Text { text, from },
        _ => Head::none("HEAD has a binary file here: there are no lines to compare"),
    }
}

/// The text of the file at `path` in the index. None: it has none there, or the file is in a conflict.
pub fn index(path: &Path) -> Option<String> {
    let (folder, name) = place(path)?;
    let mut object = std::ffi::OsString::from(":./");
    object.push(name);
    text(run(&folder, &["cat-file".as_ref(), "blob".as_ref(), &object], TEXT_MAX).ok()?)
}

/// Where git keeps the HEAD and the index of the checkout the file at `path` is in.
pub fn dir(path: &Path) -> Option<PathBuf> {
    let said = text(run(&place(path)?.0, &["rev-parse".as_ref(), "--absolute-git-dir".as_ref()], 1 << 16).ok()?)?;
    PathBuf::from(said.trim_end_matches('\n')).canonicalize().ok()
}

/// Whether a change of the file `at`, in one of those folders, may be one of HEAD's or the index's.
pub fn moves_head(dir: &Path, at: &Path) -> bool {
    let Ok(inside) = at.strip_prefix(dir) else { return false };
    let name = inside.to_string_lossy();
    // ("": the watch says that it starts, or that it lost count)
    matches!(&*name, "" | "HEAD" | "index" | "packed-refs") || name.starts_with("refs/heads")
}

/// Makes `now` the file's text in the index, if it is `was` there still.
pub fn set_index(path: &Path, was: &str, now: &str) -> Result<(), String> {
    let (folder, name) = place(path).ok_or("The file's folder is gone")?;
    let entries = run(&folder, &["ls-files".as_ref(), "-s".as_ref(), "-z".as_ref(), "--full-name".as_ref(), "--".as_ref(), &name], 1 << 16).map_err(|why| why.to_string())?;
    let entries = text(entries).ok_or("Git cannot be told this file's name")?;
    // <mode> <object> <stage>\t<path from the top>\0, one for each side of a conflict
    let Some((entry, file)) = entries.strip_suffix('\0').filter(|all| !all.contains('\0')).and_then(|one| one.split_once('\t')) else {
        return Err("The file is not in Git's index, or is in a conflict".into());
    };
    if index(path).as_deref() != Some(was) {
        return Err("What is staged of the file changed meanwhile: try again".into());
    }
    let mode = entry.split(' ').next().unwrap_or("100644");
    // (`was` is as it is in the index, and `now` was made of it: no filter has a part in it)
    let object = give(&folder, &["hash-object", "-w", "--no-filters", "--stdin"].map(OsStr::new), Some(now), 1 << 16).map_err(|why| why.to_string())?;
    let entry = format!("{mode},{},{file}", String::from_utf8_lossy(&object).trim());
    let top = text(run(&folder, &["rev-parse".as_ref(), "--show-toplevel".as_ref()], 1 << 16).map_err(|why| why.to_string())?).unwrap_or_default();
    run(Path::new(top.trim_end_matches('\n')), &["update-index".as_ref(), "--cacheinfo".as_ref(), entry.as_ref()], 1 << 16).map(drop).map_err(|why| why.to_string())
}

/// Which hunks of a changed file: those that are staged, or those that are not.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Half {
    Staged,
    Unstaged,
}

/// The header of a hunk of the file at `path` in the checkout `root`, as git gives it now: staging another
/// one moves it along. `start` is the line it was seen to start at, on the side that staging leaves alone
/// (HEAD's of what is staged, else the file's), and `body` its lines. An error when it is not there as it was seen.
pub fn hunk_now(root: &Path, path: &str, half: Half, start: usize, body: &str) -> Result<String, String> {
    let old = if half == Half::Staged { renamed_from(root, path.as_ref()) } else { None };
    // as `changes_diff_read` has it (src/core/changes.odin), which finds the hunk by this header
    let mut args = vec!["--literal-pathspecs", "diff", "--no-color", "--no-ext-diff", "--no-textconv", "-M"];
    args.extend((half == Half::Staged).then_some("--cached"));
    args.extend(["--", path]);
    args.extend(old.as_deref());
    let said = run(root, &args.iter().map(OsStr::new).collect::<Vec<_>>(), TEXT_MAX).map_err(|why| why.to_string())?;
    let said = String::from_utf8_lossy(&said);
    let hunks = said.split("\n@@ ").skip(1).filter_map(|hunk| hunk.split_once('\n'));
    let lines = |text: &str| text.trim_end_matches('\n').to_owned();
    for (head, now) in hunks {
        // -a,b +c,d @@ …
        let mut sides = head.split(' ').map(|side| side.trim_start_matches(['-', '+']).split(',').next().and_then(|line| line.parse::<usize>().ok()));
        let at = if half == Half::Staged { sides.next() } else { sides.nth(1) };
        if at.flatten() == Some(start) && lines(now) == lines(body) {
            return Ok(format!("@@ {}", head.trim_end_matches('\r')));
        }
    }
    Err("This change is not as it was shown any more: look at it again".into())
}

/// Takes a change that is not staged out of the file itself. `patch` is of that hunk alone; git takes it
/// out only where the file still has its lines.
pub fn discard(root: &Path, patch: &str) -> Result<(), String> {
    let args = ["apply", "-R", "--whitespace=nowarn"].map(OsStr::new);
    give(root, &args, Some(patch), 1 << 16).map(drop).map_err(|why| why.to_string())
}

/// The folder and the name git knows the file by: where a link leads, as an edit of it does. A file that
/// is gone still has its folder.
fn place(path: &Path) -> Option<(PathBuf, std::ffi::OsString)> {
    let real = match path.canonicalize() {
        Ok(real) => real,
        Err(_) => path.parent()?.canonicalize().ok()?.join(path.file_name()?),
    };
    Some((real.parent()?.to_owned(), real.file_name()?.to_owned()))
}

/// Whether the name says the file holds secrets (`wt_secret_name`, src/core/worktrees.odin, by which the
/// core hides a changed one).
pub fn secret(path: &Path) -> bool {
    const FILES: [&str; 10] = ["auth.json", ".npmrc", ".netrc", ".pypirc", ".git-credentials", ".pgpass", ".htpasswd", ".dockercfg", ".s3cfg", ".boto"];
    const KEYS: [&str; 4] = ["id_rsa", "id_dsa", "id_ecdsa", "id_ed25519"];
    const ENDS: [&str; 6] = [".pem", ".key", ".p12", ".pfx", ".keystore", ".jks"];
    let name = path.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
    name.starts_with(".env")
        || name.contains("secret")
        || name.contains("credential")
        || FILES.contains(&name.as_str())
        || KEYS.iter().any(|key| name.starts_with(key))
        || ENDS.iter().any(|end| name.ends_with(end))
}

/// What the file is called in HEAD, from the top of the checkout, when the index has it under a new name.
fn renamed_from(folder: &Path, name: &OsStr) -> Option<String> {
    let prefix = text(run(folder, &["rev-parse".as_ref(), "--show-prefix".as_ref()], 1 << 16).ok()?)?;
    let now = format!("{}{}", prefix.trim_end_matches('\n'), name.to_str()?);
    let args = ["diff", "--cached", "-M", "--diff-filter=R", "--name-status", "--no-ext-diff", "-z", "HEAD"].map(OsStr::new);
    let said = text(run(folder, &args, 4 << 20).ok()?)?;
    let mut fields = said.split('\0');
    // R<score>, the old name, the new one
    while let (Some(_), Some(old), Some(new)) = (fields.next(), fields.next(), fields.next()) {
        if new == now {
            return Some(old.into());
        }
    }
    None
}

/// The filter that stands between the file and what is committed of it, if git has one to run.
fn filter(folder: &Path, name: &OsStr) -> Option<String> {
    let said = text(run(folder, &["check-attr".as_ref(), "-z".as_ref(), "filter".as_ref(), "--".as_ref(), name], 1 << 16).ok()?)?;
    let filter = said.split('\0').nth(2).filter(|f| !matches!(*f, "" | "unspecified" | "unset" | "set"))?;
    let runs = |what: &str| run(folder, &["config".as_ref(), "--get".as_ref(), format!("filter.{filter}.{what}").as_ref()], 1 << 16).is_ok();
    (runs("clean") || runs("process")).then(|| filter.to_owned())
}

fn text(bytes: Vec<u8>) -> Option<String> {
    String::from_utf8(bytes).ok()
}

/// Why git gave no answer.
#[derive(Debug)]
enum Failed {
    /// What it said as it ended
    Exit(String),
    TimedOut,
    TooBig,
    NotStarted(String),
}

impl std::fmt::Display for Failed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Exit(said) => write!(f, "Git failed: {}", said.lines().last().unwrap_or("it did not say why").trim_start_matches("fatal: ")),
            Self::TimedOut => write!(f, "Git took too long"),
            Self::TooBig => write!(f, "The file is too large to compare"),
            Self::NotStarted(why) => write!(f, "Git could not be started: {why}"),
        }
    }
}

fn git() -> Command {
    #[allow(unused_mut)]
    let mut git = Command::new("git");
    // (devbox, which runs the tests, points Apple's git at a developer folder that has none)
    #[cfg(test)]
    git.env_remove("DEVELOPER_DIR");
    git
}

/// What git prints in `folder`: at most `cap` bytes.
fn run(folder: &Path, args: &[&OsStr], cap: usize) -> Result<Vec<u8>, Failed> {
    give(folder, args, None, cap)
}

/// The same, with `input` for it to read.
fn give(folder: &Path, args: &[&OsStr], input: Option<&str>, cap: usize) -> Result<Vec<u8>, Failed> {
    let mut git = git();
    git.args(["--no-optional-locks", "-c", "core.fsmonitor=false", "-c", "core.hooksPath=/dev/null", "-C"]).arg(folder).args(args);
    // the repository is the folder's, whatever this program was started from
    for name in ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE", "GIT_COMMON_DIR", "GIT_PREFIX", "GIT_OBJECT_DIRECTORY"] {
        git.env_remove(name);
    }
    git.env("LC_ALL", "C").env("GIT_TERMINAL_PROMPT", "0").stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() }).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = git.spawn().map_err(|why| Failed::NotStarted(why.to_string()))?;
    let until = Instant::now() + TIMEOUT;
    let out = reads(child.stdout.take(), cap);
    let said = reads(child.stderr.take(), 1 << 16);
    if let Some((mut pipe, input)) = child.stdin.take().zip(input.map(str::to_owned)) {
        std::thread::spawn(move || drop(pipe.write_all(input.as_bytes())));
    }
    let printed = match out.recv_timeout(TIMEOUT) {
        Ok(printed) if printed.len() <= cap => printed,
        ended => {
            stop(&mut child);
            return Err(if ended.is_ok() { Failed::TooBig } else { Failed::TimedOut });
        }
    };
    let said = said.recv_timeout(until.saturating_duration_since(Instant::now())).unwrap_or_else(|_| {
        let _ = child.kill();
        Vec::new()
    });
    match child.wait() {
        Ok(status) if status.success() => Ok(printed),
        Ok(_) => Err(Failed::Exit(String::from_utf8_lossy(&said).trim().to_owned())),
        Err(why) => Err(Failed::Exit(why.to_string())),
    }
}

fn stop(child: &mut Child) {
    let _ = child.kill();
    let _ = child.wait();
}

/// Reads all of a pipe on a thread of its own, so that neither fills up; one byte over `cap` at most.
fn reads(pipe: Option<impl Read + Send + 'static>, cap: usize) -> mpsc::Receiver<Vec<u8>> {
    let (tell, heard) = mpsc::channel();
    std::thread::spawn(move || {
        let mut all = Vec::new();
        if let Some(pipe) = pipe {
            let _ = pipe.take(cap as u64 + 1).read_to_end(&mut all);
        }
        let _ = tell.send(all);
    });
    heard
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// A repository of a test's own: no configuration but its own is read.
    pub struct Repo(pub tempfile::TempDir);

    impl Repo {
        pub fn new() -> Self {
            let repo = Self(tempfile::tempdir().unwrap());
            repo.git(&["init", "-q", "-b", "main"]);
            for (name, value) in [("user.name", "A Test"), ("user.email", "test@example.com"), ("commit.gpgsign", "false"), ("core.autocrlf", "false")] {
                repo.git(&["config", name, value]);
            }
            repo
        }

        pub fn path(&self, name: &str) -> PathBuf {
            self.0.path().canonicalize().unwrap().join(name)
        }

        pub fn write(&self, name: &str, text: impl AsRef<[u8]>) -> PathBuf {
            let path = self.path(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, text).unwrap();
            path
        }

        pub fn git(&self, args: &[&str]) -> String {
            let out = git().arg("-C").arg(self.0.path()).args(args).env("GIT_CONFIG_GLOBAL", "/dev/null").env("GIT_CONFIG_NOSYSTEM", "1").output().unwrap();
            assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
            String::from_utf8(out.stdout).unwrap()
        }

        pub fn commit(&self) {
            self.git(&["add", "-A"]);
            self.git(&["commit", "-q", "-m", "a commit"]);
        }
    }

    fn has(text: &str) -> Head {
        Head::Text { text: text.into(), from: None }
    }

    fn why(head: Head) -> String {
        match head {
            Head::None(why) => why,
            other => panic!("there is a text: {other:?}"),
        }
    }

    #[test]
    fn a_files_text_in_head() {
        let repo = Repo::new();
        let new = repo.write("new.rs", "new\n");
        assert_eq!(head(&new), Head::New, "nothing is committed yet");
        let file = repo.write("src/with space/é.rs", "one\r\ntwo\n");
        repo.write("old name.rs", "a\nb\nc\nd\ne\n");
        repo.write("image", b"a\0b");
        repo.write("latin", b"\xe9t\xe9\n");
        repo.write(".env", "TOKEN=1\n");
        repo.write("big.bin", "version https://git-lfs.github.com/spec/v1\noid sha256:0\nsize 5\n");
        repo.git(&["rm", "-q", "--cached", "--ignore-unmatch", "new.rs"]);
        repo.commit();

        std::fs::write(&file, "changed\n").unwrap();
        assert_eq!(head(&file), has("one\r\ntwo\n"), "as it is there, not as it is here or staged");
        repo.git(&["add", "-A"]);
        assert_eq!(head(&file), has("one\r\ntwo\n"));
        std::fs::remove_file(&file).unwrap();
        assert_eq!(head(&file), has("one\r\ntwo\n"), "a file that is gone");
        assert_eq!(head(&repo.write("src/other.rs", "")), Head::New);
        #[cfg(unix)]
        {
            let link = repo.path("link");
            std::os::unix::fs::symlink(repo.path("old name.rs"), &link).unwrap();
            assert_eq!(head(&link), has("a\nb\nc\nd\ne\n"), "an edit goes where the link leads");
        }

        repo.git(&["mv", "old name.rs", "src/new name.rs"]);
        assert_eq!(head(&repo.path("src/new name.rs")), Head::Text { text: "a\nb\nc\nd\ne\n".into(), from: Some("old name.rs".into()) });

        for (name, says) in [("image", "binary"), ("latin", "binary"), (".env", "credentials"), ("big.bin", "LFS"), ("nowhere/a.rs", "folder is gone")] {
            assert!(why(head(&repo.path(name))).contains(says), "{name}: {:?}", head(&repo.path(name)));
        }
        let outside = tempfile::tempdir().unwrap();
        assert_eq!(why(head(&outside.path().join("a.rs"))), "This file is not in a Git repository");
    }

    #[test]
    fn one_change_goes_into_the_index_and_nothing_else_of_the_file() {
        let repo = Repo::new();
        let file = repo.write("src/a b.sh", "one\r\ntwo\n");
        #[cfg(unix)]
        std::fs::set_permissions(&file, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        repo.commit();
        std::fs::write(&file, "ONE\r\nTWO\n").unwrap();
        assert_eq!(index(&file).as_deref(), Some("one\r\ntwo\n"));
        set_index(&file, "one\r\ntwo\n", "one\r\nTWO\n").unwrap();
        assert_eq!((index(&file).as_deref(), head(&file)), (Some("one\r\nTWO\n"), has("one\r\ntwo\n")));
        assert_eq!(repo.git(&["diff", "--cached", "--numstat"]), "1\t1\tsrc/a b.sh\n", "its mode is as it was");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "ONE\r\nTWO\n");
        // somebody staged more of it since
        repo.git(&["add", "-A"]);
        assert!(set_index(&file, "one\r\nTWO\n", "x").unwrap_err().contains("try again"));
        assert_eq!(index(&file).as_deref(), Some("ONE\r\nTWO\n"));
        assert!(set_index(&repo.write("new", ""), "", "x").is_err());
        assert_eq!(index(&repo.path("new")), None);
    }

    #[test]
    fn a_hunk_is_found_again_only_as_it_was_seen() {
        let repo = Repo::new();
        let lines = |change: &[(usize, &str)]| (1..=40).map(|n| change.iter().find(|c| c.0 == n).map_or(format!("line {n}\n"), |c| c.1.to_owned())).collect::<String>();
        let file = repo.write("src/a b.txt", lines(&[]));
        repo.commit();
        let [top, end] = [(3, "3\nand more\n"), (30, "30\n")];
        std::fs::write(&file, lines(&[top, end])).unwrap();
        let root = repo.path("");
        let body = |from: usize, n: usize, now: &str| {
            let near = |lines: std::ops::Range<usize>| lines.map(|n| format!(" line {n}\n")).collect::<String>();
            format!("{}-line {n}\n{now}{}", near(from..n), near(n + 1..n + 4))
        };
        let last = body(27, 30, "+30\n");
        let find = |half, start, body: &str| hunk_now(&root, "src/a b.txt", half, start, body);
        let was = find(Half::Unstaged, 28, &last).unwrap();
        assert!(was.starts_with("@@ -27,7 +28,7 @@"), "{was}");
        // the one above it is staged: it has another header, and is the same change
        set_index(&file, &lines(&[]), &lines(&[top])).unwrap();
        assert!(find(Half::Unstaged, 28, &last).unwrap().starts_with("@@ -28,7 +28,7 @@"));
        assert!(find(Half::Staged, 1, &body(1, 3, "+3\n+and more\n")).unwrap().starts_with("@@ -1,6 +1,7 @@"));
        // it is written over: as many lines, at the same place
        std::fs::write(&file, lines(&[top, (30, "thirty\n")])).unwrap();
        assert!(find(Half::Unstaged, 28, &last).unwrap_err().contains("look at it again"));
        // and taken out of the file, which keeps the rest
        let patch = |now: &str| format!("--- a/src/a b.txt\t\n+++ b/src/a b.txt\t\n@@ -28,7 +28,7 @@\n{}", body(27, 30, now));
        assert!(discard(&root, &patch("+30\n")).is_err());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), lines(&[top, (30, "thirty\n")]));
        discard(&root, &patch("+thirty\n")).unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), lines(&[top]));
        assert_eq!(index(&file).unwrap(), lines(&[top]), "what is staged stays");
    }

    #[test]
    fn a_worktree_has_a_head_of_its_own() {
        let repo = Repo::new();
        let file = repo.write("a.rs", "main\n");
        repo.commit();
        let away = tempfile::tempdir().unwrap();
        let tree = away.path().join("tree");
        repo.git(&["worktree", "add", "-q", "-b", "other", tree.to_str().unwrap()]);
        std::fs::write(tree.join("a.rs"), "other\n").unwrap();
        let there = git().arg("-C").arg(&tree).args(["commit", "-qam", "there"]).output().unwrap();
        assert!(there.status.success(), "{there:?}");
        assert_eq!((head(&file), head(&tree.join("a.rs"))), (has("main\n"), has("other\n")));
        // and is watched where that is
        let (main, other) = (dir(&file).unwrap(), dir(&tree.join("a.rs")).unwrap());
        assert_eq!((main.clone(), other.clone()), (repo.path(".git"), repo.path(".git/worktrees/tree")));
        assert!(["HEAD", "index", "refs/heads/main", ""].iter().all(|at| moves_head(&main, &main.join(at))));
        assert!(["objects/ab/cd", "index.lock", "logs/HEAD", "COMMIT_EDITMSG", "worktrees/tree/index"].iter().all(|at| !moves_head(&main, &main.join(at))));
        assert!(moves_head(&other, &other.join("index")) && !moves_head(&other, &main.join("index")));
    }

    #[test]
    fn a_filter_that_runs_is_named_and_none_is_started() {
        let repo = Repo::new();
        let file = repo.write("a.txt", "text\n");
        repo.write(".gitattributes", "*.txt filter=shout\n");
        repo.commit();
        assert_eq!(head(&file), has("text\n"), "nobody set it up: it does nothing");
        let ran = repo.path("ran");
        repo.git(&["config", "filter.shout.clean", &format!("touch '{}'; cat", ran.display())]);
        repo.git(&["config", "filter.shout.smudge", &format!("touch '{}'; cat", ran.display())]);
        assert!(why(head(&file)).contains("“shout”"));
        assert!(!ran.exists());
    }
}
