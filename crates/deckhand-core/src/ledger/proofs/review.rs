//! (for now) what the two reviews wrote, as they wrote it
use super::single::*;
use super::*;

use std::time::Duration;

mod a {
    use super::*;
    #[test]
    fn a_kill_before_act_does_not_take_somebody_elses_matching_text() {
        let mut desk = Desk::new();
        let mut user = desk.window();
        puts(&desk, "/w/n", "one\n");
        desk.runs(&mut user, "change /w/n~->mine & /w/new:->v");
        desk.works("Prepare");
        assert!(desk.is_at_work("Act"));

        desk.restart(Ends::Killed);
        puts(&desk, "/w/n", "one\nmine\nanother\n");
        puts(&desk, "/w/new", "v");
        let before = tree(&desk);
        rests(&mut desk);

        assert_eq!(tree(&desk), before);
    }

    #[test]
    fn cleanup_never_follows_a_replaced_change_folder() {
        let mut desk = Desk::new();
        let mut user = desk.window();
        puts(&desk, "/w/a", "a");
        puts(&desk, "/w/other/n", "theirs");
        runs(&mut desk, &mut user, "change /w/a:a>A").unwrap();

        let id = last(&desk);
        let name = kept(&desk).into_iter().next().unwrap();
        let at = format!("{HOME}/{KEEPING}/{name}");
        desk.asks(&mut user, LedgerUndo { what: one(id) });
        desk.works("Prepare");
        desk.works("Act");
        assert_eq!(text(&desk, "/w/a"), "a");

        let files = desk.there.0.borrow().files.clone();
        files.delete(&at);
        files.link(&at, "/w/other");
        rests(&mut desk);

        assert_eq!(text(&desk, "/w/other/n"), "theirs");
    }

    #[test]
    fn cleanup_does_not_own_every_folder_with_the_same_prefix() {
        let mut desk = Desk::new();
        let mut user = desk.window();
        puts(&desk, "/w/a", "a");
        runs(&mut desk, &mut user, "change /w/a:a>A").unwrap();
        let name = kept(&desk).into_iter().next().unwrap();
        let other = format!("{HOME}/{KEEPING}/{name}-saved/n");
        puts(&desk, &other, "theirs");

        let id = last(&desk);
        undoes(&mut desk, &mut user, one(id)).unwrap();
        assert_eq!(text(&desk, &other), "theirs");
    }

    #[test]
    fn a_kept_removal_is_checked_again_when_it_is_installed() {
        let mut desk = Desk::new();
        let mut user = desk.window();
        puts(&desk, "/w/a", "a");
        runs(&mut desk, &mut user, "change /w/a:a>-").unwrap();
        let id = last(&desk);
        let name = kept(&desk).into_iter().next().unwrap();
        let at = format!("{HOME}/{KEEPING}/{name}/0");

        desk.asks(&mut user, LedgerUndo { what: one(id) });
        desk.works("Prepare");
        assert!(desk.is_at_work("Act"));
        desk.there.0.borrow().files.put_anew(&at, "other");
        rests(&mut desk);

        assert!(answered(&mut desk, &mut user).unwrap().is_err());
        assert_eq!(text(&desk, "/w/a"), "-");
        assert_eq!(text(&desk, &at), "other");
        assert_ne!(row(&mut desk, &mut user, id).state, LedgerState::Reverted);
    }

    #[test]
    fn a_move_into_a_folder_that_moved_does_not_claim_the_old_destination() {
        let mut desk = Desk::new();
        let mut user = desk.window();
        let files = desk.there.0.borrow().files.clone();
        files.put("/w/a", "a");
        files.folder("/w/f");
        desk.runs(&mut user, "change /w/a=>/w/f/b");
        desk.works("Sees");
        desk.works("Prepare");
        files.meanwhile(0, |files| files.rename("/w/f", "/w/g"));
        rests(&mut desk);

        let answer = answered(&mut desk, &mut user).unwrap();
        assert!(files.steps().all_happened());
        if answer.is_ok() {
            let id = last(&desk);
            assert_eq!(undoes(&mut desk, &mut user, one(id)).unwrap().undone, [id]);
            assert_eq!(text(&desk, "/w/a"), "a");
        } else {
            assert!(text(&desk, "/w/a") == "a" || changes(&desk).iter().any(|(_, row)| row.is_under_way()));
        }
    }

    #[test]
    fn cancelling_record_does_not_settle_the_broken_change() {
        let mut desk = Desk::new();
        let mut user = broken(&mut desk);
        let id = last(&desk);
        let before = kept(&desk);
        let news = desk.model().probe.live("ledger").map(String::from);
        let request = desk.asks(&mut user, LedgerRecord { kind: LedgerKind::Skill, path: FileArg::new("/w/a").unwrap(), summary: None, why: None });
        desk.works("LookAt");
        assert!(desk.is_at_work("Prepare"));
        desk.asks(&mut user, RequestCancel { request });
        rests(&mut desk);

        assert_eq!(text(&desk, "/w/a"), "theirs");
        assert_eq!(kept(&desk), before);
        assert!(is_open(desk.model(), &Place::new("/w/a").unwrap()));
        assert_eq!(row(&mut desk, &mut user, id).state, LedgerState::Pending);
        assert_eq!(desk.model().probe.live("ledger").map(String::from), news);
    }

    #[test]
    fn an_outside_repair_keeps_its_source_until_it_finishes() {
        let mut desk = Desk::new();
        let mut user = desk.window();
        puts(&desk, "/w/a", "a");
        runs(&mut desk, &mut user, "change /w/a:a>A").unwrap();
        puts(&desk, "/w/a", "theirs");
        assert_eq!(checks(&mut desk, &mut user, None).changed_outside.len(), 1);
        let id = last(&desk);

        desk.asks(&mut user, LedgerUndo { what: one(id) });
        assert!(desk.is_at_work("Prepare"));
        desk.does(|cx| {
            for n in 0..=crate::limits::CHANGES_KEPT_MAX {
                probe::does(cx, &format!("choose x{n} 1"));
            }
        });
        desk.later(Duration::ZERO);
        if desk.is_at_work("Clear") {
            desk.works("Clear");
        }
        rests(&mut desk);

        let done = answered(&mut desk, &mut user).unwrap().unwrap().read::<LedgerUndo>().unwrap();
        assert_eq!(done.undone, [id]);
        assert_eq!(text(&desk, "/w/a"), "A");
    }

    #[test]
    fn a_choice_and_the_fact_that_it_undid_another_have_one_commit() {
        let mut desk = Desk::new();
        let mut user = desk.window();
        runs(&mut desk, &mut user, "choose x 1").unwrap();
        let id = last(&desk);
        desk.there.0.borrow_mut().snapshots = Some(vec![]);
        undoes(&mut desk, &mut user, one(id)).unwrap();

        let snapshots = desk.there.0.borrow_mut().snapshots.take().unwrap();
        let first_with_both = snapshots.into_iter().find(|store| store.keys().filter(|(table, _)| table == "changes").count() == 2).expect("the command restoring x has committed");
        desk.there.0.borrow_mut().store = first_with_both;
        desk.restart(Ends::Killed);
        let mut user = desk.window();

        assert_eq!(desk.model().probe.row("x"), Some("-"));
        assert_eq!(row(&mut desk, &mut user, id).state, LedgerState::Reverted);
        assert_eq!(changes(&desk).last().unwrap().1.undoes, Some(id));
    }

    #[test]
    fn two_names_of_one_file_do_not_get_two_workers() {
        let mut desk = Desk::new();
        let (mut user, mut other) = (desk.window(), desk.agent(1, Level::Free));
        let files = desk.there.0.borrow().files.clone();
        files.put("/w/a", "a");
        files.name("/w/a", "/w/b");

        desk.runs(&mut user, "change /w/a:a>-");
        desk.works("Prepare");
        assert!(desk.is_at_work("Act"));
        desk.runs(&mut other, "change /w/b:a>-");
        if desk.is_at_work("Prepare") {
            desk.works("Prepare");
        }
        assert_eq!(answered(&mut desk, &mut other), Some(Err(ErrorCode::Busy)));
        rests(&mut desk);

        assert_eq!(text(&desk, "/w/b"), "a");
        assert!(!is_open(desk.model(), &Place::new("/w/b").unwrap()));
    }

    #[test]
    fn a_new_tree_has_to_fit_the_checks_that_undo_requires() {
        let mut desk = Desk::new();
        let mut user = desk.window();
        let deep = "d/".repeat(crate::limits::FOLDER_DEPTH_MAX + 1);
        let script = format!("change /w/f:->{{{deep}x=x}}");

        assert_eq!(runs(&mut desk, &mut user, &script), Err(ErrorCode::TooLarge));
        assert!(tree(&desk).is_empty());
        assert!(changes(&desk).is_empty());
        is_at_rest(&desk);
    }

    #[test]
    fn a_line_cannot_make_the_file_too_large_to_read_back() {
        let mut desk = Desk::new();
        let mut user = desk.window();
        let files = desk.there.0.borrow().files.clone();
        let before = vec![b'x'; crate::limits::HASHED_FILE_BYTES_MAX];
        files.put("/w/n", before.clone());

        assert_eq!(runs(&mut desk, &mut user, "change /w/n~->y"), Err(ErrorCode::TooLarge));
        assert_eq!(files.get("/w/n").unwrap(), before);
        assert!(changes(&desk).is_empty());
    }

    #[test]
    fn purge_follows_a_line_through_every_earlier_version() {
        let mut desk = Desk::new();
        let mut user = desk.window();
        puts(&desk, "/w/n", "first\nother\n");
        runs(&mut desk, &mut user, "change /w/n~first>second").unwrap();
        runs(&mut desk, &mut user, "change /w/n~second>third").unwrap();
        runs(&mut desk, &mut user, "purge /w/n~third>-").unwrap();

        assert_eq!(text(&desk, "/w/n"), "other\n");
        let all = desk.there.0.borrow().files.all();
        assert!(!all.iter().any(|(_, _, text)| text == b"first" || text == b"second"));
        is_at_rest(&desk);
    }

    #[test]
    fn a_late_conflict_stops_the_rest_of_a_bulk_undo() {
        let mut desk = Desk::new();
        let mut user = desk.window();
        for name in ["a", "b", "c"] {
            puts(&desk, &format!("/w/{name}"), "0");
            runs(&mut desk, &mut user, &format!("change /w/{name}:0>1")).unwrap();
        }
        let newest = last(&desk);
        desk.asks(&mut user, LedgerUndo { what: since(Wall::at(0)) });
        desk.works("Prepare");
        desk.works("Act");
        desk.works("Prepare");
        puts(&desk, "/w/b", "theirs");
        rests(&mut desk);

        let done = answered(&mut desk, &mut user).unwrap().unwrap().read::<LedgerUndo>().unwrap();
        assert_eq!(done.undone, [newest]);
        assert_eq!(done.skipped.len(), 2);
        assert_eq!(["/w/a", "/w/b", "/w/c"].map(|at| text(&desk, at)), ["1", "theirs", "0"]);
    }

    #[test]
    fn preflight_writes_nothing_and_every_old_text_precedes_act() {
        let mut desk = Desk::new();
        let mut user = desk.window();
        let files = desk.there.0.borrow().files.clone();
        files.put("/w/a", "a");
        files.put("/w/n", "one\ntwo\n");

        let cores = desk.cores();
        files.dies(0);
        desk.runs(&mut user, "change /w/a:a>A & /w/n~missing>new");
        desk.works("Prepare");
        assert_eq!(desk.cores(), cores, "a disk change preceded refusal");
        files.is_well();
        rests(&mut desk);
        assert_eq!(answered(&mut desk, &mut user), Some(Err(ErrorCode::Stale)));

        desk.runs(&mut user, "change /w/a:a>A & /w/n~two>2");
        desk.works("Prepare");
        assert!(desk.is_at_work("Act"));
        let name = kept(&desk).into_iter().next().unwrap();
        let at = format!("{HOME}/{KEEPING}/{name}");
        assert_eq!(files.get(format!("{at}/texts/0")).unwrap(), b"a");
        assert_eq!(files.get(format!("{at}/texts/1")).unwrap(), b"two");
        assert!(files.unsynced(&at).is_empty());
        assert_eq!(text(&desk, "/w/a"), "a");
        assert_eq!(text(&desk, "/w/n"), "one\ntwo\n");
        rests(&mut desk);
    }
}
mod b {
    use super::*;
    #[test]
    fn since_takes_each_place_back_to_that_moment() {
        let mut desk = Desk::new();
        let mut user = desk.window();
        puts(&desk, "/w/a", "a");
        runs(&mut desk, &mut user, "change /w/a:a>b").unwrap();
        runs(&mut desk, &mut user, "change /w/a:b>c").unwrap();
        let done = undoes(&mut desk, &mut user, since(Wall::at(0))).unwrap();
        assert_eq!((done.undone.len(), text(&desk, "/w/a")), (2, "a".into()));
    }

    #[test]
    fn a_reconciled_repair_id_never_undoes_the_original_edit() {
        let mut desk = Desk::new();
        let mut user = desk.window();
        puts(&desk, "/w/a", "a");
        runs(&mut desk, &mut user, "change /w/a:a>b").unwrap();
        puts(&desk, "/w/a", "outside");
        assert_eq!(checks(&mut desk, &mut user, None).changed_outside.len(), 1);
        let repair = list(&mut desk, &mut user).changes.into_iter().find(|it| it.state == LedgerState::ChangedOutside && it.undoable).unwrap().change;
        puts(&desk, "/w/a", "b");
        assert!(checks(&mut desk, &mut user, None).changed_outside.is_empty());
        let result = undoes(&mut desk, &mut user, one(repair));
        assert!(result.is_err() || result.unwrap().undone.is_empty());
        assert_eq!(text(&desk, "/w/a"), "b");
    }

    #[test]
    fn a_current_member_is_repairable_after_its_group_was_superseded() {
        let mut desk = Desk::new();
        let mut user = desk.window();
        puts(&desk, "/w/a", "a");
        puts(&desk, "/w/b", "b");
        runs(&mut desk, &mut user, "change /w/a:a>A & /w/b:b>B").unwrap();
        runs(&mut desk, &mut user, "change /w/b:B>C").unwrap();
        puts(&desk, "/w/a", "outside");
        let checked = checks(&mut desk, &mut user, None);
        assert_eq!(checked.changed_outside.len(), 1);
        let repair = list(&mut desk, &mut user).changes.into_iter().find(|it| it.state == LedgerState::ChangedOutside && it.undoable).expect("the current A can still be repaired");
        undoes(&mut desk, &mut user, one(repair.change)).unwrap();
        assert_eq!([text(&desk, "/w/a"), text(&desk, "/w/b")], ["A", "C"]);
    }

    #[test]
    fn an_undo_to_the_actual_predecessor_is_clean() {
        let mut desk = Desk::new();
        let mut user = desk.window();
        puts(&desk, "/w/a", "old");
        records(&mut desk, &mut user, "/w/a").unwrap();
        puts(&desk, "/w/a", "external");
        runs(&mut desk, &mut user, "change /w/a:external>new").unwrap();
        let id = last(&desk);
        undoes(&mut desk, &mut user, one(id)).unwrap();
        assert_eq!(text(&desk, "/w/a"), "external");
        let checked = checks(&mut desk, &mut user, Some("/w/a"));
        assert_eq!((checked.checked.get(), checked.changed_outside.len()), (1, 0));
    }

    #[test]
    fn current_removal_survives_the_recent_history_window() {
        let mut desk = Desk::new();
        let mut user = desk.window();
        puts(&desk, "/w/a", "a");
        runs(&mut desk, &mut user, "change /w/a:a>-").unwrap();
        let removed = last(&desk);
        desk.does(|cx| {
            for n in 0..crate::limits::CHANGES_KEPT_MAX {
                probe::does(cx, &format!("choose x {n}"));
            }
        });
        rests(&mut desk);
        desk.restart(Ends::Killed);
        let mut user = desk.window();
        rests(&mut desk);
        assert_eq!(checks(&mut desk, &mut user, Some("/w/a")).checked.get(), 1);
        let done = undoes(&mut desk, &mut user, one(removed)).unwrap();
        assert_eq!((done.undone, text(&desk, "/w/a")), (vec![removed], "a".into()));
    }

    #[test]
    fn the_list_names_all_members_even_without_a_summary() {
        let mut desk = Desk::new();
        let mut user = desk.window();
        let parts =
            ["/w/first", "/w/second"].map(|path| Part::Whole { at: Place::new(path).unwrap(), was: Image::Nothing, to: Some(New::File(NewFile { text: b"x".as_slice().into(), mode: 0o644 })) });
        let change = Change { kind: LedgerKind::Skill, action: Line::new("saved").unwrap(), summary: None, why: None, parts: parts.into(), is_kept: true };
        desk.does(|cx| {
            probe::begin_to_change(cx, change, "live came done or live came WHY").unwrap();
        });
        rests(&mut desk);
        let listed = list(&mut desk, &mut user);
        let told = serde_json::to_string(&listed).unwrap();
        for path in ["/w/first", "/w/second"] {
            assert!(told.contains(path), "{path}: {told}");
        }
    }

    #[test]
    fn undo_never_redirects_to_another_file_with_the_same_text() {
        let mut desk = Desk::new();
        let mut user = desk.window();
        puts(&desk, "/w/a", "a");
        puts(&desk, "/w/other", "A");
        runs(&mut desk, &mut user, "change /w/a:a>A").unwrap();
        let id = last(&desk);
        let files = desk.there.0.borrow().files.clone();
        files.delete("/w/a");
        files.link("/w/a", "/w/other");
        let result = undoes(&mut desk, &mut user, one(id));
        assert_eq!(text(&desk, "/w/other"), "A");
        assert!(result.is_err() || result.unwrap().undone.is_empty());
    }

    #[test]
    fn recovery_leaves_a_replacement_inode_even_with_equal_bytes() {
        let mut desk = Desk::new();
        let mut user = desk.window();
        puts(&desk, "/w/a", "a");
        puts(&desk, "/w/b", "b");
        desk.runs(&mut user, "change /w/a:a>A & /w/b:b>B");
        desk.works("Prepare");
        let files = desk.there.0.borrow().files.clone();
        // (the first is done, and that is written down)
        files.dies(2 * NOTE + 1);
        desk.works("Act");
        files.is_well();
        assert_eq!(text(&desk, "/w/a"), "A");
        files.put_anew("/w/a", "A");
        let theirs = files.thing("/w/a").unwrap().id;
        rests(&mut desk);
        assert_eq!(files.thing("/w/a").unwrap().id, theirs);
        assert_eq!(text(&desk, "/w/a"), "A");
        assert!(is_open(desk.model(), &Place::new("/w/a").unwrap()));
    }

    #[test]
    fn two_names_of_the_same_file_never_have_two_acts() {
        let mut desk = Desk::new();
        let mut user = desk.window();
        puts(&desk, "/w/a", "a");
        desk.there.0.borrow().files.name("/w/a", "/w/also");
        desk.runs(&mut user, "change /w/a:a>A");
        desk.works("Prepare");
        assert!(desk.is_at_work("Act"));
        desk.runs(&mut user, "change /w/also:a>B");
        if desk.is_at_work("Prepare") {
            desk.works("Prepare");
        }
        assert_eq!(answered(&mut desk, &mut user), Some(Err(ErrorCode::Busy)));
        rests(&mut desk);
    }

    #[test]
    fn an_unreadable_target_is_not_a_clean_check() {
        let mut desk = Desk::new();
        let mut user = desk.window();
        puts(&desk, "/w/a", "a");
        runs(&mut desk, &mut user, "change /w/a:a>A").unwrap();
        desk.there.0.borrow().files.mode("/w/a", 0);
        desk.asks(&mut user, LedgerCheck { kind: None, path: Some(FileArg::new("/w/a").unwrap()) });
        rests(&mut desk);
        if let Ok(answer) = answered(&mut desk, &mut user).unwrap() {
            let result = answer.read::<LedgerCheck>().unwrap();
            assert!(
                result.changed_outside.is_empty() && result.unreadable.iter().flatten().any(|it| it.as_str().starts_with("/w/a: ")),
                "the caller was not told that /w/a could not be checked: {result:?}"
            );
        }
    }

    /// It can be undone only where exactly what it wrote is there. So nothing is lost, whatever the one says that can't be read.
    #[test]
    fn over_what_an_unreadable_successor_wrote_nothing_is_undone() {
        for (there, then) in [("B", "B"), ("A", "a")] {
            let mut desk = Desk::new();
            let mut user = desk.window();
            puts(&desk, "/w/a", "a");
            runs(&mut desk, &mut user, "change /w/a:a>A").unwrap();
            let first = last(&desk);
            runs(&mut desk, &mut user, "change /w/a:A>B").unwrap();
            let key = ("changes".to_string(), format!("\"{}\"", last(&desk)));
            desk.there.0.borrow_mut().store.insert(key, "{\"kind\":\"of_later\"}".into());
            desk.restart(Ends::Killed);
            let mut user = desk.window();
            puts(&desk, "/w/a", there);
            assert!(list(&mut desk, &mut user).unreadable.is_some());
            assert_eq!(undoes(&mut desk, &mut user, one(first)).unwrap().undone.is_empty(), there == then);
            assert_eq!(text(&desk, "/w/a"), then);
        }
    }

    #[test]
    fn a_change_that_cannot_be_undone_is_not_admitted() {
        use crate::limits::{FOLDER_DEPTH_MAX, KEPT_TEXT_BYTES_MAX};
        let mut desk = Desk::new();
        let mut user = desk.window();
        puts(&desk, "/w/a", "a");
        let change = Change {
            kind: LedgerKind::Skill,
            action: Line::new("saved").unwrap(),
            summary: None,
            why: None,
            parts: vec![Part::Whole { at: Place::new("/w/a").unwrap(), was: Image::of_text(b"a"), to: Some(New::File(NewFile { text: vec![b'x'; KEPT_TEXT_BYTES_MAX + 1].into(), mode: 0o644 })) }],
            is_kept: true,
        };
        let mut begun = Ok(());
        desk.does(|cx| {
            begun = probe::begin_to_change(cx, change, "live came done or live came WHY");
        });
        rests(&mut desk);
        if begun.is_ok() && desk.model().probe.live("came") == Some("done") {
            let id = last(&desk);
            assert_eq!(undoes(&mut desk, &mut user, one(id)).unwrap().undone, [id]);
        }
        assert_eq!(text(&desk, "/w/a"), "a");

        let script = format!("change /w/f:->{{{}x=x}}", "d/".repeat(FOLDER_DEPTH_MAX + 1));
        assert_eq!(runs(&mut desk, &mut user, &script), Err(ErrorCode::TooLarge));
        assert!(desk.there.0.borrow().files.thing("/w/f").is_none());
    }

    #[test]
    fn an_oversized_record_is_not_silently_left_without_its_snapshot() {
        let mut desk = Desk::new();
        let mut user = desk.window();
        desk.there.0.borrow().files.put("/w/a", vec![b'x'; crate::limits::KEPT_TEXT_BYTES_MAX + 1]);
        assert_eq!(records(&mut desk, &mut user, "/w/a"), Err(ErrorCode::TooLarge));
        assert!(list(&mut desk, &mut user).changes.is_empty());
        is_at_rest(&desk);
    }

    #[test]
    fn a_purge_forgets_the_whole_line_history() {
        let mut desk = Desk::new();
        let mut user = desk.window();
        puts(&desk, "/w/n", "private1\nother\n");
        runs(&mut desk, &mut user, "change /w/n~private1>private2").unwrap();
        runs(&mut desk, &mut user, "change /w/n~private2>private3").unwrap();
        runs(&mut desk, &mut user, "purge /w/n~private3>-").unwrap();
        rests(&mut desk);
        let all = desk.there.0.borrow().files.all();
        assert!(!all.iter().any(|(_, _, text)| String::from_utf8_lossy(text).contains("private")));
        assert_eq!(text(&desk, "/w/n"), "other\n");
    }

    #[test]
    fn a_refused_record_does_not_settle_a_broken_change() {
        let mut desk = Desk::new();
        let mut user = broken(&mut desk);
        let id = last(&desk);
        let before = kept(&desk);
        desk.asks(&mut user, LedgerRecord { kind: LedgerKind::Skill, path: FileArg::new("/w/a").unwrap(), why: None, summary: None });
        desk.works("LookAt");
        desk.there.0.borrow().files.mode("/w/a", 0);
        rests(&mut desk);
        assert!(answered(&mut desk, &mut user).unwrap().is_err());
        assert_eq!(row(&mut desk, &mut user, id).state, LedgerState::Pending);
        assert!(is_open(desk.model(), &Place::new("/w/a").unwrap()));
        assert_eq!(kept(&desk), before);
    }

    #[test]
    fn an_agent_cannot_even_park_an_undo_of_harness_settings() {
        let mut desk = Desk::new();
        let mut user = desk.window();
        let mut agent = desk.agent(1, Level::Free);
        lets_agents_undo(&mut desk);
        puts(&desk, "/w/settings", "old");
        runs(&mut desk, &mut user, "set kind settings; change /w/settings:old>new").unwrap();
        let id = last(&desk);
        desk.asks(&mut agent, LedgerUndo { what: one(id) });
        rests(&mut desk);
        assert!(matches!(desk.heard(&mut agent).last(), Some(Heard::Refused(_))));
        assert_eq!(text(&desk, "/w/settings"), "new");
        assert_eq!(undoes(&mut desk, &mut user, one(id)).unwrap().undone, [id]);
    }

    #[test]
    fn list_kind_is_applied_before_limit() {
        let mut desk = Desk::new();
        let mut user = desk.window();
        runs(&mut desk, &mut user, "change /w/a:->a").unwrap();
        let skill = last(&desk);
        runs(&mut desk, &mut user, "choose x 1").unwrap();
        for limit in [Positive::new(1), None] {
            desk.asks(&mut user, LedgerList { kind: Some(LedgerKind::Skill), limit, after: None });
            let result = answered(&mut desk, &mut user).unwrap().unwrap().read::<LedgerList>().unwrap();
            let ids: Vec<_> = result.changes.into_iter().map(|row| row.change).collect();
            assert_eq!(ids, [skill]);
        }
    }
}
