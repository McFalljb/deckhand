//! What a test starts ends with it, whatever becomes of the test: also if it is killed. Everything that is started for a place has
//! the place's name in its arguments, and each place has a guard that goes by that. It is a program of its own, in a group of its
//! own: so it is there also if the test is killed with all that it had started.
//! (`lifecycle` in deckhand-serve has one like it: `rig.rs`.)

use std::{
    fs,
    io::{BufRead, BufReader, Write},
    os::unix::{ffi::OsStrExt, process::CommandExt},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

use deckhand_os::process;
use rustix::process::Pid;

const SOON: Duration = Duration::from_secs(20);

pub struct Guard(Child);
impl Guard {
    pub fn of(place: &Path) -> Self {
        let mut guard = this("guard").stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
        guard.stdin.as_mut().unwrap().write_all(place.as_os_str().as_bytes()).unwrap();
        Self(guard)
    }
}
/// The test has ended all of it by then.
impl Drop for Guard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
/// This program once more, in a group of its own.
fn this(word: &str) -> Command {
    let mut command = Command::new(std::env::current_exe().unwrap());
    command.arg(word).process_group(0);
    command
}

/// `guard`: what is said to it is a place, and the end of that is the test's.
pub fn main(ends_all: impl FnOnce(&Path)) {
    let place = PathBuf::from(std::io::read_to_string(std::io::stdin()).unwrap());
    if place.exists() {
        ends_all(&place);
        let _ = fs::remove_dir_all(place);
    }
}

/// Ends all of it. What one of them starts in the meantime is seen in the next round.
pub fn end_all(place: &Path) {
    let start = Instant::now();
    loop {
        let left = processes(place);
        if left.is_empty() {
            return;
        }
        assert!(start.elapsed() < SOON, "it doesn't end: {left:?}");
        for (pid, _) in left {
            let _ = process::signal(pid, libc::SIGKILL);
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}
/// Everything that was started for this place and runs, with its arguments.
pub fn processes(place: &Path) -> Vec<(Pid, String)> {
    let name = place.file_name().and_then(|name| name.to_str()).unwrap_or_default();
    assert!(place.is_absolute() && name.starts_with("dh") && name.len() > 7, "never anybody else's: {place:?}");
    let listed = Command::new("/bin/ps").args(["-A", "-ww", "-o", "pid=,stat=,args="]).output().unwrap();
    // (a list that failed says that nothing runs)
    assert!(listed.status.success(), "no list of what runs: {listed:?}");
    let of_a_line = |line: &str| {
        let (pid, rest) = line.trim_start().split_once(char::is_whitespace)?;
        let (state, arguments) = rest.trim_start().split_once(char::is_whitespace)?;
        let pid = Pid::from_raw(pid.parse().ok()?)?;
        let is_ours = arguments.contains(place.to_str()?) && !state.starts_with('Z') && pid != rustix::process::getpid();
        is_ours.then(|| (pid, arguments.trim().to_owned()))
    };
    String::from_utf8_lossy(&listed.stdout).lines().filter_map(of_a_line).collect()
}

/// `is-killed`: a test in the middle of its work, which says where that is.
pub fn is_killed(place: &Path) -> ! {
    println!("{}", place.display());
    loop {
        std::thread::sleep(SOON);
    }
}
/// With all of its group, as `nextest` does it when a test's time is over, and `timeout`. `has`: how many programs it had started,
/// at least. (Whoever starts another one looks like two for a moment.)
pub fn a_test_that_is_killed_leaves_nothing(has: usize) {
    let mut test = this("is-killed").stdin(Stdio::null()).stdout(Stdio::piped()).spawn().unwrap();
    let mut place = String::new();
    BufReader::new(test.stdout.take().unwrap()).read_line(&mut place).unwrap();
    let place = Path::new(place.trim_end());
    let had = processes(place);
    process::signal_group(Pid::from_child(&test), libc::SIGKILL).unwrap();
    test.wait().unwrap();
    let begin = Instant::now();
    while begin.elapsed() < SOON && (!processes(place).is_empty() || place.exists()) {
        std::thread::sleep(Duration::from_millis(20));
    }
    let left = processes(place);
    left.iter().for_each(|(pid, _)| drop(process::signal(*pid, libc::SIGKILL)));
    assert!(had.len() >= has && left.is_empty() && !place.exists(), "it had {had:?}, and these are left: {left:?}");
}
