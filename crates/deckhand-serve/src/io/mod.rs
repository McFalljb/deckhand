//! The world behind the core's traits (`deckhand_core::engine::io`): the store on the drive, workers, files, clock, chance and
//! logs. What goes to clients is `link`'s, and is put in here.

pub mod files;
pub mod logs;
pub mod memory;
pub mod programs;
pub mod service;
pub mod store;
pub mod watch;
pub mod workers;

use std::{
    collections::BTreeSet,
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

use deckhand_core::{
    engine::io::{Chance, Clock, Found, Guarded, Holder, Job, Lasts, LinkId, Log, Mark, MessageBus, Now, Process, ProcessId, Sent, Slot, Storage, Watch},
    model::{place::Place, rows::Change},
};
use deckhand_files::read::read_own;
use deckhand_holder_wire::Moment;
use deckhand_os::{
    machine,
    process::{Life, life},
};
use deckhand_protocol::{
    error::{ErrorCode, Refusal},
    frame::Channel,
    text::Wall,
};
use rustix::process::Pid;

use self::{logs::Logs, store::Store, watch::Eyes, workers::Workers};

/// The link to the session holder. It is told of every commit, and what [`Holder::tell_holder`] gives it later comes later.
pub trait HolderLink: Holder {
    /// It never waits.
    fn stored(&mut self, mark: Mark);
}

/// Everything that a core has. `bus` is the links to clients.
pub struct World<B, H> {
    pub store: Store,
    /// What the store held, if it was read already: before the holder is asked, and so before the core begins.
    pub found: Option<Found>,
    /// The loop has a copy, for what comes of the jobs.
    pub workers: Workers,
    pub logs: Logs,
    pub eyes: Eyes,
    pub bus: B,
    pub holder: H,
}

impl<B, H> Clock for World<B, H> {
    /// `mono` stands still while the machine sleeps, as `poll::wait` does: so nothing has taken too long only because the lid
    /// was closed. The holder and an agent's hooks go by the same one. What is due at an hour of the day goes by `wall`, which
    /// the user can set.
    fn now(&self) -> Now {
        let wall = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |since| since.as_millis() as i64);
        Now { mono: Moment(machine::awake()), wall: Wall::at(wall) }
    }
}
impl<B, H> Chance for World<B, H> {
    fn random(&mut self) -> [u8; 32] {
        let mut bytes = [0; 32];
        machine::random(&mut bytes);
        bytes
    }
}
impl<B, H> Storage for World<B, H> {
    fn load(&mut self) -> Result<Found, String> {
        self.found.take().map_or_else(|| self.store.load(), Ok)
    }
    fn row(&self, table: &str, key: &str) -> Result<Option<String>, Refusal> {
        self.store.row(table, key)
    }
    fn commit(&mut self, changes: &[Change], lasts: Lasts) -> Result<u64, Refusal> {
        self.store.commit(changes, lasts)
    }
}
impl<B, H: HolderLink> Process for World<B, H> {
    fn start(&mut self, slot: Slot, job: Box<dyn Job>) {
        self.workers.start(slot, job);
    }
    fn cancel(&mut self, slot: Slot) {
        self.workers.cancel(slot);
    }
    fn guards(&mut self, all: Vec<Guarded>) {
        self.workers.guards(all);
    }
    fn own_file(&self, file: &Place, most: usize) -> Result<Option<Vec<u8>>, Refusal> {
        read_own(file.path(), most).map_err(|why| Refusal::new(ErrorCode::NotReadable, format!("{} can't be read: {why}.", file.name())))
    }
    fn runs(&self, process: ProcessId) -> bool {
        // (one whose beginning isn't known could be any later one)
        process.started != 0 && i32::try_from(process.pid).ok().and_then(Pid::from_raw).is_some_and(|pid| life(pid, process.started) == Life::Runs)
    }
    fn stored(&mut self, mark: Mark) {
        self.holder.stored(mark);
    }
}
impl<B, H: HolderLink> Holder for World<B, H> {
    fn tell_holder(&mut self, frame: Vec<u8>) {
        self.holder.tell_holder(frame);
    }
    fn has_room(&self) -> bool {
        self.holder.has_room()
    }
    fn has_control(&self) -> bool {
        self.holder.has_control()
    }
    fn control_holder(&mut self, action: deckhand_core::engine::io::HolderControl) -> bool {
        self.holder.control_holder(action)
    }
}
impl<B, H> Watch for World<B, H> {
    fn watches(&mut self, folders: &BTreeSet<Place>) {
        self.eyes.watches(folders);
    }
}
impl<B, H> Log for World<B, H> {
    fn note(&mut self, line: &str) {
        self.logs.note(line);
    }
    fn happened(&mut self, line: &[u8]) {
        self.logs.happened(line);
    }
}
impl<B: MessageBus, H> MessageBus for World<B, H> {
    fn send(&mut self, to: LinkId, message: Vec<u8>) -> Sent {
        self.bus.send(to, message)
    }
    fn call(&mut self, to: LinkId, message: Vec<u8>) -> Sent {
        self.bus.call(to, message)
    }
    fn view(&mut self, to: LinkId, message: Vec<u8>, beside: Option<(Channel, Arc<[u8]>)>) -> Sent {
        self.bus.view(to, message, beside)
    }
    fn stream(&mut self, to: LinkId, channel: Channel, bytes: Arc<[u8]>) -> Sent {
        self.bus.stream(to, channel, bytes)
    }
    fn frame(&mut self, to: LinkId, frame: Vec<u8>) -> Sent {
        self.bus.frame(to, frame)
    }
    fn flows(&self, to: LinkId, beside: usize) -> bool {
        self.bus.flows(to, beside)
    }
    fn no_views(&mut self, to: LinkId) {
        self.bus.no_views(to);
    }
    fn end_link(&mut self, link: LinkId, last: Vec<u8>) {
        self.bus.end_link(link, last);
    }
}

#[cfg(test)]
pub(crate) mod tests;
