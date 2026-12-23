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
}

/// Well under a millisecond of the simple loops that count their work.
const WORK_BETWEEN_CHECKS: usize = 1 << 16;

impl<'a> Watch<'a> {
    pub(crate) fn new(limits: &'a Limits<'a>) -> Self {
        Self { limits, work: Cell::new(0), stopped: Cell::new(None) }
    }

    pub(crate) fn check(&self) -> Result<(), Refused> {
        self.stopped()?;
        if self.limits.cancelled.load(Ordering::Relaxed) {
            self.stopped.set(Some(Refused::Cancelled));
        } else if (self.limits.out_of_time)() {
            self.stopped.set(Some(Refused::OutOfTime));
        }
        self.stopped()
    }

    pub(crate) fn work(&self, bytes: usize) -> Result<(), Refused> {
        let work = self.work.get() + bytes;
        if work < WORK_BETWEEN_CHECKS {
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
