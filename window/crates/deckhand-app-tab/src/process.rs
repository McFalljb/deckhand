//! An app's process: a child in a session and process group of its own, with no terminal, whose
//! exit and output come as events. Signals go to that group only, and only while the child is not
//! reaped, so its number cannot be another's.

use std::path::Path;

use async_channel::Receiver;

use crate::output::Output;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProcessEvent {
    /// It ended: [`Process::reap`] says how.
    Exited,
    /// The last of its output is in.
    #[cfg_attr(not(unix), expect(dead_code))]
    OutputEnded,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Signal {
    Term,
    Kill,
}

/// Dropping it kills the group.
pub struct Process {
    pid: i32,
    reaped: bool,
    pub events: Receiver<ProcessEvent>,
}

impl Process {
    /// The child's, its session's and its group's.
    pub fn pid(&self) -> i32 {
        self.pid
    }
}

#[cfg(unix)]
mod unix {
    use std::io::{self, Read as _};
    use std::os::unix::process::CommandExt as _;
    use std::process::{Command, Stdio};
    use std::thread;
    use std::time::{Duration, Instant};

    use super::*;

    impl Process {
        pub fn spawn(argv: &[String], cwd: &Path, env: Vec<(String, String)>, output: Output) -> io::Result<Self> {
            let (program, args) = argv.split_first().ok_or_else(|| io::Error::other("no program to start"))?;
            let (mut pipe, theirs) = io::pipe()?;
            let mut command = Command::new(program);
            command.args(args).current_dir(cwd).env_clear().envs(env).stdin(Stdio::null()).stdout(theirs.try_clone()?).stderr(theirs);
            // SAFETY: setsid is async-signal-safe and touches no memory of the parent.
            unsafe {
                command.pre_exec(|| if libc::setsid() < 0 { Err(io::Error::last_os_error()) } else { Ok(()) });
            }
            let child = command.spawn()?;
            drop(command); // and its ends of the pipe: the output ends with the child's
            let pid = child.id() as i32;
            let (tx, events) = async_channel::unbounded();
            let process = Self { pid, reaped: false, events };
            let exited = tx.clone();
            thread::Builder::new().name(format!("app {pid} exit")).spawn(move || {
                wait(pid);
                let _ = exited.try_send(ProcessEvent::Exited);
            })?;
            thread::Builder::new().name(format!("app {pid} output")).spawn(move || {
                let mut buf = [0u8; 8192];
                loop {
                    match pipe.read(&mut buf) {
                        Ok(0) => break,
                        Ok(n) => output.push(&buf[..n]),
                        Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                        Err(_) => break,
                    }
                }
                let _ = tx.try_send(ProcessEvent::OutputEnded);
            })?;
            Ok(process)
        }

        pub fn signal(&self, signal: Signal) {
            if !self.reaped {
                let signal = if signal == Signal::Term { libc::SIGTERM } else { libc::SIGKILL };
                // SAFETY: the child leads this group and is not reaped, so the number is still its.
                unsafe { libc::killpg(self.pid, signal) };
            }
        }

        /// Its exit code (128+N: signal N), once: after [`ProcessEvent::Exited`]. None: it runs.
        pub fn reap(&mut self) -> Option<i32> {
            if self.reaped {
                return None;
            }
            let mut status = 0;
            // SAFETY: our own child; status is a valid out value.
            let pid = unsafe { libc::waitpid(self.pid, &mut status, libc::WNOHANG) };
            if pid == 0 {
                return None;
            }
            self.reaped = true;
            Some(match status {
                _ if pid != self.pid => -1,
                s if libc::WIFEXITED(s) => libc::WEXITSTATUS(s),
                s if libc::WIFSIGNALED(s) => 128 + libc::WTERMSIG(s),
                _ => -1,
            })
        }

        /// Waits for it to end; what is left at the deadline gets SIGKILL. For quitting, after SIGTERM.
        pub fn stop_by(mut self, deadline: Instant) {
            while self.reap().is_none() && !self.reaped {
                if Instant::now() >= deadline {
                    return; // drop kills
                }
                thread::sleep(Duration::from_millis(5));
            }
        }
    }

    /// Until the child ended. It stays a zombie, its number taken, for [`Process::reap`].
    fn wait(pid: i32) {
        loop {
            // SAFETY: a zeroed siginfo_t is a valid out value; pid is our child.
            let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
            // SAFETY: as above.
            let r = unsafe { libc::waitid(libc::P_PID, pid as libc::id_t, &mut info, libc::WEXITED | libc::WNOWAIT) };
            if r == 0 || io::Error::last_os_error().kind() != io::ErrorKind::Interrupted {
                return;
            }
        }
    }

    impl Drop for Process {
        fn drop(&mut self) {
            if self.reaped {
                return;
            }
            self.signal(Signal::Kill);
            let pid = self.pid;
            // SIGKILL is certain but not at once: the reaping may wait, this thread not
            thread::spawn(move || {
                // SAFETY: our own child, reaped nowhere else once its Process is gone.
                while unsafe { libc::waitpid(pid, std::ptr::null_mut(), 0) } < 0 && io::Error::last_os_error().kind() == io::ErrorKind::Interrupted {}
            });
        }
    }
}

#[cfg(not(unix))]
mod other {
    use super::*;

    impl Process {
        pub fn spawn(_: &[String], _: &Path, _: Vec<(String, String)>, _: Output) -> std::io::Result<Self> {
            Err(std::io::Error::other("app tabs do not run on this system yet"))
        }
        pub fn signal(&self, _: Signal) {}
        pub fn reap(&mut self) -> Option<i32> {
            (!std::mem::replace(&mut self.reaped, true)).then_some(-1)
        }
        pub fn stop_by(self, _: std::time::Instant) {}
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    fn sh(script: &str) -> (Process, Output) {
        let output = Output::default();
        let argv = ["/bin/sh", "-c", script].map(String::from);
        (Process::spawn(&argv, Path::new("/"), vec![("GREETING".into(), "hi".into())], output.clone()).unwrap(), output)
    }

    fn alive(pid: i32) -> bool {
        // SAFETY: signal 0 only asks.
        unsafe { libc::kill(pid, 0) == 0 }
    }

    #[track_caller]
    fn until(what: &str, mut done: impl FnMut() -> bool) {
        let end = Instant::now() + Duration::from_secs(5);
        while !done() {
            assert!(Instant::now() < end, "never: {what}");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    #[test]
    fn says_how_it_ended_and_what_it_printed() {
        let (mut p, output) = sh("echo $GREETING $PWD; echo no >&2; [ $(ps -o pgid= -p $$) = $$ ] && echo leads; exit 7");
        let mut seen = [p.events.recv_blocking().unwrap(), p.events.recv_blocking().unwrap()];
        seen.sort_by_key(|e| *e == ProcessEvent::OutputEnded);
        assert_eq!(seen, [ProcessEvent::Exited, ProcessEvent::OutputEnded]);
        assert!(alive(p.pid()), "its number stays taken until it is reaped");
        assert_eq!((p.reap(), p.reap()), (Some(7), None));
        assert_eq!(output.tail(9), ["hi /", "no", "leads"]);
        p.signal(Signal::Kill); // nobody's
        let (mut p, _) = sh("kill -ABRT $$");
        while p.events.recv_blocking().unwrap() != ProcessEvent::Exited {}
        assert_eq!(p.reap(), Some(128 + libc::SIGABRT));
        assert!(Process::spawn(&["/no/such/program".into()], Path::new("/"), vec![], Output::default()).is_err());
        assert!(Process::spawn(&["/bin/sh".into()], Path::new("/no/such/dir"), vec![], Output::default()).is_err());
    }

    // The whole group goes, a grandchild and one that ignores SIGTERM included, and nobody else.
    #[test]
    fn dropping_it_leaves_nothing_of_it_running() {
        let (bystander, _) = sh("sleep 60");
        let (p, output) = sh("trap '' TERM; sleep 60 & echo $!; echo ready; wait");
        until("the grandchild", || output.tail(9).len() == 2);
        let (pid, grandchild) = (p.pid(), output.tail(2)[0].parse::<i32>().unwrap());
        p.signal(Signal::Term);
        std::thread::sleep(Duration::from_millis(50));
        assert!(alive(pid));
        p.stop_by(Instant::now() + Duration::from_millis(20));
        until("both to end", || !alive(pid) && !alive(grandchild));
        assert!(alive(bystander.pid()));
    }
}
