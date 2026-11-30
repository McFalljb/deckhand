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
  skill_name?: string;
  skill_description?: string;
  policy_kind?: string;
  policy_threshold?: number;
  check_summary?: string;
  created_ts?: number;
}

interface ProposalListData {
  proposals?: ProposalItem[];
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

function proposalTypeLabel(kind: string): string {
  if (kind === "policy") return "Runtime policy (pi only)";
  if (kind === "skill") return "Skill";
  return "Memory note";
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

  // Memory search state
  const [query, setQuery] = useState("");
  const [memHits, setMemHits] = useState<MemoryHit[]>([]);
  const [memNote, setMemNote] = useState("");
  const [memSearched, setMemSearched] = useState(false);
  const [memBusy, setMemBusy] = useState(false);
  const [openHitId, setOpenHitId] = useState<string | null>(null);
  const [openHitBody, setOpenHitBody] = useState("");
  const searchSeqRef = useRef(0);
  const openSeqRef = useRef(0);

  const name = agentName(app);
  const home = store.session(store.homeSession);
  const homeTab = home ? store.tabs(home.id)[0] : undefined;

  const loadProposals = async () => {
    setPropLoading(true);
    const r = await app.run({ type: "proposal_list" });
    setPropLoading(false);
    if (!r.ok) {
      setPropMsg(r.error || "Could not load Inbox suggestions");
      return;
    }
    const data = (r.data || {}) as ProposalListData;
    setProposals(Array.isArray(data.proposals) ? data.proposals : []);
    setPropMsg("");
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
    if (tab === "inbox") void loadProposals();
    if (tab === "policies") void loadPolicies();
    if (tab === "history") void loadHistory();
    if (tab === "mods") void loadMods();
  }, [tab]);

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
              {label}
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
              <span class="spacer" />
              <button type="button" class="btn small" disabled={propLoading} onClick={() => void loadProposals()}>
                {propLoading ? "Loading…" : "Refresh"}
              </button>
            </div>
            <p class="muted small">Turning on, changing scope, or dismissing suggestions requires approval at your Mac.</p>
            {propMsg ? <p class="muted small">{propMsg}</p> : null}
            {proposals.length === 0 && !propLoading ? (
              <div class="atlas-card">
                {!atlasLearns ? (
                  <>
                    <strong>Atlas learns is off</strong>
                    <p class="muted small">
                      When turned on at your Mac, Deckhand watches your pi, Claude Code, and Codex sessions locally and sends a redacted summary to your chosen review model after a session ends. Nothing changes without your approval at your Mac (unless you set a Safety Dial to Free), and every change has one-click Undo.
                    </p>
                  </>
                ) : (
                  <>
                    <strong>Nothing waiting.</strong>
                    <p class="muted small">Suggestions for memory notes, skills, and pi runtime policies will appear here for your approval.</p>
                  </>
                )}
              </div>
            ) : (
              <div class="atlas-list">
                {proposals.map((p) => {
                  const title = p.kind === "policy" ? p.summary || policyTitle(p.policy_kind) : p.kind === "skill" ? p.skill_name || p.summary || p.id : p.summary || p.mem_text || p.id;
                  const what =
                    p.kind === "policy"
                      ? policyWhatChanges(p.policy_kind, p.policy_threshold || 3)
                      : p.kind === "skill"
                        ? p.skill_description || p.summary || ""
                        : p.mem_text || p.summary || "";
                  return (
                    <div key={p.id} class="atlas-card warn">
                      <div class="atlas-card-row">
                        <span class="atlas-tag">{proposalTypeLabel(p.kind)}</span>
                        <strong class="atlas-card-title">{title}</strong>
                        <span class="spacer" />
                        {p.created_ts ? <span class="muted small">{relTs(p.created_ts)}</span> : null}
                      </div>
                      <div class="small muted">Applies to: {scopeLabel(p.scope_projects, p.scope_harnesses, p.scope_models, p.kind === "policy")}</div>
                      {p.why ? <div class="small">Why: {p.why}</div> : null}
                      {what ? <div class="small">What changes: {what}</div> : null}
                      {p.kind === "policy" ? (
                        <div class="muted small">Check against past sessions: {p.check_summary || "Not enough recent sessions to check yet."}</div>
                      ) : null}
                      <div class="muted small">Approve or dismiss in the Deckhand app on your Mac.</div>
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
          <div class="atlas-panel-scroll">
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
              <p class="muted small">Nothing dismissed. Patterns hidden with "Don't suggest this again" appear here (restorable at your Mac).</p>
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
