//! review A
use super::*;

#[test]
fn an_unreadable_alias_does_not_cost_a_project_its_id() {
    let mut desk = Desk::new();
    let disk = files(&desk);
    disk.folder("/w/site");
    disk.link("/aliases/site", "/w/site");
    talked(&mut desk, &["/aliases/site"]);
    let site = super::super::project_at(desk.model(), &place("/w/site")).unwrap();

    disk.mode("/aliases", 0);
    desk.restart(Ends::Killed);
    looks(&mut desk);
    talked(&mut desk, &["/aliases/site"]);
    assert_eq!(
        super::super::project_at(desk.model(), &place("/w/site")),
        Some(site),
        "the conversation is still there; its name could not be resolved"
    );

    disk.mode("/aliases", 0o755);
    talked(&mut desk, &["/aliases/site"]);
    assert_eq!(super::super::project_at(desk.model(), &place("/w/site")), Some(site));

    talked(&mut desk, &[]);
    assert_eq!(super::super::project_at(desk.model(), &place("/w/site")), None);
}

#[test]
fn an_unreadable_checkout_record_does_not_forget_the_tree() {
    let mut desk = Desk::new();
    let disk = files(&desk);
    repository(&disk, "/w/site", &["/w/fix"]);
    projects(&mut desk, ["/w/site"]);
    let mut window = desk.window();
    shows(&mut desk, &mut window, "/w/site", Some("/w/fix")).unwrap();

    disk.mode("/w/site/.git/worktrees/fix", 0);
    desk.later(Duration::from_secs(3));
    let reply = lists(&mut desk, &mut window, Some("/w/site")).unwrap();
    let incomplete = reply.problem.is_some();

    disk.mode("/w/site/.git/worktrees/fix", 0o755);
    desk.restart(Ends::Killed);
    looks(&mut desk);
    assert_eq!(
        super::super::tree_root(desk.model(), &Caller::UserHere {}, &place("/w/site")),
        &place("/w/fix"),
        "a failure to read is not a decision to reset the tree"
    );
    assert!(incomplete, "the list must say that it could not be read whole");
}

#[test]
fn a_rescan_that_timed_out_does_not_say_done() {
    let mut desk = Desk::new();
    projects(&mut desk, ["/w/site"]);
    let mut window = desk.window();
    looks(&mut desk);
    desk.hears(&mut window);

    desk.asks(&mut window, ProjectRescan {});
    assert_eq!(desk.answer(&mut window), Heard::Pending);
    desk.later(Duration::from_secs(66));
    assert_eq!(
        desk.answer(&mut window),
        finished(Heard::Refused(ErrorCode::Timeout))
    );
    looks(&mut desk);
    assert!(desk.heard(&mut window).is_empty());
}

#[test]
fn a_late_discovery_does_not_bring_back_a_deleted_conversation() {
    let mut desk = Desk::new();
    files(&desk).folder("/w/site");
    talked(&mut desk, &["/w/site"]);
    let site = place("/w/site");
    assert!(super::super::project_at(desk.model(), &site).is_some());

    desk.later(Duration::from_secs(1));
    desk.does(|cx| super::super::seen(cx, vec![seen_at("/w/site", 6)], false).unwrap());
    let old = *desk.there.0.borrow().jobs.keys().next().unwrap();

    desk.later(Duration::from_secs(1));
    desk.does(|cx| super::super::seen(cx, vec![], true).unwrap());
    let newer = *desk.there.0.borrow().jobs.keys().find(|slot| **slot != old).unwrap();
    desk.works_in(newer, false);
    assert_eq!(super::super::project_at(desk.model(), &site), None);

    desk.works_in(old, false);
    assert_eq!(
        super::super::project_at(desk.model(), &site),
        None,
        "the newer census already established that the conversation is gone"
    );
}

#[test]
fn a_partial_discovery_does_not_finish_a_rescan() {
    let mut desk = Desk::new();
    projects(&mut desk, ["/w/site"]);
    let mut window = desk.window();
    looks(&mut desk);
    desk.hears(&mut window);

    desk.asks(&mut window, ProjectRescan {});
    assert_eq!(desk.answer(&mut window), Heard::Pending);
    let scan = *desk.there.0.borrow().jobs.keys().next().unwrap();

    desk.later(Duration::from_secs(1));
    desk.does(|cx| super::super::seen(cx, vec![seen_at("/w/site", 7)], false).unwrap());
    let partial = *desk.there.0.borrow().jobs.keys().find(|slot| **slot != scan).unwrap();
    desk.works_in(partial, false);
    assert!(desk.heard(&mut window).is_empty(), "the scan is still running");

    desk.works_in(scan, false);
    assert_eq!(desk.answer(&mut window), finished(Heard::Done));
}

#[test]
fn resetting_a_tree_wins_over_an_earlier_pending_choice() {
    let mut desk = Desk::new();
    repository(&files(&desk), "/w/site", &["/w/fix"]);
    projects(&mut desk, ["/w/site"]);
    let mut window = desk.window();
    looks(&mut desk);
    desk.hears(&mut window);

    let choose = |path: Option<&str>| FileTreeSetRoot {
        base: Some(arg("/w/site")),
        path: path.map(arg),
    };
    desk.asks(&mut window, choose(Some("/w/fix")));
    assert_eq!(desk.answer(&mut window), Heard::Pending);
    desk.asks(&mut window, choose(None));
    assert_eq!(desk.answer(&mut window), Heard::Done);
    looks(&mut desk);

    let base = place("/w/site");
    assert_eq!(super::super::tree_root(desk.model(), &Caller::UserHere {}, &base), &base);
    desk.restart(Ends::Killed);
    looks(&mut desk);
    assert_eq!(super::super::tree_root(desk.model(), &Caller::UserHere {}, &base), &base);
}

#[test]
fn a_moved_project_does_not_give_its_name_to_the_replacement() {
    let mut desk = Desk::new();
    let [site] = projects(&mut desk, ["/w/site"]);
    let mut window = desk.window();
    does(
        &mut desk,
        &mut window,
        ProjectRename { project: site, name: Line::new("Shop").unwrap() },
    ).unwrap();

    let disk = files(&desk);
    disk.rename("/w/site", "/w/moved");
    disk.folder("/w/site");
    desk.later(Duration::from_secs(1));
    talked(&mut desk, &["/w/site", "/w/moved"]);

    assert_eq!(super::super::project_at(desk.model(), &place("/w/moved")), Some(site));
    assert_eq!(row(&desk, site).name.as_str(), "Shop");
    let other = super::super::project_at(desk.model(), &place("/w/site")).unwrap();
    assert_ne!(other, site);
    assert_ne!(row(&desk, other).name.as_str(), "Shop");
}

#[test]
fn a_new_repository_at_the_same_path_has_no_old_git_facts() {
    let mut desk = Desk::new();
    let disk = files(&desk);
    repository(&disk, "/w/site", &[]);
    projects(&mut desk, ["/w/site"]);
    let mut window = desk.window();
    looks(&mut desk);

    desk.does(|cx| {
        super::super::git_says(
            cx,
            &place("/w/site"),
            Worked { dirty: true, ahead: Some(2_u32.into()), ..Worked::default() },
        );
    });
    let before = lists(&mut desk, &mut window, Some("/w/site")).unwrap();
    assert!(before.worktrees[0].dirty);

    disk.rename("/w/site", "/w/old");
    repository(&disk, "/w/site", &[]);
    desk.later(Duration::from_secs(3));
    let after = lists(&mut desk, &mut window, Some("/w/site")).unwrap();
    assert_eq!(after.worktrees.len(), 1);
    assert_eq!(
        (after.worktrees[0].dirty, after.worktrees[0].ahead),
        (false, None),
        "nobody has reported Git facts for this repository yet"
    );
}
