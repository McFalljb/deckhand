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
use deckhand_os::process::{Life, born, group_life, life, signal, signal_group};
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

/// Ends it and its process group. `Ok`: it is surely gone, whoever ended it. Whatever can't be told is an error.
pub fn end(program: ProcessId) -> Result<(), Refusal> {
    // (one whose beginning isn't known could be any later one)
    let pid = i32::try_from(program.pid).ok().and_then(Pid::from_raw).filter(|_| program.started != 0).ok_or_else(not_known)?;
    let group = getpgid(Some(pid));
    match life(pid, program.started) {
        Life::Ended => Ok(()),
        Life::Unknown => Err(not_known()),
        // (it still runs, so that was its own group)
        Life::Runs => end_it(&It { pid, born: program.started, has_group: group.map_err(|_| not_known())? == pid }, [ASKED, KILLED]),
    }
}
fn not_known() -> Refusal {
    Refusal::new(ErrorCode::Busy, "Nobody can tell whether the program still runs.")
}

/// Something that can be ended.
trait Ends {
    fn life(&self) -> Life;
    /// It can fail, and then `life` says how it stands.
    fn gets(&self, signal: i32);
}
fn end_it(it: &impl Ends, [asked, killed]: [Duration; 2]) -> Result<(), Refusal> {
    for (signal, within) in [(libc::SIGTERM, asked), (libc::SIGKILL, killed)] {
        // (one that can't be looked at may be somebody else's)
        if it.life() == Life::Runs {
            it.gets(signal);
        }
        let begun = Instant::now();
        while begun.elapsed() < within {
            // (nobody looks once more: from now on its number can be anybody's)
            if it.life() == Life::Ended {
                return Ok(());
            }
            sleep(Duration::from_millis(20));
        }
    }
    Err(Refusal::new(ErrorCode::Busy, "Something of the program may still be there, though it was to be killed."))
}

/// This very process, and all of its group.
struct It {
    pid: Pid,
    born: u64,
    /// It leads one of its own. In somebody else's, only it is meant.
    has_group: bool,
}
impl Ends for It {
    fn life(&self) -> Life {
        match life(self.pid, self.born) {
            // (nobody gets its number while somebody is in its group. So if another one has it, nobody is)
            Life::Ended if self.has_group && born(self.pid).is_none_or(|born| born == self.born) => group_life(self.pid),
            its => its,
        }
    }
    fn gets(&self, number: i32) {
        let _ = if self.has_group { signal_group(self.pid, number) } else { signal(self.pid, number) };
    }
}

#[cfg(test)]
mod tests;
