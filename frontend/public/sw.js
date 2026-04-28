/// <reference lib="webworker" />

const CACHE_NAME = 'mikronet-v1';

// App shell files to precache (populated at build time by the build script,
// but we also cache on first load via the install event)
const APP_SHELL = [
    '/',
    '/manifest.json',
    '/favicon.svg',
    '/pwa-192x192.png',
    '/pwa-512x512.png',
];

// ── Install: precache app shell ──
self.addEventListener('install', (event) => {
    event.waitUntil(
        caches.open(CACHE_NAME).then((cache) => cache.addAll(APP_SHELL))
    );
    // Activate immediately — don't wait for existing tabs to close
    self.skipWaiting();
});

// ── Activate: clean old caches ──
self.addEventListener('activate', (event) => {
    event.waitUntil(
        caches.keys().then((keys) =>
            Promise.all(
                keys
                    .filter((key) => key !== CACHE_NAME)
                    .map((key) => caches.delete(key))
            )
        )
    );
    // Take control of all open clients immediately
    self.clients.claim();
});

// ── Fetch strategy ──
self.addEventListener('fetch', (event) => {
    const { request } = event;
    const url = new URL(request.url);

    // Skip non-GET requests
    if (request.method !== 'GET') return;

    // Skip cross-origin requests
    if (url.origin !== self.location.origin) return;

    // API calls: network-only (don't cache dynamic data)
    if (url.pathname.startsWith('/api/')) return;

    // Navigation requests (HTML): network-first, fall back to cached shell
    if (request.mode === 'navigate') {
        event.respondWith(
            fetch(request)
                .then((response) => {
                    // Cache the latest version of the page
                    const clone = response.clone();
                    caches.open(CACHE_NAME).then((cache) => cache.put(request, clone));
                    return response;
                })
                .catch(() => caches.match('/') || caches.match(request))
        );
        return;
    }

    // Static assets (JS, CSS, images, fonts): stale-while-revalidate
    event.respondWith(
        caches.match(request).then((cached) => {
            const fetchPromise = fetch(request)
                .then((response) => {
                    // Only cache successful responses
                    if (response.ok) {
                        const clone = response.clone();
                        caches.open(CACHE_NAME).then((cache) => cache.put(request, clone));
                    }
                    return response;
                })
                .catch(() => cached);

            // Return cached version immediately, update in background
            return cached || fetchPromise;
        })
    );
});
