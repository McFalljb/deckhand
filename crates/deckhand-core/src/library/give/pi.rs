//! Pure Pi session delivery exporter.
//!
//! v1 contract references:
//! - Active skills exported to `skills/<slug>/SKILL.md` (+ trusted assets) and passed via `--skill`
//!   (`skills.odin:1612-1623`, `harness_pi.odin:50-52`).
//! - Draft skills exported ONLY to `explicit/<slug>/SKILL.md`, NEVER passed to `--skill`, and listed in
//!   `DECKHAND_PI_SKILL_DIRS` so Pi can request a draft explicitly by name without discovering it
//!   (`skills.odin:1545-1557`, `harness_pi.odin:74-80`, `skill_assets.odin:1048-1066`).
//! - Managed prompts exported to `prompts/<name>.md` and passed via `--prompt-template`; global managed
//!   prompts replacing bundled Pi prompts suppress `prompt:pi:<name>` in `DECKHAND_TOOLS_OFF`
//!   (`harness_pi.odin:58-60,81-92`, `catalog_sources.odin:203-207`).
//! - Managed-only isolation (non-Atlas tabs only): `--no-skills`, `--no-prompt-templates`, `--no-mcp`
//!   (skipping flags already passed by the user; NEVER `--no-extensions`); sets `DECKHAND_AGY_MANAGED_ONLY=1`
//!   when the library default managed-only policy is on (`harness_pi.odin:66,94,112,119-133`).

use std::{collections::BTreeSet, sync::Arc};

use deckhand_files::parsers::frontmatter;
use deckhand_protocol::{error::Refusal, text::Line};

use crate::model::place::Place;

use super::{ExportFile, ExportOutput, GiveRequest, Given, GivenProfile, profile_mcp_servers_effective, profile_tool_id, skill_files_under, yaml_list};

/// Export Pi's files, arguments and environment purely from `given` and `req`.
pub(super) fn export(given: &Given, stage_dir: &Place, req: &GiveRequest) -> Result<ExportOutput, Refusal> {
    let mut files = Vec::new();
    let mut args = Vec::new();
    let mut env = Vec::new();
    let mut emitted_tools = BTreeSet::new();

    // 1. Active discovery skills (`skills/<slug>/...`) and Pi-only explicit draft skills (`explicit/<slug>/...`).
    let mut has_discovery_skills = false;
    let mut has_explicit_drafts = false;
    for skill in &given.skills {
        if skill.explicit_only {
            has_explicit_drafts = true;
            files.extend(skill_files_under("explicit", skill)?);
        } else {
            has_discovery_skills = true;
            files.extend(skill_files_under("skills", skill)?);
            emitted_tools.insert(Line::cleaned(&format!("skill:{}", skill.name)));
        }
    }
    let mut pi_skill_dirs = Vec::new();
    if has_discovery_skills && let Some(dir) = stage_dir.inside("skills") {
        let dir_str = dir.told().into_string();
        args.push("--skill".into());
        args.push(dir_str.clone());
        pi_skill_dirs.push(dir_str);
    }
    if has_explicit_drafts && let Some(dir) = stage_dir.inside("explicit") {
        // Drafts NEVER enter `--skill`; only `DECKHAND_PI_SKILL_DIRS` so Pi can open them by name.
        pi_skill_dirs.push(dir.told().into_string());
    }
    if !pi_skill_dirs.is_empty() {
        let json = serde_json::to_string(&pi_skill_dirs).unwrap_or_else(|_| "[]".into());
        env.push(("DECKHAND_PI_SKILL_DIRS".into(), json));
    }

    // 2. Profiles (`agents/<slug>.md`) rendered strictly from authorized `GivenProfile` fields.
    for profile in &given.profiles {
        let rendered = render_profile(profile);
        files.push(ExportFile::try_new(format!("agents/{}.md", profile.role), Arc::from(rendered.into_bytes()), false)?);
        emitted_tools.insert(profile_tool_id(profile));
    }

    // 3. Managed prompts (`prompts/<name>.md`) passed via `--prompt-template`.
    for prompt in &given.prompts {
        let rel = format!("prompts/{}.md", prompt.name);
        files.push(ExportFile::try_new(rel.clone(), Arc::from(prompt.text.as_bytes()), false)?);
        if prompt.is_bundled {
            emitted_tools.insert(Line::cleaned(&format!("prompt:pi:{}", prompt.name)));
        } else {
            emitted_tools.insert(Line::cleaned(&format!("prompt:{}", prompt.name)));
        }
        if let Some(at) = stage_dir.inside(&rel) {
            args.push("--prompt-template".into());
            args.push(at.told().into_string());
        }
    }

    // 4. Resolved managed instructions (`instructions.md`).
    if !given.instructions.text.is_empty() {
        files.push(ExportFile::try_new("instructions.md".into(), Arc::from(given.instructions.text.as_bytes()), false)?);
        if let Some(at) = stage_dir.inside("instructions.md") {
            env.push(("DECKHAND_INSTRUCTIONS_FILE".into(), at.told().into_string()));
        }
    }

    // 5. Disabled runtime tool ids (`DECKHAND_TOOLS_OFF`): only runtime ids (`subagent:`, `profile:project:`,
    //    `skill:`, `prompt:pi:`), sorted, never paths or arbitrary keys (`harness_pi.odin:81-92`).
    let mut off: Vec<String> = given
        .off_tool_ids
        .iter()
        .map(|id| id.as_str())
        .filter(|id| !id.contains('/') && (id.starts_with("subagent:") || id.starts_with("profile:project:") || id.starts_with("skill:") || id.starts_with("prompt:pi:")))
        .map(str::to_owned)
        .collect();
    for suppressed in &given.suppressed_bundled_prompts {
        let id = format!("prompt:pi:{suppressed}");
        if !off.contains(&id) {
            off.push(id);
        }
    }
    off.sort();
    off.dedup();
    if !off.is_empty() {
        let json = serde_json::to_string(&off).unwrap_or_else(|_| "[]".into());
        env.push(("DECKHAND_TOOLS_OFF".into(), json));
    }

    // 6. Managed-only isolation (non-Atlas tabs only; never `--no-extensions`).
    if !super::super::pi_native_skills_active(&given.scope.harness, &given.managed_only, req.is_atlas) {
        args.extend(managed_only_args(&req.user_args));
    }
    if !req.is_atlas && given.managed_only.everywhere {
        env.push(("DECKHAND_AGY_MANAGED_ONLY".into(), "1".into()));
    }

    Ok(ExportOutput { files, args, env, codex_skills_catalog: None, emitted_tools })
}

/// Pure Pi profile preview/export rendered strictly from authorized `GivenProfile` fields
/// (never leaks raw foreign `projects:` paths, unfiltered skill references, or stale base text).
pub(super) fn render_profile(profile: &GivenProfile) -> String {
    let (clean_mcps, _, emit_mcps) = profile_mcp_servers_effective(profile);
    let mut out = String::from("---\nname: ");
    out.push_str(&frontmatter::scalar(&profile.role));
    out.push_str("\ndescription: ");
    out.push_str(&frontmatter::scalar(&profile.description));
    out.push_str("\nmode: ");
    out.push_str(&frontmatter::scalar(&profile.mode));
    if let Some(model) = &profile.model {
        out.push_str("\nmodel: ");
        out.push_str(&frontmatter::scalar(model));
    }
    if let Some(thinking) = &profile.thinking {
        out.push_str("\nthinking: ");
        out.push_str(&frontmatter::scalar(thinking));
    }
    if !profile.fallback_models.is_empty() {
        out.push('\n');
        out.push_str(&yaml_list("fallbackModels", &profile.fallback_models, false));
    }
    if !profile.tools.is_empty() {
        out.push('\n');
        out.push_str(&yaml_list("tools", &profile.tools, false));
    }
    if !profile.without_tools.is_empty() {
        out.push('\n');
        out.push_str(&yaml_list("excludeTools", &profile.without_tools, false));
    }
    if !profile.skills.is_empty() {
        out.push('\n');
        out.push_str(&yaml_list("skills", &profile.skills, false));
    }
    if emit_mcps {
        out.push('\n');
        out.push_str(&yaml_list("mcpServers", &clean_mcps, false));
    }
    out.push_str("\n---\n");
    if !profile.body.is_empty() {
        out.push_str(&profile.body);
        if !profile.body.ends_with('\n') {
            out.push('\n');
        }
    }
    out
}

/// Per-run isolation flags for Pi when "Only what Deckhand assigns" is active (`harness_pi.odin:123-133`).
fn managed_only_args(user_args: &[String]) -> Vec<String> {
    let has = |names: &[&str]| user_args.iter().any(|a| names.contains(&a.as_str()));
    let mut out = Vec::with_capacity(3);
    if !has(&["--no-skills", "-ns"]) {
        out.push("--no-skills".into());
    }
    if !has(&["--no-prompt-templates", "-np"]) {
        out.push("--no-prompt-templates".into());
    }
    if !has(&["--no-mcp"]) {
        out.push("--no-mcp".into());
    }
    out
}
