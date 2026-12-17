/// <reference lib="webworker" />

// Bumping the name makes `activate` delete every older cache, including the API cache of v2
const CACHE_NAME = 'mikronet-v3';

// The app is the same index.html for every route, so it is stored once, under '/'. Nothing else is:
// API data would outlive the session, and the hashed JS/CSS files stay in the HTTP cache (30 days,
// immutable), which also serves them offline.
const SHELL = '/';

self.addEventListener('install', (event) => {
    event.waitUntil(caches.open(CACHE_NAME).then((cache) => cache.add(SHELL)));
    self.skipWaiting();
});

// ── Activate: drop every cache of older versions ──
self.addEventListener('activate', (event) => {
    event.waitUntil(
        caches.keys()
            .then((keys) => Promise.all(keys.filter((key) => key !== CACHE_NAME).map((key) => caches.delete(key))))
            .then(() => self.clients.claim())
    );
});

// ── Page loads: network first, so a new deployment is used at once; the stored app only offline ──
self.addEventListener('fetch', (event) => {
    const { request } = event;
    const url = new URL(request.url);

    // Only top-level pages of the app. Frames (the hidden sign-in renewal page, silent-renew.html)
    // must not replace the stored app, and the sign-in callback URL with its one-time code is never
    // stored: the page is always stored under '/'.
    if (request.mode !== 'navigate' || request.destination !== 'document') return;
    if (url.origin !== self.location.origin || url.pathname.startsWith('/api/') || url.pathname === '/silent-renew.html') return;

    event.respondWith(
        fetch(request)
            .then((response) => {
                // Only the app itself: /version.json or a JS file opened in a tab must not replace it
                if (response.ok && response.headers.get('content-type')?.startsWith('text/html')) {
                    const copy = response.clone();
                    event.waitUntil(
                        caches.open(CACHE_NAME).then((cache) => cache.put(SHELL, copy)).catch(() => { /* quota: keep the old copy */ })
                    );
                }
                return response;
            })
            .catch(() => caches.match(SHELL).then((cached) => cached || Response.error()))
    );
});
