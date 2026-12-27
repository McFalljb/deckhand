//! Histories of a core that shows this and that, restarts, or gives its place to another one, and of a window that looks now and
//! then. **After each step the window holds what the core shows, and whoever only followed the steps does, too.**

use std::cell::Cell;

use deckhand_protocol::{
    id::{AskId, RequestId},
    view::ViewName,
};
use proptest::{prelude::*, test_runner::TestRunner};
use serde_json::{Value, json};

use super::*;

pub(crate) fn views(value: Value) -> Views {
    serde_json::from_value(value).unwrap()
}
pub(crate) fn core(epoch: u64, store: u64) -> CoreIs {
    let core = json!({ "machine": "0123456789abcdef", "name": "x", "epoch": epoch.to_string(), "os": "x", "arch": "x", "managed": false });
    let welcome = json!({ "protocol": 2, "core": core, "store_epoch": format!("{store:016x}"), "caller": { "kind": "user_here" }, "commands": [] });
    CoreIs::from(&serde_json::from_value::<Welcome>(welcome).unwrap())
}
fn session(id: u8, title: u8) -> (String, Value) {
    let id = format!("ses_{id}");
    (
        id.clone(),
        json!({ "session": id, "title": format!("{title}"), "mark": "quiet", "unseen": false, "placement": "host", "missing": false, "hidden": false, "tabs": [], "created": 1, "unsent_comments": 0 }),
    )
}
fn recoverable(count: usize) -> Value {
    let row = |n| (format!("r{n}"), json!({ "path": format!("/{n}"), "rev": 1, "at": 1, "bytes": 1, "diverged": false, "missing": false, "drawn": false }));
    Value::Object((0..count).map(row).collect())
}
fn panes(ids: &[u8]) -> Value {
    let leaf = |id: &u8| json!({ "kind": "pane", "pane": format!("pane_{id}"), "tabs": [] });
    Value::Object(ids.iter().map(|id| (format!("ses_{id}"), json!({ "main": { "nodes": [leaf(id)], "focused": format!("pane_{id}") } }))).collect())
}

#[derive(Debug, Clone)]
enum Does {
    /// The session with this id has this title from now on, or is gone.
    Session(u8, Option<u8>),
    Focus(u8),
    /// A lost link: all views come again, whatever moved.
    Whole,
    Restart,
    AnotherStore,
    Looks,
}
fn does() -> impl Strategy<Value = Does> {
    prop_oneof![
        6 => (1..5u8, proptest::option::weighted(0.7, 0..3u8)).prop_map(|(id, title)| Does::Session(id, title)),
        2 => (0..3u8).prop_map(Does::Focus),
        1 => Just(Does::Whole),
        1 => Just(Does::Restart),
        1 => Just(Does::AnotherStore),
        3 => Just(Does::Looks),
    ]
}

#[test]
fn whoever_follows_the_steps_has_what_the_core_shows() {
    plays(32);
}
#[test]
#[ignore = "the same for long: many more histories"]
fn whoever_follows_many_more_steps_does_too() {
    plays(4096);
}
fn plays(cases: u32) {
    let (parts, wholes, nothings, many) = (Cell::new(0), Cell::new(0), Cell::new(0), Cell::new(0));
    TestRunner::new(ProptestConfig { failure_persistence: None, ..ProptestConfig::with_cases(cases) })
        .run(&proptest::collection::vec(does(), 1..40), |history| {
            let (mut shown, mut follows, mut live) = (Shown::default(), Replica::default(), Live::default());
            let (mut sessions, mut focus, mut epoch, mut store) = (std::collections::BTreeMap::new(), 0, 1, 1);
            let (mut now, mut rev, mut came) = (views(json!({})), 0, 0);
            for does in history.into_iter().chain([Does::Looks]) {
                let looks = matches!(does, Does::Looks);
                let mut whole = false;
                match does {
                    Does::Session(id, title) => drop(match title {
                        Some(title) => sessions.insert(id, title),
                        None => sessions.remove(&id),
                    }),
                    Does::Focus(to) => focus = to,
                    Does::Whole => whole = true,
                    Does::Restart => (epoch, whole) = (epoch + 1, true),
                    Does::AnotherStore => (epoch, store, whole) = (1, store + 1, true),
                    Does::Looks => {}
                }
                let ids: Vec<u8> = sessions.keys().copied().collect();
                let next = views(json!({
                    "sessions": sessions.iter().map(|(id, title)| session(*id, *title)).collect::<serde_json::Map<_, _>>(), "panes": panes(&ids),
                    "desk": { "atlas_open": focus == 1, "left_tab": "sessions" },
                }));
                let moved = if now.there() == next.there() { now.diff(&next) } else { None };
                if whole || now.there() != next.there() {
                    shown.came(core(epoch, store), None);
                    came += 1;
                } else if let Some(moved) = moved {
                    shown.came(core(epoch, store), Some(moved.into()));
                    came += 1;
                }
                now = next;
                if !looks {
                    continue;
                }
                let step = shown.step(core(epoch, store), &now);
                prop_assert_eq!(shown.check(&now), Ok(()));
                many.set(many.get().max(came));
                came = 0;
                let Some(step) = step else {
                    nothings.set(nothings.get() + 1);
                    prop_assert_eq!(follows.views(), &now);
                    continue;
                };
                let at = |rev: u64| ViewRev { epoch: Serial::new(1).unwrap(), rev: Count::new(rev).unwrap() };
                rev += 1;
                match &step.moved {
                    Moved::Whole => (wholes.set(wholes.get() + 1), follows.full(ViewFull { at: at(rev), views: shown.views().clone() })).1,
                    Moved::Part(moved) => {
                        parts.set(parts.get() + 1);
                        prop_assert!(!step.anew);
                        follows.delta(ViewDelta { after: at(rev - 1).rev, at: at(rev), moved: (**moved).clone() }).unwrap();
                    }
                }
                prop_assert_eq!(follows.views(), &now);
                // of another core nothing stays, also not under the same id
                prop_assert!(!step.anew || step.gone == live && step.came == *shown.live());
                live = live.without(&step.gone);
                prop_assert!(step.came.sessions.is_disjoint(&live.sessions) && step.came.panes.is_disjoint(&live.panes));
                live.sessions.extend(&step.came.sessions);
                live.panes.extend(&step.came.panes);
                prop_assert_eq!(&live, shown.live());
            }
            Ok(())
        })
        .unwrap();
    assert!(parts.get() > 0 && wholes.get() > 0 && nothings.get() > 0 && many.get() > 1, "each happened: {parts:?} {wholes:?} {nothings:?} {many:?}");
}

#[test]
fn what_moves_ten_times_between_two_looks_is_one_step() {
    let of = |title: u8| views(json!({ "sessions": serde_json::Map::from_iter([session(1, title)]), "docs": {} }));
    let mut shown = Shown::default();
    shown.came(core(1, 1), None);
    assert!(shown.step(core(1, 1), &of(0)).is_some_and(|step| step.anew && step.moved == Moved::Whole));
    for title in 0..10 {
        shown.came(core(1, 1), of(title).diff(&of(title + 1)).map(Box::new));
    }
    let step = shown.step(core(1, 1), &of(10)).unwrap();
    assert_eq!(step, Step { anew: false, moved: Moved::Part(of(0).diff(&of(10)).unwrap().into()), came: Live::default(), gone: Live::default() });
    assert_eq!(shown.step(core(1, 1), &of(10)), None);
    // (there and back again is nothing)
    shown.came(core(1, 1), of(10).diff(&of(3)).map(Box::new));
    shown.came(core(1, 1), of(3).diff(&of(10)).map(Box::new));
    assert_eq!(shown.step(core(1, 1), &of(10)), None);
}

// A core is welcomed before its views come, and until then the session has those of the one before.
#[test]
fn another_core_shows_nothing_until_its_own_views_are_here() {
    let of = |title| views(json!({ "sessions": serde_json::Map::from_iter([session(1, title)]) }));
    let mut shown = Shown::default();
    shown.came(core(1, 1), None);
    let first = shown.step(core(1, 1), &of(1)).unwrap();
    shown.came(core(1, 1), of(1).diff(&of(2)).map(Box::new));
    assert_eq!((shown.step(core(2, 1), &of(2)), shown.core()), (None, Some(core(1, 1))));
    // (all of the one before, too, if they came just then)
    shown.came(core(1, 1), None);
    assert_eq!((shown.step(core(2, 1), &of(2)), shown.core()), (None, Some(core(1, 1))));
    shown.came(core(2, 1), None);
    let step = shown.step(core(2, 1), &of(2)).unwrap();
    assert!(step.anew && step.gone == first.came && step.came == first.came, "the same id, and not the same session: {step:?}");
}

#[test]
fn a_view_that_is_missing_is_not_one_that_is_empty() {
    let mut shown = Shown::default();
    assert!(!shown.has_views() && shown.views().there().is_empty());
    shown.came(core(1, 1), None);
    shown.step(core(1, 1), &views(json!({ "docs": {} })));
    shown.came(core(1, 1), None);
    let step = shown.step(core(1, 1), &views(json!({ "docs": {}, "sessions": {} }))).unwrap();
    assert_eq!((step.anew, step.moved, shown.views().there()), (false, Moved::Whole, vec![ViewName::Sessions, ViewName::Docs]));
}

#[test]
fn later_holds_until_there_are_more() {
    let mut shown = Shown::default();
    let there = |shown: &mut Shown, epoch, count| {
        shown.came(core(epoch, 1), None);
        shown.step(core(epoch, 1), &views(json!({ "recoverable": recoverable(count) })));
        shown.offers_recovery()
    };
    assert_eq!((there(&mut shown, 1, 0), there(&mut shown, 1, 3)), (None, Some(3)));
    shown.recovery_later();
    assert_eq!([3, 2, 1].map(|count| there(&mut shown, 1, count)), [None; 3]);
    assert_eq!(there(&mut shown, 1, 2), Some(2), "it grew");
    shown.recovery_later();
    assert_eq!((there(&mut shown, 1, 2), there(&mut shown, 2, 2)), (None, Some(2)), "those are another core's");
}

#[test]
fn a_question_is_the_least_trusted_ones_until_it_is_known_whose_it_is() {
    #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
    enum Who {
        Window,
        Panel,
        Plugin,
    }
    let request = |n: u32| -> RequestId { format!("req_0000000000000001_0000000000000001_{n}").parse().unwrap() };
    let ask = |n: u32| -> AskId { format!("ask_{n}").parse().unwrap() };
    let mut askers = Askers::default();
    assert_eq!(askers.whose(ask(1)), None);
    askers.asks(request(1), Who::Window);
    askers.asks(request(2), Who::Plugin);
    askers.asks(request(3), Who::Panel);
    assert_eq!(askers.whose(ask(1)), Some(&Who::Plugin), "it could be");
    askers.is_asked(request(2), ask(2));
    assert_eq!((askers.whose(ask(2)), askers.whose(ask(1))), (Some(&Who::Plugin), Some(&Who::Panel)), "that one has its own");
    askers.anew();
    assert_eq!(askers.whose(ask(2)), Some(&Who::Plugin), "it still waits, and it isn't known for what");
    assert_eq!([2, 3, 1, 1].map(|n| askers.ended(request(n))), [Some(Who::Plugin), Some(Who::Panel), Some(Who::Window), None]);
    assert!(askers.is_empty() && askers.whose(ask(1)).is_none());
    // An uncorrelated question already shown is never retroactively blamed on a later unrelated request.
    askers.seen([ask(4)]);
    askers.asks(request(4), Who::Window);
    assert_eq!(askers.whose(ask(4)), None);
    askers.is_asked(request(4), ask(4));
    assert_eq!(askers.whose(ask(4)), Some(&Who::Window));
    askers.ended(request(4));
    assert!(askers.is_empty());
}
