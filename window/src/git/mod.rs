//! What the window asks of git itself, for this Mac's files: a file's text in HEAD and in the index, and
//! to stage one change of it. (The core lists the changes and stages files; the changes of a file that is
//! being edited are those of the text that is here.)
//!
//! Its parts: [`run`] starts git, [`repo`] has the branches and what goes to the other side and comes
//! from it, [`act`] does that when the user asks, [`log`] has the commits and [`blame`] whose each line is.
//!
//! Every call runs git and waits for it: never on the window's thread.

pub mod act;
pub mod blame;
pub mod log;
pub mod repo;
pub mod run;

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use run::{Failed, Git};

use crate::look::guard;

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

/// Where a file or a folder is, with no link on the way, as git takes it.
fn real(path: &Path) -> Option<PathBuf> {
    if cfg!(unix) { path.canonicalize().ok() } else { deckhand_find::real_path(path) }
}

/// A path as git and the panels write one.
fn slashed(path: &Path) -> String {
    let path = path.to_string_lossy();
    if cfg!(windows) { path.replace('\\', "/") } else { path.into_owned() }
}

/// Why `what` of a file is not told: the guard hides it, which it does with every one where it knows too little.
fn withheld(what: &str) -> String {
    let why = if cfg!(unix) { "This file may hold credentials" } else { "Deckhand cannot tell on this system whether this file holds credentials" };
    format!("{why}: {what}")
}

/// The file at `path` as HEAD of its checkout has it.
pub fn head(path: &Path) -> Head {
    // by its name first: nothing of such a file is read
    let secret = || Head::none(withheld("what is in it is not compared"));
    let guard = guard();
    if guard.withholds(path) {
        return secret();
    }
    let Some((folder, name)) = place(path) else { return Head::none("The file's folder is gone") };
    let git = |args: &[&OsStr], cap| run(&folder, args, cap);
    let top = match git(&["rev-parse".as_ref(), "--show-toplevel".as_ref()], 1 << 16) {
        Ok(top) => PathBuf::from(String::from_utf8_lossy(&top).trim_end_matches('\n')),
        Err(Failed::Exit(why)) if why.contains("not a git repository") || why.contains("must be run in a work tree") => return Head::none("This file is not in a Git repository"),
        Err(why) => return Head::none(why.to_string()),
    };
    let blob = |at: &str| {
        let mut object = std::ffi::OsString::from(at);
        object.push(&name);
        git(&["cat-file".as_ref(), "blob".as_ref(), &object], TEXT_MAX)
    };
    let (bytes, from) = match blob("HEAD:./") {
        Ok(bytes) => (bytes, None),
        Err(Failed::Exit(_)) => match renamed_from(&folder, &name) {
            // (what it holds came from there)
            Some(old) if guard.withholds(&top.join(&old)) => return secret(),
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
    match filter(&folder, &name) {
        Ok(None) => {}
        Ok(Some(filter)) => return Head::none(format!("The Git {filter} changes this file as it is committed: HEAD does not have its text")),
        Err(why) => return Head::none(format!("Whether a Git filter changes this file cannot be told. {why}")),
    }
    match lines(bytes) {
        Some(text) => Head::Text { text, from },
        None => Head::none("HEAD has a binary file here: there are no lines to compare"),
    }
}

/// The text of the file at `path` in the index. None: it has none there, or the file is in a conflict. An
/// error: it is a binary file there.
pub fn index(path: &Path) -> Result<Option<String>, &'static str> {
    let Some((folder, name)) = place(path) else { return Ok(None) };
    let mut object = std::ffi::OsString::from(":./");
    object.push(name);
    let Ok(bytes) = run(&folder, &["cat-file".as_ref(), "blob".as_ref(), &object], TEXT_MAX) else { return Ok(None) };
    lines(bytes).map(Some).ok_or(BINARY)
}

const BINARY: &str = "Git's index has a binary file here: there are no lines to stage";

/// Where git keeps the HEAD and the index of the checkout the file at `path` is in.
pub fn dir(path: &Path) -> Option<PathBuf> {
    let said = text(run(&place(path)?.0, &["rev-parse".as_ref(), "--absolute-git-dir".as_ref()], 1 << 16).ok()?)?;
    real(Path::new(said.trim_end_matches('\n')))
}

/// Whether a change of the file `at`, in one of those folders, may be one of HEAD's or the index's.
pub fn moves_head(dir: &Path, at: &Path) -> bool {
    let Ok(inside) = at.strip_prefix(dir) else { return false };
    let name = slashed(inside);
    // ("": the watch says that it starts, or that it lost count)
    matches!(&*name, "" | "HEAD" | "index" | "packed-refs") || name.starts_with("refs/heads")
}

/// Has `make` make the file's new text in the index of the one that is there. `head`: its text in HEAD as
/// the caller knows it. Nothing is changed when that is another by now, when a filter stands between the
/// file and git, or when the index changes meanwhile: git compares and writes under its own lock.
pub fn stage(path: &Path, head: &str, make: impl FnOnce(&str) -> Result<String, String>) -> Result<(), String> {
    // one after the other: each is made of what the one before left
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(PoisonError::into_inner);
    let said = |why: Failed| why.to_string();
    match self::head(path) {
        Head::Text { text, .. } if text == head => {}
        Head::None(why) => return Err(why),
        _ => return Err("The last commit is another now: look at the change again".into()),
    }
    let (folder, name) = place(path).ok_or("The file's folder is gone")?;
    let top = text(run(&folder, &["rev-parse".as_ref(), "--show-toplevel".as_ref()], 1 << 16).map_err(said)?).unwrap_or_default();
    let top = Path::new(top.trim_end_matches('\n'));
    let entries = run(&folder, &["ls-files".as_ref(), "-s".as_ref(), "-z".as_ref(), "--full-name".as_ref(), "--".as_ref(), &name], 1 << 16).map_err(said)?;
    let entries = text(entries).ok_or("Git cannot be told this file's name")?;
    // <mode> <object> <stage>\t<path from the top>\0, one for each side of a conflict
    let Some((entry, file)) = entries.strip_suffix('\0').filter(|all| !all.contains('\0')).and_then(|one| one.split_once('\t')) else {
        return Err("The file is not in Git's index, or is in a conflict".into());
    };
    let (is, own) = (top.join(file), folder.join(&name));
    let was = match entry.split(' ').collect::<Vec<_>>()[..] {
        [mode, was, "0"] if mode.starts_with("100") && (is == own || real(&is).is_some_and(|is| is == own)) => was,
        _ => return Err("Git's index has something else in this file's place: use Changes for it".into()),
    };
    let now = run(&folder, &["cat-file".as_ref(), "blob".as_ref(), was.as_ref()], TEXT_MAX).map_err(said)?;
    let now = lines(now).ok_or(BINARY)?;
    let new = make(&now)?;
    if new == now {
        return Ok(());
    }
    // (made of what the index has: no filter has a part in it)
    let new = give(&folder, &["hash-object", "-w", "--no-filters", "--stdin"].map(OsStr::new), &new, 1 << 16).map_err(said)?;
    // A patch between two objects git has, by their full names, needs none of their lines: git looks that
    // the entry is `was` still, and writes, holding the index's lock. The mode stays.
    let name = quoted(file);
    let patch = format!("diff --git \"a/{name}\" \"b/{name}\"\nindex {was}..{}\nBinary files differ\n", String::from_utf8_lossy(&new).trim());
    give(top, &["apply", "--cached"].map(OsStr::new), &patch, 1 << 16).map(drop).map_err(|why| match why {
        Failed::Exit(said) if said.contains("does not match") => "What is staged of the file changed meanwhile: try again".into(),
        Failed::Exit(said) if said.contains("index.lock") => "Another Git command is at work in this checkout: try again".into(),
        why => why.to_string(),
    })
}

/// A path as git writes one between quotes in a patch.
fn quoted(path: &str) -> String {
    path.bytes().map(|b| if matches!(b, b' '..=b'~') && !matches!(b, b'"' | b'\\') { char::from(b).to_string() } else { format!("\\{b:03o}") }).collect()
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
    // matches the hunk header format the core's diff reader uses to locate a hunk
    let mut args = vec!["diff", "--no-color", "--no-ext-diff", "--no-textconv", "-M"];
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

/// Takes a change that is not staged out of the file at `path` under `root`. `patch` is of that hunk alone;
/// git takes it out only where the file still has its lines. Refuses while any path in `unsaved` names the
/// same file (including links or another spelling).
pub fn discard(root: &Path, path: &str, patch: &str, unsaved: &[String]) -> Result<(), String> {
    let file = root.join(path);
    if unsaved.iter().any(|open| deckhand_find::same_file(Path::new(open), &file)) {
        return Err("This file has unsaved text: save it first".to_owned());
    }
    let args = ["apply", "-R", "--whitespace=nowarn"].map(OsStr::new);
    give(root, &args, patch, 1 << 16).map(drop).map_err(|why| why.to_string())
}

/// The folder and the name git knows the file by: where a link leads, as an edit of it does. A file that
/// is gone still has its folder.
fn place(path: &Path) -> Option<(PathBuf, std::ffi::OsString)> {
    let real = match real(path) {
        Some(real) => real,
        None => real(path.parent()?)?.join(path.file_name()?),
    };
    Some((real.parent()?.to_owned(), real.file_name()?.to_owned()))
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

/// What stands between the file and what is committed of it, if git has something to do there.
fn filter(folder: &Path, name: &OsStr) -> Result<Option<String>, Failed> {
    // (all it has: asked by name, one it does not have is "unspecified", which may be a filter's name too)
    let said = run(folder, &["check-attr", "-z", "-a", "--"].iter().map(OsStr::new).chain([name]).collect::<Vec<_>>(), 1 << 16)?;
    let said = text(said).ok_or_else(|| Failed::Exit("the file's attributes are no text".into()))?;
    // <path>\0<attribute>\0<value>\0 of each
    for one in said.split_terminator('\0').collect::<Vec<_>>().chunks(3) {
        match one[1..] {
            // ("set" and "unset" are what git says of one without a name, and may be names)
            ["filter", name] => {
                for what in ["clean", "process"] {
                    match run(folder, &["config".as_ref(), "--get".as_ref(), format!("filter.{name}.{what}").as_ref()], 1 << 16) {
                        Ok(_) => return Ok(Some(format!("filter “{name}”"))),
                        Err(Failed::Exit(said)) if said.is_empty() => {} // it has none
                        Err(why) => return Err(why),
                    }
                }
            }
            ["ident" | "working-tree-encoding", "" | "unspecified" | "unset"] | ["working-tree-encoding", "set"] => {}
            [what @ ("ident" | "working-tree-encoding"), _] => return Ok(Some(format!("attribute “{what}”"))),
            [_, _] => {}
            _ => return Err(Failed::Exit("it did not say what the file's attributes are".into())),
        }
    }
    Ok(None)
}

fn text(bytes: Vec<u8>) -> Option<String> {
    String::from_utf8(bytes).ok()
}

/// The text of a file. None: it is a binary one.
fn lines(bytes: Vec<u8>) -> Option<String> {
    text(bytes).filter(|text| !text.contains('\0'))
}

/// What git prints in `folder`: at most `cap` bytes.
fn run(folder: &Path, args: &[&OsStr], cap: usize) -> Result<Vec<u8>, Failed> {
    Git::looks(folder).run(args, cap)
}

/// The same, with `input` for it to read.
fn give(folder: &Path, args: &[&OsStr], input: &str, cap: usize) -> Result<Vec<u8>, Failed> {
    Git::looks(folder).reads(input).run(args, cap)
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// A repository of a test's own: no configuration but its own is read.
    pub struct Repo(pub tempfile::TempDir);

    impl Repo {
        pub fn new() -> Self {
            let repo = Self(tempfile::tempdir().unwrap());
            repo.git(&["init", "-q", "-b", "main", "--template="]);
            Self::configure(&repo.path(".git/config"));
            repo
        }

        /// The settings of a test's repository, written as they are: git takes a process for each of them, and
        /// after a commit one more to see whether it is time to tidy up.
        pub fn configure(config: &Path) {
            let mut file = std::fs::File::options().append(true).open(config).unwrap();
            std::io::Write::write_all(
                &mut file,
                b"[user]\n\tname = A Test\n\temail = test@example.com\n[commit]\n\tgpgsign = false\n[core]\n\tautocrlf = false\n[maintenance]\n\tauto = false\n[receive]\n\tautogc = false\n",
            )
            .unwrap();
        }

        pub fn path(&self, name: &str) -> PathBuf {
            real(self.0.path()).unwrap().join(name)
        }

        pub fn write(&self, name: &str, text: impl AsRef<[u8]>) -> PathBuf {
            let path = self.path(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, text).unwrap();
            path
        }

        /// As [`Repo::write`], to be run: a hook, say.
        #[cfg(unix)]
        pub fn program(&self, name: &str, text: &str) -> PathBuf {
            let path = self.path(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            crate::program::write(&path, text);
            path
        }

        pub fn git(&self, args: &[&str]) -> String {
            let out = run::command().arg("-C").arg(self.0.path()).args(args).output().unwrap();
            assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
            String::from_utf8(out.stdout).unwrap()
        }

        /// Has the index have `text` for a file, as something else would.
        pub fn stage(&self, name: &str, text: &str) {
            let made = self.write(".git/made", text);
            let object = self.git(&["hash-object", "-w", "--no-filters", made.to_str().unwrap()]);
            let mode = self.git(&["ls-files", "-s", "--", name]);
            self.git(&["update-index", "--cacheinfo", mode.split(' ').next().unwrap(), object.trim(), name]);
        }

        pub fn commit(&self) {
            self.git(&["add", "-A"]);
            self.git(&["commit", "-q", "-m", "a commit"]);
        }
    }

    fn index(path: &Path) -> Option<String> {
        super::index(path).unwrap()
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

    #[cfg(unix)] // (elsewhere no file is compared with HEAD, nor staged by its lines)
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

    #[cfg(unix)] // (elsewhere no file is compared with HEAD, nor staged by its lines)
    #[test]
    fn one_change_goes_into_the_index_and_nothing_else_of_the_file() {
        let repo = Repo::new();
        let file = repo.write("src/a b.sh", "one\r\ntwo\n");
        #[cfg(unix)]
        std::fs::set_permissions(&file, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        repo.commit();
        std::fs::write(&file, "ONE\r\nTWO\n").unwrap();
        assert_eq!(index(&file).as_deref(), Some("one\r\ntwo\n"));
        stage(&file, "one\r\ntwo\n", |is| Ok(is.replace("two", "TWO"))).unwrap();
        assert_eq!((index(&file).as_deref(), head(&file)), (Some("one\r\nTWO\n"), has("one\r\ntwo\n")));
        assert_eq!(repo.git(&["diff", "--cached", "--numstat"]), "1\t1\tsrc/a b.sh\n", "its mode is as it was");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "ONE\r\nTWO\n");
        // somebody stages more of it at that very moment
        let meanwhile = |is: &str| {
            repo.git(&["add", "-A"]);
            Ok(is.replace("one", "x"))
        };
        assert!(stage(&file, "one\r\ntwo\n", meanwhile).unwrap_err().contains("try again"));
        assert_eq!(index(&file).as_deref(), Some("ONE\r\nTWO\n"));
        // or is at work
        let lock = repo.write(".git/index.lock", "");
        assert!(stage(&file, "one\r\ntwo\n", |_| Ok("x".into())).unwrap_err().contains("at work"));
        std::fs::remove_file(lock).unwrap();
        // HEAD moved since the change was seen
        assert!(stage(&file, "one\n", |_| panic!("it is not looked at")).unwrap_err().contains("last commit"));
        assert_eq!(index(&file).as_deref(), Some("ONE\r\nTWO\n"));
        assert!(stage(&repo.write("new", ""), "", |_| Ok("x".into())).is_err());
        assert_eq!(index(&repo.path("new")), None);
    }

    #[cfg(unix)] // (elsewhere no file is compared with HEAD, nor staged by its lines)
    #[test]
    fn a_file_is_staged_under_its_own_name_whatever_that_is() {
        let repo = Repo::new();
        let names = ["target", ":(literal)target", "-x", "*", "wé\"ird\\ \t.txt", "sub/target"];
        for name in names {
            repo.write(name, "a\n");
        }
        repo.commit();
        for (n, name) in names.iter().enumerate() {
            stage(&repo.path(name), "a\n", |_| Ok(format!("{n}\n"))).unwrap();
            for (m, name) in names.iter().enumerate() {
                assert_eq!(index(&repo.path(name)).unwrap(), if m <= n { format!("{m}\n") } else { "a\n".into() }, "{name}");
            }
        }
        // a file where git has a folder
        repo.write("folder/only", "a\n");
        repo.commit();
        std::fs::remove_dir_all(repo.path("folder")).unwrap();
        assert!(stage(&repo.write("folder", "a\n"), "a\n", |_| Ok("x".into())).is_err());
        assert_eq!(repo.git(&["status", "--porcelain", "folder/only"]), " D folder/only\n");
    }

    // The whole way: of all that are pressed at once one is staged, as it was shown, and the others are when
    // what the index has is read again.
    #[cfg(unix)] // (elsewhere no file is compared with HEAD, nor staged by its lines)
    #[test]
    fn of_changes_pressed_at_once_one_goes_into_the_index_and_nothing_goes_out() {
        use deckhand_editor::git_marks::{GitBase, git_marks, stage as staged};
        let repo = Repo::new();
        let lines = |change: &[(usize, &str)]| (1..=40).map(|n| change.iter().find(|c| c.0 == n).map_or(format!("line {n}\n"), |c| format!("{}\n", c.1))).collect::<String>();
        let (was, own) = (lines(&[]), (20, "staged, and put back in the file"));
        let file = repo.write("a.txt", &was);
        repo.write("b.txt", "b\n");
        repo.commit();
        repo.stage("a.txt", &lines(&[own]));
        repo.stage("b.txt", "B\n");
        let mut all: Vec<_> = (0..8).map(|n| (n * 5 + 2, ["one", "two", "same", "same", "three", "four", "same", "five"][n])).collect();
        all.push(own);
        let text = lines(&all);
        for left in (1..=8).rev() {
            let base = GitBase { head: was.clone(), index: index(&file) };
            let marks: Vec<_> = git_marks(&base, &text).into_iter().filter(|m| !m.staged).collect();
            assert_eq!(marks.len(), left);
            let press = |mark| stage(&file, &was, |now| staged(&base, &text, mark, now).map_err(Into::into)).is_ok();
            let done = std::thread::scope(|all| {
                let pressed: Vec<_> = marks.iter().map(|mark| all.spawn(move || press(mark))).collect();
                pressed.into_iter().map(|one| one.join().unwrap()).collect::<Vec<_>>()
            });
            let one = marks.iter().zip(&done).find(|(_, done)| **done).unwrap().0;
            assert_eq!(done.iter().filter(|done| **done).count(), 1);
            assert_eq!(index(&file).as_deref(), staged(&base, &text, one, base.index.as_ref().unwrap()).as_deref().ok());
        }
        assert_eq!(index(&file).unwrap(), lines(&all));
        assert_eq!(index(&repo.path("b.txt")).as_deref(), Some("B\n"));
    }

    // `git add -N` has the index say that the file is empty, a conflict that it has three texts, and of a file
    // that git does not know there is nothing to compare.
    #[cfg(unix)] // (elsewhere no file is compared with HEAD, nor staged by its lines)
    #[test]
    fn a_file_that_is_half_in_the_index() {
        use deckhand_editor::git_marks::{GitBase, git_marks, stage as staged};
        let repo = Repo::new();
        let file = repo.write("a.txt", "a\nb\n");
        repo.commit();
        repo.git(&["rm", "-q", "--cached", "a.txt"]);
        assert_eq!(index(&file), None);
        repo.write("a.txt", "a\nB\n");
        repo.write("new.txt", "a\n");
        assert_eq!(head(&repo.path("new.txt")), Head::New);
        repo.git(&["add", "-N", "a.txt", "new.txt"]);
        assert_eq!(head(&repo.path("new.txt")), Head::New);
        for (up, out) in [(false, "a\nB\n"), (true, "a\nb\n")] {
            let base = GitBase { head: "a\nb\n".into(), index: index(&file) };
            let mark = git_marks(&base, "a\nB\n").into_iter().find(|m| m.staged == up).unwrap();
            stage(&file, &base.head, |now| staged(&base, "a\nB\n", &mark, now).map_err(Into::into)).unwrap();
            assert_eq!(index(&file).as_deref(), Some(out));
        }

        let entry = repo.git(&["ls-files", "-s", "a.txt"]);
        let object = entry.split(' ').nth(1).unwrap();
        repo.git(&["update-index", "--force-remove", "a.txt"]);
        let sides: String = (1..=3).map(|side| format!("100644 {object} {side}\ta.txt\n")).collect();
        give(&repo.path(""), &["update-index", "--index-info"].map(OsStr::new), &sides, 1 << 16).unwrap();
        assert_eq!((repo.git(&["ls-files", "-u"]).lines().count(), index(&file)), (3, None));
        assert!(stage(&file, "a\nb\n", |_| panic!("which one?")).unwrap_err().contains("in a conflict"));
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
        repo.stage("src/a b.txt", &lines(&[top]));
        assert!(find(Half::Unstaged, 28, &last).unwrap().starts_with("@@ -28,7 +28,7 @@"));
        assert!(find(Half::Staged, 1, &body(1, 3, "+3\n+and more\n")).unwrap().starts_with("@@ -1,6 +1,7 @@"));
        // it is written over: as many lines, at the same place
        std::fs::write(&file, lines(&[top, (30, "thirty\n")])).unwrap();
        assert!(find(Half::Unstaged, 28, &last).unwrap_err().contains("look at it again"));
        // and taken out of the file, which keeps the rest
        let patch = |now: &str| format!("--- a/src/a b.txt\t\n+++ b/src/a b.txt\t\n@@ -28,7 +28,7 @@\n{}", body(27, 30, now));
        assert!(discard(&root, "src/a b.txt", &patch("+30\n"), &[]).is_err());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), lines(&[top, (30, "thirty\n")]));
        discard(&root, "src/a b.txt", &patch("+thirty\n"), &[]).unwrap();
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
        let there = run::command().arg("-C").arg(&tree).args(["commit", "-qam", "there"]).output().unwrap();
        assert!(there.status.success(), "{there:?}");
        #[cfg(unix)] // (elsewhere no file is compared with HEAD)
        assert_eq!((head(&file), head(&tree.join("a.rs"))), (has("main\n"), has("other\n")));
        // and is watched where that is
        let (main, other) = (dir(&file).unwrap(), dir(&tree.join("a.rs")).unwrap());
        assert_eq!((main.clone(), other.clone()), (repo.path(".git"), repo.path(".git/worktrees/tree")));
        assert!(["HEAD", "index", "refs/heads/main", ""].iter().all(|at| moves_head(&main, &main.join(at))));
        assert!(["objects/ab/cd", "index.lock", "logs/HEAD", "COMMIT_EDITMSG", "worktrees/tree/index"].iter().all(|at| !moves_head(&main, &main.join(at))));
        assert!(moves_head(&other, &other.join("index")) && !moves_head(&other, &main.join("index")));
    }

    #[cfg(unix)] // (elsewhere no file is compared with HEAD, nor staged by its lines)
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

    // `check-attr` says the same of `filter=set` and of `filter`, which has no driver.
    #[cfg(unix)] // (elsewhere no file is compared with HEAD, nor staged by its lines)
    #[test]
    fn a_filter_may_be_called_what_git_calls_no_filter() {
        for name in ["set", "unset", "unspecified", ""] {
            let repo = Repo::new();
            let file = repo.write("a.txt", "text\n");
            repo.commit();
            repo.git(&["config", &format!("filter.{name}.clean"), "tr a-z A-Z"]);
            assert_eq!(head(&file), has("text\n"), "{name}: it is not this file's");
            repo.write(".gitattributes", format!("*.txt filter={name}\n"));
            assert_ne!(repo.git(&["hash-object", "a.txt"]), repo.git(&["hash-object", "--no-filters", "a.txt"]), "{name}: git runs it");
            assert!(why(head(&file)).contains(&format!("“{name}”")));
            assert!(stage(&file, "text\n", |_| panic!("it is not read")).is_err());
            repo.git(&["config", "--unset", &format!("filter.{name}.clean")]);
            for off in [format!("filter={name}"), "filter".into(), "-filter".into(), "!filter".into()] {
                repo.write(".gitattributes", format!("*.txt {off}\n"));
                assert_eq!(head(&file), has("text\n"), "{off}: nothing runs");
            }
        }
    }

    // It may have come, or be set up, while the editor is open.
    #[cfg(unix)] // (elsewhere no file is compared with HEAD, nor staged by its lines)
    #[test]
    fn nothing_is_staged_past_a_filter() {
        let repo = Repo::new();
        let file = repo.write("a.txt", "text\n");
        repo.commit();
        let tries = || stage(&file, "text\n", |is| Ok(format!("{is}x\n")));
        repo.write(".gitattributes", "*.txt filter=shout\n");
        repo.git(&["config", "filter.shout.clean", "cat"]);
        assert!(tries().unwrap_err().contains("“shout”"));
        repo.write(".gitattributes", "*.txt ident\n");
        assert!(tries().unwrap_err().contains("“ident”"));
        // git cannot say: its settings are broken
        repo.write(".gitattributes", "*.txt filter=other\n");
        let config = std::fs::read_to_string(repo.path(".git/config")).unwrap();
        repo.write(".git/config", format!("{config}[filter \"other\n"));
        assert!(tries().is_err());
        repo.write(".git/config", config);
        assert_eq!(index(&file).as_deref(), Some("text\n"));
        tries().unwrap();
        assert_eq!(index(&file).as_deref(), Some("text\nx\n"));
    }

    #[cfg(not(unix))]
    #[test]
    fn nothing_is_compared_or_staged_where_the_guard_knows_too_little() {
        let repo = Repo::new();
        let file = repo.write("a.txt", "one\n");
        repo.commit();
        std::fs::write(&file, "two\n").unwrap();
        assert!(why(head(&file)).contains("cannot tell on this system"));
        assert!(stage(&file, "one\n", |_| panic!("it is not read")).unwrap_err().contains("cannot tell on this system"));
        assert_eq!((index(&file).as_deref(), &*std::fs::read_to_string(&file).unwrap()), (Some("one\n"), "two\n"));
    }

    #[test]
    fn a_file_that_was_a_credential_file_is_one_still() {
        let repo = Repo::new();
        repo.write("deep/.env", "A=1\nB=2\nC=3\nD=4\n");
        repo.commit();
        repo.git(&["mv", "deep/.env", "plain.txt"]);
        assert!(why(head(&repo.path("plain.txt"))).contains("credentials"));
        repo.write("plain.txt", "A=1\nB=2\nC=3\n");
        repo.git(&["add", "-A"]);
        assert!(why(head(&repo.path("plain.txt"))).contains("credentials"));
        assert!(stage(&repo.path("plain.txt"), "", |_| panic!("it is not read")).unwrap_err().contains("credentials"));
    }

    #[test]
    fn a_hunk_is_never_discarded_under_unsaved_text() {
        let repo = Repo::new();
        let file = repo.write("a.txt", "one\ntwo\n");
        let other = repo.write("other.txt", "keep\n");
        repo.commit();
        std::fs::write(&file, "ONE\ntwo\n").unwrap();
        let root = repo.path("");
        let patch = "--- a/a.txt\n+++ b/a.txt\n@@ -1,2 +1,2 @@\n-one\n+ONE\n two\n";
        let mut names = vec![file.clone()];
        #[cfg(unix)]
        {
            let hard = repo.path("hard.txt");
            std::fs::hard_link(&file, &hard).unwrap();
            let sym = repo.path("sym.txt");
            std::os::unix::fs::symlink(&file, &sym).unwrap();
            names.push(hard);
            names.push(sym);
        }
        for name in names {
            let err = discard(&root, "a.txt", patch, &[name.to_str().unwrap().to_owned()]).unwrap_err();
            assert!(err.contains("unsaved text"), "{name:?}: {err}");
            assert_eq!(std::fs::read_to_string(&file).unwrap(), "ONE\ntwo\n");
        }
        // another dirty file does not block this one
        discard(&root, "a.txt", patch, &[other.to_str().unwrap().to_owned()]).unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "one\ntwo\n");
    }
}
