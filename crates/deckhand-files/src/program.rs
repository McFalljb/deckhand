//! One run of a program with an end: in time, in output, and with everything that it started.

use crate::acts::Gate;
use deckhand_os::start::Start;
use process_wrap::std::{CommandWrap, ProcessGroup};
use rustix::{
    event::{PollFd, PollFlags, Timespec, poll},
    fs::{Access, access},
    io::ioctl_fionbio,
    process::{Pid, Signal, WaitId, WaitIdOptions, WaitOptions, kill_process_group, waitid, waitpid},
};
use std::{
    collections::BTreeMap,
    ffi::OsStr,
    fmt,
    fs::File,
    io::{self, PipeReader, PipeWriter, Read, Write},
    os::{fd::AsFd, unix::process::ExitStatusExt},
    path::{Path, PathBuf},
    process::{ChildStdin, Command, ExitStatus, Stdio},
    time::{Duration, Instant},
};

/// How a program came to its end, and the start of what it said.
#[derive(Debug)]
pub struct Ended {
    pub status: ExitStatus,
    pub out: Vec<u8>,
    pub err: Vec<u8>,
    /// It said more than `out` has.
    pub cut: bool,
}

/// How something came to its end that was begun. Whatever it says, a part of what it was to do can be done, or all of it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum End {
    /// By itself, with this exit code.
    Code(i32),
    /// By a signal that didn't come from here.
    Signal(i32),
    /// It took longer than it may.
    TimeUp,
    /// Its caller stopped it.
    Stopped,
}

/// What came of a program that was to change something. It was begun, and nothing of it runs any more.
#[derive(Clone, PartialEq, Eq)]
pub struct Ran {
    pub end: End,
    /// The last of what it said, on both its outputs, as it came. **There can be a secret in it,** and nothing here hides one yet: that
    /// is `deckhand_files::secrets`, once it is there. It has to see this before anybody else does, and before it is cut again. And of a
    /// [`cut`](Self::cut) one the first line goes then: that can be the rest of a secret, which nothing knows by its end.
    pub said: Vec<u8>,
    /// Whether it said more before that.
    pub cut: bool,
}
/// (what it said is for whoever asked, and this ends in logs)
impl fmt::Debug for Ran {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Ran({:?}, and said {} bytes{})", self.end, self.said.len(), if self.cut { ", the last of them" } else { "" })
    }
}

/// How long a program may take and how much it may say.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct RunLimits {
    pub time: Duration,
    /// Between asking it to end, when it removes its locks, and ending it.
    pub grace: Duration,
    pub output: usize,
}

/// Between asking a program that changes something to end, when it tidies up, and killing it.
pub const GRACE: Duration = Duration::from_secs(1);
/// How long it takes at most, once its time is up or its caller stopped it, until it is said what became of it. (The end of a core
/// waits for that: `deckhand-serve` says that it fits.)
pub const AFTER: Duration = Duration::from_millis(1800);
/// So much of what it said last is kept.
pub const SAID: usize = 16 << 10;

/// A program that changes something in a folder and then ends, with all that it is given. `system::run` runs it, and ends with it all that
/// it started: its process group. **What has left that goes on,** as a daemon does, and nobody here knows of it.
#[derive(Clone, PartialEq, Eq)]
pub struct Run {
    /// By its whole path, or by its name on the `PATH` that `env` has: [`on_path`].
    pub program: String,
    pub args: Vec<String>,
    pub folder: PathBuf,
    /// All of its environment.
    pub env: BTreeMap<String, String>,
    pub within: Duration,
}

/// **Whatever a worker begins for git or for a program that changes something begins here:** each start of one, each change on the disk
/// that goes with it, and each step of a long search. Only as long as nobody has stopped it, and in what is left of its time. (One look
/// begins without it: at what became of a commit.)
pub(crate) fn begin(gate: &impl Gate, until: Instant, output: usize) -> Result<RunLimits, RunError> {
    let is_open = gate.goes_on();
    let time = until.saturating_duration_since(Instant::now());
    match (is_open, time.is_zero()) {
        (false, _) => Err(RunError::Stopped),
        (_, true) => Err(RunError::TimedOut),
        _ => Ok(RunLimits { time, grace: GRACE, output }),
    }
}
/// The end of this time from now. (Whoever says "for ever" has a year.)
pub(crate) fn until(within: Duration) -> Instant {
    let now = Instant::now();
    now.checked_add(within).unwrap_or(now + Duration::from_secs(365 * 24 * 60 * 60))
}

/// Of what it says is wrong, for a message to the user.
const ERRORS: usize = 16 * 1024;

/// What a program answered, whole.
#[derive(Debug)]
pub struct Output {
    pub bytes: Vec<u8>,
    /// Its exit code. Some programs say something with it.
    pub code: i32,
    /// The start of what it said was wrong.
    pub errors: String,
}

/// What a program answered, or the start of it.
#[derive(Clone, PartialEq, Eq)]
pub struct Answer {
    /// Its exit code. Some questions are answered with it. **`None`: it had more to say than `out`,** and was ended then.
    pub code: Option<i32>,
    pub out: Vec<u8>,
    /// The start of what it said was wrong. It can have paths in it.
    pub errors: String,
}
/// (what it said is for whoever asked, and this ends in logs)
impl fmt::Debug for Answer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let code = self.code.map_or("there was more".into(), |code| code.to_string());
        write!(f, "Answer({code}, {} bytes)", self.out.len())
    }
}

#[derive(Debug)]
pub enum RunError {
    /// It took longer than [`RunLimits::time`].
    TimedOut,
    /// More output than [`RunLimits::output`].
    TooMuch,
    /// Its caller stopped it.
    Stopped,
    /// A signal ended it.
    Killed,
    /// It couldn't be started, or not be heard.
    Io(io::Error),
}

impl fmt::Display for RunError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TimedOut => f.write_str("it took too long and was stopped"),
            Self::TooMuch => f.write_str("its answer is too large"),
            Self::Stopped => f.write_str("it was stopped"),
            Self::Killed => f.write_str("it was ended by a signal"),
            Self::Io(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for RunError {}

impl From<io::Error> for RunError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

/// A program that leads its own process group. Its number stays its own until it is waited for, which only happens
/// after the whole group was killed ([`Self::finish`]), so no signal can reach a stranger.
struct Running {
    pid: Pid,
    was_waited_for: bool,
}

impl Running {
    fn has_ended(&self) -> io::Result<bool> {
        let is = waitid(WaitId::Pid(self.pid), WaitIdOptions::EXITED | WaitIdOptions::NOHANG | WaitIdOptions::NOWAIT)?;
        // (macOS tells of one that is only stopped, too, though it isn't asked)
        Ok(is.is_some_and(|is| is.exited() || is.killed() || is.dumped()))
    }

    fn signal(&self, signal: Signal) {
        assert!(!self.was_waited_for, "a number that was given back is nobody's to signal");
        // (it fails if none of them runs any more)
        let _ = kill_process_group(self.pid, signal);
    }

    /// Kills what is left of the group and waits for the program, once. One that has ended keeps its exit code.
    fn finish(&mut self) -> io::Result<ExitStatus> {
        self.signal(Signal::KILL);
        self.was_waited_for = true;
        loop {
            match waitpid(Some(self.pid), WaitOptions::empty()) {
                Ok(ended) => return Ok(ExitStatus::from_raw(ended.expect("it was waited for").1.as_raw())),
                Err(rustix::io::Errno::INTR) => {}
                Err(error) => return Err(error.into()),
            }
        }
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

/// What is kept of an output: so many bytes at most, of its start or of its end. The rest is read and thrown away.
struct Heard {
    bytes: Vec<u8>,
    most: usize,
    is_end: bool,
    is_cut: bool,
    /// Once there is more, nobody wants any of it, and the program is ended.
    ends_it: bool,
}

impl Heard {
    fn start(most: usize) -> Self {
        Self { bytes: Vec::new(), most, is_end: false, is_cut: false, ends_it: false }
    }

    fn end(most: usize) -> Self {
        Self { is_end: true, ..Self::start(most) }
    }

    fn add(&mut self, piece: &[u8]) {
        let over = (self.bytes.len() + piece.len()).saturating_sub(self.most);
        self.is_cut |= over > 0;
        if self.is_end {
            self.bytes.extend_from_slice(piece);
            self.bytes.drain(..over);
        } else {
            self.bytes.extend_from_slice(&piece[..piece.len() - over]);
        }
    }
}

/// Reads what is there without waiting. Says whether there may be more later. A pipe holds less than what one call reads, and a
/// program that never stops writing can't keep it here.
fn read_some(from: &mut impl Read, into: &mut Heard) -> io::Result<bool> {
    let mut buffer = [0; 16 * 1024];
    for _ in 0..128 {
        match from.read(&mut buffer) {
            Ok(0) => return Ok(false),
            Ok(count) => into.add(&buffer[..count]),
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => return Ok(true),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
    Ok(true)
}

/// Runs it, with `input` to read, until `stop` says otherwise. An exit code other than 0 isn't an error here, and too much output is
/// one. When this returns, nothing that it started runs any more, unless that has left its process group.
pub fn run(command: Command, input: &[u8], limits: RunLimits, stop: &dyn Fn() -> bool) -> Result<Output, RunError> {
    let Answer { code, out, errors } = ask(command, input, limits, stop)?;
    Ok(Output { bytes: out, code: code.ok_or(RunError::TooMuch)?, errors })
}

/// The same for whoever can do something with the start of an output.
pub fn ask(command: Command, input: &[u8], limits: RunLimits, stop: &dyn Fn() -> bool) -> Result<Answer, RunError> {
    let out = Heard { ends_it: true, ..Heard::start(limits.output) };
    let whole = to_its_end(in_a_group(command, input), input, limits, [out, Heard::start(ERRORS)], stop)?;
    // (also if it had just ended: whether it had, is chance)
    let code = if whole.heard[0].is_cut { None } else { Some(whole.by_itself()?.code().ok_or(RunError::Killed)?) };
    let [out, err] = whole.heard;
    Ok(Answer { code, out: out.bytes, errors: String::from_utf8_lossy(&err.bytes).into_owned() })
}

/// The same for whoever wants to know how it ended, whatever that is. It has nothing to read, and no environment but this. More output
/// than [`RunLimits::output`], on either side, is read and thrown away.
///
/// **It leads a session of its own, so it has no terminal.** An interactive shell takes the one that it finds: from ours, if this process
/// was started in one, the system would stop it, and nobody would hear of that.
pub fn look(program: &Path, arguments: &[&OsStr], environment: &[(&str, &OsStr)], folder: &Path, limits: RunLimits, stop: &dyn Fn() -> bool) -> Result<Ended, RunError> {
    let nothing = File::open("/dev/null")?;
    let begins = |out: PipeWriter, errors: PipeWriter| {
        let start = Start { program, arguments, environment, folder, input: nothing.as_fd(), output: out.as_fd(), errors: errors.as_fd() };
        Ok((start.alone()?, None))
    };
    let whole = to_its_end(begins, &[], limits, [Heard::start(limits.output), Heard::start(limits.output)], stop)?;
    let status = whole.by_itself()?;
    let [out, err] = whole.heard;
    Ok(Ended { status, cut: out.is_cut, out: out.bytes, err: err.bytes })
}

/// Runs a program that changes something, with `input` to read. **An error: it never began, and nothing was done.** Once it has begun,
/// all that can be said is what became of it. Of its two outputs, which are one here, the last [`RunLimits::output`] bytes are kept.
pub fn act(command: Command, input: &[u8], limits: RunLimits, stop: &dyn Fn() -> bool) -> io::Result<Ran> {
    let Whole { status, ended_by, heard: [said] } = to_its_end(in_a_group(command, input), input, limits, [Heard::end(limits.output)], stop)?;
    Ok(Ran { end: end(status, ended_by), said: said.bytes, cut: said.is_cut })
}

/// Like `act`, with the first bounded piece of each stream kept separately, even at timeout.
pub struct Captured {
    pub end: End,
    pub out: Vec<u8>,
    pub err: Vec<u8>,
    pub cut: bool,
}
pub(crate) fn capture(command: Command, input: &[u8], limits: RunLimits, stop: &dyn Fn() -> bool) -> io::Result<Captured> {
    let Whole { status, ended_by, heard: [out, err] } = to_its_end(in_a_group(command, input), input, limits, [Heard::start(limits.output), Heard::start(limits.output)], stop)?;
    Ok(Captured { end: end(status, ended_by), out: out.bytes, err: err.bytes, cut: out.is_cut || err.is_cut })
}
fn end(status: ExitStatus, ended_by: Option<EndedBy>) -> End {
    match ended_by {
        Some(EndedBy::Time) => End::TimeUp,
        Some(EndedBy::Caller) => End::Stopped,
        // (one that couldn't be heard any more was killed, and that is a signal. Here nobody has ever heard enough)
        None | Some(EndedBy::Enough | EndedBy::Deafness(_)) => status.code().map_or_else(|| End::Signal(status.signal().unwrap_or_default()), End::Code),
    }
}

/// The first program of this name on a `PATH`. A folder on it that isn't a whole path is passed over: which one that is depends on
/// where the program starts, and what is in there can be anybody's.
pub fn on_path(name: &str, path: &str) -> Option<PathBuf> {
    let is_name = !name.is_empty() && !name.contains('/');
    let runs = |file: &PathBuf| file.is_file() && access(file, Access::EXEC_OK).is_ok();
    whole_paths(path).filter(|_| is_name).map(|folder| Path::new(folder).join(name)).find(runs)
}

/// The folders of a `PATH` that are the same wherever a program starts.
pub fn whole_paths(path: &str) -> impl Iterator<Item = &str> {
    path.split(':').filter(|folder| folder.starts_with('/'))
}

/// A program that ran, and nothing of it does any more. With one output, that has both.
struct Whole<const OUTPUTS: usize> {
    status: ExitStatus,
    /// `None`: itself, or a signal that didn't come from here.
    ended_by: Option<EndedBy>,
    heard: [Heard; OUTPUTS],
}

enum EndedBy {
    Time,
    Caller,
    /// [`Heard::ends_it`].
    Enough,
    /// It couldn't be heard any more.
    Deafness(io::Error),
}

impl<const OUTPUTS: usize> Whole<OUTPUTS> {
    fn by_itself(&self) -> Result<ExitStatus, RunError> {
        match &self.ended_by {
            None | Some(EndedBy::Enough) => Ok(self.status),
            Some(EndedBy::Time) => Err(RunError::TimedOut),
            Some(EndedBy::Caller) => Err(RunError::Stopped),
            Some(EndedBy::Deafness(error)) => Err(RunError::Io(io::Error::new(error.kind(), error.to_string()))),
        }
    }
}

/// Starts it with these two outputs, as the leader of a process group of its own. What it reads, if anything.
type Begins = io::Result<(Pid, Option<ChildStdin>)>;
fn in_a_group(mut command: Command, input: &[u8]) -> impl FnOnce(PipeWriter, PipeWriter) -> Begins {
    command.stdin(if input.is_empty() { Stdio::null() } else { Stdio::piped() });
    move |out, errors| {
        command.stdout(out).stderr(errors);
        let mut child = CommandWrap::from(command).wrap(ProcessGroup::leader()).spawn()?;
        Ok((i32::try_from(child.id()).ok().and_then(Pid::from_raw).expect("the number of a program"), child.stdin().take()))
    }
}

/// An error: it never began.
fn to_its_end<const OUTPUTS: usize>(
    begins: impl FnOnce(PipeWriter, PipeWriter) -> Begins,
    input: &[u8],
    limits: RunLimits,
    mut heard: [Heard; OUTPUTS],
    stop: &dyn Fn() -> bool,
) -> io::Result<Whole<OUTPUTS>> {
    let until = Instant::now().checked_add(limits.time);
    let mut outputs = Vec::with_capacity(OUTPUTS);
    let mut writers = Vec::with_capacity(OUTPUTS);
    for _ in 0..OUTPUTS {
        let (reader, writer) = io::pipe()?;
        ioctl_fionbio(&reader, true)?;
        outputs.push(Some(reader));
        writers.push(writer);
    }
    let errors = writers.pop().expect("it has an output");
    let out = writers.pop().map_or_else(|| errors.try_clone(), Ok)?;
    let (pid, mut stdin) = begins(out, errors)?;
    let mut running = Running { pid, was_waited_for: false };
    let is_late = |until: Option<Instant>| until.is_some_and(|until| Instant::now() >= until);
    let ended_by = running.hear(input, &mut stdin, &mut outputs, &mut heard, &|| is_late(until), stop);
    if matches!(ended_by, Ok(Some(_))) {
        // it is asked to end, and still heard: nobody can write to a full pipe
        heard.iter_mut().for_each(|it| it.ends_it = false);
        running.signal(Signal::TERM);
        let until = Instant::now().checked_add(limits.grace);
        let _ = running.hear(&[], &mut stdin, &mut outputs, &mut heard, &|| is_late(until), &|| false);
    }
    // (if nobody can tell how it ended, it was killed right before)
    let status = running.finish().unwrap_or(ExitStatus::from_raw(Signal::KILL.as_raw()));
    Ok(Whole { status, ended_by: ended_by.unwrap_or_else(|error| Some(EndedBy::Deafness(error))), heard })
}

impl Running {
    /// Until it has ended, or is to end, and by whom.
    fn hear(
        &self,
        mut input: &[u8],
        stdin: &mut Option<ChildStdin>,
        outputs: &mut [Option<PipeReader>],
        heard: &mut [Heard],
        is_late: &dyn Fn() -> bool,
        stop: &dyn Fn() -> bool,
    ) -> io::Result<Option<EndedBy>> {
        stdin.as_ref().map(|pipe| ioctl_fionbio(pipe, true)).transpose()?;
        loop {
            // (asked before the last read: then all that it said is there, and nobody waits for what it left behind)
            let has_ended = self.has_ended()?;
            if let Some(pipe) = stdin {
                match pipe.write(input) {
                    Ok(count) => input = &input[count..],
                    Err(error) if matches!(error.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted) => {}
                    Err(_) => input = &[], // (it doesn't want to read more)
                }
                if input.is_empty() {
                    *stdin = None;
                }
            }
            for (output, heard) in outputs.iter_mut().zip(&mut *heard) {
                if let Some(pipe) = output
                    && !read_some(pipe, heard)?
                {
                    *output = None;
                }
            }
            if has_ended {
                return Ok(None);
            } else if heard.iter().any(|it| it.ends_it && it.is_cut) {
                return Ok(Some(EndedBy::Enough));
            } else if stop() {
                return Ok(Some(EndedBy::Caller));
            } else if is_late() {
                return Ok(Some(EndedBy::Time));
            }
            let mut pipes: Vec<_> = outputs.iter().flatten().map(|pipe| PollFd::new(pipe, PollFlags::IN)).collect();
            pipes.extend(stdin.as_ref().map(|pipe| PollFd::new(pipe, PollFlags::OUT)));
            // (once it has closed them all it is about to end)
            let wait = if pipes.is_empty() { 1 } else { 20 };
            match poll(&mut pipes, Some(&Timespec { tv_sec: 0, tv_nsec: wait * 1_000_000 })) {
                Ok(_) | Err(rustix::io::Errno::INTR) => {}
                Err(error) => return Err(error.into()),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_program_that_never_stops_writing_cannot_keep_the_reader() {
        for mut heard in [Heard::start(10), Heard::end(10)] {
            assert!(read_some(&mut io::repeat(1), &mut heard).unwrap());
            assert!(heard.bytes == [1; 10] && heard.is_cut);
        }
    }

    #[test]
    fn of_an_output_the_start_is_kept_or_the_end() {
        for (pieces, start, end, is_cut) in
            [(&["abc", "d"][..], "abcd", "abcd", false), (&["abc", "de", "f"], "abcd", "cdef", true), (&["abcdefgh"], "abcd", "efgh", true), (&["abcd", "", "e"], "abcd", "bcde", true)]
        {
            for (mut heard, kept) in [(Heard::start(4), start), (Heard::end(4), end)] {
                pieces.iter().for_each(|piece| heard.add(piece.as_bytes()));
                assert_eq!((heard.bytes.as_slice(), heard.is_cut), (kept.as_bytes(), is_cut), "{pieces:?}");
            }
        }
    }
}
