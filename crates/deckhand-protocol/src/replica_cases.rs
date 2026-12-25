//! What a client's copy of the views becomes, step by step. The web client's copy is written in TypeScript
//! (`web/src/net/replica.ts`), and it has to do exactly what `Replica` does. So `Replica` makes these cases, they are in
//! the repository, and the TypeScript tests play them.
//!
//! Each view goes through every kind of step, a new one too. After those come some that the dice make up. What the client has
//! after a step is written beside it if the step is a change that is taken. After a whole view it is that view, and after
//! what isn't taken it is nothing.

use std::{any::type_name, fs, path::Path};

use serde_json::{Value, json};

use crate::{
    command::Wire,
    frame::Channel,
    message::write,
    number::{Count, Serial},
    sample::Source,
    stream::Streamed,
    view::{EachView, Replica, ViewDelta, ViewFull, ViewLarge, ViewName, ViewRev, Views, ViewsDelta, each_view},
};

const FILE: &str = "web/tests/replica.cases.json";
const BYTES_MAX: usize = 600_000;
const MADE_UP: usize = 6;

/// The same numbers every time (splitmix64).
struct Dice(u64);
impl Dice {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let z = (self.0 ^ (self.0 >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        let z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
    fn view(&mut self) -> ViewName {
        ViewName::ALL[self.below(ViewName::ALL.len())]
    }
}

fn rev(epoch: u64, rev: u64) -> ViewRev {
    ViewRev { epoch: Serial::new(epoch).unwrap(), rev: Count::new(rev).unwrap() }
}
fn json<T: serde::Serialize>(value: &T) -> Value {
    serde_json::from_slice(&write(value)).unwrap()
}

/// The views that are rows by their id, by their type.
struct Tables(Vec<ViewName>);
impl EachView for Tables {
    fn visit<T: Wire>(&mut self, view: ViewName) {
        if type_name::<T>().contains("::Table<") {
            self.0.push(view);
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum How {
    /// A change, before anything whole came.
    BeforeAll,
    Full,
    /// One row of a table, and the others stay.
    Change,
    /// All rows of a table.
    Goes,
    Comes,
    AfterAGap,
    Large,
    /// A change that was there already.
    Again,
    FullOfAnotherRun,
    ChangeOfAnotherRun,
    LargeOfAnotherRun,
    NoNewer,
    OfAViewNotAskedFor,
}
use How::*;
/// What each view goes through, in this order.
const EACH: &[How] = &[BeforeAll, Full, Change, Goes, Comes, AfterAGap, Large, Change, Again, FullOfAnotherRun, ChangeOfAnotherRun, LargeOfAnotherRun, NoNewer, Full, OfAViewNotAskedFor];
impl How {
    /// Whether whoever has something whole takes it.
    fn is_taken(self) -> bool {
        matches!(self, Full | Change | Goes | Comes | Large | FullOfAnotherRun | LargeOfAnotherRun)
    }
}

struct Case<'a> {
    dice: &'a mut Dice,
    tables: &'a [ViewName],
    asked: Vec<ViewName>,
    at: ViewRev,
    client: Replica,
    steps: Vec<Value>,
}

impl<'a> Case<'a> {
    fn begin(dice: &'a mut Dice, tables: &'a [ViewName], asked: Vec<ViewName>, n: usize) -> Self {
        // (epochs are texts, and `10` is later than `9`)
        let epochs = [9, 99, 9_007_199_254_740_992, 1_766_500_000_000];
        Case { dice, tables, asked, at: rev(epochs[n % epochs.len()], 8), client: Replica::default(), steps: vec![] }
    }
    fn made_up(&mut self, views: &[ViewName]) -> Views {
        let bytes = (0..64 * views.len()).map(|_| self.dice.next() as u8).collect();
        Views::of(views, &mut Source::new(bytes))
    }
    /// Other views than `old`, with at least two rows in the first one that was asked for, if it is a table.
    fn others(&mut self, old: &Views) -> Views {
        let (asked, first) = (self.asked.clone(), self.asked[0]);
        let is_table = self.tables.contains(&first);
        let fits = |new: &Views| old.diff(new).is_some_and(|moved| !json(&moved)[first.as_str()].is_null()) && (!is_table || json(new)[first.as_str()].as_object().unwrap().len() > 1);
        (0..10_000).map(|_| self.made_up(&asked)).find(fits).unwrap_or_else(|| panic!("no two values of {first}"))
    }
    fn nothing(&self) -> Views {
        Views::of(&self.asked, &mut Source::new(vec![]))
    }

    /// Of all rows that moved, `keep` says which stay in.
    fn thinned(&self, moved: &ViewsDelta, mut keep: impl FnMut(usize) -> bool) -> ViewsDelta {
        let mut moved = json(moved);
        for view in self.tables {
            if let Some(rows) = moved.get_mut(view.as_str()).and_then(Value::as_object_mut) {
                let mut at = 0..;
                rows.retain(|_, _| keep(at.next().unwrap()));
            }
        }
        serde_json::from_value(moved).unwrap()
    }
    fn moved(&mut self, how: How) -> ViewsDelta {
        let old = if self.client == Replica::default() { self.nothing() } else { self.client.views().clone() };
        match how {
            Goes => old.diff(&self.nothing()).unwrap_or_default(),
            Change => {
                let new = self.others(&old);
                self.thinned(&old.diff(&new).unwrap(), |row| row == 0)
            }
            OfAViewNotAskedFor => {
                let other = *ViewName::ALL.iter().find(|view| !self.asked.contains(view)).unwrap();
                let (old, new) = (Views::of(&[other], &mut Source::new(vec![])), (0..10_000).map(|_| self.made_up(&[other])));
                new.into_iter().find_map(|new| old.diff(&new)).unwrap()
            }
            _ => {
                let new = self.others(&old);
                old.diff(&new).unwrap()
            }
        }
    }

    fn step(&mut self, how: How) -> bool {
        let (epoch, last) = (self.at.epoch.get(), self.at.rev.get());
        let (after, at) = match how {
            Full | Large => (last, rev(epoch, last + 3)),
            FullOfAnotherRun | LargeOfAnotherRun => (last, rev(epoch + 1, 1)),
            AfterAGap => (last + 1, rev(epoch, last + 2)),
            Again => (last - 1, self.at),
            ChangeOfAnotherRun => (last, rev(epoch + 1, last + 1)),
            NoNewer => (last, self.at),
            BeforeAll | Change | Goes | Comes | OfAViewNotAskedFor => (last, rev(epoch, last + 1)),
        };
        if matches!(how, Full | FullOfAnotherRun | Large | LargeOfAnotherRun) {
            let views = self.others(&self.nothing());
            self.whole(how, at, views);
            return true;
        }
        let moved = self.moved(how);
        self.change(how, ViewDelta { after: Count::new(after).unwrap(), at, moved })
    }
    fn whole(&mut self, how: How, at: ViewRev, views: Views) {
        let all = json(&views);
        let step = if matches!(how, Large | LargeOfAnotherRun) {
            let bytes = write(&views);
            self.client.large(at, &bytes).unwrap();
            json!({ "large": ViewLarge { at, views: Streamed::new(Channel::MIN, &bytes) }, "bytes": String::from_utf8(bytes).unwrap() })
        } else {
            let full = ViewFull { at, views };
            let step = json!({ "full": full });
            self.client.full(full);
            step
        };
        assert_eq!(json(self.client.views()), all, "{how:?}: a whole view is all there is");
        self.stepped(how, step, Some(at));
    }
    fn change(&mut self, how: How, delta: ViewDelta) -> bool {
        let (mut step, at) = (json!({ "delta": delta }), delta.at);
        let taken = self.client.delta(delta).is_ok();
        if taken {
            step["views"] = json(self.client.views());
        } else {
            assert_eq!(self.client, Replica::default(), "{how:?}: nothing is left of what isn't taken");
        }
        self.stepped(how, step, taken.then_some(at));
        taken
    }
    fn stepped(&mut self, how: How, mut step: Value, taken: Option<ViewRev>) {
        self.at = taken.unwrap_or(self.at);
        let (epoch, last) = (self.at.epoch.get(), self.at.rev.get());
        let needs = [self.at, rev(epoch, last + 1), rev(epoch, last - 1), rev(epoch - 1, last + 100), rev(epoch + 1, 0)];
        step["how"] = format!("{how:?}").into();
        step["taken"] = taken.is_some().into();
        step["covers"] = needs.iter().map(|needed| json!([needed, self.client.covers(*needed)])).collect();
        self.steps.push(step);
    }
    fn has_something(&self) -> bool {
        self.client != Replica::default()
    }
    fn done(self) -> String {
        json!({ "of": self.asked, "steps": self.steps }).to_string()
    }
}

fn cases() -> Vec<String> {
    let mut tables = Tables(vec![]);
    each_view(&mut tables);
    let (mut dice, tables) = (Dice(7), &tables.0[..]);
    let mut cases = vec![];
    for (n, view) in ViewName::ALL.iter().enumerate() {
        let mut case = Case::begin(&mut dice, tables, vec![*view], n);
        for how in EACH {
            // (whoever has nothing takes no change, whatever is wrong with it)
            assert!(case.has_something() || matches!(how, BeforeAll | Full | Large | FullOfAnotherRun | LargeOfAnotherRun), "{view}: {how:?}");
            assert_eq!(case.step(*how), how.is_taken(), "{view}: {how:?}");
        }
        cases.push(case.done());
    }
    cases.push(a_part_of_a_plugin(Case::begin(&mut dice, tables, vec![ViewName::Plugins], 0)));
    for n in 0..MADE_UP {
        let asked = [dice.view(), dice.view(), dice.view()].into();
        let mut case = Case::begin(&mut dice, tables, asked, n);
        case.step(Full);
        for _ in 0..4 {
            let how = EACH[case.dice.below(EACH.len())];
            case.step(how);
        }
        cases.push(case.done());
    }
    cases.push(a_part_of_a_chat(Case::begin(&mut dice, tables, vec![ViewName::Chat], 0)));
    cases
}

/// Of a chat only the messages that moved are sent, and the others stay.
fn a_part_of_a_chat(mut case: Case<'_>) -> String {
    let (mut all, mut fewer) = (Value::Null, Value::Null);
    while all == fewer {
        all = json(&case.made_up(&[ViewName::Chat]));
        fewer = all.clone();
        let chats = fewer["chat"].as_object_mut().unwrap().values_mut().map(|chat| chat.as_object_mut().unwrap());
        for chat in chats.filter(|chat| chat.len() > 1) {
            let first = chat.keys().next().unwrap().clone();
            chat.remove(&first);
        }
    }
    let [all, fewer]: [Views; 2] = [all, fewer].map(|views| serde_json::from_value(views).unwrap());
    case.whole(Full, case.at, fewer.clone());
    for (old, new) in [(&fewer, &all), (&all, &fewer)] {
        let delta = ViewDelta { after: case.at.rev, at: rev(case.at.epoch.get(), case.at.rev.get() + 1), moved: old.diff(new).unwrap() };
        assert!(case.change(Change, delta));
        assert_eq!(case.client.views(), new, "one message more, or one less");
    }
    case.done()
}

/// Of a plugin only the parts that moved are sent. One that isn't there yet needs all of them.
fn a_part_of_a_plugin(mut case: Case<'_>) -> String {
    let plugins = case.others(&case.nothing());
    case.whole(Full, case.at, plugins.clone());
    for (rows, taken) in [("the same", true), ("new", false)] {
        let mut parts = json(&case.nothing().diff(&plugins).unwrap());
        parts["plugins"].as_object_mut().unwrap().values_mut().for_each(|parts| drop(parts.as_object_mut().unwrap().remove("data")));
        if !taken {
            case.whole(Full, case.at, case.nothing());
        }
        let delta = ViewDelta { after: case.at.rev, at: rev(case.at.epoch.get(), case.at.rev.get() + 1), moved: serde_json::from_value(parts).unwrap() };
        assert_eq!(case.change(Change, delta), taken, "a part of {rows}");
    }
    case.done()
}
#[test]
fn the_web_client_is_tested_by_what_this_copy_does() {
    let made = format!("[\n{}\n]\n", cases().join(",\n"));
    assert!(made.len() < BYTES_MAX, "{} bytes", made.len());
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    if fs::read_to_string(root.join(FILE)).ok().as_deref() != Some(made.as_str()) {
        fs::create_dir_all(root.join("target")).unwrap();
        fs::write(root.join("target/replica.cases.json"), &made).unwrap();
        panic!("{FILE} isn't what `Replica` does now. What it does is in target/replica.cases.json: copy that over it, and see whether web/src/net/replica.ts still does the same");
    }
}
