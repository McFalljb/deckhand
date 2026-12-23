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
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use notify::event::{CreateKind, MetadataKind, ModifyKind, RemoveKind};
use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};

use crate::commands::WindowCommand;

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

/// Events in, one batch out: paths coalesced (their flags OR'd), in the order first seen. A watch
/// root's FSE_WATCH_INSTALLED stays an entry of its own (editor_watch.odin queues it apart from
/// the stream's events), never OR'd into a real event's flags for the same path.
#[derive(Default, Debug)]
pub struct Batch {
    /// (path, installed): installed is the FSE_WATCH_INSTALLED entry
    order: Vec<(String, bool)>,
    flags: BTreeMap<(String, bool), u32>,
}

impl Batch {
    pub fn add(&mut self, path: &str, flags: u32) {
        if flags & FSE_WATCH_INSTALLED != 0 {
            self.add_entry(path, true, FSE_WATCH_INSTALLED);
        }
        self.add_entry(path, false, flags & !FSE_WATCH_INSTALLED);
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

    /// The Fs_Changed this batch is (None: empty).
    pub fn take(&mut self) -> Option<WindowCommand> {
        if self.order.is_empty() {
            return None;
        }
        let keys = std::mem::take(&mut self.order);
        let flags = keys.iter().map(|k| self.flags[k]).collect();
        let paths = keys.into_iter().map(|(p, _)| p).collect();
        self.flags.clear();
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
                    let cmd = q.batch.take();
                    drop(q);
                    if let Some(c) = cmd {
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

    /// One more folder (watch_folder).
    pub fn add(&mut self, folder: &Path) -> Result<(), String> {
        let mut all: Vec<PathBuf> = self.roots.iter().cloned().collect();
        all.push(folder.to_path_buf());
        match self.sync(&all).into_iter().next() {
            Some((_, why)) => Err(why),
            None => Ok(()),
        }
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

#[cfg(test)]
mod tests {
    use std::sync::mpsc;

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
        let first = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        let WindowCommand::FsChanged { paths, flags } = first else { panic!("{first:?}") };
        assert_eq!(paths[0], root.to_string_lossy());
        assert_ne!(flags[0] & FSE_WATCH_INSTALLED, 0);
        // FSEvents may start its stream a moment after watch returns
        std::thread::sleep(Duration::from_millis(300));
        std::fs::write(root.join("new.txt"), b"x").unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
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
        assert!(w.add(&missing).is_err());
    }
}
