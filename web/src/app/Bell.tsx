// The bell (src/ui_bell.odin): a popover with what happened, newest first, from
// notifications_list; a click goes to its session. The count comes from state
// (notifications.unread). At its foot, this browser's push notifications.

import { useEffect, useRef, useState } from "preact/hooks";
import { useApp, type Overlay } from "./ctx.ts";
import { Icon, StatusMark } from "./icons.tsx";
import { focusSession } from "./Sidebar.tsx";
import type { Mark } from "../status.ts";
import { currentPushEnv, disablePush, enablePush, fetchPushConfig, pushSupportState, sendTestPush, type PushSupportState } from "../push.ts";

interface Entry {
  id: number;
  time: string;
  kind: string; // finished, waiting, error, exited, job
  read: boolean;
  title: string;
  machine?: string;
  job_id?: string;
  status?: string;
  summary?: string;
  project?: string;
  session_id?: number;
  tab_id?: number;
}

const KIND_MARK: Record<string, Mark> = { finished: "done", waiting: "waiting", error: "error", exited: "exited", job: "done" };
const KIND_WORDS: Record<string, string> = { finished: "Finished", waiting: "Waiting for you", error: "Stopped with an error", exited: "Exited" };

function when(iso: string): string {
  const t = Date.parse(iso);
  if (!t) return "";
  const s = Math.max(0, (Date.now() - t) / 1000);
  if (s < 60) return "now";
  if (s < 3600) return Math.floor(s / 60) + "m";
  if (s < 86400) return Math.floor(s / 3600) + "h";
  return Math.floor(s / 86400) + "d";
}

// Where the bell's popover opens: at the foot of the button clicked (a desktop's sidebar bar).
export function bellAt(e?: MouseEvent): Overlay["bell"] {
  const r = (e?.currentTarget as HTMLElement | null)?.getBoundingClientRect?.();
  return r ? { x: Math.round(r.left), y: Math.round(r.bottom) } : true;
}

export function unreadCount(app: ReturnType<typeof useApp>): number {
  const n = app.store.sections.get("notifications");
  return Number(n?.notices?.unread ?? n?.unread ?? 0) || countUnread(n);
}

function countUnread(n: any): number {
  const items = n?.notices?.items;
  return Array.isArray(items) ? items.filter((x: any) => !x.read).length : 0;
}

export function Bell() {
  const app = useApp();
  const [items, setItems] = useState<Entry[] | null>(null);
  const version = app.store.sections.get("notifications");
  useEffect(() => {
    let live = true;
    app.link.run({ type: "notifications_list", limit: 40 }).then((r) => {
      if (live && r.ok) setItems((r.data?.notifications ?? []) as Entry[]);
    });
    return () => {
      live = false;
    };
  }, [version]);
  const close = () => app.setOverlay({ bell: false });
  // the window crossed the phone's width: the button it opened at is elsewhere now, so it closes
  const openedPhone = useRef(app.phone).current;
  useEffect(() => {
    if (app.phone !== openedPhone) close();
  }, [app.phone]);
  const at = !app.phone && typeof app.overlay.bell === "object" ? app.overlay.bell : null;
  return (
    <div class="scrim clear" onMouseDown={close}>
      <div class={"popover bell-pop" + (app.phone ? " phone" : "")} style={at ? { left: `${at.x}px`, top: `${at.y + 4}px`, right: "auto" } : undefined} role="dialog" aria-label="Notifications" onMouseDown={(e) => e.stopPropagation()}>
        <div class="pop-head">
          <span class="pop-title">Notifications</span>
          <span class="spacer" />
          <button type="button" class="link-btn" onClick={() => app.run({ type: "notifications_mark_read", all: true })}>
            Mark all read
          </button>
          <button type="button" class="link-btn" onClick={() => app.run({ type: "notifications_clear" })}>
            Clear
          </button>
        </div>
        <div class="bell-list">
          {items === null ? <p class="empty">Loading…</p> : items.length === 0 ? <p class="empty">Nothing yet. Finished, waiting and failed work shows here.</p> : null}
          {items?.map((x) => (
            <button
              type="button"
              class={"bell-row" + (x.read ? "" : " unread")}
              onClick={() => {
                close();
                app.run({ type: "notifications_mark_read", id: x.id });
                if (x.session_id && app.store.session(x.session_id)) focusSession(app, x.session_id, x.tab_id || undefined);
              }}
            >
              <span class="bell-mark">{x.job_id ? <Icon name="clock" size={14} /> : <StatusMark mark={KIND_MARK[x.kind] ?? "idle"} />}</span>
              <span class="bell-text">
                <span class="bell-title">{x.title}</span>
                <span class="bell-sub">
                  {x.job_id ? (x.status === "needs_you" ? "Job needs you" : x.status === "failed" ? "Job failed" : "Job finished") : KIND_WORDS[x.kind] ?? x.kind}
                  {x.project ? " · " + x.project : ""}
                  {x.machine ? " · " + x.machine : ""}
                  {x.summary ? " · " + x.summary : ""}
                </span>
              </span>
              <span class="when">{when(x.time)}</span>
            </button>
          ))}
        </div>
        <PushRow />
      </div>
    </div>
  );
}

const PUSH_HINT: Record<PushSupportState, string> = {
  ready: "Alerts on this device when an agent waits for you or hits an error.",
  insecure: "Push needs HTTPS: open Deckhand over HTTPS (for example, Tailscale Serve).",
  "ios-install-needed": "On iOS, add Deckhand to your Home Screen (Share › Add to Home Screen) and open it from there.",
  unsupported: "This browser has no Web Push.",
  denied: "Notifications are blocked for this site in the browser's settings.",
};

// Push notifications for this paired browser: Enable or Disable, and a test once enabled.
function PushRow() {
  const app = useApp();
  const [support, setSupport] = useState<PushSupportState>(() => pushSupportState(currentPushEnv()));
  const [on, setOn] = useState<boolean | null>(null); // null: still reading
  const [busy, setBusy] = useState(false);
  const [err, setErr] = useState(""); // the push setup could not be read: why
  useEffect(() => {
    if (support !== "ready") return;
    let live = true;
    (async () => {
      const cfg = await fetchPushConfig();
      if (!cfg.ok) {
        if (live) setErr(cfg.error ?? "Could not read the push setup");
        return;
      }
      let local = false;
      try {
        local = !!(await (await navigator.serviceWorker?.getRegistration?.("/"))?.pushManager?.getSubscription?.());
      } catch {}
      if (live) setOn(!!cfg.data?.subscribed && local);
    })();
    return () => {
      live = false;
    };
  }, []);
  const act = async (what: "toggle" | "test") => {
    setBusy(true);
    const r = what === "test" ? await sendTestPush() : on ? await disablePush() : await enablePush();
    setBusy(false);
    if (!r.ok) {
      if (r.denied) setSupport("denied");
      return app.toast(r.error ?? "That did not work", true);
    }
    if (what === "test") return app.toast("Test notification sent");
    setOn(!on);
    app.toast(on ? "Push notifications disabled" : "Push notifications enabled");
  };
  return (
    <div class="bell-push">
      <span class="bell-text">
        <span class="bell-title">Push notifications</span>
        <span class={"bell-sub" + (err ? " error-ink" : "")}>{err || PUSH_HINT[support]}</span>
      </span>
      {support === "ready" && !err ? (
        <>
          {on ? (
            <button type="button" class="btn small" disabled={busy} onClick={() => act("test")}>
              Test
            </button>
          ) : null}
          <button type="button" class={"btn small" + (on ? "" : " primary")} disabled={busy || on === null} onClick={() => act("toggle")}>
            {on ? "Disable" : "Enable"}
          </button>
        </>
      ) : null}
    </div>
  );
}
