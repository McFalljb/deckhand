//! A newer installed program is offered to the agents still running the older one. Sessions owns restart and its two lookups.
use super::Claude;
use crate::{harness, launch, model::Model, views::See};
use deckhand_protocol::{
    command::agents::OfferKind,
    id::AgentId,
    text::Line,
    version::Release,
    view::{AgentNeed, AgentTab, HarnessOffer, NeedState, StatusView},
};

pub(super) fn needs(model: &Model, agent: AgentId, offer: OfferKind) -> Option<bool> {
    let runs = harness::started(model, agent)?;
    let installed = harness::installed(model, &runs.harness)?.program?;
    (offer == OfferKind::Version && launch::runs_now(model, runs.child) && installed.version? > runs.program.version?).then_some(true)
}
pub(super) fn show(model: &Model, tab: &mut AgentTab) {
    let offer = OfferKind::Version;
    if tab.needs.is_some() || needs(model, tab.agent, offer).is_none() {
        return;
    }
    let runs = harness::started(model, tab.agent).and_then(|it| it.program.version).map(version);
    tab.needs = Some(vec![AgentNeed { offer: Some(offer), restart: true, state: NeedState::Open, runs }]);
}

fn version(v: Release) -> Line {
    Line::cleaned(&format!("{}.{}.{}", v.major, v.minor, v.patch))
}

pub(crate) fn in_status(see: &See<'_>, status: &mut StatusView) {
    if !see.who.is_user() {
        return;
    }
    let harness = "claude".parse().expect("a harness");
    let Some(new) = harness::installed(see.model, &harness).and_then(|it| it.program?.version) else { return };
    let offer = OfferKind::Version;
    if harness::writers(see.model).any(|(agent, it, _)| it.harness == harness && needs(see.model, agent, offer).is_some()) {
        let later = see.model[Claude].later.get(&()) == Some(&new);
        status.offers.push(HarnessOffer { harness, offer, later, version: Some(version(new)), files: None });
    }
}
