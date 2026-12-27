//! Texts for an agent, and everything that can come between two steps of one, in every order.
//!
//! As in `launch/proofs/orders.rs`, whose `search` this is. **It is judged by what the holder has for the program behind the terminal,** in
//! which the text and the keys can be told apart. No text is there twice unless the user wanted that, never half of one, never in what the
//! user types, never Enter of Deckhand's own behind anything but its text, or into a question. None is lost without a word, nor is a word
//! about one wrong. **And no line is taken for empty in which something stands.**
//!
//! What is sent arrives in a step of its own (`Arrives`), and the program reads it and the core hears so in another (`Reads`).

use std::collections::{BTreeMap, BTreeSet};

use proptest::{collection::vec, prelude::*};

use super::*;
use crate::{
    engine::{
        io::Event,
        testing::{
            Table,
            orders::{World, search},
        },
    },
    terminal::{self, testing::end_of_input},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Then {
    Gives,
    /// The user types a key.
    Types,
    /// The user presses Enter.
    Submits,
    /// Its program asks something, or was answered elsewhere. The hook comes, and its terminal says that it works. Or only that says it.
    Asks(bool),
    /// It begins a turn by itself, or ends the one that runs.
    Works,
    /// It takes no pastes any more, or again.
    Mode,
    Clears,
    Replaced,
    /// The holder takes what is on its way.
    Arrives,
    /// The program reads all that there is, and the core hears so.
    Reads,
    /// What is still on its way is lost.
    CoreDies,
    LinkLost,
    LinkBack,
    /// There is no room on the link, or there is again.
    NoRoom,
    /// The holder refuses whatever is typed, or takes it again.
    Refuses,
    DiskFull,
    /// A copy is made of the store, and put back later, when the clock on the wall was set back.
    Copies,
    PutBack,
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
    /// The program, once it has read all that the holder has for it. That is judged up to here.
    ahead: Program,
    judged: usize,
    /// So many bytes the user has typed for this program.
    keys: usize,
    given: Vec<HeldId>,
    /// Those of which the store that was put back knows nothing.
    forgotten: BTreeSet<HeldId>,
    /// All that was said of each since then, by every core. So much of what this core has said is in there.
    said: BTreeMap<u64, Vec<How>>,
    heard: usize,
    /// What the user was shown under each revision.
    lists: BTreeMap<Count, Vec<String>>,
    /// How often the user wanted one typed again that may have been there.
    again: BTreeMap<u64, usize>,
    /// What each program got before, whole.
    before: Vec<String>,
    /// Hooks that haven't come: each prompt, and when the program read it.
    hooks: Vec<(u64, String)>,
    /// A turn runs, and whether anybody has said so.
    works: bool,
    is_known: bool,
    /// Its question came by a hook.
    by_hook: bool,
    /// Which the user wanted typed, whatever they have there themselves.
    forced: BTreeSet<&'static str>,
    /// A key that no store has yet, for the disk is full. If the core is killed then, the next one can't know of it: the plan says so (§3.4).
    has_lost_key: bool,
    has_mode: bool,
    /// What was so of the program when the core typed: up to which byte of its input. What comes after that nobody can take back.
    then: Vec<(usize, bool)>,
    /// The program emptied its line itself when so much had been typed for it. An Enter that was on its way then comes behind nothing.
    cleared: usize,
    /// And what had been said by then, and whether a turn ran.
    copy: (Table, BTreeMap<u64, Vec<How>>, bool),
    came: BTreeSet<&'static str>,
}
impl Seen {
    fn new() -> Self {
        let seat = Seat::new();
        let copy = seat.desk.there.0.borrow().store.clone();
        Self {
            seat,
            ahead: Program::default(),
            judged: 0,
            keys: 0,
            given: vec![],
            forgotten: BTreeSet::new(),
            said: BTreeMap::new(),
            heard: 0,
            lists: BTreeMap::new(),
            again: BTreeMap::new(),
            before: vec![],
            hooks: vec![],
            works: false,
            is_known: false,
            by_hook: false,
            forced: BTreeSet::new(),
            has_lost_key: false,
            has_mode: true,
            then: vec![],
            cleared: 0,
            copy: (copy, BTreeMap::new(), false),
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
    fn is_out_of_room(&self) -> bool {
        self.seat.desk.there.0.borrow().holder.full
    }
    fn refuses(&self) -> bool {
        self.seat.desk.there.0.borrow().holder.input_held.is_some()
    }
    /// The program has read whatever the holder has for it.
    fn is_read(&self) -> bool {
        self.seat.read == self.seat.got().len()
    }
    fn now(&self) -> u64 {
        self.seat.desk.there.0.borrow().now * 1_000_000
    }
    fn name(&self, id: u64) -> &'static str {
        NAMES[self.given.iter().position(|it| it.1.get() == id).expect("somebody gave it")]
    }
    /// What has arrived. (The user's keys are `k`, and their Enter is `\n\r`, which no text has. The rest is Deckhand's own.)
    fn judges(&mut self) {
        if self.is_read() && self.judged == self.seat.read {
            self.ahead = self.seat.program.clone();
        }
        let got = self.seat.got();
        while self.judged < got.len() {
            let rest = &got[self.judged..];
            let paste = rest.strip_prefix("\x1b[200~");
            let count = if paste.is_some() { rest.find("\x1b[201~").expect("half a paste") + 6 } else { 1 + usize::from(rest.starts_with("\n\r")) };
            if paste.is_some() || rest.starts_with('\r') {
                let was_ready = self.then.iter().find(|(end, _)| *end > self.judged).is_some_and(|(_, is)| *is);
                assert!(was_ready, "it was typed where it can't be read, or answers a question");
            }
            if let Some(paste) = paste {
                let is_forced = NAMES.iter().any(|name| paste.starts_with(name) && self.forced.contains(name));
                assert!(self.ahead.line.is_empty() || is_forced, "it went into {:?}", self.ahead.line);
            } else if rest.starts_with('\r') {
                let is_cleared = self.ahead.line.is_empty() && self.judged < self.cleared;
                assert!(is_cleared || NAMES.iter().any(|name| self.ahead.line.ends_with(name)), "Enter comes behind {:?}", self.ahead.line);
                self.came.insert("Enter is typed");
            }
            self.ahead.takes(&rest[..count]);
            self.judged += count;
        }
    }
    fn reads(&mut self) {
        let (sent, asked, is_ready) = (self.seat.sent.len(), self.seat.asks, self.is_ready());
        self.seat.reads();
        self.typed_while(is_ready);
        if asked && !self.seat.asks {
            self.is_answered();
        }
        for line in &self.seat.program.sent[sent..] {
            let line = line.trim_matches('\n').to_string();
            // (an empty one begins nothing)
            if !line.is_empty() {
                self.works = true;
                self.hooks.push((self.now(), line));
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
    fn asks(&self) -> &'static str {
        if self.by_hook { "\x1b]7501;state=working\x07" } else { "\x1b]7501;state=blocked\x07" }
    }
    /// How often this text was typed, for any program.
    fn typed(&self, name: &str) -> usize {
        self.before.iter().chain([&self.seat.got()]).map(|got| got.matches(name).count()).sum()
    }
    /// So many of the user's bytes the holder has.
    fn keys_there(&self) -> usize {
        self.seat.got().matches('k').count() + 2 * self.seat.got().matches("\n\r").count()
    }
}
impl World for Seen {
    type Then = Then;
    fn can(&self, then: Then) -> bool {
        // (with a full disk a report is refused: that is a hook that is lost. Of a question that only a hook tells of, nobody knows then)
        let is_full = self.seat.desk.there.0.borrow().trouble.is_some();
        match then {
            Clears | HookComes | Works | Copies if is_full => false,
            Asks(true) if is_full && !self.seat.asks => false,
            Replaced => self.is_linked() && !self.is_out_of_room(),
            NoRoom | LinkLost => self.is_linked(),
            LinkBack => !self.is_linked(),
            Gives => self.given.len() < TEXTS,
            // (it reads what there is before it does something else)
            Asks(_) => !self.works && self.is_read(),
            Clears => !self.works && !self.seat.asks && self.hooks.is_empty() && self.is_read(),
            HookComes | HookIsLost => !self.hooks.is_empty(),
            CoreDies => !self.has_lost_key,
            Arrives => self.seat.desk.there.0.borrow().holder.unread() > 0,
            Reads => self.seat.desk.there.0.borrow().holder.unread() > 0 || !self.is_read(),
            SendsFirst | DropsAll => !self.seat.waits().is_empty(),
            TimeGoes => self.seat.desk.core.next_deadline().is_some(),
            Works => self.hooks.is_empty() && !self.seat.asks,
            // (nor does an older store know of such a question)
            PutBack => !(self.seat.asks && self.by_hook),
            Types | Submits | Mode | Refuses | DiskFull | Copies => true,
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
    fn holds(&mut self, _: Then) {
        self.hears();
        self.judges();
        let model = self.seat.desk.model();
        if composer::draft_of(model, agent(1), self.seat.child) == Draft::None {
            assert_eq!((self.ahead.line.as_str(), self.keys - self.keys_there()), ("", 0), "its line is taken for empty");
        }
        if !self.is_known && matches!(activity::does(model, agent(1)), Some((ActivityState::Working(_), _))) {
            assert!(self.seat.got().contains("\x1b[201~\r"), "it is said to work, and nobody has begun anything");
        }
        let (waits, revision) = (self.seat.waits(), self.seat.tab().held_revision);
        if let Some(revision) = revision {
            assert_eq!(*self.lists.entry(revision).or_insert_with(|| waits.clone()), waits, "two lists have the revision {revision}");
        }
        let is_quiet = self.is_read() && self.seat.desk.there.0.borrow().holder.unread() == 0 && self.is_linked();
        let is_on_its_way = self.seat.tab().held_why == Some(HeldWhy::Sending) || !is_quiet;
        for id in self.given.iter().filter(|id| !self.forgotten.contains(id)) {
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
                assert!(self.ahead.sent.iter().any(|line| line.contains(name)), "{name} was never sent off");
            }
            if !self.again.contains_key(&id) && shown.is_some_and(|it| !it.ends_with('?')) && !is_on_its_way && waits[0].starts_with(name) {
                assert_eq!(times, 0, "{name} is said to wait, and was typed");
            }
        }
    }
    /// All goes on as it should. The user answers, sends off what stands in the line, and looks at what may be there.
    fn comes_to_rest(&mut self) {
        self.seat.desk.there.0.borrow_mut().trouble = None;
        for (is_so, ends) in [(!self.is_linked(), LinkBack), (self.is_out_of_room(), NoRoom), (self.refuses(), Refuses), (!self.has_mode, Mode)] {
            if is_so {
                self.does(ends);
            }
        }
        // (after a full disk it is tried again every 5 s)
        self.rests(Duration::from_secs(6));
        for _ in 0..12 {
            self.does(Reads);
            self.holds(Reads);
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
            self.rests(Duration::from_millis(1));
            self.seat.turn_ends();
            self.seat.prints("\x1b]7501;state=idle\x07");
            self.typed_while(true);
            if !self.seat.line.is_empty() || composer::draft_of(self.seat.desk.model(), agent(1), self.seat.child) == Draft::Begun {
                self.does(Types);
                self.does(Submits);
                continue;
            }
            // (first what may be there comes to its end)
            for _ in 0..4 {
                self.does(Reads);
                self.holds(Reads);
                self.rests(Duration::from_millis(100));
            }
            self.does(Reads);
            if self.hooks.is_empty() && self.seat.tab().held_why == Some(HeldWhy::Sending) {
                // (its hook was lost: nobody waits for that for ever)
                self.rests(Duration::from_secs(20));
            }
            if self.hooks.is_empty() && self.seat.tab().held_why == Some(HeldWhy::MaybeThere) {
                self.does(DropsAll);
                self.does(Types);
                self.does(Submits);
            }
            self.holds(Reads);
        }
        self.rests(Duration::from_secs(60));
        assert_eq!((self.seat.waits(), self.seat.may()), (vec![], None), "nothing goes on: {:?}", self.said);
        assert!(self.given.iter().all(|id| self.said.contains_key(&id.1.get()) || self.forgotten.contains(id)));
        assert!(self.seat.desk.owes_nothing());
        // The order in which they came is that in which they were typed.
        let all = self.before.concat() + &self.seat.got();
        if let (Some(one), Some(two)) = (all.find("ONE"), all.find("TWO")) {
            assert!(one < two, "the second one came first");
        }
    }
    fn came(&self) -> &BTreeSet<&'static str> {
        &self.came
    }
    fn state(&self) -> String {
        let desk = &self.seat.desk;
        let (now, model, due, owes_nothing) = (self.now(), desk.model(), desk.core.next_deadline(), desk.owes_nothing());
        let world = desk.there.0.borrow();
        let ahead = |at: Moment| at.0.saturating_sub(now) / 1_000_000;
        let does = activity::does(model, agent(1)).map(|(is, _)| is);
        let hands: Vec<_> = model[Harnesses].hands.iter().map(|(_, hand)| hand.map(ahead)).collect();
        let sends: Vec<_> = model[Harnesses].enters.iter().map(|(_, (end, _))| end).collect();
        let of = |table: &Table| table.iter().filter(|((name, _), _)| ["agent_lines", "held_texts"].contains(&name.as_str())).map(|(_, row)| row.clone()).collect::<Vec<_>>();
        // (what the store lacks matters only if there is something)
        let stored = if owes_nothing { vec![] } else { of(&world.store) };
        let hooks: Vec<_> = self.hooks.iter().map(|(at, prompt)| ((now - at) / 1_000_000, prompt)).collect();
        let (lines, held): (Vec<_>, Vec<_>) = (model[Harnesses].lines.iter().map(|(_, line)| line.draft).collect(), model[Harnesses].held.iter().map(|(_, it)| it.is).collect());
        let all = [
            format!("{does:?} {:?} {:?} {:?} {hooks:?}", due.map(ahead), self.said.values().collect::<Vec<_>>(), self.again.values().collect::<Vec<_>>()),
            format!("{:?} {held:?} {lines:?} {hands:?} {sends:?} {stored:?} {:?} {}", self.seat.waits(), of(&self.copy.0), self.forgotten.len()),
            format!("{:?} {:?} {} {} {} {}", self.seat.program, self.seat.read, self.keys, self.works, self.is_known, self.cleared),
            format!("{:?} {:?} {:?}", world.holder.on_its_way(), world.trouble.is_some(), self.before),
            format!("{} {} {:?} {} {:?}", self.has_mode, self.by_hook, self.forced, self.has_lost_key, (world.holder.linked, world.holder.full, world.holder.input_held)),
            format!("{:?} {:?} {:?}", terminal::stands(model, self.seat.child), end_of_input(model, self.seat.child), self.seat.got()),
        ];
        without_names(&all.join("\n"))
    }
}
impl Seen {
    fn steps(&mut self, then: Then) -> bool {
        match then {
            Gives => match self.seat.gives(NAMES[self.given.len()]) {
                Ok(id) if self.seat.desk.model()[Harnesses].held.get(&id).is_some() => self.given.push(id),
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
            Types | Submits => {
                // (a hook that began in the same moment as something else is the older one)
                self.rests(Duration::from_millis(1));
                let keys = if then == Types { "k" } else { "\n\r" };
                self.seat.types(keys);
                self.keys += keys.len();
            }
            Asks(by_hook) => {
                self.seat.program.asks = !self.seat.asks;
                if self.seat.asks {
                    self.by_hook = by_hook;
                    self.seat.prints(self.asks());
                    if by_hook {
                        self.seat.question(true);
                    }
                } else {
                    self.is_answered();
                }
            }
            Works => {
                self.rests(Duration::from_millis(1));
                self.works = !self.works;
                self.is_known = self.works;
                let fact = if self.works { Fact::TurnBegan(TurnBeganFact::of("a loop")) } else { Fact::TurnEnded(TurnEndedFact { how: Some(TurnEnd::Finished), message: None, result: None }) };
                self.seat.hook_of(Some(self.now()), false, vec![fact]);
                self.rests(Duration::from_millis(1));
            }
            Mode => {
                self.has_mode = !self.has_mode;
                self.seat.prints(if self.has_mode { "\x1b[?2004h" } else { "\x1b[?2004l" });
            }
            Clears => {
                self.seat.program.line.clear();
                self.cleared = end_of_input(self.seat.desk.model(), self.seat.child).map_or(0, |end| end as usize);
                self.seat.clears();
                self.came.insert("another conversation begins");
            }
            Replaced => {
                let child = self.seat.child;
                self.before.push(self.seat.got());
                ends(&mut self.seat.desk, child);
                self.hears();
                self.seat.desk.does(|cx| _ = lets_go(cx, "child.1"));
                let is_full = self.seat.desk.there.0.borrow_mut().trouble.take();
                self.seat.child = runs(&mut self.seat.desk, &wish(1, Talk::New));
                // (what the one before had sent off stays so)
                self.ahead = Program { sent: std::mem::take(&mut self.ahead.sent), ..Program::default() };
                (self.seat.read, self.seat.program, self.judged, self.keys) = (0, self.ahead.clone(), 0, 0);
                (self.then, self.cleared) = (vec![], 0);
                (self.hooks, self.works, self.is_known, self.has_mode) = (vec![], false, false, true);
                self.seat.has_terminal();
                self.seat.prints("\x1b[?2004h");
                self.seat.talk += 1;
                self.seat.begins_talk();
                // (an older one would know nothing of this program, and then nobody goes on with it)
                self.copy = (self.seat.desk.there.0.borrow().store.clone(), self.said.clone(), self.is_known);
                self.seat.desk.there.0.borrow_mut().trouble = is_full;
                self.came.insert("another program takes its place");
            }
            Arrives => self.seat.desk.holder(|holder| holder.reads_all()),
            Reads => self.reads(),
            CoreDies | PutBack => {
                let how = if then == CoreDies { Ends::Killed } else { Ends::PutBack };
                {
                    let mut world = self.seat.desk.there.0.borrow_mut();
                    (world.trouble, world.copy) = (None, Some(self.copy.0.clone()));
                    world.wall -= if then == PutBack { 60_000 } else { 0 };
                }
                self.seat.starts_again(how);
                (self.heard, self.keys) = (0, self.keys_there());
                if then == PutBack {
                    let model = self.seat.desk.model();
                    self.forgotten = self.given.iter().filter(|id| model[Harnesses].held.get(id).is_none()).copied().collect();
                    self.is_known = self.copy.2 || matches!(activity::does(model, agent(1)), Some((ActivityState::Working(_), _)));
                    self.said = self.copy.1.clone();
                    self.came.insert("an older store is put back");
                }
                self.came.insert("the core ends");
            }
            LinkLost => {
                self.seat.desk.cuts(0);
                self.came.insert("the link is lost");
            }
            // (the holder sends at once what was printed meanwhile)
            LinkBack => self.seat.attaches(),
            NoRoom => {
                let is_full = !self.is_out_of_room();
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
            Copies => self.copy = (self.seat.desk.there.0.borrow().store.clone(), self.said.clone(), self.is_known),
            // (what is due at once belongs to it, until something is typed)
            TimeGoes => {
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
                let first = self.seat.waits()[0].clone();
                if self.seat.sends_first().is_err() {
                    return false;
                }
                let nth = NAMES.iter().position(|name| *name == first.trim_end_matches('?')).unwrap();
                self.forced.insert(NAMES[nth]);
                if first.ends_with('?') {
                    *self.again.entry(self.given[nth].1.get()).or_default() += 1;
                    self.came.insert("the user has one typed again");
                }
            }
            DropsAll => return self.seat.drops_all().is_ok(),
        }
        true
    }
}
/// Which name or moment it is makes no difference: long numbers go.
fn without_names(state: &str) -> String {
    state.split_inclusive(|sign: char| !sign.is_ascii_hexdigit()).map(|part| if part.len() > 7 && part.contains(|sign: char| sign.is_ascii_digit()) { "#" } else { part }).collect()
}

const CAN_COME: [&str; 10] = [
    "Enter is typed",
    "taken",
    "dropped",
    "unsure",
    "another conversation begins",
    "another program takes its place",
    "the core ends",
    "the link is lost",
    "an older store is put back",
    "the user has one typed again",
];
/// `first`: with what an order can begin. The rest is every order of so many of `steps`.
fn finds(first: &[(&[Then], usize)], steps: &[Then], never: &[&str]) {
    let came: BTreeSet<_> = first.iter().flat_map(|(first, deep)| search(Seen::new, first, steps, *deep)).collect();
    assert_eq!(came, CAN_COME.into_iter().filter(|it| !never.contains(it)).collect());
}
/// A paste is there and read. Then Enter is on its way, too.
const PASTED: [Then; 3] = [Gives, TimeGoes, Reads];
const ENTERED: [Then; 4] = [Gives, TimeGoes, Reads, TimeGoes];

#[test]
fn whatever_the_user_and_the_program_do_no_text_goes_where_it_shouldnt() {
    whatever_they_do(3);
}
#[test]
#[ignore = "the same for long: with one step more"]
fn whatever_they_do_with_one_step_more_no_text_goes_where_it_shouldnt() {
    whatever_they_do(4);
}
fn whatever_they_do(deep: usize) {
    let steps = &[Types, Submits, Asks(true), Asks(false), Works, Mode, Reads, TimeGoes, HookComes, HookIsLost, SendsFirst, DropsAll];
    let never = &["another conversation begins", "another program takes its place", "the core ends", "the link is lost", "an older store is put back"];
    finds(&[(&[Gives], deep), (&[Types, Reads, Asks(true)], deep - 1), (&PASTED, deep - 1), (&ENTERED, deep - 1)], steps, never);
}
const ALL_ENDS: [Then; 18] = [Gives, Types, Submits, Asks(true), Works, Clears, Replaced, Arrives, Reads, CoreDies, LinkLost, LinkBack, NoRoom, Refuses, DiskFull, PutBack, TimeGoes, SendsFirst];
#[test]
fn whatever_ends_or_lasts_every_text_is_accounted_for() {
    whatever_ends_or_lasts(1, &["the user has one typed again"]);
}
#[test]
#[ignore = "the same for long: with two steps more"]
fn whatever_ends_or_lasts_every_text_is_accounted_for_too() {
    whatever_ends_or_lasts(3, &[]);
}
fn whatever_ends_or_lasts(deep: usize, never: &[&str]) {
    // (the last one: over what the user has begun)
    finds(&[(&[], deep), (&[Gives, Copies], deep), (&PASTED, deep), (&ENTERED, deep), (&[Types, Submits], deep), (&[Types, Reads, Gives, SendsFirst], deep - 1)], &ALL_ENDS, never);
}
proptest! {
    #![proptest_config(ProptestConfig { cases: ProptestConfig::default().cases / 4, max_shrink_iters: 2_000, ..ProptestConfig::default() })]
    /// Longer than whoever tries them all can go.
    #[test]
    fn in_long_orders_every_text_is_accounted_for(steps in vec(prop_oneof![
        8 => Just(Reads), 5 => Just(TimeGoes), 2 => Just(Gives), 2 => Just(HookComes),
        5 => proptest::sample::select(vec![Works, DropsAll, Copies, Mode, Asks(false), HookIsLost]),
        18 => proptest::sample::select(ALL_ENDS.to_vec()),
    ], 5..50)) {
        let mut world = Seen::new();
        for then in steps {
            if world.does(then) {
                world.holds(then);
            }
        }
        world.comes_to_rest();
    }
}
