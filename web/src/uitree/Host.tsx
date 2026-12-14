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

import { useEffect, useReducer, useRef } from "preact/hooks";
import type { ComponentChildren } from "preact";
import { useApp } from "../app/ctx.ts";
import type { UiTreeClient } from "./store.ts";
import type { NativeKind, UiNode, UiTree } from "./types.ts";
import { UiTreeView } from "./Renderer.tsx";
import { SurfaceView, type SurfaceDeps } from "./Surfaces.tsx";
import { HandoffBanner, PhoneInspector, type InspectorActions } from "./PhoneInspector.tsx";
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
  const [, tick] = useReducer((x: number) => x + 1, 0);
  useEffect(() => client.subscribe(() => tick(0)), [client]);
  // the handoff guard follows the link: losing the view is immediate, getting it back only once
  // the link has it again after the user's tap (never optimistically, never by a reconnect)
  const own = useRef<HandoffGuard | null>(null);
  const guard = props.guard ?? (own.current ??= new HandoffGuard(client.controlled));
  guard.follow(client.controlled);
  const tree = client.tree;
  if (!tree) return null;
  const host = app.store.machines.find((m) => m.no === 0)?.name || "your Mac";
  const deps: SurfaceDeps = {
    link: app.link as unknown as SurfaceDeps["link"],
    host,
    phone: app.phone,
    dispatch: (node, event, args) => client.dispatch(node, event, args),
  };
  const status = app.link.status;
  return (
    <div class={"uit-host" + (app.phone ? " uit-host-compact" : "")}>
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
      <UiTreeView
        tree={tree}
        dispatch={(node, event, args) => client.dispatch(node, event, args)}
        surface={props.surface ?? ((n) => <SurfaceView node={n} deps={deps} />)}
        natives={props.natives}
        recover={() => client.start()}
      />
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
      {app.phone && tree.profile === "compact" ? <PhoneSessionInspector guard={guard} /> : null}
      {props.children}
    </div>
  );
}

// The shown session's pull-up Inspector (the phone): its model from the replica, its replies and
// stops through each worker's own command (never the terminal's composer), nothing sent while
// another device has the view.
function PhoneSessionInspector(props: { guard: HandoffGuard }) {
  const app = useApp();
  const session = app.store.currentSession;
  if (!session) return null;
  const model = inspectorModel(app.store as unknown as InspectorSource, session);
  const g = props.guard;
  const actions: InspectorActions = {
    reply: (worker, text) => {
      const w = model.crew.find((c) => c.id === worker);
      return g.owner && w ? app.run(workerPrompt(w, text)).then((r) => r.ok) : false;
    },
    pause: () => app.toast("Pausing a worker is not available from the phone yet", true),
    stop: (worker) => void (g.owner && app.run({ type: "close_tab", tab_id: Number(worker) })),
    answer: () => false, // no question source on the wire yet: the reply stays a draft
  };
  return <PhoneInspector model={model} actions={actions} canSend={g.owner} epoch={g.epoch} />;
}
