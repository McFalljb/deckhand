//! A world in memory for one holder. Nothing happens in it by itself: every start, byte, end and moment comes from the
//! test. It is stricter than the traits: what they allow and the holder has no reason to do, stops the test.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fmt;
use std::rc::Rc;
use std::time::Duration;

use deckhand_holder::{Bounds, Holder, Origin, Over, Place};
use deckhand_holder_wire::frame::{Frame, Type, measure};
use deckhand_holder_wire::io::*;
use deckhand_holder_wire::launch::{Confinement, Kind, Launch, Role, Service, Size};
use deckhand_holder_wire::message::{Code, Fault, InputResult, Piece, ToCore, ToHolder, Whom};
use deckhand_holder_wire::record::{ChildRecord, Front, HolderRecord, Input, InputState, Process, Program, Step, Supervision};
use deckhand_holder_wire::state::{self, Owner, State};
use deckhand_holder_wire::{ChildKey, Instance, Moment, Versions};

pub const PID: i32 = 4000;
pub const KILL: u8 = 9;
/// The most of one stream that goes out in one child's turn.
pub const TURN: usize = 16 << 10;
/// Bytes of somebody else than the child.
pub const FOREIGN: u8 = 0xEE;
/// What these holders and cores speak, so that there are older and newer ones.
pub const SPOKEN: Versions = Versions { oldest: 2, newest: 3 };
pub fn bounds() -> Bounds {
    Bounds { wire: SPOKEN, ..Bounds::default() }
}

pub fn key(n: u64) -> ChildKey {
    ChildKey::new(n).unwrap()
}

/// Something beside the state: two worlds that differ only here are the same.
#[derive(Clone, Default)]
pub struct Aside<T>(pub T);
impl<T> fmt::Debug for Aside<T> {
    fn fmt(&self, _: &mut fmt::Formatter<'_>) -> fmt::Result {
        Ok(())
    }
}

/// A descriptor that came over a link. As long as somebody has a copy, it is open.
#[derive(Clone, Debug)]
pub struct Token(pub u8, Rc<()>);
/// The name of one that can't be a lock.
pub const NO_FILE: u8 = 0;

impl Token {
    /// How many others there are of it: this one is the test's.
    pub fn copies(&self) -> usize {
        Rc::strong_count(&self.1) - 1
    }
}
pub fn token(name: u8) -> Token {
    Token(name, Rc::new(()))
}

/// One direction of a link.
#[derive(Debug, Default)]
pub struct Pipe {
    pub bytes: VecDeque<u8>,
    /// Behind so many of the bytes.
    along: VecDeque<(usize, Token)>,
}

impl Pipe {
    fn put(&mut self, bytes: &[u8], token: Option<Token>) {
        self.along.extend(token.map(|t| (self.bytes.len(), t)));
        self.bytes.extend(bytes);
    }
    /// A read brings every descriptor of its bytes, as Linux does.
    fn take(&mut self, count: usize) -> (Vec<u8>, Vec<Token>) {
        let mut tokens = vec![];
        while self.along.front().is_some_and(|a| a.0 < count) {
            tokens.push(self.along.pop_front().unwrap().1);
        }
        self.along.iter_mut().for_each(|a| a.0 -= count);
        (self.bytes.drain(..count).collect(), tokens)
    }
}

#[derive(Debug)]
pub struct Wire {
    pub up: Pipe,
    pub down: Pipe,
    /// So many bytes wait for the core before a write is refused.
    pub room: usize,
    pub core_closed: bool,
    pub holder_closed: bool,
    /// Another process writes to it from now on.
    pub stranger: bool,
    /// Where each whole message ends that a core said, and so far the holder has read.
    said: Aside<VecDeque<u64>>,
    taken: Aside<u64>,
    /// What the core read and is no whole frame yet.
    part: (Vec<u8>, Vec<Token>),
}

impl Wire {
    /// Where the last whole message ends that a core said.
    pub fn said_to(&self) -> u64 {
        self.said.0.back().copied().unwrap_or(0)
    }
    /// So far the holder has read. (It reads one message at a time, and does what that says before it reads on.)
    pub fn heard_to(&self) -> u64 {
        self.taken.0
    }
    /// How many whole messages wait that the holder hasn't read to their end.
    pub fn unheard(&self) -> usize {
        self.said.0.iter().filter(|end| **end > self.taken.0).count()
    }
}

/// What a core hears.
#[derive(Clone, Debug)]
pub enum News {
    Welcome { wire: u32, instance: Instance, mark: Vec<u8> },
    Refused(Option<ChildKey>, Code),
    Holder(HolderRecord),
    Child(ChildKey, Kind, ChildRecord),
    Listed,
    Output(ChildKey, u64, Vec<u8>),
    Errors(ChildKey, u64, Vec<u8>),
    InputResult(ChildKey, u64, InputResult),
    Front(u64, Front),
    Pong(u64),
    Supervision(Supervision),
    Bye(Option<[u8; 32]>),
    LockHeld(Token),
}

#[derive(Debug)]
pub struct Kid {
    pub kind: Kind,
    /// `None`: it doesn't run yet.
    pub start: Option<Started>,
    /// It got its first signal when nobody knew yet whether it runs.
    pub late: bool,
    /// Killed before anybody knew: it ran already.
    pub ran_just_before: bool,

    /// What it was given, all of it.
    pub got: Vec<u8>,
    /// So many of them it hasn't read, and it takes `room`.
    pub unread: usize,
    pub room: usize,
    pub got_end: bool,
    pub input_closed: bool,
    pub deaf: bool,

    /// What it wrote and nobody has read.
    pub out: VecDeque<u8>,
    /// All it and its own children ever wrote.
    pub printed: u64,
    /// So much of it the holder has read.
    pub taken: u64,
    pub out_closed: bool,
    /// Something it left behind writes there as fast as anybody reads.
    pub endless: bool,
    pub err: VecDeque<u8>,
    pub complained: u64,
    pub err_closed: bool,
    /// Since it was reaped: so many of `out` are its own.
    pub own: Option<usize>,
    /// It is a terminal, and since it was reaped a read has found nothing more there.
    pub read_out: bool,

    pub exit: Option<Exit>,
    /// Something that it started is in its group still.
    pub left: bool,
    /// It was reaped.
    pub named: bool,
    pub closed: bool,
    /// Only `KILL` ends it, or not even that.
    pub stubborn: bool,
    pub stuck: bool,
    pub signals: Vec<(u8, Whom)>,
    pub size: Option<Size>,
    pub front: Front,
}

impl Kid {
    pub fn runs(&self) -> bool {
        matches!(self.start, Some(Started::Running(_))) && self.exit.is_none()
    }
    pub fn print(&mut self, bytes: &[u8]) {
        assert!(!self.out_closed);
        self.out.extend(bytes);
        self.printed += bytes.len() as u64;
    }
    pub fn complain(&mut self, bytes: &[u8]) {
        self.err.extend(bytes);
        self.complained += bytes.len() as u64;
    }
    /// Its first process ends. `alone`: nothing it started still has its streams.
    pub fn exits(&mut self, exit: Exit, alone: bool) {
        assert!(self.runs());
        (self.exit, self.left) = (Some(exit), !alone);
        if alone {
            (self.out_closed, self.err_closed) = (true, true);
        }
        self.deaf |= alone;
    }
}

/// Every descriptor of the holder's world, and what the test decides about it.
#[derive(Debug)]
pub struct World {
    pub now: Moment,
    /// How long each call takes that may wait.
    pub pause: Duration,
    /// Linux says of every byte who wrote it. macOS doesn't when that process is gone.
    pub names_the_dead: bool,
    pub listening: bool,
    pub door: VecDeque<(LinkId, Option<&'static str>)>,
    pub no_descriptors: bool,
    pub links: BTreeMap<LinkId, Wire>,
    pub windows: BTreeSet<LinkId>,
    pub kids: BTreeMap<ChildKey, Kid>,
    pub lock: Option<Token>,
    /// It was named as one that has ended, and is to be reaped next.
    ends: Option<ChildKey>,
    /// The most that one read or write moves.
    pub piece: usize,
    pub previous_core: bool,
    pub cores_start: bool,
    pub cores_started: Aside<Vec<(Moment, String)>>,
    pub upgrades: bool,
    /// What the next holder gets, read back from the bytes.
    next: Option<State>,
    /// Another holder has everything: this one may not touch it.
    replaced: bool,
    pub started: Aside<Vec<ChildKey>>,
    pub log: Aside<Vec<String>>,
    /// Reads and writes on children's streams: what a turn costs.
    pub touched: Aside<Vec<ChildKey>>,
    dice: u8,
}

impl World {
    fn new() -> Self {
        Self {
            now: Moment(1_000_000_000_000),
            pause: Duration::ZERO,
            names_the_dead: true,
            listening: true,
            door: VecDeque::new(),
            no_descriptors: false,
            links: BTreeMap::new(),
            windows: BTreeSet::new(),
            kids: BTreeMap::new(),
            lock: None,
            ends: None,
            piece: usize::MAX,
            previous_core: false,
            cores_start: true,
            cores_started: Aside::default(),
            upgrades: true,
            next: None,
            replaced: false,
            started: Aside::default(),
            log: Aside::default(),
            touched: Aside::default(),
            dice: 0,
        }
    }
    fn touch(&self) {
        assert!(!self.replaced, "a holder that was replaced goes on");
    }
    fn wire(&mut self, link: LinkId) -> &mut Wire {
        self.touch();
        self.links.get_mut(&link).filter(|w| !w.holder_closed).expect("the holder uses a link it has")
    }
    fn kid(&mut self, key: ChildKey) -> &mut Kid {
        self.touch();
        self.kids.get_mut(&key).expect("the holder speaks of a child it has")
    }

    pub fn is_ready(&self, want: &Readiness) -> bool {
        let wire = |id: LinkId| &self.links[&id];
        let kid = |key: ChildKey| &self.kids[&key];
        let read = match want.source {
            Source::Listener => !self.door.is_empty(),
            Source::Link(id) => !wire(id).up.bytes.is_empty() || wire(id).core_closed || wire(id).stranger,
            Source::Start(key) => kid(key).start.is_some() && kid(key).own.is_none(),
            Source::Output(key) => !kid(key).out.is_empty() || kid(key).out_closed,
            Source::Errors(key) => !kid(key).err.is_empty() || kid(key).err_closed,
            Source::Ends => self.kids.values().any(Self::can_be_reaped),
            Source::Input(_) => false,
        };
        let write = match want.source {
            Source::Link(id) => wire(id).core_closed || wire(id).down.bytes.len() < wire(id).room,
            Source::Input(key) => kid(key).deaf || kid(key).unread < kid(key).room,
            _ => false,
        };
        (want.read && read) || (want.write && write)
    }
    fn can_be_reaped(kid: &Kid) -> bool {
        kid.exit.is_some() && !kid.named
    }

    /// The descriptors that go along with the state.
    fn owners(&self) -> Vec<Owner> {
        let mut owners = vec![Owner::Listener, Owner::HolderLock];
        owners.extend(self.lock.iter().map(|_| Owner::Lock));
        for (key, kid) in self.kids.iter().filter(|(_, k)| !k.closed) {
            match kid.kind {
                Kind::Terminal => owners.push(Owner::Terminal(*key)),
                Kind::Service => {}
                Kind::Stdio => {
                    owners.extend((!kid.input_closed).then_some(Owner::Input(*key)));
                    owners.extend([Owner::Output(*key), Owner::Errors(*key)]);
                }
            }
        }
        owners
    }
}

impl Clock for World {
    fn now(&self) -> Moment {
        self.touch();
        self.now
    }
}

impl Links for World {
    type Descriptor = Token;
    fn accept(&mut self) -> Accept {
        self.touch();
        assert!(self.listening, "nobody can come any more");
        if self.door.is_empty() {
            return Accept::Nobody;
        }
        if self.no_descriptors {
            return Accept::NoRoom;
        }
        match self.door.pop_front().unwrap() {
            (id, None) => Accept::Link(id),
            (id, Some(why)) => {
                self.links.get_mut(&id).unwrap().holder_closed = true;
                Accept::TurnedAway(why)
            }
        }
    }
    fn read_link(&mut self, link: LinkId, into: &mut [u8], along: &mut Vec<Token>) -> Read {
        let (piece, names_the_dead) = (self.piece, self.names_the_dead);
        let wire = self.wire(link);
        assert!(!into.is_empty());
        let count = into.len().min(wire.up.bytes.len()).min(piece);
        if wire.stranger || (count > 0 && wire.core_closed && !names_the_dead) {
            return Read::Stranger;
        }
        if count == 0 {
            return if wire.core_closed { Read::End } else { Read::Nothing };
        }
        wire.taken.0 += count as u64;
        let (bytes, tokens) = wire.up.take(count);
        into[..count].copy_from_slice(&bytes);
        along.extend(tokens);
        Read::Bytes(count)
    }
    fn write_link(&mut self, link: LinkId, bytes: &[u8]) -> Write {
        self.write(link, bytes, None)
    }
    fn close_link(&mut self, link: LinkId) {
        let wire = self.wire(link);
        wire.holder_closed = true;
        wire.up = Pipe::default();
    }
    fn is_window(&mut self, link: LinkId) -> bool {
        self.wire(link);
        self.now = self.now.after(self.pause);
        self.windows.contains(&link)
    }
    fn keep_lock(&mut self, lock: Token) -> bool {
        self.touch();
        let is_file = lock.0 != NO_FILE;
        if is_file {
            self.lock = Some(lock);
        }
        is_file
    }
    fn has_lock(&self) -> bool {
        self.touch();
        self.lock.is_some()
    }
    fn write_link_with_lock(&mut self, link: LinkId, bytes: &[u8]) -> Write {
        let lock = self.lock.clone();
        assert!(lock.is_some() && bytes.len() >= 21, "a whole frame goes with it");
        self.write(link, bytes, lock)
    }
    fn stop_listening(&mut self) {
        self.touch();
        self.listening = false;
        for (id, _) in std::mem::take(&mut self.door) {
            self.links.get_mut(&id).unwrap().holder_closed = true;
        }
    }
}

impl World {
    fn write(&mut self, link: LinkId, bytes: &[u8], token: Option<Token>) -> Write {
        let piece = self.piece;
        let wire = self.wire(link);
        assert!(!bytes.is_empty());
        if wire.core_closed {
            return Write::Gone;
        }
        let count = bytes.len().min(wire.room.saturating_sub(wire.down.bytes.len())).min(piece);
        if count > 0 {
            wire.down.put(&bytes[..count], token);
        }
        Write::Took(count)
    }
}

impl Children for World {
    fn start(&mut self, key: ChildKey, launch: &Launch) {
        self.touch();
        assert!(!self.started.0.contains(&key), "{key:?} is started twice");
        self.started.0.push(key);
        let kid = Kid {
            kind: launch.kind(),
            start: None,
            late: false,
            ran_just_before: false,
            got: vec![],
            unread: 0,
            room: usize::MAX,
            got_end: false,
            input_closed: false,
            deaf: false,
            out: VecDeque::new(),
            printed: 0,
            taken: 0,
            out_closed: false,
            endless: false,
            err: VecDeque::new(),
            complained: 0,
            err_closed: false,
            own: None,
            read_out: false,
            exit: None,
            left: false,
            named: false,
            closed: false,
            stubborn: false,
            stuck: false,
            signals: vec![],
            size: launched_size(launch),
            front: Front::default(),
        };
        let before = self.kids.insert(key, kid);
        assert!(before.is_none());
    }
    fn started(&mut self, key: ChildKey) -> Started {
        let kid = self.kid(key);
        let started = kid.start.unwrap_or(Started::Waiting);
        if matches!(started, Started::Failed { .. }) {
            self.kids.remove(&key);
        }
        started
    }

    fn write_input(&mut self, key: ChildKey, bytes: &[u8]) -> Write {
        self.touched.0.push(key);
        let piece = self.piece;
        let kid = self.kid(key);
        assert!(!kid.closed && !kid.input_closed && !kid.named && kid.kind != Kind::Service, "{key:?} has no input");
        if kid.deaf {
            return Write::Gone;
        }
        let count = bytes.len().min(kid.room - kid.unread).min(piece);
        kid.got.extend(&bytes[..count]);
        kid.unread += count;
        Write::Took(count)
    }
    fn close_input(&mut self, key: ChildKey) {
        let kid = self.kid(key);
        assert!(!kid.closed && !kid.input_closed && kid.kind == Kind::Stdio, "{key:?} has no input that ends");
        (kid.input_closed, kid.got_end) = (true, !kid.deaf && kid.exit.is_none());
    }
    fn read_output(&mut self, key: ChildKey, into: &mut [u8]) -> Read {
        self.touched.0.push(key);
        let piece = self.piece;
        let kid = self.kid(key);
        assert!(!kid.closed && !into.is_empty() && kid.kind != Kind::Service);
        assert!(!kid.read_out, "a terminal is read past its program's end");
        if kid.endless && kid.named {
            kid.out.resize(into.len(), FOREIGN);
        }
        if kid.out.is_empty() {
            kid.read_out = kid.named && kid.kind == Kind::Terminal;
            return if kid.out_closed { Read::End } else { Read::Nothing };
        }
        let count = into.len().min(kid.out.len()).min(piece);
        if let Some(own) = &mut kid.own {
            *own = own.checked_sub(count).expect("nothing is read that isn't the child's own");
        }
        kid.taken += count as u64;
        kid.out.drain(..count).zip(into).for_each(|(b, i)| *i = b);
        Read::Bytes(count)
    }
    fn read_errors(&mut self, key: ChildKey, into: &mut [u8]) -> Read {
        self.touched.0.push(key);
        let piece = self.piece;
        let kid = self.kid(key);
        assert!(!kid.closed && !into.is_empty() && kid.kind == Kind::Stdio);
        if kid.err.is_empty() {
            return if kid.err_closed { Read::End } else { Read::Nothing };
        }
        let count = into.len().min(kid.err.len()).min(piece);
        kid.err.drain(..count).zip(into).for_each(|(b, i)| *i = b);
        Read::Bytes(count)
    }
    fn output_waiting(&mut self, key: ChildKey) -> usize {
        let kid = self.kid(key);
        assert!(kid.kind == Kind::Stdio, "nobody can count what a terminal holds");
        assert!(kid.named && kid.own.is_none() && !kid.closed, "it is asked once, when it was named");
        kid.own = Some(kid.out.len());
        kid.out.len()
    }

    fn resize(&mut self, key: ChildKey, size: Size) {
        let kid = self.kid(key);
        assert!(!kid.closed && kid.kind == Kind::Terminal);
        kid.size = Some(size);
    }
    fn front(&mut self, key: ChildKey, started: Program) -> Front {
        let kid = self.kid(key);
        assert!(!kid.closed && kid.kind == Kind::Terminal);
        assert_eq!(kid.start, Some(Started::Running(started)), "it is compared with what was started");
        kid.front
    }
    fn signal(&mut self, key: ChildKey, signal: u8, whom: Whom) -> bool {
        let ends = self.ends == Some(key);
        let kid = self.kid(key);
        assert!(!kid.named, "a signal for a process that was reaped");
        if ends {
            assert_eq!((signal, whom, kid.kind), (KILL, Whom::Group, Kind::Stdio), "it has ended, and this is for what it left");
            kid.left = false;
            return true;
        }
        if signal > 60 {
            return false;
        }
        kid.late |= kid.start.is_none() && kid.signals.is_empty();
        kid.signals.push((signal, whom));
        kid.left &= (signal, whom) != (KILL, Whom::Group);
        if kid.exit.is_some() || kid.stuck || (kid.stubborn && signal != KILL) || !matches!(signal, 1 | 9 | 15) {
            return true;
        }
        if kid.start.is_none() {
            kid.start = Some(if kid.ran_just_before { Started::Running(program(key)) } else { Started::Failed { step: Step::Program, errno: 0 } });
        }
        if kid.runs() {
            kid.exits(Exit { code: None, signal: Some(signal.into()) }, true);
        }
        true
    }
    fn ended(&mut self) -> Option<ChildKey> {
        self.touch();
        assert_eq!(self.ends, None, "the one before is reaped first");
        let (key, kid) = self.kids.iter().find(|(_, k)| Self::can_be_reaped(k))?;
        assert!(matches!(kid.start, Some(Started::Running(_))));
        self.ends = Some(*key);
        self.ends
    }
    fn reap(&mut self, key: ChildKey) -> Exit {
        assert_eq!(self.ends.take(), Some(key), "nobody else has ended");
        let kid = self.kid(key);
        kid.named = true;
        kid.exit.unwrap()
    }
    fn close(&mut self, key: ChildKey) {
        let kid = self.kid(key);
        assert!(!kid.closed, "it is closed once");
        (kid.closed, kid.deaf) = (true, true);
        kid.out.clear();
        kid.err.clear();
    }
    fn forget(&mut self, key: ChildKey) {
        let kid = self.kid(key);
        assert!(kid.closed && kid.named, "it is forgotten when nothing of it is left");
        self.kids.remove(&key);
    }
}

pub fn program(key: ChildKey) -> Program {
    Program { pid: 5000 + key.get() as i32, born: key.get(), file: None }
}

impl Machine for World {
    fn random(&mut self, out: &mut [u8]) {
        self.dice += 1;
        out.fill(self.dice);
    }
    fn has_previous_core(&self) -> bool {
        self.previous_core
    }
    fn start_core(&mut self, program: &str) -> Result<(), String> {
        self.touch();
        self.cores_started.0.push((self.now, program.to_owned()));
        self.now = self.now.after(self.pause);
        if self.cores_start { Ok(()) } else { Err("not a core".to_owned()) }
    }
    fn upgrade(&mut self, _: &str, _: Versions, state: &State) -> Upgraded {
        self.touch();
        self.now = self.now.after(self.pause);
        let owners = self.owners();
        let bytes = state.write(&owners).expect("what a holder hands over is whole");
        assert!(self.next.is_none());
        if !self.upgrades {
            return Upgraded::Refused(Fault(Code::Upgrade, "it isn't a holder"));
        }
        let (state, back) = State::read(&bytes, owners.len()).expect("and can be read");
        assert_eq!(back, owners);
        (self.next, self.replaced) = (Some(state), true);
        Upgraded::Replaced
    }
    fn log(&mut self, line: fmt::Arguments<'_>) {
        self.touch();
        self.log.0.push(line.to_string());
    }
}

/// How a failed upgrade ends: the new program is there, or the old one's copy has all of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Next {
    Upgraded,
    Adopts,
}

/// A holder in its world, and the cores that talk to it.
#[derive(Debug)]
pub struct Run {
    pub world: World,
    pub holder: Option<Holder<World>>,
    pub bounds: Bounds,
    pub next: Next,
    pub over: Option<Over>,
    connected: u64,
    wants: Aside<Vec<Readiness>>,
}

impl Run {
    pub fn new(bounds: Bounds) -> Self {
        let world = World::new();
        let place = Place { run_dir: "/run/h".into(), data_dir: "/data".into(), socket: "/run/h/holder.sock".into() };
        Self::from(world, Origin::Nothing(place), bounds)
    }
    fn from(mut world: World, origin: Origin, bounds: Bounds) -> Self {
        let holder = Holder::new(&mut world, origin, PID, bounds);
        Self { world, holder: Some(holder), bounds, next: Next::Upgraded, over: None, connected: 0, wants: Aside::default() }
    }

    /// One that took over so many children that never ran.
    pub fn with_failed(kind: Kind, count: usize) -> Self {
        let failed = |n| state::Child {
            key: key(n),
            kind,
            label: String::new(),
            process: Process::Failed { step: Step::Program, errno: 2 },
            program: None,
            launched: Moment(0),
            size: launched_size(&launch(kind)),
            adopted: false,
            released: false,
            input: Input { state: InputState::Broken, accepted: 0, written: 0 },
            closing: false,
            queued: vec![],
            queued_if_idle: 0,
            output_base: 0,
            told: 0,
            output: vec![],
            errors_base: 0,
            errors: vec![],
        };
        let children = (1..=count as u64).map(failed).collect();
        let dir = String::from("/r");
        let state =
            State { instance: Instance([1; 16]), mark: vec![], keeps_sessions: true, run_dir: dir.clone(), data_dir: dir.clone(), socket: dir, successor: None, watch: Default::default(), children };
        Self::from(World::new(), Origin::Upgraded(state), bounds())
    }

    // ---- turns

    /// What the holder wants to hear of and could now.
    pub fn ready(&mut self) -> Vec<Readiness> {
        let Some(holder) = &self.holder else { return vec![] };
        holder.interest(&mut self.wants.0);
        self.wants.0.iter().filter(|w| self.world.is_ready(w)).copied().collect()
    }
    pub fn turn_with(&mut self, ready: &[Readiness]) {
        let holder = self.holder.as_mut().expect("there is a holder");
        let began = self.world.now;
        holder.turn(&mut self.world, ready);
        self.over = holder.over();
        match self.over {
            None => {
                holder.check();
                assert!(holder.next_deadline().is_none_or(|at| at > began), "what was due was done, or it would spin");
            }
            Some(Over::Replaced) => {
                // its links end with it
                self.world.replaced = false;
                let waits: Vec<_> = self.world.door.iter().map(|d| d.0).collect();
                for (_, wire) in self.world.links.iter_mut().filter(|(id, w)| !w.holder_closed && !waits.contains(id)) {
                    (wire.holder_closed, wire.up) = (true, Pipe::default());
                }
                let state = self.world.next.take().unwrap();
                let origin = match self.next {
                    Next::Upgraded => Origin::Upgraded(state),
                    Next::Adopts => Origin::Adopted { state, why: "it didn't come up".into() },
                };
                // who knocks meanwhile, waits
                self.holder = Some(Holder::new(&mut self.world, origin, PID, self.bounds));
            }
            Some(_) => {
                self.holder = None;
                assert!(!self.world.listening);
                assert!(self.world.kids.values().all(|k| k.stuck || k.named), "a child outlives the holder");
            }
        }
        for line in &self.world.log.0 {
            assert!(!line.contains("mistake"), "{line}");
        }
    }
    /// One turn in which the holder hears of nothing else.
    pub fn turn_on(&mut self, source: Source) {
        let ready: Vec<_> = self.ready().into_iter().filter(|r| r.source == source).collect();
        assert!(!ready.is_empty(), "{source:?} isn't ready");
        self.turn_with(&ready);
    }
    /// Turns until nothing is ready any more. Something that stays ready would be a loop that never rests.
    pub fn settle(&mut self) {
        for _ in 0..100_000 {
            let ready = self.ready();
            if ready.is_empty() {
                return;
            }
            self.turn_with(&ready);
        }
        panic!("it never rests: {:?}", self.ready());
    }
    /// Lets so much time pass, in the steps the holder asks for.
    pub fn pass(&mut self, time: Duration) {
        let end = self.world.now.after(time);
        self.settle();
        while let Some(at) = self.holder.as_ref().and_then(|h| h.next_deadline()).filter(|at| *at <= end) {
            self.world.now = at.max(self.world.now);
            self.turn_with(&[]);
            self.settle();
        }
        self.world.now = end;
    }

    // ---- cores

    /// `core`: the socket's end in some process. It isn't let in before the holder's next turn.
    pub fn connect(&mut self) -> LinkId {
        self.connected += 1;
        let id = LinkId(self.connected);
        let wire = Wire {
            up: Pipe::default(),
            down: Pipe::default(),
            room: usize::MAX,
            core_closed: false,
            holder_closed: false,
            stranger: false,
            said: Aside::default(),
            taken: Aside::default(),
            part: (vec![], vec![]),
        };
        self.world.links.insert(id, wire);
        if self.world.listening {
            self.world.door.push_back((id, None));
        } else {
            self.world.links.get_mut(&id).unwrap().holder_closed = true;
        }
        id
    }
    pub fn raw(&mut self, core: LinkId, bytes: &[u8], token: Option<Token>) {
        let wire = self.world.links.get_mut(&core).unwrap();
        assert!(!wire.core_closed);
        if !wire.holder_closed {
            wire.up.put(bytes, token);
        }
    }
    /// A whole message, whatever it says.
    pub fn message(&mut self, core: LinkId, bytes: &[u8]) {
        self.raw(core, bytes, None);
        let wire = self.world.links.get_mut(&core).unwrap();
        let end = wire.taken.0 + wire.up.bytes.len() as u64;
        wire.said.0.extend((!wire.holder_closed).then_some(end));
    }
    pub fn say(&mut self, core: LinkId, words: &ToHolder<'_>) {
        self.message(core, &frame(words));
    }
    pub fn say_lock(&mut self, core: LinkId, name: u8) -> Token {
        let token = token(name);
        self.raw(core, &frame(&ToHolder::KeepLock), Some(token.clone()));
        token
    }
    pub fn hang_up(&mut self, core: LinkId) {
        self.world.links.get_mut(&core).unwrap().core_closed = true;
    }
    pub fn is_open(&self, core: LinkId) -> bool {
        !self.world.links[&core].holder_closed
    }
    /// All that has come for a core since it last asked.
    pub fn hear(&mut self, core: LinkId) -> Vec<News> {
        let wire = self.world.links.get_mut(&core).unwrap();
        let (bytes, tokens) = wire.down.take(wire.down.bytes.len());
        wire.part.0.extend(bytes);
        wire.part.1.extend(tokens);
        let (mut news, mut rest) = (vec![], &wire.part.0[..]);
        while rest.len() >= 21 {
            let length = measure(rest).expect("a holder sends whole frames");
            let Some(whole) = rest.split_off(..length) else { break };
            let token = (whole[4] == 26).then(|| wire.part.1.remove(0));
            news.push(News::of(&ToCore::read(&Frame::parse(whole, token.is_some()).unwrap()).expect("and sensible ones"), token));
        }
        let left = rest.len();
        wire.part.0.drain(..wire.part.0.len() - left);
        news
    }

    // ---- shorthands for the tests of one thing

    /// A core that said `HELLO`, with what it was told until the end of the list.
    pub fn attach(&mut self) -> (LinkId, Vec<News>) {
        let core = self.connect();
        self.say(core, &ToHolder::Hello { wire: SPOKEN, secret: None });
        self.settle();
        let news = self.hear(core);
        assert!(matches!(news[..], [News::Welcome { .. }, News::Holder(_), ..]), "{news:?}");
        (core, news)
    }
    /// Says it, lets the holder do it, and hears what comes of that.
    pub fn ask(&mut self, core: LinkId, words: &ToHolder<'_>) -> Vec<News> {
        self.say(core, words);
        self.settle();
        self.hear(core)
    }
    /// Starts a child that runs.
    pub fn spawn(&mut self, core: LinkId, n: u64, kind: Kind) -> &mut Kid {
        self.ask(core, &ToHolder::Spawn { key: key(n), launch: launch(kind) });
        self.world.kids.get_mut(&key(n)).unwrap().start = Some(Started::Running(program(key(n))));
        self.settle();
        self.hear(core);
        self.kid(n)
    }
    pub fn kid(&mut self, n: u64) -> &mut Kid {
        self.world.kids.get_mut(&key(n)).expect("the child is there")
    }
    /// What the holder says of its children to a core that attaches now. That ends the one that is attached.
    pub fn records(&mut self) -> (LinkId, BTreeMap<ChildKey, ChildRecord>) {
        let (core, news) = self.attach();
        let records = news.into_iter().filter_map(|n| if let News::Child(key, _, record) = n { Some((key, record)) } else { None });
        (core, records.collect())
    }
}

pub fn frame(words: &ToHolder<'_>) -> Vec<u8> {
    let mut out = vec![];
    words.put(&mut out).expect("a core sends only what can be sent");
    out
}

pub fn input(n: u64, offset: u64, bytes: &[u8]) -> ToHolder<'_> {
    ToHolder::Input { key: key(n), piece: Piece { offset, bytes } }
}

/// A frame that says something no core should. `data` is what is behind the header.
pub fn wrong(t: Type, key: u64, number: u64, data: &[u8]) -> Vec<u8> {
    let mut out = vec![];
    Frame { number_of_type: t as u8, key, number, data, descriptor: false }.put(&mut out);
    out
}
/// A launch as it is sent, with something of it changed.
pub fn written(program: &str, confinement: &str) -> Vec<u8> {
    format!(r#"{{"argv":["{program}"],"env":[],"cwd":"","label":""{confinement}}}"#).into_bytes()
}
pub const NO_LIMITS: &str = r#","confinement":{}"#;

pub fn launch(kind: Kind) -> Launch {
    let role = match kind {
        Kind::Terminal => Role::Terminal(Size { columns: 80, rows: 24, width: 0, height: 0 }),
        Kind::Service => Role::Service(Service { log: "/l".into(), run_lock: "/r".into(), spec: "s".into() }),
        Kind::Stdio => Role::Stdio,
    };
    Launch { argv: vec!["/bin/x".into()], env: vec![], cwd: String::new(), label: String::new(), role, confinement: Confinement }
}

fn launched_size(launch: &Launch) -> Option<Size> {
    if let Role::Terminal(size) = launch.role { Some(size) } else { None }
}

pub fn exit(code: i32) -> Exit {
    Exit { code: Some(code), signal: None }
}

impl News {
    fn of(said: &ToCore<'_>, token: Option<Token>) -> Self {
        match said.clone() {
            ToCore::Welcome { wire, instance, mark } => Self::Welcome { wire, instance, mark: mark.to_vec() },
            ToCore::Refused { key, code, .. } => Self::Refused(key, code),
            ToCore::Holder(record) => Self::Holder(record),
            ToCore::Child { key, kind, record } => Self::Child(key, kind, record),
            ToCore::Listed => Self::Listed,
            ToCore::Output { key, piece } => Self::Output(key, piece.offset, piece.bytes.to_vec()),
            ToCore::Errors { key, piece } => Self::Errors(key, piece.offset, piece.bytes.to_vec()),
            ToCore::InputResult { key, ask, result } => Self::InputResult(key, ask, result),
            ToCore::FrontIs { ask, front, .. } => Self::Front(ask, front),
            ToCore::Pong { ask } => Self::Pong(ask),
            ToCore::Supervision(record) => Self::Supervision(record),
            ToCore::Bye { secret } => Self::Bye(secret.copied()),
            ToCore::LockHeld => Self::LockHeld(token.expect("it came along")),
        }
    }
}
