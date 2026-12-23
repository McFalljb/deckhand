//! What needs a process with one thread, as the holder is: forking. The usual test runner gives each test a thread of
//! its own, so this file has a `main`, which runs them one after the other on its only one. It understands as much of
//! the runner's arguments as `cargo nextest` uses.
#![cfg(unix)]

use std::io::ErrorKind;
use std::os::fd::AsFd;
use std::os::unix::process::CommandExt;
use std::process::Command;
use std::time::{Duration, Instant};

use deckhand_os::process::{Ends, Exit, fork, reap, reset_signals};
use deckhand_os::{poll, pty};
use rustix::process::Pid;

const TESTS: [(&str, fn()); 3] = [
    ("a_fork_beside_another_thread_is_refused", a_fork_beside_another_thread_is_refused),
    ("a_child_that_panics_ends_there", a_child_that_panics_ends_there),
    ("a_program_on_a_terminal", a_program_on_a_terminal),
];

fn main() {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let has = |arg: &str| args.iter().any(|a| a == arg);
    for (name, test) in TESTS {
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
    assert_eq!(ended(child), Exit { code: Some(7), signal: None });
}

fn a_child_that_panics_ends_there() {
    let child = fork((), |()| panic!("on purpose")).unwrap();
    assert_eq!(ended(child), Exit { code: Some(101), signal: None });
}

/// The whole way of a shell: a terminal, a fork, the terminal taken, and `/bin/sh` in place of the child.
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
