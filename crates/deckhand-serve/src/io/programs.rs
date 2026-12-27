//! The programs that a worker has to do with ([`Outside`](deckhand_core::engine::io::Outside)): one that only looks, which it runs
//! to its end, and one that is to be gone.

use std::{
    ffi::OsStr,
    os::unix::process::ExitStatusExt,
    path::Path,
    sync::atomic::{AtomicBool, Ordering::Relaxed},
    thread::sleep,
    time::{Duration, Instant},
};

use deckhand_core::{
    engine::io::{Lives, ProcessId},
    launch::Looked,
};
use deckhand_files::program::{self, RunError, RunLimits};
use deckhand_holder_wire::launch::Launch;
use deckhand_os::process::{self, Life, born, group_life, life, signal, signal_group};
use deckhand_protocol::{
    activity::Exit,
    error::{ErrorCode, Refusal},
};
use rustix::process::{Pid, getpgid};

/// What counts of each output. (A login shell says all of the user's environment, and whatever else its files print.)
const SAYS_MOST: usize = 4 << 20;
/// Between asking a program to end and killing it.
const ASKED: Duration = Duration::from_secs(5);
/// And until it is gone then: one that waits for a dead disk takes as long as that does.
const KILLED: Duration = Duration::from_secs(2);

/// Until it ends, or `stop`: how long it may take, the engine knows.
pub fn look(launch: &Launch, stop: &AtomicBool) -> Result<Looked, Refusal> {
    let (program, args) = launch.argv.split_first().expect("a launch has a program");
    let name = program.rsplit('/').next().unwrap_or_default();
    let args: Vec<_> = args.iter().map(OsStr::new).collect();
    let env: Vec<_> = launch.env.iter().filter_map(|variable| variable.split_once('=')).map(|(name, is)| (name, OsStr::new(is))).collect();
    let limits = RunLimits { time: Duration::MAX, grace: Duration::ZERO, output: SAYS_MOST };
    let is_stopped = || stop.load(Relaxed);
    let ended = if is_stopped() { Err(RunError::Stopped) } else { program::look(Path::new(program), &args, &env, Path::new(&launch.cwd), limits, &is_stopped) };
    let ended = ended.map_err(|why| match why {
        RunError::Stopped => Refusal::new(ErrorCode::Cancelled, format!("{name} was stopped.")),
        why => Refusal::new(ErrorCode::ProgramFailed, format!("{name} can't be run: {why}.")),
    })?;
    let exit = ended.status.code().map(Exit::Code).or_else(|| ended.status.signal().map(Exit::Signal)).expect("it has ended");
    Ok(Looked { exit, out: ended.out, err: ended.err, cut: ended.cut })
}

/// Ends it and its process group. `Ok`: it is surely gone, whoever ended it. Whatever can't be told is an error.
pub fn end(program: ProcessId) -> Result<(), Refusal> {
    // (one whose beginning isn't known could be any later one)
    let pid = i32::try_from(program.pid).ok().and_then(Pid::from_raw).filter(|_| program.started != 0).ok_or_else(not_known)?;
    end_it(&It { pid, born: program.started, group: getpgid(Some(pid)).ok() }, [ASKED, KILLED])
}
fn not_known() -> Refusal {
    Refusal::new(ErrorCode::Busy, "Nobody can tell whether the program still runs.")
}

/// Every one that lives.
pub fn all() -> Result<Vec<Lives>, Refusal> {
    let all = process::all().map_err(|why| Refusal::new(ErrorCode::Busy, format!("Nobody can tell which programs run: {why}.")))?;
    Ok(all.into_iter().map(|it| Lives { id: ProcessId { pid: it.pid, started: it.born }, parent: it.parent, group: it.group, cpu: it.cpu }).collect())
}

/// Something that can be ended.
trait Ends {
    /// Of the program alone.
    fn own_life(&self) -> Life;
    /// Of all that is to be gone.
    fn life(&self) -> Life;
    /// It can fail, and then `life` says how it stands.
    fn gets(&self, signal: i32);
}
fn end_it(it: &impl Ends, [asked, killed]: [Duration; 2]) -> Result<(), Refusal> {
    match it.own_life() {
        // (and whose group that is now, nobody knows)
        Life::Ended => return Ok(()),
        Life::Unknown => return Err(not_known()),
        Life::Runs => {}
    }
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
    /// Which one it was in before the first look. `None`: that can't be told.
    group: Option<Pid>,
}
impl It {
    /// In somebody else's group only it is meant.
    fn has_group(&self) -> bool {
        self.group == Some(self.pid)
    }
}
impl Ends for It {
    fn own_life(&self) -> Life {
        match life(self.pid, self.born) {
            Life::Runs if self.group.is_none() => Life::Unknown,
            its => its,
        }
    }
    fn life(&self) -> Life {
        let its = life(self.pid, self.born);
        if its != Life::Ended || !self.has_group() {
            return its;
        }
        let all = group_life(self.pid);
        // (nobody gets its number while somebody is in its group. So if another one has it by now, nobody of its own is left, and
        // what was seen is the other one's)
        if born(self.pid).is_some_and(|born| born != self.born) { Life::Ended } else { all }
    }
    fn gets(&self, number: i32) {
        let _ = if self.has_group() { signal_group(self.pid, number) } else { signal(self.pid, number) };
    }
}

#[cfg(test)]
mod tests;
