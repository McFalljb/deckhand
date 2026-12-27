//! Whatever happens in the middle of an act: **nothing is lost, and what the act says is true.** [`judge`] says whether it is so:
//!
//! - What the act didn't name is where it was, or where others put it, with its bytes and its permissions.
//! - What it named is in one place, and that is the one that the answer says.
//! - It takes away only the names that it was given, and only what was seen there.
//! - If nobody was in its way, it is done or all is as it was: then nothing is `left`.
//! - What is done is what was asked for: there, whole, with its permissions, and nowhere else. Nothing else is new.
//! - If the core is killed, nobody hears an answer. Then all is still there, under a name that nobody hides, and what isn't whole
//!   doesn't look as if it were.
//!
//! In the middle others work on it, right before any call to the disk; its job is cancelled; the disk is full or breaks at any call;
//! and the core is killed between any two of its changes. Others use names that they know, and ways in a folder that was moved.

mod judge;

use self::judge::{Case, World};
use super::*;

/// Histories, on each of the threads.
const HISTORIES: u32 = 50;

fn history(all: &History, reached: &mut Reached) -> Result<(), TestCaseError> {
    let disk = Disk::default();
    all.ignores_case.inspect(|respells| disk.ignores_case(*respells));
    all.systems_trash.inspect(|says| disk.has_the_systems_trash(*says));
    let world = {
        let ignores_case = all.ignores_case.is_some();
        move |disk: &Disk| World::of(disk, ignores_case)
    };
    let on_disk = || Box::new(disk.files()) as Box<dyn Files>;
    let mut side = Side::new("/".as_ref(), &on_disk);
    for (at, text) in [("/w/a/a", "one"), ("/w/b", "two"), (SIGN_IN, "secret")] {
        disk.put(at, text);
    }
    for Does { before, looks, act, meanwhile } in &all.steps {
        before.iter().for_each(|other| as_done(&disk, other).iter().for_each(|other| on_made(&disk, other)));
        side.looks(looks);
        let (named, mut to, was, instead_of) = (side.named(act), side.to(act), world(&disk), instead_of(&disk, act));
        let (others, came) = (std::rc::Rc::new(std::cell::RefCell::new(vec![])), std::rc::Rc::new(std::cell::Cell::new(0)));
        for (after, what) in meanwhile {
            match what.clone() {
                Meanwhile::Does(ref other) | Meanwhile::AtCall(ref other) => {
                    let (others, came, other) = (others.clone(), came.clone(), other.clone());
                    let does = move |disk: &Disk| {
                        came.set(came.get() + 1);
                        let before = world(disk);
                        let Some(other) = as_done(disk, &other) else { return };
                        on_made(disk, &other);
                        // (whatever comes right before one call is one thing: the act can't look in between)
                        let (call, mut others) = (disk.calls(), others.borrow_mut());
                        match others.last_mut() {
                            Some((at, (_, after))) if *at == call => *after = world(disk),
                            _ => others.push((call, (before, world(disk)))),
                        }
                    };
                    if matches!(what, Meanwhile::Does(_)) { disk.meanwhile(*after, does) } else { disk.at_call(*after, does) }
                }
                Meanwhile::Stops => disk.steps().stops(*after),
                Meanwhile::Dies => disk.steps().dies(*after),
                Meanwhile::Fails(times) => disk.fails(*after, times),
                Meanwhile::DiesAnywhere => disk.dies(*after),
            }
        }
        let mut said = side.act(act, &instead_of);
        let mut act = act.clone();
        if let Act::Save(at, ..) = &mut act {
            // (alone of all acts it follows the links on the way)
            *at = disk.real(&at).unwrap_or(std::mem::take(at));
            to = Some(at.clone());
            said.iter_mut().flat_map(|said| &mut said.there).for_each(|(path, _)| path.clone_from(at));
        }
        let (all_stopped, broke) = (disk.steps().all_happened(), !disk.is_well());
        let all_came = came.get() == meanwhile.iter().filter(|(_, what)| matches!(what, Meanwhile::Does(_) | Meanwhile::AtCall(_))).count();
        disk.steps().forget();
        disk.has_room(None);

        for (_, what) in meanwhile {
            let happened = match what {
                Meanwhile::Fails(_) | Meanwhile::DiesAnywhere => broke,
                Meanwhile::Does(_) | Meanwhile::AtCall(_) => all_came,
                Meanwhile::Stops | Meanwhile::Dies => all_stopped,
            };
            if happened {
                note(reached, name(what));
                if let Meanwhile::Does(other) | Meanwhile::AtCall(other) = what {
                    note(reached, name(other));
                }
            }
        }
        if let Some(said) = &said {
            note(reached, format!("{} {}", name(&act), if said.is_done { "done" } else { "not" }));
            said.whys.iter().for_each(|why| note(reached, name(why)));
        }
        let only_killed = meanwhile.iter().all(|(_, what)| matches!(what, Meanwhile::Dies | Meanwhile::DiesAnywhere));
        let case = Case { act: &act, named, to, said, was, others: others.take().into_iter().map(|(_, it)| it).collect(), now: world(&disk), broke, only_killed };
        case.check(reached).map_err(|why| TestCaseError::fail(format!("{why}\nafter {act:?}, which says {:?}", case.said.as_ref().map(|said| &said.text))))?;
        super::same::sweep(&disk);
    }
    Ok(())
}

const ACTS: [&str; 9] = ["Folder", "Folders", "Filled", "File", "Link", "Move", "Copy", "Trash", "BringBack"];
const OTHERS: [&str; 15] = ["Put", "Edit", "PutAnew", "Folder", "Link", "Name", "Pipe", "Socket", "Rename", "Delete", "Mode", "Mount", "Room", "Within", "WithinAnew"];

#[test]
fn nothing_is_lost_and_the_answer_is_true_whatever_happens() {
    many(Some(HISTORIES));
}
#[test]
#[ignore = "the same for long: others each time, a minute"]
fn nothing_is_lost_for_long() {
    many(None);
}
fn many(histories: Option<u32>) {
    let acts = ACTS.iter().chain(&["Remove", "Save"]).flat_map(|act| ["done", "not"].map(|how| format!("{act} {how}")));
    let came = ["something went", "something has another place", "killed with something half done", "made what was asked for", "copied"];
    let wanted: Vec<_> = acts.chain(OTHERS.iter().chain(&["AtCall", "Stops", "Fails", "DiesAnywhere"]).chain(&came).map(|what| (*what).into())).collect();
    let reached = random(true, histories, &wanted, history);
    println!("{reached:#?}");
    all_reached(&reached, wanted);
}

/// Each act on small things, and each of what can happen, at some of the places where it can: one thing at a time, so that whatever
/// goes wrong has one reason.
#[test]
fn each_thing_that_can_happen_at_each_place_does_no_harm() {
    each_thing_that_can_happen(9);
}
#[test]
#[ignore = "the same for long: at every place"]
fn each_thing_that_can_happen_at_every_single_place_does_no_harm() {
    each_thing_that_can_happen(1);
}
/// At one place in so many, others from one thing to the next.
fn each_thing_that_can_happen(every: usize) {
    let new = || PathBuf::from("/w/c");
    // (three pieces, only where it is asked for: it takes long)
    let large = "0123456789abcdef".repeat(150_000);
    let tree = |looks: &str| -> Vec<Other> {
        let small = ["/w/a/b", "/w/a/d"].map(|at| Other::Folder(at.into())).into_iter().chain([
            put("/w/a/b/c", "two"),
            put("/w/a/b/d", "three"),
            Other::Link("/w/a/c".into(), "a".into()),
            Other::Mode("/w/a/b".into(), 0o500),
            Other::Name("/w/a/a".into(), "/w/a/n".into()),
            Other::Folder("/w/z".into()),
            put("/w/z/c", "theirs"),
        ]);
        small.chain((looks == LARGE).then(|| put(LARGE, &large))).collect()
    };
    // (whoever can't do something doesn't do it. All of this can be done)
    let disk = Disk::default();
    disk.put("/w/a/a", "one");
    tree(LARGE).iter().for_each(|other| on_made(&disk, &as_done(&disk, other).expect("it can be done")));
    let acts = [
        ("/w/a", Act::List("/w".into(), 100, 9)),
        ("/w/a", Act::Folder("/w/a/x".into(), 0o777)),
        ("/w/a", Act::Folder("/w/new/a".into(), 0o777)),
        ("/w/a", Act::Folders("/w/new/er/a".into())),
        ("/w/a", Act::Filled("/w/a/x".into(), 0o777, vec![("a".into(), "one".into()), ("b/c".into(), "two".into())])),
        ("/w/a", Act::File("/w/a/x".into(), "one".into(), 0o600)),
        ("/w/a", Act::Link("/w/a/x".into(), "/w/a")),
        ("/w/a", Act::Move(None, new())),
        ("/w/b", Act::Move(None, "/w/a/x".into())),
        ("/w/a/a", Act::Move(None, new())),
        ("/w/a", Act::Move(None, "/w/A".into())),
        ("/w/a/a", Act::Move(None, "/w/a/A".into())),
        ("/w/a", Act::Copy(None, new(), None)),
        ("/w/a/a", Act::Copy(None, "/w/a/x".into(), None)),
        (LARGE, Act::Copy(None, new(), None)),
        ("/w/a", Act::Trash(None)),
        ("/w/a/a", Act::Trash(None)),
        ("/w/a", Act::BringBack(None)),
        ("/w/a/a", Act::BringBack(None)),
        ("/w/a", Act::Remove(None, true)),
        ("/w/a/b", Act::Remove(None, true)),
        ("/w/a/a", Act::Remove(None, true)),
        ("/w/a/d", Act::Remove(None, true)),
        ("/w/a", Act::Remove(None, false)),
    ];
    let rename = |from: &str, to: &str| Other::Rename(from.into(), to.into());
    let all_others = [
        put("/w/c", "theirs"),
        Other::Folder(new()),
        put("/w/a/x", "theirs"),
        Other::Edit("/w/b".into()),
        Other::PutAnew("/w/b".into(), "two".into()),
        Other::Edit("/w/a/a".into()),
        Other::PutAnew("/w/a/a".into(), "one".into()),
        Other::PutAnew("/w/c".into(), "theirs".into()),
        Other::PutAnew("/w/a/x".into(), "theirs".into()),
        put("/w/a/e", "theirs"),
        put("/w/a/b/e", "theirs"),
        put("/w/a/d/e", "theirs"),
        Other::Name("/w/a/a".into(), "/w/e".into()),
        rename("/w/a", "/home/ada/a"),
        rename("/w/a", "/w/b"),
        rename("/w/b", "/w/a"),
        rename("/w/b", "/w/a/a"),
        rename("/w/a/b", "/w/a/d"),
        rename("/w/z", "/w/a"),
        rename("/w/z", "/w/a/b"),
        rename("/w/z", "/w/a/d"),
        rename("/w", "/home/ada/w"),
        rename("/w/c", "/w/e"),
        rename("/w/a/x", "/w/e"),
        Other::Delete("/w/a".into()),
        Other::Delete("/w/b".into()),
        Other::Delete("/w/a/a".into()),
        Other::Delete("/w/c".into()),
        Other::Mode("/w/a".into(), 0),
        Other::Mode("/w".into(), 0o500),
        Other::Mode("/w".into(), 0),
        Other::Mount("/w/a/d".into()),
        Other::Room(0),
        Other::Room(4),
        Other::Room(1 << 20),
        Other::Within("x".into()),
        Other::Within("a".into()),
        Other::Within("b/x".into()),
        Other::WithinAnew("a".into()),
        Other::WithinAnew("c".into()),
        Other::WithinAnew("b/c".into()),
    ];
    let in_trash = [
        Other::Edit(TRASH[0].into()),
        Other::PutAnew(TRASH[0].into(), "theirs".into()),
        Other::PutAnew("/home/ada/.local/share/Trash/files/a".into(), "theirs".into()),
        Other::Delete(TRASH[0].into()),
        Other::Name(TRASH[0].into(), "/w/e".into()),
        rename(TRASH[0], "/w/e"),
        rename(TRASH[2], "/w/e"),
        rename(TRASH[3], "/w/e"),
        Other::Mode(TRASH[2].into(), 0),
        Other::Mode(TRASH[3].into(), 0),
    ];
    let ends = [Meanwhile::Stops, Meanwhile::Fails(1), Meanwhile::Fails(usize::MAX), Meanwhile::DiesAnywhere];
    let happens = |looks: &str, act: &Act| -> Vec<Meanwhile> {
        // (a call reads up to 1 MB of the large one, so here others only come between its steps)
        let others = match act {
            _ if looks == LARGE => return [Other::Edit(LARGE.into()), put(LARGE, "theirs"), Other::Room(1 << 20)].map(Meanwhile::Does).into_iter().chain(ends.clone()).collect(),
            Act::Trash(_) | Act::BringBack(_) => all_others.iter().chain(&in_trash).cloned().collect::<Vec<_>>(),
            _ => all_others.to_vec(),
        };
        others.into_iter().map(Meanwhile::AtCall).chain(ends.clone()).collect()
    };
    // (whether names are the same in another case, and what the system's own Trash says, where it makes a difference)
    let worlds = |act: &Act| match act {
        Act::Move(_, to) if to.ends_with("A") => vec![(None, None), (Some(true), None), (Some(false), None)],
        Act::Trash(_) | Act::BringBack(_) => vec![(None, None), (None, Some(true)), (None, Some(false))],
        _ => vec![(None, None)],
    };
    let all: Vec<_> =
        acts.iter().flat_map(|act| happens(act.0, &act.1).into_iter().flat_map(move |what| worlds(&act.1).into_iter().map(move |world| (act, what.clone(), world)))).enumerate().collect();
    let wrong = Wrong::default();
    let reached = each(&all, |(nth, ((looks, act), what, (ignores_case, systems_trash))), reached| {
        // (seldom does it matter where another disk comes)
        let every = if matches!(what, Meanwhile::AtCall(Other::Mount(_))) { 1 } else { every };
        for after in (nth % every..).step_by(every) {
            let does = |before, act, meanwhile| Does { before, looks: looks.into(), act, meanwhile };
            let meanwhile = vec![(after, what.clone())];
            let steps = match act {
                Act::BringBack(_) => vec![does(tree(looks), Act::Trash(None), vec![]), does(vec![], act.clone(), meanwhile)],
                _ => vec![does(tree(looks), act.clone(), meanwhile)],
            };
            let was = reached.get(&name(what)).copied();
            let done = history(&History { ignores_case: *ignores_case, systems_trash: *systems_trash, steps }, reached);
            if let Err(why) = done {
                wrong.note(format!("{} {looks}: {what:?}", name(act)), format!("at {after}, case {ignores_case:?}, trash {systems_trash:?}: {why}"));
            }
            // (also if it is wrong: one that always is would go on for ever)
            if reached.get(&name(what)).copied() == was {
                break;
            }
        }
    });
    wrong.is_nothing();
    all_reached(&reached, WHYS.iter().map(|why| name(why)).chain(LEFT.map(String::from)));
}
fn put(at: &str, text: &str) -> Other {
    Other::Put(at.into(), text.into())
}

/// Somebody puts something into what is being made, and it can't get its name: then it goes again, and theirs stays. Or it gets its
/// name, and somebody takes all of it away.
#[test]
fn what_others_put_into_what_is_being_made_stays() {
    let acts = [Act::Filled("/w/c".into(), 0o777, vec![("a".into(), "one".into()), ("b/c".into(), "two".into())]), Act::Copy(None, "/w/c".into(), None)];
    let within = [Other::Within("x".into()), Other::WithinAnew("a".into()), Other::Within("b/x".into())];
    let all: Vec<_> = acts.iter().flat_map(|act| within.iter().map(move |other| (act, other))).collect();
    let wrong = Wrong::default();
    let reached = each(&all, |(act, other), reached| {
        let then = |at| [(at, put("/w/c", "theirs"))].into_iter().chain((at + at % 4..40).step_by(4).map(|after| (after, Other::Delete("/w/c".into()))));
        for (at, (after, then)) in (0..60).flat_map(|at| then(at).map(move |then| (at, then))) {
            let meanwhile = vec![(at, Meanwhile::AtCall((*other).clone())), (after, Meanwhile::AtCall(then.clone()))];
            let steps = vec![Does { before: vec![put("/w/a/b/c", "two")], looks: "/w/a".into(), act: (*act).clone(), meanwhile }];
            if let Err(why) = history(&History { ignores_case: None, systems_trash: None, steps }, reached) {
                wrong.note(format!("{}: {other:?}, {}", name(act), name(&then)), format!("at {at} and {after}: {why}"));
            }
        }
    });
    wrong.is_nothing();
    all_reached(&reached, ["AtCall", "Taken", LEFT[1]].map(String::from));
}

/// A copy has its name, somebody takes it away at once, and then the disk doesn't say what is there any more.
#[test]
fn what_nobody_can_look_at_isnt_called_gone() {
    let (mut reached, away) = (Reached::new(), Other::Rename("/w/c".into(), "/w/z".into()));
    for (at, after) in (0..24).flat_map(|at| (at..at + 6).map(move |after| (at, after))) {
        let meanwhile = vec![(at, Meanwhile::AtCall(away.clone())), (after, Meanwhile::Fails(2))];
        let steps = vec![Does { before: vec![], looks: "/w/b".into(), act: Act::Copy(None, "/w/c".into(), None), meanwhile }];
        history(&History { ignores_case: None, systems_trash: None, steps }, &mut reached).unwrap_or_else(|why| panic!("at {at} and {after}: {why}"));
    }
    all_reached(&reached, ["Fails", "left: nobody can say"].map(String::from));
}

/// Of three folders the first is there, and somebody gives it another name before the next one is. Nobody can say where it is then.
#[test]
fn a_folder_that_somebody_took_isnt_hidden() {
    let mut reached = Reached::new();
    for at in 0..24 {
        let meanwhile = vec![(at, Meanwhile::AtCall(Other::Rename("/w/new".into(), "/w/A".into())))];
        let steps = vec![Does { before: vec![], looks: "/w/new".into(), act: Act::Folders("/w/new/er/a".into()), meanwhile }];
        history(&History { ignores_case: None, systems_trash: None, steps }, &mut reached).unwrap_or_else(|why| panic!("at {at}: {why}"));
    }
    all_reached(&reached, ["AtCall".to_string()]);
}

/// A user can have the Trash elsewhere, by a link: then what goes there is where that leads. So is what is made for it, also if nothing
/// goes there in the end.
#[test]
fn a_trash_that_is_a_link_is_where_it_leads() {
    let folder = |at: &str| Other::Folder(at.into());
    let elsewhere = vec![folder("/w/z"), folder("/home/ada/.local"), folder("/home/ada/.local/share"), Other::Link(TRASH[4].into(), "/w/z".into())];
    let mut reached = Reached::new();
    for meanwhile in [vec![], vec![(0, Meanwhile::AtCall(Other::Delete("/w/b".into())))]] {
        let steps = vec![Does { before: elsewhere.clone(), looks: "/w/b".into(), act: Act::Trash(None), meanwhile }];
        history(&History { ignores_case: None, systems_trash: None, steps }, &mut reached).unwrap();
    }
    all_reached(&reached, ["Trash done", "Trash not"].map(String::from));
}

/// Something that didn't happen, and an answer that says that it did.
#[test]
fn an_answer_that_isnt_so_is_found_out() {
    let on = |before: &[Other], looks: &str, act: Act, happens: &dyn Fn(&Disk), says: &dyn Fn(&Disk) -> Said| {
        let disk = Disk::default();
        before.iter().for_each(|other| on_made(&disk, other));
        let on_disk = || Box::new(disk.files()) as Box<dyn Files>;
        let mut side = Side::new("/".as_ref(), &on_disk);
        side.looks(looks.as_ref());
        let (named, to, was) = (side.named(&act), side.to(&act), World::of(&disk, false));
        happens(&disk);
        let case = Case { act: &act, named, to, said: Some(says(&disk)), was, others: vec![], now: World::of(&disk, false), broke: false, only_killed: false };
        case.check(&mut Reached::new())
    };
    let is_at = |path: &'static str| move |disk: &Disk| Said::done("done".into(), &[&item(disk, path)]);
    let nothing = |_: &Disk| ();
    let a = || put("/w/a", "one");
    // it moved nothing
    for (said, to) in [("/w/a", "/w/c"), ("/w/a", "/w/a/c")] {
        assert!(on(&[a()], "/w/a", Act::Move(None, to.into()), &nothing, &is_at(said)).is_err());
    }
    // it saved nothing, or something else
    for text in ["one", ""] {
        let saves = |disk: &Disk| disk.put_anew("/w/a", text);
        assert!(on(&[a()], "/w/a", Act::Save("/w/a".into(), "two".into(), Some(true)), &saves, &is_at("/w/a")).is_err());
    }
    // it made nothing, and something is there
    assert!(on(&[a()], "/w/a", Act::File("/w/a".into(), "one".into(), 0o644), &nothing, &is_at("/w/a")).is_err());
    assert!(on(&[Other::Folder("/w/a".into())], "/w/a", Act::Folder("/w/a".into(), 0o755), &nothing, &is_at("/w/a")).is_err());
    // it took away a name of the file that wasn't on the list, too
    let names = [put("/w/a/a", "one"), Other::Name("/w/a/a".into(), "/w/e".into())];
    let removed = |_: &Disk| Said { is_done: true, ..Said::default() };
    let removes = |all: &'static [&str]| move |disk: &Disk| all.iter().for_each(|at| disk.delete(at));
    assert!(on(&names, "/w/a", Act::Remove(None, true), &removes(&["/w/a", "/w/e"]), &removed).is_err());
    assert!(on(&names, "/w/a", Act::Remove(None, true), &removes(&["/w/a/a"]), &removed).is_err(), "its folder is there");
    on(&names, "/w/a", Act::Remove(None, true), &removes(&["/w/a"]), &removed).unwrap();
    // and what a file is then isn't what was said
    let moves = |disk: &Disk| disk.rename("/w/a", "/w/c");
    for lie in [|is: &mut Thing| is.names = 2, |is: &mut Thing| is.mode = 0o600, |is: &mut Thing| is.size = 4, |is: &mut Thing| is.id.ino += 1] {
        let says = |disk: &Disk| {
            let mut it = item(disk, "/w/c");
            lie(&mut it.is);
            Said::done("done".into(), &[&it])
        };
        assert!(on(&[a()], "/w/a", Act::Move(None, "/w/c".into()), &moves, &says).is_err());
    }
    on(&[a()], "/w/a", Act::Move(None, "/w/c".into()), &moves, &is_at("/w/c")).unwrap();
}

/// All that is wrong, by what was done and what happened, and how the first of them came.
#[derive(Default)]
struct Wrong(std::sync::Mutex<std::collections::BTreeMap<String, String>>);
impl Wrong {
    fn note(&self, what: String, how: String) {
        self.0.lock().unwrap().entry(what).or_insert(how);
    }
    fn is_nothing(&self) {
        let wrong = self.0.lock().unwrap();
        assert!(wrong.is_empty(), "{} are wrong: {}", wrong.len(), wrong.iter().map(|(what, how)| format!("{what}\n  {how}")).collect::<Vec<_>>().join("\n\n"));
    }
}

/// All that an act can say, but for what only this machine's disk has.
const WHYS: [Hitch; 10] =
    [Hitch::NotEmpty, Hitch::Missing, Hitch::Changed, Hitch::Taken, Hitch::NoFolder, Hitch::OtherDisk, Hitch::NoAccess, Hitch::Full, Hitch::Stopped, Hitch::Failed(deckhand_files::acts::Errno::IO)];
const LARGE: &str = "/w/large";
const LEFT: [&str; 2] = ["left: what it was about", "left: what it made"];
