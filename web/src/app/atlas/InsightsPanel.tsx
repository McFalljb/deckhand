// Atlas › Insights & Problems (the window's src/ui_atlas_insights.odin), as a browser may see it:
//   1. Cases (atlas_cases_list, muted ones in "Muted (N)"): atlas/CasesSection.tsx. A detector
//      Case's "Problem details" is its atlas_problems row (titles, operations and counts; a browser
//      never gets Occurrences). Investigate, Mute, Unmute and opening a Fix Session are at the Mac.
//   2. Model & Role Routing Telemetry, with the curator inventory beside it: opening the tab only
//      reads (atlas_overview's cached routing summary and curator_inventory); the full table comes
//      with Run Curator Report, which records a curator run, so it never runs on its own here.
//   3. Rules Hygiene & Weekly Curator: tracked rules (rule_list), Run Drift Lint, Queue Pruning
//      Proposals (rule_prune: queues removals for approval at the Mac), Run Curator Report.
// Loads on opening the tab use link.run (an inline error, no toast); a button's command uses
// app.run, which toasts a failure itself.

import { useEffect, useState } from "preact/hooks";
import { useApp } from "../ctx.ts";
import type {
  AtlasWireCuratorInventory,
  AtlasWireCuratorReport,
  AtlasWireDriftLint,
  AtlasWireOverview,
  AtlasWireRouting,
  AtlasWireRuleList,
  AtlasWireTrackedRule,
} from "../atlas_wire.gen.ts";
import { baseName, fmtMs, relTs } from "./shared.ts";
import { CasesSection } from "./CasesSection.tsx";

const PRUNE_DAYS = [30, 60, 90, 180] as const;

function fmtTokens(n: number): string {
  if (n >= 1_000_000) return `${(n / 1_000_000).toFixed(1)}M`;
  if (n >= 1000) return `${(n / 1000).toFixed(1)}k`;
  return String(Math.round(n));
}

const pct = (x: number) => `${Math.round(x * 100)}%`;

export function AtlasInsightsPanel() {
  const app = useApp();
  const [rt, setRt] = useState<AtlasWireRouting | null>(null);
  const [ov, setOv] = useState<AtlasWireOverview | null>(null);
  const [ovErr, setOvErr] = useState("");
  useEffect(() => {
    void app.link.run({ type: "atlas_overview" }).then((r) => {
      if (r.ok) setOv((r.data || null) as AtlasWireOverview | null);
      else setOvErr(r.error || "Could not load the routing summary");
    });
  }, []);
  return (
    <div class="atlas-panel-scroll">
      <CasesSection />
      <div class="atlas-insights-pair">
        <RoutingSection rt={rt} ov={ov} err={ovErr} />
        <CuratorInventoryCard inv={ov ? (ov.curator_inventory ?? NO_INVENTORY) : null} />
      </div>
      <RulesSection onReport={setRt} />
    </div>
  );
}

// The weekly curator sweep's live counts (atlas_overview curator_inventory; an older core: none yet).
const NO_INVENTORY: AtlasWireCuratorInventory = { skills: 0, agent_skills: 0, papercuts: 0, ts: 0 };
function CuratorInventoryCard({ inv }: { inv: AtlasWireCuratorInventory | null }) {
  return (
    <div class="atlas-card">
      <strong class="atlas-card-title">Curator Inventory</strong>
      {!inv ? null : !inv.ts ? (
        <p class="muted small">Not counted yet: the weekly curator sweep has not run.</p>
      ) : (
        <>
          <div class="atlas-kv-list">
            <div class="atlas-kv">
              <span>Skills</span>
              <span>{inv.skills}</span>
            </div>
            <div class="atlas-kv">
              <span>Made by agents</span>
              <span>{inv.agent_skills}</span>
            </div>
            <div class="atlas-kv">
              <span>Papercuts</span>
              <span>{inv.papercuts}</span>
            </div>
          </div>
          <p class="muted small">Counted {relTs(inv.ts)} by the weekly sweep.</p>
        </>
      )}
    </div>
  );
}

// What Queue Pruning Proposals' reply says (instruction_rules.odin rule_prune): proposals it
// queued, or candidates with none new to queue (already proposed, or nothing to remove).
export function pruneMessage(d: { proposals_created?: number; candidates?: unknown[] }): string {
  const made = Number(d.proposals_created ?? 0);
  const cands = Array.isArray(d.candidates) ? d.candidates.length : 0;
  if (made > 0) return `Queued ${made} rule removal proposal${made === 1 ? "" : "s"} for approval`;
  if (cands > 0) return `${cands} pruning candidate${cands === 1 ? "" : "s"}; none new to queue`;
  return "No pruning candidates";
}

// Routing. Opening the tab reads atlas_overview's summary only (routing_query_insights over
// recent sessions, cached per day; project/harness/model recommendations, not subagent roles);
// the table, roles included, is the last Run Curator Report's (rt).
function RoutingSection({ rt, ov, err }: { rt: AtlasWireRouting | null; ov: AtlasWireOverview | null; err: string }) {
  const recs = rt?.recommendations ?? [];
  const roleRecs = rt?.role_recommendations ?? [];
  const cells = rt?.role_cells ?? [];
  return (
    <div class="atlas-card">
      <div class="atlas-card-row">
        <strong class="atlas-card-title">Model &amp; Role Routing Telemetry</strong>
        {rt && rt.window_days > 0 ? <span class="atlas-tag">{rt.window_days}d · {rt.qualifying_cells} cells</span> : null}
      </div>
      {err ? <div class="small atlas-warn-line">{err}</div> : null}
      {!rt ? (
        <>
          {ov ? (
            <p class="small">
              {ov.routing_recommendations_count > 0
                ? `${ov.routing_recommendations_count} routing recommendation${ov.routing_recommendations_count === 1 ? "" : "s"} from recent sessions${ov.routing_top_recommendation ? `: ${ov.routing_top_recommendation}` : ""}`
                : "No project, harness or model routing recommendations from recent sessions."}
            </p>
          ) : null}
          <p class="muted small">Run Curator Report (below) for the full table, including subagent roles.</p>
        </>
      ) : !recs.length && !roleRecs.length && !cells.length ? (
        <p class="muted small">
          Not enough session data yet (need at least {rt.min_sessions || 5} sessions per model/role in the last {rt.window_days || 30} days) to generate routing recommendations.
        </p>
      ) : (
        <>
          {recs.length ? <div class="muted small atlas-subhead">Per-Project Harness &amp; Model Recommendations</div> : null}
          {recs.map((rec, i) => (
            <div key={`r${i}`} class="atlas-subrow">
              <div class="atlas-card-row">
                <span class="atlas-tag">{rec.project ? baseName(rec.project) : "project"}</span>
                <span class="spacer" />
                <span class="muted small">spread {pct(rec.spread)} · z={rec.z_score.toFixed(2)}</span>
              </div>
              <div class="small">Best: {rec.best_harness} / {rec.best_model} ({rec.best_sessions} sess · {pct(rec.best_bad_rate)} bad)</div>
              <div class="muted small">Worst: {rec.worst_harness} / {rec.worst_model} ({rec.worst_sessions} sess · {pct(rec.worst_bad_rate)} bad)</div>
              {rec.summary ? <div class="muted small">{rec.summary}</div> : null}
            </div>
          ))}
          {roleRecs.length ? <div class="muted small atlas-subhead">Subagent Role Recommendations</div> : null}
          {roleRecs.map((rr, i) => (
            <div key={`rr${i}`} class="atlas-subrow">
              <div class="atlas-card-row">
                <span class="atlas-tag">{rr.agent_role}</span>
                <span class="spacer" />
                <span class="muted small">spread {pct(rr.spread)} · z={rr.z_score.toFixed(2)}</span>
              </div>
              <div class="small">Best: {rr.best_provider} / {rr.best_model} ({rr.best_runs} runs · {pct(rr.best_error_rate)} err · ${rr.best_avg_cost.toFixed(2)} avg)</div>
              <div class="muted small">Worst: {rr.worst_provider} / {rr.worst_model} ({rr.worst_runs} runs · {pct(rr.worst_error_rate)} err · ${rr.worst_avg_cost.toFixed(2)} avg)</div>
              {rr.summary ? <div class="muted small">{rr.summary}</div> : null}
            </div>
          ))}
          {cells.length ? <div class="muted small atlas-subhead">Subagent Role Performance</div> : null}
          {cells.map((c, i) => (
            <div key={`c${i}`} class="atlas-subrow">
              <div class="atlas-card-row">
                <span class="atlas-tag">{c.agent_role}</span>
                <strong class="small">{c.provider ? `${c.provider} / ${c.model}` : c.model}</strong>
                <span class="spacer" />
                <span class="muted small">{c.runs} runs</span>
              </div>
              <div class="muted small">
                Success {pct(c.success_rate)} · Error {pct(c.error_rate)} · Avg {fmtTokens(c.avg_tokens)} tok · ${c.avg_cost_usd.toFixed(3)} · {fmtMs(c.avg_duration_ms)}
              </div>
            </div>
          ))}
        </>
      )}
    </div>
  );
}

function RulesSection({ onReport }: { onReport: (rt: AtlasWireRouting | null) => void }) {
  const app = useApp();
  const [rules, setRules] = useState<AtlasWireTrackedRule[]>([]);
  const [loading, setLoading] = useState(false);
  const [err, setErr] = useState("");
  const [busy, setBusy] = useState<"" | "lint" | "prune" | "curator">("");
  const [pruneDays, setPruneDays] = useState<number>(90);
  const [summary, setSummary] = useState("");

  const load = async () => {
    setLoading(true);
    const r = await app.link.run({ type: "rule_list" });
    setLoading(false);
    if (!r.ok) {
      setErr(r.error || "Could not load tracked rules");
      return;
    }
    setErr("");
    const d = (r.data || {}) as AtlasWireRuleList;
    setRules(Array.isArray(d.rules) ? d.rules : []);
  };
  useEffect(() => {
    void load();
  }, []);

  // Each reports what the core answered, and only then.
  const lint = async () => {
    setBusy("lint");
    const r = await app.run({ type: "rule_drift_lint" });
    setBusy("");
    if (!r.ok) return setSummary(""); // app.run toasted it; the last run's result is not this one's
    const d = (r.data || {}) as AtlasWireDriftLint;
    const msg = d.warning_count === 0 ? `Drift lint clean (${d.files_scanned} files scanned)` : `Drift lint: ${d.warning_count} warning(s) across ${d.files_scanned} files`;
    setSummary(msg);
    app.toast(msg, d.warning_count > 0);
  };
  const prune = async () => {
    setBusy("prune");
    const r = await app.run({ type: "rule_prune", min_age_days: pruneDays });
    setBusy("");
    if (!r.ok) return setSummary("");
    const msg = pruneMessage((r.data || {}) as { proposals_created?: number; candidates?: unknown[] });
    setSummary(msg);
    app.toast(msg);
    await load();
  };
  const curator = async () => {
    setBusy("curator");
    const r = await app.run({ type: "curator_report", apply_archival: false });
    setBusy("");
    if (!r.ok) return;
    const d = (r.data || {}) as AtlasWireCuratorReport;
    onReport(d.routing ?? null);
    app.toast(d.skills_summary ? `Curator report ready (${d.skills_summary.stale_candidates} stale skill candidate(s))` : "Curator report generated");
  };

  return (
    <div class="atlas-card">
      <div class="atlas-card-row">
        <strong class="atlas-card-title">Rules Hygiene &amp; Weekly Curator</strong>
        {rules.length > 0 ? <span class="atlas-tag">{rules.length} rules</span> : null}
        {loading ? <span class="muted small">Loading…</span> : null}
      </div>
      <div class="atlas-btn-row">
        <button type="button" class="btn small" disabled={!!busy} onClick={() => void lint()}>
          {busy === "lint" ? "Linting…" : "Run Drift Lint"}
        </button>
        <button type="button" class="btn small" disabled={!!busy} onClick={() => void prune()}>
          {busy === "prune" ? "Queuing…" : `Queue Pruning Proposals (${pruneDays}d)`}
        </button>
        <button type="button" class="btn small" disabled={!!busy} onClick={() => void curator()}>
          {busy === "curator" ? "Running…" : "Run Curator Report"}
        </button>
      </div>
      <div class="atlas-card-row">
        <span class="muted small">Prune min age:</span>
        <div class="segmented" role="group" aria-label="Prune min age">
          {PRUNE_DAYS.map((d) => (
            <button key={d} type="button" aria-pressed={pruneDays === d ? "true" : "false"} class={pruneDays === d ? "on" : ""} onClick={() => setPruneDays(d)}>
              {d}d
            </button>
          ))}
        </div>
      </div>
      {summary ? <div class="small">{summary}</div> : null}
      {err ? <div class="small atlas-warn-line">{err}</div> : null}
      {rules.length === 0 && !loading && !err ? (
        <p class="muted small">No tracked Atlas instruction rules yet.</p>
      ) : (
        rules.map((tr) => {
          const cap = tr.target_kind === "project" ? 200 : 150;
          const lines = Array.isArray(tr.lines) ? tr.lines : [];
          return (
            <div key={tr.rule_id} class="atlas-subrow">
              <div class="atlas-card-row">
                <span class="atlas-tag">{tr.target_kind || "global"}</span>
                <strong class="small atlas-wrap-text">{tr.rel_key || tr.target_file}</strong>
                <span class="atlas-tag">{tr.status || "active"}</span>
                <span class="spacer" />
                <span class="muted small">
                  {lines.length} / {cap} lines
                </span>
              </div>
              {lines.length ? <div class="muted small atlas-wrap-text">{lines.join(" ")}</div> : null}
            </div>
          );
        })
      )}
    </div>
  );
}
