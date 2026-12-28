//! Only import choices and observations, never prior permissions, execution or undo authority.
use super::{
    Snapshot,
    workspace::{WorkspaceImportReport, push_unique, resolve_place, valid_place},
};
use crate::import_v1::read::{self, Found, Not, Unread, V1};
use deckhand_core::{
    activity::Account,
    engine::Cx,
    harness,
    ledger::{self, Past, PastChange},
    library::{self, UsageHistory, Uses},
    model::place::{Place, Words},
};
use deckhand_protocol::{
    caller::Caller,
    command::library::LedgerKind,
    error::Refusal,
    id::SkillId,
    text::{HarnessId, Line, Wall},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    io,
};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Report {
    pub changes: usize,
    pub protected: usize,
    pub all_protected: bool,
    pub counts: usize,
    pub seen: usize,
    pub choices: usize,
    pub names: Vec<String>,
    pub held: BTreeMap<String, String>,
    pub unreadable: Vec<String>,
}
impl Report {
    pub(super) fn verify(&self, s: &Snapshot) -> io::Result<()> {
        if (self.changes, self.protected, self.all_protected, self.counts, self.seen, self.choices)
            != (s.ledger.changes.len(), s.ledger.review.files.len(), s.ledger.review.all, s.usage.counts.len(), s.usage.seen.len(), s.choices.len())
        {
            return Err(io::Error::other("library history did not survive reload"));
        }
        Ok(())
    }
    fn hold(&mut self, what: &str, file: &str) {
        push_unique(&mut self.names, file.into());
        self.held.insert(what.into(), file.into());
    }
    fn inspect<'a, T>(&mut self, found: &'a Found<T>, name: &str) -> Option<&'a T> {
        if !matches!(found, Err(Not::Missing)) && !found.as_ref().is_ok_and(|s| s.lost.is_empty()) {
            push_unique(&mut self.unreadable, name.into());
            push_unique(&mut self.names, name.into());
        }
        found.as_ref().ok().map(|s| &s.it)
    }
}
fn clean(s: &str) -> Line {
    let s = if s.contains("://") { s.split(['?', '#']).next().unwrap_or("") } else { s };
    Line::cleaned(&deckhand_files::secrets::hidden(s))
}
fn at(seconds: i64) -> Wall {
    Wall::at(seconds.max(0).saturating_mul(1000))
}
fn history(v1: &V1, report: &mut Report) -> Past {
    let mut past = Past::default();
    let file = read::ledger::FILE;
    let ledger = report.inspect(&v1.ledger, file);
    past.review.all = report.unreadable.iter().any(|s| s == file);
    if let Some(ledger) = ledger {
        let entries: BTreeMap<_, _> = ledger.things.iter().map(|t| (&t.id, t)).collect();
        match &ledger.undos {
            Err(Not::Missing) => {}
            Err(_) => {
                past.review.all = true;
                push_unique(&mut report.unreadable, file.into());
            }
            Ok(undos) => {
                if !undos.lost.is_empty() {
                    past.review.all = true;
                    push_unique(&mut report.unreadable, file.into());
                }
                for member in undos.it.iter().filter(|u| u.is_unfinished()).flat_map(|u| &u.members) {
                    let label = clean(&member.id).as_str().to_owned();
                    report.hold(&label, file);
                    push_unique(&mut report.names, label);
                    let Some(place) = entries.get(&member.id).and_then(|e| valid_place(&e.path).ok()) else {
                        past.review.all = true;
                        continue;
                    };
                    if let Ok(real) = resolve_place(&place) {
                        past.review.files.insert(real);
                    } else {
                        past.review.all = true;
                    }
                    past.review.files.insert(place);
                }
            }
        }
        let words = |s: &str| (!s.is_empty()).then(|| Words::new(clean(s).as_str()));
        for change in &ledger.changes {
            let kind = match change.kind.as_str() {
                "skill" => LedgerKind::Skill,
                "memory" => LedgerKind::Memory,
                "mod" => LedgerKind::Plugin,
                "prompt" | "rule" => LedgerKind::Prompt,
                _ => LedgerKind::Tools,
            };
            let by = (change.who == "user").then_some(Caller::UserHere {});
            past.changes.push(PastChange {
                kind,
                action: clean(&change.action),
                subject: clean(&change.entry_id),
                summary: words(&change.diff_summary),
                why: words(&change.why),
                by,
                at: at(change.ts),
            });
        }
    }
    if past.review.all {
        report.hold("library", file);
    }
    report.protected = past.review.files.len();
    report.all_protected = past.review.all;
    past
}
fn usage(v1: &V1, report: &mut Report) -> UsageHistory {
    let mut history = UsageHistory::default();
    let stats = "metrics/skill-stats.json";
    if let Some(rows) = report.inspect(&v1.stores.skill_uses, stats) {
        for (name, row) in rows {
            if row.usage_count == 0 {
                continue;
            }
            let (Ok(id), Ok(count)) = (SkillId::named(name), u64::try_from(row.usage_count)) else {
                report.hold("skill counts", stats);
                continue;
            };
            if !library::is_deckhands_own(&id) {
                history.counts.insert(id, Uses { count, last_used: at(row.last_used_ts) });
            }
        }
    }
    let usage = "metrics/skill-usage.jsonl";
    if let Some(lines) = report.inspect(&v1.library.skill_uses, usage) {
        let mut sums = BTreeMap::new();
        for row in lines {
            let (Ok(id), Ok(ts)) = (SkillId::named(&row.skill), row.ts.parse::<jiff::Timestamp>()) else {
                report.hold("usage history", usage);
                continue;
            };
            if library::is_deckhands_own(&id) {
                continue;
            }
            let counter = sums.entry(id).or_insert(Uses { count: 0, last_used: Wall::at(0) });
            counter.count += 1;
            counter.last_used = counter.last_used.max(Wall::at(ts.as_millisecond()));
        }
        // An event recorded in both files is still just one use.
        for (id, row) in sums {
            history.counts.entry(id).or_insert(row);
        }
    }
    let seen = "metrics/codex-skill-seen.txt";
    if let Some(items) = report.inspect(&v1.library.skill_uses_seen, seen) {
        // The source has no per-chat timestamps. Use the skill's last use, then the chat and
        // skill as deterministic tie-breakers, without first collecting an unbounded index.
        let mut recent = BTreeSet::new();
        let mut truncated = false;
        for (chat, name) in items {
            let Ok(id) = SkillId::named(name) else {
                report.hold("counted chats", seen);
                continue;
            };
            if library::is_deckhands_own(&id) {
                continue;
            }
            let last = history.counts.get(&id).map_or(Wall::at(0), |u| u.last_used);
            recent.insert((last, chat, id));
            if recent.len() > library::SEEN_CHATS_MAX {
                recent.pop_first();
                truncated = true;
            }
        }
        if truncated {
            report.hold("older counted chats beyond the deduplication limit", seen);
        }
        history.seen = recent.into_iter().map(|(last, chat, id)| ((chat.clone(), id), last)).collect();
    }
    report.counts = history.counts.len();
    report.seen = history.seen.len();
    history
}
pub(super) fn stage(cx: &mut Cx<'_>, v1: &V1, ws: &WorkspaceImportReport, report: &mut Report) -> Result<(), Refusal> {
    let past = history(v1, report);
    let wanted = past.changes.len();
    ledger::brings_past(cx, past)?;
    report.changes = ledger::stored_past(cx.model).changes.len();
    if report.changes != wanted {
        report.hold("older changes", read::ledger::FILE);
    }
    library::brings_usage(cx, usage(v1, report))?;
    let file = "project-harnesses.json";
    if let Some(projects) = report.inspect(&v1.stores.project_harnesses, file) {
        for choice in &projects.choices {
            let mut apply = || -> Option<()> {
                let row = choice.as_ref()?;
                let project = ws.project_ids.get(&Place::new(row.workspace.0.as_ref()?).ok()?)?;
                let harness = HarnessId::new(row.harness.0.as_ref()?.as_str()).ok()?;
                let dir = row.account.0.as_ref()?;
                let account = if dir.is_empty() {
                    None
                } else {
                    let st = &v1.workspace.as_ref().ok()?.it.settings;
                    let accounts = match harness.as_str() {
                        "claude" => &st.claude_accounts,
                        "codex" => &st.codex_accounts,
                        _ => return None,
                    };
                    let account = accounts.iter().find(|a| !a.removed && a.dir == *dir)?;
                    Some(Account { name: clean(&account.label), folder: Place::new(dir).ok()? })
                };
                let optional = |s: &str| (!s.is_empty()).then(|| clean(s));
                harness::brings_choice(cx, *project, harness, account, optional(row.model.0.as_ref()?), optional(row.thinking.0.as_ref()?), row.flags.0.as_ref()?).ok()
            };
            if apply().is_some() {
                report.choices += 1;
            } else {
                report.hold("project harness choices", file);
            }
        }
    }
    // Shared profiles stay in place. Rewriting their command words requires a backed-up cutover,
    // not permission to write external files in this offline transaction.
    if v1.workspace.as_ref().is_ok_and(|w| !w.it.settings.home_dir.is_empty()) {
        report.hold("agent profile rewrite awaiting cutover", "instructions/agents");
    }
    let mut lost = Vec::new();
    v1.library.skills.unread("skills", &mut lost);
    v1.library.adoptions.unread("adoption-backups/*/manifest.json", &mut lost);
    // A manifest is not a restore receipt; a proposed change is not an approval.
    for entry in v1.library.adoptions.iter().flat_map(|entries| &entries.it) {
        report.hold(&format!("adoption:{}", clean(&entry.name).as_str()), "adoption-backups");
    }
    let pending = "metrics/pending-proposals.json";
    if let Some(items) = report.inspect(&v1.stores.proposals, pending) {
        for item in &items.proposals {
            report.hold(&format!("pending:{}", clean(&item.id).as_str()), pending);
        }
    }
    let rejected = "metrics/rejected-proposals.json";
    if let Some(items) = report.inspect(&v1.stores.rejections, rejected) {
        for item in &items.entries {
            report.hold(&format!("rejected:{}", clean(&item.id).as_str()), rejected);
        }
    }
    for item in lost {
        let file = item.what.split(": ").next().unwrap_or("skills").to_string();
        push_unique(&mut report.unreadable, file.clone());
        push_unique(&mut report.names, file);
    }
    if let Some(overlays) = report.inspect(&v1.stores.overlays, "harness-overlays.json") {
        for row in &overlays.overlays {
            report.hold(&format!("overlay:{}", clean(&row.overlay_id).as_str()), "harness-overlays.json");
        }
    }
    if let Some(catalog) = report.inspect(&v1.stores.tools, "tool-catalog.json") {
        for (index, tool) in catalog.globals.iter().chain(catalog.workspaces.iter().flatten().flat_map(|w| &w.tools)).enumerate() {
            let name = tool.as_ref().and_then(|t| t.id.0.as_deref()).unwrap_or("unknown");
            report.hold(&format!("choice[{index}]:{}", clean(name).as_str()), "tool-catalog.json");
        }
    }
    if let Some(evidence) = report.inspect(&v1.stores.instructions_applied, "instruction-plans/evidence.json") {
        for (index, target) in evidence.targets.iter().enumerate() {
            report.hold(&format!("instruction[{index}]:{}", clean(&target.harness).as_str()), "instruction-plans/evidence.json");
        }
    }
    for (present, name) in [
        (!matches!(v1.stores.overlays, Err(Not::Missing)), "harness-overlays.json"),
        (!matches!(v1.stores.tools, Err(Not::Missing)), "tool-catalog.json"),
        (!matches!(v1.stores.instructions_applied, Err(Not::Missing)), "instruction-plans/evidence.json"),
    ] {
        if present {
            report.hold(name, name);
        }
    }
    Ok(())
}
