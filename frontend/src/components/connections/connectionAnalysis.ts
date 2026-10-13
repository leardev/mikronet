import type { ActiveConnectionDto } from '../../api';

/**
 * Pure analysis over the live connection snapshot: breakdowns for the insight cards and
 * heuristic detections. Everything here works on the payload the Connections page already
 * polls, so it costs no extra API calls and always agrees with the table underneath.
 */

/** Stable identity for a client across all of its addresses (MAC is the backend merge key). */
export function clientKey(c: ActiveConnectionDto): string {
  return c.clientMac?.toUpperCase() ?? c.clientIp;
}

export function clientLabel(c: ActiveConnectionDto): string {
  return c.clientName ?? c.clientIp;
}

// ── Address classification ──

function parseIpv4(ip: string): number[] | null {
  const parts = ip.split('.');
  if (parts.length !== 4) return null;
  const octets = parts.map(Number);
  return octets.every(o => Number.isInteger(o) && o >= 0 && o <= 255) ? octets : null;
}

export function isIpv6(ip: string): boolean {
  return ip.includes(':');
}

/**
 * True for addresses routed on the public internet. Private, CGNAT, loopback, link-local,
 * ULA and multicast ranges are all "local" — a risky port between two LAN hosts is normal.
 */
export function isPublicIp(ip: string): boolean {
  if (isIpv6(ip)) {
    // Only 2000::/3 is global unicast; everything else (fe80::, fc00::/7, ff00::, ::1) is local
    const first = parseInt(ip.split(':')[0] || '0', 16);
    return first >= 0x2000 && first <= 0x3fff;
  }
  const o = parseIpv4(ip);
  if (!o) return false;
  const [a, b] = o;
  if (a === 10 || a === 127 || a === 0 || a >= 224) return false;
  if (a === 172 && b >= 16 && b <= 31) return false;
  if (a === 192 && b === 168) return false;
  if (a === 169 && b === 254) return false;
  if (a === 100 && b >= 64 && b <= 127) return false; // CGNAT
  return true;
}

/** Fallback labels look like "TCP/12345" — the classifier had nothing better. */
export function isUnclassified(app: string): boolean {
  return /^(TCP|UDP|ICMP|GRE|ESP)(\/\d+)?$/i.test(app);
}

// ── Breakdowns ──

export type InsightMetric = 'rate' | 'volume' | 'connections';

export interface BreakdownItem {
  key: string;
  label: string;
  sublabel?: string;
  rate: number;
  volume: number;
  connections: number;
  flows: number;
  /** Representative row, so cards can render the same icons the table does. */
  sample: ActiveConnectionDto;
}

export function metricValue(item: Pick<BreakdownItem, InsightMetric>, metric: InsightMetric): number {
  return item[metric];
}

export function groupBy(
  rows: readonly ActiveConnectionDto[],
  keyOf: (c: ActiveConnectionDto) => string | null,
  labelOf: (c: ActiveConnectionDto) => string,
  sublabelOf?: (c: ActiveConnectionDto) => string | undefined,
): BreakdownItem[] {
  const map = new Map<string, BreakdownItem>();
  for (const c of rows) {
    const key = keyOf(c);
    if (key === null) continue;
    let item = map.get(key);
    if (!item) {
      item = { key, label: labelOf(c), sublabel: sublabelOf?.(c), rate: 0, volume: 0, connections: 0, flows: 0, sample: c };
      map.set(key, item);
    }
    item.rate += c.rxRate + c.txRate;
    item.volume += c.totalBytes;
    item.connections += c.connectionCount;
    item.flows += 1;
  }
  return [...map.values()];
}

export function topBy(items: BreakdownItem[], metric: InsightMetric, n: number): BreakdownItem[] {
  return [...items]
    .sort((a, b) => metricValue(b, metric) - metricValue(a, metric) || b.volume - a.volume)
    .slice(0, n);
}

export interface CompositionRow {
  label: string;
  value: number;
  /** Set on a folded "Other" row: the labels it stands for. */
  members?: string[];
}

export interface Composition {
  protocols: CompositionRow[];
  families: CompositionRow[];
  scope: CompositionRow[];
  tcpStates: CompositionRow[];
}

function countInto(map: Map<string, number>, key: string, n: number) {
  map.set(key, (map.get(key) ?? 0) + n);
}

function toRows(map: Map<string, number>): CompositionRow[] {
  return [...map].map(([label, value]) => ({ label, value })).sort((a, b) => b.value - a.value);
}

/** RouterOS conntrack TCP states, rendered as people say them. */
const TCP_STATE_LABELS: Record<string, string> = {
  'established': 'Established',
  'syn-sent': 'SYN sent',
  'syn-received': 'SYN received',
  'fin-wait': 'FIN wait',
  'close-wait': 'Close wait',
  'last-ack': 'Last ACK',
  'time-wait': 'Time wait',
  'close': 'Closed',
};

/** Counts are conntrack entries (not flows), so a chatty host weighs what it costs the router. */
export function composition(rows: readonly ActiveConnectionDto[]): Composition {
  const protocols = new Map<string, number>();
  const families = new Map<string, number>();
  const scope = new Map<string, number>();
  const tcpStates = new Map<string, number>();
  for (const c of rows) {
    const n = c.connectionCount;
    countInto(protocols, c.protocol, n);
    countInto(families, isIpv6(c.peerIp) ? 'IPv6' : 'IPv4', n);
    countInto(scope, c.isRouterOriginated ? 'Router' : isPublicIp(c.peerIp) ? 'Internet' : 'Local', n);
    if (c.protocol.toUpperCase() === 'TCP' && c.tcpState) {
      countInto(tcpStates, TCP_STATE_LABELS[c.tcpState] ?? c.tcpState, n);
    }
  }
  return { protocols: toRows(protocols), families: toRows(families), scope: toRows(scope), tcpStates: toRows(tcpStates) };
}

// ── Detections ──

export type DetectionSeverity = 'critical' | 'warning' | 'info';

export interface Detection {
  id: string;
  severity: DetectionSeverity;
  title: string;
  detail: string;
  clientKey: string | null;
  clientLabel: string | null;
  /** Narrows the table to the evidence when the detection is clicked. */
  filter: { client?: string; dstPort?: number; destination?: string };
  /** Rows that triggered it, so the table can flag them. */
  flowIds: string[];
}

/** Services that should rarely leave the LAN; seeing them on a public peer deserves a look. */
const RISKY_PORTS: Record<number, string> = {
  21: 'FTP',
  23: 'Telnet',
  135: 'MS-RPC',
  139: 'NetBIOS',
  445: 'SMB',
  1433: 'MS SQL',
  3306: 'MySQL',
  3389: 'RDP',
  4444: 'Port 4444 (common backdoor)',
  5432: 'PostgreSQL',
  5900: 'VNC',
  6379: 'Redis',
  6667: 'IRC',
  9200: 'Elasticsearch',
  27017: 'MongoDB',
};

/** Thresholds are deliberately conservative: a detection that fires every day gets ignored. */
export const DETECTION_THRESHOLDS = {
  /** Distinct destination ports on one peer before it looks like a port scan. */
  portScanPorts: 15,
  /** Distinct peers on one port with no reply before it looks like a host sweep. */
  sweepPeers: 25,
  /** Unanswered TCP handshakes per client before it is worth mentioning. */
  unansweredAttempts: 10,
  /** Conntrack entries held by a single client. */
  connectionFlood: 1500,
  /** Upload that dwarfs the download to a host we could not name. */
  bulkUploadBytes: 100 * 1024 * 1024,
  /** An unclassified flow this busy is worth a signature. */
  unclassifiedRate: 125_000, // 1 Mbps
  unclassifiedBytes: 250 * 1024 * 1024,
};

const SEVERITY_ORDER: Record<DetectionSeverity, number> = { critical: 0, warning: 1, info: 2 };

function plural(n: number, word: string): string {
  return `${n.toLocaleString()} ${word}${n === 1 ? '' : 's'}`;
}

interface ClientBucket {
  key: string;
  label: string;
  rows: ActiveConnectionDto[];
}

export function detect(rows: readonly ActiveConnectionDto[], formatBytes: (n: number) => string, formatRate: (n: number) => string): Detection[] {
  const t = DETECTION_THRESHOLDS;
  const out: Detection[] = [];

  // Router-originated flows are the router's own business (NTP, updates, tunnels) — not a client signal
  const open = rows.filter(c => c.isOpen && !c.isRouterOriginated);

  const byClient = new Map<string, ClientBucket>();
  for (const c of open) {
    const key = clientKey(c);
    let b = byClient.get(key);
    if (!b) { b = { key, label: clientLabel(c), rows: [] }; byClient.set(key, b); }
    b.rows.push(c);
  }

  for (const b of byClient.values()) {
    // Vertical scan: many destination ports on a single peer, mostly unanswered. TCP only —
    // WebRTC, TURN and game traffic legitimately spray UDP ports at one peer.
    const portsByPeer = new Map<string, ActiveConnectionDto[]>();
    for (const c of b.rows) {
      if (c.port === null || c.protocol.toUpperCase() !== 'TCP') continue;
      const list = portsByPeer.get(c.peerIp) ?? [];
      list.push(c);
      portsByPeer.set(c.peerIp, list);
    }
    for (const [peer, list] of portsByPeer) {
      const ports = new Set(list.map(c => c.port));
      if (ports.size < t.portScanPorts) continue;
      const silent = list.filter(c => c.rxBytes === 0 || c.tcpState === 'syn-sent').length;
      if (silent * 2 < list.length) continue;
      const host = list.find(c => c.domain)?.domain ?? peer;
      out.push({
        id: `scan|${b.key}|${peer}`,
        severity: 'critical',
        title: 'Possible port scan',
        detail: `${b.label} touched ${plural(ports.size, 'port')} on ${host}`,
        clientKey: b.key,
        clientLabel: b.label,
        filter: { client: b.key, destination: peer },
        flowIds: list.map(c => c.id),
      });
    }

    // Unanswered handshakes: SYN went out, nothing ever came back
    const unanswered = b.rows.filter(c => c.protocol.toUpperCase() === 'TCP' && c.tcpState === 'syn-sent' && c.rxBytes === 0);
    if (unanswered.length > 0) {
      const byPort = new Map<number, ActiveConnectionDto[]>();
      for (const c of unanswered) {
        if (c.port === null) continue;
        const list = byPort.get(c.port) ?? [];
        list.push(c);
        byPort.set(c.port, list);
      }
      let swept = false;
      for (const [port, list] of byPort) {
        const peers = new Set(list.map(c => c.peerIp));
        if (peers.size < t.sweepPeers) continue;
        swept = true;
        out.push({
          id: `sweep|${b.key}|${port}`,
          severity: 'critical',
          title: 'Possible host sweep',
          detail: `${b.label} tried port ${port} on ${plural(peers.size, 'host')} without a reply`,
          clientKey: b.key,
          clientLabel: b.label,
          filter: { client: b.key, dstPort: port },
          flowIds: list.map(c => c.id),
        });
      }
      const attempts = unanswered.reduce((s, c) => s + c.connectionCount, 0);
      if (!swept && attempts >= t.unansweredAttempts) {
        const ports = [...byPort.keys()].sort((a, b2) => a - b2);
        out.push({
          id: `unanswered|${b.key}`,
          severity: 'warning',
          title: 'Unanswered connection attempts',
          detail: `${b.label} has ${plural(attempts, 'pending handshake')}${ports.length > 0 ? ` (port${ports.length === 1 ? '' : 's'} ${ports.slice(0, 5).join(', ')}${ports.length > 5 ? ', …' : ''})` : ''} — blocked service, dead host or misbehaving app`,
          clientKey: b.key,
          clientLabel: b.label,
          filter: { client: b.key, dstPort: ports.length === 1 ? ports[0] : undefined },
          flowIds: unanswered.map(c => c.id),
        });
      }
    }

    // Connection flood: one host holding a large share of the router's conntrack table
    const entries = b.rows.reduce((s, c) => s + c.connectionCount, 0);
    if (entries >= t.connectionFlood) {
      out.push({
        id: `flood|${b.key}`,
        severity: 'warning',
        title: 'High connection count',
        detail: `${b.label} holds ${plural(entries, 'tracked connection')} across ${plural(new Set(b.rows.map(c => c.peerIp)).size, 'peer')}`,
        clientKey: b.key,
        clientLabel: b.label,
        filter: { client: b.key },
        flowIds: [],
      });
    }

    // DNS that bypasses the router — the DNS log and any filtering on the router never see it
    const externalDns = b.rows.filter(c => (c.port === 53 || c.port === 853) && isPublicIp(c.peerIp));
    if (externalDns.length > 0) {
      const dot = externalDns.some(c => c.port === 853);
      const resolvers = [...new Set(externalDns.map(c => c.domain ?? c.peerIp))];
      out.push({
        id: `dns|${b.key}`,
        severity: 'info',
        title: dot ? 'DNS-over-TLS to external resolver' : 'Bypasses router DNS',
        detail: `${b.label} resolves via ${resolvers.slice(0, 3).join(', ')}${resolvers.length > 3 ? ` +${resolvers.length - 3}` : ''} — these lookups are missing from the DNS log`,
        clientKey: b.key,
        clientLabel: b.label,
        filter: { client: b.key, dstPort: dot ? 853 : 53 },
        flowIds: externalDns.map(c => c.id),
      });
    }
  }

  for (const c of open) {
    const key = clientKey(c);
    const label = clientLabel(c);
    const host = c.domain ?? c.peerIp;
    const publicPeer = isPublicIp(c.peerIp);

    const risky = c.port !== null ? RISKY_PORTS[c.port] : undefined;
    if (risky && publicPeer) {
      out.push({
        id: `risky|${c.id}`,
        severity: 'warning',
        title: `${risky} over the internet`,
        detail: `${label} ↔ ${host}:${c.port}${c.countryName ? ` (${c.countryName})` : ''}`,
        clientKey: key,
        clientLabel: label,
        filter: { client: key, dstPort: c.port! },
        flowIds: [c.id],
      });
    }

    if (publicPeer && !c.domain && c.txBytes >= t.bulkUploadBytes && c.txBytes > c.rxBytes * 4) {
      out.push({
        id: `upload|${c.id}`,
        severity: 'warning',
        title: 'Large upload to unnamed host',
        detail: `${label} sent ${formatBytes(c.txBytes)} to ${c.peerIp}${c.asName ? ` (${c.asName})` : ''} — no DNS name was seen for it`,
        clientKey: key,
        clientLabel: label,
        filter: { client: key, destination: c.peerIp },
        flowIds: [c.id],
      });
    }

    const rate = c.rxRate + c.txRate;
    if (isUnclassified(c.application) && (rate >= t.unclassifiedRate || c.totalBytes >= t.unclassifiedBytes)) {
      out.push({
        id: `unclassified|${c.id}`,
        severity: 'info',
        title: 'Busy unclassified flow',
        detail: `${label} → ${host} as ${c.application}: ${rate >= t.unclassifiedRate ? formatRate(rate) : formatBytes(c.totalBytes)} — add a signature to label it`,
        clientKey: key,
        clientLabel: label,
        filter: { client: key, destination: c.peerIp },
        flowIds: [c.id],
      });
    }
  }

  return out.sort((a, b) => SEVERITY_ORDER[a.severity] - SEVERITY_ORDER[b.severity] || a.title.localeCompare(b.title));
}

// ── Live tracking (new flows + rolling history) ──

export interface HistorySample {
  t: number;
  connections: number;
  flows: number;
  rx: number;
  tx: number;
  newFlows: number;
}

export interface TrackingState {
  data: ActiveConnectionDto[] | undefined;
  resetKey: string;
  /** First time each flow id was seen; 0 for flows already present when tracking started. */
  firstSeen: Map<string, number>;
  history: HistorySample[];
}

/** 10 minutes at the page's 5 s refresh. */
export const HISTORY_LIMIT = 120;

/** How long a flow keeps its "new" badge. */
export const NEW_FLOW_WINDOW_MS = 60_000;

export function initialTracking(resetKey: string): TrackingState {
  return { data: undefined, resetKey, firstSeen: new Map(), history: [] };
}

/**
 * Folds one poll into the tracking state. The first poll after a reset is the baseline: its
 * flows already existed, so none of them are "new" — otherwise every page load would light up.
 */
export function advanceTracking(
  prev: TrackingState,
  data: ActiveConnectionDto[],
  resetKey: string,
  now: number,
): TrackingState {
  const reset = prev.resetKey !== resetKey;
  const baseline = reset || prev.data === undefined;
  const prevSeen = reset ? new Map<string, number>() : prev.firstSeen;

  const firstSeen = new Map<string, number>();
  let newFlows = 0;
  let connections = 0;
  let flows = 0;
  let rx = 0;
  let tx = 0;
  for (const c of data) {
    // Keeping only ids still present means a flow that comes back later counts as new again
    const seen = prevSeen.get(c.id);
    if (seen !== undefined) firstSeen.set(c.id, seen);
    else if (c.isOpen) {
      firstSeen.set(c.id, baseline ? 0 : now);
      if (!baseline) newFlows++;
    }
    if (!c.isOpen) continue;
    flows++;
    connections += c.connectionCount;
    rx += c.rxRate;
    tx += c.txRate;
  }

  const history = reset ? [] : prev.history;
  // A manual refresh right after an automatic one would put two points on the same tick
  const last = history[history.length - 1];
  const sample: HistorySample = { t: now, connections, flows, rx, tx, newFlows };
  const nextHistory = last && now - last.t < 1000
    ? [...history.slice(0, -1), { ...sample, newFlows: last.newFlows + newFlows }]
    : [...history, sample].slice(-HISTORY_LIMIT);

  return { data, resetKey, firstSeen, history: nextHistory };
}

export function isNewFlow(state: TrackingState, id: string, now: number): boolean {
  const seen = state.firstSeen.get(id);
  return seen !== undefined && seen > 0 && now - seen < NEW_FLOW_WINDOW_MS;
}
