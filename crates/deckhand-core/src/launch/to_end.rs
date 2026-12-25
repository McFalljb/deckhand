//! Programs that nobody wants any more, until they are surely gone. The holder ends whatever it is told to let go of. But it can
//! die before it hears that. Its terminals hang up then, and whatever has none goes on in a group of its own, as nobody's
//! child. So a worker ends each of them: the very process that was written down when it began to run, if it is still there.
//!
//! Not a service: it is meant to outlive its holder, and is found again by its lock. And one of which no holder ever said that it
//! runs can't be ended: nobody knows which process it is.

use std::time::Duration;

use deckhand_holder_wire::{ChildKey, Moment};
use deckhand_protocol::{command::desk::Done, error::Refusal};

use super::{How, Launches, Owner, Start};
use crate::{
    engine::{
        Cx, Outcome, Step, Unasked,
        io::{Effect, Outside, Pool, ProcessId, Work},
        on,
    },
    model::Model,
};

/// The holder hangs a terminal up, and kills what is there 5 s later.
const HOLDER_NEEDS: Duration = Duration::from_secs(10);
/// It couldn't be ended, or there was no place for the work.
const AGAIN: Duration = Duration::from_secs(30);

/// How it stands with one of them. Only the end of its work, whichever that is, leads from the second back to the first.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Ending {
    Waits(Moment),
    /// A worker is at it, or it is in the queue for one.
    AtIt,
}

/// This start isn't wanted any more. `by_holder`: it was told to end it.
pub(super) fn add(cx: &mut Cx<'_>, child: ChildKey, start: &Start, by_holder: bool) {
    let (How::Runs(program), false) = (start.how, matches!(start.owner, Owner::Service(_))) else { return };
    cx.model.launch.to_end.insert(child, program);
    waits(cx, child, if by_holder { HOLDER_NEEDS } else { Duration::ZERO });
}
fn waits(cx: &mut Cx<'_>, child: ChildKey, so_long: Duration) {
    let until = cx.now().mono.after(so_long);
    cx.model.launch.endings.insert(child, Ending::Waits(until));
}
/// (The holder may be at any of them, and nobody knows since when.)
pub(super) fn start(cx: &mut Cx<'_>) {
    let all: Vec<_> = cx.model.launch.to_end.iter().map(|(child, _)| *child).collect();
    all.into_iter().for_each(|child| waits(cx, child, HOLDER_NEEDS));
}
fn waiting(launches: &Launches) -> impl Iterator<Item = (ChildKey, Moment)> {
    launches.endings.iter().filter_map(|(child, ending)| if let Ending::Waits(until) = ending { Some((*child, *until)) } else { None })
}
pub(super) fn next(launches: &Launches) -> Option<Moment> {
    waiting(launches).map(|(_, until)| until).min()
}
pub(super) fn due(cx: &mut Cx<'_>) {
    let now = cx.now().mono;
    let due: Vec<_> = waiting(&cx.model.launch).filter(|(_, until)| *until <= now).map(|(child, _)| child).collect();
    for child in due {
        let program = *cx.model.launch.to_end.get(&child).expect("see `check`");
        match cx.begin(on::work(End(program)), Ended(child)) {
            Ok(()) => drop(cx.model.launch.endings.insert(child, Ending::AtIt)),
            Err(_) => waits(cx, child, AGAIN),
        }
    }
}
pub(super) fn check(model: &Model) {
    let Launches { to_end, endings, .. } = &model.launch;
    assert!(to_end.iter().map(|it| it.0).eq(endings.iter().map(|it| it.0)), "something is to be ended, and nobody knows how it stands with that");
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
        if came.is_ok() {
            cx.model.launch.to_end.remove(&self.0);
            cx.model.launch.endings.remove(&self.0);
        } else {
            waits(cx, self.0, AGAIN);
        }
        Ok(Done {}.into())
    }
}
impl Unasked for Ended {
    fn still(&self, _: &Cx<'_>) -> bool {
        true
    }
}
