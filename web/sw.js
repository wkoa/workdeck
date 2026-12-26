// SPDX-License-Identifier: MIT OR Apache-2.0
// Workdeck 1.0.0 PWA Service Worker — caches ONLY static app shell assets.
// Never caches /api/*, /ws/*, or non-GET requests.

const CACHE_NAME = 'workdeck-shell-v1.0.5';

const SHELL_ASSETS = [
  '/',
  '/styles.css',
  '/personal.css',
  '/app.js',
  '/personal.js',
  '/agent_thread.js',
  '/settings.js',
  '/manifest.webmanifest',
  '/icon.svg',
];

const SHELL_SET = new Set(SHELL_ASSETS);

self.addEventListener('install', (event) => {
  event.waitUntil(
    caches
      .open(CACHE_NAME)
      .then((cache) => cache.addAll(SHELL_ASSETS))
      .then(() => self.skipWaiting()),
  );
});

self.addEventListener('activate', (event) => {
  event.waitUntil(
    caches
      .keys()
      .then((keys) =>
        Promise.all(
          keys
            .filter((key) => key.startsWith('workdeck-shell-') && key !== CACHE_NAME)
            .map((key) => caches.delete(key)),
        ),
      )
      .then(() => self.clients.claim()),
  );
});

self.addEventListener('fetch', (event) => {
  const { request } = event;
  if (request.method !== 'GET') return;

  const url = new URL(request.url);
  if (url.origin !== self.location.origin) return;

  // Never cache dynamic API endpoints or WebSocket upgrades.
  if (
    url.pathname === '/api' ||
    url.pathname.startsWith('/api/') ||
    url.pathname === '/ws' ||
    url.pathname.startsWith('/ws/')
  ) {
    return;
  }

  const isNavigate = request.mode === 'navigate';
  const cacheKey = isNavigate ? '/' : url.pathname;
  if (!isNavigate && !SHELL_SET.has(cacheKey)) return;

  // Network-first for HTML navigation & shell assets with offline cache fallback.
  event.respondWith(
    fetch(request)
      .then((response) => {
        if (response && response.ok && response.type === 'basic') {
          const copy = response.clone();
          event.waitUntil(
            caches
              .open(CACHE_NAME)
              .then((cache) => cache.put(cacheKey, copy))
              .catch(() => {}),
          );
        }
        return response;
      })
      .catch(async () => {
        const cached = await caches.match(cacheKey);
        if (cached) return cached;
        return new Response('Workdeck is offline and the cached shell is unavailable.', {
          status: 503,
          statusText: 'Service Unavailable',
          headers: { 'Content-Type': 'text/plain; charset=utf-8' },
        });
      }),
  );
});
