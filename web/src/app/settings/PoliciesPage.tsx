// Settings › Policies & Guardrails in a browser (the window's src/ui_settings_policies_mods.odin),
// read-only: policy_list is a browser's to read; policy_set (create, edit, enable, disable) is this
// Mac's user's only.

import { useEffect, useRef, useState } from "preact/hooks";
import { useApp } from "../ctx.ts";
import { type PolicyItem, type PolicyListData, scopeLabel, policyTitle, policyWhatChanges } from "../atlas/shared.ts";
import { RefreshBar } from "./RefreshBar.tsx";

export function PoliciesPage() {
  const app = useApp();
  const [policies, setPolicies] = useState<PolicyItem[]>([]);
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
  return (
    <div class="atlas-panel-scroll set-readonly">
      <RefreshBar loading={loading} err="" load={load} />
      <div class="atlas-panel-bar">
        <h3>Runtime Policies &amp; Guardrails (pi only)</h3>
      </div>
      <p class="muted small">Runtime policies watch pi tabs for error or retry loops with no extra model calls. Turning policies on or off requires approval at your Mac.</p>
      {polMsg ? <p class="muted small">{polMsg}</p> : null}
      {policies.length === 0 && !loading ? (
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
  );
}
