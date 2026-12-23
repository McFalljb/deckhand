use std::{fs, os::unix::fs::PermissionsExt};

use super::*;

fn mode_of(path: &Path) -> u32 {
    path.metadata().unwrap().permissions().mode() & 0o7777
}

fn names(folder: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(folder).unwrap().map(|entry| entry.unwrap().file_name().into_string().unwrap()).collect();
    names.sort();
    names
}

#[test]
fn a_write_that_fails_at_any_step_leaves_the_old_file_or_the_new_one() {
    for there in [true, false] {
        for step in [At::Made, At::Written, At::Synced, At::Renamed] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("a");
            if there {
                fs::write(&path, "old").unwrap();
            }
            let mut stop = |at| if at == step { Err(io::ErrorKind::StorageFull.into()) } else { Ok(()) };
            let error = write_atomic_with(&path, b"new", 0o600, Lasts::PowerCut, &mut stop).unwrap_err();
            let is_new = matches!(error, WriteError::NotKept(_));
            assert_eq!(is_new, step == At::Renamed);
            let want = if is_new { Some("new") } else { there.then_some("old") };
            assert_eq!(fs::read_to_string(&path).ok().as_deref(), want, "{step:?}");
            assert_eq!(names(dir.path()), want.map(|_| "a".to_owned()).into_iter().collect::<Vec<_>>(), "nothing is left beside it");
        }
    }
}

/// The program ends at a step, with nothing cleaned up: what a crash leaves on the disk.
#[test]
fn a_crash_at_any_step_leaves_the_old_file_or_the_new_one_and_litter_that_is_swept() {
    for step in [At::Made, At::Written, At::Synced, At::Renamed] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a");
        fs::write(&path, "old").unwrap();
        let copy = tempfile::tempdir().unwrap();
        let mut crash = |at| {
            if at == step {
                for name in names(dir.path()) {
                    fs::copy(dir.path().join(&name), copy.path().join(&name)).unwrap();
                }
            }
            Ok(())
        };
        write_atomic_with(&path, b"new", 0o600, Lasts::PowerCut, &mut crash).unwrap();
        let after = copy.path().join("a");
        assert_eq!(fs::read_to_string(&after).unwrap(), if step == At::Renamed { "new" } else { "old" });
        assert_eq!(names(copy.path()).len(), if step == At::Renamed { 1 } else { 2 });
        let now = SystemTime::now();
        sweep(&after, now, Duration::from_secs(60));
        assert_eq!(names(copy.path()).len(), if step == At::Renamed { 1 } else { 2 }, "it may be another program's");
        sweep(&after, now + Duration::from_secs(120), Duration::from_secs(60));
        assert_eq!(names(copy.path()), ["a"]);
    }
}

#[test]
fn a_sweep_takes_only_what_a_write_makes() {
    let dir = tempfile::tempdir().unwrap();
    let ours = "a.json.tmp-0123456789abcdef";
    let others = ["a.json", "a.json.tmp-", "a.json.tmp-0123456789ABCDEF", "a.json.tmp-0123456789abcde", "b.json.tmp-0123456789abcdef", "a.json.unreadable-12"];
    for name in others.iter().chain([&ours]) {
        fs::write(dir.path().join(name), "").unwrap();
    }
    sweep(&dir.path().join("a.json"), SystemTime::now() + Duration::from_secs(120), Duration::from_secs(60));
    let mut want = others.map(str::to_owned);
    want.sort();
    assert_eq!(names(dir.path()), want);
}

#[test]
fn a_file_has_the_permissions_asked_for() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a");
    for mode in [0o600, 0o644, 0o755, 0o400, 0o600] {
        write_atomic(&path, b"x", mode, Lasts::Crash).unwrap();
        assert_eq!(mode_of(&path), mode);
    }
}

#[test]
fn only_a_file_is_replaced() {
    let dir = tempfile::tempdir().unwrap();
    let at = |name: &str| dir.path().join(name);
    fs::write(at("file"), "old").unwrap();
    std::os::unix::fs::symlink(at("file"), at("link")).unwrap();
    fs::create_dir(at("folder")).unwrap();
    for name in ["link", "folder"] {
        assert!(matches!(write_atomic(&at(name), b"new", 0o600, Lasts::Crash), Err(WriteError::NotAFile)));
    }
    assert!(matches!(write_atomic(&at("gone/a"), b"new", 0o600, Lasts::Crash), Err(WriteError::Io(_))));
    assert_eq!(fs::read_to_string(at("file")).unwrap(), "old");
    assert_eq!(names(dir.path()), ["file", "folder", "link"]);
}

#[test]
fn a_new_folder_is_the_users_alone() {
    let dir = tempfile::tempdir().unwrap();
    let deep = dir.path().join("a/b/c");
    make_folder(&deep).unwrap();
    make_folder(&deep).unwrap();
    assert_eq!((mode_of(&deep), mode_of(&dir.path().join("a"))), (0o700, 0o700));
    fs::write(dir.path().join("file"), "").unwrap();
    assert!(make_folder(&dir.path().join("file")).is_err() && make_folder(&dir.path().join("file/below")).is_err());
}

#[test]
fn a_rename_never_replaces_anything() {
    let dir = tempfile::tempdir().unwrap();
    let (a, b) = (dir.path().join("a"), dir.path().join("b"));
    fs::write(&a, "a").unwrap();
    fs::write(&b, "b").unwrap();
    assert!(matches!(rename_new(&a, &b), Moved::Taken));
    assert_eq!((fs::read_to_string(&a).unwrap(), fs::read_to_string(&b).unwrap()), ("a".into(), "b".into()));
    fs::remove_file(&b).unwrap();
    assert!(matches!(rename_new(&a, &b), Moved::Done));
    assert!(matches!(rename_new(&a, &b), Moved::Failed(_)));
    assert_eq!(names(dir.path()), ["b"]);
}

#[test]
fn a_long_name_has_room_for_a_temporary_one() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("ä".repeat(127));
    write_atomic(&path, b"x", 0o600, Lasts::Crash).unwrap();
    assert_eq!(fs::read(&path).unwrap(), b"x");
}
