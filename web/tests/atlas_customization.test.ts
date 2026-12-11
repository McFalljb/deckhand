// Atlas's commands a browser may not send, and Activity & Audit's adoptions (atlas_customization.ts).

import { test } from "node:test";
import assert from "node:assert/strict";
import { readdirSync, readFileSync } from "node:fs";
import { adoptionStatusLabel, harnessShortLabel, parseAdoptionList } from "../src/app/atlas_customization.ts";

test("the web never sends the User_Here or browser-refused authoring commands", () => {
  const files: string[] = []; // every source but the generated wire types (no command in them)
  const url = new URL("../src/", import.meta.url);
  for (const f of readdirSync(url, { recursive: true }) as string[]) if (/\.tsx?$/.test(f) && !f.endsWith(".gen.ts")) files.push(readFileSync(new URL(f, url), "utf8"));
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


test("Activity & Audit adoptions: adoption_list parsed (rows without an id dropped) and labelled", () => {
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
  assert.equal(adoptionStatusLabel({ ...items[0], archived: false }).label, "Copied only");
  assert.equal(harnessShortLabel("claude"), "Claude");
  assert.equal(harnessShortLabel(""), "unknown");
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
