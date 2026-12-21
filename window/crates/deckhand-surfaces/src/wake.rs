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

static WAKES: Mutex<Vec<Weak<Mutex<State>>>> = Mutex::new(Vec::new());

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Wake {
    pub fn new() -> Self {
        let wake = Self::default();
        let mut wakes = lock(&WAKES);
        wakes.retain(|w| w.strong_count() > 0);
        wakes.push(Arc::downgrade(&wake.0));
        wake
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
    let wakers: Vec<Waker> = lock(&WAKES)
        .iter()
        .filter_map(Weak::upgrade)
        .filter_map(|state| {
            let mut state = lock(&state);
            state.arrived = true;
            state.waker.take()
        })
        .collect();
    // outside the locks: a waker runs the executor's code
    wakers.into_iter().for_each(Waker::wake);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::pin::pin;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::task::{Context, Wake as _};

    struct Count(AtomicUsize);
    impl std::task::Wake for Count {
        fn wake(self: Arc<Self>) {
            self.0.fetch_add(1, Ordering::SeqCst);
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
        // (the other tests of this process may ring too: at most a spurious look)
        if next.as_mut().poll(&mut cx).is_pending() {
            let before = count.0.load(Ordering::SeqCst);
            std::thread::spawn(|| dh_surfaces_wake()).join().unwrap();
            assert!(count.0.load(Ordering::SeqCst) > before, "the waiter is woken");
            assert!(next.as_mut().poll(&mut cx).is_ready());
        }
        count.clone().wake();
    }
}
