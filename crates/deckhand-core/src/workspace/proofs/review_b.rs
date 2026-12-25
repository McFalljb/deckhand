//! review B
use super::*;

#[test]
fn a_change_after_the_list_was_read_survives_its_delivery() {
    use crate::engine::{io::Event, testing::a_worker};

    let mut desk = Desk::new();
    let disk = files(&desk);
    repository(&disk, "/w/site", &["/w/fix"]);
    projects(&mut desk, ["/w/site"]);
    let mut window = desk.window();
    looks(&mut desk);
    desk.later(Duration::from_secs(3));
    desk.hears(&mut window);
    desk.asks(&mut window, WorktreeList { path: Some(arg("/w/site")) });
    assert_eq!(desk.answer(&mut window), Heard::Pending);
    let (slot, job) = desk.there.0.borrow_mut().jobs.pop_first().unwrap();
    let made = job.run(&mut a_worker(disk.files()));
    checkout(&disk, "/w/site", "/w/new", "new");
    desk.does(|cx| super::super::changed(cx, &place("/w/site/.git/worktrees/new/gitdir")));
    desk.turn(Event::Done { slot, made });
    let answers = desk.hears(&mut window);
    let [CoreMessage::Finished(Finished { answer, .. })] = &answers[..] else { panic!("{answers:?}") };
    let old = answer.clone().read::<WorktreeList>().unwrap();
    assert_eq!(old.worktrees.len(), 2);
    desk.asks(&mut window, WorktreeList { path: Some(arg("/w/site")) });
    desk.later(Duration::from_secs(3));
    assert!(desk.is_at_work("Looks {"), "the next request must arrange a reread");
    looks(&mut desk);
    desk.hears(&mut window);
    let fresh = lists(&mut desk, &mut window, Some("/w/site")).unwrap();
    assert!(fresh.worktrees.iter().any(|it| it.path.as_str() == "/w/new"));
}

#[test]
fn an_unreadable_record_does_not_forget_a_tree_choice() {
    let mut desk = Desk::new();
    let disk = files(&desk);
    repository(&disk, "/w/site", &["/w/fix"]);
    projects(&mut desk, ["/w/site"]);
    let mut window = desk.window();
    shows(&mut desk, &mut window, "/w/site", Some("/w/fix")).unwrap();
    let record = "/w/site/.git/worktrees/fix/gitdir";
    disk.mode(record, 0);
    desk.later(Duration::from_secs(3));
    let reply = lists(&mut desk, &mut window, Some("/w/site"));
    disk.mode(record, 0o644);
    desk.later(Duration::from_secs(3));
    let fresh = lists(&mut desk, &mut window, Some("/w/site")).unwrap();
    assert_eq!(fresh.root.as_str(), "/w/fix", "unreadable isn't gone");
    assert!(reply.is_err() || reply.unwrap().problem.is_some());
}

#[test]
fn an_overlong_rescan_is_not_reported_as_a_complete_one() {
    let mut desk = Desk::new();
    projects(&mut desk, ["/w/site"]);
    let mut window = desk.window();
    looks(&mut desk);
    desk.hears(&mut window);
    desk.asks(&mut window, ProjectRescan {});
    assert_eq!(desk.answer(&mut window), Heard::Pending);
    desk.later(Duration::from_secs(61));
    looks(&mut desk);
    let answers = desk.heard(&mut window);
    assert!(
        matches!(&answers[..], [Heard::Finished(answer)] if matches!(**answer, Heard::Refused(_))),
        "{answers:?}"
    );
}

#[test]
fn duplicate_conversation_folders_do_not_make_a_complete_scan_partial() {
    let mut desk = Desk::new();
    for folder in ["/w/a", "/w/b"] {
        files(&desk).folder(folder);
    }
    talked(&mut desk, &["/w/a", "/w/b"]);
    desk.later(Duration::from_secs(1));
    let found = vec![seen_at("/w/a", 5), seen_at("/w/a", 8), seen_at("/w/a", 3)];
    desk.does(|cx| super::super::seen(cx, found, true).unwrap());
    looks(&mut desk);
    assert_eq!(super::super::project_at(desk.model(), &place("/w/b")), None);
    let [only] = &rows(&desk)[..] else { panic!() };
    assert_eq!((only.used, only.created), (Some(Wall::at(8)), Some(Wall::at(3))));
}

#[test]
fn a_partial_update_does_not_answer_a_manual_rescan() {
    let mut desk = Desk::new();
    projects(&mut desk, ["/w/site"]);
    files(&desk).folder("/w/late");
    let mut window = desk.window();
    looks(&mut desk);
    desk.hears(&mut window);
    desk.asks(&mut window, ProjectRescan {});
    assert_eq!(desk.answer(&mut window), Heard::Pending);
    let whole = *desk.there.0.borrow().jobs.keys().next().unwrap();
    desk.later(Duration::from_secs(1));
    desk.does(|cx| super::super::seen(cx, vec![seen_at("/w/late", 7)], false).unwrap());
    let partial = *desk.there.0.borrow().jobs.keys().find(|slot| **slot != whole).unwrap();
    desk.works_in(partial, false);
    assert!(desk.heard(&mut window).is_empty(), "the requested scan is still running");
    desk.works_in(whole, false);
    assert_eq!(desk.answer(&mut window), finished(Heard::Done));
}

#[test]
fn an_old_positive_scan_cannot_undo_a_newer_complete_removal() {
    let mut desk = Desk::new();
    files(&desk).folder("/w/site");
    talked(&mut desk, &["/w/site"]);
    desk.later(Duration::from_secs(1));
    desk.does(|cx| super::super::seen(cx, vec![seen_at("/w/site", 5)], true).unwrap());
    let old = *desk.there.0.borrow().jobs.keys().next().unwrap();
    desk.later(Duration::from_secs(1));
    desk.does(|cx| super::super::seen(cx, vec![], true).unwrap());
    let new = *desk.there.0.borrow().jobs.keys().find(|slot| **slot != old).unwrap();
    desk.works_in(new, false);
    assert!(rows(&desk).is_empty());
    desk.works_in(old, false);
    assert!(rows(&desk).is_empty(), "the last conversation was removed");
}

#[test]
fn the_new_chats_folder_stops_being_a_project() {
    let mut desk = Desk::new();
    projects(&mut desk, ["/w/old", "/w/new"]);
    desk.does(|cx| super::super::holds(cx, [(Held::Chats, place("/w/new"))]));
    talked(&mut desk, &["/w/old", "/w/new"]);
    assert_eq!(rows(&desk).iter().map(|it| it.folder.as_str()).collect::<Vec<_>>(), ["/w/old"]);
    desk.does(|cx| super::super::holds(cx, [(Held::Chats, place("/w/old"))]));
    talked(&mut desk, &["/w/old", "/w/new"]);
    assert_eq!(rows(&desk).iter().map(|it| it.folder.as_str()).collect::<Vec<_>>(), ["/w/new"]);
}

#[test]
fn the_user_cannot_add_a_forgotten_folder_until_it_returns() {
    let mut desk = Desk::new();
    let [gone] = projects(&mut desk, ["/w/gone"]);
    files(&desk).delete("/w/gone");
    talked(&mut desk, &[]);
    desk.does(|cx| assert_eq!(super::super::forget_missing(cx, None), [gone]));
    let mut window = desk.window();
    assert_eq!(adds(&mut desk, &mut window, "/w/gone"), Err(ErrorCode::NotFound));
    assert!(rows(&desk).is_empty());
    files(&desk).folder("/w/gone");
    assert!(adds(&mut desk, &mut window, "/w/gone").is_ok());
    assert_eq!(rows(&desk).len(), 1);
}

#[test]
fn discovery_and_removal_leave_the_only_project_chosen() {
    let mut desk = Desk::new();
    let disk = files(&desk);
    repository(&disk, "/w/site", &[]);
    talked(&mut desk, &["/w/site"]);
    let here = Caller::UserHere {};
    let site = super::super::project_at(desk.model(), &place("/w/site")).unwrap();
    assert_eq!(super::super::selected(desk.model(), &here), Some(site));
    disk.folder("/w/other");
    talked(&mut desk, &["/w/site", "/w/other"]);
    let other = super::super::project_at(desk.model(), &place("/w/other")).unwrap();
    let mut window = desk.window();
    does(&mut desk, &mut window, ProjectSelect { project: other }).unwrap();
    talked(&mut desk, &["/w/site"]);
    assert_eq!(super::super::selected(desk.model(), &here), Some(site));
    assert_eq!(lists(&mut desk, &mut window, None).unwrap().root.as_str(), "/w/site");
}

#[test]
fn forgetting_a_nonrecent_folder_preserves_its_project_tree() {
    let mut desk = Desk::new();
    repository(&files(&desk), "/w/site", &["/w/fix"]);
    projects(&mut desk, ["/w/site"]);
    let mut window = desk.window();
    shows(&mut desk, &mut window, "/w/site", Some("/w/fix")).unwrap();
    let result = does(&mut desk, &mut window, WorkspaceForget { path: arg("/w/site") });
    assert_eq!(super::super::tree_root(desk.model(), &Caller::UserHere {}, &place("/w/site")), &place("/w/fix"));
    assert!(result.is_err(), "a project is not a recent folder");
}

#[test]
fn the_first_external_conversation_can_be_discovered_on_attach() {
    let mut desk = Desk::new();
    looks(&mut desk);
    assert!(rows(&desk).is_empty());
    desk.later(Duration::from_secs(181));
    desk.browser();
    assert!(desk.is_at_work("Looks {"), "even with no known folders the scan must start");
}

#[test]
fn an_attached_checkout_has_a_branch_and_a_commit() {
    let mut desk = Desk::new();
    let disk = files(&desk);
    repository(&disk, "/w/site", &[]);
    let commit = "ab".repeat(20);
    disk.put("/w/site/.git/refs/heads/main", format!("{commit}\n"));
    projects(&mut desk, ["/w/site"]);
    let mut window = desk.window();
    let reply = lists(&mut desk, &mut window, Some("/w/site")).unwrap();
    let main = &reply.worktrees[0];
    assert_eq!(main.branch.as_str(), "main");
    assert_eq!(main.head.as_ref().map(Line::as_str), Some(commit.as_str()));
}

#[test]
fn a_linked_checkout_lists_its_bare_repository_too() {
    let mut desk = Desk::new();
    let disk = files(&desk);
    disk.put("/w/repo.git/config", "[core]\n\tbare = true\n");
    disk.put("/w/repo.git/HEAD", "ref: refs/heads/main\n");
    disk.put("/w/repo.git/worktrees/fix/gitdir", "/w/fix/.git\n");
    disk.put("/w/repo.git/worktrees/fix/commondir", "../..\n");
    disk.put("/w/repo.git/worktrees/fix/HEAD", "ref: refs/heads/fix\n");
    disk.put("/w/fix/.git", "gitdir: /w/repo.git/worktrees/fix\n");
    projects(&mut desk, ["/w/fix"]);
    let mut window = desk.window();
    let reply = lists(&mut desk, &mut window, Some("/w/fix")).unwrap();
    assert_eq!(reply.worktrees.len(), 2);
    let main = &reply.worktrees[0];
    assert!(main.main && main.bare == Some(true));
    assert_eq!(main.path.as_str(), "/w/repo.git");
    assert_eq!(reply.worktrees[1].path.as_str(), "/w/fix");
}

#[test]
fn two_checkouts_of_one_repository_share_a_scan() {
    let mut desk = Desk::new();
    repository(&files(&desk), "/w/site", &["/w/fix"]);
    projects(&mut desk, ["/w/site", "/w/fix"]);
    let mut window = desk.window();
    looks(&mut desk);
    desk.later(Duration::from_secs(3));
    desk.hears(&mut window);
    for base in ["/w/site", "/w/fix"] {
        desk.asks(&mut window, WorktreeList { path: Some(arg(base)) });
        assert_eq!(desk.answer(&mut window), Heard::Pending);
    }
    assert_eq!(desk.there.0.borrow().jobs.len(), 1, "one repository, one reading");
    looks(&mut desk);
    assert_eq!(desk.heard(&mut window), [finished(Heard::Done), finished(Heard::Done)]);
}

#[test]
fn a_change_inside_the_gap_defers_the_next_read() {
    let mut desk = Desk::new();
    repository(&files(&desk), "/w/site", &["/w/fix"]);
    projects(&mut desk, ["/w/site"]);
    let mut window = desk.window();
    looks(&mut desk);
    desk.later(Duration::from_secs(3));
    lists(&mut desk, &mut window, Some("/w/site")).unwrap();
    desk.does(|cx| super::super::changed(cx, &place("/w/site/.git/HEAD")));
    desk.asks(&mut window, WorktreeList { path: Some(arg("/w/site")) });
    assert!(!desk.is_at_work("Looks {"), "no second read inside WT_GAP");
    desk.later(Duration::from_secs(2));
    assert!(desk.is_at_work("Looks {"), "the requested refresh was deferred, not lost");
}

#[test]
fn a_missing_duplicate_changes_the_name_only_when_it_returns() {
    let mut desk = Desk::new();
    let [site, other] = projects(&mut desk, ["/w/one/site", "/w/two/site"]);
    files(&desk).delete("/w/two/site");
    talked(&mut desk, &[]);
    assert!(row(&desk, other).missing);
    assert_eq!(row(&desk, site).name.as_str(), "site");
    files(&desk).folder("/w/two/site");
    talked(&mut desk, &[]);
    assert_eq!(row(&desk, site).name.as_str(), "/w/one/site");
}

#[test]
fn a_project_at_home_cannot_switch_to_its_other_checkout() {
    let mut desk = Desk::new();
    repository(&files(&desk), HOME, &["/w/dots"]);
    projects(&mut desk, [HOME]);
    let mut window = desk.window();
    assert!(shows(&mut desk, &mut window, HOME, Some("/w/dots")).is_err());
    assert_eq!(super::super::tree_root(desk.model(), &Caller::UserHere {}, &place(HOME)), &place(HOME));
}
