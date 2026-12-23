//! How much memory a search for a replace takes at most. It has a program of its own: what is counted is
//! all that this one holds.
#![cfg(unix)] // (elsewhere the guard hides every file)

use std::{
    alloc::{GlobalAlloc, Layout, System},
    fs,
    path::Path,
    sync::atomic::{AtomicUsize, Ordering::Relaxed},
    time::Duration,
};

use deckhand_find::{Found, Guard, Places, Query, replace::UNDO_MAX, search};

struct Counted;

static NOW: AtomicUsize = AtomicUsize::new(0);
static MOST: AtomicUsize = AtomicUsize::new(0);

// SAFETY: it is the system's, and only adds up the sizes.
unsafe impl GlobalAlloc for Counted {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        MOST.fetch_max(NOW.fetch_add(layout.size(), Relaxed) + layout.size(), Relaxed);
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, at: *mut u8, layout: Layout) {
        NOW.fetch_sub(layout.size(), Relaxed);
        unsafe { System.dealloc(at, layout) }
    }
}

#[global_allocator]
static COUNTED: Counted = Counted;

const MB: usize = 1 << 20;

/// What it finds, and how much more than before was held at once.
fn most(root: &Path, query: Query, tell: &mut dyn FnMut(&[Found])) -> (Vec<Found>, usize) {
    let (guard, before) = (Guard::new(&Places::default()), NOW.load(Relaxed));
    MOST.store(before, Relaxed);
    let mut all = Vec::new();
    search(&Query { root: root.into(), regex: true, ..query }, &guard, &|| false, &mut |some| {
        tell(&some);
        all.extend(some);
    })
    .unwrap();
    (all, MOST.load(Relaxed) - before)
}

#[test]
fn a_search_holds_no_more_than_an_undo_would_keep() {
    let dir = tempfile::tempdir().unwrap();
    let project = |name: &str, files: &mut dyn Iterator<Item = (String, String)>| {
        let root = dir.path().canonicalize().unwrap().join(name);
        fs::create_dir(&root).unwrap();
        files.for_each(|(name, text)| fs::write(root.join(name), text).unwrap());
        root
    };
    let asks = |text: &str, with: String| Query { text: text.into(), replace: Some(with), ..Default::default() };

    // what would be too large is not made to find that out: here 256 MB of 4
    let root = project("line", &mut [("a".to_owned(), "x".repeat(4 * MB))].into_iter());
    let (all, held) = most(&root, asks("(.+)", "$1".repeat(64)), &mut |_| ());
    assert_eq!((all[0].hits.len(), all[0].stays), (1, Some("it would be over 20 MB")));
    assert!(held < 32 * MB, "{} MB", held / MB);

    // one text that takes the place of a thousand is one: here 16 KB, not 16 MB
    let root = project("words", &mut [("a".to_owned(), "x\n".repeat(1000))].into_iter());
    let (all, held) = most(&root, asks("x", "y".repeat(16 << 10)), &mut |_| ());
    assert_eq!((all[0].hits.len(), all[0].stays), (1000, None));
    assert!(held < 8 * MB, "{} MB", held / MB);

    // whoever is told is slow: the threads wait, and do not find all of it meanwhile
    let slow = |root: &Path, query: Query| {
        let mut first = true;
        most(root, query, &mut |_| {
            while std::mem::take(&mut first) {
                let before = NOW.load(Relaxed);
                std::thread::sleep(Duration::from_millis(500));
                first = NOW.load(Relaxed) > before;
            }
        })
    };
    let line = "x".repeat(MB / 4);
    let root = project("many", &mut (0..600).map(|n| (format!("{n:03}"), line.clone())));
    let (all, held) = slow(&root, asks("(x+)", "$1$1".into()));
    let kept = all.iter().filter(|file| file.stays.is_none()).count();
    assert_eq!((all.len(), kept, all[kept].stays), (600, UNDO_MAX / (3 * MB / 4 + 100), Some("too much for one Undo")));
    assert!(all[kept..].iter().all(|file| file.stays.is_some()), "in their order: the first that fit, and none after them");
    assert!(held < 3 * UNDO_MAX, "{} MB", held / MB);

    // nor what is not even an edit: here some 400 MB of places that are as they would be
    let lines = "x\n".repeat(10_000);
    let root = project("same", &mut (0..300).map(|n| (format!("{n:03}"), if n < 32 { "x\n".to_owned() } else { lines.clone() })));
    let (all, held) = slow(&root, asks("x", "x".into()));
    assert_eq!((all.iter().map(|file| file.hits.len()).sum::<usize>(), all[0].hits[0].edit.is_none()), (10_000, true));
    assert!(held < 3 * UNDO_MAX, "{} MB", held / MB);
}
