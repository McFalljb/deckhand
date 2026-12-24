//! The real system: everything the holder's logic needs of it ([`deckhand_holder_wire::io`]), for one process with one
//! thread. [`hold`] turns the holder in it; [`World`] is the only thing that the logic sees.
//!
//! - `start`: how a child begins, up to its program. `kids`: the children as processes and descriptors. `ended`: which of
//!   them may have ended.
//! - `links`: who may connect, and whose words count.
//! - `upgrade`: another program goes on in this one's place. `keeper`: the copy that has everything meanwhile, and goes on
//!   itself if that fails. `handoff`: how one gives it all to the other.
//! - `cores`: a core is started again. `check`: whether a program is one of ours.
//! - `given`: what this process was started with, for whoever it starts. `log`: its log.

mod check;
mod cores;
mod ended;
mod given;
mod handoff;
pub(crate) mod hold;
mod keeper;
mod kids;
mod links;
mod log;
#[cfg(target_os = "macos")]
mod responsible;
mod start;
mod upgrade;

pub(crate) use check::answer as check_for_a_holder;
#[cfg(target_os = "macos")]
pub(crate) use hold::settle;
#[cfg(target_os = "macos")]
pub(crate) use log::Log;
#[cfg(target_os = "macos")]
pub(crate) use responsible::begin_again;

use std::collections::BTreeMap;
use std::fmt::Arguments;
use std::io;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use deckhand_holder_wire::io::{Accept, Children, Clock, Exit, LinkId, Links as LinksIo, Machine, Read, Readiness, Source, Started, Upgraded, Write};
use deckhand_holder_wire::launch::{Launch, Size};
use deckhand_holder_wire::limits::CHECK_WAIT;
use deckhand_holder_wire::message::Whom;
use deckhand_holder_wire::record::{Front, Process, Program};
use deckhand_holder_wire::state::{Owner, State};
use deckhand_holder_wire::{ChildKey, Moment, Versions};
use deckhand_os::{lock, places, poll, wake};
use rustix::fs::FileType;

use given::Given;
use kids::{By, Kids};
use links::{Links, Sent};
#[cfg(not(target_os = "macos"))]
use log::Log;

fn folder(run_dir: &str) -> PathBuf {
    places::run_v2(Path::new(run_dir))
}

pub(crate) struct World {
    run_dir: String,
    data_dir: String,
    links: Links,
    kids: Kids,
    given: Given,
    log: Log,
    /// Has news when the system wants this process to end.
    stop: wake::Wakes,
}

impl World {
    fn new(run_dir: &str, data_dir: &str, socket: &Path, [listener, own_lock]: [OwnedFd; 2], log: Log, given: Given) -> io::Result<Self> {
        Ok(Self { run_dir: run_dir.into(), data_dir: data_dir.into(), links: Links::new(listener, socket, own_lock)?, kids: Kids::new()?, given, log, stop: hold::told_to_stop()? })
    }

    /// With all that another holder had. `ours`: in this very process, so it is the children's parent.
    fn with(state: &State, has: Vec<(Owner, OwnedFd)>, ours: bool, log: Log, given: Given) -> io::Result<Self> {
        let mut has: BTreeMap<_, _> = has.into_iter().collect();
        let own = [Owner::Listener, Owner::HolderLock].map(|owner| has.remove(&owner));
        let [Some(listener), Some(own_lock)] = own else { return Err(io::ErrorKind::NotFound.into()) };
        let mut world = Self::new(&state.run_dir, &state.data_dir, Path::new(&state.socket), [listener, own_lock], log, given)?;
        for child in &state.children {
            let Some(program) = child.program else { continue };
            if let Err(e) = world.kids.take_over(child.key, child.kind, program, child.process == Process::Running, ours) {
                world.log.say(format_args!("the end of child {} isn't told by the system, so it is asked about: {e}", child.key.get()));
            }
        }
        for (owner, fd) in has {
            if owner == Owner::Lock {
                world.links.take_over_lock(fd);
            } else {
                world.kids.give_stream(owner, fd).ok_or(io::ErrorKind::NotFound)?;
            }
        }
        Ok(world)
    }

    fn is_told_to_stop(&self) -> bool {
        poll::wait(&[poll::Want { name: (), fd: self.stop.as_fd(), read: true, write: false }], Some(Duration::ZERO)).is_ok_and(|ready| !ready.is_empty())
    }

    /// Waits until something of `wants` is ready, or it is `until`. `None`: the system wants this process to end.
    fn wait(&mut self, wants: &[Readiness], until: Option<Moment>) -> Option<Vec<Readiness>> {
        let mut ready = vec![];
        let mut by = vec![poll::Want { name: None, fd: self.stop.as_fd(), read: true, write: false }];
        let mut by_end = vec![];
        for want in wants {
            let fd = match want.source {
                Source::Listener => self.links.listener(),
                Source::Link(link) => self.links.socket(link),
                Source::Start(key) => match self.kids.start_by(key) {
                    By::Descriptor(fd) => Some(fd),
                    By::Now => None,
                    By::End => {
                        by_end.push((key, *want));
                        continue;
                    }
                },
                Source::Input(key) => self.kids.input(key),
                Source::Output(key) => self.kids.output(key),
                Source::Errors(key) => self.kids.errors(key),
                Source::Ends => Some(self.kids.ends()),
            };
            match fd {
                Some(fd) => by.push(poll::Want { name: Some(want.source), fd, read: want.read, write: want.write }),
                None => ready.push(*want), // it isn't there, and the call says so
            }
        }
        let left = until.map(|until| until.since(self.now()));
        let most = [left, self.kids.look_after(), (!ready.is_empty()).then_some(Duration::ZERO)].into_iter().flatten().min();
        let waited = poll::wait(&by, most);
        let mut stopped = false;
        match waited {
            Ok(those) => {
                for r in those {
                    match r.name {
                        None => stopped = true,
                        Some(Source::Ends) => {} // that is looked at below, whatever woke us
                        Some(source) => ready.push(Readiness { source, read: r.read, write: r.write }),
                    }
                }
            }
            Err(e) => {
                self.log.say(format_args!("waiting failed: {e}"));
                std::thread::sleep(Duration::from_millis(100)); // nothing would be gained by trying it all the time
            }
        }
        self.kids.reap_strays();
        match self.kids.look() {
            Ok(true) => ready.push(Readiness { source: Source::Ends, read: true, write: false }),
            Ok(false) => {}
            Err(e) => self.log.say(format_args!("who has ended couldn't be asked: {e}")),
        }
        ready.extend(by_end.into_iter().filter(|(key, _)| self.kids.may_have_ended(*key)).map(|(_, want)| want));
        (!stopped).then_some(ready)
    }
}

/// Every descriptor that the next holder needs, in the order that it gets them.
fn everything<'a>(links: &'a Links, kids: &'a Kids) -> impl Iterator<Item = (Owner, BorrowedFd<'a>)> {
    let first = [(Owner::Listener, links.listener()), (Owner::HolderLock, Some(links.own_lock())), (Owner::Lock, links.lock())];
    first.into_iter().filter_map(|(owner, fd)| Some((owner, fd?))).chain(kids.streams())
}

/// Whether a descriptor that came with a state can be what the state says. `ours`: it is to be this program's for good, and
/// isn't only shown to it.
fn is_what_it_is_said_to_be(owner: Owner, fd: &OwnedFd, state: &State, ours: bool) -> Result<(), &'static str> {
    let kind = rustix::fs::fstat(fd).map(|about| FileType::from_raw_mode(about.st_mode));
    let right = match owner {
        Owner::Listener => {
            let address = rustix::net::getsockname(fd).ok().and_then(|a| rustix::net::SocketAddrUnix::try_from(a).ok());
            address.is_some_and(|a| a.path_bytes() == Some(state.socket.as_bytes()))
        }
        Owner::HolderLock => lock::is_at(fd, &folder(&state.run_dir)) && (!ours || lock::is_ours(fd)),
        Owner::Lock => kind == Ok(FileType::RegularFile),
        Owner::Terminal(_) => rustix::pty::ptsname(fd, vec![]).is_ok(),
        Owner::Input(_) | Owner::Output(_) | Owner::Errors(_) => kind == Ok(FileType::Fifo),
    };
    if right { Ok(()) } else { Err("a descriptor that isn't what the state says") }
}

/// A clock that stands still while the machine sleeps, and that is the same one in every process.
#[cfg(target_os = "macos")]
const CLOCK: libc::clockid_t = libc::CLOCK_UPTIME_RAW;
#[cfg(not(target_os = "macos"))]
const CLOCK: libc::clockid_t = libc::CLOCK_MONOTONIC;

fn time_of(clock: libc::clockid_t) -> Moment {
    let mut now = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    // SAFETY: `now` is writable, and every kernel here has these clocks.
    unsafe { libc::clock_gettime(clock, &mut now) };
    Moment(now.tv_sec as u64 * 1_000_000_000 + now.tv_nsec as u64)
}

impl Clock for World {
    fn now(&self) -> Moment {
        time_of(CLOCK)
    }
}

impl LinksIo for World {
    type Descriptor = Sent;
    fn accept(&mut self) -> Accept {
        self.links.accept()
    }
    fn read_link(&mut self, link: LinkId, into: &mut [u8], along: &mut Vec<Sent>) -> Read {
        self.links.read(link, into, along)
    }
    fn write_link(&mut self, link: LinkId, bytes: &[u8]) -> Write {
        self.links.write(link, bytes, false)
    }
    fn close_link(&mut self, link: LinkId) {
        self.links.close(link);
    }
    #[cfg(target_os = "macos")]
    fn is_window(&mut self, link: LinkId) -> bool {
        let Some(token) = self.links.still_there(link) else { return false };
        let since = Instant::now();
        let asked = check::ask(&check::Question::Window(&token), since + CHECK_WAIT);
        self.log.say(format_args!("whether it is a window that asks: {asked:?}, after {} ms", since.elapsed().as_millis()));
        asked.is_ok()
    }
    /// No window runs there, and nothing about a program says that it is one.
    #[cfg(not(target_os = "macos"))]
    fn is_window(&mut self, _link: LinkId) -> bool {
        false
    }
    fn keep_lock(&mut self, lock: Sent) -> bool {
        self.links.keep_lock(lock)
    }
    fn has_lock(&self) -> bool {
        self.links.lock().is_some()
    }
    fn write_link_with_lock(&mut self, link: LinkId, bytes: &[u8]) -> Write {
        self.links.write(link, bytes, true)
    }
    fn stop_listening(&mut self) {
        self.links.stop_listening();
    }
}

impl Children for World {
    fn start(&mut self, key: ChildKey, launch: &Launch) {
        if let Err(e) = self.kids.start(key, launch, self.given) {
            self.log.say(format_args!("child {}: {e}", key.get()));
        }
    }
    fn started(&mut self, key: ChildKey) -> Started {
        self.kids.started(key)
    }
    fn write_input(&mut self, key: ChildKey, bytes: &[u8]) -> Write {
        self.kids.write_input(key, bytes)
    }
    fn close_input(&mut self, key: ChildKey) {
        self.kids.close_input(key);
    }
    fn read_output(&mut self, key: ChildKey, into: &mut [u8]) -> Read {
        self.kids.read_output(key, into)
    }
    fn read_errors(&mut self, key: ChildKey, into: &mut [u8]) -> Read {
        self.kids.read_errors(key, into)
    }
    fn output_waiting(&mut self, key: ChildKey) -> usize {
        self.kids.output_waiting(key)
    }
    fn resize(&mut self, key: ChildKey, size: Size) {
        self.kids.resize(key, size);
    }
    fn front(&mut self, key: ChildKey, started: Program) -> Front {
        self.kids.front(key, started)
    }
    fn signal(&mut self, key: ChildKey, signal: u8, whom: Whom) -> bool {
        self.kids.signal(key, signal, whom)
    }
    fn ended(&mut self) -> Option<ChildKey> {
        self.kids.ended()
    }
    fn reap(&mut self, key: ChildKey) -> Exit {
        self.kids.reap(key)
    }
    fn close(&mut self, key: ChildKey) {
        self.kids.close(key);
    }
    fn forget(&mut self, key: ChildKey) {
        self.kids.forget(key);
    }
}

impl Machine for World {
    fn random(&mut self, out: &mut [u8]) {
        for some in out.chunks_mut(256) {
            // SAFETY: `some` is writable for its length, which is the most that is given at once.
            let given = unsafe { libc::getentropy(some.as_mut_ptr().cast(), some.len()) };
            assert_eq!(given, 0, "nothing can be kept secret without it: {}", io::Error::last_os_error());
        }
    }
    fn has_previous_core(&self) -> bool {
        cores::has_previous(&self.data_dir)
    }
    fn start_core(&mut self, program: &str) -> Result<(), String> {
        let since = Instant::now();
        let started = cores::start(&self.run_dir, &self.data_dir, program, self.given, since + CHECK_WAIT)?;
        self.log.say(format_args!("{} launches a core (checked and started in {} ms)", started.display(), since.elapsed().as_millis()));
        Ok(())
    }
    fn upgrade(&mut self, program: &str, core: Versions, state: &State) -> Upgraded {
        self.do_upgrade(program, core, state)
    }
    fn log(&mut self, line: Arguments<'_>) {
        self.log.say(line);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// If this machine has never slept, both clocks say the same, and this says nothing.
    #[test]
    fn its_clock_stands_still_while_the_machine_sleeps() {
        let asleep_too = if cfg!(target_os = "macos") {
            libc::CLOCK_MONOTONIC_RAW // the other one there is corrected by the time of day, and can be behind
        } else {
            7 /* CLOCK_BOOTTIME */
        };
        // what the kernel says of its time awake in another way: std's clock is that one on both systems
        let (ours, since) = (time_of(CLOCK), Instant::now());
        std::thread::sleep(Duration::from_millis(20));
        let (went, went_there) = (time_of(CLOCK).since(ours), since.elapsed());
        assert!(went.abs_diff(went_there) < Duration::from_millis(15), "{went:?} and {went_there:?}");
        assert!(ours <= time_of(asleep_too));
        assert_ne!(CLOCK, asleep_too);
    }
}
