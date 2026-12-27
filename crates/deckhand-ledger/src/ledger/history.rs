//! What the user chose for agents and scripts is a change like any other, in the unit in which it is chosen. **What is chosen is `policy`'s,
//! and is nowhere else:** here is only the command that chooses again what held before, and a few words for the user.

use deckhand_protocol::{
    command::{desk::PolicySet, library::LedgerKind},
    policy::{PolicyChange, PolicyPreset},
    text::Line,
    which,
};

use super::{Row, change::chooses, grants::word};
use crate::{
    engine::Cx,
    model::place::Words,
    policy::{self, Back},
};

pub(super) fn hears(cx: &mut Cx<'_>, news: &policy::News) {
    let policy::News::Set { set, before, back } = news else { return };
    // (what the core sets up by itself nobody has chosen)
    if *back == Back::AsItWas || !cx.caller.is_user() {
        return;
    }
    let place = set.place.clone();
    // (one name for each place: whatever is chosen there later lies over it, for a preset is about everything)
    let what = match &place {
        which::Place::Default(_) => "What agents and scripts may do".into(),
        which::Place::Project(project) => format!("What agents may do in {project}"),
    };
    let said = |change: &PolicyChange| said(change).replace('_', " ");
    let chose = said(&set.change);
    let summary = match back {
        Back::ByNone => {
            let lost: Vec<_> = before.choices().iter().map(said).collect();
            format!("{chose}. Before that it was {}. No single choice brings that back.", lost.join(", "))
        }
        _ => format!("{chose}."),
    };
    let row = Row { summary: Some(Words::new(&summary)), ..Row::new(cx, LedgerKind::Settings, "chosen") };
    let back = if let Back::By(change) = back { Some(PolicySet { change: change.clone(), place }.into()) } else { None };
    chooses(cx, row, Line::cleaned(&what), None, |_| back);
}
/// A choice, in a few words.
fn said(change: &PolicyChange) -> String {
    use PolicyChange as C;
    match change {
        C::Preset(PolicyPreset { preset, role: None }) => format!("The preset {}", word(preset)),
        C::Preset(PolicyPreset { preset, role: Some(role) }) => format!("The preset {} for {}", word(preset), word(role)),
        C::Capability(it) => format!("{} for {}: {}", word(&it.capability), word(&it.role), word(&it.decision)),
        C::Act(it) => format!("{} for {}: {}", word(&it.act), word(&it.role), word(&it.decision)),
        C::Control(it) => format!("control for {}: {}", word(&it.role), word(&it.control)),
        C::Reach(it) => format!("reach for {}: {}", word(&it.role), word(&it.reach)),
        C::Script(it) => format!("{} for scripts: {}", word(&it.act), word(&it.decision)),
        C::Follow(_) => "The same as everywhere".into(),
    }
}
