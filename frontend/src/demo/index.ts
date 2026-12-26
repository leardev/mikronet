/**
 * The demo build (DEMO=1): answers every /api/v1 request in the browser from recording.json, so it runs
 * from static files without a backend or database. e2e/demo/record.sh makes the recording.
 *
 * - `responses`: one per request path, with the time it was recorded and the index of its body.
 *   Timestamps are moved by the time passed since then, so the data always looks current.
 * - `frames`: bodies of the live endpoints, one per tick, played in a loop.
 * - `logs`: router log lines, one per tick, also in a loop.
 *
 * Icons are images: their bodies are base64, marked with `base64`.
 */
import { BASE } from '../api/http';
import type {
  ActiveConnectionDto, ClientDto, DnsDomainCategoryDto, DnsDomainInfoDto, DnsQueryDto, DnsTopDomainDto, IdsIncidentDto, Page, PresenceStayDto,
  TrafficByClientDto, TrafficDestinationDto, TrafficSearchResultDto, TrafficSummaryDto, UpdateStatusDto,
} from '../api/types';
import recordingUrl from './recording.json?url';

interface RecordedResponse { at: number; body: number | null; type?: string; file?: string; base64?: boolean }
interface Recording {
  responses: Record<string, RecordedResponse>;
  frames: Record<string, number[]>;
  logs: { topics: string; message: string }[];
  bodies: unknown[];
}
interface Candidate { params: URLSearchParams; response: RecordedResponse }
interface Demo { recording: Recording; byPath: Map<string, Candidate[]> }

const TICK_MS = 5_000;
const LOG_LINES = 200;
const READ_ONLY = "This is a demo, so changes aren't saved.";

/** Parameters the recording doesn't vary by: applied in {@link REFINE}, or only limiting the result */
const IGNORED = new Set(['page', 'pageSize', 'limit', 'search', 'q', 'from', 'to']);

async function load(realFetch: typeof fetch): Promise<Demo> {
  const res = await realFetch(recordingUrl);
  if (!res.ok) throw new Error(`HTTP ${res.status}`);
  const recording = await res.json() as Recording;
  const byPath = new Map<string, Candidate[]>();
  for (const [key, response] of Object.entries(recording.responses)) {
    const [path, search] = key.split('?');
    const name = decodeURIComponent(path);
    byPath.set(name, [...(byPath.get(name) ?? []), { params: new URLSearchParams(search), response }]);
  }
  return { recording, byPath };
}

/**
 * The recorded response with the most equal parameters, then the closest time range. A value that wasn't
 * recorded gets the first of the equally close ones: plausible data rather than an error.
 */
function closest(candidates: Candidate[], params: URLSearchParams): RecordedResponse {
  const distance = (c: Candidate) => {
    let d = 0;
    for (const name of new Set([...params.keys(), ...c.params.keys()])) {
      if (IGNORED.has(name)) continue;
      const [a, b] = [params.get(name), c.params.get(name)];
      if (name === 'hours' && a && b) d += Math.abs(Math.log(Number(a) / Number(b)));
      else if (a !== b) d += 100;
    }
    return d;
  };
  return candidates.reduce((best, c) => (distance(c) < distance(best) ? c : best)).response;
}

const TIMESTAMP = /\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d(?:\.\d+)?Z/g;

/** The body as text, with its timestamps moved to the present. */
function bodyText({ bodies }: Recording, { at, body }: RecordedResponse): string {
  if (body === null) return '';
  const content = bodies[body];
  const age = Date.now() - at;
  return (typeof content === 'string' ? content : JSON.stringify(content))
    .replace(TIMESTAMP, t => new Date(Date.parse(t) + age).toISOString());
}

/** The history charts' points are arrays that start with a time in epoch milliseconds. */
function shiftPoints(value: unknown, age: number): unknown {
  if (Array.isArray(value)) {
    return typeof value[0] === 'number' ? [value[0] + age, ...value.slice(1)] : value.map(v => shiftPoints(v, age));
  }
  if (value === null || typeof value !== 'object') return value;
  return Object.fromEntries(Object.entries(value).map(([k, v]) => [k, shiftPoints(v, age)]));
}

const contains = (term: string, ...values: (string | null | undefined)[]) =>
  values.some(v => v?.toLowerCase().includes(term.toLowerCase()));

function paged<T>(items: T[], params: URLSearchParams): Page<T> {
  const page = Number(params.get('page') ?? 1);
  const pageSize = Number(params.get('pageSize') ?? 50);
  return { items: items.slice((page - 1) * pageSize, page * pageSize), total: items.length, page, pageSize };
}

/** Search, filters and paging, which the server applies, by path. */
const REFINE: Record<string, (body: never, params: URLSearchParams) => unknown> = {
  '/clients': (clients: ClientDto[], p) => {
    const [search, source] = [p.get('search'), p.get('source')];
    return clients.filter(c =>
      (!search || contains(search, c.displayName, c.hostname, c.ipAddress, c.ipv6Address, c.macAddress, c.macVendor))
      && (!source || c.source === source));
  },
  '/connections/active': (connections: ActiveConnectionDto[], p) => {
    const clients = p.get('client')?.toLowerCase().split(',');
    return connections.filter(c =>
      (!clients || clients.includes(c.clientIp) || clients.includes(c.clientMac?.toLowerCase() ?? ''))
      && (p.get('activeOnly') !== 'true' || c.isActive)
      && (c.closedSeconds ?? 0) <= Number(p.get('maxClosedSeconds') ?? Infinity));
  },
  '/ids/incidents': ({ items }: Page<IdsIncidentDto>, p) => {
    const [hours, severity, rules, client, status, search] = ['hours', 'severity', 'rule', 'client', 'status', 'search'].map(n => p.get(n));
    const since = hours ? Date.now() - Number(hours) * 3_600_000 : 0;
    return paged(items.filter(i =>
      Date.parse(i.lastSeenAt) >= since
      && (!severity || i.severity === severity)
      && (!rules || rules.split(',').includes(i.ruleId))
      && (!client || [i.clientKey, i.clientIp, i.clientMac].includes(client))
      && (!status || i.isOpen === (status === 'open'))
      && (!p.has('unacknowledged') || !i.acknowledgedAt)
      && (!search || contains(search, i.title, i.detail, i.clientName, i.clientIp, i.peerIp, i.peerDomain))), p);
  },
  '/dns/queries': ({ items }: Page<DnsQueryDto>, p) => {
    const [client, domain, type] = ['client', 'domain', 'type'].map(n => p.get(n));
    return paged(items.filter(q =>
      (!client || q.clientIp === client) && (!domain || contains(domain, q.domain)) && (!type || q.queryType === type)), p);
  },
  '/dns/top-domains': ({ items }: Page<DnsTopDomainDto>, p) => paged(items.filter(d => contains(p.get('search') ?? '', d.domain)), p),
  '/presence/stays': ({ items }: Page<PresenceStayDto>, p) =>
    paged(items.filter(s => contains(p.get('search') ?? '', s.name, s.person, s.macAddress)), p),
  '/audit': ({ items }: Page<unknown>, p) => paged(items, p),
};

/** Searches the recorded destinations and clients of every application, like the server does in the database. */
function searchTraffic(demo: Demo, params: URLSearchParams): TrafficSearchResultDto {
  const q = params.get('q') ?? '';
  const read = <T,>(path: string) => {
    const candidates = demo.byPath.get(path);
    return candidates ? JSON.parse(bodyText(demo.recording, closest(candidates, params))) as T : undefined;
  };
  const summary = read<TrafficSummaryDto>('/traffic/applications');
  const found = (summary?.applications ?? []).flatMap(({ application, ...totals }) => {
    const all = read<TrafficDestinationDto[]>(`/traffic/applications/destinations/${application}`) ?? [];
    const clients = read<TrafficByClientDto[]>(`/traffic/applications/clients/${application}`) ?? [];
    if (contains(q, application)) return [{ application, ...totals, destinations: all, clients }];
    const destinations = all.filter(d => contains(q, d.domain, d.ip, d.asn));
    const sum = (rows: { txBytes: number; rxBytes: number }[]) =>
      rows.reduce((s, r) => ({ txBytes: s.txBytes + r.txBytes, rxBytes: s.rxBytes + r.rxBytes }), { txBytes: 0, rxBytes: 0 });
    if (destinations.length === 0) {
      const matching = clients.filter(c => contains(q, c.hostname, c.sourceIp));
      if (matching.length === 0) return [];
      const { txBytes, rxBytes } = sum(matching);
      return [{ application, txBytes, rxBytes, totalBytes: txBytes + rxBytes, destinations: all, clients: matching }];
    }
    const { txBytes, rxBytes } = sum(destinations);
    // The recording has no clients per destination: split the matching traffic like the application's
    const [tx, rx] = [txBytes / (totals.txBytes || 1), rxBytes / (totals.rxBytes || 1)];
    return [{
      application, txBytes, rxBytes, totalBytes: txBytes + rxBytes, destinations,
      clients: clients.map(c => ({ ...c, txBytes: Math.round(c.txBytes * tx), rxBytes: Math.round(c.rxBytes * rx) })),
    }];
  });
  const total = found.reduce((sum, a) => sum + a.totalBytes, 0);
  return { applications: found.map(a => ({ ...a, percentage: total ? Math.round(a.totalBytes / total * 1000) / 10 : 0 })) };
}

/** The log line of a tick: the same one whenever it is asked for. */
function logEntry({ logs }: Recording, tick: number) {
  const time = new Date(tick * TICK_MS);
  return { timestamp: time.toISOString(), time: time.toTimeString().slice(0, 8), ...logs[tick % logs.length] };
}

const currentTick = () => Math.floor(Date.now() / TICK_MS);

/** The live-updates stream: a log line per tick, until the request is aborted. */
function eventStream({ recording }: Demo, signal?: AbortSignal | null): Response {
  const encoder = new TextEncoder();
  let timer: ReturnType<typeof setInterval>;
  const body = new ReadableStream<Uint8Array>({
    start(controller) {
      const send = (text: string) => controller.enqueue(encoder.encode(`${text}\n\n`));
      send(': connected');
      let sent = currentTick();
      timer = setInterval(() => {
        const now = currentTick();
        // A background tab's timer runs late: the lines in between come with the next refetch
        if (now > sent) send(`event: RouterLog\ndata: ${JSON.stringify(logEntry(recording, now))}`);
        sent = now;
      }, 1_000);
      signal?.addEventListener('abort', () => { clearInterval(timer); controller.error(signal.reason); }, { once: true });
    },
    cancel() { clearInterval(timer); },
  });
  return new Response(body, { headers: { 'Content-Type': 'text/event-stream' } });
}

const refuse = (status: number, message: string) => new Response(message, { status, headers: { 'Content-Type': 'text/plain' } });

function respond(demo: Demo, method: string, url: URL, init?: RequestInit): Response {
  const { recording, byPath } = demo;
  const path = decodeURIComponent(url.pathname.slice(BASE.length));
  const params = url.searchParams;

  if (path === '/dns/categories' || path === '/dns/domain-info') {
    const { domains } = JSON.parse(init?.body as string) as { domains: string[] };
    const known = recording.bodies[recording.responses[path].body!] as Record<string, DnsDomainCategoryDto | DnsDomainInfoDto>;
    return Response.json(Object.fromEntries(domains.filter(d => d in known).map(d => [d, known[d]])));
  }
  if (method !== 'GET') return refuse(403, READ_ONLY);
  if (path === '/events') return eventStream(demo, init?.signal);
  if (path === '/traffic/search') return Response.json(searchTraffic(demo, params));
  if (path === '/settings/updates') {
    // The demo is redeployed with every release
    const currentVersion = __APP_VERSION__ === 'dev' ? null : __APP_VERSION__;
    const now = new Date().toISOString();
    return Response.json({
      enabled: true, status: 'current', currentVersion, commit: __GIT_HASH__, latestVersion: currentVersion,
      releasedAt: null, releaseUrl: null, checkedAt: now, error: null,
    } satisfies UpdateStatusDto);
  }
  if (path === '/logs') {
    const tick = currentTick();
    return Response.json({ entries: Array.from({ length: LOG_LINES }, (_, i) => logEntry(recording, tick - LOG_LINES + 1 + i)), connected: true });
  }

  const frames = recording.frames[path];
  const candidates = byPath.get(path);
  if (!frames && !candidates) return refuse(404, "The demo doesn't include this.");
  const response: RecordedResponse = frames ? { at: Date.now(), body: frames[currentTick() % frames.length] } : closest(candidates!, params);
  if (response.base64) {
    const bytes = Uint8Array.from(atob(recording.bodies[response.body!] as string), c => c.charCodeAt(0));
    return new Response(bytes, { headers: { 'Content-Type': response.type! } });
  }
  const text = bodyText(recording, response);
  if (!text) return new Response(null, { status: 204 });
  if (response.file) return new Response(text, { headers: { 'Content-Type': response.type!, 'Content-Disposition': response.file } });
  const body: unknown = JSON.parse(text);
  if (path.endsWith('/history')) return Response.json(shiftPoints(body, Date.now() - response.at));
  const refine = REFINE[path];
  return Response.json(refine ? refine(body as never, params) : body);
}

export function installDemo() {
  const realFetch = window.fetch.bind(window);
  let demo: Promise<Demo> | null = null;
  // A failed download is tried again with the next request
  const loaded = () => (demo ??= load(realFetch).catch(e => { demo = null; throw e; }));
  // The app only calls fetch() with a URL string
  window.fetch = async (input, init) => {
    const url = new URL(input instanceof Request ? input.url : input, window.location.origin);
    if (url.origin !== window.location.origin || !url.pathname.startsWith(`${BASE}/`)) return realFetch(input, init);
    const ready = await loaded();
    init?.signal?.throwIfAborted();
    return respond(ready, init?.method ?? 'GET', url, init);
  };
}
