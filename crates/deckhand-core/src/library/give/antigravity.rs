//! Pure Antigravity (`agy`) session delivery exporter.
//!
//! v1 contract references:
//! - Skills plugin ALWAYS emits `plugin.json` and `hooks.json` even when 0 skills apply, plus active
//!   `skills/<slug>/SKILL.md` (+ trusted assets) (`skills.odin:1319,1652-1679`). No drafts.
//! - Shared Antigravity profiles (`given.scope.shared_profile == true`) are strictly global-only: NEVER
//!   include project-scoped skills, project `.deckhand/agents/` profiles, or `projects:`-restricted global
//!   profiles (`skills.odin:1505,1660`, `subagent_export.odin:1122-1126`).
//! - Subagents plugin (`subagents/plugin.json` + `subagents/agents/<slug>.md`) maps model tiers
//!   (`inherit | flash_lite | flash | pro`) on token boundaries, enforces the strict 12-tool allowlist
//!   (where `search` maps to `read_file`, NOT `run_command`), ALWAYS emits `tools: [...]` for read-only
//!   profiles EVEN WHEN EMPTY (`tools: []`), and materializes writer defaults minus excluded tools
//!   (`subagent_export.odin:994-1141`, `subagent_frontmatter.odin:454-471`, `harness_agy.odin:14-17`).
//! - Read-only profiles with unspecified `mcp_servers` get `mcpServers: []` so harnesses never grant all servers.
//! - Managed-only isolation sets `DECKHAND_AGY_MANAGED_ONLY=1` (`harness_agy.odin:89`).
//! - ZERO writes to `~/.gemini/`.

use std::{collections::BTreeSet, sync::Arc};

use deckhand_files::parsers::frontmatter;
use deckhand_protocol::{error::Refusal, text::Line};

use crate::model::place::Place;

use super::{ExportFile, ExportOutput, GiveRequest, Given, GivenProfile, ProfileOrigin, profile_mcp_servers_effective, profile_tool_id, skill_files_under, yaml_list};

const SKILLS_PLUGIN_JSON: &str = "{\"name\":\"deckhand-skills\"}\n";
const SKILLS_HOOKS_JSON: &str = "{\"hooks\":{\"SessionStart\":[],\"PostToolUse\":[]}}\n";
const SUBAGENTS_PLUGIN_JSON: &str = "{\"name\":\"deckhand-subagents\",\"version\":\"1.0.0\",\"description\":\"Deckhand managed subagents\"}\n";

const AGY_ALLOWED_TOOLS: [&str; 12] =
    ["read_file", "edit_file", "write_file", "run_command", "search_web", "send_message", "list_resources", "read_resource", "update_steps", "ask_question", "manage_task", "schedule"];

pub(super) fn export(given: &Given, stage_dir: &Place, _req: &GiveRequest) -> Result<ExportOutput, Refusal> {
    let mut files = Vec::new();
    let args = Vec::new();
    let mut env = Vec::new();
    let mut emitted_tools = BTreeSet::new();

    // 1. Skills plugin: ALWAYS emit `plugin.json` + `hooks.json`, even when 0 skills apply (`skills.odin:1656-1679`).
    files.push(ExportFile::try_new("plugin.json".into(), Arc::from(SKILLS_PLUGIN_JSON.as_bytes()), false)?);
    files.push(ExportFile::try_new("hooks.json".into(), Arc::from(SKILLS_HOOKS_JSON.as_bytes()), false)?);
    for skill in given.skills.iter().filter(|s| !s.explicit_only) {
        if given.scope.shared_profile && skill.is_project_scoped {
            continue;
        }
        files.extend(skill_files_under("skills", skill)?);
        emitted_tools.insert(Line::cleaned(&format!("skill:{}", skill.name)));
    }

    // 2. Subagents plugin (`subagents/plugin.json` + `subagents/agents/<slug>.md`).
    //    Shared profiles NEVER receive project `.deckhand/agents/` or `projects:`-restricted global profiles.
    let subagents: Vec<&GivenProfile> = given.profiles.iter().filter(|p| p.staged_eligible && (!given.scope.shared_profile || (p.origin == ProfileOrigin::Global && !p.is_project_scoped))).collect();
    if !subagents.is_empty() {
        files.push(ExportFile::try_new("subagents/plugin.json".into(), Arc::from(SUBAGENTS_PLUGIN_JSON.as_bytes()), false)?);
        for profile in subagents {
            let rendered = render_profile(profile);
            files.push(ExportFile::try_new(format!("subagents/agents/{}.md", profile.role), Arc::from(rendered.into_bytes()), false)?);
            emitted_tools.insert(profile_tool_id(profile));
        }
    }

    // 3. Resolved managed instructions (`instructions.md`).
    if !given.instructions.text.is_empty() {
        files.push(ExportFile::try_new("instructions.md".into(), Arc::from(given.instructions.text.as_bytes()), false)?);
        if let Some(at) = stage_dir.inside("instructions.md") {
            env.push(("DECKHAND_INSTRUCTIONS_FILE".into(), at.told().into_string()));
        }
    }

    // 4. Managed-only isolation (global default only for Antigravity, `harness_agy.odin:89`).
    if given.managed_only.on {
        env.push(("DECKHAND_AGY_MANAGED_ONLY".into(), "1".into()));
    }

    Ok(ExportOutput { files, args, env, codex_skills_catalog: None, emitted_tools })
}

/// Render one Antigravity subagent markdown file (`subagent_export.odin:1089-1120`).
pub(super) fn render_profile(profile: &GivenProfile) -> String {
    let tier = model_tier(profile.model.as_deref().unwrap_or(""));
    let (agy_tools, emit_tools) = agy_tools(profile);
    let (clean_mcps, _, emit_mcps) = profile_mcp_servers_effective(profile);

    let mut out = String::from("---\nname: ");
    out.push_str(&frontmatter::scalar(&profile.role));
    out.push_str("\ndescription: ");
    out.push_str(&frontmatter::scalar(&profile.description));
    out.push_str("\nsubagent: true\nmainAgent: false\nmodel: ");
    out.push_str(tier);
    if emit_tools {
        out.push('\n');
        out.push_str(&yaml_list("tools", &agy_tools, false));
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
    out.push_str(&profile.body);
    out.push('\n');
    out
}

/// Map any model identifier to one of Antigravity's subagent tiers (`subagent_export.odin:994-1037`).
pub(super) fn model_tier(raw: &str) -> &'static str {
    let s = raw.trim().to_ascii_lowercase();
    if s.is_empty() || s == "inherit" || s == "default" {
        return "inherit";
    }
    if s == "flash_lite" || s == "flash-lite" {
        return "flash_lite";
    }
    if s == "flash" {
        return "flash";
    }
    if s == "pro" {
        return "pro";
    }
    if has_token(&s, "flash-lite") || has_token(&s, "flash_lite") || has_token(&s, "haiku") || has_token(&s, "mini") || has_token(&s, "nano") {
        return "flash_lite";
    }
    if has_token(&s, "sonnet") || has_token(&s, "flash") {
        return "flash";
    }
    if has_token(&s, "opus") || has_token(&s, "pro") || has_token(&s, "neon") || has_token(&s, "codex") || has_token(&s, "gpt-5") || has_token(&s, "o3") || has_token(&s, "o4") {
        return "pro";
    }
    "inherit"
}

fn has_token(s: &str, tok: &str) -> bool {
    if tok.is_empty() || s.len() < tok.len() {
        return false;
    }
    let is_delim = |c: u8| matches!(c, b'-' | b'_' | b'/' | b'.' | b' ' | b':');
    let bytes = s.as_bytes();
    let mut pos = 0;
    while pos <= s.len() - tok.len() {
        let Some(idx) = s[pos..].find(tok) else { return false };
        let start = pos + idx;
        let end = start + tok.len();
        let left_ok = start == 0 || is_delim(bytes[start - 1]);
        let right_ok = end == s.len() || is_delim(bytes[end]);
        if left_ok && right_ok {
            return true;
        }
        pos = start + 1;
    }
    false
}

pub(super) fn tool_allowed(t: &str) -> bool {
    AGY_ALLOWED_TOOLS.contains(&t)
}

fn expand_agy_token(out: &mut Vec<String>, token: &str) {
    let push_unique = |out: &mut Vec<String>, s: &str| {
        if tool_allowed(s) && !out.iter().any(|existing| existing == s) {
            out.push(s.to_owned());
        }
    };
    match token.trim() {
        "" => {}
        "read" | "search" => push_unique(out, "read_file"),
        "edit" => {
            push_unique(out, "edit_file");
            push_unique(out, "write_file");
        }
        "execute" => push_unique(out, "run_command"),
        "web" => push_unique(out, "search_web"),
        other => push_unique(out, other),
    }
}

/// Strict allowlisted Antigravity tool set (`subagent_export.odin:1040-1086`).
/// Read-only ALWAYS emits `tools: [...]` even if empty `[]` so agy never grants unrestricted write tools.
fn agy_tools(profile: &GivenProfile) -> (Vec<String>, bool) {
    let mut clean_dis = Vec::new();
    for ex in &profile.without_tools {
        expand_agy_token(&mut clean_dis, ex);
    }

    let mut raw_tools = Vec::new();
    if !profile.tools.is_empty() {
        for tok in &profile.tools {
            expand_agy_token(&mut raw_tools, tok);
        }
    } else if profile.read_only {
        for tok in ["read", "search", "execute"] {
            expand_agy_token(&mut raw_tools, tok);
        }
    }

    let mut clean_tools: Vec<String> = raw_tools.into_iter().filter(|t| !clean_dis.contains(t)).collect();
    if !profile.tools.is_empty() {
        return (clean_tools, true);
    }
    if profile.read_only {
        // Always emit explicit `tools: [...]` (even if empty `[]`) so agy never falls back to writer tools.
        return (clean_tools, true);
    }
    if !clean_dis.is_empty() {
        for dt in ["read_file", "edit_file", "write_file", "run_command", "search_web"] {
            if !clean_dis.iter().any(|d| d == dt) && !clean_tools.iter().any(|t| t == dt) {
                clean_tools.push(dt.into());
            }
        }
        return (clean_tools, true);
    }
    (vec![], false)
}
