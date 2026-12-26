//! A discard takes away what is the user's. Whatever happens in the middle of one, each text is where it was, or in the last commit, or in
//! the Trash; what is lost is what the user agreed to; and what is left can be discarded again.

use std::{collections::BTreeSet, fs, os::unix::fs::symlink};

use deckhand_protocol::command::files::{ChangesDiscard, GitState};

use super::{
    changes::{Machine, is, lines},
    *,
};

/// What there is to discard: how it came to be, what the list calls it, and what is told before it goes.
struct Case {
    name: &'static str,
    path: &'static str,
    state: GitState,
    does: fn(&Machine),
    /// The text that has to go into the Trash, since the last commit doesn't have it.
    trashed: Option<&'static str>,
}
const MINE: &str = "all mine\n";
fn site(it: &Machine) -> std::path::PathBuf {
    it.root.join("w/site")
}
fn git(it: &Machine, args: &[&str]) {
    it.git("w/site", args);
}
const CASES: &[Case] = {
    use GitState::*;
    &[
        Case { name: "changed", path: "a.txt", state: Modified, does: |it| it.put("a.txt", MINE), trashed: None },
        Case {
            name: "staged in part",
            path: "a.txt",
            state: Modified,
            does: |it| {
                it.put("a.txt", "staged\n");
                git(it, &["add", "a.txt"]);
                it.put("a.txt", MINE)
            },
            trashed: None,
        },
        Case { name: "deleted", path: "a.txt", state: Deleted, does: |it| fs::remove_file(site(it).join("a.txt")).unwrap(), trashed: None },
        Case { name: "deleted, and that is staged", path: "a.txt", state: Deleted, does: |it| git(it, &["rm", "-q", "a.txt"]), trashed: None },
        Case {
            name: "another kind of file",
            path: "a.txt",
            state: Modified,
            does: |it| {
                fs::remove_file(site(it).join("a.txt")).unwrap();
                symlink("/nowhere", site(it).join("a.txt")).unwrap()
            },
            trashed: None,
        },
        Case { name: "new", path: "new *.txt", state: Untracked, does: |it| it.put("new *.txt", MINE), trashed: Some(MINE) },
        Case {
            name: "new and staged",
            path: "new.txt",
            state: Added,
            does: |it| {
                it.put("new.txt", MINE);
                git(it, &["add", "new.txt"])
            },
            trashed: Some(MINE),
        },
        Case {
            name: "new, staged and changed",
            path: "new.txt",
            state: Added,
            does: |it| {
                it.put("new.txt", "staged\n");
                git(it, &["add", "new.txt"]);
                it.put("new.txt", MINE)
            },
            trashed: Some(MINE),
        },
        Case {
            name: "meant to be added",
            path: "new.txt",
            state: Added,
            does: |it| {
                it.put("new.txt", MINE);
                git(it, &["add", "-N", "new.txt"])
            },
            trashed: Some(MINE),
        },
        Case {
            name: "new, staged and deleted",
            path: "new.txt",
            state: Added,
            does: |it| {
                it.put("new.txt", MINE);
                git(it, &["add", "new.txt"]);
                fs::remove_file(site(it).join("new.txt")).unwrap()
            },
            trashed: None,
        },
        Case {
            name: "renamed",
            path: "deep/b.txt",
            state: Renamed,
            does: |it| {
                fs::create_dir(site(it).join("deep")).unwrap();
                git(it, &["mv", "a.txt", "deep/b.txt"])
            },
            trashed: Some("the committed one"),
        },
        Case {
            name: "renamed and changed",
            path: "b.txt",
            state: Renamed,
            does: |it| {
                git(it, &["mv", "a.txt", "b.txt"]);
                it.put("b.txt", lines(&[(1, "mine")]))
            },
            trashed: Some("line 1 is mine"),
        },
    ]
};
impl Case {
    fn machine(&self) -> Machine {
        Machine::new(|it| {
            it.put("a.txt", lines(&[]));
            it.put("other.txt", "other\n");
            it.commits("first");
            // (what else there is stays as it is, staged and not)
            it.put("other.txt", "staged of the other\n");
            git(it, &["add", "other.txt"]);
            it.put("other.txt", "the other\n");
            (self.does)(it);
        })
    }
    fn trashed(&self) -> Option<String> {
        Some(match self.trashed? {
            "the committed one" => lines(&[]),
            "line 1 is mine" => lines(&[(1, "mine")]),
            text => text.into(),
        })
    }
    fn discard(&self, tab: TabId) -> ChangesDiscard {
        ChangesDiscard { tab, file: is(self.path, self.state), trash: self.trashed.is_some().then_some(true) }
    }
}
fn in_trash(it: &Machine) -> Vec<String> {
    let trash = it.root.join(&HOME[1..]).join(".local/share/Trash/files");
    fs::read_dir(trash).into_iter().flatten().map(|file| fs::read_to_string(file.unwrap().path()).unwrap()).collect()
}
fn all_files(it: &Machine) -> BTreeSet<String> {
    let mut all = BTreeSet::new();
    let mut folders = vec![site(it)];
    while let Some(folder) = folders.pop() {
        for file in fs::read_dir(folder).unwrap().map(|it| it.unwrap()).filter(|it| it.file_name() != ".git") {
            if file.file_type().unwrap().is_dir() {
                folders.push(file.path())
            } else {
                all.insert(fs::read_to_string(file.path()).unwrap_or_else(|_| "a link".into()));
            }
        }
    }
    all
}
/// All is as the last commit has it but the other file, and that is as it was.
fn is_all_back(it: &Machine, case: &Case) {
    let name = case.name;
    assert_eq!(it.git("w/site", &["status", "--porcelain"]), "MM other.txt\n", "{name}");
    assert_eq!(fs::read_to_string(site(it).join("a.txt")).unwrap(), lines(&[]), "{name}");
    assert_eq!((it.git("w/site", &["show", ":other.txt"]).as_str(), fs::read_to_string(site(it).join("other.txt")).unwrap().as_str()), ("staged of the other\n", "the other\n"), "{name}");
    assert_eq!(in_trash(it), Vec::from_iter(case.trashed()), "{name}: in the Trash");
}

/// Beside each other: each has a machine of its own.
fn each_case<T: Send>(does: impl Fn(&Case) -> T + Sync) -> Vec<T> {
    std::thread::scope(|scope| {
        let all: Vec<_> = CASES.iter().map(|case| scope.spawn(|| does(case))).collect();
        all.into_iter().map(|it| it.join().unwrap_or_else(|why| std::panic::resume_unwind(why))).collect()
    })
}

/// v1's `changes_discard…`. Nobody but the user is asked, a no changes nothing, and what git can't bring back needs a word of its own.
#[test]
fn a_discard_brings_back_what_was_committed_and_trashes_what_wasnt() {
    each_case(|case| {
        let mut it = case.machine();
        let tab = it.opens(None);
        let before = all_files(&it);
        if case.trashed.is_some() {
            assert_eq!(it.does(ChangesDiscard { trash: None, ..case.discard(tab) }).unwrap_err().code(), ErrorCode::NotNow, "{}", case.name);
        }
        let mut page = it.desk.browser();
        let question = it.asks(&mut page, case.discard(tab), false).unwrap_err();
        assert_eq!(question.code(), ErrorCode::Declined, "{}: {question:?}", case.name);
        assert_eq!(question.message().contains("Trash"), case.trashed.is_some(), "{}: {question:?}", case.name);
        assert!(question.message().contains(case.path.rsplit('/').next().unwrap()) && !question.message().contains(it.root.to_str().unwrap()), "{question:?}");
        assert_eq!((all_files(&it), in_trash(&it)), (before, vec![]), "{}", case.name);

        it.does(case.discard(tab)).unwrap_or_else(|why| panic!("{}: {why:?}", case.name));
        is_all_back(&it, case);
        assert_eq!(it.rows(tab), ["Modified other.txt staged in part +1 -1"], "{}", case.name);
    });
}

/// The core is killed at each step of it. What the next one lists is discarded again, until all is as it would have been.
#[test]
fn a_discard_that_breaks_off_loses_nothing_and_can_be_finished() {
    let each = each_case(|case| {
        for after in 0.. {
            let mut it = case.machine();
            let tab = it.opens(None);
            let (cores, mine) = (it.desk.cores(), case.trashed());
            let steps = it.steps();
            it.agrees(case.discard(tab));
            steps.dies_in_all(after);
            it.desk.works("Discards");
            steps.forget();
            if it.desk.cores() == cores {
                assert!(after > 1, "{}: it has steps", case.name);
                it.works();
                is_all_back(&it, case);
                return after;
            }
            let there = [Vec::from_iter(all_files(&it)), in_trash(&it)].concat();
            assert!(mine.as_ref().is_none_or(|mine| there.contains(mine)), "{} is lost after {after}: {there:?}", case.name);
            assert_eq!(it.git("w/site", &["show", ":other.txt"]), "staged of the other\n");

            it.is_there_again();
            for _ in 0..3 {
                let left = it.list(tab).files.into_iter().find(|row| row.file.path != "other.txt");
                let Some(row) = left else { break };
                it.does(ChangesDiscard { tab, file: row.file, trash: Some(true) }).unwrap_or_else(|why| panic!("{} after {after}: {why:?}", case.name));
            }
            // (a rename whose old name is back is a new file with the same text, and that is in the Trash, too)
            is_all_back(&it, case);
        }
        unreachable!()
    });
    assert!(each.iter().sum::<usize>() > CASES.len() * 3, "{each:?}");
}

/// The user agreed to lose one text. Another one that is written meanwhile isn't that: up to git's own work it is refused, and what goes
/// into the Trash is refused until the very end.
#[test]
fn what_changed_since_the_question_is_not_discarded() {
    const OTHER: &str = "written meanwhile\n";
    each_case(|case| {
        // Before the answer
        let mut it = case.machine();
        let tab = it.opens(None);
        it.asks_only(case.discard(tab));
        fs::remove_file(site(&it).join(case.path)).ok();
        it.put(case.path, OTHER);
        assert_eq!(it.says_yes().unwrap_err().code(), ErrorCode::Stale, "{}", case.name);
        assert!(all_files(&it).contains(OTHER) && in_trash(&it).is_empty(), "{}", case.name);

        // At each step
        for after in 0.. {
            let mut it = case.machine();
            let tab = it.opens(None);
            let (steps, at) = (it.steps(), site(&it).join(case.path));
            it.asks_only(case.discard(tab));
            steps.meanwhile(after, move || {
                fs::remove_file(&at).ok();
                fs::write(&at, OTHER).ok();
            });
            let did = it.says_yes();
            if !steps.all_happened() {
                assert!(after > 0 && did.is_ok(), "{}", case.name);
                break;
            }
            // (git writes over what was written in the moment between the last look and its own)
            let all = [Vec::from_iter(all_files(&it)), in_trash(&it)].concat();
            assert!(case.trashed.is_none() || all.iter().any(|text| text == OTHER), "{} at {after}: {all:?}, {did:?}", case.name);
            assert!(case.trashed.is_none() || did.is_err() || all_files(&it).contains(OTHER), "{} at {after}: {did:?}", case.name);
        }
    });
}

/// Where git would have to take something else out of its way, nothing is done.
#[test]
fn nothing_else_goes_with_a_discard() {
    let mut it = Machine::new(|it| {
        it.put("was/a.txt", "a\n");
        it.put("old.txt", lines(&[]));
        it.commits("first");
        fs::remove_dir_all(site(it).join("was")).unwrap();
        it.put("was", MINE);
        git(it, &["mv", "old.txt", "renamed.txt"]);
        it.put("old.txt", MINE);
    });
    let tab = it.opens(None);
    let before = all_files(&it);
    for (path, state) in [("was/a.txt", GitState::Deleted), ("renamed.txt", GitState::Renamed)] {
        let did = it.does(ChangesDiscard { tab, file: is(path, state), trash: Some(true) });
        assert_eq!(did.unwrap_err().code(), ErrorCode::AlreadyExists, "{path}");
        assert_eq!(all_files(&it), before);
    }
}
