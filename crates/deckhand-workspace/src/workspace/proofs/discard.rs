//! A discard takes away what is the user's. Whatever happens in the middle of one, each text that a file had is where it was, or in the
//! last commit, or in the Trash, also one that came later; and what is left can be discarded again.

use std::{collections::BTreeSet, fs, os::unix::fs::symlink};

use deckhand_protocol::command::files::{ChangesDiscard, GitState};

use super::{
    changes::{Machine, is, lines},
    *,
};
use crate::engine::io::files::{Hitch, Left, NotDone};

/// What there is to discard: how it came to be, what the list calls it, and what is told before it goes.
struct Case {
    name: &'static str,
    path: &'static str,
    state: GitState,
    does: fn(&Machine),
    /// The text that was in the file: it goes into the Trash.
    trashed: Option<&'static str>,
}
const MINE: &str = "all mine\n";
const LINK: &str = "a link";
fn site(it: &Machine) -> std::path::PathBuf {
    it.root.join("w/site")
}
fn git(it: &Machine, args: &[&str]) {
    it.git("w/site", args);
}
const fn case(name: &'static str, path: &'static str, state: GitState, trashed: Option<&'static str>, does: fn(&Machine)) -> Case {
    Case { name, path, state, does, trashed }
}
const CASES: &[Case] = {
    use GitState::*;
    &[
        case("changed", "a.txt", Modified, Some(MINE), |it| it.put("a.txt", MINE)),
        case("staged in part", "a.txt", Modified, Some(MINE), |it| {
            it.put("a.txt", "staged\n");
            git(it, &["add", "a.txt"]);
            it.put("a.txt", MINE)
        }),
        case("deleted", "a.txt", Deleted, None, |it| fs::remove_file(site(it).join("a.txt")).unwrap()),
        case("deleted, and that is staged", "a.txt", Deleted, None, |it| git(it, &["rm", "-q", "a.txt"])),
        case("another kind of file", "a.txt", Modified, Some(LINK), |it| {
            fs::remove_file(site(it).join("a.txt")).unwrap();
            symlink("/nowhere", site(it).join("a.txt")).unwrap()
        }),
        case("new", "new *.txt", Untracked, Some(MINE), |it| it.put("new *.txt", MINE)),
        case("new and staged", "new.txt", Added, Some(MINE), |it| {
            it.put("new.txt", MINE);
            git(it, &["add", "new.txt"])
        }),
        case("new, staged and changed", "new.txt", Added, Some(MINE), |it| {
            it.put("new.txt", "staged\n");
            git(it, &["add", "new.txt"]);
            it.put("new.txt", MINE)
        }),
        case("meant to be added", "new.txt", Added, Some(MINE), |it| {
            it.put("new.txt", MINE);
            git(it, &["add", "-N", "new.txt"])
        }),
        case("meant to be added, and deleted", "new.txt", Deleted, None, |it| {
            it.put("new.txt", MINE);
            git(it, &["add", "-N", "new.txt"]);
            fs::remove_file(site(it).join("new.txt")).unwrap()
        }),
        case("new, staged and deleted", "new.txt", Added, None, |it| {
            it.put("new.txt", MINE);
            git(it, &["add", "new.txt"]);
            fs::remove_file(site(it).join("new.txt")).unwrap()
        }),
        case("renamed", "deep/b.txt", Renamed, Some("the committed one"), |it| {
            fs::create_dir(site(it).join("deep")).unwrap();
            git(it, &["mv", "a.txt", "deep/b.txt"])
        }),
        case("renamed and changed", "b.txt", Renamed, Some("line 1 is mine"), |it| {
            git(it, &["mv", "a.txt", "b.txt"]);
            it.put("b.txt", lines(&[(1, "mine")]))
        }),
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
        ChangesDiscard { tab, file: is(self.path, self.state), trash: self.needs_a_word().then_some(true) }
    }
    /// Git doesn't have it.
    fn needs_a_word(&self) -> bool {
        self.trashed.is_some() && self.state != GitState::Modified
    }
}
fn text_of(file: &std::path::Path) -> String {
    if file.is_symlink() { LINK.into() } else { fs::read_to_string(file).unwrap() }
}
fn in_trash(it: &Machine) -> Vec<String> {
    let trash = it.root.join(&HOME[1..]).join(".local/share/Trash/files");
    fs::read_dir(trash).into_iter().flatten().map(|file| text_of(&file.unwrap().path())).collect()
}
fn all_files(it: &Machine) -> BTreeSet<String> {
    let mut all = BTreeSet::new();
    let mut folders = vec![site(it)];
    while let Some(folder) = folders.pop() {
        for file in fs::read_dir(folder).unwrap().map(|it| it.unwrap()).filter(|it| it.file_name() != ".git") {
            if file.file_type().unwrap().is_dir() {
                folders.push(file.path())
            } else {
                all.insert(text_of(&file.path()));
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

/// Every so manieth step of a case, for as long as there are any. Each case begins with another one, so that they don't all leave out the
/// same.
fn some_steps(case: &Case, every: usize) -> impl Iterator<Item = usize> {
    let n = CASES.iter().position(|it| it.name == case.name).unwrap();
    (n % every..).step_by(every)
}

/// v1's `changes_discard…`, but that all goes into the Trash. Nobody but the user is asked, a no changes nothing, and what git can't
/// bring back needs a word of its own.
#[test]
fn a_discard_brings_back_what_was_committed_and_trashes_what_wasnt() {
    each_case(|case| {
        let mut it = case.machine();
        let tab = it.opens(None);
        let before = all_files(&it);
        if case.needs_a_word() {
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
    a_discard_breaks_off(9);
}
#[test]
#[ignore = "the same for long: at every step of every case"]
fn a_discard_that_breaks_off_anywhere_loses_nothing() {
    a_discard_breaks_off(1);
}
fn a_discard_breaks_off(every: usize) {
    let each = each_case(|case| {
        for after in some_steps(case, every) {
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

/// The user agreed to one text. Another one that is written meanwhile isn't that: it is kept, whenever it comes, and unless it came
/// after all was done, it is refused or in the Trash.
#[test]
fn what_changed_since_the_question_is_not_discarded() {
    something_changes_since_the_question(9);
}
#[test]
#[ignore = "the same for long: at every step of every case"]
fn what_changed_at_any_step_since_the_question_is_not_discarded() {
    something_changes_since_the_question(1);
}
fn something_changes_since_the_question(every: usize) {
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

        // At each step, in its place or where the old name comes back
        for path in [case.path, "a.txt"].into_iter().take(1 + usize::from(case.state == GitState::Renamed)) {
            for after in some_steps(case, every) {
                let mut it = case.machine();
                let tab = it.opens(None);
                let (steps, at) = (it.steps(), site(&it).join(path));
                it.asks_only(case.discard(tab));
                steps.meanwhile_in_all(after, move || {
                    fs::remove_file(&at).ok();
                    fs::write(&at, OTHER).ok();
                });
                let did = it.says_yes();
                if !steps.all_happened() {
                    assert!(after > 3 - usize::from(case.state == GitState::Untracked) && did.is_ok(), "{}: {after}", case.name);
                    break;
                }
                let (files, trash) = (all_files(&it), in_trash(&it));
                assert!(files.contains(OTHER) || did.is_err() && trash.iter().any(|text| text == OTHER), "{} at {after}: {files:?}, {trash:?}, {did:?}", case.name);
                let says_none = did.is_err_and(|why| why.message().contains("nothing is discarded") || why.message().contains("nothing is changed"));
                assert!(!says_none || trash.is_empty(), "{} at {after}: {trash:?}", case.name);
            }
        }
    });
}

/// Something else of it is staged between the question and the yes, and is nowhere but in the index. The file itself is as it was, so only
/// what git says of it tells that.
#[test]
fn what_was_staged_since_the_question_is_not_discarded() {
    const OTHER: &str = "staged meanwhile\n";
    let case = &CASES[0];
    let mut it = case.machine();
    let tab = it.opens(None);
    it.asks_only(case.discard(tab));
    fs::write(it.root.join("w/other"), OTHER).unwrap();
    let id = it.git("w/site", &["hash-object", "-w", "../other"]);
    it.git("w/site", &["update-index", "--cacheinfo", &format!("100644,{},{}", id.trim(), case.path)]);
    let before = all_files(&it);
    assert_eq!(it.says_yes().map_err(|why| why.code()), Err(ErrorCode::Stale));
    assert_eq!(it.git("w/site", &["show", &format!(":{}", case.path)]), OTHER);
    assert_eq!((all_files(&it), in_trash(&it)), (before, vec![]));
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

// ---- what a review found

fn named_case(name: &str) -> &'static Case {
    CASES.iter().find(|case| case.name == name).unwrap()
}

/// Nobody can tell it from the one that was agreed to, but it is in the Trash.
#[test]
fn another_text_with_the_same_size_and_time_is_not_agreed_to() {
    let case = named_case("changed");
    let mut it = case.machine();
    let tab = it.opens(None);
    let at = site(&it).join(case.path);
    let before = fs::metadata(&at).unwrap().modified().unwrap();
    it.asks_only(case.discard(tab));
    let other = "not mine\n";
    assert_eq!(other.len(), MINE.len());
    fs::write(&at, other).unwrap();
    fs::File::options().write(true).open(&at).unwrap().set_modified(before).unwrap();
    let did = it.says_yes();
    let there = [Vec::from_iter(all_files(&it)), in_trash(&it)].concat();
    assert!(there.iter().any(|text| text == other), "{did:?}, {there:?}");
}

/// Git can't write it back then.
#[test]
fn a_failed_checkout_conversion_leaves_the_users_whole_file() {
    let mut it = Machine::new(|it| {
        it.put(".gitattributes", "a.txt filter=reject\n");
        it.put("a.txt", lines(&[]));
        it.commits("first");
        git(it, &["config", "filter.reject.clean", "cat"]);
        git(it, &["config", "filter.reject.smudge", "false"]);
        git(it, &["config", "filter.reject.required", "true"]);
        it.put("a.txt", MINE);
    });
    let tab = it.opens(None);
    let did = it.does(ChangesDiscard { tab, file: is("a.txt", GitState::Modified), trash: None });
    assert!(did.is_err(), "{did:?}");
    let there = [Vec::from_iter(all_files(&it)), in_trash(&it)].concat();
    assert!(there.iter().any(|text| text == MINE), "{there:?}");
}

/// What the other one staged stays staged.
#[test]
fn another_git_stages_a_version_after_the_last_status() {
    let case = named_case("new, staged and changed");
    let mut it = case.machine();
    it.put("later", "only the other git staged this\n");
    let oid = it.git("w/site", &["hash-object", "-w", "later"]);
    fs::remove_file(site(&it).join("later")).unwrap();
    let tab = it.opens(None);
    let home = it.root.join(&HOME[1..]);
    let folder = site(&it);
    let entry = format!("100644,{},new.txt", oid.trim());
    let steps = it.steps();
    it.asks_only(case.discard(tab));
    steps.meanwhile(2, move || {
        super::real::git(&home, &folder, &["update-index", "--cacheinfo", &entry]);
    });
    let did = it.says_yes();
    assert!(steps.all_happened());
    let index = it.git("w/site", &["ls-files", "--stage", "--", "new.txt"]);
    assert!(index.contains(oid.trim()), "{did:?}: {index}");
}

/// A folder has the name of the committed file in the index.
#[test]
fn restoring_a_file_does_not_forget_an_absent_staged_child() {
    let mut it = Machine::new(|it| {
        it.put("p", "committed file\n");
        it.commits("first");
        fs::remove_file(site(it).join("p")).unwrap();
        it.put("p/child", MINE);
        git(it, &["add", "-A"]);
        fs::remove_dir_all(site(it).join("p")).unwrap();
    });
    let tab = it.opens(None);
    let child = |it: &Machine| it.git("w/site", &["ls-files", "--stage", "--", "p/child"]);
    let before = child(&it);
    assert!(!before.is_empty());
    let did = it.does(ChangesDiscard { tab, file: is("p", GitState::Deleted), trash: None });
    assert_eq!(child(&it), before, "{did:?}");
}

/// Without the path of the machine, for a browser.
#[test]
fn the_question_names_the_staged_loss_and_both_rename_names() {
    let mut it = Machine::new(|it| {
        it.put("old.txt", lines(&[]));
        it.commits("first");
        fs::create_dir(site(it).join("deep")).unwrap();
        git(it, &["mv", "old.txt", "deep/new.txt"]);
        it.put("deep/new.txt", lines(&[(1, "staged")]));
        git(it, &["add", "deep/new.txt"]);
        it.put("deep/new.txt", MINE);
        it.put("other/new.txt", "another file\n");
    });
    let tab = it.opens(None);
    let mut page = it.desk.browser();
    let question = it.asks(&mut page, ChangesDiscard { tab, file: is("deep/new.txt", GitState::Renamed), trash: Some(true) }, false).unwrap_err();
    assert_eq!(question.code(), ErrorCode::Declined);
    let words = question.message();
    assert!(words.contains("old.txt") && words.contains("deep/new.txt"), "{words}");
    assert!(words.contains("lost for good") && words.contains("Trash"), "{words}");
    assert!(!words.contains(it.root.to_str().unwrap()), "{words}");
}

/// Then nothing at all is done.
#[test]
fn when_there_is_no_trash_the_answer_accounts_for_the_index() {
    let case = named_case("new, staged and changed");
    let mut it = case.machine();
    let tab = it.opens(None);
    let trash = it.root.join(&HOME[1..]).join(".local/share/Trash");
    fs::create_dir_all(trash.parent().unwrap()).unwrap();
    fs::write(&trash, "not a folder").unwrap();
    let index = |it: &Machine| it.git("w/site", &["ls-files", "--stage", "--", "new.txt"]);
    let before = index(&it);
    assert!(!before.is_empty());
    let why = it.does(case.discard(tab)).unwrap_err();
    assert_eq!(fs::read_to_string(site(&it).join("new.txt")).unwrap(), MINE);
    assert!(index(&it) == before && why.message().contains("Trash"), "{why:?}");
    // It went, and only then was it seen that it is another one
    let left = Some(Left { at: it.at("Trash/new.txt"), id: None });
    let went = super::super::stage::not_trashed("new.txt", &NotDone { why: Hitch::Changed, left });
    assert!(went.code() == ErrorCode::Stale && went.message().contains("Trash/new.txt") && !went.message().contains("nothing is discarded"), "{went:?}");
}

/// Nor is that name told.
#[test]
fn browser_cannot_discard_rename_whose_old_name_is_outside_project() {
    let mut it = Machine::with_project("w/site/sub", |it| {
        it.put("above.txt", "outside\n");
        it.put("sub/x.txt", "x\n");
        it.commits("first");
        it.git("w/site", &["mv", "above.txt", "sub/moved.txt"]);
        it.put("above.txt", "someone else\n");
    });
    let tab = it.opens(None);
    let mut page = it.desk.browser();
    let err = it.asks(&mut page, ChangesDiscard { tab, file: is("moved.txt", GitState::Renamed), trash: Some(true) }, true).unwrap_err();
    assert_eq!(err.code(), ErrorCode::OutsideProject);
    assert!(!err.message().contains("above.txt"), "leaked outside name: {}", err.message());
}
