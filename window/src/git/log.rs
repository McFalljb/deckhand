//! What was committed: a branch's or a file's commits, a page at a time, one commit, and what it did to a
//! file. Every call runs git and waits for it: never on the window's thread.
//!
//! `hides` says which files are never shown (`deckhand_find::Guard::withholds`): git is not asked for one, by
//! no name it had.

use std::path::Path;
use std::time::Duration;

use serde::Serialize;

use super::quoted;
use super::repo::{At, top};
use super::run::Failed;

/// A search goes through all there is.
const TIMEOUT: Duration = Duration::from_secs(60);
const LIST_MAX: usize = 8 << 20;
/// More of a diff than this is not shown.
const PATCH_MAX: usize = 4 << 20;
/// So many files of a commit are listed.
const FILES_MAX: usize = 2000;
const MESSAGE_MAX: usize = 64 << 10;
/// So many digits, one of them no letter, are a hash and no word.
const HASH_MIN: usize = 7;

pub const SECRET: &str = "This file may hold credentials: what is in it is not shown";

pub type Hides<'a> = &'a dyn Fn(&Path) -> bool;

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Commit {
    pub hash: String,
    pub short: String,
    pub author: String,
    pub at: i64,
    pub subject: String,
    /// The branches and tags that are at it.
    pub refs: Vec<String>,
    /// Of a file's log: what the file was called in it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
}

/// Which commits.
#[derive(Debug, Default)]
pub struct Asked<'a> {
    /// Of this file alone, from the top of the checkout, by whatever name it had.
    pub path: Option<&'a str>,
    /// Words of the message, the author's name or address, or the start of a hash.
    pub text: &'a str,
    pub skip: usize,
    pub most: usize,
}

const FORMAT: &str = "--format=tformat:%x01%H%x00%h%x00%an%x00%at%x00%D%x00%x00%s";
/// With the author's address and the whole message, to look in.
const WITH_BODY: &str = "--format=tformat:%x01%H%x00%h%x00%an%x00%at%x00%D%x00%ae%n%B%x00%s";

/// Newest first, one that is named by its hash before them, and whether there are more.
pub fn log(folder: &Path, asked: &Asked, hides: Hides, stop: &dyn Fn() -> bool) -> Result<(Vec<Commit>, bool), String> {
    let root = top(folder, stop)?;
    let at = At::new(&root, stop);
    if asked.path.is_some_and(|path| hides(&root.join(path))) {
        return Err("This file may hold credentials: its history is not shown".into());
    }
    let low = asked.text.trim().to_lowercase();
    let mut found = Vec::new();
    // (its first match, so that the next page counts it too)
    let mut matches = 0;
    let named = if asked.path.is_none() { named(&at, &low)? } else { None };
    if let Some(hash) = &named {
        let own = at.git().run(&["log", "-z", "--no-color", "--decorate=short", FORMAT, "--max-count=1", "--end-of-options", hash, "--"], LIST_MAX).map_err(|why| why.to_string())?;
        if asked.skip == 0 {
            found.extend(commit_of(&String::from_utf8_lossy(&own[1..])).map(|(commit, _)| commit));
        }
        matches = 1;
        if low.len() >= HASH_MIN && low.bytes().any(|c| c.is_ascii_digit()) {
            return Ok((found, false));
        }
    }
    let format = if low.is_empty() { FORMAT } else { WITH_BODY };
    let mut args = vec!["log", "-z", "--no-color", "--no-ext-diff", "--no-textconv", "--decorate=short", format];
    // (git loses a file that was renamed when it skips the commit that did it)
    let skips = format!("--skip={}", asked.skip);
    if asked.path.is_some() {
        args.extend(["--follow", "--name-status"]);
    } else if low.is_empty() {
        args.push(&skips);
        matches = asked.skip;
    }
    args.extend(["--end-of-options", "HEAD", "--"]);
    args.extend(asked.path);
    let listed = at.git().within(TIMEOUT).each(&args, &mut |one| {
        let Some((commit, body)) = commit_of(one) else { return true };
        let is_it = low.is_empty() || commit.hash.starts_with(&low) || [body, &commit.author].iter().any(|one| one.to_lowercase().contains(&low));
        if is_it && named.as_ref() != Some(&commit.hash) {
            matches += 1;
            if matches > asked.skip {
                found.push(commit);
            }
        }
        found.len() <= asked.most
    });
    match listed {
        Err(Failed::Exit(_)) if at.commit("HEAD").is_ok_and(|head| head.is_none()) => {} // nothing is committed yet
        listed => listed.map_err(|why| why.to_string())?,
    }
    let more = found.len() > asked.most;
    found.truncate(asked.most);
    Ok((found, more))
}

/// The commit whose hash starts so.
fn named(at: &At, text: &str) -> Result<Option<String>, String> {
    let text = text.to_ascii_lowercase();
    if !(4..=64).contains(&text.len()) || !text.chars().all(|c| c.is_ascii_hexdigit()) {
        return Ok(None);
    }
    match at.commit(&format!("{text}^{{commit}}")) {
        // (a branch may be called `beef`)
        Ok(hash) => Ok(hash.filter(|hash| hash.starts_with(&text))),
        Err(Failed::Exit(_)) => Ok(None), // several start so
        Err(why) => Err(why.to_string()),
    }
}

/// A commit as the formats have it, and what there is to look in if that was asked for.
fn commit_of(one: &str) -> Option<(Commit, &str)> {
    let mut fields = one.split('\0');
    let mut next = || fields.next();
    let (hash, short, author, at, refs, body, subject) = (next()?, next()?, next()?, next()?, next()?, next()?, next()?);
    // then, of a file, \nM\0<path>, or \nR<score>\0<old>\0<new>
    let path = fields.next().filter(|status| status.starts_with('\n')).and_then(|_| fields.rfind(|field| !field.is_empty() && *field != "\n"));
    let refs = refs.split(", ").filter(|one| !one.is_empty() && *one != "HEAD" && !one.ends_with("/HEAD"));
    let commit = Commit {
        hash: hash.into(),
        short: short.into(),
        author: author.into(),
        at: at.parse().ok()?,
        subject: subject.into(),
        refs: refs.map(|one| one.trim_start_matches("HEAD -> ").trim_start_matches("tag: ").to_owned()).collect(),
        path: path.map(str::to_owned),
    };
    Some((commit, body))
}

/// A file a commit changed.
#[derive(Debug, PartialEq, Serialize)]
pub struct Changed {
    pub path: String,
    /// What it was called before.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    /// git's letter: A, D, M, R
    pub status: char,
    /// None: it is no text, or is not shown.
    pub added: Option<usize>,
    pub removed: Option<usize>,
}

#[derive(Debug, PartialEq, Serialize)]
pub struct Whole {
    pub hash: String,
    pub short: String,
    pub author: String,
    pub email: String,
    pub at: i64,
    pub message: String,
    /// It joined others: its files are those that changed against the first.
    pub merge: bool,
    pub files: Vec<Changed>,
    /// How many there are, more than `files` when there are very many.
    pub count: usize,
}

/// The whole hash of a commit that is named by one: nothing else is taken for one.
fn whole(at: &At, hash: &str) -> Result<String, String> {
    named(at, hash)?.ok_or_else(|| "This repository does not have this commit".into())
}

/// What a commit is compared with: its first parent, or nothing.
fn before(at: &At, hash: &str) -> Result<Option<String>, String> {
    at.commit(&format!("{hash}^1")).map_err(|why| why.to_string())
}

pub fn commit(folder: &Path, hash: &str, hides: Hides, stop: &dyn Fn() -> bool) -> Result<Whole, String> {
    let root = top(folder, stop)?;
    let at = At::new(&root, stop);
    let hash = whole(&at, hash)?;
    let say = |why: Failed| why.to_string();
    let said = at.git().run(&["show", "-s", "--no-color", "--format=tformat:%h%x00%P%x00%an%x00%ae%x00%at%x00%B", "--end-of-options", &hash, "--"], 4 << 20).map_err(say)?;
    let said = String::from_utf8_lossy(&said);
    let mut fields = said.splitn(6, '\0').map(str::to_owned);
    let mut next = || fields.next().unwrap_or_default();
    let (short, parents, author, email, time, mut message) = (next(), next(), next(), next(), next(), next());
    message.truncate(message.floor_char_boundary(MESSAGE_MAX));
    let parent = before(&at, &hash)?;
    let mut args = vec!["diff-tree", "-r", "-M", "--no-color", "--no-ext-diff", "--no-textconv", "-z", "--raw", "--numstat"];
    match &parent {
        Some(parent) => args.extend([parent.as_str(), &hash]),
        None => args.extend(["--root", "--no-commit-id", &hash]),
    }
    let said = at.git().within(TIMEOUT).run(&args, LIST_MAX).map_err(say)?;
    let mut files = changed(&String::from_utf8_lossy(&said));
    let count = files.len();
    files.truncate(FILES_MAX);
    for file in &mut files {
        if [Some(&file.path), file.from.as_ref()].into_iter().flatten().any(|name| hides(&root.join(name))) {
            (file.added, file.removed) = (None, None);
        }
    }
    Ok(Whole { hash, short, author, email, at: time.parse().unwrap_or(0), message: message.trim().to_owned(), merge: parents.contains(' '), files, count })
}

/// `--raw --numstat -z`: first how each file changed, then by how many lines.
fn changed(said: &str) -> Vec<Changed> {
    let mut files: Vec<Changed> = Vec::new();
    let mut fields = said.split('\0').filter(|field| !field.is_empty()).peekable();
    while let Some(field) = fields.next_if(|field| field.starts_with(':')) {
        let status = field.rsplit(' ').next().and_then(|status| status.chars().next()).unwrap_or('M');
        let Some(first) = fields.next() else { break };
        let (path, from) = match status {
            'R' | 'C' => (fields.next().unwrap_or(first), Some(first.to_owned())),
            _ => (first, None),
        };
        files.push(Changed { path: path.into(), from, status, added: None, removed: None });
    }
    // <added>\t<removed>\t<path>, whose names of a renamed one come after it; in the same order
    for file in &mut files {
        let Some(counts) = fields.next() else { break };
        let mut counts = counts.splitn(3, '\t');
        file.added = counts.next().and_then(|n| n.parse().ok());
        file.removed = counts.next().and_then(|n| n.parse().ok());
        if counts.next().is_none_or(str::is_empty) {
            fields.nth(1);
        }
    }
    files
}

/// What a commit has at a path.
enum There {
    Nothing,
    /// Its mode and the name of its content.
    File(String, String),
    /// Another repository.
    Other,
}

/// (A folder is not the file that was there before, or comes after: that is not looked into.)
fn there(at: &At, commit: Option<&str>, path: &str) -> Result<There, String> {
    let Some(commit) = commit else { return Ok(There::Nothing) };
    let said = at.git().run(&["ls-tree", "-z", "--full-tree", "--", commit, path], LIST_MAX).map_err(|why| why.to_string())?;
    let said = String::from_utf8_lossy(&said);
    // <mode> <type> <object>\t<path>
    let entry = said.split('\0').filter_map(|one| one.split_once('\t')).find(|(_, name)| *name == path);
    Ok(match entry.map(|(entry, _)| entry.split(' ').collect::<Vec<_>>()).as_deref() {
        Some([mode, "blob", object]) => There::File((*mode).into(), (*object).into()),
        Some([_, "commit", _]) => There::Other,
        _ => There::Nothing,
    })
}

/// What a commit did to one of its files, as a diff: of the two contents of that file, and nothing else.
pub fn patch(folder: &Path, hash: &str, path: &str, from: Option<&str>, hides: Hides, stop: &dyn Fn() -> bool) -> Result<String, String> {
    let root = top(folder, stop)?;
    let at = At::new(&root, stop);
    if [Some(path), from].into_iter().flatten().any(|name| hides(&root.join(name))) {
        return Err(SECRET.into());
    }
    let hash = whole(&at, hash)?;
    let was = from.unwrap_or(path);
    let git = |args: &[&str]| match at.git().within(TIMEOUT).run(args, PATCH_MAX) {
        Err(Failed::TooBig) => Err("This change is too large to show".to_owned()),
        said => said.map(|said| String::from_utf8_lossy(&said).into_owned()).map_err(|why| why.to_string()),
    };
    let all = |object: &str, sign: char, what: &str| {
        let text = git(&["cat-file", "blob", object])?;
        if text.is_empty() {
            return Err(format!("An empty file was {what}"));
        }
        if text.contains('\0') {
            return Err("This is not a text file".into());
        }
        let end = if text.ends_with('\n') { "" } else { "\n\\ No newline at end of file\n" };
        let lines = text.split_inclusive('\n').count();
        let head = if sign == '+' { format!("@@ -0,0 +1,{lines} @@") } else { format!("@@ -1,{lines} +0,0 @@") };
        Ok(text.split_inclusive('\n').fold(head + "\n", |all, line| all + sign.encode_utf8(&mut [0; 4]) + line) + end)
    };
    let name = |side: &str, path: &str| if path.contains(|c: char| c.is_control() || matches!(c, '"' | '\\')) { format!("\"{side}{}\"", quoted(path)) } else { format!("{side}{path}") };
    // (a tab ends a name with a space in it)
    let line = |side: &str, path: &str| name(side, path) + if path.contains(' ') { "\t" } else { "" };
    let first = format!("diff --git {} {}\n", name("a/", was), name("b/", path));
    match (there(&at, before(&at, &hash)?.as_deref(), was)?, there(&at, Some(&hash), path)?) {
        (There::Nothing, There::Nothing) => Err("This commit does not have this file".into()),
        (There::Other, _) | (_, There::Other) => Err("This is a repository of its own: only which of its commits is meant changed".into()),
        (There::Nothing, There::File(mode, object)) => Ok(format!("{first}new file mode {mode}\n--- /dev/null\n+++ {}\n{}", line("b/", path), all(&object, '+', "added")?)),
        (There::File(mode, object), There::Nothing) => Ok(format!("{first}deleted file mode {mode}\n--- {}\n+++ /dev/null\n{}", line("a/", was), all(&object, '-', "deleted")?)),
        (There::File(mode, old), There::File(now, new)) if old == new => {
            Err(if mode != now || was != path { "Only its name or its mode changed" } else { "This commit did not change this file" }.into())
        }
        (There::File(_, old), There::File(_, new)) => {
            let said = git(&["diff", "--no-color", "--no-ext-diff", "--no-textconv", "--end-of-options", &old, &new])?;
            let hunks = said.find("\n@@ ").map(|at| &said[at + 1..]).ok_or("This is not a text file")?;
            let renamed = if was == path { String::new() } else { format!("rename from {}\nrename to {}\n", name("", was), name("", path)) };
            Ok(format!("{first}{renamed}--- {}\n+++ {}\n{hunks}", line("a/", was), line("b/", path)))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::Repo;
    use super::*;

    fn asked<'a>(text: &'a str, path: Option<&'a str>, skip: usize, most: usize) -> Asked<'a> {
        Asked { path, text, skip, most }
    }

    fn subjects(root: &Path, of: &Asked) -> (Vec<String>, bool) {
        let (found, more) = log(root, of, &|_| false, &|| false).unwrap();
        (found.into_iter().map(|one| one.subject).collect(), more)
    }

    fn by(repo: &Repo, author: &str, at: usize, message: &str) {
        repo.git(&["add", "-A"]);
        let date = format!("{} +0000", 1_700_000_000 + at);
        repo.git(&["-c", &format!("user.name={author}"), "commit", "-q", "--allow-empty", "--date", &date, "-m", message]);
    }

    #[test]
    fn commits_come_a_page_at_a_time_and_are_found() {
        let repo = Repo::new();
        let root = repo.path("");
        assert_eq!(subjects(&root, &asked("", None, 0, 9)), (vec![], false), "nothing is committed yet");
        assert_eq!(subjects(&root, &asked("x", None, 0, 9)), (vec![], false));
        for (at, author) in ["Ada", "Bo", "Ada", "Bo", "Cy"].into_iter().enumerate() {
            repo.write("a", format!("{at}\n"));
            by(&repo, author, at, &format!("step {at}\n\n{}", if at == 1 { "for ADA's sake (.*)" } else { "" }));
        }
        repo.git(&["tag", "v1"]);
        assert_eq!(subjects(&root, &asked("", None, 0, 2)), (vec!["step 4".into(), "step 3".into()], true));
        assert_eq!(subjects(&root, &asked("", None, 4, 2)), (vec!["step 0".into()], false));
        // the author's, and those that name them, each once
        let mut found = subjects(&root, &asked("ada", None, 0, 9)).0;
        found.sort();
        assert_eq!(found, ["step 0", "step 1", "step 2"]);
        assert_eq!(subjects(&root, &asked("(.*)", None, 0, 9)).0, ["step 1"], "words, no pattern");
        // an author's address, of the branch's commits and of a file's
        repo.write("a", "5\n");
        repo.git(&["-c", "user.email=Dee@Elsewhere.example", "commit", "-qam", "step 5"]);
        assert_eq!([None, Some("a")].map(|path| subjects(&root, &asked("dee@elsewhere", path, 0, 9)).0), [["step 5"], ["step 5"]]);
        repo.git(&["reset", "-q", "--hard", "HEAD^"]);
        let (all, _) = log(&root, &asked("", None, 0, 9), &|_| false, &|| false).unwrap();
        assert_eq!((&*all[0].author, all[0].at, &all[0].refs), ("Cy", 1_700_000_004, &vec!["main".to_owned(), "v1".to_owned()]));
        assert_eq!(subjects(&root, &asked(&all[3].hash[..9], None, 0, 9)).0, ["step 1"]);
        assert_eq!(subjects(&root, &asked("--all", None, 0, 9)), (vec![], false));
    }

    #[test]
    fn a_files_commits_go_on_under_its_old_name() {
        let repo = Repo::new();
        let root = repo.path("");
        repo.write("old [1].txt", "a\nb\nc\nd\n");
        by(&repo, "Ada", 0, "made");
        repo.write("other", "1\n");
        by(&repo, "Ada", 1, "another file");
        std::fs::create_dir(repo.path("-in")).unwrap();
        repo.git(&["mv", "--", "old [1].txt", "-in/new.txt"]);
        repo.write("-in/new.txt", "a\nb\nc\nd\ne\n");
        by(&repo, "Ada", 2, "renamed");
        repo.write("-in/new.txt", "a\nb\nc\nd\nE\n");
        by(&repo, "Ada", 3, "changed");
        let (found, _) = log(&root, &asked("", Some("-in/new.txt"), 0, 9), &|_| false, &|| false).unwrap();
        let told: Vec<_> = found.iter().map(|one| (&*one.subject, one.path.as_deref().unwrap())).collect();
        assert_eq!(told, [("changed", "-in/new.txt"), ("renamed", "-in/new.txt"), ("made", "old [1].txt")]);
        assert_eq!(subjects(&root, &asked("made", Some("-in/new.txt"), 0, 9)).0, ["made"]);

        let renamed = commit(&root, &found[1].short, &|_| false, &|| false).unwrap();
        assert_eq!(renamed.files, [Changed { path: "-in/new.txt".into(), from: Some("old [1].txt".into()), status: 'R', added: Some(1), removed: Some(0) }]);
        let shows = |hash: &str, path: &str, from: Option<&str>| patch(&root, hash, path, from, &|_| false, &|| false);
        let diff = shows(&found[1].hash, "-in/new.txt", Some("old [1].txt")).unwrap();
        assert!(diff.contains("rename from old [1].txt") && diff.contains("\n+e\n"), "{diff}");
        assert!(shows(&found[2].hash, "old [1].txt", None).unwrap().contains("\n+a\n"), "the first commit has nothing before it");
        assert!(shows(&found[0].hash, "other", None).is_err());
        // a page of a renamed file's goes on where the one before ended
        let pages: Vec<_> = (0..4).map(|skip| subjects(&root, &asked("", Some("-in/new.txt"), skip, 1))).collect();
        assert_eq!(pages, [(vec!["changed".to_owned()], true), (vec!["renamed".to_owned()], true), (vec!["made".to_owned()], false), (vec![], false)]);
    }

    // What git gives for a path is also what is in a folder of that name.
    #[test]
    fn a_files_diff_is_of_that_file_alone() {
        let repo = Repo::new();
        let root = repo.path("");
        let hash = || repo.git(&["rev-parse", "HEAD"]).trim().to_owned();
        repo.write("config", "plain\n");
        repo.write("empty", "");
        repo.commit();
        let made = hash();
        std::fs::remove_file(repo.path("config")).unwrap();
        repo.write("config/.env", "KEY=hunter2\n");
        std::fs::remove_file(repo.path("empty")).unwrap();
        repo.write("with space", "one\nno end");
        repo.commit();
        let hides = |path: &Path| deckhand_find::is_secret_name(path);
        let shows = |hash: &str, path: &str| patch(&root, hash, path, None, &hides, &|| false);
        let gone = shows(&hash(), "config").unwrap();
        assert!(gone.contains("deleted file mode 100644") && gone.contains("\n-plain\n") && !gone.contains("hunter2"), "{gone}");
        // and back: the folder goes, and the file comes
        repo.git(&["revert", "--no-edit", "HEAD"]);
        let back = shows(&hash(), "config").unwrap();
        assert!(back.contains("\n+plain\n") && !back.contains("hunter2"), "{back}");
        repo.git(&["reset", "-q", "--hard", "HEAD^"]);
        assert_eq!((shows(&made, "empty"), shows(&hash(), "empty")), (Err("An empty file was added".into()), Err("An empty file was deleted".into())));
        // as git itself has it
        let git = repo.git(&["show", "--format=", "--no-renames", "HEAD", "--", "with space"]);
        let without_index = |diff: &str| diff.lines().filter(|line| !line.starts_with("index ")).map(str::to_owned).collect::<Vec<_>>();
        assert_eq!(without_index(&shows(&hash(), "with space").unwrap()), without_index(&git));
        repo.git(&["update-index", "--chmod=+x", "with space"]);
        repo.git(&["commit", "-qm", "it runs"]);
        assert_eq!(shows(&hash(), "with space"), Err("Only its name or its mode changed".into()));
        // what a hidden file has is not counted either
        let env = commit(&root, &hash(), &hides, &|| false).unwrap();
        assert_eq!(env.files.len(), 1);
        let folder = commit(&root, repo.git(&["rev-parse", "HEAD^"]).trim(), &hides, &|| false).unwrap();
        let env = folder.files.iter().find(|one| one.path == "config/.env").unwrap();
        assert_eq!((env.status, env.added), ('A', None));
        assert!(log(&root, &asked("", Some("config/.env"), 0, 9), &hides, &|| false).is_err());
    }

    #[test]
    fn a_hash_is_found_first_and_a_page_of_a_search_goes_on() {
        let repo = Repo::new();
        let root = repo.path("");
        for at in 0..7 {
            by(&repo, "Ada", at, &format!("step {at}"));
        }
        let (every, _) = log(&root, &asked("", None, 0, 9), &|_| false, &|| false).unwrap();
        // (its message names another one: that one alone is meant by its whole hash)
        by(&repo, "Ada", 8, &format!("as {} did", every[3].hash));
        assert_eq!(subjects(&root, &asked(&every[3].hash, None, 0, 9)), (vec!["step 3".into()], false));
        let pages: Vec<_> = (0..4).map(|page| subjects(&root, &asked("step", None, page * 2, 2))).collect();
        let page = |a: usize, b: usize, more: bool| (vec![format!("step {a}"), format!("step {b}")], more);
        assert_eq!(pages, [page(6, 5, true), page(4, 3, true), page(2, 1, true), (vec!["step 0".into()], false)]);
        assert!(log(&root, &asked("step", None, 0, 1), &|_| false, &|| true).is_err(), "nobody waits");
        // git goes no further than the page: what is before that cannot even be read here
        let first = &every[6].hash;
        std::fs::remove_file(repo.path(&format!(".git/objects/{}/{}", &first[..2], &first[2..]))).unwrap();
        assert_eq!(subjects(&root, &asked("step", None, 0, 2)), page(6, 5, true));
        assert!(log(&root, &asked("step", None, 0, 9), &|_| false, &|| false).is_err());
    }

    #[test]
    fn a_commit_says_what_it_changed() {
        let repo = Repo::new();
        let root = repo.path("");
        repo.write("gone", "1\n2\n");
        repo.write("image", b"a\0b");
        repo.write(".env", "KEY=1\n");
        by(&repo, "Ada", 0, "first\n\nIts second line.");
        let first = commit(&root, "HEAD", &|_| false, &|| false).unwrap_err();
        assert!(first.contains("does not have this commit"), "a name is no hash");
        let hash = repo.git(&["rev-parse", "HEAD"]).trim().to_owned();
        let first = commit(&root, &hash, &|_| false, &|| false).unwrap();
        assert_eq!((&*first.message, &*first.email, first.merge, first.count), ("first\n\nIts second line.", "test@example.com", false, 3));
        let image = first.files.iter().find(|one| one.path == "image").unwrap();
        assert_eq!((image.status, image.added), ('A', None));
        assert!(patch(&root, &hash, "image", None, &|_| false, &|| false).unwrap_err().contains("not a text file"));
        let hides = |path: &Path| deckhand_find::is_secret_name(path);
        assert!(patch(&root, &hash, ".env", None, &hides, &|| false).unwrap_err().contains("credentials"));
        assert!(patch(&root, &hash, "moved", Some(".env"), &hides, &|| false).unwrap_err().contains("credentials"));

        repo.git(&["switch", "-q", "-c", "side"]);
        repo.write("side", "1\n");
        by(&repo, "Bo", 1, "aside");
        repo.git(&["switch", "-q", "main"]);
        repo.git(&["rm", "-q", "gone"]);
        by(&repo, "Ada", 2, "less");
        repo.git(&["merge", "-q", "--no-edit", "side"]);
        let merge = commit(&root, repo.git(&["rev-parse", "HEAD"]).trim(), &|_| false, &|| false).unwrap();
        assert_eq!((merge.merge, merge.files.iter().map(|one| &*one.path).collect::<Vec<_>>()), (true, vec!["side"]), "against its first parent");
        assert!(commit(&root, "--output=x", &|_| false, &|| false).is_err());
    }
}
