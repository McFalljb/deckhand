// The top bar (src/ui_toolbar.odin), the right column's panels (the focused tab's, published by
// its bridge) and the Atlas drawer (the Home session's pi tab).

import { useApp, shownSession, wishes } from "./ctx.ts";
import { keysLabel, menuAt } from "./ctx.ts";
import { Icon } from "./icons.tsx";
import { IconButton, newSession } from "./Sidebar.tsx";
import { newTabItems } from "./Panes.tsx";
import { unreadCount } from "./Bell.tsx";
import type { Panel, PanelRow } from "../state.ts";
import { atlasToggle, panelView, sessionActionItems, sessionPanels } from "./phone.ts";
import type { ActionItem } from "../state.ts";
import { buildModBarAction, buildModPanelAction, modBarsForSession, modPanelsForSession } from "./mods.ts";
import { UsageFooter, openUsage } from "./UsagePage.tsx";

export function agentName(app: ReturnType<typeof useApp>): string {
  return String(app.store.settings.agent_name || "Atlas");
}

// Atlas shown or hidden (phone.ts atlasToggle): the desktop toggles Atlas as current_session via
// set_home (and leaves Settings if open); a phone opens and closes its own local overlay.
export function toggleAtlas(app: ReturnType<typeof useApp>): void {
  if (!app.phone && (app.route.screen === "settings" || app.route.screen === "usage")) {
    app.go({ screen: "home" });
    if (app.store.homeSession) app.wish("session", app.store.homeSession);
    app.run({ type: "set_home", open: true });
    return;
  }
  const t = atlasToggle(app.phone, !!app.overlay.atlas, !!app.store.homeOpen);
  if (t.cmd) {
    if (t.cmd.open && app.store.homeSession) app.wish("session", app.store.homeSession);
    else wishes.delete("session");
    app.run(t.cmd);
  }
  if (app.phone) app.setOverlay({ atlas: t.atlas });
}

export function toggleRightPanels(app: ReturnType<typeof useApp>): void {
  if (app.compact) {
    app.setOverlay({ compactPanels: !app.overlay.compactPanels });
    return;
  }
  app.run({ type: "set_layout", right_open: !app.store.layout.right_open });
}

export function closeRightPanels(app: ReturnType<typeof useApp>): void {
  if (app.compact) {
    app.setOverlay({ compactPanels: false });
    return;
  }
  app.run({ type: "set_layout", right_open: false });
}

export function TopBar() {
  const app = useApp();
  const { store } = app;
  const cs = store.session(shownSession(app));
  const fleet = store.web?.fleet;
  const unread = unreadCount(app);
  const left = !!store.layout.left_open;
  return (
    <header class="topbar">
      {!left ? (
        <IconButton icon="sidebar-left" label={`Show the left column (${keysLabel({ k: "b" })})`} run={() => app.run({ type: "set_layout", left_open: true })} />
      ) : null}
      <IconButton
        icon="plus"
        label="New tab"
        run={(e) => {
          if (cs) menuAt(app, e, newTabItems(app, cs));
          else if (store.selectedProject) newSession(app, store.selectedProject, e);
        }}
      />
      <IconButton
        icon="chevron-down"
        small
        label="New session"
        run={(e) => store.selectedProject && newSession(app, store.selectedProject, e)}
      />
      <IconButton icon="deck" label="Deck" run={() => app.run({ type: "show_no_session" }).then(() => app.go({ screen: "deck" }))} />
      <span class="spacer" />
      <button type="button" class="search-pill" onClick={() => app.setOverlay({ palette: true })}>
        <Icon name="search" size={14} />
        <span>Search or run a command…</span>
        <span class="keys">{keysLabel({ k: "k" })}</span>
      </button>
      <span class="spacer" />
      {fleet && (fleet.waiting || fleet.errors) ? (
        <button type="button" class={"fleet-pill" + (fleet.errors ? " err" : "")} title="Next needing you" onClick={() => app.run({ type: "next_needing_you" })}>
          <span class={"chip-dot " + (fleet.errors ? "error" : "waiting")} />
          {fleet.waiting ? `${fleet.waiting} waiting` : ""}
          {fleet.waiting && fleet.errors ? " · " : ""}
          {fleet.errors ? `${fleet.errors} error${fleet.errors > 1 ? "s" : ""}` : ""}
        </button>
      ) : null}
      <IconButton icon="usage" label="Usage" on={app.route.screen === "usage"} run={() => (app.route.screen === "usage" ? app.go({ screen: "home" }) : openUsage(app))} />
      <IconButton icon="bell" label="Notifications" badge={unread} run={() => app.setOverlay({ bell: !app.overlay.bell })} />
      <IconButton icon="sidebar-right" label={`Right panels (${keysLabel({ k: "b", alt: true })})`} run={() => toggleRightPanels(app)} />
    </header>
  );
}

export function ModHintBars() {
  const app = useApp();
  const { store } = app;
  const sid = shownSession(app);
  const bars = modBarsForSession(store.modBars, sid);
  if (bars.length === 0) return null;
  return (
    <div class="mod-bars">
      {bars.map((b) => {
        const act = buildModBarAction(b);
        return (
          <div key={`${b.mod_id}:${b.session_id}:${b.bar_id}`} class={"mod-bar tone-" + (b.tone || "normal")}>
            <span class="mod-badge">mod: {b.mod_id}</span>
            <span class="mod-bar-text">{b.text}</span>
            {act ? (
              <button type="button" class="pill-btn" onClick={() => app.run(act)}>
                Run
              </button>
            ) : null}
          </div>
        );
      })}
    </div>
  );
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

export function RightPanels() {
  const app = useApp();
  const { store } = app;
  const cs = store.session(shownSession(app));
  // what the session's tabs publish, once each (phone.ts; a phone shows the same in a sheet)
  const tabs = cs ? store.tabs(cs.id) : [];
  const panels: Panel[] = cs ? sessionPanels(tabs, (id) => store.panels(id)) : [];
  const openActions = cs ? sessionActionItems(tabs, (id) => store.actionItems(id)) : [];
  const modPanels = modPanelsForSession(store.modPanels, cs?.id ?? 0);
  const collapsed: string[] = store.layout.collapsed ?? [];
  return (
    <aside class="right">
      <div class="right-head">
        <span class="pop-title">Panels</span>
        <span class="spacer" />
        <IconButton small icon="close" label="Hide the right panels" run={() => closeRightPanels(app)} />
      </div>
      <div class="right-scroll">
        <ActionItemsSection items={openActions} />
        {openActions.length === 0 && panels.length === 0 && modPanels.length === 0 ? <p class="empty small">The session's agent publishes its todos, subagents and shells here.</p> : null}
        {panels.map((p) => {
          const folded = collapsed.includes(p.id);
          const { head, rows } = panelView(p);
          return (
            <section class="panel">
              <button type="button" class="panel-head" onClick={() => app.run({ type: "set_panel_collapsed", panel: p.id, collapsed: !folded })}>
                <Icon name={folded ? "chevron-right" : "chevron-down"} size={12} />
                <span>{head}</span>
              </button>
              {folded
                ? null
                : rows.map((r, ri) => <PanelRowView key={r.id || String(ri)} row={r} />)}
            </section>
          );
        })}
        {modPanels.map((p) => (
          <section key={`${p.mod_id}:${p.session_id}:${p.panel_id}`} class="panel mod-panel">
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
                  <button
                    key={btn.action_id}
                    type="button"
                    class={"mod-panel-btn tone-" + (btn.tone || "normal")}
                    onClick={() => app.run(buildModPanelAction(p, btn.action_id))}
                  >
                    {btn.label}
                  </button>
                ))}
              </div>
            ) : null}
          </section>
        ))}
      </div>
      <UsageFooter actionItems={openActions.length} open={() => openUsage(app)} />
    </aside>
  );
}
