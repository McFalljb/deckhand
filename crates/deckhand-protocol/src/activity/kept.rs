//! What of an agent the next core finds, and what it makes of that.

use super::{Activity, At, Kept, Now, Run, may_still_come};

impl Activity {
    /// The same agent, for the next core. If its program ran, nothing is claimed of it until its integration has said how
    /// everything is (`Fact::Now`), or until its first hook. What it had started is still there. What can't be is left out, whoever
    /// wrote it.
    ///
    /// Whether its program still runs, this can't know: whoever does reports its end.
    pub fn again(kept: Kept, now: Now) -> Self {
        let at = At { clock: now.clock.get(), wall: now.wall, hook: false };
        let mut again = Self { clock: at.clock, silent: (kept.run == Run::Now).then_some(at.wall), ..Self::of(kept.who.clone()) };
        again.kept = kept;
        again.kept.fits(at);
        again.kept.tasks.go_on(at);
        if matches!(again.kept.run, Run::Over(_)) {
            again.kept.tasks.lose(at);
        }
        if again.check().is_err() {
            again.kept.dialogs.clear();
        }
        debug_assert_eq!(again.check(), Ok(()));
        again
    }
}
impl Kept {
    /// What there still is of it at that moment: after each report, and at the start.
    pub(super) fn fits(&mut self, now: At) {
        if self.moments().into_iter().any(|at| *at > now.clock) {
            // (that clock began anew with the machine: no hook from before that comes any more)
            self.tasks.no_hook_comes();
            self.moments().into_iter().for_each(|at| *at = 0);
        }
        self.dialogs.retain(|dialog| dialog.open.is_some() || may_still_come(dialog.said, now.clock));
        self.tasks.fits(now);
    }
    fn moments(&mut self) -> Vec<&mut u64> {
        let own = [&mut self.turn.at, &mut self.quota.at].into_iter().chain(&mut self.stretch.first).chain(&mut self.result);
        let own = own.chain(self.prompted.iter_mut().map(|at| &mut at.clock)).chain(self.dialogs.iter_mut().map(|dialog| &mut dialog.said));
        own.chain(self.tasks.moments()).collect()
    }
}
