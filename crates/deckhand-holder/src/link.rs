//! One connection: whether it is a core's, how long it may stay as it is, and whole frames out of what comes over it.
//! The door they come in by.

use deckhand_holder_wire::ChildKey;
use deckhand_holder_wire::Moment;
use deckhand_holder_wire::attach::Drain;
use deckhand_holder_wire::frame::{Broken, Frame, Type, measure, measure_first};
use deckhand_holder_wire::io::{Accept, HolderIo, LinkId, Read};
use deckhand_holder_wire::limits::{DATA_MAX, HEADER_BYTES, HELLO_WAIT};
use deckhand_holder_wire::message::{Code, Fault, ToCore, ToHolder};
use deckhand_holder_wire::secret::wipe;
use deckhand_os::framed::{Incoming, Unreadable};

use crate::Holder;
use crate::habits::*;
use crate::queue::Queue;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Phase {
    /// It hasn't said who it is, and has until then.
    Unknown { until: Moment },
    /// It is the core.
    Attached,
    /// The last word was said to it. Nothing it says is heard, and it has until then to close.
    Leaving { until: Moment },
}

#[derive(Debug)]
pub(crate) struct Link<D> {
    pub said: Said,
    pub incoming: Incoming<D>,
}

/// Half a greeting may have a secret in it, too.
impl<D> Drop for Link<D> {
    fn drop(&mut self) {
        wipe(self.incoming.memory());
    }
}

/// All of a link but what comes over it, which is being read while the rest is used.
#[derive(Debug)]
pub(crate) struct Said {
    pub phase: Phase,
    pub queue: Queue,
    /// When it last showed that it is there: something came, or it took something while it wasn't heard.
    pub heard: Moment,
}

impl Said {
    /// What it was about, and why it isn't done.
    pub fn refuse(&mut self, key: Option<ChildKey>, Fault(code, text): Fault, wire: u32) {
        self.queue.put(&ToCore::Refused { key, code, wire, text });
    }
    /// That was the last word.
    pub fn leave(&mut self, now: Moment) {
        self.phase = Phase::Leaving { until: now.after(LEAVE_WAIT) };
    }
    pub fn deadline(&self, waits: &Waits) -> Moment {
        match self.phase {
            Phase::Unknown { until } | Phase::Leaving { until } => until,
            Phase::Attached => self.heard.after(waits.silence),
        }
    }
}

/// Why a link is closed, for the log.
type Why = &'static str;

/// The door is left alone until then, or nobody is let in any more.
#[derive(Debug, Default)]
pub(crate) struct Door {
    pub shut: bool,
    pub paused_until: Option<Moment>,
    /// A failure was written to the log. The next one is only if somebody came in between.
    said: bool,
}

impl<Io: HolderIo> Holder<Io> {
    fn other_links(&self) -> usize {
        self.links.values().filter(|l| l.said.phase != Phase::Attached).count()
    }
    pub(crate) fn lets_in(&self) -> bool {
        !self.door.shut && self.door.paused_until.is_none() && self.other_links() < OTHER_LINKS_MAX
    }

    /// Whether somebody came in.
    pub(crate) fn let_in(&mut self, io: &mut Io) -> bool {
        let before = self.links.len();
        for _ in 0..KNOCKS_PER_TURN {
            if !self.lets_in() {
                break;
            }
            let now = io.now();
            let refused = match io.accept() {
                Accept::Nobody => break,
                Accept::Link(id) => {
                    let said = Said { phase: Phase::Unknown { until: now.after(HELLO_WAIT) }, queue: Queue::default(), heard: now };
                    let before = self.links.insert(id, Link { said, incoming: Incoming::new(HEADER_BYTES, HEADER_BYTES + DATA_MAX) });
                    assert!(before.is_none(), "a link's number is used once");
                    self.door.said = false;
                    continue;
                }
                Accept::TurnedAway(why) => why,
                Accept::NoRoom => {
                    self.door.paused_until = Some(now.after(DOOR_PAUSE));
                    "no descriptor is left"
                }
            };
            if !std::mem::replace(&mut self.door.said, true) {
                io.log(format_args!("somebody wasn't let in: {refused}"));
            }
        }
        self.links.len() > before
    }

    /// Whether anything is read from it now. What its answers have no room for stays with whoever sent it. `out`: it is to be
    /// heard out, whatever becomes of the answers.
    pub(crate) fn hears(&self, id: LinkId, said: &Said, out: bool) -> bool {
        match (said.phase, &self.core) {
            (Phase::Attached, Some(core)) => core.link == id && core.upgrade.is_none() && (out || (!core.news_first && said.queue.len() < self.bounds.queue)),
            (phase, _) => phase != Phase::Attached,
        }
    }

    /// Hears what one link says, as much as is its share.
    pub(crate) fn hear_link(&mut self, io: &mut Io, id: LinkId) {
        if self.links.get(&id).is_none_or(|l| !self.hears(id, &l.said, false)) {
            return;
        }
        self.with_link(io, id, |holder, io, link| match link.said.phase {
            Phase::Leaving { .. } => holder.throw_away(io, id),
            _ => holder.hear(io, id, link, None),
        });
        if let Some(core) = self.core.as_mut().filter(|c| c.link == id) {
            core.news_first = core.has_news();
        }
    }

    /// Does something with a link. If it is over then, or that fails in a way nobody thought of, the link is closed and
    /// nothing else is lost: no child belongs to a link.
    pub(crate) fn with_link(&mut self, io: &mut Io, id: LinkId, serve: impl FnOnce(&mut Self, &mut Io, &mut Link<Io::Descriptor>) -> Result<(), Why>) {
        let Some(mut link) = self.links.remove(&id) else { return };
        let served = std::panic::AssertUnwindSafe(|| serve(self, io, &mut link));
        match std::panic::catch_unwind(served).unwrap_or(Err("serving it failed: this is a mistake in the holder")) {
            Ok(()) => {
                self.links.insert(id, link);
            }
            Err(why) => self.close(io, id, link, why),
        }
    }

    pub(crate) fn close(&mut self, io: &mut Io, id: LinkId, link: Link<Io::Descriptor>, why: Why) {
        io.close_link(id);
        match link.said.phase {
            Phase::Attached => {
                io.log(format_args!("the core is gone: {why}"));
                self.core_crashed(io);
            }
            Phase::Unknown { .. } => io.log(format_args!("a link was closed: {why}")),
            Phase::Leaving { .. } => {}
        }
    }

    /// Reads and does what a link says. `drain`: it is a core's that is gone or has to go. All it said counts then, but only so
    /// much and so long, and its answers are no more than what so much can ask for.
    pub(crate) fn hear(&mut self, io: &mut Io, id: LinkId, link: &mut Link<Io::Descriptor>, mut drain: Option<&mut Drain>) -> Result<(), Why> {
        let (mut bytes, mut frames, mut starts) = (0, 0, 0);
        let Link { said, incoming } = link;
        while self.hears(id, said, drain.is_some()) && !matches!(said.phase, Phase::Leaving { .. }) {
            // each start forks, so the others have their turn after one
            if drain.is_none() && (bytes >= HEARD_PER_TURN || frames >= FRAMES_PER_TURN || starts > 0) {
                return Ok(());
            }
            let (now, room) = (io.now(), incoming.room());
            let most = drain.as_ref().map_or(room.len().min(HEARD_PER_TURN.saturating_sub(bytes)), |d| d.room(now, room.len()));
            if most == 0 {
                return Err("it said more than a core that is gone can have left");
            }
            let mut along = vec![];
            let count = match io.read_link(id, &mut room[..most], &mut along) {
                Read::Bytes(count) => count,
                Read::Nothing => return Ok(()),
                Read::End => return Err("the other end closed it"),
                Read::Stranger => return Err("another process wrote to it"),
            };
            if let Some(drain) = &mut drain {
                drain.took(count);
            }
            (said.heard, bytes) = (now, bytes + count);
            let came = incoming.came(count, along).map_err(Unheard::from);
            let first = said.phase != Phase::Attached;
            let next = came.and_then(|()| incoming.next(|header| if first { first_of(header) } else { measure(header).map_err(Unheard::from) }));
            let message = match next {
                Ok(None) => continue,
                Ok(Some(message)) => message,
                Err(Unheard::Broken) => return Err("what came is no frame"),
                Err(Unheard::NotFirst) => {
                    said.refuse(None, Fault(Code::NotAttached, "HELLO comes first"), self.bounds.wire.newest);
                    said.leave(now);
                    return Ok(());
                }
            };
            let Ok(frame) = Frame::parse(message.bytes, message.descriptor.is_some()) else { return Err("a descriptor that belongs to nothing came with it") };
            frames += 1;
            starts += usize::from(frame.number_of_type == Type::Spawn as u8);
            let about = ChildKey::new(frame.key);
            let done = match ToHolder::read(&frame) {
                Ok(words) if first => self.greet(io, id, said, words),
                Ok(words) => Ok(self.obey(io, said, words, message.descriptor)),
                Err(fault) => Ok(Err(fault)),
            };
            if first {
                wipe(incoming.memory()); // there may have been a secret in it
            }
            if let Err(fault) = done? {
                said.refuse(about, fault, self.bounds.wire.newest);
                if first {
                    said.leave(now); // or a stranger could have as many answers as it likes
                }
            }
        }
        Ok(())
    }

    /// Nothing a link says after the last word is heard. Its end is what is waited for.
    fn throw_away(&mut self, io: &mut Io, id: LinkId) -> Result<(), Why> {
        match io.read_link(id, &mut self.scratch.0, &mut vec![]) {
            Read::Bytes(_) | Read::Nothing => Ok(()),
            Read::End | Read::Stranger => Err("the other end closed it"),
        }
    }

    /// Queues the children's news for the core and sends what waits, on every link. All of a link goes out as fast as its
    /// other end reads, so nobody waits for anybody else's.
    pub(crate) fn speak(&mut self, io: &mut Io) {
        let now = io.now();
        if let Some(core) = self.core.as_mut().filter(|c| c.upgrade.is_none()) {
            let queue = &mut self.links.get_mut(&core.link).expect("the core's link is there").said.queue;
            while queue.len() < self.bounds.queue && core.say_next(&mut self.children, queue, now) {}
        }
        let mut gone = vec![];
        for (id, link) in &mut self.links {
            let waited = link.said.queue.len();
            if !link.said.queue.flush(*id, io) {
                gone.push(*id);
            } else if waited >= self.bounds.queue && link.said.queue.len() < waited {
                link.said.heard = now; // it can't show that it is there by what it says, for nobody hears that
            }
        }
        for id in gone {
            self.give_up(io, id, "nobody reads there any more");
        }
    }

    /// Closes a link that is of no more use. What a core said on it and nobody has heard yet still counts.
    fn give_up(&mut self, io: &mut Io, id: LinkId, why: Why) {
        let mut drain = Drain::new(io.now());
        self.with_link(io, id, |holder, io, link| {
            if link.said.phase == Phase::Attached {
                holder.hear(io, id, link, Some(&mut drain))?;
            }
            Err(why)
        });
    }

    /// **A time is over, whoever's it is, and only now somebody looks.** What had come by then counts: so all that is there is read
    /// first, and whoever says who they are is greeted. Then those go whose own time is over, and who waited at the door for one
    /// of their places is let in and read as well, but no more of them than knock in one turn. Only after this does anybody count as
    /// late, or as somebody who didn't come.
    pub(crate) fn links_in_time(&mut self, io: &mut Io, now: Moment) {
        if self.next_deadline().is_none_or(|at| at > now) {
            return;
        }
        self.door.paused_until = self.door.paused_until.filter(|until| now < *until);
        for _ in 0..=KNOCKS_PER_TURN / OTHER_LINKS_MAX {
            let all: Vec<_> = self.links.keys().copied().collect();
            all.into_iter().for_each(|id| self.hear_link(io, id));
            let late: Vec<_> = self.links.iter().filter(|(_, l)| l.said.deadline(&self.bounds.waits) <= now).map(|(id, _)| *id).collect();
            late.into_iter().for_each(|id| self.give_up(io, id, "nothing came for too long"));
            if !self.let_in(io) {
                break;
            }
        }
    }
}

/// Why nothing more can be read of a link.
enum Unheard {
    Broken,
    /// It is a frame, but not one to begin with.
    NotFirst,
}
impl From<Broken> for Unheard {
    fn from(_: Broken) -> Self {
        Self::Broken
    }
}
impl From<Unreadable> for Unheard {
    fn from(_: Unreadable) -> Self {
        Self::Broken
    }
}

/// How long the first frame is. Judged by its header, so a stranger can't make the holder read much.
fn first_of(header: &[u8]) -> Result<usize, Unheard> {
    measure_first(header).map_err(|broken| if Type::of(header[4]).is_some_and(|t| t != Type::Hello && t != Type::Supervise) { Unheard::NotFirst } else { broken.into() })
}
