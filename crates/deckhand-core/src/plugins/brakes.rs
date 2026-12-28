//! The dial governs automatic admission, not explicit approval. Grants have their own brake in the ledger.
use super::{Hold, Plugins, Record, holds, package::Version};
use crate::{engine::Cx, ledger, limits::AGENT_PLUGINS_MAX, model::Model, policy::Policy};
use deckhand_protocol::{command::library::LedgerKind, id::PluginId, plugin::PluginCapability as Cap, policy::Level, text::Wall};

pub(super) fn admits(level: Level, previous: Option<&Version>, next: &Version) -> bool {
    let caps = &next.manifest.spec.capabilities;
    match level {
        Level::Strict => false,
        Level::Balanced => caps.iter().all(|cap| matches!(cap, Cap::Display | Cap::ReadState | Cap::Focus) && previous.is_none_or(|v| v.manifest.spec.capabilities.contains(cap))),
        Level::Free => !caps.iter().any(|cap| matches!(cap, Cap::Exec | Cap::Service | Cap::UiOverride)),
    }
}
fn active(row: &Record) -> bool {
    row.agent && row.eligible()
}
pub(super) fn room(model: &Model, id: &PluginId) -> bool {
    model[Policy].everywhere().level == Level::Free || model[Plugins].records.iter().filter(|(other, r)| *other != id && active(r)).count() < AGENT_PLUGINS_MAX
}
pub(super) fn trips(level: Level, total: usize, undone: usize) -> bool {
    match level {
        Level::Strict => total >= 5 && undone * 10 > total * 3,
        Level::Balanced => total >= 10 && undone * 2 > total,
        Level::Free => false,
    }
}
pub(super) fn resume(cx: &Cx<'_>) -> Wall {
    let (_, _, last) = ledger::agent_changes(cx.model, LedgerKind::Plugin, Wall::at(i64::MIN));
    let now = cx.now().wall;
    let last = last.unwrap_or(now).max(now);
    Wall::at((last.ms().div_euclid(1000) + 1) * 1000)
}
pub(super) fn apply(cx: &mut Cx<'_>) {
    let level = cx.model[Policy].everywhere().level;
    if level == Level::Free {
        return;
    }
    let mut active: Vec<_> = cx.model[Plugins].records.iter().filter(|(_, row)| active(row)).map(|(id, row)| (row.first, id.clone())).collect();
    active.sort_unstable();
    for (_, id) in active.into_iter().skip(AGENT_PLUGINS_MAX) {
        holds::hold(cx, &id, Hold::Brake);
    }
    let switches = cx.model[Plugins].settings();
    if !switches.paused {
        let week = Wall::at(cx.now().wall.ms() - 7 * 86_400_000);
        let (total, undone, _) = ledger::agent_changes(cx.model, LedgerKind::Plugin, week.max(switches.since.unwrap_or(week)));
        if trips(level, total, undone) {
            holds::trip(cx);
            crate::activity::post(cx, deckhand_protocol::command::desk::NoticeKind::Plugin, "Plugins paused: too many agent changes were undone in the last seven days.", None);
        }
    }
}
