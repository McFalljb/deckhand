// Deckhand push-only Service Worker.
// Intentionally registers NO fetch handler so live Deckhand assets, API calls, and auth cookies
// are never intercepted or cached stale.

function safeSameOriginUrl(raw, origin) {
  const fallback = new URL("/#deck", origin).href;
  if (typeof raw !== "string" || !raw.startsWith("/") || raw.startsWith("//")) {
    return fallback;
  }
  try {
    const parsed = new URL(raw, origin);
    if (parsed.origin !== origin) return fallback;
    return parsed.href;
  } catch {
    return fallback;
  }
}

self.addEventListener("install", () => {
  self.skipWaiting();
});

self.addEventListener("activate", (event) => {
  event.waitUntil(self.clients.claim());
});

self.addEventListener("push", (event) => {
  let data = {};
  if (event.data) {
    try {
      const parsed = event.data.json();
      if (parsed && typeof parsed === "object") data = parsed;
    } catch {
      try {
        data = { body: event.data.text() };
      } catch {
        data = {};
      }
    }
  }
  const title = typeof data.title === "string" && data.title ? data.title : "Deckhand";
  const body = typeof data.body === "string" ? data.body : "";
  const tag = typeof data.tag === "string" && data.tag ? data.tag : "deckhand";
  const rawUrl = typeof data.url === "string" ? data.url : "/#deck";
  const safeHref = safeSameOriginUrl(rawUrl, self.location.origin);
  const url = safeHref.slice(self.location.origin.length) || "/#deck";
  event.waitUntil(
    self.registration.showNotification(title, {
      body,
      tag,
      icon: "/icon-192.png",
      badge: "/icon-192.png",
      data: { url },
    })
  );
});

self.addEventListener("notificationclick", (event) => {
  event.notification.close();
  const rawUrl =
    event.notification.data && typeof event.notification.data.url === "string"
      ? event.notification.data.url
      : "/#deck";
  const targetUrl = safeSameOriginUrl(rawUrl, self.location.origin);
  event.waitUntil(
    self.clients.matchAll({ type: "window", includeUncontrolled: true }).then((clients) => {
      for (const client of clients) {
        try {
          if (new URL(client.url).origin !== self.location.origin) continue;
        } catch {
          continue;
        }
        // The route already showing: navigating to the same URL fires no hashchange, so the page
        // is told instead (nav.ts SW_NAVIGATE) and shows it, closing its Atlas over it.
        const same = client.url === targetUrl;
        // Focus before navigating so browser user-activation isn't lost before focus() runs.
        return Promise.resolve(typeof client.focus === "function" ? client.focus() : client)
          .catch(() => client)
          .then((focused) => {
            const target = focused || client;
            if (same && typeof target.postMessage === "function") {
              target.postMessage({ type: "deckhand:navigate", url: targetUrl });
              return target;
            }
            if (typeof target.navigate === "function") {
              return target.navigate(targetUrl).catch(() => target);
            }
            return target;
          });
      }
      return self.clients.openWindow(targetUrl);
    })
  );
});
