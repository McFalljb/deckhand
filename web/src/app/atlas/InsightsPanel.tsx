// Atlas › Insights & Problems (the window's src/ui_atlas_insights.odin), as a browser may see it:
//   1. Cases (atlas_cases_list, muted ones in "Muted (N)"): atlas/CasesSection.tsx. A detector
//      Case's "Problem details" is its atlas_problems row (titles, operations and counts; a browser
//      never gets Occurrences). Investigate, Mute, Unmute and opening a Fix Session are at the Mac.
//   2. The curator inventory (atlas_overview curator_inventory): opening the tab only reads.
//   3. Rules Hygiene: tracked rules (rule_list), Run Drift Lint, Queue Pruning Proposals
//      (rule_prune: queues removals for approval at the Mac).
// Loads on opening the tab use link.run (an inline error, no toast); a button's command uses
// app.run, which toasts a failure itself.

import { useEffect, useState } from "preact/hooks";
import { useApp } from "../ctx.ts";
import type { AtlasWireCuratorInventory, AtlasWireDriftLint, AtlasWireRuleList, AtlasWireTrackedRule } from "../atlas_wire.gen.ts";
import { relTs } from "./shared.ts";
import { CasesSection } from "./CasesSection.tsx";
import { atlasOverview, useAtlasOverview } from "./overview.ts";

const PRUNE_DAYS = [30, 60, 90, 180] as const;

export function AtlasInsightsPanel() {
  const app = useApp();
  // the one shared overview read (overview.ts); its error is the pinned strip's when one shows
  const { ov, err, pinned } = useAtlasOverview(app);
  useEffect(() => {
    void atlasOverview(app).load();
  }, []);
  const ovErr = err && !pinned ? err : "";
  return (
    <div class="atlas-panel-scroll">
      <CasesSection />
      <CuratorInventoryCard inv={ov ? (ov.curator_inventory ?? NO_INVENTORY) : null} err={ovErr} />
      <RulesSection />
    </div>
  );
}

// The weekly curator sweep's live counts (atlas_overview curator_inventory; an older core: none yet).
const NO_INVENTORY: AtlasWireCuratorInventory = { skills: 0, agent_skills: 0, papercuts: 0, ts: 0 };
function CuratorInventoryCard({ inv, err }: { inv: AtlasWireCuratorInventory | null; err: string }) {
  return (
    <div class="atlas-card">
      <strong class="atlas-card-title">Curator Inventory</strong>
      {err ? <div class="small atlas-warn-line">{err}</div> : null}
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

function RulesSection() {
  const app = useApp();
  const [rules, setRules] = useState<AtlasWireTrackedRule[]>([]);
  const [loading, setLoading] = useState(false);
  const [err, setErr] = useState("");
  const [busy, setBusy] = useState<"" | "lint" | "prune">("");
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

  return (
    <div class="atlas-card">
      <div class="atlas-card-row">
        <strong class="atlas-card-title">Rules Hygiene</strong>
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
