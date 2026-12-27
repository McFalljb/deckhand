//! Local plugins. Discovery only nominates a version. `current` is the sole authority for a run;
//! after a wait, compare the whole Run again. A worker loads `package::read` at `package::copy`, never the source.
//! `News::Stopped` revokes a generation in the same unit as a hold or switch. Keep questions, surfaces,
//! work and services keyed by that generation, not by the id that a later version can reuse.

mod brakes;
mod found;
mod holds;
mod manifest;
mod package;
#[cfg(test)]
pub(crate) mod proofs;
mod versions;

use crate::{
    engine::{Cx, Handle, Now, Outcome, command::stubs, tokens},
    ledger,
    model::{Domain, Model, rows::state},
    policy,
    views::See,
};
use deckhand_protocol::{
    caller::Caller,
    command::{
        automation::{PluginAdds, PluginList, PluginListReply, PluginRow, PluginState},
        library::{GrantUndoGroup, UndoReply},
    },
    error::{ErrorCode, Refusal},
    id::{AskId, PluginId},
    plugin::{PluginManifest, PluginShown},
    table::Table,
    text::Sha256,
    view::{AskRow, PluginView, SettingsView},
};
use holds::Switches;
use versions::{Hold, Record};

state! {
    pub struct Plugins {
        records: Kept<PluginId, Record> = "plugins",
        switches: Kept<(), Switches> = "plugins_switches",
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Run {
    pub plugin: PluginId,
    pub package: Sha256,
    pub generation: u64,
}
#[derive(Debug)]
pub enum News {
    Stopped(Run),
}

fn bad(reason: &str) -> Refusal {
    Refusal::new(ErrorCode::BadArguments, reason)
}
fn stale() -> Refusal {
    Refusal::new(ErrorCode::Stale, "This plugin changed. Look at it again before deciding.")
}

impl Domain for Plugins {
    fn start(cx: &mut Cx<'_>) {
        tokens::revoke(cx, |who| matches!(who, Caller::Plugin { .. }));
        cx.model[Plugins].records.change_each(|_, row| row.generation += 1);
        holds::start(cx);
        brakes::apply(cx);
        found::start(cx);
    }
    fn hear(cx: &mut Cx<'_>, news: &crate::model::News) {
        if let Some(ledger::News::Undone { change, .. }) = news.of::<ledger::News>() {
            versions::undone(cx, *change);
            brakes::apply(cx);
        } else if news.of::<policy::News>().is_some() {
            brakes::apply(cx);
        }
    }
    fn check(model: &Model) {
        for (id, row) in model[Plugins].records.iter() {
            if let Some(run) = current(model, id) {
                let approved = &row.approved.as_ref().unwrap().version;
                assert_eq!(id, &approved.manifest.spec.id);
                assert_eq!(run.package, approved.hash);
                assert_ne!(row.waiting.as_ref().map(|v| v.hash), Some(run.package));
                assert!(row.hold.is_none() && !row.archived && row.enabled);
            }
        }
    }
    fn keeps_awake(model: &Model, _: Now) -> bool {
        model[Plugins].records.iter().any(|(id, row)| row.approved.as_ref().is_some_and(|a| a.version.manifest.spec.background == Some(true)) && current(model, id).is_some())
    }
}

/// The one generation allowed to act. No caller derives authority from a card's state or its pending hash.
pub fn current(model: &Model, id: &PluginId) -> Option<Run> {
    let state = &model[Plugins];
    let switches = state.settings();
    let row = state.records.get(id)?;
    if !switches.on || switches.paused || !row.eligible() || !row.verified {
        return None;
    }
    Some(Run { plugin: id.clone(), package: row.approved_hash()?, generation: row.generation })
}

/// A recovery supervisor may request this even when no package is installed yet.
pub fn pause_for_recovery(cx: &mut Cx<'_>) {
    holds::pause(cx, true);
}

/// Counts of plugins waiting for review and whether plugin support is currently paused (circuit breaker or user pause).
pub fn overview(model: &Model) -> (usize, bool) {
    let state = &model[Plugins];
    let switches = state.settings();
    let waiting = state.records.iter().filter(|(_, row)| row.hold.is_none() && !row.archived && row.waiting.is_some()).count();
    (waiting, switches.paused)
}

fn adds(spec: &PluginManifest) -> PluginAdds {
    PluginAdds {
        actions: spec.actions.clone().unwrap_or_default(),
        events: spec.events.clone().unwrap_or_default(),
        panes: spec.panes.clone().unwrap_or_default(),
        link_handlers: spec.link_handlers.clone().unwrap_or_default(),
        services: spec.services.clone().unwrap_or_default(),
    }
}
impl Record {
    fn row(&self, id: &PluginId, switches: Switches) -> Option<PluginRow> {
        let approved = self.approved.as_ref().map(|a| &a.version);
        let display = self.waiting.as_ref().or(approved)?;
        let shown = &approved.unwrap_or(display).manifest.spec;
        let spec = &display.manifest.spec;
        let state = match self.hold {
            Some(Hold::Damaged) => PluginState::Broken,
            Some(Hold::Blame) => PluginState::Quarantined,
            Some(_) => PluginState::Disabled,
            _ if switches.paused => PluginState::Paused,
            _ if self.archived => PluginState::Disabled,
            _ if self.waiting.is_some() => PluginState::WaitingForReview,
            _ if !switches.on || !self.enabled || !self.verified => PluginState::Approved,
            _ => PluginState::Running,
        };
        Some(PluginRow {
            plugin: id.clone(),
            name: spec.name.clone(),
            version: spec.version.clone(),
            description: spec.description.clone(),
            state,
            package: display.hash,
            icon: shown.icon.clone(),
            open: approved.and_then(|a| a.manifest.spec.open.clone()),
            approved: self.approved_hash(),
            capabilities: approved.map(|a| a.manifest.spec.capabilities.clone()).unwrap_or_default(),
            asks_for: self.waiting.as_ref().map(|v| v.manifest.spec.capabilities.clone()),
            adds: approved.map(|a| adds(&a.manifest.spec)),
            would_add: self.waiting.as_ref().map(|v| adds(&v.manifest.spec)),
            errors: 0,
            last_error: self.problem.clone(),
            actions: None,
            can_revert: Some(self.previous.is_some()),
            by_agent: Some(self.agent),
            archived: Some(self.archived),
            promise: display.manifest.promise.clone(),
            used: None,
        })
    }
}
fn list(see: &See<'_>) -> PluginListReply {
    let state = &see.model[Plugins];
    let switches = state.settings();
    let plugins = state.records.iter().filter_map(|(id, row)| row.row(id, switches)).collect();
    PluginListReply { plugins, enabled: switches.on, paused: switches.paused }
}
impl Handle<Plugins> for PluginList {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<PluginListReply> {
        Ok(list(&cx.see()).into())
    }
}
pub fn plugins(see: &See<'_>) -> Option<Table<PluginId, PluginView>> {
    let mut result = Table::default();
    for about in list(see).plugins {
        let actions = if current(see.model, &about.plugin).is_some() { about.adds.as_ref().map(|a| a.actions.clone()).unwrap_or_default() } else { vec![] };
        let shown = PluginShown { bars: vec![], styles: vec![], actions };
        result.0.insert(about.plugin.clone(), see.all(PluginView { about, shown, data: Table::default() }));
    }
    Some(result)
}
/// A review takes an id and hash from the plugins view. Only a worker's prompt takes an AskId.
pub fn in_confirmations(_: &See<'_>, _: &mut Table<AskId, AskRow>) {}
pub fn in_settings(see: &See<'_>, view: &mut SettingsView) {
    let switches = see.model[Plugins].settings();
    view.plugins_on = switches.on;
    view.plugins_paused = switches.paused;
    view.plugins_hide_rows = switches.hide;
}

impl Handle<Plugins> for GrantUndoGroup {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<UndoReply> {
        ledger::undo_group(cx, self.group)
    }
}

stubs! {
    Plugins;
    automation: PluginApproveRemotePanel PluginRevokeRemotePanel PluginOpen PluginAction PluginRegisterAction PluginReport PluginPrompt PluginPromptReply
        PluginExec PluginExecStatus PluginExecCancel PluginBarSet PluginBarRemove PluginStyleSet PluginStyleClear PluginStore;
}
