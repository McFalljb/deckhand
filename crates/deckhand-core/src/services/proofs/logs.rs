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
    let (mut desk, mut window, path, mut read) = reader();
    let disk = disk(&desk);
    let one = format!("{path}.1");
    let two = format!("{path}.2");
    disk.put(&path, vec![b'\n'; 300 * 1024]);
    let then = send(&mut desk, &mut window, read.clone()).unwrap();
    assert_eq!(then.text.len(), 64 * 1024);
    let mut more = disk.get(&path).unwrap();
    more.extend_from_slice(b"after\nacross \xc3");
    disk.put(&path, more);
    disk.rename(&path, &one);
    disk.put(&path, b"\xa9\nend\n".to_vec());
    read.log = Some(LogStream::Previous);
    read.max_bytes = Some(u32::MAX);
    let previous = send(&mut desk, &mut window, read.clone()).unwrap();
    assert_eq!(previous.text.len(), 256 * 1024 - b"across \xc3".len());
    assert!(previous.text.ends_with("after\n"));
    assert_eq!(previous.path.unwrap().as_str(), one);
    assert_eq!(previous.next.run, then.next.run);
    read.after = Some(then.next.clone());
    let rest = send(&mut desk, &mut window, read.clone()).unwrap();
    assert_eq!((rest.from, rest.text.as_str(), rest.gap), (then.next, "after\nacross é\nend\n", false));
    assert_ne!(rest.next.run, previous.next.run);
    assert_eq!(rest.next.offset.get(), 6);
    disk.rename(&one, &two);
    disk.rename(&path, &one);
    disk.put(&path, "later\n");
    let oldest = send(&mut desk, &mut window, read.clone()).unwrap();
    assert_eq!(oldest.text, rest.text + "later\n");
    assert!(!oldest.gap);
    disk.delete(&two);
    disk.rename(&one, &two);
    disk.rename(&path, &one);
    disk.put(&path, "newest\n");
    let expired = send(&mut desk, &mut window, read).unwrap();
    assert!(expired.gap);
    assert_eq!(expired.text, "end\nlater\nnewest\n");
    assert_eq!(expired.path.unwrap().as_str(), two);
}

#[test]
fn a_first_line_keeps_its_place_while_growing_across_rotations() {
    let (mut desk, mut window, path, mut read) = reader();
    let disk = disk(&desk);
    disk.put(&path, "a");
    let place = send(&mut desk, &mut window, read.clone()).unwrap().next;
    read.after = Some(place.clone());
    disk.put(&path, "a".repeat(200));
    disk.rename(&path, format!("{path}.1"));
    disk.put(&path, "b");
    let held = send(&mut desk, &mut window, read.clone()).unwrap();
    assert_eq!(held.next.offset, place.offset);
    assert_ne!(held.next.run, place.run);
    let fresh = send(&mut desk, &mut window, ServiceLogs { after: None, ..read.clone() }).unwrap();
    assert_eq!(held.next, fresh.next);
    assert!(held.text.is_empty() && !held.gap && held.after.is_none());
    read.after = Some(held.next.clone());
    disk.rename(format!("{path}.1"), format!("{path}.2"));
    disk.rename(&path, format!("{path}.1"));
    disk.put(&path, "c\n");
    let whole = send(&mut desk, &mut window, read).unwrap();
    assert!(!whole.gap);
    assert_eq!(whole.from, held.next);
    assert_eq!(whole.text, "a".repeat(200) + "bc\n");
}

#[test]
fn an_empty_or_partial_first_poll_upgrades_before_same_inode_regrowth() {
    for prefix in ["", "fir"] {
        let (mut desk, mut window, path, mut read) = reader();
        let disk = disk(&desk);
        disk.put(&path, prefix);
        let mut bare = send(&mut desk, &mut window, read.clone()).unwrap().next;
        assert_eq!(bare.offset.get(), 0);
        disk.put(&path, "first\nsecond\n");
        let independent = send(&mut desk, &mut window, read.clone()).unwrap();
        read.after = Some(bare.clone());
        read.max_bytes = Some(7);
        let page = send(&mut desk, &mut window, read.clone()).unwrap();
        assert!(!page.gap && page.text == "first\n");
        assert_eq!(page.from, independent.from);
        assert_eq!(page.next.run, independent.next.run);
        assert_eq!(page.after, Some(page.next.clone()));
        bare.offset = page.next.offset;
        read.after = Some(bare);
        let invalid = send(&mut desk, &mut window, read.clone()).unwrap();
        assert!(invalid.gap && invalid.from.offset.get() == 0);
        read.after = page.after;
        disk.put(&path, "other\nsecond\nmore\n");
        let replaced = send(&mut desk, &mut window, read).unwrap();
        assert!(replaced.gap && replaced.text == "other\n");
    }
}

const TURN: usize = 10 * 1024 * 1024;

#[test]
fn interrupted_seal_drains_the_predecessor_before_reporting_the_break() {
    let (mut desk, mut window, path, mut read) = reader();
    let disk = disk(&desk);
    let bootstrap = send(&mut desk, &mut window, read.clone()).unwrap().next;
    disk.put(&path, "evicted\n");
    let expired = send(&mut desk, &mut window, read.clone()).unwrap().next;
    let mut old = vec![b'p'; TURN];
    let suffix = b"\nold1\nold2\nleft";
    old[TURN - suffix.len()..].copy_from_slice(suffix);
    disk.put_anew(&path, old);
    let retained = send(&mut desk, &mut window, read.clone()).unwrap().from;
    let two = format!("{path}.2");
    disk.rename(&path, &two);
    let mut current = vec![b'x'; TURN];
    current[..10].copy_from_slice(b"right\nnew\n");
    disk.put(&path, current);
    let fresh = send(&mut desk, &mut window, read.clone()).unwrap();
    assert_eq!(fresh.path.unwrap().as_str(), path);
    read.log = Some(LogStream::Previous);
    let previous = send(&mut desk, &mut window, read.clone()).unwrap();
    assert_eq!(previous.path.unwrap().as_str(), two);
    assert_eq!(previous.text, "old1\nold2\n");
    read.max_bytes = Some(5);
    for (place, gap) in [(retained.clone(), false), (expired, true), (bootstrap, true)] {
        read.after = Some(place);
        for (line, lost) in [("old1\n", gap), ("old2\n", false), ("new\n", true)] {
            let page = send(&mut desk, &mut window, read.clone()).unwrap();
            assert_eq!((page.text.as_str(), page.gap), (line, lost));
            if line != "new\n" {
                assert_eq!(page.next.run, retained.run);
                assert_eq!(page.after, Some(page.next.clone()));
            } else {
                assert_eq!(page.next, fresh.next);
                assert_eq!(page.after, None);
            }
            read.after = page.after;
        }
    }
}

#[test]
fn interrupted_seal_never_advertises_a_torn_prefix_or_normalizes_old_eof() {
    let (mut desk, mut window, path, mut read) = reader();
    let disk = disk(&desk);
    disk.put(format!("{path}.2"), "prefix\nold\n");
    disk.put(&path, "right");
    read.log = Some(LogStream::Previous);
    let old = send(&mut desk, &mut window, read.clone()).unwrap();
    assert_eq!(old.text, "old\n");
    assert_eq!(old.from.run, old.next.run);
    assert_eq!(old.next.offset.get(), old.bytes.get());
    assert!(old.after.is_none());
    read.after = Some(old.next.clone());
    let held = send(&mut desk, &mut window, read.clone()).unwrap();
    assert!(held.gap && held.text.is_empty() && held.after.is_none());
    assert_eq!(held.next, old.next);
    read.after = Some(held.next);
    disk.put(&path, "right\n");
    let previous = send(&mut desk, &mut window, ServiceLogs { after: None, ..read.clone() }).unwrap();
    assert!(previous.after.is_none());
    let crossed = send(&mut desk, &mut window, read.clone()).unwrap();
    assert!(crossed.gap && crossed.text.is_empty() && crossed.after.is_none());
    read.after = Some(crossed.next);
    disk.put(&path, "right\nnew\n");
    let next = send(&mut desk, &mut window, read).unwrap();
    assert!(!next.gap && next.text == "new\n" && next.after.is_none());
}

#[test]
fn first_seal_cut_does_not_trust_the_oldest_prefix() {
    let (mut desk, mut window, path, mut read) = reader();
    let disk = disk(&desk);
    disk.put(&path, "expired\n");
    read.after = Some(send(&mut desk, &mut window, read.clone()).unwrap().next);
    let mut old = vec![b'p'; TURN];
    old[..10].copy_from_slice(b"right\nnew\n");
    disk.put(format!("{path}.1"), old);
    disk.put_anew(&path, vec![b'\n'; TURN]);
    read.max_bytes = Some(10);
    let page = send(&mut desk, &mut window, read).unwrap();
    assert!(page.gap);
    assert_eq!(page.text, "new\n");
}

#[test]
fn after_the_seal_adjacent_history_is_contiguous_with_or_without_an_empty_current() {
    let (mut desk, mut window, path, mut read) = reader();
    let disk = disk(&desk);
    disk.put(&path, "start\nleft");
    read.after = Some(send(&mut desk, &mut window, read.clone()).unwrap().next);
    disk.rename(&path, format!("{path}.2"));
    disk.put(format!("{path}.1"), "right\nnew\n");
    for _ in 0..2 {
        let page = send(&mut desk, &mut window, read.clone()).unwrap();
        assert!(!page.gap && page.after.is_none());
        assert_eq!(page.text, "leftright\nnew\n");
        disk.put(&path, "");
    }
}

#[test]
fn a_torn_oldest_fragment_cannot_become_a_whole_line_on_the_next_read() {
    let (mut desk, mut window, path, mut read) = reader();
    let disk = disk(&desk);
    disk.put(format!("{path}.2"), "torn");
    disk.put(format!("{path}.1"), " across");
    disk.put(&path, " rotations");
    read.max_bytes = Some(4);
    let held = send(&mut desk, &mut window, read.clone()).unwrap();
    assert!(held.text.is_empty() && held.after.is_none());
    read.after = Some(held.next);
    read.max_bytes = None;
    disk.put(&path, " rotations\nwhole\n");
    let complete = send(&mut desk, &mut window, read).unwrap();
    assert!(complete.gap);
    assert_eq!(complete.text, "whole\n");
}

#[test]
fn chosen_data_root_can_be_an_alias_but_no_folder_below_it_can() {
    let (mut desk, mut window, path, read) = reader();
    let disk = disk(&desk);
    let data = data_dir(&desk);
    disk.put(&path, "chosen\n");
    disk.rename(&data, "/chosen");
    disk.link(&data, "/chosen");
    assert_eq!(send(&mut desk, &mut window, read.clone()).unwrap().text, "chosen\n");
    disk.rename("/chosen/services", "/other");
    disk.link("/chosen/services", "/other");
    assert_eq!(send(&mut desk, &mut window, read).unwrap_err().code(), ErrorCode::NoAccess);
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
    let root = tmp.path();
    let logs = root.join("services/printer/logs");
    let old = root.join("old");
    fs::create_dir_all(&logs).unwrap();
    fs::write(logs.join("current.log"), b"one\n").unwrap();
    let alias = root.join("alias");
    symlink(root, &alias).unwrap();
    let data = super::place(alias.to_str().unwrap());
    let mut files = disk::real(root, &disk::Steps::default());
    let writer = fs::File::open(&logs).unwrap();
    writer.try_lock().unwrap();
    assert_eq!(files.service_logs(&data, "printer").err().unwrap().code(), ErrorCode::Busy);
    writer.unlock().unwrap();
    let mut open = files.service_logs(&data, "printer").unwrap();
    writer.try_lock().unwrap(); // A slow reader never holds the writer up after pinning the files.
    fs::rename(&logs, &old).unwrap();
    symlink(&old, &logs).unwrap();
    assert_eq!(open.part(0, 0, 4).unwrap(), b"one\n");
    drop(open);
    writer.unlock().unwrap();
    assert!(files.service_logs(&data, "printer").is_err());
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
