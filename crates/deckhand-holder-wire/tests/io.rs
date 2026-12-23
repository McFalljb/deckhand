//! The traits the holder is written against can be the whole world: this one has no thread, no descriptor, no process
//! and no clock that runs. A small loop with the shape of the holder's goes through a life on it: a core attaches,
//! starts an agent, gives it input, dies half-way through a frame, and the next core gets the rest.

use std::collections::{BTreeMap, VecDeque};
use std::fmt::Write as _;
use std::time::Duration;

use deckhand_holder_wire::frame::{Frame, measure};
use deckhand_holder_wire::io::*;
use deckhand_holder_wire::launch::{Confinement, Launch, Role, Size};
use deckhand_holder_wire::message::*;
use deckhand_holder_wire::record::*;
use deckhand_holder_wire::state::State;
use deckhand_holder_wire::{ChildKey, Instance, Moment};

#[derive(Default)]
struct Link {
    sent: VecDeque<u8>,
    got: Vec<u8>,
    gone: bool,
    open: bool,
}

#[derive(Default)]
struct Agent {
    /// Turns until its program runs.
    starts_in: u32,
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
    lock: bool,
    log: String,
}

impl Clock for Scripted {
    fn now(&self) -> Moment {
        self.now
    }
}

impl Links for Scripted {
    fn accept(&mut self) -> Accept {
        self.knock.pop_front().map_or(Accept::Nobody, Accept::Link)
    }
    fn read_link(&mut self, link: LinkId, into: &mut [u8]) -> Read {
        let link = self.links.get_mut(&link).unwrap();
        take(&mut link.sent, self.chunk, link.gone, into)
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
    fn keep_lock(&mut self, _: LinkId) -> bool {
        std::mem::replace(&mut self.lock, true)
    }
    fn has_lock(&self) -> bool {
        self.lock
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
            Read::Bytes { count, lock: false }
        }
    }
}

impl Children for Scripted {
    fn start(&mut self, key: ChildKey, launch: &Launch) {
        assert_eq!(launch.argv, ["/bin/agent"]);
        self.agents.insert(key, Agent { starts_in: 2, ..Default::default() });
    }
    fn started(&mut self, key: ChildKey) -> Started {
        let agent = self.agents.get_mut(&key).unwrap();
        agent.starts_in = agent.starts_in.saturating_sub(1);
        if agent.starts_in > 0 { Started::Waiting } else { Started::Running(Program { pid: 100, born: 1 }) }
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
    fn front(&mut self, _: ChildKey) -> Front {
        Front { group: 0, own: false, same_program: false, line_editing: false }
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
    fn upgrade(&mut self, _: &str, _: u32, _: &State) -> Fault {
        Fault(Code::Upgrade, "not in this script")
    }
    fn log(&mut self, line: std::fmt::Arguments<'_>) {
        writeln!(self.log, "{line}").unwrap();
    }
}

/// Far less than the holder: one link, one agent, and no limits. Only the shape is the same.
#[derive(Default)]
struct Loop {
    link: Option<(LinkId, Vec<u8>)>,
    agent: Option<ChildKey>,
    running: bool,
    input: Vec<u8>,
    accepted: u64,
    base: u64,
    output: Vec<u8>,
    sent: u64,
    out: Vec<u8>,
}

impl Loop {
    fn turn(&mut self, io: &mut impl HolderIo) {
        while let Accept::Link(new) = io.accept() {
            if let Some((old, _)) = self.link.replace((new, vec![])) {
                io.close_link(old);
            }
            self.out.clear();
        }
        let Some((link, mut came)) = self.link.take() else { return };
        let mut bytes = [0; 64];
        while let Read::Bytes { count, .. } = io.read_link(link, &mut bytes) {
            came.extend(&bytes[..count]);
        }
        while let Some(n) = measure(&came).unwrap().filter(|n| *n <= came.len()) {
            let whole: Vec<_> = came.drain(..n).collect();
            self.hear(ToHolder::read(&Frame::parse(&whole).unwrap()).unwrap(), io);
        }
        self.link = Some((link, came));
        if let Some(key) = self.agent {
            self.serve(key, io);
        }
        while let Write::Took(n @ 1..) = io.write_link(link, &self.out) {
            self.out.drain(..n);
        }
    }

    fn hear(&mut self, said: ToHolder<'_>, io: &mut impl HolderIo) {
        match said {
            ToHolder::Hello { wire, .. } => ToCore::Welcome { wire, instance: Instance([1; 16]), mark: b"" }.put(&mut self.out).unwrap(),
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
            ToHolder::Release { key } => io.signal(key, 9, Whom::Group),
            other => panic!("{other:?}"),
        }
    }

    fn serve(&mut self, key: ChildKey, io: &mut impl HolderIo) {
        self.running |= matches!(io.started(key), Started::Running(_));
        if !self.running {
            return;
        }
        while let Write::Took(n @ 1..) = io.write_input(key, &self.input) {
            self.input.drain(..n);
        }
        let mut bytes = [0; 64];
        while let Read::Bytes { count, .. } = io.read_output(key, &mut bytes) {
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
    let mut world = Scripted { now: Moment(0), chunk, knock: VecDeque::new(), links: BTreeMap::new(), agents: BTreeMap::new(), lock: false, log: String::new() };
    let mut holder = Loop::default();
    let key = ChildKey::new(9).unwrap();
    let say = |world: &mut Scripted, link: u64, said: &[ToHolder<'_>], cut: usize| {
        let mut bytes = vec![];
        said.iter().for_each(|m| m.put(&mut bytes).unwrap());
        world.links.get_mut(&LinkId(link)).unwrap().sent.extend(&bytes[..bytes.len() - cut]);
    };
    let connect = |world: &mut Scripted, link: u64| {
        world.links.insert(LinkId(link), Link { open: true, ..Default::default() });
        world.knock.push_back(LinkId(link));
    };
    let run = |world: &mut Scripted, holder: &mut Loop| {
        for _ in 0..5 {
            holder.turn(world);
            world.now = world.now.after(Duration::from_secs(3600)); // an hour costs nothing here
        }
    };
    let launch = Launch { argv: vec!["/bin/agent".into()], env: vec![], cwd: String::new(), label: String::new(), role: Role::Stdio, confinement: Confinement };
    let input = |offset, bytes| ToHolder::Input { key, piece: Piece { offset, bytes } };

    connect(&mut world, 1);
    say(&mut world, 1, &[ToHolder::Hello { wire: 1, secret: None }, ToHolder::Spawn { key, launch }, input(0, b"one ")], 0);
    run(&mut world, &mut holder);
    world.agents.get_mut(&key).unwrap().output.extend(b"hello world");
    run(&mut world, &mut holder);
    // the core confirms a part, and dies in the middle of its next frame
    say(&mut world, 1, &[ToHolder::Confirm { key, offset: 6 }, input(4, b"two")], 2);
    world.links.get_mut(&LinkId(1)).unwrap().gone = true;
    run(&mut world, &mut holder);
    connect(&mut world, 2);
    say(&mut world, 2, &[ToHolder::Hello { wire: 1, secret: None }, ToHolder::Confirm { key, offset: 6 }, input(0, b"one two")], 0);
    run(&mut world, &mut holder);
    say(&mut world, 2, &[ToHolder::Release { key }], 0);
    run(&mut world, &mut holder);

    assert!(!world.links[&LinkId(1)].open && world.links[&LinkId(2)].open);
    assert_eq!(world.agents[&key].input, b"one two", "each byte once");
    assert_eq!(world.agents[&key].signals, [9]);
    let mut told: Vec<u8> = vec![];
    let mut rest = &world.links[&LinkId(2)].got[..];
    while let Some(n) = measure(rest).unwrap() {
        if let ToCore::Output { piece, .. } = ToCore::read(&Frame::parse(&rest[..n]).unwrap()).unwrap() {
            assert_eq!(piece.offset, 6 + told.len() as u64);
            told.extend(piece.bytes);
        }
        rest = &rest[n..];
    }
    assert_eq!(told, b"world", "from where the store was, and no further back");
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
