use std::{cell::Cell, rc::Rc, time::Duration};

use deckhand_files::acts::Sync;

use super::*;
use crate::{
    ledger::{Came, How, Piece, Stands, undo},
    probe::Probe,
};

#[test]
fn a_direct_change_follows_no_link_and_an_archive_stays_after_undo() {
    let mut desk = Desk::new();
    let mut user = desk.window();
    let files = desk.there.0.borrow().files.clone();
    files.put("/w/a", "a");
    files.link("/w/b", "/w/a");
    files.link("/w/other", "/w");
    let file = || NewFile { text: b"a".as_slice().into(), mode: 0o600 };
    let run = |desk: &mut Desk, parts| {
        let change = Change { kind: LedgerKind::Prompt, action: Line::cleaned("archived"), summary: None, why: None, parts, is_kept: true };
        desk.does(|cx| begin_to_change(cx, change, "live came done or live came WHY").unwrap());
        rests(desk);
    };
    let before = tree(&desk);
    for path in ["/w/b", "/w/other/a"] {
        run(&mut desk, vec![Part::Direct { at: Place::new(path).unwrap(), was: Image::of_text(b"a"), to: Some(New::File(file())) }]);
        assert_eq!(tree(&desk), before);
        assert!(changes(&desk).is_empty());
    }
    let copy = Part::Archive { at: Place::new("/w/old/a").unwrap(), copy: New::File(file()) };
    let remove = Part::Direct { at: Place::new("/w/a").unwrap(), was: Image::of_text(b"a"), to: None };
    run(&mut desk, vec![copy, remove]);
    assert_eq!(text(&desk, "/w/a"), "-");
    let id = last(&desk);
    assert_eq!(undoes(&mut desk, &mut user, one(id)).unwrap().undone, [id]);
    assert_eq!(["/w/a", "/w/old/a"].map(|at| text(&desk, at)), ["a", "a"]);
    is_at_rest(&desk);
}

/// Every kind of part, there and back and there again. Whoever undoes an undo has the change again.
#[test]
fn a_change_goes_back_and_comes_again() {
    let mut desk = Desk::new();
    let mut user = desk.window();
    for (path, text) in [("/w/a", "a"), ("/w/gone", "g"), ("/w/n", "one\ntwo\n"), ("/w/old/x", "x"), ("/w/m/deep/y", "y")] {
        puts(&desk, path, text);
    }
    desk.there.0.borrow().files.mode("/w/a", 0o600);
    let before = tree(&desk);
    runs(&mut desk, &mut user, "change /w/a:a>b & /w/gone:g>- & /w/n~two>2 & /w/old:{x=x}>- & /w/f/new:->{z=z,s/t=t} & /w/m=>/w/k/m").unwrap();
    let after = tree(&desk);
    assert_eq!(after, ["a 600: b", "f/ 755", "f/new/ 755", "f/new/s/ 755", "f/new/s/t 644: t", "f/new/z 644: z", "k/ 755", "k/m/ 755", "k/m/deep/ 755", "k/m/deep/y 644: y", "n 644: one\n2\n"]);
    for turn in 0..3 {
        for expected in [&before, &after] {
            let id = last(&desk);
            assert_eq!(undoes(&mut desk, &mut user, one(id)).unwrap().undone, [id], "{turn}");
            assert_eq!(&tree(&desk), expected, "{turn}");
        }
        is_at_rest(&desk);
    }
    // The first can't be undone again: what it had done was undone, and done anew.
    let first = changes(&desk)[0].0;
    assert_eq!(undoes(&mut desk, &mut user, one(first)).unwrap_err(), ErrorCode::AlreadyDone);
}

/// How often a change waits for the drive: three times in the store (its folder's name, that it begins, that it is done), for its folder and
/// for its texts, once for each part, and once between two. (Here each part is a new file. A save waits once, too: `deckhand_files::syncs`.)
#[test]
fn a_change_of_five_waits_fourteen_times_for_the_drive() {
    for (parts, expected) in [(1, 6), (5, 14)] {
        let mut desk = Desk::new();
        let mut user = desk.window();
        // (the first one makes the ledger's own folders)
        runs(&mut desk, &mut user, "change /w/first:->x").unwrap();
        let files = desk.there.0.borrow().files.clone();
        files.syncs();
        desk.there.0.borrow_mut().trail.clear();
        let parts: Vec<_> = (0..parts).map(|n| format!("/w/{n}:->A")).collect();
        runs(&mut desk, &mut user, &format!("change {}", parts.join(" & "))).unwrap();
        let commits = desk.there.0.borrow().trail.iter().filter(|it| *it == "commit PowerCut").count();
        assert_eq!(commits + files.syncs().into_iter().filter(|how| *how == Sync::Kept).count(), expected);
    }
}

/// Nothing is written before all parts were looked at, and what goes is kept before that.
#[test]
fn one_part_that_isnt_as_it_was_said_to_be_stops_all() {
    let mut desk = Desk::new();
    let mut user = desk.window();
    puts(&desk, "/w/a", "a");
    puts(&desk, "/w/n", "one\ntwo\ntwo\n");
    puts(&desk, "/home/ada/.ssh/id_rsa", "key");
    puts(&desk, "/w/keys/x.pem", "k");
    desk.there.0.borrow().files.link("/w/link", "/home/ada/.ssh/id_rsa");
    let before = tree(&desk);
    for (wrong, code) in [
        ("/w/b:x>y", ErrorCode::Stale),
        ("/w/a2:->{a=a} & /w/n~two>2", ErrorCode::Stale),
        ("/w/n~three>3", ErrorCode::Stale),
        ("/w/n~->one", ErrorCode::Stale),
        ("/w/n=>/w/a3 & /w/b:x>-", ErrorCode::Stale),
        ("/w/n/x:->x", ErrorCode::WrongKind),
        ("/home/ada/.ssh/id_rsa:key>x", ErrorCode::CredentialsFile),
        ("/home/ada/.ssh/new:->x", ErrorCode::CredentialsFile),
        ("/home/ada/.ssh/n~->x", ErrorCode::CredentialsFile),
        ("/w/n=>/home/ada/.ssh/n", ErrorCode::CredentialsFile),
        ("/w/link:key>x", ErrorCode::CredentialsFile),
        ("/w/keys:{x.pem=k}>-", ErrorCode::CredentialsFile),
    ] {
        assert_eq!(runs(&mut desk, &mut user, &format!("change /w/a:a>b & {wrong}")), Err(code), "{wrong}");
        assert_eq!((tree(&desk), changes(&desk).len()), (before.clone(), 0), "{wrong}");
        is_at_rest(&desk);
    }
    // The texts that go are on the drive, then the change is, and then the work leaves.
    desk.runs(&mut user, "change /w/a:a>b & /w/n~one>1");
    desk.works("Prepare");
    assert_eq!((tree(&desk), changes(&desk).len(), kept(&desk).len()), (before, 1, 1));
    assert!(desk.is_at_work("Act") && desk.there.0.borrow().store == desk.there.0.borrow().on_drive);
    assert!(desk.there.0.borrow().files.unsynced(format!("{HOME}/{KEEPING}")).is_empty());
    rests(&mut desk);
    assert_eq!((text(&desk, "/w/a"), text(&desk, "/w/n")), ("b".into(), "1\ntwo\ntwo\n".into()));
    assert_eq!(records(&mut desk, &mut user, "/home/ada/.ssh/id_rsa"), Err(ErrorCode::CredentialsFile));
}
/// The first look changes nothing on the disk if one part is wrong. If all is right, what is about to be replaced is on the drive before the
/// work begins.
#[test]
fn before_all_was_looked_at_nothing_is_written() {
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

/// An undo of a line finds it wherever it stands, and leaves what others wrote around it.
#[test]
fn an_undo_of_a_line_leaves_the_rest() {
    let mut desk = Desk::new();
    let mut user = desk.window();
    puts(&desk, "/w/n", "one\ntwo\nthree");
    runs(&mut desk, &mut user, "change /w/n~two>2").unwrap();
    let id = last(&desk);
    puts(&desk, "/w/n", "zero\nthree\n\n2\nfour");
    undoes(&mut desk, &mut user, one(id)).unwrap();
    assert_eq!(text(&desk, "/w/n"), "zero\nthree\n\ntwo\nfour");
}

/// Somebody is there first, in the last moment. Theirs stays, all else goes back, and the change has nothing more to do with that place:
/// it had never touched it.
#[test]
fn what_somebody_else_changed_stays_and_is_named() {
    for (part, at, theirs) in [
        ("/w/b:b>B", "/w/b", "theirs"),
        ("/w/b:b>-", "/w/b", "theirs"),
        ("/w/b:b>-", "/w/b", "-"),
        ("/w/s:{x=x}>-", "/w/s", "theirs"),
        ("/w/s:{x=x}>-", "/w/s/x", "theirs"),
        ("/w/f/new:->N", "/w/f/new", "theirs"),
        ("/w/f/new:->{x=x}", "/w/f/new", "theirs"),
        ("/w/n~one>1", "/w/n", "theirs"),
        ("/w/f/n~->1", "/w/f/n", "1"),
        ("/w/s=>/w/f/s", "/w/f/s", "theirs"),
        ("/w/s=>/w/f/s", "/w/s", "-"),
    ] {
        let mut desk = Desk::new();
        let mut user = desk.window();
        for (path, text) in [("/w/a", "a"), ("/w/b", "b"), ("/w/n", "one\n"), ("/w/s/x", "x")] {
            puts(&desk, path, text);
        }
        desk.runs(&mut user, &format!("change /w/a:a>A & {part}"));
        if part.contains("=>") {
            desk.works("Sees");
        }
        desk.works("Prepare");
        let files = desk.there.0.borrow().files.clone();
        if files.thing(at).is_some() {
            files.delete(at);
        }
        if theirs != "-" {
            files.put(at, theirs);
        }
        let there = tree(&desk);
        rests(&mut desk);
        assert_eq!(answered(&mut desk, &mut user).unwrap().map(drop), Err(ErrorCode::Stale), "{part}, {at}");
        assert_eq!((tree(&desk), changes(&desk).len()), (there, 0), "{part}, {at}");
        is_at_rest(&desk);
        assert!(!is_open(desk.model(), &Place::new(at).unwrap()), "{part}, {at}");
    }
}

/// They write in every moment there is: while a change is made, while it goes back, and while it is undone. What they wrote is there
/// afterwards, in its place or in the Trash, whatever became of the change.
#[test]
fn what_somebody_writes_meanwhile_is_never_lost() {
    assert!(somebody_writes(4) > 800);
}
#[test]
#[ignore = "the same for long: at every call of the disk"]
fn what_somebody_writes_meanwhile_is_never_lost_for_long() {
    assert!(somebody_writes(1) > 3000);
}
/// How often somebody was there. `every`: at every so many calls of the disk, each case beginning at another one.
fn somebody_writes(every: usize) -> usize {
    /// The change, where they write, and what.
    const CHANGES: [(&str, &str, &str); 6] = [
        ("/w/a:a>A", "/w/a", "theirs"),
        ("/w/a:a>-", "/w/a", "theirs"),
        ("/w/s:{x=x,t/y=y}>-", "/w/s/x", "theirs"),
        ("/w/s:{x=x,t/y=y}>-", "/w/s/more", "theirs"),
        ("/w/n~two>2", "/w/n", "one\ntwo\ntheirs\n"),
        ("/w/f/new:->{x=x,t/y=y}", "/w/f/new/x", "theirs"),
    ];
    let ways = [(false, false, false), (true, false, false), (false, true, false), (false, false, true), (true, false, true), (false, true, true)];
    let all: Vec<_> = (0..).zip(CHANGES.iter().flat_map(|it| ways.map(|way| (it, way)))).collect();
    whole::each(&all, |(n, ((change, at, theirs), (breaks, undone, on_another_disk)))| {
        let (breaks, undone, on_another_disk) = (*breaks, *undone, *on_another_disk);
        for (count, call) in (n % every..).step_by(every).enumerate() {
            let mut desk = Desk::new();
            let mut user = desk.window();
            let files = desk.there.0.borrow().files.clone();
            if on_another_disk {
                files.mount("/w");
            }
            for (path, text) in [("/w/a", "a"), ("/w/b", "b"), ("/w/n", "one\ntwo\n"), ("/w/s/x", "x"), ("/w/s/t/y", "y")] {
                puts(&desk, path, text);
            }
            let has_come = Rc::new(Cell::new(false));
            let writes = |after: usize| {
                let has_come = has_come.clone();
                files.at_call(after, move |disk| {
                    has_come.set(true);
                    disk.put(at, *theirs);
                });
            };
            if undone {
                runs(&mut desk, &mut user, &format!("change {change}")).unwrap();
                let what = one(last(&desk));
                desk.asks(&mut user, LedgerUndo { what });
                writes(call);
            } else {
                // (the last part finds something else, so all before it goes back)
                desk.runs(&mut user, &format!("change {change}{}", if breaks { " & /w/b:b>B" } else { "" }));
                desk.works("Prepare");
                writes(call);
                if breaks {
                    puts(&desk, "/w/b", "other");
                }
            }
            rests(&mut desk);
            if !has_come.get() {
                assert!(count > 0, "nobody was there");
                return count;
            }
            let is_theirs = |line: &String| line.contains("theirs");
            let trash = format!("{HOME}/.local/share/Trash");
            let is_there = tree(&desk).iter().any(is_theirs) || files.real(&trash).is_some() && files.tree(&trash).iter().any(is_theirs);
            let rows: Vec<_> = changes(&desk).into_iter().map(|(id, row)| (id, row.stands)).collect();
            assert!(is_there, "{change}, breaks: {breaks}, undone: {undone}, another disk: {on_another_disk}, call {call}: {:?}\n{rows:?}\n{:?}", tree(&desk), files.tree(HOME));
        }
        unreachable!("it ends")
    })
}

/// What was there is in the ledger by now, and before the new one comes somebody puts theirs in that place. Theirs stays, and what was there
/// before stays in the ledger until the user says what is right.
#[test]
fn what_was_moved_away_stays_kept_if_somebody_takes_its_place() {
    let mut taken = 0;
    for call in 0.. {
        let mut desk = Desk::new();
        let mut user = desk.window();
        puts(&desk, "/w/s/x", "x");
        let files = desk.there.0.borrow().files.clone();
        desk.runs(&mut user, "change /w/s:{x=x}>{x=X}");
        desk.works("Prepare");
        let (has_come, was_free) = (Rc::new(Cell::new(false)), Rc::new(Cell::new(false)));
        let (comes, is_free) = (has_come.clone(), was_free.clone());
        files.at_call(call, move |disk| {
            comes.set(true);
            is_free.set(disk.thing("/w/s").is_none());
            if is_free.get() {
                disk.put("/w/s", "theirs");
            }
        });
        rests(&mut desk);
        if !has_come.get() {
            break;
        }
        if was_free.get() {
            taken += 1;
            let (id, row) = changes(&desk).pop().unwrap();
            assert!(matches!(&row.stands, Stands::UnderWay { left, .. } if left.len() == 1 && left[0].theirs), "{call}: {:?}", row.stands);
            assert_eq!(text(&desk, "/w/s"), "theirs", "{call}");
            files.delete("/w/s");
            assert_eq!((undoes(&mut desk, &mut user, one(id)).unwrap().undone, text(&desk, "/w/s/x")), (vec![id], "x".into()), "{call}");
        }
        rests(&mut desk);
        is_at_rest(&desk);
    }
    assert!(taken > 0);
}
/// Somebody moves the folder right after something was moved into it, at any moment until the worker has looked. The row says where that is
/// now, so it comes back from there. If its old place is somebody else's by then, it stays where it is, is named there and is nobody else's to
/// change, also for the next core, until the user undoes it once more.
#[test]
fn what_went_astray_is_put_back_or_named() {
    for is_taken in [false, true] {
        let mut reached = 0;
        for call in 0.. {
            let mut desk = Desk::new();
            let mut user = desk.window();
            let files = desk.there.0.borrow().files.clone();
            files.put("/w/a", "a");
            files.folder("/w/f");
            desk.runs(&mut user, "change /w/a=>/w/f/b");
            desk.works("Sees");
            desk.works("Prepare");
            let has_come = Rc::new(Cell::new(false));
            let comes = has_come.clone();
            files.at_call(call, move |disk| {
                comes.set(true);
                if disk.get("/w/f/b").is_some() {
                    disk.rename("/w/f", "/w/g");
                    if is_taken {
                        disk.put("/w/a", "theirs");
                    }
                }
            });
            desk.works("Act");
            if !has_come.get() {
                break;
            }
            files.is_well();
            let id = last(&desk);
            if files.get("/w/g/b").is_none() || !desk.is_at_work("Back") {
                continue;
            }
            reached += 1;
            rests(&mut desk);
            assert!(answered(&mut desk, &mut user).unwrap().is_err());
            if is_taken {
                desk.restart(Ends::PowerCut);
                rests(&mut desk);
                user = desk.window();
                assert_eq!([text(&desk, "/w/a"), text(&desk, "/w/g/b")], ["theirs", "a"], "{call}");
                assert!(is_open(desk.model(), &Place::new("/w/g/b").unwrap()), "{call}");
                let paths = row(&mut desk, &mut user, id).paths.unwrap();
                assert!(paths.iter().any(|path| path.as_str() == "/w/g/b"), "{call} {paths:?}");
                files.delete("/w/a");
                assert_eq!(undoes(&mut desk, &mut user, one(id)).unwrap().undone, [id], "{call}");
            }
            assert_eq!([text(&desk, "/w/a"), text(&desk, "/w/g/b")], ["a", "-"], "{call}, taken: {is_taken}");
            rests(&mut desk);
            is_at_rest(&desk);
        }
        assert!(reached > 0, "nobody was there in that moment");
    }
}

/// What a change made is in a folder that somebody renamed in that very moment. The same text in a new file there is somebody else's: it stays,
/// and is named.
#[test]
fn an_identical_new_file_in_an_astray_place_is_not_ours() {
    let mut desk = Desk::new();
    let mut user = desk.window();
    let files = desk.there.0.borrow().files.clone();
    files.folder("/w/f");

    desk.runs(&mut user, "change /w/f/a:->mine");
    desk.works("Prepare");
    // (it is made by then, and has no name yet)
    files.meanwhile(1, |disk| disk.rename("/w/f", "/w/g"));
    desk.works("Act(");
    assert!(desk.is_at_work("Back"));
    assert_eq!(text(&desk, "/w/g/a"), "mine");

    files.put_anew("/w/g/a", "mine");
    let theirs = files.thing("/w/g/a").unwrap().id;
    rests(&mut desk);

    assert_eq!(files.thing("/w/g/a").map(|it| it.id), Some(theirs));
    assert_eq!(text(&desk, "/w/g/a"), "mine");
    assert!(is_open(desk.model(), &Place::new("/w/g/a").unwrap()));
}
/// The same with what was there before, on its way back out of the ledger's keeping. The next try takes it from where it is.
#[test]
fn what_was_there_before_goes_back_from_wherever_it_is() {
    let mut desk = Desk::new();
    let mut user = desk.window();
    let files = desk.there.0.borrow().files.clone();
    files.put("/w/f/a", "a");
    files.put("/w/z", "z");

    desk.runs(&mut user, "change /w/f/a:a>- & /w/z:z>Z");
    desk.works("Prepare");
    desk.works("Act(");
    files.put("/w/z", "theirs");
    desk.works("Act(");
    files.meanwhile(0, |disk| disk.rename("/w/f", "/w/g"));
    desk.works("Back");
    assert_eq!([text(&desk, "/w/f/a"), text(&desk, "/w/g/a")], ["-", "a"]);

    desk.later(BACK_AGAIN);
    rests(&mut desk);
    assert_eq!([text(&desk, "/w/f/a"), text(&desk, "/w/g/a"), text(&desk, "/w/z")], ["a", "-", "theirs"]);
    assert!(changes(&desk).is_empty());
    is_at_rest(&desk);
}

// ---- the way back rests on what is known, and on what the drive has

/// Nobody wants it any more once everything was looked at, so nothing begins. The very file that it was to make is somebody else's then.
#[test]
fn an_act_that_never_left_takes_nothing_back() {
    let mut desk = Desk::new();
    let mut user = desk.window();
    let files = desk.there.0.borrow().files.clone();

    let request = desk.runs(&mut user, "change /w/new:->mine");
    assert!(desk.is_at_work("Prepare"));
    desk.asks(&mut user, RequestCancel { request });
    desk.works("Prepare");
    assert!(!desk.is_at_work("Act("));

    files.put("/w/new", "mine");
    let theirs = files.thing("/w/new").unwrap().id;
    rests(&mut desk);

    assert_eq!(files.thing("/w/new").map(|it| it.id), Some(theirs));
    assert_eq!(text(&desk, "/w/new"), "mine");
    assert!(changes(&desk).is_empty());
    is_at_rest(&desk);
}

/// They may not have it any more once the first part is done. The row says by then that the second one begins, and it never does.
#[test]
fn a_later_part_that_never_left_takes_nothing_back() {
    let mut desk = Desk::new();
    let mut agent = desk.agent(1, Level::Free);
    let files = desk.there.0.borrow().files.clone();
    desk.runs(&mut agent, "change /w/one:->1 & /w/two:->mine");
    desk.works("Prepare");
    desk.does(|cx| cx.model[Probe].set("gone", "1"));
    desk.works("Act(");
    assert_eq!(text(&desk, "/w/one"), "1");
    assert!(!desk.is_at_work("Act(") && desk.is_at_work("Back"));

    files.put("/w/two", "mine");
    let theirs = files.thing("/w/two").unwrap().id;
    rests(&mut desk);

    assert_eq!(files.thing("/w/two").map(|it| it.id), Some(theirs));
    assert_eq!([text(&desk, "/w/one"), text(&desk, "/w/two")], ["-", "mine"]);
    assert!(changes(&desk).is_empty());
    is_at_rest(&desk);
}

/// It was cancelled while its worker was at it, and that was faster. What the worker put there is on the drive before anything goes back.
#[test]
fn a_power_cut_does_not_turn_a_completed_cancelled_part_into_begun() {
    let mut desk = Desk::new();
    let mut user = desk.window();
    let files = desk.there.0.borrow().files.clone();

    let request = desk.runs(&mut user, "change /w/new:->mine");
    desk.works("Prepare");
    let act = *desk.there.0.borrow().jobs.keys().next().unwrap();
    desk.asks(&mut user, RequestCancel { request });
    desk.works_in(act, true);
    assert_eq!(text(&desk, "/w/new"), "mine");
    assert!(desk.is_at_work("Back"));

    files.put_anew("/w/new", "mine");
    let theirs = files.thing("/w/new").unwrap().id;
    desk.restart(Ends::PowerCut);
    rests(&mut desk);

    assert_eq!(files.thing("/w/new").map(|it| it.id), Some(theirs));
    assert_eq!(text(&desk, "/w/new"), "mine");
    assert!(is_open(desk.model(), &Place::new("/w/new").unwrap()));
}

/// The folder that something goes back into is renamed in that very moment. Where it is now is on the drive before anything else is done.
#[test]
fn a_place_discovered_on_the_way_back_survives_a_power_cut() {
    let mut desk = Desk::new();
    let mut user = desk.window();
    let files = desk.there.0.borrow().files.clone();
    files.put("/w/f/a", "a");
    files.folder("/w/k");
    files.put("/w/z", "z");

    desk.runs(&mut user, "change /w/f/a=>/w/k/b & /w/z:z>Z");
    desk.works("Sees");
    desk.works("Prepare");
    desk.works("Act(");
    assert_eq!(text(&desk, "/w/k/b"), "a");
    files.put("/w/z", "theirs");
    desk.works("Act(");
    assert!(desk.is_at_work("Back"));

    files.meanwhile(0, |disk| disk.rename("/w/f", "/w/g"));
    desk.works("Back");
    let actual = Place::new("/w/g/a").unwrap();
    assert_eq!(text(&desk, "/w/g/a"), "a");
    assert!(is_open(desk.model(), &actual));

    desk.restart(Ends::PowerCut);
    rests(&mut desk);

    assert!(text(&desk, "/w/f/a") == "a" || is_open(desk.model(), &actual), "the actual location was forgotten");
    assert_eq!(text(&desk, "/w/z"), "theirs");
}

/// Nothing can be stored while the way back is under way, and then the core is killed: the next one goes by the last row that the drive has, and
/// so does this one if it isn't killed. What the worker had done by then is done once more, or is there already.
#[test]
fn a_way_back_that_cant_be_stored_goes_by_what_the_drive_has() {
    for (is_done, is_killed) in [(false, false), (false, true), (true, false), (true, true)] {
        let mut desk = Desk::new();
        let mut user = desk.window();
        puts(&desk, "/w/a", "a");
        let request = desk.runs(&mut user, "change /w/a:a>A & /w/new:->N");
        desk.works("Prepare");
        desk.works("Act(");
        let slot = *desk.there.0.borrow().jobs.keys().next().unwrap();
        desk.asks(&mut user, RequestCancel { request });
        let (files, there) = (desk.there.0.borrow().files.clone(), desk.there.clone());
        // (only the store: the worker has room)
        let is_full = move || there.0.borrow_mut().trouble = Some(Refusal::new(ErrorCode::DiskFull, "The disk is full."));
        if !is_done {
            let is_full = is_full.clone();
            files.at_call(0, move |_| is_full());
        }
        desk.works_in(slot, true);
        desk.there.0.borrow_mut().trouble = None;
        files.at_call(0, move |_| is_full());
        let on_drive = desk.there.0.borrow().on_drive.iter().find(|((table, _), _)| table == "changes").map(|(_, row)| serde_json::from_str::<Row>(row).unwrap()).unwrap();
        assert_eq!(on_drive.came().last().unwrap().1 != &Came::Begun, is_done, "{on_drive:?}");
        assert_eq!(changes(&desk).pop().unwrap().1, on_drive);
        desk.works("Back");
        assert_eq!([text(&desk, "/w/a"), text(&desk, "/w/new")], ["a", "-"]);
        assert_eq!(changes(&desk).pop().unwrap().1, on_drive);

        desk.there.0.borrow_mut().trouble = None;
        if is_killed {
            desk.restart(Ends::PowerCut);
        } else {
            desk.later(BACK_AGAIN);
        }
        rests(&mut desk);
        assert_eq!([text(&desk, "/w/a"), text(&desk, "/w/new")], ["a", "-"]);
        assert!(changes(&desk).is_empty());
        is_at_rest(&desk);
    }
}

// ---- one place, one change

/// A folder counts with all in it, a name in any case where the disk does the same, and a link as what it leads to. Another place is free
/// all the while.
#[test]
fn a_place_is_one_changes_at_a_time() {
    let place = |path: &str| Place::new(path).unwrap();
    let mut desk = Desk::new();
    let mut user = desk.window();
    puts(&desk, "/w/s/a", "a");
    puts(&desk, "/w/b", "b");
    desk.there.0.borrow().files.link("/w/link", "/w/s");
    desk.there.0.borrow().files.ignores_case(true);
    // (until everything was looked at, nobody knows where a link leads: then it is refused before anything is written)
    desk.runs(&mut user, "change /w/link/a:a>2");
    desk.runs(&mut user, "change /w/s/a:a>3");
    desk.works("Prepare(chg_1)");
    assert_eq!(answered(&mut desk, &mut user), Some(Err(ErrorCode::Busy)));
    rests(&mut desk);
    assert!(answered(&mut desk, &mut user).unwrap().is_ok());
    assert_eq!(text(&desk, "/w/s/a"), "3");

    desk.runs(&mut user, "change /w/s/a:3>4");
    for (step, is_left) in [("Prepare", true), ("Act", true), ("", false)] {
        // (whether two names are one only a worker can ask the disk)
        for (path, is) in [("/w/s/a", true), ("/w/s", true), ("/w", true), ("/w/S/A", step == "Act"), ("/w/s/a/b", true), ("/w/s/ab", false), ("/w/b", false)] {
            assert_eq!(is_open(desk.model(), &place(path)), is && is_left, "{step} {path}");
        }
        if is_left {
            for other in ["/w/s/a:3>5", "/w/s:->{a=5}", "/w/S/A:3>5", "/w/s/a~3>5", "/w=>/v"] {
                desk.runs(&mut user, &format!("change {other}"));
                if other.contains("=>") {
                    desk.works("Sees");
                }
                if other.contains("/w/S/A") && step == "Prepare" {
                    let its = desk.model()[Ledger].begun.iter().next_back().map(|(id, _)| *id).unwrap();
                    desk.works(&format!("Prepare({its})"));
                }
                assert_eq!(answered(&mut desk, &mut user), Some(Err(ErrorCode::Busy)), "{step} {other}");
            }
            if step == "Act" {
                let id = changes(&desk).iter().find(|(_, row)| row.is_under_way()).unwrap().0;
                desk.asks(&mut user, LedgerUndo { what: one(id) });
                assert_eq!(answered(&mut desk, &mut user), Some(Err(ErrorCode::Busy)), "nobody takes the end of the change for that of its undo");
            }
            // (somewhere else a worker of its own is at work in the same moment)
            assert_eq!(runs_beside(&mut desk, &mut user, step), Ok(()));
            desk.works(step);
        }
    }
    assert!(answered(&mut desk, &mut user).unwrap().is_ok());
    rests(&mut desk);
    is_at_rest(&desk);
}
/// Another change begins and ends, while that one waits at this step.
fn runs_beside(desk: &mut Desk, user: &mut Someone, step: &str) -> Result<(), ErrorCode> {
    let was = text(desk, "/w/b");
    desk.runs(user, &format!("change /w/b:{was}>{was}b"));
    let id = desk.model()[Ledger].begun.iter().next_back().map(|(id, _)| *id).unwrap();
    desk.works(&format!("Prepare({id})"));
    desk.works(&format!("Act({id},"));
    assert!(desk.is_at_work(step));
    answered(desk, user).unwrap().map(drop)
}

/// Two names of one file, and two ways to write a name that isn't there yet, on a disk that takes them for one. Where only the disk's own
/// tables could tell, one waits for the other: then both come to be, and the undo of one leaves the other alone.
#[test]
fn one_thing_with_two_names_is_one_place() {
    for (first, second, is_both) in [("/w/a:a>-", "/w/b:a>-", false), ("/w/new:->1", "/w/NEW:->2", false), ("/w/\u{e9}:->1", "/w/\u{f6}:->2", true)] {
        let mut desk = Desk::new();
        let (mut user, mut other) = (desk.window(), desk.agent(1, Level::Free));
        let files = desk.there.0.borrow().files.clone();
        files.put("/w/a", "a");
        files.name("/w/a", "/w/b");
        files.ignores_case(true);
        desk.runs(&mut user, &format!("change {first}"));
        desk.works("Prepare");
        assert!(desk.is_at_work("Act"));
        let id = last(&desk);
        desk.runs(&mut other, &format!("change {second}"));
        // (which thing has a second name, only a worker can tell)
        if desk.is_at_work("Prepare") {
            desk.works("Prepare");
        }
        let refused = desk.hears(&mut other).into_iter().find_map(|message| match message {
            CoreMessage::Finished(Finished { answer: Final::Refused(it), .. }) => Some(it.refusal),
            CoreMessage::Result(ResultMessage { result: Said::Final(Finally { answer: Final::Refused(it) }), .. }) => Some(it.refusal),
            _ => None,
        });
        let refused = refused.expect("it is refused, and nothing was written");
        let name = second[3..].split(':').next().unwrap();
        assert!(refused.code() == ErrorCode::Busy && refused.message().contains(name) && refused.message().contains(&id.to_string()), "{refused:?}");
        rests(&mut desk);
        assert!(answered(&mut desk, &mut user).unwrap().is_ok(), "{first}");
        assert!(!is_open(desk.model(), &Place::new(&second[..3 + name.len()]).unwrap()));

        if is_both {
            runs(&mut desk, &mut other, &format!("change {second}")).unwrap();
            assert_eq!(undoes(&mut desk, &mut user, one(id)).unwrap().undone, [id]);
            assert_eq!([first, second].map(|it| text(&desk, it.split(':').next().unwrap())), ["-", "2"]);
        }
        rests(&mut desk);
        is_at_rest(&desk);
    }
}

// ---- what broke off, and somebody else was there in the meantime

/// The core is killed in the middle, and somebody edits a file that it had written. That one stays, and is named. Everything else goes
/// back, and is free. Then only the user can say what is right.
pub(super) fn broken(desk: &mut Desk) -> Someone {
    for (path, text) in [("/w/a", "a"), ("/w/b", "b"), ("/w/m/z", "z")] {
        puts(desk, path, text);
    }
    let mut user = desk.window();
    desk.runs(&mut user, "change /w/a:a>A & /w/b:b>B & /w/m=>/w/k");
    desk.works("Sees");
    desk.works("Prepare");
    desk.there.0.borrow().files.dies(2);
    acts(desk);
    assert_eq!([text(desk, "/w/a"), text(desk, "/w/b"), text(desk, "/w/m/z")], ["A", "B", "z"]);
    puts(desk, "/w/a", "theirs");
    let files = desk.there.0.borrow().files.clone();
    files.is_well();
    // Before anybody reads or changes these places: they are the change's, from the very start of the next core.
    for path in ["/w/a", "/w/b", "/w/m", "/w/k"] {
        assert!(is_open(desk.model(), &Place::new(path).unwrap()), "{path}");
    }
    rests(desk);
    assert_eq!([text(desk, "/w/a"), text(desk, "/w/b"), text(desk, "/w/m/z")], ["theirs", "b", "z"]);
    desk.window()
}
#[test]
fn what_broke_off_and_cant_go_back_says_so_and_waits_for_the_user() {
    let mut desk = Desk::new();
    let mut user = broken(&mut desk);
    let id = last(&desk);
    let listed = row(&mut desk, &mut user, id);
    assert_eq!((listed.state, listed.undoable), (LedgerState::Pending, true));
    let said = listed.summary.unwrap().to_string();
    assert!(said.contains("Somebody has changed a since") && said.contains("record"), "{said}");
    let open = |desk: &Desk, path: &str| is_open(desk.model(), &Place::new(path).unwrap());
    assert_eq!(["/w/a", "/w/b", "/w/m", "/w/k"].map(|path| open(&desk, path)), [true, false, false, false]);
    assert_eq!(runs(&mut desk, &mut user, "change /w/a:theirs>x"), Err(ErrorCode::Busy));
    runs(&mut desk, &mut user, "change /w/b:b>c").unwrap();
    // It isn't tried again and again: nobody but the user can change anything about it.
    desk.later(Duration::from_secs(3600));
    assert!(desk.there.0.borrow().jobs.is_empty());
    // An undo tries, and it is still theirs. What is free since isn't touched any more, and somebody can change it at that very time.
    desk.asks(&mut user, LedgerUndo { what: one(id) });
    desk.later(Duration::ZERO);
    assert_eq!((desk.is_at_work("Back"), open(&desk, "/w/a"), open(&desk, "/w/b")), (true, true, false));
    desk.runs(&mut user, "change /w/b:c>d");
    desk.works("Back");
    assert_eq!(answered(&mut desk, &mut user).unwrap(), Err(ErrorCode::Interrupted));
    rests(&mut desk);
    assert_eq!([text(&desk, "/w/a"), text(&desk, "/w/b")], ["theirs", "d"]);

    // They put back what the change had written: then it can go back.
    puts(&desk, "/w/a", "A");
    assert_eq!(undoes(&mut desk, &mut user, one(id)).unwrap().undone, [id]);
    assert_eq!(([text(&desk, "/w/a"), text(&desk, "/w/b")], open(&desk, "/w/a")), (["a".into(), "d".into()], false));
    rests(&mut desk);
    is_at_rest(&desk);
}
#[test]
fn the_user_says_that_what_is_there_is_right() {
    let mut desk = Desk::new();
    let mut user = broken(&mut desk);
    let id = last(&desk);
    let recorded = records(&mut desk, &mut user, "/w/a").unwrap();
    assert!(recorded > id && changes(&desk).iter().all(|(other, _)| *other != id), "nothing is left of the change");
    let listed = row(&mut desk, &mut user, recorded);
    assert_eq!((listed.state, listed.undoable, text(&desk, "/w/a")), (LedgerState::Active, false, "theirs".into()));
    runs(&mut desk, &mut user, "change /w/a:theirs>x").unwrap();
    rests(&mut desk);
    is_at_rest(&desk);
}
/// The record that would settle it is cancelled, or refused. Then all is as it was before: what broke off is still named, with what it kept.
#[test]
fn a_record_that_isnt_made_settles_nothing() {
    for is_cancelled in [true, false] {
        let mut desk = Desk::new();
        let mut user = broken(&mut desk);
        let (id, before) = (last(&desk), kept(&desk));
        let request = desk.asks(&mut user, LedgerRecord { kind: LedgerKind::Skill, path: FileArg::new("/w/a").unwrap(), summary: None, why: None });
        desk.works("Finds");
        assert!(desk.is_at_work("Prepare"));
        if is_cancelled {
            desk.asks(&mut user, RequestCancel { request });
        } else {
            desk.there.0.borrow().files.mode("/w/a", 0);
        }
        rests(&mut desk);
        assert!(answered(&mut desk, &mut user).unwrap().is_err());
        assert_eq!((row(&mut desk, &mut user, id).state, changes(&desk).len(), kept(&desk)), (LedgerState::Pending, 1, before));
        assert!(is_open(desk.model(), &Place::new("/w/a").unwrap()));
    }
}
/// Somebody changes, past Deckhand, what a change had left. That is a change of its own in each place, by nobody that is known. So it is
/// undone first, by its own number, and no number ever means anything else than before.
#[test]
fn what_others_did_is_undone_first() {
    let mut desk = Desk::new();
    let mut user = desk.window();
    let files = desk.there.0.borrow().files.clone();
    let texts = |desk: &Desk| [text(desk, "/w/a"), text(desk, "/w/b")];
    let theirs = |desk: &Desk| changes(desk).into_iter().filter(|(_, row)| row.is_theirs() && row.stands == Stands::Done).map(|(id, _)| id).collect::<Vec<_>>();
    puts(&desk, "/w/a", "a");
    runs(&mut desk, &mut user, "change /w/a:a>A & /w/b:->B").unwrap();
    let id = last(&desk);
    puts(&desk, "/w/a", "theirs");
    files.delete("/w/b");
    // An undo finds the first of them, and changes nothing. The check finds both.
    let found = undoes(&mut desk, &mut user, one(id)).unwrap();
    assert!(found.undone.is_empty() && found.conflict.unwrap().why.as_str().contains(&theirs(&desk)[0].to_string()));
    let checked = checks(&mut desk, &mut user, None);
    let both = theirs(&desk);
    assert_eq!((both.len(), checked.changed_outside.iter().map(|it| it.change).collect::<BTreeSet<_>>()), (2, both.iter().map(|id| Some(*id)).collect()));
    let listed = [id, both[0], both[1]].map(|id| row(&mut desk, &mut user, id)).map(|it| (it.state, it.undoable, it.by.is_some()));
    assert_eq!(listed, [(LedgerState::Active, false, true), (LedgerState::ChangedOutside, true, false), (LedgerState::ChangedOutside, true, false)]);

    // They change it once more. That is seen first, and nothing is written over it unseen.
    puts(&desk, "/w/a", "theirs2");
    let of_a = checked.changed_outside.iter().find(|it| it.path.as_str() == "/w/a").unwrap().change.unwrap();
    let conflict = undoes(&mut desk, &mut user, one(of_a)).unwrap().conflict.unwrap();
    let hash = |text: &str| Image::of_text(text.as_bytes()).hash();
    assert_eq!((conflict.now, conflict.by_agent, texts(&desk)), (hash("theirs2"), hash("A"), ["theirs2".into(), "-".into()]));
    assert_eq!(undoes(&mut desk, &mut user, one(of_a)).unwrap_err(), ErrorCode::NotFound, "something new took its place");
    let both = theirs(&desk);
    assert_eq!(both.len(), 2);
    for (n, id) in both.iter().enumerate() {
        assert_eq!(undoes(&mut desk, &mut user, one(*id)).unwrap().undone, [*id], "{n}");
    }
    assert_eq!(texts(&desk), ["A", "B"]);
    assert!(checks(&mut desk, &mut user, None).changed_outside.is_empty() && row(&mut desk, &mut user, id).undoable);
    // Theirs isn't lost, and neither is the way back to the first.
    let put_back = last(&desk);
    undoes(&mut desk, &mut user, one(put_back)).unwrap();
    assert_eq!(texts(&desk), ["theirs2", "B"]);
    let undo = last(&desk);
    undoes(&mut desk, &mut user, one(undo)).unwrap();
    assert_eq!((undoes(&mut desk, &mut user, one(id)).unwrap().undone, texts(&desk)), (vec![id], ["a".into(), "-".into()]));
    is_at_rest(&desk);
}
/// Many at once: theirs is one of them, if somebody has seen it before. What nobody has seen yet stays, with all that lies under it.
#[test]
fn what_others_did_goes_with_the_rest_if_it_was_seen() {
    for is_seen in [true, false] {
        let mut desk = Desk::new();
        let mut user = desk.window();
        puts(&desk, "/w/a", "a");
        runs(&mut desk, &mut user, "change /w/a:a>A").unwrap();
        puts(&desk, "/w/a", "theirs");
        if is_seen {
            checks(&mut desk, &mut user, None);
        }
        let done = undoes(&mut desk, &mut user, since(Wall::at(0))).unwrap();
        let expected = if is_seen { (2, 0, "a") } else { (0, 1, "theirs") };
        assert_eq!((done.undone.len(), done.skipped.len(), &*text(&desk, "/w/a")), expected);
        is_at_rest(&desk);
    }
}
/// Each place of a change stands for itself: that a later change lies over one of them says nothing of the others.
#[test]
fn each_place_of_a_change_stands_for_itself() {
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
/// What an undo put back is right, also if an earlier change had left something else there.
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
/// Somebody puts a link in the place of a file, and it leads to the same text. An undo doesn't follow it.
#[test]
fn an_undo_follows_no_link_that_was_put_there() {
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
/// They put it right themselves. Then there is nothing of theirs to undo, and the change can be undone at once, whether anybody has looked
/// since or not.
#[test]
fn what_they_put_right_themselves_is_no_change_of_theirs() {
    for looks in ["", "check", "undo theirs", "all"] {
        let mut desk = Desk::new();
        let mut user = desk.window();
        puts(&desk, "/w/a", "a");
        runs(&mut desk, &mut user, "change /w/a:a>A & /w/b:->B").unwrap();
        let id = last(&desk);
        for path in ["/w/a", "/w/b"] {
            puts(&desk, path, "theirs");
        }
        checks(&mut desk, &mut user, None);
        let theirs = last(&desk);
        puts(&desk, "/w/a", "A");
        puts(&desk, "/w/b", "B");
        match looks {
            "check" => {
                assert!(checks(&mut desk, &mut user, None).changed_outside.is_empty());
                assert_eq!(undoes(&mut desk, &mut user, one(theirs)).unwrap_err(), ErrorCode::NotFound, "its number undoes nothing any more");
            }
            "undo theirs" => assert_eq!(undoes(&mut desk, &mut user, one(theirs)).unwrap_err(), ErrorCode::AlreadyDone),
            _ => {}
        }
        let what = if looks == "all" { since(Wall::at(0)) } else { one(id) };
        let done = undoes(&mut desk, &mut user, what).unwrap();
        assert_eq!((done.undone, done.skipped.len(), text(&desk, "/w/a"), text(&desk, "/w/b")), (vec![id], 0, "a".into(), "-".into()), "{looks}");
        assert!(changes(&desk).iter().all(|(_, row)| !row.is_theirs()), "{looks}");
        is_at_rest(&desk);
    }
}
/// Each text that the user has recorded is kept, and an undo goes from one to the one before. A record never writes the file, whenever it
/// is broken off.
#[test]
fn what_is_recorded_can_be_had_again() {
    let mut desk = Desk::new();
    let mut user = desk.window();
    puts(&desk, "/w/a", "1");
    let first = records(&mut desk, &mut user, "/w/a").unwrap();
    assert!(!row(&mut desk, &mut user, first).undoable, "nobody knows what was there before");
    assert_eq!(undoes(&mut desk, &mut user, one(first)).unwrap_err(), ErrorCode::Gone);
    puts(&desk, "/w/a", "2");
    let second = records(&mut desk, &mut user, "/w/a").unwrap();
    assert!(row(&mut desk, &mut user, second).undoable);
    assert_eq!((undoes(&mut desk, &mut user, one(second)).unwrap().undone, text(&desk, "/w/a")), (vec![second], "1".into()));
    // Whatever broke it off, the text stays as the user wrote it.
    puts(&desk, "/w/a", "3");
    for after in 0.. {
        desk.there.0.borrow_mut().lives = Some(after);
        desk.asks(&mut user, LedgerRecord { kind: LedgerKind::Skill, path: FileArg::new("/w/a").unwrap(), why: None, summary: None });
        rests(&mut desk);
        let is_dead = desk.there.0.borrow().is_dead;
        if is_dead {
            desk.restart(Ends::PowerCut);
            user = desk.window();
            rests(&mut desk);
        }
        assert!(text(&desk, "/w/a") == "3" && !changes(&desk).iter().any(|(_, row)| row.is_under_way()));
        is_at_rest(&desk);
        if !is_dead {
            assert!(after > 5, "{after}");
            break;
        }
    }
}
pub(super) fn records(desk: &mut Desk, who: &mut Someone, path: &str) -> Result<ChangeId, ErrorCode> {
    desk.asks(who, LedgerRecord { kind: LedgerKind::Skill, path: FileArg::new(path).unwrap(), why: None, summary: None });
    rests(desk);
    answered(desk, who).unwrap().map(|answer| answer.read::<LedgerRecord>().unwrap().change.unwrap())
}

/// A folder isn't there yet, and two changes each want to make a file in it, by names that this disk takes for one. One of them has the place:
/// the first, if a worker has looked for it by then.
#[test]
fn what_isnt_there_yet_has_names_as_the_disk_compares_them() {
    for has_looked in [true, false] {
        let mut desk = Desk::new();
        let (mut user, mut other) = (desk.window(), desk.agent(1, Level::Free));
        desk.there.0.borrow().files.ignores_case(true);
        desk.runs(&mut user, "change /w/new/er/a:->one");
        if has_looked {
            desk.works("Prepare");
        }
        desk.runs(&mut other, "change /w/new/ER/A:->two");
        rests(&mut desk);
        let told = [answered(&mut desk, &mut user), answered(&mut desk, &mut other)].map(|told| told.unwrap().err());
        let text = text(&desk, "/w/new/er/a");
        assert!(told == [None, Some(ErrorCode::Busy)] && text == "one" || !has_looked && told == [Some(ErrorCode::Busy), None] && text == "two", "{has_looked}: {told:?} {text}");
        is_at_rest(&desk);
    }
}
/// The user says of a place that what is there is right, and just then the change that broke off there is to be tried again: because
/// somebody asks for it, or by itself. Only one of the two is at it at a time.
#[test]
fn a_record_and_another_try_dont_meet() {
    for by_itself in [false, true] {
        let mut desk = Desk::new();
        let files = desk.there.0.borrow().files.clone();
        let mut user = if by_itself {
            // (it is taken away, and can't come back for a while)
            puts(&desk, "/w/a", "a");
            puts(&desk, "/w/z", "z");
            let mut user = desk.window();
            desk.runs(&mut user, "change /w/a:a>- & /w/z:z>Z");
            desk.works("Prepare");
            files.dies(1);
            acts(&mut desk);
            files.is_well();
            files.mode("/w", 0o500);
            rests(&mut desk);
            files.mode("/w", 0o755);
            puts(&desk, "/w/a", "theirs");
            desk.later(BACK_AGAIN - Duration::from_secs(1));
            desk.window()
        } else {
            broken(&mut desk)
        };
        let id = last(&desk);
        desk.asks(&mut user, LedgerRecord { kind: LedgerKind::Skill, path: FileArg::new("/w/a").unwrap(), summary: None, why: None });
        desk.works("Finds");
        assert!(desk.is_at_work("Prepare"));
        if by_itself {
            desk.later(Duration::from_secs(1));
        } else {
            desk.asks(&mut user, LedgerUndo { what: one(id) });
            desk.later(Duration::ZERO);
        }
        assert!(desk.is_at_work("Prepare") && !desk.is_at_work("Back"), "by itself: {by_itself}");
        // (whichever ends first)
        rests(&mut desk);
        desk.later(BACK_AGAIN);
        rests(&mut desk);
        assert_eq!(text(&desk, "/w/a"), "theirs");
        let rows = changes(&desk);
        assert!(rows.len() == 1 && rows[0].0 > id && rows[0].1.stands == Stands::Done, "{rows:?}");
        is_at_rest(&desk);
    }
}
/// A folder that nobody can write to for a while: it is tried again by itself, not all the time, and then it goes back.
#[test]
pub fn what_cant_go_back_is_tried_again() {
    let mut desk = Desk::new();
    let mut user = desk.window();
    puts(&desk, "/w/a", "a");
    puts(&desk, "/w/s/b", "b");
    desk.runs(&mut user, "change /w/s/b:b>- & /w/a:a>A");
    desk.works("Prepare");
    let files = desk.there.0.borrow().files.clone();
    files.dies(1);
    acts(&mut desk);
    files.is_well();
    files.mode("/w/s", 0o500);
    rests(&mut desk);
    let mut user = desk.window();
    assert_eq!((text(&desk, "/w/s/b"), text(&desk, "/w/a")), ("-".into(), "a".into()));
    let id = last(&desk);
    assert_eq!(row(&mut desk, &mut user, id).state, LedgerState::Pending);
    let tries = |desk: &mut Desk, seconds: u64| {
        let mut tries = 0;
        for _ in 0..seconds {
            desk.later(Duration::from_secs(1));
            tries += u32::from(desk.is_at_work("Back"));
            rests(desk);
        }
        tries
    };
    assert_eq!(tries(&mut desk, 59), 0);
    assert_eq!(tries(&mut desk, 121), 3);
    files.mode("/w/s", 0o755);
    assert_eq!(tries(&mut desk, 121), 1);
    assert_eq!((text(&desk, "/w/s/b"), changes(&desk).len()), ("b".into(), 0));
    rests(&mut desk);
    is_at_rest(&desk);
}

/// A disk that hangs. Whoever waits hears in the end that nobody can tell, and doesn't have it: once the worker is through, all goes back.
#[test]
pub fn whoever_waits_too_long_doesnt_have_it() {
    let mut desk = Desk::new();
    let mut user = desk.window();
    puts(&desk, "/w/a", "a");
    desk.runs(&mut user, "change /w/a:a>A");
    desk.works("Prepare");
    let slot = *desk.there.0.borrow().jobs.keys().next().unwrap();
    desk.later(crate::limits::CHANGE_WAIT - Duration::from_secs(1));
    assert_eq!(answered(&mut desk, &mut user), None);
    desk.later(Duration::from_secs(1));
    assert_eq!(answered(&mut desk, &mut user), Some(Err(ErrorCode::Interrupted)));
    assert!(!desk.is_at_work("Back"), "nobody else is at these places while that worker is");
    // (it had done all of it before it heard that it should end)
    desk.works_in(slot, true);
    assert_eq!(text(&desk, "/w/a"), "A");
    desk.later(crate::limits::BACK_AGAIN);
    rests(&mut desk);
    assert_eq!((text(&desk, "/w/a"), changes(&desk).len()), ("a".into(), 0));
    is_at_rest(&desk);
}

/// Their rights end while everything is looked at. Then nothing is written: neither for them nor for anybody.
#[test]
fn whoever_may_not_have_it_any_more_gets_nothing() {
    let mut desk = Desk::new();
    let mut agent = desk.agent(1, Level::Free);
    puts(&desk, "/w/a", "a");
    desk.runs(&mut agent, "change /w/a:a>A");
    desk.does(|cx| cx.model[Probe].set("gone", "1"));
    desk.works("Prepare");
    assert!(!desk.is_at_work("Act"));
    rests(&mut desk);
    assert_eq!((answered(&mut desk, &mut agent), text(&desk, "/w/a"), changes(&desk).len()), (Some(Err(ErrorCode::NotFound)), "a".into(), 0));
    is_at_rest(&desk);
}

/// Another domain can call something of its own by the same words. The end of that isn't the end of a change.
#[test]
fn the_end_of_something_else_with_the_same_name_ends_no_change() {
    let mut desk = Desk::new();
    let mut user = desk.window();
    puts(&desk, "/w/a", "a");
    desk.runs(&mut user, "change /w/a:a>A");
    desk.works("Prepare");
    let id = last(&desk);

    desk.runs(&mut user, &format!("part {id}"));
    desk.works("Acts(");
    rests(&mut desk);

    assert_eq!(text(&desk, "/w/a"), "A");
    assert_eq!(row(&mut desk, &mut user, id).state, LedgerState::Active);
}

// ---- undo

pub(super) fn now(desk: &Desk) -> Wall {
    use crate::engine::io::Clock;
    desk.there.now().wall
}
/// Newest first, back to how it was then: each change that is in effect once, and what was undone since then stays undone.
#[test]
fn all_since_a_moment_is_undone() {
    let mut desk = Desk::new();
    let mut user = desk.window();
    puts(&desk, "/w/a", "0");
    puts(&desk, "/w/c", "c");
    let mut at = vec![];
    for script in ["change /w/a:0>1", "change /w/a:1>2 & /w/b:->b", "change /w/a:2>3", "undo", "change /w/a:2>4", "set kind settings; change /w/c:c>d", "unset kind; change /w/a:4>5"] {
        desk.later(Duration::from_secs(1));
        at.push(now(&desk));
        if script == "undo" {
            let id = last(&desk);
            undoes(&mut desk, &mut user, one(id)).unwrap();
        } else {
            runs(&mut desk, &mut user, script).unwrap();
        }
    }
    desk.later(Duration::from_secs(1));
    // The moment itself counts, too.
    let done = undoes(&mut desk, &mut user, since(at[4])).unwrap();
    assert_eq!((done.undone.len(), done.skipped.len(), text(&desk, "/w/a"), text(&desk, "/w/c")), (2, 1, "2".into(), "d".into()));
    // (this one goes over a change, its undo and what was undone just now)
    let done = undoes(&mut desk, &mut user, since(at[1])).unwrap();
    assert_eq!((done.undone.len(), text(&desk, "/w/a"), text(&desk, "/w/b")), (1, "1".into(), "-".into()), "{done:?}");
    desk.later(Duration::from_secs(1));
    let at = now(&desk);
    assert!(undoes(&mut desk, &mut user, since(at)).unwrap().undone.is_empty());
    rests(&mut desk);
    is_at_rest(&desk);
}

/// What somebody else has changed is passed over, with what lies under it. Another failure ends it, for nobody knows what else would
/// fail. What was undone by then stays so, and is said.
#[test]
fn many_undos_say_what_came_of_each() {
    let begun = || {
        let mut desk = Desk::new();
        let mut user = desk.window();
        for name in ["a", "b", "c"] {
            puts(&desk, &format!("/w/{name}/x"), "0");
            runs(&mut desk, &mut user, &format!("change /w/{name}/x:0>1")).unwrap();
            runs(&mut desk, &mut user, &format!("change /w/{name}/x:1>2")).unwrap();
        }
        puts(&desk, "/w/b/x", "theirs");
        let ids: Vec<_> = changes(&desk).into_iter().map(|(id, _)| id).collect();
        (desk, user, ids)
    };
    let texts = |desk: &Desk| ["/w/a/x", "/w/b/x", "/w/c/x"].map(|path| text(desk, path));
    let all = || since(Wall::at(0));

    let (mut desk, mut user, ids) = begun();
    let done = undoes(&mut desk, &mut user, all()).unwrap();
    assert_eq!((done.undone, done.skipped.len(), texts(&desk)), (vec![ids[5], ids[4], ids[1], ids[0]], 2, ["0".into(), "theirs".into(), "0".into()]));

    let (mut desk, mut user, ids) = begun();
    desk.asks(&mut user, LedgerUndo { what: all() });
    desk.works("Prepare");
    desk.works("Act");
    let files = desk.there.0.borrow().files.clone();
    files.mode("/w/c", 0o500);
    rests(&mut desk);
    let done = answered(&mut desk, &mut user).unwrap().unwrap().read::<LedgerUndo>().unwrap();
    assert_eq!((done.undone, done.skipped.len(), texts(&desk)), (vec![ids[5]], 5, ["2".into(), "theirs".into(), "1".into()]));
    assert!(done.skipped[0].as_str().contains("x can't be written") && done.skipped[1].as_str().contains("wasn't tried"), "{:?}", done.skipped);

    // With a full disk not even the answer can be stored: then it is only said that a part of it was done.
    let (mut desk, mut user, _) = begun();
    desk.asks(&mut user, LedgerUndo { what: all() });
    desk.works("Prepare");
    desk.works("Act");
    desk.there.0.borrow_mut().trouble = Some(Refusal::new(ErrorCode::DiskFull, "The disk is full."));
    rests(&mut desk);
    desk.there.0.borrow_mut().trouble = None;
    desk.later(crate::limits::BACK_AGAIN);
    rests(&mut desk);
    assert_eq!((answered(&mut desk, &mut user), texts(&desk)), (Some(Err(ErrorCode::Interrupted)), ["2".into(), "theirs".into(), "1".into()]));
    is_at_rest(&desk);
}
/// Somebody is faster than an undo that has begun already. That ends it, and what it was to undo after that is named.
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

/// One undo that finds somebody else's text says what is there, and changes nothing.
#[test]
fn an_undo_over_somebody_elses_text_says_so() {
    let mut desk = Desk::new();
    let mut user = desk.window();
    puts(&desk, "/w/a", "a");
    puts(&desk, "/w/b", "b");
    runs(&mut desk, &mut user, "change /w/a:a>A & /w/b:b>-").unwrap();
    let id = last(&desk);
    // (something is where it was taken away on purpose)
    puts(&desk, "/w/b", "new");
    let conflict = undoes(&mut desk, &mut user, one(id)).unwrap().conflict.unwrap();
    let hash = |text: &str| Image::of_text(text.as_bytes()).hash();
    assert_eq!((conflict.target.as_str(), conflict.before, conflict.by_agent, conflict.now), ("/w/b", hash("b"), Image::Nothing.hash(), hash("new")));
    assert_eq!([text(&desk, "/w/a"), text(&desk, "/w/b")], ["A", "new"]);
    let theirs = last(&desk);
    let listed = [id, theirs].map(|id| row(&mut desk, &mut user, id)).map(|it| (it.state, it.undoable));
    assert_eq!(listed, [(LedgerState::Active, false), (LedgerState::ChangedOutside, true)]);
    // Once that is gone, the whole change goes back, with the very text that was there.
    desk.there.0.borrow().files.delete("/w/b");
    assert_eq!(undoes(&mut desk, &mut user, one(id)).unwrap().undone, [id]);
    assert_eq!([text(&desk, "/w/a"), text(&desk, "/w/b")], ["a", "b"]);
}

/// With the user's yes to each.
pub(super) fn lets_agents_undo(desk: &mut Desk) {
    let role = AgentRole::TabAgent;
    let all = [PolicyChange::Control(PolicyControl { role, control: Control::Deckhand }), PolicyChange::Reach(PolicyReach { role, reach: Reach::AllLocal })];
    desk.does(|cx| is_on(cx, AgentId::here(1), ProjectId::here(1), Level::Free, all));
}
/// One change the user undoes from anywhere. Many at once, and what a harness asks its user, only at this machine. An agent asks, and
/// the user reads what it is about.
#[test]
fn who_may_undo_what() {
    let mut desk = Desk::new();
    let (mut user, mut browser, mut agent) = (desk.window(), desk.browser(), desk.agent(1, Level::Free));
    desk.watch(&mut browser, &[ViewName::Confirmations]);
    lets_agents_undo(&mut desk);
    let asks = |desk: &mut Desk, who: &mut Someone, what: UndoWhat| {
        desk.asks(who, LedgerUndo { what });
        rests(desk);
        let said = desk.heard(who);
        match said.last().unwrap() {
            Heard::Done => "done".into(),
            Heard::Finished(how) if **how == Heard::Done => "done".into(),
            Heard::Asks(_, words, _) => format!("asks: {words}"),
            Heard::Refused(why) => format!("no: {}", why.as_str()),
            other => panic!("{other:?}"),
        }
    };
    for (kind, said) in [("skill", ["done", "done", "asks"]), ("settings", ["done", "no: user_only", "no: user_only"])] {
        for (n, said) in said.into_iter().enumerate() {
            puts(&desk, "/w/a", "a");
            puts(&desk, "/w/b", "b");
            runs(&mut desk, &mut user, &format!("set kind {kind}; change /w/a:a>1 & /w/b:b>2")).unwrap();
            let (id, what) = (last(&desk), one(last(&desk)));
            let said = if said == "asks" { format!("asks: Undo change {id}.") } else { said.into() };
            let who = [&mut user, &mut browser, &mut agent].into_iter().nth(n).unwrap();
            assert_eq!((asks(&mut desk, who, what), text(&desk, "/w/a")), (said.clone(), if said == "done" { "a".into() } else { "1".into() }), "{kind} {n}");
        }
        // (what only the user may undo, nobody else even asks about)
        desk.hears(&mut browser);
        assert_eq!(browser.views.views().confirmations.as_ref().unwrap().0.len(), 1, "{kind}");
    }
    let count = changes(&desk).len();
    assert_eq!(asks(&mut desk, &mut browser, since(Wall::at(0))), "no: user_only");
    assert_eq!(asks(&mut desk, &mut agent, since(Wall::at(1_766_680_807_999))), "asks: Undo every change since 2025-12-25 16:40:07 UTC, so that everything is as it was then.");
    assert_eq!(changes(&desk).len(), count);

    // What the agent wants is done once the user says yes, and they said it at this machine.
    puts(&desk, "/w/a", "a");
    runs(&mut desk, &mut user, "unset kind; change /w/a:a>1").unwrap();
    let id = last(&desk);
    desk.asks(&mut agent, LedgerUndo { what: one(id) });
    let Some(Heard::Asks(ask, ..)) = desk.heard(&mut agent).pop() else { panic!("the user is asked") };
    desk.hears(&mut user);
    let Asked::Confirm(it) = &user.views.views().confirmations.as_ref().unwrap().0[&ask].asked else { panic!("a question of the engine's") };
    let accept = ConfirmAccept { ask, token: it.token.clone().unwrap() };
    desk.asks(&mut user, accept);
    rests(&mut desk);
    let (_, row) = changes(&desk).pop().unwrap();
    assert_eq!((text(&desk, "/w/a"), row.undoes, row.by == Some(desk.caller(&agent).unwrap())), ("a".into(), Some(id), true));
}
/// The user's yes is to the words that they read, and each step of the command looks whether they are still the same. So nothing that the
/// undo itself does changes them, and it goes through to its end: also where the change is gone by then.
#[test]
fn the_question_of_an_undo_is_the_same_until_its_end() {
    use crate::engine::Handle;
    let several = |desk: &mut Desk, user: &mut Someone| {
        for script in ["change /w/a:a>1", "change /w/a:1>2 & /w/b:->b", "change /w/c:->c", "choose x 1", "set kind settings; change /w/s:->s", "unset kind; change /w/a:2>3"] {
            runs(desk, user, script).unwrap();
        }
    };
    type Begins<'a> = &'a dyn Fn(&mut Desk) -> (UndoWhat, usize);
    let cases: [(&str, Begins<'_>); 5] = [
        ("one", &|desk| {
            let mut user = desk.window();
            several(desk, &mut user);
            (one(last(desk)), 1)
        }),
        ("one that somebody else has changed since", &|desk| {
            let mut user = desk.window();
            several(desk, &mut user);
            puts(desk, "/w/a", "theirs");
            checks(desk, &mut user, None);
            (one(last(desk)), 1)
        }),
        // Its row goes with it.
        ("one that broke off", &|desk| {
            broken(desk);
            puts(desk, "/w/a", "A");
            (one(last(desk)), 1)
        }),
        // There is no more room for it, and it stays until the undo is over.
        ("the oldest that is remembered", &|desk| {
            let mut user = desk.window();
            runs(desk, &mut user, "change /w/a:a>1").unwrap();
            desk.does(|cx| (0..=crate::limits::CHANGES_KEPT_MAX).for_each(|n| probe::does(cx, &format!("choose x {n}"))));
            (one(changes(desk)[0].0), 1)
        }),
        ("several", &|desk| {
            let mut user = desk.window();
            several(desk, &mut user);
            puts(desk, "/w/c", "theirs");
            (since(Wall::at(0)), 4)
        }),
    ];
    for (case, begins) in cases {
        let mut desk = Desk::new();
        puts(&desk, "/w/a", "a");
        let (what, count) = begins(&mut desk);
        let (mut user, mut agent) = (desk.window(), desk.agent(1, Level::Free));
        lets_agents_undo(&mut desk);
        let command = LedgerUndo { what };
        desk.asks(&mut agent, command.clone());
        let Some(Heard::Asks(ask, asked, _)) = desk.heard(&mut agent).pop() else { panic!("{case}: the user is asked") };
        desk.hears(&mut user);
        let Asked::Confirm(it) = &user.views.views().confirmations.as_ref().unwrap().0[&ask].asked else { panic!("a question of the engine's") };
        let accept = ConfirmAccept { ask, token: it.token.clone().unwrap() };
        desk.asks(&mut user, accept);
        let mut steps = 0;
        loop {
            let mut words = String::new();
            desk.does(|cx| words = command.asks(cx));
            assert_eq!(words, asked, "{case}, after {steps} steps");
            desk.later(Duration::ZERO);
            let Some(slot) = desk.there.0.borrow().jobs.keys().next().copied() else { break };
            desk.works_in(slot, false);
            steps += 1;
        }
        let done = answered(&mut desk, &mut agent).unwrap_or_else(|| panic!("{case}: it is over")).unwrap().read::<LedgerUndo>().unwrap();
        assert!(done.undone.len() == count && steps > 0, "{case}: {done:?}");
    }
}

/// Something in the store goes back by the command that sets it, and that writes a change of its own.
#[test]
fn a_choice_is_undone_by_its_command() {
    let mut desk = Desk::new();
    let mut user = desk.window();
    runs(&mut desk, &mut user, "choose x 1").unwrap();
    runs(&mut desk, &mut user, "choose y 9; choose x 2").unwrap();
    let value = |desk: &Desk| desk.model()[Probe].row("x").map(String::from);
    let ids: Vec<_> = changes(&desk).into_iter().map(|(id, _)| id).collect();
    assert_eq!(undoes(&mut desk, &mut user, one(ids[0])).unwrap_err(), ErrorCode::Stale, "the same was chosen again since");
    assert_eq!(undoes(&mut desk, &mut user, one(ids[2])).unwrap().undone, [ids[2]]);
    assert_eq!(value(&desk).as_deref(), Some("1"));
    // (now the first one is in effect again)
    assert_eq!(undoes(&mut desk, &mut user, one(ids[0])).unwrap().undone, [ids[0]]);
    assert_eq!(value(&desk).as_deref(), Some("-"));
    let by = last(&desk);
    assert_eq!(undoes(&mut desk, &mut user, one(by)).unwrap().undone, [by]);
    assert_eq!(value(&desk).as_deref(), Some("1"));
}
/// An undo of an undo of an undo leaves what was there before the first of them, however long the chain is: so what is older than that isn't
/// covered by it, and what is newer is.
#[test]
fn a_chain_of_undos_lies_over_what_its_first_one_does() {
    let mut desk = Desk::new();
    let mut user = desk.window();
    let value = |desk: &Desk| desk.model()[Probe].row("x").map(String::from);
    let [first, second] = ["choose x 1", "choose x 2"].map(|script| {
        runs(&mut desk, &mut user, script).unwrap();
        last(&desk)
    });
    undoes(&mut desk, &mut user, one(second)).unwrap();
    let (undo, mut chain) = (last(&desk), first);
    for n in 0..6 {
        assert_eq!(undoes(&mut desk, &mut user, one(chain)).unwrap().undone, [chain]);
        chain = last(&desk);
        assert_eq!(value(&desk).as_deref(), Some(if n % 2 == 0 { "-" } else { "1" }), "{n}");
        assert_eq!(undoes(&mut desk, &mut user, one(undo)).unwrap_err(), ErrorCode::Stale, "{n}");
    }
}
/// Whatever ends the core, a choice that was undone is told as undone.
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

    assert_eq!(desk.model()[Probe].row("x"), Some("-"));
    assert_eq!(row(&mut desk, &mut user, id).state, LedgerState::Reverted);
    assert_eq!(changes(&desk).last().unwrap().1.undoes, Some(id));
}
/// Whoever names the change that a choice sets back has asked before whether that can go back: one that lies under another, is undone or isn't
/// there is a mistake of the program, and nothing is written. One of another kind isn't undone by it.
#[test]
fn a_choice_sets_back_only_what_can_go_back_and_is_of_its_kind() {
    let mut desk = Desk::new();
    let choose = |cx: &mut Cx<'_>, kind, undoes| chosen(cx, kind, Line::new("chosen").unwrap(), Line::new("x").unwrap(), undoes, |_| probe::a_script("choose x -"));
    desk.does(|cx| {
        let [first, second, third] = [(); 3].map(|()| choose(cx, LedgerKind::Prompt, None));
        let undo = choose(cx, LedgerKind::Prompt, Some(third));
        assert_eq!(cx.model[Ledger].changes.get(&third).unwrap().stands, Stands::Undone { by: Some(undo) });
        for (id, what) in [(first, "covered"), (third, "undone"), ("chg_99999".parse().unwrap(), "not there")] {
            let is_refused = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| choose(cx, LedgerKind::Prompt, Some(id)))).is_err();
            assert!(is_refused, "{what}");
        }
        assert_eq!(cx.model[Ledger].changes.len(), 4);
        let other = choose(cx, LedgerKind::Memory, Some(second));
        let changes = &cx.model[Ledger].changes;
        assert_eq!((changes.get(&other).unwrap().undoes, &changes.get(&second).unwrap().stands), (None, &Stands::Done));
    });
}

/// Of a folder everything goes with it that was ever moved into it, from wherever that was. What was only beside it stays.
#[test]
fn a_purge_of_a_folder_follows_what_was_moved_into_it() {
    let mut desk = Desk::new();
    let mut user = desk.window();
    for (path, text) in [("/w/a", "hidden"), ("/w/s/b", "hidden2"), ("/w/other", "o")] {
        puts(&desk, path, text);
    }
    runs(&mut desk, &mut user, "change /w/other:o>O").unwrap();
    let other = last(&desk);
    for script in ["change /w/a:hidden>hidden3", "change /w/s/b:hidden2>hidden4", "change /w/a=>/w/t/a", "change /w/t=>/w/f/t", "change /w/s=>/w/f/s", "purge /w/f:{s/b=hidden4,t/a=hidden3}>-"] {
        runs(&mut desk, &mut user, script).unwrap();
    }
    rests(&mut desk);
    let all = desk.there.0.borrow().files.all();
    assert!(!all.iter().any(|(_, _, text)| String::from_utf8_lossy(text).contains("hidden")), "{all:?}");
    assert_eq!(undoes(&mut desk, &mut user, one(other)).unwrap().undone, [other]);
    is_at_rest(&desk);
}
/// The command that undoes a choice waits, and somebody chooses anew meanwhile. That one stays, and whoever undoes hears which it is: also if
/// it was one of many.
#[test]
fn an_undo_that_waits_writes_over_no_newer_choice() {
    for is_one in [true, false] {
        let mut desk = Desk::new();
        let mut user = desk.window();
        let choose = |cx: &mut Cx<'_>, value: &str, back: &str| {
            cx.model[Probe].set("x", value);
            chosen(cx, LedgerKind::Prompt, Line::new("chosen").unwrap(), Line::new("x").unwrap(), None, |_| probe::a_script(back))
        };
        desk.does(|cx| _ = choose(cx, "1", "wait; choose x -"));
        let first = last(&desk);
        desk.asks(&mut user, LedgerUndo { what: if is_one { one(first) } else { since(Wall::at(0)) } });
        assert_eq!(desk.model()[Probe].row("x"), Some("1"));
        desk.does(|cx| _ = choose(cx, "2", "choose x 1"));
        let newer = last(&desk);
        desk.runs(&mut user, "end choose");
        rests(&mut desk);
        assert_eq!(desk.model()[Probe].row("x"), Some("2"));
        assert_eq!(changes(&desk).into_iter().map(|(id, row)| (id, row.stands)).collect::<Vec<_>>(), [(first, Stands::Done), (newer, Stands::Done)]);
        let told = desk.hears(&mut user).into_iter().find_map(|message| Some(format!("{message:?}")).filter(|it| it.contains(&format!("Undo {newer} first"))));
        assert!(told.is_some(), "one: {is_one}");
    }
}
/// A folder was made, and two things in it were changed. If the first of these is undone, the second still lies over the folder: nobody else
/// did that, and the folder doesn't go before it.
#[test]
fn an_undo_shows_only_what_nothing_else_lies_over() {
    let mut desk = Desk::new();
    let mut user = desk.window();
    let mut made = |desk: &mut Desk, script: &str| {
        runs(desk, &mut user, script).unwrap();
        last(desk)
    };
    let folder = made(&mut desk, "change /w/f:->{a=1,b=2}");
    let (first, second) = (made(&mut desk, "change /w/f/a:1>x"), made(&mut desk, "change /w/f/b:2>y"));
    assert_eq!(undoes(&mut desk, &mut user, one(first)).unwrap().undone, [first]);
    let checked = checks(&mut desk, &mut user, None);
    assert!(checked.changed_outside.is_empty(), "{checked:?}");
    assert_eq!(undoes(&mut desk, &mut user, one(folder)).unwrap_err(), ErrorCode::Stale);
    for id in [second, folder] {
        assert_eq!(undoes(&mut desk, &mut user, one(id)).unwrap().undone, [id]);
    }
    assert_eq!(tree(&desk), Vec::<String>::new());
}
/// An older core can't read a change of a newer one, and somebody chooses anew there. The one that can be read again lies under that.
#[test]
fn an_unreadable_predecessor_cannot_return_above_a_newer_choice() {
    let mut desk = Desk::new();
    let mut user = desk.window();
    runs(&mut desk, &mut user, "choose x 1").unwrap();
    let first = last(&desk);
    let key = ("changes".to_string(), format!("\"{first}\""));
    let original = desk.there.0.borrow_mut().store.insert(key.clone(), "{\"kind\":\"of_later\"}".into()).unwrap();

    desk.restart(Ends::Killed);
    let mut user = desk.window();
    assert!(list(&mut desk, &mut user).unreadable.is_some());
    runs(&mut desk, &mut user, "choose x 2").unwrap();
    // (so many that `effect` isn't asked)
    desk.does(|cx| {
        for n in 0..100 {
            probe::does(cx, &format!("choose other{n} 1"));
        }
    });

    // The next core understands the predecessor again.
    desk.there.0.borrow_mut().store.insert(key, original);
    desk.restart(Ends::Killed);
    let mut user = desk.window();
    assert_eq!(desk.model()[Probe].row("x"), Some("2"));
    assert_eq!(undoes(&mut desk, &mut user, one(first)).unwrap_err(), ErrorCode::Stale);
    assert_eq!(desk.model()[Probe].row("x"), Some("2"));
}
/// The same the other way round: it undoes what lay over the one that it can't read. Then that one is in effect again, and can be undone.
#[test]
fn what_an_older_core_undid_lies_over_nothing_any_more() {
    let mut desk = Desk::new();
    let mut user = desk.window();
    let mut chosen = |desk: &mut Desk, script: &str| {
        runs(desk, &mut user, script).unwrap();
        last(desk)
    };
    let (first, second) = (chosen(&mut desk, "choose x 1"), chosen(&mut desk, "choose x 2"));
    let key = ("changes".to_string(), format!("\"{first}\""));
    let original = desk.there.0.borrow_mut().store.insert(key.clone(), "{\"kind\":\"of_later\"}".into()).unwrap();
    desk.restart(Ends::Killed);
    let mut user = desk.window();
    assert_eq!(undoes(&mut desk, &mut user, one(second)).unwrap().undone, [second]);

    desk.there.0.borrow_mut().store.insert(key, original);
    desk.restart(Ends::Killed);
    let mut user = desk.window();
    assert_eq!(undoes(&mut desk, &mut user, one(first)).unwrap().undone, [first]);
    assert_eq!(desk.model()[Probe].row("x"), Some("-"));
}
/// Somebody names a file by way of a link, and others change it by its own name until a worker has looked. Of two changes the later one has
/// the higher number, always: so this one isn't done, though the file says again what it said.
#[test]
fn whoever_was_overtaken_by_way_of_a_link_looks_again() {
    let mut desk = Desk::new();
    let (mut user, mut other) = (desk.window(), desk.agent(1, Level::Free));
    puts(&desk, "/w/s/a", "a");
    desk.there.0.borrow().files.link("/w/link", "/w/s");
    desk.runs(&mut user, "change /w/link/a:a>x");
    for (n, script) in [(2, "change /w/s/a:a>b"), (3, "change /w/s/a:b>a")] {
        desk.runs(&mut other, script);
        desk.works(&format!("Prepare(chg_{n}"));
        desk.works(&format!("Act(chg_{n}"));
    }
    rests(&mut desk);
    assert_eq!(answered(&mut desk, &mut user), Some(Err(ErrorCode::Stale)));
    assert_eq!((text(&desk, "/w/s/a"), changes(&desk).len()), ("a".into(), 2));
}
/// By what each is about, and not each with each. The most that there can be: all in places of their own, all in the same ones, and all of them
/// lines of one file.
#[test]
#[ignore = "measures: says something only for an optimized build on a quiet machine"]
fn what_lies_over_what_is_known_in_time() {
    use crate::limits::PARTS_MAX;
    let whole = |at: String| Piece::Whole { at: Place::new(&at).unwrap(), was: Image::Nothing, is: Image::of_text(b"x"), how: How::Moved, from: None, folders: vec![] };
    let line =
        |n: usize| Piece::Line { at: Place::new("/home/ada/work/project/notes.md").unwrap(), was: None, is: Some(Image::of_text(n.to_string().as_bytes()).hash()), stood: None, folders: vec![] };
    let all: [&dyn Fn(usize, usize) -> Piece; 3] =
        [&|n, part| whole(format!("/home/ada/work/project{}/notes/{n}/{part}.md", n % 9)), &|_, part| whole(format!("/home/ada/work/project/notes/{part}.md")), &|n, part| line(n * PARTS_MAX + part)];
    for (n, (piece, in_effect)) in all.into_iter().zip([64_000, 64, 64_000]).enumerate() {
        Desk::new().does(|cx| {
            for n in 0..1_000 {
                let row = Row { parts: (0..PARTS_MAX).map(|part| piece(n, part)).collect(), ..Row::new(cx, LedgerKind::Memory, "changed") };
                let id = cx.new_id();
                cx.model[Ledger].changes.insert(id, row);
            }
            let began = std::time::Instant::now();
            undo::sets_right(cx);
            let took = began.elapsed();
            println!("{n}: {took:?}");
            assert_eq!(undo::in_effect(cx.model).len(), in_effect);
            assert!(took < std::time::Duration::from_millis(20), "{n}: {took:?}");
        });
    }
}
/// Two undos of one choice wait. The first one that goes on does it, and the other hears that it is done.
#[test]
fn two_waiting_undos_cannot_both_restore_the_same_choice() {
    let mut desk = Desk::new();
    let mut user = desk.window();
    desk.does(|cx| {
        cx.model[Probe].set("x", "1");
        chosen(cx, LedgerKind::Prompt, Line::new("chosen").unwrap(), Line::new("x").unwrap(), None, |_| probe::a_script("wait; choose x -"));
    });
    let original = last(&desk);

    desk.asks(&mut user, LedgerUndo { what: one(original) });
    desk.asks(&mut user, LedgerUndo { what: one(original) });
    assert_eq!(desk.model()[Probe].row("x"), Some("1"));
    desk.runs(&mut user, "end choose");
    rests(&mut desk);

    assert_eq!(desk.model()[Probe].row("x"), Some("-"));
    assert_eq!(changes(&desk).iter().filter(|(_, row)| row.undoes == Some(original)).count(), 1);
}
/// The command that undoes a choice waits once more after it has done so. What it did itself doesn't stop it.
#[test]
fn an_undo_isnt_in_its_own_way() {
    let mut desk = Desk::new();
    let (mut user, mut other) = (desk.window(), desk.agent(1, Level::Free));
    desk.does(|cx| {
        cx.model[Probe].set("x", "1");
        chosen(cx, LedgerKind::Prompt, Line::new("chosen").unwrap(), Line::new("x").unwrap(), None, |_| probe::a_script("choose x -; wait"));
    });
    let original = last(&desk);
    desk.asks(&mut user, LedgerUndo { what: one(original) });
    assert_eq!(desk.model()[Probe].row("x"), Some("-"));
    assert!(answered(&mut desk, &mut user).is_none());
    desk.runs(&mut other, "end");
    let undone = answered(&mut desk, &mut user).unwrap().unwrap().read::<LedgerUndo>().unwrap().undone;
    assert_eq!(undone, [original]);
}
/// Nothing of what was there stays in the ledger, not from the changes before it either. The row says that it can't be undone.
#[test]
fn what_is_purged_is_kept_nowhere() {
    let mut desk = Desk::new();
    let mut user = desk.window();
    puts(&desk, "/w/n", "one\n");
    // (the line goes through several versions, and is gone for a while. Each text is in no other change than the two around it)
    for script in ["change /w/n~->hidden", "change /w/n~hidden>hidden2", "change /w/n~one>1", "change /w/n~hidden2>hidden3", "change /w/n~hidden3>-", "change /w/n~->hidden3", "purge /w/n~hidden3>-"] {
        runs(&mut desk, &mut user, script).unwrap();
    }
    rests(&mut desk);
    let all = desk.there.0.borrow().files.all();
    assert!(!all.iter().any(|(_, _, text)| String::from_utf8_lossy(text).contains("hidden")), "{all:?}");
    let purged = last(&desk);
    let listed = row(&mut desk, &mut user, purged);
    assert_eq!((listed.state, listed.undoable), (LedgerState::Active, false));
    assert_eq!(undoes(&mut desk, &mut user, one(purged)).unwrap_err(), ErrorCode::Gone);
    // (another line of that file is another thing)
    let other = changes(&desk)[2].0;
    assert_eq!(undoes(&mut desk, &mut user, one(other)).unwrap().undone, [other]);
    assert_eq!(text(&desk, "/w/n"), "one\n");
    rests(&mut desk);
    is_at_rest(&desk);
}

/// Somebody was in the ledger's own folder. An undo puts back only what was there before: if that isn't kept any more, it says so and changes
/// nothing. What broke off says so, too, of a text. But a thing that was moved away comes back as it is by now, for there is no other.
#[test]
fn what_somebody_did_to_what_was_kept_is_seen() {
    for (change, kept_as) in [("/w/a:a>A", "texts/0"), ("/w/n~one>1", "texts/0"), ("/w/s:{x=x}>-", "0/x"), ("/w/a:a>-", "0")] {
        for (is_gone, breaks) in [(false, false), (true, false), (false, true), (true, true)] {
            let case = format!("{change}, gone: {is_gone}, breaks: {breaks}");
            let mut desk = Desk::new();
            let mut user = desk.window();
            for (path, text) in [("/w/a", "a"), ("/w/n", "one\n"), ("/w/s/x", "x"), ("/w/z", "z")] {
                puts(&desk, path, text);
            }
            let files = desk.there.0.borrow().files.clone();
            desk.runs(&mut user, &format!("change {change} & /w/z:z>Z"));
            desk.works("Prepare");
            if breaks {
                files.dies(1);
                acts(&mut desk);
                files.is_well();
            } else {
                rests(&mut desk);
            }
            let (before, id) = (tree(&desk), last(&desk));
            let at = format!("{HOME}/{KEEPING}/{}/{kept_as}", kept(&desk).first().unwrap());
            assert!(files.get(&at).is_some(), "{at}");
            if is_gone {
                files.delete(&at)
            } else {
                files.put(&at, "other")
            }

            if !breaks {
                assert_eq!((undoes(&mut desk, &mut user, one(id)).unwrap_err(), tree(&desk)), (ErrorCode::Gone, before), "{case}");
                assert!(!changes(&desk)[0].1.is_under_way(), "{case}");
                continue;
            }
            rests(&mut desk);
            let comes_back = match kept_as {
                "0" => (!is_gone).then_some(("/w/a", "other")),
                "0/x" => Some(("/w/s/x", if is_gone { "-" } else { "other" })),
                _ => None,
            };
            let left: Vec<_> = changes(&desk).into_iter().map(|(_, row)| row.stands).collect();
            if let Some((path, is)) = comes_back {
                assert_eq!((text(&desk, path), left.len()), (is.into(), 0), "{case}");
                assert!(files.thing("/w/s").is_some(), "{case}");
                is_at_rest(&desk);
            } else {
                assert_eq!(tree(&desk), before, "{case}");
                assert!(matches!(&left[..], [Stands::UnderWay { left, .. }] if left.len() == 1 && left[0].part == 0 && left[0].why.told().contains("isn't kept any more")), "{case}: {left:?}");
            }
        }
    }
}
/// They were at it after everything was looked at, at any moment. Then it is theirs, and nobody is told that what was there before is back.
#[test]
fn what_is_kept_is_looked_at_again_in_its_place() {
    let (mut stayed, mut came) = (0, 0);
    for call in 0.. {
        let mut desk = Desk::new();
        let mut user = desk.window();
        puts(&desk, "/w/a", "a");
        runs(&mut desk, &mut user, "change /w/a:a>-").unwrap();
        let id = last(&desk);
        let at = format!("{HOME}/{KEEPING}/{}/0", kept(&desk).first().unwrap());
        desk.asks(&mut user, LedgerUndo { what: one(id) });
        desk.works("Prepare");
        // (only while it is still in the keeping)
        let files = desk.there.0.borrow().files.clone();
        let is_theirs = Rc::new(Cell::new(false));
        let (has, its) = (is_theirs.clone(), at.clone());
        files.at_call(call, move |disk| {
            if disk.thing(&its).is_some() {
                disk.put_anew(&its, "other");
                has.set(true);
            }
        });
        desk.works("Act");
        files.is_well();
        rests(&mut desk);
        let said = answered(&mut desk, &mut user).unwrap();
        if !is_theirs.get() {
            assert_eq!((said.is_ok(), &*text(&desk, "/w/a")), (true, "a"), "{call}");
            break;
        }
        assert!(said.is_err(), "{call}");
        assert_ne!(row(&mut desk, &mut user, id).state, LedgerState::Reverted);
        // It is where they had put it, or it went from there in that very moment: then it stays there, and is named.
        let there = [text(&desk, &at), text(&desk, "/w/a")];
        match there.each_ref().map(|it| &**it) {
            ["other", "-"] => stayed += 1,
            ["-", "other"] => {
                assert!(is_open(desk.model(), &Place::new("/w/a").unwrap()));
                came += 1;
            }
            _ => panic!("{call}: {there:?}"),
        }
    }
    assert!(stayed > 0 && came > 0, "{stayed} {came}");
}
/// The ledger clears away what it made itself, and by its exact name. A link in the place of that leads to somebody else's, and a name that only
/// begins the same is somebody else's.
#[test]
fn only_the_folder_of_the_change_itself_is_cleared() {
    let mut desk = Desk::new();
    let mut user = desk.window();
    let files = desk.there.0.borrow().files.clone();
    puts(&desk, "/w/a", "a");
    puts(&desk, "/w/other/n", "theirs");
    runs(&mut desk, &mut user, "change /w/a:a>A").unwrap();
    let id = last(&desk);
    let at = format!("{HOME}/{KEEPING}/{}", kept(&desk).first().unwrap());
    for other in ["-saved", ".removing-", ".removing-0123456789abcde", ".removing-0123456789abcdeg"] {
        files.put(format!("{at}{other}/n"), "theirs");
    }
    // (this one it has begun to remove itself, and was killed)
    files.put(format!("{at}.removing-0123456789abcdef/texts/0"), "a");
    let begun = kept(&desk);
    desk.asks(&mut user, LedgerUndo { what: one(id) });
    desk.works("Prepare");
    desk.works("Act");
    assert_eq!(text(&desk, "/w/a"), "a");
    files.delete(&at);
    files.link(&at, "/w/other");
    rests(&mut desk);
    assert_eq!(text(&desk, "/w/other/n"), "theirs");
    let left: Vec<_> = begun.iter().filter(|name| !at.ends_with(name.as_str()) && files.get(format!("{HOME}/{KEEPING}/{name}/n")).is_some_and(|text| text == b"theirs")).collect();
    assert_eq!(left.len(), 4, "{left:?}");
    assert!(files.thing(format!("{at}.removing-0123456789abcdef")).is_none());
}

/// Between the look and the work a folder on the way becomes a link to another one, with the very text that is to be replaced in it. That
/// file is somebody else's.
#[test]
fn nothing_is_saved_through_a_folder_that_has_become_a_link() {
    for (change, there) in [("/w/f/a:a>A", "a"), ("/w/f/a~a>A", "a")] {
        for is_undone in [true, false] {
            let mut desk = Desk::new();
            let mut user = desk.window();
            let files = desk.there.0.borrow().files.clone();
            files.put("/w/f/a", there);
            let is = if is_undone { "A" } else { there };
            files.put("/w/other/a", is);
            if is_undone {
                runs(&mut desk, &mut user, &format!("change {change}")).unwrap();
                let what = one(last(&desk));
                desk.asks(&mut user, LedgerUndo { what });
            } else {
                desk.runs(&mut user, &format!("change {change}"));
            }
            desk.works("Prepare");
            assert!(desk.is_at_work("Act("));
            files.rename("/w/f", "/w/original");
            files.link("/w/f", "/w/other");
            rests(&mut desk);
            assert_eq!([text(&desk, "/w/other/a"), text(&desk, "/w/original/a")], [is, is], "{change}, undone: {is_undone}");
            assert_eq!(answered(&mut desk, &mut user).unwrap().map(drop), Err(ErrorCode::Stale));
            is_at_rest(&desk);
        }
    }
}
/// The core is killed again and again while it clears away what nobody needs. In the end nothing of it is left.
#[test]
fn a_clearing_that_is_killed_twice_leaves_nothing() {
    let mut desk = Desk::new();
    let mut user = desk.window();
    let files = desk.there.0.borrow().files.clone();
    files.put("/w/a", "private");
    desk.runs(&mut user, "purge /w/a:private>-");
    desk.works("Prepare");
    desk.works("Act(");
    for _ in 0..3 {
        desk.later(Duration::ZERO);
        let cores = desk.cores();
        files.dies(1);
        desk.works("Clear");
        files.is_well();
        assert!(desk.cores() > cores);
    }
    rests(&mut desk);
    assert!(!files.all().iter().any(|(_, _, bytes)| bytes == b"private"), "{:?}", files.tree(HOME));
    is_at_rest(&desk);
}

/// The ledger notes a change's folder before that is there. If the change doesn't come to be, the note goes, and a disk that was full just
/// then only makes that later.
#[test]
fn what_no_change_needs_goes_once_the_store_can_take_it() {
    let mut desk = Desk::new();
    let mut user = desk.window();
    puts(&desk, "/w/a", "theirs");
    desk.runs(&mut user, "change /w/a:a>b");
    desk.works("Prepare");
    desk.later(std::time::Duration::ZERO);
    let noted = |desk: &Desk| ledger(desk).unneeded.iter().count();
    assert_eq!((answered(&mut desk, &mut user), noted(&desk)), (Some(Err(ErrorCode::Stale)), 1));
    desk.there.0.borrow_mut().trouble = Some(Refusal::new(ErrorCode::DiskFull, "The disk is full."));
    desk.works("Clear");
    assert_eq!(noted(&desk), 1);
    desk.there.0.borrow_mut().trouble = None;
    desk.later(crate::limits::BACK_AGAIN);
    rests(&mut desk);
    is_at_rest(&desk);
    // The same if a worker took too long, and stopped.
    desk.runs(&mut user, "change /w/a:theirs>b & /w/b:->b");
    desk.works("Prepare");
    desk.there.0.borrow().files.mode("/w", 0o500);
    desk.works("Act");
    desk.works("Back");
    desk.later(Duration::ZERO);
    desk.later(Duration::from_secs(120));
    desk.works("Clear");
    assert_eq!((noted(&desk), kept(&desk).len()), (1, 1));
    desk.later(crate::limits::BACK_AGAIN);
    rests(&mut desk);
    is_at_rest(&desk);
}

/// From another disk only a copy gets into the ledger, and only a copy comes back. What was copied is in the Trash, and nobody needs it.
#[test]
fn a_folder_on_another_disk_goes_and_comes_back() {
    let mut desk = Desk::new();
    let mut user = desk.window();
    let files = desk.there.0.borrow().files.clone();
    files.mount("/w/disk");
    puts(&desk, "/w/disk/s/x", "x");
    puts(&desk, "/w/disk/s/t/y", "y");
    let there = |desk: &Desk| tree(desk).into_iter().filter(|line| !line.contains("Trash")).collect::<Vec<_>>();
    let before = there(&desk);
    runs(&mut desk, &mut user, "change /w/disk/s:{x=x,t/y=y}>-").unwrap();
    assert_eq!(there(&desk), ["disk/ 755"]);
    for expected in [&before, &vec!["disk/ 755".to_string()], &before] {
        // (the only one there is by now is on the drive. That another is gone needn't be, there or in the ledger's own)
        let is_there = files.thing("/w/disk/s").is_some();
        let not_yet: Vec<_> =
            [format!("{HOME}/.local"), "/w/disk".into()].iter().flat_map(|at| files.unsynced(at)).filter(|at| !(at.ends_with("v2/ledger") || !is_there && at.ends_with("w/disk"))).collect();
        assert!(not_yet.is_empty(), "{not_yet:?}");
        let id = last(&desk);
        assert_eq!(undoes(&mut desk, &mut user, one(id)).unwrap().undone, [id]);
        assert_eq!(&there(&desk), expected);
    }
    rests(&mut desk);
    is_at_rest(&desk);
}

// ---- the check

pub(super) fn checks(desk: &mut Desk, who: &mut Someone, path: Option<&str>) -> LedgerCheckReply {
    desk.asks(who, LedgerCheck { kind: None, path: path.map(|path| FileArg::new(path).unwrap()) });
    rests(desk);
    answered(desk, who).unwrap().unwrap().read::<LedgerCheck>().unwrap()
}
#[test]
fn the_check_says_what_others_changed_and_writes_only_that() {
    let mut desk = Desk::new();
    let mut user = desk.window();
    for (path, text) in [("/w/a", "a"), ("/w/b", "b"), ("/w/n", "one\n"), ("/w/s/x", "x"), ("/w/locked", "l")] {
        puts(&desk, path, text);
    }
    runs(&mut desk, &mut user, "change /w/a:a>A & /w/b:b>- & /w/n~one>1 & /w/s:{x=x}>{x=X} & /w/locked:l>L").unwrap();
    let id = last(&desk);
    let stored = |desk: &Desk| desk.there.0.borrow().store.iter().filter(|((table, _), _)| table == "changes").map(|(_, row)| row.clone()).collect::<Vec<_>>();
    let clean = stored(&desk);
    let checked = checks(&mut desk, &mut user, None);
    assert_eq!((checked.checked.get(), checked.changed_outside.len(), stored(&desk) == clean), (5, 0, true));

    // What can't be read isn't gone and isn't changed. It is named, with the reason.
    let files = desk.there.0.borrow().files.clone();
    files.mode("/w/locked", 0);
    puts(&desk, "/w/n", "0\n1\n");
    let checked = checks(&mut desk, &mut user, None);
    assert_eq!((checked.checked.get(), checked.changed_outside.len(), stored(&desk) == clean), (4, 0, true), "somebody else's line is no change of this one");
    assert!(matches!(&checked.unreadable.unwrap()[..], [it] if it.as_str().starts_with("/w/locked: ")));

    puts(&desk, "/w/b", "new");
    puts(&desk, "/w/s/more", "m");
    files.delete("/w/a");
    let checked = checks(&mut desk, &mut user, None);
    let outside: Vec<_> = checked.changed_outside.iter().map(|it| (it.path.as_str(), it.now.is_some())).collect();
    assert_eq!(outside, [("/w/a", false), ("/w/b", true), ("/w/s", true)]);
    // (nobody has a text of the folder. So that can only be recorded as right, and the list says so)
    let listed: Vec<_> = list(&mut desk, &mut user).changes.into_iter().filter(|it| it.state == LedgerState::ChangedOutside).map(|it| (it.path.to_string(), it.undoable)).collect();
    assert_eq!(listed, [("/w/s".to_string(), false), ("/w/b".into(), true), ("/w/a".into(), true)]);
    let of_s = last(&desk);
    assert!(row(&mut desk, &mut user, of_s).summary.unwrap().as_str().contains("can't be put back"));
    assert_eq!((stored(&desk).len(), changes(&desk)[0].0), (4, id));
    // The same again is nothing new.
    let once = stored(&desk);
    assert_eq!(checks(&mut desk, &mut user, None).changed_outside.len(), 3);
    assert_eq!((checks(&mut desk, &mut user, Some("/w/s/more")).checked.get(), stored(&desk) == once), (1, true));

    // All is as it should be again, and one place the user says is right as it is.
    puts(&desk, "/w/a", "A");
    files.delete("/w/s/more");
    let recorded = records(&mut desk, &mut user, "/w/b").unwrap();
    let checked = checks(&mut desk, &mut user, None);
    assert_eq!(checked.changed_outside.len(), 0, "{checked:?}");
    assert_eq!(records(&mut desk, &mut user, "/w/b").unwrap(), recorded, "it is written down once");
    assert_eq!(undoes(&mut desk, &mut user, one(id)).unwrap_err(), ErrorCode::Stale, "that covers what the change did there");
}
/// They change it again between two looks. What the check says is of one moment: the hash is that of the change whose number it gives.
#[test]
fn the_check_speaks_of_one_look() {
    let mut desk = Desk::new();
    let mut user = desk.window();
    puts(&desk, "/w/a", "a");
    runs(&mut desk, &mut user, "change /w/a:a>A").unwrap();
    puts(&desk, "/w/a", "first");
    desk.asks(&mut user, LedgerCheck { kind: None, path: None });
    desk.works("Compare");
    assert!(desk.is_at_work("Prepare"));
    puts(&desk, "/w/a", "second");
    rests(&mut desk);
    let checked = answered(&mut desk, &mut user).unwrap().unwrap().read::<LedgerCheck>().unwrap();
    assert_eq!(checked.changed_outside.len(), 1);
    let found = &checked.changed_outside[0];
    let listed = row(&mut desk, &mut user, found.change.unwrap());
    assert_eq!((found.now, listed.hash), (Some(Image::of_text(b"second").hash()), found.now));
}
/// An undo of somebody else's edit is cancelled when ours is there already, and a check sees just that moment. Theirs comes back, and is still
/// known as theirs. The check says that it couldn't look there.
#[test]
fn the_check_believes_no_middle_of_a_change() {
    let mut desk = Desk::new();
    let mut user = desk.window();
    puts(&desk, "/w/a", "a");
    runs(&mut desk, &mut user, "change /w/a:a>A").unwrap();
    puts(&desk, "/w/a", "theirs");
    let theirs = checks(&mut desk, &mut user, None).changed_outside[0].change.unwrap();
    let check = desk.asks(&mut user, LedgerCheck { kind: None, path: None });
    let request = desk.asks(&mut user, LedgerUndo { what: one(theirs) });
    desk.works("Prepare");
    desk.asks(&mut user, RequestCancel { request });
    let act = *desk.there.0.borrow().jobs.iter().find(|(_, job)| format!("{job:?}").starts_with("Act(")).unwrap().0;
    desk.works_in(act, true);
    assert_eq!(text(&desk, "/w/a"), "A");
    assert!(desk.is_at_work("Back"));
    desk.works("Compare");
    let checked = finished(&mut desk, &mut user, check).read::<LedgerCheck>().unwrap();
    assert!(checked.changed_outside.is_empty() && checked.checked.get() == 0, "{checked:?}");
    assert!(matches!(&checked.unreadable.unwrap()[..], [it] if it.as_str().starts_with("/w/a: ")));
    rests(&mut desk);
    assert_eq!(text(&desk, "/w/a"), "theirs");
    assert!(changes(&desk).iter().any(|(id, row)| *id == theirs && row.is_theirs() && row.stands == Stands::Done));
}
/// Whoever cancels hears that it was cancelled, also if nothing more had to be done than to look, or all so far was passed over.
#[test]
fn what_is_cancelled_has_no_answer() {
    let mut desk = Desk::new();
    let mut user = desk.window();
    puts(&desk, "/w/a", "a");
    runs(&mut desk, &mut user, "change /w/a:a>A").unwrap();
    let first = last(&desk);
    puts(&desk, "/w/a", "theirs");
    assert!(undoes(&mut desk, &mut user, one(first)).unwrap().conflict.is_some());
    runs(&mut desk, &mut user, "change /w/b:->B; set kind settings; change /w/c:->C").unwrap();

    let what = [one(first), since(changes(&desk)[2].1.at)].map(|what| Command::from(LedgerUndo { what }));
    for command in what.into_iter().chain([LedgerCheck { kind: None, path: None }.into()]) {
        if matches!(command, Command::LedgerCheck(_)) {
            puts(&desk, "/w/a", "something else");
        }
        // (what a look saw by then is noted all the same, and lies over ours)
        let ours = |desk: &Desk| changes(desk).into_iter().filter(|(_, row)| !row.is_theirs()).map(|(id, row)| (id, Row { over: BTreeMap::new(), ..row })).collect::<Vec<_>>();
        let state = |desk: &Desk| (ours(desk), desk.there.0.borrow().files.tree("/w"));
        let before = state(&desk);
        let context = format!("{command:?}");
        let request = desk.asks(&mut user, command);
        if desk.is_at_work("Compare") {
            desk.works("Compare");
        }
        assert!(desk.is_at_work("Prepare"), "{context}");
        desk.asks(&mut user, RequestCancel { request });
        rests(&mut desk);
        let Final::Refused(why) = finished(&mut desk, &mut user, request) else { panic!("{context}: it was cancelled") };
        assert_eq!(why.refusal.code(), ErrorCode::Cancelled, "{context}");
        assert_eq!(state(&desk), before, "{context}");
    }
}
fn finished(desk: &mut Desk, who: &mut Someone, request: RequestId) -> Final {
    let answer = |message| if let CoreMessage::Finished(Finished { id, answer, .. }) = message { (id == request).then_some(answer) } else { None };
    desk.hears(who).into_iter().find_map(answer).expect("it is over")
}
/// But if some of many are undone by then, they hear of which: also if a command was to undo the next one.
#[test]
fn whoever_cancels_an_undo_of_many_hears_what_is_undone() {
    let mut desk = Desk::new();
    let mut user = desk.window();
    runs(&mut desk, &mut user, "change /w/a:->A").unwrap();
    desk.does(|cx| _ = chosen(cx, LedgerKind::Prompt, Line::new("chosen").unwrap(), Line::new("x").unwrap(), None, |_| probe::a_script("wait; set x -")));
    runs(&mut desk, &mut user, "change /w/b:->B").unwrap();
    let ids: Vec<_> = changes(&desk).into_iter().map(|(id, _)| id).collect();
    let request = desk.asks(&mut user, LedgerUndo { what: since(Wall::at(0)) });
    rests(&mut desk);
    assert_eq!([text(&desk, "/w/a"), text(&desk, "/w/b")], ["A", "-"]);
    desk.asks(&mut user, RequestCancel { request });
    rests(&mut desk);
    let said = finished(&mut desk, &mut user, request).read::<LedgerUndo>().expect("what became of it");
    assert_eq!((said.undone, said.skipped.len(), text(&desk, "/w/a")), (vec![ids[2]], 2, "A".into()));
}
/// A worker looks, and meanwhile a change is made, or goes back. What it saw says nothing of what is there now.
#[test]
fn a_check_never_takes_the_middle_of_a_change_for_somebody_elses() {
    for goes_back in [false, true] {
        let mut desk = Desk::new();
        let (mut user, mut other) = (desk.window(), desk.agent(1, Level::Free));
        puts(&desk, "/w/a", "a");
        runs(&mut desk, &mut user, "change /w/a:a>A").unwrap();
        desk.asks(&mut user, LedgerCheck { kind: None, path: None });
        let request = desk.runs(&mut other, "change /w/a:A>B");
        desk.works("Prepare");
        if goes_back {
            desk.asks(&mut other, RequestCancel { request });
        }
        let act = *desk.there.0.borrow().jobs.iter().find(|(_, job)| format!("{job:?}").starts_with("Act")).unwrap().0;
        desk.works_in(act, true);
        assert_eq!((text(&desk, "/w/a"), desk.is_at_work("Back")), ("B".into(), goes_back));
        desk.works("Compare");
        rests(&mut desk);
        let checked = answered(&mut desk, &mut user).unwrap().unwrap().read::<LedgerCheck>().unwrap();
        assert!(checked.changed_outside.is_empty(), "{goes_back} {checked:?}");
        assert!(changes(&desk).iter().all(|(_, row)| !row.is_theirs()));
        assert_eq!(text(&desk, "/w/a"), if goes_back { "A" } else { "B" });
    }
}

/// So many others changed something while a check looked that the row of what it has found is pushed out at once. It says all the same what it
/// saw, and names no change that isn't there.
#[test]
fn a_check_does_not_return_a_row_that_it_has_already_evicted() {
    use crate::limits::LAST_CHANGES_MAX;
    let mut desk = Desk::new();
    let mut user = desk.window();
    puts(&desk, "/w/a", "a");
    runs(&mut desk, &mut user, "change /w/a:a>A").unwrap();
    puts(&desk, "/w/a", "theirs");

    desk.asks(&mut user, LedgerCheck { kind: None, path: None });
    desk.works("Compare");
    assert!(desk.is_at_work("Prepare"));
    desk.does(|cx| {
        for n in 0..LAST_CHANGES_MAX {
            probe::does(cx, &format!("choose key{n} 1"));
        }
    });
    rests(&mut desk);

    let checked = answered(&mut desk, &mut user).unwrap().unwrap().read::<LedgerCheck>().unwrap();
    assert_eq!(checked.changed_outside.len(), 1);
    let outside = &checked.changed_outside[0];
    assert_eq!(outside.now, Some(Image::of_text(b"theirs").hash()));
    if let Some(id) = outside.change {
        assert!(changes(&desk).iter().any(|(other, _)| *other == id));
    }
}

// ---- the list
#[test]
fn the_list_comes_in_parts() {
    let mut desk = Desk::new();
    let (mut user, mut browser) = (desk.window(), desk.browser());
    desk.does(|cx| (0..120).for_each(|n| probe::does(cx, &format!("choose x{n} 1"))));
    let asks = |desk: &mut Desk, who: &mut Someone, limit: Option<u32>, after: Option<ChangeId>| {
        desk.asks(who, LedgerList { kind: None, limit: limit.and_then(Positive::new), after });
        answered(desk, who).unwrap().unwrap().read::<LedgerList>().unwrap()
    };
    // The newest first, and each part says where the next one goes on.
    // (without a limit as many as there is room for, and never more than 50)
    for (limit, parts) in [(None, 4), (Some(7), 18), (Some(u32::MAX), 4)] {
        let (mut ids, mut after) = (vec![], None);
        for n in 1.. {
            let part = asks(&mut desk, &mut user, limit, after);
            ids.extend(part.changes.iter().map(|row| row.change));
            after = part.after;
            if after.is_none() {
                assert_eq!(n, parts, "{limit:?}");
                break;
            }
            assert_eq!(after, ids.last().copied());
        }
        assert_eq!(ids, changes(&desk).into_iter().rev().map(|(id, _)| id).collect::<Vec<_>>());
    }

    // Of one kind only: the limit counts those.
    runs(&mut desk, &mut user, "change /w/a:->a").unwrap();
    let skill = last(&desk);
    desk.does(|cx| (0..3).for_each(|n| probe::does(cx, &format!("choose y{n} 1"))));
    desk.asks(&mut user, LedgerList { kind: Some(LedgerKind::Skill), limit: Positive::new(1), after: None });
    let listed = answered(&mut desk, &mut user).unwrap().unwrap().read::<LedgerList>().unwrap();
    assert_eq!((listed.changes.iter().map(|row| row.change).collect::<Vec<_>>(), listed.after), (vec![skill], None));

    // Somebody in a browser gets names and no folders, and nothing of what was there before.
    puts(&desk, "/home/ada/site/a", "a");
    runs(&mut desk, &mut user, "change /home/ada/site/a:a>b & /w/b:->b").unwrap();
    let (here, there) = (asks(&mut desk, &mut user, Some(1), None).changes.remove(0), asks(&mut desk, &mut browser, Some(1), None).changes.remove(0));
    let places = |row: &LedgerRow| row.paths.iter().flatten().map(Line::to_string).collect::<Vec<_>>();
    assert_eq!((places(&here), places(&there)), (vec!["/home/ada/site/a".into(), "/w/b".into()], vec!["a".to_string(), "b".into()]));
    assert_eq!((here.path.as_str(), here.before.is_some(), here.hash.is_some()), ("/home/ada/site/a and 1 more", true, true));
    assert_eq!((there.path.as_str(), there.before, there.hash.is_some()), ("a and 1 more", None, true));
    assert!(!there.summary.unwrap().to_string().contains("/home/ada"));
}

/// Whoever says why can have told a secret. It is nowhere in the store, also not the first half of one that the end of the text cuts. And
/// however much they say, a line of it is stored.
#[test]
fn no_secret_that_somebody_tells_is_stored() {
    let mut desk = Desk::new();
    let mut user = desk.window();
    puts(&desk, "/w/a", "a");
    let secret = format!("ghp_{}", "a1B2".repeat(9));
    let words = |before: usize| format!("{} {secret} for it", "x".repeat(before));
    let line = |text: &str| Some(Line::cleaned(text));
    desk.asks(&mut user, LedgerRecord { kind: LedgerKind::Skill, path: FileArg::new("/w/a").unwrap(), why: line(&words(1)), summary: line(&words(3)) });
    rests(&mut desk);
    let recorded = answered(&mut desk, &mut user).unwrap().unwrap().read::<LedgerRecord>().unwrap().change.unwrap();
    let told = row(&mut desk, &mut user, recorded);
    assert!([told.why, told.summary].iter().all(|it| it.as_ref().is_some_and(|it| it.as_str().starts_with('x') && it.as_str().ends_with("for it"))));
    // (wherever the end of the text cuts it)
    let cuts = 1..=secret.len();
    for cut in cuts.clone() {
        let part = Part::Whole { at: Place::new(&format!("/w/b{cut}")).unwrap(), was: Image::Nothing, to: Some(New::File(NewFile { text: b"b".as_slice().into(), mode: 0o644 })) };
        let long = format!("{}{}", words(LINE_CHARS_MAX - 2 - cut), "y".repeat(LINE_CHARS_MAX));
        let [summary, why] = [long, words(5)].map(|text| Some(crate::model::place::Words::new(&text)));
        let change = Change { kind: LedgerKind::Skill, action: Line::new("saved").unwrap(), summary, why, parts: vec![part], is_kept: true };
        desk.does(|cx| begin_to_change(cx, change, "live came done or live came WHY").unwrap());
        rests(&mut desk);
    }
    let changed = last(&desk);
    assert!(changed > recorded);
    // (an undo says the same of itself)
    undoes(&mut desk, &mut user, one(changed)).unwrap();
    let store = desk.there.0.borrow().store.iter().filter(|((table, _), _)| table == "changes").map(|(_, row)| row.clone()).collect::<Vec<_>>();
    let told: Vec<_> = store.iter().filter(|row| row.contains("ghp_")).collect();
    assert!(store.len() == cuts.count() + 2 && told.is_empty(), "{} {told:#?}", store.len());
    assert_eq!(changes(&desk).iter().find(|(id, _)| *id == changed).unwrap().1.summary.as_ref().unwrap().told().chars().count(), LINE_CHARS_MAX);
}
/// The rows of a newer Deckhand stay, and whoever looks is told. What it kept for them stays, too.
#[test]
fn what_cant_be_read_is_said_and_left() {
    let mut desk = Desk::new();
    let mut user = desk.window();
    puts(&desk, "/w/a", "a");
    runs(&mut desk, &mut user, "change /w/a:a>A").unwrap();
    let folders = kept(&desk);
    let key = ("changes".to_string(), format!("\"{}\"", last(&desk)));
    desk.there.0.borrow_mut().store.insert(key.clone(), "{\"kind\":\"of_later\"}".into());
    desk.restart(Ends::Killed);
    let mut user = desk.window();
    runs(&mut desk, &mut user, "change /w/b:->b").unwrap();
    let listed = list(&mut desk, &mut user);
    assert!(listed.unreadable.is_some() && listed.changes.len() == 1);
    assert!(folders.is_subset(&kept(&desk)) && desk.there.0.borrow().store.contains_key(&key));
}
/// That something lies over a change stands in its own row. So it can't be undone, whatever the one says that can't be read, and nothing is
/// lost by it.
#[test]
fn over_what_an_unreadable_successor_wrote_nothing_is_undone() {
    for there in ["B", "A"] {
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
        assert_eq!((undoes(&mut desk, &mut user, one(first)), &*text(&desk, "/w/a")), (Err(ErrorCode::Stale), there));
    }
}

// ---- how much
/// First the oldest of those that say nothing of how anything is now. The last change of a thing has room of its own, but not without end.
#[test]
pub fn of_too_many_changes_the_oldest_goes_with_what_was_kept() {
    use crate::limits::{CHANGES_KEPT_MAX, LAST_CHANGES_MAX};
    let mut desk = Desk::new();
    let mut user = desk.window();
    puts(&desk, "/w/a", "a");
    puts(&desk, "/w/b", "b");
    runs(&mut desk, &mut user, "change /w/b:b>-").unwrap();
    let removed = last(&desk);
    runs(&mut desk, &mut user, "change /w/a:a>A").unwrap();
    let first = last(&desk);
    // The one that is being undone stays, and so does its undo, however many come meanwhile.
    desk.asks(&mut user, LedgerUndo { what: one(first) });
    desk.does(|cx| (0..CHANGES_KEPT_MAX + 7).for_each(|n| probe::does(cx, &format!("choose x {n}"))));
    rests(&mut desk);
    assert_eq!(answered(&mut desk, &mut user).unwrap().unwrap().read::<LedgerUndo>().unwrap().undone, [first]);
    let ids = |desk: &Desk| changes(desk).into_iter().map(|(id, _)| id).collect::<BTreeSet<_>>();
    // (what is removed, the undo, and the last choice. The first one is undone by now, so it goes like any other)
    desk.does(|cx| probe::does(cx, "choose y 1"));
    rests(&mut desk);
    assert_eq!((ids(&desk).len(), ids(&desk).contains(&removed), ids(&desk).contains(&first), kept(&desk).len()), (CHANGES_KEPT_MAX + 4, true, false, 2));
    desk.does(|cx| (0..LAST_CHANGES_MAX - 4).for_each(|n| probe::does(cx, &format!("choose y{n} 1"))));
    assert!(ids(&desk).contains(&removed) && ids(&desk).len() == CHANGES_KEPT_MAX + LAST_CHANGES_MAX);
    desk.does(|cx| probe::does(cx, "choose z 1"));
    rests(&mut desk);
    assert_eq!((ids(&desk).contains(&removed), kept(&desk).len()), (false, 1));
    is_at_rest(&desk);
}
/// A removal, and what somebody changed past Deckhand: hundreds of other changes and a new core later both can still be undone.
#[test]
fn the_last_change_of_a_thing_outlives_many_others() {
    let mut desk = Desk::new();
    let mut user = desk.window();
    puts(&desk, "/w/a", "a");
    puts(&desk, "/w/b", "b");
    runs(&mut desk, &mut user, "change /w/a:a>-").unwrap();
    let removed = last(&desk);
    runs(&mut desk, &mut user, "change /w/b:b>B").unwrap();
    puts(&desk, "/w/b", "theirs");
    checks(&mut desk, &mut user, None);
    let theirs = last(&desk);
    desk.does(|cx| (0..=crate::limits::CHANGES_KEPT_MAX).for_each(|n| probe::does(cx, &format!("choose x {n}"))));
    rests(&mut desk);
    desk.restart(Ends::Killed);
    let mut user = desk.window();
    rests(&mut desk);
    assert_eq!(checks(&mut desk, &mut user, Some("/w/a")).checked.get(), 1);
    for (id, path, is) in [(removed, "/w/a", "a"), (theirs, "/w/b", "B")] {
        assert_eq!((undoes(&mut desk, &mut user, one(id)).unwrap().undone, &*text(&desk, path)), (vec![id], is));
    }
    rests(&mut desk);
    is_at_rest(&desk);
}
/// A change that is forgotten changes nothing for the others: what it lay over stays under it, and what lay under one that was undone is
/// still what is there.
#[test]
fn what_is_forgotten_changes_nothing_of_the_others() {
    let mut desk = Desk::new();
    let mut user = desk.window();
    let mut made = |desk: &mut Desk, script: &str| {
        runs(desk, &mut user, script).unwrap();
        last(desk)
    };
    let (first, over, again) = (made(&mut desk, "change /w/a:->1 & /w/b:->1"), made(&mut desk, "change /w/a:1>2"), made(&mut desk, "change /w/a:2>3"));
    let (other, undone) = (made(&mut desk, "change /w/c:->1"), made(&mut desk, "change /w/c:1>2"));
    assert_eq!(undoes(&mut desk, &mut user, one(undone)).unwrap().undone, [undone]);
    desk.does(|cx| (0..crate::limits::CHANGES_KEPT_MAX + 2).for_each(|n| probe::does(cx, &format!("choose x {n}"))));
    rests(&mut desk);
    let left: Vec<_> = changes(&desk).into_iter().map(|(id, _)| id).filter(|id| [first, over, again, other, undone].contains(id)).collect();
    assert_eq!(left, [first, again, other]);

    assert_eq!(undoes(&mut desk, &mut user, one(again)).unwrap().undone, [again]);
    // (it says 2, as the forgotten one left it)
    let checked = checks(&mut desk, &mut user, None);
    assert!(checked.changed_outside.is_empty(), "{checked:?}");
    assert_eq!(undoes(&mut desk, &mut user, one(first)).unwrap_err(), ErrorCode::Stale);
    assert_eq!(undoes(&mut desk, &mut user, one(other)).unwrap().undone, [other]);
    assert_eq!([text(&desk, "/w/a"), text(&desk, "/w/b"), text(&desk, "/w/c")], ["2", "1", "-"]);
    rests(&mut desk);
    is_at_rest(&desk);
}
/// A file of somebody else's is too large to be kept as a text. So the undo of that moves it away whole, and the undo of the undo moves it back:
/// what was moved is moved again, though each of the two is a text.
#[test]
fn a_large_file_of_somebody_elses_goes_and_comes_back_whole() {
    for is_on_another_disk in [false, true] {
        let mut desk = Desk::new();
        let mut user = desk.window();
        let files = desk.there.0.borrow().files.clone();
        if is_on_another_disk {
            files.mount("/w");
        }
        files.put("/w/a", "a");
        runs(&mut desk, &mut user, "change /w/a:a>A").unwrap();
        let large = vec![b'x'; crate::limits::KEPT_TEXT_BYTES_MAX + 1];
        files.put_anew("/w/a", large.clone());
        let theirs = checks(&mut desk, &mut user, None).changed_outside[0].change.unwrap();
        let mut undone = theirs;
        for is_theirs in [false, true, false] {
            assert_eq!(undoes(&mut desk, &mut user, one(undone)).unwrap().undone, [undone], "{is_on_another_disk} {is_theirs}");
            assert!(files.get("/w/a").unwrap() == if is_theirs { large.clone() } else { b"A".to_vec() });
            undone = last(&desk);
            assert!(row(&mut desk, &mut user, undone).undoable);
            desk.restart(Ends::Killed);
            user = desk.window();
            rests(&mut desk);
        }
        is_at_rest(&desk);
    }
}
/// The disk fails from any call on while a folder comes back out of the ledger, or while it goes there again since nobody wants it any more, and
/// works again later. What couldn't be looked at then isn't taken for a change of somebody else's: all goes back by itself, and can still be
/// undone.
#[test]
fn a_disk_that_fails_makes_nobody_else_of_us() {
    for goes_back in [false, true] {
        let mut count = 0;
        for call in 0..2000 {
            let mut desk = Desk::new();
            let mut user = desk.window();
            let files = desk.there.0.borrow().files.clone();
            // (the folder in it is the last thing on a list. So a list can lack only what is in there)
            puts(&desk, "/w/s/x", "x");
            puts(&desk, "/w/s/z/y", "y");
            runs(&mut desk, &mut user, "change /w/s:{x=x,z/y=y}>-").unwrap();
            let (removed, gone) = (last(&desk), tree(&desk));
            let request = desk.asks(&mut user, LedgerUndo { what: one(removed) });
            if goes_back {
                desk.works("Prepare");
                desk.asks(&mut user, RequestCancel { request });
                let act = *desk.there.0.borrow().jobs.keys().next().unwrap();
                desk.works_in(act, true);
                assert!(desk.is_at_work("Back"));
            }
            files.fails(call, usize::MAX / 2);
            rests(&mut desk);
            if files.is_well() {
                break;
            }
            count += 1;
            for _ in 0..3 {
                desk.later(BACK_AGAIN);
                rests(&mut desk);
            }
            if finished(&mut desk, &mut user, request).read::<LedgerUndo>().is_err() {
                let open: Vec<_> = changes(&desk).into_iter().filter(|(_, row)| row.is_under_way()).collect();
                assert!(open.is_empty(), "{goes_back} {call}: {open:?}");
                assert_eq!(tree(&desk), gone, "{goes_back} {call}");
                assert_eq!(undoes(&mut desk, &mut user, one(removed)).unwrap().undone, [removed], "{goes_back} {call}");
            }
            assert_eq!([text(&desk, "/w/s/x"), text(&desk, "/w/s/z/y")], ["x", "y"], "{goes_back} {call}");
        }
        assert!((20..2000).contains(&count), "{goes_back} {count}");
    }
}
/// Each limit, and right under it.
#[test]
pub fn what_is_too_large_to_be_kept_isnt_changed() {
    use crate::limits::*;
    let mut desk = Desk::new();
    let files = desk.there.0.borrow().files.clone();
    puts(&desk, "/w/a", "a");
    let whole = |path: &str, was: Image, to: Option<New>| Part::Whole { at: Place::new(path).unwrap(), was, to };
    let new = |text: &[u8]| Some(New::File(NewFile { text: text.into(), mode: 0o644 }));
    let mut tries = |part: Part| {
        let parts = vec![whole("/w/a", Image::of_text(b"a"), new(b"b")), part];
        let change = Change { kind: LedgerKind::Skill, action: Line::new("saved").unwrap(), summary: None, why: None, parts, is_kept: true };
        let mut begun = Ok(());
        desk.does(|cx| begun = begin_to_change(cx, change, "live came done or live came WHY"));
        rests(&mut desk);
        let came = begun.map_or_else(|why| why.code().as_str().to_string(), |()| desk.model()[Probe].live("came").unwrap().to_string());
        assert_eq!(text(&desk, "/w/a"), if came == "done" { "b" } else { "a" });
        puts(&desk, "/w/a", "a");
        came
    };
    let fits = |bytes: usize| vec![b'x'; bytes];
    for (bytes, came) in [(KEPT_TEXT_BYTES_MAX, "done"), (KEPT_TEXT_BYTES_MAX + 1, "too_large")] {
        files.put("/w/t", fits(bytes));
        assert_eq!(tries(whole("/w/t", Image::of_text(&fits(bytes)), new(b"t"))), came, "{bytes}");
    }
    files.delete("/w/t");
    for (bytes, came) in [(HASHED_FILE_BYTES_MAX, "done"), (HASHED_FILE_BYTES_MAX + 1, "too_large")] {
        assert_eq!(tries(whole("/w/t", Image::Nothing, new(&fits(bytes)))), came);
        files.put("/w/t", fits(bytes));
        assert_eq!(tries(whole("/w/t", Image::of_text(&fits(bytes)), None)), came, "{bytes}");
    }
    // The same for what comes: also that has to be read again and kept, once it is undone.
    for (bytes, came) in [(KEPT_TEXT_BYTES_MAX, "done"), (KEPT_TEXT_BYTES_MAX + 1, "too_large")] {
        files.put("/w/t", "t");
        assert_eq!(tries(whole("/w/t", Image::of_text(b"t"), new(&fits(bytes)))), came, "{bytes}");
    }
    let line = |to: &[u8]| Part::Line { at: Place::new("/w/t").unwrap(), was: None, to: Some(to.into()) };
    for (bytes, came) in [(HASHED_FILE_BYTES_MAX - 2, "done"), (HASHED_FILE_BYTES_MAX - 1, "too_large")] {
        files.put("/w/t", fits(bytes));
        assert_eq!(tries(line(b"y")), came, "{bytes}");
    }
    // A folder: too much in all, too many, and too deep.
    let several = |bytes: usize| (0..4).map(|n| (n.to_string(), fits(bytes / 4))).collect::<Vec<_>>();
    let many = |count: usize| (0..count).map(|n| (n.to_string(), fits(1))).collect();
    let deep = |depth: usize| vec![(format!("{}x", "d/".repeat(depth)), fits(1))];
    for (n, (all, came)) in [
        (several(FOLDER_BYTES_MAX), "done"),
        (several(FOLDER_BYTES_MAX + 4), "too_large"),
        (many(FOLDER_ENTRIES_MAX), "done"),
        (many(FOLDER_ENTRIES_MAX + 1), "too_large"),
        (deep(FOLDER_DEPTH_MAX), "done"),
        (deep(FOLDER_DEPTH_MAX + 1), "too_large"),
    ]
    .into_iter()
    .enumerate()
    {
        all.iter().for_each(|(way, text)| files.put(format!("/w/f{n}/{way}"), text.clone()));
        let of = |(way, text): (String, Vec<u8>)| (Way::new(way).unwrap(), NewFile { text: text.into(), mode: 0o644 });
        let folder = New::Folder(NewFolder { mode: 0o755, files: all.into_iter().map(of).collect() });
        let image = Image::of_new(&folder);
        assert_eq!(tries(whole(&format!("/w/new{n}"), Image::Nothing, Some(folder))), came, "{n}");
        assert_eq!((files.thing(format!("/w/new{n}")).is_some(), tries(whole(&format!("/w/f{n}"), image, None))), (came == "done", came.into()), "{n}");
    }
    // What the user records is kept, too.
    let mut user = desk.window();
    files.put("/w/t", fits(KEPT_TEXT_BYTES_MAX + 1));
    assert_eq!(records(&mut desk, &mut user, "/w/t"), Err(ErrorCode::TooLarge));
    // And one change with too many parts.
    let parts: Vec<_> = (0..=PARTS_MAX).map(|n| format!("/w/p{n}:->x")).collect();
    assert_eq!(runs(&mut desk, &mut user, &format!("change {}", parts.join(" & "))), Err(ErrorCode::TooLarge));
    runs(&mut desk, &mut user, &format!("change {}", parts[1..].join(" & "))).unwrap();
}
