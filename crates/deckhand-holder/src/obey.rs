//! What the attached core asks for, one message at a time. Refused, a message has done nothing, and costs nobody else
//! anything.

use deckhand_holder_wire::ChildKey;
use deckhand_holder_wire::io::{HolderIo, Write};
use deckhand_holder_wire::launch::{Kind, Size};
use deckhand_holder_wire::message::{Code, Fault, InputResult, Needs, Supervise, ToCore, ToHolder, Whom};
use deckhand_holder_wire::record::Front;

use crate::Holder;
use crate::link::Said;

impl<Io: HolderIo> Holder<Io> {
    pub(crate) fn obey(&mut self, io: &mut Io, said: &mut Said, words: ToHolder<'_>, lock: Option<Io::Descriptor>) -> Result<(), Fault> {
        if self.core.as_ref().is_some_and(|c| c.mute) && !matches!(words, ToHolder::Upgrade { .. }) {
            return Err(Fault(Code::Wire, "this holder is too old for this core, which can only ask it to upgrade"));
        }
        match words {
            ToHolder::Hello { .. } => Err(Fault(Code::Message, "HELLO comes once")),
            ToHolder::Upgrade { wire, program } => self.ask_upgrade(io, wire, program),
            ToHolder::Stored { mark } => {
                self.mark = mark.to_vec();
                Ok(())
            }
            ToHolder::Spawn { key, launch } => self.spawn(io, key, &launch),
            ToHolder::Confirm { key, offset } => self.confirm(key, offset),
            ToHolder::Input { key, piece } => {
                self.children.live(key)?.accept(piece, self.bounds.input)?;
                self.write_input(io, key);
                Ok(())
            }
            ToHolder::CloseInput { key, offset } => {
                self.children.live(key)?.close_at(offset)?;
                self.write_input(io, key);
                Ok(())
            }
            ToHolder::InputIfIdle { key, ask, needs, text } => {
                let result = self.type_if_idle(io, key, needs, text);
                said.queue.put(&ToCore::InputResult { key, ask, result });
                Ok(())
            }
            ToHolder::Resize { key, size } => self.resize(io, key, size),
            ToHolder::Signal { key, signal, whom } => self.signal(io, key, signal, whom),
            ToHolder::Release { key } => {
                self.children.live(key)?;
                self.let_go(io, key, crate::children::KILL);
                Ok(())
            }
            ToHolder::Front { key, ask } => {
                let started = self.children.live(key).ok().filter(|c| c.kind == Kind::Terminal).and_then(|c| c.running());
                let front = started.map_or(Front::default(), |started| io.front(key, started));
                said.queue.put(&ToCore::FrontIs { key, ask, front });
                Ok(())
            }
            ToHolder::Ping { ask } => {
                said.queue.put(&ToCore::Pong { ask });
                Ok(())
            }
            ToHolder::Supervise(Supervise::Watch { program }) => {
                self.watch.names(program);
                io.log(format_args!("if the core is gone without a word, this is started: {program}"));
                said.queue.put(&ToCore::Supervision(self.watch.record(io.now(), io.has_previous_core())));
                Ok(())
            }
            ToHolder::Supervise(_) => Err(Fault(Code::Message, "only a window asks that, on a link of its own")),
            ToHolder::Goodbye(leave) => {
                self.goodbye(io, said, leave);
                Ok(())
            }
            ToHolder::Keep { sessions } => {
                self.keeps_sessions = sessions;
                Ok(())
            }
            ToHolder::KeepLock => {
                let kept = io.keep_lock(lock.expect("a message without its lock isn't read"));
                if kept { Ok(()) } else { Err(Fault(Code::Lock, "what came along is no file, so it can't be a lock")) }
            }
        }
    }

    /// The first on a link says where the output goes on. For a stdio child, all before it is stored and can go.
    fn confirm(&mut self, key: ChildKey, offset: u64) -> Result<(), Fault> {
        let outside = Fault(Code::Confirm, "that output isn't held, or wasn't sent");
        let child = self.children.live(key)?;
        let core = self.core.as_mut().expect("only the attached core is obeyed");
        let sent = core.output_sent(key);
        if offset > sent.unwrap_or(child.output.end()) {
            return Err(outside);
        }
        let from = if child.kind == Kind::Terminal { offset.max(child.output.base()) } else { offset };
        if from < child.output.base() {
            return Err(outside);
        }
        if child.kind != Kind::Terminal {
            child.output.free(from);
        }
        if sent.is_none() {
            core.start_output(key, from, child.errors.base());
        }
        Ok(())
    }

    /// Writes a text at a shell's prompt, all of it or nothing. The check and the write are one step, but the shell can
    /// still start something in between: nobody can prevent that.
    fn type_if_idle(&mut self, io: &mut Io, key: ChildKey, needs: Needs, text: &[u8]) -> InputResult {
        let Ok(child) = self.children.live(key) else { return InputResult::Gone };
        let Some(started) = child.running().filter(|_| child.kind == Kind::Terminal && child.listens()) else { return InputResult::Gone };
        if child.has_input_queued() || text.len() > self.bounds.input {
            return InputResult::Busy;
        }
        let front = io.front(key, started);
        if !front.own || (needs == Needs::LineEditing && !(front.same_program && front.line_editing)) {
            return InputResult::Busy;
        }
        match io.write_input(key, text) {
            Write::Took(0) if !text.is_empty() => InputResult::Busy,
            Write::Took(count) => {
                child.queue_if_idle(&text[count..]);
                InputResult::Written
            }
            Write::Gone => {
                child.input_broke();
                self.changed(key);
                InputResult::Gone
            }
        }
    }

    fn resize(&mut self, io: &mut Io, key: ChildKey, size: Size) -> Result<(), Fault> {
        let child = self.children.live(key)?;
        if child.kind != Kind::Terminal {
            return Err(Fault(Code::Kind, "only a terminal has a size"));
        }
        if child.is_starting() || child.running().is_some() {
            child.resized(size);
            io.resize(key, size);
        }
        Ok(())
    }

    fn signal(&mut self, io: &mut Io, key: ChildKey, signal: u8, whom: Whom) -> Result<(), Fault> {
        let child = self.children.live(key)?;
        // one that has ended meanwhile is no mistake of the core's
        if (child.is_starting() || child.running().is_some()) && !io.signal(key, signal, whom) {
            return Err(Fault(Code::Message, "a signal this system doesn't have"));
        }
        Ok(())
    }
}
