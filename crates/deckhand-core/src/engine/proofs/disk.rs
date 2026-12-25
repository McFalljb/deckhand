//! The made-up disk does what this machine's does: the same random steps on both, and after each of them the same answer and the
//! same tree. In between, somebody else works on it, the job is cancelled, or the core is killed: on both at the same place.
//!
//! **What differs, and stays so:**
//! - The numbers of things, and all times. (Here each number of one side has to be the same one of the other, always.)
//! - Linux gives a new thing the number of one that is gone. If that is so in one tick of its clock (up to 4 ms), a folder or a
//!   link is taken for the one before it. The made-up disk gives each number once.
//! - A Mac doesn't rename a folder that the user can't write to, wherever it goes. Linux and the made-up disk refuse that only if
//!   it gets into another folder.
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
    command::files::{DiskHas, OnDisk},
    text::Sha256,
};
use proptest::{
    collection::vec,
    option,
    prelude::*,
    sample::select,
    test_runner::{TestError, TestRunner},
};

use crate::{
    engine::{
        io::{Save, files::*},
        testing,
        testing::disk::{Disk, Steps, line, real, until_killed},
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
    let at = |path: &Path| Some(disk.real(path.parent()?).filter(|folder| disk.thing(folder).unwrap().kind == Kind::Folder)?.join(path.file_name()?));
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
    // (nobody else's file has such a time, so that two that are as long always differ)
    let put = |at: &Path, text: &str| {
        fs::write(at, text).unwrap();
        thread_local!(static TIMES: std::cell::Cell<u64> = const { std::cell::Cell::new(0) });
        TIMES.set(TIMES.get() + 1);
        fs::File::options().write(true).open(at).unwrap().set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000 + TIMES.get())).unwrap();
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
        Other::Pipe(at) => with(at, &|at| rustix::fs::mknodat(rustix::fs::CWD, at, rustix::fs::FileType::Fifo, 0o644.into(), 0).unwrap()),
        Other::Rename(from, to) => with(from, &|from| {
            with(to, &|to| {
                remove(to);
                // (a Mac's needs it, and a folder that gets another one above it)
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
            Some((after, Meanwhile::Does(other))) => {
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
        while let Some(at) = disk.unfinished() {
            disk.delete(at);
        }
    }
    Ok(())
}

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
    let reached = on_threads(|| {
        let mut runner = TestRunner::new(ProptestConfig { cases: HISTORIES, failure_persistence: None, max_shrink_time: 40_000, ..ProptestConfig::default() });
        let reached = std::cell::RefCell::new(Reached::new());
        match runner.run(&histories(), |all| history(&all, &mut reached.borrow_mut())) {
            Ok(()) => reached.into_inner(),
            Err(TestError::Fail(why, all)) => panic!("{why}\n{all:#?}"),
            Err(why) => panic!("{why}"),
        }
    });
    for act in ["Read", "Save", "At", "List", "Folder", "Folders", "Filled", "File", "Link", "Move", "Copy", "Trash", "BringBack", "Remove"] {
        assert!(reached.contains_key(&format!("{act} done")) && reached.contains_key(&format!("{act} not")), "{act}: {reached:?}");
    }
    for word in WORDS {
        assert!(reached.contains_key(word), "{word}: {reached:?}");
    }
}
