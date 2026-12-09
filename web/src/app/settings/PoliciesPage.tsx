// Settings › Policies & Guardrails in a browser (the window's src/ui_settings_policies_mods.odin),
// read-only, as a master-detail (MasterDetail.tsx): policy_list is a browser's to read; policy_set
// (create, edit, enable, disable) is this Mac's user's only. Policies watch pi, Claude and Codex tabs.

import { useEffect, useRef, useState } from "preact/hooks";
import { useApp } from "../ctx.ts";
import { type PolicyItem, type PolicyListData, policyTitle, policyWhatChanges } from "../atlas/shared.ts";
import { RefreshBar } from "./RefreshBar.tsx";
import { dayLabel, Facts, MacActions, MasterDetail, mdCurrent, ScrollText, type MdDetail, type MdRow } from "./MasterDetail.tsx";

const stateBadge = (p: PolicyItem) => (p.enabled ? (p.shadow_active ? { text: "Shadow", warn: true } : "On") : "Off");
const csv = (s: string, none: string) => (s || "").trim() || none;

function policyDetail(p: PolicyItem): MdDetail {
  return {
    title: p.id,
    badges: [p.enabled ? "Enabled" : "Disabled", p.shadow_active ? { text: "Shadow mode", warn: true } : ""],
    actions: <MacActions labels={["Edit", p.enabled ? "Disable" : "Enable"]} />,
    body: (
      <>
        <p class="small">
          <strong>{policyTitle(p.kind)}</strong>
        </p>
        <p class="small">{policyWhatChanges(p.kind, p.threshold)}</p>
        {p.why ? <p class="muted small">Why: {p.why}</p> : null}
        <Facts
          rows={[
            ["Kind", p.kind],
            ["Rule", p.rule ?? ""],
            ["Threshold", String(p.threshold)],
            ["Max/session", String(p.max_triggers_per_session)],
            ["Harnesses", csv(p.scope_harnesses, "All")],
            ["Projects", csv(p.scope_projects, "All")],
            ["Models", csv(p.scope_models, "All")],
            ["Shadow mode", p.shadow_mode ? (p.shadow_until_ts ? `Until ${dayLabel(p.shadow_until_ts)}` : "On") : "Off"],
            ["Shadow hits (7d)", p.shadow_mode || p.shadow_hits_7d ? String(p.shadow_hits_7d) : ""],
            ["Created by", p.created_by],
            ["Created", dayLabel(p.created_ts)],
            ["Updated", dayLabel(p.updated_ts)],
          ]}
        />
        {p.shadow_summary ? <p class="muted small">{p.shadow_summary}</p> : null}
        {p.nudge_text ? <ScrollText label="Nudge text" text={p.nudge_text} /> : null}
      </>
    ),
  };
}

export function PoliciesPage() {
  const app = useApp();
  const [policies, setPolicies] = useState<PolicyItem[]>([]);
  const [chosen, setChosen] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);
  const [polMsg, setPolMsg] = useState("");
  const seq = useRef(0);
  const load = async () => {
    const n = ++seq.current;
    setLoading(true);
    const r = await app.link.run({ type: "policy_list" });
    if (n !== seq.current) return;
    setLoading(false);
    if (!r.ok) return setPolMsg(r.error || "Could not load runtime policies");
    const data = (r.data || {}) as PolicyListData;
    setPolicies(Array.isArray(data.policies) ? data.policies : []);
    setPolMsg("");
  };
  useEffect(() => {
    void load();
  }, []);
  const rows: MdRow[] = policies.map((p) => ({ id: p.id, title: p.id, badges: [stateBadge(p)], sub: p.rule ? `${p.kind} · ${p.rule}` : p.kind }));
  const current = mdCurrent(rows, chosen, app.phone);
  const sel = policies.find((p) => p.id === current);
  return (
    <div class="set-md-page set-readonly">
      <RefreshBar loading={loading} err={polMsg} load={load} />
      <div class="atlas-panel-bar">
        <h3>Runtime Policies &amp; Guardrails</h3>
      </div>
      <p class="muted small">Runtime policies watch pi, Claude Code and Codex tabs for error or retry loops, with no extra model calls. Creating, editing and turning policies on or off are at your Mac.</p>
      <MasterDetail
        name="Policies"
        head={<div class="md-group">POLICIES ({policies.length})</div>}
        rows={rows}
        current={current}
        onSelect={setChosen}
        detail={sel ? policyDetail(sel) : null}
        empty={loading ? "Loading…" : "No runtime policies yet. Create one at your Mac."}
        placeholder="Select a policy to see its details."
      />
    </div>
  );
}
