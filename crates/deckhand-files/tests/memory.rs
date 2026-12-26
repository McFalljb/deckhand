//! The memory's index: a chat goes in by steps, and everybody finds in it what they may see, and nothing more.

use deckhand_files::{
    secrets::hidden_with_addresses,
    sqlite::memory::{Behind, Chat, ChatRef, Filter, Index, Keeps, Listed, MADE_BY, Own, Owner, Progress, Root, Sees, SignIn, SoFar, Stamp, Step, Those, What},
    sqlite::query::QueryLimits,
    transcript::{Clean, Harness, Indexer, Piece, Said, Work, antigravity},
};
use proptest::prelude::*;
use serde_json::json;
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
        title: Some(format!("title {conversation}").into()),
        model: "anthropic/Opus-4".into(),
        role: Clean::default(),
        started: ended - 5,
        ended,
        turns: 2,
        work: Work::default(),
    }
}
fn fails(calls: u64) -> Work {
    Work { failed_calls: Some(calls), ..Work::default() }
}
fn piece(what: Said, turn: u32, at: i64, text: &str) -> Piece {
    Piece { what, turn, at, text: text.into(), is_open: false }
}
fn project(name: &str) -> Owner {
    Owner::Project(format!("/{name}"))
}
/// All of it in one step.
fn whole(behind: &Behind, chat: Chat, pieces: Vec<Piece>) -> Step {
    let stamp = behind.file.is.stamp;
    let so_far = Some(SoFar { stamp, at: stamp.size, before: vec![0; 64], reader: "{}".into() });
    Step { id: behind.id, so_far, is_end: true, begins: true, is_chat: true, chat, pieces }
}
/// What is in this folder. `whole`: and nothing else.
fn lists(index: &mut Index, root: &Root, files: &[Listed], whole: bool) {
    index.looks_into(root, &root.folder).unwrap();
    index.listed(root, files).unwrap().expect("somebody looks into it");
    index.has_looked(root, whole).unwrap();
}
/// Lets go of all that isn't to be there, and says how much is to be read. (The folders are all that there are.)
fn lets_go(index: &mut Index, roots: &[&Root], since: i64) -> Progress {
    let named: Vec<Root> = roots.iter().map(|root| (*root).clone()).collect();
    for _ in 0..10_000 {
        let left = index.let_go(&named, &Keeps { since, pieces: 250_000 }).unwrap();
        index.check().unwrap();
        if let Some(left) = left {
            return left;
        }
    }
    panic!("it never ends");
}
/// Takes in whatever is behind, as `with` has it.
fn takes_all(index: &mut Index, since: i64, mut with: impl FnMut(&str, &SignIn) -> (Chat, Vec<Piece>)) {
    while let Some(behind) = index.next().unwrap() {
        let (chat, pieces) = with(&behind.file.is.conversation, &behind.file.sign_in);
        index.take_in(&[whole(&behind, chat, pieces)], since).unwrap();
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
    lists(&mut index, &pi, &[file(&pi, "one", 10), file(&pi, "two", 20)], true);
    // the newest first
    assert_eq!(index.next().unwrap().unwrap().file.is.conversation, "two");
    takes_all(&mut index, 0, |name, _| {
        let pieces = vec![piece(Said::ByUser, 1, 10, "why does ranking fail"), piece(Said::Call, 1, 11, "bash: cargo test ranked"), piece(Said::ByAgent, 2, 12, name)];
        (chat(name, Some(project("p")), if name == "one" { 10 } else { 20 }), pieces)
    });
    let sees = Sees::everything();
    assert_eq!(lets_go(&mut index, &[&pi], 0), Progress { left: 0, all: 200 });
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
    let files = |chat: &ChatRef| index.files_of(&sees, chat).unwrap().into_iter().map(|file| file.is.path).collect::<Vec<_>>();
    assert_eq!(files(&ChatRef::Named { harness: Harness::Pi, conversation: "one".into() }), ["/pi/one.jsonl"]);
    assert_eq!(files(&ChatRef::V1("77c55bf5bd7042ab".into())), files(&ChatRef::Named { harness: Harness::Pi, conversation: "one".into() }));
}

#[test]
fn two_accounts_with_one_name_for_two_chats_never_see_each_others() {
    let mut index = Index::in_memory();
    let (a, b) = (root(Harness::Claude, "/a"), root(Harness::Claude, "/b"));
    let list = |index: &mut Index| [&a, &b].map(|root| lists(index, root, &[file(root, "same", 10)], true));
    let with = |_: &str, sign_in: &SignIn| {
        let account = sign_in.folder.as_deref().unwrap();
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
fn the_file_with_more_of_a_chat_is_read_and_a_copy_under_another_account_is_another_chat() {
    let mut index = Index::in_memory();
    let (a, b) = (root(Harness::Claude, "/a"), root(Harness::Claude, "/b"));
    let sized = |file: Listed, size: u64| Listed { conversation: "one".into(), stamp: Stamp { size, ..file.stamp }, ..file };
    let (plain, copy) = (sized(file(&a, "one", 20), 100), sized(file(&a, "copy", 10), 200));
    lists(&mut index, &a, &[plain.clone(), copy.clone()], true);
    lists(&mut index, &b, &[sized(file(&b, "one", 5), 100)], true);
    let mut read = vec![];
    let mut reads = |index: &mut Index, owner: Option<Owner>| {
        read.clear();
        while let Some(behind) = index.next().unwrap() {
            let path = behind.file.is.path.clone();
            index.take_in(&[whole(&behind, chat("one", owner.clone(), 10), vec![piece(Said::ByUser, 1, 10, "word")])], 0).unwrap();
            index.check().unwrap();
            read.push(path);
        }
        read.clone()
    };
    // the newest first, and it says that it is the same chat as the one with more. (That one is read only once for it.)
    assert_eq!(reads(&mut index, Some(project("p"))), ["/a/claude/one.jsonl", "/a/claude/copy.jsonl", "/b/claude/one.jsonl"]);
    let sees = |account: &str| Sees { sign_ins: Those::These(vec![sign_in(Harness::Claude, account)]), ..Sees::everything() };
    let named = ChatRef::Named { harness: Harness::Claude, conversation: "one".into() };
    let files = |index: &Index, sees: &Sees| index.files_of(sees, &named).unwrap().into_iter().map(|it| it.is.path).collect::<Vec<_>>();
    assert_eq!(files(&index, &sees("/a")), ["/a/claude/copy.jsonl", "/a/claude/one.jsonl"]);
    assert_eq!(files(&index, &sees("/b")), ["/b/claude/one.jsonl"]);
    assert_eq!(files(&index, &Sees::everything()).len(), 3);
    assert_eq!(found(&index, &Sees::everything(), &["word"], &Filter::default()).len(), 2);
    // and v1's names for its files are names of the same chat
    let v1 = |path: &str| ChatRef::V1(sha2_16(path));
    assert_eq!(index.files_of(&sees("/a"), &v1("/a/claude/one.jsonl")).unwrap().len(), 2);
    assert!(index.files_of(&sees("/b"), &v1("/a/claude/one.jsonl")).unwrap().is_empty());
    // The file that was read goes, and the other takes its place. Its worktree is gone, too, and nobody can say any more whose it is.
    lists(&mut index, &a, std::slice::from_ref(&plain), true);
    lets_go(&mut index, &[&a, &b], 0);
    assert_eq!(found(&index, &sees("/a"), &["word"], &Filter::default()), []);
    assert_eq!(reads(&mut index, None), ["/a/claude/one.jsonl"]);
    assert_eq!(index.chats(&sees("/a"), &Filter::default(), 0, 9).unwrap()[0].owner, Some(project("p")));
    // it can't be read, and one with less of it can: what is there stays
    lists(&mut index, &a, &[sized(plain.clone(), 101), sized(copy.clone(), 50)], true);
    let next = index.next().unwrap().unwrap();
    assert_eq!(next.file.is.path, "/a/claude/one.jsonl");
    index.leave(next.id).unwrap();
    assert_eq!(reads(&mut index, None), ["/a/claude/copy.jsonl"]);
    assert_eq!((files(&index, &sees("/a"))[0].as_str(), found(&index, &sees("/a"), &["word"], &Filter::default()).len()), ("/a/claude/one.jsonl", 1));
    // nobody has an account in one of the folders any more
    lets_go(&mut index, &[&a], 0);
    assert_eq!(["/a", "/b"].map(|account| listed(&index, &sees(account), &Filter::default()).len()), [1, 0]);
}
fn sha2_16(path: &str) -> String {
    use sha2::Digest;
    sha2::Sha256::digest(path)[..8].iter().map(|byte| format!("{byte:02x}")).collect()
}

#[test]
fn whose_a_chat_is_can_be_said_at_a_later_step_and_holds_for_all_of_it() {
    let mut index = Index::in_memory();
    let pi = root(Harness::Pi, "");
    lists(&mut index, &pi, &[file(&pi, "one", 10)], true);
    let behind = index.next().unwrap().unwrap();
    index.take_in(&[Step { is_end: false, ..whole(&behind, chat("one", None, 10), vec![piece(Said::ByUser, 1, 10, "early")]) }], 0).unwrap();
    let theirs = Sees { speech: Those::These(vec![project("p")]), ..Sees::everything() };
    let finds = |index: &Index| ["early", "late"].map(|word| found(index, &theirs, &[word], &Filter::default()).len());
    assert_eq!(finds(&index), [0, 0]);
    index.take_in(&[Step { begins: false, ..whole(&behind, chat("one", Some(project("p")), 10), vec![piece(Said::ByUser, 2, 10, "late")]) }], 0).unwrap();
    index.check().unwrap();
    assert_eq!(finds(&index), [1, 1]);
}

/// What a list doesn't have is only gone if the list has all.
#[test]
fn a_cut_list_takes_nothing_away() {
    let mut index = Index::in_memory();
    let pi = root(Harness::Pi, "");
    let both = [file(&pi, "one", 10), file(&pi, "two", 20)];
    lists(&mut index, &pi, &both, true);
    let with = |name: &str, _: &SignIn| (chat(name, None, 10), vec![piece(Said::ByUser, 1, 10, "word")]);
    takes_all(&mut index, 0, with);
    lists(&mut index, &pi, &both[..1], false);
    assert_eq!((listed(&index, &Sees::everything(), &Filter::default()).len(), index.next().unwrap()), (2, None));
    lists(&mut index, &pi, &both[..1], true);
    lets_go(&mut index, &[&pi], 0);
    assert_eq!(listed(&index, &Sees::everything(), &Filter::default()), ["one"]);
    // of no known project: only who sees everything finds it, and the store takes it over once somebody can say
    let some = Sees { speech: Those::These(vec![project("p"), Owner::Everyone]), ..Sees::everything() };
    assert_eq!(listed(&index, &some, &Filter::default()), [""; 0]);
    let grown = Listed { stamp: Stamp { size: 200, ..both[0].stamp }, ..both[0].clone() };
    lists(&mut index, &pi, &[grown], true);
    takes_all(&mut index, 0, |name, _| (chat(name, Some(project("p")), 10), vec![]));
    assert_eq!(listed(&index, &some, &Filter::default()), ["one"]);
}

#[test]
fn what_is_too_old_goes_and_comes_back_when_the_user_keeps_more() {
    let mut index = Index::in_memory();
    let pi = root(Harness::Pi, "");
    lists(&mut index, &pi, &[file(&pi, "old", DAY), file(&pi, "new", 9 * DAY)], true);
    let pass = |index: &mut Index, since: i64| {
        let mut read = vec![];
        loop {
            lets_go(index, &[&pi], since);
            let before = read.len();
            while let Some(behind) = index.next().unwrap() {
                let name = behind.file.is.conversation.clone();
                let step = whole(&behind, chat(&name, None, behind.file.is.stamp.written / NANOS), vec![piece(Said::ByUser, 1, 10, "word")]);
                index.take_in(&[step], since).unwrap();
                index.check().unwrap();
                read.push(name);
            }
            if read.len() == before {
                break;
            }
        }
        let finds = |word| found(index, &Sees::everything(), &[word], &Filter::default()).len();
        (read, finds("word"), finds("title"), listed(index, &Sees::everything(), &Filter::default()).len())
    };
    let read = |names: &[&str]| names.iter().map(|it| (*it).to_owned()).collect::<Vec<_>>();
    // it is on the list, and nothing of it is found, not by its title either
    assert_eq!(pass(&mut index, 5 * DAY), (read(&["new", "old"]), 1, 1, 2));
    assert_eq!(pass(&mut index, 5 * DAY), (read(&[]), 1, 1, 2));
    assert_eq!(pass(&mut index, 0), (read(&["old"]), 2, 2, 2));
    assert_eq!(pass(&mut index, 20 * DAY), (read(&[]), 0, 0, 2));
    assert_eq!(pass(&mut index, 5 * DAY), (read(&["new"]), 1, 1, 2));
}

#[test]
fn a_helper_hangs_below_the_chat_that_started_it() {
    let mut index = Index::in_memory();
    let pi = root(Harness::Pi, "");
    // (by the file of the one that started it, whatever that is called itself)
    let run = Listed { parent: Some("/pi/file.jsonl".into()), ..file(&pi, "run", 20) };
    lists(&mut index, &pi, &[file(&pi, "file", 10), run], true);
    takes_all(&mut index, 0, |name, _| (Chat { role: "worker".into(), ..chat(if name == "file" { "one" } else { name }, None, 10) }, vec![piece(Said::ByUser, 1, 10, "title")]));
    let sees = Sees::everything();
    assert_eq!((listed(&index, &sees, &Filter::default()), found(&index, &sees, &["title"], &Filter::default()).len()), (vec!["one".to_owned()], 1));
    let helpers = index.helpers(&sees, Harness::Pi, "one").unwrap();
    assert_eq!((helpers.len(), &*helpers[0].conversation, &*helpers[0].role, helpers[0].parent.as_deref()), (1, "run", "worker", Some("one")));
    assert_eq!((index.helpers(&sees, Harness::Claude, "one").unwrap(), index.helpers(&Sees::nothing(), Harness::Pi, "one").unwrap()), (vec![], vec![]));
}

/// The two databases are two files: a power cut can take the end of one, and somebody can put back an older copy of the store.
#[test]
fn what_the_store_lacks_is_read_anew_and_nobodys_until_then() {
    let folder = tempfile::tempdir().unwrap();
    let open = || Index::open(folder.path(), Duration::ZERO).unwrap();
    let pi = root(Harness::Pi, "");
    let with = |name: &str, _: &SignIn| (chat(name, Some(project("p")), 10), vec![piece(Said::ByUser, 1, 10, "word")]);
    let mut index = open();
    lists(&mut index, &pi, &[file(&pi, "one", 10)], true);
    takes_all(&mut index, 0, with);
    drop(index);
    let index = open();
    assert_eq!((index.next().unwrap(), found(&index, &Sees::everything(), &["word"], &Filter::default()).len()), (None, 1));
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
    lists(&mut index, &pi, &[file(&pi, "one", 10)], true);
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
    lists(&mut index, &pi, &files, true);
    while let Some(behind) = index.next().unwrap() {
        let at = behind.so_far.as_ref().map_or(0, |so_far| so_far.at);
        let name = &behind.file.is.conversation;
        let step = whole(&behind, chat(name, Some(project(name)), 10), vec![piece(Said::ByUser, at as u32 + 1, 10, &format!("word{at}"))]);
        let so_far = step.so_far.map(|it| SoFar { at: at + 1, ..it });
        index.take_in(&[Step { so_far, begins: at == 0, is_end: at + 1 == STEPS, ..step }], 0).unwrap();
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
        let mut index = Index::open(folder.path(), Duration::from_secs(20)).unwrap();
        let Progress { left, all } = lets_go(&mut index, &[&root(Harness::Pi, "")], 0);
        killed_at_work += u32::from(!was_through && left < all);
        if was_through && left == 0 && all > 0 {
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
    // (of each chat, also of one that has none)
    let rows = all.query("SELECT s.session_id, count(e.seq), count(DISTINCT e.seq) FROM sessions s LEFT JOIN events e ON e.session_id = s.session_id GROUP BY 1 HAVING count(e.seq) <> 8 OR count(DISTINCT e.seq) <> 8", || false).unwrap().rows;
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
            lists(&mut index, &root, &[file(&root, &name, it.day * DAY)], true);
            let behind = index.next().unwrap().unwrap();
            let model = if it.model { "claude-opus-5" } else { "gpt" }.into();
            let chat = Chat { title: None, model, work: fails(it.failed.into()), ..chat(&name, Some(owner(it.owner)), it.day * DAY) };
            let pieces = vec![piece(Said::ByUser, 1, it.day * DAY, WORDS[it.said]), piece(Said::Call, 1, it.day * DAY, WORDS[it.called])];
            index.take_in(&[whole(&behind, chat, pieces)], 0).unwrap();
        }
        // the reference: a row by itself
        let is_own = |n: usize, it: &Made| sees.own.as_ref().is_some_and(|own| own.conversation == format!("c{n}") && own.sign_in == sign_in(HARNESSES[it.harness], ACCOUNTS[it.account]));
        let is_under = |it: &Made| has(&sees.sign_ins, &sign_in(HARNESSES[it.harness], ACCOUNTS[it.account]));
        let sees_speech = |n: usize, it: &Made| is_own(n, it) || is_under(it) && has(&sees.speech, &owner(it.owner));
        let sees_calls = |n: usize, it: &Made| is_own(n, it) || is_under(it) && has(&sees.speech, &owner(it.owner)) && has(&sees.calls, &owner(it.owner));
        let passes = |filter: &Filter, n: usize, it: &Made| filter.owner.as_ref().is_none_or(|of| *of == owner(it.owner))
            && filter.harness.is_none_or(|of| of == HARNESSES[it.harness])
            && (filter.model.is_none() || it.model)
            && filter.since.is_none_or(|since| it.day * DAY >= since)
            && (!filter.errors || it.failed && sees_calls(n, it));
        let wanted = |filter: &Filter, is: &dyn Fn(usize, &Made) -> bool| {
            let mut names: Vec<String> = all.iter().enumerate().filter(|(n, it)| passes(filter, *n, it) && is(*n, it)).map(|(n, _)| format!("c{n}")).collect();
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
    lists(&mut index, &pi, &[file(&pi, "one", 10), file(&pi, "two", 20)], true);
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

// ---- the first review

#[test]
fn a_known_owner_does_not_make_an_unknown_chat_theirs() {
    let folder = tempfile::tempdir().unwrap();
    let open = || Index::open(folder.path(), Duration::ZERO).unwrap();
    let pi = root(Harness::Pi, "");
    let first = file(&pi, "one", 10);
    let second = file(&pi, "two", 20);
    let with = |name: &str, _: &SignIn| (chat(name, Some(project("p")), 10), vec![piece(Said::ByUser, 1, 10, name)]);
    let mut index = open();
    lists(&mut index, &pi, std::slice::from_ref(&first), true);
    takes_all(&mut index, 0, with);
    drop(index);
    let store = folder.path().join("memory.db");
    let yesterday = std::fs::read(&store).unwrap();

    let mut index = open();
    lists(&mut index, &pi, &[first, second], true);
    takes_all(&mut index, 0, with);
    drop(index);
    std::fs::write(&store, yesterday).unwrap();

    let index = open();
    let mine = Sees { speech: Those::These(vec![project("p")]), sign_ins: Those::These(vec![pi.sign_in.clone()]), ..Sees::everything() };
    assert_eq!(listed(&index, &mine, &Filter::default()), ["one"]);
    assert_eq!(index.nowhere(&mine, &["two"]).unwrap(), ["two"]);
    assert!(index.next().unwrap().is_some());
}

#[test]
fn speech_alone_says_nothing_about_failed_calls() {
    let mut index = Index::in_memory();
    let pi = root(Harness::Pi, "");
    lists(&mut index, &pi, &[file(&pi, "one", 10)], true);
    takes_all(&mut index, 0, |name, _| (Chat { work: fails(1), ..chat(name, Some(project("p")), 10) }, vec![piece(Said::ByUser, 1, 10, "alpha"), piece(Said::Call, 1, 10, "failure")]));
    let linked = Sees { speech: Those::These(vec![project("p")]), calls: Those::These(vec![]), ..Sees::everything() };
    let errors = Filter { errors: true, ..Filter::default() };
    assert_eq!(listed(&index, &Sees::everything(), &errors), ["one"]);
    assert_eq!(index.chats(&linked, &Filter::default(), 0, 5).unwrap()[0].work, None);
    assert!(listed(&index, &linked, &errors).is_empty());
    assert!(found(&index, &linked, &["alpha"], &errors).is_empty());
    let mut snapshot = index.snapshot(&linked, None, 5, LIMITS).unwrap().0;
    assert!(snapshot.query("SELECT 1 FROM sessions WHERE failed_calls > 0", || false).unwrap().rows.is_empty());
}

#[test]
fn unreadable_does_not_mean_old() {
    let mut index = Index::in_memory();
    let pi = root(Harness::Pi, "");
    let mut one = file(&pi, "one", 10);
    lists(&mut index, &pi, &[one.clone()], true);
    takes_all(&mut index, 5, |name, _| (chat(name, None, 10), vec![piece(Said::ByUser, 1, 10, "alpha")]));
    one.stamp.size += 1;
    lists(&mut index, &pi, &[one], true);
    let id = index.next().unwrap().unwrap().id;
    index.leave(id).unwrap();
    lists(&mut index, &pi, &[], false);
    lets_go(&mut index, &[&pi], 5);
    assert_eq!(found(&index, &Sees::everything(), &["alpha"], &Filter::default()).len(), 1);
}

#[test]
fn what_is_too_old_is_really_gone_with_its_calls_and_what_the_reader_knew() {
    let folder = tempfile::tempdir().unwrap();
    let mut index = Index::open(folder.path(), Duration::ZERO).unwrap();
    let pi = root(Harness::Pi, "");
    lists(&mut index, &pi, &[file(&pi, "one", 10)], true);
    let behind = index.next().unwrap().unwrap();
    let mut step = whole(&behind, chat("one", None, 10), vec![piece(Said::Call, 0, 10, "earlycallcanary"), piece(Said::ByUser, 1, 10, "quartzcanaryq")]);
    step.so_far.as_mut().unwrap().reader = r#"{"pending":"readercanary"}"#.into();
    index.take_in(&[step], 0).unwrap();
    lets_go(&mut index, &[&pi], 11);
    let calls = found(&index, &Sees::everything(), &["earlycallcanary"], &Filter::default());
    assert_eq!(found(&index, &Sees::everything(), &["title"], &Filter::default()), []);
    assert_eq!(listed(&index, &Sees::everything(), &Filter::default()), ["one"]);
    // (also as long as it is open, and then its log is there, too)
    let bytes = ["memory-index.db", "memory-index.db-wal"].map(|name| std::fs::read(folder.path().join(name)).unwrap()).concat();
    let remains = ["readercanary", "quartzcanaryq"].map(|s| bytes.windows(s.len()).any(|w| w == s.as_bytes()));
    assert_eq!((calls, remains), (vec![], [false, false]));
}

#[test]
fn a_failed_rebuild_never_turns_the_disk_index_into_a_ram_index() {
    let folder = tempfile::tempdir().unwrap();
    let home = folder.path().join("home");
    let away = folder.path().join("away");
    std::fs::create_dir(&home).unwrap();
    let mut index = Index::open(&home, Duration::ZERO).unwrap();
    std::fs::rename(&home, &away).unwrap();
    let failed = index.begin_again().is_err();
    std::fs::rename(&away, &home).unwrap();
    assert!(failed);
    let pi = root(Harness::Pi, "");
    if index.looks_into(&pi, &pi.folder).is_err() {
        assert!(index.is_lost());
        return; // A failed connection is allowed to refuse further work.
    }
    takes_all(&mut index, 0, |name, _| (chat(name, None, 10), vec![]));
    drop(index);
    let reopened = Index::open(&home, Duration::ZERO).unwrap();
    assert_eq!(listed(&reopened, &Sees::everything(), &Filter::default()), ["one"]);
}

#[test]
fn the_previous_hiding_rules_are_not_good_enough_for_an_unchanged_file() {
    let folder = tempfile::tempdir().unwrap();
    let open = || Index::open(folder.path(), Duration::ZERO).unwrap();
    let pi = root(Harness::Pi, "");
    let mut index = open();
    lists(&mut index, &pi, &[file(&pi, "one", 10)], true);
    takes_all(&mut index, 0, |name, _| (chat(name, Some(project("p")), 10), vec![piece(Said::ByUser, 1, 10, "ada@canary.example")]));
    drop(index);
    let old = rusqlite::Connection::open(folder.path().join("memory-index.db")).unwrap();
    old.pragma_update(None, "user_version", 1).unwrap();
    drop(old);
    let mut index = open();
    lists(&mut index, &pi, &[file(&pi, "one", 10)], true);
    assert!(found(&index, &Sees::everything(), &["canary"], &Filter::default()).is_empty());
    assert!(index.next().unwrap().is_some());
}

#[test]
fn two_chats_have_two_join_keys_in_the_snapshot() {
    let mut index = Index::in_memory();
    for account in ["/a", "/b"] {
        let root = root(Harness::Claude, account);
        lists(&mut index, &root, &[file(&root, "shared", 10)], true);
    }
    takes_all(&mut index, 0, |name, sign_in| {
        let word = sign_in.folder.as_deref().unwrap();
        (chat(name, Some(project("p")), 10), vec![piece(Said::ByUser, 1, 10, word)])
    });
    let (mut snapshot, cut) = index.snapshot(&Sees::everything(), None, 10, LIMITS).unwrap();
    assert!(!cut);
    let rows = snapshot
        .query(
            "SELECT s.session_id, e.body FROM sessions s JOIN events e
         ON s.session_id=e.session_id AND s.harness=e.harness",
            || false,
        )
        .unwrap()
        .rows;
    assert_eq!(rows.len(), 2, "{rows:?}");
}

#[test]
fn age_belongs_to_the_chat_not_its_copy_and_all_fts_expires() {
    let mut index = Index::in_memory();
    let pi = root(Harness::Pi, "");
    lists(&mut index, &pi, &[file(&pi, "old", 10 * DAY), file(&pi, "recent", DAY)], true);
    takes_all(&mut index, 0, |name, _| {
        let ended = if name == "old" { DAY } else { 10 * DAY };
        let chat = Chat { title: Some(format!("{name}title").into()), ..chat(name, None, ended) };
        let pieces = vec![piece(Said::Call, 0, ended, &format!("{name}tool")), piece(Said::ByUser, 1, ended, &format!("{name}body"))];
        (chat, pieces)
    });
    lets_go(&mut index, &[&pi], 5 * DAY);
    let sees = Sees::everything();
    assert_eq!(listed(&index, &sees, &Filter::default()), ["recent", "old"]);
    for suffix in ["title", "tool", "body"] {
        let old = format!("old{suffix}");
        let recent = format!("recent{suffix}");
        assert!(found(&index, &sees, &[&old], &Filter::default()).is_empty(), "{old}");
        assert_eq!(found(&index, &sees, &[&recent], &Filter::default()).len(), 1, "{recent}");
    }
}

#[test]
fn the_oldest_text_goes_before_the_chunk_ceiling_is_left_exceeded() {
    let mut index = Index::in_memory();
    let pi = root(Harness::Pi, "");
    let files: Vec<_> = (1..=626).map(|n| file(&pi, &format!("c{n}"), n)).collect();
    lists(&mut index, &pi, &files, true);
    while let Some(next) = index.next().unwrap() {
        let name = &next.file.is.conversation;
        let ended = next.file.is.stamp.written / NANOS;
        let chat = Chat { turns: 400, title: None, ..chat(name, None, ended) };
        let word = if name == "c1" { "oldestmarker" } else { "latermarker" };
        let pieces = (1..=400).map(|turn| piece(Said::ByUser, turn, ended, word)).collect();
        index.take_in(&[whole(&next, chat, pieces)], 0).unwrap();
    }
    lets_go(&mut index, &[&pi], 0);
    let all = Sees::everything();
    assert_eq!(index.chats(&all, &Filter::default(), 0, 1000).unwrap().len(), 626);
    assert!(found(&index, &all, &["oldestmarker"], &Filter::default()).is_empty());
    assert!(!found(&index, &all, &["latermarker"], &Filter::default()).is_empty());
}

/// **An index is as good as the rules that made it.** If one of these changes, whoever has an older index has to get a new one.
#[test]
fn whoever_changes_what_goes_into_the_index_counts_up_its_number() {
    /// The number, and what the rules give: it goes with that number alone.
    const RULES: (usize, &str) = (4, "70599a4184cc267c");
    let mut gives = vec![deckhand_files::sqlite::memory::INDEX.steps.concat()];
    // a chat of each harness, with something of all that is told apart in it
    let secret = concat!("gh", "p_0123456789abcdefghijABCDEFGHIJ012345");
    let texts = ["<command-name>/clear</command-name>".into(), format!("Why does {secret} stop? Ask ada@canary.example"), "It has no table. ".repeat(200)];
    let calls = [
        ("sqlite3 app.db .schema", true, "Error: no such table: widgets"),
        ("psql app -c 'ALTER TABLE a ADD b int'", false, "start\nALTER TABLE\nend"),
        ("cargo test", false, "running 3 tests\ntest result: ok. 3 passed\nbye"),
        ("git commit -m 'Fix it'", false, "[main 1a2b3c4] Fix it"),
        ("git commit -m 'Settings: export the table'", false, "[main 1a2b3c4] Settings: export the table"),
        ("cat .env", true, "Error: denied"),
        ("docker exec app env", true, "Error: no such container"),
        ("rg nothing", true, ""),
        ("ls", false, "a b c"),
    ];
    const TIME: &str = "2026-12-01T10:00:00Z";
    let said = |by_user: bool, text: &str| [by_user.to_string(), text.to_owned()];
    let turns = [said(true, &texts[0]), said(true, &texts[1]), said(false, &texts[2])];
    let line = |harness: Harness, turn: &[String; 2]| {
        let (role, text) = (if turn[0] == "true" { "user" } else { "assistant" }, &turn[1]);
        match harness {
            Harness::Claude => {
                json!({"type": role, "cwd": "/work/app", "timestamp": TIME, "message": {"role": role, "id": text.len().to_string(), "model": "opus-5", "usage": {"input_tokens": 7, "output_tokens": 5}, "content": text}})
            }
            Harness::Codex => json!({"type": "response_item", "timestamp": TIME, "payload": {"type": "message", "role": role, "content": [{"type": "input_text", "text": text}]}}),
            Harness::Copilot => json!({"type": format!("{role}.message"), "timestamp": TIME, "data": {"content": text}}),
            Harness::Pi | Harness::Antigravity => {
                json!({"type": "message", "timestamp": TIME, "message": {"role": role, "model": "gpt-5", "usage": {"input": 7, "output": 5, "cost": {"total": 0.5}}, "content": text}})
            }
        }
    };
    let call = |harness: Harness, id: usize, (command, failed, output): (&str, bool, &str)| {
        let (id, input) = (id.to_string(), json!({"command": command}));
        match harness {
            Harness::Claude => vec![
                json!({"type": "assistant", "timestamp": TIME, "message": {"role": "assistant", "content": [{"type": "tool_use", "id": id, "name": "Bash", "input": input}]}}),
                json!({"type": "user", "timestamp": TIME, "message": {"role": "user", "content": [{"type": "tool_result", "tool_use_id": id, "is_error": failed, "content": output}]}}),
            ],
            Harness::Codex => vec![
                json!({"type": "response_item", "timestamp": TIME, "payload": {"type": "function_call", "call_id": id, "name": "shell_command", "arguments": input.to_string()}}),
                json!({"type": "response_item", "timestamp": TIME, "payload": {"type": "function_call_output", "call_id": id, "output": json!({"exit_code": i32::from(failed), "stderr": output}).to_string()}}),
            ],
            Harness::Copilot => vec![
                json!({"type": "tool.execution_start", "timestamp": TIME, "data": {"toolCallId": id, "toolName": "bash", "arguments": input}}),
                json!({"type": "tool.execution_complete", "timestamp": TIME, "data": {"toolCallId": id, "success": !failed, "result": {"content": output}}}),
            ],
            Harness::Pi | Harness::Antigravity => vec![
                json!({"type": "message", "timestamp": TIME, "message": {"role": "assistant", "content": [{"type": "toolCall", "id": id, "name": "bash", "arguments": input}]}}),
                json!({"type": "message", "timestamp": TIME, "message": {"role": "toolResult", "toolCallId": id, "toolName": "bash", "isError": failed, "content": [{"type": "text", "text": output}]}}),
            ],
        }
    };
    let begins = |harness: Harness| match harness {
        Harness::Codex => Some(json!({"type": "session_meta", "timestamp": TIME, "payload": {"id": "own", "cwd": "/work/app", "source": "cli"}})),
        Harness::Copilot => Some(json!({"type": "session.start", "timestamp": TIME, "data": {"sessionId": "own", "context": {"cwd": "/work/app"}}})),
        Harness::Pi => Some(json!({"type": "session", "id": "own", "cwd": "/work/app", "timestamp": TIME})),
        Harness::Claude | Harness::Antigravity => None,
    };
    for harness in [Harness::Claude, Harness::Codex, Harness::Copilot, Harness::Pi] {
        let (mut indexer, mut pieces) = (Indexer::new(harness, 5, None), vec![]);
        let done = calls.iter().enumerate().flat_map(|(n, it)| call(harness, n, *it));
        let lines = begins(harness).into_iter().chain(turns.iter().map(|turn| line(harness, turn))).chain(done);
        lines.for_each(|line| indexer.line(line.to_string().as_bytes(), &mut pieces));
        assert!(pieces.len() > 5 && indexer.reader().is_a_persons() == Some(true), "{harness:?}: {pieces:?}");
        gives.push(format!("{pieces:?} {:?} {:?} {}", indexer.reader().title(), indexer.reader().about(), indexer.state()));
    }
    let list = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/agy-sqlite/summaries.db")).unwrap();
    gives.push(format!("{:?}", antigravity::chats(list).unwrap()));
    // each example of a secret, as it stands in their tests: there it is in parts, so that nobody finds one
    gives.push(hidden_with_addresses(&include_str!("../src/secrets/tests.rs").replace("\", \"", "")).into_owned());
    assert!(gives.iter().all(|it| !it.contains(secret)));

    let hash = gives.iter().fold(sha2_16(""), |before, it| sha2_16(&format!("{before}{it}")));
    let is = (MADE_BY, &*hash);
    assert!(is == RULES, "what goes into the index has changed: count up `MADE_BY`, and put the number and {hash:?} here. (If only an example is new, the number stays: {is:?}, {RULES:?})");
}
