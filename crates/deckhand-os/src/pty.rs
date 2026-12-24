//! Terminals. We hold one end; a program has the other as its input, output and error output, and as the terminal that
//! controls it.

use std::io;
use std::os::fd::{AsFd, OwnedFd};

use rustix::fs::{Mode, OFlags};
use rustix::process::Pid;
use rustix::termios::{LocalModes, Winsize};

#[derive(Debug)]
pub struct Pty {
    /// Ours. It doesn't block, and closing it hangs up the programs at the other end.
    pub ours: OwnedFd,
    /// The program's. Closed here once the program has it, or its end would never be seen.
    pub theirs: OwnedFd,
}

/// A size in cells, and in pixels where known (else 0).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Size {
    pub columns: u16,
    pub rows: u16,
    pub width: u16,
    pub height: u16,
}

pub fn open(size: Size) -> io::Result<Pty> {
    let flags = OFlags::RDWR | OFlags::NOCTTY | OFlags::CLOEXEC;
    let ours = rustix::fs::open(c"/dev/ptmx", flags, Mode::empty())?;
    rustix::pty::grantpt(&ours)?;
    rustix::pty::unlockpt(&ours)?;
    // Linux: this one's other end, and not whatever has that path in a container
    #[cfg(target_os = "linux")]
    let theirs = rustix::pty::ioctl_tiocgptpeer(&ours, rustix::pty::OpenptFlags::RDWR | rustix::pty::OpenptFlags::NOCTTY | rustix::pty::OpenptFlags::CLOEXEC)?;
    #[cfg(not(target_os = "linux"))]
    let theirs = rustix::fs::open(rustix::pty::ptsname(&ours, vec![])?, flags, Mode::empty())?;
    crate::fd::dont_block(&ours)?;
    resize(&theirs, size)?;
    Ok(Pty { ours, theirs })
}

/// Either end. The programs in front are told (`SIGWINCH`) if it changed.
pub fn resize(terminal: impl AsFd, size: Size) -> io::Result<()> {
    Ok(rustix::termios::tcsetwinsize(terminal, Winsize { ws_col: size.columns, ws_row: size.rows, ws_xpixel: size.width, ws_ypixel: size.height })?)
}

/// The process group in front, from our end. `None`: there is none, or it can't be told.
pub fn front(ours: impl AsFd) -> Option<Pid> {
    rustix::termios::tcgetpgrp(ours).ok()
}

/// Whether keys go to the program one by one, as a shell wants them at its prompt, instead of a line at a time.
pub fn line_editing(ours: impl AsFd) -> bool {
    rustix::termios::tcgetattr(ours).is_ok_and(|t| !t.local_modes.contains(LocalModes::ICANON))
}

/// Makes the terminal this process's own: its input, output and error output, and the one that controls it. For a
/// process on its way to become the program, which leads no group yet: after a fork, or as a helper that was started
/// for it.
pub fn take(theirs: impl AsFd) -> io::Result<()> {
    rustix::process::setsid()?;
    rustix::process::ioctl_tiocsctty(&theirs)?;
    rustix::stdio::dup2_stdin(&theirs)?;
    rustix::stdio::dup2_stdout(&theirs)?;
    rustix::stdio::dup2_stderr(&theirs)?;
    Ok(())
}
