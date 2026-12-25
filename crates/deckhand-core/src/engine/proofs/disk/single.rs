//! What the other two don't show: how a domain uses the acts, and single cases.

use std::{fs, os::unix::fs::MetadataExt, time::Duration};

use deckhand_protocol::{
    command::desk::Done,
    error::{ErrorCode, Refusal},
};

use super::{super::row, same::Root, *};
use crate::engine::{
    Cx, Outcome, Step, Unasked,
    io::{Effect, Outside, Pool, Work},
    on,
    testing::{
        Desk, a_worker,
        disk::{Steps, real},
    },
};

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

fn holds(disk: &Disk, path: &str) -> Vec<Entry> {
    disk.files().list(&place(path), &WHOLE).unwrap().entries
}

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
    assert!(files.copy(&item, &[], &at(&folder.1.join("w/a"))).stopped.is_none() && item.at.path().exists());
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
