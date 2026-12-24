//! The core started again: the one that is current ([`deckhand_os::places`]), if it is ours, and not as a child of the
//! holder's, which outlives it.

use std::ffi::CString;
use std::io;
use std::os::fd::{AsFd, AsRawFd, OwnedFd};
use std::path::{Path, PathBuf};
use std::time::Instant;

use deckhand_os::places::{self, Cores, Which};
use deckhand_os::{fd, poll, process};
use rustix::fs::{FileType, Mode, OFlags};
use rustix::process::{WaitOptions, waitpid};

use super::check;
use super::given::Given;

pub(super) fn has_previous(data_dir: &str) -> bool {
    Cores::of(Path::new(data_dir)).has_previous()
}

/// The current one, and if none is installed (a program under development), the one that the core said it is.
fn chosen(data_dir: &str, named: &str) -> Result<PathBuf, String> {
    let cores = Cores::of(Path::new(data_dir));
    Ok(cores.version(Which::Current)?.map_or_else(|| named.into(), |version| cores.program(version, places::CORE)))
}

/// `<program> launch --run DIR --data DIR`: that starts the core by the system's own means, and ends.
pub(super) fn start(run_dir: &str, data_dir: &str, named: &str, given: Given, until: Instant) -> Result<PathBuf, String> {
    let program = chosen(data_dir, named)?;
    if !program.is_absolute() || program.file_name() != Some(places::CORE.as_ref()) {
        return Err(format!("{} isn't a {}", program.display(), places::CORE));
    }
    check::ask(&check::Question::Core(&program), until).map_err(|why| format!("{}: {why}", program.display()))?;
    let text = |t: &str| CString::new(t).map_err(|e| e.to_string());
    let program_text = text(&program.to_string_lossy())?;
    let argv = [program_text.to_owned(), text("launch")?, text("--run")?, text(run_dir)?, text("--data")?, text(data_dir)?];
    let log = text(&format!("{run_dir}/v2/core.log"))?;
    detached(Plan { argv, log, given }, until).map_err(|e| format!("{}: {e}", program.display()))?;
    Ok(program)
}

struct Plan {
    argv: [CString; 6],
    log: CString,
    given: Given,
}

/// Starts it as nobody's child, and waits until it runs.
fn detached(plan: Plan, until: Instant) -> io::Result<()> {
    let (heard, says) = fd::pipe()?;
    // This child only starts the program, and ends at once: so the program is nobody's child
    let between = process::fork((plan, says), |(plan, says)| {
        // SAFETY: this copy has one thread, as the holder has, and ends right after it.
        let forked = unsafe { libc::fork() };
        if forked <= 0 {
            let error = if forked == 0 { become_it(&plan, &says) } else { io::Error::last_os_error() };
            let _ = rustix::io::write(&says, &error.raw_os_error().unwrap_or(libc::EIO).to_ne_bytes());
        }
        // SAFETY: it ends this copy, and nothing of the holder's is done at its end.
        unsafe { libc::_exit(0) }
    })?;
    while waitpid(Some(between), WaitOptions::empty()).is_err_and(|e| e == rustix::io::Errno::INTR) {}
    let mut error = [0; 4];
    loop {
        match rustix::io::read(&heard, &mut error) {
            Ok(0) => return Ok(()), // closed by the start of the program
            Ok(_) => return Err(io::Error::from_raw_os_error(i32::from_ne_bytes(error))),
            Err(rustix::io::Errno::INTR) => {}
            Err(rustix::io::Errno::AGAIN) => {
                let left = until.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    return Err(io::ErrorKind::TimedOut.into());
                }
                poll::wait(&[poll::Want { name: (), fd: heard.as_fd(), read: true, write: false }], Some(left))?;
            }
            Err(e) => return Err(e.into()),
        }
    }
}

/// System calls only. Comes back only if it failed.
fn become_it(plan: &Plan, says: &OwnedFd) -> io::Error {
    process::reset_signals();
    let connect = || -> rustix::io::Result<()> {
        rustix::process::setsid()?;
        let flags = OFlags::CREATE | OFlags::NOFOLLOW | OFlags::NOCTTY | OFlags::NONBLOCK | OFlags::CLOEXEC;
        let null = std::mem::ManuallyDrop::new(rustix::fs::open(c"/dev/null", OFlags::RDWR | OFlags::CLOEXEC, Mode::empty())?);
        rustix::stdio::dup2_stdin(&*null)?;
        let is_file = |log: &OwnedFd| rustix::fs::fstat(log).is_ok_and(|about| FileType::from_raw_mode(about.st_mode) == FileType::RegularFile);
        // without its log it starts all the same. A pipe there would hold it up
        match rustix::fs::open(plan.log.as_c_str(), OFlags::WRONLY | OFlags::APPEND | flags, Mode::RUSR | Mode::WUSR).ok().filter(is_file).map(std::mem::ManuallyDrop::new) {
            Some(log) => {
                rustix::stdio::dup2_stdout(&*log)?;
                rustix::stdio::dup2_stderr(&*log)
            }
            None => {
                rustix::stdio::dup2_stdout(&*null)?;
                rustix::stdio::dup2_stderr(&*null)
            }
        }
    };
    if let Err(e) = connect() {
        return e.into();
    }
    // SAFETY: what owns them is in the holder's stack frames, to which this copy never returns.
    unsafe { fd::close_all_but(&[says.as_raw_fd()]) };
    plan.given.give_back();
    let [a, b, c, d, e, f] = &plan.argv;
    let pointers = [a.as_ptr(), b.as_ptr(), c.as_ptr(), d.as_ptr(), e.as_ptr(), f.as_ptr(), std::ptr::null()];
    // SAFETY: the list ends with a null, and all that it points to lives in the plan.
    unsafe { libc::execv(pointers[0], pointers.as_ptr()) };
    io::Error::last_os_error()
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::symlink;

    use super::*;

    #[test]
    fn the_current_core_is_started_whatever_else_is_there() {
        let data = tempfile::tempdir().unwrap();
        let folder = data.path().to_str().unwrap();
        let cores = Cores::of(data.path());
        let named = "/named/deckhand-core-serve";
        assert_eq!((chosen(folder, named), has_previous(folder)), (Ok(named.into()), false), "none is installed");
        let [one, two] = ["1.0-00000000000a", "2.0-00000000000b"];
        for version in [one, two] {
            std::fs::create_dir_all(cores.program(version, places::CORE).parent().unwrap()).unwrap();
            std::fs::write(cores.program(version, places::CORE), "").unwrap();
        }
        symlink(one, cores.folder().join("previous")).unwrap();
        assert_eq!(chosen(folder, named), Ok(named.into()), "the one before is never started by itself");
        symlink(two, cores.folder().join("current")).unwrap();
        symlink(two, cores.folder().join("turned-away")).unwrap();
        assert_eq!((chosen(folder, named), has_previous(folder)), (Ok(cores.program(two, places::CORE)), true));

        // the first version's cores are never ours, wherever a link leads
        std::fs::rename(cores.folder(), data.path().join("core")).unwrap();
        symlink("../core", cores.folder()).unwrap();
        assert!(chosen(folder, named).unwrap_err().contains("no link") && !has_previous(folder));
    }
}
