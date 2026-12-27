//! Says whether an act did harm, or said what isn't so. It knows nothing of how one is done: it has the disk before the act, right
//! before and after each thing that others did meanwhile, and after it, and the answer.
//!
//! What others did is known. So it is known how everything has to be if the act did nothing, and the rest is the act's.

use std::collections::{BTreeMap, BTreeSet};

use deckhand_files::acts::is_own;

use super::super::*;

/// The user's mask.
const MASK: u32 = 0o022;

/// The number of a folder, and a name in it.
type Name = (u64, OsString);
/// A thing as it is, or should be.
#[derive(Clone, PartialEq)]
pub struct Stands {
    pub at: BTreeSet<Name>,
    is: Thing,
    text: Vec<u8>,
}
/// All things by their numbers. The made-up disk never gives one twice.
#[derive(Clone)]
pub struct World {
    pub all: BTreeMap<u64, Stands>,
    ignores_case: bool,
    /// Where the folders of the Trash really are, or would be made: its files, and its notes. (The user's Trash can be a link.)
    trash: [PathBuf; 2],
}
const ROOT: u64 = 1;
impl World {
    pub fn of(disk: &Disk, ignores_case: bool) -> Self {
        let mut folders = BTreeMap::from([(PathBuf::from("/"), ROOT)]);
        let mut all = BTreeMap::<_, Stands>::new();
        for (at, is, text) in disk.all() {
            let (n, name) = (is.id.ino, (folders[at.parent().unwrap()], at.file_name().unwrap().to_owned()));
            folders.insert(at, n);
            all.entry(n).or_insert(Stands { at: BTreeSet::new(), is, text }).at.insert(name);
        }
        let above = disk.real(TRASH[4]).unwrap_or_else(|| TRASH[4].into());
        let trash = ["files", "info"].map(|name| disk.real(above.join(name)).unwrap_or_else(|| above.join(name)));
        Self { all, ignores_case, trash }
    }
    /// As the disk tells names apart. (What goes back has its name as the caller wrote it.)
    fn folded(&self, name: &OsStr) -> OsString {
        name.to_str().filter(|_| self.ignores_case).map_or_else(|| name.into(), |name| name.to_lowercase().into())
    }
    fn child(&self, folder: u64, name: &OsStr) -> Option<u64> {
        let is_it = |its: &Name| its.0 == folder && (its.1 == name || self.folded(&its.1) == self.folded(name));
        self.all.iter().find(|(_, it)| it.at.iter().any(is_it)).map(|(n, _)| *n)
    }
    /// What this way leads to from there, without following a link.
    fn from(&self, folder: u64, way: &Path) -> Option<u64> {
        way.iter().try_fold(folder, |folder, name| self.child(folder, name))
    }
    pub fn at(&self, path: &Path) -> Option<u64> {
        self.from(ROOT, path.strip_prefix("/").ok()?)
    }
    /// The name that this path would be.
    fn name(&self, path: &Path) -> Option<Name> {
        Some((self.at(path.parent()?)?, self.folded(path.file_name()?)))
    }
    fn has(&self, n: u64, name: &Name) -> bool {
        self.all.get(&n).is_some_and(|it| it.at.iter().any(|(folder, its)| (*folder, self.folded(its)) == *name))
    }
    pub fn paths(&self, n: u64) -> Vec<PathBuf> {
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
    pub fn goes_on(&mut self, before: &Self, after: &Self) {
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
    /// Whether the user may do everything in the folders above.
    fn is_open(&self, path: &Path) -> bool {
        path.ancestors().skip(1).filter_map(|above| self.all.get(&self.at(above)?)).all(|above| above.is.mode & 0o700 == 0o700)
    }
}

/// An act that is over.
pub struct Case<'a> {
    pub act: &'a Act,
    pub named: Option<Named>,
    /// Where something was to be, or to come.
    pub to: Option<PathBuf>,
    /// `None`: the core was killed.
    pub said: Option<Said>,
    pub was: World,
    /// The disk before and after each thing that others did: all that they did right before one call of the act is one.
    pub others: Vec<(World, World)>,
    pub now: World,
    /// The disk itself didn't do what it was told, so not everything could be put right.
    pub broke: bool,
    /// Nothing happened to it but that.
    pub only_killed: bool,
}
pub type Checked = Result<(), String>;
macro_rules! ensure {
    ($is:expr, $($why:tt)*) => { if !$is { return Err(format!($($why)*)); } };
}
/// What was to be made by one name in it.
struct Asked {
    kind: Kind,
    /// Of a link, where it leads.
    text: Vec<u8>,
    /// One of these. (A folder that somebody took away before it got them has none.)
    modes: Vec<u32>,
    /// Whether nobody would hear if it isn't there.
    may_miss: bool,
}

impl Case<'_> {
    pub fn check(&self, reached: &mut Reached) -> Checked {
        let mut wanted = self.was.clone();
        self.others.iter().for_each(|(before, after)| wanted.goes_on(before, after));
        for (n, it) in &wanted.all {
            self.nothing_is_lost(*n, it, reached)?;
        }
        self.nothing_is_new(&wanted, reached)?;
        self.made_is_what_was_asked_for(&wanted, reached)?;
        let Some(said) = &self.said else { return Ok(()) };
        if let Some(left) = &said.left {
            self.something_is_left(said, left, &wanted, reached)?;
        }
        if said.is_done { self.is_done(said, &wanted) } else { Ok(()) }
    }

    /// Every time when the act can have looked last: now, and right before each thing that others did.
    fn moments(&self) -> impl Iterator<Item = &World> {
        [&self.now].into_iter().chain(self.others.iter().rev().map(|(before, _)| before))
    }
    fn worlds(&self) -> impl Iterator<Item = &World> {
        [&self.was].into_iter().chain(self.others.iter().flat_map(|(before, after)| [before, after])).chain([&self.now])
    }
    fn item(&self) -> Option<u64> {
        self.named.as_ref().map(|named| named.what.item.is.id.ino)
    }
    /// The name that this path is, or was in the middle of the act.
    fn names(&self, path: &Path) -> BTreeSet<Name> {
        self.worlds().filter_map(|world| world.name(path)).collect()
    }
    /// Each name that is to go, and what has it.
    fn listed(&self) -> Vec<(Name, &Thing)> {
        let Some(Named { what: Listed { item, entries: holds, .. }, note }) = &self.named else { return vec![] };
        let one = |it: &Item| self.names(it.at.path()).into_iter().collect::<Vec<_>>();
        match self.act {
            Act::Remove(..) => {
                let folders: BTreeMap<&Path, u64> = [(Path::new(""), item.is.id.ino)].into_iter().chain(holds.iter().map(|entry| (entry.way.path(), entry.is.id.ino))).collect();
                let name = |way: &Path| Some((*folders.get(way.parent()?)?, self.now.folded(way.file_name()?)));
                one(item).into_iter().map(|name| (name, &item.is)).chain(holds.iter().filter_map(|entry| Some((name(entry.way.path())?, &entry.is)))).collect()
            }
            // (its note, which says nothing any more)
            Act::BringBack(_) => note.iter().flat_map(|note| one(note).into_iter().map(|name| (name, &note.is))).collect(),
            _ => vec![],
        }
    }
    /// What is left, where that says. (The way there may not be text by now. Then the answer has it as it can be read.)
    fn left(&self) -> Option<u64> {
        let left = self.said.as_ref()?.left.as_ref()?;
        let in_one = |world: &World| world.at(left).or_else(|| world.all.keys().find(|n| world.paths(**n).iter().any(|path| path.to_string_lossy() == left.to_string_lossy())).copied());
        self.moments().take(2).find_map(in_one)
    }

    // ---- what was there

    fn nothing_is_lost(&self, n: u64, it: &Stands, reached: &mut Reached) -> Checked {
        let its = || self.was.paths(n).into_iter().chain(self.now.paths(n)).collect::<Vec<_>>();
        let is_as_it_was = self.said.as_ref().is_some_and(|said| !said.is_done && said.left.is_none());
        let folded = |at: &BTreeSet<Name>| at.iter().map(|(folder, name)| (*folder, self.now.folded(name))).collect::<BTreeSet<_>>();
        let (should, here) = (folded(&it.at), self.now.all.get(&n));
        let is_at = here.map_or(BTreeSet::new(), |here| folded(&here.at));
        let (mut lost, new): (Vec<_>, Vec<_>) = (should.difference(&is_at).collect(), is_at.difference(&should).collect());
        // (nobody can tell what went, as the system doesn't say: it is where the user finds it)
        let said_nothing = self.said.as_ref().is_some_and(|said| said.is_done && said.there.is_empty());
        if said_nothing && matches!(self.act, Act::Trash(_)) && self.now.paths(n).iter().any(|path| path.starts_with("/home/ada/.Trash")) {
            return Ok(());
        }
        ensure!(new.len() < 2, "{:?} has more names than it had", its());
        if let Some(new) = new.first() {
            let from = lost.iter().position(|old| self.may_have_put(n, old, new));
            lost.remove(from.ok_or_else(|| format!("{:?} is there now, and it was there: {:?}", self.now.paths(n), self.was.paths(n)))?);
            note(reached, "something has another place");
        }
        ensure!(lost.is_empty() || !is_as_it_was, "{:?} is gone, and it says that nothing was done", its());
        ensure!(lost.iter().all(|name| self.may_go(n, it, name, here.is_some())), "{:?} is gone, and nobody said that it may", its());
        if !lost.is_empty() {
            note(reached, "something went");
        }
        let Some(here) = here else { return Ok(()) };
        ensure!((&here.text, here.is.kind, &here.is.link) == (&it.text, it.is.kind, &it.is.link), "{:?} has another text", its());
        // (where somebody put it is their word)
        ensure!(new.is_empty() || self.now.paths(n).iter().all(|path| !path.iter().any(is_unfinished)), "{:?} is hidden", its());
        let was_named = self.item() == Some(n) || self.named.as_ref().is_some_and(|named| named.what.entries.iter().any(|entry| entry.is.id.ino == n));
        // (whoever removes a locked folder opens it. If that breaks off for good, nobody can lock it again)
        let was_opened = was_named && matches!(self.act, Act::Remove(..)) && it.is.kind == Kind::Folder && (self.said.is_none() || self.broke);
        ensure!(here.is.mode == it.is.mode || was_opened, "{:?} has other permissions: {:o}", its(), here.is.mode);
        Ok(())
    }
    /// Whether this one may have no name any more, or one less.
    fn may_go(&self, n: u64, it: &Stands, name: &Name, is_there: bool) -> bool {
        // (if it has another name, nothing of it is lost, whatever was written into it since)
        let as_seen = |seen: &Thing| seen.id.ino == n && (is_there || seen.kind != Kind::File || (seen.size, seen.written, seen.mode) == (it.is.size, it.is.written, it.is.mode));
        match self.act {
            // (what it replaces was there before, with the text that it was to have)
            Act::Save(at, ..) => self.names(at).contains(name) && self.was.at(at) == Some(n) && self.was.all[&n].text == it.text,
            _ => self.listed().iter().any(|(its, is)| its == name && as_seen(is)),
        }
    }
    /// Whether the act may have given it this new name for that old one, by what it was asked for and what it says.
    fn may_have_put(&self, n: u64, old: &Name, new: &Name) -> bool {
        let Some(Named { what: Listed { item, .. }, .. }) = &self.named else { return false };
        let is_from = self.names(item.at.path()).contains(old);
        let in_trash = |folder: u64| self.worlds().any(|world| world.paths(folder).iter().any(|path| *path == world.trash[0] || path == Path::new("/home/ada/.Trash")));
        let is_to = match self.act {
            Act::Move(..) | Act::BringBack(_) => self.to.as_ref().is_some_and(|to| self.names(to).contains(new)),
            Act::Trash(_) => in_trash(new.0),
            _ => false,
        };
        // (it is about to go, under a name that everybody sees)
        let is_aside = || {
            let named = |name: &OsStr| name.as_bytes().strip_suffix(b".removing-*").map(<[u8]>::to_vec);
            let start = named(masked(Path::new(&new.1)).as_os_str());
            old.0 == new.0 && self.listed().iter().any(|(name, _)| name == old) && start.is_some_and(|start| start.len() >= old.1.len().min(190) && old.1.as_bytes().starts_with(&start))
        };
        match &self.said {
            None => is_from && is_to || is_aside(),
            Some(said) if said.is_done => is_from && is_to && Some(n) == self.item() || matches!(self.act, Act::BringBack(_)) && is_aside(),
            Some(_) if self.left() == Some(n) => is_from,
            Some(_) => is_aside() && self.left().is_some_and(|left| self.now.is_within(n, left)),
        }
    }

    // ---- what is new

    /// Where it was when somebody first saw it.
    fn first(&self, n: u64) -> PathBuf {
        self.worlds().find_map(|world| world.paths(n).pop()).expect("it is there now")
    }
    fn others_did(&self, what: impl Fn(&World, &World) -> bool) -> bool {
        self.others.iter().any(|(before, after)| what(before, after))
    }
    fn others_changed<T: PartialEq>(&self, n: u64, what: impl Fn(&Stands) -> T) -> bool {
        self.others_did(|before, after| before.all.get(&n).zip(after.all.get(&n)).is_some_and(|(was, is)| what(was) != what(is)))
    }
    fn others_made(&self, n: u64) -> bool {
        self.others_did(|before, after| !before.all.contains_key(&n) && after.all.contains_key(&n))
    }
    /// Whether this was where the act was to put something, whole, and somebody has given that another name since. The act can't say
    /// where it is then. (If they moved the folder that it is in, it can.) Of several folders that was to be each new one.
    fn others_took(&self, n: u64) -> bool {
        let is_it = |before: &World, after: &World, it: u64| before.is_within(n, it) && after.all.get(&it).is_some_and(|now| now.at != before.all[&it].at);
        let all: Vec<&Path> = match self.act {
            Act::Folders(to) => to.ancestors().skip(1).take_while(|at| self.was.at(at).is_none()).collect(),
            _ => self.to.as_deref().into_iter().collect(),
        };
        self.others_did(|before, after| all.iter().filter_map(|at| before.at(at)).any(|it| is_it(before, after, it)))
    }
    fn nothing_is_new(&self, wanted: &World, reached: &mut Reached) -> Checked {
        let mut hidden = BTreeSet::new();
        // (what somebody else has changed is theirs)
        let is_theirs = |n: u64| self.others_changed(n, |it| (it.text.clone(), it.is.mode));
        for (n, it) in self.now.all.iter().filter(|(n, _)| !wanted.all.contains_key(n) && !is_theirs(**n)) {
            let path = &self.now.paths(*n)[0];
            // (the folders of the Trash stay, and a note that somebody took elsewhere is theirs)
            let was_in_trash = |n: u64| {
                let first = self.first(n);
                ["/home/ada/.local", "/home/ada/.Trash"].iter().any(|trash| first.starts_with(trash)) || self.worlds().any(|world| world.trash.iter().any(|trash| first.starts_with(trash)))
            };
            let is_trash = match it.is.kind {
                Kind::Folder => was_in_trash(*n) || it.at.iter().any(|(above, _)| was_in_trash(*above)),
                _ => was_in_trash(*n) && self.first(*n) != *path,
            };
            if matches!(self.act, Act::Trash(_)) && is_trash {
                continue;
            }
            if let Some(said) = &self.said {
                let is_said = said.there.iter().any(|(_, it)| self.now.is_within(*n, it.id.ino));
                let is_left = self.left().is_some_and(|left| self.now.is_within(*n, left));
                // (what stays in the Trash has its note)
                let is_note = said.left.as_ref().is_some_and(|left| path.with_extension("").file_name() == left.file_name()) && path.extension().is_some_and(|end| end == "trashinfo");
                let was_taken = !said.is_done && self.others_took(*n);
                ensure!(is_said || is_left || is_note || was_taken, "{path:?} is new, and it doesn't say so");
                continue;
            }
            if let Some(at) = path.iter().position(is_unfinished) {
                hidden.insert(path.iter().take(at + 1).collect::<PathBuf>());
                continue;
            }
            let is_note = matches!(self.act, Act::Trash(_)) && self.worlds().any(|world| path.starts_with(&world.trash[1]));
            let is_whole = match self.act {
                Act::Folders(_) => it.is.kind == Kind::Folder,
                Act::Copy(..) | Act::Folder(..) | Act::Filled(..) | Act::File(..) | Act::Link(..) | Act::Save(..) => {
                    self.to.as_ref().and_then(|to| self.now.at(to)).is_some_and(|to| self.now.is_within(*n, to))
                }
                _ => false,
            };
            ensure!(is_note || is_whole, "the core was killed, and {path:?} is new");
        }
        ensure!(hidden.len() < 2, "the core was killed, and left more than one: {hidden:?}");
        if !hidden.is_empty() {
            note(reached, "killed with something half done");
        }
        Ok(())
    }

    /// By their names in it.
    fn asked(&self) -> Option<BTreeMap<PathBuf, Asked>> {
        let one = |kind, text: &[u8], mode: u32| Asked { kind, text: text.into(), modes: vec![mode & !MASK], may_miss: false };
        let folder = |mode| one(Kind::Folder, b"", mode | 0o700);
        Some(match self.act {
            Act::Folder(_, mode) => [("".into(), folder(*mode))].into(),
            Act::File(_, text, mode) => [("".into(), one(Kind::File, text, *mode))].into(),
            Act::Link(_, to) => [("".into(), one(Kind::Link, to.as_bytes(), 0))].into(),
            Act::Filled(_, mode, files) => {
                let folders = files.iter().flat_map(|(way, _)| way.ancestors().skip(1)).map(|way| (way.into(), folder(*mode)));
                folders.chain(files.iter().map(|(way, text)| (way.clone(), one(Kind::File, text, 0o666)))).collect()
            }
            Act::Copy(..) => self.asked_to_copy()?,
            _ => return None,
        })
    }
    fn asked_to_copy(&self) -> Option<BTreeMap<PathBuf, Asked>> {
        let Listed { item, entries: holds, .. } = &self.named.as_ref()?.what;
        let copied = self.said.as_ref().and_then(|said| said.copied.as_ref());
        // (nobody heard how far it came, if anything else happened)
        let is_known = copied.is_some() || self.only_killed;
        let ways = [(Path::new(""), &item.is)].into_iter().chain(holds.iter().map(|entry| (entry.way.path(), &entry.is)));
        let is_missing = |way: &Path| copied.is_some_and(|copied| copied.missing.iter().any(|(missing, _)| way.starts_with(missing.path())));
        let one = |is: &Thing| {
            let text = self.worlds().filter_map(|world| world.all.get(&is.id.ino)).find(|it| it.is.written == is.written).map(|it| it.text.clone()).unwrap_or_default();
            // (a folder's as they are by then. If they can't be set, it is the user's alone)
            let modes = self.worlds().filter_map(|world| world.all.get(&is.id.ino)).map(|it| it.is.mode & 0o777).chain(self.is_broken().then_some(0o700));
            Asked {
                kind: is.kind,
                text: is.link.as_ref().map_or(text, |to| to.as_bytes().into()),
                modes: if is.kind == Kind::Folder { modes.collect() } else { vec![is.mode & 0o777, if self.is_broken() { 0o600 } else { is.mode & 0o777 }] },
                may_miss: !is_known || (copied.is_none() && (is.sign_in == SignIn::Is || is.kind == Kind::Other)),
            }
        };
        let reached = copied.map_or(holds.len(), |copied| copied.reached);
        Some(ways.take(reached + 1).filter(|(way, _)| !is_missing(way)).map(|(way, is)| (way.into(), one(is))).collect())
    }
    fn is_broken(&self) -> bool {
        self.broke || self.said.is_none()
    }
    fn made_is_what_was_asked_for(&self, wanted: &World, reached: &mut Reached) -> Checked {
        let (Some(to), Some(asked)) = (&self.to, self.asked()) else { return Ok(()) };
        let root = match &self.said {
            Some(said) if said.is_done => said.there.first().map(|(_, is)| is.id.ino),
            Some(_) => return Ok(()),
            None => self.now.at(to).filter(|n| !wanted.all.contains_key(n)),
        };
        let Some(root) = root else { return if self.said.is_none() { Ok(()) } else { Err("it says that it made nothing".into()) } };
        ensure!(!wanted.all.contains_key(&root) && !self.was.all.contains_key(&root), "it says that it made {to:?}, and somebody else did");
        // (it may have been taken away since)
        let Some(world) = self.moments().find(|world| world.all.contains_key(&root)) else { return Err(format!("it says that it made {to:?}, and it never was")) };
        let Some(above) = world.paths(root).pop() else { return Ok(()) };
        let is_theirs = |n: u64| wanted.all.contains_key(&n) || self.others_made(n);
        for (n, it) in world.all.iter().filter(|(n, _)| !is_theirs(**n)) {
            let Some(way) = world.paths(*n).iter().find_map(|path| path.strip_prefix(&above).ok().map(Path::to_owned)) else { continue };
            let Some(asked) = asked.get(&way) else {
                ensure!(self.others_changed(*n, |it| it.at.clone()), "{way:?} in {to:?} is nothing that was asked for");
                continue;
            };
            let text = it.is.link.as_ref().map_or(&it.text[..], |to| to.as_bytes());
            ensure!((it.is.kind, text) == (asked.kind, &asked.text) || self.others_changed(*n, |it| it.text.clone()), "{way:?} in {to:?} isn't what was asked for");
            let was_taken = matches!(self.act, Act::Copy(..)) && !self.now.all.contains_key(n);
            ensure!(asked.modes.contains(&it.is.mode) || was_taken || self.others_changed(*n, |it| it.is.mode), "{way:?} in {to:?} has other permissions: {:o}", it.is.mode);
        }
        for (way, _) in asked.iter().filter(|(_, asked)| !asked.may_miss) {
            let others_took = self.others_did(|before, after| before.from(root, way).is_some_and(|n| after.from(root, way) != Some(n)));
            ensure!(world.from(root, way).is_some_and(|n| !is_theirs(n)) || others_took, "{way:?} isn't in {to:?}, and it doesn't say so");
        }
        note(reached, if matches!(self.act, Act::Copy(..)) { "copied" } else { "made what was asked for" });
        Ok(())
    }

    // ---- what it says

    fn something_is_left(&self, said: &Said, left: &Path, wanted: &World, reached: &mut Reached) -> Checked {
        let Some(n) = self.left() else {
            // (it made that, and when it wanted to know whether it is still there, the disk didn't say. That isn't *nothing is there*)
            ensure!(self.broke && left.file_name().is_some_and(is_own), "it says that something is left at {left:?}, and nothing is");
            note(reached, "left: nobody can say");
            return Ok(());
        };
        if self.others.is_empty() && !self.broke {
            // (whoever cancels it gets it back, as long as that is all of it)
            let is_half = matches!(self.act, Act::Remove(..)) && self.listed().iter().any(|(name, is)| Some(is.id.ino) != self.item() && !self.now.has(is.id.ino, name));
            ensure!(is_half, "nobody was in its way, and something is left: {:?}", said.text);
        }
        let what = if Some(n) == self.item() {
            "left: what it was about"
        } else if wanted.all.contains_key(&n) {
            "left: what somebody else put there"
        } else {
            "left: what it made"
        };
        note(reached, what);
        Ok(())
    }
    /// It is done, by what was asked for alone.
    fn is_done(&self, said: &Said, wanted: &World) -> Checked {
        for (path, is) in &said.there {
            self.is_there(path, is)?;
        }
        let first = || said.there.first().map(|(path, is)| (&**path, is.id.ino));
        let (to, n) = match self.act {
            Act::Move(..) | Act::BringBack(_) => (self.to.as_deref(), self.item()),
            Act::Trash(_) if said.there.is_empty() => {
                let gone = self.item().is_none_or(|n| self.moments().any(|world| world.at(self.named.as_ref().unwrap().what.item.at.path()) != Some(n)));
                ensure!(gone, "it says that it is in the Trash, and it is there");
                return Ok(());
            }
            Act::Trash(_) => (first().map(|(path, _)| path).filter(|path| path.starts_with("/home/ada/.Trash") || self.worlds().any(|world| path.starts_with(&world.trash[0]))), self.item()),
            Act::Remove(..) => return self.is_removed(),
            Act::Save(at, text, _) => return self.is_saved(said, at, text),
            Act::Folders(to) => return self.has_folders_above(to),
            Act::List(..) => return said.listed.as_ref().map_or(Ok(()), |listed| self.list_is_true(listed)),
            // ([`Self::made_is_what_was_asked_for`] has the rest)
            Act::Folder(..) | Act::Filled(..) | Act::File(..) | Act::Link(..) | Act::Copy(..) => (self.to.as_deref(), first().map(|(_, n)| n)),
            Act::Read(..) | Act::Remember(..) | Act::At(..) | Act::Nothing => return Ok(()),
        };
        ensure!(to.is_some() && first() == to.zip(n), "it was to be {n:?} at {to:?}, and it says {:?}", said.text);
        let Some(Named { what: Listed { item, .. }, note }) = self.named.as_ref().filter(|_| !matches!(self.act, Act::Copy(..))) else { return Ok(()) };
        let is_moved = |world: &World| {
            let (it, old) = (&world.all[&n.unwrap()], item.at.path());
            to == Some(old) || !world.at(old.parent().unwrap()).is_some_and(|folder| it.at.contains(&(folder, old.file_name().unwrap().into())))
        };
        ensure!(self.moments().any(|world| world.at(to.unwrap()) == n && is_moved(world)), "it says that it is at {to:?}, and it is where it was, too");
        if let Some(trashed) = &said.trashed {
            ensure!(trashed.was == item.at, "it was at {:?}, and it says {:?}", item.at.path(), trashed.was.path());
            return self.is_noted(said, item);
        }
        // (whoever changed it, or locked it in, keeps it)
        let is_known = |note: &Item| {
            let its = |world: &World| world.at(note.at.path()).map(|n| (n, world.all[&n].is.written, world.all[&n].is.mode));
            its(wanted) == Some((note.is.id.ino, note.is.written, note.is.mode)) && self.worlds().all(|world| world.is_open(note.at.path()))
        };
        let is_left = |note: &Item| self.now.at(note.at.path()) == Some(note.is.id.ino);
        ensure!(self.broke || !note.as_ref().is_some_and(|note| is_known(note) && is_left(note)), "it is back, and its note is in the Trash");
        Ok(())
    }
    /// It is at this path, as the answer has it: now, or right before somebody else did something to it.
    fn is_there(&self, path: &Path, is: &Thing) -> Checked {
        let n = is.id.ino;
        // (a file that was there keeps its name as it is written)
        let is_spelled = |world: &World| matches!(self.act, Act::Save(..)) || world.all[&n].at.iter().any(|(_, name)| Some(&**name) == path.file_name());
        ensure!(self.moments().any(|world| world.at(path) == Some(n) && is_spelled(world)), "it says that {path:?} is there, and it isn't");
        let is_so = |what: &dyn Fn(&Thing) -> bool| self.moments().filter_map(|world| world.all.get(&n)).any(|it| what(&it.is));
        ensure!(is_so(&|it| (it.kind, it.size, &it.link) == (is.kind, is.size, &is.link)), "{path:?} is something else than it says");
        ensure!(is.kind == Kind::Folder || is_so(&|it| it.written == is.written), "{path:?} was written at another time than it says");
        ensure!(is_so(&|it| it.mode == is.mode) || !self.now.all.contains_key(&n), "{path:?} has other permissions than it says: {:o}", is.mode);
        ensure!(is_so(&|it| it.names == is.names), "{path:?} hasn't as many names as it says: {}", is.names);
        Ok(())
    }
    /// What the Trash of Linux has beside it.
    fn is_noted(&self, said: &Said, item: &Item) -> Checked {
        let [(path, _), (note, is)] = &said.there[..] else { return Ok(()) };
        ensure!(self.worlds().any(|world| note.parent() == Some(&world.trash[1])) && note.with_extension("").file_name() == path.file_name(), "{note:?} isn't the note of {path:?}");
        let text = self.moments().find_map(|world| world.all.get(&is.id.ino)).map(|it| String::from_utf8_lossy(&it.text).into_owned()).unwrap_or_default();
        let was = text.lines().find_map(|line| line.strip_prefix("Path=")).map(unescaped);
        ensure!(was.as_deref() == Some(item.at.path().as_os_str().as_bytes()) || self.others_changed(is.id.ino, |it| it.text.clone()), "the note says {text:?}");
        Ok(())
    }
    /// Exactly the names on the list are gone, each by itself. (That no other is, [`Self::nothing_is_lost`] says.)
    fn is_removed(&self) -> Checked {
        for (name, is) in self.listed() {
            let n = is.id.ino;
            let is_back = self.others_did(|before, after| !before.has(n, &name) && after.has(n, &name));
            ensure!(!self.now.has(n, &name) || is_back, "it says that it is removed, and {:?} is there", self.now.paths(n));
        }
        Ok(())
    }
    fn is_saved(&self, said: &Said, at: &Path, text: &[u8]) -> Checked {
        let Some((path, is)) = said.there.first() else { return Err("it doesn't say what it saved".into()) };
        let modes: Vec<_> = self.worlds().filter_map(|world| world.all.get(&world.at(at)?)).map(|it| it.is.mode).chain([0o666 & !MASK]).collect();
        let is_it = |world: &World| world.at(at) == Some(is.id.ino) && world.all[&is.id.ino].text == text && !self.was.all.contains_key(&is.id.ino);
        ensure!(path == at && self.moments().any(is_it), "it says that it is saved, and {at:?} has another text");
        ensure!(modes.contains(&is.mode), "it is saved with other permissions: {:o}", is.mode);
        Ok(())
    }
    fn has_folders_above(&self, to: &Path) -> Checked {
        // (as far as no link is on the way)
        let is_so = |world: &World| {
            to.parent().unwrap().iter().skip(1).try_fold(ROOT, |folder, name| world.child(folder, name).ok_or(false).and_then(|n| if world.all[&n].is.kind == Kind::Link { Err(true) } else { Ok(n) }))
        };
        ensure!(self.moments().any(|world| is_so(world).map_or_else(|is_link| is_link, |_| true)), "it says that the folders above {to:?} are there, and they aren't");
        Ok(())
    }
    /// Each thing had that name in that folder while somebody looked, and where all is on the list, all that was there the whole time is.
    fn list_is_true(&self, listed: &Listed) -> Checked {
        let mut folders = BTreeMap::from([(PathBuf::new(), (listed.item.is.id.ino, listed.inside))]);
        folders.extend(listed.entries.iter().filter_map(|entry| Some((entry.way.path().to_owned(), (entry.is.id.ino, entry.inside?)))));
        let mut names = BTreeSet::new();
        for Entry { way, is, .. } in &listed.entries {
            let Some((above, _)) = folders.get(way.path().parent().unwrap()) else { return Err(format!("{:?} is in no folder of the list", way.path())) };
            let name = (*above, way.path().file_name().unwrap().to_owned());
            ensure!(self.worlds().any(|world| world.all.get(&is.id.ino).is_some_and(|it| it.at.contains(&name))), "{:?} is on the list, and it never was in that folder", way.path());
            names.insert(name);
        }
        for (way, (folder, _)) in folders.iter().filter(|(_, (_, inside))| *inside == Inside::All) {
            let always = |n: &u64, name: &Name| self.worlds().all(|world| world.all.get(n).is_some_and(|it| it.at.contains(name)));
            let missing = self.now.all.iter().flat_map(|(n, it)| it.at.iter().map(move |name| (n, name))).find(|(n, name)| name.0 == *folder && !names.contains(*name) && always(n, name));
            ensure!(missing.is_none(), "all of {way:?} is on the list, it says, and {:?} isn't", missing.map(|(_, (_, name))| name));
        }
        Ok(())
    }
}
/// What a note says of a place: a `%` and two digits for a byte.
fn unescaped(text: &str) -> Vec<u8> {
    let mut parts = text.split('%');
    let first = parts.next().unwrap_or_default().as_bytes().to_vec();
    parts.fold(first, |bytes, part| [&bytes[..], &[u8::from_str_radix(&part[..2], 16).unwrap()], &part.as_bytes()[2..]].concat())
}
