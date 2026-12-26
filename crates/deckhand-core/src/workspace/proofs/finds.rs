//! Finding files by their names, and what is in them.

use deckhand_protocol::{
    command::files::{FileFind, FileFindReply, FileSearch, FileTreeFilter},
    view::{FileTreeView, SearchView},
};

use super::{
    trees::{self, a_window, lists, view},
    *,
};
use crate::engine::{Event, io::Where};

fn hunts(desk: &mut Desk) {
    lists(desk);
    while let Some(job) = ["Finds", "Searches"].into_iter().find(|job| desk.is_at_work(job)) {
        desk.works(job);
    }
    lists(desk);
}
pub(crate) fn find(desk: &mut Desk, who: &mut Someone, ask: FileFind) -> Result<(Vec<String>, u64), ErrorCode> {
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
    Ok((reply.paths, reply.more.get()))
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
    does(desk, who, FileSearch { text: Line::new(text).unwrap() }).unwrap();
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
    assert_eq!((names(&seen), seen.tree.rows[0].path.to_string(), seen.tree.loading), (vec!["src/main.odin", "src/main_test.odin"], "/w/site/src/main.odin".into(), false));
    // A file that comes shows, and one that went doesn't.
    disk.put("/w/site/main.odin", "");
    disk.delete("/w/site/src/main.odin");
    desk.turn(Event::OnDisk(Where::In([place("/w/site")].into())));
    hunts(&mut desk);
    assert_eq!(names(&view(&mut desk, &mut window)), ["main.odin", "src/main_test.odin"]);
    let folders = filter(&mut desk, &mut window, "");
    assert_eq!(names(&folders), ["docs", "node_modules", "src", "main.odin"]);
}
/// Nobody finds a sign-in, and what else is in an agent's own folder only whoever sits here.
#[test]
fn what_is_an_agents_own_is_found_only_here() {
    let mut desk = Desk::new();
    let disk = files(&desk);
    let agents = "/home/ada/.claude";
    disk.put(format!("{agents}/.credentials.json"), "needle");
    disk.put(format!("{agents}/settings.json"), "needle");
    let mut window = a_window(&mut desk, agents);
    let mut script = desk.program(crate::engine::testing::for_script());
    let mut browser = trees::a_browser(&mut desk);
    assert_eq!(find(&mut desk, &mut window, looks_for("s")).unwrap().0, ["settings.json"]);
    assert_eq!([&mut script, &mut browser].map(|who| find(&mut desk, who, looks_for("s")).unwrap().0), [vec![""; 0], vec![]]);
    assert_eq!(names(&filter(&mut desk, &mut browser, "s")), [""; 0]);
    assert_eq!(search(&mut desk, &mut window, "needle").unwrap().hits.len(), 1);
    assert_eq!(search(&mut desk, &mut browser, "needle").unwrap().hits, []);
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
    // It ends with the folder that it was in, and stops at 200.
    let other = desk.model().workspace.projects.iter().find(|(_, it)| it.folder == place("/w/other")).map(|(id, _)| *id).unwrap();
    does(&mut desk, &mut window, ProjectSelect { project: other }).unwrap();
    hunts(&mut desk);
    assert_eq!(view(&mut desk, &mut window).search, None);
    let found = search(&mut desk, &mut window, "needle").unwrap();
    assert_eq!((found.hits.len(), found.more.get()), (200, 1));
    assert_eq!(search(&mut desk, &mut window, ""), None);
    assert!(desk.model().workspace.hunts.is_empty());
}
