//! Where the folders are: v1's rule for the data folder, and which core is meant.
#![cfg(unix)]

use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};

use deckhand_os::places::*;

/// A home with a short path: sockets are made in it.
fn home() -> (tempfile::TempDir, PathBuf) {
    let folder = tempfile::Builder::new().prefix("dh").tempdir_in("/tmp").unwrap();
    let home = folder.path().canonicalize().unwrap();
    fs::set_permissions(&home, fs::Permissions::from_mode(0o700)).unwrap(); // whatever this user's umask lets others do
    (folder, home)
}

#[test]
fn no_environment_leads_the_data_folder_elsewhere() {
    if let Some(told) = std::env::var_os("PLACES_CHILD") {
        println!("home={}", account().unwrap().home.display());
        assert_ne!(account().unwrap().home, PathBuf::from(told));
        return;
    }
    let Account { home: own, name, shell } = account().unwrap();
    assert!(own.is_absolute() && !name.is_empty() && shell.is_absolute());
    let mut child = std::process::Command::new(std::env::current_exe().unwrap());
    child.args(["--exact", "no_environment_leads_the_data_folder_elsewhere", "--nocapture"]);
    for name in ["HOME", "XDG_DATA_HOME", "XDG_STATE_HOME", "DECKHAND_DATA_DIR", "DECKHAND_RUNTIME_DIR", "PLACES_CHILD"] {
        child.env(name, "/tmp/not-the-home");
    }
    let said = child.output().unwrap();
    assert!(said.status.success());
    assert!(String::from_utf8(said.stdout).unwrap().contains(&format!("home={}\n", own.display())));
}

#[test]
fn the_data_folder_is_the_new_one_unless_only_the_old_one_is_there_or_in_use() {
    let (_guard, home) = home();
    let [new, old] = data_folders(&home);
    let place = if cfg!(target_os = "macos") { "Library/Application Support/Deckhand" } else { ".local/share/deckhand" };
    assert_eq!(new, home.join(place));
    assert_eq!(data_folder(&home), new, "nothing was ever installed");

    fs::create_dir_all(old.join("run")).unwrap();
    assert_eq!(data_folder(&home), old, "from before the rename");
    assert!(!new.exists(), "nothing is made by asking");
    fs::write(&new, "").unwrap();
    assert_eq!(data_folder(&home), old, "a file is no data folder");
    fs::remove_file(&new).unwrap();
    symlink(&old, &new).unwrap();
    assert_eq!(data_folder(&home), new, "a link of the user's own counts as what it leads to");
    fs::remove_file(&new).unwrap();

    fs::create_dir_all(new.join("run")).unwrap();
    assert_eq!(data_folder(&home), new, "both are there");
    for (name, counts) in [("holder-abcd1234.sock", true), ("core.sock", true), ("other.sock", false), ("holder-ABCD1234.sock", false)] {
        let socket = old.join("run").join(name);
        fs::write(&socket, "").unwrap();
        assert_eq!(data_folder(&home), new, "{name}: only a file");
        fs::remove_file(&socket).unwrap();
        let listener = UnixListener::bind(&socket).unwrap();
        assert_eq!(data_folder(&home), if counts { old.clone() } else { new.clone() }, "{name}: something listens");
        drop(listener);
        assert_eq!(data_folder(&home), new, "{name}: nobody listens any more");
        fs::remove_file(&socket).unwrap();
    }

    // v1 moved it, and left a link in the old place: that is the new one, whoever answers there
    let _answers = UnixListener::bind(new.join("run/holder-abcd1234.sock")).unwrap();
    fs::remove_dir_all(&old).unwrap();
    symlink(&new, &old).unwrap();
    assert_eq!(data_folder(&home), new);
    // a link to somewhere else isn't that
    let other = home.join("other");
    fs::create_dir_all(other.join("run")).unwrap();
    fs::remove_file(&old).unwrap();
    symlink(&other, &old).unwrap();
    assert_eq!(data_folder(&home), new);
    let _answers = UnixListener::bind(other.join("run/holder-abcd1234.sock")).unwrap();
    assert_eq!(data_folder(&home), old);
}

#[test]
fn the_runtime_folder_is_beside_the_data_or_where_linux_keeps_such_things() {
    let (_guard, home) = home();
    let default = data_folder(&home);
    let place = if cfg!(target_os = "linux") { home.join(".local/state/deckhand/run") } else { default.join("run") };
    assert_eq!(run_folder(&default, &home), place);
    assert_eq!(run_folder(Path::new("/elsewhere"), &home), Path::new("/elsewhere/run"));
}

#[test]
fn a_runtime_folder_is_made_private_and_never_changed() {
    let (_guard, home) = home();
    let run = home.join("deep/er/run");
    let mode = |path: &Path| fs::metadata(path).unwrap().mode() & 0o777;
    assert_eq!(prepare_run(&run).unwrap(), run.join("v2"));
    assert_eq!([mode(&run), mode(&run.join("v2"))], [0o700; 2]);
    assert_eq!(prepare_run(&run).unwrap(), run.join("v2"), "again");

    let set = |path: &Path, mode| fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    // v1's folder may let others look in. It is v1's, so it isn't changed
    set(&run, 0o755);
    prepare_run(&run).unwrap();
    assert_eq!(mode(&run), 0o755);
    set(&run, 0o775);
    assert!(prepare_run(&run).unwrap_err().contains("nobody else can change"));
    assert_eq!(mode(&run), 0o775);
    set(&run, 0o700);
    set(&run.join("v2"), 0o750);
    assert!(prepare_run(&run).unwrap_err().contains("nobody else can enter"));

    let link = home.join("link");
    fs::create_dir(home.join("empty")).unwrap();
    symlink(home.join("empty"), &link).unwrap();
    assert!(prepare_run(&link).unwrap_err().contains("no link"));
    assert_eq!(fs::read_dir(home.join("empty")).unwrap().count(), 0, "nothing is made behind a link");
    fs::write(home.join("file"), "").unwrap();
    assert!(prepare_run(&home.join("file")).unwrap_err().contains("folder of yours"));
    assert!(prepare_run(&home.join("file/run")).unwrap_err().contains("can't be made"));
    assert!(prepare_run(Path::new("/")).unwrap_err().contains("folder of yours") || rustix::process::geteuid().is_root());
}

/// Up to the last byte: whatever is let through here, a holder can listen in.
#[test]
fn a_path_that_no_socket_fits_in_is_refused_before_anything_is_made() {
    let (_guard, home) = home();
    let fits = |run: &Path| UnixListener::bind(run.join("v2/holder-0a1b2c3d.sock")).is_ok();
    let mut allowed = 0;
    for length in 40..100 {
        let run = home.join("x".repeat(length));
        match prepare_run(&run) {
            Ok(_) => {
                assert!(fits(&run), "{length}");
                allowed = length;
            }
            Err(why) => {
                assert!(why.contains("too long a path") && !run.exists(), "{why}");
                fs::create_dir_all(run.join("v2")).unwrap();
                assert!(!fits(&run), "{length}: it would have been possible");
            }
        }
    }
    assert!(allowed > 40, "some were allowed");
}

#[test]
fn holders_are_found_by_their_names() {
    let (_guard, home) = home();
    assert_eq!(holder_sockets(&home).unwrap(), <[PathBuf; 0]>::default());
    let place = prepare_run(&home).unwrap();
    let sockets = ["holder-11111111.sock", "holder-0a1b2c3d.sock", "core.sock", "holder-1.sock", "holder-0A1B2C4D.sock"].map(|name| UnixListener::bind(place.join(name)).unwrap());
    fs::write(place.join("holder-22222222.sock"), "").unwrap();
    symlink("holder-11111111.sock", place.join("holder-33333333.sock")).unwrap();
    drop(sockets); // a dead one's name stays
    assert_eq!(holder_sockets(&home).unwrap(), ["holder-0a1b2c3d.sock", "holder-11111111.sock"].map(|name| place.join(name)));
}

/// A link in the way up to the data folder is the user's; one below it would lead into v1's cores.
#[test]
fn the_cores_folder_is_a_real_one_below_whatever_the_data_folder_is() {
    let (_guard, home) = home();
    let mode = |path: &Path| fs::symlink_metadata(path).unwrap().mode() & 0o777;
    let data = home.join("some/where/data");
    let cores = Cores::of(&data);
    assert_eq!((cores.is_there(), data.exists()), (Ok(false), false), "nothing is made by asking");
    cores.make().unwrap();
    cores.make().unwrap();
    assert_eq!((cores.is_there(), mode(&data.join("v2")), mode(cores.folder())), (Ok(true), 0o700, 0o700));

    symlink(home.join("some"), home.join("link")).unwrap();
    symlink(&data, home.join("data link")).unwrap();
    for data in [home.join("link/where/data"), home.join("data link")] {
        assert_eq!((Cores::of(&data).is_there(), Cores::of(&data).make()), (Ok(true), Ok(())), "{data:?}");
    }
    let refused = |what: &str, sentence: &str| {
        for why in [cores.is_there().unwrap_err(), cores.make().unwrap_err()] {
            assert!(why.contains(sentence) && why.contains(data.to_str().unwrap()), "{what}: {why}");
        }
    };
    fs::set_permissions(cores.folder(), fs::Permissions::from_mode(0o770)).unwrap();
    refused("others can put a core there", "nobody else can change");
    for (path, to) in [(cores.folder().to_owned(), "../core"), (data.join("v2"), "."), (data.join("v2"), "gone")] {
        fs::create_dir_all(data.join("core")).unwrap();
        fs::rename(&path, home.join(format!("away {to}").replace('/', " "))).unwrap();
        symlink(to, &path).unwrap();
        refused(to, "no link");
        assert_eq!(fs::read_dir(data.join("core")).unwrap().count(), 0, "{to}: nothing is made behind a link");
        fs::remove_file(&path).unwrap();
        fs::create_dir_all(cores.folder()).unwrap();
    }
}

#[test]
fn use_previous_core_holds_until_another_version_is_current() {
    let (_guard, data) = home();
    let cores = Cores::of(&data);
    assert_eq!(cores.folder(), data.join("v2/core"));
    let install = |version: &str| {
        let program = cores.program(version, CORE);
        fs::create_dir_all(program.parent().unwrap()).unwrap();
        fs::write(program, "").unwrap();
    };
    let link = |which: Which, to: &str| {
        let _ = fs::remove_file(cores.folder().join(which.name()));
        symlink(to, cores.folder().join(which.name())).unwrap();
    };
    assert_eq!((cores.chosen(), cores.version(Which::Current)), (None, None));
    assert_eq!(cores.use_previous().unwrap_err(), "no core is installed");
    ["1.0-a", "2.0-b", "3.0-c"].into_iter().for_each(install);
    link(Which::Current, "2.0-b");
    assert_eq!(cores.chosen(), Some(Which::Current));
    assert!(cores.use_previous().unwrap_err().contains("before this one"));
    link(Which::Previous, "2.0-b");
    assert!(cores.use_previous().unwrap_err().contains("before this one"), "it is the same one");
    link(Which::Previous, "1.0-a");
    assert_eq!(cores.chosen(), Some(Which::Current), "nobody asked for it");

    cores.use_previous().unwrap();
    assert_eq!(cores.chosen(), Some(Which::Previous));
    fs::write(cores.use_previous_mark(), " 2.0-b\n").unwrap();
    assert_eq!(cores.chosen(), Some(Which::Previous));
    for cut_short in ["", "2.0", "2.0-bb"] {
        fs::write(cores.use_previous_mark(), cut_short).unwrap();
        assert_eq!(cores.chosen(), Some(Which::Current), "{cut_short:?} names no version that is current");
    }
    // nobody waits for a pipe to say something
    fs::remove_file(cores.use_previous_mark()).unwrap();
    rustix::fs::mknodat(rustix::fs::CWD, cores.use_previous_mark(), rustix::fs::FileType::Fifo, rustix::fs::Mode::RUSR | rustix::fs::Mode::WUSR, 0).unwrap();
    assert_eq!((cores.chosen(), cores.turned_away_from()), (Some(Which::Current), None));
    fs::remove_file(cores.use_previous_mark()).unwrap();
    cores.use_previous().unwrap();
    assert_eq!(cores.turned_away_from(), Some("2.0-b".into()));
    link(Which::Previous, "2.0-b");
    link(Which::Current, "3.0-c");
    assert_eq!(cores.chosen(), Some(Which::Current), "the user turned away from another one");

    // whatever isn't a version beside the link isn't one
    for elsewhere in ["/etc", "../core/1.0-a", "1.0-a/x", "..", "gone"] {
        link(Which::Current, elsewhere);
        assert_eq!(cores.chosen(), None, "{elsewhere}");
        assert_eq!(cores.version(Which::Current), (elsewhere == "gone").then(|| OsString::from("gone")), "{elsewhere}");
    }
}
