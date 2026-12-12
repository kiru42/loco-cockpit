// cockpit-loco service worker: notifications and the offline view.
// Pages are network first: a page that answered is kept, so without network the last version of each page visited
// comes back. Static files are cache first. Writes are never cached: app.js queues offline ticks itself (outbox).
const PAGES = 'cockpit-loco-pages-v2';
const ASSETS = 'cockpit-loco-assets-v2';
const SHELL = [
  '/manifest.webmanifest',
  '/static/cockpit.css',
  '/static/night.css',
  '/static/bars.css',
  '/static/loco.css',
  '/static/icons.svg',
  '/static/app.js',
  '/static/icons/icon-192.png',
  '/static/icons/icon-logo-36.png',
];

self.addEventListener('install', (event) => {
  event.waitUntil(caches.open(ASSETS).then((c) => c.addAll(SHELL)).then(() => self.skipWaiting()));
});

self.addEventListener('activate', (event) => {
  event.waitUntil(
    caches
      .keys()
      .then((keys) => Promise.all(keys.filter((k) => ![PAGES, ASSETS].includes(k)).map((k) => caches.delete(k))))
      .then(() => self.clients.claim()),
  );
});

async function networkFirst(request) {
  const cache = await caches.open(PAGES);
  const key = new URL(request.url);
  key.hash = '';
  try {
    const response = await fetch(request);
    if (response.ok && response.type === 'basic' && !response.redirected) {
      await cache.put(key.href, response.clone());
    }
    return response;
  } catch {
    const cached = await cache.match(key.href);
    if (cached) return cached;
    return new Response('<!doctype html><meta charset="utf-8"><title>Hors ligne</title><p>Hors ligne : cette page n’a pas encore été vue sur cet appareil.</p>', {
      status: 503,
      headers: { 'Content-Type': 'text/html; charset=utf-8' },
    });
  }
}

async function cacheFirst(request) {
  const cache = await caches.open(ASSETS);
  const cached = await cache.match(request);
  if (cached) {
    fetch(request).then((r) => r.ok && cache.put(request, r)).catch(() => {});
    return cached;
  }
  const response = await fetch(request);
  if (response.ok) await cache.put(request, response.clone());
  return response;
}

self.addEventListener('fetch', (event) => {
  const request = event.request;
  const url = new URL(request.url);
  if (request.method !== 'GET' || url.origin !== self.location.origin || url.pathname === '/healthz') return;
  if (url.pathname.startsWith('/static/') || url.pathname === '/manifest.webmanifest') {
    event.respondWith(cacheFirst(request));
  } else if (request.mode === 'navigate') {
    event.respondWith(networkFirst(request));
  }
});

self.addEventListener('push', (event) => {
  let p = { title: 'Cockpit Loco', body: '', url: '/today', tag: 'cockpit' };
  try {
    p = { ...p, ...event.data.json() };
  } catch {
    // a push without JSON keeps the default text
  }
  event.waitUntil(self.registration.showNotification(p.title, { body: p.body, tag: p.tag, data: { url: p.url } }));
});

self.addEventListener('notificationclick', (event) => {
  event.notification.close();
  const url = event.notification.data?.url ?? '/today';
  event.waitUntil(
    self.clients.matchAll({ type: 'window', includeUncontrolled: true }).then((list) => {
      for (const c of list) {
        if ('focus' in c) {
          c.navigate(url);
          return c.focus();
        }
      }
      return self.clients.openWindow(url);
    }),
  );
});
