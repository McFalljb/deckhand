//! Stages v1 mods (`<data dir>/mods/<id>/` -> `<stage>/plugins/<id>/`), unapproved plugin
//! records (`mod-state.json`), unapproved service inventories (`services.json` +
//! `services/*/service.toml`), and native `setup-templates.json` inside a `VerifiedStage`.
//!
//! Hard invariants:
//! - Leaves `<data dir>/mods/`, `<data dir>/services/`, and every v1 file byte-for-byte untouched.
//! - Renames `mod.toml` -> `plugin.toml` with identical bytes (never rewrites author TOML).
//! - Skips Lua mods and names them; leaves existing `<data dir>/plugins/<id>/` with matching hash
//!   untouched; NEVER overwrites an existing plugin folder with a different hash and names it.
//! - Every imported plugin and service asks for approval ONCE on v2; NOTHING is approved or started.
//! - Unreadable stores (`mod-state.json`, `services.json`, `setup-templates.json`, `mod.toml`,
//!   `service.toml`) are named and held fail-closed — NEVER treated as empty.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::Path;
use std::sync::{Arc, Mutex};

use deckhand_core::engine::Cx;
use deckhand_core::model::{Model, place::Place};
use deckhand_core::plugins::{self, UnapprovedHold, UnapprovedPlugin, UnapprovedPluginRow};
use deckhand_core::services;
use deckhand_files::package::{FileInfo, FileList, Package};
use deckhand_files::read::Of;
use deckhand_files::tree::TreeLimits;
use deckhand_files::write::{Lasts, write_atomic};
use deckhand_protocol::{
    command::library::{Inherited, TemplateRow, ToolChoice},
    error::Refusal,
    id::{PluginId, ProjectId, ServiceId, TemplateId},
    text::{HarnessId, Line, Sha256, Wall},
    which::{TemplatePlace, Yes},
};
use serde::{Deserialize, Serialize};

use super::machines::sanitize_for_report;
use super::notes;
use super::settings::{ownership_digest, verify_staged_endpoints};
use super::workspace::push_unique;
use crate::import_v1::look;
use crate::import_v1::read::{
    Lost, Not, Told, V1,
    stores::{Hold as V1Hold, LinkMode, Mode as V1Mode, Selection as V1Selection},
};
use crate::import_v1::safe;
use crate::import_v1::switch::VerifiedStage;
use crate::io::store::DraftStore;

pub const MOD_STATE_FILE: &str = "mod-state.json";
pub const SERVICES_FILE: &str = "services.json";
pub const SETUP_TEMPLATES_FILE: &str = "setup-templates.json";

const PACKAGE_LIMITS: TreeLimits = TreeLimits { entries: 100_000, depth: 64, file_bytes: 64 << 20, bytes: 256 << 20 };
const TEMPLATES_MAX: usize = 256;
const TEMPLATE_LINKS_MAX: usize = 512;
const TEMPLATE_CHOICES_MAX: usize = 512;
const TEMPLATE_NAME_MAX: usize = 120;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PluginPackageStatus {
    /// Copied into `<stage>/plugins/<id>/` with `mod.toml` renamed to `plugin.toml`.
    Staged,
    /// Existing `<data dir>/plugins/<id>/` already matched the exact package hash and was left untouched.
    ExistingMatchedUntouched,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportedPlugin {
    pub id: String,
    pub plugin_id: PluginId,
    pub package_hash: [u8; 32],
    pub waiting_hash: Sha256,
    pub status: PluginPackageStatus,
    pub hold: UnapprovedHold,
    pub archived: bool,
    pub needs_approval: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkippedLuaMod {
    pub id: String,
    pub path: String,
    pub lua_files: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginHashConflict {
    pub id: String,
    pub source_path: String,
    pub existing_path: String,
    pub existing_hash: Option<String>,
    pub staged_hash: String,
    pub why: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingService {
    pub service_id: ServiceId,
    pub slug: String,
    pub name: String,
    pub spec_path: String,
    pub stopped_by_user: Option<bool>,
    pub restarts: u32,
    pub needs_approval: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PinnedTemplateSnapshot {
    pub project_key: String,
    pub template: TemplateId,
    pub pinned_rev: u32,
    pub choices: Vec<ToolChoice>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkippedTemplate {
    pub what: String,
    pub why: String,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct PluginsServicesReport {
    pub mods_missing: bool,
    pub mod_state_missing: bool,
    pub mod_state_unreadable: bool,
    pub plugins_imported: Vec<ImportedPlugin>,
    pub lua_mods_skipped: Vec<SkippedLuaMod>,
    pub plugin_conflicts: Vec<PluginHashConflict>,

    pub services_json_missing: bool,
    pub services_json_unreadable: bool,
    pub services_awaiting_approval: Vec<PendingService>,
    pub services_missing_spec: Vec<String>,

    pub templates_missing: bool,
    pub templates_unreadable: bool,
    pub templates_staged: usize,
    pub template_links_staged: usize,
    pub pinned_revisions: Vec<PinnedTemplateSnapshot>,
    pub unmapped_template_links: Vec<String>,
    pub skipped_templates: Vec<SkippedTemplate>,

    /// Items held fail-closed due to unreadable or conflicting files (`"plugin:<id>"` / `"service:<slug>"` -> file).
    pub held: BTreeMap<String, String>,
    /// Files the user-facing report must name.
    pub names: Vec<String>,
    pub unreadable: Vec<Lost>,
    pub unknown_keys: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginsServicesSnapshot {
    pub unapproved_plugins: Vec<UnapprovedPluginRow>,
    pub approved_plugins_count: usize,
    pub approved_services_count: usize,
}

/// Native v2 `<data dir>/v2/setup-templates.json` wire format (`library/list/catalog/templates.rs`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StagedSetupTemplates {
    pub rows: Vec<TemplateRow>,
    pub links: Vec<StagedTemplateLink>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StagedTemplateLink {
    pub place: TemplatePlace,
    pub template: TemplateId,
    pub rev: u32,
    pub pinned: bool,
}

struct PreparedMod {
    id: String,
    plugin_id: PluginId,
    package_hash: [u8; 32],
    status: PluginPackageStatus,
    files: BTreeMap<String, (Vec<u8>, u32)>,
}

fn is_valid_plugin_slug(s: &str) -> bool {
    (1..=48).contains(&s.len()) && s.bytes().enumerate().all(|(i, b)| b.is_ascii_lowercase() || b.is_ascii_digit() || (i != 0 && matches!(b, b'-' | b'_')))
}

fn valid_tool_id(id: &str) -> bool {
    (1..=128).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.:/@".contains(&b)) && deckhand_files::secrets::found(id).is_empty()
}

fn unix_secs_to_wall(secs: i64) -> Option<Wall> {
    if secs <= 0 {
        return None;
    }
    let ms = if secs < 100_000_000_000 { secs.saturating_mul(1000) } else { secs };
    Some(Wall::at(ms))
}

/// Read-only inspection of `<data dir>/mods/<id>/` and `<data dir>/plugins/<id>/`.
/// Never touches `<data dir>/mods/` or `<data dir>/plugins/`.
fn prepare_mods(data_root: &Path, v1: &V1, report: &mut PluginsServicesReport) -> io::Result<Vec<PreparedMod>> {
    let mods_root = data_root.join("mods");
    safe(&mods_root);
    match mods_root.symlink_metadata() {
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            report.mods_missing = true;
            return Ok(vec![]);
        }
        Err(e) => {
            report.unreadable.push(Lost { what: "mods".into(), why: sanitize_for_report(&e.to_string()) });
            push_unique(&mut report.names, "mods".into());
            return Ok(vec![]);
        }
        Ok(m) if m.is_symlink() || !m.is_dir() => {
            report.unreadable.push(Lost { what: "mods".into(), why: "mods is a symlink or not a directory".into() });
            push_unique(&mut report.names, "mods".into());
            return Ok(vec![]);
        }
        Ok(_) => {}
    }

    let entries = match look::names(&mods_root) {
        Ok(entries) => entries,
        Err(e) => {
            report.unreadable.push(Lost { what: "mods".into(), why: sanitize_for_report(&e.to_string()) });
            push_unique(&mut report.names, "mods".into());
            return Ok(vec![]);
        }
    };

    // Index any read-time mod.toml errors recorded by I1 (`v1.library.plugins`).
    let mut reader_errors: BTreeMap<&str, String> = BTreeMap::new();
    if let Ok(found) = &v1.library.plugins {
        for entry in &found.it {
            match &entry.holds {
                Err(Not::Missing) => {
                    reader_errors.insert(&entry.name, "mod.toml is missing".into());
                }
                Err(Not::Readable(why)) => {
                    reader_errors.insert(&entry.name, sanitize_for_report(why));
                }
                Err(Not::Unchanged) => {
                    reader_errors.insert(&entry.name, "mod.toml changed while it was read".into());
                }
                Ok(here) if !here.lost.is_empty() => {
                    let msg = here.lost.iter().map(|l| sanitize_for_report(&l.why)).collect::<Vec<_>>().join("; ");
                    reader_errors.insert(&entry.name, msg);
                }
                Ok(_) => {}
            }
        }
    }

    let plugins_root = data_root.join("plugins");
    safe(&plugins_root);
    let mut prepared = Vec::new();

    for path in entries {
        safe(&path);
        let Some(id) = path.file_name().and_then(|n| n.to_str()).map(ToOwned::to_owned) else {
            report.unreadable.push(Lost { what: "mods".into(), why: "non-UTF-8 entry in mods folder".into() });
            push_unique(&mut report.names, "mods".into());
            continue;
        };
        let source_rel = format!("mods/{id}");
        let meta = match path.symlink_metadata() {
            Ok(m) => m,
            Err(e) => {
                report.unreadable.push(Lost { what: source_rel.clone(), why: sanitize_for_report(&e.to_string()) });
                push_unique(&mut report.names, source_rel.clone());
                report.held.insert(format!("plugin:{id}"), source_rel);
                continue;
            }
        };
        if meta.is_symlink() || !meta.is_dir() {
            report.unreadable.push(Lost { what: source_rel.clone(), why: "mod entry is a symlink or not a directory".into() });
            push_unique(&mut report.names, source_rel.clone());
            report.held.insert(format!("plugin:{id}"), source_rel);
            continue;
        }
        let Some(plugin_id) = PluginId::named(&id).ok().filter(|_| is_valid_plugin_slug(&id)) else {
            report.unreadable.push(Lost { what: source_rel.clone(), why: "invalid plugin id".into() });
            push_unique(&mut report.names, source_rel.clone());
            report.held.insert(format!("plugin:{id}"), source_rel);
            continue;
        };

        let pkg = match Package::read(&path, PACKAGE_LIMITS, Of::Copy) {
            Ok(pkg) => pkg,
            Err(why) => {
                report.unreadable.push(Lost { what: source_rel.clone(), why: sanitize_for_report(&why.to_string()) });
                push_unique(&mut report.names, source_rel.clone());
                report.held.insert(format!("plugin:{id}"), source_rel);
                continue;
            }
        };

        // Lua mods ended with the GPUI release: skip and name them before manifest checks.
        let lua_files: Vec<String> = pkg.files().iter().map(|(rel, _)| rel).filter(|rel| rel.to_ascii_lowercase().ends_with(".lua")).map(ToOwned::to_owned).collect();
        if !lua_files.is_empty() {
            report.lua_mods_skipped.push(SkippedLuaMod { id, path: source_rel.clone(), lua_files });
            push_unique(&mut report.names, source_rel);
            continue;
        }

        let mod_toml_rel = format!("mods/{id}/mod.toml");
        if pkg.contents("mod.toml").is_some() && pkg.contents("plugin.toml").is_some() {
            report.unreadable.push(Lost { what: source_rel.clone(), why: "mod folder contains both mod.toml and plugin.toml".into() });
            push_unique(&mut report.names, source_rel.clone());
            report.held.insert(format!("plugin:{id}"), source_rel);
            continue;
        }
        if let Some(why) = reader_errors.get(id.as_str()) {
            report.unreadable.push(Lost { what: mod_toml_rel.clone(), why: why.clone() });
            push_unique(&mut report.names, mod_toml_rel.clone());
            report.held.insert(format!("plugin:{id}"), mod_toml_rel);
            continue;
        }
        let Some(mod_toml_bytes) = pkg.contents("mod.toml") else {
            report.unreadable.push(Lost { what: mod_toml_rel.clone(), why: "mod.toml is missing".into() });
            push_unique(&mut report.names, mod_toml_rel.clone());
            report.held.insert(format!("plugin:{id}"), mod_toml_rel);
            continue;
        };
        let Ok(mod_toml_str) = std::str::from_utf8(mod_toml_bytes) else {
            report.unreadable.push(Lost { what: mod_toml_rel.clone(), why: "mod.toml is not valid UTF-8".into() });
            push_unique(&mut report.names, mod_toml_rel.clone());
            report.held.insert(format!("plugin:{id}"), mod_toml_rel);
            continue;
        };
        if mod_toml_str.trim().is_empty() || deckhand_files::parsers::toml::parse(mod_toml_str).is_err() {
            report.unreadable.push(Lost { what: mod_toml_rel.clone(), why: "mod.toml is not valid TOML".into() });
            push_unique(&mut report.names, mod_toml_rel.clone());
            report.held.insert(format!("plugin:{id}"), mod_toml_rel);
            continue;
        }

        // Rename `mod.toml` -> `plugin.toml` with identical bytes; preserve every other file & exec bit.
        let mut transformed_files: BTreeMap<String, (Vec<u8>, u32)> = BTreeMap::new();
        let mut list_entries: Vec<(String, FileInfo)> = Vec::new();
        for (rel, info) in pkg.files().iter() {
            let dest_rel = if rel == "mod.toml" { "plugin.toml".to_owned() } else { rel.to_owned() };
            let bytes = pkg.contents(rel).expect("present in package").to_vec();
            let mode = if info.is_executable { 0o700 } else { 0o600 };
            list_entries.push((dest_rel.clone(), *info));
            transformed_files.insert(dest_rel, (bytes, mode));
        }
        let transformed_list = FileList::new(list_entries).map_err(|e| io::Error::other(e.to_string()))?;
        let transformed_hash = transformed_list.hash();

        // Check existing `<data dir>/plugins/<id>/` BEFORE staging: matching hash untouched, mismatch NEVER overwritten!
        let existing = plugins_root.join(&id);
        let existing_rel = format!("plugins/{id}");
        let status = match existing.symlink_metadata() {
            Err(e) if e.kind() == io::ErrorKind::NotFound => PluginPackageStatus::Staged,
            Ok(m) if !m.is_symlink() && m.is_dir() => match Package::read(&existing, PACKAGE_LIMITS, Of::Copy) {
                Ok(existing_pkg) if existing_pkg.hash() == transformed_hash => PluginPackageStatus::ExistingMatchedUntouched,
                Ok(existing_pkg) => {
                    report.plugin_conflicts.push(PluginHashConflict {
                        id: id.clone(),
                        source_path: source_rel,
                        existing_path: existing_rel.clone(),
                        existing_hash: Some(existing_pkg.hash().to_string()),
                        staged_hash: transformed_hash.to_string(),
                        why: "existing plugin folder has different contents; refusing to overwrite".into(),
                    });
                    push_unique(&mut report.names, existing_rel.clone());
                    report.held.insert(format!("plugin:{id}"), existing_rel);
                    continue;
                }
                Err(why) => {
                    report.plugin_conflicts.push(PluginHashConflict {
                        id: id.clone(),
                        source_path: source_rel,
                        existing_path: existing_rel.clone(),
                        existing_hash: None,
                        staged_hash: transformed_hash.to_string(),
                        why: format!("existing plugin folder cannot be verified; refusing to overwrite: {}", sanitize_for_report(&why.to_string())),
                    });
                    push_unique(&mut report.names, existing_rel.clone());
                    report.held.insert(format!("plugin:{id}"), existing_rel);
                    continue;
                }
            },
            Ok(_) => {
                report.plugin_conflicts.push(PluginHashConflict {
                    id: id.clone(),
                    source_path: source_rel,
                    existing_path: existing_rel.clone(),
                    existing_hash: None,
                    staged_hash: transformed_hash.to_string(),
                    why: "existing plugin path is a symlink or non-directory; refusing to overwrite".into(),
                });
                push_unique(&mut report.names, existing_rel.clone());
                report.held.insert(format!("plugin:{id}"), existing_rel);
                continue;
            }
            Err(e) => {
                report.plugin_conflicts.push(PluginHashConflict {
                    id: id.clone(),
                    source_path: source_rel,
                    existing_path: existing_rel.clone(),
                    existing_hash: None,
                    staged_hash: transformed_hash.to_string(),
                    why: format!("cannot inspect existing plugin path: {}", sanitize_for_report(&e.to_string())),
                });
                push_unique(&mut report.names, existing_rel.clone());
                report.held.insert(format!("plugin:{id}"), existing_rel);
                continue;
            }
        };

        prepared.push(PreparedMod { id, plugin_id, package_hash: transformed_hash.0, status, files: transformed_files });
    }

    Ok(prepared)
}

/// Writes one validated plugin package into `<stage>/plugins/<id>/` and verifies its Package hash
/// and `plugin.toml` byte identity. Never writes outside `stage_root`.
fn write_staged_plugin(stage_root: &Path, item: &PreparedMod) -> io::Result<()> {
    let plugins_dir = stage_root.join("plugins");
    safe(&plugins_dir);
    if !plugins_dir.try_exists()? {
        fs::DirBuilder::new().mode(0o700).create(&plugins_dir)?;
    }
    let dest = plugins_dir.join(&item.id);
    safe(&dest);
    if dest.symlink_metadata().is_ok() {
        return Err(io::Error::other(format!("stage plugin directory already exists: {}", dest.display())));
    }
    fs::DirBuilder::new().mode(0o700).create(&dest)?;
    for (rel, (bytes, mode)) in &item.files {
        let target = dest.join(rel);
        safe(&target);
        if let Some(parent) = target.parent()
            && parent != dest
            && !parent.try_exists()?
        {
            fs::DirBuilder::new().recursive(true).mode(0o700).create(parent)?;
        }
        let mut file = fs::OpenOptions::new().write(true).create_new(true).mode(*mode).custom_flags(libc::O_NOFOLLOW).open(&target)?;
        io::Write::write_all(&mut file, bytes)?;
    }
    let verified = Package::read(&dest, PACKAGE_LIMITS, Of::Copy).map_err(|e| io::Error::other(format!("staged plugin verification failed for {}: {e}", item.id)))?;
    if verified.hash().0 != item.package_hash {
        return Err(io::Error::other(format!("staged plugin hash mismatch for {}", item.id)));
    }
    Ok(())
}

/// Stages unapproved plugins into `cx` from `prepared` mods + `v1.stores.plugins` (`mod-state.json`).
/// Returns the subset of `prepared` indices accepted into the store (so only valid plugins get written to `<stage>/plugins/`).
fn stage_plugins_in_unit(cx: &mut Cx<'_>, v1: &V1, prepared: &[PreparedMod], report: &mut PluginsServicesReport) -> Result<Vec<usize>, Refusal> {
    let mod_states = match &v1.stores.plugins {
        Err(Not::Missing) => {
            report.mod_state_missing = true;
            None
        }
        Err(Not::Readable(why)) => {
            report.mod_state_unreadable = true;
            report.unreadable.push(Lost { what: MOD_STATE_FILE.into(), why: sanitize_for_report(why) });
            push_unique(&mut report.names, MOD_STATE_FILE.into());
            None
        }
        Err(Not::Unchanged) => {
            report.mod_state_unreadable = true;
            report.unreadable.push(Lost { what: MOD_STATE_FILE.into(), why: "it changed while it was read".into() });
            push_unique(&mut report.names, MOD_STATE_FILE.into());
            None
        }
        Ok(here) => {
            if !here.lost.is_empty() {
                push_unique(&mut report.names, MOD_STATE_FILE.into());
                for lost in &here.lost {
                    report.unreadable.push(Lost { what: format!("{MOD_STATE_FILE}: {}", sanitize_for_report(&lost.what)), why: sanitize_for_report(&lost.why) });
                }
            }
            for key in &here.left {
                report.unknown_keys.push(format!("{MOD_STATE_FILE}: {}", sanitize_for_report(key)));
            }
            Some(&here.it.mods)
        }
    };

    let mut accepted = Vec::new();
    for (idx, item) in prepared.iter().enumerate() {
        let mut hold = UnapprovedHold::None;
        let mut archived = false;
        let mut first_seen = None;
        let mut last_used = None;
        let mut uses = 0u64;
        let mut total_ms = 0u64;
        let mut errors = 0u32;
        let mut last_error = None;
        let mut problem = None;

        if report.mod_state_unreadable {
            // Unreadable mod-state.json fails closed: hold every plugin and name mod-state.json.
            hold = UnapprovedHold::User;
            problem = Some(Line::cleaned("mod-state.json could not be read; review before enabling."));
            report.held.insert(format!("plugin:{}", item.id), MOD_STATE_FILE.into());
        } else if let Some(state) = mod_states.and_then(|map| map.get(&item.id)) {
            match state.hold {
                Told(Some(V1Hold::None)) => hold = UnapprovedHold::None,
                Told(Some(V1Hold::Disabled)) => hold = UnapprovedHold::User,
                Told(Some(V1Hold::Blamed)) => hold = UnapprovedHold::Blame,
                Told(None) => {
                    hold = UnapprovedHold::User;
                    problem = Some(Line::cleaned("mod-state.json hold could not be read; held disabled."));
                    push_unique(&mut report.names, MOD_STATE_FILE.into());
                    report.held.insert(format!("plugin:{}", item.id), MOD_STATE_FILE.into());
                }
            }
            match state.archived {
                Told(Some(val)) => archived = val,
                Told(None) => {
                    hold = UnapprovedHold::User;
                    problem.get_or_insert_with(|| Line::cleaned("mod-state.json archived flag could not be read; held disabled."));
                    push_unique(&mut report.names, MOD_STATE_FILE.into());
                    report.held.insert(format!("plugin:{}", item.id), MOD_STATE_FILE.into());
                }
            }
            first_seen = unix_secs_to_wall(state.first_seen_ts);
            last_used = unix_secs_to_wall(state.last_used_ts);
            uses = u64::try_from(state.use_count.max(0)).unwrap_or(0);
            total_ms = u64::try_from(state.total_ms.max(0)).unwrap_or(0);
            errors = u32::try_from(state.error_count_total.max(0)).unwrap_or(u32::MAX);
            if !state.last_error.trim().is_empty() {
                last_error = Some(Line::cleaned(&sanitize_for_report(&state.last_error)));
            }
        }

        let spec = UnapprovedPlugin {
            id: item.plugin_id.clone(),
            files: item.files.clone(),
            hold,
            archived,
            first_seen,
            last_used,
            uses,
            total_ms,
            errors,
            last_error,
            problem,
        };
        match plugins::stage_unapproved(cx, spec) {
            Ok(waiting_hash) => {
                report.plugins_imported.push(ImportedPlugin {
                    id: item.id.clone(),
                    plugin_id: item.plugin_id.clone(),
                    package_hash: item.package_hash,
                    waiting_hash,
                    status: item.status,
                    hold,
                    archived,
                    needs_approval: true,
                });
                accepted.push(idx);
            }
            Err(why) => {
                let rel = format!("mods/{}/mod.toml", item.id);
                report.unreadable.push(Lost { what: rel.clone(), why: sanitize_for_report(why.message()) });
                push_unique(&mut report.names, rel.clone());
                report.held.insert(format!("plugin:{}", item.id), rel);
            }
        }
    }

    Ok(accepted)
}

/// Inspects `services.json` and `services/*/service.toml` without approving or starting any service.
/// Every valid service is reported as awaiting one-time user approval on v2; unreadable files are named and held.
pub fn inspect_services(v1: &V1, report: &mut PluginsServicesReport) {
    let json_rows: BTreeMap<String, &crate::import_v1::read::stores::Service> = match &v1.stores.services {
        Err(Not::Missing) => {
            report.services_json_missing = true;
            BTreeMap::new()
        }
        Err(Not::Readable(why)) => {
            report.services_json_unreadable = true;
            report.unreadable.push(Lost { what: SERVICES_FILE.into(), why: sanitize_for_report(why) });
            push_unique(&mut report.names, SERVICES_FILE.into());
            BTreeMap::new()
        }
        Err(Not::Unchanged) => {
            report.services_json_unreadable = true;
            report.unreadable.push(Lost { what: SERVICES_FILE.into(), why: "it changed while it was read".into() });
            push_unique(&mut report.names, SERVICES_FILE.into());
            BTreeMap::new()
        }
        Ok(here) => {
            if !here.lost.is_empty() {
                push_unique(&mut report.names, SERVICES_FILE.into());
                for lost in &here.lost {
                    report.unreadable.push(Lost { what: format!("{SERVICES_FILE}: {}", sanitize_for_report(&lost.what)), why: sanitize_for_report(&lost.why) });
                }
            }
            for key in &here.left {
                report.unknown_keys.push(format!("{SERVICES_FILE}: {}", sanitize_for_report(key)));
            }
            here.it.services.iter().map(|s| (s.id.clone(), s)).collect()
        }
    };

    let mut seen_ids = BTreeSet::new();
    match &v1.library.services {
        Err(Not::Missing) => {}
        Err(Not::Readable(why)) => {
            report.unreadable.push(Lost { what: "services".into(), why: sanitize_for_report(why) });
            push_unique(&mut report.names, "services".into());
        }
        Err(Not::Unchanged) => {
            report.unreadable.push(Lost { what: "services".into(), why: "it changed while it was read".into() });
            push_unique(&mut report.names, "services".into());
        }
        Ok(here) => {
            if !here.lost.is_empty() {
                push_unique(&mut report.names, "services".into());
                for lost in &here.lost {
                    report.unreadable.push(Lost { what: format!("services: {}", sanitize_for_report(&lost.what)), why: sanitize_for_report(&lost.why) });
                }
            }
            for entry in &here.it {
                let slug = entry.name.clone();
                let spec_rel = format!("services/{slug}/service.toml");
                let v1_id = format!("u/{slug}");
                seen_ids.insert(v1_id.clone());

                let toml_text = match &entry.holds {
                    Err(Not::Missing) => {
                        report.unreadable.push(Lost { what: spec_rel.clone(), why: "service.toml is missing".into() });
                        push_unique(&mut report.names, spec_rel.clone());
                        report.held.insert(format!("service:{slug}"), spec_rel);
                        continue;
                    }
                    Err(Not::Readable(why)) => {
                        report.unreadable.push(Lost { what: spec_rel.clone(), why: sanitize_for_report(why) });
                        push_unique(&mut report.names, spec_rel.clone());
                        report.held.insert(format!("service:{slug}"), spec_rel);
                        continue;
                    }
                    Err(Not::Unchanged) => {
                        report.unreadable.push(Lost { what: spec_rel.clone(), why: "it changed while it was read".into() });
                        push_unique(&mut report.names, spec_rel.clone());
                        report.held.insert(format!("service:{slug}"), spec_rel);
                        continue;
                    }
                    Ok(spec_here) => {
                        if !spec_here.lost.is_empty() {
                            let why = spec_here.lost.iter().map(|l| sanitize_for_report(&l.why)).collect::<Vec<_>>().join("; ");
                            report.unreadable.push(Lost { what: spec_rel.clone(), why });
                            push_unique(&mut report.names, spec_rel.clone());
                            report.held.insert(format!("service:{slug}"), spec_rel);
                            continue;
                        }
                        &spec_here.it
                    }
                };

                let Some(service_id) = services::user_id(&slug) else {
                    report.unreadable.push(Lost { what: spec_rel.clone(), why: "invalid service slug".into() });
                    push_unique(&mut report.names, spec_rel.clone());
                    report.held.insert(format!("service:{slug}"), spec_rel);
                    continue;
                };
                let parsed = match services::parse(toml_text) {
                    Ok(parsed) => parsed,
                    Err(why) => {
                        report.unreadable.push(Lost { what: spec_rel.clone(), why: sanitize_for_report(why.message()) });
                        push_unique(&mut report.names, spec_rel.clone());
                        report.held.insert(format!("service:{slug}"), spec_rel);
                        continue;
                    }
                };

                let (stopped_by_user, restarts) = if report.services_json_unreadable {
                    report.held.insert(format!("service:{slug}"), SERVICES_FILE.into());
                    (None, 0)
                } else if let Some(row) = json_rows.get(&v1_id) {
                    let stopped = match row.stopped_by_user {
                        Told(Some(b)) => Some(b),
                        Told(None) => {
                            push_unique(&mut report.names, SERVICES_FILE.into());
                            report.held.insert(format!("service:{slug}"), SERVICES_FILE.into());
                            None
                        }
                    };
                    (stopped, u32::try_from(row.restarts.max(0)).unwrap_or(u32::MAX))
                } else {
                    (None, 0)
                };

                report.services_awaiting_approval.push(PendingService {
                    service_id,
                    slug,
                    name: sanitize_for_report(parsed.name.as_str()),
                    spec_path: spec_rel,
                    stopped_by_user,
                    restarts,
                    needs_approval: true,
                });
            }
        }
    }

    // Report services present in services.json whose spec file was missing on disk.
    for id in json_rows.keys() {
        if !seen_ids.contains(id) {
            report.services_missing_spec.push(sanitize_for_report(id));
        }
    }
}

fn convert_selections(selections: &[Option<V1Selection>], report: &mut PluginsServicesReport) -> Vec<ToolChoice> {
    let mut out = Vec::new();
    let mut seen = BTreeSet::new();
    for sel in selections {
        let Some(sel) = sel else {
            report.unreadable.push(Lost { what: format!("{SETUP_TEMPLATES_FILE}: selection"), why: "unreadable template selection".into() });
            push_unique(&mut report.names, SETUP_TEMPLATES_FILE.into());
            continue;
        };
        let (Told(Some(id)), Told(Some(mode))) = (&sel.id, &sel.mode) else {
            report.unreadable.push(Lost { what: format!("{SETUP_TEMPLATES_FILE}: selection"), why: "unreadable selection id or mode".into() });
            push_unique(&mut report.names, SETUP_TEMPLATES_FILE.into());
            continue;
        };
        let set = match mode {
            V1Mode::Inherit => continue,
            V1Mode::On => Inherited::On,
            V1Mode::Off => Inherited::Off,
        };
        if !valid_tool_id(id) || out.len() >= TEMPLATE_CHOICES_MAX || !seen.insert(id.clone()) {
            continue;
        }
        if let Ok(tool) = Line::new(id.clone()) {
            out.push(ToolChoice { tool, set });
        }
    }
    out
}

fn map_v1_harness(raw: &str) -> Option<HarnessId> {
    let canonical = match raw.trim().to_ascii_lowercase().as_str() {
        "pi" => "pi",
        "claude" => "claude",
        "codex" => "codex",
        "agy" | "antigravity" => "antigravity",
        "copilot" => "copilot",
        _ => return None,
    };
    HarnessId::new(canonical).ok()
}

/// Converts v1's `setup-templates.json` into native `<stage>/setup-templates.json` matching
/// `deckhand_core::library`'s `v2/setup-templates.json` format, preserving historical pinned revisions.
pub fn stage_setup_templates(stage: &VerifiedStage<'_>, project_ids: &BTreeMap<Place, ProjectId>, report: &mut PluginsServicesReport) -> io::Result<Option<StagedSetupTemplates>> {
    let here = match &stage.source().stores.templates {
        Err(Not::Missing) => {
            report.templates_missing = true;
            return Ok(None);
        }
        Err(Not::Readable(why)) => {
            report.templates_unreadable = true;
            report.unreadable.push(Lost { what: SETUP_TEMPLATES_FILE.into(), why: sanitize_for_report(why) });
            push_unique(&mut report.names, SETUP_TEMPLATES_FILE.into());
            return Ok(None);
        }
        Err(Not::Unchanged) => {
            report.templates_unreadable = true;
            report.unreadable.push(Lost { what: SETUP_TEMPLATES_FILE.into(), why: "it changed while it was read".into() });
            push_unique(&mut report.names, SETUP_TEMPLATES_FILE.into());
            return Ok(None);
        }
        Ok(here) => here,
    };

    if !here.lost.is_empty() {
        push_unique(&mut report.names, SETUP_TEMPLATES_FILE.into());
        for lost in &here.lost {
            report.unreadable.push(Lost { what: format!("{SETUP_TEMPLATES_FILE}: {}", sanitize_for_report(&lost.what)), why: sanitize_for_report(&lost.why) });
        }
    }
    for key in &here.left {
        report.unknown_keys.push(format!("{SETUP_TEMPLATES_FILE}: {}", sanitize_for_report(key)));
    }

    let mut staged = StagedSetupTemplates::default();
    let mut seen_ids = BTreeSet::new();
    let mut rev_by_v1_id: BTreeMap<String, (TemplateId, u32)> = BTreeMap::new();
    let mut history_choices: BTreeMap<(TemplateId, u32), Vec<ToolChoice>> = BTreeMap::new();

    for tpl in &here.it.templates {
        if staged.rows.len() >= TEMPLATES_MAX {
            report.skipped_templates.push(SkippedTemplate { what: sanitize_for_report(&tpl.id), why: "template limit reached".into() });
            continue;
        }
        let Ok(template_id) = TemplateId::named(&tpl.id) else {
            report.skipped_templates.push(SkippedTemplate { what: sanitize_for_report(&tpl.id), why: "invalid template id".into() });
            push_unique(&mut report.names, SETUP_TEMPLATES_FILE.into());
            continue;
        };
        if !seen_ids.insert(template_id.clone()) {
            report.skipped_templates.push(SkippedTemplate { what: sanitize_for_report(&tpl.id), why: "duplicate template id".into() });
            continue;
        }
        let Some(rev) = u32::try_from(tpl.rev).ok().filter(|&r| r > 0) else {
            report.skipped_templates.push(SkippedTemplate { what: sanitize_for_report(&tpl.id), why: "invalid template revision".into() });
            push_unique(&mut report.names, SETUP_TEMPLATES_FILE.into());
            continue;
        };
        let clean_name = sanitize_for_report(tpl.name.trim());
        if clean_name.is_empty() || clean_name.len() > TEMPLATE_NAME_MAX {
            report.skipped_templates.push(SkippedTemplate { what: sanitize_for_report(&tpl.id), why: "invalid template name".into() });
            push_unique(&mut report.names, SETUP_TEMPLATES_FILE.into());
            continue;
        }
        let Some(harness) = map_v1_harness(&tpl.harness) else {
            report.skipped_templates.push(SkippedTemplate { what: sanitize_for_report(&tpl.id), why: format!("unsupported template harness: {}", sanitize_for_report(&tpl.harness)) });
            push_unique(&mut report.names, SETUP_TEMPLATES_FILE.into());
            continue;
        };
        let choices = convert_selections(&tpl.selections, report);
        for hist in &tpl.history {
            if let Some(hrev) = u32::try_from(hist.rev).ok().filter(|&r| r > 0 && r <= rev) {
                let hchoices = convert_selections(&hist.selections, report);
                history_choices.insert((template_id.clone(), hrev), hchoices);
            }
        }
        history_choices.insert((template_id.clone(), rev), choices.clone());
        let model = (!tpl.model.trim().is_empty()).then(|| Line::cleaned(&sanitize_for_report(tpl.model.trim())));
        staged.rows.push(TemplateRow { template: template_id.clone(), rev, name: Line::cleaned(&clean_name), harness, model, choices });
        rev_by_v1_id.insert(tpl.id.clone(), (template_id, rev));
    }

    let mut seen_places: BTreeSet<String> = BTreeSet::new();
    for link in &here.it.links {
        let Some(link) = link else {
            report.unreadable.push(Lost { what: format!("{SETUP_TEMPLATES_FILE}: link"), why: "unreadable template link".into() });
            push_unique(&mut report.names, SETUP_TEMPLATES_FILE.into());
            continue;
        };
        let (Told(Some(project_key)), Told(Some(tpl_key)), Told(Some(mode))) = (&link.project_id, &link.template_id, &link.mode) else {
            report.unreadable.push(Lost { what: format!("{SETUP_TEMPLATES_FILE}: link"), why: "unreadable template link fields".into() });
            push_unique(&mut report.names, SETUP_TEMPLATES_FILE.into());
            continue;
        };
        let Some((template_id, max_rev)) = rev_by_v1_id.get(tpl_key).cloned() else {
            report.skipped_templates.push(SkippedTemplate { what: sanitize_for_report(tpl_key), why: "template link references unknown template".into() });
            continue;
        };
        let (effective_rev, pinned) = match mode {
            LinkMode::Pinned => {
                let Some(pin_rev) = u32::try_from(link.pinned_rev).ok().filter(|&r| r > 0 && r <= max_rev) else {
                    report.skipped_templates.push(SkippedTemplate { what: format!("{}:{}", sanitize_for_report(project_key), sanitize_for_report(tpl_key)), why: "invalid pinned revision".into() });
                    push_unique(&mut report.names, SETUP_TEMPLATES_FILE.into());
                    continue;
                };
                let Some(hist) = history_choices.get(&(template_id.clone(), pin_rev)) else {
                    // Never substitute today's selections for a missing historical pinned revision!
                    report.skipped_templates.push(SkippedTemplate {
                        what: format!("{}:{}@r{pin_rev}", sanitize_for_report(project_key), sanitize_for_report(tpl_key)),
                        why: "pinned historical revision missing from template history; refusing to apply current selections".into(),
                    });
                    push_unique(&mut report.names, SETUP_TEMPLATES_FILE.into());
                    continue;
                };
                report.pinned_revisions.push(PinnedTemplateSnapshot {
                    project_key: sanitize_for_report(project_key),
                    template: template_id.clone(),
                    pinned_rev: pin_rev,
                    choices: hist.clone(),
                });
                (pin_rev, true)
            }
            LinkMode::Live => {
                let rev = u32::try_from(link.applied_rev).ok().filter(|&r| r > 0 && r <= max_rev).unwrap_or(max_rev);
                (rev, false)
            }
        };

        let place = if matches!(project_key.as_str(), "chats" | "home") {
            TemplatePlace::Chats(Yes)
        } else if let Ok(place_key) = Place::new(project_key)
            && let Some(&pid) = project_ids.get(&place_key)
        {
            TemplatePlace::Project(pid)
        } else {
            report.unmapped_template_links.push(sanitize_for_report(project_key));
            continue;
        };
        let place_dedup = serde_json::to_string(&place).map_err(io::Error::other)?;
        if staged.links.len() >= TEMPLATE_LINKS_MAX || !seen_places.insert(place_dedup) {
            continue;
        }
        staged.links.push(StagedTemplateLink { place, template: template_id, rev: effective_rev, pinned });
    }

    report.templates_staged = staged.rows.len();
    report.template_links_staged = staged.links.len();
    if !staged.rows.is_empty() {
        let dest = stage.path().join(SETUP_TEMPLATES_FILE);
        safe(&dest);
        let bytes = serde_json::to_vec_pretty(&staged).map_err(io::Error::other)?;
        if bytes.len() > 1024 * 1024 {
            return Err(io::Error::other("staged setup-templates.json exceeds 1 MiB limit"));
        }
        write_atomic(&dest, &bytes, 0o600, Lasts::PowerCut).map_err(io::Error::other)?;
        let readback: StagedSetupTemplates = serde_json::from_slice(&fs::read(&dest)?).map_err(io::Error::other)?;
        if readback != staged {
            return Err(io::Error::other("staged setup-templates.json failed readback verification"));
        }
    }
    Ok(Some(staged))
}

/// Captures a deterministic snapshot of plugins and services state for reload verification.
pub fn capture_snapshot(model: &Model) -> PluginsServicesSnapshot {
    PluginsServicesSnapshot {
        unapproved_plugins: plugins::unapproved_plugins(model),
        approved_plugins_count: plugins::approved_count(model),
        approved_services_count: services::total_count(model),
    }
}

/// Verifies that the reloaded staging store matches the committed snapshot, has ZERO approved
/// plugins, and has ZERO approved services (nothing starts during import).
pub fn verify_snapshot(expected: &PluginsServicesSnapshot, actual: &PluginsServicesSnapshot, report: &PluginsServicesReport) -> io::Result<()> {
    if expected != actual {
        return Err(io::Error::other("reopened staging store diverged from committed plugins/services state"));
    }
    if actual.approved_plugins_count != 0 {
        return Err(io::Error::other("imported plugins must never be pre-approved"));
    }
    if actual.approved_services_count != 0 {
        return Err(io::Error::other("imported services must never be pre-approved"));
    }
    if actual.unapproved_plugins.len() != report.plugins_imported.len() {
        return Err(io::Error::other(format!("unapproved plugin count mismatch: stored {}, report {}", actual.unapproved_plugins.len(), report.plugins_imported.len())));
    }
    for item in &report.plugins_imported {
        let Some(row) = actual.unapproved_plugins.iter().find(|r| r.id == item.plugin_id) else {
            return Err(io::Error::other(format!("missing unapproved plugin {}", item.id)));
        };
        if row.waiting_hash != item.waiting_hash || row.hold != item.hold || row.archived != item.archived {
            return Err(io::Error::other(format!("unapproved plugin {} drifted after reload", item.id)));
        }
    }
    Ok(())
}

/// Full standalone staging entry point for mods->plugins, services inventory, and setup-templates
/// into a `Switch`-owned `VerifiedStage` via the pathless in-memory `DraftStore` pipeline.
pub fn import_plugins_services_and_templates(stage: &VerifiedStage<'_>, project_ids: &BTreeMap<Place, ProjectId>) -> io::Result<PluginsServicesReport> {
    stage.revalidate_pristine(None)?;
    stage.verify_private()?;

    let places = stage.places();
    let v1 = stage.source();
    let budget = stage.draft_budget();
    let max_image_bytes = budget / 2;
    if max_image_bytes < 4096 {
        return Err(io::Error::other("import budget too small for staged store and verification copy"));
    }

    let mut report = PluginsServicesReport::default();
    let prepared = prepare_mods(stage.data_root(), v1, &mut report)?;
    inspect_services(v1, &mut report);

    let draft = Arc::new(Mutex::new(DraftStore::empty(max_image_bytes)));
    let mut core = notes::open_offline_draft(places, Arc::clone(&draft))?;
    let mut accepted_mods = Vec::new();

    let unit = core
        .try_unit(|cx| {
            cx.lasts();
            accepted_mods = stage_plugins_in_unit(cx, v1, &prepared, &mut report)?;
            Ok(())
        })
        .map_err(|_| io::Error::other("offline core broke during plugins/services import"))?;
    unit.map_err(|why| io::Error::other(format!("plugins/services import unit refused: {why}")))?;

    core.check();
    let expected = capture_snapshot(core.model());
    drop(core);

    // Write only accepted, non-conflicting, non-already-matching plugin packages into `<stage>/plugins/<id>/`.
    for idx in accepted_mods {
        let item = &prepared[idx];
        if item.status == PluginPackageStatus::Staged {
            write_staged_plugin(stage.path(), item)?;
        }
    }
    // Stage native `setup-templates.json` into `<stage>/setup-templates.json`.
    let _ = stage_setup_templates(stage, project_ids, &mut report)?;

    // Seal, reload, verify snapshot, and install `core.db` via strict native `NOREPLACE`.
    let mut draft = Arc::try_unwrap(draft).map_err(|_| io::Error::other("draft store still referenced"))?.into_inner().map_err(|_| io::Error::other("draft store lock poisoned"))?;
    let temp = stage.open_temp_db()?;
    let (image, expected_file) = draft.seal_into(temp.meta(), max_image_bytes).map_err(io::Error::other)?;
    if image.len().saturating_mul(2) > budget {
        return Err(io::Error::other("serialized store and verification copy exceed admitted import budget"));
    }
    drop(draft);

    let reload_budget = budget.saturating_sub(image.len());
    let reload_store = Arc::new(Mutex::new(DraftStore::from_image(&image, &expected_file, reload_budget).map_err(io::Error::other)?));
    let reopened = notes::open_offline_draft(places, Arc::clone(&reload_store))?;
    if reload_store.lock().map_err(|_| io::Error::other("reload store lock poisoned"))?.may_lack() {
        return Err(io::Error::other("serialized staging store failed file-identity verification"));
    }
    reopened.check();
    let actual = capture_snapshot(reopened.model());
    verify_snapshot(&expected, &actual, &report)?;
    verify_staged_endpoints(places, v1, &[])?;
    let final_ownership = ownership_digest(places, v1, &[])?;
    drop(reopened);
    drop(reload_store);

    temp.install(&image, vec![], final_ownership)?;
    Ok(report)
}
