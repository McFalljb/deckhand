//! The watch over the core: whether one that is gone is started again, when, and when no more. It knows no link and
//! starts nothing itself.

use deckhand_holder_wire::Moment;
use deckhand_holder_wire::record::Supervision;
use deckhand_holder_wire::state;

use crate::habits::{FAILURES_MAX, HEALTHY, Waits};

#[derive(Debug)]
pub(crate) struct Watch {
    /// What the next holder has to know of it.
    known: state::Watch,
    /// Since when a core is attached.
    attached: Option<Moment>,
    /// A holder that took over from a failed upgrade watches nothing: it can't check a program before it starts it.
    off: bool,
    waits: Waits,
}

impl Watch {
    pub fn new(known: state::Watch, waits: Waits) -> Self {
        Self { known, attached: None, off: false, waits }
    }
    pub fn off(waits: Waits) -> Self {
        Self { known: state::Watch { gave_up: true, ..Default::default() }, attached: None, off: true, waits }
    }

    pub fn is_attached(&self) -> bool {
        self.attached.is_some()
    }
    /// The attached core says which program it is, or is about to become. What another one did counts no more: somebody may have
    /// chosen this one because of it.
    pub fn names(&mut self, program: &str) {
        if !self.off && self.known.program != program {
            (self.known.program, self.known.failures, self.known.gave_up) = (program.to_owned(), 0, false);
        }
    }
    pub fn attached(&mut self, now: Moment) {
        self.attached = Some(now);
        (self.known.start_at, self.known.awaited_since) = (None, None);
    }
    /// A newer core took its place, so somebody has started one already.
    pub fn replaced(&mut self, now: Moment) {
        self.count_again_if_healthy(now);
        self.attached = None;
    }
    /// It went without a word.
    pub fn crashed(&mut self, now: Moment) {
        self.replaced(now);
        if !self.known.program.is_empty() {
            self.failed(now);
        }
    }
    /// It said goodbye. `successor`: another one is to come, and if it doesn't, that is a crash.
    pub fn said_goodbye(&mut self, successor: bool, now: Moment) {
        self.replaced(now);
        if !successor {
            self.known.program.clear();
        } else if !self.known.program.is_empty() {
            self.known.awaited_since = Some(now);
        }
    }
    /// A window asks for the core before this one. Whatever failed before no longer counts. `false`: nothing is started.
    pub fn use_previous(&mut self, now: Moment) -> bool {
        let starts = !self.off && self.attached.is_none();
        if starts {
            (self.known.failures, self.known.gave_up) = (0, false);
            (self.known.start_at, self.known.awaited_since) = (Some(now), None);
        }
        starts
    }

    fn count_again_if_healthy(&mut self, now: Moment) {
        if self.attached.is_some_and(|since| now.since(since) >= HEALTHY) && !self.off {
            (self.known.failures, self.known.gave_up) = (0, false);
        }
    }
    fn failed(&mut self, now: Moment) {
        self.known.failures = self.known.failures.saturating_add(1);
        self.known.gave_up |= self.known.failures >= FAILURES_MAX;
        self.known.start_at = (!self.known.gave_up).then(|| now.after(self.waits.again * (1 << (self.known.failures - 1))));
    }

    /// Whether one that was awaited has just failed to come.
    pub fn missed(&mut self, now: Moment) -> bool {
        let missed = self.known.awaited_since.is_some_and(|since| since.after(self.waits.core) <= now);
        if missed {
            self.known.awaited_since = None;
            self.failed(now);
        }
        missed
    }
    /// The program that has to be started now. From here on it is awaited.
    pub fn starts(&mut self, now: Moment) -> Option<String> {
        self.known.start_at.filter(|at| *at <= now)?;
        (self.known.start_at, self.known.awaited_since) = (None, Some(now));
        Some(self.known.program.clone())
    }
    pub fn could_not_start(&mut self, now: Moment) {
        self.known.awaited_since = None;
        self.failed(now);
    }

    /// A core is to come, or to be started.
    pub fn awaits(&self) -> bool {
        self.next_deadline().is_some()
    }
    pub fn next_deadline(&self) -> Option<Moment> {
        self.known.start_at.or(self.known.awaited_since.map(|since| since.after(self.waits.core)))
    }

    pub fn record(&mut self, now: Moment, previous: bool) -> Supervision {
        self.count_again_if_healthy(now);
        Supervision { attached: self.attached.is_some(), failures: self.known.failures, gave_up: self.known.gave_up, previous }
    }
    /// For the next holder, which awaits the core that asked for it.
    pub fn for_the_next(&self, now: Moment) -> state::Watch {
        let mut next = Self { known: self.known.clone(), ..*self };
        next.said_goodbye(true, now);
        next.known
    }

    pub fn check(&self) {
        let state::Watch { program: _, failures, gave_up, start_at, awaited_since } = &self.known;
        assert!(start_at.is_none() || awaited_since.is_none(), "one core at a time");
        assert!(self.attached.is_none() || (start_at.is_none() && awaited_since.is_none()), "none is started beside one that is attached");
        assert!(!gave_up || start_at.is_none(), "it has given up");
        assert!(*gave_up || *failures < FAILURES_MAX);
        assert!(!self.off || !self.awaits());
    }
}
