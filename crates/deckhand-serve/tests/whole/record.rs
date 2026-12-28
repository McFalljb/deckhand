//! The writers' own account. Neither the holder nor a core supplies a single expected byte.

use std::{
    fs::{self, File},
    io::{self, Read, Write},
    os::fd::{AsFd, AsRawFd},
    path::Path,
    sync::atomic::{AtomicI32, Ordering},
    time::Duration,
};

use deckhand_holder_wire::{ChildKey, Instance, launch::Size, limits::OUTPUT_HELD_MAX};
use deckhand_os::{places, poll, process};
use ghostty_sys::Terminal;
use rustix::termios;
use serde_json::{Value, json};

use crate::rig::Rig;

pub const FLOOD: u64 = 1;
pub const QUIET: u64 = 2;
pub const AGENT: u64 = 3;
pub const SERVICE: u64 = 4;
pub const LATE: u64 = 5;
pub const SIZE: Size = Size { columns: 73, rows: 23, width: 0, height: 0 };
const QUERY: &[u8] = b"\x1b[6n";
const PICTURE: usize = OUTPUT_HELD_MAX / 2;
static HANGUPS: AtomicI32 = AtomicI32::new(-1);

extern "C" fn hung_up(_: i32) {
    // SAFETY: write is signal-safe. The descriptor stays open for this writer's lifetime.
    unsafe { libc::write(HANGUPS.load(Ordering::Relaxed), b"!".as_ptr().cast(), 1) };
}

/// Run under the holder. Only stdin, stdout and our own files; no shell, profile or real agent.
pub fn writer(root: &str, n: u64) {
    let root = Path::new(root);
    let dir = root.join(n.to_string());
    let hup = File::create_new(dir.join("hangups")).unwrap();
    HANGUPS.store(hup.as_raw_fd(), Ordering::Relaxed);
    let handler: extern "C" fn(i32) = hung_up;
    // SAFETY: this process has no other thread, and the handler does only a write.
    unsafe {
        libc::alarm(40);
        libc::signal(libc::SIGHUP, handler as libc::sighandler_t);
    }
    let mut input = io::stdin().lock();
    let terminal = matches!(n, FLOOD | QUIET);
    if terminal {
        let size = termios::tcgetwinsize(&input).unwrap();
        assert_eq!((size.ws_col, size.ws_row), (SIZE.columns, SIZE.rows));
        let mut raw = termios::tcgetattr(&input).unwrap();
        raw.make_raw();
        termios::tcsetattr(&input, termios::OptionalActions::Now, &raw).unwrap();
    }
    let mut read = File::create_new(dir.join("input")).unwrap();
    let mut written = File::create_new(dir.join("output")).unwrap();
    let me = rustix::process::getpid();
    fs::write(dir.join("who"), json!([std::process::id(), process::born(me).unwrap()]).to_string()).unwrap();
    fs::write(dir.join("ready"), "").unwrap();
    // Nobody writes a long line until both terminals have seen their actual sizes.
    crate::rig::wait_for(&root.join("go"));
    let mut out = io::stdout().lock();
    let mut total = 0;
    let mut number = 0;
    let mut emit = |what: &str| {
        number += 1;
        let line = format!("{n}:{number} {what}\r\n");
        written.write_all(line.as_bytes()).unwrap();
        out.write_all(line.as_bytes()).unwrap();
        total += line.len();
    };
    if terminal {
        emit(&"starting line ".repeat(10));
    }
    let finish = root.join("finish");
    let mut done = false;
    // A burst followed by a steady rate: stay below the first picture even on a busy machine.
    for round in 0..30_000 {
        if n < SERVICE {
            let wants = [poll::Want { name: (), fd: input.as_fd(), read: true, write: false }];
            if !poll::wait(&wants, Some(Duration::from_millis(1))).unwrap().is_empty() {
                let mut byte = [0];
                input.read_exact(&mut byte).unwrap();
                read.write_all(&byte).unwrap();
                emit(&format!("prompt {}", byte[0] as char));
                done = byte == *b"3";
            }
        } else {
            done = finish.exists();
            // No stdin on a service. Its log is paced like the pipe writer's.
            poll::wait::<()>(&[], Some(Duration::from_millis(1))).unwrap();
        }
        if done {
            break;
        }
        if !matches!(n, QUIET | LATE) {
            for _ in 0..if round == 0 { 600 } else { 1 } {
                emit("data");
            }
        }
    }
    assert!(done, "no final request");
    emit("finished");
    if terminal {
        // NUL has no effect on the screen. Make the *last* byte of the query the first time a picture is due.
        let mut tail = vec![0; PICTURE.checked_sub(total + QUERY.len()).unwrap()];
        tail.extend_from_slice(QUERY);
        written.write_all(&tail).unwrap();
        out.write_all(&tail).unwrap();
        out.flush().unwrap();
        // A cursor report from the real core acknowledges the last byte, not just the last visible line.
        for _ in 0..32 {
            let mut byte = [0];
            input.read_exact(&mut byte).unwrap();
            read.write_all(&byte).unwrap();
            if byte == *b"R" {
                break;
            }
        }
    }
    out.flush().unwrap();
    fs::write(dir.join("done"), "").unwrap();
    crate::rig::wait_for(&root.join("end"));
}

/// Compare the entire stream, including terminators and any bytes after the last line. Report the *first* gap.
fn same(key: ChildKey, expected: &[u8], got: &[u8]) {
    if expected == got {
        return;
    }
    let at = expected.iter().zip(got).take_while(|(a, b)| a == b).count();
    let line = expected[..at].iter().filter(|b| **b == b'\n').count() + 1;
    let near = |bytes: &[u8]| String::from_utf8_lossy(&bytes[at..(at + 48).min(bytes.len())]).into_owned();
    panic!("child {} line {line}, byte {at}: wanted {:?}, got {:?}", key.get(), near(expected), near(got));
}

/// Compare the actual core's saved screen, including every soft wrap and every line of scrollback, with a VT
/// which never stopped. These writers use plain text, no styles. The cursor position is also visible to the child.
fn screen(rig: &Rig, instance: Instance, key: ChildKey, output: &[u8], input: &[u8]) {
    let path = places::run_v2(&rig.run).join("screens").join(key.get().to_string());
    let saved = zstd::bulk::decompress(&fs::read(path).unwrap(), 32 << 20).unwrap();
    let at = saved.iter().position(|b| *b == b'\n').unwrap();
    let head: Value = serde_json::from_slice(&saved[..at]).unwrap();
    assert_eq!(head["holder"], json!(instance));
    assert_eq!(head["child"], json!(key));
    assert_eq!(head["size"], json!(SIZE));
    assert_eq!(head["offset"], output.len());
    let mut actual = Terminal::restore(saved[at + 1..].to_vec(), 9 << 20).unwrap();
    while actual.restore_history().unwrap() {}
    let mut reference = Terminal::new(SIZE.columns, SIZE.rows).unwrap();
    reference.set_scrollback_max(20 << 20);
    reference.write(output);
    same(key, &reference.plain_text().unwrap(), &actual.plain_text().unwrap());
    let cursor = reference.cursor();
    assert_eq!(actual.cursor(), cursor);
    assert_eq!(actual.cursor_pending_wrap(), reference.cursor_pending_wrap());
    assert_eq!(input, format!("123\x1b[{};{}R", cursor.y + 1, cursor.x + 1).as_bytes());
}

/// The identity is reported by the writer, independently of the holder's list. A second execution can't
/// overwrite the first one's files. The log starts with one line from the holder; everything after it is ours.
pub struct Record {
    pub key: ChildKey,
    pub pid: i32,
    pub born: u64,
    dir: std::path::PathBuf,
}
impl Record {
    pub fn read(rig: &Rig, key: ChildKey) -> Self {
        let dir = rig.root.path().join(key.get().to_string());
        rig.wait_until(&format!("identity of {key:?}"), || dir.join("ready").exists());
        let (pid, born) = serde_json::from_slice(&fs::read(dir.join("who")).unwrap()).unwrap();
        Self { key, pid, born, dir }
    }
    pub fn position(&self, name: &str) -> u64 {
        self.dir.join(name).metadata().unwrap().len()
    }
    pub fn file(&self, name: &str) -> Vec<u8> {
        fs::read(self.dir.join(name)).unwrap()
    }
    pub fn check(&self) {
        assert_eq!(process::life(rustix::process::Pid::from_raw(self.pid).unwrap(), self.born), process::Life::Runs, "{:?}", self.key);
        assert!(self.file("hangups").is_empty(), "SIGHUP on {:?}", self.key);
    }
    pub fn verify(&self, rig: &Rig, instance: Instance, got: &[u8]) {
        let (output, input) = (self.file("output"), self.file("input"));
        let n = self.key.get();
        let data = if n >= SERVICE {
            let header = format!("— started pid {}, spec test…\n", self.pid);
            got.strip_prefix(header.as_bytes()).expect("one service start for this pid")
        } else {
            got
        };
        same(self.key, &output, data);
        let lines = output.split(|b| *b == 0).next().unwrap();
        let text = str::from_utf8(lines).unwrap();
        assert!(text.ends_with(" finished\r\n"), "{:?} missing final marker", self.key);
        for (i, line) in text.lines().enumerate() {
            assert!(line.starts_with(&format!("{n}:{} ", i + 1)), "{line}");
        }
        if n < SERVICE {
            let prompts: Vec<_> = text.lines().filter_map(|line| line.split_once(" prompt ").map(|(_, s)| s)).collect();
            assert_eq!(prompts, ["1", "2", "3"]);
        }
        match n {
            FLOOD | QUIET => screen(rig, instance, self.key, &output, &input),
            AGENT => assert_eq!(input, b"123"),
            _ => assert!(input.is_empty()),
        }
        self.check();
    }
}
