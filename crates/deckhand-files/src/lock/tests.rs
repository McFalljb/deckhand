use super::*;
use std::{
    fs,
    process::{Child, Command},
    sync::atomic::{AtomicUsize, Ordering::SeqCst},
};

const NOW: fn() -> SystemTime = SystemTime::now;

fn place() -> (tempfile::TempDir, PathBuf) {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("a.json.lock");
    (folder, path)
}

/// A process that has ended.
fn gone() -> u32 {
    let mut child = Command::new("true").spawn().unwrap();
    child.wait().unwrap();
    child.id()
}

/// One that runs until this is dropped.
struct Running(Child);

impl Running {
    fn new() -> Self {
        Self(Command::new("sleep").arg("60").spawn().unwrap())
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        self.0.kill().unwrap();
        self.0.wait().unwrap();
    }
}

fn names(folder: &tempfile::TempDir) -> Vec<String> {
    fs::read_dir(folder.path()).unwrap().map(|entry| entry.unwrap().file_name().into_string().unwrap()).collect()
}

fn write(path: &Path, pid: u32) {
    fs::write(path, format!("{{\"pid\":{pid}}}")).unwrap();
}

#[test]
fn a_lock_is_one_programs_until_it_is_done() {
    let (folder, path) = place();
    let lock = Lock::take(&path, NOW()).unwrap();
    assert_eq!(fs::read_to_string(&path).unwrap(), format!("{{\"pid\":{}}}", std::process::id()));
    assert!(lock.is_held() && matches!(Lock::take(&path, NOW()), Err(LockError::Held(Some(pid))) if pid == std::process::id()));
    assert_eq!(names(&folder), ["a.json.lock"]);
    drop(lock);
    assert!(names(&folder).is_empty());

    let other = Running::new();
    write(&path, other.0.id());
    assert!(matches!(Lock::take(&path, NOW()), Err(LockError::Held(Some(pid))) if pid == other.0.id()));
}

#[test]
fn whoever_lost_a_lock_knows_it_and_leaves_the_new_one() {
    let (folder, path) = place();
    let first = Lock::take(&path, NOW()).unwrap();
    // a second program has moved it aside by mistake, and a third one takes it
    fs::rename(&path, folder.path().join("aside")).unwrap();
    assert!(!first.is_held());
    let third = Lock::take(&path, NOW()).unwrap();
    assert!(!first.is_held() && third.is_held());
    drop(first);
    assert!(third.is_held());
}

#[test]
fn a_lock_whose_program_is_gone_is_taken_over() {
    let (folder, path) = place();
    write(&path, gone());
    drop(Lock::take(&path, NOW()).unwrap());
    // without a text it may still be being written
    for text in ["", "{", "{}", "{\"pid\":0}", "{\"pid\":-1}", "{\"pid\":99999999999}"] {
        fs::write(&path, text).unwrap();
        assert!(matches!(Lock::take(&path, NOW()), Err(LockError::Held(None))), "{text}");
        assert!(matches!(Lock::take(&path, NOW() - 2 * OLD), Err(LockError::Held(None))), "{text}");
        drop(Lock::take(&path, NOW() + 2 * OLD).unwrap());
    }
    // one of this process's own that was put back after it had let go
    write(&path, std::process::id());
    drop(Lock::take(&path, NOW()).unwrap());
    // but one that it still has is its own, however long the write takes
    let slow = Lock::take(&path, NOW()).unwrap();
    assert!(matches!(Lock::take(&path, NOW() + 1000 * OLD), Err(LockError::Held(Some(pid))) if pid == std::process::id()));
    assert!(slow.is_held());
    drop(slow);
    // but never a running program's, however old
    let other = Running::new();
    write(&path, other.0.id());
    assert!(matches!(Lock::take(&path, NOW() + 1000 * OLD), Err(LockError::Held(Some(_)))));
    fs::remove_file(&path).unwrap();
    assert!(names(&folder).is_empty());
    assert!(matches!(Lock::take(&folder.path().join("none/lock"), NOW()), Err(LockError::Io(_))));
}

#[test]
fn a_lock_that_another_program_took_over_first_is_given_back() {
    let (folder, path) = place();
    let other = Running::new();
    let new_file = || {
        write(&path.with_extension("new"), other.0.id());
        fs::rename(path.with_extension("new"), &path).unwrap();
    };
    // a new file can get the number of the old one
    let same_number = || write(&path, other.0.id());
    for faster in [&new_file as &dyn Fn(), &same_number] {
        write(&path, gone());
        let result = Lock::take_with(&path, NOW(), &mut |at| {
            if at == At::Judged {
                faster();
            }
        });
        assert!(matches!(result, Err(LockError::Held(Some(pid))) if pid == other.0.id()));
        assert_eq!(look(&path).unwrap().unwrap().0.pid, Some(other.0.id()));
        assert_eq!(names(&folder), ["a.json.lock"]);
    }
}

#[test]
fn a_lock_that_was_let_go_after_the_look_is_not_an_old_one() {
    let (folder, path) = place();
    // by this process, or by one that has ended since, and which may have left it a second name when it was killed
    for (by_us, has_second_name) in [(true, false), (false, false), (true, true), (false, true)] {
        let mut first = Some(Lock::take(&path, NOW()).unwrap());
        let second = folder.path().join("a.json.lock.new-1-0123456789abcdef");
        if has_second_name {
            fs::hard_link(&path, &second).unwrap();
        }
        if !by_us {
            write(&path, gone());
        }
        let mut next = None;
        let result = Lock::take_with(&path, NOW(), &mut |at| match at {
            At::Looked if next.is_none() => {
                drop(first.take());
                let _ = fs::remove_file(&path);
                next = Some(Lock::take(&path, NOW()).unwrap());
            }
            At::Looked => {}
            At::Judged => panic!("the next one's lock is moved aside"),
        });
        assert!(matches!(result, Err(LockError::Held(Some(pid))) if pid == std::process::id()));
        assert!(next.unwrap().is_held());
        assert_eq!(fs::remove_file(&second).is_ok(), has_second_name);
    }
    assert!(names(&folder).is_empty());
}

#[test]
fn only_one_of_two_takes_a_lock_over() {
    let (folder, path) = place();
    let (holders, taken) = (AtomicUsize::new(0), AtomicUsize::new(0));
    let old = gone();
    for _ in 0..500 {
        write(&path, old);
        std::thread::scope(|scope| {
            for _ in 0..2 {
                scope.spawn(|| {
                    if let Ok(_lock) = Lock::take(&path, NOW()) {
                        assert_eq!(holders.fetch_add(1, SeqCst), 0);
                        taken.fetch_add(1, SeqCst);
                        holders.fetch_sub(1, SeqCst);
                    }
                });
            }
        });
        // (one that was put back too late for its owner to remove it)
        let _ = fs::remove_file(&path);
    }
    assert!(taken.load(SeqCst) >= 500);
    assert!(names(&folder).is_empty());
}
