const BASE = '/api/v1';

/** Returns auth headers if a token is available */
function authHeaders(): Record<string, string> {
  // Check for OIDC token in localStorage (oidc-client-ts stores it)
  // Or check test token
  const testToken = localStorage.getItem('test_jwt_token');
  if (testToken) return { Authorization: `Bearer ${testToken}` };

  // Look for oidc-client-ts stored user
  for (let i = 0; i < localStorage.length; i++) {
    const key = localStorage.key(i);
    if (key && key.startsWith('oidc.user:')) {
      try {
        const data = JSON.parse(localStorage.getItem(key)!);
        if (data?.access_token) return { Authorization: `Bearer ${data.access_token}` };
      } catch { /* ignore */ }
    }
  }
  return {};
}

/** The current access token, for connections that don't go through {@link request} (the live-updates hub). */
export function accessToken(): string {
  return authHeaders().Authorization?.slice('Bearer '.length) ?? '';
}

/** For responses that don't explain themselves. */
function statusMessage(status: number): string {
  if (status === 401) return 'Your session has expired. Sign in again.';
  if (status === 403) return "You don't have permission to do this.";
  if (status === 404) return 'Not found. It may have been deleted.';
  if (status === 502 || status === 503 || status === 504) return "The server isn't available right now. Try again in a moment.";
  if (status >= 500) return 'Something went wrong on the server. Try again, or check its logs.';
  return `The request failed (HTTP ${status}).`;
}

async function extractError(res: Response): Promise<{ message: string; field?: string; code?: string }> {
  const fallback = statusMessage(res.status);
  const text = (await res.text().catch(() => '')).trim();
  // The backend sends simple messages as plain text; a proxy's own error page is HTML
  if (text && res.headers.get('Content-Type')?.startsWith('text/plain')) return { message: text };
  try {
    const data = JSON.parse(text);
    const field = data && typeof data.field === 'string' ? data.field : undefined;
    const code = data && typeof data.code === 'string' ? data.code : undefined;
    if (data && typeof data.error === 'string') return { message: data.error, field, code };
    if (data && typeof data.message === 'string') return { message: data.message, field, code };
    // RFC 7807 problem details; validation problems list their messages by field
    if (data && typeof data.errors === 'object' && data.errors) {
      const messages = Object.values(data.errors).flat().filter(m => typeof m === 'string');
      if (messages.length > 0) return { message: messages.join(' '), field, code };
    }
    if (data && typeof data.title === 'string') {
      if (typeof data.detail === 'string') return { message: `${data.title}: ${data.detail}`, field, code };
      // Without a detail, the titles of 404 and 5xx only name the status
      return { message: res.status === 404 || res.status >= 500 ? fallback : data.title, field, code };
    }
    if (code) return { message: code, code };
  } catch { /* body wasn't JSON */ }
  return { message: fallback };
}

/** Non-2xx API response; `status` lets callers tell client errors (no point retrying) from outages. */
export class ApiError extends Error {
  readonly status: number;
  /** The form field a validation error belongs to */
  readonly field?: string;
  /** Machine-readable error code (e.g. "fingerprint_changed") */
  readonly code?: string;
  constructor(message: string, status: number, field?: string, code?: string) {
    super(message);
    this.name = 'ApiError';
    this.status = status;
    this.field = field;
    this.code = code;
  }
}

/** The text to show for a caught error, without the class name `String(e)` puts in front. */
export function errorMessage(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

/** fetch() whose network failures read as a sentence instead of the browser's "Failed to fetch". */
async function send(url: string, init: RequestInit): Promise<Response> {
  try {
    return await fetch(url, init);
  } catch (cause) {
    throw new Error("Can't reach the server. Check your connection and try again.", { cause });
  }
}

const unauthorizedListeners = new Set<() => void>();

/** Subscribe to 401 responses from any API call (expired/invalid session). */
export function onUnauthorized(listener: () => void): () => void {
  unauthorizedListeners.add(listener);
  return () => { unauthorizedListeners.delete(listener); };
}

async function ensureOk(res: Response): Promise<void> {
  if (res.ok) return;
  if (res.status === 401) unauthorizedListeners.forEach(l => l());
  const e = await extractError(res);
  throw new ApiError(e.message, res.status, e.field, e.code);
}

/** Parses a JSON body, tolerating empty responses (e.g. 204 No Content). */
async function parseJsonBody<T>(res: Response): Promise<T> {
  const text = await res.text();
  return (text ? JSON.parse(text) : undefined) as T;
}

type QueryValue = string | number | boolean | null | undefined | readonly string[];

/**
 * `?a=1&b=x` from the given values, or '' when none are left. `undefined`, `null`, `''`, `false` and empty
 * lists are left out (`true` is sent as "true", lists are comma-joined); numbers are always sent, 0 included.
 */
export function qs(params: Record<string, QueryValue>): string {
  const p = new URLSearchParams();
  for (const [k, v] of Object.entries(params)) {
    if (v === undefined || v === null || v === '' || v === false) continue;
    if (Array.isArray(v)) {
      if (v.length > 0) p.set(k, v.join(','));
    } else {
      p.set(k, String(v));
    }
  }
  const text = p.toString();
  return text ? `?${text}` : '';
}

/** Sends a request to the API (JSON body when given) and throws {@link ApiError} for non-2xx responses. */
async function request(method: 'GET' | 'POST' | 'PUT' | 'DELETE', url: string, body?: unknown): Promise<Response> {
  const headers = authHeaders();
  const init: RequestInit = { method, headers };
  if (body !== undefined) {
    headers['Content-Type'] = 'application/json';
    init.body = JSON.stringify(body);
  }
  const res = await send(`${BASE}${url}`, init);
  await ensureOk(res);
  return res;
}

const fetchJson = async <T>(url: string): Promise<T> => parseJsonBody<T>(await request('GET', url));
const postJson = async <T>(url: string, body: unknown): Promise<T> => parseJsonBody<T>(await request('POST', url, body));
const putJson = async <T>(url: string, body: unknown): Promise<T> => parseJsonBody<T>(await request('PUT', url, body));
const deleteReq = async (url: string): Promise<void> => { await request('DELETE', url); };

/** Strips any directory component so a server-supplied name can't escape the download folder. */
function sanitizeFilename(name: string): string {
  return name.replace(/[\\/]/g, '_').replace(/^\.+/, '').trim();
}

function filenameFor(res: Response, url: string): string {
  const disposition = res.headers.get('Content-Disposition');
  const match = disposition?.match(/filename\*?=(?:UTF-8'')?"?([^";]+)"?/i);
  if (match) {
    const decoded = sanitizeFilename(decodeURIComponent(match[1]));
    if (decoded) return decoded;
  }
  // .../export/traffic/json?hours=168 -> traffic.json
  const [path] = url.split('?');
  const parts = path.split('/').filter(Boolean);
  const format = parts.pop() ?? 'txt';
  const subject = parts.pop() ?? 'export';
  return `${subject}.${format}`;
}

/**
 * Downloads a file from an authenticated endpoint. A plain `<a href download>` cannot carry the
 * bearer token, so behind an auth proxy those links come back 401.
 */
export async function downloadFile(url: string): Promise<void> {
  const res = await send(url, { headers: authHeaders() });
  await ensureOk(res);

  const blob = await res.blob();
  const objectUrl = URL.createObjectURL(blob);
  try {
    const a = document.createElement('a');
    a.href = objectUrl;
    a.download = filenameFor(res, url);
    document.body.appendChild(a);
    a.click();
    a.remove();
  } finally {
    URL.revokeObjectURL(objectUrl);
  }
}

// Types
export interface DeviceDto {
  id: string;
  name: string;
  host: string;
  port: number;
  username: string;
  deviceType: string;
  status: string;
  model: string | null;
  firmwareVersion: string | null;
  macAddress: string | null;
  serialNumber: string | null;
  cpuUsage: number | null;
  memoryUsed: number | null;
  memoryTotal: number | null;
  uptimeSeconds: number | null;
  createdAt: string;
  lastSeenAt: string | null;
  lanInterfaceList: string | null;
  wanInterfaceList: string | null;
  pollingIntervalSeconds: number;
  source: string;
  useTls: boolean;
  tlsVerifyMode: TlsVerifyMode | '';
  /** Lowercase hex SHA-256 of the pinned certificate */
  tlsFingerprint: string | null;
  tlsPinnedAt: string | null;
  tlsPinnedBy: 'user' | 'auto' | null;
  /** Set while a pinned device presents a different certificate (polling stopped) */
  tlsPresentedFingerprint: string | null;
  tlsCaCertificate: string | null;
  tlsVersion: string | null;
  tlsCertificate: CertificateInfo | null;
  lastError: string | null;
  lastErrorKind: string | null;
  issues: IssueSummary;
  insightsState: 'ok' | 'stale' | 'waiting' | 'unsupported';
  areas: Record<InsightTab, TabAvailability>;
  areaCounts: Partial<Record<InsightTab, number>>;
  areaUpdatedAt: Partial<Record<InsightTab, string>>;
}

export type TlsVerifyMode = 'Pinned' | 'Ca';
export type InsightTab = 'health' | 'ports' | 'vpn' | 'routing' | 'queues' | 'firewall';
export type TabAvailability = 'available' | 'not_configured' | 'not_collected' | 'unsupported' | 'unavailable' | 'waiting';
export type IssueArea = 'hardware' | 'poe' | 'optics' | 'port_errors' | 'link_flap' | 'vpn' | 'routing';
export type Severity = 'warning' | 'critical';
/** Evaluated state of an item */
export type ItemState = 'normal' | 'warning' | 'critical' | 'info';

export interface IssueSummary {
  worst: Severity | null;
  count: number;
  top: { area: IssueArea; title: string } | null;
}

export interface CertificateInfo {
  fingerprintSha256: string;
  subject: string;
  issuer: string;
  selfSigned: boolean;
  notBefore: string | null;
  notAfter: string | null;
  sans: string[];
}

export interface Issue {
  id: string;
  deviceId: string;
  area: IssueArea;
  severity: Severity;
  title: string;
  item: string;
  label: string;
  since: string;
  tab: InsightTab;
  itemParam: string | null;
}

export interface FleetIssues {
  routerOsDevices: number;
  offlineNotChecked: number;
  issues: (Issue & { deviceName: string; deviceType: string })[];
}

export interface DeviceEvent {
  at: string;
  area: string;
  item: string;
  label: string;
  from: string;
  to: string;
  value: number | null;
  unit: string | null;
  message: string;
}

export type AreaStatus = 'ok' | 'waiting' | 'not_configured' | 'not_collected' | 'unsupported' | 'unavailable';

export interface AreaMeta {
  status: AreaStatus;
  reason: string | null;
  updatedAt: string | null;
  intervalSeconds: number;
  lastError: { message: string | null; at: string } | null;
}

export interface Pair { warn: number; crit: number }

export interface HealthSensor {
  key: string;
  label: string;
  group: 'temperature' | 'power' | 'fans' | 'other';
  kind: string;
  unit: string;
  value: number | null;
  text: string | null;
  state: ItemState | 'ignored';
  thresholds: Pair | null;
  ignored: boolean;
}

export interface DeviceHealth {
  meta: AreaMeta;
  state: 'normal' | 'warning' | 'critical' | 'unknown';
  deviceOnline: boolean;
  sensors: HealthSensor[];
}

export interface HealthHistory {
  bucketSeconds: number;
  series: { key: string; label: string; group: string; unit: string; points: [number, number, number][] }[];
}

export interface PortCounter { total: number | null; lastHour: number; last24h: number }

export interface PortOptics {
  present: boolean;
  ddm: boolean;
  vendor?: string | null;
  partNumber?: string | null;
  serial?: string | null;
  moduleType?: string | null;
  wavelengthNm?: number | null;
  temperatureC?: number | null;
  supplyVoltage?: number | null;
  txBiasMa?: number | null;
  txPowerDbm?: number | null;
  rxPowerDbm?: number | null;
  thresholds?: { rxWarn: number; rxCrit: number; tempWarn: number; tempCrit: number; voltLow: number; voltHigh: number; source: 'module' | 'default' };
  states?: { rx: ItemState; tx: ItemState; temp: ItemState; voltage: ItemState; bias: ItemState };
  evaluated?: boolean;
}

export interface DevicePort {
  name: string;
  kind: string;
  comment: string | null;
  physical: boolean;
  hasSfpCage: boolean;
  hasPoe: boolean;
  running: boolean;
  disabled: boolean;
  rate: string | null;
  fullDuplex: boolean | null;
  rxBps: number | null;
  txBps: number | null;
  errors: Record<'rxErrors' | 'txErrors' | 'fcsErrors' | 'rxDrops' | 'txDrops' | 'linkDowns', PortCounter>;
  errorsLastHour: number;
  errorsRising: boolean;
  countersResetAt: string | null;
  lastLinkDown: string | null;
  poe: { mode: string | null; status: string | null; label: string; state: ItemState; voltage: number | null; currentMa: number | null; powerW: number | null } | null;
  optics: PortOptics | null;
  state: 'normal' | 'warning' | 'critical' | 'no_link' | 'disabled';
  issueTitles: string[];
}

export interface DevicePorts {
  meta: AreaMeta;
  poe: { supported: boolean; totalW: number | null; budgetW: number | null; meta: AreaMeta };
  ports: DevicePort[];
}

export interface PortHistory {
  bucketSeconds: number;
  rxPowerDbm: [number, number][] | null;
  txPowerDbm: [number, number][] | null;
  errors: [number, number, number, number][];
  linkDowns: [number, number][];
}

export interface WireGuardPeerDto {
  id: string;
  interface: string | null;
  name: string;
  publicKeyShort: string | null;
  endpoint: string | null;
  endpointConfigured: boolean;
  allowedAddress: string[];
  lastHandshakeSecs: number | null;
  rxBytes: number | null;
  txBytes: number | null;
  disabled: boolean;
  state: 'up' | 'down' | 'idle' | 'never' | 'disabled';
  downSince: string | null;
}

export interface IpsecPeerDto {
  id: string;
  name: string;
  remoteAddress: string | null;
  localAddress: string | null;
  state: string | null;
  passive: boolean;
  uptimeSecs: number | null;
  rxBytes: number | null;
  txBytes: number | null;
  configured: boolean;
  uiState: 'established' | 'not_connected' | 'waiting' | 'other';
  downSince: string | null;
}

export interface PppSessionDto { name: string; service: string | null; callerId: string | null; address: string | null; uptimeSecs: number | null }

export interface DeviceVpn {
  meta: AreaMeta;
  wireguard: { meta: AreaMeta; peers: WireGuardPeerDto[] };
  ipsec: { meta: AreaMeta; peers: IpsecPeerDto[] };
  ppp: { meta: AreaMeta; total: number; page: number; pageSize: number; sessions: PppSessionDto[] };
}

export interface BgpSessionDto {
  name: string;
  remoteAddress: string | null;
  remoteAs: string | null;
  state: string;
  uptimeSecs: number | null;
  prefixesReceived: number | null;
  prefixesSent: number | null;
  disabled: boolean;
  everEstablished: boolean;
  downSince: string | null;
  uiState: 'established' | 'down' | 'disabled';
}

export interface OspfNeighborDto {
  routerId: string;
  address: string | null;
  interface: string | null;
  state: string;
  adjacencySecs: number | null;
  stateChanges: number | null;
  lostAt: string | null;
  uiState: 'full' | 'two_way' | 'forming' | 'lost';
}

export interface DeviceRouting {
  meta: AreaMeta;
  bgp: { meta: AreaMeta; sessions: BgpSessionDto[] };
  ospf: { meta: AreaMeta; neighbors: OspfNeighborDto[] };
}

export interface QueueDto {
  id: string;
  name: string;
  kind: 'simple' | 'tree';
  target: string | null;
  comment: string | null;
  maxLimitUp: number | null;
  maxLimitDown: number | null;
  rateUp: number | null;
  rateDown: number | null;
  droppedUp: number | null;
  droppedDown: number | null;
  queuedPackets: number | null;
  disabled: boolean;
  droppedLastHour: number | null;
  usageUpPct?: number | null;
  usageDownPct?: number | null;
  usagePct?: number | null;
  parent?: string | null;
  depth?: number;
}

export interface DeviceQueues {
  meta: AreaMeta;
  simple: { meta: AreaMeta; items: QueueDto[] };
  tree: { meta: AreaMeta; items: QueueDto[] };
}

export interface FirewallRuleDto {
  id: string;
  position: number;
  chain: string;
  action: string;
  jumpTarget: string | null;
  comment: string | null;
  summary: string;
  packets: number | null;
  bytes: number | null;
  packetsWindow: number | null;
  bytesWindow: number | null;
  disabled: boolean;
  dynamic: boolean;
  neverHit: boolean;
}

export interface DeviceFirewall {
  meta: AreaMeta;
  watchingSince: string | null;
  countersResetAt: string | null;
  windowHours: number;
  totalHitsWindow: number | null;
  rules: FirewallRuleDto[];
}

export interface MonitoringThresholds {
  cpuTemp: Pair;
  boardTemp: Pair;
  sfpTemp: Pair;
  rxPowerDbm: Pair;
  errorsPerHour: Pair;
  flapsPerHour: Pair;
  wireguardDownAfterSeconds: number;
}

export interface TestConnectionRequest {
  deviceId?: string;
  host: string;
  port: number;
  useTls: boolean;
  tlsVerifyMode: TlsVerifyMode;
  tlsCaCertificate?: string | null;
  username: string;
  password?: string;
}

export type TestConnectionResult =
  | { ok: true; tlsVersion: string | null; routerOsVersion: string | null; identity: string | null; certificate: CertificateInfo | null }
  | { ok: false; error: { code: string; message: string; detail: string | null }; certificate: CertificateInfo | null };

export interface DeviceTls {
  pinned: (Partial<CertificateInfo> & { fingerprintSha256: string; pinnedAt: string | null; pinnedBy: string | null }) | null;
  presented: (Partial<CertificateInfo> & { fingerprintSha256: string; firstSeenAt: string | null }) | null;
}

export interface WanInfoDto {
  ipAddress: string | null;
  gateway: string | null;
  dns1: string | null;
  dns2: string | null;
  dns3: string | null;
  dns4: string | null;
  ispName: string | null;
  interface: string | null;
  uptimeSeconds: number | null;
  publicIpv4: string | null;
  publicIpv6: string | null;
  ipv6Address: string | null;
  ipv6Gateway: string | null;
}

export interface DashboardDto {
  totalDevices: number;
  onlineDevices: number;
  totalClients: number;
  totalThroughputTx: number;
  totalThroughputRx: number;
  alertCount: number;
  wanInfo: WanInfoDto | null;
  devices: DeviceDto[];
  latency: DashboardLatencyDto[];
}

export interface DashboardLatencyDto {
  id: string;
  label: string;
  host: string;
  latencyMs: number | null;
}

export interface MonitoredHostDto {
  id: string;
  label: string;
  host: string;
  enabled: boolean;
  sortOrder: number;
  latestLatencyMs: number | null;
}

export interface LatencyDataPointDto {
  timestamp: string;
  latencyMs: number | null;
  isTimeout: boolean;
}

export interface LatencyHostDetailDto {
  host: MonitoredHostDto;
  measurements: LatencyDataPointDto[];
}

export interface TrafficDestinationDto {
  domain: string | null;
  ip: string | null;
  asn: string | null;
  port: number | null;
  protocol: string | null;
  txBytes: number;
  rxBytes: number;
  totalBytes: number;
  countryCode: string | null;
}

export interface TrafficPortBreakdownDto {
  port: number;
  txBytes: number;
  rxBytes: number;
  totalBytes: number;
}

export interface TrafficByApplicationDto {
  application: string;
  txBytes: number;
  rxBytes: number;
  totalBytes: number;
  percentage: number;
  topDestinations: TrafficDestinationDto[] | null;
  portBreakdown: TrafficPortBreakdownDto[] | null;
}

export interface TrafficSummaryDto {
  totalTxBytes: number;
  totalRxBytes: number;
  applications: TrafficByApplicationDto[];
}

export interface TrafficByClientDto {
  sourceIp: string;
  hostname: string | null;
  txBytes: number;
  rxBytes: number;
}

export interface ClientTrafficByAppDto {
  application: string;
  txBytes: number;
  rxBytes: number;
  totalBytes: number;
  percentage: number;
  topDestinations: TrafficDestinationDto[] | null;
}

export interface ClientTrafficSummaryDto {
  totalTxBytes: number;
  totalRxBytes: number;
  applications: ClientTrafficByAppDto[];
  topDestinations: TrafficDestinationDto[];
}

export interface GeoTrafficCountryDto {
  countryCode: string;
  countryName: string | null;
  txBytes: number;
  rxBytes: number;
  connectionCount: number;
}

export interface GeoCountryApplicationDto {
  application: string;
  txBytes: number;
  rxBytes: number;
  totalBytes: number;
  percentage: number;
}

export interface GeoCountryProtocolDto {
  protocol: string;
  port: number | null;
  name: string;
  txBytes: number;
  rxBytes: number;
  totalBytes: number;
}

export interface GeoCountryDetailDto {
  countryCode: string;
  countryName: string | null;
  txBytes: number;
  rxBytes: number;
  connectionCount: number;
  topApplications: GeoCountryApplicationDto[];
  topProtocols: GeoCountryProtocolDto[];
  topDestinations: TrafficDestinationDto[];
}

export interface TrafficSearchAppDto {
  application: string;
  txBytes: number;
  rxBytes: number;
  totalBytes: number;
  percentage: number;
  destinations: TrafficDestinationDto[];
  clients: TrafficByClientDto[];
}

export interface TrafficSearchResultDto {
  applications: TrafficSearchAppDto[];
}

export interface AppSettingsDto {
  dnsEnrichment: boolean;
  dnsLocalDomains: string[];
  retentionDeviceMetricsDays: number;
  retentionLatencyDays: number;
  retentionTrafficDays: number;
  retentionGeoTrafficDays: number;
  retentionArpEntriesDays: number;
  retentionClientSessionsDays: number;
  retentionDnsQueriesDays: number;
  retentionLogsDays: number;
  retentionIconCacheDays: number;
  retentionIdsDays: number;
  retentionHardwareHealthDays: number;
  retentionPortStatsDays: number;
  retentionCountersDays: number;
  retentionDeviceEventsDays: number;
}

export type ModuleId =
  | 'clients' | 'traffic' | 'connections' | 'security' | 'map'
  | 'topology' | 'dns' | 'watchdog' | 'logs' | 'reports';

export interface ModuleStateDto {
  id: ModuleId;
  enabled: boolean;
}

export interface AppSettingsUpdateDto {
  dnsEnrichment?: boolean;
  dnsLocalDomains?: string[];
  retentionDeviceMetricsDays?: number;
  retentionLatencyDays?: number;
  retentionTrafficDays?: number;
  retentionGeoTrafficDays?: number;
  retentionArpEntriesDays?: number;
  retentionClientSessionsDays?: number;
  retentionDnsQueriesDays?: number;
  retentionLogsDays?: number;
  retentionIconCacheDays?: number;
  retentionIdsDays?: number;
  retentionHardwareHealthDays?: number;
  retentionPortStatsDays?: number;
  retentionCountersDays?: number;
  retentionDeviceEventsDays?: number;
}

export interface DataPurgeResultDto {
  deviceMetricsDeleted: number;
  latencyDeleted: number;
  trafficDeleted: number;
  geoTrafficDeleted: number;
  arpEntriesDeleted: number;
  clientSessionsDeleted: number;
  dnsQueriesDeleted: number;
  idsIncidentsDeleted: number;
}

export interface ActiveGeoCountryDto {
  countryCode: string;
  countryName: string | null;
  connectionCount: number;
  txBytes: number;
  rxBytes: number;
}

export interface ClassificationCandidateDto {
  app: string;
  score: number;
  source: string;
  evidence: string[];
}

export interface ClassificationExplainDto {
  app: string;
  source: string;
  protocol: string;
  port: number | null;
  srcPort: number | null;
  ip: string | null;
  hostname: string | null;
  /** The address record's name when hostname reached it through CNAME records. */
  cnameTarget: string | null;
  /** The name the result is based on: hostname or cnameTarget. */
  matchedName: string | null;
  asName: string | null;
  asDomain: string | null;
  candidates: ClassificationCandidateDto[];
}

export interface ActiveConnectionDto {
  id: string;
  deviceId: string;
  deviceName: string;
  protocol: string;
  clientIp: string;
  clientMac: string | null;
  clientName: string | null;
  clientIcon: string | null;
  clientId: number | null;
  peerIp: string;
  port: number | null;
  sourcePort: number | null;
  domain: string | null;
  /** The address record's name when domain reached it through CNAME records (often a CDN). */
  cnameTarget: string | null;
  application: string;
  asName: string | null;
  asDomain: string | null;
  countryCode: string | null;
  countryName: string | null;
  txBytes: number;
  rxBytes: number;
  totalBytes: number;
  txRate: number;
  rxRate: number;
  connectionCount: number;
  tcpState: string | null;
  isRouterOriginated: boolean;
  isActive: boolean;
  idleSeconds: number | null;
  isOpen: boolean;
  closedSeconds: number | null;
  /** RouterOS conntrack countdown until the router discards the entry; reset on every packet. */
  timeoutSeconds: number | null;
  /** Initiated from the internet through a port forward; the client is the local server. */
  isInbound: boolean;
}

// === Intrusion detection ===

export type IdsSeverity = 'info' | 'warning' | 'critical';

export interface IdsEvidenceDto {
  time: string;
  clientIp: string | null;
  peerIp: string | null;
  port: number | null;
  protocol: string | null;
  domain: string | null;
  application: string | null;
  txBytes: number | null;
  rxBytes: number | null;
  connections: number | null;
  state: string | null;
  country: string | null;
  note: string | null;
}

export interface IdsIncidentDto {
  id: number;
  ruleId: string;
  ruleTitle: string;
  source: string;
  severity: IdsSeverity;
  title: string;
  detail: string;
  deviceId: string | null;
  clientKey: string | null;
  clientIp: string | null;
  clientMac: string | null;
  clientName: string | null;
  clientId: number | null;
  peerIp: string | null;
  peerDomain: string | null;
  port: number | null;
  protocol: string | null;
  firstSeenAt: string;
  lastSeenAt: string;
  resolvedAt: string | null;
  isOpen: boolean;
  hitCount: number;
  peakMetric: number | null;
  acknowledgedAt: string | null;
  acknowledgedBy: string | null;
}

export interface IdsIncidentDetailDto {
  incident: IdsIncidentDto;
  evidence: IdsEvidenceDto[];
}

/** Envelope of every paged endpoint. */
export interface Page<T> {
  items: T[];
  total: number;
  page: number;
  pageSize: number;
}

export interface IdsCountDto {
  key: string;
  label: string;
  count: number;
}

export interface IdsTimelineBucketDto {
  time: string;
  info: number;
  warning: number;
  critical: number;
}

export interface IdsSummaryDto {
  openCritical: number;
  openWarning: number;
  openInfo: number;
  unacknowledged: number;
  inRange: number;
  byRule: IdsCountDto[];
  byClient: IdsCountDto[];
  timeline: IdsTimelineBucketDto[];
}

export interface IdsLiveFindingDto {
  key: string;
  ruleId: string;
  /** Catalog title of the rule, e.g. "Risky service over the internet". */
  ruleTitle: string;
  /** Why it fired: matched conditions with the flow's values, thresholds passed, severity changes. */
  why: string[];
  severity: IdsSeverity;
  title: string;
  detail: string;
  clientKey: string | null;
  clientIp: string | null;
  clientName: string | null;
  peerIp: string | null;
  peerDomain: string | null;
  port: number | null;
  flowIds: string[];
  incidentId: number | null;
  /** False for hints shown live but never recorded. */
  persisted: boolean;
}

export interface IdsRuleDto {
  id: string;
  title: string;
  source: string;
  defaultSeverity: IdsSeverity;
  description: string;
  muted: boolean;
  /** False when switched off in the rules file. */
  enabled: boolean;
  /** True when the override rules file changes this rule. */
  customized: boolean;
}

export interface IdsRuleFileStatusDto {
  /** Override file path (Ids:RulesFile); null when none is configured. */
  path: string | null;
  exists: boolean;
  loadedAt: string;
  fileModifiedAt: string | null;
  /** Why the override file was rejected; the previous rules stay active. */
  error: string | null;
  customizedRules: string[];
}

export type IdsMuteDirection = 'inbound' | 'outbound';

export interface IdsSuppressionDto {
  id: string;
  name: string | null;
  enabled: boolean;
  /** Empty means any rule. */
  ruleIds: string[];
  /** Client MACs or IPs; empty means any client. */
  clients: string[];
  /** IP, or hostname including its subdomains. */
  peer: string | null;
  /** Destination ports, e.g. "22,80,6000-6100". */
  ports: string | null;
  sourcePorts: string | null;
  protocol: string | null;
  /** Null for both directions. */
  direction: IdsMuteDirection | null;
  /** Findings above this severity are not muted; null mutes every severity. */
  maxSeverity: IdsSeverity | null;
  reason: string | null;
  createdBy: string | null;
  createdAt: string;
  expiresAt: string | null;
}

export interface IdsSuppressionSaveDto {
  name?: string | null;
  enabled?: boolean;
  ruleIds?: string[];
  clients?: string[];
  peer?: string | null;
  ports?: string | null;
  sourcePorts?: string | null;
  protocol?: string | null;
  direction?: IdsMuteDirection | null;
  maxSeverity?: IdsSeverity | null;
  reason?: string | null;
  /** Null mutes until removed. */
  durationHours?: number | null;
  /** On update: leave the expiry unchanged. */
  keepExpiry?: boolean;
  acknowledgeOpen?: boolean;
}

export interface IdsFeedDto {
  id: string;
  name: string;
  description: string;
  kind: 'Ip' | 'Domain';
  severity: IdsSeverity;
  infoUrl: string;
  enabled: boolean;
  entries: number;
  updatedAt: string | null;
  error: string | null;
  /** abuse.ch lists only download with a (free) Auth-Key */
  requiresAuthKey: boolean;
  hasAuthKey: boolean;
}

/** Display name of this installation (sidebar, browser tab, login screen) */
export interface BrandingDto {
  instanceName: string;
}

export interface IdsSettingsDto {
  addressListPatterns: string[];
}

export interface IdsIncidentFilter {
  hours?: number;
  severity?: IdsSeverity | null;
  rule?: string[];
  client?: string | null;
  status?: 'open' | 'resolved' | 'all';
  unacknowledged?: boolean;
  search?: string | null;
}

function idsQuery(filter: IdsIncidentFilter, extra?: Record<string, QueryValue>): string {
  return qs({
    hours: filter.hours,
    severity: filter.severity,
    rule: filter.rule,
    client: filter.client,
    status: filter.status === 'all' ? undefined : filter.status,
    unacknowledged: filter.unacknowledged,
    search: filter.search,
    ...extra,
  });
}

export interface ArpEntryDto {
  macAddress: string;
  interface: string | null;
  hostname: string | null;
  isComplete: boolean;
  lastSeenAt: string;
}

export interface ClientDto {
  id: number;
  macAddress: string;
  ipAddress: string | null;
  ipv6Address: string | null;
  hostname: string | null;
  displayName: string | null;
  icon: string;
  macVendor: string | null;
  /** DHCP vendor class (option 60) from the lease, e.g. "android-dhcp-14" or "MSFT 5.0". */
  dhcpVendorClass: string | null;
  /** Locally-administered MAC (e.g. a phone's private Wi-Fi address) — no vendor can be looked up. */
  isRandomizedMac: boolean;
  source: string;
  interface: string | null;
  isWired: boolean | null;
  wifiTechnology: string | null;
  wifiChannel: number | null;
  linkSpeedMbps: number | null;
  rssi: number | null;
  signal: number | null;
  isConnected: boolean;
  txRate: number;
  rxRate: number;
  txBytes: number;
  rxBytes: number;
  uptimeSeconds: number | null;
  firstSeenAt: string;
  lastSeenAt: string;
}

export interface ClientUpdateDto {
  displayName?: string;
  icon?: string;
}

export interface ClientSessionDto {
  id: number;
  clientId: number;
  connectedAt: string;
  disconnectedAt: string | null;
  txBytes: number;
  rxBytes: number;
  ipAddress: string | null;
  interface: string | null;
  signal: number | null;
  wifiChannel: number | null;
  /** Machine behind the MAC during this session — differs between sessions on a shared docking station */
  hostname: string | null;
}

export interface TrafficTimePointDto {
  timestamp: string;
  txBytesPerSec: number;
  rxBytesPerSec: number;
}

// === Traffic Timeline Types ===

export interface TrafficTimelineSeriesDto {
  name: string;
  txBytes: number;
  rxBytes: number;
}

export interface TrafficTimelinePointDto {
  timestamp: string;
  series: TrafficTimelineSeriesDto[];
}

/** One slot of a client's activity timeline: total bytes per application in that slot. */
export interface ClientActivitySlotDto {
  start: string;
  applications: TrafficTimelineSeriesDto[];
}

export interface ClientActivityDto {
  slotMs: number;
  slots: ClientActivitySlotDto[];
}

export interface TrafficTimelineDto {
  points: TrafficTimelinePointDto[];
  seriesNames: string[];
  peakBytesPerSec: number;
  peakTime: string | null;
  /** Width of each point's bucket. */
  bucketSeconds: number;
}

export interface TopTalkerInfoDto {
  ip: string;
  hostname: string | null;
  icon: string;
  totalBytes: number;
}

export interface TopTalkerTimelineDto {
  points: TrafficTimelinePointDto[];
  talkers: TopTalkerInfoDto[];
  peakBytesPerSec: number;
  peakTime: string | null;
  /** Width of each point's bucket. */
  bucketSeconds: number;
}

export interface DeviceCreateDto {
  name: string;
  host: string;
  port: number;
  username: string;
  password: string;
  deviceType: string;
  pollingIntervalSeconds?: number;
  lanInterfaceList?: string | null;
  wanInterfaceList?: string | null;
  useTls?: boolean;
  tlsVerifyMode?: TlsVerifyMode;
  tlsCaCertificate?: string | null;
  /** Pin this fingerprint now (confirmed by a connection test) */
  expectedFingerprint?: string | null;
  /** Edit only: drop the pinned certificate */
  forgetPin?: boolean;
}

// === UniFi Integration Types ===

export interface UnifiConfigDto {
  id: string;
  apiHost: string;
  siteName: string | null;
  enabled: boolean;
  pollingIntervalSeconds: number;
  connectionStatus: string;
  trustSelfSignedCert: boolean;
  createdAt: string;
  lastPolledAt: string | null;
}

export interface UnifiConfigCreateDto {
  apiHost: string;
  apiKey: string;
  siteName?: string;
  pollingIntervalSeconds?: number;
}

export interface UnifiConfigUpdateDto {
  apiHost?: string;
  apiKey?: string;
  siteName?: string;
  enabled?: boolean;
  pollingIntervalSeconds?: number;
}

export interface UnifiSiteDto {
  id: string;
  name: string;
}

export interface UnifiDeviceDto {
  id: string;
  name: string | null;
  macAddress: string | null;
  model: string | null;
  firmwareVersion: string | null;
  state: string;
  ipAddress: string | null;
  uptimeSeconds: number | null;
  deviceType: string | null;
  lastSeenAt: string;
}

export interface UnifiClientDto {
  id: string;
  name: string | null;
  ipAddress: string | null;
  macAddress: string | null;
  type: string | null;
  connectedAt: string | null;
  lastSeenAt: string;
}

export interface UnifiNetworkDto {
  id: string;
  name: string;
  management: string | null;
  vlanId: number | null;
  enabled: boolean;
  isDefault: boolean;
  lastUpdatedAt: string;
}

export interface UnifiWifiBroadcastDto {
  id: string;
  name: string;
  enabled: boolean;
  hideName: boolean;
  securityType: string | null;
  wifiType: string | null;
  broadcastingFrequencies: string | null;
  clientIsolationEnabled: boolean;
  broadcastingDeviceFilterType: string | null;
  lastUpdatedAt: string;
}

// === Auth Types ===

export interface AuthStatusDto {
  authEnabled: boolean;
  authenticated: boolean;
  username: string | null;
  role: string;
  authority: string | null;
  clientId: string | null;
}

export interface OidcFrontendConfigDto {
  enabled: boolean;
  authority: string | null;
  clientId: string | null;
}

export interface OidcConfigDto {
  enabled: boolean;
  authority: string | null;
  clientId: string | null;
  adminGroups: string | null;
  viewerGroups: string | null;
  groupsClaim: string;
}

export interface OidcConfigUpdateDto {
  enabled?: boolean;
  authority?: string;
  clientId?: string;
  adminGroups?: string;
  viewerGroups?: string;
  groupsClaim?: string;
}

// === Network Reports ===

export interface DailyVolumeDto {
  date: string;
  txBytes: number;
  rxBytes: number;
}

export interface OutageEventDto {
  startedAt: string;
  endedAt: string;
  durationMinutes: number;
}

export interface TopAppDto {
  application: string;
  txBytes: number;
  rxBytes: number;
}

export interface TopClientDto {
  macAddress: string | null;
  displayName: string | null;
  ipAddress: string | null;
  txBytes: number;
  rxBytes: number;
}

export interface NewDeviceDto {
  macAddress: string;
  displayName: string | null;
  ipAddress: string | null;
  firstSeenAt: string;
}

export interface NetworkReportDataDto {
  dailyVolume: DailyVolumeDto[];
  totalTxBytes: number;
  totalRxBytes: number;
  uptimePercent: number | null;
  outageCount: number;
  outageMinutesTotal: number;
  outages: OutageEventDto[];
  topApplications: TopAppDto[];
  topClients: TopClientDto[];
  newDevices: NewDeviceDto[];
  avgCpuUsage: number | null;
  peakCpuUsage: number | null;
  avgMemoryUsedPercent: number | null;
}

export interface NetworkReportSummaryDto {
  id: string;
  deviceId: string | null;
  deviceName: string | null;
  periodStart: string;
  periodEnd: string;
  generatedAt: string;
  emailed: boolean;
  totalTxBytes: number;
  totalRxBytes: number;
  uptimePercent: number | null;
  /** Created by "Generate now" (rolling 7-day window) rather than the weekly schedule. */
  isManual: boolean;
}

export interface NetworkReportDetailDto {
  id: string;
  deviceId: string | null;
  deviceName: string | null;
  periodStart: string;
  periodEnd: string;
  generatedAt: string;
  emailed: boolean;
  data: NetworkReportDataDto;
}

export interface ReportSettingsDto {
  enabled: boolean;
  emailTo: string | null;
}

export interface ReportSettingsUpdateDto {
  enabled?: boolean;
  emailTo?: string;
}

// API functions
export const api = {
  getDashboard: () => fetchJson<DashboardDto>('/dashboard'),
  getLogs: () => fetchJson<{ entries: { timestamp: string; time: string; topics: string; message: string }[]; connected: boolean }>('/logs'),
  getDevices: () => fetchJson<DeviceDto[]>('/devices'),
  getDevice: (id: string) => fetchJson<DeviceDto>(`/devices/${id}`),
  createDevice: (dto: DeviceCreateDto) => postJson<DeviceDto>('/devices', dto),
  updateDevice: (id: string, dto: Partial<DeviceCreateDto>) => putJson<DeviceDto>(`/devices/${id}`, dto),
  deleteDevice: (id: string) => deleteReq(`/devices/${id}`),
  getDeviceInterfaceLists: (id: string) => fetchJson<string[]>(`/devices/${id}/interface-lists`),
  probeInterfaceLists: (dto: { host: string; port: number; username: string; password: string; useTls?: boolean; tlsVerifyMode?: TlsVerifyMode; tlsCaCertificate?: string | null }) =>
    postJson<string[]>('/devices/probe-interface-lists', dto),
  testConnection: (dto: TestConnectionRequest) => postJson<TestConnectionResult>('/devices/test-connection', dto),
  getDeviceTls: (id: string) => fetchJson<DeviceTls>(`/devices/${id}/tls`),
  trustDeviceCertificate: (id: string, fingerprintSha256: string) =>
    request('POST', `/devices/${id}/tls/trust`, { fingerprintSha256 }).then(() => undefined),
  getFleetIssues: () => fetchJson<FleetIssues>('/issues'),
  getDeviceIssues: (id: string) => fetchJson<Issue[]>(`/devices/${id}/issues`),
  getDeviceEvents: (id: string, area?: string, limit = 20) => fetchJson<DeviceEvent[]>(`/devices/${id}/events${qs({ area, limit })}`),
  getDeviceHealth: (id: string) => fetchJson<DeviceHealth>(`/devices/${id}/health`),
  getDeviceHealthHistory: (id: string, hours: number) => fetchJson<HealthHistory>(`/devices/${id}/health/history${qs({ hours })}`),
  setIgnoredSensors: (id: string, sensorKeys: string[]) => request('PUT', `/devices/${id}/health/ignored`, { sensorKeys }).then(() => undefined),
  getDevicePorts: (id: string) => fetchJson<DevicePorts>(`/devices/${id}/ports`),
  getPortHistory: (id: string, port: string, hours: number) =>
    fetchJson<PortHistory>(`/devices/${id}/ports/${encodeURIComponent(port)}/history${qs({ hours })}`),
  getDeviceVpn: (id: string, pppPage: number, pppQ: string) => fetchJson<DeviceVpn>(`/devices/${id}/vpn${qs({ pppPage, pppSize: 25, pppQ })}`),
  getDeviceRouting: (id: string) => fetchJson<DeviceRouting>(`/devices/${id}/routing`),
  getDeviceQueues: (id: string) => fetchJson<DeviceQueues>(`/devices/${id}/queues`),
  getDeviceFirewall: (id: string, hours: number) => fetchJson<DeviceFirewall>(`/devices/${id}/firewall/filter${qs({ hours })}`),
  getMonitoringThresholds: () => fetchJson<MonitoringThresholds>('/settings/monitoring-thresholds'),
  updateMonitoringThresholds: (t: MonitoringThresholds) => putJson<MonitoringThresholds>('/settings/monitoring-thresholds', t),
  /** The next poll re-reads every device's configuration instead of using its poll cache (up to 5 min old). */
  refreshDeviceConfig: () => request('POST', '/devices/refresh-config').then(() => undefined),
  resetDeviceClients: (id: string) => request('POST', `/devices/${id}/reset-clients`).then(() => undefined),

  getLatencyHosts: () => fetchJson<MonitoredHostDto[]>('/latency/hosts'),
  getLatencyDetail: (id: string, hours?: number) =>
    fetchJson<LatencyHostDetailDto>(`/latency/hosts/${id}${qs({ hours })}`),
  createLatencyHost: (dto: { label: string; host: string; sortOrder: number }) =>
    postJson<MonitoredHostDto>('/latency/hosts', dto),
  deleteLatencyHost: (id: string) => deleteReq(`/latency/hosts/${id}`),

  getWatchdogOverview: (hours?: number, limit?: number) =>
    fetchJson<WatchdogOverviewDto>(`/watchdog${qs({ hours, limit })}`),
  getWatchdogTargets: () => fetchJson<WatchdogTargetDto[]>('/watchdog/targets'),
  getWatchdogEvents: (hours?: number, targetId?: string, limit?: number) =>
    fetchJson<WatchdogEventDto[]>(`/watchdog/events${qs({ hours, targetId, limit })}`),
  getWatchdogChecks: (id: string, hours?: number) =>
    fetchJson<WatchdogCheckPointDto[]>(`/watchdog/targets/${id}/checks${qs({ hours })}`),
  createWatchdogTarget: (dto: WatchdogTargetCreateDto) => postJson<WatchdogTargetDto>('/watchdog/targets', dto),
  updateWatchdogTarget: (id: string, dto: WatchdogTargetUpdateDto) =>
    putJson<WatchdogTargetDto>(`/watchdog/targets/${id}`, dto),
  deleteWatchdogTarget: (id: string) => deleteReq(`/watchdog/targets/${id}`),
  runWatchdogCheck: (id: string) => postJson<WatchdogTargetDto>(`/watchdog/targets/${id}/check`, {}),

  getIdsIncidents: (filter: IdsIncidentFilter, page = 1, pageSize = 50) =>
    fetchJson<Page<IdsIncidentDto>>(`/ids/incidents${idsQuery(filter, { page, pageSize })}`),
  getIdsIncident: (id: number) => fetchJson<IdsIncidentDetailDto>(`/ids/incidents/${id}`),
  acknowledgeIdsIncident: (id: number) => postJson<IdsIncidentDto>(`/ids/incidents/${id}/acknowledge`, {}),
  unacknowledgeIdsIncident: (id: number) => deleteReq(`/ids/incidents/${id}/acknowledge`),
  acknowledgeIdsIncidents: (filter: IdsIncidentFilter) =>
    postJson<{ count: number; acknowledgedAt: string }>(`/ids/incidents/acknowledge${idsQuery(filter)}`, {}),
  /** Undoes a bulk acknowledgement, identified by the `acknowledgedAt` it returned. */
  unacknowledgeIdsIncidents: (acknowledgedAt: string) => deleteReq(`/ids/incidents/acknowledge${qs({ at: acknowledgedAt })}`),
  purgeIdsIncidents: async (resolvedOnly: boolean) =>
    parseJsonBody<number>(await request('DELETE', `/ids/incidents${qs({ resolvedOnly })}`)),
  getIdsSummary: (hours: number) => fetchJson<IdsSummaryDto>(`/ids/summary${qs({ hours })}`),
  getIdsLive: () => fetchJson<IdsLiveFindingDto[]>('/ids/live'),
  getIdsRules: () => fetchJson<IdsRuleDto[]>('/ids/rules'),
  getIdsRuleStatus: () => fetchJson<IdsRuleFileStatusDto>('/ids/rules/status'),
  reloadIdsRules: () => postJson<IdsRuleFileStatusDto>('/ids/rules/reload', {}),
  downloadEffectiveIdsRules: () => downloadFile(`${BASE}/ids/rules/effective`),
  getIdsSuppressions: () => fetchJson<IdsSuppressionDto[]>('/ids/suppressions'),
  createIdsSuppression: (dto: IdsSuppressionSaveDto) => postJson<IdsSuppressionDto>('/ids/suppressions', dto),
  updateIdsSuppression: (id: string, dto: IdsSuppressionSaveDto) => putJson<IdsSuppressionDto>(`/ids/suppressions/${id}`, dto),
  deleteIdsSuppression: (id: string) => deleteReq(`/ids/suppressions/${id}`),
  getIdsFeeds: () => fetchJson<IdsFeedDto[]>('/ids/feeds'),
  setIdsFeedEnabled: (id: string, enabled: boolean) => putJson<IdsFeedDto[]>(`/ids/feeds/${id}?enabled=${enabled}`, {}),
  refreshIdsFeeds: () => postJson<void>('/ids/feeds/refresh', {}),
  /** Empty string removes the key; the key itself is never sent back */
  setAbuseChAuthKey: (authKey: string) => putJson<IdsFeedDto[]>('/ids/feeds/abusech-key', { authKey }),
  getIdsSettings: () => fetchJson<IdsSettingsDto>('/ids/settings'),
  updateIdsSettings: (dto: IdsSettingsDto) => putJson<IdsSettingsDto>('/ids/settings', dto),

  getTrafficApplications: (hours?: number, deviceId?: string, externalOnly?: boolean) =>
    fetchJson<TrafficSummaryDto>(`/traffic/applications${qs({ hours, deviceId, externalOnly })}`),
  getTrafficAppClients: (appName: string, hours?: number, externalOnly?: boolean) =>
    fetchJson<TrafficByClientDto[]>(`/traffic/applications/clients/${encodeURIComponent(appName).replace(/%2F/gi, '/')}${qs({ hours, externalOnly })}`),
  getTrafficAppDestinations: (appName: string, hours?: number, externalOnly?: boolean) =>
    fetchJson<TrafficDestinationDto[]>(`/traffic/applications/destinations/${encodeURIComponent(appName).replace(/%2F/gi, '/')}${qs({ hours, externalOnly })}`),
  searchTraffic: (q: string, hours?: number, externalOnly?: boolean) =>
    fetchJson<TrafficSearchResultDto>(`/traffic/search${qs({ q, hours, externalOnly })}`),
  /** `window` (epoch ms, from the client timeline) overrides the rolling `hours` range. */
  getClientTraffic: (clientId: number, hours?: number, externalOnly?: boolean, window?: { from: number; to: number } | null) =>
    fetchJson<ClientTrafficSummaryDto>(`/traffic/clients/${clientId}/applications${qs({
      hours,
      externalOnly,
      from: window ? new Date(window.from).toISOString() : undefined,
      to: window ? new Date(window.to).toISOString() : undefined,
    })}`),
  getClientTrafficTimeSeries: (clientId: number, hours?: number) =>
    fetchJson<TrafficTimePointDto[]>(`/traffic/clients/${clientId}/timeseries${qs({ hours })}`),
  getClientActivity: (clientId: number, hours: number, slots: number, externalOnly?: boolean) =>
    fetchJson<ClientActivityDto>(`/traffic/clients/${clientId}/activity${qs({ hours, slots, externalOnly })}`),
  getGeoTraffic: (hours?: number) =>
    fetchJson<GeoTrafficCountryDto[]>(`/traffic/geo${qs({ hours })}`),
  getGeoCountryDetail: (countryCode: string, hours?: number) =>
    fetchJson<GeoCountryDetailDto>(`/traffic/geo/${encodeURIComponent(countryCode)}${qs({ hours })}`),
  getActiveGeoTraffic: () =>
    fetchJson<ActiveGeoCountryDto[]>('/traffic/geo/active'),
  classifyTraffic: (params: {
    protocol: string;
    port?: number | null;
    srcPort?: number | null;
    ip?: string | null;
    hostname?: string | null;
    cnameTarget?: string | null;
    asName?: string | null;
    asDomain?: string | null;
  }) => fetchJson<ClassificationExplainDto>(`/traffic/classify${qs(params)}`),

  getActiveConnections: (limit?: number, maxClosedSeconds?: number, activeOnly?: boolean, clients?: string[]) =>
    fetchJson<ActiveConnectionDto[]>(`/connections/active${qs({ limit, maxClosedSeconds, activeOnly, client: clients })}`),

  getTrafficTimeline: (hours?: number, topN?: number, deviceId?: string, externalOnly?: boolean) =>
    fetchJson<TrafficTimelineDto>(`/traffic/timeseries${qs({ hours, topN, deviceId, externalOnly })}`),
  getTopTalkersTimeline: (hours?: number, topN?: number, deviceId?: string, externalOnly?: boolean) =>
    fetchJson<TopTalkerTimelineDto>(`/traffic/timeseries/talkers${qs({ hours, topN, deviceId, externalOnly })}`),

  getClients: (search?: string, source?: string) =>
    fetchJson<ClientDto[]>(`/clients${qs({ search, source })}`),
  getClient: (id: number) => fetchJson<ClientDto>(`/clients/${id}`),
  updateClient: (id: number, dto: ClientUpdateDto) => putJson<ClientDto>(`/clients/${id}`, dto),
  getClientIcons: () => fetchJson<string[]>('/clients/icons'),
  getClientSessions: (id: number, limit?: number) =>
    fetchJson<ClientSessionDto[]>(`/clients/${id}/sessions${qs({ limit })}`),
  resetClients: () => deleteReq('/clients'),

  // === App Settings ===
  getBranding: () => fetchJson<BrandingDto>('/settings/branding'),
  /** Empty name restores the default */
  updateBranding: (instanceName: string) => putJson<BrandingDto>('/settings/branding', { instanceName }),
  getAppSettings: () => fetchJson<AppSettingsDto>('/settings'),
  updateAppSettings: (dto: AppSettingsUpdateDto) => putJson<AppSettingsDto>('/settings', dto),
  purgeExpiredData: () => postJson<DataPurgeResultDto>('/settings/purge', {}),
  purgeAllData: () => postJson<DataPurgeResultDto>('/settings/purge/all', {}),
  clearIconCache: () => deleteReq('/icons/cache'),

  // === Modules ===
  getModules: () => fetchJson<ModuleStateDto[]>('/modules'),
  updateModules: (modules: Partial<Record<ModuleId, boolean>>) => putJson<ModuleStateDto[]>('/modules', { modules }),

  // === UniFi Integration ===
  /** null when no UniFi controller is configured (204). */
  getUnifiConfig: async (): Promise<UnifiConfigDto | null> => (await fetchJson<UnifiConfigDto | undefined>('/unifi/config')) ?? null,
  createUnifiConfig: (dto: UnifiConfigCreateDto) => postJson<UnifiConfigDto>('/unifi/config', dto),
  updateUnifiConfig: (dto: UnifiConfigUpdateDto) => putJson<UnifiConfigDto>('/unifi/config', dto),
  deleteUnifiConfig: () => deleteReq('/unifi/config'),
  getUnifiSites: (apiHost?: string, apiKey?: string) =>
    // With a key it is a POST: URLs end up in access logs
    apiHost && apiKey ? postJson<UnifiSiteDto[]>('/unifi/sites', { apiHost, apiKey }) : fetchJson<UnifiSiteDto[]>('/unifi/sites'),
  syncUnifi: () => postJson<{ devices: number; clients: number; networks: number; wifiBroadcasts: number }>('/unifi/sync', {}),
  getUnifiDevices: () => fetchJson<UnifiDeviceDto[]>('/unifi/devices'),
  getUnifiClients: () => fetchJson<UnifiClientDto[]>('/unifi/clients'),
  getUnifiNetworks: () => fetchJson<UnifiNetworkDto[]>('/unifi/networks'),
  getUnifiWifiBroadcasts: () => fetchJson<UnifiWifiBroadcastDto[]>('/unifi/wifi/broadcasts'),

  // === Auth ===
  getAuthStatus: () => fetchJson<AuthStatusDto>('/auth/status'),
  getOidcConfig: () => fetchJson<OidcFrontendConfigDto>('/auth/oidc-config'),
  getOidcAdminConfig: () => fetchJson<OidcConfigDto>('/auth/oidc-config/admin'),
  updateOidcConfig: (dto: OidcConfigUpdateDto) => putJson<OidcConfigDto>('/auth/oidc-config', dto),

  // === Alerts ===
  getAlertRules: () => fetchJson<AlertRuleDto[]>('/alerts/rules'),
  createAlertRule: (dto: AlertRuleCreateDto) => postJson<AlertRuleDto>('/alerts/rules', dto),
  updateAlertRule: (id: string, dto: Partial<AlertRuleCreateDto> & { enabled?: boolean; clearThreshold?: boolean }) =>
    putJson<AlertRuleDto>(`/alerts/rules/${id}`, dto),
  deleteAlertRule: (id: string) => deleteReq(`/alerts/rules/${id}`),
  getAlertSettings: () => fetchJson<Record<string, string>>('/alerts/settings'),
  updateAlertSettings: (settings: Record<string, string>) => putJson<void>('/alerts/settings', settings),
  getAlertNotifications: (limit?: number) =>
    fetchJson<AlertNotificationDto[]>(`/alerts/notifications${qs({ limit })}`),
  testAlert: (channel: string) => postJson<{ message: string }>('/alerts/test', { channel }),

  // === Incidents ===
  getIncidents: (status: IncidentStatus, hours: number) => fetchJson<IncidentList>(`/incidents${qs({ status, hours })}`),
  getIncidentSummary: () => fetchJson<IncidentSummary>('/incidents/summary'),
  getIncident: (id: number) => fetchJson<IncidentDetail>(`/incidents/${id}`),
  acknowledgeIncident: (id: number) => request('POST', `/incidents/${id}/acknowledge`).then(() => undefined),
  unacknowledgeIncident: (id: number) => deleteReq(`/incidents/${id}/acknowledge`),

  // === Configuration history ===
  getConfigChanges: (hours: number) => fetchJson<ConfigChangeSet[]>(`/config-changes${qs({ hours })}`),
  getDeviceConfig: (id: string) => fetchJson<DeviceConfigHistory>(`/devices/${id}/config`),
  checkDeviceConfig: (id: string) => postJson<{ changes: number }>(`/devices/${id}/config/check`, {}),

  // === Maintenance ===
  getMaintenance: () => fetchJson<MaintenanceWindow[]>('/maintenance'),
  createMaintenance: (dto: MaintenanceSave) => postJson<MaintenanceWindow>('/maintenance', dto),
  updateMaintenance: (id: string, dto: MaintenanceSave) => putJson<MaintenanceWindow>(`/maintenance/${id}`, dto),
  endMaintenance: (id: string) => postJson<MaintenanceWindow>(`/maintenance/${id}/end`, {}),
  deleteMaintenance: (id: string) => deleteReq(`/maintenance/${id}`),

  // === Audit ===
  getAuditLog: (page?: number, pageSize?: number) =>
    fetchJson<Page<AuditEntryDto>>(`/audit${qs({ page, pageSize })}`),

  // === Firmware ===
  getFirmwareStatus: () => fetchJson<FirmwareStatusDto>('/firmware'),

  // === Topology ===
  getTopology: () => fetchJson<TopologyDto>('/topology'),

  // === Export ===
  exportClientsCsv: () => `${BASE}/export/clients/csv`,
  exportClientsJson: () => `${BASE}/export/clients/json`,
  exportTrafficCsv: (hours?: number) => `${BASE}/export/traffic/csv${qs({ hours })}`,
  exportTrafficJson: (hours?: number) => `${BASE}/export/traffic/json${qs({ hours })}`,
  exportLatencyCsv: (hours?: number) => `${BASE}/export/latency/csv${qs({ hours })}`,
  exportAuditCsv: (days?: number) => `${BASE}/export/audit/csv${qs({ days })}`,

  // === Dashboard Layout ===
  getDashboardLayout: () => fetchJson<DashboardLayoutDto>('/dashboard/layout'),
  saveDashboardLayout: (layoutJson: string) => putJson<DashboardLayoutDto>('/dashboard/layout', { layoutJson }),
  resetDashboardLayout: () => deleteReq('/dashboard/layout'),

  // === Cloudflare Domain Intel ===
  getCloudflareConfig: () => fetchJson<CloudflareConfigDto>('/cloudflare/config'),
  upsertCloudflareConfig: (dto: CloudflareConfigUpsertDto) => putJson<CloudflareConfigDto>('/cloudflare/config', dto),
  deleteCloudflareConfig: () => deleteReq('/cloudflare/config'),
  testCloudflareConfig: (dto: CloudflareConfigUpsertDto) => postJson<{ success: boolean }>('/cloudflare/config/test', dto),
  getDomainCategories: (domains: string[]) => postJson<Record<string, DomainIntelResultDto>>('/cloudflare/domains', { domains }),
  getCloudflareCacheStats: () => fetchJson<{ total: number; expired: number; valid: number }>('/cloudflare/cache/stats'),
  clearCloudflareCache: () => deleteReq('/cloudflare/cache'),

  // === DNS Analytics ===
  getDnsStats: (hours?: number, scope?: DnsScope) =>
    fetchJson<DnsStatsDto>(`/dns/stats${qs({ hours, scope })}`),
  getDnsTopDomains: (hours?: number, page?: number, pageSize?: number, search?: string, scope?: DnsScope) =>
    fetchJson<Page<DnsTopDomainDto>>(`/dns/top-domains${qs({ hours, page, pageSize, search, scope })}`),
  getDnsTopClients: (hours?: number, scope?: DnsScope) =>
    fetchJson<Page<DnsTopClientDto>>(`/dns/top-clients${qs({ hours, scope })}`),
  getDnsQueries: (params: { hours?: number; page?: number; pageSize?: number; client?: string; domain?: string; type?: string; scope?: DnsScope }) =>
    fetchJson<Page<DnsQueryDto>>(`/dns/queries${qs(params)}`),
  getDnsDomainClients: (domain: string, hours?: number) =>
    fetchJson<DnsDomainClientDto[]>(`/dns/domain-clients${qs({ domain, hours })}`),
  getDnsClientDomains: (client: string, hours?: number, scope?: DnsScope) =>
    fetchJson<DnsClientDomainDto[]>(`/dns/client-domains${qs({ client, hours, scope })}`),
  getDnsQueryTypes: (hours?: number) =>
    fetchJson<{ type: string; count: number }[]>(`/dns/query-types${qs({ hours })}`),
  getDnsDomainInfo: (domain: string) =>
    // 204 (no location known) parses as undefined, which React Query rejects as a result
    fetchJson<DnsDomainInfoDto | undefined>(`/dns/domain-info${qs({ domain })}`).then(r => r ?? null),
  getDnsClientNames: () =>
    fetchJson<Record<string, string>>('/dns/client-names'),

  // === Network Reports ===
  getReports: (deviceId?: string | null, limit?: number) =>
    fetchJson<NetworkReportSummaryDto[]>(`/reports${qs({ deviceId, limit })}`),
  getReport: (id: string) => fetchJson<NetworkReportDetailDto>(`/reports/${id}`),
  getLatestReport: (deviceId?: string | null) =>
    fetchJson<NetworkReportDetailDto>(`/reports/latest${qs({ deviceId })}`),
  generateReportNow: () => postJson<NetworkReportDetailDto>('/reports/generate', {}),
  deleteReport: (id: string) => deleteReq(`/reports/${id}`),
  getReportSettings: () => fetchJson<ReportSettingsDto>('/reports/settings'),
  updateReportSettings: (dto: ReportSettingsUpdateDto) => putJson<ReportSettingsDto>('/reports/settings', dto),
};

// === New Types ===

// DNS Analytics
/** Which names a DNS view covers: internet names, names of the local network, or both. */
export type DnsScope = 'internet' | 'local' | 'all';

export interface DnsStatsDto {
  totalQueries: number;
  uniqueClients: number;
  uniqueDomains: number;
  queriesPerMinute: number;
}
export interface DnsTopDomainDto {
  domain: string;
  queryCount: number;
  clientCount: number;
  lastSeen: string;
}
export interface DnsTopClientDto {
  clientIp: string;
  queryCount: number;
  domainCount: number;
  lastSeen: string;
  /** Every address merged into this row (IPv4, IPv6, link-local), clientIp first. */
  addresses: string[];
}
export interface DnsQueryDto {
  id: number;
  timestamp: string;
  clientIp: string;
  domain: string;
  queryType: string;
}
export interface DnsDomainClientDto {
  clientIp: string;
  queryCount: number;
  lastSeen: string;
}
export interface DnsClientDomainDto {
  domain: string;
  queryCount: number;
  topQueryType: string;
  lastSeen: string;
}

export interface DnsDomainInfoDto {
  countryCode: string;
  countryName: string;
  asName: string;
  asDomain: string;
}

export interface AlertRuleDto {
  id: string;
  name: string;
  eventType: string;
  channel: string;
  threshold: number | null;
  cooldownMinutes: number;
  enabled: boolean;
  createdAt: string;
}

export type WatchdogCheckType = 'Dns' | 'Ping';

export type WatchdogEventKind =
  | 'Baseline'
  | 'DnsChanged'
  | 'LatencyChanged'
  | 'Unreachable'
  | 'Recovered';

export interface WatchdogTargetDto {
  id: string;
  label: string;
  hostname: string;
  checkType: WatchdogCheckType;
  dnsServer: string | null;
  checkIntervalSeconds: number;
  enabled: boolean;
  sortOrder: number;
  latencyWindowMinutes: number;
  latencyChangePercent: number;
  lastValue: string | null;
  lastLatencyMs: number | null;
  lastSuccess: boolean;
  lastError: string | null;
  lastCheckedAt: string | null;
  lastChangedAt: string | null;
}

export interface WatchdogTargetCreateDto {
  label: string;
  hostname: string;
  checkType: WatchdogCheckType;
  dnsServer?: string | null;
  checkIntervalSeconds?: number;
  sortOrder?: number;
  latencyWindowMinutes?: number;
  latencyChangePercent?: number;
}

export interface WatchdogTargetUpdateDto {
  label?: string;
  hostname?: string;
  checkType?: WatchdogCheckType;
  dnsServer?: string | null;
  checkIntervalSeconds?: number;
  sortOrder?: number;
  latencyWindowMinutes?: number;
  latencyChangePercent?: number;
  enabled?: boolean;
}

export interface WatchdogEventDto {
  id: number;
  targetId: string;
  targetLabel: string;
  hostname: string;
  checkType: WatchdogCheckType;
  kind: WatchdogEventKind;
  previousValue: string | null;
  currentValue: string | null;
  message: string;
  timestamp: string;
}

export interface WatchdogCheckPointDto {
  timestamp: string;
  success: boolean;
  latencyMs: number | null;
  value: string | null;
  error: string | null;
}

export interface WatchdogSummaryDto {
  totalTargets: number;
  enabledTargets: number;
  failingTargets: number;
  changesInRange: number;
}

export interface WatchdogOverviewDto {
  summary: WatchdogSummaryDto;
  targets: WatchdogTargetDto[];
  events: WatchdogEventDto[];
}

export interface AlertRuleCreateDto {
  name: string;
  eventType: string;
  channel: string;
  threshold?: number;
  cooldownMinutes?: number;
}

export interface AlertNotificationDto {
  id: number;
  eventType: string;
  channel: string;
  message: string;
  delivered: boolean;
  error: string | null;
  createdAt: string;
  attempts: number;
  /** Set while delivery is still being tried */
  nextAttemptAt: string | null;
  deliveredAt: string | null;
}

export type IncidentStatus = 'open' | 'resolved' | 'all';

export interface Incident {
  id: number;
  type: 'device-down' | 'device-issue' | 'latency' | 'watchdog' | 'internet';
  area: IssueArea | null;
  severity: Severity;
  title: string;
  detail: string;
  deviceId: string | null;
  deviceName: string | null;
  parentId: number | null;
  startedAt: string;
  resolvedAt: string | null;
  occurrences: number;
  inMaintenance: boolean;
  acknowledgedAt: string | null;
  acknowledgedBy: string | null;
  affectedClients: number;
  children: Incident[];
}

export interface IncidentList { items: Incident[]; truncated: boolean }
/** Open, unacknowledged incidents that no other open incident explains */
export interface IncidentSummary { critical: number; warning: number }

export interface IncidentDetail {
  incident: Incident;
  cause: Incident | null;
  affectedClients: { id: number; name: string }[];
  /** Router configuration changes in the hour before the incident */
  configChanges: ConfigChangeSet[];
}

export interface ConfigChange {
  menu: string;
  kind: 'added' | 'removed' | 'changed' | 'moved';
  item: string;
  fields: { name: string; from: string | null; to: string | null }[];
}

/** Changes found by one check, made between `after` and `detectedAt` */
export interface ConfigChangeSet {
  id: number;
  deviceId: string;
  deviceName: string;
  after: string;
  detectedAt: string;
  changes: ConfigChange[];
  /** Can exceed `changes.length`: only the first ones are kept */
  changeCount: number;
}

export interface DeviceConfigHistory {
  supported: boolean;
  intervalSeconds: number;
  firstReadAt: string | null;
  checkedAt: string | null;
  /** Menus the API user may not read */
  unreadable: string[];
  changeSets: ConfigChangeSet[];
}

export interface MaintenanceSave {
  name: string;
  startsAt: string;
  endsAt: string;
  allDevices: boolean;
  deviceIds: string[];
}

export interface MaintenanceWindow extends MaintenanceSave {
  id: string;
  createdBy: string | null;
  createdAt: string;
}

export interface AuditEntryDto {
  id: number;
  username: string | null;
  action: string;
  entityType: string;
  entityId: string | null;
  details: string | null;
  ipAddress: string | null;
  timestamp: string;
}


export interface FirmwareReleaseDto {
  channel: string;
  version: string;
  changelogUrl: string | null;
  checkedAt: string;
}

export interface FirmwareDeviceDto {
  deviceId: string;
  name: string;
  currentVersion: string;
  model: string | null;
}

export interface FirmwareStatusDto {
  latestStable: string | null;
  latestLts: string | null;
  releases: FirmwareReleaseDto[];
  outdatedDevices: FirmwareDeviceDto[];
}

export interface TopologyNodeDto {
  id: string;
  name: string;
  host: string;
  deviceType: string;
  status: string;
  model: string | null;
  isDiscovered: boolean;
  icon: string | null;
  macVendor: string | null;
  vlanId: number | null;
}

export interface TopologyLinkDto {
  sourceDeviceId: string;
  localInterface: string;
  targetDeviceId: string | null;
  effectiveTargetId: string | null;
  remoteIdentity: string | null;
  remoteIp: string | null;
  remoteInterface: string | null;
  remotePlatform: string | null;
  lastSeenAt: string;
  taggedVlans: number[] | null;
  untaggedVlans: number[] | null;
  isVpn: boolean;
}

export interface TopologyVlanDto {
  id: number;
  name: string;
}

export interface TopologyDto {
  nodes: TopologyNodeDto[];
  links: TopologyLinkDto[];
  vlans: TopologyVlanDto[];
}

export interface DashboardLayoutDto {
  layoutJson: string;
}

// === Cloudflare Domain Intel ===

export interface CloudflareConfigDto {
  configured: boolean;
  accountId?: string;
  enabled?: boolean;
  createdAt?: string;
}

export interface CloudflareConfigUpsertDto {
  accountId: string;
  apiToken: string;
  enabled?: boolean;
}

export interface DomainCategoryDto {
  id: number;
  name: string;
  superCategoryId?: number;
}

export interface DomainIntelResultDto {
  domain: string;
  /** Content categories: what the site is about */
  categories: DomainCategoryDto[];
  /** Cloudflare security verdicts (Malware, Phishing, Command and Control…); empty for clean domains */
  riskTypes: DomainCategoryDto[];
  popularityRank?: number;
  riskScore?: number;
  application?: string;
}
