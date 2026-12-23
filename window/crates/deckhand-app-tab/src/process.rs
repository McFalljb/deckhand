//! An app's process: a child in a session and process group of its own, with no terminal, whose
//! exit and output come as events. It gets its output pipe and no other file of ours, and runs only
//! once its number is known to whoever must know it.
//!
//! What the child started belongs to it, and may outlive it: signals go to the group, and the group
//! is over only when nothing of it runs. Its number is the group's until then, and no signal goes to
//! it after.

use std::cell::Cell;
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

/// Dropping it kills the group, whether the child it began with still runs or not.
pub struct Process {
    pid: i32,
    /// The leader has exited and its exit code has been read via `WNOWAIT`.
    exited: bool,
    /// The leader zombie has been reaped (only after no other process remains in its group, or on Drop after SIGKILL).
    reaped: Cell<bool>,
    /// Nothing of the group is left: its number may be another's and no further signal may go to it.
    over: Cell<bool>,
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
    use std::thread;
    use std::time::{Duration, Instant};

    use super::*;

    impl Process {
        /// `register` gets the child's number before the child runs its first instruction (macOS;
        /// elsewhere it may run already).
        pub fn spawn(argv: &[String], cwd: &Path, env: &[(String, String)], output: Output, register: impl FnOnce(i32)) -> io::Result<Self> {
            let (program, _) = argv.split_first().ok_or_else(|| io::Error::other("no program to start"))?;
            let (mut pipe, theirs) = io::pipe()?;
            let pid = launch::start(program, argv, cwd, env, &theirs)?;
            drop(theirs); // the output ends with the child's ends
            let (tx, events) = async_channel::unbounded();
            let process = Self { pid, exited: false, reaped: Cell::new(false), over: Cell::new(false), events };
            register(pid);
            let exited = tx.clone();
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
            launch::run(pid);
            thread::Builder::new().name(format!("app {pid} exit")).spawn(move || {
                wait(pid);
                let _ = exited.try_send(ProcessEvent::Exited);
            })?;
            Ok(process)
        }

        /// To all of the group.
        pub fn signal(&self, signal: Signal) {
            if !self.over.get() {
                let signal = if signal == Signal::Term { libc::SIGTERM } else { libc::SIGKILL };
                // SAFETY: `!self.over` implies `!self.reaped` (the leader is alive or an unreaped zombie),
                // so POSIX guarantees `self.pid` cannot be reused as another process group's PGID.
                unsafe { libc::killpg(self.pid, signal) };
            }
        }

        /// Whether the child has exited and nothing else of its group runs (reaping the leader zombie once clear).
        pub fn over(&self) -> bool {
            if self.over.get() {
                return true;
            }
            if self.exited && !group_has_others(self.pid) {
                self.over.set(true);
                if !self.reaped.replace(true) {
                    // SAFETY: our own exited child, reaped once no descendants remain.
                    unsafe { libc::waitpid(self.pid, std::ptr::null_mut(), libc::WNOHANG) };
                }
            }
            self.over.get()
        }

        /// Its exit code (128+N: signal N), once: after [`ProcessEvent::Exited`]. None: it runs.
        /// Keeps the leader unreaped (`WNOWAIT`) until [`Self::over`] confirms no descendants remain,
        /// preventing OS PGID reuse before group signals finish.
        pub fn reap(&mut self) -> Option<i32> {
            if self.exited {
                return None;
            }
            // SAFETY: zeroed siginfo_t is a valid out value; `self.pid` is our unreaped child.
            let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
            // SAFETY: as above; `WNOWAIT` inspects exit status without releasing the PID.
            let r = unsafe { libc::waitid(libc::P_PID, self.pid as libc::id_t, &mut info, libc::WEXITED | libc::WNOHANG | libc::WNOWAIT) };
            if r != 0 {
                // ECHILD or error: mark exited/reaped so we don't spin.
                self.exited = true;
                self.reaped.set(true);
                self.over.set(true);
                return Some(-1);
            }
            if siginfo_pid(&info) != self.pid || ![libc::CLD_EXITED, libc::CLD_KILLED, libc::CLD_DUMPED].contains(&info.si_code) {
                return None;
            }
            self.exited = true;
            let status = siginfo_status(&info);
            let code = if info.si_code == libc::CLD_EXITED { status } else { 128 + status };
            self.over(); // reaps immediately when no descendants survived
            Some(code)
        }

        /// Waits for the group to end; what is left at the deadline gets SIGKILL. For quitting,
        /// after SIGTERM.
        pub fn stop_by(mut self, deadline: Instant) {
            loop {
                self.reap();
                if self.over() || Instant::now() >= deadline {
                    return; // drop kills
                }
                thread::sleep(Duration::from_millis(5));
            }
        }
    }

    #[cfg(target_os = "linux")]
    fn siginfo_pid(info: &libc::siginfo_t) -> libc::pid_t {
        // SAFETY: waitid(WEXITED) populates si_pid on Linux glibc/musl siginfo_t.
        unsafe { info.si_pid() }
    }

    #[cfg(not(target_os = "linux"))]
    fn siginfo_pid(info: &libc::siginfo_t) -> libc::pid_t {
        info.si_pid
    }

    #[cfg(target_os = "linux")]
    fn siginfo_status(info: &libc::siginfo_t) -> libc::c_int {
        // SAFETY: waitid(WEXITED) populates si_status on Linux glibc/musl siginfo_t.
        unsafe { info.si_status() }
    }

    #[cfg(not(target_os = "linux"))]
    fn siginfo_status(info: &libc::siginfo_t) -> libc::c_int {
        info.si_status
    }

    /// Until the child ended. It stays a zombie, its number taken, for [`Process::reap`].
    fn wait(pid: i32) {
        loop {
            // SAFETY: a zeroed siginfo_t is a valid out value; pid is our child.
            let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
            // SAFETY: as above.
            let r = unsafe { libc::waitid(libc::P_PID, pid as libc::id_t, &mut info, libc::WEXITED | libc::WNOWAIT) };
            if r == 0 && ![libc::CLD_EXITED, libc::CLD_KILLED, libc::CLD_DUMPED].contains(&info.si_code) {
                thread::sleep(Duration::from_millis(20)); // macOS tells of a stopped child too, though not asked
            } else if r == 0 || io::Error::last_os_error().kind() != io::ErrorKind::Interrupted {
                return;
            }
        }
    }

    /// True if any process other than the leader `pgid` itself still belongs to process group `pgid`.
    #[cfg(target_os = "macos")]
    fn group_has_others(pgid: i32) -> bool {
        unsafe extern "C" {
            fn proc_listpgrppids(pgrpid: libc::pid_t, buffer: *mut libc::c_void, buffersize: libc::c_int) -> libc::c_int;
        }
        let mut pids = [0 as libc::pid_t; 8];
        // SAFETY: `pids` is a valid writable buffer of `size_of_val(&pids)` bytes.
        // Note: unlike `proc_listpids`, `proc_listpgrppids` returns the count of PIDs (not bytes).
        let count = unsafe { proc_listpgrppids(pgid, pids.as_mut_ptr().cast(), std::mem::size_of_val(&pids) as libc::c_int) };
        if count <= 0 {
            return false;
        }
        let count = (count as usize).min(pids.len());
        count > 1 || pids[0] != pgid
    }

    #[cfg(not(target_os = "macos"))]
    fn group_has_others(pgid: i32) -> bool {
        let Ok(entries) = std::fs::read_dir("/proc") else { return false };
        for entry in entries.flatten() {
            let Some(pid) = entry.file_name().to_str().and_then(|s| s.parse::<i32>().ok()) else { continue };
            if pid == pgid {
                continue;
            }
            let Ok(stat) = std::fs::read_to_string(entry.path().join("stat")) else { continue };
            let Some((_, after)) = stat.rsplit_once(") ") else { continue };
            if after.split_whitespace().nth(2).and_then(|s| s.parse::<i32>().ok()) == Some(pgid) {
                return true;
            }
        }
        false
    }

    impl Drop for Process {
        fn drop(&mut self) {
            self.signal(Signal::Kill);
            self.over.set(true);
            if self.reaped.replace(true) {
                return;
            }
            let pid = self.pid;
            // SIGKILL is certain but not at once: the reaping may wait, this thread not
            thread::spawn(move || {
                // SAFETY: our own child, reaped nowhere else once its Process is gone.
                while unsafe { libc::waitpid(pid, std::ptr::null_mut(), 0) } < 0 && io::Error::last_os_error().kind() == io::ErrorKind::Interrupted {}
            });
        }
    }
}

/// Starting a child: a session of its own, /dev/null and the output pipe, no other file.
#[cfg(target_os = "macos")]
mod launch {
    use std::ffi::{CString, c_char, c_int};
    use std::io;
    use std::os::fd::AsRawFd as _;
    use std::path::{Path, PathBuf};
    use std::ptr;

    /// POSIX_SPAWN_SETSID (sys/spawn.h), which the libc crate has not.
    const SETSID: c_int = 0x0400;

    fn check(code: c_int) -> io::Result<()> {
        if code == 0 { Ok(()) } else { Err(io::Error::from_raw_os_error(code)) }
    }

    struct Attributes(libc::posix_spawnattr_t);
    impl Drop for Attributes {
        fn drop(&mut self) {
            // SAFETY: made by posix_spawnattr_init.
            unsafe { libc::posix_spawnattr_destroy(&mut self.0) };
        }
    }

    struct Actions(libc::posix_spawn_file_actions_t);
    impl Drop for Actions {
        fn drop(&mut self) {
            // SAFETY: made by posix_spawn_file_actions_init.
            unsafe { libc::posix_spawn_file_actions_destroy(&mut self.0) };
        }
    }

    /// The program's file: a name without a slash is looked for on the child's own PATH, a relative
    /// path starts at its directory.
    fn find(program: &str, cwd: &Path, env: &[(String, String)]) -> io::Result<PathBuf> {
        if program.contains('/') {
            return Ok(cwd.join(program));
        }
        let path = env.iter().rfind(|(k, _)| k == "PATH").map_or("/usr/bin:/bin", |(_, v)| v);
        let runs = |file: &PathBuf| {
            let name = CString::new(file.as_os_str().as_encoded_bytes()).ok();
            // SAFETY: a NUL-terminated path.
            file.is_file() && name.is_some_and(|name| unsafe { libc::access(name.as_ptr(), libc::X_OK) } == 0)
        };
        std::env::split_paths(path).map(|dir| cwd.join(dir).join(program)).find(runs).ok_or_else(|| io::ErrorKind::NotFound.into())
    }

    /// The child, stopped before its first instruction ([`run`]).
    pub fn start(program: &str, argv: &[String], cwd: &Path, env: &[(String, String)], out: &io::PipeWriter) -> io::Result<i32> {
        let cwd = std::path::absolute(cwd)?;
        let file = CString::new(find(program, &cwd, env)?.into_os_string().into_encoded_bytes())?;
        let cwd = CString::new(cwd.into_os_string().into_encoded_bytes())?;
        let argv = argv.iter().map(|a| CString::new(a.as_str())).collect::<Result<Vec<_>, _>>()?;
        let env = env.iter().map(|(k, v)| CString::new(format!("{k}={v}"))).collect::<Result<Vec<_>, _>>()?;
        let pointers = |strings: &[CString]| strings.iter().map(|s| s.as_ptr().cast_mut()).chain([ptr::null_mut()]).collect::<Vec<*mut c_char>>();
        let (argv, env) = (pointers(&argv), pointers(&env));

        // CLOEXEC_DEFAULT: only what the file actions name stays open. The mask and SIGPIPE are ours
        // changed (Rust ignores SIGPIPE), and would be the child's too.
        let flags = SETSID | libc::POSIX_SPAWN_CLOEXEC_DEFAULT | libc::POSIX_SPAWN_START_SUSPENDED | libc::POSIX_SPAWN_SETSIGDEF | libc::POSIX_SPAWN_SETSIGMASK;
        let (out, mut pid) = (out.as_raw_fd(), 0);
        // SAFETY: attributes, actions and signal sets are initialized before use and freed by their
        // owners; every string and array outlives the calls and ends with NUL or null.
        unsafe {
            let mut attributes = Attributes(ptr::null_mut());
            check(libc::posix_spawnattr_init(&mut attributes.0))?;
            check(libc::posix_spawnattr_setflags(&mut attributes.0, flags as _))?;
            let mut signals: libc::sigset_t = std::mem::zeroed();
            libc::sigemptyset(&mut signals);
            check(libc::posix_spawnattr_setsigmask(&mut attributes.0, &signals))?;
            libc::sigaddset(&mut signals, libc::SIGPIPE);
            check(libc::posix_spawnattr_setsigdefault(&mut attributes.0, &signals))?;
            let mut actions = Actions(ptr::null_mut());
            check(libc::posix_spawn_file_actions_init(&mut actions.0))?;
            check(libc::posix_spawn_file_actions_addopen(&mut actions.0, 0, c"/dev/null".as_ptr(), libc::O_RDONLY, 0))?;
            check(libc::posix_spawn_file_actions_adddup2(&mut actions.0, out, 1))?;
            check(libc::posix_spawn_file_actions_adddup2(&mut actions.0, out, 2))?;
            check(libc::posix_spawn_file_actions_addchdir_np(&mut actions.0, cwd.as_ptr()))?;
            // (the p: a script without #! is sh's, as for execvp)
            check(libc::posix_spawnp(&mut pid, file.as_ptr(), &actions.0, &attributes.0, argv.as_ptr(), env.as_ptr()))?;
        }
        Ok(pid)
    }

    pub fn run(pid: i32) {
        // SAFETY: our own child, not reaped.
        unsafe { libc::kill(pid, libc::SIGCONT) };
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
mod launch {
    use std::io;
    use std::os::unix::process::CommandExt as _;
    use std::path::Path;
    use std::process::{Command, Stdio};

    /// It runs at once: there is no frame channel here whose HELLO could come too early.
    pub fn start(program: &str, argv: &[String], cwd: &Path, env: &[(String, String)], out: &io::PipeWriter) -> io::Result<i32> {
        let mut command = Command::new(program);
        command.args(&argv[1..]).current_dir(cwd).env_clear().envs(env.iter().map(|(k, v)| (k, v))).stdin(Stdio::null()).stdout(out.try_clone()?).stderr(out.try_clone()?);
        // SAFETY: both calls are async-signal-safe and touch no memory of the parent.
        unsafe {
            #[expect(clippy::disallowed_methods, reason = "goes when this start moves to posix_spawn (docs/plans/rust-core-rewrite.md, W2-F)")]
            command.pre_exec(|| {
                #[cfg(target_os = "linux")]
                libc::syscall(libc::SYS_close_range, 3u32, u32::MAX, libc::CLOSE_RANGE_CLOEXEC);
                if libc::setsid() < 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
            });
        }
        Ok(command.spawn()?.id() as i32)
    }

    pub fn run(_: i32) {}
}

#[cfg(not(unix))]
mod other {
    use super::*;

    impl Process {
        pub fn spawn(_: &[String], _: &Path, _: &[(String, String)], _: Output, _: impl FnOnce(i32)) -> std::io::Result<Self> {
            Err(std::io::Error::other("app tabs do not run on this system yet"))
        }
        pub fn signal(&self, _: Signal) {}
        pub fn over(&self) -> bool {
            self.over.set(true);
            true
        }
        pub fn reap(&mut self) -> Option<i32> {
            self.reaped.set(true);
            (!std::mem::replace(&mut self.exited, true)).then_some(-1)
        }
        pub fn stop_by(self, _: std::time::Instant) {}
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::program;
    use std::time::{Duration, Instant};

    fn sh(script: &str) -> (Process, Output) {
        let output = Output::default();
        let argv = ["/bin/sh", "-c", script].map(String::from);
        (Process::spawn(&argv, Path::new("/"), &[("GREETING".into(), "hi".into())], output.clone(), |_| ()).unwrap(), output)
    }

    fn alive(pid: i32) -> bool {
        // SAFETY: signal 0 only asks.
        unsafe { libc::kill(pid, 0) == 0 }
    }

    #[track_caller]
    fn until(what: &str, mut done: impl FnMut() -> bool) {
        let end = Instant::now() + Duration::from_secs(60);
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
        for (program, cwd) in [("/no/such/program", "/"), ("no-such-program", "/"), ("/bin/sh", "/no/such/dir")] {
            assert!(Process::spawn(&[program.into()], Path::new(cwd), &[], Output::default(), |_| panic!("nothing started")).is_err(), "{program} in {cwd}");
        }
    }

    // A name is looked for on the PATH the child gets, a path from where it starts.
    #[test]
    fn finds_the_program_as_the_child_would() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("bin")).unwrap();
        let tool = dir.path().join("bin/dh-tool");
        program::write(&tool, "#!/bin/sh\necho \"$1\" in $(/bin/pwd -P)\n");
        let place = format!("it in {}", dir.path().canonicalize().unwrap().display());
        let on_path = [("PATH".to_string(), format!("/nowhere:{}", dir.path().join("bin").display()))];
        for (program, env) in [("dh-tool", &on_path[..]), ("bin/dh-tool", &[]), ("./bin/dh-tool", &[])] {
            let output = Output::default();
            let p = Process::spawn(&[program.into(), "it".into()], dir.path(), env, output.clone(), |_| ()).unwrap();
            while p.events.recv_blocking().unwrap() != ProcessEvent::OutputEnded {}
            assert_eq!(output.tail(9), [place.as_str()], "{program}");
        }
    }

    // Of all that is open here it gets nothing but its output, not even what any child may inherit.
    #[test]
    fn inherits_no_file_of_ours() {
        use std::os::fd::AsRawFd as _;
        let (theirs, ours) = std::io::pipe().unwrap();
        for fd in [theirs.as_raw_fd(), ours.as_raw_fd()] {
            // SAFETY: a file of this test's own.
            assert_eq!(unsafe { libc::fcntl(fd, libc::F_SETFD, 0) }, 0);
        }
        let (p, output) = sh(&format!("for fd in {} {}; do [ -e /dev/fd/$fd ] && echo open $fd; done; [ -p /dev/fd/1 ] && [ -c /dev/fd/0 ] && echo its own", theirs.as_raw_fd(), ours.as_raw_fd()));
        while p.events.recv_blocking().unwrap() != ProcessEvent::OutputEnded {}
        assert_eq!(output.tail(9), ["its own"]);
        // and a signal this process ignores is not ignored there
        let (mut p, _) = sh("kill -PIPE $$; exit 0");
        while p.events.recv_blocking().unwrap() != ProcessEvent::Exited {}
        assert_eq!(p.reap(), Some(128 + libc::SIGPIPE));
    }

    // However long it takes to tell who must know its number, it has not run before that.
    #[cfg(target_os = "macos")]
    #[test]
    fn does_not_run_before_its_number_is_known() {
        let dir = tempfile::tempdir().unwrap();
        let (ran, output, mut registered) = (dir.path().join("ran"), Output::default(), 0);
        let argv = ["/bin/sh", "-c", &format!("echo $$ > {}; echo $$", ran.display())].map(String::from);
        let p = Process::spawn(&argv, dir.path(), &[], output.clone(), |pid| {
            std::thread::sleep(Duration::from_millis(150));
            assert!(alive(pid) && !ran.exists(), "it ran");
            // SAFETY: only asks.
            assert_eq!(unsafe { (libc::getpgid(pid), libc::getsid(pid)) }, (pid, pid), "what its HELLO is checked against");
            registered = pid;
        })
        .unwrap();
        while p.events.recv_blocking().unwrap() != ProcessEvent::OutputEnded {}
        assert!(ran.exists() && registered == p.pid());
        assert_eq!(output.tail(9), [registered.to_string()]);
    }

    // Stopped is not ended, however often it is; and then its end is still told.
    #[test]
    fn a_stopped_child_has_not_ended() {
        let (mut p, output) = sh("echo ready; sleep 0.1; exit 4");
        until("it to run", || output.tail(1) == ["ready"]);
        // SAFETY: our own child, not reaped.
        unsafe { libc::kill(p.pid(), libc::SIGSTOP) };
        std::thread::sleep(Duration::from_millis(150));
        assert!(p.events.is_empty() && p.reap().is_none());
        // SAFETY: as above.
        unsafe { libc::kill(p.pid(), libc::SIGCONT) };
        while p.events.recv_blocking().unwrap() != ProcessEvent::Exited {}
        assert_eq!(p.reap(), Some(4));
    }

    // The whole group goes, a grandchild and one that ignores SIGTERM included, and nobody else.
    #[test]
    fn dropping_it_leaves_nothing_of_it_running() {
        let (bystander, _) = sh("sleep 300");
        let (p, output) = sh("trap '' TERM; sleep 300 & echo $!; echo ready; wait");
        until("the grandchild", || output.tail(9).len() == 2);
        let (pid, grandchild) = (p.pid(), output.tail(2)[0].parse::<i32>().unwrap());
        p.signal(Signal::Term);
        std::thread::sleep(Duration::from_millis(50));
        assert!(alive(pid));
        p.stop_by(Instant::now() + Duration::from_millis(20));
        until("both to end", || !alive(pid) && !alive(grandchild));
        assert!(alive(bystander.pid()));
    }

    // The child may go first: what it started is still its, and goes too, and so ends the output.
    #[test]
    fn what_outlives_the_child_is_ended_too() {
        let wrapper = "(trap '' TERM; echo $(exec sh -c 'echo $PPID'); while :; do sleep 0.05; done) & trap 'exit 3' TERM; echo ready; while :; do sleep 0.01; done";
        for by_deadline in [true, false] {
            let (mut p, output) = sh(wrapper);
            until("both", || output.tail(9).len() == 2);
            let grandchild = output.tail(9).iter().find_map(|l| l.parse::<i32>().ok()).unwrap();
            let events = p.events.clone();
            p.signal(Signal::Term);
            assert_eq!(events.recv_blocking(), Ok(ProcessEvent::Exited), "the output goes on");
            if by_deadline {
                let deadline = Instant::now() + Duration::from_millis(50);
                p.stop_by(deadline);
                assert!(Instant::now() >= deadline, "it had its time");
            } else {
                assert_eq!(p.reap(), Some(3));
                assert!(!p.over() && alive(grandchild));
                drop(p);
            }
            until("the grandchild to end", || !alive(grandchild));
            assert_eq!(events.recv_blocking(), Ok(ProcessEvent::OutputEnded));
        }
    }
}
