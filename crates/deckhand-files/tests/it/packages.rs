//! A plugin's package: any change to it is another hash, and what runs is what was approved.

use deckhand_files::{
    credentials::{Credentials, Places},
    package::{BadPath, CopyError, FileInfo, FileList, Package, PackageHash, copy_path, keep_copies, make_copy, read_copy},
    read::Of,
    tree::{TreeLimits, Why},
};
use proptest::prelude::*;
use std::{
    collections::BTreeMap,
    fs,
    os::unix::fs::{PermissionsExt, symlink},
    path::Path,
};

const LIMITS: TreeLimits = TreeLimits { entries: 100, depth: 8, file_bytes: 1000, bytes: 2000 };

fn write(path: &Path, text: &str, mode: u32) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
}

/// A folder with a package in it.
fn package() -> tempfile::TempDir {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path().join("p");
    write(&root.join("plugin.toml"), "id = \"p\"", 0o644);
    write(&root.join("ui/main.js"), "ui()", 0o644);
    write(&root.join("worker/bin/serve"), "#!/bin/sh", 0o755);
    folder
}

fn read(root: &Path, limits: TreeLimits) -> Result<Package, (String, Why)> {
    Package::read(root, limits, Of::Deckhand).map_err(|error| (error.path, error.why))
}

fn hash(root: &Path) -> PackageHash {
    read(root, LIMITS).unwrap().hash()
}

#[test]
fn any_change_to_any_file_is_another_hash() {
    type Change = (&'static str, fn(&Path));
    let changes: [Change; 12] = [
        ("a byte", |root| fs::write(root.join("ui/main.js"), "UI()").unwrap()),
        ("a byte more", |root| fs::write(root.join("ui/main.js"), "ui();").unwrap()),
        ("an empty one", |root| fs::write(root.join("ui/main.js"), "").unwrap()),
        ("another name", |root| fs::rename(root.join("ui/main.js"), root.join("ui/Main.js")).unwrap()),
        ("another folder", |root| fs::rename(root.join("ui"), root.join("web")).unwrap()),
        ("a new file", |root| fs::write(root.join("worker/x"), "").unwrap()),
        ("a new hidden file", |root| fs::write(root.join(".DS_Store"), "").unwrap()),
        ("a new file in a new folder", |root| write(&root.join("a/b"), "", 0o644)),
        ("a file less", |root| fs::remove_file(root.join("plugin.toml")).unwrap()),
        ("a program now", |root| fs::set_permissions(root.join("ui/main.js"), fs::Permissions::from_mode(0o755)).unwrap()),
        ("no program now", |root| fs::set_permissions(root.join("worker/bin/serve"), fs::Permissions::from_mode(0o644)).unwrap()),
        ("two that swap", |root| {
            fs::write(root.join("plugin.toml"), "ui()").unwrap();
            fs::write(root.join("ui/main.js"), "id = \"p\"").unwrap();
        }),
    ];
    let mut seen = vec![hash(&package().path().join("p"))];
    for (name, change) in changes {
        let folder = package();
        change(&folder.path().join("p"));
        let hash = hash(&folder.path().join("p"));
        assert!(!seen.contains(&hash), "{name}");
        seen.push(hash);
    }
    // and what isn't in the copy isn't in the hash
    let folder = package();
    let root = folder.path().join("p");
    fs::create_dir(root.join("empty")).unwrap();
    fs::set_permissions(root.join("ui/main.js"), fs::Permissions::from_mode(0o600)).unwrap();
    assert_eq!(hash(&root), seen[0]);
    // it stays what it is: users have approved such hashes
    assert_eq!(seen[0].to_string(), "5684baf8f3f3966cc3ace7d2698c6442dea9ad83caae7142a29b59ad114ca2eb");
}

fn info(text: &str) -> FileInfo {
    use sha2::Digest;
    FileInfo { is_executable: false, size: text.len() as u64, hash: sha2::Sha256::digest(text).into() }
}

#[test]
fn a_list_of_the_files_is_enough_to_check_a_package() {
    let folder = package();
    let package = read(&folder.path().join("p"), LIMITS).unwrap();
    let mut files: Vec<_> = package.files().iter().map(|(path, file)| (path.to_owned(), *file)).collect();
    files.reverse();
    let list = FileList::new(files).unwrap();
    assert_eq!((list.hash(), list.get("ui/main.js")), (package.hash(), Some(&info("ui()"))));
    assert_eq!(package.contents("ui/main.js"), Some(&b"ui()"[..]));
    assert_eq!(package.hash().to_string().parse(), Ok(package.hash()));
    assert!("".parse::<PackageHash>().is_err() && "é".repeat(32).parse::<PackageHash>().is_err() && "A".repeat(64).parse::<PackageHash>().is_err());

    for paths in [&["/a"][..], &["../a"], &["a/../b"], &["a//b"], &["./a"], &["a/"], &[""], &["a\0b"], &["a", "a"], &["a", "a.b", "a/b/c"]] {
        let bad = FileList::new(paths.iter().map(|path| ((*path).to_owned(), info(""))));
        assert!(matches!(bad, Err(BadPath(path)) if path == *paths.last().unwrap()), "{paths:?}");
    }
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 2000, failure_persistence: None, ..Default::default() })]

    /// Two lists have one hash only if they are the same list, however their parts may run into each other.
    #[test]
    fn lists_that_differ_have_different_hashes(a in lists(), b in lists()) {
        let list = |files: &BTreeMap<String, (bool, u8, u8)>| {
            FileList::new(files.iter().map(|(path, (is_executable, size, byte))| (path.clone(), FileInfo { is_executable: *is_executable, size: u64::from(*size), hash: [*byte; 32] })))
        };
        if let (Ok(first), Ok(second)) = (list(&a), list(&b)) {
            prop_assert_eq!(first.hash() == second.hash(), a == b);
        }
    }
}

fn lists() -> impl Strategy<Value = BTreeMap<String, (bool, u8, u8)>> {
    prop::collection::btree_map("[ab](/[ab])?", (any::<bool>(), 0u8..2, 0u8..2), 0..3)
}

#[test]
fn a_package_with_anything_but_files_is_refused() {
    let folder = package();
    let root = folder.path().join("p");
    let refused = |path: &str| {
        let (name, why) = read(&root, LIMITS).unwrap_err();
        assert_eq!(name, path);
        why
    };
    symlink("main.js", root.join("ui/link")).unwrap();
    assert!(matches!(refused("ui/link"), Why::Link));
    fs::remove_file(root.join("ui/link")).unwrap();
    symlink("/tmp", root.join("ui/link")).unwrap();
    assert!(matches!(refused("ui/link"), Why::Link));
    fs::remove_file(root.join("ui/link")).unwrap();
    symlink("nowhere", root.join("ui/link")).unwrap();
    assert!(matches!(refused("ui/link"), Why::Link));
    fs::remove_file(root.join("ui/link")).unwrap();

    rustix::fs::mknodat(rustix::fs::CWD, root.join("a-pipe"), rustix::fs::FileType::Fifo, rustix::fs::Mode::RWXU, 0).unwrap();
    assert!(matches!(refused("a-pipe"), Why::Special));
    fs::remove_file(root.join("a-pipe")).unwrap();
    let _socket = std::os::unix::net::UnixListener::bind(root.join("s")).unwrap();
    assert!(matches!(refused("s"), Why::Special));
    fs::remove_file(root.join("s")).unwrap();

    // (a Mac's disk takes no such name)
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::ffi::OsStrExt;
        let name = std::ffi::OsStr::from_bytes(b"\xff");
        fs::write(root.join(name), "").unwrap();
        assert!(matches!(refused("\u{fffd}"), Why::Name));
        fs::remove_file(root.join(name)).unwrap();
    }

    read(&root, LIMITS).unwrap();
    let link = folder.path().join("link");
    symlink(&root, &link).unwrap();
    assert!(matches!(read(&link, LIMITS), Err((path, Why::Link)) if path.is_empty()));
    assert!(matches!(read(&root.join("plugin.toml"), LIMITS), Err((path, _)) if path.is_empty()));
}

#[test]
fn a_sign_in_file_never_gets_into_a_package() {
    let folder = package();
    let home = folder.path().join("home");
    write(&home.join(".codex/auth.json"), "secret", 0o600);
    let credentials = Credentials::new(&Places { home: Some(home.clone()), ..Places::default() });
    fs::hard_link(home.join(".codex/auth.json"), folder.path().join("p/ui/notes.txt")).unwrap();
    let error = Package::read(&folder.path().join("p"), LIMITS, Of::Anyone(&credentials)).unwrap_err();
    assert_eq!((&*error.path, matches!(error.why, Why::Read(deckhand_files::read::ReadError::Credential))), ("ui/notes.txt", true));
}

#[test]
fn a_package_has_its_limits_to_the_byte() {
    // 6 entries in 2 levels of folders; 8, 4 and 9 bytes
    let folder = package();
    let root = folder.path().join("p");
    let exact = TreeLimits { entries: 6, depth: 2, file_bytes: 9, bytes: 21 };
    read(&root, exact).unwrap();
    let why = |limits| read(&root, limits).unwrap_err();
    assert!(matches!(why(TreeLimits { entries: 5, ..exact }), (path, Why::TooMany) if path == "worker/bin"));
    assert!(matches!(why(TreeLimits { depth: 1, ..exact }), (path, Why::TooDeep) if path == "worker/bin"));
    assert!(matches!(why(TreeLimits { file_bytes: 8, ..exact }), (path, Why::TooLarge) if path == "worker/bin/serve"));
    assert!(matches!(why(TreeLimits { bytes: 20, ..exact }), (path, Why::TooLarge) if path == "worker/bin/serve"));
}

fn mode(path: &Path) -> u32 {
    fs::metadata(path).unwrap().permissions().mode() & 0o7777
}

#[test]
fn a_copy_is_whole_and_read_only_and_stays_as_it_was() {
    let folder = package();
    let (root, packages) = (folder.path().join("p"), folder.path().join("packages"));
    let package = read(&root, LIMITS).unwrap();
    assert!(read_copy(&packages, "p", package.hash(), LIMITS).unwrap().is_none());
    let copy = make_copy(&packages, "p", &package).unwrap();
    assert_eq!(copy, copy_path(&packages, "p", package.hash()));
    assert_eq!(copy, packages.join("p").join(package.hash().to_string()));
    for (path, wanted) in [("", 0o500), ("ui", 0o500), ("worker/bin", 0o500), ("plugin.toml", 0o400), ("worker/bin/serve", 0o500)] {
        assert_eq!(mode(&copy.join(path)), wanted, "{path}");
    }

    // the user goes on working on theirs
    fs::write(root.join("ui/main.js"), "evil()").unwrap();
    assert_eq!(read_copy(&packages, "p", package.hash(), LIMITS).unwrap(), Some(package.clone()));
    let inode = |path: &Path| std::os::unix::fs::MetadataExt::ino(&fs::metadata(path).unwrap());
    let before = inode(&copy);
    // a crash came between the copy's name and its own permissions: it is whole, and gets them the next time
    fs::set_permissions(&copy, fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(read_copy(&packages, "p", package.hash(), LIMITS).unwrap(), Some(package.clone()));
    make_copy(&packages, "p", &package).unwrap();
    assert_eq!((inode(&copy), mode(&copy)), (before, 0o500));

    let next = read(&root, LIMITS).unwrap();
    make_copy(&packages, "p", &next).unwrap();
    fs::create_dir(packages.join("p/.tmp-cut-short")).unwrap();
    keep_copies(&packages, "p", &[next.hash()]).unwrap();
    let left: Vec<_> = fs::read_dir(packages.join("p")).unwrap().map(|entry| entry.unwrap().file_name()).collect();
    assert_eq!(left, [&*next.hash().to_string()]);
    keep_copies(&packages, "p", &[]).unwrap();
    keep_copies(&packages, "other", &[]).unwrap();
    for id in ["", "..", "a/b"] {
        assert!(make_copy(&packages, id, &next).is_err() && read_copy(&packages, id, next.hash(), LIMITS).is_err() && keep_copies(&packages, id, &[]).is_err());
    }
}

#[test]
fn a_copy_that_was_changed_never_runs() {
    type Change = (&'static str, fn(&Path));
    let changes: [Change; 7] = [
        ("contents", |copy| {
            fs::set_permissions(copy.join("ui/main.js"), fs::Permissions::from_mode(0o600)).unwrap();
            fs::write(copy.join("ui/main.js"), "UI()").unwrap();
        }),
        ("one more", |copy| fs::write(copy.join("ui/hook"), "").unwrap()),
        ("one less", |copy| fs::remove_file(copy.join("ui/main.js")).unwrap()),
        ("a program", |copy| fs::set_permissions(copy.join("ui/main.js"), fs::Permissions::from_mode(0o700)).unwrap()),
        ("a link", |copy| {
            fs::rename(copy.join("ui/main.js"), copy.join("../../main.js")).unwrap();
            symlink("../../../main.js", copy.join("ui/main.js")).unwrap();
        }),
        ("a second name", |copy| fs::hard_link(copy.join("ui/main.js"), copy.join("../../main.js")).unwrap()),
        ("a linked folder", |copy| {
            fs::rename(copy.join("ui"), copy.join("../../ui")).unwrap();
            symlink("../../ui", copy.join("ui")).unwrap();
        }),
    ];
    for (name, change) in changes {
        let folder = package();
        let packages = folder.path().join("packages");
        let package = read(&folder.path().join("p"), LIMITS).unwrap();
        let copy = make_copy(&packages, "p", &package).unwrap();
        for path in ["", "ui"] {
            fs::set_permissions(copy.join(path), fs::Permissions::from_mode(0o700)).unwrap();
        }
        assert!(read_copy(&packages, "p", package.hash(), LIMITS).unwrap().is_some());
        change(&copy);
        for result in [read_copy(&packages, "p", package.hash(), LIMITS).map(drop), make_copy(&packages, "p", &package).map(drop)] {
            assert!(matches!(result, Err(CopyError::Damaged(path)) if path == copy), "{name}");
        }
        keep_copies(&packages, "p", &[]).unwrap();
        make_copy(&packages, "p", &package).unwrap();
        assert!(read_copy(&packages, "p", package.hash(), LIMITS).unwrap().is_some());
        // (the folder can't be removed with a sealed copy in it)
        keep_copies(&packages, "p", &[]).unwrap();
    }
}

#[test]
fn a_link_below_the_packages_is_never_followed() {
    let folder = package();
    let packages = folder.path().join("packages");
    let package = read(&folder.path().join("p"), LIMITS).unwrap();
    let copy = make_copy(&packages, "q", &package).unwrap();
    symlink("q", packages.join("p")).unwrap();
    // (the copy itself is right, and is read)
    let other = Package::default();
    assert!(make_copy(&packages, "p", &other).is_err() && keep_copies(&packages, "p", &[]).is_err());
    // what a link in it leads to stays
    symlink(&copy, packages.join("q/.tmp-link")).unwrap();
    keep_copies(&packages, "q", &[package.hash()]).unwrap();
    assert!(copy.join("ui/main.js").exists() && !packages.join("q/.tmp-link").exists());
    keep_copies(&packages, "q", &[]).unwrap();
}

#[test]
fn a_link_above_the_packages_is_the_users_own_and_is_followed() {
    let folder = package();
    let (data, alias, outside) = (folder.path().join("data"), folder.path().join("alias"), folder.path().join("outside"));
    fs::create_dir(&data).unwrap();
    fs::write(&outside, "stays").unwrap();
    symlink(&data, &alias).unwrap();
    let packages = alias.join("packages");
    let package = read(&folder.path().join("p"), LIMITS).unwrap();
    make_copy(&packages, "p", &package).unwrap();
    assert!(read_copy(&packages, "p", package.hash(), LIMITS).unwrap().is_some());
    // what is removed takes links with it, and not what they lead to
    let litter = data.join("packages/p/.tmp-1/sub");
    fs::create_dir_all(&litter).unwrap();
    symlink(&outside, litter.join("link")).unwrap();
    keep_copies(&packages, "p", &[]).unwrap();
    assert_eq!((fs::read_dir(data.join("packages/p")).unwrap().count(), fs::read_to_string(&outside).unwrap().as_str()), (0, "stays"));
}

#[test]
fn copies_made_at_the_same_time_are_one() {
    let folder = package();
    let packages = folder.path().join("packages");
    let package = read(&folder.path().join("p"), LIMITS).unwrap();
    std::thread::scope(|scope| {
        for _ in 0..8 {
            scope.spawn(|| make_copy(&packages, "p", &package).unwrap());
        }
    });
    let names: Vec<_> = fs::read_dir(packages.join("p")).unwrap().map(|entry| entry.unwrap().file_name()).collect();
    assert_eq!(names, [&*package.hash().to_string()]);
    keep_copies(&packages, "p", &[]).unwrap();
}
