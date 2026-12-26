import { authHeaders } from './api';

/**
 * The live-updates stream: one Server-Sent Events response from /api/v1/events, shared by every
 * listener. Read with fetch() rather than EventSource so the token goes in the Authorization header,
 * never in a URL. Reconnects with backoff (the server also ends streams when the token expires); until
 * then, the queries' own polling keeps data fresh. Events sent while disconnected are lost, so every
 * reconnect is followed by a `Resync` event (once the new stream lasts, if the one before ended at once).
 *
 * The tabs of a browser share one stream: over plain HTTP/1.1 a browser opens at most 6 connections to
 * the server, and a stream per tab would use them up. The tab holding the lease in localStorage opens
 * the stream and relays its events to the others over a BroadcastChannel. Web Locks would be simpler,
 * but browsers offer them only over HTTPS, and the default deployment is plain HTTP on the LAN.
 */

/** Polling interval for data that live events already keep fresh: it only matters while the stream is down. */
export const LIVE_FALLBACK_MS = 30_000;

type Handler = (data: unknown) => void;

const handlers = new Map<string, Set<Handler>>();

/** Calls `handler` for every `name` event until the returned function is called. */
export function onLiveEvent<T>(name: string, handler: (data: T) => void): () => void {
  const set = handlers.get(name) ?? new Set<Handler>();
  handlers.set(name, set);
  set.add(handler as Handler);
  return () => { set.delete(handler as Handler); };
}

function dispatch(block: string) {
  let name = 'message';
  const data: string[] = [];
  for (const line of block.split('\n')) {
    if (line.startsWith('event:')) name = line.slice(6).trim();
    else if (line.startsWith('data:')) data.push(line.slice(5).trimStart());
  }
  if (data.length === 0) return; // comments (keep-alive) only
  let payload: unknown;
  try { payload = JSON.parse(data.join('\n')); } catch { return; }
  handlers.get(name)?.forEach(h => h(payload));
}

/** No bytes for this long (the server sends a keep-alive every 15 s) means the connection is dead. */
const STALL_MS = 45_000;

async function readStream(body: ReadableStream<Uint8Array>, emit: (block: string) => void, onData: () => void) {
  const reader = body.getReader();
  const decoder = new TextDecoder();
  let buffer = '';
  for (;;) {
    const { value, done } = await reader.read();
    if (done) return;
    onData();
    buffer += decoder.decode(value, { stream: true }).replace(/\r\n?/g, '\n');
    let end;
    while ((end = buffer.indexOf('\n\n')) >= 0) {
      emit(buffer.slice(0, end));
      buffer = buffer.slice(end + 2);
    }
  }
}

const RETRY_MS = [1000, 2000, 5000, 10000, 30000];
/** A stream open at least this long counts as working and resets the backoff. One that the server ends
 * at once (e.g. for a token about to expire) keeps backing off instead of reconnecting every second. */
const HEALTHY_MS = 10_000;

const sleep = (ms: number, signal: AbortSignal) => new Promise<void>(resolve => {
  const t = setTimeout(resolve, ms);
  signal.addEventListener('abort', () => { clearTimeout(t); resolve(); }, { once: true });
});

/**
 * Opens the stream and keeps it open until the returned function is called. `emit` gets every event
 * block; `alive` is called whenever data arrives. With `resyncFirst` the first connection is followed by
 * a `Resync` too (events were missed before it).
 */
function openStream(emit: (block: string) => void, alive: () => void, resyncFirst: boolean): () => void {
  const abort = new AbortController();
  const { signal } = abort;
  void (async () => {
    let failures = 0;
    let connectedBefore = resyncFirst;
    let cutShort = false;
    while (!signal.aborted) {
      // Ends this attempt when the stream stalls; a frozen connection (e.g. a backgrounded phone) never errors
      const attempt = new AbortController();
      const stop = () => attempt.abort();
      signal.addEventListener('abort', stop, { once: true });
      let stall = setTimeout(stop, STALL_MS);
      const onData = () => { clearTimeout(stall); stall = setTimeout(stop, STALL_MS); alive(); };
      let settled: ReturnType<typeof setTimeout> | undefined;
      let opened = 0;
      try {
        // The token is read again on every attempt, so a renewed one is picked up
        const res = await fetch('/api/v1/events', { headers: { ...authHeaders(), Accept: 'text/event-stream' }, cache: 'no-store', signal: attempt.signal });
        if (!res.ok || !res.body) throw new Error(`HTTP ${res.status}`);
        const resync = () => emit('event: Resync\ndata: {}');
        // After a stream that ended at once, wait until this one lasts: where something between here and
        // the server cuts every stream, each retry would reload the whole page
        if (connectedBefore) { if (cutShort) settled = setTimeout(resync, HEALTHY_MS); else resync(); }
        connectedBefore = true;
        opened = Date.now();
        await readStream(res.body, emit, onData);
      } catch {
        // Unreachable, signed out, stalled or aborted: retry below unless aborted
      } finally {
        clearTimeout(stall);
        clearTimeout(settled);
        signal.removeEventListener('abort', stop);
      }
      if (signal.aborted) return;
      if (opened) {
        cutShort = Date.now() - opened < HEALTHY_MS;
        if (!cutShort) failures = 0;
      }
      await sleep(RETRY_MS[Math.min(failures++, RETRY_MS.length - 1)], signal);
    }
  })();
  return () => abort.abort();
}

const CHANNEL = 'live-events';
const LEASE_KEY = 'live-events-leader';
/** A lease not renewed for this long is free: its tab was closed without saying so, or hangs. */
const LEASE_MS = 40_000;
/** How often each tab checks the lease. The leader also renews it on every keep-alive (15 s), because
 * browsers slow timers in background tabs down to once a minute. */
const CHECK_MS = 5_000;
const TAB_ID = `${Date.now().toString(36)}-${Math.random().toString(36).slice(2)}`;

interface Lease { id: string; until: number }

function readLease(): Lease | null {
  try {
    const lease = JSON.parse(localStorage.getItem(LEASE_KEY) ?? 'null') as Lease | null;
    return typeof lease?.id === 'string' && typeof lease.until === 'number' ? lease : null;
  } catch { return null; }
}

/** False when localStorage can't be written; the tab then opens a stream of its own. */
function writeLease(lease: Lease | null): boolean {
  try {
    if (lease) localStorage.setItem(LEASE_KEY, JSON.stringify(lease));
    else localStorage.removeItem(LEASE_KEY);
    return true;
  } catch { return false; }
}

/** Receives live events until the returned function is called, through this tab's stream or another tab's. */
export function connectLiveEvents(): () => void {
  if (typeof BroadcastChannel === 'undefined') return openStream(dispatch, () => {}, false);
  const channel = new BroadcastChannel(CHANNEL);
  let closeStream: (() => void) | null = null;
  let followed = false;
  let stopped = false;
  // Only while this tab still holds the lease: a replaced leader must not take it back (check() stops its stream)
  const renew = () => { if (readLease()?.id === TAB_ID) writeLease({ id: TAB_ID, until: Date.now() + LEASE_MS }); };
  const relay = (block: string) => { dispatch(block); channel.postMessage(block); };

  const check = () => {
    if (stopped) return;
    const lease = readLease();
    const free = !lease || lease.id === TAB_ID || lease.until < Date.now();
    if (free) {
      const owned = writeLease({ id: TAB_ID, until: Date.now() + LEASE_MS });
      // Missed events while another tab led (or nobody did): resync once connected
      closeStream ??= owned ? openStream(relay, renew, followed) : openStream(dispatch, () => {}, followed);
    } else {
      // Two tabs can claim a free lease at once; the one that lost steps back here
      closeStream?.();
      closeStream = null;
      followed = true;
    }
  };
  channel.onmessage = (e: MessageEvent) => { if (!closeStream && typeof e.data === 'string') dispatch(e.data); };
  const release = () => {
    if (closeStream && readLease()?.id === TAB_ID) writeLease(null);
  };
  // A closed leader frees the lease: the others take over within a moment instead of after LEASE_MS
  const onStorage = (e: StorageEvent) => {
    if (e.key === LEASE_KEY && e.newValue === null) setTimeout(check, Math.random() * 500);
  };
  window.addEventListener('storage', onStorage);
  window.addEventListener('pagehide', release);
  check();
  const timer = setInterval(check, CHECK_MS);
  return () => {
    stopped = true;
    clearInterval(timer);
    window.removeEventListener('storage', onStorage);
    window.removeEventListener('pagehide', release);
    release();
    closeStream?.();
    channel.close();
  };
}
