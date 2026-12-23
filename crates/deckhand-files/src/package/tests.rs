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
        assert!(matches!(make_copy_with(folder.path(), "p", &package, change), Err(CopyError::Differs)));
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
    assert!(matches!(make_copy_with(folder.path(), "p", &package, &|_| mode(0o300)), Err(CopyError::Io(_))));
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
