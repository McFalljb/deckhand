//! That there is one of something: the kernel's word, for as long as anybody has the open folder.
#![cfg(unix)]

use std::fs;
use std::os::unix::fs::symlink;
use std::path::Path;
use std::time::{Duration, Instant};

use deckhand_os::lock::*;

const LONG: Duration = Duration::from_secs(20);

#[test]
fn a_lock_is_there_for_as_long_as_somebody_has_the_folder() {
    let place = tempfile::tempdir().unwrap();
    let folder = place.path().join("one");
    fs::create_dir(&folder).unwrap();
    let now = || take(&folder, Instant::now()).unwrap();
    let first = now().unwrap();
    let start = Instant::now();
    assert!(take(&folder, start + Duration::from_millis(100)).unwrap().is_none() && start.elapsed() >= Duration::from_millis(100));

    // nothing that is done in it lets a second one in, and there is nothing in it to take away
    fs::write(folder.join("a"), "").and_then(|()| fs::rename(folder.join("a"), folder.join("b"))).and_then(|()| fs::remove_file(folder.join("b"))).unwrap();
    assert!(now().is_none() && fs::read_dir(&folder).unwrap().count() == 0);

    // another program can get it with the descriptor, and then it is there until both have gone
    let handed_on = first.try_clone().unwrap();
    assert!(is_ours(&handed_on) && !is_ours(fs::File::open(&folder).unwrap()));
    drop(first);
    assert!(now().is_none());
    drop(handed_on);
    let lock = now().unwrap();
    let ends = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(300));
        drop(lock);
    });
    let mine = be_the_one(&folder).unwrap().expect("the other one was only ending");
    ends.join().unwrap();
    assert!(is_ours(&mine) && is_at(&mine, &folder) && !is_at(&mine, place.path()) && !is_at(&mine, &folder.join("gone")));
}

/// How many of this process's descriptors are of this folder.
fn opened(folder: &Path) -> usize {
    // SAFETY: it is only asked about, and a number that isn't in use is an error.
    (0..1024).filter(|n| is_at(unsafe { std::os::fd::BorrowedFd::borrow_raw(*n) }, folder)).count()
}

/// What somebody waits for can be another folder when they get it. The first version's folders have the same names in them, so
/// nothing may be done there on the word of a lock elsewhere.
#[test]
fn a_folder_that_was_exchanged_meanwhile_is_nobodys_lock() {
    let place = tempfile::tempdir().unwrap();
    let [folder, away, v1s] = ["one", "away", "v1's"].map(|name| place.path().join(name));
    type Put<'a> = (&'a str, &'a dyn Fn(&Path));
    let with: [Put; 3] = [("another", &|path| fs::create_dir(path).unwrap()), ("a link", &|path| symlink(&v1s, path).unwrap()), ("nothing", &|_| {})];
    fs::create_dir(&v1s).unwrap();
    for (what, put) in with {
        fs::create_dir(&folder).unwrap();
        let held = take(&folder, Instant::now()).unwrap().unwrap();
        let waits = std::thread::spawn({
            let folder = folder.clone();
            move || take(&folder, Instant::now() + LONG)
        });
        while opened(&folder) < 2 {
            std::thread::sleep(Duration::from_millis(1)); // until that one has it open, too, and waits
        }
        fs::rename(&folder, &away).unwrap();
        put(&folder);
        drop(held);
        let done = waits.join().unwrap();
        let why = done.expect_err(what);
        assert!(why.contains(folder.to_str().unwrap()) && why.contains("Try again"), "{what}: {why}");
        fs::remove_dir(&away).unwrap();
        let _ = fs::remove_dir(&folder).or_else(|_| fs::remove_file(&folder));
    }
}

#[test]
fn what_is_no_folder_of_ours_is_an_error_at_once() {
    let place = tempfile::tempdir().unwrap();
    let path = place.path().join("one");
    let refused = |what: &str, sentence: &str| {
        let start = Instant::now();
        let why = take(&path, start + LONG).unwrap_err();
        assert!(why.contains(path.to_str().unwrap()) && why.contains(sentence) && start.elapsed() < LONG / 2, "{what}: {why}");
    };
    refused("nothing", "isn't there");
    fs::create_dir(place.path().join("elsewhere")).unwrap();
    symlink(place.path().join("elsewhere"), &path).unwrap();
    refused("a link", "no link");
    fs::remove_file(&path).unwrap();
    fs::write(&path, "").unwrap();
    refused("a file", "folder of yours");
}
