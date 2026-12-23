//! Waking the UI when something arrived on a frame channel, so nothing polls for frames.
//!
//! The native side says only that something arrived, not for which tab: every ring is woken and
//! looks (one lock and a copy).

use std::future::poll_fn;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::task::{Poll, Waker};

#[derive(Default)]
struct State {
    arrived: bool,
    waker: Option<Waker>,
}

/// One ring's bell.
#[derive(Clone, Default)]
pub(crate) struct Wake(Arc<Mutex<State>>);

/// Bells rung at once.
const WAKERS: usize = 8;

static WAKES: Mutex<Vec<Weak<Mutex<State>>>> = Mutex::new(Vec::new());

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Wake {
    pub fn new() -> Self {
        let wake = Self::default();
        lock(&WAKES).push(Arc::downgrade(&wake.0));
        wake
    }

    /// The next wait is over at once: something may have arrived before this bell was hung.
    pub fn look(&self) {
        lock(&self.0).arrived = true;
    }

    /// Waits until something arrived since the last time. One waiter.
    pub async fn arrived(&self) {
        poll_fn(|cx| {
            let mut state = lock(&self.0);
            if std::mem::take(&mut state.arrived) {
                return Poll::Ready(());
            }
            state.waker = Some(cx.waker().clone());
            Poll::Pending
        })
        .await
    }
}

/// Rings every bell. Any thread; called by the native side with none of its locks held.
#[cfg_attr(target_os = "macos", unsafe(no_mangle))]
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
extern "C" fn dh_surfaces_wake() {
    // every frame of every tab comes here: the wakers go on the stack, a few at a time
    loop {
        let (mut wakers, mut n) = ([const { None::<Waker> }; WAKERS], 0);
        lock(&WAKES).retain(|state| {
            let Some(state) = state.upgrade() else { return false };
            let mut state = lock(&state);
            state.arrived = true;
            if n < WAKERS && state.waker.is_some() {
                wakers[n] = state.waker.take();
                n += 1;
            }
            true
        });
        // outside the locks: a waker runs the executor's code
        wakers.into_iter().flatten().for_each(Waker::wake);
        if n < WAKERS {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::pin::pin;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::task::{Context, Wake as _};
    use std::time::{Duration, Instant};

    struct Count(AtomicUsize);
    impl std::task::Wake for Count {
        fn wake(self: Arc<Self>) {
            self.0.fetch_add(1, Ordering::SeqCst);
        }
    }
    impl Count {
        /// Another test's ring may have taken a waker and be about to wake it.
        fn reaches(&self, n: usize) -> bool {
            let late = Instant::now() + Duration::from_secs(60);
            while self.0.load(Ordering::SeqCst) < n && Instant::now() < late {
                std::thread::yield_now();
            }
            self.0.load(Ordering::SeqCst) >= n
        }
    }

    // A ring between two waits is not lost, and rings nobody waited for are one arrival.
    #[test]
    fn an_arrival_is_never_lost_and_is_told_once() {
        let count = Arc::new(Count(AtomicUsize::new(0)));
        let waker = Waker::from(count.clone());
        let mut cx = Context::from_waker(&waker);
        let wake = Wake::new();
        dh_surfaces_wake();
        dh_surfaces_wake();
        assert!(pin!(wake.arrived()).poll(&mut cx).is_ready());
        let mut next = pin!(wake.arrived());
        let before = count.0.load(Ordering::SeqCst);
        // (the other tests of this process may ring too: at most a spurious look)
        if next.as_mut().poll(&mut cx).is_pending() {
            std::thread::spawn(|| dh_surfaces_wake()).join().unwrap();
            assert!(count.reaches(before + 1), "the waiter is woken");
            assert!(next.as_mut().poll(&mut cx).is_ready());
        }
        count.clone().wake();
    }

    // However many wait, one ring wakes them all, and bells that are gone are taken down.
    #[test]
    fn a_ring_wakes_everyone_and_forgets_the_dead() {
        let count = Arc::new(Count(AtomicUsize::new(0)));
        let waker = Waker::from(count.clone());
        let mut cx = Context::from_waker(&waker);
        let wakes: Vec<Wake> = (0..WAKERS * 2 + 3).map(|_| Wake::new()).collect();
        // (another test's ring may come between: then a wait is over at once, and starts again)
        for wake in &wakes {
            while pin!(wake.arrived()).poll(&mut cx).is_ready() {}
        }
        let first = Arc::downgrade(&wakes[0].0);
        dh_surfaces_wake();
        assert!(count.reaches(wakes.len()));
        assert!(wakes.iter().all(|w| lock(&w.0).arrived));
        drop(wakes);
        dh_surfaces_wake();
        assert!(!lock(&WAKES).iter().any(|w| w.ptr_eq(&first)));
    }
}
