//! A program that is started to go on by itself, whatever becomes of who started it. The system does all of it, so this
//! may be used in a program with threads, and nothing of ours runs between the copy and the start.

use std::ffi::{CStr, CString, OsStr};
use std::io;
use std::mem::MaybeUninit;
use std::os::fd::{AsRawFd, BorrowedFd, OwnedFd, RawFd};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

use rustix::process::Pid;

/// It isn't in the libc crate for macOS (`spawn.h`, since 10.15).
#[cfg(target_os = "macos")]
const FLAGS: libc::c_int = 0x0400 | libc::POSIX_SPAWN_CLOEXEC_DEFAULT;
#[cfg(target_os = "linux")]
const FLAGS: libc::c_int = libc::POSIX_SPAWN_SETSID as libc::c_int;

/// All that a program gets.
#[derive(Clone, Copy, Debug)]
pub struct Start<'a> {
    /// The whole path.
    pub program: &'a Path,
    pub arguments: &'a [&'a OsStr],
    pub environment: &'a [(&'a str, &'a OsStr)],
    /// Where it is.
    pub folder: &'a Path,
    pub input: BorrowedFd<'a>,
    pub output: BorrowedFd<'a>,
    pub errors: BorrowedFd<'a>,
}

impl Start<'_> {
    /// Starts it as the leader of a session of its own: no terminal of ours hangs it up, and no signal to our group reaches
    /// it. Every signal does what it does by default there, and none is held back. Of our descriptors it gets these three and no
    /// other, however that one was opened. It is our child: [`crate::process::reap`] says whether it has ended. An error:
    /// nothing was started.
    pub fn alone(&self) -> io::Result<Pid> {
        self.begin(FLAGS)
    }

    /// The same, but it is stopped before its first instruction and goes on with a SIGCONT: whoever has to know its number
    /// before it runs is told in between. If this process ends before that, it stays there, stopped.
    #[cfg(target_os = "macos")]
    pub fn stopped(&self) -> io::Result<Pid> {
        self.begin(FLAGS | libc::POSIX_SPAWN_START_SUSPENDED)
    }

    fn begin(&self, flags: libc::c_int) -> io::Result<Pid> {
        let text = |bytes: &OsStr| CString::new(bytes.as_bytes()).map_err(io::Error::from);
        let program = text(self.program.as_os_str())?;
        let arguments = std::iter::once(Ok(program.clone())).chain(self.arguments.iter().map(|argument| text(argument))).collect::<io::Result<Vec<_>>>()?;
        let environment = self.environment.iter().map(|(name, value)| text(&[OsStr::new(name), value].join(OsStr::new("=")))).collect::<io::Result<Vec<_>>>()?;
        let pointers = |texts: &[CString]| texts.iter().map(|text| text.as_ptr().cast_mut()).chain([std::ptr::null_mut()]).collect::<Vec<_>>();
        let (arguments_at, environment_at) = (pointers(&arguments), pointers(&environment));
        // (one that has one of the three numbers itself, as when this process was started without them, would be written over by
        // another before it is used: a copy of it stands in, until the program is started)
        let streams = [self.input, self.output, self.errors];
        let copies = streams.iter().map(|stream| Ok(if stream.as_raw_fd() < 3 { Some(rustix::io::fcntl_dupfd_cloexec(stream, 3)?) } else { None })).collect::<io::Result<Vec<Option<OwnedFd>>>>()?;
        let numbers = std::array::from_fn(|n| copies[n].as_ref().map_or(streams[n].as_raw_fd(), AsRawFd::as_raw_fd));
        let how = How::new(numbers, &text(self.folder.as_os_str())?, flags)?;
        let mut pid = 0;
        // SAFETY: both lists end with a null, all that they point to lives until the call is over, and `how` was made.
        said(unsafe { libc::posix_spawn(&mut pid, program.as_ptr(), &how.actions, &how.attributes, arguments_at.as_ptr(), environment_at.as_ptr()) })?;
        Ok(Pid::from_raw(pid).expect("a child has a number"))
    }
}

/// These calls answer with the error itself.
fn said(error: libc::c_int) -> io::Result<()> {
    if error == 0 { Ok(()) } else { Err(io::Error::from_raw_os_error(error)) }
}

struct How {
    actions: libc::posix_spawn_file_actions_t,
    attributes: libc::posix_spawnattr_t,
}

impl How {
    /// `streams`: what is its input, its output and its errors.
    fn new(streams: [RawFd; 3], folder: &CStr, flags: libc::c_int) -> io::Result<Self> {
        let mut actions = MaybeUninit::uninit();
        let mut attributes = MaybeUninit::uninit();
        // SAFETY: each init makes the value that it is given, and the second one is only reached if the first one did. From
        // then on `Drop` has both.
        let mut how = unsafe {
            said(libc::posix_spawn_file_actions_init(actions.as_mut_ptr()))?;
            let actions = actions.assume_init();
            said(libc::posix_spawnattr_init(attributes.as_mut_ptr()))?;
            Self { actions, attributes: attributes.assume_init() }
        };
        let flags = flags | libc::POSIX_SPAWN_SETSIGDEF | libc::POSIX_SPAWN_SETSIGMASK;
        // SAFETY: both were made, a sigset_t of zeros is a valid value and is set before it is used, and the path is a text that
        // the call copies.
        unsafe {
            let mut signals: libc::sigset_t = std::mem::zeroed();
            libc::sigemptyset(&mut signals);
            said(libc::posix_spawnattr_setsigmask(&mut how.attributes, &signals))?;
            // (the two that can't be caught are refused there or do no harm, by system)
            (1..=64).filter(|signal| ![libc::SIGKILL, libc::SIGSTOP].contains(signal)).for_each(|signal| {
                libc::sigaddset(&mut signals, signal);
            });
            said(libc::posix_spawnattr_setsigdefault(&mut how.attributes, &signals))?;
            said(libc::posix_spawnattr_setflags(&mut how.attributes, flags as libc::c_short))?;
            for (to, from) in (0..).zip(streams) {
                said(libc::posix_spawn_file_actions_adddup2(&mut how.actions, from, to))?;
            }
            #[cfg(target_os = "linux")] // (macOS has a flag for it)
            said(libc::posix_spawn_file_actions_addclosefrom_np(&mut how.actions, 3))?;
            said(libc::posix_spawn_file_actions_addchdir_np(&mut how.actions, folder.as_ptr()))?;
        }
        Ok(how)
    }
}

impl Drop for How {
    fn drop(&mut self) {
        // SAFETY: both were made, and nobody uses them any more.
        unsafe {
            libc::posix_spawn_file_actions_destroy(&mut self.actions);
            libc::posix_spawnattr_destroy(&mut self.attributes);
        }
    }
}
