//! The traits the holder is written against can be the whole world: this one has no thread, no descriptor, no process
//! and no clock that runs. A small loop with the shape of the holder's goes through a life on it: a core attaches,
//! starts an agent, gives it input, dies half-way through a frame, and the next core gets the rest. Then the holder is
//! replaced, and the life goes on in the next one.
#![cfg(unix)]

use std::collections::{BTreeMap, VecDeque};
use std::fmt::Write as _;
use std::rc::{Rc, Weak};
use std::time::Duration;

use deckhand_holder_wire::frame::{Frame, measure};
use deckhand_holder_wire::handoff::may_take_over;
use deckhand_holder_wire::io::*;
use deckhand_holder_wire::launch::{Confinement, Kind, Launch, Role, Size};
use deckhand_holder_wire::limits::{HEADER_BYTES, WIRE};
use deckhand_holder_wire::message::*;
use deckhand_holder_wire::record::*;
use deckhand_holder_wire::state::{Child, Owner, State, Watch};
use deckhand_holder_wire::{ChildKey, Instance, Moment, Versions};
use deckhand_os::framed::{Incoming, Message, Unreadable};

#[derive(Default)]
struct Link {
    /// Each byte with the descriptor that was sent with it.
    sent: VecDeque<(u8, Option<Rc<u32>>)>,
    got: VecDeque<(u8, Option<Rc<u32>>)>,
    gone: bool,
    open: bool,
}

#[derive(Default)]
struct Agent {
    /// Turns until its program runs.
    starts_in: u32,
    /// What it runs now.
    runs: u64,
    input: Vec<u8>,
    input_ended: bool,
    output: VecDeque<u8>,
    exit: Option<Exit>,
    signals: Vec<u8>,
}

/// A script's world. It takes and gives at most `chunk` bytes at a time.
struct Scripted {
    now: Moment,
    chunk: usize,
    knock: VecDeque<LinkId>,
    links: BTreeMap<LinkId, Link>,
    agents: BTreeMap<ChildKey, Agent>,
    lock: Option<Rc<u32>>,
    /// Every descriptor that was ever sent. Each has a number of its own.
    sent: Vec<Weak<u32>>,
    /// What the holder that was replaced left to the next one.
    left: Option<(Vec<u8>, usize)>,
    log: String,
}

impl Scripted {
    fn new(chunk: usize) -> Self {
        Self { now: Moment(0), chunk, knock: VecDeque::new(), links: BTreeMap::new(), agents: BTreeMap::new(), lock: None, sent: vec![], left: None, log: String::new() }
    }
    /// The numbers of those that somebody still has.
    fn open(&self) -> Vec<u32> {
        self.sent.iter().filter_map(|d| d.upgrade().map(|d| *d)).collect()
    }
    fn connect(&mut self, link: u64) {
        self.links.insert(LinkId(link), Link { open: true, ..Default::default() });
        self.knock.push_back(LinkId(link));
    }
    /// The message without its last `cut` bytes, and a descriptor with this number at its first one.
    fn say(&mut self, link: u64, said: &ToHolder<'_>, descriptor: Option<u32>, cut: usize) {
        let mut bytes = vec![];
        said.put(&mut bytes).unwrap();
        bytes.truncate(bytes.len() - cut);
        let mut descriptor = descriptor.map(Rc::new);
        self.sent.extend(descriptor.as_ref().map(Rc::downgrade));
        self.links.get_mut(&LinkId(link)).unwrap().sent.extend(bytes.into_iter().map(|b| (b, descriptor.take())));
    }
}

impl Clock for Scripted {
    fn now(&self) -> Moment {
        self.now
    }
}

impl Links for Scripted {
    type Descriptor = Rc<u32>;
    fn accept(&mut self) -> Accept {
        self.knock.pop_front().map_or(Accept::Nobody, Accept::Link)
    }
    fn read_link(&mut self, link: LinkId, into: &mut [u8], along: &mut Vec<Rc<u32>>) -> Read {
        let link = self.links.get_mut(&link).unwrap();
        let mut bytes = link.sent.iter().map(|(b, _)| *b).collect();
        let read = take(&mut bytes, self.chunk, link.gone, into);
        if let Read::Bytes(count) = read {
            along.extend(link.sent.drain(..count).filter_map(|(_, descriptor)| descriptor));
        }
        read
    }
    fn write_link(&mut self, link: LinkId, bytes: &[u8]) -> Write {
        let link = self.links.get_mut(&link).unwrap();
        if link.gone {
            return Write::Gone;
        }
        let n = bytes.len().min(self.chunk);
        link.got.extend(bytes[..n].iter().map(|b| (*b, None)));
        Write::Took(n)
    }
    fn close_link(&mut self, link: LinkId) {
        self.links.get_mut(&link).unwrap().open = false;
    }
    fn is_window(&mut self, _: LinkId) -> bool {
        false
    }
    fn keep_lock(&mut self, lock: Rc<u32>) -> bool {
        self.lock = Some(lock);
        true
    }
    fn has_lock(&self) -> bool {
        self.lock.is_some()
    }
    fn write_link_with_lock(&mut self, link: LinkId, bytes: &[u8]) -> Write {
        let written = self.write_link(link, bytes);
        if let Write::Took(n @ 1..) = written {
            let got = &mut self.links.get_mut(&link).unwrap().got;
            let at = got.len() - n;
            got[at].1 = self.lock.clone();
        }
        written
    }
    fn stop_listening(&mut self) {}
}

fn take(from: &mut VecDeque<u8>, chunk: usize, ended: bool, into: &mut [u8]) -> Read {
    let count = from.len().min(chunk).min(into.len());
    match count {
        0 if ended => Read::End,
        0 => Read::Nothing,
        _ => {
            into.iter_mut().zip(from.drain(..count)).for_each(|(to, b)| *to = b);
            Read::Bytes(count)
        }
    }
}

impl Children for Scripted {
    fn start(&mut self, key: ChildKey, launch: &Launch) {
        assert_eq!(launch.argv, ["/bin/agent"]);
        self.agents.insert(key, Agent { starts_in: 2, runs: 30, ..Default::default() });
    }
    fn started(&mut self, key: ChildKey) -> Started {
        let agent = self.agents.get_mut(&key).unwrap();
        agent.starts_in = agent.starts_in.saturating_sub(1);
        if agent.starts_in > 0 { Started::Waiting } else { Started::Running(Program { pid: 100, born: 1, file: Some(File { device: 1, inode: agent.runs }) }) }
    }
    fn write_input(&mut self, key: ChildKey, bytes: &[u8]) -> Write {
        let n = bytes.len().min(self.chunk);
        self.agents.get_mut(&key).unwrap().input.extend(&bytes[..n]);
        Write::Took(n)
    }
    fn close_input(&mut self, key: ChildKey) {
        self.agents.get_mut(&key).unwrap().input_ended = true;
    }
    fn read_output(&mut self, key: ChildKey, into: &mut [u8]) -> Read {
        let agent = self.agents.get_mut(&key).unwrap();
        take(&mut agent.output, self.chunk, agent.exit.is_some(), into)
    }
    fn read_errors(&mut self, _: ChildKey, _: &mut [u8]) -> Read {
        Read::End
    }
    fn output_waiting(&mut self, key: ChildKey) -> usize {
        self.agents[&key].output.len()
    }
    fn resize(&mut self, _: ChildKey, _: Size) {}
    fn front(&mut self, key: ChildKey, started: Program) -> Front {
        let same_program = started.file.is_some_and(|f| f.inode == self.agents[&key].runs);
        Front { same_program, ..Default::default() }
    }
    fn signal(&mut self, key: ChildKey, signal: u8, _: Whom) -> bool {
        self.agents.get_mut(&key).unwrap().signals.push(signal);
        true
    }
    fn ended(&mut self) -> Option<ChildKey> {
        None
    }
    fn reap(&mut self, _: ChildKey) -> Exit {
        Exit::default()
    }
    fn close(&mut self, _: ChildKey) {}
    fn forget(&mut self, key: ChildKey) {
        self.agents.remove(&key);
    }
}

impl Machine for Scripted {
    fn random(&mut self, out: &mut [u8]) {
        out.fill(4);
    }
    fn has_previous_core(&self) -> bool {
        false
    }
    fn start_core(&mut self, _: &str) -> Result<(), String> {
        Ok(())
    }
    /// The next program speaks what this one does. Only the links end with the old one.
    fn upgrade(&mut self, _: &str, core: Versions, state: &State) -> Upgraded {
        if let Err(fault) = may_take_over(1, WIRE, 1, core) {
            return Upgraded::Refused(fault);
        }
        let mut owners = vec![Owner::Listener, Owner::HolderLock, Owner::Lock];
        owners.extend(state.children.iter().flat_map(|c| [Owner::Input(c.key), Owner::Output(c.key)]));
        self.left = Some((state.write(&owners).unwrap(), owners.len()));
        self.links.values_mut().for_each(|l| l.open = false);
        Upgraded::Replaced
    }
    fn log(&mut self, line: std::fmt::Arguments<'_>) {
        writeln!(self.log, "{line}").unwrap();
    }
}

/// Far less than the holder: one link, one agent, and no limits. Only the shape is the same.
struct Loop<Io: Links> {
    link: Option<(LinkId, Incoming<Io::Descriptor>)>,
    agent: Option<ChildKey>,
    program: Option<Program>,
    input: Vec<u8>,
    accepted: u64,
    base: u64,
    output: Vec<u8>,
    sent: u64,
    out: Vec<u8>,
    /// Where in `out` the frame begins that the lock goes with.
    lock_at: Option<usize>,
}

impl<Io: HolderIo> Loop<Io> {
    fn new() -> Self {
        Self { link: None, agent: None, program: None, input: vec![], accepted: 0, base: 0, output: vec![], sent: 0, out: vec![], lock_at: None }
    }

    /// The next holder.
    fn from(state: State) -> Self {
        let [child] = &state.children[..] else { panic!() };
        let sent = child.output_base + child.output.len() as u64;
        Self { agent: Some(child.key), program: child.program, input: child.queued.clone(), accepted: child.input.accepted, base: child.output_base, output: child.output.clone(), sent, ..Self::new() }
    }

    fn state(&self) -> State {
        let child = Child {
            key: self.agent.unwrap(),
            kind: Kind::Stdio,
            label: String::new(),
            process: Process::Running,
            program: self.program,
            launched: Moment(0),
            size: None,
            adopted: false,
            released: false,
            input: Input { state: InputState::Open, accepted: self.accepted, written: self.accepted - self.input.len() as u64 },
            closing: false,
            queued: self.input.clone(),
            queued_if_idle: 0,
            output_base: self.base,
            told: 0,
            output: self.output.clone(),
            errors_base: 0,
            errors: vec![],
        };
        State {
            instance: Instance([1; 16]),
            mark: vec![],
            keeps_sessions: true,
            run_dir: "/r".into(),
            data_dir: "/d".into(),
            socket: "/r/s".into(),
            successor: None,
            watch: Watch::default(),
            children: vec![child],
        }
    }

    /// True: this holder was replaced.
    fn turn(&mut self, io: &mut Io) -> bool {
        while let Accept::Link(new) = io.accept() {
            if let Some((old, _)) = self.link.replace((new, incoming())) {
                io.close_link(old);
            }
            (self.out, self.lock_at) = (vec![], None);
        }
        let Some((link, mut came)) = self.link.take() else { return false };
        loop {
            let mut along = vec![];
            let Read::Bytes(count) = io.read_link(link, came.room(), &mut along) else { break };
            came.came(count, along).unwrap();
            let Some(m) = next(&mut came) else { continue };
            // a descriptor that nobody asked for is closed, and the link with it
            let Ok(frame) = Frame::parse(m.bytes, m.descriptor.is_some()) else {
                io.close_link(link);
                return false;
            };
            match ToHolder::read(&frame) {
                Ok(said) => {
                    if self.hear(said, m.descriptor, io) {
                        return true;
                    }
                }
                Err(Fault(code, text)) => ToCore::Refused { key: None, code, wire: 1, text }.put(&mut self.out).unwrap(),
            }
        }
        if let Some(key) = self.agent {
            self.serve(key, io);
        }
        self.link = Some((link, came));
        loop {
            let written = match self.lock_at {
                Some(0) => io.write_link_with_lock(link, &self.out),
                at => io.write_link(link, &self.out[..at.unwrap_or(self.out.len())]),
            };
            let Write::Took(n @ 1..) = written else { break };
            self.out.drain(..n);
            self.lock_at = self.lock_at.and_then(|at| at.checked_sub(n));
        }
        false
    }

    fn hear(&mut self, said: ToHolder<'_>, descriptor: Option<Io::Descriptor>, io: &mut Io) -> bool {
        match said {
            ToHolder::Hello { wire, .. } => {
                ToCore::Welcome { wire: wire.shared(WIRE).unwrap(), instance: Instance([1; 16]), mark: b"" }.put(&mut self.out).unwrap();
                if io.has_lock() {
                    self.lock_at = Some(self.out.len());
                    ToCore::LockHeld.put(&mut self.out).unwrap();
                }
            }
            ToHolder::Spawn { key, launch } => {
                io.start(key, &launch);
                self.agent = Some(key);
            }
            ToHolder::Input { piece, .. } => {
                let skip = (self.accepted - piece.offset) as usize;
                self.input.extend(&piece.bytes[skip.min(piece.bytes.len())..]);
                self.accepted = self.accepted.max(piece.offset + piece.bytes.len() as u64);
            }
            ToHolder::Confirm { offset, .. } => {
                self.output.drain(..(offset - self.base) as usize);
                (self.base, self.sent) = (offset, offset);
            }
            ToHolder::KeepLock => assert!(io.keep_lock(descriptor.expect("it was read, so the lock is there"))),
            ToHolder::Front { key, ask } => ToCore::FrontIs { key, ask, front: io.front(key, self.program.unwrap()) }.put(&mut self.out).unwrap(),
            ToHolder::Ping { ask } => ToCore::Pong { ask }.put(&mut self.out).unwrap(),
            ToHolder::Upgrade { wire, program } => match io.upgrade(program, wire, &self.state()) {
                Upgraded::Replaced => return true,
                Upgraded::Refused(Fault(code, text)) => ToCore::Refused { key: None, code, wire: WIRE.newest, text }.put(&mut self.out).unwrap(),
            },
            ToHolder::Release { key } => assert!(io.signal(key, 9, Whom::Group)),
            other => panic!("{other:?}"),
        }
        false
    }

    fn serve(&mut self, key: ChildKey, io: &mut Io) {
        if self.program.is_none() {
            let Started::Running(program) = io.started(key) else { return };
            self.program = Some(program);
        }
        while let Write::Took(n @ 1..) = io.write_input(key, &self.input) {
            self.input.drain(..n);
        }
        let mut bytes = [0; 64];
        while let Read::Bytes(count) = io.read_output(key, &mut bytes) {
            self.output.extend(&bytes[..count]);
        }
        let new = &self.output[(self.sent - self.base) as usize..];
        if !new.is_empty() {
            ToCore::Output { key, piece: Piece { offset: self.sent, bytes: new } }.put(&mut self.out).unwrap();
            self.sent += new.len() as u64;
        }
    }
}

fn incoming<D>() -> Incoming<D> {
    Incoming::new(HEADER_BYTES, 1000)
}
fn next<D>(incoming: &mut Incoming<D>) -> Option<Message<'_, D>> {
    incoming.next(|header| measure(header).map_err(|_| Unreadable::TooLong)).unwrap()
}

/// What a core reads of a link: the messages in words, the output apart, and the number of the lock that came.
fn heard(world: &Scripted, link: u64) -> (Vec<(u64, u8)>, Vec<String>) {
    let (mut output, mut others) = (vec![], vec![]);
    let mut came = incoming();
    for (byte, descriptor) in &world.links[&LinkId(link)].got {
        came.room()[0] = *byte;
        came.came(1, descriptor.iter().cloned().collect()).unwrap();
        let Some(m) = next(&mut came) else { continue };
        match ToCore::read(&Frame::parse(m.bytes, m.descriptor.is_some()).unwrap()).unwrap() {
            ToCore::Output { piece, .. } => output.extend((piece.offset..).zip(piece.bytes.iter().copied())),
            ToCore::Welcome { wire, .. } => others.push(format!("welcome {wire}")),
            ToCore::FrontIs { ask, front, .. } => others.push(format!("front {ask} {}", front.same_program)),
            ToCore::Refused { code, .. } => others.push(format!("{code:?}")),
            ToCore::LockHeld => others.push(format!("lock {}", m.descriptor.unwrap())),
            other => others.push(format!("{other:?}")),
        }
    }
    (output, others)
}

fn life(chunk: usize) -> String {
    let mut world = Scripted::new(chunk);
    let mut holder = Loop::new();
    let key = ChildKey::new(9).unwrap();
    let say = |world: &mut Scripted, link: u64, said: &[ToHolder<'_>]| said.iter().for_each(|m| world.say(link, m, (*m == ToHolder::KeepLock).then_some(70), 0));
    let run = |world: &mut Scripted, holder: &mut Loop<Scripted>| {
        for _ in 0..5 {
            if holder.turn(world) {
                let (state, descriptors) = world.left.take().unwrap();
                *holder = Loop::from(State::read(&state, descriptors).unwrap().0);
            }
            world.now = world.now.after(Duration::from_secs(3600)); // an hour costs nothing here
        }
    };
    let launch = Launch { argv: vec!["/bin/agent".into()], env: vec![], cwd: String::new(), label: String::new(), role: Role::Stdio, confinement: Confinement };
    let input = |offset, bytes| ToHolder::Input { key, piece: Piece { offset, bytes } };
    let hello = || ToHolder::Hello { wire: WIRE, secret: None };

    world.connect(1);
    say(&mut world, 1, &[hello(), ToHolder::Spawn { key, launch }, input(0, b"one ")]);
    run(&mut world, &mut holder);
    world.agents.get_mut(&key).unwrap().output.extend(b"hello world");
    run(&mut world, &mut holder);
    // the core confirms a part, and dies in the middle of its next frame
    say(&mut world, 1, &[ToHolder::Confirm { key, offset: 6 }]);
    world.say(1, &input(4, b"two"), None, 2);
    world.links.get_mut(&LinkId(1)).unwrap().gone = true;
    run(&mut world, &mut holder);
    world.connect(2);
    say(&mut world, 2, &[hello()]);
    run(&mut world, &mut holder);
    assert!(!world.links[&LinkId(1)].open && world.links[&LinkId(2)].open, "one core at a time");
    say(&mut world, 2, &[ToHolder::KeepLock, ToHolder::Confirm { key, offset: 6 }, input(0, b"one two"), ToHolder::Front { key, ask: 1 }]);
    run(&mut world, &mut holder);
    // an upgrade that would leave the core with nobody to talk to, and one that happens
    say(&mut world, 2, &[ToHolder::Upgrade { wire: Versions { oldest: WIRE.newest + 1, newest: 9 }, program: "/older" }, ToHolder::Ping { ask: 2 }]);
    run(&mut world, &mut holder);
    assert!(world.links[&LinkId(2)].open, "the link goes on");
    say(&mut world, 2, &[ToHolder::Upgrade { wire: WIRE, program: "/newer" }]);
    run(&mut world, &mut holder);
    assert!(world.links.values().all(|l| !l.open), "all links end with the old holder");
    world.connect(3);
    say(&mut world, 3, &[hello(), ToHolder::Front { key, ask: 3 }]);
    run(&mut world, &mut holder);
    world.agents.get_mut(&key).unwrap().runs += 1; // an exec
    say(&mut world, 3, &[ToHolder::Front { key, ask: 4 }, ToHolder::Confirm { key, offset: 8 }, input(4, b"two three"), ToHolder::Release { key }]);
    run(&mut world, &mut holder);

    assert!(world.links[&LinkId(3)].open);
    assert_eq!(world.open(), [70], "the lock is held, through the upgrade too");
    assert_eq!(world.agents[&key].input, b"one two three", "each byte once");
    assert_eq!(world.agents[&key].signals, [9]);
    let words = |words: &[&str]| words.iter().map(|w| String::from(*w)).collect::<Vec<_>>();
    let from = |offset: u64, bytes: &[u8]| (offset..).zip(bytes.iter().copied()).collect::<Vec<_>>();
    assert_eq!(heard(&world, 2), (from(6, b"world"), words(&["welcome 1", "front 1 true", "Upgrade", "Pong { ask: 2 }"])), "from where the store was, and no further back");
    assert_eq!(heard(&world, 3), (from(8, b"rld"), words(&["welcome 1", "lock 70", "front 3 true", "front 4 false"])), "from the next holder");
    let mut story = String::new();
    write!(story, "{:?} {:?}", world.now, world.links.values().map(|l| &l.got).collect::<Vec<_>>()).unwrap();
    story
}

#[test]
fn a_script_is_a_whole_world() {
    for chunk in [1, 2, 7, 64, 4096] {
        // the same script, the same life, to the byte
        assert_eq!(life(chunk), life(chunk), "in pieces of {chunk}");
    }
}

/// Whose descriptor is whose, however the bytes come: each `KEEP_LOCK` keeps its own or is refused, never another's.
#[test]
fn a_lock_is_the_one_that_came_with_its_frame() {
    let key = ChildKey::new(9).unwrap();
    let (lock, input) = (ToHolder::KeepLock, ToHolder::Input { key, piece: Piece { offset: 0, bytes: b"text" } });
    // what is said, which lock is held then, how many were refused, and whether the link still stands
    type Story<'a> = (&'a [(&'a ToHolder<'a>, Option<u32>)], Option<u32>, usize, bool);
    let stories: [Story<'_>; 7] = [
        (&[(&lock, None), (&lock, Some(1))], Some(1), 1, true),
        (&[(&lock, Some(1)), (&lock, None)], Some(1), 1, true),
        (&[(&lock, Some(1)), (&lock, Some(2))], Some(2), 0, true),
        (&[(&lock, Some(1)), (&input, None), (&lock, Some(2))], Some(2), 0, true),
        (&[(&lock, None), (&input, None), (&lock, Some(1)), (&input, None)], Some(1), 1, true),
        // an INPUT has none. What follows it isn't read any more
        (&[(&input, Some(1)), (&lock, Some(2))], None, 0, false),
        (&[(&lock, Some(1)), (&input, Some(2))], Some(1), 0, false),
    ];
    for (said, held, refused, stands) in stories {
        for chunk in 1..200 {
            let (mut world, mut holder) = (Scripted::new(chunk), Loop::new());
            world.connect(1);
            for (m, descriptor) in said {
                world.say(1, m, *descriptor, 0);
            }
            holder.turn(&mut world);
            world.links.get_mut(&LinkId(1)).unwrap().sent.clear();
            assert_eq!(world.lock.as_deref(), held.as_ref(), "{said:?} in pieces of {chunk}");
            assert_eq!(world.open(), held.into_iter().collect::<Vec<_>>(), "nobody has another: {said:?} in pieces of {chunk}");
            assert_eq!(world.links[&LinkId(1)].open, stands, "{said:?} in pieces of {chunk}");
            assert_eq!(heard(&world, 1).1, vec!["Lock"; refused], "{said:?} in pieces of {chunk}");
        }
    }
}
