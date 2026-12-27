//! Tabs that want programs, and everything that can come between, in every order.
//!
//! A state is what the core, its store, the holder and the system hold, whatever the names are. From each state that was found,
//! every step is tried once. **What there is to judge by comes from the made-up holder and system alone:** which programs ran, as
//! which process, and how they ended. With that, every word that an owner or somebody who waits was told has to be so. Then the
//! disturbance ends, and every start has to come to its end.
//!
//! All steps together would be too many. So there are four searches, each from where it begins to get interesting, with the steps
//! that can disturb each other there. **Not covered:** more than two tabs or three starts, a service (`proofs`), and steps of two
//! searches in one order: a full disk while two programs start, say.

use std::{
    collections::{BTreeMap, BTreeSet},
    panic::AssertUnwindSafe,
    sync::Mutex,
};

use deckhand_protocol::{
    id::RequestId,
    message::{CoreMessage, Final, Finally, Finished, ResultMessage, Said},
};

use super::*;
use crate::{engine::testing::holder::Ran, launch::to_end::Ending, probe::Probe};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Then {
    /// Somebody asks for a program for tab 1 or 2, and waits until it runs.
    Starts(usize),
    /// The same for tab 1, which has one. It keeps that, with its screen, until the new one runs.
    Again,
    /// The tab goes, with all that it has.
    Closes(usize),
    /// The holder reads the next that it was told.
    Reads,
    /// It hasn't room for it.
    TurnsAway,
    // What becomes of the first, second or third start. Nobody has heard of it yet, neither the holder nor the core.
    Begins(usize),
    Fails(usize),
    IsOver(usize),
    /// The holder sees how it is. If there is a link, the core hears it.
    IsSeen(usize),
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
    /// A worker is through with ending a program.
    Works,
    /// The agent may nothing any more, or may again.
    Rights,
}
use Then::*;
/// So many starts there are at most in one order.
const STARTS: usize = 3;

struct Seen {
    desk: Desk,
    user: Someone,
    /// Every start that there was, in its order.
    children: Vec<ChildKey>,
    /// Which start is to take the place of which.
    replaces: BTreeMap<ChildKey, ChildKey>,
    /// How each that somebody wants stood after the step before.
    stood: BTreeMap<ChildKey, How>,
    /// Who waits for which.
    waits: BTreeMap<RequestId, ChildKey>,
    /// What the owner of each was told last.
    told: BTreeMap<ChildKey, String>,
    /// Those of which somebody was told that they never ran.
    never_ran: BTreeSet<ChildKey>,
    /// Those that ran when their holder died, before it could tell anybody which process that is. Nobody can end them.
    unknown: BTreeSet<ChildKey>,
    /// Those that were sent to a holder that died, and of which nobody had heard by then what became of them.
    not_said: BTreeSet<ChildKey>,
    /// Those of which `may_run` has said that there is none and never will be.
    is_none: BTreeSet<ChildKey>,
    /// What came about, in short.
    came: BTreeSet<&'static str>,
}
impl Seen {
    fn new(keeps: bool) -> Self {
        let mut desk = desk();
        if keeps {
            desk.does(|cx| cx.model[Probe].set("keeps", "1"));
        }
        let user = desk.window();
        Self {
            desk,
            user,
            children: vec![],
            replaces: BTreeMap::new(),
            stood: BTreeMap::new(),
            waits: BTreeMap::new(),
            told: BTreeMap::new(),
            never_ran: BTreeSet::new(),
            unknown: BTreeSet::new(),
            not_said: BTreeSet::new(),
            is_none: BTreeSet::new(),
            came: BTreeSet::new(),
        }
    }
    fn has(&self, row: &str) -> Option<ChildKey> {
        self.desk.model()[Probe].row(row).map(|key| ChildKey::new(key.parse().unwrap()).unwrap())
    }
    fn of_tab(&self, n: usize) -> Vec<ChildKey> {
        [format!("child.{n}"), format!("next.{n}")].iter().filter_map(|row| self.has(row)).collect()
    }
    fn owned(&self) -> BTreeSet<ChildKey> {
        [1, 2].into_iter().flat_map(|n| self.of_tab(n)).collect()
    }
    /// What the system knows of a start's program.
    fn ran(&self, child: ChildKey) -> Option<Ran> {
        self.desk.there.0.borrow().holder.ran.iter().find(|it| it.key == child).cloned()
    }

    fn asks_for(&mut self, row: &str) -> bool {
        let old = self.has("child.1").filter(|_| row == "next.1");
        let id = self.desk.runs(&mut self.user, &format!("start {row}"));
        match &self.desk.hears(&mut self.user)[..] {
            [CoreMessage::Result(ResultMessage { id: of, result: Said::Pending(_), .. })] if *of == id => {
                let child = self.has(row).expect("somebody waits for it");
                self.children.push(child);
                self.replaces.extend(old.map(|old| (child, old)));
                self.waits.insert(id, child);
                true
            }
            [CoreMessage::Result(ResultMessage { id: of, result: Said::Final(Finally { answer: Final::Refused(_) }), .. })] if *of == id => {
                assert_eq!(self.has(row), None, "it was refused, and began");
                false
            }
            other => panic!("{other:?}"),
        }
    }
    fn next_core(&mut self, how: Ends) {
        self.desk.restart(how);
        knows(&mut self.desk);
        // (whoever waited hears from the engine what became of that: `engine/proofs`)
        self.waits.clear();
        self.user = self.desk.window();
    }
    /// A tab that is started again has its old program, or how that ended, until the new one runs. `heard_of`: the first word of
    /// each in this step.
    fn old_ones_stay(&mut self, then: Then, heard_of: &BTreeMap<ChildKey, String>) {
        let stands: BTreeMap<_, _> = self.desk.model()[Launches].starts.iter().map(|(child, start)| (*child, start.how)).collect();
        // (a new core has what the drive has)
        if !matches!(then, Closes(_) | CoreDies(_) | PowerGoes) {
            let holder = &self.desk.there.0.borrow().holder;
            let told = |word: &str| self.replaces.iter().filter(|(new, _)| heard_of.get(new).is_some_and(|it| it == word)).map(|(_, old)| *old).collect::<BTreeSet<_>>();
            for old in self.replaces.values().filter(|old| !told("runs").contains(old)) {
                let Some(stood) = self.stood.get(old) else { continue };
                let stays = stands.get(old).is_some_and(|stands| stands == stood || !matches!(stood, How::Over(_)));
                assert!(stays && !holder.forgot.contains(old) && !holder.on_its_way().contains(&Asked::Release(*old)), "the new one doesn't run, and the old one goes");
                if told("over").contains(old) {
                    self.came.insert(REPLACED);
                }
            }
        }
        self.stood = stands;
    }
    /// (That it was the very owner that has it, `probe` judges.)
    fn owner_hears(&mut self, child: ChildKey, how: &str) {
        let ran = self.ran(child);
        let holder = &self.desk.there.0.borrow().holder;
        let has_it = [holder.starting(), holder.running(), holder.over()].concat().contains(&child);
        let (is_so, came) = match how.split_once(' ').unwrap() {
            ("runs", _) => (ran.is_some_and(|it| how == format!("runs {} {}", it.id().pid, it.id().started)), "it runs"),
            ("failed", _) => (ran.is_none(), "it never ran"),
            ("over", "None") => (!has_it, "nobody knows how it went"),
            _ => (ran.is_some_and(|it| !it.runs && how == format!("over Some(Code({}))", it.code.unwrap())), "it is over"),
        };
        assert!(is_so, "its owner is told: {how}");
        self.came.insert(came);
        if came == "it never ran" {
            self.never_ran.insert(child);
        }
        let before = self.told.insert(child, how.into());
        let goes_on = |before: &String| before == how || before.starts_with("runs") && how.starts_with("over");
        assert!(before.as_ref().is_none_or(goes_on), "its owner was told {before:?} before {how}");
    }
}
impl World for Seen {
    fn came(&self) -> &BTreeSet<&'static str> {
        &self.came
    }
    type Then = Then;
    fn can(&self, then: Then) -> bool {
        let world = self.desk.there.0.borrow();
        let holder = &world.holder;
        let is_one_of = |all: Vec<ChildKey>, n: usize| self.children.get(n).is_some_and(|child| all.contains(child));
        match then {
            // (it makes no difference which of the two is the first)
            Starts(n) => (n - 1..STARTS).contains(&self.children.len()) && self.of_tab(n).is_empty(),
            Again => self.children.len() < STARTS && self.of_tab(1).len() == 1 && self.has("child.1").is_some(),
            Closes(n) => !self.of_tab(n).is_empty(),
            Reads => holder.unread() > 0,
            TurnsAway => matches!(holder.on_its_way().first(), Some(Asked::Spawn(_))),
            Begins(n) | Fails(n) => is_one_of(holder.starting(), n),
            IsOver(n) => is_one_of(holder.ran.iter().filter(|it| it.runs).map(|it| it.key).collect(), n),
            IsSeen(n) => is_one_of(holder.unsaid(), n),
            LinkGoes(arrive) => holder.linked && arrive <= holder.unread(),
            LinkComes => !holder.linked,
            Works => !world.jobs.is_empty(),
            HolderDies | CoreDies(_) | PowerGoes | DiskFull | TimeGoes | Rights => true,
        }
    }
    /// `false`: that can't be now, or it was refused.
    fn does(&mut self, then: Then) -> bool {
        if !self.can(then) {
            return false;
        }
        let linked = self.desk.there.0.borrow().holder.linked;
        let desk = &mut self.desk;
        match then {
            Starts(_) | Again => return self.asks_for(&if let Starts(n) = then { format!("child.{n}") } else { "next.1".into() }),
            Closes(n) => {
                let all = self.of_tab(n);
                self.desk.does(|cx| {
                    ["child", "next"].iter().for_each(|row| cx.model[Probe].unset(&format!("{row}.{n}")));
                    all.into_iter().for_each(|child| let_go(cx, child));
                });
            }
            Reads => desk.holder(|holder| holder.reads().unwrap()),
            TurnsAway => desk.holder(|holder| vec![holder.turns_away(Code::NoRoom)]),
            Begins(n) => desk.there.0.borrow_mut().holder.begins(self.children[n]),
            Fails(n) => desk.there.0.borrow_mut().holder.breaks(self.children[n], At::Program, 2),
            IsOver(n) => {
                let holder = &mut desk.there.0.borrow_mut().holder;
                if holder.running().contains(&self.children[n]) {
                    holder.stops(self.children[n], Some(n as i32));
                } else {
                    let program = holder.ran.iter().find(|it| it.key == self.children[n]).unwrap().id();
                    holder.is_killed(program);
                }
            }
            IsSeen(n) if linked => desk.holder(|holder| vec![holder.says(self.children[n])]),
            // (the next list says it)
            IsSeen(n) => drop(desk.there.0.borrow_mut().holder.says(self.children[n])),
            LinkGoes(arrive) => desk.cuts(arrive),
            LinkComes => desk.attaches(),
            HolderDies => {
                let was_told = |child: &ChildKey| self.told.get(child).is_some_and(|told| told.starts_with("runs"));
                self.unknown.extend(desk.there.0.borrow().holder.running().into_iter().filter(|child| !was_told(child)));
                let is_open = |child: &&ChildKey| !was_told(child) && !self.never_ran.contains(child) && may_run(desk.model(), **child) != MayRun::No;
                self.not_said.extend(self.children.iter().filter(is_open));
                if linked { desk.holder_dies() } else { desk.there.0.borrow_mut().holder.dies() }
            }
            CoreDies(arrives) => {
                if arrives {
                    desk.there.0.borrow_mut().holder.cut(usize::MAX);
                }
                if !self.desk.owes_nothing() {
                    self.told.clear(); // it was told, and the disk hadn't taken it yet
                }
                self.next_core(Ends::Killed);
            }
            PowerGoes => {
                self.told.clear(); // the same
                self.not_said.clear(); // (nothing outlives that)
                self.next_core(Ends::PowerCut);
            }
            DiskFull => {
                let mut world = desk.there.0.borrow_mut();
                world.trouble = if world.trouble.is_some() { None } else { Some(Refusal::new(ErrorCode::DiskFull, "The disk is full.")) };
            }
            TimeGoes => desk.later(WAIT),
            Works => {
                desk.works("End(");
                self.came.insert("ended by a worker");
            }
            Rights => {
                let nothing = policy::rights_of(desk.model(), &AgentId::here(AGENT)).is_none();
                may(desk, nothing);
            }
        }
        true
    }

    /// What was said since, and all that has to be so at every moment. `then` came just before.
    fn holds(&mut self, then: Then) {
        let mut heard_of = BTreeMap::new();
        for said in heard(&mut self.desk) {
            let (child, how) = said.split_once(' ').unwrap();
            let child = ChildKey::new(child.parse().unwrap()).unwrap();
            self.owner_hears(child, how);
            heard_of.entry(child).or_insert(how.split(' ').next().unwrap().to_string());
        }
        self.old_ones_stay(then, &heard_of);
        for said in self.desk.hears(&mut self.user) {
            let CoreMessage::Finished(Finished { id, answer, .. }) = said else { panic!("{said:?}") };
            let child = self.waits.remove(&id).expect("one answer to each who waits");
            let told = self.told.get(&child).map_or("", |told| told.split(' ').next().unwrap());
            let is_full = self.desk.there.0.borrow().trouble.is_some();
            let (is_so, came) = match answer {
                Final::Ok(_) => (self.ran(child).is_some(), "whoever waits hears that it runs"),
                // (it had begun, so nobody is told that nothing came of it)
                Final::Refused(why) if why.refusal.code() == ErrorCode::Interrupted => match told {
                    "" => (then == TimeGoes, "nobody waits for ever"),
                    "over" => (true, "whoever waits hears that it is over"),
                    _ => (is_full, "whoever waits hears that the disk is full"),
                },
                Final::Refused(_) => (told == "failed", "whoever waits hears that it never ran"),
            };
            assert!(is_so, "not so: {came} (its owner: {told:?})");
            self.came.insert(came);
        }
        assert!(then != TimeGoes || self.waits.is_empty(), "somebody still waits: {:?}", self.waits);

        let (world, model) = (self.desk.there.0.borrow(), self.desk.model());
        let ran: BTreeMap<_, _> = world.holder.ran.iter().map(|it| (it.key, it)).collect();
        assert_eq!(ran.len(), world.holder.ran.len(), "one start, and two programs");
        assert!(!ran.keys().any(|child| self.never_ran.contains(child)), "somebody was told that it never ran");
        for (child, start) in model[Launches].starts.iter() {
            let good = start.token.as_ref().and_then(|it| tokens::get(model, it)).map(|it| &it.good);
            let is_for = |programs: &[ProcessId]| matches!(good, Some(Good::Inside(bound)) if bound.iter().eq(programs));
            assert!(
                match start.how {
                    How::Sent | How::Starts => is_for(&[]),
                    // (a new core takes it back if the program is gone)
                    How::Runs(program) => ran.get(child).is_some_and(|it| it.id() == program && (is_for(&[program]) || good.is_none() && !it.runs)),
                    How::Over(_) => good.is_none(),
                },
                "{:?}, and its token is good {good:?}",
                start.how
            );
        }
        for it in &world.holder.ran {
            let has_token = tokens::get(model, &tokens::hash(&secret(&it.launch))).is_some();
            assert!(!has_token || model[Launches].get(it.key).is_some(), "a token of a start that nobody wants");
        }
        for it in world.holder.ran.iter().filter(|it| it.runs) {
            let is_in = |table: &str| world.store.contains_key(&(table.into(), it.key.get().to_string()));
            assert!(is_in("starts") || is_in("to_end"), "a program runs of which nothing is written down");
        }
        // Once there is none, there never is.
        self.is_none.extend(self.children.iter().filter(|child| may_run(model, **child) == MayRun::No));
        assert!(!world.holder.ran.iter().any(|it| it.runs && self.is_none.contains(&it.key)), "there is none, they say, and it runs");
        // Whoever wants a start has it, and nobody else.
        let owned = self.owned();
        assert_eq!(model[Launches].starts.iter().map(|(child, _)| *child).collect::<BTreeSet<_>>(), owned);
        for child in owned {
            assert!(world.on_drive.contains_key(&("starts".into(), child.get().to_string())), "the holder was told, and the drive doesn't know of it");
        }
    }

    /// The disturbance is over: every start has its end, and every program its owner.
    fn comes_to_rest(&mut self) {
        self.desk.there.0.borrow_mut().trouble = None;
        // (long enough for whoever looks twice)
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
        let owned = self.owned();
        let all_ran = {
            let (world, model) = (self.desk.there.0.borrow(), self.desk.model());
            let holder = &world.holder;
            let of = |runs: bool| model[Launches].starts.iter().filter(|(_, it)| matches!(it.how, How::Runs(_)) == runs).map(|(child, _)| *child).collect::<BTreeSet<_>>();
            let runs: BTreeSet<_> = holder.ran.iter().filter(|it| it.runs && !self.unknown.contains(&it.key)).map(|it| it.key).collect();
            assert_eq!(runs, of(true), "what runs is what somebody owns");
            assert!(of(false).iter().all(|child| matches!(model[Launches].get(*child).unwrap().how, How::Over(_))), "somebody waits for ever");
            assert!(holder.starting().is_empty() && holder.over().iter().all(|child| owned.contains(child)), "the holder keeps something for nobody");
            assert!(world.jobs.is_empty() && self.waits.is_empty() && self.desk.owes_nothing(), "somebody still has something to do");
            // Of each it is certain by now, but where its holder took that along.
            for child in &self.children {
                let runs = holder.ran.iter().any(|it| it.key == *child && it.runs);
                let is_so = match may_run(model, *child) {
                    MayRun::Yes => runs && !self.unknown.contains(child),
                    MayRun::No => !runs,
                    MayRun::NobodyKnows => self.not_said.contains(child),
                };
                assert!(is_so, "it runs: {runs}, and they say {:?}", may_run(model, *child));
            }
            holder.ran.clone()
        };
        // Its token lets in whatever runs, also after another core came, and nobody else.
        for it in all_ran {
            let token = secret(&it.launch);
            let another = ProcessId { started: it.id().started + 1, ..it.id() };
            assert_eq!([it.id(), another].map(|who| gets_in(&mut self.desk, &token, &[who]).is_ok()), [it.runs && !self.unknown.contains(&it.key), false], "{:?} gets in", it.id());
        }
    }

    /// All that can matter for what comes, with each start by its number.
    fn state(&self) -> String {
        let model = self.desk.model();
        let world = self.desk.there.0.borrow();
        let holder = &world.holder;
        let rows = |table: &BTreeMap<(String, String), String>| {
            let is_the_engines = |name: &str| ["store", "ids", "requests", "let_go"].contains(&name);
            table.iter().filter(|((name, _), _)| !is_the_engines(name)).map(|it| format!("{it:?}\n")).collect::<String>()
        };
        let now = world.now * 1_000_000;
        let mut state = [
            model.engine.epoch().to_string(),
            format!("{:?} {:?}", [self.of_tab(1), self.of_tab(2)], policy::rights_of(model, &AgentId::here(AGENT)).is_some()),
            format!("{:?} {:?} {:?} {:?} {:?}", self.waits.values(), self.told, self.never_ran, self.unknown, self.not_said),
            format!("{:?}", model[Launches].starts.iter().collect::<Vec<_>>()),
            format!(
                "{:?}",
                model[Launches].endings.iter().map(|(child, it)| (child, if let Ending::Waits(until) = it { Ending::Waits(Moment(until.0.saturating_sub(now))) } else { *it })).collect::<Vec<_>>()
            ),
            format!("{:?} {} {:?} {:?}", holder.instance(), holder.linked, holder.on_its_way(), holder.unsaid()),
            format!("{:?} {:?} {:?}", holder.starting(), holder.running(), holder.over()),
            format!("{:?}", holder.ran.iter().map(|it| (it.key, it.id(), it.runs, it.code)).collect::<Vec<_>>()),
            format!("{} {:?} {} {}", world.trouble.is_some(), world.jobs, world.may_lack, self.desk.owes_nothing()),
            rows(&world.store),
            rows(&world.on_drive),
        ]
        .join("\n");
        for (n, child) in self.children.iter().enumerate() {
            state = state.replace(&child.get().to_string(), &format!("start {n}"));
        }
        by_place(&state.replace(model.engine.boot(), "now"))
    }
}
/// (A token and an epoch of the store are others each time: here each is its place among all of them.)
pub(crate) fn by_place(state: &str) -> String {
    let is_token = |word: &str| [16, 64].contains(&word.len()) && word.bytes().all(|it| it.is_ascii_hexdigit());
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

struct Search {
    /// Whether a tab stays when its program is over.
    keeps: bool,
    first: &'static [Then],
    steps: &'static [Then],
    deep: usize,
    /// What can't come about with these. All else has to.
    never: &'static [&'static str],
}
/// What owners are told, whoever waits, and one more. (`holds` says when each of these is so.)
const CAN_COME: [&str; 11] = [
    "it runs",
    "it never ran",
    "it is over",
    "nobody knows how it went",
    "whoever waits hears that it runs",
    "whoever waits hears that it never ran",
    "whoever waits hears that it is over",
    "whoever waits hears that the disk is full",
    "nobody waits for ever",
    "ended by a worker",
    REPLACED,
];
const REPLACED: &str = "a new one is over, and the old one stays";
impl Search {
    fn runs(&self) {
        let came = search(|| Seen::new(self.keeps), self.first, self.steps, self.deep);
        assert_eq!(came, CAN_COME.into_iter().filter(|it| !self.never.contains(it)).collect());
    }
}

/// Where one thing comes after the other, for `search`.
pub(crate) trait World {
    type Then: Copy + std::fmt::Debug + Send + Sync;
    fn can(&self, then: Self::Then) -> bool;
    /// `false`: that can't be now, or it was refused.
    fn does(&mut self, then: Self::Then) -> bool;
    /// All that has to be so at every moment. `then` came just before.
    fn holds(&mut self, then: Self::Then);
    /// The disturbance is over, and everything has to come to its end.
    fn comes_to_rest(&mut self);
    /// All that can matter for what comes, with each start by its number.
    fn state(&self) -> String;
    /// What came about, in short.
    fn came(&self) -> &BTreeSet<&'static str>;
}
/// From each state that was found, every step is tried once, `deep` of them one after the other. `first`: what has come already. What
/// came about.
pub(crate) fn search<W: World>(new: impl Fn() -> W + Sync, first: &[W::Then], steps: &[W::Then], deep: usize) -> BTreeSet<&'static str> {
    let found: Mutex<(BTreeSet<String>, BTreeSet<&'static str>)> = Mutex::default();
    // If this order can be and leads to something new, everything has to come to its end from there. And these can be next.
    let after = |then: &Vec<W::Then>| -> Vec<Vec<W::Then>> {
        let mut world = new();
        for it in first.iter().chain(then) {
            if !world.does(*it) {
                assert!(!then.is_empty(), "{it:?} can't be at the beginning");
                found.lock().unwrap().1.extend(world.came());
                return vec![];
            }
            world.holds(*it);
        }
        if !found.lock().unwrap().0.insert(world.state()) {
            return vec![];
        }
        let next = steps.iter().filter(|it| world.can(**it)).map(|it| [&then[..], &[*it]].concat()).collect();
        world.comes_to_rest();
        found.lock().unwrap().1.extend(world.came());
        next
    };
    let after = |then: &Vec<W::Then>| std::panic::catch_unwind(AssertUnwindSafe(|| after(then))).unwrap_or_else(|_| panic!("in this order: {first:?}, {then:?}"));
    let mut orders = vec![vec![]];
    for _ in 0..=deep {
        let each = orders.len().div_ceil(std::thread::available_parallelism().map_or(1, usize::from)).max(1);
        orders = std::thread::scope(|scope| {
            let parts: Vec<_> = orders.chunks(each).map(|part| scope.spawn(move || part.iter().flat_map(after).collect::<Vec<_>>())).collect();
            parts.into_iter().flat_map(|part| part.join().expect("see above")).collect()
        });
    }
    let (states, came) = found.into_inner().unwrap();
    println!("{} states", states.len());
    came
}

/// One tab, from nothing: whoever goes away, and whatever was on its way then.
#[test]
fn whoever_goes_away_no_program_runs_twice_or_without_an_owner() {
    whoever_goes_away(4, &["whoever waits hears that the disk is full", REPLACED]);
}
#[test]
#[ignore = "the same for long: with one step more"]
fn whoever_goes_away_with_one_step_more_too() {
    whoever_goes_away(5, &["whoever waits hears that the disk is full", REPLACED]);
}
fn whoever_goes_away(deep: usize, never: &'static [&'static str]) {
    let steps = &[Starts(1), Closes(1), Reads, Begins(0), Fails(0), IsOver(0), IsSeen(0), LinkGoes(0), LinkGoes(1), LinkComes, HolderDies, CoreDies(false), CoreDies(true), PowerGoes, TimeGoes, Works];
    for first in [&[][..], &[Starts(1), Reads, Begins(0)]] {
        Search { keeps: false, first, steps, deep, never }.runs();
    }
}
/// Two programs are on their way. Either can begin, be heard of and end first, and either can be given up first.
#[test]
fn whichever_of_two_programs_comes_first_each_owner_hears_of_its_own() {
    let steps = &[Reads, Begins(0), Begins(1), Fails(0), Fails(1), IsOver(0), IsOver(1), IsSeen(0), IsSeen(1), Closes(1), TimeGoes, LinkGoes(0), LinkComes];
    let never = &["nobody knows how it went", "whoever waits hears that it is over", "whoever waits hears that the disk is full", REPLACED];
    Search { keeps: false, first: &[Starts(1), Starts(2)], steps, deep: 6, never }.runs();
}
/// A tab keeps its old screen until the new program runs: it has two of them for that long.
#[test]
fn a_tab_that_is_started_again_has_its_old_program_until_the_new_one_runs() {
    let steps = &[Again, Closes(1), Reads, Begins(1), Fails(1), IsOver(0), IsOver(1), IsSeen(0), IsSeen(1), LinkGoes(1), LinkComes, HolderDies, CoreDies(false), PowerGoes, TimeGoes, Works];
    let never = &["whoever waits hears that the disk is full"];
    Search { keeps: true, first: &[Starts(1), Reads, Begins(0), IsSeen(0)], steps, deep: 5, never }.runs();
}
/// The disk is full, the holder has no room, and the agent may nothing any more.
#[test]
fn whatever_is_refused_meanwhile_every_start_has_its_end() {
    whatever_is_refused_meanwhile(5, &["nobody knows how it went", "whoever waits hears that it is over", REPLACED]);
}
#[test]
#[ignore = "the same for long: with one step more"]
fn whatever_is_refused_meanwhile_with_one_step_more_too() {
    whatever_is_refused_meanwhile(6, &["nobody knows how it went", REPLACED]);
}
fn whatever_is_refused_meanwhile(deep: usize, never: &'static [&'static str]) {
    let steps = &[Starts(1), Closes(1), Reads, TurnsAway, Begins(0), Fails(0), IsOver(0), IsSeen(0), LinkGoes(0), LinkComes, CoreDies(true), DiskFull, TimeGoes, Works, Rights];
    Search { keeps: false, first: &[], steps, deep, never }.runs();
}
