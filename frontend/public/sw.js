/// <reference lib="webworker" />

const CACHE_NAME = 'mikronet-v2';
const API_CACHE_NAME = 'mikronet-api-v1';

// App shell files to precache
const APP_SHELL = [
    '/',
    '/manifest.json',
    '/favicon.svg',
    '/pwa-192x192.png',
    '/pwa-512x512.png',
];

// API endpoints to cache for offline dashboard access
const CACHEABLE_API = [
    '/api/v1/dashboard',
    '/api/v1/clients',
    '/api/v1/devices',
    '/api/v1/latency/hosts',
    '/api/v1/firmware',
];

// ── Install: precache app shell ──
self.addEventListener('install', (event) => {
    event.waitUntil(
        caches.open(CACHE_NAME).then((cache) => cache.addAll(APP_SHELL))
    );
    self.skipWaiting();
});

// ── Activate: clean old caches ──
self.addEventListener('activate', (event) => {
    event.waitUntil(
        caches.keys().then((keys) =>
            Promise.all(
                keys
                    .filter((key) => key !== CACHE_NAME && key !== API_CACHE_NAME)
                    .map((key) => caches.delete(key))
            )
        )
    );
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

    // Always hit the network so new deployments are detected
    if (url.pathname === '/version.json') return;

    // API calls: network-first with offline fallback for cacheable endpoints
    if (url.pathname.startsWith('/api/')) {
        const isCacheable = CACHEABLE_API.some((p) => url.pathname.startsWith(p));
        if (isCacheable) {
            event.respondWith(
                fetch(request)
                    .then((response) => {
                        if (response.ok) {
                            const clone = response.clone();
                            caches.open(API_CACHE_NAME).then((cache) => cache.put(request, clone));
                        }
                        return response;
                    })
                    .catch(() => caches.match(request))
            );
            return;
        }
        return;
    }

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
