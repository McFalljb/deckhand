//! How the holder ends: by itself when nobody needs it, or with everything when a core asks for that. Never while one of
//! its children runs. And how the children end when nothing is to be kept: with their core, and the holder stays for the next.

use deckhand_holder_wire::Moment;
use deckhand_holder_wire::io::HolderIo;
use deckhand_holder_wire::message::Whom;

use crate::Holder;
use crate::children::{KILL, TERMINATE};
use crate::habits::{END_WAIT, IDLE_WAIT, REAP_WAIT};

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
    pub fn deadline(&self) -> Option<Moment> {
        match self {
            Self::On { idle } => idle.map(|since| since.after(IDLE_WAIT)),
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
        self.life = Life::Ending { until: io.now().after(END_WAIT), killed: false };
    }

    /// No core is attached any more, and none is expected.
    pub(crate) fn end_unkept(&mut self, io: &mut Io) {
        if self.keeps_sessions {
            return;
        }
        let all: Vec<_> = self.children.iter().filter(|(_, c)| !c.is_released()).map(|(key, _)| key).collect();
        if !all.is_empty() {
            io.log(format_args!("nothing is to be kept, so {} children end with their core", all.len()));
        }
        let until = io.now().after(END_WAIT);
        for key in all {
            self.let_go(io, key, TERMINATE);
            self.children.set_deadline(key, Some(until)); // (who is gone already has none)
        }
    }

    pub(crate) fn end_in_time(&mut self, io: &mut Io) {
        let now = io.now();
        match self.life {
            Life::On { idle } => {
                let since = idle.filter(|_| self.is_idle());
                if since.is_some_and(|since| now >= since.after(IDLE_WAIT)) {
                    self.let_in(io); // somebody may be at the door by now
                }
                self.life = match since {
                    _ if !self.is_idle() => Life::On { idle: None },
                    Some(since) if now >= since.after(IDLE_WAIT) => {
                        io.log(format_args!("nobody needs it any more, so it ends"));
                        io.stop_listening();
                        Life::Over(Over::Idle)
                    }
                    since => Life::On { idle: since.or(Some(now)) },
                };
            }
            Life::Ending { until, killed } => {
                let gone = self.children.is_empty();
                if now >= until && !gone && !killed {
                    for (key, child) in self.children.iter_mut() {
                        io.signal(key, KILL, Whom::Group);
                        if child.closes() {
                            io.close(key);
                        }
                    }
                    self.life = Life::Ending { until: now.after(REAP_WAIT), killed: true };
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

    fn is_idle(&self) -> bool {
        self.links.is_empty() && self.children.is_empty() && self.successor.is_none() && !self.watch.awaits()
    }
}
