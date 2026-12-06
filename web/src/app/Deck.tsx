// The Deck (src/ui_deck.odin): every open session as a card in the Attention order (the core's
// "web" deck rows), grouped Needs you, Finished, Working, Idle. Shown when no session is current,
// and as the phone's home.

import { useRef } from "preact/hooks";
import type { WebAttention } from "../state.ts";
import { sessionView, tabView, type TabView } from "../status.ts";
import { ago, menuAt, useApp, shownSession } from "./ctx.ts";
import { HarnessIcon, Icon, StatusMark } from "./icons.tsx";
import { focusSession, newChat, openHarness, sessionItems } from "./Sidebar.tsx";
import { peekProps } from "./Peek.tsx";
import { barPrimary, barsFor } from "./bars.ts";
import { confirmPendingCommand, deckCardAction, sessionActionItems, sessionPendingConfirmation } from "./phone.ts";

const GROUPS = [
  ["needs_you", "Needs you"],
  ["finished", "Finished"],
  ["working", "Working"],
  ["idle", "Idle"],
] as const;

function words(v: TabView): string {
  if (v.msg.trim()) return v.msg.trim();
  switch (v.dot) {
    case "waiting":
      return "Waiting for you";
    case "question":
      return "Asked you a question";
    case "error":
      return "Stopped with an error";
    case "unseen":
      return "Finished";
    case "working": {
      const a = ago(v.since);
      return a && a !== "now" ? `Working for ${a}` : "Working";
    }
    case "exited":
      return "Exited";
  }
  return "Idle";
}

export function Deck() {
  const app = useApp();
  const pressedConfirm = useRef<{ token: string; gen: number } | null>(null);
  const pressedGen = useRef(0);
  const armConfirm = (token: string) => {
    pressedConfirm.current = { token, gen: ++pressedGen.current };
  };
  const disarmAfterClick = () => {
    const g = pressedConfirm.current?.gen;
    if (g == null) return;
    window.setTimeout(() => {
      if (pressedConfirm.current?.gen === g) pressedConfirm.current = null;
    }, 0);
  };
  const rows = app.store.web?.deck ?? [];
  if (!app.store.web) return <div class="deck"><p class="empty">Loading…</p></div>;
  if (!rows.length)
    return (
      <div class="deck empty-deck">
        <Icon name="deck" size={28} />
        <h2>Nothing open</h2>
        <p class="muted">Open a session from a project, or start a chat.</p>
        <button type="button" class="btn primary" onClick={() => newChat(app)}>
          New chat
        </button>
      </div>
    );
  return (
    <div
      class="deck"
      onPointerDown={() => armConfirm("")}
      onPointerUp={disarmAfterClick}
      onPointerCancel={() => {
        pressedConfirm.current = null;
      }}
    >
      {GROUPS.map(([g, title]) => {
        const mine = rows.filter((r) => r.group === g);
        if (!mine.length) return null;
        return (
          <section class="deck-group" key={g}>
            <h3 class="deck-title">
              {title} <span class="count">{mine.length}</span>
            </h3>
            <div class="deck-grid">
              {mine.map((r) => (
                <Card key={`${r.session}:${r.tab}`} r={r} pressedConfirm={pressedConfirm} armConfirm={armConfirm} />
              ))}
            </div>
          </section>
        );
      })}
    </div>
  );
}

function Card({
  r,
  pressedConfirm,
  armConfirm,
}: {
  r: WebAttention;
  pressedConfirm: { current: { token: string; gen: number } | null };
  armConfirm: (token: string) => void;
}) {
  const app = useApp();
  const { store } = app;
  const s = store.session(r.session);
  if (!s) return null;
  const tabs = store.tabs(s.id);
  const from = r.tab ? tabs.find((t) => t.id === r.tab) : undefined;
  const targetTab = from ?? tabs.find((t) => t.id === store.markFrom(s.id)) ?? tabs.find((t) => t.id === s.active_tab) ?? tabs[0];
  const v = from ? tabView(store, from) : sessionView(store, s);
  const w = store.webTitle(s.id);
  const need = r.group === "needs_you";
  const lines = r.group === "idle" ? 0 : need ? 3 : 1;
  const harness = openHarness(store, s);
  const age = v.dot !== "none" ? ago(v.since) : w ? (w.at ? ago(w.at) : "new") : "";
  const others = tabs.length > 1 ? tabs.filter((t) => t !== from).map((t) => tabView(store, t).dot) : [];
  const dots = (["waiting", "error", "unseen", "working"] as const).filter((d) => others.includes(d));
  const inline = need
    ? deckCardAction({
        group: r.group,
        tabs,
        targetTab,
        confirmations: store.confirmations,
        tabBars: targetTab ? barsFor(store, targetTab) : [],
        openActionItems: sessionActionItems(tabs, (tid) => store.actionItems(tid), targetTab?.id ?? 0),
        dot: v.dot,
        phone: app.phone,
      })
    : { kind: "none" as const };
  const stopKey = (e: KeyboardEvent) => {
    if (e.key === "Enter" || e.key === " ") e.stopPropagation();
  };
  const stopActionPointer = (e: PointerEvent) => {
    e.stopPropagation();
    armConfirm("");
  };
  return (
    <div
      class={"card g-" + r.group + (v.dot === "error" ? " err" : "") + (shownSession(app) === s.id ? " current" : "")}
      role="button"
      tabIndex={0}
      {...peekProps(app, s.id, r.tab || undefined)}
      onClick={() => focusSession(app, s.id, r.tab || undefined)}
      onKeyDown={(e) => e.key === "Enter" && focusSession(app, s.id, r.tab || undefined)}
      onContextMenu={(e) => {
        e.preventDefault();
        menuAt(app, e, sessionItems(app, s));
      }}
    >
      <div class="card-top">
        <StatusMark mark={v.mark} progress={v.progress} />
        {!w?.chat ? <span class="place">{(w?.place ?? "") + " ·"}</span> : null}
        <span class={"card-title" + (r.group === "idle" ? " idle" : "")}>{w?.title ?? s.title}</span>
        <span class="spacer" />
        <span class={"when" + (v.dot === "error" ? " error-ink" : need ? " waiting" : "")}>{age}</span>
        <button
          type="button"
          class="icon-btn small card-more"
          aria-label="More"
          onClick={(e) => {
            e.stopPropagation();
            menuAt(app, e as unknown as MouseEvent, sessionItems(app, s));
          }}
        >
          <Icon name="more" size={14} />
        </button>
      </div>
      {lines ? <div class={"card-body l" + lines + (need ? "" : " quiet")}>{words(v)}</div> : null}
      {inline.kind === "confirmation" ? (
        <div class="card-actions" role="group" aria-label="Confirmation actions" onPointerDown={stopActionPointer}>
          {inline.confirmation.summary ? <div class="card-action-note">{inline.confirmation.summary}</div> : null}
          <div class="card-action-btns">
            <button
              key={"cancel:" + inline.confirmation.token}
              type="button"
              class="btn small"
              onKeyDown={stopKey}
              onClick={(e) => {
                e.stopPropagation();
                pressedConfirm.current = null;
                void app.run({ type: "cancel_confirmation", token: inline.confirmation.token });
              }}
            >
              Cancel
            </button>
            <button
              key={"confirm:" + inline.confirmation.token}
              type="button"
              class="btn small primary"
              onPointerDown={(e) => {
                e.stopPropagation();
                armConfirm(inline.confirmation.token);
              }}
              onPointerCancel={() => {
                pressedConfirm.current = null;
              }}
              onPointerLeave={() => {
                if (pressedConfirm.current?.token === inline.confirmation.token) pressedConfirm.current = null;
              }}
              onKeyDown={(e) => {
                if (e.key === "Enter" || e.key === " ") {
                  e.stopPropagation();
                  armConfirm(inline.confirmation.token);
                }
              }}
              onClick={(e) => {
                e.stopPropagation();
                const token = inline.confirmation.token;
                const armed = pressedConfirm.current;
                pressedConfirm.current = null;
                // Never confirm what replaced the one the user pressed down on (Overlays.tsx ConfirmBar).
                if (armed !== null && armed.token !== token) return;
                const current = sessionPendingConfirmation(
                  app.store.confirmations,
                  new Set(app.store.tabs(s.id).map((t) => t.id)),
                  targetTab?.id ?? 0,
                );
                if (!current || current.token !== token) return;
                const plan = confirmPendingCommand(app.store.confirmations, token);
                if (!plan.ok) {
                  if (plan.error) app.toast(plan.error, true);
                  return;
                }
                void app.run(plan.command).then((res) => {
                  if (plan.fsChanged) {
                    window.dispatchEvent(new CustomEvent("deckhand:fs-changed", { detail: { token, result: res } }));
                  }
                });
              }}
            >
              Confirm
            </button>
          </div>
        </div>
      ) : inline.kind === "bar" ? (
        <div class="card-actions" role="group" aria-label="Tab actions" onPointerDown={stopActionPointer}>
          {inline.bar.text ? <div class="card-action-note">{inline.bar.text}</div> : null}
          <div class="card-action-btns">
            {inline.bar.actions.map((a, k) => (
              <button
                type="button"
                key={a.label}
                class={"btn small" + (k === barPrimary(inline.bar) ? " primary" : "")}
                onKeyDown={stopKey}
                onClick={(e) => {
                  e.stopPropagation();
                  if (a.command) void app.run(a.command);
                  else if (a.copy !== undefined) app.setOverlay({ copy: a.copy });
                  else if (a.settings) app.go({ screen: "settings" });
                }}
              >
                {a.label}
              </button>
            ))}
          </div>
        </div>
      ) : inline.kind === "action_item" ? (
        <div class="card-actions" role="group" aria-label="Open question" onPointerDown={stopActionPointer}>
          <div class="card-action-note">
            {inline.item.title}
            {inline.more > 0 ? ` (+${inline.more} more)` : ""}
          </div>
          {inline.previewOptions.length ? (
            <div class="card-action-chips" aria-label="Options">
              {inline.previewOptions.map((opt) => (
                <span key={opt} class="card-opt-chip">
                  {opt}
                </span>
              ))}
            </div>
          ) : null}
          <div class="card-action-btns">
            <button
              type="button"
              class="btn small primary"
              onKeyDown={stopKey}
              onClick={(e) => {
                e.stopPropagation();
                focusSession(app, s.id, inline.tabId || undefined);
                if (app.phone) app.setOverlay({ panels: s.id });
              }}
            >
              Answer
            </button>
          </div>
        </div>
      ) : inline.kind === "jump" ? (
        <div class="card-actions" onPointerDown={stopActionPointer}>
          <div class="card-action-btns">
            <button
              type="button"
              class="btn small primary"
              onKeyDown={stopKey}
              onClick={(e) => {
                e.stopPropagation();
                focusSession(app, s.id, r.tab || undefined);
              }}
            >
              {inline.label}
            </button>
          </div>
        </div>
      ) : null}
      <div class="card-meta">
        {s.agent === "files" ? <Icon name="folder" size={12} /> : <HarnessIcon harness={harness} size={12} />}
        <span>{s.agent === "files" ? "Files" : harness === "pi" ? "pi" : harness === "claude" ? "Claude Code" : harness === "codex" ? "Codex" : harness === "agy" ? "Antigravity" : "Copilot"}</span>
        {s.machine ? <span class="mach">{store.machineName(s.machine)}</span> : null}
        <span class="spacer" />
        {tabs.length > 1 ? (
          <>
            {dots.length ? dots.map((d) => <span class={"chip-dot " + (d === "unseen" ? "done" : d === "working" ? "running" : d)} />) : <span class="chip-dot quiet" />}
            <span>{tabs.length} tabs</span>
          </>
        ) : null}
      </div>
    </div>
  );
}
