//! The memory's index: a chat goes in by steps, and everybody finds in it what they may see, and nothing more.

use deckhand_files::{
    sqlite::memory::{Chat, ChatRef, Filter, Index, Listed, Own, Owner, Root, Sees, SignIn, SoFar, Stamp, Step, Those, What},
    sqlite::query::QueryLimits,
    transcript::{Harness, Piece, Said},
};
use proptest::prelude::*;
use std::time::Duration;

const DAY: i64 = 86_400;
const NANOS: i64 = 1_000_000_000;
const LIMITS: QueryLimits = QueryLimits { sql_bytes: 4096, value_bytes: 8192, columns: 32, depth: 24, selects: 4, steps: 500_000, rows: 1000, bytes: 1 << 20, memory: 64 << 20 };

fn sign_in(harness: Harness, account: &str) -> SignIn {
    SignIn { harness, folder: Some(account.to_owned()).filter(|it| !it.is_empty()) }
}
fn root(harness: Harness, account: &str) -> Root {
    Root { sign_in: sign_in(harness, account), folder: format!("{account}/{}", harness.name()) }
}
fn file(root: &Root, conversation: &str, written: i64) -> Listed {
    let path = format!("{}/{conversation}.jsonl", root.folder);
    // (the inode follows from the path, so that no two have the same)
    let id = path.bytes().fold(7u64, |id, byte| id.wrapping_mul(31).wrapping_add(byte.into())) >> 1;
    Listed { path, stamp: Stamp { disk: 1, file: id, size: 100, written: written * NANOS }, conversation: conversation.into(), parent: None }
}
fn chat(conversation: &str, owner: Option<Owner>, ended: i64) -> Chat {
    Chat {
        conversation: conversation.into(),
        owner,
        title: Some(format!("title {conversation}")),
        model: "anthropic/Opus-4".into(),
        role: String::new(),
        parent: None,
        started: ended - 5,
        ended,
        turns: 2,
        failed_calls: 0,
    }
}
fn piece(what: Said, turn: u32, at: i64, text: &str) -> Piece {
    Piece { what, turn, at, text: text.into(), is_open: false }
}
fn project(name: &str) -> Owner {
    Owner::Project(format!("/{name}"))
}
/// All of it in one step.
fn whole(id: i64, chat: Chat, pieces: Vec<Piece>) -> Step {
    let so_far = Some(SoFar { size: 100, written: chat.ended * NANOS, at: 100, before: vec![0; 64], reader: "{}".into() });
    Step { id, so_far, is_end: true, begins: true, same: vec![], chat, pieces }
}
/// Takes in whatever is behind, as `with` has it.
fn takes_all(index: &mut Index, since: i64, mut with: impl FnMut(&str, &Root) -> (Chat, Vec<Piece>)) {
    while let Some(behind) = index.next(since).unwrap() {
        let (chat, pieces) = with(&behind.is.conversation, &behind.root);
        index.take_in(&whole(behind.id, chat, pieces)).unwrap();
        index.check().unwrap();
    }
}
/// Whatever is behind has the same chat as this one.
fn follow(index: &mut Index, leads: i64) {
    while let Some(behind) = index.next(0).unwrap() {
        index.pass_over(behind.id, Some(leads)).unwrap();
        index.check().unwrap();
    }
}
fn found(index: &Index, sees: &Sees, words: &[&str], filter: &Filter) -> Vec<(String, u32)> {
    index.search(sees, words, filter, 0, 100).unwrap().into_iter().map(|hit| (hit.chat.unwrap().conversation, hit.turn)).collect()
}
fn listed(index: &Index, sees: &Sees, filter: &Filter) -> Vec<String> {
    index.chats(sees, filter, 0, 100).unwrap().into_iter().map(|chat| chat.conversation).collect()
}

#[test]
fn a_chat_is_found_by_its_words_and_opened_by_any_name_it_had() {
    let mut index = Index::in_memory();
    let pi = root(Harness::Pi, "");
    index.listed(&pi, &[file(&pi, "one", 10), file(&pi, "two", 20)], true).unwrap();
    // the newest first
    assert_eq!(index.next(0).unwrap().unwrap().is.conversation, "two");
    takes_all(&mut index, 0, |name, _| {
        let pieces = vec![piece(Said::ByUser, 1, 10, "why does ranking fail"), piece(Said::Call, 1, 11, "bash: cargo test ranked"), piece(Said::ByAgent, 2, 12, name)];
        (chat(name, Some(project("p")), if name == "one" { 10 } else { 20 }), pieces)
    });
    let sees = Sees::everything();
    let progress = index.progress().unwrap();
    assert_eq!((progress.read, progress.all), (200, 200));
    // one hit of each chat, also by its title, its stem and in any case; and what is in nothing
    assert_eq!(found(&index, &sees, &["Rank"], &Filter::default()).len(), 2);
    assert_eq!(found(&index, &sees, &["two", "nothing"], &Filter::default())[0].0, "two");
    assert_eq!(index.nowhere(&sees, &["rank", "nothing", "\"", "title"]).unwrap(), ["nothing", "\""]);
    assert_eq!(found(&index, &sees, &[], &Filter::default()), []);
    // what a query means to SQLite is only a word here
    for words in ["ranking NOT fail", "*", "body : x", "NEAR(a b)", "a\0b", "\"\""] {
        index.search(&sees, &[words], &Filter::default(), 0, 5).unwrap();
    }
    let hit = &index.search(&sees, &["cargo"], &Filter::default(), 0, 5).unwrap()[0];
    assert_eq!((hit.what, hit.owner.clone(), &*hit.text, hit.title.is_some()), (What::Call, Some(project("p")), "bash: cargo test ranked", true));
    // pages
    let page = |skip| index.search(&sees, &["rank"], &Filter::default(), skip, 1).unwrap().into_iter().map(|hit| hit.chat.unwrap().conversation).collect::<Vec<_>>();
    assert!(page(0) != page(1) && page(1).len() == 1 && page(2).is_empty());
    assert_eq!(listed(&index, &sees, &Filter::default()), ["two", "one"]);
    // by its name, and by what v1 called it: the first 16 digits of the SHA-256 of `/pi/one.jsonl`
    let files = |chat: &ChatRef| index.files_of(&sees, chat).unwrap().into_iter().map(|(_, file)| file.path).collect::<Vec<_>>();
    assert_eq!(files(&ChatRef::Named { harness: Harness::Pi, conversation: "one".into() }), ["/pi/one.jsonl"]);
    assert_eq!(files(&ChatRef::V1("77c55bf5bd7042ab".into())), files(&ChatRef::Named { harness: Harness::Pi, conversation: "one".into() }));
}

#[test]
fn two_accounts_with_one_name_for_two_chats_never_see_each_others() {
    let mut index = Index::in_memory();
    let (a, b) = (root(Harness::Claude, "/a"), root(Harness::Claude, "/b"));
    let list = |index: &mut Index| [&a, &b].map(|root| index.listed(root, &[file(root, "same", 10)], true).unwrap());
    let with = |_: &str, root: &Root| {
        let account = root.sign_in.folder.as_deref().unwrap();
        (chat("same", Some(project("p")), 10), vec![piece(Said::ByUser, 1, 10, &format!("word only {}", &account[1..]))])
    };
    let sees = |account: &str| Sees { sign_ins: Those::These(vec![sign_in(Harness::Claude, account)]), ..Sees::everything() };
    let looks = |index: &Index| {
        for (account, own, other) in [("/a", "a", "b"), ("/b", "b", "a")] {
            let texts: Vec<_> = index.search(&sees(account), &["word"], &Filter::default(), 0, 9).unwrap().into_iter().map(|hit| hit.text).collect();
            assert_eq!(texts, [format!("word only {own}")]);
            assert_eq!(index.nowhere(&sees(account), &[other]).unwrap(), [other]);
            assert_eq!(index.files_of(&sees(account), &ChatRef::Named { harness: Harness::Claude, conversation: "same".into() }).unwrap().len(), 1);
        }
        assert_eq!(found(index, &Sees::everything(), &["word"], &Filter::default()).len(), 2);
    };
    list(&mut index);
    takes_all(&mut index, 0, with);
    looks(&index);
    // also after it was built again
    index.begin_again().unwrap();
    assert_eq!(found(&index, &Sees::everything(), &["word"], &Filter::default()), []);
    list(&mut index);
    takes_all(&mut index, 0, with);
    looks(&index);
}

#[test]
fn a_chat_in_three_places_is_there_once_and_keeps_its_project() {
    let mut index = Index::in_memory();
    let (a, b) = (root(Harness::Claude, "/a"), root(Harness::Claude, "/b"));
    let mut twice = [file(&a, "one", 10), file(&a, "copy", 10)];
    twice[1].conversation = "one".into();
    index.listed(&a, &twice, true).unwrap();
    index.listed(&b, &[file(&b, "one", 10)], true).unwrap();
    let first = index.next(0).unwrap().unwrap();
    let same: Vec<i64> = first.others.iter().map(|it| it.id).collect();
    assert_eq!(same.len(), 2);
    let step = |id, same, owner| Step { same, ..whole(id, chat("one", owner, 10), vec![piece(Said::ByUser, 1, 10, "word")]) };
    index.take_in(&step(first.id, same, Some(project("p")))).unwrap();
    index.check().unwrap();
    // the others have it once somebody has looked at them, too
    let sees_of = |account: &str| Sees { sign_ins: Those::These(vec![sign_in(Harness::Claude, account)]), ..Sees::everything() };
    assert_eq!(["/a", "/b"].iter().filter(|account| !listed(&index, &sees_of(account), &Filter::default()).is_empty()).count(), 1);
    follow(&mut index, first.id);
    assert_eq!((index.next(0).unwrap(), found(&index, &Sees::everything(), &["word"], &Filter::default()).len()), (None, 1));
    for account in ["/a", "/b"] {
        let sees = Sees { sign_ins: Those::These(vec![sign_in(Harness::Claude, account)]), ..Sees::everything() };
        assert_eq!(listed(&index, &sees, &Filter::default()), ["one"], "{account}");
    }
    // The file that was read goes, and another one takes its place. Its worktree is gone, too, and nobody can say any more whose it is.
    let left: Vec<Listed> = twice.iter().filter(|it| it.path != first.is.path).cloned().collect();
    index.listed(&a, &left, true).unwrap();
    assert_eq!(found(&index, &Sees::everything(), &["word"], &Filter::default()), []);
    let next = index.next(0).unwrap().unwrap();
    let same = next.others.iter().map(|it| it.id).collect();
    index.take_in(&step(next.id, same, None)).unwrap();
    follow(&mut index, next.id);
    let hits = index.search(&Sees::everything(), &["word"], &Filter::default(), 0, 9).unwrap();
    assert_eq!((hits.len(), &hits[0].owner), (1, &Some(project("p"))));
    // The user's agents no longer have an account in one of the folders. Whichever file is read then, it is the same chat.
    index.roots(std::slice::from_ref(&a)).unwrap();
    takes_all(&mut index, 0, |_, _| (chat("one", None, 10), vec![piece(Said::ByUser, 1, 10, "word")]));
    let sees = |account: &str| Sees { sign_ins: Those::These(vec![sign_in(Harness::Claude, account)]), ..Sees::everything() };
    assert_eq!(["/a", "/b"].map(|account| listed(&index, &sees(account), &Filter::default()).len()), [1, 0]);
    assert_eq!(index.chats(&sees("/a"), &Filter::default(), 0, 9).unwrap()[0].owner, Some(project("p")));
}

/// The newest file is looked at first, and that isn't always the one that is read.
#[test]
fn an_account_that_was_looked_at_before_the_chat_was_read_knows_whose_it_is() {
    let mut index = Index::in_memory();
    let (a, b) = (root(Harness::Claude, "/a"), root(Harness::Claude, "/b"));
    index.listed(&a, &[file(&a, "one", 10)], true).unwrap();
    index.listed(&b, &[file(&b, "one", 20)], true).unwrap();
    let (newest, leads) = (index.next(0).unwrap().unwrap(), index.next(0).unwrap().unwrap().others[0].id);
    index.pass_over(newest.id, Some(leads)).unwrap();
    assert_eq!(index.next(0).unwrap().unwrap().id, leads);
    index.take_in(&Step { same: vec![newest.id], ..whole(leads, chat("one", Some(project("p")), 10), vec![]) }).unwrap();
    // the account whose file was read goes, and its worktree
    index.roots(std::slice::from_ref(&b)).unwrap();
    takes_all(&mut index, 0, |name, _| (chat(name, None, 10), vec![]));
    assert_eq!(index.chats(&Sees::everything(), &Filter::default(), 0, 9).unwrap()[0].owner, Some(project("p")));
}

#[test]
fn whose_a_chat_is_can_be_said_at_a_later_step_and_holds_for_all_of_it() {
    let mut index = Index::in_memory();
    let pi = root(Harness::Pi, "");
    index.listed(&pi, &[file(&pi, "one", 10)], true).unwrap();
    let id = index.next(0).unwrap().unwrap().id;
    index.take_in(&Step { is_end: false, ..whole(id, chat("one", None, 10), vec![piece(Said::ByUser, 1, 10, "early")]) }).unwrap();
    let theirs = Sees { speech: Those::These(vec![project("p")]), ..Sees::everything() };
    let finds = |index: &Index| ["early", "late"].map(|word| found(index, &theirs, &[word], &Filter::default()).len());
    assert_eq!(finds(&index), [0, 0]);
    index.take_in(&Step { begins: false, ..whole(id, chat("one", Some(project("p")), 10), vec![piece(Said::ByUser, 2, 10, "late")]) }).unwrap();
    index.check().unwrap();
    assert_eq!(finds(&index), [1, 1]);
}

/// What a list doesn't have is only gone if the list has all.
#[test]
fn a_cut_list_takes_nothing_away() {
    let mut index = Index::in_memory();
    let pi = root(Harness::Pi, "");
    let both = [file(&pi, "one", 10), file(&pi, "two", 20)];
    index.listed(&pi, &both, true).unwrap();
    let with = |name: &str, _: &Root| (chat(name, None, 10), vec![piece(Said::ByUser, 1, 10, "word")]);
    takes_all(&mut index, 0, with);
    index.listed(&pi, &both[..1], false).unwrap();
    assert_eq!((listed(&index, &Sees::everything(), &Filter::default()).len(), index.next(0).unwrap()), (2, None));
    index.listed(&pi, &both[..1], true).unwrap();
    index.check().unwrap();
    assert_eq!(listed(&index, &Sees::everything(), &Filter::default()), ["one"]);
    // of no known project: only who sees everything finds it, and the store takes it over once somebody can say
    let some = Sees { speech: Those::These(vec![project("p"), Owner::Everyone]), ..Sees::everything() };
    assert_eq!(listed(&index, &some, &Filter::default()), [""; 0]);
    let grown = Listed { stamp: Stamp { size: 200, ..both[0].stamp }, ..both[0].clone() };
    index.listed(&pi, &[grown], true).unwrap();
    takes_all(&mut index, 0, |name, _| (chat(name, Some(project("p")), 10), vec![]));
    assert_eq!(listed(&index, &some, &Filter::default()), ["one"]);
}

#[test]
fn what_is_too_old_goes_and_comes_back_when_the_user_keeps_more() {
    let mut index = Index::in_memory();
    let pi = root(Harness::Pi, "");
    index.listed(&pi, &[file(&pi, "old", DAY), file(&pi, "new", 9 * DAY)], true).unwrap();
    let pass = |index: &mut Index, since: i64| {
        let mut read = vec![];
        while index.keep_since(since).unwrap() {}
        while let Some(behind) = index.next(since).unwrap() {
            let name = behind.is.conversation.clone();
            let step = whole(behind.id, chat(&name, None, behind.is.stamp.written / NANOS), vec![piece(Said::ByUser, 1, 10, "word")]);
            index.take_in(&if behind.whole { step } else { Step { so_far: None, pieces: vec![], ..step } }).unwrap();
            index.check().unwrap();
            read.push(name);
        }
        (
            read,
            found(index, &Sees::everything(), &["word"], &Filter::default()).len(),
            found(index, &Sees::everything(), &["title"], &Filter::default()).len(),
            listed(index, &Sees::everything(), &Filter::default()).len(),
        )
    };
    let read = |names: &[&str]| names.iter().map(|it| (*it).to_owned()).collect::<Vec<_>>();
    // its title is found, and it is on the list
    assert_eq!(pass(&mut index, 5 * DAY), (read(&["new", "old"]), 1, 2, 2));
    assert_eq!(pass(&mut index, 5 * DAY), (read(&[]), 1, 2, 2));
    assert_eq!(pass(&mut index, 0), (read(&["old"]), 2, 2, 2));
    assert_eq!(pass(&mut index, 20 * DAY), (read(&[]), 0, 2, 2));
    assert_eq!(pass(&mut index, 5 * DAY), (read(&["new"]), 1, 2, 2));
}

#[test]
fn a_helper_hangs_below_the_chat_that_started_it() {
    let mut index = Index::in_memory();
    let pi = root(Harness::Pi, "");
    index.listed(&pi, &[file(&pi, "one", 10), file(&pi, "run", 20)], true).unwrap();
    takes_all(&mut index, 0, |name, _| {
        let parent = (name == "run").then(|| "one".to_owned());
        (Chat { parent, role: "worker".into(), ..chat(name, None, 10) }, vec![])
    });
    let sees = Sees::everything();
    assert_eq!((listed(&index, &sees, &Filter::default()), found(&index, &sees, &["title"], &Filter::default()).len()), (vec!["one".to_owned()], 1));
    let helpers = index.helpers(&sees, Harness::Pi, "one").unwrap();
    assert_eq!((helpers.len(), &*helpers[0].conversation, &*helpers[0].role), (1, "run", "worker"));
    assert_eq!((index.helpers(&sees, Harness::Claude, "one").unwrap(), index.helpers(&Sees::nothing(), Harness::Pi, "one").unwrap()), (vec![], vec![]));
}

/// The two databases are two files: a power cut can take the end of one, and somebody can put back an older copy of the store.
#[test]
fn what_the_store_lacks_is_read_anew_and_nobodys_until_then() {
    let folder = tempfile::tempdir().unwrap();
    let open = || Index::open(folder.path(), Duration::ZERO).unwrap();
    let pi = root(Harness::Pi, "");
    let with = |name: &str, _: &Root| (chat(name, Some(project("p")), 10), vec![piece(Said::ByUser, 1, 10, "word")]);
    let mut index = open();
    index.listed(&pi, &[file(&pi, "one", 10)], true).unwrap();
    takes_all(&mut index, 0, with);
    drop(index);
    let index = open();
    assert_eq!((index.next(0).unwrap(), found(&index, &Sees::everything(), &["word"], &Filter::default()).len()), (None, 1));
    drop(index);
    ["memory.db", "memory.db-wal", "memory.db-shm"].iter().for_each(|name| drop(std::fs::remove_file(folder.path().join(name))));
    let mut index = open();
    let some = Sees { speech: Those::These(vec![project("p")]), ..Sees::everything() };
    assert_eq!((found(&index, &some, &["word"], &Filter::default()), found(&index, &Sees::everything(), &["word"], &Filter::default()).len()), (vec![], 1));
    takes_all(&mut index, 0, with);
    assert_eq!(found(&index, &some, &["word"], &Filter::default()).len(), 1);
    drop(index);
    // and one that is broken is made anew
    std::fs::write(folder.path().join("memory-index.db"), "broken").unwrap();
    let mut index = open();
    index.listed(&pi, &[file(&pi, "one", 10)], true).unwrap();
    takes_all(&mut index, 0, with);
    index.begin_again().unwrap();
    assert_eq!(listed(&index, &Sees::everything(), &Filter::default()), [""; 0]);
}

/// So many chats, and each is read in so many steps, one piece in each.
const CHATS: usize = 40;
const STEPS: u64 = 8;
const BUILDER: &str = "DECKHAND_TEST_MEMORY_BUILDER";

/// Not a test: the program that [`whoever_is_killed_leaves_whole_steps`] starts, by this name.
#[test]
fn a_builder_of_its_own() {
    let Ok(folder) = std::env::var(BUILDER) else { return };
    let mut index = Index::open(folder.as_ref(), Duration::from_secs(20)).unwrap();
    let pi = root(Harness::Pi, "");
    let files: Vec<_> = (0..CHATS).map(|n| file(&pi, &format!("c{n}"), n as i64 + 1)).collect();
    index.listed(&pi, &files, true).unwrap();
    while let Some(behind) = index.next(0).unwrap() {
        let at = behind.so_far.map_or(0, |so_far| so_far.at);
        let name = &behind.is.conversation;
        let step = whole(behind.id, chat(name, Some(project(name)), 10), vec![piece(Said::ByUser, at as u32 + 1, 10, &format!("word{at}"))]);
        let so_far = step.so_far.map(|it| SoFar { at: at + 1, ..it });
        index.take_in(&Step { so_far, begins: at == 0, is_end: at + 1 == STEPS, ..step }).unwrap();
    }
}
#[test]
fn whoever_is_killed_leaves_whole_steps() {
    let folder = tempfile::tempdir().unwrap();
    let start = || {
        let mut builder = std::process::Command::new(std::env::current_exe().unwrap());
        builder.args(["--exact", "a_builder_of_its_own"]).env(BUILDER, folder.path());
        builder.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).spawn().unwrap()
    };
    let (mut killed_at_work, mut n) = (0, 0);
    loop {
        let mut builder = start();
        // (at another moment each time, and in the end it may finish)
        std::thread::sleep(Duration::from_millis(15 + n * 13 % 60 + n));
        builder.kill().unwrap();
        let was_through = builder.wait().unwrap().success();
        let index = Index::open(folder.path(), Duration::from_secs(20)).unwrap();
        index.check().unwrap();
        let progress = index.progress().unwrap();
        killed_at_work += u32::from(!was_through && progress.read > 0);
        if was_through && progress.read == progress.all && progress.all > 0 {
            break;
        }
        n += 1;
        assert!(n < 2000, "it gets nowhere");
    }
    assert!(killed_at_work > 3, "it was killed at work {killed_at_work} times");
    let index = Index::open(folder.path(), Duration::ZERO).unwrap();
    let chats = index.chats(&Sees::everything(), &Filter::default(), 0, 100).unwrap();
    assert!(chats.len() == CHATS && chats.iter().all(|it| it.owner == Some(project(&it.conversation))));
    let mut all = index.snapshot(&Sees::everything(), None, 100, LIMITS).unwrap().0;
    let rows = all.query("SELECT session_id, count(*), count(DISTINCT seq) FROM events GROUP BY 1 HAVING count(*) <> 8 OR count(DISTINCT seq) <> 8", || false).unwrap().rows;
    assert_eq!(rows.len(), 0, "{rows:?}");
}

// ---- who sees what: against a plain reference

#[derive(Clone, Debug)]
struct Made {
    owner: usize,
    account: usize,
    harness: usize,
    model: bool,
    failed: bool,
    /// Which word was said, and which was called, in which day.
    said: usize,
    called: usize,
    day: i64,
}
const OWNERS: usize = 4;
fn owner(n: usize) -> Owner {
    [project("p"), project("q"), Owner::Folder("/p".into()), Owner::Unknown][n].clone()
}
const ACCOUNTS: [&str; 2] = ["/a", "/b"];
const HARNESSES: [Harness; 2] = [Harness::Claude, Harness::Codex];
const WORDS: [&str; 3] = ["alpha", "beta", "gamma"];

fn some<T: Clone + std::fmt::Debug + 'static>(all: Vec<T>) -> impl Strategy<Value = Those<T>> {
    let len = all.len();
    prop_oneof![1 => Just(Those::All), 3 => prop::sample::subsequence(all, 0..=len).prop_map(Those::These)]
}
fn has<T: PartialEq>(those: &Those<T>, it: &T) -> bool {
    match those {
        Those::All => true,
        Those::These(these) => these.contains(it),
    }
}
fn anyone() -> impl Strategy<Value = Sees> {
    let owners = || some((0..OWNERS).map(owner).collect());
    let sign_ins = some(HARNESSES.iter().flat_map(|harness| ACCOUNTS.map(|account| sign_in(*harness, account))).collect());
    let own = prop::option::of((0..8usize, 0..2usize, 0..2usize));
    (owners(), owners(), sign_ins, own).prop_map(|(speech, calls, sign_ins, own)| {
        let own = own.map(|(n, harness, account)| Own { sign_in: sign_in(HARNESSES[harness], ACCOUNTS[account]), conversation: format!("c{n}") });
        Sees { notes: Those::All, skills: Those::All, speech, calls, sign_ins, own }
    })
}
fn made() -> impl Strategy<Value = Vec<Made>> {
    let one = (0..OWNERS, 0..2usize, 0..2usize, any::<bool>(), any::<bool>(), 0..3usize, 0..3usize, 1..9i64);
    prop::collection::vec(one.prop_map(|(owner, account, harness, model, failed, said, called, day)| Made { owner, account, harness, model, failed, said, called, day }), 1..8)
}
fn filter() -> impl Strategy<Value = Filter> {
    let parts = (prop::option::of(0..OWNERS), prop::option::of(0..2usize), any::<bool>(), prop::option::of(1..9i64), any::<bool>());
    parts.prop_map(|(of, harness, model, since, errors)| Filter {
        owner: of.map(owner),
        harness: harness.map(|n| HARNESSES[n]),
        model: model.then(|| "oPUs".to_owned()),
        since: since.map(|day| day * DAY),
        errors,
    })
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 400, ..ProptestConfig::default() })]
    #[test]
    fn everybody_finds_exactly_what_they_may_see(all in made(), sees in anyone(), filter in filter()) {
        let mut index = Index::in_memory();
        for (n, it) in all.iter().enumerate() {
            let root = Root { folder: format!("/root{n}"), ..root(HARNESSES[it.harness], ACCOUNTS[it.account]) };
            let name = format!("c{n}");
            index.listed(&root, &[file(&root, &name, it.day * DAY)], true).unwrap();
            let id = index.next(0).unwrap().unwrap().id;
            let model = if it.model { "claude-opus-5" } else { "gpt" }.to_owned();
            let chat = Chat { title: None, model, failed_calls: it.failed.into(), ..chat(&name, Some(owner(it.owner)), it.day * DAY) };
            let pieces = vec![piece(Said::ByUser, 1, it.day * DAY, WORDS[it.said]), piece(Said::Call, 1, it.day * DAY, WORDS[it.called])];
            index.take_in(&whole(id, chat, pieces)).unwrap();
        }
        // the reference: a row by itself
        let is_own = |n: usize, it: &Made| sees.own.as_ref().is_some_and(|own| own.conversation == format!("c{n}") && own.sign_in == sign_in(HARNESSES[it.harness], ACCOUNTS[it.account]));
        let is_under = |it: &Made| has(&sees.sign_ins, &sign_in(HARNESSES[it.harness], ACCOUNTS[it.account]));
        let sees_speech = |n: usize, it: &Made| is_own(n, it) || is_under(it) && has(&sees.speech, &owner(it.owner));
        let sees_calls = |n: usize, it: &Made| is_own(n, it) || is_under(it) && has(&sees.speech, &owner(it.owner)) && has(&sees.calls, &owner(it.owner));
        let passes = |filter: &Filter, it: &Made| filter.owner.as_ref().is_none_or(|of| *of == owner(it.owner))
            && filter.harness.is_none_or(|of| of == HARNESSES[it.harness])
            && (filter.model.is_none() || it.model)
            && filter.since.is_none_or(|since| it.day * DAY >= since)
            && (!filter.errors || it.failed);
        let wanted = |filter: &Filter, is: &dyn Fn(usize, &Made) -> bool| {
            let mut names: Vec<String> = all.iter().enumerate().filter(|(n, it)| passes(filter, it) && is(*n, it)).map(|(n, _)| format!("c{n}")).collect();
            names.sort();
            names
        };
        let sorted = |mut names: Vec<String>| { names.sort(); names };
        for (at, word) in WORDS.iter().enumerate() {
            let has_word = |n: usize, it: &Made| it.said == at && sees_speech(n, it) || it.called == at && sees_calls(n, it);
            let names = |filter: &Filter| sorted(found(&index, &sees, &[word], filter).into_iter().map(|(name, _)| name).collect());
            prop_assert_eq!(names(&filter), wanted(&filter, &has_word));
            // a filter only takes away
            let without = names(&Filter::default());
            prop_assert!(names(&filter).iter().all(|name| without.contains(name)));
            prop_assert_eq!(index.nowhere(&sees, &[word]).unwrap().is_empty(), !without.is_empty());
        }
        prop_assert_eq!(sorted(listed(&index, &sees, &filter)), wanted(&filter, &sees_speech));
        for (n, it) in all.iter().enumerate() {
            let chat = ChatRef::Named { harness: HARNESSES[it.harness], conversation: format!("c{n}") };
            prop_assert_eq!(index.files_of(&sees, &chat).unwrap().len(), usize::from(sees_speech(n, it)));
        }
        // and the same in what a query of theirs runs over
        let (mut snapshot, is_cut) = index.snapshot(&sees, None, 100, LIMITS).unwrap();
        let rows = snapshot.query("SELECT session_id, role, body FROM events ORDER BY 1, 2", || false).unwrap().rows.len();
        let events: usize = all.iter().enumerate().map(|(n, it)| usize::from(sees_speech(n, it)) + usize::from(sees_calls(n, it))).sum();
        prop_assert_eq!((rows, is_cut), (events, false));
    }
}

#[test]
fn a_query_runs_over_the_newest_chats_or_over_one() {
    let mut index = Index::in_memory();
    let pi = root(Harness::Pi, "");
    index.listed(&pi, &[file(&pi, "one", 10), file(&pi, "two", 20)], true).unwrap();
    takes_all(&mut index, 0, |name, _| (chat(name, Some(project("p")), if name == "one" { 10 } else { 20 }), vec![piece(Said::ByUser, 1, 10, "word")]));
    let query = |only, most| {
        let (mut snapshot, is_cut) = index.snapshot(&Sees::everything(), only, most, LIMITS).unwrap();
        let answer = snapshot.query("SELECT session_id, project, date FROM sessions ORDER BY date DESC", || false).unwrap();
        (answer.rows.len(), format!("{:?}", answer.rows), is_cut)
    };
    let (rows, text, is_cut) = query(None, 1);
    assert!(rows == 1 && is_cut && text.contains("two") && text.contains("/p") && text.contains("1970-01-01 00:00:20"), "{text}");
    let (rows, text, is_cut) = query(Some((Harness::Pi, "one")), 1);
    assert!(rows == 1 && !is_cut && text.contains("one"), "{text}");
}
