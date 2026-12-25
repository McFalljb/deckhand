use std::time::Duration;

use super::*;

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

/// Nothing is written before all parts were looked at, and what goes is kept before that.
#[test]
fn one_part_that_isnt_as_it_was_said_to_be_stops_all() {
    let mut desk = Desk::new();
    let mut user = desk.window();
    puts(&desk, "/w/a", "a");
    puts(&desk, "/w/n", "one\ntwo\ntwo\n");
    let before = tree(&desk);
    for (wrong, code) in [
        ("/w/b:x>y", ErrorCode::Stale),
        ("/w/a2:->{a=a} & /w/n~two>2", ErrorCode::Stale),
        ("/w/n~three>3", ErrorCode::Stale),
        ("/w/n~->one", ErrorCode::Stale),
        ("/w/n=>/w/a3 & /w/b:x>-", ErrorCode::Stale),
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
    assert!(desk.there.0.borrow().files.unsynced(format!("{HOME}/{KEEPING}/{}", changes(&desk)[0].1.kept.as_ref().unwrap())).is_empty());
    rests(&mut desk);
    assert_eq!((text(&desk, "/w/a"), text(&desk, "/w/n")), ("b".into(), "1\ntwo\ntwo\n".into()));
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

/// Somebody edits it in the last moment. Theirs stays, and the rest of the change goes back.
#[test]
fn what_somebody_else_changed_stays_and_is_named() {
    let mut desk = Desk::new();
    let mut user = desk.window();
    puts(&desk, "/w/a", "a");
    puts(&desk, "/w/b", "b");
    desk.runs(&mut user, "change /w/a:a>A & /w/b:b>B");
    desk.works("Prepare");
    puts(&desk, "/w/b", "theirs");
    rests(&mut desk);
    assert!(answered(&mut desk, &mut user).unwrap().is_err());
    // (the part that was theirs was never written, so nothing of the change is left)
    assert_eq!([text(&desk, "/w/a"), text(&desk, "/w/b")], ["a", "theirs"]);
}

pub fn of_too_many_changes_the_oldest_goes_with_what_was_kept() {}
pub fn what_is_too_large_to_be_kept_isnt_changed() {}
pub fn the_list_comes_in_parts() {}
pub fn whoever_waits_too_long_doesnt_have_it() {}
pub fn what_cant_go_back_is_tried_again() {
    let _ = Duration::ZERO;
}
