//! The tests, and what runs them one after the other. It understands as much of the runner's arguments as `cargo nextest` uses.

use std::io::ErrorKind;
use std::os::fd::{AsFd, AsRawFd};
use std::os::unix::process::CommandExt;
use std::process::Command;
use std::time::{Duration, Instant};

use deckhand_os::process::{Ends, Exit, fork, reap, reset_signals, unreaped};
use deckhand_os::{fd, poll, pty, sock};
use rustix::process::{Pid, Resource, Rlimit, Signal, getrlimit, kill_process, setrlimit};

use super::started::Guard;

const TESTS: &[(&str, fn())] = &[
    ("an_end_is_told_once_whatever_was_forked", an_end_is_told_once_whatever_was_forked),
    ("descriptors_that_did_not_all_arrive_are_refused", descriptors_that_did_not_all_arrive_are_refused),
    #[cfg(target_os = "linux")]
    ("a_program_started_meanwhile_gets_nothing", a_program_started_meanwhile_gets_nothing),
    ("a_fork_beside_another_thread_is_refused", a_fork_beside_another_thread_is_refused),
    ("a_child_that_panics_ends_there", a_child_that_panics_ends_there),
    ("one_that_nobody_asks_about_is_found_and_left_to_be_reaped", one_that_nobody_asks_about_is_found_and_left_to_be_reaped),
    ("a_program_on_a_terminal", a_program_on_a_terminal),
    ("a_copy_lets_go_of_all_but_what_is_kept", a_copy_lets_go_of_all_but_what_is_kept),
    #[cfg(target_os = "linux")]
    ("a_signal_reaches_a_watched_process_or_its_group", a_signal_reaches_a_watched_process_or_its_group),
    #[cfg(target_os = "linux")]
    ("a_group_is_known_when_whoever_led_it_is_gone", a_group_is_known_when_whoever_led_it_is_gone),
];

pub fn main() {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let has = |arg: &str| args.iter().any(|a| a == arg);
    for &(name, test) in TESTS {
        if has("--ignored") {
        } else if has("--list") {
            println!("{name}: test");
        } else if has(name) || !args.iter().any(|a| TESTS.iter().any(|t| t.0 == a)) {
            test();
            println!("test {name} ... ok");
        }
    }
}

const SOON: Option<Duration> = Some(Duration::from_secs(20));

fn readable(fd: &impl AsFd) -> bool {
    !poll::wait(&[poll::Want { name: (), fd: fd.as_fd(), read: true, write: false }], SOON).unwrap().is_empty()
}

fn ended(child: Pid) -> Exit {
    let mut ends = Ends::new().unwrap();
    if ends.watch(child).is_ok() {
        assert!(readable(&ends));
    }
    // it may be told a moment before it can be reaped
    let start = Instant::now();
    loop {
        if let Some(exit) = reap(child).unwrap() {
            return exit;
        }
        assert!(start.elapsed() < SOON.unwrap());
    }
}

fn a_fork_beside_another_thread_is_refused() {
    let (stop, wait) = std::sync::mpsc::channel::<()>();
    let other = std::thread::spawn(move || wait.recv());
    assert_eq!(fork((), |()| std::process::exit(0)).unwrap_err().kind(), ErrorKind::ResourceBusy);
    drop(stop);
    let _ = other.join();
    // it can take a moment until the system has let go of the thread
    let start = Instant::now();
    let child = loop {
        match fork(7, |code| std::process::exit(code)) {
            Err(e) if e.kind() == ErrorKind::ResourceBusy && start.elapsed() < SOON.unwrap() => std::thread::yield_now(),
            child => break child.unwrap(),
        }
    };
    let _guard = Guard(child);
    assert_eq!(ended(child), Exit { code: Some(7), signal: None });
}

fn a_child_that_panics_ends_there() {
    let child = fork((), |()| panic!("on purpose")).unwrap();
    let _guard = Guard(child);
    assert_eq!(ended(child), Exit { code: Some(101), signal: None });
}

/// The whole way of a shell: a terminal, a fork, the terminal taken, and `/bin/sh` in place of the child.
fn one_that_nobody_asks_about_is_found_and_left_to_be_reaped() {
    assert_eq!(unreaped(), None, "there is no child at all");
    let (reader, writer) = fd::pipe().unwrap();
    let child = fork(reader.as_raw_fd(), |reader| {
        // SAFETY: it only waits, for the parent's end of the pipe or for the alarm.
        unsafe {
            libc::alarm(20);
            libc::fcntl(reader, libc::F_SETFL, 0);
            libc::read(reader, [0_u8].as_mut_ptr().cast(), 1);
            libc::_exit(7)
        }
    })
    .unwrap();
    let _guard = Guard(child);
    assert_eq!(unreaped(), None, "it runs");
    kill_process(child, Signal::STOP).unwrap();
    for _ in 0..50 {
        assert_eq!(unreaped(), None, "it is stopped, and that is no end");
        std::thread::sleep(Duration::from_millis(1));
    }
    kill_process(child, Signal::CONT).unwrap();
    rustix::io::write(&writer, b"x").unwrap();
    let start = Instant::now();
    while unreaped().is_none() {
        assert!(start.elapsed() < SOON.unwrap());
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!((unreaped(), unreaped()), (Some(child), Some(child)), "it is only looked at");
    assert_eq!(reap(child).unwrap(), Some(Exit { code: Some(7), signal: None }));
    assert_eq!(unreaped(), None);
}

fn a_program_on_a_terminal() {
    // SAFETY: ignoring a signal needs no code of ours. The shell must not inherit it.
    unsafe { libc::signal(libc::SIGINT, libc::SIG_IGN) };
    let mut size = pty::Size { columns: 91, rows: 17, width: 910, height: 340 };
    let term = pty::open(size).unwrap();
    let script = "stty -echo; echo ready; read x; stty size; stty -icanon; echo raw; read x; kill -INT $$; echo still here";
    let child = fork((term.theirs, script), |(theirs, script)| {
        pty::take(theirs).unwrap();
        reset_signals();
        panic!("{}", Command::new("/bin/sh").args(["-c", script]).exec());
    })
    .unwrap();
    let _guard = Guard(child);
    let mut seen = String::new();
    let mut until = |word: &str| {
        while !seen.contains(word) {
            assert!(readable(&term.ours), "no {word:?} in {seen:?}");
            let mut bytes = [0; 256];
            match rustix::io::read(&term.ours, &mut bytes) {
                Ok(0) | Err(rustix::io::Errno::IO) => panic!("it ended without {word:?}: {seen:?}"),
                n => seen.push_str(str::from_utf8(&bytes[..n.unwrap()]).unwrap()),
            }
        }
    };
    until("ready");
    assert_eq!(pty::front(&term.ours), Some(child), "it leads the group in front");
    assert!(!pty::line_editing(&term.ours));
    (size.columns, size.rows) = (120, 40);
    pty::resize(&term.ours, size).unwrap();
    rustix::io::write(&term.ours, b"\n").unwrap();
    until("40 120");
    until("raw");
    assert!(pty::line_editing(&term.ours));
    rustix::io::write(&term.ours, b"\n").unwrap();
    assert_eq!(ended(child), Exit { code: None, signal: Some(libc::SIGINT) }, "{seen}");
}

/// The child still has copies of all that the parent watches with, until it becomes another program.
fn an_end_is_told_once_whatever_was_forked() {
    let mut ends = Ends::new().unwrap();
    let watched = fork(std::process::id(), wait_to_be_killed).unwrap();
    let _guard = Guard(watched);
    ends.watch(watched).unwrap();
    let with_copies = fork(std::process::id(), wait_to_be_killed).unwrap();
    let _guard = Guard(with_copies);
    kill_process(watched, Signal::KILL).unwrap();
    assert!(readable(&ends));
    assert_eq!(ends.read().unwrap().iter().map(|e| e.0).collect::<Vec<_>>(), [watched]);
    let news = poll::wait(&[poll::Want { name: (), fd: ends.as_fd(), read: true, write: false }], Some(Duration::from_millis(50))).unwrap();
    assert!(news.is_empty(), "told again");
    kill_process(with_copies, Signal::KILL).unwrap();
    for child in [watched, with_copies] {
        assert_eq!(ended(child), Exit { code: None, signal: Some(9) });
    }
}

/// Or until the test program is gone.
fn wait_to_be_killed(parent: u32) -> ! {
    while std::os::unix::process::parent_id() == parent {
        std::thread::sleep(Duration::from_millis(50));
    }
    std::process::exit(1)
}

/// This process may have two more, and five are sent.
fn descriptors_that_did_not_all_arrive_are_refused() {
    let open = || std::fs::read_dir("/dev/fd").unwrap().count();
    let (a, b) = sock::pair().unwrap();
    let (_reader, writer) = fd::pipe().unwrap();
    sock::send(&a, b"x", &[writer.as_fd(); 5]).unwrap();
    let before = open();
    let was = getrlimit(Resource::Nofile);
    let next = writer.try_clone().unwrap().as_raw_fd() as u64; // the lowest number that is free
    setrlimit(Resource::Nofile, Rlimit { current: Some(next + 2), ..was }).unwrap();
    let got = sock::receive(&b, &mut [0; 8]);
    setrlimit(Resource::Nofile, was).unwrap();
    assert!(got.is_err(), "{got:?}");
    assert_eq!(open(), before, "those that did arrive are closed");
}

/// Another thread forks at any moment while descriptors are made, as `Command` does. The copy has no other than those
/// that a started program may have.
#[cfg(target_os = "linux")]
fn a_program_started_meanwhile_gets_nothing() {
    const COPIES: usize = 150;
    use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
    /// How many it would pass on. Only system calls, as is right between a fork and an exec.
    fn passed_on() -> i32 {
        // SAFETY: it asks for a number's flags, and says so if nothing is open there.
        (0..200).filter(|n| matches!(unsafe { libc::fcntl(*n, libc::F_GETFD) }, flags @ 0.. if flags & libc::FD_CLOEXEC == 0)).count() as i32
    }
    let makers: [(&str, fn()); 3] = [("a pipe", || drop(fd::pipe())), ("a pair", || drop(sock::pair())), ("a socket", || drop(sock::connect("/nowhere".as_ref())))];
    /// Tells the other thread to end, however this one leaves: the scope waits for it.
    struct Stop<'a>(&'a AtomicBool);
    impl Drop for Stop<'_> {
        fn drop(&mut self) {
            self.0.store(true, SeqCst);
        }
    }
    let expected = passed_on();
    for (what, make) in makers {
        let stop = AtomicBool::new(false);
        let leaks = std::thread::scope(|threads| {
            threads.spawn(|| {
                while !stop.load(SeqCst) {
                    make();
                }
            });
            let _stop = Stop(&stop);
            let mut leaks = 0;
            for _ in 0..COPIES {
                // SAFETY: the child makes system calls only, and ends.
                match unsafe { libc::fork() } {
                    // SAFETY: it ends the child, and nothing else.
                    0 => unsafe { libc::_exit(i32::from(passed_on() != expected)) },
                    -1 => panic!("fork: {}", std::io::Error::last_os_error()),
                    child => {
                        let child = Guard(Pid::from_raw(child).unwrap());
                        leaks += ended(child.0).code.unwrap();
                    }
                }
            }
            leaks
        });
        assert_eq!(leaks, 0, "{what} in {leaks} of {COPIES} copies");
    }
}

/// The kept ones are the lowest, a middle one and one above a lowered limit, each with neighbours that aren't kept.
fn a_copy_lets_go_of_all_but_what_is_kept() {
    let ends: Vec<_> = (0..20).flat_map(|_| <[_; 2]>::from(fd::pipe().unwrap())).collect();
    let numbers: Vec<_> = ends.iter().map(|end| end.as_raw_fd()).collect();
    let kept = [numbers[0], numbers[21], *numbers.last().unwrap()];
    let child = fork((numbers, kept), |(numbers, kept)| {
        // SAFETY: what owned them is in the parent's stack frames, and this process never returns there.
        unsafe { fd::close_all_but(&[kept[2], kept[0], kept[1]]) };
        // SAFETY: it asks for a number's flags, and says so if nothing is open there.
        let is_open = |n: &i32| unsafe { libc::fcntl(*n, libc::F_GETFD) } != -1;
        let right = numbers.iter().all(|n| is_open(n) == kept.contains(n)) && [0, 1, 2].iter().all(is_open);
        std::process::exit(if right { 0 } else { 1 })
    })
    .unwrap();
    let _guard = Guard(child);
    assert_eq!(ended(child), Exit { code: Some(0), signal: None });
    assert!(ends.iter().all(|end| rustix::io::fcntl_getfd(end).is_ok()), "ours stay");
}

#[cfg(target_os = "linux")]
fn a_signal_reaches_a_watched_process_or_its_group() {
    for group in [false, true] {
        let (mut reader, writer) = std::io::pipe().unwrap();
        let mut ends = Ends::new().unwrap();
        let child = fork(writer, |writer| {
            rustix::process::setsid().unwrap();
            let mut shell = Command::new("/bin/sh");
            // the second one ends by itself, too
            panic!("{}", shell.args(["-c", "sleep 3 & echo ready; wait"]).stdout(writer).exec());
        })
        .unwrap();
        let _guard = Guard(child);
        assert!(ends.signal(child, libc::SIGTERM, group).is_none(), "it isn't watched yet");
        ends.watch(child).unwrap();
        std::io::Read::read_exact(&mut reader, &mut [0; 6]).unwrap();
        ends.signal(child, libc::SIGTERM, group).unwrap().unwrap();
        assert_eq!(ended(child), Exit { code: None, signal: Some(libc::SIGTERM) });
        // whoever is left has the pipe still
        let left = poll::wait(&[poll::Want { name: (), fd: reader.as_fd(), read: true, write: false }], Some(Duration::from_millis(if group { 2000 } else { 200 }))).unwrap();
        assert_eq!(left.is_empty(), !group);
        if !group {
            deckhand_os::process::signal_group(child, libc::SIGKILL).unwrap(); // as long as somebody is in it, the number is its own
        }
        assert_eq!(ends.read().unwrap(), [(child, None)]);
    }
    assert!(deckhand_os::process::signal_group(Pid::INIT, 0).is_err(), "that would be everybody");
}

/// It has ended, was reaped, and its end was read. By then its number can be anybody's, so nothing goes by that.
#[cfg(target_os = "linux")]
fn a_group_is_known_when_whoever_led_it_is_gone() {
    let (mut reader, writer) = std::io::pipe().unwrap();
    // (the one that it leaves ends with this pipe, also when the test fails)
    let (input, _open) = std::io::pipe().unwrap();
    let child = fork((writer, input), |(writer, input)| {
        rustix::process::setsid().unwrap();
        panic!("{}", Command::new("/bin/sh").args(["-c", "exec 3<&0; cat <&3 & echo ready; wait"]).stdin(input).stdout(writer).exec());
    })
    .unwrap();
    let _guard = Guard(child);
    let mut ends = Ends::new().unwrap();
    ends.watch(child).unwrap();
    std::io::Read::read_exact(&mut reader, &mut [0; 6]).unwrap();
    kill_process(child, Signal::KILL).unwrap();
    assert_eq!(ended(child), Exit { code: None, signal: Some(9) });
    assert_eq!(ends.read().unwrap(), [(child, None)]);
    let left = |most: u64| poll::wait(&[poll::Want { name: (), fd: reader.as_fd(), read: true, write: false }], Some(Duration::from_millis(most))).unwrap().is_empty();
    assert!(left(100), "it has the pipe still");
    assert_eq!(ends.signal(child, libc::SIGKILL, true).map(|sent| sent.is_ok()), Some(true));
    assert!(!left(2000), "it is gone");
    // (until somebody has reaped it, it is in the group still)
    let until = Instant::now() + Duration::from_secs(5);
    while ends.signal(child, libc::SIGKILL, true).unwrap().is_ok() {
        assert!(Instant::now() < until, "nobody is left");
        std::thread::sleep(Duration::from_millis(1));
    }
    ends.unwatch(child);
    assert!(ends.signal(child, libc::SIGKILL, true).is_none());
}
