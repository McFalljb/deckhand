//! The made-up disk does what this machine's does: the same random steps on both, and after each of them the same answer and the
//! same tree. In between, somebody else works on it, the job is cancelled, or the core is killed: on both at the same place.
//!
//! **What differs, and stays so:**
//! - The numbers of things, and all times. (Here each number of one side has to be the same one of the other, always.)
//! - Linux gives a new thing the number of one that is gone. If that is so in one tick of its clock (up to 4 ms), a folder or a
//!   link is taken for the one before it. The made-up disk gives each number once.
//! - A Mac lets whoever has a folder open go on in it when it is locked meanwhile. Linux and the made-up disk ask each time.
//! - On a Mac, who gives a file a time before its birth changes that, too. Then it is taken for another one.
//! - A disk of a Mac takes only names that are text.
//! - An account of an agent's that nobody listed is told by the files in it on this machine alone.
//! - Room, other disks and what a power cut leaves: this shows nothing of them. Those are the made-up disk's word, or have a test
//!   of their own below.

use std::{
    ffi::OsString,
    fs,
    os::unix::{
        ffi::OsStringExt,
        fs::{MetadataExt, PermissionsExt},
    },
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

use deckhand_files::{save::Why, tree::is_unfinished};
use deckhand_protocol::{
    command::{
        desk::Done,
        files::{DiskHas, OnDisk},
    },
    error::{ErrorCode, Refusal},
    text::Sha256,
};
use proptest::{
    collection::vec,
    option,
    prelude::*,
    sample::select,
    test_runner::{TestError, TestRunner},
};

use super::row;
use crate::{
    engine::{
        Cx, Outcome, Step, Unasked,
        io::{Effect, Outside, Pool, Save, Work, files::*},
        on,
        testing::{
            self, Desk, a_worker,
            disk::{Disk, Steps, line, real, until_killed},
        },
    },
    model::place::{Place, Way, Words},
};

/// Histories, on each of the threads. (Most of the time each waits for the next tick of a clock: `a_tick`.)
const HISTORIES: u32 = 260;
const THREADS: usize = 8;

const SIGN_IN: &str = "/home/ada/.codex/auth.json";
/// Everything is at one of these places, if it isn't in something that was moved.
const PLACES: [&str; 17] = [
    "/w/new",
    "/w/new/er/a",
    "/home/ada/b",
    "/w/a",
    "/w/b",
    "/w/c",
    "/w/a/a",
    "/w/a/b",
    "/w/a/b/c",
    "/w/b/a",
    "/w/b/c",
    "/w/c/a",
    "/w/A",
    "/home/ada/a",
    SIGN_IN,
    "/home/ada/.codex/config.toml",
    "/home/ada/.codex",
];
const LINKS: [&str; 8] = ["a", "../b", "/w/a", "/w/a/b", "c", "../nowhere", SIGN_IN, "/w"];
const MODES: [u32; 9] = [0o755, 0o700, 0o500, 0o300, 0o000, 0o644, 0o600, 0o400, 0o200];

/// Somebody else does this. What can't be done, they don't do.
#[derive(Debug, Clone)]
enum Other {
    Put(PathBuf, String),
    PutAnew(PathBuf, String),
    Folder(PathBuf),
    Link(PathBuf, &'static str),
    Name(PathBuf, PathBuf),
    Pipe(PathBuf),
    Rename(PathBuf, PathBuf),
    Delete(PathBuf),
    Mode(PathBuf, u32),
}
#[derive(Debug, Clone)]
enum Act {
    Nothing,
    Read(PathBuf, usize, Over),
    /// `None`: as if nothing were there. `Some(true)`: of what is there.
    Save(PathBuf, String, Option<bool>),
    At(PathBuf, Last),
    List(PathBuf, usize, usize),
    Folder(PathBuf, u32),
    Folders(PathBuf),
    /// A folder with these files in it.
    Filled(PathBuf, u32, Vec<(&'static str, String)>),
    File(PathBuf, String, u32),
    Link(PathBuf, &'static str),
    // Each of these is of something that was seen before, whatever became of it.
    Move(Which, PathBuf),
    /// Without one of what is in it.
    Copy(Which, PathBuf, Option<u8>),
    Trash(Which),
    BringBack(Which),
    Remove(Which, bool),
}
/// `None`: the last one.
type Which = Option<u8>;
fn chosen<T>(which: Which, all: &[T]) -> Option<&T> {
    which.map_or(all.last(), |which| all.get(usize::from(which) % all.len().max(1)))
}
#[derive(Debug, Clone)]
enum Meanwhile {
    Does(Other),
    Stops,
    Dies,
}
#[derive(Debug, Clone)]
struct Does {
    before: Vec<Other>,
    /// What the act is about is looked at first.
    looks: PathBuf,
    act: Act,
    meanwhile: Option<(usize, Meanwhile)>,
}

fn histories() -> impl Strategy<Value = Vec<Does>> {
    let place = || {
        let not_text = PathBuf::from(OsString::from_vec(b"/w/a/\xff".to_vec()));
        let not_text = (!cfg!(target_vendor = "apple")).then_some(not_text);
        select(PLACES.iter().map(PathBuf::from).chain(not_text).collect::<Vec<_>>())
    };
    let text = || select(vec!["", "one", "two", "three"]).prop_map(String::from);
    let link = || select(&LINKS[..]);
    let other = || {
        prop_oneof![
            3 => (place(), text()).prop_map(|(at, text)| Other::Put(at, text)),
            2 => (place(), text()).prop_map(|(at, text)| Other::PutAnew(at, text)),
            3 => place().prop_map(Other::Folder),
            2 => (place(), link()).prop_map(|(at, to)| Other::Link(at, to)),
            1 => (place(), place()).prop_map(|(at, also)| Other::Name(at, also)),
            1 => place().prop_map(Other::Pipe),
            2 => (place(), place()).prop_map(|(from, to)| Other::Rename(from, to)),
            2 => place().prop_map(Other::Delete),
            2 => (place(), select(&MODES[..])).prop_map(|(at, mode)| Other::Mode(at, mode)),
        ]
    };
    let over = select(vec![Over::Refuse, Over::Head, Over::Tail]);
    let mode = || select(vec![0o777, 0o666, 0o700, 0o600]);
    let files = vec((select(vec!["a", "b/c", "b/d", "b/c/e"]), text()), 1..4);
    let act = prop_oneof![
        1 => Just(Act::Nothing),
        2 => (place(), 0..6_usize, over).prop_map(|(at, most, over)| Act::Read(at, most, over)),
        2 => (place(), text(), option::of(any::<bool>())).prop_map(|(at, text, of)| Act::Save(at, text, of)),
        2 => (place(), select(vec![Last::Itself, Last::Followed])).prop_map(|(at, last)| Act::At(at, last)),
        2 => (prop_oneof![Just(PathBuf::from("/w")), Just(PathBuf::from("/home/ada")), place()], 0..9_usize, 0..4_usize).prop_map(|(at, most, deep)| Act::List(at, most, deep)),
        1 => (place(), mode()).prop_map(|(at, mode)| Act::Folder(at, mode)),
        1 => place().prop_map(Act::Folders),
        2 => (place(), mode(), files).prop_map(|(at, mode, files)| Act::Filled(at, mode, files)),
        2 => (place(), text(), mode()).prop_map(|(at, text, mode)| Act::File(at, text, mode)),
        1 => (place(), link()).prop_map(|(at, to)| Act::Link(at, to)),
        4 => (any::<Which>(), place()).prop_map(|(item, to)| Act::Move(item, to)),
        4 => (any::<Which>(), place(), any::<Which>()).prop_map(|(item, to, without)| Act::Copy(item, to, without)),
        3 => any::<Which>().prop_map(Act::Trash),
        2 => any::<Which>().prop_map(Act::BringBack),
        3 => (any::<Which>(), any::<bool>()).prop_map(|(item, all)| Act::Remove(item, all)),
    ];
    let meanwhile = prop_oneof![5 => other().prop_map(Meanwhile::Does), 1 => Just(Meanwhile::Stops), 1 => Just(Meanwhile::Dies)];
    let does = (vec(other(), 0..3), place(), act, option::of((prop_oneof![4 => Just(0), 2 => Just(1), 3 => 2..6_usize], meanwhile)));
    vec(does.prop_map(|(before, looks, act, meanwhile)| Does { before, looks, act, meanwhile }), 1..12)
}

// ---- somebody else, on both

/// What they do as it is done: by a path without links, where it can be done. `None`: it can't.
fn as_done(disk: &Disk, other: &Other) -> Option<Other> {
    let new = |path: &Path| Some(disk.real(path.parent()?).filter(|folder| disk.thing(folder).unwrap().kind == Kind::Folder)?.join(path.file_name()?));
    let at = |path: &Path| disk.itself(path).or_else(|| new(path));
    let kind = |path: &Path| disk.thing(path).map(|is| is.kind);
    let free = |path: &Path| at(path).filter(|path| kind(path).is_none());
    Some(match other {
        Other::Put(path, text) => Other::Put(at(path).filter(|path| matches!(kind(path), None | Some(Kind::File)))?, text.clone()),
        Other::PutAnew(path, text) => Other::PutAnew(at(path).filter(|path| kind(path) != Some(Kind::Folder))?, text.clone()),
        Other::Folder(path) => Other::Folder(free(path)?),
        Other::Link(path, to) => Other::Link(free(path)?, to),
        Other::Name(path, also) => Other::Name(at(path).filter(|path| kind(path) == Some(Kind::File))?, free(also)?),
        Other::Pipe(path) => Other::Pipe(free(path)?),
        Other::Rename(from, to) => {
            let (from, to) = (at(from)?, at(to)?);
            let (is, there) = (disk.thing(&from)?, disk.thing(&to));
            let can = !to.starts_with(&from) && !from.starts_with(&to) && there.is_none_or(|there| there.id != is.id);
            can.then_some(Other::Rename(from, to))?
        }
        Other::Delete(path) => Other::Delete(at(path).filter(|path| kind(path).is_some())?),
        Other::Mode(path, mode) => Other::Mode(at(path).filter(|path| matches!(kind(path), Some(Kind::File | Kind::Folder)))?, *mode),
    })
}
fn on_made(disk: &Disk, other: &Other) {
    match other {
        Other::Put(at, text) => disk.put(at, &**text),
        Other::PutAnew(at, text) => disk.put_anew(at, &**text),
        Other::Folder(at) => disk.folder(at),
        Other::Link(at, to) => disk.link(at, to),
        Other::Name(at, also) => disk.name(at, also),
        Other::Pipe(at) => disk.pipe(at),
        Other::Rename(from, to) => disk.rename(from, to),
        Other::Delete(at) => disk.delete(at),
        Other::Mode(at, mode) => disk.mode(at, *mode),
    }
}
fn on_real(root: &Path, other: &Other) {
    let in_root = |path: &Path| root.join(path.strip_prefix("/").unwrap());
    a_tick();
    // (nobody else's file has such a time, so that two that are as long always differ, and none is born after it)
    let put = |at: &Path, text: &str| {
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
        Other::Link(at, to) => with(at, &|at| std::os::unix::fs::symlink(if to.starts_with('/') { in_root(to.as_ref()) } else { to.into() }, at).unwrap()),
        Other::Name(at, also) => with(at, &|at| with(also, &|also| fs::hard_link(at, also).unwrap())),
        Other::Pipe(at) => with(at, &|at| assert!(std::process::Command::new("mkfifo").arg(at).status().unwrap().success())),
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

// ---- one side, and what it says

fn place_in(root: &Path, path: &Path) -> Option<Place> {
    Place::new(root.join(path.strip_prefix("/").unwrap()).to_str()?).ok()
}
struct Side<'a> {
    /// What is before each path. Nothing on the made-up disk.
    root: PathBuf,
    files: &'a dyn Fn() -> Box<dyn Files>,
    steps: Steps,
    /// What was seen, and what was in it.
    seen: Vec<(Item, Vec<Entry>)>,
    trashed: Vec<Trashed>,
    /// In the order in which they came.
    ids: Vec<Id>,
}
impl Side<'_> {
    /// A path as both say it.
    fn path(&self, path: &Path) -> String {
        masked(&format!("/{}", path.strip_prefix(&self.root).unwrap_or(path).display())).replace("//", "/")
    }
    fn thing(&mut self, is: &Thing) -> String {
        let n = self.ids.iter().position(|id| *id == is.id).unwrap_or_else(|| {
            self.ids.push(is.id);
            self.ids.len() - 1
        });
        let link = is.link.as_ref().map(|to| self.link(Path::new(to)));
        format!("{:?} {n}: {} bytes, {:o}, {} names, {link:?}, {}, {:?}", is.kind, is.size, is.mode, is.names, is.is_mount, is.sign_in)
    }
    fn link(&self, to: &Path) -> String {
        if to.is_absolute() { self.path(to) } else { to.display().to_string() }
    }
    fn item(&mut self, it: &Item) -> String {
        format!("{} {}", self.path(it.at.path()), self.thing(&it.is))
    }
    fn not(&self, not: &NotDone) -> String {
        format!("not done: {:?}, left {:?}", not.why, not.left.as_ref().map(|left| self.path(left.path())))
    }
    fn made(&mut self, made: Result<Item, NotDone>) -> String {
        match made {
            Ok(it) => {
                self.seen.push((it.clone(), vec![]));
                self.item(&it)
            }
            Err(not) => self.not(&not),
        }
    }

    /// Looks at something, and at all that is in it, to do something with it later.
    fn looks(&mut self, at: &Path) -> String {
        let Some(place) = place_in(&self.root, at) else { return "no place".into() };
        let mut files = (self.files)();
        let found = match files.at(&place, Last::Itself) {
            Ok(Found { real, is: Some(is) }) => Item { at: real, is },
            Ok(Found { real, is: None }) => return format!("nothing at {}", self.path(real.path())),
            Err(why) => return why.to_string(),
        };
        let listed = files.list(&found.at, &Reach { entries: 100, depth: 9, enters: &|_| true });
        let entries = if found.is.kind == Kind::Folder { listed.map(|listed| listed.entries).unwrap_or_default() } else { vec![] };
        let said = self.item(&found);
        self.seen.push((found, entries));
        said
    }
    /// What it says to that. `None`: the core was killed.
    fn act(&mut self, act: &Act, instead_of: &OnDisk) -> Option<String> {
        let mut files = (self.files)();
        let file = |text: &str, mode| NewFile { text: text.as_bytes().into(), mode };
        let root = self.root.clone();
        let place = |path: &Path| place_in(&root, path);
        until_killed(|| {
            let done = match act {
                Act::Nothing => return None,
                Act::Read(at, most, over) => match files.read(&place(at)?, *most, *over) {
                    Ok(read) => format!("{:?} {} {}", String::from_utf8(read.bytes), read.cut, self.item(&read.is)),
                    Err(why) => format!("no: {why}"),
                },
                Act::Save(at, text, _) => match files.save(&Save { to: place(at)?, text: text.as_bytes().into(), instead_of: instead_of.clone() }) {
                    Saved::Saved(stamp) => format!("saved {} {:o}", stamp.size, stamp.mode),
                    Saved::Untouched(Why::Failed(why)) => format!("not saved: {why}"),
                    Saved::Untouched(why) => format!("not saved: {why:?}"),
                    Saved::NotKept(stamp, why) => format!("saved {} {:o}, and not kept: {why}", stamp.size, stamp.mode),
                    Saved::KeptBeside(path, _) => format!("not saved, and {} is beside it", self.path(&path)),
                },
                Act::At(at, last) => match files.at(&place(at)?, *last) {
                    Ok(Found { real, is }) => format!("{} {:?}", self.path(real.path()), is.map(|is| self.thing(&is))),
                    Err(why) => format!("no: {why}"),
                },
                Act::List(at, entries, depth) => match files.list(&place(at)?, &Reach { entries: *entries, depth: *depth, enters: &|way| way.path() != Path::new("b") }) {
                    Ok(listed) => {
                        let entries: Vec<_> = listed.entries.iter().map(|entry| format!("\n  {} {} {:?}", entry.way.path().display(), self.thing(&entry.is), entry.inside)).collect();
                        format!("{} {:?}{}", self.item(&listed.folder), listed.inside, entries.concat())
                    }
                    Err(why) => format!("no: {why}"),
                },
                Act::Folder(at, mode) => {
                    let made = files.make(&place(at)?, &New::Folder(NewFolder { mode: *mode, files: vec![] }));
                    self.made(made)
                }
                Act::Folders(at) => {
                    let (made, ended) = folders_above(&mut *files, &place(at)?);
                    let made: Vec<_> = made.into_iter().map(|it| self.made(Ok(it))).collect();
                    ended.map_or_else(|not| format!("not all: {made:?} {}", self.not(&not)), |()| format!("{made:?}"))
                }
                Act::Filled(at, mode, texts) => {
                    let texts = texts.iter().map(|(way, text)| (Way::new(way).unwrap(), file(text, 0o666))).collect();
                    let made = files.make(&place(at)?, &New::Folder(NewFolder { mode: *mode, files: texts }));
                    self.made(made)
                }
                Act::File(at, text, mode) => {
                    let made = files.make(&place(at)?, &New::File(file(text, *mode)));
                    self.made(made)
                }
                Act::Link(at, to) => {
                    let to = if to.starts_with('/') { String::from(place(to.as_ref())?) } else { (*to).into() };
                    let made = files.make(&place(at)?, &New::Link(Words::new(&to)));
                    self.made(made)
                }
                Act::Move(which, to) => {
                    let made = files.move_to(&chosen(*which, &self.seen)?.0, &place(to)?);
                    self.made(made)
                }
                Act::Copy(which, to, without) => {
                    let (item, mut holds) = chosen(*which, &self.seen)?.clone();
                    if let Some(which) = without.filter(|_| !holds.is_empty()) {
                        holds.remove(usize::from(which) % holds.len());
                    }
                    let Copied { is, reached, missing, stopped } = files.copy(&item, &holds, &place(to)?);
                    let is = is.map_or("not there".into(), |it| self.item(&it));
                    format!("{is} {reached} of {}, {missing:?}, {stopped:?}", holds.len())
                }
                Act::Trash(which) => match files.trash(&chosen(*which, &self.seen)?.0) {
                    Ok(trashed) => {
                        let InTrash { item, note } = trashed.now.clone().unwrap();
                        // (its text has the path in it, so it isn't as long)
                        let note = note.map(|note| self.path(note.at.path()));
                        self.trashed.push(trashed);
                        format!("{} {note:?}", self.item(&item))
                    }
                    Err(not) => self.not(&not),
                },
                Act::BringBack(which) => {
                    let trashed = chosen(*which, &self.trashed)?;
                    let made = files.bring_back(trashed);
                    self.made(made)
                }
                Act::Remove(which, all) => match files.remove(&chosen(*which, &self.seen)?.0, if *all { Holding::Anything } else { Holding::Nothing }) {
                    Ok(()) => "removed".into(),
                    Err(not) => self.not(&not),
                },
            };
            Some(done)
        })
        .map(|done| done.unwrap_or_default())
    }
}
/// Without what is a different one each time.
fn masked(text: &str) -> String {
    text.split_inclusive(['/', '\n', ' '])
        .map(|part| match part.trim_end_matches(['/', '\n', ' ']) {
            name if is_unfinished(name.as_ref()) => part.replace(name, ".tmp-*"),
            date if date.starts_with("DeletionDate=") => part.replace(date, "DeletionDate=*"),
            _ => part.into(),
        })
        .collect()
}

/// [`Disk::tree`] of a folder of this machine, and where in it something is that was left half done.
fn tree_of(root: &Path, folder: &Path, lines: &mut Vec<String>, unfinished: &mut Vec<PathBuf>) {
    let mode = folder.metadata().unwrap().mode();
    set_mode(folder, 0o700);
    let mut names: Vec<_> = fs::read_dir(folder).unwrap().map(|entry| entry.unwrap().file_name()).collect();
    names.sort();
    for name in names {
        let at = folder.join(&name);
        let (is, way) = (at.symlink_metadata().unwrap(), at.strip_prefix(root).unwrap());
        let its = is.mode() & 0o7777;
        if is_unfinished(&name) {
            unfinished.push(Path::new("/").join(way));
        }
        if is.is_dir() {
            lines.push(line(way, Kind::Folder, its, ""));
            tree_of(root, &at, lines, unfinished);
        } else if is.is_symlink() {
            let to = fs::read_link(&at).unwrap();
            let to = to.strip_prefix(root).map_or(to.clone(), |way| Path::new("/").join(way));
            lines.push(line(way, Kind::Link, 0, to.to_str().unwrap()));
        } else if is.is_file() {
            set_mode(&at, 0o600);
            let text = String::from_utf8(fs::read(&at).unwrap()).unwrap();
            set_mode(&at, its);
            // (what the Trash says of where it was)
            lines.push(line(way, Kind::File, its, &text.replace(root.to_str().unwrap(), "")));
        } else {
            lines.push(line(way, Kind::Other, 0, ""));
        }
    }
    set_mode(folder, mode);
}

/// A folder of a test's own, which goes whatever is locked in it.
struct Root(tempfile::TempDir, PathBuf);
impl Root {
    fn new() -> Self {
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

/// What can come of an act, and each has to come of one.
const WORDS: [&str; 12] = ["Changed", "Taken", "NoFolder", "IntoItself", "NotEmpty", "Refused", "NoAccess", "Missing", "Stopped", "credentials", "More", "Passed"];
/// How often something happened, over all histories.
type Reached = std::collections::BTreeMap<String, usize>;

fn history(all: &[Does], reached: &mut Reached) -> Result<(), TestCaseError> {
    let folder = Root::new();
    let root = &folder.1;
    let disk = Disk::default();
    if root.join("W").exists() {
        disk.ignores_case();
    }
    let steps = Steps::default();
    let (on_disk, on_system) = (|| Box::new(disk.files()) as Box<dyn Files>, || Box::new(real(&root.join("home/ada"), &steps)) as Box<dyn Files>);
    let side = |root: &Path, files, steps: &Steps| Side { root: root.into(), files, steps: steps.clone(), seen: vec![], trashed: vec![], ids: vec![] };
    let mut made = side("/".as_ref(), &on_disk, disk.steps());
    let mut system = side(root, &on_system, &steps);
    let both = |other: &Other| {
        if let Some(other) = as_done(&disk, other) {
            on_made(&disk, &other);
            on_real(root, &other);
        }
    };
    for other in [Other::Folder("/w/a".into()), Other::Put("/w/a/a".into(), "one".into()), Other::Put("/w/b".into(), "two".into()), Other::Folder("/home/ada/.codex".into())] {
        both(&other);
    }
    both(&Other::Put(SIGN_IN.into(), "secret".into()));
    for Does { before, looks, act, meanwhile } in all {
        before.iter().for_each(both);
        prop_assert_eq!(made.looks(looks), system.looks(looks));
        let instead_of = match act {
            Act::Save(at, _, Some(true)) => testing::on_disk(disk.get(at).as_deref()),
            Act::Save(_, _, Some(false)) => OnDisk::File(DiskHas { hash: Sha256([7; 32]) }),
            _ => testing::on_disk(None),
        };
        // (what somebody can do then, the made-up disk says)
        let done = std::rc::Rc::new(std::cell::RefCell::new(None));
        match meanwhile.clone() {
            None => {}
            Some((after, Meanwhile::Does(mut other))) => {
                if let (Other::Mode(at, mode), true) = (&mut other, cfg!(target_vendor = "apple")) {
                    *mode |= if disk.real(at).is_some_and(|at| disk.thing(at).unwrap().kind == Kind::Folder) { 0o100 } else { 0 };
                }
                let then = done.clone();
                disk.meanwhile(after, move |disk| {
                    *then.borrow_mut() = as_done(disk, &other);
                    then.borrow().iter().for_each(|other| on_made(disk, other));
                });
                let (then, root) = (done.clone(), root.clone());
                steps.meanwhile(after, move || then.borrow().iter().for_each(|other| on_real(&root, other)));
            }
            Some((after, Meanwhile::Stops)) => [&made.steps, &system.steps].iter().for_each(|steps| steps.stops(after)),
            Some((after, Meanwhile::Dies)) => [&made.steps, &system.steps].iter().for_each(|steps| steps.dies(after)),
        }
        let said = made.act(act, &instead_of);
        a_tick();
        let real_said = system.act(act, &instead_of);
        prop_assert_eq!(&said, &real_said, "{:?}", act);
        prop_assert_eq!(disk.steps().all_happened(), steps.all_happened(), "one of them did more");
        let name = |it: &dyn std::fmt::Debug| format!("{it:?}").split(['(', ' ']).next().unwrap().to_owned();
        let is_done = said.as_ref().is_some_and(|said| !said.is_empty() && !said.starts_with("no"));
        *reached.entry(format!("{} {}", name(act), if is_done { "done" } else { "not" })).or_default() += 1;
        if let (Some((_, what)), true) = (meanwhile, steps.all_happened()) {
            *reached.entry(format!("{} {}", name(act), name(what))).or_default() += 1;
        }
        for word in WORDS {
            if said.as_ref().is_some_and(|said| said.contains(word)) {
                *reached.entry(word.into()).or_default() += 1;
            }
        }
        [disk.steps(), &steps].iter().for_each(|steps| steps.forget());

        let (mut lines, mut unfinished) = (vec![], vec![]);
        tree_of(root, root, &mut lines, &mut unfinished);
        let (mut lines, mut made_lines): (Vec<_>, Vec<_>) = (lines.iter().map(|line| masked(line)).collect(), disk.tree("/").iter().map(|line| masked(line)).collect());
        lines.sort();
        made_lines.sort();
        prop_assert_eq!(made_lines, lines, "after {:?}", act);
        // What a kill left goes, as at a core's beginning. (Two of them would be in another order on each side.)
        for at in unfinished {
            freely(root, &root.join(at.strip_prefix("/").unwrap()), &|| remove(&root.join(at.strip_prefix("/").unwrap())));
        }
        sweep(&disk);
    }
    Ok(())
}

fn sweep(disk: &Disk) {
    let left = |(at, ..): &(PathBuf, Thing, Vec<u8>)| at.file_name().is_some_and(is_unfinished);
    while let Some((at, ..)) = disk.all().into_iter().find(left) {
        disk.delete(at);
    }
}

// ---- what the acts promise, whatever happens

/// Each thing with its paths, and its text.
type All = std::collections::BTreeMap<Id, (Vec<PathBuf>, Thing, Vec<u8>)>;
fn all(disk: &Disk) -> All {
    let mut all = All::new();
    disk.all().into_iter().for_each(|(at, is, text)| all.entry(is.id).or_insert((vec![], is, text)).0.push(at));
    all
}
/// Whatever somebody else does meanwhile (without taking anything away), and wherever it is cancelled or killed: nothing goes that
/// the act didn't name, nothing is changed or written over, and what was named is where the answer says.
fn harms_nobody(steps: &[Does], reached: &mut Reached) -> Result<(), TestCaseError> {
    let disk = Disk::default();
    let on_disk = || Box::new(disk.files()) as Box<dyn Files>;
    let mut side = Side { root: "/".into(), files: &on_disk, steps: disk.steps().clone(), seen: vec![], trashed: vec![], ids: vec![] };
    for (at, text) in [("/w/a/a", "one"), ("/w/b", "two"), (SIGN_IN, "secret")] {
        disk.put(at, text);
    }
    for Does { before, looks, act, meanwhile } in steps {
        before.iter().filter_map(|other| as_done(&disk, other)).for_each(|other| on_made(&disk, &other));
        side.looks(looks);
        let is = |path: &Path| disk.thing(path).map(|is| is.id);
        // what it names, with all that is in it, and where that goes
        let (named, to) = match act {
            Act::Move(which, to) | Act::Copy(which, to, _) => (chosen(*which, &side.seen).map(|(item, _)| item.clone()), Some(to.clone())),
            Act::Trash(which) => (chosen(*which, &side.seen).map(|(item, _)| item.clone()), Some("/home/ada/.local/share/Trash".into())),
            Act::Remove(which, _) => (chosen(*which, &side.seen).map(|(item, _)| item.clone()), None),
            Act::BringBack(which) => chosen(*which, &side.trashed).map(|it| (Some(it.now.clone().unwrap().item), Some(it.was.path().into()))).unwrap_or_default(),
            Act::Folder(to, _) | Act::Filled(to, ..) | Act::File(to, ..) | Act::Link(to, _) | Act::Save(to, ..) => (None, Some(to.clone())),
            Act::Folders(to) => (None, Some(to.clone())),
            Act::Nothing | Act::Read(..) | Act::At(..) | Act::List(..) => (None, None),
        };
        let named = named.filter(|item| is(item.at.path()) == Some(item.is.id));
        let is_named = |path: &Path| named.as_ref().is_some_and(|item| path.starts_with(item.at.path()));
        let replaced = if let Act::Save(at, ..) = act { disk.real(at) } else { None };
        let was = all(&disk);
        let instead_of = if let Act::Save(at, _, Some(true)) = act { testing::on_disk(disk.get(at).as_deref()) } else { testing::on_disk(None) };

        let done = std::rc::Rc::new(std::cell::RefCell::new(None));
        match meanwhile.clone() {
            None => {}
            Some((after, Meanwhile::Does(other))) if !matches!(other, Other::Delete(_) | Other::Rename(..) | Other::PutAnew(..)) => {
                let then = done.clone();
                disk.meanwhile(after, move |disk| {
                    *then.borrow_mut() = as_done(disk, &other);
                    then.borrow().iter().for_each(|other| on_made(disk, other));
                });
            }
            Some((after, Meanwhile::Dies)) => disk.steps().dies(after),
            Some((after, _)) => disk.steps().stops(after),
        }
        let said = side.act(act, &instead_of);
        disk.steps().forget();
        let (now, other) = (all(&disk), done.take());
        let at_other = |path: &Path| {
            other.as_ref().is_some_and(
                |(Other::Put(at, _)
                 | Other::PutAnew(at, _)
                 | Other::Folder(at)
                 | Other::Link(at, _)
                 | Other::Name(_, at)
                 | Other::Pipe(at)
                 | Other::Rename(_, at)
                 | Other::Delete(at)
                 | Other::Mode(at, _))| at == path,
            )
        };
        let undone = said.as_deref().is_some_and(|said| said.starts_with("not ") && said.ends_with("left None"));
        let into = |path: &Path| to.as_ref().is_some_and(|to| path.starts_with(to) || path.starts_with(disk.real(to).unwrap_or_default()));
        let is_aside = |path: &Path| path.iter().any(is_unfinished);

        for (id, (paths, thing, text)) in &was {
            let Some((new_paths, new, new_text)) = now.get(id) else {
                let may_go = match act {
                    Act::Remove(..) => is_named(&paths[0]) && !undone,
                    Act::Save(..) => replaced.as_ref() == Some(&paths[0]),
                    Act::BringBack(_) => paths[0].extension().is_some_and(|end| end == "trashinfo") && !undone,
                    _ => false,
                };
                prop_assert!(may_go, "{:?} is gone after {:?}: {:?}", paths, act, said);
                *reached.entry("gone".into()).or_default() += 1;
                continue;
            };
            let is_theirs = paths.iter().any(|path| at_other(path));
            prop_assert!(new_text == text || is_theirs, "{:?} has another text after {:?}: {:?}", paths, act, said);
            let was_unlocked = matches!(act, Act::Remove(..)) && is_named(&paths[0]) && !undone;
            prop_assert!(new.mode == thing.mode || is_theirs || was_unlocked, "{:?} has other permissions after {:?}: {:?}", paths, act, said);
            for path in paths.iter().filter(|path| !new_paths.contains(path)) {
                let may_move = matches!(act, Act::Move(..) | Act::Trash(_) | Act::BringBack(_) | Act::Remove(..)) && is_named(path) && !undone;
                let is_replaced = replaced.as_ref() == Some(path);
                prop_assert!(may_move || is_replaced, "{:?} isn't there after {:?}: {:?}", path, act, said);
                // (another name of a file that is removed stays)
                prop_assert!(
                    is_replaced || matches!(act, Act::Remove(..)) || new_paths.iter().any(|path| into(path) || is_aside(path)),
                    "{:?} is at {:?} after {:?}: {:?}",
                    path,
                    new_paths,
                    act,
                    said
                );
                *reached.entry("moved".into()).or_default() += 1;
            }
        }
        for (paths, thing, text) in now.iter().filter(|(id, _)| !was.contains_key(id)).map(|(_, it)| it) {
            let path = paths.iter().find(|path| !at_other(path)).unwrap_or(&paths[0]);
            // (its folders stay, the note of something that didn't go doesn't)
            let is_trash = path.starts_with("/home/ada/.local") && matches!(act, Act::Trash(_)) && (!undone || thing.kind == Kind::Folder);
            // (the folders above one that is made count one by one)
            let is_above = matches!(act, Act::Folders(to) if disk.real(path).is_some_and(|path| to.starts_with(path)) || thing.kind == Kind::Folder);
            prop_assert!(at_other(path) || is_trash || is_above || (!undone && (into(path) || (said.is_none() && is_aside(path)))), "{:?} is new after {:?}: {:?}", path, act, said);
            // a copy is of what was there. (One that was killed can be half, or open to nobody else yet)
            if let (Act::Copy(..), Some(item), Some(to), false) = (act, &named, &to, at_other(path)) {
                let of = path.strip_prefix(disk.real(to.parent().unwrap()).unwrap().join(to.file_name().unwrap())).unwrap();
                let of = if of == Path::new("") { item.at.path().into() } else { item.at.path().join(of) };
                let Some((its, was, was_text)) = was.values().find(|(paths, ..)| paths.contains(&of)) else { return Err(TestCaseError::fail(format!("{path:?} is a copy of nothing"))) };
                prop_assert!(was.kind == thing.kind && was.link == thing.link, "{:?} is another thing than {:?}", path, was);
                let is_whole = was_text == text && (was.mode & 0o777 == thing.mode || its.iter().any(|path| at_other(path)));
                prop_assert!(said.is_none() || is_whole, "{:?} isn't a copy: {:?}", path, said);
                *reached.entry("copied".into()).or_default() += 1;
            }
        }
        if said.is_some() {
            let left = now.values().flat_map(|(paths, ..)| paths).any(|path| path.file_name().is_some_and(is_unfinished));
            prop_assert!(!left || said.as_ref().is_some_and(|said| said.contains("left Some")), "{:?} left something and says {:?}", act, said);
        }
        sweep(&disk);
    }
    Ok(())
}
/// The last look is never the very moment of the change. So what was moved is looked at once more, and goes back.
#[test]
fn whoever_is_faster_keeps_theirs() {
    for act in [Act::Move(None, "/w/c".into()), Act::Trash(None), Act::Remove(None, true)] {
        for (after, theirs) in (0..).flat_map(|after| [(after, "/w/a"), (after, "/w/b")]) {
            let disk = Disk::default();
            let on_disk = || Box::new(disk.files()) as Box<dyn Files>;
            let mut side = Side { root: "/".into(), files: &on_disk, steps: disk.steps().clone(), seen: vec![], trashed: vec![], ids: vec![] };
            disk.put("/w/a/a", "ours");
            disk.put("/w/b", "ours");
            disk.meanwhile(after, move |disk| {
                disk.real(theirs).inspect(|_| disk.delete(theirs));
                disk.put(theirs, "theirs");
            });
            side.looks(theirs.as_ref());
            let said = side.act(&act, &testing::on_disk(None)).unwrap();
            if !disk.steps().all_happened() {
                assert!(after > 0 && !said.starts_with("not"), "{act:?} {after}: {said}");
                break;
            }
            assert_eq!(disk.get(theirs).as_deref(), Some(&b"theirs"[..]), "{act:?} {after}: {said}");
            assert!(after > 0 || !matches!(act, Act::Move(..)) || said == "not done: Changed, left None", "{act:?}: {said}");
        }
    }
}
#[test]
fn an_act_harms_nothing_that_it_does_not_name() {
    let reached = random(500, harms_nobody);
    assert!(["gone", "moved", "copied"].iter().all(|what| reached.contains_key(*what)), "{reached:?}");
}

// ---- the same on both

/// Each act, and each thing that can happen right before each of its changes.
#[test]
fn whatever_happens_in_the_middle_of_an_act_the_two_say_the_same() {
    rustix::process::umask(0o022.into());
    let new = || PathBuf::from("/w/c");
    let acts = [
        ("/w/a", Act::Folder(new(), 0o777)),
        ("/w/a", Act::Folders("/w/new/er/a".into())),
        ("/w/a", Act::Filled(new(), 0o777, vec![("a", "one".into()), ("b/c", "two".into())])),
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
        Other::Mode("/w/a".into(), 0),
        Other::Mode("/w".into(), 0o500),
        Other::Mode("/w".into(), 0),
    ];
    let meanwhile: Vec<_> = others.into_iter().map(Meanwhile::Does).chain([Meanwhile::Stops, Meanwhile::Dies]).collect();
    let all: Vec<_> = acts.iter().flat_map(|act| meanwhile.iter().map(move |what| (act, what))).collect();
    let one = |(((looks, act), what), reached): (&((&str, Act), Meanwhile), &mut Reached)| {
        // (until it comes no more so far)
        for after in 0.. {
            let does = |act, meanwhile| Does { before: vec![], looks: looks.into(), act, meanwhile };
            let before = matches!(act, Act::BringBack(_)).then(|| does(Act::Trash(None), None));
            let all: Vec<_> = before.into_iter().chain([does(act.clone(), Some((after, what.clone())))]).collect();
            let count = |reached: &Reached| reached.iter().filter(|(key, _)| [" Does", " Stops", " Dies"].iter().any(|end| key.ends_with(end))).map(|(_, times)| times).sum::<usize>();
            let was = count(reached);
            history(&all, reached).unwrap_or_else(|why| panic!("{why}\n{all:#?}"));
            if count(reached) == was {
                assert!(after > 0, "{act:?} has no change");
                break;
            }
        }
    };
    let next = std::sync::atomic::AtomicUsize::new(0);
    on_threads(|| {
        let mut reached = Reached::new();
        while let Some(((looks, act), what)) = all.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) {
            one((&((*looks, act.clone()), (*what).clone()), &mut reached));
        }
        reached
    });
}
/// So many histories on each thread, or more if `PROPTEST_CASES` says so.
fn random(histories_each: u32, one: impl Fn(&[Does], &mut Reached) -> Result<(), TestCaseError> + Sync) -> Reached {
    on_threads(|| {
        let config = ProptestConfig { failure_persistence: None, max_shrink_time: 40_000, ..ProptestConfig::default() };
        let mut runner = TestRunner::new(ProptestConfig { cases: config.cases.max(histories_each), ..config });
        let reached = std::cell::RefCell::new(Reached::new());
        match runner.run(&histories(), |all| one(&all, &mut reached.borrow_mut())) {
            Ok(()) => reached.into_inner(),
            Err(TestError::Fail(why, all)) => panic!("{why}\n{all:#?}"),
            Err(why) => panic!("{why}"),
        }
    })
}
/// All that was reached.
fn on_threads(one: impl Fn() -> Reached + Sync) -> Reached {
    let all = std::thread::scope(|scope| {
        let threads: Vec<_> = (0..THREADS).map(|_| scope.spawn(&one)).collect();
        threads.into_iter().map(|thread| thread.join().unwrap_or_else(|why| std::panic::resume_unwind(why))).collect::<Vec<_>>()
    });
    let mut reached = Reached::new();
    all.into_iter().flatten().for_each(|(what, times)| *reached.entry(what).or_default() += times);
    println!("{reached:#?}");
    reached
}

#[test]
fn the_made_up_disk_does_what_this_machines_does() {
    rustix::process::umask(0o022.into());
    let reached = random(HISTORIES, history);
    for act in ["Read", "Save", "At", "List", "Folder", "Folders", "Filled", "File", "Link", "Move", "Copy", "Trash", "BringBack", "Remove"] {
        assert!(reached.contains_key(&format!("{act} done")) && reached.contains_key(&format!("{act} not")), "{act}: {reached:?}");
    }
    for word in WORDS {
        assert!(reached.contains_key(word), "{word}: {reached:?}");
    }
}

// ---- what the random steps don't show

/// As a domain does it: it looks, decides, and names what it means. (docs/plans/rust-core-engine.md has it as the example.)
#[derive(Debug, PartialEq)]
struct PutAway {
    what: Place,
    into: Place,
}
impl Work for PutAway {
    type Made = Result<Item, NotDone>;
    const POOL: Pool = Pool::Files;
    const EFFECT: Effect = Effect::Writes;
    const AT_MOST: Duration = Duration::from_secs(10);
    fn work(self, outside: &mut dyn Outside) -> Result<Self::Made, Refusal> {
        let files = outside.files();
        let Found { real, is: Some(is) } = files.at(&self.what, Last::Itself)? else {
            return Err(Refusal::new(ErrorCode::NotFound, format!("{} isn't there.", self.what.name())));
        };
        let into = files.at(&self.into, Last::Followed)?.real;
        let to = into.inside(real.name()).expect("a name");
        let (_, folders) = folders_above(files, &to);
        Ok(folders.and_then(|()| files.move_to(&Item { at: real, is }, &to)))
    }
}
impl PutAway {
    fn new(home: &Path) -> Self {
        let place = |name: &str| Place::new(home.join(name).to_str().unwrap()).unwrap();
        Self { what: place("a.md"), into: place("old/2026") }
    }
}
/// What became of it goes to the core, which goes on with it.
#[derive(Debug, Clone, PartialEq)]
struct IsAway;
impl Step for IsAway {
    type Came = Result<Item, NotDone>;
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Self::Came, Refusal>) -> Outcome<Done> {
        cx.model.probe.set("put away", &came.map_or_else(|why| why.to_string(), |made| made.map_or_else(|not| format!("{:?}", not.why), |it| it.at.name().into())));
        Ok(Done {}.into())
    }
}
impl Unasked for IsAway {
    fn still(&self, _: &Cx<'_>) -> bool {
        true
    }
}
#[test]
fn a_domains_work_runs_on_both() {
    let disk = Disk::default();
    disk.put("/home/ada/a.md", "text");
    let made = PutAway::new("/home/ada".as_ref()).work(&mut a_worker(disk.files())).unwrap().unwrap();
    assert_eq!((made.at.name(), disk.tree("/home/ada")), ("a.md", ["old/ 755", "old/2026/ 755", "old/2026/a.md 644: text"].map(String::from).to_vec()));

    let folder = Root::new();
    let home = folder.1.join("home/ada");
    fs::write(home.join("a.md"), "text").unwrap();
    // somebody else has the name first, on the system's own disk
    let (steps, theirs) = (Steps::default(), home.join("old/2026/a.md"));
    fs::create_dir_all(theirs.parent().unwrap()).unwrap();
    let there = theirs.clone();
    steps.meanwhile(0, move || fs::write(there, "theirs").unwrap());
    let not = PutAway::new(&home).work(&mut a_worker(real(&home, &steps))).unwrap().unwrap_err();
    assert_eq!((not.why, not.left), (Hitch::Taken, None));
    assert_eq!((fs::read(&theirs).unwrap(), fs::read(home.join("a.md")).unwrap()), (b"theirs".to_vec(), b"text".to_vec()));
}
/// In a core: nobody hears of a job in whose middle the core was killed, and the disk is as that left it.
#[test]
fn a_core_that_is_killed_in_the_middle_of_a_job_leaves_the_disk_as_it_is() {
    let mut desk = Desk::new();
    let disk = desk.there.0.borrow().files.clone();
    let begin = |desk: &mut Desk| desk.does(|cx| cx.begin(on::work(PutAway::new("/w".as_ref())), IsAway).unwrap());
    disk.put("/w/a.md", "text");
    begin(&mut desk);
    disk.meanwhile(0, |disk| disk.steps().dies(0)); // (in its first act, and then before the second one)
    desk.works("PutAway");
    assert_eq!((disk.tree("/w"), row(&desk, "put away")), (["a.md 644: text", "old/ 755"].map(String::from).to_vec(), None));
    begin(&mut desk);
    desk.works("PutAway");
    assert_eq!((disk.tree("/w").len(), row(&desk, "put away").as_deref()), (3, Some("a.md")));
}

fn place(path: &str) -> Place {
    Place::new(path).unwrap()
}
fn item(disk: &Disk, path: &str) -> Item {
    Item { at: place(path), is: disk.thing(path).unwrap() }
}
fn holds(disk: &Disk, path: &str) -> Vec<Entry> {
    disk.files().list(&place(path), &Reach { entries: 100, depth: 9, enters: &|_| true }).unwrap().entries
}
const WHOLE: Reach<'static> = Reach { entries: usize::MAX, depth: 0, enters: &|_| true };

#[test]
fn a_full_disk_ends_an_act_and_is_no_half_of_it() {
    let disk = Disk::default();
    for (name, text) in [("a", "123"), ("b", "1234567890"), ("c", "1")] {
        disk.put(format!("/w/from/{name}"), text);
    }
    let from = item(&disk, "/w/from");
    disk.has_room(Some(10)); // the folder, `a` and a part of `b`
    let copied = disk.files().copy(&from, &holds(&disk, "/w/from"), &place("/w/to"));
    assert_eq!((copied.reached, &copied.missing[..], copied.stopped, copied.is.is_some()), (1, &[][..], Some(Hitch::Full), true));
    assert_eq!(disk.tree("/w/to"), ["a 644: 123"]);

    let was = disk.tree("/");
    disk.has_room(Some(5));
    let texts = ["a", "b"].map(|way| (Way::new(way).unwrap(), NewFile { text: b"123".to_vec().into(), mode: 0o666 }));
    let not = disk.files().make(&place("/w/new"), &New::Folder(NewFolder { mode: 0o777, files: texts.into() })).unwrap_err();
    let save = Save { to: place("/w/from/a"), text: b"1234567890".to_vec().into(), instead_of: testing::on_disk(Some(b"123")) };
    let saved = disk.files().save(&save);
    assert!((not.why, not.left) == (Hitch::Full, None) && matches!(&saved, Saved::Untouched(Why::Failed(_))), "{saved:?}");
    assert_eq!(disk.tree("/"), was);
    // what was taken away left its room
    disk.has_room(Some(0));
    disk.files().remove(&item(&disk, "/w/to"), Holding::Anything).unwrap();
    assert!(disk.files().make(&place("/w/d"), &New::File(NewFile { text: b"1234".to_vec().into(), mode: 0o666 })).is_ok());
}

/// Only a copy gets there. And nothing is removed in which one is mounted.
#[test]
fn another_disk_is_another_disk() {
    let disk = Disk::default();
    disk.put("/w/a", "text");
    disk.mount("/w/disk/usb");
    disk.put("/w/disk/usb/b", "theirs");
    let was = disk.tree("/");
    let mut files = disk.files();
    let usb = files.at(&place("/w/disk/usb"), Last::Itself).unwrap().is.unwrap();
    assert!(usb.is_mount && usb.id.dev != disk.thing("/w/a").unwrap().id.dev);
    let not = |done: Result<(), NotDone>| done.map_err(|not| (not.why, not.left));
    let other = Err((Hitch::OtherDisk, None));
    assert_eq!(not(files.move_to(&item(&disk, "/w/a"), &place("/w/disk/usb/a")).map(drop)), other);
    assert_eq!(not(files.trash(&item(&disk, "/w/disk/usb/b")).map(drop)), other);
    assert_eq!(not(files.remove(&item(&disk, "/w/disk"), Holding::Anything)), other);
    assert_eq!(not(files.remove(&item(&disk, "/w/disk/usb"), Holding::Anything)), other);
    disk.delete("/home/ada/.local"); // (the Trash, which was made)
    assert_eq!(disk.tree("/"), was);
    assert!(files.copy(&item(&disk, "/w/a"), &[], &place("/w/disk/usb/a")).stopped.is_none());
    assert_eq!(disk.get("/w/disk/usb/a").unwrap(), b"text");
}
/// The same on this machine, where it has two disks that a test may use.
#[test]
#[cfg(target_os = "linux")]
fn another_disk_is_another_disk_here_too() {
    let (folder, other) = (Root::new(), tempfile::tempdir_in("/dev/shm").unwrap());
    let mut files = real(&folder.1.join("home/ada"), &Steps::default());
    let at = |path: &Path| Place::new(path.to_str().unwrap()).unwrap();
    assert!(files.at(&at("/proc".as_ref()), Last::Itself).unwrap().is.unwrap().is_mount);
    let mounted: Vec<_> = files.list(&at("/".as_ref()), &WHOLE).unwrap().entries.into_iter().filter(|entry| entry.is.is_mount).map(|entry| entry.way.text().unwrap().to_owned()).collect();
    assert!(mounted.contains(&"proc".into()) && !mounted.contains(&"etc".into()), "{mounted:?}");
    if folder.1.metadata().unwrap().dev() == other.path().metadata().unwrap().dev() {
        return; // (it has only the one)
    }
    let theirs = at(&other.path().join("a"));
    fs::write(theirs.path(), "text").unwrap();
    let item = Item { is: files.at(&theirs, Last::Itself).unwrap().is.unwrap(), at: theirs };
    assert_eq!(files.move_to(&item, &at(&folder.1.join("w/a"))).unwrap_err().why, Hitch::OtherDisk);
    assert_eq!(files.trash(&item).unwrap_err().why, Hitch::OtherDisk);
    assert!(files.copy(&item, &[], &at(&folder.1.join("w/a"))).stopped.is_none() && item.at.path().exists());
}

/// Then only the user can bring it back, and nobody says that Deckhand could.
#[test]
fn a_trash_can_keep_to_itself_where_something_is() {
    let disk = Disk::default();
    disk.trash_says_nothing();
    disk.put("/w/a", "text");
    let trashed = disk.files().trash(&item(&disk, "/w/a")).unwrap();
    assert_eq!((trashed.was.clone(), &trashed.now, disk.get("/w/a")), (place("/w/a"), &None, None));
    assert_eq!(disk.files().bring_back(&trashed).unwrap_err().why, Hitch::Missing);
    assert!(disk.all().iter().any(|(_, _, text)| text == b"text"), "it is in the Trash");
}

/// On most disks of a Mac, `Notes.md` is there if `notes.md` is. (The random steps show it on a Mac's own.)
#[test]
fn a_name_can_be_written_in_another_way() {
    let disk = Disk::default();
    disk.ignores_case();
    disk.put("/w/notes.md", "text");
    let mut files = disk.files();
    let notes = item(&disk, "/w/notes.md");
    disk.steps().stops(1);
    let not = files.move_to(&notes, &place("/w/Notes.md")).unwrap_err();
    assert_eq!((not.why, not.left, disk.tree("/w")), (Hitch::Stopped, None, vec!["notes.md 644: text".into()]), "it goes back");
    disk.steps().is_cancelled(false);
    files.move_to(&notes, &place("/w/Notes.md")).unwrap();
    assert_eq!(disk.tree("/w"), ["Notes.md 644: text"]);
    // somebody else's hands take it for the same, too
    disk.put_anew("/w/NOTES.md", "new");
    assert_eq!(disk.tree("/w"), ["Notes.md 644: new"]);
    disk.rename("/w/notes.md", "/w/a.md");
    disk.rename("/w/A.md", "/w/Notes.md");
    assert_eq!(disk.tree("/w"), ["Notes.md 644: new"]);
    // but another name of the same file is a name
    disk.name("/w/Notes.md", "/w/b");
    let not = files.move_to(&item(&disk, "/w/Notes.md"), &place("/w/B")).unwrap_err();
    assert_eq!((not.why, disk.tree("/w").len()), (Hitch::Taken, 2));
}

/// A large file goes in pieces, and whoever cancels waits for one of them at most. No half of it is left.
#[test]
fn a_large_file_can_be_stopped() {
    let (disk, folder, steps) = (Disk::default(), Root::new(), Steps::default());
    let text = "0123456789abcdef".repeat(200_000); // three pieces and a bit
    disk.put("/w/a", &*text);
    fs::write(folder.1.join("w/a"), &text).unwrap();
    let one = |files: &mut dyn Files, steps: &Steps, root: &Path| {
        let at = |name: &str| Place::new(root.join("w").join(name).to_str().unwrap()).unwrap();
        let is = files.at(&at("a"), Last::Itself).unwrap().is.unwrap();
        let mut said = vec![];
        for after in [1, 2, 4, 9] {
            steps.stops(after);
            let Copied { is, stopped, .. } = files.copy(&Item { at: at("a"), is: is.clone() }, &[], &at("b"));
            said.push((is.map(|it| it.is.size), stopped));
            steps.forget();
        }
        said
    };
    let stopped = (None, Some(Hitch::Stopped));
    let wanted = [stopped, stopped, stopped, (Some(text.len() as u64), None)];
    assert_eq!(one(&mut disk.files(), disk.steps(), "/".as_ref()), wanted);
    assert_eq!(one(&mut real(&folder.1.join("home/ada"), &steps), &steps, &folder.1), wanted);
    assert!(disk.get("/w/b").unwrap() == text.as_bytes() && fs::read(folder.1.join("w/b")).unwrap() == text.as_bytes());
}

/// However many there are, a list has the first ones, and says that there are more.
#[test]
fn a_folder_with_very_many_names_is_listed_as_far_as_was_asked() {
    let folder = Root::new();
    (0..3000).for_each(|n| fs::write(folder.1.join(format!("w/{:04}", n * 7919 % 3000)), "").unwrap());
    let mut files = real(&folder.1.join("home/ada"), &Steps::default());
    let listed = files.list(&Place::new(folder.1.join("w").to_str().unwrap()).unwrap(), &Reach { entries: 10, ..WHOLE }).unwrap();
    let names: Vec<_> = listed.entries.iter().map(|entry| entry.way.text().unwrap()).collect();
    assert_eq!((listed.inside, names), (Inside::More, vec!["0000", "0001", "0002", "0003", "0004", "0005", "0006", "0007", "0008", "0009"]));
}
