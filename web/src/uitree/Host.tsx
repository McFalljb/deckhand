// The page's tree view: what App.tsx shows in place of its own screens once the core serves a UI
// tree (hello features ui_tree_v1 and a ui.full in hand). Desktop and phone draw the same host-
// composed tree (profile "desktop" or "compact"); this adds only what the page itself owns: the
// recovery view after a ui.reset, the handoff banner (View here / Take Back), the tree's
// diagnostics, and the terminal / editor / platform surfaces.

import { useEffect, useReducer } from "preact/hooks";
import type { ComponentChildren } from "preact";
import { useApp } from "../app/ctx.ts";
import type { UiTreeClient } from "./store.ts";
import type { NativeKind, UiNode, UiTree } from "./types.ts";
import { UiTreeView } from "./Renderer.tsx";
import { SurfaceView, type SurfaceDeps } from "./Surfaces.tsx";
import { HandoffBanner } from "./PhoneInspector.tsx";

export function UiTreeHost(props: {
  client: UiTreeClient;
  natives?: Partial<Record<NativeKind, (node: UiNode, tree: UiTree) => ComponentChildren>>;
  children?: ComponentChildren; // the page's own layers over the tree (the phone Inspector)
}) {
  const app = useApp();
  const { client } = props;
  const [, tick] = useReducer((x: number) => x + 1, 0);
  useEffect(() => client.subscribe(() => tick(0)), [client]);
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
      {!client.controlled ? (
        <HandoffBanner by={status.kind === "displaced" ? status.by : ""} mac={status.kind === "displaced" && !status.by} onTake={() => app.link.takeBack()} />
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
        surface={(n) => <SurfaceView node={n} deps={deps} />}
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
      {props.children}
    </div>
  );
}
