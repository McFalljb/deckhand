//! Eyes on the folders that somebody shows (`deckhand_core::engine::io::Watch`).
//!
//! The system tells `notify`'s thread of each change. What isn't right in a wanted folder is thrown away there, and of the rest only the folder is
//! kept. So however much happens, the loop hears of a folder at most once in [`GAP`], and no more waits than there are wanted folders.
//!
//! **A watch is of a folder, and somebody shows a name.** Another folder can get that name: a link leads elsewhere, one goes and one comes. So
//! whenever something came, went or was renamed where somebody looks, or when hints were lost, it is worked out anew which folder each name
//! is, before the loop hears of it. For a name that is nowhere, the nearest folder above it is watched.
//!
//! On Linux each folder is watched by itself. macOS tells of everything below a folder at once, so only the outermost ones are.

use std::{
    collections::{BTreeMap, BTreeSet},
    mem,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, mpsc},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use deckhand_core::{
    engine::{
        Event,
        io::{Watch, Where},
    },
    model::place::Place,
};
use deckhand_os::wake::Waker;
use notify::{Config, EventKind, EventKindMask, RecommendedWatcher, RecursiveMode, Watcher, event::ModifyKind};

const GAP: Duration = Duration::from_millis(200);
const BELOW: RecursiveMode = if cfg!(target_os = "macos") { RecursiveMode::Recursive } else { RecursiveMode::NonRecursive };

/// Who has a copy sees the same.
#[derive(Clone)]
pub struct Eyes(Arc<Shared>);
struct Shared {
    now: Mutex<Now>,
    changed: Condvar,
    waker: Waker,
    note: fn(&str),
    /// [`GAP`]. A test has less time.
    gap: Duration,
}
#[derive(Default)]
struct Now {
    wanted: BTreeSet<Place>,
    /// Somebody said so since the thread looked last.
    is_new: bool,
    /// The wanted folders by where they really are: so the system names them.
    named: BTreeMap<PathBuf, Vec<Place>>,
    /// Those that are nowhere, by what would come first there.
    awaited: BTreeMap<PathBuf, Vec<Place>>,
    /// Something came or went, so a name can be another folder's by now.
    moved: bool,
    /// A watch ends with its folder. Another one with the same number can be in its place.
    gone: BTreeSet<PathBuf>,
    seen: Seen,
    /// What the loop hears next.
    told: Seen,
    /// The thread, once there was something to do. Whoever lives, that one or `notify`'s, has the other end of the second.
    thread: Option<(JoinHandle<()>, mpsc::Receiver<()>)>,
    ends: bool,
}
impl Now {
    /// Some wanted folder is neither watched nor waited for.
    fn lacks(&self) -> bool {
        self.named.values().chain(self.awaited.values()).map(Vec::len).sum::<usize>() < self.wanted.len()
    }
}
#[derive(Default)]
struct Seen {
    folders: BTreeSet<Place>,
    lost: bool,
}
impl Seen {
    fn is_empty(&self) -> bool {
        self.folders.is_empty() && !self.lost
    }
}
/// What is watched: the very folder in each place, and how.
type Watched = BTreeMap<PathBuf, ((u64, u64), RecursiveMode)>;
/// Which folder is there now, and where that really is.
fn really(at: &Path) -> Option<(PathBuf, (u64, u64))> {
    let real = at.canonicalize().ok()?;
    let is = real.metadata().ok()?;
    Some((real, (is.dev(), is.ino())))
}

impl Eyes {
    pub fn new(waker: Waker, note: fn(&str)) -> Self {
        Self::with_gap(GAP, waker, note)
    }
    fn with_gap(gap: Duration, waker: Waker, note: fn(&str)) -> Self {
        Self(Arc::new(Shared { now: Mutex::default(), changed: Condvar::new(), waker, note, gap }))
    }
    /// The next that the loop hears.
    pub fn take(&self) -> Option<Event> {
        let told = mem::take(&mut self.0.now().told);
        (!told.is_empty()).then(|| Event::OnDisk(if told.lost { Where::Anywhere } else { Where::In(told.folders) }))
    }
    /// Nobody looks any more. Whether nothing of this is left within that time, neither its thread nor `notify`'s: a disk can hold them up.
    #[must_use]
    pub fn end(&self, within: Duration) -> bool {
        let mut now = self.0.now();
        now.ends = true;
        self.0.changed.notify_one();
        let Some((thread, lives)) = now.thread.take() else { return true };
        drop(now);
        let is_over = lives.recv_timeout(within) != Err(mpsc::RecvTimeoutError::Timeout);
        if is_over {
            let _ = thread.join(); // (it has let go of everything, also if it broke off)
        } else {
            self.0.now().thread = Some((thread, lives));
        }
        is_over
    }
}
impl Watch for Eyes {
    fn watches(&mut self, folders: &BTreeSet<Place>) {
        let mut now = self.0.now();
        // (one that couldn't be watched is tried again when somebody looks again. One that isn't there is waited for)
        if now.ends || now.wanted == *folders && !now.lacks() {
            return;
        }
        now.wanted.clone_from(folders);
        now.is_new = true;
        if now.thread.is_none() {
            let (shared, (lives, all)) = (self.0.clone(), mpsc::channel());
            now.thread = thread::Builder::new().name("watch".into()).spawn(move || shared.lives(lives)).ok().map(|thread| (thread, all));
        }
        self.0.changed.notify_one();
    }
}

impl Shared {
    fn now(&self) -> MutexGuard<'_, Now> {
        self.now.lock().unwrap_or_else(PoisonError::into_inner)
    }
    /// The one thread that begins and ends watches: that can take long, on a disk of another machine for example. So it holds nothing then that
    /// anybody waits for, and `notify` neither. `alive`: whoever has one may still do something. (It goes last of all, after the watcher.)
    fn lives(self: Arc<Self>, alive: mpsc::Sender<()>) {
        let (mut watcher, mut watched) = (None::<RecommendedWatcher>, Watched::new());
        // Which folder each wanted name was when somebody last looked, if it can be watched.
        let mut known: BTreeMap<Place, (u64, u64)> = BTreeMap::new();
        let (mut told, mut has_said) = (None::<Instant>, false);
        loop {
            let mut now = self.now();
            loop {
                if now.ends {
                    return;
                }
                let left = told.map_or(Duration::ZERO, |told| self.gap.saturating_sub(told.elapsed()));
                let has_news = now.moved || !now.seen.is_empty();
                if now.is_new || has_news && left.is_zero() {
                    break;
                }
                now = if has_news { self.changed.wait_timeout(now, left).unwrap_or_else(PoisonError::into_inner).0 } else { self.changed.wait(now).unwrap_or_else(PoisonError::into_inner) };
            }
            let is_new = mem::take(&mut now.is_new);
            if mem::take(&mut now.moved) || now.seen.lost || is_new {
                let (wanted, gone, lost) = (now.wanted.clone(), mem::take(&mut now.gone), now.seen.lost);
                drop(now);
                // (nobody looks, so nothing is there that could wake anybody. And after a loss nobody can tell which watches are left)
                if wanted.is_empty() || lost {
                    (watcher, watched) = (None, Watched::new());
                }
                let mut named: BTreeMap<PathBuf, Vec<Place>> = BTreeMap::new();
                let (mut are, mut tops, mut awaited) = (BTreeMap::new(), Watched::new(), BTreeMap::<_, Vec<_>>::new());
                for place in &wanted {
                    if let Some((real, is)) = really(place.path()) {
                        tops.insert(real.clone(), (is, BELOW));
                        named.entry(real).or_default().push(place.clone());
                        are.insert(place.clone(), is);
                    }
                }
                for place in wanted.iter().filter(|place| !are.contains_key(*place)) {
                    let mut ways = place.path().ancestors().zip(place.path().ancestors().skip(1));
                    if let Some((next, (real, is))) = ways.find_map(|(next, above)| Some((next, really(above)?))) {
                        awaited.entry(real.join(next.file_name().unwrap_or_default())).or_default().push(place.clone());
                        tops.entry(real).or_insert((is, RecursiveMode::NonRecursive));
                    }
                }
                let outer: BTreeSet<_> = tops.iter().filter(|(_, (_, how))| *how == RecursiveMode::Recursive).map(|(at, _)| at.clone()).collect();
                tops.retain(|at, _| !at.ancestors().skip(1).any(|above| outer.contains(above)));
                if watcher.is_none() && !wanted.is_empty() {
                    let (shared, alive) = (self.clone(), alive.clone());
                    let config = Config::default().with_event_kinds(EventKindMask::CORE).with_follow_symlinks(false);
                    watcher = RecommendedWatcher::new(move |event| shared.hears(event, &alive), config).ok();
                }
                let before = watched.clone();
                if let Some(watcher) = &mut watcher {
                    watched.retain(|at, it| {
                        let stays = tops.get(at) == Some(it) && !gone.contains(at);
                        if !stays {
                            let _ = watcher.unwatch(at); // (it can have ended with its folder)
                        }
                        stays
                    });
                    for (at, it) in &tops {
                        if !watched.contains_key(at) && watcher.watch(at, it.1).is_ok() {
                            watched.insert(at.clone(), *it);
                        }
                    }
                }
                let is_watched = |at: &Path| watched.contains_key(at) || at.ancestors().skip(1).any(|above| watched.get(above).is_some_and(|it| it.1 == RecursiveMode::Recursive));
                named.retain(|at, _| is_watched(at));
                awaited.retain(|at, _| at.parent().is_some_and(is_watched));
                are.retain(|place, _| named.values().flatten().any(|it| it == place));
                if are.len() + awaited.values().map(Vec::len).sum::<usize>() < wanted.len() && !mem::replace(&mut has_said, true) {
                    (self.note)("not every folder that is shown can be watched. What changes there shows when somebody comes back to it.");
                }
                // (whoever looked there before this can have missed something. And on macOS all watches are one, which begins anew with each
                // change of them)
                let is_anew = BELOW == RecursiveMode::Recursive && watched != before;
                let is_other = |place: &&Place| is_anew && are.contains_key(*place) || known.get(*place) != are.get(*place);
                now = self.now();
                now.seen.folders.extend(wanted.iter().filter(is_other).chain(gone.iter().filter_map(|at| named.get(at)).flatten()).cloned());
                (now.named, now.awaited, known) = (named, awaited, are);
            }
            // (somebody can look elsewhere meanwhile)
            let it = &mut *now;
            it.seen.folders.retain(|place| it.wanted.contains(place));
            if now.is_new || told.is_some_and(|told| told.elapsed() < self.gap) || now.seen.is_empty() {
                continue;
            }
            let seen = mem::take(&mut now.seen);
            now.told.folders.extend(seen.folders);
            now.told.lost |= seen.lost;
            told = Some(Instant::now());
            self.waker.wake();
        }
    }
    /// On `notify`'s thread, for every single change.
    fn hears(&self, event: notify::Result<notify::Event>, _alive: &mpsc::Sender<()>) {
        let mut now = self.now();
        let was_quiet = now.seen.is_empty() && !now.moved;
        match event {
            Ok(event) if event.need_rescan() => now.seen.lost = true,
            Ok(event) => {
                let moves = matches!(event.kind, EventKind::Create(_) | EventKind::Remove(_) | EventKind::Modify(ModifyKind::Name(_)));
                for path in &event.paths {
                    let now = &mut *now;
                    let itself = now.named.get(path);
                    // (macOS goes by the path, whichever folder is there)
                    if itself.is_some() && moves && BELOW == RecursiveMode::NonRecursive {
                        now.gone.insert(path.clone());
                    }
                    let folder = path.parent().and_then(|folder| now.named.get(folder));
                    now.moved |= moves && (folder.is_some() || itself.is_some() || now.awaited.contains_key(path));
                    now.seen.folders.extend(folder.into_iter().chain(itself).flatten().cloned());
                }
            }
            // (the system's own trouble: nobody can tell what it left out)
            Err(_) => now.seen.lost = true,
        }
        if was_quiet && (now.moved || !now.seen.is_empty()) {
            self.changed.notify_one();
        }
    }
}

#[cfg(test)]
mod tests;
