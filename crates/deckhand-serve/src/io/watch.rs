//! Eyes on the folders that somebody shows (`deckhand_core::engine::io::Watch`).
//!
//! The system tells `notify`'s thread of each change. What isn't right in a wanted folder is thrown away there, and of the rest only the folder is
//! kept. So however much happens, the loop hears of a folder at most once in [`GAP`], and no more waits than there are wanted folders.
//!
//! On Linux each folder is watched by itself. macOS tells of everything below a folder at once, so only the outermost ones are.

use std::{
    collections::{BTreeMap, BTreeSet},
    mem,
    path::{Path, PathBuf},
    sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError},
    thread,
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
}
#[derive(Default)]
struct Now {
    wanted: BTreeSet<Place>,
    /// Somebody said so since the thread looked last.
    is_new: bool,
    /// The wanted folders by where they really are: so the system names them.
    named: BTreeMap<PathBuf, Vec<Place>>,
    /// A watch ends with its folder. Another folder can be in its place by now.
    gone: BTreeSet<PathBuf>,
    seen: Seen,
    /// What the loop hears next.
    told: Seen,
    has_thread: bool,
    ends: bool,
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

impl Eyes {
    pub fn new(waker: Waker, note: fn(&str)) -> Self {
        Self(Arc::new(Shared { now: Mutex::default(), changed: Condvar::new(), waker, note }))
    }
    /// The next that the loop hears.
    pub fn take(&self) -> Option<Event> {
        let told = mem::take(&mut self.0.now().told);
        (!told.is_empty()).then(|| Event::OnDisk(if told.lost { Where::Anywhere } else { Where::In(told.folders) }))
    }
    /// Nobody looks any more. The thread ends by itself.
    pub fn close(&self) {
        self.0.now().ends = true;
        self.0.changed.notify_one();
    }
}
impl Watch for Eyes {
    fn watches(&mut self, folders: &BTreeSet<Place>) {
        let mut now = self.0.now();
        // (one that couldn't be watched is tried again when somebody looks again)
        let lacks = now.named.values().map(Vec::len).sum::<usize>() < now.wanted.len();
        if now.wanted == *folders && !lacks {
            return;
        }
        now.wanted.clone_from(folders);
        now.is_new = true;
        if !mem::replace(&mut now.has_thread, true) {
            let shared = self.0.clone();
            if thread::Builder::new().name("watch".into()).spawn(move || shared.lives()).is_err() {
                now.has_thread = false;
            }
        }
        self.0.changed.notify_one();
    }
}

impl Shared {
    fn now(&self) -> MutexGuard<'_, Now> {
        self.now.lock().unwrap_or_else(PoisonError::into_inner)
    }
    /// The one thread that begins and ends watches: that can take long, on a disk of another machine for example. So it holds nothing then that
    /// anybody waits for, and `notify` neither.
    fn lives(self: Arc<Self>) {
        let mut watcher: Option<RecommendedWatcher> = None;
        let mut watched: BTreeSet<PathBuf> = BTreeSet::new();
        let (mut told, mut has_said) = (None::<Instant>, false);
        loop {
            let mut now = self.now();
            loop {
                if now.ends {
                    return;
                }
                if now.is_new || !now.gone.is_empty() {
                    break;
                }
                let left = told.map_or(Duration::ZERO, |told| GAP.saturating_sub(told.elapsed()));
                if now.seen.is_empty() {
                    now = self.changed.wait(now).unwrap_or_else(PoisonError::into_inner);
                } else if !left.is_zero() {
                    now = self.changed.wait_timeout(now, left).unwrap_or_else(PoisonError::into_inner).0;
                } else {
                    let seen = mem::take(&mut now.seen);
                    now.told.folders.extend(seen.folders);
                    now.told.lost |= seen.lost;
                    told = Some(Instant::now());
                    self.waker.wake();
                }
            }
            now.is_new = false;
            let (wanted, gone) = (now.wanted.clone(), mem::take(&mut now.gone));
            drop(now);

            // (nobody looks, so nothing is there that could wake anybody)
            if wanted.is_empty() {
                (watcher, watched) = (None, BTreeSet::new());
                (self.now().named, self.now().seen) = Default::default();
                continue;
            }
            let mut named: BTreeMap<PathBuf, Vec<Place>> = BTreeMap::new();
            for place in &wanted {
                if let Ok(real) = place.path().canonicalize() {
                    named.entry(real).or_default().push(place.clone());
                }
            }
            let is_below = |at: &Path| BELOW == RecursiveMode::Recursive && at.ancestors().skip(1).any(|above| named.contains_key(above));
            let tops: BTreeSet<_> = named.keys().filter(|at| !is_below(at)).cloned().collect();
            if watcher.is_none() {
                let shared = self.clone();
                let config = Config::default().with_event_kinds(EventKindMask::CORE).with_follow_symlinks(false);
                watcher = RecommendedWatcher::new(move |event| shared.hears(event), config).ok();
            }
            let before = watched.clone();
            let mut fails = watcher.is_none() || named.values().map(Vec::len).sum::<usize>() < wanted.len();
            if let Some(watcher) = &mut watcher {
                for at in watched.iter().filter(|at| !tops.contains(*at) || gone.contains(*at)) {
                    let _ = watcher.unwatch(at); // (it can have ended with its folder)
                }
                watched.retain(|at| tops.contains(at) && !gone.contains(at));
                for at in &tops {
                    if !watched.contains(at) && watcher.watch(at, BELOW).is_ok() {
                        watched.insert(at.clone());
                    }
                }
            }
            named.retain(|at, _| at.ancestors().take(if BELOW == RecursiveMode::Recursive { usize::MAX } else { 1 }).any(|at| watched.contains(at)));
            fails |= named.values().map(Vec::len).sum::<usize>() < wanted.len();
            if fails && !mem::replace(&mut has_said, true) {
                (self.note)("not every folder that is shown can be watched. What changes there shows when somebody comes back to it.");
            }
            let mut now = self.now();
            // (whoever looked there before this can have missed something)
            // (and on macOS all watches are one, which begins anew with each change of them)
            let is_anew = BELOW == RecursiveMode::Recursive && watched != before;
            let new: Vec<_> = named.iter().filter(|(at, places)| is_anew || gone.contains(*at) || now.named.get(*at) != Some(*places)).flat_map(|(_, places)| places.clone()).collect();
            now.seen.folders.extend(new);
            now.named = named;
        }
    }
    /// On `notify`'s thread, for every single change.
    fn hears(&self, event: notify::Result<notify::Event>) {
        let mut now = self.now();
        let is_quiet = now.seen.is_empty();
        match event {
            Ok(event) if event.need_rescan() => now.seen.lost = true,
            Ok(event) => {
                let ends = matches!(event.kind, EventKind::Create(_) | EventKind::Remove(_) | EventKind::Modify(ModifyKind::Name(_)));
                for path in &event.paths {
                    let now = &mut *now;
                    let itself = now.named.get(path);
                    // (macOS goes by the path, whichever folder is there)
                    if itself.is_some() && ends && BELOW == RecursiveMode::NonRecursive {
                        now.gone.insert(path.clone());
                    }
                    let places = path.parent().and_then(|folder| now.named.get(folder)).into_iter().chain(itself).flatten();
                    for place in places {
                        if !now.seen.folders.contains(place) {
                            now.seen.folders.insert(place.clone());
                        }
                    }
                }
            }
            // (the system's own trouble: nobody can tell what it left out)
            Err(_) => now.seen.lost = true,
        }
        if is_quiet && !now.seen.is_empty() || !now.gone.is_empty() {
            self.changed.notify_one();
        }
    }
}

#[cfg(test)]
mod tests;
