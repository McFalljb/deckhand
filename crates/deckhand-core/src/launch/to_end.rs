//! Programs that are to end, until they are surely gone. The holder ends whatever it is told to let go of. But it can die before it
//! hears that. Its terminals hang up then, and whatever has none goes on in a group of its own, as nobody's child. So a worker ends
//! each of them: the very process that was written down when it began to run, if it is still there.
//!
//! **One of which its holder never said which process it is, is written down as well:** its tab closed in the first moment of its
//! start, say. Nobody can end that one, for nothing is ever ended by a guess. What becomes of it:
//!
//! | Its holder | |
//! |---|---|
//! | says which process it is | that one is ended |
//! | says that it never ran, or that it has ended | it is gone |
//! | says that it has no such child, or its list lacks it | it was let go of, and gets the time that the holder needs to end it |
//! | is away | its next list says it |
//! | is gone for good: there is another one | nobody will ever know, until the machine was started anew, or the user goes on without knowing |
//!
//! Not a service: it is meant to outlive its holder, and is found again by its lock.

use std::{collections::BTreeMap, time::Duration};

use deckhand_holder_wire::{ChildKey, Instance, Moment};
use deckhand_protocol::{command::desk::Done, error::Refusal};
use serde::{Deserialize, Serialize};

use super::{How, Launches, News, Owner, Sole, Start};
use crate::{
    engine::{
        Cx, Outcome, Step, Unasked,
        io::{Effect, Outside, Pool, ProcessId, Work},
        on,
    },
    model::Model,
    terminal::Fate,
};

/// The holder hangs a terminal up, and kills what is there 5 s later.
const HOLDER_NEEDS: Duration = Duration::from_secs(10);
/// It couldn't be ended, or there was no place for the work.
const AGAIN: Duration = Duration::from_secs(30);

/// (An older core writes and reads only the first.)
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Which {
    Is(ProcessId),
    /// Its holder hasn't said it, and may not even have it.
    NotSaid {
        holder: Instance,
        /// In which start of the machine: nothing outlives that.
        boot: String,
    },
}
/// How it stands with one of them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Ending {
    /// Somebody else is at it. Then a worker ends it, or it is gone if nobody said which process it is.
    Waits(Moment),
    /// A worker is at it, or it is in the queue for one. Only its end leads back to `Waits`.
    AtIt,
    /// Its holder will say what became of it.
    NotSaid,
    /// Its holder is gone. Nobody will ever say it.
    NobodyKnows,
}

/// This start isn't wanted any more, or its holder doesn't have it. `released`: that one was just told to let go of it.
pub(super) fn add(cx: &mut Cx<'_>, child: ChildKey, start: &Start, released: bool) {
    if !matches!(start.owner, Owner::Service(_)) {
        ends(cx, child, start, if released { HOLDER_NEEDS } else { Duration::ZERO });
    }
}
/// `so_long`: somebody else has this time to end it, if it is known which process it is.
pub(super) fn ends(cx: &mut Cx<'_>, child: ChildKey, start: &Start, so_long: Duration) {
    if start.is_from_before(cx.model) || cx.model.launch.endings.get(&child) == Some(&Ending::AtIt) {
        return;
    }
    let which = match start.how {
        How::Over(_) => return,
        How::Runs(program) => Which::Is(program),
        How::Sent | How::Starts => Which::NotSaid { holder: start.holder, boot: cx.model.engine.boot().into() },
    };
    let is_known = matches!(which, Which::Is(_));
    cx.model.launch.to_end.insert(child, which);
    if is_known { waits(cx, child, so_long) } else { stands(cx, child, Ending::NotSaid) }
}
fn stands(cx: &mut Cx<'_>, child: ChildKey, how: Ending) {
    cx.model.launch.endings.insert(child, how);
}
fn waits(cx: &mut Cx<'_>, child: ChildKey, so_long: Duration) {
    let until = cx.now().mono.after(so_long);
    stands(cx, child, Ending::Waits(until));
}
pub(super) fn gone(cx: &mut Cx<'_>, child: ChildKey) {
    let was_to_end = cx.model.launch.to_end.remove(&child).is_some();
    cx.model.launch.endings.remove(&child);
    if was_to_end {
        cx.tell(News::Gone(child));
    }
}
fn not_said(launches: &Launches) -> Vec<(ChildKey, Instance)> {
    launches.to_end.iter().filter_map(|(child, which)| if let Which::NotSaid { holder, .. } = which { Some((*child, *holder)) } else { None }).collect()
}

/// Its holder says how it stands with this child.
pub(super) fn said(cx: &mut Cx<'_>, child: ChildKey, fate: Fate) {
    let Some(Which::NotSaid { .. }) = cx.model.launch.to_end.get(&child) else { return };
    match fate {
        Fate::Starting => {}
        Fate::Failed { .. } => gone(cx, child),
        Fate::Ran(program) => {
            // (one that has an owner was only to end: nobody has told the holder to let go of it)
            let is_let_go = cx.model.launch.get(child).is_none();
            cx.model.launch.to_end.insert(child, Which::Is(program));
            waits(cx, child, if is_let_go { HOLDER_NEEDS } else { Duration::ZERO });
        }
    }
}
/// It has no such child. So it never had it, or has read that it is to let go of it.
pub(super) fn has_none(cx: &mut Cx<'_>, child: ChildKey) {
    if cx.model.launch.endings.get(&child) == Some(&Ending::NotSaid) {
        waits(cx, child, HOLDER_NEEDS);
    }
}
/// All that this holder has.
pub(super) fn listed(cx: &mut Cx<'_>, holder: Instance, children: &BTreeMap<ChildKey, Fate>) {
    for (child, its) in not_said(&cx.model.launch) {
        match children.get(&child) {
            _ if its != holder => stands(cx, child, Ending::NobodyKnows),
            Some(fate) => {
                stands(cx, child, Ending::NotSaid);
                said(cx, child, *fate);
                is_asked(cx, child);
            }
            None => waits(cx, child, HOLDER_NEEDS),
        }
    }
}
/// The holder was just told to let go of this child. If that is all that will ever be heard of it, it is told once more, and says
/// that it has no such child: then it has read the first.
pub(super) fn is_asked(cx: &mut Cx<'_>, child: ChildKey) {
    if cx.model.launch.endings.get(&child) == Some(&Ending::NotSaid) && cx.model.launch.get(child).is_none() {
        cx.release_child(Sole(()), child);
    }
}
/// (It can die while it ends them, and only its next list says that it didn't.)
pub(super) fn holder_gone(cx: &mut Cx<'_>) {
    for (child, _) in not_said(&cx.model.launch) {
        if matches!(cx.model.launch.endings.get(&child), Some(Ending::Waits(_))) {
            stands(cx, child, Ending::NotSaid);
        }
    }
}
/// (The holder may be at any of them, and nobody knows since when.)
pub(super) fn start(cx: &mut Cx<'_>) {
    let all: Vec<_> = cx.model.launch.to_end.iter().map(|(child, which)| (*child, which.clone())).collect();
    for (child, which) in all {
        match which {
            Which::Is(_) => waits(cx, child, HOLDER_NEEDS),
            Which::NotSaid { boot, .. } if boot != cx.model.engine.boot() => gone(cx, child),
            Which::NotSaid { .. } => stands(cx, child, Ending::NotSaid),
        }
    }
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
        let Which::Is(program) = *cx.model.launch.to_end.get(&child).expect("see `check`") else {
            gone(cx, child);
            continue;
        };
        match cx.begin(on::work(End(program)), Ended(child)) {
            Ok(()) => stands(cx, child, Ending::AtIt),
            Err(_) => waits(cx, child, AGAIN),
        }
    }
}
pub(super) fn check(model: &Model) {
    let Launches { to_end, endings, .. } = &model.launch;
    assert!(to_end.iter().map(|it| it.0).eq(endings.iter().map(|it| it.0)), "something is to be ended, and nobody knows how it stands with that");
    let linked = model.terminal.holder();
    for ((child, which), (_, ending)) in to_end.iter().zip(endings.iter()) {
        let is_so = match (which, ending) {
            (Which::Is(_), ending) => matches!(ending, Ending::Waits(_) | Ending::AtIt),
            (Which::NotSaid { holder, .. }, Ending::Waits(_)) => linked == Some(*holder),
            (Which::NotSaid { holder, .. }, Ending::NotSaid) => linked.is_none_or(|linked| linked == *holder),
            (Which::NotSaid { holder, .. }, Ending::NobodyKnows) => linked != Some(*holder),
            (Which::NotSaid { .. }, Ending::AtIt) => false,
        };
        assert!(is_so, "{child:?} is {which:?}, and it is {ending:?}");
    }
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
        match came {
            Ok(()) => gone(cx, self.0),
            // (its holder can have said meanwhile that it has ended)
            Err(_) if cx.model.launch.to_end.get(&self.0).is_none() => {}
            Err(_) => waits(cx, self.0, AGAIN),
        }
        Ok(Done {}.into())
    }
}
impl Unasked for Ended {
    fn still(&self, _: &Cx<'_>) -> bool {
        true
    }
}
