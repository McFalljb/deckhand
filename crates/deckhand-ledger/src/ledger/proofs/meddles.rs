//! Somebody else is at the places of a change that broke off, from the kill until all is back that can go back. They write exactly what the
//! change was to write, or the same text into a new file, or give a file another name, or put a link there. **Whatever is theirs is there
//! afterwards,** and the change says so of each place that it had begun with.
//!
//! What the change can't know: it had begun with one place, nobody heard what became of that, and there is just what it was to write. Then
//! that is taken for its own. So the judge has to know how far the change was. The row says it.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use super::{whole::each, *};
use crate::{
    engine::{
        io::files::{Id, Kind},
        testing::disk::Disk,
    },
    ledger::{Came, Stands},
};

const BEFORE: [(&str, &str); 6] = [("/w/a", "a"), ("/w/b", "b"), ("/w/n", "one\n"), ("/w/s/x", "x"), ("/w/m/z", "z"), ("/w/f/also", "also")];
const CHANGE: &str = "change /w/a:a>A & /w/b:b>- & /w/n~one>1 & /w/f/new:->N & /w/s:{x=x}>{x=X} & /w/m=>/w/to/m";
/// The places, each with its part, and what a file says there before and after.
const PLACES: [(usize, &str, &str, &str); 7] =
    [(0, "/w/a", "a", "A"), (1, "/w/b", "b", "-"), (2, "/w/n", "one\n", "1\n"), (3, "/w/f/new", "-", "N"), (4, "/w/s/x", "x", "X"), (5, "/w/m/z", "z", "-"), (5, "/w/to/m/z", "-", "z")];
const PARTS: usize = 6;

/// What they do at a place.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Puts {
    /// This text, into whatever file is there.
    Same,
    /// As a new file.
    Anew,
    Other,
    /// A file of theirs with the same text gets this name, too.
    Name,
    Link,
    /// A new file, and then its folder goes somewhere else, with a link in its place.
    LinkAbove,
}
const PUTS: [Puts; 6] = [Puts::Same, Puts::Anew, Puts::Other, Puts::Name, Puts::Link, Puts::LinkAbove];
/// A file or a link of theirs.
#[derive(Debug, Clone)]
struct Theirs {
    at: String,
    id: Id,
    text: Vec<u8>,
}
/// `ours`: what the change was to leave there.
fn puts(files: &Disk, at: &str, ours: &str, what: Puts) -> Vec<Theirs> {
    let text = if what == Puts::Other || ours == "-" { "theirs" } else { ours };
    if let Some(is) = files.thing(at).filter(|is| what != Puts::Same || is.kind != Kind::File) {
        assert!(is.kind == Kind::File, "{at}");
        files.delete(at);
    }
    let mut all = vec![at.to_string()];
    match what {
        Puts::Same => files.put(at, text),
        Puts::Anew | Puts::Other => files.put_anew(at, text),
        Puts::Name => {
            // (its folder can be gone)
            files.put(at, "");
            files.delete(at);
            files.put("/w/else", text);
            files.name("/w/else", at);
            all.push("/w/else".into());
        }
        Puts::Link => {
            files.put("/w/else", text);
            files.link(at, "/w/else");
            all.push("/w/else".into());
        }
        Puts::LinkAbove => {
            files.put_anew(at, text);
            let (folder, name) = at.rsplit_once('/').unwrap();
            files.rename(folder, "/w/elsewhere");
            files.link(folder, "/w/elsewhere");
            all = vec![format!("/w/elsewhere/{name}")];
        }
    }
    let of = |at: String| {
        let is = files.thing(&at).unwrap();
        Theirs { id: is.id, text: if is.kind == Kind::Link { vec![] } else { files.get(&at).unwrap() }, at }
    };
    all.into_iter().map(of).collect()
}

/// What ends the change in its middle.
#[derive(Debug, Clone, Copy)]
enum Stops {
    /// The core is killed after so many changes of the disk.
    Killed(usize),
    /// This part is done, and the store refuses its answer.
    Refused(usize),
}
struct Case {
    is_undo: bool,
    stops: Stops,
    place: usize,
    puts: Puts,
    /// At this call of the disk on the way back. `None`: before that.
    at_call: Option<usize>,
}
#[derive(Debug, PartialEq, Clone, Copy)]
enum Was {
    /// Nothing stopped the change: there are no more cases.
    NotStopped,
    /// The way back was over before.
    NotPut,
    Put,
}
fn is_right(case: &Case) -> Was {
    let &Case { is_undo, stops, place, puts: what, at_call } = case;
    let mut desk = Desk::new();
    let mut user = desk.window();
    let files = desk.there.0.borrow().files.clone();
    BEFORE.iter().for_each(|(path, text)| super::puts(&desk, path, text));
    if is_undo {
        runs(&mut desk, &mut user, CHANGE).unwrap();
        let id = last(&desk);
        desk.asks(&mut user, LedgerUndo { what: one(id) });
    } else {
        desk.runs(&mut user, CHANGE);
        desk.works("Sees");
    }
    desk.works("Prepare");
    let was = PLACES.map(|(_, path, ..)| text(&desk, path));
    let from = if is_undo { "/w/to/m" } else { "/w/m" };
    let moves = files.thing(from).unwrap().id;
    match stops {
        Stops::Killed(after) => {
            let cores = desk.cores();
            files.dies(after);
            acts(&mut desk);
            if desk.cores() == cores {
                return Was::NotStopped;
            }
        }
        Stops::Refused(part) => {
            (0..part).for_each(|_| desk.works("Act("));
            let world = desk.there.clone();
            files.at_call(0, move |_| world.0.borrow_mut().trouble = Some(Refusal::new(ErrorCode::DiskFull, "The disk is full.")));
            desk.works("Act(");
            desk.there.0.borrow_mut().trouble = None;
        }
    }
    files.is_well();

    // So many parts have begun, and all but the last of these are done.
    let Stands::UnderWay { came, .. } = changes(&desk).pop().unwrap().1.stands else { panic!("it is in its middle") };
    let begun = came.len();
    assert!((0..).zip(&came).all(|(n, (part, came))| n == *part && (*came == Came::Begun) == (n as usize + 1 == begun)), "{came:?}");
    let (part, at, before, after) = PLACES[place];
    // (an undo begins with the last part)
    let (part, ours) = if is_undo { (PARTS - 1 - part, before) } else { (part, after) };
    let (theirs, has_put) = (Rc::new(RefCell::new(vec![])), Rc::new(Cell::new(false)));
    let puts_it = {
        let (theirs, has_put, at, ours) = (theirs.clone(), has_put.clone(), at.to_string(), ours.to_string());
        move |disk: &Disk| {
            has_put.set(true);
            *theirs.borrow_mut() = puts(disk, &at, &ours, what);
        }
    };
    match at_call {
        None => puts_it(&files),
        Some(call) => files.at_call(call, puts_it),
    }
    rests(&mut desk);
    if !has_put.get() {
        return Was::NotPut;
    }

    let (rows, all) = (changes(&desk), files.all());
    let open: Vec<_> = rows.iter().filter_map(|(_, row)| if let Stands::UnderWay { came, left, .. } = &row.stands { Some((came, left, row.kept.clone().unwrap())) } else { None }).collect();
    let context = || format!("undo {is_undo}, {stops:?}, {begun} have begun, {what:?} at {at} of part {part}, call {at_call:?}\n{:?}\n{:?}\n{:#?}", theirs.borrow(), open, files.tree("/w"));
    // What the change can't tell from its own: the very text that it was to write, at the one place that it had begun with, or into the very
    // file that it had written. And a line is known by its text.
    let is_line = at == "/w/n";
    let is_as_ours = |of: &Theirs| of.at == at && of.text == ours.as_bytes() && (part + 1 == begun || part < begun && (what == Puts::Same || is_line));
    for of in theirs.borrow().iter() {
        let mut there = all.iter().filter(|(_, is, text)| is.id == of.id && (is.kind == Kind::Link || *text == of.text)).map(|(at, ..)| at.to_string_lossy().into_owned());
        // (what is moved in the very last moment is kept, and named)
        let is_named =
            |there: &String| open.iter().any(|(came, _, kept)| there.contains(kept.as_str()) || came.values().any(|came| matches!(came, Came::Astray(put) if put.at.path().ends_with(&there[1..]))));
        // (it goes with the folder that they have put it into)
        let has_moved = |there: &str| [&of.at, there].iter().all(|at| at.ends_with("/m/z"));
        let is_there = there.any(|there| there == of.at || has_moved(&there) || is_named(&there));
        assert!(is_there || is_as_ours(of), "something of theirs is gone: {}", context());
    }
    // All else is as it was before, whatever they did there.
    for ((n, path, ..), was) in PLACES.iter().zip(&was) {
        let is_near = path.rsplit_once('/').unwrap().0 == at.rsplit_once('/').unwrap().0 && what == Puts::LinkAbove;
        if *n != PLACES[place].0 && !is_near {
            assert_eq!(&text(&desk, path), was, "{path}: {}", context());
        }
    }
    assert!(open.len() <= 1 && open.iter().all(|(_, left, _)| left.iter().all(|it| it.part as usize == part || what == Puts::LinkAbove)), "{}", context());
    if at_call.is_none() && what != Puts::LinkAbove {
        // It is named exactly if the change had begun there, and what was there before isn't. (With a folder that was only moved goes whatever
        // is in it by now.)
        let is_back = if at.ends_with("/m/z") { files.thing(from).is_some_and(|is| is.id == moves) } else { text(&desk, at) == was[place] };
        assert_eq!(open.is_empty(), part >= begun || is_back, "{}", context());
    }
    Was::Put
}
/// How many cases there were. `calls`: every so many calls of the way back.
fn meddles(calls: Option<usize>) -> usize {
    let all: Vec<_> = [false, true].into_iter().flat_map(|is_undo| (0..PLACES.len()).flat_map(move |place| PUTS.map(|puts| (is_undo, place, puts)))).collect();
    // (nothing is above that but the folder that all is in)
    let is_one = |(_, place, puts): &(bool, usize, Puts)| *puts != Puts::LinkAbove || PLACES[*place].1.matches('/').count() > 2;
    let all: Vec<_> = all.into_iter().filter(is_one).collect();
    each(&all, |&(is_undo, place, puts)| {
        let mut count = 0;
        for (n, stops) in (0..PARTS).map(Stops::Refused).chain((0..).map(Stops::Killed)).enumerate() {
            let case = |at_call| is_right(&Case { is_undo, stops, place, puts, at_call });
            if case(None) == Was::NotStopped {
                return count;
            }
            count += 1;
            // (each begins at another one, so that all have their turn)
            for call in calls.into_iter().flat_map(|calls| (n * 7 % calls..).step_by(calls)) {
                if case(Some(call)) == Was::NotPut {
                    break;
                }
                count += 1;
            }
        }
        count
    })
}

#[test]
fn whatever_others_put_there_meanwhile_stays() {
    assert!(meddles(None) > 1000);
}
#[test]
#[ignore = "the same for long: some minutes, before a report"]
fn whatever_others_put_there_meanwhile_stays_for_long() {
    println!("{} times somebody was there", meddles(Some(13)));
}
