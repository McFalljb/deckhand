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
    limits::{INPUT_HELD_MAX, OUTPUT_HELD_MAX, WIRE},
    message::{Code, InputResult, Needs, Piece, ToCore, ToHolder},
    record::{After, ChildRecord, Front, HolderRecord, Input, InputState, Process, Program, Step},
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
    /// When it was asked to start it.
    since: u64,
    /// What it says of it.
    record: ChildRecord,
    /// How it is.
    is: Process,
    /// All that was typed for it, and accepted.
    typed: Vec<u8>,
    /// The sizes that it was given.
    sizes: Vec<Size>,
    /// All that it printed. The holder has it from `record.output_base` on.
    printed: Vec<u8>,
    /// How much of that the core there was sent. `None`: it hasn't said yet from where on it wants it.
    sent: Option<u64>,
    /// Foreground process/termios state reported by `ToHolder::Front` and checked by `ToHolder::InputIfIdle`.
    front: Front,
}
impl Child {
    fn new(launch: Launch, since: u64) -> Self {
        let size = if let Role::Terminal(size) = launch.role { Some(size) } else { None };
        let state = if launch.kind() == Kind::Service { InputState::Broken } else { InputState::Open };
        let input = Input { state, accepted: 0, written: 0 };
        let record = ChildRecord { label: launch.label.clone(), process: Process::Starting, program: None, input, output_base: 0, told: 0, errors_end: 0, age_ms: 0, size, adopted: false };
        let front = Front { group: 1, own: true, same_program: true, line_editing: false };
        Self { launch, since, record, is: Process::Starting, typed: vec![], sizes: vec![], printed: vec![], sent: None, front }
    }
    /// The oldest goes that there is no room for. What the core there wasn't sent stays: the program would wait.
    fn keeps(&mut self, most: usize) {
        let end = self.printed.len() as u64;
        let first = end.saturating_sub(most as u64).min(self.sent.unwrap_or(end));
        self.record.output_base = self.record.output_base.max(first);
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
    pub revision: u32,
    pub linked: bool,
    /// The time of the world, in ms.
    pub now: u64,
    /// A test says so: there is a link, and no room on it.
    pub full: bool,
    /// How much input it keeps for a program that doesn't read, if it isn't as much as we know of.
    pub input_held: Option<usize>,
    /// The same for output, for each program.
    pub output_held: Option<usize>,
    /// Whether its children go on without a core, as each core on this link has told it. That is read at once.
    pub keeps: Vec<bool>,
    /// What the core has told it, and it hasn't read.
    on_its_way: VecDeque<Vec<u8>>,
    /// The same, of how far the core has whose output. (Apart from the rest: nothing else that it is told has to do with it.)
    pub confirms: Vec<(ChildKey, u64)>,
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
        Self {
            instance: 1,
            revision: deckhand_holder_wire::launch::SERVICE_LOG_WRITER_REVISION,
            linked: false,
            now: 0,
            full: false,
            input_held: None,
            output_held: None,
            keeps: vec![],
            on_its_way: VecDeque::new(),
            confirms: vec![],
            children: BTreeMap::new(),
            asked: vec![],
            ran: vec![],
            forgot: vec![],
        }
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
            Ok(ToHolder::Confirm { key, offset }) => self.confirms.push((key, offset)),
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
        self.confirms.clear();
        (self.linked, self.full) = (false, false);
        for child in self.children.values_mut() {
            child.sent = None;
            child.keeps(self.output_held.unwrap_or(OUTPUT_HELD_MAX));
        }
    }
    /// A new link, and the list of all that it has.
    pub fn attaches(&mut self) -> Attached {
        assert!(!self.linked, "the older link ends first");
        (self.linked, self.keeps) = (true, vec![]);
        let holder = HolderRecord { pid: 2, revision: self.revision, after: After::Nothing, upgrade_failed: None, keeps_sessions: true };
        let record = |child: &Child| ChildRecord { age_ms: self.now.saturating_sub(child.since), ..child.record.clone() };
        let children = self.children.iter().map(|(key, child)| (*key, child.launch.kind(), record(child))).collect();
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
            child.is = Process::Ended { code: None, signal: Some(9), out_end: child.printed.len() as u64 };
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
                // (and the core there is sent what it prints from the first byte on)
                let now = self.now;
                self.children.entry(key).or_insert_with(|| Child { sent: Some(0), ..Child::new(launch, now) });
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
            ToHolder::Front { key, ask } => {
                self.asked.push(Asked::Other(format!("Front {{ key: {key:?}, ask: {ask} }}")));
                let front = self.children.get(&key).filter(|c| c.launch.kind() == Kind::Terminal && c.is == Process::Running).map_or(Front::default(), |c| c.front);
                vec![self::frame(&ToCore::FrontIs { key, ask, front })]
            }
            ToHolder::InputIfIdle { key, ask, needs, text } => {
                self.asked.push(Asked::Other(format!("InputIfIdle {{ {} bytes }}", text.len())));
                let max_input = self.input_held.unwrap_or(INPUT_HELD_MAX);
                let result = match self.children.get_mut(&key) {
                    Some(child) if child.launch.kind() == Kind::Terminal && child.is == Process::Running && child.record.input.state == InputState::Open => {
                        let has_queued = child.record.input.accepted > child.record.input.written;
                        let busy = has_queued || text.len() > max_input || !child.front.own || (needs == Needs::LineEditing && !(child.front.same_program && child.front.line_editing));
                        if busy {
                            InputResult::Busy
                        } else {
                            child.typed.extend_from_slice(text);
                            InputResult::Written
                        }
                    }
                    _ => InputResult::Gone,
                };
                vec![self::frame(&ToCore::InputResult { key, ask, result })]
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
    /// Sets what `ToHolder::Front` reports and `ToHolder::InputIfIdle` checks for this child.
    pub fn set_front(&mut self, key: ChildKey, front: Front) {
        self.children.get_mut(&key).expect("it is there").front = front;
    }
    /// All that was typed for it, and all sizes that it was given.
    pub fn got(&self, key: ChildKey) -> (&[u8], &[Size]) {
        let child = &self.children[&key];
        (&child.typed, &child.sizes)
    }
    pub fn reads_all(&mut self) -> Vec<Vec<u8>> {
        let said: Vec<_> = std::iter::from_fn(|| self.reads()).flatten().collect();
        said.into_iter().chain(self.reads_confirms()).collect()
    }

    // ---- what its programs print
    pub fn prints(&mut self, key: ChildKey, bytes: &[u8]) {
        let most = self.output_held.unwrap_or(OUTPUT_HELD_MAX);
        let child = self.children.get_mut(&key).expect("it is there");
        child.printed.extend_from_slice(bytes);
        child.keeps(most);
    }
    /// It printed this, and a core that is gone by now was sent it.
    pub fn was_sent(&mut self, key: ChildKey, bytes: &[u8]) {
        self.prints(key, bytes);
        let child = self.children.get_mut(&key).expect("it is there");
        child.record.told = child.printed.len() as u64;
    }
    /// How far the core has the output, for all of whom it has said so. What is there from then on.
    pub fn reads_confirms(&mut self) -> Vec<Vec<u8>> {
        let mut said = vec![];
        for (key, offset) in std::mem::take(&mut self.confirms) {
            let Some(child) = self.children.get_mut(&key) else { continue };
            assert!(offset <= child.printed.len() as u64, "it can't have had that");
            if child.sent.is_none() {
                child.sent = Some(offset.max(child.record.output_base));
                said.extend(self.sends(key));
            }
        }
        said
    }
    /// All that the core there wasn't sent, in frames as the real one's.
    pub fn sends(&mut self, key: ChildKey) -> Vec<Vec<u8>> {
        let child = self.children.get_mut(&key).expect("it is there");
        let Some(from) = child.sent.filter(|_| self.linked) else { return vec![] };
        let end = child.printed.len() as u64;
        (child.sent, child.record.told) = (Some(end), child.record.told.max(end));
        let pieces = child.printed[from as usize..].chunks(16 << 10);
        pieces.scan(from, |offset, bytes| Some(frame(&ToCore::Output { key, piece: Piece { offset: std::mem::replace(offset, *offset + bytes.len() as u64), bytes } }))).collect()
    }
    /// Sends stderr bytes for a `Kind::Stdio` child as real `ToCore::Errors` frames.
    pub fn sends_err(&mut self, key: ChildKey, offset: u64, bytes: &[u8]) -> Vec<Vec<u8>> {
        if !self.linked {
            return vec![];
        }
        self.children.get_mut(&key).unwrap().record.errors_end = offset + bytes.len() as u64;
        bytes.chunks(16 << 10).scan(offset, |at, chunk| Some(frame(&ToCore::Errors { key, piece: Piece { offset: std::mem::replace(at, *at + chunk.len() as u64), bytes: chunk } }))).collect()
    }
    /// Who has printed something that the core there waits for.
    pub fn unsent(&self) -> Vec<ChildKey> {
        self.children.iter().filter(|(_, child)| self.linked && child.sent.is_some_and(|sent| sent < child.printed.len() as u64)).map(|(key, _)| *key).collect()
    }
    /// All that it ever printed.
    pub fn printed(&self, key: ChildKey) -> &[u8] {
        &self.children[&key].printed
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
        self.stops_by(key, code, None);
    }
    pub fn stops_by(&mut self, key: ChildKey, code: Option<i32>, signal: Option<i32>) {
        let child = self.children.get_mut(&key).expect("it is there");
        assert_eq!(child.is, Process::Running);
        child.is = Process::Ended { code, signal, out_end: child.printed.len() as u64 };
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
