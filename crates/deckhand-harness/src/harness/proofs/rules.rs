//! Contract proofs for `agent.capabilities` and `agent.rule.{list,set,approve,reject,remove}`.

use deckhand_protocol::{
    command::{
        agents::{AgentCapabilities, AgentRuleApprove, AgentRuleList, AgentRuleReject, AgentRuleRemove, AgentRuleSet, StatusRule, Support},
        desk::PolicySet,
    },
    error::ErrorCode,
    plugin::PluginCapability,
    policy::{Level, PolicyChange, PolicyPreset},
    text::{HarnessId, Line},
    version::Release,
    which::{Place as At, Yes},
};

use super::{
    chosen::{a_project, does},
    *,
};
use crate::{
    engine::testing::Ends,
    limits::{PLUGIN_RULES_MAX, RULE_CMD_BYTES_MAX, RULE_PATTERN_BYTES_MAX, RULE_STATUS_MAX, RULES_PER_OWNER_MAX, USER_RULES_MAX},
};

fn hid(name: &str) -> HarnessId {
    name.parse().unwrap()
}

fn rule_set(harness: &str, row: &str) -> AgentRuleSet {
    AgentRuleSet { harness: hid(harness), row: line(row), min_version: None, install: None, update: None, status: None, why: None }
}

#[test]
fn agent_capabilities_reports_adapters_and_refuses_unknown_or_unauthorized() {
    let (mut desk, mut window) = a_project();

    // All adapters listed when harness is omitted.
    let all = does(&mut desk, &mut window, AgentCapabilities { harness: None }).unwrap();
    let ids: Vec<&str> = all.harnesses.iter().map(|row| row.harness.as_str()).collect();
    assert_eq!(ids, ["scripted", "silent", "shares"]);

    let scripted = all.harnesses.iter().find(|r| r.harness.as_str() == "scripted").unwrap();
    assert_eq!(scripted.name.as_str(), "Scripted");
    assert!(!scripted.installed);
    assert!(scripted.terminals);
    assert_eq!(scripted.can.get("goes_on"), Some(&Support::Yes));
    assert_eq!(scripted.can.get("thinking"), Some(&Support::No));
    assert_eq!(scripted.can.get("accounts"), Some(&Support::Yes));
    assert_eq!(scripted.models, None);

    // Single harness query.
    let one = does(&mut desk, &mut window, AgentCapabilities { harness: Some(hid("shares")) }).unwrap();
    assert_eq!(one.harnesses.len(), 1);
    assert_eq!(one.harnesses[0].can.get("thinking"), Some(&Support::Yes));

    // Unknown harness refused.
    let err = does(&mut desk, &mut window, AgentCapabilities { harness: Some(hid("unknown")) }).unwrap_err();
    assert_eq!(err.code(), ErrorCode::Unsupported);

    // Plugin with ReadState allowed; plugin without ReadState refused.
    let mut reader = desk.plugin("reader", &[PluginCapability::ReadState]);
    let mut mute = desk.plugin("mute", &[PluginCapability::Display]);
    assert!(does(&mut desk, &mut reader, AgentCapabilities { harness: None }).is_ok());
    assert_eq!(does(&mut desk, &mut mute, AgentCapabilities { harness: None }).unwrap_err().code(), ErrorCode::UserOnly);
}

#[test]
fn guards_enforce_literal_commands_tighten_only_versions_and_never_silence_active_status() {
    let (mut desk, mut window) = a_project();
    let mut plugin = desk.plugin("helper", &[PluginCapability::HarnessRules]);

    // Empty change refused.
    assert_eq!(does(&mut desk, &mut window, rule_set("scripted", "scripted")).unwrap_err().code(), ErrorCode::BadArguments);
    // Unknown harness refused.
    assert_eq!(does(&mut desk, &mut window, AgentRuleSet { min_version: Some(line("2.0.0")), ..rule_set("unknown", "row") }).unwrap_err().code(), ErrorCode::Unsupported);

    // Guard 1: template expansion, shell quoting, unknown/unclosed placeholders, control characters.
    let bad_placeholder = AgentRuleSet { install: Some(line("npm i {unknown}")), ..rule_set("scripted", "scripted") };
    assert_eq!(does(&mut desk, &mut window, bad_placeholder).unwrap_err().code(), ErrorCode::BadArguments);
    let unclosed = AgentRuleSet { install: Some(line("npm i {bin")), ..rule_set("scripted", "scripted") };
    assert_eq!(does(&mut desk, &mut window, unclosed).unwrap_err().code(), ErrorCode::BadArguments);

    let expanded = does(
        &mut desk,
        &mut window,
        AgentRuleSet { install: Some(line("install {harness} {program} {bin} {row}")), update: Some(line("update {bin}")), why: Some(line("pin command")), ..rule_set("scripted", "my row") },
    )
    .unwrap();
    assert!(!expanded.pending, "local user rules activate immediately");

    let list = does(&mut desk, &mut window, AgentRuleList {}).unwrap();
    assert_eq!(list.rules.len(), 1);
    assert_eq!(list.rules[0].runs_install.as_ref().map(Line::as_str), Some("install scripted scripted scripted 'my row'"));
    assert_eq!(list.rules[0].runs_update.as_ref().map(Line::as_str), Some("update scripted"));
    assert_eq!(effective_install(desk.model(), &hid("scripted"), "my row"), Some("install scripted scripted scripted 'my row'"));
    assert_eq!(effective_update(desk.model(), &hid("scripted"), "my row"), Some("update scripted"));

    // Last active command wins.
    let second_cmd = does(&mut desk, &mut window, AgentRuleSet { install: Some(line("second-install {program}")), ..rule_set("scripted", "my row") }).unwrap();
    assert_ne!(expanded.rule, second_cmd.rule);
    assert_eq!(effective_install(desk.model(), &hid("scripted"), "my row"), Some("second-install scripted"));

    // Guard 2: strict semver (no leading v, 3 components <= 999999) and tighten-only.
    for bad_ver in ["v2.0.0", "2.0", "2.0.0.1", "2.0.0-beta", "1000000.0.0", "0.9.0"] {
        let req = AgentRuleSet { min_version: Some(line(bad_ver)), ..rule_set("scripted", "scripted") };
        assert_eq!(does(&mut desk, &mut window, req).unwrap_err().code(), ErrorCode::BadArguments, "bad version {bad_ver}");
    }
    let pin2 = does(&mut desk, &mut window, AgentRuleSet { min_version: Some(line("02.00.01")), ..rule_set("scripted", "scripted") }).unwrap();
    assert_eq!(effective_min_version(desk.model(), &hid("scripted"), "scripted"), Some(Release { major: 2, minor: 0, patch: 1 }));
    // Cannot loosen below active pin 2.0.1.
    assert_eq!(does(&mut desk, &mut window, AgentRuleSet { min_version: Some(line("2.0.0")), ..rule_set("scripted", "scripted") }).unwrap_err().code(), ErrorCode::BadArguments);

    // Propose -> another rule tightens -> approve must recheck Guard 2 and refuse while preserving pending state!
    let proposed = does(&mut desk, &mut plugin, AgentRuleSet { min_version: Some(line("2.1.0")), ..rule_set("scripted", "scripted") }).unwrap();
    assert!(proposed.pending, "plugin rule waits for approval below Free");
    let tighter = does(&mut desk, &mut window, AgentRuleSet { min_version: Some(line("2.2.0")), ..rule_set("scripted", "scripted") }).unwrap();
    assert!(!tighter.pending);
    assert_eq!(effective_min_version(desk.model(), &hid("scripted"), "scripted"), Some(Release { major: 2, minor: 2, patch: 0 }));

    let before_store = desk.there.0.borrow().store.clone();
    let approve_err = does(&mut desk, &mut window, AgentRuleApprove { rule: proposed.rule.clone() }).unwrap_err();
    assert_eq!(approve_err.code(), ErrorCode::BadArguments);
    assert_eq!(desk.there.0.borrow().store, before_store, "refused approve must preserve store state");
    assert!(does(&mut desk, &mut window, AgentRuleList {}).unwrap().rules.iter().any(|r| r.rule == proposed.rule && r.pending));

    // Guard 3: status rules cannot name `none` or unknown targets, and never silence active/waiting/error statuses.
    for bad_target in ["none", "quiet", "bogus"] {
        let req = AgentRuleSet { status: Some(vec![StatusRule { pattern: line("ok"), means: line(bad_target) }]), ..rule_set("scripted", "scripted") };
        assert_eq!(does(&mut desk, &mut window, req).unwrap_err().code(), ErrorCode::BadArguments, "target {bad_target}");
    }
    does(
        &mut desk,
        &mut window,
        AgentRuleSet {
            status: Some(vec![
                StatusRule { pattern: line("done-banner"), means: line("idle") },
                StatusRule { pattern: line("needs-input"), means: line("waiting") },
                StatusRule { pattern: line("needs-input"), means: line("error") },
            ]),
            ..rule_set("scripted", "scripted")
        },
    )
    .unwrap();
    for active in ["working", "progress", "waiting", "permission", "question", "auth", "error"] {
        assert_eq!(eval_status(desk.model(), &hid("scripted"), active, "done-banner"), None, "must never silence {active}");
    }
    assert_eq!(eval_status(desk.model(), &hid("scripted"), "idle", "done-banner"), Some("idle"));
    assert_eq!(eval_status(desk.model(), &hid("scripted"), "idle", "needs-input"), Some("waiting"), "first substring match wins");
    assert_eq!(eval_status(desk.model(), &hid("scripted"), "working", "needs-input"), Some("waiting"), "active -> waiting is allowed");

    // Cleanup check
    does(&mut desk, &mut window, AgentRuleRemove { rule: pin2.rule }).unwrap();
    assert_eq!(effective_min_version(desk.model(), &hid("scripted"), "scripted"), Some(Release { major: 2, minor: 2, patch: 0 }));
}

#[test]
fn ownership_approval_rejection_free_level_deactivation_and_persistence() {
    let (mut desk, mut window) = a_project();
    let mut plugin_user = desk.plugin("user", &[PluginCapability::HarnessRules]);
    let mut plugin_other = desk.plugin("other", &[PluginCapability::HarnessRules]);
    let mut no_cap = desk.plugin("nocap", &[PluginCapability::ReadState]);

    // Plugin without HarnessRules capability is refused.
    let req = AgentRuleSet { min_version: Some(line("2.0.0")), ..rule_set("scripted", "row") };
    assert_eq!(does(&mut desk, &mut no_cap, req.clone()).unwrap_err().code(), ErrorCode::UserOnly);

    // Local user adds a rule; plugin literally named "user" CANNOT remove it and its own rule is pending!
    let user_rule = does(&mut desk, &mut window, req.clone()).unwrap();
    assert!(!user_rule.pending);
    let spoof_rule = does(&mut desk, &mut plugin_user, AgentRuleSet { min_version: Some(line("2.1.0")), ..rule_set("scripted", "row") }).unwrap();
    assert!(spoof_rule.pending, "plugin named `user` must not bypass approval");
    assert_eq!(does(&mut desk, &mut plugin_user, AgentRuleRemove { rule: user_rule.rule.clone() }).unwrap_err().code(), ErrorCode::UserOnly);
    assert_eq!(does(&mut desk, &mut plugin_other, AgentRuleRemove { rule: spoof_rule.rule.clone() }).unwrap_err().code(), ErrorCode::UserOnly);

    // Trust-root: plugin cannot approve or reject its own rule.
    assert_eq!(does(&mut desk, &mut plugin_user, AgentRuleApprove { rule: spoof_rule.rule.clone() }).unwrap_err().code(), ErrorCode::UserOnly);
    assert_eq!(does(&mut desk, &mut plugin_user, AgentRuleReject { rule: spoof_rule.rule.clone() }).unwrap_err().code(), ErrorCode::UserOnly);

    // Local user approves `spoof_rule`; approving again or rejecting an active rule fails without mutating state.
    does(&mut desk, &mut window, AgentRuleApprove { rule: spoof_rule.rule.clone() }).unwrap();
    assert_eq!(effective_min_version(desk.model(), &hid("scripted"), "row"), Some(Release { major: 2, minor: 1, patch: 0 }));
    assert_eq!(does(&mut desk, &mut window, AgentRuleApprove { rule: spoof_rule.rule.clone() }).unwrap_err().code(), ErrorCode::NotNow);
    assert_eq!(does(&mut desk, &mut window, AgentRuleReject { rule: spoof_rule.rule.clone() }).unwrap_err().code(), ErrorCode::NotNow);

    // Reject removes a pending rule cleanly.
    let to_reject = does(&mut desk, &mut plugin_other, AgentRuleSet { min_version: Some(line("2.5.0")), ..rule_set("scripted", "row") }).unwrap();
    assert!(to_reject.pending);
    does(&mut desk, &mut window, AgentRuleReject { rule: to_reject.rule.clone() }).unwrap();
    assert_eq!(does(&mut desk, &mut window, AgentRuleReject { rule: to_reject.rule }).unwrap_err().code(), ErrorCode::NotFound);

    // Under Level::Free, a plugin rule applies immediately.
    does(&mut desk, &mut window, PolicySet { change: PolicyChange::Preset(PolicyPreset { preset: Level::Free, role: None }), place: At::Default(Yes) }).unwrap();
    let free_rule = does(&mut desk, &mut plugin_other, AgentRuleSet { min_version: Some(line("2.3.0")), ..rule_set("scripted", "row") }).unwrap();
    assert!(!free_rule.pending);
    assert_eq!(effective_min_version(desk.model(), &hid("scripted"), "row"), Some(Release { major: 2, minor: 3, patch: 0 }));

    // Persistence across core restart!
    desk.restart(Ends::Killed);
    let mut window = desk.window();
    let listed = does(&mut desk, &mut window, AgentRuleList {}).unwrap();
    assert_eq!(listed.rules.len(), 3);
    assert_eq!(effective_min_version(desk.model(), &hid("scripted"), "row"), Some(Release { major: 2, minor: 3, patch: 0 }));

    // Deactivating plugin `other` immediately removes only its rules.
    let mut removed = 0;
    desk.does(|cx| removed = deactivate_plugin(cx, &"other".parse().unwrap()));
    assert_eq!(removed, 1);
    assert_eq!(effective_min_version(desk.model(), &hid("scripted"), "row"), Some(Release { major: 2, minor: 1, patch: 0 }));
    assert_eq!(does(&mut desk, &mut window, AgentRuleList {}).unwrap().rules.len(), 2);

    // Plugin can remove its own rule.
    let mut plugin_user = desk.plugin("user", &[PluginCapability::HarnessRules]);
    does(&mut desk, &mut plugin_user, AgentRuleRemove { rule: spoof_rule.rule }).unwrap();
    assert_eq!(does(&mut desk, &mut window, AgentRuleList {}).unwrap().rules.len(), 1);
}

#[test]
pub(super) fn harness_rules_enforce_separate_user_plugin_owner_and_size_limits() {
    let (mut desk, mut window) = a_project();

    // Command byte limit (512 ok, expanded > 512 refused even when template fits in a Line).
    let ok_cmd = "a".repeat(RULE_CMD_BYTES_MAX);
    let too_long_cmd = format!("{}{{row}}", "a".repeat(RULE_CMD_BYTES_MAX - 9));
    assert_eq!(does(&mut desk, &mut window, AgentRuleSet { install: Some(line(&too_long_cmd)), ..rule_set("scripted", "long-row-name") }).unwrap_err().code(), ErrorCode::BadArguments);
    let cmd_rule = does(&mut desk, &mut window, AgentRuleSet { install: Some(line(&ok_cmd)), ..rule_set("scripted", "cmd") }).unwrap();
    does(&mut desk, &mut window, AgentRuleRemove { rule: cmd_rule.rule }).unwrap();

    // Status rule count limit (16 ok, 17 refused) & pattern byte limit (128 ok, 129 refused).
    let ok_pat = "p".repeat(RULE_PATTERN_BYTES_MAX);
    let too_long_pat = "p".repeat(RULE_PATTERN_BYTES_MAX + 1);
    assert_eq!(
        does(&mut desk, &mut window, AgentRuleSet { status: Some(vec![StatusRule { pattern: line(&too_long_pat), means: line("waiting") }]), ..rule_set("scripted", "st") }).unwrap_err().code(),
        ErrorCode::BadArguments
    );
    let too_many_status: Vec<_> = (0..=RULE_STATUS_MAX).map(|i| StatusRule { pattern: line(&format!("pat-{i}")), means: line("waiting") }).collect();
    assert_eq!(does(&mut desk, &mut window, AgentRuleSet { status: Some(too_many_status), ..rule_set("scripted", "st") }).unwrap_err().code(), ErrorCode::BadArguments);
    let max_status: Vec<_> = (0..RULE_STATUS_MAX).map(|i| StatusRule { pattern: line(if i == 0 { &ok_pat } else { "x" }), means: line("waiting") }).collect();
    let st_rule = does(&mut desk, &mut window, AgentRuleSet { status: Some(max_status), ..rule_set("scripted", "st") }).unwrap();
    does(&mut desk, &mut window, AgentRuleRemove { rule: st_rule.rule }).unwrap();

    // Plugin pool: 4 plugins * 16 = 64 plugin rules; 17th for one plugin refused; 65th overall refused.
    for p in 0..4 {
        let mut plug = desk.plugin(&format!("plug-{p}"), &[PluginCapability::HarnessRules]);
        for i in 0..RULES_PER_OWNER_MAX {
            let req = AgentRuleSet { install: Some(line(&format!("echo {p}-{i}"))), ..rule_set("scripted", "pool") };
            assert!(does(&mut desk, &mut plug, req).is_ok());
        }
        let extra = AgentRuleSet { install: Some(line("echo over")), ..rule_set("scripted", "pool") };
        assert_eq!(does(&mut desk, &mut plug, extra).unwrap_err().code(), ErrorCode::Busy, "per-owner limit");
    }
    assert_eq!(4 * RULES_PER_OWNER_MAX, PLUGIN_RULES_MAX);
    let mut fifth = desk.plugin("plug-4", &[PluginCapability::HarnessRules]);
    assert_eq!(does(&mut desk, &mut fifth, AgentRuleSet { install: Some(line("echo over-pool")), ..rule_set("scripted", "pool") }).unwrap_err().code(), ErrorCode::Busy, "plugin pool limit");

    // User pool is completely separate: 64 user rules still succeed even while plugin pool is full!
    for i in 0..USER_RULES_MAX {
        let req = AgentRuleSet { install: Some(line(&format!("echo u-{i}"))), ..rule_set("scripted", "user-pool") };
        assert!(does(&mut desk, &mut window, req).is_ok());
    }
    assert_eq!(does(&mut desk, &mut window, AgentRuleSet { install: Some(line("echo u-over")), ..rule_set("scripted", "user-pool") }).unwrap_err().code(), ErrorCode::Busy, "user pool limit");
}

#[test]
fn regression_ledger_audit_preserves_complete_512_byte_command() {
    use deckhand_protocol::command::library::LedgerList;

    let (mut desk, mut window) = a_project();
    let tail_i = "END_INSTALL_512";
    let install_cmd = format!("{}{tail_i}", "a".repeat(RULE_CMD_BYTES_MAX - tail_i.len()));
    let tail_u = "END_UPDATE_512";
    let update_cmd = format!("{}{tail_u}", "b".repeat(RULE_CMD_BYTES_MAX - tail_u.len()));
    assert_eq!(install_cmd.len(), RULE_CMD_BYTES_MAX);
    assert_eq!(update_cmd.len(), RULE_CMD_BYTES_MAX);

    does(&mut desk, &mut window, AgentRuleSet { install: Some(line(&install_cmd)), update: Some(line(&update_cmd)), ..rule_set("scripted", "scripted") }).unwrap();

    let ledger = does(&mut desk, &mut window, LedgerList { kind: None, limit: None, after: None }).unwrap();
    for (label, expected) in [("install", &install_cmd), ("update", &update_cmd)] {
        assert!(
            ledger.changes.iter().any(|row| row.path.as_str() == expected.as_str() || row.summary.as_ref().is_some_and(|s| s.as_str() == expected.as_str())),
            "complete 512-byte {label} command must be preserved verbatim in ledger without truncation; got: {:?}",
            ledger.changes.iter().map(|r| (&r.action, &r.path, &r.summary)).collect::<Vec<_>>()
        );
    }
}

#[test]
fn regression_approved_min_version_rule_enforced_by_launch_select() {
    let (mut desk, mut window) = a_project();
    let mut w = wish(1, Talk::New);
    w.project = None;
    w.folder = place("/w/site");
    let mut s = saw(2, &w);
    // Align `s.looked` with the desk's actual `looks`.
    s.looked = desk.tries(|cx| looks(cx, &w)).unwrap();

    // Baseline: version 2.0.0 launches fine.
    assert!(desk.tries(|cx| effective_launch(cx, &w, &s)).is_ok());

    // Pin min_version to 3.0.0 (> installed 2.0.0) and set a literal install command via an active rule.
    does(&mut desk, &mut window, AgentRuleSet { min_version: Some(line("3.0.0")), install: Some(line("brew install {program}")), ..rule_set("scripted", "scripted") }).unwrap();

    let err = desk.tries(|cx| effective_launch(cx, &w, &s)).unwrap_err();
    assert_eq!(err.code(), ErrorCode::NotInstalled, "approved min_version rule must block launching older binary");

    // StartView must surface the active rule's literal install command for the missing harness.
    desk.does(looks_anew);
    super::login::goes_on(&mut desk);
    let start = in_start(&See { model: desk.model(), who: &super::chosen::HERE, client: None }).expect("StartView");
    let row = start.everywhere.iter().find(|r| r.harness.as_str() == "scripted").expect("scripted row");
    assert_eq!(row.state, deckhand_protocol::view::StartState::Missing);
    let offer = row.install.as_ref().expect("install offer from active rule");
    assert!(!offer.update && !offer.runs_here);
    assert_eq!(offer.command.as_str(), "brew install scripted");
}

#[test]
fn regression_live_terminal_output_triggers_status_rules_and_guard3() {
    use deckhand_protocol::{
        activity::{ActivityState, Seen},
        agent::{Fact, TurnBeganFact},
    };

    let (mut desk, mut window) = a_project();
    does(
        &mut desk,
        &mut window,
        AgentRuleSet {
            status: Some(vec![StatusRule { pattern: line("APPROVE_ACTION?"), means: line("waiting") }, StatusRule { pattern: line("ALL_QUIET"), means: line("idle") }]),
            ..rule_set("scripted", "scripted")
        },
    )
    .unwrap();

    // Start a real agent terminal on `scripted` and put it into Working.
    let mut w = wish(1, Talk::New);
    w.project = None;
    w.folder = place("/w/site");
    let child = runs(&mut desk, &w);
    desk.holder(|holder| holder.reads_confirms());
    desk.does(|cx| {
        let _ = activity::saw(cx, agent(1), child, Seen { began: None, conversation: None, facts: vec![Fact::TurnBegan(TurnBeganFact::of("working"))] });
    });
    let working_state = activity::does(desk.model(), agent(1)).unwrap().0;
    assert!(matches!(working_state, ActivityState::Working(_)), "precondition: working, got {working_state:?}");

    // Live output matching the "idle" rule while Working -> Guard 3 refuses to silence Working!
    desk.holder(|holder| {
        holder.prints(child, b"ALL_QUIET\r\n");
        holder.sends(child)
    });
    let after = activity::does(desk.model(), agent(1)).unwrap().0;
    assert!(matches!(after, ActivityState::Working(_)), "Guard 3 must never downgrade Working to Idle; got {after:?}");

    // Live output matching the "waiting" rule -> status rule transitions agent to NeedsUser!
    desk.holder(|holder| {
        holder.prints(child, b"Running step...\r\nAPPROVE_ACTION?\r\n");
        holder.sends(child)
    });
    let (state, _) = activity::does(desk.model(), agent(1)).expect("agent activity");
    assert!(matches!(state, ActivityState::NeedsUser(_)), "status rule should transition agent to NeedsUser; got {state:?}");
}
