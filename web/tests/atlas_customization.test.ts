import { test } from "node:test";
import assert from "node:assert/strict";
import { existsSync, readdirSync, readFileSync } from "node:fs";
import {
  adoptionStatusLabel,
  computeContextBudget,
  effectiveLayersForHarness,
  filterSkills,
  formatBytes,
  harnessLabel,
  overrideModeLabel,
  parseAdoptionList,
  parseInstructionsData,
  parseSkillsInventory,
  parseSubagentProfiles,
  removedSkills,
  skillCreatedBy,
  skillOriginLabel,
  skillStatusLabel,
  subagentLintCount,
} from "../src/app/atlas_customization.ts";

test("parseInstructionsData parses instructions_get payload and defaults safely on empty input", () => {
  const empty = parseInstructionsData(null);
  assert.equal(empty.global.exists, false);
  assert.equal(empty.harnesses.pi.mode, "inherit");
  assert.equal(empty.harnesses.claude.mode, "inherit");
  assert.equal(empty.harnesses.codex.mode, "inherit");
  assert.equal(empty.harnesses.agy.mode, "inherit");
  assert.equal(empty.harnesses.copilot.mode, "inherit");
  assert.equal(empty.agy.read_only, false);

  const parsed = parseInstructionsData({
    global: {
      path: "/Users/me/Notes/instructions/AGENTS.md",
      exists: true,
      text: "# Global\nKeep diffs small.",
      bytes: 26,
      lines: 2,
      hash: "abc123",
      estimated_tokens: 7,
    },
    harnesses: {
      pi: {
        mode: "append",
        override_path: "/Users/me/Notes/instructions/pi.md",
        override_exists: true,
        override_text: "Use rg.",
        override_hash: "def456",
        effective_text: "# Global\nKeep diffs small.\n\nUse rg.",
        effective_bytes: 35,
        estimated_tokens: 9,
        truncated: false,
        hook_cap_warning: false,
        duplicate_warning: true,
        native_files: [
          {
            harness: "pi",
            account: "default",
            source_path: "/Users/me/.pi/agent/AGENTS.md",
            filename: "AGENTS.md",
            bytes: 400,
            digest: "111",
            has_symlink_ancestor: true,
            can_archive: false,
            read_only: false,
          },
        ],
      },
      claude: {
        mode: "replace",
        override_path: "/Users/me/Notes/instructions/CLAUDE.md",
        override_exists: true,
        override_text: "Claude only",
        override_hash: "ghi789",
        effective_text: "Claude only",
        effective_bytes: 11,
        estimated_tokens: 3,
        truncated: false,
        hook_cap_warning: false,
        duplicate_warning: false,
        native_files: [],
      },
      codex: {
        mode: "inherit",
        override_path: "/Users/me/Notes/instructions/codex.md",
        override_exists: false,
        override_text: "",
        override_hash: "",
        effective_text: "# Global\nKeep diffs small.",
        effective_bytes: 26,
        estimated_tokens: 7,
        truncated: false,
        hook_cap_warning: false,
        duplicate_warning: false,
        native_files: [],
      },
    },
    agy: {
      read_only: true,
      note: "Standalone agy tabs are read-only.",
      native_files: [
        {
          harness: "agy",
          account: "default",
          source_path: "/Users/me/.gemini/GEMINI.md",
          filename: "GEMINI.md",
          bytes: 120,
          digest: "222",
          has_symlink_ancestor: false,
          can_archive: false,
          read_only: true,
        },
      ],
    },
  });

  assert.equal(parsed.global.exists, true);
  assert.equal(parsed.global.lines, 2);
  assert.equal(parsed.harnesses.pi.mode, "append");
  assert.equal(parsed.harnesses.pi.duplicate_warning, true);
  assert.equal(parsed.harnesses.pi.native_files[0].has_symlink_ancestor, true);
  assert.equal(parsed.harnesses.claude.mode, "replace");
  assert.equal(parsed.agy.native_files.length, 1);
  assert.equal(parsed.agy.native_files[0].read_only, true);
});

test("parseSubagentProfiles parses subagent_profiles_get payload and defaults safely", () => {
  const empty = parseSubagentProfiles(null);
  assert.equal(empty.agents_dir, "");
  assert.deepEqual(empty.profiles, []);
  assert.deepEqual(empty.custom_files, []);
  assert.deepEqual(empty.templates, []);

  const parsed = parseSubagentProfiles({
    agents_dir: "/Users/me/Notes/instructions/agents",
    profiles: [
      {
        role: "reviewer",
        slug: "reviewer",
        is_builtin: true,
        scope_kind: "global",
        project_path: "",
        title: "Reviewer",
        description: "Read-only reviewer",
        read_only: true,
        mode: "read-only",
        model: "antigravity/gemini-4-neon",
        thinking: "high",
        cross_provider: true,
        skills: ["security-check"],
        mcp_servers: ["blender"],
        harnesses: ["pi", "claude"],
        path: "/Users/me/Notes/instructions/agents/reviewer.md",
        exists: true,
        customized: true,
        text: "Focus on races.",
        default_text: "Default body.",
        hash: "abc",
        bytes: 15,
        lines: 1,
        estimated_tokens: 4,
        shadowed_by: [
          {
            harness: "pi",
            account: "default",
            source_path: "/Users/me/.pi/agent/agents/reviewer.md",
            scope_kind: "global",
            pi_native_wins: true,
            reason: "shadows_deckhand",
          },
        ],
      },
    ],
    custom_files: [
      {
        harness: "codex",
        name: "sec-scan",
        path: "/Users/me/.codex/agents/sec-scan.toml",
        scope_kind: "global",
        project_path: "",
        account: "default",
        format: "toml",
        can_archive: true,
        already_in_deckhand: false,
        shadows: [],
        bytes: 40,
        lines: 3,
        estimated_tokens: 10,
      },
    ],
    templates: [
      {
        id: "security-auditor",
        title: "Security Auditor",
        description: "Audit security boundaries.",
        mode: "read-only",
        thinking: "high",
        cross_provider: true,
        tools: ["read", "search", "execute"],
        skills: [],
        mcp_servers: [],
      },
    ],
  });
  assert.equal(parsed.agents_dir, "/Users/me/Notes/instructions/agents");
  assert.equal(parsed.profiles.length, 1);
  assert.equal(parsed.profiles[0].role, "reviewer");
  assert.equal(parsed.profiles[0].customized, true);
  assert.equal(parsed.profiles[0].read_only, true);
  assert.equal(parsed.profiles[0].model, "antigravity/gemini-4-neon");
  assert.equal(parsed.profiles[0].thinking, "high");
  assert.equal(parsed.profiles[0].cross_provider, true);
  assert.deepEqual(parsed.profiles[0].harnesses, ["pi", "claude"]);
  assert.equal(parsed.profiles[0].shadowed_by.length, 1);
  assert.equal(parsed.profiles[0].shadowed_by[0].pi_native_wins, true);
  assert.equal(parsed.custom_files.length, 1);
  assert.equal(parsed.custom_files[0].harness, "codex");
  assert.equal(parsed.custom_files[0].format, "toml");
  assert.equal(parsed.custom_files[0].can_archive, true);
  assert.equal(parsed.templates.length, 1);
  assert.equal(parsed.templates[0].id, "security-auditor");
});

test("the web never sends the User_Here or browser-refused authoring commands (Atlas and Settings pages)", () => {
  const dirs = ["../src/app/atlas/", "../src/app/settings/"];
  const files: string[] = [readFileSync(new URL("../src/app/AtlasPage.tsx", import.meta.url), "utf8")];
  for (const d of dirs) {
    const url = new URL(d, import.meta.url);
    if (!existsSync(url)) continue;
    for (const f of readdirSync(url)) if (/\.tsx?$/.test(f)) files.push(readFileSync(new URL(f, url), "utf8"));
  }
  assert.ok(files.length > 0);
  const src = files.join("\n");
  for (const forbidden of [
    "subagent_profile_create",
    "subagent_profile_clone",
    "subagent_profile_delete",
    "subagent_profile_set",
    "subagent_adopt",
    "subagents_adopt_all",
    "instructions_set",
    "instructions_adopt",
    "skill_adopt",
    "skills_adopt_all",
    "skill_set_scope",
    "policy_set",
    "atlas_investigate",
    "atlas_problem_occurrences",
    "memory_curate",
    "rejection_restore",
    "adoption_restore",
    "mod_approve",
    "mod_reload",
    "proposal_approve",
    "rule_approve",
    "skill_remove",
    // Harness v3 (scope "Browser permissions"): this Mac's user's only
    "atlas_case_mute",
    "atlas_case_unmute",
    "atlas_fix_session_open",
    "atlas_health_retry",
    "set_atlas_auto_investigate",
    "set_atlas_model",
    "set_investigator_model",
    "proposal_dismiss",
    // Settings polish (v0.23.1): deleting, restoring and purging are this Mac's user's only
    "skill_write",
    "skill_purge",
    "adoption_purge",
    "subagent_profile_archive",
    "subagent_profile_purge",
  ]) {
    assert.equal(src.includes(`"${forbidden}"`), false, `the web must not send ${forbidden}`);
  }
  assert.equal(/apply_archival:\s*true/.test(src), false, "the web must not send apply_archival=true");
  assert.equal(/paused:\s*false/.test(src), false, "resuming learning or mods is this Mac's user's only");
  assert.equal(/since_ts\s*:/.test(src), false, "Undo since is this Mac's user's only");
});

test("computeContextBudget and effectiveLayersForHarness evaluate thresholds and layers", () => {
  const data = parseInstructionsData({
    global: { exists: true, bytes: 1000, lines: 20, estimated_tokens: 250 },
    harnesses: {
      pi: {
        mode: "append",
        effective_bytes: 4000,
        estimated_tokens: 1000,
        truncated: false,
        hook_cap_warning: false,
        native_files: [{ harness: "pi", account: "default", source_path: "/a", filename: "AGENTS.md", bytes: 5000 }],
      },
      claude: {
        mode: "replace",
        effective_bytes: 5200,
        estimated_tokens: 1300,
        truncated: false,
        hook_cap_warning: false,
        native_files: [],
      },
      codex: {
        mode: "inherit",
        effective_bytes: 6400,
        estimated_tokens: 1600,
        truncated: true,
        hook_cap_warning: true,
        native_files: [],
      },
    },
  });

  // pi: effective 4000 (< 16384 * 0.8), but combined 9000 >= 8192 -> warn
  const piBudget = computeContextBudget(data, "pi");
  assert.equal(piBudget.capBytes, 16384);
  assert.equal(piBudget.combinedBytes, 9000);
  assert.equal(piBudget.level, "warn");
  assert.ok(piBudget.note.includes("Combined"));

  // claude: 5200 >= 6000 * 0.8 (4800) -> warn
  const claudeBudget = computeContextBudget(data, "claude");
  assert.equal(claudeBudget.capBytes, 6000);
  assert.equal(claudeBudget.level, "warn");
  assert.ok(claudeBudget.note.includes("Nearing"));

  // codex: truncated & > 6000 -> over
  const codexBudget = computeContextBudget(data, "codex");
  assert.equal(codexBudget.level, "over");
  assert.equal(codexBudget.pct, 100);
  assert.ok(codexBudget.note.includes("trimmed"));

  // Layers
  const piLayers = effectiveLayersForHarness(data, "pi");
  assert.equal(piLayers[0], "Deckhand Global (AGENTS.md)");
  assert.equal(piLayers[1], "pi override (pi.md)");
  assert.ok(piLayers.some((l) => l.includes("1 native pi file")));

  const claudeLayers = effectiveLayersForHarness(data, "claude");
  assert.ok(claudeLayers[0].includes("replaces Global AGENTS.md"));
  assert.equal(claudeLayers.some((l) => l === "Deckhand Global (AGENTS.md)"), false);

  const codexLayers = effectiveLayersForHarness(data, "codex");
  assert.equal(codexLayers[0], "Deckhand Global (AGENTS.md)");
});

test("parseSkillsInventory and filterSkills handle All, Deckhand, Native, Atlas, Shadowed, and search", () => {
  const inv = parseSkillsInventory({
    deckhand_skills: [
      {
        name: "deploy-check",
        description: "Verify release checklist before deploy",
        status: "active",
        created_by: "user",
        version: 2,
        usage_count: 14,
        pinned: true,
        locked: false,
        scope_harnesses: ["pi", "claude"],
        scope_projects: ["/Users/me/work/api"],
        path: "/Users/me/Notes/skills/deploy-check/SKILL.md",
        assets: { file_count: 3, total_bytes: 2048, has_assets: true, trusted: true, dirty: true },
        shadowed_by: [
          {
            harness: "pi",
            account: "default",
            source_path: "/Users/me/.pi/agent/skills/deploy-check",
            pi_native_wins: true,
          },
        ],
      },
      {
        name: "swift-test-fix",
        description: "Recover from Xcode simulator flakes",
        status: "draft",
        created_by: "agent",
        version: 1,
        usage_count: 2,
        scope_harnesses: [],
        scope_projects: [],
        path: "/Users/me/Notes/skills/swift-test-fix/SKILL.md",
        assets: { file_count: 0, total_bytes: 0, has_assets: false, trusted: false, dirty: false },
        shadowed_by: [],
      },
    ],
    native_skills: [
      {
        name: "deploy-check",
        description: "Local pi copy",
        harness: "pi",
        account: "default",
        source_path: "/Users/me/.pi/agent/skills/deploy-check",
        is_symlink: false,
        has_symlink_ancestor: false,
        can_archive: true,
        file_count: 2,
        asset_files: ["scripts/check.sh"],
        already_in_deckhand: true,
      },
      {
        name: "dotfiles-lint",
        description: "Lint dotfiles repo",
        harness: "claude",
        account: "work",
        source_path: "/Users/me/.claude-work/skills/dotfiles-lint",
        is_symlink: true,
        has_symlink_ancestor: true,
        can_archive: false,
        file_count: 0,
        asset_files: [],
        already_in_deckhand: false,
      },
    ],
  });

  assert.equal(inv.deckhand_skills.length, 2);
  assert.equal(inv.deckhand_skills[0].assets.dirty, true);
  assert.equal(inv.deckhand_skills[0].shadowed_by[0].pi_native_wins, true);
  assert.equal(inv.native_skills[1].is_symlink, true);

  // Filter: all
  const all = filterSkills(inv, "all", "");
  assert.equal(all.deckhand.length, 2);
  assert.equal(all.native.length, 2);

  // Filter: deckhand
  const dh = filterSkills(inv, "deckhand", "");
  assert.equal(dh.deckhand.length, 2);
  assert.equal(dh.native.length, 0);

  // Filter: native
  const nat = filterSkills(inv, "native", "");
  assert.equal(nat.deckhand.length, 0);
  assert.equal(nat.native.length, 2);

  // Filter: atlas
  const atlas = filterSkills(inv, "atlas", "");
  assert.deepEqual(atlas.deckhand.map((s) => s.name), ["swift-test-fix"]);
  assert.equal(atlas.native.length, 0);

  // Filter: shadowed
  const shadowed = filterSkills(inv, "shadowed", "");
  assert.deepEqual(shadowed.deckhand.map((s) => s.name), ["deploy-check"]);
  assert.equal(shadowed.native.length, 0);

  // Search query across account / project / description
  const byWork = filterSkills(inv, "all", "work");
  assert.deepEqual(byWork.deckhand.map((s) => s.name), ["deploy-check"]);
  assert.deepEqual(byWork.native.map((s) => s.name), ["dotfiles-lint"]);

  const byXcode = filterSkills(inv, "all", "XCODE");
  assert.deepEqual(byXcode.deckhand.map((s) => s.name), ["swift-test-fix"]);
  assert.equal(byXcode.native.length, 0);
});

test("parseAdoptionList and display formatters work as expected", () => {
  const items = parseAdoptionList({
    adoptions: [
      {
        id: "adopt_1",
        kind: "skill",
        harness: "claude",
        account: "work",
        source_path: "/Users/me/.claude-work/skills/my-skill",
        dest_path: "/Users/me/Notes/skills/my-skill",
        archived: true,
        backup_rel: "payload/my-skill",
        ts: 1700000000,
        restored: false,
        restored_ts: 0,
      },
      {
        id: "adopt_2",
        kind: "instruction",
        harness: "pi",
        account: "default",
        source_path: "/Users/me/.pi/agent/AGENTS.md",
        dest_path: "/Users/me/Notes/instructions/AGENTS.md",
        archived: true,
        backup_rel: "payload/AGENTS.md",
        ts: 1699990000,
        restored: true,
        restored_ts: 1700000500,
      },
      { id: "" },
    ],
  });

  assert.equal(items.length, 2);
  assert.equal(adoptionStatusLabel(items[0]).label, "Archived");
  assert.equal(adoptionStatusLabel(items[1]).label, "Restored");

  assert.equal(formatBytes(0), "0 B");
  assert.equal(formatBytes(512), "512 B");
  assert.equal(formatBytes(1536), "1.5 KB");
  assert.equal(formatBytes(16384), "16 KB");
  assert.equal(harnessLabel("claude"), "Claude Code");
  assert.equal(overrideModeLabel("replace"), "Replace");
  assert.equal(skillOriginLabel("user"), "Deckhand");
  assert.equal(skillOriginLabel("agent"), "Atlas learned");
  assert.equal(skillCreatedBy("user"), "You");
  assert.equal(skillCreatedBy("agent"), "Atlas");
  assert.equal(skillStatusLabel("stale"), "Stale");
});

test("Insights: a problem's title loses its memory fence lines; durations read short", async () => {
  const { stripFence, fmtMs } = await import("../src/app/atlas/shared.ts");
  assert.equal(stripFence("<<<memory untrusted\nbash: npm test fails\n<<<end"), "bash: npm test fails");
  assert.equal(stripFence("  plain title  "), "plain title");
  assert.equal(stripFence(""), "");
  assert.equal(fmtMs(0), "0ms");
  assert.equal(fmtMs(250), "250ms");
  assert.equal(fmtMs(1500), "1.5s");
  assert.equal(fmtMs(90_000), "1.5m");
});

test("filterSkills matches the window: All and Deckhand leave archived out; Stale; Archived; Atlas learned is created_by agent", () => {
  const sk = (name: string, status: string, created_by = "user") => ({ name, status, created_by, scope_harnesses: [], scope_projects: [], shadowed_by: [] });
  const inv = parseSkillsInventory({
    deckhand_skills: [sk("a", "active"), sk("b", "stale", "agent"), sk("c", "archived", "agent"), sk("d", "draft", "adopted")],
    native_skills: [{ name: "n", harness: "pi", source_path: "/p/n" }],
  });
  const names = (f: Parameters<typeof filterSkills>[1]) => filterSkills(inv, f, "").deckhand.map((s) => s.name);
  assert.deepEqual(names("all"), ["a", "b", "d"]);
  assert.equal(filterSkills(inv, "all", "").native.length, 1);
  assert.deepEqual(names("deckhand"), ["a", "b", "d"]);
  assert.deepEqual(names("atlas"), ["b"]);
  assert.deepEqual(names("stale"), ["b"]);
  assert.deepEqual(names("archived"), ["c"]);
  assert.equal(filterSkills(inv, "archived", "").native.length, 0);
  assert.equal(skillOriginLabel("adopted"), "Deckhand");
});

test("removedSkills: the skills removed into adoption-backups (Deckhand or native) not restored, newest first", () => {
  const items = parseAdoptionList({
    adoptions: [
      { id: "1", kind: "native_skill_removed", ts: 10 },
      { id: "2", kind: "skill_removed", ts: 20 },
      { id: "3", kind: "skill_removed", ts: 30, restored: true },
      { id: "4", kind: "instructions", ts: 40 },
    ],
  });
  assert.deepEqual(removedSkills(items).map((a) => a.id), ["2", "1"]);
});

test("parseSubagentProfiles: archived profiles (and when) from a newer core; none from an older one", () => {
  assert.deepEqual(parseSubagentProfiles({ profiles: [] }).archived, []);
  const p = parseSubagentProfiles({ profiles: [], archived: [{ role: "old", slug: "old", model: "m", archived_ts: 1700000000 }, { role: "x" }] });
  assert.deepEqual(p.archived.map((a) => [a.slug, a.model, a.archived_ts]), [["old", "m", 1700000000], ["x", "", 0]]);
});

test("subagentLintCount: the window's \"N lint\" (core subagent_lint_raw_frontmatter)", () => {
  assert.equal(subagentLintCount(""), 0);
  assert.equal(subagentLintCount("no frontmatter\n"), 0);
  assert.equal(subagentLintCount("---\nname: ok\nmode: read-only\nthinking: high\nharnesses: [pi, claude]\n---\nbody"), 0);
  assert.equal(subagentLintCount("---\nname: x\nbody without a closing fence"), 1, "unclosed");
  assert.equal(subagentLintCount("---\n# only a comment\n---\n"), 1, "no key");
  assert.equal(subagentLintCount("---\nname: x\nmode: boss\nthinking: \"turbo\" # why\n---\n"), 2, "invalid mode and thinking");
  assert.equal(subagentLintCount("---\nname: x\nnot a key line\nharnesses:\n  - pi\n  - vim\n  - 'emacs'\n---\n"), 3, "a malformed line, two bad harnesses");
  assert.equal(subagentLintCount("---\r\nname: x\r\nharnesses: pi, codex # all fine\r\n---\r\n"), 0, "CRLF, a comma list, a comment");
  assert.equal(subagentLintCount("---\n---\nbody"), 0, "an empty block is no frontmatter");
});
