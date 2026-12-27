//! **One writer in a checkout.** Of the agents that agents start, a second one that can write isn't started where one is at work: what each
//! does the other wouldn't see. Nobody keeps that: it is asked in the unit that starts the program, of those that may run then
//! (`harness::writers`). Whoever only reads isn't counted, nor are the user's own, among them each one in whose tab they have typed.
//!
//! One of which nobody can tell whether it still runs has its checkout, too. **This keeps agents out of each other's way, and is no wall:** one
//! with a shell writes wherever it likes, and a folder can be another one by the time that its program starts there.

use deckhand_protocol::{
    agent::Confinement,
    error::{ErrorCode, Refusal},
    id::AgentId,
    text::Line,
};

use super::agents::is_ours;
use crate::{
    activity,
    engine::Cx,
    harness::{self, Started, Wish},
    launch::MayRun,
    model::Model,
    policy::{self, Origin, StartedBy},
    workspace::WorksIn,
};

/// The agent that started it, if it counts here.
fn starter(model: &Model, agent: AgentId, by: &StartedBy) -> Option<AgentId> {
    match by {
        StartedBy::Agent { agent: starter, .. } if !activity::is_taken_over(model, agent) => Some(*starter),
        _ => None,
    }
}
/// Those that count, and that work here.
fn at_work<'a>(model: &'a Model, place: &WorksIn) -> impl Iterator<Item = (AgentId, &'a Started, MayRun)> {
    let is_there = |its: &Started| its.works_in.as_ref().is_some_and(|it| it.is_same(place));
    // (one that nobody has any more, and that can still run, is as good as any that an agent started)
    let counts = |agent: AgentId| policy::origin(model, &agent).is_none_or(|origin| starter(model, agent, &origin.by).is_some());
    harness::writers(model).filter(move |(agent, its, _)| is_there(its) && counts(*agent))
}
/// Whether this one may write there now, or does something else.
pub(super) fn is_free(cx: &Cx<'_>, wish: &Wish, place: &WorksIn) -> Result<(), Refusal> {
    let model = &*cx.model;
    if starter(model, wish.agent, &wish.by).is_none() || !can_write(model, wish)? {
        return Ok(());
    }
    let Some((agent, _, may_run)) = at_work(model, place).find(|(agent, ..)| *agent != wish.agent) else { return Ok(()) };
    let who = if activity::is_shown(&cx.see(), agent) { agent.to_string() } else { "Another agent".into() };
    let is = if may_run == MayRun::Yes {
        "is at work in this checkout and can write there"
    } else {
        "can still be at work in this checkout, and nobody can tell before the machine starts again, unless the user has it go on with `agent.resume`"
    };
    let instead = "Wait for that, start this one with a profile that only reads, or in a checkout of its own: `git worktree add` makes one, and its folder is the `folder`";
    Err(Refusal::new(ErrorCode::Busy, format!("{who} {is}. {instead}.")))
}
fn can_write(model: &Model, wish: &Wish) -> Result<bool, Refusal> {
    let would = policy::would(model, &wish.agent, &Origin::new(wish.by.clone(), wish.project, Confinement::None, true))?;
    Ok(harness::writes(would.all().confinement))
}
/// Whoever starts it goes on writing where they are, and hears that they aren't alone there.
pub(super) fn shares(model: &Model, wish: &Wish, place: &WorksIn) -> Option<Line> {
    let starters = harness::started(model, starter(model, wish.agent, &wish.by)?)?.works_in.as_ref()?;
    let is_shared = starters.is_same(place) && can_write(model, wish).unwrap_or(false);
    is_shared.then(|| Line::cleaned("It writes in the checkout that you work in, too."))
}
pub(super) fn check(model: &Model) {
    // (`harness` can start one that nobody here has, for its own tests)
    let ours = |place| at_work(model, place).map(|(agent, ..)| agent).filter(|agent| is_ours(model, *agent).is_ok()).collect::<std::collections::BTreeSet<_>>();
    for place in harness::writers(model).filter_map(|(_, its, _)| its.works_in.as_ref()) {
        assert!(ours(place).len() <= 1, "{:?} write in {:?} at once", ours(place), place.top);
    }
}
