//! The trace of the model `tests/formal/quint/holder_handover.qnt`, step by step on this holder. The model is v1's, and in
//! one point this holder does something else on purpose: a second core isn't refused, it takes the first one's place
//! (docs/plans/rust-core-rewrite.md §3.4: only the newest core counts). There the trace's core comes back afterwards, and
//! the trace goes on.

use std::collections::{BTreeMap, BTreeSet};

use deckhand_holder_wire::io::LinkId;
use deckhand_holder_wire::launch::Kind;
use deckhand_holder_wire::limits::SUCCESSOR_WAIT;
use deckhand_holder_wire::message::{Code, Leave, ToHolder};
use deckhand_holder_wire::record::After;
use serde::Deserialize;

use crate::world::*;
use crate::{after, refusals};

const TRACE: &str = include_str!("../../../../tests/formal/traces/holder_handover.itf.json");

#[derive(Clone, Deserialize)]
struct State {
    st: Model,
}
#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Model {
    attached_core: String,
    #[serde(with = "itf::de::As::<itf::de::Integer>")]
    reserved_secret: i64,
    previous_mode: String,
    term_known: BTreeSet<String>,
    term_claimed_by: BTreeMap<String, String>,
    last_event: String,
}

struct Replay {
    run: Run,
    core: Option<LinkId>,
    /// What the last `BYE` gave.
    pass: Option<[u8; 32]>,
    children: BTreeMap<String, u64>,
    started: u64,
    /// Another core took the trace's one's place meanwhile, so the last one here went without a word.
    replaced: bool,
}

fn hello(secret: Option<&[u8; 32]>) -> ToHolder<'_> {
    ToHolder::Hello { wire: SPOKEN, secret }
}

impl Replay {
    fn attach(&mut self, model: &Model) {
        self.replaced |= self.core.is_some();
        let link = self.run.connect();
        let news = self.run.ask(link, &hello(self.pass.take().as_ref()));
        let before = if self.replaced { "crash" } else { &model.previous_mode };
        assert_eq!(after(&news), [("none", After::Nothing), ("crash", After::Crash), ("handover", After::Goodbye)].iter().find(|m| m.0 == before).unwrap().1);
        let named: BTreeSet<_> = news.iter().filter_map(|n| if let News::Child(key, ..) = n { Some(key.get()) } else { None }).collect();
        assert_eq!(named, model.term_known.iter().map(|t| self.children[t]).collect(), "a core is told of every child");
        if let Some(older) = self.core.replace(link) {
            assert!(!self.run.is_open(older));
        }
    }

    fn step(&mut self, before: &Model, now: &Model) {
        let core = self.core;
        match now.last_event.as_str() {
            "hello_refused_peer" => {
                let rogue = self.run.connect();
                self.run.world.door.back_mut().unwrap().1 = Some("another user");
                self.run.say(rogue, &hello(None));
                self.run.settle();
                assert!(!self.run.is_open(rogue) && self.run.hear(rogue).is_empty());
            }
            "hello_welcome" | "hello_welcome_successor" => {
                assert_eq!(self.pass.is_some(), now.last_event == "hello_welcome_successor");
                self.attach(now);
            }
            "hello_refused_attached" => {
                self.attach(now);
                self.attach(now);
            }
            "hello_refused_secret" => {
                for wrong in [None, Some(&[0xAA; 32])] {
                    let other = self.run.connect();
                    assert_eq!(refusals(&self.run.ask(other, &hello(wrong))), [(None, Code::Reserved)]);
                }
            }
            "spawn" => {
                self.started += 1;
                let new = now.term_known.difference(&before.term_known).next().unwrap();
                self.children.insert(new.clone(), self.started);
                self.run.spawn(core.unwrap(), self.started, Kind::Terminal);
            }
            "claim" => {
                let (claimed, _) = now.term_claimed_by.iter().find(|(t, owner)| before.term_claimed_by[*t] != **owner).unwrap();
                let n = self.children[claimed];
                self.run.kid(n).print(b"x");
                let at = self.run.kid(n).printed - 1;
                self.run.settle();
                let core = core.unwrap();
                assert!(self.run.hear(core).is_empty(), "nothing comes of a child that wasn't claimed");
                let news = self.run.ask(core, &ToHolder::Confirm { key: key(n), offset: at });
                assert!(matches!(&news[..], [News::Output(k, offset, bytes)] if *k == key(n) && *offset == at && bytes == b"x"), "{news:?}");
            }
            "release" => {
                let gone = before.term_known.difference(&now.term_known).next().unwrap();
                let key = key(self.children.remove(gone).unwrap());
                assert!(self.run.ask(core.unwrap(), &ToHolder::Release { key }).is_empty());
            }
            "goodbye_handover" | "goodbye_handover_successor" => {
                let successor = now.last_event == "goodbye_handover_successor";
                let core = self.core.take().unwrap();
                let news = self.run.ask(core, &ToHolder::Goodbye(if successor { Leave::Successor } else { Leave::Stay }));
                let [News::Bye(pass)] = news[..] else { panic!("{news:?}") };
                assert_eq!(pass.is_some(), successor);
                (self.pass, self.replaced) = (pass, false);
                self.run.hang_up(core);
                self.run.settle();
            }
            "core_crash" => {
                self.run.hang_up(self.core.take().unwrap());
                self.run.settle();
                (self.pass, self.replaced) = (None, false);
            }
            "secret_expired" => {
                self.run.pass(SUCCESSOR_WAIT);
                self.pass = None;
            }
            other => panic!("an event this test doesn't know: {other}"),
        }
        assert_eq!(self.core.is_some_and(|c| self.run.is_open(c)), !now.attached_core.is_empty());
        assert_eq!(self.pass.is_some(), now.reserved_secret != 0);
        let kids: BTreeSet<_> = self.run.world.kids.keys().map(|k| k.get()).collect();
        assert_eq!(kids, now.term_known.iter().map(|t| self.children[t]).collect(), "the children live and end as in the model");
    }
}

#[test]
fn the_models_trace_of_handovers() {
    // state by state: `itf` doesn't take the numbers in this file's own heading
    let trace: serde_json::Value = serde_json::from_str(TRACE).unwrap();
    let states = trace["states"].as_array().unwrap().iter();
    let models: Vec<_> = states.map(|s| itf::from_value::<State>(s.clone()).unwrap().st).collect();
    assert_eq!(models[0].last_event, "init");
    let mut replay = Replay { run: Run::new(bounds()), core: None, pass: None, children: BTreeMap::new(), started: 0, replaced: false };
    let mut seen = BTreeSet::new();
    for (i, pair) in models.windows(2).enumerate() {
        println!("{}: {}", i + 1, pair[1].last_event);
        // the core lives, although the trace has no word for that
        if let Some(core) = replay.core {
            replay.run.ask(core, &ToHolder::Ping { ask: i as u64 });
        }
        replay.step(&pair[0], &pair[1]);
        seen.insert(pair[1].last_event.clone());
    }
    assert_eq!((models.len(), seen.len()), (61, 12), "every kind of event of the model: {seen:?}");
}
