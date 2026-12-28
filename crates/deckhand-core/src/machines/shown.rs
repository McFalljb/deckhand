//! Views built from the machines domain: `workspaces`, `in_start`, and `in_settings`.
//!
//! No private key, raw path of another machine, or local-only address/stderr ever leaks to
//! browsers, other machines, or remote agents (`See::here`).

use deckhand_protocol::{
    caller::Caller,
    text::{HarnessId, Line},
    view::{MachineRow, MachineStart, MachineState, SettingsView, StartRow, StartState, StartView, WorkspacesView},
};

use super::{
    Machines,
    pairing::PairSide,
    record::{Record, name_key},
};
use crate::views::See;

/// Builds `WorkspacesView` with `here` (this machine) and all paired / initiator-pending machines.
///
/// `workspace::in_workspaces` fills in `recent` (and docks/recipes) afterwards.
pub fn workspaces(see: &See<'_>) -> Option<WorkspacesView> {
    let here = local_row(see);
    if matches!(see.who, Caller::UserElsewhere { .. }) {
        return Some(WorkspacesView { here, machines: vec![], order: vec![], recent: vec![], docks: vec![], recipes: vec![] });
    }
    let state = &see.model[Machines];
    let enabled = state.is_enabled();

    let mut rows: Vec<MachineRow> = state.records.iter().map(|(_, record)| record_row(see, record, state.links.get(&record.machine), enabled)).collect();

    // Show awaiting-pairing and in-progress initiator pairings so the user sees "Pair again" / "Pairing…" and can repair or remove them.
    for (key, pair) in state.pending.iter() {
        if pair.side != PairSide::Initiator || state.records.get(&key.peer).is_some() {
            continue;
        }
        let awaiting = pair.stage == super::PairStage::NeedsPairing;
        rows.push(MachineRow {
            machine: key.peer,
            name: pair.name.clone(),
            state: if awaiting { MachineState::Offline } else { MachineState::Connecting },
            os: pair.os.clone().unwrap_or_else(|| Line::new("").expect("empty")),
            arch: pair.arch.clone().unwrap_or_else(|| Line::new("").expect("empty")),
            version: pair.version.clone(),
            problem: awaiting.then(|| Line::cleaned("Pair again to connect this machine.")),
            said: None,
            address: pair.how.target().and_then(|t| see.here(t.clone())),
            doing: (!awaiting).then(|| Line::new("Pairing…").expect("static line")),
            core: None,
            can_update: None,
            starts_at_login: pair.runs_without_login,
            seen: (!awaiting).then_some(pair.created),
        });
    }

    for row in &mut rows {
        match state.ssh.get(&row.machine) {
            Some(super::SshStatus::Stopped(status, why)) => {
                row.state = *status;
                row.problem = Some(Line::cleaned(why));
                row.doing = None;
            }
            Some(_) => row.doing = Some(Line::cleaned("Pairing over SSH…")),
            None if row.state == MachineState::Connecting && state.records.get(&row.machine).is_none() => {
                row.state = MachineState::Offline;
                row.doing = None;
                row.problem = Some(Line::cleaned("Pairing was interrupted. Choose Repair to continue."));
            }
            None => {}
        }
    }

    rows.sort_by(|a, b| name_key(a.name.as_str()).cmp(&name_key(b.name.as_str())).then_with(|| a.machine.cmp(&b.machine)));

    Some(WorkspacesView { here, machines: rows, order: vec![], recent: vec![], docks: vec![], recipes: vec![] })
}

/// Fills in `StartView.machines` for online paired machines (when `machines_on` is enabled).
///
/// Never exposes a machine's own paired peers to another machine (`Caller::UserElsewhere`), preventing
/// third-machine transit leaks across mirrored views. Offer Pi until the first checklist, then only the choices there.
pub fn in_start(see: &See<'_>, view: &mut StartView) {
    let state = &see.model[Machines];
    if !state.is_enabled() || !crate::views::may_look(see, deckhand_protocol::policy::Reach::PairedMachines) {
        view.machines = None;
        return;
    }
    let mut machines = Vec::new();
    for (id, _) in state.records.iter() {
        let Some(link) = state.links.get(id) else { continue };
        if !matches!(link.state, MachineState::Online | MachineState::Stale) {
            continue;
        }
        let rows = link.views().and_then(|v| v.start.as_ref()).map_or_else(default_remote_start_rows, |s| s.everywhere.clone());
        if let Some(start) = link.views().and_then(|v| v.start.as_ref()) {
            view.projects.extend(start.projects.iter().cloned());
        }
        machines.push(MachineStart { machine: *id, rows });
    }
    if !machines.is_empty() {
        view.machines = Some(machines);
    }
}

/// Fills in `SettingsView.machines_on` and `SettingsView.reachable`.
pub fn in_settings(see: &See<'_>, view: &mut SettingsView) {
    let state = &see.model[Machines];
    view.machines_on = state.is_enabled();
    view.reachable = state.is_reachable();
}

fn local_row(see: &See<'_>) -> MachineRow {
    let own = &see.model.engine;
    let setup = own.setup();
    MachineRow {
        machine: own.machine(),
        name: setup.name.clone(),
        state: MachineState::Here,
        os: setup.os.clone(),
        arch: setup.arch.clone(),
        version: setup.version.clone(),
        problem: (see.model[Machines].is_reachable() && !setup.runs_without_login).then(|| startup_warning(&setup.os)),
        said: None,
        address: None,
        doing: None,
        core: Some(Line::cleaned(&own.run().get().to_string())),
        can_update: None,
        starts_at_login: Some(setup.runs_without_login),
        seen: None,
    }
}

fn startup_warning(os: &Line) -> Line {
    Line::cleaned(if os.as_str() == "macos" {
        "Turn on Start at login on the Mac. Until then it is reachable only while Deckhand runs there."
    } else {
        "To stay reachable after logout or reboot, check the systemd user service and loginctl enable-linger there."
    })
}

fn record_row(see: &See<'_>, record: &Record, link: Option<&super::link::LiveLink>, enabled: bool) -> MachineRow {
    let state = if !enabled || !record.enabled { MachineState::Offline } else { link.map_or(MachineState::Offline, |l| l.state) };
    let os = link.and_then(|l| l.remote_core.as_ref().map(|c| c.os.clone())).filter(|s| !s.as_str().is_empty()).unwrap_or_else(|| record.os.clone());
    let arch = link.and_then(|l| l.remote_core.as_ref().map(|c| c.arch.clone())).filter(|s| !s.as_str().is_empty()).unwrap_or_else(|| record.arch.clone());
    let version = link.and_then(|l| l.remote_core.as_ref().and_then(|c| c.version.clone())).or_else(|| record.version.clone());
    let core = link.and_then(|l| l.remote_core.as_ref().map(|c| Line::cleaned(&c.epoch.get().to_string())));
    let starts_at_login = link.and_then(|l| l.remote_core.as_ref().and_then(|c| c.runs_without_login)).or(record.runs_without_login);
    let address = record.how.target().or_else(|| record.addresses.first()).and_then(|addr| see.here(addr.clone()));
    let problem = link.and_then(|l| l.problem.clone()).or_else(|| (starts_at_login == Some(false)).then(|| startup_warning(&os)));
    let said = link.and_then(|l| l.said.clone()).and_then(|text| see.here(text));
    let update = see.model[Machines].updates.get(&record.machine);
    let doing = link.and_then(|l| l.doing.clone()).or_else(|| update.map(|(_, stage)| stage.label())).or_else(|| record.update.as_ref().map(|u| u.stage.clone()).filter(|s| !s.as_str().is_empty()));
    let seen = link.and_then(|l| l.since);
    let can_update =
        matches!(state, MachineState::Online | MachineState::NeedsUpdate).then(|| update.is_none() && record.update.is_none() && super::update::versions(see.model, record.machine).is_some());

    MachineRow { machine: record.machine, name: record.name.clone(), state, os, arch, version, problem, said, address, doing, core, can_update, starts_at_login, seen }
}

fn default_remote_start_rows() -> Vec<StartRow> {
    vec![StartRow {
        harness: HarnessId::new("pi").expect("pi is a valid harness id"),
        name: Line::new("Pi").expect("Pi"),
        state: StartState::Ready,
        account: None,
        accounts: None,
        model: None,
        needs: None,
        skips_permissions: None,
        install: None,
    }]
}
