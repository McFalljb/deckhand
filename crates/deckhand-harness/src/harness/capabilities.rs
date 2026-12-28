//! What each coding agent harness can do: operations, isolation, instructions, library delivery and models.

use std::collections::BTreeMap;

use deckhand_protocol::{
    command::agents::{AgentCapabilities, AgentCapabilitiesReply, HarnessRow, LibrarySupport, Support},
    text::{HarnessId, Line},
    version::Release,
};

use super::{
    Can, Cans, Harnesses, Models,
    adapter::{self, Facts, Harness, LibraryCap, Way},
    find, rules, start,
};
use crate::{
    engine::{Cx, Handle, Outcome},
    model::Model,
};

impl Handle<Harnesses> for AgentCapabilities {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<AgentCapabilitiesReply> {
        let harnesses = match self.harness {
            Some(id) => vec![row_for(cx.model, adapter::of(cx.model, &id)?)],
            None => adapter::all(cx.model).iter().map(|adapter| row_for(cx.model, *adapter)).collect(),
        };
        Ok(AgentCapabilitiesReply { harnesses }.into())
    }
}

pub(super) fn row_for(model: &Model, adapter: &dyn Harness) -> HarnessRow {
    let facts = adapter.facts();
    let harness = adapter::id(adapter);
    let found = find::installed(model, &harness);
    let program = found.as_ref().and_then(|it| it.program);
    let installed = program.is_some();
    let version = program.and_then(|it| it.version);
    let terminals = facts.ways.iter().any(|way| way.terminal);

    let ways = selected_ways(facts, version);
    let (can, mut notes) = capabilities(&ways, facts.accounts.is_some());

    if let Some(version) = version {
        let floor = effective_floor(model, &harness, facts.ways);
        if let Some(floor) = floor
            && version < floor
        {
            notes.push(Line::cleaned(&format!("{} {} is older than the required minimum {}.", facts.name, start::said(version), start::said(floor))));
        }
        for way in &ways {
            if let Some(plain) = adapter.plain_terminal(way) {
                let line = Line::cleaned(plain);
                if !notes.contains(&line) {
                    notes.push(line);
                }
            }
        }
    }

    let caps = adapter.capabilities();
    let instructions = (!caps.instructions.is_empty()).then(|| caps.instructions.iter().map(|name| Line::cleaned(name)).collect());
    let library = (!caps.library.is_empty()).then(|| caps.library.iter().map(library_row).collect());
    let models = match adapter.has().models {
        Models::These(list) => Some(list.to_vec()),
        Models::Any | Models::Unread => None,
    };

    HarnessRow {
        harness,
        name: Line::cleaned(facts.name),
        installed,
        can,
        isolation: caps.isolation,
        terminals,
        version: version.map(|release| Line::cleaned(&start::said(release))),
        notes: (!notes.is_empty()).then_some(notes),
        isolation_note: caps.isolation_note.map(Line::cleaned),
        instructions,
        library,
        models,
    }
}

/// Picks the exact runtime way per mode (`terminal = true/false`) that `start::way` selects for `version`.
/// Falls back to the latest way per mode (`version = None`) only when `version` is older than every supported way.
fn selected_ways(facts: &Facts, version: Option<Release>) -> Vec<&'static Way> {
    let mut picked = Vec::with_capacity(2);
    for terminal in [true, false] {
        if let Some(way) = start::way(facts, terminal, version) {
            picked.push(way);
        }
    }
    if picked.is_empty() && version.is_some() {
        for terminal in [true, false] {
            if let Some(way) = start::way(facts, terminal, None) {
                picked.push(way);
            }
        }
    }
    picked
}

fn effective_floor(model: &Model, harness: &HarnessId, ways: &[Way]) -> Option<Release> {
    let builtin = ways.iter().map(|way| way.from).min();
    let overlay = rules::effective_min_version(model, harness, harness.as_str());
    match (builtin, overlay) {
        (Some(a), Some(b)) => Some(a.max(b)),
        (a, b) => a.or(b),
    }
}

fn rank(support: Support) -> u8 {
    match support {
        Support::No => 0,
        Support::Partly => 1,
        Support::Yes => 2,
    }
}

fn of_can(can: Can) -> Support {
    match can {
        Can::Yes => Support::Yes,
        Can::NotYet(_) => Support::Partly,
        Can::No(_) => Support::No,
    }
}

type CapPick = fn(&Cans) -> Can;

fn capabilities(ways: &[&Way], has_accounts: bool) -> (BTreeMap<String, Support>, Vec<Line>) {
    let ops: [(&str, CapPick); 10] = [
        ("goes_on", |c| c.goes_on),
        ("copies", |c| c.copies),
        ("first_prompt", |c| c.first_prompt),
        ("model", |c| c.model),
        ("thinking", |c| c.thinking),
        ("prompt", |c| c.prompt),
        ("interrupt", |c| c.interrupt),
        ("reload", |c| c.reload),
        ("rename", |c| c.rename),
        ("switch", |c| c.switch),
    ];
    let mut can = BTreeMap::new();
    let mut notes = Vec::new();
    for (name, pick) in ops {
        let mut best = Support::No;
        let mut reason = None;
        for way in ways {
            let value = pick(&way.can);
            let support = of_can(value);
            if rank(support) > rank(best) {
                best = support;
                reason = None;
            }
            if best != Support::Yes
                && reason.is_none()
                && let Can::No(why) | Can::NotYet(why) = value
            {
                reason = Some(why);
            }
        }
        can.insert(name.into(), best);
        if let Some(why) = reason {
            let line = Line::cleaned(why);
            if !notes.contains(&line) {
                notes.push(line);
            }
        }
    }
    can.insert("accounts".into(), if has_accounts { Support::Yes } else { Support::No });
    (can, notes)
}

fn library_row(cap: &LibraryCap) -> LibrarySupport {
    LibrarySupport {
        kind: Line::cleaned(cap.kind),
        can: cap.can.iter().map(|word| Line::cleaned(word)).collect(),
        applies: cap.applies,
        managed_elsewhere: cap.managed_elsewhere,
        note: cap.note.map(Line::cleaned),
    }
}
