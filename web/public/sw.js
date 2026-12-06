// Deckhand push-only Service Worker.
// Intentionally registers NO fetch handler so live Deckhand assets, API calls, and auth cookies
// are never intercepted or cached stale.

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
  const url = typeof data.url === "string" && data.url.startsWith("/") ? data.url : "/#deck";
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
    event.notification.data && typeof event.notification.data.url === "string" && event.notification.data.url.startsWith("/")
      ? event.notification.data.url
      : "/#deck";
  const targetUrl = new URL(rawUrl, self.location.origin).href;
  event.waitUntil(
    self.clients.matchAll({ type: "window", includeUncontrolled: true }).then((clients) => {
      for (const client of clients) {
        try {
          if (new URL(client.url).origin !== self.location.origin) continue;
        } catch {
          continue;
        }
        const nav =
          typeof client.navigate === "function"
            ? client.navigate(targetUrl).catch(() => client)
            : Promise.resolve(client);
        return nav.then((c) => (c && typeof c.focus === "function" ? c.focus() : client.focus()));
      }
      return self.clients.openWindow(targetUrl);
    })
  );
});
