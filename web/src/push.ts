// Opt-in Web Push client helpers (VAPID + PushManager + /api/push/*).
// Pure helpers (urlBase64ToUint8Array, pushSupportState) take explicit inputs so they are unit-testable in Node.

import { pairKey } from "./api.ts";

export type PushSupportState = "unsupported" | "insecure" | "ios-install-needed" | "denied" | "ready";

export interface PushEnv {
  isSecureContext: boolean;
  hasServiceWorker: boolean;
  hasPushManager: boolean;
  hasNotification: boolean;
  notificationPermission?: string;
  userAgent?: string;
  maxTouchPoints?: number;
  standalone?: boolean;
}

export interface PushConfig {
  vapid_public_key: string;
  subscribed: boolean;
  count: number;
}

export interface PushApiResult<T = object> {
  ok: boolean;
  data?: T;
  error?: string;
  status?: number;
  denied?: boolean;
}

export interface PushApiDeps {
  fetch?: typeof globalThis.fetch;
  getKey?: () => string | null;
}

export interface PushEnableDeps extends PushApiDeps {
  requestPermission?: () => Promise<NotificationPermission>;
  getPermission?: () => NotificationPermission;
  registerServiceWorker?: () => Promise<ServiceWorkerRegistration>;
}

export interface PushDisableDeps extends PushApiDeps {
  getRegistration?: () => Promise<ServiceWorkerRegistration | undefined>;
}

// Decodes base64url (with or without padding) into an ArrayBuffer-backed Uint8Array for PushManager.applicationServerKey.
export function urlBase64ToUint8Array(b64url: string): Uint8Array<ArrayBuffer> {
  const trimmed = b64url.trim();
  if (!trimmed || !/^[A-Za-z0-9\-_]+={0,2}$/.test(trimmed)) {
    throw new Error("Invalid base64url VAPID key");
  }
  const padLen = (4 - (trimmed.length % 4)) % 4;
  const b64 = (trimmed + "=".repeat(padLen)).replace(/-/g, "+").replace(/_/g, "/");
  let raw: string;
  if (typeof atob === "function") {
    raw = atob(b64);
  } else {
    raw = Buffer.from(b64, "base64").toString("binary");
  }
  const buf = new ArrayBuffer(raw.length);
  const out = new Uint8Array(buf);
  for (let i = 0; i < raw.length; i++) out[i] = raw.charCodeAt(i);
  return out;
}

// Byte-for-byte comparison between a PushSubscription's applicationServerKey and our decoded VAPID key.
export function applicationServerKeysEqual(
  existing: ArrayBuffer | ArrayBufferView | null | undefined,
  want: Uint8Array,
): boolean {
  if (!existing) return false;
  const got =
    existing instanceof ArrayBuffer
      ? new Uint8Array(existing)
      : new Uint8Array(existing.buffer, existing.byteOffset, existing.byteLength);
  if (got.length !== want.length) return false;
  for (let i = 0; i < want.length; i++) {
    if (got[i] !== want[i]) return false;
  }
  return true;
}

export function isIosUserAgent(ua: string, maxTouchPoints = 0): boolean {
  if (/iPhone|iPad|iPod/.test(ua)) return true;
  if (/\bMacintosh\b/.test(ua) && maxTouchPoints > 1) return true;
  return false;
}

// Determines whether Web Push can be enabled in the given browser environment.
export function pushSupportState(env: PushEnv): PushSupportState {
  if (!env.isSecureContext) return "insecure";
  if (isIosUserAgent(env.userAgent ?? "", env.maxTouchPoints ?? 0) && !env.standalone) {
    return "ios-install-needed";
  }
  if (!env.hasServiceWorker || !env.hasPushManager || !env.hasNotification) return "unsupported";
  if (env.notificationPermission === "denied") return "denied";
  return "ready";
}

export function currentPushEnv(): PushEnv {
  const nav = typeof navigator !== "undefined" ? navigator : undefined;
  const win = typeof window !== "undefined" ? window : undefined;
  const standalone =
    !!win?.matchMedia?.("(display-mode: standalone)")?.matches ||
    !!(nav as { standalone?: boolean } | undefined)?.standalone;
  const hasNotification = typeof Notification !== "undefined";
  return {
    isSecureContext: !!win?.isSecureContext,
    hasServiceWorker: !!(nav && "serviceWorker" in nav),
    hasPushManager: !!(win && "PushManager" in win),
    hasNotification,
    notificationPermission: hasNotification ? Notification.permission : undefined,
    userAgent: nav?.userAgent ?? "",
    maxTouchPoints: nav?.maxTouchPoints ?? 0,
    standalone,
  };
}

function authHeaders(getKey: () => string | null, withJson: boolean): Record<string, string> {
  const h: Record<string, string> = {};
  const k = getKey();
  if (k) h["X-Deckhand-Key"] = k;
  if (withJson) h["Content-Type"] = "application/json";
  return h;
}

async function readJsonSafe(r: Response): Promise<Record<string, unknown>> {
  try {
    const v = await r.json();
    return v && typeof v === "object" ? (v as Record<string, unknown>) : {};
  } catch {
    return {};
  }
}

export async function fetchPushConfig(deps: PushApiDeps = {}): Promise<PushApiResult<PushConfig>> {
  const f = deps.fetch ?? globalThis.fetch;
  const getKey = deps.getKey ?? pairKey;
  try {
    const r = await f("/api/push/config", {
      credentials: "same-origin",
      cache: "no-store",
      headers: authHeaders(getKey, false),
    });
    const body = await readJsonSafe(r);
    if (!r.ok) {
      return { ok: false, status: r.status, error: String(body.error ?? `Request failed (${r.status})`) };
    }
    if (typeof body.vapid_public_key !== "string" || !body.vapid_public_key) {
      return { ok: false, status: r.status, error: "Server returned an invalid push config" };
    }
    return {
      ok: true,
      status: r.status,
      data: {
        vapid_public_key: body.vapid_public_key,
        subscribed: !!body.subscribed,
        count: Number(body.count ?? 0),
      },
    };
  } catch {
    return { ok: false, error: "Could not reach Deckhand" };
  }
}

export async function subscribePushApi(
  sub: { endpoint: string; keys: { p256dh: string; auth: string } },
  deps: PushApiDeps = {},
): Promise<PushApiResult<{ subscribed: boolean; count: number }>> {
  const f = deps.fetch ?? globalThis.fetch;
  const getKey = deps.getKey ?? pairKey;
  try {
    const r = await f("/api/push/subscribe", {
      method: "POST",
      credentials: "same-origin",
      headers: authHeaders(getKey, true),
      body: JSON.stringify(sub),
    });
    const body = await readJsonSafe(r);
    if (!r.ok) {
      return { ok: false, status: r.status, error: String(body.error ?? `Subscribe failed (${r.status})`) };
    }
    return {
      ok: true,
      status: r.status,
      data: { subscribed: !!body.subscribed, count: Number(body.count ?? 0) },
    };
  } catch {
    return { ok: false, error: "Could not reach Deckhand" };
  }
}

export async function unsubscribePushApi(
  endpoint = "",
  deps: PushApiDeps = {},
): Promise<PushApiResult<{ removed: number; subscribed: boolean; count: number }>> {
  const f = deps.fetch ?? globalThis.fetch;
  const getKey = deps.getKey ?? pairKey;
  try {
    const r = await f("/api/push/unsubscribe", {
      method: "POST",
      credentials: "same-origin",
      headers: authHeaders(getKey, true),
      body: JSON.stringify({ endpoint }),
    });
    const body = await readJsonSafe(r);
    if (!r.ok) {
      return { ok: false, status: r.status, error: String(body.error ?? `Unsubscribe failed (${r.status})`) };
    }
    return {
      ok: true,
      status: r.status,
      data: {
        removed: Number(body.removed ?? 0),
        subscribed: !!body.subscribed,
        count: Number(body.count ?? 0),
      },
    };
  } catch {
    return { ok: false, error: "Could not reach Deckhand" };
  }
}

export async function sendTestPush(deps: PushApiDeps = {}): Promise<PushApiResult<{ queued: number }>> {
  const f = deps.fetch ?? globalThis.fetch;
  const getKey = deps.getKey ?? pairKey;
  try {
    const r = await f("/api/push/test", {
      method: "POST",
      credentials: "same-origin",
      headers: authHeaders(getKey, true),
      body: "{}",
    });
    const body = await readJsonSafe(r);
    if (!r.ok || body.ok === false) {
      return { ok: false, status: r.status, error: String(body.error ?? `Test push failed (${r.status})`) };
    }
    return { ok: true, status: r.status, data: { queued: Number(body.queued ?? 0) } };
  } catch {
    return { ok: false, error: "Could not reach Deckhand" };
  }
}

export async function enablePush(deps: PushEnableDeps = {}): Promise<PushApiResult<{ endpoint: string; count: number }>> {
  const getPermission = deps.getPermission ?? (() => Notification.permission);
  const requestPermission = deps.requestPermission ?? (() => Notification.requestPermission());
  let perm = getPermission();
  if (perm !== "granted") {
    try {
      perm = await requestPermission();
    } catch {
      return { ok: false, error: "Could not request notification permission" };
    }
  }
  if (perm !== "granted") {
    return {
      ok: false,
      denied: perm === "denied",
      error: perm === "denied" ? "Notification permission was denied" : "Notification permission was not granted",
    };
  }

  const cfg = await fetchPushConfig(deps);
  if (!cfg.ok || !cfg.data) return { ok: false, error: cfg.error ?? "Could not load push configuration" };

  let reg: ServiceWorkerRegistration;
  try {
    if (deps.registerServiceWorker) {
      reg = await deps.registerServiceWorker();
    } else {
      await navigator.serviceWorker.register("/sw.js", { scope: "/" });
      reg = await navigator.serviceWorker.ready;
    }
  } catch {
    return { ok: false, error: "Could not register the notification service worker" };
  }

  let wantKey: Uint8Array<ArrayBuffer>;
  try {
    wantKey = urlBase64ToUint8Array(cfg.data.vapid_public_key);
  } catch {
    return { ok: false, error: "Server returned an invalid VAPID public key" };
  }

  let sub: PushSubscription | null = null;
  try {
    sub = await reg.pushManager.getSubscription();
    if (sub) {
      const existingKey = sub.options?.applicationServerKey;
      if (existingKey && !applicationServerKeysEqual(existingKey, wantKey)) {
        await sub.unsubscribe().catch(() => {});
        sub = null;
      }
    }
    if (!sub) {
      sub = await reg.pushManager.subscribe({
        userVisibleOnly: true,
        applicationServerKey: wantKey,
      });
    }
  } catch {
    return { ok: false, error: "Browser could not create a push subscription" };
  }

  const json = sub.toJSON();
  const endpoint = json.endpoint ?? sub.endpoint ?? "";
  const p256dh = json.keys?.p256dh ?? "";
  const auth = json.keys?.auth ?? "";
  if (!endpoint || !p256dh || !auth) {
    return { ok: false, error: "Browser subscription is missing encryption keys" };
  }

  const saved = await subscribePushApi({ endpoint, keys: { p256dh, auth } }, deps);
  if (!saved.ok || !saved.data) return { ok: false, error: saved.error ?? "Could not save push subscription" };
  return { ok: true, data: { endpoint, count: saved.data.count } };
}

export async function disablePush(deps: PushDisableDeps = {}): Promise<PushApiResult<{ removed: number }>> {
  let endpoint = "";
  try {
    const reg = deps.getRegistration
      ? await deps.getRegistration()
      : typeof navigator !== "undefined" && "serviceWorker" in navigator
        ? await navigator.serviceWorker.getRegistration("/")
        : undefined;
    const sub = await reg?.pushManager?.getSubscription();
    if (sub) {
      endpoint = sub.endpoint ?? "";
      await sub.unsubscribe().catch(() => {});
    }
  } catch {
    // Still tell the server to remove this browser's subscription(s).
  }
  const res = await unsubscribePushApi(endpoint, deps);
  if (!res.ok || !res.data) return { ok: false, error: res.error ?? "Could not disable push notifications" };
  return { ok: true, data: { removed: res.data.removed } };
}
