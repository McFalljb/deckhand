// Shared by the Atlas panels (AtlasPage.tsx and atlas/*.tsx): the replies' shapes and the
// plain-English helpers.

import type {
  AtlasWireLedgerChange,
  AtlasWireLedgerList,
  AtlasWireMemoryCapacities,
  AtlasWireMemoryHit,
  AtlasWireMemoryItem,
  AtlasWireMemoryList,
  AtlasWireMemorySearch,
  AtlasWireMod,
  AtlasWireModList,
  AtlasWireOverview,
  AtlasWirePolicy,
  AtlasWirePolicyList,
  AtlasWireProposal,
  AtlasWireProposalList,
  AtlasWireRejection,
  AtlasWireRejectionList,
} from "../atlas_wire.gen.ts";

// The replies' shapes: the generated wire types (atlas_wire.gen.ts, from src/core/atlas_wire.odin).
export type ProposalItem = AtlasWireProposal;
export type ProposalListData = AtlasWireProposalList;
export type AtlasOverviewData = AtlasWireOverview;
export type PolicyItem = AtlasWirePolicy;
export type PolicyListData = AtlasWirePolicyList;
export type RejectionItem = AtlasWireRejection;
export type RejectionListData = AtlasWireRejectionList;
export type ModItem = AtlasWireMod;
export type ModListData = AtlasWireModList;
export type LedgerChange = AtlasWireLedgerChange;
export type LedgerListData = AtlasWireLedgerList;
export type MemoryHit = AtlasWireMemoryHit;
export type MemorySearchData = AtlasWireMemorySearch;
export type MemoryBrowseItem = AtlasWireMemoryItem;
export type MemoryCapacities = AtlasWireMemoryCapacities;
export type MemoryListData = AtlasWireMemoryList;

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
    return `After ${threshold} failing tool calls in a row, Deckhand sends the agent a short reminder to step back and try a different approach.`;
  }
  if (kind === "exact_retry_blocker") {
    return `After ${threshold} identical tool calls in a row, Deckhand sends the agent a short reminder to inspect the error before retrying.`;
  }
  return `Triggers after ${threshold} consecutive events in an agent tab.`;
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

// A problem's title without the memory fence lines around it (untrusted telemetry, shown as text).
export function stripFence(s: string): string {
  let out = (s || "").trim();
  if (out.startsWith("<<<")) {
    const nl = out.indexOf("\n");
    if (nl >= 0) out = out.slice(nl + 1);
  }
  const end = out.lastIndexOf("\n<<<");
  if (end >= 0) out = out.slice(0, end);
  return out.trim();
}

export function fmtMs(ms: number): string {
  if (ms <= 0) return "0ms";
  if (ms < 1000) return `${Math.round(ms)}ms`;
  if (ms < 60_000) return `${(ms / 1000).toFixed(1)}s`;
  return `${(ms / 60_000).toFixed(1)}m`;
}
