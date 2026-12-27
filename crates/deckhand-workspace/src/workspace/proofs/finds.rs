//! Finding files by their names, and what is in them.

use deckhand_protocol::{
    command::files::{FileFind, FileFindReply, FileSearch, FileTreeCollapseAll, FileTreeFilter, FileTreePage, FileTreeSetRoot},
    text::Text,
    view::{FileTreeView, SearchView},
};

use super::{
    trees::{self, a_window, lists, view},
    *,
};
use crate::engine::{Event, io::Where};
use crate::workspace::Workspace;

fn hunts(desk: &mut Desk) {
    lists(desk);
    while let Some(job) = ["Finds", "Searches"].into_iter().find(|job| desk.is_at_work(job)) {
        desk.works(job);
    }
    lists(desk);
}
pub(crate) fn find(desk: &mut Desk, who: &mut Someone, ask: FileFind) -> Result<(Vec<String>, u64), ErrorCode> {
    answer(desk, who, ask).map(|it| (it.paths, it.more.get()))
}
fn answer(desk: &mut Desk, who: &mut Someone, ask: FileFind) -> Result<FileFindReply, ErrorCode> {
    desk.hears(who);
    desk.asks(who, ask);
    hunts(desk);
    let answer = desk.hears(who).into_iter().find_map(|it| match it {
        CoreMessage::Finished(it) => Some(it.answer),
        CoreMessage::Result(deckhand_protocol::message::ResultMessage { result: Said::Final(it), .. }) => Some(it.answer),
        _ => None,
    });
    let reply: FileFindReply = answer.expect("it has ended").read::<FileFind>().map_err(|why| why.code())?;
    assert!(!reply.loading);
    Ok(reply)
}
pub(crate) fn ask(root: &std::path::Path, query: &str) -> FileFind {
    FileFind { query: Line::new(query).unwrap(), root: Some(arg(root.to_str().unwrap())), limit: None }
}
/// In the project that is chosen.
fn looks_for(query: &str) -> FileFind {
    FileFind { root: None, ..ask(std::path::Path::new("/"), query) }
}
fn filter(desk: &mut Desk, who: &mut Someone, text: &str) -> FileTreeView {
    does(desk, who, FileTreeFilter { text: Line::new(text).unwrap() }).unwrap();
    hunts(desk);
    view(desk, who)
}
fn names(view: &FileTreeView) -> Vec<&str> {
    view.tree.rows.iter().map(|row| &*row.name).collect()
}
pub(crate) fn search(desk: &mut Desk, who: &mut Someone, text: &str) -> Option<SearchView> {
    does(desk, who, FileSearch { text: Text::new(text).unwrap() }).unwrap();
    hunts(desk);
    view(desk, who).search
}

/// v1's `find_files_filters_like_the_tree`: the same files, however somebody looks for them.
#[test]
fn what_is_found_fits_every_word_and_is_no_secret() {
    let mut desk = Desk::new();
    let disk = files(&desk);
    ["src/main.odin", "src/main_test.odin", "docs/main.md", "docs/remain.md", "node_modules/main.js", ".git/main"].iter().for_each(|file| disk.put(format!("/w/site/{file}"), ""));
    let mut window = a_window(&mut desk, "/w/site");
    let main = ["docs/main.md", "src/main.odin", "src/main_test.odin", "docs/remain.md"];
    let sorted = |mut all: Vec<String>| {
        all.sort();
        all
    };
    let (paths, more) = find(&mut desk, &mut window, looks_for("main")).unwrap();
    assert_eq!((paths.last().unwrap().as_str(), more), ("docs/remain.md", 0), "where a word begins counts more");
    assert_eq!(sorted(paths), sorted(main.map(String::from).into()));
    let (paths, more) = find(&mut desk, &mut window, FileFind { limit: deckhand_protocol::number::Positive::new(1), ..looks_for("MAIN odin") }).unwrap();
    assert_eq!((paths.len(), more), (1, 1));
    assert_eq!(find(&mut desk, &mut window, looks_for("dkmd")), Ok((vec![], 0)));
    assert_eq!(find(&mut desk, &mut window, looks_for("dcrmd")).unwrap().0, ["docs/remain.md"], "its letters in this order");
    assert_eq!(find(&mut desk, &mut window, looks_for(" ")), Err(ErrorCode::BadArguments));
    let outside = FileFind { root: Some(arg("/w/elsewhere")), ..looks_for("main") };
    assert_eq!(find(&mut desk, &mut window, outside), Err(ErrorCode::OutsideProject));

    // The tree's filter is the same, with a row for each.
    let seen = filter(&mut desk, &mut window, "main odin");
    assert_eq!((names(&seen), seen.tree.rows[0].path.clone().unwrap().to_string(), seen.tree.loading), (vec!["src/main.odin", "src/main_test.odin"], "/w/site/src/main.odin".into(), false));
    // A file that comes shows, and one that went doesn't.
    disk.put("/w/site/main.odin", "");
    disk.delete("/w/site/src/main.odin");
    desk.turn(Event::OnDisk(Where::In([place("/w/site")].into())));
    hunts(&mut desk);
    assert_eq!(names(&view(&mut desk, &mut window)), ["main.odin", "src/main_test.odin"]);
    let folders = filter(&mut desk, &mut window, "");
    assert_eq!(names(&folders), ["docs", "node_modules", "src", "main.odin"]);
}
/// Somebody types on while a worker looks, and the answers come in any order.
#[test]
fn only_what_was_typed_last_shows() {
    for first in [0, 1] {
        let mut desk = Desk::new();
        let disk = files(&desk);
        ["one.txt", "two.txt"].iter().for_each(|file| disk.put(format!("/w/site/{file}"), ""));
        let mut window = a_window(&mut desk, "/w/site");
        for text in ["one", "two"] {
            does(&mut desk, &mut window, FileTreeFilter { text: Line::new(text).unwrap() }).unwrap();
        }
        assert!(view(&mut desk, &mut window).tree.loading);
        let slots: Vec<_> = desk.there.0.borrow().jobs.keys().copied().collect();
        // (how many run at once is the pool's matter)
        desk.works_in(slots[first % slots.len()], false);
        assert!(!names(&view(&mut desk, &mut window)).contains(&"one.txt"));
        hunts(&mut desk);
        let seen = view(&mut desk, &mut window);
        assert_eq!((names(&seen), seen.tree.loading), (vec!["two.txt"], false));
    }
}
/// v1's `ui_search` tests, and `view_stream_mod_never_gets_the_users_diff_or_search`.
#[test]
fn a_search_finds_each_line_and_tells_only_whoever_searched() {
    let mut desk = Desk::new();
    let disk = files(&desk);
    disk.put("/w/site/a.txt", "first\nthe Needle, and a needle\nlast needle");
    disk.put("/w/site/binary", "needle\0");
    disk.put("/w/site/.env", "needle");
    disk.put("/w/site/keys/id_rsa", "needle");
    disk.put("/w/outside/o.txt", "needle");
    disk.link("/w/site/link.txt", "/w/outside/o.txt");
    let [_] = projects(&mut desk, ["/w/other"]);
    disk.put("/w/other/many.txt", "x needle\n".repeat(250));
    let mut window = a_window(&mut desk, "/w/site");
    let hits = |found: &SearchView| found.hits.iter().map(|hit| (hit.path.clone(), hit.line, hit.text.clone())).collect::<Vec<_>>();
    let found = search(&mut desk, &mut window, "needle").unwrap();
    assert_eq!(hits(&found), [("a.txt".into(), 2, "the Needle, and a needle".into()), ("a.txt".into(), 3, "last needle".into())]);
    assert_eq!((found.loading, found.more.get(), found.text.as_str()), (false, 0, "needle"));

    let mut plugin = desk.plugin("sees", &[deckhand_protocol::plugin::PluginCapability::ReadState]);
    let mut script = desk.program(crate::engine::testing::for_script());
    let mut browser = desk.browser();
    for who in [&mut plugin, &mut script, &mut browser] {
        desk.watch(who, &[ViewName::FileTree]);
        lists(&mut desk);
        desk.hears(who);
        let seen = who.views.views().file_tree.clone();
        assert!(seen.is_none_or(|it| it.search.is_none() && it.diff.is_none()));
    }
    // It stops at 200.
    let other = desk.model()[Workspace].projects.iter().find(|(_, it)| it.folder == place("/w/other")).map(|(id, _)| *id).unwrap();
    does(&mut desk, &mut window, ProjectSelect { project: other }).unwrap();
    let found = search(&mut desk, &mut window, "needle").unwrap();
    assert_eq!((found.hits.len(), found.more.get()), (200, 1));
    disk.put("/w/other/many.txt", "needles\n".repeat(200));
    assert_eq!(search(&mut desk, &mut window, "needles").map(|it| (it.hits.len(), it.more.get())), Some((200, 0)));
    assert_eq!(search(&mut desk, &mut window, ""), None);
    assert!(desk.model()[Workspace].hunts.is_empty());
}

/// A file with a secret name isn't searched for anybody. Whoever isn't at this window finds no password by searching for it, and gets the
/// line around one without it.
#[test]
fn a_search_shows_no_secret_to_somebody_elsewhere() {
    let mut desk = Desk::new();
    let disk = files(&desk);
    let password = concat!("fixture-", "only-12345678");
    disk.put("/w/site/secrets.txt", "needle in here");
    disk.put("/w/site/plain.txt", format!("needle {}={password} {}", "password", "x".repeat(400)));
    let mut window = a_window(&mut desk, "/w/site");
    let mut browser = trees::a_browser(&mut desk);
    let mut lines = |who: &mut Someone, text: &str| search(&mut desk, who, text).unwrap().hits.into_iter().map(|hit| (hit.path, hit.text)).collect::<Vec<_>>();
    let [(path, text)] = &lines(&mut window, "needle")[..] else { panic!() };
    assert!(path == "plain.txt" && text.contains(password) && text.len() == 320, "it is their own");
    let [(path, text)] = &lines(&mut browser, "needle")[..] else { panic!() };
    assert!(path == "plain.txt" && !text.contains("fixture") && text.contains("xxx"), "{text}");
    assert_eq!((lines(&mut browser, password), lines(&mut window, password).len()), (vec![], 1));
}

/// It sees none, and changes none.
#[test]
fn another_machine_has_no_tree_of_ours() {
    let mut desk = Desk::new();
    files(&desk).put("/w/site/sub/a.txt", "needle in the window");
    let mut window = a_window(&mut desk, "/w/site");
    trees::opens(&mut desk, &mut window, "sub", true).unwrap();
    assert_eq!(search(&mut desk, &mut window, "needle").unwrap().hits.len(), 1);
    let before = view(&mut desk, &mut window);
    let mut other = desk.pairs(crate::engine::testing::a_machine()).unwrap();
    desk.watch(&mut other, &[ViewName::FileTree]);
    // (what stands for the folder there is the same for everybody. The page and what git ignores are refused by the table of rights)
    let mut browser = trees::a_browser(&mut desk);
    let site = view(&mut desk, &mut browser).root;
    let refused = [
        trees::opens(&mut desk, &mut other, &format!("{site}/sub"), false),
        does(&mut desk, &mut other, FileTreeCollapseAll { root: site.clone() }).map(drop),
        does(&mut desk, &mut other, FileTreeSetRoot { base: Some(site), path: None }).map(drop),
    ];
    assert_eq!(refused, [Err(ErrorCode::NotNow); 3]);
    hunts(&mut desk);
    desk.hears(&mut other);
    assert!(other.views.views().file_tree.is_none());
    assert_eq!(view(&mut desk, &mut window), before);
}
/// The project's folder is a link now. Its tree leads only whoever sits here there, and a script that reads the window's is told of nothing.
/// Who names a folder behind a link gets at it where it really is.
#[test]
fn a_root_that_became_a_link_leads_nobody_elsewhere() {
    let mut desk = Desk::new();
    let disk = files(&desk);
    ["alone/private.txt", "other/real/other.txt", "site/a.txt"].iter().for_each(|file| disk.put(format!("/w/{file}"), "needle"));
    disk.link("/w/other/in", "/w/other/real");
    let [_] = projects(&mut desk, ["/w/other"]);
    let mut window = a_window(&mut desk, "/w/site");
    works(&mut desk, 1, "/w/alone", None);
    let mut script = desk.program(crate::engine::testing::for_script());
    desk.watch(&mut script, &[ViewName::FileTree]);
    let mut browser = trees::a_browser(&mut desk);
    let site = super::super::selected(desk.model(), &Caller::UserHere {}).unwrap();
    does(&mut desk, &mut browser, ProjectSelect { project: site }).unwrap();
    disk.rename("/w/site", "/w/was");
    disk.link("/w/site", "/w/alone");
    assert_eq!(names(&filter(&mut desk, &mut window, "private")), ["private.txt"]);
    assert_eq!(names(&view(&mut desk, &mut script)), [""; 0]);
    disk.delete("/w/site");
    disk.link("/w/site", "/w/other");
    let seen = filter(&mut desk, &mut browser, "other");
    assert_eq!((names(&seen), seen.tree.problem.is_some()), (vec![], true));
    assert_eq!(search(&mut desk, &mut browser, "needle").unwrap().hits, []);
    assert_eq!(search(&mut desk, &mut window, "needle").unwrap().hits.len(), 1);
    assert_eq!(find(&mut desk, &mut script, ask(std::path::Path::new("/w/other/in"), "other")).unwrap().0, ["other.txt"]);
}

#[test]
fn leaving_a_root_ends_its_search_and_resets_its_page() {
    let mut desk = Desk::new();
    let disk = files(&desk);
    let [b] = projects(&mut desk, ["/w/b"]);
    for n in 0..201 {
        disk.put(format!("/w/a/f{n}"), "needle");
    }
    let mut window = a_window(&mut desk, "/w/a");
    let a = super::super::selected(desk.model(), &Caller::UserHere {}).unwrap();
    does(&mut desk, &mut window, FileTreePage { page: 1 }).unwrap();
    assert!(search(&mut desk, &mut window, "needle").is_some());
    for project in [b, a] {
        does(&mut desk, &mut window, ProjectSelect { project }).unwrap();
        hunts(&mut desk);
    }
    let seen = view(&mut desk, &mut window);
    assert_eq!((seen.page, seen.search), (0, None));
}

/// What nobody could look at is said, in each of the three.
#[test]
fn an_unreadable_subtree_is_not_a_complete_negative_answer() {
    let mut desk = Desk::new();
    let disk = files(&desk);
    disk.put("/w/site/locked/needle.txt", "needle");
    let mut window = a_window(&mut desk, "/w/site");
    disk.mode("/w/site/locked", 0);
    let found = answer(&mut desk, &mut window, looks_for("needle")).unwrap();
    assert_eq!((found.paths, found.more.get(), found.problem.is_some()), (vec![], 0, true));
    assert!(filter(&mut desk, &mut window, "needle").tree.problem.is_some());
    assert!(search(&mut desk, &mut window, "needle").unwrap().problem.is_some());
    disk.mode("/w/site/locked", 0o755);
    assert_eq!(answer(&mut desk, &mut window, looks_for("needle")).unwrap().problem, None);
    // A folder that is gone is no empty one, and nobody asks for it again and again.
    disk.delete("/w/site");
    let gone = search(&mut desk, &mut window, "needle").unwrap();
    assert!((gone.loading, gone.problem.is_some()) == (false, true));
}
/// A script that reads the window's tree is told what its own `file.find` tells it: neither what is an agent's own, nor that there is more.
#[test]
fn a_script_reads_no_more_in_the_windows_filter_than_it_finds() {
    let mut desk = Desk::new();
    let disk = files(&desk);
    ["settings.json", "settings.local.json", ".credentials.json"].iter().for_each(|file| disk.put(format!("/home/ada/.claude/{file}"), "needle"));
    let mut window = a_window(&mut desk, "/home/ada/.claude");
    assert_eq!(names(&filter(&mut desk, &mut window, "settings")).len(), 2);
    let mut script = desk.program(crate::engine::testing::for_script());
    desk.watch(&mut script, &[ViewName::FileTree]);
    let seen = view(&mut desk, &mut script);
    assert_eq!((names(&seen), seen.tree.more, seen.tree.pages), (vec![], None, 1));
    assert_eq!(find(&mut desk, &mut script, looks_for("settings")), Ok((vec![], 0)));
    // Nor does a browser find what is in there, and nobody a sign-in.
    let mut browser = trees::a_browser(&mut desk);
    assert_eq!([&mut window, &mut browser].map(|who| search(&mut desk, who, "needle").unwrap().hits.len()), [2, 0]);
    // It keeps nothing of the window's, either.
    [window, browser].iter().for_each(|who| desk.leaves(who));
    assert!(desk.model()[Workspace].looks.is_empty() && desk.model()[Workspace].hunts.is_empty());
}
/// The project went off the list while its folder was away: then nothing waits for it.
#[test]
fn at_rest_nothing_is_asked_for_that_cant_come() {
    let mut desk = Desk::new();
    let disk = files(&desk);
    disk.put("/w/site/one.txt", "needle");
    let mut window = a_window(&mut desk, "/w/site");
    assert_eq!(names(&filter(&mut desk, &mut window, "one")), ["one.txt"]);
    disk.delete("/w/site");
    desk.does(|cx| super::super::folders::looks(cx, None).unwrap());
    looks(&mut desk);
    desk.turn(Event::OnDisk(Where::Anywhere));
    hunts(&mut desk);
    assert!(super::super::tree::next(&desk.model()[Workspace]).is_none() && !desk.is_at_work("Finds"));
    assert!(!desk.model()[Workspace].hunts.is_empty(), "it is over, with why");
}
#[test]
fn what_is_searched_for_can_be_as_long_as_in_v1() {
    let mut desk = Desk::new();
    let long = "needle".repeat(682);
    files(&desk).put("/w/site/a.txt", format!("- {long}"));
    let mut window = a_window(&mut desk, "/w/site");
    let found = search(&mut desk, &mut window, &long).unwrap();
    assert_eq!((found.hits.len(), found.hits[0].text.len(), found.text.as_str()), (1, 320, &*long));
    for bad in ["x".repeat(4097), "two\nlines".into()] {
        assert!(FileSearch { text: Text::new(bad).unwrap() }.check().is_err());
    }
}

#[test]
fn find_without_a_root_looks_in_the_callers_session() {
    let mut desk = Desk::new();
    let disk = files(&desk);
    disk.put("/w/a/needle-a", "");
    disk.put("/w/b/needle-b", "");
    let [a, _] = projects(&mut desk, ["/w/a", "/w/b"]);
    works(&mut desk, 1, "/w/a", Some(a));
    let mut script = desk.program(Token { session: Some(SessionId::here(1)), tab: Some(TabId::here(1)), ..crate::engine::testing::for_script() });
    assert_eq!(find(&mut desk, &mut script, looks_for("needle")).unwrap().0, ["needle-a"]);
}

#[test]
fn a_search_has_a_first_answer_while_there_is_more_to_read() {
    let mut desk = Desk::new();
    let disk = files(&desk);
    disk.put("/w/site/a", "needle");
    for n in 0..1024 {
        disk.put(format!("/w/site/z{n:04}"), "not here");
    }
    let mut window = a_window(&mut desk, "/w/site");
    does(&mut desk, &mut window, FileSearch { text: Text::new("needle").unwrap() }).unwrap();
    desk.works("Finds");
    let mut partial = false;
    while desk.is_at_work("Searches") {
        desk.works("Searches");
        let found = view(&mut desk, &mut window).search.unwrap();
        partial |= found.loading && !found.hits.is_empty();
    }
    assert!(partial);
    let found = view(&mut desk, &mut window).search.unwrap();
    assert_eq!((found.loading, found.hits.len()), (false, 1));
}
