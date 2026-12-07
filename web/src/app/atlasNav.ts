import { atlasViewOf, type Store } from "../state.ts";

let cancelPending: (() => void) | null = null;

// Opens Atlas on desktop and focuses a specific pinned Atlas_View_Tab (e.g. "skills_rules").
// Handles cold start where `set_home` resolves BEFORE the state stream delivers `homeSession`
// and `tabs:<hid>`: waits for the view tab to appear via `store.subscribe`, sends `focus_tab`
// once, and cleans up (with a bounded timeout so an interrupted open never leaks a listener).
export async function openDesktopAtlasView(
  store: Pick<Store, "homeSession" | "tabs" | "subscribe">,
  run: (cmd: object) => Promise<{ ok?: boolean; created_id?: number }>,
  view: string,
  timeoutMs = 5000,
): Promise<boolean> {
  if (cancelPending) {
    cancelPending();
    cancelPending = null;
  }
  const findViewTab = () => {
    const hid = store.homeSession;
    return hid ? store.tabs(hid).find((t) => atlasViewOf(t) === view) : undefined;
  };
  const r = await run({ type: "set_home", open: true });
  if (r && r.ok === false && !r.created_id) return false;
  const now = findViewTab();
  if (now) {
    void run({ type: "focus_tab", tab_id: now.id });
    return true;
  }
  return new Promise<boolean>((resolve) => {
    let done = false;
    const finish = (ok: boolean) => {
      if (done) return;
      done = true;
      unsub();
      clearTimeout(timer);
      if (cancelPending === cancel) cancelPending = null;
      resolve(ok);
    };
    const cancel = () => finish(false);
    cancelPending = cancel;
    const tryFocus = () => {
      const tab = findViewTab();
      if (!tab) return;
      finish(true);
      void run({ type: "focus_tab", tab_id: tab.id });
    };
    const unsub = store.subscribe(tryFocus);
    const timer = setTimeout(() => finish(false), timeoutMs);
    tryFocus();
  });
}
