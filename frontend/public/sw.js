/* OneBrain service worker: shows Web Push notifications and opens the chat
   they belong to. It caches nothing, so the app always loads fresh. */
self.addEventListener('install', () => self.skipWaiting());
self.addEventListener('activate', (event) => event.waitUntil(self.clients.claim()));

self.addEventListener('push', (event) => {
  let data = {};
  try {
    data = event.data ? event.data.json() : {};
  } catch {
    data = { body: event.data ? event.data.text() : '' };
  }
  const title = data.title || 'OneBrain';
  event.waitUntil(
    self.registration.showNotification(title, {
      body: data.body || '',
      tag: data.tag || undefined,
      icon: '/logos/onebrain-logo.png',
      badge: '/logos/onebrain-logo.png',
      data: { sessionId: data.session_id || null },
    }),
  );
});

self.addEventListener('notificationclick', (event) => {
  event.notification.close();
  const sessionId = event.notification.data && event.notification.data.sessionId;
  event.waitUntil(
    self.clients.matchAll({ type: 'window', includeUncontrolled: true }).then((windows) => {
      const open = windows[0];
      if (open) {
        if (sessionId) open.postMessage({ type: 'onebrain:navigate-session', sessionId });
        return open.focus();
      }
      return self.clients.openWindow(sessionId ? `/?session=${encodeURIComponent(sessionId)}` : '/');
    }),
  );
});
