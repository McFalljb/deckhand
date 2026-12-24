//! That there is one of something: the kernel's word, for as long as anybody has the open file.
#![cfg(unix)]

use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::time::{Duration, Instant};

use deckhand_os::lock::*;

#[test]
fn a_lock_is_there_for_as_long_as_somebody_has_the_file() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("one.lock");
    let now = || take(&path, Instant::now()).unwrap();
    assert_eq!(signed_by(&path), None);
    let first = now().unwrap();
    assert!(now().is_none() && signed_by(&path).is_none(), "it says nothing about itself before it is signed");
    let start = Instant::now();
    assert!(take(&path, start + Duration::from_millis(100)).unwrap().is_none() && start.elapsed() >= Duration::from_millis(100));

    // another program can get it with the descriptor, and then it is there until both have gone
    let handed_on = first.try_clone().unwrap();
    assert!(is_ours(&handed_on) && !is_ours(fs::File::open(&path).unwrap()) && !is_ours(fs::File::open(folder.path()).unwrap()));
    drop(first);
    assert!(now().is_none());
    drop(handed_on);
    let is_free_soon = std::thread::spawn({
        let (path, lock) = (path.clone(), now().unwrap());
        move || {
            std::thread::sleep(Duration::from_millis(300));
            drop(lock);
            path
        }
    });
    let mine = be_the_one(&path).unwrap().expect("the other one was only ending");
    is_free_soon.join().unwrap();
    assert_eq!(signed_by(&path), Some(std::process::id() as i32));
    // a longer number leaves nothing behind
    fs::write(&path, "4294967295\n").unwrap();
    sign(&mine);
    assert_eq!(signed_by(&path), Some(std::process::id() as i32));
    assert_eq!(path.metadata().unwrap().permissions().mode() & 0o777, 0o600);
}

#[test]
fn what_is_no_file_is_an_error_at_once() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("one.lock");
    let refused = |what: &str| {
        let start = Instant::now();
        assert!(take(&path, start + Duration::from_secs(20)).is_err() && signed_by(&path).is_none(), "{what}");
        assert!(start.elapsed() < Duration::from_secs(10), "{what}");
    };
    symlink(folder.path().join("elsewhere"), &path).unwrap();
    refused("a link");
    assert!(!folder.path().join("elsewhere").exists());
    fs::remove_file(&path).unwrap();
    rustix::fs::mknodat(rustix::fs::CWD, &path, rustix::fs::FileType::Fifo, rustix::fs::Mode::RUSR | rustix::fs::Mode::WUSR, 0).unwrap();
    refused("a pipe");
    fs::remove_file(&path).unwrap();
    fs::create_dir(&path).unwrap();
    refused("a folder");
}
