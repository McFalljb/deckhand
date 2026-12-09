// Pinned above Atlas's tabs, mounted once: over the Atlas session (desktop: its panes, App.tsx; a
// phone: its session screen, Phone.tsx, unless the Atlas drawer covers it) and in the phone's Atlas
// drawer (AtlasPage.tsx). Atlas's views live only in the Atlas session (core home.odin), so this is
// every Atlas view: Chat, Inbox, Memory, Insights and Activity. It shows the Harness Health banner,
// only while Atlas's background model is paused, and the Receipts strip, only when a fix was
// verified, from the one shared atlas_overview read (overview.ts): read on mounting, again when the
// view section's pause fields change or the link comes back (a store change, without a re-render),
// when Inbox or Cases is refreshed, and on the loader's retries after a failed read. Switch Model
// and Retry are this Mac's user's only: the banner says so and has no buttons.

import { useEffect } from "preact/hooks";
import { useApp } from "../ctx.ts";
import { agentName } from "../Bars.tsx";
import { relTs } from "./shared.ts";
import { MAC_HEALTH, healthHeadline, healthPaused, healthReason, receiptLine } from "./harness.ts";
import { atlasOverview, useAtlasOverview } from "./overview.ts";

const RECEIPTS_SHOWN = 3;

export function AtlasPinned() {
  const app = useApp();
  const { ov, err } = useAtlasOverview(app);

  useEffect(() => {
    const loader = atlasOverview(app);
    const unpin = loader.pin();
    const keyOf = () => `${app.store.atlasHealthKey}\u0000${app.link.up}\u0000${app.link.serial}`;
    let key = keyOf();
    if (app.link.up) void loader.load();
    const unsub = app.store.subscribe(() => {
      const k = keyOf();
      if (k === key) return;
      key = k;
      if (app.link.up) void loader.load();
    });
    return () => {
      unsub();
      unpin();
    };
  }, []);

  const paused = healthPaused(ov);
  const items = Array.isArray(ov?.receipts?.items) ? ov!.receipts.items : [];
  if (!paused && !items.length && !err) return null;
  const name = agentName(app);
  const h = ov?.harness_health;
  const since = Number(h?.since_ts || 0);
  const ago = since ? relTs(since) : "";
  const reason = healthReason(h?.reason || "");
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
          {reason || ago ? (
            <div class="small atlas-wrap-text">{[reason, ago ? (ago === "now" ? "paused just now" : `paused ${ago}`) : ""].filter(Boolean).join(" · ")}</div>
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
