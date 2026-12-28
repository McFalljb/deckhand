//! What each coding agent harness can do: operations, isolation, instructions, library delivery and models.

use std::collections::BTreeMap;

use deckhand_protocol::{
    command::agents::{AgentCapabilities, AgentCapabilitiesReply, Applies, HarnessRow, LibrarySupport, Support},
    text::{HarnessId, Line},
};

use super::{
    Can, Cans, Harnesses, Models,
    adapter::{self, Harness, Way},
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

    let ways = matching_ways(facts.ways, version);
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
                notes.push(Line::cleaned(plain));
            }
        }
    }

    let profile = profile_of(&harness, facts.accounts.is_some());
    let models = match adapter.has().models {
        Models::These(list) => Some(list.to_vec()),
        Models::Any | Models::Unread => None,
    };

    HarnessRow {
        harness,
        name: Line::cleaned(facts.name),
        installed,
        can,
        isolation: profile.isolation,
        terminals,
        version: version.map(|release| Line::cleaned(&start::said(release))),
        notes: (!notes.is_empty()).then_some(notes),
        isolation_note: profile.isolation_note.map(Line::cleaned),
        instructions: profile.instructions.map(|items| items.into_iter().map(Line::cleaned).collect()),
        library: profile.library,
        models,
    }
}

fn matching_ways(ways: &'static [Way], version: Option<deckhand_protocol::version::Release>) -> Vec<&'static Way> {
    if let Some(version) = version {
        let fit: Vec<_> = ways.iter().filter(|way| way.from <= version).collect();
        if !fit.is_empty() {
            return fit;
        }
    }
    ways.iter().collect()
}

fn effective_floor(model: &Model, harness: &HarnessId, ways: &[Way]) -> Option<deckhand_protocol::version::Release> {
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

fn lib_row(kind: &str, can: &[&str], applies: Applies, managed_elsewhere: bool, note: Option<&str>) -> LibrarySupport {
    LibrarySupport { kind: Line::cleaned(kind), can: can.iter().map(|word| Line::cleaned(word)).collect(), applies, managed_elsewhere, note: note.map(Line::cleaned) }
}

struct Profile {
    isolation: Support,
    isolation_note: Option<&'static str>,
    instructions: Option<Vec<&'static str>>,
    library: Option<Vec<LibrarySupport>>,
}

fn profile_of(harness: &HarnessId, has_accounts: bool) -> Profile {
    match harness.as_str() {
        "pi" => Profile {
            isolation: Support::Yes,
            isolation_note: Some("Hides user skills, prompts, and built-in MCP per run (--no-skills --no-prompt-templates --no-mcp) while keeping sign-in, sessions, and installed extensions intact."),
            instructions: Some(vec!["AGENTS.md", "pi.md"]),
            library: Some(vec![
                lib_row("instructions", &["read", "deliver"], Applies::OnReload, false, None),
                lib_row("skills", &["read", "deliver"], Applies::OnReload, false, None),
                lib_row("prompts", &["read", "deliver"], Applies::OnReload, false, None),
                lib_row("agents", &["read", "deliver"], Applies::OnReload, false, None),
            ]),
        },
        "claude" => Profile {
            isolation: Support::Yes,
            isolation_note: Some("Uses --setting-sources project,local, disables claude.ai MCP connectors, and enables --strict-mcp-config unless enterprise managed-mcp.json exists."),
            instructions: Some(vec!["CLAUDE.md", "CLAUDE.local.md", ".claude/CLAUDE.md"]),
            library: Some(vec![
                lib_row("instructions", &["read", "deliver"], Applies::OnRestart, false, None),
                lib_row("skills", &["read", "deliver"], Applies::OnRestart, false, None),
                lib_row("prompts", &["read", "deliver"], Applies::OnRestart, false, None),
                lib_row("agents", &["read", "deliver"], Applies::OnRestart, false, None),
            ]),
        },
        "codex" => Profile {
            isolation: Support::Partly,
            isolation_note: Some("Retains Codex home and sign-in; stages Deckhand skills and instructions without hiding every user setting."),
            instructions: Some(vec!["AGENTS.md", "AGENTS.override.md"]),
            library: Some(vec![
                lib_row("instructions", &["read", "deliver"], Applies::NextStart, false, None),
                lib_row("skills", &["read", "deliver"], Applies::NextStart, false, None),
                lib_row("agents", &["read", "deliver"], Applies::NextStart, false, None),
            ]),
        },
        "antigravity" => Profile {
            isolation: Support::No,
            isolation_note: Some("Never modifies in-place Antigravity profiles; managed-only isolation is not available."),
            instructions: Some(vec!["AGENTS.md", "GEMINI.md"]),
            library: Some(vec![
                lib_row("instructions", &["read"], Applies::NextStart, true, None),
                lib_row("skills", &["read"], Applies::NextStart, true, None),
                lib_row("agents", &["read"], Applies::NextStart, true, None),
            ]),
        },
        "copilot" => Profile {
            isolation: Support::Partly,
            isolation_note: Some("Retains Copilot home and sign-in; Copilot CLI instructions and skills are read-only in Deckhand."),
            instructions: Some(vec!["copilot-instructions.md"]),
            library: Some(vec![
                lib_row("instructions", &["read"], Applies::NextStart, true, None),
                lib_row("skills", &["read"], Applies::NextStart, true, None),
                lib_row("agents", &["read"], Applies::NextStart, true, None),
            ]),
        },
        _ => Profile { isolation: if has_accounts { Support::Partly } else { Support::No }, isolation_note: None, instructions: None, library: None },
    }
}
