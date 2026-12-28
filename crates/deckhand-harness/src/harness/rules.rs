//! User and plugin rules for a harness: minimum version floors, install/update overrides, and status rules.
//!
//! Three security guards hold unconditionally, regardless of Safety Dial (`Level`):
//! 1. **Literal command audit:** `install` and `update` are validated, expanded once with shell quoting, stored verbatim as
//!    `runs_install`/`runs_update`, and recorded in the ledger.
//! 2. **Version pins only tighten:** strict `major.minor.patch` (no leading `v`, each component `0..=999_999`), never below
//!    the adapter's built-in minimum or any active rule for `(harness, row)`. Rechecked at approval.
//! 3. **Status rules only say more:** never downgrade active/waiting/error core status (`working`, `progress`, `waiting`,
//!    `permission`, `question`, `auth`, `error`) to quiet (`idle`, `none`, `done`, `exited`).
//!
//! Precedence: strictest version floor wins, last active command wins, first active status match wins.

use std::collections::BTreeMap;

use deckhand_holder_wire::ChildKey;
use deckhand_protocol::{
    activity::{ActivityState, Screen},
    caller::Caller,
    command::{
        agents::{AgentRuleApprove, AgentRuleList, AgentRuleListReply, AgentRuleReject, AgentRuleRemove, AgentRuleReply, AgentRuleRow, AgentRuleSet, StatusRule},
        desk::Done,
        library::LedgerKind,
    },
    error::{ErrorCode, Refusal},
    id::{AgentId, PluginId, RuleId, SandboxId},
    policy::Level,
    text::{HarnessId, Line, Wall},
    version::Release,
};
use serde::{Deserialize, Serialize};

use super::{Harnesses, adapter, find, install};
use crate::{
    activity,
    engine::{Cx, Handle, Outcome},
    ledger,
    limits::{PLUGIN_RULES_MAX, RULE_CMD_BYTES_MAX, RULE_PATTERN_BYTES_MAX, RULE_STATUS_MAX, RULES_PER_OWNER_MAX, USER_RULES_MAX},
    model::Model,
    policy::Policy,
    terminal,
};

const ROW_BYTES_MAX: usize = 128;
const SEMVER_PART_MAX: u32 = 999_999;
const STATUS_SAMPLE_BYTES_MAX: usize = 4096;

/// Active or attention-requiring statuses that a rule may never silence.
const ACTIVE_STATUSES: &[&str] = &["working", "progress", "waiting", "permission", "question", "auth", "error"];
/// Quiet statuses that may never replace an active/waiting/error status.
const QUIET_STATUSES: &[&str] = &["idle", "none", "done", "exited"];
/// All valid target statuses a `StatusRule.means` may name (`none` is forbidden).
const VALID_TARGET_STATUSES: &[&str] = &["working", "progress", "waiting", "permission", "question", "auth", "error", "idle", "done", "exited"];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct Rule {
    /// Monotonic insertion order, so precedence ("last command", "first match") is deterministic across restarts.
    #[serde(default)]
    seq: u64,
    harness: HarnessId,
    row: Line,
    pending: bool,
    by: Caller,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    min_version: Option<Line>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    install: Option<Line>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    update: Option<Line>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    runs_install: Option<Line>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    runs_update: Option<Line>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    status: Vec<StatusRule>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    why: Option<Line>,
    created: Wall,
}

impl Rule {
    fn to_row(&self, rule: RuleId) -> AgentRuleRow {
        AgentRuleRow {
            rule,
            harness: self.harness.clone(),
            row: self.row.clone(),
            pending: self.pending,
            status: self.status.clone(),
            by: self.by.clone(),
            min_version: self.min_version.clone(),
            install: self.install.clone(),
            update: self.update.clone(),
            runs_install: self.runs_install.clone(),
            runs_update: self.runs_update.clone(),
            why: self.why.clone(),
            created: Some(self.created),
        }
    }
}

/// Distinct owner identity: owner kind always matters, even for a plugin named `"user"`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Owner {
    User,
    Plugin(PluginId),
    Script,
    Agent(AgentId),
    Sandbox(SandboxId),
    Other,
}

fn owner_of(caller: &Caller) -> Owner {
    match caller {
        Caller::UserHere {} | Caller::Core {} => Owner::User,
        Caller::Plugin { plugin } => Owner::Plugin(plugin.clone()),
        Caller::Script {} => Owner::Script,
        Caller::Agent { agent, .. } => Owner::Agent(*agent),
        Caller::Sandboxed { sandbox, .. } => Owner::Sandbox(*sandbox),
        Caller::UserInBrowser { .. } | Caller::UserElsewhere { .. } | Caller::App { .. } | Caller::TabHost { .. } => Owner::Other,
    }
}

fn is_user_owner(caller: &Caller) -> bool {
    matches!(owner_of(caller), Owner::User)
}

fn bad(message: impl Into<String>) -> Refusal {
    Refusal::new(ErrorCode::BadArguments, message)
}

/// Strict `major.minor.patch`: no leading `v`, three numeric components each `0..=999_999` (<= 6 digits).
pub(super) fn parse_semver(raw: &str) -> Option<(Release, String)> {
    let s = raw.trim();
    if s.is_empty() || s.len() > 64 {
        return None;
    }
    let mut parts = s.split('.');
    let [a, b, c] = [parts.next()?, parts.next()?, parts.next()?];
    if parts.next().is_some() {
        return None;
    }
    let parse_part = |seg: &str| -> Option<u32> {
        if seg.is_empty() || seg.len() > 6 || !seg.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        seg.parse::<u32>().ok().filter(|&n| n <= SEMVER_PART_MAX)
    };
    let (major, minor, patch) = (parse_part(a)?, parse_part(b)?, parse_part(c)?);
    let release = Release { major, minor, patch };
    Some((release, format!("{major}.{minor}.{patch}")))
}

fn has_control(text: &str) -> bool {
    text.bytes().any(|b| b < 0x20 || b == 0x7f)
}

fn validate_row(raw: &Line) -> Result<Line, Refusal> {
    let trimmed = raw.as_str().trim();
    if trimmed.is_empty() || trimmed.len() > ROW_BYTES_MAX {
        return Err(bad(format!("Harness rule row must be 1..={ROW_BYTES_MAX} non-empty bytes.")));
    }
    if has_control(trimmed) {
        return Err(bad("Harness rule row contains forbidden control characters."));
    }
    Line::new(trimmed).map_err(|_| bad("Harness rule row is invalid."))
}

fn validate_and_expand_cmd(kind: &str, raw: Option<&Line>, harness: &HarnessId, program: &str, row: &str, detected_bin: Option<&str>) -> Result<(Option<Line>, Option<Line>), Refusal> {
    let Some(raw) = raw else { return Ok((None, None)) };
    let text = raw.as_str();
    if text.len() > RULE_CMD_BYTES_MAX {
        return Err(bad(format!("{kind} command exceeds {RULE_CMD_BYTES_MAX} byte limit.")));
    }
    if has_control(text) {
        return Err(bad(format!("{kind} command contains forbidden control characters.")));
    }
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err(bad(format!("{kind} command cannot be blank.")));
    }
    let expanded = expand_template(trimmed, harness.as_str(), program, row, detected_bin.unwrap_or(program))?;
    if expanded.len() > RULE_CMD_BYTES_MAX || has_control(&expanded) {
        return Err(bad(format!("Expanded {kind} command exceeds {RULE_CMD_BYTES_MAX} byte limit.")));
    }
    let given = Line::new(trimmed).map_err(|_| bad(format!("Invalid {kind} command.")))?;
    let runs = Line::new(&expanded).map_err(|_| bad(format!("Invalid expanded {kind} command.")))?;
    Ok((Some(given), Some(runs)))
}

/// Expands known `{...}` placeholders deterministically once with shell-safe quoting; rejects unknown or unclosed placeholders.
fn expand_template(template: &str, harness: &str, program: &str, row: &str, bin: &str) -> Result<String, Refusal> {
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        let Some(close) = after.find('}') else {
            return Err(bad("Command template contains an unclosed `{` placeholder."));
        };
        let key = &after[..close];
        let replacement = match key {
            "harness" => harness,
            "program" => program,
            "row" => row,
            "bin" => bin,
            other => return Err(bad(format!("Unknown template placeholder `{{{other}}}` in rule command."))),
        };
        out.push_str(&install::quote(replacement));
        rest = &after[close + 1..];
    }
    out.push_str(rest);
    Ok(out)
}

fn validate_status_rules(rules: Option<&[StatusRule]>) -> Result<Vec<StatusRule>, Refusal> {
    let Some(rules) = rules else { return Ok(vec![]) };
    if rules.len() > RULE_STATUS_MAX {
        return Err(bad(format!("Status rules exceed limit ({RULE_STATUS_MAX}).")));
    }
    let mut cleaned = Vec::with_capacity(rules.len());
    for item in rules {
        let pattern = item.pattern.as_str().trim();
        if pattern.is_empty() || pattern.len() > RULE_PATTERN_BYTES_MAX {
            return Err(bad(format!("Status rule pattern must be 1..={RULE_PATTERN_BYTES_MAX} non-empty bytes.")));
        }
        if has_control(pattern) {
            return Err(bad("Status rule pattern contains control characters."));
        }
        let means = item.means.as_str().trim();
        if !VALID_TARGET_STATUSES.contains(&means) {
            return Err(bad(format!("Invalid status rule target `{means}`.")));
        }
        cleaned.push(StatusRule { pattern: Line::new(pattern).map_err(|_| bad("Invalid status rule pattern."))?, means: Line::new(means).map_err(|_| bad("Invalid status rule target."))? });
    }
    Ok(cleaned)
}

fn check_version_pin(model: &Model, harness: &HarnessId, row: &str, proposed_raw: Option<&Line>) -> Result<Option<Line>, Refusal> {
    let Some(proposed_raw) = proposed_raw else { return Ok(None) };
    let (proposed, canonical) = parse_semver(proposed_raw.as_str()).ok_or_else(|| bad(format!("Invalid semver min_version `{}` (expected major.minor.patch without leading v).", proposed_raw)))?;

    if let Ok(adapter) = adapter::of(model, harness)
        && let Some(builtin) = adapter.facts().ways.iter().map(|way| way.from).min()
        && proposed < builtin
    {
        return Err(bad(format!("Version pin may only tighten; cannot loosen below built-in {}.{}.{}.", builtin.major, builtin.minor, builtin.patch)));
    }
    for (_, existing) in model[Harnesses].rules.iter() {
        if existing.pending || existing.harness != *harness || existing.row.as_str() != row {
            continue;
        }
        if let Some(pin) = existing.min_version.as_ref().and_then(|v| parse_semver(v.as_str())).map(|(r, _)| r)
            && proposed < pin
        {
            return Err(bad(format!("Version pin may only tighten; cannot loosen below active rule pin {}.{}.{}.", pin.major, pin.minor, pin.patch)));
        }
    }
    Ok(Some(Line::cleaned(&canonical)))
}

fn check_capacity(model: &Model, caller: &Caller) -> Result<(), Refusal> {
    let owner = owner_of(caller);
    if owner == Owner::User {
        let user_total = model[Harnesses].rules.iter().filter(|(_, rule)| is_user_owner(&rule.by)).count();
        if user_total >= USER_RULES_MAX {
            return Err(Refusal::new(ErrorCode::Busy, format!("User harness rule limit reached ({USER_RULES_MAX}).")));
        }
        return Ok(());
    }
    let mut non_user_total = 0;
    let mut owner_total = 0;
    for (_, rule) in model[Harnesses].rules.iter() {
        let existing = owner_of(&rule.by);
        if existing != Owner::User {
            non_user_total += 1;
            if existing == owner {
                owner_total += 1;
            }
        }
    }
    if owner_total >= RULES_PER_OWNER_MAX {
        return Err(Refusal::new(ErrorCode::Busy, format!("Per-owner harness rule limit reached ({RULES_PER_OWNER_MAX}).")));
    }
    if non_user_total >= PLUGIN_RULES_MAX {
        return Err(Refusal::new(ErrorCode::Busy, format!("Plugin harness rule limit reached ({PLUGIN_RULES_MAX}).")));
    }
    Ok(())
}

fn next_seq(model: &Model) -> u64 {
    model[Harnesses].rules.iter().map(|(_, rule)| rule.seq).max().unwrap_or(0) + 1
}

fn fresh_rule_id(cx: &mut Cx<'_>) -> RuleId {
    loop {
        let candidate = RuleId::named(&cx.nonce()).expect("a nonce is a valid name");
        if cx.model[Harnesses].rules.get(&candidate).is_none() {
            return candidate;
        }
    }
}

/// Records the mandatory verbatim ledger audit for every rule change.
/// Each literal `runs_install` / `runs_update` command (up to `RULE_CMD_BYTES_MAX` = 512 bytes) is written
/// directly as `what` with zero truncation so no prefix can ever clip the trailing bytes of a valid command.
fn audit_rule_change(cx: &mut Cx<'_>, kind: LedgerKind, verb: &str, id: &RuleId, rule: &Rule) {
    let mut wrote = false;
    if let Some(cmd) = &rule.runs_install {
        let action = Line::cleaned(&format!("{verb} harness rule install ({id} {}/{})", rule.harness, rule.row));
        ledger::chosen_for_good(cx, kind, action, cmd.clone());
        wrote = true;
    }
    if let Some(cmd) = &rule.runs_update {
        let action = Line::cleaned(&format!("{verb} harness rule update ({id} {}/{})", rule.harness, rule.row));
        ledger::chosen_for_good(cx, kind, action, cmd.clone());
        wrote = true;
    }
    if !wrote || rule.min_version.is_some() || !rule.status.is_empty() {
        let mut meta = format!("agent.rule {id} ({}/{})", rule.harness, rule.row);
        if let Some(ver) = &rule.min_version {
            meta.push_str(&format!(" min_version={ver}"));
        }
        if !rule.status.is_empty() {
            meta.push_str(&format!(" status_rules={}", rule.status.len()));
        }
        ledger::chosen_for_good(cx, kind, Line::cleaned(&format!("{verb} harness rule")), Line::cleaned(&meta));
    }
}

fn ledger_kind_for(caller: &Caller) -> LedgerKind {
    if matches!(caller, Caller::Plugin { .. }) { LedgerKind::Plugin } else { LedgerKind::Settings }
}

// ---- command handlers

impl Handle<Harnesses> for AgentRuleList {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<AgentRuleListReply> {
        let mut entries: Vec<(u64, RuleId, &Rule)> = cx.model[Harnesses].rules.iter().map(|(id, rule)| (rule.seq, id.clone(), rule)).collect();
        entries.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        let rules = entries.into_iter().map(|(_, id, rule)| rule.to_row(id)).collect();
        Ok(AgentRuleListReply { rules }.into())
    }
}

impl Handle<Harnesses> for AgentRuleSet {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<AgentRuleReply> {
        let adapter = adapter::of(cx.model, &self.harness)?;
        let row = validate_row(&self.row)?;
        let status = validate_status_rules(self.status.as_deref())?;
        if self.min_version.is_none() && self.install.is_none() && self.update.is_none() && status.is_empty() {
            return Err(bad("agent.rule.set requires at least one of min_version, install, update, or status."));
        }
        let detected_bin = find::installed(cx.model, &self.harness).and_then(|it| it.program).map(|p| String::from(p.at.clone()));
        let (install, runs_install) = validate_and_expand_cmd("install", self.install.as_ref(), &self.harness, adapter.facts().program, row.as_str(), detected_bin.as_deref())?;
        let (update, runs_update) = validate_and_expand_cmd("update", self.update.as_ref(), &self.harness, adapter.facts().program, row.as_str(), detected_bin.as_deref())?;

        check_capacity(cx.model, cx.caller)?;
        let min_version = check_version_pin(cx.model, &self.harness, row.as_str(), self.min_version.as_ref())?;

        let pending = !is_user_owner(cx.caller) && cx.model[Policy].everywhere().level != Level::Free;
        let id = fresh_rule_id(cx);
        let rule = Rule {
            seq: next_seq(cx.model),
            harness: self.harness,
            row,
            pending,
            by: cx.caller.clone(),
            min_version,
            install,
            update,
            runs_install,
            runs_update,
            status,
            why: self.why,
            created: cx.now().wall,
        };
        let verb = if pending { "proposed" } else { "set" };
        audit_rule_change(cx, ledger_kind_for(cx.caller), verb, &id, &rule);
        cx.model[Harnesses].rules.insert(id.clone(), rule);
        Ok(AgentRuleReply { rule: id, pending }.into())
    }
}

impl Handle<Harnesses> for AgentRuleApprove {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let existing = cx.model[Harnesses].rules.get(&self.rule).cloned().ok_or_else(|| Refusal::new(ErrorCode::NotFound, format!("Unknown harness rule `{}`.", self.rule)))?;
        if !existing.pending {
            return Err(Refusal::new(ErrorCode::NotNow, format!("Harness rule `{}` is not pending approval.", self.rule)));
        }
        // Recheck adapter and Guard 2 on approval in case another rule tightened the floor while this one waited.
        adapter::of(cx.model, &existing.harness)?;
        let canonical = check_version_pin(cx.model, &existing.harness, existing.row.as_str(), existing.min_version.as_ref())?;

        let entry = cx.model[Harnesses].rules.change(&self.rule).expect("checked above");
        entry.pending = false;
        entry.min_version = canonical;
        let approved = entry.clone();
        audit_rule_change(cx, LedgerKind::Settings, "approved", &self.rule, &approved);
        Ok(Done {}.into())
    }
}

impl Handle<Harnesses> for AgentRuleReject {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let existing = cx.model[Harnesses].rules.get(&self.rule).cloned().ok_or_else(|| Refusal::new(ErrorCode::NotFound, format!("Unknown harness rule `{}`.", self.rule)))?;
        if !existing.pending {
            return Err(Refusal::new(ErrorCode::NotNow, format!("Harness rule `{}` is not pending approval.", self.rule)));
        }
        cx.model[Harnesses].rules.remove(&self.rule);
        audit_rule_change(cx, LedgerKind::Settings, "rejected", &self.rule, &existing);
        Ok(Done {}.into())
    }
}

impl Handle<Harnesses> for AgentRuleRemove {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let existing = cx.model[Harnesses].rules.get(&self.rule).cloned().ok_or_else(|| Refusal::new(ErrorCode::NotFound, format!("Unknown harness rule `{}`.", self.rule)))?;
        if !is_user_owner(cx.caller) && owner_of(cx.caller) != owner_of(&existing.by) {
            return Err(Refusal::new(ErrorCode::UserOnly, "You may only remove harness rules that you added."));
        }
        cx.model[Harnesses].rules.remove(&self.rule);
        audit_rule_change(cx, ledger_kind_for(cx.caller), "removed", &self.rule, &existing);
        Ok(Done {}.into())
    }
}

// ---- evaluation & lifecycle helpers

fn active_in_order<'a>(model: &'a Model, harness: &HarnessId) -> Vec<&'a Rule> {
    let mut rules: Vec<&Rule> = model[Harnesses].rules.iter().filter_map(|(_, r)| (!r.pending && r.harness == *harness).then_some(r)).collect();
    rules.sort_by_key(|r| r.seq);
    rules
}

/// Strictest active minimum version floor across all active rules for `(harness, row)`.
pub fn effective_min_version(model: &Model, harness: &HarnessId, row: &str) -> Option<Release> {
    active_in_order(model, harness).into_iter().filter(|r| r.row.as_str() == row).filter_map(|r| parse_semver(r.min_version.as_ref()?.as_str()).map(|(v, _)| v)).max()
}

/// Last active approved literal install command for `(harness, row)`.
pub fn effective_install<'a>(model: &'a Model, harness: &HarnessId, row: &str) -> Option<&'a str> {
    active_in_order(model, harness).into_iter().rev().filter(|r| r.row.as_str() == row).find_map(|r| r.runs_install.as_ref().map(Line::as_str))
}

/// Last active approved literal update command for `(harness, row)`.
pub fn effective_update<'a>(model: &'a Model, harness: &HarnessId, row: &str) -> Option<&'a str> {
    active_in_order(model, harness).into_iter().rev().filter(|r| r.row.as_str() == row).find_map(|r| r.runs_update.as_ref().map(Line::as_str))
}

/// Evaluates active status rules for `harness` against `sample_text` (first substring match wins).
/// Guard 3 (unconditional): never downgrades an active/waiting/error `core_status` to idle/none/done/exited.
pub fn eval_status<'a>(model: &'a Model, harness: &HarnessId, core_status: &str, sample_text: &str) -> Option<&'a str> {
    if sample_text.is_empty() {
        return None;
    }
    for rule in active_in_order(model, harness) {
        for status in &rule.status {
            let pat = status.pattern.as_str();
            if pat.is_empty() || !sample_text.contains(pat) {
                continue;
            }
            let target = status.means.as_str();
            if ACTIVE_STATUSES.contains(&core_status) && QUIET_STATUSES.contains(&target) {
                return None;
            }
            return Some(target);
        }
    }
    None
}

/// Immediately removes every rule owned by `plugin` (pending or active).
pub fn deactivate_plugin(cx: &mut Cx<'_>, plugin: &PluginId) -> usize {
    let target = Owner::Plugin(plugin.clone());
    let ids: Vec<RuleId> = cx.model[Harnesses].rules.iter().filter(|&(_, rule)| owner_of(&rule.by) == target).map(|(id, _)| id.clone()).collect();
    let count = ids.len();
    for id in ids {
        cx.model[Harnesses].rules.remove(&id);
    }
    count
}

/// Immediately removes every rule owned by any plugin (pending or active).
pub fn deactivate_all_plugins(cx: &mut Cx<'_>) -> usize {
    let ids: Vec<RuleId> = cx.model[Harnesses].rules.iter().filter(|&(_, rule)| matches!(owner_of(&rule.by), Owner::Plugin(_))).map(|(id, _)| id.clone()).collect();
    let count = ids.len();
    for id in ids {
        cx.model[Harnesses].rules.remove(&id);
    }
    count
}

fn core_status_of(state: &ActivityState) -> &'static str {
    match state {
        ActivityState::Working(_) | ActivityState::WaitingOnBackground(_) => "working",
        ActivityState::NeedsUser(_) => "waiting",
        ActivityState::Idle(_) | ActivityState::Parked(_) => "idle",
        ActivityState::Exited(_) => "exited",
        ActivityState::NotStarted(_) | ActivityState::Unknown(_) => "none",
    }
}

fn screen_for_status(target: &str) -> Option<Screen> {
    match target {
        "working" | "progress" => Some(Screen::Working),
        "waiting" | "permission" | "question" | "auth" | "error" => Some(Screen::Waiting),
        "idle" | "done" | "exited" => Some(Screen::Idle),
        _ => None,
    }
}

/// Evaluates active status rules against live terminal output for the agent running on `child`.
pub(super) fn on_terminal_output(cx: &mut Cx<'_>, child: ChildKey) {
    if !cx.model[Harnesses].rules.iter().any(|(_, r)| !r.pending && !r.status.is_empty()) {
        return;
    }
    let Some(sample) = terminal::recent_text(cx.model, child, STATUS_SAMPLE_BYTES_MAX) else { return };
    if sample.is_empty() {
        return;
    }
    let _ = activity::screen(cx, child, |model, agent| {
        let started = super::started(model, agent)?;
        let core_status = activity::does(model, agent).map_or("none", |(state, _)| core_status_of(&state));
        let target = eval_status(model, &started.harness, core_status, &sample)?;
        screen_for_status(target)
    });
}

pub(super) fn check(model: &Model) {
    let mut user_count = 0usize;
    let mut non_user_count = 0usize;
    let mut per_owner: BTreeMap<Owner, usize> = BTreeMap::new();
    for (id, rule) in model[Harnesses].rules.iter() {
        assert!(!rule.row.as_str().trim().is_empty() && rule.row.as_str().len() <= ROW_BYTES_MAX && !has_control(rule.row.as_str()), "invalid rule row for {id}");
        assert!(rule.min_version.is_some() || rule.install.is_some() || rule.update.is_some() || !rule.status.is_empty(), "empty rule {id}");
        if let Some(ver) = &rule.min_version {
            let (parsed, canon) = parse_semver(ver.as_str()).unwrap_or_else(|| panic!("invalid stored semver {ver} in {id}"));
            assert_eq!(ver.as_str(), canon, "non-canonical semver in {id}");
            if !rule.pending
                && let Ok(adapter) = adapter::of(model, &rule.harness)
                && let Some(builtin) = adapter.facts().ways.iter().map(|w| w.from).min()
            {
                assert!(parsed >= builtin, "active rule {id} loosens below built-in floor");
            }
        }
        assert_eq!(rule.install.is_some(), rule.runs_install.is_some(), "install expansion mismatch in {id}");
        assert_eq!(rule.update.is_some(), rule.runs_update.is_some(), "update expansion mismatch in {id}");
        for cmd in [rule.install.as_ref(), rule.runs_install.as_ref(), rule.update.as_ref(), rule.runs_update.as_ref()].into_iter().flatten() {
            assert!(!cmd.as_str().trim().is_empty() && cmd.as_str().len() <= RULE_CMD_BYTES_MAX && !has_control(cmd.as_str()), "invalid rule cmd in {id}");
        }
        assert!(rule.status.len() <= RULE_STATUS_MAX, "too many status rules in {id}");
        for s in &rule.status {
            assert!(!s.pattern.as_str().trim().is_empty() && s.pattern.as_str().len() <= RULE_PATTERN_BYTES_MAX && !has_control(s.pattern.as_str()), "invalid status pattern in {id}");
            assert!(VALID_TARGET_STATUSES.contains(&s.means.as_str()), "invalid status target in {id}");
        }
        let owner = owner_of(&rule.by);
        if owner == Owner::User {
            assert!(!rule.pending, "user rule {id} must never be pending");
            user_count += 1;
        } else {
            non_user_count += 1;
            *per_owner.entry(owner).or_default() += 1;
        }
    }
    assert!(user_count <= USER_RULES_MAX, "user rules {user_count} exceed {USER_RULES_MAX}");
    assert!(non_user_count <= PLUGIN_RULES_MAX, "non-user rules {non_user_count} exceed {PLUGIN_RULES_MAX}");
    for (owner, count) in per_owner {
        assert!(count <= RULES_PER_OWNER_MAX, "rules for {owner:?} ({count}) exceed {RULES_PER_OWNER_MAX}");
    }
}
