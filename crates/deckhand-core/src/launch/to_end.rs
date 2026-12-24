//! Programs that nobody wants any more, until they are surely gone. The holder ends whatever it is told to let go of. But it can
//! die before it hears that. Its terminals hang up then, and whatever has none goes on in a group of its own, as nobody's
//! child. So the core looks itself what became of each. It wrote down which process that is when it began to run, and only that
//! very one is ended.
//!
//! Not a service: it is meant to outlive its holder, and is found again by its lock. And one of which no holder ever said that it
//! runs can't be ended: nobody knows which process it is.

use std::time::Duration;

use deckhand_holder_wire::{ChildKey, Moment};
use deckhand_protocol::{command::desk::Done, error::Refusal};

use super::{How, Launches, Owner, Start};
use crate::engine::{
    Cx, Now, Outcome, Step, Unasked,
    io::{Effect, Outside, Pool, ProcessId, Work},
    on,
};

/// The holder hangs a terminal up, and kills what is there 5 s later.
const HOLDER_NEEDS: Duration = Duration::from_secs(10);
/// It couldn't be ended, or there was no place for the work.
const AGAIN: Duration = Duration::from_secs(30);

/// This start isn't wanted any more. `by_holder`: it was told to end it.
pub(super) fn add(cx: &mut Cx<'_>, child: ChildKey, start: &Start, by_holder: bool) {
    let (How::Runs(program), false) = (start.how, matches!(start.owner, Owner::Service(_))) else { return };
    let from = if by_holder { cx.now().mono.after(HOLDER_NEEDS) } else { cx.now().mono };
    cx.model.launch.to_end.insert(child, program);
    cx.model.launch.looked_at.insert(child, from);
}
fn is_due(launches: &Launches, child: ChildKey, now: Now) -> Moment {
    launches.looked_at.get(&child).copied().unwrap_or(now.mono)
}
pub(super) fn next(launches: &Launches, now: Now) -> Option<Moment> {
    launches.to_end.iter().map(|(child, _)| is_due(launches, *child, now)).min()
}
pub(super) fn due(cx: &mut Cx<'_>) {
    let now = cx.now();
    let due: Vec<_> = cx.model.launch.to_end.iter().filter(|(child, _)| is_due(&cx.model.launch, **child, now) <= now.mono).map(|(child, program)| (*child, *program)).collect();
    for (child, program) in due {
        if cx.runs(program) {
            cx.model.launch.looked_at.insert(child, now.mono.after(AGAIN));
            let _ = cx.begin(on::work(End(program)), Ended(child));
        } else {
            is_gone(cx, child);
        }
    }
}
fn is_gone(cx: &mut Cx<'_>, child: ChildKey) {
    cx.model.launch.to_end.remove(&child);
    cx.model.launch.looked_at.remove(&child);
}

/// `Outside::end`, for a worker.
#[derive(Debug, PartialEq)]
struct End(ProcessId);
impl Work for End {
    type Made = ();
    const POOL: Pool = Pool::Programs;
    /// (Whoever is gone isn't ended twice.)
    const EFFECT: Effect = Effect::Writes;
    const AT_MOST: Duration = Duration::from_secs(20);
    fn work(self, outside: &mut dyn Outside) -> Result<(), Refusal> {
        outside.end(self.0)
    }
}
#[derive(Debug, Clone, PartialEq)]
struct Ended(ChildKey);
impl Step for Ended {
    type Came = ();
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<(), Refusal>) -> Outcome<Done> {
        came?;
        is_gone(cx, self.0);
        Ok(Done {}.into())
    }
}
impl Unasked for Ended {
    fn still(&self, cx: &Cx<'_>) -> bool {
        cx.model.launch.to_end.get(&self.0).is_some()
    }
}
