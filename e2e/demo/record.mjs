// Records the demo build's API responses; started by record.sh. The format is described in
// frontend/src/demo/index.ts, which plays them back.
import { writeFile } from 'node:fs/promises';
// The frontend's own rules for which site an icon is looked up for
import { asnToFaviconDomain, extractRootDomain } from '/utils.ts';

const MAIN = 'http://backend:8080';
const JOBS = 'http://backend-jobs:8080';
/** Can reach the icon services, and has a database of its own without the demo devices */
const ICONS = 'http://backend-icons:8080';
// /config-changes, /incidents and /ids/summary only take whole hours
const HOURS = [10 / 60, 1, 3, 6, 24, 168];
/** The seeded live connections change every 5 s */
const FRAME_MS = 5_000;
const FRAMES = 12;

const sleep = ms => new Promise(r => setTimeout(r, ms));

async function token(origin) {
  const res = await fetch(`${origin}/api/v1/auth/test-token`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ username: 'demo', role: 'admin' }),
  });
  return (await res.json()).token;
}
const tokens = { [MAIN]: await token(MAIN), [JOBS]: await token(JOBS) };

async function call(method, path, body, origin = MAIN) {
  const res = await fetch(`${origin}/api/v1${path}`, {
    method,
    headers: { Authorization: `Bearer ${tokens[origin]}`, 'Content-Type': 'application/json' },
    body: body && JSON.stringify(body),
  });
  if (!res.ok) throw new Error(`${method} ${path}: HTTP ${res.status} ${await res.text()}`);
  return res;
}

/** Each distinct body is stored once: most time ranges return the same seeded rows. */
const bodies = [];
const bodyIndex = new Map();
function store(text, body) {
  if (!bodyIndex.has(text)) bodyIndex.set(text, bodies.push(body) - 1);
  return bodyIndex.get(text);
}
const responses = {};

async function read(path, { origin = MAIN, method = 'GET', body } = {}) {
  const res = await call(method, path, body, origin);
  const entry = { at: Date.now(), body: null };
  const text = await res.text();
  const type = res.headers.get('Content-Type') ?? '';
  const file = res.headers.get('Content-Disposition');
  if (file) Object.assign(entry, { type, file });
  if (text) {
    // Files keep their exact text, the rest is stored as JSON
    entry.body = store(text, file ? text : JSON.parse(text));
  }
  return entry;
}

const value = entry => (entry.body === null ? null : bodies[entry.body]);

async function record(path, options) {
  const entry = await read(path, options);
  responses[path] = entry;
  return value(entry);
}

/** Every page of a paged endpoint as one; the server returns at most 200 items at a time. */
async function recordAll(path, origin = MAIN) {
  const items = [];
  const at = Date.now();
  for (let page = 1, total = 1; items.length < total; page++) {
    const result = await (await call('GET', `${path}${path.includes('?') ? '&' : '?'}page=${page}&pageSize=200`, undefined, origin)).json();
    if (result.items.length === 0 && items.length < result.total) throw new Error(`${path}: ${items.length} of ${result.total} items`);
    items.push(...result.items);
    total = result.total;
  }
  const body = { items, total: items.length, page: 1, pageSize: items.length };
  responses[path] = { at, body: store(JSON.stringify(body), body) };
  return body;
}

const query = params => {
  const p = new URLSearchParams(Object.entries(params).filter(([, v]) => v !== null && v !== undefined && v !== false).map(([k, v]) => [k, String(v)]));
  return p.size ? `?${p}` : '';
};
const each = async (values, fn) => { for (const v of values) await fn(v); };
const eachHours = fn => each(HOURS, fn);

// ── Content the seed leaves empty ──
const coreSwitch = (await (await call('GET', '/devices')).json()).find(d => d.name === 'Core Switch');
const inHours = h => new Date(Date.now() + h * 3_600_000).toISOString();
await each([
  { name: 'Device offline', eventType: 'DeviceOffline', channel: 'Email', cooldownMinutes: 15 },
  { name: 'Internet down', eventType: 'InternetDown', channel: 'Telegram', cooldownMinutes: 15 },
  { name: 'High CPU', eventType: 'HighCpu', channel: 'Webhook', threshold: 90, cooldownMinutes: 60 },
], rule => call('POST', '/alerts/rules', rule));
await call('POST', '/maintenance', { name: 'Switch firmware update', startsAt: inHours(30), endsAt: inHours(31), allDevices: false, deviceIds: [coreSwitch.id] });
await call('POST', '/ids/suppressions', { name: 'Work laptop VPN', ruleIds: ['vpn-tunnel'], clients: ['192.168.1.105'], reason: 'Company VPN' });
await each([
  { label: 'NAS', hostname: 'nas.home.arpa', checkType: 'Ping' },
  { label: 'Printer', hostname: 'printer.home.arpa', checkType: 'Ping' },
], async target => {
  const { id } = await (await call('POST', '/watchdog/targets', target)).json();
  await call('POST', `/watchdog/targets/${id}/check`, {});
});
await call('POST', '/reports/generate', {});

// ── Pages without parameters ──
await each([
  '/auth/oidc-config', '/auth/oidc-config/admin', '/users', '/api-keys',
  '/dashboard', '/dashboard/layout', '/issues', '/firmware', '/topology', '/latency/hosts', '/modules', '/maintenance',
  '/clients/icons', '/dns/client-names', '/traffic/geo/active',
  '/ids/rules', '/ids/rules/status', '/ids/rules/effective', '/ids/feeds', '/ids/settings', '/ids/suppressions',
  '/settings', '/settings/branding', '/shared-addresses', '/settings/monitoring-thresholds', '/reports/settings',
  '/alerts/rules', '/alerts/settings', '/alerts/notifications',
  '/unifi/config', '/unifi/devices', '/unifi/clients', '/unifi/networks', '/unifi/wifi/broadcasts',
  '/export/clients/csv', '/export/clients/json', '/export/audit/csv',
], path => record(path));
await recordAll('/audit');
await each([24, 168], hours => record(`/presence${query({ hours })}`));
await each(['tracked', 'all'], scope => each([24, 168, 720], hours => recordAll(`/presence/stays${query({ scope, hours })}`)));
// The demo has no sign-in, and everything in it can be opened
responses['/auth/status'] = { at: 0, body: bodies.push({ authEnabled: false, authenticated: true, username: null, role: 'admin', authority: null, clientId: null, oidcEnabled: false, localSignIn: false, account: null }) - 1 };
// The seeded countries and networks would come from this database, which the recorder can't download
responses['/settings/geoip'] = { at: Date.now(), body: bodies.push({ tokenSource: 'settings', databaseLoaded: true, databaseUpdatedAt: inHours(-48), downloadError: null }) - 1 };

// ── Devices ──
// UniFi devices have no page of their own
await each((await record('/devices')).filter(d => d.source !== 'UniFi'), async d => {
  const base = `/devices/${d.id}`;
  await each(['', '/issues', '/health', '/ports', '/vpn', '/routing', '/queues', '/config', '/tls', '/events?area=hardware'], p => record(base + p));
  // Asks the device itself, which the demo data doesn't have
  responses[`${base}/interface-lists`] = { at: 0, body: bodies.push(['all', 'LAN', 'WAN']) - 1 };
  const { ports } = value(responses[`${base}/ports`]);
  await eachHours(async hours => {
    await record(`${base}/health/history${query({ hours })}`);
    await record(`${base}/firewall/filter${query({ hours })}`);
    await each(ports ?? [], p => record(`${base}/ports/${encodeURIComponent(p.name)}/history${query({ hours })}`));
  });
});

// ── Time ranges ──
const hosts = value(responses['/latency/hosts']);
const clients = await record('/clients');
await each(clients, async c => {
  await record(`/clients/${c.id}`);
  await record(`/clients/${c.id}/sessions`);
  await each([5 / 60, 0.5, 1, 6, 24], hours => record(`/traffic/clients/${c.id}/timeseries${query({ hours })}`));
});
const domains = new Set();
await eachHours(async hours => {
  await each(hosts, h => record(`/latency/hosts/${h.id}${query({ hours })}`));
  await record(`/watchdog${query({ hours })}`);
  if (hours >= 1) await record(`/config-changes${query({ hours })}`);
  await each(await record(`/traffic/geo${query({ hours })}`), g => record(`/traffic/geo/${g.countryCode}${query({ hours })}`));

  await each([false, true], async externalOnly => {
    const q = query({ hours, externalOnly });
    await record(`/traffic/timeseries${q}`);
    await record(`/traffic/timeseries/talkers${q}`);
    const { applications } = await record(`/traffic/applications${q}`);
    await each(applications, async ({ application }) => {
      const name = encodeURIComponent(application).replace(/%2F/gi, '/');
      await record(`/traffic/applications/clients/${name}${q}`);
      await record(`/traffic/applications/destinations/${name}${q}`);
    });
    await each(clients, async c => {
      await record(`/traffic/clients/${c.id}/applications${q}`);
      await record(`/traffic/clients/${c.id}/activity${query({ hours, slots: 60, externalOnly })}`);
    });
  });

  await record(`/dns/query-types${query({ hours })}`);
  await each(['internet', 'local', 'all'], async scope => {
    await record(`/dns/stats${query({ hours, scope })}`);
    await recordAll(`/dns/queries${query({ hours, scope })}`);
    const top = await recordAll(`/dns/top-domains${query({ hours, scope })}`);
    top.items.forEach(d => domains.add(d.domain));
    const { items } = await record(`/dns/top-clients${query({ hours, scope })}`);
    await each(items, c => record(`/dns/client-domains${query({ hours, scope, client: c.clientIp })}`));
  });
  await each(domains, domain => record(`/dns/domain-clients${query({ hours, domain })}`));
});
await record('/dns/domain-info', { method: 'POST', body: { domains: [...domains].slice(0, 100) } });
await record('/dns/categories', { method: 'POST', body: { domains: [...domains] } });
await each([24, 168], async hours => {
  await each(['traffic/csv', 'traffic/json', 'latency/csv'], f => record(`/export/${f}${query({ hours })}`));
});
await each(await record('/reports'), r => record(`/reports/${r.id}`));

// ── What the background jobs found ──
const deadline = Date.now() + 120_000;
for (let last = -1; ;) {
  const { critical, warning } = await (await call('GET', '/incidents/summary', undefined, JOBS)).json();
  // Settled once two looks agree
  if (critical + warning > 0 && critical + warning === last) break;
  if (Date.now() > deadline) throw new Error('No problems appeared');
  last = critical + warning;
  await sleep(5_000);
}
const jobs = { origin: JOBS };
await record('/incidents/summary', jobs);
const problems = new Set();
const collect = p => { problems.add(p.id); p.children.forEach(collect); };
await each(HOURS.filter(h => h >= 1), hours => each(['open', 'resolved', 'all'], async status => {
  (await record(`/incidents${query({ status, hours })}`, jobs)).items.forEach(collect);
}));
await each(problems, id => record(`/incidents/${id}`, jobs));
await each([...HOURS.filter(h => h >= 1), 720], hours => record(`/ids/summary${query({ hours })}`, jobs));
await eachHours(async hours => {
  const { services } = await record(`/ids/services${query({ hours })}`, jobs);
  await each(services.filter(s => s.visitors > 0), s =>
    record(`/ids/services/visitors${query({ client: s.clientIp, protocol: s.protocol, port: s.port, hours })}`, jobs));
});
const { items: incidents } = await recordAll(`/ids/incidents${query({ hours: 720 })}`, JOBS);
await each(incidents, i => record(`/ids/incidents/${i.id}`, jobs));

// ── Live data: connections and findings as frames, log lines once ──
const frames = { '/connections/active': [], '/ids/live': [] };
for (let i = 0; i < FRAMES; i++) {
  await each(Object.keys(frames), async path => { frames[path].push((await read(path, jobs)).body); });
  await sleep(FRAME_MS);
}
await each(bodies[frames['/connections/active'][0]], c => record(`/traffic/classify${query({
  protocol: c.protocol, port: c.port, srcPort: c.sourcePort, ip: c.peerIp, hostname: c.domain, cnameTarget: c.cnameTarget, asName: c.asName, asDomain: c.asDomain,
})}`));
const { entries } = await (await call('GET', '/logs')).json();
const logs = entries.map(({ topics, message }) => ({ topics, message }));

// ── Icons of the apps, sites, networks and vendors in all of the above ──
const RESOLVED = new Set(['application', 'applications', 'topApplications', 'app', 'seriesNames', 'macVendor', 'vendor']);
const SITES = new Set(['domain', 'peerDomain', 'cnameTarget', 'asDomain', 'host', 'hostname']);
const NETWORKS = new Set(['asn', 'asName']);
// Not an address, and not a single-label local name
const SITE = /^(?=.*[a-z])[a-z0-9-]+(\.[a-z0-9-]+)+$/i;
const iconPaths = new Set();
const site = name => {
  if (!SITE.test(name)) return;
  for (const d of [name, extractRootDomain(name)]) iconPaths.add(`/icons/${encodeURIComponent(d)}`);
};
const findIcons = (value, key) => {
  if (Array.isArray(value)) value.forEach(v => findIcons(v, key));
  else if (value && typeof value === 'object') Object.entries(value).forEach(([k, v]) => findIcons(v, k));
  else if (typeof value !== 'string' || !value) return;
  // "@vpnApplications" and the like are groups in the IDS rules
  else if (RESOLVED.has(key) && !value.startsWith('@')) iconPaths.add(`/icons/resolve/${encodeURIComponent(value).replace(/%2F/gi, '/')}`);
  else if (SITES.has(key)) site(value);
  else if (NETWORKS.has(key)) site(asnToFaviconDomain(value) ?? '');
};
bodies.forEach(b => findIcons(b));
let icons = 0;
const queue = [...iconPaths];
// The backend fetches a few icons at a time anyway
await Promise.all(Array.from({ length: 4 }, async () => {
  for (let path; (path = queue.shift());) {
    const res = await fetch(`${ICONS}/api/v1${path}`);
    // No icon: the demo answers 404 as well
    if (res.status === 404) continue;
    if (!res.ok) throw new Error(`GET ${path}: HTTP ${res.status}`);
    // The demo serves it from its own origin: only ever an image
    const type = res.headers.get('Content-Type') ?? '';
    if (!type.startsWith('image/')) throw new Error(`GET ${path}: ${type || 'no type'}, not an image`);
    const data = Buffer.from(await res.arrayBuffer()).toString('base64');
    responses[path] = { at: 0, body: store(data, data), type, base64: true };
    icons++;
  }
}));
if (icons === 0) throw new Error('No icons found: backend-icons needs access to the internet');

// One body and one response per line keeps a new recording's diff readable
const lines = (open, items, close) => `${open}\n${items.join(',\n')}\n${close}`;
const out = `{
"frames":${JSON.stringify(frames)},
"logs":${lines('[', logs.map(l => JSON.stringify(l)), ']')},
"responses":${lines('{', Object.entries(responses).map(([k, v]) => `${JSON.stringify(k)}:${JSON.stringify(v)}`), '}')},
"bodies":${lines('[', bodies.map(b => JSON.stringify(b)), ']')}
}
`;
await writeFile(process.argv[2], out);
console.log(`${Object.keys(responses).length} responses (${icons} of ${iconPaths.size} icons), ${bodies.length} bodies, ${(out.length / 1e6).toFixed(1)} MB`);
