import { test } from "node:test";
import assert from "node:assert/strict";
import fc from "fast-check";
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

function makeKey(seed: number): Uint8Array<ArrayBuffer> {
  const raw = new Uint8Array(65);
  raw[0] = 0x04;
  for (let i = 1; i < 65; i++) raw[i] = (i * 17 + seed) & 0xff;
  return raw;
}

function makeFakeSub(endpoint: string, p256dh: string, auth: string, appKey?: Uint8Array) {
  let unsubscribed = false;
  const sub = {
    endpoint,
    options: appKey ? { applicationServerKey: appKey.buffer } : undefined,
    toJSON: () => ({ endpoint, keys: { p256dh, auth } }),
    unsubscribe: async () => {
      unsubscribed = true;
      return true;
    },
  } as unknown as PushSubscription;
  return { sub, wasUnsubscribed: () => unsubscribed };
}

function makePushEnv(opts: { vapidB64: string; existing?: PushSubscription | null; nextSub?: PushSubscription }) {
  const calls: Array<{ url: string; init: RequestInit }> = [];
  const capturedKeys: Uint8Array[] = [];
  let currentSub: PushSubscription | null = opts.existing ?? null;
  let subscribeCalls = 0;

  const reg = {
    pushManager: {
      getSubscription: async () => currentSub,
      subscribe: async (subOpts: PushSubscriptionOptionsInit) => {
        subscribeCalls++;
        capturedKeys.push(subOpts.applicationServerKey as Uint8Array);
        currentSub = opts.nextSub!;
        return currentSub;
      },
    },
  } as unknown as ServiceWorkerRegistration;

  const responses: Record<string, object> = {
    "/api/push/config": { vapid_public_key: opts.vapidB64, subscribed: false, count: 0 },
    "/api/push/subscribe": { ok: true, subscribed: true, count: 1 },
    "/api/push/test": { ok: true, queued: 1, status: "queued" },
    "/api/push/unsubscribe": { ok: true, removed: 1, subscribed: false, count: 0 },
  };
  const fakeFetch = (async (input: string | URL | Request, init?: RequestInit) => {
    const url = String(input);
    calls.push({ url, init: init ?? {} });
    const body = responses[url];
    return new Response(JSON.stringify(body ?? { error: "not found" }), { status: body ? 200 : 404 });
  }) as typeof fetch;

  return {
    calls,
    capturedKeys,
    reg,
    fetch: fakeFetch,
    subscribeCalls: () => subscribeCalls,
    posted: () => calls.filter((c) => c.init.body != null).map((c) => ({ url: c.url, body: JSON.parse(String(c.init.body)) })),
  };
}

test("urlBase64ToUint8Array round-trips arbitrary bytes (padded/unpadded/trimmed) and rejects invalid input", () => {
  const raw = makeKey(0);
  const b64url = Buffer.from(raw).toString("base64url");
  assert.ok(!b64url.includes("="), "unpadded base64url");
  assert.deepEqual([...urlBase64ToUint8Array(b64url)], [...raw]);

  fc.assert(
    fc.property(fc.uint8Array({ minLength: 1, maxLength: 96 }), fc.boolean(), fc.boolean(), (bytes, pad, wrapWs) => {
      let s = Buffer.from(bytes).toString("base64url");
      if (pad) s += "=".repeat((4 - (s.length % 4)) % 4);
      if (wrapWs) s = `  ${s}  `;
      assert.deepEqual([...urlBase64ToUint8Array(s)], [...bytes]);
    }),
    { numRuns: 40 },
  );

  for (const bad of ["", "not+valid/base64url!"]) assert.throws(() => urlBase64ToUint8Array(bad));
});

test("pushSupportState classifies insecure, iOS non-standalone, unsupported, denied, and ready environments", () => {
  const macUa = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7)";
  const iphoneUa = "Mozilla/5.0 (iPhone; CPU iPhone OS 17_4 like Mac OS X) AppleWebKit/605.1.15";
  const cases: Array<[string, Parameters<typeof pushSupportState>[0], ReturnType<typeof pushSupportState>]> = [
    ["insecure", { isSecureContext: false, hasServiceWorker: false, hasPushManager: false, hasNotification: false, userAgent: iphoneUa, standalone: false }, "insecure"],
    ["iPhone non-standalone", { isSecureContext: true, hasServiceWorker: true, hasPushManager: false, hasNotification: false, userAgent: iphoneUa, standalone: false }, "ios-install-needed"],
    ["iPadOS desktop UA", { isSecureContext: true, hasServiceWorker: true, hasPushManager: false, hasNotification: false, userAgent: macUa, maxTouchPoints: 5, standalone: false }, "ios-install-needed"],
    ["iPhone standalone PWA", { isSecureContext: true, hasServiceWorker: true, hasPushManager: true, hasNotification: true, notificationPermission: "default", userAgent: iphoneUa, standalone: true }, "ready"],
    ["unsupported desktop", { isSecureContext: true, hasServiceWorker: true, hasPushManager: false, hasNotification: true, userAgent: macUa, maxTouchPoints: 0 }, "unsupported"],
    ["denied", { isSecureContext: true, hasServiceWorker: true, hasPushManager: true, hasNotification: true, notificationPermission: "denied", userAgent: macUa }, "denied"],
    ["ready desktop", { isSecureContext: true, hasServiceWorker: true, hasPushManager: true, hasNotification: true, notificationPermission: "granted", userAgent: macUa }, "ready"],
  ];
  for (const [label, input, want] of cases) assert.equal(pushSupportState(input), want, label);
});

test("push API helpers send paired browser credentials and X-Deckhand-Key header", async () => {
  const fakeKey = "a".repeat(64);
  const env = makePushEnv({ vapidB64: "B".repeat(87) });
  const deps = { fetch: env.fetch, getKey: () => fakeKey };

  const cfg = await fetchPushConfig(deps);
  assert.equal(cfg.ok, true);
  assert.equal(cfg.data?.subscribed, false);

  const subRes = await subscribePushApi({ endpoint: "https://fcm.googleapis.com/fcm/send/1", keys: { p256dh: "p256", auth: "auth" } }, deps);
  assert.equal(subRes.ok, true);
  assert.equal(subRes.data?.count, 1);
  assert.equal(env.calls[1].init.method, "POST");

  const testRes = await sendTestPush(deps);
  assert.equal(testRes.ok, true);
  assert.equal(testRes.data?.queued, 1);

  const unsubRes = await unsubscribePushApi("https://fcm.googleapis.com/fcm/send/1", deps);
  assert.equal(unsubRes.ok, true);
  assert.equal(unsubRes.data?.removed, 1);

  for (const c of env.calls) {
    assert.equal(c.init.credentials, "same-origin", c.url);
    assert.equal((c.init.headers as Record<string, string>)["X-Deckhand-Key"], fakeKey, c.url);
  }
});

test("enablePush/disablePush orchestrate permission, PushManager, key rotation, and /api/push/*", async () => {
  const oldKey = makeKey(0x11);
  const newKey = makeKey(0x22);
  const newKeyB64 = Buffer.from(newKey).toString("base64url");

  assert.equal(applicationServerKeysEqual(oldKey.buffer, oldKey), true);
  assert.equal(applicationServerKeysEqual(oldKey.buffer, newKey), false);
  assert.equal(applicationServerKeysEqual(null, newKey), false);

  // Denied permission short-circuits; granted subscribes; disable unsubscribes.
  const sub1 = makeFakeSub("https://web.push.apple.com/sub-1", "p256key", "authkey");
  const env1 = makePushEnv({ vapidB64: newKeyB64, nextSub: sub1.sub });
  const denied = await enablePush({
    fetch: env1.fetch, getKey: () => "b".repeat(64), getPermission: () => "default",
    requestPermission: async () => "denied", registerServiceWorker: async () => env1.reg,
  });
  assert.equal(denied.ok, false);
  assert.equal(denied.denied, true);
  assert.equal(env1.posted().length, 0);

  const enabled = await enablePush({
    fetch: env1.fetch, getKey: () => "b".repeat(64), getPermission: () => "default",
    requestPermission: async () => "granted", registerServiceWorker: async () => env1.reg,
  });
  assert.equal(enabled.ok, true);
  assert.equal(enabled.data?.endpoint, "https://web.push.apple.com/sub-1");
  assert.equal(env1.capturedKeys[0]?.length, 65);
  assert.deepEqual(env1.posted()[0], { url: "/api/push/subscribe", body: { endpoint: "https://web.push.apple.com/sub-1", keys: { p256dh: "p256key", auth: "authkey" } } });

  const disabled = await disablePush({ fetch: env1.fetch, getKey: () => "b".repeat(64), getRegistration: async () => env1.reg });
  assert.equal(disabled.ok, true);
  assert.equal(sub1.wasUnsubscribed(), true);
  assert.deepEqual(env1.posted()[1], { url: "/api/push/unsubscribe", body: { endpoint: "https://web.push.apple.com/sub-1" } });

  // Stale subscription whose applicationServerKey differs from server VAPID key is replaced.
  const stale = makeFakeSub("https://web.push.apple.com/stale", "old", "old", oldKey);
  const fresh = makeFakeSub("https://web.push.apple.com/fresh", "newp256", "newauth", newKey);
  const env2 = makePushEnv({ vapidB64: newKeyB64, existing: stale.sub, nextSub: fresh.sub });
  const rotated = await enablePush({ fetch: env2.fetch, getKey: () => "c".repeat(64), getPermission: () => "granted", registerServiceWorker: async () => env2.reg });
  assert.equal(rotated.ok, true);
  assert.equal(stale.wasUnsubscribed(), true, "stale subscription unsubscribed");
  assert.equal(env2.subscribeCalls(), 1, "created fresh subscription with current VAPID key");
  assert.equal(rotated.data?.endpoint, "https://web.push.apple.com/fresh");
});
