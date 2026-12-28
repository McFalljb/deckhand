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
        automation::{PluginAdds, PluginApproveRemotePanel, PluginList, PluginListReply, PluginRevokeRemotePanel, PluginRow, PluginState, PluginUse},
        desk::Done,
        library::{GrantUndoGroup, UndoReply},
    },
    error::{ErrorCode, Refusal},
    id::{ExecId, MachineId, PluginId},
    plugin::{ManifestAction, PluginManifest, PluginShown, RemoteUiApproved},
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
        panels: Kept<(PluginId, Sha256), deckhand_protocol::text::Wall> = "plugin_panels",
        offered: Live<MachineId, std::collections::BTreeMap<PluginId,Sha256>>,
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
        for ((id, _), _) in model[Plugins].panels.iter() {
            assert!(id.machine.is_some_and(|machine| machine != model.engine.machine()));
        }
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

/// Hold state preserved on an unapproved plugin awaiting review.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnapprovedHold {
    None,
    User,
    Blame,
}

/// Native description of an unapproved plugin package to stage for one-time review.
#[derive(Debug, Clone)]
pub struct UnapprovedPlugin {
    pub id: PluginId,
    pub files: std::collections::BTreeMap<String, (Vec<u8>, u32)>,
    pub hold: UnapprovedHold,
    pub archived: bool,
    pub first_seen: Option<deckhand_protocol::text::Wall>,
    pub last_used: Option<deckhand_protocol::text::Wall>,
    pub uses: u64,
    pub total_ms: u64,
    pub errors: u32,
    pub last_error: Option<deckhand_protocol::text::Line>,
    pub problem: Option<deckhand_protocol::text::Line>,
}

/// Deterministic snapshot row of one unapproved plugin in `plugins`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnapprovedPluginRow {
    pub id: PluginId,
    pub waiting_hash: Sha256,
    pub hold: UnapprovedHold,
    pub archived: bool,
    pub errors: u32,
}

/// Stages an unapproved plugin record (`approved = None`, `enabled = false`, `waiting = Some(version)`)
/// after validating its manifest and package tree. Never approves or starts a worker.
pub fn stage_unapproved(cx: &mut Cx<'_>, spec: UnapprovedPlugin) -> Result<Sha256, Refusal> {
    if spec.id.machine.is_some() || !manifest::name(spec.id.local.as_str()) {
        return Err(bad("Invalid local plugin id."));
    }
    let files = spec.files.into_iter().map(|(path, (bytes, mode))| (path, crate::engine::io::files::NewFile { text: std::sync::Arc::from(bytes), mode })).collect();
    let pkg = package::Package::of(&spec.id, files)?;
    let hash = pkg.version.hash;
    let first = spec.first_seen.unwrap_or_else(|| cx.now().wall);
    let mut row = Record::new(first, pkg.version.manifest.agent);
    row.waiting = Some(pkg.version);
    row.enabled = false;
    row.verified = false;
    row.archived = spec.archived;
    row.hold = match spec.hold {
        UnapprovedHold::None => None,
        UnapprovedHold::User => Some(Hold::User),
        UnapprovedHold::Blame => Some(Hold::Blame),
    };
    row.errors = spec.errors;
    row.last_error = spec.last_error;
    row.problem = spec.problem;
    cx.model[Plugins].records.insert(spec.id.clone(), row);
    if spec.uses > 0 || spec.errors > 0 || spec.total_ms > 0 {
        use deckhand_protocol::number::Count;
        let clamp = |n: u64| Count::new(n.min(Count::MAX.get())).expect("clamped to Count::MAX");
        cx.model[Plugins].metrics.insert(spec.id, PluginUse { runs: clamp(spec.uses), errors: clamp(u64::from(spec.errors)), ms: clamp(spec.total_ms), first, last: spec.last_used });
    }
    Ok(hash)
}

/// Deterministic snapshot of all unapproved plugin records currently stored.
pub fn unapproved_plugins(model: &Model) -> Vec<UnapprovedPluginRow> {
    model[Plugins]
        .records
        .iter()
        .filter(|(_, row)| row.approved.is_none())
        .filter_map(|(id, row)| {
            assert!(!row.enabled && current(model, id).is_none(), "unapproved plugin must never be enabled or running");
            let waiting_hash = row.waiting.as_ref()?.hash;
            let hold = match row.hold {
                None => UnapprovedHold::None,
                Some(Hold::Blame) => UnapprovedHold::Blame,
                Some(_) => UnapprovedHold::User,
            };
            Some(UnapprovedPluginRow { id: id.clone(), waiting_hash, hold, archived: row.archived, errors: row.errors })
        })
        .collect()
}

/// Number of approved plugin records currently stored.
pub fn approved_count(model: &Model) -> usize {
    model[Plugins].records.iter().filter(|(_, row)| row.approved.is_some()).count()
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
    if matches!(see.who, Caller::UserHere {}) {
        view.remote_panels =
            see.model[Plugins].panels.iter().filter_map(|((plugin, package), at)| Some(RemoteUiApproved { machine: plugin.machine?, plugin: plugin.clone(), package: *package, at: *at })).collect();
    }
}

impl Handle<Plugins> for GrantUndoGroup {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<UndoReply> {
        ledger::undo_group(cx, self.group)
    }
}

/// Machines publishes only the currently running packages in its authenticated, live mirror.
/// These can never be looked up through `current`, even with a matching local id and hash.
pub(crate) fn remote_offers(cx: &mut Cx<'_>, machine: MachineId, offered: std::collections::BTreeMap<PluginId, Sha256>) {
    if cx.model[Plugins].offered.get(&machine).map_or(offered.is_empty(), |was| was == &offered) {
        return;
    }
    if offered.is_empty() {
        cx.model[Plugins].offered.remove(&machine);
    } else {
        cx.model[Plugins].offered.insert(machine, offered);
    }
}
pub(crate) fn forget_remote(cx: &mut Cx<'_>, machine: MachineId) {
    cx.model[Plugins].offered.remove(&machine);
    cx.model[Plugins].panels.remove_each(|(id, _), _| id.machine == Some(machine));
}
impl Handle<Plugins> for PluginApproveRemotePanel {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        look::window(cx)?;
        if self.plugin.machine != Some(self.machine) || cx.model[Plugins].offered.get(&self.machine).and_then(|offers| offers.get(&self.plugin)) != Some(&self.package) {
            return Err(stale());
        }
        let key = (self.plugin, self.package);
        if cx.model[Plugins].panels.find(&key).is_some_and(|r| r.is_err()) {
            return Err(stale());
        }
        if cx.model[Plugins].panels.get(&key).is_none() {
            let at = cx.now().wall;
            cx.model[Plugins].panels.insert(key, at);
        }
        Ok(Done {}.into())
    }
}
impl Handle<Plugins> for PluginRevokeRemotePanel {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        look::window(cx)?;
        // The revocation wire names only a digest. Withdraw every grant for those exact bytes.
        if cx.model[Plugins].panels.remove_each(|(_, hash), _| *hash == self.package).is_empty() {
            return Err(stale());
        }
        Ok(Done {}.into())
    }
}

stubs! {}
