// Load generator and report writer; started by run.sh.
//   load.mjs measure                 every endpoint on its own: numbers as JSON on stdout
//   load.mjs mix <seconds>           the same time for every endpoint, while run.sh records the flame graph
//   load.mjs report <results.json>   one run as Markdown
//   load.mjs compare <a> <b>         two runs as Markdown
import { readdirSync, readFileSync } from 'node:fs';

const API = 'http://backend:8080/api/v1';
const SECONDS = Number(process.env.PERF_SECONDS);
const CONCURRENCY = Number(process.env.PERF_CONCURRENCY);
/** Slow endpoints run longer than SECONDS: their median would jump around with fewer */
const MIN_REQUESTS = 12;

let token;
async function get(path) {
  const res = await fetch(API + path, { headers: { Authorization: `Bearer ${token}` } });
  const body = await res.arrayBuffer();
  if (!res.ok) throw new Error(`GET ${path}: HTTP ${res.status} ${Buffer.from(body).toString().slice(0, 300)}`);
  return body;
}
const json = async path => JSON.parse(Buffer.from(await get(path)).toString());

/** Name → path. The name is what runs are compared by, so it has no ids in it. */
async function endpoints() {
  const res = await fetch(`${API}/auth/test-token`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ username: 'perf', role: 'admin' }),
  });
  if (!res.ok) throw new Error(`test-token: HTTP ${res.status}`);
  token = (await res.json()).token;

  const router = (await json('/devices')).find(d => d.name === 'Main Router').id;
  // Ordered by address, not by the server's order, so every run picks the same one
  const client = (await json('/clients')).filter(c => c.ipAddress).sort((a, b) => (a.ipAddress < b.ipAddress ? -1 : 1))[0];
  const host = (await json('/latency/hosts')).sort((a, b) => (a.host < b.host ? -1 : 1))[0].id;
  const fixed = [
    '/auth/status', '/dashboard', '/devices', '/clients', '/topology', '/issues', '/logs', '/connections/active',
    '/latency/hosts', '/ids/incidents?hours=168', '/ids/summary?hours=168',
    '/presence?hours=168', '/presence/stays?scope=all&hours=168',
    '/traffic/classify?protocol=TCP&port=443&ip=203.0.113.7&hostname=www.netflix.com',
    '/traffic/applications?hours=1', '/traffic/applications?hours=24', '/traffic/applications?hours=168',
    '/traffic/timeseries?hours=24', '/traffic/timeseries?hours=168',
    '/traffic/timeseries/talkers?hours=24', '/traffic/timeseries/talkers?hours=168',
    '/traffic/applications/destinations/HTTPS?hours=24', '/traffic/applications/clients/HTTPS?hours=24',
    '/traffic/search?q=netflix&hours=24', '/traffic/geo?hours=24', '/traffic/geo/US?hours=24',
    '/dns/stats?hours=24', '/dns/stats?hours=168', '/dns/top-domains?hours=24', '/dns/top-domains?hours=168',
    '/dns/top-clients?hours=24', '/dns/queries?hours=24', '/dns/query-types?hours=24',
  ].map(p => [p, p]);
  const all = [
    ...fixed,
    ['/devices/{router}', `/devices/${router}`],
    ['/devices/{router}/health/history?hours=24', `/devices/${router}/health/history?hours=24`],
    ['/latency/hosts/{host}?hours=24', `/latency/hosts/${host}?hours=24`],
    ['/latency/hosts/{host}?hours=168', `/latency/hosts/${host}?hours=168`],
    ['/clients/{client}', `/clients/${client.id}`],
    ['/traffic/clients/{client}/applications?hours=24', `/traffic/clients/${client.id}/applications?hours=24`],
    ['/traffic/clients/{client}/timeseries?hours=24', `/traffic/clients/${client.id}/timeseries?hours=24`],
    ['/traffic/clients/{client}/activity?hours=24', `/traffic/clients/${client.id}/activity?hours=24&slots=60`],
    ['/dns/client-domains?client={client}&hours=24', `/dns/client-domains?client=${client.ipAddress}&hours=24`],
  ];
  const only = new RegExp(process.env.PERF_ONLY || '');
  const chosen = all.filter(([name]) => only.test(name));
  if (chosen.length === 0) throw new Error(`PERF_ONLY=${process.env.PERF_ONLY} matches no endpoint`);
  return chosen;
}

/** Requests `path` from CONCURRENCY loops until the time is up and `min` are done; returns each one's milliseconds. */
async function load(seconds, path, min = 0) {
  const times = [];
  const end = performance.now() + seconds * 1000;
  await Promise.all(Array.from({ length: CONCURRENCY }, async () => {
    while (performance.now() < end || times.length < min) {
      const start = performance.now();
      await get(path);
      times.push(performance.now() - start);
    }
  }));
  return times;
}

/** cpu.stat of a container; its place under the cgroup root depends on Docker's cgroup driver. */
function cpuStat(id) {
  const root = '/host-cgroup';
  const find = (dir, depth) => {
    let entries;
    try { entries = readdirSync(dir, { withFileTypes: true }).filter(e => e.isDirectory()); } catch { return null; }
    const hit = entries.find(e => e.name.includes(id));
    if (hit) return `${dir}/${hit.name}/cpu.stat`;
    if (depth === 0) return null;
    for (const e of entries) {
      const found = find(`${dir}/${e.name}`, depth - 1);
      if (found) return found;
    }
    return null;
  };
  const file = id && find(root, 5);
  if (!file) console.error(`No cgroup found for container ${id}: its CPU time is left out`);
  return () => (file ? Number(/usage_usec (\d+)/.exec(readFileSync(file, 'utf8'))[1]) / 1000 : null);
}

/** Measured with two runs of the same code */
const NOISE = 'The same code measured twice differs by up to about 6% in p50, 12% in CPU and 20% in p95: smaller changes mean nothing.';

const round = n => (n === null ? null : Number(n.toPrecision(4)));

async function measure() {
  const chosen = await endpoints();
  const cpu = { backend: cpuStat(process.env.BACKEND_ID), db: cpuStat(process.env.POSTGRES_ID) };
  const results = {};
  for (const [name, path] of chosen) {
    const asked = performance.now();
    const bytes = (await get(path)).byteLength;
    const first = round(performance.now() - asked);
    await load(0.3, path); // warm-up
    const before = [cpu.backend(), cpu.db()];
    const start = performance.now();
    const times = (await load(SECONDS, path, MIN_REQUESTS)).sort((a, b) => a - b);
    const elapsed = (performance.now() - start) / 1000;
    const after = [cpu.backend(), cpu.db()];
    // With too few requests a high percentile is just the slowest one
    const pct = p => (times.length * (1 - p) < 1 ? null : round(times[Math.min(times.length - 1, Math.floor(times.length * p))]));
    const perRequest = i => round(before[i] === null ? null : (after[i] - before[i]) / times.length);
    results[name] = {
      first, requests: times.length, rps: round(times.length / elapsed), p50: pct(0.5), p95: pct(0.95), p99: pct(0.99),
      backendCpuMs: perRequest(0), dbCpuMs: perRequest(1), bytes,
    };
    console.error(`${name}: p50 ${results[name].p50} ms, ${results[name].rps} req/s`);
  }
  console.log(JSON.stringify({
    commit: process.env.PERF_COMMIT, date: new Date().toISOString(), scale: Number(process.env.PERF_SCALE),
    seconds: SECONDS, concurrency: CONCURRENCY, only: process.env.PERF_ONLY || null,
    profileSeconds: Number(process.env.PERF_PROFILE_SECONDS), endpoints: results,
  }, null, 2));
}

async function mix(seconds) {
  const chosen = await endpoints();
  // The same time for each, not the same number of requests: those would mostly wait for the slow queries
  let requests = 0;
  for (const [, path] of chosen) requests += (await load(seconds / chosen.length, path)).length;
  console.error(`${requests} requests to ${chosen.length} endpoints`);
}

const read = file => JSON.parse(readFileSync(file, 'utf8'));
const cell = v => v ?? 'n/a';

const describe = run => `commit ${run.commit}, ${run.date.slice(0, 16)}Z`;

function report(file) {
  const run = read(file);
  console.log(`Scale ${run.scale}, ${describe(run)}. ${run.concurrency} requests at a time, ${run.seconds} s or more per endpoint, slowest first.\n`);
  console.log('CPU is per request. "First" is a single request before the others: many times slower than p50 can mean that the backend caches the answer, or that something was still cold. n/a: too few requests for that percentile.\n');
  console.log('| Endpoint | First ms | p50 ms | p95 ms | p99 ms | Requests | req/s | Backend CPU ms | DB CPU ms | Bytes |');
  console.log('| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |');
  for (const [name, r] of Object.entries(run.endpoints).sort((a, b) => b[1].p50 - a[1].p50)) {
    console.log(`| ${[name, r.first, r.p50, r.p95, r.p99, r.requests, r.rps, r.backendCpuMs, r.dbCpuMs, r.bytes].map(cell).join(' | ')} |`);
  }
}

function compare(fileA, fileB) {
  const [a, b] = [read(fileA), read(fileB)];
  const label = file => file.split('/').at(-2);
  console.log(`# ${label(fileA)} → ${label(fileB)}\n\n- ${label(fileA)}: ${describe(a)}\n- ${label(fileB)}: ${describe(b)}\n`);
  const settings = { PERF_SCALE: 'scale', PERF_SECONDS: 'seconds', PERF_CONCURRENCY: 'concurrency', PERF_ONLY: 'only', PERF_PROFILE_SECONDS: 'profileSeconds' };
  for (const [name, key] of Object.entries(settings)) {
    if (a[key] !== b[key]) console.log(`**Not comparable, flame graph included: ${name} is ${a[key] ?? 'not set'} in ${label(fileA)} and ${b[key] ?? 'not set'} in ${label(fileB)}.**\n`);
  }
  console.log(`Lower is better; biggest improvement of the median first. ${NOISE}\n`);
  const change = (x, y) => (x == null || y == null ? 'n/a' : `${x} → ${y}${x ? ` (${y >= x ? '+' : ''}${Math.round((y / x - 1) * 100)}%)` : ''}`);
  console.log('| Endpoint | p50 ms | p95 ms | Backend CPU ms | DB CPU ms |');
  console.log('| --- | ---: | ---: | ---: | ---: |');
  const rows = Object.entries(a.endpoints).filter(([name]) => b.endpoints[name]);
  const ratio = ([name, r]) => b.endpoints[name].p50 / r.p50;
  for (const [name, r] of rows.sort((x, y) => ratio(x) - ratio(y))) {
    const s = b.endpoints[name];
    console.log(`| ${name} | ${['p50', 'p95', 'backendCpuMs', 'dbCpuMs'].map(k => change(r[k], s[k])).join(' | ')} |`);
  }
  const list = (title, names) => names.length && console.log(`\n${title}\n${names.map(n => `- ${n}`).join('\n')}`);
  list(`Only in ${label(fileA)}:`, Object.keys(a.endpoints).filter(n => !b.endpoints[n]));
  list(`Only in ${label(fileB)}:`, Object.keys(b.endpoints).filter(n => !a.endpoints[n]));
  list('Response size differs by more than 10%, so this may not be the same work:',
    rows.filter(([n, r]) => Math.abs(b.endpoints[n].bytes / r.bytes - 1) > 0.1).map(([n, r]) => `${n}: ${r.bytes} → ${b.endpoints[n].bytes} bytes`));
}

const [mode, ...args] = process.argv.slice(2);
await { measure, mix: s => mix(Number(s)), report, compare }[mode](...args);
