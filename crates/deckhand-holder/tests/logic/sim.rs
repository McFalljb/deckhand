//! Cores that do as they should, one after the other or several at once, over one holder; and beside it a twin: what
//! every child has written and was sent, as plain counts of bytes whose values follow from their places. Whatever comes
//! next is one of [`Sim::acts`], so a search can try them all, and a random run can pick.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::time::Duration;

use deckhand_holder::{Bounds, Over};
use deckhand_holder_wire::frame::Type;
use deckhand_holder_wire::io::{Exit, LinkId, Readiness, Source, Started};
use deckhand_holder_wire::launch::{Kind, SANDBOX_HELPER};
use deckhand_holder_wire::limits::{HELLO_WAIT, SUCCESSOR_WAIT};
use deckhand_holder_wire::message::{Code, InputResult, Leave, Needs, Piece, ToHolder, Whom};
use deckhand_holder_wire::record::{ChildRecord, Front, Process, Step};
use deckhand_holder_wire::{ChildKey, Moment, Versions};

use crate::world::*;

/// What a run may do, and how much of it.
#[derive(Clone, Debug)]
pub struct Scope {
    /// See [`World::names_the_dead`]: Linux, or macOS.
    pub names_the_dead: bool,
    pub bounds: Bounds,
    /// So many bytes wait for a core before a write is refused.
    pub link_room: usize,
    pub input_room: usize,
    pub cores: usize,
    /// The kinds of the children that a core may start, by their keys from 1 on and then from the front again, and how many.
    pub kids: &'static [Kind],
    pub starts: u64,
    /// How much a child writes at once, and how much a core sends it.
    pub sizes: &'static [usize],
    /// The most that it writes, and is sent.
    pub output: u64,
    pub input: u64,
    pub upgrades: usize,
    pub waits: usize,
    pub with: &'static [With],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum With {
    /// Starts that fail.
    Failures,
    Exits,
    /// Something else goes on writing after the child's end.
    Foreign,
    Errors,
    /// A child that stops reading.
    Deaf,
    Release,
    /// Cores that die without a word, or in the middle of one.
    Deaths,
    Goodbyes,
    EndAll,
    /// Whether the children go on without a core.
    Keep,
    /// Every second child ends only when it is killed.
    Stubborn,
    /// An older core that goes on talking.
    OldTalk,
    Lock,
    /// Text for an idle shell.
    Typing,
    /// The holder hears of one thing at a time, in every order.
    OneByOne,
    /// Time passes although something is ready.
    Stalls,
    /// Who comes says `HELLO` later, others only look who is there and take all the places, and time comes so near to its end that
    /// whoever is let in then has to say it by the same moment.
    Late,
    /// The attached core says what it shouldn't, and somebody who is no core says anything.
    Mistakes,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    // the holder
    Turn,
    TurnOn(Readiness),
    Wait,
    Stall,
    Near,
    // cores
    Connect,
    Come,
    Greet(usize),
    /// Eight connect, and are gone again.
    Knock,
    Hear(usize),
    Die(usize),
    /// Half of its last frame came.
    DieInAWord(usize),
    Spawn(u64),
    Send(u64, usize),
    Resend(usize, u64),
    Confirm(u64),
    Close(u64),
    Type(u64),
    Release(u64),
    Upgrade {
        from: usize,
        works: bool,
    },
    Leave(Leave),
    Keep(bool),
    GiveLock,
    /// See [`mistakes`].
    Mistake(usize),
    /// Somebody connects who isn't let on: see [`Guest`].
    Guest(Guest),
    // children
    Starts(u64, bool),
    Prints(u64, usize),
    Complains(u64, usize),
    Reads(u64),
    GoesDeaf(u64),
    Exits {
        key: u64,
        alone: bool,
    },
    Foreign(u64),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Guest {
    /// It says nothing.
    Silent,
    /// `HELLO` in a version that is too old.
    Old,
    /// Something else than `HELLO` first.
    Early,
}

/// What a core may not say, of the first child, and the refusal of it. A refused message does nothing.
fn mistakes() -> [(Vec<u8>, Option<u64>, Code); 9] {
    let plain = written("/x", NO_LIMITS);
    let far = 1 << 40;
    [
        (wrong(Type::KeepLock, 0, 0, b""), None, Code::Lock),
        (wrong(Type::Resize, 1, 0, &[0; 8]), Some(1), Code::Message),
        (wrong(Type::Release, 99, 0, b""), Some(99), Code::NoChild),
        (wrong(Type::Spawn, 99, SANDBOX_HELPER, &plain), Some(99), Code::Kind),
        (wrong(Type::Spawn, 99, Kind::Stdio as u64, &written("/x", r#","confinement":{"net":false}"#)), Some(99), Code::Confinement),
        (wrong(Type::Spawn, 99, Kind::Stdio as u64, &written("x", NO_LIMITS)), Some(99), Code::Launch),
        (wrong(Type::Confirm, 1, far, b""), Some(1), Code::Confirm),
        (wrong(Type::Input, 1, far, b"x"), Some(1), Code::Gap),
        (wrong(Type::CloseInput, 1, far, b""), Some(1), Code::InputEnd),
    ]
}

impl Act {
    /// How seldom a long run does it: mostly the children and the cores go about their work.
    pub fn is_rare(self) -> u8 {
        match self {
            Self::Wait | Self::Stall | Self::Near | Self::Leave(_) | Self::Keep(_) => 2,
            Self::Connect | Self::Come | Self::Knock | Self::Die(_) | Self::DieInAWord(_) | Self::Spawn(_) | Self::Close(_) | Self::Release(_) | Self::Upgrade { .. } => 1,
            Self::GoesDeaf(_) | Self::Exits { .. } | Self::Starts(_, false) => 1,
            _ => 0,
        }
    }
}

/// What has to be seen at least once, or the search proves less than it says.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Sometimes {
    TwoCoresAtOnce,
    /// Whole messages of the attached core that nobody had heard when it died: something came of them, or they were lost.
    WordsOfADeadCoreDone,
    WordsOfADeadCoreLost,
    /// Something came of such messages because a newer core said `HELLO`.
    OlderCoreHeardOut,
    Refused(u64),
    OutputFull,
    InputFull,
    UpgradeWithNewsUnread,
    RefusedUpgradeWithNewsUnread,
    EndedWithOutputUnread,
    ForeignOutputLeft,
    OutputLost,
    StartFailed,
    KilledForBeingLate,
    /// And it had started to run just then.
    RanJustBefore,
    ReleasedWhileItRan,
    Successor,
    SuccessorNeverCame,
    /// It said `HELLO` in time, and somebody looked only when the time was over: it was let in, or stood at the door.
    HeardInTheLastTurn,
    LetInInTheLastTurn,
    EndedWithTheirCore,
    /// And had to be killed for it.
    KilledAfterTheirCore,
    /// Nothing is to be kept, and a core found one that runs on: it was awaited.
    FoundUnkept,
    /// It found one that had ended with the core before it, or was about to.
    FoundEnded,
    LockCameBack,
    SilentCoreDropped,
    EndedAll,
    Idle,
}

/// What cores have stored about a child. It outlives each of them.
#[derive(Clone, Debug)]
struct Stored {
    /// Its output up to here was dealt with.
    output: u64,
    /// So much input was meant for it, and it ends there.
    input: u64,
    closed: bool,
    released: bool,
}

#[derive(Debug)]
struct Core {
    link: LinkId,
    alive: bool,
    greeted: bool,
    /// Whose `BYE` gave it the secret that it brought.
    brings: Option<usize>,
    /// What it said that the judge goes by, and where on its link that ends. Until the holder has read it.
    words: VecDeque<(u64, Word)>,
    welcome: bool,
    listed: bool,
    /// How it was when the holder let it in: whether the children are kept.
    found: Option<bool>,
    /// It said its last word: `UPGRADE` or `GOODBYE`.
    waits: bool,
    left: bool,
    seen: BTreeMap<u64, Seen>,
    typed: BTreeSet<u64>,
    /// The refusals that its mistakes bring, in their order.
    faults: VecDeque<(Option<ChildKey>, Code)>,
}

/// What one core knows of a child.
#[derive(Clone, Debug)]
struct Seen {
    record: Option<ChildRecord>,
    /// Where its output goes on. `None`: it hasn't said yet from where it wants it.
    output: Option<u64>,
    /// Some has come.
    flows: bool,
    errors: u64,
    /// So far it has sent the input.
    sent: u64,
    /// A piece was refused, and with it all that were under way behind it. They are sent again.
    refused: bool,
    was_full: bool,
}

/// What decides who is the core, and whose children are to end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Word {
    Hello,
    Spawn(u64),
    Release(u64),
    Keep(bool),
    Goodbye(Leave),
}

/// The judge of who may be ended, and who has to be: what follows from the words that the holder has read, each on its link and in
/// their order, and from nothing that the holder says itself. The plan, 3.4: with nothing to be kept every child ends as soon as its
/// core is gone and nobody is awaited.
#[derive(Clone, Debug)]
struct Judge {
    kept: bool,
    core: Option<usize>,
    /// Only whoever brings this core's secret is let in, until then.
    reserved: Option<(usize, Moment)>,
    /// Somebody is to come who goes on with the children, until then.
    awaited: Option<Moment>,
    /// All that were started.
    kids: BTreeSet<u64>,
    /// Those that are to end, and when they are killed for not having done so.
    ends: BTreeMap<u64, Moment>,
    /// A core asked for the end of everything.
    all_ends: bool,
}
/// How long somebody is awaited, and how long a child has to end by itself: with its core, or a terminal that a core has closed.
const AWAITED: Duration = Duration::from_secs(20);
const ENDS_WITH_ITS_CORE: Duration = Duration::from_secs(1);
const ENDS_CLOSED: Duration = Duration::from_secs(5);

impl Judge {
    /// Whether whoever brings this is let in.
    fn lets_in(&self, brings: Option<usize>, now: Moment) -> bool {
        self.reserved.is_none_or(|(by, until)| until <= now || brings == Some(by))
    }
    fn core_is_gone(&mut self, awaited: bool, now: Moment) {
        (self.core, self.awaited) = (None, awaited.then(|| now.after(AWAITED)));
        if !awaited && !self.kept {
            let until = now.after(ENDS_WITH_ITS_CORE);
            for key in &self.kids {
                self.ends.entry(*key).and_modify(|at| *at = until.min(*at)).or_insert(until);
            }
        }
    }
    fn hears(&mut self, core: usize, brings: Option<usize>, word: Word, now: Moment) {
        match word {
            Word::Hello if !self.lets_in(brings, now) => {}
            Word::Hello => {
                if self.core.is_some() {
                    self.core_is_gone(false, now); // (a newer one takes its place without a word of it)
                }
                (self.core, self.awaited, self.reserved) = (Some(core), None, None);
            }
            Word::Spawn(key) => drop(self.kids.insert(key)),
            Word::Release(key) => _ = self.ends.entry(key).or_insert(now.after(ENDS_CLOSED)),
            Word::Keep(sessions) => self.kept = sessions,
            Word::Goodbye(leave) => {
                self.reserved = (leave == Leave::Successor).then(|| (core, now.after(SUCCESSOR_WAIT)));
                self.all_ends |= leave == Leave::EndAll;
                self.core_is_gone(leave == Leave::Successor, now);
            }
        }
    }
}

/// What a child really did.
#[derive(Clone, Debug, Default)]
struct Did {
    /// Written before it was reaped.
    own: u64,
    failed: Option<bool>,
    exit: Option<Exit>,
    /// Typed at its prompt: asked for, and what surely went in.
    typed: (u64, u64),
}

pub struct Sim {
    pub run: Run,
    scope: Scope,
    store: BTreeMap<u64, Stored>,
    /// What a core's `BYE` gave to the next one, and which core that was. It opens nothing any more once a newer one was
    /// welcome, whichever of the two is heard first.
    pass: Option<(usize, [u8; 32])>,
    lock: Option<Token>,
    judge: Judge,
    cores: Vec<Core>,
    did: BTreeMap<u64, Did>,
    upgrades: usize,
    waits: usize,
    asks: u64,
    guests: Vec<(LinkId, Guest)>,
    pub sometimes: BTreeSet<Sometimes>,
}

/// The values of a stream's bytes follow from their places, so that one lost, repeated or moved shows.
fn out(key: u64, at: u64) -> u8 {
    ((key * 37 + at * 7 + at / 251) % 251) as u8
}
fn err(key: u64, at: u64) -> u8 {
    out(key + 100, at)
}
fn inp(key: u64, at: u64) -> u8 {
    out(key + 200, at)
}
fn bytes(of: fn(u64, u64) -> u8, key: u64, at: u64, count: usize) -> Vec<u8> {
    (at..at + count as u64).map(|i| of(key, i)).collect()
}
fn kind(scope: &Scope, key: u64) -> Kind {
    scope.kids[(key as usize - 1) % scope.kids.len()]
}
fn hello(secret: Option<&[u8; 32]>) -> ToHolder<'_> {
    ToHolder::Hello { wire: SPOKEN, secret }
}
/// No byte of a stream has this value.
const TYPED: u8 = 0xFF;

impl Sim {
    pub fn new(scope: &Scope) -> Self {
        let mut run = Run::new(scope.bounds);
        run.world.names_the_dead = scope.names_the_dead;
        Self {
            run,
            scope: scope.clone(),
            store: BTreeMap::new(),
            pass: None,
            lock: None,
            judge: Judge { kept: true, core: None, reserved: None, awaited: None, kids: BTreeSet::new(), ends: BTreeMap::new(), all_ends: false },
            cores: vec![],
            did: BTreeMap::new(),
            upgrades: 0,
            waits: 0,
            asks: 0,
            guests: vec![],
            sometimes: BTreeSet::new(),
        }
    }

    /// Everything that what happens next depends on.
    pub fn state(&self, mut into: impl std::fmt::Write) {
        let Self { run, scope: _, store, pass, lock, judge, cores, did, upgrades, waits, asks, guests, sometimes: _ } = self;
        write!(into, "{run:?}{store:?}{pass:?}{lock:?}{judge:?}{cores:?}{did:?}{upgrades}{waits}{asks}{guests:?}").unwrap();
    }

    fn has(&self, with: With) -> bool {
        self.scope.with.contains(&with)
    }
    fn owner(&self) -> Option<usize> {
        self.cores.len().checked_sub(1).filter(|c| self.cores[*c].alive)
    }

    // ---- what may come next

    pub fn acts(&mut self) -> Vec<Act> {
        let mut acts = vec![];
        if self.run.holder.is_none() {
            return acts;
        }
        let ready = self.run.ready();
        if ready.is_empty() {
            acts.extend((self.waits < self.scope.waits && self.run.holder.as_ref().unwrap().next_deadline().is_some()).then_some(Act::Wait));
        } else {
            acts.push(Act::Turn);
            if self.has(With::OneByOne) && ready.len() > 1 {
                acts.extend(ready.iter().map(|r| Act::TurnOn(*r)));
            }
            acts.extend((self.has(With::Stalls) && self.waits < self.scope.waits).then_some(Act::Stall));
        }
        acts.extend((self.cores.len() < self.scope.cores).then_some(Act::Connect));
        if self.has(With::Late) {
            let has_time = self.run.holder.as_ref().unwrap().next_deadline().is_some_and(|at| at.since(self.run.world.now) > HELLO_WAIT);
            acts.extend((ready.is_empty() && has_time && self.waits < self.scope.waits).then_some(Act::Near));
            acts.extend((self.cores.len() < self.scope.cores).then_some(Act::Come));
            acts.extend((0..self.cores.len()).filter(|c| self.cores[*c].alive && !self.cores[*c].greeted).map(Act::Greet));
            acts.extend(self.guests.is_empty().then_some(Act::Knock));
        }
        for (c, core) in self.cores.iter().enumerate().filter(|(_, c)| c.alive) {
            let wire = &self.run.world.links[&core.link];
            acts.extend((!wire.down.bytes.is_empty() || wire.holder_closed).then_some(Act::Hear(c)));
            if self.has(With::Deaths) {
                acts.extend([Act::Die(c), Act::DieInAWord(c)]);
            }
            if self.has(With::OldTalk) && Some(c) != self.owner() && core.listed && !core.waits {
                acts.extend(core.seen.iter().filter(|(k, s)| s.output.is_some() && self.store[k].input > 0 && !self.store[k].released).map(|(k, _)| Act::Resend(c, *k)));
                acts.extend((self.upgrades < self.scope.upgrades).then_some(Act::Upgrade { from: c, works: true }));
            }
        }
        if let Some(core) = self.owner().map(|c| &self.cores[c]).filter(|c| c.listed && !c.waits) {
            acts.extend((1..=self.scope.starts).find(|k| !self.store.contains_key(k)).map(Act::Spawn));
            for (key, stored) in self.store.iter().filter(|(_, s)| !s.released) {
                let (key, seen, kind) = (*key, &core.seen[key], self.kind(*key));
                acts.extend(seen.output.filter(|at| *at > stored.output).map(|_| Act::Confirm(key)));
                if kind != Kind::Service && !stored.closed {
                    acts.extend(self.scope.sizes.iter().filter(|s| stored.input + **s as u64 <= self.scope.input).map(|s| Act::Send(key, *s)));
                    acts.extend((kind == Kind::Stdio && self.scope.input > 0).then_some(Act::Close(key)));
                }
                acts.extend((kind == Kind::Terminal && self.has(With::Typing) && self.did.get(&key).is_none_or(|d| d.typed.0 < 40)).then_some(Act::Type(key)));
                acts.extend(self.has(With::Release).then_some(Act::Release(key)));
            }
            if self.upgrades < self.scope.upgrades {
                acts.extend([true, false].map(|works| Act::Upgrade { from: self.cores.len() - 1, works }));
            }
            if self.has(With::Goodbyes) {
                acts.extend([Leave::Stay, Leave::Successor].map(Act::Leave));
            }
            acts.extend(self.has(With::EndAll).then_some(Act::Leave(Leave::EndAll)));
            if self.has(With::Keep) {
                let said_last = core.words.iter().rev().find_map(|(_, word)| if let Word::Keep(sessions) = word { Some(*sessions) } else { None });
                acts.push(Act::Keep(!said_last.unwrap_or(self.judge.kept)));
            }
            acts.extend((self.has(With::Lock) && self.lock.is_none()).then_some(Act::GiveLock));
            if self.has(With::Mistakes) && core.faults.len() < 2 {
                // about a stream that is over, nothing is a mistake
                let open = self.run.world.kids.get(&name(1)).is_some_and(|k| k.exit.is_none() && !k.deaf && !k.input_closed) && !self.store[&1].closed;
                acts.extend((0..mistakes().len()).filter(|m| *m < 7 || open).map(Act::Mistake));
            }
        }
        if self.has(With::Mistakes) && self.guests.len() < 2 {
            acts.extend([Guest::Silent, Guest::Old, Guest::Early].map(Act::Guest));
        }
        let Scope { sizes, output, .. } = &self.scope;
        let sizes = |so_far: u64| sizes.iter().copied().filter(move |s| so_far + *s as u64 <= *output);
        for (key, kid) in &self.run.world.kids {
            let (key, did) = (key.get(), &self.did[&key.get()]);
            if kid.start.is_none() {
                acts.push(Act::Starts(key, true));
                acts.extend(self.has(With::Failures).then_some(Act::Starts(key, false)));
            }
            if kid.runs() && !kid.closed {
                if kid.kind != Kind::Service {
                    acts.extend(sizes(did.own).map(|s| Act::Prints(key, s)));
                    acts.extend((kid.unread > 0).then_some(Act::Reads(key)));
                    acts.extend((self.has(With::Deaf) && !kid.deaf).then_some(Act::GoesDeaf(key)));
                }
                if kid.kind == Kind::Stdio && self.has(With::Errors) {
                    acts.extend(sizes(kid.complained).map(|s| Act::Complains(key, s)));
                }
                if self.has(With::Exits) {
                    acts.push(Act::Exits { key, alone: true });
                    acts.extend((self.has(With::Foreign) && kid.kind != Kind::Service).then_some(Act::Exits { key, alone: false }));
                }
            }
            acts.extend((kid.exit.is_some() && !kid.out_closed && !kid.closed && kid.printed < did.own + 2).then_some(Act::Foreign(key)));
        }
        acts
    }

    fn kind(&self, key: u64) -> Kind {
        kind(&self.scope, key)
    }

    // ---- what happens

    pub fn act(&mut self, act: Act) {
        match act {
            Act::Turn => {
                let ready = self.run.ready();
                self.turn(&ready);
            }
            Act::TurnOn(ready) => self.turn(&[ready]),
            Act::Wait | Act::Stall => {
                self.waits += 1;
                if let Some(at) = self.run.holder.as_ref().unwrap().next_deadline() {
                    self.run.world.now = at;
                }
                self.turn(&[]);
            }
            Act::Near => {
                self.waits += 1;
                let at = self.run.holder.as_ref().unwrap().next_deadline().unwrap();
                self.run.world.now = self.run.world.now.after(at.since(self.run.world.now) - HELLO_WAIT);
            }
            Act::Connect => {
                self.comes();
                self.greets(self.cores.len() - 1);
            }
            Act::Come => self.comes(),
            Act::Greet(core) => self.greets(core),
            Act::Knock => {
                self.guests = (0..8).map(|_| (self.run.connect(), Guest::Silent)).collect();
                self.guests.iter().for_each(|(link, _)| self.run.hang_up(*link));
            }
            Act::Hear(core) => self.hear(core),
            Act::Die(core) => self.die(core),
            Act::DieInAWord(core) => {
                self.run.raw(self.cores[core].link, &frame(&ToHolder::Goodbye(Leave::EndAll))[..20], None);
                self.die(core);
            }
            Act::Spawn(key) => {
                let from = self.owner().unwrap();
                self.store.insert(key, Stored { output: 0, input: 0, closed: false, released: false });
                self.start(from, key);
            }
            Act::Send(key, count) => {
                self.store.get_mut(&key).unwrap().input += count as u64;
                self.send(self.cores.len() - 1, key);
            }
            Act::Resend(core, key) => {
                self.cores[core].seen.get_mut(&key).unwrap().sent = 0;
                self.send(core, key);
            }
            Act::Confirm(key) => {
                let core = self.cores.last().unwrap();
                let offset = core.seen[&key].output.unwrap();
                self.store.get_mut(&key).unwrap().output = offset;
                self.run.say(core.link, &ToHolder::Confirm { key: name(key), offset });
            }
            Act::Close(key) => {
                self.store.get_mut(&key).unwrap().closed = true;
                self.send(self.cores.len() - 1, key);
            }
            Act::Type(key) => {
                self.asks += 1;
                self.did.entry(key).or_default().typed.0 += 4;
                self.cores.last_mut().unwrap().typed.insert(self.asks);
                let words = ToHolder::InputIfIdle { key: name(key), ask: self.asks, needs: Needs::LineEditing, text: &[TYPED; 4] };
                self.run.say(self.cores.last().unwrap().link, &words);
            }
            Act::Release(key) => {
                self.store.get_mut(&key).unwrap().released = true;
                self.says(self.cores.len() - 1, &ToHolder::Release { key: name(key) }, Word::Release(key));
            }
            Act::Upgrade { from, works } => {
                self.upgrades += 1;
                self.run.world.upgrades = works;
                self.cores[from].waits = true;
                self.run.say(self.cores[from].link, &ToHolder::Upgrade { wire: SPOKEN, program: "/new" });
            }
            Act::Leave(leave) => {
                let core = self.cores.last_mut().unwrap();
                (core.waits, core.left) = (true, true);
                self.says(self.cores.len() - 1, &ToHolder::Goodbye(leave), Word::Goodbye(leave));
            }
            Act::Keep(sessions) => self.says(self.cores.len() - 1, &ToHolder::Keep { sessions }, Word::Keep(sessions)),
            Act::GiveLock => self.lock = Some(self.run.say_lock(self.cores.last().unwrap().link, 1)),
            Act::Mistake(which) => {
                let (words, key, code) = mistakes()[which].clone();
                let core = self.cores.last_mut().unwrap();
                core.faults.push_back((key.map(name), code));
                self.run.message(core.link, &words);
            }
            Act::Guest(guest) => {
                let link = self.run.connect();
                match guest {
                    Guest::Silent => {}
                    Guest::Old => self.run.say(link, &ToHolder::Hello { wire: Versions { oldest: 1, newest: 1 }, secret: None }),
                    Guest::Early => self.run.say(link, &ToHolder::Release { key: name(1) }),
                }
                self.guests.push((link, guest));
            }

            Act::Starts(key, works) => {
                self.did.get_mut(&key).unwrap().failed = Some(!works);
                let (room, stubborn) = (self.scope.input_room, self.has(With::Stubborn) && key.is_multiple_of(2));
                let kid = self.run.kid(key);
                kid.start = Some(if works { Started::Running(program(name(key))) } else { Started::Failed { step: Step::Program, errno: 2 } });
                (kid.room, kid.stubborn) = (room, stubborn);
                kid.front = Front { group: 1, own: true, same_program: true, line_editing: true };
            }
            Act::Prints(key, count) => {
                let did = self.did.get_mut(&key).unwrap();
                self.run.kid(key).print(&bytes(out, key, did.own, count));
                did.own += count as u64;
            }
            Act::Complains(key, count) => {
                let kid = self.run.kid(key);
                kid.complain(&bytes(err, key, kid.complained, count));
            }
            Act::Reads(key) => self.run.kid(key).unread = 0,
            Act::GoesDeaf(key) => self.run.kid(key).deaf = true,
            Act::Exits { key, alone } => {
                self.did.get_mut(&key).unwrap().exit = Some(exit(key as i32));
                self.run.kid(key).exits(exit(key as i32), alone);
            }
            Act::Foreign(key) => {
                // up to the moment it is reaped, nobody can tell that from its own
                let did = self.did.get_mut(&key).unwrap();
                let named = self.run.kid(key).named;
                let byte = if named { TYPED } else { out(key, did.own) };
                did.own += u64::from(!named);
                self.run.kid(key).print(&[byte]);
            }
        }
        self.check();
    }

    fn turn(&mut self, ready: &[Readiness]) {
        let unheard = |c: &Core| Some(&self.run.world.links[&c.link]).filter(|w| !w.holder_closed && c.listed && !c.waits).map_or(0, Wire::unheard);
        let unheard: Vec<_> = self.cores.iter().map(|c| (c.link, unheard(c))).filter(|(_, unheard)| *unheard > 0).collect();
        // what a turn that hears nothing but links can do to a child
        let done_to_kids = |t: &Self| t.run.world.kids.values().map(|k| (k.got.len(), k.got_end, k.closed)).collect::<Vec<_>>();
        let (kids, only_links) = (done_to_kids(self), ready.iter().all(|r| matches!(r.source, Source::Link(_))));
        let (starts, lines, closed) = (self.run.world.started.0.len(), self.run.world.log.0.len(), self.closed());
        let mut news = self.run.world.kids.values().any(|k| !k.out.is_empty());
        news |= self.cores.last().is_some_and(|c| !self.run.world.links[&c.link].down.bytes.is_empty());
        self.note(self.cores.iter().filter(|c| c.alive && self.run.is_open(c.link)).count() > 1, Sometimes::TwoCoresAtOnce);

        let at_the_door: BTreeSet<_> = self.run.world.door.iter().map(|knock| knock.0).collect();

        self.run.turn_with(ready);

        for key in &self.run.world.started.0[starts..] {
            self.did.entry(key.get()).or_default();
            // every second one, if it is killed before it runs
            self.run.world.kids.entry(*key).and_modify(|k| k.ran_just_before |= key.get().is_multiple_of(2));
        }
        // (whoever ended by itself is written down already)
        for (key, kid) in self.run.world.kids.iter().filter(|(_, k)| !k.signals.is_empty() && matches!(k.start, Some(Started::Running(_)))) {
            let did = self.did.get_mut(&key.get()).unwrap();
            (did.failed, did.exit) = (Some(false), did.exit.or(kid.exit));
        }
        let let_in = self.judges();
        self.note(ready.is_empty() && let_in.is_some(), Sometimes::HeardInTheLastTurn);
        self.note(ready.is_empty() && let_in.is_some_and(|link| at_the_door.contains(&link)), Sometimes::LetInInTheLastTurn);
        for (link, unheard) in unheard {
            let wire = &self.run.world.links[&link];
            let (read, dead, over) = (wire.unheard() < unheard, wire.core_closed, wire.holder_closed);
            assert!(!read || !dead || self.scope.names_the_dead, "nobody can say whose words these were");
            let done = read && only_links && kids != done_to_kids(self);
            let itself = ready.iter().any(|r| r.source == Source::Link(link));
            self.note(done && dead && itself, Sometimes::WordsOfADeadCoreDone);
            self.note(dead && over && !read, Sometimes::WordsOfADeadCoreLost);
            self.note(done && !itself, Sometimes::OlderCoreHeardOut);
        }
        let lines = self.run.world.log.0.split_off(lines);
        let logged = |what: &str| lines.iter().any(|l| l.contains(what));
        self.note(news && logged("goes on from an older holder"), Sometimes::UpgradeWithNewsUnread);
        self.note(news && logged("the upgrade didn't happen"), Sometimes::RefusedUpgradeWithNewsUnread);
        self.note(logged("nothing came for too long"), Sometimes::SilentCoreDropped);
        self.note(logged("the core that was awaited didn't come"), Sometimes::SuccessorNeverCame);
        self.note(logged("nothing is to be kept"), Sometimes::EndedWithTheirCore);
        self.note(self.closed() > closed, Sometimes::ReleasedWhileItRan);
        self.note(self.run.over == Some(Over::Idle), Sometimes::Idle);
        self.note(self.run.over == Some(Over::EndedAll), Sometimes::EndedAll);
        let rests = self.run.ready().is_empty();
        let any = |is: &dyn Fn(&Kid) -> bool| self.run.world.kids.values().any(is);
        let (full, unread) = (any(&|k| k.runs() && !k.closed && !k.out.is_empty()), any(&|k| k.own.is_some_and(|own| own > 0)));
        let foreign = any(&|k| k.own == Some(0) && !k.out.is_empty());
        self.note(rests && full, Sometimes::OutputFull);
        self.note(unread, Sometimes::EndedWithOutputUnread);
        self.note(foreign, Sometimes::ForeignOutputLeft);
    }

    /// Goes through what the holder has read in this turn, and looks whether it did what follows from that. The core that it let in.
    fn judges(&mut self) -> Option<LinkId> {
        let (now, mut let_in, mut unread) = (self.run.world.now, None, vec![]);
        let is_replaced = self.run.over == Some(Over::Replaced);
        for c in 0..self.cores.len() {
            let core = &mut self.cores[c];
            let wire = &self.run.world.links[&core.link];
            while let Some((_, word)) = core.words.pop_front_if(|(end, _)| *end <= wire.heard_to()) {
                if word == Word::Hello && self.judge.lets_in(core.brings, now) {
                    core.found = Some(self.judge.kept);
                    let_in = Some(core.link);
                }
                self.judge.hears(c, core.brings, word, now);
            }
            if wire.holder_closed {
                unread.extend((core.alive && matches!(core.words.front(), Some((_, Word::Hello)))).then_some(c));
                core.words.clear();
                if self.judge.core == Some(c) && !is_replaced {
                    self.judge.core_is_gone(false, now);
                }
            }
        }
        // (who said it was there before this turn began, so in time)
        let is_heard = |c: usize| let_in > Some(self.cores[c].link) || self.judge.all_ends || self.run.over.is_some();
        assert!(unread.into_iter().all(is_heard), "it said who it is in time, and its link was closed unread");
        let kids = &self.run.world.kids;
        if is_replaced {
            self.judge.core_is_gone(true, now);
            assert!(kids.values().all(|k| k.named || k.signals.is_empty()), "somebody who is being ended goes along with an upgrade");
        }
        if self.judge.awaited.is_some_and(|until| until <= now) {
            self.judge.core_is_gone(false, now);
            let came = |c: &Core| c.alive && matches!(c.words.front(), Some((_, Word::Hello))) && self.judge.lets_in(c.brings, now);
            assert!(self.judge.kept || !self.cores.iter().any(came), "somebody who was awaited came in time, and nobody looked");
        }

        let is_over = |key: u64| kids.get(&name(key)).is_none_or(|k| k.exit.is_some() || matches!(k.start, Some(Started::Failed { .. })));
        let Some(holder) = self.run.holder.as_ref().filter(|_| !self.judge.all_ends) else {
            assert!(self.judge.all_ends || self.judge.kids.iter().all(|key| is_over(*key)) && (!self.judge.kept || kids.is_empty()), "it ended while somebody needed it");
            return let_in;
        };
        let wakes_by = |at: Moment| holder.next_deadline().is_some_and(|next| next <= at);
        let mut had_to_be_killed = false;
        for (key, until) in self.judge.ends.iter().filter(|(key, _)| !is_over(**key)) {
            let signals = &kids[&name(*key)].signals;
            assert!(!signals.is_empty(), "{key} is to end, and nobody told it");
            let is_killed = signals.contains(&(KILL, Whom::Group));
            assert!(is_killed || now < *until && wakes_by(*until), "{key} was told to end, and goes on");
        }
        for (key, until) in self.judge.ends.iter().filter(|(key, _)| !self.store[key].released) {
            had_to_be_killed |= *until <= now && kids.get(&name(*key)).is_some_and(|k| k.stubborn && k.signals.last() == Some(&(KILL, Whom::Group)));
        }
        let waits = self.judge.kids.iter().any(|key| !is_over(*key) && !self.judge.ends.contains_key(key));
        if let Some(until) = self.judge.awaited.filter(|_| !self.judge.kept && waits) {
            assert!(wakes_by(until), "it waits for longer than somebody is awaited");
        }
        self.note(had_to_be_killed, Sometimes::KilledAfterTheirCore);
        let_in
    }

    /// Children that were ended and are still there.
    fn closed(&self) -> usize {
        self.run.world.kids.values().filter(|k| k.closed).count()
    }
    fn note(&mut self, is: bool, what: Sometimes) {
        if is {
            self.sometimes.insert(what);
        }
    }

    // ---- cores

    /// Something that the judge goes by.
    fn says(&mut self, core: usize, words: &ToHolder<'_>, word: Word) {
        let link = self.cores[core].link;
        self.run.say(link, words);
        if self.run.is_open(link) {
            self.cores[core].words.push_back((self.run.world.links[&link].said_to(), word));
        }
    }
    fn comes(&mut self) {
        let link = self.run.connect();
        self.run.world.links.get_mut(&link).unwrap().room = self.scope.link_room;
        self.cores.push(Core {
            link,
            alive: true,
            greeted: false,
            brings: None,
            words: VecDeque::new(),
            welcome: false,
            listed: false,
            found: None,
            waits: false,
            left: false,
            seen: BTreeMap::new(),
            typed: BTreeSet::new(),
            faults: VecDeque::new(),
        });
    }
    fn greets(&mut self, core: usize) {
        let (brings, secret) = self.pass.take().unzip();
        (self.cores[core].greeted, self.cores[core].brings) = (true, brings);
        self.says(core, &hello(secret.as_ref()), Word::Hello);
    }
    fn die(&mut self, core: usize) {
        self.cores[core].alive = false;
        self.run.hang_up(self.cores[core].link);
    }
    fn start(&mut self, core: usize, key: u64) {
        self.cores[core].seen.insert(key, Seen { record: None, output: Some(0), flows: false, errors: 0, sent: 0, refused: false, was_full: false });
        self.says(core, &ToHolder::Spawn { key: name(key), launch: launch(self.kind(key)) }, Word::Spawn(key));
    }
    /// Sends what the store has and wasn't sent on this link, and the end. In pieces that a buffer can take.
    fn send(&mut self, core: usize, key: u64) {
        let (stored, link) = (self.store[&key].clone(), self.cores[core].link);
        let seen = self.cores[core].seen.get_mut(&key).unwrap();
        while seen.sent < stored.input {
            let count = (stored.input - seen.sent).min(self.scope.bounds.input as u64) as usize;
            let bytes = bytes(inp, key, seen.sent, count);
            self.run.say(link, &ToHolder::Input { key: name(key), piece: Piece { offset: seen.sent, bytes: &bytes } });
            seen.sent += count as u64;
        }
        if stored.closed {
            self.run.say(link, &ToHolder::CloseInput { key: name(key), offset: stored.input });
        }
    }

    /// The core reads all that came, and checks every word of it.
    fn hear(&mut self, c: usize) {
        let link = self.cores[c].link;
        for news in self.run.hear(link) {
            self.heard(c, news);
        }
        if !self.run.is_open(link) && self.cores[c].alive {
            self.die(c);
        }
    }

    fn heard(&mut self, c: usize, news: News) {
        let owns = Some(c) == self.owner();
        let core = &mut self.cores[c];
        assert!(core.welcome || matches!(news, News::Welcome { .. } | News::Refused(None, Code::Reserved)), "WELCOME comes first: {news:?}");
        match news {
            News::Welcome { .. } => {
                assert!(!core.welcome);
                core.welcome = true;
                self.pass.take_if(|(from, _)| *from < c);
                let link = core.link;
                let older = self.run.world.links.range(..link).any(|(_, w)| !w.holder_closed);
                assert!(!older, "every older link has ended before this one is welcome");
                self.sometimes.extend(self.cores[..c].iter().any(|b| b.left).then_some(Sometimes::Successor));
            }
            News::Holder(record) => {
                assert_eq!((core.seen.is_empty(), Some(record.keeps_sessions)), (true, core.found), "that isn't what it was told last");
            }
            News::Child(key, kind, record) => self.child(c, key.get(), kind, record),
            News::LockHeld(token) => {
                assert!(!core.listed);
                assert_eq!(format!("{token:?}"), format!("{:?}", self.lock.as_ref().expect("a core gave it")));
                self.sometimes.insert(Sometimes::LockCameBack);
            }
            News::Listed => {
                core.listed = true;
                let ends = |key: &u64| self.judge.ends.contains_key(key);
                self.sometimes.extend(core.seen.keys().any(ends).then_some(Sometimes::FoundEnded));
                self.sometimes.extend((core.found == Some(false) && core.seen.keys().any(|key| !ends(key))).then_some(Sometimes::FoundUnkept));
                if owns {
                    self.recover(c);
                }
            }
            News::Output(key, at, got) => {
                let key = key.get();
                let seen = core.seen.get_mut(&key).expect("of a child that was named");
                let from = seen.output.as_mut().expect("nothing comes before the core has said from where");
                if kind(&self.scope, key) == Kind::Terminal && at > *from && !seen.flows {
                    self.sometimes.insert(Sometimes::OutputLost); // while no core was there
                    assert!(at + self.scope.bounds.output as u64 <= self.did[&key].own, "and only what there was no room for");
                    *from = at;
                }
                seen.flows = true;
                assert_eq!(at, *from, "output of {key} goes on where it ended");
                assert_eq!(got, bytes(out, key, at, got.len()), "and is what the child wrote");
                *from += got.len() as u64;
                assert!(*from <= self.did[&key].own, "nothing that isn't its own");
            }
            News::Errors(key, at, got) => {
                let key = key.get();
                let seen = core.seen.get_mut(&key).expect("of a child that was named");
                assert!(at >= seen.errors && seen.output.is_some());
                assert_eq!(got, bytes(err, key, at, got.len()));
                seen.errors = at + got.len() as u64;
            }
            News::Refused(key, code) => {
                self.sometimes.insert(Sometimes::Refused(code.number()));
                match (key, code) {
                    said if core.faults.front() == Some(&said) => {
                        core.faults.pop_front();
                    }
                    (None, Code::Reserved) => self.die(c),
                    (None, Code::Upgrade | Code::Busy) => {
                        assert!(core.waits && !core.left);
                        core.waits = false;
                    }
                    (Some(key), Code::InputFull) => {
                        self.sometimes.insert(Sometimes::InputFull);
                        let seen = core.seen.get_mut(&key.get()).unwrap();
                        (seen.refused, seen.was_full) = (true, true);
                    }
                    // what follows a piece that was refused
                    (Some(key), Code::Gap | Code::InputEnd) => {
                        let seen = core.seen.get_mut(&key.get()).unwrap();
                        assert!(seen.was_full, "{code:?} for a core that sent everything");
                        seen.refused = true;
                    }
                    other => panic!("a core that does as it should is refused: {other:?}"),
                }
            }
            News::InputResult(key, ask, result) => {
                assert!(core.typed.remove(&ask), "one answer for each");
                if result == InputResult::Written {
                    self.did.get_mut(&key.get()).unwrap().typed.1 += 4;
                }
            }
            News::Bye(secret) => {
                assert!(core.left);
                if !self.cores[c + 1..].iter().any(|newer| newer.welcome) {
                    self.pass = secret.map(|secret| (c, secret));
                }
            }
            News::Pong(_) | News::Front(..) | News::Supervision(_) => panic!("nobody asked for that"),
        }
    }

    fn child(&mut self, c: usize, key: u64, of: Kind, record: ChildRecord) {
        // (a core that came later may have read more by now)
        let heard = self.cores[..=c].iter().filter_map(|core| core.seen.get(&key)?.output).max();
        assert!(heard.unwrap_or(0) <= record.told, "a core has read {heard:?}, and the next one would answer it again: {record:?}");
        let (stored, did, core) = (&self.store[&key], &self.did[&key], &mut self.cores[c]);
        assert_eq!(of, kind(&self.scope, key));
        let seen = core.seen.entry(key).or_insert(Seen { record: None, output: None, flows: false, errors: 0, sent: 0, refused: false, was_full: false });
        if let Some(before) = &seen.record {
            let step = |p: &Process| match p {
                Process::Starting => 0,
                Process::Running => 1,
                Process::Failed { .. } | Process::Ended { .. } => 2,
            };
            let ends = matches!((&before.process, &record.process), (Process::Ended { out_end: a, .. }, Process::Ended { out_end: b, .. }) if b <= a);
            assert!(step(&before.process) < step(&record.process) || before.process == record.process || ends, "{before:?}, then {record:?}");
            assert!(before.input.accepted <= record.input.accepted && before.input.written <= record.input.written);
            assert!(before.output_base <= record.output_base);
            assert_ne!(*before, record, "that is no news");
        } else {
            seen.sent = record.input.accepted;
        }
        assert!(record.input.accepted <= stored.input, "more than any core sent");
        match record.process {
            Process::Failed { step: Step::Time, .. } => {}
            // (nobody knows what would have become of one that was killed before)
            Process::Failed { .. } => assert!(did.failed != Some(false)),
            Process::Ended { code, signal, out_end } => {
                assert_eq!(Some(Exit { code, signal }), did.exit, "it ended as it ended");
                assert_eq!(out_end, if of == Kind::Service { 0 } else { did.own }, "its own output ends where it wrote its last byte");
            }
            Process::Starting => {}
            Process::Running => assert_eq!(did.failed, Some(false)),
        }
        match record.process {
            Process::Failed { step: Step::Time, .. } => self.sometimes.insert(Sometimes::KilledForBeingLate),
            Process::Failed { .. } => self.sometimes.insert(Sometimes::StartFailed),
            Process::Ended { signal: Some(9), .. } if self.run.world.kids.get(&name(key)).is_some_and(|k| k.late) => self.sometimes.insert(Sometimes::RanJustBefore),
            _ => false,
        };
        // it takes more again
        let again = seen.refused && seen.record.as_ref().is_some_and(|r| r.input.written < record.input.written);
        if again {
            (seen.sent, seen.refused) = (record.input.accepted, false);
        }
        seen.record = Some(record);
        if again && Some(c) == self.owner() && !self.store[&key].released {
            self.send(c, key);
        }
    }

    /// The first thing a core does: it goes on where the store ends, says again what may have been lost, and asks for
    /// nothing that it doesn't know the holder needs.
    fn recover(&mut self, c: usize) {
        let link = self.cores[c].link;
        for (key, stored) in self.store.clone() {
            match (stored.released, self.cores[c].seen.contains_key(&key)) {
                (true, true) => {
                    self.cores[c].seen.get_mut(&key).unwrap().output = Some(stored.output);
                    self.says(c, &ToHolder::Release { key: name(key) }, Word::Release(key));
                }
                (true, false) => {}
                (false, true) => {
                    self.cores[c].seen.get_mut(&key).unwrap().output = Some(stored.output);
                    self.run.say(link, &ToHolder::Confirm { key: name(key), offset: stored.output });
                    self.send(c, key);
                }
                (false, false) => {
                    assert!(!self.run.world.started.0.contains(&name(key)), "a child that nobody gave up is gone");
                    self.start(c, key);
                    self.send(c, key);
                }
            }
        }
    }

    // ---- what always holds

    fn check(&self) {
        for (key, kid) in &self.run.world.kids {
            let key = key.get();
            let (own, typed) = (&self.did[&key], kid.got.iter().filter(|b| **b == TYPED).count() as u64);
            let input: Vec<u8> = kid.got.iter().copied().filter(|b| *b != TYPED).collect();
            assert_eq!(input, bytes(inp, key, 0, input.len()), "the child reads what it was sent, each byte once");
            let meant = self.store[&key].input;
            assert!(input.len() as u64 <= meant, "{} bytes of {meant} for {key}", input.len());
            assert!(typed <= own.typed.0);
            assert!(!kid.got_end || (self.store[&key].closed && input.len() as u64 == self.store[&key].input), "and its end after the last one");
            let given_up = self.store[&key].released || kid.late || self.judge.all_ends || self.judge.ends.contains_key(&key);
            assert!(kid.signals.is_empty() || given_up, "nobody asked for its end");
            assert!(!(kid.named && kid.left && kid.kind == Kind::Stdio), "what it left in its group goes on");
        }
        for link in self.cores.iter().filter(|c| c.welcome).map(|c| c.link) {
            let newer = self.cores.iter().any(|c| c.welcome && c.link > link);
            assert!(!newer || !self.run.is_open(link), "two cores are attached");
        }
    }

    /// Whatever has happened: a core that comes now finds every child, gets every byte, and can bring all to an end.
    pub fn finish(mut self) -> BTreeSet<Sometimes> {
        (self.scope.link_room, self.scope.input_room, self.run.world.upgrades) = (usize::MAX, usize::MAX, false);
        self.run.world.links.values_mut().for_each(|w| w.room = usize::MAX);
        // what was said is done, and that may be the end of everything
        self.settle();
        for core in 0..self.cores.len() {
            self.hear(core);
            assert!(self.cores[core].faults.is_empty() || !self.cores[core].alive, "a mistake that nobody named");
            self.die(core);
        }
        for (link, guest) in std::mem::take(&mut self.guests) {
            let code = match guest {
                Guest::Silent => None,
                Guest::Old => Some(Code::Wire),
                Guest::Early => Some(Code::NotAttached),
            };
            // or it was closed unread
            match &self.run.hear(link)[..] {
                [] => {}
                [News::Refused(None, said)] if Some(*said) == code => self.note(true, Sometimes::Refused(said.number())),
                other => panic!("{guest:?} hears {other:?}"),
            }
            self.run.hang_up(link);
        }
        self.settle();
        if !self.run.world.listening {
            self.pass(Duration::from_secs(3));
            assert!(self.run.holder.is_none() && self.run.world.kids.values().all(|k| k.named), "all ends within the limit");
            return self.sometimes;
        }
        if self.pass.is_none() {
            self.pass(SUCCESSOR_WAIT); // whoever was named, doesn't come
            if self.run.holder.is_none() {
                return self.sometimes; // (the judge has looked whom it left)
            }
        }
        for kid in self.run.world.kids.values_mut() {
            (kid.room, kid.unread) = (usize::MAX, 0);
        }
        self.act(Act::Connect);
        let c = self.cores.len() - 1;
        while self.goes_on(c) {}
        assert!(self.cores[c].listed && self.run.is_open(self.cores[c].link));
        for (key, stored) in self.store.iter().filter(|(_, s)| !s.released) {
            let (seen, did) = (&self.cores[c].seen[key], &self.did[key]);
            let record = seen.record.as_ref().expect("every child was named");
            if self.kind(*key) == Kind::Service || matches!(record.process, Process::Failed { .. }) {
                continue;
            }
            assert_eq!(seen.output, Some(did.own), "all output of {key} has come");
            let kid = &self.run.world.kids[&name(*key)];
            if kid.runs() && !kid.deaf {
                let typed = kid.got.iter().filter(|b| **b == TYPED).count() as u64;
                assert_eq!((kid.got.len() as u64 - typed, kid.got_end), (stored.input, stored.closed), "all input of {key} was written");
                assert!(typed >= did.typed.1, "and what was typed");
            }
        }
        let link = self.cores[c].link;
        for (key, _) in self.store.iter().filter(|(_, s)| !s.released) {
            self.run.say(link, &ToHolder::Release { key: name(*key) });
        }
        self.run.settle();
        assert!(self.run.hear(link).iter().all(|n| !matches!(n, News::Refused(..))));
        self.run.ask(link, &ToHolder::Goodbye(Leave::Stay));
        self.run.hang_up(link);
        self.run.pass(Duration::from_secs(20));
        assert!(self.run.world.kids.is_empty(), "nothing is left of any child");
        assert_eq!(self.run.over, Some(Over::Idle));
        assert!(self.lock.is_none_or(|l| l.copies() == usize::from(self.run.world.lock.is_some())), "and nobody else has the lock");
        self.sometimes
    }
    fn settle(&mut self) {
        while !self.run.ready().is_empty() {
            let ready = self.run.ready();
            self.turn(&ready);
        }
        self.check();
    }
    /// [`Run::pass`], with a look at each turn.
    fn pass(&mut self, time: Duration) {
        let end = self.run.world.now.after(time);
        self.settle();
        while let Some(at) = self.run.holder.as_ref().and_then(|h| h.next_deadline()).filter(|at| *at <= end) {
            self.run.world.now = at.max(self.run.world.now);
            self.turn(&[]);
            self.settle();
        }
        self.run.world.now = end;
    }
    /// One round of the last core's work. `false`: there was nothing to do.
    fn goes_on(&mut self, c: usize) -> bool {
        self.settle();
        let starting: Vec<_> = self.run.world.kids.iter().filter(|(_, k)| k.start.is_none()).map(|(key, _)| key.get()).collect();
        starting.into_iter().for_each(|key| self.act(Act::Starts(key, true)));
        self.settle();
        let news = !self.run.world.links[&self.cores[c].link].down.bytes.is_empty();
        self.hear(c);
        for (key, seen) in self.cores[c].seen.clone() {
            if let Some(output) = seen.output.filter(|at| *at > self.store[&key].output && !self.store[&key].released) {
                self.store.get_mut(&key).unwrap().output = output;
                self.run.say(self.cores[c].link, &ToHolder::Confirm { key: name(key), offset: output });
            }
        }
        news
    }
}

fn name(key: u64) -> ChildKey {
    crate::world::key(key)
}
