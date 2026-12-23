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
use deckhand_holder_wire::limits::WIRE;
use deckhand_holder_wire::message::*;
use deckhand_holder_wire::record::*;
use deckhand_holder_wire::state::{Child, Owner, State, Watch};
use deckhand_holder_wire::{ChildKey, Instance, Moment, Versions};
use deckhand_os::framed::{Framed, Incoming, TooLong};

#[derive(Default)]
struct Link {
    /// Each byte with the descriptor that was sent with it.
    sent: VecDeque<(u8, Option<Rc<()>>)>,
    got: Vec<u8>,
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
    lock: Option<Rc<()>>,
    /// Every descriptor that was ever sent.
    sent: Vec<Weak<()>>,
    /// What the holder that was replaced left to the next one.
    left: Option<(Vec<u8>, usize)>,
    log: String,
}

impl Scripted {
    fn open(&self) -> usize {
        self.sent.iter().filter(|d| d.strong_count() > 0).count()
    }
}

impl Clock for Scripted {
    fn now(&self) -> Moment {
        self.now
    }
}

impl Links for Scripted {
    type Descriptor = Rc<()>;
    fn accept(&mut self) -> Accept {
        self.knock.pop_front().map_or(Accept::Nobody, Accept::Link)
    }
    fn read_link(&mut self, link: LinkId, into: &mut [u8], along: &mut Vec<Rc<()>>) -> Read {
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
        link.got.extend(&bytes[..n]);
        Write::Took(n)
    }
    fn close_link(&mut self, link: LinkId) {
        self.links.get_mut(&link).unwrap().open = false;
    }
    fn is_window(&mut self, _: LinkId) -> bool {
        false
    }
    fn keep_lock(&mut self, lock: Rc<()>) {
        self.lock = Some(lock);
    }
    fn has_lock(&self) -> bool {
        self.lock.is_some()
    }
    fn write_link_with_lock(&mut self, link: LinkId, bytes: &[u8]) -> Write {
        self.write_link(link, bytes)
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
    fn signal(&mut self, key: ChildKey, signal: u8, _: Whom) {
        self.agents.get_mut(&key).unwrap().signals.push(signal);
    }
    fn ended(&mut self, key: ChildKey) -> Option<Exit> {
        self.agents[&key].exit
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
        let mut owners = vec![Owner::Listener, Owner::Lock];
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
}

impl<Io: HolderIo> Loop<Io> {
    fn new() -> Self {
        Self { link: None, agent: None, program: None, input: vec![], accepted: 0, base: 0, output: vec![], sent: 0, out: vec![] }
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
            output: self.output.clone(),
            errors_base: 0,
            errors: vec![],
        };
        State { instance: Instance([1; 16]), mark: vec![], run_dir: "/r".into(), data_dir: "/d".into(), socket: "/r/s".into(), successor: None, watch: Watch::default(), children: vec![child] }
    }

    /// True: this holder was replaced.
    fn turn(&mut self, io: &mut Io) -> bool {
        while let Accept::Link(new) = io.accept() {
            if let Some((old, _)) = self.link.replace((new, Incoming::new(1000))) {
                io.close_link(old);
            }
            self.out.clear();
        }
        let Some((link, mut came)) = self.link.take() else { return false };
        loop {
            let mut along = vec![];
            let Read::Bytes(count) = io.read_link(link, came.room(), &mut along) else { break };
            came.came(count, along);
            while let Some(whole) = came.next(|b| measure(b).map_err(|_| TooLong)).unwrap().map(<[u8]>::to_vec) {
                if self.hear(ToHolder::read(&Frame::parse(&whole).unwrap()).unwrap(), &mut came, io) {
                    return true;
                }
            }
        }
        if let Some(key) = self.agent {
            self.serve(key, io);
        }
        self.link = Some((link, came));
        while let Write::Took(n @ 1..) = io.write_link(link, &self.out) {
            self.out.drain(..n);
        }
        false
    }

    fn hear(&mut self, said: ToHolder<'_>, came: &mut Incoming<Io::Descriptor>, io: &mut Io) -> bool {
        match said {
            ToHolder::Hello { wire, .. } => {
                ToCore::Welcome { wire: wire.shared(WIRE).unwrap(), instance: Instance([1; 16]), mark: b"" }.put(&mut self.out).unwrap();
                if io.has_lock() {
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
            ToHolder::KeepLock => io.keep_lock(came.claim().pop().expect("a lock came with it")),
            ToHolder::Front { key, ask } => ToCore::FrontIs { key, ask, front: io.front(key, self.program.unwrap()) }.put(&mut self.out).unwrap(),
            ToHolder::Ping { ask } => ToCore::Pong { ask }.put(&mut self.out).unwrap(),
            ToHolder::Upgrade { wire, program } => match io.upgrade(program, wire, &self.state()) {
                Upgraded::Replaced => return true,
                Upgraded::Refused(Fault(code, text)) => ToCore::Refused { key: None, code, wire: WIRE.newest, text }.put(&mut self.out).unwrap(),
            },
            ToHolder::Release { key } => io.signal(key, 9, Whom::Group),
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

fn life(chunk: usize) -> String {
    let mut world = Scripted { now: Moment(0), chunk, knock: VecDeque::new(), links: BTreeMap::new(), agents: BTreeMap::new(), lock: None, sent: vec![], left: None, log: String::new() };
    let mut holder = Loop::new();
    let key = ChildKey::new(9).unwrap();
    // each message with a descriptor of its own, whether it is for one or not
    let say = |world: &mut Scripted, link: u64, said: &[ToHolder<'_>], cut: usize| {
        for m in said {
            let (mut bytes, descriptor) = (vec![], Rc::new(()));
            m.put(&mut bytes).unwrap();
            bytes.truncate(bytes.len() - cut);
            world.sent.push(Rc::downgrade(&descriptor));
            let mut along = Some(descriptor);
            world.links.get_mut(&LinkId(link)).unwrap().sent.extend(bytes.into_iter().map(|b| (b, along.take())));
        }
    };
    let connect = |world: &mut Scripted, link: u64| {
        world.links.insert(LinkId(link), Link { open: true, ..Default::default() });
        world.knock.push_back(LinkId(link));
    };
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

    connect(&mut world, 1);
    say(&mut world, 1, &[hello(), ToHolder::Spawn { key, launch }, input(0, b"one ")], 0);
    run(&mut world, &mut holder);
    world.agents.get_mut(&key).unwrap().output.extend(b"hello world");
    run(&mut world, &mut holder);
    // the core confirms a part, and dies in the middle of its next frame
    say(&mut world, 1, &[ToHolder::Confirm { key, offset: 6 }], 0);
    say(&mut world, 1, &[input(4, b"two")], 2);
    world.links.get_mut(&LinkId(1)).unwrap().gone = true;
    run(&mut world, &mut holder);
    connect(&mut world, 2);
    say(&mut world, 2, &[hello()], 0);
    run(&mut world, &mut holder);
    assert_eq!(world.open(), 0, "what no message wanted is closed, and what a cut one had");
    say(&mut world, 2, &[ToHolder::KeepLock, ToHolder::Confirm { key, offset: 6 }, input(0, b"one two"), ToHolder::Front { key, ask: 1 }], 0);
    run(&mut world, &mut holder);
    // an upgrade that would leave the core with nobody to talk to, and one that happens
    say(&mut world, 2, &[ToHolder::Upgrade { wire: Versions { oldest: WIRE.newest + 1, newest: 9 }, program: "/older" }, ToHolder::Ping { ask: 2 }], 0);
    run(&mut world, &mut holder);
    assert!(world.links[&LinkId(2)].open, "the link goes on");
    say(&mut world, 2, &[ToHolder::Upgrade { wire: WIRE, program: "/newer" }], 0);
    run(&mut world, &mut holder);
    assert!(world.links.values().all(|l| !l.open), "all links end with the old holder");
    connect(&mut world, 3);
    say(&mut world, 3, &[hello(), ToHolder::Front { key, ask: 3 }], 0);
    run(&mut world, &mut holder);
    world.agents.get_mut(&key).unwrap().runs += 1; // an exec
    say(&mut world, 3, &[ToHolder::Front { key, ask: 4 }, ToHolder::Confirm { key, offset: 8 }, input(4, b"two three"), ToHolder::Release { key }], 0);
    run(&mut world, &mut holder);

    assert!(world.links[&LinkId(3)].open);
    assert_eq!((world.lock.is_some(), world.open()), (true, 1), "the lock is held, and nothing else");
    assert_eq!(world.agents[&key].input, b"one two three", "each byte once");
    assert_eq!(world.agents[&key].signals, [9]);
    let heard = |link: u64| {
        let (mut output, mut others) = (vec![], vec![]);
        let mut rest = &world.links[&LinkId(link)].got[..];
        while let Some(n) = measure(rest).unwrap() {
            match ToCore::read(&Frame::parse(&rest[..n]).unwrap()).unwrap() {
                ToCore::Output { piece, .. } => {
                    assert_eq!(piece.offset, if link == 2 { 6 } else { 8 } + output.len() as u64);
                    output.extend(piece.bytes);
                }
                ToCore::Welcome { wire, .. } => others.push(format!("welcome {wire}")),
                ToCore::FrontIs { ask, front, .. } => others.push(format!("front {ask} {}", front.same_program)),
                ToCore::Refused { code, .. } => others.push(format!("{code:?}")),
                other => others.push(format!("{other:?}")),
            }
            rest = &rest[n..];
        }
        (output, others)
    };
    assert_eq!(heard(2), (b"world".to_vec(), ["welcome 1", "front 1 true", "Upgrade", "Pong { ask: 2 }"].map(String::from).to_vec()), "from where the store was, and no further back");
    assert_eq!(heard(3), (b"rld".to_vec(), ["welcome 1", "LockHeld", "front 3 true", "front 4 false"].map(String::from).to_vec()), "from the next holder");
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

/// A lock over a real socket, its frame cut at every place: it is there when the frame is whole and can be judged.
#[test]
fn a_lock_waits_for_the_rest_of_its_frame() {
    let mut frame = vec![];
    ToHolder::KeepLock.put(&mut frame).unwrap();
    for cut in 1..frame.len() {
        let (core, holder) = deckhand_os::sock::pair().unwrap();
        let mut holder = Framed::new(holder, 1000, 0).unwrap();
        let (mut open, lock) = std::io::pipe().unwrap();
        let lock = std::os::fd::OwnedFd::from(lock);
        let next = |holder: &mut Framed| {
            holder.fill().unwrap();
            holder.next(|b| measure(b).map_err(|_| TooLong)).unwrap().map(|whole| ToHolder::read(&Frame::parse(whole).unwrap()) == Ok(ToHolder::KeepLock))
        };
        deckhand_os::sock::send(&core, &frame[..cut], &[std::os::fd::AsFd::as_fd(&lock)]).unwrap();
        drop(lock);
        assert_eq!(next(&mut holder), None);
        deckhand_os::sock::send(&core, &frame[cut..], &[]).unwrap();
        assert_eq!(next(&mut holder), Some(true));
        let kept = holder.claim();
        assert_eq!(kept.len(), 1, "cut at {cut}");
        // the end is seen only when the last one is closed
        drop(kept);
        assert_eq!(std::io::Read::read(&mut open, &mut [0]).unwrap(), 0);
    }
}
