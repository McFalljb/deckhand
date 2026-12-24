//! A session holder that does only what a test says. It speaks the real frames, and keeps a list of its own of what it was
//! asked, what it ran and what it forgot: that list judges the core. It knows nothing of the core but its frames.

use std::collections::{BTreeMap, VecDeque};

use deckhand_holder_wire::{
    ChildKey, Instance,
    attach::Attached,
    frame::Frame,
    launch::{Kind, Launch, Role},
    limits::WIRE,
    message::{Code, ToCore, ToHolder},
    record::{After, ChildRecord, HolderRecord, Input, InputState, Process, Program, Step},
};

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
    record: ChildRecord,
}
impl Child {
    fn new(launch: Launch) -> Self {
        let size = if let Role::Terminal(size) = launch.role { Some(size) } else { None };
        let state = if launch.kind() == Kind::Service { InputState::Broken } else { InputState::Open };
        let input = Input { state, accepted: 0, written: 0 };
        let record = ChildRecord { label: launch.label.clone(), process: Process::Starting, program: None, input, output_base: 0, age_ms: 0, size, adopted: false };
        Self { launch, record }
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
}

#[derive(Debug)]
pub struct Scripted {
    instance: u8,
    pub linked: bool,
    /// A test says so: there is a link, and no room on it.
    pub full: bool,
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
        Self { instance: 1, linked: false, full: false, on_its_way: VecDeque::new(), children: BTreeMap::new(), asked: vec![], ran: vec![], forgot: vec![] }
    }
}

impl Scripted {
    // ---- the core's end of the link
    pub fn told(&mut self, frame: Vec<u8>) {
        if self.linked {
            self.on_its_way.push_back(frame);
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
        self.linked = true;
        let holder = HolderRecord { pid: 2, revision: 1, after: After::Nothing, upgrade_failed: None };
        let children = self.children.iter().map(|(key, child)| (*key, child.launch.kind(), child.record.clone())).collect();
        Attached { wire: WIRE.newest, instance: self.instance(), mark: vec![], holder, children, lock: false }
    }
    pub fn instance(&self) -> Instance {
        Instance([self.instance; 16])
    }
    /// It ends, and all that it had with it. The next one is another.
    pub fn dies(&mut self) {
        self.cut(0);
        self.ran.iter_mut().for_each(|it| it.runs = false);
        self.children.clear();
        self.instance += 1;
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
            other => {
                self.asked.push(Asked::Other(format!("{other:?}")));
                vec![]
            }
        })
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
        self.children.iter().filter(|(_, child)| which(&child.record.process)).map(|(key, _)| *key).collect()
    }
    /// Its program runs now. What it says of that.
    pub fn starts(&mut self, key: ChildKey) -> Vec<u8> {
        let pid = 1000 + self.ran.len() as i32;
        let program = Program { pid, born: 1, file: None };
        let child = self.children.get_mut(&key).expect("it was asked to");
        assert_eq!(child.record.process, Process::Starting);
        (child.record.process, child.record.program) = (Process::Running, Some(program));
        self.ran.push(Ran { key, program, launch: child.launch.clone(), runs: true });
        self.says(key)
    }
    /// It is certain that its program never ran.
    pub fn fails(&mut self, key: ChildKey, step: Step, errno: i32) -> Vec<u8> {
        let child = self.children.get_mut(&key).expect("it was asked to");
        assert_eq!(child.record.process, Process::Starting);
        (child.record.process, child.record.input.state) = (Process::Failed { step, errno }, InputState::Broken);
        self.says(key)
    }
    /// Its program ends. Without a code nobody knows how.
    pub fn ends(&mut self, key: ChildKey, code: Option<i32>) -> Vec<u8> {
        let child = self.children.get_mut(&key).expect("it is there");
        assert_eq!(child.record.process, Process::Running);
        (child.record.process, child.record.input.state) = (Process::Ended { code, signal: None, out_end: 0 }, InputState::Broken);
        self.ran.iter_mut().filter(|it| it.key == key).for_each(|it| it.runs = false);
        self.says(key)
    }
    /// How it stands with this child.
    fn says(&self, key: ChildKey) -> Vec<u8> {
        let Child { launch, record } = &self.children[&key];
        frame(&ToCore::Child { key, kind: launch.kind(), record: record.clone() })
    }
    /// It doesn't start this one, and knows nothing of it.
    pub fn turns_away(&mut self, code: Code) -> Vec<u8> {
        let first = self.on_its_way.pop_front().expect("there is a frame");
        let Ok(ToHolder::Spawn { key, .. }) = ToHolder::read(&Frame::parse(&first, false).unwrap()) else { panic!("it isn't a start") };
        self.asked.push(Asked::Spawn(key));
        refused(key, code)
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
