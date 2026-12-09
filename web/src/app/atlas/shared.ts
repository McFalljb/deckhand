// Shared by the Atlas panels (AtlasPage.tsx and atlas/*.tsx): the replies' shapes and the
// plain-English helpers.

export interface ProposalItem {
  id: string;
  kind: "memory" | "skill" | "policy" | "customization" | "subagent_profile" | string;
  scope_projects?: string;
  scope_harnesses?: string;
  scope_models?: string;
  summary?: string;
  why?: string;
  mem_text?: string;
  mem_kind?: string;
  mem_target?: string;
  supersedes_id?: string;
  suggested_scope?: string;
  seen_sessions?: number;
  similar_to?: string;
  conflict_note?: string;
  delivery?: string;
  target_file?: string;
  preview?: string;
  capacity_note?: string;
  target_locked?: boolean;
  skill_name?: string;
  skill_description?: string;
  skill_body?: string;
  skill_op?: string;
  skill_patch_text?: string;
  skill_base_version?: number;
  skill_base_hash?: string;
  current_body_hash?: string;
  stale?: boolean;
  skill_locked?: boolean;
  skill_created_by?: string;
  patch_diff?: string[];
  patch_error?: string;
  policy_kind?: string;
  policy_threshold?: number;
  check_summary?: string;
  profile_slug?: string;
  profile_op?: string;
  profile_text?: string;
  profile_model?: string;
  profile_thinking?: string;
  is_pattern?: boolean;
  cluster_sig?: string;
  created_ts?: number;
}

export interface ProposalListData {
  count?: number;
  proposals?: ProposalItem[];
}

export interface AtlasOverviewData {
  pending_mods?: number;
  pending_rules?: number;
  pending_proposals?: number;
  total_pending?: number;
  review_budget?: {
    sessions_24h?: number;
  };
}

export interface PolicyItem {
  id: string;
  kind: string;
  enabled: boolean;
  threshold: number;
  max_triggers_per_session: number;
  scope_projects?: string;
  scope_harnesses?: string;
  scope_models?: string;
  why?: string;
  nudge_text?: string;
}

export interface PolicyListData {
  policies?: PolicyItem[];
}

export interface RejectionItem {
  id: string;
  signature: string;
  target_surface?: string;
  scope_key?: string;
  summary?: string;
  reason?: string;
  created_ts?: number;
}

export interface RejectionListData {
  entries?: RejectionItem[];
}

export interface ModItem {
  id: string;
  name?: string;
  version?: string;
  status: string;
  caps?: string[];
  pending_caps?: string[];
  errors: number;
  last_error?: string;
  host_mode?: string;
}

export interface ModListData {
  mods?: ModItem[];
}

export interface LedgerChange {
  change_id: number;
  entry_id: string;
  kind: string;
  action: string;
  who: string;
  why?: string;
  diff_summary?: string;
  ts: number;
  undoable: boolean;
}

export interface LedgerListData {
  changes?: LedgerChange[];
  entries?: Array<{ id: string; kind: string; status: string; who: string; ts: number }>;
}

export interface MemoryHit {
  id: string;
  kind: string;
  harness?: string;
  date: string;
  title?: string;
  excerpt: string;
}

export interface MemorySearchData {
  note?: string;
  hits?: MemoryHit[];
}

export interface MemoryBrowseItem {
  id: string;
  version: number;
  tier: "loaded" | "recall" | string;
  kind: string;
  source: string;
  project?: string;
  locked: boolean;
  archived?: boolean;
  date?: string;
  file: string;
  line: number;
  line_chars: number;
  preview: string;
  text: string;
}

export interface MemoryCapacities {
  user_used: number;
  user_cap: number;
  memory_used: number;
  memory_cap: number;
}

export interface MemoryListData {
  items?: MemoryBrowseItem[];
  total?: number;
  has_more?: boolean;
  next_cursor?: string;
  capacities?: MemoryCapacities;
}

export function relTs(ts: number): string {
  if (!ts) return "";
  const d = Math.max(0, Math.floor(Date.now() / 1000) - ts);
  if (d < 60) return "now";
  if (d < 3600) return `${Math.floor(d / 60)}m ago`;
  if (d < 86400) return `${Math.floor(d / 3600)}h ago`;
  return `${Math.floor(d / 86400)}d ago`;
}

export function baseName(p: string): string {
  const parts = p.split("/").filter(Boolean);
  return parts.length ? parts[parts.length - 1] : p;
}

export function scopeLabel(projects?: string, harnesses?: string, models?: string, piOnly = false): string {
  const parts: string[] = [];
  const proj = (projects || "")
    .split(",")
    .map((s) => s.trim())
    .filter(Boolean);
  if (proj.length) parts.push(`Only: ${proj.map(baseName).join(", ")}`);
  else parts.push("All projects");
  const mod = (models || "").trim();
  if (mod) parts.push(mod);
  if (piOnly) parts.push("pi only");
  else if ((harnesses || "").trim()) parts.push((harnesses || "").trim());
  return parts.join(" · ");
}

export function policyTitle(kind?: string): string {
  if (kind === "error_streak_redirect") return "Redirect repeated failing tool calls";
  if (kind === "exact_retry_blocker") return "Break identical retry loops";
  return kind || "Runtime policy";
}

export function policyWhatChanges(kind?: string, threshold = 3): string {
  if (kind === "error_streak_redirect") {
    return `After ${threshold} failing tool calls in a row, Deckhand sends pi a short reminder to step back and try a different approach.`;
  }
  if (kind === "exact_retry_blocker") {
    return `After ${threshold} identical tool calls in a row, Deckhand sends pi a short reminder to inspect the error before retrying.`;
  }
  return `Triggers after ${threshold} consecutive events in a pi tab.`;
}

export function proposalRareBadge(p: ProposalItem): string {
  if (p.kind === "policy") return "pi policy";
  if (p.kind === "skill") return p.skill_op ? "Skill edit" : "Skill";
  if (p.kind === "customization") return "CUSTOMIZATION";
  if (p.kind === "subagent_profile") return "Subagent profile";
  return "";
}

export function proposalIsLoaded(p: ProposalItem): boolean {
  return p.mem_target === "user" || p.mem_target === "memory" || p.mem_target === "loaded";
}

export function proposalTitle(p: ProposalItem): string {
  if (p.kind === "policy") return p.summary || policyTitle(p.policy_kind);
  if (p.kind === "skill") return p.summary || p.skill_name || p.id;
  if (p.kind === "customization") return p.summary || p.target_file || "Customization change";
  if (p.kind === "subagent_profile") return p.summary || (p.profile_slug ? `Update ${p.profile_slug} profile` : "Subagent profile update");
  return p.summary || p.mem_text || p.id;
}

export function proposalDeliveryFallback(p: ProposalItem): string {
  if (p.delivery) return p.delivery;
  if (p.kind === "policy") return policyWhatChanges(p.policy_kind, p.policy_threshold || 3);
  if (p.kind === "skill") return p.skill_description || p.summary || "";
  if (p.kind === "customization") return "Applies this agent-requested customization change on your Mac.";
  if (p.kind === "subagent_profile") return `Updates ${p.target_file || "subagent profile"} on your Mac.`;
  return p.mem_text || p.summary || "";
}

export function warnLine(s: string): string {
  return s.startsWith("⚠") ? s : `⚠ ${s}`;
}
