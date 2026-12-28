//! Local plugins. Discovery only nominates a version. `current` is the sole authority for a run;
//! after a wait, compare the whole Run again. A worker loads `package::read` at `package::copy`, never the source.
//! `News::Stopped` revokes a generation in the same unit as a hold or switch. Keep questions, surfaces,
//! work and services keyed by that generation, not by the id that a later version can reuse.

mod actions;
mod brakes;
mod bundles;
mod exec;
mod found;
mod holds;
mod look;
mod manifest;
mod package;
#[cfg(test)]
pub(crate) mod proofs;
mod store;
mod surfaces;
mod versions;
mod worker;

pub use actions::in_confirmations;
use deckhand_holder_wire::Moment;
pub use surfaces::{in_desk, in_file_tree, in_sessions};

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
        automation::{PluginAdds, PluginList, PluginListReply, PluginRow, PluginState, PluginUse},
        library::{GrantUndoGroup, UndoReply},
    },
    error::{ErrorCode, Refusal},
    id::{ExecId, PluginId},
    plugin::{ManifestAction, PluginManifest, PluginShown},
    table::Table,
    text::Sha256,
    view::{PluginView, SettingsView},
};
use holds::Switches;
use versions::{Hold, Record};

state! {
    pub struct Plugins {
        records: Kept<PluginId, Record> = "plugins",
        switches: Kept<(), Switches> = "plugins_switches",
        data: Kept<PluginId, store::Data> = "plugin_data",
        measures: Live<(), Now>,
        counts: Live<(), worker::Counts>,
        metrics: Kept<PluginId, PluginUse> = "plugin_use",
        dirty: Live<PluginId, (Moment, PluginUse)>,
        starting: Live<PluginId, Run>,
        retry: Live<PluginId, Moment>,
        hosts: Live<PluginId, worker::Active>,
        retiring: Live<PluginId, crate::engine::io::PluginHost>,
        actions: Live<Run, Vec<ManifestAction>>,
        gestures: Live<Run, Moment>,
        sending: Live<(), bundles::Delivery>,
        /// A window subscription's last delivery: None for success, otherwise when to retry.
        deliveries: Live<PluginId, (bundles::Delivery, Option<Moment>)>,
        failures: Live<(Run, deckhand_protocol::text::Line), u32>,
        prompt: Live<(), actions::Prompt>,
        surfaces: Live<surfaces::Owner, surfaces::Surface>,
        jobs: Live<ExecId, exec::Job>,
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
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
        actions::hear(cx, news);
        bundles::hear(cx, news);
        surfaces::hear(cx, news);
        if let Some(News::Stopped(run)) = news.of() {
            bundles::stopped(cx, run);
            worker::stopped(cx, run);
            exec::stopped(cx, run);
            let state = &mut cx.model[Plugins];
            state.surfaces.remove(&surfaces::Owner::Worker(run.clone()));
            state.gestures.remove(run);
            state.failures.remove_each(|(owner, _), _| owner == run);
            state.actions.remove(run);
        } else if let Some(crate::engine::PluginCommand(name)) = news.of() {
            worker::command(cx, *name);
        } else if let Some(ledger::News::Undone { change, .. }) = news.of::<ledger::News>() {
            versions::undone(cx, *change);
            brakes::apply(cx);
        } else if matches!(news.of(), Some(policy::News::Set { .. })) {
            brakes::apply(cx);
        }
    }
    fn next(model: &Model, now: Now) -> Option<Moment> {
        worker::next(model, now).into_iter().chain(exec::next(model, now.mono)).chain(bundles::next(model, now.mono).map(|(at, _)| at)).min()
    }
    fn due(cx: &mut Cx<'_>) {
        worker::due(cx);
        bundles::due(cx);
        exec::due(cx);
    }
    fn check(model: &Model) {
        surfaces::check(model);
        store::check(model);
        exec::check(model);
        let state = &model[Plugins];
        for ((run, _), strikes) in state.failures.iter() {
            assert_eq!(current(model, &run.plugin).as_ref(), Some(run));
            assert!((1..crate::limits::PLUGIN_STRIKES).contains(strikes));
        }
        for (id, host) in state.hosts.iter() {
            assert_eq!(current(model, id).as_ref(), Some(&host.run));
            assert!(state.starting.get(id).is_none());
        }
        for run in state.actions.iter().map(|(run, _)| run).chain(state.prompt.iter().map(|(_, p)| &p.run)) {
            assert_eq!(current(model, &run.plugin).as_ref(), Some(run));
        }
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
        exec::awake(model) || model[Plugins].records.iter().any(|(id, row)| row.approved.as_ref().is_some_and(|a| a.version.manifest.spec.background == Some(true)) && current(model, id).is_some())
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

/// Counts of plugins waiting for review and whether repeated undos tripped the brake.
pub fn overview(model: &Model) -> (usize, bool) {
    let state = &model[Plugins];
    let switches = state.settings();
    let waiting = state.records.iter().filter(|(_, row)| row.hold.is_none() && !row.archived && row.waiting.is_some()).count();
    (waiting, switches.undo_brake)
}

fn adds(spec: &PluginManifest) -> PluginAdds {
    PluginAdds {
        actions: spec.actions.clone().unwrap_or_default(),
        events: spec.events.clone().unwrap_or_default(),
        panes: spec.panes.iter().flatten().filter(|pane| !spec.panel_overrides.iter().flatten().any(|slot| slot.pane == pane.id)).cloned().collect(),
        themes: spec.themes.clone(),
        layouts: spec.layouts.clone(),
        panel_overrides: spec.panel_overrides.clone(),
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
            generation: (self.verified && self.eligible() && switches.on && !switches.paused).then(|| deckhand_protocol::number::Count::new(self.generation).unwrap()),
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
            errors: self.errors,
            last_error: self.problem.clone().or_else(|| self.last_error.clone()),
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
    let plugins = state
        .records
        .iter()
        .filter_map(|(id, row)| {
            let mut about = row.row(id, switches)?;
            about.actions = current(see.model, id).and_then(|run| state.actions.get(&run).cloned());
            about.used = state.dirty.get(id).map(|(_, used)| used).or_else(|| state.metrics.get(id)).cloned();
            if let Some(promise) = &mut about.promise {
                promise.now = worker::measure(see.model, promise.metric.as_str(), about.errors);
            }
            Some(about)
        })
        .collect();
    PluginListReply { plugins, enabled: switches.on, paused: switches.paused }
}
impl Handle<Plugins> for PluginList {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<PluginListReply> {
        Ok(list(&cx.see()).into())
    }
}
pub fn plugins(see: &See<'_>) -> Option<Table<PluginId, PluginView>> {
    let mut result = Table::default();
    if !see.who.is_user() {
        return None;
    }
    let state = &see.model[Plugins];
    let rows = crate::sessions::sessions(see).unwrap_or_default();
    for about in list(see).plugins {
        let mut shown = PluginShown { bars: vec![], styles: vec![], actions: vec![] };
        if let Some(run) = current(see.model, &about.plugin)
            && about.capabilities.contains(&deckhand_protocol::plugin::PluginCapability::Display)
        {
            if let Some(s) = state.surfaces.get(&surfaces::Owner::Worker(run)) {
                shown = s.shown(&rows, state.settings().hide);
            }
            shown.actions = about.adds.as_ref().map(|a| a.actions.clone()).unwrap_or_default();
            shown.actions.extend(about.actions.iter().flatten().cloned());
        }
        // The browser draws only the host-owned card and surfaces. The machine mirror still needs the store.
        let data = if matches!(see.who, Caller::UserInBrowser { .. }) { Table::default() } else { state.data.get(&about.plugin).map(|data| Table(data.values.clone())).unwrap_or_default() };
        result.0.insert(about.plugin.clone(), PluginView { about: see.all(about), shown: see.all(shown), data });
    }
    Some(result)
}
pub fn in_settings(see: &See<'_>, view: &mut SettingsView) {
    let switches = see.model[Plugins].settings();
    view.ui_look = see.only_here(look::effective(see.model));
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
    automation: PluginApproveRemotePanel PluginRevokeRemotePanel;
}
