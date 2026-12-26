//! **One writer in a checkout.** Of the agents that agents start, a second one that can write isn't started where one is at work: what each
//! does the other wouldn't see. Nobody keeps that: it is asked in the unit that starts the program, of those that may run then
//! (`harness::writers`). Whoever only reads isn't counted, nor are the user's own, among them each one in whose tab they have typed.
//!
//! One of which nobody can tell whether it still runs has its checkout, too.

use deckhand_protocol::{
    agent::Confinement,
    error::{ErrorCode, Refusal},
    id::AgentId,
    text::Line,
};

use super::agents::its_of;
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
    let counts = |agent: AgentId| its_of(model, agent).is_some() && policy::origin(model, &agent).is_some_and(|origin| starter(model, agent, &origin.by).is_some());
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
        "can still be at work in this checkout, and nobody can tell: if it isn't, only the user can say so, or the next start of the machine"
    };
    let instead = "Wait until it has ended, start this one with a profile that only reads, or in a checkout of its own: `git worktree add` makes one, and its folder is the `folder`";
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
    for (agent, its, _) in harness::writers(model) {
        let Some(place) = its.works_in.as_ref().filter(|place| at_work(model, place).any(|(other, ..)| other == agent)) else { continue };
        let all: std::collections::BTreeSet<_> = at_work(model, place).map(|(agent, ..)| agent).collect();
        assert!(all.len() == 1, "{all:?} write in {:?} at once", place.top);
    }
}
