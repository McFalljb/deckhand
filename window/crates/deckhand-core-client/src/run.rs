//! One run of a program that answers and ends: a program of this app's core, or the login shell. It is bounded in time and in
//! what it may say, and all of it happens on the calling thread, so whoever has only one still has only one after it.

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io::{self, Read};
use std::os::fd::{AsFd, OwnedFd};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use deckhand_os::process::{self, Ends, Exit};
use deckhand_os::start::Start;
use deckhand_os::{fd, poll};
use rustix::process::Pid;

pub type Variables = BTreeMap<String, OsString>;

/// More than anything here has to say.
const SAYS_MOST: usize = 4 << 20;
/// How long it may take after its end until all that it said is read, or after it was killed until it is gone.
const AFTER: Duration = Duration::from_secs(2);

#[derive(Debug, PartialEq, Eq)]
pub struct Said {
    pub exit: Exit,
    pub out: Vec<u8>,
    pub errors: Vec<u8>,
}

/// Runs it in a session of its own, in this window's folder, without input, until it ends. `hears_errors`: else nobody does.
///
/// **If it came to its own end, what it leaves running goes on,** and isn't waited for, though it has our pipe: a shell's start files
/// may begin a helper that is to stay. If a signal ended it, all of its group is killed, as when it took too long or said too much.
/// Those two are errors, and so is a program that couldn't be started, or of which nobody can tell how it ended.
pub fn run(program: &Path, arguments: &[&OsStr], environment: &Variables, hears_errors: bool, within: Duration) -> Result<Said, String> {
    let until = Instant::now() + within;
    let failed = |why: &dyn std::fmt::Display| format!("{}: {why}", program.display());
    let nothing = File::options().read(true).write(true).open("/dev/null").map_err(|e| failed(&e))?;
    let pipes = (0..=u8::from(hears_errors)).map(|_| Heard::pipe()).collect::<io::Result<Vec<_>>>().map_err(|e| failed(&e))?;
    let (mut heard, theirs): (Vec<_>, Vec<_>) = pipes.into_iter().unzip();
    let environment: Vec<_> = environment.iter().map(|(name, value)| (name.as_str(), value.as_os_str())).collect();
    let here = here();
    let start = Start { program, arguments, environment: &environment, folder: &here, input: nothing.as_fd(), output: theirs[0].as_fd(), errors: theirs.get(1).map_or(nothing.as_fd(), AsFd::as_fd) };
    let mut ends = Ends::new().map_err(|e| failed(&e))?;
    let child = start.alone().map_err(|e| failed(&e))?;
    drop(theirs);
    let _ = ends.watch(child); // (only to be woken: without it the wait below is short)
    let cant_tell = |why: io::Error| failed(&format!("nobody can tell how it ended: {why}"));
    let ended = loop {
        // (the clock first, then the program, then what it said: so whatever was there in time counts, however late we look)
        let left = until.saturating_duration_since(Instant::now());
        // (an error: it isn't there to be reaped, so its number can be another's by now, and nobody is killed by it)
        let exit = process::ended(child).map_err(cant_tell)?;
        // (of one that has ended everything is there. More than that comes only from what it left running)
        let stop = if exit.is_some() { Instant::now() + AFTER } else { until };
        let all_is_read = heard.iter_mut().try_fold(true, |all, heard| Ok::<_, io::Error>(heard.read(stop)? && all));
        match (all_is_read, exit) {
            (Err(why), _) => break Err(failed(&why)),
            (Ok(true), Some(exit)) => break Ok(exit),
            (Ok(_), exit) if exit.is_some() || left.is_zero() => break Err(failed(&format!("it took longer than {} s", within.as_secs_f32()))),
            _ => {}
        }
        let mut wants = vec![poll::Want { name: (), fd: ends.as_fd(), read: true, write: false }];
        wants.extend(heard.iter().filter(|heard| heard.is_open).map(|heard| poll::Want { name: (), fd: heard.pipe.as_fd(), read: true, write: false }));
        let _ = poll::wait(&wants, Some(left.min(Duration::from_millis(50))));
    };
    if ended.as_ref().map_or(true, |exit| exit.signal.is_some()) {
        // (it isn't reaped yet, so its number is still that of its group)
        let _ = process::signal_group(child, libc::SIGKILL);
    }
    let reaped = reap(child).map_err(cant_tell);
    let exit = ended?;
    reaped?;
    let mut said = heard.into_iter().map(|heard| heard.said);
    Ok(Said { exit, out: said.next().unwrap_or_default(), errors: said.next().unwrap_or_default() })
}

/// What this window starts begins where it is itself: what a shell's files find there counts, and a test's core has its Trash below it.
pub fn here() -> PathBuf {
    std::env::current_dir().unwrap_or_else(|_| "/".into())
}

/// Of one that has ended or was killed.
fn reap(child: Pid) -> io::Result<()> {
    let until = Instant::now() + AFTER;
    while process::reap(child)?.is_none() {
        if Instant::now() >= until {
            return Err(io::Error::other(format!("it was killed, and is still there after {} s", AFTER.as_secs())));
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    Ok(())
}

/// Our end of a pipe, and what came out of it.
struct Heard {
    pipe: File,
    is_open: bool,
    said: Vec<u8>,
}

impl Heard {
    fn pipe() -> io::Result<(Self, OwnedFd)> {
        let (ours, theirs) = fd::pipe()?;
        fd::may_wait(&theirs)?;
        Ok((Self { pipe: ours.into(), is_open: true, said: vec![] }, theirs))
    }

    /// What is there now. `false`: at `stop` there was still more.
    fn read(&mut self, stop: Instant) -> io::Result<bool> {
        let mut some = [0; 16 << 10];
        while self.is_open {
            match self.pipe.read(&mut some) {
                Ok(0) => self.is_open = false,
                Ok(n) if self.said.len() + n > SAYS_MOST => return Err(io::Error::other("it said too much")),
                Ok(n) => self.said.extend_from_slice(&some[..n]),
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Ok(true),
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e) => return Err(e),
            }
            if Instant::now() >= stop {
                return Ok(!self.is_open);
            }
        }
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use std::ffi::CString;
    use std::io::{Seek, Write};
    use std::os::unix::fs::OpenOptionsExt;

    use super::*;

    const LONG: Duration = Duration::from_secs(60);

    fn sh(script: &str, hears_errors: bool, within: Duration) -> Result<Said, String> {
        let environment = [("PATH".to_string(), "/usr/bin:/bin".into())].into();
        run(Path::new("/bin/sh"), &["-c", script].map(OsStr::new), &environment, hears_errors, within)
    }
    /// Something that a script leaves running. It writes into a named pipe for as long as somebody reads that, so it ends with the
    /// test, however that ends. Nobody needs its number, which can be another's as soon as it is gone.
    struct Left {
        pipe: File,
        has_begun: bool,
    }
    impl Left {
        /// And the script to begin with. It goes on when the other one runs.
        fn at(folder: &Path) -> (Self, String) {
            let path = folder.join("left");
            let name = CString::new(path.as_os_str().as_encoded_bytes()).unwrap();
            // SAFETY: a text that ends with a zero.
            assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
            let pipe = File::options().read(true).custom_flags(libc::O_NONBLOCK).open(&path).unwrap();
            let begins = r#"(cd "$d" && echo && : > begun && while echo; do sleep 0.05; done) > "$d/left" & n=0; while [ ! -e "$d/begun" ] && [ $((n+=1)) -lt 999 ]; do sleep 0.02; done; "#;
            (Self { pipe, has_begun: false }, format!("d='{}'; {begins}", folder.display()))
        }
        fn runs(&mut self) -> bool {
            loop {
                match self.pipe.read(&mut [0; 64]) {
                    Ok(0) => return false, // (nobody has the other end, or nobody has it yet)
                    Ok(_) => self.has_begun = true,
                    Err(e) => return e.kind() == io::ErrorKind::WouldBlock,
                }
            }
        }
    }

    #[test]
    fn it_says_how_it_ended_and_leaves_a_helper_running() {
        let folder = tempfile::tempdir().unwrap();
        let (mut left, begins) = Left::at(folder.path());
        let said = sh(&format!("{begins}echo out; echo wrong >&2; pwd -P; read x || exit 7"), true, LONG).unwrap();
        let here = format!("out\n{}\n", here().display());
        assert_eq!((said.exit.code, said.out.as_slice(), said.errors.as_slice()), (Some(7), here.as_bytes(), &b"wrong\n"[..]));
        assert!(left.runs() && left.has_begun, "it has the pipe still, and nobody waited for it");
        let large = sh("head -c 3000000 /dev/zero; kill -TERM $$", false, LONG).unwrap();
        assert_eq!((large.out.len(), large.exit.signal), (3_000_000, Some(libc::SIGTERM)), "all of it, though a pipe holds less");
        assert_eq!(sh("echo wrong >&2", false, LONG).unwrap(), Said { exit: Exit { code: Some(0), signal: None }, out: vec![], errors: vec![] });
    }

    #[test]
    fn one_that_ends_badly_takes_all_that_it_started_along() {
        const SHORT: Duration = Duration::from_secs(1);
        // (the last one is only stopped, and that is no end)
        for (then, within, ends) in [
            ("kill -TERM $$", LONG, "signal: Some(15)"),
            ("head -c 4200000 /dev/zero; wait", LONG, "/bin/sh: it said too much"),
            ("wait", SHORT, "/bin/sh: it took longer than"),
            ("(sleep 60; kill -KILL 0) & kill -STOP $$", SHORT, "/bin/sh: it took longer than"),
        ] {
            // (on a busy machine even the start can take longer than that)
            for within in (0..6).map(|n| within * (1 << n)) {
                let folder = tempfile::tempdir().unwrap();
                let (mut left, begins) = Left::at(folder.path());
                let said = format!("{:?}", sh(&format!("{begins}{then}"), true, within));
                assert!(said.contains(ends), "{then}: {said}");
                let until = Instant::now() + Duration::from_secs(20);
                while left.runs() {
                    assert!(Instant::now() < until, "it goes on after: {then}");
                    std::thread::sleep(Duration::from_millis(5));
                }
                if left.has_begun {
                    break;
                }
                assert!(within < Duration::from_secs(30), "it never began");
            }
        }
        assert!(run(Path::new("/no/such/program"), &[], &Variables::new(), true, LONG).unwrap_err().starts_with("/no/such/program: "));
    }

    #[test]
    fn reading_ends_in_time_also_if_there_is_always_more() {
        // (a file: a pipe can hold less than that, and would wait for this thread)
        let mut pipe = tempfile::tempfile().unwrap();
        pipe.write_all(&[1; 40_000]).unwrap();
        pipe.rewind().unwrap();
        let mut heard = Heard { pipe, is_open: true, said: vec![] };
        assert!(!heard.read(Instant::now()).unwrap() && heard.said.len() < 40_000, "there is more");
        assert!(heard.read(Instant::now() + LONG).unwrap() && heard.said.len() == 40_000);
    }

    /// In a process of its own, whose children the system lets go of by itself.
    #[test]
    fn an_end_that_nobody_can_tell_is_no_good_one() {
        const CHILD: &str = "A_TEST_STARTED_THIS";
        if std::env::var_os(CHILD).is_some() {
            // SAFETY: it needs no code of ours.
            unsafe { libc::signal(libc::SIGCHLD, libc::SIG_IGN) };
            let why = sh("echo out", true, LONG).unwrap_err();
            assert!(why.contains("nobody can tell how it ended"), "{why}");
            return;
        }
        let name = "run::tests::an_end_that_nobody_can_tell_is_no_good_one";
        let done = std::process::Command::new(std::env::current_exe().unwrap()).args([name, "--exact"]).env(CHILD, "1").output().unwrap();
        assert!(done.status.success() && String::from_utf8_lossy(&done.stdout).contains("1 passed"), "{done:?}");
    }
}
