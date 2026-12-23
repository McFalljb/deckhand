//! Who changed each line of a text last. It runs git and waits for it: never on the window's thread.

use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::path::Path;
use std::time::Duration;

use deckhand_editor::blame::{Blame, BlameCommit};
use deckhand_find::is_secret_name;

use super::run::Git;
use super::{filter, place};

const TIMEOUT: Duration = Duration::from_secs(30);
const SAID_MAX: usize = 32 << 20;

/// Of the file at `path` as `text` has it, saved or not. None: git does not have the file.
pub fn blame(path: &Path, text: &str, stop: &dyn Fn() -> bool) -> Option<Blame> {
    if is_secret_name(path) {
        return None;
    }
    let (folder, name) = place(path)?;
    // (git would run the filter on the text)
    if is_secret_name(Path::new(&name)) || !matches!(filter(&folder, &name), Ok(None)) {
        return None;
    }
    let mut at = OsString::from("./");
    at.push(&name);
    let args: [&OsStr; 7] = ["blame".as_ref(), "--porcelain".as_ref(), "--no-textconv".as_ref(), "--contents".as_ref(), "-".as_ref(), "--".as_ref(), &at];
    let said = Git::looks(&folder).within(TIMEOUT).until(stop).reads(text).run(&args, SAID_MAX).ok()?;
    Some(read(&String::from_utf8_lossy(&said)))
}

/// `--porcelain`: `<hash> <line then> <line now> [<how many>]`, what is known of a commit the first time it
/// comes, and the line itself behind a tab.
fn read(said: &str) -> Blame {
    let mut blame = Blame::default();
    let mut known: HashMap<&str, Option<usize>> = HashMap::new();
    let mut lines = said.split('\n');
    while let Some(hash) = lines.next().and_then(|line| line.split(' ').next()).filter(|hash| hash.len() >= 40) {
        let first = !known.contains_key(hash);
        let mut commit = BlameCommit { hash: hash.into(), ..BlameCommit::default() };
        for line in lines.by_ref() {
            if line.starts_with('\t') {
                break;
            }
            match line.split_once(' ') {
                Some(("author", name)) => commit.author = name.into(),
                Some(("author-time", at)) => commit.at = at.parse().unwrap_or(0),
                Some(("summary", subject)) => commit.subject = subject.into(),
                _ => {}
            }
        }
        if first {
            // (all zeros: it is not committed)
            let at = hash.bytes().any(|c| c != b'0').then(|| {
                blame.commits.push(commit);
                blame.commits.len() - 1
            });
            known.insert(hash, at);
        }
        blame.lines.push(known[hash]);
    }
    blame
}

#[cfg(test)]
mod tests {
    use super::super::tests::Repo;
    use super::*;

    #[test]
    fn each_line_has_its_commit_as_the_text_is_now() {
        let repo = Repo::new();
        let file = repo.write("-src/a b.txt", "one\ntwo\nthree\n");
        repo.git(&["add", "-A"]);
        repo.git(&["commit", "-qm", "made"]);
        repo.write("-src/a b.txt", "one\nTWO\nthree\n");
        repo.git(&["commit", "-qam", "louder"]);
        let of = |text: &str| {
            let blame = blame(&file, text, &|| false).unwrap();
            (0..blame.lines.len()).map(|row| blame.at(row).map_or("mine", |commit| if commit.subject == "made" { "made" } else { "louder" })).collect::<Vec<_>>()
        };
        assert_eq!(of("one\nTWO\nthree\n"), ["made", "louder", "made"]);
        // what is typed and not saved is nobody's yet, and moves the rest along
        assert_eq!(of("new\none\nTWO\nthree\n"), ["mine", "made", "louder", "made"]);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "one\nTWO\nthree\n");
        let made = blame(&file, "one\n", &|| false).unwrap();
        let commit = made.at(0).unwrap();
        assert_eq!((&*commit.author, commit.hash.len(), commit.at > 0), ("A Test", 40, true));

        assert_eq!(blame(&repo.write("untracked", "x\n"), "x\n", &|| false), None);
        assert_eq!(blame(&repo.write(".env", "x\n"), "x\n", &|| false), None);
        assert_eq!(blame(&file, "one\n", &|| true), None, "nobody waits");
        repo.write(".gitattributes", "*.txt filter=shout\n");
        repo.git(&["config", "filter.shout.clean", "touch ran; cat"]);
        assert_eq!(blame(&file, "one\n", &|| false), None);
        assert!(!repo.path("ran").exists() && !repo.path("-src/ran").exists());
    }
}
