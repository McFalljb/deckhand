//! What a bounded read gives back, and what it refuses.

use std::{ffi::OsStr, fs, io::Write, os::fd::AsFd, os::unix::fs::symlink, path::Path};

use deckhand_files::read::{Links, Of, Over, ReadError, open, open_in, read_own, real_path};

fn read(path: &Path, most: usize, over: Over) -> Result<(String, bool), ReadError> {
    let contents = open(path, Links::Refuse, Of::Deckhand)?.read(most, over)?;
    Ok((String::from_utf8(contents.bytes).unwrap(), contents.cut))
}

#[test]
fn a_read_stays_within_its_limit() {
    let dir = tempfile::tempdir().unwrap();
    let (path, empty) = (dir.path().join("a"), dir.path().join("empty"));
    fs::write(&path, "0123456789").unwrap();
    fs::write(&empty, "").unwrap();
    for (most, over, want) in [
        (64, Over::Refuse, Some(("0123456789", false))),
        (10, Over::Refuse, Some(("0123456789", false))),
        (9, Over::Refuse, None),
        (0, Over::Refuse, None),
        (10, Over::Head, Some(("0123456789", false))),
        (4, Over::Head, Some(("0123", true))),
        (0, Over::Head, Some(("", true))),
        (10, Over::Tail, Some(("0123456789", false))),
        (4, Over::Tail, Some(("6789", true))),
        (0, Over::Tail, Some(("", true))),
    ] {
        match (read(&path, most, over), want) {
            (Ok((text, cut)), Some(want)) => assert_eq!((text.as_str(), cut), want, "{most} {over:?}"),
            (Err(ReadError::TooLarge), None) => {}
            (got, _) => panic!("{most} {over:?}: {got:?}"),
        }
        assert_eq!(read(&empty, most, over).unwrap(), (String::new(), false));
    }
}

#[test]
fn only_a_file_is_read_and_none_is_waited_for() {
    let dir = tempfile::tempdir().unwrap();
    let at = |name: &str| dir.path().join(name);
    fs::write(at("file"), "text").unwrap();
    symlink(at("file"), at("link")).unwrap();
    symlink(at("nowhere"), at("dangling")).unwrap();
    rustix::fs::mkfifoat(rustix::fs::CWD, at("pipe"), rustix::fs::Mode::RUSR | rustix::fs::Mode::WUSR).unwrap();
    assert!(matches!(read(&at("gone"), 9, Over::Refuse), Err(ReadError::Missing)));
    assert!(matches!(read(&at("file/below"), 9, Over::Refuse), Err(ReadError::Io(_))), "it isn't gone: something else is in its folder's place");
    assert!(matches!(read(Path::new(""), 9, Over::Refuse), Err(ReadError::Missing)));
    assert!(matches!(read(Path::new("a\0b"), 9, Over::Refuse), Err(ReadError::Io(_))));
    assert!(matches!(read(&at("link"), 9, Over::Refuse), Err(ReadError::Link)));
    assert!(matches!(read(&at("pipe"), 9, Over::Refuse), Err(ReadError::NotAFile)));
    assert!(matches!(read(dir.path(), 9, Over::Refuse), Err(ReadError::NotAFile)));
    let mut followed = open(&at("link"), Links::Follow, Of::Deckhand).unwrap();
    assert_eq!(followed.real(), at("file").canonicalize().unwrap());
    assert_eq!(followed.read_unchanged(9).unwrap(), b"text");
    assert!(matches!(open(&at("dangling"), Links::Follow, Of::Deckhand), Err(ReadError::Missing)));
}

#[test]
fn a_copy_has_one_name_and_an_own_file_one_owner() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a");
    fs::write(&path, "text").unwrap();
    assert!(open(&path, Links::Refuse, Of::Copy).is_ok());
    fs::hard_link(&path, dir.path().join("b")).unwrap();
    assert!(matches!(open(&path, Links::Refuse, Of::Copy), Err(ReadError::HardLinked)));
    assert!(open(&path, Links::Refuse, Of::Deckhand).is_ok());
    if !rustix::process::geteuid().is_root() {
        assert!(matches!(open(Path::new("/etc/passwd"), Links::Refuse, Of::Deckhand), Err(ReadError::NotOurs)));
    }
}

#[test]
fn a_file_that_changes_while_it_is_read_is_no_answer() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a");
    fs::write(&path, "12345").unwrap();
    let mut file = open(&path, Links::Refuse, Of::Deckhand).unwrap();
    fs::OpenOptions::new().append(true).open(&path).unwrap().write_all(b"!").unwrap();
    assert!(matches!(file.read_unchanged(100), Err(ReadError::Changed)));
    // for a log that grows, what is there is enough
    assert_eq!(open(&path, Links::Refuse, Of::Deckhand).unwrap().read(100, Over::Refuse).unwrap().bytes, b"12345!");
    // it grew past the limit since it was opened
    let mut file = open(&path, Links::Refuse, Of::Deckhand).unwrap();
    fs::OpenOptions::new().append(true).open(&path).unwrap().write_all(b"789").unwrap();
    assert!(matches!(file.read(6, Over::Refuse), Err(ReadError::TooLarge)));
}

#[test]
fn a_file_is_read_in_an_open_folder_by_one_name() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("a"), "text").unwrap();
    fs::create_dir(dir.path().join("sub")).unwrap();
    let folder = fs::File::open(dir.path().join("sub")).unwrap();
    for name in ["../a", "..", ".", "", "/etc/passwd"] {
        assert!(matches!(open_in(folder.as_fd(), OsStr::new(name), Links::Refuse, Of::Deckhand), Err(ReadError::Missing)), "{name}");
    }
    let folder = fs::File::open(dir.path()).unwrap();
    assert_eq!(open_in(folder.as_fd(), OsStr::new("a"), Links::Refuse, Of::Deckhand).unwrap().read_unchanged(9).unwrap(), b"text");
}

#[test]
fn an_open_file_says_where_it_is_now() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    fs::write(root.join("a"), "text").unwrap();
    let file = fs::File::open(root.join("a")).unwrap();
    assert_eq!(real_path(file.as_fd()).unwrap(), root.join("a"));
    fs::rename(root.join("a"), root.join("b")).unwrap();
    assert_eq!(real_path(file.as_fd()).unwrap(), root.join("b"));
    #[cfg(target_os = "linux")]
    {
        fs::remove_file(root.join("b")).unwrap();
        assert!(matches!(real_path(file.as_fd()), Err(ReadError::Missing)));
    }
}

#[cfg(target_os = "linux")]
#[test]
fn a_file_that_says_it_is_empty_is_read_all_the_same() {
    let mut status = open(Path::new("/proc/self/status"), Links::Refuse, Of::Deckhand).unwrap();
    assert_eq!(status.stamp().size, 0);
    assert!(status.read(1 << 16, Over::Refuse).unwrap().bytes.starts_with(b"Name:"));
    assert!(matches!(open(Path::new("/proc/self/status"), Links::Refuse, Of::Deckhand).unwrap().read(10, Over::Refuse), Err(ReadError::TooLarge)));
}

#[test]
fn deckhands_own_file_may_be_missing_but_not_unreadable() {
    let dir = tempfile::tempdir().unwrap();
    assert!(read_own(&dir.path().join("gone"), 9).unwrap().is_none());
    fs::write(dir.path().join("a"), "text").unwrap();
    assert_eq!(read_own(&dir.path().join("a"), 9).unwrap().unwrap(), b"text");
    assert!(read_own(&dir.path().join("a"), 3).is_err() && read_own(&dir.path().join("a/state.json"), 9).is_err());
}
