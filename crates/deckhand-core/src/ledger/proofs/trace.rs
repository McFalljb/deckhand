//! The trace of the model `tests/formal/quint/recoverable_undo.qnt`, step by step on this ledger: three changes, and an undo of all that
//! fails and is killed again and again. The model is v1's, and in one point this ledger does something else on purpose: an undo that broke
//! off goes back, and isn't finished by the next core. Whoever wants it asks again, and so the trace goes on. What the model promises
//! holds at each step: nothing is undone twice or by half, one comes after the other, and those after a failure aren't touched.
//! (That an approved proposal never comes back is shown where proposals are.)

use serde::Deserialize;

use super::*;

const TRACE: &str = include_str!("../../../../../tests/formal/traces/recoverable_undo.itf.json");

#[derive(Clone, Deserialize)]
struct State {
    st: Model,
}
#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Model {
    #[serde(with = "itf::de::As::<BTreeMap<itf::de::Integer, itf::de::Same>>")]
    groups: BTreeMap<i64, Group>,
    last_event: String,
    #[serde(with = "itf::de::As::<itf::de::Integer>")]
    last_group: i64,
}
#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Group {
    phase: String,
    disk_bytes: String,
}
impl Model {
    /// v1 stores first that all is written, and then that it is over. Here that is one.
    fn is_undone(&self, group: i64) -> bool {
        matches!(&*self.groups[&group].phase, "Held" | "Released")
    }
    fn is_written(&self, group: i64) -> bool {
        self.groups[&group].disk_bytes == "before"
    }
}

struct Replay {
    desk: Desk,
    user: Someone,
    ids: BTreeMap<i64, ChangeId>,
}
impl Replay {
    fn new() -> Self {
        let mut desk = Desk::new();
        let mut user = desk.window();
        // (the newest goes back first: that is the model's first)
        let ids = [3, 2, 1].map(|group| {
            puts(&desk, &format!("/w/{group}/x"), "before");
            puts(&desk, &format!("/w/{group}/y"), "before");
            runs(&mut desk, &mut user, &format!("change /w/{group}/x:before>after & /w/{group}/y:before>after")).unwrap();
            (group, last(&desk))
        });
        Self { desk, user, ids: ids.into() }
    }
    fn texts(&self, group: i64) -> [String; 2] {
        ["x", "y"].map(|name| text(&self.desk, &format!("/w/{group}/{name}")))
    }
    /// Asks for all, until the worker is at the one where the model is.
    fn begins(&mut self, model: &Model) {
        self.desk.asks(&mut self.user, LedgerUndo { what: since(Wall::at(0)) });
        if model.groups.values().any(|group| group.phase == "Restoring") {
            self.desk.works("Prepare");
        }
        assert!(answered(&mut self.desk, &mut self.user).is_none());
    }
    /// Once nothing is at work: the first ones are undone, whole and once, and all others are as they were.
    fn is_as(&self, model: &Model) {
        let rows = changes(&self.desk);
        for (group, id) in &self.ids {
            let is = if model.is_undone(*group) { "before" } else { "after" };
            assert_eq!(self.texts(*group), [is, is], "{group}");
            assert_eq!(rows.iter().filter(|(_, row)| row.undoes == Some(*id)).count(), usize::from(model.is_undone(*group)), "{group}");
        }
        is_at_rest(&self.desk);
    }
    fn step(&mut self, before: &Model, now: &Model) {
        let group = now.last_group;
        match &*now.last_event {
            "start_batch" => self.begins(now),
            "begin_restore" => {
                self.desk.works("Prepare");
                assert!(self.desk.is_at_work("Act") && self.texts(group) == ["after", "after"]);
            }
            // (all of it is written: what comes next shows whether the core hears of it)
            "restore_disk_bytes" => assert!(self.desk.is_at_work("Act")),
            "commit_held_receipt" => {
                acts(&mut self.desk);
                assert_eq!(self.texts(group), ["before", "before"]);
            }
            "finalize_release" | "refuse_consumed_proposal" => {}
            "late_failure_stop" => {
                let world = self.desk.there.clone();
                let files = world.0.borrow().files.clone();
                match (now.is_undone(group), now.is_written(group)) {
                    (true, _) => {
                        // It fails at the one after that, which has begun.
                        self.desk.works("Prepare");
                        files.fails(0, 1);
                        self.desk.works("Act");
                        assert!(!files.is_well(), "it failed");
                    }
                    (false, true) => {
                        self.desk.works("Act");
                        let full = world.clone();
                        files.at_call(0, move |_| full.0.borrow_mut().trouble = Some(Refusal::new(ErrorCode::DiskFull, "The disk is full.")));
                        self.desk.works("Act");
                        assert_eq!(self.texts(group), ["before", "before"], "all is written, and the store doesn't take it");
                        world.0.borrow_mut().trouble = None;
                        self.desk.later(BACK_AGAIN);
                    }
                    (false, false) => {
                        files.fails(0, 1);
                        self.desk.works("Act");
                        assert!(!files.is_well(), "it failed");
                    }
                }
                rests(&mut self.desk);
                let told = answered(&mut self.desk, &mut self.user).expect("it is over");
                let undone = told.map(|it| it.read::<LedgerUndo>().unwrap().undone).unwrap_or_default();
                assert_eq!(undone.contains(&self.ids[&group]), now.is_undone(group));
                self.is_as(now);
            }
            "crash" => {
                if self.desk.is_at_work("Act") && now.is_written(group) {
                    self.desk.works("Act");
                    self.desk.there.0.borrow_mut().lives = Some(0);
                    self.desk.works("Act");
                    assert!(self.desk.there.0.borrow().is_dead && self.texts(group) == ["before", "before"], "all is written, and nobody knows");
                }
            }
            "restart_resume" => {
                self.desk.restart(Ends::Killed);
                self.user = self.desk.window();
                rests(&mut self.desk);
                self.is_as(before);
                self.begins(now);
            }
            other => panic!("the trace has a new step: {other}"),
        }
    }
}

#[test]
fn the_undo_trace_replays() {
    let trace: serde_json::Value = serde_json::from_str(TRACE).unwrap();
    let states: Vec<_> = trace["states"].as_array().unwrap().iter().map(|state| itf::from_value::<State>(state.clone()).unwrap().st).collect();
    let mut it = Replay::new();
    it.is_as(&states[0]);
    states.windows(2).for_each(|pair| it.step(&pair[0], &pair[1]));

    // Whatever broke off, it can be had, and then there is nothing more to undo.
    let done = undoes(&mut it.desk, &mut it.user, since(Wall::at(0))).unwrap();
    let left: Vec<_> = it.ids.iter().filter(|(group, _)| !states.last().unwrap().is_undone(**group)).map(|(_, id)| *id).collect();
    assert_eq!((done.undone, done.skipped.len()), (left, 0));
    assert!([1, 2, 3].iter().all(|group| it.texts(*group) == ["before", "before"]) && changes(&it.desk).len() == 6);
    assert!(undoes(&mut it.desk, &mut it.user, since(Wall::at(0))).unwrap().undone.is_empty());
    // (a new trace has to have all of these, too)
    let has = |event: &str, is_written: bool, is_undone: bool| states.iter().any(|it| it.last_event == event && it.is_written(it.last_group) == is_written && it.is_undone(it.last_group) == is_undone);
    for event in ["crash", "late_failure_stop"] {
        assert!(has(event, false, false) && has(event, true, false) && has(event, true, true), "{event}");
    }
}
