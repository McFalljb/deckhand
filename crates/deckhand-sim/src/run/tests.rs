//! What the people at the links are like, where a run would show it only by chance. And that the judge notices each thing in a
//! real run that isn't as it was.

use std::{cell::Cell, rc::Rc};

use deckhand_core::{limits::ANSWERS_KEPT_MAX, model::rows::Change};
use deckhand_protocol::message::Ping;

use super::*;
use crate::{plan, suite};

fn asks_for_a_row(run: &mut Run, who: usize) {
    let key = format!("k{}", run.next_request());
    run.asks(who, a_script(&format!("set {key} 1")), vec![Does::row("probe", &key, json!("1"))]);
    run.look();
}
/// One answer more than is kept comes while its reader is slow. It goes on from where the welcome says, and hears all the rest.
#[test]
fn whoever_was_told_too_much_goes_on_from_what_the_welcome_says() {
    let mut run = Run::new(false);
    run.leaves(2, false);
    run.desk.there.0.borrow_mut().small = None;
    run.comes_back(2).unwrap();
    run.people[2].reads = Reads::Nothing;
    (0..=ANSWERS_KEPT_MAX).for_each(|_| asks_for_a_row(&mut run, 2));
    assert_eq!(run.people[2].it.serial.get(), 0);
    run.leaves(2, false);
    run.comes_back(2).unwrap();
    let again = run.people[2].it.welcome.again.unwrap();
    assert_eq!((again.after.get(), again.up_to.get()), (1, 1 + ANSWERS_KEPT_MAX as u64));
    run.heals();
    run.at_rest();
}
/// One message of each link in a round, also of one that comes in the middle of it. What a link had said and nobody had read
/// goes with it.
#[test]
fn each_link_is_served_in_its_turn_and_none_that_has_ended() {
    let mut run = Run::new(false);
    let ping = ClientMessage::Ping(Ping { n: 1.into() });
    let puts = |run: &mut Run, who: usize| run.desk.puts(&run.people[who].it, &ping);
    let link = |run: &Run, who: usize| Some(run.people[who].it.link);
    [2, 1, 1, 2].into_iter().for_each(|who| puts(&mut run, who));
    assert_eq!(run.desk.serves(), link(&run, 1));
    puts(&mut run, 0);
    for who in [2, 0, 1, 2] {
        assert_eq!(run.desk.serves(), link(&run, who));
    }
    assert_eq!(run.desk.serves(), None);
    // One is lost, and one is ended by the core.
    [2, 1].into_iter().for_each(|who| puts(&mut run, who));
    assert_eq!(run.desk.serves(), link(&run, 1));
    run.leaves(2, false);
    puts(&mut run, 1);
    run.is_revoked(1).unwrap();
    assert_eq!(run.desk.serves(), None);
}

/// Alters one thing in what the world saw, if there is such a thing in it.
type Alters = fn(&mut Vec<Saw>) -> Option<()>;
pub type Lie = Box<dyn FnMut(&mut Vec<Saw>)>;

/// Each pinned run once more, and the first thing of a kind in it is told otherwise. Each run in which there is one breaks a rule,
/// and at least one of them breaks this.
/// (Three runs in which it is told are enough: most of the time is that of all the others.)
fn is_noticed(rule: &str, alters: Alters) {
    let mut broken = BTreeMap::<String, usize>::new();
    for (named, steps) in suite::pins() {
        if broken.get(rule) == Some(&3) {
            break;
        }
        let was_told = Rc::new(Cell::new(false));
        let tells = was_told.clone();
        let run = || {
            let mut run = Run::new(false);
            run.lie = Some(Box::new(move |saw| tells.set(tells.get() || alters(saw).is_some())));
            run
        };
        match plan::runs_with(run, &steps.unwrap(), |_| ()) {
            Ok(_) => assert!(!was_told.get(), "nobody noticed in {named}"),
            Err(broke) => *broken.entry(broke.what.0).or_default() += 1,
        }
    }
    assert!(broken.contains_key(rule), "for {rule}: {broken:#?}");
}
fn changes(saw: &mut [Saw]) -> impl Iterator<Item = &mut Vec<Change>> {
    saw.iter_mut().filter_map(|it| if let Saw::Commit { changes, stored: true, .. } = it { Some(changes) } else { None })
}
/// The first commit with a row that only one request writes.
fn with_a_row(saw: &mut [Saw]) -> Option<&mut Vec<Change>> {
    changes(saw).find(|all| all.iter().any(|it| it.table == "probe" && it.key.starts_with("\"k") && it.row.is_some()))
}
/// The first change of a record of which this is right.
fn a_record(saw: &mut [Saw], which: fn(Option<&str>) -> bool) -> Option<(&mut Vec<Change>, usize)> {
    changes(saw).find_map(|all| {
        let at = all.iter().position(|it| it.table == "requests" && which(it.row.as_deref()))?;
        Some((all, at))
    })
}
fn is_done(row: Option<&str>) -> bool {
    row.is_some_and(|row| row.contains(r#""end":"ok""#))
}
fn runs(row: Option<&str>) -> bool {
    row.is_some_and(|row| row.contains("Running"))
}
#[test]
fn a_record_that_wasnt_stored_is_noticed() {
    is_noticed("the store knows that it runs before anything of it acts", |saw| {
        let (all, at) = a_record(saw, runs)?;
        all.remove(at);
        Some(())
    });
    is_noticed("a row is stored with what became of its request", |saw| {
        with_a_row(saw)?.retain(|it| it.table != "requests");
        Some(())
    });
}
#[test]
fn a_record_that_went_for_no_reason_is_noticed() {
    is_noticed("a record stays until its client has the end, or an hour is over, or it is one of too many", |saw| {
        let (all, at) = a_record(saw, is_done)?;
        let gone = Change { row: None, ..all[at].clone() };
        saw.insert(1, Saw::Commit { when: 0, changes: vec![gone], stored: true });
        Some(())
    });
}
#[test]
fn a_mark_that_is_too_high_is_noticed() {
    is_noticed("a mark is the highest of those that went", |saw| {
        let row = changes(saw).flatten().find(|it| it.table == "let_go").and_then(|it| it.row.as_mut())?;
        let up_to = serde_json::from_str::<Value>(row).unwrap()["up_to"].as_u64().unwrap();
        *row = json!({ "up_to": up_to + 1 }).to_string();
        Some(())
    });
}
#[test]
fn another_end_is_noticed() {
    is_noticed("a refusal has a reason", |saw| {
        let (all, at) = a_record(saw, is_done)?;
        let row = all[at].row.as_mut().unwrap();
        let mut record = serde_json::from_str::<Value>(row).unwrap();
        record["end"] = json!({ "Over": Final::from(Refusal::new(ErrorCode::TooLarge, "No.")) });
        *row = record.to_string();
        Some(())
    });
    is_noticed("what is said of its end is what is known of it", |saw| {
        let said = saw.iter_mut().find_map(|it| {
            if let Saw::Said(_, message) = it
                && let CoreMessage::Finished(it) = &mut **message
            {
                Some(it)
            } else {
                None
            }
        })?;
        said.answer = Refusal::new(ErrorCode::TooLarge, "No.").into();
        Some(())
    });
}
#[test]
fn what_leaves_twice_is_noticed() {
    is_noticed("whatever acts leaves once", |saw| {
        let at = saw.iter().position(|it| matches!(it, Saw::Left(left) if left.effect == Effect::Acts))?;
        let Saw::Left(left) = &saw[at] else { unreachable!() };
        let again = Left { at: At::Client(0), ..(**left).clone() };
        saw.insert(at + 1, Saw::Left(Box::new(again)));
        Some(())
    });
}
#[test]
fn an_epoch_that_isnt_the_same_is_noticed() {
    is_noticed("the epoch is new if the store may lack something, and only then", |saw| {
        let row = changes(saw).flatten().find(|it| it.table == "store").and_then(|it| it.row.as_mut())?;
        let mut store = serde_json::from_str::<Value>(row).unwrap();
        store["epoch"] = json!("0000000000005eed");
        *row = store.to_string();
        Some(())
    });
}
