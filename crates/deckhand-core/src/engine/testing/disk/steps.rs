//! What happens in the middle of an act: somebody else does something, its job is cancelled, or the core is killed. For the
//! made-up disk and for this machine's.

use std::{
    any::Any,
    cell::RefCell,
    panic::{AssertUnwindSafe, catch_unwind, resume_unwind},
    rc::Rc,
};

use deckhand_files::acts::Gate;

/// Counts how often an act asks whether it may go on, which it does right before each change.
#[derive(Clone, Default)]
pub struct Steps(Rc<RefCell<Counted>>);
#[derive(Default)]
struct Counted {
    /// Of the act that is done now.
    done: Option<usize>,
    /// How many more there may be, in whichever act.
    lives: Option<usize>,
    waiting: Vec<(usize, Meanwhile)>,
    /// The same, before so many more changes in whichever act.
    in_all: Option<(usize, Box<dyn FnOnce()>)>,
    is_cancelled: bool,
}
enum Meanwhile {
    Does(Box<dyn FnOnce()>),
    Stops,
    Dies,
}
/// The core was killed: [`until_killed`].
struct Killed;

impl Steps {
    /// Somebody else does this right before change number `after` (0 is the first) of the next act that comes that far.
    pub fn meanwhile(&self, after: usize, does: impl FnOnce() + 'static) {
        self.0.borrow_mut().waiting.push((after, Meanwhile::Does(Box::new(does))));
    }
    /// Somebody else does this after so many more changes, in whichever act.
    pub fn meanwhile_in_all(&self, after: usize, does: impl FnOnce() + 'static) {
        self.0.borrow_mut().in_all = Some((after, Box::new(does)));
    }
    /// Its job is cancelled then.
    pub fn stops(&self, after: usize) {
        self.0.borrow_mut().waiting.push((after, Meanwhile::Stops));
    }
    /// The core is killed then: nothing of the act is done after that, and nobody hears of it. `Desk::works` then ends the core as
    /// `Ends::Killed` does. Without a `Desk`: [`until_killed`].
    pub fn dies(&self, after: usize) {
        self.0.borrow_mut().waiting.push((after, Meanwhile::Dies));
    }
    /// The core is killed after so many more changes, in whichever act.
    pub fn dies_in_all(&self, after: usize) {
        self.0.borrow_mut().lives = Some(after);
    }
    /// What waits doesn't happen.
    pub fn forget(&self) {
        *self.0.borrow_mut() = Counted::default();
    }
    /// Whether all that was to happen has happened. What waits still comes in a later act.
    pub fn all_happened(&self) -> bool {
        let counted = self.0.borrow();
        counted.waiting.is_empty() && counted.in_all.is_none()
    }
    pub(in crate::engine) fn is_cancelled(&self, is_cancelled: bool) {
        self.0.borrow_mut().is_cancelled = is_cancelled;
    }
    pub(super) fn kill(&self) -> ! {
        {
            let counted = &mut *self.0.borrow_mut();
            (counted.done, counted.lives) = (None, None);
        }
        resume_unwind(Box::new(Killed))
    }
}
impl Gate for Steps {
    fn through(&self, act: &mut dyn FnMut()) -> bool {
        self.0.borrow_mut().done = Some(0);
        act();
        self.0.borrow_mut().done = None;
        true
    }
    fn goes_on(&self) -> bool {
        let now: Vec<_> = {
            let counted = &mut *self.0.borrow_mut();
            let Some(done) = &mut counted.done else { return !counted.is_cancelled };
            *done += 1;
            let is_over = counted.lives.as_mut().is_some_and(|lives| lives.checked_sub(1).map(|less| *lives = less).is_none());
            let in_all = counted.in_all.take_if(|(after, _)| after.checked_sub(1).map(|less| *after = less).is_none()).map(|(_, does)| (0, Meanwhile::Does(does)));
            counted.waiting.extract_if(.., |(after, _)| *after + 1 == *done).chain(in_all).chain(is_over.then_some((0, Meanwhile::Dies))).collect()
        };
        for (_, what) in now {
            match what {
                Meanwhile::Does(does) => does(),
                Meanwhile::Stops => self.is_cancelled(true),
                Meanwhile::Dies => self.kill(),
            }
        }
        !self.is_stopped()
    }
    fn is_stopped(&self) -> bool {
        self.0.borrow().is_cancelled
    }
}
/// `None`: the core was killed in the middle ([`Steps::dies`]).
pub fn until_killed<T>(does: impl FnOnce() -> T) -> Option<T> {
    match catch_unwind(AssertUnwindSafe(does)) {
        Err(why) if <dyn Any>::is::<Killed>(&*why) => None,
        Err(why) => resume_unwind(why),
        Ok(done) => Some(done),
    }
}
