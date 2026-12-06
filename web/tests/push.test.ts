import { test } from "node:test";
import assert from "node:assert/strict";
import {
  applicationServerKeysEqual,
  disablePush,
  enablePush,
  fetchPushConfig,
  pushSupportState,
  sendTestPush,
  subscribePushApi,
  unsubscribePushApi,
  urlBase64ToUint8Array,
} from "../src/push.ts";

test("urlBase64ToUint8Array decodes unpadded and padded base64url VAPID keys", () => {
  // 65-byte uncompressed P-256 public key (0x04 || 64 bytes)
  const raw = new Uint8Array(65);
  raw[0] = 0x04;
  for (let i = 1; i < 65; i++) raw[i] = (i * 17) & 0xff;
  const b64url = Buffer.from(raw).toString("base64url");
  assert.ok(!b64url.includes("="), "unpadded base64url");

  const decoded = urlBase64ToUint8Array(b64url);
  assert.equal(decoded.length, 65);
  assert.deepEqual(Array.from(decoded), Array.from(raw));

  // Also accepts padded base64url and whitespace trimming
  const padded = b64url + "=".repeat((4 - (b64url.length % 4)) % 4);
  assert.deepEqual(Array.from(urlBase64ToUint8Array(`  ${padded}  `)), Array.from(raw));

  assert.throws(() => urlBase64ToUint8Array(""));
  assert.throws(() => urlBase64ToUint8Array("not+valid/base64url!"));
});

test("pushSupportState distinguishes insecure, iOS non-standalone, unsupported, denied, and ready", () => {
  assert.equal(
    pushSupportState({
      isSecureContext: false,
      hasServiceWorker: false,
      hasPushManager: false,
      hasNotification: false,
      userAgent: "Mozilla/5.0 (iPhone; CPU iPhone OS 17_0 like Mac OS X)",
      standalone: false,
    }),
    "insecure",
  );

  // iPhone Safari over HTTPS before Add to Home Screen
  assert.equal(
    pushSupportState({
      isSecureContext: true,
      hasServiceWorker: true,
      hasPushManager: false,
      hasNotification: false,
      userAgent: "Mozilla/5.0 (iPhone; CPU iPhone OS 17_4 like Mac OS X) AppleWebKit/605.1.15 Safari/604.1",
      standalone: false,
    }),
    "ios-install-needed",
  );

  // iPadOS desktop UA with touch points, not standalone
  assert.equal(
    pushSupportState({
      isSecureContext: true,
      hasServiceWorker: true,
      hasPushManager: false,
      hasNotification: false,
      userAgent: "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 Safari/605.1.15",
      maxTouchPoints: 5,
      standalone: false,
    }),
    "ios-install-needed",
  );

  // iPhone Home Screen standalone PWA with full push APIs
  assert.equal(
    pushSupportState({
      isSecureContext: true,
      hasServiceWorker: true,
      hasPushManager: true,
      hasNotification: true,
      notificationPermission: "default",
      userAgent: "Mozilla/5.0 (iPhone; CPU iPhone OS 17_4 like Mac OS X) AppleWebKit/605.1.15",
      standalone: true,
    }),
    "ready",
  );

  // Unsupported desktop browser
  assert.equal(
    pushSupportState({
      isSecureContext: true,
      hasServiceWorker: true,
      hasPushManager: false,
      hasNotification: true,
      userAgent: "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7)",
      maxTouchPoints: 0,
    }),
    "unsupported",
  );

  // Denied permission
  assert.equal(
    pushSupportState({
      isSecureContext: true,
      hasServiceWorker: true,
      hasPushManager: true,
      hasNotification: true,
      notificationPermission: "denied",
      userAgent: "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7)",
    }),
    "denied",
  );

  // Ready desktop browser
  assert.equal(
    pushSupportState({
      isSecureContext: true,
      hasServiceWorker: true,
      hasPushManager: true,
      hasNotification: true,
      notificationPermission: "granted",
      userAgent: "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7)",
    }),
    "ready",
  );
});

test("API helpers send paired browser credentials and X-Deckhand-Key header", async () => {
  const calls: { url: string; init: RequestInit }[] = [];
  const fakeKey = "a".repeat(64);
  const fakeFetch = (async (input: string | URL | Request, init?: RequestInit) => {
    const url = String(input);
    calls.push({ url, init: init ?? {} });
    if (url === "/api/push/config") {
      return new Response(JSON.stringify({ vapid_public_key: "B".repeat(87), subscribed: false, count: 0 }), { status: 200 });
    }
    if (url === "/api/push/subscribe") {
      return new Response(JSON.stringify({ ok: true, subscribed: true, count: 1 }), { status: 200 });
    }
    if (url === "/api/push/test") {
      return new Response(JSON.stringify({ ok: true, queued: 1, status: "queued" }), { status: 200 });
    }
    if (url === "/api/push/unsubscribe") {
      return new Response(JSON.stringify({ ok: true, removed: 1, subscribed: false, count: 0 }), { status: 200 });
    }
    return new Response(JSON.stringify({ error: "not found" }), { status: 404 });
  }) as typeof fetch;

  const deps = { fetch: fakeFetch, getKey: () => fakeKey };

  const cfg = await fetchPushConfig(deps);
  assert.equal(cfg.ok, true);
  assert.equal(cfg.data?.subscribed, false);
  assert.equal(calls[0].init.credentials, "same-origin");
  assert.equal((calls[0].init.headers as Record<string, string>)["X-Deckhand-Key"], fakeKey);

  const subRes = await subscribePushApi(
    { endpoint: "https://fcm.googleapis.com/fcm/send/1", keys: { p256dh: "p256", auth: "auth" } },
    deps,
  );
  assert.equal(subRes.ok, true);
  assert.equal(subRes.data?.count, 1);
  assert.equal(calls[1].init.method, "POST");
  assert.equal((calls[1].init.headers as Record<string, string>)["X-Deckhand-Key"], fakeKey);

  const testRes = await sendTestPush(deps);
  assert.equal(testRes.ok, true);
  assert.equal(testRes.data?.queued, 1);

  const unsubRes = await unsubscribePushApi("https://fcm.googleapis.com/fcm/send/1", deps);
  assert.equal(unsubRes.ok, true);
  assert.equal(unsubRes.data?.removed, 1);
});

test("enablePush and disablePush orchestrate permission, PushManager, and /api/push/*", async () => {
  const vapidRaw = new Uint8Array(65);
  vapidRaw[0] = 0x04;
  const vapidB64 = Buffer.from(vapidRaw).toString("base64url");

  const capturedKeys: Uint8Array[] = [];
  let unsubscribed = false;
  const fakeSub = {
    endpoint: "https://web.push.apple.com/sub-1",
    toJSON: () => ({
      endpoint: "https://web.push.apple.com/sub-1",
      keys: { p256dh: "p256key", auth: "authkey" },
    }),
    unsubscribe: async () => {
      unsubscribed = true;
      return true;
    },
  } as unknown as PushSubscription;

  let currentSub: PushSubscription | null = null;
  const fakeReg = {
    pushManager: {
      getSubscription: async () => currentSub,
      subscribe: async (opts: PushSubscriptionOptionsInit) => {
        capturedKeys.push(opts.applicationServerKey as Uint8Array);
        currentSub = fakeSub;
        return fakeSub;
      },
    },
  } as unknown as ServiceWorkerRegistration;

  const posted: { url: string; body: string }[] = [];
  const fakeFetch = (async (input: string | URL | Request, init?: RequestInit) => {
    const url = String(input);
    if (init?.body) posted.push({ url, body: String(init.body) });
    if (url === "/api/push/config") {
      return new Response(JSON.stringify({ vapid_public_key: vapidB64, subscribed: false, count: 0 }), { status: 200 });
    }
    if (url === "/api/push/subscribe") {
      return new Response(JSON.stringify({ ok: true, subscribed: true, count: 1 }), { status: 200 });
    }
    if (url === "/api/push/unsubscribe") {
      return new Response(JSON.stringify({ ok: true, removed: 1, subscribed: false, count: 0 }), { status: 200 });
    }
    return new Response("{}", { status: 500 });
  }) as typeof fetch;

  // Denied permission short-circuits without hitting /api/push/subscribe
  const denied = await enablePush({
    fetch: fakeFetch,
    getKey: () => "b".repeat(64),
    getPermission: () => "default",
    requestPermission: async () => "denied",
    registerServiceWorker: async () => fakeReg,
  });
  assert.equal(denied.ok, false);
  assert.equal(denied.denied, true);
  assert.equal(posted.length, 0);

  // Granted permission subscribes and posts keys to /api/push/subscribe
  const enabled = await enablePush({
    fetch: fakeFetch,
    getKey: () => "b".repeat(64),
    getPermission: () => "default",
    requestPermission: async () => "granted",
    registerServiceWorker: async () => fakeReg,
  });
  assert.equal(enabled.ok, true);
  assert.equal(enabled.data?.endpoint, "https://web.push.apple.com/sub-1");
  assert.equal(capturedKeys[0]?.length, 65);
  assert.equal(posted[0].url, "/api/push/subscribe");
  assert.equal(JSON.parse(posted[0].body).keys.p256dh, "p256key");

  // Disable unsubscribes browser PushSubscription and notifies /api/push/unsubscribe
  const disabled = await disablePush({
    fetch: fakeFetch,
    getKey: () => "b".repeat(64),
    getRegistration: async () => fakeReg,
  });
  assert.equal(disabled.ok, true);
  assert.equal(unsubscribed, true);
  assert.equal(posted[1].url, "/api/push/unsubscribe");
  assert.equal(JSON.parse(posted[1].body).endpoint, "https://web.push.apple.com/sub-1");
});

test("enablePush unsubscribes and re-subscribes when browser applicationServerKey differs from server VAPID key", async () => {
  const oldKey = new Uint8Array(65);
  oldKey[0] = 0x04;
  oldKey[1] = 0x11;
  const newKey = new Uint8Array(65);
  newKey[0] = 0x04;
  newKey[1] = 0x22;
  const newKeyB64 = Buffer.from(newKey).toString("base64url");

  assert.equal(applicationServerKeysEqual(oldKey.buffer, oldKey), true);
  assert.equal(applicationServerKeysEqual(oldKey.buffer, newKey), false);
  assert.equal(applicationServerKeysEqual(null, newKey), false);

  let oldUnsubscribed = false;
  let subscribeCalls = 0;
  const staleSub = {
    endpoint: "https://web.push.apple.com/stale",
    options: { applicationServerKey: oldKey.buffer },
    toJSON: () => ({ endpoint: "https://web.push.apple.com/stale", keys: { p256dh: "old", auth: "old" } }),
    unsubscribe: async () => {
      oldUnsubscribed = true;
      return true;
    },
  } as unknown as PushSubscription;

  const freshSub = {
    endpoint: "https://web.push.apple.com/fresh",
    options: { applicationServerKey: newKey.buffer },
    toJSON: () => ({ endpoint: "https://web.push.apple.com/fresh", keys: { p256dh: "newp256", auth: "newauth" } }),
    unsubscribe: async () => true,
  } as unknown as PushSubscription;

  const fakeReg = {
    pushManager: {
      getSubscription: async () => staleSub,
      subscribe: async () => {
        subscribeCalls += 1;
        return freshSub;
      },
    },
  } as unknown as ServiceWorkerRegistration;

  const fakeFetch = (async (input: string | URL | Request) => {
    const url = String(input);
    if (url === "/api/push/config") {
      return new Response(JSON.stringify({ vapid_public_key: newKeyB64, subscribed: false, count: 0 }), { status: 200 });
    }
    if (url === "/api/push/subscribe") {
      return new Response(JSON.stringify({ ok: true, subscribed: true, count: 1 }), { status: 200 });
    }
    return new Response("{}", { status: 500 });
  }) as typeof fetch;

  const res = await enablePush({
    fetch: fakeFetch,
    getKey: () => "c".repeat(64),
    getPermission: () => "granted",
    registerServiceWorker: async () => fakeReg,
  });
  assert.equal(res.ok, true);
  assert.equal(oldUnsubscribed, true, "stale subscription with old VAPID key was unsubscribed");
  assert.equal(subscribeCalls, 1, "created fresh subscription with current VAPID key");
  assert.equal(res.data?.endpoint, "https://web.push.apple.com/fresh");
});
