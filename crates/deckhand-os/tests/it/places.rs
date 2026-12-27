//! Where the folders are: v1's rule for the data folder, and which core is meant.
#![cfg(unix)]

use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};

use deckhand_os::places::*;

/// Where the data is.
fn data_folder(home: &Path) -> PathBuf {
    folders(home).unwrap().data
}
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
    child.args(["--exact", "places::no_environment_leads_the_data_folder_elsewhere", "--nocapture"]);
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
    let own = folders(&home).unwrap();
    let place = if cfg!(target_os = "linux") { home.join(".local/state/deckhand/run") } else { own.data.join("run") };
    assert_eq!(own.run, place);
}

/// Each of these can hide sessions that still run in the old folder.
#[test]
fn what_cant_be_looked_at_is_no_empty_folder() {
    let is_untold = |home: &Path, what: &Path| {
        let why = folders(home).unwrap_err();
        assert!(why.contains("nobody can tell") && why.contains(&format!("{}: ", what.display())), "{why}");
    };
    let (_guard, home) = home();
    let [new, old] = data_folders(&home);
    fs::create_dir_all(&new).unwrap();
    fs::create_dir_all(&old).unwrap();
    let run = old.join("run");
    symlink("run", &run).unwrap(); // (nobody can follow it, root neither)
    is_untold(&home, &run);
    fs::remove_file(&run).unwrap();
    fs::create_dir(&run).unwrap();
    let socket = run.join("core.sock");
    let _other_kind = std::os::unix::net::UnixDatagram::bind(&socket).unwrap();
    is_untold(&home, &socket);
    fs::remove_dir_all(&run).unwrap();
    for folder in [&new, &old] {
        fs::remove_dir(folder).unwrap();
        symlink(folder.file_name().unwrap(), folder).unwrap();
        is_untold(&home, folder);
        assert!(!has_two_data_folders(&home));
        fs::remove_file(folder).unwrap();
        fs::create_dir(folder).unwrap();
    }
    assert_eq!(folders(&home).unwrap().data, new);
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

#[test]
fn others_cant_enter_what_is_deckhands_own() {
    let (_guard, home) = home();
    let mode = |path: &Path| fs::metadata(path).unwrap().mode() & 0o777;
    let (data, v2) = (home.join("data"), home.join("data/v2"));
    assert!(close_to_others(&data).is_err(), "there is none");
    Cores::of(&data).make().unwrap();
    assert_eq!(close_to_others(&data), Ok(false));
    for open in [0o755, 0o701, 0o770] {
        fs::set_permissions(&v2, fs::Permissions::from_mode(open)).unwrap();
        fs::set_permissions(&data, fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!((close_to_others(&data), mode(&v2), close_to_others(&data)), (Ok(true), 0o700, Ok(false)));
        assert_eq!(mode(&data), 0o755, "that one is the user's business");
    }
    fs::rename(&v2, home.join("elsewhere")).unwrap();
    fs::set_permissions(home.join("elsewhere"), fs::Permissions::from_mode(0o755)).unwrap();
    symlink(home.join("elsewhere"), &v2).unwrap();
    assert!(close_to_others(&data).unwrap_err().contains("a folder of yours"));
    assert_eq!(mode(&home.join("elsewhere")), 0o755, "nothing is changed behind a link");
}

const ONE: &str = "1.0-00000000000a";
const TWO: &str = "2.0-beta-00000000000b";
const THREE: &str = "3.0-00000000000c";

const NAMES: [&str; 6] = ["current", "previous", "turned-away", "trial-0", "trial-1", "trial-2"];

/// Has these chosen: links in a folder of their own, and one that leads there.
fn choose(cores: &Cores, choice: &str, links: &[&str]) {
    let folder = cores.folder().join(choice);
    let _ = fs::remove_dir_all(&folder);
    fs::create_dir(&folder).unwrap();
    for (name, to) in NAMES.into_iter().zip(links).filter(|(_, to)| !to.is_empty()) {
        symlink(to, folder.join(name)).unwrap();
    }
    let _ = fs::remove_file(cores.folder().join("chosen"));
    symlink(choice, cores.folder().join("chosen")).unwrap();
}
const FIRST: &str = "choice-0123456789abcdef";

#[test]
fn a_link_leads_to_a_version_or_nobody_knows_where() {
    let (_guard, data) = home();
    let cores = Cores::of(&data);
    assert_eq!((cores.folder(), data_v2(&data)), (&*data.join("v2/core"), data.join("v2")));
    assert_eq!(cores.choice(), Ok(None), "nothing was ever installed");
    cores.make().unwrap();
    assert_eq!((cores.choice(), cores.has_previous()), (Ok(None), false));
    let to = |version: &str| format!("../{version}");
    let some = |version: &str| Some(version.to_owned());
    choose(&cores, FIRST, &[&to(ONE)]);
    assert_eq!(cores.choice(), Ok(Some(Choice { current: ONE.into(), previous: None, turned_away: None, trial: None })), "its folder can be gone");
    choose(&cores, FIRST, &[&to(ONE), &to(TWO), &to(TWO)]);
    let choice = Choice { current: ONE.into(), previous: some(TWO), turned_away: some(TWO), trial: None };
    assert_eq!(cores.choice(), Ok(Some(choice.clone())));
    assert_eq!((choice.on_trial(), choice.has_failed()), (None, None));
    choose(&cores, FIRST, &[&to(ONE), &to(ONE)]);
    assert_eq!(cores.choice(), Ok(Some(Choice { previous: None, turned_away: None, ..choice.clone() })), "nobody goes back to the same one");
    // how often the one that was chosen last was tried. Beside each what the links before it say, and what is read then
    let three = to(THREE);
    for (before, trials, read, on_trial, has_failed) in [
        (["", ""], ["", "", ""], None, None, None),
        (["", ""], [&three, "", ""], Some(0), Some(THREE), None),
        ([&to(TWO), &to(TWO)], ["", &three, ""], Some(1), Some(THREE), None),
        ([&to(TWO), ""], ["", "", &three], Some(2), None, Some(THREE)),
        (["", &three], ["", "", &three], Some(2), None, None),
        // what contradicts itself: the user turned away from it, two at once, the current one, the one before it
        (["", &three], [&three, "", ""], None, None, None),
        (["", ""], [&three, "", &three], None, None, None),
        (["", ""], ["", &three, &to(TWO)], None, None, None),
        (["", ""], [&to(ONE), "", ""], None, None, None),
        ([&to(TWO), ""], ["", "", &to(TWO)], None, None, None),
    ] {
        choose(&cores, FIRST, &[&to(ONE), before[0], before[1], trials[0], trials[1], trials[2]]);
        let now = cores.choice().unwrap().unwrap();
        now.check();
        assert_eq!((now.trial.as_ref().map(|trial| trial.tries), now.on_trial(), now.has_failed()), (read, on_trial, has_failed), "{before:?} {trials:?}");
        assert_eq!(&*now.current, ONE);
        // What each of them gives its place to. The one on trial stays, also with its last chance, when it looks as if it had failed
        let tried = read.map(|_| THREE);
        assert_eq!([ONE, TWO, THREE].map(|runs| now.is_tried(runs)), [false, false, tried.is_some() && before[1] != three], "{before:?} {trials:?}");
        let next = on_trial.unwrap_or(ONE);
        assert_eq!([ONE, TWO, THREE].map(|runs| now.comes_after(runs)), [on_trial, Some(next), (!now.is_tried(THREE)).then_some(next)], "{before:?} {trials:?}");
        let written = now.links()[3];
        assert!(read.is_none_or(|tries| written == (NAMES[3 + usize::from(tries)], Some(THREE))), "and it is written as it was read");
    }
    // systemd's unit goes the same way, through the links
    fs::create_dir_all(cores.program(ONE, "x").parent().unwrap()).unwrap();
    fs::write(cores.program(ONE, "x"), "one").unwrap();
    assert_eq!(fs::read_to_string(cores.program(CURRENT, "x")).unwrap(), "one");

    let absolute = cores.folder().join(ONE);
    let odd = [
        absolute.to_str().unwrap(),
        "/etc",
        ONE,
        "../../core/1.0-00000000000a",
        "../1.0-00000000000a/",
        "..",
        "../current",
        "../.x-00000000000a",
        "../1.0-00000000000A",
        "../-00000000000a",
        "../1.0-00000000000",
        "../1.0",
    ];
    for (n, name) in NAMES.into_iter().enumerate() {
        for elsewhere in odd {
            let mut links = [&to(ONE), &to(TWO), &to(TWO), "", "", ""];
            links[n] = elsewhere;
            choose(&cores, FIRST, &links);
            let path = cores.folder().join(FIRST).join(name);
            assert!(cores.choice().unwrap_err().contains(path.to_str().unwrap()) && !cores.has_previous(), "{elsewhere}");
        }
    }
    choose(&cores, FIRST, &["", &to(TWO)]);
    assert!(cores.choice().unwrap_err().contains("chosen/current leads to no version"));

    // the link to the choice, and what else can be there
    let chosen = cores.folder().join("chosen");
    let refused = |what: &str| assert!(cores.choice().unwrap_err().contains(chosen.to_str().unwrap()) && !cores.has_previous(), "{what}");
    for elsewhere in ["../core", ONE, "choice-0123456789abcde", "choice-0123456789abcdef/", ".", absolute.to_str().unwrap()] {
        fs::remove_file(&chosen).unwrap();
        symlink(elsewhere, &chosen).unwrap();
        refused(elsewhere);
    }
    fs::remove_file(&chosen).unwrap();
    symlink("choice-0123456789abcdee", &chosen).unwrap();
    refused("a choice that isn't there");
    fs::remove_file(&chosen).unwrap();
    fs::write(&chosen, ONE).unwrap();
    refused("a file");
    fs::remove_file(&chosen).unwrap();
    fs::create_dir(&chosen).unwrap();
    refused("a folder");
    fs::remove_dir(&chosen).unwrap();

    // whether the user can go back: from the one on trial to the current one, to one that has failed once more, else to the one before
    for version in [ONE, TWO] {
        let program = cores.program(version, CORE);
        fs::create_dir_all(program.parent().unwrap()).unwrap();
        fs::write(program, "").unwrap();
    }
    let (one, two) = (to(ONE), to(TWO));
    for (links, has) in [
        ([&two, &one, "", "", "", ""], true),
        ([&two, &three, "", "", "", ""], false),
        ([&one, "", "", &two, "", ""], true),
        ([&two, &three, "", "", &one, ""], true),
        ([&three, "", "", &one, "", ""], false),
        ([&one, "", "", "", "", &two], true),
        ([&one, &two, "", "", "", &three], false),
    ] {
        choose(&cores, FIRST, &links);
        assert_eq!(cores.has_previous(), has, "{links:?}");
    }

    // behind a link in a folder's place there is nothing to read
    let elsewhere = data.join("elsewhere");
    fs::rename(cores.folder(), &elsewhere).unwrap();
    symlink(&elsewhere, cores.folder()).unwrap();
    assert!(cores.choice().unwrap_err().contains("no link") && !cores.has_previous());
}

/// Whoever reads the three while they change gets the ones that belong together, and always gets some.
#[test]
fn a_choice_is_read_as_it_was_at_one_moment() {
    let (_guard, data) = home();
    let cores = Cores::of(&data);
    cores.make().unwrap();
    let all = [[ONE, TWO], [TWO, ONE]];
    let choice = |n: usize| cores.folder().join(format!("choice-{n:016x}"));
    for (n, versions) in all.iter().enumerate() {
        fs::create_dir(choice(n)).unwrap();
        for (name, version) in ["current", "previous"].into_iter().zip(versions) {
            symlink(format!("../{version}"), choice(n).join(name)).unwrap();
        }
    }
    // the next one, and at once nothing has the name any more that was followed until then. (It is the next but one then. The link
    // has a new name each time, as in `deckhand_files::programs::switch`: macOS 15 once said of one just renamed that it is there)
    let switch = |n: usize| {
        let next = cores.folder().join(format!("next-{n}"));
        symlink(choice(n).file_name().unwrap(), &next).unwrap();
        fs::rename(&next, cores.folder().join("chosen")).unwrap();
        if n > 0 {
            fs::rename(choice(n - 1), choice(n + 1)).unwrap();
        }
    };
    switch(0);
    std::thread::scope(|scope| {
        let switches = scope.spawn(|| (1..10_000).for_each(switch));
        let mut seen = [0; 2];
        while !switches.is_finished() {
            let choice = cores.choice().unwrap().expect("there is always one");
            let which = all.iter().position(|[current, previous]| choice.current == *current && choice.previous.as_deref() == Some(previous));
            seen[which.unwrap_or_else(|| panic!("never together: {choice:?}"))] += 1;
        }
        switches.join().unwrap();
        assert!(seen.iter().all(|count| *count > 0), "{seen:?}");
    });
}

#[test]
fn a_file_is_opened_only_if_nobody_else_can_have_put_it_there() {
    let (_folder, home) = home();
    let (own, shared) = (home.join("own"), home.join("shared"));
    for (folder, mode) in [(&own, 0o700), (&shared, 0o777)] {
        fs::create_dir(folder).unwrap();
        fs::write(folder.join("a.png"), "x").unwrap();
        fs::set_permissions(folder, fs::Permissions::from_mode(mode)).unwrap();
    }
    symlink(own.join("a.png"), own.join("link.png")).unwrap();
    symlink(&own, home.join("other name")).unwrap();
    rustix::fs::mkfifoat(rustix::fs::CWD, own.join("pipe.png"), rustix::fs::Mode::RUSR | rustix::fs::Mode::WUSR).unwrap();
    let _listener = UnixListener::bind(own.join("socket.png")).unwrap();
    let opens = |path: PathBuf| open_own(&path).map(|mut file| std::io::read_to_string(&mut file).unwrap());
    assert_eq!(opens(own.join("a.png")).as_deref(), Ok("x"));
    // (the folder may have another name: where that leads is looked at)
    assert_eq!(opens(home.join("other name/a.png")).as_deref(), Ok("x"));
    for bad in ["shared/a.png", "own/link.png", "own/pipe.png", "own/socket.png", "own/gone.png", "own/..", "gone/a.png", "own"] {
        let why = opens(home.join(bad)).unwrap_err();
        assert!(why.contains(home.to_str().unwrap()) && !why.ends_with('.'), "{bad}: {why}");
    }
    assert!(opens("a.png".into()).unwrap_err().contains("whole path"));
}
