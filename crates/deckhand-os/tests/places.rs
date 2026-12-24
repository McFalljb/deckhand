//! Where the folders are: v1's rule for the data folder, and which core is meant.
#![cfg(unix)]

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
    // whoever made it first may have given their group more
    fs::set_permissions(cores.folder(), fs::Permissions::from_mode(0o775)).unwrap();
    assert_eq!((cores.is_there(), cores.make(), mode(cores.folder())), (Ok(true), Ok(()), 0o775));
    for (path, to) in [(cores.folder().to_owned(), "../core"), (data.join("v2"), "."), (data.join("v2"), "gone")] {
        fs::create_dir_all(data.join("core")).unwrap();
        fs::rename(&path, home.join(format!("away {to}").replace('/', " "))).unwrap();
        symlink(to, &path).unwrap();
        for why in [cores.is_there().unwrap_err(), cores.make().unwrap_err()] {
            assert!(why.contains("a folder of yours, and no link") && why.contains(data.to_str().unwrap()), "{to}: {why}");
        }
        assert_eq!(fs::read_dir(data.join("core")).unwrap().count(), 0, "{to}: nothing is made behind a link");
        fs::remove_file(&path).unwrap();
        fs::create_dir_all(cores.folder()).unwrap();
    }
}

const ONE: &str = "1.0-00000000000a";
const TWO: &str = "2.0-beta-00000000000b";

#[test]
fn a_link_leads_to_a_version_beside_it_or_nobody_knows_where() {
    let (_guard, data) = home();
    let cores = Cores::of(&data);
    assert_eq!(cores.folder(), data.join("v2/core"));
    assert_eq!(Which::ALL.map(Which::name), ["current", "previous", "turned-away"]);
    for which in Which::ALL {
        assert_eq!(cores.version(which), Ok(None), "nothing was ever installed");
    }
    cores.make().unwrap();
    let link = |which: Which, to: &str| {
        let _ = fs::remove_file(cores.folder().join(which.name()));
        symlink(to, cores.folder().join(which.name())).unwrap();
    };
    for which in Which::ALL {
        let path = cores.folder().join(which.name());
        assert_eq!(cores.version(which), Ok(None));
        link(which, ONE);
        assert_eq!(cores.version(which), Ok(Some(ONE.into())), "its folder can be gone");
        let absolute = cores.folder().join(ONE);
        let odd = [
            absolute.to_str().unwrap(),
            "/etc",
            "../core/1.0-00000000000a",
            "1.0-00000000000a/",
            "..",
            "current",
            "notes",
            ".x-00000000000a",
            "1.0-00000000000A",
            "-00000000000a",
            "1.0-00000000000",
            "1.0",
        ];
        for elsewhere in odd {
            link(which, elsewhere);
            assert!(cores.version(which).unwrap_err().contains(path.to_str().unwrap()), "{elsewhere}");
        }
        fs::remove_file(&path).unwrap();
        fs::write(&path, ONE).unwrap();
        assert!(cores.version(which).is_err(), "a file");
        fs::remove_file(&path).unwrap();
        fs::create_dir(&path).unwrap();
        assert!(cores.version(which).is_err(), "a folder");
        fs::remove_dir(&path).unwrap();
    }

    // whether there is one to go back to
    assert!(!cores.has_previous());
    for version in [ONE, TWO] {
        let program = cores.program(version, CORE);
        fs::create_dir_all(program.parent().unwrap()).unwrap();
        fs::write(program, "").unwrap();
    }
    for (current, previous, has) in [(TWO, ONE, true), (ONE, ONE, false), (TWO, "3.0-00000000000c", false), (TWO, "/etc", false), ("/etc", ONE, false)] {
        link(Which::Current, current);
        link(Which::Previous, previous);
        assert_eq!(cores.has_previous(), has, "{current} {previous}");
    }

    // behind a link in a folder's place there is nothing to read
    let elsewhere = data.join("elsewhere");
    fs::rename(cores.folder(), &elsewhere).unwrap();
    symlink(&elsewhere, cores.folder()).unwrap();
    assert!(Which::ALL.iter().all(|which| cores.version(*which).unwrap_err().contains("no link")) && !cores.has_previous());
}
