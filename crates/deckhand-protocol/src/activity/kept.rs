//! What of an agent outlives the core that kept it.

use serde::{Deserialize, Serialize};

use super::{Activity, Ask, At, Failed, Model, Newest, Now, Parked, Run, Turn, Who, tasks::Tasks};
use crate::{
    agent::TurnEnd,
    caller::Caller,
    id::ConversationId,
    text::{HostPath, Line},
};

/// Who an agent is, and what nobody would say again: that a turn runs or was asked for, its open dialogs, which of its tasks run, a
/// result, a spent quota. And of what is newer than the slowest hook, when it was said: so what comes late finds its place with
/// the next core as it would have with this one.
///
/// **Never what it does:** after a restart it is `Unknown` until somebody reports. It changes with the beginning and the end of a
/// turn, a task or a dialog, and not with what happens in one.
///
/// Its fields only grow: an older core can have written it, and a newer one may have to be read by an older.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Kept {
    who: Who,
    run: Run,
    #[serde(default)]
    since: u64,
    #[serde(default)]
    runs_since: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    conversation: Option<ConversationId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    talks: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    starts: Option<u64>,
    /// (This and the model without when they were said: some harnesses say them with each line they draw, and nothing of that
    /// is stored.)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    folder: Option<HostPath>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    model: Option<Model>,
    #[serde(default)]
    turn: Turn,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    prompted: Option<At>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    last: Option<(TurnEnd, Option<Line>)>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    dialogs: Vec<Ask>,
    #[serde(default)]
    quota: Newest<Option<Parked>>,
    #[serde(default)]
    room: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    result: Option<u64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    warnings: Vec<Line>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    stopped: Option<Caller>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    never_ran: Option<Failed>,
    #[serde(default)]
    tasks: Tasks,
}

impl Activity {
    /// To be stored beside what else is known of the agent, whenever it is another one than before.
    pub fn kept(&self) -> Kept {
        Kept {
            who: self.who.clone(),
            run: self.run,
            since: self.since,
            runs_since: self.runs_since,
            conversation: self.conversation.clone(),
            talks: self.talks,
            starts: self.starts,
            folder: self.folder.is.clone(),
            model: self.model.is.clone(),
            turn: self.turn.clone(),
            prompted: self.prompted,
            last: self.last.clone(),
            // (what Deckhand itself asks ends with the core that asked)
            dialogs: self.asks.iter().filter(|ask| ask.dialog.is_some()).cloned().collect(),
            quota: self.quota.clone(),
            room: self.room,
            result: self.result,
            warnings: self.warnings.clone(),
            stopped: self.stopped.clone(),
            never_ran: self.never_ran.clone(),
            tasks: self.tasks.kept(self.clock, if let Run::Over(_, at) = self.run { Some(at.clock) } else { None }),
        }
    }

    /// The same agent, for the next core. If its program ran, nothing is claimed of it until its integration has said how
    /// everything is (`Fact::Now`), or until its first hook. What it had started is still there.
    ///
    /// Whether its program still runs, this can't know: whoever does reports its end.
    pub fn again(kept: Kept, now: Now) -> Self {
        // (That clock begins anew with the machine. What is reported from now on is newer than all of this.)
        let clock = now.clock.get();
        let run = if let Run::Over(exit, at) = kept.run { Run::Over(exit, at.no_later_than(clock)) } else { kept.run };
        let no_later = |at: u64| at.min(clock);
        let mut again = Self {
            run,
            clock,
            since: no_later(kept.since),
            runs_since: no_later(kept.runs_since),
            conversation: kept.conversation,
            talks: kept.talks.map(no_later),
            starts: kept.starts.map(no_later),
            folder: Newest { is: kept.folder, at: 0 },
            silent: (run == Run::Now).then_some(now.wall),
            turn: Turn { runs: kept.turn.runs.no_later_than(clock), began: kept.turn.began.map(no_later), ended: kept.turn.ended.map(no_later) },
            prompted: kept.prompted.map(|at| at.no_later_than(clock)),
            last: kept.last,
            asks: kept.dialogs.into_iter().map(|ask| Ask { said: no_later(ask.said), ..ask }).collect(),
            quota: kept.quota.no_later_than(clock),
            model: Newest { is: kept.model, at: 0 },
            room: no_later(kept.room),
            result: kept.result.map(no_later),
            warnings: kept.warnings,
            stopped: kept.stopped,
            never_ran: kept.never_ran,
            tasks: kept.tasks.again(At { clock, wall: now.wall, hook: false }),
            ..Self::of(kept.who)
        };
        if let Run::Over(_, at) = run {
            again.tasks.lose(at);
        }
        debug_assert_eq!(again.check(), Ok(()));
        again
    }
}
impl<T> Newest<T> {
    fn no_later_than(self, clock: u64) -> Self {
        Self { at: self.at.min(clock), ..self }
    }
}
