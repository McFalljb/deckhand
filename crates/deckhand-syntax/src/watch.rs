//! Asks the caller again and again whether to go on, and remembers a no.

use std::cell::Cell;
use std::ops::ControlFlow;
use std::sync::atomic::Ordering;

use crate::{Limits, Refused};

pub(crate) struct Watch<'a> {
    limits: &'a Limits<'a>,
    /// Work done since the caller was asked, in bytes read or written.
    work: Cell<usize>,
    stopped: Cell<Option<Refused>>,
    /// Embedded code is being read, and its own time counts too.
    embedded: Cell<bool>,
}

impl<'a> Watch<'a> {
    /// Well under a millisecond of the simple loops that count their work.
    pub(crate) const WORK_BETWEEN_CHECKS: usize = 1 << 16;

    pub(crate) fn new(limits: &'a Limits<'a>) -> Self {
        Self { limits, work: Cell::new(0), stopped: Cell::new(None), embedded: Cell::new(false) }
    }

    pub(crate) fn check(&self) -> Result<(), Refused> {
        self.stopped()?;
        let out_of_time = (self.limits.out_of_time)(); // first, so that a wish to cancel that comes meanwhile is seen
        if self.limits.cancelled.load(Ordering::Relaxed) {
            self.stopped.set(Some(Refused::Cancelled));
        } else if out_of_time {
            self.stopped.set(Some(Refused::OutOfTime));
        } else if self.embedded.get() && (self.limits.embedded_out_of_time)() {
            self.embedded.set(false);
            self.stopped.set(Some(Refused::OutOfTime));
        }
        self.stopped()
    }

    /// Does `work` on embedded code. `false`: there was no time left for it or it nests too deep, and only it ends.
    pub(crate) fn embedded(&self, work: impl FnOnce() -> Result<(), Refused>) -> Result<bool, Refused> {
        self.embedded.set(true);
        let done = self.check().and_then(|()| work());
        let in_time = self.embedded.replace(false);
        match done {
            Err(Refused::TooDeep) => Ok(false),
            Err(_) if !in_time => {
                self.stopped.set(None);
                Ok(false)
            }
            done => done.map(|()| true),
        }
    }

    pub(crate) fn may_embed(&self, bytes: usize) -> bool {
        bytes <= self.limits.embedded_bytes
    }

    pub(crate) fn work(&self, bytes: usize) -> Result<(), Refused> {
        let work = self.work.get() + bytes;
        if work < Self::WORK_BETWEEN_CHECKS {
            self.work.set(work);
            return Ok(());
        }
        self.work.set(0);
        self.check()
    }

    /// For Tree-sitter's callbacks. It says only that it ended, not why: ask [`Watch::stopped`] afterwards.
    pub(crate) fn go_on(&self) -> ControlFlow<()> {
        if self.check().is_ok() { ControlFlow::Continue(()) } else { ControlFlow::Break(()) }
    }

    pub(crate) fn stopped(&self) -> Result<(), Refused> {
        self.stopped.get().map_or(Ok(()), Err)
    }
}
