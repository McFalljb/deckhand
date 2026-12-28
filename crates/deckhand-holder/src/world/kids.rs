//! The children as processes and descriptors, by the keys the holder gave them: how a start went, what they read and
//! write, what is in front, signals, and ends.

use std::collections::BTreeMap;
use std::io;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};

use deckhand_holder_wire::ChildKey;
use deckhand_holder_wire::io::{Exit, Read, Started, Write};
use deckhand_holder_wire::launch::{Kind, Launch, Size};
use deckhand_holder_wire::message::Whom;
use deckhand_holder_wire::record::{File, Front, Program, Step};
use deckhand_holder_wire::state::Owner;
use deckhand_os::process::{self, Life};
use deckhand_os::pty;
use rustix::process::Pid;

use super::ended::Ended;
use super::given::Given;
use super::start::{self, Came, Streams, WORDS_MOST};

/// The highest signal there is.
const SIGNALS: u8 = if cfg!(target_os = "macos") { 31 } else { 64 };

#[derive(Debug)]
enum Stage {
    /// It is on its way, and says how that goes.
    Starting {
        words: OwnedFd,
        said: Vec<u8>,
    },
    /// It never ran. If there was a process, that has to be reaped.
    Failed(Step, i32),
    Ran(Program),
}

#[derive(Debug)]
struct Kid {
    kind: Kind,
    /// `None`: there never was one.
    process: Option<Pid>,
    /// When that began, or 0.
    born: u64,
    /// This process is its parent, and nobody else can reap it.
    ours: bool,
    /// It has ended, and if it was ours, it was reaped. Its number may be anybody's.
    gone: bool,
    stage: Stage,
    streams: Streams,
}

pub(super) struct Kids {
    all: BTreeMap<ChildKey, Kid>,
    ended: Ended,
}

/// What a source of a child's is waited for by.
pub(super) enum By<'a> {
    Descriptor(BorrowedFd<'a>),
    /// It is known already.
    Now,
    /// The end of its process.
    End,
}

impl Kids {
    pub fn new() -> io::Result<Self> {
        Ok(Self { all: BTreeMap::new(), ended: Ended::new()? })
    }

    /// Never fails: what went wrong is what [`Self::started`] says. The answer is for the log.
    pub fn start(&mut self, key: ChildKey, launch: &Launch, given: Given, run_dir: &str, data_dir: &str) -> io::Result<()> {
        let begun = start::begin(key, launch, given, run_dir, data_dir);
        let (kid, told) = match begun {
            Ok(begun) => {
                let born = begun.born;
                let stage = Stage::Starting { words: begun.words, said: vec![] };
                let watched = self.ended.watch(key, begun.pid);
                (Kid { kind: launch.kind(), process: Some(begun.pid), born, ours: true, gone: false, stage, streams: begun.streams }, watched)
            }
            Err(e) => {
                let errno = e.raw_os_error().unwrap_or(if e.kind() == io::ErrorKind::ResourceBusy { libc::EBUSY } else { libc::EINVAL });
                (Kid { kind: launch.kind(), process: None, born: 0, ours: true, gone: true, stage: Stage::Failed(Step::Prepare, errno), streams: Streams::default() }, Err(e))
            }
        };
        self.all.insert(key, kid);
        told
    }

    /// One that another holder started, with what came along of it. `ours`: in this very process.
    pub fn take_over(&mut self, key: ChildKey, kind: Kind, program: Program, runs: bool, ours: bool) -> io::Result<()> {
        let pid = Pid::from_raw(program.pid).ok_or(io::ErrorKind::InvalidInput)?;
        self.all.insert(key, Kid { kind, process: Some(pid), born: program.born, ours, gone: !runs, stage: Stage::Ran(program), streams: Streams::default() });
        if !runs {
            return Ok(());
        }
        let watched = self.ended.watch(key, pid);
        // One that isn't ours may have ended before it was watched, and its number may be anybody's by now
        if !ours && program.born != 0 && process::born(pid).is_some_and(|born| born != program.born) {
            self.ended.is_another(key, pid);
        }
        watched
    }
    /// `None`: there is no such child.
    pub fn give_stream(&mut self, owner: Owner, fd: OwnedFd) -> Option<()> {
        let (key, place): (_, fn(&mut Streams) -> &mut Option<OwnedFd>) = match owner {
            Owner::Terminal(key) => (key, |s| &mut s.terminal),
            Owner::Input(key) => (key, |s| &mut s.input),
            Owner::Output(key) => (key, |s| &mut s.output),
            Owner::Errors(key) => (key, |s| &mut s.errors),
            Owner::Listener | Owner::HolderLock | Owner::Lock => return None,
        };
        *place(&mut self.all.get_mut(&key)?.streams) = Some(fd);
        Some(())
    }
    /// Everything that the next holder needs, but how they are.
    pub fn streams(&self) -> impl Iterator<Item = (Owner, BorrowedFd<'_>)> {
        self.all.iter().flat_map(|(key, kid)| {
            let Streams { terminal, input, output, errors } = &kid.streams;
            let all = [(Owner::Terminal(*key), terminal), (Owner::Input(*key), input), (Owner::Output(*key), output), (Owner::Errors(*key), errors)];
            all.into_iter().filter_map(|(owner, fd)| Some((owner, fd.as_ref()?.as_fd())))
        })
    }

    // ---- waiting

    pub fn ends(&self) -> BorrowedFd<'_> {
        self.ended.as_fd()
    }
    pub fn look_after(&self) -> Option<std::time::Duration> {
        self.ended.look_after()
    }
    /// Whether somebody may have ended.
    pub fn look(&mut self) -> io::Result<bool> {
        self.ended.look()
    }
    /// Service writers, a keeper that ended late, or adopted orphans in a container. They
    /// aren't session children, and none needs a signal or a descriptor kept over upgrades.
    /// `true`: the budget ran out, so poll once without sleeping.
    pub fn reap_strays(&self, log: &mut super::log::Log) -> bool {
        for _ in 0..64 {
            let Some(stray) = process::unreaped() else { return false };
            let is_ours = self.all.values().any(|kid| !kid.gone && kid.process == Some(stray));
            if is_ours {
                return false; // it is told soon, and others are looked for after it
            }
            let Ok(Some(exit)) = process::reap(stray) else { return false };
            if exit.signal.is_some() || exit.code != Some(0) {
                // Even after exec, when there is no record of which helper this was.
                log.say(format_args!("helper or orphan {} ended unexpectedly ({exit:?}); if a service log writer, buffered output may be lost", stray.as_raw_nonzero()));
            }
        }
        true
    }
    pub fn may_have_ended(&self, key: ChildKey) -> bool {
        self.ended.is_asked_about(key)
    }

    pub fn start_by(&self, key: ChildKey) -> By<'_> {
        match self.all.get(&key) {
            Some(Kid { stage: Stage::Starting { words, .. }, .. }) => By::Descriptor(words.as_fd()),
            Some(Kid { stage: Stage::Failed(..), process: Some(_), .. }) => By::End,
            _ => By::Now,
        }
    }
    pub fn input(&self, key: ChildKey) -> Option<BorrowedFd<'_>> {
        let streams = &self.all.get(&key)?.streams;
        streams.terminal.as_ref().or(streams.input.as_ref()).map(AsFd::as_fd)
    }
    pub fn output(&self, key: ChildKey) -> Option<BorrowedFd<'_>> {
        let streams = &self.all.get(&key)?.streams;
        streams.terminal.as_ref().or(streams.output.as_ref()).map(AsFd::as_fd)
    }
    pub fn errors(&self, key: ChildKey) -> Option<BorrowedFd<'_>> {
        self.all.get(&key)?.streams.errors.as_ref().map(AsFd::as_fd)
    }

    // ---- its process

    pub fn started(&mut self, key: ChildKey) -> Started {
        let Some(kid) = self.all.get_mut(&key) else { return Started::Failed { step: Step::Prepare, errno: 0 } };
        kid.hear();
        match &kid.stage {
            Stage::Starting { .. } => Started::Waiting,
            Stage::Ran(program) => Started::Running(*program),
            Stage::Failed(step, errno) => {
                let failed = Started::Failed { step: *step, errno: *errno };
                // An error: it isn't there to be reaped any more
                if kid.process.is_some_and(|process| matches!(process::reap(process), Ok(None))) {
                    return Started::Waiting;
                }
                self.forget(key);
                failed
            }
        }
    }

    pub fn ended(&mut self) -> Option<ChildKey> {
        while let Some((key, told)) = self.ended.next() {
            let Some(kid) = self.all.get_mut(&key) else { continue };
            kid.hear();
            // One that never ran isn't named here, but by `started`. One that says nothing yet and has ended says it soon
            if kid.gone || !matches!(kid.stage, Stage::Ran(_)) {
                continue;
            }
            let Some(process) = kid.process else { continue };
            // (an error: it isn't there any more)
            let has_ended = if kid.ours { process::ended(process).map_or(true, |exit| exit.is_some()) } else { told || process::life(process, kid.born) == Life::Ended };
            if has_ended {
                return Some(key);
            }
        }
        None
    }
    pub fn reap(&mut self, key: ChildKey) -> Exit {
        let Some(kid) = self.all.get_mut(&key).filter(|kid| !kid.gone) else { return Exit::default() };
        // (nobody can say how one ended that isn't there any more)
        let ours = kid.process.filter(|_| kid.ours).map(|process| process::reap(process).ok().flatten().unwrap_or_default());
        let exit = ours.unwrap_or_else(|| self.ended.told(key));
        kid.gone = true;
        self.ended.forget(key, kid.process);
        Exit { code: exit.code, signal: exit.signal }
    }

    /// `false`: there is no such signal.
    pub fn signal(&self, key: ChildKey, signal: u8, whom: Whom) -> bool {
        if !(1..=SIGNALS).contains(&signal) {
            return false;
        }
        let Some(kid) = self.all.get(&key).filter(|kid| !kid.gone) else { return true };
        let Some(process) = kid.process else { return true };
        let (signal, group) = (i32::from(signal), whom == Whom::Group);
        let by_number = || if group { process::signal_group(process, signal) } else { process::signal(process, signal) };
        let _ = if kid.ours {
            // It keeps its number until it is reaped, whether it has ended or not. One that was just forked leads no group yet, and
            // nobody else is with it
            by_number().or_else(|e| if group && e.raw_os_error() == Some(libc::ESRCH) { process::signal(process, signal) } else { Err(e) })
        } else {
            // Somebody else reaps it, and its number may be free by now, or another's. Linux names its group all the same. On macOS
            // there is only the number: if a process has it, nobody is left in this group. One way to a stranger remains: between its
            // end and now the group emptied, the number was given out anew, to one that led a group of its own, and that one is gone,
            // too, but not its group
            let is_its_own = || kid.born != 0 && (process::born(process) == Some(kid.born) || group && !process::is_taken(process));
            self.ended.signal(key, process, signal, group).unwrap_or_else(|| if is_its_own() { by_number() } else { Ok(()) })
        };
        true
    }

    pub fn front(&self, key: ChildKey, started: Program) -> Front {
        let Some(terminal) = self.all.get(&key).and_then(|kid| kid.streams.terminal.as_ref()) else { return Front::default() };
        let group = pty::front(terminal).map_or(0, |group| group.as_raw_nonzero().get());
        let runs = Pid::from_raw(started.pid).and_then(file_of);
        Front { group, own: group == started.pid, same_program: started.file.is_some() && runs == started.file, line_editing: pty::line_editing(terminal) }
    }

    pub fn resize(&self, key: ChildKey, size: Size) {
        if let Some(terminal) = self.all.get(&key).and_then(|kid| kid.streams.terminal.as_ref()) {
            let _ = pty::resize(terminal, start::size(size));
        }
    }

    // ---- its streams

    pub fn write_input(&self, key: ChildKey, bytes: &[u8]) -> Write {
        let Some(input) = self.input(key) else { return Write::Gone };
        loop {
            return match rustix::io::write(input, bytes) {
                Ok(count) => Write::Took(count),
                Err(rustix::io::Errno::INTR) => continue,
                Err(rustix::io::Errno::AGAIN) => Write::Took(0),
                Err(_) => Write::Gone,
            };
        }
    }
    pub fn close_input(&mut self, key: ChildKey) {
        if let Some(kid) = self.all.get_mut(&key) {
            kid.streams.input = None;
        }
    }
    pub fn read_output(&self, key: ChildKey, into: &mut [u8]) -> Read {
        read(self.output(key), into)
    }
    pub fn read_errors(&self, key: ChildKey, into: &mut [u8]) -> Read {
        read(self.errors(key), into)
    }
    pub fn output_waiting(&self, key: ChildKey) -> usize {
        self.output(key).and_then(|output| rustix::io::ioctl_fionread(output).ok()).and_then(|n| usize::try_from(n).ok()).unwrap_or(0)
    }

    pub fn close(&mut self, key: ChildKey) {
        if let Some(kid) = self.all.get_mut(&key) {
            kid.streams = Streams::default();
        }
    }
    pub fn forget(&mut self, key: ChildKey) {
        let process = self.all.remove(&key).and_then(|kid| kid.process);
        self.ended.forget(key, process);
    }

    /// Those that still run.
    pub fn running(&self) -> Vec<(ChildKey, Kind)> {
        self.all.iter().filter(|(_, kid)| !kid.gone).map(|(key, kid)| (*key, kid.kind)).collect()
    }
    pub fn kind(&self, key: ChildKey) -> Option<Kind> {
        self.all.get(&key).map(|kid| kid.kind)
    }
}

impl Kid {
    /// Reads what it says about its start, if it is starting, and what follows from that.
    fn hear(&mut self) {
        let Stage::Starting { words, said } = &mut self.stage else { return };
        let mut word = [0; WORDS_MOST];
        loop {
            match read(Some(words.as_fd()), &mut word) {
                Read::Bytes(count) => said.extend(&word[..count]),
                Read::Nothing => return,
                Read::End | Read::Stranger => break,
            }
        }
        self.stage = match (start::came(said), self.process) {
            (Came::Ran(file), Some(process)) => Stage::Ran(Program { pid: process.as_raw_nonzero().get(), born: self.born, file: file.or_else(|| file_of(process)).map(what_it_becomes) }),
            (Came::Ran(_), None) => unreachable!("only a process can say that"),
            (Came::Failed(step, errno), _) => {
                self.streams = Streams::default();
                Stage::Failed(step, errno)
            }
        };
    }
}

fn file_of(process: Pid) -> Option<File> {
    process::program(process).map(|(device, inode)| File { device, inode })
}

/// macOS's `/bin/sh` only looks up which shell it is to be, and becomes that one. So it is taken for that from the start, or
/// it would never count as the program that was started.
#[cfg(target_os = "macos")]
fn what_it_becomes(file: File) -> File {
    use std::os::unix::fs::MetadataExt;
    let of = |path: &str| std::fs::metadata(path).ok().map(|it| File { device: it.dev(), inode: it.ino() });
    if Some(file) == of("/bin/sh") { of("/private/var/select/sh").unwrap_or(file) } else { file }
}
#[cfg(not(target_os = "macos"))]
fn what_it_becomes(file: File) -> File {
    file
}

fn read(from: Option<BorrowedFd<'_>>, into: &mut [u8]) -> Read {
    let Some(from) = from else { return Read::End };
    loop {
        return match rustix::io::read(from, &mut *into) {
            Ok(0) => Read::End,
            Ok(count) => Read::Bytes(count),
            Err(rustix::io::Errno::INTR) => continue,
            Err(rustix::io::Errno::AGAIN) => Read::Nothing,
            Err(_) => Read::End, // Linux says EIO when nobody has a terminal's other end any more
        };
    }
}

#[cfg(test)]
mod tests {
    use std::process::{Command, Stdio};

    use super::*;

    /// It ended before this holder could watch it, and its number was given to somebody else.
    #[test]
    fn a_stranger_with_the_number_of_an_adopted_child_is_left_alone() {
        let mut stranger = Command::new("/bin/cat").stdin(Stdio::piped()).spawn().unwrap();
        let pid = Pid::from_child(&stranger);
        let (mut kids, key) = (Kids::new().unwrap(), ChildKey::new(1).unwrap());
        let born = process::born(pid).unwrap() - 1;
        kids.take_over(key, Kind::Stdio, Program { pid: stranger.id() as i32, born, file: None }, true, false).unwrap();
        kids.signal(key, libc::SIGKILL as u8, Whom::Process);
        kids.signal(key, libc::SIGKILL as u8, Whom::Group);
        assert!(kids.look().unwrap());
        assert_eq!(kids.ended(), Some(key), "our child's end, of which nothing is known");
        kids.signal(key, libc::SIGKILL as u8, Whom::Group);
        assert_eq!(kids.reap(key), Exit::default());
        assert_eq!((kids.ended(), kids.look().unwrap(), kids.look_after()), (None, false, None));
        std::thread::sleep(std::time::Duration::from_millis(50));
        assert_eq!(stranger.try_wait().unwrap(), None);
        drop(stranger.stdin.take());
        assert!(stranger.wait().unwrap().success());
    }
}
