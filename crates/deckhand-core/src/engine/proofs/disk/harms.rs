//! Whatever happens in the middle of an act: **nothing is lost, and what the act says is true.**
//!
//! This knows nothing of how an act is done. It has the disk before it, what others did meanwhile, the disk after it, and the
//! answer. From the first two it knows how everything has to be if the act did nothing. What is otherwise, the answer has to say:
//!
//! - What the act didn't name is where it was, or where others put it, with its bytes and its permissions.
//! - What it named is in one place, and that is the one that the answer says.
//! - It takes away only what was named, as it was when somebody saw it.
//! - If nothing happened in the middle, it is done or all is as it was: then nothing is `left`.
//! - Nothing is new but what the answer names. A copy is a copy, and what was made is what was asked for.
//! - If the core is killed, nobody hears an answer. Then all is still there, under a name that nobody hides, and what isn't whole
//!   doesn't look as if it were.
//!
//! In the middle others work on it, the job is cancelled, the disk is full or breaks at any call to it, and the core is killed
//! between any two of its changes.

use std::collections::{BTreeMap, BTreeSet};

use super::*;

/// Histories, on each of the threads.
const HISTORIES: u32 = 500;

/// A thing as it is, or should be.
#[derive(Clone, PartialEq)]
struct Stands {
    /// Each of its names, and the number of the folder that it has it in.
    at: BTreeSet<(u64, OsString)>,
    is: Thing,
    text: Vec<u8>,
}
/// All things by their numbers. The made-up disk never gives one twice.
#[derive(Clone)]
struct World {
    all: BTreeMap<u64, Stands>,
    ignores_case: bool,
}
const ROOT: u64 = 1;
impl World {
    fn of(disk: &Disk, ignores_case: bool) -> Self {
        let mut folders = BTreeMap::from([(PathBuf::from("/"), ROOT)]);
        let mut all = BTreeMap::<_, Stands>::new();
        for (at, is, text) in disk.all() {
            let (n, name) = (is.id.ino, (folders[at.parent().unwrap()], at.file_name().unwrap().to_owned()));
            folders.insert(at, n);
            all.entry(n).or_insert(Stands { at: BTreeSet::new(), is, text }).at.insert(name);
        }
        Self { all, ignores_case }
    }
    /// Whether these are the same names. (What goes back has its name as the caller wrote it.)
    fn is_same(&self, one: &BTreeSet<(u64, OsString)>, two: &BTreeSet<(u64, OsString)>) -> bool {
        let folded = |all: &BTreeSet<(u64, OsString)>| all.iter().map(|(folder, name)| (*folder, name.to_str().map_or(name.clone(), |name| name.to_lowercase().into()))).collect::<BTreeSet<_>>();
        one == two || (self.ignores_case && folded(one) == folded(two))
    }
    /// What this path leads to, without following a link.
    fn at(&self, path: &Path) -> Option<u64> {
        let folded = |name: &OsStr| name.to_str().filter(|_| self.ignores_case).map(str::to_lowercase);
        let find = |folder: u64, name: &OsStr| {
            let is = |same: &dyn Fn(&OsStr) -> bool| self.all.iter().find(|(_, it)| it.at.iter().any(|(within, its)| *within == folder && same(its))).map(|(n, _)| *n);
            is(&|its| its == name).or_else(|| is(&|its| folded(name).is_some_and(|name| Some(name) == folded(its))))
        };
        path.iter().skip(1).try_fold(ROOT, find)
    }
    fn paths(&self, n: u64) -> Vec<PathBuf> {
        if n == ROOT {
            return vec!["/".into()];
        }
        let names = self.all.get(&n).into_iter().flat_map(|it| &it.at);
        names.flat_map(|(folder, name)| self.paths(*folder).into_iter().map(move |path| path.join(name))).collect()
    }
    fn is_within(&self, n: u64, above: u64) -> bool {
        n == above || self.all.get(&n).is_some_and(|it| it.at.iter().any(|(folder, _)| self.is_within(*folder, above)))
    }
    /// What others did, on what is here.
    fn goes_on(&mut self, before: &Self, after: &Self) {
        self.all.retain(|n, _| after.all.contains_key(n) || !before.all.contains_key(n));
        for (n, is) in &after.all {
            let Some(was) = before.all.get(n) else {
                self.all.insert(*n, is.clone());
                continue;
            };
            let Some(it) = self.all.get_mut(n) else { continue };
            if was.at != is.at {
                // (one name more, or one less, but for what the act had put elsewhere: that is where they put it now)
                let (gone, new): (BTreeSet<_>, BTreeSet<_>) = (was.at.difference(&is.at).cloned().collect(), is.at.difference(&was.at).cloned().collect());
                it.at = if gone.is_subset(&it.at) { it.at.difference(&gone).chain(&new).cloned().collect() } else { is.at.clone() };
            }
            if (was.is.written, &was.text) != (is.is.written, &is.text) {
                it.text.clone_from(&is.text);
                (it.is.written, it.is.size) = (is.is.written, is.is.size);
            }
            if was.is.mode != is.is.mode {
                it.is.mode = is.is.mode;
            }
        }
    }
}

/// An act that is over.
struct Case<'a> {
    act: &'a Act,
    /// What it was about, and what it was to take with it.
    named: Option<(Item, Vec<Entry>)>,
    /// `None`: the core was killed.
    said: Option<Said>,
    was: World,
    /// The disk before and after each thing that others did.
    others: Vec<(World, World)>,
    now: World,
    /// The disk itself didn't do what it was told, so not everything could be put right.
    broke: bool,
    /// Nothing happened to it but that.
    only_killed: bool,
    /// Nothing happened to it at all.
    is_alone: bool,
}
type Checked = Result<(), String>;
macro_rules! ensure {
    ($is:expr, $($why:tt)*) => { if !$is { return Err(format!($($why)*)); } };
}
/// A file by its number and when it was written, so its text can be known.
type Versions<'a> = BTreeMap<(u64, i64), &'a [u8]>;

impl Case<'_> {
    fn check(&self, reached: &mut Reached) -> Checked {
        let mut wanted = self.was.clone();
        self.others.iter().for_each(|(before, after)| wanted.goes_on(before, after));
        for (n, it) in &wanted.all {
            self.nothing_is_lost(*n, it, reached)?;
        }
        self.nothing_is_new(&wanted, reached)?;
        let Some(said) = &self.said else { return Ok(()) };
        ensure!(!self.is_alone || said.left.is_none(), "nobody was in its way, and something is left");
        for (path, n) in &said.there {
            // (or it was, and then others took it away)
            let is_spelled = |world: &World| world.all[n].at.iter().any(|(_, name)| Some(&**name) == path.file_name());
            let is_there = |world: &World| world.at(path) == Some(*n) && (is_spelled(world) || !matches!(self.act, Act::Move(..)));
            ensure!([&self.now].into_iter().chain(self.others.iter().map(|(before, _)| before)).any(is_there), "it says that {path:?} is there, and it isn't");
        }
        if let Some(left) = &said.left {
            let n = self.left();
            // (others took it away, and the disk doesn't say so any more)
            let was_there = self.broke && self.others.iter().any(|(before, _)| before.at(left).is_some());
            ensure!(n.is_some() || was_there, "it says that something is left at {left:?}, and nothing is");
            let is_named = n == self.item();
            note(
                reached,
                if is_named {
                    "left: what it was about"
                } else if n.is_some_and(|n| wanted.all.contains_key(&n)) {
                    "left: what somebody else put there"
                } else {
                    "left: what it made"
                },
            );
        }
        if said.is_done
            && let (Some(item), Act::Remove(..)) = (&self.named, self.act)
        {
            ensure!(self.now.at(item.0.at.path()) != self.item(), "it says that it is removed, and it is there");
        }
        Ok(())
    }
    /// What is left. (The way there may not be text by now. Then the answer has it as it can be read.)
    fn left(&self) -> Option<u64> {
        let left = self.said.as_ref()?.left.as_ref()?;
        let reads = |n: &&u64| self.now.paths(**n).iter().any(|path| path.to_string_lossy() == left.to_string_lossy());
        self.now.at(left).or_else(|| self.now.all.keys().find(reads).copied())
    }
    fn item(&self) -> Option<u64> {
        self.named.as_ref().map(|(item, _)| item.is.id.ino)
    }
    /// Whether it is another thing by now than what was seen then.
    fn may_go(&self, n: u64, it: &Stands) -> bool {
        let as_seen = |seen: &Thing| seen.id.ino == n && (seen.kind != Kind::File || (seen.size, seen.written, seen.mode) == (it.is.size, it.is.written, it.is.mode));
        match self.act {
            Act::Remove(..) => self.named.as_ref().is_some_and(|(item, holds)| as_seen(&item.is) || holds.iter().any(|entry| as_seen(&entry.is))),
            // (its note, which says nothing any more)
            Act::BringBack(_) => self.named.as_ref().is_some_and(|(_, note)| note.iter().any(|entry| as_seen(&entry.is))),
            // (what it replaces was there before, with the text that it was to have)
            Act::Save(at, ..) => self.was.at(at) == Some(n) && self.was.all[&n].text == it.text,
            _ => false,
        }
    }

    fn nothing_is_lost(&self, n: u64, it: &Stands, reached: &mut Reached) -> Checked {
        let its = || self.was.paths(n).into_iter().chain(self.now.paths(n)).collect::<Vec<_>>();
        let is_as_it_was = self.said.as_ref().is_some_and(|said| !said.is_done && said.left.is_none());
        let Some(here) = self.now.all.get(&n) else {
            ensure!(self.may_go(n, it), "{:?} is gone, and nobody said that it may", its());
            ensure!(!is_as_it_was, "{:?} is gone, and it says that nothing was done", its());
            note(reached, "something went");
            return Ok(());
        };
        ensure!((&here.text, here.is.kind, &here.is.link) == (&it.text, it.is.kind, &it.is.link), "{:?} has another text", its());
        ensure!(self.now.paths(n).iter().all(|path| !path.iter().any(is_unfinished)), "{:?} is hidden", its());
        let is_named = self.item() == Some(n);
        let was_named = is_named || self.named.as_ref().is_some_and(|(_, holds)| holds.iter().any(|entry| entry.is.id.ino == n));
        // (whoever removes a locked folder opens it. If that breaks off for good, nobody can lock it again)
        let was_opened = was_named && matches!(self.act, Act::Remove(..)) && it.is.kind == Kind::Folder && (self.said.is_none() || self.broke);
        ensure!(here.is.mode == it.is.mode || was_opened, "{:?} has other permissions: {:o}", its(), here.is.mode);
        if self.now.is_same(&here.at, &it.at) || self.said.is_none() {
            return Ok(());
        }
        let said = self.said.as_ref().expect("an answer");
        if self.left() == Some(n) {
            return Ok(());
        }
        // (nobody can tell what went, as the system doesn't say: it is where the user finds it)
        let is_silent = matches!(self.act, Act::Trash(_)) && said.is_done && said.there.is_empty() && self.now.paths(n)[0].starts_with("/home/ada/.Trash");
        if is_silent && !is_named {
            return Ok(());
        }
        note(reached, "something has another place");
        let (gone, new) = (it.at.difference(&here.at).count(), here.at.difference(&it.at).count());
        let is_moved = is_named && said.is_done && matches!(self.act, Act::Move(..) | Act::Trash(_) | Act::BringBack(_)) && (gone, new) == (1, 1);
        // (one name of a file goes, and the other stays)
        let lost_a_name = (gone > 0 && new == 0) && self.may_go(n, it) && !is_as_it_was;
        ensure!(is_moved || lost_a_name, "{:?} is there now, and it was there: {:?}", self.now.paths(n), self.was.paths(n));
        let says = said.there.first().map(|(_, n)| *n);
        ensure!(!is_moved || said.there.is_empty() || says == Some(n), "it moved another one than it says");
        Ok(())
    }

    /// Where it was when somebody first saw it.
    fn first(&self, n: u64) -> PathBuf {
        let mut worlds = self.others.iter().flat_map(|(before, after)| [before, after]).chain([&self.now]);
        worlds.find_map(|world| world.paths(n).pop()).expect("it is there now")
    }
    fn nothing_is_new(&self, wanted: &World, reached: &mut Reached) -> Checked {
        let mut hidden = BTreeSet::new();
        // (what somebody else has changed is theirs)
        let is_theirs = |n: &u64| self.others.iter().any(|(before, after)| before.all.get(n).zip(after.all.get(n)).is_some_and(|(was, is)| (&was.text, was.is.mode) != (&is.text, is.is.mode)));
        for (n, it) in self.now.all.iter().filter(|(n, _)| !wanted.all.contains_key(n) && !is_theirs(n)) {
            let path = &self.now.paths(*n)[0];
            // (the folders of the Trash stay, and a note that somebody took elsewhere is theirs)
            let was_in_trash = |n: u64| ["/home/ada/.local", "/home/ada/.Trash"].iter().any(|trash| self.first(n).starts_with(trash));
            let is_trash = match it.is.kind {
                Kind::Folder => was_in_trash(*n) || it.at.iter().any(|(above, _)| was_in_trash(*above)),
                _ => was_in_trash(*n) && self.first(*n) != *path,
            };
            if matches!(self.act, Act::Trash(_)) && is_trash {
                continue;
            }
            if let Some(said) = &self.said {
                let is_said = said.there.iter().any(|(_, it)| self.now.is_within(*n, *it));
                let is_left = self.left().is_some_and(|left| self.now.is_within(*n, left));
                // (what stays in the Trash has its note)
                let is_note = said.left.as_ref().is_some_and(|left| path.with_extension("").file_name() == left.file_name()) && path.extension().is_some_and(|end| end == "trashinfo");
                ensure!(is_said || is_left || is_note, "{path:?} is new, and it doesn't say so");
                continue;
            }
            if let Some(at) = path.iter().position(is_unfinished) {
                hidden.insert(path.iter().take(at + 1).collect::<PathBuf>());
                continue;
            }
            let is_note = matches!(self.act, Act::Trash(_)) && path.starts_with(TRASH[2]);
            let is_whole = match self.act {
                Act::Folders(_) => it.is.kind == Kind::Folder,
                Act::Copy(_, to, _) | Act::Folder(to, _) | Act::Filled(to, ..) | Act::File(to, ..) | Act::Link(to, _) | Act::Save(to, ..) => {
                    self.now.at(to).is_some_and(|to| self.now.is_within(*n, to))
                }
                _ => false,
            };
            ensure!(is_note || is_whole, "the core was killed, and {path:?} is new");
        }
        ensure!(hidden.len() < 2, "the core was killed, and left more than one: {hidden:?}");
        if !hidden.is_empty() {
            note(reached, "killed with something half done");
        }
        self.is_what_was_asked_for(reached)
    }

    // ---- what it made

    fn is_what_was_asked_for(&self, reached: &mut Reached) -> Checked {
        let text = |text: &[u8]| (Kind::File, text.to_vec());
        let folder = || (Kind::Folder, vec![]);
        let (to, asked): (_, BTreeMap<PathBuf, _>) = match self.act {
            Act::Copy(_, to, _) => return self.is_a_copy(to, reached),
            Act::Folder(to, _) => (to, [("".into(), folder())].into()),
            Act::File(to, it, _) => (to, [("".into(), text(it))].into()),
            Act::Link(to, it) => (to, [("".into(), (Kind::Link, it.as_bytes().to_vec()))].into()),
            Act::Filled(to, _, files) => {
                let folders = files.iter().flat_map(|(way, _)| way.ancestors().skip(1)).map(|way| (way.into(), folder()));
                (to, folders.chain(files.iter().map(|(way, it)| (way.clone(), text(it)))).collect())
            }
            _ => return Ok(()),
        };
        let Some(root) = self.made(to) else { return Ok(()) };
        let there: BTreeMap<_, _> = self.ways(root).into_iter().map(|(way, it)| (way, (it.is.kind, it.is.link.clone().map_or(it.text.clone(), OsString::into_vec)))).collect();
        ensure!(there == asked, "{to:?} isn't what was asked for: {there:?}");
        note(reached, "made what was asked for");
        Ok(())
    }
    /// What the act made there, if it did.
    fn made(&self, to: &Path) -> Option<u64> {
        let root = match &self.said {
            Some(said) => said.there.first().map(|(_, n)| *n)?,
            None => self.now.at(to)?,
        };
        let was_there = self.was.all.contains_key(&root) || self.others.iter().any(|(before, after)| after.all.contains_key(&root) && !before.all.contains_key(&root));
        (self.now.all.contains_key(&root) && !was_there).then_some(root)
    }
    fn ways(&self, root: u64) -> Vec<(PathBuf, &Stands)> {
        let above = &self.now.paths(root)[0];
        self.now.all.iter().filter_map(|(n, it)| Some((self.now.paths(*n).iter().find_map(|path| path.strip_prefix(above).ok().map(Path::to_owned))?, it))).collect()
    }
    fn is_a_copy(&self, to: &Path, reached: &mut Reached) -> Checked {
        let (Some((item, holds)), Some(root)) = (&self.named, self.made(to)) else { return Ok(()) };
        let worlds = || [&self.was].into_iter().chain(self.others.iter().flat_map(|(before, after)| [before, after]));
        let texts: Versions<'_> = worlds().flat_map(|world| &world.all).map(|(n, it)| ((*n, it.is.written), &*it.text)).collect();
        let of: Vec<(&Path, &Thing, Option<Inside>)> = [(Path::new(""), &item.is, None)].into_iter().chain(holds.iter().map(|entry| (entry.way.path(), &entry.is, entry.inside))).collect();
        let there: BTreeMap<_, _> = self.ways(root).into_iter().collect();
        for (way, it) in &there {
            let Some((_, was, _)) = of.iter().find(|(its, ..)| its == way) else { return Err(format!("{way:?} in {to:?} is a copy of nothing")) };
            ensure!((it.is.kind, &it.is.link) == (was.kind, &was.link), "{way:?} in {to:?} is another thing");
            ensure!(it.is.kind != Kind::File || texts.get(&(was.id.ino, was.written)) == Some(&&*it.text), "{way:?} in {to:?} isn't a copy");
            // (one whose permissions can't be set is the user's alone)
            let has_its = it.is.mode == 0o700 || worlds().filter_map(|world| world.all.get(&was.id.ino)).any(|was| was.is.mode & 0o777 == it.is.mode);
            ensure!(has_its || it.is.kind == Kind::Link || self.said.is_none(), "{way:?} in {to:?} has other permissions: {:o}", it.is.mode);
        }
        let copied = self.said.as_ref().and_then(|said| said.copied.as_ref());
        let is_missing = |way: &Path| copied.is_some_and(|copied| copied.missing.iter().any(|(missing, _)| way.starts_with(missing.path())));
        if self.said.is_some() || self.only_killed {
            let reached = copied.map_or(holds.len(), |copied| copied.reached);
            ensure!(reached == holds.len() || copied.is_some_and(|copied| copied.stopped.is_some()), "{to:?} isn't all, and it doesn't say so");
            for (way, is, inside) in of.iter().take(reached + 1) {
                let can = is.sign_in != SignIn::Is && is.kind != Kind::Other && self.said.is_some();
                ensure!(there.contains_key(*way) != is_missing(way) || (!can && self.said.is_none()), "{way:?} isn't in {to:?}, and it doesn't say so, or the other way round");
                ensure!(!matches!(inside, Some(Inside::Unreadable | Inside::Passed)) || is_missing(way) || self.said.is_none(), "nobody knows what is in {way:?}, and it doesn't say so");
            }
        }
        note(reached, "copied");
        Ok(())
    }
}

fn history(all: &History, reached: &mut Reached) -> Result<(), TestCaseError> {
    let disk = Disk::default();
    all.ignores_case.inspect(|respells| disk.ignores_case(*respells));
    all.systems_trash.inspect(|says| disk.has_the_systems_trash(*says));
    let world = {
        let ignores_case = all.ignores_case.is_some();
        move |disk: &Disk| World::of(disk, ignores_case)
    };
    let on_disk = || Box::new(disk.files()) as Box<dyn Files>;
    let mut side = Side::new("/".as_ref(), &on_disk);
    for (at, text) in [("/w/a/a", "one"), ("/w/b", "two"), (SIGN_IN, "secret")] {
        disk.put(at, text);
    }
    for Does { before, looks, act, meanwhile } in &all.steps {
        before.iter().for_each(|other| as_done(&disk, other).iter().for_each(|other| on_made(&disk, other)));
        side.looks(looks);
        let (named, was, instead_of) = (side.named(act), world(&disk), instead_of(&disk, act));
        let others = std::rc::Rc::new(std::cell::RefCell::new(vec![]));
        for (after, what) in meanwhile {
            match what.clone() {
                Meanwhile::Does(other) => {
                    let others = others.clone();
                    disk.meanwhile(*after, move |disk| {
                        let before = world(disk);
                        let Some(other) = as_done(disk, &other) else { return };
                        on_made(disk, &other);
                        others.borrow_mut().push((before, world(disk)));
                    });
                }
                Meanwhile::Stops => disk.steps().stops(*after),
                Meanwhile::Dies => disk.steps().dies(*after),
                Meanwhile::Fails(times) => disk.fails(*after, times),
                Meanwhile::DiesAnywhere => disk.dies(*after),
            }
        }
        let mut said = side.act(act, &instead_of);
        let mut act = act.clone();
        if let Act::Save(at, ..) = &mut act {
            // (alone of all acts it follows the links on the way)
            *at = disk.real(&at).unwrap_or(std::mem::take(at));
            said.iter_mut().flat_map(|said| &mut said.there).for_each(|(path, _)| path.clone_from(at));
        }
        let (all_happened, broke) = (disk.steps().all_happened(), !disk.is_well());
        disk.steps().forget();
        disk.has_room(None);

        for (_, what) in meanwhile {
            let happened = match what {
                Meanwhile::Fails(_) | Meanwhile::DiesAnywhere => broke,
                _ => all_happened,
            };
            if happened {
                note(reached, name(what));
                if let Meanwhile::Does(other) = what {
                    note(reached, name(other));
                }
            }
        }
        if let Some(said) = &said {
            note(reached, format!("{} {}", name(&act), if said.is_done { "done" } else { "not" }));
            said.whys.iter().for_each(|why| note(reached, name(why)));
        }
        let only_killed = meanwhile.iter().all(|(_, what)| matches!(what, Meanwhile::Dies | Meanwhile::DiesAnywhere));
        let case = Case { act: &act, named, said, was, others: others.take(), now: world(&disk), broke, only_killed, is_alone: meanwhile.is_empty() };
        case.check(reached).map_err(|why| TestCaseError::fail(format!("{why}\nafter {act:?}, which says {:?}", case.said.as_ref().map(|said| &said.text))))?;
        super::same::sweep(&disk);
    }
    Ok(())
}

const ACTS: [&str; 9] = ["Folder", "Folders", "Filled", "File", "Link", "Move", "Copy", "Trash", "BringBack"];
const OTHERS: [&str; 13] = ["Put", "Edit", "PutAnew", "Folder", "Link", "Name", "Pipe", "Socket", "Rename", "Delete", "Mode", "Mount", "Room"];

#[test]
fn nothing_is_lost_and_the_answer_is_true_whatever_happens() {
    many(Some(HISTORIES));
}
#[test]
#[ignore = "as many as PROPTEST_CASES says"]
fn nothing_is_lost_for_long() {
    many(None);
}
fn many(histories: Option<u32>) {
    let reached = random(true, histories, history);
    println!("{reached:#?}");
    let acts = ACTS.iter().chain(&["Remove", "Save"]).flat_map(|act| ["done", "not"].map(|how| format!("{act} {how}")));
    let came = ["something went", "something has another place", "killed with something half done", "made what was asked for", "copied"];
    all_reached(&reached, acts.chain(OTHERS.iter().chain(&["Does", "Stops", "Dies", "Fails", "DiesAnywhere"]).chain(&came).map(|what| (*what).into())));
}

/// Each act on small things, and each of what can happen, at each place where it can: one thing at a time, so that whatever goes
/// wrong has one reason.
#[test]
fn each_thing_that_can_happen_at_each_place_does_no_harm() {
    let new = || PathBuf::from("/w/c");
    let put = |at: &str, text: &str| Other::Put(at.into(), text.into());
    // (three pieces, only where it is asked for: it takes long)
    let large = "0123456789abcdef".repeat(150_000);
    let tree = |looks: &str| -> Vec<Other> {
        let folders = ["/w/a/b", "/w/a/d"].map(|at| Other::Folder(at.into()));
        let small = folders.into_iter().chain([put("/w/a/b/c", "two"), put("/w/a/b/d", "three"), Other::Link("/w/a/c".into(), "a".into()), Other::Mode("/w/a/b".into(), 0o500)]);
        small.chain((looks == LARGE).then(|| put(LARGE, &large))).collect()
    };
    // (whoever can't do something doesn't do it. All of this can be done)
    let disk = Disk::default();
    disk.folder("/w/a");
    tree(LARGE).iter().for_each(|other| on_made(&disk, &as_done(&disk, other).expect("it can be done")));
    let acts = [
        ("/w/a", Act::Folder("/w/a/x".into(), 0o777)),
        ("/w/a", Act::Folder("/w/new/a".into(), 0o777)),
        ("/w/a", Act::Folders("/w/new/er/a".into())),
        ("/w/a", Act::Filled("/w/a/x".into(), 0o777, vec![("a".into(), "one".into()), ("b/c".into(), "two".into())])),
        ("/w/a", Act::File("/w/a/x".into(), "one".into(), 0o666)),
        ("/w/a", Act::Link("/w/a/x".into(), "/w/a")),
        ("/w/a", Act::Move(None, new())),
        ("/w/b", Act::Move(None, "/w/a/x".into())),
        ("/w/a/a", Act::Move(None, new())),
        ("/w/a", Act::Move(None, "/w/A".into())),
        ("/w/a", Act::Copy(None, new(), None)),
        ("/w/b", Act::Copy(None, "/w/a/x".into(), None)),
        (LARGE, Act::Copy(None, new(), None)),
        ("/w/a", Act::Trash(None)),
        ("/w/a/a", Act::Trash(None)),
        ("/w/a", Act::BringBack(None)),
        ("/w/a/a", Act::BringBack(None)),
        ("/w/a", Act::Remove(None, true)),
        ("/w/a/b", Act::Remove(None, true)),
        ("/w/a/a", Act::Remove(None, true)),
        ("/w/a/d", Act::Remove(None, true)),
        ("/w/a", Act::Remove(None, false)),
    ];
    let rename = |from: &str, to: &str| Other::Rename(from.into(), to.into());
    let others = [
        put("/w/c", "theirs"),
        Other::Folder(new()),
        put("/w/a/x", "theirs"),
        Other::Edit("/w/b".into()),
        Other::PutAnew("/w/b".into(), "two".into()),
        Other::Edit("/w/a/a".into()),
        Other::PutAnew("/w/a/a".into(), "one".into()),
        put("/w/a/e", "theirs"),
        put("/w/a/b/e", "theirs"),
        put("/w/a/d/e", "theirs"),
        Other::Name("/w/a/a".into(), "/w/e".into()),
        rename("/w/a", "/home/ada/a"),
        rename("/w/a", "/w/b"),
        rename("/w/b", "/w/a"),
        rename("/w/b", "/w/a/a"),
        rename("/w/a/b", "/w/a/d"),
        Other::Delete("/w/a".into()),
        Other::Delete("/w/b".into()),
        Other::Delete("/w/a/a".into()),
        Other::Mode("/w/a".into(), 0),
        Other::Mode("/w".into(), 0o500),
        Other::Mode("/w".into(), 0),
        Other::Mount("/w/a/d".into()),
        Other::Edit(TRASH[0].into()),
        Other::PutAnew(TRASH[0].into(), "theirs".into()),
        Other::Delete(TRASH[0].into()),
        rename(TRASH[0], "/w/e"),
        rename(TRASH[2], "/w/e"),
        rename(TRASH[3], "/w/e"),
        Other::Mode(TRASH[2].into(), 0),
        Other::Mode(TRASH[3].into(), 0),
        Other::Edit(LARGE.into()),
        put(LARGE, "theirs"),
        Other::Room(0),
        Other::Room(4),
        Other::Room(1 << 20),
        Other::Within("x".into()),
        Other::Within("a".into()),
        Other::Within("b/x".into()),
    ];
    let happens = others.into_iter().map(Meanwhile::Does).chain([Meanwhile::Stops, Meanwhile::Dies, Meanwhile::Fails(1), Meanwhile::Fails(usize::MAX), Meanwhile::DiesAnywhere]);
    let happens: Vec<_> = happens.collect();
    // (whether names are the same in another case, and what the system's own Trash says, where it makes a difference)
    let worlds = |act: &Act| match act {
        Act::Move(..) => vec![(None, None), (Some(true), None), (Some(false), None)],
        Act::Trash(_) | Act::BringBack(_) => vec![(None, None), (None, Some(true)), (None, Some(false))],
        _ => vec![(None, None)],
    };
    let all: Vec<_> = acts.iter().flat_map(|act| happens.iter().flat_map(move |what| worlds(&act.1).into_iter().map(move |world| (act, what, world)))).collect();
    let wrong = std::sync::Mutex::new(Reached::new());
    let reached = each(&all, |((looks, act), what, (ignores_case, systems_trash)), reached| {
        for after in 0.. {
            let does = |before, act, meanwhile| Does { before, looks: looks.into(), act, meanwhile };
            let meanwhile = vec![(after, (*what).clone())];
            let steps = match act {
                Act::BringBack(_) => vec![does(tree(looks), Act::Trash(None), vec![]), does(vec![], act.clone(), meanwhile)],
                _ => vec![does(tree(looks), act.clone(), meanwhile)],
            };
            let was = reached.get(&name(what)).copied();
            let done = history(&History { ignores_case: *ignores_case, systems_trash: *systems_trash, steps }, reached);
            if let Err(why) = done {
                note(&mut wrong.lock().unwrap(), format!("{what:?} at {after}, case {ignores_case:?}, trash {systems_trash:?}: {why}"));
            } else if reached.get(&name(what)).copied() == was {
                break;
            }
        }
    });
    let wrong: Vec<_> = wrong.into_inner().unwrap().into_keys().collect();
    assert!(wrong.is_empty(), "{} of them: {}", wrong.len(), wrong.join("\n\n"));
    all_reached(&reached, WHYS.iter().map(|why| name(why)).chain(LEFT.map(String::from)));
}
/// All that an act can say, but for what only this machine's disk has.
const WHYS: [Hitch; 10] =
    [Hitch::NotEmpty, Hitch::Missing, Hitch::Changed, Hitch::Taken, Hitch::NoFolder, Hitch::OtherDisk, Hitch::NoAccess, Hitch::Full, Hitch::Stopped, Hitch::Failed(deckhand_files::acts::Errno::IO)];
const LARGE: &str = "/w/large";
const LEFT: [&str; 2] = ["left: what it was about", "left: what it made"];
