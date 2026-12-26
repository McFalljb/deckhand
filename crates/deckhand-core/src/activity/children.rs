//! What whoever has the agents that agents start for a result (`sessions::children`) asks of their activity, and tells it.

use deckhand_holder_wire::ChildKey;
use deckhand_protocol::{
    activity::Report,
    caller::Caller,
    id::AgentId,
    text::{HostPath, Line},
};

use super::{
    Known,
    agents::{self, Said},
    fits::PIECE_BYTES_MAX,
    shown::{as_reader, is_told_all},
};
use crate::{
    engine::Cx,
    launch::{self, MayRun},
    model::Model,
    views::See,
};

/// Whoever started it, as long as they have to do with each other. `None`: the user did, or whoever it was is gone for good, or has begun
/// another conversation. (That only their program is over changes nothing here, nor that this core can't read what is written of them.)
pub fn starter(model: &Model, agent: AgentId) -> Option<AgentId> {
    model.activity.children.iter().find(|(_, all)| all.contains(&agent)).map(|(starter, _)| *starter)
}
/// The user has typed in its tab: it is theirs since then.
pub fn is_taken_over(model: &Model, agent: AgentId) -> bool {
    model.activity.agents.get(&agent).is_some_and(|row| row.taken_over)
}
/// The model that it runs on, as its harness said it last.
pub fn runs_on(model: &Model, agent: AgentId) -> Option<Line> {
    model.activity.doing.get(&agent)?.activity.model().cloned()
}
/// What its last run gave, if no piece of news has room for all of it.
pub fn long_result(model: &Model, agent: AgentId) -> Option<&str> {
    model.activity.results.get(&agent).map(Said::as_str).filter(|text| text.len() > PIECE_BYTES_MAX)
}

/// The file with all that it gave, for whoever is told all of it.
pub(super) fn file_of(see: &See<'_>, agent: AgentId) -> Option<HostPath> {
    see.model.activity.agents.get(&agent)?.known.result_file.as_ref().filter(|_| is_told_all(see)).and_then(|file| see.host(file))
}
pub(super) fn result_file(model: &Model, to: AgentId, agent: AgentId) -> Option<HostPath> {
    as_reader(model, to).and_then(|who| file_of(&See { model, who: &who, client: None }, agent))
}

/// `again` for one that has ended and is to do it all once more, in another conversation. That is wanted, so it stays its starter's.
pub fn again_anew(cx: &mut Cx<'_>, agent: AgentId, known: Known) {
    // (nobody reads any more what its last program printed)
    agents::ended(cx, agent);
    agents::known(cx, agent, |its| *its = known);
    says(cx, agent, Report::GoesOn { anew: true });
}
/// `stops`, and why, for whoever started it.
pub fn stops_since(cx: &mut Cx<'_>, agent: AgentId, by: Caller, why: Line) {
    let may_run = |child: &ChildKey| launch::may_run(cx.model, *child) != MayRun::No;
    if cx.model.activity.agents.get(&agent).and_then(agents::Agent::child).is_some_and(|child| may_run(&child)) {
        says(cx, agent, Report::Stopping { by, why: Some(why) });
    }
}
fn says(cx: &mut Cx<'_>, agent: AgentId, report: Report) {
    let said = format!("{report:?}");
    if let Err(odd) = agents::hears(cx, agent, report) {
        unreachable!("Deckhand said of {agent} what can't be: {said}: {odd:?}");
    }
}
