//! Another program goes on in this one's place. Here: when, with what, and what if not. How is the world's.

use deckhand_holder_wire::io::{HolderIo, Upgraded};
use deckhand_holder_wire::limits::FLUSH_WAIT;
use deckhand_holder_wire::message::{Code, Fault};
use deckhand_holder_wire::state::State;
use deckhand_holder_wire::{Moment, Versions};

use crate::Holder;
use crate::core::Asked;
use crate::end::{Life, Over};

impl<Io: HolderIo> Holder<Io> {
    /// From here on nothing is heard on the core's link, and only what waits already is sent.
    pub(crate) fn ask_upgrade(&mut self, io: &mut Io, core: Versions, program: &str) -> Result<(), Fault> {
        if self.upgrade_failed.is_some() {
            return Err(Fault(Code::Upgrade, "an upgrade of this holder failed before: it ends with its sessions, and the next one is the new one"));
        }
        let until = io.now().after(FLUSH_WAIT);
        let attached = self.core.as_mut().expect("only the attached core is obeyed");
        attached.upgrade = Some(Asked { program: program.to_owned(), core, until });
        Ok(())
    }

    /// Does it once everything is sent. A core that doesn't read keeps this holder: some of what waits for it may be nowhere
    /// else any more, since a terminal's oldest output goes as soon as it is queued.
    pub(crate) fn upgrade_in_time(&mut self, io: &mut Io, now: Moment) {
        let Some(core) = &mut self.core else { return };
        let link = core.link;
        let sent = self.links[&link].said.queue.is_empty();
        let Some(Asked { program, core: speaks, .. }) = core.upgrade.take_if(|u| sent || u.until <= now) else { return };
        io.log(format_args!("an upgrade to {program}"));
        // A next holder wouldn't know by when a child is to be gone, and nobody could say how a start ends. One that was killed and is
        // stuck in the system (a folder on a dead network) keeps every upgrade away until the system lets go of it. That is
        // accepted: it is rare, and nothing else waits for it
        let refused = if !sent {
            Fault(Code::Busy, "the core doesn't read what it was sent before")
        } else if self.children.iter().any(|(_, c)| c.is_starting()) {
            Fault(Code::Busy, "a child is being started")
        } else if self.children.iter().any(|(_, c)| c.is_being_ended()) {
            Fault(Code::Busy, "a child is being ended")
        } else {
            let state = self.lend(io);
            match io.upgrade(&program, speaks, &state) {
                Upgraded::Replaced => {
                    self.life = Life::Over(Over::Replaced);
                    return;
                }
                Upgraded::Refused(why) => {
                    self.take_back(state);
                    why
                }
            }
        };
        io.log(format_args!("the upgrade didn't happen: {}", refused.1));
        let (now, newest) = (io.now(), self.bounds.wire.newest);
        let said = &mut self.links.get_mut(&link).expect("the core's link is there").said;
        said.refuse(None, refused, newest);
        said.heard = now; // it was the holder that didn't listen
    }

    /// Everything the next holder needs. The children's bytes are in it and no longer here.
    fn lend(&mut self, io: &Io) -> State {
        State {
            instance: self.instance,
            mark: self.mark.clone(),
            keeps_sessions: self.keeps_sessions,
            run_dir: self.place.run_dir.clone(),
            data_dir: self.place.data_dir.clone(),
            socket: self.place.socket.clone(),
            successor: self.successor.clone(),
            watch: self.watch.for_the_next(io.now()),
            children: self.children.iter_mut().map(|(key, child)| child.lend(key)).collect(),
        }
    }
    fn take_back(&mut self, state: State) {
        for ((_, child), lent) in self.children.iter_mut().zip(state.children) {
            child.take_back(lent);
        }
    }
}
