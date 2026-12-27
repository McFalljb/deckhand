//! Programs that are to end, until they are surely gone. The holder ends whatever it is told to let go of. But it can die before it
//! hears that. Its terminals hang up then, and whatever has none goes on in a group of its own, as nobody's child. So a worker ends
//! each of them: the very process that was written down when it began to run, if it is still there. **After the machine's next start
//! its number is somebody else's,** and there is nothing left to end.
//!
//! **One of which its holder never said which process it is, is written down as well:** its tab closed in the first moment of its
//! start, say. Nobody can end that one, for nothing is ever ended by a guess. What becomes of it:
//!
//! | Its holder | |
//! |---|---|
//! | says which process it is | that one is ended |
//! | says that it never ran, or that it has ended | it is gone |
//! | says that it has no such child, or its list lacks it | it was let go of, and may still be at its end. The holder gets the time that it needs for that, and is asked once more: it does one thing after the other, so if it says the same then, that is over |
//! | is away | its next list says it |
//! | is gone for good: there is another one | nobody will ever know, until the machine was started anew, or the user goes on without knowing |
//!
//! **So is one that its holder lists, and that no start names:** an older store was put back.
//!
//! **A row that this core can't read stays as it is,** and nothing is written over it: `written` in all that is said of its child.
//!
//! Not a service: it is meant to outlive its holder, and is found again by its lock.

use std::{collections::BTreeMap, time::Duration};

use deckhand_holder_wire::{ChildKey, Instance, Moment};
use deckhand_protocol::{command::desk::Done, error::Refusal};
use serde::{Deserialize, Serialize};

use super::{How, Launches, Owner, Sole, Speaker, Start, settles, written};
use crate::{
    engine::{
        Cx, Outcome, Step, Unasked,
        io::{Effect, Outside, Pool, ProcessId, Work},
        on,
    },
    model::{Model, rows::Unread},
    terminal::Fate,
    terminal::Terminals,
};

/// It couldn't be ended, or there was no place for the work.
const AGAIN: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToEnd {
    #[serde(flatten)]
    which: Which,
    /// `None`: no start says who it is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speaker: Option<Speaker>,
}
/// (An older core writes and reads only the first, without its `boot`.)
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Which {
    Is {
        #[serde(flatten)]
        program: ProcessId,
        /// In which start of the machine. `None`: an older core didn't say.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        boot: Option<String>,
    },
    /// Its holder hasn't said it, and may not even have it. `None`: nobody knows which one that was.
    NotSaid { holder: Option<Instance>, boot: String },
}
/// How it stands with one of them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Ending {
    /// Somebody else is at it. Then a worker ends it, or its holder is asked if nobody said which process it is.
    Waits(Moment),
    /// Its holder had its time. Once it says again that it has no such child, there is none.
    Asked,
    /// A worker is at it, or it is in the queue for one. Only its end leads back to `Waits`.
    AtIt,
    /// Its holder will say what became of it: also of one that a worker has ended, as long as its start says that it runs.
    NotSaid,
    /// Its holder is gone. Nobody will ever say it.
    NobodyKnows,
}

/// This start isn't wanted any more, or its holder doesn't have it. `released`: that one was just told to let go of it.
pub(super) fn add(cx: &mut Cx<'_>, child: ChildKey, start: &Start, released: bool) {
    if !matches!(start.owner, Owner::Service(_)) {
        ends(cx, child, start, if released { cx.model.engine.holder_needs() } else { Duration::ZERO });
    }
}
/// `so_long`: somebody else has this time to end it, if it is known which process it is.
pub(super) fn ends(cx: &mut Cx<'_>, child: ChildKey, start: &Start, so_long: Duration) {
    if start.is_from_before(cx.model) || cx.model[Launches].endings.get(&child) == Some(&Ending::AtIt) {
        return;
    }
    let which = match start.how {
        How::Over(_) => return,
        How::Runs(program) if start.boot.is_some() => Which::Is { program, boot: start.boot.clone() },
        // (one that runs, and an older core didn't say since when: its holder's next list does)
        How::Sent | How::Starts | How::Runs(_) => Which::NotSaid { holder: Some(start.holder), boot: cx.model.engine.boot().into() },
    };
    let ending = if let Which::Is { .. } = which { in_a_while(cx, so_long) } else { Ending::NotSaid };
    writes(cx, child, ToEnd { which, speaker: start.speaker }, ending);
}
/// No start has it, nor any holder: its key is only its name here. It was started by an agent's program, and is none itself.
pub(super) fn left(cx: &mut Cx<'_>, child: ChildKey, program: ProcessId) {
    let which = Which::Is { program, boot: Some(cx.model.engine.boot().into()) };
    let at_once = in_a_while(cx, Duration::ZERO);
    writes(cx, child, ToEnd { which, speaker: Some(Speaker::Script) }, at_once);
}
/// **Nobody else writes into `to_end`.** What a newer core has written there of this child stays.
fn writes(cx: &mut Cx<'_>, child: ChildKey, row: ToEnd, ending: Ending) {
    if !matches!(written(cx.model, child).1, Some(Err(Unread))) {
        cx.model[Launches].to_end.insert(child, row);
        stands(cx, child, ending);
    }
}
fn in_a_while(cx: &Cx<'_>, so_long: Duration) -> Ending {
    Ending::Waits(cx.now().mono.after(so_long))
}
/// This holder has it, and no start names it. (How it stands with it, `listed` says in the same unit.)
pub(super) fn nobodys(cx: &mut Cx<'_>, child: ChildKey, holder: Instance) {
    if written(cx.model, child).1.is_none() {
        let boot = cx.model.engine.boot().into();
        writes(cx, child, ToEnd { which: Which::NotSaid { holder: Some(holder), boot }, speaker: None }, Ending::NotSaid);
    }
}
fn stands(cx: &mut Cx<'_>, child: ChildKey, how: Ending) {
    cx.model[Launches].endings.insert(child, how);
}
fn waits(cx: &mut Cx<'_>, child: ChildKey, so_long: Duration) {
    let until = in_a_while(cx, so_long);
    stands(cx, child, until);
}
/// Its holder gets the time that it needs to end it.
fn let_go(cx: &mut Cx<'_>, child: ChildKey) {
    waits(cx, child, cx.model.engine.holder_needs());
}
/// Nobody has to end it any more.
pub(super) fn forget(cx: &mut Cx<'_>, child: ChildKey) {
    cx.model[Launches].to_end.remove(&child);
    cx.model[Launches].endings.remove(&child);
}
/// (Its own record can still say that it runs. Then its holder says how it ended, and only then there is none.)
pub(super) fn gone(cx: &mut Cx<'_>, child: ChildKey) {
    settles(cx, child, |cx| forget(cx, child));
}
fn not_said(launches: &Launches) -> Vec<(ChildKey, Option<Instance>)> {
    launches.to_end.iter().filter_map(|(child, it)| if let Which::NotSaid { holder, .. } = &it.which { Some((*child, *holder)) } else { None }).collect()
}

/// Its holder says how it stands with this child.
pub(super) fn said(cx: &mut Cx<'_>, child: ChildKey, fate: Fate) {
    let Some(ToEnd { which: Which::NotSaid { .. }, speaker }) = cx.model[Launches].to_end.get(&child).cloned() else { return };
    match fate {
        Fate::Starting => {}
        Fate::Failed { .. } => gone(cx, child),
        Fate::Ran(program) | Fate::Ended(program) => {
            // (one that has an owner was only to end: nobody has told the holder to let go of it)
            let is_let_go = written(cx.model, child).0.is_none();
            let which = Which::Is { program, boot: Some(cx.model.engine.boot().into()) };
            let ending = in_a_while(cx, if is_let_go { cx.model.engine.holder_needs() } else { Duration::ZERO });
            writes(cx, child, ToEnd { which, speaker }, ending);
        }
    }
}
/// It has no such child. So it never had it, or has read that it is to let go of it.
pub(super) fn has_none(cx: &mut Cx<'_>, child: ChildKey) {
    match cx.model[Launches].endings.get(&child) {
        Some(Ending::NotSaid) => let_go(cx, child),
        Some(Ending::Asked) => gone(cx, child),
        _ => {}
    }
}
/// All that this holder has.
pub(super) fn listed(cx: &mut Cx<'_>, holder: Instance, children: &BTreeMap<ChildKey, Fate>) {
    for (child, its) in not_said(&cx.model[Launches]) {
        match children.get(&child) {
            None if its != Some(holder) => stands(cx, child, Ending::NobodyKnows),
            Some(fate) => {
                let speaker = cx.model[Launches].to_end.get(&child).and_then(|it| it.speaker);
                let boot = cx.model.engine.boot().into();
                writes(cx, child, ToEnd { which: Which::NotSaid { holder: Some(holder), boot }, speaker }, Ending::NotSaid);
                said(cx, child, *fate);
                is_asked(cx, child);
            }
            None => let_go(cx, child),
        }
    }
}
/// The holder was just told to let go of this child. If that is all that will ever be heard of it, it is told once more, and says
/// that it has no such child: then it has read the first.
pub(super) fn is_asked(cx: &mut Cx<'_>, child: ChildKey) {
    if cx.model[Launches].endings.get(&child) == Some(&Ending::NotSaid) && written(cx.model, child).0.is_none() {
        cx.release_child(Sole(()), child);
    }
}
/// (It can die while it ends them, and only its next list says that it didn't.)
pub(super) fn holder_gone(cx: &mut Cx<'_>) {
    for (child, _) in not_said(&cx.model[Launches]) {
        if matches!(cx.model[Launches].endings.get(&child), Some(Ending::Waits(_) | Ending::Asked)) {
            stands(cx, child, Ending::NotSaid);
        }
    }
}
/// (The holder may be at any of them, and nobody knows since when.)
pub(super) fn start(cx: &mut Cx<'_>) {
    let all: Vec<_> = cx.model[Launches].to_end.iter().map(|(child, it)| (*child, it.clone())).collect();
    for (child, ToEnd { which, speaker }) in all {
        let now = cx.model.engine.boot().to_string();
        match which {
            Which::Is { boot: Some(boot), .. } | Which::NotSaid { boot, .. } if boot != now => forget(cx, child),
            Which::Is { boot: Some(_), .. } => let_go(cx, child),
            // (its number can be somebody else's by now, and nothing is ended by a guess. The machine's next start settles it)
            Which::Is { boot: None, .. } => {
                writes(cx, child, ToEnd { which: Which::NotSaid { holder: None, boot: now }, speaker }, Ending::NobodyKnows);
            }
            Which::NotSaid { holder: None, .. } => stands(cx, child, Ending::NobodyKnows),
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
    let due: Vec<_> = waiting(&cx.model[Launches]).filter(|(_, until)| *until <= now).map(|(child, _)| child).collect();
    for child in due {
        let Which::Is { program, .. } = cx.model[Launches].to_end.get(&child).expect("see `check`").which else {
            cx.release_child(Sole(()), child);
            stands(cx, child, Ending::Asked);
            continue;
        };
        match cx.begin(on::work(End(program)), Ended(child)) {
            Ok(()) => stands(cx, child, Ending::AtIt),
            Err(_) => waits(cx, child, AGAIN),
        }
    }
}
pub(super) fn check(model: &Model) {
    let Launches { to_end, endings, .. } = &model[Launches];
    assert!(to_end.iter().map(|it| it.0).eq(endings.iter().map(|it| it.0)), "something is to be ended, and nobody knows how it stands with that");
    let linked = model[Terminals].holder();
    for ((child, ToEnd { which, .. }), (_, ending)) in to_end.iter().zip(endings.iter()) {
        let is_so = match (which, ending) {
            (Which::Is { boot, .. }, ending) => boot.as_deref() == Some(model.engine.boot()) && matches!(ending, Ending::Waits(_) | Ending::AtIt | Ending::NotSaid),
            (Which::NotSaid { holder, .. }, Ending::Waits(_) | Ending::Asked) => linked.is_some() && linked == *holder,
            (Which::NotSaid { holder, .. }, Ending::NotSaid) => linked.is_none() || linked == *holder,
            (Which::NotSaid { holder, .. }, Ending::NobodyKnows) => linked.is_none() || linked != *holder,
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
        match (came, written(cx.model, self.0).0) {
            // (its holder can have said meanwhile that it has ended)
            _ if cx.model[Launches].to_end.get(&self.0).is_none() => {}
            (Ok(()), None | Some(Ok(Start { how: How::Over(_), .. }))) => gone(cx, self.0),
            (Ok(()), Some(_)) => stands(cx, self.0, Ending::NotSaid),
            (Err(_), _) => waits(cx, self.0, AGAIN),
        }
        Ok(Done {}.into())
    }
}
impl Unasked for Ended {}
