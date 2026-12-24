//! Programs copied into a folder of their own, and the links to it.

use deckhand_files::{
    package::FileList,
    programs::{Part, copy, keep, links, list, remove, switch},
    read::Of,
    tree::{TreeError, TreeLimits, Why, is_unfinished, remove_within},
};
use deckhand_os::places::read_link;
use std::{
    ffi::OsStr,
    fs,
    os::unix::fs::{MetadataExt, PermissionsExt, symlink},
    path::{Path, PathBuf},
};

const LIMITS: TreeLimits = TreeLimits { entries: 20, depth: 4, file_bytes: 1 << 20, bytes: 2 << 20 };
/// With this test's own program in it.
const LARGE: TreeLimits = TreeLimits { file_bytes: 1 << 30, bytes: 1 << 30, ..LIMITS };

struct Place {
    _guard: tempfile::TempDir,
    from: PathBuf,
    to: PathBuf,
}

/// Two programs side by side and a folder, among other things.
fn place() -> Place {
    let guard = tempfile::tempdir().unwrap();
    let root = guard.path().canonicalize().unwrap();
    let place = Place { _guard: guard, from: root.join("from"), to: root.join("to") };
    fs::create_dir_all(place.from.join("more/deep")).unwrap();
    fs::create_dir(&place.to).unwrap();
    for (name, size, mode) in [("a", 700_000, 0o755), ("b", 3, 0o755), ("other", 5, 0o644), ("more/x", 0, 0o644), ("more/deep/y.sh", 9, 0o777)] {
        let path = place.from.join(name);
        fs::write(&path, name.bytes().cycle().take(size).collect::<Vec<_>>()).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(mode)).unwrap();
    }
    place
}

fn parts(from: &Path) -> Vec<Part> {
    [("a", "bin/a"), ("b", "b"), ("more", "more")].map(|(name, to)| Part { from: from.join(name), to: to.into() }).into()
}
/// What is in a folder.
fn all_of(folder: PathBuf) -> FileList {
    list(&[Part { from: folder, to: String::new() }], LARGE, Of::Deckhand).unwrap()
}
fn names(folder: &Path) -> Vec<String> {
    let mut names: Vec<_> = fs::read_dir(folder).unwrap().map(|entry| entry.unwrap().file_name().into_string().unwrap()).collect();
    names.sort();
    names
}

#[test]
fn a_copy_has_the_parts_and_nothing_else() {
    let place = place();
    let wanted = list(&parts(&place.from), LIMITS, Of::Deckhand).unwrap();
    assert_eq!(
        wanted.iter().map(|(path, file)| (path, file.size, file.is_executable)).collect::<Vec<_>>(),
        [("b", 3, true), ("bin/a", 700_000, true), ("more/deep/y.sh", 9, true), ("more/x", 0, false)]
    );
    let new = copy(&parts(&place.from), &place.to, LIMITS, Of::Deckhand).unwrap();
    assert!(is_unfinished(new.path().file_name().unwrap()));
    assert_eq!((new.files(), &all_of(new.path())), (&wanted, &wanted));
    new.put(OsStr::new("1.0")).unwrap();
    assert_eq!((names(&place.to), all_of(place.to.join("1.0"))), (vec!["1.0".to_owned()], wanted.clone()));
    for (path, mode) in [("", 0o700), ("bin", 0o700), ("more/deep", 0o700), ("bin/a", 0o500), ("more/x", 0o400), ("more/deep/y.sh", 0o500)] {
        assert_eq!(place.to.join("1.0").join(path).metadata().unwrap().mode() & 0o7777, mode, "{path:?}");
    }

    // the same contents have the same hash, wherever they are, and any change another one
    assert_eq!(all_of(place.to.join("1.0")).hash(), wanted.hash());
    fs::set_permissions(place.from.join("more/x"), fs::Permissions::from_mode(0o755)).unwrap();
    assert_ne!(list(&parts(&place.from), LIMITS, Of::Deckhand).unwrap().hash(), wanted.hash());
}

#[test]
fn a_copy_that_gets_no_name_leaves_nothing() {
    let place = place();
    drop(copy(&parts(&place.from), &place.to, LIMITS, Of::Deckhand).unwrap());
    assert_eq!(names(&place.to), <[String; 0]>::default());

    let refused = |plant: &dyn Fn(&Path), limits: TreeLimits| -> TreeError {
        let place = self::place();
        plant(&place.from);
        let error = copy(&parts(&place.from), &place.to, limits, Of::Deckhand).err().expect("it was copied");
        assert_eq!(list(&parts(&place.from), limits, Of::Deckhand).unwrap_err().to_string(), error.to_string());
        assert_eq!(names(&place.to), <[String; 0]>::default());
        error
    };
    let error = refused(&|from| fs::remove_file(from.join("b")).unwrap(), LIMITS);
    assert!(matches!(error.why, Why::Read(_)) && error.path == "b", "{error}");
    let error = refused(&|from| symlink("x", from.join("more/z")).unwrap(), LIMITS);
    assert!(matches!(error.why, Why::Link) && error.path == "more/z", "{error}");
    let link_itself = |from: &Path| {
        fs::rename(from.join("b"), from.join("c")).unwrap();
        symlink("c", from.join("b")).unwrap();
    };
    let error = refused(&link_itself, LIMITS);
    assert!(matches!(error.why, Why::Link) && error.path == "b", "{error}");
    // the parts share the limits: 700,012 bytes, two files and a folder with three things in it
    assert!(matches!(refused(&|_| {}, TreeLimits { bytes: 700_011, ..LIMITS }).why, Why::TooLarge));
    assert!(matches!(refused(&|_| {}, TreeLimits { entries: 4, ..LIMITS }).why, Why::TooMany));
    let place = self::place();
    copy(&parts(&place.from), &place.to, TreeLimits { bytes: 700_012, entries: 5, depth: 1, file_bytes: 700_000 }, Of::Deckhand).unwrap();
}

#[test]
fn a_folder_that_has_the_name_is_exchanged_and_what_runs_there_goes_on() {
    // what runs there is a copy of this very test. (A program of the system's can be one of many in one file, and go by its name)
    let own = std::env::current_exe().unwrap();
    if own.file_name() == Some(OsStr::new("b")) {
        return std::thread::sleep(std::time::Duration::from_secs(20));
    }
    let place = place();
    fs::copy(own, place.from.join("b")).unwrap();
    let new = || copy(&parts(&place.from), &place.to, LARGE, Of::Deckhand).unwrap();
    new().put(OsStr::new("1.0")).unwrap();
    let mut runs = std::process::Command::new(place.to.join("1.0/b")).args(["--exact", "a_folder_that_has_the_name_is_exchanged_and_what_runs_there_goes_on"]).spawn().unwrap();
    let changed = place.to.join("1.0/more/x");
    fs::set_permissions(&changed, fs::Permissions::from_mode(0o600)).unwrap();
    fs::write(&changed, "changed").unwrap();
    let again = new();
    let wanted = again.files().clone();
    let put = again.put(OsStr::new("1.0"));
    let still_runs = runs.try_wait().unwrap().is_none();
    runs.kill().unwrap();
    runs.wait().unwrap();
    put.unwrap();
    assert!(still_runs);
    assert_eq!((names(&place.to), all_of(place.to.join("1.0"))), (vec!["1.0".to_owned()], wanted));
}

#[test]
fn a_link_leads_to_the_old_one_or_the_new_one() {
    let place = place();
    let link = place.to.join("current");
    for to in ["1.0", "2.0", "2.0"] {
        switch(&link, OsStr::new(to)).unwrap();
        assert_eq!((fs::read_link(&link).unwrap(), names(&place.to)), (to.into(), vec!["current".to_owned()]));
    }
    // a folder is in its place, which a link can't replace
    fs::create_dir(place.to.join("folder")).unwrap();
    switch(&place.to.join("folder"), OsStr::new("1.0")).unwrap_err();
    assert_eq!(names(&place.to), ["current", "folder"]);

    // somebody who looks all the time never finds none
    let done = std::sync::atomic::AtomicBool::new(false);
    std::thread::scope(|scope| {
        let looks = scope.spawn(|| {
            let mut seen = [0; 2];
            while !done.load(std::sync::atomic::Ordering::Relaxed) {
                seen[usize::from(read_link(&link).unwrap().expect("there is always one") == "1.0")] += 1;
            }
            seen
        });
        for _ in 0..500 {
            switch(&link, OsStr::new("1.0")).unwrap();
            switch(&link, OsStr::new("2.0")).unwrap();
        }
        done.store(true, std::sync::atomic::Ordering::Relaxed);
        assert!(looks.join().unwrap().iter().all(|count| *count > 0));
    });
}

#[test]
fn links_are_in_a_folder_that_is_new_each_time() {
    let place = place();
    let new = || links(&place.to, "choice-", &[("a", "../1.0".into()), ("b", "x".into())]).unwrap();
    let mut both = vec![new(), new()];
    both.sort();
    assert_eq!(names(&place.to), both);
    for name in both {
        assert_eq!(name.strip_prefix("choice-").map(str::len), Some(16), "{name}");
        let folder = place.to.join(name);
        assert_eq!((names(&folder), folder.metadata().unwrap().mode() & 0o777), (vec!["a".to_owned(), "b".to_owned()], 0o700));
        assert_eq!(["a", "b"].map(|name| fs::read_link(folder.join(name)).unwrap()), ["../1.0", "x"].map(PathBuf::from));
    }
}

#[test]
fn what_is_removed_has_no_name_from_the_first_moment_on() {
    let place = place();
    copy(&parts(&place.from), &place.to, LIMITS, Of::Deckhand).unwrap().put(OsStr::new("1.0")).unwrap();
    fs::create_dir(place.to.join("kept")).unwrap();
    remove(&place.to.join("1.0")).unwrap();
    assert_eq!(names(&place.to), ["kept"]);
    assert_eq!(remove(&place.to.join("1.0")).unwrap_err().kind(), std::io::ErrorKind::NotFound);
    keep(&place.to).unwrap();

    // what was cut short is found by its name, and nothing else is
    fs::create_dir_all(place.to.join(".tmp-0123456789abcdef/x")).unwrap();
    symlink("kept", place.to.join(".tmp-0123456789abcdee")).unwrap();
    fs::create_dir(place.to.join(".tmp-mine")).unwrap();
    remove_within(&place.to, is_unfinished).unwrap();
    assert_eq!(names(&place.to), [".tmp-mine", "kept"]);
}
