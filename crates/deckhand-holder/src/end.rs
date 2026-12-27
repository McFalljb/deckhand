//! How the holder ends: by itself when nobody needs it, or with everything when a core asks for that. Never while one of
//! its children runs. And how the children end when nothing is to be kept: with their core. The holder stays for the next one,
//! and says what became of them.

use deckhand_holder_wire::Moment;
use deckhand_holder_wire::io::HolderIo;

use crate::Holder;
use crate::child::Child;
use crate::children::TERMINATE;
use crate::habits::Waits;

/// Why it is over.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Over {
    /// Nobody was there, and there was nothing to keep.
    Idle,
    /// A core asked for the end of everything.
    EndedAll,
    /// Another program goes on with all it had.
    Replaced,
}

#[derive(Debug)]
pub(crate) enum Life {
    /// `idle`: since when nobody needs it.
    On {
        idle: Option<Moment>,
    },
    /// Everything ends. `killed`: the time to end by itself is over.
    Ending {
        until: Moment,
        killed: bool,
    },
    Over(Over),
}

impl Life {
    pub fn over(&self) -> Option<Over> {
        if let Self::Over(over) = self { Some(*over) } else { None }
    }
    pub fn is_ending(&self) -> bool {
        matches!(self, Self::Ending { .. })
    }
    pub fn deadline(&self, waits: &Waits) -> Option<Moment> {
        match self {
            Self::On { idle } => idle.map(|since| since.after(waits.idle)),
            Self::Ending { until, .. } => Some(*until),
            Self::Over(_) => None,
        }
    }
}

impl<Io: HolderIo> Holder<Io> {
    /// Lets nobody in any more, and tells every child to end.
    pub(crate) fn end_all(&mut self, io: &mut Io) {
        io.stop_listening();
        self.door.shut = true;
        // the one that asked for it isn't among them just now, and hears that it is done
        while let Some((id, _)) = self.links.pop_first() {
            io.close_link(id);
        }
        let all: Vec<_> = self.children.iter().filter(|(_, c)| !c.is_released()).map(|(key, _)| key).collect();
        all.into_iter().for_each(|key| self.let_go(io, key, TERMINATE));
        self.life = Life::Ending { until: io.now().after(self.bounds.waits.end), killed: false };
    }

    /// No core is attached any more, and none is expected.
    pub(crate) fn end_unkept(&mut self, io: &mut Io) {
        if self.keeps_sessions {
            return;
        }
        let until = io.now().after(self.bounds.waits.end);
        let (told, all): (Vec<_>, Vec<_>) = self.children.iter().filter(|(_, c)| !c.is_gone()).map(|(key, c)| (key, c.is_being_ended(), c.deadline)).partition(|it| it.1);
        if !all.is_empty() {
            io.log(format_args!("nothing is to be kept, so {} children end with their core", all.len()));
        }
        all.into_iter().for_each(|(key, ..)| self.ends_by(io, key, until));
        // (a terminal that was closed before has no more time than the others)
        told.into_iter().filter(|(_, _, at)| at.is_some_and(|at| at > until)).for_each(|(key, ..)| self.children.set_deadline(key, Some(until)));
    }

    pub(crate) fn end_in_time(&mut self, io: &mut Io, now: Moment) {
        match self.life {
            Life::On { idle } => {
                self.life = match idle {
                    _ if !self.is_idle() => Life::On { idle: None },
                    Some(since) if now >= since.after(self.bounds.waits.idle) => {
                        io.log(format_args!("nobody needs it any more, so it ends"));
                        io.stop_listening();
                        Life::Over(Over::Idle)
                    }
                    since => Life::On { idle: since.or(Some(io.now())) },
                };
            }
            Life::Ending { until, killed } => {
                let gone = self.children.is_empty();
                if now >= until && !gone && !killed {
                    let all: Vec<_> = self.children.iter().map(|(key, _)| key).collect();
                    for key in all {
                        self.kill(io, key);
                        if self.children.get_mut(key).is_some_and(|child| child.closes()) {
                            io.close(key);
                        }
                    }
                    self.life = Life::Ending { until: io.now().after(self.bounds.waits.reap), killed: true };
                } else if now >= until || (gone && self.links.is_empty()) {
                    io.log(format_args!("it ends, as it was asked to; {} children couldn't be ended", self.children.len()));
                    while let Some((id, _)) = self.links.pop_first() {
                        io.close_link(id);
                    }
                    self.life = Life::Over(Over::EndedAll);
                }
            }
            Life::Over(_) => {}
        }
    }

    /// (With nothing to be kept, what became of the children is for the core that is still to come. If none is, nobody misses it: the
    /// next holder has another name, and nothing is made of what that one doesn't know.)
    fn is_idle(&self) -> bool {
        let is_over = |(_, child): (_, &Child)| child.is_gone() && !self.keeps_sessions;
        self.links.is_empty() && self.children.iter().all(is_over) && self.awaited_until().is_none()
    }
}
