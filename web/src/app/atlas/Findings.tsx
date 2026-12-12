// The phone can keep the Deck mounted under Atlas. Share the in-flight guard and invalidate
// both views on a decision, but keep each read scoped to its view and link generation.
import { useEffect, useRef, useState } from "preact/hooks";
import { useApp } from "../ctx.ts";
import type { AtlasWireCase, AtlasWireFinding, AtlasWireFindingsList } from "../atlas_wire.gen.ts";
import { EvidenceRefs } from "./InboxPanel.tsx";
import { findingDiff, findingLabels } from "./harness.ts";

const sessions = new WeakMap<object, { serial: number; pending: Set<string>; reload: Set<() => void> }>();
const groups = [["put_off", "Put off"], ["dismissed", "Dismissed"], ["done", "Done"]] as const;
const words = (s: string) => s.replaceAll("_", " ");

export function Findings({ deck = false, cases = [], refresh = 0 }: { deck?: boolean; cases?: AtlasWireCase[]; refresh?: number }) {
  const app = useApp();
  const { link } = app;
  const { serial, up } = link;
  if (sessions.get(link)?.serial !== serial) sessions.set(link, { serial, pending: new Set(), reload: new Set() });
  const session = sessions.get(link)!;
  const [read, setRead] = useState<{ data?: AtlasWireFindingsList; error?: string; serial: number; seq: number }>();
  const [open, setOpen] = useState<Record<string, boolean>>({});
  const seq = useRef(0);
  const [, redraw] = useState(0);
  useEffect(() => {
    if (!up) return;
    const load = async () => {
      const n = ++seq.current;
      setRead(undefined);
      const r = await link.run({ type: "loop_findings_list", include_closed: !deck });
      if (n !== seq.current || !link.up || link.serial !== serial) return;
      setRead({ serial, seq: n, data: r.data as AtlasWireFindingsList, error: r.ok ? "" : r.error || "Could not load findings" });
    };
    session.reload.add(load);
    void load();
    return () => {
      ++seq.current;
      session.reload.delete(load);
    };
  }, [session, up, deck, refresh]);

  if (!up || !read || read.serial !== serial) return null;
  if (read.error) return <p class="small atlas-warn-line atlas-wrap-text">{read.error}</p>;
  const rows = read.data?.findings;
  if (!Array.isArray(rows) || !rows.length) return null;
  const active = rows.filter((f) => f.group === "active");
  const decide = async (f: AtlasWireFinding, kind: string, reason?: string, note?: string) => {
    if (!link.up || link.serial !== serial || read.seq !== seq.current || session.pending.has(f.id) || !f.actions.includes(kind)) return;
    session.pending.add(f.id);
    redraw((n) => n + 1);
    const r = await link.run({ type: "loop_finding_decide", id: f.id, v: f.v, kind, ...(reason ? { reason, note } : {}) });
    session.pending.delete(f.id);
    if (!link.up || link.serial !== serial) return;
    if (!r.ok) app.toast(r.error === "changed since you looked" ? "This finding changed since you looked. Refreshing…" : r.error || "Decision failed", true);
    for (const load of session.reload) load();
  };
  const card = (f: AtlasWireFinding) => (
    <FindingCard key={`${serial}:${f.id}:${f.v}`} f={f} deck={deck} linked={cases.find((c) => c.case_id === f.case_id)}
      reasons={read.data?.reasons ?? []} busy={session.pending.has(f.id)} decide={decide} />
  );
  if (deck) {
    const first = active.find((f) => f.actions.length > 0) ?? active[0];
    return first ? <section class="deck-group"><h3 class="deck-title">Atlas finding</h3>{card(first)}</section> : null;
  }
  return (
    <section class="atlas-list">
      <strong>Findings</strong>
      {active.map(card)}
      {groups.map(([group, title]) => {
        const subset = rows.filter((f) => f.group === group);
        return subset.length ? (
          <div key={group} class="atlas-list">
            <div><button type="button" class="btn small" aria-expanded={!!open[group]}
              onClick={() => setOpen({ ...open, [group]: !open[group] })}>{title} ({subset.length})</button></div>
            {open[group] ? subset.map(card) : null}
          </div>
        ) : null;
      })}
    </section>
  );
}

function FindingCard({ f, linked, deck, reasons, busy, decide }: {
  f: AtlasWireFinding;
  linked?: AtlasWireCase;
  deck: boolean;
  reasons: string[];
  busy: boolean;
  decide: (f: AtlasWireFinding, kind: string, reason?: string, note?: string) => void;
}) {
  const [expanded, setExpanded] = useState(false);
  const [choosing, setChoosing] = useState(false);
  const [note, setNote] = useState("");
  const t = f.target;
  return (
    <article class={"finding " + (deck ? "card" : "atlas-card")} data-finding={f.id}>
      <div class="atlas-card-row"><strong>{f.title}</strong><span class="atlas-tag">{words(f.status)}</span></div>
      <div class="small muted">{f.case_id || f.seed}{linked ? ` · ${linked.title}` : ""}</div>
      {f.decision?.reason ? <div class="small">{words(f.decision.reason)} {f.decision.note}</div> : null}
      {expanded ? (
        <div class="atlas-prop-details small">
          {f.cause ? <div>Evidence: {f.cause}</div> : null}
          {linked?.evidence_refs?.length ? <EvidenceRefs refs={linked.evidence_refs} /> : null}
          <div>Target: {t.key} · Harness: {t.filters.harness || "all"} · Role: {t.filters.role || "all"} · Tools: {t.tools.join(", ") || "all"}</div>
          {f.repo ? <div>Repo: {f.repo}</div> : null}
          {f.change ? <div>Proposed change: {f.change}</div> : null}
          {f.attempts.map((a) => {
            const p = a.pr;
            const diff = findingDiff(p);
            return (
              <div class="atlas-subrow" key={a.n}>
                <div>{a.revert ? "Revert" : "Attempt"} {a.n} · {a.end || "in progress"}</div>
                {p.number ? <div>PR #{p.number} · {p.size_known ? `+${p.additions} −${p.deletions}` : "size unknown"} · CI: {p.ci || "unknown"} · Review: {p.review || "unknown"}{" "}
                  {diff ? <a href={diff} rel="noopener noreferrer" target="_blank">View diff</a> : null}</div> : null}
                {a.live.at ? <div>Live {new Date(a.live.at * 1000).toLocaleDateString()} · {a.live.how}</div> : null}
                {a.outcome.verdicts.map((v) => <div key={v.at}>{words(v.verdict)} · {a.outcome.pre.hits}/{a.outcome.pre.opportunities} → {v.post.hits}/{v.post.opportunities} · {v.why}</div>)}
              </div>
            );
          })}
          {f.merge_ready_reason ? <div class="atlas-warn-line">Merge blocked: {f.merge_ready_reason}</div> : null}
        </div>
      ) : null}
      <div class="atlas-btn-row">
        <button type="button" class="btn small" aria-expanded={expanded} onClick={() => setExpanded(!expanded)}>{expanded ? "Hide details" : "Details"}</button>
        {f.actions.map((kind) => {
          const label = findingLabels.get(kind);
          if (!label || (kind === "not_this" && !reasons.length)) return null;
          return <button key={kind} type="button" class="btn small" disabled={busy}
            onClick={() => kind === "not_this" ? setChoosing(!choosing) : decide(f, kind)}>{kind === "not_this" && choosing ? "Cancel" : label}</button>;
        })}
      </div>
      {choosing ? (
        <div class="atlas-prop-details small">
          <input class="field" aria-label="Optional note" placeholder="Optional note" value={note} onInput={(e) => setNote(e.currentTarget.value)} />
          Choose a reason to dismiss:
          <div class="atlas-btn-row">
            {reasons.map((reason) => <button key={reason} type="button" class="btn small" disabled={busy} onClick={() => decide(f, "not_this", reason, note)}>{words(reason)}</button>)}
          </div>
        </div>
      ) : null}
    </article>
  );
}
