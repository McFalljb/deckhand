// Dedicated Atlas Page for desktop web and phone (Self-Improving Harness v2 parity).
// Mirrors the native Atlas Control Center with calm plain-English wording:
//   - Chat (Atlas terminal, or Start Atlas empty state)
//   - Inbox (pending proposals from proposal_list; local-Mac-only approval note)
//   - Policies (pi-only runtime policies from policy_list; local-Mac-only toggle note)
//   - Mods (Lua mods from mod_list; remote Disable/Revert, local-Mac-only Approve/Reload)
//   - Memory (memory_search, memory_open inline expansion, memory_rebuild)
//   - History & Safety (Emergency Pauses, Safety Dials, Dismissed list from rejection_list,
//     and Change Log with one-click Undo)

import { useEffect, useRef, useState } from "preact/hooks";
import { useApp } from "./ctx.ts";
import { Icon } from "./icons.tsx";
import { IconButton } from "./Sidebar.tsx";
import { TermPane } from "./Term.tsx";
import { agentName, toggleAtlas } from "./Bars.tsx";
import { ATLAS_START, atlasNeedsStart } from "./phone.ts";
import { Windowed, type WItem } from "./Windowed.tsx";

type AtlasTab = "chat" | "inbox" | "policies" | "mods" | "memory" | "history";

interface ProposalItem {
  id: string;
  kind: "memory" | "skill" | "policy" | string;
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
  is_pattern?: boolean;
  cluster_sig?: string;
  created_ts?: number;
}

interface ProposalListData {
  count?: number;
  proposals?: ProposalItem[];
}

interface AtlasOverviewData {
  pending_mods?: number;
  pending_rules?: number;
  pending_proposals?: number;
  total_pending?: number;
  review_budget?: {
    sessions_24h?: number;
  };
}

interface PolicyItem {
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

interface PolicyListData {
  policies?: PolicyItem[];
}

interface RejectionItem {
  id: string;
  signature: string;
  target_surface?: string;
  scope_key?: string;
  summary?: string;
  reason?: string;
  created_ts?: number;
}

interface RejectionListData {
  entries?: RejectionItem[];
}

interface ModItem {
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

interface ModListData {
  mods?: ModItem[];
}

interface LedgerChange {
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

interface LedgerListData {
  changes?: LedgerChange[];
  entries?: Array<{ id: string; kind: string; status: string; who: string; ts: number }>;
}

interface MemoryHit {
  id: string;
  kind: string;
  harness?: string;
  date: string;
  title?: string;
  excerpt: string;
}

interface MemorySearchData {
  note?: string;
  hits?: MemoryHit[];
}

interface MemoryBrowseItem {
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

interface MemoryCapacities {
  user_used: number;
  user_cap: number;
  memory_used: number;
  memory_cap: number;
}

interface MemoryListData {
  items?: MemoryBrowseItem[];
  total?: number;
  has_more?: boolean;
  next_cursor?: string;
  capacities?: MemoryCapacities;
}

function relTs(ts: number): string {
  if (!ts) return "";
  const d = Math.max(0, Math.floor(Date.now() / 1000) - ts);
  if (d < 60) return "now";
  if (d < 3600) return `${Math.floor(d / 60)}m ago`;
  if (d < 86400) return `${Math.floor(d / 3600)}h ago`;
  return `${Math.floor(d / 86400)}d ago`;
}

function baseName(p: string): string {
  const parts = p.split("/").filter(Boolean);
  return parts.length ? parts[parts.length - 1] : p;
}

function scopeLabel(projects?: string, harnesses?: string, models?: string, piOnly = false): string {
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

function policyTitle(kind?: string): string {
  if (kind === "error_streak_redirect") return "Redirect repeated failing tool calls";
  if (kind === "exact_retry_blocker") return "Break identical retry loops";
  return kind || "Runtime policy";
}

function policyWhatChanges(kind?: string, threshold = 3): string {
  if (kind === "error_streak_redirect") {
    return `After ${threshold} failing tool calls in a row, Deckhand sends pi a short reminder to step back and try a different approach.`;
  }
  if (kind === "exact_retry_blocker") {
    return `After ${threshold} identical tool calls in a row, Deckhand sends pi a short reminder to inspect the error before retrying.`;
  }
  return `Triggers after ${threshold} consecutive events in a pi tab.`;
}

function proposalRareBadge(p: ProposalItem): string {
  if (p.kind === "policy") return "pi policy";
  if (p.kind === "skill") return p.skill_op ? "Skill edit" : "Skill";
  return "";
}

function proposalIsLoaded(p: ProposalItem): boolean {
  return p.mem_target === "user" || p.mem_target === "memory" || p.mem_target === "loaded";
}

function proposalTitle(p: ProposalItem): string {
  if (p.kind === "policy") return p.summary || policyTitle(p.policy_kind);
  if (p.kind === "skill") return p.summary || p.skill_name || p.id;
  return p.summary || p.mem_text || p.id;
}

function proposalDeliveryFallback(p: ProposalItem): string {
  if (p.delivery) return p.delivery;
  if (p.kind === "policy") return policyWhatChanges(p.policy_kind, p.policy_threshold || 3);
  if (p.kind === "skill") return p.skill_description || p.summary || "";
  return p.mem_text || p.summary || "";
}

function warnLine(s: string): string {
  return s.startsWith("⚠") ? s : `⚠ ${s}`;
}

export function AtlasSidebarButton({ compact }: { compact?: boolean }) {
  const app = useApp();
  const { store } = app;
  const name = agentName(app);
  const active = app.phone ? !!app.overlay.atlas : !!store.homeOpen;
  const unread = Number(store.agent?.unread ?? 0);
  const home = store.session(store.homeSession);
  const tab = home ? store.tabs(home.id)[0] : undefined;
  const working = tab?.agent === "working";
  const waiting = !!tab?.waiting;

  return (
    <button
      type="button"
      class={"atlas-sidebar-btn" + (active ? " active" : "") + (compact ? " compact" : "")}
      onClick={() => toggleAtlas(app)}
      aria-pressed={active ? "true" : "false"}
    >
      <Icon name="file-agent" size={15} />
      <span class="atlas-sidebar-label">{name}</span>
      <span class="spacer" />
      {waiting ? <span class="atlas-dot waiting" title="Needs you" /> : working ? <span class="atlas-dot working" title="Working" /> : null}
      {!active && unread > 0 ? <span class="atlas-unread-pill">{unread > 99 ? "99+" : unread}</span> : null}
    </button>
  );
}

export function AtlasPage({ phone }: { phone?: boolean }) {
  const app = useApp();
  const { store } = app;
  const [tab, setTab] = useState<AtlasTab>("chat");
  const [starting, setStarting] = useState(false);

  // Inbox (pending proposals)
  const [proposals, setProposals] = useState<ProposalItem[]>([]);
  const [propLoading, setPropLoading] = useState(false);
  const [propMsg, setPropMsg] = useState("");
  const [overview, setOverview] = useState<AtlasOverviewData | null>(null);
  const [expandedPropId, setExpandedPropId] = useState<string | null>(null);

  // Policies (pi only)
  const [policies, setPolicies] = useState<PolicyItem[]>([]);
  const [polLoading, setPolLoading] = useState(false);
  const [polMsg, setPolMsg] = useState("");

  // Dismissed patterns + Change Log
  const [rejections, setRejections] = useState<RejectionItem[]>([]);
  const [changes, setChanges] = useState<LedgerChange[]>([]);
  const [ledgerLoading, setLedgerLoading] = useState(false);
  const [ledgerMsg, setLedgerMsg] = useState("");
  const [undoBusy, setUndoBusy] = useState<number | null>(null);

  // Mods state
  const [mods, setMods] = useState<ModItem[]>([]);
  const [modsLoading, setModsLoading] = useState(false);
  const [modsMsg, setModsMsg] = useState("");

  // Memory search & "What Atlas knows" browser state
  const [memMode, setMemMode] = useState<"browse" | "search">("browse");
  const [memTier, setMemTier] = useState<"" | "loaded" | "recall">("");
  const [memBrowseItems, setMemBrowseItems] = useState<MemoryBrowseItem[]>([]);
  const [memBrowseTotal, setMemBrowseTotal] = useState(0);
  const [memBrowseHasMore, setMemBrowseHasMore] = useState(false);
  const [memBrowseCursor, setMemBrowseCursor] = useState("");
  const [memCaps, setMemCaps] = useState<MemoryCapacities>({ user_used: 0, user_cap: 1500, memory_used: 0, memory_cap: 4000 });
  const [memBrowseLoading, setMemBrowseLoading] = useState(false);
  const [memBrowseErr, setMemBrowseErr] = useState("");
  const [memSelectedId, setMemSelectedId] = useState<string>("");
  const [query, setQuery] = useState("");
  const [memHits, setMemHits] = useState<MemoryHit[]>([]);
  const [memNote, setMemNote] = useState("");
  const [memSearched, setMemSearched] = useState(false);
  const [memBusy, setMemBusy] = useState(false);
  const [openHitId, setOpenHitId] = useState<string | null>(null);
  const [openHitBody, setOpenHitBody] = useState("");
  const searchSeqRef = useRef(0);
  const openSeqRef = useRef(0);
  const browseSeqRef = useRef(0);

  const name = agentName(app);
  const home = store.session(store.homeSession);
  const homeTab = home ? store.tabs(home.id)[0] : undefined;

  const loadProposals = async () => {
    setPropLoading(true);
    const [r, ov] = await Promise.all([
      app.run({ type: "proposal_list", brief: true }),
      app.run({ type: "atlas_overview" }),
    ]);
    setPropLoading(false);
    if (!r.ok) {
      setPropMsg(r.error || "Could not load Inbox suggestions");
      return;
    }
    const data = (r.data || {}) as ProposalListData;
    setProposals(Array.isArray(data.proposals) ? data.proposals : []);
    setPropMsg("");
    if (ov.ok && ov.data) {
      setOverview(ov.data as AtlasOverviewData);
    }
  };

  const loadPolicies = async () => {
    setPolLoading(true);
    const r = await app.run({ type: "policy_list" });
    setPolLoading(false);
    if (!r.ok) {
      setPolMsg(r.error || "Could not load runtime policies");
      return;
    }
    const data = (r.data || {}) as PolicyListData;
    setPolicies(Array.isArray(data.policies) ? data.policies : []);
    setPolMsg("");
  };

  const loadHistory = async () => {
    setLedgerLoading(true);
    const [lr, rr] = await Promise.all([
      app.run({ type: "ledger_list", limit: 50 }),
      app.run({ type: "rejection_list" }),
    ]);
    setLedgerLoading(false);
    if (!lr.ok) {
      setLedgerMsg(lr.error || "Could not load change log");
    } else {
      const data = (lr.data || {}) as LedgerListData;
      setChanges(Array.isArray(data.changes) ? data.changes : []);
      setLedgerMsg("");
    }
    if (rr.ok) {
      const rdata = (rr.data || {}) as RejectionListData;
      setRejections(Array.isArray(rdata.entries) ? rdata.entries : []);
    }
  };

  const loadMods = async () => {
    setModsLoading(true);
    const r = await app.run({ type: "mod_list" });
    setModsLoading(false);
    if (!r.ok) {
      setModsMsg(r.error || "Could not load mods");
      return;
    }
    const data = (r.data || {}) as ModListData;
    setMods(Array.isArray(data.mods) ? data.mods : []);
    setModsMsg("");
  };

  useEffect(() => {
    void loadProposals();
  }, []);

  const loadMemoryBrowse = async (reset: boolean, tierOverride?: "" | "loaded" | "recall") => {
    const seq = ++browseSeqRef.current;
    const tier = tierOverride !== undefined ? tierOverride : memTier;
    const after = reset ? "" : memBrowseCursor;
    setMemBrowseLoading(true);
    const cmd: Record<string, unknown> = { type: "memory_list", limit: 100 };
    if (tier) cmd.tier = tier;
    if (after) cmd.after = after;
    const r = await app.run(cmd);
    if (seq !== browseSeqRef.current) return;
    setMemBrowseLoading(false);
    if (!r.ok) {
      setMemBrowseErr(r.error || "Could not load memory entries");
      return;
    }
    const d = (r.data || {}) as MemoryListData;
    const nextItems = Array.isArray(d.items) ? d.items : [];
    const merged: MemoryBrowseItem[] = [];
    const seen = new Set<string>();
    for (const it of reset ? nextItems : [...memBrowseItems, ...nextItems]) {
      if (!it.id || seen.has(it.id)) continue;
      seen.add(it.id);
      merged.push(it);
    }
    setMemBrowseItems(merged);
    setMemBrowseTotal(Number(d.total ?? merged.length));
    setMemBrowseHasMore(!!d.has_more);
    setMemBrowseCursor(String(d.next_cursor || ""));
    if (d.capacities) {
      setMemCaps({
        user_used: Number(d.capacities.user_used ?? 0),
        user_cap: Number(d.capacities.user_cap ?? 1500),
        memory_used: Number(d.capacities.memory_used ?? 0),
        memory_cap: Number(d.capacities.memory_cap ?? 4000),
      });
    }
    setMemBrowseErr("");
    if (reset) {
      setMemSelectedId((cur) => (cur && merged.some((it) => it.id === cur) ? cur : ""));
    }
  };

  const memorySyncGen = store.memorySyncGen;

  useEffect(() => {
    if (tab === "inbox") void loadProposals();
    if (tab === "policies") void loadPolicies();
    if (tab === "history") void loadHistory();
    if (tab === "mods") void loadMods();
    if (tab === "memory" && memMode === "browse") void loadMemoryBrowse(true);
  }, [tab, memMode, memorySyncGen]);

  const disableMod = async (id: string) => {
    const r = await app.run({ type: "mod_disable", id });
    if (!r.ok) app.toast(r.error || "Could not disable mod", true);
    else {
      app.toast(`Disabled mod ${id}`);
      await loadMods();
    }
  };

  const revertMod = async (id: string) => {
    const r = await app.run({ type: "mod_revert", id });
    if (!r.ok) app.toast(r.error || "Could not revert mod", true);
    else {
      app.toast(`Reverted mod ${id}`);
      await loadMods();
    }
  };

  const checkIntegrity = async () => {
    const r = await app.run({ type: "ledger_check" });
    if (!r.ok) {
      app.toast(r.error || "Integrity check failed", true);
      return;
    }
    const d = (r.data || {}) as { checked?: number; clean?: number; ok?: boolean };
    const checked = Number(d.checked ?? 0);
    const clean = Number(d.clean ?? 0);
    const oob = Math.max(0, checked - clean);
    app.toast(oob === 0 ? `Integrity OK (${checked} checked)` : `${oob} out-of-band edit(s) found`, oob > 0);
    await loadHistory();
  };

  const runUndo = async (changeId: number) => {
    setUndoBusy(changeId);
    const r = await app.run({ type: "ledger_undo", change_id: changeId });
    setUndoBusy(null);
    if (!r.ok) {
      app.toast(r.error || "Undo failed", true);
      return;
    }
    app.toast(`Reverted change #${changeId}`);
    await loadHistory();
  };

  const runSearch = async (e?: Event) => {
    e?.preventDefault();
    const q = query.trim();
    if (!q) return;
    const seq = ++searchSeqRef.current;
    openSeqRef.current += 1;
    setMemBusy(true);
    setMemSearched(true);
    setOpenHitId(null);
    setOpenHitBody("");
    const r = await app.run({ type: "memory_search", query: q, limit: 20 });
    if (seq !== searchSeqRef.current) return;
    setMemBusy(false);
    if (!r.ok) {
      setMemNote(r.error || "Memory search failed");
      setMemHits([]);
      return;
    }
    const d = (r.data || {}) as MemorySearchData;
    setMemHits(Array.isArray(d.hits) ? d.hits : []);
    setMemNote(d.note || "");
  };

  const toggleHit = async (id: string) => {
    if (openHitId === id) {
      openSeqRef.current += 1;
      setOpenHitId(null);
      setOpenHitBody("");
      return;
    }
    const seq = ++openSeqRef.current;
    setOpenHitId(id);
    setOpenHitBody("Loading…");
    const r = await app.run({ type: "memory_open", id, before: 3, after: 3 });
    if (seq !== openSeqRef.current) return;
    if (!r.ok) {
      setOpenHitBody(r.error || "Could not open hit");
      return;
    }
    const d = (r.data || {}) as { content?: string };
    setOpenHitBody(String(d.content || ""));
  };

  const rebuildIndex = async () => {
    const r = await app.run({ type: "memory_rebuild", full: false });
    if (!r.ok) app.toast(r.error || "Memory rebuild failed", true);
    else app.toast("Memory index rebuilt");
  };

  const closePage = () => {
    if (phone) app.setOverlay({ atlas: false });
    else app.run({ type: "set_home", open: false });
  };

  const s = store.settings;
  const dialMem = String(s.dial_atlas_memory || "balanced");
  const dialSkills = String(s.dial_atlas_skills || "balanced");
  const dialMods = String(s.dial_mods || "balanced");
  const atlasLearns = !!s.atlas_learns;
  const modsEnabled = !!s.mods_enabled;
  const learningPaused = !!s.learning_paused;
  const modsPaused = !!s.mods_paused;

  const pauseLearning = async () => {
    const r = await app.run({ type: "set_learning_paused", paused: true });
    if (!r.ok) app.toast(r.error || "Could not pause learning", true);
    else app.toast("Atlas learning paused");
  };

  const pauseMods = async () => {
    const r = await app.run({ type: "set_mods_paused", paused: true });
    if (!r.ok) app.toast(r.error || "Could not pause mods", true);
    else app.toast("Lua mods paused");
  };

  const inboxWaiting = overview?.total_pending !== undefined ? Number(overview.total_pending) : proposals.length;
  const pendingRulesCount = Number(overview?.pending_rules ?? 0);
  const pendingModsCount = Number(overview?.pending_mods ?? 0);
  const sessionsReviewed24h = Number(overview?.review_budget?.sessions_24h ?? 0);

  return (
    <section class={"atlas-page" + (phone ? " phone" : "")} aria-label={name}>
      <header class="atlas-page-head">
        <span class="atlas-page-brand">
          <Icon name="file-agent" size={16} />
          <span class="pop-title">{name}</span>
        </span>
        <div class="segmented atlas-page-tabs" role="tablist">
          {(
            [
              ["chat", "Chat"],
              ["inbox", "Inbox"],
              ["policies", "Policies"],
              ["mods", "Mods"],
              ["memory", "Memory"],
              ["history", "History & Safety"],
            ] as const
          ).map(([id, label]) => (
            <button key={id} type="button" role="tab" aria-selected={tab === id ? "true" : "false"} class={tab === id ? "on" : ""} onClick={() => setTab(id)}>
              {id === "inbox" && inboxWaiting > 0 ? `${label} (${inboxWaiting})` : label}
            </button>
          ))}
        </div>
        <span class="spacer" />
        <IconButton small icon="close" label={`Close ${name}`} run={closePage} />
      </header>

      <div class="atlas-page-body">
        {tab === "chat" ? (
          <div class="atlas-chat-pane">
            {homeTab && !atlasNeedsStart(homeTab.status) ? (
              <TermPane tabId={homeTab.id} attachable focused keyboard={!phone} inDrawer />
            ) : (
              <div class="empty atlas-start">
                <Icon name="file-agent" size={28} />
                <p>{name} is not running yet.</p>
                <button
                  type="button"
                  class="btn primary"
                  disabled={starting}
                  onClick={() => {
                    setStarting(true);
                    app.run(ATLAS_START).finally(() => setStarting(false));
                  }}
                >
                  {starting ? `Starting ${name}…` : `Start ${name}`}
                </button>
              </div>
            )}
          </div>
        ) : null}

        {tab === "inbox" ? (
          <div class="atlas-panel-scroll">
            <div class="atlas-panel-bar">
              <h3>Inbox</h3>
              {inboxWaiting > 0 ? <span class="atlas-tag warn">{inboxWaiting} waiting</span> : null}
              <span class="spacer" />
              <button type="button" class="btn small" disabled={propLoading} onClick={() => void loadProposals()}>
                {propLoading ? "Loading…" : "Refresh"}
              </button>
            </div>
            <p class="muted small">Review and approve on your Mac.</p>
            {propMsg ? <p class="muted small">{propMsg}</p> : null}
            {proposals.length === 0 && !propLoading ? (
              <div class="atlas-card">
                {pendingRulesCount > 0 ? (
                  <>
                    <strong>
                      {pendingRulesCount} rule {pendingRulesCount === 1 ? "suggestion" : "suggestions"} waiting on your Mac
                    </strong>
                    <p class="muted small">Open Atlas → Inbox on your Mac to review pending project rule suggestions.</p>
                  </>
                ) : pendingModsCount > 0 ? (
                  <>
                    <strong>
                      {pendingModsCount} mod {pendingModsCount === 1 ? "approval" : "approvals"} waiting on your Mac
                    </strong>
                    <p class="muted small">Open Atlas → Inbox or Mods on your Mac to review pending Lua mod approvals.</p>
                  </>
                ) : !atlasLearns ? (
                  <>
                    <strong>Atlas learns is off</strong>
                    <p class="muted small">
                      When turned on at your Mac, Deckhand watches your pi, Claude Code, and Codex sessions locally and sends a redacted summary to your chosen review model after a session ends. Nothing changes without your approval at your Mac (unless you set a Safety Dial to Free), and every change has one-click Undo.
                    </p>
                  </>
                ) : (
                  <>
                    <strong>
                      {sessionsReviewed24h > 0
                        ? `Reviewed ${sessionsReviewed24h} ${sessionsReviewed24h === 1 ? "session" : "sessions"} today · nothing waiting`
                        : "Nothing waiting for review."}
                    </strong>
                    <p class="muted small">Suggestions for memory notes, skills, and pi safety checks will appear here for your approval.</p>
                  </>
                )}
              </div>
            ) : (
              <div class="atlas-list">
                {proposals.map((p) => {
                  const title = proposalTitle(p);
                  const rareBadge = proposalRareBadge(p);
                  const isSkillPatch = p.kind === "skill" && !!p.skill_op;
                  const seen = Number(p.seen_sessions ?? 1);
                  const whyLine = seen > 1 ? (p.why ? `${p.why} · came up in ${seen} sessions` : `Came up in ${seen} sessions`) : p.why || "";
                  const delivery = proposalDeliveryFallback(p);
                  const hasWarn = !!(p.conflict_note || p.similar_to || p.target_locked || p.skill_locked || p.stale || p.patch_error);
                  const open = expandedPropId === p.id;
                  const targetFile = p.target_file || (p.kind === "policy" ? "pi policy" : "");
                  const isLoaded = p.kind === "memory" && proposalIsLoaded(p);
                  const previewLines = isSkillPatch && Array.isArray(p.patch_diff) && p.patch_diff.length > 0
                    ? p.patch_diff
                    : (p.preview || "").split("\n").filter((ln) => ln.length > 0);
                  return (
                    <div key={p.id} class={"atlas-card" + (hasWarn ? " warn" : "")}>
                      <div class="atlas-card-row">
                        {p.is_pattern ? <span class="atlas-tag">Pattern</span> : null}
                        {rareBadge ? <span class={"atlas-tag" + (p.kind === "policy" ? " warn" : "")}>{rareBadge}</span> : null}
                        <strong class="atlas-card-title">{title}</strong>
                        <span class="spacer" />
                        {p.created_ts ? <span class="muted small">{relTs(p.created_ts)}</span> : null}
                      </div>
                      {whyLine ? <div class="small muted">{whyLine}</div> : null}
                      {delivery ? <div class="small">{delivery}</div> : null}
                      {isSkillPatch && p.skill_created_by === "user" ? (
                        <div class="small atlas-warn-line">You wrote this skill</div>
                      ) : null}
                      {isSkillPatch && p.stale && !p.skill_locked && !p.patch_error ? (
                        <div class="small atlas-warn-line">Skill updated since proposed — showing fresh diff against current body.</div>
                      ) : null}
                      {!open && p.conflict_note ? (
                        <div class="small atlas-warn-line">{warnLine(p.conflict_note)}</div>
                      ) : !open && p.similar_to ? (
                        <div class="small atlas-warn-line">{warnLine(p.similar_to)}</div>
                      ) : !open && isLoaded && p.supersedes_id && targetFile ? (
                        <div class="small muted">Replaces an existing note in {targetFile}</div>
                      ) : null}
                      <div class="atlas-card-row">
                        <span class="muted small">Review and approve on your Mac</span>
                        <span class="spacer" />
                        <button
                          type="button"
                          class="btn small"
                          aria-expanded={open ? "true" : "false"}
                          onClick={() => setExpandedPropId(open ? null : p.id)}
                        >
                          {open ? "Hide details" : "Details"}
                        </button>
                      </div>
                      {open ? (
                        <div class="atlas-prop-details">
                          {targetFile ? (
                            <div class="small muted">
                              {p.kind === "memory"
                                ? isLoaded && p.supersedes_id
                                  ? `Text replacing note in ${targetFile}:`
                                  : isLoaded
                                    ? `Text added to ${targetFile}:`
                                    : `Text added to ${targetFile} (only shown when relevant):`
                                : p.kind === "skill"
                                  ? isSkillPatch
                                    ? `Additive edit to ${targetFile}:`
                                    : `Draft skill added to ${targetFile}:`
                                  : "Safety check added for pi:"}
                            </div>
                          ) : null}
                          {p.capacity_note ? (
                            <div class={"small " + (p.capacity_note.includes("is full") ? "atlas-warn-line" : "muted")}>{p.capacity_note}</div>
                          ) : null}
                          {previewLines.length > 0 ? (
                            <pre class="atlas-diff-box">
                              {previewLines.map((ln, ix) => (
                                <div key={ix} class={ln.startsWith("+ ") ? "atlas-diff-add" : ln.startsWith("- ") ? "atlas-diff-del" : ""}>
                                  {ln}
                                </div>
                              ))}
                            </pre>
                          ) : null}
                          {p.kind === "policy" ? (
                            <div class="muted small">Past sessions: {p.check_summary || "Not enough recent sessions to check yet."}</div>
                          ) : null}
                          <div class="muted small">Starts with each agent's next session. Undo in History &amp; Safety.</div>
                          {p.kind === "memory" ? (
                            <div class="muted small">
                              When agents see it: {isLoaded ? "Every session" : "Only when relevant"} · Where: {scopeLabel(p.scope_projects, p.scope_harnesses, p.scope_models, false)}
                            </div>
                          ) : (
                            <div class="muted small">Where: {scopeLabel(p.scope_projects, p.scope_harnesses, p.scope_models, p.kind === "policy")}</div>
                          )}
                          {p.conflict_note ? (
                            <div class="small atlas-warn-line">{warnLine(p.conflict_note)}</div>
                          ) : null}
                          {p.similar_to ? (
                            <div class="small atlas-warn-line">{warnLine(p.similar_to)}</div>
                          ) : null}
                        </div>
                      ) : null}
                    </div>
                  );
                })}
              </div>
            )}
          </div>
        ) : null}

        {tab === "policies" ? (
          <div class="atlas-panel-scroll">
            <div class="atlas-panel-bar">
              <h3>Runtime Policies (pi only)</h3>
              <span class="spacer" />
              <button type="button" class="btn small" disabled={polLoading} onClick={() => void loadPolicies()}>
                {polLoading ? "Loading…" : "Refresh"}
              </button>
            </div>
            <p class="muted small">Runtime policies watch pi tabs for error or retry loops with no extra model calls. Turning policies on or off requires approval at your Mac.</p>
            {polMsg ? <p class="muted small">{polMsg}</p> : null}
            {policies.length === 0 && !polLoading ? (
              <p class="muted small">No pi runtime policies active yet.</p>
            ) : (
              <div class="atlas-list">
                {policies.map((p) => (
                  <div key={p.id} class="atlas-card">
                    <div class="atlas-card-row">
                      <span class="atlas-tag">Runtime policy (pi only)</span>
                      <strong class="atlas-card-title">{policyTitle(p.kind)}</strong>
                      <span class="atlas-tag">{p.enabled ? "On" : "Off"}</span>
                      <span class="spacer" />
                      <span class="muted small">
                        After {p.threshold}× · cap {p.max_triggers_per_session}/tab
                      </span>
                    </div>
                    <div class="muted small">Applies to: {scopeLabel(p.scope_projects, "pi", p.scope_models, true)}</div>
                    <div class="small">{policyWhatChanges(p.kind, p.threshold)}</div>
                  </div>
                ))}
              </div>
            )}
          </div>
        ) : null}

        {tab === "mods" ? (
          <div class="atlas-panel-scroll">
            <div class="atlas-panel-bar">
              <h3>Lua Mods</h3>
              <span class="spacer" />
              <button type="button" class="btn small" disabled={modsLoading} onClick={() => void loadMods()}>
                {modsLoading ? "Loading…" : "Refresh"}
              </button>
            </div>
            <p class="muted small">Approving & reloading mods requires approval at your Mac.</p>
            {modsMsg ? <p class="muted small">{modsMsg}</p> : null}
            {mods.length === 0 && !modsLoading ? (
              <p class="muted small">No Lua mods installed yet.</p>
            ) : (
              <div class="atlas-list">
                {mods.map((m) => (
                  <div key={m.id} class={"atlas-card" + (m.status === "disabled_blame" || m.status === "pending_approval" ? " warn" : "")}>
                    <div class="atlas-card-row">
                      <strong class="atlas-card-title">{m.name || m.id}</strong>
                      <span class="atlas-tag">{m.status}</span>
                      <span class="spacer" />
                      {m.status !== "disabled" && m.status !== "disabled_blame" ? (
                        <button type="button" class="btn small" onClick={() => void disableMod(m.id)}>Disable</button>
                      ) : null}
                      <button type="button" class="btn small" onClick={() => void revertMod(m.id)}>Revert</button>
                    </div>
                    <div class="muted small">
                      v{m.version || "0"} · {(m.pending_caps?.length ? m.pending_caps : m.caps || []).join(", ") || "none"} · {m.errors} errors
                    </div>
                    {m.last_error ? <div class="small">{m.last_error}</div> : null}
                  </div>
                ))}
              </div>
            )}
          </div>
        ) : null}

        {tab === "memory" ? (
          <div class="atlas-mem-pane">
            <div class="atlas-panel-scroll">
              <div class="atlas-card-row">
                <div class="segmented" role="tablist" aria-label="Memory view">
                  <button
                    type="button"
                    role="tab"
                    aria-selected={memMode === "browse" ? "true" : "false"}
                    class={memMode === "browse" ? "on" : ""}
                    onClick={() => setMemMode("browse")}
                  >
                    What Atlas knows
                  </button>
                  <button
                    type="button"
                    role="tab"
                    aria-selected={memMode === "search" ? "true" : "false"}
                    class={memMode === "search" ? "on" : ""}
                    onClick={() => setMemMode("search")}
                  >
                    Search
                  </button>
                </div>
                <span class="spacer" />
                {memMode === "browse" ? (
                  <>
                    <button
                      type="button"
                      class="btn small"
                      disabled={memBrowseLoading}
                      onClick={() => void loadMemoryBrowse(true)}
                    >
                      {memBrowseLoading ? "Refreshing…" : "Refresh"}
                    </button>
                    <span class="muted small">Manage on your Mac</span>
                  </>
                ) : null}
              </div>

              {memMode === "browse" ? (
                <>
                  <div class="atlas-mem-meters">
                    {(
                      [
                        ["User profile (USER.md)", memCaps.user_used, memCaps.user_cap || 1500],
                        ["Long-term memory (MEMORY.md)", memCaps.memory_used, memCaps.memory_cap || 4000],
                      ] as const
                    ).map(([label, used, cap]) => {
                      const pct = Math.min(100, Math.round((used / Math.max(1, cap)) * 100));
                      return (
                        <div key={label} class="atlas-card atlas-mem-meter">
                          <div class="atlas-card-row">
                            <span class="small">{label}</span>
                            <span class="spacer" />
                            <span class="muted small">
                              {used.toLocaleString()} / {cap.toLocaleString()}
                            </span>
                          </div>
                          <div class="atlas-mem-bar">
                            <div class="atlas-mem-bar-fill" style={{ width: `${pct}%` }} />
                          </div>
                        </div>
                      );
                    })}
                  </div>

                  <div class="atlas-card-row">
                    <div class="segmented" role="group" aria-label="Memory tier filter">
                      {(
                        [
                          ["", "All"],
                          ["loaded", "Every session"],
                          ["recall", "Only when relevant"],
                        ] as const
                      ).map(([t, lbl]) => (
                        <button
                          key={t || "all"}
                          type="button"
                          class={memTier === t ? "on" : ""}
                          onClick={() => {
                            setMemTier(t);
                            void loadMemoryBrowse(true, t);
                          }}
                        >
                          {lbl}
                        </button>
                      ))}
                    </div>
                    <span class="spacer" />
                    <span class="muted small">{memBrowseTotal.toLocaleString()} entries</span>
                  </div>

                  {memBrowseErr ? <p class="muted small">{memBrowseErr}</p> : null}

                  {(() => {
                    const loaded = memBrowseItems.filter((it) => it.tier === "loaded");
                    const recall = memBrowseItems.filter((it) => it.tier !== "loaded");
                    const wItems: WItem[] = [];
                    if (loaded.length > 0) {
                      wItems.push({
                        key: "hdr:loaded",
                        h: 32,
                        draw: () => <div class="atlas-mem-sec-hdr small">Every session ({loaded.length})</div>,
                      });
                      for (const it of loaded) {
                        const sel = it.id === memSelectedId;
                        wItems.push({
                          key: it.id,
                          h: 34,
                          draw: () => (
                            <button
                              type="button"
                              class={"atlas-mem-row" + (sel ? " on" : "")}
                              onClick={() => setMemSelectedId(it.id)}
                            >
                              <span class="atlas-tag">{it.kind || "fact"}</span>
                              {it.locked ? <span class="atlas-tag">locked</span> : null}
                              <span class="atlas-mem-row-text">{it.preview}</span>
                              <span class="muted small">{it.source}</span>
                            </button>
                          ),
                        });
                      }
                    }
                    if (recall.length > 0) {
                      wItems.push({
                        key: "hdr:recall",
                        h: 32,
                        draw: () => <div class="atlas-mem-sec-hdr small">Only when relevant ({recall.length})</div>,
                      });
                      for (const it of recall) {
                        const sel = it.id === memSelectedId;
                        wItems.push({
                          key: it.id,
                          h: 34,
                          draw: () => (
                            <button
                              type="button"
                              class={"atlas-mem-row" + (sel ? " on" : "")}
                              onClick={() => setMemSelectedId(it.id)}
                            >
                              <span class="atlas-tag">{it.kind || "fact"}</span>
                              {it.locked ? <span class="atlas-tag">locked</span> : null}
                              <span class="atlas-mem-row-text">{it.preview}</span>
                              <span class="muted small">{it.source}</span>
                            </button>
                          ),
                        });
                      }
                    }
                    if (memBrowseHasMore) {
                      wItems.push({
                        key: "act:more",
                        h: 36,
                        draw: () => (
                          <button
                            type="button"
                            class="btn small atlas-mem-more"
                            disabled={memBrowseLoading}
                            onClick={() => void loadMemoryBrowse(false)}
                          >
                            {memBrowseLoading ? "Loading…" : "Load more…"}
                          </button>
                        ),
                      });
                    }
                    return wItems.length === 0 && !memBrowseLoading ? (
                      <p class="muted small">No memory entries yet. Atlas will show what it remembers here.</p>
                    ) : (
                      <div class="atlas-card atlas-mem-list">
                        <Windowed items={wItems} />
                      </div>
                    );
                  })()}
                </>
              ) : (
                <>
                  <form class="atlas-search-form" onSubmit={(e) => void runSearch(e)}>
                    <input
                      type="search"
                      class="atlas-search-input"
                      placeholder="Search transcripts, memory, skills…"
                      value={query}
                      onInput={(e) => setQuery((e.target as HTMLInputElement).value)}
                    />
                    <button type="submit" class="btn primary small" disabled={memBusy}>
                      {memBusy ? "Searching…" : "Search"}
                    </button>
                    <button type="button" class="btn small" onClick={() => void rebuildIndex()}>
                      Rebuild Index
                    </button>
                  </form>
                  {memNote ? <p class="muted small">{memNote}</p> : null}
                  {!memSearched ? (
                    <p class="muted small">Search Atlas's local index across Claude Code, pi, and Codex transcripts, memory notes, and skills.</p>
                  ) : memHits.length === 0 && !memBusy ? (
                    <p class="muted small">No matching memory hits.</p>
                  ) : (
                    <div class="atlas-list">
                      {memHits.map((hit) => {
                        const open = openHitId === hit.id;
                        return (
                          <div key={hit.id} class={"atlas-card clickable" + (open ? " open" : "")} onClick={() => void toggleHit(hit.id)}>
                            <div class="atlas-card-row">
                              <span class="atlas-tag">{hit.harness || hit.kind}</span>
                              <span class="muted small">{hit.date}</span>
                              <span class="spacer" />
                              <span class="muted small">{open ? "▾" : "▸"}</span>
                            </div>
                            {hit.title ? <strong class="atlas-card-title">{hit.title}</strong> : null}
                            <div class="small">{hit.excerpt}</div>
                            {open ? <pre class="atlas-mem-body">{openHitBody}</pre> : null}
                          </div>
                        );
                      })}
                    </div>
                  )}
                </>
              )}
            </div>

            {memMode === "browse" ? (
              <div class="atlas-mem-detail-dock">
                {(() => {
                  const selected = memBrowseItems.find((it) => it.id === memSelectedId);
                  if (!selected) {
                    return (
                      <div class="atlas-card atlas-mem-detail">
                        <div class="muted small">Select a memory entry above to inspect it. Manage on your Mac.</div>
                      </div>
                    );
                  }
                  return (
                    <div class="atlas-card atlas-mem-detail">
                      <div class="atlas-card-row">
                        <span class="atlas-tag">{selected.kind || "fact"}</span>
                        <span class="atlas-tag">src:{selected.source || "agent"}</span>
                        {selected.project ? <span class="atlas-tag">{selected.project}</span> : null}
                        {selected.locked ? <span class="atlas-tag">locked</span> : null}
                        <span class="spacer" />
                        <span class="muted small">
                          {selected.file}:{selected.line} · v{selected.version} · {selected.line_chars} chars
                        </span>
                      </div>
                      <div class="small">{selected.text}</div>
                      <div class="muted small">Manage on your Mac (lock, move, forget, or edit in Deckhand).</div>
                    </div>
                  );
                })()}
              </div>
            ) : null}
          </div>
        ) : null}

        {tab === "history" ? (
          <div class="atlas-panel-scroll">
            <div class="atlas-card">
              <h3>Emergency Pauses</h3>
              <p class="muted small">You can pause Atlas learning or Lua mods immediately from a paired browser or phone. Resuming requires local approval at your Mac.</p>
              <div class="atlas-btn-row">
                <button type="button" class={"btn" + (learningPaused ? "" : " primary")} disabled={learningPaused} onClick={() => void pauseLearning()}>
                  {learningPaused ? "Learning Paused (resume on Mac)" : "Pause Learning"}
                </button>
                <button type="button" class={"btn" + (modsPaused ? "" : " primary")} disabled={modsPaused} onClick={() => void pauseMods()}>
                  {modsPaused ? "Mods Paused (resume on Mac)" : "Pause Mods"}
                </button>
              </div>
            </div>

            <div class="atlas-card">
              <h3>Safety Dials & Master Switches</h3>
              <p class="muted small">Local Mac only — view current settings here, change them in the Deckhand app on your Mac.</p>
              <div class="atlas-kv-list">
                <div class="atlas-kv">
                  <span>Atlas learns</span>
                  <span class="atlas-tag">{atlasLearns ? "ON" : "OFF"}</span>
                </div>
                <div class="atlas-kv">
                  <span>Mods enabled</span>
                  <span class="atlas-tag">{modsEnabled ? "ON" : "OFF"}</span>
                </div>
                <div class="atlas-kv">
                  <span>Atlas Memory dial</span>
                  <span class="atlas-tag">{dialMem}</span>
                </div>
                <div class="atlas-kv">
                  <span>Atlas Skills dial</span>
                  <span class="atlas-tag">{dialSkills}</span>
                </div>
                <div class="atlas-kv">
                  <span>Lua Mods dial</span>
                  <span class="atlas-tag">{dialMods}</span>
                </div>
              </div>
            </div>

            <div class="atlas-panel-bar">
              <h3>Dismissed Suggestions</h3>
            </div>
            {rejections.length === 0 ? (
              <p class="muted small">Nothing hidden. Suggestions cleared with "Don't ask again" appear here (restorable at your Mac).</p>
            ) : (
              <div class="atlas-list">
                {rejections.map((rej) => (
                  <div key={rej.id} class="atlas-card">
                    <div class="atlas-card-row">
                      <span class="atlas-tag">{rej.target_surface || "suggestion"}</span>
                      <strong class="atlas-card-title">{rej.summary || rej.signature}</strong>
                      <span class="spacer" />
                      {rej.created_ts ? <span class="muted small">{relTs(rej.created_ts)}</span> : null}
                    </div>
                    {rej.reason ? <div class="muted small">Reason: {rej.reason}</div> : null}
                    <div class="muted small">Restore in the Deckhand app on your Mac.</div>
                  </div>
                ))}
              </div>
            )}

            <div class="atlas-panel-bar">
              <h3>Change Log</h3>
              <span class="spacer" />
              <button type="button" class="btn small" onClick={() => void checkIntegrity()}>
                Check Integrity
              </button>
              <button type="button" class="btn small" disabled={ledgerLoading} onClick={() => void loadHistory()}>
                {ledgerLoading ? "Loading…" : "Refresh"}
              </button>
            </div>
            {ledgerMsg ? <p class="muted small">{ledgerMsg}</p> : null}
            {changes.length === 0 && !ledgerLoading ? (
              <p class="muted small">No recorded changes yet. Edits to memory, skills, policies, prompts, and mods will appear here with one-click Undo.</p>
            ) : (
              <div class="atlas-list">
                {changes.map((ch) => (
                  <div key={ch.change_id} class={"atlas-card" + (ch.action === "out_of_band" ? " warn" : "")}>
                    <div class="atlas-card-row">
                      <span class={"atlas-tag" + (ch.action === "out_of_band" ? " warn" : "")}>{ch.action === "out_of_band" ? "out of band" : ch.kind}</span>
                      <strong class="atlas-card-title">{ch.entry_id}</strong>
                      <span class="spacer" />
                      <span class="muted small">{relTs(ch.ts)}</span>
                      {ch.undoable ? (
                        <button type="button" class="btn primary small" disabled={undoBusy === ch.change_id} onClick={() => void runUndo(ch.change_id)}>
                          {undoBusy === ch.change_id ? "Undoing…" : "Undo"}
                        </button>
                      ) : null}
                    </div>
                    <div class="muted small">
                      #{ch.change_id} · {ch.action} · {ch.who}
                    </div>
                    {ch.why ? <div class="small">{ch.why}</div> : null}
                    {ch.diff_summary ? <div class="muted small">{ch.diff_summary}</div> : null}
                  </div>
                ))}
              </div>
            )}
          </div>
        ) : null}
      </div>
    </section>
  );
}
