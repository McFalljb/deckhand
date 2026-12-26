//! One run of a program that answers and ends: a program of this app's core, or the login shell. It is bounded in time and in
//! what it may say, and all of it happens on the calling thread, so whoever has only one still has only one after it.

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io::{self, Read};
use std::os::fd::AsFd;
use std::path::Path;
use std::time::{Duration, Instant};

use deckhand_os::process::{self, Ends, Exit};
use deckhand_os::start::Start;
use deckhand_os::{fd, poll};

pub type Variables = BTreeMap<String, OsString>;

/// More than anything here has to say.
const SAYS_MOST: usize = 4 << 20;
/// How long it may take until a program that was killed is gone.
const KILLED: Duration = Duration::from_secs(2);

#[derive(Debug, PartialEq, Eq)]
pub struct Said {
    pub exit: Exit,
    pub out: Vec<u8>,
    pub errors: Vec<u8>,
}

/// Runs it in a session of its own, in the folder `/`, without input, until it ends. `hears_errors`: else nobody does.
///
/// **What it leaves running goes on,** and isn't waited for, though it has our pipe: a shell's start files may begin a helper that
/// is to stay. An error: it couldn't be started, took too long or said too much, and then all of its group was killed.
pub fn run(program: &Path, arguments: &[&OsStr], environment: &Variables, hears_errors: bool, within: Duration) -> Result<Said, String> {
    let until = Instant::now() + within;
    let failed = |why: &dyn std::fmt::Display| format!("{}: {why}", program.display());
    let nothing = File::options().read(true).write(true).open("/dev/null").map_err(|e| failed(&e))?;
    let (mut out, their_out) = Heard::pipe().map_err(|e| failed(&e))?;
    let (mut errors, their_errors) = Heard::pipe().map_err(|e| failed(&e))?;
    let environment: Vec<_> = environment.iter().map(|(name, value)| (name.as_str(), value.as_os_str())).collect();
    let start = Start {
        program,
        arguments,
        environment: &environment,
        folder: Path::new("/"),
        input: nothing.as_fd(),
        output: their_out.as_fd(),
        errors: if hears_errors { their_errors.as_fd() } else { nothing.as_fd() },
    };
    let mut ends = Ends::new().map_err(|e| failed(&e))?;
    let child = start.alone().map_err(|e| failed(&e))?;
    drop((their_out, their_errors));
    let _ = ends.watch(child); // (only to be woken: without it the wait below is short)
    let ended = loop {
        // (asked before it is read: then all that it said itself is there)
        let has_ended = process::has_ended(child).unwrap_or(true);
        if let Err(why) = out.read().and_then(|()| errors.read()) {
            break Err(failed(&why));
        }
        if has_ended {
            break Ok(());
        }
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            break Err(failed(&format!("it took longer than {} s", within.as_secs_f32())));
        }
        let mut wants = vec![poll::Want { name: (), fd: ends.as_fd(), read: true, write: false }];
        wants.extend([&out, &errors].into_iter().filter(|heard| heard.is_open).map(|heard| poll::Want { name: (), fd: heard.pipe.as_fd(), read: true, write: false }));
        let _ = poll::wait(&wants, Some(left.min(Duration::from_millis(50))));
    };
    if ended.is_err() {
        // (it isn't reaped yet, so its number is still that of its group)
        let _ = process::signal_group(child, libc::SIGKILL);
    }
    let killed = Instant::now();
    let exit = loop {
        match process::reap(child) {
            Ok(None) if killed.elapsed() < KILLED => std::thread::sleep(Duration::from_millis(2)),
            exit => break exit.ok().flatten().unwrap_or_default(),
        }
    };
    ended.map(|()| Said { exit, out: out.said, errors: errors.said })
}

/// Our end of a pipe, and what came out of it.
struct Heard {
    pipe: File,
    is_open: bool,
    said: Vec<u8>,
}

impl Heard {
    fn pipe() -> io::Result<(Self, impl AsFd)> {
        let (ours, theirs) = fd::pipe()?;
        fd::may_wait(&theirs)?;
        Ok((Self { pipe: ours.into(), is_open: true, said: vec![] }, theirs))
    }

    /// All that is there now.
    fn read(&mut self) -> io::Result<()> {
        let mut some = [0; 16 << 10];
        while self.is_open {
            match self.pipe.read(&mut some) {
                Ok(0) => self.is_open = false,
                Ok(n) if self.said.len() + n > SAYS_MOST => return Err(io::Error::other("it said too much")),
                Ok(n) => self.said.extend_from_slice(&some[..n]),
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Ok(()),
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use rustix::process::Pid;

    use super::*;

    const LONG: Duration = Duration::from_secs(60);

    fn sh(script: &str, hears_errors: bool, within: Duration) -> Result<Said, String> {
        let environment = [("PATH".to_string(), "/usr/bin:/bin".into())].into();
        run(Path::new("/bin/sh"), &["-c", script].map(OsStr::new), &environment, hears_errors, within)
    }
    /// Ends what the script left, also if the test fails. (By itself it ends after 30 s.)
    struct Left(Pid);
    impl Left {
        fn by(folder: &Path) -> Self {
            Self(std::fs::read_to_string(folder.join("left")).unwrap().trim().parse().ok().and_then(Pid::from_raw).unwrap())
        }
    }
    impl Drop for Left {
        fn drop(&mut self) {
            let _ = process::signal(self.0, libc::SIGKILL);
        }
    }

    #[test]
    fn it_says_how_it_ended_and_leaves_a_helper_running() {
        let folder = tempfile::tempdir().unwrap();
        let script = format!("sleep 30 & echo $! > '{}'; echo out; echo wrong >&2; pwd; read x || exit 7", folder.path().join("left").display());
        let begun = Instant::now();
        let said = sh(&script, true, LONG).unwrap();
        let left = Left::by(folder.path());
        assert_eq!((said.exit.code, said.out.as_slice(), said.errors.as_slice()), (Some(7), &b"out\n/\n"[..], &b"wrong\n"[..]));
        assert!(begun.elapsed() < Duration::from_secs(25), "it waited for the helper, which has the pipe still");
        assert_eq!(process::life(left.0, 0), process::Life::Runs);
        let large = sh("head -c 3000000 /dev/zero; kill -TERM $$", false, LONG).unwrap();
        assert_eq!((large.out.len(), large.exit.signal), (3_000_000, Some(libc::SIGTERM)), "all of it, though a pipe holds less");
        assert_eq!(sh("echo wrong >&2", false, LONG).unwrap(), Said { exit: Exit { code: Some(0), signal: None }, out: vec![], errors: vec![] });
    }

    #[test]
    fn one_that_goes_too_far_is_ended_with_all_that_it_started() {
        let folder = tempfile::tempdir().unwrap();
        let begins = format!("sleep 30 & echo $! > '{}'; ", folder.path().join("left").display());
        for (then, within, why) in [("wait", Duration::from_secs(1), "longer than 1 s"), ("while :; do head -c 100000 /dev/zero; done", LONG, "too much")] {
            let said = sh(&format!("{begins}{then}"), true, within).unwrap_err();
            assert!(said.starts_with("/bin/sh: ") && said.contains(why), "{said}");
            let left = Left::by(folder.path());
            let until = Instant::now() + Duration::from_secs(20);
            while process::life(left.0, 0) != process::Life::Ended {
                assert!(Instant::now() < until, "it goes on after: {then}");
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        assert!(run(Path::new("/no/such/program"), &[], &Variables::new(), true, LONG).unwrap_err().starts_with("/no/such/program: "));
    }
}
