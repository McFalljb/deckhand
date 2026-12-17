// The page's tree view: what App.tsx shows once paired and the core serves a UI tree (hello
// features ui_tree_v1 and a ui.full in hand); the page has no screens of its own besides pairing,
// the connection's and the emergency recovery (App.tsx). Desktop and phone draw the same host-
// composed tree (profile "desktop" or "compact"); this adds only what the page itself owns: the
// recovery view after a ui.reset, the handoff banner (View here / Take Back), the tree's
// diagnostics, and the terminal / editor / platform surfaces. On a phone (compact) it also holds
// Phone Study 03's pull-up Inspector for the shown session, collapsed until the user opens it and
// never taking focus, behind an explicit handoff guard: only the user's View here / Take Back gives
// this page the view back (a reconnect or a wake never does), and a lost view stops its sends and
// drops decisions made before (their epoch), keeping the side drafts here.

import { useEffect, useReducer, useRef, useState } from "preact/hooks";
import type { ComponentChildren } from "preact";
import { themeVars } from "./tokens.ts";
import { useApp } from "../app/ctx.ts";
import type { UiTreeClient } from "./store.ts";
import { ACTION_KIND, type NativeKind, type UiNode, type UiTree } from "./types.ts";
import { agentTabKind } from "../state.ts";
import { InspectorSlot, UiIcon, UiTreeView } from "./Renderer.tsx";
import { SurfaceView, type SurfaceDeps } from "./Surfaces.tsx";
import { HandoffBanner, PhoneInspector, type InspectorActions, type CoreInspector } from "./PhoneInspector.tsx";
import { HandoffGuard, inspectorModel, workerPrompt, type InspectorSource } from "./inspector.ts";

export function UiTreeHost(props: {
  client: UiTreeClient;
  natives?: Partial<Record<NativeKind, (node: UiNode, tree: UiTree) => ComponentChildren>>;
  children?: ComponentChildren; // the page's own layers over the tree
  surface?: (node: UiNode) => ComponentChildren; // a surface's view (default: SurfaceView)
  guard?: HandoffGuard; // the page's (App.tsx: its notification destinations follow it too)
}) {
  const app = useApp();
  const { client } = props;
  const [drawer, setDrawer] = useState("");
  useEffect(() => setDrawer(""), [app.store.currentSession]);
  const inspectorJump = useRef<NonNullable<CoreInspector["jumpRef"]>["current"]>(undefined);
  const [, tick] = useReducer((x: number) => x + 1, 0);
  useEffect(() => client.subscribe(() => tick(0)), [client]);
  // the handoff guard follows the link: losing the view is immediate, getting it back only once
  // the link has it again after the user's tap (never optimistically, never by a reconnect)
  const own = useRef<HandoffGuard | null>(null);
  const guard = props.guard ?? (own.current ??= new HandoffGuard(client.controlled));
  guard.follow(client.controlled);
  const tree = client.tree;
  if (!tree) return null;
  const epoch = guard.epoch;
  const current = () => guard.current(epoch) && client.controlled && !app.store.stale && app.link.status.kind !== "reconnecting";
  const host = app.store.machines.find((m) => m.no === 0)?.name || "your Mac";
  const deps: SurfaceDeps = {
    link: app.link as unknown as SurfaceDeps["link"],
    host,
    phone: app.phone,
    dispatch: (node, event, args) => current() && client.dispatch(node, event, args),
  };
  const status = app.link.status;
  const compact = app.phone && tree.profile === "compact";
  const session = compact && app.store.session(app.store.currentSession);
  // Only fold the stock shell. A replacement layout keeps its navigation and Inspector placement.
  const child = (node: UiNode | undefined, key: string) => node?.children.map((id) => tree.nodes.get(id)!).find((n) => n.key === key && tree.providers[n.provider]?.trust === "bundled");
  const shell = compact ? child(tree.nodes.get(tree.root), "shell") : undefined;
  const inspector = child(shell, "inspector");
  const hasSlot = inspector?.kind === "slot" && inspector.text === "workspace.inspector";
  const stock = child(inspector, "deckhand.inspector");
  const bar = child(stock, "inspector_bar");
  // Follow only the bundled Inspector's own UI intents, never a similarly named mod or command.
  const intent = (button: UiNode | undefined, name: string) => {
    if (button?.kind !== "button") return;
    const action = tree.actions[button.events[0]];
    if (action?.kind === ACTION_KIND.intent && action.id === name) {
      return { step: action.args, send: () => current() && client.tree === tree && client.dispatch(button.id, "press") };
    }
  };
  const expand = intent(child(bar, "expand"), "size");
  const section = child(child(stock, "sections"), "section:questions");
  const unfoldQuestions = !child(section, "body") ? intent(child(child(section, "head"), "fold"), "fold")?.send : undefined;
  // The bundled bar supplies counts even when the replica has no individual questions or tasks.
  const questions = Number(child(bar, "questions")?.text.match(/^\d+/)?.[0] || 0);
  const [done, total] = child(bar, "todo")?.text.match(/^\d+\s*\/\s*\d+$/)?.[0].split("/").map(Number) ?? [0, 0];
  const globalPage = child(shell, "yard") || child(shell, "inventory") || child(shell, "all_jobs") || child(shell, "mods");
  const nav = session && !session.home && !globalPage && child(shell, "navigator");
  const work = child(child(shell, "work.bar"), "deckhand.work");
  const strip = child(work, "strip");
  const tabs = child(child(strip, "session_strip"), "tabs") ?? child(strip, "tabs");
  const project = session && app.store.project(session.project_id);
  const tab = session ? app.store.tab(session.active_tab)?.tab : undefined;
  const machine = session && session.machine && app.store.machines.find((m) => m.no === session.machine);
  const offline = machine && machine.status === "offline" ? machine.name : undefined;
  const mark = tab && app.store.tabMark(tab.id)?.[1];
  const subtitle = session && [project && (project.name || project.label), agentTabKind(tab) || tab?.title || session.agent, offline ? `Offline · ${offline}` : tab?.waiting ? "Waiting for you" : mark && mark[0]?.toUpperCase() + mark.slice(1)].filter(Boolean).join(" · ");
  const toggle = (which: string) => setDrawer(drawer === which ? "" : which);
  return (
    <div class={"uit-host" + (app.phone ? " uit-host-compact" : "")} style={themeVars(tree.theme)}>
      {!client.controlled || !guard.owner ? (
        <HandoffBanner
          by={status.kind === "displaced" ? status.by : ""}
          mac={status.kind === "displaced" && !status.by}
          onTake={() => {
            guard.requestTakeBack();
            app.link.takeBack();
          }}
        />
      ) : null}
      {client.reset || client.error ? (
        <div class="uit-native uit-native-recovery" data-protected="" role="alert">
          <strong class="uit-native-title">{client.reset ? "Reloading the interface…" : "Part of the interface could not be updated"}</strong>
          <button type="button" class="uit-native-btn" onClick={() => client.start()}>
            Reload interface
          </button>
        </div>
      ) : null}
      <div class="uit-handoff-view" inert={!current()}>
        {nav && session ? (
          <header class="uit-session-head">
            <button type="button" aria-label="Sessions" aria-expanded={drawer === "sessions"} onClick={() => toggle("sessions")}><UiIcon name={drawer === "sessions" ? "x" : "chevron_left"} /></button>
            <span class="uit-grow"><b class="uit-cut" title={session.title}>{session.title || "Untitled"}</b><small class="uit-cut">{subtitle}</small></span>
            {questions ? <button type="button" class="uit-session-count" aria-label={`${questions} question${questions === 1 ? "" : "s"}`} onClick={() => inspectorJump.current?.("questions")}><UiIcon name="question" /><b>{questions}</b></button> : null}
            <button type="button" aria-label="Inspect UI" aria-pressed={!!app.overlay.inspect} onClick={() => current() && app.setOverlay({ inspect: !app.overlay.inspect })}><UiIcon name="compose" /></button>
            <button type="button" aria-label="Session tools" aria-expanded={drawer === "tools"} onClick={() => toggle("tools")}><UiIcon name={drawer === "tools" ? "x" : "more"} /></button>
          </header>
        ) : null}
        <InspectorSlot.Provider value={(content, notices) => session && hasSlot ? (
          <PhoneSessionInspector offline={offline} guard={guard} core={{ questions, done, total, content, notices, expand, unfoldQuestions, jumpRef: inspectorJump }} />
        ) : content}>
          <UiTreeView
            tree={tree}
            class={nav ? "uit-session uit-show-" + (drawer || "tab") : undefined}
            sessionTabs={nav && hasSlot && tabs ? { id: tabs.id, links: <>
              <button type="button" class="uit-insp-jump" onClick={() => inspectorJump.current?.("crew")}>Crew</button>
              <button type="button" class="uit-insp-jump" onClick={() => inspectorJump.current?.("details")}>Context</button>
            </> } : undefined}
            dispatch={(node, event, args) => current() && (event !== "drop" || client.tree === tree) && client.dispatch(node, event, args)}
            surface={props.surface ?? ((n) => <SurfaceView node={n} deps={deps} />)}
            natives={props.natives}
            origin={(id) => {
              const kind = app.store.tab(id)?.tab.kind;
              const b = kind?.browser_tab as { opened_by_mod?: string; opened_by_name?: string } | undefined;
              return b?.opened_by_mod ? `Opened by mod ${b.opened_by_name || b.opened_by_mod}` : "";
            }}
            recover={() => client.start()}
          />
        </InspectorSlot.Provider>
      </div>
      {tree.diags.length ? (
        <details class="uit-diags">
          <summary>
            {tree.diags.length} UI {tree.diags.length === 1 ? "problem" : "problems"}
          </summary>
          <ul>
            {tree.diags.map((d, i) => (
              <li key={i}>
                <b>{tree.providers[d.provider]?.id}</b> {d.component} {d.file ? `${d.file}:${d.line}` : ""} — {d.text}
              </li>
            ))}
          </ul>
        </details>
      ) : null}
      {compact && !hasSlot && !globalPage ? <PhoneSessionInspector offline={offline} guard={guard} /> : null}
      {props.children}
    </div>
  );
}

// The shown session's pull-up Inspector (the phone): its model from the replica, its replies and
// tab actions through each tab's own command (never the terminal's composer), nothing sent while
// another device has the view.
function PhoneSessionInspector(props: { guard: HandoffGuard; core?: CoreInspector; offline?: string }) {
  const app = useApp();
  const session = app.store.currentSession;
  if (!session) return null;
  const model = inspectorModel(app.store as unknown as InspectorSource, session);
  const g = props.guard;
  const epoch = g.epoch;
  const current = () => !props.offline && g.current(epoch) && session === app.store.currentSession && !app.store.stale && app.link.status.kind !== "reconnecting";
  const actions: InspectorActions = {
    reply: (worker, text) => {
      const w = model.crew.find((c) => c.id === worker);
      return current() && w ? app.run(workerPrompt(w, text)).then((r) => r.ok) : false;
    },
    closeTab: (worker) => {
      if (current() && model.crew.some((w) => w.id === worker && !w.pinned)) void app.run({ type: "close_tab", tab_id: Number(worker) });
    },
    openShell: async (shell) => current() && model.shells.some((x) => x.id === shell) && (await app.run({ type: "focus_tab", tab_id: Number(shell) })).ok,
    answer: () => false, // no question source on the wire yet: the reply stays a draft
  };
  return <PhoneInspector offline={props.offline} model={model} core={props.core} actions={actions} canSend={current()} epoch={epoch} />;
}
