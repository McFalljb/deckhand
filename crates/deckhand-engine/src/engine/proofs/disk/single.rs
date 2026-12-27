//! What the other two don't show: how a domain uses the acts, and single cases.

use std::{ffi::OsStr, fs, os::unix::ffi::OsStrExt, time::Duration};

use deckhand_files::acts::{Errno, Id, Sync};

use deckhand_protocol::{
    command::{desk::Done, files::DiskHasNothing},
    error::{ErrorCode, Refusal},
};
use sha2::Digest as _;

use super::{super::row, same::Root, *};
use crate::engine::{
    Cx, Outcome, Step, Unasked,
    io::{Effect, Outside, Pool, Work},
    on,
    testing::{
        a_worker,
        disk::{Steps, real},
    },
};
use crate::engine::{proofs::Desk, testing::probe::Probe};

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
        cx.model[Probe].set("put away", &came.map_or_else(|why| why.to_string(), |made| made.map_or_else(|not| format!("{:?}", not.why), |it| it.at.name().into())));
        Ok(Done {}.into())
    }
}
impl Unasked for IsAway {}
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

fn listed(disk: &Disk, path: &str) -> Listed {
    disk.files().list(&place(path), &WHOLE).unwrap()
}

#[test]
fn a_full_disk_ends_an_act_and_is_no_half_of_it() {
    let disk = Disk::default();
    for (name, text) in [("a", "123"), ("b", "1234567890"), ("c", "1")] {
        disk.put(format!("/w/from/{name}"), text);
    }
    disk.has_room(Some(10)); // the folder, `a` and a part of `b`
    let copied = disk.files().copy(&listed(&disk, "/w/from"), &place("/w/to")).unwrap();
    assert_eq!((copied.reached, &copied.missing[..], copied.stopped), (1, &[][..], Some(Hitch::Full)));
    assert_eq!(disk.tree("/w/to"), ["a 644: 123"]);

    let was = disk.tree("/");
    disk.has_room(Some(5));
    let texts = ["a", "b"].map(|way| (Way::new(way).unwrap(), NewFile { text: b"123".to_vec().into(), mode: 0o666 }));
    let not = disk.files().make(&place("/w/new"), &New::Folder(NewFolder { mode: 0o777, files: texts.into() })).unwrap_err();
    let save = Save { to: place("/w/from/a"), text: b"1234567890".to_vec().into(), instead_of: testing::on_disk(Some(b"123")), within: None };
    let saved = disk.files().save(&save);
    assert!((not.why, not.left) == (Hitch::Full, None) && matches!(&saved, Saved::Untouched(Why::Failed(_))), "{saved:?}");
    assert_eq!(disk.tree("/"), was);
    // what was taken away left its room
    disk.has_room(Some(0));
    disk.files().remove(&listed(&disk, "/w/to")).unwrap();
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
    assert_eq!(not(files.remove(&listed(&disk, "/w/disk"))), other);
    assert_eq!(not(files.remove(&listed(&disk, "/w/disk/usb"))), other);
    disk.delete("/home/ada/.local"); // (the Trash, which was made)
    assert_eq!(disk.tree("/"), was);
    assert!(files.copy(&Listed::only(item(&disk, "/w/a")), &place("/w/disk/usb/a")).is_ok());
    assert_eq!(disk.get("/w/disk/usb/a").unwrap(), b"text");
}
/// The same on this machine, where it has two disks that a test may use.
#[test]
#[cfg(target_os = "linux")]
fn another_disk_is_another_disk_here_too() {
    use std::os::unix::fs::MetadataExt;
    let (folder, other) = (Root::new(), tempfile::tempdir_in("/dev/shm").unwrap());
    let mut files = real(&folder.1.join("home/ada"), &Steps::default());
    let at = |path: &Path| Place::new(path.to_str().unwrap()).unwrap();
    assert!(files.at(&at("/proc".as_ref()), Last::Itself).unwrap().is.unwrap().is_mount);
    let mounted: Vec<_> =
        files.list(&at("/".as_ref()), &Reach { depth: 0, ..WHOLE }).unwrap().entries.into_iter().filter(|entry| entry.is.is_mount).map(|entry| entry.way.text().unwrap().to_owned()).collect();
    assert!(mounted.contains(&"proc".into()) && !mounted.contains(&"etc".into()), "{mounted:?}");
    if folder.1.metadata().unwrap().dev() == other.path().metadata().unwrap().dev() {
        return; // (it has only the one)
    }
    let theirs = at(&other.path().join("a"));
    fs::write(theirs.path(), "text").unwrap();
    let item = Item { is: files.at(&theirs, Last::Itself).unwrap().is.unwrap(), at: theirs };
    assert_eq!(files.move_to(&item, &at(&folder.1.join("w/a"))).unwrap_err().why, Hitch::OtherDisk);
    assert_eq!(files.trash(&item).unwrap_err().why, Hitch::OtherDisk);
    assert!(files.copy(&Listed::only(item.clone()), &at(&folder.1.join("w/a"))).is_ok() && item.at.path().exists());
}

/// Two folders are exchanged in one step, on this machine's disk and on the made-up one: whatever happens in the middle, both are there, each
/// whole, and the answer says where.
#[test]
fn an_exchange_is_all_or_nothing_on_both_disks() {
    let texts = |new: &str, old: &str| [new.to_owned(), old.to_owned()];
    let (made_up, folder) = (Disk::default(), Root::new());
    let (disk, root) = (made_up.clone(), folder.1.clone());
    // (what is in `/w/new` and `/w/old`, whatever has that name by now)
    let read_made_up = move || ["/w/new/a", "/w/old/a"].map(|at| disk.get(at).map_or(String::new(), |text| String::from_utf8(text).unwrap()));
    let there = root.clone();
    let read_real = move || ["w/new/a", "w/old/a"].map(|at| fs::read_to_string(there.join(at)).unwrap_or_default());
    let (disk, there) = (made_up.clone(), root.clone());
    let replaces_made_up = move || {
        disk.rename("/w/new", "/w/away");
        disk.put("/w/new/a", "theirs");
    };
    let replaces_real = move || {
        fs::rename(there.join("w/new"), there.join("w/away")).unwrap();
        fs::create_dir(there.join("w/new")).unwrap();
        fs::write(there.join("w/new/a"), "theirs").unwrap();
    };
    made_up.put("/w/new/a", "new");
    made_up.put("/w/old/a", "old");
    for (name, text) in [("new", "new"), ("old", "old")] {
        fs::create_dir(root.join("w").join(name)).unwrap();
        fs::write(root.join("w").join(name).join("a"), text).unwrap();
    }
    struct Side<'a> {
        files: Box<dyn Files>,
        steps: &'a Steps,
        root: &'a Path,
        read: &'a dyn Fn() -> [String; 2],
        replaces: Box<dyn FnOnce()>,
    }
    let steps = Steps::default();
    let sides = [
        Side { files: Box::new(made_up.files()), steps: made_up.steps(), root: Path::new("/"), read: &read_made_up, replaces: Box::new(replaces_made_up) },
        Side { files: Box::new(real(&root.join("home/ada"), &steps)), steps: &steps, root: &root, read: &read_real, replaces: Box::new(replaces_real) },
    ];
    for Side { mut files, steps, root, read, replaces } in sides {
        let at = |files: &mut dyn Files, name: &str| {
            let Found { real, is } = files.at(&Place::new(root.join("w").join(name).to_str().unwrap()).unwrap(), Last::Itself).unwrap();
            Item { at: real, is: is.unwrap() }
        };
        let (new, old) = (at(&mut *files, "new"), at(&mut *files, "old"));
        // what is stopped or killed before it did nothing
        steps.stops(0);
        assert_eq!((files.exchange(&new, &old), read()), (Err(Hitch::Stopped.into()), texts("new", "old")));
        steps.is_cancelled(false);
        steps.dies(0);
        assert_eq!((until_killed(|| files.exchange(&new, &old)).is_none(), read()), (true, texts("new", "old")));
        // neither can go into the other
        assert_eq!(files.exchange(&new, &new).unwrap_err().why, Hitch::IntoItself);
        // each is the one that was there, under the other's name
        let (now_new, now_old) = files.exchange(&new, &old).unwrap();
        assert_eq!((now_new.at.name(), now_new.is.id, now_old.at.name(), now_old.is.id), ("old", new.is.id, "new", old.is.id));
        assert_eq!(read(), texts("old", "new"));
        // and what was named before the exchange isn't there any more
        assert_eq!((files.exchange(&new, &old), read()), (Err(Hitch::Changed.into()), texts("old", "new")));
        files.exchange(&now_new, &now_old).unwrap();
        // somebody put another one there meanwhile
        steps.meanwhile(0, replaces);
        assert_eq!((files.exchange(&new, &old), read()), (Err(Hitch::Changed.into()), texts("theirs", "old")));
    }
}
/// It isn't done in two steps: a core that is killed between them would leave nothing under the name.
#[test]
fn a_disk_that_cant_exchange_leaves_both() {
    let disk = Disk::default();
    disk.put("/w/new/a", "new");
    disk.put("/w/old/a", "old");
    let was = disk.tree("/w");
    let (new, old) = (item(&disk, "/w/new"), item(&disk, "/w/old"));
    disk.never_exchanges();
    assert_eq!(disk.files().exchange(&new, &old), Err(Hitch::Failed(Errno::INVAL).into()));
    assert_eq!(disk.tree("/w"), was);
    // nor does it reach another disk
    let disk = Disk::default();
    disk.put("/w/a/x", "one");
    disk.mount("/w/usb");
    disk.put("/w/usb/b/x", "two");
    let was = disk.tree("/w");
    assert_eq!(disk.files().exchange(&item(&disk, "/w/a"), &item(&disk, "/w/usb/b")), Err(Hitch::OtherDisk.into()));
    assert_eq!(disk.tree("/w"), was);
}

/// Then only the user can bring it back, and nobody says that Deckhand could.
#[test]
fn a_trash_can_keep_to_itself_where_something_is() {
    let disk = Disk::default();
    disk.has_the_systems_trash(false);
    disk.put("/w/a", "text");
    let trashed = disk.files().trash(&item(&disk, "/w/a")).unwrap();
    assert_eq!((trashed.was.clone(), &trashed.now, disk.get("/w/a")), (place("/w/a"), &None, None));
    assert_eq!(disk.files().bring_back(&trashed).unwrap_err().why, Hitch::Missing);
    assert!(disk.all().iter().any(|(_, _, text)| text == b"text"), "it is in the Trash");
}

/// On most disks of a Mac, `Notes.md` is there if `notes.md` is. (The random steps show it on a Mac's own.)
#[test]
fn a_name_can_be_written_in_another_way() {
    // (a disk that takes the two for one, and leaves the name as it was, says that it did it)
    for (respells, done) in [(true, Ok("Notes.md")), (false, Err(Hitch::Taken.into()))] {
        let disk = Disk::default();
        disk.ignores_case(respells);
        disk.put("/w/notes.md", "text");
        disk.name("/w/notes.md", "/w/also");
        let (notes, was) = (item(&disk, "/w/notes.md"), disk.tree("/w"));
        let mut files = disk.files();
        disk.steps().stops(0);
        assert_eq!((files.move_to(&notes, &place("/w/Notes.md")), disk.tree("/w")), (Err(Hitch::Stopped.into()), was.clone()));
        disk.steps().is_cancelled(false);
        let moved = files.move_to(&notes, &place("/w/Notes.md"));
        assert_eq!(moved.as_ref().map(|it| it.at.name()).map_err(Clone::clone), done);
        assert_eq!(disk.tree("/w") == was, done.is_err());
    }
    let disk = Disk::default();
    disk.ignores_case(true);
    disk.put("/w/Notes.md", "text");
    let mut files = disk.files();
    // somebody else's hands take it for the same, too
    disk.put_anew("/w/NOTES.md", "new");
    assert_eq!(disk.tree("/w"), ["Notes.md 644: new"]);
    disk.rename("/w/notes.md", "/w/a.md");
    disk.rename("/w/A.md", "/w/Notes.md");
    assert_eq!(disk.tree("/w"), ["Notes.md 644: new"]);
    // but another name of the same file is a name, however it is written
    disk.name("/w/Notes.md", "/w/b");
    for to in ["/w/B", "/w/b"] {
        let moved = files.move_to(&item(&disk, "/w/Notes.md"), &place(to));
        assert_eq!((moved.map_err(|not| not.why), disk.tree("/w").len()), (Err(Hitch::Taken), 2), "{to}");
    }
}

/// Which names are one is the disk's to say, and so is how a thing is called there. On this machine's disk, too.
#[test]
fn the_disk_says_how_a_name_is_written() {
    let (folder, steps) = (Root::new(), Steps::default());
    let is_one = |folder: &Path| folder.join("NAMES").exists();
    fs::write(folder.1.join("w/names"), "").unwrap();
    let here = |name: &str| Place::new(folder.1.join("w").join(name).to_str().unwrap()).unwrap();
    let mut files = real(&folder.1.join("home/ada"), &steps);
    let ignores = files.ignores_case(&here("")).unwrap();
    assert_eq!(ignores, is_one(&folder.1.join("w")));
    let there = |at: &Place| if ignores { Some(at.clone()) } else { None };
    let asked = here("NAMES");
    let is = Files::at(&mut files, &asked, Last::Itself).unwrap().is;
    assert_eq!(is.map(|is| files.spelled(&Item { at: asked, is }).unwrap()), there(&here("names")));

    let disk = Disk::default();
    disk.put("/w/Notes.md", "text");
    // (a second name of the same file, and one that isn't ASCII: neither is meant)
    disk.name("/w/Notes.md", "/w/also");
    disk.put("/w/n\u{f6}tes.md", "other");
    assert!(!disk.files().ignores_case(&place("/w")).unwrap());
    disk.ignores_case(true);
    let mut files = disk.files();
    assert!(files.ignores_case(&place("/w")).unwrap());
    for (asked, is) in [("/w/notes.md", "/w/Notes.md"), ("/w/Notes.md", "/w/Notes.md"), ("/w/ALSO", "/w/also"), ("/w/N\u{d6}TES.md", "/w/n\u{f6}tes.md")] {
        assert_eq!(files.spelled(&item(&disk, asked)).unwrap(), place(is), "{asked}");
    }
}

/// Another file in its place has the same text, and isn't the one that was meant.
#[test]
fn a_save_can_be_over_one_very_file() {
    let (disk, folder, steps) = (Disk::default(), Root::new(), Steps::default());
    let one = |files: &mut dyn Files, root: &Path, puts_anew: &dyn Fn(&str)| {
        let at = Place::new(root.join("w/a").to_str().unwrap()).unwrap();
        let text = |text: &str| Sha256(sha2::Sha256::digest(text).into());
        let save = |was: &str, to: &str| Save { to: at.clone(), text: to.as_bytes().into(), instead_of: OnDisk::File(DiskHas { hash: text(was) }), within: None };
        puts_anew("text");
        let is = files.at(&at, Last::Itself).unwrap().is.unwrap();
        puts_anew("text");
        assert!(matches!(files.save_over(&is, &save("text", "new")), Saved::Untouched(Why::Changed)));
        let is = files.at(&at, Last::Itself).unwrap().is.unwrap();
        assert!(matches!(files.save_over(&is, &save("other", "new")), Saved::Untouched(Why::Changed)));
        assert!(matches!(files.save_over(&is, &save("text", "new")), Saved::Saved(_) | Saved::NotKept(..)));
        files.read(&at, 100, Over::Refuse).unwrap().bytes
    };
    let on_disk = disk.clone();
    assert_eq!(one(&mut disk.files(), "/".as_ref(), &|text| on_disk.put_anew("/w/a", text)), b"new");
    let puts_anew = |text: &str| {
        // (at no time do the two have one number)
        fs::write(folder.1.join("w/other"), text).unwrap();
        fs::rename(folder.1.join("w/other"), folder.1.join("w/a")).unwrap();
    };
    assert_eq!(one(&mut real(&folder.1.join("home/ada"), &steps), &folder.1, &puts_anew), b"new");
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
            let copied = files.copy(&Listed::only(Item { at: at("a"), is: is.clone() }), &at("b"));
            said.push(copied.map(|copied| copied.is.is.size).map_err(|not| (not.why, not.left)));
            steps.forget();
        }
        said
    };
    let stopped = Err((Hitch::Stopped, None));
    let wanted = [stopped.clone(), stopped.clone(), stopped, Ok(text.len() as u64)];
    assert_eq!(one(&mut disk.files(), disk.steps(), "/".as_ref()), wanted);
    assert_eq!(one(&mut real(&folder.1.join("home/ada"), &steps), &steps, &folder.1), wanted);
    assert!(disk.get("/w/b").unwrap() == text.as_bytes() && fs::read(folder.1.join("w/b")).unwrap() == text.as_bytes());
}

/// A text is on the disk before its name is, and whatever it is, one full sync is enough for it.
#[test]
fn what_was_made_is_on_the_disk_before_it_has_its_name() {
    let text = || NewFile { text: b"text".to_vec().into(), mode: 0o666 };
    let files = ["a", "b/c", "b/d/e"].map(|way| (Way::new(way).unwrap(), text())).to_vec();
    let given = vec![Sync::Given; 5]; // (three files, and the two folders in it)
    for (what, first) in [(New::Folder(NewFolder { mode: 0o777, files }), given), (New::File(text()), vec![])] {
        let disk = Disk::default();
        let seen = std::rc::Rc::new(std::cell::RefCell::new(vec![]));
        for step in 0..20 {
            let seen = seen.clone();
            disk.meanwhile(step, move |disk| seen.borrow_mut().push(disk.unsynced("/w")));
        }
        disk.files().make(&place("/w/new"), &what).unwrap();
        assert_eq!(seen.borrow().last(), Some(&vec!["/w".into()]), "right before it gets its name");
        assert_eq!((disk.unsynced("/w"), disk.syncs()), (vec![], [first, vec![Sync::InOrder, Sync::Kept]].concat()));
    }
}

/// A copy isn't on the drive when it is made. Once somebody asks, all of it is, by one full sync, and so is its name.
#[test]
fn a_copy_is_kept_when_somebody_asks() {
    let disk = Disk::default();
    ["/w/from/a", "/w/from/b/c"].iter().for_each(|path| disk.put(path, "text"));
    disk.link("/w/from/link", "a");
    disk.folder("/w/to");
    let copied = disk.files().copy(&listed(&disk, "/w/from"), &place("/w/to/new")).unwrap();
    disk.syncs();
    let names = |disk: &Disk| disk.unsynced("/w/to").into_iter().map(|at| at.display().to_string()).filter(|at| !at.ends_with("link")).collect::<Vec<_>>();
    assert_eq!(names(&disk), ["/w/to", "/w/to/new", "/w/to/new/a", "/w/to/new/b", "/w/to/new/b/c"]);
    disk.files().keep(&listed(&disk, "/w/to/new")).unwrap();
    assert_eq!((names(&disk), disk.syncs()), (vec![], [vec![Sync::Given; 4], vec![Sync::Kept]].concat()));
    // Not another one that has its name by now.
    disk.put_anew("/w/to/new2", "x");
    let other = disk.files().keep(&Listed::only(Item { at: place("/w/to/new2"), is: copied.is.is })).unwrap_err();
    assert_eq!((other.why, other.left, disk.syncs()), (Hitch::Changed, None, vec![]));
}

/// By its name alone, there or not. A project's own `.env` isn't one.
#[test]
fn a_secret_is_told_by_its_place() {
    let disk = Disk::default();
    disk.put("/home/ada/.ssh/config", "x");
    let mut files = disk.files();
    let is_secret = |files: &mut dyn Files, path: &str| files.is_secret(&place(path));
    for path in ["/home/ada/.ssh/config", "/home/ada/.SSH/new", "/home/ada/.claude/.credentials.json", "/w/deploy.pem", "/w/.npmrc"] {
        assert!(is_secret(&mut files, path), "{path}");
    }
    for path in ["/home/ada/.sshd", "/home/ada/.claude/skills/x/SKILL.md", "/w/.env", "/w/ssh/config"] {
        assert!(!is_secret(&mut files, path), "{path}");
    }
}

/// An agent's folders for the user's own words are shown. A file or a link to one that has such a name isn't, and none is made.
#[test]
fn a_file_with_the_name_of_an_agents_folder_is_a_sign_in() {
    let (disk, folder) = (Disk::default(), Root::new());
    for (path, text) in [("home/ada/.codex/skills", "text"), ("home/ada/.claude/rules/a.md", "text"), ("w/a.txt", "text")] {
        disk.put(Path::new("/").join(path), text);
        fs::create_dir_all(folder.1.join(path).parent().unwrap()).unwrap();
        fs::write(folder.1.join(path), text).unwrap();
    }
    for (link, to) in [("home/ada/.claude/agents", "../../../w/a.txt"), ("w/link", "../home/ada/.codex/skills")] {
        disk.link(Path::new("/").join(link), to);
        std::os::unix::fs::symlink(to, folder.1.join(link)).unwrap();
    }
    let one = |files: &mut dyn Files, root: &Path| {
        let at = |path: &str| Place::new(root.join(path).to_str().unwrap()).unwrap();
        for (path, is) in [
            ("home/ada/.codex/skills", SignIn::Is),
            ("home/ada/.claude/agents", SignIn::Is),
            ("w/link", SignIn::Is),
            ("home/ada/.claude/rules", SignIn::Agents),
            ("home/ada/.claude/rules/a.md", SignIn::Agents),
            ("w/a.txt", SignIn::No),
        ] {
            assert_eq!(files.at(&at(path), Last::Itself).unwrap().is.unwrap().sign_in, is, "{path}");
            assert_eq!(files.read(&at(path), 100, Over::Refuse).is_ok(), is != SignIn::Is && path != "home/ada/.claude/rules", "{path}");
        }
        let new = Save { to: at("home/ada/.claude/skills"), text: b"text"[..].into(), instead_of: OnDisk::Nothing(DiskHasNothing {}), within: None };
        assert!(matches!(files.save(&new), Saved::Untouched(Why::Failed(_))));
        assert_eq!(files.at(&new.to, Last::Itself).unwrap().is, None);
    };
    one(&mut disk.files(), "/".as_ref());
    one(&mut real(&folder.1.join("home/ada"), &Steps::default()), &folder.1);
}

/// What is remembered is right in the folder that is named, and no link and no secret: on both disks.
#[test]
fn what_is_read_to_remember_is_in_its_folder_itself() {
    let (disk, folder, steps) = (Disk::default(), Root::new(), Steps::default());
    let says = |files: &mut dyn Files, root: &Path| {
        let at = |way: &str| Place::new(root.join(way).to_str().unwrap()).unwrap();
        let within = at("w/a");
        let mut read = |way: &str, within| files.read_to_remember(&at(way), within, 100).map(|read| (String::from_utf8(read.bytes).unwrap(), read.is.at == at("w/a/one"))).map_err(|why| why.code());
        [read("w/a/one", Some(&within)), read("w/a/link", Some(&within)), read("w/a/link", None), read("w/two", Some(&within)), read("w/a/key.pem", Some(&within)), read("w/a/to-key", None)]
    };
    for (way, text) in [("w/a/one", "one"), ("w/two", "two"), ("w/a/key.pem", "secret")] {
        disk.put(Path::new("/").join(way), text);
        fs::create_dir_all(folder.1.join("w/a")).unwrap();
        fs::write(folder.1.join(way), text).unwrap();
    }
    for (way, to) in [("w/a/link", "one"), ("w/a/to-key", "key.pem")] {
        disk.link(Path::new("/").join(way), to);
        std::os::unix::fs::symlink(to, folder.1.join(way)).unwrap();
    }
    let one = || Ok(("one".to_string(), true));
    let want = [one(), Err(ErrorCode::NotReadable), one(), Err(ErrorCode::NoAccess), Err(ErrorCode::CredentialsFile), Err(ErrorCode::CredentialsFile)];
    assert_eq!(says(&mut disk.files(), "/".as_ref()), want);
    assert_eq!(says(&mut real(&folder.1.join("home/ada"), &steps), &folder.1), want);
}

/// By hand, as others read it: <https://specifications.freedesktop.org/trash-spec/>.
#[test]
fn the_note_in_the_trash_says_where_it_was() {
    let disk = Disk::default();
    let was = "/w/my notes/100%\nÜ.md";
    disk.put(was, "text");
    let trashed = disk.files().trash(&item(&disk, was)).unwrap();
    let now = trashed.now.unwrap();
    assert_eq!(now.item.at, place("/home/ada/.local/share/Trash/files/100%\nÜ.md"));
    let note = now.note.unwrap().at;
    assert_eq!(note, place("/home/ada/.local/share/Trash/info/100%\nÜ.md.trashinfo"));
    let text = String::from_utf8(disk.get(note.path()).unwrap()).unwrap();
    assert_eq!(text, "[Trash Info]\nPath=/w/my%20notes/100%25%0A%C3%9C.md\nDeletionDate=2026-01-02T03:04:05\n");
}

/// Undo goes through a core's end, and a copy can be another core's than the list for it.
#[test]
fn what_an_act_said_can_be_stored() {
    fn is_stored<T: serde::Serialize + serde::de::DeserializeOwned + PartialEq + std::fmt::Debug>(it: &T, as_text: &str) {
        assert_eq!(serde_json::to_string(it).unwrap(), as_text.split_whitespace().collect::<String>());
        assert_eq!(&serde_json::from_str::<T>(as_text).unwrap(), it);
    }
    let id = |ino| Id { dev: 1, ino, born: 1_700_000_000_000_000_001 };
    let file = Thing { id: id(7), kind: Kind::File, size: 4, written: 9, mode: 0o644, names: 1, link: None, is_mount: false, sign_in: SignIn::No };
    let folder = Thing { id: id(8), kind: Kind::Folder, size: 0, mode: 0o755, ..file.clone() };
    let link = Thing { id: id(9), kind: Kind::Link, mode: 0, link: Some("a".into()), sign_in: SignIn::Is, ..folder.clone() };
    let now = InTrash { item: Item { at: place("/t/files/a"), is: file.clone() }, note: Some(Item { at: place("/t/info/a.trashinfo"), is: Thing { id: id(10), mode: 0o600, ..file } }) };
    is_stored(
        &Trashed { was: place("/w/a"), now: Some(now) },
        r#"{"was":"/w/a","now":{
            "item":{"at":"/t/files/a","is":{"id":{"dev":1,"ino":7,"born":1700000000000000001},"kind":"File","size":4,"written":9,"mode":420,"names":1,"link":null,"is_mount":false,"sign_in":"No"}},
            "note":{"at":"/t/info/a.trashinfo","is":{"id":{"dev":1,"ino":10,"born":1700000000000000001},"kind":"File","size":4,"written":9,"mode":384,"names":1,"link":null,"is_mount":false,"sign_in":"No"}}}}"#,
    );
    let way = |bytes: &[u8]| Way::new(OsStr::from_bytes(bytes)).unwrap();
    let entries = vec![Entry { way: way(b"b"), is: folder.clone(), inside: Some(Inside::More) }, Entry { way: way(b"b/\xff"), is: link, inside: None }];
    is_stored(
        &Listed { item: Item { at: place("/w"), is: folder }, inside: Inside::All, entries },
        r#"{"item":{"at":"/w","is":{"id":{"dev":1,"ino":8,"born":1700000000000000001},"kind":"Folder","size":0,"written":9,"mode":493,"names":1,"link":null,"is_mount":false,"sign_in":"No"}},
            "inside":"all","entries":[
            {"way":"b","is":{"id":{"dev":1,"ino":8,"born":1700000000000000001},"kind":"Folder","size":0,"written":9,"mode":493,"names":1,"link":null,"is_mount":false,"sign_in":"No"},"inside":"more"},
            {"way":[98,47,255],"is":{"id":{"dev":1,"ino":9,"born":1700000000000000001},"kind":"Link","size":0,"written":9,"mode":0,"names":1,"link":{"Unix":[97]},"is_mount":false,"sign_in":"Is"},"inside":null}]}"#,
    );
    assert!(serde_json::from_str::<Way>("\"../a\"").is_err(), "it leads out of the folder");
}

/// Of each folder a list says whether all of it is there: one that comes later says nothing of one before it.
#[test]
fn a_list_says_of_each_folder_whether_it_is_all() {
    let disk = Disk::default();
    ["a/1", "a/2", "a/3"].iter().for_each(|way| disk.put(format!("/w/{way}"), ""));
    disk.folder("/w/b");
    let mut files = disk.files();
    let mut listed = |entries| files.list(&place("/w"), &Reach { entries, ..WHOLE }).unwrap();
    let said = |listed: &Listed| listed.entries.iter().map(|entry| (entry.way.text().unwrap().to_owned(), entry.inside)).collect::<Vec<_>>();
    let (four, one) = (listed(4), listed(1));
    let of_four = [("a", Some(Inside::More)), ("a/1", None), ("a/2", None), ("b", Some(Inside::All))].map(|(way, inside)| (way.into(), inside));
    assert_eq!((four.inside, said(&four)), (Inside::All, of_four.into()));
    assert_eq!((one.inside, said(&one)), (Inside::More, vec![("a".into(), Some(Inside::More))]));
    // so nothing is begun with it, and not with one whose own folder has more either
    let only_one = Listed { entries: vec![], ..one.clone() };
    for listed in [four, one, only_one] {
        let not = [files.copy(&listed, &place("/home/ada/w")).map(drop), files.remove(&listed)];
        assert!(not.iter().all(|not| *not == Err(Hitch::Unlisted.into())), "{not:?}");
    }
    assert_eq!(disk.tree("/home/ada"), [""; 0]);
}
#[test]
fn folders_go_as_deep_as_anybody_may_have_them_open() {
    let disk = Disk::default();
    let deep = |levels: usize| "/w/d".to_owned() + &"/d".repeat(levels);
    let listed = |path: &str| disk.files().list(&place(path), &Reach { depth: usize::MAX, ..WHOLE }).unwrap();
    disk.folder(deep(DEPTH_MAX));
    let was = disk.tree("/w");
    let all = listed("/w/d");
    assert!(all.entries.len() == DEPTH_MAX && all.entries.iter().all(|entry| entry.inside == Some(Inside::All)));
    let mut files = disk.files();
    files.copy(&all, &place("/w/e")).unwrap();
    files.remove(&listed("/w/e")).unwrap();
    assert_eq!(disk.tree("/w"), was);

    disk.folder(deep(DEPTH_MAX + 1));
    let was = disk.tree("/");
    let more = listed("/w/d");
    assert_eq!((more.entries.len(), more.entries.last().unwrap().inside), (DEPTH_MAX + 1, Some(Inside::More)));
    let not = [files.copy(&more, &place("/w/e")).map(drop), files.remove(&more)];
    assert!(not.iter().all(|not| *not == Err(Hitch::Unlisted.into())), "{not:?}");
    assert_eq!(disk.tree("/"), was);
}

/// Each by its own way, also those in a folder that isn't in the copy.
#[test]
fn a_copy_says_all_that_isnt_in_it() {
    let disk = Disk::default();
    ["a", "b/c/d", "b/e", "f"].iter().for_each(|way| disk.put(format!("/w/from/{way}"), way.as_bytes()));
    let all = listed(&disk, "/w/from");
    disk.delete("/w/from/b");
    disk.put("/w/from/f", "changed");
    let copied = disk.files().copy(&all, &place("/w/to")).unwrap();
    let missing: Vec<_> = copied.missing.iter().map(|(way, why)| (way.text().unwrap(), *why)).collect();
    assert_eq!(missing, [("b", Hitch::Missing), ("b/c", Hitch::NoFolder), ("b/c/d", Hitch::NoFolder), ("b/e", Hitch::NoFolder), ("f", Hitch::Changed)]);
    assert_eq!((copied.reached, copied.stopped, disk.tree("/w/to")), (all.entries.len(), None, vec!["a 644: a".into()]));
}

/// macOS 15 gives a folder that its owner can't write to no other name, and a cache of modules is such a one. This disk does so, too.
#[test]
fn a_locked_folder_is_opened_only_to_be_removed() {
    let disk = Disk::default();
    disk.put("/w/cache/a/b", "text");
    ["/w/cache/a", "/w/cache"].iter().for_each(|at| disk.mode(at, 0o500));
    let (cache, was) = (listed(&disk, "/w/cache"), disk.tree("/w"));
    let mut files = disk.files();
    let not = [files.move_to(&cache.item, &place("/w/b")).map(drop), files.trash(&cache.item).map(drop)];
    assert_eq!((not, disk.tree("/w")), ([(); 2].map(|()| Err(Hitch::NoAccess.into())), was.clone()));
    // if it stays, it is locked again
    assert_eq!((files.remove(&Listed { entries: cache.entries[..1].into(), ..cache.clone() }), disk.tree("/w")), (Err(Hitch::Changed.into()), was.clone()));
    disk.steps().stops(1);
    assert_eq!((files.remove(&cache), disk.tree("/w")), (Err(Hitch::Stopped.into()), was));
    disk.steps().is_cancelled(false);
    assert_eq!((files.remove(&cache), disk.tree("/w")), (Ok(()), vec![]));
}

/// What somebody else allowed meanwhile stays allowed.
#[test]
fn permissions_that_others_gave_a_locked_folder_stay() {
    let disk = Disk::default();
    disk.put("/w/cache/a", "text");
    disk.mode("/w/cache", 0o500);
    let cache = listed(&disk, "/w/cache");
    // (it is open by then, and still has its name)
    disk.meanwhile(1, |disk| {
        disk.mode("/w/cache", 0o755);
        disk.put("/w/cache/b", "theirs");
    });
    assert_eq!(disk.files().remove(&cache), Err(Hitch::Changed.into()));
    assert_eq!(disk.tree("/w"), ["cache/ 755", "cache/a 644: text", "cache/b 644: theirs"]);
}

/// Whoever cancels a removal waits for one thing at most. The rest is there, and it is said where.
#[test]
fn a_removal_can_be_stopped_after_each_thing() {
    // (it is asked twice before the folder gets its other name, twice until all of it was looked at, before each file, and at the end)
    for asked in 0..=9_usize {
        let disk = Disk::default();
        (0..5).for_each(|n| disk.put(format!("/w/cache/{n}"), "text"));
        let cache = listed(&disk, "/w/cache");
        disk.steps().stops(asked);
        let not = disk.files().remove(&cache).unwrap_err();
        let files = disk.tree("/w").iter().filter(|line| line.ends_with(": text")).count();
        let gone = asked.saturating_sub(4);
        assert_eq!((not.why, files), (Hitch::Stopped, 5 - gone), "at question {asked}");
        let left = not.left.map(|left| disk.thing(left.at.path()).map(|is| is.id).filter(|id| left.id == Some(*id)));
        // (as long as nothing has gone, it has its own name)
        assert_eq!(left, (gone > 0).then_some(Some(cache.item.is.id)), "at question {asked}");
    }
}

/// A list is of one folder, also when another gets its name meanwhile.
#[test]
fn a_list_is_of_the_folder_that_it_names() {
    let mut reached = [0; 3];
    for call in 0..8 {
        let disk = Disk::default();
        ["/w/a/one", "/w/b/two"].iter().for_each(|at| disk.put(at, ""));
        let [one, two] = ["/w/a", "/w/b"].map(|at| disk.thing(at).unwrap().id);
        disk.at_call(call, |disk| {
            disk.rename("/w/a", "/w/c");
            disk.rename("/w/b", "/w/a");
        });
        let Ok(list) = disk.files().list(&place("/w/a"), &WHOLE) else {
            reached[2] += 1;
            continue;
        };
        let names: Vec<_> = list.entries.iter().map(|entry| entry.way.text().unwrap()).collect();
        let is_one = list.item.is.id == one;
        assert!(is_one || list.item.is.id == two);
        assert_eq!(names, [if is_one { "one" } else { "two" }], "call {call}");
        reached[usize::from(!is_one)] += 1;
    }
    assert!(reached.iter().all(|times| *times > 0), "{reached:?}");
}

/// Somebody else made the folder first, which is as good. But if what was to be it can't be taken away again, that is said.
#[test]
fn what_is_left_of_a_folder_that_somebody_else_made_first_is_said() {
    let mut were_left = 0;
    for after in 0..30 {
        let disk = Disk::default();
        disk.meanwhile(0, |disk| disk.folder("/w/new"));
        disk.fails(after, 1);
        let (_, done) = folders_above(&mut disk.files(), &place("/w/new/a"));
        let is_left = disk.tree("/w").iter().any(|line| line.starts_with(".tmp-"));
        assert_eq!(done.is_err_and(|not| not.left.is_some()), is_left, "call {after} fails");
        were_left += usize::from(is_left);
    }
    assert!(were_left > 0, "it never was");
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

/// `save_private` writes `0o600` without modifying a hard-linked `0o644` sibling, and `set_mode` is folders-only.
#[test]
fn private_save_preserves_hard_link_and_set_mode_is_folders_only() {
    let (disk, folder, steps) = (Disk::default(), Root::new(), Steps::default());
    let check = |files: &mut dyn Files, root: &Path, hard_link: &dyn Fn(&str, &str), mode_of: &dyn Fn(&str) -> u32| {
        let dir = Place::new(root.join("w/priv").to_str().unwrap()).unwrap();
        let file = dir.inside("a").unwrap();
        let sibling = dir.inside("b").unwrap();
        let hash = |s: &[u8]| Sha256(sha2::Sha256::digest(s).into());

        let made_dir = files.make(&dir, &New::Folder(NewFolder { mode: 0o755, files: vec![] })).unwrap();
        files.set_mode(&made_dir, 0o700).unwrap();
        assert_eq!(mode_of("w/priv") & 0o777, 0o700);

        let made_file = files.make(&file, &New::File(NewFile { text: b"old"[..].into(), mode: 0o644 })).unwrap();
        hard_link("w/priv/a", "w/priv/b");
        assert_eq!(mode_of("w/priv/b") & 0o777, 0o644);

        // Regular-file `set_mode` is refused.
        assert_eq!(files.set_mode(&made_file, 0o600).unwrap_err().why, Hitch::Refused);
        assert_eq!(mode_of("w/priv/b") & 0o777, 0o644);

        // Private conditional replacement writes `0o600` at `a` while hard-linked `b` keeps `0o644`.
        let save = Save { to: file.clone(), text: b"new"[..].into(), instead_of: OnDisk::File(DiskHas { hash: hash(b"old") }), within: Some(made_dir.is.id) };
        assert!(matches!(files.save_private(Some(&made_file.is), &save), Saved::Saved(_) | Saved::NotKept(..)));
        assert_eq!(mode_of("w/priv/a") & 0o777, 0o600);
        assert_eq!(mode_of("w/priv/b") & 0o777, 0o644);
        assert_eq!(files.read(&sibling, 100, Over::Refuse).unwrap().bytes, b"old");
    };

    let d = disk.clone();
    check(&mut disk.files(), "/".as_ref(), &|a, b| d.name(format!("/{a}"), format!("/{b}")), &|p| d.about(format!("/{p}")).unwrap().mode);
    check(&mut real(&folder.1.join("home/ada"), &steps), &folder.1, &|a, b| fs::hard_link(folder.1.join(a), folder.1.join(b)).unwrap(), &|p| {
        std::os::unix::fs::PermissionsExt::mode(&fs::metadata(folder.1.join(p)).unwrap().permissions())
    });
}
