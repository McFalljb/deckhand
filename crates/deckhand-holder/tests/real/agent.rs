//! What the children of a holder under test do: `real agent WHAT ...`. Every one of them ends by itself: it has an alarm.

use std::io::{BufRead, Write};
use std::os::fd::{AsRawFd, BorrowedFd};
use std::process::exit;
use std::time::Duration;

use rustix::process::{Resource, getrlimit};

pub fn main(words: &[&str]) -> ! {
    // SAFETY: a system call without conditions.
    unsafe { libc::alarm(crate::rig::ALARM) };
    match *words {
        ["about"] => about(),
        ["log-after", gate] => {
            let out = rustix::fs::fstat(std::io::stdout()).unwrap();
            let err = rustix::fs::fstat(std::io::stderr()).unwrap();
            assert_eq!(rustix::fs::FileType::from_raw_mode(out.st_mode), rustix::fs::FileType::Fifo);
            assert_eq!((out.st_dev, out.st_ino), (err.st_dev, err.st_ino));
            let child = deckhand_os::process::fork(gate.to_owned(), |gate| {
                // SAFETY: the alarm ends this stand-in even after a test crash. Rust owns neither service lock.
                unsafe {
                    libc::alarm(5);
                    libc::close(100);
                    libc::close(101);
                }
                std::fs::write(format!("{gate}-ready"), "").unwrap();
                while !std::path::Path::new(&gate).exists() {
                    std::thread::sleep(Duration::from_millis(5));
                }
                eprintln!("tail");
                exit(0);
            })
            .unwrap();
            println!("child={}", child.as_raw_nonzero());
        }
        ["close-locks", directory] => {
            about();
            // SAFETY: these are this fixture's two inherited locks, not owned by Rust.
            unsafe {
                libc::close(100);
                libc::close(101);
            }
            std::io::stdout().flush().unwrap();
            std::fs::write(std::path::Path::new(directory).join("executed"), std::process::id().to_string()).unwrap();
            std::thread::sleep(Duration::from_secs(10));
        }
        ["numbers", every] => numbers(every.parse().unwrap()),
        ["echo"] => echo(),
        ["leaves", late] => leaves(late, false),
        ["leaves", late, "in a group of its own"] => leaves(late, true),
        _ => panic!("no agent does {words:?}"),
    }
    std::io::stdout().flush().unwrap();
    exit(0)
}

/// Everything that a program can find out about how it was started, a line each.
fn about() {
    let mut said = String::new();
    let mut say = |what: &str, value: String| said.push_str(&format!("{what}={value}\n"));
    let mut open: Vec<i32> = std::fs::read_dir("/dev/fd").unwrap().filter_map(|e| e.ok()?.file_name().to_str()?.parse().ok()).collect();
    // SAFETY: it only asks for the flags. The listing's own is closed by now, and doesn't count.
    open.retain(|n| unsafe { libc::fcntl(*n, libc::F_GETFD) } != -1);
    open.sort_unstable();
    say("open", format!("{open:?}"));
    say(
        "waits",
        format!(
            "{:?}",
            open.iter()
                .map(|n| {
                    // SAFETY: it only asks for the flags of one that is open.
                    unsafe { libc::fcntl(*n, libc::F_GETFL) & libc::O_NONBLOCK == 0 }
                })
                .collect::<Vec<_>>()
        ),
    );
    let files = getrlimit(Resource::Nofile);
    say("files", format!("{:?} of {:?}", files.current, files.maximum));
    let mut env: Vec<_> = std::env::vars().filter(|(name, _)| !name.starts_with("__CF")).map(|(name, value)| format!("{name}={value}")).collect();
    env.sort_unstable();
    say("env", env.join(","));
    say("folder", std::env::current_dir().unwrap().display().to_string());
    say("mask", format!("{:03o}", rustix::process::umask(rustix::fs::Mode::empty()).as_raw_mode()));
    let me = rustix::process::getpid();
    say("leads", format!("{}", rustix::process::getsid(None) == Ok(me) && rustix::process::getpgrp() == me));
    let stdin = std::io::stdin();
    let front = rustix::termios::tcgetpgrp(&stdin).ok();
    say("terminal", format!("{}", front == Some(me)));
    if let Ok(size) = rustix::termios::tcgetwinsize(&stdin) {
        say("size", format!("{}x{} {}x{}", size.ws_col, size.ws_row, size.ws_xpixel, size.ws_ypixel));
    }
    say("signals", signals());
    print!("{said}");
}

/// Those that are ignored or held back, though nobody asked for that.
fn signals() -> String {
    let mut odd = vec![];
    // Rust's own start ignores SIGPIPE, so only what comes after it can be told; `sh` tells of that one
    for signal in (1..=31).filter(|s| ![libc::SIGPIPE, libc::SIGKILL, libc::SIGSTOP].contains(s)) {
        // SAFETY: a sigaction of zeros is valid, and it is only asked for.
        let action = unsafe {
            let mut now: libc::sigaction = std::mem::zeroed();
            libc::sigaction(signal, std::ptr::null(), &mut now);
            now.sa_sigaction
        };
        // Rust catches these two to tell of a stack that overflowed
        if action != libc::SIG_DFL && ![libc::SIGSEGV, libc::SIGBUS].contains(&signal) {
            odd.push(format!("{signal} ignored"));
        }
    }
    // SAFETY: a set of zeros is valid, and it is only asked for.
    unsafe {
        let mut held: libc::sigset_t = std::mem::zeroed();
        libc::sigprocmask(libc::SIG_SETMASK, std::ptr::null(), &mut held);
        odd.extend((1..=31).filter(|s| libc::sigismember(&held, *s) == 1).map(|s| format!("{s} held")));
    }
    format!("{odd:?}")
}

/// Line after line, each with the next number, on both outputs. `every`: microseconds between them.
fn numbers(every: u64) {
    let mut out = std::io::stdout().lock();
    for n in 0..u64::MAX {
        // in one write, as programs do it
        let line = format!("line {n}\n");
        out.write_all(line.as_bytes()).unwrap();
        out.flush().unwrap();
        if every > 0 {
            std::thread::sleep(Duration::from_micros(every));
        }
    }
}

/// Numbers its lines, and says back each line it is given with the next number.
fn echo() {
    let stdin = std::io::stdin().lock();
    println!("ready");
    for (n, line) in stdin.lines().enumerate() {
        println!("{n} {}", line.unwrap());
    }
    println!("the end");
}

/// Ends at once, but leaves a child behind that has the same output, and writes to it later and all the time.
fn leaves(late: &str, leads: bool) {
    println!("the first says this");
    // SAFETY: this program has one thread, and the copy only sleeps and writes.
    let child = unsafe { libc::fork() };
    if leads && child > 0 {
        // SAFETY: a system call with numbers only. Done here, so that it is so when this one ends.
        assert_eq!(unsafe { libc::setpgid(child, child) }, 0);
        eprintln!("{child}");
    }
    if child == 0 {
        // SAFETY: a system call without conditions; and this descriptor is open as long as it runs.
        let out = unsafe {
            libc::alarm(crate::rig::ALARM);
            BorrowedFd::borrow_raw(std::io::stdout().as_raw_fd())
        };
        std::thread::sleep(Duration::from_millis(late.parse().unwrap()));
        while rustix::io::write(out, b"the second says this\n").is_ok() {
            std::thread::sleep(Duration::from_millis(20));
        }
        exit(0);
    }
}

/// Every line that `numbers` wrote, in order. The last one may be cut off, and on a terminal there are carriage returns.
pub fn check_numbers(output: &[u8]) {
    let text = String::from_utf8_lossy(output).replace('\r', "");
    let whole = &text[..text.rfind('\n').map_or(0, |at| at + 1)];
    for (n, line) in whole.lines().enumerate() {
        assert_eq!(line, format!("line {n}"), "a line is lost or told twice");
    }
}
