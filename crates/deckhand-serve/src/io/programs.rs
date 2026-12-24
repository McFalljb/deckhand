//! The programs that a worker has to do with ([`Outside`](deckhand_core::engine::io::Outside)): one that only looks, which it runs
//! to its end, and one that is to be gone.

use std::{
    os::unix::process::ExitStatusExt,
    process::Command,
    sync::atomic::AtomicBool,
    thread::sleep,
    time::{Duration, Instant},
};

use deckhand_core::{engine::io::ProcessId, launch::Looked};
use deckhand_files::program::{self, RunError, RunLimits};
use deckhand_holder_wire::launch::Launch;
use deckhand_os::process::{Life, born, group_cpu, is_taken, life, signal, signal_group};
use deckhand_protocol::{
    activity::Exit,
    error::{ErrorCode, Refusal},
};
use rustix::process::{Pid, getpgid};

/// What counts of each output.
const SAYS_MOST: usize = 1 << 20;
/// Between asking a program to end and killing it.
const ASKED: Duration = Duration::from_secs(5);
/// And until it is gone then: one that waits for a dead disk takes as long as that does.
const KILLED: Duration = Duration::from_secs(2);

/// Until it ends, or `stop`: how long it may take, the engine knows.
pub fn look(launch: &Launch, stop: &AtomicBool) -> Result<Looked, Refusal> {
    let (program, args) = launch.argv.split_first().expect("a launch has a program");
    let name = program.rsplit('/').next().unwrap_or_default();
    let mut command = Command::new(program);
    command.args(args).current_dir(&launch.cwd).env_clear().envs(launch.env.iter().filter_map(|variable| variable.split_once('=')));
    let limits = RunLimits { time: Duration::MAX, grace: Duration::ZERO, output: SAYS_MOST };
    let ended = program::look(command, limits, stop).map_err(|why| match why {
        RunError::Stopped => Refusal::new(ErrorCode::Cancelled, format!("{name} was stopped.")),
        why => Refusal::new(ErrorCode::ProgramFailed, format!("{name} can't be run: {why}.")),
    })?;
    let exit = ended.status.code().map(Exit::Code).or_else(|| ended.status.signal().map(Exit::Signal)).expect("it has ended");
    Ok(Looked { exit, out: ended.out, err: ended.err })
}

/// Ends it and its process group.
pub fn end(program: ProcessId) -> Result<(), Refusal> {
    end_within(program, ASKED)
}
fn end_within(program: ProcessId, asked: Duration) -> Result<(), Refusal> {
    let Some(it) = It::find(program)? else { return Ok(()) };
    for (signal, within) in [(libc::SIGTERM, asked), (libc::SIGKILL, KILLED)] {
        it.gets(signal);
        if it.is_gone_within(within) {
            return Ok(());
        }
    }
    Err(Refusal::new(ErrorCode::Busy, "Something of the program is still there, though it was killed."))
}

/// This very process, as long as anything of it is left.
struct It {
    pid: Pid,
    born: u64,
    /// It leads one of its own. In somebody else's, only it is meant.
    has_group: bool,
}
impl It {
    /// `None`: it isn't there any more.
    fn find(program: ProcessId) -> Result<Option<Self>, Refusal> {
        let unknown = || Refusal::new(ErrorCode::Busy, "Nobody can tell whether the program still runs.");
        // (one whose beginning isn't known could be any later one)
        let pid = i32::try_from(program.pid).ok().and_then(Pid::from_raw).filter(|_| program.started != 0).ok_or_else(unknown)?;
        match life(pid, program.started) {
            Life::Ended => Ok(None),
            Life::Unknown => Err(unknown()),
            Life::Runs => Ok(Some(Self { pid, born: program.started, has_group: getpgid(Some(pid)) == Ok(pid) })),
        }
    }
    fn is_left(&self) -> bool {
        // (nobody gets its number while somebody is in its group. So if another one has it, nobody is)
        let is_its_own = || born(self.pid) == Some(self.born) || !is_taken(self.pid);
        life(self.pid, self.born) != Life::Ended || self.has_group && is_its_own() && group_cpu(self.pid).is_some()
    }
    fn is_gone_within(&self, time: Duration) -> bool {
        let begun = Instant::now();
        while self.is_left() {
            if begun.elapsed() >= time {
                return false;
            }
            sleep(Duration::from_millis(20));
        }
        true
    }
    fn gets(&self, number: i32) {
        if self.is_left() {
            // (it fails if it has just ended)
            let _ = if self.has_group { signal_group(self.pid, number) } else { signal(self.pid, number) };
        }
    }
}

#[cfg(test)]
mod tests;
