//! The children's side of a turn: how starts went, what they print and read, how they ended, and when one that is over
//! is forgotten. Only children that have news are touched.

use std::collections::{BTreeMap, BTreeSet};

use deckhand_holder_wire::io::{HolderIo, Read, Started, Write};
use deckhand_holder_wire::launch::{Kind, Launch};
use deckhand_holder_wire::limits::{SERVICES_MAX, STDIO_MAX, TERMINAL_LAST_MAX, TERMINALS_MAX};
use deckhand_holder_wire::message::{Code, Fault, Whom};
use deckhand_holder_wire::record::{Process, Step};
use deckhand_holder_wire::{ChildKey, Moment};

use crate::Holder;
use crate::child::{Child, Eof};
use crate::habits::{Bounds, READ_MAX};

/// The same on every system the holder runs on.
pub(crate) const HANG_UP: u8 = 1;
pub(crate) const KILL: u8 = 9;
pub(crate) const TERMINATE: u8 = 15;

/// All children, and when something has to be done to one of them.
#[derive(Debug, Default)]
pub(crate) struct Children {
    all: BTreeMap<ChildKey, Child>,
    /// Each child's `deadline`, the next one first.
    deadlines: BTreeSet<(Moment, ChildKey)>,
}

impl Children {
    pub fn new(all: impl IntoIterator<Item = (ChildKey, Child)>) -> Self {
        let mut children = Self::default();
        all.into_iter().for_each(|(key, child)| children.insert(key, child));
        children
    }
    pub fn insert(&mut self, key: ChildKey, child: Child) {
        self.deadlines.extend(child.deadline.map(|at| (at, key)));
        let before = self.all.insert(key, child);
        assert!(before.is_none(), "a key is used once");
    }
    pub fn remove(&mut self, key: ChildKey) {
        self.set_deadline(key, None);
        self.all.remove(&key);
    }
    pub fn get(&self, key: ChildKey) -> Option<&Child> {
        self.all.get(&key)
    }
    pub fn get_mut(&mut self, key: ChildKey) -> Option<&mut Child> {
        self.all.get_mut(&key)
    }
    /// One that a core may speak of.
    pub fn live(&mut self, key: ChildKey) -> Result<&mut Child, Fault> {
        self.all.get_mut(&key).filter(|c| !c.is_released()).ok_or(Fault(Code::NoChild, "no such child"))
    }
    pub fn iter(&self) -> impl Iterator<Item = (ChildKey, &Child)> {
        self.all.iter().map(|(key, child)| (*key, child))
    }
    pub fn iter_mut(&mut self) -> impl Iterator<Item = (ChildKey, &mut Child)> {
        self.all.iter_mut().map(|(key, child)| (*key, child))
    }
    pub fn is_empty(&self) -> bool {
        self.all.is_empty()
    }
    pub fn len(&self) -> usize {
        self.all.len()
    }

    pub fn set_deadline(&mut self, key: ChildKey, at: Option<Moment>) {
        let Some(child) = self.all.get_mut(&key) else { return };
        let before = std::mem::replace(&mut child.deadline, at);
        before.map(|before| self.deadlines.remove(&(before, key)));
        self.deadlines.extend(at.map(|at| (at, key)));
    }
    pub fn next_deadline(&self) -> Option<Moment> {
        self.deadlines.first().map(|d| d.0)
    }
    /// One whose time is over.
    fn overdue(&self, now: Moment) -> Option<ChildKey> {
        self.deadlines.first().filter(|d| d.0 <= now).map(|d| d.1)
    }

    pub fn check(&self, bounds: &Bounds) {
        self.all.values().for_each(|c| c.check(bounds));
        let deadlines: BTreeSet<_> = self.all.iter().filter_map(|(key, c)| c.deadline.map(|at| (at, *key))).collect();
        assert_eq!(deadlines, self.deadlines, "no deadline is forgotten");
    }
}

impl<Io: HolderIo> Holder<Io> {
    // ---- what the core asks

    /// Starts it. The key of one that is there starts nothing.
    pub(crate) fn spawn(&mut self, io: &mut Io, key: ChildKey, launch: &Launch) -> Result<(), Fault> {
        if let Some(child) = self.children.get(key) {
            return if child.is_released() { Err(Fault(Code::NoChild, "it was released")) } else { Ok(()) };
        }
        let kind = launch.kind();
        let most = match kind {
            Kind::Terminal => TERMINALS_MAX,
            Kind::Service => SERVICES_MAX,
            Kind::Stdio => STDIO_MAX,
        };
        if self.children.iter().filter(|(_, c)| c.kind == kind).count() >= most {
            return Err(Fault(Code::NoRoom, "there are as many of that kind as a holder has"));
        }
        self.children.insert(key, Child::new(launch, io.now(), &self.bounds.waits));
        io.start(key, launch);
        if let Some(core) = &mut self.core {
            core.start_output(key, 0, 0);
            core.changed(key);
        }
        Ok(())
    }

    /// Lets go of one that wasn't yet: if it runs, it is ended, a terminal by hanging up and any other by `signal`. It is
    /// forgotten as soon as nothing of it is left.
    pub(crate) fn let_go(&mut self, io: &mut Io, key: ChildKey, signal: u8) {
        let child = self.children.get_mut(key).expect("only of one that is there");
        let (kind, was, ends) = (child.kind, child.process().clone(), child.deadline);
        child.release();
        if let Some(core) = &mut self.core {
            core.forget(key);
        }
        self.children.set_deadline(key, None);
        match was {
            Process::Failed { .. } => self.children.remove(key),
            Process::Ended { .. } => {
                self.children.remove(key);
                io.close(key);
                io.forget(key);
            }
            Process::Running if kind == Kind::Terminal => {
                io.close(key);
                io.signal(key, HANG_UP, Whom::Process);
                // (one that has a time already has no more of it for that)
                let until = io.now().after(self.bounds.waits.hang_up);
                self.children.set_deadline(key, Some(ends.map_or(until, |at| at.min(until))));
            }
            Process::Running if signal == KILL => {
                self.kill(io, key);
                io.close(key);
            }
            Process::Running => {
                io.signal(key, signal, Whom::Group);
                self.children.get_mut(key).expect("it is there").cleans_up();
            }
            Process::Starting => {
                self.kill(io, key);
                io.close(key);
            }
        }
    }

    /// Has one end that nobody has let go of: a terminal is hung up, any other is told to, and what is left then is killed. It keeps
    /// its record and its streams, for only a core may forget what became of it.
    pub(crate) fn ends_by(&mut self, io: &mut Io, key: ChildKey, until: Moment) {
        let child = self.children.get(key).expect("only of one that is there");
        match (child.process(), child.kind) {
            (Process::Starting, _) => self.kill(io, key),
            (_, Kind::Terminal) => drop(io.signal(key, HANG_UP, Whom::Process)),
            _ => drop(io.signal(key, TERMINATE, Whom::Group)),
        }
        self.children.set_deadline(key, Some(until));
    }
    pub(crate) fn kill(&mut self, io: &mut Io, key: ChildKey) {
        io.signal(key, KILL, Whom::Group);
        self.children.get_mut(key).expect("only of one that is there").was_killed();
    }

    // ---- what they do

    pub(crate) fn start_went(&mut self, io: &mut Io, key: ChildKey) {
        let Some(child) = self.children.get_mut(key).filter(|c| c.is_starting()) else { return };
        match io.started(key) {
            Started::Waiting => return,
            Started::Running(program) => child.runs(program),
            // it was killed for that
            Started::Failed { .. } if child.deadline.is_none() => child.failed(Step::Time, 0),
            Started::Failed { step, errno } => child.failed(step, errno),
        }
        if !child.is_released() {
            self.children.set_deadline(key, None);
            self.changed(key);
        } else if child.is_gone() {
            self.children.remove(key);
        }
    }

    /// Reads once: the others have their turn too.
    pub(crate) fn read_output(&mut self, io: &mut Io, key: ChildKey) {
        let sent = self.core.as_ref().and_then(|c| c.output_sent(key));
        let Some(child) = self.children.get_mut(key) else { return };
        let room = child.output_room(sent, self.bounds.output);
        if room == 0 {
            return;
        }
        match io.read_output(key, &mut self.scratch.0[..room]) {
            Read::Bytes(_) if child.is_released() => {}
            Read::Bytes(count) => {
                child.printed(&self.scratch.0[..count], &self.bounds);
                self.printed(key);
            }
            Read::Nothing | Read::Stranger => {}
            Read::End => {
                if child.output_ended() {
                    self.changed(key);
                } else if child.kind == Kind::Terminal && child.running().is_some() && !child.is_being_ended() {
                    child.eof = Some(Eof::Waiting);
                    self.children.set_deadline(key, Some(io.now().after(self.bounds.waits.reap)));
                }
            }
        }
    }

    /// All that a terminal still holds when its program has ended: until there is nothing more, for nobody can say how much
    /// it is. Somebody else who writes there on and on is cut off.
    fn read_last_output(&mut self, io: &mut Io, key: ChildKey) {
        let sent = self.core.as_ref().and_then(|c| c.output_sent(key));
        let Some(child) = self.children.get_mut(key).filter(|c| c.reads_output()) else { return };
        let mut left = TERMINAL_LAST_MAX;
        while left > 0
            && let Read::Bytes(count) = io.read_output(key, &mut self.scratch.0[..left.min(READ_MAX)])
        {
            child.printed_last(&self.scratch.0[..count], sent, &self.bounds);
            left -= count;
        }
        self.printed(key);
    }

    /// How much there was.
    pub(crate) fn read_errors(&mut self, io: &mut Io, key: ChildKey) -> usize {
        let Some(child) = self.children.get_mut(key).filter(|c| c.reads_errors()) else { return 0 };
        match io.read_errors(key, &mut self.scratch.0) {
            Read::Bytes(count) if child.is_released() => return count,
            Read::Bytes(count) => {
                child.errors.add_newest(&self.scratch.0[..count], self.bounds.errors);
                self.printed(key);
                return count;
            }
            Read::Nothing | Read::Stranger => {}
            Read::End => child.errors_ended(),
        }
        0
    }

    pub(crate) fn input_has_room(&mut self, io: &mut Io, key: ChildKey) {
        if let Some(child) = self.children.get_mut(key) {
            child.input_has_room();
            self.write_input(io, key);
        }
    }

    /// Writes once, as much as is taken, and closes the input after its last byte.
    pub(crate) fn write_input(&mut self, io: &mut Io, key: ChildKey) {
        let Some(child) = self.children.get_mut(key) else { return };
        let mut news = false;
        if let Some(bytes) = child.input_to_write() {
            news = match io.write_input(key, &bytes) {
                Write::Took(count) => child.wrote(count),
                Write::Gone => {
                    if child.has_input() {
                        io.close_input(key);
                    }
                    child.input_broke();
                    true
                }
            };
        }
        if child.closes_now() {
            io.close_input(key);
            news = true;
        }
        if news {
            self.changed(key);
        }
    }

    /// Those whose first process has ended. **What one without a terminal left in its group ends with it:** a plugin's program and
    /// a job's script leave nothing running. Whoever is to go on leads a group of its own. Until the first is reaped, its number
    /// is the group's, and nobody else's. (The system hangs a terminal's programs up. What a service leaves has its lock, and
    /// counts as the service: plan §3.11.)
    pub(crate) fn some_ended(&mut self, io: &mut Io) {
        while let Some(key) = io.ended() {
            if self.children.get(key).is_some_and(|c| c.kind == Kind::Stdio) {
                io.signal(key, KILL, Whom::Group);
            }
            let exit = io.reap(key);
            // it may have run and ended before anybody asked how its start went
            self.start_went(io, key);
            // its last words. Somebody else may write there too and never stop, so not more than is kept
            let mut words = 0;
            while words < self.bounds.errors {
                match self.read_errors(io, key) {
                    0 => break,
                    count => words += count,
                }
            }
            if self.children.get(key).is_some_and(|c| c.kind == Kind::Terminal) {
                self.read_last_output(io, key);
            }
            let Some(child) = self.children.get_mut(key) else { continue };
            let waiting = if child.kind == Kind::Stdio && child.reads_output() { io.output_waiting(key) } else { 0 };
            if child.has_input() {
                io.close_input(key);
            }
            child.ended(exit, waiting);
            if child.is_released() {
                if child.closes() {
                    io.close(key);
                }
                self.children.remove(key);
                io.forget(key);
            } else {
                self.children.set_deadline(key, None);
                self.changed(key);
            }
        }
    }

    // ---- time

    pub(crate) fn children_in_time(&mut self, io: &mut Io, now: Moment) {
        while let Some(key) = self.children.overdue(now) {
            // it may run by now, and nobody has asked. Then there is no deadline any more
            self.start_went(io, key);
            self.write_input(io, key);
            if let Some(child) = self.children.get_mut(key).filter(|c| c.eof == Some(Eof::Waiting)) {
                child.eof = Some(Eof::HungUp);
                self.ends_by(io, key, now.after(self.bounds.waits.hang_up));
            } else if self.children.get(key).is_some_and(|c| c.deadline.is_some()) {
                self.kill(io, key);
                self.children.set_deadline(key, None);
            }
        }
    }

    // ---- what the core has to hear

    /// Something in its record.
    pub(crate) fn changed(&mut self, key: ChildKey) {
        if let Some(core) = self.core.as_mut().filter(|_| self.children.get(key).is_some_and(|c| !c.is_released())) {
            core.changed(key);
        }
    }
    /// Something in its streams.
    fn printed(&mut self, key: ChildKey) {
        if let Some(core) = &mut self.core {
            core.printed(key);
        }
    }
}
