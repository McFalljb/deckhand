// The page's tree view: what App.tsx shows once paired and the core serves a UI tree (hello
// features ui_tree_v1 and a ui.full in hand); the page has no screens of its own besides pairing,
// the connection's and the emergency recovery (App.tsx). Desktop and phone draw the same host-
// composed tree (profile "desktop" or "compact"); this adds only what the page itself owns: the
// recovery view after a ui.reset, the handoff banner (View here / Take Back) behind HandoffGuard,
// the tree's diagnostics, and the terminal / editor / platform surfaces.

import { useEffect, useReducer, useRef } from "preact/hooks";
import type { ComponentChildren } from "preact";
import { themeVars } from "./tokens.ts";
import { useApp } from "../app/ctx.ts";
import type { UiTreeClient } from "./store.ts";
import type { NativeKind, UiNode, UiTree } from "./types.ts";
import { UiTreeView } from "./Renderer.tsx";
import { SurfaceView, type SurfaceDeps } from "./Surfaces.tsx";
import { HandoffGuard } from "./handoff.ts";

// Explicit handoff: another device has the view. Nothing goes from here until the user takes it.
export function HandoffBanner(props: { by: string; mac: boolean; onTake: () => void }) {
  return (
    <div class="uit-handoff" role="status">
      <span class="uit-grow">{props.by ? `Viewed in ${props.by}` : "Your Mac is showing these sessions"}. Your drafts stay on this device.</span>
      <button type="button" class="uit-btn primary uit-tap" onClick={props.onTake}>{props.mac ? "View here" : "Take Back"}</button>
    </div>
  );
}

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
  const child = (node: UiNode | undefined, key: string) =>
    node?.children.map((id) => tree.nodes.get(id)!).find((n) => n.key === key && tree.providers[n.provider]?.trust === "bundled");
  const shell = compact ? child(tree.nodes.get(tree.root), "shell") : undefined;
  const fullBleed = tree.nodes.get(tree.root)?.key === "deckhand.root" && !!child(shell, "session_head");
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
        <UiTreeView
          tree={tree}
          class={fullBleed ? "uit-full-bleed" : undefined}
          dispatch={(node, event, args) => current() && (event !== "drop" || client.tree === tree) && client.dispatch(node, event, args)}
          surface={props.surface ?? ((n) => <SurfaceView node={n} deps={deps} />)}
          natives={props.natives}
          recover={() => client.start()}
        />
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
      {props.children}
    </div>
  );
}
