//! One child: what became of its process, and its streams by their offsets. Nothing here does anything to it; what was
//! read, written and seen is told to it.

use std::borrow::Cow;
use std::collections::VecDeque;

use deckhand_holder_wire::io::Exit;
use deckhand_holder_wire::launch::{Kind, Launch, Role, Size};
use deckhand_holder_wire::limits::{TERMINAL_LAST_MAX, end_of};
use deckhand_holder_wire::message::{Code, Fault, Piece};
use deckhand_holder_wire::record::{ChildRecord, Input, InputState, Process, Program, Step};
use deckhand_holder_wire::{ChildKey, Moment, state};

use crate::habits::{Bounds, KEPT_EMPTY, READ_MAX, WRITE_MAX, Waits};

/// The bytes of a stream that are kept, and where they begin.
#[derive(Debug, Default)]
pub(crate) struct Held {
    base: u64,
    bytes: VecDeque<u8>,
}

impl Held {
    pub fn base(&self) -> u64 {
        self.base
    }
    pub fn end(&self) -> u64 {
        self.base + self.bytes.len() as u64
    }
    pub fn len(&self) -> usize {
        self.bytes.len()
    }
    pub fn add(&mut self, bytes: &[u8]) {
        self.bytes.extend(bytes);
    }
    /// Adds them, and throws the oldest away so that no more than `most` are kept.
    pub fn add_newest(&mut self, bytes: &[u8], most: usize) {
        let over = (self.bytes.len() + bytes.len()).saturating_sub(most);
        let old = over.min(self.bytes.len());
        self.free(self.base + old as u64);
        self.base += (over - old) as u64;
        self.bytes.extend(&bytes[over - old..]);
    }
    /// Throws away what is before `offset`.
    pub fn free(&mut self, offset: u64) {
        assert!((self.base..=self.end()).contains(&offset), "only what is held can be freed");
        self.bytes.drain(..(offset - self.base) as usize);
        self.base = offset;
        give_back(&mut self.bytes);
    }
    /// What there is from `offset` on, at most `most` bytes.
    pub fn from(&self, offset: u64, most: usize) -> Cow<'_, [u8]> {
        piece(&self.bytes, (offset - self.base) as usize, most)
    }
}

/// A part of what is kept. How long it is never depends on where the memory of it happens to be split.
fn piece(bytes: &VecDeque<u8>, at: usize, most: usize) -> Cow<'_, [u8]> {
    let (end, first) = (bytes.len().min(at + most), bytes.as_slices().0);
    if end <= first.len() { Cow::Borrowed(&first[at..end]) } else { Cow::Owned(bytes.range(at..end).copied().collect()) }
}

/// A stream that was full once doesn't keep its memory for ever.
fn give_back(bytes: &mut VecDeque<u8>) {
    if bytes.is_empty() && bytes.capacity() > KEPT_EMPTY {
        *bytes = VecDeque::new();
    }
}

/// The PTY closed before the system reported what became of the process.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Eof {
    Waiting,
    HungUp,
}

#[derive(Debug)]
pub(crate) struct Child {
    pub kind: Kind,
    label: String,
    process: Process,
    program: Option<Program>,
    launched: Moment,
    size: Option<Size>,
    adopted: bool,
    /// The core let go of it. It is only waited for, and nobody hears of it.
    released: bool,
    /// It was only told to end, so its streams are closed when it has done so, or when its time is over. Until then what it
    /// says is read and thrown away.
    closes_later: bool,
    /// The holder has killed it, and only waits for the system to say that it is gone.
    killed: bool,
    /// When something is done to it if nothing has happened by then: [`crate::children`]. One that is starting and has
    /// none any more was killed for taking too long. A running one was told to end or lost its terminal.
    pub deadline: Option<Moment>,
    pub eof: Option<Eof>,

    input: Input,
    /// `CLOSE_INPUT` came.
    closing: bool,
    /// Accepted, and not written.
    queued: VecDeque<u8>,
    /// So many of the first of them have no offset: they came by `INPUT_IF_IDLE`.
    queued_if_idle: usize,
    /// Its input took less than it was given: nothing is tried until it says that it can take more.
    input_full: bool,

    /// The output that wasn't confirmed, or the last of a terminal's.
    pub output: Held,
    /// So far any core was sent it.
    pub told: u64,
    /// Nothing more will come of it.
    output_over: bool,
    /// The last of its errors.
    pub errors: Held,
    errors_over: bool,
}

impl Child {
    pub fn new(launch: &Launch, now: Moment, waits: &Waits) -> Self {
        let kind = launch.kind();
        let (state, silent) = if kind == Kind::Service { (InputState::Broken, true) } else { (InputState::Open, false) };
        Self {
            kind,
            label: launch.label.clone(),
            process: Process::Starting,
            program: None,
            launched: now,
            size: if let Role::Terminal(size) = launch.role { Some(size) } else { None },
            adopted: false,
            released: false,
            closes_later: false,
            killed: false,
            eof: None,
            deadline: Some(now.after(waits.start)),
            input: Input { state, accepted: 0, written: 0 },
            closing: false,
            queued: VecDeque::new(),
            queued_if_idle: 0,
            input_full: false,
            output: Held::default(),
            told: 0,
            output_over: silent,
            errors: Held::default(),
            errors_over: kind != Kind::Stdio,
        }
    }

    // ---- its process

    pub fn process(&self) -> &Process {
        &self.process
    }
    pub fn is_starting(&self) -> bool {
        self.process == Process::Starting
    }
    /// The program it runs, while it does.
    pub fn running(&self) -> Option<Program> {
        self.program.filter(|_| self.process == Process::Running)
    }
    /// Nothing of its process is left: it never ran, or it was reaped.
    pub fn is_gone(&self) -> bool {
        matches!(self.process, Process::Failed { .. } | Process::Ended { .. })
    }
    pub fn is_released(&self) -> bool {
        self.released
    }

    pub fn runs(&mut self, program: Program) {
        assert!(self.is_starting(), "it runs once");
        (self.process, self.program) = (Process::Running, Some(program));
    }
    /// It never ran.
    pub fn failed(&mut self, step: Step, errno: i32) {
        assert!(self.is_starting());
        self.process = Process::Failed { step, errno };
        (self.output_over, self.errors_over) = (true, true);
        self.end_input();
    }
    /// It was reaped. `waiting`: how much of its output wasn't read yet.
    pub fn ended(&mut self, exit: Exit, waiting: usize) {
        assert!(self.process == Process::Running, "only one that ran ends, and once");
        // After the grace period the signal may have been ours, not how the program itself ended.
        let exit = if self.eof.take() == Some(Eof::HungUp) { Exit { code: None, signal: None } } else { exit };
        self.process = Process::Ended { code: exit.code, signal: exit.signal, out_end: self.output.end() + waiting as u64 };
        self.output_over = waiting == 0;
        self.errors_over = true;
        self.end_input();
    }
    /// Nothing of its streams is of any use from now on.
    pub fn release(&mut self) {
        assert!(!self.released);
        self.released = true;
        self.eof = None;
        for (stream, over) in [(&mut self.output, &mut self.output_over), (&mut self.errors, &mut self.errors_over)] {
            stream.free(stream.end());
            *over = true;
        }
        self.end_input();
    }
    /// Released, and it may take its time: it cleans up. With its pipes closed or full it would never come to the end of that.
    pub fn cleans_up(&mut self) {
        assert!(self.released && self.kind != Kind::Terminal);
        self.closes_later = true;
        (self.output_over, self.errors_over) = (self.kind != Kind::Stdio, self.kind != Kind::Stdio);
    }
    pub fn was_killed(&mut self) {
        self.killed = true;
    }
    /// It was told to end, or killed, and the system hasn't said yet that it is gone.
    pub fn is_being_ended(&self) -> bool {
        !self.is_gone() && (self.released || self.killed || (self.deadline.is_some() && !self.is_starting()))
    }
    /// There is a time by which it is gone, if the system can do that at all.
    pub fn ends_in_time(&self) -> bool {
        self.is_gone() || self.killed || self.deadline.is_some()
    }
    /// Whether its streams have to be closed now. Asked once: nothing is read of it then.
    pub fn closes(&mut self) -> bool {
        (self.output_over, self.errors_over) = (true, true);
        std::mem::take(&mut self.closes_later)
    }

    // ---- its input

    /// Whether what is said to it has any effect.
    pub fn listens(&self) -> bool {
        self.input.state == InputState::Open && !self.closing
    }

    /// Takes what is new of it. Refused, none of it was taken.
    pub fn accept(&mut self, piece: Piece<'_>, most: usize) -> Result<(), Fault> {
        if !self.listens() {
            return Ok(()); // the core couldn't know yet. The record says how far it got
        }
        let Input { accepted, .. } = self.input;
        if piece.offset > accepted {
            return Err(Fault(Code::Gap, "the input doesn't go on where it ended"));
        }
        let end = end_of(piece.offset, piece.bytes.len()).expect("the wire has bounds for that");
        if end <= accepted {
            return Ok(());
        }
        let new = &piece.bytes[(accepted - piece.offset) as usize..];
        if self.queued.len() + new.len() > most {
            return Err(Fault(Code::InputFull, "the child doesn't read what it has"));
        }
        self.queued.extend(new);
        self.input.accepted = end;
        Ok(())
    }

    /// The input ends here. Whoever writes it closes it once all is written.
    pub fn close_at(&mut self, offset: u64) -> Result<(), Fault> {
        if self.kind == Kind::Terminal {
            return Err(Fault(Code::Kind, "a terminal's input has no end"));
        }
        if self.listens() {
            if offset != self.input.accepted {
                return Err(Fault(Code::InputEnd, "the input doesn't end there"));
            }
            self.closing = true;
        }
        Ok(())
    }

    /// Whether the world still has an input of its own to close: a terminal's is the terminal.
    pub fn has_input(&self) -> bool {
        self.kind == Kind::Stdio && self.input.state == InputState::Open
    }

    /// The rest of a text for an idle shell, of which the first bytes were written just now.
    pub fn queue_if_idle(&mut self, rest: &[u8]) {
        assert!(self.kind == Kind::Terminal && self.queued.is_empty(), "nothing goes before it");
        self.queued.extend(rest);
        self.queued_if_idle = rest.len();
        self.input_full = !rest.is_empty();
    }

    pub fn has_input_queued(&self) -> bool {
        !self.queued.is_empty()
    }
    pub fn has_input_to_write(&self) -> bool {
        self.process == Process::Running && self.has_input_queued()
    }
    /// What can be written to it now, if anything.
    pub fn input_to_write(&self) -> Option<Cow<'_, [u8]>> {
        (self.has_input_to_write() && !self.input_full).then(|| piece(&self.queued, 0, WRITE_MAX))
    }
    pub fn input_has_room(&mut self) {
        self.input_full = false;
    }
    /// So much of [`Self::input_to_write`] was taken. Whether the core has to hear of that.
    pub fn wrote(&mut self, bytes: usize) -> bool {
        self.input_full = bytes < self.queued.len().min(WRITE_MAX);
        self.queued.drain(..bytes);
        give_back(&mut self.queued);
        let without_offset = bytes.min(self.queued_if_idle);
        self.queued_if_idle -= without_offset;
        self.input.written += (bytes - without_offset) as u64;
        bytes > without_offset
    }
    /// Whether its input is to be closed now. Then it is.
    pub fn closes_now(&mut self) -> bool {
        let now = self.closing && self.queued.is_empty() && self.process == Process::Running;
        if now {
            self.end_input();
        }
        now
    }
    /// It reads no more.
    pub fn input_broke(&mut self) {
        self.end_input();
        self.input.state = InputState::Broken;
    }
    /// It takes no more: all was written, or never will be.
    fn end_input(&mut self) {
        if self.input.state == InputState::Open {
            self.input.state = if self.queued.is_empty() { InputState::Closed } else { InputState::Broken };
        }
        (self.queued, self.queued_if_idle, self.closing) = (VecDeque::new(), 0, false);
    }

    // ---- its output

    /// How much of its output may be read now. `sent`: how far the attached core was sent it, if it gets it.
    /// What isn't confirmed is kept, and so is what the attached core wasn't sent yet: then the program waits. Nobody
    /// gets a terminal's output: it goes on, and the oldest goes.
    pub fn output_room(&self, sent: Option<u64>, most: usize) -> usize {
        if !self.reads_output() {
            return 0;
        }
        let room = match (self.kind, sent) {
            (Kind::Terminal, None) => READ_MAX,
            (Kind::Terminal, Some(sent)) => most.saturating_sub((self.output.end() - sent) as usize),
            _ => most.saturating_sub(self.output.len()),
        };
        // nothing past its own end: what somebody else writes there stays where it is
        let own = if let Process::Ended { out_end, .. } = self.process { out_end - self.output.end() } else { u64::MAX };
        usize::try_from(own).unwrap_or(usize::MAX).min(room).min(READ_MAX)
    }
    pub fn printed(&mut self, bytes: &[u8], bounds: &Bounds) {
        match self.kind {
            Kind::Terminal => self.output.add_newest(bytes, bounds.output),
            _ => self.output.add(bytes),
        }
        if let Process::Ended { out_end, .. } = self.process {
            self.output_over = self.output.end() == out_end;
        }
    }
    /// The same for what a terminal still held when its program ended. What the attached core wasn't sent yet doesn't make
    /// room for it: this once, more may be kept.
    pub fn printed_last(&mut self, bytes: &[u8], sent: Option<u64>, bounds: &Bounds) {
        let unsent = sent.map_or(0, |sent| (self.output.end() - sent) as usize);
        self.output.add_newest(bytes, bounds.output.max(unsent + bytes.len()));
    }
    /// Whether the core has to hear of that: its end is nearer than was said.
    pub fn output_ended(&mut self) -> bool {
        self.output_over = true;
        let end = self.output.end();
        match &mut self.process {
            Process::Ended { out_end, .. } => std::mem::replace(out_end, end) != end,
            _ => false,
        }
    }
    pub fn reads_output(&self) -> bool {
        !self.output_over && !self.is_starting()
    }
    pub fn reads_errors(&self) -> bool {
        !self.errors_over && !self.is_starting()
    }
    pub fn errors_ended(&mut self) {
        self.errors_over = true;
    }

    // ---- what is said of it

    pub fn resized(&mut self, size: Size) {
        assert!(self.size.is_some(), "only a terminal has a size");
        self.size = Some(size);
    }

    pub fn record(&self, now: Moment) -> ChildRecord {
        ChildRecord {
            label: self.label.clone(),
            process: self.process.clone(),
            program: self.program,
            input: self.input,
            output_base: self.output.base,
            told: self.told,
            errors_end: self.errors.end(),
            age_ms: u64::try_from(now.since(self.launched).as_millis()).unwrap_or(u64::MAX),
            size: self.size,
            adopted: self.adopted,
        }
    }

    /// Everything of it, for the next holder. Its bytes are lent, not copied: until [`Self::take_back`] there are none here.
    pub fn lend(&mut self, key: ChildKey) -> state::Child {
        let Self { kind, process, program, launched, size, adopted, released, input, closing, queued_if_idle, .. } = self;
        state::Child {
            key,
            kind: *kind,
            label: self.label.clone(),
            process: process.clone(),
            program: *program,
            launched: *launched,
            size: *size,
            adopted: *adopted,
            released: *released,
            input: *input,
            closing: *closing,
            queued: std::mem::take(&mut self.queued).into(),
            queued_if_idle: *queued_if_idle,
            output_base: self.output.base,
            told: self.told,
            output: std::mem::take(&mut self.output.bytes).into(),
            errors_base: self.errors.base,
            errors: std::mem::take(&mut self.errors.bytes).into(),
        }
    }
    pub fn take_back(&mut self, lent: state::Child) {
        (self.queued, self.output.bytes, self.errors.bytes) = (lent.queued.into(), lent.output.into(), lent.errors.into());
    }

    /// One that another holder had. `adopted`: this process didn't start it, and isn't its parent.
    pub fn from_state(child: state::Child, adopted: bool, now: Moment, waits: &Waits) -> (ChildKey, Self) {
        let runs = child.process == Process::Running;
        let (key, over) = (child.key, child.released || child.kind == Kind::Service);
        let output = Held { base: child.output_base, bytes: child.output.into() };
        let read_all = if let Process::Ended { out_end, .. } = child.process { out_end == output.end() } else { !runs };
        let here = Self {
            kind: child.kind,
            label: child.label,
            process: child.process,
            program: child.program,
            launched: child.launched,
            size: child.size,
            adopted: child.adopted || (adopted && runs),
            released: child.released,
            closes_later: false,
            killed: false, // (there is no upgrade while anybody is ended. An older holder can have let go of one that still runs)
            // it was hung up or killed already; this makes sure of it
            eof: None,
            deadline: (child.released && runs).then(|| now.after(waits.hang_up)),
            input: child.input,
            closing: child.closing,
            queued: child.queued.into(),
            queued_if_idle: child.queued_if_idle,
            input_full: false,
            output,
            told: child.told,
            output_over: over || read_all,
            errors: Held { base: child.errors_base, bytes: child.errors.into() },
            errors_over: over || !runs || child.kind != Kind::Stdio,
        };
        (key, here)
    }

    /// What always holds between turns.
    pub fn check(&self, bounds: &Bounds) {
        self.record(self.launched).check(self.kind).expect("what is said of a child can be");
        let Self { process, input, output, .. } = self;
        let last = if self.kind == Kind::Terminal && self.is_gone() { TERMINAL_LAST_MAX } else { 0 };
        assert!(output.len() <= bounds.output + last && self.errors.len() <= bounds.errors && self.queued.len() <= bounds.input, "more is kept than there is room for");
        assert_eq!(
            input.accepted - input.written,
            if input.state == InputState::Broken { input.accepted - input.written } else { (self.queued.len() - self.queued_if_idle) as u64 },
            "input is written or queued"
        );
        assert!(self.queued.is_empty() || input.state == InputState::Open, "nothing waits for an input that is over");
        assert!(self.queued_if_idle == 0 || self.kind == Kind::Terminal);
        assert!(!self.closing || (self.kind == Kind::Stdio && input.state == InputState::Open && !(self.queued.is_empty() && self.running().is_some())), "it is closed as soon as all is written");
        if let Process::Ended { out_end, .. } = process {
            assert!(output.end() <= *out_end, "nothing is read past its end");
            assert_eq!(self.output_over, output.end() == *out_end, "all of its own is read");
            assert!(self.output_over || self.kind == Kind::Stdio, "a terminal is read to its end at once");
        }
        assert!(!self.closes_later || (self.released && self.kind != Kind::Terminal && !self.is_gone()), "a terminal is hung up by its closing");
        assert!(!self.released || (self.output.len() + self.errors.len() + self.queued.len() == 0 && !self.is_gone()), "a released child is only waited for");
        assert!(output.len() == 0 || self.kind != Kind::Service);
        assert!(self.told <= output.end(), "nobody was sent what there isn't");
        if self.eof.is_some() {
            assert!(self.kind == Kind::Terminal && self.running().is_some() && self.output_over && self.ends_in_time());
        }
        assert!(!self.is_gone() || self.deadline.is_none(), "nothing is done any more to one that is gone");
    }
}
