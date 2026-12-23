//! Who changed each line of a text last. It runs git and waits for it: never on the window's thread.

use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::path::Path;
use std::time::Duration;

use deckhand_editor::blame::{Blame, BlameCommit};

use super::log::Hides;
use super::run::{Failed, Git};
use super::{filter, place};

const TIMEOUT: Duration = Duration::from_secs(30);
const SAID_MAX: usize = 32 << 20;

/// Of the file at `path` as `text` has it, saved or not; or why there is none. `hides`: as for a commit's diff.
pub fn blame(path: &Path, text: &str, hides: Hides, stop: &dyn Fn() -> bool) -> Result<Blame, String> {
    const SECRET: &str = "This file may hold credentials: who wrote it is not shown";
    if hides(path) {
        return Err(SECRET.into());
    }
    let (folder, name) = place(path).ok_or("The file's folder is gone")?;
    // (git would run it on the text)
    match filter(&folder, &name) {
        Ok(None) => {}
        Ok(Some(filter)) => return Err(format!("The Git {filter} changes this file as it is committed: its lines cannot be told")),
        Err(why) => return Err(format!("Whether a Git filter changes this file cannot be told. {why}")),
    }
    let mut at = OsString::from("./");
    at.push(&name);
    let args: [&OsStr; 7] = ["blame".as_ref(), "--porcelain".as_ref(), "--no-textconv".as_ref(), "--contents".as_ref(), "-".as_ref(), "--".as_ref(), &at];
    let said = match Git::looks(&folder).with("core.quotePath", "false").within(TIMEOUT).until(stop).reads(text).run(&args, SAID_MAX) {
        Err(Failed::Exit(why)) if why.contains("no such path") || why.contains("no such ref: HEAD") => return Err("Git has no commits of this file".into()),
        Err(Failed::Exit(why)) if why.contains("not a git repository") => return Err("This file is not in a Git repository".into()),
        said => said.map_err(|why| why.to_string())?,
    };
    let blame = read(&String::from_utf8_lossy(&said));
    // (a line may be from the time when the file had another name)
    let top = super::repo::top(&folder, stop)?;
    if blame.commits.iter().filter_map(|commit| commit.path.as_ref()).any(|name| hides(&top.join(name))) {
        return Err(SECRET.into());
    }
    Ok(blame)
}

/// `--porcelain`: `<hash> <line then> <line now> [<how many>]`, what is known of a commit the first time it
/// comes, and the line itself behind a tab. `filename` comes again when a commit has lines from two files.
fn read(said: &str) -> Blame {
    let mut blame = Blame::default();
    // by hash: its place in `commits`, for each name the file had in it
    let mut known: HashMap<&str, usize> = HashMap::new();
    let mut lines = said.split('\n');
    while let Some(hash) = lines.next().and_then(|line| line.split(' ').next()).filter(|hash| hash.len() >= 40) {
        let mut commit = known.get(hash).map_or_else(|| BlameCommit { hash: hash.into(), ..BlameCommit::default() }, |at| blame.commits[*at].clone());
        for line in lines.by_ref() {
            if line.starts_with('\t') {
                break;
            }
            match line.split_once(' ') {
                Some(("author", name)) => commit.author = name.into(),
                Some(("author-time", at)) => commit.at = at.parse().unwrap_or(0),
                Some(("summary", subject)) => commit.subject = subject.into(),
                // (one between quotes has letters that are written otherwise: the name it has now does)
                Some(("filename", name)) => commit.path = Some(name.to_owned()).filter(|name| !name.starts_with('"')),
                _ => {}
            }
        }
        // (all zeros: it is not committed)
        blame.lines.push(hash.bytes().any(|c| c != b'0').then(|| match known.get(hash).filter(|at| blame.commits[**at] == commit) {
            Some(at) => *at,
            None => {
                blame.commits.push(commit);
                known.insert(hash, blame.commits.len() - 1);
                blame.commits.len() - 1
            }
        }));
    }
    blame
}

#[cfg(test)]
mod tests {
    use super::super::tests::Repo;
    use super::*;

    const HIDES: Hides<'static> = &|path| deckhand_find::is_secret_name(path);

    #[test]
    fn each_line_has_its_commit_as_the_text_is_now() {
        let repo = Repo::new();
        let file = repo.write("-src/a b.txt", "one\ntwo\nthree\n");
        repo.git(&["add", "-A"]);
        repo.git(&["commit", "-qm", "made"]);
        repo.write("-src/a b.txt", "one\nTWO\nthree\n");
        repo.git(&["commit", "-qam", "louder"]);
        let of = |text: &str| {
            let blame = blame(&file, text, HIDES, &|| false).unwrap();
            (0..blame.lines.len()).map(|row| blame.at(row).map_or("mine", |commit| if commit.subject == "made" { "made" } else { "louder" })).collect::<Vec<_>>()
        };
        assert_eq!(of("one\nTWO\nthree\n"), ["made", "louder", "made"]);
        // what is typed and not saved is nobody's yet, and moves the rest along
        assert_eq!(of("new\none\nTWO\nthree\n"), ["mine", "made", "louder", "made"]);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "one\nTWO\nthree\n");
        let made = blame(&file, "one\n", HIDES, &|| false).unwrap();
        let commit = made.at(0).unwrap();
        assert_eq!((&*commit.author, commit.hash.len(), commit.at > 0), ("A Test", 40, true));

        assert_eq!(blame(&repo.write("untracked", "x\n"), "x\n", HIDES, &|| false), Err("Git has no commits of this file".into()));
        assert!(blame(&repo.write(".env", "x\n"), "x\n", HIDES, &|| false).unwrap_err().contains("credentials"));
        assert_eq!(blame(&file, "one\n", HIDES, &|| true), Err("Stopped".into()), "nobody waits");
        repo.write(".gitattributes", "*.txt filter=shout\n");
        repo.git(&["config", "filter.shout.clean", "touch ran; cat"]);
        assert!(blame(&file, "one\n", HIDES, &|| false).unwrap_err().contains("filter “shout”"));
        assert!(!repo.path("ran").exists() && !repo.path("-src/ran").exists());
    }
    // git says it by the name the file had then, once for each name.
    #[test]
    fn a_line_has_the_name_the_file_had_then() {
        let repo = Repo::new();
        repo.write("old é.rs", "one\ntwo\nthree\n");
        repo.write("b.rs", "four\nfive\nsix\n");
        repo.git(&["add", "-A"]);
        repo.git(&["commit", "-qm", "made"]);
        repo.git(&["mv", "old é.rs", "new.rs"]);
        repo.write("new.rs", "one\ntwo\nthree\nmore\n");
        repo.git(&["commit", "-qam", "renamed"]);
        let of = |hides: Hides| blame(&repo.path("new.rs"), "one\ntwo\nthree\nmore\n", hides, &|| false);
        let said = of(HIDES).unwrap();
        let names: Vec<_> = (0..4).map(|row| said.at(row).unwrap().path.as_deref().unwrap()).collect();
        assert_eq!((names, said.commits.len()), (vec!["old é.rs", "old é.rs", "old é.rs", "new.rs"], 2));
        // it was a credential file then
        assert!(of(&|path| path.ends_with("old é.rs")).unwrap_err().contains("credentials"));
        // a commit of two names, in turn
        let text = |hash: &str, name: &str| format!("{hash} 1 1 1\nauthor A\nfilename {name}\n\tx\n");
        let hash = "a".repeat(40);
        let both = read(&(text(&hash, "x") + &format!("{hash} 2 2 1\nfilename y\n\tx\n{hash} 3 3 1\nfilename y\n\tx\n")));
        assert_eq!((0..3).map(|row| both.at(row).unwrap().path.as_deref().unwrap()).collect::<Vec<_>>(), ["x", "y", "y"]);
    }

    // In a place where nothing is shown, whatever its name.
    #[test]
    fn the_whole_guard_is_asked_and_not_the_name_alone() {
        let repo = Repo::new();
        let file = repo.write("keys/config", "one\n");
        repo.commit();
        let place = repo.path("keys");
        assert!(blame(&file, "one\n", &|path| path.starts_with(&place), &|| false).unwrap_err().contains("credentials"));
    }
}
