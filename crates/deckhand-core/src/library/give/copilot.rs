//! Pure GitHub Copilot CLI session delivery exporter.
//!
//! v1 contract references:
//! - Staged plugin directory with `plugin.json` (`skills`, `agents`), `skills/<slug>/SKILL.md` (+ trusted assets),
//!   and `agents/<slug>.agent.md`, passed via `--plugin-dir` (`skills.odin:1317,1681-1702`,
//!   `subagent_export.odin:36,1326-1348`, `harness_copilot.odin:60-65`). No drafts.
//! - Profile frontmatter (`subagent_export.odin:32,1146-1324`): double-quoted `description`, quoted `tools: [...]`
//!   (unrestricted writer `["*"]`; writer with `excludeTools` or scoped `mcpServers` expands to the 7 writer defaults
//!   minus excluded plus `"<server>/*"` without bare `"*"`; read-only omits `"*"` and `"edit"`, includes `"web"` for
//!   `researcher`), `model:` or `models: [...]` with provider prefix stripped, `reasoningEffort:`, and body strictly
//!   capped at `<= 30,000` Unicode characters at a line boundary. NEVER emits `mcp-servers:` or `modelPolicy`.
//! - Managed-only isolation keeps `COPILOT_HOME` intact and passes `--disable-builtin-mcps` plus
//!   `--disable-mcp-server=<name>` for each user MCP server excluding `"deckhand"` (`harness_copilot.odin:102-150`).

use std::{collections::BTreeSet, sync::Arc};

use deckhand_files::parsers::frontmatter;
use deckhand_protocol::{error::Refusal, text::Line};

use crate::model::place::Place;

use super::{
    ExportFile, ExportOutput, GiveRequest, Given, GivenProfile, claude, clean_mcp_servers, profile_mcp_servers_effective, profile_tool_id, sanitize_scalar, skill_files_under,
    truncate_chars_line_boundary, yaml_double_quote, yaml_list,
};

pub(super) const BODY_MAX_CHARS: usize = 30_000;
const COPILOT_WRITER_DEFAULTS: [&str; 7] = ["read", "search", "edit", "execute", "web", "agent", "todo"];

pub(super) fn export(given: &Given, stage_dir: &Place, req: &GiveRequest) -> Result<ExportOutput, Refusal> {
    let mut files = Vec::new();
    let mut args = Vec::new();
    let mut env = Vec::new();
    let mut emitted_tools = BTreeSet::new();

    // 1. Active skills inside plugin `skills/<slug>/...` (drafts NEVER reach Copilot).
    let mut has_skills = false;
    let mut has_project_skills = false;
    for skill in given.skills.iter().filter(|s| !s.explicit_only) {
        has_skills = true;
        has_project_skills |= skill.is_project_scoped;
        files.extend(skill_files_under("skills", skill)?);
        emitted_tools.insert(Line::cleaned(&format!("skill:{}", skill.name)));
    }

    // 2. Profiles inside plugin `agents/<slug>.agent.md`.
    let mut has_agents = false;
    for profile in given.profiles.iter().filter(|p| p.staged_eligible) {
        has_agents = true;
        let rendered = render_profile(profile);
        files.push(ExportFile::try_new(format!("agents/{}.agent.md", profile.role), Arc::from(rendered.into_bytes()), false)?);
        emitted_tools.insert(profile_tool_id(profile));
    }

    if has_skills || has_agents {
        let mut manifest = serde_json::Map::new();
        manifest.insert("name".into(), serde_json::Value::String(if has_project_skills { "deckhand-project-skills".into() } else { "deckhand-skills".into() }));
        manifest.insert("description".into(), serde_json::Value::String("Deckhand-managed session library".into()));
        manifest.insert("version".into(), serde_json::Value::String("1.0.0".into()));
        if has_skills {
            manifest.insert("skills".into(), serde_json::Value::String("skills/".into()));
        }
        if has_agents {
            manifest.insert("agents".into(), serde_json::Value::String("agents/".into()));
        }
        let json = format!("{}\n", serde_json::Value::Object(manifest));
        files.push(ExportFile::try_new("plugin.json".into(), Arc::from(json.into_bytes()), false)?);
        args.push("--plugin-dir".into());
        args.push(stage_dir.told().into_string());
    }

    // 3. Resolved managed instructions (`instructions.md`).
    if !given.instructions.text.is_empty() {
        files.push(ExportFile::try_new("instructions.md".into(), Arc::from(given.instructions.text.as_bytes()), false)?);
        if let Some(at) = stage_dir.inside("instructions.md") {
            env.push(("DECKHAND_INSTRUCTIONS_FILE".into(), at.told().into_string()));
        }
    }

    // 4. Managed-only isolation: keep `COPILOT_HOME` intact (`harness_copilot.odin:136-150`).
    if given.managed_only.on {
        args.push("--disable-builtin-mcps".into());
        let mut names: Vec<&str> = req.copilot_mcp_server_ids.iter().map(String::as_str).filter(|name| *name != "deckhand" && copilot_mcp_name_ok(name)).collect();
        names.sort_unstable();
        names.dedup();
        for name in names {
            args.push(format!("--disable-mcp-server={name}"));
        }
    }

    Ok(ExportOutput { files, args, env, codex_skills_catalog: None, emitted_tools })
}

/// Render one Copilot `agents/<slug>.agent.md` file (`subagent_export.odin:1282-1324`).
pub(super) fn render_profile(profile: &GivenProfile) -> String {
    let cop_tools = copilot_tools(profile);
    let primary_model = copilot_model_name(profile.model.as_deref().unwrap_or(""));
    let mut fallbacks = Vec::new();
    if !primary_model.is_empty() {
        fallbacks.push(primary_model.clone());
    }
    let mut has_fallback = false;
    for fb in &profile.fallback_models {
        let m = copilot_model_name(fb);
        if m.is_empty() {
            continue;
        }
        has_fallback = true;
        if !fallbacks.contains(&m) {
            fallbacks.push(m);
        }
    }
    let effort = copilot_reasoning_effort(profile.thinking.as_deref().unwrap_or(""));
    let capped_body = truncate_chars_line_boundary(&profile.body, BODY_MAX_CHARS);

    let mut out = String::from("---\nname: ");
    out.push_str(&frontmatter::scalar(&profile.role));
    out.push_str("\ndescription: ");
    out.push_str(&yaml_double_quote(&profile.description));
    out.push('\n');
    out.push_str(&yaml_list("tools", &cop_tools, true));
    if has_fallback && !fallbacks.is_empty() {
        out.push('\n');
        out.push_str(&yaml_list("models", &fallbacks, false));
    } else if !primary_model.is_empty() {
        out.push_str("\nmodel: ");
        out.push_str(&frontmatter::scalar(&primary_model));
    }
    if !effort.is_empty() {
        out.push_str("\nreasoningEffort: ");
        out.push_str(effort);
    }
    out.push_str("\n---\n");
    out.push_str(&capped_body);
    out.push('\n');
    out
}

fn copilot_model_name(raw: &str) -> String {
    let s = sanitize_scalar(raw);
    if s.is_empty() || s.eq_ignore_ascii_case("inherit") {
        return String::new();
    }
    let rest = s.split_once('/').map_or(s.as_str(), |(_, rest)| rest.trim());
    if rest.is_empty() || rest.eq_ignore_ascii_case("inherit") { String::new() } else { rest.to_owned() }
}

fn copilot_reasoning_effort(thinking: &str) -> &'static str {
    match thinking.trim().to_ascii_lowercase().as_str() {
        "minimal" | "low" => "low",
        "medium" => "medium",
        "high" => "high",
        "xhigh" | "max" => "xhigh",
        _ => "",
    }
}

fn copilot_tool_alias(raw: &str) -> String {
    let s = sanitize_scalar(raw);
    if s.is_empty() {
        return String::new();
    }
    if s == "*" {
        return "*".into();
    }
    match s.to_ascii_lowercase().as_str() {
        "read" | "ls" | "view" | "read_file" => "read".into(),
        "search" | "grep" | "glob" | "find" => "search".into(),
        "edit" | "write" | "edit_file" | "write_file" | "notebookedit" => "edit".into(),
        "execute" | "bash" | "shell" | "run_command" => "execute".into(),
        "web" | "web_search" | "web_fetch" | "websearch" | "webfetch" | "search_web" | "fetch_content" | "source_check" | "get_search_content" => "web".into(),
        _ if claude::valid_tool_item(&s) => s,
        _ => String::new(),
    }
}

fn copilot_mcp_server_name_ok(s: &str) -> bool {
    !s.is_empty() && s.len() <= 128 && s.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-' | b'.'))
}

fn copilot_mcp_name_ok(name: &str) -> bool {
    if name.is_empty() || name.len() > 128 || name.starts_with('-') {
        return false;
    }
    if name.bytes().any(|b| b <= 0x20 || b == 0x7f || b == b'=') {
        return false;
    }
    !name.chars().any(|r| r.is_whitespace() || (r as u32 >= 0x80 && r as u32 <= 0x9f))
}

fn append_mcp_tools(out: &mut Vec<String>, profile: &GivenProfile) {
    let (clean_mcps, has_wild) = match &profile.mcp_servers {
        Some(list) => clean_mcp_servers(list, false),
        None => return,
    };
    if has_wild {
        return;
    }
    for srv in clean_mcps {
        if !copilot_mcp_server_name_ok(&srv) {
            continue;
        }
        let pat = format!("{srv}/*");
        if !out.contains(&pat) {
            out.push(pat);
        }
    }
}

fn copilot_tools(profile: &GivenProfile) -> Vec<String> {
    let mut excluded = Vec::new();
    for ex in &profile.without_tools {
        let alias = copilot_tool_alias(ex);
        if !alias.is_empty() && !excluded.contains(&alias) {
            excluded.push(alias);
        }
    }
    let (_, has_mcp_wild, has_mcp_servers) = profile_mcp_servers_effective(profile);
    let restricts_mcps = has_mcp_servers && !has_mcp_wild;

    let mut out = Vec::new();
    if !profile.tools.is_empty() {
        for tok in &profile.tools {
            let alias = copilot_tool_alias(tok);
            if alias.is_empty() || excluded.contains(&alias) {
                continue;
            }
            if profile.read_only && (alias == "*" || alias == "edit") {
                continue;
            }
            if alias == "*" && (restricts_mcps || !excluded.is_empty()) {
                for d in COPILOT_WRITER_DEFAULTS {
                    if !excluded.iter().any(|e| e == d) && !out.iter().any(|t| t == d) {
                        out.push(d.into());
                    }
                }
                continue;
            }
            if !out.contains(&alias) {
                out.push(alias);
            }
        }
        append_mcp_tools(&mut out, profile);
        return out;
    }

    if profile.read_only {
        for d in ["read", "search", "execute"] {
            if !excluded.iter().any(|e| e == d) {
                out.push((*d).into());
            }
        }
        append_mcp_tools(&mut out, profile);
        return out;
    }

    if excluded.is_empty() && !restricts_mcps {
        out.push("*".into());
        return out;
    }
    for d in COPILOT_WRITER_DEFAULTS {
        if !excluded.iter().any(|e| e == d) {
            out.push(d.into());
        }
    }
    append_mcp_tools(&mut out, profile);
    out
}
