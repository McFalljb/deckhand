use super::*;
use std::{fs, os::unix::fs::PermissionsExt};

/// A package with these files, as it is on a disk that tells `UI` from `ui`.
fn package(files: &[(&str, &str)]) -> Package {
    let mut package = Package::default();
    for (path, text) in files {
        let info = FileInfo { is_executable: false, size: text.len() as u64, hash: Sha256::digest(text).into() };
        package.list.0.insert((*path).into(), info);
        package.contents.insert((*path).into(), text.as_bytes().into());
    }
    package
}

#[test]
fn a_copy_that_does_not_come_out_as_approved_is_none() {
    let folder = tempfile::tempdir().unwrap();
    let package = package(&[("UI/a", "a"), ("ui/b", "b")]);
    let changes: [&dyn Fn(&Path); 3] = [
        // what a disk does that takes both folders for one
        &|copy| {
            fs::rename(copy.join("ui/b"), copy.join("UI/b")).unwrap();
            let _ = fs::remove_dir(copy.join("ui"));
        },
        &|copy| fs::write(copy.join("ui/c"), "").unwrap(),
        &|copy| fs::remove_file(copy.join("ui/b")).unwrap(),
    ];
    for change in changes {
        assert!(matches!(make_copy_with(folder.path(), "p", &package, &mut |_, copy| change(copy)), Err(CopyError::Differs)));
        assert_eq!(fs::read_dir(folder.path().join("p")).unwrap().count(), 0);
    }
}

#[test]
fn a_copy_that_the_disk_may_not_have_is_made_again() {
    if rustix::process::geteuid().is_root() {
        return; // it can open any folder
    }
    let folder = tempfile::tempdir().unwrap();
    let (package, parent) = (package(&[("a", "a")]), folder.path().join("p"));
    let mode = |mode| fs::set_permissions(&parent, fs::Permissions::from_mode(mode)).unwrap();
    // it can't be opened any more, to wait for it
    assert!(matches!(make_copy_with(folder.path(), "p", &package, &mut |_, _| mode(0o300)), Err(CopyError::Io(_))));
    mode(0o700);
    assert_eq!(fs::read_dir(&parent).unwrap().count(), 0);
    make_copy(folder.path(), "p", &package).unwrap();
    keep_copies(folder.path(), "p", &[]).unwrap();
}

/// On a Mac's usual disk there is no copy, elsewhere it is the right one.
#[test]
fn a_disk_that_takes_two_names_for_one_makes_no_wrong_copy() {
    let folder = tempfile::tempdir().unwrap();
    fs::create_dir(folder.path().join("Case")).unwrap();
    let is_one = folder.path().join("case").exists();
    let package = package(&[("UI/a", "a"), ("ui/b", "b")]);
    match make_copy(folder.path(), "p", &package) {
        Err(CopyError::Differs) => assert!(is_one && read_copy(folder.path(), "p", package.hash(), package.limits()).unwrap().is_none()),
        copy => {
            assert!(!is_one && copy.is_ok());
            assert_eq!(read_copy(folder.path(), "p", package.hash(), package.limits()).unwrap(), Some(package));
        }
    }
    keep_copies(folder.path(), "p", &[]).unwrap();
}

/// Two cores make the same copy, and the other one has only just given it its name.
#[test]
fn a_copy_that_another_core_made_meanwhile_is_sealed_and_kept_too() {
    let folder = tempfile::tempdir().unwrap();
    let (packages, elsewhere) = (folder.path().join("packages"), folder.path().join("elsewhere"));
    let package = package(&[("a", "a")]);
    let path = copy_path(&packages, "p", package.hash());
    let open = |path: &Path| fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
    // it may be removed again before it is looked at, `gone` times
    for gone in 0..4 {
        let mut taken = 0;
        let made = make_copy_with(&packages, "p", &package, &mut |at, _| match at {
            At::Written if taken == 0 || taken < gone => {
                let theirs = make_copy(&elsewhere, "p", &package).unwrap();
                open(&theirs);
                fs::rename(&theirs, &path).unwrap();
                crate::write::log::take();
            }
            At::Written => {}
            At::Taken => {
                taken += 1;
                if taken <= gone {
                    keep_copies(&packages, "p", &[]).unwrap();
                }
            }
        });
        let last = crate::write::log::take().pop();
        if gone < 2 {
            assert_eq!(made.unwrap(), path, "{gone}");
            assert_eq!(path.metadata().unwrap().permissions().mode() & 0o777, SEALED, "{gone}");
            assert_eq!(last, Some(crate::write::log::Did::Sync(Sync::Kept)), "{gone}");
        } else {
            assert!(matches!(made, Err(CopyError::Io(_))) && taken == 2 && !path.exists(), "{gone}: {made:?}");
        }
        keep_copies(&packages, "p", &[]).unwrap();
        keep_copies(&elsewhere, "p", &[]).unwrap();
    }
}
