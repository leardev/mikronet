import type { ActiveConnectionDto, IdsLiveFindingDto } from '../../api';

/**
 * Pure analysis over the live connection snapshot: breakdowns for the insight cards. Detections
 * come from the backend IDS (see fromLiveFindings).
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
  ruleId: string;
  ruleTitle: string;
  /** Why the rule fired, one reason per line. */
  why: string[];
  severity: DetectionSeverity;
  title: string;
  detail: string;
  clientKey: string | null;
  clientLabel: string | null;
  /** Narrows the table to the evidence when the detection is clicked. */
  filter: { client?: string; dstPort?: number; destination?: string };
  /** Rows that triggered it, so the table can flag them. */
  flowIds: string[];
  /** Recorded incident on the Security page; null for live-only hints or before the first save. */
  incidentId: number | null;
}

const SEVERITY_ORDER: Record<DetectionSeverity, number> = { critical: 0, warning: 1, info: 2 };

/**
 * Detections are computed server-side by the IDS over the router's full connection table (the
 * page only receives a capped slice), so they keep running with no browser open and are
 * recorded as incidents. The live finding's client/port/peer double as the table filter.
 */
export function fromLiveFindings(findings: readonly IdsLiveFindingDto[]): Detection[] {
  return findings
    .map(f => ({
      id: f.key,
      ruleId: f.ruleId,
      ruleTitle: f.ruleTitle,
      why: f.why,
      severity: f.severity,
      title: f.title,
      detail: f.detail,
      clientKey: f.clientKey,
      clientLabel: f.clientName ?? f.clientIp,
      filter: {
        client: f.clientKey ?? undefined,
        dstPort: f.port ?? undefined,
        destination: f.peerIp ?? undefined,
      },
      flowIds: f.flowIds,
      incidentId: f.incidentId,
    }))
    .sort((a, b) => SEVERITY_ORDER[a.severity] - SEVERITY_ORDER[b.severity] || a.title.localeCompare(b.title));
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
