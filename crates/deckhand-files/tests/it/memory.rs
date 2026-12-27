//! The memory's index: a chat goes in by steps, and everybody finds in it what they may see, and nothing more.

use deckhand_files::{
    secrets::hidden_with_addresses,
    sqlite::memory::{Block, Chat, Filter, Index, Keeps, Listed, MADE_BY, Most, NoteFacts, Own, OwnChat, Owner, Root, Sees, SignIn, SoFar, Stamp, Step, Those, Timeline, What},
    sqlite::query::QueryLimits,
    transcript::{Clean, Harness, Indexer, Piece, Said, Work, antigravity},
};
use proptest::prelude::*;
use serde_json::json;
use std::{
    collections::BTreeSet,
    io::{Read, Write},
    path::Path,
    time::Duration,
};

const DAY: i64 = 86_400;
const NANOS: i64 = 1_000_000_000;
const ALL_OF_IT: Most = Most { chats: 100, entries: 100 };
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
        folder: Some("/chats".into()),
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
fn whole(root: i64, file: &Listed, chat: Chat, pieces: Vec<Piece>) -> Step {
    let so_far = SoFar { stamp: file.stamp, at: file.stamp.size, ends: vec![0; 64], reader: "{}".into() };
    Step { root, file: file.clone(), begins: true, is_end: true, so_far, chat: Some(chat), pieces }
}
const ALL: Keeps = Keeps { since: 0, pieces: u64::MAX };
/// What a round does with these folders, which are all that there are and have nothing else in them. `with`: what is said in a chat. Which
/// it has read, by their paths.
fn round(index: &mut Index, folders: &[(&Root, &[Listed])], keeps: Keeps, mut with: impl FnMut(&str, &SignIn) -> (Chat, Vec<Piece>)) -> Vec<String> {
    let named: Vec<Root> = folders.iter().map(|(root, _)| (*root).clone()).collect();
    let checked = |index: &Index| index.check().unwrap();
    let since = index.begins(&named, &keeps, false).unwrap();
    checked(index);
    let mut behind = vec![];
    for (root, files) in folders {
        let (id, mut seen) = (index.root(root, &root.folder).unwrap().unwrap(), BTreeSet::new());
        for file in *files {
            let (known, is_behind) = index.listed(id, file, since).unwrap();
            seen.extend(known);
            behind.extend(is_behind.then_some((id, file, &root.sign_in)));
        }
        while index.lets_go(id, &seen).unwrap() {}
        checked(index);
    }
    behind.sort_by_key(|(_, file, _)| std::cmp::Reverse(file.stamp.written));
    for (id, file, sign_in) in &behind {
        let (chat, pieces) = with(&file.conversation, sign_in);
        assert!(index.takes(&[whole(*id, file, chat, pieces)], since).unwrap());
        checked(index);
    }
    let since = index.since(&keeps).unwrap();
    while index.sweeps(since, 250).unwrap() {
        checked(index);
    }
    behind.into_iter().map(|(_, file, _)| file.path.clone()).collect()
}
fn found(index: &Index, sees: &Sees, words: &[&str], filter: &Filter) -> Vec<(String, u32)> {
    index.search(sees, words, filter, 0, 100).unwrap().into_iter().map(|hit| (hit.chat.unwrap().conversation, hit.turn)).collect()
}
/// In so many chats, as far as they see.
fn finds(index: &Index, sees: &Sees, word: &str) -> usize {
    found(index, sees, &[word], &Filter::default()).len()
}
fn listed(index: &Index, sees: &Sees, filter: &Filter) -> Vec<String> {
    index.chats(sees, filter, 0, 100).unwrap().into_iter().map(|chat| chat.conversation).collect()
}
fn all_listed(index: &Index, sees: &Sees) -> Vec<String> {
    listed(index, sees, &Filter::default())
}
fn of_account(account: &str) -> Sees {
    Sees { sign_ins: Those::These(vec![sign_in(Harness::Claude, account)]), ..Sees::everything() }
}
fn of_project(name: &str) -> Sees {
    Sees { speech: Those::These(vec![project(name)]), ..Sees::everything() }
}

#[test]
fn a_chat_is_found_by_its_words_and_opened_by_any_name_it_had() {
    let mut index = Index::in_memory();
    let pi = root(Harness::Pi, "");
    round(&mut index, &[(&pi, &[file(&pi, "one", 10), file(&pi, "two", 20)])], ALL, |name, _| {
        let pieces = vec![piece(Said::ByUser, 1, 10, "why does ranking fail"), piece(Said::Call, 1, 11, "bash: cargo test ranked"), piece(Said::ByAgent, 2, 12, name)];
        (chat(name, Some(project("p")), if name == "one" { 10 } else { 20 }), pieces)
    });
    let sees = Sees::everything();
    // one hit of each chat, also by its title, its stem and in any case; and what is in nothing
    assert_eq!(finds(&index, &sees, "Rank"), 2);
    assert_eq!(found(&index, &sees, &["two", "nothing"], &Filter::default())[0].0, "two");
    assert_eq!(index.nowhere(&sees, &["rank", "nothing", "\"", "title"]).unwrap(), ["nothing", "\""]);
    assert_eq!(found(&index, &sees, &[], &Filter::default()), []);
    // (an empty one is no word)
    assert_eq!((finds(&index, &sees, ""), found(&index, &sees, &["", "two"], &Filter::default()).len(), index.nowhere(&sees, &["", "nothing"]).unwrap()), (0, 1, vec!["nothing".into()]));
    // what a query means to SQLite is only a word here
    for words in ["ranking NOT fail", "*", "body : x", "NEAR(a b)", "a\0b", "\"\""] {
        index.search(&sees, &[words], &Filter::default(), 0, 5).unwrap();
    }
    let hit = &index.search(&sees, &["cargo"], &Filter::default(), 0, 5).unwrap()[0];
    assert_eq!((hit.what, hit.owner.clone(), &*hit.text, hit.title.is_some()), (What::Call, Some(project("p")), "bash: cargo test ranked", true));
    // pages
    let page = |skip| index.search(&sees, &["rank"], &Filter::default(), skip, 1).unwrap().into_iter().map(|hit| hit.chat.unwrap().conversation).collect::<Vec<_>>();
    assert!(page(0) != page(1) && page(1).len() == 1 && page(2).is_empty());
    assert_eq!(all_listed(&index, &sees), ["two", "one"]);
    let files = |chat: &str| index.files_of(&sees, chat).unwrap().into_iter().map(|file| file.is.path).collect::<Vec<_>>();
    assert_eq!(files("one"), ["/pi/one.jsonl"]);
}

#[test]
fn two_accounts_with_one_name_for_two_chats_never_see_each_others() {
    let mut index = Index::in_memory();
    let (a, b) = (root(Harness::Claude, "/a"), root(Harness::Claude, "/b"));
    // (also after it was built again)
    for _ in 0..2 {
        index.begin_again().unwrap();
        assert_eq!(finds(&index, &Sees::everything(), "word"), 0);
        round(&mut index, &[(&a, &[file(&a, "same", 10)]), (&b, &[file(&b, "same", 10)])], ALL, |_, sign_in| {
            let account = sign_in.folder.as_deref().unwrap();
            (chat("same", Some(project("p")), 10), vec![piece(Said::ByUser, 1, 10, &format!("word only {}", &account[1..]))])
        });
        for (account, own, other) in [("/a", "a", "b"), ("/b", "b", "a")] {
            let sees = of_account(account);
            let texts: Vec<_> = index.search(&sees, &["word"], &Filter::default(), 0, 9).unwrap().into_iter().map(|hit| hit.text).collect();
            assert_eq!(texts, [format!("word only {own}")]);
            assert_eq!(index.nowhere(&sees, &[other]).unwrap(), [other]);
            assert_eq!(index.files_of(&sees, "same").unwrap().len(), 1);
        }
        assert_eq!(finds(&index, &Sees::everything(), "word"), 2);
        // and in a query their names are two
        let joined = "SELECT s.session_id, e.body FROM sessions s JOIN events e ON s.session_id = e.session_id AND s.harness = e.harness";
        assert_eq!(index.snapshot(&Sees::everything(), None, ALL_OF_IT, &[], LIMITS).unwrap().0.query(joined, || false).unwrap().rows.len(), 2);
    }
}

#[test]
fn the_file_with_more_of_a_chat_counts_and_a_copy_under_another_account_is_another_chat() {
    let mut index = Index::in_memory();
    let (a, b) = (root(Harness::Claude, "/a"), root(Harness::Claude, "/b"));
    let sized = |file: Listed, size: u64| Listed { conversation: "one".into(), stamp: Stamp { size, ..file.stamp }, ..file };
    let (plain, copy, other) = (sized(file(&a, "one", 20), 100), sized(file(&a, "copy", 10), 200), sized(file(&b, "one", 5), 100));
    let reads = |index: &mut Index, in_a: &[Listed], owner: Option<Owner>| {
        let with = |_: &str, _: &SignIn| (chat("one", owner.clone(), 10), vec![piece(Said::ByUser, 1, 10, "word")]);
        round(index, &[(&a, in_a), (&b, std::slice::from_ref(&other))], ALL, with)
    };
    assert_eq!(reads(&mut index, &[plain.clone(), copy.clone()], Some(project("p"))), ["/a/claude/one.jsonl", "/a/claude/copy.jsonl", "/b/claude/one.jsonl"]);
    let named = "one";
    let files = |index: &Index, sees: &Sees| index.files_of(sees, named).unwrap().into_iter().map(|it| it.is.path).collect::<Vec<_>>();
    assert_eq!(files(&index, &of_account("/a")), ["/a/claude/copy.jsonl", "/a/claude/one.jsonl"]);
    assert_eq!(files(&index, &of_account("/b")), ["/b/claude/one.jsonl"]);
    assert_eq!(files(&index, &Sees::everything()).len(), 3);
    assert_eq!(finds(&index, &Sees::everything(), "word"), 2);
    // The one with more goes, and the other one counts at once. Its worktree is gone, too, and nobody can say any more whose it is.
    assert_eq!(reads(&mut index, std::slice::from_ref(&plain), None), [""; 0]);
    assert_eq!((files(&index, &of_account("/a")), finds(&index, &of_account("/a"), "word")), (vec!["/a/claude/one.jsonl".to_owned()], 1));
    assert_eq!(reads(&mut index, &[sized(plain.clone(), 101)], None), ["/a/claude/one.jsonl"]);
    assert_eq!(index.chats(&of_account("/a"), &Filter::default(), 0, 9).unwrap()[0].owner, Some(project("p")));
    // nobody has an account in one of the folders any more: that holds as the round begins
    index.begins(std::slice::from_ref(&a), &ALL, false).unwrap();
    assert_eq!(["/a", "/b"].map(|account| all_listed(&index, &of_account(account)).len()), [1, 0]);
}
fn sha2_16(path: &str) -> String {
    use sha2::Digest;
    sha2::Sha256::digest(path)[..8].iter().map(|byte| format!("{byte:02x}")).collect()
}

/// What nobody has proved is no chat, whoever asks. And whose it is can be said at a later step, and holds for all of it.
#[test]
fn a_chat_is_there_once_it_is_proved_and_then_with_all_that_was_read() {
    let mut index = Index::in_memory();
    let pi = root(Harness::Pi, "");
    let (id, one) = (index.root(&pi, &pi.folder).unwrap().unwrap(), file(&pi, "one", 10));
    let early = whole(id, &one, chat("one", None, 10), vec![piece(Said::ByUser, 1, 10, "early")]);
    let mut then = |step: Step| {
        assert!(index.takes(&[step], 0).unwrap());
        index.check().unwrap();
        [&Sees::everything(), &of_project("p")].map(|sees| (all_listed(&index, sees).len(), finds(&index, sees, "early"), finds(&index, sees, "late")))
    };
    assert_eq!(then(Step { is_end: false, chat: None, ..early.clone() }), [(0, 0, 0), (0, 0, 0)]);
    assert_eq!(then(Step { is_end: false, begins: false, pieces: vec![], ..early.clone() }), [(1, 1, 0), (0, 0, 0)]);
    let late = whole(id, &one, chat("one", Some(project("p")), 10), vec![piece(Said::ByUser, 2, 10, "late")]);
    assert_eq!(then(Step { begins: false, ..late }), [(1, 1, 1), (1, 1, 1)]);
    // another state of the file begins anew, and nothing of the one before is there from then on
    assert_eq!(then(Step { is_end: false, chat: None, ..early }), [(0, 0, 0), (0, 0, 0)]);
}

#[test]
fn what_is_too_old_goes_and_comes_back_when_the_user_keeps_more() {
    let mut index = Index::in_memory();
    let pi = root(Harness::Pi, "");
    let files = [file(&pi, "old", DAY), file(&pi, "new", 9 * DAY)];
    let mut pass = |since: i64| {
        let ended = |name: &str| if name == "old" { DAY } else { 9 * DAY };
        let read = round(&mut index, &[(&pi, &files)], Keeps { since, ..ALL }, |name, _| (chat(name, None, ended(name)), vec![piece(Said::ByUser, 1, 10, "word")]));
        let sees = Sees { since, ..Sees::everything() };
        (read.len(), finds(&index, &sees, "word"), finds(&index, &sees, "title"), all_listed(&index, &sees).len())
    };
    // it is on the list, and nothing of it is found, not by its title either
    assert_eq!(pass(5 * DAY), (2, 1, 1, 2));
    assert_eq!(pass(5 * DAY), (0, 1, 1, 2));
    assert_eq!(pass(0), (1, 2, 2, 2));
    assert_eq!(pass(20 * DAY), (0, 0, 0, 2));
    assert_eq!(pass(5 * DAY), (1, 1, 1, 2));
}

/// Its text went as it was too old, and now it isn't: what was added alone would be half a chat.
#[test]
fn a_step_that_goes_on_where_nothing_is_kept_is_refused() {
    let mut index = Index::in_memory();
    let pi = root(Harness::Pi, "");
    let (id, one) = (index.root(&pi, &pi.folder).unwrap().unwrap(), file(&pi, "one", 10));
    let step = |begins: bool| Step { begins, ..whole(id, &one, chat("one", None, 10), vec![piece(Said::ByUser, 1, 10, "word")]) };
    assert!(index.takes(&[step(true)], 20).unwrap());
    assert!(!index.takes(&[step(false)], 0).unwrap());
    assert_eq!((finds(&index, &Sees::everything(), "word"), index.listed(id, &one, 0).unwrap().1), (0, true));
    assert!(index.takes(&[step(true)], 0).unwrap());
    index.check().unwrap();
    assert_eq!((finds(&index, &Sees::everything(), "word"), index.listed(id, &one, 0).unwrap().1), (1, false));
}

#[test]
fn a_helper_hangs_below_the_chat_that_started_it() {
    let mut index = Index::in_memory();
    let pi = root(Harness::Pi, "");
    // (by the file of the one that started it, whatever that is called itself)
    let run = Listed { parent: Some("/pi/file.jsonl".into()), ..file(&pi, "run", 20) };
    round(&mut index, &[(&pi, &[file(&pi, "file", 10), run])], ALL, |name, _| {
        (Chat { role: "worker".into(), ..chat(if name == "file" { "one" } else { name }, None, 10) }, vec![piece(Said::ByUser, 1, 10, "title")])
    });
    let sees = Sees::everything();
    assert_eq!((all_listed(&index, &sees), finds(&index, &sees, "title")), (vec!["one".to_owned()], 1));
    let helpers = index.helpers(&sees, Harness::Pi, "one").unwrap();
    assert_eq!((helpers.len(), &*helpers[0].conversation, &*helpers[0].role, helpers[0].parent.as_deref()), (1, "run", "worker", Some("one")));
    assert_eq!((index.helpers(&sees, Harness::Claude, "one").unwrap(), index.helpers(&Sees::nothing(), Harness::Pi, "one").unwrap()), (vec![], vec![]));
}

#[test]
fn helpers_never_reveal_an_out_of_scope_parent_chat() {
    let mut index = Index::in_memory();
    let pi = root(Harness::Pi, "");
    let parent = file(&pi, "secret-parent", 10);
    let helper = Listed { parent: Some(parent.path.clone()), ..file(&pi, "helper", 11) };
    round(&mut index, &[(&pi, &[parent, helper])], ALL, |name, _| (chat(name, Some(project(if name == "helper" { "a" } else { "b" })), 10), vec![]));
    assert_eq!(index.helpers(&of_project("a"), Harness::Pi, "secret-parent").unwrap(), []);
    assert_eq!(index.helpers(&Sees::everything(), Harness::Pi, "secret-parent").unwrap().len(), 1);
}

/// The two databases are two files: a power cut can take the end of one, and somebody can put back an older copy of the store.
#[test]
fn what_the_store_lacks_is_nobodys_until_it_is_read_anew() {
    let folder = tempfile::tempdir().unwrap();
    let open = || Index::open(folder.path(), Duration::ZERO).unwrap();
    let pi = root(Harness::Pi, "");
    let (first, both) = ([file(&pi, "one", 10)], [file(&pi, "one", 10), file(&pi, "two", 20)]);
    let reads = |index: &mut Index, files: &[Listed]| round(index, &[(&pi, files)], ALL, |name, _| (chat(name, Some(project("p")), 10), vec![piece(Said::ByUser, 1, 10, name)])).len();
    assert_eq!(reads(&mut open(), &first), 1);
    let store = folder.path().join("memory.db");
    let yesterday = std::fs::read(&store).unwrap();
    assert_eq!(reads(&mut open(), &both), 1);
    ["memory.db-wal", "memory.db-shm"].iter().for_each(|name| drop(std::fs::remove_file(folder.path().join(name))));
    std::fs::write(&store, yesterday).unwrap();
    // (the project is one that the store knows, and the chat isn't)
    let mut index = open();
    let mine = Sees { sign_ins: Those::These(vec![pi.sign_in.clone()]), ..of_project("p") };
    assert_eq!((all_listed(&index, &mine), all_listed(&index, &Sees::everything()).len()), (vec!["one".to_owned()], 2));
    assert_eq!(index.nowhere(&mine, &["two"]).unwrap(), ["two"]);
    assert_eq!((reads(&mut index, &both), all_listed(&index, &mine).len()), (1, 2));
    drop(index);
    // and one that is broken is made anew
    std::fs::write(folder.path().join("memory-index.db"), "broken").unwrap();
    assert_eq!(reads(&mut open(), &both), 2);
}

/// **Whose a chat is, is asked in every query, never by what was cleaned up** (rule 4). So here nothing is cleaned up: each of these has a
/// text that is there, and nobody but the user finds it, or not even they.
#[test]
fn whoever_may_see_nothing_gets_nothing_from_any_question() {
    let folder = tempfile::tempdir().unwrap();
    let mut index = Index::open(folder.path(), Duration::from_secs(5)).unwrap();
    let (pi, gone) = (root(Harness::Pi, ""), Root { folder: "/gone".into(), ..root(Harness::Pi, "") });
    let ids = [&pi, &gone].map(|root| index.root(root, &root.folder).unwrap().unwrap());
    let ended = 10 * DAY;
    let mut takes = |id: usize, root: &Root, name: &str, chat: Option<Chat>| {
        let failed = piece(Said::Call, 1, ended, "marker call");
        let file = Listed { parent: (name == "helper").then(|| "/pi/known.jsonl".into()), ..file(root, name, 10) };
        let step = whole(ids[id], &file, self::chat(name, None, ended), vec![piece(Said::ByUser, 1, ended, "marker"), failed]);
        assert!(index.takes(&[Step { chat, ..step }], 0).unwrap());
    };
    let its = |name: &str, owner: Option<Owner>| Some(Chat { work: fails(1), ..chat(name, owner, ended) });
    takes(0, &pi, "known", its("known", Some(project("p"))));
    takes(0, &pi, "helper", its("helper", Some(project("p"))));
    takes(0, &pi, "unknown", its("unknown", None));
    takes(0, &pi, "forgotten", its("forgotten", Some(project("p"))));
    takes(0, &pi, "unproved", None);
    takes(0, &pi, "old", Some(Chat { ended: DAY, ..its("old", Some(project("p"))).unwrap() }));
    takes(1, &gone, "gone", its("gone", Some(project("p"))));
    index.begins(std::slice::from_ref(&pi), &ALL, false).unwrap();
    // Notes come with M4. One is everyone's, one nobody's, and one of somebody whom the store doesn't know.
    let sql = |name: &str| rusqlite::Connection::open(folder.path().join(name)).unwrap();
    let store = sql("memory.db");
    store.execute("DELETE FROM chat WHERE conversation = 'forgotten'", []).unwrap();
    let tags = ["'everyone'", "'unknown'"].map(|kind| store.query_row(&format!("SELECT hex(tag) FROM owner WHERE kind = {kind}"), [], |row| row.get::<_, String>(0)).unwrap());
    for (n, tag) in [&*tags[0], &tags[1], "0011223344556677"].into_iter().enumerate() {
        let insert = format!(
            "INSERT INTO reading (id, owner, path, disk, file, size, modified, at, ends, is_end, has_text, pieces, reader) VALUES ({0}, x'{tag}', 'note_{0}', 0, 0, 0, 0, 0, x'', 1, 1, 1, '');
             INSERT INTO piece (id, at, title, body) VALUES ({0} << 21 | 2, 0, 'note {0}', 'marker')",
            900 + n
        );
        sql("memory-index.db").execute_batch(&insert).unwrap();
    }

    // every question, and how many answers it gives in all: words, titles, names and numbers
    let everything = ["search", "newest", "nowhere", "chats", "typed", "helpers", "files_of", "chat", "skill", "entries", "snapshot"];
    let asks = |sees: &Sees| {
        let names = ["known", "helper", "unknown", "forgotten", "unproved", "old", "gone", ""];
        let snapshots = [None].into_iter().chain(names.iter().copied().map(Some)).map(|only| {
            let (mut copy, is_cut) = index.snapshot(sees, only, ALL_OF_IT, &[], LIMITS).unwrap();
            let rows = ["sessions", "events", "notes", "timeline_entries"].map(|table| copy.query(&format!("SELECT * FROM {table}"), || false).unwrap().rows.len());
            rows.iter().sum::<usize>() + usize::from(is_cut)
        });
        everything.map(|question| match question {
            "search" => ["marker", "title", "call", "note"].iter().map(|word| index.search(sees, &[word], &Filter::default(), 0, 100).unwrap().len()).sum(),
            "nowhere" => 4 - index.nowhere(sees, &["marker", "title", "call", "note"]).unwrap().len(),
            "chats" => [false, true].iter().map(|errors| listed(&index, sees, &Filter { errors: *errors, ..Filter::default() }).len()).sum(),
            "helpers" => names.iter().map(|name| index.helpers(sees, Harness::Pi, name).unwrap().len()).sum::<usize>(),
            "files_of" => names.iter().map(|name| index.files_of(sees, name).unwrap().len()).sum(),
            "newest" => index.newest(sees, &Filter::default(), 0, 100).unwrap().len(),
            "typed" => index.typed(sees, "/chats", &["marker"], 100).unwrap().len(),
            "chat" => names.iter().filter(|name| index.chat(sees, name).unwrap().is_some()).count(),
            "skill" => ["note_900", "note_901", "note_902"].iter().filter(|id| index.skill(sees, id).unwrap().is_some()).count(),
            "entries" => index.entries(sees).unwrap().len(),
            _ => snapshots.clone().sum(),
        })
    };
    // (whoever adds a question adds it here. `tables` only says which columns there are)
    let source = include_str!("../../src/sqlite/memory/ask.rs");
    let questions: Vec<&str> =
        source.split("    pub fn ").skip(1).filter(|it| it.contains("(&self")).filter_map(|it| it.split_once("(&self").filter(|(name, _)| !name.contains('('))).map(|it| it.0).collect();
    assert_eq!(questions.into_iter().filter(|name| *name != "tables").collect::<Vec<_>>(), everything);

    assert_eq!(asks(&Sees::nothing()), [0; 11]);
    // neither does a chat of one's own open anything if nobody has it, or if it is a project's
    for conversation in ["", "nobody has it", "known", "helper", "forgotten", "unproved", "old", "gone"] {
        let own = Some(OwnChat { sign_in: pi.sign_in.clone(), conversation: conversation.into() });
        assert_eq!(asks(&Sees { own, since: 0, ..Sees::nothing() }), [0; 11], "{conversation}");
    }
    let own = OwnChat { sign_in: pi.sign_in.clone(), conversation: "unknown".into() };
    assert_eq!(asks(&Sees { own: Some(own), since: 0, ..Sees::nothing() }), [3, 0, 3, 2, 1, 0, 1, 1, 0, 0, 6]);
    // the notes: everyone's, and what is nobody's only for who sees that, too
    let notes = |sees: Sees| index.search(&sees, &["note"], &Filter::default(), 0, 9).unwrap().len();
    let these = |owner| Sees { notes: Those::These(vec![owner]), ..Sees::nothing() };
    assert_eq!([these(Owner::Everyone), these(Owner::Unknown), Sees { notes: Those::All, ..Sees::nothing() }, Sees::everything()].map(notes), [1, 0, 1, 3]);
    // The user: everything that there is, but what isn't a chat, or is in a folder of nobody's. What is too old is only on the lists.
    let user = Sees { since: 5 * DAY, ..Sees::everything() };
    assert_eq!(all_listed(&index, &user).into_iter().collect::<BTreeSet<_>>(), ["forgotten", "known", "old", "unknown"].map(String::from).into());
    assert_eq!((finds(&index, &user, "call"), index.helpers(&user, Harness::Pi, "known").unwrap().len()), (3, 1));
}

/// So many chats, and each is read in so many steps, one piece in each.
const CHATS: usize = 40;
const STEPS: u64 = 8;
/// One builder does at most this many of them, and then waits for its end. So none gets through before it is killed, however fast.
const IN_A_LIFE: u64 = 32;
const BUILDER: &str = "DECKHAND_TEST_MEMORY_BUILDER";
fn theirs() -> (Root, Vec<Listed>) {
    let pi = root(Harness::Pi, "");
    let files = (0..CHATS).map(|n| file(&pi, &format!("c{n}"), n as i64 + 1)).collect();
    (pi, files)
}

/// Not a test: the program that [`whoever_is_killed_leaves_whole_steps`] starts, by this name.
#[test]
fn a_builder_of_its_own() {
    let Ok(folder) = std::env::var(BUILDER) else { return };
    let mut index = Index::open(folder.as_ref(), Duration::from_secs(20)).unwrap();
    let (pi, files) = theirs();
    let id = index.root(&pi, &pi.folder).unwrap().unwrap();
    let mut done = 0;
    for file in files.iter().rev() {
        while index.listed(id, file, 0).unwrap().1 {
            if done == IN_A_LIFE {
                std::thread::sleep(Duration::from_secs(60));
                return;
            }
            let at = index.so_far(id, file).unwrap().map_or(0, |so_far| so_far.at);
            let name = &file.conversation;
            let step = whole(id, file, chat(name, Some(project(name)), 10), vec![piece(Said::ByUser, at as u32 + 1, 10, &format!("word{at}"))]);
            let so_far = SoFar { at: at + 1, ..step.so_far };
            assert!(index.takes(&[Step { so_far, begins: at == 0, is_end: at + 1 == STEPS, ..step }], 0).unwrap());
            done += 1;
            std::io::stderr().write_all(b".").unwrap(); // (that isn't held back, as a line on the output would be)
        }
    }
}
#[test]
fn whoever_is_killed_leaves_whole_steps() {
    let folder = tempfile::tempdir().unwrap();
    let start = || {
        let mut builder = std::process::Command::new(std::env::current_exe().unwrap());
        builder.args(["--exact", "memory::a_builder_of_its_own"]).env(BUILDER, folder.path());
        builder.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::piped()).spawn().unwrap()
    };
    let (mut killed_at_work, mut n) = (0, 0);
    loop {
        let mut builder = start();
        // (after another number of steps each time, so in the middle of the next one. In the end there are fewer, and it finishes)
        let steps = 1 + n * 13 % (IN_A_LIFE - 1);
        let mut says = builder.stderr.take().unwrap();
        if says.read_exact(&mut vec![0; steps as usize]).is_ok() {
            builder.kill().unwrap();
        }
        let was_through = builder.wait().unwrap().success();
        let mut index = Index::open(folder.path(), Duration::from_secs(20)).unwrap();
        index.check().unwrap();
        let (pi, files) = theirs();
        let id = index.root(&pi, &pi.folder).unwrap().unwrap();
        let (all, left) = (CHATS, files.iter().filter(|file| index.listed(id, file, 0).unwrap().1).count());
        killed_at_work += u32::from(!was_through && left < all);
        if was_through && left == 0 {
            break;
        }
        n += 1;
        assert!(n < 2000, "it gets nowhere");
    }
    assert!(killed_at_work > 3, "it was killed at work {killed_at_work} times");
    let index = Index::open(folder.path(), Duration::ZERO).unwrap();
    let chats = index.chats(&Sees::everything(), &Filter::default(), 0, 100).unwrap();
    assert!(chats.len() == CHATS && chats.iter().all(|it| it.owner == Some(project(&it.conversation))));
    let mut all = index.snapshot(&Sees::everything(), None, ALL_OF_IT, &[], LIMITS).unwrap().0;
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
    (owners(), owners(), sign_ins, own, 0..9i64).prop_map(|(speech, calls, sign_ins, own, since)| {
        let own = own.map(|(n, harness, account)| OwnChat { sign_in: sign_in(HARNESSES[harness], ACCOUNTS[account]), conversation: format!("c{n}") });
        Sees { speech, calls, sign_ins, own, since: since * DAY, ..Sees::everything() }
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
        ..Filter::default()
    })
}

#[test]
fn everybody_finds_exactly_what_they_may_see() {
    everybody_finds(25);
}
#[test]
#[ignore = "the same for long: many more of them"]
fn everybody_finds_exactly_what_they_may_see_at_length() {
    everybody_finds(2000);
}
fn everybody_finds(cases: u32) {
    proptest!(ProptestConfig { cases, ..ProptestConfig::default() }, |(all in made(), sees in anyone(), filter in filter())| {
        let mut index = Index::in_memory();
        for (n, it) in all.iter().enumerate() {
            let root = Root { folder: format!("/root{n}"), ..root(HARNESSES[it.harness], ACCOUNTS[it.account]) };
            let name = format!("c{n}");
            let id = index.root(&root, &root.folder).unwrap().unwrap();
            let model = if it.model { "claude-opus-5" } else { "gpt" }.into();
            let chat = Chat { title: None, model, work: fails(it.failed.into()), ..chat(&name, Some(owner(it.owner)), it.day * DAY) };
            let pieces = vec![piece(Said::ByUser, 1, it.day * DAY, WORDS[it.said]), piece(Said::Call, 1, it.day * DAY, WORDS[it.called])];
            assert!(index.takes(&[whole(id, &file(&root, &name, it.day * DAY), chat, pieces)], 0).unwrap());
        }
        index.check().unwrap();
        // the reference: a row by itself. (Its own chat is only its own word, and opens nothing of a project.)
        let is_own = |n: usize, it: &Made| owner(it.owner) == Owner::Unknown && sees.own.as_ref().is_some_and(|own| own.conversation == format!("c{n}") && own.sign_in == sign_in(HARNESSES[it.harness], ACCOUNTS[it.account]));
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
            let has_word = |n: usize, it: &Made| it.day * DAY >= sees.since && (it.said == at && sees_speech(n, it) || it.called == at && sees_calls(n, it));
            let names = |filter: &Filter| sorted(found(&index, &sees, &[word], filter).into_iter().map(|(name, _)| name).collect());
            prop_assert_eq!(names(&filter), wanted(&filter, &has_word));
            // a filter only takes away
            let without = names(&Filter::default());
            prop_assert!(names(&filter).iter().all(|name| without.contains(name)));
            prop_assert_eq!(index.nowhere(&sees, &[word]).unwrap().is_empty(), !without.is_empty());
        }
        prop_assert_eq!(sorted(listed(&index, &sees, &filter)), wanted(&filter, &sees_speech));
        for (n, it) in all.iter().enumerate() {
            let name = format!("c{n}");
            prop_assert_eq!(index.files_of(&sees, &name).unwrap().len(), usize::from(sees_speech(n, it)));
            // (its work says whether they see its calls)
            let work = index.chat(&sees, &name).unwrap().map(|(chat, _)| chat.work.is_some());
            prop_assert_eq!(work, sees_speech(n, it).then(|| sees_calls(n, it)));
        }
        // and the same in what a query of theirs runs over
        let (mut snapshot, is_cut) = index.snapshot(&sees, None, ALL_OF_IT, &[], LIMITS).unwrap();
        let rows = snapshot.query("SELECT session_id, role, body FROM events ORDER BY 1, 2", || false).unwrap().rows.len();
        let events: usize = all.iter().enumerate().filter(|(_, it)| it.day * DAY >= sees.since).map(|(n, it)| usize::from(sees_speech(n, it)) + usize::from(sees_calls(n, it))).sum();
        prop_assert_eq!((rows, is_cut), (events, false));
    });
}

#[test]
fn a_query_runs_over_the_newest_chats_or_over_one() {
    let mut index = Index::in_memory();
    let pi = root(Harness::Pi, "");
    round(&mut index, &[(&pi, &[file(&pi, "one", 10), file(&pi, "two", 20)])], ALL, |name, _| {
        (chat(name, Some(project("p")), if name == "one" { 10 } else { 20 }), vec![piece(Said::ByUser, 1, 10, "word")])
    });
    let query = |only, most| {
        let (mut snapshot, is_cut) = index.snapshot(&Sees::everything(), only, Most { chats: most, entries: 9 }, &[], LIMITS).unwrap();
        let answer = snapshot.query("SELECT session_id, project, date FROM sessions ORDER BY date DESC", || false).unwrap();
        (answer.rows.len(), format!("{:?}", answer.rows), is_cut)
    };
    let (rows, text, is_cut) = query(None, 1);
    assert!(rows == 1 && is_cut && text.contains("two") && text.contains("/p") && text.contains("1970-01-01 00:00:20"), "{text}");
    let (rows, text, is_cut) = query(Some("one"), 1);
    assert!(rows == 1 && !is_cut && text.contains("one"), "{text}");
}

// ---- the reviews

#[test]
fn speech_alone_says_nothing_about_failed_calls() {
    let mut index = Index::in_memory();
    let pi = root(Harness::Pi, "");
    round(&mut index, &[(&pi, &[file(&pi, "one", 10)])], ALL, |name, _| {
        (Chat { work: fails(1), ..chat(name, Some(project("p")), 10) }, vec![piece(Said::ByUser, 1, 10, "alpha"), piece(Said::Call, 1, 10, "failure")])
    });
    let linked = Sees { calls: Those::These(vec![]), ..of_project("p") };
    let errors = Filter { errors: true, ..Filter::default() };
    assert_eq!(listed(&index, &Sees::everything(), &errors), ["one"]);
    assert_eq!(index.chats(&linked, &Filter::default(), 0, 5).unwrap()[0].work, None);
    assert!(listed(&index, &linked, &errors).is_empty());
    assert!(found(&index, &linked, &["alpha"], &errors).is_empty());
    let mut snapshot = index.snapshot(&linked, None, ALL_OF_IT, &[], LIMITS).unwrap().0;
    assert!(snapshot.query("SELECT 1 FROM sessions WHERE failed_calls > 0", || false).unwrap().rows.is_empty());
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
    let pi = root(Harness::Pi, "");
    assert!(failed && index.is_lost() && index.root(&pi, &pi.folder).is_err());
}

/// Whoever has it built anew wants nothing of the old one left: it is what they do when something is in it that mustn't be. (Its `-shm` has
/// numbers alone, and is looked at all the same.)
#[test]
fn a_rebuild_leaves_nothing_of_the_old_file_wherever_it_is_killed() {
    const ENDS: [&str; 3] = ["", "-wal", "-shm"];
    let has = |folder: &Path| {
        let has = |end: &&str| std::fs::read(folder.join(format!("memory-index.db{end}"))).is_ok_and(|bytes| bytes.windows(6).any(|part| part == b"quartz"));
        ENDS.iter().filter(|end| has(end)).count()
    };
    let folder = tempfile::tempdir().unwrap();
    let mut index = Index::open(folder.path(), Duration::ZERO).unwrap();
    let pi = root(Harness::Pi, "");
    let mut n = 0;
    // (until it is in the file and in its log)
    while has(folder.path()) < 2 {
        n += 1;
        assert!(n < 50, "its log is never moved into the file");
        let text = format!("quartz {}", format!("{} ", "x".repeat(200)).repeat(1700));
        round(&mut index, &[(&pi, &[file(&pi, "one", n)])], ALL, |name, _| (chat(name, None, 10), vec![piece(Said::ByUser, 1, 10, &text)]));
    }
    // killed after each of them, in their order
    for gone in 1..=ENDS.len() {
        let killed = tempfile::tempdir().unwrap();
        let name = |end: &str| format!("memory-index.db{end}");
        ENDS[gone..].iter().for_each(|end| assert!(std::fs::copy(folder.path().join(name(end)), killed.path().join(name(end))).is_ok()));
        let index = Index::open(killed.path(), Duration::ZERO).unwrap();
        index.check().unwrap();
        assert_eq!((has(killed.path()), finds(&index, &Sees::everything(), "quartz")), (0, 0), "after {gone}");
    }
    index.begin_again().unwrap();
    index.check().unwrap();
    assert_eq!((has(folder.path()), finds(&index, &Sees::everything(), "quartz")), (0, 0));
}

#[test]
fn the_previous_hiding_rules_are_not_good_enough_for_an_unchanged_file() {
    let folder = tempfile::tempdir().unwrap();
    let pi = root(Harness::Pi, "");
    let reads = |index: &mut Index| round(index, &[(&pi, &[file(&pi, "one", 10)])], ALL, |name, _| (chat(name, Some(project("p")), 10), vec![piece(Said::ByUser, 1, 10, "ada@canary.example")])).len();
    let open = || Index::open(folder.path(), Duration::ZERO).unwrap();
    assert_eq!((reads(&mut open()), reads(&mut open())), (1, 0));
    let old = rusqlite::Connection::open(folder.path().join("memory-index.db")).unwrap();
    old.pragma_update(None, "user_version", 1).unwrap();
    drop(old);
    let mut index = open();
    assert_eq!((finds(&index, &Sees::everything(), "canary"), reads(&mut index)), (0, 1));
}

/// Also before anybody has made room: with the next question.
#[test]
fn age_belongs_to_the_chat_not_its_file_and_holds_for_every_word_of_it() {
    let mut index = Index::in_memory();
    let pi = root(Harness::Pi, "");
    let mut reads = |since: i64| {
        round(&mut index, &[(&pi, &[file(&pi, "old", 10 * DAY), file(&pi, "recent", DAY)])], Keeps { since, ..ALL }, |name, _| {
            let ended = if name == "old" { DAY } else { 10 * DAY };
            let chat = Chat { title: Some(format!("{name}title").into()), ..chat(name, None, ended) };
            (chat, vec![piece(Said::Call, 0, ended, &format!("{name}tool")), piece(Said::ByUser, 1, ended, &format!("{name}body"))])
        });
        let sees = Sees { since: 5 * DAY, ..Sees::everything() };
        assert_eq!(all_listed(&index, &sees), ["recent", "old"]);
        for suffix in ["title", "tool", "body"] {
            let words = ["old", "recent"].map(|name| format!("{name}{suffix}"));
            assert_eq!(words.each_ref().map(|word| finds(&index, &sees, word)), [0, 1], "{suffix}");
            assert_eq!(index.nowhere(&sees, &[&words[0], &words[1]]).unwrap(), [&*words[0]]);
        }
        assert_eq!(index.snapshot(&sees, None, ALL_OF_IT, &[], LIMITS).unwrap().0.query("SELECT 1 FROM events", || false).unwrap().rows.len(), 2);
    };
    reads(0);
    reads(5 * DAY);
}

/// Its file is new, and its last word isn't. (Whoever sees everything finds nothing either: its text was never kept.)
#[test]
fn a_known_expired_chat_is_never_published_by_a_recent_copy() {
    let mut index = Index::in_memory();
    let pi = root(Harness::Pi, "");
    round(&mut index, &[(&pi, &[file(&pi, "old", 10 * DAY)])], Keeps { since: 5 * DAY, ..ALL }, |name, _| (chat(name, None, DAY), vec![piece(Said::ByUser, 1, DAY, "expiredmarker")]));
    let all = Sees::everything();
    assert_eq!((all_listed(&index, &all), finds(&index, &all, "expiredmarker")), (vec!["old".to_owned()], 0));
    assert_eq!(index.nowhere(&all, &["expiredmarker"]).unwrap(), ["expiredmarker"]);
}

/// The oldest go first, and what isn't at the end of its line yet counts like anything else.
#[test]
fn no_more_pieces_are_kept_than_the_ceiling_says() {
    let mut index = Index::in_memory();
    let pi = root(Harness::Pi, "");
    let files: Vec<_> = (1..=20).map(|n| file(&pi, &format!("c{n}"), n)).collect();
    let mut reads = |pieces: u64| {
        let keeps = Keeps { since: 0, pieces };
        let read = round(&mut index, &[(&pi, &files)], keeps, |name, _| {
            let pieces = (1..=9).map(|turn| Piece { is_open: turn == 9, ..piece(Said::ByUser, turn, 10, "word") }).collect();
            (Chat { title: None, ..chat(name, None, name[1..].parse().unwrap()) }, pieces)
        });
        let sees = Sees { since: index.since(&keeps).unwrap(), ..Sees::everything() };
        let all = found(&index, &sees, &["word"], &Filter::default());
        assert!(all.iter().all(|(name, _)| name[1..].parse::<usize>().unwrap() > 20 - all.len()), "{all:?}");
        (read.len(), all.len(), all_listed(&index, &sees).len())
    };
    // (each has nine, and the place of a title)
    assert_eq!(reads(200), (20, 20, 20));
    assert_eq!(reads(199), (0, 19, 20));
    assert_eq!(reads(50), (0, 5, 20));
    // and what there is no room for isn't read again each time
    assert_eq!(reads(50), (0, 5, 20));
    assert_eq!(reads(65), (1, 6, 20));
    assert_eq!(reads(9), (0, 0, 20));
}

/// The folders that nobody has any more take no place from the others, also while their texts are there. And what is in none, like a note, is
/// nothing that they had.
#[test]
fn a_folder_that_went_counts_for_nothing() {
    let folder = tempfile::tempdir().unwrap();
    let mut index = Index::open(folder.path(), Duration::ZERO).unwrap();
    let (pi, x) = (root(Harness::Pi, ""), root(Harness::Codex, "/x"));
    let (old, new) = ([file(&pi, "old", 10)], [file(&x, "new", 20)]);
    let keeps = Keeps { since: 0, pieces: 3 };
    round(&mut index, &[(&pi, &old), (&x, &new)], keeps, |name, _| (chat(name, None, if name == "old" { 10 } else { 20 }), vec![piece(Said::ByUser, 1, 10, "word")]));
    assert!(index.since(&keeps).unwrap() > 10);
    assert_eq!(index.begins(std::slice::from_ref(&pi), &keeps, false).unwrap(), 0);
    let note = "INSERT INTO reading (owner, path, disk, file, size, modified, at, ends, is_end, has_text, pieces, reader) VALUES (x'0011223344556677', 'note_1', 0, 0, 0, 0, 0, x'', 1, 1, 90000, '')";
    rusqlite::Connection::open(folder.path().join("memory-index.db")).unwrap().execute(note, []).unwrap();
    index.begins(&[], &keeps, false).unwrap();
    assert_eq!(all_listed(&index, &Sees::everything()), [""; 0]);
    let notes: i64 = rusqlite::Connection::open(folder.path().join("memory-index.db")).unwrap().query_row("SELECT count(*) FROM reading WHERE root IS NULL", [], |row| row.get(0)).unwrap();
    assert_eq!(notes, 1, "it was thrown away with them");
}

/// More goes than stays: then the file goes, before anybody deletes any of it row by row. (`begins` says so once.)
#[test]
fn if_most_of_it_goes_all_is_made_anew() {
    most_of_it_goes(10, |index| index.with_many(500));
}
#[test]
#[ignore = "the same for long: with as many pieces as are many for the user"]
fn if_most_of_very_much_goes_all_is_made_anew() {
    most_of_it_goes(1000, |index| index);
}
/// `unit`: 50 of these are not many yet, and 51 are.
fn most_of_it_goes(unit: usize, made: fn(Index) -> Index) {
    let (pi, x) = (root(Harness::Pi, ""), root(Harness::Codex, "/x"));
    // so many units of pieces in the folder that goes, and in the one that stays
    for (goes, stays, is_anew) in [(50, 1, false), (51, 52, false), (51, 10, true)] {
        let mut index = made(Index::in_memory());
        let many = |name: &str, _: &SignIn| {
            let units = if name == "goes" { goes } else { stays };
            (Chat { title: None, ..chat(name, None, 10) }, vec![piece(Said::ByUser, 1, 10, "word"); units * unit - 1])
        };
        let (a, b) = ([file(&pi, "goes", 10)], [file(&x, "stays", 10)]);
        let ids = [&pi, &x].map(|root| index.root(root, &root.folder).unwrap().unwrap());
        for (id, file) in [(ids[0], &a[0]), (ids[1], &b[0])] {
            let (chat, pieces) = many(&file.conversation, &pi.sign_in);
            assert!(index.takes(&[whole(id, file, chat, pieces)], 0).unwrap());
        }
        // (it is said once more as the next round begins, whoever has begun with it)
        for _ in 0..2 {
            index.begins(std::slice::from_ref(&x), &ALL, false).unwrap();
            assert_eq!(finds(&index, &Sees::everything(), "word"), usize::from(!is_anew), "{goes} {stays}");
            assert_eq!(index.sweeps(0, 250).unwrap(), !is_anew);
        }
    }
}

/// **An index is as good as the rules that made it.** If one of these changes, whoever has an older index has to get a new one.
#[test]
fn whoever_changes_what_goes_into_the_index_counts_up_its_number() {
    /// The number, and what the rules give: it goes with that number alone.
    const RULES: (usize, &str) = (12, "308584da8cf8655e");
    let mut gives = vec![deckhand_files::sqlite::memory::INDEX.steps.concat()];
    // a chat of each harness, with something of all that is told apart in it
    let secret = concat!("gh", "p_0123456789abcdefghijABCDEFGHIJ012345");
    let texts =
        ["<command-name>/clear</command-name>".into(), format!(concat!("Why does {} stop? Ask ada@canary.example. {{\"tok", "en\": [\"one\", \"two\"]}}"), secret), "It has no table. ".repeat(200)];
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
    gives.push(hidden_with_addresses(&include_str!("../../src/secrets/tests.rs").replace("\", \"", "")).into_owned());
    assert!(gives.iter().all(|it| !it.contains(secret)));

    let hash = gives.iter().fold(sha2_16(""), |before, it| sha2_16(&format!("{before}{it}")));
    let is = (MADE_BY, &*hash);
    assert!(is == RULES, "what goes into the index has changed: count up `MADE_BY`, and put the number and {hash:?} here. (If only an example is new, the number stays: {is:?}, {RULES:?})");
}

// ---- the core's own rows

const FACTS: NoteFacts = NoteFacts { revision: [1, 2, 3, 4], is_pinned: true, is_locked: false };
fn note(id: &str, version: u64, owner: Owner, text: &str) -> Own {
    Own { id: id.into(), version: version.to_string(), owner, title: String::new(), text: text.into(), at: 10, note: Some(FACTS) }
}
/// The core's rows, as a core would tell of them and bring them.
#[derive(Clone, Debug, Default)]
struct Rows {
    of: u8,
    notes: std::collections::BTreeMap<String, (u64, usize)>,
    /// Its entries, which say what the numbers are, and what was forgotten by which change.
    entries: Vec<usize>,
    gone: std::collections::BTreeMap<u64, usize>,
}
impl Rows {
    fn timeline(&self) -> Timeline {
        Timeline { length: self.entries.len() as u32, gone_by: self.gone.keys().map(u64::to_string).collect() }
    }
    fn is_gone(&self, word: usize) -> bool {
        self.gone.values().any(|gone| *gone == word)
    }
    /// Until the index lacks nothing, some entries at a time. How often it was asked.
    fn follow(&mut self, index: &mut Index, mut during: Option<(u64, usize)>) -> usize {
        let of = format!("store{}", self.of);
        let notes = self.notes.iter().map(|(id, (version, _))| (id.clone(), version.to_string())).collect();
        for n in 1.. {
            let timelines = if self.entries.is_empty() { [].into() } else { [("tl_1".to_owned(), self.timeline())].into() };
            let lacks = index.follows(&of, &notes, &timelines).unwrap();
            index.check().unwrap();
            if let Some((change, word)) = during.take() {
                self.gone.insert(change, word);
            } else if lacks == Default::default() {
                return n;
            }
            let brings: Vec<_> = lacks.notes.iter().map(|id| note(id, self.notes[id].0, project("p"), WORDS[self.notes[id].1])).collect();
            index.takes_own(&of, &brings).unwrap();
            for (id, changes) in &lacks.gone_by {
                let gone: Vec<_> = changes.iter().map(|change| WORDS[self.gone[&change.parse().unwrap()]]).collect();
                index.entries_go(&of, id, changes, |_, text| gone.contains(&text)).unwrap();
            }
            for (id, from) in &lacks.entries {
                let upto = (*from + 2).min(self.entries.len() as u32);
                let all: Vec<_> = (*from..upto).filter(|n| !self.is_gone(self.entries[*n as usize])).map(|n| (n, 10, WORDS[self.entries[n as usize]].to_owned())).collect();
                index.takes_entries(&of, id, &self.timeline(), &all, (*from, upto)).unwrap();
            }
            assert!(n < 50, "it never has it all: {lacks:?}");
        }
        unreachable!()
    }
    /// What a search is to find.
    fn has(&self, word: usize) -> (Vec<String>, Vec<u32>) {
        let notes = self.notes.iter().filter(|(_, it)| it.1 == word).map(|(id, _)| id.clone()).collect();
        (notes, (0..self.entries.len() as u32).filter(|n| self.entries[*n as usize] == word && !self.is_gone(word)).collect())
    }
}
#[derive(Clone, Debug)]
enum Happens {
    Note(usize, usize),
    NoteGoes(usize),
    Entry(usize),
    Forgotten(usize),
    Undone,
    OlderStore,
    Rebuilt,
    Asked,
    DuringSync(usize),
}

fn changes() -> impl Strategy<Value = Vec<Happens>> {
    prop::collection::vec(
        prop_oneof![
            3 => (0..3usize, 0..3usize).prop_map(|(n, word)| Happens::Note(n, word)),
            1 => (0..3usize).prop_map(Happens::NoteGoes),
            4 => (0..3usize).prop_map(Happens::Entry),
            2 => (0..3usize).prop_map(Happens::Forgotten),
            1 => Just(Happens::Undone),
            1 => Just(Happens::OlderStore),
            1 => Just(Happens::Rebuilt),
            3 => Just(Happens::Asked),
            2 => (0..3usize).prop_map(Happens::DuringSync),
        ],
        1..20,
    )
}
proptest! {
    #![proptest_config(ProptestConfig { cases: 24, ..ProptestConfig::default() })]
    #[test]
    fn the_index_follows_the_cores_rows(all in changes()) { follows(all)?; }
}
proptest! {
    #![proptest_config(ProptestConfig { cases: 150, ..ProptestConfig::default() })]
    #[test]
    #[ignore = "the same for long: more changes during a sync"]
    fn the_index_follows_the_cores_rows_for_long(all in changes()) { follows(all)?; }
}
/// Whatever happens to them, and whenever it is asked: it finds what there is then, and nothing else.
fn follows(all: Vec<Happens>) -> Result<(), TestCaseError> {
    let (mut index, mut rows, mut change) = (Index::in_memory(), Rows::default(), 0);
    let mut before = vec![rows.clone()];
    let race = [Happens::Entry(0), Happens::Entry(1), Happens::Asked, Happens::Forgotten(0), Happens::DuringSync(1)];
    for it in all.into_iter().chain(race).chain([Happens::Asked]) {
        change += 1;
        match it {
            Happens::Note(n, word) => _ = rows.notes.insert(format!("note_{n}"), (change, word)),
            Happens::NoteGoes(n) => _ = rows.notes.remove(&format!("note_{n}")),
            Happens::Entry(word) => rows.entries.push(word),
            Happens::Forgotten(word) => _ = rows.gone.insert(change, word),
            Happens::Undone => _ = rows.gone.pop_last(),
            // (its changes get the same numbers again, for others: only its name says that it is another)
            Happens::OlderStore => {
                rows = Rows { of: rows.of + 1, ..before[before.len() / 2].clone() };
                change = rows.notes.values().map(|it| it.0).chain(rows.gone.keys().copied()).max().unwrap_or(0);
            }
            Happens::Rebuilt => index.begin_again().unwrap(),
            Happens::Asked | Happens::DuringSync(_) => {
                let during = if let Happens::DuringSync(word) = it { Some((change, word)) } else { None };
                rows.follow(&mut index, during);
                for (word, text) in WORDS.iter().enumerate() {
                    let hits = index.search(&Sees::everything(), &[text], &Filter::default(), 0, 100).unwrap();
                    let mut notes: Vec<_> = hits.iter().filter(|hit| hit.what == What::Note).map(|hit| hit.id.clone().unwrap()).collect();
                    let mut entries: Vec<_> = hits.iter().filter(|hit| hit.what == What::Entry).map(|hit| hit.turn).collect();
                    notes.sort();
                    entries.sort_unstable();
                    prop_assert_eq!((notes, entries), rows.has(word));
                }
            }
        }
        before.push(rows.clone());
    }
    Ok(())
}

/// Notes, skills and entries go by whose they are, in each question.
#[test]
fn the_cores_rows_are_for_whom_they_are() {
    let mut index = Index::in_memory();
    let owners = [Owner::Everyone, project("p"), project("q"), Owner::Unknown];
    let id = |kind: &str, n: usize| format!("{kind}_{n}");
    let both = |n: usize, owner: &Owner| {
        [note(&id("note", n), 1, owner.clone(), "marker"), Own { note: None, title: "Deploy".into(), text: "marker ".repeat(500), ..note(&id("skill", n), 1, owner.clone(), "") }]
    };
    let all: Vec<_> = owners.iter().enumerate().flat_map(|(n, owner)| both(n, owner)).collect();
    index.takes_own("s", &all).unwrap();
    for id in ["tl_p", "tl_q"] {
        let now = Timeline { length: 2, ..Timeline::default() };
        index.takes_entries("s", id, &now, &[(0, 10, "marker".into()), (1, 20, "marker too".into())], (0, 2)).unwrap();
    }
    index.check().unwrap();
    for seen in 0..16usize {
        for nobodys in [false, true] {
            let is_seen = |n: usize| seen >> n & 1 == 1 && (nobodys || n != 3);
            let those = Those::These((0..4).filter(|n| seen >> n & 1 == 1).map(|n| owners[n].clone()).collect());
            let timelines: Vec<_> = [(1, "tl_p"), (2, "tl_q")].iter().filter(|(n, _)| is_seen(*n)).map(|(_, id)| (*id).to_owned()).collect();
            let entries = timelines.len() * 2;
            let sees = Sees { notes: those.clone(), skills: those, nobodys, timelines: Those::These(timelines), since: 0, ..Sees::nothing() };
            let so_many = (0..4).filter(|n| is_seen(*n)).count();
            for only in [None, Some(What::Speech), Some(What::Note), Some(What::Skill), Some(What::Entry)] {
                let is = match only {
                    None => 2 * so_many + entries,
                    Some(What::Note | What::Skill) => so_many,
                    Some(What::Entry) => entries,
                    _ => 0,
                };
                let filter = Filter { only, ..Filter::default() };
                assert_eq!([index.search(&sees, &["marker"], &filter, 0, 99).unwrap().len(), index.newest(&sees, &filter, 0, 99).unwrap().len()], [is; 2], "{sees:?} {only:?}");
            }
            let of_p = Filter { owner: Some(project("p")), timelines: vec!["tl_p".into()], ..Filter::default() };
            assert_eq!(index.search(&sees, &["marker"], &of_p, 0, 99).unwrap().len(), if is_seen(1) { 4 } else { 0 });
            assert!(index.search(&sees, &["marker"], &Filter { harness: Some(Harness::Pi), ..of_p }, 0, 99).unwrap().is_empty(), "what is of a harness is a chat");
            assert_eq!(index.nowhere(&sees, &["marker"]).unwrap().is_empty(), so_many + entries > 0);
            assert_eq!(index.entries(&sees).unwrap().len(), entries);
            (0..4).for_each(|n| assert_eq!(index.skill(&sees, &id("skill", n)).unwrap(), is_seen(n).then(|| ("Deploy".into(), "marker ".repeat(500), 10))));
            assert_eq!(index.skill(&sees, "note_1").unwrap(), None, "a note is no skill");
            let block = Block { timeline: "tl_p".into(), first: 0, last: 1, summary: Some("both".into()) };
            let (mut copy, is_cut) = index.snapshot(&sees, None, Most { chats: 9, entries: 1 }, std::slice::from_ref(&block), LIMITS).unwrap();
            let rows = ["notes", "timeline_entries", "timeline_blocks"].map(|table| copy.query(&format!("SELECT * FROM {table}"), || false).unwrap().rows.len());
            assert_eq!((rows, is_cut), ([so_many, entries.min(1), 1], entries > 1));
        }
    }
    // the newest entry comes first, and a secret in one is in none
    let secret = concat!("gh", "p_0123456789abcdefghijABCDEFGHIJ012345");
    let now = Timeline { length: 3, ..Timeline::default() };
    index.takes_entries("s", "tl_p", &now, &[(2, 30, format!("marker {secret}"))], (2, 3)).unwrap();
    let newest = index.newest(&Sees::everything(), &Filter { only: Some(What::Entry), ..Filter::default() }, 0, 1).unwrap().remove(0);
    assert!((newest.turn, newest.id.as_deref()) == (2, Some("tl_p")) && !newest.text.contains(secret), "{newest:?}");
    // (somebody else was faster: what is in stays, and nothing is twice)
    index.takes_entries("s", "tl_p", &now, &[(2, 30, "another".into())], (2, 3)).unwrap();
    assert_eq!(index.entries(&Sees::everything()).unwrap().len(), 5);
}

/// Whoever types into the search of old chats finds those of that very folder, in which all of it was said.
#[test]
fn what_is_typed_finds_chats_by_all_of_the_words() {
    let mut index = Index::in_memory();
    let pi = root(Harness::Pi, "");
    let names: Vec<String> = (0..60).map(|n| format!("c{n}")).chain(["elsewhere", "tool", "half", "helper"].map(String::from)).collect();
    let mut files: Vec<_> = names.iter().map(|name| file(&pi, name, 10)).collect();
    files.last_mut().unwrap().parent = Some(files[0].path.clone());
    let other = root(Harness::Pi, "/second");
    round(&mut index, &[(&pi, &files), (&other, &[file(&other, "c59", 10)])], ALL, |name, _| {
        let folder = if name == "elsewhere" { "/chats/site" } else { "/chats" };
        let pieces = match name {
            "tool" => vec![piece(Said::ByUser, 1, 1, "alpha"), piece(Said::Call, 1, 1, "alpha beta")],
            "half" => vec![piece(Said::ByUser, 1, 1, "alpha")],
            // (each word in a text of its own, many times, is one hit; both in one are what is looked for)
            _ => vec![piece(Said::ByUser, 1, 1, "alpha and beta"), piece(Said::ByAgent, 2, 1, "beta alpha")],
        };
        let ended = name.strip_prefix('c').and_then(|n| n.parse().ok()).unwrap_or(99);
        (Chat { folder: Some(folder.into()), ..chat(name, None, ended) }, pieces)
    });
    let typed = |sees: &Sees, words: &[&str]| index.typed(sees, "/chats", words, 50).unwrap().into_iter().map(|it| it.conversation).collect::<Vec<_>>();
    let all = Sees::everything();
    assert_eq!(typed(&all, &["alpha", "beta"]), (10..60).rev().map(|n| format!("c{n}")).collect::<Vec<_>>());
    assert_eq!((typed(&all, &[]).len(), typed(&all, &["alpha", "gamma"]).len(), typed(&Sees::nothing(), &["alpha"]).len()), (0, 0, 0));
}

/// A chat that nobody has read yet is on the list by its file, and only for who sees everything.
#[test]
fn a_chat_that_nobody_has_read_is_on_the_list() {
    let mut index = Index::in_memory();
    let pi = root(Harness::Pi, "");
    let id = index.root(&pi, &pi.folder).unwrap().unwrap();
    let [old, new] = [file(&pi, "old", 10), file(&pi, "new", 20)];
    let mut helper = file(&pi, "helper", 30);
    helper.parent = Some(old.path.clone());
    for file in [&old, &new, &helper] {
        assert_eq!(index.listed(id, file, 0).unwrap(), (None, true));
    }
    let list = |index: &Index, sees: &Sees| index.chats(sees, &Filter::default(), 0, 9).unwrap().into_iter().map(|it| (it.conversation, it.ended)).collect::<Vec<_>>();
    let (all, theirs) = (Sees::everything(), Sees { speech: Those::These(vec![Owner::Unknown, project("p")]), ..Sees::everything() });
    assert_eq!(list(&index, &all), [("new".into(), 20), ("old".into(), 10)]);
    assert_eq!(index.chat(&all, "new").unwrap().unwrap().1.is, new);
    assert!(list(&index, &theirs).is_empty() && index.chat(&theirs, "new").unwrap().is_none());
    for filter in [
        Filter { model: Some("opus".into()), ..Filter::default() },
        Filter { errors: true, ..Filter::default() },
        Filter { since: Some(21), ..Filter::default() },
        Filter { harness: Some(Harness::Claude), ..Filter::default() },
    ] {
        assert!(index.chats(&all, &filter, 0, 9).unwrap().is_empty(), "{filter:?}");
    }
    // once it is read it is there once, by what it says itself
    assert!(index.takes(&[whole(id, &new, chat("new", Some(project("p")), 5), vec![])], 0).unwrap());
    assert_eq!((list(&index, &all), list(&index, &theirs)), (vec![("old".into(), 10), ("new".into(), 5)], vec![("new".into(), 5)]));
    index.begins(std::slice::from_ref(&pi), &ALL, false).unwrap();
    assert_eq!(list(&index, &all), [("new".into(), 5)], "the next round says anew which there are");
}

#[test]
fn a_new_part_cannot_speak_for_its_predecessor() {
    let mut index = Index::in_memory();
    let split = (1 << 18) - 1;
    let old = Timeline { length: split, gone_by: ["10".into()].into() };
    let now = Timeline { length: split + 1, gone_by: ["20".into()].into() };
    index.takes_entries("store", "tl", &old, &[(0, 10, "stale".into())], (0, split)).unwrap();
    index.takes_entries("store", "tl", &now, &[(split, 11, "new".into())], (split, split + 1)).unwrap();
    let lacks = index.follows("store", &Default::default(), &[("tl".into(), now)].into()).unwrap();
    assert_eq!(lacks.entries, [("tl".to_owned(), 0)]);
}
