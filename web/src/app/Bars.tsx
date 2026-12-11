// A session's agent panels (published by its bridge), its mods' panels and its open action items,
// as the Panels sheet shows them (Phone.tsx PanelsSheet), and Atlas's name and button.

import { useApp } from "./ctx.ts";
import type { ActionItem, ModPanel, PanelRow } from "../state.ts";
import { buildModPanelAction } from "./mods.ts";

export function agentName(app: ReturnType<typeof useApp>): string {
  return String(app.store.settings.agent_name || "Atlas");
}

// Atlas shown or hidden: this page's own (never the Mac's home_open, its current session).
export function toggleAtlas(app: ReturnType<typeof useApp>): void {
  app.setOverlay({ atlas: !app.overlay.atlas });
}

function isPanelCard(r: PanelRow): boolean {
  return Boolean(
    r.title ||
      r.subtitle ||
      r.badge ||
      (r.chips && r.chips.length > 0) ||
      (r.started_ms && r.started_ms > 0) ||
      (r.progress && r.progress > 0) ||
      r.cost_text,
  );
}

function formatPanelElapsed(startedMs?: number, endedMs?: number): string {
  if (!startedMs || startedMs <= 0) return "";
  const end = endedMs && endedMs > 0 ? endedMs : Date.now();
  const secs = Math.max(0, Math.floor((end - startedMs) / 1000));
  if (secs < 60) return `${secs}s`;
  if (secs < 3600) return `${Math.floor(secs / 60)}m ${String(secs % 60).padStart(2, "0")}s`;
  return `${Math.floor(secs / 3600)}h ${String(Math.floor((secs % 3600) / 60)).padStart(2, "0")}m`;
}

export function PanelRowView({ row: r }: { row: PanelRow }) {
  const indent = r.indent && r.indent > 0 ? Math.min(2, Math.floor(r.indent)) : 0;
  const indentCls = indent > 0 ? ` panel-indent-${indent}` : "";
  if (!isPanelCard(r)) {
    return (
      <div class={"panel-row tone-" + (r.tone || "normal") + (r.head ? " head" : "") + indentCls}>
        <span>{r.text}</span>
      </div>
    );
  }
  const title = r.title || r.text;
  const elapsed = formatPanelElapsed(r.started_ms, r.ended_ms);
  const progress = r.progress && r.progress > 0 ? Math.min(1, Math.max(0, r.progress)) : 0;
  return (
    <div class={"panel-card" + indentCls}>
      <div class="panel-card-head">
        {r.group_id && indent === 0 ? <span class="panel-card-chev">{r.collapsed ? "▸" : "▾"}</span> : null}
        <span class={"panel-card-title tone-" + (r.tone || "normal")}>{title}</span>
        <span class="spacer" />
        {r.cost_text ? <span class="panel-card-meta">{r.cost_text}</span> : null}
        {elapsed ? <span class="panel-card-meta">{elapsed}</span> : null}
        {r.badge ? <span class={"panel-card-badge tone-" + (r.tone || "dim")}>{r.badge}</span> : null}
      </div>
      {r.subtitle ? <div class="panel-card-sub">{r.subtitle}</div> : null}
      {r.chips && r.chips.length > 0 ? (
        <div class="panel-card-chips">
          {r.chips.map((c, ci) => (
            <span key={ci} class={"panel-card-chip tone-" + (c.tone || "dim")}>
              {c.label}
            </span>
          ))}
        </div>
      ) : null}
      {progress > 0 ? (
        <div class="panel-progress">
          <div
            class={"panel-progress-fill tone-" + (r.progress_tone || "dim")}
            style={{ width: `${Math.round(progress * 100)}%` }}
          />
        </div>
      ) : null}
    </div>
  );
}

export function ActionItemsSection({ items, phone = false }: { items: { tabId: number; item: ActionItem }[]; phone?: boolean }) {
  if (items.length === 0) return null;
  return (
    <section class="panel action-items-panel">
      <div class="panel-head">
        <span>Action items ({items.length})</span>
      </div>
      <p class="muted small action-items-note">
        {phone
          ? "Answer in Deckhand on your Mac (tap Take Back there while this phone holds the view)."
          : "Answer in Deckhand on your Mac (click Take Back there while this browser holds the view)."}
      </p>
      {items.map(({ tabId, item }) => (
        <div class="action-item-card" key={`${tabId}:${item.id}`}>
          <div class="action-item-title">{item.title}</div>
          {item.context ? <div class="action-item-ctx">{item.context}</div> : null}
          {item.options && item.options.length > 0 ? (
            <div class="card-action-chips">
              {item.options.map((o) => (
                <span key={o.label} class="card-opt-chip">
                  {o.label}
                </span>
              ))}
            </div>
          ) : null}
          {item.default_plan ? <div class="muted small">Default: {item.default_plan}</div> : null}
        </div>
      ))}
    </section>
  );
}

// A mod's panel: a table, Markdown (as text) or buttons, each button running the mod's action.
export function ModPanelView({ p }: { p: ModPanel }) {
  const app = useApp();
  return (
    <section class="panel mod-panel">
      <div class="panel-head mod-panel-head">
        <span>{p.title || p.panel_id}</span>
        <span class="spacer" />
        <span class="mod-badge">mod: {p.mod_id}</span>
      </div>
      {p.kind === "table" ? (
        <div class="mod-panel-table-wrap">
          <table class="mod-panel-table">
            {p.columns && p.columns.length > 0 ? (
              <thead>
                <tr>
                  {p.columns.map((c, ci) => (
                    <th key={ci}>{c}</th>
                  ))}
                </tr>
              </thead>
            ) : null}
            <tbody>
              {(p.rows ?? []).map((row, ri) => (
                <tr key={ri}>
                  {row.map((cell, ci) => (
                    <td key={ci}>{cell}</td>
                  ))}
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      ) : null}
      {p.kind === "markdown" ? <pre class="mod-panel-md">{p.markdown ?? ""}</pre> : null}
      {p.kind === "buttons" ? (
        <div class="mod-panel-btns">
          {(p.buttons ?? []).map((btn) => (
            <button key={btn.action_id} type="button" class={"mod-panel-btn tone-" + (btn.tone || "normal")} onClick={() => app.run(buildModPanelAction(p, btn.action_id))}>
              {btn.label}
            </button>
          ))}
        </div>
      ) : null}
    </section>
  );
}
