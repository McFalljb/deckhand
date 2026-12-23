//! One run of a program with an end: in time, in output, and with everything that it started.

use super::{GitError, Output};
use process_wrap::std::{ChildWrapper, CommandWrap, ProcessGroup};
use rustix::{
    event::{PollFd, PollFlags, Timespec, poll},
    io::ioctl_fionbio,
    process::{Pid, Signal, WaitId, WaitIdOptions, kill_process_group, waitid},
};
use std::{
    io::{self, Read, Write},
    process::{Command, ExitStatus, Stdio},
    sync::atomic::{AtomicBool, Ordering::Relaxed},
    time::{Duration, Instant},
};

/// How long `git` may take and how much it may say.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct RunLimits {
    pub time: Duration,
    /// Between asking it to end, when it removes its locks, and ending it.
    pub grace: Duration,
    pub output: usize,
}

/// Of what it says is wrong, for a message to the user.
const ERRORS: usize = 16 * 1024;

/// A program that leads its own process group. Its number stays its own until it is waited for, which only happens
/// after the whole group was killed ([`Self::finish`]), so no signal can reach a stranger.
struct Running {
    child: Box<dyn ChildWrapper>,
    pid: Pid,
    was_waited_for: bool,
}

impl Running {
    fn has_ended(&self) -> io::Result<bool> {
        Ok(waitid(WaitId::Pid(self.pid), WaitIdOptions::EXITED | WaitIdOptions::NOHANG | WaitIdOptions::NOWAIT)?.is_some())
    }

    fn signal(&self, signal: Signal) {
        assert!(!self.was_waited_for, "a number that was given back is nobody's to signal");
        // (it fails if none of them runs any more)
        let _ = kill_process_group(self.pid, signal);
    }

    fn end(&self, grace: Duration) {
        self.signal(Signal::TERM);
        let start = Instant::now();
        while start.elapsed() < grace && matches!(self.has_ended(), Ok(false)) {
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// Kills what is left of the group and waits for the program, once. One that has ended keeps its exit code.
    fn finish(&mut self) -> io::Result<ExitStatus> {
        self.signal(Signal::KILL);
        self.was_waited_for = true;
        self.child.wait()
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        if !self.was_waited_for {
            // (nothing can be done about one that can't be waited for)
            let _ = self.finish();
        }
    }
}

/// Reads what is there without waiting, up to one byte more than `most`, and then drops the rest if `is_cut`.
/// Says whether there may be more later. A pipe holds less than what one call reads, and a program that never
/// stops writing can't keep it here.
fn read_some(from: &mut impl Read, into: &mut Vec<u8>, most: usize, is_cut: bool) -> io::Result<bool> {
    let mut buffer = [0; 16 * 1024];
    for _ in 0..128 {
        if into.len() > most && !is_cut {
            break;
        }
        match from.read(&mut buffer) {
            Ok(0) => return Ok(false),
            Ok(count) => into.extend_from_slice(&buffer[..count.min((most + 1).saturating_sub(into.len()))]),
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => return Ok(true),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
    Ok(true)
}

pub(super) fn run(mut command: Command, mut input: &[u8], limits: RunLimits, stop: &AtomicBool) -> Result<Output, GitError> {
    let start = Instant::now();
    command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let child = CommandWrap::from(command).wrap(ProcessGroup::leader()).spawn()?;
    let pid = i32::try_from(child.id()).ok().and_then(Pid::from_raw).ok_or_else(|| io::Error::from(io::ErrorKind::InvalidData))?;
    let mut running = Running { child, pid, was_waited_for: false };
    let (mut stdin, mut stdout, mut stderr) = (running.child.stdin().take(), running.child.stdout().take(), running.child.stderr().take());
    stdin.as_ref().map(|pipe| ioctl_fionbio(pipe, true)).transpose().map_err(io::Error::from)?;
    stdout.as_ref().map(|pipe| ioctl_fionbio(pipe, true)).transpose().map_err(io::Error::from)?;
    stderr.as_ref().map(|pipe| ioctl_fionbio(pipe, true)).transpose().map_err(io::Error::from)?;
    let (mut bytes, mut errors) = (Vec::new(), Vec::new());
    loop {
        // (asked before the last read: then all that it said is there, and nobody waits for what it left behind)
        let has_ended = running.has_ended()?;
        if let Some(pipe) = &mut stdin {
            match pipe.write(input) {
                Ok(count) => input = &input[count..],
                Err(error) if matches!(error.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted) => {}
                Err(_) => input = &[], // (it doesn't want to read more)
            }
            if input.is_empty() {
                stdin = None;
            }
        }
        if let Some(pipe) = &mut stdout
            && !read_some(pipe, &mut bytes, limits.output, false)?
        {
            stdout = None;
        }
        if let Some(pipe) = &mut stderr
            && !read_some(pipe, &mut errors, ERRORS, true)?
        {
            stderr = None;
        }
        let why = if bytes.len() > limits.output {
            GitError::TooMuch
        } else if has_ended {
            break;
        } else if stop.load(Relaxed) {
            GitError::Stopped
        } else if start.elapsed() >= limits.time {
            GitError::TimedOut
        } else {
            let mut pipes = Vec::with_capacity(3);
            pipes.extend(stdin.as_ref().map(|pipe| PollFd::new(pipe, PollFlags::OUT)));
            pipes.extend(stdout.as_ref().map(|pipe| PollFd::new(pipe, PollFlags::IN)));
            pipes.extend(stderr.as_ref().map(|pipe| PollFd::new(pipe, PollFlags::IN)));
            // (once it has closed them all it is about to end)
            let wait = if pipes.is_empty() { 1 } else { 20 };
            match poll(&mut pipes, Some(&Timespec { tv_sec: 0, tv_nsec: wait * 1_000_000 })) {
                Ok(_) | Err(rustix::io::Errno::INTR) => continue,
                Err(error) => return Err(io::Error::from(error).into()),
            }
        };
        running.end(limits.grace);
        return Err(why);
    }
    errors.truncate(ERRORS);
    let code = running.finish()?.code().ok_or(GitError::Killed)?;
    Ok(Output { bytes, code, errors: String::from_utf8_lossy(&errors).into_owned() })
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_program_that_never_stops_writing_cannot_keep_the_reader() {
        let mut errors = Vec::new();
        assert!(super::read_some(&mut std::io::repeat(1), &mut errors, 10, true).unwrap());
        assert_eq!(errors.len(), 11);
    }
}
