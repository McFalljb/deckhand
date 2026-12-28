//! Pure Claude Code session delivery exporter.
//!
//! v1 contract references:
//! - Staged plugin directory with `.claude-plugin/plugin.json`, `skills/<slug>/SKILL.md` (+ trusted assets),
//!   `agents/<slug>.md`, and `commands/<name>.md`, passed via `--plugin-dir` (`skills.odin:1315,1626-1647`,
//!   `subagent_export.odin:805-863`, `harness_claude.odin:45-48`).
//! - Tool mapping (`harness_claude.odin:8-11`, `subagent_export.odin:770-802`): `read->Read`, `search->Grep,Glob`,
//!   `edit->Edit,Write,NotebookEdit`, `execute->Bash`, `web->WebSearch,WebFetch`; read-only with 0 tools disallows
//!   `Edit, Write, NotebookEdit`.
//! - Optional `--agents <json>` ONLY for global user-owned profiles (NEVER project `.deckhand/agents/*.md`),
//!   ONLY when explicitly setting non-wildcard `mcpServers` or valid `permissionMode`, excluding Claude built-in
//!   names (`general-purpose`, `explore`, `plan`, `statusline-setup`, `claude-code-guide`), suppressed when the
//!   user already passed `--agents` or `--agents=...`, and strictly capped at `<= 128 KiB`
//!   (`subagent_export.odin:33,884-989`, `subagent_export_test.odin:229`).
//! - Managed-only isolation: `--setting-sources project,local` (unless user passed `--setting-sources`),
//!   `--strict-mcp-config --mcp-config {"mcpServers":{}}` (unless enterprise managed-mcp exists or user passed
//!   `--strict-mcp-config`/`--mcp-config`), plus `ENABLE_CLAUDEAI_MCP_SERVERS=false` (`harness_claude.odin:82,106-120`).

use std::{collections::BTreeSet, sync::Arc};

use deckhand_files::parsers::frontmatter;
use deckhand_protocol::{error::Refusal, text::Line};

use crate::model::place::Place;

use super::{ExportFile, ExportOutput, GiveRequest, Given, GivenProfile, ProfileOrigin, clean_mcp_servers, profile_mcp_servers_effective, profile_tool_id, skill_files_under};

pub(super) const AGENTS_JSON_MAX_BYTES: usize = 128 * 1024;
const GLOBAL_PLUGIN_JSON: &str = "{\"name\":\"deckhand-skills\",\"description\":\"Deckhand-managed session library\",\"version\":\"1.0.0\"}\n";
const PROJECT_PLUGIN_JSON: &str = "{\"name\":\"deckhand-project-skills\",\"description\":\"Deckhand-managed project session library\",\"version\":\"1.0.0\"}\n";
const CLAUDE_BUILTINS: [&str; 5] = ["general-purpose", "explore", "plan", "statusline-setup", "claude-code-guide"];

pub(super) fn export(given: &Given, stage_dir: &Place, req: &GiveRequest) -> Result<ExportOutput, Refusal> {
    let mut files = Vec::new();
    let mut args = Vec::new();
    let mut env = Vec::new();
    let mut emitted_tools = BTreeSet::new();

    // 1. Active skills inside plugin `skills/<slug>/...` (drafts NEVER reach Claude).
    let mut has_project_skills = false;
    let mut has_plugin_content = false;
    for skill in given.skills.iter().filter(|s| !s.explicit_only) {
        has_project_skills |= skill.is_project_scoped;
        has_plugin_content = true;
        files.extend(skill_files_under("skills", skill)?);
        emitted_tools.insert(Line::cleaned(&format!("skill:{}", skill.name)));
    }

    // 2. Profiles inside plugin `agents/<slug>.md` (gated: profiles with lint errors or empty custom body skipped).
    for profile in &given.profiles {
        if !profile.staged_eligible {
            continue;
        }
        has_plugin_content = true;
        let rendered = render_profile(profile);
        files.push(ExportFile::try_new(format!("agents/{}.md", profile.role), Arc::from(rendered.into_bytes()), false)?);
        emitted_tools.insert(profile_tool_id(profile));
    }

    // 3. Managed prompts as Claude commands (`commands/<name>.md`).
    for prompt in given.prompts.iter().filter(|p| !p.is_bundled) {
        has_plugin_content = true;
        files.push(ExportFile::try_new(format!("commands/{}.md", prompt.name), Arc::from(prompt.text.as_bytes()), false)?);
        emitted_tools.insert(Line::cleaned(&format!("prompt:{}", prompt.name)));
    }

    if has_plugin_content {
        let manifest = if has_project_skills { PROJECT_PLUGIN_JSON } else { GLOBAL_PLUGIN_JSON };
        files.push(ExportFile::try_new(".claude-plugin/plugin.json".into(), Arc::from(manifest.as_bytes()), false)?);
        args.push("--plugin-dir".into());
        args.push(stage_dir.told().into_string());
    }

    // 4. Optional `--agents` JSON (global user-owned only, no wildcards/built-ins, suppressed by user `--agents`, <= 128 KiB).
    if !user_passed_flag(&req.user_args, "--agents")
        && let Some(json) = agents_json_arg(&given.profiles)
    {
        args.push("--agents".into());
        args.push(json);
    }

    // 5. Resolved managed instructions (`instructions.md`).
    if !given.instructions.text.is_empty() {
        files.push(ExportFile::try_new("instructions.md".into(), Arc::from(given.instructions.text.as_bytes()), false)?);
        if let Some(at) = stage_dir.inside("instructions.md") {
            env.push(("DECKHAND_INSTRUCTIONS_FILE".into(), at.told().into_string()));
        }
    }

    // 6. Managed-only isolation (`harness_claude.odin:82,106-120`).
    if given.managed_only.on {
        if !user_passed_flag(&req.user_args, "--setting-sources") {
            args.push("--setting-sources".into());
            args.push("project,local".into());
        }
        if !req.claude_has_managed_mcp && !user_passed_flag(&req.user_args, "--strict-mcp-config") && !user_passed_flag(&req.user_args, "--mcp-config") {
            args.push("--strict-mcp-config".into());
            args.push("--mcp-config".into());
            args.push(r#"{"mcpServers":{}}"#.into());
        }
        env.push(("ENABLE_CLAUDEAI_MCP_SERVERS".into(), "false".into()));
    }

    Ok(ExportOutput { files, args, env, codex_skills_catalog: None, emitted_tools })
}

/// Render one profile as Claude Code `agents/<slug>.md` (`subagent_export.odin:805-848`).
pub(super) fn render_profile(profile: &GivenProfile) -> String {
    let eff_model = claude_model_name(profile.model.as_deref().unwrap_or(""));
    let eff_effort = claude_effort_from_thinking(profile.thinking.as_deref().unwrap_or(""));
    let (cl_tools, cl_disallowed) = claude_tools(profile);

    let mut out = String::from("---\nname: ");
    out.push_str(&frontmatter::scalar(&profile.role));
    out.push_str("\ndescription: ");
    out.push_str(&frontmatter::scalar(&profile.description));
    if !eff_model.is_empty() {
        out.push_str("\nmodel: ");
        out.push_str(&frontmatter::scalar(&eff_model));
    }
    if !eff_effort.is_empty() {
        out.push_str("\neffort: ");
        out.push_str(eff_effort);
    }
    if !cl_tools.is_empty() {
        out.push_str("\ntools: ");
        out.push_str(&cl_tools.join(", "));
    }
    if !cl_disallowed.is_empty() {
        out.push_str("\ndisallowedTools: ");
        out.push_str(&cl_disallowed.join(", "));
    }
    if !profile.skills.is_empty() {
        out.push_str("\nskills: ");
        out.push_str(&profile.skills.join(", "));
    }
    if let Some(isolation) = &profile.isolation {
        out.push_str("\nisolation: ");
        out.push_str(&frontmatter::scalar(isolation));
    }
    out.push_str("\n---\n");
    out.push_str(&profile.body);
    out.push('\n');
    out
}

/// Build the optional Claude `--agents` JSON argument (`subagent_export.odin:893-989`).
pub(super) fn agents_json_arg(profiles: &[GivenProfile]) -> Option<String> {
    let mut out = String::new();
    let mut count = 0usize;

    for profile in profiles {
        if !profile.staged_eligible {
            continue;
        }
        // Security: project `.deckhand/agents/*.md` MUST NEVER be promoted into high-precedence `--agents` JSON.
        if profile.origin != ProfileOrigin::Global {
            continue;
        }
        // Never shadow/hijack Claude Code's own built-in subagent names via `--agents`.
        if is_claude_builtin(&profile.role) {
            continue;
        }

        let (explicit_mcps, has_wild) = match &profile.mcp_servers {
            Some(list) => clean_mcp_servers(list, false),
            None => (vec![], false),
        };
        let (_, _, force_empty_mcp) = profile_mcp_servers_effective(profile);
        let use_mcps = !has_wild && !explicit_mcps.is_empty();
        // A read-only profile with unspecified mcpServers gets an explicit empty list if promoted via permissionMode;
        // promotion itself still triggers ONLY on explicit non-wildcard mcpServers or permissionMode (`subagent_export.odin:919-922`).
        let use_perm = profile.permission_mode.is_some();
        if !use_mcps && !use_perm {
            continue;
        }

        let (cl_tools, cl_disallowed) = claude_tools(profile);
        let mut obj = serde_json::Map::new();
        obj.insert("description".into(), serde_json::Value::String(profile.description.clone()));
        obj.insert("prompt".into(), serde_json::Value::String(profile.body.clone()));
        if !cl_tools.is_empty() {
            obj.insert("tools".into(), serde_json::Value::Array(cl_tools.into_iter().map(serde_json::Value::String).collect()));
        }
        if !cl_disallowed.is_empty() {
            obj.insert("disallowedTools".into(), serde_json::Value::Array(cl_disallowed.into_iter().map(serde_json::Value::String).collect()));
        }
        let eff_model = claude_model_name(profile.model.as_deref().unwrap_or(""));
        if !eff_model.is_empty() {
            obj.insert("model".into(), serde_json::Value::String(eff_model));
        }
        let eff_effort = claude_effort_from_thinking(profile.thinking.as_deref().unwrap_or(""));
        if !eff_effort.is_empty() {
            obj.insert("effort".into(), serde_json::Value::String(eff_effort.into()));
        }
        if !profile.skills.is_empty() {
            obj.insert("skills".into(), serde_json::Value::Array(profile.skills.iter().cloned().map(serde_json::Value::String).collect()));
        }
        if let Some(isolation) = &profile.isolation {
            obj.insert("isolation".into(), serde_json::Value::String(isolation.clone()));
        }
        if use_mcps {
            obj.insert("mcpServers".into(), serde_json::Value::Array(explicit_mcps.into_iter().map(serde_json::Value::String).collect()));
        } else if force_empty_mcp && profile.read_only {
            obj.insert("mcpServers".into(), serde_json::Value::Array(vec![]));
        }
        if let Some(perm) = &profile.permission_mode {
            obj.insert("permissionMode".into(), serde_json::Value::String(perm.clone()));
        }

        let key_json = serde_json::to_string(&profile.role).ok()?;
        let val_json = serde_json::to_string(&serde_json::Value::Object(obj)).ok()?;
        let entry_json = format!("{key_json}:{val_json}");

        // Enforce hard size cap (prefix '{' or ',' + entry_json + closing '}') so argv stays bounded.
        if out.len() + 1 + entry_json.len() + 1 > AGENTS_JSON_MAX_BYTES {
            continue;
        }
        out.push(if count == 0 { '{' } else { ',' });
        out.push_str(&entry_json);
        count += 1;
    }

    if count == 0 {
        return None;
    }
    out.push('}');
    Some(out)
}

fn is_claude_builtin(slug: &str) -> bool {
    let low = slug.trim().to_ascii_lowercase();
    CLAUDE_BUILTINS.contains(&low.as_str())
}

fn user_passed_flag(user_args: &[String], flag: &str) -> bool {
    let eq = format!("{flag}=");
    user_args.iter().any(|a| a == flag || a.starts_with(&eq))
}

fn claude_model_name(raw: &str) -> String {
    let s = raw.trim();
    if s.is_empty() || s.eq_ignore_ascii_case("inherit") {
        return String::new();
    }
    let Some((prov, rest)) = s.split_once('/') else {
        return s.to_owned();
    };
    let prov = prov.to_ascii_lowercase();
    let rest = rest.trim();
    if rest.is_empty() {
        return String::new();
    }
    if prov == "anthropic" || prov == "claude-bridge" || prov.starts_with("claude-bridge-") { rest.to_owned() } else { String::new() }
}

fn claude_effort_from_thinking(thinking: &str) -> &'static str {
    match thinking.trim().to_ascii_lowercase().as_str() {
        "minimal" | "low" => "low",
        "medium" => "medium",
        "high" => "high",
        "xhigh" | "max" => "max",
        _ => "",
    }
}

pub(super) fn valid_tool_item(s: &str) -> bool {
    let bytes = s.as_bytes();
    if bytes.is_empty() {
        return false;
    }
    if b"-?:,[]{}#&*!|>'\"%@`~".contains(&bytes[0]) {
        return false;
    }
    bytes.iter().all(|&c| c >= 0x20 && c != 0x7f && !b":,#\"'\\[]{}".contains(&c))
}

fn expand_claude_token(out: &mut Vec<String>, token: &str) {
    let push_unique = |out: &mut Vec<String>, s: &str| {
        if valid_tool_item(s) && !out.iter().any(|existing| existing == s) {
            out.push(s.to_owned());
        }
    };
    match token.trim() {
        "" => {}
        "read" => push_unique(out, "Read"),
        "search" => {
            push_unique(out, "Grep");
            push_unique(out, "Glob");
        }
        "edit" => {
            push_unique(out, "Edit");
            push_unique(out, "Write");
            push_unique(out, "NotebookEdit");
        }
        "execute" => push_unique(out, "Bash"),
        "web" => {
            push_unique(out, "WebSearch");
            push_unique(out, "WebFetch");
        }
        other => push_unique(out, other),
    }
}

fn claude_tools(profile: &GivenProfile) -> (Vec<String>, Vec<String>) {
    let mut disallowed = Vec::new();
    for ex in &profile.without_tools {
        expand_claude_token(&mut disallowed, ex);
    }

    let mut raw_tools = Vec::new();
    if !profile.tools.is_empty() {
        for tok in &profile.tools {
            expand_claude_token(&mut raw_tools, tok);
        }
    } else if profile.read_only {
        for tok in ["read", "search", "execute"] {
            expand_claude_token(&mut raw_tools, tok);
        }
    }

    let tools: Vec<String> = raw_tools.into_iter().filter(|t| !disallowed.contains(t)).collect();
    if profile.read_only && tools.is_empty() {
        for wt in ["Edit", "Write", "NotebookEdit"] {
            if !disallowed.iter().any(|existing| existing == wt) {
                disallowed.push(wt.into());
            }
        }
    }
    (tools, disallowed)
}
