// Pure data types, parsers, context-budget calculations, and skill filters for
// Settings › Instructions, Subagents and Skills, and Atlas › Activity & Audit's adoptions (web client parity).

import type {
  AtlasWireAdoption,
  AtlasWireDeckhandSkill,
  AtlasWireHarnessInstructions,
  AtlasWireInstructions,
  AtlasWireInstructionsAgy,
  AtlasWireInstructionsGlobal,
  AtlasWireNativeInstructionFile,
  AtlasWireNativeSkill,
  AtlasWireSkillAssets,
  AtlasWireSkillShadow,
  AtlasWireSkillsInventory,
  AtlasWireSubagentCustomFile,
  AtlasWireSubagentProfile,
  AtlasWireSubagentProfiles,
  AtlasWireSubagentShadow,
  AtlasWireSubagentTemplate,
} from "./atlas_wire.gen.ts";

export type OverrideMode = "inherit" | "append" | "replace";
export type SupportedHarness = "pi" | "claude" | "codex" | "agy" | "copilot";
// The window's skill filters (ui_settings_skills.odin Sp_Skill_Filter): every one but Archived and
// Stale leaves archived skills out, as the window does.
export type SkillFilter = "all" | "deckhand" | "native" | "atlas" | "shadowed" | "stale" | "archived";
export const SKILL_FILTERS: readonly [SkillFilter, string][] = [
  ["all", "All"],
  ["deckhand", "Deckhand"],
  ["native", "Native"],
  ["atlas", "Atlas learned"],
  ["shadowed", "Shadowed"],
  ["stale", "Stale"],
  ["archived", "Archived"],
];

export const SUPPORTED_HARNESSES: readonly SupportedHarness[] = ["pi", "claude", "codex", "agy", "copilot"];
export const HOOK_WARN_BYTES = 6000;
export const PI_WARN_BYTES = 16384;
export const COMBINED_CONTEXT_WARN_BYTES = 8192;

// The reply shapes are the generated wire types (atlas_wire.gen.ts, from src/core/atlas_wire.odin);
// the parsers below fill what an older core leaves out. Only an override's mode is narrowed.
export type NativeInstructionFile = AtlasWireNativeInstructionFile;
export type HarnessInstructions = Omit<AtlasWireHarnessInstructions, "mode"> & { mode: OverrideMode };
export type GlobalInstructions = AtlasWireInstructionsGlobal;
export type AgyInstructionsInfo = AtlasWireInstructionsAgy;
export type InstructionsData = Omit<AtlasWireInstructions, "harnesses"> & { harnesses: Record<SupportedHarness, HarnessInstructions> };
export type SubagentShadowInfo = AtlasWireSubagentShadow;
export type SubagentProfileItem = AtlasWireSubagentProfile;
export type SubagentCustomFileItem = AtlasWireSubagentCustomFile;
export type SubagentTemplateItem = AtlasWireSubagentTemplate;
// An archived profile (subagent_profile_archive moved it to .archived/): the same shape, plus when.
export type ArchivedSubagentProfile = AtlasWireSubagentProfile & { archived_ts: number };
// `archived` is newer than some cores (absent means none); read through this local type so it
// compiles before and after atlas_wire.gen.ts gains the field.
export type SubagentProfilesData = Omit<AtlasWireSubagentProfiles, "archived"> & { archived: ArchivedSubagentProfile[] };
export type SkillAssetsStatus = AtlasWireSkillAssets;
export type SkillShadowInfo = AtlasWireSkillShadow;
export type DeckhandSkillItem = AtlasWireDeckhandSkill;
export type NativeSkillItem = AtlasWireNativeSkill;
export type SkillsInventoryData = AtlasWireSkillsInventory;
export type AdoptionItem = AtlasWireAdoption;

export interface ContextBudgetSummary {
  effectiveBytes: number;
  estimatedTokens: number;
  nativeBytes: number;
  combinedBytes: number;
  combinedTokens: number;
  capBytes: number;
  pct: number;
  level: "ok" | "warn" | "over";
  note: string;
}

function asObj(v: unknown): Record<string, unknown> {
  return v && typeof v === "object" && !Array.isArray(v) ? (v as Record<string, unknown>) : {};
}

function asStr(v: unknown, fallback = ""): string {
  return typeof v === "string" ? v : fallback;
}

function asNum(v: unknown, fallback = 0): number {
  const n = Number(v);
  return Number.isFinite(n) ? n : fallback;
}

function asBool(v: unknown): boolean {
  return Boolean(v);
}

function asStrArray(v: unknown): string[] {
  return Array.isArray(v) ? v.filter((x): x is string => typeof x === "string") : [];
}

function normalizeMode(v: unknown): OverrideMode {
  const s = asStr(v).toLowerCase();
  if (s === "append" || s === "replace") return s;
  return "inherit";
}

function parseNativeInstructionFile(raw: unknown): NativeInstructionFile {
  const o = asObj(raw);
  return {
    harness: asStr(o.harness),
    account: asStr(o.account, "default"),
    source_path: asStr(o.source_path),
    filename: asStr(o.filename),
    bytes: Math.max(0, Math.floor(asNum(o.bytes))),
    digest: asStr(o.digest),
    has_symlink_ancestor: asBool(o.has_symlink_ancestor),
    can_archive: asBool(o.can_archive),
    read_only: asBool(o.read_only),
    linked_paths: asStrArray(o.linked_paths),
  };
}

function parseHarnessInstructions(raw: unknown): HarnessInstructions {
  const o = asObj(raw);
  const effective_text = asStr(o.effective_text);
  const effective_bytes = Math.max(0, Math.floor(asNum(o.effective_bytes, effective_text.length)));
  const estimated_tokens = Math.max(0, Math.floor(asNum(o.estimated_tokens, Math.ceil(effective_bytes / 4))));
  return {
    mode: normalizeMode(o.mode),
    override_path: asStr(o.override_path),
    override_exists: asBool(o.override_exists),
    override_text: asStr(o.override_text),
    override_hash: asStr(o.override_hash),
    effective_text,
    effective_bytes,
    estimated_tokens,
    truncated: asBool(o.truncated),
    hook_cap_warning: asBool(o.hook_cap_warning),
    duplicate_warning: asBool(o.duplicate_warning),
    native_files: Array.isArray(o.native_files) ? o.native_files.map(parseNativeInstructionFile) : [],
  };
}

export function parseInstructionsData(raw: unknown): InstructionsData {
  const o = asObj(raw);
  const g = asObj(o.global);
  const hs = asObj(o.harnesses);
  const agy = asObj(o.agy);
  const gText = asStr(g.text);
  const gBytes = Math.max(0, Math.floor(asNum(g.bytes, gText.length)));
  return {
    global: {
      path: asStr(g.path),
      exists: asBool(g.exists),
      text: gText,
      bytes: gBytes,
      lines: Math.max(0, Math.floor(asNum(g.lines))),
      hash: asStr(g.hash),
      estimated_tokens: Math.max(0, Math.floor(asNum(g.estimated_tokens, Math.ceil(gBytes / 4)))),
    },
    harnesses: {
      pi: parseHarnessInstructions(hs.pi),
      claude: parseHarnessInstructions(hs.claude),
      codex: parseHarnessInstructions(hs.codex),
      agy: parseHarnessInstructions(hs.agy),
      copilot: parseHarnessInstructions(hs.copilot),
    },
    agy: {
      read_only: asBool(agy.read_only),
      note: asStr(agy.note),
      native_files: Array.isArray(agy.native_files) ? agy.native_files.map(parseNativeInstructionFile) : [],
    },
  };
}

function parseSubagentShadows(raw: unknown): SubagentShadowInfo[] {
  if (!Array.isArray(raw)) return [];
  return raw.map((item) => {
    const s = asObj(item);
    return {
      harness: asStr(s.harness),
      account: asStr(s.account, "default"),
      source_path: asStr(s.source_path),
      scope_kind: asStr(s.scope_kind, "global"),
      pi_native_wins: asBool(s.pi_native_wins),
      reason: asStr(s.reason),
    };
  });
}

function parseSubagentProfile(item: unknown): SubagentProfileItem {
  const p = asObj(item);
  const role = asStr(p.role);
  const read_only = asBool(p.read_only);
  const text = asStr(p.text);
  const bytes = Math.max(0, Math.floor(asNum(p.bytes, text.length)));
  return {
    role,
    slug: asStr(p.slug, role),
    is_builtin: asBool(p.is_builtin),
    scope_kind: asStr(p.scope_kind, "global"),
    project_path: asStr(p.project_path),
    title: asStr(p.title),
    description: asStr(p.description),
    read_only,
    mode: asStr(p.mode, read_only ? "read-only" : "writer"),
    model: asStr(p.model),
    thinking: asStr(p.thinking),
    fallback_models: asStrArray(p.fallback_models),
    cross_provider: asBool(p.cross_provider),
    tools: asStrArray(p.tools),
    exclude_tools: asStrArray(p.exclude_tools),
    skills: asStrArray(p.skills),
    mcp_servers: asStrArray(p.mcp_servers),
    harnesses: asStrArray(p.harnesses),
    projects: asStrArray(p.projects),
    async: asBool(p.async),
    timeout_ms: Math.max(0, Math.floor(asNum(p.timeout_ms))),
    path: asStr(p.path),
    exists: asBool(p.exists),
    customized: asBool(p.customized),
    text,
    default_text: asStr(p.default_text),
    hash: asStr(p.hash),
    bytes,
    lines: Math.max(0, Math.floor(asNum(p.lines))),
    estimated_tokens: Math.max(0, Math.floor(asNum(p.estimated_tokens, Math.ceil(bytes / 4)))),
    shadowed_by: parseSubagentShadows(p.shadowed_by),
  };
}

export function parseSubagentProfiles(raw: unknown): SubagentProfilesData {
  const o = asObj(raw);
  const profiles: SubagentProfileItem[] = Array.isArray(o.profiles) ? o.profiles.map(parseSubagentProfile) : [];
  const archived: ArchivedSubagentProfile[] = Array.isArray(o.archived)
    ? o.archived.map((item) => ({ ...parseSubagentProfile(item), archived_ts: Math.max(0, Math.floor(asNum(asObj(item).archived_ts))) }))
    : [];
  const custom_files: SubagentCustomFileItem[] = Array.isArray(o.custom_files)
    ? o.custom_files.map((item) => {
        const c = asObj(item);
        const bytes = Math.max(0, Math.floor(asNum(c.bytes)));
        return {
          harness: asStr(c.harness),
          name: asStr(c.name),
          path: asStr(c.path),
          scope_kind: asStr(c.scope_kind, "global"),
          project_path: asStr(c.project_path),
          account: asStr(c.account, "default"),
          format: asStr(c.format, "md"),
          can_archive: asBool(c.can_archive),
          already_in_deckhand: asBool(c.already_in_deckhand),
          shadows: parseSubagentShadows(c.shadows),
          bytes,
          lines: Math.max(0, Math.floor(asNum(c.lines))),
          estimated_tokens: Math.max(0, Math.floor(asNum(c.estimated_tokens, Math.ceil(bytes / 4)))),
        };
      })
    : [];
  const templates: SubagentTemplateItem[] = Array.isArray(o.templates)
    ? o.templates.map((item) => {
        const t = asObj(item);
        return {
          id: asStr(t.id),
          title: asStr(t.title),
          description: asStr(t.description),
          mode: asStr(t.mode, "writer"),
          thinking: asStr(t.thinking),
          cross_provider: asBool(t.cross_provider),
          tools: asStrArray(t.tools),
          skills: asStrArray(t.skills),
          mcp_servers: asStrArray(t.mcp_servers),
        };
      })
    : [];
  return {
    agents_dir: asStr(o.agents_dir),
    profiles,
    custom_files,
    templates,
    archived,
  };
}

export function parseSkillsInventory(raw: unknown): SkillsInventoryData {
  const o = asObj(raw);
  const deckhand_skills: DeckhandSkillItem[] = Array.isArray(o.deckhand_skills)
    ? o.deckhand_skills.map((item) => {
        const s = asObj(item);
        const a = asObj(s.assets);
        const shadowed_by: SkillShadowInfo[] = Array.isArray(s.shadowed_by)
          ? s.shadowed_by.map((sh) => {
              const so = asObj(sh);
              return {
                harness: asStr(so.harness),
                account: asStr(so.account, "default"),
                source_path: asStr(so.source_path),
                pi_native_wins: asBool(so.pi_native_wins),
              };
            })
          : [];
        return {
          name: asStr(s.name),
          description: asStr(s.description),
          status: asStr(s.status, "active"),
          created_by: asStr(s.created_by, "agent"),
          version: Math.max(0, Math.floor(asNum(s.version))),
          usage_count: Math.max(0, Math.floor(asNum(s.usage_count))),
          last_used_ts: Math.max(0, Math.floor(asNum(s.last_used_ts))),
          locked: asBool(s.locked),
          pinned: asBool(s.pinned),
          allow_atlas_patches: asBool(s.allow_atlas_patches),
          evidence: asStr(s.evidence),
          matches_project: s.matches_project === undefined ? undefined : asBool(s.matches_project),
          scope_harnesses: asStrArray(s.scope_harnesses),
          scope_projects: asStrArray(s.scope_projects),
          scope_projects_other: Math.max(0, Math.floor(asNum(s.scope_projects_other))),
          scope_models: asStrArray(s.scope_models),
          scope_invalid: asBool(s.scope_invalid),
          path: asStr(s.path),
          assets: {
            file_count: Math.max(0, Math.floor(asNum(a.file_count))),
            total_bytes: Math.max(0, Math.floor(asNum(a.total_bytes))),
            has_assets: asBool(a.has_assets),
            trusted: asBool(a.trusted),
            dirty: asBool(a.dirty),
          },
          shadowed_by,
        };
      })
    : [];

  const native_skills: NativeSkillItem[] = Array.isArray(o.native_skills)
    ? o.native_skills.map((item) => {
        const s = asObj(item);
        return {
          name: asStr(s.name),
          description: asStr(s.description),
          harness: asStr(s.harness),
          also_codex: asBool(s.also_codex),
          account: asStr(s.account, "default"),
          source_path: asStr(s.source_path),
          is_symlink: asBool(s.is_symlink),
          has_symlink_ancestor: asBool(s.has_symlink_ancestor),
          can_archive: asBool(s.can_archive),
          can_remove: asBool(s.can_remove),
          file_count: Math.max(0, Math.floor(asNum(s.file_count))),
          asset_files: asStrArray(s.asset_files),
          linked_paths: asStrArray(s.linked_paths),
          already_in_deckhand: asBool(s.already_in_deckhand),
        };
      })
    : [];

  return { deckhand_skills, native_skills };
}

export function parseAdoptionList(raw: unknown): AdoptionItem[] {
  const o = asObj(raw);
  if (!Array.isArray(o.adoptions)) return [];
  return o.adoptions
    .map((item) => {
      const m = asObj(item);
      return {
        id: asStr(m.id),
        kind: asStr(m.kind),
        harness: asStr(m.harness),
        account: asStr(m.account, "default"),
        source_path: asStr(m.source_path),
        dest_path: asStr(m.dest_path),
        archived: asBool(m.archived),
        backup_rel: asStr(m.backup_rel),
        ts: Math.max(0, Math.floor(asNum(m.ts))),
        restored: asBool(m.restored),
        restored_ts: Math.max(0, Math.floor(asNum(m.restored_ts))),
      };
    })
    .filter((m) => m.id.length > 0);
}

export function harnessLabel(harness: string): string {
  switch (harness) {
    case "pi":
      return "pi";
    case "claude":
      return "Claude Code";
    case "codex":
      return "Codex";
    case "agy":
      return "Antigravity";
    case "copilot":
      return "Copilot";
    default:
      return harness || "unknown";
  }
}

export function harnessShortLabel(harness: string): string {
  switch (harness) {
    case "pi":
      return "pi";
    case "claude":
      return "Claude";
    case "codex":
      return "Codex";
    case "agy":
      return "Antigravity";
    case "copilot":
      return "Copilot";
    default:
      return harness || "unknown";
  }
}

export function harnessOverrideFilename(harness: SupportedHarness): string {
  switch (harness) {
    case "pi":
      return "pi.md";
    case "claude":
      return "CLAUDE.md";
    case "codex":
      return "codex.md";
    case "agy":
      return "agy.md";
    case "copilot":
      return "copilot.md";
  }
}

export function overrideModeLabel(mode: OverrideMode): string {
  switch (mode) {
    case "append":
      return "Append";
    case "replace":
      return "Replace";
    default:
      return "Inherit";
  }
}

export function formatBytes(bytes: number): string {
  const b = Math.max(0, Math.floor(bytes));
  if (b < 1024) return `${b} B`;
  const kb = b / 1024;
  return `${kb >= 10 ? kb.toFixed(0) : kb.toFixed(1)} KB`;
}

export function effectiveLayersForHarness(data: InstructionsData, harness: SupportedHarness): string[] {
  const h = data.harnesses[harness];
  const file = harnessOverrideFilename(harness);
  const layers: string[] = [];
  if (h.mode === "inherit") {
    layers.push("Deckhand Global (AGENTS.md)");
  } else if (h.mode === "append") {
    layers.push("Deckhand Global (AGENTS.md)");
    layers.push(`${harnessLabel(harness)} override (${file})`);
  } else {
    layers.push(`${harnessLabel(harness)} override (${file}) — replaces Global AGENTS.md`);
  }
  const nonEmptyNative = h.native_files.filter((f) => f.bytes > 0).length;
  if (nonEmptyNative > 0) {
    layers.push(
      nonEmptyNative === 1
        ? `1 native ${harnessShortLabel(harness)} file (loaded by harness)`
        : `${nonEmptyNative} native ${harnessShortLabel(harness)} files (loaded by harness)`,
    );
  }
  layers.push("Repo AGENTS.md / CLAUDE.md (when present in workspace)");
  return layers;
}

export function computeContextBudget(data: InstructionsData, harness: SupportedHarness): ContextBudgetSummary {
  const h = data.harnesses[harness];
  const capBytes = harness === "pi" ? PI_WARN_BYTES : HOOK_WARN_BYTES;
  const effectiveBytes = Math.max(0, h.effective_bytes);
  const estimatedTokens = h.estimated_tokens > 0 ? h.estimated_tokens : Math.ceil(effectiveBytes / 4);
  const nativeBytes = h.native_files.reduce((sum, f) => sum + Math.max(0, f.bytes), 0);
  const combinedBytes = effectiveBytes + nativeBytes;
  const combinedTokens = Math.ceil(combinedBytes / 4);
  const pct = Math.min(100, Math.round((effectiveBytes / Math.max(1, capBytes)) * 100));

  let level: "ok" | "warn" | "over" = "ok";
  let note = "";

  if (h.truncated || h.hook_cap_warning || effectiveBytes > capBytes) {
    level = "over";
    note = h.truncated
      ? `Over ${formatBytes(capBytes)} ${harnessShortLabel(harness)} budget — instructions will be trimmed.`
      : `Over ${formatBytes(capBytes)} ${harnessShortLabel(harness)} instruction budget — shorten on your Mac to avoid trimming.`;
  } else if (effectiveBytes >= Math.floor(capBytes * 0.8)) {
    level = "warn";
    note = `Nearing ${formatBytes(capBytes)} ${harnessShortLabel(harness)} instruction budget.`;
  } else if (combinedBytes >= COMBINED_CONTEXT_WARN_BYTES) {
    level = "warn";
    note = `Combined Deckhand + native instructions exceed ${formatBytes(COMBINED_CONTEXT_WARN_BYTES)}.`;
  }

  return {
    effectiveBytes,
    estimatedTokens,
    nativeBytes,
    combinedBytes,
    combinedTokens,
    capBytes,
    pct,
    level,
    note,
  };
}

export function skillStatusLabel(status: string): string {
  switch (status.toLowerCase()) {
    case "active":
      return "Active";
    case "draft":
      return "Draft";
    case "stale":
      return "Stale";
    case "archived":
      return "Archived";
    default:
      return status || "Active";
  }
}

// Where a skill came from, as the window's badge says it ("Atlas learned" is created_by == "agent").
export function skillOriginLabel(createdBy: string): string {
  return createdBy === "agent" ? "Atlas learned" : "Deckhand";
}

// Who made it, as the window's "Created by" fact says it.
export function skillCreatedBy(createdBy: string): string {
  return createdBy === "agent" ? "Atlas" : "You";
}

// ---- a subagent profile's frontmatter lint: the window's row badge ("N lint") ----

function fmIsFence(line: string): boolean {
  return line.startsWith("---") && /^[ \t]*$/.test(line.slice(3));
}

function fmStripComment(raw: string): string {
  const s = raw.trim();
  if (!s || s[0] === '"' || s[0] === "'") return s;
  for (let i = 0; i < s.length; i++) if (s[i] === "#" && (i === 0 || s[i - 1] === " " || s[i - 1] === "\t")) return s.slice(0, i).trim();
  return s;
}

function fmUnquote(raw: string): string {
  const s = raw.trim();
  const m = /^"((?:[^"\\]|\\.)*)"[ \t]*(#.*)?$/.exec(s) ?? /^'((?:[^']|'')*)'[ \t]*(#.*)?$/.exec(s);
  if (m) return s[0] === '"' ? m[1].replace(/\\(.)/g, (_, c) => ({ n: "\n", r: "\r", t: "\t" } as Record<string, string>)[c] ?? c) : m[1].replace(/''/g, "'");
  return fmStripComment(s);
}

function fmInlineList(raw: string): string[] {
  const s = fmStripComment(raw);
  if (!s) return [];
  const inner = s.length >= 2 && s[0] === "[" && s[s.length - 1] === "]" ? s.slice(1, -1) : s;
  return (inner.match(/"(?:[^"\\]|\\.)*"|'(?:[^']|'')*'|[^,]+/g) ?? []).map(fmUnquote).filter(Boolean);
}

// How many frontmatter problems the window's lint finds in a profile's text (core
// subagent_lint_raw_frontmatter, src/core/subagent_frontmatter.odin): an unclosed or keyless block,
// a malformed line, an invalid mode, thinking or harness.
export function subagentLintCount(raw: string): number {
  const s = raw.replace(/\0/g, "").replace(/^\uFEFF/, "").replace(/\r\n?/g, "\n");
  const nl0 = s.indexOf("\n");
  if (nl0 < 0 || !fmIsFence(s.slice(0, nl0))) return 0;
  const lines = s.slice(nl0 + 1).split("\n");
  if (fmIsFence(lines[0]) || /^[ \t]*$/.test(lines[0])) return 0;
  const end = lines.findIndex(fmIsFence);
  if (end < 0) return 1;
  const fm = lines.slice(0, end);
  if (!fm.some((l) => /^[A-Za-z_][A-Za-z0-9_-]*[ \t]*:/.test(l))) return 1;
  let n = 0;
  for (let i = 0; i < fm.length; ) {
    const l = fm[i];
    const lt = l.trim();
    if (!lt || lt.startsWith("#") || l[0] === " " || l[0] === "\t") {
      i++;
      continue;
    }
    const colon = lt.indexOf(":");
    if (colon <= 0) {
      n++;
      i++;
      continue;
    }
    const k = lt.slice(0, colon).trim().toLowerCase();
    const v = lt.slice(colon + 1).trim();
    i++;
    if (k === "mode") {
      if (!["", "writer", "read-only", "readonly"].includes(fmUnquote(v).trim().toLowerCase())) n++;
    } else if (k === "thinking") {
      if (!["", "off", "minimal", "low", "medium", "high", "xhigh", "max"].includes(fmUnquote(v).trim().toLowerCase())) n++;
    } else if (k === "harnesses") {
      let hs: string[] = [];
      if (fmStripComment(v) === "") {
        for (; i < fm.length; i++) {
          const t = fm[i].trim();
          if (!t || t.startsWith("#") || t === "-") continue;
          if (!t.startsWith("- ")) break;
          const item = fmUnquote(t.slice(2));
          if (item) hs.push(item);
        }
      } else hs = fmInlineList(v);
      n += hs.filter((h) => !["pi", "claude", "agy", "copilot", "codex"].includes(h.trim().toLowerCase())).length;
    }
  }
  return n;
}

export function filterSkills(
  inventory: SkillsInventoryData,
  filter: SkillFilter,
  query: string,
): { deckhand: DeckhandSkillItem[]; native: NativeSkillItem[] } {
  const q = query.trim().toLowerCase();

  const matchesDeckhand = (s: DeckhandSkillItem): boolean => {
    if (!q) return true;
    return (
      s.name.toLowerCase().includes(q) ||
      s.description.toLowerCase().includes(q) ||
      s.created_by.toLowerCase().includes(q) ||
      s.status.toLowerCase().includes(q) ||
      s.scope_harnesses.some((h) => h.toLowerCase().includes(q)) ||
      s.scope_projects.some((p) => p.toLowerCase().includes(q))
    );
  };

  const matchesNative = (s: NativeSkillItem): boolean => {
    if (!q) return true;
    return (
      s.name.toLowerCase().includes(q) ||
      s.description.toLowerCase().includes(q) ||
      s.harness.toLowerCase().includes(q) ||
      s.account.toLowerCase().includes(q) ||
      s.source_path.toLowerCase().includes(q)
    );
  };

  const live = (s: DeckhandSkillItem) => s.status !== "archived";
  const keep: Record<SkillFilter, (s: DeckhandSkillItem) => boolean> = {
    all: live,
    deckhand: live,
    native: () => false,
    atlas: (s) => live(s) && s.created_by === "agent",
    shadowed: (s) => live(s) && s.shadowed_by.length > 0,
    stale: (s) => s.status === "stale",
    archived: (s) => s.status === "archived",
  };
  const deckhand = inventory.deckhand_skills.filter((s) => keep[filter](s) && matchesDeckhand(s));
  const native = filter === "all" || filter === "native" ? inventory.native_skills.filter(matchesNative) : [];

  return { deckhand, native };
}

// Skills removed into adoption-backups/ and not restored (skill_remove: kind=native gives
// "native_skill_removed", kind=deckhand "skill_removed"): the Archived filter lists them, newest first.
export function removedSkills(adoptions: AdoptionItem[]): AdoptionItem[] {
  return adoptions.filter((a) => (a.kind === "native_skill_removed" || a.kind === "skill_removed") && !a.restored).sort((a, b) => b.ts - a.ts);
}

export function adoptionStatusLabel(item: AdoptionItem): { label: string; warn: boolean } {
  if (item.restored) return { label: "Restored", warn: false };
  if (item.archived) return { label: "Archived", warn: false };
  return { label: "Copied only", warn: false };
}
