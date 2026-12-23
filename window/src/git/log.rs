//! What was committed: a branch's or a file's commits, a page at a time, one commit, and what it did to a
//! file. Every call runs git and waits for it: never on the window's thread.

use std::path::Path;
use std::time::Duration;

use serde::Serialize;

use super::repo::top;
use super::run::{Failed, Git};

/// A search goes through all there is.
const TIMEOUT: Duration = Duration::from_secs(30);
const LIST_MAX: usize = 8 << 20;
/// More of a diff than this is not shown.
const PATCH_MAX: usize = 4 << 20;
/// So many files of a commit are listed.
const FILES_MAX: usize = 2000;
/// So many of a file's commits are looked in.
const FILE_MAX: usize = 20_000;
const MESSAGE_MAX: usize = 64 << 10;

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
    /// Words of the message, the author's name, or the start of a hash.
    pub text: &'a str,
    pub skip: usize,
    pub most: usize,
}

const FORMAT: &str = "--format=tformat:%x01%H%x00%h%x00%an%x00%at%x00%ct%x00%D%x00%x00%s";
/// With the whole message, to look in.
const WITH_BODY: &str = "--format=tformat:%x01%H%x00%h%x00%an%x00%at%x00%ct%x00%D%x00%B%x00%s";

/// Newest first, and whether there are more.
pub fn log(folder: &Path, asked: &Asked, stop: &dyn Fn() -> bool) -> Result<(Vec<Commit>, bool), String> {
    let root = top(folder)?;
    let text = asked.text.trim();
    let list = |filter: &[&str], skip: usize, most: usize| {
        let (skip, most) = (format!("--skip={skip}"), format!("--max-count={most}"));
        // (a file's names are told apart by what git says of each commit, and its path is no pattern)
        let format = if asked.path.is_some() && !text.is_empty() { WITH_BODY } else { FORMAT };
        let mut args = vec!["--literal-pathspecs", "log", "-z", "--no-color", "--no-ext-diff", "--no-textconv", "--decorate=short", format, &skip, &most];
        args.extend(filter);
        if asked.path.is_some() {
            args.extend(["--follow", "--name-status"]);
        }
        args.extend(["--end-of-options", "HEAD", "--"]);
        args.extend(asked.path);
        match Git::looks(&root).within(TIMEOUT).until(stop).run(&args, LIST_MAX) {
            Ok(said) => Ok(commits(&String::from_utf8_lossy(&said))),
            Err(Failed::Exit(_)) if is_empty(&root) => Ok(Vec::new()),
            Err(why) => Err(why.to_string()),
        }
    };
    let (skip, most) = (asked.skip, asked.most);
    let mut found = if text.is_empty() {
        list(&[], skip, most + 1)?.into_iter().map(|(commit, at, _)| (commit, at)).collect()
    } else if asked.path.is_some() {
        // (git loses a file that was renamed when it skips the commit that did it)
        let low = text.to_lowercase();
        let is_it = |(commit, _, body): &(Commit, i64, String)| commit.hash.starts_with(&low) || [body, &commit.author].iter().any(|one| one.to_lowercase().contains(&low));
        list(&[], 0, FILE_MAX)?.into_iter().filter(is_it).skip(skip).take(most + 1).map(|(commit, at, _)| (commit, at)).collect()
    } else {
        // (git finds those that have all that is asked for: whose message or author it is are two questions)
        let (words, author) = (format!("--grep={text}"), format!("--author={text}"));
        let any = ["--fixed-strings", "--regexp-ignore-case"];
        let mut both: Vec<_> = list(&[&any[..], &[&words]].concat(), 0, skip + most + 1)?.into_iter().map(|(commit, at, _)| (commit, at)).collect();
        for (commit, at, _) in list(&[&any[..], &[&author]].concat(), 0, skip + most + 1)? {
            if !both.iter().any(|(one, _)| one.hash == commit.hash) {
                both.push((commit, at));
            }
        }
        both.sort_by_key(|(_, at)| std::cmp::Reverse(*at));
        if let Some(hash) = named(&root, text).filter(|hash| !both.iter().any(|(one, _)| one.hash == *hash)) {
            let said = Git::looks(&root).run(&["log", "-z", "--no-color", "--decorate=short", FORMAT, "--max-count=1", "--end-of-options", &hash, "--"], LIST_MAX).map_err(|why| why.to_string())?;
            both.splice(0..0, commits(&String::from_utf8_lossy(&said)).into_iter().map(|(commit, at, _)| (commit, at)));
        }
        both.drain(..skip.min(both.len()));
        both
    };
    let more = found.len() > most;
    found.truncate(most);
    Ok((found.into_iter().map(|(commit, _)| commit).collect(), more))
}

fn is_empty(root: &Path) -> bool {
    matches!(Git::looks(root).run(&["rev-parse", "-q", "--verify", "HEAD"], 1 << 16), Err(Failed::Exit(_)))
}

/// The commit whose hash starts so.
fn named(root: &Path, text: &str) -> Option<String> {
    let text = text.to_ascii_lowercase();
    let could = (4..=64).contains(&text.len()) && text.chars().all(|c| c.is_ascii_hexdigit());
    let said = could.then(|| Git::looks(root).run(&["rev-parse", "-q", "--verify", "--end-of-options", &format!("{text}^{{commit}}")], 1 << 16).ok()).flatten()?;
    // (a branch may be called `beef`)
    Some(String::from_utf8_lossy(&said).trim().to_owned()).filter(|hash| hash.starts_with(&text))
}

/// Each with when it was committed, by which they are in order, and its message if that was asked for.
fn commits(said: &str) -> Vec<(Commit, i64, String)> {
    said.split('\u{1}')
        .filter_map(|one| {
            let mut fields = one.split('\0');
            let mut next = || fields.next();
            let (hash, short, author, at, committed, refs, body, subject) = (next()?, next()?, next()?, next()?, next()?, next()?, next()?, next()?);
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
            Some((commit, committed.parse().ok()?, body.to_owned()))
        })
        .collect()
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
    /// None: it is no text.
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
fn whole(root: &Path, hash: &str) -> Result<String, String> {
    named(root, hash).ok_or_else(|| "This repository does not have this commit".into())
}

/// What a commit is compared with: its first parent, or nothing.
fn before(root: &Path, hash: &str) -> Option<String> {
    let said = Git::looks(root).run(&["rev-parse", "-q", "--verify", "--end-of-options", &format!("{hash}^1")], 1 << 16).ok()?;
    Some(String::from_utf8_lossy(&said).trim().to_owned())
}

const DIFF: [&str; 7] = ["--literal-pathspecs", "diff-tree", "-r", "-M", "--no-color", "--no-ext-diff", "--no-textconv"];

pub fn commit(folder: &Path, hash: &str) -> Result<Whole, String> {
    let root = top(folder)?;
    let hash = whole(&root, hash)?;
    let say = |why: Failed| why.to_string();
    let said = Git::looks(&root).run(&["show", "-s", "--no-color", "--format=tformat:%h%x00%P%x00%an%x00%ae%x00%at%x00%B", "--end-of-options", &hash, "--"], 4 << 20).map_err(say)?;
    let said = String::from_utf8_lossy(&said);
    let mut fields = said.splitn(6, '\0').map(str::to_owned);
    let mut next = || fields.next().unwrap_or_default();
    let (short, parents, author, email, at, mut message) = (next(), next(), next(), next(), next(), next());
    message.truncate(message.floor_char_boundary(MESSAGE_MAX));
    let parent = before(&root, &hash);
    let mut args = [&DIFF[..], &["-z", "--raw", "--numstat"]].concat();
    match &parent {
        Some(parent) => args.extend([parent.as_str(), &hash]),
        None => args.extend(["--root", "--no-commit-id", &hash]),
    }
    let said = Git::looks(&root).within(TIMEOUT).run(&args, LIST_MAX).map_err(say)?;
    let mut files = changed(&String::from_utf8_lossy(&said));
    let count = files.len();
    files.truncate(FILES_MAX);
    Ok(Whole { hash, short, author, email, at: at.parse().unwrap_or(0), message: message.trim().to_owned(), merge: parents.contains(' '), files, count })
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

/// What a commit did to one of its files, as a diff. `hides` says which files are not shown.
pub fn patch(folder: &Path, hash: &str, path: &str, from: Option<&str>, hides: &dyn Fn(&Path) -> bool) -> Result<String, String> {
    let root = top(folder)?;
    if [Some(path), from].into_iter().flatten().any(|name| hides(&root.join(name))) {
        return Err("This file may hold credentials: what is in it is not shown".into());
    }
    let hash = whole(&root, hash)?;
    let parent = before(&root, &hash);
    let mut args = [&DIFF[..], &["-p"]].concat();
    match &parent {
        Some(parent) => args.extend([parent.as_str(), &hash]),
        None => args.extend(["--root", "--no-commit-id", &hash]),
    }
    args.extend(["--", path]);
    args.extend(from);
    let said = match Git::looks(&root).within(TIMEOUT).run(&args, PATCH_MAX) {
        Err(Failed::TooBig) => return Err("This change is too large to show".into()),
        other => String::from_utf8_lossy(&other.map_err(|why| why.to_string())?).into_owned(),
    };
    if said.is_empty() {
        return Err("This commit does not have this file".into());
    }
    if !said.contains("\n@@ ") {
        return Err(if said.contains("\nBinary files ") { "This is not a text file" } else { "Only its name or its mode changed" }.into());
    }
    Ok(said)
}

#[cfg(test)]
mod tests {
    use super::super::tests::Repo;
    use super::*;

    fn asked<'a>(text: &'a str, path: Option<&'a str>, skip: usize, most: usize) -> Asked<'a> {
        Asked { path, text, skip, most }
    }

    fn subjects(root: &Path, of: &Asked) -> (Vec<String>, bool) {
        let (found, more) = log(root, of, &|| false).unwrap();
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
        let (all, _) = log(&root, &asked("", None, 0, 9), &|| false).unwrap();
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
        let (found, _) = log(&root, &asked("", Some("-in/new.txt"), 0, 9), &|| false).unwrap();
        let told: Vec<_> = found.iter().map(|one| (&*one.subject, one.path.as_deref().unwrap())).collect();
        assert_eq!(told, [("changed", "-in/new.txt"), ("renamed", "-in/new.txt"), ("made", "old [1].txt")]);
        assert_eq!(subjects(&root, &asked("made", Some("-in/new.txt"), 0, 9)).0, ["made"]);

        let renamed = commit(&root, &found[1].short).unwrap();
        assert_eq!(renamed.files, [Changed { path: "-in/new.txt".into(), from: Some("old [1].txt".into()), status: 'R', added: Some(1), removed: Some(0) }]);
        let shows = |hash: &str, path: &str, from: Option<&str>| patch(&root, hash, path, from, &|_| false);
        let diff = shows(&found[1].hash, "-in/new.txt", Some("old [1].txt")).unwrap();
        assert!(diff.contains("rename from old [1].txt") && diff.contains("\n+e\n"), "{diff}");
        assert!(shows(&found[2].hash, "old [1].txt", None).unwrap().contains("\n+a\n"), "the first commit has nothing before it");
        assert!(shows(&found[0].hash, "other", None).is_err());
    }

    #[test]
    fn a_commit_says_what_it_changed() {
        let repo = Repo::new();
        let root = repo.path("");
        repo.write("gone", "1\n2\n");
        repo.write("image", b"a\0b");
        repo.write(".env", "KEY=1\n");
        by(&repo, "Ada", 0, "first\n\nIts second line.");
        let first = commit(&root, "HEAD").unwrap_err();
        assert!(first.contains("does not have this commit"), "a name is no hash");
        let hash = repo.git(&["rev-parse", "HEAD"]).trim().to_owned();
        let first = commit(&root, &hash).unwrap();
        assert_eq!((&*first.message, &*first.email, first.merge, first.count), ("first\n\nIts second line.", "test@example.com", false, 3));
        let image = first.files.iter().find(|one| one.path == "image").unwrap();
        assert_eq!((image.status, image.added), ('A', None));
        assert!(patch(&root, &hash, "image", None, &|_| false).unwrap_err().contains("not a text file"));
        let hides = |path: &Path| deckhand_find::is_secret_name(path);
        assert!(patch(&root, &hash, ".env", None, &hides).unwrap_err().contains("credentials"));
        assert!(patch(&root, &hash, "moved", Some(".env"), &hides).unwrap_err().contains("credentials"));

        repo.git(&["switch", "-q", "-c", "side"]);
        repo.write("side", "1\n");
        by(&repo, "Bo", 1, "aside");
        repo.git(&["switch", "-q", "main"]);
        repo.git(&["rm", "-q", "gone"]);
        by(&repo, "Ada", 2, "less");
        repo.git(&["merge", "-q", "--no-edit", "side"]);
        let merge = commit(&root, repo.git(&["rev-parse", "HEAD"]).trim()).unwrap();
        assert_eq!((merge.merge, merge.files.iter().map(|one| &*one.path).collect::<Vec<_>>()), (true, vec!["side"]), "against its first parent");
        assert!(commit(&root, "--output=x").is_err());
    }
}
