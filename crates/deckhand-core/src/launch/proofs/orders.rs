//! Two tabs that each want a program, and everything that can come between, in every order.
//!
//! A state is what the core, its store and the holder hold, whatever the names are. From each state that was found, everything is
//! tried once. In each, the holder's own list says whether a program ran twice or has no owner, and whether what an owner was told
//! is so. Then the disturbance ends, and every start has to come to its end.

use std::collections::{BTreeMap, BTreeSet};

use super::*;
use crate::engine::{Event, io::FromHolder, testing::holder::Asked};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Then {
    /// Tab 1 or 2 wants a program, or a new one.
    Starts(usize),
    /// It closes, or its program is to end.
    Closes(usize),
    /// The holder reads the next that it was told.
    Reads,
    /// It hasn't room for it.
    TurnsAway,
    /// The oldest start that hasn't settled.
    Runs,
    Fails,
    /// The oldest program.
    IsOver,
    /// So many of the frames on it still arrive.
    LinkGoes(usize),
    LinkComes,
    HolderDies,
    /// What it had sent still arrives, or doesn't.
    CoreDies(bool),
    PowerGoes,
    /// Or there is room again.
    DiskFull,
    /// Whoever waits for a start gives it up.
    TimeGoes,
    /// The agent may nothing any more, or may again.
    Rights,
}
use Then::*;
const ALL: [Then; 19] = [
    Starts(1),
    Starts(2),
    Closes(1),
    Closes(2),
    Reads,
    TurnsAway,
    Runs,
    Fails,
    IsOver,
    LinkGoes(0),
    LinkGoes(1),
    LinkComes,
    HolderDies,
    CoreDies(false),
    CoreDies(true),
    PowerGoes,
    DiskFull,
    TimeGoes,
    Rights,
];
/// So many starts there are at most: with a third, a tab has one after another.
const STARTS: usize = 3;

struct Seen {
    desk: Desk,
    /// Every start that there was, in its order.
    children: Vec<ChildKey>,
    /// Those of which the owner was told that they never ran.
    never_ran: BTreeSet<ChildKey>,
    /// What owners heard, in short.
    told: BTreeSet<&'static str>,
}
impl Seen {
    fn new() -> Self {
        Self { desk: desk(), children: vec![], never_ran: BTreeSet::new(), told: BTreeSet::new() }
    }
    fn of_tab(&self, n: usize) -> Option<ChildKey> {
        self.desk.model().probe.row(&format!("child.{n}")).map(|key| ChildKey::new(key.parse().unwrap()).unwrap())
    }
    /// `false`: that can't be now.
    fn does(&mut self, then: Then) -> bool {
        let (linked, unread, first) = {
            let holder = &self.desk.there.0.borrow().holder;
            (holder.linked, holder.unread(), holder.on_its_way().into_iter().next())
        };
        let desk = &mut self.desk;
        match then {
            Starts(n) => {
                // (it makes no difference which of the two is the first)
                if self.children.len() < n - 1 || self.children.len() == STARTS || self.of_tab(n).is_some() {
                    return false;
                }
                let child = begins(&mut self.desk, n as u64, plan(Speaker::Agent(AgentId::here(AGENT))));
                // (a full disk undoes all of it: then the row of the tab isn't there, either)
                let Some(child) = child.ok().filter(|child| self.of_tab(n) == Some(*child)) else { return false };
                self.children.push(child);
            }
            Closes(n) => {
                let Some(child) = self.of_tab(n) else { return false };
                closes(&mut self.desk, n as u64, child);
            }
            Reads if unread > 0 => desk.holder(|holder| holder.reads().unwrap()),
            TurnsAway if matches!(first, Some(Asked::Spawn(_))) => desk.holder(|holder| vec![holder.turns_away(Code::NoRoom)]),
            Runs | Fails | IsOver => {
                let there = &desk.there;
                let all = if then == IsOver { there.0.borrow().holder.running() } else { there.0.borrow().holder.starting() };
                let Some(child) = self.children.iter().copied().find(|child| all.contains(child)) else { return false };
                let does = |holder: &mut crate::engine::testing::holder::Scripted| match then {
                    Runs => holder.starts(child),
                    Fails => holder.fails(child, At::Program, 2),
                    _ => holder.ends(child, None),
                };
                if linked {
                    desk.holder(|holder| vec![does(holder)]);
                } else {
                    // (nobody hears of it: the next list says it)
                    does(&mut desk.there.0.borrow_mut().holder);
                }
            }
            LinkGoes(arrive) if linked && arrive <= unread => desk.cuts(arrive),
            LinkComes if !linked => desk.attaches(),
            HolderDies => {
                desk.there.0.borrow_mut().holder.dies();
                if linked {
                    desk.turn(Event::Holder(FromHolder::Gone));
                }
            }
            CoreDies(arrives) => {
                if arrives {
                    desk.there.0.borrow_mut().holder.cut(usize::MAX);
                }
                desk.restart(Ends::Killed);
                knows(desk);
            }
            PowerGoes => {
                desk.restart(Ends::PowerCut);
                knows(desk);
            }
            DiskFull => {
                let mut world = desk.there.0.borrow_mut();
                world.trouble = if world.trouble.is_some() { None } else { Some(Refusal::new(ErrorCode::DiskFull, "The disk is full.")) };
            }
            TimeGoes => desk.later(WAIT),
            Rights => {
                let now = policy::rights_of(desk.model(), &AgentId::here(AGENT));
                may(desk, if now.is_some() { None } else { Some(rights(Level::Balanced)) });
            }
            Reads | TurnsAway | LinkGoes(_) | LinkComes => return false,
        }
        true
    }

    /// What has to be so at every moment.
    fn holds(&mut self) {
        for said in heard(&mut self.desk) {
            let (child, how) = said.split_once(' ').unwrap();
            let child = ChildKey::new(child.parse().unwrap()).unwrap();
            let ran = self.desk.there.0.borrow().holder.ran.iter().any(|it| it.key == child);
            self.told.insert(match how.split_once(' ').unwrap() {
                ("runs", _) => {
                    assert!(ran, "its owner is told that it runs");
                    "runs"
                }
                ("failed", _) => {
                    self.never_ran.insert(child);
                    "failed"
                }
                _ => "over",
            });
        }
        let world = self.desk.there.0.borrow();
        let ran: Vec<_> = world.holder.ran.iter().map(|it| it.key).collect();
        for child in &self.children {
            assert!(ran.iter().filter(|it| *it == child).count() < 2, "one start, and two programs");
            assert!(!(self.never_ran.contains(child) && ran.contains(child)), "its owner was told that it never ran");
        }
        let model = self.desk.model();
        for it in &world.holder.ran {
            let Some(token) = tokens::get(model, &tokens::hash(&secret(&it.launch))) else { continue };
            let start = model.launch.get(it.key).expect("a token of a start that nobody wants");
            match (&token.good, start.how) {
                (Good::Inside(bound), How::Runs(_)) => assert_eq!(bound.iter().map(|it| it.pid).collect::<Vec<_>>(), [it.program.pid.unsigned_abs()], "a token of another program"),
                (Good::Inside(bound), How::Sent | How::Starts) => assert!(bound.is_empty(), "it is good before anybody knows for whom"),
                (good, how) => panic!("a token of a start that is over: {good:?} {how:?}"),
            }
        }
        // Whoever wants a start has it, and nobody else.
        let owned: BTreeSet<_> = [1, 2].into_iter().filter_map(|n| self.of_tab(n)).collect();
        assert_eq!(model.launch.starts.iter().map(|(child, _)| *child).collect::<BTreeSet<_>>(), owned);
        for child in owned {
            assert!(world.on_drive.contains_key(&("starts".into(), child.get().to_string())), "the holder was told, and the drive doesn't know of it");
        }
    }
    /// The disturbance is over: every start has its end, and every program its owner.
    fn comes_to_rest(&mut self) {
        self.desk.there.0.borrow_mut().trouble = None;
        self.does(TimeGoes);
        self.does(LinkComes);
        while self.does(Reads) || self.does(Runs) {
            self.holds();
        }
        self.holds();
        let owned: BTreeSet<_> = [1, 2].into_iter().filter_map(|n| self.of_tab(n)).collect();
        let world = self.desk.there.0.borrow();
        let holder = &world.holder;
        assert_eq!(holder.running().into_iter().collect::<BTreeSet<_>>(), owned, "what runs is what somebody owns");
        assert_eq!((holder.starting(), holder.over()), (vec![], vec![]), "the holder keeps something for nobody");
        let all_run = self.desk.model().launch.starts.iter().all(|(_, start)| matches!(start.how, How::Runs(_)));
        assert!(all_run && self.desk.owes_nothing(), "somebody waits for ever");
    }

    /// All that can matter for what comes, with each start by its number.
    fn state(&self) -> String {
        type Rows = BTreeMap<(String, String), String>;
        let rows = |table: &Rows| table.iter().filter(|((name, _), _)| name != "store" && name != "ids").map(|it| format!("{it:?}\n")).collect::<String>();
        let model = self.desk.model();
        let world = self.desk.there.0.borrow();
        let holder = &world.holder;
        let starts = model.launch.starts.iter().map(|(child, start)| {
            let token = start.token.as_ref().and_then(|token| tokens::get(model, token));
            format!("{child:?} {start:?} {:?}\n", token.map(|token| (&token.good, token.gets != Gets::Nothing)))
        });
        let mut state = format!("{:?} {:?} {}\n", [self.of_tab(1), self.of_tab(2)], policy::rights_of(model, &AgentId::here(AGENT)).is_some(), self.desk.owes_nothing());
        state += &starts.collect::<String>();
        state += &format!("{} {:?} {:?} {:?} {:?}\n", holder.linked, holder.on_its_way(), holder.starting(), holder.running(), holder.over());
        state += &format!("{:?} {} {:?}\n", holder.instance(), world.trouble.is_some(), self.never_ran);
        state += &holder.ran.iter().map(|it| format!("{:?} {}\n", it.key, it.runs)).collect::<String>();
        state += &(rows(&world.store) + &rows(&world.on_drive));
        for (n, child) in self.children.iter().enumerate() {
            state = state.replace(&child.get().to_string(), &format!("start {n}"));
        }
        self.tokens(state)
    }
    /// (A token is another one each time: here it is its place among all of them.)
    fn tokens(&self, state: String) -> String {
        let is_token = |word: &str| word.len() == 64 && word.bytes().all(|it| it.is_ascii_hexdigit());
        let mut seen: Vec<String> = vec![];
        let mut named = String::new();
        for word in state.split_inclusive(|it: char| !it.is_ascii_alphanumeric()) {
            let (word, end) = word.split_at(word.trim_end_matches(|it: char| !it.is_ascii_alphanumeric()).len());
            if is_token(word) {
                let n = seen.iter().position(|it| it == word).unwrap_or(seen.len());
                if n == seen.len() {
                    seen.push(word.into());
                }
                named += &format!("token {n}");
            } else {
                named += word;
            }
            named += end;
        }
        named
    }
}

/// How many things come between. (7 are 10,391 states and take 25 s on 24 threads: for whoever changes something here.)
const MOST: usize = 5;

/// What comes of this order: the state, what was told, and that everything comes to its end from there. `None`: it can't be.
fn found(then: &[Then]) -> Option<(String, BTreeSet<&'static str>)> {
    let mut seen = Seen::new();
    for it in then {
        if !seen.does(*it) {
            return None;
        }
        seen.holds();
    }
    let state = seen.state();
    seen.comes_to_rest();
    Some((state, seen.told))
}

#[test]
fn however_it_goes_no_program_runs_twice_or_without_an_owner() {
    let (mut known, mut told) = (BTreeSet::new(), BTreeSet::new());
    let mut orders = vec![vec![]];
    for _ in 0..MOST {
        let next: Vec<Vec<Then>> = orders.iter().flat_map(|before| ALL.map(|next| [&before[..], &[next]].concat())).collect();
        let each = next.len().div_ceil(std::thread::available_parallelism().map_or(1, usize::from)).max(1);
        let all: Vec<_> = std::thread::scope(|scope| {
            let look = |then: &Vec<Then>| std::panic::catch_unwind(|| found(then)).unwrap_or_else(|_| panic!("in this order: {then:?}"));
            let parts: Vec<_> = next.chunks(each).map(|part| scope.spawn(move || part.iter().map(look).collect::<Vec<_>>())).collect();
            parts.into_iter().flat_map(|part| part.join().expect("see above")).collect()
        });
        orders.clear();
        for (then, found) in next.into_iter().zip(all) {
            if let Some((state, heard)) = found {
                told.extend(heard);
                if known.insert(state) {
                    orders.push(then);
                }
            }
        }
    }
    println!("{} states", known.len());
    assert_eq!(told, ["failed", "over", "runs"].into(), "each came about");
}
