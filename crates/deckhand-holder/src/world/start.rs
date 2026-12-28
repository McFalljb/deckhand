//! How a child begins. All it needs is made before the fork. After it the child sets itself up with system calls only: a
//! copy of the holder has no business with memory that somebody shares. It lets go of the holder's descriptors first, so
//! that one that is stuck (a folder on a dead network) keeps nobody else's terminal or link open.
//!
//! How that goes, it says over a pipe that closes when the program starts:
//!
//! ```text
//! a step and the system's error     it failed there, and ends
//! ABOUT and a file                  the next thing it does is to become the program in that file
//! the end                           after ABOUT: it became the program, or was ended in that very moment, and nobody can tell.
//!                                   After nothing: somebody ended it before, so the program surely never ran
//! ```
//!
//! Which file it is, the child has to say: a shell can have become another program before the holder reads any of this.

use std::convert::Infallible;
use std::ffi::{CStr, CString, c_char, c_int};
use std::io;
use std::mem::ManuallyDrop;
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, OwnedFd, RawFd};

use deckhand_holder_wire::ChildKey;
use deckhand_holder_wire::launch::{Launch, Role, Service, Size};
use deckhand_holder_wire::record::{File, Step};
use deckhand_os::receipt::{Attempt, RUN_FD, WITNESS_FD};
use deckhand_os::{fd, process, pty};
use rustix::fs::{FlockOperation, Mode, OFlags};
use rustix::io::Errno;
use rustix::process::{Pid, Resource, Rlimit, getrlimit};

use super::given::Given;
use super::service_log;

/// The longest thing it says: ABOUT, whether the file is known, and its device and number.
pub(super) const WORDS_MOST: usize = 24;
/// The other thing: a step, and the system's error.
const FAILURE: usize = 8;
const ABOUT: u32 = u32::MAX;
const STEPS: [Step; 6] = [Step::Prepare, Step::Log, Step::Lock, Step::Folder, Step::Program, Step::Time];

/// How far it came, by all that it said until its pipe was closed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Came {
    /// It surely never ran.
    Failed(Step, i32),
    /// It ran, or nobody can tell. The program's file, if that is one that the system runs itself: for a script it runs
    /// another.
    Ran(Option<File>),
}

pub(super) fn came(words: &[u8]) -> Came {
    let word = |at: usize| words.get(at..at + 4).map(|w| u32::from_ne_bytes(w.try_into().expect("four bytes")));
    let long = |at: usize| words.get(at..at + 8).map(|w| u64::from_ne_bytes(w.try_into().expect("eight bytes")));
    let was_about = word(0) == Some(ABOUT) && words.len() >= WORDS_MOST;
    let rest = if was_about { WORDS_MOST } else { 0 };
    match (word(rest), word(rest + 4)) {
        (Some(step), Some(errno)) => Came::Failed(STEPS.get(step as usize).copied().unwrap_or(Step::Prepare), errno.cast_signed()),
        _ if was_about => Came::Ran(if word(4) == Some(1) { long(8).zip(long(16)).map(|(device, inode)| File { device, inode }) } else { None }),
        _ => Came::Failed(Step::Prepare, 0),
    }
}

/// A child that was forked, and our ends of what it is connected with. None of them blocks.
#[derive(Debug)]
pub(super) struct Begun {
    pub pid: Pid,
    pub born: u64,
    pub words: OwnedFd,
    pub streams: Streams,
}

#[derive(Debug, Default)]
pub(super) struct Streams {
    pub terminal: Option<OwnedFd>,
    pub input: Option<OwnedFd>,
    pub output: Option<OwnedFd>,
    pub errors: Option<OwnedFd>,
}

/// On an error, dropping the plan also closes the pipe to any writer waiting for the go-ahead.
pub(super) fn begin(key: ChildKey, launch: &Launch, given: Given, run_dir: &str, data_dir: &str) -> io::Result<Begun> {
    let (words, its_words) = fd::pipe()?;
    let (streams, connection) = connect(&launch.role, key, run_dir, data_dir)?;
    let (gate, birth) = if let Role::ReceiptedService(_, a) = &launch.role {
        let (read, write) = fd::pipe()?;
        fd::may_wait(&read)?;
        let attempt = Attempt { directory: text(&a.directory)?, device: a.device, inode: a.inode, attempt: a.attempt };
        (Some(Gate { attempt, key, read }), Some(write))
    } else {
        (None, None)
    };
    let plan = Plan {
        gate,
        argv: Strings::new(&launch.argv)?,
        env: Strings::new(&launch.env)?,
        folder: if launch.cwd.is_empty() { None } else { Some(text(&launch.cwd)?) },
        connection,
        words: its_words,
        given,
    };
    // The parent's copies of the child's ends are closed by this, too: they are in the plan
    let pid = process::fork(plan, child)?;
    let born = process::born(pid).unwrap_or(0);
    if let Some(write) = birth {
        // A failed write, a lost holder or a zero birth all close the gate. Never wait on the child.
        let _ = rustix::io::write(write, &born.to_ne_bytes());
    }
    Ok(Begun { pid, born, words, streams })
}

pub(super) fn size(size: Size) -> pty::Size {
    let Size { columns, rows, width, height } = size;
    pty::Size { columns, rows, width, height }
}

/// What the child has of it.
enum Connection {
    Terminal(OwnedFd),
    /// Its input, output and error output.
    Pipes([OwnedFd; 3]),
    Service(Files),
}

struct Files {
    null: OwnedFd,
    pipe: service_log::Pipe,
    lock: CString,
    lines: Lines,
}

struct Lines {
    /// What may be said in the log, each with room for a number and what follows it: no memory is asked for after the fork.
    started: Vec<u8>,
    spec: String,
    no_lock: Vec<u8>,
    failed: Vec<u8>,
}

impl Lines {
    fn new(spec: &str) -> Self {
        let spec = format!(", spec {spec}…\n");
        let line = |text: &str| {
            let mut line = Vec::with_capacity(text.len() + DIGITS_MOST + spec.len());
            line.extend_from_slice(text.as_bytes());
            line
        };
        let (started, no_lock, failed) = (line("— started pid "), line("— could not take its run lock: error "), line("— could not start its program: error "));
        Self { started, spec, no_lock, failed }
    }

    /// Its first line. Asked for once.
    fn start_line(&mut self, pid: u32) -> &[u8] {
        push_number(&mut self.started, pid);
        self.started.extend_from_slice(self.spec.as_bytes());
        &self.started
    }
}

fn connect(role: &Role, key: ChildKey, run_dir: &str, data_dir: &str) -> io::Result<(Streams, Connection)> {
    Ok(match role {
        Role::Terminal(its) => {
            let pty = pty::open(size(*its))?;
            (Streams { terminal: Some(pty.ours), ..Default::default() }, Connection::Terminal(pty.theirs))
        }
        Role::Stdio => {
            let (its_input, input) = fd::pipe()?;
            let (output, its_output) = fd::pipe()?;
            let (errors, its_errors) = fd::pipe()?;
            for its in [&its_input, &its_output, &its_errors] {
                fd::may_wait(its)?;
            }
            (Streams { terminal: None, input: Some(input), output: Some(output), errors: Some(errors) }, Connection::Pipes([its_input, its_output, its_errors]))
        }
        Role::Service(Service { log, run_lock, spec }) | Role::ReceiptedService(Service { log, run_lock, spec }, _) => {
            let null = rustix::fs::open(c"/dev/null", OFlags::RDONLY | OFlags::CLOEXEC, Mode::empty())?;
            let pipe = service_log::start(log, key, run_dir, data_dir)?;
            (Streams::default(), Connection::Service(Files { null, pipe, lock: text(run_lock)?, lines: Lines::new(spec) }))
        }
    })
}

fn text(text: &str) -> io::Result<CString> {
    Ok(CString::new(text)?)
}

/// As a program gets its arguments and its environment.
struct Strings {
    pointers: Vec<*const c_char>,
    _kept: Vec<CString>,
}

impl Strings {
    fn new(texts: &[String]) -> io::Result<Self> {
        let kept = texts.iter().map(|t| text(t)).collect::<io::Result<Vec<_>>>()?;
        Ok(Self { pointers: kept.iter().map(|t| t.as_ptr()).chain([std::ptr::null()]).collect(), _kept: kept })
    }
}
// SAFETY: the pointers are to its own strings, whose bytes don't move when it does, and nothing changes them.
unsafe impl Send for Strings {}

struct Gate {
    attempt: Attempt,
    key: ChildKey,
    read: OwnedFd,
}

struct Plan {
    gate: Option<Gate>,
    argv: Strings,
    env: Strings,
    folder: Option<CString>,
    connection: Connection,
    words: OwnedFd,
    given: Given,
}

// ---- in the child: no allocation from here on, and nothing is dropped

fn child(plan: Plan) -> ! {
    // Its descriptors are closed below by their numbers, so nothing of it may be dropped
    let mut plan = ManuallyDrop::new(plan);
    // A service has its lock where these could be
    let moved = if matches!(plan.connection, Connection::Service(_)) { rustix::io::fcntl_dupfd_cloexec(&plan.words, WITNESS_FD + 1).map(Some) } else { Ok(None) };
    match moved.map(ManuallyDrop::new) {
        Ok(moved) => {
            let words = moved.as_ref().unwrap_or(&plan.words).as_raw_fd();
            // SAFETY: it is never closed here, and stays where it is.
            let words = unsafe { BorrowedFd::borrow_raw(words) };
            let Err((step, error)) = become_it(&mut plan, words);
            say(words, STEPS.iter().position(|s| *s == step).unwrap_or(0) as u32, error.raw_os_error());
        }
        Err(error) => say(plan.words.as_fd(), 0, error.raw_os_error()),
    }
    // SAFETY: it ends this copy, and nothing of the holder's is done at its end.
    unsafe { libc::_exit(127) }
}

fn say(words: BorrowedFd<'_>, step: u32, error: c_int) {
    let mut word = [0; FAILURE];
    word[..4].copy_from_slice(&step.to_ne_bytes());
    word[4..].copy_from_slice(&error.to_ne_bytes());
    let _ = rustix::io::write(words, &word); // so little goes whole into an empty pipe
}

fn say_about(words: BorrowedFd<'_>, program: &CStr) {
    let file = file_of(program);
    let (device, inode) = file.unwrap_or_default();
    let mut word = [0; WORDS_MOST];
    word[..4].copy_from_slice(&ABOUT.to_ne_bytes());
    word[4..8].copy_from_slice(&u32::from(file.is_some()).to_ne_bytes());
    word[8..16].copy_from_slice(&device.to_ne_bytes());
    word[16..].copy_from_slice(&inode.to_ne_bytes());
    let _ = rustix::io::write(words, &word);
}

/// `None`: it is a script, or can't be looked at. One that may be run and not read is no script.
fn file_of(program: &CStr) -> Option<(u64, u64)> {
    // a pipe with that name would hold it up
    if let Ok(file) = rustix::fs::open(program, OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NONBLOCK, Mode::empty()).map(ManuallyDrop::new) {
        let mut first = [0; 2];
        if rustix::io::read(&*file, &mut first) != Ok(2) || first == *b"#!" {
            return None;
        }
    }
    let about = rustix::fs::stat(program).ok()?;
    Some((about.st_dev as u64, about.st_ino))
}

/// Comes back only if something failed.
fn become_it(plan: &mut Plan, words: BorrowedFd<'_>) -> Result<Infallible, (Step, Errno)> {
    let at = |step| move |error| (step, error);
    let prepare = |error: io::Error| (Step::Prepare, Errno::from_io_error(&error).unwrap_or(Errno::IO));
    process::reset_signals();
    let mut ready = -1;
    match &plan.connection {
        Connection::Terminal(theirs) => pty::take(theirs).map_err(prepare)?,
        Connection::Pipes([input, output, errors]) => {
            rustix::process::setsid().map_err(at(Step::Prepare))?;
            rustix::stdio::dup2_stdin(input).map_err(at(Step::Prepare))?;
            rustix::stdio::dup2_stdout(output).map_err(at(Step::Prepare))?;
            rustix::stdio::dup2_stderr(errors).map_err(at(Step::Prepare))?;
        }
        Connection::Service(files) => {
            rustix::process::setsid().map_err(at(Step::Prepare))?;
            rustix::stdio::dup2_stdin(&files.null).map_err(at(Step::Prepare))?;
            rustix::stdio::dup2_stdout(&files.pipe.output).map_err(at(Step::Log))?;
            rustix::stdio::dup2_stderr(&files.pipe.output).map_err(at(Step::Log))?;
            ready = files.pipe.ready.as_raw_fd();
            process::ignore_broken_pipes(); // a dead writer must refuse the start, not kill us mid-report
        }
    }
    // SAFETY: what owns them is in the plan, which is never dropped, and in the holder's frames, to which this copy never
    // returns.
    unsafe { fd::close_all_but(&[words.as_raw_fd(), ready, plan.gate.as_ref().map_or(-1, |gate| gate.read.as_raw_fd())]) };
    if let Connection::Service(files) = &mut plan.connection {
        open_files(files, plan.gate.take())?;
        raise_files();
        plan.given.give_mask_back();
    } else {
        plan.given.give_back();
    }
    if let Some(folder) = &plan.folder {
        rustix::process::chdir(folder.as_c_str()).map_err(at(Step::Folder))?;
    }
    if let Connection::Service(files) = &mut plan.connection {
        let line = files.lines.start_line(std::process::id());
        if rustix::io::write(rustix::stdio::stdout(), line).map_err(at(Step::Log))? != line.len() {
            return Err((Step::Log, Errno::IO));
        }
        process::reset_signals();
    }
    // SAFETY: the plan's own string, which is there as long as the plan is.
    say_about(words, unsafe { CStr::from_ptr(plan.argv.pointers[0]) });
    // SAFETY: both lists end with a null, and all they point to lives in the plan.
    unsafe { libc::execve(plan.argv.pointers[0], plan.argv.pointers.as_ptr(), plan.env.pointers.as_ptr()) };
    let error = Errno::from_io_error(&io::Error::last_os_error()).unwrap_or(Errno::IO);
    if let Connection::Service(files) = &mut plan.connection {
        process::ignore_broken_pipes();
        say_in_log(&mut files.lines.failed, error);
    }
    Err((Step::Program, error))
}

// The writer in the child's own copy was closed by close_all_but. Consume the reader before reusing either slot.
fn birth(read: OwnedFd) -> Result<u64, Errno> {
    let mut bytes = [0; 8];
    if rustix::io::read(read, &mut bytes)? != 8 || bytes == [0; 8] {
        return Err(Errno::IO);
    }
    Ok(u64::from_ne_bytes(bytes))
}

/// Its output goes to the log, and it has the lock for as long as it or anything it starts lives. If it can't have it, the log
/// says why.
fn open_files(files: &mut Files, gate: Option<Gate>) -> Result<(), (Step, Errno)> {
    let no_log = |error| (Step::Log, error);
    // The pipe may have been assigned either service lock slot. Move its reader before publishing.
    let ready = rustix::io::fcntl_dupfd_cloexec(&files.pipe.ready, WITNESS_FD + 1).map_err(no_log)?;
    let new = Mode::RUSR | Mode::WUSR;
    // through no link: whoever can put one there could have anything overwritten
    let flags = OFlags::CREATE | OFlags::NOFOLLOW | OFlags::NOCTTY | OFlags::CLOEXEC;
    let open_run = || rustix::fs::open(files.lock.as_c_str(), OFlags::RDWR | flags, new);
    // Publish the exact file we will lock. Until we win, even brief contention or a log line can hurt a replacement.
    let run = if let Some(Gate { attempt, key, read }) = gate {
        let attempt = ManuallyDrop::new(attempt);
        let prepare = |error| (Step::Prepare, error);
        let born = birth(read).map_err(prepare)?;
        let run = open_run().map_err(|error| (Step::Lock, error))?;
        let witness = attempt.prepare(key.get(), born, run.as_fd()).map_err(prepare)?;
        inherit(&witness, WITNESS_FD).map_err(prepare)?;
        Some(run)
    } else {
        None
    };
    // Only a lock winner may migrate oversized output: a refused start must never
    // rename the file an existing service still writes to.
    let locked = run.map_or_else(open_run, Ok).and_then(take_lock);
    let go = [u8::from(locked.is_ok())];
    let mut bytes = [0; 4];
    let reply = rustix::io::write(rustix::stdio::stdout(), &go).and_then(|_| rustix::io::read(ready, &mut bytes));
    let writer = match reply {
        Ok(4) if bytes == [0; 4] => Ok(()),
        Ok(4) => Err(Errno::from_raw_os_error(i32::from_ne_bytes(bytes))),
        Ok(_) => Err(Errno::IO),
        Err(error) => Err(error),
    };
    if let Err(error) = locked {
        if writer.is_ok() {
            if error == Errno::WOULDBLOCK {
                let _ = rustix::io::write(rustix::stdio::stdout(), "— already running: another one of this service has its run lock\n".as_bytes());
            } else {
                say_in_log(&mut files.lines.no_lock, error);
            }
        }
        return Err((Step::Lock, error));
    }
    writer.map_err(no_log)
}

fn take_lock(lock: OwnedFd) -> Result<(), Errno> {
    rustix::fs::flock(&lock, FlockOperation::NonBlockingLockExclusive)?;
    inherit(&lock, RUN_FD)
}

fn inherit(file: &OwnedFd, at: RawFd) -> Result<(), Errno> {
    // SAFETY: words is above both slots. The birth pipe was consumed, and the files were opened in the free low slots.
    if unsafe { libc::dup2(file.as_raw_fd(), at) } == -1 {
        return Err(Errno::from_io_error(&io::Error::last_os_error()).unwrap_or(Errno::BADF));
    }
    Ok(())
}

/// A service gets as many files as the system lets it have.
fn raise_files() {
    let its = getrlimit(Resource::Nofile);
    let most = if cfg!(target_os = "macos") { Some(its.maximum.unwrap_or(u64::MAX).min(fd::OPEN_MOST)) } else { its.maximum };
    let _ = rustix::process::setrlimit(Resource::Nofile, Rlimit { current: most, ..its });
}

/// `line` with the error's number. A child has no other way to say it: the system's words for it take memory.
fn say_in_log(line: &mut Vec<u8>, error: Errno) {
    push_number(line, error.raw_os_error().unsigned_abs());
    line.push(b'\n');
    let _ = rustix::io::write(rustix::stdio::stdout(), line);
}

const DIGITS_MOST: usize = 10;

fn push_number(line: &mut Vec<u8>, mut number: u32) {
    let mut digits = [0; DIGITS_MOST];
    let mut first = digits.len();
    loop {
        first -= 1;
        digits[first] = b'0' + (number % 10) as u8;
        number /= 10;
        if number == 0 {
            break;
        }
    }
    line.extend_from_slice(&digits[first..]);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn receipt_birth_requires_the_holders_complete_nonzero_word() {
        for n in 0..=8 {
            let (read, write) = fd::pipe().unwrap();
            let word = 42_u64.to_ne_bytes();
            rustix::io::write(write, &word[..n]).unwrap();
            assert_eq!(birth(read), if n == 8 { Ok(42) } else { Err(Errno::IO) });
        }
        let (read, write) = fd::pipe().unwrap();
        rustix::io::write(write, &[0; 8]).unwrap();
        assert_eq!(birth(read), Err(Errno::IO));
    }

    #[test]
    fn it_never_ran_only_if_that_is_certain() {
        let word = |what: u32, value: i32| [what.to_ne_bytes(), value.to_ne_bytes()].concat();
        let about = |known: u32, device: u64, inode: u64| [ABOUT.to_ne_bytes().to_vec(), known.to_ne_bytes().to_vec(), device.to_ne_bytes().to_vec(), inode.to_ne_bytes().to_vec()].concat();
        let folder = word(3, 2);
        let program = [about(1, 5, 6), word(4, 13)].concat();
        assert_eq!(came(&folder), Came::Failed(Step::Folder, 2));
        assert_eq!(came(&program), Came::Failed(Step::Program, 13), "it said that it didn't work");
        assert_eq!(came(&about(1, 5, 6)), Came::Ran(Some(File { device: 5, inode: 6 })), "or it was ended just then");
        assert_eq!(came(&about(0, 0, 0)), Came::Ran(None), "a script");
        assert_eq!(came(&[]), Came::Failed(Step::Prepare, 0), "it was ended before");
    }

    /// The holder's memory is only a copy there, and nobody knows what state it was copied in.
    #[test]
    fn a_service_has_room_for_all_that_it_says() {
        for spec in [String::new(), "a".repeat(64), "a".repeat(1000)] {
            let mut files = Lines::new(&spec);
            let before = files.started.as_ptr();
            let line = files.start_line(u32::MAX);
            assert_eq!((str::from_utf8(line).unwrap(), line.as_ptr()), (&*format!("— started pid {}, spec {spec}…\n", u32::MAX), before));
            for line in [&files.no_lock, &files.failed] {
                assert!(line.capacity() - line.len() > DIGITS_MOST);
            }
        }
    }

    #[test]
    fn numbers_are_written_without_memory() {
        for n in [0, 7, 10, 4_096, u32::MAX] {
            let mut line = Vec::with_capacity(16);
            let before = line.as_ptr();
            push_number(&mut line, n);
            assert_eq!((String::from_utf8(line.clone()).unwrap(), line.as_ptr()), (n.to_string(), before));
        }
    }
}
