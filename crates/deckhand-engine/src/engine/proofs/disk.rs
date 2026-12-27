//! Files and folders: what the acts promise, and that the made-up disk does what this machine's does.
//!
//! - [`harms`]: whatever happens in the middle of an act, nothing is lost and its answer is true. It knows nothing of the acts.
//! - [`same`]: the same steps on both disks, and the same comes of them. It has the list of what differs.
//! - [`single`]: what those two don't show.
//!
//! This has the steps: what somebody asks for, and what others do.

mod harms;
mod same;
mod single;

use std::{
    ffi::{OsStr, OsString},
    hash::{BuildHasher, RandomState},
    os::unix::ffi::{OsStrExt, OsStringExt},
    path::{Path, PathBuf},
};

use deckhand_files::{read::Stamp, save::Why, tree::is_unfinished};
use deckhand_protocol::{
    command::files::{DiskHas, OnDisk},
    error::Refusal,
    text::Sha256,
};
use proptest::{
    collection::vec,
    option,
    prelude::*,
    sample::select,
    test_runner::{RngSeed, TestError, TestRunner},
};

use crate::{
    engine::{
        io::{Save, files::*},
        testing::{
            self,
            disk::{Disk, until_killed},
        },
    },
    model::place::{Place, Way, Words},
};

const THREADS: u64 = 6;

const SIGN_IN: &str = "/home/ada/.codex/auth.json";
/// Everything is at one of these places or has one of two names of its own, if it isn't in something that was moved.
const PLACES: [&str; 18] = [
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
    "/home/ada/.local/share/Trash/files/a",
];
/// What the Trash is made of. (The text of a note is another one on each disk, so on both nobody gives it another name.)
const TRASH: [&str; 5] = [
    "/home/ada/.local/share/Trash/info/a.trashinfo",
    "/home/ada/.local/share/Trash/info/b.trashinfo",
    "/home/ada/.local/share/Trash/info",
    "/home/ada/.local/share/Trash/files",
    "/home/ada/.local/share/Trash",
];
/// (`b/../a` leads nowhere if `b` is a file)
const LINKS: [&str; 12] = ["a", "../b", "/w/a", "/w/a/b", "c", "../nowhere", SIGN_IN, "/w", "b/../a", "a/../b", "b/", "a/."];
const MODES: [u32; 9] = [0o755, 0o700, 0o500, 0o300, 0o000, 0o644, 0o600, 0o400, 0o200];

/// Somebody else does this. What can't be done, they don't do.
#[derive(Debug, Clone)]
enum Other {
    Put(PathBuf, Vec<u8>),
    /// In place, and as long as what was there.
    Edit(PathBuf),
    PutAnew(PathBuf, Vec<u8>),
    Folder(PathBuf),
    Link(PathBuf, OsString),
    Name(PathBuf, PathBuf),
    Pipe(PathBuf),
    Socket(PathBuf),
    Rename(PathBuf, PathBuf),
    Delete(PathBuf),
    Mode(PathBuf, u32),
    // ---- on the made-up disk alone
    Mount(PathBuf),
    /// So much still fits.
    Room(u64),
    /// In a folder that the act has given another name, or is making, wherever that is by now.
    Within(PathBuf),
    /// In the place of what has that name there.
    WithinAnew(PathBuf),
}
#[derive(Debug, Clone)]
enum Act {
    Nothing,
    Read(PathBuf, usize, Over),
    /// `Some(true)`: right in the folder that its path names. `Some(false)`: in another one.
    Remember(PathBuf, Option<bool>, usize),
    /// `None`: as if nothing were there. `Some(true)`: of what is there.
    Save(PathBuf, Vec<u8>, Option<bool>),
    At(PathBuf, Last),
    List(PathBuf, usize, usize),
    Folder(PathBuf, u32),
    Folders(PathBuf),
    /// A folder with these files in it.
    Filled(PathBuf, u32, Vec<(PathBuf, Vec<u8>)>),
    File(PathBuf, Vec<u8>, u32),
    Link(PathBuf, &'static str),
    // Each of these is of something that was seen before, whatever became of it.
    Move(Which, PathBuf),
    /// Without one of what is in it.
    Copy(Which, PathBuf, Option<u8>),
    Trash(Which),
    BringBack(Which),
    /// `false`: as if nothing were in it.
    Remove(Which, bool),
}
/// `None`: the last one.
type Which = Option<u8>;
fn chosen<T>(which: Which, all: &[T]) -> Option<&T> {
    which.map_or(all.last(), |which| all.get(usize::from(which) % all.len().max(1)))
}
#[derive(Debug, Clone)]
enum Meanwhile {
    // ---- right before so many changes of the act
    Does(Other),
    Stops,
    Dies,
    // ---- on the made-up disk alone
    /// Right before so many calls to the disk, whatever each is for.
    AtCall(Other),
    /// After so many calls to the disk so many fail.
    Fails(usize),
    /// The core is killed after so many changes of the disk, wherever the act is then.
    DiesAnywhere,
}
#[derive(Debug, Clone)]
struct Does {
    before: Vec<Other>,
    /// What the act is about is looked at first.
    looks: PathBuf,
    act: Act,
    meanwhile: Vec<(usize, Meanwhile)>,
}
#[derive(Debug, Clone)]
struct History {
    // ---- of the made-up disk alone. Of this machine's it is asked
    /// Whether a name written in another way is the same, and a plain rename then writes it so.
    ignores_case: Option<bool>,
    /// What the system's own Trash says, if it has one.
    systems_trash: Option<bool>,
    steps: Vec<Does>,
}
fn name(it: &dyn std::fmt::Debug) -> String {
    format!("{it:?}").split(['(', ' ']).next().unwrap().to_owned()
}

/// A name of any bytes that a disk takes. (A disk of a Mac takes only text, and has its own mind about which are the same.)
fn a_name() -> impl Strategy<Value = OsString> {
    let bytes = if cfg!(target_vendor = "apple") {
        "[ -.0-~]{1,6}".prop_map(String::into_bytes).boxed()
    } else {
        prop_oneof!["\\PC{1,6}|[ %\n]{1,3}".prop_map(String::into_bytes), vec(1..=255_u8, 1..6)].boxed()
    };
    let long = "(long){64}".prop_map(String::into_bytes);
    let is_one = |name: &Vec<u8>| !matches!(&name[..], b"." | b"..") && !name.contains(&b'/');
    prop_oneof![9 => bytes, 1 => long].prop_filter("a name", is_one).prop_map(OsString::from_vec)
}
/// `is_made_up`: also what can't be done on this machine's disk.
fn histories(is_made_up: bool) -> impl Strategy<Value = History> {
    let steps = (a_name(), a_name()).prop_flat_map(move |names| vec(does(&names, is_made_up), 1..12));
    (option::of(any::<bool>()), option::weighted(0.2, any::<bool>()), steps).prop_map(|(ignores_case, systems_trash, steps)| History { ignores_case, systems_trash, steps })
}
fn does((one, two): &(OsString, OsString), is_made_up: bool) -> impl Strategy<Value = Does> + use<> {
    let theirs = [("/w", one), ("/w/a", one), ("/w/a", two), ("/w/b", two), ("/home/ada", two)].map(|(folder, name)| Path::new(folder).join(name));
    let places: Vec<_> = PLACES.iter().map(PathBuf::from).chain(theirs).collect();
    let trash: Vec<_> = TRASH.iter().map(PathBuf::from).collect();
    let links: Vec<_> = LINKS.iter().map(OsString::from).chain([one.clone(), two.clone()]).collect();
    let ways: Vec<_> = ["a", "b/c", "b/d", "b/c/e"].iter().map(PathBuf::from).chain([Path::new("b").join(one)]).collect();
    let (a_place, in_trash) = (select(places), select(trash));
    let place = move || a_place.clone();
    let note = move || in_trash.clone();
    let there = {
        let (place, note) = (place.clone(), note.clone());
        move || prop_oneof![4 => place(), 1 => note()]
    };
    let moved = {
        let place = place.clone();
        move || if is_made_up { prop_oneof![6 => place(), 1 => note()].boxed() } else { place().boxed() }
    };
    let text = || vec(any::<u8>(), 0..6);
    let other = {
        let (place, links) = (place.clone(), links);
        move || {
            let both = prop_oneof![
                3 => (there(), text()).prop_map(|(at, text)| Other::Put(at, text)),
                1 => there().prop_map(Other::Edit),
                2 => (there(), text()).prop_map(|(at, text)| Other::PutAnew(at, text)),
                3 => place().prop_map(Other::Folder),
                2 => (place(), select(links.clone())).prop_map(|(at, to)| Other::Link(at, to)),
                1 => (moved(), place()).prop_map(|(at, also)| Other::Name(at, also)),
                1 => place().prop_map(Other::Pipe),
                1 => place().prop_map(Other::Socket),
                2 => (moved(), moved()).prop_map(|(from, to)| Other::Rename(from, to)),
                2 => there().prop_map(Other::Delete),
                2 => (there(), select(&MODES[..])).prop_map(|(at, mode)| Other::Mode(at, mode)),
            ];
            let within = (select(vec!["a", "b", "b/a", "b/c", "x"]), any::<bool>()).prop_map(|(way, anew)| if anew { Other::WithinAnew(way.into()) } else { Other::Within(way.into()) });
            let made_up = prop_oneof![1 => place().prop_map(Other::Mount), 1 => (0..12_u64).prop_map(Other::Room), 2 => within];
            if is_made_up { prop_oneof![12 => both, 2 => made_up].boxed() } else { both.boxed() }
        }
    };
    let over = select(vec![Over::Refuse, Over::Head, Over::Tail]);
    let mode = || select(vec![0o777, 0o666, 0o700, 0o600]);
    let files = vec((select(ways), text()), 1..4);
    let act = prop_oneof![
        1 => Just(Act::Nothing),
        2 => (place(), 0..6_usize, over).prop_map(|(at, most, over)| Act::Read(at, most, over)),
        1 => (place(), option::of(prop::bool::weighted(0.8)), 0..6_usize).prop_map(|(at, within, most)| Act::Remember(at, within, most)),
        2 => (place(), text(), option::of(any::<bool>())).prop_map(|(at, text, of)| Act::Save(at, text, of)),
        2 => (place(), select(vec![Last::Itself, Last::Followed])).prop_map(|(at, last)| Act::At(at, last)),
        2 => (prop_oneof![Just(PathBuf::from("/w")), Just(PathBuf::from("/home/ada")), place()], 0..9_usize, 0..4_usize).prop_map(|(at, most, deep)| Act::List(at, most, deep)),
        1 => (place(), mode()).prop_map(|(at, mode)| Act::Folder(at, mode)),
        1 => place().prop_map(Act::Folders),
        2 => (place(), mode(), files).prop_map(|(at, mode, files)| Act::Filled(at, mode, files)),
        2 => (place(), text(), mode()).prop_map(|(at, text, mode)| Act::File(at, text, mode)),
        1 => (place(), select(&LINKS[..])).prop_map(|(at, to)| Act::Link(at, to)),
        4 => (any::<Which>(), place()).prop_map(|(item, to)| Act::Move(item, to)),
        4 => (any::<Which>(), place(), any::<Which>()).prop_map(|(item, to, without)| Act::Copy(item, to, without)),
        3 => any::<Which>().prop_map(Act::Trash),
        2 => any::<Which>().prop_map(Act::BringBack),
        4 => (any::<Which>(), prop::bool::weighted(0.8)).prop_map(|(item, all)| Act::Remove(item, all)),
    ];
    let step = || prop_oneof![4 => Just(0), 2 => Just(1), 3 => 2..6_usize, 1 => 6..20_usize];
    let one = if is_made_up {
        let breaks = prop_oneof![2 => select(vec![1, 2, usize::MAX]).prop_map(Meanwhile::Fails), 1 => Just(Meanwhile::DiesAnywhere)];
        let at_call = (prop_oneof![0..10_usize, 10..40_usize, 0..120_usize], other().prop_map(Meanwhile::AtCall));
        prop_oneof![5 => at_call, 1 => (step(), Just(Meanwhile::Stops)), 1 => (0..40_usize, breaks)].boxed()
    } else {
        (step(), prop_oneof![5 => other().prop_map(Meanwhile::Does), 1 => Just(Meanwhile::Stops), 1 => Just(Meanwhile::Dies)]).boxed()
    };
    let looks = place();
    (vec(other(), 0..3), looks, act, vec(one, 0..4)).prop_map(|(before, looks, act, meanwhile)| Does { before, looks, act, meanwhile })
}

/// What they do as it is done: by a path without links, where it can be done. `None`: it can't.
fn as_done(disk: &Disk, other: &Other) -> Option<Other> {
    let new = |path: &Path| Some(disk.real(path.parent()?).filter(|folder| disk.about(folder).unwrap().kind == Kind::Folder)?.join(path.file_name()?));
    let at = |path: &Path| disk.itself(path).or_else(|| new(path)).filter(|path| path.file_name().is_some_and(|name| name.len() < 256));
    let kind = |path: &Path| disk.about(path).map(|is| is.kind);
    let free = |path: &Path| at(path).filter(|path| kind(path).is_none());
    let file = |path: &Path| at(path).filter(|path| kind(path) == Some(Kind::File));
    let dev = |path: &Path| disk.about(path.parent().unwrap()).unwrap().id.dev;
    Some(match other {
        Other::Put(path, text) => Other::Put(at(path).filter(|path| matches!(kind(path), None | Some(Kind::File)))?, text.clone()),
        Other::Edit(path) => {
            let path = file(path)?;
            Other::Put(path.clone(), disk.get(&path)?.iter().map(|byte| byte.wrapping_add(1)).collect())
        }
        Other::PutAnew(path, text) => Other::PutAnew(at(path).filter(|path| kind(path) != Some(Kind::Folder))?, text.clone()),
        Other::Folder(path) => Other::Folder(free(path)?),
        Other::Link(path, to) => Other::Link(free(path)?, to.clone()),
        Other::Name(path, also) => {
            let (path, also) = (file(path)?, free(also)?);
            (dev(&path) == dev(&also)).then_some(Other::Name(path, also))?
        }
        Other::Pipe(path) => Other::Pipe(free(path)?),
        Other::Socket(path) => Other::Socket(free(path)?),
        Other::Rename(from, to) => {
            let (from, to) = (at(from)?, at(to)?);
            let (is, there) = (disk.about(&from)?, disk.about(&to));
            let can = !to.starts_with(&from) && !from.starts_with(&to) && there.is_none_or(|there| there.id != is.id) && is.id.dev == dev(&to) && !is.is_mount;
            can.then_some(Other::Rename(from, to))?
        }
        Other::Delete(path) => Other::Delete(at(path).filter(|path| kind(path).is_some())?),
        Other::Mode(path, mode) => Other::Mode(at(path).filter(|path| matches!(kind(path), Some(Kind::File | Kind::Folder)))?, *mode),
        Other::Mount(path) => Other::Mount(at(path).filter(|path| matches!(kind(path), None | Some(Kind::Folder)))?),
        Other::Room(bytes) => Other::Room(*bytes),
        Other::Within(way) | Other::WithinAnew(way) => {
            let (folder, ..) = disk.all().into_iter().find(|(at, is, _)| is.kind == Kind::Folder && masked(at) != *at)?;
            let (at, theirs) = (folder.join(way), "theirs".into());
            as_done(disk, &if matches!(other, Other::Within(_)) { Other::Put(at, theirs) } else { Other::PutAnew(at, theirs) })?
        }
    })
}
fn on_made(disk: &Disk, other: &Other) {
    match other {
        Other::Put(at, text) => disk.put(at, &**text),
        Other::PutAnew(at, text) => disk.put_anew(at, &**text),
        Other::Folder(at) => disk.folder(at),
        Other::Link(at, to) => disk.link(at, to),
        Other::Name(at, also) => disk.name(at, also),
        Other::Pipe(at) | Other::Socket(at) => disk.pipe(at),
        Other::Rename(from, to) => disk.rename(from, to),
        Other::Delete(at) => disk.delete(at),
        Other::Mode(at, mode) => disk.mode(at, *mode),
        Other::Mount(at) => disk.mount(at),
        Other::Room(bytes) => disk.has_room(Some(*bytes)),
        Other::Edit(_) | Other::Within(_) | Other::WithinAnew(_) => unreachable!("it is done as one of the others"),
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
    seen: Vec<Listed>,
    trashed: Vec<Trashed>,
    /// In the order in which they came, each with the times at which it was written, as far as somebody saw them.
    things: Vec<(Id, Vec<i64>)>,
}
/// What an act is about.
#[derive(Clone)]
struct Named {
    /// With what it is to take with it.
    what: Listed,
    /// Of something in the Trash.
    note: Option<Item>,
}
/// What an act answered.
#[derive(Default)]
struct Said {
    /// As both sides say it.
    text: String,
    is_done: bool,
    /// What it says is there by now: the thing itself, before what comes with it.
    there: Vec<(PathBuf, Thing)>,
    left: Option<PathBuf>,
    whys: Vec<Hitch>,
    copied: Option<Copied>,
    trashed: Option<Trashed>,
    listed: Option<Listed>,
}
impl Said {
    fn done(text: String, there: &[&Item]) -> Self {
        let there = there.iter().map(|it| (it.at.path().into(), it.is.clone())).collect();
        Self { text, is_done: true, there, ..Self::default() }
    }
    fn saved(text: String, at: &Path, Stamp { dev, ino, size, written, mode }: Stamp) -> Self {
        let id = Id { dev, ino, born: 0 };
        let is = Thing { id, kind: Kind::File, size, written: written as i64, mode, names: 1, link: None, is_mount: false, sign_in: SignIn::No };
        Self { is_done: true, there: vec![(at.into(), is)], ..Self::only(text) }
    }
    fn only(text: String) -> Self {
        Self { text, ..Self::default() }
    }
}
impl<'a> Side<'a> {
    fn new(root: &Path, files: &'a dyn Fn() -> Box<dyn Files>) -> Self {
        Self { root: root.into(), files, seen: vec![], trashed: vec![], things: vec![] }
    }
    /// A path as both say it.
    fn path(&self, path: &Path) -> String {
        format!("{:?}", masked(&Path::new("/").join(path.strip_prefix(&self.root).unwrap_or(path))))
    }
    fn thing(&mut self, is: &Thing) -> String {
        let n = self.things.iter().position(|(id, _)| *id == is.id).unwrap_or_else(|| {
            self.things.push((is.id, vec![]));
            self.things.len() - 1
        });
        let times = &mut self.things[n].1;
        let written = times.iter().position(|time| *time == is.written).unwrap_or_else(|| {
            times.push(is.written);
            times.len() - 1
        });
        let link = is.link.as_ref().map(|to| if to.as_bytes().starts_with(b"/") { self.path(Path::new(to)) } else { format!("{to:?}") });
        format!("{:?} {n}: {} bytes, written {written}, {:o}, {} names, {link:?}, {}, {:?}", is.kind, is.size, is.mode, is.names, is.is_mount, is.sign_in)
    }
    fn item(&mut self, it: &Item) -> String {
        format!("{} {}", self.path(it.at.path()), self.thing(&it.is))
    }
    fn not(&self, not: NotDone) -> Said {
        let left = not.left.map(|left| left.at.path().to_owned());
        let text = format!("not done: {:?}, left {:?}", not.why, left.as_ref().map(|left| self.path(left)));
        Said { text, left, whys: vec![not.why], ..Said::default() }
    }
    fn made(&mut self, made: Result<Item, NotDone>) -> Said {
        match made {
            Ok(it) => {
                self.seen.push(Listed::only(it.clone()));
                Said::done(self.item(&it), &[&it])
            }
            Err(not) => self.not(not),
        }
    }

    fn read(&mut self, read: Result<Read, Refusal>) -> Said {
        match read {
            Ok(read) => Said::done(format!("{:?} {} {}", read.bytes, read.cut, self.item(&read.is)), &[]),
            Err(why) => Said::only(format!("no: {why}")),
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
        let said = self.item(&found);
        let listed = files.list(&found.at, &WHOLE).ok().filter(|_| found.is.kind == Kind::Folder);
        self.seen.push(listed.unwrap_or(Listed::only(found)));
        said
    }
    fn named(&self, act: &Act) -> Option<Named> {
        let seen = |which| chosen(which, &self.seen).cloned().map(|what| Named { what, note: None });
        match act {
            Act::Move(which, _) | Act::Trash(which) => seen(*which),
            Act::Remove(which, all) => seen(*which).map(|named| if *all { named } else { Named { what: Listed::only(named.what.item), ..named } }),
            Act::Copy(which, _, without) => seen(*which).map(|mut named| {
                let entries = &mut named.what.entries;
                if let Some(which) = without.filter(|_| !entries.is_empty()) {
                    entries.remove(usize::from(which) % entries.len());
                }
                named
            }),
            Act::BringBack(which) => chosen(*which, &self.trashed)?.now.clone().map(|InTrash { item, note }| Named { what: Listed::only(item), note }),
            _ => None,
        }
    }
    /// Where something is to be when it is done. `None`: the act doesn't say.
    fn to(&self, act: &Act) -> Option<PathBuf> {
        match act {
            Act::Save(to, ..) | Act::Folder(to, _) | Act::Filled(to, ..) | Act::File(to, ..) | Act::Link(to, _) | Act::Move(_, to) | Act::Copy(_, to, _) => Some(to.clone()),
            Act::BringBack(which) => chosen(*which, &self.trashed).map(|trashed| trashed.was.path().into()),
            _ => None,
        }
    }
    /// What it says to that. `None`: the core was killed.
    fn act(&mut self, act: &Act, instead_of: &OnDisk) -> Option<Said> {
        let mut files = (self.files)();
        until_killed(|| self.asks(&mut *files, act, instead_of).unwrap_or_default())
    }
    /// `None`: there is nothing to do that with, or its place isn't text.
    fn asks(&mut self, files: &mut dyn Files, act: &Act, instead_of: &OnDisk) -> Option<Said> {
        let file = |text: &[u8], mode| NewFile { text: text.into(), mode };
        let root = self.root.clone();
        let place = |path: &Path| place_in(&root, path);
        let named = self.named(act);
        Some(match act {
            Act::Nothing => return None,
            Act::Read(at, most, over) => {
                let read = files.read(&place(at)?, *most, *over);
                self.read(read)
            }
            Act::Remember(at, within, most) => {
                let within = within.map(|is_its_own| if is_its_own { at.parent().unwrap() } else { Path::new("/w/other") });
                let read = files.read_to_remember(&place(at)?, within.and_then(place).as_ref(), *most);
                self.read(read)
            }
            Act::Save(at, text, _) => {
                let to = place(at)?;
                match files.save(&Save { to: to.clone(), text: text.as_slice().into(), instead_of: instead_of.clone(), within: None }) {
                    Saved::Saved(stamp) => Said::saved(format!("saved {} {:o}", stamp.size, stamp.mode), at, stamp),
                    Saved::NotKept(stamp, why) => Said::saved(format!("saved {} {:o}, and not kept: {why}", stamp.size, stamp.mode), at, stamp),
                    Saved::Untouched(Why::Failed(why)) => Said::only(format!("not saved: {why}")),
                    Saved::Untouched(why) => Said::only(format!("not saved: {why:?}")),
                    Saved::KeptBeside(path, _) => Said::only(format!("not saved, and {} is beside it", self.path(&path))),
                }
            }
            Act::At(at, last) => match files.at(&place(at)?, *last) {
                Ok(Found { real, is }) => Said::done(format!("{} {:?}", self.path(real.path()), is.map(|is| self.thing(&is))), &[]),
                Err(why) => Said::only(format!("no: {why}")),
            },
            Act::List(at, entries, depth) => match files.list(&place(at)?, &Reach { entries: *entries, depth: *depth, enters: &|way| way.path() != Path::new("b") }) {
                Ok(listed) => {
                    let entries: Vec<_> = listed.entries.iter().map(|entry| format!("\n  {:?} {} {:?}", masked(entry.way.path()), self.thing(&entry.is), entry.inside)).collect();
                    Said { listed: Some(listed.clone()), ..Said::done(format!("{} {:?}{}", self.item(&listed.item), listed.inside, entries.concat()), &[]) }
                }
                Err(why) => Said::only(format!("no: {why}")),
            },
            Act::Folder(at, mode) => {
                let made = files.make(&place(at)?, &New::Folder(NewFolder { mode: *mode, files: vec![] }));
                self.made(made)
            }
            Act::Folders(at) => {
                let (made, ended) = folders_above(files, &place(at)?);
                let text: Vec<_> = made.iter().map(|it| self.item(it)).collect();
                let said = ended.map_or_else(|not| self.not(not), |()| Said { is_done: true, ..Said::default() });
                Said { text: format!("{}{text:?}", said.text), there: made.into_iter().map(|it| (it.at.path().into(), it.is)).collect(), ..said }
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
            Act::Move(_, to) => {
                let made = files.move_to(&named?.what.item, &place(to)?);
                self.made(made)
            }
            Act::Copy(_, to, _) => {
                let what = named?.what;
                match files.copy(&what, &place(to)?) {
                    Ok(copied) => {
                        let Copied { is, reached, missing, stopped } = &copied;
                        let missed: Vec<_> = missing.iter().map(|(way, why)| (way.path(), why)).collect();
                        let text = format!("{} {reached} of {}, {missed:?}, {stopped:?}", self.item(is), what.entries.len());
                        let whys = missing.iter().map(|(_, why)| *why).chain(*stopped).collect();
                        Said { whys, ..Said { copied: Some(copied.clone()), ..Said::done(text, &[is]) } }
                    }
                    Err(not) => self.not(not),
                }
            }
            Act::Trash(_) => match files.trash(&named?.what.item) {
                Ok(trashed) => {
                    let said = match &trashed.now {
                        None => Said::done("in the Trash".into(), &[]),
                        // (the note's text has the path in it, so it isn't as long)
                        Some(InTrash { item, note }) => {
                            let text = format!("{} {:?}", self.item(item), note.as_ref().map(|note| self.path(note.at.path())));
                            Said::done(text, &[item].into_iter().chain(note).collect::<Vec<_>>())
                        }
                    };
                    self.trashed.push(trashed.clone());
                    Said { trashed: Some(trashed), ..said }
                }
                Err(not) => self.not(not),
            },
            Act::BringBack(which) => {
                let made = files.bring_back(chosen(*which, &self.trashed)?);
                self.made(made)
            }
            Act::Remove(..) => match files.remove(&named?.what) {
                Ok(()) => Said::done("removed".into(), &[]),
                Err(not) => self.not(not),
            },
        })
    }
}
/// Without what is a different one each time.
fn masked(path: &Path) -> PathBuf {
    let one = |name: &OsStr| {
        let end = name.len().saturating_sub(16);
        let (start, nonce) = name.as_bytes().split_at(end);
        let is_aside = [".tmp-", ".removing-"].iter().any(|doing| start.ends_with(doing.as_bytes()));
        let is_nonce = nonce.iter().all(|digit| matches!(digit, b'0'..=b'9' | b'a'..=b'f'));
        if is_aside && is_nonce { OsString::from_vec([start, b"*"].concat()) } else { name.into() }
    };
    path.iter().map(one).collect()
}
fn instead_of(disk: &Disk, act: &Act) -> OnDisk {
    match act {
        Act::Save(at, _, Some(true)) => testing::on_disk(disk.get(at).as_deref()),
        Act::Save(_, _, Some(false)) => OnDisk::File(DiskHas { hash: Sha256([7; 32]) }),
        _ => testing::on_disk(None),
    }
}

// ---- many of them

/// How often something happened, over all histories.
type Reached = std::collections::BTreeMap<String, usize>;
fn note(reached: &mut Reached, what: impl Into<String>) {
    *reached.entry(what.into()).or_default() += 1;
}
fn all_reached(reached: &Reached, wanted: impl IntoIterator<Item = String>) {
    let missing: Vec<_> = wanted.into_iter().filter(|what| !reached.contains_key(what)).collect();
    assert!(missing.is_empty(), "{missing:?} never happened: {reached:#?}");
}

/// So many histories on each thread, and as many again for as long as something of what is `wanted` hasn't happened. `None`: others
/// for a minute.
fn random(is_made_up: bool, histories: Option<u32>, wanted: &[String], one: impl Fn(&History, &mut Reached) -> Result<(), TestCaseError> + Sync) -> Reached {
    let (began, mut reached) = (std::time::Instant::now(), Reached::new());
    for turn in 1.. {
        some(is_made_up, histories.unwrap_or(500), &one).into_iter().for_each(|(what, times)| *reached.entry(what).or_default() += times);
        let is_enough = if histories.is_some() { turn == 20 || wanted.iter().all(|what| reached.contains_key(what)) } else { began.elapsed().as_secs() >= 50 };
        if is_enough {
            break;
        }
    }
    reached
}
/// It prints its seed: with that as `PROPTEST_RNG_SEED` they are the same ones again.
fn some(is_made_up: bool, cases: u32, one: impl Fn(&History, &mut Reached) -> Result<(), TestCaseError> + Sync) -> Reached {
    let config = ProptestConfig { failure_persistence: None, max_shrink_time: 40_000, ..ProptestConfig::default() };
    let seed = if let RngSeed::Fixed(seed) = config.rng_seed { seed } else { RandomState::new().hash_one(()) };
    println!("PROPTEST_RNG_SEED={seed}, {THREADS} times {cases} histories");
    on_threads(|thread| {
        let mut runner = TestRunner::new(ProptestConfig { cases, rng_seed: RngSeed::Fixed(seed.wrapping_add(thread)), ..config.clone() });
        let reached = std::cell::RefCell::new(Reached::new());
        match runner.run(&histories(is_made_up), |all| one(&all, &mut reached.borrow_mut())) {
            Ok(()) => reached.into_inner(),
            Err(TestError::Fail(why, all)) => panic!("{why}\n{all:#?}"),
            Err(why) => panic!("{why}"),
        }
    })
}
/// Each of these on one of the threads.
fn each<T: Sync>(all: &[T], one: impl Fn(&T, &mut Reached) + Sync) -> Reached {
    let next = std::sync::atomic::AtomicUsize::new(0);
    on_threads(|_| {
        let mut reached = Reached::new();
        while let Some(it) = all.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) {
            one(it, &mut reached);
        }
        reached
    })
}
/// All that was reached.
fn on_threads(one: impl Fn(u64) -> Reached + Sync) -> Reached {
    let all = std::thread::scope(|scope| {
        let one = &one;
        let threads: Vec<_> = (0..THREADS).map(|thread| scope.spawn(move || one(thread))).collect();
        threads.into_iter().map(|thread| thread.join().unwrap_or_else(|why| std::panic::resume_unwind(why))).collect::<Vec<_>>()
    });
    let mut reached = Reached::new();
    all.into_iter().flatten().for_each(|(what, times)| *reached.entry(what).or_default() += times);
    reached
}

fn place(path: &str) -> Place {
    Place::new(path).unwrap()
}
fn item(disk: &Disk, path: &str) -> Item {
    Item { at: place(path), is: disk.thing(path).unwrap() }
}
const WHOLE: Reach<'static> = Reach { entries: 1000, depth: 99, enters: &|_| true };
