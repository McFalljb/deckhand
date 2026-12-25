//! Who is the core. A `HELLO` makes its link the attached one and ends every older one; `GOODBYE` and a link that breaks
//! end it.

use deckhand_holder_wire::attach::{Drain, answer_hello};
use deckhand_holder_wire::io::{HolderIo, LinkId};
use deckhand_holder_wire::limits::SUCCESSOR_WAIT;
use deckhand_holder_wire::message::{Code, Fault, Leave, Supervise, ToCore, ToHolder};
use deckhand_holder_wire::record::{After, HolderRecord};
use deckhand_holder_wire::secret::Secret;
use deckhand_holder_wire::{Moment, Versions};

use crate::core::Core;
use crate::habits::CORE_WAIT;
use crate::link::{Phase, Said};
use crate::{Holder, REVISION};

impl<Io: HolderIo> Holder<Io> {
    /// The first frame on a link. `Err`: the link is closed without an answer. A refusal is the last word on it.
    pub(crate) fn greet(&mut self, io: &mut Io, id: LinkId, said: &mut Said, words: ToHolder<'_>) -> Result<Result<(), Fault>, &'static str> {
        let now = io.now();
        match words {
            ToHolder::Hello { wire, secret } => self.hello(io, id, said, wire, secret),
            ToHolder::Supervise(Supervise::Watch { .. }) => Ok(Err(Fault(Code::NotAttached, "only the attached core says what the core is"))),
            ToHolder::Supervise(wish) => {
                if !io.is_window(id) {
                    return Err("somebody else than a window asked about the core");
                }
                if wish == Supervise::UsePrevious && self.watch.use_previous(now) {
                    io.log(format_args!("a window asks for the core before this one"));
                    self.successor = None; // the core that is started now has no secret
                }
                said.queue.put(&ToCore::Supervision(self.watch.record(now, io.has_previous_core())));
                said.leave(now);
                Ok(Ok(()))
            }
            _ => unreachable!("nothing else is measured as a first frame"),
        }
    }

    fn hello(&mut self, io: &mut Io, id: LinkId, said: &mut Said, wire: Versions, secret: Option<&[u8; 32]>) -> Result<Result<(), Fault>, &'static str> {
        let ours = self.bounds.wire;
        if answer_hello(ours, wire, secret, None).is_ok() {
            self.hear_out(io); // it may name a successor, or end everything
        }
        if self.life.is_ending() {
            return Err("the core before it has ended everything");
        }
        let now = io.now();
        let reserved = self.successor.as_ref().filter(|s| now < s.1).map(|s| &s.0);
        let agreed = match answer_hello(ours, wire, secret, reserved) {
            Ok(agreed) => agreed,
            Err(code) => {
                let why = if code == Code::Reserved { "the holder waits for the Deckhand that is updating" } else { "this holder no longer speaks that version" };
                io.log(format_args!("a core wasn't welcome: {why}"));
                return Ok(Err(Fault(code, why)));
            }
        };
        self.end_older(io, id);
        self.attach(io, id, said, agreed, ours.shared(wire).is_none());
        Ok(Ok(()))
    }

    /// Does what the attached core said before a newer one came, so that what the newer one is told is final.
    fn hear_out(&mut self, io: &mut Io) {
        let Some(old) = self.core.as_ref().map(|c| c.link) else { return };
        let mut drain = Drain::new(io.now());
        self.with_link(io, old, |holder, io, link| holder.hear(io, old, link, Some(&mut drain)));
    }

    /// Ends every link that is older than this one. The attached one was heard to its end, and of the others nobody knows who
    /// they are: they are closed unread.
    fn end_older(&mut self, io: &mut Io, than: LinkId) {
        while let Some((&old, _)) = self.links.range(..than).next() {
            self.links.remove(&old);
            io.close_link(old);
        }
        // It may have asked for an upgrade as its last word. The one that comes now asks for itself
        if self.core.take().is_some() {
            self.after = After::Crash;
            self.watch.replaced(io.now());
            self.end_unkept(io);
        }
    }

    fn attach(&mut self, io: &mut Io, id: LinkId, said: &mut Said, wire: u32, mute: bool) {
        let now = io.now();
        io.log(format_args!("a core attached (before: {:?}, {} children)", self.after, self.children.len()));
        (self.successor, self.expected) = (None, None);
        self.watch.attached(now);
        said.phase = Phase::Attached;
        self.core = Some(Core::new(id, mute));
        said.queue.put(&ToCore::Welcome { wire, instance: self.instance, mark: &self.mark });
        if mute {
            return; // it doesn't speak this language, and is here only to ask for an upgrade
        }
        said.queue.put(&ToCore::Holder(HolderRecord { pid: self.pid, revision: REVISION, after: self.after, upgrade_failed: self.upgrade_failed.clone(), keeps_sessions: self.keeps_sessions }));
        for (key, child) in self.children.iter().filter(|(_, c)| !c.is_released()) {
            said.queue.put(&ToCore::Child { key, kind: child.kind, record: child.record(now) });
        }
        if io.has_lock() {
            said.queue.put(&ToCore::LockHeld);
        }
        said.queue.put(&ToCore::Listed);
    }

    pub(crate) fn goodbye(&mut self, io: &mut Io, said: &mut Said, leave: Leave) {
        let now = io.now();
        io.log(format_args!("the core said goodbye ({leave:?}, {} children)", self.children.len()));
        let secret = (leave == Leave::Successor).then(|| io.new_secret());
        said.queue.put(&ToCore::Bye { secret: secret.as_ref().map(Secret::bytes) });
        said.leave(now);
        (self.core, self.after) = (None, After::Goodbye);
        self.watch.said_goodbye(secret.is_some(), now);
        self.successor = secret.map(|secret| (secret, now.after(SUCCESSOR_WAIT)));
        match leave {
            Leave::Stay => self.end_unkept(io),
            Leave::Successor => self.expected = Some(now.after(CORE_WAIT)),
            Leave::EndAll => self.end_all(io),
        }
    }

    /// Its link broke, or it was silent for too long.
    pub(crate) fn core_crashed(&mut self, io: &mut Io) {
        (self.core, self.after) = (None, After::Crash);
        self.watch.crashed(io.now());
        self.end_unkept(io);
    }

    /// The next moment at which somebody who is awaited is too late: a core that is to be started, or was, the successor, or
    /// whoever goes on with children that end otherwise.
    pub(crate) fn awaited_until(&self) -> Option<Moment> {
        let expected = self.expected.filter(|_| !self.keeps_sessions);
        [self.watch.next_deadline(), self.successor.as_ref().map(|s| s.1), expected].into_iter().flatten().min()
    }

    /// Starts a core when it is time to, and stops waiting for one that doesn't come.
    pub(crate) fn core_in_time(&mut self, io: &mut Io, now: Moment) {
        if self.awaited_until().is_some_and(|at| at <= now) {
            // whoever is at the door, or was let in just now, may have said HELLO in time
            self.let_in(io);
            let unknown: Vec<_> = self.links.iter().filter(|(_, l)| l.said.phase != Phase::Attached).map(|(id, _)| *id).collect();
            unknown.into_iter().for_each(|id| self.hear_link(io, id));
        }
        // the core that is started now has no secret, so it must be welcome without one
        let missed = self.watch.missed(now);
        if missed || self.successor.as_ref().is_some_and(|s| s.1 <= now) {
            io.log(format_args!("the core that was awaited didn't come"));
            self.successor = None;
        }
        if self.expected.take_if(|until| *until <= now).is_some() {
            self.end_unkept(io);
        }
        let Some(program) = self.watch.starts(now) else { return };
        match io.start_core(&program) {
            Ok(()) => io.log(format_args!("started the core again")),
            Err(why) => {
                io.log(format_args!("the core couldn't be started: {why}"));
                self.watch.could_not_start(io.now()); // it may have taken a while
            }
        }
    }
}
