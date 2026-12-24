//! The core started again. Which one, whether it is ours, and how: not as a child of the holder's, which outlives it.

use std::ffi::CString;
use std::fs::File;
use std::io::{self, Read};
use std::os::fd::{AsFd, AsRawFd, OwnedFd};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::time::Instant;

use deckhand_os::{fd, poll, process};
use rustix::fs::{Mode, OFlags};
use rustix::process::{WaitOptions, waitpid};

use super::check;
use super::given::Given;

const PROGRAM: &str = "deckhand-core-serve";
/// Below a version's folder.
const PLACE: &str = if cfg!(target_os = "macos") { "Deckhand Core.app/Contents/MacOS/deckhand-core-serve" } else { PROGRAM };

/// `which`: `current` or `previous`, links in `<data>/v2/core` that whoever installs cores keeps.
fn installed(data_dir: &str, which: &str) -> PathBuf {
    [data_dir, "v2/core", which, PLACE].iter().collect()
}

/// What a small file says. Whatever else is there says nothing: a named pipe would keep the holder waiting.
fn mark(path: &Path) -> Option<String> {
    let file = File::options().read(true).custom_flags(libc::O_NONBLOCK).open(path).ok()?;
    let mut text = String::new();
    file.metadata().ok()?.is_file().then(|| file.take(4096).read_to_string(&mut text))?.ok()?;
    Some(text)
}

pub(super) fn has_previous(data_dir: &str) -> bool {
    installed(data_dir, "previous").is_file()
}

/// The previous one, if the user asked for it while the present one was installed: a file has that one's name. Else the
/// present one, and if none is installed (a program under development), the one that the core said it is.
fn chosen(data_dir: &str, named: &str) -> PathBuf {
    let core = Path::new(data_dir).join("v2/core");
    let present = std::fs::read_link(core.join("current")).ok();
    let given_up = mark(&core.join("use-previous"));
    let asked = present.is_some() && given_up.map(|name| PathBuf::from(name.trim())) == present;
    let (previous, present) = (installed(data_dir, "previous"), installed(data_dir, "current"));
    if asked && previous.is_file() {
        previous
    } else if present.is_file() {
        present
    } else {
        named.into()
    }
}

/// `<program> launch --run DIR --data DIR`: that starts the core by the system's own means, and ends.
pub(super) fn start(run_dir: &str, data_dir: &str, named: &str, given: Given, until: Instant) -> Result<PathBuf, String> {
    let program = chosen(data_dir, named);
    if !program.is_absolute() || program.file_name() != Some(PROGRAM.as_ref()) {
        return Err(format!("{} isn't a {PROGRAM}", program.display()));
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
        let flags = OFlags::CREATE | OFlags::NOFOLLOW | OFlags::NOCTTY | OFlags::CLOEXEC;
        let null = std::mem::ManuallyDrop::new(rustix::fs::open(c"/dev/null", OFlags::RDWR | OFlags::CLOEXEC, Mode::empty())?);
        rustix::stdio::dup2_stdin(&*null)?;
        // without its log it starts all the same
        match rustix::fs::open(plan.log.as_c_str(), OFlags::WRONLY | OFlags::APPEND | flags, Mode::RUSR | Mode::WUSR).map(std::mem::ManuallyDrop::new) {
            Ok(log) => {
                rustix::stdio::dup2_stdout(&*log)?;
                rustix::stdio::dup2_stderr(&*log)
            }
            Err(_) => {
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
    fn which_core_is_started() {
        let data = tempfile::tempdir().unwrap();
        let folder = data.path().to_str().unwrap();
        let core = data.path().join("v2/core");
        assert_eq!(chosen(folder, "/named/deckhand-core-serve"), Path::new("/named/deckhand-core-serve"), "none is installed");
        assert!(!has_previous(folder));
        for version in ["1.0", "2.0"] {
            let program = core.join(version).join(PLACE);
            std::fs::create_dir_all(program.parent().unwrap()).unwrap();
            std::fs::write(program, "").unwrap();
        }
        symlink("2.0", core.join("current")).unwrap();
        std::fs::write(core.join("use-previous"), "2.0\n").unwrap();
        assert_eq!(chosen(folder, ""), core.join("current").join(PLACE), "there is no previous one");
        symlink("1.0", core.join("previous")).unwrap();
        assert!(has_previous(folder));
        assert_eq!(chosen(folder, ""), core.join("previous").join(PLACE));
        std::fs::write(core.join("use-previous"), "1.5").unwrap();
        assert_eq!(chosen(folder, ""), core.join("current").join(PLACE), "that was said of another one");
    }

    /// A named pipe waits for somebody who writes, and the holder waits for nobody.
    #[test]
    fn a_mark_that_is_no_file_says_nothing() {
        let data = tempfile::tempdir().unwrap();
        let core = data.path().join("v2/core");
        std::fs::create_dir_all(&core).unwrap();
        symlink("2.0", core.join("current")).unwrap();
        let mark = core.join("use-previous");
        rustix::fs::mknodat(rustix::fs::CWD, &mark, rustix::fs::FileType::Fifo, Mode::RUSR | Mode::WUSR, 0).unwrap();
        let (says, hears) = std::sync::mpsc::channel();
        let folder = data.path().to_str().unwrap().to_owned();
        std::thread::spawn(move || says.send(chosen(&folder, "/named/deckhand-core-serve")));
        let chosen = hears.recv_timeout(std::time::Duration::from_secs(5)).expect("it waits for the pipe");
        assert_eq!(chosen, Path::new("/named/deckhand-core-serve"));
    }
}
