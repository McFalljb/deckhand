//! Service logs through the command, including the client's next request and the stored record.
use deckhand_protocol::{command::automation::ServiceLogs, error::ErrorCode, message::ClientMessage, plugin::LogStream};

use super::{a_desk, data_dir, disk, extract_answer, save, send, services_view};
use crate::engine::testing::{Desk, Someone};

fn reader() -> (Desk, Someone, String, ServiceLogs) {
    let (mut desk, mut window) = a_desk();
    let service = save(&mut desk, &mut window, "name = 'Printer'\nargv = ['/bin/cat']\nstart = 'manual'\n", None, None).unwrap().service;
    let path = format!("{}/services/printer/logs/current.log", data_dir(&desk));
    (desk, window, path, ServiceLogs { service, after: None, max_bytes: None, log: None })
}

#[test]
fn raw_output_is_only_for_the_asking_window_and_never_replayed() {
    let (mut desk, mut window, path, read) = reader();
    let raw = ["password", "=unshared-mark\n"].concat();
    disk(&desk).put(&path, raw.as_bytes());
    let request = window.request(read.clone());
    let id = request.id;
    let cmd = ClientMessage::Command(request);
    desk.says(&window, &cmd);
    desk.works("");
    let reply = extract_answer::<ServiceLogs>(id, desk.reads(window.link)).unwrap().unwrap();
    assert_eq!(reply.text, raw);
    assert_eq!(reply.path.unwrap().as_str(), path);
    // Reconnect without acknowledging this request: even the very same client can't replay it.
    desk.leaves(&window);
    desk.comes_back(&mut window);
    assert_eq!(extract_answer::<ServiceLogs>(id, desk.reads(window.link)).unwrap().unwrap_err().code(), ErrorCode::AlreadyDone);
    let mut paired = desk.pairs(crate::engine::testing::a_machine()).unwrap();
    let remote = send(&mut desk, &mut paired, read).unwrap();
    assert_eq!(remote.text, raw);
    assert_eq!(remote.path, None);
    assert!(!format!("{:?}", services_view(&mut desk, &mut window)).contains("unshared-mark"));
    assert!(!desk.there.0.borrow().store.iter().any(|(_, row)| row.contains("unshared-mark")));
}

#[test]
fn partial_line_waits_and_replacement_or_cut_reports_a_gap() {
    let (mut desk, mut window, path, mut read) = reader();
    let disk = disk(&desk);
    let empty = send(&mut desk, &mut window, read.clone()).unwrap();
    assert_eq!(empty.bytes.get(), 0);
    read.after = Some(empty.next);
    disk.put(&path, "é\nabc");
    let first = send(&mut desk, &mut window, read.clone()).unwrap();
    assert!(!first.gap && first.after.is_none());
    assert_eq!((first.text.as_str(), first.next.offset.get(), first.bytes.get()), ("é\n", 3, 6));
    read.after = Some(first.next.clone());
    let held = send(&mut desk, &mut window, read.clone()).unwrap();
    assert_eq!((held.text.as_str(), &held.next, held.after), ("", &first.next, None));
    disk.put(&path, "é\nabcdef\n");
    let rest = send(&mut desk, &mut window, read.clone()).unwrap();
    assert_eq!((rest.from, rest.text.as_str(), rest.gap), (first.next, "abcdef\n", false));
    read.after = Some(rest.next.clone());
    disk.put_anew(&path, "é\nabcdef\nagain\n");
    let replaced = send(&mut desk, &mut window, read.clone()).unwrap();
    assert!(replaced.gap && replaced.from.offset.get() == 0 && replaced.next.run != rest.next.run);
    read.after = Some(replaced.next);
    disk.put(&path, "new\nanother start past the old offset\n");
    let regrown = send(&mut desk, &mut window, read.clone()).unwrap();
    assert!(regrown.gap && regrown.from.offset.get() == 0);
    read.after = Some(regrown.next);
    disk.put(&path, "new\n");
    let cut = send(&mut desk, &mut window, read).unwrap();
    assert!(cut.gap && cut.text == "new\n");
}

#[test]
fn tails_and_pages_never_invent_lines_or_loop_on_long_ones() {
    let (mut desk, mut window, path, mut read) = reader();
    let disk = disk(&desk);
    disk.put(&path, "first\nab\n");
    read.max_bytes = Some(4);
    let tail = send(&mut desk, &mut window, read.clone()).unwrap();
    assert_eq!((tail.text.as_str(), tail.from.offset.get()), ("ab\n", 6));
    read.after = Some(tail.next.clone());
    disk.put(&path, "first\nab\n0123456789");
    let held = send(&mut desk, &mut window, read.clone()).unwrap();
    let fresh = send(&mut desk, &mut window, ServiceLogs { after: None, ..read.clone() }).unwrap();
    assert_eq!(fresh.next, held.next, "opening on an unfinished line must also hold its start");
    assert_eq!((held.next, held.after, held.gap), (tail.next, None, false));
    disk.put(&path, "first\nab\n0123456789\nx\nxx\n");
    let skipped = send(&mut desk, &mut window, read.clone()).unwrap();
    assert!(skipped.gap && skipped.text == "x\n" && skipped.after.as_ref() == Some(&skipped.next));
    read.after = skipped.after;
    let last = send(&mut desk, &mut window, read).unwrap();
    assert!(last.text == "xx\n" && !last.gap && last.after.is_none());
}

#[test]
fn retained_reader_crosses_a_boundary_then_falls_behind() {
    const TURN: usize = 10 * 1024 * 1024;
    let (mut desk, mut window, path, mut read) = reader();
    let disk = disk(&desk);
    disk.put(&path, vec![b'\n'; TURN - 2]);
    let then = send(&mut desk, &mut window, read.clone()).unwrap();
    assert_eq!(then.text.len(), 64 * 1024);
    let mut log = vec![b'\n'; TURN - 2];
    log.extend_from_slice(b"across\nend\n");
    disk.put(&path, log);
    read.log = Some(LogStream::Previous);
    read.max_bytes = Some(u32::MAX);
    let previous = send(&mut desk, &mut window, read.clone()).unwrap();
    assert!(previous.text.len() <= 256 * 1024 && previous.next == then.next);
    read.after = Some(then.next.clone());
    let more = send(&mut desk, &mut window, read.clone()).unwrap();
    assert_eq!((more.from, more.text.as_str(), more.gap), (then.next, "across\nend\n", false));
    disk.put(&path, vec![b'\n'; TURN * 3 + 1]);
    let expired = send(&mut desk, &mut window, read).unwrap();
    assert!(expired.gap && expired.from.offset.get() == TURN as u64);
    assert_eq!(expired.text.len(), 256 * 1024);
}

#[test]
fn an_append_at_any_read_boundary_is_seen_exactly_once() {
    let (mut desk, mut window, path, read) = reader();
    let disk = disk(&desk);
    disk.put(&path, "first\nstill");
    let before = disk.calls();
    let initial = send(&mut desk, &mut window, read.clone()).unwrap();
    let mut timings = [false; 2];
    for cut in 0..disk.calls() - before {
        disk.put(&path, "first\nstill");
        let at = path.clone();
        disk.at_call(cut, move |disk| disk.put(at, "first\nstill here\n"));
        let a = send(&mut desk, &mut window, read.clone()).unwrap();
        timings[usize::from(a.bytes != initial.bytes)] = true;
        let b = send(&mut desk, &mut window, ServiceLogs { after: Some(a.next), ..read.clone() }).unwrap();
        assert!(!a.gap && !b.gap);
        assert_eq!(a.text + &b.text, "first\nstill here\n");
        assert_eq!(disk.get(&path).unwrap(), b"first\nstill here\n");
    }
    assert_eq!(timings, [true, true]);
}

#[test]
fn a_worker_pins_the_open_file_and_never_follows_a_redirected_folder() {
    use crate::engine::{io::files::Files, testing::disk};
    use std::{fs, os::unix::fs::symlink};

    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let logs = root.join("logs");
    let old = root.join("old");
    fs::create_dir(&logs).unwrap();
    fs::write(logs.join("current.log"), b"one\n").unwrap();
    let at = super::place(logs.join("current.log").to_str().unwrap());
    let mut files = disk::real(&root, &disk::Steps::default());
    let mut open = files.service_log(&at).unwrap();
    fs::rename(&logs, &old).unwrap();
    symlink(&old, &logs).unwrap();
    assert_eq!(open.part(0, 4).unwrap(), b"one\n");
    drop(open);
    assert!(files.service_log(&at).is_err());
}

#[test]
fn no_output_through_links_or_special_files() {
    let (mut desk, mut window, path, read) = reader();
    let disk = disk(&desk);
    let logs = path.strip_suffix("/current.log").unwrap();
    disk.put("/other/current.log", "unrelated\n");
    disk.link(logs, "/other");
    assert_eq!(send(&mut desk, &mut window, read.clone()).unwrap_err().code(), ErrorCode::NoAccess);
    disk.delete(logs);
    disk.link(&path, "/other/current.log");
    assert_eq!(send(&mut desk, &mut window, read.clone()).unwrap_err().code(), ErrorCode::NoAccess);
    disk.delete(&path);
    disk.name("/other/current.log", &path);
    assert_eq!(send(&mut desk, &mut window, read.clone()).unwrap_err().code(), ErrorCode::NoAccess);
    disk.delete(&path);
    disk.pipe(&path);
    assert_eq!(send(&mut desk, &mut window, read).unwrap_err().code(), ErrorCode::NoAccess);
}
