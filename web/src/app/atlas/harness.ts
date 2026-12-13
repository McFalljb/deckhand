// Harness v3 in a browser (atlas/Pinned.tsx, atlas/InboxPanel.tsx, atlas/CasesSection.tsx): the
// plain-English labels and lines the window shows for Cases, Inbox cards, the Harness Health banner,
// Receipts and the fixes being verified, and the "at your Mac" notes for what a browser may not do.
// A browser is read-mostly: it reads (atlas_overview, proposal_list, atlas_cases_list) and may ask
// for the Draft Issue text and the Fix Session preview; aside from finding decisions, other harness actions are this Mac's
// user's only, so the page shows its note and never sends it.

import type {
  AtlasWireCase,
  AtlasWireFixPR,
  AtlasWireHarnessHealth,
  AtlasWireLoopMergePreview,
  AtlasWireOverview,
  AtlasWireProposal,
  AtlasWireProposalCase,
  AtlasWireReceipt,
  AtlasWireVerifying,
} from "../atlas_wire.gen.ts";
import { baseName, proposalRareBadge } from "./shared.ts";

// ---- the "at your Mac" notes ----
export const MAC_HEALTH = "Switch model or retry at your Mac";
export const MAC_APPROVE = "Approve or dismiss at your Mac";
export const MAC_INVESTIGATE = "Investigate at your Mac";
export const MAC_INVESTIGATE_MUTE = "Investigate or Mute 30d at your Mac";
export const MAC_UNMUTE = "Unmute at your Mac";
export const MAC_FIX_OPEN = "Open Fix Session at your Mac: it pre-fills a new pi session and never sends it";
export const FIX_BRIEF_APPROVE = "Approve once it is fixed: Deckhand verifies it over 7-14 days and may reopen it.";
export const UNVERIFIED_SOURCE = "Unverified source";
// an Inbox card's (the window's ui_atlas_inbox_cards.odin)
export const UNVERIFIED_INBOX = "Unverified source: Deckhand did not stamp this report itself. Check the evidence before you act on it.";
export const NO_PROBLEM_ROWS = "No detector rows for this Case in the last 30 days.";
export const NOT_IN_TOP_ROWS = "Not in the top 25 detector rows for the last 30 days.";
export const MAC_FIX_SESSION = "Fix Session: at your Mac";

const plural = (n: number, one: string, many = one + "s") => `${n} ${n === 1 ? one : many}`;

// ---- Harness Health ----
// Paused: the banner shows (harness_health.paused, or an older core's auth_paused_model).
export function healthPaused(ov: AtlasWireOverview | null | undefined): boolean {
  if (!ov) return false;
  return !!ov.harness_health?.paused || !!ov.auth_paused_model;
}

export function healthKindLabel(kind: string): string {
  if (kind === "auth") return "Auth expired";
  if (kind === "failures") return "Repeated failures";
  if (kind === "provider") return "Provider error";
  return "Paused";
}

// "Auth expired on anthropic/claude-x" (the model: harness_health's, else auth_paused_model).
export function healthHeadline(h: AtlasWireHarnessHealth | undefined, authPausedModel = ""): string {
  const kind = h?.kind && h.kind !== "ok" ? h.kind : authPausedModel ? "auth" : "";
  const model = h?.model || h?.auth_paused_model || authPausedModel;
  return model ? `${healthKindLabel(kind)} on ${model}` : healthKindLabel(kind);
}

// The banner's second line: the core's reason is "Atlas paused (<model>): <why>" (atlas_runner.odin
// atlas_health_snapshot), and the headline already says who paused, so only <why> is shown.
export function healthReason(reason: string): string {
  const r = String(reason || "").trim();
  if (!r.startsWith("Atlas paused (")) return r;
  const at = r.indexOf("): ");
  return at >= 0 ? r.slice(at + 3).trim() : r;
}

// ---- Receipts ----
// "MCP launch errors 12 → 0 (18 runs)"
export function receiptLine(r: AtlasWireReceipt): string {
  return `${r.title || r.case_id} ${r.baseline_hits} → ${r.post_hits} (${plural(r.post_uses, "run")})`;
}

// ---- the honest empty state ----
// The window's (ui_atlas_inbox_cards.odin atlas_verifying_left): the soonest fix still counting,
// "due today" at 0, "awaiting the weekly check" when every fix waits for the weekly pass.
export function verifyingHeadline(v: AtlasWireVerifying[] | undefined): string {
  const list = Array.isArray(v) ? v : [];
  if (!list.length) return "Nothing needs you";
  let soonest = -1;
  for (const x of list) if (!x.awaiting_sweep && (soonest < 0 || x.days_left < soonest)) soonest = x.days_left;
  const when = soonest < 0 ? "awaiting the weekly check" : soonest <= 0 ? "due today" : `${soonest}d left`;
  return `Nothing needs you · ${plural(list.length, "fix", "fixes")} being verified (${when})`;
}

export function verifyingWhen(v: AtlasWireVerifying): string {
  return v.awaiting_sweep ? "awaiting the weekly check" : v.days_left <= 0 ? "due today" : `${v.days_left}d left`;
}

// ---- reach ----
type Reach = { friction_minutes: number; distinct_root_sessions: number; distinct_projects: number };
const repos = (c: Reach) => (Number(c.distinct_projects || 0) > 1 ? ` (${c.distinct_projects} repos)` : "");

// An Inbox card's header (the window's atlas_card_cost): "38 min across 2 sessions (2 repos)",
// "under 1 min", "seen in 2 sessions"; with no Case, "came up in 3 sessions".
export function proposalCost(p: AtlasWireProposal): string {
  const c = p.case;
  if (!c || !c.case_id) return Number(p.seen_sessions || 0) > 1 ? `came up in ${p.seen_sessions} sessions` : "";
  const m = Number(c.friction_minutes || 0);
  const mins = m >= 1 ? `${Math.round(m)} min` : m > 0 ? "under 1 min" : "";
  const n = Number(c.distinct_root_sessions || 0);
  const sess = n > 0 ? plural(n, "session") : "";
  if (mins && sess) return `${mins} across ${sess}${repos(c)}`;
  if (mins) return mins;
  if (sess) return `seen in ${sess}${repos(c)}`;
  return "";
}

// A Case row's reach (the window's ui_atlas_cases.odin): "under 1 min", "38 min" or "2.5 h" across
// N sessions, then the repos when more than one.
export function reachLine(c: Reach | undefined | null): string {
  if (!c) return "";
  const m = Number(c.friction_minutes || 0);
  const mins = m < 1 ? "under 1 min" : m < 120 ? `${Math.round(m)} min` : `${(m / 60).toFixed(1)} h`;
  return `${mins} across ${plural(Number(c.distinct_root_sessions || 0), "session")}${repos(c)}`;
}

// ---- Inbox cards ----
const KIND_LABELS: Record<string, string> = {
  skill_patch: "Skill patch",
  rule_proposal: "Rule",
  triggered_lesson: "Triggered lesson",
  fix_brief: "Fix brief",
  hygiene_cleanup: "Hygiene cleanup",
  agents_md_promo: "AGENTS.md promotion",
  memory: "Memory note",
  customization: "Customization",
};

export function proposalKindLabel(p: AtlasWireProposal): string {
  return KIND_LABELS[p.kind] || proposalRareBadge(p) || p.kind;
}

// A hygiene card's target (the window's atlas_card_target).
const CLEANUP_OPS: Record<string, string> = { dedup_merge: "duplicate notes", archive_stale: "unused notes and skills", migrate_recall: "Recall notes" };
export const cleanupOpLabel = (op = "") => CLEANUP_OPS[op] || "memory";

// A triggered lesson's heading (the window's atlas_card_trigger_heading): a command (op_class), a
// file (path_glob), else an error.
export function triggerLine(kind = "", key = ""): string {
  const what = kind === "op_class" ? "a command" : kind === "path_glob" ? "a file" : "an error";
  const k = key.trim();
  return k ? `Shown when ${what} matches ${k}:` : `Shown when ${what} matches:`;
}

// What a card is about: the skill, rule file, trigger, Case target or file.
export function proposalTarget(p: AtlasWireProposal): string {
  const pl = p.payload ?? {};
  switch (p.kind) {
    // the window's (atlas_card_target) for the new kinds
    case "skill_patch": {
      const name = p.skill_name || pl.skill_name || "";
      if (p.case_id && (p.stale || p.patch_receipt)) return name;
      const v = Number(p.skill_base_version || pl.skill_base_version || 0);
      return v > 0 ? `${name} (v${v} → v${v + 1})` : name; // a patch bumps the version by one
    }
    case "rule_proposal": {
      let file = pl.rule_target || "";
      let kind = "global";
      const c = file.indexOf(":");
      if (c >= 0) [kind, file] = [file.slice(0, c), file.slice(c + 1)];
      if (!file) file = "AGENTS.md";
      return kind === "project" && pl.rule_project_root ? `${baseName(pl.rule_project_root)}/${file}` : `${kind} ${file}`;
    }
    case "triggered_lesson":
      return pl.project_tag || "all projects";
    case "fix_brief":
      return pl.fix_target_name || pl.fix_target_kind || "";
    case "hygiene_cleanup":
      return cleanupOpLabel(pl.cleanup_op);
    case "agents_md_promo":
      return pl.promo_project_root ? `${baseName(pl.promo_project_root)}/AGENTS.md` : "AGENTS.md";
    case "subagent_profile":
      return p.profile_slug || p.target_file || "";
    case "policy":
      return "pi";
    case "skill":
      return p.skill_name || p.target_file || "";
  }
  return p.target_file || p.case?.target_name || "";
}

// A hygiene card's item, "<action>:<id>:<version>:<arg>" (curator_sweep.odin curator_item), in the
// window's words (ui_atlas_inbox_cards.odin atlas_cleanup_item_text): file (a heading for the notes
// after it; "" without one), keep, archive (arg: its file, or the note it is a copy of), promote and
// skill. Another action reads as itself.
export function cleanupItemLine(item: string): string {
  const parts = String(item || "").split(":");
  if (parts.length < 4) return item;
  const [action, id] = parts;
  const arg = parts.slice(3).join(":");
  switch (action) {
    case "file":
      return arg ? `In ${arg}:` : ""; // a heading for the notes that follow (dedup)
    case "keep":
      return `Keep note ^${id} (the copy that stays)`;
    case "archive":
      if (!arg) return `Archive note ^${id}`;
      if (arg.includes("/") || arg.endsWith(".md")) return `Archive note ^${id} (${arg})`;
      return `Archive note ^${id} (a copy of ^${arg})`; // dedup: arg is the note that stays
    case "promote": {
      const file = arg === "user" ? "USER.md" : arg === "memory" ? "MEMORY.md" : arg;
      return file ? `Move note ^${id} to ${file} (read every session)` : `Move note ^${id} to every session`;
    }
    case "skill":
      return `Archive unused skill ${id}`;
  }
  return `${action} ${id}`;
}

// The refs to cite, once each (the Case's, then a fix brief's own).
export function evidenceRefs(p: AtlasWireProposal): string[] {
  const out: string[] = [];
  for (const r of [...(p.case?.evidence_refs ?? []), ...(p.payload?.fix_evidence_refs ?? [])]) if (r && !out.includes(r)) out.push(r);
  return out;
}

// The lines a skill patch adds, as a diff ("+ " each), unless the core sent the diff itself; none
// when the patch no longer applies (patch_error).
export function skillPatchLines(p: AtlasWireProposal): string[] {
  if (p.patch_error || p.patch_receipt) return [];
  if (Array.isArray(p.patch_diff) && p.patch_diff.length) return p.patch_diff;
  const text = p.payload?.skill_patch_text || p.skill_patch_text || "";
  return text ? text.split("\n").map((ln) => `+ ${ln}`) : [];
}

// ---- Cases ----
const TIERS: Record<number, string> = { 1: "Harness / MCP breakage", 2: "Recurring friction", 3: "Performance regression", 4: "Hygiene" };
export const tierLabel = (t: number) => TIERS[t] || `Tier ${t}`;

const SOURCES: Record<string, string> = {
  tool_problem: "Detector",
  papercut: "Papercut",
  recurring_correction: "Correction",
  skill_friction: "Skill friction",
  hygiene: "Hygiene",
  swarm_health: "Subagents",
};
export const sourceLabel = (s: string) => SOURCES[s] || s;

const STATUSES: Record<string, string> = {
  // the window's chips (ui_atlas_cases.odin atlas_case_status)
  observed: "Open",
  investigating: "Investigating…",
  change_ready: "Fix waiting in Inbox",
  applied: "Verifying",
  verified: "Verified",
  no_effect: "Fix had no effect",
  regressed: "Came back after fix",
  inconclusive: "Inconclusive",
  resolved: "Resolved",
  unverifiable: "Unverifiable",
};
export const statusLabel = (s: string) => STATUSES[s] || s;

// Which of the three Case sections a row goes in (one atlas_cases_list {include_muted} split here):
// Closed for the core's closed statuses (atlas_cases.odin atlas_case_is_open_status: resolved, which
// a dismissal or an auto-retirement also ends in, verified, unverifiable), else Muted while muted,
// else the main list (observed, investigating, change_ready, applied, no_effect, regressed,
// inconclusive, and a status this page does not know).
export type CaseSection = "main" | "muted" | "closed";
export function caseSection(c: { status: string; muted: boolean }): CaseSection {
  if (c.status === "resolved" || c.status === "verified" || c.status === "unverifiable") return "closed";
  return c.muted ? "muted" : "main";
}

// A main-list row's status chip: "Investigating…", "Verifying (5d left)" / "Verifying (awaiting
// sweep)" for an applied Case (from verifying), else the status (none for observed).
export function caseStatusChip(c: { case_id: string; status: string }, verifying: AtlasWireVerifying[] = []): string {
  if (c.status === "investigating") return "Investigating…";
  if (c.status === "applied") {
    const v = verifying.find((x) => x.case_id === c.case_id);
    return v ? (v.awaiting_sweep ? "Verifying (awaiting sweep)" : `Verifying (${Math.max(0, v.days_left)}d left)`) : "Verifying";
  }
  return c.status && c.status !== "observed" ? statusLabel(c.status) : "";
}

// A closed row's status: an auto-retired Case says so.
export const closedStatusLabel = (c: { status: string; auto_retired_ts?: number }) => (c.status === "resolved" && c.auto_retired_ts ? "Auto-retired" : statusLabel(c.status));

// "Watching: <counter> (baseline: 3 in 40 runs)", as an Inbox card's watching line has it.
export function caseWatching(c: AtlasWireCase | AtlasWireProposalCase): string {
  if ("watching" in c && c.watching) return c.watching;
  if (!c.counter_query) return "";
  if (c.baseline_uses > 0) return `${c.counter_query} (baseline: ${c.baseline_hits} in ${c.baseline_uses} runs)`; // the core's exact form (pending_proposals.odin)
  if (c.distinct_root_sessions > 0) return `${c.counter_query} (baseline: ${plural(c.distinct_root_sessions, "session")})`;
  return c.counter_query;
}

// What may be done to a Case here: a Fix Session preview only for a core-stamped Case, the issue
// draft only for a Deckhand-targeted one (the core refuses the rest), Mute never for tier 1.
export const caseCanPreviewFix = (c: AtlasWireCase) => c.core_stamped && !c.unverified_source;
export const caseCanDraftIssue = (c: AtlasWireCase) => c.target_kind === "deckhand";
export const caseMacNote = (c: AtlasWireCase) => (c.severity_tier === 1 ? MAC_INVESTIGATE : MAC_INVESTIGATE_MUTE);

// A muted Case's lines: "Muted for 12 more days", its reason, and when it lifts by itself.
export function muteEndsLine(c: AtlasWireCase, nowS = Math.floor(Date.now() / 1000)): string {
  const ts = Number(c.mute_expires_ts || 0);
  if (ts <= 0) return "Muted";
  const left = ts - nowS;
  if (left < 86400) return "Muted for less than a day more"; // the window's atlas_case_muted_for
  return `Muted for ${plural(Math.ceil(left / 86400), "more day")}`;
}
export const MUTE_AUTO_LIFT = "Lifts by itself if its rate doubles";

// A detector Case's counter ("detector=<d>;key=<group key>"), or null for another source.
export function caseDetector(c: AtlasWireCase): { detector: string; key: string } | null {
  if (c.source_kind !== "tool_problem" && c.source_kind !== "swarm_health") return null;
  const q = c.counter_query || "";
  if (!q.startsWith("detector=")) return null;
  const at = q.indexOf(";key=");
  if (at < 0) return null;
  return { detector: q.slice("detector=".length, at), key: q.slice(at + ";key=".length) };
}

// The atlas_problems row of a detector Case: a problem's id is prob_<tag>_<the first 12 hex of
// SHA-256(detector NUL group key)> (src/core/atlas_problems.odin atlas_problem_id), so the row is
// matched by its key, not its title.
export function problemIdHash(detector: string, key: string): string {
  return sha256Hex(`${detector}\u0000${key}`).slice(0, 12);
}
export function problemMatchesCase(problemId: string, problemDetector: string, d: { detector: string; key: string }): boolean {
  return problemDetector === d.detector && problemId.endsWith("_" + problemIdHash(d.detector, d.key));
}

// SHA-256 of a string's UTF-8 bytes, as hex (a browser page served over plain HTTP has no
// crypto.subtle).
const K = new Uint32Array([
  0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3,
  0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
  0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13,
  0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
  0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3, 0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208,
  0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
]);
export function sha256Hex(s: string): string {
  const msg = new TextEncoder().encode(s);
  const n = (((msg.length + 8) >> 6) + 1) << 6;
  const buf = new Uint8Array(n);
  buf.set(msg);
  buf[msg.length] = 0x80;
  const dv = new DataView(buf.buffer);
  dv.setUint32(n - 8, Math.floor(msg.length / 0x20000000));
  dv.setUint32(n - 4, (msg.length * 8) >>> 0);
  const H = new Uint32Array([0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19]);
  const W = new Uint32Array(64);
  const ror = (x: number, r: number) => (x >>> r) | (x << (32 - r));
  for (let o = 0; o < n; o += 64) {
    for (let i = 0; i < 16; i++) W[i] = dv.getUint32(o + i * 4);
    for (let i = 16; i < 64; i++) {
      const a = W[i - 15];
      const b = W[i - 2];
      W[i] = W[i - 16] + (ror(a, 7) ^ ror(a, 18) ^ (a >>> 3)) + W[i - 7] + (ror(b, 17) ^ ror(b, 19) ^ (b >>> 10));
    }
    let [a, b, c, d, e, f, g, h] = H;
    for (let i = 0; i < 64; i++) {
      const t1 = (h + (ror(e, 6) ^ ror(e, 11) ^ ror(e, 25)) + ((e & f) ^ (~e & g)) + K[i] + W[i]) >>> 0;
      const t2 = ((ror(a, 2) ^ ror(a, 13) ^ ror(a, 22)) + ((a & b) ^ (a & c) ^ (b & c))) >>> 0;
      h = g;
      g = f;
      f = e;
      e = (d + t1) >>> 0;
      d = c;
      c = b;
      b = a;
      a = (t1 + t2) >>> 0;
    }
    H[0] += a;
    H[1] += b;
    H[2] += c;
    H[3] += d;
    H[4] += e;
    H[5] += f;
    H[6] += g;
    H[7] += h;
  }
  return Array.from(H, (x) => x.toString(16).padStart(8, "0")).join("");
}

export const findingLabels = new Map([
  ["fix", "Fix it"],
  ["stop", "Stop"],
  ["merge_preview", "Review & Merge"],
  ["revert", "Revert"],
  ["later", "Later"],
  ["not_this", "Not this"],
  ["restore", "Restore"],
  ["keep", "Keep"],
  ["untracked", "End tracking"],
]);

// Mirror Core's restricted PR grammar; never resolve an arbitrary stored URL against this page.
export function findingDiff(pr: Pick<AtlasWireFixPR, "url" | "number">): string {
  const m = /^https:\/\/github\.com\/([\w.-]+)\/([\w.-]+)\/pull\/(\d{1,9})$/.exec(pr.url);
  if (!m || m[0] !== pr.url || [m[1], m[2]].some((s) => s === "." || s === "..") || !pr.number || Number(m[3]) !== pr.number) return "";
  return pr.url + "/files";
}

export function findingShortSha(sha?: string): string {
  if (!sha) return "";
  return sha.length > 12 ? sha.slice(0, 12) : sha;
}

export function findingMsDelta(ms: number): string {
  const sign = ms > 0 ? "+" : "";
  if (Math.abs(ms) >= 1000) return `${sign}${(ms / 1000).toFixed(1)}s`;
  return `${sign}${ms}ms`;
}

export function findingWindowText(w: { hits: number; opportunities: number; log_ms_mean?: number }): string {
  if (w.log_ms_mean && w.log_ms_mean > 0) return `${w.hits}/${w.opportunities} (log-ms ${w.log_ms_mean.toFixed(2)})`;
  if (w.opportunities > 0) return `${w.hits}/${w.opportunities} (${((w.hits * 1000) / w.opportunities).toFixed(1)}/1k)`;
  return `${w.hits}/${w.opportunities}`;
}

export function findingReasonIsStale(reason?: string): boolean {
  const low = String(reason || "").toLowerCase();
  return low.includes("changed since you looked") ||
    low.includes("finding changed during preview") ||
    low.includes("finding changed since preview");
}

export function findingContinueOnMacLine(reason?: string): string {
  const trimmed = String(reason || "").trim();
  if (!trimmed) return "Continue on Mac: merge preview is not eligible";
  if (trimmed.toLowerCase().startsWith("continue on mac:")) return trimmed;
  return `Continue on Mac: ${trimmed}`;
}

export interface ActiveMergePreview {
  findingId: string;
  v: number;
  preview: AtlasWireLoopMergePreview;
}

export interface AtlasHarnessSession {
  serial: number;
  pending: Set<string>;
  reload: Set<() => void>;
  listeners: Set<() => void>;
  previewGen: number;
  activeMergePreview: ActiveMergePreview | null;
  setActiveMergePreview: (next: ActiveMergePreview | null) => void;
  clearActiveMergePreview: () => void;
}

const harnessSessions = new WeakMap<object, AtlasHarnessSession>();

export function getAtlasHarnessSession(link: object, serial: number, live = true): AtlasHarnessSession {
  let s = harnessSessions.get(link);
  if (!s || s.serial !== serial) {
    s = {
      serial,
      pending: new Set(),
      reload: new Set(),
      listeners: new Set(),
      previewGen: 0,
      activeMergePreview: null,
      setActiveMergePreview(next) {
        s!.previewGen += 1;
        s!.activeMergePreview = next;
        for (const fn of s!.listeners) fn();
      },
      clearActiveMergePreview() {
        s!.previewGen += 1;
        if (!s!.activeMergePreview) return;
        s!.activeMergePreview = null;
        for (const fn of s!.listeners) fn();
      },
    };
    harnessSessions.set(link, s);
  }
  if (!live && s.activeMergePreview) {
    s.clearActiveMergePreview();
  }
  return s;
}

export function clearAtlasHarnessMergePreview(link: object) {
  harnessSessions.get(link)?.clearActiveMergePreview();
}
