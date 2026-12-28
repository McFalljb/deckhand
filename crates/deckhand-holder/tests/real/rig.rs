//! A real holder in a folder of its own, and everything it started ends with the test. If the test's program itself is killed, the
//! place's guard sees to that (`guard.rs`). Besides, the holder has an alarm set that goes along through its upgrades, a child
//! that is this program again has one too, and a keeper that went on ends with the children.

use std::os::fd::AsFd;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use deckhand_holder_wire::launch::{Confinement, Launch, Role, Service, Size};
use deckhand_os::process::{self, Life};
use deckhand_os::{lock, sock};
use rustix::process::Pid;

use crate::guard::Guard;

/// Longer than any test may take (`.config/nextest.toml`).
pub const ALARM: u32 = 90;
pub const SOON: Duration = Duration::from_secs(20);

pub struct Rig {
    pub folder: tempfile::TempDir,
    pub holder: Child,
    pub programs: Programs,
    /// Processes that aren't ours to reap, with their births: a holder's children, a keeper.
    known: Vec<(Pid, u64)>,
    _guard: Guard,
}

/// The program under test, as Deckhand's own: on macOS that takes a signature.
pub struct Programs {
    pub holder: PathBuf,
}

pub fn programs(folder: &Path) -> Programs {
    let holder = Path::new(env!("CARGO_BIN_EXE_deckhand-core"));
    Programs { holder: if cfg!(target_os = "macos") { copy_signed(holder, &folder.join("deckhand-core"), "dev.deckhand.core") } else { holder.into() } }
}

/// Signed by nobody, with that name. No keychain is asked. Never over a file that is there: macOS forgets who a running
/// program is when its file is written over.
pub fn copy_signed(from: &Path, to: &Path, name: &str) -> PathBuf {
    assert!(!to.exists());
    std::fs::copy(from, to).unwrap();
    if cfg!(target_os = "macos") {
        let signed = Command::new("/usr/bin/codesign").args(["-f", "-s", "-", "-i", name]).arg(to).stderr(Stdio::null()).status().unwrap();
        assert!(signed.success());
    }
    to.into()
}

pub fn folder() -> tempfile::TempDir {
    let place = if cfg!(target_os = "macos") { "/private/tmp".into() } else { std::env::temp_dir() }; // a socket's path is short there
    let folder = tempfile::Builder::new().prefix("dh").tempdir_in(place).unwrap();
    for name in ["run", "data"] {
        std::fs::create_dir(folder.path().join(name)).unwrap();
        std::fs::set_permissions(folder.path().join(name), PermissionsExt::from_mode(0o700)).unwrap();
    }
    folder
}

impl Rig {
    pub fn new() -> Self {
        Self::waiting(&[])
    }
    /// So many milliseconds it waits for these (`deckhand_holder::Waits`), and for all else as long as the released one.
    pub fn waiting(waits: &[(&str, u64)]) -> Self {
        Self::begun(waits, |_| {})
    }
    /// `how`: what is different about its start.
    pub fn with(how: impl FnOnce(&mut Command)) -> Self {
        Self::begun(&[], how)
    }
    pub fn begun(waits: &[(&str, u64)], how: impl FnOnce(&mut Command)) -> Self {
        let folder = folder();
        let waits: std::collections::BTreeMap<_, _> = waits.iter().copied().collect();
        std::fs::write(folder.path().join("data/holder-waits.json"), serde_json::to_vec(&waits).unwrap()).unwrap();
        let guard = Guard::of(folder.path());
        let programs = programs(folder.path());
        let mut command = Command::new(&programs.holder);
        command.arg("hold").arg("--run").arg(folder.path().join("run")).arg("--data").arg(folder.path().join("data")).stdin(Stdio::null());
        before(&mut command, || {
            // SAFETY: a system call without conditions.
            unsafe { libc::alarm(ALARM) };
            Ok(())
        });
        how(&mut command);
        let mut rig = Self { holder: command.spawn().unwrap(), programs, folder, known: vec![], _guard: guard };
        rig.wait_until("it listens", |rig| rig.socket().is_some());
        if cfg!(target_os = "macos") {
            let own = format!("process {} is responsible for what its children ask", rig.pid());
            rig.wait_until("it was started by this program, and declines that", |rig| rig.log().contains(&own));
        }
        rig
    }

    /// Another holder for the same folder.
    pub fn another(&self) -> Ends {
        let mut command = Command::new(&self.programs.holder);
        command.arg("hold").arg("--run").arg(self.path("run")).arg("--data").arg(self.path("data")).stdin(Stdio::null());
        before(&mut command, || {
            // SAFETY: a system call without conditions.
            unsafe { libc::alarm(ALARM) };
            Ok(())
        });
        Ends(command.spawn().unwrap())
    }
    /// Whether anybody has the holder's lock.
    pub fn has_lock(&self) -> bool {
        lock::take(&self.path("run/v2"), Instant::now()).unwrap().is_none()
    }

    pub fn path(&self, name: &str) -> PathBuf {
        self.folder.path().join(name)
    }
    pub fn text(&self, name: &str) -> String {
        self.path(name).to_str().unwrap().to_owned()
    }
    pub fn pid(&self) -> i32 {
        self.holder.id() as i32
    }
    pub fn log(&self) -> String {
        std::fs::read_to_string(self.path("run/v2/holder.log")).unwrap_or_default()
    }

    pub fn read(&self, name: &str) -> String {
        std::fs::read_to_string(self.path(name)).unwrap()
    }
    /// The holder's own processes, also those that wait to be reaped.
    pub fn children(&self) -> Vec<i32> {
        let listed = Command::new("/bin/ps").args(["-A", "-o", "ppid=,pid="]).output().unwrap().stdout;
        let listed = String::from_utf8(listed).unwrap();
        let pairs = listed.lines().filter_map(|line| line.trim().split_once(char::is_whitespace));
        pairs.filter(|(parent, _)| *parent == self.pid().to_string()).map(|(_, pid)| pid.trim().parse().unwrap()).collect()
    }
    pub fn threads(&self) -> usize {
        if cfg!(target_os = "linux") {
            return std::fs::read_dir(format!("/proc/{}/task", self.pid())).unwrap().count();
        }
        let listed = Command::new("/bin/ps").args(["-M", "-p", &self.pid().to_string()]).output().unwrap().stdout;
        String::from_utf8(listed).unwrap().lines().count() - 1
    }
    /// How many files the holder has open.
    pub fn open_files(&self) -> usize {
        if cfg!(target_os = "linux") {
            return std::fs::read_dir(format!("/proc/{}/fd", self.pid())).unwrap().count();
        }
        let listed = Command::new("/usr/sbin/lsof").args(["-w", "-n", "-P", "-Ff", "-p", &self.pid().to_string()]).output().unwrap().stdout;
        String::from_utf8(listed).unwrap().lines().filter(|line| line.strip_prefix('f').is_some_and(|n| n.parse::<i32>().is_ok())).count()
    }

    /// As a core finds it: the socket in the folder that somebody listens on.
    pub fn socket(&self) -> Option<PathBuf> {
        let names = std::fs::read_dir(self.path("run/v2")).ok()?.map(|e| e.unwrap().path());
        names.filter(|p| p.extension().is_some_and(|e| e == "sock")).find(|p| sock::connect(p).is_ok())
    }

    pub fn socket_name(&self) -> String {
        let mut names = std::fs::read_dir(self.path("run/v2")).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap());
        names.find(|name| name.ends_with(".sock")).unwrap()
    }
    pub fn guard_children(&mut self) {
        self.children().into_iter().for_each(|child| self.guard(child));
    }

    /// Something that isn't seen but by looking.
    pub fn wait_until(&mut self, what: &str, mut is_so: impl FnMut(&mut Self) -> bool) {
        let start = Instant::now();
        while !is_so(self) {
            assert!(start.elapsed() < SOON, "never: {what}\n{}", self.log());
            std::thread::sleep(Duration::from_millis(3));
        }
    }
    pub fn has_ended(&mut self) -> bool {
        self.holder.try_wait().unwrap().is_some()
    }

    /// Has it ended at the end of the test.
    pub fn guard(&mut self, process: i32) {
        let pid = Pid::from_raw(process).unwrap();
        if let Some(born) = process::born(pid)
            && !self.known.contains(&(pid, born))
        {
            self.known.push((pid, born));
        }
    }
}

/// What the holder's process does before it becomes the holder. System calls only: it is a copy of a program.
#[expect(clippy::disallowed_methods, reason = "this test program has one thread, and forks all the time")]
pub fn before(command: &mut Command, what: impl FnMut() -> std::io::Result<()> + Send + Sync + 'static) {
    // SAFETY: every caller does only what may be done there.
    unsafe { command.pre_exec(what) };
}

/// Another program that a test starts, killed at the end.
pub struct Ends(pub Child);
impl Drop for Ends {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

impl Drop for Rig {
    fn drop(&mut self) {
        if std::thread::panicking() {
            eprintln!("---- the holder's log\n{}", self.log());
        }
        // A keeper that lives would go on as the holder, so its children go first, and it with them
        for (pid, born) in self.known.iter().rev() {
            if process::life(*pid, *born) == Life::Runs {
                let _ = process::signal_group(*pid, libc::SIGKILL);
                let _ = process::signal(*pid, libc::SIGKILL);
            }
        }
        let _ = self.holder.kill();
        let _ = self.holder.wait();
    }
}

// ---- what children there are

pub const SIZE: Size = Size { columns: 90, rows: 30, width: 900, height: 600 };

/// A child that is this program again (`agent.rs`).
pub fn agent(role: Role, words: &[&str]) -> Launch {
    let this = std::env::current_exe().unwrap().to_str().unwrap().to_owned();
    program(role, [&this, "agent"].into_iter().chain(words.iter().copied()).map(String::from).collect())
}
pub fn shell(role: Role, script: &str) -> Launch {
    program(role, ["/bin/sh", "-c", script].map(String::from).into())
}
fn program(role: Role, argv: Vec<String>) -> Launch {
    Launch { argv, env: vec!["PATH=/usr/bin:/bin".into(), "HERE=yes".into()], cwd: "/".into(), label: String::new(), role, confinement: Confinement }
}
pub fn service(rig: &Rig, name: &str) -> Role {
    let place = rig.path("data/services").join(name);
    std::fs::create_dir_all(&place).unwrap();
    std::fs::set_permissions(&place, PermissionsExt::from_mode(0o700)).unwrap();
    let file = |name: &str| place.join(name).to_str().unwrap().to_owned();
    Role::Service(Service { log: file("current.log"), run_lock: file("run.lock"), spec: "abc123".into() })
}

/// Whether there is news on a descriptor before the time is over.
pub fn readable(fd: impl AsFd, most: Duration) -> bool {
    !deckhand_os::poll::wait(&[deckhand_os::poll::Want { name: (), fd: fd.as_fd(), read: true, write: false }], Some(most)).unwrap().is_empty()
}
