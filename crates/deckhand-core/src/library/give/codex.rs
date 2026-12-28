//! Pure OpenAI Codex CLI session delivery exporter.
//!
//! v1 contract references:
//! - Active skills exported to `skills/<slug>/SKILL.md` (+ trusted assets) (`skills.odin:1612-1623`),
//!   plus a compact UTF-16-bounded `<deckhand_skills>` catalog ordered by project-scoped, pinned, uses,
//!   and slug with tag injection neutralized (`skill_assets.odin:1106-1140`). No drafts.
//! - Profiles exported as strict `#[serde(deny_unknown_fields)]` TOML files (`agents/deckhand-<slug>.toml`)
//!   emitting ONLY: `name`, `description`, optional OpenAI-only `model`, optional `model_reasoning_effort`,
//!   `developer_instructions` (with `READ-ONLY ROLE:` prefix for read-only), and optional
//!   `[features]\nshell_tool = false` at the end. NEVER emits `sandbox_mode`, `approval_policy`, or
//!   `mcp_servers` (`subagent_export.odin:1352-1460`).
//! - `-c agents.deckhand_<slug>.config_file="..."` overrides emitted ONLY when Codex version >= floor (0.163.0)
//!   and user did NOT disable agents via `-c agents.enabled=false` / `--config=agents.enabled=false` /
//!   `-c agents={enabled=false}` (`subagent_export.odin:1462-1546`).
//! - Managed-only isolation keeps `CODEX_HOME` intact and emits `-c skills.bundled.enabled=false` plus
//!   `-c mcp_servers.<id>.enabled=false` for user MCP servers excluding `"deckhand"` and any key the user
//!   explicitly set (`harness_codex.odin:126-181`).

use std::{collections::BTreeSet, sync::Arc};

use deckhand_files::secrets;
use deckhand_protocol::{error::Refusal, text::Line, version::Release};

use crate::model::place::Place;

use super::{ExportFile, ExportOutput, GiveRequest, Given, GivenProfile, GivenSkill, profile_tool_id, skill_files_under};

pub(super) const CODEX_AGENTS_MIN_VERSION: Release = Release { major: 0, minor: 163, patch: 0 };
const READONLY_HEADER: &str = "READ-ONLY ROLE: Do not modify, create, or delete files, and do not run mutating shell commands.\n\n";
const SKILLS_CATALOG_MAX_UTF16: usize = 4_000;
const CODEX_DESC_MAX_BYTES: usize = 160;

pub(super) fn export(given: &Given, stage_dir: &Place, req: &GiveRequest) -> Result<ExportOutput, Refusal> {
    let mut files = Vec::new();
    let mut args = Vec::new();
    let mut env = Vec::new();
    let mut emitted_tools = BTreeSet::new();

    // 1. Active skills (`skills/<slug>/SKILL.md` + trusted assets). Drafts NEVER reach Codex.
    let active_skills: Vec<&GivenSkill> = given.skills.iter().filter(|s| !s.explicit_only).collect();
    for skill in &active_skills {
        files.extend(skill_files_under("skills", skill)?);
        emitted_tools.insert(Line::cleaned(&format!("skill:{}", skill.name)));
    }

    // 2. Compact UTF-16-bounded `<deckhand_skills>` catalog for SessionStart (`skill_assets.odin:1121-1140`).
    let codex_skills_catalog = build_skills_catalog(&active_skills, stage_dir, SKILLS_CATALOG_MAX_UTF16);

    // 3. Profiles as strict TOML (`agents/deckhand-<slug>.toml`) + `-c` overrides when allowed.
    let allowed = agents_allowed(req.codex_version, &req.user_args);
    if allowed {
        for profile in given.profiles.iter().filter(|p| p.staged_eligible) {
            let rel = format!("agents/deckhand-{}.toml", profile.role);
            let rendered = render_profile(profile);
            files.push(ExportFile::try_new(rel.clone(), Arc::from(rendered.into_bytes()), false)?);
            emitted_tools.insert(profile_tool_id(profile));
            if let Some(abs) = stage_dir.inside(&rel) {
                let qpath = toml_string(&abs.told().into_string());
                args.push("-c".into());
                args.push(format!("agents.deckhand_{}.config_file={qpath}", profile.role));
            }
        }
    }

    // 4. Resolved managed instructions (`instructions.md`).
    if !given.instructions.text.is_empty() {
        files.push(ExportFile::try_new("instructions.md".into(), Arc::from(given.instructions.text.as_bytes()), false)?);
        if let Some(at) = stage_dir.inside("instructions.md") {
            env.push(("DECKHAND_INSTRUCTIONS_FILE".into(), at.told().into_string()));
        }
    }

    // 5. Managed-only isolation: keep `CODEX_HOME` intact (`harness_codex.odin:159-181`).
    if given.managed_only.on {
        if !user_sets_config_key(&req.user_args, &["skills", "bundled", "enabled"]) {
            args.push("-c".into());
            args.push("skills.bundled.enabled=false".into());
        }
        let mut ids: Vec<&str> = req.codex_mcp_server_ids.iter().map(String::as_str).filter(|id| *id != "deckhand" && valid_mcp_id(id)).collect();
        ids.sort_unstable();
        ids.dedup();
        for id in ids {
            if !user_sets_config_key(&req.user_args, &["mcp_servers", id, "enabled"]) {
                args.push("-c".into());
                args.push(format!("mcp_servers.{id}.enabled=false"));
            }
        }
    }

    Ok(ExportOutput { files, args, env, codex_skills_catalog, emitted_tools })
}

/// Whether Codex agent `-c` overrides may be passed (`subagent_export.odin:1509-1514`).
pub(super) fn agents_allowed(version: Option<Release>, user_args: &[String]) -> bool {
    if version.is_some_and(|v| v < CODEX_AGENTS_MIN_VERSION) {
        return false;
    }
    !user_disabled_agents(user_args)
}

/// Whether user Codex flags explicitly disable agents (`subagent_export.odin:1463-1507`).
pub(super) fn user_disabled_agents(user_args: &[String]) -> bool {
    let check_kv = |kv: &str| -> bool {
        let Some((key, val)) = kv.split_once('=') else { return false };
        let parts: Vec<&str> = key.trim().split('.').map(|p| p.trim().trim_matches(['"', '\''])).collect();
        let v = val.trim().to_ascii_lowercase();
        if parts == ["agents", "enabled"] {
            return matches!(v.as_str(), "false" | "\"false\"" | "'false'");
        }
        if parts == ["agents"] && v.starts_with('{') && v.ends_with('}') {
            let inner = v[1..v.len() - 1].trim();
            for item in inner.split(',') {
                let Some((ik, iv)) = item.split_once('=') else { continue };
                let ik = ik.trim().trim_matches(['"', '\'']);
                let iv = iv.trim();
                if ik == "enabled" && matches!(iv, "false" | "\"false\"" | "'false'") {
                    return true;
                }
            }
        }
        false
    };

    let mut i = 0;
    while i < user_args.len() {
        let a = user_args[i].as_str();
        if a == "-c" || a == "--config" {
            if let Some(next) = user_args.get(i + 1) {
                i += 1;
                if check_kv(next) {
                    return true;
                }
            }
        } else if let Some(rest) = a.strip_prefix("--config=") {
            if check_kv(rest) {
                return true;
            }
        } else if let Some(rest) = a.strip_prefix("-c").filter(|r| !r.is_empty()) {
            let kv = rest.strip_prefix('=').unwrap_or(rest);
            if check_kv(kv) {
                return true;
            }
        }
        i += 1;
    }
    false
}

/// Whether user Codex flags explicitly set a `-c`/`--config` key matching `target` or any prefix of it (`harness_codex.odin:126-157`).
fn user_sets_config_key(user_args: &[String], target: &[&str]) -> bool {
    let matches = |kv: &str| -> bool {
        let Some((key, _)) = kv.split_once('=') else { return false };
        let parts: Vec<&str> = key.trim().split('.').map(|p| p.trim().trim_matches(['"', '\''])).collect();
        !parts.is_empty() && parts.len() <= target.len() && parts.iter().zip(target).all(|(a, b)| a == b)
    };
    let mut i = 0;
    while i < user_args.len() {
        let a = user_args[i].as_str();
        if a == "-c" || a == "--config" {
            if let Some(next) = user_args.get(i + 1) {
                i += 1;
                if matches(next) {
                    return true;
                }
            }
        } else if let Some(rest) = a.strip_prefix("--config=") {
            if matches(rest) {
                return true;
            }
        } else if let Some(rest) = a.strip_prefix("-c").filter(|r| !r.is_empty()) {
            let kv = rest.strip_prefix('=').unwrap_or(rest);
            if matches(kv) {
                return true;
            }
        }
        i += 1;
    }
    false
}

/// Renders strict Codex agent TOML (`subagent_export.odin:1419-1460`).
/// NEVER emits `sandbox_mode`, `approval_policy`, or `mcp_servers`.
pub(super) fn render_profile(profile: &GivenProfile) -> String {
    let mut out = String::new();
    out.push_str("name = ");
    out.push_str(&toml_string(&format!("deckhand_{}", profile.role)));
    out.push_str("\ndescription = ");
    out.push_str(&toml_string(&profile.description));

    let cdx_model = codex_model_name(profile.model.as_deref().unwrap_or(""));
    if !cdx_model.is_empty() {
        out.push_str("\nmodel = ");
        out.push_str(&toml_string(&cdx_model));
    }
    let effort = codex_reasoning_effort(profile.thinking.as_deref().unwrap_or(""));
    if !effort.is_empty() {
        out.push_str("\nmodel_reasoning_effort = \"");
        out.push_str(effort);
        out.push('"');
    }

    let instr = if profile.read_only { format!("{READONLY_HEADER}{}", profile.body) } else { profile.body.clone() };
    out.push_str("\ndeveloper_instructions = ");
    out.push_str(&toml_string(&instr));
    out.push('\n');

    if should_disable_shell(profile) {
        out.push_str("\n[features]\nshell_tool = false\n");
    }
    out
}

/// Only OpenAI/Codex model identifiers pass through (`subagent_export.odin:1353-1374`).
pub(super) fn codex_model_name(raw: &str) -> String {
    let s = super::sanitize_scalar(raw);
    if s.is_empty() || s.eq_ignore_ascii_case("inherit") {
        return String::new();
    }
    if let Some((prov, rest)) = s.split_once('/') {
        let prov = prov.trim().to_ascii_lowercase();
        let rest = rest.trim();
        if rest.is_empty() {
            return String::new();
        }
        return if matches!(prov.as_str(), "openai" | "openai-codex" | "codex") { rest.to_owned() } else { String::new() };
    }
    let low = s.to_ascii_lowercase();
    if low.starts_with("gpt-") || low.contains("codex") || low.starts_with("o1") || low.starts_with("o3") || low.starts_with("o4") { s } else { String::new() }
}

fn codex_reasoning_effort(thinking: &str) -> &'static str {
    match thinking.trim().to_ascii_lowercase().as_str() {
        "minimal" | "low" => "low",
        "medium" => "medium",
        "high" => "high",
        "xhigh" => "xhigh",
        "max" => "max",
        "ultra" => "ultra",
        _ => "",
    }
}

fn is_shell_token(raw: &str) -> bool {
    matches!(raw.trim().to_ascii_lowercase().as_str(), "execute" | "bash" | "shell" | "run_command")
}

fn should_disable_shell(profile: &GivenProfile) -> bool {
    if profile.without_tools.iter().any(|t| is_shell_token(t)) {
        return true;
    }
    if !profile.tools.is_empty() && !profile.tools.iter().any(|t| t.trim() == "*" || is_shell_token(t)) {
        return true;
    }
    false
}

/// Strict TOML basic string escaping (prevents triple-quote, newline, backslash, and control-char injection).
pub(super) fn toml_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 || c as u32 == 0x7f => {
                out.push_str(&format!("\\u{:04X}", c as u32));
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn valid_mcp_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 128 && id.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

fn utf16_len(s: &str) -> usize {
    s.chars().map(char::len_utf16).sum()
}

fn sanitize_catalog_text(s: &str) -> String {
    s.replace("</deckhand_skills>", "[tag]").replace("<deckhand_skills>", "[tag]")
}

fn truncate_utf8_bytes(s: &str, max_bytes: usize) -> &str {
    if s.len() <= max_bytes {
        return s;
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

/// Compact, UTF-16-bounded `<deckhand_skills>` catalog for Codex SessionStart (`skill_assets.odin:1165-1231`).
/// Priority: project-scoped first, then pinned, then higher uses, then slug order.
/// Strict priority cutoff with `(+N more skills)` marker and 160-byte redacted description cap.
fn build_skills_catalog(skills: &[&GivenSkill], stage_dir: &Place, max_utf16: usize) -> Option<String> {
    if skills.is_empty() || max_utf16 == 0 {
        return None;
    }
    let mut ordered: Vec<&GivenSkill> = skills.to_vec();
    ordered.sort_by(|a, b| b.is_project_scoped.cmp(&a.is_project_scoped).then_with(|| b.pinned.cmp(&a.pinned)).then_with(|| b.uses.cmp(&a.uses)).then_with(|| a.name.cmp(&b.name)));
    let header = "<deckhand_skills>\n";
    let footer = "</deckhand_skills>\n";
    let base_len = utf16_len(header) + utf16_len(footer);
    if base_len >= max_utf16 {
        return None;
    }
    let mut body = String::new();
    let mut used = base_len;
    let mut added = 0usize;
    for (idx, skill) in ordered.iter().enumerate() {
        let raw_path = stage_dir.inside(&format!("skills/{}/SKILL.md", skill.name)).map(|p| p.told().into_string()).unwrap_or_default();
        if raw_path.is_empty() {
            continue;
        }
        let path = sanitize_catalog_text(&raw_path);
        let redacted = secrets::hidden(&skill.description);
        let cleaned = sanitize_catalog_text(&super::sanitize_scalar(&redacted));
        let desc = truncate_utf8_bytes(&cleaned, CODEX_DESC_MAX_BYTES);
        let line = if desc.is_empty() { format!("- {} ({path})\n", skill.name) } else { format!("- {}: {desc} ({path})\n", skill.name) };
        let cost = utf16_len(&line);
        let rem_after = ordered.len().saturating_sub(idx + 1);
        let reserve = if rem_after > 0 { utf16_len(&format!("- ... (+{rem_after} more skills)\n")) } else { 0 };
        if used + cost + reserve <= max_utf16 {
            body.push_str(&line);
            used += cost;
            added += 1;
        } else {
            if added > 0 {
                let omitted = ordered.len().saturating_sub(added);
                let note = format!("- ... (+{omitted} more skills)\n");
                if used + utf16_len(&note) <= max_utf16 {
                    body.push_str(&note);
                }
            }
            break;
        }
    }
    if added == 0 {
        return None;
    }
    Some(format!("{header}{body}{footer}"))
}
