//! Installing: what is there afterwards, whatever went wrong.

use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use deckhand_os::lock;
use deckhand_os::places::{self, CHANCES, Cores};
use deckhand_serve::versions::{Users, VERSION, check, remove_unused};
use rustix::process::{Resource, Rlimit, getrlimit, setrlimit};

use crate::rig::{Rig, holder, names, package, picture};

pub const TESTS: &[(&str, fn())] = &[
    ("the_program_says_what_it_is_and_how_it_is_asked", the_program_says_what_it_is_and_how_it_is_asked),
    ("an_install_is_whole_and_the_current_one", an_install_is_whole_and_the_current_one),
    ("the_core_before_the_current_one_is_kept_and_can_be_chosen", the_core_before_the_current_one_is_kept_and_can_be_chosen),
    ("a_choice_that_was_damaged_is_over", a_choice_that_was_damaged_is_over),
    ("a_version_that_was_changed_is_made_whole_again", a_version_that_was_changed_is_made_whole_again),
    ("what_is_not_whole_is_refused_and_named", what_is_not_whole_is_refused_and_named),
    #[cfg(target_os = "macos")]
    ("a_mark_of_quarantine_stays_behind", a_mark_of_quarantine_stays_behind),
    ("whoever_has_two_data_folders_is_told_which_one_is_used", whoever_has_two_data_folders_is_told_which_one_is_used),
    ("an_odd_umask_is_in_nobodys_way", an_odd_umask_is_in_nobodys_way),
    ("installs_at_once_end_as_one_after_the_other", installs_at_once_end_as_one_after_the_other),
    #[cfg(target_os = "macos")]
    ("an_install_that_is_killed_leaves_the_old_state_or_the_new_one", an_install_that_is_killed_leaves_the_old_state_or_the_new_one),
    ("a_disk_that_takes_no_more_leaves_what_was_there", a_disk_that_takes_no_more_leaves_what_was_there),
    ("an_old_version_goes_only_when_nobody_uses_it", an_old_version_goes_only_when_nobody_uses_it),
    ("no_link_leads_into_the_first_versions_folder", no_link_leads_into_the_first_versions_folder),
    #[cfg(target_os = "linux")]
    ("whoever_waited_looks_again_where_they_are", whoever_waited_looks_again_where_they_are),
];

/// A package whose programs do nothing: enough for whoever only installs.
pub fn small(rig: &Rig, mark: &str) -> PathBuf {
    let nothing = Path::new("/usr/bin/true");
    package(&rig.root.path().join(format!("small {mark}")), mark, nothing, nothing)
}

/// An install of that package by another process.
pub fn copy(rig: &Rig, package: &Path) -> Command {
    let mut command = rig.command(&std::env::current_exe().unwrap(), &["copy"]);
    command.arg("--from").arg(package);
    command
}
pub fn said(done: Output) -> Result<String, String> {
    let text = |bytes| String::from_utf8(bytes).unwrap().trim_end().to_owned();
    if done.status.success() { Ok(text(done.stdout)) } else { Err(text(done.stderr)) }
}
pub fn put(rig: &Rig, package: &Path) -> Result<String, String> {
    said(copy(rig, package).output().unwrap())
}
/// Also what a person is told.
fn put_and_notes(rig: &Rig, package: &Path) -> (String, String) {
    let done = copy(rig, package).output().unwrap();
    let notes = String::from_utf8(done.stderr.clone()).unwrap();
    (said(done).unwrap(), notes)
}

/// The real program, with what touches nothing.
fn the_program_says_what_it_is_and_how_it_is_asked() {
    let ask = |words: &[&str]| Command::new(env!("CARGO_BIN_EXE_deckhand-core-serve")).args(words).output().unwrap();
    let done = ask(&["check"]);
    assert!(done.status.success() && done.stderr.is_empty(), "{done:?}");
    let about: serde_json::Value = serde_json::from_slice(&done.stdout).unwrap();
    assert_eq!(about["version"], VERSION);
    assert!(about["holder_wire"]["oldest"].as_u64().unwrap() <= about["holder_wire"]["newest"].as_u64().unwrap());
    assert!(about["target"].is_string() && about["protocol"]["speaks"].is_u64(), "{about}");
    assert!(about["sqlite"]["options"].as_array().is_some_and(|options| !options.is_empty()), "{about}");
    for wrong in [&[][..], &["serve"], &["connect"], &["check", "x"], &["install", "--data", "here"]] {
        let done = ask(wrong);
        assert_eq!((done.status.code(), done.stdout.len()), (Some(2), 0), "{wrong:?}");
        assert!(String::from_utf8(done.stderr).unwrap().starts_with("usage: deckhand-core-serve install"));
    }
    if cfg!(target_os = "macos") {
        assert!(said(ask(&["linger"])).unwrap_err().contains("only Linux"));
    }
}

fn an_install_is_whole_and_the_current_one() {
    let rig = Rig::new();
    let from = rig.package("one");
    let version = rig.install(&from);
    assert!(version.starts_with(&format!("{VERSION}-")), "{version}");
    assert_eq!((rig.links(), rig.versions()), ([Some(version.clone()), None, None], vec![version.clone()]));
    let all = names(rig.cores().folder());
    assert!(all.len() == 3 && all.contains(&version) && all.contains(&"chosen".to_owned()) && all.iter().any(|name| places::is_choice(name.as_ref())), "{all:?}");
    check(&rig.cores(), &version).unwrap();

    // every file of the package, and only its owner can use it
    let (package, there) = (rig.root.path().join("package one"), rig.cores().folder().join(&version));
    let paths = |folder: &Path| picture(folder).into_keys().map(|path| path.strip_prefix(folder).unwrap().to_owned()).collect::<Vec<_>>();
    assert_eq!(paths(&there), paths(&package));
    for path in paths(&there) {
        let (new, old) = (there.join(&path), package.join(&path));
        let mode = new.metadata().unwrap().mode() & 0o7777;
        if new.is_dir() {
            assert_eq!(mode, 0o700, "{path:?}");
            continue;
        }
        assert_eq!(fs::read(&new).unwrap(), fs::read(&old).unwrap(), "{path:?}");
        assert_eq!(mode, if old.metadata().unwrap().mode() & 0o100 != 0 { 0o500 } else { 0o400 }, "{path:?}");
    }
    // the installed one is a core like any other, and is there already
    let again = rig.ask(&rig.cores().program(&version, places::CORE), &["install"]);
    assert_eq!(said(again).unwrap(), rig.cores().program(&version, places::CORE).to_str().unwrap());
    assert_eq!((rig.links(), rig.versions()), ([Some(version.clone()), None, None], vec![version]));
}

fn the_core_before_the_current_one_is_kept_and_can_be_chosen() {
    let rig = Rig::new();
    let some = |versions: [&str; 3]| versions.map(|version| Some(version.to_owned()).filter(|version| !version.is_empty()));
    let on_trial = |version: &str, tries| Some((version.to_owned(), tries));
    assert!(rig.use_previous().unwrap_err().contains("no core is installed"));
    let packages = ["one", "two", "three"].map(|mark| small(&rig, mark));
    let one = &put(&rig, &packages[0]).unwrap();
    assert!(rig.use_previous().unwrap_err().contains(&format!("no other core than {one}")));
    let two = &put(&rig, &packages[1]).unwrap();
    assert_eq!((rig.links(), rig.trial()), (some([one, "", ""]), on_trial(two, 0)), "it has worked first of all");
    assert_eq!(&put(&rig, &packages[1]).unwrap(), two); // (it takes away the links that nobody follows any more)
    let before = picture(rig.cores().folder());
    assert_eq!(&put(&rig, &packages[1]).unwrap(), two);
    assert_eq!(picture(rig.cores().folder()), before, "the same one again changes nothing at all");
    rig.works();
    assert_eq!(rig.links(), some([two, one, ""]));

    // Two windows whose user asks for the way back: they saw version two, and that is what they leave, once
    let from = |version: &str| rig.use_previous_from(&["--from", version]);
    assert_eq!(&from(two).unwrap(), one);
    assert_eq!(rig.links(), some([one, two, two]));
    let why = from(two).unwrap_err();
    assert!(why.contains(&format!("something else was chosen meanwhile: version {one} is the current one")) && rig.links() == some([one, two, two]), "{why}");
    // Deckhand installs its own core at every start, also while that is chosen
    for n in [1, 0, 1] {
        put(&rig, &packages[n]).unwrap();
        assert_eq!((rig.links(), rig.trial()), (some([one, two, two]), None), "{n}");
    }
    let before = picture(rig.cores().folder());
    let (version, note) = put_and_notes(&rig, &packages[1]);
    assert!(&version == two && note.contains(&format!("{one} stays the current one, since {two} is the one that you turned away from")), "{note}");
    assert_eq!(picture(rig.cores().folder()), before, "the user has decided");
    fs::remove_dir_all(rig.cores().folder().join(two)).unwrap();
    put(&rig, &packages[1]).unwrap();
    assert_eq!(rig.links(), some([one, two, two]));
    check(&rig.cores(), two).unwrap();
    assert_eq!(&rig.use_previous().unwrap(), two);
    assert_eq!((rig.links(), rig.trial()), (some([two, one, one]), None), "and back, without a trial: it has worked here");

    let three = &put(&rig, &packages[2]).unwrap();
    assert_eq!((rig.links(), rig.trial()), (some([two, one, one]), on_trial(three, 0)));
    assert_eq!(&rig.use_previous().unwrap(), two, "whoever leaves one on trial stays with what they have");
    let left = (some([two, one, three]), on_trial(three, CHANCES));
    assert_eq!((rig.links(), rig.trial()), left);
    put(&rig, &packages[2]).unwrap();
    assert_eq!((rig.links(), rig.trial()), left);
    assert_eq!(&rig.use_previous().unwrap(), three, "it is tried again");
    assert_eq!((rig.links(), rig.trial()), (some([two, one, ""]), on_trial(three, 0)));
    let four = &put(&rig, &small(&rig, "four")).unwrap();
    assert_eq!((rig.links(), rig.trial()), (some([two, one, ""]), on_trial(four, 0)), "nobody goes back to one that was never seen to work");
    rig.works();
    assert_eq!(rig.links(), some([four, two, ""]));
    assert_eq!(rig.versions().len(), 4, "an install removes nothing");

    // one that isn't whole is nothing to go back to
    damage(&rig, two);
    rig.use_previous().unwrap_err(); // (it takes away the links that nobody follows any more)
    let before = picture(rig.cores().folder());
    let why = rig.use_previous().unwrap_err();
    assert!(why.contains(two.as_str()) && why.contains("was changed") && why.contains(&format!("{four} stays")), "{why}");
    assert_eq!(picture(rig.cores().folder()), before);
}

/// Else installing Deckhand again would never help, though that is what a person is told to do. If there is another one that has
/// worked here, that one is the current one until the new one has.
fn a_choice_that_was_damaged_is_over() {
    for damaged in [true, false] {
        let rig = Rig::new();
        let packages = ["one", "two", "three"].map(|mark| small(&rig, mark));
        let breaks = |version: &str| if damaged { damage(&rig, version) } else { fs::remove_dir_all(rig.cores().folder().join(version)).unwrap() };
        let one = put(&rig, &packages[0]).unwrap();
        let two = put(&rig, &packages[1]).unwrap();
        rig.works();
        breaks(&two);
        let (three, note) = put_and_notes(&rig, &packages[2]);
        assert!(note.contains(&format!("{one} is the current one now, since {two} was damaged")), "{note}");
        assert_eq!((rig.links(), rig.trial()), ([Some(one.clone()), None, None], Some((three.clone(), 0))));
        breaks(&one);
        let (version, note) = put_and_notes(&rig, &packages[2]);
        assert!(version == three && note.contains(&format!("{three} is the current one now, since {one} was damaged")), "{note}");
        assert_eq!((rig.links(), rig.trial()), ([Some(three.clone()), None, None], None));
        assert!(!rig.cores().has_previous() && rig.use_previous().unwrap_err().contains(&format!("no other core than {three}")));
    }
}

/// Another text in a file that no program is.
pub fn damage(rig: &Rig, version: &str) {
    let mark = picture(&rig.cores().folder().join(version)).into_keys().find(|path| path.ends_with("copilot/mark")).unwrap();
    fs::remove_file(&mark).and_then(|()| fs::write(&mark, "somebody else's")).unwrap();
}

fn a_version_that_was_changed_is_made_whole_again() {
    let rig = Rig::new();
    let package = small(&rig, "one");
    let version = put(&rig, &package).unwrap();
    let there = rig.cores().folder().join(&version);
    let whole = picture(&there).into_keys().collect::<Vec<_>>();
    let program = rig.cores().program(&version, "deckhand");
    let mark = whole.iter().find(|path| path.ends_with("copilot/mark")).unwrap();
    let plant: [(&str, &dyn Fn()); 6] = [
        ("another text", &|| fs::remove_file(mark).and_then(|()| fs::write(mark, "onE")).unwrap()),
        ("one more file", &|| fs::write(mark.with_file_name("more"), "").unwrap()),
        ("one file less", &|| fs::remove_file(mark).unwrap()),
        ("it can't be run any more", &|| fs::set_permissions(&program, PermissionsExt::from_mode(0o400)).unwrap()),
        ("a link in a file's place", &|| fs::remove_file(&program).and_then(|()| symlink("/usr/bin/true", &program)).unwrap()),
        ("nothing in it", &|| fs::remove_dir_all(&there).and_then(|()| fs::create_dir(&there)).unwrap()),
    ];
    for (what, plant) in plant {
        plant();
        let why = check(&rig.cores(), &version).unwrap_err();
        assert!(why.contains(rig.root.path().to_str().unwrap()), "{what}: {why}");
        assert_eq!(put(&rig, &package).unwrap(), version, "{what}");
        check(&rig.cores(), &version).unwrap();
        assert_eq!(picture(&there).into_keys().collect::<Vec<_>>(), whole, "{what}");
        assert_eq!((rig.links(), rig.versions()), ([Some(version.clone()), None, None], vec![version.clone()]), "{what}");
    }
}

fn what_is_not_whole_is_refused_and_named() {
    let rig = Rig::new();
    let version = put(&rig, &small(&rig, "one")).unwrap();
    let before = picture(rig.cores().folder());
    let refused = |name: &str, what: &str, sentence: &str, plant: &dyn Fn(&Path)| {
        let package = small(&rig, &format!("{name} {what}"));
        plant(package.parent().unwrap());
        let why = put(&rig, &package).unwrap_err();
        assert!(why.contains(name) && why.contains(sentence), "{name} {what}: {why}");
        assert_eq!(picture(rig.cores().folder()), before, "{name} {what}");
    };
    let sentence = "Get Deckhand again";
    for name in [places::CORE, places::HOLDER, "deckhand", "deckhand-plugin-host"] {
        refused(name, "is missing", sentence, &|programs| fs::remove_file(programs.join(name)).unwrap());
        refused(name, "can't be run", sentence, &|programs| fs::set_permissions(programs.join(name), PermissionsExt::from_mode(0o644)).unwrap());
        refused(name, "is empty", sentence, &|programs| drop(fs::File::create(programs.join(name)).unwrap()));
    }
    let resources = |programs: &Path| if cfg!(target_os = "macos") { programs.with_file_name("Resources/integrations") } else { programs.to_owned() };
    for name in ["pi", "claude-code", "copilot"] {
        refused(name, "is missing", sentence, &|programs| fs::remove_dir_all(resources(programs).join(name)).unwrap());
        refused(name, "has nothing in it", sentence, &|programs| {
            fs::remove_dir_all(resources(programs).join(name)).and_then(|()| fs::create_dir_all(resources(programs).join(name).join("empty"))).unwrap()
        });
    }
    if cfg!(target_os = "macos") {
        // whatever is in the bundle and not as it was signed
        for name in ["copilot/mark", "pi/lib/mark"] {
            refused("Deckhand Core.app", &name.replace('/', " "), "isn't signed as this Deckhand is", &|programs| fs::write(resources(programs).join(name), "changed").unwrap());
        }
        let elsewhere = rig.root.path().join("no bundle");
        fs::create_dir(&elsewhere).unwrap();
        let from = small(&rig, "x");
        for name in [places::CORE, places::HOLDER, "deckhand", "deckhand-plugin-host"] {
            fs::copy(from.with_file_name(name), elsewhere.join(name)).unwrap();
        }
        assert!(put(&rig, &elsewhere.join(places::CORE)).unwrap_err().contains("isn't in a Deckhand Core.app"));
    } else {
        refused("linked", "is a link", "", &|programs| symlink("/etc", programs.join("copilot/linked")).unwrap());
    }
    assert_eq!((rig.links(), rig.versions()), ([Some(version.clone()), None, None], vec![version]));
}

/// macOS notes at whatever was downloaded that somebody has to be asked before it runs. Nobody can be asked for a holder, so the
/// copy, which was looked at, doesn't have that.
#[cfg(target_os = "macos")]
fn a_mark_of_quarantine_stays_behind() {
    let rig = Rig::new();
    let package = rig.package("one");
    let bundle = package.ancestors().nth(3).unwrap();
    let marked = |folder: &Path| {
        let said = Command::new("/usr/bin/xattr").args(["-r", "-l"]).arg(folder).output().unwrap();
        String::from_utf8(said.stdout).unwrap().lines().filter(|line| line.contains("com.apple.quarantine")).count()
    };
    for path in [package.clone(), bundle.join("Contents/Resources/integrations/copilot/mark"), bundle.into()] {
        assert!(Command::new("/usr/bin/xattr").args(["-w", "com.apple.quarantine", "0081;00000000;Test;"]).arg(path).status().unwrap().success());
    }
    assert_eq!(marked(bundle), 3);
    let version = put(&rig, &package).unwrap();
    assert_eq!(marked(&rig.cores().folder().join(&version)), 0);
    // and both run: this program and the real holder. (A program of macOS's own that was signed again needn't: its code is of a
    // kind that macOS may keep for itself)
    let [core, holder] = [places::CORE, places::HOLDER].map(|name| rig.cores().program(&version, name));
    for done in [rig.ask(&core, &["check"]), Command::new(holder).args(["check", "core"]).arg(core).output().unwrap()] {
        assert!(done.status.success(), "{version}: {done:?}");
    }
}

/// The old one is used for as long as something of Deckhand's runs in it, and nobody would guess that. Nor that what is in it
/// isn't used any more, later.
fn whoever_has_two_data_folders_is_told_which_one_is_used() {
    let rig = Rig::with(|root| (places::data_folders(&root.join("home"))[1].clone(), root.join("run")));
    let [new, old] = places::data_folders(&rig.home);
    assert_eq!(rig.data, old);
    let package = small(&rig, "one");
    let notes = |of: &Rig| String::from_utf8(copy(of, &package).output().unwrap().stderr).unwrap();
    assert!(!notes(&rig).contains("are there"), "there is one");
    fs::create_dir_all(&new).unwrap();
    fs::create_dir(old.join("run")).unwrap();
    let _runs = std::os::unix::net::UnixListener::bind(old.join("run/core.sock")).unwrap();
    let said = notes(&rig);
    assert!(said.contains(&format!("{} and {} are there. The first one is used, since something of Deckhand's still runs in it", old.display(), new.display())), "{said}");

    let rig = Rig::at_home();
    let [new, old] = places::data_folders(&rig.home);
    assert!(rig.data == new && !notes(&rig).contains("are there"));
    fs::create_dir_all(old.join("run")).unwrap();
    let said = notes(&rig);
    assert!(said.contains(&format!("{} and {} are there. The first one is used, since nothing of Deckhand's runs in the other one", new.display(), old.display())), "{said}");
    // the old name, as whoever renamed it has left it
    fs::remove_dir_all(&old).unwrap();
    symlink(&new, &old).unwrap();
    assert!(!notes(&rig).contains("are there"));
}

/// Whatever whoever starts it takes away from new files. Then the copy couldn't be used, and what was left of it not even be
/// removed.
fn an_odd_umask_is_in_nobodys_way() {
    let rig = Rig::new();
    let with_umask = |mask: &str, package: &Path| {
        let mut odd = Command::new("/bin/sh");
        odd.args(["-c", "umask \"$0\"; exec \"$@\"", mask]).arg(std::env::current_exe().unwrap()).args(["copy", "--data"]).arg(&rig.data).arg("--from").arg(package);
        said(odd.output().unwrap())
    };
    let modes = |version: &str| {
        picture(&rig.cores().folder().join(version)).into_iter().map(|(path, said)| (path.file_name().unwrap().to_owned(), said.split(' ').next().unwrap().to_owned())).collect::<Vec<_>>()
    };
    let packages = ["one", "two", "three"].map(|mark| small(&rig, mark));
    let one = with_umask("777", &packages[0]).unwrap();
    // what one left that was killed
    let left = rig.cores().folder().join(".tmp-0123456789abcdef");
    fs::create_dir_all(left.join("inner")).unwrap();
    fs::write(left.join("inner/file"), "").unwrap();
    for folder in [left.join("inner"), left.clone()] {
        fs::set_permissions(folder, PermissionsExt::from_mode(0o0)).unwrap();
    }
    let two = with_umask("277", &packages[1]).unwrap();
    let three = put(&rig, &packages[2]).unwrap();
    let mut all = vec![one, two, three.clone()];
    all.sort();
    assert_eq!(rig.versions(), all);
    for version in &all {
        check(&rig.cores(), version).unwrap();
        assert_eq!(modes(version), modes(&three));
    }
}

fn installs_at_once_end_as_one_after_the_other() {
    let rig = Rig::new();
    let packages = ["one", "two"].map(|mark| small(&rig, mark));
    // (each install that changes something has the disk write all it has, and on macOS that is felt by everybody)
    for round in 0..if cfg!(target_os = "macos") { 1 } else { 4 } {
        let all: Vec<_> = (0..8).map(|n| copy(&rig, &packages[n % 2]).stdout(std::process::Stdio::piped()).spawn().unwrap()).collect();
        let versions: Vec<_> = all.into_iter().map(|one| said(one.wait_with_output().unwrap()).unwrap()).collect();
        let ([Some(current), None, None], Some((other, 0))) = (rig.links(), rig.trial()) else { panic!("round {round}: {:?} {:?}", rig.links(), rig.trial()) };
        assert!(current != other && versions.contains(&current) && versions.contains(&other), "round {round}: {versions:?} {current} {other}");
        assert_eq!(rig.versions().len(), 2, "round {round}: {:?}", rig.versions());
        [current, other].iter().for_each(|version| check(&rig.cores(), version).unwrap());
    }
}

/// On Linux each step is tried (`steps.rs`). macOS lets nobody do that, so here it is killed at some moment. A few times only,
/// for the drive's sake; on a RAM disk it can be run as often as one likes.
#[cfg(target_os = "macos")]
fn an_install_that_is_killed_leaves_the_old_state_or_the_new_one() {
    let rig = Rig::new();
    let begin = std::time::Instant::now();
    put(&rig, &small(&rig, "one")).unwrap();
    let whole = begin.elapsed();
    for round in 0..3 {
        rig.works();
        let (old, package) = (rig.links(), small(&rig, &round.to_string()));
        let mut install = copy(&rig, &package).stdout(std::process::Stdio::null()).spawn().unwrap();
        let mut random = [0u8];
        // SAFETY: it is writable for its length.
        assert_eq!(unsafe { libc::getentropy(random.as_mut_ptr().cast(), 1) }, 0);
        std::thread::sleep(whole * u32::from(random[0]) / 256);
        let _ = install.kill();
        install.wait().unwrap();

        let (links, trial) = (rig.links(), rig.trial());
        links.iter().flatten().chain(trial.iter().map(|(version, _)| version)).for_each(|version| check(&rig.cores(), version).unwrap());
        let new = Some((put(&rig, &package).unwrap(), 0));
        assert!(links == old && (trial.is_none() || trial == new), "{old:?} {links:?} {trial:?} {new:?}");
        println!("killed after {}/256: {}", random[0], if trial.is_none() { "nothing is on trial" } else { "the new one is on trial" });
        assert_eq!((rig.links(), rig.trial(), rig.versions().len()), (old, new, round + 2));
    }
}

fn a_disk_that_takes_no_more_leaves_what_was_there() {
    let rig = Rig::new();
    let version = put(&rig, &small(&rig, "one")).unwrap();
    let (two, before) = (small(&rig, "two"), picture(rig.cores().folder()));
    let is = getrlimit(Resource::Fsize);
    // SAFETY: ignoring a signal needs no code of ours. The limit is an error then, as a full disk is.
    unsafe { libc::signal(libc::SIGXFSZ, libc::SIG_IGN) };
    setrlimit(Resource::Fsize, Rlimit { current: Some(4096), ..is }).unwrap();
    let command = copy(&rig, &two).output();
    setrlimit(Resource::Fsize, is).unwrap();
    let why = said(command.unwrap()).unwrap_err();
    assert!(why.contains("can't be copied to") && why.contains("large"), "{why}");
    assert_eq!(picture(rig.cores().folder()), before);
    let two = put(&rig, &two).unwrap();
    assert_eq!((rig.links(), rig.trial()), ([Some(version), None, None], Some((two, 0))));
}

/// Versions one to four: the fourth is current, the third the one before. A holder runs from the first, and a child names the
/// second.
fn an_old_version_goes_only_when_nobody_uses_it() {
    let rig = Rig::new();
    let versions = [1, 2, 3, 4].map(|n| {
        let folder = rig.root.path().join(format!("version {n}"));
        let version = put(&rig, &package(&folder, &n.to_string(), Path::new("/usr/bin/true"), &holder())).unwrap();
        rig.works();
        version
    });
    fs::create_dir(rig.cores().folder().join("notes")).unwrap();
    fs::write(rig.cores().folder().join("0.0.1-0123456789ab"), "a file").unwrap();
    let elsewhere = rig.root.path().join("elsewhere");
    fs::create_dir(&elsewhere).unwrap();
    symlink(&elsewhere, rig.cores().folder().join("0.0.2-0123456789ab")).unwrap();
    let all = rig.versions();
    let removed = |processes: &[_], children: &[Option<&str>]| remove_unused(&rig.data, &Users { processes, children }).unwrap();

    let run = rig.root.path().join("run");
    fs::create_dir(&run).unwrap();
    fs::set_permissions(&run, PermissionsExt::from_mode(0o700)).unwrap();
    // by another name of the same folder, as after the data folder was moved: it is that version all the same
    let old_name = rig.root.path().join("old name");
    symlink(&rig.data, &old_name).unwrap();
    let mut runs = Command::new(Cores::of(&old_name).program(&versions[0], places::HOLDER)).args(["hold", "--run"]).arg(&run).arg("--data").arg(&rig.data).spawn().unwrap();
    let process = rustix::process::Pid::from_child(&runs);
    rig.wait_until("it is that program", || deckhand_os::process::program(process).is_some() && !names(&run.join("v2")).is_empty());

    assert_eq!(removed(&[process], &[None]), <[String; 0]>::default(), "nobody knows which version that child has");
    let lock = lock::be_the_one(rig.cores().folder()).unwrap().unwrap();
    assert_eq!(removed(&[process], &[]), <[String; 0]>::default(), "an install is at work");
    drop(lock);
    let this_test = rustix::process::getpid();
    assert_eq!(removed(&[process, this_test], &[]), <[String; 0]>::default(), "nobody knows which version that process has");
    assert_eq!(rig.versions(), all);

    assert_eq!(removed(&[process], &[Some(&versions[1]), Some(&versions[3])]), <[String; 0]>::default(), "each is in use");
    assert_eq!(removed(&[process], &[Some(&versions[3])]), versions[1..2]);
    assert!(runs.try_wait().unwrap().is_none());
    runs.kill().unwrap();
    runs.wait().unwrap();
    assert_eq!(removed(&[], &[]), versions[..1]);
    assert_eq!(removed(&[], &[]), <[String; 0]>::default());
    let mut left = vec!["0.0.1-0123456789ab", "0.0.2-0123456789ab", "notes", &versions[2], &versions[3]];
    left.sort_unstable();
    assert_eq!(rig.versions(), left);
    assert!(elsewhere.is_dir());

    // Each of the links keeps what it leads to. If one can't be read, or nothing is chosen, nobody knows what is meant
    let folder = rig.cores().folder().to_owned();
    let [three, four] = [2, 3].map(|n| format!("../{}", versions[n]));
    let choose = |links: [&str; 4]| {
        fs::remove_dir_all(folder.join("choice-0123456789abcdef")).unwrap_or_default();
        fs::create_dir(folder.join("choice-0123456789abcdef")).unwrap();
        for (name, to) in ["current", "previous", "turned-away", "trial-1"].into_iter().zip(links).filter(|(_, to)| !to.is_empty()) {
            symlink(to, folder.join("choice-0123456789abcdef").join(name)).unwrap();
        }
        fs::remove_file(folder.join("chosen")).unwrap_or_default();
        symlink("choice-0123456789abcdef", folder.join("chosen")).unwrap();
    };
    for n in 0..4 {
        let links = |to| std::array::from_fn(|at| if at == n { to } else { four.as_str() });
        choose(links(&three));
        assert_eq!(removed(&[], &[]), <[String; 0]>::default());
        choose(links("/etc"));
        let why = remove_unused(&rig.data, &Users { processes: &[], children: &[] }).unwrap_err();
        assert!(why.contains("isn't a link to a version"), "{why}");
    }
    fs::remove_file(folder.join("chosen")).unwrap();
    assert_eq!(removed(&[], &[]), <[String; 0]>::default());
    choose([&four, "", "", ""]);
    assert_eq!(removed(&[], &[]), versions[2..3]);
}

/// The first version has its cores in `<data>/core`, in folders and links with the names that ours have. Here they are cores
/// that would pass for ours, so only the way there can keep us out.
fn no_link_leads_into_the_first_versions_folder() {
    let plain = |root: &Path| (root.join("data"), root.join("data/run"));
    let linked = |root: &Path, link: &str, to: &str| {
        fs::create_dir_all(root.join("real/data")).unwrap();
        symlink(to, root.join(link)).unwrap();
    };
    for (link, to, works) in [("data/v2", ".", false), ("data/v2/core", "../core", false), ("above", "real", true), ("data", "real/data", true)] {
        let rig = Rig::with(|root| {
            if works {
                linked(root, link, to);
            }
            if link == "above" { (root.join("above/data"), root.join("above/data/run")) } else { plain(root) }
        });
        let packages = ["one", "two", "three"].map(|mark| rig.package(mark));
        packages[..2].iter().for_each(|package| drop(rig.install(package)));
        let v1s = rig.data.join("core");
        fs::rename(rig.data.join("v2/core"), &v1s).unwrap();
        fs::remove_dir(rig.data.join("v2")).unwrap();
        if !works {
            fs::create_dir_all(rig.root.path().join(link).parent().unwrap()).unwrap();
            symlink(to, rig.root.path().join(link)).unwrap();
        }
        let before = picture(&v1s);
        let stays = |what: &str| assert_eq!(picture(&v1s), before, "{link}: {what}");

        let refused = |what: &str, done: Result<String, String>| {
            assert!(works == done.is_ok() && (works || done.as_ref().unwrap_err().contains("and no link")), "{link}: {what}: {done:?}");
            stays(what);
        };
        refused("install", said(rig.ask(&packages[2], &["install"])));
        refused("launch", said(rig.ask(&packages[2], &["launch"])));
        assert_eq!(rig.starts().len(), usize::from(works), "{link}");
        refused(
            "use-previous",
            if works {
                rig.install(&packages[0]);
                rig.use_previous()
            } else {
                said(rig.ask(&packages[2], &["use-previous"]))
            },
        );
        refused("remove", remove_unused(&rig.data, &Users { processes: &[], children: &[] }).map(|removed| removed.join(" ")));
        if !works {
            assert_eq!((rig.processes(), picture(rig.root.path().join(link).parent().unwrap()).contains_key(&rig.root.path().join(link))), (vec![], true));
        }
    }
}

/// While one waits for its turn, the folder goes elsewhere, and a link into the first version's folder comes in its place.
#[cfg(target_os = "linux")]
fn whoever_waited_looks_again_where_they_are() {
    for (moved, link) in [("v2", "."), ("v2/core", "../core")] {
        for words in ["install", "use-previous"] {
            let rig = Rig::new();
            let packages = ["one", "two", "three"].map(|mark| small(&rig, mark));
            packages[..2].iter().for_each(|package| drop(put(&rig, package).unwrap()));
            // these pass for ours, too
            assert!(Command::new("cp").arg("-a").args([rig.data.join("v2/core"), rig.data.join("core")]).status().unwrap().success());
            let before = picture(&rig.data.join("core"));

            let held = lock::be_the_one(rig.cores().folder()).unwrap().unwrap();
            let mut waits = if words == "install" { copy(&rig, &packages[2]) } else { rig.command(&std::env::current_exe().unwrap(), &[words]) };
            let waits = waits.stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).spawn().unwrap();
            let has_open = || fs::read_dir(format!("/proc/{}/fd", waits.id())).unwrap().flatten().any(|fd| fs::read_link(fd.path()).is_ok_and(|to| to == rig.cores().folder()));
            // (it has it open for a look, too. Only while it waits for the lock does it sleep again and again with it)
            let sleeps = || {
                let about = fs::read_to_string(format!("/proc/{}/status", waits.id())).unwrap();
                about.lines().find_map(|line| line.strip_prefix("voluntary_ctxt_switches:")?.trim().parse::<u64>().ok()).unwrap()
            };
            let mut from = None;
            rig.wait_until("it waits", || {
                from = has_open().then(|| from.unwrap_or_else(sleeps));
                from.is_some_and(|from| sleeps() >= from + 3)
            });
            fs::rename(rig.data.join(moved), rig.root.path().join("moved")).unwrap();
            symlink(link, rig.data.join(moved)).unwrap();
            drop(held);
            let why = said(waits.wait_with_output().unwrap()).unwrap_err();
            assert!(why.contains("was exchanged for another folder just now. Try again"), "{moved}, {words}: {why}");
            assert_eq!(picture(&rig.data.join("core")), before, "{moved}, {words}");
        }
    }
}
