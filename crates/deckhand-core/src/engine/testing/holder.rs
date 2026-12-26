//! A session holder that does only what a test says. It speaks the real frames, and keeps a list of its own of what it was
//! asked, what it ran and what it forgot: that list judges the core. It knows nothing of the core but its frames.
//!
//! **What becomes of a program and that somebody hears of it are two things here,** as with a real one: `begins`, `breaks` and
//! `stops` are the first, and `says` is the second.

use std::collections::{BTreeMap, VecDeque};

use deckhand_holder_wire::{
    ChildKey, Instance,
    attach::Attached,
    frame::Frame,
    launch::{Kind, Launch, Role, Size},
    limits::{INPUT_HELD_MAX, WIRE},
    message::{Code, Piece, ToCore, ToHolder},
    record::{After, ChildRecord, HolderRecord, Input, InputState, Process, Program, Step},
};

use crate::engine::io::ProcessId;

/// What it was asked, in short.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Asked {
    Spawn(ChildKey),
    Release(ChildKey),
    /// Anything else, as it prints.
    Other(String),
}

#[derive(Debug)]
struct Child {
    launch: Launch,
    /// What it says of it.
    record: ChildRecord,
    /// How it is.
    is: Process,
    /// All that was typed for it, and accepted.
    typed: Vec<u8>,
    /// The sizes that it was given.
    sizes: Vec<Size>,
}
impl Child {
    fn new(launch: Launch) -> Self {
        let size = if let Role::Terminal(size) = launch.role { Some(size) } else { None };
        let state = if launch.kind() == Kind::Service { InputState::Broken } else { InputState::Open };
        let input = Input { state, accepted: 0, written: 0 };
        let record = ChildRecord { label: launch.label.clone(), process: Process::Starting, program: None, input, output_base: 0, age_ms: 0, size, adopted: false };
        Self { launch, record, is: Process::Starting, typed: vec![], sizes: vec![] }
    }
}
/// A program that it ran.
#[derive(Debug, Clone)]
pub struct Ran {
    pub key: ChildKey,
    pub program: Program,
    pub launch: Launch,
    /// It hasn't ended.
    pub runs: bool,
    /// The code with which it ended, if anybody could know it.
    pub code: Option<i32>,
}
impl Ran {
    pub fn id(&self) -> ProcessId {
        ProcessId { pid: self.program.pid.unsigned_abs(), started: self.program.born }
    }
}

#[derive(Debug)]
pub struct Scripted {
    instance: u8,
    pub linked: bool,
    /// A test says so: there is a link, and no room on it.
    pub full: bool,
    /// How much input it keeps for a program that doesn't read, if it isn't as much as we know of.
    pub input_held: Option<usize>,
    /// Whether its children go on without a core, as each core on this link has told it. That is read at once.
    pub keeps: Vec<bool>,
    /// What the core has told it, and it hasn't read.
    on_its_way: VecDeque<Vec<u8>>,
    children: BTreeMap<ChildKey, Child>,
    /// All that it was asked, in its order.
    pub asked: Vec<Asked>,
    /// Every program that it ever ran, and those of the holders before it.
    pub ran: Vec<Ran>,
    /// Whom it was asked to let go of. It knows nothing of them any more, and would start them again.
    pub forgot: Vec<ChildKey>,
}
impl Default for Scripted {
    fn default() -> Self {
        Self { instance: 1, linked: false, full: false, input_held: None, keeps: vec![], on_its_way: VecDeque::new(), children: BTreeMap::new(), asked: vec![], ran: vec![], forgot: vec![] }
    }
}

impl Scripted {
    // ---- the core's end of the link
    pub fn told(&mut self, frame: Vec<u8>) {
        if !self.linked {
            return;
        }
        match ToHolder::read(&Frame::parse(&frame, false).expect("a whole frame")) {
            Ok(ToHolder::Keep { sessions }) => self.keeps.push(sessions),
            _ => self.on_its_way.push_back(frame),
        }
    }
    pub fn has_room(&self) -> bool {
        self.linked && !self.full
    }

    // ---- the link
    /// What it hasn't read, in short.
    pub fn on_its_way(&self) -> Vec<Asked> {
        let short = |frame: &Vec<u8>| match ToHolder::read(&Frame::parse(frame, false).expect("a whole frame")).expect("one that it can read") {
            ToHolder::Spawn { key, .. } => Asked::Spawn(key),
            ToHolder::Release { key } => Asked::Release(key),
            other => Asked::Other(format!("{other:?}")),
        };
        self.on_its_way.iter().map(short).collect()
    }
    /// How many frames it hasn't read.
    pub fn unread(&self) -> usize {
        self.on_its_way.len()
    }
    /// The link goes. It still gets so many of the frames that it hasn't read.
    pub fn cut(&mut self, arrive: usize) {
        self.on_its_way.truncate(arrive);
        while self.reads().is_some() {}
        (self.linked, self.full) = (false, false);
    }
    /// A new link, and the list of all that it has.
    pub fn attaches(&mut self) -> Attached {
        assert!(!self.linked, "the older link ends first");
        (self.linked, self.keeps) = (true, vec![]);
        let holder = HolderRecord { pid: 2, revision: 1, after: After::Nothing, upgrade_failed: None, keeps_sessions: true };
        let children = self.children.iter().map(|(key, child)| (*key, child.launch.kind(), child.record.clone())).collect();
        Attached { wire: WIRE.newest, instance: self.instance(), mark: vec![], holder, children, lock: false }
    }
    pub fn instance(&self) -> Instance {
        Instance([self.instance; 16])
    }
    /// It ends, and the next one is another. Its terminals hang up. Whatever has none goes on, and is nobody's child.
    pub fn dies(&mut self) {
        self.cut(0);
        self.ran.iter_mut().filter(|it| matches!(it.launch.role, Role::Terminal(_))).for_each(|it| it.runs = false);
        self.children.clear();
        self.instance += 1;
    }
    /// The machine goes down, and every program with it.
    pub fn loses_power(&mut self) {
        self.dies();
        self.ran.iter_mut().for_each(|it| it.runs = false);
    }

    // ---- the system
    /// Whether it is there, and is the same one.
    pub fn is_there(&self, program: ProcessId) -> bool {
        self.ran.iter().any(|it| it.runs && it.id() == program)
    }
    /// Somebody else than the holder kills it.
    pub fn is_killed(&mut self, program: ProcessId) {
        let Some(it) = self.ran.iter_mut().find(|it| it.runs && it.id() == program) else { return };
        it.runs = false;
        if let Some(child) = self.children.get_mut(&it.key) {
            child.is = Process::Ended { code: None, signal: Some(9), out_end: 0 };
        }
    }

    // ---- what it does
    /// Reads one frame and does it, as the real one does. The frames that it answers. `None`: there was nothing to read.
    pub fn reads(&mut self) -> Option<Vec<Vec<u8>>> {
        let frame = self.on_its_way.pop_front()?;
        let said = ToHolder::read(&Frame::parse(&frame, false).expect("a whole frame")).expect("one that it can read");
        Some(match said {
            ToHolder::Spawn { key, launch } => {
                self.asked.push(Asked::Spawn(key));
                // (the key of one that is there starts nothing)
                self.children.entry(key).or_insert_with(|| Child::new(launch));
                vec![self.says(key)]
            }
            ToHolder::Release { key } => {
                self.asked.push(Asked::Release(key));
                if self.children.remove(&key).is_none() {
                    return Some(vec![refused(key, Code::NoChild)]);
                }
                self.forgot.push(key);
                self.ran.iter_mut().filter(|it| it.key == key).for_each(|it| it.runs = false);
                vec![]
            }
            ToHolder::Input { key, piece: Piece { offset, bytes } } => {
                self.asked.push(Asked::Other(format!("Input {{ {} bytes from {offset} on }}", bytes.len())));
                let Some(child) = self.children.get_mut(&key) else { return Some(vec![refused(key, Code::NoChild)]) };
                let Input { state, accepted, written } = &mut child.record.input;
                let new = bytes.get(accepted.saturating_sub(offset) as usize..).unwrap_or_default();
                if *state != InputState::Open || new.is_empty() {
                    vec![]
                } else if offset > *accepted {
                    vec![refused(key, Code::Gap)]
                } else if (*accepted - *written) as usize + new.len() > self.input_held.unwrap_or(INPUT_HELD_MAX) {
                    vec![refused(key, Code::InputFull)]
                } else {
                    child.typed.extend_from_slice(new);
                    *accepted += new.len() as u64;
                    vec![]
                }
            }
            other => {
                if let ToHolder::Resize { key, size } = &other
                    && let Some(child) = self.children.get_mut(key)
                {
                    child.sizes.push(*size);
                    child.record.size = Some(*size);
                }
                self.asked.push(Asked::Other(format!("{other:?}")));
                vec![]
            }
        })
    }
    /// Its program reads so much more of what was typed for it.
    pub fn reads_input(&mut self, key: ChildKey, most: usize) -> Vec<Vec<u8>> {
        let Input { accepted, written, .. } = &mut self.children.get_mut(&key).expect("it is there").record.input;
        let count = (*accepted - *written).min(most as u64);
        *written += count;
        if count > 0 { vec![self.says(key)] } else { vec![] }
    }
    /// All that was typed for it, and all sizes that it was given.
    pub fn got(&self, key: ChildKey) -> (&[u8], &[Size]) {
        let child = &self.children[&key];
        (&child.typed, &child.sizes)
    }
    pub fn reads_all(&mut self) -> Vec<Vec<u8>> {
        std::iter::from_fn(|| self.reads()).flatten().collect()
    }
    /// Whose start hasn't settled.
    pub fn starting(&self) -> Vec<ChildKey> {
        self.with(|process| *process == Process::Starting)
    }
    /// As it was asked to start it.
    pub fn launch(&self, key: ChildKey) -> Launch {
        self.children[&key].launch.clone()
    }
    /// Those that are over, or never ran, and that it keeps.
    pub fn over(&self) -> Vec<ChildKey> {
        self.with(|process| matches!(process, Process::Ended { .. } | Process::Failed { .. }))
    }
    pub fn running(&self) -> Vec<ChildKey> {
        self.with(|process| *process == Process::Running)
    }
    fn with(&self, which: impl Fn(&Process) -> bool) -> Vec<ChildKey> {
        self.children.iter().filter(|(_, child)| which(&child.is)).map(|(key, _)| *key).collect()
    }
    /// Of whom it hasn't said yet how they are.
    pub fn unsaid(&self) -> Vec<ChildKey> {
        self.children.iter().filter(|(_, child)| child.is != child.record.process).map(|(key, _)| *key).collect()
    }

    /// Its program runs now. It has the lowest number that is free, as if somebody had it before.
    pub fn begins(&mut self, key: ChildKey) {
        let child = self.children.get_mut(&key).expect("it was asked to");
        assert_eq!(child.is, Process::Starting);
        let is_free = |pid: &i32| !self.ran.iter().any(|it| it.runs && it.program.pid == *pid);
        let program = Program { pid: (1000..).find(is_free).expect("there are enough"), born: self.ran.len() as u64 + 1, file: None };
        child.is = Process::Running;
        self.ran.push(Ran { key, program, launch: child.launch.clone(), runs: true, code: None });
    }
    /// It is certain that its program never ran.
    pub fn breaks(&mut self, key: ChildKey, step: Step, errno: i32) {
        let child = self.children.get_mut(&key).expect("it was asked to");
        assert_eq!(child.is, Process::Starting);
        child.is = Process::Failed { step, errno };
    }
    /// Its program ends. Without a code nobody knows how.
    pub fn stops(&mut self, key: ChildKey, code: Option<i32>) {
        let child = self.children.get_mut(&key).expect("it is there");
        assert_eq!(child.is, Process::Running);
        child.is = Process::Ended { code, signal: None, out_end: 0 };
        self.ran.iter_mut().filter(|it| it.key == key).for_each(|it| (it.runs, it.code) = (false, code));
    }
    /// The same, as the core has it once it has heard it.
    pub fn record(&mut self, key: ChildKey) -> ChildRecord {
        self.says(key);
        self.children[&key].record.clone()
    }
    /// How it stands with this child: the core hears it, or it is in the next list.
    pub fn says(&mut self, key: ChildKey) -> Vec<u8> {
        let program = self.ran.iter().find(|it| it.key == key).map(|it| it.program);
        let Child { launch, record, is, .. } = self.children.get_mut(&key).expect("it is there");
        (record.process, record.program) = (is.clone(), program);
        if matches!(is, Process::Failed { .. } | Process::Ended { .. }) {
            record.input.state = InputState::Broken;
        }
        frame(&ToCore::Child { key, kind: launch.kind(), record: record.clone() })
    }
    // Both at once, for whoever looks at something else.
    pub fn starts(&mut self, key: ChildKey) -> Vec<u8> {
        self.begins(key);
        self.says(key)
    }
    pub fn fails(&mut self, key: ChildKey, step: Step, errno: i32) -> Vec<u8> {
        self.breaks(key, step, errno);
        self.says(key)
    }
    pub fn ends(&mut self, key: ChildKey, code: Option<i32>) -> Vec<u8> {
        self.stops(key, code);
        self.says(key)
    }
    /// Its program closes its input, and lives on.
    pub fn reads_no_more(&mut self, key: ChildKey) -> Vec<u8> {
        self.children.get_mut(&key).expect("it is there").record.input.state = InputState::Broken;
        self.says(key)
    }
    /// It doesn't start this one, and knows nothing of it.
    pub fn turns_away(&mut self, code: Code) -> Vec<u8> {
        let first = self.on_its_way.pop_front().expect("there is a frame");
        let Ok(ToHolder::Spawn { key, .. }) = ToHolder::read(&Frame::parse(&first, false).unwrap()) else { panic!("it isn't a start") };
        self.asked.push(Asked::Spawn(key));
        refused(key, code)
    }
}
/// Whom this frame has it start, and how.
pub fn starts(frame: &[u8]) -> Option<(ChildKey, Launch)> {
    match ToHolder::read(&Frame::parse(frame, false).ok()?).ok()? {
        ToHolder::Spawn { key, launch } => Some((key, launch)),
        _ => None,
    }
}
fn refused(key: ChildKey, code: Code) -> Vec<u8> {
    frame(&ToCore::Refused { key: Some(key), code, wire: WIRE.newest, text: "no" })
}
pub fn frame(said: &ToCore<'_>) -> Vec<u8> {
    let mut out = vec![];
    said.put(&mut out).expect("it fits");
    out
}
