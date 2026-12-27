//! Two tabs that want one conversation, and everything that can come between, in every order.
//!
//! As in `launch/proofs/orders.rs`: from each state that was found, every step is tried once, and **what there is
//! to judge by comes from the made-up holder and system alone.** They know which programs run, and in which conversation each really is:
//! as it was started, or where its harness has led it since. So no two write into one, unless the user has agreed to that very program,
//! or a harness led one to the other by itself. Whoever agrees agrees to nothing else: somebody else's program goes on, and the next one
//! is asked, too. And once nothing can run, everybody can go on with it. The programs have no terminal: these outlive their holder.

use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};

use deckhand_holder_wire::record::Step;

use super::*;
use crate::engine::testing::{
    self,
    orders::{World, by_place, search},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Then {
    /// Somebody wants a new agent for this tab, or its own to go on. Nobody can be asked.
    Starts(usize),
    /// The same, and the user agrees to what they are asked.
    Agrees(usize),
    /// Its program is to end, and to start again.
    Ends(usize),
    Closes(usize),
    Reads,
    // Of the first, second or third start.
    Begins(usize),
    Fails(usize),
    IsOver(usize),
    IsSeen(usize),
    /// Its harness leads it into another conversation, or back.
    Resumes(usize),
    /// So many frames still arrive.
    LinkGoes(usize),
    LinkComes,
    HolderDies,
    CoreDies,
    PowerGoes,
    /// The store is as it was before the last start, or before a harness led somebody elsewhere.
    PutBack,
    /// A newer core wrote what the first agent was started with, and this one can't read it.
    Unread,
    TimeGoes,
    Works,
}
use Then::*;
const STARTS: usize = 3;
const ONE: &str = "one";
const TWO: &str = "two";

const UNREADABLE: &str = r#"{"runs":1}"#;
fn row_of_the_first() -> (String, String) {
    ("started".into(), "\"agt_1\"".into())
}

struct Seen {
    desk: Desk,
    /// The agent of each tab.
    tabs: [Option<u64>; 2],
    agents: u64,
    children: Vec<ChildKey>,
    /// The agent of each.
    whose: BTreeMap<ChildKey, u64>,
    /// Where each is, whoever knows of it.
    writes: BTreeMap<ChildKey, &'static str>,
    /// Two that the user agreed to, or that a harness has led together. The later first.
    may: BTreeSet<(ChildKey, ChildKey)>,
    /// Those that the user agreed to and that nobody is asked about any more: an earlier one of the agent's own, or one that no start
    /// names and that the holder doesn't have.
    given_up: BTreeSet<ChildKey>,
    /// Those that nobody can know of: an older store lacks them, and so does the holder.
    lost: BTreeSet<ChildKey>,
    /// Of whom the store can't say any more where they are, until they say it themselves.
    is_old: BTreeSet<ChildKey>,
    /// The same, for as long as the row is there that says it.
    unread: BTreeSet<ChildKey>,
    holder_died: bool,
    came: BTreeSet<&'static str>,
}
impl Seen {
    fn new() -> Self {
        Self {
            desk: desk(),
            tabs: [None; 2],
            agents: 0,
            children: vec![],
            whose: BTreeMap::new(),
            writes: BTreeMap::new(),
            may: BTreeSet::new(),
            given_up: BTreeSet::new(),
            lost: BTreeSet::new(),
            is_old: BTreeSet::new(),
            unread: BTreeSet::new(),
            holder_died: false,
            came: BTreeSet::new(),
        }
    }
    fn child(&self, row: &str, tab: usize) -> Option<ChildKey> {
        self.desk.model()[Probe].row(&format!("{row}.{tab}")).map(|key| ChildKey::new(key.parse().unwrap()).unwrap())
    }
    fn running(&self) -> Vec<ChildKey> {
        let world = self.desk.there.0.borrow();
        world.holder.ran.iter().filter(|it| it.runs && !self.lost.contains(&it.key)).map(|it| it.key).collect()
    }
    /// What the store says of this child, and whether the holder is told to let go of it.
    fn left_of(&self, child: ChildKey) -> [Option<String>; 3] {
        let world = self.desk.there.0.borrow();
        let row = |table: &str| world.store.get(&(table.into(), child.get().to_string())).cloned();
        let is_let_go = world.holder.on_its_way().contains(&Asked::Release(child));
        [row("starts"), row("to_end"), is_let_go.then(String::new)]
    }
    /// The agent that runs with this child, as the core knows it.
    fn known(&self, child: ChildKey) -> Option<AgentId> {
        self.desk.model()[Harnesses].started.iter().find(|(_, row)| [&row.runs, &row.begins].into_iter().flatten().any(|its| its.child == child)).map(|(agent, _)| *agent)
    }
    fn wish(&self, tab: usize) -> Wish {
        let its = self.tabs[tab - 1].unwrap_or(self.agents + 1);
        Wish { agent: agent(its), owner: Owner::Tab(TabId::here(tab as u64)), size: None, ..wish(tab as u64, goes_on(ONE)) }
    }
    fn copies(&mut self) {
        let mut world = self.desk.there.0.borrow_mut();
        world.copy = Some(world.store.clone());
    }
    /// `false`: it was refused.
    fn asks_for(&mut self, tab: usize, agrees: bool) -> bool {
        let mut it = self.wish(tab);
        // (a tab whose next program is on its way has two, and that is the older's place)
        if self.child("next", tab).is_some() {
            return false;
        }
        let is_asked = question(&self.desk, &it).is_some();
        if agrees {
            it = agree(&self.desk, &it);
        }
        let nobody_knows: Vec<_> = it.warned.iter().copied().filter(|child| launch::may_run(self.desk.model(), *child) == MayRun::NobodyKnows).collect();
        let copy = self.desk.there.0.borrow().store.clone();
        let its = it.agent.local.get();
        let (given_up, stay): (Vec<_>, Vec<_>) = it.warned.iter().map(|old| (*old, self.left_of(*old))).partition(|(old, [start, ..])| {
            let holder = &self.desk.there.0.borrow().holder;
            let has_it = [holder.starting(), holder.running(), holder.over()].concat().contains(old);
            nobody_knows.contains(old) && if start.is_some() { self.whose[old] == its } else { !has_it }
        });
        match starts(&mut self.desk, &it) {
            Ok(begun) => {
                assert!(agrees || !is_asked, "nobody was asked");
                if is_asked {
                    self.came.insert("the user goes on without knowing");
                }
                self.desk.there.0.borrow_mut().copy = Some(copy);
                self.may.extend(it.warned.iter().map(|old| (begun.child, *old)));
                self.given_up.extend(given_up.iter().map(|it| it.0));
                for (old, before) in stay {
                    assert_eq!(self.left_of(old), before, "whoever agrees to go on beside a program agrees to nothing else");
                    self.came.insert("somebody else's program goes on");
                }
                self.whose.insert(begun.child, its);
                (self.agents, self.tabs[tab - 1]) = (self.agents.max(its), Some(its));
                self.children.push(begun.child);
                self.writes.insert(begun.child, ONE);
                self.came.insert(if self.children.len() == 1 { "the first has it" } else { "the next has it" });
                true
            }
            Err(why) => {
                self.came.insert(match why.code() {
                    ErrorCode::StillRunning => "somebody else has it",
                    ErrorCode::Busy => "it is still ending, or nobody knows",
                    ErrorCode::CoreOutdated if !self.unread.is_empty() => "its own row can't be read",
                    _ => panic!("{why:?}"),
                });
                false
            }
        }
    }
    fn next_core(&mut self, how: testing::Ends) {
        self.desk.restart(how);
        knows(&mut self.desk);
        // (the drive can lack that a tab was closed)
        self.tabs = [1, 2].map(|n| Some(self.desk.model()[Probe].row(&format!("agent.{n}"))?.parse().unwrap()));
    }
    /// What an older store lacks, a holder still has. Or nobody does.
    fn lacks(&mut self) {
        let world = self.desk.there.0.borrow();
        let is_known = |child: &ChildKey| {
            let is_in = |table: &str| world.store.contains_key(&(table.into(), child.get().to_string()));
            is_in("starts") || is_in("to_end") || world.holder.running().contains(child)
        };
        let lost: Vec<_> = self.is_old.iter().filter(|child| !is_known(child)).copied().collect();
        drop(world);
        self.lost.extend(lost);
    }
}
impl World for Seen {
    type Then = Then;
    fn can(&self, then: Then) -> bool {
        let world = self.desk.there.0.borrow();
        let holder = &world.holder;
        let is_one_of = |all: Vec<ChildKey>, n: usize| self.children.get(n).is_some_and(|child| all.contains(child));
        let runs = |n: usize| is_one_of(holder.ran.iter().filter(|it| it.runs).map(|it| it.key).collect(), n);
        match then {
            Starts(_) | Agrees(_) => self.children.len() < STARTS && holder.linked,
            Ends(n) => holder.linked && self.child("child", n).is_some_and(|child| launch::may_run(self.desk.model(), child) == MayRun::Yes),
            Closes(n) => self.tabs[n - 1].is_some(),
            Reads => holder.unread() > 0,
            Begins(n) | Fails(n) => is_one_of(holder.starting(), n),
            IsOver(n) => runs(n),
            IsSeen(n) => is_one_of(holder.unsaid(), n),
            // (one that the core has let go of, or doesn't know to run yet, can't say it, and that is over in a moment)
            Resumes(n) => runs(n) && (launch::runs_now(self.desk.model(), self.children[n]) || self.known(self.children[n]).is_none()),
            LinkGoes(arrive) => holder.linked && arrive <= holder.unread(),
            LinkComes => !holder.linked,
            Works => !world.jobs.is_empty(),
            PutBack => world.copy.is_some(),
            Unread => self.unread.is_empty() && world.store.contains_key(&row_of_the_first()),
            HolderDies | CoreDies | PowerGoes | TimeGoes => true,
        }
    }
    fn does(&mut self, then: Then) -> bool {
        if !self.can(then) {
            return false;
        }
        let linked = self.desk.there.0.borrow().holder.linked;
        match then {
            Starts(n) => return self.asks_for(n, false),
            Agrees(n) => return self.asks_for(n, true),
            Ends(n) => {
                let it = agree(&self.desk, &self.wish(n));
                return self.desk.tries(|cx| again(cx, &it)).is_ok();
            }
            Closes(n) => {
                let its = self.tabs[n - 1].take().expect("just seen");
                self.desk.does(|cx| {
                    ["child", "next"].iter().for_each(|row| _ = lets_go(cx, &format!("{row}.{n}")));
                    cx.model[Probe].unset(&format!("agent.{n}"));
                    activity::forgotten(cx, agent(its));
                });
            }
            Reads => self.desk.holder(|holder| holder.reads().unwrap()),
            Begins(n) => self.desk.there.0.borrow_mut().holder.begins(self.children[n]),
            Fails(n) => self.desk.there.0.borrow_mut().holder.breaks(self.children[n], Step::Program, 2),
            IsOver(n) => {
                let holder = &mut self.desk.there.0.borrow_mut().holder;
                let child = self.children[n];
                if holder.running().contains(&child) {
                    holder.stops(child, Some(0));
                } else {
                    let program = holder.ran.iter().find(|it| it.key == child).unwrap().id();
                    holder.is_killed(program);
                }
            }
            IsSeen(n) if linked => self.desk.holder(|holder| vec![holder.says(self.children[n])]),
            IsSeen(n) => drop(self.desk.there.0.borrow_mut().holder.says(self.children[n])),
            Resumes(n) => {
                let child = self.children[n];
                let to = if self.writes[&child] == ONE { TWO } else { ONE };
                self.writes.insert(child, to);
                let there: Vec<_> = self.children.iter().filter(|other| **other != child && self.writes[other] == to).copied().collect();
                self.may.extend(there.into_iter().flat_map(|other| [(child, other), (other, child)]));
                if let Some(its) = self.known(child) {
                    self.copies();
                    says(&mut self.desk, its.local.get(), child, to);
                    self.is_old.remove(&child);
                }
                self.came.insert("a harness leads it elsewhere");
            }
            LinkGoes(arrive) => self.desk.cuts(arrive),
            LinkComes => self.desk.attaches(),
            HolderDies => {
                if linked {
                    self.desk.holder_dies()
                } else {
                    self.desk.there.0.borrow_mut().holder.dies()
                }
                self.holder_died = true;
                self.lacks();
            }
            CoreDies => self.next_core(testing::Ends::Killed),
            PowerGoes => self.next_core(testing::Ends::PowerCut),
            PutBack => {
                self.next_core(testing::Ends::PutBack);
                if self.desk.there.0.borrow().store.get(&row_of_the_first()).is_none_or(|row| row != UNREADABLE) {
                    self.unread.clear();
                }
                self.is_old = self.children.iter().copied().collect();
                self.agents = self.tabs.iter().flatten().copied().max().unwrap_or(0);
                self.lacks();
                self.came.insert("an older store is put back");
            }
            Unread => {
                let its = self.desk.model()[Harnesses].started.get(&agent(1)).unwrap();
                self.unread.extend(its.runs.iter().chain(&its.begins).map(|its| its.child));
                let mut world = self.desk.there.0.borrow_mut();
                let row = (row_of_the_first(), UNREADABLE.to_string());
                world.on_drive.extend([row.clone()]);
                world.store.extend([row]);
                drop(world);
                self.next_core(testing::Ends::Killed);
            }
            TimeGoes => self.desk.later(Duration::from_secs(15)),
            Works => self.desk.works("End("),
        }
        true
    }
    fn holds(&mut self, _: Then) {
        let running = self.running();
        for (n, one) in running.iter().enumerate() {
            for other in &running[..n] {
                let is_agreed = self.may.contains(&(*one, *other)) || self.may.contains(&(*other, *one));
                let is_so = self.writes[one] != self.writes[other] || is_agreed || self.given_up.contains(one) || self.given_up.contains(other);
                assert!(is_so, "two programs write into one conversation, and nobody agreed to that");
            }
            assert!(self.is_old.contains(one) || self.given_up.contains(one) || launch::may_run(self.desk.model(), *one) != MayRun::No, "it writes, and is said to be gone");
        }
    }
    /// Whoever wants the conversation gets it, or hears of the one that has it. And once nothing runs any more, everybody gets it.
    fn comes_to_rest(&mut self) {
        for _ in 0..3 {
            for then in [TimeGoes, LinkComes] {
                if self.does(then) {
                    self.holds(then);
                }
            }
            let each = (0..STARTS).flat_map(|n| [Begins(n), IsSeen(n)]).chain([Reads, Works]).collect::<Vec<_>>();
            while let Some(then) = each.iter().find(|then| self.does(**then)) {
                self.holds(*then);
            }
        }
        let (mut running, model) = (self.running(), self.desk.model());
        running.retain(|child| !self.given_up.contains(child));
        let nobody_says_where = |child: &ChildKey| self.is_old.contains(child) || self.unread.contains(child);
        let has_it = |child: &&ChildKey| self.writes[child] == ONE && !nobody_says_where(child) && launch::may_run(model, **child) == MayRun::Yes;
        let it = Wish { size: None, ..wish(9, goes_on(ONE)) };
        let is_asked = question(&self.desk, &it).is_some();
        let expected = if running.iter().any(|child| has_it(&child)) {
            Some(ErrorCode::StillRunning)
        } else if is_asked || running.iter().any(nobody_says_where) {
            assert!(self.holder_died || !running.is_empty(), "nothing runs, and somebody is asked");
            self.came.insert("nobody will ever know");
            Some(ErrorCode::Busy)
        } else {
            None
        };
        assert_eq!(may(&mut self.desk, &it), expected, "{running:?} run");
        let agreed = agree(&self.desk, &it);
        assert_eq!(may(&mut self.desk, &agreed), expected.filter(|why| *why == ErrorCode::StillRunning), "the user agrees");
        // Of an agent that is forgotten nothing is left, but where nobody knows.
        let model = self.desk.model();
        for (its, row) in model[Harnesses].started.iter() {
            let may_run = row.runs.iter().chain(&row.begins).any(|its| launch::may_run(model, its.child) != MayRun::No);
            assert!(may_run || self.tabs.iter().flatten().any(|there| agent(*there) == *its), "{its} is forgotten, and its row is still there");
        }
        self.next_core(testing::Ends::PowerCut);
        self.desk.attaches();
        for its in [it, self.wish(1), self.wish(2)] {
            let is_unread = its.agent == agent(1) && !self.unread.is_empty();
            assert_eq!((may(&mut self.desk, &its), question(&self.desk, &its)), (is_unread.then_some(ErrorCode::CoreOutdated), None), "nothing runs any more");
        }
    }
    fn came(&self) -> &BTreeSet<&'static str> {
        &self.came
    }
    fn state(&self) -> String {
        let (model, next) = (self.desk.model(), self.desk.core.next_deadline());
        let world = self.desk.there.0.borrow();
        let holder = &world.holder;
        let rows = |table: &BTreeMap<(String, String), String>| {
            let is_the_engines = |name: &str| ["store", "ids", "requests", "let_go"].contains(&name);
            table.iter().filter(|((name, _), _)| !is_the_engines(name)).map(|it| format!("{it:?}\n")).collect::<String>()
        };
        let next = next.map(|at| at.0.saturating_sub(world.now * 1_000_000));
        let mut state = [
            model.engine.epoch().to_string(),
            format!("{:?} {:?} {:?} {:?} {} {next:?}", self.tabs, self.whose, self.given_up, self.lost, self.holder_died),
            format!("{:?} {:?} {:?} {:?}", self.writes, self.may, self.is_old, self.unread),
            format!("{:?}", self.children.iter().map(|child| launch::may_run(model, *child)).collect::<Vec<_>>()),
            format!("{:?} {} {:?} {:?}", holder.instance(), holder.linked, holder.on_its_way(), holder.unsaid()),
            format!("{:?} {:?} {:?}", holder.starting(), holder.running(), holder.over()),
            format!("{:?}", holder.ran.iter().map(|it| (it.key, it.id(), it.runs)).collect::<Vec<_>>()),
            format!("{:?} {}", world.jobs, world.may_lack),
            rows(&world.store),
            rows(&world.on_drive),
            world.copy.as_ref().map(rows).unwrap_or_default(),
        ]
        .join("\n");
        for (n, child) in self.children.iter().enumerate() {
            state = state.replace(&child.get().to_string(), &format!("start {n}"));
        }
        by_place(&state.replace(model.engine.boot(), "now"))
    }
}

fn finds(first: &[Then], steps: &[Then], deep: usize, never: &[&str]) {
    let all = [
        "the first has it",
        "the next has it",
        "somebody else has it",
        "it is still ending, or nobody knows",
        "nobody will ever know",
        "the user goes on without knowing",
        "somebody else's program goes on",
        "a harness leads it elsewhere",
        "an older store is put back",
        "its own row can't be read",
    ];
    assert_eq!(search(Seen::new, first, steps, deep), all.into_iter().filter(|it| !never.contains(it)).collect());
}

/// The first is on its way, and whatever has it goes: its tab, the link, the holder, the core, the machine.
#[test]
fn one_conversation_never_has_two_programs_whatever_goes_away() {
    whatever_goes_away(4);
}
#[test]
#[ignore = "the same for long: with one step more"]
fn one_conversation_never_has_two_programs_with_one_step_more() {
    whatever_goes_away(5);
}
fn whatever_goes_away(deep: usize) {
    let steps = &[
        Starts(1),
        Starts(2),
        Agrees(2),
        Closes(1),
        Reads,
        Begins(0),
        Begins(1),
        Fails(0),
        IsSeen(0),
        Resumes(0),
        LinkGoes(0),
        LinkGoes(1),
        LinkComes,
        HolderDies,
        CoreDies,
        PowerGoes,
        PutBack,
        Unread,
        TimeGoes,
        Works,
    ];
    finds(&[Starts(1)], steps, deep, &[]);
}
/// The first runs. It ends, is started again or goes elsewhere, and the other tab wants the conversation all the time.
#[test]
fn whoever_starts_again_waits_for_the_old_program_and_so_does_everybody_else() {
    whoever_starts_again(3, &[]);
}
#[test]
#[ignore = "the same for long: with two steps more"]
fn whoever_starts_again_waits_with_two_steps_more_too() {
    whoever_starts_again(5, &[]);
}
fn whoever_starts_again(deep: usize, never: &[&str]) {
    let steps = &[
        Starts(1),
        Starts(2),
        Agrees(2),
        Ends(1),
        Closes(1),
        Reads,
        Begins(1),
        Fails(1),
        IsOver(0),
        IsOver(1),
        IsSeen(0),
        IsSeen(1),
        Resumes(0),
        Resumes(1),
        LinkGoes(1),
        LinkComes,
        HolderDies,
        CoreDies,
        PutBack,
        Unread,
        TimeGoes,
        Works,
    ];
    finds(&[Starts(1), Reads, Begins(0), IsSeen(0)], steps, deep, never);
}
