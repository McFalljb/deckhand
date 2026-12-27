//! Sockets, passed descriptors, and what a started program gets of them: nothing.
#![cfg(unix)]

use std::io::{self, ErrorKind, Read};
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::os::unix::fs::PermissionsExt;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use deckhand_os::{fd, poll, process, pty, sock, wake};
use rustix::io::{FdFlags, fcntl_getfd, fcntl_setfd};

use crate::started;

fn open_descriptors() -> usize {
    std::fs::read_dir("/dev/fd").unwrap().count()
}

/// A pipe whose reader sees the end only when nobody at all has the writing end any more.
fn passed(count: usize) -> (io::PipeReader, Vec<OwnedFd>, OwnedFd) {
    let (reader, writer) = io::pipe().unwrap();
    let (a, b) = sock::pair().unwrap();
    assert_eq!(sock::send(&a, b"x", &vec![writer.as_fd(); count]).unwrap(), 1);
    let got = sock::receive(&b, &mut [0; 8]).unwrap();
    assert_eq!((got.bytes, got.fds.len()), (1, count));
    (reader, got.fds, a)
}

#[test]
fn a_started_program_gets_no_received_descriptor() {
    let (mut reader, fds, _link) = passed(3);
    let mut child = Command::new("/bin/cat").stdin(Stdio::piped()).stdout(Stdio::null()).spawn().unwrap();
    let _guard = started::Guard(rustix::process::Pid::from_child(&child));
    drop(fds);
    // it still runs, and has none of them
    assert_eq!(reader.read(&mut [0]).unwrap(), 0);
    assert!(child.try_wait().unwrap().is_none());
    drop(child.stdin.take());
    child.wait().unwrap();
}

/// Whoever connects and leaves before anybody looked is no trouble of the listener's: macOS says that they left, and Linux still
/// has what they said.
#[test]
fn whoever_has_left_again_is_no_trouble() {
    let folder = tempfile::Builder::new().prefix("dh").permissions(PermissionsExt::from_mode(0o700)).tempdir_in("/tmp").unwrap();
    let path = folder.path().join("s");
    let listener = sock::listen(&path).unwrap();
    drop(sock::connect(&path).unwrap());
    match sock::accept(&listener) {
        Ok(left) => assert_eq!(sock::receive(&left, &mut [0]).unwrap().bytes, 0),
        Err(e) => assert_eq!(e.kind(), ErrorKind::ConnectionAborted, "{e}"),
    }
    let _next = sock::connect(&path).unwrap();
    sock::accept(&listener).unwrap();
}

/// Everything that is made here, one by one.
#[test]
fn every_descriptor_made_here_is_kept() {
    let folder = tempfile::Builder::new().prefix("dh").permissions(PermissionsExt::from_mode(0o700)).tempdir_in("/tmp").unwrap();
    let path = folder.path().join("s");
    let listener = sock::listen(&path).unwrap();
    let client = sock::connect(&path).unwrap();
    let server = sock::accept(&listener).unwrap();
    let (a, b) = sock::pair().unwrap();
    let (r, w) = fd::pipe().unwrap();
    let pty = pty::open(pty::Size { columns: 80, rows: 24, width: 0, height: 0 }).unwrap();
    let (_waker, wakes) = wake::pair().unwrap();
    let ends = process::Ends::new().unwrap();
    let (_reader, fds, _link) = passed(2);
    let all = [&listener, &client, &server, &a, &b, &r, &w, &pty.ours, &pty.theirs, &fds[0], &fds[1]].map(|fd| fd.as_fd());
    for (i, fd) in all.into_iter().chain([wakes.as_fd(), ends.as_fd()]).enumerate() {
        assert_eq!(fcntl_getfd(fd).unwrap(), FdFlags::CLOEXEC, "number {i}");
    }
    fd::pass_on(&a).unwrap();
    assert_eq!(fcntl_getfd(&a).unwrap(), FdFlags::empty());
}

/// The most a kernel sends at once, to a reader that expects none: all of them are closed again.
#[test]
fn unwanted_descriptors_are_closed() {
    let before = open_descriptors();
    let (mut reader, fds, link) = passed(sock::DESCRIPTORS_MOST);
    assert!(open_descriptors() >= before + sock::DESCRIPTORS_MOST);
    drop((fds, link));
    assert_eq!(reader.read(&mut [0]).unwrap(), 0, "one is still open somewhere");
    drop(reader);
    assert_eq!(open_descriptors(), before);
}

/// What the launcher of this process leaked to it.
#[test]
fn inherited_descriptors_are_kept() {
    let (r, w) = io::pipe().unwrap();
    for end in [r.as_fd(), w.as_fd()] {
        fcntl_setfd(end, FdFlags::empty()).unwrap();
    }
    fd::keep_inherited().unwrap();
    for end in [r.as_fd(), w.as_fd()] {
        assert_eq!(fcntl_getfd(end).unwrap(), FdFlags::CLOEXEC);
    }
    assert!(!fcntl_getfd(io::stderr()).unwrap().contains(FdFlags::CLOEXEC), "its own three it needs");
}

#[test]
fn only_this_user_can_connect() {
    let folder = tempfile::Builder::new().prefix("dh").tempdir_in("/tmp").unwrap();
    let path = folder.path().join("s");
    let set = |mode| std::fs::set_permissions(folder.path(), PermissionsExt::from_mode(mode)).unwrap();
    for open in [0o701, 0o710, 0o755, 0o777] {
        set(open);
        assert_eq!(sock::listen(&path).unwrap_err().kind(), ErrorKind::PermissionDenied, "{open:o}");
        assert!(!path.exists());
    }
    set(0o700);
    assert_eq!(sock::connect(&path).unwrap_err().kind(), ErrorKind::NotFound);
    let listener = sock::listen(&path).unwrap();
    assert_eq!(path.metadata().unwrap().permissions().mode() & 0o777, 0o600);
    assert_eq!(sock::accept(&listener).unwrap_err().kind(), ErrorKind::WouldBlock);
    assert_eq!(sock::listen(&path).unwrap_err().kind(), ErrorKind::AddrInUse, "a living holder's isn't taken over");
    drop(listener);
    assert_eq!(sock::connect(&path).unwrap_err().kind(), ErrorKind::ConnectionRefused, "a dead one's");
    assert!(sock::listen(&folder.path().join("x".repeat(200))).is_err(), "a path no socket can have");
}

/// Neither waiting, nor a signal that ends the process.
#[test]
fn a_link_that_is_full_or_gone_says_so() {
    // SAFETY: the default action needs no code of ours.
    unsafe { libc::signal(libc::SIGPIPE, libc::SIG_DFL) };
    let (a, b) = sock::pair().unwrap();
    assert_eq!(sock::receive(&a, &mut [0; 8]).unwrap_err().kind(), ErrorKind::WouldBlock);
    let bytes = vec![7; 100_000];
    let mut sent = 0;
    let end = loop {
        match sock::send(&a, &bytes, &[]) {
            Ok(n) => sent += n,
            Err(e) => break e.kind(),
        }
    };
    assert_eq!(end, ErrorKind::WouldBlock);
    let mut into = vec![0; 1 << 20];
    let mut got = 0;
    while got < sent {
        got += sock::receive(&b, &mut into).unwrap().bytes;
    }
    drop(b);
    assert_eq!(sock::send(&a, b"x", &[]).unwrap_err().kind(), ErrorKind::BrokenPipe);
    assert_eq!(sock::receive(&a, &mut into).unwrap().bytes, 0, "the end");
}

// ---- waiting

fn want<'a>(name: char, fd: &'a impl AsFd, read: bool, write: bool) -> poll::Want<'a, char> {
    poll::Want { name, fd: fd.as_fd(), read, write }
}
const SHORT: Option<Duration> = Some(Duration::from_millis(20));
/// Long enough for anything that comes at all.
const SOON: Option<Duration> = Some(Duration::from_secs(20));

#[test]
fn a_wait_says_who_is_ready_for_what_was_wanted() {
    let (a, b) = sock::pair().unwrap();
    let (c, d) = sock::pair().unwrap();
    let ready = |wants: &[poll::Want<'_, char>]| poll::wait(wants, SHORT).unwrap().iter().map(|r| (r.name, r.read, r.write)).collect::<Vec<_>>();
    assert_eq!(ready(&[want('a', &a, true, false), want('c', &c, true, false)]), []);
    assert_eq!(ready(&[want('a', &a, true, true), want('c', &c, true, false)]), [('a', false, true)]);
    sock::send(&d, b"x", &[]).unwrap();
    assert_eq!(ready(&[want('a', &a, true, false), want('c', &c, true, true)]), [('c', true, true)]);
    drop((b, d));
    assert_eq!(ready(&[want('a', &a, true, false), want('c', &c, false, true)]), [('a', true, false), ('c', false, true)], "the end is news");
    // somebody who isn't listened to for now must not keep the loop awake
    let start = Instant::now();
    assert_eq!(ready(&[want('a', &a, false, false)]), []);
    assert!(start.elapsed() >= SHORT.unwrap());
}

#[test]
fn a_wait_never_ends_before_its_time() {
    let nothing: [poll::Want<'_, ()>; 0] = [];
    for micros in [0, 1, 999, 1001, 2500] {
        let (start, most) = (Instant::now(), Duration::from_micros(micros));
        assert!(poll::wait(&nothing, Some(most)).unwrap().is_empty());
        assert!(start.elapsed() >= most, "{micros} µs");
    }
}

/// Four threads leave news and wake the loop; it sleeps until it is woken, and misses none.
#[test]
fn no_wake_is_lost() {
    use std::sync::atomic::{AtomicU32, Ordering::SeqCst};
    let (waker, wakes) = wake::pair().unwrap();
    let news = AtomicU32::new(0);
    std::thread::scope(|threads| {
        for _ in 0..4 {
            let (waker, news) = (waker.clone(), &news);
            threads.spawn(move || {
                for _ in 0..5000 {
                    news.fetch_add(1, SeqCst);
                    waker.wake();
                }
            });
        }
        let mut heard = 0;
        while heard < 20_000 {
            assert!(!poll::wait(&[want('w', &wakes, true, false)], SOON).unwrap().is_empty(), "a wake was lost");
            wakes.clear();
            heard += news.swap(0, SeqCst);
        }
    });
    wakes.clear();
    assert!(poll::wait(&[want('w', &wakes, true, false)], SHORT).unwrap().is_empty());
    // a loop that doesn't look doesn't hold the others up
    for _ in 0..200_000 {
        waker.wake();
    }
}

#[test]
fn a_borrowed_descriptor_goes_along_and_stays_ours() {
    let (mut reader, writer) = io::pipe().unwrap();
    let (a, b) = sock::pair().unwrap();
    let fds: [BorrowedFd<'_>; 1] = [writer.as_fd()];
    sock::send(&a, b"abc", &fds).unwrap();
    drop(writer);
    let got = sock::receive(&b, &mut [0; 3]).unwrap();
    rustix::io::write(&got.fds[0], b"through").unwrap();
    drop(got);
    let mut text = String::new();
    reader.read_to_string(&mut text).unwrap();
    assert_eq!(text, "through");
}

/// Each byte is laid to the process that wrote it, also when that is gone, and two writers are never in one read.
#[cfg(target_os = "linux")]
#[test]
fn the_system_names_who_wrote() {
    let folder = tempfile::Builder::new().prefix("dh").permissions(PermissionsExt::from_mode(0o700)).tempdir_in("/tmp").unwrap();
    let path = folder.path().join("s");
    let listener = sock::listen(&path).unwrap();
    sock::name_writers(&listener).unwrap();
    let client = sock::connect(&path).unwrap();
    let ours = Some(sock::Writer { pid: std::process::id() as i32, user: rustix::process::getuid().as_raw() });
    let (_r, w) = fd::pipe().unwrap();
    sock::send(&client, b"before it is let in", &[w.as_fd()]).unwrap();
    let server = sock::accept(&listener).unwrap();
    sock::send(&client, b"!", &[]).unwrap();
    // somebody else who has the same end
    let mut other = Command::new("/bin/echo").arg("-n").arg("other").stdout(client.try_clone().unwrap()).spawn().unwrap();
    let other_pid = other.id() as i32;
    let _guard = started::Guard(rustix::process::Pid::from_child(&other));
    other.wait().unwrap();
    sock::send(&client, b"after", &[]).unwrap();
    let read = || {
        let mut into = [0; 64];
        let got = sock::receive(&server, &mut into).unwrap();
        (String::from_utf8_lossy(&into[..got.bytes]).into_owned(), got.fds.len(), got.writer)
    };
    let mut heard = vec![read()];
    while heard.iter().map(|h| h.0.len()).sum::<usize>() < 30 {
        heard.push(read());
    }
    let by = |writer| heard.iter().filter(|h| h.2 == writer).map(|h| h.0.as_str()).collect::<String>();
    assert_eq!((by(ours), by(ours.map(|w| sock::Writer { pid: other_pid, ..w }))), ("before it is let in!after".into(), "other".into()));
    assert_eq!(heard.iter().map(|h| h.1).sum::<usize>(), 1);
}
