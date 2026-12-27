//! Another program at every step of a save, once or twice: nothing it wrote is lost, a file it deleted isn't
//! made again, and what the save says is so. (Not here: a write through a handle opened before the save.)

use std::{
    fs,
    os::unix::fs::{PermissionsExt, symlink},
};

use rustix::{
    fs::{Timespec, Timestamps},
    io::Errno,
};

use super::*;
use crate::{
    credentials::Places,
    write::{moved, take_and_rename},
};

const STEPS: [Step; 7] = [Step::Looked, Step::Syncing, Step::Written, Step::Again, Step::Swapped, Step::Other, Step::Back];

/// What another program does to the file.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum Act {
    Nothing,
    /// In place.
    Write,
    /// A file of its own, renamed over it.
    Replace,
    Delete,
    Link,
    Folder,
    /// In place, as long as the text there was, with its time put back.
    SameSize,
    /// The text stays, its permissions narrow.
    Narrow,
    /// A rewrite of every file in the folder, the save's temporary one with them.
    Staged,
    /// The same by a program that writes into the files there are.
    StagedInPlace,
}
const ACTS: [Act; 10] = [Act::Nothing, Act::Write, Act::Replace, Act::Delete, Act::Link, Act::Folder, Act::SameSize, Act::Narrow, Act::Staged, Act::StagedInPlace];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Mode {
    Swaps,
    CannotSwap,
    /// The file was gone, and is made again.
    Gone,
    GoneAndNoExclusiveRename,
}

/// What a file has that another program put in the place of the save's temporary one.
const THEIR_TEMPORARY: &str = "another program's temporary";

struct Shared {
    mode: Mode,
    path: PathBuf,
    acts: Vec<(Act, Step)>,
    next: usize,
    went_back: bool,
    is_private: bool,
    /// The other program's texts that it didn't itself replace or delete.
    alive: Vec<String>,
}

impl Disk for Shared {
    fn step(&mut self, step: Step) {
        self.went_back |= step == Step::Back;
        while self.acts.get(self.next).is_some_and(|act| act.1 == step) {
            self.next += 1;
            self.act(self.acts[self.next - 1].0, self.next);
        }
    }
    fn swap(&self, a: &Path, b: &Path) -> bool {
        self.mode == Mode::Swaps && swap(a, b)
    }
    // (what is asked of the disk, and when, is `syncs.rs`'s)
    fn sync(&self, _: &File) -> io::Result<()> {
        Ok(())
    }
    fn keep(&self, _: &Path) -> io::Result<()> {
        Ok(())
    }
    fn rename_new(&self, from: &Path, to: &Path) -> Moved {
        if self.mode == Mode::GoneAndNoExclusiveRename { moved(take_and_rename((CWD, from.as_os_str()), (CWD, to.as_os_str()))) } else { rename_new(from, to) }
    }
}

/// The text a program finds at a path, through a link or in a folder.
fn text_at(path: &Path) -> Option<String> {
    fs::read_to_string(if path.is_dir() { path.join("in") } else { path.into() }).ok()
}

fn temporaries(path: &Path) -> Vec<PathBuf> {
    let entries = fs::read_dir(path.parent().unwrap()).unwrap().map(|entry| entry.unwrap().path());
    entries.filter(|path| path.to_str().unwrap().contains(".deckhand-")).collect()
}

impl Shared {
    fn forget(&mut self, text: Option<&str>) {
        if let Some(at) = self.alive.iter().position(|alive| Some(alive.as_str()) == text) {
            self.alive.remove(at);
        }
    }

    /// Another program changes the file that is staged.
    fn change_staged(&mut self, act: Act, n: usize) {
        for file in temporaries(&self.path).into_iter().filter(|file| !file.is_dir()) {
            let was = text_at(&file).unwrap_or_default();
            self.forget(Some(&was));
            let text = format!("{THEIR_TEMPORARY} {n}\n");
            if act == Act::StagedInPlace && was.starts_with(THEIR_TEMPORARY) {
                fs::write(&file, &text).unwrap();
                self.alive.push(text);
            } else if act == Act::Staged {
                let new = file.with_extension("new");
                fs::write(&new, &text).unwrap();
                fs::rename(&new, &file).unwrap();
                self.alive.push(text);
            } else {
                fs::write(&file, format!("rewritten {n}\n")).unwrap();
            }
        }
    }

    fn act(&mut self, act: Act, n: usize) {
        let path = self.path.clone();
        let was = text_at(&path);
        if path.is_dir() && matches!(act, Act::Write | Act::SameSize | Act::Narrow) {
            return;
        }
        match act {
            Act::Nothing => return,
            Act::Narrow => {
                self.is_private |= path.exists() && fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).is_ok();
                return;
            }
            Act::Staged | Act::StagedInPlace => {
                self.change_staged(act, n);
                return;
            }
            Act::SameSize => {
                let Some(was) = was else { return };
                let times = path.metadata().unwrap();
                let text = n.to_string().repeat(was.len());
                self.forget(Some(&was));
                fs::write(&path, &text).unwrap();
                let is_epoch = self.acts[n - 1].1 == Step::Written; // a time like any other
                let written = if is_epoch { Timespec { tv_sec: 0, tv_nsec: 0 } } else { Timespec { tv_sec: times.mtime(), tv_nsec: times.mtime_nsec() as _ } };
                rustix::fs::utimensat(CWD, &path, &Timestamps { last_access: written, last_modification: written }, AtFlags::empty()).unwrap();
                self.alive.push(text);
                return;
            }
            _ => {}
        }
        self.forget(was.as_deref());
        let text = format!("another program's {n}\n");
        let aside = path.with_extension(format!("aside{n}"));
        if path.is_dir() {
            fs::remove_dir_all(&path).unwrap();
        } else if !matches!(act, Act::Write | Act::Replace) {
            let _ = fs::remove_file(&path);
        }
        match act {
            Act::Write => fs::write(&path, &text).unwrap(),
            Act::Replace => {
                fs::write(&aside, &text).unwrap();
                fs::rename(&aside, &path).unwrap();
            }
            Act::Link => {
                fs::write(&aside, &text).unwrap();
                symlink(&aside, &path).unwrap();
            }
            Act::Folder => {
                fs::create_dir(&path).unwrap();
                fs::write(path.join("in"), &text).unwrap();
            }
            _ => {}
        }
        if act != Act::Write {
            self.is_private = false;
        }
        if act != Act::Delete {
            self.alive.push(text);
        }
    }
}

#[derive(Default, Debug)]
struct Seen {
    saved: usize,
    changed: usize,
    kept_beside: usize,
    went_back: usize,
    wrong: Vec<String>,
}

/// One save with another program beside it. `Err`: what it did wrong.
fn race(home: &Path, credentials: &Credentials, mode: Mode, acts: [(Act, Step); 2], seen: &mut Seen) -> Result<(), String> {
    const OURS: &str = "mine base\n";
    let _ = fs::remove_dir_all(home);
    fs::create_dir(home).unwrap();
    let path = home.join("f.txt");
    let is_gone = matches!(mode, Mode::Gone | Mode::GoneAndNoExclusiveRename);
    if !is_gone {
        fs::write(&path, "base\n").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
    }
    let mut disk = Shared { mode, path: path.clone(), acts: acts.to_vec(), next: 0, went_back: false, is_private: false, alive: Vec::new() };
    let found = look(&path, credentials, 1000).unwrap();
    let saved = save_on(&mut disk, found, OURS.as_bytes(), 0o644);

    // a save refused early never comes to the later steps
    let done = |n: usize| if disk.next > n { acts[n] } else { (Act::Nothing, acts[n].1) };
    let ((act1, at1), (act2, at2)) = (done(0), done(1));
    let now = text_at(&path);
    let mut places = vec![now.clone()];
    for file in temporaries(&path) {
        let text = text_at(&file);
        let is_told = matches!(&saved, Saved::KeptBeside(beside, Ok(())) if *beside == file);
        if !is_told && !text.as_ref().is_some_and(|text| text.starts_with(THEIR_TEMPORARY)) {
            return Err(format!("left {file:?} behind with {text:?}"));
        }
        places.push(text);
    }
    if let Some(lost) = disk.alive.iter().find(|text| !places.contains(&Some((*text).clone()))) {
        return Err(format!("lost {lost:?}"));
    }
    seen.went_back += usize::from(disk.went_back);
    let is_late = (act2 != Act::Nothing && at2 > Step::Again) || (act1 != Act::Nothing && at1 > Step::Again); // after ours was in place
    let is_ours = now.as_deref() == Some(OURS);
    match &saved {
        Saved::Saved(_) => {
            seen.saved += 1;
            if !is_late && !is_ours {
                return Err("said saved, and another text is there".into());
            }
        }
        Saved::Untouched(Why::Changed) => seen.changed += 1,
        Saved::Untouched(why) => return Err(format!("{why:?}")),
        Saved::KeptBeside(..) => seen.kept_beside += 1,
        Saved::NotKept(_, error) => return Err(format!("not kept: {error}")),
    }
    if !matches!(saved, Saved::Saved(_)) {
        if is_ours {
            return Err("refused, and ours is there".into());
        }
        if act1 == Act::Nothing {
            return Err("refused for nothing".into());
        }
    }
    // (a link or a folder that came back has its own, and so has a file that another program made itself)
    let is_theirs = now.as_ref().is_some_and(|text| text.starts_with(THEIR_TEMPORARY));
    if disk.is_private && !is_theirs && path.symlink_metadata().is_ok_and(|file| file.is_file() && file.permissions().mode() & 0o777 != 0o600) {
        return Err("permissions that were narrowed are wide again".into());
    }
    let last = if act2 == Act::Nothing { act1 } else { act2 };
    let both_wrote = [act1, act2].iter().all(|act| matches!(act, Act::Write | Act::Replace));
    if matches!(saved, Saved::KeptBeside(..)) && both_wrote && now != disk.alive.last().cloned() {
        return Err("the newest version isn't the one in place".into());
    }
    if last == Act::Delete && !is_gone && path.exists() {
        return Err("a deleted file is made again".into());
    }
    Ok(())
}

#[test]
fn a_save_never_loses_another_programs_text() {
    let dir = tempfile::tempdir().unwrap();
    let credentials = Credentials::new(&Places::default());
    let mut races = Vec::new();
    for mode in [Mode::Swaps, Mode::CannotSwap, Mode::Gone, Mode::GoneAndNoExclusiveRename] {
        for (act1, act2) in ACTS.iter().flat_map(|one| ACTS.map(|two| (*one, two))) {
            for (at1, at2) in STEPS.iter().flat_map(|one| STEPS.map(|two| (*one, two))) {
                let acts = [(act1, at1), (act2, at2)];
                let is_repeat = at2 < at1 || (act1 == Act::Nothing && (act2 != Act::Nothing || at1 != Step::Looked || at2 != Step::Looked)) || (act2 == Act::Nothing && at2 != at1);
                // those steps are a swap's
                let never_comes = mode != Mode::Swaps && at2 > Step::Again;
                let last_look_is_over = |unseen: Act| acts.iter().any(|(act, at)| *act == unseen && *at >= Step::Again);
                // ours was rewritten between the last look and the swap: as if that came right after the save
                let is_unseen = last_look_is_over(Act::StagedInPlace);
                if !is_repeat && !never_comes && !is_unseen {
                    races.push((mode, acts));
                }
            }
        }
    }
    let next = std::sync::atomic::AtomicUsize::new(0);
    let all: Vec<Seen> = std::thread::scope(|scope| {
        let threads: Vec<_> = (0..8)
            .map(|n| {
                let (home, races, next, credentials) = (dir.path().join(n.to_string()), &races, &next, &credentials);
                scope.spawn(move || {
                    let mut seen = Seen::default();
                    while let Some((mode, acts)) = races.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) {
                        if let Err(what) = race(&home, credentials, *mode, *acts, &mut seen) {
                            seen.wrong.push(format!("{mode:?} {acts:?}: {what}"));
                        }
                    }
                    seen
                })
            })
            .collect();
        threads.into_iter().map(|thread| thread.join().unwrap()).collect()
    });
    let wrong: Vec<_> = all.iter().flat_map(|seen| &seen.wrong).collect();
    assert!(wrong.is_empty(), "{} of {}: {wrong:#?}", wrong.len(), races.len());
    let sum = |of: fn(&Seen) -> usize| all.iter().map(of).sum::<usize>();
    let sums = [sum(|seen| seen.saved), sum(|seen| seen.changed), sum(|seen| seen.kept_beside), sum(|seen| seen.went_back)];
    assert!(sums.iter().all(|times| *times > 0), "saved, changed, kept beside, went back: {sums:?} of {}", races.len());
}

/// More acts than the test above has: the file is narrowed to one half and ours to the other.
#[test]
fn permissions_that_were_taken_from_either_file_stay_away() {
    struct Both(PathBuf);
    impl Disk for Both {
        fn step(&mut self, step: Step) {
            let act = |mode, text| {
                fs::write(&self.0, text).unwrap();
                fs::set_permissions(&self.0, fs::Permissions::from_mode(mode)).unwrap();
            };
            match step {
                Step::Again => act(0o640, "theirs"),
                Step::Swapped => act(0o604, "ours, changed"),
                _ => {}
            }
        }
    }
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a");
    fs::write(&path, "base").unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
    let found = look(&path, &Credentials::new(&Places::default()), 100).unwrap();
    let Saved::KeptBeside(beside, Ok(())) = save_on(&mut Both(path.clone()), found, b"ours", 0o644) else { panic!() };
    assert_eq!([&path, &beside].map(|path| fs::read_to_string(path).unwrap()), ["ours, changed", "theirs"]);
    assert_eq!(path.metadata().unwrap().permissions().mode() & 0o777, 0o600);
}

#[test]
fn what_is_kept_beside_is_kept_by_the_disk() {
    use crate::write::log::{Did, take};
    /// The save's real syncs, or a disk that fails at the last one.
    struct Watched(Shared, bool);
    impl Disk for Watched {
        fn step(&mut self, step: Step) {
            self.0.step(step);
        }
        fn keep(&self, folder: &Path) -> io::Result<()> {
            if self.1 { Err(Errno::IO.into()) } else { sync_folder(folder, Sync::Kept) }
        }
    }
    for fails in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("f.txt");
        fs::write(&path, "base\n").unwrap();
        let found = look(&path, &Credentials::new(&Places::default()), 100).unwrap();
        let acts = [(Act::Write, Step::Again), (Act::Replace, Step::Swapped)];
        let mut disk = Watched(Shared { mode: Mode::Swaps, path: path.clone(), acts: acts.to_vec(), next: 0, went_back: false, is_private: false, alive: Vec::new() }, fails);
        take();
        let Saved::KeptBeside(beside, kept) = save_on(&mut disk, found, b"ours", 0o644) else { panic!() };
        assert_eq!((fs::read_to_string(beside).unwrap().as_str(), kept.is_err()), ("another program's 1\n", fails));
        // the text there, which its own program may not have waited for, and then its name
        let last = (!fails).then_some(Did::Sync(Sync::Kept));
        assert_eq!(take(), [Some(Did::Sync(Sync::InOrder)), Some(Did::Named), Some(Did::Sync(Sync::InOrder)), last].into_iter().flatten().collect::<Vec<_>>());
    }
}

/// A program that rewrites every file in the folder has seen the temporary one. It renames its own over that name while the disk is
/// asked to keep what was saved.
#[test]
fn what_gets_the_temporary_files_name_stays() {
    struct Late(Shared, PathBuf);
    impl Disk for Late {
        fn step(&mut self, step: Step) {
            if step == Step::Written {
                self.1 = temporaries(&self.0.path).remove(0);
            }
        }
        fn swap(&self, a: &Path, b: &Path) -> bool {
            self.0.swap(a, b)
        }
        fn rename_new(&self, from: &Path, to: &Path) -> Moved {
            self.0.rename_new(from, to)
        }
        fn sync(&self, _: &File) -> io::Result<()> {
            Ok(())
        }
        fn keep(&self, _: &Path) -> io::Result<()> {
            let new = self.1.with_extension("new");
            fs::write(&new, THEIR_TEMPORARY).and_then(|()| fs::rename(&new, &self.1))
        }
    }
    let modes = [Mode::Swaps, Mode::CannotSwap, Mode::Gone, Mode::GoneAndNoExclusiveRename];
    let is_lost = |mode: &Mode| {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("f.txt");
        if matches!(mode, Mode::Swaps | Mode::CannotSwap) {
            fs::write(&path, "base\n").unwrap();
        }
        let found = look(&path, &Credentials::new(&Places::default()), 100).unwrap();
        let shared = Shared { mode: *mode, path: path.clone(), acts: vec![], next: 0, went_back: false, is_private: false, alive: Vec::new() };
        let mut disk = Late(shared, PathBuf::new());
        assert!(matches!(save_on(&mut disk, found, b"ours", 0o644), Saved::Saved(_)));
        assert_eq!(fs::read_to_string(&path).unwrap(), "ours");
        fs::read_to_string(&disk.1).ok().as_deref() != Some(THEIR_TEMPORARY)
    };
    assert_eq!(modes.into_iter().filter(is_lost).collect::<Vec<_>>(), []);
}

/// The program is killed at a step, with nothing cleaned up. What another program wrote can be nowhere else then.
#[test]
fn what_a_killed_save_leaves_is_found() {
    struct Killed(Shared, Step, PathBuf);
    impl Disk for Killed {
        fn step(&mut self, step: Step) {
            self.0.step(step);
            if step == self.1 {
                let files = fs::read_dir(self.0.path.parent().unwrap()).unwrap().map(|entry| entry.unwrap().path());
                files.for_each(|file| assert!(fs::copy(&file, self.2.join(file.file_name().unwrap())).is_ok()));
            }
        }
    }
    let names = ["f.txt".to_owned(), "ä".repeat(127)];
    for (name, at) in names.iter().flat_map(|name| [Step::Syncing, Step::Written, Step::Swapped, Step::Other].map(|at| (name, at))) {
        let (dir, after) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let path = dir.path().join(name);
        fs::write(&path, "base\n").unwrap();
        let found = look(&path, &Credentials::new(&Places::default()), 100).unwrap();
        let shared = Shared { mode: Mode::Swaps, path: path.clone(), acts: vec![(Act::Write, Step::Again)], next: 0, went_back: false, is_private: false, alive: Vec::new() };
        assert!(matches!(save_on(&mut Killed(shared, at, after.path().into()), found, b"ours", 0o644), Saved::Untouched(Why::Changed)));
        assert_eq!(left_beside(&path).len(), 0, "it wasn't killed here");

        let path = after.path().join(name);
        let left = left_beside(&path);
        let texts: Vec<_> = left.iter().chain([&path]).map(|path| fs::read_to_string(path).unwrap()).collect();
        assert_eq!(texts, if at < Step::Swapped { ["ours", "base\n"] } else { ["another program's 1\n", "ours"] }, "{at:?}");
        // it is nobody's litter, and no other file's
        crate::write::sweep(&path, std::time::SystemTime::now() + std::time::Duration::from_secs(120), std::time::Duration::ZERO);
        assert!(left[0].exists() && !crate::tree::is_unfinished(left[0].file_name().unwrap()));
        assert_eq!(left_beside(&after.path().join("txt")).len() + left_beside(&after.path().join(format!("x{name}"))).len(), 0);
    }
}

#[test]
fn a_disk_that_stops_swapping_loses_nothing() {
    struct Stops(Shared, std::cell::Cell<usize>);
    impl Disk for Stops {
        fn step(&mut self, step: Step) {
            self.0.step(step);
        }
        fn swap(&self, a: &Path, b: &Path) -> bool {
            self.1.set(self.1.get().saturating_sub(1));
            self.1.get() > 0 && swap(a, b)
        }
    }
    for swaps in 1..3 {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("f.txt");
        fs::write(&path, "base\n").unwrap();
        let acts = [(Act::Write, Step::Again), (Act::Write, Step::Other)];
        let shared = Shared { mode: Mode::Swaps, path: path.clone(), acts: acts.to_vec(), next: 0, went_back: false, is_private: false, alive: Vec::new() };
        let mut disk = Stops(shared, (swaps + 1).into());
        let found = look(&path, &Credentials::new(&Places::default()), 100).unwrap();
        let Saved::KeptBeside(beside, Ok(())) = save_on(&mut disk, found, b"ours", 0o644) else { panic!("{swaps}") };
        let mut there = [text_at(&path).unwrap(), text_at(&beside).unwrap()];
        there.sort();
        assert_eq!(there, ["another program's 1\n", "another program's 2\n"], "{swaps}");
    }
}

fn one(path: &Path, text: &str) -> Saved {
    save(look(path, &Credentials::new(&Places::default()), 1000).unwrap(), text.as_bytes(), 0o644)
}

#[test]
fn a_save_keeps_the_files_permissions_and_makes_a_new_one_with_the_given_ones() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.sh");
    let mode = || path.metadata().unwrap().permissions().mode() & 0o7777;
    fs::write(&path, "old").unwrap();
    for want in [0o755, 0o600, 0o664] {
        fs::set_permissions(&path, fs::Permissions::from_mode(want)).unwrap();
        assert!(matches!(one(&path, "new"), Saved::Saved(_)));
        assert_eq!((fs::read_to_string(&path).unwrap().as_str(), mode()), ("new", want));
    }
    fs::remove_file(&path).unwrap();
    assert!(matches!(one(&path, "again"), Saved::Saved(_)));
    assert_eq!(mode() & !0o644, 0, "the umask may only take away");
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[test]
fn a_file_the_user_may_not_write_to_is_not_replaced() {
    if rustix::process::geteuid().is_root() {
        return; // root may
    }
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a");
    fs::write(&path, "old").unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o444)).unwrap();
    assert!(matches!(one(&path, "new"), Saved::Untouched(Why::ReadOnly)));
    assert_eq!(fs::read_to_string(&path).unwrap(), "old");
    // a link to such a file, in place of one that may be written, says nothing about it
    let changed = dir.path().join("b");
    fs::write(&changed, "old").unwrap();
    let found = look(&changed, &Credentials::new(&Places::default()), 100).unwrap();
    fs::remove_file(&changed).unwrap();
    symlink(&path, &changed).unwrap();
    assert!(matches!(save(found, b"new", 0o644), Saved::Untouched(Why::Changed)));
}

#[test]
fn a_save_that_may_not_survive_a_power_cut_says_so() {
    struct Bad(Errno);
    impl Disk for Bad {
        fn sync(&self, _: &File) -> io::Result<()> {
            Err(self.0.into())
        }
    }
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a");
    fs::write(&path, "old").unwrap();
    let found = || look(&path, &Credentials::new(&Places::default()), 5).unwrap();
    let names = || fs::read_dir(dir.path()).unwrap().count();
    // the disk fails: the text isn't there
    assert!(matches!(save_on(&mut Bad(Errno::IO), found(), b"new", 0o644), Saved::Untouched(Why::Failed(_))));
    assert_eq!((fs::read_to_string(&path).unwrap().as_str(), names()), ("old", 1));
    // it has no way to promise it
    let Saved::NotKept(stamp, _) = save_on(&mut Bad(Errno::INVAL), found(), b"new", 0o644) else { panic!() };
    assert_eq!((fs::read_to_string(&path).unwrap().as_str(), names(), found().stamp()), ("new", 1, Some(stamp)));
    // the text is on the disk, and its name may not be
    if !rustix::process::geteuid().is_root() {
        let found = found();
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o300)).unwrap();
        let saved = save(found, b"newer", 0o644);
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700)).unwrap();
        assert!(matches!(saved, Saved::NotKept(..)), "{saved:?}");
        assert_eq!((fs::read_to_string(&path).unwrap().as_str(), names()), ("newer", 1));
    }
    // and what couldn't be looked at again isn't saved
    assert!(matches!(save(found(), b"longer", 0o644), Saved::Untouched(Why::TooLarge)));
    assert_eq!((fs::read_to_string(&path).unwrap().as_str(), names()), ("newer", 1));
}

#[test]
fn only_a_file_that_may_be_read_is_looked_at() {
    let dir = tempfile::tempdir().unwrap();
    let credentials = Credentials::new(&Places::default());
    fs::write(dir.path().join("acp_token.json"), "secret").unwrap();
    fs::write(dir.path().join("a"), "text").unwrap();
    symlink(dir.path().join("a"), dir.path().join("link")).unwrap();
    let error = |name: &str, most| look(&dir.path().join(name), &credentials, most).unwrap_err();
    assert!(matches!(error("acp_token.json", 100), ReadError::Credential));
    assert!(matches!(error("link", 100), ReadError::Link));
    assert!(matches!(error("a", 3), ReadError::TooLarge));
    let found = look(&dir.path().join("a"), &credentials, 100).unwrap();
    assert_eq!((found.text(), found.hash()), (&b"text"[..], Some(hash_of(b"text"))));
    assert!(look(&dir.path().join("gone"), &credentials, 100).unwrap().hash().is_none());
}

#[test]
fn a_save_into_a_folder_that_is_gone_fails() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("gone").join("a");
    let credentials = Credentials::new(&Places::default());
    let found = look(&path, &credentials, 100).unwrap();
    assert!(matches!(save(found, b"new", 0o644), Saved::Untouched(Why::Failed(_))));
}

/// Right at this step the folder goes somewhere else, and another one, or a link to it, has its name.
struct FolderGoes {
    at: Step,
    folder: PathBuf,
    is_link: bool,
}
impl Disk for FolderGoes {
    fn step(&mut self, step: Step) {
        if step == self.at {
            fs::rename(&self.folder, self.folder.with_file_name("was")).unwrap();
            let other = self.folder.with_file_name("other");
            if self.is_link { symlink(&other, &self.folder).unwrap() } else { fs::rename(&other, &self.folder).unwrap() }
        }
    }
    fn sync(&self, _: &File) -> io::Result<()> {
        Ok(())
    }
    fn keep(&self, _: &Path) -> io::Result<()> {
        Ok(())
    }
}
/// The other folder has just such a file, or lacks it just so. Whoever says which folder they mean never changes anything in that one.
#[test]
fn a_save_within_a_folder_lands_in_no_other() {
    let places = Credentials::new(&Places::default());
    for step in [Step::Looked, Step::Syncing, Step::Written, Step::Again] {
        for (is_link, is_new) in [(true, true), (true, false), (false, true), (false, false)] {
            let root = tempfile::tempdir().unwrap();
            let folder = root.path().join("folder");
            for name in ["folder", "other"] {
                fs::create_dir(root.path().join(name)).unwrap();
                if !is_new {
                    fs::write(root.path().join(name).join("a"), "text").unwrap();
                }
            }
            let about = id(&folder).unwrap();
            let found = look(&folder.join("a"), &places, 100).unwrap().within(Some(about));
            let saved = save_on(&mut FolderGoes { at: step, folder: folder.clone(), is_link }, found, b"ours", 0o644);
            // (a new file has no last look, so then nothing happened)
            if step == Step::Again && is_new {
                assert!(matches!(saved, Saved::Saved(_)));
                continue;
            }
            assert!(matches!(saved, Saved::Untouched(Why::Changed)), "{step:?}, link: {is_link}, new: {is_new}: {saved:?}");
            let there: Vec<_> = fs::read_dir(&folder).unwrap().map(|entry| entry.unwrap().file_name()).collect();
            assert_eq!((there.len(), text_at(&folder.join("a"))), if is_new { (0, None) } else { (1, Some("text".into())) }, "{step:?}, link: {is_link}, new: {is_new}");
        }
    }
    // One that was born later can have the number of one that is gone.
    let folder = tempfile::tempdir().unwrap();
    let about = id(folder.path()).unwrap();
    for (born, is_saved) in [(about.born, true), (about.born - 1, false)] {
        let found = look(&folder.path().join("a"), &places, 100).unwrap().within(Some(Id { born, ..about }));
        assert_eq!(matches!(save(found, b"ours", 0o644), Saved::Saved(_)), is_saved);
        assert_eq!(folder.path().join("a").exists(), is_saved);
        let _ = fs::remove_file(folder.path().join("a"));
    }
}

/// `Policy::Private` creates and replaces files at exact `0o600` on the temporary file without ever chmodding
/// the replaced inode (so any hard-linked `0o644` sibling keeps `0o644` on both success and failure).
#[test]
fn private_save_writes_0600_without_touching_hard_linked_sibling() {
    let places = Credentials::new(&Places::default());
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("spec.toml");
    let sibling = dir.path().join("sibling.toml");

    // 1. Replacing an existing 0o644 hard-linked file writes a new 0o600 inode; sibling stays 0o644.
    fs::write(&target, b"old").unwrap();
    fs::set_permissions(&target, fs::Permissions::from_mode(0o644)).unwrap();
    fs::hard_link(&target, &sibling).unwrap();
    let found = look(&target, &places, 100).unwrap().policy(Policy::Private);
    assert!(matches!(save(found, b"new", 0o666), Saved::Saved(_)));
    assert_eq!(fs::metadata(&target).unwrap().permissions().mode() & 0o777, 0o600);
    assert_eq!(fs::read(&target).unwrap(), b"new");
    assert_eq!(fs::metadata(&sibling).unwrap().permissions().mode() & 0o777, 0o644);
    assert_eq!(fs::read(&sibling).unwrap(), b"old");

    // 2. Failed replacement (stale change before commit) also leaves sibling mode 0o644 untouched.
    let target2 = dir.path().join("spec2.toml");
    let sibling2 = dir.path().join("sibling2.toml");
    fs::write(&target2, b"v1").unwrap();
    fs::set_permissions(&target2, fs::Permissions::from_mode(0o644)).unwrap();
    fs::hard_link(&target2, &sibling2).unwrap();
    let found2 = look(&target2, &places, 100).unwrap().policy(Policy::Private);
    fs::write(&target2, b"v2-external").unwrap();
    assert!(matches!(save(found2, b"ours", 0o666), Saved::Untouched(Why::Changed)));
    assert_eq!(fs::metadata(&sibling2).unwrap().permissions().mode() & 0o777, 0o644);
    assert_eq!(fs::read(&target2).unwrap(), b"v2-external");

    // 3. Read-only file fails with ReadOnly without modifying sibling mode.
    let target3 = dir.path().join("spec3.toml");
    let sibling3 = dir.path().join("sibling3.toml");
    fs::write(&target3, b"ro").unwrap();
    fs::set_permissions(&target3, fs::Permissions::from_mode(0o444)).unwrap();
    fs::hard_link(&target3, &sibling3).unwrap();
    let found3 = look(&target3, &places, 100).unwrap().policy(Policy::Private);
    assert!(matches!(save(found3, b"ours", 0o666), Saved::Untouched(Why::ReadOnly)));
    assert_eq!(fs::metadata(&sibling3).unwrap().permissions().mode() & 0o777, 0o444);
    fs::set_permissions(&sibling3, fs::Permissions::from_mode(0o600)).unwrap();

    // 4. Fresh private file is created with exact 0o600.
    let fresh = dir.path().join("fresh.toml");
    let found_fresh = look(&fresh, &places, 100).unwrap().policy(Policy::Private);
    assert!(matches!(save(found_fresh, b"fresh", 0o666), Saved::Saved(_)));
    assert_eq!(fs::metadata(&fresh).unwrap().permissions().mode() & 0o777, 0o600);

    // 5. Private replacement preserves its inode fence: an external atomic replacement with identical bytes & mode returns Changed.
    let target5 = dir.path().join("spec5.toml");
    fs::write(&target5, b"same").unwrap();
    fs::set_permissions(&target5, fs::Permissions::from_mode(0o644)).unwrap();
    let found5 = look(&target5, &places, 100).unwrap().policy(Policy::Private);
    let replacement = dir.path().join("spec5.new");
    fs::write(&replacement, b"same").unwrap();
    fs::set_permissions(&replacement, fs::Permissions::from_mode(0o644)).unwrap();
    fs::rename(&replacement, &target5).unwrap();
    assert!(matches!(save(found5, b"ours", 0o666), Saved::Untouched(Why::Changed)));
    assert_eq!(fs::read(&target5).unwrap(), b"same");

    // 6. Private rollback (`give_back`) never narrows a pre-existing hard-linked inode when our swapped file was narrowed to 0o400.
    let target6 = dir.path().join("spec6.toml");
    let sibling6 = dir.path().join("sibling6.toml");
    fs::write(&target6, b"base").unwrap();
    fs::set_permissions(&target6, fs::Permissions::from_mode(0o644)).unwrap();
    fs::hard_link(&target6, &sibling6).unwrap();
    let found6 = look(&target6, &places, 100).unwrap().policy(Policy::Private);
    struct PrivateRollback(PathBuf);
    impl Disk for PrivateRollback {
        fn step(&mut self, step: Step) {
            if step == Step::Again {
                fs::write(&self.0, b"other-writer").unwrap();
            } else if step == Step::Swapped {
                fs::set_permissions(&self.0, fs::Permissions::from_mode(0o400)).unwrap();
            }
        }
    }
    assert!(matches!(save_on(&mut PrivateRollback(target6.clone()), found6, b"ours", 0o666), Saved::Untouched(Why::Changed)));
    assert_eq!(fs::read(&target6).unwrap(), b"other-writer");
    assert_eq!(fs::metadata(&sibling6).unwrap().permissions().mode() & 0o777, 0o644);
}
