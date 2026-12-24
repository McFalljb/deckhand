//! Another program goes on in this one's place. Here: when, with what, and what if not. How is the world's.

use deckhand_holder_wire::Versions;
use deckhand_holder_wire::io::{HolderIo, Upgraded};
use deckhand_holder_wire::limits::FLUSH_WAIT;
use deckhand_holder_wire::message::{Code, Fault};
use deckhand_holder_wire::state::State;

use crate::core::Asked;
use crate::end::{Life, Over};
use crate::Holder;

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

    /// Does it once everything is sent, or the time for that is over.
    pub(crate) fn upgrade_in_time(&mut self, io: &mut Io) {
        let now = io.now();
        let Some(core) = &mut self.core else { return };
        let link = core.link;
        let sent = self.links[&link].said.queue.is_empty();
        let Some(Asked { program, core: speaks, .. }) = core.upgrade.take_if(|u| sent || u.until <= now) else { return };
        io.log(format_args!("an upgrade to {program}"));
        let refused = if self.children.iter().any(|(_, c)| c.is_unsettled()) {
            Fault(Code::Busy, "a child is being started")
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
