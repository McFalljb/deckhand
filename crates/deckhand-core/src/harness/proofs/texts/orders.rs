//! Texts for an agent, and everything that can come between two steps of one, in every order.
//!
//! As in `launch/proofs/orders.rs`, whose `search` this is. **It is judged by what the program behind the terminal got,** in which the text
//! and the keys can be told apart: no text is there twice unless the user wanted that, never half of one, never Enter of Deckhand's own
//! behind somebody else's key or in answer to a question, and none is lost without a word, nor is a word about one wrong.

use std::collections::{BTreeMap, BTreeSet};

use proptest::{collection::vec, prelude::*};

use super::*;
use crate::{
    engine::io::Event,
    launch::proofs::orders::{World, search},
    terminal::{self, Stands, testing::end_of_input},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Then {
    Gives,
    /// The user types a key.
    Types,
    /// The user presses Enter.
    Submits,
    /// Its program asks something, or was answered elsewhere. The hook comes, or only its own word on its terminal.
    Asks(bool),
    /// It begins a turn by itself, or ends the one that runs.
    Works,
    /// It takes no pastes any more, or again.
    Mode,
    Clears,
    Replaced,
    /// It doesn't read what is typed, or does again.
    Full,
    /// So many of the frames that the holder was sent still arrive.
    CoreDies(usize),
    LinkLost(usize),
    LinkBack,
    /// There is no room on the link, or there is again.
    NoRoom,
    /// The holder refuses whatever is typed, or takes it again.
    Refuses,
    DiskFull,
    /// The next thing that is due is done, whenever that is.
    TimeGoes,
    /// A hook that says what it has done comes, later than that. Or it never comes.
    HookComes,
    HookIsLost,
    SendsFirst,
    DropsAll,
}
use Then::*;
/// So many texts there are at most in one order.
const TEXTS: usize = 2;
const NAMES: [&str; TEXTS] = ["ONE", "TWO"];

struct Seen {
    seat: Seat,
    given: Vec<HeldId>,
    /// All that was said of each, by every core.
    said: BTreeMap<u64, Vec<How>>,
    /// So much of what this core has said is in there.
    heard: usize,
    /// How often the user wanted one typed again that may have been there.
    again: BTreeMap<u64, usize>,
    /// What each program got before, whole.
    before: Vec<String>,
    /// How many bytes of the input before that the judge has looked at.
    judged: usize,
    /// Hooks that haven't come: each prompt, and when the program read it.
    hooks: Vec<(u64, String)>,
    /// A turn runs, and whether anybody has said so.
    works: bool,
    is_known: bool,
    /// Its question came by a hook.
    by_hook: bool,
    /// Which the user wanted typed, whatever they have there themselves.
    forced: BTreeSet<&'static str>,
    is_full: bool,
    /// A key that no store has yet, for the disk is full. If the core is killed then, the next one can't know of it: the plan says so (§3.4).
    has_lost_key: bool,
    has_mode: bool,
    /// What was so of the program when the core typed: up to which byte of its input. What comes after that nobody can take back.
    then: Vec<(usize, bool)>,
    came: BTreeSet<&'static str>,
}
impl Seen {
    fn new() -> Self {
        Self {
            seat: Seat::new(),
            given: vec![],
            said: BTreeMap::new(),
            heard: 0,
            again: BTreeMap::new(),
            before: vec![],
            judged: 0,
            hooks: vec![],
            works: false,
            is_known: false,
            by_hook: false,
            forced: BTreeSet::new(),
            is_full: false,
            has_lost_key: false,
            has_mode: true,
            then: vec![],
            came: BTreeSet::new(),
        }
    }
    /// By all that it has said it is in its line, and takes a text.
    fn is_ready(&self) -> bool {
        !self.seat.asks && !self.is_known && self.has_mode
    }
    /// Whatever was typed since then was typed while the program was like this.
    fn typed_while(&mut self, is_ready: bool) {
        let Some(end) = end_of_input(self.seat.desk.model(), self.seat.child) else { return };
        // (what was on its way over a link that is gone never came)
        self.then.iter_mut().for_each(|(to, _)| *to = (*to).min(end as usize));
        self.then.push((end as usize, is_ready));
    }
    fn is_linked(&self) -> bool {
        self.seat.desk.there.0.borrow().holder.linked
    }
    fn refuses(&self) -> bool {
        self.seat.desk.there.0.borrow().holder.input_held.is_some()
    }
    fn was_ready(&self, at: usize) -> bool {
        self.then.iter().find(|(end, _)| *end > at).is_some_and(|(_, is)| *is)
    }
    fn name(&self, id: u64) -> &'static str {
        NAMES[self.given.iter().position(|it| it.1.get() == id).expect("somebody gave it")]
    }
    /// The program reads what there is for it, if it reads, and does as it is told.
    fn reads(&mut self) {
        let is_ready = self.is_ready();
        self.seat.desk.holder(|holder| holder.reads_all());
        self.typed_while(is_ready);
        if self.is_full {
            return;
        }
        let got = self.seat.got();
        // Before it answers: what of this is Deckhand's own? (The user's keys are `k`, and their Enter is `\n\r`, which no text has.)
        let mut rest = &got[self.judged..];
        while !rest.is_empty() {
            let done = got.len() - rest.len();
            if let Some(paste) = rest.strip_prefix("\x1b[200~") {
                let is_drafted = got[..done].ends_with('k');
                assert!(!is_drafted || NAMES.iter().any(|name| paste.starts_with(name) && self.forced.contains(name)), "it went into what the user types");
                assert!(paste.contains("\x1b[201~"), "half a paste");
                assert!(self.was_ready(done), "it was typed where it can't be read");
                rest = paste.split_once("\x1b[201~").unwrap().1;
            } else if let Some(after) = rest.strip_prefix('\r') {
                assert!(got[..done].ends_with("\x1b[201~"), "Enter comes behind something else than a text");
                assert!(self.was_ready(done), "Enter answers a question, or goes into a turn");
                self.came.insert("Enter is typed");
                rest = after;
            } else {
                let its = rest.strip_prefix("\n\r").or(rest.strip_prefix('k')).expect("nobody else types");
                rest = its;
            }
        }
        self.judged = got.len();
        let (sent, asked) = (self.seat.sent.len(), self.seat.asks);
        self.seat.reads();
        self.typed_while(is_ready);
        if asked && !self.seat.asks {
            self.is_answered();
            self.typed_while(self.is_ready());
        }
        for line in &self.seat.sent[sent..] {
            let line = line.trim_matches('\n').to_string();
            // (an empty one begins nothing)
            if !line.is_empty() {
                self.works = true;
                self.hooks.push((self.seat.desk.there.0.borrow().now * 1_000_000, line));
            }
        }
    }
    fn is_answered(&mut self) {
        self.seat.prints("\x1b]7501;state=idle\x07");
        if self.by_hook {
            self.seat.question(false);
        }
    }
    fn rests(&mut self, by: Duration) {
        let is_ready = self.is_ready();
        self.seat.desk.later(by);
        self.typed_while(is_ready);
    }
    fn hears(&mut self) {
        let told = self.seat.told();
        for (id, how) in &told[self.heard..] {
            self.said.entry(*id).or_default().push(*how);
            self.came.insert(match how {
                How::Taken => "taken",
                How::Dropped => "dropped",
                How::Unsure => "unsure",
            });
        }
        self.heard = told.len();
    }
    fn modes(&self) -> &'static str {
        if self.has_mode { "\x1b[?2004h" } else { "\x1b[?2004l" }
    }
    /// How often this text was typed, for any program.
    fn typed(&self, name: &str) -> usize {
        self.before.iter().chain([&self.seat.got()]).map(|got| got.matches(name).count()).sum()
    }
}
impl World for Seen {
    type Then = Then;
    fn can(&self, then: Then) -> bool {
        let unread = self.seat.desk.there.0.borrow().holder.unread();
        // (with a full disk a report is refused: that is a hook that is lost)
        let is_full = self.seat.desk.there.0.borrow().trouble.is_some();
        match then {
            Clears | HookComes | Works if is_full => false,
            Replaced => self.is_linked() && !self.seat.desk.there.0.borrow().holder.full,
            NoRoom => self.is_linked(),
            LinkBack => !self.is_linked(),
            LinkLost(_) if !self.is_linked() => false,
            Gives => self.given.len() < TEXTS,
            Asks(_) => !self.works,
            Clears => !self.works && !self.seat.asks && self.hooks.is_empty(),
            HookComes | HookIsLost => !self.hooks.is_empty(),
            CoreDies(_) if self.has_lost_key => false,
            CoreDies(arrive) | LinkLost(arrive) => arrive <= unread,
            SendsFirst => !self.seat.waits().is_empty(),
            DropsAll => !self.seat.waits().is_empty(),
            TimeGoes => self.seat.desk.core.next_deadline().is_some(),
            Works => self.hooks.is_empty() && !self.seat.asks,
            Types | Submits | Mode | Full | Refuses | DiskFull => true,
        }
    }
    fn does(&mut self, then: Then) -> bool {
        if !self.can(then) {
            return false;
        }
        let did = self.steps(then);
        self.has_lost_key = !self.seat.desk.owes_nothing() && (self.has_lost_key || matches!(then, Types | Submits));
        self.typed_while(self.is_ready());
        did
    }
    fn holds(&mut self, then: Then) {
        self.hears();
        // (what the core sends now is on its way when the next thing comes. That is so only for whoever loses it)
        if then != TimeGoes {
            self.reads();
            self.hears();
        }
        let waits = self.seat.waits();
        for id in self.given.clone() {
            let (id, name) = (id.1.get(), self.name(id.1.get()));
            let times = self.typed(name);
            assert!(times <= 1 + self.again.get(&id).copied().unwrap_or(0), "{name} was typed {times} times");
            let said = self.said.get(&id).cloned().unwrap_or_default();
            let shown = waits.iter().find(|it| it.starts_with(name));
            assert!(shown.is_some() || !said.is_empty(), "{name} is gone, and nobody was told");
            assert!(!said.contains(&How::Dropped) || shown.is_none(), "{name} was dropped, and is there");
            assert!(said.iter().filter(|how| **how != How::Unsure).count() <= 1, "{said:?}");
            if said.contains(&How::Dropped) {
                assert_eq!(times, 0, "{name} is said to have been dropped, and was typed");
            }
            if said.contains(&How::Taken) {
                let is_sent = |line: &String| line.contains(name);
                assert!(self.seat.sent.iter().any(is_sent), "{name} was never sent off");
            }
            let is_on_its_way = self.seat.tab().held_why == Some(HeldWhy::Sending) || !self.is_quiet();
            if !self.again.contains_key(&id) && shown.is_some_and(|it| !it.ends_with('?')) && !is_on_its_way && waits[0].starts_with(name) {
                assert_eq!(times, 0, "{name} is said to wait, and was typed");
            }
        }
    }
    /// All goes on as it should. The user answers, sends off what stands in the line, and looks at what may be there.
    fn comes_to_rest(&mut self) {
        self.seat.desk.there.0.borrow_mut().trouble = None;
        self.is_full = false;
        if !self.is_linked() {
            self.does(LinkBack);
        }
        if self.seat.desk.there.0.borrow().holder.full {
            self.does(NoRoom);
        }
        if self.refuses() {
            self.does(Refuses);
        }
        if !self.has_mode {
            self.does(Mode);
        }
        // (after a full disk it is tried again every 5 s)
        self.rests(Duration::from_secs(6));
        for _ in 0..12 {
            self.reads();
            self.hears();
            if self.seat.waits().is_empty() && self.seat.may().is_none() && self.hooks.is_empty() {
                break;
            }
            if self.seat.asks {
                self.does(Asks(true));
            }
            while self.does(HookComes) {
                self.hears();
            }
            (self.works, self.is_known) = (false, false);
            self.seat.turn_ends();
            self.seat.prints("\x1b]7501;state=idle\x07");
            self.typed_while(true);
            if !self.seat.line.is_empty() || self.seat.tab().held_why == Some(HeldWhy::UserTyping) {
                self.does(Types);
                self.does(Submits);
                self.reads();
                continue;
            }
            // (first what may be there comes to its end)
            for _ in 0..4 {
                self.holds(HookComes);
                self.rests(Duration::from_millis(100));
                self.reads();
            }
            if self.hooks.is_empty() && self.seat.tab().held_why == Some(HeldWhy::Sending) {
                // (its hook was lost: nobody waits for that for ever)
                self.rests(Duration::from_secs(20));
            }
            let waits = self.seat.waits();
            if self.hooks.is_empty() && waits.first().is_some_and(|it| it.ends_with('?')) {
                self.does(DropsAll);
            }
            self.holds(HookComes);
        }
        self.rests(Duration::from_secs(60));
        assert_eq!((self.seat.waits(), self.seat.may()), (vec![], None), "nothing goes on: {:?}", self.said);
        assert!(self.given.iter().all(|id| self.said.contains_key(&id.1.get())));
        assert!(self.seat.desk.owes_nothing());
        // The order in which they came is that in which they were typed.
        let all = self.before.concat() + &self.seat.got();
        let first = |name: &str| all.find(name);
        if let (Some(one), Some(two)) = (first("ONE"), first("TWO")) {
            assert!(one < two, "the second one came first");
        }
    }
    fn came(&self) -> &BTreeSet<&'static str> {
        &self.came
    }
    fn state(&self) -> String {
        let desk = &self.seat.desk;
        let next = desk.core.next_deadline();
        let world = desk.there.0.borrow();
        let model = desk.model();
        let now = world.now * 1_000_000;
        let next = next.map(|at| at.0.saturating_sub(now));
        let does = activity::does(model, agent(1)).map(|(is, _)| is);
        // (no name and no moment is a difference that matters)
        let ours: Vec<_> = model.harness.held.iter().map(|(id, it)| (self.given.iter().position(|given| given == id), without_moments(&format!("{:?}", it.is)))).collect();
        let lines: Vec<_> = model.harness.lines.iter().map(|(_, line)| (line.draft, line.child == self.seat.child)).collect();
        let breaks = terminal::stands(model, self.seat.child).map(|it| it.breaks);
        let hands: Vec<_> = model.harness.hands.iter().map(|(_, hand)| (Some(hand.breaks) == breaks, hand.at.map(|at| at.0.saturating_sub(now)))).collect();
        // (what the store lacks matters only if there is something)
        let row = |row: &str| serde_json::from_str::<serde_json::Value>(row).map(|row| without_moments(&format!("{} {}", row["is"], row["draft"]))).unwrap();
        let stored: Vec<_> = world.store.iter().filter(|((name, _), _)| ["agent_lines", "held_texts"].contains(&name.as_str()) && !desk.owes_nothing()).map(|(_, it)| row(it)).collect();
        let child = self.seat.child.get().to_string();
        [
            format!("{does:?} {next:?} {:?} {:?} {:?}", self.said, self.again, self.hooks.iter().map(|(at, prompt)| (now - at, prompt)).collect::<Vec<_>>()),
            format!("{ours:?} {lines:?} {stored:?} {hands:?}"),
            format!("{:?} {:?} {} {} {}", self.seat.line, self.seat.sent, self.seat.asks, self.works, self.is_known),
            format!("{} {} {:?} {:?}", format!("{:?}", world.holder.on_its_way()).replace(&child, "its child"), self.is_full, world.trouble.is_some(), self.before.len()),
            format!("{} {} {:?} {}", self.has_mode, self.by_hook, self.forced, self.has_lost_key),
            format!("{} {} {}", world.holder.linked, world.holder.full, world.holder.input_held.is_some()),
            format!("{:?} {:?} {:?}", terminal::stands(model, self.seat.child).map(|it| Stands { breaks: 0, ..it }), end_of_input(model, self.seat.child), self.seat.got()),
        ]
        .join("\n")
    }
}
impl Seen {
    fn steps(&mut self, then: Then) -> bool {
        match then {
            Gives => match self.seat.gives(NAMES[self.given.len()]) {
                Ok(id) if self.seat.desk.model().harness.held.get(&id).is_some() => self.given.push(id),
                // (nothing of that was stored, and whoever asked hears why)
                Ok(_) => {
                    assert!(self.seat.desk.there.0.borrow().trouble.is_some());
                    return false;
                }
                Err(why) => {
                    assert!([ErrorCode::NotNow, ErrorCode::DiskFull].contains(&why.code()), "{why:?}");
                    return false;
                }
            },
            Types => self.seat.types("k"),
            Submits => {
                // (a hook that began in the same moment as something else is the older one)
                self.rests(Duration::from_millis(1));
                self.seat.types("\n\r");
            }
            Asks(by_hook) => {
                self.seat.asks = !self.seat.asks;
                if self.seat.asks {
                    self.by_hook = by_hook;
                    self.seat.prints("\x1b]7501;state=blocked\x07");
                    if by_hook {
                        self.seat.question(true);
                    }
                } else {
                    self.is_answered();
                }
            }
            Works => {
                self.works = !self.works;
                self.is_known = self.works;
                if self.works {
                    self.seat.turn_begins("a loop")
                } else {
                    self.seat.turn_ends()
                }
                // (as with `Submits`: what the program reads next is later than this)
                self.rests(Duration::from_millis(1));
            }
            Mode => {
                self.has_mode = !self.has_mode;
                let modes = self.modes();
                self.seat.prints(modes);
            }
            Clears => {
                self.seat.line.clear();
                self.seat.clears();
                self.came.insert("another conversation begins");
            }
            Replaced => {
                let child = self.seat.child;
                self.before.push(self.seat.got());
                ends(&mut self.seat.desk, child);
                self.hears();
                self.seat.desk.does(|cx| _ = probe::closes(cx, "child.1"));
                let is_full = self.seat.desk.there.0.borrow_mut().trouble.take();
                self.seat.child = runs(&mut self.seat.desk, &wish(1, Talk::New));
                (self.seat.read, self.judged, self.seat.line, self.seat.asks) = (0, 0, String::new(), false);
                self.then.clear();
                (self.hooks, self.works, self.is_known, self.is_full, self.has_mode) = (vec![], false, false, false, true);
                self.seat.has_terminal();
                self.seat.prints("\x1b[?2004h");
                self.seat.talk += 1;
                self.seat.begins_talk();
                self.seat.desk.there.0.borrow_mut().trouble = is_full;
                self.came.insert("another program takes its place");
            }
            Full => self.is_full = !self.is_full,
            CoreDies(arrive) => {
                (0..arrive).for_each(|_| _ = self.seat.desk.there.0.borrow_mut().holder.reads());
                self.seat.desk.there.0.borrow_mut().trouble = None;
                let modes = self.modes();
                self.seat.next_core(false, modes);
                self.heard = 0;
                self.came.insert("the core ends");
            }
            LinkLost(arrive) => {
                self.seat.desk.cuts(arrive);
                self.came.insert("the link is lost");
            }
            LinkBack => self.seat.desk.attaches(),
            NoRoom => {
                let is_full = !self.seat.desk.there.0.borrow().holder.full;
                self.seat.desk.there.0.borrow_mut().holder.full = is_full;
                if !is_full {
                    self.seat.desk.happens(terminal::holder_has_room);
                }
            }
            Refuses => {
                let refuses = !self.refuses();
                self.seat.desk.there.0.borrow_mut().holder.input_held = refuses.then_some(0);
                // (it says how it stands once its program has read something)
                if !refuses && self.is_linked() {
                    let child = self.seat.child;
                    self.seat.desk.holder(|holder| vec![holder.says(child)]);
                }
            }
            DiskFull => {
                let mut world = self.seat.desk.there.0.borrow_mut();
                world.trouble = if world.trouble.is_none() { Some(Refusal::new(ErrorCode::DiskFull, "The disk is full.")) } else { None };
            }
            TimeGoes => {
                self.reads();
                // (what is due at once belongs to it, until something is typed)
                for nth in 0..4 {
                    let Some(next) = self.seat.desk.core.next_deadline().map(|at| at.0.div_ceil(1_000_000)) else { break };
                    {
                        let mut world = self.seat.desk.there.0.borrow_mut();
                        if nth > 0 && (next > world.now || world.holder.unread() > 0) {
                            break;
                        }
                        world.now = world.now.max(next);
                    }
                    self.seat.desk.turn(Event::Deadline);
                }
            }
            HookComes => {
                let (at, prompt) = self.hooks.remove(0);
                self.is_known = true;
                self.seat.hook_of(Some(at), false, vec![Fact::TurnBegan(TurnBeganFact::of(&prompt))]);
            }
            HookIsLost => drop(self.hooks.remove(0)),
            SendsFirst => {
                let first = self.seat.tab().held.unwrap()[0].clone();
                if self.seat.sends_first().is_err() {
                    return false;
                }
                self.forced.extend(NAMES.iter().find(|name| **name == first.text.as_str()));
                let id = self.given[NAMES.iter().position(|name| *name == first.text.as_str()).unwrap()].1.get();
                if first.maybe_there {
                    *self.again.entry(id).or_default() += 1;
                    self.came.insert("the user has one typed again");
                }
            }
            DropsAll => {
                if self.seat.drops_all().is_err() {
                    return false;
                }
            }
        }
        true
    }
    /// The program has read all.
    fn is_quiet(&self) -> bool {
        let is_read = terminal::stands(self.seat.desk.model(), self.seat.child).is_some_and(|stands| stands.is_read);
        is_read && self.seat.desk.there.0.borrow().holder.unread() == 0
    }
}
/// When Enter was typed is no difference that matters: what comes then has its own time.
fn without_moments(state: &str) -> String {
    let mut parts = state.split("clock");
    let first = parts.next().unwrap_or_default().to_string();
    parts.fold(first, |all, part| all + "clock" + part.trim_start_matches(|it: char| !it.is_ascii_alphabetic() && it != '}'))
}

const CAN_COME: [&str; 9] =
    ["Enter is typed", "taken", "dropped", "unsure", "another conversation begins", "another program takes its place", "the core ends", "the link is lost", "the user has one typed again"];
/// `first`: with what an order can begin. The rest is every order of so many of `steps`.
fn finds(first: &[(&[Then], usize)], steps: &[Then], never: &[&str]) {
    let came: BTreeSet<_> = first.iter().flat_map(|(first, deep)| search(Seen::new, first, steps, *deep)).collect();
    assert_eq!(came, CAN_COME.into_iter().filter(|it| !never.contains(it)).collect());
}

#[test]
fn whatever_the_user_and_the_program_do_no_text_goes_where_it_shouldnt() {
    let steps = &[Types, Submits, Asks(true), Asks(false), Works, Mode, TimeGoes, HookComes, HookIsLost, SendsFirst, DropsAll];
    let never = &["another conversation begins", "another program takes its place", "the core ends", "the link is lost"];
    finds(&[(&[Gives], 5), (&[Gives, TimeGoes, Types], 3)], steps, never);
}
const ALL_ENDS: [Then; 18] =
    [Gives, Types, Submits, Asks(true), Clears, Replaced, Full, NoRoom, Refuses, CoreDies(0), CoreDies(1), LinkLost(0), LinkLost(1), LinkBack, DiskFull, TimeGoes, HookComes, SendsFirst];
#[test]
fn whatever_ends_or_lasts_every_text_is_accounted_for() {
    finds(&[(&[Gives], 4), (&[Full, Gives], 3), (&[Gives, TimeGoes], 3), (&[Gives, TimeGoes, Types], 3)], &ALL_ENDS, &[]);
}
proptest! {
    #![proptest_config(ProptestConfig { cases: ProptestConfig::default().cases / 4, max_shrink_iters: 2_000, ..ProptestConfig::default() })]
    /// Longer than whoever tries them all can go.
    #[test]
    fn in_long_orders_every_text_is_accounted_for(steps in vec(prop_oneof![3 => Just(TimeGoes), 2 => Just(Gives), 2 => Just(HookComes), 1 => Just(Works), 1 => Just(DropsAll), 12 => proptest::sample::select(ALL_ENDS.to_vec())], 5..40)) {
        let mut world = Seen::new();
        for then in steps {
            if world.does(then) {
                world.holds(then);
            }
        }
        world.comes_to_rest();
    }
}
