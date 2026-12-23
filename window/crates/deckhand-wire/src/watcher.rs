//! The window's file watcher (src/editor_watch.odin's role): the folders the core asks it to watch
//! (window.request watch_folder / watch_sync), recursively, through `notify` (FSEvents on macOS,
//! inotify on Linux). What it sees goes to the core as one `Fs_Changed{paths, flags}` per batch,
//! flags in FSEvents' numbering (src/core/fs_model.odin's FSE_*), which the core's file models
//! read: a structural flag (created, removed, renamed, a rescan) refreshes a listing, a content
//! flag only the file. Never 0: the core reads 0 as "structural, unknown".
//!
//! Nothing here runs on the UI thread: notify's own thread queues events, a batcher thread waits
//! `debounce` for more and coalesces them per path, then calls the sink (which sends the
//! window.command from that thread: Transport::send never blocks).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use notify::event::{CreateKind, MetadataKind, ModifyKind, RemoveKind};
use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};

use crate::commands::WindowCommand;
use crate::msg::out;
use crate::transport::Transport;

pub const FSE_MUST_SCAN_SUBDIRS: u32 = 0x0000_0001;
pub const FSE_USER_DROPPED: u32 = 0x0000_0002;
pub const FSE_KERNEL_DROPPED: u32 = 0x0000_0004;
pub const FSE_ROOT_CHANGED: u32 = 0x0000_0020;
pub const FSE_ITEM_CREATED: u32 = 0x0000_0100;
pub const FSE_ITEM_REMOVED: u32 = 0x0000_0200;
pub const FSE_ITEM_INODE_META_MOD: u32 = 0x0000_0400;
pub const FSE_ITEM_RENAMED: u32 = 0x0000_0800;
pub const FSE_ITEM_MODIFIED: u32 = 0x0000_1000;
pub const FSE_ITEM_CHANGE_OWNER: u32 = 0x0000_4000;
pub const FSE_ITEM_XATTR_MOD: u32 = 0x0000_8000;
pub const FSE_ITEM_IS_FILE: u32 = 0x0001_0000;
pub const FSE_ITEM_IS_DIR: u32 = 0x0002_0000;
/// Synthetic: the window newly installed (or recovered) a watch root, closing the race where a
/// change lands before the stream starts. The core rescans that root.
pub const FSE_WATCH_INSTALLED: u32 = 0x8000_0000;

/// What a folder's listing depends on (fs_model.odin's FSE_STRUCTURE).
pub const FSE_STRUCTURE: u32 = FSE_MUST_SCAN_SUBDIRS | FSE_USER_DROPPED | FSE_KERNEL_DROPPED | FSE_ROOT_CHANGED | FSE_ITEM_CREATED | FSE_ITEM_REMOVED | FSE_ITEM_RENAMED;

/// The FSEvents flags of one notify event; 0: nothing the core needs (a read, an access).
pub fn flags_of(ev: &Event) -> u32 {
    let mut f = match &ev.kind {
        EventKind::Access(_) => 0,
        EventKind::Create(k) => {
            FSE_ITEM_CREATED
                | match k {
                    CreateKind::File => FSE_ITEM_IS_FILE,
                    CreateKind::Folder => FSE_ITEM_IS_DIR,
                    _ => 0,
                }
        }
        EventKind::Remove(k) => {
            FSE_ITEM_REMOVED
                | match k {
                    RemoveKind::File => FSE_ITEM_IS_FILE,
                    RemoveKind::Folder => FSE_ITEM_IS_DIR,
                    _ => 0,
                }
        }
        EventKind::Modify(ModifyKind::Name(_)) => FSE_ITEM_RENAMED,
        EventKind::Modify(ModifyKind::Data(_)) => FSE_ITEM_MODIFIED,
        EventKind::Modify(ModifyKind::Metadata(m)) => match m {
            MetadataKind::Ownership => FSE_ITEM_CHANGE_OWNER,
            MetadataKind::Extended => FSE_ITEM_XATTR_MOD,
            MetadataKind::AccessTime => 0,
            _ => FSE_ITEM_INODE_META_MOD,
        },
        EventKind::Modify(_) | EventKind::Any => FSE_ITEM_MODIFIED,
        // a kind notify cannot name: the listing is read again
        _ => FSE_MUST_SCAN_SUBDIRS,
    };
    if ev.info() == Some("root changed") {
        f |= FSE_ROOT_CHANGED;
    }
    if ev.need_rescan() {
        f |= FSE_MUST_SCAN_SUBDIRS;
    }
    f
}

/// Past so many paths a batch tells only the folders they are in, each to be read again. Their folders and
/// no higher: the core drops a listing for a change in that very folder.
const BATCH_PATHS: usize = 4096;
/// Paths in one message.
const MESSAGE_PATHS: usize = 1024;

/// Events in, batches out: paths coalesced (their flags OR'd), in the order first seen. A watch
/// root's FSE_WATCH_INSTALLED stays an entry of its own (editor_watch.odin queues it apart from
/// the stream's events), never OR'd into a real event's flags for the same path.
#[derive(Default, Debug)]
pub struct Batch {
    /// (path, installed): installed is the FSE_WATCH_INSTALLED entry
    order: Vec<(String, bool)>,
    flags: BTreeMap<(String, bool), u32>,
    /// only folders until it is empty again
    folders: bool,
}

impl Batch {
    pub fn add(&mut self, path: &str, flags: u32) {
        if flags & FSE_WATCH_INSTALLED != 0 {
            self.add_entry(path, true, FSE_WATCH_INSTALLED);
        }
        let flags = flags & !FSE_WATCH_INSTALLED;
        // (one that is to be read again as a whole is a folder already)
        let to_folder = self.folders && flags != 0 && flags & FSE_MUST_SCAN_SUBDIRS == 0;
        match Path::new(path).parent().and_then(Path::to_str).filter(|_| to_folder) {
            Some(folder) => self.add_entry(folder, false, FSE_MUST_SCAN_SUBDIRS),
            None => self.add_entry(path, false, flags),
        }
        if !self.folders && self.order.len() > BATCH_PATHS {
            self.folders = true;
            let mut flags = std::mem::take(&mut self.flags);
            for key in std::mem::take(&mut self.order) {
                self.add(&key.0, flags.remove(&key).unwrap_or_default());
            }
        }
    }

    fn add_entry(&mut self, path: &str, installed: bool, flags: u32) {
        if flags == 0 {
            return;
        }
        let key = (path.to_string(), installed);
        match self.flags.get_mut(&key) {
            Some(f) => *f |= flags,
            None => {
                self.flags.insert(key.clone(), flags);
                self.order.push(key);
            }
        }
    }

    pub fn is_empty(&self) -> bool {
        self.order.is_empty()
    }

    /// The next Fs_Changed of this batch (None: it is empty).
    pub fn take(&mut self) -> Option<WindowCommand> {
        if self.order.is_empty() {
            self.folders = false;
            return None;
        }
        let keys: Vec<_> = self.order.drain(..self.order.len().min(MESSAGE_PATHS)).collect();
        let flags = keys.iter().filter_map(|k| self.flags.remove(k)).collect();
        let paths = keys.into_iter().map(|(p, _)| p).collect();
        Some(WindowCommand::FsChanged { paths, flags })
    }
}

/// What is left of a batch's debounce since its first event at t (zero: due). One reading of the
/// clock: two could straddle the deadline and underflow.
pub fn debounce_left(t: Instant, debounce: Duration) -> Duration {
    debounce.saturating_sub(t.elapsed())
}

/// Where a batch goes (the link's window.command).
pub type Sink = Box<dyn FnMut(WindowCommand) + Send>;

struct Queue {
    batch: Batch,
    first: Option<Instant>,
    stop: bool,
}

struct Shared {
    q: Mutex<Queue>,
    cv: Condvar,
}

impl Shared {
    fn add(&self, path: &str, flags: u32) {
        if flags == 0 {
            return;
        }
        let mut q = self.q.lock().unwrap_or_else(|e| e.into_inner());
        q.batch.add(path, flags);
        q.first.get_or_insert_with(Instant::now);
        self.cv.notify_all();
    }
}

pub struct FsWatcher {
    watcher: RecommendedWatcher,
    mode: RecursiveMode,
    roots: BTreeSet<PathBuf>,
    shared: Arc<Shared>,
    batcher: Option<JoinHandle<()>>,
}

impl FsWatcher {
    /// debounce: how long a batch waits for more after its first event.
    pub fn new(debounce: Duration, mut sink: Sink) -> notify::Result<FsWatcher> {
        let shared = Arc::new(Shared { q: Mutex::new(Queue { batch: Batch::default(), first: None, stop: false }), cv: Condvar::new() });
        let s = shared.clone();
        let watcher = notify::recommended_watcher(move |res: notify::Result<Event>| match res {
            Ok(ev) => {
                let f = flags_of(&ev);
                for p in &ev.paths {
                    s.add(&p.to_string_lossy(), f);
                }
            }
            Err(e) => {
                // a watch that broke: whatever it covered is read again
                for p in &e.paths {
                    s.add(&p.to_string_lossy(), FSE_MUST_SCAN_SUBDIRS);
                }
            }
        })?;
        let s = shared.clone();
        let batcher = std::thread::Builder::new()
            .name("deckhand-fs-watch".into())
            .spawn(move || {
                loop {
                    let mut q = s.q.lock().unwrap_or_else(|e| e.into_inner());
                    loop {
                        if q.stop {
                            return;
                        }
                        match q.first.map(|t| debounce_left(t, debounce)) {
                            Some(left) if left.is_zero() => break,
                            Some(left) => q = s.cv.wait_timeout(q, left).unwrap_or_else(|e| e.into_inner()).0,
                            None => q = s.cv.wait(q).unwrap_or_else(|e| e.into_inner()),
                        }
                    }
                    q.first = None;
                    let mut batch = std::mem::take(&mut q.batch);
                    drop(q);
                    while let Some(c) = batch.take() {
                        sink(c);
                    }
                }
            })
            .map_err(notify::Error::io)?;
        Ok(FsWatcher { watcher, mode: RecursiveMode::Recursive, roots: BTreeSet::new(), shared, batcher: Some(batcher) })
    }

    /// Only what is right in a folder is told, nothing of the folders in it.
    pub fn flat(mut self) -> Self {
        self.mode = RecursiveMode::NonRecursive;
        self
    }

    /// The folders watched now.
    pub fn roots(&self) -> impl Iterator<Item = &Path> {
        self.roots.iter().map(PathBuf::as_path)
    }

    /// Watches exactly these folders (watch_sync): new ones are watched and reported with
    /// FSE_WATCH_INSTALLED, ones no longer wanted let go. Returns the folders that could not be
    /// watched, with why (they are tried again at the next sync).
    pub fn sync(&mut self, folders: &[PathBuf]) -> Vec<(PathBuf, String)> {
        let want: BTreeSet<PathBuf> = folders.iter().cloned().collect();
        let gone: Vec<PathBuf> = self.roots.difference(&want).cloned().collect();
        for p in gone {
            let _ = self.watcher.unwatch(&p);
            self.roots.remove(&p);
        }
        let mut failed = Vec::new();
        for p in want {
            if self.roots.contains(&p) {
                continue;
            }
            match self.watcher.watch(&p, self.mode) {
                Ok(()) => {
                    self.shared.add(&p.to_string_lossy(), FSE_WATCH_INSTALLED);
                    self.roots.insert(p);
                }
                Err(e) => failed.push((p, e.to_string())),
            }
        }
        failed
    }
}

impl Drop for FsWatcher {
    fn drop(&mut self) {
        self.shared.q.lock().unwrap_or_else(|e| e.into_inner()).stop = true;
        self.shared.cv.notify_all();
        if let Some(t) = self.batcher.take() {
            let _ = t.join();
        }
    }
}

// ---- the core's folders ----

/// How long the changes of one moment are gathered (src/editor_watch.odin's stream did as long).
const SETTLES: Duration = Duration::from_millis(50);
/// A folder that cannot be watched, as one that is not there: tried again after this, then twice as long.
const AGAIN_FIRST: Duration = Duration::from_secs(1);
const AGAIN_MOST: Duration = Duration::from_secs(60);

/// What the core is to hear of.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Folders {
    /// the user's: a project's, a session's
    pub work: BTreeSet<PathBuf>,
    /// where agents have their settings (`state.live.watch`)
    pub config: BTreeSet<PathBuf>,
}

/// What changed in the user's folders that a list of files or the name of a branch would show. What is
/// written to a file that was there already is neither.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Moved {
    /// something came, went or has another name
    pub files: bool,
    /// git's own folder: its HEAD, a branch, the index
    pub git: bool,
}

impl Moved {
    fn seen(work: &BTreeSet<PathBuf>, paths: &[String], flags: &[u32]) -> Self {
        let mut this = Self::default();
        for (path, flags) in paths.iter().zip(flags) {
            let path = Path::new(path);
            if !work.iter().any(|folder| path.starts_with(folder)) {
                continue;
            }
            let mut inside = path.components().skip_while(|part| part.as_os_str() != ".git");
            if inside.next().is_some() {
                // (an object alone is nothing until a branch has it)
                this.git |= inside.next().is_none_or(|part| part.as_os_str() != "objects");
            } else {
                this.files |= flags & FSE_STRUCTURE != 0;
            }
        }
        this
    }
}

impl std::ops::BitOrAssign for Moved {
    fn bitor_assign(&mut self, more: Self) {
        (self.files, self.git) = (self.files | more.files, self.git | more.git);
    }
}

/// The way to the core, and what it is still to hear when there is none for a while.
#[derive(Default)]
struct Way {
    core: Option<Arc<Transport>>,
    unsaid: Batch,
    /// those of [`Folders::work`] that are watched, by their real paths
    work: BTreeSet<PathBuf>,
}

impl Way {
    fn say(&mut self) {
        while let Some(core) = &self.core
            && let Some(seen) = self.unsaid.take()
        {
            if core.send_json(&out::window_command("", &seen, true)).is_err() {
                self.core = None; // (the link says itself that it ended)
                self.keep(seen);
            }
        }
    }

    fn keep(&mut self, seen: WindowCommand) {
        if let WindowCommand::FsChanged { paths, flags } = seen {
            paths.iter().zip(flags).for_each(|(path, flags)| self.unsaid.add(path, flags));
        }
    }
}

fn held(way: &Mutex<Way>) -> MutexGuard<'_, Way> {
    way.lock().unwrap_or_else(|e| e.into_inner())
}

/// Tells the core what changes in the folders it is to hear of: it watches none itself. The watching, the
/// looking at the disk and the sending are on threads of its own.
pub struct CoreFolders {
    home: PathBuf,
    now: Folders,
    way: Arc<Mutex<Way>>,
    moved: Arc<dyn Fn(Moved) + Send + Sync>,
    /// None: there was nothing to watch yet
    thread: Option<mpsc::Sender<Folders>>,
}

impl CoreFolders {
    /// `home`: the user's, which is never watched itself, nor a folder it is in. `moved` hears of the user's
    /// folders alone, on the watcher's thread.
    pub fn new(home: PathBuf, moved: impl Fn(Moved) + Send + Sync + 'static) -> Self {
        Self { home, now: Folders::default(), way: Arc::default(), moved: Arc::new(moved), thread: None }
    }

    /// The core, or none: what is seen meanwhile is kept for the next one.
    pub fn connect(&self, core: Option<Arc<Transport>>) {
        let mut way = held(&self.way);
        way.core = core;
        way.say();
    }

    /// Exactly these from now on. The same ones again are nothing new.
    pub fn set(&mut self, folders: Folders) {
        if folders == self.now {
            return;
        }
        self.now = folders;
        let (home, way, moved) = (&self.home, &self.way, &self.moved);
        let thread = self.thread.get_or_insert_with(|| {
            let (tell, told) = mpsc::channel();
            let (home, way, moved) = (home.clone(), way.clone(), moved.clone());
            let started = std::thread::Builder::new().name("deckhand-folders".into()).spawn(move || follow(&told, &home, way, moved));
            started.inspect_err(|why| eprintln!("Deckhand: folders are not watched: {why}")).ok();
            tell
        });
        let _ = thread.send(self.now.clone()); // (no thread: said already)
    }
}

/// Watches what it is told until nobody can tell it any more.
fn follow(told: &mpsc::Receiver<Folders>, home: &Path, way: Arc<Mutex<Way>>, moved: Arc<dyn Fn(Moved) + Send + Sync>) {
    let own = way.clone();
    let sink = Box::new(move |seen| {
        let mut way = held(&way);
        let of = if let WindowCommand::FsChanged { paths, flags } = &seen { Moved::seen(&way.work, paths, flags) } else { Moved::default() };
        way.keep(seen);
        way.say();
        drop(way);
        if of != Moved::default() {
            moved(of);
        }
    });
    let mut watcher = match FsWatcher::new(SETTLES, sink) {
        Ok(watcher) => watcher,
        Err(why) => return eprintln!("Deckhand: folders are not watched: {why}"),
    };
    let home = home.canonicalize().unwrap_or_else(|_| home.to_path_buf());
    let (mut want, mut again, mut said) = (Folders::default(), None::<Duration>, BTreeSet::new());
    loop {
        match again.map_or_else(|| told.recv().map_err(|_| RecvTimeoutError::Disconnected), |wait| told.recv_timeout(wait)) {
            Ok(folders) => (want, again) = (told.try_iter().last().unwrap_or(folders), None),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
        let mut failed = Vec::new();
        // by their real paths, as the core has them. A stream over all of the home folder is every program's
        // every write.
        let mut real = |folders: &BTreeSet<PathBuf>| -> BTreeSet<PathBuf> {
            let found = folders.iter().filter_map(|f| f.canonicalize().map_err(|why| failed.push((f.clone(), why.to_string()))).ok());
            found.filter(|f| !home.starts_with(f)).collect()
        };
        let (work, config) = (real(&want.work), real(&want.config));
        held(&own).work.clone_from(&work);
        let before = watcher.roots.clone();
        failed.extend(watcher.sync(&work.union(&config).cloned().collect::<Vec<_>>()));
        // What the core read of one before, for a window that is gone or before this one watched, may be old. (Of
        // the agents' settings it would say that they changed.)
        for new in work.iter().filter(|f| watcher.roots.contains(*f) && !before.contains(*f)) {
            watcher.shared.add(&new.to_string_lossy(), FSE_MUST_SCAN_SUBDIRS);
        }
        again = (!failed.is_empty()).then(|| again.map_or(AGAIN_FIRST, |wait| (wait * 2).min(AGAIN_MOST)));
        for (folder, why) in failed {
            if said.insert(folder.clone()) {
                eprintln!("Deckhand: {} is not watched: {why}", folder.display());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use notify::event::{AccessKind, DataChange, RenameMode};

    use super::*;

    fn ev(kind: EventKind) -> Event {
        Event::new(kind).add_path(PathBuf::from("/p/a"))
    }

    #[test]
    fn flags_follow_fsevents_numbering() {
        assert_eq!(flags_of(&ev(EventKind::Create(CreateKind::File))), FSE_ITEM_CREATED | FSE_ITEM_IS_FILE);
        assert_eq!(flags_of(&ev(EventKind::Create(CreateKind::Folder))), FSE_ITEM_CREATED | FSE_ITEM_IS_DIR);
        assert_eq!(flags_of(&ev(EventKind::Remove(RemoveKind::Any))), FSE_ITEM_REMOVED);
        assert_eq!(flags_of(&ev(EventKind::Modify(ModifyKind::Name(RenameMode::Both)))), FSE_ITEM_RENAMED);
        assert_eq!(flags_of(&ev(EventKind::Modify(ModifyKind::Data(DataChange::Content)))), FSE_ITEM_MODIFIED);
        assert_eq!(flags_of(&ev(EventKind::Modify(ModifyKind::Metadata(MetadataKind::Extended)))), FSE_ITEM_XATTR_MOD);
        assert_eq!(flags_of(&ev(EventKind::Access(AccessKind::Any))), 0);
        assert_eq!(flags_of(&ev(EventKind::Other)), FSE_MUST_SCAN_SUBDIRS);
        // content changes are not structural; every create/remove/rename is
        assert_eq!(flags_of(&ev(EventKind::Modify(ModifyKind::Data(DataChange::Any)))) & FSE_STRUCTURE, 0);
        for k in [EventKind::Create(CreateKind::Any), EventKind::Remove(RemoveKind::Any), EventKind::Modify(ModifyKind::Name(RenameMode::From))] {
            assert_ne!(flags_of(&ev(k)) & FSE_STRUCTURE, 0);
        }
        let rescan = ev(EventKind::Modify(ModifyKind::Any)).set_flag(notify::event::Flag::Rescan);
        assert_ne!(flags_of(&rescan) & FSE_MUST_SCAN_SUBDIRS, 0);
    }

    #[test]
    fn batches_coalesce_per_path_in_order() {
        let mut b = Batch::default();
        b.add("/b", FSE_ITEM_MODIFIED);
        b.add("/a", FSE_ITEM_CREATED);
        b.add("/b", FSE_ITEM_RENAMED);
        b.add("/c", 0); // never a 0 flag
        assert_eq!(b.take(), Some(WindowCommand::FsChanged { paths: vec!["/b".into(), "/a".into()], flags: vec![FSE_ITEM_MODIFIED | FSE_ITEM_RENAMED, FSE_ITEM_CREATED] }));
        assert!(b.is_empty() && b.take().is_none());
    }

    // A watch root's install is its own entry: a real event on the root keeps its own flags.
    #[test]
    fn watch_installed_is_never_ored_into_a_real_event() {
        let mut b = Batch::default();
        b.add("/r", FSE_ITEM_MODIFIED);
        b.add("/r", FSE_WATCH_INSTALLED);
        b.add("/r", FSE_ITEM_CREATED);
        b.add("/r", FSE_WATCH_INSTALLED);
        b.add("/s", FSE_WATCH_INSTALLED | FSE_ITEM_REMOVED); // split even when given together
        let Some(WindowCommand::FsChanged { paths, flags }) = b.take() else { panic!() };
        assert_eq!(paths, vec!["/r", "/r", "/s", "/s"]);
        assert_eq!(flags, vec![FSE_ITEM_MODIFIED | FSE_ITEM_CREATED, FSE_WATCH_INSTALLED, FSE_WATCH_INSTALLED, FSE_ITEM_REMOVED]);
    }

    #[test]
    fn debounce_left_never_underflows() {
        let past = Instant::now() - Duration::from_secs(1);
        assert_eq!(debounce_left(past, Duration::from_millis(50)), Duration::ZERO);
        let now = Instant::now();
        assert!(debounce_left(now, Duration::from_secs(10)) <= Duration::from_secs(10));
        // a sweep across the deadline: one reading each, never a panic
        let t = Instant::now();
        let d = Duration::from_micros(200);
        let until = t + Duration::from_millis(5);
        while Instant::now() < until {
            let _ = debounce_left(t, d);
        }
    }

    // A real watch on a temp folder: its install, then a file made in it, reach the sink as
    // Fs_Changed from the watcher's own threads.
    #[test]
    fn watches_a_folder_and_reports_changes() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let (tx, rx) = mpsc::channel();
        let mut w = FsWatcher::new(Duration::from_millis(50), Box::new(move |c| _ = tx.send(c))).unwrap();
        assert!(w.sync(std::slice::from_ref(&root)).is_empty());
        assert_eq!(w.roots().collect::<Vec<_>>(), vec![root.as_path()]);
        let first = rx.recv_timeout(Duration::from_secs(60)).unwrap();
        let WindowCommand::FsChanged { paths, flags } = first else { panic!("{first:?}") };
        assert_eq!(paths[0], root.to_string_lossy());
        assert_ne!(flags[0] & FSE_WATCH_INSTALLED, 0);
        // FSEvents may start its stream a moment after watch returns
        std::thread::sleep(Duration::from_millis(300));
        std::fs::write(root.join("new.txt"), b"x").unwrap();
        let deadline = Instant::now() + Duration::from_secs(60);
        let mut saw = false;
        while !saw && Instant::now() < deadline {
            if let Ok(WindowCommand::FsChanged { paths, flags }) = rx.recv_timeout(Duration::from_millis(200)) {
                assert!(flags.iter().all(|f| *f != 0));
                saw = paths.iter().any(|p| p.ends_with("new.txt"));
            }
        }
        assert!(saw, "the new file was reported");
        // let go: no longer a root
        assert!(w.sync(&[]).is_empty());
        assert_eq!(w.roots().count(), 0);
        // a folder that does not exist is reported, not watched
        let missing = root.join("nope");
        assert_eq!(w.sync(std::slice::from_ref(&missing)).len(), 1);
    }

    // Any order of events in a batch: every change is told, by its own path or by its folder to be read again,
    // in messages of a bounded size; a storm does not grow the batch past what it is in.
    #[test]
    fn a_storm_is_told_by_folder() {
        for (folders, files) in [(1, 9), (3, MESSAGE_PATHS), (40, BATCH_PATHS / 40), (40, BATCH_PATHS), (BATCH_PATHS + 7, 3)] {
            let mut b = Batch::default();
            b.add("/p", FSE_WATCH_INSTALLED);
            let mut most = 0;
            for file in 0..files {
                for folder in 0..folders {
                    b.add(&format!("/p/{folder}/{file}"), FSE_ITEM_CREATED);
                    most = most.max(b.order.len());
                }
            }
            // (what was made of files once is not made of folders again: a batch kept for the next core)
            let mut kept = Way::default();
            while let Some(seen) = b.take() {
                kept.keep(seen);
            }
            assert!(b.is_empty() && !b.folders && b.flags.is_empty());
            let mut told = BTreeMap::new();
            while let Some(WindowCommand::FsChanged { paths, flags }) = kept.unsaid.take() {
                assert!(paths.len() <= MESSAGE_PATHS && paths.len() == flags.len());
                told.extend(paths.into_iter().zip(flags));
            }
            let storm = folders * files >= BATCH_PATHS;
            assert_eq!(told.remove("/p"), Some(FSE_WATCH_INSTALLED));
            assert_eq!(told.len(), if storm { folders } else { folders * files }, "{folders} x {files}");
            assert!(told.iter().all(|(path, flags)| (path.matches('/').count(), *flags) == if storm { (2, FSE_MUST_SCAN_SUBDIRS) } else { (3, FSE_ITEM_CREATED) }));
            assert!(most <= BATCH_PATHS.max(folders) + 1, "{most}");
        }
    }

    // Neither the home folder nor one it is in is watched, whoever asks; one that is not there yet is, once it is.
    #[test]
    fn folders_too_wide_are_left_and_late_ones_come() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().canonicalize().unwrap();
        let (project, late) = (home.join("code"), home.join("late"));
        std::fs::create_dir(&project).unwrap();
        let mut folders = CoreFolders::new(home.clone(), |_| {});
        let way = folders.way.clone();
        let told = move |want: &Path| {
            let until = Instant::now() + Duration::from_secs(60);
            loop {
                let seen: BTreeSet<PathBuf> = held(&way).unsaid.order.iter().map(|(path, _)| path.into()).collect();
                if seen.contains(want) || Instant::now() > until {
                    return seen;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        };
        let top = home.ancestors().last().unwrap().to_path_buf(); // (`/`; on Windows that of its drive)
        let want = Folders { work: [&project, &late, &home, &top].map(Clone::clone).into(), config: BTreeSet::new() };
        folders.set(want.clone());
        assert_eq!(told(&project), [project.clone()].into());
        std::fs::create_dir(&late).unwrap();
        assert_eq!(told(&late), [project.clone(), late.clone()].into());
        // the same again starts nothing
        held(&folders.way).unsaid = Batch::default();
        folders.set(want);
        std::fs::write(late.join("a"), "x").unwrap();
        let mut seen = told(&late.join("a"));
        // (that a folder was made may be told only now, though it was before the watch: macOS counts its events
        // late, and notify asks again from where it was when a folder is added. A start says other things.)
        for made in [&project, &late] {
            let flags = held(&folders.way).unsaid.flags.get(&(made.to_str().unwrap().into(), false)).copied();
            if flags.is_some_and(|flags| flags & FSE_ITEM_CREATED != 0 && flags & FSE_MUST_SCAN_SUBDIRS == 0) {
                seen.remove(made);
            }
        }
        assert_eq!(seen, [late.join("a")].into());
    }

    // A panel reads its folders again for it, so it is told of nothing else.
    #[test]
    fn only_what_a_list_or_a_branch_would_show_has_moved() {
        let work: BTreeSet<PathBuf> = [PathBuf::from("/p"), "/q".into()].into();
        let of = |path: &str, flags: u32| {
            let Moved { files, git } = Moved::seen(&work, &[path.into()], &[flags]);
            (files, git)
        };
        let came = FSE_ITEM_CREATED | FSE_ITEM_IS_FILE;
        for (path, flags, moved) in [
            ("/p/a.rs", came, (true, false)),
            ("/q/src/a.rs", FSE_ITEM_RENAMED | FSE_ITEM_MODIFIED, (true, false)),
            ("/p", FSE_MUST_SCAN_SUBDIRS, (true, false)),
            ("/p/a.rs", FSE_ITEM_MODIFIED | FSE_ITEM_XATTR_MOD, (false, false)),
            ("/p", FSE_WATCH_INSTALLED, (false, false)),
            ("/home/.claude/a.json", came, (false, false)),
            ("/pp/a.rs", came, (false, false)),
            ("/p/.git/HEAD", FSE_ITEM_RENAMED, (false, true)),
            ("/p/.git/index", FSE_ITEM_MODIFIED, (false, true)),
            ("/p/sub/.git", FSE_MUST_SCAN_SUBDIRS, (false, true)),
            ("/p/.git/objects/ab/cdef", came, (false, false)),
            ("/p/.gitignore", came, (true, false)),
        ] {
            assert_eq!(of(path, flags), moved, "{path} {flags:x}");
        }
        let both = Moved::seen(&work, &["/p/a".into(), "/p/.git/HEAD".into(), "/p/b".into()], &[came, came, FSE_ITEM_MODIFIED]);
        assert_eq!(both, Moved { files: true, git: true });
    }

    // From the disk to who hears of it: the user's folder, and not the agents' settings.
    #[test]
    fn a_new_file_in_a_checkout_is_told_of_and_one_in_the_settings_is_not() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().canonicalize().unwrap();
        let (project, config) = (home.join("code"), home.join(".claude"));
        for folder in [&project, &config] {
            std::fs::create_dir(folder).unwrap();
        }
        let (tell, told) = mpsc::channel();
        let mut folders = CoreFolders::new(home, move |moved| _ = tell.send(moved));
        folders.set(Folders { work: [project.clone()].into(), config: [config.clone()].into() });
        let files = Moved { files: true, git: false };
        assert_eq!(told.recv_timeout(Duration::from_secs(20)), Ok(files), "it is watched from now on");
        while told.recv_timeout(Duration::from_millis(500)).is_ok() {}
        std::fs::write(config.join("a.json"), "x").unwrap();
        assert_eq!(told.recv_timeout(Duration::from_secs(1)), Err(RecvTimeoutError::Timeout));
        std::fs::write(project.join("a"), "x").unwrap();
        assert_eq!(told.recv_timeout(Duration::from_secs(20)), Ok(files));
    }
}
