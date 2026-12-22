//! What the window reads of git itself, for this Mac's files: a file's text in HEAD. (The core lists the
//! changes and stages them; the diff of a file that is being edited needs the text that is here.)
//!
//! Every call runs git and waits for it: never on the window's thread. As the core does
//! (`GIT_FLAGS`, src/core/changes_run.odin), without optional locks, the repository's hooks or its
//! file-system monitor, and never for longer than [`TIMEOUT`].

use std::ffi::OsStr;
use std::io::Read;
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
    let mut git = git();
    git.args(["--no-optional-locks", "-c", "core.fsmonitor=false", "-c", "core.hooksPath=/dev/null", "-C"]).arg(folder).args(args);
    // the repository is the folder's, whatever this program was started from
    for name in ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE", "GIT_COMMON_DIR", "GIT_PREFIX", "GIT_OBJECT_DIRECTORY"] {
        git.env_remove(name);
    }
    git.env("LC_ALL", "C").env("GIT_TERMINAL_PROMPT", "0").stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = git.spawn().map_err(|why| Failed::NotStarted(why.to_string()))?;
    let until = Instant::now() + TIMEOUT;
    let out = reads(child.stdout.take(), cap);
    let said = reads(child.stderr.take(), 1 << 16);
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
