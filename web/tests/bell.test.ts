// The bell in a browser (src/app/Bell.tsx): on a desktop its popover opens at its button (in the
// sidebar's bar), on a phone across the top; its push row says why the push setup can't be read.

import { test } from "node:test";
import assert from "node:assert/strict";
import { flush, loadBundle, makeApp, withDom } from "./fakedom.ts";

const EXPORTS = `export { Bell, bellAt } from "./Bell.tsx";`;

// A browser that can push (a secure page with a service worker, PushManager and Notification),
// whose /api/push/config answers with this; put back after.
async function withPush(config: { status: number; body: object }, run: () => Promise<void>) {
  const g = globalThis as any;
  const saved = { fetch: g.fetch, Notification: g.Notification, navigator: Object.getOwnPropertyDescriptor(g, "navigator") };
  g.window.isSecureContext = true;
  g.window.PushManager = class {};
  g.window.matchMedia = () => ({ matches: false });
  g.Notification = { permission: "default" };
  Object.defineProperty(g, "navigator", { configurable: true, value: { userAgent: "Mozilla/5.0 (Macintosh)", maxTouchPoints: 0, serviceWorker: { getRegistration: async () => undefined } } });
  g.fetch = async () => ({ ok: config.status < 400, status: config.status, json: async () => config.body, text: async () => JSON.stringify(config.body) });
  try {
    await run();
  } finally {
    g.fetch = saved.fetch;
    g.Notification = saved.Notification;
    if (saved.navigator) Object.defineProperty(g, "navigator", saved.navigator);
  }
}

test("the bell's popover opens at its button on a desktop, across the top on a phone", async () => {
  const bundle = await loadBundle(EXPORTS);
  await withDom(bundle, async ({ root }) => {
    for (const [phone, bell, left, top] of [
      [false, { x: 210, y: 48 }, "210px", "52px"],
      [false, true, undefined, undefined], // opened with no button (a key): the stylesheet's place
      [true, { x: 210, y: 48 }, undefined, undefined],
    ] as const) {
      const { app } = makeApp({ phone });
      app.overlay.bell = bell;
      bundle.render(bundle.h(bundle.AppCtx.Provider, { value: app }, bundle.h(bundle.Bell, {})), root as unknown as Element);
      await flush();
      const pop = root.one("bell-pop")!;
      assert.equal(pop.style.left || undefined, left, `phone ${phone}`); // unset: none, or cleared to ""
      assert.equal(pop.style.top || undefined, top, `phone ${phone}`);
    }
  });
});

test("the bell's place is its button's foot; across the 760 px line (a phone's width or a desktop's) the popover closes", async () => {
  const bundle = await loadBundle(EXPORTS);
  const btn = (r: object | null) => ({ currentTarget: r && { getBoundingClientRect: () => r } }) as unknown as MouseEvent;
  assert.deepEqual(bundle.bellAt(btn({ left: 210.4, bottom: 47.6 })), { x: 210, y: 48 });
  assert.equal(bundle.bellAt(btn(null)), true, "no button: the stylesheet's place");
  assert.equal(bundle.bellAt(), true);
  await withDom(bundle, async ({ root }) => {
    for (const [from, to] of [
      [false, true],
      [true, false],
    ]) {
      const { app } = makeApp({ phone: from });
      app.overlay.bell = { x: 210, y: 48 };
      const draw = async () => {
        bundle.render(bundle.h(bundle.AppCtx.Provider, { value: app }, bundle.h(bundle.Bell, {})), root as unknown as Element);
        await flush();
      };
      await draw();
      await draw();
      assert.deepEqual(app.overlay.bell, { x: 210, y: 48 }, "a redraw at the same width keeps it");
      app.phone = to;
      await draw();
      assert.equal(app.overlay.bell, false, `phone ${from} → ${to}: closed, never left at the old button's place`);
      bundle.render(null, root as unknown as Element);
    }
  });
});

test("the push row says why the push setup could not be read, and offers no Enable then", async () => {
  const bundle = await loadBundle(EXPORTS);
  await withDom(bundle, async ({ root }) => {
    await withPush({ status: 503, body: { error: "Web push is not set up on this Mac" } }, async () => {
      const { app } = makeApp();
      app.overlay.bell = true;
      bundle.render(bundle.h(bundle.AppCtx.Provider, { value: app }, bundle.h(bundle.Bell, {})), root as unknown as Element);
      await flush();
      await flush();
      const row = root.one("bell-push")!;
      assert.match(row.textContent, /Web push is not set up on this Mac/);
      assert.equal(row.find((el) => el.localName === "button"), null, "no Enable that would fail the same way");
    });
  });
});
