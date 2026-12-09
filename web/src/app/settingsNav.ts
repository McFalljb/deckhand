// Going to a Settings page or the Jobs list from elsewhere (Atlas's moved views, its "Configure in
// Settings →" links): the Settings page opens at that section (SettingsPage reads it when it
// mounts, or hears it while it shows).

import type { App } from "./ctx.ts";

let pending: string | null = null;
const listeners = new Set<(id: string) => void>();

// The section asked for before the page mounted (once).
export function takePendingSettingsSection(): string | null {
  const p = pending;
  pending = null;
  return p;
}

// While the page shows: a later request moves it.
export function onSettingsSection(fn: (id: string) => void): () => void {
  listeners.add(fn);
  return () => {
    listeners.delete(fn);
  };
}

export function openSettingsSection(app: Pick<App, "phone" | "setOverlay" | "go">, id: string): void {
  pending = id;
  for (const fn of listeners) fn(id);
  if (app.phone) app.setOverlay({ atlas: false });
  app.go({ screen: "settings" });
}

// The Jobs list: the phone's Jobs screen, or the left column's Jobs tab (opened).
export function openJobs(app: Pick<App, "phone" | "setOverlay" | "go" | "run">): void {
  if (app.phone) {
    app.setOverlay({ atlas: false });
    app.go({ screen: "jobs" });
    return;
  }
  void app.run({ type: "set_left_tab", tab: "jobs" }).then(() => app.run({ type: "set_layout", left_open: true }));
}
