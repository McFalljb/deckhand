//! Converts v1 settings, agent authority policy, setup folders, memory preferences/links,
//! and update-check preference into v2's staged SQLite rows.
//!
//! Hard invariants:
//! - Settings authority is NEVER broader than v1 intended: unreadable or unrecognized permission levels,
//!   dials, confirmation modes, or close rules fail closed (`Level::Strict`, `Mode::Ask`, `CloseRule::Always`).
//! - Imports ZERO old approvals (`standing_approvals` stays empty).
//! - Unreadable `update.json` or corrupt `checks` fails safe to auto-checks OFF and names `update.json`.
//! - Never confuses missing/default values with unreadable values.
//! - Stages folders with zero filesystem writes or workers; rejects secret/credential and account paths.

use std::collections::BTreeMap;

use deckhand_core::engine::{Cx, Handle};
use deckhand_core::harness;
use deckhand_core::memory::{self, Memory};
use deckhand_core::model::place::Place;
use deckhand_core::policy::Policy;
use deckhand_core::settings::Settings;
use deckhand_core::updates;
use deckhand_core::workspace;
use deckhand_protocol::{
    command::{
        desk::{FolderKind, PolicySet, SettingSet},
        library::{MemorySetEnabled, MemorySetRetention},
    },
    error::{ErrorCode, Refusal},
    policy::{Level, Policy as PolicyRules},
    settings::{Appearance, CloseConfirm, CloseRule, NoticeSound, NotificationSettings, NotifyBy, NotifyWhen, Setting, TabKind, TextSize},
    text::{HarnessId, Line},
    which::{Place as PolicyPlace, Yes},
};

use super::workspace::{SkippedItem, push_unique, valid_place};
use crate::import_v1::read::{
    Lost, Not, Told, V1,
    workspace::{self as v1_ws, Settings as V1Settings},
};
use crate::import_v1::rights::{self, Class, Mode, Who};

/// Maximum chat retention days accepted by `deckhand-memory` (`DAYS_MAX`).
const MEMORY_RETENTION_DAYS_MAX: i64 = 36_500;
/// Terminal font size bounds accepted by `deckhand-settings`.
const TERMINAL_TEXT_MIN: u16 = 9;
const TERMINAL_TEXT_MAX: u16 = 28;
const UPDATE_FILE: &str = "update.json";

/// Distinguishes default, explicitly imported, and fail-safe-held update check preference.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum UpdateChecksOutcome {
    #[default]
    DefaultOn,
    Imported(bool),
    HeldOffUnreadable,
}

/// Result of staging v1 settings, policy, folders, memory preferences/links, and update checks.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SettingsImportReport {
    pub main_folder: Option<Place>,
    pub folder_overrides: BTreeMap<FolderKind, Place>,
    pub setup_seen: bool,
    pub settings_applied: usize,
    pub close_rules_applied: usize,
    pub policy_level: Option<Level>,
    pub policy_changes: usize,
    /// Always 0: old approvals are never imported.
    pub standing_approvals_imported: usize,
    pub memory_enabled: Option<bool>,
    pub memory_retention_days: Option<u32>,
    pub memory_links: usize,
    pub update_checks: UpdateChecksOutcome,
    /// Fields where v1's omitted wire default was applied (never used for unreadable fields).
    pub defaults_used: Vec<String>,
    /// Files that the user-facing report must name.
    pub names: Vec<String>,
    /// Unreadable stores or fields encountered.
    pub unreadable: Vec<Lost>,
    /// Unsupported, unknown, or out-of-range values refused/clamped fail-safe.
    pub unsupported: Vec<SkippedItem>,
    /// Items held fail-safe because a required setting/store could not be read (`what -> file`).
    pub held: BTreeMap<String, String>,
    /// Unknown keys from `update.json` (workspace unknown keys are in `WorkspaceImportReport`).
    pub unknown_keys: Vec<String>,
    /// Settings belonging to other domains intentionally deferred to later slices.
    pub deferred: Vec<String>,
}

/// Stages v1's main folder, subfolder overrides, and `setup_seen` into `Harnesses::folders` (zero disk writes).
/// Must run BEFORE `workspace::stage_in_unit` so `Workspace::own` already holds `Held::Chats`.
pub fn stage_folders(cx: &mut Cx<'_>, v1: &V1, report: &mut SettingsImportReport) -> Result<(), Refusal> {
    let here = v1.workspace.as_ref().map_err(|why| Refusal::new(ErrorCode::NotReadable, format!("workspace.json: {why:?}")))?;
    let st = &here.it.settings;

    let mut chosen = BTreeMap::new();
    if !st.home_dir.is_empty() {
        let main = valid_place(&st.home_dir).map_err(|why| Refusal::new(ErrorCode::BadArguments, format!("settings.home_dir: {why}")))?;
        chosen.insert(FolderKind::Main, main.clone());
        report.main_folder = Some(main);
    }

    for (kind, field, raw) in [
        (FolderKind::Jobs, "settings.folders.jobs", &st.folders.jobs),
        (FolderKind::Memory, "settings.folders.memory", &st.folders.memory),
        (FolderKind::Atlas, "settings.folders.atlas", &st.folders.atlas),
        (FolderKind::Chats, "settings.folders.chats", &st.folders.chats),
    ] {
        if raw.is_empty() {
            continue;
        }
        match valid_place(raw) {
            Ok(place) => {
                chosen.insert(kind, place.clone());
                report.folder_overrides.insert(kind, place);
            }
            Err(why) => {
                report.unsupported.push(SkippedItem { what: format!("{field}:{raw}"), why });
                push_unique(&mut report.names, v1_ws::FILE.into());
            }
        }
    }

    harness::brings_folders(cx, chosen, st.setup_seen)?;
    report.setup_seen = st.setup_seen;
    Ok(())
}

/// Stages v1 core settings, policy (zero approvals), memory preferences/links, and `update.json` `checks`.
pub fn stage_settings_in_unit(cx: &mut Cx<'_>, v1: &V1, report: &mut SettingsImportReport) -> Result<(), Refusal> {
    let here = v1.workspace.as_ref().map_err(|why| Refusal::new(ErrorCode::NotReadable, format!("workspace.json: {why:?}")))?;
    let st = &here.it.settings;
    let lost = &here.lost;

    stage_core_settings(cx, st, lost, report)?;
    stage_policy(cx, st, lost, report)?;
    stage_memory_prefs(cx, st, lost, report)?;
    stage_update_checks(cx, v1, report)?;
    record_deferred_and_holds(st, lost, report);

    Ok(())
}

// ---- deckhand-settings

fn stage_core_settings(cx: &mut Cx<'_>, st: &V1Settings, lost: &[Lost], report: &mut SettingsImportReport) -> Result<(), Refusal> {
    // Theme: v1 omitted `theme` when it was Graphite (`standard` in v2). Never treat unreadable as omitted.
    if record_if_lost(lost, "settings.theme", report) {
        // Keep v2 default.
    } else if st.theme.is_empty() {
        apply_setting(cx, Setting::Theme(Line::cleaned("standard")), report)?;
        push_unique(&mut report.defaults_used, "settings.theme -> standard".into());
    } else {
        match map_theme(&st.theme) {
            Some(look) => apply_setting(cx, Setting::Theme(Line::cleaned(look)), report)?,
            None => {
                report.unsupported.push(SkippedItem { what: format!("settings.theme:{}", st.theme), why: "unknown theme name".into() });
                push_unique(&mut report.names, v1_ws::FILE.into());
            }
        }
    }

    // Appearance: v1 omitted `appearance` when it was System.
    if record_if_lost(lost, "settings.appearance", report) {
        // Keep v2 default.
    } else if st.appearance.is_empty() {
        apply_setting(cx, Setting::Appearance(Appearance::System), report)?;
        push_unique(&mut report.defaults_used, "settings.appearance -> system".into());
    } else {
        match map_appearance(&st.appearance) {
            Some(app) => apply_setting(cx, Setting::Appearance(app), report)?,
            None => {
                report.unsupported.push(SkippedItem { what: format!("settings.appearance:{}", st.appearance), why: "unknown appearance value".into() });
                push_unique(&mut report.names, v1_ws::FILE.into());
            }
        }
    }

    // Text size.
    if !record_if_lost(lost, "settings.text_size", report) && !st.text_size.is_empty() {
        match map_text_size(&st.text_size) {
            Some(size) => apply_setting(cx, Setting::TextSize(size), report)?,
            None => {
                report.unsupported.push(SkippedItem { what: format!("settings.text_size:{}", st.text_size), why: "unknown text size".into() });
                push_unique(&mut report.names, v1_ws::FILE.into());
            }
        }
    }

    // Terminal text size: 0 (look default), 14 (normalized to 0 by deckhand-settings), or 9..=28.
    if !record_if_lost(lost, "settings.terminal_text_size", report)
        && let Some(pt) = st.terminal_text_size
    {
        if pt.is_finite() && pt.fract() == 0.0 && pt >= 0.0 && pt <= f64::from(TERMINAL_TEXT_MAX) {
            let pts = pt as u16;
            if pts == 0 || (TERMINAL_TEXT_MIN..=TERMINAL_TEXT_MAX).contains(&pts) {
                apply_setting(cx, Setting::TerminalTextSize(pts), report)?;
            } else {
                report.unsupported.push(SkippedItem { what: format!("settings.terminal_text_size:{pt}"), why: "outside 9..=28 points".into() });
                push_unique(&mut report.names, v1_ws::FILE.into());
            }
        } else {
            report.unsupported.push(SkippedItem { what: format!("settings.terminal_text_size:{pt}"), why: "not a valid integer point size".into() });
            push_unique(&mut report.names, v1_ws::FILE.into());
        }
    }

    // Simple booleans.
    if !record_if_lost(lost, "settings.reduce_motion", report)
        && let Some(on) = st.reduce_motion
    {
        apply_setting(cx, Setting::ReduceMotion(on), report)?;
    }
    if !record_if_lost(lost, "settings.dim_panes", report)
        && let Some(on) = st.dim_panes
    {
        apply_setting(cx, Setting::DimPanes(on), report)?;
    }
    if !record_if_lost(lost, "settings.keep_sessions", report)
        && let Some(on) = st.keep_sessions
    {
        apply_setting(cx, Setting::KeepSessions(on), report)?;
    }
    if !record_if_lost(lost, "settings.tidy_projects", report)
        && let Some(on) = st.tidy_projects
    {
        apply_setting(cx, Setting::TidyProjects(on), report)?;
    }
    if !record_if_lost(lost, "settings.notify", report)
        && let Some(on) = st.notify
    {
        apply_setting(cx, Setting::AtlasNotifications(on), report)?;
    }

    // Notifications (`bell`).
    stage_bell(cx, st, lost, report)?;

    // Close-confirmation rules (`confirm_close`), fail-safe `Always` on unreadable/unknown rules.
    stage_close_confirm(cx, st, lost, report)?;

    Ok(())
}

fn stage_bell(cx: &mut Cx<'_>, st: &V1Settings, lost: &[Lost], report: &mut SettingsImportReport) -> Result<(), Refusal> {
    if record_if_lost(lost, "settings.bell", report) {
        return Ok(());
    }
    for item in lost.iter().filter(|l| l.what.starts_with("settings.bell.")) {
        report.unreadable.push(Lost { what: format!("{}: {}", v1_ws::FILE, item.what), why: item.why.clone() });
        push_unique(&mut report.names, v1_ws::FILE.into());
    }

    let mut notif = NotificationSettings::at_first();
    let macos = st.bell.macos.as_ref();
    let sound = &st.bell.sound;

    // Report any unknown group names inside bell.macos or bell.sound.
    const KNOWN_GROUPS: [&str; 4] = ["finished", "waiting", "errors", "jobs"];
    for group in macos.into_iter().flat_map(|m| m.keys()) {
        if !KNOWN_GROUPS.contains(&group.as_str()) {
            report.unsupported.push(SkippedItem { what: format!("settings.bell.macos.{group}"), why: "unknown notification group".into() });
        }
    }
    for group in sound.keys() {
        if !KNOWN_GROUPS.contains(&group.as_str()) {
            report.unsupported.push(SkippedItem { what: format!("settings.bell.sound.{group}"), why: "unknown notification group".into() });
        }
    }

    let mut merge_group = |group: &str, v1_bell: Option<bool>, target: &mut Option<NotifyBy>| {
        let mut by = target.clone().expect("at_first populates every group");
        if let Some(on) = v1_bell {
            by.bell = on;
        }
        if let Some(raw) = macos.and_then(|m| m.get(group)) {
            match map_notify_when(raw) {
                Some(when) => by.system = when,
                None => {
                    report.unsupported.push(SkippedItem { what: format!("settings.bell.macos.{group}:{raw}"), why: "unknown notification timing".into() });
                    push_unique(&mut report.names, v1_ws::FILE.into());
                }
            }
        }
        if let Some(raw) = sound.get(group) {
            match map_notice_sound(raw) {
                Some(s) => by.sound = s,
                None => {
                    report.unsupported.push(SkippedItem { what: format!("settings.bell.sound.{group}:{raw}"), why: "unknown notification sound".into() });
                    push_unique(&mut report.names, v1_ws::FILE.into());
                }
            }
        }
        *target = Some(by);
    };

    merge_group("finished", st.bell.finished, &mut notif.finished);
    merge_group("waiting", st.bell.waiting, &mut notif.waiting);
    merge_group("errors", st.bell.errors, &mut notif.errors);
    merge_group("jobs", st.bell.jobs, &mut notif.jobs);
    if let Some(dock) = st.bell.dock {
        notif.dock_badge = Some(dock);
    }

    if notif != NotificationSettings::at_first() {
        apply_setting(cx, Setting::Notifications(notif), report)?;
    }
    Ok(())
}

fn stage_close_confirm(cx: &mut Cx<'_>, st: &V1Settings, lost: &[Lost], report: &mut SettingsImportReport) -> Result<(), Refusal> {
    const ALL_V1_CLOSE_KINDS: [&str; 8] = ["claude", "pi", "shell", "editor", "changes", "markdown", "browser", "app"];

    if record_if_lost(lost, "settings.confirm_close", report) {
        // Entire confirm_close map corrupt: fail safe to Always for every mapped tab kind.
        for key in ALL_V1_CLOSE_KINDS {
            if let Some((kind, harness)) = map_close_kind(key) {
                apply_close_rule(cx, kind, harness, CloseRule::Always, report)?;
            }
        }
        return Ok(());
    }

    let mut failed_safe_keys = Vec::new();
    for item in lost.iter().filter(|l| l.what.starts_with("settings.confirm_close.")) {
        report.unreadable.push(Lost { what: format!("{}: {}", v1_ws::FILE, item.what), why: item.why.clone() });
        push_unique(&mut report.names, v1_ws::FILE.into());
        if let Some(key) = item.what.strip_prefix("settings.confirm_close.") {
            if let Some((kind, harness)) = map_close_kind(key) {
                apply_close_rule(cx, kind, harness, CloseRule::Always, report)?;
                failed_safe_keys.push(key.to_owned());
            } else {
                report.unsupported.push(SkippedItem { what: format!("settings.confirm_close.{key}"), why: "unsupported tab kind".into() });
            }
        }
    }

    for (key, raw_rule) in &st.confirm_close {
        if failed_safe_keys.contains(key) {
            continue;
        }
        let Some((kind, harness)) = map_close_kind(key) else {
            report.unsupported.push(SkippedItem { what: format!("settings.confirm_close.{key}"), why: "unsupported tab kind in v2".into() });
            continue;
        };
        let rule = match map_close_rule(raw_rule) {
            Some(rule) => rule,
            None => {
                // Fail-safe: unknown rule becomes Always (never looser than intended).
                report.unsupported.push(SkippedItem { what: format!("settings.confirm_close.{key}:{raw_rule}"), why: "unknown close rule; tightened to always".into() });
                push_unique(&mut report.names, v1_ws::FILE.into());
                CloseRule::Always
            }
        };
        apply_close_rule(cx, kind, harness, rule, report)?;
    }

    Ok(())
}

fn apply_setting(cx: &mut Cx<'_>, setting: Setting, report: &mut SettingsImportReport) -> Result<(), Refusal> {
    let _ = <SettingSet as Handle<Settings>>::run(SettingSet { setting }, cx)?;
    report.settings_applied += 1;
    Ok(())
}

fn apply_close_rule(cx: &mut Cx<'_>, kind: TabKind, harness: Option<HarnessId>, rule: CloseRule, report: &mut SettingsImportReport) -> Result<(), Refusal> {
    let _ = <SettingSet as Handle<Settings>>::run(SettingSet { setting: Setting::CloseConfirm(CloseConfirm { kind, rule, harness }) }, cx)?;
    report.close_rules_applied += 1;
    Ok(())
}

// ---- deckhand-policy (zero old approvals, fail-safe no broader than intended)

fn stage_policy(cx: &mut Cx<'_>, st: &V1Settings, lost: &[Lost], report: &mut SettingsImportReport) -> Result<(), Refusal> {
    let policy = build_v1_policy(st, lost, report);
    let choices = policy.choices();
    for change in &choices {
        let _ = <PolicySet as Handle<Policy>>::run(PolicySet { place: PolicyPlace::Default(Yes), change: change.clone() }, cx)?;
    }
    assert_eq!(cx.model[Policy].everywhere(), &policy, "staged policy diverged from converted v1 policy");
    report.policy_level = Some(policy.level);
    report.policy_changes = choices.len();
    report.standing_approvals_imported = 0;
    Ok(())
}

/// Converts v1's permission level, safety dials, and confirm overrides into a v2 `Policy`.
/// Any unreadable or unknown level/dial tightens to `Level::Strict`; any unreadable or unknown confirm
/// entry tightens to `Mode::Ask` so authority is never broader than intended.
pub(crate) fn build_v1_policy(st: &V1Settings, lost: &[Lost], report: &mut SettingsImportReport) -> PolicyRules {
    let level = parse_level("settings.permission_level", &st.permission_level, Level::Balanced, lost, report);
    let mods = parse_level("settings.dial_mods", &st.dial_mods, level, lost, report);
    let atlas_memory = parse_level("settings.dial_atlas_memory", &st.dial_atlas_memory, level, lost, report);
    let atlas_skills = parse_level("settings.dial_atlas_skills", &st.dial_atlas_skills, level, lost, report);

    let effective_level = level.min(mods).min(atlas_memory).min(atlas_skills);
    let mut settings = rights::Settings { mods, atlas_memory, atlas_skills, ..rights::Settings::level(effective_level) };

    if record_if_lost(lost, "settings.confirm", report) {
        // Entire confirm table unreadable: fail closed to Strict (all Ask).
        settings = rights::Settings::level(Level::Strict);
        return settings.policy();
    }

    let mut tightened_cells = [[false; Class::ALL.len()]; Who::ALL.len()];
    for item in lost.iter().filter(|l| l.what.starts_with("settings.confirm.")) {
        report.unreadable.push(Lost { what: format!("{}: {}", v1_ws::FILE, item.what), why: item.why.clone() });
        push_unique(&mut report.names, v1_ws::FILE.into());
        let tail = item.what.strip_prefix("settings.confirm.").unwrap_or("");
        let mut parts = tail.split('.');
        let who_raw = parts.next().unwrap_or("");
        let class_raw = parts.next();
        match (map_who(who_raw), class_raw.and_then(map_class)) {
            (Some(who), Some(class)) => {
                settings.confirm[who as usize][class as usize] = Mode::Ask;
                tightened_cells[who as usize][class as usize] = true;
            }
            (Some(who), None) => {
                for class in Class::ALL {
                    settings.confirm[who as usize][class as usize] = Mode::Ask;
                    tightened_cells[who as usize][class as usize] = true;
                }
            }
            (None, _) => {
                // Unknown caller with corrupt value: fail closed across all callers.
                settings.confirm = [[Mode::Ask; Class::ALL.len()]; Who::ALL.len()];
                tightened_cells = [[true; Class::ALL.len()]; Who::ALL.len()];
            }
        }
    }

    for (who_raw, classes) in &st.confirm {
        // v1 ignores `ui` and `internal` entries in confirm (persist.odin:897).
        if matches!(who_raw.as_str(), "ui" | "internal") {
            continue;
        }
        let Some(who) = map_who(who_raw) else {
            report.unsupported.push(SkippedItem { what: format!("settings.confirm.{who_raw}"), why: "unknown caller in confirm policy".into() });
            push_unique(&mut report.names, v1_ws::FILE.into());
            continue;
        };
        for (class_raw, mode_raw) in classes {
            let Some(class) = map_class(class_raw) else {
                report.unsupported.push(SkippedItem { what: format!("settings.confirm.{who_raw}.{class_raw}"), why: "unknown command class in confirm policy".into() });
                push_unique(&mut report.names, v1_ws::FILE.into());
                continue;
            };
            if tightened_cells[who as usize][class as usize] {
                continue;
            }
            let mode = match map_mode(mode_raw) {
                Some(mode) => mode,
                None => {
                    // Fail closed: unrecognized mode tightens to Ask.
                    report.unsupported.push(SkippedItem { what: format!("settings.confirm.{who_raw}.{class_raw}:{mode_raw}"), why: "unknown confirmation mode; tightened to ask".into() });
                    push_unique(&mut report.names, v1_ws::FILE.into());
                    Mode::Ask
                }
            };
            settings.confirm[who as usize][class as usize] = mode;
        }
    }

    settings.policy()
}

fn parse_level(field: &str, raw: &str, default: Level, lost: &[Lost], report: &mut SettingsImportReport) -> Level {
    if record_if_lost(lost, field, report) {
        return Level::Strict;
    }
    if raw.is_empty() {
        return default;
    }
    match raw {
        "strict" => Level::Strict,
        "balanced" => Level::Balanced,
        "free" => Level::Free,
        _ => {
            report.unsupported.push(SkippedItem { what: format!("{field}:{raw}"), why: "unknown permission level; tightened to strict".into() });
            push_unique(&mut report.names, v1_ws::FILE.into());
            Level::Strict
        }
    }
}

// ---- deckhand-memory preferences & links

fn stage_memory_prefs(cx: &mut Cx<'_>, st: &V1Settings, lost: &[Lost], report: &mut SettingsImportReport) -> Result<(), Refusal> {
    // Learning enabled: legacy `learning_paused: true` already forced `atlas_learns = Some(false)` in the reader.
    // If either field was unreadable, fail safe to OFF (never opt the user in).
    let learn_lost = record_if_lost(lost, "settings.atlas_learns", report) | record_if_lost(lost, "settings.learning_paused", report);
    if learn_lost {
        let _ = <MemorySetEnabled as Handle<Memory>>::run(MemorySetEnabled { on: false }, cx)?;
        report.memory_enabled = Some(false);
    } else if let Some(on) = st.atlas_learns {
        let _ = <MemorySetEnabled as Handle<Memory>>::run(MemorySetEnabled { on }, cx)?;
        report.memory_enabled = Some(on);
    }

    // Transcript FTS retention days.
    if !record_if_lost(lost, "settings.memory_fts_retention_days", report)
        && let Some(days) = st.memory_fts_retention_days
    {
        if (0..=MEMORY_RETENTION_DAYS_MAX).contains(&days) {
            let days_u32 = days as u32;
            let _ = <MemorySetRetention as Handle<Memory>>::run(MemorySetRetention { days: days_u32 }, cx)?;
            report.memory_retention_days = Some(days_u32);
        } else {
            report.unsupported.push(SkippedItem { what: format!("settings.memory_fts_retention_days:{days}"), why: format!("outside 0..={MEMORY_RETENTION_DAYS_MAX} days") });
            push_unique(&mut report.names, v1_ws::FILE.into());
        }
    }

    // Memory project links.
    if record_if_lost(lost, "settings.memory_project_links", report) {
        return Ok(());
    }
    for item in lost.iter().filter(|l| l.what.starts_with("settings.memory_project_links")) {
        if item.what != "settings.memory_project_links" {
            report.unreadable.push(Lost { what: format!("{}: {}", v1_ws::FILE, item.what), why: item.why.clone() });
            push_unique(&mut report.names, v1_ws::FILE.into());
        }
    }

    let chats = workspace::chats(cx.model).cloned();
    let accounts: Vec<_> = workspace::account_roots(cx.model).cloned().collect();
    let mut pairs = Vec::new();
    for link in &st.memory_project_links {
        let (a, b) = match (valid_place(&link.a), valid_place(&link.b)) {
            (Ok(a), Ok(b)) => (a, b),
            (Err(why), _) => {
                report.unsupported.push(SkippedItem { what: format!("settings.memory_project_links.a:{}", link.a), why });
                continue;
            }
            (_, Err(why)) => {
                report.unsupported.push(SkippedItem { what: format!("settings.memory_project_links.b:{}", link.b), why });
                continue;
            }
        };
        if a == b {
            report.unsupported.push(SkippedItem { what: format!("settings.memory_project_links:{}", link.a), why: "project cannot link to itself".into() });
            continue;
        }
        if chats.as_ref() == Some(&a) || chats.as_ref() == Some(&b) {
            report.unsupported.push(SkippedItem { what: format!("settings.memory_project_links:{}<->{}", link.a, link.b), why: "Chats folder cannot be linked".into() });
            continue;
        }
        if accounts.iter().any(|acc| acc.way_to(&a).is_some() || a.way_to(acc).is_some() || acc.way_to(&b).is_some() || b.way_to(acc).is_some()) {
            report.unsupported.push(SkippedItem { what: format!("settings.memory_project_links:{}<->{}", link.a, link.b), why: "account folder cannot be linked".into() });
            continue;
        }
        pairs.push((a, b));
    }

    if !pairs.is_empty() {
        report.memory_links = memory::brings_links(cx, pairs)?;
    }

    Ok(())
}

// ---- update.json (`checks`)

fn stage_update_checks(cx: &mut Cx<'_>, v1: &V1, report: &mut SettingsImportReport) -> Result<(), Refusal> {
    match &v1.stores.update {
        Err(Not::Missing) => {
            report.update_checks = UpdateChecksOutcome::DefaultOn;
        }
        Err(Not::Readable(why)) => {
            updates::brings_checks(cx, false)?;
            report.update_checks = UpdateChecksOutcome::HeldOffUnreadable;
            report.unreadable.push(Lost { what: UPDATE_FILE.into(), why: why.clone() });
            push_unique(&mut report.names, UPDATE_FILE.into());
            report.held.insert("update_checks".into(), UPDATE_FILE.into());
        }
        Err(Not::Unchanged) => {
            updates::brings_checks(cx, false)?;
            report.update_checks = UpdateChecksOutcome::HeldOffUnreadable;
            report.unreadable.push(Lost { what: UPDATE_FILE.into(), why: "it changed while it was read".into() });
            push_unique(&mut report.names, UPDATE_FILE.into());
            report.held.insert("update_checks".into(), UPDATE_FILE.into());
        }
        Ok(here) => {
            for key in &here.left {
                push_unique(&mut report.unknown_keys, format!("{UPDATE_FILE}: {key}"));
            }
            let checks_lost = here.lost.iter().any(|l| l.what == "checks");
            for item in &here.lost {
                report.unreadable.push(Lost { what: format!("{UPDATE_FILE}: {}", item.what), why: item.why.clone() });
                push_unique(&mut report.names, UPDATE_FILE.into());
            }
            if checks_lost || matches!(here.it.checks, Some(Told(None))) {
                updates::brings_checks(cx, false)?;
                report.update_checks = UpdateChecksOutcome::HeldOffUnreadable;
                push_unique(&mut report.names, UPDATE_FILE.into());
                report.held.insert("update_checks".into(), UPDATE_FILE.into());
            } else if let Some(Told(Some(enabled))) = here.it.checks {
                updates::brings_checks(cx, enabled)?;
                report.update_checks = UpdateChecksOutcome::Imported(enabled);
            } else {
                report.update_checks = UpdateChecksOutcome::DefaultOn;
            }
        }
    }
    Ok(())
}

// ---- deferred fields & job-limits hold

fn record_deferred_and_holds(st: &V1Settings, lost: &[Lost], report: &mut SettingsImportReport) {
    // §4.4 & broken.py (`settings-limits-bad`): unreadable jobs_paused or job_limits holds all jobs paused.
    let limits_lost = lost.iter().filter(|l| l.what == "settings.jobs_paused" || l.what == "settings.job_limits" || l.what.starts_with("settings.job_limits."));
    let mut had_limits_loss = false;
    for item in limits_lost {
        had_limits_loss = true;
        report.unreadable.push(Lost { what: format!("{}: {}", v1_ws::FILE, item.what), why: item.why.clone() });
        push_unique(&mut report.names, v1_ws::FILE.into());
    }
    if had_limits_loss {
        report.held.insert("jobs".into(), v1_ws::FILE.into());
    }

    let mut defer = |present: bool, label: &str| {
        if present {
            push_unique(&mut report.deferred, label.into());
        }
    };
    defer(!st.agent_name.is_empty() || !st.agent_model.is_empty(), "settings.agent_name / agent_model (atlas slice)");
    defer(
        !st.last_harness.is_empty()
            || st.claude_skip_permissions.is_some()
            || st.codex_full_access.is_some()
            || !st.pi_flags.is_empty()
            || !st.claude_flags.is_empty()
            || !st.codex_flags.is_empty()
            || !st.agy_flags.is_empty()
            || !st.copilot_flags.is_empty()
            || !st.pi_path.is_empty()
            || !st.pi_extensions.is_empty(),
        "settings harness flags/extensions (harness/pi slice)",
    );
    defer(
        !st.claude_accounts.is_empty()
            || !st.codex_accounts.is_empty()
            || !st.claude_account_last.is_empty()
            || !st.claude_account_default.is_empty()
            || !st.codex_account_last.is_empty()
            || !st.codex_account_default.is_empty()
            || !st.agy_account_last.is_empty(),
        "settings accounts (accounts/harness slice)",
    );
    defer(st.claude_usage_statusline.is_some() || st.claude_usage_background.is_some(), "settings.claude_usage_* (usage slice)");
    defer(st.remote_machines.is_some() || st.machines_reachable.is_some(), "settings.remote_machines / machines_reachable (machines slice)");
    defer(st.web_access.is_some() || !st.web_listen.is_empty(), "settings.web_access / web_listen (web slice)");
    let jl = &st.job_limits;
    let has_job_limits = jl.max_cost.is_some()
        || jl.day.is_some()
        || jl.week.is_some()
        || jl.month.is_some()
        || jl.timeout.is_some()
        || jl.stall.is_some()
        || jl.max_turns.is_some()
        || jl.concurrency.is_some()
        || jl.loop_calls.is_some()
        || jl.fail_pause.is_some();
    defer(!st.jobs_path.is_empty() || st.jobs_paused.is_some() || has_job_limits, "settings.jobs_* / job_limits (jobs slice)");
    defer(st.mods_enabled.is_some() || st.mods_paused.is_some() || st.mods_resumed_ts.is_some() || st.mod_allow_hide_rows.is_some(), "settings.mods_* / mod_allow_hide_rows (plugins slice)");
    defer(st.prompt_recall_enabled.is_some(), "settings.prompt_recall_enabled (retired in v2)");
}

// ---- value mappers

fn record_if_lost(lost: &[Lost], key: &str, report: &mut SettingsImportReport) -> bool {
    let mut found = false;
    for item in lost.iter().filter(|l| l.what == key) {
        found = true;
        report.unreadable.push(Lost { what: format!("{}: {}", v1_ws::FILE, item.what), why: item.why.clone() });
        push_unique(&mut report.names, v1_ws::FILE.into());
    }
    found
}

fn map_theme(raw: &str) -> Option<&'static str> {
    match raw {
        "deckhand" | "study06" => Some("deckhand"),
        "standard" | "graphite" => Some("standard"),
        "warm" => Some("warm"),
        "ghostty" => Some("ghostty"),
        _ => None,
    }
}

fn map_appearance(raw: &str) -> Option<Appearance> {
    match raw {
        "system" => Some(Appearance::System),
        "light" => Some(Appearance::Light),
        "dark" => Some(Appearance::Dark),
        _ => None,
    }
}

fn map_text_size(raw: &str) -> Option<TextSize> {
    match raw {
        "small" => Some(TextSize::Small),
        "medium" => Some(TextSize::Medium),
        "default" => Some(TextSize::Default),
        "large" => Some(TextSize::Large),
        _ => None,
    }
}

fn map_notify_when(raw: &str) -> Option<NotifyWhen> {
    match raw {
        "never" => Some(NotifyWhen::Never),
        "background" => Some(NotifyWhen::Background),
        "always" => Some(NotifyWhen::Always),
        _ => None,
    }
}

fn map_notice_sound(raw: &str) -> Option<NoticeSound> {
    match raw {
        "none" => Some(NoticeSound::None),
        "tink" => Some(NoticeSound::Tink),
        "glass" => Some(NoticeSound::Glass),
        "pop" => Some(NoticeSound::Pop),
        "ping" => Some(NoticeSound::Ping),
        "purr" => Some(NoticeSound::Purr),
        "hero" => Some(NoticeSound::Hero),
        "bottle" => Some(NoticeSound::Bottle),
        "basso" => Some(NoticeSound::Basso),
        _ => None,
    }
}

fn map_close_kind(raw: &str) -> Option<(TabKind, Option<HarnessId>)> {
    match raw {
        "claude" => Some((TabKind::Agent, None)),
        "pi" => Some((TabKind::Agent, Some(HarnessId::new("pi").expect("valid harness id")))),
        "shell" => Some((TabKind::Shell, None)),
        "editor" => Some((TabKind::Editor, None)),
        "changes" => Some((TabKind::Changes, None)),
        "markdown" => Some((TabKind::Markdown, None)),
        "browser" => Some((TabKind::Browser, None)),
        "app" => Some((TabKind::App, None)),
        _ => None,
    }
}

fn map_close_rule(raw: &str) -> Option<CloseRule> {
    match raw {
        "auto" => Some(CloseRule::Auto),
        "always" => Some(CloseRule::Always),
        "never" => Some(CloseRule::Never),
        _ => None,
    }
}

fn map_who(raw: &str) -> Option<Who> {
    match raw {
        "script" => Some(Who::Script),
        "control" => Some(Who::Control),
        "panel" => Some(Who::Panel),
        _ => None,
    }
}

fn map_class(raw: &str) -> Option<Class> {
    match raw {
        "tab_close" => Some(Class::TabClose),
        "session_restart" => Some(Class::SessionRestart),
        "settings_write" => Some(Class::SettingsWrite),
        "app_quit" => Some(Class::AppQuit),
        "delete" => Some(Class::Delete),
        "fs_write" => Some(Class::FsWrite),
        "open_link" => Some(Class::OpenLink),
        "panel_action" => Some(Class::PanelAction),
        "library_write" => Some(Class::LibraryWrite),
        _ => None,
    }
}

fn map_mode(raw: &str) -> Option<Mode> {
    match raw {
        "ask" => Some(Mode::Ask),
        "auto" => Some(Mode::Auto),
        "trusted" => Some(Mode::Trusted),
        _ => None,
    }
}
