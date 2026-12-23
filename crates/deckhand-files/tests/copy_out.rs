//! Taking files out of a folder that a guest can write to.

use deckhand_files::{
    read::ReadError,
    tree::{CopiedOut, TreeError, TreeLimits, Why, copy_out},
};
use std::{
    ffi::OsStr,
    fs,
    os::unix::{
        fs::{FileExt, PermissionsExt, symlink},
        net::UnixListener,
    },
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering::Relaxed},
};

const LIMITS: TreeLimits = TreeLimits { entries: 4, depth: 2, file_bytes: 100, bytes: 150 };

fn place() -> (tempfile::TempDir, PathBuf, PathBuf) {
    let folder = tempfile::Builder::new().prefix("co").tempdir_in("/tmp").unwrap();
    let root = folder.path().canonicalize().unwrap();
    let (guest, host) = (root.join("guest"), root.join("host"));
    fs::create_dir(&guest).unwrap();
    fs::create_dir(&host).unwrap();
    fs::write(root.join("secret"), "secret").unwrap();
    (folder, guest, host)
}

fn copy(guest: &Path, host: &Path) -> Result<CopiedOut, TreeError> {
    copy_out(guest, host, OsStr::new("out"), LIMITS)
}

#[test]
fn files_come_out_whole_and_can_never_be_run() {
    let (_folder, guest, host) = place();
    fs::create_dir_all(guest.join("a/b")).unwrap();
    fs::write(guest.join("a/b/large"), [7; 100]).unwrap();
    fs::write(guest.join("run.sh"), "#!/bin/sh").unwrap();
    fs::set_permissions(guest.join("run.sh"), fs::Permissions::from_mode(0o4777)).unwrap();
    assert_eq!(copy(&guest, &host).unwrap(), CopiedOut { files: 2, bytes: 109 });
    assert_eq!((fs::read(host.join("out/a/b/large")).unwrap(), fs::read(host.join("out/run.sh")).unwrap()), (vec![7; 100], b"#!/bin/sh".to_vec()));
    let mode = |path: &str| fs::metadata(host.join(path)).unwrap().permissions().mode() & 0o7777;
    assert_eq!([mode("out"), mode("out/a"), mode("out/a/b"), mode("out/run.sh"), mode("out/a/b/large")], [0o700, 0o700, 0o700, 0o600, 0o600]);

    // a name that is taken stays what it is
    fs::write(guest.join("run.sh"), "new").unwrap();
    assert!(matches!(copy(&guest, &host), Err(TreeError { why: Why::Write(error), .. }) if error.kind() == std::io::ErrorKind::AlreadyExists));
    assert_eq!(fs::read(host.join("out/run.sh")).unwrap(), b"#!/bin/sh");
    for name in ["", ".", "..", "a/b", "../out"] {
        assert!(copy_out(&guest, &host, OsStr::new(name), LIMITS).is_err(), "{name}");
    }
    assert_eq!(fs::read_dir(&host).unwrap().count(), 1);
}

#[test]
fn links_special_files_and_too_much_refuse_all_of_it() {
    type Plant = fn(&Path);
    let cases: [(&str, Plant); 10] = [
        ("link", |guest| symlink(guest.join("../secret"), guest.join("z")).unwrap()),
        ("link", |guest| symlink(guest.join(".."), guest.join("z")).unwrap()),
        ("link", |guest| symlink("nowhere", guest.join("z")).unwrap()),
        ("hard link", |guest| fs::hard_link(guest.join("../secret"), guest.join("z")).unwrap()),
        ("special", |guest| assert!(std::process::Command::new("mkfifo").arg(guest.join("z")).status().unwrap().success())),
        ("special", |guest| drop(UnixListener::bind(guest.join("z")).unwrap())),
        ("too large", |guest| fs::write(guest.join("z"), [0; 101]).unwrap()),
        ("too large", |guest| (0..2).for_each(|n| fs::write(guest.join(format!("z{n}")), [0; 80]).unwrap())),
        ("too many", |guest| (0..4).for_each(|n| fs::write(guest.join(format!("z{n}")), "").unwrap())),
        ("too deep", |guest| fs::create_dir_all(guest.join("z/z/z")).unwrap()),
    ];
    for (what, plant) in cases {
        let (_folder, guest, host) = place();
        fs::write(guest.join("a"), "a").unwrap();
        copy(&guest, &host).unwrap();
        fs::remove_dir_all(host.join("out")).unwrap();
        plant(&guest);
        let error = copy(&guest, &host).unwrap_err();
        let is_right = match what {
            "link" => matches!(error.why, Why::Link),
            "hard link" => matches!(error.why, Why::Read(ReadError::HardLinked)),
            "special" => matches!(error.why, Why::Special),
            "too large" => matches!(error.why, Why::TooLarge),
            "too many" => matches!(error.why, Why::TooMany),
            _ => matches!(error.why, Why::TooDeep),
        };
        assert!(is_right && fs::read_dir(&host).unwrap().next().is_none(), "{what}: {error:?}");
    }
    // the folder itself, too
    let (_folder, guest, host) = place();
    symlink(&guest, guest.join("../alias")).unwrap();
    assert!(matches!(copy(&guest.join("../alias"), &host), Err(TreeError { why: Why::Link, .. })));
}

#[test]
fn a_file_that_changes_while_it_is_copied_is_not_taken() {
    let (_folder, guest, host) = place();
    fs::write(guest.join("a"), vec![0; 32 << 20]).unwrap();
    let limits = TreeLimits { file_bytes: 1 << 30, bytes: 1 << 30, ..LIMITS };
    let done = AtomicBool::new(false);
    std::thread::scope(|scope| {
        scope.spawn(|| {
            let file = fs::File::options().write(true).open(guest.join("a")).unwrap();
            while !done.load(Relaxed) {
                file.write_at(b"x", 0).unwrap();
            }
        });
        let is_seen = (0..50).any(|n| matches!(copy_out(&guest, &host, OsStr::new(&n.to_string()), limits), Err(TreeError { why: Why::Read(ReadError::Changed), .. })));
        done.store(true, Relaxed);
        assert!(is_seen);
    });
}
