//! With the system's own watch, in folders of the test's own.

use std::{cell::RefCell, fs, os::unix::fs::symlink, rc::Rc};

use deckhand_core::engine::{Core, HOLDER_NEEDS, Setup, io::*, tokens};
use deckhand_files::{credentials::Places, system::Trash};
use deckhand_holder_wire::Moment;
use deckhand_os::{machine, places, wake};
use deckhand_protocol::{
    command::{
        Command,
        desk::{FolderProject, NewProject, ProjectAdd},
        files::FileTreeExpand,
    },
    frame::Channel,
    hello::{Client as Kind, ClientRun, Hello, WindowHello, write_hello},
    id::{ClientId, RequestId, StoreEpoch},
    limits::FRAME_BYTES_MAX,
    message::{ClientMessage, CoreMessage, FromCore, Request, ViewSubscribe, read_core, write},
    number::Count,
    text::{FileArg, Line, Secret},
    version::{PROTOCOL, Release},
    view::{FileTreeView, OneView, Replica, Selector, ViewName},
};

use super::*;
use crate::io::{HolderLink, World, logs::Logs, store::Store, workers::Workers};

/// Longer than anything here takes on a busy machine.
const SOON: Duration = Duration::from_secs(30);
/// Long enough for whatever might still come.
const A_WHILE: Duration = Duration::from_millis(if cfg!(target_os = "macos") { 700 } else { 120 });
const SHORT_GAP: Duration = Duration::from_millis(20);

fn folder() -> (tempfile::TempDir, PathBuf) {
    let folder = tempfile::tempdir().unwrap();
    let real = folder.path().canonicalize().unwrap();
    (folder, real)
}
fn place(at: &Path) -> Place {
    Place::new(at.to_str().unwrap()).unwrap()
}
struct Looks {
    eyes: Eyes,
    wakes: wake::Wakes,
}
impl Looks {
    fn at(folders: &[&Path]) -> Self {
        let (waker, wakes) = wake::pair().unwrap();
        let mut looks = Self { eyes: Eyes::with_gap(SHORT_GAP, waker, |_| {}), wakes };
        looks.goes(folders);
        looks
    }
    /// To these. It has heard that they are watched when this returns.
    fn goes(&mut self, folders: &[&Path]) {
        let folders: BTreeSet<_> = folders.iter().map(|at| place(at)).collect();
        self.eyes.watches(&folders);
        self.hears(&folders);
        self.rests();
    }
    fn next(&mut self, most: Duration) -> Option<Where> {
        let until = Instant::now() + most;
        loop {
            if let Some(Event::OnDisk(at)) = self.eyes.take() {
                return Some(at);
            }
            if Instant::now() > until {
                return None;
            }
            thread::sleep(Duration::from_millis(5));
        }
    }
    /// Until it has heard of all of these, and of no others. (macOS says of a folder, too, that it was changed, so the one that it is in may be
    /// looked at once more.)
    fn hears(&mut self, folders: &BTreeSet<Place>) {
        let mut left = folders.clone();
        while !left.is_empty() {
            match self.next(SOON).unwrap_or_else(|| panic!("nothing is heard of {left:?}")) {
                Where::In(seen) => {
                    let is_above = |at: &Place| cfg!(target_os = "macos") && folders.iter().any(|folder| folder.folder().as_ref() == Some(at));
                    assert!(seen.iter().all(|at| folders.contains(at) || is_above(at)), "{seen:?} isn't {folders:?}");
                    left.retain(|at| !seen.contains(at));
                }
                Where::Anywhere => panic!("so little can't be too much"),
            }
        }
    }
    fn rests(&mut self) {
        while self.next(A_WHILE).is_some() {}
        self.wakes.clear();
    }
}
impl Drop for Looks {
    fn drop(&mut self) {
        assert!(self.eyes.end(SOON) || thread::panicking());
    }
}

/// Neither its own thread nor `notify`'s, so this process can become another program. If a disk holds one of them up, it says so.
#[test]
#[cfg(target_os = "linux")]
fn nothing_of_it_is_left_once_it_has_ended() {
    static IS_HELD_UP: Mutex<()> = Mutex::new(());
    let is_its = |name: std::io::Result<String>| name.is_ok_and(|name| name.starts_with("watch") || name.starts_with("notify"));
    let threads = || fs::read_dir("/proc/self/task").unwrap().filter(|it| is_its(fs::read_to_string(it.as_ref().unwrap().path().join("comm")))).count();
    let (_folder, at) = folder();
    // (this one can't be watched, and saying that takes as long as the test wants)
    fs::create_dir(at.join("closed")).unwrap();
    fs::set_permissions(at.join("closed"), std::os::unix::fs::PermissionsExt::from_mode(0o000)).unwrap();
    let (is_held_up, mut eyes) = (IS_HELD_UP.lock().unwrap(), Eyes::with_gap(SHORT_GAP, wake::pair().unwrap().0, |_| drop(IS_HELD_UP.lock().unwrap())));
    eyes.watches(&BTreeSet::from([place(&at), place(&at.join("closed"))]));
    while threads() < 2 {}
    assert!(!eyes.end(Duration::ZERO) && !eyes.end(A_WHILE) && threads() == 2, "it is in the middle of something");
    drop(is_held_up);
    assert!(eyes.end(SOON) && eyes.end(Duration::ZERO));
    while threads() > 0 {} // (the system's word for that can come a moment later)
    fs::remove_dir(at.join("closed")).unwrap(); // (nobody can look into it to remove it later)
}

/// Only what lies right in a folder that somebody shows. It is told as they know that folder, whatever leads there, and also after it was
/// away.
#[test]
fn it_tells_of_what_somebody_shows_and_of_nothing_else() {
    let (_folder, at) = folder();
    let (site, elsewhere) = (at.join("site"), at.join("elsewhere"));
    for folder in ["site/src", "site/target/debug", "elsewhere"] {
        fs::create_dir_all(at.join(folder)).unwrap();
    }
    symlink(&elsewhere, site.join("link")).unwrap();
    let (src, link) = (site.join("src"), site.join("link"));
    let mut looks = Looks::at(&[&site, &src, &link]);
    let one = |at: &Path| BTreeSet::from([place(at)]);

    fs::write(src.join("a.txt"), "a").unwrap();
    looks.hears(&one(&src));
    fs::rename(src.join("a.txt"), site.join("b.txt")).unwrap();
    looks.hears(&BTreeSet::from([place(&src), place(&site)]));
    looks.rests();
    fs::write(site.join("target/debug/x"), "x").unwrap();
    assert_eq!(looks.next(A_WHILE), None, "nobody shows that");
    fs::write(elsewhere.join("c.txt"), "c").unwrap();
    looks.hears(&one(&link));
    // Whoever only reads there changes nothing, or a look would lead to the next one.
    looks.rests();
    assert_eq!((fs::read_dir(&site).unwrap().count(), fs::read(site.join("b.txt")).unwrap()), (4, b"a".into()));
    assert_eq!(looks.next(A_WHILE), None);

    fs::remove_dir_all(&src).unwrap();
    looks.rests();
    fs::create_dir(&src).unwrap();
    looks.rests();
    // (as a core does after every look)
    looks.eyes.watches(&BTreeSet::from([place(&site), place(&src), place(&link)]));
    looks.rests();
    fs::write(src.join("new.txt"), "n").unwrap();
    looks.hears(&one(&src));

    looks.rests();
    looks.goes(&[&elsewhere]);
    fs::write(site.join("d.txt"), "d").unwrap();
    assert_eq!(looks.next(A_WHILE), None, "nobody shows it any more");
    looks.eyes.watches(&BTreeSet::new());
    fs::write(elsewhere.join("e.txt"), "e").unwrap();
    assert_eq!(looks.next(A_WHILE), None);
}
/// One that isn't there is no reason to miss the others, and is watched once it is there. So is one that went and comes back, whatever is
/// in its place then.
#[test]
fn what_cant_be_watched_harms_nobody() {
    let (_folder, at) = folder();
    let missing = at.join("missing");
    let mut looks = Looks::at(&[&at]);
    let both = BTreeSet::from([place(&at), place(&missing)]);
    looks.eyes.watches(&both);
    fs::write(at.join("a.txt"), "a").unwrap();
    looks.hears(&BTreeSet::from([place(&at)]));
    fs::create_dir(&missing).unwrap();
    looks.hears(&both);
    looks.rests();
    fs::write(missing.join("b.txt"), "b").unwrap();
    looks.hears(&BTreeSet::from([place(&missing)]));

    // Nobody shows the folder that it is in, now.
    let one = BTreeSet::from([place(&missing)]);
    looks.eyes.watches(&one);
    looks.rests();
    let away = at.join("away");
    fs::rename(&missing, &away).unwrap();
    looks.hears(&one);
    looks.rests();
    fs::write(at.join("nobody shows this"), "").unwrap();
    assert_eq!(looks.next(A_WHILE), None);
    fs::create_dir(&missing).unwrap();
    looks.hears(&one);
    looks.rests();
    fs::write(away.join("c.txt"), "c").unwrap();
    assert_eq!(looks.next(A_WHILE), None, "it is another folder now");
    fs::write(missing.join("d.txt"), "d").unwrap();
    looks.hears(&one);
    // Two that wait for one and the same are both waited for: nothing is built anew for them each time that somebody looks.
    looks.eyes.watches(&["gone/a", "gone/b"].map(|way| place(&at.join(way))).into());
    let begin = Instant::now();
    while looks.eyes.0.now().lacks() {
        assert!(begin.elapsed() < SOON, "one of them isn't waited for");
        thread::sleep(Duration::from_millis(5));
    }
}
/// Where it would be can't be read, so nothing would tell of it: then it is tried again when somebody looks again.
#[cfg(target_os = "linux")]
#[test]
fn what_couldnt_be_waited_for_is_tried_again() {
    let (_folder, at) = folder();
    let missing = at.join("parent/missing");
    fs::create_dir(at.join("parent")).unwrap();
    let mode = |mode| fs::set_permissions(at.join("parent"), std::os::unix::fs::PermissionsExt::from_mode(mode)).unwrap();
    mode(0);
    let mut looks = Looks::at(&[]);
    let one = BTreeSet::from([place(&missing)]);
    looks.eyes.watches(&one);
    looks.rests();
    mode(0o755);
    fs::create_dir(&missing).unwrap();
    looks.goes(&[&missing]);
    fs::write(missing.join("a.txt"), "x").unwrap();
    looks.hears(&one);
}

// ---- with a core

/// The window, as the core's messages have it.
#[derive(Clone, Default)]
struct Window(Rc<RefCell<(Replica, Option<StoreEpoch>)>>);
impl MessageBus for Window {
    fn send(&mut self, _: LinkId, message: Vec<u8>) -> Sent {
        match read_core(&message).unwrap() {
            FromCore::Message(CoreMessage::Welcome(it)) => self.0.borrow_mut().1 = Some(it.store_epoch),
            FromCore::Message(CoreMessage::ViewFull(it)) => self.0.borrow_mut().0.full(it),
            FromCore::Message(CoreMessage::ViewDelta(it)) => self.0.borrow_mut().0.delta(it).unwrap(),
            _ => {}
        }
        Sent::Yes
    }
    fn call(&mut self, _: LinkId, _: Vec<u8>) -> Sent {
        Sent::Yes
    }
    fn view(&mut self, to: LinkId, message: Vec<u8>, _: Option<(Channel, Arc<[u8]>)>) -> Sent {
        self.send(to, message)
    }
    fn stream(&mut self, _: LinkId, _: Channel, _: Arc<[u8]>) -> Sent {
        Sent::Yes
    }
    fn frame(&mut self, _: LinkId, _: Vec<u8>) -> Sent {
        Sent::Yes
    }
    fn flows(&self, _: LinkId, _: usize) -> bool {
        true
    }
    fn no_views(&mut self, _: LinkId) {}
    fn end_link(&mut self, _: LinkId, why: Vec<u8>) {
        panic!("{}", String::from_utf8_lossy(&why));
    }
}
struct NoHolder;
impl Holder for NoHolder {
    fn tell_holder(&mut self, _: Vec<u8>) {}
    fn has_room(&self) -> bool {
        true
    }
}
impl HolderLink for NoHolder {
    fn stored(&mut self, _: Mark) {}
}
/// A core with its own loop, workers and watch, as `serve` puts them together.
struct Lives {
    core: Core,
    window: Window,
    workers: Workers,
    eyes: Eyes,
    wakes: wake::Wakes,
    asked: u32,
    hints: usize,
}
impl Lives {
    fn new(home: &Path) -> Self {
        let data = home.join("data");
        fs::create_dir_all(places::data_v2(&data)).unwrap();
        let (waker, wakes) = wake::pair().unwrap();
        let (window, token) = (Window::default(), Secret::new("the window's"));
        let workers = Workers::new(Places { home: Some(home.into()), data: data.clone(), ..Places::default() }, Trash::Folder(home.join("Trash")), waker.clone());
        let eyes = Eyes::with_gap(SHORT_GAP, waker, |_| {});
        let logs = Logs::new(&data, &data.join("run"));
        let world = World { store: Store::of(&data), found: None, workers: workers.clone(), logs, eyes: eyes.clone(), bus: window.clone(), holder: NoHolder };
        let text = |text: &str| Line::new(text).unwrap();
        let setup = Setup {
            home: place(home),
            data: place(&data),
            home_said: None,
            name: text("desk"),
            os: text("linux"),
            arch: text("x86_64"),
            version: None,
            managed: false,
            runs_without_login: true,
            window: tokens::hash(&token),
            large_view: FRAME_BYTES_MAX as usize,
            holder_needs: HOLDER_NEEDS,
            began_with: BeganWith::default(),
            installed: None,
            integrations: None,
            temporary: vec![],
            socket: place(&data.join("core.sock")),
            boot: "one".into(),
            failed_version: None,
            is_tried: false,
            gives_way: false,
        };
        let mut core = Core::start(Box::new(world), setup, &deckhand_core::ALL).unwrap();
        let me = rustix::process::getpid();
        let me = ProcessId { pid: me.as_raw_nonzero().get() as u32, started: deckhand_os::process::born(me).unwrap() };
        core.turn(Event::Opened { link: LinkId(1), peer: Peer::Program { line: vec![me], ours: Some(Signed { version: Release::parse("1.0.0") }) } }).unwrap();
        let run = Some(ClientRun { id: ClientId(1), received: Count::default() });
        core.turn(Event::Said { link: LinkId(1), bytes: write_hello(&Hello { protocol: PROTOCOL, client: Kind::Window(WindowHello { token }), version: None, run }) }).unwrap();
        Self { core, window, workers, eyes, wakes, asked: 0, hints: 0 }
    }
    fn says(&mut self, message: &ClientMessage) {
        self.core.turn(Event::Said { link: LinkId(1), bytes: write(message) }).unwrap();
    }
    fn asks(&mut self, command: impl Into<Command>) {
        self.asked += 1;
        let id = RequestId { epoch: self.window.0.borrow().1.expect("it is welcome"), client: 1, seq: u64::from(self.asked).into() };
        self.says(&ClientMessage::Command(Request { id, command: command.into() }));
    }
    fn round(&mut self) {
        self.wakes.clear();
        while let Some(event) = self.workers.take().or_else(|| self.eyes.take()) {
            self.hints += usize::from(matches!(event, Event::OnDisk(_)));
            self.core.turn(event).unwrap();
        }
        if self.core.next_deadline().is_some_and(|at| at <= Moment(machine::awake())) {
            self.core.turn(Event::Deadline).unwrap();
        }
        thread::sleep(Duration::from_millis(2));
    }
    fn names(&self) -> Vec<String> {
        let window = self.window.0.borrow();
        let tree: Option<&FileTreeView> = window.0.views().file_tree.as_ref();
        tree.map_or(vec![], |it| it.tree.rows.iter().map(|row| row.name.clone()).collect())
    }
    fn until(&mut self, names: &[&str]) {
        let until = Instant::now() + SOON;
        while self.names() != names {
            assert!(Instant::now() < until, "{:?} isn't {names:?}", self.names());
            self.round();
        }
    }
    fn lives_for(&mut self, time: Duration) {
        let until = Instant::now() + time;
        while Instant::now() < until {
            self.round();
        }
    }
}
impl Drop for Lives {
    fn drop(&mut self) {
        let _ = self.eyes.end(SOON);
        assert!(self.workers.end(Duration::from_secs(5)) || thread::panicking());
    }
}
/// What this thread has used of a processor.
fn used() -> Duration {
    let time = rustix::time::clock_gettime(rustix::time::ClockId::ThreadCPUTime);
    Duration::new(time.tv_sec as u64, time.tv_nsec as u32)
}

/// What comes, goes and gets another name shows in the window. A build that writes a lot where nobody looks costs the loop nothing, and in a
/// folder that is open little. (v1: `window_hears_our_file_changes`)
#[test]
fn a_window_sees_what_changes_and_a_build_keeps_nobody_busy() {
    let (_folder, home) = folder();
    let site = home.join("site");
    fs::create_dir_all(site.join("target")).unwrap();
    fs::write(site.join("a.txt"), "").unwrap();
    let mut lives = Lives::new(&home);
    lives.says(&ClientMessage::ViewSubscribe(ViewSubscribe { views: vec![Selector::View(OneView { view: ViewName::FileTree })] }));
    let folder = FileArg::new(site.to_str().unwrap()).unwrap();
    lives.asks(ProjectAdd { what: NewProject::Folder(FolderProject { folder, machine: None }) });
    lives.until(&["target", "a.txt"]);
    lives.lives_for(A_WHILE);
    fs::write(site.join("b.txt"), "").unwrap();
    lives.until(&["target", "a.txt", "b.txt"]);
    fs::rename(site.join("a.txt"), site.join("c.txt")).unwrap();
    lives.until(&["target", "b.txt", "c.txt"]);
    fs::remove_file(site.join("b.txt")).unwrap();
    lives.until(&["target", "c.txt"]);
    lives.lives_for(A_WHILE);

    let burst = |lives: &mut Lives, name: &'static str| {
        let (hints, began, before) = (lives.hints, Instant::now(), used());
        let target = site.join("target");
        let writes = thread::spawn(move || (0..2_000).for_each(|n| fs::write(target.join(format!("{name}{n}")), "x").unwrap()));
        while !writes.is_finished() {
            lives.round();
        }
        writes.join().unwrap();
        lives.lives_for(A_WHILE);
        (lives.hints - hints, used() - before, began.elapsed())
    };
    let (hints, idle, _) = burst(&mut lives, "a");
    lives.asks(FileTreeExpand { path: FileArg::new(site.join("target").to_str().unwrap()).unwrap(), expanded: true });
    lives.lives_for(A_WHILE);
    let (open_hints, open, took) = burst(&mut lives, "b");
    println!("2,000 files: {hints} hints and {idle:?} of the loop where nobody looks, {open_hints} and {open:?} in an open folder, in {took:?}");
    // (the folder itself is changed by what comes into it, as macOS tells it)
    assert!(hints <= 1 + cfg!(target_os = "macos") as usize * 20, "{hints} hints of what nobody shows");
    assert!(open_hints as u128 <= took.as_millis() / SHORT_GAP.as_millis() + 2, "{open_hints} hints in {took:?}");
    assert!(open_hints > 0);
}

#[test]
fn a_link_with_the_same_name_can_have_another_target() {
    let (_folder, at) = folder();
    let (site, one, two) = (at.join("site"), at.join("one"), at.join("two"));
    for dir in [&site, &one, &two] {
        fs::create_dir(dir).unwrap();
    }
    let link = site.join("link");
    symlink(&one, &link).unwrap();
    let mut looks = Looks::at(&[&site, &link]);
    symlink(&two, at.join("replacement")).unwrap();
    fs::rename(at.join("replacement"), &link).unwrap();
    looks.hears(&BTreeSet::from([place(&site), place(&link)]));
    looks.rests();
    fs::write(two.join("new"), "x").unwrap();
    looks.hears(&BTreeSet::from([place(&link)]));
}

#[test]
fn loss_repairs_the_binding_not_only_the_list() {
    let (_folder, at) = folder();
    let (one, two) = (at.join("one"), at.join("two"));
    fs::create_dir(&one).unwrap();
    fs::create_dir(&two).unwrap();
    let link = at.join("link");
    symlink(&one, &link).unwrap();
    let mut looks = Looks::at(&[&link]);
    symlink(&two, at.join("replacement")).unwrap();
    fs::rename(at.join("replacement"), &link).unwrap();
    looks.eyes.0.hears(Ok(notify::Event::new(EventKind::Other).set_flag(notify::event::Flag::Rescan)), &mpsc::channel().0);
    assert_eq!(looks.next(SOON), Some(Where::Anywhere));
    looks.rests();
    fs::write(two.join("new"), "x").unwrap();
    looks.hears(&BTreeSet::from([place(&link)]));
}
