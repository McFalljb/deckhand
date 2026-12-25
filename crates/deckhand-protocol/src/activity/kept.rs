//! What of an agent outlives the core that kept it.

use serde::{Deserialize, Serialize};

use super::{
    Activity, Newest, Now, Parked, Run, Who,
    tasks::{KeptTask, Tasks},
};
use crate::{
    activity::{At, Failed},
    agent::TurnEnd,
    caller::Caller,
    text::Line,
};

/// Who an agent is, and what nobody would say again: that a turn runs or was asked for, which of its tasks run, a result, a
/// spent quota. **Never what it does:** after a restart it is `Unknown` until somebody reports. It changes with the beginning
/// and the end of a turn or a task, and not with what happens in one.
///
/// Its fields only grow: an older core can have written it, and a newer one may have to be read by an older.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Kept {
    who: Who,
    run: Run,
    #[serde(default)]
    turn: Newest<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    prompted: Option<At>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    last: Option<(TurnEnd, Option<Line>)>,
    #[serde(default)]
    quota: Newest<Option<Parked>>,
    /// (without when it was said: some harnesses say it with each line they draw, and nothing of that is stored)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    model: Option<Line>,
    #[serde(default)]
    room: u64,
    #[serde(default)]
    result: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    warnings: Vec<Line>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    stopped: Option<Caller>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    never_ran: Option<Failed>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    tasks: Vec<KeptTask>,
}

impl Activity {
    /// To be stored beside what else is known of the agent, whenever it is another one than before.
    pub fn kept(&self) -> Kept {
        Kept {
            who: self.who.clone(),
            run: self.run,
            turn: self.turn.clone(),
            prompted: self.prompted,
            last: self.last.clone(),
            quota: self.quota.clone(),
            model: self.model.is.clone(),
            room: self.room,
            result: self.result,
            // (of what it lost only this is left: its tasks went with it)
            warnings: self.warnings.iter().cloned().chain(self.lost()).collect(),
            stopped: self.stopped.clone(),
            never_ran: self.never_ran.clone(),
            tasks: self.tasks.kept(),
        }
    }

    /// The same agent, for the next core. If its program ran, nothing is claimed of it until its integration has said how
    /// everything is (`Fact::Now`), or until its first hook. What it had started is still there.
    ///
    /// Whether its program still runs, this can't know: whoever does reports its end.
    pub fn again(kept: Kept, now: Now) -> Self {
        // (That clock begins anew with the machine. What is reported from now on is newer than all of this.)
        let clock = now.clock.get();
        let at = At { clock, wall: now.wall, hook: false };
        let no_later = |at: At| At { clock: at.clock.min(clock), ..at };
        let run = if let Run::Over(exit, at) = kept.run { Run::Over(exit, no_later(at)) } else { kept.run };
        let mut again = Self {
            who: kept.who,
            run,
            clock: 0,
            silent: (run == Run::Now).then_some(now.wall),
            turn: kept.turn.no_later_than(clock),
            prompted: kept.prompted.map(no_later),
            last: kept.last,
            asks: vec![],
            quota: kept.quota.no_later_than(clock),
            model: Newest { is: kept.model, at: 0 },
            room: kept.room.min(clock),
            result: kept.result,
            warnings: kept.warnings,
            stopped: kept.stopped,
            never_ran: kept.never_ran,
            tasks: Tasks::again(if matches!(run, Run::Over(..)) { vec![] } else { kept.tasks }, at),
        };
        again.clock = again.turn.at.max(again.quota.at).max(again.room);
        debug_assert_eq!(again.check(), Ok(()));
        again
    }
}
impl<T> Newest<T> {
    fn no_later_than(self, clock: u64) -> Self {
        Self { at: self.at.min(clock), ..self }
    }
}
