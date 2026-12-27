//! The made-up disk does what this machine's does: the same random steps on both, and after each of them the same answer and the
//! same tree. In between, others work on it, the job is cancelled, or the core is killed: on both at the same place.
//!
//! **What differs, and stays so:**
//! - The numbers of things, and all times. (Here each number of one side has to be the same one of the other, always, and a thing has
//!   another time on both or on none.)
//! - Linux gives a new thing the number of one that is gone. If that is so in one tick of its clock (up to 4 ms), a folder or a
//!   link is taken for the one before it. The made-up disk gives each number once.
//! - A Mac lets whoever has a folder open go on in it when it is locked meanwhile. Linux and the made-up disk ask each time.
//! - On a Mac, who gives a file a time before its birth changes that, too. Then it is taken for another one.
//! - A folder that its owner can't write to: macOS 15 gives it no other name (`NoAccess`). Linux and macOS 27 do, but only in the same
//!   folder. The made-up disk is told what this machine does with one ([`locked`]), and by itself plays the older Mac.
//! - A disk of a Mac takes only names that are text.
//! - A Mac's `realpath` goes through a file: `file/.` is the file, though nobody can open it so. A link like that beside an agent's
//!   sign-in counts as one there, which is only stricter. The made-up disk is told to do the same, and by itself does as Linux.
//! - An account of an agent's that nobody listed is told by the files in it on this machine alone.
//! - Room, other disks and what a power cut leaves: this shows nothing of them. Those are the made-up disk's word, and
//!   [`super::harms`] has the first two.

use std::{
    fs,
    os::unix::fs::{MetadataExt, PermissionsExt},
    time::{Duration, SystemTime},
};

use rustix::fs::{CWD, Mode, mkfifoat};

use super::*;
use crate::engine::testing::disk::{Locked, Steps, real};

/// Histories, on each of the threads. (Most of the time each waits for the next tick of a clock: `a_tick`.)
const HISTORIES: u32 = 15;

// ---- somebody else, on this machine

fn on_real(root: &Path, other: &Other) {
    let in_root = |path: &Path| root.join(path.strip_prefix("/").unwrap());
    a_tick();
    // (nobody else's file has such a time, so that two that are as long always differ, and none is born after it)
    let put = |at: &Path, text: &[u8]| {
        fs::write(at, text).unwrap();
        thread_local!(static TIMES: std::cell::Cell<u64> = const { std::cell::Cell::new(0) });
        TIMES.set(TIMES.get() + 1);
        fs::File::options().write(true).open(at).unwrap().set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(2_000_000_000 + TIMES.get())).unwrap();
    };
    let with = |at: &PathBuf, does: &dyn Fn(&Path)| {
        let at = in_root(at);
        freely(root, &at, &|| does(&at));
    };
    match other {
        Other::Put(at, text) => with(at, &|at| {
            let mode = at.metadata().map(|is| is.mode()).ok();
            mode.inspect(|_| set_mode(at, 0o600));
            put(at, text);
            mode.inspect(|mode| set_mode(at, *mode));
        }),
        // (as editors do it: at no time do the two have one number)
        Other::PutAnew(at, text) => with(at, &|at| {
            put(&at.with_file_name("put anew"), text);
            fs::rename(at.with_file_name("put anew"), at).unwrap();
        }),
        Other::Folder(at) => with(at, &|at| fs::create_dir(at).unwrap()),
        Other::Link(at, to) => with(at, &|at| std::os::unix::fs::symlink(if to.as_bytes().starts_with(b"/") { in_root(to.as_ref()) } else { to.into() }, at).unwrap()),
        Other::Name(at, also) => with(at, &|at| with(also, &|also| fs::hard_link(at, also).unwrap())),
        Other::Pipe(at) => with(at, &|at| mkfifoat(CWD, at, Mode::RWXU).unwrap()),
        Other::Socket(at) => with(at, &a_socket),
        Other::Rename(from, to) => with(from, &|from| {
            with(to, &|to| {
                remove(to);
                // (a folder that gets another one above it needs it)
                let mode = from.symlink_metadata().unwrap();
                if mode.is_dir() {
                    set_mode(from, 0o700);
                }
                fs::rename(from, to).unwrap();
                if mode.is_dir() {
                    set_mode(to, mode.mode());
                }
            })
        }),
        Other::Delete(at) => with(at, &remove),
        Other::Mode(at, mode) => with(at, &|at| set_mode(at, *mode)),
        Other::Edit(_) | Other::Mount(_) | Other::Room(_) | Other::Within(_) | Other::WithinAnew(_) => unreachable!("not here"),
    }
}
fn a_socket(at: &Path) {
    #[cfg(target_os = "linux")]
    rustix::fs::mknodat(CWD, at, rustix::fs::FileType::Socket, Mode::RWXU, 0).unwrap();
    // (only root makes one like that here, and a long path is none for a socket)
    #[cfg(not(target_os = "linux"))]
    if std::os::unix::net::UnixListener::bind(at).is_err() {
        mkfifoat(CWD, at, Mode::RWXU).unwrap();
    }
}
/// Whatever the permissions of the folders above it say, which stay as they are.
fn freely(root: &Path, at: &Path, does: &dyn Fn()) {
    let above: Vec<_> = at.ancestors().skip(1).take_while(|folder| folder.starts_with(root)).collect();
    let locked: Vec<_> = (above.iter().rev())
        .filter_map(|folder| {
            let mode = folder.symlink_metadata().unwrap().mode();
            (mode & 0o700 != 0o700).then(|| set_mode(folder, 0o700)).map(|()| (folder, mode))
        })
        .collect();
    does();
    locked.iter().rev().for_each(|(folder, mode)| set_mode(folder, *mode));
}
fn set_mode(at: &Path, mode: u32) {
    fs::set_permissions(at, fs::Permissions::from_mode(mode & 0o7777)).unwrap();
}
/// With all that is in it, if it is there.
fn remove(at: &Path) {
    let Ok(is) = at.symlink_metadata() else { return };
    if !is.is_dir() {
        return fs::remove_file(at).unwrap();
    }
    set_mode(at, 0o700);
    fs::read_dir(at).unwrap().for_each(|entry| remove(&entry.unwrap().path()));
    fs::remove_dir(at).unwrap();
}
/// Until something new has another time than all that there is.
fn a_tick() {
    #[cfg(target_os = "linux")]
    {
        let now = || rustix::time::clock_gettime(rustix::time::ClockId::RealtimeCoarse);
        let begun = now();
        while now() == begun {
            std::thread::sleep(Duration::from_micros(200));
        }
    }
}

/// A folder of a test's own, which goes whatever is locked in it.
pub(super) struct Root(tempfile::TempDir, pub PathBuf);
impl Root {
    pub fn new() -> Self {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path().canonicalize().unwrap();
        fs::create_dir_all(root.join("home/ada")).unwrap();
        fs::create_dir(root.join("w")).unwrap();
        Self(folder, root)
    }
}
impl Drop for Root {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            fs::read_dir(&self.1).unwrap().for_each(|entry| remove(&entry.unwrap().path()));
            assert!(self.0.path().exists());
        }
    }
}

// ---- what is on a disk, as both say it

/// Its place, what it is, its permissions, and its text or where it leads.
type Line = (PathBuf, Kind, u32, Vec<u8>);
fn line(at: &Path, kind: Kind, mode: u32, holds: Vec<u8>) -> Line {
    // (what the Trash says of when that was)
    let holds = match String::from_utf8(holds) {
        Ok(text) if at.extension().is_some_and(|end| end == "trashinfo") => {
            text.split_inclusive('\n').map(|line| if line.starts_with("DeletionDate=") { "DeletionDate\n" } else { line }).collect::<String>().into_bytes()
        }
        text => text.map_or_else(std::string::FromUtf8Error::into_bytes, String::into_bytes),
    };
    (masked(at), kind, if matches!(kind, Kind::File | Kind::Folder) { mode & 0o7777 } else { 0 }, holds)
}
fn made_up(disk: &Disk) -> Vec<Line> {
    let mut lines: Vec<_> = disk.all().into_iter().map(|(at, is, text)| line(&at, is.kind, is.mode, is.link.map_or(text, OsString::into_vec))).collect();
    lines.sort_by(|a, b| a.0.cmp(&b.0));
    lines
}
/// Of this machine. `aside`: where in it something is that was left half done, or under another name.
fn on_here(root: &Path, aside: &mut Vec<PathBuf>) -> Vec<Line> {
    let mut lines = vec![];
    here_in(root, root, &mut lines, aside);
    lines.sort_by(|a, b| a.0.cmp(&b.0));
    lines
}
fn here_in(root: &Path, folder: &Path, lines: &mut Vec<Line>, aside: &mut Vec<PathBuf>) {
    let mode = folder.metadata().unwrap().mode();
    set_mode(folder, 0o700);
    for entry in fs::read_dir(folder).unwrap() {
        let at = entry.unwrap().path();
        let (is, way) = (at.symlink_metadata().unwrap(), Path::new("/").join(at.strip_prefix(root).unwrap()));
        if masked(Path::new(way.file_name().unwrap())) != way.file_name().unwrap() {
            aside.push(way.clone());
        }
        let (kind, holds) = if is.is_dir() {
            (Kind::Folder, vec![])
        } else if is.is_symlink() {
            let to = fs::read_link(&at).unwrap();
            (Kind::Link, to.strip_prefix(root).map_or(to.clone(), |way| if way == Path::new("") { "/".into() } else { Path::new("/").join(way) }).into_os_string().into_vec())
        } else if is.is_file() {
            set_mode(&at, 0o600);
            let text = fs::read(&at).unwrap();
            set_mode(&at, is.mode());
            let is_note = at.extension().is_some_and(|end| end == "trashinfo");
            (Kind::File, String::from_utf8(text).map_or_else(std::string::FromUtf8Error::into_bytes, |text| if is_note { text.replace(root.to_str().unwrap(), "") } else { text }.into()))
        } else {
            (Kind::Other, vec![])
        };
        lines.push(line(&way, kind, is.mode(), holds));
        if is.is_dir() {
            here_in(root, &at, lines, aside);
        }
    }
    set_mode(folder, mode);
}

// ---- one history, on both

/// What can come of an act, and each has to come of one.
const WORDS: [&str; 11] = ["Changed", "Taken", "NoFolder", "IntoItself", "Refused", "NoAccess", "Missing", "Stopped", "credentials", "More", "Passed"];

fn history(all: &History, reached: &mut Reached) -> Result<(), TestCaseError> {
    let folder = Root::new();
    let root = &folder.1;
    let disk = Disk::default();
    if root.join("W").exists() {
        disk.ignores_case(true);
    }
    disk.locked(locked(root));
    disk.passes_files(cfg!(target_vendor = "apple"));
    let steps = Steps::default();
    let (on_disk, on_system) = (|| Box::new(disk.files()) as Box<dyn Files>, || Box::new(real(&root.join("home/ada"), &steps)) as Box<dyn Files>);
    let (mut made, mut system) = (Side::new("/".as_ref(), &on_disk), Side::new(root, &on_system));
    let both = |other: &Other| {
        if let Some(other) = as_done(&disk, other) {
            on_made(&disk, &other);
            on_real(root, &other);
        }
    };
    for (at, text) in [("/w/a/a", "one"), ("/w/b", "two"), (SIGN_IN, "secret")] {
        both(&Other::Folder(Path::new(at).parent().unwrap().into()));
        both(&Other::Put(at.into(), text.into()));
    }
    for Does { before, looks, act, meanwhile } in &all.steps {
        before.iter().for_each(both);
        prop_assert_eq!(made.looks(looks), system.looks(looks));
        let instead_of = instead_of(&disk, act);
        for (after, what) in meanwhile {
            in_both(&disk, (root, &steps), *after, what);
        }
        let said = made.act(act, &instead_of);
        a_tick();
        let real_said = system.act(act, &instead_of);
        let text = |said: &Option<Said>| said.as_ref().map(|said| said.text.clone());
        prop_assert_eq!(text(&said), text(&real_said), "{:?}", act);
        prop_assert_eq!(disk.steps().all_happened(), steps.all_happened(), "one of them did more");
        if let Some(said) = &said {
            note(reached, format!("{} {}", name(act), if said.is_done { "done" } else { "not" }));
            WORDS.iter().filter(|word| said.text.contains(**word)).for_each(|word| note(reached, *word));
        }
        if steps.all_happened() {
            meanwhile.iter().for_each(|(_, what)| note(reached, name(what)));
        }
        [disk.steps(), &steps].iter().for_each(|steps| steps.forget());

        let mut aside = vec![];
        let here = on_here(root, &mut aside);
        prop_assert_eq!(made_up(&disk), here, "after {:?}", act);
        // What an act left under a name of its own goes. (Two of them would be in another order on each side.)
        for at in aside {
            let at = root.join(at.strip_prefix("/").unwrap());
            freely(root, &at, &|| remove(&at));
        }
        sweep(&disk);
    }
    Ok(())
}
/// What this machine does with a folder that its owner can't write to.
fn locked(root: &Path) -> Locked {
    static DOES: std::sync::OnceLock<Locked> = std::sync::OnceLock::new();
    *DOES.get_or_init(|| {
        let [folder, new] = ["locked", "renamed"].map(|name| root.join(name));
        let lock = || {
            fs::create_dir(&folder).unwrap();
            set_mode(&folder, 0o500);
        };
        lock();
        let removes = fs::remove_dir(&folder).is_ok();
        remove(&folder);
        lock();
        let renames = fs::rename(&folder, &new).is_ok();
        [folder, new].iter().for_each(|it| remove(it));
        Locked { renames, removes }
    })
}
/// What somebody can do then, the made-up disk says, whose act is done first.
fn in_both(disk: &Disk, (root, steps): (&Path, &Steps), after: usize, what: &Meanwhile) {
    match what {
        Meanwhile::Does(other) => {
            let done = std::rc::Rc::new(std::cell::RefCell::new(None));
            let (mut other, then) = (other.clone(), done.clone());
            disk.meanwhile(after, move |disk| {
                if let (Other::Mode(at, mode), true) = (&mut other, cfg!(target_vendor = "apple")) {
                    *mode |= if disk.real(at).is_some_and(|at| disk.thing(at).unwrap().kind == Kind::Folder) { 0o100 } else { 0 };
                }
                *then.borrow_mut() = as_done(disk, &other);
                then.borrow().iter().for_each(|other| on_made(disk, other));
            });
            let root = root.to_owned();
            steps.meanwhile(after, move || done.borrow().iter().for_each(|other| on_real(&root, other)));
        }
        Meanwhile::Stops => [disk.steps(), steps].iter().for_each(|steps| steps.stops(after)),
        Meanwhile::Dies => [disk.steps(), steps].iter().for_each(|steps| steps.dies(after)),
        Meanwhile::AtCall(_) | Meanwhile::Fails(_) | Meanwhile::DiesAnywhere => unreachable!("not here"),
    }
}
pub(super) fn sweep(disk: &Disk) {
    while let Some((at, ..)) = disk.all().into_iter().find(|(at, ..)| masked(at) != *at) {
        disk.delete(at);
    }
}

/// Each act, and each thing that can happen right before each of its changes.
#[test]
fn whatever_happens_in_the_middle_of_an_act_the_two_say_the_same() {
    whatever_happens_in_the_middle(4);
}
#[test]
#[ignore = "the same for long: each with each"]
fn each_thing_that_happens_in_the_middle_of_each_act_too() {
    whatever_happens_in_the_middle(1);
}
/// One in so many of each act with each thing that can happen.
fn whatever_happens_in_the_middle(every: usize) {
    rustix::process::umask(Mode::from_raw_mode(0o022));
    let new = || PathBuf::from("/w/c");
    let acts = [
        ("/w/a", Act::Folder(new(), 0o777)),
        ("/w/a", Act::Folders("/w/new/er/a".into())),
        ("/w/a", Act::Filled(new(), 0o777, vec![("a".into(), "one".into()), ("b/c".into(), "two".into())])),
        ("/w/a", Act::File(new(), "one".into(), 0o666)),
        ("/w/a", Act::Link(new(), "/w/a")),
        ("/w/a", Act::Move(None, new())),
        ("/w/b", Act::Move(None, new())),
        ("/w/a", Act::Copy(None, new(), None)),
        ("/w/b", Act::Copy(None, new(), None)),
        ("/w/a", Act::Trash(None)),
        ("/w/b", Act::Trash(None)),
        ("/w/a", Act::BringBack(None)),
        ("/w/b", Act::BringBack(None)),
        ("/w/a", Act::Remove(None, true)),
        ("/w/b", Act::Remove(None, false)),
    ];
    let others = [
        Other::Put(new(), "two".into()),
        Other::Folder(new()),
        Other::Put("/w/b".into(), "three".into()),
        Other::PutAnew("/w/b".into(), "two".into()),
        Other::Put("/w/a/a".into(), "three".into()),
        Other::Put("/w/a/b".into(), "three".into()),
        Other::Rename("/w/a".into(), "/w/b".into()),
        Other::Rename("/w/b".into(), "/w/a/a".into()),
        Other::Rename("/w/a".into(), "/home/ada/a".into()),
        Other::Delete("/w/a".into()),
        Other::Delete("/w/b".into()),
        Other::Put(TRASH[0].into(), "theirs".into()),
        Other::Mode("/w/a".into(), 0),
        Other::Mode("/w".into(), 0o500),
        Other::Mode("/w".into(), 0),
    ];
    let meanwhile: Vec<_> = others.into_iter().map(Meanwhile::Does).chain([Meanwhile::Stops, Meanwhile::Dies]).collect();
    let all: Vec<_> = acts.iter().flat_map(|act| meanwhile.iter().map(move |what| (act, what))).step_by(every).collect();
    each(&all, |((looks, act), what), reached| {
        // (until it comes no more so far)
        for after in 0.. {
            let does = |act, meanwhile| Does { before: vec![], looks: looks.into(), act, meanwhile };
            let before = matches!(act, Act::BringBack(_)).then(|| does(Act::Trash(None), vec![]));
            let all = History { ignores_case: None, systems_trash: None, steps: before.into_iter().chain([does(act.clone(), vec![(after, (*what).clone())])]).collect() };
            let was = reached.get(&name(what)).copied();
            history(&all, reached).unwrap_or_else(|why| panic!("{why}\n{all:#?}"));
            if reached.get(&name(what)).copied() == was {
                assert!(after > 0, "{act:?} has no change");
                break;
            }
        }
    });
}

#[test]
fn the_made_up_disk_does_what_this_machines_does() {
    many(Some(HISTORIES));
}
#[test]
#[ignore = "the same for long: others each time, a minute"]
fn the_two_say_the_same_for_long() {
    many(None);
}
fn many(histories: Option<u32>) {
    rustix::process::umask(Mode::from_raw_mode(0o022));
    let acts = ["Read", "Save", "At", "List", "Folder", "Folders", "Filled", "File", "Link", "Move", "Copy", "Trash", "BringBack", "Remove"];
    let wanted: Vec<_> = acts.iter().flat_map(|act| ["done", "not"].map(|how| format!("{act} {how}"))).chain(WORDS.map(String::from)).collect();
    let mut reached = Reached::new();
    // (what seldom comes by itself, once on purpose — before random(), so everyday runs never burn extra turns hunting for these)
    let locked = Does { before: vec![Other::Mode("/w".into(), 0o500)], looks: "/w/a".into(), act: Act::Folders("/w/new/a".into()), meanwhile: vec![] };
    history(&History { ignores_case: None, systems_trash: None, steps: vec![locked] }, &mut reached).unwrap();
    for to in ["a/.", "a/", "a/../a", "a/b"] {
        let moved = Other::Rename("/w/a".into(), "/home/ada/.codex".into());
        let link = Does { before: vec![moved], looks: "/w/b".into(), act: Act::Link("/home/ada/.codex/config.toml".into(), to), meanwhile: vec![] };
        history(&History { ignores_case: None, systems_trash: None, steps: vec![link] }, &mut reached).unwrap();
    }
    // a folder that is being copied is moved to where an agent has its sign-in: what is in it is looked at where it is by then
    let moved = Meanwhile::Does(Other::Rename("/w/a".into(), SIGN_IN.into()));
    let copy = Does { before: vec![], looks: "/w/a".into(), act: Act::Copy(None, "/w/c".into(), None), meanwhile: vec![(0, moved)] };
    history(&History { ignores_case: None, systems_trash: None, steps: vec![copy] }, &mut reached).unwrap();
    let still: Vec<_> = wanted.iter().filter(|word| !reached.contains_key(*word)).cloned().collect();
    for (what, times) in random(false, histories, &still, history) {
        *reached.entry(what).or_default() += times;
    }
    println!("{reached:#?}");
    all_reached(&reached, wanted);
}
