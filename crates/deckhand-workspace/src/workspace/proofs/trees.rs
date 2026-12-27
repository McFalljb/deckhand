//! The Files tree, as each of those who look at it sees it.

use deckhand_protocol::{
    command::files::{EntryKind, FileList, FileListReply, FileTreeCollapseAll, FileTreeExpand, FileTreeFilter, FileTreeHideIgnored, FileTreePage, GitState},
    view::FileTreeView,
};

use super::*;
use crate::{
    engine::{
        Event,
        io::Where,
        testing::answers::{answer, repository as a_repository},
    },
    limits::FOLDERS_OPEN_MAX,
    workspace::{Workspace, listing, tree},
};

/// Whoever is sent to list folders has come back.
pub(crate) fn lists(desk: &mut Desk) {
    while desk.is_at_work("Lists") {
        desk.works("Lists");
    }
}
/// What this client has of it. (Its replica: so it was sent.)
pub(crate) fn view(desk: &mut Desk, who: &mut Someone) -> FileTreeView {
    desk.hears(who);
    who.views.views().file_tree.clone().expect("a project is chosen")
}
/// A line for each row: two spaces for each folder that it is in, `/` behind an open one, `~` behind what git ignores.
pub(super) fn rows(desk: &mut Desk, who: &mut Someone) -> Vec<String> {
    let tree = view(desk, who).tree;
    let mut lines = vec![];
    for row in tree.rows {
        let marks = [(row.expanded, "/"), (row.git == Some(GitState::Ignored), "~")].map(|(is, mark)| if is { mark } else { "" }).concat();
        lines.push(format!("{}{}{marks}", "  ".repeat(row.depth as usize), row.name));
        lines.extend(row.problem.map(|why| format!("! {why}")));
        lines.extend(row.more.map(|more| format!("+ {more}")));
    }
    lines.extend(tree.problem.map(|why| format!("! {why}")));
    lines
}
pub(crate) fn opens(desk: &mut Desk, who: &mut Someone, path: &str, expanded: bool) -> Result<(), ErrorCode> {
    let did = does(desk, who, FileTreeExpand { path: arg(path), expanded });
    lists(desk);
    did.map(drop)
}
/// The window sees this project's tree, and has it chosen.
pub(crate) fn a_window(desk: &mut Desk, folder: &str) -> Someone {
    projects(desk, [folder]);
    looks(desk);
    let mut window = desk.window();
    desk.watch(&mut window, &[ViewName::FileTree]);
    lists(desk);
    window
}
pub(crate) fn a_browser(desk: &mut Desk) -> Someone {
    let mut browser = desk.browser();
    desk.watch(&mut browser, &[ViewName::FileTree]);
    lists(desk);
    browser
}

/// v1's `files_tree_sort_expand_collapse` and `files_expansion_is_saved`.
#[test]
fn folders_come_first_and_what_is_open_stays_open() {
    let mut desk = Desk::new();
    let disk = files(&desk);
    ["a10.txt", "a2.txt", "B.txt", ".env.example", "zdir/inner/deep.txt", "Adir/x.txt", ".DS_Store", ".git/HEAD"].iter().for_each(|file| disk.put(format!("/w/site/{file}"), ""));
    let mut window = a_window(&mut desk, "/w/site");
    let closed = ["Adir", "zdir", ".env.example", "a2.txt", "a10.txt", "B.txt"];
    assert_eq!(rows(&mut desk, &mut window), closed);
    for path in ["/w/site/zdir", "/w/site/zdir", "zdir/inner"] {
        opens(&mut desk, &mut window, path, true).unwrap();
    }
    let open = ["Adir", "zdir/", "  inner/", "    deep.txt", ".env.example", "a2.txt", "a10.txt", "B.txt"];
    assert_eq!(rows(&mut desk, &mut window), open);
    // One in a folder that is closed is open again with that.
    opens(&mut desk, &mut window, "zdir", false).unwrap();
    assert_eq!(rows(&mut desk, &mut window), closed);
    assert_eq!(desk.model()[Workspace].listings.len(), 1, "what nobody sees isn't kept");
    opens(&mut desk, &mut window, "zdir", true).unwrap();
    assert_eq!(rows(&mut desk, &mut window), open);

    desk.restart(Ends::Killed);
    looks(&mut desk);
    let mut window = desk.window();
    desk.watch(&mut window, &[ViewName::FileTree]);
    lists(&mut desk);
    assert_eq!(rows(&mut desk, &mut window), open);
    let paths: Vec<_> = view(&mut desk, &mut window).tree.rows.iter().take(3).map(|row| row.path.clone().unwrap().to_string()).collect();
    assert_eq!(paths, ["/w/site/Adir", "/w/site/zdir", "/w/site/zdir/inner"]);

    let refused = [("a2.txt", true, ErrorCode::WrongKind), ("/w", true, ErrorCode::OutsideProject), (".git", true, ErrorCode::OutsideProject), ("/w/site", false, ErrorCode::BadArguments)];
    for (path, expanded, why) in refused {
        assert_eq!(opens(&mut desk, &mut window, path, expanded), Err(why), "{path}");
    }
    does(&mut desk, &mut window, FileTreeCollapseAll { root: arg("/w/site") }).unwrap();
    assert_eq!(rows(&mut desk, &mut window), closed);
    let mut names = vec!["x2", "File2", "x01", "file", "ü", "a10", "a2", "Abc", "abd", "x1"];
    names.sort_by(|a, b| listing::by_name(a, b));
    assert_eq!(names, ["a2", "a10", "Abc", "abd", "file", "File2", "x01", "x1", "x2", "ü"]);
}
/// v1's `view_stream_explorer_controls` and `view_stream_controls_are_the_viewers`: nobody turns another's page.
#[test]
fn each_viewer_has_a_page_and_open_folders_of_their_own() {
    let mut desk = Desk::new();
    let disk = files(&desk);
    (0..400).for_each(|n| disk.put(format!("/w/site/row-{n:03}.txt"), "x"));
    disk.put("/w/site/adir/inner.txt", "");
    disk.put("/w/other/b.txt", "");
    let [other] = projects(&mut desk, ["/w/other"]);
    let mut window = a_window(&mut desk, "/w/site");
    let mut browser = a_browser(&mut desk);
    let site = super::super::selected(desk.model(), &Caller::UserHere {}).unwrap();
    does(&mut desk, &mut browser, ProjectSelect { project: site }).unwrap();
    lists(&mut desk);
    let page = |desk: &mut Desk, who: &mut Someone| {
        let view = view(desk, who);
        (view.page, view.tree.pages, view.tree.rows.len(), view.tree.rows[0].name.clone())
    };
    let first = (0, 3, 200, "adir".to_owned());
    for who in [&mut window, &mut browser] {
        assert_eq!(page(&mut desk, who), first);
    }
    does(&mut desk, &mut browser, FileTreePage { page: 1 }).unwrap();
    assert_eq!(page(&mut desk, &mut browser), (1, 3, 200, "row-199.txt".into()));
    does(&mut desk, &mut browser, FileTreePage { page: 1_000 }).unwrap();
    assert!(does(&mut desk, &mut browser, FileTreePage { page: 1_001 }).is_err(), "no tree has so many");
    assert_eq!(page(&mut desk, &mut browser), (2, 3, 1, "row-399.txt".into()), "the last one");
    // It names a folder by what it was given for it, and is told no path.
    does(&mut desk, &mut browser, FileTreePage { page: 0 }).unwrap();
    let dir = view(&mut desk, &mut browser).tree.rows[0].path.clone().unwrap().to_string();
    assert!(dir.starts_with('@') && !dir.contains("/w/"), "{dir}");
    opens(&mut desk, &mut browser, &dir, true).unwrap();
    assert_eq!(rows(&mut desk, &mut browser)[..2], ["adir/", "  inner.txt"]);
    assert_eq!(opens(&mut desk, &mut browser, &format!("@{}/adir", "0".repeat(32)), false), Err(ErrorCode::NotFound));
    assert_eq!(page(&mut desk, &mut window), first);
    assert_eq!(rows(&mut desk, &mut window)[..2], ["adir", "row-000.txt"]);
    // At another folder it is the first page again.
    does(&mut desk, &mut window, FileTreePage { page: 2 }).unwrap();
    does(&mut desk, &mut window, ProjectSelect { project: other }).unwrap();
    lists(&mut desk);
    assert_eq!(page(&mut desk, &mut window), (0, 1, 1, "b.txt".into()));

    // Whoever isn't the user turns no page. A plugin that may show something opens a folder in the window's tree.
    let mut agent = desk.agent(1, Level::Free);
    let mut plugin = desk.plugin("shows", &[deckhand_protocol::plugin::PluginCapability::Display]);
    for who in [&mut agent, &mut plugin] {
        assert!(does(&mut desk, who, FileTreePage { page: 1 }).is_err() && does(&mut desk, who, FileTreeHideIgnored { hide: true }).is_err());
    }
    does(&mut desk, &mut plugin, FileTreeFilter { text: Line::new("b").unwrap() }).unwrap();
    assert_eq!(view(&mut desk, &mut window).filter.as_str(), "b");
    assert_eq!(view(&mut desk, &mut browser).filter.as_str(), "");
}
/// v1's `files_symlinked_folders_open`, `files_nested_project_folders_open`, `files_expand_through_links_is_ui_only`.
#[test]
fn only_whoever_sits_here_follows_a_link() {
    let mut desk = Desk::new();
    let disk = files(&desk);
    disk.put("/w/site/real/r.txt", "");
    disk.put("/w/site/sub/inner/x.txt", "");
    disk.put("/w/outside/o.txt", "");
    disk.link("/w/site/out", "/w/outside");
    disk.link("/w/site/in", "/w/site/real");
    disk.link("/w/site/lost", "/w/gone");
    projects(&mut desk, ["/w/site/sub"]);
    let mut window = a_window(&mut desk, "/w/site");
    let mut browser = a_browser(&mut desk);
    let site = super::super::selected(desk.model(), &Caller::UserHere {}).unwrap();
    does(&mut desk, &mut browser, ProjectSelect { project: site }).unwrap();
    for path in ["out", "in", "sub", "sub/inner"] {
        opens(&mut desk, &mut window, path, true).unwrap();
    }
    assert_eq!(rows(&mut desk, &mut window), ["in/", "  r.txt", "out/", "  o.txt", "real", "sub/", "  inner/", "    x.txt", "lost"]);
    let lost = view(&mut desk, &mut window).tree.rows.pop().unwrap();
    assert_eq!((lost.kind, view(&mut desk, &mut window).tree.rows[0].kind), (EntryKind::Link, EntryKind::Folder));

    let mut script = desk.program(crate::engine::testing::for_script());
    desk.watch(&mut script, &[ViewName::FileTree]);
    assert_eq!(rows(&mut desk, &mut script), ["in", "out", "real", "sub/", "  inner/", "    x.txt", "lost"], "it sees the window's, but for what is behind a link");
    assert_eq!(view(&mut desk, &mut script).expanded.len(), 2);
    // (one leads out of the project, the other to another place in it)
    for (row, link) in ["/w/site/in", "/w/site/out"].into_iter().enumerate() {
        let handle = view(&mut desk, &mut browser).tree.rows[row].path.clone().unwrap().to_string();
        assert_eq!([opens(&mut desk, &mut browser, &handle, true), opens(&mut desk, &mut script, link, true)], [Err(ErrorCode::OutsideProject); 2], "{link}");
    }
    assert_eq!(rows(&mut desk, &mut browser), ["in", "out", "real", "sub", "lost"]);
}
/// v1's `files_tree_git_ignored_and_changes`, its part here, `files_hide_ignored_rows_and_selection` and `files_hide_ignored_more_count`.
#[test]
fn what_git_ignores_is_marked_or_left_out() {
    let mut desk = Desk::new();
    let disk = files(&desk);
    repository(&disk, "/w/site", &[]);
    ["build/out.bin", "debug.log", "src/a.c"].iter().for_each(|file| disk.put(format!("/w/site/{file}"), ""));
    let git = desk.there.0.borrow().answers.clone();
    let says = |ignored: &'static str| {
        git.to("find /w/site", || Ok(Some(crate::engine::io::git::Found { repository: a_repository("/w/site"), is_redirected: false })));
        git.to("/w/site: check-ignore --stdin -z", move || if ignored.is_empty() { Ok(crate::engine::io::git::Answer { code: Some(1), ..answer("")? }) } else { answer(ignored) });
    };
    desk.does(|cx| crate::launch::users_environment(cx, [("PATH".to_owned(), "/bin".to_owned())].into()));
    says("build\0debug.log\0");
    let mut window = a_window(&mut desk, "/w/site");
    assert_eq!(rows(&mut desk, &mut window), ["build~", "src", "a.txt", "debug.log~"]);
    assert!(git.asked().contains(&("/w/site: check-ignore --stdin -z".into(), b"build\0src\0a.txt\0debug.log".into())));
    says("build/out.bin\0");
    opens(&mut desk, &mut window, "build", true).unwrap();
    assert_eq!(rows(&mut desk, &mut window), ["build/~", "  out.bin~", "src", "a.txt", "debug.log~"]);

    does(&mut desk, &mut window, FileTreeHideIgnored { hide: true }).unwrap();
    assert_eq!(rows(&mut desk, &mut window), ["src", "a.txt"]);
    assert!(view(&mut desk, &mut window).hide_ignored);
    does(&mut desk, &mut window, FileTreeHideIgnored { hide: false }).unwrap();
    says("build/out.bin\0");
    lists(&mut desk);
    // All folders of one checkout are one question.
    git.asked();
    says("build\0debug.log\0build/out.bin\0");
    desk.does(|cx| tree::again(cx, |_| true));
    lists(&mut desk);
    assert_eq!(rows(&mut desk, &mut window), ["build/~", "  out.bin~", "src", "a.txt", "debug.log~"]);
    assert_eq!(git.asked().into_iter().filter(|(asked, _)| asked.contains("check-ignore")).count(), 1);

    // Whoever asks for a list gets them if they say so.
    let mut names = |ignored| {
        says("build\0debug.log\0");
        desk.hears(&mut window);
        desk.asks(&mut window, FileList { path: arg("/w/site"), ignored });
        desk.works("Lists");
        let said = desk.hears(&mut window);
        let answer = said.into_iter().find_map(|it| if let CoreMessage::Finished(it) = it { Some(it.answer) } else { None }).unwrap();
        let reply: FileListReply = answer.read::<FileList>().unwrap();
        reply.entries.into_iter().map(|it| (it.name, it.git)).collect::<Vec<_>>()
    };
    let has = |name: &str, ignored: bool| (name.to_owned(), ignored.then_some(GitState::Ignored));
    assert_eq!(names(None), [has("src", false), has("a.txt", false)]);
    assert_eq!(names(Some(true)), [has("build", true), has("src", false), has("a.txt", false), has("debug.log", true)]);
}
/// v1's `files_unlistable_folder_says_why`. What couldn't be looked at isn't gone.
#[test]
fn a_folder_that_cant_be_read_says_why_and_is_read_when_somebody_comes_back() {
    let mut desk = Desk::new();
    let disk = files(&desk);
    disk.put("/w/site/locked/a.txt", "");
    disk.put("/w/site/b.txt", "");
    let mut window = a_window(&mut desk, "/w/site");
    opens(&mut desk, &mut window, "locked", true).unwrap();
    disk.mode("/w/site/locked", 0);
    opens(&mut desk, &mut window, "locked", true).unwrap();
    let [open, why, before, _] = &rows(&mut desk, &mut window)[..] else { panic!() };
    assert_eq!((&**open, &**before), ("locked/", "  a.txt"), "what was seen last");
    assert!(why.starts_with("! locked can't be looked at"), "{why}");
    disk.mode("/w/site/locked", 0o755);
    disk.put("/w/site/locked/new.txt", "");
    desk.does(super::super::glance);
    lists(&mut desk);
    assert_eq!(rows(&mut desk, &mut window), ["locked/", "  a.txt", "  new.txt", "b.txt"]);
    disk.delete("/w/site");
    desk.does(super::super::glance);
    lists(&mut desk);
    assert_eq!(rows(&mut desk, &mut window), ["! site isn't there."]);
}
/// Point (a) and (b) of what this piece has to prove: the answers for several trees come in any order, and a folder changes while its list is
/// on its way.
#[test]
fn an_answer_for_what_nobody_sees_any_more_shows_nothing() {
    for order in [[0, 1, 2], [0, 2, 1], [1, 0, 2], [1, 2, 0], [2, 0, 1], [2, 1, 0]] {
        let mut desk = Desk::new();
        let disk = files(&desk);
        disk.put("/w/a/one.txt", "");
        disk.put("/w/b/two.txt", "");
        let [a, b] = projects(&mut desk, ["/w/a", "/w/b"]);
        looks(&mut desk);
        let mut window = desk.window();
        desk.watch(&mut window, &[ViewName::FileTree]);
        lists(&mut desk);
        let slots = [a, b, a].map(|project| {
            let before: Vec<_> = desk.there.0.borrow().jobs.keys().copied().collect();
            does(&mut desk, &mut window, ProjectSelect { project }).unwrap();
            let slot = desk.there.0.borrow().jobs.keys().copied().find(|slot| !before.contains(slot));
            slot.expect("somebody looks there")
        });
        disk.delete("/w/a/one.txt");
        disk.put("/w/a/three.txt", "");
        for (at, n) in order.into_iter().enumerate() {
            desk.works_in(slots[n], false);
            let seen = rows(&mut desk, &mut window);
            assert!(!seen.contains(&"two.txt".into()), "{order:?}");
            assert!(at < 2 || seen == ["three.txt"], "{order:?}: {seen:?}");
        }
        // It changes while somebody looks: they look once more, whatever they brought.
        desk.does(|cx| tree::again(cx, |_| true));
        desk.does(|cx| tree::again(cx, |_| true));
        disk.put("/w/a/four.txt", "");
        desk.works("Lists");
        disk.delete("/w/a/three.txt");
        assert!(desk.is_at_work("Lists"));
        lists(&mut desk);
        assert_eq!(rows(&mut desk, &mut window), ["four.txt"]);
    }
}
/// A client that shows only its chats costs no listing and no watch. The tree costs one of each, and nothing any more once it is closed.
#[test]
fn a_tree_is_there_only_for_whoever_shows_it() {
    let mut desk = Desk::new();
    files(&desk).put("/w/site/src/a.txt", "");
    projects(&mut desk, ["/w/site"]);
    looks(&mut desk);
    let costs = |desk: &mut Desk, shown: &[&str]| {
        lists(desk);
        let folders: Vec<_> = shown.iter().map(|it| place(it)).collect();
        let world = desk.there.0.borrow();
        assert_eq!(world.watched.iter().cloned().collect::<Vec<_>>(), folders);
        assert_eq!(desk.model()[Workspace].listings.iter().map(|(at, _)| at.clone()).collect::<Vec<_>>(), folders);
    };
    let mut window = desk.window();
    desk.watch(&mut window, &[ViewName::Sessions]);
    assert!(!desk.is_at_work("Lists"));
    costs(&mut desk, &[]);
    desk.watch(&mut window, &[ViewName::Sessions, ViewName::FileTree]);
    assert_eq!(desk.there.0.borrow().jobs.len(), 1);
    costs(&mut desk, &["/w/site"]);
    opens(&mut desk, &mut window, "src", true).unwrap();
    costs(&mut desk, &["/w/site", "/w/site/src"]);
    // (the same again tells nobody anything)
    desk.watch(&mut window, &[ViewName::Sessions, ViewName::FileTree]);
    assert!(!desk.is_at_work("Lists"));

    // What the watch hears is looked at, and only where somebody looks.
    files(&desk).put("/w/site/src/b.txt", "");
    desk.turn(Event::OnDisk(Where::In([place("/w/site/target")].into())));
    assert!(!desk.is_at_work("Lists"));
    desk.turn(Event::OnDisk(Where::In([place("/w/site/src"), place("/w/site/target")].into())));
    lists(&mut desk);
    assert_eq!(rows(&mut desk, &mut window), ["src/", "  a.txt", "  b.txt"]);
    files(&desk).put("/w/site/c.txt", "");
    desk.turn(Event::OnDisk(Where::Anywhere));
    lists(&mut desk);
    assert_eq!(rows(&mut desk, &mut window), ["src/", "  a.txt", "  b.txt", "c.txt"]);

    desk.watch(&mut window, &[ViewName::Sessions]);
    costs(&mut desk, &[]);
    desk.turn(Event::OnDisk(Where::Anywhere));
    assert!(!desk.is_at_work("Lists"));
    // And with the link.
    desk.watch(&mut window, &[ViewName::FileTree]);
    costs(&mut desk, &["/w/site", "/w/site/src"]);
    does(&mut desk, &mut window, FileTreeFilter { text: Line::new("a").unwrap() }).unwrap();
    desk.turn(Event::Closed { link: window.link, by_them: true });
    costs(&mut desk, &[]);
    assert!(desk.model()[Workspace].looks.is_empty());
}
#[test]
pub fn a_tree_is_kept_and_has_a_bound() {
    let mut desk = Desk::new();
    let disk = files(&desk);
    (0..=FOLDERS_OPEN_MAX).for_each(|n| disk.folder(format!("/w/site/d{n}")));
    let mut window = a_window(&mut desk, "/w/site");
    for n in 0..=FOLDERS_OPEN_MAX {
        does(&mut desk, &mut window, FileTreeExpand { path: arg(&format!("d{n}")), expanded: true }).unwrap();
    }
    lists(&mut desk);
    does(&mut desk, &mut window, FileTreePage { page: 1 }).unwrap();
    let is_open = |desk: &Desk, n: usize| desk.model()[Workspace].listings.get(&place(&format!("/w/site/d{n}"))).is_some();
    assert_eq!([0, 1, FOLDERS_OPEN_MAX].map(|n| is_open(&desk, n)), [false, true, true], "the first one closes");
    // And so many trees of one viewer: the one that was used first shows its folders closed.
    for n in 0..=TREE_ROOTS_MAX {
        let [_] = projects(&mut desk, [&*format!("/w/more{n}")]);
        disk.folder(format!("/w/more{n}/x"));
        let mut window = desk.window();
        does(&mut desk, &mut window, FileTreeExpand { path: arg("x"), expanded: true }).unwrap();
    }
    assert_eq!(desk.model()[Workspace].opened.len(), TREE_ROOTS_MAX);
}
/// How long one row more takes in a folder of 20,000, and that more than those are counted.
#[test]
fn of_a_large_folder_only_so_many_are_shown() {
    let mut desk = Desk::new();
    let disk = files(&desk);
    (0..20_005).for_each(|n| disk.put(format!("/w/site/big/f{n}.txt"), ""));
    let mut window = a_window(&mut desk, "/w/site");
    opens(&mut desk, &mut window, "big", true).unwrap();
    let seen = view(&mut desk, &mut window).tree;
    assert_eq!((seen.pages, seen.rows[0].more, &*seen.rows[3].name), (101, Some(5.into()), "f2.txt"));
}

/// The row that it stands in is older than what is known of the folder, and says nothing of a link.
#[test]
fn what_became_a_link_since_shows_only_to_whoever_sits_here() {
    let mut desk = Desk::new();
    let disk = files(&desk);
    disk.put("/w/site/sub/a.txt", "");
    disk.put("/w/outside/o.txt", "");
    let mut window = a_window(&mut desk, "/w/site");
    opens(&mut desk, &mut window, "sub", true).unwrap();
    let mut script = desk.program(crate::engine::testing::for_script());
    desk.watch(&mut script, &[ViewName::FileTree]);
    assert_eq!(rows(&mut desk, &mut script), ["sub/", "  a.txt"]);
    disk.rename("/w/site/sub", "/w/old");
    disk.link("/w/site/sub", "/w/outside");
    desk.turn(Event::OnDisk(Where::In([place("/w/site/sub")].into())));
    lists(&mut desk);
    assert_eq!(rows(&mut desk, &mut window), ["sub/", "  o.txt"]);
    assert_eq!(rows(&mut desk, &mut script), ["sub"]);
}

/// Whoever adds a project, and also when somebody only talked there.
#[test]
fn a_project_that_somebody_else_added_shows_in_the_window() {
    for by_talk in [false, true] {
        let mut desk = Desk::new();
        files(&desk).put("/w/site/a.txt", "");
        let mut window = desk.window();
        desk.watch(&mut window, &[ViewName::FileTree]);
        does(&mut desk, &mut window, FileTreePage { page: 0 }).unwrap();
        if by_talk {
            // (its folder is known by the time that they tell what they read)
            let mut reading = None;
            desk.does(|cx| reading = Some(super::super::reads(cx)));
            desk.does(|cx| super::super::folders::look_at(cx, &place("/w/site")).unwrap());
            looks(&mut desk);
            desk.does(|cx| super::super::seen_all(cx, reading.unwrap(), vec![seen_at("/w/site", 5)], Ok(())).unwrap());
        } else {
            let mut other = desk.pairs(crate::engine::testing::a_machine()).unwrap();
            adds(&mut desk, &mut other, "/w/site").unwrap();
        }
        lists(&mut desk);
        assert_eq!(rows(&mut desk, &mut window), ["a.txt"]);
    }
}

#[test]
fn a_core_that_has_ended_looks_at_nothing_any_more() {
    let mut desk = Desk::new();
    files(&desk).put("/w/site/a.txt", "");
    projects(&mut desk, ["/w/site"]);
    looks(&mut desk);
    let mut window = desk.window();
    desk.watch(&mut window, &[ViewName::FileTree]);
    lists(&mut desk);
    desk.turn(Event::OnDisk(Where::Anywhere));
    desk.core.end(crate::engine::ends::Ending::Quit);
    let before = desk.there.0.borrow().trail.len();
    // (what was begun before that ends, and nobody makes anything of it)
    files(&desk).put("/w/site/b.txt", "");
    lists(&mut desk);
    desk.turn(Event::OnDisk(Where::Anywhere));
    desk.turn(Event::Deadline);
    assert!(!desk.is_at_work("Lists"));
    assert_eq!(desk.there.0.borrow().trail[before..], [""; 0]);
}
#[test]
fn our_own_change_is_visible_even_when_the_watch_says_nothing() {
    let mut desk = Desk::new();
    let disk = files(&desk);
    disk.put("/w/site/a", "");
    let mut window = a_window(&mut desk, "/w/site");
    disk.rename("/w/site/a", "/w/site/b");
    desk.does(|cx| {
        super::super::changed(cx, &place("/w/site/a"));
        super::super::changed(cx, &place("/w/site/b"));
    });
    lists(&mut desk);
    assert_eq!(rows(&mut desk, &mut window), ["b"]);
}
/// What git ignores below is another matter once a `.gitignore` is another one. (v1: `fs_model:965`)
#[test]
fn another_gitignore_counts_for_all_below_it() {
    let mut desk = Desk::new();
    let disk = files(&desk);
    disk.put("/w/site/.gitignore", "a");
    disk.put("/w/site/src/a", "");
    let mut window = a_window(&mut desk, "/w/site");
    opens(&mut desk, &mut window, "src", true).unwrap();
    disk.put("/w/site/.gitignore", "nothing any more");
    desk.turn(Event::OnDisk(Where::In([place("/w/site")].into())));
    desk.works("Lists");
    assert!(desk.is_at_work("Lists"), "src is looked at, too");
    lists(&mut desk);
    desk.turn(Event::OnDisk(Where::In([place("/w/site")].into())));
    desk.works("Lists");
    assert!(!desk.is_at_work("Lists"));
}
/// A name that isn't text is shown, and nobody can open it. One that no path can hold is only counted. `.GIT` is git's own where the disk
/// takes it for that.
#[test]
fn a_name_that_nobody_can_name_isnt_made_up() {
    use std::{ffi::OsStr, os::unix::ffi::OsStrExt};
    let mut desk = Desk::new();
    let disk = files(&desk);
    disk.put(std::path::Path::new("/w/site").join(OsStr::from_bytes(b"b\xff")).join("x"), "");
    disk.put("/w/site/.GIT/HEAD", "");
    let deep = vec!["d".repeat(200); 20].join("/");
    [50, 70].iter().for_each(|length| disk.put(format!("/w/site/{deep}/{}", "e".repeat(*length)), ""));
    let mut window = a_window(&mut desk, "/w/site");
    let seen = view(&mut desk, &mut window).tree;
    let names: Vec<_> = seen.rows.iter().map(|row| (&*row.name, row.path.is_some(), row.kind)).collect();
    assert_eq!(names, [(".GIT", true, EntryKind::Folder), ("b\u{fffd}", false, EntryKind::Folder), (&*"d".repeat(200), true, EntryKind::Folder)]);
    assert!(opens(&mut desk, &mut window, "b\u{fffd}", true).is_ok());
    assert!(!view(&mut desk, &mut window).tree.rows.iter().any(|row| row.expanded));
    let mut browser = a_browser(&mut desk);
    for (who, lacks) in [(&mut window, 1), (&mut browser, 2)] {
        for depth in 1..=20 {
            opens(&mut desk, who, &vec!["d".repeat(200); depth].join("/"), true).unwrap();
        }
        let more = view(&mut desk, who).tree.rows.into_iter().find_map(|row| row.more);
        assert_eq!(more, Some(lacks.into()), "4,096 bytes are the most, and what stands for a root is longer than this one");
        assert_eq!(opens(&mut desk, who, &vec!["a".repeat(203); 20].join("/"), true).is_ok(), lacks == 1);
    }
    disk.ignores_case(false);
    desk.turn(Event::OnDisk(Where::Anywhere));
    lists(&mut desk);
    assert_eq!(view(&mut desk, &mut window).tree.rows[0].path, None, "without .GIT");
}
