//! Two programs that print and ask, in every order with links that are lost, cores that are killed, and a holder that is gone. Beside
//! them stands a small model of what a core has heard: a terminal that reads that at once, and who was to answer which question.

use deckhand_holder_wire::{attach::Attached, frame::Frame, message::ToCore};
use proptest::{
    prelude::*,
    test_runner::{RngAlgorithm, TestRng, TestRunner},
};
use std::collections::BTreeMap;

use super::*;
use crate::{engine::io::FromHolder, launch, probe::Probe, terminal::vt::tests as emulator};

/// The first number is whose.
#[derive(Debug, Clone)]
enum Act {
    Prints(usize, usize),
    /// A question of its own: no other has the same answer.
    Asks(usize),
    Floods(usize),
    Ends(usize),
    /// The core hears what it printed, and how it is.
    Sends(usize),
    Says(usize),
    /// Of what it is sent now only so many frames arrive, and then the link is lost.
    Loses(usize, usize),
    /// The holder reads how far the core has the output, or all that it was told.
    Confirms,
    Reads,
    Attaches,
    NewCore,
    HolderDies,
    Closes(usize),
    /// Whether it takes the terminals long to read.
    Slow(bool),
    Turn,
}
fn act() -> impl Strategy<Value = Act> {
    let of = || 0..2usize;
    prop_oneof![
        8 => (of(), 0..PRINTED.len()).prop_map(|(of, which)| Act::Prints(of, which)),
        8 => of().prop_map(Act::Asks),
        3 => of().prop_map(Act::Floods),
        1 => of().prop_map(Act::Ends),
        10 => of().prop_map(Act::Sends),
        3 => of().prop_map(Act::Says),
        3 => (of(), 0..2usize).prop_map(|(of, arrive)| Act::Loses(of, arrive)),
        8 => Just(Act::Confirms),
        5 => Just(Act::Reads),
        12 => Just(Act::Attaches),
        3 => Just(Act::NewCore),
        1 => (0..4usize).prop_map(|n| if n == 0 { Act::HolderDies } else { Act::Turn }),
        1 => (0..3usize).prop_map(|n| if n < 2 { Act::Closes(n) } else { Act::Turn }),
        3 => any::<bool>().prop_map(Act::Slow),
        5 => Just(Act::Turn),
    ]
}
const PRINTED: &[&str] = &["a line\r\n", "\x1b[1;31mred\x1b[0m\r\n", "\x1b[2J\x1b[H", "\x1b[3", "2mhalf before it\x1b[m", "\u{65e5}\u{672c}\r\n", "\x1b[?1049h\x1b[H", "\x1b[?1049l"];
/// What the holder keeps.
const HELD: usize = 1500;

type Seen = BTreeMap<&'static str, usize>;
const HAS_TO_HAPPEN: [&str; 12] = [
    "something was missing on a new link",
    "something was missing since the holder's list",
    "a question was read again, and not answered",
    "asked with nobody there, and answered",
    "sent on a lost link, and answered on the next",
    "an end came before the last output",
    "read on in a later turn",
    "a core was killed with something unread",
    "closed with something on its way",
    "the holder was gone",
    "it was on a new list that one had ended, and with some output",
    "all that was printed was there again",
];

/// What the core there has heard of one of them.
struct Heard {
    vt: Vt,
    read: u64,
    /// From here on nothing is missing.
    from: u64,
    told: u64,
    /// The holder has said that it has ended, and all was read by then.
    knows_end: bool,
    has_last_line: bool,
}
struct Question {
    from: u64,
    to: u64,
    /// There was no link then.
    alone: bool,
    /// The core that was to answer it.
    by: Option<u64>,
}
struct Program {
    asked: Vec<Question>,
    /// So far any core was sent it, and so far on a link that was lost.
    told: u64,
    lost: u64,
    ended: Option<u64>,
    is_closed: bool,
    was_over: bool,
    heard: Option<Heard>,
}
struct Run<'a> {
    stage: Stage,
    programs: [Program; 2],
    /// The holder that ran them is there.
    lives: bool,
    saw: &'a mut dyn FnMut(usize),
}
impl Run<'_> {
    fn is_linked(&self) -> bool {
        self.stage.desk.there.0.borrow().holder.linked
    }
    fn key(&self, of: usize) -> ChildKey {
        self.stage.key(of as u64 + 1)
    }
    fn of(&self, key: ChildKey) -> usize {
        usize::from(self.key(1) == key)
    }
    /// The holder has it.
    fn has(&self, of: usize) -> bool {
        self.lives && !self.stage.desk.there.0.borrow().holder.forgot.contains(&self.key(of))
    }
    fn printed(&self, of: usize) -> u64 {
        self.stage.desk.there.0.borrow().holder.printed(self.key(of)).len() as u64
    }
    fn prints(&mut self, of: usize, bytes: &[u8]) {
        let key = self.key(of);
        self.stage.desk.there.0.borrow_mut().holder.prints(key, bytes);
    }

    // ---- the model
    fn misses(&mut self, of: usize, to: u64) {
        let Some(heard) = &mut self.programs[of].heard else { return };
        let missing = to - heard.read;
        let count = if missing < 1000 { format!("{missing} B") } else { format!("{} KB", missing / 1000) };
        let _ = heard.vt.feed(format!("\x18\x1b[m\r\n[Deckhand: {count} of the output are missing here]\r\n").as_bytes(), Read::Again, deckhand_protocol::text::Wall::at(0));
        (heard.read, heard.from) = (to, to);
    }
    fn is_listed(&mut self, it: &Attached) {
        for of in 0..2 {
            let key = self.key(of);
            // (nothing of it is there yet, so it begins with what this list says)
            if self.stage.desk.model()[Terminals].returns.get(&key).is_some() {
                self.programs[of].heard = None;
            }
            let Some((.., record)) = it.children.iter().find(|(child, ..)| *child == key).filter(|_| !self.programs[of].is_closed) else {
                self.programs[of].heard = None;
                continue;
            };
            let program = &mut self.programs[of];
            if program.heard.is_none() {
                program.heard = Some(Heard { vt: Vt::new(SIZE, &Look::of("deckhand", false)).unwrap(), read: 0, from: 0, told: program.told, knows_end: false, has_last_line: false });
                (self.saw)(if record.output_base == 0 { 11 } else { 0 });
            }
            if self.programs[of].heard.as_ref().unwrap().read < record.output_base {
                self.misses(of, record.output_base);
            }
            let heard = self.programs[of].heard.as_ref().expect("just there");
            if matches!(record.process, Process::Ended { out_end, .. } if out_end > heard.read) && !heard.knows_end {
                (self.saw)(10);
            }
            self.says_its_end(of, &record.process);
        }
    }
    fn says_its_end(&mut self, of: usize, process: &Process) {
        let Program { heard: Some(heard), ended, .. } = &mut self.programs[of] else { return };
        heard.knows_end |= matches!(process, Process::Ended { .. });
        if heard.knows_end && *ended == Some(heard.read) && !std::mem::replace(&mut heard.has_last_line, true) {
            let _ = heard.vt.feed(b"\x18\r\n\x1b[2m[process exited: code 3]\x1b[0m", Read::Again, deckhand_protocol::text::Wall::at(0));
        }
    }
    fn hears(&mut self, frames: Vec<Vec<u8>>, most: usize) {
        for frame in &frames {
            // (sent is sent, whether it arrives or not)
            if let Ok(ToCore::Output { key, piece }) = ToCore::read(&Frame::parse(frame, false).unwrap()) {
                let program = &mut self.programs[usize::from(self.stage.key(2) == key)];
                program.told = program.told.max(piece.offset + piece.bytes.len() as u64);
            }
        }
        for frame in frames.into_iter().take(most) {
            match ToCore::read(&Frame::parse(&frame, false).unwrap()).unwrap() {
                ToCore::Output { key, piece } => {
                    self.is_sent(self.of(key), piece.offset, piece.bytes);
                    self.says_its_end(self.of(key), &Process::Running);
                }
                ToCore::Child { key, record, .. } => self.says_its_end(self.of(key), &record.process),
                _ => {}
            }
            self.stage.desk.turn(Event::Holder(FromHolder::Said(frame)));
        }
    }
    fn is_sent(&mut self, of: usize, offset: u64, bytes: &[u8]) {
        let core = self.stage.desk.cores();
        if self.programs[of].is_closed {
            (self.saw)(8);
        }
        if self.programs[of].heard.as_ref().is_some_and(|heard| heard.read < offset) {
            (self.saw)(1);
            self.misses(of, offset);
        }
        let Program { heard: Some(heard), asked, lost, .. } = &mut self.programs[of] else { return };
        assert_eq!(heard.read, offset, "the holder sends it once");
        let _ = heard.vt.feed(bytes, Read::First, deckhand_protocol::text::Wall::at(0));
        let before = std::mem::replace(&mut heard.read, offset + bytes.len() as u64);
        for Question { from, to, alone, by } in asked.iter_mut().filter(|it| (before + 1..=heard.read).contains(&it.to) && heard.from <= it.from) {
            if *to <= heard.told {
                (self.saw)(2);
            } else {
                assert_eq!(by.replace(core), None, "a question at {from} has two to answer it");
                if to <= lost {
                    (self.saw)(4);
                } else if *alone {
                    (self.saw)(3);
                }
            }
        }
    }

    // ---- the core
    fn check(&mut self) {
        for of in 0..2 {
            let (n, key) = (of as u64 + 1, self.key(of));
            let is_there = self.has(of);
            let terminals = &self.stage.desk.model()[Terminals];
            let program = &mut self.programs[of];
            if !launch::is_wanted(self.stage.desk.model(), key) {
                assert!(program.is_closed && terminals.children.get(&key).is_none(), "a terminal that nobody wants any more");
                continue;
            }
            let nothing_waits = !terminals.waits.contains_key(&key);
            let has_ended = |line: &str| line.starts_with(&format!("Exited {{ child: {key:?},"));
            let is_over = self.stage.desk.model()[Probe].live("holder").is_some_and(|all| all.lines().any(has_ended));
            if is_over && !program.was_over && is_there {
                let heard = program.heard.as_ref().expect("a core has heard of its end");
                assert!(program.ended == Some(heard.read) && nothing_waits, "it is over at {}, with something unread", heard.read);
            }
            program.was_over = is_over;
            if let Some(heard) = &program.heard
                && nothing_waits
                && terminals.returns.get(&key).is_none()
            {
                let [core, model] = [&self.stage.screen(n).vt, &heard.vt].map(|vt| emulator::newest(vt.terminal(), 20));
                emulator::assert_lines(&core, &model, "what it shows");
            }
        }
    }
    fn attaches(&mut self) {
        let it = self.stage.desk.there.0.borrow_mut().holder.attaches();
        self.is_listed(&it);
        self.stage.desk.turn(Event::Holder(FromHolder::Attached(it)));
    }
    fn holder(&mut self, does: impl FnOnce(&mut crate::engine::testing::holder::Scripted) -> Vec<Vec<u8>>, most: usize) {
        let said = does(&mut self.stage.desk.there.0.borrow_mut().holder);
        self.hears(said, most);
    }

    fn act(&mut self, act: Act, number: usize) {
        use Act::*;
        match act {
            Prints(of, _) | Asks(of) | Floods(of) if !self.has(of) || self.programs[of].ended.is_some() => {}
            Prints(of, which) => self.prints(of, PRINTED[which].as_bytes()),
            Asks(of) => {
                let from = self.printed(of);
                self.prints(of, question(number).as_bytes());
                let (to, alone) = (self.printed(of), !self.is_linked());
                self.programs[of].asked.push(Question { from, to, alone, by: None });
            }
            Floods(of) => self.prints(of, (0..100).map(|n| format!("{number}.{n} of them\r\n")).collect::<String>().as_bytes()),
            Ends(of) if self.has(of) && self.programs[of].ended.is_none() => {
                let key = self.key(of);
                self.stage.desk.there.0.borrow_mut().holder.stops(key, Some(3));
                self.programs[of].ended = Some(self.printed(of));
                if !self.is_linked() {
                    self.stage.desk.there.0.borrow_mut().holder.record(key); // (so it is on the next list)
                }
            }
            Sends(of) if self.has(of) => {
                let key = self.key(of);
                self.holder(|holder| holder.sends(key), usize::MAX);
            }
            Says(of) if self.has(of) => {
                let key = self.key(of);
                if self.programs[of].ended.is_some() && self.stage.desk.there.0.borrow().holder.unsent().contains(&key) {
                    (self.saw)(5);
                }
                if self.is_linked() {
                    self.holder(|holder| vec![holder.says(key)], usize::MAX);
                }
            }
            Loses(of, arrive) if self.is_linked() && self.has(of) => {
                let key = self.key(of);
                self.holder(|holder| holder.sends(key), arrive);
                self.programs[of].lost = self.programs[of].told;
                self.stage.desk.cuts(arrive);
            }
            Confirms => self.holder(|holder| holder.reads_confirms(), usize::MAX),
            Reads => self.holder(|holder| holder.reads_all(), usize::MAX),
            Attaches if !self.is_linked() => self.attaches(),
            NewCore => {
                if !self.stage.desk.model()[Terminals].waits.is_empty() {
                    (self.saw)(7);
                }
                // (what a core has died over isn't read back, which has tests of its own: `adopt`)
                let disk = self.stage.desk.there.0.borrow().files.clone();
                let tried = [0, 1].map(|of| format!("/run/deckhand/screens/{}.tried", self.key(of).get()));
                tried.iter().filter(|it| disk.get(it).is_some()).for_each(|it| disk.delete(it));
                self.stage.desk.restart(crate::engine::testing::Ends::Killed);
                self.programs.iter_mut().for_each(|program| program.heard = None);
            }
            HolderDies if self.lives => {
                (self.saw)(9);
                self.stage.desk.holder_dies();
                self.lives = false;
            }
            Closes(of) if !self.programs[of].is_closed => {
                self.stage.closes(of as u64 + 1);
                (self.programs[of].is_closed, self.programs[of].heard) = (true, None);
            }
            Slow(is_slow) => takes(&self.stage, is_slow.into()),
            Turn => {
                if !self.stage.desk.model()[Terminals].waits.is_empty() {
                    (self.saw)(6);
                }
                self.stage.desk.later(Duration::ZERO);
            }
            _ => {}
        }
    }
}
fn question(number: usize) -> String {
    format!("\x1b[?{}$p", 3000 + number)
}

fn run(acts: &[Act], seen: &mut Seen) {
    let mut stage = Stage::new();
    stage.starts(2, SIZE);
    stage.desk.holder(|holder| holder.reads_all());
    stage.desk.there.0.borrow_mut().holder.output_held = Some(HELD);
    let program = || {
        let heard = Heard { vt: Vt::new(SIZE, &Look::of("deckhand", false)).unwrap(), read: 0, from: 0, told: 0, knows_end: false, has_last_line: false };
        Program { asked: vec![], told: 0, lost: 0, ended: None, is_closed: false, was_over: false, heard: Some(heard) }
    };
    let mut saw = |what: usize| *seen.entry(HAS_TO_HAPPEN[what]).or_default() += 1;
    let mut run = Run { stage, programs: [program(), program()], lives: true, saw: &mut saw };
    for (number, act) in acts.iter().cloned().enumerate() {
        run.act(act, number);
        run.check();
    }

    // There is a link again, and everybody reads all.
    takes(&run.stage, 0);
    if !run.is_linked() {
        run.attaches();
    }
    for _ in 0..3 {
        run.holder(|holder| holder.reads_all(), usize::MAX);
        for of in (0..2).filter(|of| run.has(*of)).collect::<Vec<_>>() {
            run.act(Act::Says(of), 0);
            run.act(Act::Sends(of), 0);
        }
        run.act(Act::Turn, 0);
        run.check();
    }
    let core = run.stage.desk.cores();
    for of in 0..2 {
        let (n, key) = (of as u64 + 1, run.key(of));
        let terminals = &run.stage.desk.model()[Terminals];
        assert!(terminals.waits.is_empty());
        if !run.has(of) || run.programs[of].is_closed {
            assert!(!terminals.screens.contains_key(&key), "nobody has it or wants it");
            continue;
        }
        let program = &run.programs[of];
        assert_eq!(program.heard.as_ref().unwrap().read, run.printed(of), "all was sent");
        assert_eq!(program.was_over, program.ended.is_some());
        let got = String::from_utf8(run.stage.got(n)).unwrap();
        let printed = String::from_utf8(run.stage.desk.there.0.borrow().holder.printed(key).to_vec()).unwrap();
        for Question { from, to, by, .. } in &program.asked {
            let answer = printed[*from as usize..*to as usize].replace("$p", ";0$y");
            let times = got.matches(&answer).count();
            let expected = match by {
                None => 0..=0,
                // (its core may have been killed before the holder had it)
                Some(by) if *by != core => 0..=1,
                // (nobody reads it any more)
                Some(_) if program.ended.is_some() => 0..=1,
                Some(_) => 1..=1,
            };
            assert!(expected.contains(&times), "the question at {from} was answered {times} times, and should {expected:?}: {got:?}");
        }
    }
}
fn runs(rng: TestRng, cases: u32) -> Seen {
    let seen = std::cell::RefCell::new(Seen::new());
    let config = ProptestConfig { failure_persistence: None, max_shrink_iters: 4000, ..ProptestConfig::with_cases(cases) };
    TestRunner::new_with_rng(config, rng)
        .run(&prop::collection::vec(act(), 1..100), |acts| {
            run(&acts, &mut seen.borrow_mut());
            Ok(())
        })
        .unwrap_or_else(|why| panic!("{why}"));
    seen.into_inner()
}
/// Always the same ones, so that it doesn't depend on luck what they reach. (With this seed they reach all of it soon.)
#[test]
fn whatever_is_lost_a_terminal_shows_what_was_heard_and_answers_once() {
    let seen = runs(TestRng::from_seed(RngAlgorithm::ChaCha, &[17; 32]), 16);
    for what in HAS_TO_HAPPEN {
        assert!(seen.contains_key(what), "never: {what}. {seen:?}");
    }
}
#[test]
#[ignore = "the same for long: other ones each time, a minute"]
fn whatever_is_lost_with_other_seeds() {
    let began = std::time::Instant::now();
    let (mut count, mut seen) = (0, Seen::new());
    loop {
        let more = runs(TestRunner::default().new_rng(), 50);
        more.into_iter().for_each(|(what, times)| *seen.entry(what).or_default() += times);
        count += 50;
        if began.elapsed().as_secs() >= 55 {
            break;
        }
    }
    println!("{count} of them: {seen:?}");
}
