//! Two tabs that want one conversation, and everything that can come between, in every order.
//!
//! As in `launch/proofs/orders.rs`: from each state that was found, every step is tried once, and **what there is to judge by comes from
//! the made-up holder and system alone.** They know which programs run and with which conversation each was started. So there are never
//! two, unless the user has said that they go on without knowing; and once all is quiet, whoever is refused is refused for a program that
//! runs. The programs have no terminal: these outlive their holder.

use std::{
    collections::{BTreeMap, BTreeSet},
    panic::AssertUnwindSafe,
    sync::Mutex,
    time::Duration,
};

use super::*;
use crate::{engine::testing, launch::proofs::orders::tokens_by_place};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Then {
    /// Somebody wants a new agent for this tab, or its own to go on. Nobody can be asked.
    Starts(usize),
    /// The same, and the user agrees to what they are asked.
    Agrees(usize),
    /// Its program is to end, and the tab stays.
    Ends(usize),
    Closes(usize),
    Reads,
    // Of the first, second or third start.
    Begins(usize),
    IsOver(usize),
    IsSeen(usize),
    /// So many frames still arrive.
    LinkGoes(usize),
    LinkComes,
    HolderDies,
    CoreDies,
    PowerGoes,
    TimeGoes,
    Works,
}
use Then::*;
const STARTS: usize = 3;
const ONE: &str = "one";

struct Seen {
    desk: Desk,
    /// The agent of each tab.
    tabs: [Option<u64>; 2],
    agents: u64,
    children: Vec<ChildKey>,
    /// Those that the user agreed not to know of.
    given_up: BTreeSet<ChildKey>,
    came: BTreeSet<&'static str>,
}
impl Seen {
    fn new() -> Self {
        Self { desk: desk(), tabs: [None; 2], agents: 0, children: vec![], given_up: BTreeSet::new(), came: BTreeSet::new() }
    }
    fn child(&self, row: &str, tab: usize) -> Option<ChildKey> {
        self.desk.model().probe.row(&format!("{row}.{tab}")).map(|key| ChildKey::new(key.parse().unwrap()).unwrap())
    }
    /// Which run in the conversation, whoever knows of them.
    fn writers(&self) -> Vec<ChildKey> {
        let world = self.desk.there.0.borrow();
        world.holder.ran.iter().filter(|it| it.runs && !self.given_up.contains(&it.key)).map(|it| it.key).collect()
    }
    fn can(&self, then: Then) -> bool {
        let world = self.desk.there.0.borrow();
        let holder = &world.holder;
        let is_one_of = |all: Vec<ChildKey>, n: usize| self.children.get(n).is_some_and(|child| all.contains(child));
        match then {
            Starts(_) | Agrees(_) => self.children.len() < STARTS && holder.linked,
            Ends(n) => self.child("child", n).is_some_and(|child| self.desk.model().launch.get(child).is_some()),
            Closes(n) => self.tabs[n - 1].is_some(),
            Reads => holder.unread() > 0,
            Begins(n) => is_one_of(holder.starting(), n),
            IsOver(n) => is_one_of(holder.ran.iter().filter(|it| it.runs).map(|it| it.key).collect(), n),
            IsSeen(n) => is_one_of(holder.unsaid(), n),
            LinkGoes(arrive) => holder.linked && arrive <= holder.unread(),
            LinkComes => !holder.linked,
            Works => !world.jobs.is_empty(),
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
                let child = self.child("child", n).expect("just seen");
                self.desk.does(|cx| launch::end(cx, child));
            }
            Closes(n) => {
                let its = self.tabs[n - 1].take().expect("just seen");
                self.desk.does(|cx| {
                    ["child", "next"].iter().for_each(|row| _ = probe::closes(cx, &format!("{row}.{n}")));
                    cx.model.probe.unset(&format!("agent.{n}"));
                    activity::forgotten(cx, agent(its));
                });
            }
            Reads => self.desk.holder(|holder| holder.reads().unwrap()),
            Begins(n) => self.desk.there.0.borrow_mut().holder.begins(self.children[n]),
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
            LinkGoes(arrive) => self.desk.cuts(arrive),
            LinkComes => self.desk.attaches(),
            HolderDies if linked => self.desk.holder_dies(),
            HolderDies => self.desk.there.0.borrow_mut().holder.dies(),
            CoreDies | PowerGoes => {
                self.desk.restart(if then == CoreDies { testing::Ends::Killed } else { testing::Ends::PowerCut });
                knows(&mut self.desk);
                // (the drive can lack that a tab was closed)
                self.tabs = [1, 2].map(|n| Some(self.desk.model().probe.row(&format!("agent.{n}"))?.parse().unwrap()));
            }
            TimeGoes => self.desk.later(Duration::from_secs(15)),
            Works => self.desk.works("End("),
        }
        true
    }
    /// `false`: it was refused.
    fn asks_for(&mut self, tab: usize, warned: bool) -> bool {
        let its = self.tabs[tab - 1].unwrap_or(self.agents + 1);
        let it = Wish { agent: agent(its), owner: Owner::Tab(TabId::here(tab as u64)), warned, size: None, ..wish(tab as u64, goes_on(ONE)) };
        // (a tab whose next program is on its way has two, and that is the older's place)
        if self.child("next", tab).is_some() {
            return false;
        }
        let doubts: BTreeSet<_> = self.children.iter().copied().filter(|child| launch::may_run(self.desk.model(), *child) == MayRun::NobodyKnows).collect();
        let is_asked = question(&self.desk, &it).is_some();
        match starts(&mut self.desk, &it) {
            Ok(begun) => {
                assert!(warned || !is_asked, "nobody was asked");
                if is_asked {
                    self.came.insert("the user goes on without knowing");
                    self.given_up.extend(doubts);
                }
                self.agents = self.agents.max(its);
                self.tabs[tab - 1] = Some(its);
                self.children.push(begun.child);
                self.came.insert(if self.children.len() == 1 { "the first has it" } else { "the next has it" });
                true
            }
            Err(why) => {
                assert!(matches!(why.code(), ErrorCode::StillRunning | ErrorCode::Busy), "{why:?}");
                self.came.insert(if why.code() == ErrorCode::StillRunning { "somebody else has it" } else { "it is still ending, or nobody knows" });
                false
            }
        }
    }
    /// What has to be so at every moment.
    fn holds(&mut self) {
        let writers = self.writers();
        assert!(writers.len() <= 1, "two programs write into one conversation");
        let model = self.desk.model();
        for child in writers {
            let row = model.harness.started.iter().find(|(_, row)| row.programs.contains(&child));
            assert!(row.is_some_and(|(_, row)| row.conversation == Some(talk(ONE))), "it writes, and nobody has the conversation");
            assert_ne!(launch::may_run(model, child), MayRun::No, "it writes, and is said to be gone");
        }
    }
    /// The disturbance is over. Whoever wants the conversation then gets it, or hears of the one that has it.
    fn comes_to_rest(&mut self) {
        for _ in 0..3 {
            for then in [TimeGoes, LinkComes] {
                if self.does(then) {
                    self.holds();
                }
            }
            let each = (0..STARTS).flat_map(|n| [Begins(n), IsSeen(n)]).chain([Reads, Works]).collect::<Vec<_>>();
            while each.iter().any(|then| self.does(*then)) {
                self.holds();
            }
        }
        let it = Wish { size: None, ..wish(9, goes_on(ONE)) };
        let refused = may(&mut self.desk, &it);
        let is_known = |child: &ChildKey| launch::may_run(self.desk.model(), *child) == MayRun::Yes;
        let expected = match self.writers().iter().find(|child| is_known(child)) {
            Some(_) => Some(ErrorCode::StillRunning),
            None if question(&self.desk, &it).is_some() => {
                self.came.insert("nobody will ever know");
                Some(ErrorCode::Busy)
            }
            None => None,
        };
        assert_eq!(refused, expected, "{:?} run", self.writers());
        assert_eq!(may(&mut self.desk, &Wish { warned: true, ..it }), expected.filter(|why| *why == ErrorCode::StillRunning), "the user agrees");
        // Of an agent that is forgotten nothing is left, but where nobody knows.
        let model = self.desk.model();
        for (its, row) in model.harness.started.iter() {
            let is_unknown = row.programs.iter().any(|child| launch::may_run(model, *child) == MayRun::NobodyKnows);
            assert!(is_unknown || self.tabs.iter().flatten().any(|there| agent(*there) == *its), "{its} is forgotten, and its row is still there");
        }
    }
    /// All that can matter for what comes, with each start by its number.
    fn state(&self) -> String {
        let (model, world) = (self.desk.model(), self.desk.there.0.borrow());
        let holder = &world.holder;
        let rows = |table: &BTreeMap<(String, String), String>| {
            let is_the_engines = |name: &str| ["store", "ids", "requests", "let_go"].contains(&name);
            table.iter().filter(|((name, _), _)| !is_the_engines(name)).map(|it| format!("{it:?}\n")).collect::<String>()
        };
        let next = self.desk.core.next_deadline().map(|at| at.0.saturating_sub(world.now * 1_000_000));
        let mut state = [
            format!("{:?} {:?} {next:?}", self.tabs, self.given_up),
            format!("{:?}", self.children.iter().map(|child| launch::may_run(model, *child)).collect::<Vec<_>>()),
            format!("{:?} {} {:?} {:?}", holder.instance(), holder.linked, holder.on_its_way(), holder.unsaid()),
            format!("{:?} {:?} {:?}", holder.starting(), holder.running(), holder.over()),
            format!("{:?}", holder.ran.iter().map(|it| (it.key, it.id(), it.runs)).collect::<Vec<_>>()),
            format!("{:?} {}", world.jobs, world.may_lack),
            rows(&world.store),
            rows(&world.on_drive),
        ]
        .join("\n");
        for (n, child) in self.children.iter().enumerate() {
            state = state.replace(&child.get().to_string(), &format!("start {n}"));
        }
        tokens_by_place(&state.replace(model.engine.boot(), "now"))
    }
}

/// All states that were found, and what came about.
type AllFound = Mutex<(BTreeSet<String>, BTreeSet<&'static str>)>;
fn after(first: &[Then], steps: &[Then], then: &[Then], found: &AllFound) -> Vec<Vec<Then>> {
    let mut seen = Seen::new();
    for it in first.iter().chain(then) {
        let did = seen.does(*it);
        seen.holds();
        found.lock().unwrap().1.extend(&seen.came);
        if !did {
            assert!(!then.is_empty(), "{it:?} can't be at the beginning");
            return vec![];
        }
    }
    if !found.lock().unwrap().0.insert(seen.state()) {
        return vec![];
    }
    let next = steps.iter().filter(|it| seen.can(**it)).map(|it| [then, &[*it]].concat()).collect();
    seen.comes_to_rest();
    found.lock().unwrap().1.extend(seen.came);
    next
}
fn search(first: &[Then], steps: &[Then], deep: usize, never: &[&str]) {
    let found = AllFound::default();
    let mut orders = vec![vec![]];
    for _ in 0..=deep {
        let each = orders.len().div_ceil(std::thread::available_parallelism().map_or(1, usize::from)).max(1);
        let after = |then: &Vec<Then>| std::panic::catch_unwind(AssertUnwindSafe(|| after(first, steps, then, &found))).unwrap_or_else(|_| panic!("in this order: {first:?}, {then:?}"));
        orders = std::thread::scope(|scope| {
            let parts: Vec<_> = orders.chunks(each).map(|part| scope.spawn(move || part.iter().flat_map(after).collect::<Vec<_>>())).collect();
            parts.into_iter().flat_map(|part| part.join().expect("see above")).collect()
        });
    }
    let (states, came) = found.into_inner().unwrap();
    println!("{} states", states.len());
    let all = ["the first has it", "the next has it", "somebody else has it", "it is still ending, or nobody knows", "nobody will ever know", "the user goes on without knowing"];
    assert_eq!(came, all.into_iter().filter(|it| !never.contains(it)).collect());
}

/// The first is on its way, and whatever has it goes: its tab, the link, the holder, the core, the machine.
#[test]
fn one_conversation_never_has_two_programs_whatever_goes_away() {
    let steps = &[Starts(2), Agrees(2), Closes(1), Reads, Begins(0), Begins(1), IsSeen(0), LinkGoes(0), LinkGoes(1), LinkComes, HolderDies, CoreDies, PowerGoes, TimeGoes, Works];
    search(&[Starts(1)], steps, 7, &[]);
}
/// The first runs. It ends, is ended or is started again, and the other tab wants the conversation all the time.
#[test]
fn whoever_starts_again_waits_for_the_old_program_and_so_does_everybody_else() {
    let steps = &[Starts(1), Starts(2), Ends(1), Closes(1), Closes(2), Reads, Begins(1), IsOver(0), IsOver(1), IsSeen(0), IsSeen(1), LinkGoes(1), LinkComes, CoreDies, TimeGoes, Works];
    search(&[Starts(1), Reads, Begins(0), IsSeen(0)], steps, 7, &["nobody will ever know", "the user goes on without knowing"]);
}
