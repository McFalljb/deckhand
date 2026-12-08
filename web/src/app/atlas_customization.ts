// Pure data types, parsers, context-budget calculations, and skill filters for
// Atlas -> Instructions & Skills & Adoption History (web client parity).

export type OverrideMode = "inherit" | "append" | "replace";
export type SupportedHarness = "pi" | "claude" | "codex" | "agy" | "copilot";
export type SkillFilter = "all" | "deckhand" | "native" | "atlas" | "shadowed";

export const SUPPORTED_HARNESSES: readonly SupportedHarness[] = ["pi", "claude", "codex", "agy", "copilot"];
export const HOOK_WARN_BYTES = 6000;
export const PI_WARN_BYTES = 16384;
export const COMBINED_CONTEXT_WARN_BYTES = 8192;

export interface NativeInstructionFile {
  harness: string;
  account: string;
  source_path: string;
  filename: string;
  bytes: number;
  digest: string;
  has_symlink_ancestor: boolean;
  can_archive: boolean;
  read_only: boolean;
  linked_paths?: string[];
}

export interface HarnessInstructions {
  mode: OverrideMode;
  override_path: string;
  override_exists: boolean;
  override_text: string;
  override_hash: string;
  effective_text: string;
  effective_bytes: number;
  estimated_tokens: number;
  truncated: boolean;
  hook_cap_warning: boolean;
  duplicate_warning: boolean;
  native_files: NativeInstructionFile[];
}

export interface GlobalInstructions {
  path: string;
  exists: boolean;
  text: string;
  bytes: number;
  lines: number;
  hash: string;
  estimated_tokens: number;
}

export interface AgyInstructionsInfo {
  read_only: boolean;
  note: string;
  native_files: NativeInstructionFile[];
}

export interface InstructionsData {
  global: GlobalInstructions;
  harnesses: Record<SupportedHarness, HarnessInstructions>;
  agy: AgyInstructionsInfo;
}

export interface SubagentShadowInfo {
  harness: string;
  account: string;
  source_path: string;
  scope_kind: string;
  pi_native_wins: boolean;
  reason: string;
}

export interface SubagentProfileItem {
  role: string;
  slug: string;
  is_builtin: boolean;
  scope_kind: string;
  project_path: string;
  title: string;
  description: string;
  read_only: boolean;
  mode: string;
  model: string;
  thinking: string;
  fallback_models: string[];
  cross_provider: boolean;
  tools: string[];
  exclude_tools: string[];
  skills: string[];
  mcp_servers: string[];
  harnesses: string[];
  projects: string[];
  async: boolean;
  timeout_ms: number;
  path: string;
  exists: boolean;
  customized: boolean;
  text: string;
  default_text: string;
  hash: string;
  bytes: number;
  lines: number;
  estimated_tokens: number;
  shadowed_by: SubagentShadowInfo[];
}

export interface SubagentCustomFileItem {
  harness: string;
  name: string;
  path: string;
  scope_kind: string;
  project_path: string;
  account: string;
  format: string;
  can_archive: boolean;
  already_in_deckhand: boolean;
  shadows: SubagentShadowInfo[];
  bytes: number;
  lines: number;
  estimated_tokens: number;
}

export interface SubagentTemplateItem {
  id: string;
  title: string;
  description: string;
  mode: string;
  thinking: string;
  cross_provider: boolean;
  tools: string[];
  skills: string[];
  mcp_servers: string[];
}

export interface SubagentProfilesData {
  agents_dir: string;
  profiles: SubagentProfileItem[];
  custom_files: SubagentCustomFileItem[];
  templates: SubagentTemplateItem[];
}

export interface SkillAssetsStatus {
  file_count: number;
  total_bytes: number;
  has_assets: boolean;
  trusted: boolean;
  dirty: boolean;
}

export interface SkillShadowInfo {
  harness: string;
  account: string;
  source_path: string;
  pi_native_wins: boolean;
}

export interface DeckhandSkillItem {
  name: string;
  description: string;
  status: string;
  created_by: string;
  version: number;
  usage_count: number;
  locked: boolean;
  pinned: boolean;
  allow_atlas_patches: boolean;
  matches_project?: boolean;
  scope_harnesses: string[];
  scope_projects: string[];
  path: string;
  assets: SkillAssetsStatus;
  shadowed_by: SkillShadowInfo[];
}

export interface NativeSkillItem {
  name: string;
  description: string;
  harness: string;
  account: string;
  source_path: string;
  is_symlink: boolean;
  has_symlink_ancestor: boolean;
  can_archive: boolean;
  file_count: number;
  asset_files: string[];
  linked_paths?: string[];
  already_in_deckhand: boolean;
}

export interface SkillsInventoryData {
  deckhand_skills: DeckhandSkillItem[];
  native_skills: NativeSkillItem[];
}

export interface AdoptionItem {
  id: string;
  kind: string;
  harness: string;
  account: string;
  source_path: string;
  dest_path: string;
  archived: boolean;
  backup_rel: string;
  ts: number;
  restored: boolean;
  restored_ts: number;
}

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

export function parseSubagentProfiles(raw: unknown): SubagentProfilesData {
  const o = asObj(raw);
  const profiles: SubagentProfileItem[] = Array.isArray(o.profiles)
    ? o.profiles.map((item) => {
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
      })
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
          locked: asBool(s.locked),
          pinned: asBool(s.pinned),
          allow_atlas_patches: asBool(s.allow_atlas_patches),
          matches_project: s.matches_project === undefined ? undefined : asBool(s.matches_project),
          scope_harnesses: asStrArray(s.scope_harnesses),
          scope_projects: asStrArray(s.scope_projects),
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
          account: asStr(s.account, "default"),
          source_path: asStr(s.source_path),
          is_symlink: asBool(s.is_symlink),
          has_symlink_ancestor: asBool(s.has_symlink_ancestor),
          can_archive: asBool(s.can_archive),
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

export function skillOriginLabel(createdBy: string): string {
  return createdBy === "user" ? "User" : "Atlas";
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

  let deckhand: DeckhandSkillItem[] = [];
  let native: NativeSkillItem[] = [];

  if (filter === "all") {
    deckhand = inventory.deckhand_skills.filter(matchesDeckhand);
    native = inventory.native_skills.filter(matchesNative);
  } else if (filter === "deckhand") {
    deckhand = inventory.deckhand_skills.filter(matchesDeckhand);
  } else if (filter === "native") {
    native = inventory.native_skills.filter(matchesNative);
  } else if (filter === "atlas") {
    deckhand = inventory.deckhand_skills.filter((s) => s.created_by !== "user" && matchesDeckhand(s));
  } else if (filter === "shadowed") {
    deckhand = inventory.deckhand_skills.filter((s) => s.shadowed_by.length > 0 && matchesDeckhand(s));
  }

  return { deckhand, native };
}

export function adoptionStatusLabel(item: AdoptionItem): { label: string; warn: boolean } {
  if (item.restored) return { label: "Restored", warn: false };
  if (item.archived) return { label: "Archived", warn: false };
  return { label: "Copied only", warn: false };
}
