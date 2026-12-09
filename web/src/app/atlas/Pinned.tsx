// Pinned above Atlas's tabs (desktop and tablet: over the Atlas session's panes, App.tsx; a phone:
// the Atlas drawer, AtlasPage.tsx), on every tab: the Harness Health banner, only while Atlas's
// background model is paused, and the Receipts strip, only when a fix was verified. Both come from
// atlas_overview, read on opening (link.run: an inline error, no toast). Switch Model and Retry are
// this Mac's user's only: the banner says so and has no buttons.

import { useEffect, useState } from "preact/hooks";
import { useApp } from "../ctx.ts";
import { agentName } from "../Bars.tsx";
import type { AtlasWireOverview } from "../atlas_wire.gen.ts";
import { relTs } from "./shared.ts";
import { MAC_HEALTH, healthHeadline, healthPaused, receiptLine } from "./harness.ts";

const RECEIPTS_SHOWN = 3;

export function AtlasPinned() {
  const app = useApp();
  const [ov, setOv] = useState<AtlasWireOverview | null>(null);
  const [err, setErr] = useState("");
  useEffect(() => {
    let live = true;
    void app.link.run({ type: "atlas_overview" }).then((r) => {
      if (!live) return;
      if (r.ok) {
        setOv((r.data || null) as AtlasWireOverview | null);
        setErr("");
      } else {
        setOv(null); // never an old banner under a failed read
        setErr(r.error || "Could not load Atlas's status");
      }
    });
    return () => {
      live = false;
    };
  }, []);

  const paused = healthPaused(ov);
  const items = Array.isArray(ov?.receipts?.items) ? ov!.receipts.items : [];
  if (!paused && !items.length && !err) return null;
  const name = agentName(app);
  const h = ov?.harness_health;
  const since = Number(h?.since_ts || 0);
  const ago = since ? relTs(since) : "";
  const verified = Number(ov?.receipts?.verified_count || 0) || items.length;
  const days = Number(ov?.receipts?.window_days || 0);
  return (
    <div class="atlas-pinned">
      {err ? <div class="small atlas-warn-line atlas-wrap-text">{name}'s status: {err}</div> : null}
      {paused && ov ? (
        <div class="atlas-health" role="status">
          <div class="atlas-health-head atlas-wrap-text">
            <span aria-hidden="true">⚠</span> <strong>{name} paused</strong> · {healthHeadline(h, ov.auth_paused_model)}
          </div>
          {h?.reason || ago ? (
            <div class="small atlas-wrap-text">
              {[h?.reason, ago ? (ago === "now" ? "paused just now" : `paused ${ago}`) : ""].filter(Boolean).join(" · ")}
            </div>
          ) : null}
          <div class="small atlas-mac-note">{MAC_HEALTH}</div>
        </div>
      ) : null}
      {items.length ? (
        <div class="atlas-receipts" aria-label="Receipts">
          <span class="atlas-receipts-head">
            <span aria-hidden="true">✓</span> Receipts{days ? ` (last ${days}d)` : ""}: {verified} {verified === 1 ? "fix" : "fixes"} verified
          </span>
          {items.slice(0, RECEIPTS_SHOWN).map((r) => (
            <span key={r.case_id} class="atlas-receipt atlas-wrap-text" title={r.summary || undefined}>
              {receiptLine(r)}
            </span>
          ))}
          {items.length > RECEIPTS_SHOWN ? <span class="muted small">+{items.length - RECEIPTS_SHOWN} more</span> : null}
        </div>
      ) : null}
    </div>
  );
}
